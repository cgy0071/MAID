//! Local presentation state. Only the main viewport owns an input lease.
use super::*;
use rusqlite::Connection;

#[derive(Default)]
pub(super) struct Layout {
    pub input_offer: Option<(String,String)>,
    pub remote_detected: bool,
    pub remote_override: Option<bool>,
    pub fit_pending: Option<String>,
    selection: Option<Selection>,
    pointer: Option<Pointer>,
    pub text_area:Rect,
    pub pinned: Option<String>,
    pub area: Rect,
    pub pane: Option<vt100::Parser>,
    pub offset: usize,
    pub limit: usize,
    pan: ViewportPan,
    restore: Option<String>,
    pub find: Option<Find>,
}

type Point = (u16, u16); // row, column, in screen coordinates
struct Selection {
    track:Track,
    bounds: Rect,
    click: bool,
    id: String,
    area: Rect,
    anchor: Point,
    end: Point,
    frozen: Option<ratatui::buffer::Buffer>,
}

impl Selection {
    fn set_bounds(&mut self,b:&ratatui::buffer::Buffer){
        let r=self.area;
        if r.height<4{return}
        for x in r.x..r.right(){
            let rule=|y|matches!(b[(x,y)].symbol(),"│"|"┃"|"║"|"┼"|"├"|"┤");
            if !rule(self.anchor.0) || (r.y..r.bottom()).filter(|&y|rule(y)).count()*5 < usize::from(r.height)*4 {continue}
            if x<self.anchor.1 {
                self.bounds=Rect::new(x+1,r.y,r.right()-x-1,r.height);
            }else if x>self.anchor.1 {
                self.bounds.width=x-self.bounds.x;
                break
            }
        }
    }
    fn range(&self)->((i32,u16),(i32,u16)){
        let point=|(y,x):Point,offset:i32|{
            let y=i32::from(y);
            match self.track.body {
                Some((lo,_)) if y<lo=>(lo+offset,self.bounds.x),
                Some((_,hi)) if y>hi=>(hi+offset,self.bounds.right()-1),
                _=>(y+offset,x),
            }
        };
        let a=point(self.anchor,0);
        let b=point(self.end,self.track.top);
        (a.min(b),a.max(b))
    }
    fn span(&self, row:i32) -> std::ops::Range<u16> {
        let (lo,hi)=self.range();
        if row<lo.0 || row>hi.0{return 0..0}
        let mut left=if row==lo.0{lo.1}else{self.bounds.x};
        if left>self.bounds.x && self.symbol(row,left-1).is_some_and(|s|Span::raw(s).width()>1){left-=1}
        let right=if row==hi.0{hi.1+1}else{self.bounds.right()};
        left..right
    }
    fn symbol(&self,row:i32,x:u16)->Option<&str>{
        if let Some(line)=self.track.lines.get(&row){return Some(&line[usize::from(x-self.bounds.x)])}
        if self.track.body.is_some(){return None}
        let y=u16::try_from(row).ok()?;
        self.frozen.as_ref().filter(|b|b.area.contains((x,y).into())).map(|b|b[(x,y)].symbol())
    }
    fn text(&self)->String {
        let (lo,hi)=self.range();
        let mut lines=Vec::new();
        for y in lo.0..=hi.0{
            let mut line=String::new();
            let mut span=self.span(y);
            while let Some(x)=span.next(){
                let Some(symbol)=self.symbol(y,x) else{return String::new()};
                line.push_str(symbol);
                if Span::raw(symbol).width()>1{span.next();}
            }
            lines.push(line.trim_end_matches(' ').to_owned());
        }
        lines.join("\r\n")
    }
    fn active(&self)->bool{self.track.top!=0 || self.anchor!=self.end}
    fn capture(&mut self,image:ratatui::buffer::Buffer,offset:i32){
        let rows:Vec<Vec<String>>=(self.area.y..self.area.bottom()).map(|y|
            (self.bounds.x..self.bounds.right()).map(|x|image[(x,y)].symbol().to_owned()).collect()).collect();
        if let Some(prev)=self.track.offset{
            let mut delta=prev-offset;
            if delta==0 {
                let Some(down)=self.track.client else{return};
                // Compare physical frames. The stitched document no longer has
                // the fixed UI at the previous frame's screen coordinates.
                let Some(old)=self.frozen.as_ref() else{return};
                let n=rows.len();
                let same=|i:usize,j:usize|rows[i].iter().enumerate().all(|(x,c)|
                    old[(self.bounds.x+x as u16,self.area.y+j as u16)].symbol()==c);
                let moving:Vec<_>=(0..n).filter(|&i|!same(i,i) &&
                    rows[i].iter().any(|s|!s.trim().is_empty())).collect();
                let score=|d:i32|moving.iter().filter(|&&i|{
                    let j=(i as i32+d) as usize;
                    j<n && same(i,j)
                }).count();
                let Some((votes,d))=(1..n as i32).map(|k|{
                    let d=if down{k}else{-k};
                    (score(d),d)
                }).max_by_key(|&(votes,d)|(votes,std::cmp::Reverse(d.abs()))) else{return};
                if votes<2{return}
                delta=d;
                let mut matches=moving.into_iter().filter(|&i|{
                    let j=(i as i32+d) as usize;
                    j<n && same(i,j)
                });
                let first=matches.next().unwrap();
                let last=matches.next_back().unwrap();
                let lo=first.min((first as i32+d) as usize);
                let hi=last.max((last as i32+d) as usize)+1;
                // A stationary nonblank row beyond the overlap identifies
                // pinned controls even if a counter below them is changing.
                let fixed=|i:usize|same(i,i) && rows[i].iter().any(|s|!s.trim().is_empty());
                let start=(0..lo).rev().find(|&i|fixed(i)).map_or(0,|i|i+1);
                let end=(hi..n).find(|&i|fixed(i)).unwrap_or(n);
                let base=i32::from(self.area.y);
                if self.track.body.is_none(){
                    self.track.lines.retain(|&y,_|y>=base+start as i32 && y<base+end as i32);
                }
                self.track.body=Some((base+start as i32,base+end as i32-1));
            }
            self.track.top+=delta;
            self.track.client=None;
        }
        self.track.offset=Some(offset);
        for (i,line) in rows.into_iter().enumerate(){
            let at=self.track.top+i32::from(self.area.y)+i as i32;
            if self.track.body.is_some_and(|(lo,hi)|!(lo..=hi).contains(&(at-self.track.top))){continue}
            self.track.lines.entry(at).or_insert(line);
        }
        self.frozen=Some(image);
    }
}

