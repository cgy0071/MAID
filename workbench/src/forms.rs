//! Shared form layout. Only the field viewport scrolls; actions never move.
use super::*;

struct Row { line:Line<'static>, hits:Vec<(u16,u16,Click)>, focus:bool, style:Style }
struct Body { caret:Option<(usize,u16)>, carets:[usize;5], rows:Vec<Row>, width:u16, color:bool }
impl Body {
    fn row(&mut self,line:Line<'static>,focus:bool,style:Style,hit:Option<Click>){
        self.rows.push(Row{line,hits:hit.map(|h|vec![(0,self.width,h)]).unwrap_or_default(),focus,style});
    }
    fn gap(&mut self){self.row(Line::default(),false,Style::default(),None)}
    fn muted(&self)->Style{themed(self.color,Color::Rgb(151,174,186))}
    fn active(&self)->Style{if self.color{Style::default().fg(Color::White).bg(Color::Rgb(43,79,91))}else{Style::default().add_modifier(Modifier::REVERSED)}}
    fn label(&mut self,label:&str){self.row(Line::from(Span::styled(label.to_owned(),self.muted())),false,Style::default(),None)}
    fn value(&mut self,label:&str,value:&str,on:bool,hit:Option<Click>){
        self.label(&format!("[<] [>]  {label}"));self.arrows();
        for (i,line) in wrap(value,self.width.saturating_sub(2).max(1)).into_iter().enumerate(){
            self.row(Line::from(format!("{} {line}",if on && i==0{">"}else{" "})),on,if on{self.active()}else{themed(self.color,Color::White)},hit);
        }
    }
    fn options(&mut self,label:&str,values:&[impl AsRef<str>],selected:usize,on:bool,action:fn(usize)->Click){
        self.label(label);
        let labels:Vec<_>=values.iter().enumerate().map(|(i,v)|{
            if i==selected{format!("[{}]",v.as_ref())}else{v.as_ref().to_owned()}
        }).collect();
        let options:Vec<_>=labels.iter().enumerate().map(|(i,v)|(v.as_str(),action(i),on && i==selected)).collect();
        self.chips(&options);
    }
    fn arrows(&mut self){
        let row=self.rows.last_mut().unwrap();
        for (x,right) in [(0,false),(4,true)]{
            if x<self.width{row.hits.push((x,3.min(self.width-x),Click::Cycle(right)));}
        }
    }
    fn target(&mut self,a:&App,id:Option<&str>,fallback:&str,on:bool,hit:Click){
        self.label("[<] [>]  To");self.arrows();
        let width=usize::from(self.width.saturating_sub(2));
        let mut line=id.and_then(|id|target_label(a,id,width))
            .unwrap_or_else(||Line::from(fit_label(fallback,width)));
        line.spans.insert(0,Span::raw(if on {"> "} else {"  "}));
        self.row(line,on,if on{self.active()}else{themed(self.color,Color::White)},Some(hit));
    }
    fn input(&mut self,label:&str,value:&str,hint:&str,on:bool,hit:Option<Click>,height:usize){
        self.label(label);
        let base=if on{self.active()}else if self.color{Style::default().bg(Color::Rgb(18,26,33))}else{Style::default()};
        let width=self.width.saturating_sub(2).max(1);
        let mut lines=wrap(if value.is_empty(){hint}else{value},width);
        let height=if value.is_empty() && self.width>=30{height.max(lines.len())}else{height};
        let field=match hit {Some(Click::Message)=>0,Some(Click::Field(i))=>1+i,_=>4};
        let at=self.carets[field].min(value.len());
        let (mut row,mut col)=(0,0);
        if on && !value.is_empty() {
            let mut offset=0;
            for (i,line) in lines.iter().enumerate() {
                let end=offset+line.len();
                if at<end || i+1==lines.len() || value.as_bytes().get(end)==Some(&b'\n') && at==end {
                    row=i;col=Span::raw(&line[..at.saturating_sub(offset).min(line.len())]).width() as u16;
                    break
                }
                offset=end+usize::from(value.as_bytes().get(end)==Some(&b'\n'));
            }
            if col>=width {row+=1;col=0;if row==lines.len(){lines.push(String::new());}}
        }
        let start=if on{(row+1).saturating_sub(height)}else{0};
        for i in 0..height{
            let prefix=if on && i==0{"▸ "}else{"│ "};
            let content=lines.get(start+i).map(String::as_str).unwrap_or("");
            let style=if value.is_empty(){self.muted()}else{themed(self.color,Color::White)};
            if on && start+i==row && col+2<self.width {self.caret=Some((self.rows.len(),col+2));}
            self.row(Line::from(vec![Span::raw(prefix),Span::styled(content.to_owned(),style)]),on,base,hit);
        }
    }
    fn chips(&mut self,items:&[(&str,Click,bool)]){
        let mut spans=Vec::new();let mut x=0;let mut hits=vec![];let mut focused=false;
        for &(label,action,on) in items{
            let label=if Line::from(label).width()>usize::from(self.width){label.trim_matches(|c|c=='[' || c==']')}else{label};
            let n=Line::from(label).width() as u16;
            if x>0 && x+n>self.width{
                self.rows.push(Row{line:Line::from(std::mem::take(&mut spans)),hits:std::mem::take(&mut hits),focus:focused,style:Style::default()});
                x=0;focused=false;
            }
            spans.push(Span::styled(label.to_owned(),if on{self.active()}else if matches!(action,Click::AfterMove(_)|Click::NewTarget|Click::Client(_)){
                themed(self.color,Color::Rgb(114,203,235)).add_modifier(Modifier::UNDERLINED)
            }else{self.muted()}));
            if x<self.width{hits.push((x,n.min(self.width-x),action));}
            x+=n+1;spans.push(Span::raw(" "));focused|=on;
        }
        self.rows.push(Row{line:Line::from(spans),hits,focus:focused,style:Style::default()});
    }
}
fn wrap(s:&str,w:u16)->Vec<String>{
    let mut rows=vec![];for line in s.split('\n'){
        let mut row=String::new();let mut used=0;
        for part in line.split_inclusive(|c:char|c.is_whitespace() || matches!(c,'/'|'\\')){
        let span=Span::raw(part);let word=Span::raw(part.trim_end()).width();
        if word>0 && used>0 && used+word>usize::from(w){rows.push(std::mem::take(&mut row));used=0;}
        for g in span.styled_graphemes(Style::default()){
            let n=Span::raw(g.symbol).width();
            if used+n>usize::from(w) && !row.is_empty(){rows.push(std::mem::take(&mut row));used=0;}
            row.push_str(g.symbol);used+=n;
        }}rows.push(row);
    }rows
}
pub(super) fn render(f:&mut Frame,a:&mut App,r:Rect)->bool{
    let pad=if r.width>=42{2}else{0};
    let area=Rect::new(r.x+pad,r.y,r.width.saturating_sub(2*pad),r.height);
    let mut b=Body{caret:None,carets:a.carets,rows:vec![],width:area.width,color:a.color};
    let editing=!a.save_focus;
    let (title,submit,primary)=match &a.page{
        Page::Send(_,dst,msg,j)=>{
            b.target(a,Some(dst),"No available window",*j==0,Click::Target);b.gap();
            b.input("Message",msg,"Type or paste a message...",*j==1,Some(Click::Message),usize::from(area.height.saturating_sub(13).clamp(1,5)));
            let labels=if area.width<25{("[Task]","[Handoff]")}else{("[Use task]","[Use handoff]")};
            b.chips(&[(labels.0,Click::ImportTask,*j==2),(labels.1,Click::ImportNote,*j==3)]);b.gap();
            b.options("Mode",&["Message","Task","Task + return"],a.delivery_mode,*j==4,Click::Mode);
            (if a.delivery_mode==0{"Send message"}else{"Send task"},"Send",*j==5)
        }
        Page::Setup(dir,c,client)=>{
            let i=remember_folder(&mut a.folder_choices,dir);
            b.value(if i==0{"Working folder (recommended)"}else{"Working folder"},&format!("< {} > ({}/{})",dir.display(),i+1,a.folder_choices.len()),editing && !client,Some(Click::Field(0)));
            b.chips(&[("[Other folder...]",Click::OtherFolder,false)]);b.gap();
            b.options("Client",&a.clients,*c,editing && *client,Click::Client);
            if let Some(kind)=a.clients.get(*c){
                let flags=crate::adapters::secretary_limits(kind);
                let hint=if flags.is_empty(){"No client restriction requested".to_owned()}
                    else{format!("Requested: {}",flags.join(" "))};
                for line in wrap(&hint,b.width.max(1)){b.label(&line);}
                for line in wrap("Write only in secretary folder. Isolation not verified.",b.width.max(1)){b.label(&line);}
            }
            ("Secretary setup","Save",a.save_focus)
        }
        Page::New(i)=>{b.options("Client",&a.clients,*i,editing,Click::Client);("Start a new chat","Start",a.save_focus)}
        Page::Edit(vals,j)=>{for(i,(label,hint))in [("Role","e.g. Planner, Executor, Reviewer, Researcher"),("Task","e.g. Implement API cache and run unit tests"),("Handoff note","e.g. Done: parser fixed. Next: verify edge cases before merge")].iter().enumerate(){if i>0{b.gap()}b.input(label,&vals[i],hint,editing && *j==i,Some(Click::Field(i)),if i>0 && area.height>=19{2}else{1});}("Edit role and task","Save",a.save_focus)}
        Page::SecPath(v,..)=>{b.input("Path",v,"(type or paste folder path...)",true,None,2);("Folder address","Use path",false)}
        Page::Transfer(_)|Page::TransferNew(..)=>{
            if let Some(i)=a.window(){
                b.label(&format!("From: {}",a.caption(&a.wins[i])));
            }
            for(k,v)in ["Role","Task","Handoff note"].iter().zip(&a.original){
                if v.is_empty(){continue}
                let summary=wrap(v,area.width.saturating_sub(16).max(1));
                b.row(Line::from(vec![Span::styled(format!("{k}: "),b.muted()),Span::raw(format!("{}{}",summary[0],if summary.len()>1{"…"}else{""}))]),false,Style::default(),None);
            }
            b.label("After moving the role:");
            b.chips(&[(if a.close_source{"[ ] Keep old chat open"}else{"[x] Keep old chat open"},Click::AfterMove(false),!a.close_source),
                (if a.close_source{"[x] Close old chat"}else{"[ ] Close old chat"},Click::AfterMove(true),a.close_source)]);
            b.label(if a.close_source{"The old chat will ask for a second confirmation after transfer."}else{"The old chat stays open and keeps its history."});
            b.gap();
            if let Page::Transfer(j)=&a.page{
                let targets=a.window().map(|i|a.targets(i)).unwrap_or_default();
                let to=targets.get(*j).map(|&i|a.wins[i].id.as_str());
                if to.is_some(){
                    b.target(a,to,"No existing target",editing,Click::Cycle(true));
                    let n=b.rows.len();
                    b.rows[n-2].line=Line::styled(format!("[<] [>]  To: {} / {}",j+1,targets.len()),themed(a.color,Color::Cyan));
                    b.label("Choose a chat with no role, task or handoff.");
                }else{b.label("No target selected. Create a new chat.");}
                b.chips(&[("[N: New chat]",Click::NewTarget,to.is_none())]);
                ("Move role, task and handoff","Transfer",a.save_focus)
            }else if let Page::TransferNew(p,c,client,_)=&a.page{
                b.value("Destination project",&a.projects[*p].0,editing && !client,Some(Click::Cycle(true)));b.gap();
                b.options("New chat client",&a.clients,*c,editing && *client,Click::Client);
                ("Move role to a new chat","Transfer",a.save_focus)
            }else{unreachable!()}
        }
        _=>return false
    };
    if area.width==0 || area.height==0{return true}
    let theme=themed(a.color,Color::Rgb(100,196,215));
    let line=|f:&mut Frame,y|f.render_widget(Paragraph::new("─".repeat(area.width as usize)).style(b.muted()),Rect::new(area.x,y,area.width,1));
    let end=area.bottom()-1;
    if area.height>=3{f.render_widget(Paragraph::new(title).style(theme.add_modifier(Modifier::BOLD)),Rect::new(area.x,area.y,area.width,1));}
    let title_rows=if area.height>=7{line(f,area.y+1);2}else{1};
    // Measure both buttons before reserving the footer; never allocate Cancel
    // whatever columns happen to be left after the primary action.
    let width=usize::from(area.width);
    let compact=width<submit.len()+"Cancel".len()+9;
    let stacked=compact && width<submit.len()+"Cancel".len()+5 && area.height>=2;
    let actions_y=end-u16::from(stacked);
    if actions_y>area.y{line(f,actions_y-1);}
    let body_y=area.y.saturating_add(title_rows);
    let room=usize::from(actions_y.saturating_sub(1).saturating_sub(body_y));
    let first=b.rows.iter().position(|row|row.focus).unwrap_or(0);
    let last=b.rows.iter().rposition(|row|row.focus).unwrap_or(0);
    // Keep the field label only if a row remains after the focused content.
    let anchor=if last-first+1<room{first.saturating_sub(1)}else{last};
    let start=(last+1).saturating_sub(room).min(anchor).min(b.rows.len().saturating_sub(room));
    let start=if let Some((row,_))=b.caret {start.min(row).max((row+1).saturating_sub(room))}else{start};
    for (i,row) in b.rows.iter().skip(start).take(room).enumerate(){
        let y=body_y+i as u16;
        f.render_widget(Paragraph::new(row.line.clone()).style(row.style),Rect::new(area.x,y,area.width,1));
        if let Some((index,col))=b.caret {if index==start+i {f.set_cursor_position((area.x+col,y));}}
        for &(x,w,h) in &row.hits{a.buttons.push((Rect::new(area.x+x,y,w,1),h));}
    }
    let mut x=area.x;
    for (name,action) in [(submit,Click::Submit),("Cancel",Click::Cancel)]{
        let s=if stacked && name.len()+2>width{name.to_owned()}else if compact{format!("[{name}]")}else{format!("[ {name} ]")};
        let n=(s.len() as u16).min(area.right().saturating_sub(x));if n==0{break}
        let rect=Rect::new(x,if action==Click::Submit{actions_y}else{end},n,1);
        let selected=primary && ((action==Click::Cancel)==a.cancel_focus);
        let style=if selected{b.active().add_modifier(Modifier::BOLD)}else if action==Click::Cancel{b.muted()}else{theme.add_modifier(Modifier::BOLD)};
        f.render_widget(Paragraph::new(s).style(style),rect);a.buttons.push((rect,action));
        if !stacked{x+=n+1;}
    }
    true
}
