use ratatui::{style::{Color, Modifier, Style}, text::{Line, Span, Text}};
use vte::{Params, Perform};

// Pane exports are transcripts. Interpret appearance, never execute terminal commands.
#[derive(Default)]
struct Transcript { lines: Vec<Line<'static>>, run: String, style: Style, color: bool }
impl Transcript {
    fn flush(&mut self) {
        if !self.run.is_empty() { self.lines.last_mut().unwrap().spans.push(Span::styled(std::mem::take(&mut self.run), self.style)); }
    }
}
impl Perform for Transcript {
    fn print(&mut self,c:char){if !c.is_control(){self.run.push(c)}}
    fn execute(&mut self,b:u8){match b { b'\n'=>{self.flush();self.lines.push(Line::default())}, b'\t'=>self.run.push_str("    "), _=>() }}
    fn csi_dispatch(&mut self,params:&Params,inter:&[u8],ignore:bool,action:char){
        if ignore || !inter.is_empty() || action!='m' || !self.color{return}
        self.flush();
        let mut groups = params.iter();
        while let Some(group) = groups.next() {
            let n = group[0];
            if group.len() > 1 {
                // Colon subparameters belong to one SGR attribute; do not take the next attribute.
                if n == 38 || n == 48 {
                    let c = match &group[1..] {
                        [5, i] if *i < 256 => Some(Color::Indexed(*i as u8)),
                        [2,r,g,b] | [2,0,r,g,b] if *r < 256 && *g < 256 && *b < 256 =>
                            Some(Color::Rgb(*r as u8,*g as u8,*b as u8)),
                        _ => None,
                    };
                    if let Some(c)=c { self.style=if n==38 {self.style.fg(c)} else {self.style.bg(c)}; }
                    continue;
                }
            }
            let mut args = groups.by_ref().map_while(|g| if g.len()==1 {Some(g[0])} else {None});
            match n {
            0=>self.style=Style::default(), 1=>self.style=self.style.add_modifier(Modifier::BOLD),2=>self.style=self.style.add_modifier(Modifier::DIM),22=>self.style=self.style.remove_modifier(Modifier::BOLD|Modifier::DIM),
            3=>self.style=self.style.add_modifier(Modifier::ITALIC),23=>self.style=self.style.remove_modifier(Modifier::ITALIC),4=>self.style=self.style.add_modifier(Modifier::UNDERLINED),24=>self.style=self.style.remove_modifier(Modifier::UNDERLINED),7=>self.style=self.style.add_modifier(Modifier::REVERSED),27=>self.style=self.style.remove_modifier(Modifier::REVERSED),
            30..=37|90..=97=>self.style=self.style.fg(Color::Indexed(if n<90 {(n-30) as u8}else{(n-90+8) as u8})),
            40..=47|100..=107=>self.style=self.style.bg(Color::Indexed(if n<100 {(n-40) as u8}else{(n-100+8) as u8})),
            39=>self.style.fg=None,49=>self.style.bg=None,
            38|48=>{let c=match args.next(){Some(5)=>args.next().and_then(|x|u8::try_from(x).ok()).map(Color::Indexed),Some(2)=>match(args.next(),args.next(),args.next()){(Some(r),Some(g),Some(b)) if r.max(g).max(b)<256=>Some(Color::Rgb(r as u8,g as u8,b as u8)),_=>None},_=>None};if let Some(c)=c{self.style=if n==38{self.style.fg(c)}else{self.style.bg(c)}}},_=>() }}
    }
}
pub fn render(raw:&str,color:bool)->Text<'static>{let mut out=Transcript{lines:vec![Line::default()],color,..Default::default()};let mut parser=vte::Parser::new();for b in raw.bytes(){parser.advance(&mut out,b)}out.flush();Text::from(out.lines.into_iter().rev().take(240).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>())}
// Keep source backgrounds when a row fits. Trim only padding that would force reflow.
fn viewport_for_width(raw: &str, color: bool, width: u16) -> Text<'static> {
    let mut text = render(raw, color);
    for line in &mut text.lines {
        if width > 0 && line.width() <= usize::from(width) { continue; }
        // Keep the padding that fits on this row, including its original color.
        // When the ink itself must wrap, trim excess padding instead of adding blank rows.
        let mut excess = line.width().saturating_sub(usize::from(width));
        while excess > 0 {
            let Some(last) = line.spans.last_mut() else { break };
            let len = last.content.len();
            let spaces = len - last.content.trim_end_matches(' ').len();
            let remove = spaces.min(excess);
            if remove == 0 && len != 0 { break; }
            excess -= remove;
            if len > remove { last.content.to_mut().truncate(len-remove); break; }
            line.spans.pop();
        }
    }
    text
}