#[derive(Default)]
struct Track{
    top:i32,
    body:Option<(i32,i32)>,
    offset:Option<i32>,
    lines:std::collections::BTreeMap<i32,Vec<String>>,
    client:Option<bool>,
    edge:Option<(bool,Instant)>,
    released:bool,
}

fn step(a:&mut App,down:bool){
    let Some(i)=a.window() else{return};
    let w=&a.wins[i];
    let Some(s)=a.layout.selection.as_mut() else{return};
    if s.id!=w.id || w.output_unavailable{return}
    s.click=false;
    if w.external.is_none() && w.displayed_scroll!=a.scroll{return}
    if w.external.is_none() && w.alive && w.mouse_mode && a.scroll==0 && a.pan.limit==0{
        let (y,x)=(s.end.0-s.area.y,s.end.1-s.area.x);
        s.track.client=Some(down);
        let result=if a.typing{a.host.wheel(&w.id,y,x,!down)}
            else if client_history(w){browse_client(&a.host,w,y,x,!down,1)}
            else{return};
        if let Err(e)=result{a.note=e.to_string()}
    }else{
        let n=3.min(usize::from(s.area.height.saturating_sub(1).max(1)));a.slide(down,n);
    }
}

struct Pointer { id:String, area:Rect, pos:Point }
impl Pointer {
    fn send(&self,a:&App,phase:&str)->Result<()> {
        a.host.pointer(&self.id,(self.area.height,self.area.width),self.pos,phase)
    }
    fn local(&self,x:u16,y:u16)->Point{
        (y.saturating_sub(self.area.y).min(self.area.height-1),
         x.saturating_sub(self.area.x).min(self.area.width-1))
    }
}

pub(super) fn native_drag(a:&App)->bool{
    a.typing && matches!(a.page,Page::Conversation) && !a.viewport.is_empty()
        && a.at_live_edge() && a.layout.find.is_none()
        && a.window().and_then(|i|a.wins.get(i)).is_some_and(|w|{
            crate::adapters::pointer(&w.kind).selector.is_some() && w.external.is_none() && w.alive && !w.output_unavailable &&
            w.displayed_scroll==0 && w.mouse_mode && w.screen.as_ref().is_some_and(|p|{
                p.screen().size()==(a.viewport.height,a.viewport.width) && crate::host::drag_capable(p.screen())
            })
        })
}

fn finish_pointer(a:&mut App){
    if let Some(p)=a.layout.pointer.take(){
        if let Err(e)=p.send(a,"up"){a.note=e.to_string();}
    }
}

