use super::{fit_label, themed, Click};
use crate::{external, history::{self, Availability, Catalog}, host::{Host, Info}};
use anyhow::{anyhow, Context, Result};
use ratatui::{layout::Rect, style::{Color, Modifier, Style}, text::{Line, Span}, widgets::{Paragraph, Wrap}, Frame};
use std::{path::{Path, PathBuf}, sync::mpsc::{self, Receiver, TryRecvError}, thread};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Section { Resume, External }

enum Discovery { History(Result<Catalog>), External(Result<Vec<external::Row>>) }

pub(super) struct Picker {
    pub(super) project: PathBuf,
    pub(super) section: Section,
    pub(super) selected: usize,
    pub(super) relink:Option<String>,
    pub(super) origin: Option<external::Row>,
    pub(super) snapshot: Option<(String,usize,usize)>,
    reading: Option<Receiver<Result<String>>>,
    query:String,
    searching:bool,
    history: Option<Result<Catalog>>,
    external: Option<Result<Vec<external::Row>>>,
    inbox: Receiver<Discovery>,
    scanning: bool,
    launch: Option<Receiver<Result<Info>>>,
    pub(super) launch_role: Option<String>,
    pub(super) error: Option<String>,
}

fn source_hint(row: &history::Row, windows: &[external::Row]) -> &'static str {
    match row.availability {
        Availability::InMaid => " | In MAID",
        _ if windows.iter().any(|w| external::matches_history(w, &row.key)) => " | Open in Herdr",
        Availability::ClientLock => " | Busy (source unknown)",
        Availability::Unverified => " | Lock unverified",
        Availability::Ready => "",
    }
}

impl Picker {
    pub(super) fn scan(project: PathBuf, state: PathBuf, clients: Vec<String>, demo: bool) -> Result<Self> {
        let inbox = Self::discover(project.clone(), state, clients, demo)?;
        Ok(Self { project, section: Section::Resume, selected: 0, relink:None, origin:None, snapshot:None, reading:None, query:String::new(), searching:false, history: None, external: None, inbox, scanning: true, launch: None, launch_role: None, error: None })
    }

    fn discover(project: PathBuf, state: PathBuf, clients: Vec<String>, demo: bool) -> Result<Receiver<Discovery>> {
        let (tx, inbox) = mpsc::channel();
        let folder = project.clone();
        thread::Builder::new().name("maid-history-index".into()).spawn(move || {
            let history = if demo { Ok(Catalog { rows: Vec::new(), unavailable: Vec::new() }) }
                else { history::catalog(&folder, &clients) };
            if tx.send(Discovery::History(history)).is_ok() {
                let _ = tx.send(Discovery::External(external::list(&state, &folder)));
            }
        }).context("Start history scan")?;
        Ok(inbox)
    }

    pub(super) fn refresh(&mut self, state: &Path, clients: &[String], demo: bool) -> Result<()> {
        if !self.busy() && !self.scanning {
            self.inbox = Self::discover(self.project.clone(), state.to_owned(), clients.to_owned(), demo)?;
            self.scanning = true;
            self.error = None;
        }
        Ok(())
    }

    pub(super) fn pin(&self,state:&Path)->Result<external::Row>{
        let key=&self.history.as_ref().and_then(|r|r.as_ref().ok()).and_then(|c|self.filtered(c).nth(self.selected))
            .context("Select a saved conversation")?.key;
        if let Some(row)=self.origin.as_ref().filter(|r|r.source=="herdr"){
            return external::link(state,row,key)
        }
        external::pin(state,&self.project,key)
    }

