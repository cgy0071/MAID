//! Pure terminal layout: no file access, host connection or input handling.
use super::{equations, math, themed, BRIGHT, EQUATION, LINK, MUTED};
use ratatui::{style::{Color, Modifier, Style}, text::{Line, Span}};
use unicode_segmentation::UnicodeSegmentation;

#[test]
fn incomplete_equations_keep_raw_lines_and_wrap() {
    for opening in ["$$", r"\["] {
        let body = format!("{opening}\n  x = y\n\n中文测试1234\n**note**");
        let doc = format!("**intro**\n{body}");
        for width in [5, 80] {
            let preview = render(&doc, false, true, width);
            assert_eq!(preview[0].to_string(), "intro");
            assert_eq!(&preview[1..], render(&body, true, true, width));
            assert!(preview.iter().all(|row| row.width() <= width as usize));
        }
    }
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

#[cfg(test)]
pub(super) fn render(text:&str,source:bool,color:bool,width:u16)->Vec<Line<'static>>{
    indexed(text,source,color,width,&mut Vec::new())
}

pub(super) fn indexed(text:&str,source:bool,color:bool,width:u16,starts:&mut Vec<usize>)->Vec<Line<'static>>{
    starts.clear();
    let mut rows=vec![];
    let mut code=false;
    let mut display=false;
    let mut pending=String::new();
    let mut opening=0;
    for (index,line) in text.lines().enumerate(){
        // All lines of a display equation point to its first rendered row.
        starts.push(rows.len());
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
        else if !display && (t.starts_with("~~~") || t.starts_with("\x60\x60\x60")){
            code=!code;
            spans.push(Span::styled(t[3..].to_owned(),mono));
        }else if code{spans.push(Span::styled(line.to_owned(),mono))}
        else if display || t.starts_with("$$"){
            if !display { opening=index; }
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
        wrap(&mut rows,spans,&prefix,rail,width);
    }
    // A file can be opened while an agent is still writing its equation.
    // Preserve the original delimiters and line breaks until the block closes.
    if display {
        for (index,line) in text.lines().enumerate().skip(opening) {
            starts[index]=rows.len();
            wrap(&mut rows,vec![Span::raw(line.to_owned())],"",Style::default(),width);
        }
    }
    rows
}

// Reflow a viewport by source line, retaining progress inside long paragraphs.
pub(super) fn anchor(starts:&[usize], height:usize, offset:usize)->(usize,usize,usize) {
    let end=starts.partition_point(|&row| row<=offset);
    if end==0 {return (0,0,1)}
    let first=starts[end-1];
    let index=starts.partition_point(|&row| row<first);
    (index,offset-first,starts.get(end).copied().unwrap_or(height).saturating_sub(first).max(1))
}

pub(super) fn restore(starts:&[usize], height:usize, (index,part,total):(usize,usize,usize))->usize {
    let Some(&first)=starts.get(index).or(starts.last()) else{return 0};
    let end=starts.partition_point(|&row|row<=first);
    let size=starts.get(end).copied().unwrap_or(height).saturating_sub(first);
    first+part.saturating_mul(size)/total
}

fn wrap(rows:&mut Vec<Line<'static>>, spans:Vec<Span<'static>>, prefix:&str, rail:Style, width:u16) {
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
                let pad=Span::raw(prefix).width();
                if pad>0 && pad+n<=width as usize{
                    row.spans.push(Span::styled(prefix.to_owned(),rail));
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
