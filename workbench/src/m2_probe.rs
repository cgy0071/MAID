use crate::host::Host;
use anyhow::{ensure,Result};
use std::{env,fs,path::Path,process::Command,thread,time::{Duration,Instant,SystemTime,UNIX_EPOCH}};

pub fn verify() -> Result<()> {
    let dir=env::temp_dir().join(format!("maid-m2-smoke-{}",SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()));
    fs::create_dir(&dir)?;
    for phase in ["start","reconnect"]{
        ensure!(Command::new(env::current_exe()?).arg("--m2-probe-phase").arg(phase).arg(&dir).status()?.success(),"probe phase failed");
    }
    println!("PASS: same shell and output after first frontend exit; single writer and disconnect release.");
    Ok(())
}
pub fn phase(which:&str,dir:&Path)->Result<()> {
    let h=Host::connect(dir)?;
    if which=="start" {
        let i=h.create(dir,"shell",false,22,82)?;
        fs::write(dir.join("probe-id"),&i.id)?;
        h.acquire(&i.id)?;
        h.input(&i.id,b"set MAID_M2_PROBE=retained\r")?;
        let other=Host::connect(dir)?;
        ensure!(other.acquire(&i.id).is_err() && other.input(&i.id,b"x").is_err(),"second writer allowed");
        return Ok(())
    }
    let id=fs::read_to_string(dir.join("probe-id"))?;
    ensure!(h.list()?.iter().any(|i|i.id==id && i.alive),"original process unavailable");
    let expiry=Instant::now()+Duration::from_secs(4);
    loop{if h.acquire(&id).is_ok(){break} ensure!(Instant::now()<expiry,"lease not released on exit");thread::sleep(Duration::from_millis(50));}
    h.input(&id,b"echo M2-%MAID_M2_PROBE%-OK\r")?;
    let check=(||->Result<()> { loop {
        let s=h.snapshot(&id,0)?;
        let mut vt=vt100::Parser::new(s.rows,s.cols,0);vt.process(&s.data);
        if vt.screen().contents().contains("M2-retained-OK"){break}
        ensure!(Instant::now()<expiry,"shell environment not retained");thread::sleep(Duration::from_millis(50));
    } Ok(())})();
    h.input(&id,b"exit\r")?;
    let end=Instant::now()+Duration::from_secs(5);
    while h.list()?.iter().any(|e|e.alive) && Instant::now()<end {thread::sleep(Duration::from_millis(50));}
    h.release(&id)?;
    h.stop_if_idle()?;
    check
}
pub fn clients() -> Result<()> {
    let dir=env::temp_dir().join(format!("maid-client-smoke-{}",std::process::id()));
    fs::create_dir_all(&dir)?;
    for kind in ["codex","claude","agy"] {
        let sess=crate::session::Session::spawn_kind(&dir,kind,26,100)?;
        let end=Instant::now()+Duration::from_secs(18);
        loop {
            if sess.parser.lock().unwrap().screen().contents().chars().filter(|c|!c.is_whitespace()).count()>10 {
                println!("{kind}: native PTY rendered startup text");break;
            }
            ensure!(sess.alive() && Instant::now()<end,"{kind}: startup text unavailable");
            thread::sleep(Duration::from_millis(100));
        }
    } Ok(())
}
pub fn lifecycle()->Result<()> {
    let root=env::temp_dir().join(format!("maid-m3-check-{}",SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()));
    let a=root.join("Alpha");let b=root.join("Beta");fs::create_dir_all(&a)?;fs::create_dir_all(&b)?;
    let idx=root.join("projects.json");let db=root.join("roles.sqlite3");let marker=b.join("keep.txt");
    fs::write(&marker,"untouched")?;
    crate::projects::add(&idx,"Alpha",&a)?;crate::projects::add(&idx,"Beta",&b)?;
    let host=Host::connect(&root)?;let s=host.create(&a,"shell",false,20,80)?;
    let d=host.create(&b,"shell",false,20,80)?;
    let observer=Host::negotiated_existing(&root)?;
    host.acquire(&s.id)?;
    host.input(&s.id,b"echo FIRST-PANE-MARKER\rfor /L %i in (1,1,40) do @echo line-%i\r")?;
    let until=Instant::now()+Duration::from_secs(5);
    loop{
        let (lines,_)=observer.retained_lines(&s.id)?;
        if lines.iter().any(|s|s.trim()=="line-40"){
            ensure!(lines.iter().any(|s|s.trim()=="FIRST-PANE-MARKER"),"Missing scrollback marker");
            break;
        }
        ensure!(Instant::now()<until,"No shell history");
        thread::sleep(Duration::from_millis(50));
    }
    ensure!(!observer.retained_lines(&d.id)?.0.iter().any(|s|s.contains("FIRST-PANE-MARKER")),"Mixed project output");
    ensure!(observer.acquire(&s.id).is_err(),"Observer stole writer lease");
    host.release(&s.id)?;
    drop(observer);
    let blank=crate::ledger::snapshot(&db,&s.id)?;
    let fields=["Reviewer".to_owned(),"Review cache".to_owned(),"Check results".to_owned()];
    crate::ledger::edit_fields(&db,&s.id,&blank,&fields)?;
    crate::ledger::transfer_checked(&db,&s.id,&d.id,&fields)?;
    ensure!(crate::ledger::snapshot(&db,&s.id)?==blank && crate::ledger::snapshot(&db,&d.id)?==fields,"cross-project role transfer failed");
    host.close(&s.id)?;host.close(&d.id)?;host.stop_if_idle()?;
    crate::projects::remove(&idx,"Beta",&b)?;
    ensure!(crate::projects::load(&idx)?.len()==1 && fs::read_to_string(marker)?=="untouched","project removal touched files");
    println!("PASS: two project shells, cross-project handoff, explicit close, index-only removal.");Ok(())
}