    pub(super) fn view(&mut self,state:&Path)->Result<()> {
        if self.section==Section::Resume {
            let key=self.history.as_ref().and_then(|r|r.as_ref().ok()).and_then(|c|self.filtered(c).nth(self.selected))
                .context("Select a saved conversation")?.key.clone();
            let project=self.project.clone();
            let (tx,rx)=mpsc::channel();
            thread::Builder::new().name("maid-saved-messages".into()).spawn(move||{
                let _=tx.send(history::messages(&key,&project));
            })?;
            self.snapshot=Some(("Reading saved messages...".into(),0,0));
            self.reading=Some(rx);
            return Ok(())
        }
        let row=self.external_row().context("Select a live window")?;
        anyhow::ensure!(row.source=="herdr" && !matches!(row.status.as_str(),"unavailable"|"exited"),"Select a live Herdr window");
        let state=state.to_owned();
        let (tx,rx)=mpsc::channel();
        thread::Builder::new().name("maid-view-only".into()).spawn(move||{
            let _=tx.send(external::preview(&state,&row));
        })?;
        self.snapshot=Some(("Reading window...".into(),0,0));
        self.reading=Some(rx);
        Ok(())
    }

    pub(super) fn close_view(&mut self){ self.snapshot=None; self.reading=None; }

    pub(super) fn poll(&mut self) -> (bool, Option<Result<Info>>) {
        let mut updated = false;
        if let Some(rx)=&self.reading {
            let text=match rx.try_recv(){
                Ok(Ok(s)) if !s.trim().is_empty()=>Some(s),
                Ok(Ok(_))=>Some("No visible output.".into()),
                Ok(Err(e))=>Some(format!("Cannot read window: {e}")),
                Err(TryRecvError::Empty)=>None,
                Err(_)=>Some("Preview interrupted.".into()),
            };
            if let Some(body)=text {
                self.snapshot=Some((body,0,0));self.reading=None;updated=true;
            }
        }
        while let Ok(message) = self.inbox.try_recv() {
            match message {
                Discovery::History(result) => {
                    if self.section == Section::Resume {
                        let previous = self.history.as_ref().and_then(|r| r.as_ref().ok()).and_then(|c| self.filtered(c).nth(self.selected));
                        self.selected = previous.and_then(|old| self.filtered(result.as_ref().ok()?).position(|r|
                            r.key.client == old.key.client && r.key.id == old.key.id)).unwrap_or(0);
                    }
                    if let Some(origin)=self.origin.clone().filter(|_| self.section==Section::Resume && self.query.is_empty()) {
                        if let Ok(data)=&result {
                            if let Some(index)=data.rows.iter().position(|row|external::saved_identity(&origin,&row.key)) {
                                self.selected=index;
                            } else {
                                self.error=Some("No exact window match. Choose by title or search with /.".into());
                            }
                        }
                    }
                    self.history = Some(result);
                }
                Discovery::External(result) => {
                    if self.section == Section::External {
                        let previous = self.external_row();
                        self.selected = previous.and_then(|old| result.as_ref().ok()?.iter().position(|r|
                            r.source == old.source && r.id == old.id && r.instance == old.instance)).unwrap_or(0);
                    }
                    self.external = Some(result);
                    self.scanning = false;
                }
            }
            updated = true;
        }
        if let Some(rx) = &self.launch {
            let result = match rx.try_recv() {
                Ok(result) => Some(result),
                Err(TryRecvError::Disconnected) => Some(Err(anyhow!("Restore was interrupted. Check the project tree before retrying."))),
                Err(TryRecvError::Empty) => None,
            };
            if result.is_some() { self.launch = None; return (true, result); }
        }
        (updated, None)
    }