fn client_pointer(a:&mut App,input:&Event)->bool{
    use event::MouseButton::Left;
    use MouseEventKind::*;
    let Event::Mouse(m)=input else{
        if matches!(input,Event::Resize(..)|Event::Key(_)|Event::Paste(_)){finish_pointer(a)}
        return false
    };
    if m.kind==Down(Left){
        finish_pointer(a);
        if !m.modifiers.is_empty() || !a.viewport.contains((m.column,m.row).into()) || !native_drag(a){return false}
        a.layout.selection=None;
        let p=Pointer{id:a.wins[a.window().unwrap()].id.clone(),area:a.viewport,pos:(m.row-a.viewport.y,m.column-a.viewport.x)};
        match p.send(a,"down"){Ok(())=>a.layout.pointer=Some(p),Err(e)=>a.note=e.to_string()}
        return true
    }
    let Some(mut p)=a.layout.pointer.take() else{return false};
    if p.area!=a.viewport || !native_drag(a) || !a.window().is_some_and(|i|a.wins[i].id==p.id){
        let _=p.send(a,"up");
        return true
    }
    let phase=match m.kind{
        Drag(Left)=>"move",Up(Left)=>"up",ScrollUp=>"older",ScrollDown=>"newer",
        _=>{a.layout.pointer=Some(p);return true}
    };
    let pos=p.local(m.column,m.row);
    let duplicate=phase=="move" && pos==p.pos;
    p.pos=pos;
    if !duplicate{
        if let Err(e)=p.send(a,phase){
            a.note=e.to_string();
            if phase!="up"{let _=p.send(a,"up");}
            return true
        }
    }
    if phase!="up"{a.layout.pointer=Some(p);}
    true
}

pub(super) fn stop_drag(a:&mut App){
    finish_pointer(a);
    if a.layout.selection.as_ref().is_some_and(|s|!s.active()){a.layout.selection=None;}
    if let Some(s)=&mut a.layout.selection{s.track.edge=None;s.track.released=true;}
}

pub(super) fn tick(a:&mut App)->bool{
    if a.layout.pointer.as_ref().is_some_and(|p|!native_drag(a) || p.area!=a.viewport ||
        !a.window().is_some_and(|i|a.wins[i].id==p.id)){finish_pointer(a);}
    let Some((down,next))=a.layout.selection.as_ref().and_then(|s|s.track.edge) else{return false};
    if Instant::now()<next{return false}
    a.layout.selection.as_mut().unwrap().track.edge=Some((down,Instant::now()+Duration::from_millis(120)));
    step(a,down);
    true
}
pub(super) fn select_text(a:&mut App,input:&Event)->bool {
    use event::MouseButton::Left;
    use MouseEventKind::*;
    if client_pointer(a,input){return true}
    let local=!a.layout.text_area.is_empty();
    let r=if local{a.layout.text_area}else{a.viewport};
    match input {
        Event::Mouse(m) if local && m.kind==Down(Left) && r.contains((m.column,m.row).into())=>{
            a.layout.selection=None;
            if a.buttons.iter().any(|(rect,_)|rect.contains((m.column,m.row).into())){return false}
            let anchor=(m.row,m.column);
            a.layout.selection=Some(Selection{track:Track::default(),bounds:r,click:false,id:String::new(),area:r,anchor,end:anchor,frozen:None});
            true
        }
        Event::Mouse(m) if m.kind==Down(Left) && a.layout.find.is_none()
            && matches!(a.page,Page::Home|Page::Conversation) && r.contains((m.column,m.row).into())=>{
            let Some(w)=a.window().and_then(|i|a.wins.get(i)) else{return false};
            let anchor=(m.row,m.column);
            a.layout.selection=Some(Selection{track:Track::default(),bounds:r,click:m.modifiers.is_empty(),id:w.id.clone(),area:r,anchor,end:anchor,frozen:None});
            true
        }
        Event::Mouse(m) if matches!(m.kind,ScrollUp|ScrollDown) && a.layout.selection.as_ref().is_some_and(|s|!s.track.released)=>{
            if local{a.layout.selection=None;return false}
            step(a,m.kind==ScrollDown);
            true
        }
        Event::Mouse(m) if matches!(m.kind,Drag(Left)|Up(Left))=>{
            let Some(s)=&mut a.layout.selection else{return false};
            let area=s.area;
            s.end=(m.row.clamp(area.y,area.bottom()-1),m.column.clamp(s.bounds.x,s.bounds.right()-1));
            s.track.released=m.kind==Up(Left);
            if !s.track.released{s.click=false;}
            let edge=if m.row<=area.y{Some(false)}else if m.row>=area.bottom()-1{Some(true)}else{None};
            if local || s.track.released || edge.is_none(){s.track.edge=None}
            else if s.track.edge.map(|v|v.0)!=edge{s.track.edge=edge.map(|d|(d,Instant::now()+Duration::from_millis(250)))}

            if m.kind==Up(Left) && !s.active() {
                let s=a.layout.selection.take().unwrap();
                if s.click && m.modifiers.is_empty() && r==area && s.anchor==(m.row,m.column)
                    && matches!(a.page,Page::Home|Page::Conversation) {
                    if let Some(i)=a.window().filter(|&i|a.wins[i].id==s.id) {
                        if !a.typing {
                            if let Some((line,hit))=s.frozen.as_ref().and_then(|b|reader::link_at(b,s.bounds,m.column,m.row)){
                                if reader::open_link(a,&line,hit){return true}
                            }
                            a.open_conversation(i);
                            if let Err(e)=a.enable_typing(i){a.note=format!("Read only. {e}");}
                        }
                        let w=&a.wins[i];
                        if a.typing && crate::adapters::pointer(&w.kind).click && w.mouse_mode && w.alive && !w.output_unavailable
                            && w.external.is_none() && a.at_live_edge() && w.displayed_scroll==0
                            && w.screen.as_ref().is_some_and(|p|p.screen().size()==(r.height,r.width)) {
                            let (x,y)=(m.column-r.x+1,m.row-r.y+1);
                            let click=format!("\x1b[<0;{x};{y}M\x1b[<0;{x};{y}m");
                            if let Err(e)=a.host.input(&w.id,click.as_bytes()){a.note=e.to_string();}
                        }
                    }
                }
            }
            true
        }
        Event::Key(k) if k.kind==KeyEventKind::Release=>false,
        Event::Key(k) if !a.typing && k.code==K::Char('m') && k.modifiers.is_empty()
            && a.layout.selection.as_ref().is_some_and(|s|s.active() && !s.id.is_empty())=>{
            let path=a.layout.selection.take().unwrap().text().replace("\r\n","");
            if !reader::open_link(a,path.trim(),0){a.note="Select a readable file path in this project.".into()}
            true
        }
        Event::Key(k) if a.layout.selection.as_ref().is_some_and(Selection::active)
            && k.modifiers==Mod::CONTROL && matches!(k.code,K::Char('c'|'C'))=>{
            let text=a.layout.selection.as_ref().unwrap().text();
            if text.is_empty(){
                a.note="No continuous text available. Select again.".into();
                a.layout.selection=None;
                return true
            }else {
                if let Err(e)=copy(&text){a.note=e.to_string();return true}
                a.note="Copied".into();
            }
            a.layout.selection=None;
            true
        }
        Event::Key(k) if k.code==K::Esc && a.layout.selection.take().is_some()=>{
            // Clear the selection without consuming the first half of AGY's rewind gesture.
            !(a.typing && !local && matches!(a.page,Page::Conversation)
                && a.layout.find.is_none() && k.modifiers.is_empty()
                && a.window().is_some_and(|i|a.wins[i].kind=="agy"))
        }
        _=>{a.layout.selection=None;false}
    }
}

