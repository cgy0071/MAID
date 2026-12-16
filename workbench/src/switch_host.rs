//! Explicit, bounded upgrade of saved conversations in the installed workspace.
use crate::host::{activity_label, Host, Info, Snapshot, UpgradeBlocker};
use anyhow::{ensure, Context, Result};
use std::{path::Path, thread::sleep, time::{Duration, Instant}};

fn empty(kind: &str, shot: &Snapshot) -> bool {
    let Some((row, 2)) = shot.cursor_position else { return false };
    if shot.hide_cursor || shot.scroll != 0 || row == 0 || row >= shot.rows { return false }
    let mut parser = vt100::Parser::new(shot.rows, shot.cols, 0);
    parser.process(&shot.data);
    let screen = parser.screen();
    if activity_label(kind, screen) != "Idle" { return false }
    let lines: Vec<_> = screen.rows(0, shot.cols).collect();
    let i = usize::from(row);
    let rule = |line: &str| line.trim().chars().count() >= 8 && line.trim().chars().all(|c| c == '─');
    if !rule(&lines[i-1]) || lines.iter().rev().take(12).any(|v| {
        let v=v.to_ascii_lowercase();
        v.contains("esc to interrupt") || v.contains("working (") || v.contains("again to exit")
    }) { return false }
    match kind {
        "codex" => lines[i].trim() == "› Ask Codex to do anything",
        "agy" => {
            let text = lines[i].trim();
            (text == ">" || text.starts_with("> Auto mode:") || text.starts_with("> Plan mode:")
                || text.starts_with("> Accept edits mode:"))
                && lines.get(i+1).is_some_and(|v| rule(v))
                && lines[i+2..].iter().any(|v| v.trim().starts_with("? for shortcuts"))
        }
        _ => false,
    }
}

fn inspect(host: &Host) -> Result<Vec<(Info,u64)>> {
    let blockers = host.upgrade_blockers()?;
    let mut plan = vec![];
    let mut blocked = false;
    for w in host.list()?.into_iter().filter(|w| w.alive) {
        let reason = match blockers.get(&w.id) {
            Some(UpgradeBlocker::AwaitingClientCheckpoint) => {
                if w.receive_left != 0 { "Active receiving grant" }
                else if w.activity != "Idle" { &w.activity }
                else {
                    let s = host.snapshot(&w.id,0)?;
                    if empty(&w.kind,&s) {
                        println!("Ready  {}",w.name);
                        plan.push((w,s.generation));
                        continue
                    }
                    "Cannot confirm an empty prompt"
                }
            }
            Some(reason) => reason.message(),
            None => "Refresh the window list",
        };
        println!("Wait   {} - {}",w.name,reason);
        blocked=true;
    }
    ensure!(!blocked && blockers.len()==plan.len(),"Upgrade paused. Check tasks and input leases, then retry.");
    Ok(plan)
}

fn stable(host:&Host, w:&Info, generation:u64) -> Result<()> {
    let shot=host.snapshot(&w.id,0)?;
    ensure!(shot.generation==generation && empty(&w.kind,&shot),"{} changed. Retry when idle.",w.name);
    Ok(())
}

fn confirm_agy(shot:&Snapshot)->bool {
    let Some((row,2))=shot.cursor_position else{return false};
    let mut p=vt100::Parser::new(shot.rows,shot.cols,0);
    p.process(&shot.data);
    let lines:Vec<_>=p.screen().rows(0,shot.cols).collect();
    let i=row as usize;
    !shot.hide_cursor && shot.scroll==0 && i+2<lines.len()
        && activity_label("agy",p.screen())=="Idle"
        && lines[i+1].trim().starts_with("────────")
        && lines[i+2].trim().to_ascii_lowercase().starts_with("press ctrl+c again to exit")
}

#[cfg(test)]
pub(crate) fn drain_fixture(host:&Host)->Result<()> {
    let stale=inspect(host)?;
    let row=&stale[0].0;
    host.acquire(&row.id)?;
    host.input(&row.id,b"unsent draft")?;
    host.release(&row.id)?;
    ensure!(drain(host,&stale).is_err(),"A changed prompt must stop the upgrade");
    let snapshot=host.snapshot(&row.id,0)?;
    let mut parser=vt100::Parser::new(snapshot.rows,snapshot.cols,0);
    parser.process(&snapshot.data);
    ensure!(parser.screen().contents().contains("unsent draft"),"The draft must survive");
    host.acquire(&row.id)?;
    host.input(&row.id,&[127;12])?;
    host.release(&row.id)?;
    let until=Instant::now()+Duration::from_secs(5);
    loop {
        let shot=host.snapshot(&row.id,0)?;
        if empty(&row.kind,&shot) {break}
        ensure!(Instant::now()<until,"Draft did not clear");
        sleep(Duration::from_millis(50));
    }
    drain(host,&inspect(host)?)
}