    pub(super) fn searching(&self)->bool {self.section==Section::Resume && self.searching}
    pub(super) fn pin_label(&self)->&'static str {
        if self.origin.as_ref().is_some_and(|r|r.source=="herdr"){"Link"}else{"Pin"}
    }
    pub(super) fn busy(&self) -> bool { self.launch.is_some() }

    pub(super) fn select_section(&mut self, section: Section) {
        if self.section != section && !self.busy() { self.section = section; self.selected = 0; self.error = None; }
    }

    pub(super) fn select_row(&mut self, index: usize) {
        if !self.busy() && index < self.len() { self.selected = index; self.error = None; }
    }

    fn filtered<'a>(&'a self, catalog:&'a Catalog)->impl Iterator<Item=&'a history::Row>{
        let q=self.query.to_lowercase();
        catalog.rows.iter().filter(move |row|q.is_empty() || row.title.to_lowercase().contains(&q) || row.key.client.label().to_lowercase().contains(&q))
    }
    pub(super) fn search(&mut self,code:super::K)->bool{
        if self.section!=Section::Resume{return false}
        match code {
            super::K::Char('/') if !self.searching=>self.searching=true,
            super::K::Enter if self.searching=>{self.searching=false;return true},
            super::K::Char(c) if self.searching && !c.is_control()=>self.query.push(c),
            super::K::Backspace if !self.query.is_empty()=>{self.query.pop();},
            super::K::Esc if self.searching || !self.query.is_empty()=>{self.query.clear();self.searching=false},
            _=>return false,
        }
        self.selected=0;true
    }
    pub(super) fn len(&self) -> usize {
        match self.section {
            Section::Resume => self.history.as_ref().and_then(|r| r.as_ref().ok()).map_or(0, |data| self.filtered(data).count()),
            Section::External => self.external.as_ref().and_then(|r| r.as_ref().ok()).map_or(0, Vec::len),
        }
    }

    pub(super) fn role_hint(&self, row:Option<&external::Row>)->Option<String>{
        let catalog=self.history.as_ref()?.as_ref().ok()?;
        let saved=match row {
            Some(r)=>catalog.rows.iter().find(|item|external::saved_identity(r,&item.key)),
            None=>self.filtered(catalog).nth(self.selected),
        }?;
        saved.role_hint.clone()
    }

    pub(super) fn external_row(&self) -> Option<external::Row> {
        self.external.as_ref()?.as_ref().ok()?.get(self.selected).cloned()
    }

    pub(super) fn occupied(&self)->bool {
        let Some(row)=self.history.as_ref().and_then(|r|r.as_ref().ok()).and_then(|c|self.filtered(c).nth(self.selected)) else{return false};
        let windows=self.external.as_ref().and_then(|v|v.as_ref().ok()).map(Vec::as_slice).unwrap_or_default();
        row.availability!=Availability::InMaid
            && (row.availability!=Availability::Ready || windows.iter().any(|w|external::matches_history(w,&row.key)))
    }

    pub(super) fn selected_client(&self)->Option<history::Client>{
        Some(self.filtered(self.history.as_ref()?.as_ref().ok()?).nth(self.selected)?.key.client)
    }

    pub(super) fn resume(&mut self, state: &Path, size: (u16, u16), explicit:bool) -> Result<()> {
        let manual_native=explicit || self.selected_client()==Some(history::Client::Codex);
        if self.occupied() && !manual_native {
            if self.selected_client()==Some(history::Client::Claude){self.error=None;return self.view(state)}
            if self.selected_client()==Some(history::Client::Pi){anyhow::bail!("Pi lock unknown. Close other writers, then Shift+Enter.")}
            anyhow::bail!("Already in use. Shift+Enter: try native resume.")
        }
        let key = self.history.as_ref().and_then(|r| r.as_ref().ok()).and_then(|r| self.filtered(r).nth(self.selected))
            .context("Select a saved conversation to resume")?.key.clone();
        let (tx, rx) = mpsc::channel();
        let state = state.to_owned();
        let folder = self.project.clone();
        let relink=self.relink.clone();
        thread::Builder::new().name("maid-history-resume".into()).spawn(move || {
            let result = Host::negotiated_existing(&state).and_then(|host| if let Some(id)=relink{host.relink(&id,&key)}else{host.resume_selected(&folder, &key, size.0, size.1,manual_native)});
            let _ = tx.send(result);
        }).context("Start managed conversation restore")?;
        self.error = None;
        self.launch_role = if self.relink.is_some(){None}else{self.role_hint(None)};
        self.launch = Some(rx);
        Ok(())
    }

    pub(super) fn draw(&self, f: &mut Frame, r: Rect, color: bool, buttons: &mut Vec<(Rect, Click)>) {
        if r.is_empty() { return; }
        let mut x = r.x;
        for (section, label) in [(Section::Resume, if self.relink.is_some(){"[Relink]"}else{"[Resume]"}), (Section::External, "[External]")] {
            let label = if section == Section::External && r.width < 31 { "[Read-only]" } else { label };
            let width = label.len() as u16;
            if x + width > r.right() { break; }
            let hit = Rect::new(x, r.y, width, 1);
            let mut style = themed(color, Color::Cyan);
            if self.section == section { style = style.add_modifier(Modifier::REVERSED | Modifier::BOLD); }
            f.render_widget(Paragraph::new(label).style(style), hit);
            buttons.push((hit, Click::ReopenSection(section)));
            x += width + 1;
        }
        let mut y = r.y + 1;
        let count=self.len();
        let progress=format!("{}/{}",if count==0{0}else{self.selected+1},count);
        if r.right().saturating_sub(x)>=progress.len() as u16 {
            f.render_widget(Paragraph::new(progress).right_aligned().style(themed(color,Color::Gray)),
                Rect::new(x,r.y,r.right()-x,1));
        }
        let mut paragraph = |msg: &str, color_value: Color, y: &mut u16| {
            let text = Paragraph::new(msg).wrap(Wrap { trim: true }).style(themed(color, color_value));
            let h = (text.line_count(r.width) as u16).min(r.bottom().saturating_sub(*y));
            if h > 0 { f.render_widget(text, Rect::new(r.x, *y, r.width, h)); *y += h; }
        };
        if self.scanning {paragraph("Refreshing...",Color::Gray,&mut y);}
        if self.section==Section::Resume && (self.searching || !self.query.is_empty()){
            paragraph(&fit_label(&format!("Search  {}",self.query),r.width as usize),Color::Cyan,&mut y);
            if count==0 && !self.scanning {paragraph("No matching conversations",Color::Gray,&mut y);}
        }
        if self.section==Section::Resume && self.occupied() && self.error.is_none(){
            let hint=self.history.as_ref().and_then(|h|h.as_ref().ok()).and_then(|c|self.filtered(c).nth(self.selected))
                .map(|row|source_hint(row,self.external.as_ref().and_then(|v|v.as_ref().ok()).map(Vec::as_slice).unwrap_or_default())).unwrap_or("");
            let warning=match self.selected_client(){
                Some(history::Client::Codex)=>"Avoid typing in both windows.",
                Some(history::Client::Pi)=>"Close other Pi writers first. Shift+Enter to resume.",
                Some(history::Client::Claude)=>"Read only. Shift+Enter to try resume.",
                _=>"Shift+Enter to try resume.",
            };
            paragraph(&format!("{}. {warning}",hint.trim_start_matches(" | ")),Color::Yellow,&mut y);
        }
        if let Some(error) = &self.error { paragraph(error, Color::Yellow, &mut y); }
        if self.busy() { paragraph("Opening the saved chat...", Color::Cyan, &mut y); return; }
        let empty = match (self.section, &self.history, &self.external) {
            (Section::Resume, None, _) => "Checking local conversation history...",
            (Section::Resume, Some(Err(_)), _) => "Local conversation history is unavailable.",
            (Section::Resume, Some(Ok(data)), _) if data.rows.is_empty() => "No saved chats found for this exact project folder.",
            (Section::External, _, None) => "Checking external windows...",
            (Section::External, _, Some(Err(_))) => "External window discovery is unavailable.",
            (Section::External, _, Some(Ok(rows))) if rows.is_empty() => "No external windows are available for this project.",
            _ => "",
        };
        if !empty.is_empty() { paragraph(empty, Color::Gray, &mut y); }
        if self.section == Section::Resume {
            if let Some(Ok(data)) = &self.history {
                if !data.unavailable.is_empty() { paragraph(&format!("Index unavailable: {}", data.unavailable.join(", ")), Color::Yellow, &mut y); }
            }
        }
        let saved=self.section==Section::Resume;
        let width=r.width as usize;
        let muted=themed(color,Color::Rgb(147,171,183));
        let column=|text:&str,n:usize,style:Style|{
            let value=fit_label(text,n);
            let padding=n.saturating_sub(Span::raw(&value).width());
            Span::styled(format!("{value}{}"," ".repeat(padding)),style)
        };
        let (client,state,time)=match width {
            68.. => (14,14,11),
            46.. => (9,10,9),
            32.. => (7,9,0),
            22.. => (0,8,0),
            _ => (0,0,0),
        };
        let title=width.saturating_sub(2+client+state+time);
        if count>0 && r.bottom().saturating_sub(y)>=3{
            let header=Line::from(vec![Span::raw("  "),column(if saved{"Conversation"}else{"Window"},title,muted),
                column(if saved{"Client"}else{"Source"},client,muted),column("Status",state,muted),
                column(if saved{"Updated"}else{"Activity"},time,muted)]);
            f.render_widget(Paragraph::new(header),Rect::new(r.x,y,r.width,1));
            y+=1;
        }
        let limit=usize::from(r.bottom().saturating_sub(y));
        let start=self.selected.saturating_add(1).saturating_sub(limit);
        let history=self.history.as_ref().and_then(|h|h.as_ref().ok());
        let filtered=history.map(|data|self.filtered(data).collect::<Vec<_>>()).unwrap_or_default();
        let windows=self.external.as_ref().and_then(|v|v.as_ref().ok()).map(Vec::as_slice).unwrap_or_default();
        for index in start..(start+limit).min(count){
            let rect=Rect::new(r.x,y,r.width,1);
            let (name,kind,status,updated,tint,named)=if saved{
                let row=filtered[index];
                let hint=source_hint(row,windows);
                let (status,tint)=match hint{
                    ""=>("",Color::Gray),
                    " | In MAID"=>("In MAID",Color::LightGreen),
                    " | Open in Herdr"=>("Herdr",Color::Yellow),
                    " | Lock unverified"=>("Unclear",Color::Yellow),
                    _=>("Busy",Color::Yellow),
                };
                let kind=match row.key.client{
                    history::Client::Agy if client<14=>"AGY",
                    c=>c.label(),
                };
                let updated=if row.updated==0{"—".into()}else{history::recency(row.updated)};
                let name=if row.title==format!("Untitled {} conversation",row.key.client.label()){
                    "Untitled"
                }else{&row.title};
                (name,kind,status,updated,tint,row.role_hint.is_some())
            }else{
                let row=&windows[index];
                let (status,tint)=if row.claimed{("Linked",Color::LightGreen)}else{("Available",Color::Cyan)};
                (row.name.as_str(),row.source.as_str(),status,row.status.clone(),tint,true)
            };
            let selected=index==self.selected;
            let emphasis=if named || selected{themed(color,Color::White).add_modifier(Modifier::BOLD)}else{themed(color,Color::Gray)};
            let line=Line::from(vec![Span::raw(if selected{"> "}else{"  "}),
                column(name,title.saturating_sub(1),emphasis),Span::raw(" "),
                column(kind,client,themed(color,Color::Cyan)),column(status,state,themed(color,tint)),column(&updated,time,muted)]);
            let style = if index == self.selected {
                if color { Style::default().bg(Color::Rgb(43, 79, 91)).fg(Color::White) }
                else { Style::default().add_modifier(Modifier::REVERSED) }
            } else { Style::default() };
            f.render_widget(Paragraph::new(line).style(style), rect);
            buttons.push((rect, Click::ReopenRow(index)));
            y += 1;
        }
    }
}

