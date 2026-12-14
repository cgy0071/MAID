use super::*;

pub(super) fn draw_inbox(f:&mut Frame,a:&mut App,r:Rect,foot:Rect) {
    let Page::Center(v)=&a.page else{return};
    if r.is_empty(){return}
    let rows=v.matches();
    let count=v.rows.iter().filter(|row|row.receipt.is_some()).count();
    let accent=themed(a.color,Color::Cyan).add_modifier(Modifier::BOLD);
    let muted=themed(a.color,Color::Rgb(148,173,185));
    let line=|y|Rect::new(r.x,y,r.width,1);
    let width=r.width as usize;
    let head=if v.query.is_empty(){
        format!("{count} unread   {} need attention",v.rows.len()-count)
    }else{format!("{} matches   / {}",rows.len(),v.query)};
    f.render_widget(Paragraph::new(fit_label(&head,width)).style(accent),line(r.y));
    let mut buttons=vec![];
    let mut reader=Rect::default();
    let mut limit=0;
    let mut offset=0;
    let mut hints=vec![];
    if let Some(current)=rows.get(v.selected) {
        let available=r.height.saturating_sub(1);
        let cap=if available>=5{(available/3).clamp(1,8)}else{available.min(1)}.min(rows.len() as u16);
        let start=(v.selected+1).saturating_sub(cap as usize);
        let tasks:HashMap<_,_>=a.envelopes.iter().filter_map(|t|Some((t["task_id"].as_str()?,t))).collect();
        let task=|row:&Row|tasks.get(row.key.as_str()).copied();
        let name=|value:&Value|a.wins.iter().find(|w|w.visible && value.as_str()==Some(w.id.as_str())).map_or_else(||"Closed chat".to_string(),|w|if w.secretary{"Secretary".into()}else{format!("{} / {}",a.projects[w.p].0,a.caption(w))});
        for (i,row) in rows.iter().enumerate().skip(start).take(cap as usize){
            let area=line(r.y+1+(i-start) as u16);
            let (badge,who,color)=match task(row){
                Some(t) if t["status"]=="failed"=>("Failed",name(&t["to"]),Color::LightRed),
                Some(t)=>("Reply",name(&t["to"]),Color::LightGreen),
                None=>{let (state,who)=row.label.split_once(" | ").unwrap_or(("Action",&row.label));(state,who.to_owned(),Color::Yellow)}
            };
            let prefix=format!("{} {:<11} ",if i==v.selected{">"}else{" "},badge);
            let st=if i!=v.selected{Style::default()}else if a.color{Style::default().bg(Color::Rgb(43,79,91)).fg(Color::White).add_modifier(Modifier::BOLD)}else{Style::default().add_modifier(Modifier::REVERSED)};
            let room=width.saturating_sub(prefix.len());
            let preview=task(row).and_then(|t| {
                let key=if t["status"]=="failed"{"failure_reason"}else{"summary"};
                t[key].as_str().filter(|s|!s.trim().is_empty())
            });
            let show_preview=room>=36 && preview.is_some();
            let name_width=if show_preview{(room/2).min(40)}else{room};
            let who=fit_label(&who,name_width);
            let mut spans=vec![Span::styled(fit_label(&prefix,width),themed(a.color,color))];
            let pad=name_width.saturating_sub(Span::raw(&who).width());
            spans.push(Span::raw(who));
            if show_preview{
                spans.push(Span::raw(" ".repeat(pad+2)));
                let snippet=preview.unwrap_or_default().split_whitespace().collect::<Vec<_>>().join(" ");
                spans.push(Span::styled(fit_label(&snippet,room-name_width-2),if i==v.selected{Style::default()}else{muted}));
            }
            let content=Line::from(spans);
            f.render_widget(Paragraph::new(content).style(st),area);
            buttons.push((area,Click::CenterRow(i)));
        }
        let mut y=r.y+1+cap;
        if y<r.bottom(){
            let divider=format!("─ {} / {} {}",v.selected+1,rows.len(),"─".repeat(width));
            f.render_widget(Paragraph::new(divider).style(muted),line(y));
            y+=1;
        }
        if current.receipt.is_some(){hints.push(("Alt+M","Mark read"));}
        if current.node.is_some(){hints.push(("Enter","Open"));}
        let mut body=vec![];
        if let Some(t)=task(current){
            let failed=t["status"]=="failed";
            let field=if failed{"failure_reason"}else{"summary"};
            let text=t[field].as_str().filter(|s|!s.trim().is_empty()).unwrap_or(if failed{"Delivery failed."}else{"Completed without a reply."});
            let route=if failed{format!("{} → {}",name(&t["from"]),name(&t["to"]))}else{format!("{} → {}",name(&t["to"]),name(&t["from"]))};
            body.push(Line::styled(route,muted));
            body.push(Line::default());
            let clean=|s:&str|s.replace(|c:char|c.is_control() && c!='\n'," ");
            body.extend(clean(text).lines().map(|s|Line::raw(s.to_owned())));
            if let Some(request)=t["preview"].as_str().filter(|s|!s.trim().is_empty() && *s!=text){
                body.push(Line::default());
                body.push(Line::styled("Original message",accent));
                body.extend(clean(request).lines().map(|s|Line::styled(s.to_owned(),muted)));
            }
        }else{
            body.push(Line::styled(current.label.clone(),accent));
            body.push(Line::raw("Open the conversation to review the request."));
        }
        if y<r.bottom() {
            let bar=r.bottom()-1;
            let mut x=r.x;
            for (label,action,visible) in [("[Mark read]",Click::InboxRead,current.receipt.is_some()),("[Open chat]",Click::InboxOpen,current.node.is_some())]{
                let len=label.len() as u16;
                if !visible || r.right().saturating_sub(x)<len{continue}
                let area=Rect::new(x,bar,len,1);
                f.render_widget(Paragraph::new(label).style(accent),area);
                buttons.push((area,action));
                x+=len+1;
            }
            reader=Rect::new(r.x,y,r.width,bar-y);
            let par=Paragraph::new(body).wrap(Wrap{trim:false});
            limit=par.line_count(r.width).saturating_sub(reader.height as usize) as u16;
            offset=if v.limit>0 && v.offset==v.limit{limit}else{v.offset.min(limit)};
            if limit>0 {
                hints.push(("PgUp/Dn","Read"));
                let pos=format!("{}/{}",offset+1,limit+1);
                if r.right().saturating_sub(x)>=pos.len() as u16 {
                    f.render_widget(Paragraph::new(pos).style(muted).right_aligned(),Rect::new(x,bar,r.right()-x,1));
                }
            }
            f.render_widget(par.scroll((offset,0)),reader);
        }
    }else if r.height>1{
        let text=if v.query.is_empty(){"All caught up. Past replies are in Tasks (Alt+J)."}else{"No matches. Use Backspace to edit the filter."};
        f.render_widget(Paragraph::new(text).style(muted).wrap(Wrap{trim:true}),Rect::new(r.x,r.y+1,r.width,r.height-1));
    }
    hints.extend([("Esc","Back"),("Tab","View"),("↑↓","Select"),("Type","Filter")]);
    footer(f,foot,&hints,a.color);
    a.buttons.extend(buttons);
    if let Page::Center(v)=&mut a.page{
        v.reader=reader;v.offset=offset;v.limit=limit;
    }
}