pub fn task_send()->Result<()>{
    let root=env::temp_dir().join(format!("maid-m4-send-{}",SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()));
    let a=root.join("Alpha");let b=root.join("Beta");fs::create_dir_all(&a)?;fs::create_dir_all(&b)?;
    let host=Host::connect(&root)?;let other=Host::connect(&root)?;
    let src=host.create(&a,"shell",false,20,80)?;let dst=host.create(&b,"shell",false,20,80)?;
    let result=(||->Result<()>{
        other.acquire(&dst.id)?;
        ensure!(host.task(&dst.id,"echo unexpected>blocked.txt").is_err(),"Blocked writer accepted");
        other.release(&dst.id)?;
        host.task(&dst.id,"echo delivered>received.txt")?;
        let start=std::time::Instant::now();while !b.join("received.txt").exists() && start.elapsed()<std::time::Duration::from_secs(5){std::thread::sleep(std::time::Duration::from_millis(25));}
        ensure!(fs::read_to_string(b.join("received.txt"))?.trim()=="delivered" && !a.join("received.txt").exists() && !b.join("blocked.txt").exists(),"Incorrect delivery");
        other.acquire(&dst.id)?;other.release(&dst.id)?;Ok(())
    })();
    host.close(&src.id)?;host.close(&dst.id)?;ensure!(host.task(&dst.id,"closed").is_err());host.stop_if_idle()?;
    result?;println!("PASS: cross-project shell received text and Enter; locked target received nothing; lease released; closed target refused.");Ok(())
}

pub fn queue_loop()->Result<()>{
 let root=env::temp_dir().join(format!("maid-m4-queue-{}",SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()));
 let a=root.join("Alpha");let b=root.join("Beta");fs::create_dir_all(&a)?;fs::create_dir_all(&b)?;
 let h=Host::connect(&root)?;let viewer=Host::connect(&root)?;let src=h.create(&a,"shell",false,20,100)?;let dst=h.create(&b,"shell",false,20,40)?;
 let outcome=(||->Result<()>{
 viewer.acquire(&dst.id)?;let body="maid reply {task_id} synthetic-summary";let task=h.queue(&src.id,&dst.id,body,true)?;
 let lookup=||->Result<serde_json::Value>{h.tasks()?.into_iter().find(|t|t["task_id"]==task).ok_or_else(||anyhow::anyhow!("Task missing"))};
 ensure!(lookup()?["status"]=="queued");ensure!(h.reply(&task,"forged","").is_err());
 viewer.release(&dst.id)?;let start=std::time::Instant::now();
 while lookup()?["status"]!="done"{ensure!(start.elapsed()<std::time::Duration::from_secs(10),"Reply missing: {}",lookup()?);std::thread::sleep(std::time::Duration::from_millis(40));}
 let t=lookup()?;ensure!(t["from"]==src.id && t["auto"]==true && t["summary"]=="synthetic-summary");
 let draft=b.join("draft.txt");
 let dispatched=b.join("after-draft.txt");
 viewer.acquire(&dst.id)?;viewer.input(&dst.id,b"echo user-draft>draft.txt ")?;viewer.release(&dst.id)?;
 let task2=h.queue(&src.id,&dst.id,"echo dispatched>after-draft.txt",false)?;
 let status=||->Result<serde_json::Value>{h.tasks()?.into_iter().find(|t|t["task_id"]==task2).ok_or_else(||anyhow::anyhow!("Second task missing"))};
 h.receive(&dst.id,1,5)?;
 // A status read can miss the hint while the PTY parser is locked. Never
 // tolerate an early submission, even during the first refresh.
 let start=Instant::now();
 loop {
     let held=status()?;
     ensure!(held["status"]=="queued" && held["submitting"]==false && !draft.exists() && !dispatched.exists(),
         "Draft submitted before manual Enter: {held}");
     if start.elapsed()>=Duration::from_millis(500) && held["target_hint"]=="waiting_for_prompt"{break}
     ensure!(start.elapsed()<Duration::from_secs(2),"Missing draft wait reason: {held}");
     thread::sleep(Duration::from_millis(40));
 }
 viewer.acquire(&dst.id)?;viewer.input(&dst.id,b"\r")?;viewer.release(&dst.id)?;
 h.receive(&dst.id,1,5)?;
 let deadline=Instant::now()+Duration::from_secs(5);
 while status()?["status"]!="sent" || !fs::read_to_string(&dispatched).is_ok_and(|s|s.trim()=="dispatched")
     || !fs::read_to_string(&draft).is_ok_and(|s|s.trim()=="user-draft") {
     ensure!(Instant::now()<deadline,"Separate draft/task outputs missing: draft={} task={} state={}",
         draft.exists(),dispatched.exists(),status()?);
     thread::sleep(Duration::from_millis(40));
 }
 Ok(())})();
 h.close(&src.id)?;h.close(&dst.id)?;h.stop_if_idle()?;outcome?;println!("PASS: locked B queued; B replied from its ConPTY; A received the correlated summary; explicit receive waited for a clean Shell prompt.");Ok(())
}