fn drain(host:&Host, plan:&[(Info,u64)]) -> Result<()> {
    // This connection owns leases only for this attempt. Disconnect also
    // releases them if a pipe fails or the command is interrupted.
    let mut held=vec![];
    let result=(|| -> Result<()> {
        for (w,_) in plan { host.acquire(&w.id)?; held.push(&w.id); }
        host.watch_upgrade()?;
        sleep(Duration::from_millis(1200));
        let current=host.list()?;
        ensure!(current.iter().filter(|w|w.alive).count()==plan.len(),"Window list changed");
        for (w,g) in plan {
            ensure!(current.iter().any(|v|v.id==w.id && v.alive && v.receive_left==0),"Window changed");
            stable(host,w,*g)?;
        }
        // All input leases are held here. Recheck the complete batch before
        // sending the first exit key, including saved histories on disk.
        host.watch_upgrade()?;
        for (w,g) in plan {
            ensure!(!host.tasks()?.iter().any(|t|matches!(t["status"].as_str(),Some("queued"|"sent"))),"Task pending");
            stable(host,w,*g)?;
            if w.kind=="agy" {
                let mut confirmed=false;
                host.input(&w.id,&[3])?;
                let until=Instant::now()+Duration::from_millis(900);
                while Instant::now()<until {
                    sleep(Duration::from_millis(50));
                    let shot=host.snapshot(&w.id,0)?;
                    if shot.generation!=*g && confirm_agy(&shot) && Instant::now()<until {
                        host.input(&w.id,&[3])?;
                        confirmed=true;
                        break
                    }
                }
                ensure!(confirmed || !host.list()?.iter().any(|v|v.id==w.id && v.alive),
                    "{} did not confirm exit. Inspect the client before retrying.",w.name);
            } else {host.input(&w.id,&[4])?;}
        }
        Ok(())
    })();
    for id in held { let _=host.release(id); }
    result
}

pub(super) fn run(state:&Path, check:bool)->Result<()> {
    switch(state,check,Host::connect)
}
fn switch(state:&Path, check:bool, start:impl FnOnce(&Path)->Result<Host>)->Result<()> {
    let host=match Host::negotiated_existing(state) {
        Ok(h)=>h,
        Err(e) if e.downcast_ref::<std::io::Error>().and_then(|e|e.raw_os_error())==Some(2)=>{
            println!("No host running. Open MAID to start the installed build.");
            return Ok(())
        }
        Err(e)=>return Err(e),
    };
    if !host.skew { println!("Host compatible.");return Ok(()) }
    ensure!(host.warning().is_some_and(|s|s.starts_with("Update ready.")),"Cannot replace a newer or unknown host");
    let plan=inspect(&host)?;
    if check { println!("Check only. No input sent.");return Ok(()) }
    ensure!(std::env::var_os("MAID_REPLY_STATE").is_none(),"Run from a terminal outside MAID.");
    drain(&host,&plan)?;
    let until=Instant::now()+Duration::from_secs(8);
    let next=loop {
        let attempt=host.list().and_then(|rows| {
            if rows.iter().all(|w|!w.alive) && host.retire_if_safe(state,&rows)? {
                Ok(None)
            } else { Ok(Some(rows)) }
        });
        let rows=match attempt {
            Ok(Some(rows))=>rows,
            Ok(None)=>break start(state)?,
            Err(e) if Host::connection_closed(&e)=>{
                // A concurrent frontend may be starting the replacement. Never replay input.
                break wait_for_replacement(||Host::negotiated_existing(state))?
            }
            Err(e)=>return Err(e),
        };
        if Instant::now()>=until {
            for w in rows.iter().filter(|w|w.alive){println!("Still open: {}",w.name);}
            anyhow::bail!("Previous host retained. Check remaining clients and tasks. No forced termination.")
        }
        sleep(Duration::from_millis(200));
    };
    drop(host);
    ensure!(!next.skew,"Another host started. Check maid --diagnose.");
    let rows=next.list()?;
    for (w,_) in &plan {
        rows.iter().find(|v|v.id==w.id && v.alive && v.cwd==w.cwd && v.kind==w.kind)
            .with_context(||format!("Check Resume for {}",w.name))?;
    }
    ensure!(!next.upgrade_recovery()?,"Check saved conversations in Resume");
    println!("Host compatible. {} windows restarted. Check client prompts in MAID.",plan.len());
    Ok(())
}

