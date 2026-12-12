use super::*;
pub(super) struct Panel {
 expected:String,send:Rect,cancel:Rect,row:external::Row, id:String, draft:String, note:String,
 pending:Option<mpsc::Receiver<Result<()>>>, _lease:std::fs::File,
}
impl Panel {
 pub(super) fn new(a:&App,i:usize)->Result<Self>{
 let w=&a.wins[i];
 let row=w.external.clone().context("No linked agent")?;
 let lease=std::fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(a.state.join("herdr-reply.lock"))?;
 lease.try_lock().map_err(|_|anyhow::anyhow!("Another MAID window is composing a reply"))?;
 Ok(Self{expected:w.body.clone(),send:Rect::default(),cancel:Rect::default(),row,id:w.id.clone(),draft:String::new(),pending:None,note:"Check the original input is empty. No secrets.".into(),_lease:lease})
 }
 pub(super) fn draw(&mut self,f:&mut Frame,color:bool){
 self.send=Rect::default();self.cancel=Rect::default();
 let area=f.area();
 let h=area.height.min(9);
 let r=Rect::new(0,area.height-h,area.width,h);
 f.render_widget(ratatui::widgets::Clear,r);
 let border=Block::default().borders(Borders::ALL).border_type(BorderType::Rounded).title(format!(" Reply to {} | Herdr ",self.row.name)).border_style(if color{Style::default().fg(Color::Cyan)}else{Style::default()});
 let inner=border.inner(r);
 f.render_widget(border,r);
 let mut body=inner;body.height=body.height.saturating_sub(2);
 if body.is_empty(){return}
 let text=format!("{}_",self.draft);
 let para=Paragraph::new(text.as_str()).wrap(Wrap{trim:false});
 let offset=para.line_count(body.width).saturating_sub(body.height as usize);
 f.render_widget(para.scroll((offset as u16,0)),body);
 if inner.height>=2{
 f.render_widget(Paragraph::new(self.note.as_str()),Rect::new(inner.x,body.bottom(),inner.width,1));
 let y=body.bottom()+1;
 self.send=Rect::new(inner.x,y,inner.width.min(12),1);
 self.cancel=Rect::new(inner.x+self.send.width,y,inner.width.saturating_sub(12).min(13),1);
 f.render_widget(Paragraph::new("[Send Alt+S]").style(themed(color,Color::Cyan).add_modifier(Modifier::BOLD)),self.send);
 f.render_widget(Paragraph::new(" [Cancel Esc]"),self.cancel);
 if inner.width>=42{f.render_widget(Paragraph::new(" Enter: new line"),Rect::new(inner.x+25,y,inner.width-25,1));}
 }
 }
}
fn current(a:&App)->bool{
 matches!(a.page,Page::Conversation) && a.window().is_some_and(|i|a.wins[i].visible && a.wins[i].external.as_ref().is_some_and(external::can_reply) && a.reply.as_ref().is_some_and(|p|a.wins[i].id==p.id))
}
pub(super) fn poll(a:&mut App)->bool{
 let valid=current(a);
 let Some(p)=a.reply.as_mut() else{return false};
 if let Some(rx)=&p.pending{
 match rx.try_recv(){
 Err(mpsc::TryRecvError::Empty)=>return false,
 Ok(Ok(()))=>{a.reply=None;a.note="Submitted to Herdr. Watch for the reply.".into()},
 result=>{p.pending=None;p.note=match result{Ok(Err(e))=>e.to_string(),_=>"Delivery uncertain. Check Herdr.".into()};}
 }
 return true
 }
 if !valid{a.reply=None;a.note="Window changed. Reply cancelled.".into();return true}
 false
}
pub(super) fn intercept(a:&mut App,event:&Event)->bool{
 let valid=current(a);
 let Some(p)=a.reply.as_mut() else{return false};
 if p.pending.is_some() || !valid{return true}
 let click;
 let event=if let Event::Mouse(m)=event{
 if m.kind!=MouseEventKind::Down(event::MouseButton::Left){return true}
 let pos=(m.column,m.row).into();
 click=if p.send.contains(pos){Event::Key(KeyEvent::new(K::Char('s'),Mod::ALT))}
 else if p.cancel.contains(pos){Event::Key(KeyEvent::new(K::Esc,Mod::NONE))}
 else{return true};
 &click
 }else{event};
 match event{
 Event::Paste(s)=>{let s=s.replace("\r\n","\n");if p.draft.len()+s.len()<=8192 && !s.chars().any(|c|c.is_control() && c!='\n'){p.draft.push_str(&s)}else{p.note="Paste rejected: control characters or over 8192 bytes".into()}},
 Event::Key(k) if k.kind!=KeyEventKind::Release=>match k.code{
 K::Esc=>a.reply=None,
 K::Backspace=>{if let Some((i,_))=p.draft.grapheme_indices(true).next_back(){p.draft.truncate(i)}},
 K::Char('s'|'S') if k.modifiers==Mod::ALT && k.kind==KeyEventKind::Press && !p.draft.trim().is_empty()=>{
 let (tx,rx)=mpsc::channel();p.pending=Some(rx);p.note="Checking and sending...".into();
 let (state,row,msg)=(a.state.clone(),p.row.clone(),p.draft.clone());
 let expected=p.expected.clone();
 std::thread::spawn(move||{let _=tx.send(external::reply(&state,&row,&msg,&expected));});
 }
 K::Enter if p.draft.len()<8192=>p.draft.push('\n'),
 K::Char(c) if !c.is_control() && !k.modifiers.intersects(Mod::ALT|Mod::CONTROL)=>if p.draft.len()+c.len_utf8()<=8192{p.draft.push(c)}else{p.note="8192 byte limit".into()},
 _=>{}
 },
 _=>{}
 }
 true
}