pub(super) fn draw_selection(f:&mut Frame,a:&mut App){
    let Some(s)=&a.layout.selection else{return};
    let local=s.id.is_empty();
    if (local && a.layout.text_area!=s.area) || (!local && (a.viewport!=s.area || !matches!(a.page,Page::Home|Page::Conversation)
        || !a.window().and_then(|i|a.wins.get(i)).is_some_and(|w|w.id==s.id))){
        a.layout.selection=None;
        return
    }
    let offset=if local{0}else{
        let w=&a.wins[a.window().unwrap()];
        if w.external.is_some(){a.scroll}else{w.displayed_scroll+a.pan.offset}
    };
    let s=a.layout.selection.as_mut().unwrap();
    // Capture once, on pointer down. A streaming reply must not move the text under the pointer.
    let b=f.buffer_mut();
    if s.track.offset!=Some(offset as i32) || s.track.client.is_some(){
        let mut image=ratatui::buffer::Buffer::empty(s.area);
        for y in s.area.y..s.area.bottom(){
            for x in s.area.x..s.area.right(){image[(x,y)].clone_from(&b[(x,y)]);}
        }
        if s.frozen.is_none(){s.set_bounds(&image); }
        s.end.1=s.end.1.clamp(s.bounds.x,s.bounds.right()-1);
        s.capture(image,offset as i32);
    }
    // Keep the click snapshot for links, but a missing mouse-up must not stall live output.
    if !local && !s.active(){return}
    let frozen=s.frozen.as_ref().unwrap();
    for y in s.area.y..s.area.bottom(){
        let span=if s.track.body.is_some_and(|(lo,hi)|!(lo..=hi).contains(&i32::from(y))){
            0..0
        }else{s.span(i32::from(y)+s.track.top)};
        for x in s.area.x..s.area.right(){
            // Keep the copied text stable, but let live output outside the selection advance.
            if !local && s.track.released && !span.contains(&x){continue}
            b[(x,y)].clone_from(&frozen[(x,y)]);
            if span.contains(&x){b[(x,y)].modifier.toggle(Modifier::REVERSED);}
        }
    }
    if s.active() {
        let r=f.area();
        let bar=Rect::new(r.x,r.bottom()-1,r.width,1);
        f.render_widget(ratatui::widgets::Clear,bar);
        let hints=[("Ctrl+C","Copy"),("Esc","Cancel"),("M","Open file"),("Drag+wheel","Extend")];
        footer(f,bar,&hints[..if local || a.typing{2}else{4}],a.color);
    }
}

