//! Local navigation only. Never starts a client or acquires a writer lease.
use super::*;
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
    if !w.alive{return "Exited"}
    if a.hub.occupied.contains(&w.id){return "Occupied"}
    a.hub.activity.get(&w.id).filter(|s|!s.is_empty()).map_or("Unknown",String::as_str)
}
#[derive(Clone)]
struct Row{key:String,node:Option<Node>,label:String,receipt:Option<String>}
pub(super) struct View{origin:Option<String>,tab:usize,query:String,rows:Vec<Row>,pub selected:usize}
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
                let note=["failure_reason","summary","target_hint"].iter().find_map(|k|t[*k].as_str().filter(|s|!s.is_empty())).unwrap_or("");
                let label=format!("{} {} -> {}  {}",t["status"].as_str().unwrap_or("?"),name("from"),name("to"),note.replace(char::is_control," "));
                rows.push(Row{key:t["task_id"].as_str().unwrap_or_default().to_owned(),node,label,receipt:if unread(a,t){t["task_id"].as_str().map(str::to_owned)}else{None}});
            }
        }
        let origin=match &a.page {
            Page::Conversation=>a.window().map(|i|a.wins[i].id.clone()),
            Page::Center(v)=>v.origin.clone(),
            _=>None,
        };
        Self{origin,tab,query:String::new(),rows,selected:0}
    }
    fn matches(&self)->Vec<&Row>{
        let q=self.query.to_lowercase();
        self.rows.iter().filter(|r|q.is_empty()||r.label.to_lowercase().contains(&q)).collect()
    }
    pub fn shift(&mut self,down:bool){
        self.selected=if down{(self.selected+1).min(self.matches().len().saturating_sub(1))}else{self.selected.saturating_sub(1)};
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
    a.page=Page::Center(next);
}
pub(super) fn handle(a:&mut App,k:KeyEvent)->Result<bool>{
    if matches!(a.page,Page::Home|Page::Conversation) && !a.typing{
        let tab=match k.code{K::Char('/') if !k.modifiers.intersects(Mod::CONTROL|Mod::ALT)=>0,K::Char('i') if k.modifiers==Mod::ALT=>1,K::Char('j') if k.modifiers==Mod::ALT=>2,_=>return Ok(false)};
        a.page=Page::Center(View::new(a,tab));a.note.clear();return Ok(true)
    }
    let Page::Center(v)=&mut a.page else{return Ok(false)};
    match k.code{
        K::Esc=>{
            let origin=v.origin.clone();
            let restore=a.window().is_some_and(|i|a.wins[i].visible && origin.as_ref()==Some(&a.wins[i].id));
            a.page=if restore{Page::Conversation}else{Page::Home};
            a.note.clear();
        },
        K::Tab|K::BackTab=>{let tab=(v.tab+if k.code==K::Tab{1}else{2})%3;a.page=Page::Center(View::new(a,tab));a.note.clear()},
        K::Up|K::Down=>v.shift(k.code==K::Down),
        K::Backspace=>{v.query.pop();v.selected=0},
        K::Char(c) if !c.is_control() && !k.modifiers.intersects(Mod::CONTROL|Mod::ALT)=>{v.query.push(c);v.selected=0},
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
pub(super) fn draw(f:&mut Frame,a:&mut App,r:Rect,foot:Rect){
    let Page::Center(v)=&a.page else{return};
    let rows=v.matches();
    let title=["Search","Inbox","Tasks"][v.tab];
    let line=|y|Rect::new(r.x,y,r.width,1);
    if r.height>0{f.render_widget(Paragraph::new(format!("{title} ({}) > {}",rows.len(),v.query)).style(themed(a.color,Color::Cyan).add_modifier(Modifier::BOLD)),line(r.y));}
    if r.height>1 {
        f.render_widget(Paragraph::new("─".repeat(r.width as usize)).style(themed(a.color,Color::Rgb(61,88,101))),line(r.y+1));
    }
    let detail=if v.tab!=0 && r.height>=9 {4} else {0};
    if detail>0{
        if let Some(row)=rows.get(v.selected){
            f.render_widget(Paragraph::new(row.label.as_str()).style(themed(a.color,Color::Gray)).wrap(Wrap{trim:true}),Rect::new(r.x,r.bottom()-detail,r.width,detail));
        }
    }
    let cap=r.height.saturating_sub(2+detail) as usize;
    if cap>0 && rows.is_empty(){f.render_widget(Paragraph::new("No matching items"),line(r.y+2));}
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