// Cache only the visible external transcript; scrolling changes the viewport, not the text.
pub fn draw_cached(f: &mut ratatui::Frame, area: ratatui::layout::Rect, raw: &str, color: bool, scroll: usize) -> usize {
    use ratatui::widgets::{Paragraph, Wrap};
    if area.is_empty() { return 0; }
    type Rows = Vec<(usize, usize, Paragraph<'static>)>;
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(String, bool, u16, Rows)>> = const { std::cell::RefCell::new(None) };
    }
    CACHE.with(|slot| {
        let mut cache = slot.borrow_mut();
        if !cache.as_ref().is_some_and(|(s,c,w,_)| s==raw && *c==color && *w==area.width) {
            let mut rows = Vec::new();
            let mut top = 0;
            for line in viewport_for_width(raw,color,area.width).lines {
                let fits = line.width() <= area.width as usize;
                let mut p = Paragraph::new(line);
                if !fits { p = p.wrap(Wrap{trim:false}); }
                let height = p.line_count(area.width).max(1);
                rows.push((top,height,p));
                top += height;
            }
            *cache = Some((raw.to_owned(),color,area.width,rows));
        }
        let rows = &cache.as_ref().unwrap().3;
        let limit = rows.last().map_or(0, |(y,h,_)| y+h).saturating_sub(usize::from(area.height));
        let scroll = scroll.min(limit);
        let end = scroll.saturating_add(usize::from(area.height));
        for (top,height,p) in &rows[rows.partition_point(|(y,h,_)| y+h<=scroll)..] {
            if *top >= end { break; }
            let first = (*top).max(scroll);
            let n = (top+height).min(end)-first;
            let dest = ratatui::layout::Rect::new(area.x,area.y+(first-scroll) as u16,area.width,n as u16);
            if first==*top { f.render_widget(p,dest); }
            else { f.render_widget(p.clone().scroll(((first-top).min(u16::MAX as usize) as u16,0)),dest); }
        }
        limit
    })
}
#[cfg(test)]
#[test]
fn colored_padding_does_not_push_next_row_down() {
    use ratatui::{layout::Rect, buffer::Buffer, widgets::{Paragraph, Widget, Wrap}};
    let raw = format!("\x1b[48;2;41;41;41m\u{4e2d}\u{6587}{}\x1b[0m\nnext", " ".repeat(100));
    let area = Rect::new(0, 0, 12, 2);
    let mut buf = Buffer::empty(area);
    Paragraph::new(viewport_for_width(&raw,true,12)).wrap(Wrap{trim:false}).render(area,&mut buf);
    assert_eq!(buf[(0,1)].symbol(),"n");
    assert_eq!(buf[(0,0)].bg,Color::Rgb(41,41,41));
    assert_eq!(buf[(11,0)].bg,Color::Rgb(41,41,41));
    assert_eq!(viewport_for_width("  abcdefghijklmnop",false,12).to_string(),"  abcdefghijklmnop");
}
#[cfg(test)]
#[test]
fn wider_blank_rows_keep_their_background_without_extra_lines() {
    use ratatui::{layout::Rect,buffer::Buffer,widgets::{Paragraph,Widget,Wrap}};
    let source = format!("\x1b[48;2;41;41;41m{0}\x1b[0m\n\x1b[38;2;10;180;90m> Prompt\x1b[0m\n\x1b[48;2;41;41;41m{0}\x1b[0m\nstatus", " ".repeat(80));
    let area = Rect::new(0,0,24,4);
    let mut buf = Buffer::empty(area);
    Paragraph::new(viewport_for_width(&source,true,24)).render(area,&mut buf);
    for row in [0,2] { for x in 0..24 { assert_eq!(buf[(x,row)].bg,Color::Rgb(41,41,41)); } }
    assert_eq!(buf[(0,1)].fg,Color::Rgb(10,180,90));
    assert_eq!(buf[(0,3)].symbol(),"s");
}
#[cfg(test)] mod tests{use super::*;use ratatui::{buffer::Buffer,layout::Rect,widgets::{Paragraph,Widget}};
#[test]fn codex_snapshot(){for color in [true,false]{let text=render("\x1b[0m\x1b[48;2;41;41;41m\x1b[38;2;246;226;183mAsk Codex to do anything\x1b[0m [审核回执]\x1b]52;c;hidden\x07",color);assert_eq!(text.to_string(),"Ask Codex to do anything [审核回执]");let rect=Rect::new(0,0,60,1);let mut b=Buffer::empty(rect);Paragraph::new(text).render(rect,&mut b);assert_eq!(b[(0,0)].fg,if color{Color::Rgb(246,226,183)}else{Color::Reset});assert_eq!(b[(0,0)].bg,if color{Color::Rgb(41,41,41)}else{Color::Reset});assert_eq!(b[(25,0)].bg,Color::Reset);}}}
#[cfg(test)]
#[test]
fn colon_colors_do_not_consume_neighboring_styles() {
    let raw = "\x1b[38:2::10:90:120;48:5:33;1mA\x1b[49;22mB\x1b[38:2:200:100:50mC\x1b[0mD";
    let text = viewport_for_width(raw, true,80);
    let spans = &text.lines[0].spans;
    assert_eq!(spans[0].style.fg, Some(Color::Rgb(10,90,120)));
    assert_eq!(spans[0].style.bg, Some(Color::Indexed(33)));
    assert!(spans[0].style.add_modifier.contains(Modifier::BOLD));
    assert_eq!(spans[1].style.bg, None);
    assert_eq!(spans[2].style.fg, Some(Color::Rgb(200,100,50)));
    assert_eq!(spans[3].style, Style::default());
    assert_eq!(viewport_for_width(raw,false,80).to_string(), "ABCD");
}

#[cfg(test)]
#[test]
fn same_width_export_preserves_background_across_blank_prompt_row() {
    use ratatui::{backend::TestBackend, Terminal};
    let raw = format!("\x1b[48;2;41;41;41mPrompt{}\n{}\nNext{}\x1b[0m\nstatus",
                      " ".repeat(74), " ".repeat(80), " ".repeat(76));
    let mut term = Terminal::new(TestBackend::new(80, 4)).unwrap();
    term.draw(|f| { draw_cached(f, f.area(), &raw, true, 0); }).unwrap();
    let b = term.backend().buffer();
    for y in 0..3 { for x in 0..80 { assert_eq!(b[(x,y)].bg, Color::Rgb(41,41,41), "({x},{y})"); } }
    assert_eq!(b[(0,3)].symbol(), "s");
    assert_eq!(b[(0,3)].bg, Color::Reset);
}
