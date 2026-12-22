//! Local navigation only. Never starts a client or acquires a writer lease.
use super::*;
#[path="inbox.rs"] mod inbox;
use inbox::draw_inbox;
use std::collections::{HashMap,HashSet};
use rusqlite::Connection;
use serde_json::Value;

#[derive(Default)]
pub(super) struct Hub {
    pub activity: HashMap<String,String>,
    pub occupied:HashSet<String>,
    seen:HashSet<String>,
}
impl Hub {
    pub fn load(&mut self,state:&Path)->Result<()>{
        let file=state.join("attention.sqlite3");
        if file.is_file(){
            let c=Connection::open_with_flags(file,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            let mut s=c.prepare("SELECT id FROM seen")?;
            self.seen=s.query_map([],|r|r.get(0))?.collect::<rusqlite::Result<_>>()?;
        }
        Ok(())
    }
    fn mark(&mut self,state:&Path,id:&str)->Result<()>{
        let c=Connection::open(state.join("attention.sqlite3"))?;
        c.execute_batch("CREATE TABLE IF NOT EXISTS seen(id TEXT PRIMARY KEY)")?;
        c.execute("INSERT OR IGNORE INTO seen VALUES (?)",[id])?;
        self.seen.insert(id.to_owned());
        Ok(())
    }
}
pub(super) fn unread(a:&App,t:&Value)->bool{
    matches!(t["status"].as_str(),Some("done"|"failed")) && t["task_id"].as_str().is_some_and(|id|!a.hub.seen.contains(id))
}
pub(super) fn status<'a>(a:&'a App,w:&Win)->&'a str{
    if !w.alive{return a.hub.activity.get(&w.id).filter(|v|v.starts_with("Recovery failed")||matches!(v.as_str(),"No verified history"|"Stopped / previous")).map_or("Stopped",String::as_str)}
    if a.hub.occupied.contains(&w.id){return "Occupied"}
    if a.host.skew && w.agy_busy && w.displayed_scroll==0 && !w.output_unavailable && a.window().is_some_and(|i|a.wins[i].id==w.id){return "Working"}
    a.hub.activity.get(&w.id).filter(|s|!s.is_empty()).map_or("Unknown",String::as_str)
}
#[derive(Clone,PartialEq)]
struct Row{key:String,node:Option<Node>,label:String,receipt:Option<String>}
#[derive(Clone,PartialEq)]
pub(super) struct View{origin:Option<String>,tab:usize,query:String,rows:Vec<Row>,pub selected:usize,reader:Rect,offset:u16,limit:u16}
impl View{
    fn new(a:&App,tab:usize)->Self{
        let mut rows=vec![];
        if tab!=2{
            for n in a.tree(){
                let label=match n{
                    Node::Project(p) if tab==0=>a.projects[p].0.clone(),
                    Node::Secretary=>{
                        if let Some(w)=a.wins.iter().rev().find(|w|w.secretary && w.alive){
                            let s=status(a,w);
                            if tab==1 && !matches!(s,"Occupied"|"Approval"|"Needs input"|"Error"){continue}
                            format!("{s} | Secretary {} {}",w.kind,w.role)
                        }else if tab==0{"Secretary".into()}else{continue}
                    },
                    Node::Window(i)=>{
                        let w=&a.wins[i];let s=status(a,w);
                        if tab==1 && !matches!(s,"Occupied"|"Approval"|"Needs input"|"Error"){continue}
                        format!("{s} | {} / {} {} {}",a.projects[w.p].0,a.display_name(w),w.role,w.kind)
                    }
                    _=>continue,
                };
                rows.push(Row{key:format!("{n:?}"),node:Some(n),label,receipt:None});
            }
        }
        if tab!=0{
            for t in &a.envelopes{
                if tab==1 && !unread(a,t){continue}
                let lookup=|field:&str|a.wins.iter().enumerate().find(|(_,w)|w.visible && t[field]==w.id);
                let name=|field:&str|lookup(field).map_or_else(||"Closed".to_owned(),|(_,w)|if w.secretary{"Secretary".into()}else{format!("{} / {} {}",a.projects[w.p].0,a.display_name(w),w.role)});
                let node=lookup("to").or_else(||lookup("from")).map(|(i,w)|if w.secretary{Node::Secretary}else{Node::Window(i)});
                let note=["failure_reason","summary","preview","target_hint"].iter().find_map(|k|t[*k].as_str().filter(|s|!s.is_empty())).unwrap_or("");
                let label=format!("{} {} -> {}  {}",t["status"].as_str().unwrap_or("?"),name("from"),name("to"),note.replace(char::is_control," "));
                rows.push(Row{key:t["task_id"].as_str().unwrap_or_default().to_owned(),node,label,receipt:if unread(a,t){t["task_id"].as_str().map(str::to_owned)}else{None}});
            }
        }
        let origin=match &a.page {
            Page::Conversation=>a.window().map(|i|a.wins[i].id.clone()),
            Page::Center(v)=>v.origin.clone(),
            _=>None,
        };
        Self{origin,tab,query:String::new(),rows,selected:0,reader:Rect::default(),offset:0,limit:0}
    }
    fn matches(&self)->Vec<&Row>{
        let q=self.query.to_lowercase();
        self.rows.iter().filter(|r|q.is_empty()||r.label.to_lowercase().contains(&q)).collect()
    }
    pub fn title(&self)->&'static str {[" Search "," Inbox "," Tasks "][self.tab]}
    pub fn select(&mut self,i:usize){
        if self.selected!=i {self.offset=0;self.limit=0;}
        self.selected=i;
    }
    fn scroll(&mut self,down:bool,n:u16){
        self.offset=if down{self.offset.saturating_add(n).min(self.limit)}else{self.offset.saturating_sub(n)};
    }
    pub fn wheel(&mut self,x:u16,y:u16,down:bool){
        if self.reader.contains((x,y).into()) && self.limit>0 {self.scroll(down,3)}else{self.shift(down)}
    }
    pub fn shift(&mut self,down:bool){
        let old=self.selected;
        self.selected=if down{(self.selected+1).min(self.matches().len().saturating_sub(1))}else{self.selected.saturating_sub(1)};
        if old!=self.selected{self.offset=0;self.limit=0;}
    }
}
// Keep the highlighted identity when the host reorders tasks.
pub(super) fn refresh(a:&mut App){
    let Page::Center(old)=&a.page else{return};
    let key=old.matches().get(old.selected).map(|r|r.key.clone());
    let mut next=View::new(a,old.tab);
    next.query=old.query.clone();
    let filtered=next.matches();
    next.selected=filtered.iter().position(|row|Some(&row.key)==key.as_ref())
        .unwrap_or_else(||old.selected.min(filtered.len().saturating_sub(1)));
    if key.is_some() && next.matches().get(next.selected).map(|r|&r.key)==key.as_ref(){
        next.reader=old.reader;next.offset=old.offset;next.limit=old.limit;
    }
    a.page=Page::Center(next);
}
fn manageable<'a>(a:&'a App,v:&View)->Option<(&'a Value,bool)>{
    if v.tab!=2{return None}
    let row=*v.matches().get(v.selected)?;
    let t=a.envelopes.iter().find(|t|t["task_id"]==row.key)?;
    if t["submitting"]==true{return None}
    match t["status"].as_str()?{"queued"=>Some((t,true)),"sent"=>Some((t,false)),_=>None}
}
pub(super) fn manage(a:&mut App)->Result<()>{
    let Page::Center(v)=&a.page else{return Ok(())};
    let Some((t,queued))=manageable(a,v) else{return Ok(())};
    let id=t["to"].as_str().context("Missing target")?.to_owned();
    let task=t["task_id"].as_str().context("Missing task")?.to_owned();
    let verb=if queued{"Remove queued item"}else{"Stop waiting for reply"};
    let preview=t["preview"].as_str().unwrap_or("No preview available").replace('?'," ");
    let label=format!("{verb} for {}? {preview}",destination(a,&id));
    a.page=Page::ConfirmX(label,false,ConfirmTarget::Manage{id,task,queued,back:Box::new(v.clone())});
    Ok(())
}
pub(super) fn mark_read(a:&mut App)->Result<()>{
    let Page::Center(v)=&a.page else{return Ok(())};
    if v.tab==1 {
        if let Some(id)=v.matches().get(v.selected).and_then(|r|r.receipt.as_ref()){
            a.hub.mark(&a.state,id)?;
            refresh(a);
        }
    }
    Ok(())
}
pub(super) fn handle(a:&mut App,k:KeyEvent)->Result<bool>{
    if matches!(a.page,Page::Home|Page::Conversation) && !a.typing{
        let tab=match k.code{K::Char('/') if !k.modifiers.intersects(Mod::CONTROL|Mod::ALT)=>0,K::Char('i') if k.modifiers==Mod::ALT=>1,K::Char('j') if k.modifiers==Mod::ALT=>2,_=>return Ok(false)};
        a.page=Page::Center(View::new(a,tab));a.note.clear();return Ok(true)
    }
    if matches!(a.page,Page::Center(_)) && k.code==K::Delete{manage(a)?;return Ok(true)}
    let Page::Center(v)=&mut a.page else{return Ok(false)};
    match k.code{
        K::Char('m'|'M') if v.tab==1 && k.modifiers==Mod::ALT=>mark_read(a)?,
        K::PageDown|K::PageUp if v.tab==1=>v.scroll(k.code==K::PageDown,v.reader.height.saturating_sub(2).max(1)),
        K::Home if v.tab==1=>v.offset=0,
        K::End if v.tab==1=>v.offset=v.limit,
        K::Esc=>{
            let origin=v.origin.clone();
            let restore=a.window().is_some_and(|i|a.wins[i].visible && origin.as_ref()==Some(&a.wins[i].id));
            a.page=if restore{Page::Conversation}else{Page::Home};
            a.note.clear();
        },
        K::Tab|K::BackTab=>{let tab=(v.tab+if k.code==K::Tab{1}else{2})%3;a.page=Page::Center(View::new(a,tab));a.note.clear()},
        K::Up|K::Down=>v.shift(k.code==K::Down),
        K::Backspace=>{v.query.pop();v.selected=0;v.offset=0;v.limit=0},
        K::Char(c) if !c.is_control() && !k.modifiers.intersects(Mod::CONTROL|Mod::ALT)=>{v.query.push(c);v.selected=0;v.offset=0;v.limit=0},
        K::Enter=>{
            let Some(row)=v.matches().get(v.selected).copied().cloned() else{return Ok(true)};
            if let Some(id)=row.receipt{a.hub.mark(&a.state,&id)?;}
            let Some(n)=row.node else{a.note="Conversation closed.".into();refresh(a);return Ok(true)};
            if matches!(n,Node::Window(i) if !a.wins[i].visible){a.note="Conversation closed.".into();return Ok(true)}
            a.navigate(n);a.page=Page::Home;
            if let Some(i)=a.window(){a.open_conversation(i)}
        }
        _=>{}
    }
    Ok(true)
}
// Context headings do not consume a keyboard or mouse selection index.
fn draw_search(f:&mut Frame,a:&App,r:Rect,rows:&[&Row],selected:usize,buttons:&mut Vec<(Rect,Click)>){
    let cap=usize::from(r.height);
    if cap==0{return}
    let mut lines=Vec::new();
    let mut group=None;
    let mut focus=0;
    for (i,row) in rows.iter().enumerate(){
        let Some(node)=row.node else{continue};
        match node{
            Node::Project(p)=>group=Some(p),
            Node::Window(w)=>{
                let p=a.wins[w].p;
                if group!=Some(p){lines.push((Node::Project(p),None));group=Some(p);}
            }
            _=>group=None,
        }
        if i==selected{focus=lines.len()}
        lines.push((node,Some(i)));
    }
    let start=(focus+1).saturating_sub(cap);
    let mut visible:Vec<_>=lines.into_iter().skip(start).take(cap).collect();
    if cap>1 {
        if let Some((Node::Window(w),_))=visible.first().copied(){
            visible[0]=(Node::Project(a.wins[w].p),None);
        }
    }
    let width=usize::from(r.width);
    for (y,(node,index)) in visible.iter().copied().enumerate(){
        let rect=Rect::new(r.x,r.y+y as u16,r.width,1);
        let active=index==Some(selected);
        let marker=if active{"> "}else{"  "};
        let mut style=if active{themed(a.color,Color::Cyan).add_modifier(Modifier::REVERSED)}else{Style::default()};
        let line=match node{
            Node::Project(p)=>{
                if !active{style=themed(a.color,Color::Cyan)}
                style=style.add_modifier(Modifier::BOLD);
                Line::from(fit_label(&format!("{marker}{} /",a.projects[p].0),width))
            }
            Node::Window(i)=>{
                let w=&a.wins[i];
                let state=status(a,w);
                let branch=if cap==1{format!("{} / ",a.projects[w.p].0)}
                    else if matches!(visible.get(y+1),Some((Node::Window(_),_))){"  ├─ ".into()}else{"  └─ ".into()};
                let name=format!("{marker}{branch}{}",a.caption(w));
                let tail=if width>=state.len()+20{state}else{""};
                let label=fit_label(&name,width-tail.len()-usize::from(!tail.is_empty()));
                let pad=width-tail.len()-Span::raw(&label).width();
                Line::from(vec![Span::raw(label),Span::raw(" ".repeat(pad)),
                    Span::styled(tail,if active{Style::default()}else{status_style(a.color,tail)})])
            }
            Node::Secretary=>{
                style=style.add_modifier(Modifier::BOLD);
                Line::from(fit_label(&format!("{marker}{}",rows[index.unwrap()].label),width))
            }
            _=>continue,
        };
        f.render_widget(Paragraph::new(line).style(style),rect);
        if let Some(i)=index{buttons.push((rect,Click::CenterRow(i)));}
    }
}
pub(super) fn draw(f:&mut Frame,a:&mut App,r:Rect,foot:Rect){
    let Page::Center(v)=&a.page else{return};
    if v.tab==1{return draw_inbox(f,a,r,foot)}
    let rows=v.matches();
    let title=["Search","Inbox","Tasks"][v.tab];
    let line=|y|Rect::new(r.x,y,r.width,1);
    if r.height>0{f.render_widget(Paragraph::new(format!("{title} ({}) > {}",rows.len(),v.query)).style(themed(a.color,Color::Cyan).add_modifier(Modifier::BOLD)),line(r.y));}
    if r.height>1 {
        f.render_widget(Paragraph::new("─".repeat(r.width as usize)).style(themed(a.color,Color::Rgb(61,88,101))),line(r.y+1));
    }
    if r.height>=6{
        if let Some((_,queued))=manageable(a,v){
            let label=if queued{"[Del Remove queued]"}else{"[Del Stop waiting]"};
            let rect=Rect::new(r.x,r.y+1,r.width.min(label.len() as u16),1);
            f.render_widget(Paragraph::new(label).style(themed(a.color,Color::Yellow)),rect);
            a.buttons.push((rect,Click::ManageTask));
        }
    }
    let detail=if v.tab!=0 && r.height>=9 {4} else {0};
    if detail>0{
        if let Some(row)=rows.get(v.selected){
            f.render_widget(Paragraph::new(row.label.as_str()).style(themed(a.color,Color::Gray)).wrap(Wrap{trim:true}),Rect::new(r.x,r.bottom()-detail,r.width,detail));
        }
    }
    let cap=r.height.saturating_sub(2+detail) as usize;
    if cap>0 && rows.is_empty(){f.render_widget(Paragraph::new("No matching items"),line(r.y+2));}
    if v.tab==0{
        let mut buttons=vec![];
        draw_search(f,a,Rect::new(r.x,r.y.saturating_add(2),r.width,cap as u16),&rows,v.selected,&mut buttons);
        a.buttons.extend(buttons);
        footer(f,foot,actions(&a.page,a.selected,false,false,false),a.color);
        return
    }
    let start=(v.selected+1).saturating_sub(cap);
    for (i,row) in rows.iter().enumerate().skip(start).take(cap){
        let rect=line(r.y+2+(i-start) as u16);
        let st=if i==v.selected{themed(a.color,Color::Cyan).add_modifier(Modifier::REVERSED)}else{Style::default()};
        let label=fit_label(&row.label,r.width as usize);
        let content=match label.split_once(' '){
            Some((state,_)) if i!=v.selected && !matches!(row.node,Some(Node::Project(_)))=>{
                let state=if label.starts_with("Needs input | "){"Needs input"}else{state};
                Line::from(vec![Span::styled(state,status_style(a.color,state)),Span::raw(&label[state.len()..])])
            }
            _=>Line::from(label.as_str()),
        };
        f.render_widget(Paragraph::new(content).style(st),rect);
        a.buttons.push((rect,Click::CenterRow(i)));
    }
    footer(f,foot,actions(&a.page,a.selected,false,false,false),a.color);
}