fn wait_for_replacement(mut connect:impl FnMut()->Result<Host>)->Result<Host>{
    let until=Instant::now()+Duration::from_secs(10);
    loop {
        match connect(){
            Ok(h) if !h.skew=>return Ok(h),
            Ok(_)=>{},
            Err(e) if Host::connection_closed(&e) || e.downcast_ref::<std::io::Error>()
                .is_some_and(|v|v.raw_os_error()==Some(231))=>{},
            Err(e)=>return Err(e),
        }
        ensure!(Instant::now()<until,"Host transition not verified. Open MAID and run maid --diagnose.");
        sleep(Duration::from_millis(150));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn concurrent_restart_survives_a_pipe_gap()->Result<()> {
        let mut attempts=0;
        wait_for_replacement(||{
            attempts+=1;
            if attempts<3 {return Err(std::io::Error::from_raw_os_error(if attempts==1{2}else{231}).into())}
            Ok(Host::disconnected_fixture())
        })?;
        assert_eq!(attempts,3);
        Ok(())
    }
    #[test]
    fn confirmation_must_replace_the_footer(){
        let mut shot=Snapshot{data:"────────\r\n> \r\n────────\r\n? for shortcuts".as_bytes().to_vec(),
            cursor_position:Some((1,2)),hide_cursor:false,alternate_screen:false,mouse_mode:false,
            rows:12,cols:60,scroll:0,generation:4,max_scroll:None};
        assert!(empty("agy",&shot));
        assert!(!confirm_agy(&shot));
        shot.data="────────\r\n> draft\r\n────────\r\n? for shortcuts".as_bytes().to_vec();
        assert!(!empty("agy",&shot));
        shot.data="────────\r\n> \r\n────────\r\npress ctrl+c again to exit".as_bytes().to_vec();
        assert!(confirm_agy(&shot));
        assert!(!empty("agy",&shot));
    }

    #[cfg(windows)]
    #[test]
    fn batch_restores_two_windows_and_respects_a_writer()->Result<()> {
        use std::{fs,process::{Child,Command}};
        struct Guard(Child);
        impl Drop for Guard {fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
        let base=std::env::temp_dir().join(format!("switch-{}-{}",std::process::id(),
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
        let state=base.join("state");
        let home=base.join("home");
        let logs=home.join("sessions/2026/12/10");
        fs::create_dir_all(&logs)?;
        fs::create_dir_all(&state)?;
        let launch=|old:bool|->Result<(Guard,Host)>{
            let mut cmd=Command::new(std::env::current_exe()?);
            cmd.args(["--exact","host::tests::serve_fixture","--nocapture"])
                .env("MAID_TEST_PIPE_STATE",&state).env("CODEX_HOME",&home).env("MAID_TEST_AUTO_QUIT","1");
            if old{cmd.env("MAID_LEGACY_FIXTURE","1");}
            let guard=Guard(cmd.spawn()?);
            for _ in 0..150{
                if let Ok(h)=Host::negotiated_existing(&state){return Ok((guard,h))}
                sleep(Duration::from_millis(30));
            }
            anyhow::bail!("Host did not start")
        };
        let (mut old,mut writer)=launch(true)?;
        // Simulate the original frontend before attaching the upgrade client.
        writer.skew=false;
        let mut ids=vec![];
        for n in 1..=2{
            let id=format!("22000000-0000-0000-0000-{:012}",n);
            let file=format!("rollout-2026-12-10T00-00-00-{id}.jsonl");
            let meta=serde_json::json!({"type":"session_meta","payload":{"id":id,"cwd":base,"source":"cli"}});
            fs::write(logs.join(&file),format!("{meta}\n"))?;
            let key=crate::history::Key{client:crate::history::Client::Codex,id,log:Some(Path::new("2026/12/10").join(file))};
            ids.push(writer.resume(&base,&key,24,80)?.id);
        }
        let unbound=writer.create(&base,"codex",false,24,80)?;
        let blockers=writer.upgrade_blockers()?;
        assert_eq!(blockers.get(&unbound.id),Some(&UpgradeBlocker::NoBoundHistory));
        for id in &ids {assert_eq!(blockers.get(id),Some(&UpgradeBlocker::AwaitingClientCheckpoint));}
        assert!(run(&state,true).is_err());
        assert!(run(&state,false).is_err());
        assert_eq!(writer.list()?.iter().filter(|w|w.alive).count(),3);
        writer.close(&unbound.id)?;
        writer.acquire(&ids[1])?;
        assert!(run(&state,false).is_err());
        assert_eq!(writer.list()?.iter().filter(|w|w.alive).count(),2);
        writer.release(&ids[1])?;
        for _ in 0..80{
            if writer.list()?.iter().all(|w|w.activity=="Idle"){break}
            sleep(Duration::from_millis(40));
        }
        run(&state,true)?;
        let path=logs.join("rollout-2026-12-10T00-00-00-22000000-0000-0000-0000-000000000002.jsonl");
        let checker=Host::negotiated_existing(&state)?;
        let stale=inspect(&checker)?;
        let original=fs::read(&path)?;
        fs::write(&path,b"{}")?;
        let error=drain(&checker,&stale).unwrap_err();
        assert!(error.to_string().contains("saved conversation changed"),"{error}");
        assert_eq!(writer.list()?.iter().filter(|w|w.alive).count(),2);
        assert_eq!(writer.upgrade_blockers()?.get(&ids[1]),Some(&UpgradeBlocker::NoBoundHistory));
        assert!(run(&state,true).is_err());
        assert!(run(&state,false).is_err());
        assert_eq!(writer.list()?.iter().filter(|w|w.alive).count(),2);
        fs::write(&path,original)?;
        run(&state,true)?;
        let mut current=None;
        switch(&state,false,|_|{
            assert!(old.0.wait()?.success());
            let (guard,h)=launch(false)?;
            current=Some(guard);
            Ok(h)
        })?;
        let new=Host::negotiated_existing(&state)?;
        for id in ids {new.close(&id)?;}
        new.stop_if_idle()?;
        Ok(())
    }
}
