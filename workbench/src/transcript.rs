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
// A transcript has no fixed-width canvas. Preserve styled text and indentation,
 // but never paint source-terminal padding beyond its last printable character.
pub fn viewport(raw: &str, color: bool) -> Text<'static> {
    let mut text = render(raw, color);
    for line in &mut text.lines {
        while let Some(last) = line.spans.last_mut() {
            let n = last.content.trim_end_matches(' ').len();
            if n > 0 {
                if n < last.content.len() { last.content.to_mut().truncate(n); }
                break;
            }
            line.spans.pop();
        }
    }
    text
}

// Cache only the visible external transcript; scrolling changes the viewport, not the text.
pub fn draw_cached(f: &mut ratatui::Frame, area: ratatui::layout::Rect, raw: &str, color: bool, scroll: usize) {
    use ratatui::widgets::{Paragraph, Wrap};
    thread_local! {
        static CACHE: std::cell::RefCell<Option<(String, bool, Paragraph<'static>)>> = const { std::cell::RefCell::new(None) };
    }
    CACHE.with(|slot| {
        let mut cache = slot.borrow_mut();
        if !cache.as_ref().is_some_and(|(text, mode, _)| text == raw && *mode == color) {
            *cache = Some((raw.to_owned(), color, Paragraph::new(viewport(raw,color)).wrap(Wrap{trim:false})));
        }
        let (_, _, paragraph) = cache.as_mut().unwrap();
        *paragraph = std::mem::take(paragraph).scroll((scroll.min(u16::MAX as usize) as u16,0));
        f.render_widget(&*paragraph, area);
    });
}
#[cfg(test)]
#[test]
fn colored_padding_does_not_push_next_row_down() {
    use ratatui::{layout::Rect, buffer::Buffer, widgets::{Paragraph, Widget, Wrap}};
    let raw = format!("\x1b[48;2;41;41;41m\u{4e2d}\u{6587}{}\x1b[0m\nnext", " ".repeat(100));
    let area = Rect::new(0, 0, 12, 2);
    let mut buf = Buffer::empty(area);
    Paragraph::new(viewport(&raw,true)).wrap(Wrap{trim:false}).render(area,&mut buf);
    assert_eq!(buf[(0,1)].symbol(),"n");
    assert_eq!(buf[(0,0)].bg,Color::Rgb(41,41,41));
    assert_eq!(buf[(11,0)].bg,Color::Reset);
    assert_eq!(viewport("  abcdefghijklmnop",false).to_string(),"  abcdefghijklmnop");
}
#[cfg(test)]
#[test]
fn empty_input_border_has_no_color_band() {
    use ratatui::{layout::Rect,buffer::Buffer,widgets::{Paragraph,Widget,Wrap}};
    let source = "\x1b[48;2;41;41;41m    \x1b[0m  \n\x1b[38;2;10;180;90m> Prompt\x1b[0m\n\x1b[48;2;41;41;41m   \x1b[0m\nstatus";
    let area = Rect::new(0,0,24,4);
    let mut buf = Buffer::empty(area);
    Paragraph::new(viewport(source,true)).wrap(Wrap{trim:false}).render(area,&mut buf);
    for row in [0,2] { for x in 0..24 { assert_eq!(buf[(x,row)].bg,Color::Reset); } }
    assert_eq!(buf[(0,1)].fg,Color::Rgb(10,180,90));
    assert_eq!(buf[(0,3)].symbol(),"s");
}
#[cfg(test)] mod tests{use super::*;use ratatui::{buffer::Buffer,layout::Rect,widgets::{Paragraph,Widget}};
#[test]fn codex_snapshot(){for color in [true,false]{let text=render("\x1b[0m\x1b[48;2;41;41;41m\x1b[38;2;246;226;183mAsk Codex to do anything\x1b[0m [审核回执]\x1b]52;c;hidden\x07",color);assert_eq!(text.to_string(),"Ask Codex to do anything [审核回执]");let rect=Rect::new(0,0,60,1);let mut b=Buffer::empty(rect);Paragraph::new(text).render(rect,&mut b);assert_eq!(b[(0,0)].fg,if color{Color::Rgb(246,226,183)}else{Color::Reset});assert_eq!(b[(0,0)].bg,if color{Color::Rgb(41,41,41)}else{Color::Reset});assert_eq!(b[(25,0)].bg,Color::Reset);}}}
#[cfg(test)]
#[test]
fn colon_colors_do_not_consume_neighboring_styles() {
    let raw = "\x1b[38:2::10:90:120;48:5:33;1mA\x1b[49;22mB\x1b[38:2:200:100:50mC\x1b[0mD";
    let text = viewport(raw, true);
    let spans = &text.lines[0].spans;
    assert_eq!(spans[0].style.fg, Some(Color::Rgb(10,90,120)));
    assert_eq!(spans[0].style.bg, Some(Color::Indexed(33)));
    assert!(spans[0].style.add_modifier.contains(Modifier::BOLD));
    assert_eq!(spans[1].style.bg, None);
    assert_eq!(spans[2].style.fg, Some(Color::Rgb(200,100,50)));
    assert_eq!(spans[3].style, Style::default());
    assert_eq!(viewport(raw,false).to_string(), "ABCD");
}
