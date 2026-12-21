//! Read-only terminal document viewer. Never run embedded Markdown or TeX.
use super::*;
use std::fs;
#[path="reader_format.rs"] mod formats;
use formats::Format;

struct FileEntry { path: PathBuf, directory: bool }
pub(super) struct View {
    root: PathBuf,
    dir: PathBuf,
    entries: Vec<FileEntry>,
    index: usize,
    document: Option<(String,String)>,
    source: bool,
    rows: Vec<Line<'static>>,
    width: u16,
    offset: usize,
    limit: usize,
    return_chat: Option<bool>,
    format: Format,
    chat_focus: bool,
    pub(super) chat: Rect,
}

fn clean(s:&str)->String{
    s.chars().filter(|c|!c.is_control() || *c=='\n' || *c=='\t').collect::<String>().replace('\t',"    ")
}

impl View {
    fn new(root:&Path)->Result<Self>{
        let root=root.canonicalize()?;
        let mut v=Self{dir:root.clone(),root,entries:vec![],index:0,document:None,
            source:false,rows:vec![],width:0,offset:0,limit:0,return_chat:None,format:Format::Markdown,
            chat_focus:false,chat:Rect::default()};
        v.browse(v.root.clone())?;
        Ok(v)
    }
    fn browse(&mut self,dir:PathBuf)->Result<()>{
        ensure!(dir.starts_with(&self.root),"Outside project");
        let mut entries=vec![];
        for entry in fs::read_dir(&dir)?.flatten(){
            let Ok(t)=entry.file_type() else{continue};
            let path=entry.path();
            if t.is_dir() || (t.is_file() && Format::path(&path).is_some_and(Format::preview)){
                entries.push(FileEntry{path,directory:t.is_dir()});
            }
        }
        entries.sort_by(|a,b|b.directory.cmp(&a.directory).then(a.path.cmp(&b.path)));
        self.entries=entries;
        self.dir=dir;
        self.index=0;
        Ok(())
    }
    pub(super) fn open(&mut self,i:usize)->Result<()>{
        ensure!(self.document.is_none(),"Already reading");
        let item=self.entries.get(i).context("No Markdown file selected")?;
        let path=item.path.canonicalize()?;
        ensure!(path.starts_with(&self.root),"Outside project");
        if item.directory{return self.browse(path)}
        self.load(path)?;
        self.index=i;
        Ok(())
    }
    fn load(&mut self,path:PathBuf)->Result<()>{
        let (format,text)=formats::read(&self.root,&path)?;
        self.document=Some((clean(&path.file_name().unwrap().to_string_lossy()),clean(text.trim_start_matches('\u{feff}'))));
        self.format=format;
        self.source=!format.preview();
        self.offset=0;
        self.width=0;
        Ok(())
    }
    pub(super) fn shift(&mut self,down:bool,n:usize){
        let (pos,max)=if self.document.is_some(){(&mut self.offset,self.limit)}
            else{(&mut self.index,self.entries.len().saturating_sub(1))};
        *pos=if down{pos.saturating_add(n).min(max)}else{pos.saturating_sub(n)};
    }
    pub(super) fn draw(&mut self,f:&mut Frame,r:Rect,foot:Rect,color:bool,buttons:&mut Vec<(Rect,Click)>){
        if r.width<2 || r.height<2{return}
        f.render_widget(Block::default().style(paper(color)),r);
        let header=Rect::new(r.x,r.y,r.width,1);
        let body=Rect::new(r.x,r.y+1,r.width,r.height-1);
        let heading=themed(color,LINK).add_modifier(Modifier::BOLD);
        if let Some((name,text))=&self.document{
            if self.width!=r.width{
                self.width=r.width;
                self.rows=render(text,self.source,color,r.width);
            }
            self.limit=self.rows.len().saturating_sub(body.height as usize);
            self.offset=self.offset.min(self.limit);
            let title=format!("{} / {}   {}",if self.source{"Source"}else{"Preview"},name,self.offset+1);
            f.render_widget(Paragraph::new(title).style(heading),header);
            for (j,line) in self.rows.iter().skip(self.offset).take(body.height as usize).enumerate(){
                f.render_widget(Paragraph::new(line.clone()),Rect::new(body.x,body.y+j as u16,body.width,1));
            }
            let back=if self.return_chat.is_some(){"Chat"}else{"Files"};
            if self.return_chat.is_some(){
                let toggle=if self.chat_focus{"Document"}else{"Chat"};
                let actions=[("Esc","Back"),("Tab",toggle),("PgUp/Dn","Scroll"),("V","Source/Preview")];
                footer(f,foot,&actions[..if !self.format.preview() || self.chat_focus{3}else{4}],color)
            }
            else if !self.format.preview(){footer(f,foot,&[("Esc",back),("PgUp/Dn","Scroll")],color)}
            else{footer(f,foot,&[("Esc",back),("V","Source/Preview"),("PgUp/Dn","Scroll")],color)}
        }else{
            let title=format!("Markdown / {}",clean(&self.dir.strip_prefix(&self.root).unwrap().to_string_lossy()));
            f.render_widget(Paragraph::new(title).style(heading),header);
            if self.entries.is_empty(){f.render_widget(Paragraph::new("No Markdown files or folders here."),body);}
            let start=(self.index+1).saturating_sub(body.height as usize);
            for (j,e) in self.entries.iter().skip(start).take(body.height as usize).enumerate(){
                let row=Rect::new(body.x,body.y+j as u16,body.width,1);
                let mut style=if e.directory{heading}else{Style::default()};
                if start+j==self.index{style=style.add_modifier(Modifier::REVERSED)}
                let label=format!("{}{}",clean(&e.path.file_name().unwrap().to_string_lossy()),if e.directory{"/"}else{""});
                f.render_widget(Paragraph::new(label).style(style),row);
                buttons.push((row,Click::Document(start+j)));
            }
            footer(f,foot,&[("Enter","Open"),("Esc","Back"),("↑↓","Select")],color);
        }
    }
}