#[test]
fn fixed_client_footer_does_not_replace_scrolled_rows(){
    let area=Rect::new(0,0,12,6);
    let mut s=Selection{track:Track::default(),bounds:area,click:false,id:String::new(),area,anchor:(4,4),end:(0,0),frozen:None};
    for start in [2,0]{
        let mut b=ratatui::buffer::Buffer::empty(area);
        for i in 0..5{b.set_string(0,i,format!("row {}",i+start),Style::default());}
        b.set_string(0,5,"footer",Style::default());
        s.track.client=Some(false);
        s.capture(b,0);
    }
    assert_eq!(s.text(),(0..7).map(|i|format!("row {i}")).collect::<Vec<_>>().join("\r\n"));
}

#[test]
fn client_drag_skips_repainted_chrome_in_both_directions(){
    let area=Rect::new(4,2,40,13);
    for down in [true,false]{
        let anchor=if down{(3,4)}else{(9,43)};
        let mut s=Selection{track:Track::default(),bounds:area,click:false,id:String::new(),area,anchor,end:anchor,frozen:None};
        for n in 0..=4{
            let start=if down{3*n}else{12-3*n};
            let mut b=ratatui::buffer::Buffer::empty(area);
            b.set_string(4,2,"header",Style::default());
            for i in 0..7{b.set_string(4,3+i,format!("line {}",start+i),Style::default());}
            for (i,text) in ["Back to bottom","\u{2500}\u{2500}","\u{203a} Ask Codex to do anything","\u{2500}\u{2500}",&format!("usage {n}")].iter().enumerate(){
                b.set_string(4,10+i as u16,*text,Style::default());
            }
            s.track.client=Some(down);
            s.capture(b,0);
        }
        s.end=if down{(14,43)}else{(2,4)};
        assert_eq!(s.text(),(0..19).map(|i|format!("line {i}")).collect::<Vec<_>>().join("\r\n"));
    }
}

#[test]
fn across_pages_in_both_directions(){
    let area=Rect::new(4,2,12,5);
    let frame=|start:u16|{
        let mut b=ratatui::buffer::Buffer::empty(area);
        for i in 0..5 {b.set_string(4,2+i,format!("行{}",start+i),Style::default());}
        b
    };
    for client in [false,true]{
        let mut s=Selection{track:Track::default(),bounds:area,click:false,id:String::new(),area,anchor:(6,7),end:(2,4),frozen:None};
        s.capture(frame(6),0);
        for n in [3,6]{
            if client{s.track.client=Some(false)}
            s.capture(frame(6-n),if client{0}else{i32::from(n)});
        }
        assert_eq!(s.text(),(0..=10).map(|i|format!("行{i}")).collect::<Vec<_>>().join("\r\n"));
        if client{s.track.client=Some(true)}
        s.capture(frame(3),if client{0}else{3});
        assert!(s.text().starts_with("行3\r\n行4"));
    }
}

#[test]
fn copy_only_the_originating_codex_pane(){
    let area=Rect::new(4,2,22,5);
    let mut b=ratatui::buffer::Buffer::empty(area);
    for y in 2..7 { b.set_string(4,y,"Left│中文│Right",Style::default()); }
    for (x,end,expected) in [(4,7,"Left"),(9,12,"中文"),(14,18,"Right")] {
        let mut s=Selection{track:Track::default(),bounds:area,click:false,id:String::new(),area,anchor:(4,end),end:(2,x),frozen:None};
        s.set_bounds(&b);
        s.frozen=Some(b.clone());
        assert_eq!(s.text(),[expected;3].join("\r\n"));
    }
}

#[test]
fn reverse_selection_preserves_unicode_and_excludes_panel_padding(){
    let area=Rect::new(4,2,9,2);
    let mut b=ratatui::buffer::Buffer::empty(area);
    b.set_string(4,2,"a中文",Style::default());
    b.set_string(4,3,"b文c",Style::default());
    let s=Selection{track:Track::default(),bounds:area,click:false,id:String::new(),area,anchor:(3,5),end:(2,6),frozen:Some(b)};
    assert_eq!(s.text(),"中文\r\nb文");
}

impl Layout {
    fn pin(&mut self, id: Option<String>) {
        self.pinned = id;
        self.pane = None;
        self.offset = 0;
        self.limit = 0;
        self.pan = ViewportPan::default();
    }