#[test]
fn history_filter_uses_exact_selected_identity() {
    let mut p=Picker::scan(".".into(),".".into(),vec![],true).unwrap();
    let rows=["First","Second"].into_iter().map(|name|history::Row{role_hint:None,
        key:history::Key{client:history::Client::Codex,id:name.into(),log:None},
        title:name.into(),updated:0,availability:Availability::Ready
    }).collect();
    p.history=Some(Ok(Catalog{rows,unavailable:vec![]}));
    for c in "/sec".chars(){assert!(p.search(super::K::Char(c)))}
    assert_eq!(p.len(),1);
    assert_eq!(p.filtered(p.history.as_ref().unwrap().as_ref().unwrap()).next().unwrap().key.id,"Second");
    assert!(p.search(super::K::Esc));
    assert_eq!(p.len(),2);
}

#[test]
fn source_needs_exact_live_conversation() {
    let mut chat = history::Row {role_hint:None,
        key: history::Key { client: history::Client::Codex, id:"one".into(), log:None },
        title:"Example".into(), updated:0, availability:Availability::ClientLock,
    };
    let mut windows = [external::Row {
        project:".".into(), source:"herdr".into(), id:"pane".into(), name:"codex".into(),
        instance:r#"["term","codex","two"]"#.into(), status:"idle".into(), claimed:false,
    }];
    assert!(source_hint(&chat,&windows).contains("unknown"));
    windows[0].instance=r#"["term","codex","one"]"#.into();
    assert!(source_hint(&chat,&windows).contains("Herdr"));
    windows[0].status="unavailable".into();
    assert!(source_hint(&chat,&windows).contains("unknown"));
    chat.availability=Availability::Ready;
    assert_eq!(source_hint(&chat,&windows),"");
}

