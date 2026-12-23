use crate::host::Policy;
#[path="reader.rs"] mod reader;
#[path="changes.rs"] mod changes;
#[path="workspace.rs"] mod workspace;
#[path="center.rs"] mod center;
use unicode_segmentation::UnicodeSegmentation;
#[path="forms.rs"] mod forms;
#[path="resume_picker.rs"] mod resume_picker;
use crate::{ledger, projects, external, host::{Host, Info, UpgradeBlocker}};
use resume_picker::{Picker, Section};
use anyhow::{ensure, Context, Result};
use crossterm::{event::{self, DisableMouseCapture, EnableMouseCapture, Event, KeyCode as K, KeyEvent, KeyEventKind, KeyModifiers as Mod, MouseEventKind}, execute, terminal::*};
use ratatui::{backend::CrosstermBackend, layout::Rect, style::{Color, Modifier, Style}, text::{Line, Span}, widgets::{Block, BorderType, Borders, Paragraph, Wrap}, Frame, Terminal};
use std::{io::{self, IsTerminal}, path::{Path,PathBuf}, sync::{mpsc, Arc, Mutex}, time::{Duration,Instant}};

#[derive(Clone,Copy,PartialEq,Debug)]
enum Node { AddProject, Secretary, Project(usize), Window(usize) }
struct Win { starts_new:bool, p:usize, name:String, id:String, kind:String, role:String, alive:bool, receive_left:u64, policy:crate::host::Policy, agy_busy:bool, secretary:bool, external:Option<external::Row>, body:String, visible:bool, screen:Option<vt100::Parser>, output_unavailable:bool, cursor_position:Option<(u16,u16)>, hide_cursor:bool, alternate_screen:bool, mouse_mode:bool, displayed_scroll:usize, max_scroll:usize, size:(u16,u16) }
impl Win {
    fn starts_new_chat(&self)->bool {
        self.kind.starts_with("recovery-new-") || (!self.alive && self.starts_new)
    }
    fn managed_live(&self)->bool{
        self.visible && self.alive && self.external.is_none() && !self.kind.starts_with("recovery-")
    }
}
const RECEIVE_COUNTS:[u64;7]=[1,2,3,5,10,20,0];
const RECEIVE_MINUTES:[u64;6]=[5,10,30,60,1,0];
#[derive(PartialEq)]
struct ReceiveChoice { mode:usize, ai:bool, count:usize, time:usize, field:usize, multiple:bool }
impl ReceiveChoice {
    fn options(&self)->&'static [&'static str] {
        if self.ai { &["Automatic","When idle","Manual","Disabled","Allow limited"] }
        else { &["Manual","Disabled","Allow limited"] }
    }
    fn limited(&self)->bool {self.mode+1==self.options().len()}
    fn policy(&self)->Option<Policy>{
        [Policy::Automatic,Policy::Idle,Policy::Manual,Policy::Disabled].get(self.mode+if self.ai{0}else{2}).copied()
    }
    fn adjust(&mut self,key:K) {
        match self.field {
            0=>self.mode=step(self.mode,self.options().len(),key),
            1 if self.multiple=>self.count=step(self.count,RECEIVE_COUNTS.len(),key),
            2=>self.time=step(self.time,RECEIVE_MINUTES.len(),key),
            _=>{},
        }
    }
}
#[derive(PartialEq)]
enum ConfirmTarget {
    Manage {id:String,task:String,queued:bool,back:Box<center::View>},
    RestartPi {id:String,saved:String,focused:bool},
    Conversation(String),
    Project(String, PathBuf),
    Receive { id: String, focused: bool, choice:ReceiveChoice },
    Receipt { id:String, task:String, focused:bool },
}

impl ConfirmTarget {
    fn return_page(&self) -> Page {
        if let Self::Manage{back,..}=self{return Page::Center(*back.clone())}
        if matches!(self, Self::RestartPi{focused:true,..}|Self::Receive { focused: true, .. }|Self::Receipt { focused: true, .. }) {
            Page::Conversation
        } else {
            Page::Home
        }
    }
}
enum Page { Reader(reader::View), Skills(String,String,serde_json::Value,u16), Reply(String,u16,bool), Changes(changes::View), Center(center::View), Send(String,String,String,usize), Home, Conversation, Help(u16), Edit([String;3],usize), Transfer(usize), TransferNew(usize,usize,bool,usize), ConfirmX(String, bool, ConfirmTarget), Reopen(Picker), New(usize), Setup(PathBuf,usize,bool), SecBrowse(PathBuf,usize,Vec<PathBuf>,PathBuf,usize), SecPath(String,PathBuf,usize), Folder(PathBuf,usize,Vec<PathBuf>) }
#[derive(Clone,Copy,Debug,PartialEq)]enum Click{AfterMove(bool),Restore(bool),SavedHistory,ReadOnly,StartTyping,TakeInput,RemoteMode,Document(usize),SkillToggle,BrowseRow(usize),Address,Client(usize),Mode(usize),Cycle(bool),Restart,Shell,InboxRead,InboxOpen,ManageTask,Inbox,ReadReply,OtherFolder,CenterRow(usize),SwitchPane,Field(usize),NewTarget,NativeResume,Open,Role,Transfer,SendTask,Close,Submit,Target,Message,ImportTask,ImportNote,Ready,StopReceiving,ReviewReceipt,ReceiveField(usize,bool),Confirm,Cancel,ReopenRefresh,ReopenSection(Section),ReopenRow(usize)}
fn clean_message(v:&str)->String{v.chars().filter_map(|c|if matches!(c,'\n'|'\r'|'\t'){Some(' ')}else if c.is_control(){None}else{Some(c)}).collect()}
// Byte offsets always point to extended grapheme boundaries. A fresh field opens at its end.
fn text_field(page:&mut Page)->Option<(&mut String,usize)> {
    match page {
        Page::Send(_,_,v,1)=>Some((v,0)),
        Page::Edit(vals,j)=>Some((&mut vals[*j],1+*j)),
        Page::SecPath(v,..)=>Some((v,4)),
        _=>None,
    }
}
fn boundary_at_or_after(text:&str,at:usize)->usize {
    if at>=text.len(){return text.len()}
    text.grapheme_indices(true).map(|(i,_)|i).find(|&i|i>=at).unwrap_or(text.len())
}
// ConPTY can strip bracketed-paste markers and report CRLF as two
// independent Enter presses. Collect the burst before dispatching shortcuts.
// ConPTY can encode smart quotes as Alt-code completions (release only).
// Normalize before burst collection, without duplicating paired key events.
#[derive(Default)]
struct QuoteKeys(std::collections::HashSet<char>);
impl QuoteKeys {
    fn normalize(&mut self,mut event:Event)->Event {
        match &mut event {
            Event::FocusLost=>self.0.clear(),
            Event::Key(k)=>if let K::Char(c @ ('‘'|'’'|'“'|'”'))=k.code {
                if k.kind==KeyEventKind::Release {
                    if !self.0.remove(&c) && k.modifiers.is_empty(){k.kind=KeyEventKind::Press;}
                }else{self.0.insert(c);}
            },
            _=>{}
        }
        event
    }
}
#[test]
fn quote_completion_does_not_duplicate_real_key_presses(){
    let mut quotes=QuoteKeys::default();
    let mut text=String::new();
    for c in "‘’“”".chars(){
        for kind in [KeyEventKind::Press,KeyEventKind::Release,KeyEventKind::Release]{
            let event=Event::Key(KeyEvent::new_with_kind(K::Char(c),Mod::NONE,kind));
            if let Some(ch)=paste_char(&quotes.normalize(event)){text.push(ch)}
        }
    }
    assert_eq!(text,"‘‘’’““””");
    for code in [K::Char('a'),K::Enter,K::Esc]{
        let e=Event::Key(KeyEvent::new_with_kind(code,Mod::NONE,KeyEventKind::Release));
        assert_eq!(quotes.normalize(e.clone()),e);
    }
}
fn paste_char(e:&Event)->Option<char>{
    let Event::Key(k)=e else{return None};
    if k.kind==KeyEventKind::Release{return None}
    match k.code {
        K::Char(c) if !c.is_control() && !k.modifiers.intersects(Mod::CONTROL|Mod::ALT)=>Some(c),
        K::Enter if k.modifiers.is_empty()=>Some('\r'),
        K::Enter if k.modifiers==Mod::CONTROL=>Some('\n'),
        K::Tab if k.modifiers.is_empty()=>Some('\t'),
        _=>None,
    }
}
fn collect_paste(first:Event,pending:&mut Option<Event>,mut next:impl FnMut(Duration)->Result<Option<Event>>)->Result<Event>{
    let Some(c)=paste_char(&first) else{return Ok(first)};
    let mut text=c.to_string();
    loop {
        let wait=if text.len()>1 || c.is_control(){Duration::from_millis(12)}else{Duration::from_millis(2)};
        let Some(e)=next(wait)? else{break};
        if matches!(&e,Event::Key(k) if k.kind==KeyEventKind::Release){continue}
        let Some(ch)=paste_char(&e) else{*pending=Some(e);break};
        if text.len()<=65536{text.push(ch)}
    }
    if text.len()==c.len_utf8(){return Ok(first)}
    Ok(Event::Paste(text))
}

fn multiline_text(value:&str)->String{
    value.replace("\r\n","\n").replace('\r',"\n").replace('\t',"    ")
        .chars().filter(|&c|c=='\n'||!c.is_control()).collect()
}
fn paste_into_client(a:&mut App,value:&str)->Result<()>{
    ensure!(value.len()<=65536,"Paste too long. Nothing sent.");
    let i=a.window().context("No active conversation")?;
    let w=&a.wins[i];
    ensure!(a.typing && w.alive && !w.output_unavailable && w.external.is_none(),"Input unavailable");
    let text=multiline_text(value);
    ensure!(text.len()<=65536,"Paste too long. Nothing sent.");
    if text.contains('\n'){
        a.host.paste(&w.id,&text)?;
        a.scroll_to_live();
    }else if !text.is_empty(){a.host.input(&w.id,text.as_bytes())?;a.scroll_to_live();}
    Ok(())
}
fn paste_draft(a:&mut App,value:&str){
    if matches!(a.page,Page::Conversation) && !a.typing && a.window().is_some_and(|i|a.wins[i].managed_live()){
        a.note="Not pasted. Enter to type, then paste again.".into();
        return
    }
    if a.save_focus{return}
    let Some((text,field))=text_field(&mut a.page) else{return};
    let value=match field {
        0=>multiline_text(value),
        4=>value.trim_end_matches(['\r','\n']).to_owned(),
        _=>clean_message(&value.replace("\r\n","\n")),
    };
    if field==0 && text.len()+value.len()>16000 {a.note="Message too long".into();return}
    if (1..4).contains(&field) && text.chars().count()+value.chars().count()>800 {
        a.note="Paste exceeds 800 characters. Field unchanged.".into();return
    }
    let at=a.carets[field].min(text.len());
    text.insert_str(at,&value);
    // Inserting a base before an existing combining mark can join both clusters.
    let after=at+value.len();
    a.carets[field]=boundary_at_or_after(text,after);
}
fn draft_key(a:&mut App,k:KeyEvent)->bool {
    if a.save_focus{return false}
    let Some((text,field))=text_field(&mut a.page) else{return false};
    let at=a.carets[field].min(text.len());
    let prev=||text[..at].grapheme_indices(true).next_back().map_or(0,|(i,_)|i);
    let next=||at+text[at..].graphemes(true).next().map_or(0,str::len);
    a.carets[field]=match k.code {
        K::Left=>prev(), K::Right=>next(), K::Home=>0, K::End=>text.len(),
        K::Backspace=>{let start=prev();text.replace_range(start..at,"");boundary_at_or_after(text,start)},
        K::Delete=>{let end=next();text.replace_range(at..end,"");boundary_at_or_after(text,at)},
        K::Char(c) if !c.is_control() && !k.modifiers.intersects(Mod::CONTROL|Mod::ALT)=>{
            paste_draft(a,c.encode_utf8(&mut [0;4]));return true
        }
        K::Enter if k.modifiers.contains(Mod::CONTROL) && field!=4=>{paste_draft(a,if field==0{"\n"}else{" "});return true}
        _=>return false,
    };
    true
}
fn destination(a:&App,id:&str)->String{a.wins.iter().find(|w|w.id==id).map(|w|format!("{} / {}",if w.secretary{"Global"}else{&a.projects[w.p].0},a.caption(w))).unwrap_or_else(||"No available window".into())}
// These rows are still on the live PTY screen; only this frontend has clipped
// them. Pan through them before requesting older terminal history from the host.
#[derive(Default)]
struct ViewportPan { offset:usize, limit:usize }
impl ViewportPan {
    fn slide(&mut self,history:&mut usize,history_limit:usize,down:bool,lines:usize){
        *history=(*history).min(history_limit);
        self.offset=self.offset.min(self.limit);
        if down {
            let from_history=lines.min(*history);
            *history-=from_history;
            self.offset=self.offset.saturating_sub(lines-from_history);
        } else {
            let on_screen=lines.min(self.limit-self.offset);
            self.offset+=on_screen;
            *history=history.saturating_add(lines-on_screen).min(history_limit);
        }
    }
}
struct App { close_source:bool, layout:workspace::Layout, hub:center::Hub, upgrade_blockers:std::collections::BTreeMap<String, UpgradeBlocker>, available:Option<String>, sidebar_width:Option<u16>, carets:[usize;5], picker_area:Rect, viewport:Rect, project_area:Rect, compact:bool, launch_size:(u16,u16), folder_choices:Vec<PathBuf>, envelopes:Vec<serde_json::Value>,delivery_mode:usize,buttons:Vec<(Rect,Click)>, folded:bool, demo:bool, cancel_focus:bool, save_focus:bool, address_back:Option<Box<Page>>, projects:Vec<(String,PathBuf)>, wins:Vec<Win>, selected:Node, page:Page, typing:bool, scroll:usize, pan:ViewportPan, note:String, color:bool, original:[String;3], host:Host, index:PathBuf, state:PathBuf, clients:Vec<String>, awaiting:Option<String> }
impl App {
    fn display_name<'a>(&self, w: &'a Win) -> &'a str {
        fn stem(name: &str) -> &str {
            match name.rsplit_once(" #") {
                Some((base, n)) if !base.is_empty() && !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) => base,
                _ => name,
            }
        }
        let base = stem(&w.name);
        if base != w.name && self.wins.iter().any(|other|
            other.visible && other.id != w.id && other.p == w.p && other.secretary == w.secretary
            && stem(&other.name).eq_ignore_ascii_case(base)
            && other.role.trim().eq_ignore_ascii_case(w.role.trim())
        ) { &w.name } else { base }
    }

    fn caption(&self, w: &Win) -> String {
        let name = self.display_name(w);
        let role = w.role.trim();
        if role.is_empty() { name.to_owned() } else { format!("{name} [{role}]") }
    }

    fn tree(&self)->Vec<Node> {
        let mut v=vec![Node::Secretary];
        for p in 0..self.projects.len(){v.push(Node::Project(p));v.extend(self.wins.iter().enumerate().filter(|(_,w)|w.p==p && w.visible && !w.secretary).map(|(i,_)|Node::Window(i)));}
        v.push(Node::AddProject);v
    }
    fn window(&self)->Option<usize>{match self.selected{Node::Window(i)=>Some(i),Node::Secretary=>self.wins.iter().rposition(|w|w.secretary && w.alive).or_else(||self.wins.iter().rposition(|w|w.visible && w.secretary && (w.kind.starts_with("recovery-") || w.id.starts_with("native-")))),_=>None}}
    fn waiting_receipt(&self)->Option<(&str,&str)>{
        if !self.host.receipt_review{return None}
        let w=self.wins.get(self.window()?)?;
        if !w.visible || !w.alive || w.external.is_some(){return None}
        let mut awaiting=self.envelopes.iter().filter(|task|task["to"]==w.id && task["status"]=="sent");
        let task=awaiting.next()?.get("task_id")?.as_str()?;
        if awaiting.next().is_some(){return None}
        Some((&w.id,task))
    }
    fn review_receipt(&mut self)->Result<()>{
        ensure!(!self.typing,"Release input before reviewing the receipt");
        let (id,task)=self.waiting_receipt().context("This window has no single task awaiting its receipt")?;
        let target=ConfirmTarget::Receipt{id:id.into(),task:task.into(),focused:matches!(self.page,Page::Conversation)};
        self.page=Page::ConfirmX("Stop waiting for this receipt? Check the target first. This sends no input and does not stop the client. Queued tasks need fresh permission.".into(),false,target);
        Ok(())
    }
    fn confirm_target(&self)->Option<ConfirmTarget>{
        if let Some(i)=self.window(){let w=self.wins.get(i)?;return w.visible.then(||ConfirmTarget::Conversation(w.id.clone()))}
        if let Node::Project(p)=self.selected{let (key,root)=self.projects.get(p)?;return Some(ConfirmTarget::Project(key.clone(),root.clone()))}
        None
    }
    fn secretary_setup(&mut self){
        let(p,c)=load_secretary(&self.state,&self.index,&self.clients);
        self.folder_choices=secretary_choices(&self.index,&p);
        self.page=Page::Setup(p,c,false);
    }
    fn project(&self)->Option<usize>{match self.selected{Node::Project(p)=>Some(p),Node::Window(i)=>Some(self.wins[i].p),_=>None}}
    fn targets(&self,i:usize)->Vec<usize>{self.wins.iter().enumerate().filter(|(j,w)|*j!=i && !w.secretary && w.managed_live()).map(|(j,_)|j).collect()}
    fn top_scroll(&self)->bool{matches!(self.selected,Node::Project(_)) || self.window().is_some_and(|i|self.wins[i].external.is_some())}
    fn at_live_edge(&self)->bool{self.scroll==0 && self.pan.offset==0}
    fn scroll_to_live(&mut self){self.scroll=0;self.pan.offset=0;}
    fn slide(&mut self,down:bool,n:usize){
        let limit=match self.selected{
            Node::Project(p)=>self.wins.iter().filter(|w|w.p==p && w.visible && !w.secretary).count().saturating_sub(self.project_area.height.saturating_sub(6).max(1) as usize),
            _=>self.window().map_or(0,|i|self.wins[i].max_scroll),
        };
        if self.window().is_some() && !self.top_scroll(){
            self.pan.slide(&mut self.scroll,limit,down,n);
            return
        }
        // Start from a reachable position in either direction. Extra wheel
        // ticks at a boundary must not accumulate behind the visible edge.
        let current=self.scroll.min(limit);
        self.scroll=if down==matches!(self.selected,Node::Project(_)){current.saturating_add(n).min(limit)}else{current.saturating_sub(n)};
    }
    fn navigate(&mut self,n:Node){self.layout.input_offer=None;self.selected=n;self.typing=false;self.scroll=0;self.pan=ViewportPan::default();self.note.clear();}
    fn recovery(&self)->Option<usize>{
        self.window().filter(|&i| {
            let w=&self.wins[i];
            w.external.is_none() && w.visible && (!w.alive || w.kind.starts_with("recovery-"))
                && !self.typing && self.layout.find.is_none() && matches!(self.page,Page::Home|Page::Conversation)
        })
    }
    fn release_input(&mut self)->Result<()>{
        if std::mem::take(&mut self.typing){
            if let Some(i)=self.window(){self.host.release(&self.wins[i].id)?;}
        }
        Ok(())
    }
    fn enable_typing(&mut self,i:usize)->Result<()> {
        let w=&self.wins[i];
        if !self.typing && w.alive && w.external.is_none() && !w.output_unavailable {
            self.layout.input_offer=None;
            if let Err(e)=self.host.acquire(&w.id){
                if !e.to_string().contains("Input belongs to another window"){return Err(e)}
                if let Ok(owner)=self.host.input_owner(&w.id){
                    if let Some(ticket)=owner["ticket"].as_str(){
                        self.layout.input_offer=Some((w.id.clone(),ticket.to_owned()));
                        anyhow::bail!("Input in use. F6 to take over.")
                    }
                }
                anyhow::bail!("Ctrl+] in other window, then Enter here")
            }
            self.typing=true;
        }
        Ok(())
    }
    fn offered_input(&self)->bool{
        !self.typing && matches!(self.page,Page::Conversation) && self.layout.find.is_none() &&
        self.window().is_some_and(|i|{
            let w=&self.wins[i];
            w.alive && !w.output_unavailable && w.external.is_none() &&
                self.layout.input_offer.as_ref().is_some_and(|(id,_)|id==&w.id)
        })
    }
    fn check_input(&mut self)->bool{
        if !self.typing{return false}
        let Some(i)=self.window() else{return false};
        if self.host.input_owner(&self.wins[i].id).is_ok_and(|v|v["mine"]==false){
            self.typing=false;
            workspace::stop_drag(self);
            self.note="Input moved to another window. Enter to retry.".into();
            return true
        }
        false
    }
    fn open_conversation(&mut self,i:usize){
        if self.window()!=Some(i){self.navigate(Node::Window(i));}
        self.page=Page::Conversation;
        self.typing=false;
        self.note.clear();
    }
    fn child_geometry(&self)->Option<(String,(u16,u16))>{
        // A remote reader reflows the shared grid locally. Even a non-claiming
        // fit would take ownership if nobody currently owns the PTY size.
        if remote_active(self) && !self.typing{return None}
        let w=&self.wins[self.window()?];
        if let Page::Reader(v)=&self.page{
            let rows=v.chat.height.saturating_sub(2);
            let cols=v.chat.width.saturating_sub(2);
            return (w.managed_live() && w.alternate_screen && !w.output_unavailable
                && self.host.view_resize && rows>=8 && cols>=32)
                .then(||(w.id.clone(),(rows,cols)))
        }
        if !matches!(self.page,Page::Home | Page::Conversation){return None}
        (w.alive && w.external.is_none() && !w.output_unavailable && !self.viewport.is_empty())
            .then(||(w.id.clone(),w.size))
    }
    fn snapshot_request(&self)->Option<(String,usize)>{
        if self.recovery().is_some(){return None}
        if remote_active(self) && self.viewport.is_empty()
            && !matches!(&self.page,Page::Reader(v) if !v.chat.is_empty()){
            return None
        }
        let w=&self.wins[self.window()?];
        w.external.is_none().then(||(w.id.clone(),self.scroll))
    }
    // Even an empty terminal diff writes cursor and synchronized-update escapes.
    // Keep applying the polls (including restore and reconnect bookkeeping), but
    // avoid flushing the remote terminal when the visible state cannot change.
    fn poll_needs_draw(&self,update:&Update)->bool{
        if !remote_active(self){return true}
        match update {
            Update::Tasks(tasks)=>*tasks!=self.envelopes,
            Update::External(root,rows) if rows.is_empty()=>{
                self.wins.iter().any(|w| w.visible && w.external.is_some()
                    && self.projects.get(w.p).is_some_and(|(_,path)|path==root))
            }
            Update::Roster(rows)=>{
                self.awaiting.is_some() || self.wins.iter().filter(|w|w.visible && w.external.is_none()).count()!=rows.len()
                    || rows.iter().any(|row|{
                        self.hub.activity.get(&row.id)!=Some(&row.activity)
                            || !self.wins.iter().any(|w|w.id==row.id && w.visible && w.external.is_none()
                                && w.kind==row.kind && w.alive==row.alive && w.starts_new==row.starts_new && w.policy==row.policy
                                && w.receive_left==row.receive_left)
                    })
            }
            _=>true,
        }
    }
    fn should_fit_child(&self)->bool{
        let Some((_,(rows,cols)))=self.child_geometry() else{return false};
        let w=&self.wins[self.window().unwrap()];
        if !self.at_live_edge() || w.displayed_scroll!=0{return false}
        let Some((old_rows,old_cols))=w.screen.as_ref().map(|p|p.screen().size()) else{return false};
        if self.typing { (rows,cols)!=(old_rows,old_cols) }
        else { self.host.view_resize && (rows>old_rows || cols>old_cols || (w.alternate_screen && rows>=8 && cols>=32 && (rows,cols)!=(old_rows,old_cols))) }
    }
}
fn themed(enabled:bool,c:Color)->Style{if enabled{Style::default().fg(c)}else{Style::default()}}
fn status_style(color:bool,status:&str)->Style {
    themed(color,match status {
        "Working"|"running"|"done"=>Color::Green,
        "Idle"|"sent"=>Color::Cyan,
        "Exited"=>Color::DarkGray,
        "Error"|"failed"=>Color::LightRed,
        "Occupied"|"Approval"|"Needs input"|"queued"|"Unknown"=>Color::Yellow,
        _=>Color::Gray,
    })
}
fn fit_label(text: &str, width: usize) -> String {
    let span = Span::raw(text);
    if span.width() <= width { return text.to_owned(); }
    let tail = if width >= 3 { ".." } else { "" };
    let mut left = width - tail.len();
    let mut out = String::new();
    for g in span.styled_graphemes(Style::default()) {
        let n = Span::raw(g.symbol).width();
        if n > left { break; }
        out.push_str(g.symbol);
        left -= n;
    }
    out.push_str(tail);
    out
}

fn fit_window_name(name: &str, width: usize) -> String {
    if Span::raw(name).width() > width {
        if let Some((stem, number)) = name.rsplit_once(" #") {
            let tail = number.len() + 2;
            if !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit()) && width >= tail + 3 {
                return format!("{} #{number}", fit_label(stem, width - tail));
            }
        }
    }
    fit_label(name, width)
}

// Keep the role visible alongside the session number, even when the name is long.
fn conversation_label(name: &str, role: &str, project: Option<&str>, width: usize, color: bool) -> Line<'static> {
    let name_width = Span::raw(name).width();
    let project_width = project.map_or(0, |p| Span::raw(p).width() + 3);
    let role = role.trim();
    let role_width = if role.is_empty() { 0 } else { Span::raw(role).width() + 3 };
    let role_space = if name_width + project_width + role_width <= width {
        role_width
    } else {
        let room = width.saturating_sub(name_width.min(7) + project_width.min(7));
        if role_width <= room { role_width }
        else if room >= 4 { room.min((width / 2).max(4)) }
        else { role_width.min(width.saturating_sub(name_width.min(6)).min(7)) }
    };
    let badge = if role_space >= 4 {
        let label = fit_label(role, role_space - 3);
        if label.is_empty() { String::new() } else { format!(" [{label}]") }
    } else { String::new() };
    let left = width.saturating_sub(Span::raw(&badge).width());
    let mut spans = Vec::new();
    let room = left.saturating_sub(name_width.min(8));
    let spent = if let Some(p) = project.filter(|_| room >= 4) {
        let text = format!("{} / ", fit_label(p, room.saturating_sub(3)));
        let used = Span::raw(&text).width();
        spans.push(Span::raw(text));
        used
    } else { 0 };
    spans.push(Span::raw(fit_window_name(name, left.saturating_sub(spent))));
    if !badge.is_empty() {
        spans.push(Span::styled(badge, themed(color, Color::Rgb(167, 209, 218))));
    }
    Line::from(spans)
}

fn target_label(a: &App, id: &str, width: usize) -> Option<Line<'static>> {
    let w = a.wins.iter().find(|w| w.id == id)?;
    let project = if w.secretary { Some("Global") } else { a.projects.get(w.p).map(|p| p.0.as_str()) };
    Some(conversation_label(a.display_name(w), &w.role, project, width, a.color))
}

const SHELL_BG:Color=Color::Rgb(23,32,40);
const FOCUS_BG:Color=Color::Rgb(43,79,91);
const FOCUS_BORDER:Color=Color::Rgb(109,166,182);
const PASSIVE_BORDER:Color=Color::Rgb(73,92,104);
const PASSIVE_TEXT:Color=Color::Rgb(143,163,175);
fn panel(title:&str,color:bool)->Block<'_>{Block::default().style(if color{Style::default().bg(SHELL_BG)}else{Style::default()}).borders(Borders::ALL).border_type(BorderType::Rounded).border_style(themed(color,Color::Rgb(95,139,151))).title(Span::styled(title,themed(color,Color::Cyan).add_modifier(Modifier::BOLD)))}
fn col(c:vt100::Color)->Color{match c{vt100::Color::Default=>Color::Reset,vt100::Color::Idx(i)=>Color::Indexed(i),vt100::Color::Rgb(r,g,b)=>Color::Rgb(r,g,b)}}
#[cfg(test)]
fn grid(f:&mut Frame,area:Rect,s:&vt100::Screen,color:bool,preview:bool){
    grid_window(f,area,s,color,preview,&mut ViewportPan::default(),false);
}
fn grid_window(f:&mut Frame,area:Rect,s:&vt100::Screen,color:bool,preview:bool,pan:&mut ViewportPan,history:bool) {
    let (rows,cols)=s.size();
    let has=|y| (0..cols).any(|x|s.cell(y,x).is_some_and(|c|c.has_contents() || c.bgcolor()!=vt100::Color::Default));
    if area.width == 0 || area.height == 0{return}
    let first=if preview{(0..rows).find(|&y|has(y)).unwrap_or(0)}else{0};
    // Host history starts at the top of its returned frame. On the live
    // frame, reveal clipped rows from the bottom up without changing the PTY.
    let mut window_start=|len:usize|{
        if history{return 0}
        pan.limit=len.saturating_sub(area.height as usize);
        pan.offset=pan.offset.min(pan.limit);
        pan.limit-pan.offset
    };
    if cols>area.width {
        // An older or shared PTY may still be wider than this view. Remove
        // only the blank margin shared by every non-rule row, never text.
        let margin=(first..rows).filter_map(|y|{
            let start=(0..cols).find(|&x|s.cell(y,x).is_some_and(|c|!c.contents().trim().is_empty()))?;
            if (start..cols).all(|x|s.cell(y,x).is_some_and(|c|c.contents().trim_matches([' ','─','━','═']).is_empty())){None}else{Some(start)}
        }).min().unwrap_or(0);
        let margin=if margin>=8 {margin}else{0};
        let mut visual=Vec::new();
        let last=(first..rows).rev().find(|&y|has(y)).unwrap_or(first);
        let mut line=Vec::new();let mut dx=0;
        for y in first..=last{
            let end=(0..cols).rev().find(|&x|s.cell(y,x).is_some_and(|c|!c.contents().trim_end_matches(' ').is_empty()||c.is_wide_continuation())).map_or(0,|x|x+1);
            // Some full-screen clients erase to the right edge with spaces.
            // A wrap flag on padding must not turn it into multiple blank lines.
            let continues=y<last && s.row_wrapped(y) && end>=cols.saturating_sub(1);
            // Codex centers its composer on wide terminals. A padded divider
            // should neither wrap nor absorb the prompt on the next row.
            let rule_start=(end>area.width).then(||(0..end).find(|&x|
                s.cell(y,x).is_some_and(|c|!c.contents().trim().is_empty()))).flatten()
                .filter(|&start|(start..end).all(|x|s.cell(y,x).is_some_and(|c|matches!(c.contents().as_str(),"─"|"━"|"═"))));
            let (start,end)=if let Some(x)=rule_start{(x,end.min(x.saturating_add(area.width)))}else if (0..margin).all(|x|s.cell(y,x).is_some_and(|c|c.contents().trim().is_empty())){(margin,end)}else{(0,end)};
            for x in start..end {let Some(c)=s.cell(y,x)else{continue};if c.is_wide_continuation(){continue}
                let w=if c.is_wide() && area.width>1{2}else{1};if dx+w>area.width{visual.push(std::mem::take(&mut line));dx=0}
                line.push((dx,c));dx+=w;
            }
            if !continues || rule_start.is_some() {
                visual.push(std::mem::take(&mut line));
                dx=0;
            }
        }
        let start=window_start(visual.len());
        for (y, row) in visual.iter().skip(start).take(area.height as usize).enumerate() {
            for &(dx, cell) in row {
                let (x, y) = (area.x + dx, area.y + y as u16);
                paint(f, x, y, cell, color);
                // A two-column glyph must never consume the adjacent panel's border.
                if cell.is_wide() && area.width == 1 { f.buffer_mut()[(x,y)].set_symbol("?"); }
            }
        }
        return;
    }
    let last=if rows.saturating_sub(first)>area.height{
        (first..rows).rev().find(|&y|has(y)).map_or(first,|y|y+1)
    }else{rows};
    let first=first+window_start(last.saturating_sub(first) as usize) as u16;
    for y in 0..area.height.min(last.saturating_sub(first)){for x in 0..area.width.min(cols){
        let Some(c)=s.cell(y+first,x)else{continue};if c.is_wide_continuation() || (c.is_wide() && x+1>=area.width){continue}
        paint(f,area.x+x,area.y+y,c,color);
    }}
}
// Native cursor coordinates are VT cells, including wide-character advances.
// During a resize the cached grid may still have the previous geometry.
fn terminal_cursor(area: Rect, size: (u16,u16), position: Option<(u16,u16)>) -> Option<(u16,u16)> {
    let (row,col)=position?;
    (size==(area.height,area.width) && row<area.height && col<area.width)
        .then(||(area.x+col,area.y+row))
}

#[test]
fn narrow_chat_rewraps_soft_lines_but_preserves_hard_breaks(){
    let mut p=vt100::Parser::new(4,8,0);
    p.process("abcdefgh中文\r\nnext".as_bytes());
    let mut t=Terminal::new(ratatui::backend::TestBackend::new(5,4)).unwrap();
    t.draw(|f|grid(f,f.area(),p.screen(),true,false)).unwrap();
    let b=t.backend().buffer();
    assert_eq!(b[(3,1)].symbol(),"中");
    assert_eq!(b[(0,2)].symbol(),"文");
    assert_eq!(b[(0,3)].symbol(),"n");
}
#[test]
fn narrow_upgrade_preview_ignores_wrapped_erase_padding(){
    let mut p=vt100::Parser::new(3,80,0);
    p.process(format!("{:<80}{}","Report","Next").as_bytes());
    assert!(p.screen().row_wrapped(0));
    let mut t=Terminal::new(ratatui::backend::TestBackend::new(20,3)).unwrap();
    t.draw(|f|grid(f,f.area(),p.screen(),true,true)).unwrap();
    let b=t.backend().buffer();
    assert_eq!(b[(0,0)].symbol(),"R");
    assert_eq!(b[(0,1)].symbol(),"N");
}

#[test]
fn wide_centered_frame_reflows_without_wrapped_borders(){
    let mut parser=vt100::Parser::new(4,80,0);
    parser.process(format!("\x1b[1;25H│ 中文 text\r\n{}\x1b[3;25H│ next","─".repeat(80)).as_bytes());
    let mut t=Terminal::new(ratatui::backend::TestBackend::new(32,4)).unwrap();
    t.draw(|f|grid(f,f.area(),parser.screen(),true,false)).unwrap();
    let b=t.backend().buffer();
    assert_eq!(b[(0,0)].symbol(),"│");
    assert_eq!(b[(2,0)].symbol(),"中");
    assert_eq!(b[(31,1)].symbol(),"─");
    assert_eq!(b[(2,2)].symbol(),"n");
}
#[test]
fn terminal_cursor_is_inside_its_viewport() {
    let r=Rect::new(21,4,50,14);
    assert_eq!(terminal_cursor(r,(14,50),Some((2,5))),Some((26,6)));
    assert_eq!(terminal_cursor(r,(14,50),Some((2,50))),None);
    assert_eq!(terminal_cursor(r,(14,60),Some((2,5))),None);
    assert_eq!(terminal_cursor(r,(14,50),None),None);
}

fn paint(f:&mut Frame,x:u16,y:u16,c:&vt100::Cell,color:bool){
        let mut st=Style::default();if color{st=st.fg(col(c.fgcolor())).bg(col(c.bgcolor()));}
        for (set,m) in [(c.bold(),Modifier::BOLD),(c.italic(),Modifier::ITALIC),(c.underline(),Modifier::UNDERLINED),(c.inverse(),Modifier::REVERSED)]{if set{st=st.add_modifier(m)}}
        let glyph=c.contents();f.buffer_mut()[(x,y)].set_symbol(if glyph.is_empty(){" "}else{&glyph}).set_style(st);
}
type Action = (&'static str, &'static str);
// For Home, can_enter means a conversation is available, including read-only
// windows. In Conversation it means the child can accept an input lease.
fn actions(page:&Page, node:Node, save:bool, typing:bool, can_enter:bool)->&'static [Action] {
    match page {
        Page::Home=>match node {
            Node::AddProject=>&[("↑↓","Select"),("Enter","Add project"),("?","Help")],
            Node::Secretary if !can_enter=>&[("↑↓","Select"),("Enter","Setup"),("P","Project"),("?","Help")],
            Node::Secretary=>&[("↑↓","Select"),("Enter","Focus chat"),("S","Setup"),("?","Help")],
            Node::Project(_) if can_enter=>&[("↑↓","Select"),("Enter","Focus chat"),("M","Markdown"),("N","New chat"),("A","Resume / Link"),("Alt+K","Skills"),("Alt+D","Changes")],
            Node::Project(_)=>&[("↑↓","Select"),("M","Markdown"),("N","New chat"),("A","Resume / Link"),("Delete","Remove"),("Alt+K","Skills"),("Alt+D","Changes")],
            Node::Window(_)=>&[("↑↓","Select"),("Enter","Focus chat"),("Alt+E","Role"),("Alt+T","Transfer"),("Delete","Close/unbind")],
        },
        Page::Conversation if typing && !can_enter=>&[("Ctrl+]","Release")],
        Page::Conversation if typing=>&[("Ctrl+]","Read only"),("↑↓","Client"),("Esc","Client"),("Drag","Select")],
        Page::Conversation if can_enter=>&[("Esc","Projects"),("Enter","Type"),("↑↓","Scroll"),("Y","Copy view"),("/","Search"),("Ctrl+B","Sidebar")],
        Page::Conversation=>&[("Esc","Projects"),("↑↓","Scroll"),("Y","Copy view"),("/","Search"),("Ctrl+B","Sidebar")],
        Page::Send(_,_,_,5)=>&[("←→","Button"),("Enter","Select"),("Esc","Cancel")],
        Page::Send(_,_,_,0)=>&[("←→","Target"),("Enter","Message"),("Esc","Cancel"),("↑↓","Field")],
        Page::Send(_,_,_,1)=>&[("Enter","Review"),("Esc","Cancel"),("↑↓","Field"),("←→","Cursor")],
        Page::Send(_,_,_,4)=>&[("Enter","Toggle"),("Esc","Cancel"),("↑↓","Field")],
        Page::Send(..)=>&[("Enter","Fill message"),("Esc","Cancel"),("↑↓","Field")],
        Page::Skills(_,id,..) if id.is_empty()=>&[("Enter","Toggle"),("↑↓","Scroll"),("Esc","Back")],
        Page::Skills(..)=>&[("Enter","Toggle"),("Delete","Inherit"),("↑↓","Scroll"),("Esc","Back")],
        Page::Help(_)=>&[("R","Remote mode"),("Esc","Back"),("↑↓","Scroll"),("PgUp/Dn","Page")],
        Page::Reply(..)=>&[("Esc","Back"),("↑↓","Scroll"),("PgUp/Dn","Page")],
        Page::Folder(..)|Page::SecBrowse(..)=>&[("↑↓","Move"),("←","Parent"),("Enter","Open"),("Ctrl+L","Path"),("Esc","Back")],
        Page::SecPath(..)=>&[("Enter","Use path"),("Esc","Cancel")],
        Page::ConfirmX(..)=>&[("Enter","Confirm"),("Esc","Cancel")],
        Page::Reader(_)|Page::Changes(_)=>&[("Esc","Back")],
        Page::Center(_)=>&[("Tab","View"),("Enter","Open"),("Esc","Back")],
        Page::Reopen(picker) if picker.busy()=>&[],
        Page::Reopen(picker) if picker.len()==0=>&[("Tab","Section"),("Esc","Back")],
        Page::Reopen(picker) if picker.section==Section::Resume && picker.occupied() && picker.selected_client()==Some(crate::history::Client::Claude)=>&[("Enter","Read only"),("Esc","Back"),("Tab","Section")],
        Page::Reopen(picker) if picker.section == Section::Resume=>&[("Enter","Resume"),("Esc","Back"),("Tab","Section"),("↑↓","Move")],
        Page::Reopen(..)=>&[("Enter","Link"),("Esc","Back"),("Tab","Section"),("↑↓","Move")],
        _ if save=>&[("←→","Button"),("Enter","Select"),("Esc","Cancel")],
        Page::Setup(_,_,false)=>&[("Enter","Browse"),("↑↓","Field"),("←→","Project"),("Esc","Back")],
        Page::Transfer(_)=>&[("←→","Target"),("↑↓","Field"),("N","New target"),("Esc","Back")],
        Page::Edit(..)=>&[("↑↓","Field"),("Enter","Review"),("Esc","Cancel")],
        _=>&[("↑↓","Field"),("←→","Choose"),("Enter","Review"),("Esc","Back")],
    }
}
fn action_width((key,label):Action)->usize{
    Line::from(key).width()+Line::from(label).width()+4
}
fn footer(f:&mut Frame, r:Rect, actions:&[Action], color:bool){
    let base=if color{Style::default().bg(Color::Rgb(27,37,44)).fg(Color::Rgb(168,182,190))}else{Style::default()};
    let cap=if color{base.fg(Color::Rgb(192,220,225)).bg(Color::Rgb(49,66,75))}else{base.add_modifier(Modifier::BOLD)};
    let mut spans=vec![];let mut used=0;
    for &(key,label) in actions{
        let cost=action_width((key,label));
        if used+cost>usize::from(r.width){continue}
        spans.extend([Span::styled(format!(" {key} "),cap),Span::styled(format!(" {label} "),base)]);used+=cost;
    }
    f.render_widget(Paragraph::new(Line::from(spans)).style(base),r);
}
// Conversation status shares the footer, never the child viewport.
fn conversation_footer(f:&mut Frame, r:Rect, typing:bool, writable:bool, notice:Option<&str>, color:bool, buttons:&mut Vec<(Rect,Click)>) {
    let all=actions(&Page::Conversation,Node::Secretary,false,typing,writable);
    let notice=notice.filter(|_|r.width>=24);
    let available=if notice.is_some(){r.width-10}else{r.width};
    if !typing && writable && r.height>0 {
        let esc=action_width(all[0]) as u16;
        let width=action_width(all[1]) as u16;
        let x=if esc<=available{esc}else{0};
        if x+width<=available{buttons.push((Rect::new(r.x+x,r.y,width,1),Click::StartTyping));}
    }
    let Some(notice)=notice else {footer(f,r,all,color);return};
    // Keep the focus/lease hints visible when space permits, with room for
    // the message that explains an input denial or a host warning.
    let mut keys=0;
    let mut count=0;
    for &action in all {
        let next=keys+action_width(action) as u16;
        if next>r.width-10{break}
        keys=next;
        count+=1;
    }
    footer(f,r,&all[..count],color);
    let style=if color{Style::default().bg(Color::Rgb(27,37,44)).fg(Color::Rgb(226,183,103))}else{Style::default()};
    let status=Rect::new(r.x+keys,r.y,r.width-keys,r.height);
    f.render_widget(Paragraph::new(fit_label(&notice.replace(['\r','\n']," "),usize::from(status.width))).style(style),status);
}
fn tree_slice(tree:&[Node],a:&App,h:usize)->Vec<Node>{
    if h==0{return vec![]}
    let ix=tree.iter().position(|&n|n==a.selected).unwrap_or(0);
    if ix<h{return tree.iter().copied().take(h).collect()}
    if h==1{return vec![a.selected]}
    let mut out=vec![Node::Secretary];
    let mut start=(ix+1).saturating_sub(h-1);
    if let Node::Window(i)=tree[start] {let parent=Node::Project(a.wins[i].p);if h>=3{out.push(parent);start=(ix+1).saturating_sub(h-2)}}
    out.extend_from_slice(&tree[start..=ix]);out
}
fn panes(area:Rect,full:bool,preferred:Option<u16>)->(Rect,Rect,Rect){
    let footer=Rect::new(area.x,area.y+area.height.saturating_sub(1),area.width,area.height.min(1));
    let h=area.height.saturating_sub(1);
    let lw=if full{0}else{preferred.map_or((area.width/3).clamp(12,34).min(area.width/2), |w| w.max(16).min(area.width.saturating_sub(32)))};
    (Rect::new(area.x,area.y,lw,h),Rect::new(area.x+lw,area.y,area.width-lw,h),footer)
}
fn toolbar(area:Rect,compact:bool,external:bool,live:bool,receiving:bool,review:bool)->Vec<(&'static str,Click,Rect)>{
    let mut cells=Vec::new();let(mut x,mut y)=(0,0);
    for (label,action) in [
        ("[View chat]",Click::Open),
        ("[Send message]",Click::SendTask),
        ("[Receiving]",Click::Ready),
        ("[Stop waiting]",Click::ReviewReceipt),
        ("[Pause]",Click::StopReceiving),
        ("[Edit role]",Click::Role),
        ("[Move role]",Click::Transfer),
        (if external{"[Unlink chat]"}else{"[Close chat]"},Click::Close),
    ]{
        if !review && action==Click::ReviewReceipt{continue}
        if external && action==Click::Transfer{continue}
        let (label,action)=if external && action==Click::SendTask{("[Browse history]",Click::NativeResume)}else{(label,action)};
        if matches!(action,Click::Ready|Click::ReviewReceipt) && (external||!live){continue}
        if action==Click::StopReceiving && (external||!live||!receiving){continue}
        let n=label.len() as u16;if n>area.width{continue}
        let available=if compact && y==0 && area.width>=34{area.width-19}else{area.width};
        if x+n>available{x=0;y+=1;}
        if y>=area.height.saturating_sub(1){break}
        cells.push((label,action,Rect::new(area.x+x,area.y+y,n,1)));x+=n+1;
    }cells
}
// The second row belongs to the toolbar, never cover a project or recovery action.
fn pane_switch(f:&mut Frame,a:&mut App,tree:bool){
    let area=f.area();
    if !a.compact || area.width<16 || area.height<3{return}
    let wide=area.width>=36;
    let label=match (wide,tree){
        (true,true)=>"[  Conversation  ]",(true,false)=>"[    Projects    ]",
        (false,true)=>"[Conversation]",(false,false)=>"[  Projects  ]",
    };
    let height=if wide && !tree && a.recovery().is_none() && a.window().is_some() && area.height>=6{2}else{1};
    let r=Rect::new(area.right()-1-label.len() as u16,area.y,label.len() as u16,height);
    let st=if a.color{Style::default().bg(Color::Rgb(43,79,91)).fg(Color::White)}else{Style::default().add_modifier(Modifier::REVERSED)};
    f.render_widget(Paragraph::new(label).style(st),r);a.buttons.push((r,Click::SwitchPane));
}
fn index_info(index:&Path)->[String;2]{
    [format!("Projects index: {}",projects::friendly_path(index).display()),"Only registered projects appear here. MAID does not scan your drives.".into()]
}
fn recovery_panel(f:&mut Frame,a:&mut App,i:usize,r:Rect,foot:Rect){
    let w=&a.wins[i];
    let fresh=w.starts_new_chat();
    let shell=w.alive && !w.output_unavailable;
    let title=if fresh{"Stopped. No verified history. R starts a new chat."}else if crate::host::registry::mode()=="manual"{"Stopped. Manual recovery: press R."}else{"Stopped. R to restart. Role and task retained."};
    let primary=if fresh{"[R New chat]"}else{"[R Restart]"};
    let mut y=r.y;
    for (label,action) in [(primary,Click::Restart),("[S Use Shell]",Click::Shell),("[A History / Relink]",Click::SavedHistory),("[Alt+E Edit role]",Click::Role),("[Delete Remove]",Click::Close)] {
        if matches!(action,Click::SavedHistory|Click::Role) && w.kind=="shell"{continue}
        if action==Click::Shell && !shell{continue}
        if y>=r.bottom(){break}
        let area=Rect::new(r.x,y,r.width.min(label.len() as u16),1);
        let style=if action==Click::Restart{themed(a.color,Color::Cyan).add_modifier(Modifier::REVERSED|Modifier::BOLD)}
            else{themed(a.color,Color::Gray)};
        f.render_widget(Paragraph::new(label).style(style),area);
        a.buttons.push((area,action));
        y+=1;
    }
    if y<r.bottom(){
        let mut lines=vec![Line::styled(title,themed(a.color,Color::Yellow))];
        if let Some(reason)=a.hub.activity.get(&w.id).filter(|s|s.starts_with("Recovery failed")){
            lines.push(Line::styled(reason.clone(),themed(a.color,Color::LightRed)));
            lines.push(Line::raw("All windows: maid --recovery"));
        }
        if !a.note.is_empty(){lines.push(Line::raw(a.note.clone()));}
        let height=lines.iter().map(|l|l.width().max(1).div_ceil(r.width.max(1) as usize)).sum::<usize>().min(r.height as usize) as u16;
        f.render_widget(Paragraph::new(lines).wrap(Wrap{trim:false}),Rect::new(r.x,y,r.width,r.bottom()-y));
        y=y.saturating_add(height);
    }
    if !fresh && y<r.bottom() && !w.body.is_empty(){
        let area=Rect::new(r.x,y,r.width,r.bottom()-y);
        let limit=crate::transcript::draw_cached(f,area,&w.body,a.color,a.scroll);
        a.scroll=a.scroll.min(limit);
        a.wins[i].max_scroll=limit;
    }
    let actions=[("R",if fresh{"New chat"}else{"Restart"}),("Esc","Projects")];
    footer(f,foot,&actions,a.color);
    let mut x=foot.x;
    for (label,action) in actions.into_iter().zip([Click::Restart,Click::Cancel]){
        let width=action_width(label) as u16;
        if foot.height!=0 && foot.right()-x>=width{
            a.buttons.push((Rect::new(x,foot.y,width,1),action));
            x+=width;
        }
    }
}
fn tree_actions(a:&App)->&'static [Action]{
    if a.recovery().is_some(){return &[("Enter","Recovery"),("↑↓","Select")]}
    let can_enter=a.window().is_some() || matches!(a.selected,Node::Project(p) if
        a.wins.iter().any(|w|w.p==p && w.visible && !w.secretary));
    actions(&Page::Home,a.selected,false,false,can_enter)
}
fn draw(f:&mut Frame,a:&mut App)->(Rect,Vec<Option<Node>>){
    let compact=f.area().width<72;
    // Keep the conversation visible when the split preview is in scrollback.
    // An idle preview still gives way to the project tree in compact mode.
    if compact && !a.compact && matches!(a.page,Page::Home) &&
        !a.viewport.is_empty() && a.window().is_some() && !a.at_live_edge() {
        a.page=Page::Conversation;
    }
    a.compact=compact;
    let result=draw_page(f,a);
    if !a.typing && matches!(a.page,Page::Home|Page::Conversation) && a.layout.find.is_none() && f.area().height>=4 {
        let width=if result.1.is_empty(){f.area().width.saturating_sub(2)}else{result.0.width};
        let count=a.envelopes.iter().filter(|t|center::unread(a,t)).count();
        let label=match count{0=>"[Alt+I Inbox]".to_owned(),1..=99=>format!("[Alt+I Inbox {count}]"),_=>"[Alt+I Inbox 99+]".into()};
        let label=if width>=label.len() as u16{label.as_str()}else{"[Alt+I Inbox]"};
        if width>=label.len() as u16{
            let rect=Rect::new(f.area().x+1,f.area().bottom()-2,label.len() as u16,1);
            let style=themed(a.color,if count>0{Color::Yellow}else{Color::Cyan}).add_modifier(Modifier::BOLD);
            f.render_widget(Paragraph::new(label).style(style),rect);
            a.buttons.push((rect,Click::Inbox));
        }
    }
    result
}
fn draw_page(f:&mut Frame,a:&mut App)->(Rect,Vec<Option<Node>>){
    a.layout.text_area=Rect::default();a.picker_area=Rect::default();a.viewport=Rect::default();a.project_area=Rect::default();
    if let Page::ConfirmX(_, _, target) = &a.page {
        let back = target.return_page();
        let modal=std::mem::replace(&mut a.page,back);
        draw_page(f,a);
        a.page=modal;
        for cell in &mut f.buffer_mut().content {cell.set_style(Style::default().add_modifier(Modifier::DIM));}
        a.buttons.clear();
        a.layout.area=Rect::default();
        a.project_area=Rect::default();
        let receiving=matches!(a.page,Page::ConfirmX(_,_,ConfirmTarget::Receive{..}));
        if let Page::ConfirmX(label,yes,target)=&a.page {
            let choice=if let ConfirmTarget::Receive{choice,..}=target {Some(choice)} else {None};
            let (question,effect)=label.rsplit_once("? ").unwrap_or((label,""));
            let receipt=matches!(target,ConfirmTarget::Receipt{..});
            let screen=f.area();
            let w=screen.width.saturating_sub(2).min(60);
            let cols=w.saturating_sub(4).max(1);
            let (verb,cancel)=if let ConfirmTarget::Manage{queued,..}=target{(if *queued{"Remove"}else{"Stop waiting"},"Keep")}else if receipt && cols>=30{("Stop waiting","Keep waiting")}else if receipt{("Stop","Keep")}
                else{(question.split_whitespace().next().unwrap_or("Confirm"),"Cancel")};
            let q=Paragraph::new(format!("{question}?")).style(Style::default().add_modifier(Modifier::BOLD)).wrap(Wrap{trim:false});
            let effect=match choice.map(|c|c.policy()){
                Some(Some(Policy::Automatic|Policy::Idle))=>"Deliver automatically at an empty, idle prompt. No receipt needed to continue.",
                Some(Some(Policy::Disabled))=>"Reject new messages. Keep queued messages on hold.",
                Some(Some(Policy::Manual))=>"Hold messages until you choose Allow limited at an empty and idle prompt. A queued task can run immediately once allowed.",
                _=>effect,
            };
            let msg=Paragraph::new(effect).wrap(Wrap{trim:false});
            let qh=q.line_count(cols) as u16;
            let h=(qh+msg.line_count(cols) as u16+6+if receiving{3}else{0}).min(screen.height.saturating_sub(1));
            let r=Rect::new((screen.width-w)/2,(screen.height-h)/2,w,h);
            a.viewport=r;
        f.render_widget(ratatui::widgets::Clear,r);
            let border=panel(" Confirm action ",a.color).border_type(BorderType::Double)
                .border_style(themed(a.color,Color::Yellow).add_modifier(Modifier::BOLD));
            f.render_widget(if a.color {border.style(Style::default().fg(Color::White).bg(Color::Rgb(35,55,70)))} else {border},r);
            if h>=4 && w>=6 {
                let x=r.x+2;let y=r.y+1;
                let fields=if receiving {if choice.unwrap().limited(){3.min(h-3)}else{1}} else {0};
                let rows=h-3-fields;let n=qh.min(rows);
                f.render_widget(q,Rect::new(x,y,cols,n));
                let skip=(n+1).min(rows);
                f.render_widget(msg,Rect::new(x,y+skip,cols,rows-skip));
                if let Some(choice)=choice {
                    let count=RECEIVE_COUNTS[choice.count];
                    let time=RECEIVE_MINUTES[choice.time];
                    let count=if count==0 {"Unlimited".into()} else {count.to_string()};
                    let time=if time==0 {"Until stopped".into()} else {format!("{time} min")};
                    let counts=if choice.multiple {format!("Tasks: < {count} >")} else {"Tasks: 1 (single only)".into()};
                    for (i,txt) in [format!("Receive: < {} >",choice.options()[choice.mode]),counts,format!("Ends: < {time} >")].into_iter().take(fields as usize).enumerate() {
                        let rect=Rect::new(x,r.bottom()-2-fields+i as u16,cols,1);
                        let st=if choice.field==i {themed(a.color,Color::Cyan).add_modifier(Modifier::REVERSED)} else {Style::default()};
                        if let Some(left)=txt.find('<'){
                            let left=left as u16;
                            if left<cols{a.buttons.push((Rect::new(x+left,rect.y,1,1),Click::ReceiveField(i,false)));}
                            a.buttons.push((rect,Click::ReceiveField(i,true)));
                        }
                        f.render_widget(Paragraph::new(txt).style(st),rect);
                    }
                }
                let mut bx=x;
                for (name,action,on) in [(verb,Click::Confirm,*yes),(cancel,Click::Cancel,!*yes)] {
                    let txt=format!("[{name}]");let len=(txt.len() as u16).min(r.right().saturating_sub(bx+1));
                    let rect=Rect::new(bx,r.bottom()-2,len,1);
                    let st=if on && choice.is_none_or(|choice|choice.field==3){themed(a.color,Color::Cyan).add_modifier(Modifier::REVERSED|Modifier::BOLD)}else{Style::default()};
                    f.render_widget(Paragraph::new(txt).style(st),rect);
                    a.buttons.push((rect,action));bx+=len+1;
                }
            }
        }
        let (_,_,foot)=panes(f.area(),false,None);
        let actions:&[Action]=if receiving{&[("↑↓","Field"),("←→","Choose"),("Enter","Select"),("Esc","Cancel")]}
            else {&[("Left/Right","Choose"),("Enter","Select"),("Esc","Cancel")]};
        footer(f,foot,actions,a.color);
        return (Rect::default(),vec![])
    }
    a.buttons.clear();let full=matches!(a.page,Page::Conversation);
    let tree_only=a.compact && matches!(a.page,Page::Home) && !a.folded;
    let hidden=if a.compact{!tree_only}else{full && a.folded};
    let (mut left,mut right,foot)=panes(f.area(),hidden,a.sidebar_width);
    if let Some(find)=&a.layout.find {
        a.layout.area=Rect::default();
        find.draw(f,Rect::new(f.area().x,f.area().y,f.area().width,left.height),a.color);
        footer(f,foot,&[("Up/Down","Move"),("Ctrl+C","Copy"),("Esc","Back")],a.color);
        return (Rect::default(),vec![])
    }
    workspace::split(f,a,&mut right);
    if tree_only{left.width=f.area().width;}
    let inner=panel("",a.color).inner(left);
    let mut shown=vec![];
    if !hidden{
        let full=full || matches!(a.page,Page::Reader(_));
        let update=a.available.as_ref().map(|v|format!(" MAID | Update v{v} "));
        let title=update.as_deref().unwrap_or(if a.demo{" MAID [Demo] "}else{" MAID "});
        let b=panel("",a.color);
        let b=if full {
            b.border_style(themed(a.color,PASSIVE_BORDER)).title(Span::styled(title,themed(a.color,PASSIVE_TEXT)))
        }else{
            b.border_style(themed(a.color,FOCUS_BORDER)).title(Span::styled(title,themed(a.color,Color::Cyan).add_modifier(Modifier::BOLD)))
        };
        f.render_widget(b,left);
        let header=inner.height>=3;
        shown=tree_slice(&a.tree(),a,usize::from(inner.height)-usize::from(header)).into_iter().map(Some).collect();
        if header{shown.insert(1,None);}
        for (j,&n) in shown.iter().enumerate(){
            let Some(n)=n else{
                let st=if full{themed(a.color,PASSIVE_TEXT)}else{themed(a.color,Color::Cyan).add_modifier(Modifier::BOLD)};
                f.render_widget(Paragraph::new(format!("Projects ({})",a.projects.len())).style(st),Rect::new(inner.x,inner.y+j as u16,inner.width,1));
                continue
            };
            let count=a.envelopes.iter().filter(|t|center::unread(a,t) && match n{Node::Secretary=>true,Node::Window(i)=>t["from"]==a.wins[i].id,_=>false}).count();
            let (prefix,name,role,c)=match n {
                Node::AddProject=>("","+ Add project","",Color::White),
                Node::Secretary=>{
                    let current=a.wins.iter().rfind(|w|w.secretary && w.alive);
                    let (icon,color)=match current.map(|w|center::status(a,w)){
                        Some("Working"|"Running"|"running")=>("\u{25cf} ",Color::Green),
                        Some("Idle")=>("\u{25cb} ",Color::Cyan),
                        Some("Error")=>("! ",Color::Red),
                        Some("Occupied"|"Approval"|"Needs input")=>("! ",Color::Yellow),
                        Some(_)=>("? ",Color::Yellow),
                        None=>("- ",Color::DarkGray),
                    };
                    (icon,"Secretary",current.map_or("",|w|w.role.as_str()),color)
                },
                Node::Project(i)=>("",a.projects[i].0.as_str(),"",Color::White),
                Node::Window(i)=>{
                    let w=&a.wins[i];
                    if w.alive {
                        let (icon,color)=match center::status(a,w){
                            "Occupied"|"Approval"|"Needs input"=>("  ! ",Color::Yellow),
                            "Error"=>("  ! ",Color::Red),
                            "Idle"=>("  o ",Color::Cyan),
                            _=>("  ● ",Color::Green)
                        };
                        (icon,a.display_name(w),w.role.as_str(),color)
                    }
                    else { ("  - ",a.display_name(w),w.role.as_str(),Color::DarkGray) }
                },
            };
            let target=matches!(&a.page,Page::Send(_,id,_,_) if match n{Node::Window(i)=>a.wins[i].id==*id,Node::Secretary=>a.wins.iter().any(|w|w.secretary && w.id==*id),_=>false});
            let selected=if matches!(a.page,Page::Send(..)){target}else{n==a.selected};
            let st=match (selected,full,a.color) {
                (true,false,true)=>Style::default().bg(FOCUS_BG).fg(Color::White).add_modifier(Modifier::BOLD),
                (true,false,false)=>Style::default().add_modifier(Modifier::REVERSED|Modifier::BOLD),
                (true,true,_)=>themed(a.color,PASSIVE_TEXT),
                _=>themed(a.color,c),
            };
            // Mark the displayed conversation without implying the keyboard
            // is still in the tree. Send task keeps its separate target highlight.
            let marker=match (selected,full){(true,false)=>"> ",(true,true)=>"│ ",_=>"  "};
            let lead=format!("{marker}{prefix}");
            let badge=match count {0=>String::new(),1..=99=>format!(" [{count}]"),_=>" [99+]".into()};
            let total=usize::from(inner.width);
            let width=total.saturating_sub(Span::raw(&lead).width()+badge.len());
            let mut line=conversation_label(name,role,None,width,a.color && !(full && selected));
            if n==Node::Secretary {
                line.spans.insert(0,Span::styled(prefix,themed(a.color,c)));
                line.spans.insert(0,Span::raw(marker));
            }else{
                line.spans.insert(0,Span::raw(lead));
            }
            if count>0 {
                line.spans.push(Span::raw(" ".repeat(total.saturating_sub(line.width()+badge.len()))));
                line.spans.push(Span::styled(badge,themed(a.color,Color::Yellow).add_modifier(Modifier::BOLD)));
            }
            f.render_widget(Paragraph::new(line).style(st),Rect::new(inner.x,inner.y+j as u16,inner.width,1));
        }
    }
    if tree_only{
        pane_switch(f,a,true);
        if !a.note.is_empty() && inner.height>0{f.render_widget(Paragraph::new(a.note.as_str()).style(themed(a.color,Color::Yellow)),Rect::new(inner.x,inner.bottom()-1,inner.width,1));}
        footer(f,foot,tree_actions(a),a.color);
        return (inner,shown)
    }
    let w=a.window();let title=if let Page::Center(v)=&a.page{v.title().into()}else{match a.selected{Node::AddProject=>" Add project ".into(),Node::Secretary=>" Secretary ".into(),Node::Project(p)=>format!(" {} ",a.projects[p].0),Node::Window(i)=>format!(" {} / {} ",a.projects[a.wins[i].p].0,a.caption(&a.wins[i]))}};
    if reader::split(f,a,right,foot){return (inner,shown)}
    let live=w.is_some_and(|i|a.wins[i].alive);
    let external=w.is_some_and(|i|a.wins[i].external.is_some());
    let output_unavailable=w.is_some_and(|i|a.wins[i].output_unavailable);
    let editing=live && a.typing;
    let occupied=w.is_some_and(|i|center::status(a,&a.wins[i])=="Occupied");
    let badge=if occupied && full && editing{"OCCUPIED | R retry"}else if occupied && full{"OCCUPIED | Enter to type"}else if external{"SAVED MESSAGES | READ ONLY"}else if output_unavailable{"OUTPUT UNAVAILABLE"}else if editing{"LIVE · TYPING"}else if live{"LIVE · READ ONLY"}else{"ENDED · READ ONLY"};
    let title=if let Some(i)=w.filter(|_|matches!(a.page,Page::Home|Page::Conversation)){
        let win=&a.wins[i];
        let name=if win.secretary{format!(" Secretary / {} ",a.caption(win))}else{title};
        let state=if external{"Saved messages"}else{center::status(a,win)};
        format!("{name}| {state} ")
    }else{title};
    // The recovery shell is a separate process, not a live read-only chat.
    let heading=if a.recovery().is_some(){format!(" CLIENT EXITED |{title}")}
        else if editing && w.is_some_and(|i|a.wins[i].kind.starts_with("recovery-")){
            format!(" SHELL · TYPING |{title}")
        }else{format!(" {badge} |{}",title)};
    let accent=themed(a.color,if editing && !output_unavailable{Color::Rgb(90,222,143)}else{Color::Rgb(226,183,103)}).add_modifier(Modifier::BOLD);
    let b=if full{
        Block::default().borders(Borders::ALL).border_type(BorderType::Double).border_style(accent).title(Span::styled(heading,accent))
    }else if matches!(a.page,Page::Home) && !hidden{
        panel("",a.color).border_style(themed(a.color,PASSIVE_BORDER)).title(Span::styled(title,themed(a.color,PASSIVE_TEXT)))
    }else{panel(&title,a.color)};
    let mut inside=b.inner(right);f.render_widget(b,right);
    if matches!(a.page,Page::Conversation|Page::Home){pane_switch(f,a,false);}
    if let Some(i)=a.recovery(){
        recovery_panel(f,a,i,inside,foot);
        return (inner,shown)
    }
    let toolbar_rows=toolbar(inside,a.compact,false,true,true,true).last().map_or(0,|v|v.2.bottom()-inside.y);
    a.launch_size=(inside.height.saturating_sub(toolbar_rows).max(1),inside.width.max(1));
    let warning=a.host.warning().map(|warning|
        w.and_then(|i|a.upgrade_blockers.get(&a.wins[i].id)
            .map(|reason|match reason {
                UpgradeBlocker::AwaitingClientCheckpoint if crate::adapters::handoff(&a.wins[i].kind)==crate::adapters::Handoff::Managed =>
                    "Update pending. Keep this chat open. Check outside MAID: maid --upgrade-host --check",
                _=>reason.for_client(&a.wins[i].kind),
            })).unwrap_or(warning));
    if !full && w.is_none() {
        if let Some(msg)=warning{let n=(msg.len().div_ceil(inside.width.max(1) as usize) as u16).min(inside.height); f.render_widget(Paragraph::new(msg).style(themed(a.color,Color::Yellow)).wrap(Wrap{trim:false}),Rect::new(inside.x,inside.y,inside.width,n));inside.y+=n;inside.height-=n;}
    }
    if !full && !(w.is_some() && matches!(a.page,Page::Home)) && !a.note.is_empty() && inside.height>2{
        inside.height-=1;
        f.render_widget(Paragraph::new(a.note.as_str()).style(themed(a.color,Color::Yellow)),Rect::new(inside.x,inside.y+inside.height,inside.width,1));
    }
    if matches!(a.page,Page::Skills(..)|Page::Reply(..)|Page::Help(..)|Page::Center(..)|Page::Changes(..)|
        Page::Setup(..)|Page::New(..)|Page::Send(..)|Page::Edit(..)|Page::Transfer(..)|Page::TransferNew(..)|Page::SecPath(..)){
        a.layout.text_area=inside;
    }
    if let Page::Reader(v)=&mut a.page{v.draw(f,inside,foot,a.color,&mut a.buttons);return (inner,shown)}
    if let Page::Changes(v)=&mut a.page{v.draw(f,inside,foot,a.color,&a.note,&mut a.buttons);return (inner,shown)}
    if matches!(a.page,Page::Center(_)){center::draw(f,a,inside,foot);return (inner,shown)}
    if forms::render(f,a,inside){
        footer(f,foot,actions(&a.page,a.selected,a.save_focus,a.typing,false),a.color);
        return (inner,shown)
    }
    if let Page::Reopen(picker) = &mut a.page {
        if let Some((body,offset,limit))=&mut picker.snapshot {
            a.picker_area=inside;
            f.render_widget(Paragraph::new("Saved messages | Read only").style(themed(a.color,Color::Yellow)),inside);
            let mut area=inside;
            area.y+=1;area.height=area.height.saturating_sub(1);
            *limit=crate::transcript::draw_cached(f,area,body,a.color,*offset);
            *offset=(*offset).min(*limit);
            footer(f,foot,&[("Up/Down","Scroll"),("R","Reload"),("Esc","Back")],a.color);
            return (inner,shown)
        }
        a.picker_area=inside;picker.draw(f, inside, a.color, &mut a.buttons);
        let mut primary = foot;
        if !picker.busy() && foot.width >= 36 && foot.height > 0 {
            let label = "R Refresh";
            let hit = Rect::new(foot.right()-10, foot.y, 9, 1);
            primary.width -= 11;
            let style = themed(a.color, Color::Rgb(152,171,183));
            f.render_widget(Paragraph::new(label).style(style), hit);
            a.buttons.push((hit, Click::ReopenRefresh));
        }
        let hints = if picker.searching() {
            &[("Enter","Apply"),("Esc","Clear")][..]
        } else if !picker.busy() && picker.section==Section::Resume && !picker.occupied() {
            &[("Enter","Resume"),("Esc","Back"),("/","Search"),("V","Read"),("L",picker.pin_label()),("Tab","List")][..]
        } else if primary.width < 41 && !picker.busy() && picker.len()>0 {
            &[("Enter","Open"),("Esc","Back"),("Tab","List")][..]
        } else { actions(&a.page, a.selected, false, false, false) };
        footer(f, primary, hints, a.color);
        return (inner, shown);
    }
    if let Page::Folder(path,index,entries)|Page::SecBrowse(path,index,entries,..)=&a.page {
        let title=if matches!(a.page,Page::Folder(..)){"Add project"}else{"Working folder"};
        let name=if path.as_os_str().is_empty(){"Drives".into()}else{path.display().to_string()};
        let header=Paragraph::new(format!("{title}: {name}")).wrap(Wrap{trim:false}).style(themed(a.color,Color::LightCyan));
        let h=(header.line_count(inside.width.max(1)) as u16).min(inside.height.saturating_sub(2).clamp(1,3)).min(inside.height);
        let address=Rect::new(inside.x,inside.y,inside.width,h);
        f.render_widget(header,address);
        a.buttons.push((address,Click::Address));
        a.picker_area=inside;
        let mut rows=Vec::new();
        let room=inside.height.saturating_sub(h);
        let start=browse_rows(&mut rows,path,*index,entries,room);
        for (offset,label) in rows.into_iter().enumerate(){
            let j=start+offset;
            let rect=Rect::new(inside.x,inside.y+h+offset as u16,inside.width,1);
            let style=if j==*index && a.color{Style::default().bg(FOCUS_BG).fg(Color::White)}else{Style::default()};
            f.render_widget(Paragraph::new(label).style(style),rect);
            a.buttons.push((rect,Click::BrowseRow(j)));
        }
        footer(f,foot,actions(&a.page,a.selected,false,false,false),a.color);
        return (inner,shown)
    }
    let mut text=Vec::new(); let mut conversations=Vec::new(); let mut screen=false;
    match &a.page{
        Page::Skills(..)=>{},
        Page::Reply(body,..)=>text.push(body.clone()),
        Page::Help(_)=>{text.push("Quick guide".into());text.push("Read only: click a project file path or select it and press M. Esc returns to chat. Project: M browses Markdown. V switches preview/source.".into());text.push("Remote: UU CMD, SSH and Windows Remote Desktop automatically reduce refresh rate. MAID_LOW_TRAFFIC=1 forces low traffic; 0 forces normal.".into());text.push("Home or read only: Ctrl+L redraws the screen after remote terminal reflow.".into());text.push("Project or managed chat: Alt+K file management skill. Alt+D changes. W creates a Git worktree. V requests review from another AI in this project.".into());text.push("Read only: Alt+V pin/unpin, select another chat to split, Tab swaps panes. Ctrl+F finds text; Ctrl+C copies the selected line.".into());text.push("Home or read only: / Search, Alt+I Inbox, Alt+J Tasks. Tab switches views. Esc returns.".into());text.extend(index_info(&a.index));text.extend(["Forms: Up/Down or Tab moves fields. Left/Right or Space changes choices.","Folders: Left or Backspace opens the parent (drives at root). Right opens a child; Enter selects. Ctrl+L edits the path.","Projects: Up/Down selects a project or conversation; Enter moves focus to the chat.","N: start a new chat in the selected project.","P: browse and register a folder. S: configure secretary.","Alt+E: edit role, task and handoff note.","Alt+T: transfer to an existing or new conversation across projects.","A: resume or link a window. V reads saved messages; L pins them. Enter resumes. Tab switches lists. R refreshes both lists.","Ctrl+C goes to the client. If it exits, Restart resumes a linked chat. New chat keeps role fields only. Type exit after using the shell.","Delete: close, unbind or remove.","Below 72 columns the tree and conversation share one pane. Click Conversation or Projects at the top to switch. Esc returns to the tree.","Ctrl+K: Message sends text only. Task requests a receipt. Task + return also shows the reply in the source chat.","Send task sends work to another chat. Edit role changes the role, task and notes. Move role transfers them to another chat. Stop waiting ends the receipt wait without stopping the client.","Receiving: Automatic waits for an empty, idle Codex or AGY prompt. Other clients require Allow limited. Manual holds messages. Disabled rejects new messages.","Drag the divider to resize the sidebar.","Typing: Codex and Claude handle dragging when supported. For AGY and other clients, drag and press Ctrl+C. Alt+drag uses MAID selection. In guides and panels, drag plain text and press Ctrl+C.","Remote terminal: in read only, Y freezes the visible chat. Use arrows, Space to mark, C to copy to Windows, or select in your terminal. Esc returns.","Copy across screens: hold the left button and scroll or drag to an edge. Release and press Ctrl+C.","Focused chat: Up/Down scrolls in read only. Wheel or Page Up/Down scrolls output.","In a MAID chat, Enter enables typing and arrow keys go to the client. Ctrl+] returns to read only.","Typing: Esc and shortcuts go to the client. Ctrl+] returns to read only, then Esc returns to Projects. Q quits from home."].map(String::from));},
        Page::SecBrowse(..)|Page::Folder(..)=>unreachable!(),

        Page::Send(..)|Page::New(..)|Page::Setup(..)|Page::Edit(..)|Page::Transfer(..)|Page::TransferNew(..)|Page::SecPath(..)|Page::Reader(_)|Page::Changes(_)|Page::Center(_)|Page::Reopen(..)=>unreachable!(),
        Page::ConfirmX(..)=>unreachable!(),
        Page::Conversation=>screen=w.is_some(),
        Page::Home=>match a.selected{
            Node::AddProject=>text.extend(index_info(&a.index)),
            Node::Secretary=>{if w.is_some(){screen=true;}else{text.push("Secretary is not running.".into())}}
            Node::Project(p)=>{
                let rows:Vec<_>=a.wins.iter().filter(|w|w.p==p && w.visible && !w.secretary).collect();
                let width=inside.width as usize;
                let muted=themed(a.color,Color::Rgb(146,172,185));
                let path=projects::friendly_path(&a.projects[p].1);
                let live=rows.iter().filter(|w|w.alive).count();
                let cap=inside.height.saturating_sub(6).max(1) as usize;
                a.project_area=inside;
                let off=a.scroll.min(rows.len().saturating_sub(cap));
                let column=width.saturating_sub(14).max(width/2).min(42);
                if inside.height>=3 {
                    conversations.push(Line::styled(fit_label(&path.display().to_string(),width),muted));
                    let count=if width<30 {format!("{} chats  ",rows.len())}
                        else {format!("{} conversation{}    ",rows.len(),if rows.len()==1{""}else{"s"})};
                    conversations.push(Line::from(vec![
                        Span::styled(count,themed(a.color,Color::White).add_modifier(Modifier::BOLD)),
                        Span::styled(format!("{live} running"),themed(a.color,if live>0{Color::Green}else{Color::Gray}))]));
                }
                if inside.height>=6 {
                    let mut controls=Line::default();
                    for (label,all) in [("[Restore project]",false),("[Restore previous session]",true)]{
                        let x=controls.width();
                        if x+label.len()<=width{
                            a.buttons.push((Rect::new(inside.x+x as u16,inside.y+2,label.len() as u16,1),Click::Restore(all)));
                            controls.spans.push(Span::styled(format!("{label} "),themed(a.color,Color::Cyan)));
                        }
                    }
                    conversations.push(controls);
                    let header=fit_label("Client / Role",column);
                    conversations.push(Line::styled(format!("{header:<column$}Status"),muted.add_modifier(Modifier::BOLD)));
                    conversations.push(Line::styled("─".repeat(width),themed(a.color,Color::Rgb(61,88,101))));
                }
                if rows.is_empty(){conversations.push(Line::styled("No conversations yet",muted));}
                for win in rows.iter().skip(off).take(cap) {
                    let status=match center::status(a,win){"Unknown" if win.alive=>"running",s=>s};
                    let mut line=conversation_label(a.display_name(win),&win.role,None,column.saturating_sub(1),a.color);
                    line.spans.push(Span::raw(" ".repeat(column.saturating_sub(line.width()))));
                    line.spans.push(Span::styled(fit_label(status,width-column),status_style(a.color,status)));
                    conversations.push(line);
                }
                if rows.len()>cap { conversations.push(Line::styled(format!("{}-{}/{}",off+1,(off+cap).min(rows.len()),rows.len()),muted)); }
            },
            Node::Window(_)=>screen=true,
        }
    }
    if matches!(a.page, Page::Help(_)) {
        text.splice(1..1, std::iter::once("Updates (run in a separate terminal)".to_owned())
            .chain(crate::UPDATE_HELP.lines().map(String::from)));
    }
    if matches!(a.page,Page::Help(_)) && a.host.receipt_review{
        text.insert(1,"Alt+R or Review receipt: inspect a missing receipt in its target conversation.".into());
    }
    if matches!(a.page,Page::Help(_)){
        let mode=match a.layout.remote_override{None=>"Auto",Some(true)=>"On",Some(false)=>"Off"};
        let active=if remote_active(a){"low traffic"}else{"normal"};
        text.insert(1,format!("Remote mode: {mode} ({active}) | R changes this window"));
        text.insert(2,"Remote read only keeps the shared terminal size. Tap Ctrl+] Read only after typing to let the local window resize automatically.".into());
    }
    let skill=match &a.page {
        Page::Skills(root,id,state,_)=>Some(skill_lines(root,id,state,a.color)),
        _=>None,
    };
    if let Page::Skills(_,_,_,row)|Page::Help(row)|Page::Reply(_,row,_)=&mut a.page {
        let toggle=skill.as_ref().map(|lines|lines[0].spans[0].width() as u16);
        let guide=skill.map(Paragraph::new).unwrap_or_else(||Paragraph::new(text.join("\n"))).wrap(Wrap{trim:false}).style(themed(a.color,Color::White));
        let last=guide.line_count(inside.width.max(1)).saturating_sub(inside.height as usize);
        *row=(*row).min(last as u16);
        a.picker_area=inside;
        if let Some(width)=toggle.filter(|_|*row==0 && inside.height>0){
            a.buttons.push((Rect::new(inside.x,inside.y,width.min(inside.width),1),Click::SkillToggle));
        }
        f.render_widget(guide.scroll((*row,0)),inside);
        let keys=actions(&a.page,a.selected,false,false,false);
        footer(f,foot,keys,a.color);
        if matches!(a.page,Page::Help(_)) && foot.width>=action_width(keys[0]) as u16{
            a.buttons.push((Rect::new(foot.x,foot.y,action_width(keys[0]) as u16,foot.height),Click::RemoteMode));
        }
        return (inner,shown);
    }
    if matches!(a.page,Page::Home|Page::Conversation){
        if let Some(i)=w{
        let incoming=a.waiting_receipt().and_then(|(_,task)|a.envelopes.iter().find(|t|t["task_id"]==task));
        let relevant=a.envelopes.iter().filter(|t|t["to"]==a.wins[i].id || t["from"]==a.wins[i].id);
        for t in incoming.into_iter().chain(relevant.filter(|t|incoming.is_none_or(|row|row["task_id"]!=t["task_id"]))).take(2){
            let label=if t["from"]==a.wins[i].id && t["status"]=="done" && t["auto"]==true{format!("Reply: {}",t["summary"].as_str().unwrap_or(""))}
            else if let Some(notice)=t["target_hint"].as_str().filter(|_|t["submitting"]!=true)
                .and_then(|hint|crate::adapters::delivery_notice(t["status"].as_str()?,hint,
                    &destination(a,t["to"].as_str().unwrap_or("")))){
                notice
            }else{match t["status"].as_str(){
                Some("delivered")=>format!("Message delivered to {}.",destination(a,t["to"].as_str().unwrap_or(""))),
                Some("queued") if t["submitting"]==true=>format!("Submitting to {}. No need to resend.",destination(a,t["to"].as_str().unwrap_or(""))),
                Some("queued")=>{let dst=destination(a,t["to"].as_str().unwrap_or(""));
                    if t["target_hint"]=="disabled"{format!("Receiving disabled in {dst}. Open Receiving to resume.")}
                    else if t["target_hint"]=="previous_receipt"{format!("Queued for {dst}: waiting for the previous task's receipt.")}
                    else if t["target_hint"]=="waiting_for_editor"{format!("Queued for {dst}: waiting for an empty DSH input box. No need to resend.")}
                    else if t["target_hint"]=="waiting_for_prompt"{format!("Queued for {dst}: waiting for an empty, idle prompt. Finish or clear any draft before allowing delivery.")}
                    else if t["target_hint"]=="input_held"{format!("Queued for {dst}: input is in use. Wait for its release.")}
                    else if t["receiving"]==true{format!("Queued for {dst}: waiting for the receiving window. No need to resend.")}
                    else if t["failure_reason"]=="submission_deferred"{format!("Queued for {dst}: no text was sent. Check the target and check Receiving again.")}
                    else{format!("Queued for {dst}. When the target prompt is empty and idle, check Receiving in that window.")}},

                Some("sent")=>{let dst=a.wins.iter().find(|w|t["to"]==w.id).map(|w|destination(a,&w.id)).unwrap_or_else(||"target window".into());
                    if let Some(age)=t["sent_age_secs"].as_u64().filter(|&age|age>=60){
                        format!("Awaiting receipt from {dst} ({}m). Check the target before retrying.",age/60)
                    }else{format!("Awaiting receipt from {dst}.")}
                },
                Some("failed") if t["failure_reason"]=="receipt_wait_closed"=>"Unconfirmed: stopped waiting for the receipt.".into(),
                Some("failed")=>{let reason=match t["failure_reason"].as_str(){
                    Some("target_closed")=>"Target window was closed before a receipt arrived.",
                    Some("target_exited")=>"Target process exited before a receipt arrived.",
                    Some("codex_socket_path")=>"Codex could not start: its local socket path is too long. Check the Codex home path before reopening.",
                    Some("codex_state_db")=>"Codex could not open its local state database during startup. Check the target terminal before reopening.",
                    Some("host_restarted")=>"Host restarted before a receipt arrived.",
                    Some("delivery_error")=>"Could not deliver the task to the target window.",
                    Some("submission_uncertain")=>"Could not verify terminal submission. Check the target before retrying.",
                    Some("submission_blocked")=>"A client prompt blocked submission. Check the target for a draft before retrying.",
                    Some("submission_screen_unavailable")=>"Could not check the target screen. Check the target before retrying.",
                    _=>"No receipt. The reason was not recorded.",
                };format!("Failed: {reason}")},
                Some("done")=>"Receipt received.".into(),
                _=>"Task status unavailable.".into()
            }};text.push(label);
        }}
    }
    let mut offset=0;
    let mut receive_status=None;
    if let Some(i)=w.filter(|_|matches!(a.page,Page::Home|Page::Conversation)){
        let external=a.wins[i].external.is_some();
        let receive_left=a.wins[i].receive_left;
        for (label,action,rect) in toolbar(inside,a.compact,external,a.wins[i].alive,receive_left!=0,a.waiting_receipt().is_some()){
            if a.wins[i].kind.starts_with("recovery-"){break}
            if occupied && action==Click::Ready {continue}
            let label=if full && action==Click::Open{"[Projects]"}else{label};
            let rect=Rect::new(rect.x,rect.y,label.len() as u16,1);
            let style=match action{
                Click::Open=>themed(a.color,Color::Cyan).add_modifier(Modifier::BOLD),
                Click::Close=>themed(a.color,Color::LightRed),
                Click::Role|Click::Transfer=>themed(a.color,Color::Gray),
                _=>themed(a.color,Color::Cyan),
            };
            f.render_widget(Paragraph::new(label).style(style),rect);
            offset=rect.bottom()-inside.y;a.buttons.push((rect,action));
        }
        if screen {
            // Reserve space for the largest toolbar for this source, so grants,
            // exit notifications and input lease changes cannot move the PTY.
            offset=toolbar(inside,a.compact,external,true,true,true).last().map_or(0,|v|v.2.bottom()-inside.y);
        }
        if receive_left!=0 {
            receive_status=Some(if receive_left==u64::MAX{"Receiving: unlimited".into()}else{format!("Receiving: {receive_left} remaining")});
        }
    }
    if !full {
        if occupied && screen {text.insert(0,crate::occupied::GUIDE.into());}
        if let Some(status)=receive_status.take(){text.insert(0,status);}
        if screen && output_unavailable{text.insert(0,"Terminal output unavailable. Showing the last frame.".into());}
    }
    if !screen {
    for t in text.iter(){let style=if t.starts_with("> "){if a.color{Style::default().fg(Color::White).bg(Color::Rgb(43,79,91)).add_modifier(Modifier::BOLD)}else{Style::default().add_modifier(Modifier::REVERSED)}}else{themed(a.color,Color::White)};let par=Paragraph::new(t.clone()).style(style).wrap(Wrap{trim:false});let count=par.line_count(inside.width.max(1)).max(1) as u16;
        let height=count.min(inside.height.saturating_sub(offset));if height==0{break}
        let rect=Rect::new(inside.x,inside.y+offset,inside.width,height);
        f.render_widget(par,rect);offset+=height;}
    for line in conversations {
        if offset>=inside.height { break; }
        f.render_widget(Paragraph::new(line).style(themed(a.color,Color::White)),Rect::new(inside.x,inside.y+offset,inside.width,1));
        offset+=1;
    }
    }
    if screen {
        let r=Rect::new(inside.x,inside.y+offset,inside.width,inside.height.saturating_sub(offset));
        a.viewport=r;
        f.render_widget(ratatui::widgets::Clear,r);
        if let Some(i)=w{let win=&mut a.wins[i];let size=(r.height.max(1),r.width.max(1));
            win.size=size;
            if full && a.typing && a.scroll==0 && a.pan.offset==0 && win.displayed_scroll==0 && win.alive && !win.output_unavailable &&
                win.external.is_none() && !win.hide_cursor {
                if let Some(pos)=win.screen.as_ref().and_then(|p|terminal_cursor(r,p.screen().size(),win.cursor_position)) {
                    f.set_cursor_position(pos);
                }
            }
            if win.external.is_some(){win.max_scroll=crate::transcript::draw_cached(f,r,&win.body,a.color,a.scroll);a.scroll=a.scroll.min(win.max_scroll);}else if let Some(p)=&win.screen{
                grid_window(f,r,p.screen(),a.color,false,&mut a.pan,win.displayed_scroll>0);
            }else{f.render_widget(Paragraph::new("Waiting for output..."),r)}
        }
    }
    // Test the live viewport *after* assigning it for this frame. draw_page
    // clears it at the start of each draw, including on a resize retry.
    let pending_fit=screen && w.is_some_and(|i|a.layout.fit_pending.as_ref()==Some(&a.wins[i].id)) && a.should_fit_child();
    let notice=if screen{
        (!a.note.is_empty()).then_some(a.note.as_str()).or(warning)
            .or_else(||text.first().filter(|s|s.starts_with("Reply: ")).map(String::as_str))
            .or_else(||pending_fit.then_some("Resize pending. Press Ctrl+] in the typing window. Ctrl+L retries here."))
            .or_else(||text.first().map(String::as_str)).or(receive_status.as_deref())
    }else{None};
    let writable=live && !external && !output_unavailable;
    if full && a.offered_input(){
        let take=("F6","Take over");
        let width=action_width(take) as u16;
        footer(f,foot,&[take,("Enter","Retry"),("Esc","Projects")],a.color);
        if foot.width>=width{a.buttons.push((Rect::new(foot.x,foot.y,width,1),Click::TakeInput));}
    }else if let Some(reply)=notice.filter(|n|n.starts_with("Reply: ")) {
        let more=match (a.typing,full,foot.width){
            (true,_,48..)=>" [Read reply]  Ctrl+] Read only",
            (_,true,48..)=>" [Read reply]  Esc Back",
            (_,_,32..)=>" [Read reply]",
            _=>" [Read]",
        };
        let space=usize::from(foot.width).saturating_sub(more.len());
        let short=fit_label(&clean_message(reply),space);
        let gap=space.saturating_sub(Span::raw(&short).width());
        let line=Line::from(vec![Span::styled(short,themed(a.color,Color::Yellow)),Span::raw(" ".repeat(gap)),
            Span::styled(more,themed(a.color,Color::Cyan).add_modifier(Modifier::BOLD))]);
        f.render_widget(Paragraph::new(line),foot);
        a.buttons.push((Rect::new(foot.x,foot.y,foot.width.min((space+more.split("  ").next().unwrap().len()) as u16),1),Click::ReadReply));
    }else if external && matches!(a.page,Page::Conversation|Page::Home) && notice.is_none(){
        let mode=if a.scroll>0 && a.scroll==a.wins[w.unwrap()].max_scroll {"Oldest"}else if a.scroll>0{"Paused"}else{"Latest"};
        let enter=if !full{"Open"}else{"View only"};
        footer(f,foot,&[("R","Recheck"),("PgUp/Dn",mode),("A","History"),("Enter",enter),("Esc","Back")],a.color);
    }
    else if screen && !full && notice.is_some(){f.render_widget(Paragraph::new(notice.unwrap()).style(themed(a.color,Color::Yellow)),foot);}
    else if full && pending_fit && notice.is_some_and(|s|s.starts_with("Resize pending.")){
        let msg=if foot.width<72{"Resize pending. Ctrl+] in the typing window."}else{notice.unwrap()};
        f.render_widget(Paragraph::new(msg).style(themed(a.color,Color::Yellow)),foot);
    }
    else if full && workspace::native_drag(a) && notice.is_none(){
        let label=a.window().and_then(|i|crate::adapters::pointer(&a.wins[i].kind).selector).unwrap_or("Select");
        footer(f,foot,&[("Ctrl+]","Read only"),("Drag",label),("Alt+Drag","MAID copy")],a.color);
    }
    else if full && a.typing && notice.is_none() && a.window().is_some_and(|i|crate::adapters::pointer(&a.wins[i].kind).copy_hint){
        footer(f,foot,&[("Ctrl+]","Read only"),("Drag","Select"),("Ctrl+C","Copy selection")],a.color);
    }
    else if full { conversation_footer(f,foot,a.typing,writable,notice,a.color,&mut a.buttons); }
    else if matches!(a.page,Page::Home) { footer(f,foot,tree_actions(a),a.color); }
    else { footer(f,foot,actions(&a.page,a.selected,a.save_focus,a.typing,writable),a.color); }
    // Touch keyboards often have no ']' key. Only make the actual release
    // hint hot, including the right-aligned variant next to a reply.
    if full && a.typing && foot.height!=0 {
        let width=action_width(actions(&a.page,a.selected,false,true,writable)[0]) as u16;
        let hit=if notice.is_some_and(|s|s.starts_with("Reply: ")){
            let n="Ctrl+] Read only".len() as u16;
            (foot.width>=48).then(||Rect::new(foot.right()-n,foot.y,n,1))
        }else if foot.width>=width && (notice.is_none() || foot.width<24 || foot.width>=width+10){
            Some(Rect::new(foot.x,foot.y,width,1))
        }else{None};
        if let Some(rect)=hit{a.buttons.push((rect,Click::ReadOnly));}
    }
    (inner,shown)
}
fn client_history(w:&Win)->bool{
    crate::adapters::pointer(&w.kind).history && w.alive && w.external.is_none() && w.mouse_mode
        && w.displayed_scroll==0 && !w.output_unavailable
        && w.screen.as_ref().is_some_and(|p|p.screen().size()==w.size)
}

// The existing host serializes wheel events with input. Borrow the lease
// only for navigation and never send keyboard input or change typing mode.
fn browse_client(host:&Host,w:&Win,row:u16,col:u16,up:bool,ticks:usize)->Result<()>{
    host.acquire(&w.id)?;
    let result=(|| ->Result<()>{
        let current=host.snapshot(&w.id,0)?;
        ensure!(current.mouse_mode && (current.rows,current.cols)==w.size,"Client view changed. Scroll again.");
        for _ in 0..ticks {
            host.wheel(&w.id,row,col,up)?;
        }
        Ok(())
    })();
    host.release(&w.id)?;
    result
}

fn wheel(a:&mut App,sidebar:Rect,m:event::MouseEvent)->Result<()>{
    let down=m.kind==MouseEventKind::ScrollDown;
    if let Some(find)=&mut a.layout.find{find.shift(down,3);return Ok(())}
    if a.layout.area.contains((m.column,m.row).into()){a.layout.wheel(down);return Ok(())}
    if let Page::Reader(v)=&mut a.page{
        if sidebar.contains((m.column,m.row).into()){return Ok(())}
        if v.chat.contains((m.column,m.row).into()){a.slide(down,3)}else{v.shift(down,3)}
        return Ok(())
    }
    if let Page::Changes(v)=&mut a.page{v.scroll(down,3);return Ok(())}
    if let Page::Center(v)=&mut a.page {v.wheel(m.column,m.row,down);return Ok(())}
    let pos=(m.column,m.row).into();
    if sidebar.contains(pos) {
        if !matches!(a.page,Page::Home|Page::Conversation){return Ok(())}
        let nodes=a.tree();
        let current=nodes.iter().position(|n|*n==a.selected).unwrap_or(0);
        let next=if down{(current+1).min(nodes.len()-1)}else{current.saturating_sub(1)};
        if next!=current{
            if a.typing{if let Some(i)=a.window(){a.host.release(&a.wins[i].id)?}}
            let conversation=matches!(a.page,Page::Conversation);
            a.navigate(nodes[next]);
            a.page=if conversation && a.window().is_some(){Page::Conversation}else{Page::Home};
        }
    }else if a.recovery().is_some(){a.slide(down,3);
    }else if let Page::Folder(path,j,entries)|Page::SecBrowse(path,j,entries,..)=&mut a.page{
        if a.picker_area.contains(pos){
            let len=entries.len()+if path.as_os_str().is_empty(){0}else{2};
            *j=if down{(*j+3).min(len.saturating_sub(1))}else{j.saturating_sub(3)};
        }
    }else if let Page::Skills(_,_,_,row)|Page::Help(row)|Page::Reply(_,row,_)=&mut a.page{
        if a.picker_area.contains(pos){
            *row=if down{row.saturating_add(3)}else{row.saturating_sub(3)};
        }
    }else if let Page::Reopen(picker)=&mut a.page{
        if a.picker_area.contains(pos){
            if let Some((_,offset,limit))=&mut picker.snapshot {
                *offset=if down{offset.saturating_sub(3)}else{offset.saturating_add(3).min(*limit)};
                return Ok(())
            }
            let next=if down{(picker.selected+3).min(picker.len().saturating_sub(1))}else{picker.selected.saturating_sub(3)};
            picker.select_row(next);
        }
    }else if matches!(a.page,Page::Conversation|Page::Home) && a.viewport.contains(pos){
        if let Some(i)=a.window(){
            let w=&a.wins[i];
            if w.output_unavailable{return Ok(())}
            if w.external.is_none() && w.alive && (w.alternate_screen || w.mouse_mode) && a.at_live_edge() && w.displayed_scroll==0{
                if a.typing && matches!(a.page,Page::Conversation) && w.screen.as_ref().is_some_and(|p|p.screen().size()==w.size){
                    a.host.wheel(&w.id,m.row-a.viewport.y,m.column-a.viewport.x,!down)?;
                    return Ok(())
                }
                if !a.typing && a.pan.limit==0 && client_history(w){
                    browse_client(&a.host,w,m.row-a.viewport.y,m.column-a.viewport.x,!down,1)?;
                    return Ok(())
                }
                if w.max_scroll==0 && a.pan.limit==0 && !a.typing{
                    a.note="Read only. Enable input to scroll inside the client.".into();
                    return Ok(())
                }
            }
            a.slide(down,3);
        }
    }else if matches!(a.page,Page::Home) && a.project_area.contains(pos){a.slide(down,3);}
    Ok(())
}
fn client_key(kind:&str,k:KeyEvent)->Option<Vec<u8>>{
    if cfg!(windows) && k.code==K::Esc && k.modifiers.is_empty(){
        if let Some(bytes)=crate::adapters::windows_escape(kind){
            return (k.kind==KeyEventKind::Press).then(||bytes.to_vec())
        }
    }
    send_key(k)
}

#[test]
fn agy_esc_uses_distinct_presses(){
    let esc=KeyEvent::new(K::Esc,Mod::NONE);
    assert_eq!(client_key("codex",esc).unwrap(),b"\x1b");
    assert_eq!(client_key("agy",KeyEvent::new(K::Left,Mod::NONE)).unwrap(),b"\x1b[D");
    if cfg!(windows){
        assert_eq!(client_key("agy",esc).unwrap(),b"\x1b[27;1;27;1;0;1_\x1b[27;1;27;0;0;1_");
        for kind in [KeyEventKind::Release,KeyEventKind::Repeat]{
            assert!(client_key("agy",KeyEvent{kind,..esc}).is_none());
        }
    }
}

#[cfg(windows)]
#[test]
#[ignore = "requires an isolated trusted AGY trial with saved prompts"]
fn live_agy_rewind_keys()->Result<()>{
    let dir=std::env::var("MAID_AGY_TEST_DIR")?;
    let id=std::env::var("MAID_AGY_TEST_CHAT")?;
    let s=crate::session::Session::spawn_with_args(Path::new(&dir),"agy",32,110,Some(true),&[],
        &["--sandbox","--no-server","--conversation",&id])?;
    let wait=|needle:&str,n:usize|->Result<()>{
        for _ in 0..n{
            if s.parser.lock().unwrap().screen().contents().contains(needle){return Ok(())}
            std::thread::sleep(Duration::from_millis(25));
        }
        anyhow::bail!("AGY did not show {needle}")
    };
    wait("shift+tab to cycle",800)?;
    std::thread::sleep(Duration::from_millis(300));
    let esc=client_key("agy",KeyEvent::new(K::Esc,Mod::NONE)).unwrap();
    s.input(&esc)?;
    wait("again to rewind",24)?;
    s.input(&esc)?;
    wait("Rewind Conversation",120)?;
    s.input(&esc)?;
    wait("shortcuts",120)?;
    ensure!(!s.parser.lock().unwrap().screen().contents().contains("Rewind Conversation"),"Picker still open");
    Ok(())
}

fn send_key(k:KeyEvent)->Option<Vec<u8>>{
    let shift=k.modifiers.contains(Mod::SHIFT);
    let alt=k.modifiers.contains(Mod::ALT);
    let ctrl=k.modifiers.contains(Mod::CONTROL);
    let m=1+u8::from(shift)+2*u8::from(alt)+4*u8::from(ctrl);
    let seq=|suffix:char| if m==1 {format!("\x1b[{suffix}")} else {format!("\x1b[1;{m}{suffix}")};
    let tilde=|n:u8| if m==1 {format!("\x1b[{n}~")} else {format!("\x1b[{n};{m}~")};
    let value=match k.code {
        K::Left=>seq('D'), K::Right=>seq('C'), K::Up=>seq('A'), K::Down=>seq('B'),
        K::Home=>seq('H'), K::End=>seq('F'), K::Insert=>tilde(2), K::Delete=>tilde(3),
        K::PageUp=>tilde(5), K::PageDown=>tilde(6),
        K::F(n @ 1..=4)=>{let c=(b'P'+n-1) as char;if m==1{format!("\x1bO{c}")}else{seq(c)}},
        K::F(n @ 5..=12)=>tilde([15,17,18,19,20,21,23,24][usize::from(n-5)]),
        K::BackTab=>"\x1b[Z".into(), K::Tab if shift=>"\x1b[Z".into(),
        _=>{
            let c=match k.code {
                K::Char(' ') if ctrl=>'\0',
                K::Char(c) if ctrl && ('@'..='_').contains(&c.to_ascii_uppercase())=>((c.to_ascii_uppercase() as u8)&31) as char,
                K::Char(c)=>c,K::Esc=>'\x1b',K::Enter=>'\r',K::Tab=>'\t',
                K::Backspace=>if ctrl{'\x08'}else{'\x7f'},_=>return None
            };
            if alt && !(ctrl && !c.is_control()){format!("\x1b{c}")}else{c.to_string()}
        }
    };
    Some(value.into_bytes())
}
#[test]
fn client_keys_keep_modifiers(){
    for (code,mods,expected) in [(K::Left,Mod::SHIFT,"\x1b[1;2D"),(K::Right,Mod::CONTROL|Mod::SHIFT,"\x1b[1;6C"),(K::Char('e'),Mod::ALT,"\x1be"),(K::Char('b'),Mod::CONTROL,"\x02"),(K::Esc,Mod::NONE,"\x1b"),(K::PageUp,Mod::NONE,"\x1b[5~")]{
        assert_eq!(send_key(KeyEvent::new(code,mods)).unwrap(),expected.as_bytes());
    }
}
fn step(i:usize,n:usize,k:K)->usize {
    if n==0{return 0} match k{K::Left|K::Up|K::BackTab=>(i+n-1)%n,_=>(i+1)%n}
}
fn field(active:bool)->&'static str{if active{">"}else{" "}}
fn form_field(p:&Page)->Option<(usize,usize)>{match p{Page::Setup(_,_,b)|Page::TransferNew(_,_,b,_)=>Some((*b as usize,2)),Page::New(_)|Page::Transfer(_)=>Some((0,1)),Page::Edit(_,i)=>Some((*i,3)),_=>None}}
#[derive(Debug,PartialEq)]
enum Browse { Stay, Move(usize), Open(PathBuf), Drives, Use }
fn browse_key(dir:&Path,i:usize,rows:&[PathBuf],key:K)->Browse{
    let offset=if dir.as_os_str().is_empty(){0}else{2};
    match key{
        K::Up|K::Down=>Browse::Move(step(i,rows.len()+offset,key)),
        K::Left|K::Backspace if offset>0=>dir.parent().map_or(Browse::Drives,|p|Browse::Open(p.into())),
        K::Enter if offset>0 && i==1=>browse_key(dir,i,rows,K::Left),
        K::Enter if offset>0 && i==0=>Browse::Use,
        K::Char('a'|'A') if offset>0=>Browse::Use,
        K::Right|K::Enter=>i.checked_sub(offset).and_then(|j|rows.get(j)).cloned().map_or(Browse::Stay,Browse::Open),
        _=>Browse::Stay,
    }
}
fn browse_rows(out:&mut Vec<String>,path:&Path,i:usize,entries:&[PathBuf],h:u16)->usize{
    let mut labels=Vec::new();if !path.as_os_str().is_empty(){labels.push("[\u{2713}] Use this folder".into());labels.push(if path.parent().is_some(){".. (Parent folder)"}else{".. (Drives)"}.into());}
    labels.extend(entries.iter().map(|p|p.file_name().unwrap_or(p.as_os_str()).to_string_lossy().into_owned()));
    let limit=usize::from(h);let start=(i+1).saturating_sub(limit);
    for(j,label)in labels.iter().enumerate().skip(start).take(limit){out.push(format!("{} {}",field(j==i),label));}
    start
}
fn sidebar_click(a:&mut App,hit:&(Rect,Vec<Option<Node>>),x:u16,y:u16)->Result<()>{
    if !matches!(a.page,Page::Home|Page::Conversation|Page::Center(_)|Page::Reader(_)) || !hit.0.contains((x,y).into()){return Ok(())}
    let Some(Some(node))=hit.1.get(usize::from(y-hit.0.y)) else{return Ok(())};
    let focused=matches!(a.page,Page::Conversation);
    if a.typing{if let Some(i)=a.window(){a.host.release(&a.wins[i].id)?;}}
    a.navigate(*node);
    a.page=if focused && a.window().is_some(){Page::Conversation}else{Page::Home};
    Ok(())
}
fn confirm_old_chat(a:&mut App,i:usize)->bool{
    if !std::mem::take(&mut a.close_source){return false}
    let source=&a.wins[i];
    a.page=Page::ConfirmX(format!("Role moved. Close the old chat {}? This stops that client and removes its MAID entry. Cancel keeps the old chat and its history.",a.caption(source)),false,ConfirmTarget::Conversation(source.id.clone()));
    true
}

fn click(a:&mut App,db:&Path,action:Click)->Result<()>{
    handle_click(a,db,action,true)
}
fn handle_click(a:&mut App,db:&Path,action:Click,explicit_restart:bool)->Result<()>{
    if let Click::AfterMove(close)=action{
        if matches!(a.page,Page::Transfer(_)|Page::TransferNew(..)){a.close_source=close;}
        return Ok(())
    }
    if a.recovery().is_some() && !matches!(action,Click::Role|Click::SavedHistory|Click::Restart|Click::Shell|Click::Close|Click::SwitchPane|Click::Inbox|Click::Cancel){return Ok(())}
    if let Click::Restore(all)=action{
        ensure!(matches!(a.page,Page::Home),"Return to project first");
        let p=a.project().context("Select project")?;
        a.note=a.host.restore_group((!all).then_some(a.projects[p].1.as_path()))?;
        return Ok(())
    }
    if action==Click::SavedHistory{
        let w=&a.wins[a.recovery().context("Select stopped chat")?];
        let root=if w.secretary{load_secretary(&a.state,&a.index,&a.clients).0}else{a.projects[w.p].1.clone()};
        let mut picker=Picker::scan(root,a.state.clone(),vec![w.kind.splitn(3,'-').last().unwrap().to_owned()],a.demo)?;
        picker.relink=Some(w.id.clone());
        a.page=Page::Reopen(picker);
        return Ok(())
    }
    let press=|a:&mut App,code,mods|key(a,KeyEvent::new(code,mods),db,1).map(|_|());
    match action {
        Click::Document(i)=>{
            if let Page::Reader(v)=&mut a.page{v.open(i)?}
            return Ok(())
        }
        Click::TakeInput=>{
            if a.offered_input(){
                let (id,ticket)=a.layout.input_offer.take().unwrap();
                a.host.take_input(&id,&ticket)?;
                a.typing=true;
                a.scroll_to_live();
                a.note.clear();
            }
            return Ok(())
        }
        Click::StartTyping=>{
            if !a.typing && matches!(a.page,Page::Conversation){return press(a,K::Enter,Mod::NONE)}
            return Ok(())
        }
        Click::ReadOnly=>{
            if a.typing && matches!(a.page,Page::Conversation){
                a.release_input()?;
                a.note.clear();
            }
            return Ok(())
        }
        Click::RemoteMode=>{
            if matches!(a.page,Page::Help(_)){return press(a,K::Char('r'),Mod::NONE)}
            return Ok(())
        }
        Click::SkillToggle if matches!(a.page,Page::Skills(..))=>return press(a,K::Enter,Mod::NONE),
        Click::Address=>return press(a,K::Char('l'),Mod::CONTROL),
        Click::BrowseRow(index)=>{
            if let Page::Folder(_,j,_)|Page::SecBrowse(_,j,..)=&mut a.page{
                *j=index;
                return press(a,K::Enter,Mod::NONE)
            }
            return Ok(())
        }
        Click::Client(i)=>{
            match &mut a.page{
                Page::New(c)=>*c=i,
                Page::Setup(_,c,on)|Page::TransferNew(_,c,on,_)=>{*c=i;*on=true;}
                _=>return Ok(())
            }
            a.save_focus=false;a.cancel_focus=false;return Ok(())
        }
        Click::Mode(i)=>{
            if let Page::Send(_,_,_,j)=&mut a.page{*j=4;a.delivery_mode=i;a.cancel_focus=false;}
            return Ok(())
        }
        Click::Cycle(right)=>{
            match &mut a.page{
                Page::Changes(_)=>{},
                Page::Send(_,_,_,j)=>*j=0,
                Page::Setup(_,_,on)|Page::TransferNew(_,_,on,_)=>*on=false,
                Page::Transfer(_)=>{},
                _=>return Ok(())
            }
            a.save_focus=false;a.cancel_focus=false;
            return press(a,if right{K::Right}else{K::Left},Mod::NONE)
        }
        _=>{}
    }
    if a.typing && a.window().is_some_and(|i|a.wins[i].kind.starts_with("recovery-")) && action!=Click::SwitchPane{return Ok(())}
    if action==Click::Shell{
        let i=a.recovery().filter(|&i|a.wins[i].alive).context("Shell unavailable")?;
        a.enable_typing(i)?;
        a.page=Page::Conversation;
        a.note.clear();
        return Ok(())
    }
    if action==Click::Restart{
        if matches!(a.page,Page::Reader(_)){
            let i=a.window().context("Select a conversation")?;
            let w=&a.wins[i];
            ensure!(w.visible && w.external.is_none() && !w.managed_live(),"Window changed. Check its current state.");
            press(a,K::Esc,Mod::NONE)?;
        }
        ensure!(a.recovery().is_some(),"Window changed. Check its current state.");
        let i=a.window().context("Select a conversation")?;
        let w=&a.wins[i];
        if !w.starts_new_chat() && crate::adapters::confirm_resume(&w.kind) {
            if let Some(saved)=a.host.upgrade_identities()?.and_then(|mut ids|ids.remove(&w.id)){
                a.page=Page::ConfirmX(format!("Restart {}? Pi cannot verify other writers. Close other copies of this chat first.",a.caption(w)),false,
                    ConfirmTarget::RestartPi{id:w.id.clone(),saved,focused:matches!(a.page,Page::Conversation)});
                return Ok(())
            }
            anyhow::bail!("No verified Pi conversation. Open History (A) or start a new chat.")
        }
        let fresh=w.starts_new_chat();
        if explicit_restart {a.host.restart_client(&w.id)?;}
        else {a.host.open_stopped(&w.id)?;}
        a.wins[i].screen=None;
        a.scroll_to_live();
        a.open_conversation(i);
        a.note=if fresh{"New chat started. Role and task preserved."}
            else{"Client restarted. Role and task preserved."}.into();
        return Ok(())
    }
    if action==Click::ManageTask{return center::manage(a)}
    if action==Click::Inbox{
        center::handle(a,KeyEvent::new(K::Char('i'),Mod::ALT))?;
        return Ok(())
    }
    if action==Click::ReadReply {
        if let Some(i)=a.window(){
            if let Some(t)=a.envelopes.iter().find(|t|t["from"]==a.wins[i].id && t["status"]=="done" && t["auto"]==true){
                let body=format!("Reply\n\n{}",t["summary"].as_str().unwrap_or(""));
                if a.typing{a.release_input()?;}
                a.page=Page::Reply(body,0,matches!(a.page,Page::Conversation));
            }
        }
        return Ok(())
    }
    if matches!(a.page,Page::Changes(_)){return Ok(())}
    if let Page::Center(v)=&mut a.page {match action {
        Click::CenterRow(i)=>v.select(i),
        Click::InboxOpen=>{center::handle(a,KeyEvent::new(K::Enter,Mod::NONE))?;},
        Click::InboxRead=>center::mark_read(a)?,
        _=>{}
    }return Ok(())}
    if let Page::Reopen(picker) = &mut a.page {
        match action {
            Click::ReopenSection(section) => picker.select_section(section),
            Click::ReopenRefresh => picker.refresh(&a.state, &a.clients, a.demo)?,
            Click::ReopenRow(index) => picker.select_row(index),
            _ => {},
        }
        return Ok(());
    }
    if let Page::ConfirmX(_,yes,target)=&mut a.page {
        if let ConfirmTarget::Receive{choice,..}=target {
            match action {
                Click::ReceiveField(i,right)=>{choice.field=i;choice.adjust(if right{K::Right}else{K::Left});return Ok(())},
                Click::Confirm|Click::Cancel=>choice.field=3,
                _=>{},
            }
        }
        match action {Click::Confirm=>*yes=true,Click::Cancel=>*yes=false,_=>return Ok(())}
        key(a,KeyEvent::new(K::Enter,Mod::NONE),db,1)?;return Ok(())
    }
    if action==Click::NativeResume{return open_native_history(a)}
    if action==Click::SwitchPane{
        if !a.compact{return Ok(())}
        if matches!(a.page,Page::Conversation) || (matches!(a.page,Page::Home) && a.folded){
            a.release_input()?;
            a.folded=false;
            a.page=Page::Home;
            a.note.clear();
        }else if matches!(a.page,Page::Home){
            let target=a.window().or_else(||a.project().and_then(|p|a.wins.iter().position(|w|w.visible && !w.secretary && w.p==p)));
            if let Some(i)=target{a.open_conversation(i);
                if crate::host::registry::mode()=="lazy"&&a.recovery()==Some(i)&&!a.wins[i].starts_new_chat()&&a.wins[i].kind!="shell"{return handle_click(a,db,Click::Restart,false)}
            }
            else{a.note="No conversation selected. Select a session or start one.".into();}
        }
        return Ok(())
    }
    a.cancel_focus=false;
    if action==Click::Cancel {key(a,KeyEvent::new(K::Esc,Mod::NONE),db,1)?;return Ok(())}
    if action==Click::OtherFolder {
        if let Page::Setup(dir,c,_)=&a.page {
            a.save_focus=false;
            a.page=sec_browse(if dir.is_dir(){dir.clone()}else{a.index.parent().unwrap_or(dir).to_owned()},dir.clone(),*c)?;
        }
        return Ok(())
    }
    if let Click::Field(i)=action{
        a.save_focus=false;
        match &mut a.page{Page::Setup(_,_,b)|Page::TransferNew(_,_,b,_)=>*b=i==1,Page::Edit(_,j)=>*j=i,_=>{}}
        return Ok(())
    }
    if action==Click::NewTarget{a.save_focus=false;key(a,KeyEvent::new(K::Char('n'),Mod::NONE),db,1)?;return Ok(())}
    if action == Click::Ready {
        let i = a.window().context("Select a live, writable conversation")?;
        let win = &a.wins[i];
        ensure!(win.alive && win.external.is_none(), "Select a live, writable conversation");
        ensure!(!a.typing, "Press Ctrl+] to release input before allowing a task");
        ensure!(center::status(a,win)!="Occupied","{}",crate::occupied::GUIDE);
        let ai=Policy::Automatic.automatic(&win.kind);
        let mode=match win.policy{
            Policy::Automatic if ai=>0,Policy::Idle if ai=>1,
            Policy::Disabled=>if ai{3}else{1},
            _=>if ai{2}else{0}
        };
        a.page = Page::ConfirmX(
            "Save receiving settings? The next queued task can run immediately. Only continue at an empty and idle prompt.".into(),
            false,
            ConfirmTarget::Receive { id: win.id.clone(), focused: matches!(a.page, Page::Conversation),
                choice:ReceiveChoice{mode,ai,count:0,time:0,field:3,multiple:crate::host::supports_followup(&win.kind)} },
        );
        return Ok(());
    }
    if action==Click::ReviewReceipt{return a.review_receipt()}
    if action==Click::StopReceiving {
        let i=a.window().context("Select a live, writable conversation")?;
        a.host.stop_receiving(&a.wins[i].id)?;
        a.wins[i].receive_left=0;a.wins[i].policy=Policy::Manual;
        a.note="Stopped future delivery. Tasks already sent can finish.".into();
        return Ok(());
    }
    if let Page::Send(_,_,_,j)=&mut a.page{
        *j=match action{Click::Target=>0,Click::Message=>1,Click::ImportTask=>2,Click::ImportNote=>3,Click::Submit=>5,_=>return Ok(())};
        if *j<2{return Ok(())}
    }else if action==Click::Submit{a.save_focus=form_field(&a.page).is_some();}
    else if action!=Click::SendTask && matches!(a.page,Page::Conversation){

        if action==Click::Open{
            a.release_input()?;
            return key(a,KeyEvent::new(K::Esc,Mod::NONE),db,1).map(|_|())
        }
        if a.typing{let i=a.window().context("No active conversation")?;a.host.release(&a.wins[i].id)?;a.typing=false;}
        a.folded=false;a.page=Page::Home;
    }
    if action==Click::SendTask && a.typing {a.release_input()?;}
    let code=match action{Click::Cancel=>K::Esc,Click::Role=>K::Char('e'),Click::Transfer=>K::Char('t'),Click::Close=>K::Delete,Click::SendTask=>K::Char('k'),_=>K::Enter};
    key(a,KeyEvent::new(code,if matches!(action,Click::Role|Click::Transfer){Mod::ALT}else if action==Click::SendTask{Mod::CONTROL}else{Mod::NONE}),db,1)?;Ok(())
}
fn open_native_history(a:&mut App)->Result<()> {
    let p=a.project().context("Select a project")?;
    let mut picker=Picker::scan(a.projects[p].1.clone(),a.state.clone(),a.clients.clone(),a.demo)?;
    picker.origin=a.window().and_then(|i|a.wins[i].external.clone());
    a.navigate(Node::Project(p));
    a.folded=false;
    a.page=Page::Reopen(picker);
    Ok(())
}

fn skill_lines(root:&str,id:&str,state:&serde_json::Value,color:bool)->Vec<Line<'static>>{
    let active=state["active"]==true;
    let accent=themed(color,Color::Rgb(91,194,246)).add_modifier(Modifier::BOLD);
    let muted=themed(color,Color::Rgb(153,179,194));
    let badge=themed(color,if active{Color::LightGreen}else{Color::Yellow}).add_modifier(Modifier::BOLD);
    let scope=if id.is_empty(){"Project default"}else if state["window"].is_null(){"This chat (inherits project)"}else{"This chat (until host exits)"};
    let mut lines=vec![
        Line::from(vec![Span::styled(if active{"[ ON ]"}else{"[ OFF ]"},badge),Span::styled("  File management",accent)]),
        Line::from(vec![Span::styled("Scope   ",muted),Span::raw(scope)]),
        Line::from(vec![Span::styled("Folder  ",muted),Span::styled(root.to_owned(),themed(color,Color::LightCyan))]),
        Line::default(),
        Line::styled(if active{"Ask the agent to read window_context before editing."}else{"Disabled. The rules below are a preview."},muted),
    ];
    let body=crate::project_skill::FILES.splitn(3,"---").nth(2).unwrap_or_default();
    for line in body.trim().lines(){
        if let Some(title)=line.strip_prefix("# ").or_else(||line.strip_prefix("## ")){
            lines.push(Line::default());
            lines.push(Line::styled(title,accent));
        }else if let Some(item)=line.strip_prefix("- "){
            lines.push(Line::from(vec![Span::styled("• ",accent),Span::raw(item)]));
        }else if !line.is_empty(){
            lines.push(Line::default());
            lines.push(Line::raw(line));
        }
    }
    lines
}

#[test]
fn skill_panel_colors_and_plain_fallback(){
    for (active,label,fg) in [(true,"[ ON ]",Color::LightGreen),(false,"[ OFF ]",Color::Yellow)]{
        for color in [true,false]{
            let mut term=Terminal::new(ratatui::backend::TestBackend::new(32,12)).unwrap();
            let lines=skill_lines("工程/资料","",&serde_json::json!({"active":active}),color);
            term.draw(|f|f.render_widget(Paragraph::new(lines).wrap(Wrap{trim:false}),f.area())).unwrap();
            let buf=term.backend().buffer();
            assert_eq!(buf[(0,0)].fg,if color{fg}else{Color::Reset});
            assert_eq!((0..label.len()).map(|x|buf[(x as u16,0)].symbol()).collect::<String>(),label);
            assert_eq!(buf[(8,2)].symbol(),"工");
            if color{assert_ne!(buf[(0,1)].fg,buf[(8,2)].fg);}
        }
    }
}

fn show_skill(a:&mut App,root:String,id:String,change:Option<&str>)->Result<()>{
    let state=a.host.project_skill(Path::new(&root),&id,change)?;
    a.page=Page::Skills(root,id,state,0);
    Ok(())
}
fn key(a:&mut App,k:KeyEvent,db:&Path,page:usize)->Result<bool>{
    if a.typing && matches!(a.page,Page::Conversation) && a.layout.find.is_none() {
        if k.kind==KeyEventKind::Release{return Ok(true)}
        if k.code==K::Char(']') && k.modifiers==Mod::CONTROL {
            a.release_input()?;
            a.note.clear();
        } else if let Some(i)=a.window(){
            let w=&a.wins[i];
            if w.alive && !w.output_unavailable && w.external.is_none(){
                if let Some(bytes)=client_key(&w.kind,k){
                    if let Err(err)=a.host.input(&w.id,&bytes){
                        if k.code==K::Esc {let _=a.release_input();a.page=Page::Home;}
                        return Err(err)
                    }
                    a.scroll_to_live()
                }
            }
        }
        return Ok(true)
    }
    if k.kind==KeyEventKind::Release || (k.kind==KeyEventKind::Repeat && matches!(k.code,K::Enter|K::Delete)){return Ok(true)}
    if k.code==K::F(6) && k.kind==KeyEventKind::Press && k.modifiers.is_empty() && a.offered_input(){
        click(a,db,Click::TakeInput)?;
        return Ok(true)
    }
    if let Some(i)=a.recovery(){
        if a.wins[i].kind!="shell" && k.modifiers==Mod::ALT && k.code==K::Char('e'){
            a.original=ledger::snapshot(db,&a.wins[i].id)?;
            a.page=Page::Edit(a.original.clone(),0);
            return Ok(true)
        }
        if k.modifiers.is_empty(){
            match k.code{
                K::Enter if crate::host::registry::mode()=="manual"=>{a.note="Manual recovery: press R to restart.".into();return Ok(true)}
                K::Enter if !a.wins[i].starts_new_chat() && a.wins[i].kind!="shell"=>{handle_click(a,db,Click::Restart,false)?;return Ok(true)}
                K::PageUp|K::PageDown=>{a.slide(k.code==K::PageDown,10);return Ok(true)}
                K::Char('a'|'A') if a.wins[i].kind!="shell"=>{click(a,db,Click::SavedHistory)?;return Ok(true)}
                K::Char('r'|'R'|'s'|'S') if k.kind==KeyEventKind::Press=>{
                    click(a,db,if matches!(k.code,K::Char('r'|'R')){Click::Restart}else{Click::Shell})?;
                    return Ok(true)
                }
                K::Esc=>{
                    if matches!(a.page,Page::Home) && !a.wins[i].secretary{a.navigate(Node::Project(a.wins[i].p))}
                    a.page=Page::Home;a.folded=false;return Ok(true)
                }
                K::Delete=>{a.page=Page::Home;a.folded=false;}
                K::Up|K::Down|K::Enter|K::Char('q'|'Q'|'a'|'A') if matches!(a.page,Page::Home)=>{}
                _=>return Ok(true)
            }
        }else if !(k.modifiers==Mod::ALT && k.code==K::Char('i')) && !(k.modifiers==Mod::CONTROL && k.code==K::Char('b')){return Ok(true)}
    }
    if matches!(a.page,Page::Home|Page::Setup(..)|Page::Folder(..)|Page::SecBrowse(..)|Page::Conversation){a.carets=[usize::MAX;5];}
    if matches!(a.page,Page::Home) && k.modifiers==Mod::ALT && k.code==K::Char('k'){
        let (p,id)=match a.selected{
            Node::Project(p)=>(p,String::new()),
            Node::Window(i) if a.wins[i].external.is_none() && !a.wins[i].secretary=>(a.wins[i].p,a.wins[i].id.clone()),
            _=>{a.note="Select a project or managed conversation.".into();return Ok(true)}
        };
        show_skill(a,a.projects[p].1.to_string_lossy().into_owned(),id,None)?;
        return Ok(true)
    }
    if let Page::Skills(root,id,..)=&a.page {
        if k.code==K::Esc {a.page=Page::Home;return Ok(true)}
        if k.code==K::Enter || (k.code==K::Delete && !id.is_empty()){
            let mode=if k.code==K::Delete{"inherit"}else{"toggle"};
            show_skill(a,root.clone(),id.clone(),Some(mode))?;
            return Ok(true)
        }
    }
    if let Page::Reply(_,_,full)=a.page {
        if k.code==K::Esc {a.page=if full{Page::Conversation}else{Page::Home};return Ok(true)}
    }
    if workspace::handle(a,k,page)?{return Ok(true)}
    if reader::handle(a,k,page)?{return Ok(true)}
    if changes::handle(a,k,page)?{return Ok(true)}
    if center::handle(a,k)? {return Ok(true)}
    if draft_key(a,k){return Ok(true)}
    if let Page::Reopen(picker) = &mut a.page {
        if let Some((_,offset,limit))=&mut picker.snapshot {
            match k.code {
                K::Esc=>picker.close_view(),
                K::Char('r'|'R')=>picker.view(&a.state)?,
                K::Up|K::PageUp=>*offset=offset.saturating_add(if k.code==K::Up{1}else{page}).min(*limit),
                K::Down|K::PageDown=>*offset=offset.saturating_sub(if k.code==K::Down{1}else{page}),
                K::Home=>*offset=*limit,K::End=>*offset=0,
                _=>{}
            }
            return Ok(true)
        }
        if picker.busy() || picker.search(k.code) { return Ok(true); }
        match k.code {
            K::Esc => { a.page = Page::Home; a.note.clear(); }
            K::Char('r' | 'R') if !k.modifiers.intersects(Mod::ALT | Mod::CONTROL) && k.kind==KeyEventKind::Press => picker.refresh(&a.state, &a.clients, a.demo)?,
            K::Tab | K::BackTab | K::Left | K::Right => picker.select_section(
                if picker.section == Section::Resume { Section::External } else { Section::Resume }),
            K::Up | K::Down => picker.select_row(step(picker.selected, picker.len(), k.code)),
            K::Enter if picker.section == Section::Resume && picker.len() != 0 => {
                picker.resume(&a.state, a.launch_size,k.modifiers.contains(Mod::SHIFT))?;
            }
            K::Char('l'|'L') if picker.section==Section::Resume=>{
                let project=picker.project.clone();
                let row=picker.pin(&a.state)?;
                let hint=picker.role_hint(None);
                a.scroll_to_live();a.note.clear();
                let p=a.projects.iter().position(|(_,path)|path==&project).context("Project selection changed")?;
                let i=upsert_external(a,db,p,row)?;
                let id=a.wins[i].id.clone();
                attach_role(a,db,&id,hint);
                a.navigate(Node::Window(i));
                a.page=Page::Conversation;
            }
            K::Char('v'|'V') => picker.view(&a.state)?,
            K::Enter if picker.section == Section::External => {
                if let Some(mut row) = picker.external_row() {
                    let project = picker.project.clone();
                    let hint=picker.role_hint(Some(&row));
                    external::claim(&a.state, &row)?;
                    row.claimed = true;
                    let p = a.projects.iter().position(|(_, path)| path == &project).context("Project selection changed")?;
                    let i = upsert_external(a, db, p, row)?;
                    let id=a.wins[i].id.clone();
                    attach_role(a,db,&id,hint);
                    a.navigate(Node::Window(i));
                    a.page = Page::Conversation;
                }
            }
            _ => {},
        }
        return Ok(true);
    }
    if let Page::ConfirmX(_, yes, expected @ ConfirmTarget::Receive { id, choice, .. }) = &a.page {
        if !a.window().is_some_and(|i| {
            let win = &a.wins[i];
            win.id == *id && win.alive && win.visible && win.external.is_none()
        }) {
            a.page = Page::Home;
            a.note = "The target conversation changed. Open a new confirmation.".into();
            return Ok(true);
        }
        match k.code {
            K::Up | K::Down | K::Tab | K::BackTab | K::Left | K::Right | K::Char(' ') => {
                if let Page::ConfirmX(_, yes, ConfirmTarget::Receive{choice,..}) = &mut a.page {
                    match k.code {
                        K::Up|K::Down|K::Tab|K::BackTab=>choice.field=if choice.limited(){step(choice.field,4,k.code)}else{3-choice.field},
                        _ if choice.field==3=>*yes=!*yes,
                        _=>choice.adjust(k.code),
                    }
                }
            }
            K::Esc | K::Char('n' | 'N') => a.page = expected.return_page(),
            K::Enter => {
                if choice.field!=3 {
                    if let Page::ConfirmX(_,_,ConfirmTarget::Receive{choice,..})=&mut a.page {choice.field=3;}
                    return Ok(true);
                }
                let allowed = *yes;
                let back = expected.return_page();
                let id = id.clone();
                let count=RECEIVE_COUNTS[choice.count];
                let time=RECEIVE_MINUTES[choice.time];
                let policy=choice.policy();
                a.page = back;
                if allowed {
                    ensure!(!a.wins.iter().any(|w|w.id==id && center::status(a,w)=="Occupied"),"{}",crate::occupied::GUIDE);
                    if let Some(policy)=policy{
                        a.host.policy(&id,policy)?;
                        if let Some(w)=a.wins.iter_mut().find(|w|w.id==id){w.policy=policy;w.receive_left=0;}
                        a.note=format!("Receiving: {policy:?}");
                        return Ok(true)
                    }
                    a.host.receive(&id,count,time)?;
                    if let Some(w)=a.wins.iter_mut().find(|w|w.id==id){w.policy=Policy::Manual;}
                    let quota=if count==0{"unlimited tasks".into()}else{format!("{count} task(s)")};
                    let ends=if time==0{"until stopped".into()}else{format!("for {time} min")};
                    a.note=format!("Allowed {quota} {ends} in this window.");
                }
            }
            _ => {}
        }
        return Ok(true);
    }
    if let Page::ConfirmX(_,yes,target @ ConfirmTarget::Manage{id,task,queued,..})=&a.page{
        match k.code{
            K::Esc|K::Char('n'|'N')=>a.page=target.return_page(),
            K::Left|K::Right|K::Tab|K::BackTab=>{
                if let Page::ConfirmX(_,confirm,_)=&mut a.page{*confirm=!*confirm;}
            }
            K::Enter=>{
                let (id,task,queued,confirmed)=(id.clone(),task.clone(),*queued,*yes);
                a.page=target.return_page();
                center::refresh(a);
                if confirmed{
                    if queued{a.host.cancel_queued(&id,&task)?;}else{a.host.close_receipt_wait(&id,&task)?;}
                    a.note=if queued{"Removed before delivery."}else{"Stopped waiting. Client still running."}.into();
                    a.envelopes=a.host.tasks()?;
                    center::refresh(a);
                }
            }
            _=>()
        }
        return Ok(true)
    }
    if let Page::ConfirmX(_,yes,target @ ConfirmTarget::Receipt{id,task,..})=&a.page {
        let back=target.return_page();
        match k.code{
            K::Esc|K::Char('n'|'N')=>a.page=back,
            K::Left|K::Right|K::Tab|K::BackTab=>{
                if let Page::ConfirmX(_,confirm,_)=&mut a.page{*confirm=!*confirm;}
            },
            K::Enter=>{
                let (id,task,confirmed)=(id.clone(),task.clone(),*yes);
                a.page=back;
                if confirmed{
                    if a.waiting_receipt()!=Some((id.as_str(),task.as_str())){
                        a.note="The original task changed. Check its latest receipt.".into();
                        return Ok(true)
                    }
                    a.host.close_receipt_wait(&id,&task)?;
                    if let Some(w)=a.wins.iter_mut().find(|w|w.id==id){w.receive_left=0;}
                    if let Some(row)=a.envelopes.iter_mut().find(|row|row["task_id"]==task){
                        row["status"]=serde_json::json!("failed");
                        row["failure_reason"]=serde_json::json!("receipt_wait_closed");
                    }
                    a.note="Stopped waiting. No input was sent. Queued tasks need permission again.".into();
                }
            },
            _=>(),
        }
        return Ok(true)
    }
    if let Page::ConfirmX(_,yes,target @ ConfirmTarget::RestartPi{id,saved,..})=&a.page {
        let back=target.return_page();
        match k.code {
            K::Esc|K::Char('n'|'N')=>a.page=back,
            K::Left|K::Right|K::Tab|K::BackTab=>{
                if let Page::ConfirmX(_,yes,_)=&mut a.page{*yes=!*yes;}
            }
            K::Enter=>{
                let request=yes.then(||(id.clone(),saved.clone()));
                a.page=back;
                if let Some((id,saved))=request{
                    let i=a.window().filter(|&i|a.wins[i].id==id).context("Selected Pi window changed")?;
                    a.host.restart_pi(&id,&saved)?;
                    a.wins[i].screen=None;
                    a.scroll_to_live();
                    a.open_conversation(i);
                    a.note="Pi restarted. Role and task preserved.".into();
                }
            }
            _=>()
        }
        return Ok(true)
    }
    if let Page::ConfirmX(_,_,expected)=&a.page {
        if a.confirm_target().as_ref()!=Some(expected){
            a.page=Page::Home;a.note="Selection changed. Open a new confirmation.".into();return Ok(true)
        }
    }
    if matches!(a.page,Page::SecPath(..)) && k.code==K::Esc {if let Some(prev)=a.address_back.take(){a.page=*prev;return Ok(true)}}
    if matches!(a.page,Page::Home|Page::Conversation) && !a.typing && matches!(k.code,K::Char('r'|'R')) && k.modifiers==Mod::ALT{
        a.review_receipt()?;return Ok(true)
    }
    if matches!(a.page,Page::Home|Page::Conversation) && k.code==K::Char('k') && k.modifiers.contains(Mod::CONTROL){
        let i=a.window().context("Select a source conversation")?;
        if a.typing{a.host.release(&a.wins[i].id)?;a.typing=false;}
        a.original=ledger::snapshot(db,&a.wins[i].id)?;a.folded=false;a.note.clear();
        let target=a.wins.iter().find(|v|v.managed_live() && v.id!=a.wins[i].id).map(|v|v.id.clone()).unwrap_or_default();
        a.delivery_mode=0;a.page=Page::Send(a.wins[i].id.clone(),target,String::new(),0);return Ok(true)
    }
    if (matches!(a.page,Page::Conversation) || (a.compact && matches!(a.page,Page::Home))) && k.code==K::Char('b') && k.modifiers.contains(Mod::CONTROL){if k.kind==KeyEventKind::Press{
        if a.compact && matches!(a.page,Page::Conversation){return key(a,KeyEvent::new(K::Esc,Mod::NONE),db,page)}
        a.folded=!a.folded;}return Ok(true)}
    if k.code==K::Esc{a.folded=false;}
    if matches!(a.page,Page::Home) || k.code==K::Esc{a.save_focus=false;a.cancel_focus=false;}
    if matches!(a.page,Page::Transfer(_)|Page::TransferNew(..)) && k.modifiers.is_empty() && matches!(k.code,K::Char('c'|'C')){
        if k.kind==KeyEventKind::Press{a.close_source=!a.close_source;}
        return Ok(true)
    }
    let on_actions=(a.save_focus && form_field(&a.page).is_some()) || matches!(a.page,Page::Send(_,_,_,5));
    if on_actions {
        match k.code {
            K::Left|K::Right=>{a.cancel_focus=!a.cancel_focus;return Ok(true)}
            K::Tab|K::Down if !a.cancel_focus=>{a.cancel_focus=true;return Ok(true)}
            K::BackTab|K::Up if a.cancel_focus=>{a.cancel_focus=false;return Ok(true)}
            K::Enter if a.cancel_focus=>return key(a,KeyEvent::new(K::Esc,Mod::NONE),db,page),
            K::Esc|K::Tab|K::Down=>{},
            _ if a.cancel_focus=>return Ok(true),
            _=>{}
        }
    }
    let backwards=matches!(k.code,K::BackTab|K::Up);
    a.cancel_focus=backwards && (form_field(&a.page).is_some_and(|(i,_)|i==0 && !a.save_focus) || matches!(a.page,Page::Send(_,_,_,0)));
    if let Page::Folder(dir,..)|Page::SecBrowse(dir,..)=&a.page{
        if k.code==K::Char('l') && k.modifiers.contains(Mod::CONTROL){
            let d=dir.clone();let prev=std::mem::replace(&mut a.page,Page::SecPath(String::new(),d,0));a.address_back=Some(Box::new(prev));return Ok(true)
        }
    }
    if let Page::SecPath(v,..)=&a.page{if k.code==K::Enter && a.address_back.is_some(){
        let dir=valid_dir(Path::new(v.trim().trim_matches('"')))?;
        a.page=match *a.address_back.take().unwrap(){Page::SecBrowse(_,_,_,orig,c)=>sec_browse(dir,orig,c)?,_=>folder(dir)?};return Ok(true)
    }}
    // Windows may deliver a clipboard line break as Ctrl+Enter. It is text,
    // never a request to review or save the draft.
    if matches!(a.page,Page::Edit(..)) && k.code==K::Enter && k.modifiers.contains(Mod::CONTROL){
        paste_draft(a," ");return Ok(true)
    }
    if let Some((pos,count))=form_field(&a.page){
        let here=if a.save_focus{count}else{pos};
        if matches!(k.code,K::Up|K::Down|K::Tab|K::BackTab){
            let next=step(here,count+1,k.code);a.save_focus=next==count;
            if !a.save_focus{match &mut a.page{Page::Setup(_,_,b)|Page::TransferNew(_,_,b,_)=>*b=next==1,Page::Edit(_,i)=>*i=next,_=>{}}}
            return Ok(true)
        }
        if a.save_focus && k.code!=K::Enter && k.code!=K::Esc{return Ok(true)}
        if !a.save_focus && k.code==K::Enter && !matches!(a.page,Page::Setup(_,_,false)){a.save_focus=true;return Ok(true)}
        if a.save_focus && k.code==K::Enter{a.save_focus=false;if let Page::Setup(_,_,b)=&mut a.page{*b=true;}}
    }
    if k.code==K::Esc {
        if let Page::TransferNew(_,_,_,previous)=a.page {
            a.page=Page::Transfer(previous);
            a.note.clear();
            return Ok(true)
        }
    }
    if k.code==K::Esc{if let Page::SecBrowse(_,_,_,d,c)|Page::SecPath(_,d,c)=&a.page{a.page=Page::Setup(d.clone(),*c,false);a.note.clear();return Ok(true)}a.page=Page::Home;a.note.clear();a.release_input()?;return Ok(true)}
    let w=a.window();
    match &mut a.page {
        Page::Reader(_)|Page::Changes(_)|Page::Center(_)=>unreachable!(),
        Page::Send(src,dst,msg,j)=>{match k.code{
            K::Up|K::Down|K::Tab|K::BackTab=>*j=step(*j,6,k.code),
            K::Left|K::Right|K::Char(' ') if *j==0=>{let ids:Vec<_>=a.wins.iter().filter(|v|v.managed_live() && v.id!=*src).map(|v|&v.id).collect();if !ids.is_empty(){let k=step(ids.iter().position(|id|**id==*dst).unwrap_or(0),ids.len(),k.code);*dst=ids[k].clone();}},
            K::Enter if *j==2 || *j==3=>{let value=clean_message(&a.original[*j-1]);ensure!(!value.is_empty(),"Source field is empty");*msg=value;a.carets[0]=usize::MAX;*j=1;},
            K::Enter|K::Left|K::Right|K::Char(' ') if *j==4=>a.delivery_mode=step(a.delivery_mode,3,if k.code==K::Left{K::Left}else{K::Right}),
            K::Enter if *j==5=>{let target=a.wins.iter().find(|v|v.id==*dst && v.visible).context("Select an available target")?;
                ensure!(*src!=*dst && target.managed_live() && a.wins.iter().any(|w|w.id==*src && w.managed_live()),"Target is read only or has exited");
                a.host.dispatch(src,dst,msg,a.delivery_mode!=0,a.delivery_mode==2)?;
                let label=destination(a,&target.id);a.page=Page::Home;a.note=format!("Queued for {label}. Check Alt+J for delivery.");},
            K::Enter=>*j=if *j==0{1}else{5},_=>{}
        }}
        Page::New(j)=>{let mut ix=*j;match k.code{K::Left|K::Right|K::Char(' ')=>ix=step(ix,a.clients.len(),k.code),K::Enter=>{let p=a.project().unwrap();let info=a.host.create(&a.projects[p].1,&a.clients[ix],false,a.launch_size.0,a.launch_size.1)?;a.awaiting=Some(info.id);a.page=Page::Home;return Ok(true)},_=>{}}a.page=Page::New(ix)}
        Page::Setup(dir,c,on_client)=>{match k.code{
            K::Up|K::Down|K::Tab|K::BackTab=>*on_client=!*on_client,
            K::Left|K::Right|K::Char(' ')=>{if *on_client{*c=step(*c,a.clients.len(),k.code)}else{cycle_folder(&mut a.folder_choices,dir,k.code);}},
            K::Char('i'|'I') if !*on_client=>a.page=Page::SecPath(String::new(),dir.clone(),*c),
            K::Char('b'|'B')|K::Enter if !*on_client=>a.page=sec_browse(if !dir.is_dir(){a.index.parent().unwrap_or(dir).to_owned()}else{dir.clone()},dir.clone(),*c)?,
            K::Enter=>{
                let cwd=prepare_secretary_dir(dir,&a.index)?;
                let kind=&a.clients[*c];
                let info=a.host.create(&cwd,kind,true,a.launch_size.0,a.launch_size.1)?;
                a.awaiting=Some(info.id);
                a.page=Page::Home;
                if let Err(err)=save_secretary(&a.state,&cwd,kind){
                    a.note=format!("Secretary started. Settings not saved: {err}");
                }
            },_=>{}}}
        Page::SecBrowse(dir,j,rows,original,c)=>match browse_key(dir,*j,rows,k.code){
            Browse::Move(i)=>*j=i,Browse::Open(p)=>a.page=sec_browse(p,original.clone(),*c)?,
            Browse::Drives=>a.page=drive_picker(original.clone(),*c),
            Browse::Use=>a.page=Page::Setup(valid_dir(dir)?,*c,false),
            Browse::Stay=>match k.code{K::Char('d'|'D')=>a.page=drive_picker(original.clone(),*c),K::Char('i'|'I')=>a.page=Page::SecPath(String::new(),original.clone(),*c),_=>{}}
        },
        Page::SecPath(v,_,c)=>match k.code{K::Enter=>{let dir=valid_dir(Path::new(v.trim().trim_matches('"')))?;a.page=Page::Setup(dir,*c,false)},_=>{}},
        Page::Folder(path,j,rows)=>match browse_key(path,*j,rows,k.code){
            Browse::Move(i)=>*j=i,Browse::Open(p)=>a.page=folder(p)?,
            Browse::Drives=>if let Page::SecBrowse(d,i,r,_,_)=drive_picker(PathBuf::new(),0){a.page=Page::Folder(d,i,r)},
            Browse::Stay=>{}, Browse::Use=>{let dir=path.clone();let name=dir.file_name().and_then(|s|s.to_str()).unwrap_or("project");projects::add(&a.index,name,&dir)?;if !a.projects.iter().any(|(_,p)|p==&dir){a.projects.push((name.to_owned(),dir.clone()));}a.page=Page::Home;if let Some(p)=a.projects.iter().position(|(_,p)|p==&dir){a.navigate(Node::Project(p))}}},
        Page::Edit(vals,j)=>match k.code{K::Up|K::Down|K::Tab|K::BackTab=>*j=step(*j,3,k.code),K::Enter=>{if let Some(i)=w{ledger::edit_fields(db,&a.wins[i].id,&a.original,vals)?;a.wins[i].role=vals[0].clone();}a.page=Page::Home;a.note="Role, task and handoff saved".into()},_=>{}},
        Page::Reopen(..)=>unreachable!(),
        Page::ConfirmX(_,yes,_)=>{if matches!(k.code,K::Tab|K::BackTab|K::Left|K::Right){*yes=!*yes;return Ok(true)}if (k.code==K::Enter && !*yes)||matches!(k.code,K::Char('n'|'N')){a.page=Page::Home;return Ok(true)}if matches!(k.code,K::Enter|K::Char('y'|'Y')){match a.selected{
            Node::Project(p)=>{let dir=a.projects[p].1.clone();ensure!(!a.host.list()?.iter().any(|w|w.alive && paths_same(Path::new(&w.cwd),&dir)),"Close active native conversations before removing this project");projects::remove(&a.index,&a.projects[p].0,&dir)?;a.wins.retain(|w|w.p!=p);for w in &mut a.wins{if !w.secretary && w.p>p{w.p-=1}}a.projects.remove(p);a.navigate(Node::Secretary);a.note="Removed from index. Project files untouched.".into();}
            _=>{if let Some(i)=w{let win=&a.wins[i];if let Some(ref row)=win.external{external::unbind(&a.state,row)?;let p=win.p;a.wins[i].visible=false;a.navigate(Node::Project(p));a.page=Page::Home;a.note="Unbound. External conversation unchanged.".into();return Ok(true)}let parent=if win.secretary{Node::Secretary}else{Node::Project(win.p)};
                    a.host.close(&win.id)?;
                    a.wins[i].alive=false;
                    a.wins[i].visible=false;
                    a.navigate(parent);a.note="Conversation closed.".into();}}}a.page=Page::Home;}}
        Page::TransferNew(p,c,client,_)=>{let(np,nc,b)=(*p,*c,*client);match k.code{K::Tab|K::BackTab|K::Up|K::Down=>*client=!b,K::Left|K::Right|K::Char(' ')=>{if b{*c=step(*c,a.clients.len(),k.code)}else{*p=step(*p,a.projects.len(),k.code)}},K::Enter=>{let i=w.context("Source conversation is no longer available")?;ensure!(ledger::snapshot(db,&a.wins[i].id)?==a.original,"Source changed. Reopen the transfer.");let info=a.host.create(&a.projects[np].1,&a.clients[nc],false,a.launch_size.0,a.launch_size.1)?;a.page=Page::Home;if let Err(e)=ledger::transfer_checked(db,&a.wins[i].id,&info.id,&a.original){if a.host.close(&info.id).is_err(){anyhow::bail!("Transfer failed: {e}. New destination still visible; close it with X.")}anyhow::bail!("Transfer failed: {e}. New destination closed.")};a.wins[i].role=String::new();if !confirm_old_chat(a,i){a.awaiting=Some(info.id);}a.note="Transferred to new conversation".into();},_=>{}}}
        Page::Transfer(j)=>{let src=w.context("Source conversation is no longer available")?;let j=*j;let targets=a.targets(src);match k.code{K::Char('n'|'N') if !a.projects.is_empty()=>a.page=Page::TransferNew(if a.wins[src].secretary{0}else{a.wins[src].p},0,false,j),K::Left|K::Right|K::Char(' ')=>a.page=Page::Transfer(step(j,targets.len(),k.code)),K::Enter=>{let &t=targets.get(j).context("Choose an existing target or create a new one")?;{ledger::transfer_checked(db,&a.wins[src].id,&a.wins[t].id,&a.original)?;a.wins[src].role=ledger::role(db,&a.wins[src].id)?;a.wins[t].role=ledger::role(db,&a.wins[t].id)?;if !confirm_old_chat(a,src){a.navigate(Node::Window(t));a.page=Page::Home;}a.note="Role transferred".into();}},_=>{}}}
        Page::Help(row) if k.kind==KeyEventKind::Press && k.modifiers.is_empty() && matches!(k.code,K::Char('r'|'R'))=>{
            a.layout.remote_override=match a.layout.remote_override{None=>Some(true),Some(true)=>Some(false),Some(false)=>None};
            *row=0;
        }
        Page::Skills(_,_,_,row)|Page::Help(row)|Page::Reply(_,row,_)=>match k.code {
            K::Char('?')=>a.page=Page::Home,
            K::Home=>*row=0,
            K::End=>*row=u16::MAX,
            K::Down=>*row=row.saturating_add(1),
            K::Up=>*row=row.saturating_sub(1),
            K::PageDown=>*row=row.saturating_add(page as u16),
            K::PageUp=>*row=row.saturating_sub(page as u16),
            _=>{}
        },
        Page::Conversation=>{
            let Some(i)=w else{return Ok(true)};
            let external=a.wins[i].external.is_some();
            if external && matches!(k.code,K::Home|K::End) {
                a.scroll=if k.code==K::Home{a.wins[i].max_scroll}else{0};return Ok(true)
            }
            if external && !a.typing && k.modifiers.is_empty() && matches!(k.code,K::Char('a'|'A')) {
                open_native_history(a)?;
                return Ok(true)
            }
            if let Some((down,lines))=match k.code {
                K::PageUp=>Some((false,page)),
                K::PageDown=>Some((true,page)),
                K::Up if !a.typing=>Some((false,1)),
                K::Down if !a.typing=>Some((true,1)),
                _=>None,
            }{
                let w=&a.wins[i];
                if !a.typing && a.at_live_edge() && a.pan.limit==0 && client_history(w){
                    browse_client(&a.host,w,w.size.0/2,w.size.1/2,!down,lines.div_ceil(3).clamp(1,12))?;
                }else if !w.output_unavailable{a.slide(down,lines);}
                return Ok(true)
            }
            if external{
                a.note="Saved messages only. A: select a chat to resume.".into();
                return Ok(true)
            }
            match k.code {
            K::Char(']') if k.modifiers.contains(Mod::CONTROL)=>{
                a.release_input()?;
                a.note.clear();
            },
            code if (!a.typing && matches!(code,K::Enter|K::Char('i'))) || (k.modifiers.contains(Mod::CONTROL) && code==K::Char('g'))=>{
                if a.typing{a.release_input()?;}
                else {a.enable_typing(i)?;}
                // Permission changes do not navigate terminal history.
                a.note.clear();
            },
            _ if a.wins[i].output_unavailable=>{},
            _ if a.typing && a.wins[i].alive=>{if let Some(v)=client_key(&a.wins[i].kind,k){a.host.input(&a.wins[i].id,&v)?;a.scroll_to_live()}},
            _=>a.note=if a.wins[i].alive{"Read only. Enter enables input."}else{"Conversation ended. Read only."}.into(),
        }}
        Page::Home=>{a.note.clear();match k.code{
            K::Char('q'|'Q')=>return Ok(false),K::Char('?')=>a.page=Page::Help(0),
            K::Up|K::Down=>{let nodes=a.tree();let i=nodes.iter().position(|n|n==&a.selected).unwrap_or(0);a.navigate(nodes[if k.code==K::Up{i.saturating_sub(1)}else{(i+1).min(nodes.len()-1)}])},
            k if k==K::Char('p') || k==K::Char('P') || (k==K::Enter && a.selected==Node::AddProject)=>a.page=folder(a.project().map(|p|a.projects[p].1.clone()).unwrap_or(std::env::current_dir()?))?,
            K::Enter=>if let Some(i)=w{a.open_conversation(i)}else if let Some(p)=a.project(){if let Some(i)=a.wins.iter().position(|v|v.p==p && v.visible && !v.secretary){a.open_conversation(i)}else{a.note="Press N to create the first conversation.".into()}}else{a.secretary_setup()},
            K::Char('a'|'A') if a.project().is_some()=>{
                open_native_history(a)?;
            },
            K::Delete|K::Char('x'|'X')=>{if let Some(i)=w{a.page=Page::ConfirmX(if a.wins[i].external.is_some(){format!("Unbind {}? The external client remains open.",a.caption(&a.wins[i]))}else{format!("Close {}? Its process will end.",a.caption(&a.wins[i]))},false,ConfirmTarget::Conversation(a.wins[i].id.clone()));}else if let Some(p)=a.project(){a.page=Page::ConfirmX(format!("Remove {} from index? Files stay on disk.",a.projects[p].0),false,ConfirmTarget::Project(a.projects[p].0.clone(),a.projects[p].1.clone()));}},

            K::Char('s'|'S')=>a.secretary_setup(),
            K::Char('n'|'N') if a.project().is_some()=>a.page=Page::New(0),
            K::Char('e'|'E') if k.modifiers==Mod::ALT && w.is_some()=>{a.original=ledger::snapshot(db,&a.wins[w.unwrap()].id)?;a.page=Page::Edit(a.original.clone(),0)},
            K::Char('t'|'T') if k.modifiers==Mod::ALT && w.is_some()=>{let i=w.unwrap();a.original=ledger::snapshot(db,&a.wins[i].id)?;ensure!(a.original.iter().any(|v|!v.is_empty()),"Assign a role or task with Alt+E first");a.close_source=false;a.page=Page::Transfer(0)},
            K::PageUp=>a.slide(false,page),K::PageDown=>a.slide(true,page),_=>{}
        }}
    }
    Ok(true)
}
struct Guard;
impl Drop for Guard{fn drop(&mut self){let _=execute!(io::stdout(),DisableMouseCapture,event::DisableFocusChange,event::DisableBracketedPaste,crossterm::cursor::Show,LeaveAlternateScreen);let _=disable_raw_mode();}}
fn attach_role(a:&mut App,db:&Path,id:&str,hint:Option<String>){
    let Some(name)=hint else{return};
    match ledger::seed_role(db,id,&name){
        Ok(role)=>if let Some(w)=a.wins.iter_mut().find(|w|w.id==id){w.role=role},
        Err(err)=>a.note=format!("Could not save role: {err}"),
    }
}
fn upsert_external(a:&mut App,db:&Path,p:usize,r:external::Row)->Result<usize>{let body="Reading saved messages...".into();apply_external(a,db,p,r,Some(body))}
fn apply_external(a:&mut App,db:&Path,p:usize,r:external::Row,body:Option<String>)->Result<usize>{let id=format!("external:{}",serde_json::to_string(&(&r.project,&r.source,&r.id,&r.instance))?);
    if let Some(i)=a.wins.iter().position(|w|w.id==id){a.wins[i].visible=true;
        let reading=a.window()==Some(i) && a.scroll>0;
        if let Some(body)=body {
            if !reading || body.starts_with("Cannot read") {a.wins[i].body=body;}
        }
        a.wins[i].alive=matches!(r.status.as_str(),"running"|"working"|"idle"|"done");a.wins[i].external=Some(r);return Ok(i)}
    let role=ledger::role(db,&id)?;a.wins.push(Win{starts_new:false,p,name:r.name.clone(),id,kind:String::new(),role,alive:matches!(r.status.as_str(),"running"|"working"|"idle"|"done"),receive_left:0,policy:Default::default(),secretary:false,agy_busy:false,external:Some(r),body:body.unwrap_or_else(||"Reading saved messages...".into()),visible:true,screen:None,output_unavailable:false,cursor_position:None,hide_cursor:true,alternate_screen:false,mouse_mode:false,displayed_scroll:0,max_scroll:4000,size:(24,80)});Ok(a.wins.len()-1)}
fn paths_same(a:&Path,b:&Path)->bool{a==b || std::fs::canonicalize(a).ok().zip(std::fs::canonicalize(b).ok()).is_some_and(|(a,b)|a==b)}
fn folder(path:PathBuf)->Result<Page>{let mut rows=std::fs::read_dir(&path)?.filter_map(|e|e.ok()).filter(|e|e.file_type().is_ok_and(|t|t.is_dir())).map(|e|e.path()).collect::<Vec<_>>();rows.sort();Ok(Page::Folder(path,0,rows))}
fn save_secretary(state:&Path,cwd:&Path,kind:&str)->Result<()>{
    use std::io::Write;
    let data=serde_json::to_vec(&serde_json::json!({"client":kind,"cwd":cwd}))?;
    let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
    let tmp=state.join(format!(".secretary.{}.{stamp}.tmp",std::process::id()));
    let mut out=std::fs::OpenOptions::new().create_new(true).write(true).open(&tmp)?;
    let saved=out.write_all(&data).and_then(|_|out.sync_all());
    drop(out);
    if let Err(err)=saved.and_then(|_|std::fs::rename(&tmp,state.join("secretary.json"))){
        let _=std::fs::remove_file(tmp);
        return Err(err.into())
    }
    Ok(())
}

#[cfg(windows)]
#[test]
fn secretary_config_locked_for_replace_keeps_previous_settings()->Result<()>{
    use std::os::windows::fs::OpenOptionsExt;
    let state=std::env::temp_dir().join(format!("secretary-settings-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state)?;
    let path=state.join("secretary.json");
    save_secretary(&state,&state,"agy")?;
    let before=std::fs::read(&path)?;
    // Permit in-place writes but deny replacement until the reader releases it.
    let reader=std::fs::OpenOptions::new().read(true).share_mode(3).open(&path)?;
    assert!(save_secretary(&state,&state,"codex").is_err());
    assert_eq!(std::fs::read(&path)?,before);
    assert_eq!(std::fs::read_dir(&state)?.count(),1);
    drop(reader);
    save_secretary(&state,&state,"codex")?;
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&std::fs::read(&path)?)?["client"],"codex");
    Ok(())
}
fn remember_folder(choices:&mut Vec<PathBuf>,dir:&Path)->usize{
    if let Some(i)=choices.iter().position(|p|p==dir){return i}
    choices.push(dir.to_owned());choices.len()-1
}
fn secretary_choices(index:&Path,saved:&Path)->Vec<PathBuf>{
    let mut choices=vec![recommended_dir(index)];
    remember_folder(&mut choices,saved);choices
}
fn cycle_folder(choices:&mut Vec<PathBuf>,dir:&mut PathBuf,key:K){
    let i=remember_folder(choices,dir);*dir=choices[step(i,choices.len(),key)].clone();
}
fn recommended_dir(index:&Path)->PathBuf{index.with_file_name("secretary-workspace")}
fn prepare_secretary_dir(dir:&Path,index:&Path)->Result<PathBuf>{
    if dir==recommended_dir(index) && !dir.try_exists()? {
        let parent=valid_dir(dir.parent().context("Missing secretary folder parent")?)?;
        projects::check_secretary_location(index,&parent.join("secretary-workspace"))?;
        std::fs::create_dir(dir).context("Cannot create the recommended secretary folder; choose another folder")?;
    }
    let root=valid_dir(dir)?;
    projects::check_secretary_root(index,&root)?;
    Ok(root)
}
fn valid_dir(p:&Path)->Result<PathBuf>{ensure!(p.is_absolute() && p.is_dir(),"Enter an existing absolute folder path");Ok(projects::friendly_path(&p.canonicalize()?))}
fn sec_browse(dir:PathBuf,original:PathBuf,c:usize)->Result<Page>{let dir=valid_dir(&dir)?;let Page::Folder(_,_,rows)=folder(dir.clone())? else{unreachable!()};Ok(Page::SecBrowse(dir,0,rows,original,c))}
fn drive_picker(original:PathBuf,c:usize)->Page{let roots=(b'A'..=b'Z').map(|v|PathBuf::from(format!("{}:/",v as char))).filter(|p|p.is_dir()).collect();Page::SecBrowse(PathBuf::new(),0,roots,original,c)}
fn load_secretary(state:&Path,index:&Path,clients:&[String])->(PathBuf,usize){let data=std::fs::read(state.join("secretary.json")).ok().and_then(|v|serde_json::from_slice::<serde_json::Value>(&v).ok()).unwrap_or_default();let dir=data["cwd"].as_str().map(Path::new).map(Path::to_path_buf).unwrap_or_else(||recommended_dir(index));(dir,clients.iter().position(|c|Some(c.as_str())==data["client"].as_str()).unwrap_or(0))}
enum Update{Saved(String,String),Catalog(Vec<(String,PathBuf)>,Option<std::collections::HashMap<String,String>>),Pinned(String,usize,crate::host::Snapshot),ConnectionPending,HostOffline,HostRecovered(Host,Vec<Info>),HostUpgraded(Host),UpgradeBlockers(std::collections::BTreeMap<String, UpgradeBlocker>),Roster(Vec<Info>),Available(String),Tasks(Vec<serde_json::Value>),External(PathBuf,Vec<(external::Row,Option<String>)>),List(Vec<Info>),Screen(String,usize,crate::host::Snapshot),ScreenUnavailable(String),Error(String)}
fn apply(a:&mut App,db:&Path,u:Update)->Result<()>{match u{Update::Catalog(entries,roles)=>{
    // Append only: open editors and selections reference project indices.
    for (name,path) in entries {
        if !a.projects.iter().any(|(n,p)|n.eq_ignore_ascii_case(&name)||p==&path){
            a.projects.push((name,path));
        }
    }
    if let Some(roles)=roles {
        for w in &mut a.wins {
            w.role=roles.get(&w.id).cloned().unwrap_or_default();
        }
    }
},Update::Pinned(id,request,s)=>a.layout.snapshot(id,request,s),Update::HostUpgraded(host)=>{
    a.host=host;
    a.upgrade_blockers.clear();
    a.typing=false;
    a.note="Background host updated. You can open new conversations.".into();
},Update::HostOffline=>{
    a.host.disconnect();
    a.typing=false;
    for win in &mut a.wins { if win.external.is_none(){win.output_unavailable=true;} }
    a.note="Background host disconnected. Showing cached output while reconnecting.".into();
},Update::HostRecovered(host,roster)=>{
    a.host=host;
    a.typing=false;
    a.upgrade_blockers.clear();
    let lost=a.window().is_some_and(|i|a.wins[i].external.is_none() && a.wins[i].alive
        && !roster.iter().any(|row|row.id==a.wins[i].id && row.alive));
    apply(a,db,Update::Roster(roster))?;
    a.note=if lost{"Background host reconnected. The previous conversation is no longer running. Check Resume."}
        else{"Background host reconnected. Check the conversation or task before retrying an interrupted action."}.into();
},Update::Saved(id,body)=>{if let Some(w)=a.wins.iter_mut().find(|w|w.id==id&&!w.managed_live()){w.body=body;}},Update::ConnectionPending=>{},Update::UpgradeBlockers(blockers)=>a.upgrade_blockers=blockers,Update::Roster(items)=>{
        if let Some(i)=a.window(){
            let w=&a.wins[i];
            if items.iter().any(|row|row.id==w.id && row.kind!=w.kind && row.kind.starts_with("recovery-")){
                let _=a.release_input();
                a.scroll_to_live();
                a.note.clear();
            }else if w.kind.starts_with("recovery-") && items.iter().any(|row|row.id==w.id && row.alive && !row.kind.starts_with("recovery-")){
                a.scroll_to_live();
                a.note="Client restarted. MAID management restored.".into();
            }
        }
        // Only leave a live input session once. Reading its final output later
        // must not bounce the user back to the tree on every roster poll.
        let exited = a.typing && matches!(a.page,Page::Conversation) && a.window().is_some_and(|i|{
            let w=&a.wins[i];
            w.alive && w.external.is_none() && items.iter().any(|row|row.id==w.id && !row.alive)
        });
        if exited {
            // The old secretary ID is still available before applying the roster.
            let _ = a.release_input();
            a.navigate(a.selected);
            a.folded=false;
            a.page=Page::Home;
            a.note=if a.host.skew {
                "Exited. Select next window. Avoid Close."
            } else {
                "Exited. Choose a recovery action."
            }.into();
        }
        for w in &mut a.wins {
            if w.external.is_none() && !items.iter().any(|row|row.id==w.id) {
                w.alive=false;
                w.visible=false;
            }
        }
        if let Node::Window(i)=a.selected {
            let w=&a.wins[i];
            if w.external.is_none() && !w.visible {
                let parent=if w.secretary{Node::Secretary}else{Node::Project(w.p)};
                a.navigate(parent);
                a.typing=false;
                a.page=Page::Home;
                a.note="Conversation closed.".into();
            }
        }
        apply(a,db,Update::List(items))?;workspace::roster(a);center::refresh(a);
    },Update::Available(version)=>a.available=Some(version),Update::Tasks(v)=>{a.envelopes=v;center::refresh(a)},Update::External(path,items)=>{if let Some(p)=a.projects.iter().position(|(_,root)|root==&path){for w in &mut a.wins{if w.p==p && w.external.is_some(){w.visible=false;}}for(r,body)in items{apply_external(a,db,p,r,body)?;}for w in &mut a.wins{if w.p==p && w.external.is_some() && !w.visible{w.body.clear();}}if let Some(i)=a.window(){if !a.wins[i].visible{a.navigate(Node::Project(p));a.page=Page::Home;a.note="External binding changed. Refresh with A.".into();}}}},Update::Error(e)=>a.note=e,Update::List(items)=>{let previous=if a.selected==Node::Secretary{a.window()}else{None};for row in items{
    a.hub.activity.insert(row.id.clone(),row.activity.clone());
    if let Some(w)=a.wins.iter_mut().find(|w|w.id==row.id){if w.kind!=row.kind{w.screen=None;w.kind=row.kind.clone();w.body.clear();}w.alive=row.alive;w.starts_new=row.starts_new;w.receive_left=row.receive_left;w.policy=row.policy;continue}
    let p=if row.secretary{usize::MAX}else if let Some(p)=a.projects.iter().position(|(_,p)|paths_same(p,Path::new(&row.cwd))){p}else{continue};
    let role=ledger::role(db,&row.id)?;a.wins.push(Win{starts_new:row.starts_new,p,name:row.name.replace(" (resumed) #", " #"),id:row.id.clone(),kind:row.kind,role,alive:row.alive,receive_left:row.receive_left,policy:row.policy,secretary:row.secretary,agy_busy:false,external:None,body:String::new(),visible:true,screen:None,output_unavailable:false,cursor_position:None,hide_cursor:true,alternate_screen:false,mouse_mode:false,displayed_scroll:0,max_scroll:0,size:(24,80)});
    }if previous.is_some() && previous!=a.window() && matches!(a.page,Page::Conversation|Page::ConfirmX(..)){a.navigate(Node::Secretary);a.folded=false;a.page=Page::Home;}if let Some(i)=a.wins.iter().position(|w|Some(&w.id)==a.awaiting.as_ref() && w.alive){let sec=a.wins[i].secretary;a.navigate(if sec{Node::Secretary}else{Node::Window(i)});a.awaiting=None;a.page=Page::Conversation;}}
    Update::ScreenUnavailable(id)=>if let Some(w)=a.wins.iter_mut().find(|w|w.id==id){w.output_unavailable=true;},
    Update::Screen(id,request,s)=>{if let Some(i)=a.window(){let w=&mut a.wins[i];if w.id==id{
        w.output_unavailable=false;
        let same_geometry=w.screen.as_ref().is_some_and(|p|p.screen().size()==(s.rows,s.cols))
            && w.alternate_screen==s.alternate_screen;
        w.max_scroll=s.max_scroll.unwrap_or_else(||if s.scroll<request{s.scroll}
            else if same_geometry{w.max_scroll.max(s.scroll)}else{s.scroll});
        a.scroll=if a.scroll==request{s.scroll}else{a.scroll.min(w.max_scroll)};
        // An older request can still show progress, but must not move the
        // viewport away from the current target after a direction change.
        let displayed=w.displayed_scroll;
        if same_geometry && !(displayed.min(a.scroll)..=displayed.max(a.scroll)).contains(&s.scroll){
            return Ok(())
        }
        let mut p=vt100::Parser::new(s.rows.max(1),s.cols.max(1),0);
        p.process(&s.data);
        // Older hosts report Unknown for this prompt. Only inspect live frames.
        if s.scroll==0 && w.kind=="codex" {
            let rows=p.screen().rows(0,s.cols).filter(|r|!r.trim().is_empty()).collect::<Vec<_>>();
            if crate::occupied::codex_lock(rows[rows.len().saturating_sub(10)..].iter().map(String::as_str)){
                a.hub.occupied.insert(id.clone());
            }else{a.hub.occupied.remove(&id);}
        }
        if w.kind=="agy" && s.scroll==0 {
            w.agy_busy=crate::host::activity_label("agy",p.screen())=="Working";
        }
        w.screen=Some(p);w.cursor_position=s.cursor_position;w.hide_cursor=s.hide_cursor;
        w.alternate_screen=s.alternate_screen;w.mouse_mode=s.mouse_mode;w.displayed_scroll=s.scroll;
    }}}
    }Ok(())}
// Older hosts do not report the scroll limit. Resolve it on the snapshot
// worker, where a probe cannot stall input or the renderer.
type ScrollFrame = (u64,u16,u16,bool);
const HISTORY_CAP:usize=4000;
#[derive(Default)]
struct LegacyScrollBounds(Option<(String,ScrollFrame,usize)>);
impl LegacyScrollBounds{
    fn snapshot(&mut self,id:&str,offset:usize,mut read:impl FnMut(usize)->Result<crate::host::Snapshot>)->Result<crate::host::Snapshot>{
        let mut frame=read(offset)?;
        if frame.max_scroll.is_some(){return Ok(frame)}
        let stamp=|s:&crate::host::Snapshot|(s.generation,s.rows,s.cols,s.alternate_screen);
        let key=stamp(&frame);
        if frame.scroll<offset || offset==HISTORY_CAP{
            self.0=Some((id.to_owned(),key,frame.scroll));
        }else if !self.0.as_ref().is_some_and(|(session,k,_)|session==id && *k==key){
            // Only use a limit for the matching terminal frame. While new
            // output is arriving, the next refresh can reuse the probe.
            if let Ok(top)=read(HISTORY_CAP){
                self.0=Some((id.to_owned(),stamp(&top),top.scroll));
            }
        }
        frame.max_scroll=self.0.as_ref().filter(|(session,k,_)|session==id && *k==key).map(|(_,_,n)|*n);
        Ok(frame)
    }
}
// An SSH client can reflow its display even if the final PTY size is
// unchanged. Reset the diff baseline once after a burst of size events.
#[derive(Default)]
struct Repaint(Option<Instant>);
impl Repaint {
    fn resize(&mut self, now:Instant){self.0=Some(now+Duration::from_millis(200));}
    fn due(&mut self, now:Instant)->bool{
        if self.0.is_some_and(|t|now>=t){self.0=None;true}else{false}
    }
}
fn redraw_key(a:&App,k:&KeyEvent)->bool{
    !a.typing && matches!(a.page,Page::Home|Page::Conversation)
        && a.layout.find.is_none() && k.kind==KeyEventKind::Press
        && k.modifiers==Mod::CONTROL && k.code==K::Char('l')
}

// A console can change size without delivering Event::Resize. Read the
// backend geometry before using the last frame's hitboxes or fitting a PTY.
// Some remote consoles accept the indexed colors used by the sidebar but
// ignore 24-bit SGR. Convert only the outgoing frame, never the shared PTY.
fn indexed_rgb(color: Color) -> Color {
    let Color::Rgb(r,g,b)=color else {return color};
    fn level(v:u8)->u8 {
        match v {0..=47=>0,48..=114=>1,_=>2+(v-115)/40}
    }
    let cube=[level(r),level(g),level(b)];
    let gray=((u16::from(r)+u16::from(g)+u16::from(b))/3).clamp(8,238);
    let step=((gray-8+5)/10) as u8;
    let distance=|target:[u8;3]| [r,g,b].into_iter().zip(target)
        .map(|(v,t)|(i32::from(v)-i32::from(t)).pow(2)).sum::<i32>();
    if distance([8+step*10;3]) < distance(cube.map(|i|[0,95,135,175,215,255][i as usize])) {
        Color::Indexed(232+step)
    } else {
        Color::Indexed(16+36*cube[0]+6*cube[1]+cube[2])
    }
}

fn remote_palette(buffer:&mut ratatui::buffer::Buffer){
    for cell in &mut buffer.content {
        cell.fg=indexed_rgb(cell.fg);
        cell.bg=indexed_rgb(cell.bg);
    }
}

#[test]
fn remote_chat_preserves_rgb_as_indexed_across_reflow(){
    let mut p=vt100::Parser::new(2,80,0);
    p.process("\x1b[1;38;2;255;0;0;48;2;38;38;38m中文\x1b[0;38;5;42mX".as_bytes());
    let mut t=Terminal::new(ratatui::backend::TestBackend::new(4,2)).unwrap();
    for remote in [true,false] {
        t.draw(|f|{
            grid(f,f.area(),p.screen(),true,false);
            if remote {remote_palette(f.buffer_mut());}
        }).unwrap();
        let buf=t.backend().buffer();
        assert_eq!(buf[(0,0)].fg,if remote{Color::Indexed(196)}else{Color::Rgb(255,0,0)});
        assert_eq!(buf[(0,0)].bg,if remote{Color::Indexed(235)}else{Color::Rgb(38,38,38)});
        assert!(buf[(0,0)].modifier.contains(Modifier::BOLD));
        assert_eq!(buf[(0,1)].fg,Color::Indexed(42));
        assert_eq!(buf[(0,1)].bg,Color::Reset);
    }
}

fn refresh_layout<B: ratatui::backend::Backend>(
    term: &mut Terminal<B>,
    app: &mut App,
    drawn: &mut ratatui::layout::Size,
    hit: &mut (Rect, Vec<Option<Node>>),
    dirty: bool,
) -> io::Result<()> {
    if dirty || term.size()? != *drawn {
        term.draw(|frame| {
            *drawn = frame.area().as_size();
            *hit = draw(frame, app);
            workspace::draw_selection(frame, app);
            if app.color && remote_active(app) {remote_palette(frame.buffer_mut());}
        })?;
    }
    Ok(())
}

fn copy_range(anchor:Option<usize>,cursor:usize)->std::ops::RangeInclusive<usize>{
    let start=anchor.unwrap_or(cursor);
    start.min(cursor)..=start.max(cursor)
}

fn traffic_mode(setting:Option<&str>)->Option<bool>{
    match setting {Some("1")=>Some(true),Some("0")=>Some(false),_=>None}
}
fn remote_active(a:&App)->bool{a.layout.remote_override.unwrap_or(a.layout.remote_detected)}
fn sample_delay(remote:bool,focused:bool,recent_input:bool)->u64{
    if !remote{24}else if !focused{500}else if recent_input{40}else{150}
}

// A view lease controls PTY geometry, independently of keyboard ownership.
// Only the foreground transition may displace another reader. When a writer
// releases its lease, the waiting reader can retry without claiming again.
#[derive(Default)]
struct ViewSync {
    owner: Option<String>,
    observed: Option<(String,(u16,u16))>,
    settle_until: Option<Instant>,
    retry_at: Option<Instant>,
    claim: bool,
}
impl ViewSync {
    fn request(&mut self){
        self.claim=true;
        self.retry_at=None;
    }
    fn update(&mut self,a:&mut App,focused:bool,now:Instant)->bool{
        let desired=if !focused || (remote_active(a) && !a.typing){None}
            else if a.layout.find.is_some(){self.observed.clone()}
            else{a.child_geometry()};
        if matches!(a.page,Page::Home) || self.owner.as_ref()!=desired.as_ref().map(|(id,_)|id){
            if let Some(id)=self.owner.take(){let _=a.host.release_view(&id);}
        }
        if self.observed!=desired {
            self.claim=desired.is_some();
            self.observed=desired;
            self.settle_until=Some(now+Duration::from_millis(150));
            self.retry_at=None;
            return a.layout.fit_pending.take().is_some()
        }
        let Some((id,(rows,cols)))=&self.observed else{return false};
        if self.settle_until.is_some_and(|t|now<t) || self.retry_at.is_some_and(|t|now<t){return false}
        let claim=std::mem::take(&mut self.claim);
        if !a.should_fit_child(){return a.layout.fit_pending.take().is_some()}
        let ok=if a.host.view_resize {
            let ok=a.host.fit_view_for_focus(id,*rows,*cols,claim).unwrap_or(false);
            if ok {
                if matches!(a.page,Page::Home){
                    let _=a.host.release_view(id);
                }else{self.owner=Some(id.clone())}
            }
            ok
        }else{a.host.resize(id,*rows,*cols).is_ok()};
        self.retry_at=Some(now+Duration::from_millis(if ok{120}else{500}));
        let pending=(!ok && !a.typing).then(||id.clone());
        if a.layout.fit_pending==pending{return false}
        a.layout.fit_pending=pending;
        true
    }
}

fn remote_terminal()->bool{
    if ["SSH_CONNECTION","SSH_CLIENT","SSH_TTY"].iter().any(|key|std::env::var_os(key).is_some_and(|v|!v.is_empty())){return true}
    #[cfg(windows)]
    {
        use winapi::um::winuser::{GetSystemMetrics,SM_REMOTESESSION};
        if unsafe{GetSystemMetrics(SM_REMOTESESSION)}!=0{return true}
        return remote_parent(std::process::id(),&process_parents())
    }
    #[cfg(not(windows))]
    false
}

#[cfg(any(windows,test))]
type Parents=std::collections::HashMap<u32,(u32,String)>;

#[cfg(any(windows,test))]
fn remote_parent(mut pid:u32,parents:&Parents)->bool{
    // Only this terminal's ancestors count. UU also runs idle background helpers.
    for _ in 0..16 {
        let Some((parent,name))=parents.get(&pid) else{break};
        match name.to_ascii_lowercase().as_str(){
            "uuyc-mux.exe"|"sshd.exe"|"sshd-session.exe"=>return true,
            "explorer.exe"=>break,
            _=>pid=*parent,
        }
    }
    false
}

#[cfg(windows)]
fn process_parents()->Parents{
    use winapi::um::{tlhelp32::*,handleapi::{CloseHandle,INVALID_HANDLE_VALUE}};
    let mut parents=Parents::new();
    // One read-only snapshot per frontend launch. No command lines or polling.
    unsafe {
        let snapshot=CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS,0);
        if snapshot==INVALID_HANDLE_VALUE{return parents}
        let mut entry:PROCESSENTRY32W=std::mem::zeroed();
        entry.dwSize=std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut ok=Process32FirstW(snapshot,&mut entry);
        while ok!=0 {
            let name=entry.szExeFile.split(|&c|c==0).next().unwrap_or_default();
            parents.insert(entry.th32ProcessID,(entry.th32ParentProcessID,String::from_utf16_lossy(name)));
            ok=Process32NextW(snapshot,&mut entry);
        }
        CloseHandle(snapshot);
    }
    parents
}

#[test]
fn remote_refresh_is_per_terminal_and_overridable(){
    let parents=Parents::from([(1,(2,"cmd.exe".into())),(2,(3,"powershell.exe".into())),
        (3,(0,"UUYC-MUX.EXE".into())),(4,(5,"cmd.exe".into())),(5,(0,"explorer.exe".into()))]);
    assert!(remote_parent(1,&parents));
    assert!(!remote_parent(4,&parents));
    assert!(!remote_parent(999,&parents));
    assert_eq!(traffic_mode(Some("0")),Some(false));
    assert_eq!(traffic_mode(Some("1")),Some(true));
}

fn copy_view_key(a:&App,k:&KeyEvent)->bool {
    !a.typing && matches!(a.page,Page::Conversation) && a.layout.find.is_none()
        && a.recovery().is_none() && !a.viewport.is_empty()
        && k.kind==KeyEventKind::Press && k.modifiers.is_empty() && matches!(k.code,K::Char('y'|'Y'))
}

// Capture only the visible chat cells, excluding the sidebar, borders and actions.
fn copy_rows(buf:&ratatui::buffer::Buffer,area:Rect)->Vec<String>{
    let area=area.intersection(buf.area);
    (area.y..area.bottom()).map(|y|{
        let mut row=String::new();
        let mut x=area.x;
        while x<area.right(){
            let symbol=buf[(x,y)].symbol();
            row.push_str(symbol);
            x=x.saturating_add(Span::raw(symbol).width().max(1) as u16);
        }
        row.trim_end().to_owned()
    }).collect()
}

pub fn run(projects:Vec<(String,PathBuf)>,db:&Path,index:&Path,state:&Path,demo:bool)->Result<()>{
    ensure!(io::stdin().is_terminal() && io::stdout().is_terminal(),"Interactive terminal required. Try --help.");
    enable_raw_mode()?;let _guard=Guard;execute!(io::stdout(),EnterAlternateScreen,event::EnableBracketedPaste,event::EnableFocusChange,EnableMouseCapture)?;
    // Batch the cell diff before flushing to the console, including on a
    // border recolor. Avoid sending a succession of partial drawing writes.
    let output=io::BufWriter::with_capacity(256*1024,io::stdout());
    let mut term=Terminal::new(CrosstermBackend::new(output))?;term.clear()?;
    let mut host=Host::connect(state)?;
    let reader=Host::connect(state)?;
    if host.skew && !reader.skew { host=Host::connect(state)?; }
    let clients=crate::session::CLIENTS.iter().filter(|k|crate::session::available(k)).map(|k|k.to_string()).collect::<Vec<_>>();
    ensure!(!clients.is_empty(),"No supported native client found");
    let interval=Arc::new(std::sync::atomic::AtomicU64::new(24));
    let sample=interval.clone();
    let want=Arc::new(Mutex::new((0u64,None::<(String,usize)>)));let demand=want.clone();
    let (tx,rx)=mpsc::sync_channel(4);
    if !demo && std::env::var_os("MAID_NO_UPDATE_CHECK").is_none() {
        let updates = tx.clone();
        std::thread::spawn(move || {
            if let Some(version) = crate::update::available() {
                let _ = updates.send(Update::Available(version));
            }
        });
    }
    let watch=Arc::new(Mutex::new(None::<String>));
    let reader_watch=watch.clone();let xroots=Arc::new(Mutex::new(projects.iter().map(|(_,p)|p.clone()).collect::<Vec<_>>()));let xread=xroots.clone();let xtx=tx.clone();let xstate=state.to_owned();
    let external_reader=std::thread::spawn(move||{
        let mut previous=None;
        loop{
        let registry=rusqlite::Connection::open_with_flags(xstate.join("window-tasks.sqlite3"),rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).ok();
        let current=reader_watch.lock().unwrap().clone();
        if previous!=current{
            if let (Some(db),Some(id))=(&registry,current.as_ref().filter(|id|id.starts_with("native-"))){
                if let Ok((info,Some(key)))=crate::host::registry::read(db,id){
                    let body=crate::history::messages(&key,Path::new(&info.cwd)).unwrap_or_else(|err|format!("Preview unavailable: {err}"));
                    if xtx.send(Update::Saved(id.clone(),body)).is_err(){return}
                }
            }
            previous=current;
        }
        let roots=xread.lock().unwrap().clone();
        for p in roots{
        let selected=reader_watch.lock().unwrap().clone();
        let saved=match external::saved(&xstate,&p) {
            Ok(rows)=>rows,
            Err(_)=>{
                if xtx.send(Update::Error("Cannot refresh linked windows. Check project folder and local bindings.".into())).is_err(){return}
                continue
            }
        };
        let rows=saved.into_iter().filter_map(|r|{
            let id=format!("external:{}",serde_json::to_string(&(&r.project,&r.source,&r.id,&r.instance)).unwrap_or_default());
            if registry.as_ref().is_some_and(|db|crate::host::registry::imported(db,&id).unwrap_or(false)){return None}
            let body=(Some(&id)==selected.as_ref()).then(||match external::preview(&xstate,&r){
                Ok(v) if !v.trim().is_empty()=>v, Ok(_)=>"This window has no readable output yet.".into(),
                Err(e)=>format!("Cannot read saved messages: {e}")});Some((r,body))
        }).collect();
        if xtx.send(Update::External(p,rows)).is_err(){return}
    }std::thread::park_timeout(Duration::from_millis(1200));}});
    let pinned=Arc::new(Mutex::new(None::<(String,usize)>));
    let peer=pinned.clone();
    let host_state=state.to_owned();
    let mut writer_live=host.connection_monitor();
    let catalog_index=index.to_owned();
    let catalog_db=db.to_owned();
    let snapshots=std::thread::spawn(move||{let mut last=Instant::now()-Duration::from_secs(5);let mut prev=None;
        let mut prior_catalog=None;
        let mut unavailable=None;
        let mut reader=reader;
        let mut bounds=LegacyScrollBounds::default();
        let mut recovery_notified=false;
        let mut reconnecting=false;
        let mut peer_stamp=None;
        let mut peer_since=Instant::now();
        loop{
        if !reader.connected() || !writer_live.load(std::sync::atomic::Ordering::Acquire){
            if !reconnecting {
                if tx.send(Update::HostOffline).is_err(){break}
                reconnecting=true;
            }
            // Reopen the connections on this worker. Never reacquire input or
            // repeat any operation that may already have reached the old host.
            let pair=reader.recover_connections(&host_state).and_then(|(reader,writer)|{
                let roster=reader.list()?;
                Ok((reader,writer,roster))
            });
            if let Ok((next_reader,writer,roster))=pair {
                writer_live=writer.connection_monitor();
                if tx.send(Update::HostRecovered(writer,roster)).is_err(){break}
                reader=next_reader;
                bounds=LegacyScrollBounds::default();prev=None;unavailable=None;
                last=Instant::now()-Duration::from_secs(5);reconnecting=false;recovery_notified=false;
                continue;
            }
            // The receiver can still browse and quit while the host is busy.
            // Use the same channel for liveness so a closed frontend also
            // terminates a recovery worker that cannot reconnect.
            if tx.send(Update::ConnectionPending).is_err(){break}
            std::thread::park_timeout(Duration::from_secs(1));
            continue;
        }
        if last.elapsed()>Duration::from_millis(350){
            if let Ok(entries)=projects::load(&catalog_index){
                let current=(entries,ledger::role_labels(&catalog_db).ok());
                if prior_catalog.as_ref()!=Some(&current){
                    if tx.send(Update::Catalog(current.0.clone(),current.1.clone())).is_err(){break}
                    prior_catalog=Some(current);
                }
            }
            let roster=reader.list();
            if !reader.connected(){continue}
            let tasks=reader.tasks();
            if !reader.connected(){continue}
            if !reader.skew && !recovery_notified && matches!(reader.upgrade_recovery(), Ok(true)) {
                recovery_notified=true;
                if tx.send(Update::Error("A saved conversation could not reopen after an update. Check Resume before retrying.".into())).is_err(){break}
            }
            let has_unfinished_tasks=tasks.as_ref().map_or(true,|items|items.iter().any(|item|
                matches!(item["status"].as_str(),Some("queued"|"sent"))));
            let upgrade=reader.skew && match &roster {
                Ok(rows)=>!has_unfinished_tasks && rows.iter().all(|row|!row.alive),
                Err(error)=>Host::connection_closed(error),
            };
            if upgrade {
                match Host::upgrade_connections(&host_state, Host::connect) {
                    Ok(Some((next_reader, writer)))=>{
                        writer_live=writer.connection_monitor();
                        if tx.send(Update::HostUpgraded(writer)).is_err(){break}
                        reader=next_reader;
                        bounds=LegacyScrollBounds::default();
                        prev=None;
                        continue;
                    }
                    Ok(None)=>{},
                    Err(error)=>{
                        if tx.send(Update::Error(format!("Background host switch will retry: {error}"))).is_err(){break}
                        last=Instant::now();
                        continue;
                    }
                }
            }
            if reader.skew {
                if let Ok(blockers)=reader.upgrade_blockers() {
                    if tx.send(Update::UpgradeBlockers(blockers)).is_err(){break}
                }
            }
            if let Ok(v)=tasks{if tx.send(Update::Tasks(v)).is_err(){break}}
            match roster {
                Ok(rows)=>if tx.send(Update::Roster(rows)).is_err(){break},
                Err(error)=>if tx.send(Update::Error(error.to_string())).is_err(){break},
            }
            last=Instant::now();
        }
        if peer_since.elapsed()>=Duration::from_millis(150){
            let request=peer.lock().unwrap().clone();
            if let Some((id,offset))=request {
                if let Ok(s)=reader.snapshot(&id,offset){
                    let stamp=(id.clone(),offset,s.generation,s.rows,s.cols,s.scroll);
                    if peer_stamp.as_ref()!=Some(&stamp){
                        peer_stamp=Some(stamp);
                        if tx.send(Update::Pinned(id,offset,s)).is_err(){break}
                    }
                }
            }else{peer_stamp=None}
            peer_since=Instant::now();
        }
        let (revision,selected)=demand.lock().unwrap().clone();
        if let Some((id,scroll))=selected{
            match bounds.snapshot(&id,scroll,|offset|reader.snapshot(&id,offset)){
                Ok(s)=>{
                    unavailable=None;
                    let stamp=(revision,s.generation,s.rows,s.cols,s.scroll,s.max_scroll);
                    if prev.as_ref()!=Some(&stamp){
                        prev=Some(stamp);
                        if tx.send(Update::Screen(id,scroll,s)).is_err(){break}
                    }
                }
                Err(e) if e.to_string()==crate::host::TERMINAL_UNAVAILABLE=>{
                    prev=None;
                    if unavailable.as_ref()!=Some(&id){
                        unavailable=Some(id.clone());
                        if tx.send(Update::ScreenUnavailable(id)).is_err(){break}
                    }
                }
                Err(_)=>{}
            }
        }else{prev=None}
        std::thread::park_timeout(Duration::from_millis(sample.load(std::sync::atomic::Ordering::Relaxed).max(if prev.is_some(){0}else{75})));}});
    let mut view=ViewSync::default();
    let mut a=App{close_source:false,layout:Default::default(),hub:Default::default(),upgrade_blockers:Default::default(),available:None,sidebar_width:None,carets:[usize::MAX;5],picker_area:Rect::default(),viewport:Rect::default(),project_area:Rect::default(),compact:false,launch_size:(24,80),folder_choices:vec![],envelopes:vec![],delivery_mode:0,buttons:vec![],folded:false,demo,cancel_focus:false,save_focus:false,address_back:None,projects,original:Default::default(), index:index.to_owned(),state:state.to_owned(),clients,awaiting:None,host,wins:vec![],selected:Node::Secretary,page:Page::Home,typing:false,scroll:0,pan:ViewportPan::default(),note:String::new(),color:std::env::var_os("NO_COLOR").is_none()};

    if a.hub.load(&a.state).is_err(){a.note="Read markers unavailable. Tasks are unchanged.".into()}
    a.sidebar_width=a.layout.load(&a.state).unwrap_or(None);
    let mut focused=true;
    let mut dragging_divider=false;
    a.layout.remote_detected=remote_terminal();
    a.layout.remote_override=traffic_mode(std::env::var("MAID_LOW_TRAFFIC").ok().as_deref());
    let mut interaction=Instant::now();
    let mut quotes=QuoteKeys::default();
    let mut read_event=||event::read().map(|e|if cfg!(windows){quotes.normalize(e)}else{e});
    let mut pending=None; let mut dirty=true; let mut hit=(Rect::default(),Vec::new());
    let mut drawn=ratatui::layout::Size::default();
    let mut repaint=Repaint::default();
    let mut presented_client=None;
    let mut lease_check=Instant::now();
    loop{
        if a.typing && lease_check.elapsed()>=Duration::from_millis(500){
            dirty|=a.check_input();
            lease_check=Instant::now();
        }
        *xroots.lock().unwrap()=a.projects.iter().map(|(_,p)|p.clone()).collect();
        while let Ok(u)=rx.try_recv(){
            if matches!(u,Update::ConnectionPending){continue}
            if !dirty{dirty=a.poll_needs_draw(&u);}
            if let Err(e)=apply(&mut a,db,u){a.note=e.to_string();dirty=true;}
        }
        if let Page::Reopen(picker) = &mut a.page {
            let (updated, launched) = picker.poll();
            dirty |= updated;
            match launched {
                Some(Ok(info)) => {
                    let hint=picker.launch_role.take();
                    let id=info.id.clone();
                    a.awaiting=Some(id.clone());
                    a.page=Page::Home;
                    apply(&mut a,db,Update::List(vec![info]))?;
                    attach_role(&mut a,db,&id,hint);
                }
                Some(Err(error)) => picker.error = Some(error.to_string()),
                None => {},
            }
        }
        if focused{dirty|=workspace::tick(&mut a);}
        dirty|=changes::poll(&mut a);
        if let Some(find)=&mut a.layout.find{dirty|=find.poll();}
        if term.size()?!=drawn {
            if drawn.width!=0 {repaint.resize(Instant::now());}
            if focused{view.request();}dirty=true;
        }
        let force=repaint.due(Instant::now());
        dirty|=force;
        if dirty {
            crossterm::queue!(term.backend_mut(),BeginSynchronizedUpdate)?;
            let result=(if force {term.clear()} else {Ok(())})
                .and_then(|_|refresh_layout(&mut term,&mut a,&mut drawn,&mut hit,true));
            execute!(term.backend_mut(),EndSynchronizedUpdate)?;
            result?;
        }
        *pinned.lock().unwrap()=a.layout.pinned.clone().filter(|_|!a.layout.area.is_empty()).map(|id|(id,a.layout.offset));
        dirty=false;
        let selection=a.window().filter(|&i|a.wins[i].external.is_some()||a.recovery()==Some(i)).map(|i|a.wins[i].id.clone());
        {let mut watched=watch.lock().unwrap();if *watched!=selection{*watched=selection;external_reader.thread().unpark();}}
        {let next=a.snapshot_request();
            let mut demand=want.lock().unwrap();
            // Restart keeps the window ID but replaces the PTY. Its first frame
            // can already have arrived before the roster clears the old grid.
            let client=a.window().map(|i|(a.wins[i].kind.clone(),a.wins[i].alive));
            if demand.1!=next || presented_client!=client{
                presented_client=client;
                // Publish A again after A -> B -> A, even when the PTY
                // has not produced any output between wheel moves.
                demand.0+=1;demand.1=next;
                drop(demand);snapshots.thread().unpark();
            }
        }
        // Follow the focused viewport, not the input toggle. While looking at
        // history, keep rendering the cached grid and do not resize the PTY.
        let remote=remote_active(&a);
        let delay=sample_delay(remote,focused,interaction.elapsed()<Duration::from_millis(650));
        if interval.swap(delay,std::sync::atomic::Ordering::Relaxed)>delay{snapshots.thread().unpark();}
        dirty|=view.update(&mut a,focused,Instant::now());
        let input=if let Some(e)=pending.take(){e}else{if !event::poll(Duration::from_millis(12))?{continue}read_event()?};
        let input=if cfg!(windows) && (a.typing || (!a.save_focus && text_field(&mut a.page).is_some())){
            collect_paste(input,&mut pending,|wait|Ok(if event::poll(wait)?{Some(read_event()?)}else{None}))?
        }else{input};
        match &input {
            Event::FocusLost=>{workspace::stop_drag(&mut a);dirty=true;focused=false;view.claim=false;continue}
            Event::Resize(..)=>{repaint.resize(Instant::now());dirty=true;continue}
            Event::FocusGained=>{focused=true;view.request();dirty=true;repaint.0=Some(Instant::now());continue}
            Event::Key(k) if copy_view_key(&a,k)=>{
                workspace::stop_drag(&mut a);
                workspace::select_text(&mut a,&input);
                let frame=term.draw(|f|{draw(f,&mut a);})?;
                let rows=copy_rows(frame.buffer,a.viewport);
                if rows.is_empty(){dirty=true;continue}
                execute!(term.backend_mut(),DisableMouseCapture)?;
                let mut cursor=0usize;
                let mut anchor=None;
                let mut status=String::new();
                loop {
                    let range=copy_range(anchor,cursor);
                    term.draw(|f|{
                        let mut area=f.area();
                        area.height=area.height.saturating_sub(1);
                        let lines=rows.iter().enumerate().map(|(i,s)|{
                            let line=Line::raw(s.as_str());
                            if range.contains(&i){line.style(Style::default().add_modifier(Modifier::REVERSED))}else{line}
                        }).collect::<Vec<_>>();
                        f.render_widget(Paragraph::new(lines),area);
                        let help=if status.is_empty(){"↑↓ Move  Space Mark  C Copy  A All  Esc Back"}else{&status};
                        f.render_widget(Paragraph::new(help).style(themed(a.color,Color::Yellow)),Rect::new(0,area.bottom(),area.width,1));
                    })?;
                    match read_event()? {
                        Event::Key(k) if k.kind!=KeyEventKind::Release=>{
                            status.clear();
                            match k.code {
                                K::Esc|K::Char('y'|'Y'|'q')=>break,
                                K::Up=>cursor=cursor.saturating_sub(1),
                                K::Down=>cursor=(cursor+1).min(rows.len()-1),
                                K::Char(' ') if k.kind==KeyEventKind::Press=>anchor=if anchor.is_some(){None}else{Some(cursor)},
                                K::Char('a'|'A')=>{anchor=Some(0);cursor=rows.len()-1;}
                                K::Char('c'|'C') if k.kind==KeyEventKind::Press=>{
                                    let text=rows[range].join("\r\n");
                                    status=if text.trim().is_empty(){"No text selected".into()}else{
                                        match workspace::copy(&text){
                                            Ok(())=>"Copied to Windows | Esc Back".into(),
                                            Err(e)=>e.to_string()
                                        }
                                    };
                                }
                                _=>{}
                            }
                        }
                        Event::FocusLost=>{focused=false;view.claim=false;}
                        Event::FocusGained=>{focused=true;view.claim=true;}
                        Event::Resize(..)=>break,
                        _=>{}
                    }
                }
                execute!(term.backend_mut(),EnableMouseCapture)?;
                dirty=true;
                continue
            }
            Event::Key(k) if redraw_key(&a,k)=>{view.request();focused=true;repaint.0=Some(Instant::now());continue}
            Event::Mouse(event::MouseEvent{kind:MouseEventKind::ScrollUp|MouseEventKind::ScrollDown,..})=>{
                interaction=Instant::now();
            }
            Event::Key(_) | Event::Paste(_) | Event::Mouse(event::MouseEvent{kind:MouseEventKind::Down(_),..})=>{
                interaction=Instant::now();
                if !focused {focused=true;dirty=true;}
                view.claim=true;
            }
            _=>{}
        }
        if matches!(&input,Event::Mouse(m) if m.kind==MouseEventKind::Moved){continue}
        dirty=true;
        if matches!(&input,Event::Mouse(m) if m.kind==MouseEventKind::Down(event::MouseButton::Left)) {
            refresh_layout(&mut term,&mut a,&mut drawn,&mut hit,false)?;
        }
        if matches!(&input,Event::Key(k) if k.kind==KeyEventKind::Press && k.modifiers.is_empty() && matches!(k.code,K::Char('r'|'R')))
            && matches!(a.page,Page::Conversation|Page::Home) && !a.typing && a.window().is_some_and(|i|a.wins[i].external.is_some()){
            a.scroll_to_live();a.note.clear();external_reader.thread().unpark();continue
        }
        if !dragging_divider && workspace::select_text(&mut a, &input) {continue}
        match input{
            Event::Paste(value) if a.layout.find.is_some()=>a.layout.find.as_mut().unwrap().paste(&value),
            Event::Mouse(m) if a.layout.find.is_some() && !matches!(m.kind,MouseEventKind::ScrollUp|MouseEventKind::ScrollDown)=>{},
            Event::Paste(value)=>if matches!(a.page,Page::Conversation) && a.typing{
                if let Err(e)=paste_into_client(&mut a,&value){a.note=e.to_string()}
            }else{paste_draft(&mut a,&value)},
            Event::Key(k)=>{let step=term.size()?.height.saturating_sub(6).max(1) as usize;match key(&mut a,k,db,step){Ok(false)=>break,Err(e)=>a.note=format!("Action failed: {e}"),_=>{}}},
            Event::Mouse(m) if m.kind==MouseEventKind::Down(event::MouseButton::Left) && a.layout.area.contains((m.column,m.row).into())=>{
                if a.typing{a.note="Release input before switching panes.".into()}
                else if let Err(e)=workspace::handle(&mut a,KeyEvent::new(K::Tab,Mod::NONE),1){a.note=e.to_string()}
            }
            Event::Mouse(m) if dragging_divider && matches!(m.kind,MouseEventKind::Drag(event::MouseButton::Left)|MouseEventKind::Up(event::MouseButton::Left))=>{
                let width=term.size()?.width;
                if width>=72 { a.sidebar_width=Some(m.column.max(16).min(width-32)); }
                dragging_divider=matches!(m.kind,MouseEventKind::Drag(_)) && width>=72;
            }
            Event::Mouse(m) if m.kind==MouseEventKind::Down(event::MouseButton::Left)
                && !a.compact && hit.0.width>0 && m.row<term.size()?.height.saturating_sub(1)
                && (m.column==hit.0.right() || m.column==hit.0.right()+1)=>{
                dragging_divider=true;
            }
            Event::Mouse(m)=>match m.kind{
                MouseEventKind::ScrollUp|MouseEventKind::ScrollDown=>{
                    // A wheel event can arrive before the resize notification.
                    // Use the visible layout rather than the old sidebar hitbox.
                    refresh_layout(&mut term,&mut a,&mut drawn,&mut hit,false)?;
                    if let Err(error)=wheel(&mut a,hit.0,m){a.note=error.to_string();}
                    for _ in 1..32 {
                        if !event::poll(Duration::ZERO)?{break}
                        match read_event()? {
                            Event::Mouse(n) if matches!(n.kind,MouseEventKind::ScrollUp|MouseEventKind::ScrollDown)=>{
                                if let Err(error)=wheel(&mut a,hit.0,n){a.note=error.to_string();}
                            },
                            next=>{pending=Some(next);break}
                        }
                    }
                },
                MouseEventKind::Down(event::MouseButton::Left) if a.buttons.iter().any(|(r,_)|r.contains((m.column,m.row).into()))=>{
                    let action=a.buttons.iter().find(|(r,_)|r.contains((m.column,m.row).into())).unwrap().1;
                    if let Err(e)=click(&mut a,db,action){a.note=e.to_string();}
                }
                MouseEventKind::Down(event::MouseButton::Left) if matches!(a.page,Page::Send(..)) && hit.0.contains((m.column,m.row).into())=>{
                    if let Some(Some(n))=hit.1.get((m.row-hit.0.y) as usize){let i=match *n{Node::Window(i)=>Some(i),Node::Secretary=>a.wins.iter().rposition(|v|v.secretary && v.alive),_=>None};
                    if let Some(i)=i{let v=&a.wins[i];if let Page::Send(src,dst,_,j)=&mut a.page{if v.id!=*src && v.managed_live(){*dst=v.id.clone();*j=1;a.note.clear()}else{a.note="Select another live, writable native conversation".into()}}}}
                }
                MouseEventKind::Down(event::MouseButton::Left)=>{
                    if let Err(e)=sidebar_click(&mut a,&hit,m.column,m.row){a.note=e.to_string();}
                },_=>{}
            },_=>{}
        }
    }
    workspace::save(&a)
}
#[cfg(test)]
mod tests{
    use super::*;use ratatui::backend::TestBackend;
    #[test]
    fn pi_restart_defaults_to_cancel_and_checks_selection(){
        let mut a=test_app();
        let modal=||Page::ConfirmX("Restart Pi? Close other writers.".into(),false,
            ConfirmTarget::RestartPi{id:"test".into(),saved:"saved".into(),focused:true});
        a.page=modal();
        let db=Path::new("unused");
        key(&mut a,KeyEvent::new(K::Enter,Mod::NONE),db,1).unwrap();
        assert!(matches!(a.page,Page::Conversation));
        a.page=modal();
        a.wins[0].id="replacement".into();
        assert!(click(&mut a,db,Click::Confirm).unwrap_err().to_string().contains("changed"));
    }
    #[test]
    fn recovery_shell_actions_keep_role_and_drop_typing(){
        let mut a=test_app();
        a.selected=Node::Window(0);
        a.page=Page::Conversation;
        a.typing=true;
        a.wins[0].role="Reviewer".into();
        let row=crate::host::Info{id:"test".into(),name:"codex".into(),kind:"recovery-resume-codex".into(),cwd:"alpha".into(),secretary:false,alive:true,policy:Default::default(),receive_left:0,starts_new:false,activity:"Shell".into()};
        apply(&mut a,Path::new("unused"),Update::Roster(vec![row])).unwrap();
        assert!(!a.typing);
        assert_eq!(a.wins[0].role,"Reviewer");
        let mut term=Terminal::new(TestBackend::new(80,24)).unwrap();
        term.draw(|f|{draw(f,&mut a);}).unwrap();
        assert!(a.buttons.iter().any(|(_,action)|*action==Click::Restart));
        assert!(!a.buttons.iter().any(|(_,action)|*action==Click::Ready));
        assert_eq!(a.snapshot_request(),None);
        let text=term.backend().buffer().content.iter().map(|c|c.symbol()).collect::<String>();
        assert!(text.contains("CLIENT EXITED") && !text.contains("READ ONLY"));
        for (x,expected) in [(3,Click::Restart),(15,Click::Cancel)]{
            let action=a.buttons.iter().find(|(r,_)|r.contains((x,23).into())).unwrap().1;
            assert_eq!(action,expected);
        }
        click(&mut a,Path::new("unused"),Click::Cancel).unwrap();
        assert!(matches!(a.page,Page::Home));
    }
    #[test]
    fn click_document_then_escape_restores_chat(){
        let mut a=test_app();
        let root=std::env::temp_dir().join(format!("maid-click-{}",std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let file=root.join("说明 书.md");
        std::fs::write(&file,"# Example").unwrap();
        a.projects[0].1=root.clone();
        a.page=Page::Conversation;
        let mut parser=vt100::Parser::new(8,40,0);
        parser.process("see (说明 书.md)".as_bytes());
        a.wins[0].screen=Some(parser);
        let mut t=Terminal::new(TestBackend::new(64,24)).unwrap();
        let mut render=|a:&mut App|{t.draw(|f|{draw(f,a);workspace::draw_selection(f,a);}).unwrap();};
        render(&mut a);
        let x=a.viewport.x+6;
        let y=a.viewport.y;
        let event=|kind|Event::Mouse(event::MouseEvent{kind,column:x,row:y,modifiers:Mod::NONE});
        workspace::select_text(&mut a,&event(MouseEventKind::Down(event::MouseButton::Left)));
        render(&mut a);
        workspace::select_text(&mut a,&event(MouseEventKind::Up(event::MouseButton::Left)));
        std::fs::remove_file(file).unwrap();
        std::fs::remove_dir(root).unwrap();
        assert!(matches!(a.page,Page::Reader(_)));
        a.host.view_resize=true;
        a.host.skew=false;
        a.layout.remote_override=Some(false);
        for (width,height) in [(270,72),(160,32),(120,24),(80,24),(64,24),(48,14)]{
            let mut term=Terminal::new(TestBackend::new(width,height)).unwrap();
            let mut hit=Default::default();
            term.draw(|f|{hit=draw(f,&mut a);}).unwrap();
            assert_eq!(!hit.0.is_empty(),width>=72);
            if width>=72 {
                assert!(hit.1.contains(&Some(Node::Window(0))));
                let Page::Reader(v)=&a.page else{panic!()};
                assert!(v.chat.x>=hit.0.right());
            }
            let content=term.backend().buffer().content.iter().map(|c|c.symbol()).collect::<String>();
            assert!(content.contains("Example"));
            assert_eq!(content.contains("see ("),height>=22);
            if let Page::Reader(v)=&a.page {
                let r=v.chat;
                assert_eq!(a.child_geometry(),None);
                a.wins[0].alternate_screen=true;
                let expected=(r.width>=34 && r.height>=10).then(||("test".to_owned(),(r.height-2,r.width-2)));
                assert_eq!(a.child_geometry(),expected);
                a.layout.remote_override=Some(true);
                assert_eq!(a.child_geometry(),None);
                a.layout.remote_override=Some(false);
                a.wins[0].alternate_screen=false;
                if !r.is_empty(){
                    let b=term.backend().buffer();
                    assert_eq!(b[(r.right()-2,r.bottom()-2)].bg,Color::Reset);
                    assert_eq!(b[(r.x+1,r.y+1)].bg,Color::Reset);
                }
            }
            assert!(a.viewport.is_empty());
            if height<22{
                key(&mut a,KeyEvent::new(K::Tab,Mod::NONE),Path::new("unused"),10).unwrap();
                term.draw(|f|{draw(f,&mut a);}).unwrap();
                assert!(term.backend().buffer().content.iter().map(|c|c.symbol()).collect::<String>().contains("see ("));
            }
        }
        a.wins[0].kind="recovery-resume-codex".into();
        render(&mut a);
        let Page::Reader(v)=&a.page else{panic!()};
        let action=a.buttons.iter().find(|(r,_)|*r==v.chat).unwrap().1;
        let hit=(v.chat.x+2,v.chat.y+1);
        assert_eq!(a.buttons.iter().find(|(r,_)|r.contains(hit.into())).unwrap().1,Click::Restart);
        assert_eq!(action,Click::Cancel);
        let text=t.backend().buffer().content.iter().map(|c|c.symbol()).collect::<String>();
        assert!(text.contains("CLIENT EXITED") && !text.contains("Read only") && !text.contains("see ("));
        click(&mut a,Path::new("unused"),action).unwrap();
        assert!(matches!(a.page,Page::Conversation) && !a.typing);
        assert_eq!(a.recovery(),Some(0));
    }
    #[test]
    fn markdown_project_reader_reflows_and_returns_to_tree(){
        let mut a=test_app();
        a.selected=Node::Project(0);
        let root=std::env::temp_dir().join(format!("maid-reader-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("README.md"),"# Test\n$E=mc^2$\n".repeat(40)).unwrap();
        a.projects[0].1=root.clone();
        let db=Path::new("unused");
        let press=|a:&mut App,k|key(a,KeyEvent::new(k,Mod::NONE),db,12).unwrap();
        press(&mut a,K::Char('m'));
        let frame=|a:&mut App,width|{
            let mut t=Terminal::new(TestBackend::new(width,24)).unwrap();
            t.draw(|f|{draw(f,a);}).unwrap();
            t.backend().buffer().content.iter().map(|c|c.symbol()).collect::<String>()
        };
        frame(&mut a,48);
        let action=a.buttons.iter().find_map(|(_,c)|matches!(c,Click::Document(_)).then_some(*c)).unwrap();
        click(&mut a,db,action).unwrap();
        std::fs::remove_file(root.join("README.md")).unwrap();
        std::fs::remove_dir(root).unwrap();
        assert!(frame(&mut a,48).contains("Preview / README.md"));
        press(&mut a,K::PageDown);
        press(&mut a,K::Char('v'));
        assert!(frame(&mut a,120).contains("Source / README.md"));
        press(&mut a,K::Esc);
        press(&mut a,K::Esc);
        assert!(matches!(a.page,Page::Home));
    }
    #[test]
    fn recovery_blocks_old_actions_and_keeps_navigation(){
        for width in [48,120]{
            let mut a=test_app();
            a.page=Page::Conversation;
            a.wins[0].alive=false;
            let mut t=Terminal::new(TestBackend::new(width,24)).unwrap();
            t.draw(|f|{draw(f,&mut a);}).unwrap();
            assert!(a.viewport.is_empty());
            assert!(a.buttons.iter().any(|(_,c)|*c==Click::Restart));
            assert!(!a.buttons.iter().any(|(_,c)|matches!(c,Click::Shell|Click::Role|Click::Open|Click::SendTask)));
            let db=Path::new("unused");
            for c in [Click::Role,Click::Transfer,Click::SendTask,Click::Open]{click(&mut a,db,c).unwrap();}
            for (code,m) in [(K::Enter,Mod::NONE),(K::Char('k'),Mod::CONTROL),(K::Char('e'),Mod::ALT)]{
                key(&mut a,KeyEvent::new(code,m),db,1).unwrap();
                assert!(!a.typing && matches!(a.page,Page::Conversation));
            }
            key(&mut a,KeyEvent::new(K::Esc,Mod::NONE),db,1).unwrap();
            assert!(matches!(a.page,Page::Home));
            a.wins[0].alive=true;
            assert!(click(&mut a,db,Click::Restart).is_err());
            a.wins[0].kind="recovery-new-codex".into();
            assert!(!a.wins[0].managed_live());
            a.page=Page::Conversation;
            t.draw(|f|{draw(f,&mut a);}).unwrap();
            assert!(t.backend().buffer().content.iter().map(|c|c.symbol()).collect::<String>().contains("[R New chat]"));
            click(&mut a,db,Click::Close).unwrap();
            assert!(matches!(a.page,Page::ConfirmX(_,false,_)));
        }
    }
    #[test]
    fn secretary_status_stays_visible_when_selected(){
        let mut a=test_app();
        a.selected=Node::Secretary;
        a.wins[0].secretary=true;
        a.color=true;
        let mut term=Terminal::new(TestBackend::new(100,24)).unwrap();
        for (status,icon,color) in [("Working","\u{25cf}",Color::Green),("Idle","\u{25cb}",Color::Cyan),
            ("Approval","!",Color::Yellow),("Error","!",Color::Red),("Exited","-",Color::DarkGray)]{
            a.wins[0].alive=status!="Exited";
            a.hub.activity.insert(a.wins[0].id.clone(),status.into());
            term.draw(|f|{draw(f,&mut a);}).unwrap();
            let b=term.backend().buffer();
            assert_eq!(b[(3,1)].symbol(),icon);
            assert_eq!(b[(3,1)].fg,color);
            assert_eq!(b[(5,1)].symbol(),"S");
        }
    }
    #[test]
    fn direct_exit_labels_follow_saved_history() {
        let mut a=test_app();
        a.page=Page::Conversation;
        let mut term=Terminal::new(TestBackend::new(110,24)).unwrap();
        for fresh in [true,false] {
            let row=Info{id:"test".into(),name:"codex".into(),cwd:"alpha".into(),
                kind:"codex".into(),secretary:false,alive:false,receive_left:0,
                policy:Default::default(),starts_new:fresh,activity:"Exited".into()};
            apply(&mut a,Path::new("unused"),Update::Roster(vec![row])).unwrap();
            term.draw(|f|{draw(f,&mut a);}).unwrap();
            let text=term.backend().buffer().content.iter().map(|c|c.symbol()).collect::<String>();
            assert_eq!(text.contains("[R New chat]"),fresh);
            assert_eq!(text.contains("[R Restart]"),!fresh);
            assert_eq!(text.contains("No verified history"),fresh);
        }
    }
    #[test]
    fn client_exit_returns_typing_focus_once() {
        for secretary in [false,true] {
            let mut a=test_app();
            a.wins[0].secretary=secretary;
            a.wins[0].body="last output".into();
            if secretary {a.selected=Node::Secretary;}
            a.page=Page::Conversation;
            a.typing=true;
            a.folded=true;
            let ended=||Update::Roster(vec![Info{
                id:"test".into(),name:"Shell".into(),cwd:"alpha".into(),
                kind:"shell".into(),secretary,alive:false,receive_left:0,
                policy:Default::default(),starts_new:false,activity:String::new(),
            }]);
            apply(&mut a,Path::new("unused"),ended()).unwrap();
            assert!(!a.typing && !a.folded && matches!(a.page,Page::Home));
            assert!(a.note.contains("Exited"));
            assert_eq!(a.wins[0].body,"last output");
            if !secretary {
                a.page=Page::Conversation;
                apply(&mut a,Path::new("unused"),ended()).unwrap();
                assert!(matches!(a.page,Page::Conversation));
            }
        }
    }
    #[test]
    fn closed_native_window_disappears_after_host_refresh() {
        let mut a=test_app();
        let db=Path::new("unused");
        apply(&mut a,db,Update::Roster(vec![])).unwrap();
        assert!(!a.tree().contains(&Node::Window(0)));
        assert!(matches!(a.selected,Node::Project(0)));
    }
    #[test]
    fn resume_and_external_link_are_distinct_at_narrow_widths() {
        for width in [48, 64, 80, 120] {
            let mut a = test_app();
            let db = Path::new("unused");
            let mut terminal = Terminal::new(TestBackend::new(width, 24)).unwrap();
            key(&mut a, KeyEvent::new(K::Char('a'), Mod::NONE), db, 1).unwrap();
            assert!(matches!(a.page, Page::Reopen(ref picker) if picker.section == Section::Resume));
            terminal.draw(|f| { draw(f, &mut a); }).unwrap();
            let text = terminal.backend().buffer().content.iter().map(|c| c.symbol()).collect::<String>();
            assert!(text.contains("[Resume]") && text.contains("[External]"));
            assert_eq!(text.matches("R Refresh").count(), 1);
            let refresh = a.buttons.iter().find(|(_,c)|*c==Click::ReopenRefresh).unwrap().0;
            assert_eq!((refresh.y,refresh.right()),(23,width-1));
            assert!(a.buttons.iter().filter(|(_,c)|matches!(c,Click::ReopenSection(_))).all(|(r,_)|r.y<refresh.y));
            assert!(text.contains("Esc") && text.contains("Back"));
            click(&mut a, db, Click::ReopenSection(Section::External)).unwrap();
            for code in [K::Char('r'), K::Char('R')] {
                key(&mut a, KeyEvent::new(code, Mod::NONE), db, 1).unwrap();
            }
            click(&mut a, db, Click::ReopenRefresh).unwrap();
            assert!(matches!(a.page, Page::Reopen(ref picker) if picker.section == Section::External));
            key(&mut a, KeyEvent::new(K::Tab, Mod::NONE), db, 1).unwrap();
            assert!(matches!(a.page, Page::Reopen(ref picker) if picker.section == Section::Resume));
            key(&mut a, KeyEvent::new(K::Esc, Mod::NONE), db, 1).unwrap();
            assert!(matches!(a.page, Page::Home));
            key(&mut a, KeyEvent::new(K::Char('n'), Mod::NONE), db, 1).unwrap();
            assert!(matches!(a.page, Page::New(_)));
        }
    }
    #[cfg(windows)]
    #[test]fn browser_parent_drive_and_child_navigation(){
        let root=Path::new("E:/");let p=root.join("project");let rows=[p.join("nested")];
        for key in [K::Left,K::Backspace,K::Enter]{assert_eq!(browse_key(&p,1,&rows,key),Browse::Open(root.into()));assert_eq!(browse_key(root,1,&[],key),Browse::Drives);}
        for key in [K::Right,K::Enter]{assert_eq!(browse_key(&p,2,&rows,key),Browse::Open(rows[0].clone()));assert_eq!(browse_key(Path::new(""),0,&[root.into()],key),Browse::Open(root.into()));}
        assert_eq!(browse_key(&p,0,&rows,K::Right),Browse::Stay);
        assert_eq!(browse_key(&p,0,&rows,K::Enter),Browse::Use);
        for (dir,label) in [(root,".. (Drives)"),(p.as_path(),".. (Parent folder)")]{let mut items=vec![];browse_rows(&mut items,dir,1,&rows,20);assert!(items[0].contains("Use this folder"));assert_eq!(items[1],format!("> {label}"));}
    }
    #[test]
    fn waiting_receipt_names_target_and_does_not_display_reply() {
        let mut a=test_app();
        a.envelopes.push(serde_json::json!({"from":"test","to":"test","status":"sent","summary":"NOT-DONE","auto":true}));
        let mut t=Terminal::new(TestBackend::new(120,30)).unwrap();
        t.draw(|f|{draw(f,&mut a);}).unwrap();
        let output=t.backend().buffer().content.iter().map(|cell|cell.symbol()).collect::<String>();
        assert!(output.contains("Awaiting receipt from alpha / Shell"));
        assert!(!output.contains("Reply: NOT-DONE"));
    }
    #[test]
    fn receipt_review_defaults_to_waiting_and_refuses_a_replacement_task(){
        let mut a=test_app();let db=Path::new("unused");
        a.page=Page::Conversation;
        a.envelopes=vec![serde_json::json!({"to":"test","task_id":"original","status":"sent","sent_age_secs":120})];
        let mut t=Terminal::new(TestBackend::new(48,24)).unwrap();
        t.draw(|f|{draw(f,&mut a);}).unwrap();
        assert!(a.buttons.iter().any(|(_,c)|*c==Click::ReviewReceipt));
        assert!(a.buttons.iter().any(|(_,c)|*c==Click::Ready), "Receiving stays accessible while waiting for a receipt");
        click(&mut a,db,Click::ReviewReceipt).unwrap();
        assert!(matches!(a.page,Page::ConfirmX(_,false,ConfirmTarget::Receipt{..})));
        key(&mut a,KeyEvent::new(K::Enter,Mod::NONE),db,10).unwrap();
        assert!(matches!(a.page,Page::Conversation));
        assert_eq!(a.envelopes[0]["status"],"sent");
        key(&mut a,KeyEvent::new(K::Char('r'),Mod::ALT),db,10).unwrap();
        a.envelopes[0]["task_id"]=serde_json::json!("replacement");
        click(&mut a,db,Click::Confirm).unwrap();
        assert!(matches!(a.page,Page::Conversation));
        assert!(a.note.contains("original task changed"));
        assert_eq!(a.envelopes[0]["status"],"sent");
    }
    #[test]
    fn center_search_opens_only_read_only() -> Result<()> {
        let mut a=test_app();
        a.wins[0].role="Reviewer".into();
        for c in "/review".chars(){key(&mut a,KeyEvent::new(K::Char(c),Mod::NONE),Path::new("unused"),1)?;}
        for width in [48,64,120]{
            a.compact=width<72;
            let mut term=Terminal::new(TestBackend::new(width,24))?;
            term.draw(|f|{draw(f,&mut a);})?;
            assert!(a.buttons.iter().any(|(_,action)|matches!(action,Click::CenterRow(0))));
            let rect=a.buttons.iter().find(|(_,c)|*c==Click::CenterRow(0)).unwrap().0;
            let row=|y| (rect.x..rect.right()).map(|x|term.backend().buffer()[(x,y)].symbol()).collect::<String>();
            assert!(row(rect.y-1).contains("alpha /"));
            assert!(row(rect.y).contains("└─ Shell [Reviewer]"));
            assert!(!row(rect.y).contains("alpha"));
        }
        key(&mut a,KeyEvent::new(K::Enter,Mod::NONE),Path::new("unused"),1)?;
        assert!(matches!(a.page,Page::Conversation) && !a.typing);
        Ok(())
    }
    #[test]
    fn manage_queue_preserves_original_identity_and_defaults_to_keep()->Result<()>{
        let mut a=test_app();
        for status in ["sent","queued"]{
            a.page=Page::Home;
            a.envelopes=vec![serde_json::json!({"task_id":"original","to":"test","status":status,"preview":"original text"})];
            center::handle(&mut a,KeyEvent::new(K::Char('j'),Mod::ALT))?;
            center::manage(&mut a)?;
            assert!(matches!(&a.page,Page::ConfirmX(label,false,ConfirmTarget::Manage{task,queued,..}) if task=="original" && *queued==(status=="queued") && label.contains("original text")));
            key(&mut a,KeyEvent::new(K::Enter,Mod::NONE),Path::new("unused"),1)?;
            assert!(matches!(a.page,Page::Center(_)));
            assert_eq!(a.envelopes[0]["status"],status);
        }
        Ok(())
    }
    #[test]
    fn inbox_reads_long_multilingual_replies_and_keeps_selection() -> Result<()> {
        for width in [48,80,120] {
            let mut a=test_app();
            a.color=width!=48;
            a.state=std::env::temp_dir().join(format!("maid-read-{}-{width}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
            std::fs::create_dir(&a.state)?;
            let reply=serde_json::json!({"task_id":"r","to":"test","status":"done","summary":format!("{}END OF REPLY","一段中文内容 reply\n".repeat(50))});
            a.envelopes=vec![reply.clone()];
            let mut term=Terminal::new(TestBackend::new(width,24))?;
            center::handle(&mut a,KeyEvent::new(K::Char('i'),Mod::ALT))?;
            term.draw(|f|{draw(f,&mut a);})?;
            let screen=|t:&Terminal<TestBackend>|t.backend().buffer().content().iter().map(|c|c.symbol()).collect::<String>();
            assert!(screen(&term).contains("1 unread"));
            assert!(!screen(&term).contains("END OF REPLY"));
            center::handle(&mut a,KeyEvent::new(K::End,Mod::NONE))?;
            apply(&mut a,Path::new("unused"),Update::Tasks(vec![serde_json::json!({"task_id":"new","status":"failed"}),reply]))?;
            term.draw(|f|{draw(f,&mut a);})?;
            assert!(screen(&term).contains("END OF REPLY"));
            assert!(center::unread(&a,&a.envelopes[1]));
            let action=a.buttons.iter().find(|(_,c)|*c==Click::InboxRead).unwrap().1;
            click(&mut a,Path::new("unused"),action)?;
            assert!(!center::unread(&a,&a.envelopes[1]));
            assert!(center::unread(&a,&a.envelopes[0]));
            assert!(matches!(a.page,Page::Center(_)));
            std::fs::remove_file(a.state.join("attention.sqlite3"))?;
            std::fs::remove_dir(a.state)?;
        }
        Ok(())
    }
    #[test]
    fn center_sidebar_navigation_preserves_unread()->Result<()>{
        let mut a=test_app();
        a.envelopes.push(serde_json::json!({"status":"done","task_id":"receipt","from":"test"}));
        let mut terminal=Terminal::new(TestBackend::new(120,24))?;
        for (c,m) in [('i',Mod::ALT),('j',Mod::ALT),('/',Mod::NONE)]{
            for node in [Node::Project(0),Node::Window(0),Node::Secretary]{
                center::handle(&mut a,KeyEvent::new(K::Char(c),m))?;
                let mut hit=Default::default();
                terminal.draw(|f|hit=draw(f,&mut a))?;
                let y=hit.1.iter().position(|n|*n==Some(node)).unwrap() as u16;
                sidebar_click(&mut a,&hit,hit.0.x+2,hit.0.y+y)?;
                assert_eq!(a.selected,node);
                assert!(matches!(a.page,Page::Home) && !a.typing);
                assert!(center::unread(&a,&a.envelopes[0]));
            }
        }
        Ok(())
    }
    #[test]
    fn visible_inbox_opens_without_acknowledging_receipts()->Result<()>{
        for width in [48,120]{
            let mut a=test_app();
            a.envelopes.push(serde_json::json!({"status":"done","task_id":"receipt","from":"test"}));
            let mut terminal=Terminal::new(TestBackend::new(width,24))?;
            for page in [Page::Home,Page::Conversation]{
                a.page=page;
                terminal.draw(|f|{draw(f,&mut a);})?;
                let (r,button)=a.buttons.iter().find(|(_,c)|*c==Click::Inbox).copied().unwrap();
                let text=(r.x..r.right()).map(|x|terminal.backend().buffer()[(x,r.y)].symbol()).collect::<String>();
                assert_eq!(text,"[Alt+I Inbox 1]");
                click(&mut a,Path::new("unused"),button)?;
                assert!(matches!(a.page,Page::Center(_)));
                assert!(center::unread(&a,&a.envelopes[0]));
            }
        }
        Ok(())
    }
    #[test]
    fn inbox_persists_only_terminal_receipts() -> Result<()> {
        let mut a=test_app();
        a.state=std::env::temp_dir().join(format!("maid-inbox-test-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
        std::fs::create_dir(&a.state)?;
        a.envelopes=["sent","queued","done","failed"].iter().map(|s|serde_json::json!({"task_id":s,"status":s,"to":"test"})).collect();
        let count=|a:&App|a.envelopes.iter().filter(|t|center::unread(a,t)).count();
        assert_eq!(count(&a),2);
        key(&mut a,KeyEvent::new(K::Char('i'),Mod::ALT),Path::new("unused"),1)?;
        key(&mut a,KeyEvent::new(K::Enter,Mod::NONE),Path::new("unused"),1)?;
        a.hub=Default::default();a.hub.load(&a.state)?;
        assert_eq!(count(&a),1);
        std::fs::remove_file(a.state.join("attention.sqlite3"))?;
        std::fs::remove_dir(a.state)?;
        Ok(())
    }
    #[test]
    fn incoming_task_does_not_steal_center_selection() -> Result<()> {
        let mut a=test_app();
        let db=Path::new("unused");
        let task=serde_json::json!({"task_id":"first","status":"sent","to":"test"});
        a.envelopes=vec![task.clone()];
        key(&mut a,KeyEvent::new(K::Char('j'),Mod::ALT),db,1)?;
        apply(&mut a,db,Update::Tasks(vec![serde_json::json!({"task_id":"second","status":"queued"}),task]))?;
        assert!(matches!(a.page,Page::Center(ref v) if v.selected==1));
        key(&mut a,KeyEvent::new(K::Enter,Mod::NONE),db,1)?;
        assert!(matches!(a.page,Page::Conversation) && !a.typing);
        Ok(())
    }
    #[test]
    fn split_routes_wheel_swaps_read_only_and_restores_by_id() -> Result<()> {
        let mut a=test_app();
        let db=Path::new("unused");
        let mut other=test_app().wins.remove(0);
        other.id="other".into();other.name="Second".into();
        a.wins.push(other);
        key(&mut a,KeyEvent::new(K::Char('v'),Mod::ALT),db,1)?;
        a.navigate(Node::Window(1));
        a.open_conversation(1);
        let mut term=Terminal::new(TestBackend::new(120,36))?;
        term.draw(|f|{draw(f,&mut a);})?;
        let pane=a.layout.area;
        assert!(pane.height>0 && a.viewport.bottom()<=pane.y);
        a.layout.limit=30;
        wheel(&mut a,Rect::default(),event::MouseEvent{kind:MouseEventKind::ScrollUp,column:pane.x+1,row:pane.y+1,modifiers:Mod::NONE})?;
        assert_eq!((a.layout.offset,a.scroll),(3,0));
        key(&mut a,KeyEvent::new(K::Tab,Mod::NONE),db,1)?;
        assert_eq!(a.selected,Node::Window(0));assert!(!a.typing);
        assert_eq!(a.layout.pinned.as_deref(),Some("other"));
        let mut narrow=Terminal::new(TestBackend::new(48,24))?;
        narrow.draw(|f|{draw(f,&mut a);})?;
        assert!(a.layout.area.is_empty());
        a.state=std::env::temp_dir().join(format!("layout-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
        std::fs::create_dir(&a.state)?;
        a.sidebar_width=Some(27);
        workspace::save(&a)?;
        a.layout=Default::default();a.selected=Node::Secretary;a.page=Page::Home;
        a.wins.reverse();
        assert_eq!(a.layout.load(&a.state)?,Some(27));
        workspace::roster(&mut a);
        assert_eq!(a.selected,Node::Window(1));
        assert_eq!(a.layout.pinned.as_deref(),Some("other"));
        assert!(!a.typing);
        a.wins[0].visible=false;
        workspace::roster(&mut a);
        assert!(a.layout.pinned.is_none());
        std::fs::remove_file(a.state.join("layout.sqlite3"))?;
        std::fs::remove_dir(a.state)?;
        Ok(())
    }
    #[test]
    fn search_preserves_read_only_origin_and_never_intercepts_typing()->Result<()>{
        let mut a=test_app();
        a.open_conversation(0);
        a.scroll=7;
        let press=|a:&mut App,code|center::handle(a,KeyEvent::new(code,Mod::NONE));
        assert!(press(&mut a,K::Char('/'))?);
        press(&mut a,K::Tab)?;
        center::refresh(&mut a);
        press(&mut a,K::Esc)?;
        assert!(matches!(a.page,Page::Conversation) && !a.typing && a.scroll==7);
        a.typing=true;
        assert!(!press(&mut a,K::Char('/'))?);
        a.typing=false;
        press(&mut a,K::Char('/'))?;
        a.wins[0].id="replacement".into();
        press(&mut a,K::Esc)?;
        assert!(matches!(a.page,Page::Home));
        Ok(())
    }
    fn test_app()->App{App{close_source:false,layout:Default::default(),hub:Default::default(),upgrade_blockers:Default::default(),available:None,sidebar_width:None,carets:[usize::MAX;5],picker_area:Rect::default(),viewport:Rect::default(),project_area:Rect::default(),compact:false,launch_size:(24,80),folder_choices:vec![],envelopes:vec![],delivery_mode:0,buttons:vec![],folded:false,demo:true,cancel_focus:false,save_focus:false,address_back:None,projects:vec![("alpha".into(),"alpha".into())],original:Default::default(),index:Default::default(),state:Default::default(),clients:vec![],awaiting:None,host:Host::disconnected_fixture(),wins:vec![Win{starts_new:false,p:0,name:"Shell".into(),id:"test".into(),kind:"shell".into(),role:String::new(),alive:true,receive_left:0,policy:Default::default(),secretary:false,agy_busy:false,external:None,body:String::new(),visible:true,screen:None,output_unavailable:false,cursor_position:None,hide_cursor:true,alternate_screen:false,mouse_mode:false,displayed_scroll:0,max_scroll:4000,size:(0,0)}],selected:Node::Window(0),page:Page::Home,typing:false,scroll:0,pan:ViewportPan::default(),note:String::new(),color:true}}
    #[test]
    fn readonly_refresh_after_selection_and_lost_mouse_up(){
        for remote in [false,true]{
            let mut a=test_app();
            a.page=Page::Conversation;
            a.layout.remote_override=Some(remote);
            let mut t=Terminal::new(TestBackend::new(100,24)).unwrap();
            let mut render=|a:&mut App,text:&str|{
                let u=Update::Screen("test".into(),0,crate::host::Snapshot{
                    data:text.as_bytes().to_vec(),rows:10,cols:50,scroll:0,generation:1,
                    hide_cursor:true,cursor_position:None,alternate_screen:false,mouse_mode:false,max_scroll:Some(0)});
                assert!(a.poll_needs_draw(&u));
                apply(a,Path::new("unused"),u).unwrap();
                t.draw(|f|{draw(f,a);workspace::draw_selection(f,a);}).unwrap();
                assert_eq!(a.snapshot_request(),Some(("test".into(),0)));
                t.backend().buffer().content.iter().map(|c|c.symbol()).collect::<String>()
            };
            render(&mut a,"abc\r\nold");
            let r=a.viewport;
            let mouse=|kind,x|Event::Mouse(event::MouseEvent{kind,column:r.x+x,row:r.y,modifiers:Mod::NONE});
            use event::{MouseButton::Left,MouseEventKind::{Down,Up}};
            workspace::select_text(&mut a,&mouse(Down(Left),0u16));
            render(&mut a,"abc\r\nold");
            assert!(render(&mut a,"abc\r\nstill-live").contains("still-live"));
            workspace::stop_drag(&mut a);
            assert!(render(&mut a,"abc\r\nlive1").contains("live1"));
            workspace::select_text(&mut a,&mouse(Down(Left),0));
            render(&mut a,"abc\r\nlive1");
            workspace::select_text(&mut a,&mouse(Up(Left),2));
            let next=render(&mut a,"XYZ\r\nlive2");
            assert!(next.contains("abc")&&next.contains("live2"));
        }
    }
    #[test]
    fn occupied_codex_blocks_grants_and_clears_on_live_prompt() {
        let mut a=test_app();
        a.wins[0].kind="codex".into();
        let db=Path::new("unused");
        let frame=|s:&str|Update::Screen("test".into(),0,crate::host::Snapshot{
            data:s.as_bytes().to_vec(),rows:24,cols:90,scroll:0,generation:1,
            hide_cursor:false,cursor_position:None,alternate_screen:false,mouse_mode:false,max_scroll:None
        });
        apply(&mut a,db,frame("This conversation is open in another app\r\nClose it there and press R to continue here.")).unwrap();
        assert_eq!(center::status(&a,&a.wins[0]),"Occupied");
        let mut t=Terminal::new(TestBackend::new(120,30)).unwrap();
        t.draw(|f|{draw(f,&mut a);}).unwrap();
        assert!(!a.buttons.iter().any(|(_,c)|*c==Click::Ready));
        assert!(click(&mut a,db,Click::Ready).is_err());
        apply(&mut a,db,frame("\u{203a} Ask Codex to do anything")).unwrap();
        assert_ne!(center::status(&a,&a.wins[0]),"Occupied");
    }
    #[test]
    fn read_only_codex_navigation_requires_live_mouse_screen(){
        let mut a=test_app();
        let w=&mut a.wins[0];
        w.kind="codex".into();
        w.size=(20,48);
        w.screen=Some(vt100::Parser::new(20,48,0));
        w.alternate_screen=true;
        assert!(!client_history(w));
        w.mouse_mode=true;
        assert!(client_history(w));
        w.displayed_scroll=1;
        assert!(!client_history(w));
        w.displayed_scroll=0;
        w.alive=false;
        assert!(!client_history(w));
    }

    #[test]
    fn wheel_coordinates_route_tree_content_and_ignore_forms() {
        let mut a=test_app();
        a.viewport=Rect::new(35,6,60,15);
        let left=Rect::new(1,1,30,20);
        let up=|column,row|event::MouseEvent{kind:MouseEventKind::ScrollUp,column,row,modifiers:Mod::NONE};
        a.wins[0].max_scroll=4;
        wheel(&mut a,left,up(50,8)).unwrap();
        wheel(&mut a,left,up(50,8)).unwrap();
        assert_eq!(a.scroll,4);
        assert_eq!(a.selected,Node::Window(0));
        wheel(&mut a,left,up(6,5)).unwrap();
        assert_eq!((a.selected,a.scroll),(Node::Project(0),0));
        a.navigate(Node::Window(0));
        for page in [Page::Help(0),Page::Edit(Default::default(),0)] {
            a.page=page;
            wheel(&mut a,left,up(50,8)).unwrap();
            assert_eq!(a.scroll,0);
        }
        a.page=Page::Conversation;
        a.wins[0].alternate_screen=true;a.wins[0].max_scroll=0;
        wheel(&mut a,left,up(50,8)).unwrap();
        assert!(a.note.contains("Read only"));
        a.note.clear();
        wheel(&mut a,left,up(50,2)).unwrap();
        assert!(a.note.is_empty());
    }

    #[test]
    fn reversing_from_the_top_does_not_have_to_consume_extra_wheel_ticks(){
        use crate::host::Snapshot;
        let db=Path::new("unused");
        let wheel_at=|kind|event::MouseEvent{kind,column:50,row:8,modifiers:Mod::NONE};
        for limit in [Some(11),None]{
            let mut a=test_app();
            a.page=Page::Conversation;
            a.viewport=Rect::new(35,6,60,15);
            a.scroll=30;
            let frame=|scroll|Snapshot{data:format!("row at {scroll}").into_bytes(),rows:15,cols:60,
                scroll,generation:1,cursor_position:None,hide_cursor:true,alternate_screen:false,
                mouse_mode:false,max_scroll:limit};
            apply(&mut a,db,Update::Screen("test".into(),30,frame(11))).unwrap();
            wheel(&mut a,Rect::default(),wheel_at(event::MouseEventKind::ScrollDown)).unwrap();
            apply(&mut a,db,Update::Screen("test".into(),8,frame(8))).unwrap();
            wheel(&mut a,Rect::default(),wheel_at(event::MouseEventKind::ScrollUp)).unwrap();
            apply(&mut a,db,Update::Screen("test".into(),11,frame(11))).unwrap();
            for _ in 0..64{
                wheel(&mut a,Rect::default(),wheel_at(event::MouseEventKind::ScrollUp)).unwrap();
            }
            assert_eq!(a.scroll,11,"at top, with host bound {limit:?}");
            wheel(&mut a,Rect::default(),wheel_at(event::MouseEventKind::ScrollDown)).unwrap();
            assert_eq!(a.scroll,8,"first reverse tick must move from the actual top");
            // A frame requested before reversing must not snap the viewport up.
            apply(&mut a,db,Update::Screen("test".into(),8,frame(8))).unwrap();
            apply(&mut a,db,Update::Screen("test".into(),11,frame(11))).unwrap();
            assert_eq!((a.scroll,a.wins[0].displayed_scroll),(8,8));
        }
    }

    #[test]
    fn legacy_history_bound_follows_the_session_and_terminal_geometry(){
        use crate::host::Snapshot;
        let mut bounds=LegacyScrollBounds::default();
        let mut calls=Vec::new();
        let mut get=|id,offset,generation,rows,len|{
            calls.clear();
            let frame=bounds.snapshot(id,offset,|requested|{
                calls.push(requested);
                Ok(Snapshot{data:vec![],rows,cols:60,scroll:requested.min(len),
                    generation,cursor_position:None,hide_cursor:true,alternate_screen:false,
                    mouse_mode:false,max_scroll:None})
            }).unwrap();
            (frame.scroll,frame.max_scroll,calls.clone())
        };
        assert_eq!(get("first",0,1,15,11),(0,Some(11),vec![0,HISTORY_CAP]));
        assert_eq!(get("first",8,1,15,11),(8,Some(11),vec![8]));
        assert_eq!(get("first",11,1,15,11),(11,Some(11),vec![11]));
        assert_eq!(get("other",0,1,15,6),(0,Some(6),vec![0,HISTORY_CAP]));
        assert_eq!(get("other",0,1,20,4),(0,Some(4),vec![0,HISTORY_CAP]));
        assert_eq!(get("other",0,2,20,5),(0,Some(5),vec![0,HISTORY_CAP]));
    }

    #[test]
    fn scroll_frames_progress_without_resetting_newer_intent_or_jumping_in_preview(){
        let mut a=test_app();a.scroll=6;
        let snap=crate::host::Snapshot{data:b"\r\n\r\nanchor".to_vec(),rows:12,cols:20,scroll:3,generation:1,cursor_position:None,hide_cursor:false,alternate_screen:false,mouse_mode:false,max_scroll:Some(7)};
        apply(&mut a,Path::new("unused"),Update::Screen("test".into(),3,snap)).unwrap();
        assert_eq!((a.wins[0].displayed_scroll,a.scroll),(3,6));
        assert!(a.wins[0].screen.as_ref().unwrap().screen().contents().contains("anchor"));
        a.slide(false,usize::MAX);
        assert_eq!(a.scroll,7);
        let mut t=Terminal::new(ratatui::backend::TestBackend::new(100,24)).unwrap();
        let mut positions=Vec::new();
        for intent in [0,1] {
            a.scroll=intent;
            t.draw(|f|{draw(f,&mut a);}).unwrap();
            let b=t.backend().buffer();
            positions.push((a.viewport.y..a.viewport.bottom()).find(|&y|b[(a.viewport.x,y)].symbol()=="a").unwrap());
        }
        assert_eq!(positions[0],positions[1]);
    }

    #[test]
    fn linked_history_starts_at_tail_and_holds_position_until_end(){
        let mut a=test_app();
        let db=Path::new("unused");
        let row=external::Row{project:a.projects[0].1.clone(),source:"herdr".into(),id:"test".into(),
            instance:r#"["term","codex","chat"]"#.into(),name:"Example".into(),status:"idle".into(),claimed:true};
        let raw=(0..500).map(|n|format!("line-{n:03}")).collect::<Vec<_>>().join("\n");
        let i=apply_external(&mut a,db,0,row.clone(),Some(raw)).unwrap();
        a.open_conversation(i);
        let mut t=Terminal::new(TestBackend::new(100,24)).unwrap();
        let mut show=|a:&mut App|{
            t.draw(|f|{draw(f,a);}).unwrap();
            t.backend().buffer().content.iter().map(|c|c.symbol()).collect::<String>()
        };
        assert!(show(&mut a).contains("line-499"));
        a.slide(false,9999);
        assert!(show(&mut a).contains("line-000"));
        apply_external(&mut a,db,0,row.clone(),Some("new output".into())).unwrap();
        assert!(show(&mut a).contains("line-000"));
        a.slide(true,1);
        assert!(!show(&mut a).contains("line-000"));
        key(&mut a,KeyEvent::new(K::End,Mod::NONE),db,10).unwrap();
        apply_external(&mut a,db,0,row,Some("new output".into())).unwrap();
        assert!(show(&mut a).contains("new output"));
    }
    #[test]fn external_enter_survives_inventory_refresh_and_revocation(){
        let mut a=test_app();let path=a.projects[0].1.clone();let db=Path::new("unused-fixture.sqlite");
        let row=external::Row{project:path.clone(),source:"demo".into(),id:"fixture".into(),instance:"one".into(),name:"Example".into(),status:"idle".into(),claimed:true};
        let i=apply_external(&mut a,db,0,row.clone(),Some("real output".into())).unwrap();
        a.navigate(Node::Window(i));key(&mut a,KeyEvent::new(K::Enter,Mod::NONE),db,10).unwrap();
        for _ in 0..3{apply(&mut a,db,Update::External(path.clone(),vec![(row.clone(),None)])).unwrap();}
        assert!(matches!(a.page,Page::Conversation));assert_eq!(a.wins[i].body,"real output");
        apply(&mut a,db,Update::External(path,vec![])).unwrap();assert!(a.wins[i].body.is_empty());assert!(!a.wins[i].visible);
    }
    #[test]
    fn responsive_navigation_and_terminal_share_the_full_inner_width() {
        for width in [48,64,71,72] {
            let mut a=test_app();let db=Path::new("unused");
            let mut term=Terminal::new(TestBackend::new(width,24)).unwrap();
            term.draw(|f|{let (tree,_)=draw(f,&mut a);
                assert_eq!(tree.width,if width<72{width-2}else{width/3-2});
            }).unwrap();
            key(&mut a,KeyEvent::new(K::Enter,Mod::NONE),db,10).unwrap();
            term.draw(|f|{let (_,hits)=draw(f,&mut a);assert_eq!(hits.is_empty(),width<72);}).unwrap();
            let last=a.buttons.iter().filter(|(_,c)|!matches!(c,Click::Inbox|Click::StartTyping)).map(|(r,_)|r.bottom()).max().unwrap();
            assert!(a.viewport.y>=last && a.viewport.bottom()==22);
            assert_eq!(a.wins[0].size,(22-a.viewport.y,if width<72{width-2}else{width-width/3-2}));
            for (r,action) in &a.buttons {
                let word=(r.x..r.right()).map(|x|term.backend().buffer()[(x,r.y)].symbol()).collect::<String>();
                if *action==Click::StartTyping {
                    assert_eq!(r.y,23);
                    assert_eq!(word," Enter  Type ");
                    continue
                }
                assert!(word.starts_with('[') && word.ends_with(']'),"{word}");
            }
            key(&mut a,KeyEvent::new(K::Esc,Mod::NONE),db,10).unwrap();
            assert!(matches!(a.page,Page::Home));
            if width<72 {
                key(&mut a,KeyEvent::new(K::Char('b'),Mod::CONTROL),db,10).unwrap();
                term.draw(|f|{assert!(draw(f,&mut a).1.is_empty());}).unwrap();
                let row=|y|(0..width).map(|x|term.backend().buffer()[(x,y)].symbol()).collect::<String>();
                let divider=a.viewport.y;
                assert!(a.buttons.iter().all(|(r,c)|if *c==Click::Inbox{r.y>=a.viewport.bottom()}else{r.bottom()<=divider}));
                assert!(row(divider).contains("Waiting for output"));
            }
        }
    }
    #[test]
    #[ignore="offline terminal byte measurement"]
    fn measure_remote_output(){
        use ratatui::{backend::Backend,buffer::Buffer};
        let mut a=test_app();
        a.page=Page::Conversation;
        let mut term=Terminal::new(TestBackend::new(64,24)).unwrap();
        let mut old=Buffer::empty(Rect::new(0,0,64,24));
        for (name,period) in [("idle",0),("active",24),("low",150)]{
            let mut bytes=Vec::new();
            let mut backend=CrosstermBackend::new(&mut bytes);
            for ms in 0..3000 {
                if ms%period.max(24)!=0{continue}
                let mut p=vt100::Parser::new(18,62,0);
                for row in 0..18 {
                    p.process(format!("\x1b[{};1HOutput line {:05} | 中文 mixed text",row+1,row+if period==0{0}else{ms/24}).as_bytes());
                }
                a.wins[0].screen=Some(p);
                term.draw(|f|{draw(f,&mut a);}).unwrap();
                let next=term.backend().buffer();
                if ms!=0{let diff=old.diff(next);if !diff.is_empty(){backend.draw(diff.into_iter()).unwrap();}}
                old=next.clone();
            }
            println!("{name}: {} diff bytes / 3s",bytes.len());
        }
    }
    #[test]
    fn remote_help_cycles_and_adapts_to_input(){
        let mut a=test_app();
        a.page=Page::Help(0);
        a.layout.remote_detected=true;
        for expected in [Some(true),Some(false),None]{
            key(&mut a,KeyEvent::new(K::Char('r'),Mod::NONE),Path::new("unused"),10).unwrap();
            assert_eq!(a.layout.remote_override,expected);
            assert_eq!(remote_active(&a),expected!=Some(false));
        }
        assert!(sample_delay(true,true,true)<sample_delay(true,true,false));
        assert!(sample_delay(true,false,true)>sample_delay(true,true,false));
        assert_eq!(sample_delay(false,true,false),24);
    }
    #[test]
    fn remote_idle_polls_do_not_flush_but_status_tasks_and_removals_redraw() -> Result<()>{
        let mut a=test_app();
        let mut row=Info{id:"test".into(),name:"Shell".into(),kind:"shell".into(),cwd:"alpha".into(),
            secretary:false,alive:true,policy:Default::default(),receive_left:0,starts_new:false,activity:"Idle".into()};
        let db=Path::new("unused");
        a.layout.remote_override=Some(true);
        assert!(a.poll_needs_draw(&Update::Roster(vec![row.clone()])));
        apply(&mut a,db,Update::Roster(vec![row.clone()]))?;
        assert!(!a.poll_needs_draw(&Update::Roster(vec![row.clone()])));
        assert!(!a.poll_needs_draw(&Update::Tasks(vec![])));
        assert!(!a.poll_needs_draw(&Update::External("alpha".into(),vec![])));
        assert!(a.poll_needs_draw(&Update::Tasks(vec![serde_json::json!({"status":"done"})])));
        assert!(a.poll_needs_draw(&Update::Roster(vec![])));
        a.awaiting=Some("test".into());
        assert!(a.poll_needs_draw(&Update::Roster(vec![row.clone()])));
        a.awaiting=None;
        row.activity="Working".into();
        assert!(a.poll_needs_draw(&Update::Roster(vec![row.clone()])));
        row.activity="Idle".into();
        row.receive_left=2;
        assert!(a.poll_needs_draw(&Update::Roster(vec![row.clone()])));
        row.receive_left=0;
        row.alive=false;
        assert!(a.poll_needs_draw(&Update::Roster(vec![row])));
        a.layout.remote_override=Some(false);
        assert!(a.poll_needs_draw(&Update::Tasks(vec![])));
        Ok(())
    }
    #[test]
    fn remote_readers_never_request_a_shared_resize_and_suspend_hidden_chat_frames() -> Result<()> {
        let mut a=test_app();
        a.layout.remote_detected=true;
        a.wins[0].screen=Some(vt100::Parser::new(68,234,0));
        a.wins[0].alternate_screen=true;
        let mut term=Terminal::new(TestBackend::new(52,46))?;
        term.draw(|f|{draw(f,&mut a);})?;
        assert_eq!(a.snapshot_request(),None,"the project tree hides the chat");
        a.page=Page::Conversation;
        for (width,height) in [(52,46),(270,72),(48,24),(64,24)]{
            term.backend_mut().resize(width,height);
            term.draw(|f|{draw(f,&mut a);})?;
            assert_eq!(a.snapshot_request(),Some(("test".into(),0)));
            assert_eq!(a.child_geometry(),None);
            assert!(!a.should_fit_child(),"remote readers must not shrink an alternate screen");
        }
        a.layout.remote_override=Some(false);
        assert!(a.should_fit_child(),"Off restores the normal focused view");
        a.layout.remote_override=None;
        a.typing=true;
        assert!(a.should_fit_child(),"a remote writer fits the client");
        a.typing=false;
        a.wins[0].alternate_screen=false;
        a.wins[0].screen=Some(vt100::Parser::new(8,32,0));
        assert!(!a.should_fit_child(),"remote read only must not grow the local PTY either");
        a.page=Page::Help(0);
        term.draw(|f|{draw(f,&mut a);})?;
        assert_eq!(a.snapshot_request(),None);
        let hit=a.buttons.iter().find(|(_,c)|*c==Click::RemoteMode).unwrap().0;
        assert_eq!(hit.y,23);
        for expected in [Some(true),Some(false),None]{
            click(&mut a,Path::new("unused"),Click::RemoteMode)?;
            assert_eq!(a.layout.remote_override,expected);
        }
        Ok(())
    }
    #[test]
    fn pending_fit_hint_tracks_the_measured_frame_without_hiding_replies() -> Result<()> {
        for width in [52,96,270]{
            let mut a=test_app();
            let mut term=Terminal::new(TestBackend::new(width,32))?;
            a.wins[0].screen=Some(vt100::Parser::new(10,38,0));
            a.layout.fit_pending=Some("test".into());
            let last=|term:&Terminal<TestBackend>|(0..width).map(|x|term.backend().buffer()[(x,31)].symbol()).collect::<String>();
            for page in [Page::Home,Page::Conversation]{
                a.page=page;
                a.folded=width<72;
                term.draw(|f|{draw(f,&mut a);})?;
                let footer=last(&term);
                assert!(footer.contains("Resize pending") && footer.contains("Ctrl+]"),"{footer}");
                a.note="Reply: test".into();
                term.draw(|f|{draw(f,&mut a);})?;
                assert!(last(&term).contains("Reply: test"));
                a.note.clear();
            }
            a.wins[0].screen.as_mut().unwrap().set_size(a.viewport.height,a.viewport.width);
            term.draw(|f|{draw(f,&mut a);})?;
            assert!(!last(&term).contains("Resize pending"));
        }
        Ok(())
    }
    #[test]
    fn release_hint_has_its_own_hitbox_and_never_overlaps_a_reply() -> Result<()> {
        for width in [24,48,52,64,120]{
            let mut a=test_app();
            a.typing=true;
            a.page=Page::Conversation;
            let mut term=Terminal::new(TestBackend::new(width,24))?;
            for note in ["","Reply: saved","Receiving: enabled"]{
                a.note=note.into();
                term.draw(|f|{draw(f,&mut a);})?;
                let hit=a.buttons.iter().find(|(_,c)|*c==Click::ReadOnly).map(|(r,_)|*r);
                let row=(0..width).map(|x|term.backend().buffer()[(x,23)].symbol()).collect::<String>();
                assert_eq!(hit.is_some(),row.contains("Ctrl+]"),"{width}: {row}");
                if let Some(r)=hit {
                    assert_eq!(r.y,23);
                    assert!(row[r.x as usize..r.right() as usize].contains("Ctrl+]"));
                    assert!(a.buttons.iter().all(|(other,c)|*c==Click::ReadOnly || !r.intersects(*other)));
                }
            }
        }
        Ok(())
    }
    #[cfg(windows)]
    #[test]
    fn remote_writer_releases_geometry_for_an_already_open_local_view() -> Result<()> {
        use std::{fs,process::{Child,Command}};
        struct Fixture(Child,PathBuf);
        impl Drop for Fixture {
            fn drop(&mut self){
                let _=self.0.kill();
                let _=self.0.wait();
                let _=fs::remove_dir_all(&self.1);
            }
        }
        let state=std::env::temp_dir().join(format!("maid-remote-fit-{}-{}",std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
        fs::create_dir(&state)?;
        let _guard=Fixture(Command::new(std::env::current_exe()?)
            .args(["--exact","host::tests::serve_fixture","--nocapture"])
            .env("MAID_TEST_PIPE_STATE",&state).spawn()?,state.clone());
        let mut local=test_app();
        let mut remote=test_app();
        let start=Instant::now();
        local.host=loop{
            match Host::negotiated_existing(&state){
                Ok(h)=>break h,
                Err(e) if start.elapsed()>Duration::from_secs(10)=>return Err(e),
                Err(_)=>std::thread::sleep(Duration::from_millis(20)),
            }
        };
        remote.host=Host::negotiated_existing(&state)?;
        let id=local.host.create(&state,"shell",false,68,234)?.id;
        let db=Path::new("unused");
        let sync=|a:&mut App|->Result<()>{
            let s=a.host.snapshot(&id,0)?;
            apply(a,db,Update::Screen(id.clone(),0,s))
        };
        for a in [&mut local,&mut remote]{
            a.page=Page::Conversation;
            a.wins[0].id=id.clone();
            sync(a)?;
        }
        remote.layout.remote_detected=true;
        let mut large=Terminal::new(TestBackend::new(270,72))?;
        let mut small=Terminal::new(TestBackend::new(52,46))?;
        large.draw(|f|{draw(f,&mut local);})?;
        small.draw(|f|{draw(f,&mut remote);})?;
        assert_eq!(local.wins[0].size,(68,234));
        assert_eq!(remote.wins[0].size,(40,50));
        let mut desktop=ViewSync::default();
        let mut phone=ViewSync::default();
        let base=Instant::now();
        let at=|ms|base+Duration::from_millis(ms);
        desktop.update(&mut local,true,at(0));
        phone.update(&mut remote,true,at(0));
        phone.update(&mut remote,true,at(160));
        assert!(phone.owner.is_none());
        let start_typing=remote.buttons.iter().find(|(_,c)|*c==Click::StartTyping).unwrap().1;
        local.enable_typing(0)?;
        let denied=click(&mut remote,db,start_typing).unwrap_err();
        assert!(denied.to_string().contains("F6") && !remote.typing);
        small.draw(|f|{draw(f,&mut remote);})?;
        let take=remote.buttons.iter().find(|(_,c)|*c==Click::TakeInput).unwrap().1;
        local.release_input()?;
        local.enable_typing(0)?;
        assert!(click(&mut remote,db,take).is_err(),"stale offer must not transfer input");
        assert!(click(&mut remote,db,start_typing).is_err());
        click(&mut remote,db,take)?;
        assert!(local.host.input(&id,b"x").is_err());
        assert!(local.host.release(&id).is_err());
        assert!(local.check_input() && !local.typing);
        assert!(remote.host.input_owner(&id)?["mine"]==true);
        assert!(local.enable_typing(0).is_err());
        key(&mut local,KeyEvent::new(K::F(6),Mod::NONE),db,10)?;
        assert!(local.typing && remote.check_input() && !remote.typing);
        local.release_input()?;
        click(&mut remote,db,start_typing)?;
        assert!(remote.typing);
        phone.update(&mut remote,true,at(180));
        phone.update(&mut remote,true,at(350));
        assert_eq!(phone.owner.as_ref(),Some(&id));
        sync(&mut local)?;
        assert_eq!(local.wins[0].screen.as_ref().unwrap().screen().size(),(40,50));
        assert!(desktop.update(&mut local,true,at(400)));
        assert_eq!(local.layout.fit_pending.as_ref(),Some(&id));
        assert!(local.host.acquire(&id).is_err(),"the desktop cannot steal typing");
        small.draw(|f|{draw(f,&mut remote);})?;
        let release=remote.buttons.iter().find(|(_,c)|*c==Click::ReadOnly).unwrap().1;
        click(&mut remote,db,release)?;
        assert!(!remote.typing && matches!(remote.page,Page::Conversation));
        phone.update(&mut remote,true,at(420));
        assert!(phone.owner.is_none(),"release even on the same page and size");
        assert!(!desktop.update(&mut local,true,at(600)),"retry is rate limited");
        assert!(desktop.update(&mut local,true,at(920)),"no key or focus change required");
        assert!(local.layout.fit_pending.is_none());
        sync(&mut remote)?;
        assert_eq!(remote.wins[0].screen.as_ref().unwrap().screen().size(),(68,234));
        phone.request();
        phone.update(&mut remote,true,at(1200));
        assert!(phone.owner.is_none());
        assert!(local.host.input(&id,b"x").is_err(),"a resize cannot enable typing");
        local.host.close(&id)?;
        Ok(())
    }
    #[test]
    fn compact_switch_round_trip_keeps_target_read_only(){
        for width in [48,64]{
            let mut a=test_app();a.selected=Node::Project(0);
            let mut term=Terminal::new(TestBackend::new(width,24)).unwrap();
            let mut first=None;
            for tree in [true,false]{
                term.draw(|f|{draw(f,&mut a);}).unwrap();
                let r=a.buttons.iter().find(|(_,c)|*c==Click::SwitchPane).unwrap().0;
                assert_eq!(*first.get_or_insert((r.x,r.width)),(r.x,r.width));
                assert_eq!(r.height,if tree{1}else{2});
                assert!(a.buttons.iter().all(|(other,c)|*c==Click::SwitchPane || !r.intersects(*other)));
                let label=(r.x..r.right()).map(|x|term.backend().buffer()[(x,r.y)].symbol()).collect::<String>();
                assert!(label.contains(if tree{"Conversation"}else{"Projects"}));
                click(&mut a,Path::new("unused"),Click::SwitchPane).unwrap();
                assert_eq!(matches!(a.page,Page::Conversation),tree);assert!(!a.typing);
                assert_eq!(a.selected,Node::Window(0));
            }
        }
    }
    #[test]
    fn narrowing_a_scrolled_preview_keeps_wheel_on_the_same_conversation(){
        for width in [48,64] {
            let mut a=test_app();
            let mut term=Terminal::new(TestBackend::new(100,24)).unwrap();
            let mut sidebar=Rect::default();
            term.draw(|f|sidebar=draw(f,&mut a).0).unwrap();
            let old_sidebar_column=sidebar.x+2;
            let mouse=|kind,column,row|event::MouseEvent{kind,column,row,modifiers:Mod::NONE};
            let preview=a.viewport;
            wheel(&mut a,sidebar,mouse(MouseEventKind::ScrollUp,preview.x+1,preview.y+1)).unwrap();
            assert_eq!(a.scroll,3);

            term.backend_mut().resize(width,24);
            term.draw(|f|sidebar=draw(f,&mut a).0).unwrap();
            assert!(matches!(a.page,Page::Conversation) && !a.typing);
            assert!(sidebar.is_empty());
            assert_eq!(a.viewport.width,width-2);
            let row=a.viewport.y+1;
            wheel(&mut a,sidebar,mouse(MouseEventKind::ScrollUp,old_sidebar_column,row)).unwrap();
            assert_eq!((a.selected,a.scroll),(Node::Window(0),6));
            wheel(&mut a,sidebar,mouse(MouseEventKind::ScrollDown,old_sidebar_column,row)).unwrap();
            assert_eq!(a.scroll,3);

            let db=Path::new("unused");
            click(&mut a,db,Click::SwitchPane).unwrap();
            term.draw(|f|sidebar=draw(f,&mut a).0).unwrap();
            assert!(matches!(a.page,Page::Home) && a.viewport.is_empty());
            assert!(!sidebar.is_empty());
            click(&mut a,db,Click::SwitchPane).unwrap();
            assert!(matches!(a.page,Page::Conversation) && !a.typing);
            assert_eq!((a.selected,a.scroll),(Node::Window(0),3));
        }
    }
    #[test]
    fn remote_reflow_same_size_needs_one_full_repaint() -> Result<()> {
        let mut a=test_app();
        let mut term=Terminal::new(TestBackend::new(96,24))?;
        let mut drawn=ratatui::layout::Size::default();
        let mut hit=(Rect::default(),Vec::new());
        refresh_layout(&mut term,&mut a,&mut drawn,&mut hit,true)?;
        let expected=term.backend().buffer().clone();
        ratatui::backend::Backend::clear(term.backend_mut())?;
        refresh_layout(&mut term,&mut a,&mut drawn,&mut hit,true)?;
        assert_ne!(term.backend().buffer(),&expected);
        let mut repaint=Repaint::default();
        let t=Instant::now();
        repaint.resize(t);
        repaint.resize(t+Duration::from_millis(150));
        assert!(!repaint.due(t+Duration::from_millis(210)));
        assert!(repaint.due(t+Duration::from_millis(351)));
        assert!(!repaint.due(t+Duration::from_secs(1)));
        term.clear()?;
        refresh_layout(&mut term,&mut a,&mut drawn,&mut hit,true)?;
        assert_eq!(term.backend().buffer(),&expected);
        let ctrl_l=KeyEvent::new(K::Char('l'),Mod::CONTROL);
        assert!(redraw_key(&a,&ctrl_l));
        a.page=Page::Conversation;
        assert!(redraw_key(&a,&ctrl_l));
        a.typing=true;
        assert!(!redraw_key(&a,&ctrl_l));
        Ok(())
    }

    #[test]
    fn idle_size_changes_redraw_preview_and_read_only_conversation() -> Result<()> {
        for page in [Page::Home, Page::Conversation] {
            let mut a = test_app();
            a.page = page;
            a.host.view_resize = true;
            let mut parser = vt100::Parser::new(12, 38, 0);
            parser.process(b"resize-marker");
            a.wins[0].screen = Some(parser);
            let mut term = Terminal::new(TestBackend::new(96, 24))?;
            let mut drawn = ratatui::layout::Size::default();
            let mut hit = (Rect::default(), Vec::new());
            refresh_layout(&mut term, &mut a, &mut drawn, &mut hit, true)?;
            let original = a.viewport;
            let preview = matches!(a.page, Page::Home);
            for (width, height) in [(160, 42), (96, 24), (64, 20), (160, 42), (96, 24)] {
                term.backend_mut().resize(width, height);
                // No input events, host updates, or dirty flag are supplied.
                refresh_layout(&mut term, &mut a, &mut drawn, &mut hit, false)?;
                assert_eq!((drawn.width, drawn.height), (width, height));
                assert_eq!(a.compact, width < 72);
                assert_eq!(hit.0.is_empty(), !preview && width < 72);
                assert_eq!(matches!(a.page, Page::Home), preview);
                assert!(!a.typing);
                if preview && width < 72 {
                    assert!(a.viewport.is_empty());
                } else {
                    assert_eq!(a.viewport.right(), width - 1);
                    assert_eq!(a.viewport.bottom(), height - 2);
                    assert_eq!(a.wins[0].size, (a.viewport.height, a.viewport.width));
                    let line = (a.viewport.left()..a.viewport.right())
                        .map(|x| term.backend().buffer()[(x, a.viewport.top())].symbol())
                        .collect::<String>();
                    assert!(line.contains("resize-marker"), "{width}x{height}: {line}");
                }
                if width == 96 { assert_eq!(a.viewport, original); }
                if width == 160 && a.wins[0].screen.as_ref().unwrap().screen().size() == (12, 38) {
                    assert!(a.should_fit_child(), "a larger live view can fit its PTY");
                    a.scroll=1;
                    assert!(!a.should_fit_child(), "do not resize while reading history");
                    a.scroll=0;
                    a.wins[0].screen.as_mut().unwrap().set_size(a.viewport.height, a.viewport.width);
                }
                if width < 160 {
                    // With an already expanded grid, shrinking fits locally.
                    assert!(!a.should_fit_child());
                }
            }
        }
        Ok(())
    }

    #[test]
    fn focused_read_only_terminal_grows_without_input_and_preserves_history_when_narrowed(){
        let mut a=test_app();
        a.wins[0].screen=Some(vt100::Parser::new(16,46,0));
        let mut term=Terminal::new(TestBackend::new(48,20)).unwrap();
        term.draw(|f|{draw(f,&mut a);}).unwrap();
        assert!(!a.should_fit_child(),"a hidden preview must not resize a terminal");
        a.page=Page::Conversation;
        term.backend_mut().resize(140,36);
        term.draw(|f|{draw(f,&mut a);}).unwrap();
        assert!(a.viewport.width>46 && a.viewport.height>16);
        assert!(!a.typing && a.should_fit_child());
        a.scroll=3;
        assert!(!a.should_fit_child());
        a.scroll=0;
        a.wins[0].displayed_scroll=3;
        assert!(!a.should_fit_child(),"wait for the live snapshot");
        a.wins[0].displayed_scroll=0;
        a.wins[0].screen=Some(vt100::Parser::new(a.viewport.height,a.viewport.width,0));
        assert!(!a.should_fit_child(),"do not resize a fitting terminal");
        term.backend_mut().resize(48,20);
        term.draw(|f|{draw(f,&mut a);}).unwrap();
        assert!(!a.should_fit_child(),"reflow locally rather than shrink the PTY in read only");
        a.wins[0].alternate_screen=true;
        assert!(a.should_fit_child(),"a full-screen client must reflow after restore");
        a.host.skew=true;
        assert!(a.should_fit_child(),"negotiated fit-view also works during a pending upgrade");
        a.host.view_resize=false;
        assert!(!a.should_fit_child(),"unsupported older hosts keep their geometry");
        a.host.view_resize=true;
        a.wins[0].alternate_screen=false;
        a.typing=true;
        assert!(a.should_fit_child(),"the input owner can shrink the PTY");
    }
    #[test]
    fn shrinking_the_view_keeps_the_live_tail_and_can_scroll_every_clipped_row(){
        for width in [120,64,48]{
            let mut a=test_app();
            a.page=Page::Conversation;
            a.wins[0].alternate_screen=true;
            a.wins[0].max_scroll=0;
            let mut frame=vt100::Parser::new(32,78,0);
            frame.process(b"FIRST\x1b[32;1HLIVE TAIL");
            a.wins[0].screen=Some(frame);
            let mut t=Terminal::new(TestBackend::new(width,24)).unwrap();
            let output=|t:&Terminal<TestBackend>|t.backend().buffer().content.iter().map(|c|c.symbol()).collect::<String>();
            t.draw(|f|{draw(f,&mut a);}).unwrap();
            assert!(output(&t).contains("LIVE TAIL"),"{width} columns hide the live output");
            let wheel_at=|kind|event::MouseEvent{kind,column:a.viewport.x,row:a.viewport.y,modifiers:Mod::NONE};
            let (up,down)=(wheel_at(MouseEventKind::ScrollUp),wheel_at(MouseEventKind::ScrollDown));
            for _ in 0..64{wheel(&mut a,Rect::default(),up).unwrap();}
            assert_eq!(a.scroll,0,"no host history to request");
            assert_eq!(a.pan.offset,a.pan.limit);
            t.draw(|f|{draw(f,&mut a);}).unwrap();
            assert!(output(&t).contains("FIRST"),"{width} columns hide the start of the live frame");
            let top=a.pan.offset;
            wheel(&mut a,Rect::default(),down).unwrap();
            assert_eq!(a.pan.offset,top-3,"first reverse tick must move immediately");
            for _ in 0..64{wheel(&mut a,Rect::default(),down).unwrap();}
            t.draw(|f|{draw(f,&mut a);}).unwrap();
            assert!(a.at_live_edge() && output(&t).contains("LIVE TAIL"));
        }
    }
    #[test]
    fn wheel_moves_from_clipped_rows_to_terminal_history_and_back(){
        let mut a=test_app();
        a.page=Page::Conversation;
        a.viewport=Rect::new(1,2,30,15);
        a.pan.limit=4;
        a.wins[0].max_scroll=10;
        let wheel_at=|kind|event::MouseEvent{kind,column:5,row:3,modifiers:Mod::NONE};
        let (up,down)=(wheel_at(MouseEventKind::ScrollUp),wheel_at(MouseEventKind::ScrollDown));
        wheel(&mut a,Rect::default(),up).unwrap();
        assert_eq!((a.pan.offset,a.scroll),(3,0));
        wheel(&mut a,Rect::default(),up).unwrap();
        assert_eq!((a.pan.offset,a.scroll),(4,2));
        wheel(&mut a,Rect::default(),down).unwrap();
        assert_eq!((a.pan.offset,a.scroll),(3,0));
    }
    #[test]
    fn atomic_gradient_frame_and_other_folder(){
        let mut parser=vt100::Parser::new(4,20,0);
        parser.process(b"\x1b[?2026h\x1b[2J");
        assert!(parser.screen().updating());
        parser.process(b"\x1b[38;2;1;2;3mA\x1b[38;2;4;5;6mB\x1b[?2026l");
        assert!(!parser.screen().updating());
        let mut reader=vt100::Parser::new(4,20,0);
        reader.process(&parser.screen().contents_formatted());
        assert_eq!(reader.screen().cell(0,1).unwrap().fgcolor(),vt100::Color::Rgb(4,5,6));
        let mut a=test_app();
        a.page=Page::Setup(std::env::temp_dir(),0,true);
        click(&mut a,Path::new("unused"),Click::OtherFolder).unwrap();
        assert!(matches!(a.page,Page::SecBrowse(..)));
    }
    #[test]
    fn escape_returns_to_the_tree_even_if_the_input_lease_connection_failed(){
        let mut a=test_app();
        let db=Path::new("unused");
        a.page=Page::Conversation;
        a.typing=true;
        assert!(key(&mut a,KeyEvent::new(K::Esc,Mod::NONE),db,10).is_err());
        assert!(matches!(a.page,Page::Home));
        assert!(!a.typing);
        assert_eq!(a.selected,Node::Window(0));
        assert!(!key(&mut a,KeyEvent::new(K::Char('q'),Mod::NONE),db,10).unwrap());
    }
    #[test]
    fn lost_host_keeps_the_cached_frame_and_never_restores_typing(){
        let mut a=test_app();
        let db=Path::new("unused");
        a.page=Page::Conversation;
        a.typing=true;
        let mut p=vt100::Parser::new(15,50,0);
        p.process(b"cached output");
        a.wins[0].screen=Some(p);
        apply(&mut a,db,Update::HostOffline).unwrap();
        assert!(a.wins[0].output_unavailable && !a.typing);
        assert!(a.wins[0].screen.as_ref().unwrap().screen().contents().contains("cached output"));
        let roster=vec![Info{id:"test".into(),cwd:"alpha".into(),kind:"shell".into(),name:"Shell".into(),secretary:false,alive:true,receive_left:0,policy:Default::default(),starts_new:false,activity:String::new()}];
        apply(&mut a,db,Update::HostRecovered(Host::disconnected_fixture(),roster)).unwrap();
        assert!(a.wins[0].output_unavailable && !a.typing);
        assert!(a.note.contains("before retrying"));
        assert!(matches!(a.page,Page::Conversation));
    }
    #[test]
    fn unavailable_terminal_labels_the_cached_frame_and_blocks_input(){
        let mut a=test_app();
        let db=Path::new("unused");
        a.page=Page::Conversation;
        let frame=||crate::host::Snapshot{data:b"Cached shell output".to_vec(),rows:26,cols:48,
            scroll:0,generation:1,cursor_position:Some((0,19)),hide_cursor:false,
            alternate_screen:false,mouse_mode:false,max_scroll:Some(0)};
        apply(&mut a,db,Update::Screen("test".into(),0,frame())).unwrap();
        apply(&mut a,db,Update::ScreenUnavailable("test".into())).unwrap();
        let mut term=Terminal::new(TestBackend::new(50,30)).unwrap();
        term.draw(|f|{draw(f,&mut a);}).unwrap();
        let row=|y|(0..50).map(|x|term.backend().buffer()[(x,y)].symbol()).collect::<String>();
        assert!(row(0).contains("OUTPUT UNAVAILABLE"));
        assert!((1..29).any(|y|row(y).contains("Cached shell output")));
        key(&mut a,KeyEvent::new(K::Enter,Mod::NONE),db,10).unwrap();
        assert!(!a.typing);
        a.typing=true;
        key(&mut a,KeyEvent::new(K::Char('a'),Mod::NONE),db,10).unwrap();
        apply(&mut a,db,Update::Screen("test".into(),0,frame())).unwrap();
        assert!(!a.wins[0].output_unavailable);
    }
    #[test]
    fn skill_toggle_hit_tracks_badge_and_scroll(){
        for active in [true,false]{
            let mut a=test_app();
            a.page=Page::Skills("docs".into(),String::new(),serde_json::json!({"active":active}),0);
            let mut t=Terminal::new(TestBackend::new(48,14)).unwrap();
            t.draw(|f|{draw(f,&mut a);}).unwrap();
            let r=a.buttons.iter().find(|(_,c)|*c==Click::SkillToggle).unwrap().0;
            let badge=(r.x..r.right()).map(|x|t.backend().buffer()[(x,r.y)].symbol()).collect::<String>();
            assert_eq!(badge,if active{"[ ON ]"}else{"[ OFF ]"});
            if let Page::Skills(_,_,_,y)=&mut a.page{*y=2}
            t.draw(|f|{draw(f,&mut a);}).unwrap();
            assert!(!a.buttons.iter().any(|(_,c)|*c==Click::SkillToggle));
        }
    }
    #[test]
    fn scrolled_folder_click_uses_absolute_row(){
        let mut a=test_app();
        let dir=std::env::current_dir().unwrap();
        let mut rows=vec![dir.clone();30];
        rows[29]=dir.join("src");
        a.page=Page::SecBrowse(dir.clone(),31,rows,dir.clone(),0);
        let mut t=Terminal::new(TestBackend::new(48,14)).unwrap();
        for index in [31,1,0]{
            t.draw(|f|{draw(f,&mut a);}).unwrap();
            let action=a.buttons.iter().find(|(_,c)|*c==Click::BrowseRow(index)).unwrap().1;
            click(&mut a,Path::new("unused"),action).unwrap();
        }
        assert!(matches!(a.page,Page::Setup(ref p,0,false) if *p==valid_dir(&dir).unwrap()));
    }
    #[test]
    fn click_specific_option_after_wrap_does_not_submit(){
        for width in [24,48,120]{
            let mut a=test_app();
            let mut t=Terminal::new(TestBackend::new(width,26)).unwrap();
            a.clients=vec!["shell".into(),"codex".into(),"claude".into(),"agy".into()];
            for page in [Page::Setup("docs".into(),0,false),Page::TransferNew(0,0,false,0),Page::New(0),Page::Send("src".into(),"dst".into(),"draft".into(),1)]{
                a.page=page;
                let send=matches!(a.page,Page::Send(..));
                let expected=if send{Click::Mode(2)}else{Click::Client(3)};
                t.draw(|f|{draw(f,&mut a);}).unwrap();
                let rect=a.buttons.iter().find(|(_,c)|*c==expected).unwrap().0;
                let label=(rect.x..rect.right()).map(|x|t.backend().buffer()[(x,rect.y)].symbol()).collect::<String>();
                assert_eq!(label,if send{"Task + return"}else{"agy"});
                click(&mut a,Path::new("unused"),expected).unwrap();
                if send{assert_eq!(a.delivery_mode,2);assert!(matches!(a.page,Page::Send(_,_,ref msg,4) if msg=="draft"))}
                else{assert!(matches!(a.page,Page::Setup(_,3,true)|Page::TransferNew(_,3,true,_)|Page::New(3)))}
            }
        }
    }
    #[test]
    fn secretary_setup_shows_selected_launch_policy(){
        let mut a=test_app();
        a.clients=["codex","agy","claude","pi"].map(String::from).to_vec();
        for width in [48,120] {
            let mut term=Terminal::new(TestBackend::new(width,24)).unwrap();
            for (i,expected) in ["--sandbox read-only","--mode plan","--permission-mode plan","No client restriction"].iter().enumerate(){
                a.page=Page::Setup("docs".into(),i,true);
                term.draw(|f|{draw(f,&mut a);}).unwrap();
                let screen=term.backend().buffer().content.iter().map(|c|c.symbol()).collect::<String>();
                assert!(screen.contains(*expected),"{screen}");
                assert!(screen.contains("Save") && screen.contains("Cancel"));
            }
        }
    }
    #[test]
    fn compact_forms_wrap_paths_without_repeating_the_selection_marker() {
        for width in [48,64] {
            let mut a=test_app();a.page=Page::Setup("project-folder/long-component/another-folder/another-component/subdirectory/working-directory".into(),0,false);
            let mut term=Terminal::new(TestBackend::new(width,24)).unwrap();
            term.draw(|f|{assert!(draw(f,&mut a).1.is_empty());}).unwrap();
            let rows=a.buttons.iter().filter(|(_,action)|*action==Click::Field(0)).map(|(r,_)|
                (r.x..r.right()).map(|x|term.backend().buffer()[(x,r.y)].symbol()).collect::<String>()).collect::<Vec<_>>();
            assert!(rows.len()>1);assert!(rows[0].starts_with("> "));
            assert!(rows[1..].iter().all(|line|line.starts_with("  ")));
            assert!(rows.iter().any(|line|line.contains("working-directory")));
        }
    }
    #[test]fn enter_fold_unfold_escape_updates_visible_tree_and_terminal_geometry(){
        let mut a=test_app();
        let mut t=Terminal::new(TestBackend::new(100,30)).unwrap();
        for (code,mods,width,sidebar) in [(K::Enter,Mod::NONE,65,true),(K::Char('b'),Mod::CONTROL,98,false),(K::Char('b'),Mod::CONTROL,65,true)]{
            key(&mut a,KeyEvent::new(code,mods),Path::new("unused"),10).unwrap();
            t.draw(|f|{let(_,hits)=draw(f,&mut a);assert_eq!(hits.contains(&Some(Node::Window(0))),sidebar);}).unwrap();
            assert_eq!(a.wins[0].size,(if width==65{25}else{26},width));assert!(!a.typing);assert!(matches!(a.page,Page::Conversation));
        }
        assert!(a.buttons.iter().any(|(_,action)|*action==Click::SendTask));
        click(&mut a,Path::new("unused-nonexistent-test-roles.sqlite3"),Click::SendTask).unwrap();
        t.draw(|f|{draw(f,&mut a);}).unwrap();
        assert!(a.buttons.iter().any(|(_,action)|*action==Click::Submit));
        click(&mut a,Path::new("unused"),Click::Message).unwrap();
        key(&mut a,KeyEvent::new(K::Char('x'),Mod::NONE),Path::new("unused"),10).unwrap();
        assert!(matches!(&a.page,Page::Send(_,_,m,1) if m=="x"));
        assert!(click(&mut a,Path::new("unused"),Click::Submit).is_err());
        key(&mut a,KeyEvent::new(K::Esc,Mod::NONE),Path::new("unused"),10).unwrap();
        a.page=Page::Conversation;
        for color in [true,false]{
            a.color=color;
            for typing in [false,true]{a.typing=typing;t.draw(|f|{draw(f,&mut a);}).unwrap();
                let b=t.backend().buffer();assert_eq!(b[(33,0)].symbol(),"╔");assert_eq!(b[(0,0)].symbol(),"╭");
                let header=(34..99).map(|x|b[(x,0)].symbol()).collect::<String>();assert!(header.contains(if typing{"LIVE · TYPING"}else{"LIVE · READ ONLY"}));
                assert_eq!(b[(33,0)].fg,if !color{Color::Reset}else if typing{Color::Rgb(90,222,143)}else{Color::Rgb(226,183,103)});
                assert_eq!(b[(95,18)].bg,Color::Reset);
            }
            a.typing=false;a.page=Page::Home;t.draw(|f|{draw(f,&mut a);}).unwrap();
            let b=t.backend().buffer();assert_eq!(b[(33,0)].symbol(),"╭");
            assert_eq!(b[(31,18)].bg,if color{SHELL_BG}else{Color::Reset});
            assert_eq!(b[(95,18)].bg,Color::Reset);
            let preview=a.viewport; a.page=Page::Conversation;t.draw(|f|{draw(f,&mut a);}).unwrap();assert_eq!(preview,a.viewport);
            a.page=Page::Conversation;
        }
        key(&mut a,KeyEvent::new(K::Esc,Mod::NONE),Path::new("unused"),10).unwrap();assert!(matches!(a.page,Page::Home));assert_eq!(a.selected,Node::Window(0));
    }
    #[test]
    fn chat_focus_moves_highlight_and_arrow_keys_without_losing_selection(){
        let db=Path::new("unused");
        for color in [true,false] {
            for width in [48,64,100] {
                let mut a=test_app();
                a.color=color;
                let mut term=Terminal::new(TestBackend::new(width,24)).unwrap();
                let footer_text=|t:&Terminal<TestBackend>| (0..width)
                    .map(|x|t.backend().buffer()[(x,23)].symbol()).collect::<String>();
                let mut left=Rect::default();
                term.draw(|f|{left=draw(f,&mut a).0;}).unwrap();
                let y=left.y+3;
                let sidebar=term.backend().buffer();
                let row= &sidebar[(left.x,y)];
                assert_eq!(row.symbol(),">");
                if color{assert_eq!(row.bg,FOCUS_BG);}else{assert!(row.modifier.contains(Modifier::REVERSED));}
                if width>=72{
                    let right_x=left.right()+1;
                    assert_eq!(sidebar[(right_x,0)].fg,if color{PASSIVE_BORDER}else{Color::Reset});
                    assert!(!sidebar[(right_x+2,0)].modifier.contains(Modifier::BOLD));
                }
                let hint=footer_text(&term);
                assert!(hint.contains("↑↓  Select") && hint.contains("Enter  Focus chat"));

                key(&mut a,KeyEvent::new(K::Enter,Mod::NONE),db,10).unwrap();
                term.draw(|f|{draw(f,&mut a);}).unwrap();
                let view=term.backend().buffer();
                let hint=footer_text(&term);
                assert!(hint.contains("Esc  Projects") && hint.contains("↑↓  Scroll"));
                let right_x=if width>=72{left.right()+1}else{0};
                assert_eq!(view[(right_x,0)].symbol(),"╔");
                if width>=72 {
                    let row=&view[(left.x,y)];
                    assert_eq!(row.symbol(),"│");
                    assert_ne!(row.bg,FOCUS_BG);
                    assert!(!row.modifier.intersects(Modifier::REVERSED|Modifier::BOLD));
                }

                for (code,scroll) in [(K::Up,1),(K::PageUp,11),(K::Down,10)]{
                    key(&mut a,KeyEvent::new(code,Mod::NONE),db,10).unwrap();
                    assert_eq!((a.selected,a.scroll),(Node::Window(0),scroll));
                }
                a.typing=true;
                term.draw(|f|{draw(f,&mut a);}).unwrap();
                let hint=footer_text(&term);
                assert!(hint.contains("Ctrl+]  Read only") && hint.contains("↑↓  Client"));
                // The disconnected fixture rejects writes: Up reached the
                // client input path instead of scrolling or moving the tree.
                assert!(key(&mut a,KeyEvent::new(K::Up,Mod::NONE),db,10).is_err());
                assert_eq!((a.selected,a.scroll),(Node::Window(0),10));
                a.typing=false;
                key(&mut a,KeyEvent::new(K::Esc,Mod::NONE),db,10).unwrap();
                term.draw(|f|{draw(f,&mut a);}).unwrap();
                assert_eq!(term.backend().buffer()[(left.x,y)].symbol(),">");
                assert_eq!(a.selected,Node::Window(0));
                key(&mut a,KeyEvent::new(K::Up,Mod::NONE),db,10).unwrap();
                assert_eq!(a.selected,Node::Project(0));
            }
        }
    }

    #[test]
    fn agy_eligibility_hint_is_visible_in_preview_and_focused_chat() -> Result<()> {
        let mut a=test_app();
        let mut terminal=Terminal::new(TestBackend::new(150,24))?;
        for page in [Page::Home,Page::Conversation] {
            a.page=page;
            for (status,hint,label) in [
                ("queued","agy_eligibility_failed","Queued: AGY eligibility check failed"),
                ("sent","agy_eligibility_failed","No receipt: AGY eligibility check failed"),
                ("sent","agy_theme_setup","Choose a color scheme in AGY"),
                ("sent","agy_data_consent","Review the data consent prompt"),
                ("sent","update_available","Check the Codex update menu"),
                ("queued","provider_certificate","certificate verification error"),
            ] {
                a.envelopes=vec![serde_json::json!({"task_id":"fixture","to":"test",
                    "status":status,"target_hint":hint})];
                terminal.draw(|f|{draw(f,&mut a);})?;
                let text=terminal.backend().buffer().content.iter().map(|c|c.symbol()).collect::<String>();
                assert!(text.contains(label),"{status} {hint}: {}",text.split_whitespace().collect::<Vec<_>>().join(" "));
                assert!(!text.contains("Awaiting receipt"));
            }
        }
        Ok(())
    }

    #[test]
    fn focused_terminal_keeps_cells_and_geometry_through_mode_and_status_changes(){
        use ratatui::buffer::Cell;
        for (width,height) in [(48,24),(64,24),(100,30)] {
            let mut a=test_app();
            a.page=Page::Conversation;
            let mut t=Terminal::new(TestBackend::new(width,height)).unwrap();
            t.draw(|f|{draw(f,&mut a);}).unwrap();
            let viewport=a.viewport;
            let (rows,cols)=a.wins[0].size;
            let sample=(1..=rows).map(|y|format!("\x1b[{y};1H\x1b[38;2;13;186;200m? {y} ?")).collect::<String>();
            let mut p=vt100::Parser::new(rows,cols,0);
            p.process(sample.as_bytes());
            a.wins[0].screen=Some(p);
            a.wins[0].cursor_position=Some((rows-2,4));
            a.wins[0].hide_cursor=false;
            a.wins[0].displayed_scroll=12;
            a.scroll=12;
            let cells=|t:&Terminal<TestBackend>|->Vec<Cell>{
                (viewport.y..viewport.bottom()).flat_map(|y|
                    (viewport.x..viewport.right()).map(move |x|t.backend().buffer()[(x,y)].clone())
                ).collect()
            };
            t.draw(|f|{draw(f,&mut a);}).unwrap();
            let before=cells(&t);
            assert_eq!(before[0].symbol(),"?");
            assert_eq!(before[0].fg,Color::Rgb(13,186,200));
            a.envelopes=vec![serde_json::json!({"to":"test","status":"queued","target_hint":"input_held"})];
            a.wins[0].receive_left=3;
            a.note="Synthetic notice".into();
            a.typing=true;
            t.draw(|f|{draw(f,&mut a);}).unwrap();
            assert_eq!(a.viewport,viewport);
            assert_eq!(cells(&t),before);
            assert_eq!(a.scroll,12);
            a.typing=false;
            a.wins[0].receive_left=0;
            key(&mut a,KeyEvent::new(K::Char(']'),Mod::CONTROL),Path::new("unused"),10).unwrap();
            assert!(!a.typing);
            t.draw(|f|{draw(f,&mut a);}).unwrap();
            assert_eq!(a.viewport,viewport);
            assert_eq!(cells(&t),before);
            assert_eq!(a.scroll,12);
        }
    }
    #[test]fn recommended_folder_round_trip_and_custom_wrap(){
        let index=Path::new("demo/projects.json");let first=recommended_dir(index);
        let docs=PathBuf::from("Secretary notes");
        let mut opts=secretary_choices(index,&docs);let mut dir=first.clone();
        assert_eq!(opts.len(),2);cycle_folder(&mut opts,&mut dir,K::Right);assert_eq!(dir,docs);
        cycle_folder(&mut opts,&mut dir,K::Left);assert_eq!(dir,first);
        dir=PathBuf::from("Custom");cycle_folder(&mut opts,&mut dir,K::Char(' '));assert_eq!(dir,first);
        cycle_folder(&mut opts,&mut dir,K::Left);assert_eq!(dir,PathBuf::from("Custom"));assert_eq!(opts.len(),3);
    }
    #[test]
    fn short_help_reaches_last_line_without_scrolling_the_conversation() {
        let mut a=test_app();
        let db=Path::new("unused");
        let mut t=Terminal::new(TestBackend::new(48,12)).unwrap();
        a.scroll=7;
        for code in [K::Char('?'),K::End] {
            key(&mut a,KeyEvent::new(code,Mod::NONE),db,6).unwrap();
            t.draw(|f|{draw(f,&mut a);}).unwrap();
        }
        let body=t.backend().buffer().content.iter().map(|c|c.symbol()).collect::<String>();
        assert!(body.contains("home.") && body.contains("Scroll"));
        assert!(matches!(a.page,Page::Help(n) if n>0 && n<u16::MAX));
        key(&mut a,KeyEvent::new(K::Esc,Mod::NONE),db,6).unwrap();
        assert!(matches!(a.page,Page::Home));
        assert_eq!(a.scroll,7);
    }
    #[test]
    fn move_role_only_offers_close_after_commit_and_cancel_keeps_source()->Result<()>{
        let db=std::env::temp_dir().join(format!("move-role-{}.db",crate::test_run_id()));
        let mut a=test_app();
        let mut target=test_app().wins.remove(0);
        target.id="destination".into();
        a.wins.push(target);
        let fields=["Planner".into(),"Review".into(),"Pending".into()];
        let empty=Default::default();
        ledger::edit_fields(&db,"test",&empty,&fields)?;
        ledger::edit_fields(&db,"destination",&empty,&fields)?;
        click(&mut a,&db,Click::Transfer)?;
        click(&mut a,&db,Click::AfterMove(true))?;
        assert!(click(&mut a,&db,Click::Submit).is_err());
        assert!(matches!(a.page,Page::Transfer(_)));
        assert_eq!(ledger::snapshot(&db,"test")?,fields);
        ledger::edit_fields(&db,"destination",&fields,&empty)?;
        click(&mut a,&db,Click::Submit)?;
        assert!(matches!(&a.page,Page::ConfirmX(_,false,ConfirmTarget::Conversation(id)) if id=="test"));
        click(&mut a,&db,Click::Cancel)?;
        assert!(a.wins[0].managed_live() && a.wins[1].managed_live());
        assert_eq!(ledger::snapshot(&db,"test")?,empty);
        assert_eq!(ledger::snapshot(&db,"destination")?,fields);
        std::fs::remove_file(db)?;
        Ok(())
    }
    #[test]
    fn old_chat_close_is_opt_in_and_bound_to_source(){
        let mut a=test_app();
        let db=Path::new("unused");
        a.navigate(Node::Window(0));
        a.page=Page::Transfer(0);
        assert!(!confirm_old_chat(&mut a,0));
        click(&mut a,db,Click::AfterMove(true)).unwrap();
        click(&mut a,db,Click::NewTarget).unwrap();
        assert!(a.close_source);
        key(&mut a,KeyEvent::new(K::Char('c'),Mod::NONE),db,1).unwrap();
        assert!(!a.close_source);
        click(&mut a,db,Click::AfterMove(true)).unwrap();
        assert!(confirm_old_chat(&mut a,0));
        assert!(matches!(&a.page,Page::ConfirmX(_,false,ConfirmTarget::Conversation(id)) if id==&a.wins[0].id));
        assert!(!a.close_source);
    }
    #[test]
    fn new_transfer_target_returns_to_previous_choice() {
        let mut a=test_app();
        let db=Path::new("unused");
        a.navigate(Node::Window(0));
        a.page=Page::Transfer(2);
        click(&mut a,db,Click::NewTarget).unwrap();
        assert!(matches!(a.page,Page::TransferNew(..)));
        click(&mut a,db,Click::Cancel).unwrap();
        assert!(matches!(a.page,Page::Transfer(2)));
        key(&mut a,KeyEvent::new(K::Esc,Mod::NONE),db,1).unwrap();
        assert!(matches!(a.page,Page::Home));
    }
    #[test]fn footer_is_one_styled_row_at_every_width(){
        for width in [24,36,80,120]{let mut t=Terminal::new(TestBackend::new(width,12)).unwrap();
            t.draw(|f|footer(f,panes(f.area(),false,None).2,actions(&Page::Setup(PathBuf::new(),0,false),Node::Secretary,false,false,false),true)).unwrap();
            let b=t.backend().buffer();let row=(0..width).map(|x|b[(x,11)].symbol()).collect::<String>();
            assert!(row.starts_with(" Enter  Browse"));assert_eq!(b[(0,10)].bg,Color::Reset);assert_ne!(b[(1,11)].bg,b[(8,11)].bg);
            assert_eq!(b[(width-1,11)].bg,Color::Rgb(27,37,44));}}
    #[test]fn split_keeps_centered_composer_rules_on_one_row(){
        let mut p=vt100::Parser::new(4,28,0);
        p.process(format!("        answer\r\n        {}\r\n        prompt\r\n        {}","─".repeat(18),"─".repeat(18)).as_bytes());
        let mut t=Terminal::new(TestBackend::new(10,4)).unwrap();
        t.draw(|f|grid(f,f.area(),p.screen(),true,false)).unwrap();
        let rows=t.backend().buffer().content.chunks(10).map(|row|row.iter().map(|c|c.symbol()).collect::<String>()).collect::<Vec<_>>();
        assert_eq!(rows,["answer    ","──────────","prompt    ","──────────"]);
    }
    #[test]fn narrower_reader_keeps_both_halves_of_line(){
        let mut p=vt100::Parser::new(3,14,2);p.process(b"ABCDEFGHIJKLMN");
        let mut t=Terminal::new(TestBackend::new(7,3)).unwrap();
        t.draw(|f|grid(f,f.area(),p.screen(),true,false)).unwrap();let b=t.backend().buffer();
        assert_eq!(b[(0,0)].symbol(),"A");assert_eq!(b[(6,0)].symbol(),"G");assert_eq!(b[(0,1)].symbol(),"H");assert_eq!(b[(6,1)].symbol(),"N");
    }
    #[test]
    fn one_column_reader_preserves_border_and_line_count() {
        let mut p = vt100::Parser::new(3, 10, 0);
        p.process("中A".as_bytes());
        let mut t = Terminal::new(TestBackend::new(3, 3)).unwrap();
        t.draw(|f| {
            for y in 0..3 { f.buffer_mut()[(2,y)].set_symbol("|"); }
            grid(f, Rect::new(1,0,1,3), p.screen(), true, false);
        }).unwrap();
        let b = t.backend().buffer();
        assert_eq!(b[(1,0)].symbol(), "?");
        assert_eq!(b[(1,1)].symbol(), "A");
        for y in 0..3 { assert_eq!(b[(2,y)].symbol(), "|"); }
    }
    #[test]fn narrow_reader_ignores_terminal_padding(){let mut p=vt100::Parser::new(3,24,0);p.process(b"\x1b[48;2;41;41;41mhello                  \x1b[0m\r\nnext");let mut t=Terminal::new(TestBackend::new(8,3)).unwrap();t.draw(|f|grid(f,f.area(),p.screen(),true,false)).unwrap();let b=t.backend().buffer();assert_eq!(b[(0,0)].symbol(),"h");assert_eq!(b[(0,1)].symbol(),"n");assert_eq!(b[(7,0)].bg,Color::Reset);}
    #[test]fn closed_secretary_shows_no_cached_terminal_or_live_actions(){
        let mut a=test_app();a.selected=Node::Secretary;
        a.wins[0].secretary=true;a.wins[0].alive=false;
        let mut p=vt100::Parser::new(24,80,0);p.process(b"old terminal frame");a.wins[0].screen=Some(p);
        let mut t=Terminal::new(TestBackend::new(100,24)).unwrap();
        t.draw(|f|{draw(f,&mut a);}).unwrap();
        let content=t.backend().buffer().content.iter().map(|c|c.symbol()).collect::<String>();
        assert!(content.contains("Secretary is not running."));
        assert!(!content.contains("old terminal frame"));
        assert!(!content.contains("[Send task]"));assert!(!content.contains("[Close]"));
        key(&mut a,KeyEvent::new(K::Enter,Mod::NONE),Path::new("unused"),1).unwrap();
        assert!(matches!(a.page,Page::Setup(..)));
    }
    #[test]
    fn forms_reserve_action_band_under_short_and_wide_content() {
        for (width,height) in [(120,32),(80,24),(46,12)] {
            for color in [true,false] {
                let mut a=test_app();a.color=color;a.clients=vec!["shell".into(),"codex".into()];
                for (page,verb) in [(Page::Send("a".into(),"b".into(),"long ".repeat(2000),1),"Send"),
                    (Page::Setup("docs".into(),0,false),"Save"),(Page::New(0),"Start"),
                    (Page::Edit(["role".into(),"task".repeat(100),"note".into()],1),"Save"),
                    (Page::Transfer(0),"Transfer"),(Page::TransferNew(0,0,true,0),"Transfer"),(Page::SecPath("docs".into(),Default::default(),0),"Use path")] {
                    a.page=page;let mut t=Terminal::new(TestBackend::new(width,height)).unwrap();
                    t.draw(|f|{draw(f,&mut a);}).unwrap();
                    let buttons=&a.buttons;
                    let submit=buttons.iter().find(|b|b.1==Click::Submit).unwrap().0;
                    let cancel=buttons.iter().find(|b|b.1==Click::Cancel).unwrap().0;
                    assert_eq!(submit.y,cancel.y);assert!(submit.right()<cancel.left());assert_eq!(submit.y,height-3);
                    let buf=t.backend().buffer();
                    let label=(submit.x..submit.right()).map(|x|buf[(x,submit.y)].symbol()).collect::<String>();
                    assert!(label.contains(verb));assert_eq!(buf[(submit.x,submit.y-1)].symbol(),"─");
                    for (rect,action) in buttons {if !matches!(action,Click::Cancel|Click::Submit){assert!(rect.bottom()<submit.y);}}
                }
            }
        }
    }
    #[test]
    fn show_numbers_only_for_ambiguous_project_labels() {
        let mut a = test_app();
        a.wins[0].name="codex #8".into();
        a.wins[0].role="Reviewer".into();
        assert_eq!(a.caption(&a.wins[0]),"codex [Reviewer]");
        let mut other=test_app().wins.remove(0);
        other.name="codex #3".into();
        other.id="second".into();
        a.wins.push(other);
        assert_eq!(a.caption(&a.wins[1]),"codex");
        a.wins[1].role="Reviewer".into();
        assert_eq!(a.caption(&a.wins[0]),"codex #8 [Reviewer]");
        a.wins[1].visible=false;
        assert_eq!(a.caption(&a.wins[0]),"codex [Reviewer]");
    }

    #[test]
    fn saved_role_appears_in_sidebar_project_summary_and_both_target_selectors() -> Result<()> {
        let scratch = std::env::temp_dir().join(format!("maid-role-badges-{}", std::process::id()));
        std::fs::create_dir(&scratch)?;
        let db = scratch.join("roles.sqlite3");
        let mut a = test_app();
        a.projects.push(("beta".into(), "beta".into()));
        apply(&mut a, &db, Update::List(vec![Info {
            id: "target".into(), name: "shell #2".into(), cwd: "beta".into(),
            kind: "shell".into(), secretary: false, alive: true, receive_left:0,policy:Default::default(),starts_new:false,activity:String::new(),
        }]))?;
        let draw_view = |a: &mut App, page, node, width, fold| {
            a.page=page; a.selected=node; a.folded=fold;
            let mut term=Terminal::new(TestBackend::new(width,24)).unwrap();
            term.draw(|f| {draw(f,a);}).unwrap();
            term.backend().buffer().clone()
        };
        let texts = |buf: &ratatui::buffer::Buffer, left: u16, right: u16| -> Vec<String> {
            (0..24).map(|y|(left..right).map(|x|buf[(x,y)].symbol()).collect()).collect()
        };
        for role in ["", "Tester", ""] {
            if role != a.wins[1].role {
                a.navigate(Node::Window(1)); a.page=Page::Home;
                key(&mut a, KeyEvent::new(K::Char('e'),Mod::ALT), &db,1)?;
                let Page::Edit(fields,_) = &mut a.page else { panic!("expected role editor") };
                fields[0]=role.into();
                click(&mut a,&db,Click::Submit)?;
                assert_eq!(ledger::role(&db,"target")?,role);
            }
            let label=if role.is_empty() {"shell"} else {"shell [Tester]"};
            for width in [48,64,80,120] {
                let sidebar=draw_view(&mut a,Page::Home,Node::Window(1),width,false);
                let left_width=if width<72 {width} else {panes(Rect::new(0,0,width,24),false,None).0.width};
                let lines=texts(&sidebar,1,left_width-1);
                let line=lines.iter().find(|l|l.contains("shell") && !l.contains("#2")).unwrap();
                assert!(line.contains(label),"{width}: {line}");
                assert_eq!(line.contains("[Tester]"),!role.is_empty());
                for (page,node) in [
                    (Page::Home,Node::Project(1)),
                    (Page::Send("test".into(),"target".into(),String::new(),0),Node::Window(0)),
                    (Page::Transfer(0),Node::Window(0)),
                ] {
                    let is_project=matches!(page,Page::Home);
                    let body=draw_view(&mut a,page,node,width,is_project);
                    let left=if width<72 {0} else {left_width};
                    let lines=texts(&body,left+1,width-1);
                    let line=lines.iter().find(|l|l.contains("shell") && !l.contains("#2")).unwrap();
                    assert!(line.contains(label),"{width}: {line}");
                    assert_eq!(line.contains("[Tester]"),!role.is_empty());
                    assert!(!line.contains("unassigned"));
                    assert!(if is_project {line.contains("running")} else {line.contains("beta / ")});
                }
            }
        }
        std::fs::remove_file(db)?;
        std::fs::remove_dir(scratch)?;
        Ok(())
    }

    #[test]
    fn role_labels_fit_unicode_and_keep_window_number_on_short_rows() {
        let role="独立审核与部署体验";
        let name="很长的交互会话名称 #42";
        for color in [true,false] {
            for cols in 0..=64 {
                for project in [None, Some("跨团队共同维护项目")] {
                    let line=conversation_label(name,role,project,cols,color);
                    assert!(line.width()<=cols,"{cols}: {line}");
                    if cols>=18 {assert!(line.to_string().contains("#42"),"{cols}: {line}");}
                    assert_eq!(line.to_string().contains('['),line.to_string().contains(']'));
                }
            }
            let clipped=conversation_label(name,role,None,18,color);
            assert!(clipped.to_string().contains("[独"));
            assert_eq!(clipped.spans.last().unwrap().style.fg,
                if color {Some(Color::Rgb(167,209,218))} else {None});
        }
    }

    #[test]
    fn quick_fill_then_cancel_never_dispatches_and_shares_one_row(){
        let mut a=test_app();a.original=["role".into(),"检查缓存".into(),"交接".into()];
        a.page=Page::Send("a".into(),"b".into(),"draft".into(),1);
        let mut t=Terminal::new(TestBackend::new(80,24)).unwrap();t.draw(|f|{draw(f,&mut a);}).unwrap();
        let hit=|action|a.buttons.iter().find(|b|b.1==action).unwrap().0;
        assert_eq!(hit(Click::ImportTask).y,hit(Click::ImportNote).y);assert!(hit(Click::ImportTask).right()<hit(Click::ImportNote).x);
        click(&mut a,Path::new("unused"),Click::ImportTask).unwrap();
        assert!(matches!(&a.page,Page::Send(_,_,s,1) if s=="检查缓存"));
        click(&mut a,Path::new("unused"),Click::Cancel).unwrap();assert!(matches!(a.page,Page::Home));
    }
    #[test]
    fn keyboard_cancel_discards_every_form_even_after_stray_text() {
        for page in [Page::Send("source".into(),"target".into(),"draft".into(),0),Page::Edit(Default::default(),0),
            Page::New(0),Page::Setup("sample".into(),0,false),Page::Transfer(0)] {
            let mut a=test_app();a.page=page;
            for k in [K::BackTab,K::Char('x')] {key(&mut a,KeyEvent::new(k,Mod::NONE),Path::new("unused"),1).unwrap();}
            assert!(a.cancel_focus);
            key(&mut a,KeyEvent::new(K::Enter,Mod::NONE),Path::new("unused"),1).unwrap();
            assert!(matches!(a.page,Page::Home));
        }
    }
    #[test]
    fn narrow_quick_fill_note_stays_visible_and_clickable() {
        let mut a=test_app();a.original[2]="handoff sample".into();
        a.page=Page::Send("a".into(),"b".into(),"draft".into(),3);
        let mut t=Terminal::new(TestBackend::new(20,8)).unwrap();
        t.draw(|f|{draw(f,&mut a);}).unwrap();
        let rect=a.buttons.iter().find(|v|v.1==Click::ImportNote).unwrap().0;
        let visible=(rect.x..rect.right()).map(|x|t.backend().buffer()[(x,rect.y)].symbol()).collect::<String>();
        assert!(visible.contains("Handoff"));
        click(&mut a,Path::new("unused"),Click::ImportNote).unwrap();
        assert!(matches!(&a.page,Page::Send(_,_,s,1) if s=="handoff sample"));
    }
    #[test]
    fn form_keys_and_paste_edit_at_grapheme_boundaries(){
        for page in [Page::Send("a".into(),"b".into(),String::new(),1),
            Page::Edit(Default::default(),2), Page::SecPath(String::new(),Default::default(),0)] {
            let mut a=test_app();a.page=page;
            let press=|a:&mut App,code|{key(a,KeyEvent::new(code,Mod::NONE),Path::new("unused"),1).unwrap();};
            paste_draft(&mut a,"中e\u{301}文");
            press(&mut a,K::Home);press(&mut a,K::Right);press(&mut a,K::Delete);
            paste_draft(&mut a,"试");press(&mut a,K::End);press(&mut a,K::Left);
            press(&mut a,K::Backspace);press(&mut a,K::Char('字'));
            assert_eq!(text_field(&mut a.page).unwrap().0,"中字文");
        }
    }
    #[test]
    fn form_hardware_cursor_tracks_wide_text_and_wrapped_fields(){
        for page in [Page::Send("a".into(),"b".into(),String::new(),1),
            Page::Edit(Default::default(),1), Page::SecPath(String::new(),Default::default(),0)] {
            let mut a=test_app();a.page=page;
            let mut t=Terminal::new(TestBackend::new(48,24)).unwrap();
            paste_draft(&mut a,&format!("中{}","x".repeat(180)));
            key(&mut a,KeyEvent::new(K::Home,Mod::NONE),Path::new("unused"),1).unwrap();
            t.draw(|f|{draw(f,&mut a);}).unwrap();
            let home=t.get_cursor_position().unwrap();
            assert_eq!(t.backend().buffer()[home].symbol(),"中");
            key(&mut a,KeyEvent::new(K::Right,Mod::NONE),Path::new("unused"),1).unwrap();
            t.draw(|f|{draw(f,&mut a);}).unwrap();
            let next=t.get_cursor_position().unwrap();
            assert_eq!((next.x,next.y),(home.x+2,home.y));
            assert_eq!(t.backend().buffer()[next].symbol(),"x");
        }
    }
    #[test]
    fn eight_row_send_form_keeps_typed_tail_visible() {
        let mut a=test_app();
        a.page=Page::Send("a".into(),"b".into(),format!("{} END","word ".repeat(80)),1);
        let mut t=Terminal::new(TestBackend::new(46,8)).unwrap();
        t.draw(|f|{draw(f,&mut a);}).unwrap();
        let text=t.backend().buffer().content.iter().map(|c|c.symbol()).collect::<String>();
        assert!(text.contains("END"),"typed tail hidden: {text}");
        assert!(text.contains("[ Send ]"));assert!(text.contains("[ Cancel ]"));
    }
    #[test]
    fn windows_paste_cannot_review_submit_or_switch_fields()->Result<()>{
        let press=|code|Event::Key(KeyEvent::new(code,Mod::NONE));
        let enter=press(K::Enter);
        let lf=Event::Key(KeyEvent::new(K::Enter,Mod::CONTROL));
        let mut events=[enter.clone(),lf.clone(),enter.clone(),lf,press(K::Tab),press(K::Char('尾')),enter.clone(),press(K::Left)].into_iter();
        let mut pending=None;
        let Event::Paste(text)=collect_paste(press(K::Char('首')),&mut pending,|_|Ok(events.next()))? else{panic!()};
        assert_eq!(pending,Some(press(K::Left)));
        let mut a=test_app();
        a.page=Page::Send("source".into(),"dest".into(),String::new(),1);
        paste_draft(&mut a,&text);
        assert!(matches!(&a.page,Page::Send(_,_,msg,1) if msg=="首\n\n    尾\n"));
        assert_eq!(collect_paste(enter.clone(),&mut None,|_|Ok(None))?,enter);
        Ok(())
    }
    #[test]
    fn role_clipboard_edits_only_the_focused_draft(){
        let mut a=test_app();a.page=Page::Edit(["role".into(),"task:".into(),"note".into()],1);
        paste_draft(&mut a,"A\r\nB");
        key(&mut a,KeyEvent::new(K::Enter,Mod::CONTROL),Path::new("unused"),1).unwrap();
        assert!(!a.save_focus);
        paste_draft(&mut a,"C");
        paste_draft(&mut a,&"x".repeat(801));
        assert!(a.note.contains("unchanged"));
        a.save_focus=true;paste_draft(&mut a,"ignored");
        key(&mut a,KeyEvent::new(K::Enter,Mod::CONTROL),Path::new("unused"),1).unwrap();
        assert!(matches!(&a.page,Page::Edit(vals,1) if vals==&["role","task:A B C","note"]));
    }
    #[test]
    fn twenty_column_forms_keep_both_actions_readable_and_clickable() {
        let mut a=test_app();
        for (page,label) in [(Page::Send("a".into(),"b".into(),"draft".into(),1),"Send"),
            (Page::New(0),"Start"),(Page::Setup("sample".into(),0,false),"Save"),
            (Page::Edit(Default::default(),0),"Save"),(Page::Transfer(0),"Transfer")] {
            a.page=page;let mut t=Terminal::new(TestBackend::new(20,8)).unwrap();
            t.draw(|f|{draw(f,&mut a);}).unwrap();
            for (action,word) in [(Click::Submit,label),(Click::Cancel,"Cancel")]{
                let r=a.buttons.iter().find(|v|v.1==action).expect("missing action").0;
                let visible=(r.x..r.right()).map(|x|t.backend().buffer()[(x,r.y)].symbol()).collect::<String>();
                assert!(visible.contains(word),"{visible} should show {word}");
            }
            click(&mut a,Path::new("unused"),Click::Cancel).unwrap();assert!(matches!(a.page,Page::Home));
        }
    }
    #[test]fn reply_badge_does_not_shift_name_and_long_reply_scrolls(){
        let mut a=test_app();
        let mut term=Terminal::new(TestBackend::new(100,16)).unwrap();
        let db=Path::new("unused");
        term.draw(|f|{draw(f,&mut a);}).unwrap();
        let before=term.backend().buffer().clone();
        a.envelopes.push(serde_json::json!({"from":"test","to":"dst","status":"done","task_id":"one","auto":true,"summary":format!("{}TAIL","中文测试\n".repeat(45))}));
        term.draw(|f|{draw(f,&mut a);}).unwrap();
        let after=term.backend().buffer();
        for y in [1,4] {
            for x in 1..13 {assert_eq!(before[(x,y)].symbol(),after[(x,y)].symbol());}
            let edge=panes(Rect::new(0,0,100,16),false,None).0.right();
            assert_eq!(after[(edge-3,y)].symbol(),"1");
        }
        assert!(a.buttons.iter().any(|(_,c)|*c==Click::ReadReply));
        click(&mut a,db,Click::ReadReply).unwrap();
        key(&mut a,KeyEvent::new(K::End,Mod::NONE),db,10).unwrap();
        term.draw(|f|{draw(f,&mut a);}).unwrap();
        assert!(term.backend().buffer().content.iter().map(|c|c.symbol()).collect::<String>().contains("TAIL"));
        key(&mut a,KeyEvent::new(K::Esc,Mod::NONE),db,10).unwrap();
        assert!(matches!(a.page,Page::Home));
    }
    #[test]
    fn native_mouse_requires_supported_client_input_and_matching_geometry(){
        let mut a=test_app();
        a.viewport=Rect::new(40,3,60,16);
        let mut p=vt100::Parser::new(16,60,0);
        p.process(b"\x1b[?1003;1006h");
        a.wins[0].screen=Some(p);
        a.wins[0].mouse_mode=true;
        a.wins[0].kind="codex".into();
        a.page=Page::Conversation;
        assert!(!workspace::native_drag(&a));
        a.typing=true;
        assert!(workspace::native_drag(&a));
        a.wins[0].kind="agy".into();
        assert!(!workspace::native_drag(&a));
        a.wins[0].kind="claude".into();
        assert!(workspace::native_drag(&a));
        a.wins[0].screen.as_mut().unwrap().process(b"\x1b[?1003l");
        assert!(!workspace::native_drag(&a));
        a.wins[0].screen.as_mut().unwrap().process(b"\x1b[?1002h");
        assert!(workspace::native_drag(&a));
        a.viewport.width-=1;
        assert!(!workspace::native_drag(&a));
        a.viewport.width+=1;
        a.scroll=1;
        assert!(!workspace::native_drag(&a));
        a.scroll=0;
        a.wins[0].kind="shell".into();
        assert!(!workspace::native_drag(&a));
    }
    #[test]fn plain_panel_drag_does_not_steal_skill_toggle(){
        use event::MouseButton::Left;
        use MouseEventKind::{Down,Drag,Up};
        let mut a=test_app();
        a.page=Page::Skills("sample".into(),String::new(),serde_json::json!({"active":true}),0);
        let mut t=Terminal::new(TestBackend::new(80,24)).unwrap();
        t.draw(|f|{draw(f,&mut a);}).unwrap();
        let r=a.buttons.iter().find(|(_,hit)|*hit==Click::SkillToggle).unwrap().0;
        let mouse=|kind,column,row|Event::Mouse(event::MouseEvent{kind,column,row,modifiers:Mod::NONE});
        assert!(!workspace::select_text(&mut a,&mouse(Down(Left),r.x,r.y)));
        for e in [mouse(Down(Left),r.x,r.y+1),mouse(Drag(Left),r.x+5,r.y+1),mouse(Up(Left),r.x+5,r.y+1)]{
            assert!(workspace::select_text(&mut a,&e));
            t.draw(|f|{draw(f,&mut a);workspace::draw_selection(f,&mut a);}).unwrap();
        }
        assert!(workspace::select_text(&mut a,&Event::Key(KeyEvent::new(K::Esc,Mod::NONE))));
    }
#[test]
fn copy_view_only_captures_chat_and_never_steals_typing(){
    let mut a=test_app();
    a.page=Page::Conversation;
    a.viewport=Rect::new(2,0,5,1);
    let mut buf=ratatui::buffer::Buffer::empty(Rect::new(0,0,9,2));
    buf.set_string(0,0,"| 中文A |",Style::default());
    assert_eq!(copy_rows(&buf,a.viewport),["中文A"]);
    assert_eq!(copy_range(Some(4),2),2..=4);
    assert_eq!(copy_range(None,3),3..=3);
    let y=KeyEvent::new(K::Char('y'),Mod::NONE);
    assert!(copy_view_key(&a,&y));
    a.typing=true;
    assert!(!copy_view_key(&a,&y));
}

    #[test]fn agy_selection_preserves_both_rewind_presses_only_while_typing(){
        use event::MouseButton::Left;
        use MouseEventKind::{Down,Drag,Up};
        for typing in [false,true] {
            let mut a=test_app();
            a.page=Page::Conversation;
            a.typing=typing;
            a.wins[0].kind="agy".into();
            a.viewport=Rect::new(40,3,60,16);
            for (kind,column) in [(Down(Left),50),(Drag(Left),53),(Up(Left),53)] {
                let e=Event::Mouse(event::MouseEvent{kind,column,row:8,modifiers:Mod::NONE});
                assert!(workspace::select_text(&mut a,&e));
            }
            let esc=Event::Key(KeyEvent::new(K::Esc,Mod::NONE));
            assert_eq!(workspace::select_text(&mut a,&esc),!typing);
            assert!(!workspace::select_text(&mut a,&esc));
        }
    }
    #[test]fn click_requests_input_but_drag_and_keyboard_focus_do_not(){
        use event::MouseButton::Left;
        use MouseEventKind::{Down,Drag,Up};
        let mut a=test_app();
        a.viewport=Rect::new(40,3,60,16);
        let mouse=|kind,column|Event::Mouse(event::MouseEvent{kind,column,row:8,modifiers:Mod::NONE});
        for e in [mouse(Down(Left),50),mouse(Drag(Left),53),mouse(Up(Left),50)] {
            assert!(workspace::select_text(&mut a,&e));
        }
        assert!(matches!(a.page,Page::Home));
        key(&mut a,KeyEvent::new(K::Enter,Mod::NONE),Path::new("unused"),10).unwrap();
        assert!(matches!(a.page,Page::Conversation) && !a.typing && a.note.is_empty());
        for page in [Page::Home,Page::Conversation] {
            a.page=page;
            workspace::select_text(&mut a,&mouse(Down(Left),50));
            workspace::select_text(&mut a,&mouse(Up(Left),50));
            assert!(matches!(a.page,Page::Conversation) && !a.typing);
            assert!(a.note.starts_with("Read only.")); // disconnected host refuses the lease
        }
    }
    #[test]fn live_catalog_keeps_focus_and_resolves_late_roles(){
        let mut a=test_app();
        let entries=vec![("AWO".into(),PathBuf::from("awo")),a.projects[0].clone()];
        let db=Path::new("missing-test.sqlite3");
        for _ in 0..2 {
            apply(&mut a,db,Update::Catalog(entries.clone(),None)).unwrap();
        }
        assert_eq!(a.projects.len(),2);
        assert_eq!(a.projects[0].0,"alpha");
        apply(&mut a,db,Update::Roster(vec!["test","new"].into_iter().enumerate().map(|(p,id)|Info{
            id:id.into(),name:"codex".into(),cwd:["alpha","awo"][p].into(),kind:"codex".into(),
            secretary:false,alive:true,receive_left:0,policy:Default::default(),starts_new:false,activity:String::new()
        }).collect())).unwrap();
        apply(&mut a,db,Update::Catalog(entries,Some([("new".into(),"Manager".into())].into()))).unwrap();
        assert_eq!(a.wins[1].p,1);
        assert_eq!(a.wins[1].role,"Manager");
        assert!(matches!(a.selected,Node::Window(0)));
    }
    #[test]fn project_status_aligns_with_header_for_wide_roles(){
        for width in [36,48,64,80,120] {
            let mut a=test_app();
            a.selected=Node::Project(0);
            a.folded=true;
            a.wins[0].role="中文复测".repeat(12);
            a.hub.activity.insert(a.wins[0].id.clone(),"Idle".into());
            let mut term=Terminal::new(TestBackend::new(width,24)).unwrap();
            term.draw(|f|{draw(f,&mut a);}).unwrap();
            let b=term.backend().buffer();
            let x=(0..width).rev().find(|&x|b[(x,4)].symbol()=="S").unwrap();
            assert_eq!(b[(x,6)].symbol(),"I");
            assert_eq!(b[(x,6)].fg,Color::Cyan);
            assert_eq!(b[(x,5)].symbol(),"─");
        }
    }
    #[test]fn project_enter_skips_hidden_conversations(){
        let mut a=test_app();a.selected=Node::Project(0);a.wins[0].visible=false;
        key(&mut a,KeyEvent::new(K::Enter,Mod::NONE),Path::new("unused"),1).unwrap();
        assert!(matches!(a.page,Page::Home));assert_eq!(a.selected,Node::Project(0));
    }
    #[test]fn confirmation_refuses_same_label_replacement_before_host_call(){
        for project in [false,true]{
            let mut a=test_app();if project{a.selected=Node::Project(0);}
            let db=Path::new("unused");
            key(&mut a,KeyEvent::new(K::Delete,Mod::NONE),db,1).unwrap();
            if project{a.projects[0].1="different-root".into()}else{a.wins[0].id="different-instance".into()}
            click(&mut a,db,Click::Confirm).unwrap();
            assert!(matches!(a.page,Page::Home));assert!(a.note.contains("Selection changed"));
            assert!(a.wins[0].alive);assert_eq!(a.projects.len(),1);
        }
    }
    #[test]
    fn unbind_after_maximize_stays_visible_through_resize() {
        let mut a=test_app();
        let db=Path::new("unused");
        a.wins[0].external=Some(external::Row{project:"alpha".into(),source:"herdr".into(),id:"example".into(),
            instance:"one".into(),name:"Example".into(),status:"idle".into(),claimed:true});
        a.wins[0].body="output ".repeat(2048);
        a.page=Page::Conversation;
        a.folded=true;
        let mut t=Terminal::new(TestBackend::new(80,24)).unwrap();
        let mut drawn=Default::default();
        let mut hit=Default::default();
        refresh_layout(&mut t,&mut a,&mut drawn,&mut hit,true).unwrap();
        t.backend_mut().resize(248,70);
        refresh_layout(&mut t,&mut a,&mut drawn,&mut hit,false).unwrap();
        let action=a.buttons.iter().find(|(_,c)|*c==Click::Close).unwrap().1;
        click(&mut a,db,action).unwrap();
        for (width,height) in [(248,70),(48,24),(160,40)] {
            t.backend_mut().resize(width,height);
            refresh_layout(&mut t,&mut a,&mut drawn,&mut hit,true).unwrap();
            let text=t.backend().buffer().content.iter().map(|c|c.symbol()).collect::<String>();
            assert!(text.contains("Unbind Shell?") && text.contains("[Unbind]") && text.contains("[Cancel]"));
            assert!(a.buttons.iter().all(|(r,_)|a.viewport.contains((r.x,r.y).into())));
        }
        click(&mut a,db,Click::Cancel).unwrap();
        assert!(a.wins[0].visible);
    }
    #[test]fn modal_captures_focus_and_enter_cancels_removal(){
        let mut a=test_app();a.selected=Node::Project(0);
        let db=Path::new("unused");
        key(&mut a,KeyEvent::new(K::Delete,Mod::NONE),db,1).unwrap();
        let mut t=Terminal::new(TestBackend::new(80,24)).unwrap();
        t.draw(|f|{let (sidebar,_)=draw(f,&mut a);assert_eq!(sidebar.width,0);}).unwrap();
        assert_eq!(a.buttons.iter().map(|b|b.1).collect::<Vec<_>>(),vec![Click::Confirm,Click::Cancel]);
        for code in [K::Down,K::Char('q'),K::Right,K::Left,K::Enter] {
            assert!(key(&mut a,KeyEvent::new(code,Mod::NONE),db,1).unwrap());
        }
        assert!(matches!(a.page,Page::Home));assert_eq!(a.projects.len(),1);
    }
    #[test]
    fn allow_next_task_explains_delivery_and_defaults_to_cancel() {
        let mut a = test_app();
        let db = Path::new("unused");
        a.page = Page::Conversation;
        let mut terminal = Terminal::new(TestBackend::new(48, 24)).unwrap();
        terminal.draw(|f| { draw(f, &mut a); }).unwrap();
        let button = a.buttons.iter().find(|(_, action)| *action == Click::Ready).unwrap().0;
        let label = (button.x..button.right()).map(|x| terminal.backend().buffer()[(x, button.y)].symbol()).collect::<String>();
        assert_eq!(label, "[Receiving]");

        click(&mut a, db, Click::Ready).unwrap();
        terminal.draw(|f| { draw(f, &mut a); }).unwrap();
        let text = terminal.backend().buffer().content.iter().map(|c| c.symbol()).collect::<String>();
        assert!(text.contains("can run immediately"));
        assert!(text.contains("empty and idle"));
        assert!(matches!(a.page, Page::ConfirmX(_, false, ConfirmTarget::Receive { .. })));
        key(&mut a, KeyEvent::new(K::Enter, Mod::NONE), db, 1).unwrap();
        assert!(matches!(a.page, Page::Conversation));
    }
    #[test]
    fn allow_next_task_rejects_a_replaced_or_typing_target() {
        let mut a = test_app();
        let db = Path::new("unused");
        a.typing = true;
        assert!(click(&mut a, db, Click::Ready).unwrap_err().to_string().contains("release input"));
        a.typing = false;
        click(&mut a, db, Click::Ready).unwrap();
        a.wins[0].id = "replacement".into();
        click(&mut a, db, Click::Confirm).unwrap();
        assert!(matches!(a.page, Page::Home));
        assert!(a.note.contains("target conversation changed"));
    }
    #[test]
    fn receive_dialog_offers_unlimited_and_a_visible_stop_action() -> Result<()> {
        let mut a=test_app();
        a.wins[0].kind="codex".into();
        a.page=Page::Conversation;
        let db=Path::new("unused");
        click(&mut a,db,Click::Ready)?;
        for field in [0,1,2] {
            if let Page::ConfirmX(_,_,ConfirmTarget::Receive{choice,..})=&mut a.page{choice.field=field;}
            key(&mut a,KeyEvent::new(K::Left,Mod::NONE),db,1)?;
        }
        let mut terminal=Terminal::new(TestBackend::new(48,24))?;
        terminal.draw(|f|{draw(f,&mut a);})?;
        let text=terminal.backend().buffer().content.iter().map(|c|c.symbol()).collect::<String>();
        assert!(text.contains("Tasks: < Unlimited >"));
        assert!(text.contains("Ends: < Until stopped >"));
        key(&mut a,KeyEvent::new(K::Esc,Mod::NONE),db,1)?;
        a.wins[0].receive_left=u64::MAX;
        terminal.draw(|f|{draw(f,&mut a);})?;
        assert!(a.buttons.iter().any(|(_,action)|*action==Click::StopReceiving));
        Ok(())
    }
    #[test]
    fn toolbar_opens_chat_and_returns_to_projects_without_resizing()->Result<()>{
        for width in [48,120] {
            let mut a=test_app();
            let mut term=Terminal::new(TestBackend::new(width,24))?;
            a.folded=width<72;
            let mut viewport=None;
            for expected in ["[View chat]","[Projects]"] {
                term.draw(|f|{draw(f,&mut a);})?;
                let (r,button)=a.buttons.iter().find(|(_,b)|*b==Click::Open).copied().unwrap();
                let word=(r.x..r.right()).map(|x|term.backend().buffer()[(x,r.y)].symbol()).collect::<String>();
                assert_eq!(word,expected);
                assert_eq!(*viewport.get_or_insert(a.viewport),a.viewport);
                click(&mut a,Path::new("unused"),button)?;
                assert!(!a.typing);
            }
            assert!(matches!(a.page,Page::Home));
        }
        Ok(())
    }
    #[test]fn typing_letters_cannot_open_role_actions_from_preview(){
        let mut a=test_app();let db=Path::new("unused-hotkey-test.sqlite");
        for c in ['e','t','E','T']{key(&mut a,KeyEvent::new(K::Char(c),Mod::NONE),db,1).unwrap();assert!(matches!(a.page,Page::Home));}
    }
    #[test]fn fullscreen_retains_truecolor_and_last_column(){let mut p=vt100::Parser::new(3,12,20);p.process("\x1b[38;2;1;2;3m中文12345678".as_bytes());let mut t=Terminal::new(TestBackend::new(12,3)).unwrap();t.draw(|f|grid(f,f.area(),p.screen(),true,false)).unwrap();let b=t.backend().buffer();assert_eq!(b[(0,0)].fg,Color::Rgb(1,2,3));assert_eq!(b[(2,0)].symbol(),"文");assert_eq!(b[(11,0)].symbol(),"8");}
}
#[cfg(test)]
mod secretary_folder_tests{
    use super::*;
    #[test]
    fn folder_conflicts_leave_project_and_index_untouched()->Result<()> {
        let base=std::env::temp_dir().join(format!("maid-sec-conflicts-{}",std::process::id()));
        std::fs::create_dir_all(&base)?;
        let index=base.join("projects.json");
        std::fs::write(&index,r#"{"projects":{"root":{"repository":"."}}}"#)?;
        let dir=recommended_dir(&index);
        assert!(prepare_secretary_dir(&dir,&index).is_err());
        assert!(!dir.exists());
        let initial=r#"{"projects":{}}"#;
        std::fs::write(&index,initial)?;
        let root=prepare_secretary_dir(&dir,&index)?;
        let state=crate::startup::installed_host_state(&index)?;
        std::fs::create_dir_all(&state)?;
        save_secretary(&state,&root,"codex")?;
        std::fs::create_dir(dir.join("notes"))?;
        for candidate in [&base,&dir,&dir.join("notes")] {
            assert!(projects::add(&index,"overlap",candidate).is_err());
            assert_eq!(std::fs::read_to_string(&index)?,initial);
        }
        let sibling=base.join("secretary-workspace-other");
        std::fs::create_dir(&sibling)?;
        projects::add(&index,"other",&sibling)?;
        std::fs::remove_dir_all(base)?;
        Ok(())
    }
    #[test]
    fn saved_unregistered_folder_survives_reload_with_empty_index(){
        let base=std::env::temp_dir().join(format!("maid-secretary-folder-{}",std::process::id()));
        let dir=base.join("Unregistered folder"); std::fs::create_dir_all(&dir).unwrap();
        let clean=valid_dir(&dir.canonicalize().unwrap()).unwrap();
        assert!(!clean.to_string_lossy().starts_with(r"\\?\"));
        save_secretary(&base,&clean,"shell").unwrap();
        assert_eq!(load_secretary(&base,&base.join("projects.json"),&["shell".into()]),(clean,0));
        assert!(valid_dir(&base.join("absent")).is_err());
        assert!(!base.join("projects.json").exists());
        std::fs::remove_file(base.join("secretary.json")).unwrap();std::fs::remove_dir(dir).unwrap();std::fs::remove_dir(base).unwrap();
    }
    #[test]
    fn terminal_snapshot_preserves_midword_color_through_repaints() {
        let mut host = vt100::Parser::new(4, 32, 0);
        let mut term = Terminal::new(ratatui::backend::TestBackend::new(32, 4)).unwrap();
        let frames: &[&[u8]] = &[
            b"pre\x1b[38;2;1;82;163;48;5;39mview\x1b[0m tail",
            "\x1b[2;1H中\x1b[38;5;123m文\x1b[0m!".as_bytes(),
            b"\x1b[1;4H\x1b[38;5;99;48;2;11;22;33mX\x1b[0mY",
        ];
        for (i, bytes) in frames.iter().enumerate() {
            host.process(bytes);
            let mut reader = vt100::Parser::new(4, 32, 0);
            reader.process(&host.screen().contents_formatted());
            for preview in [false, true] {
                term.draw(|f|grid(f, f.area(), reader.screen(), true, preview)).unwrap();
                for y in 0..4 { for x in 0..32 {
                    let c = host.screen().cell(y, x).unwrap();
                    if c.is_wide_continuation() { continue; }
                    let actual = &term.backend().buffer()[(x,y)];
                    let glyph = c.contents();
                    let expected = if glyph.is_empty() { " " } else { &glyph };
                    assert_eq!((actual.symbol(), actual.fg, actual.bg),
                        (expected, col(c.fgcolor()), col(c.bgcolor())),
                        "frame {i}, preview {preview}, cell ({x},{y})");
                }}
            }
        }
    }
}