// Work from the exact frozen viewport used for selection, including local reflow.
pub(super) fn link_at(b:&ratatui::buffer::Buffer,r:Rect,x:u16,y:u16)->Option<(String,usize)>{
    let mut text=String::new();
    let mut hit=None;
    for row in y.saturating_sub(3).max(r.y)..r.bottom().min(y.saturating_add(4)){
        let mut col=r.x;
        let start=text.len();
        while col<r.right(){
            let symbol=b[(col,row)].symbol();
            let size=Span::raw(symbol).width().max(1) as u16;
            if row==y && (col..col+size).contains(&x){hit=Some(text.len())}
            text.push_str(symbol);
            col+=size;
        }
        let end=text.trim_end_matches(' ').len();
        if end+1<text.len() || end<=start{text.push('\n')}
        else if end<text.len(){text.truncate(end)}
    }
    let hit=hit?;
    if !text.is_char_boundary(hit) || hit>=text.len() || text[hit..].starts_with('\n'){return None}
    let left=text[..hit].rfind('\n').map_or(0,|i|i+1);
    let line=text[left..].split('\n').next()?;
    Some((line.into(),hit-left))
}

fn resolve(root:&Path,line:&str,hit:usize)->Option<PathBuf>{
    if !line.is_char_boundary(hit){return None}
    for (dot,_) in line.match_indices('.'){
        let ext=line[dot+1..].split(|c:char|!c.is_ascii_alphanumeric()).next()?;
        if Format::extension(ext).is_none(){continue}
        let end=dot+1+ext.len();
        let tail=&line[end..];
        if tail.starts_with(['/', '\\', '_','-']) || tail.strip_prefix('.')
            .is_some_and(|s|s.starts_with(|c:char|c.is_alphanumeric() || c=='_')){continue}
        if end<=hit || end-hit>1024{continue}
        let prefix=&line[..end];
        let start=prefix.rfind(['\x60','"','\'','(','<','[','（','“','：','，','。','│','|','\n','\t','>','=',']',')']).map_or(0,|i|i+prefix[i..].chars().next().unwrap().len_utf8());
        if start>hit || end-start>1024{continue}
        let chunk=&prefix[start..];
        for pos in std::iter::once(0).chain(chunk.match_indices(' ').map(|(i,_)|i+1)).take(32){
            let raw=chunk[pos..].trim_start();
            if end-raw.len()>hit{break}
            let raw=raw.strip_prefix("file:///").unwrap_or(raw);
            let raw=if raw.starts_with('/') && raw.as_bytes().get(2)==Some(&b':'){&raw[1..]}else{raw};
            let decoded=raw.replace("%20"," ");
            let path=Path::new(&decoded);
            if decoded.contains("://") || decoded.starts_with(['\\','/']) || decoded.contains("..\\") || decoded.contains("../"){break}
            if decoded.contains(':') && (!path.is_absolute() || decoded.matches(':').count()!=1){continue}
            if path.is_absolute() && !path.starts_with(root) && !path.starts_with(root.to_string_lossy().trim_start_matches(r"\\?\")){break}
            let Ok(actual)=root.join(path).canonicalize() else{continue};
            if actual.starts_with(root.canonicalize().ok()?) && actual.is_file(){return Some(actual)}
        }
    }
    None
}

pub(super) fn open_link(a:&mut App,line:&str,hit:usize)->bool{
    let Some(p)=a.project() else{return false};
    let root=a.projects[p].1.clone();
    let Some(path)=resolve(&root,line,hit) else{return false};
    let result=(||->Result<()>{
        let mut view=View::new(&root)?;
        view.load(path)?;
        view.return_chat=Some(matches!(a.page,Page::Conversation));
        a.release_input()?;
        a.page=Page::Reader(view);
        a.note.clear();
        Ok(())
    })();
    if let Err(e)=result{a.note=format!("Cannot read file: {e}")}
    true
}

// The focused local frontend may fit a fullscreen client to the chat pane.
pub(super) fn split(f:&mut Frame,a:&mut App,mut doc:Rect,foot:Rect)->bool{
    let Some(i)=a.window() else{return false};
    if !matches!(a.page,Page::Reader(_)){return false}
    let caption=a.caption(&a.wins[i]);
    let Page::Reader(v)=&mut a.page else{return false};
    if v.return_chat.is_none() || v.document.is_none(){return false}
    a.layout.area=Rect::default();
    let mut chat=doc;
    if doc.width>=80{
        chat.width=doc.width*9/20;
        doc.x+=chat.width;
        doc.width-=chat.width;
    }else if doc.height>=22{
        chat.height=doc.height*2/5;
        doc.y+=chat.height;
        doc.height-=chat.height;
    }else if v.chat_focus{doc=Rect::default()}else{chat=Rect::default()}
    v.chat=chat;
    let border=|active|themed(a.color,if active{BRIGHT}else{PASSIVE_BORDER});
    if !chat.is_empty(){
        let w=&a.wins[i];
        let exited=w.external.is_none() && !w.managed_live();
        let state=if exited{"CLIENT EXITED"}
            else if w.output_unavailable{"Output unavailable"}else{"Read only"};
        let title=if exited{format!(" CLIENT EXITED | {caption} ")}else{format!(" Chat | {caption} | {state} ")};
        let block=panel(&title,a.color).border_style(border(v.chat_focus));
        let area=block.inner(chat);
        f.render_widget(block,chat);
        // Match the standalone terminal, including empty cells after reflow.
        f.render_widget(ratatui::widgets::Clear,area);
        if exited{
            let primary=if w.kind.starts_with("recovery-new-"){"[New chat]"}else{"[Restart]"};
            let mut remaining=area;
            if w.visible && area.width>=primary.len() as u16 && area.height>0 {
                let button=Rect::new(area.x,area.y,primary.len() as u16,1);
                f.render_widget(Paragraph::new(primary).style(themed(a.color,Color::Cyan)
                    .add_modifier(Modifier::REVERSED|Modifier::BOLD)),button);
                // First hit wins. Only the explicit button can start a client.
                a.buttons.push((button,Click::Restart));
                remaining.y+=1;
                remaining.height-=1;
            }
            a.buttons.push((chat,Click::Cancel));
            f.render_widget(Paragraph::new("[Open recovery]  Esc for more options.").wrap(Wrap{trim:true}),remaining);
        }else if w.external.is_some(){crate::transcript::draw_cached(f,area,&w.body,a.color,a.scroll);}
        else if let Some(p)=&w.screen{
            grid_window(f,area,p.screen(),a.color,false,&mut a.pan,w.displayed_scroll>0);
        }else{f.render_widget(Paragraph::new("Waiting for output..."),area)}
    }
    if !doc.is_empty(){
        let block=panel(" Document ",a.color).style(paper(a.color)).border_style(border(!v.chat_focus));
        a.layout.text_area=block.inner(doc);
        f.render_widget(block,doc);
        v.draw(f,a.layout.text_area,foot,a.color,&mut a.buttons);
    }else{footer(f,foot,&[("Esc","Back"),("Tab","Document")],a.color)}
    true
}

pub(super) fn handle(a:&mut App,k:KeyEvent,page:usize)->Result<bool>{
    if matches!(a.page,Page::Home) && a.layout.find.is_none() && k.modifiers.is_empty() && matches!(k.code,K::Char('m'|'M')){
        let p=a.project().context("Select a project first")?;
        let mut view=View::new(&a.projects[p].1)?;
        if a.window().is_some(){view.return_chat=Some(false)}
        a.page=Page::Reader(view);
        a.note.clear();
        return Ok(true)
    }
    let Page::Reader(v)=&mut a.page else{return Ok(false)};
    a.note.clear();
    if v.return_chat.is_some() && v.document.is_some(){
        if k.code==K::Tab{v.chat_focus=!v.chat_focus;return Ok(true)}
        if v.chat_focus && !matches!(k.code,K::Esc|K::Backspace){
            match k.code{
                K::Up|K::Down=>a.slide(k.code==K::Down,1),
                K::PageUp|K::PageDown=>a.slide(k.code==K::PageDown,page),
                _=>{}
            }
            return Ok(true)
        }
    }
    match k.code{
        K::Esc|K::Backspace=>{
            if let Some(focused)=v.return_chat.filter(|_|v.document.is_some()){a.page=if focused{Page::Conversation}else{Page::Home}}
            else if v.document.take().is_some(){v.rows.clear()}
            else if v.dir!=v.root{v.browse(v.dir.parent().unwrap().to_owned())?}
            else{a.page=Page::Home}
        }
        K::Enter if v.document.is_none()=>v.open(v.index)?,
        K::Char('v'|'V') if v.document.is_some() && v.format.preview()=>{v.source=!v.source;v.width=0;}
        K::Up|K::Down=>v.shift(k.code==K::Down,1),
        K::PageUp|K::PageDown=>v.shift(k.code==K::PageDown,page),
        K::Home|K::End=>v.shift(k.code==K::End,usize::MAX),
        _=>{}
    }
    Ok(true)
}

#[path="reader_math.rs"] mod equations;
use equations::linear as math;

// VS Code Dark 2026, scoped to the reader.
const PAPER:Color=Color::Rgb(18,19,20);
const INK:Color=Color::Rgb(187,190,191);
const LINK:Color=Color::Rgb(72,160,199);
const BRIGHT:Color=Color::Rgb(227,228,229);
const MUTED:Color=Color::Rgb(140,140,140);
const EQUATION:Color=Color::Rgb(213,203,174);
fn paper(color:bool)->Style{
    if color{Style::default().fg(INK).bg(PAPER)}else{Style::default()}
}

fn inline(mut text:&str,base:Style,color:bool,spans:&mut Vec<Span<'static>>,depth:usize){
    if depth>=6{spans.push(Span::styled(text.to_owned(),base));return}
    while let Some(i)=text.find(['*','$','\x60','[','~']){
        if i>0{spans.push(Span::styled(text[..i].to_owned(),base))}
        text=&text[i..];
        let mark=if text.starts_with("**"){"**"}else if text.starts_with("~~"){"~~"}else{&text[..1]};
        let tail=&text[mark.len()..];
        if mark=="["{
            if let Some((label,link))=tail.split_once("]("){
                if !label.contains(']'){
                    if let Some((_,rest))=link.split_once(')'){
                        spans.push(Span::styled(label.to_owned(),themed(color,LINK).add_modifier(Modifier::UNDERLINED)));
                        text=rest;continue
                    }
                }
            }
        }else if mark!="~"{
            if let Some((value,rest))=tail.split_once(mark){
                if !value.is_empty() && !(mark=="*" && value.starts_with(' ')){
                    match mark{
                        "$"=>spans.push(Span::styled(math(value),themed(color,EQUATION))),
                        "\x60"=>spans.push(Span::styled(value.to_owned(),themed(color,Color::Rgb(164,198,165)))),
                        _=>{
                            let style=match mark{
                                "**"=>base.patch(themed(color,BRIGHT)).add_modifier(Modifier::BOLD),
                                "~~"=>base.add_modifier(Modifier::CROSSED_OUT),
                                _=>base.add_modifier(Modifier::ITALIC),
                            };
                            inline(value,style,color,spans,depth+1);
                        }
                    }
                    text=rest;continue
                }
            }
        }
        spans.push(Span::styled(mark.to_owned(),base));
        text=tail;
    }
    if !text.is_empty(){spans.push(Span::styled(text.to_owned(),base))}
}

fn render(text:&str,source:bool,color:bool,width:u16)->Vec<Line<'static>>{
    let mut rows=vec![];
    let mut code=false;
    let mut display=false;
    let mut pending=String::new();
    for line in text.lines(){
        let normalized;
        let line=if !source && !code && !line.contains('\x60') && line.contains('\\'){
            normalized=line.replace("\\(","$").replace("\\)","$").replace("\\[","$$").replace("\\]","$$");
            normalized.as_str()
        }else{line};
        let t=line.trim_start();
        let mut spans=vec![];
        let mut prefix=String::new();
        let rail=themed(color,MUTED);
        let formula=themed(color,EQUATION);
        let mono=themed(color,Color::Rgb(164,198,165));
        if source{spans.push(Span::raw(line.to_owned()))}
        else if t.starts_with("~~~") || t.starts_with("\x60\x60\x60"){
            code=!code;
            spans.push(Span::styled(t[3..].to_owned(),mono));
        }else if code{spans.push(Span::styled(line.to_owned(),mono))}
        else if display || t.starts_with("$$"){
            let body=if display{t}else{&t[2..]};
            display=!body.trim_end().ends_with("$$");
            let expr=body.trim_end().strip_suffix("$$").unwrap_or(body).trim();
            if !pending.is_empty(){pending.push(' ')}
            pending.push_str(expr);
            if display{continue}
            let expression=std::mem::take(&mut pending);
            let mut rendered=vec![];
            for part in expression.split("\\\\"){
                let part=part.trim().replace("&=","=");
                if let Some(lines)=equations::display(&part,width as usize){rendered.extend(lines)}
                else{rendered.clear();break}
            }
            if !rendered.is_empty(){
                rows.extend(rendered.into_iter().map(|s|Line::styled(s,formula)));
                continue
            }
            spans.push(Span::styled(math(&expression),formula))
        }else{
            let mut body=line;
            while let Some(rest)=body.trim_start().strip_prefix('>'){
                if prefix.len()<16{prefix.push_str("│ ")}
                body=rest.strip_prefix(' ').unwrap_or(rest);
            }
            let indent=(body.len()-body.trim_start().len()).min(12);
            prefix.push_str(&" ".repeat(indent));
            if !prefix.is_empty(){spans.push(Span::styled(prefix.clone(),rail))}
            body=body.trim_start();
            let mut base=Style::default();
            if body.starts_with('#') && body.trim_start_matches('#').starts_with(' '){
                body=body.trim_start_matches('#').trim_start();
                base=themed(color,LINK).add_modifier(Modifier::BOLD);
            }else if matches!(body.trim_end(),"---"|"***"|"___"){
                spans.push(Span::styled("─".repeat((width as usize).saturating_sub(Span::raw(&prefix).width())),rail));
                body="";
            }else{
                let digits=body.bytes().take_while(u8::is_ascii_digit).count();
                let (label,n)=if ["- ","* ","+ "].iter().any(|p|body.starts_with(*p)){
                    ("• ",2)
                }else if digits>0 && body[digits..].starts_with(". "){(&body[..digits+2],digits+2)}
                else{("",0)};
                if n>0{
                    spans.push(Span::styled(label.to_owned(),themed(color,MUTED)));
                    prefix.push_str(&" ".repeat(n.min(12)));
                    body=&body[n..];
                }
            }
            inline(body,base,color,&mut spans,0);
        }
        let mut row=Line::default();
        let mut used=0;
        for span in spans{
            let mut chunk=String::new();
            for g in span.content.graphemes(true){
                let n=Span::raw(g).width();
                if used+n>width as usize && used>0{
                    row.spans.push(Span::styled(std::mem::take(&mut chunk),span.style));
                    rows.push(std::mem::take(&mut row));
                    used=0;
                    let pad=Span::raw(&prefix).width();
                    if pad>0 && pad+n<=width as usize{
                        row.spans.push(Span::styled(prefix.clone(),rail));
                        used=pad;
                    }
                }
                chunk.push_str(g);
                used+=n;
            }
            if !chunk.is_empty(){row.spans.push(Span::styled(chunk,span.style))}
        }
        rows.push(row);
    }
    if display{rows.push(Line::raw(format!("$$${pending}")))}
    rows
}

#[cfg(test)]
mod tests{
    use super::*;
    #[test]
    fn browser_and_links_respect_whole_document_names()->Result<()> {
        let root=std::env::temp_dir().join(format!("maid-formats-{}-{}",std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
        fs::create_dir(&root)?;
        for name in ["report.md","report.md.txt","guide.MARKDOWN","report.md.exe","page.html"] {
            fs::write(root.join(name),"# Example")?;
        }
        let mut view=View::new(&root)?;
        assert_eq!(view.entries.len(),2);
        let index=view.entries.iter().position(|e|e.path.ends_with("guide.MARKDOWN")).unwrap();
        view.open(index)?;
        assert!(!view.source);
        for (line,expected) in [("report.md.","report.md"),("report.md.txt","report.md.txt"),
                                ("guide.MARKDOWN:12","guide.MARKDOWN"),("page.html","page.html")] {
            let path=resolve(&root,line,1).unwrap();
            assert!(path.ends_with(expected));
            view.load(path)?;
            assert_eq!(view.source,matches!(expected,"report.md.txt"|"page.html"));
        }
        assert!(resolve(&root,"report.md.exe",1).is_none());
        assert!(view.load(root.join("report.md.exe")).is_err());
        fs::write(root.join("report.md"),b"\0binary")?;
        assert!(view.load(root.join("report.md")).is_err());
        fs::File::create(root.join("report.md"))?.set_len(2_097_153)?;
        assert!(view.load(root.join("report.md")).is_err());
        assert_eq!(view.document.unwrap().0,"page.html");
        fs::remove_dir_all(root)?;
        Ok(())
    }
    #[test]
    fn heading_style_stays_on_header_row(){
        use ratatui::backend::TestBackend;
        let mut v=View::new(Path::new(env!("CARGO_MANIFEST_DIR"))).unwrap();
        v.document=Some(("test.md".into(),"正文 English\n**bold** normal\n[link](a.md)".into()));
        let mut term=Terminal::new(TestBackend::new(48,10)).unwrap();
        for source in [false,true]{
            v.source=source;
            v.width=0;
            term.draw(|f|v.draw(f,Rect::new(1,1,46,8),Rect::new(0,9,48,1),true,&mut vec![])).unwrap();
            let b=term.backend().buffer();
            assert_eq!(b[(1,1)].fg,LINK);
            for x in [1,6]{
                assert_eq!(b[(x,2)].fg,INK);
                assert_eq!(b[(x,2)].bg,PAPER);
                assert!(!b[(x,2)].modifier.contains(Modifier::BOLD));
            }
            if !source{
                assert!(b[(1,3)].modifier.contains(Modifier::BOLD));
                assert_eq!(b[(6,3)].fg,INK);
                assert_eq!(b[(1,4)].fg,LINK);
            }
        }
    }
    #[test]
    fn quoted_notes_have_rails_and_inline_styles(){
        let rows=render("> 1. **重点**：正文\n>   - **说明** 和 `code`\n---",false,true,24);
        assert_eq!(rows[0].to_string(),"│ 1. 重点：正文");
        assert!(rows[0].spans.iter().any(|s|s.content=="重点" && s.style.add_modifier.contains(Modifier::BOLD)));
        assert_eq!(rows[0].spans.last().unwrap().style,Style::default());
        assert_eq!(rows[1].to_string(),"│   • 说明 和 code");
        assert_eq!(rows[2].to_string(),"─".repeat(24));
        let narrow=render("> 1. 这是一个测试段落",false,true,10);
        assert!(narrow.len()>1 && narrow.iter().all(|l|l.width()<=10 && l.to_string().starts_with('│')));
    }
    #[test]
    fn links_use_visual_columns_and_stay_in_project(){
        let r=Rect::new(3,2,10,2);
        let mut b=ratatui::buffer::Buffer::empty(r);
        b.set_string(3,2,"文档 12345",Style::default());
        b.set_string(3,3,"6.md",Style::default());
        let (line,hit)=link_at(&b,r,4,2).unwrap();
        assert_eq!(line.trim(),"文档 123456.md");
        assert_eq!(hit,0);
        let root=Path::new(env!("CARGO_MANIFEST_DIR"));
        assert!(resolve(root,"see (src/reader.rs:10)",8).is_some());
        assert!(resolve(root,"../README.md",4).is_none());
        assert!(resolve(root,"https://example.com/a.md",12).is_none());
        assert!(resolve(root,"src/reader.rs and text",18).is_none());
    }
    #[test]
    fn mathematical_notation_and_dark_theme(){
        let doc=r"\[V_j^{(l)} = \sum_{i \in R(j)} w_{k(j,i)}^{(l)}\, \varphi_{\mathrm{sg}} \tag{1}\]";
        let lines=render(doc,false,true,80);
        let text=lines.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n");
        assert_eq!(lines.len(),3,"{text}");
        for symbol in ["(l)","∑","∈","φ","sg","(1)"]{assert!(text.contains(symbol),"{text}")}
        assert!(!text.contains(['\\','^','_','$']));
        assert_eq!(math(r"V_j^{(l)}"),"Vⱼ⁽ˡ⁾");
        assert_eq!(render(r"\(\theta_j\)",false,true,32)[0].to_string(),"θⱼ");
        assert_eq!(paper(true).bg,Some(Color::Rgb(18,19,20)));
        assert_eq!(paper(false),Style::default());
    }
    #[test]
    #[ignore = "optional local Markdown fixture"]
    fn local_formula_check(){
        let input=fs::read_to_string(std::env::var_os("MAID_MATH_FIXTURE").unwrap()).unwrap();
        let mut count=0;
        for s in input.lines().filter(|s|s.starts_with("$$") && s.ends_with("$$")){
            for width in [48,120]{
                let rows=render(s,false,true,width);
                assert!(rows.len()>=3);
                for row in rows{
                    assert!(row.width()<=usize::from(width) && !row.to_string().contains(['\\','$','{','}']));
                }
            }
            count+=1;
        }
        assert!(count>0);
        println!("Checked {count} equations at two widths");
    }
    #[test]
    fn math_preview_keeps_source_and_code(){
        let doc="# 中文\n$E=mc^2$\n$$\n\\frac{1}{2} \\times \\pi\n$$\n~~~\n$x^2$\n~~~";
        let lines=render(doc,false,true,12);
        let body=lines.iter().map(ToString::to_string).collect::<String>();
        assert!(body.contains("E=mc²") && body.contains("─── × π") && body.contains("$x^2$"));
        assert_eq!(math("\\unknown{x}"),"\\unknown{x}");
        assert_eq!(render(doc,true,true,80).iter().map(ToString::to_string).collect::<Vec<_>>().join("\n"),doc);
        let narrow=render("中文测试1234",false,true,5);
        assert!(narrow.len()>1 && narrow.iter().all(|l|l.width()<=5));
        assert!(!clean("\x1b[0m").contains('\x1b'));
    }
}