#[test]
fn occupied_claude_opens_reader_without_launching_a_client(){
    let mut p=Picker::scan(".".into(),".".into(),vec![],true).unwrap();
    for availability in [Availability::ClientLock,Availability::Unverified]{
        p.history=Some(Ok(Catalog{rows:vec![history::Row{role_hint:None,
            key:history::Key{client:history::Client::Claude,id:"test".into(),log:None},
            title:"draw".into(),updated:0,availability
        }],unavailable:vec![]}));
        p.resume(Path::new("."),(24,80),false).unwrap();
        assert!(p.snapshot.is_some() && p.launch.is_none());
        p.close_view();
    }
}

#[test]
fn picker_columns_keep_titles_and_click_targets_aligned(){
    use ratatui::{Terminal,backend::TestBackend};
    let mut p=Picker::scan(".".into(),".".into(),vec![],true).unwrap();
    p.scanning=false;
    p.history=Some(Ok(Catalog{unavailable:vec![],rows:[history::Client::Codex,history::Client::Agy].into_iter().enumerate().map(|(i,client)|history::Row{
        key:history::Key{client,id:i.to_string(),log:None},
        title:if i==0{"draw".into()}else{"中文复核".repeat(50)},role_hint:None,updated:0,
        availability:if i==0{Availability::Ready}else{Availability::InMaid}
    }).collect()}));
    for width in [24,36,48,64,120]{
        let mut term=Terminal::new(TestBackend::new(width,12)).unwrap();
        let mut buttons=vec![];
        term.draw(|f|p.draw(f,f.area(),width>48,&mut buttons)).unwrap();
        let b=term.backend().buffer();
        let pos=|i|buttons.iter().find(|(_,c)|*c==Click::ReopenRow(i)).unwrap().0.y;
        assert_eq!(b[(2,pos(0))].symbol(),"d");
        assert_eq!(b[(2,pos(1))].symbol(),"中");
        let text=|y:u16|(0..width).map(|x|b[(x,y)].symbol()).collect::<String>();
        assert!(text(pos(1)).contains(".."));
        assert!(text(pos(1)).contains("In MAID"));
        if width>=48{
            let col=(0..width).find(|&x|b[(x,pos(0))].symbol()=="C").unwrap();
            assert_eq!(b[(col,pos(1))].symbol(),"A");
        }
    }
}
