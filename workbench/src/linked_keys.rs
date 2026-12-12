//! Explicit, shared Herdr input. No shell fallback and no replay after failure.
use super::*;
use std::sync::atomic::{AtomicBool, Ordering};

pub(super) struct Control {
    id: String,
    tx: mpsc::SyncSender<Vec<String>>,
    result: mpsc::Receiver<Result<()>>,
    stop: Arc<AtomicBool>,
    pub(super) ready: bool,
    last: Instant,
}

impl Drop for Control {
    fn drop(&mut self) { self.stop.store(true, Ordering::Release); }
}

impl Control {
    pub(super) fn status(&self) -> &'static str {
        if self.ready { "Shared keyboard | Esc to client | No secrets" }
        else { "Checking linked agent..." }
    }
}

pub(super) fn start(a: &mut App) -> Result<()> {
    ensure!(matches!(a.page, Page::Conversation) && !a.typing && a.reply.is_none()
        && a.keyboard.is_none() && a.layout.find.is_none(), "Open a linked conversation");
    let w = &a.wins[a.window().context("No window")?];
    let row = w.external.clone().filter(external::can_reply).context("View only")?;
    ensure!(w.visible && !w.body.trim().is_empty() && !w.body.starts_with("Cannot read")
        && !w.body.starts_with("External window selected"), "Wait for live output");
    let lease = std::fs::OpenOptions::new().read(true).write(true).create(true)
        .truncate(false).open(a.state.join("herdr-reply.lock"))?;
    lease.try_lock().context("Another MAID window has input")?;
    let (tx, rx) = mpsc::sync_channel::<Vec<String>>(64);
    let (report, result) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let cancelled = stop.clone();
    let state = a.state.clone();
    let id = w.id.clone();
    let expected = w.body.clone();
    std::thread::spawn(move || {
        let _guard = lease;
        let work = || -> Result<()> {
            ensure!(external::preview(&state,&row)? == expected, "Output changed. Check the window.");
            external::keyboard(&state,&row,&[],&cancelled)?;
            if report.send(Ok(())).is_err() { return Ok(()); }
            while let Ok(mut batch) = rx.recv() {
                if cancelled.load(Ordering::Acquire) { break; }
                while batch.len() < 128 {
                    let Ok(next) = rx.try_recv() else {break};
                    batch.extend(next);
                }
                external::keyboard(&state,&row,&batch,&cancelled)?;
            }
            Ok(())
        };
        if let Err(e) = work() { let _ = report.send(Err(e)); }
    });
    a.keyboard = Some(Control{id,tx,result,stop,ready:false,last:Instant::now()});
    a.scroll_to_live();
    a.note.clear();
    Ok(())
}

fn release(a:&mut App,reason:&str) {
    a.keyboard = None;
    a.note = reason.to_owned();
}

pub(super) fn poll(a:&mut App)->bool {
    let Some(k)=&a.keyboard else{return false};
    if !matches!(a.page,Page::Conversation) || !a.window().is_some_and(|i|{
        let w=&a.wins[i];
        w.visible && w.id==k.id && !w.body.starts_with("Cannot read")
    }) || k.last.elapsed()>Duration::from_secs(300) {
        release(a,"Keyboard released");
        return true
    }
    match k.result.try_recv() {
        Ok(Ok(()))=>a.keyboard.as_mut().unwrap().ready=true,
        Ok(Err(e))=>release(a,&format!("Released: {e}")),
        Err(mpsc::TryRecvError::Empty)=>return false,
        Err(_)=>release(a,"Keyboard disconnected"),
    }
    true
}

fn encode(k:KeyEvent)->Option<String>{
    let mut key=match k.code {
        K::Char(' ')=>"space".into(),
        K::Char(c) if !c.is_control()=>c.to_string(),
        K::Enter=>"enter".into(), K::Esc=>"esc".into(), K::Tab=>"tab".into(),
        K::BackTab=>"shift+tab".into(), K::Backspace=>"backspace".into(),
        K::Up=>"up".into(), K::Down=>"down".into(), K::Left=>"left".into(),
        K::Right=>"right".into(), K::Home=>"home".into(), K::End=>"end".into(),
        K::Insert=>"insert".into(), K::Delete=>"delete".into(),
        K::PageUp=>"pageup".into(), K::PageDown=>"pagedown".into(),
        K::F(n)=>format!("f{n}"), _=>return None,
    };
    if k.modifiers.intersects(Mod::SUPER|Mod::META|Mod::HYPER){return None}
    if k.modifiers.contains(Mod::SHIFT) && !matches!(k.code,K::Char(_)|K::BackTab){key=format!("shift+{key}")}
    if k.modifiers.contains(Mod::ALT){key=format!("alt+{key}")}
    if k.modifiers.contains(Mod::CONTROL){key=format!("ctrl+{key}")}
    Some(key)
}

pub(super) fn intercept(a:&mut App,event:&Event)->bool{
    if a.keyboard.is_none(){return false}
    let keys=match event{
        Event::FocusLost=>{release(a,"Focus lost. Keyboard released.");return true}
        Event::Key(k) if k.kind==KeyEventKind::Release=>return true,
        Event::Key(k) if (k.modifiers.contains(Mod::CONTROL) && matches!(k.code,K::Char(']'|'\u{1d}'))) ||
            (k.modifiers==Mod::ALT && matches!(k.code,K::Char('k'|'K')))=>{
            release(a,"Keyboard released");return true
        }
        Event::Mouse(m) if m.kind==MouseEventKind::Down(event::MouseButton::Left)=>{
            release(a,"Keyboard released");return true
        }
        Event::Mouse(m) if matches!(m.kind,MouseEventKind::ScrollUp|MouseEventKind::ScrollDown)=>{
            a.slide(m.kind==MouseEventKind::ScrollDown,3);return true
        }
        Event::Key(k)=>{
            if k.kind==KeyEventKind::Repeat && matches!(k.code,K::Enter|K::Esc){return true}
            let Some(key)=encode(*k) else{release(a,"Unsupported key. Keyboard released.");return true};
            vec![key]
        }
        Event::Paste(s)=>{
            if s.is_empty(){return true}
            if s.chars().any(char::is_control) || s.len()>2048{
                release(a,"Paste rejected. Use Chat for multiline text.");return true
            }
            s.chars().map(|c|if c==' '{"space".into()}else{c.to_string()}).collect()
        }
        Event::Resize(..)=>return false,
        _=>return true
    };
    let k=a.keyboard.as_mut().unwrap();
    if !k.ready{release(a,"Not ready. Reopen Keyboard before typing.");return true}
    k.last=Instant::now();
    if k.tx.try_send(keys).is_err(){release(a,"Input stalled. Check the original window.");}
    else{a.scroll_to_live()}
    true
}