    pub fn load(&mut self, state: &Path) -> Result<Option<u16>> {
        let path = state.join("layout.sqlite3");
        if !path.is_file() { return Ok(None); }
        let db = Connection::open_with_flags(path,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let (width, pinned, selected) = db.query_row(
            "SELECT width,pinned,selected FROM layout WHERE slot=1", [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        self.pin(pinned);
        self.restore = selected;
        Ok(width)
    }

    pub fn snapshot(&mut self,id:String,requested:usize,s:crate::host::Snapshot) {
        if self.pinned.as_ref()!=Some(&id) || requested!=self.offset { return }
        let mut p=vt100::Parser::new(s.rows.max(1),s.cols.max(1),0);
        p.process(&s.data);
        self.limit=s.max_scroll.unwrap_or(s.scroll);
        self.offset=s.scroll;
        self.pane=Some(p);
    }

    pub fn wheel(&mut self,down:bool){
        self.pan.slide(&mut self.offset,self.limit,down,3);
    }
}

pub(super) fn save(a:&App)->Result<()> {
    let db=Connection::open(a.state.join("layout.sqlite3"))?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS layout(slot INTEGER PRIMARY KEY,width INTEGER,pinned TEXT,selected TEXT)")?;
    let selected=a.window().map(|i|&a.wins[i]).filter(|w|w.external.is_none() && w.visible).map(|w|&w.id);
    db.execute("INSERT OR REPLACE INTO layout VALUES (1,?,?,?)",rusqlite::params![a.sidebar_width,a.layout.pinned,selected])?;
    Ok(())
}

fn native(a:&App,id:&str)->Option<usize>{
    a.wins.iter().position(|w|w.visible && w.external.is_none() && w.id==id && (!w.secretary || w.alive))
}

pub(super) fn roster(a:&mut App) {
    if let Some(id)=a.layout.restore.take(){
        if let Some(i)=native(a,&id){
            if matches!(a.page,Page::Home) && !a.typing && a.selected==Node::Secretary{
                a.navigate(if a.wins[i].secretary{Node::Secretary}else{Node::Window(i)});
            }
        }
    }
    if a.layout.pinned.as_ref().is_some_and(|id|native(a,id).is_none()){
        a.layout.pin(None);
    }
}

pub(super) fn split(f:&mut Frame,a:&mut App,right:&mut Rect){
    a.layout.area=Rect::default();
    if a.compact || right.height<16 || !matches!(a.page,Page::Home|Page::Conversation) {return}
    let Some(i)=a.layout.pinned.as_ref().and_then(|id|native(a,id)) else{return};
    if a.window()==Some(i) || a.window().is_none(){return}
    let h=right.height/2;
    right.height-=h;
    let r=Rect::new(right.x,right.bottom(),right.width,h);
    a.layout.area=r;
    let w=&a.wins[i];
    let label=if w.secretary{"Secretary"}else{&a.projects[w.p].0};
    let title=format!(" Pinned | {label} / {} {} | Read only ",a.display_name(w),w.role);
    let block=panel(&title,a.color);
    let area=block.inner(r);
    f.render_widget(block,r);
    if let Some(p)=&a.layout.pane{
        grid_window(f,area,p.screen(),a.color,true,&mut a.layout.pan,a.layout.offset>0);
    }else{f.render_widget(Paragraph::new("Loading pinned conversation..."),area);}
}

type Captured = Result<(Vec<String>,bool)>;
pub(super) struct Find {
    rx: mpsc::Receiver<Captured>,
    loading: bool,
    lines:Vec<String>,
    hits:Vec<usize>,
    selected:usize,
    query:String,
    notice:String,
    truncated:bool,
}

// Locate the match in original graphemes. Lowercasing can change byte length.
fn excerpt(text:&str,query:&str,width:usize)->String{
    if query.is_empty() || Span::raw(text).width()<=width{return fit_label(text,width)}
    let Some(hit)=text.to_lowercase().find(&query.to_lowercase()) else{return fit_label(text,width)};
    let mut lowered=0;
    let mut at=0;
    for (idx,g) in text.grapheme_indices(true){
        lowered+=g.to_lowercase().len();
        if lowered>hit{at=idx;break}
    }
    let mut available=width.saturating_sub(Span::raw(query).width()+4).min(width/3);
    for (idx,g) in text[..at].grapheme_indices(true).rev(){
        let w=Span::raw(g).width();
        if w>available{break}
        available-=w;
        at=idx;
    }
    if at==0{return fit_label(text,width)}
    fit_label(&format!("..{}",&text[at..]),width)
}

impl Find {
    fn start(state:PathBuf,id:String)->Result<Self>{
        let (tx,rx)=mpsc::channel();
        std::thread::Builder::new().name("maid-find".into()).spawn(move||{
            let _=tx.send(Host::negotiated_existing(&state).and_then(|h|h.retained_lines(&id)));
        })?;
        Ok(Self{rx,loading:true,lines:vec![],hits:vec![],selected:0,query:String::new(),notice:String::new(),truncated:false})
    }

    pub fn poll(&mut self)->bool{
        if !self.loading{return false}
        match self.rx.try_recv(){
            Err(mpsc::TryRecvError::Empty)=>return false,
            Ok(Ok((lines,cut)))=>{self.lines=lines;self.truncated=cut;self.filter();}
            _=>self.notice="History unavailable. Check the background host.".into()
        }
        self.loading=false;
        true
    }

    fn filter(&mut self){
        let q=self.query.to_lowercase();
        self.hits=self.lines.iter().enumerate().filter_map(|(i,line)|
            (!line.trim().is_empty() && (q.is_empty()||line.to_lowercase().contains(&q))).then_some(i)).collect();
        self.selected=0;
    }
    pub fn shift(&mut self,down:bool,n:usize){
        self.selected=if down{self.selected.saturating_add(n).min(self.hits.len().saturating_sub(1))}
            else{self.selected.saturating_sub(n)};
    }
    pub fn paste(&mut self,s:&str){
        self.query.extend(s.chars().filter(|c|!c.is_control()).take(256usize.saturating_sub(self.query.chars().count())));
        self.filter();
    }
    pub fn draw(&self,f:&mut Frame,r:Rect,color:bool){
        let block=panel(" Find in terminal | Snapshot ",color);
        let inner=block.inner(r);
        f.render_widget(block,r);
        if inner.is_empty(){return}
        let line=|y|Rect::new(inner.x,y,inner.width,1);
        let n=if self.hits.is_empty(){0}else{self.selected+1};
        let head=format!("{n}/{}{} > {}",self.hits.len(),if self.truncated{" (recent only)"}else{""},self.query);
        f.render_widget(Paragraph::new(head).style(themed(color,Color::Cyan)),line(inner.y));
        if inner.height<2{return}
        let cap=usize::from(inner.height.saturating_sub(2));
        let start=(self.selected+1).saturating_sub(cap);
        for (pos,&idx) in self.hits.iter().enumerate().skip(start).take(cap){
            let st=if pos==self.selected{themed(color,Color::Cyan).add_modifier(Modifier::REVERSED)}else{Style::default()};
            let label=excerpt(&self.lines[idx],&self.query,inner.width as usize);
            f.render_widget(Paragraph::new(label).style(st),line(inner.y+1+(pos-start) as u16));
        }
        let msg=if self.loading{"Reading terminal history..."}else if !self.notice.is_empty(){&self.notice}
            else if self.hits.is_empty(){"No matches"}else{"Newest first | Copy includes the complete logical line"};
        f.render_widget(Paragraph::new(msg).style(themed(color,Color::Gray)),line(inner.bottom()-1));
    }
}

#[cfg(windows)]
pub(super) fn copy(text:&str)->Result<()>{
    copy_to_window(text,unsafe {winapi::um::wincon::GetConsoleWindow()})
}
#[cfg(windows)]
fn copy_to_window(text:&str,owner:winapi::shared::windef::HWND)->Result<()>{
    use winapi::um::{winbase::*,winuser::*};
    ensure!(!text.contains('\0'),"Cannot copy embedded NUL");
    let units:Vec<u16>=text.encode_utf16().chain([0]).collect();
    // Publish CF_UNICODETEXT explicitly. clip.exe guesses the input code page.
    unsafe {
        ensure!(!owner.is_null(),"Console window unavailable");
        let mem=GlobalAlloc(GMEM_MOVEABLE,units.len()*2);
        ensure!(!mem.is_null(),"Clipboard allocation failed");
        let dst=GlobalLock(mem).cast::<u16>();
        if dst.is_null(){GlobalFree(mem);anyhow::bail!("Clipboard allocation failed")}
        std::ptr::copy_nonoverlapping(units.as_ptr(),dst,units.len());
        GlobalUnlock(mem);
        let mut opened=false;
        for _ in 0..5 {
            if OpenClipboard(owner)!=0 {opened=true;break}
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let transferred=opened && EmptyClipboard()!=0 && !SetClipboardData(CF_UNICODETEXT,mem).is_null();
        if opened {CloseClipboard();}
        if !transferred {GlobalFree(mem);anyhow::bail!("Clipboard unavailable")}
    }
    Ok(())
}
#[cfg(all(test,windows))]
#[test]
#[ignore = "run alone: creates a private Windows clipboard in a subprocess"]
fn isolated_unicode_clipboard()->Result<()>{
    use winapi::um::{winbase::*,winuser::*};
    use std::ptr::{null,null_mut};
    if std::env::var_os("MAID_PRIVATE_CLIP_TEST").is_none(){
        let status=std::process::Command::new(std::env::current_exe()?)
            .args(["--ignored","isolated_unicode_clipboard","--nocapture"])
            .env("MAID_PRIVATE_CLIP_TEST","1").status()?;
        ensure!(status.success(),"Clipboard subprocess failed");
        return Ok(())
    }
    unsafe {
        let station=CreateWindowStationW(null(),0,WINSTA_ALL_ACCESS,null_mut());
        ensure!(!station.is_null() && SetProcessWindowStation(station)!=0,"Private station unavailable");
        let desktop=CreateDesktopA(b"test\0".as_ptr().cast(),null(),null_mut(),0,0x000f01ff,null_mut());
        ensure!(!desktop.is_null() && SetThreadDesktop(desktop)!=0,"Private desktop unavailable");
        let owner=CreateWindowExA(0,b"STATIC\0".as_ptr().cast(),null(),0,0,0,1,1,HWND_MESSAGE,null_mut(),null_mut(),null_mut());
        for text in ["中文","Codex 测试 → 复制\r\n第二行 😀"] {
            copy_to_window(text,owner)?;
            assert_ne!(OpenClipboard(owner),0);
            let mem=GetClipboardData(CF_UNICODETEXT);
            assert!(!mem.is_null());
            let ptr=GlobalLock(mem).cast::<u16>();
            assert!(!ptr.is_null());
            let expected:Vec<u16>=text.encode_utf16().chain([0]).collect();
            assert!(GlobalSize(mem)>=expected.len()*2);
            assert_eq!(std::slice::from_raw_parts(ptr,expected.len()),expected);
            GlobalUnlock(mem);
            CloseClipboard();
        }
        DestroyWindow(owner);
    }
    Ok(())
}
#[cfg(not(windows))]
pub(super) fn copy(_text:&str)->Result<()>{anyhow::bail!("Clipboard requires Windows")}

pub(super) fn handle(a:&mut App,k:KeyEvent,page:usize)->Result<bool>{
    if let Some(v)=&mut a.layout.find{
        match k.code{
            K::Esc=>a.layout.find=None,
            K::Down|K::Up=>v.shift(k.code==K::Down,1),
            K::PageUp|K::PageDown=>v.shift(k.code==K::PageDown,page.max(1)),
            K::Char('c') if k.modifiers==Mod::CONTROL=>{
                if let Some(&i)=v.hits.get(v.selected){
                    v.notice=if copy(&v.lines[i]).is_ok(){"Line copied"}else{"Clipboard unavailable"}.into();
                }
            }
            K::Char(c) if !k.modifiers.intersects(Mod::CONTROL|Mod::ALT)=>v.paste(&c.to_string()),
            K::Backspace=>{let end=v.query.grapheme_indices(true).next_back().map_or(0,|(i,_)|i);v.query.truncate(end);v.filter();}
            _=>{}
        }
        return Ok(true)
    }
    if a.typing || !matches!(a.page,Page::Home|Page::Conversation){return Ok(false)}
    let Some(i)=a.window() else{return Ok(false)};
    if k.code==K::Char('f') && k.modifiers==Mod::CONTROL {
        if a.wins[i].external.is_some(){a.note="History search requires a managed conversation.".into();}
        else{a.layout.find=Some(Find::start(a.state.clone(),a.wins[i].id.clone())?);}
        return Ok(true)
    }
    if k.code==K::Char('v') && k.modifiers==Mod::ALT{
        if k.kind!=KeyEventKind::Press{return Ok(true)}
        if a.layout.pinned.is_some(){
            a.layout.pin(None);a.note="Split closed.".into();
        }else if a.wins[i].external.is_none(){
            a.layout.pin(Some(a.wins[i].id.clone()));
            a.note="Pinned. Select another conversation to compare.".into();
        }else{a.note="Pin a managed conversation.".into();}
        return Ok(true)
    }
    if k.code==K::Tab && a.layout.area.height>0{
        if let Some(other)=a.layout.pinned.as_ref().and_then(|id|native(a,id)){
            if a.wins[i].external.is_none(){
                a.layout.pin(Some(a.wins[i].id.clone()));
                a.navigate(if a.wins[other].secretary{Node::Secretary}else{Node::Window(other)});
            }
        }
        return Ok(true)
    }
    Ok(false)
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn long_search_result_shows_the_matching_text(){
        let text=format!("{} \u{4e2d}\u{6587}Test trailing context","x".repeat(160));
        let shown=excerpt(&text,"\u{4e2d}\u{6587}test",18);
        assert!(shown.contains("\u{4e2d}\u{6587}Test"));
        assert!(Span::raw(shown).width()<=18);
    }
    #[test]
    fn retained_search_joins_wrapped_unicode_and_keeps_hidden_screen_private(){
        let mut p=vt100::Parser::new(3,8,40);
        p.process("123456\u{4e2d}abc\r\nsecond\r\nthird\r\nfourth".as_bytes());
        let (lines,cut)=p.screen().retained_lines(1024);
        assert!(!cut);
        assert_eq!(lines,["fourth","third","second","123456\u{4e2d}abc"]);
        assert!(p.screen().retained_lines(10).1);
        assert_eq!(p.screen().scrollback(),0);
        p.process(b"\x1b[?1049h\x1b[Halt");
        assert!(!p.screen().retained_lines(1024).0.join("").contains("second"));
        p.process(b"\x1b[?1049l");
        assert_eq!(p.screen().retained_lines(1024).0,lines);
    }
}
