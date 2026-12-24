//! Explicit, bounded upgrade of saved conversations in the installed workspace.
use crate::host::{Host, Info, UpgradeBlocker};
use crate::adapters::exit::{protocol,empty,confirmed};
#[cfg(test)] use crate::host::{activity_label,Snapshot};
use anyhow::{ensure, Context, Result};
use std::{path::Path, thread::sleep, time::{Duration, Instant}};

// Annotate local display copies only. All host operations use the original IDs.
pub(super) fn label_windows(rows: &mut [Info], use_env: bool) {
    let Ok((index, config)) = std::env::current_exe()
        .and_then(|exe| crate::startup::resolve_index(&exe,None,use_env).map_err(std::io::Error::other))
        else { return };
    let Some(parent) = index.parent() else { return };
    let db = config.map(|p|p.with_extension("roles.sqlite3"))
        .unwrap_or_else(||parent.join("native-workbench-state/roles.sqlite3"));
    apply_labels(rows, &crate::projects::load(&index).unwrap_or_default(),
        &crate::ledger::role_labels(&db).unwrap_or_default());
}

fn apply_labels(rows: &mut [Info], projects: &[(String,std::path::PathBuf)],
                roles: &std::collections::HashMap<String,String>) {
    let mut counts = std::collections::HashMap::new();
    let labels: Vec<_> = rows.iter().map(|w| {
        let cwd = crate::projects::friendly_path(Path::new(&w.cwd));
        let project = if w.secretary { "Secretary" } else {
            projects.iter().find(|(_,p)|p.to_string_lossy().eq_ignore_ascii_case(&cwd.to_string_lossy()))
                .map(|(name,_)|name.as_str())
                .or_else(||cwd.file_name()?.to_str()).unwrap_or("Project")
        };
        let role = roles.get(&w.id).map(|r|crate::plain(r)).unwrap_or_default();
        let role = role.trim();
        let raw = if w.secretary && w.name.eq_ignore_ascii_case("secretary") {
            crate::plain(&w.kind)
        } else { crate::plain(&w.name).replace(" (resumed) #"," #") };
        let (client, suffix) = raw.rsplit_once(" #")
            .filter(|(_,n)|!n.is_empty() && n.bytes().all(|b|b.is_ascii_digit()))
            .map_or((raw.as_str(),String::new()),|(base,n)|(base,format!(" #{n}")));
        let mut label = crate::plain(project);
        if !role.is_empty() && !(w.secretary && role.eq_ignore_ascii_case("secretary")) {
            label.push_str(&format!(" / {role}"));
        }
        label.push_str(&format!(" ({client})"));
        if w.alive { *counts.entry(label.to_lowercase()).or_insert(0usize) += 1; }
        (label,suffix)
    }).collect();
    for (w,(mut label,suffix)) in rows.iter_mut().zip(labels) {
        if counts.get(&label.to_lowercase()).copied().unwrap_or(0)>1 {
            label.push_str(&suffix);
        }
        w.name=label;
    }
}

#[test]
fn old_host_labels_follow_sidebar_and_disambiguate_only_duplicates() {
    let mut rows:Vec<Info>=(1..=5).map(|i|serde_json::from_value(serde_json::json!({
        "id":i.to_string(),"kind":"codex","name":format!("codex #{i}"),
        "cwd":if i==3 {"beta"} else {"alpha"},"secretary":i==4,"alive":true
    })).unwrap()).collect();
    let roles=std::collections::HashMap::from([
        ("1".into(),"Planner".into()),("2".into(),"Planner".into()),("3".into(),"Planner".into())]);
    apply_labels(&mut rows,&[("Docs".into(),"alpha".into())],&roles);
    assert_eq!(rows.iter().map(|w|w.name.as_str()).collect::<Vec<_>>(),
        ["Docs / Planner (codex) #1","Docs / Planner (codex) #2","beta / Planner (codex)",
         "Secretary (codex)","Docs (codex)"]);
    assert_eq!(rows[0].id,"1");
    rows[3].name="Secretary".into();
    rows[3].kind="agy".into();
    rows[3].alive=false;
    apply_labels(&mut rows[3..4],&[],&roles);
    assert_eq!(rows[3].name,"Secretary (agy)");
}

// A diagnostic must never make an unrecognized prompt eligible for shutdown.
pub(super) fn activity_reason<'a>(host:&Host, w:&'a Info)->&'a str {
    if w.activity!="Unknown" && !w.activity.is_empty() {return &w.activity}
    if let Some(diagnostic)=protocol(&w.kind).and_then(|p|p.diagnostic) {
        if let Ok(shot)=host.snapshot(&w.id,0) {
            if let Some(reason)=diagnostic(&shot) {return reason}
        }
    }
    "Cannot verify idle state. Open the client and check for prompts or unsaved input."
}

#[test]
fn agy_upgrade_diagnostics_preserve_unknown_editor_and_hide_content(){
    let diagnostic=protocol("agy").unwrap().diagnostic.unwrap();
    let mut shot=Snapshot{data:"Error: private details\r\n----------------\r\n> draft".replace('-', "\u{2500}").into_bytes(),
        rows:6,cols:40,scroll:0,generation:0,cursor_position:Some((2,7)),hide_cursor:false,
        alternate_screen:false,mouse_mode:false,max_scroll:None};
    let reason=diagnostic(&shot).unwrap();
    assert!(reason.contains("AGY error") && !reason.contains("private"));
    assert!(!empty("agy",&shot));
    shot.data="normal reply\r\n----------------\r\n> draft".replace('-', "\u{2500}").into_bytes();
    assert!(diagnostic(&shot).unwrap().contains("may contain"));
    shot.cursor_position=Some((2,2));
    assert_eq!(diagnostic(&shot),None);
}

fn inspect(host: &Host) -> Result<Vec<(Info,u64)>> {
    inspect_batch(host,false)
}

fn inspect_batch(host:&Host,partial:bool)->Result<Vec<(Info,u64)>> {
    // A target conflict blocks execution, not the read-only window inventory.
    let target = host.check_target();
    let plan = inspect_windows(host,partial);
    checked_plan(target,plan)
}

fn checked_plan(target:Result<()>,plan:Result<Vec<(Info,u64)>>)->Result<Vec<(Info,u64)>> {
    if let Err(error)=target {
        anyhow::bail!("Upgrade target paused. No input sent. Run maid --diagnose for window details.\n{error}");
    }
    plan
}

pub(super) fn checkpoint_wait<'a>(host:&Host,w:&'a Info)->Option<&'a str> {
    if w.receive_left!=0 {return Some("Active receiving grant")}
    if crate::adapters::handoff(&w.kind)!=crate::adapters::Handoff::Managed {
        return Some(UpgradeBlocker::AwaitingClientCheckpoint.for_client(&w.kind))
    }
    (w.activity!="Idle").then(||activity_reason(host,w))
}

fn process_report(host:&Host,rows:&[Info],clean:bool)->Result<std::collections::BTreeMap<String,Vec<String>>> {
    let notes=host.upgrade_processes(clean,false)?;
    for (id,items) in &notes {
        let label=rows.iter().find(|w|&w.id==id).map(|w|w.name.as_str()).unwrap_or(id);
        for item in items {println!("Wait   {label} - {item}");}
    }
    Ok(notes)
}

fn inspect_windows(host:&Host,partial:bool)->Result<Vec<(Info,u64)>> {
    let blockers = host.upgrade_blockers()?;
    let mut plan = vec![];
    let mut blocked = false;
    let mut rows=host.list()?;
    label_windows(&mut rows,false);
    let processes=process_report(host,&rows,false)?;
    blocked |= !processes.is_empty();
    for (id,reason) in &blockers {
        if !rows.iter().any(|w|w.alive && &w.id==id) && !processes.contains_key(id) {
            let label=rows.iter().find(|w|&w.id==id).map(|w|w.name.as_str()).unwrap_or(id);
            println!("Wait   {label} - {}",reason.message());
            blocked=true;
        }
    }
    if host.durable_stage {
        let staged=host.staged_windows()?;
        for w in rows.iter().filter(|w|!w.alive && staged.contains(&w.id)) {
            println!("Saved  {} - already exited; included in recovery after the switch",w.name);
        }
    }
    for w in rows.into_iter().filter(|w| w.alive) {
        if processes.contains_key(&w.id){continue}
        let reason=match assess(host,&w,blockers.get(&w.id).copied())? {
            Ok(generation)=>{println!("Ready  {}",w.name);plan.push((w,generation));continue}
            Err(reason)=>reason,
        };
        println!("Wait   {} - {}",w.name,reason);
        blocked=true;
    }
    if partial {
        ensure!(blocked,"All windows ready. Use maid --upgrade-host to switch directly.");
        ensure!(!plan.is_empty(),"No idle saved windows to stage. No input sent.");
    } else {
        if blocked || blockers.len()!=plan.len() {
            if host.durable_stage && !plan.is_empty() && blocked {
                anyhow::bail!("Upgrade paused. No input sent. Run maid --upgrade-host --manage to resolve Wait items.");
            }
            anyhow::bail!("Upgrade paused. Use maid --upgrade-host --manage to review windows and pending tasks.");
        }
    }
    Ok(plan)
}

fn stable(host:&Host, w:&Info, generation:u64) -> Result<()> {
    let mut previous=generation;
    for attempt in 0..=3 {
        let shot=host.snapshot(&w.id,0)?;
        ensure!(empty(&w.kind,&shot),
            "{}: prompt changed after preflight. Check for work, approvals or a draft. When idle, run maid --upgrade-host --check again.",w.name);
        if shot.generation==previous {return Ok(())}
        previous=shot.generation;
        if attempt<3 { sleep(Duration::from_millis(400)); }
    }
    anyhow::bail!("{} is still redrawing. Retry when idle.",w.name)
}

#[cfg(test)]
pub(crate) fn drain_fixture(host:&Host)->Result<()> {
    interrupt_preflight(host,host,None)?;
    drain(host,&inspect(host)?)
}

#[cfg(test)]
pub(crate) fn interrupt_preflight(host:&Host,writer:&Host,target:Option<&str>)->Result<()> {
    let stale=inspect(host)?;
    let row=&stale.iter().find(|(w,_)|target.is_none_or(|id|id==w.id)).context("Missing test window")?.0;
    writer.acquire(&row.id)?;
    writer.input(&row.id,b"unsent draft")?;
    writer.release(&row.id)?;
    let error=drain(host,&stale).expect_err("A changed prompt must stop the upgrade");
    ensure!(error.to_string().contains("prompt changed after preflight"),"Unexpected interruption: {error}");
    let snapshot=host.snapshot(&row.id,0)?;
    let mut parser=vt100::Parser::new(snapshot.rows,snapshot.cols,0);
    parser.process(&snapshot.data);
    ensure!(parser.screen().contents().contains("unsent draft"),"The draft must survive");
    for (window,_) in &stale {
        writer.acquire(&window.id)?;
        writer.release(&window.id)?;
    }
    writer.acquire(&row.id)?;
    writer.input(&row.id,&[127;12])?;
    writer.release(&row.id)?;
    let until=Instant::now()+Duration::from_secs(5);
    loop {
        let shot=host.snapshot(&row.id,0)?;
        if empty(&row.kind,&shot) {break}
        ensure!(Instant::now()<until,"Draft did not clear");
        sleep(Duration::from_millis(50));
    }
    Ok(())
}

#[cfg(test)]
pub(crate) fn interrupt_second_exit(host:&Host,writer:&Host)->Result<()> {
    let plan=inspect(host)?;
    ensure!(plan.len()==2 && plan.iter().all(|(w,_)|w.kind=="codex"),"Expected two Codex fixtures");
    let first=&plan[0].0.id;
    let second=&plan[1].0.id;
    let draft_visible=||->Result<bool>{
        let shot=host.snapshot(second,0)?;
        let mut p=vt100::Parser::new(shot.rows,shot.cols,0);
        p.process(&shot.data);
        Ok(p.screen().contents().contains("unsent draft"))
    };
    // Simulate a late client redraw after all leases and initial checks, before
    // the per-window checks. Never submit the synthetic draft.
    let error=drain_checked(host,&plan,false,||{
        host.input(second,b"unsent draft")?;
        let until=Instant::now()+Duration::from_secs(5);
        while !draft_visible()? {
            ensure!(Instant::now()<until,"Draft not displayed");
            sleep(Duration::from_millis(50));
        }
        Ok(())
    }).expect_err("Second window should have blocked exit");
    ensure!(error.to_string().contains("prompt changed after preflight"),"Unexpected error: {error}");
    let until=Instant::now()+Duration::from_secs(8);
    while host.staged_windows()?!=vec![first.clone()] {
        ensure!(Instant::now()<until,"First exit not persisted");
        sleep(Duration::from_millis(75));
    }
    ensure!(draft_visible()?,"Second draft lost");
    writer.acquire(second)?;
    writer.input(second,&[127;12])?;
    writer.release(second)?;
    let until=Instant::now()+Duration::from_secs(5);
    while !empty("codex",&host.snapshot(second,0)?) {
        ensure!(Instant::now()<until,"Draft did not clear");
        sleep(Duration::from_millis(50));
    }
    let retry=inspect(host)?;
    ensure!(retry.len()==1 && retry[0].0.id==*second && expected_windows(host,&retry)?.len()==2,
        "Retry lost a staged window or targeted it twice");
    Ok(())
}

#[cfg(test)]
fn drain(host:&Host, plan:&[(Info,u64)]) -> Result<()> {
    drain_batch(host,plan,false)
}

fn drain_batch(host:&Host,plan:&[(Info,u64)],partial:bool)->Result<()> {
    drain_checked(host,plan,partial,||Ok(()))
}
// Acknowledging exit and finishing client cleanup are separate events.
// Extend passive observation only; never replay exit keys or extend consent.
fn exit_wait(plan:&[(Info,u64)])->Duration {
    Duration::from_secs(if plan.iter().any(|(w,_)|w.kind=="agy"){30}else{8})
}

fn serial_exits<T>(plan:&[T],mut exit:impl FnMut(&T)->Result<()>,mut stopped:impl FnMut(&T)->Result<()>) -> Result<()> {
    for item in plan {
        exit(item)?;
        stopped(item)?;
    }
    Ok(())
}

#[test]
fn unconfirmed_exit_preserves_later_windows() {
    let mut sent=vec![];
    let result=serial_exits(&[1,2,3],|id|{sent.push(*id);Ok(())},|id|{
        ensure!(*id!=2,"still running");Ok(())
    });
    assert!(result.is_err());
    assert_eq!(sent,[1,2]);
}

fn drain_checked(host:&Host,plan:&[(Info,u64)],partial:bool,check:impl FnOnce()->Result<()>)->Result<()> {
    // This connection owns leases only for this attempt. Disconnect also
    // releases them if a pipe fails or the command is interrupted.
    let mut held=vec![];
    let result=(|| -> Result<()> {
        for (w,_) in plan { host.acquire(&w.id)?; held.push(&w.id); }
        host.watch_upgrade()?;
        sleep(Duration::from_millis(1200));
        let current=host.list()?;
        ensure!(partial || current.iter().filter(|w|w.alive).count()==plan.len(),"Window list changed");
        for (w,g) in plan {
            ensure!(current.iter().any(|v|v.id==w.id && v.alive && v.receive_left==0),"Window changed");
            stable(host,w,*g)?;
        }
        // All input leases are held here. Recheck the complete batch before
        // sending the first exit key, including saved histories on disk.
        host.watch_upgrade()?;
        check()?;
        let pending=process_report(host,&current,false)?;
        ensure!(pending.keys().all(|id|partial && !plan.iter().any(|(w,_)|&w.id==id)),
            "Session processes changed. No exit keys sent.");
        let bindings=if partial {None}else{host.upgrade_identities()?};
        let mut stopped=0;
        let outcome=serial_exits(plan,|(w,g)| {
            ensure!(!host.tasks()?.iter().any(|t|matches!(t["status"].as_str(),Some("queued"|"sent"))
                && (!partial || t["from"]==w.id || t["to"]==w.id || t["from"].is_null() || t["to"].is_null())),"Task pending");
            stable(host,w,*g)?;
            let exit=protocol(&w.kind).context("No managed exit protocol")?;
            let key=exit.key;
            host.input(&w.id,&[key])?;
            if exit.needs_confirmation() {
                let mut acknowledged=false;
                let until=Instant::now()+Duration::from_millis(900);
                while Instant::now()<until {
                    sleep(Duration::from_millis(50));
                    let shot=host.snapshot(&w.id,0)?;
                    if shot.generation!=*g && confirmed(&w.kind,&shot) && Instant::now()<until {
                        host.input(&w.id,&[key])?;
                        acknowledged=true;
                        break
                    }
                }
                ensure!(acknowledged || !host.list()?.iter().any(|v|v.id==w.id && v.alive),
                    "{} did not confirm exit. Inspect the client before retrying.",w.name);
            }
            Ok(())
        },|item| {
            let w=&item.0;
            let until=Instant::now()+exit_wait(std::slice::from_ref(item));
            loop {
                let rows=host.list()?;
                let row=rows.iter().find(|v|v.id==w.id)
                    .with_context(||format!("{} disappeared during exit",w.name))?;
                if !row.alive {stopped+=1;return Ok(())}
                ensure!(Instant::now()<until,
                    "{} still running after exit request. Remaining windows untouched. Inspect with maid --upgrade-host --manage.",w.name);
                sleep(Duration::from_millis(100));
            }
        });
        if outcome.is_err() && !partial && stopped>0 {
            for (w,_) in &plan[..stopped] {
                let restart=bindings.as_ref().and_then(|m|m.get(&w.id))
                    .context("Previous host cannot verify identities")
                    .and_then(|key|host.rollback_exit(&w.id,key));
                match restart {
                    Ok(())=>println!("Restart requested on previous host: {}",w.name),
                    Err(e)=>eprintln!("Check {} with maid --upgrade-host --manage: {e}",w.name),
                }
            }
        }
        outcome
    })();
    for id in held { let _=host.release(id); }
    result
}

pub(super) fn stage_ready(state:&Path)->Result<()> {
    ensure!(std::env::var_os("MAID_REPLY_STATE").is_none(),"Run from outside MAID.");
    let host=Host::negotiated_existing(state)?;
    ensure!(host.skew && host.warning().is_some_and(|s|s.starts_with("Update ready.")),"No eligible host upgrade");
    ensure!(host.durable_stage,"This older host cannot save individual exits. Resolve Wait items and use maid --upgrade-host.");
    storage_check(state)?;
    let plan=inspect_batch(&host,true)?;
    drain_batch(&host,&plan,true)?;
    let until=Instant::now()+exit_wait(&plan);
    loop {
        let saved=host.staged_windows()?;
        if plan.iter().all(|(p,_)|saved.contains(&p.id)){break}
        ensure!(Instant::now()<until,"Not all exits were saved. Run maid --upgrade-host --check and verify History before continuing.");
        sleep(Duration::from_millis(200));
    }
    println!("{} clients exited. Resolve remaining windows and run maid --upgrade-host to restore saved chats.",plan.len());
    Ok(())
}

pub(super) fn run(state:&Path, check:bool)->Result<()> {
    switch(state,check,Host::connect)
}
fn expected_windows(host:&Host, plan:&[(Info,u64)])->Result<Vec<Info>> {
    let mut expected:Vec<_>=plan.iter().map(|(w,_)|w.clone()).collect();
    if host.durable_stage {
        let saved=host.staged_windows()?;
        if !saved.is_empty() {
            let mut rows=host.list()?;
            label_windows(&mut rows,false);
            for id in saved {
                let row=rows.iter().find(|w|w.id==id && !w.alive)
                    .context("Saved window changed. Check Resume before switching.")?;
                ensure!(!expected.iter().any(|w|w.id==id),"Window changed during upgrade. Check again.");
                expected.push(row.clone());
            }
        }
    }
    Ok(expected)
}

fn verify_binding(id:&str,before:&std::collections::BTreeMap<String,String>,
                  after:&std::collections::BTreeMap<String,String>)->Result<()> {
    let saved=before.get(id).filter(|s|!s.is_empty()).context("Missing saved conversation identity")?;
    ensure!(after.get(id)==Some(saved),"Saved conversation identity changed");
    Ok(())
}

// Older hosts have no identity RPC. Read only their committed handoff, before
// the replacement consumes it. Never create a database or replay a record.
fn handoff_bindings(state:&Path, expected:&[Info])->Result<std::collections::BTreeMap<String,String>> {
    let db=rusqlite::Connection::open_with_flags(state.join("window-tasks.sqlite3"),
        rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
    let mut bindings=std::collections::BTreeMap::new();
    for (id,record) in crate::upgrade::pending(&db,env!("MAID_HOST_BUILD"))? {
        let Some(w)=expected.iter().find(|w|w.id==id) else {continue};
        let cp:crate::upgrade::Checkpoint=serde_json::from_str(&record)?;
        cp.validate_identity(&id)?;
        ensure!(cp.info.cwd==w.cwd && cp.info.kind==w.kind && cp.info.secretary==w.secretary,
            "Saved window changed: {}",w.name);
        bindings.insert(id,cp.key.id);
    }
    ensure!(bindings.len()==expected.len(),"Incomplete saved window list");
    Ok(bindings)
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
    println!("Upgrade client: {} | Running host: {}",env!("CARGO_PKG_VERSION"),host.version);
    if !host.skew { println!("Host compatible.");return Ok(()) }
    ensure!(host.warning().is_some_and(|s|s.starts_with("Update ready.")),"Cannot replace a newer or unknown host");
    let inventory=inspect(&host);
    let storage=storage_check(state);
    if let Err(reason)=&storage{println!("Wait   Workspace - {reason}");}
    let plan=inventory?;
    storage?;
    if check { println!("Check only. No input sent.");return Ok(()) }
    ensure!(std::env::var_os("MAID_REPLY_STATE").is_none(),"Run from a terminal outside MAID.");
    let expected=expected_windows(&host,&plan)?;
    let mut before=None;
    // watch_upgrade binds newly discovered Codex histories under our leases.
    drain_checked(&host,&plan,false,||{
        storage_check(state)?;
        before=host.upgrade_identities()?;
        if let Some(map)=&before {
            for w in &expected {
                ensure!(map.get(&w.id).is_some_and(|s|!s.is_empty()),"Missing saved identity for {}",w.name);
            }
        }
        Ok(())
    })?;
    let until=Instant::now()+exit_wait(&plan);
    let grace=Instant::now()+Duration::from_secs(2);
    let mut checked_helpers=false;
    let next=loop {
        let attempt=host.list().and_then(|rows| {
            if !checked_helpers && Instant::now()>=grace && rows.iter().all(|w|!w.alive) {
                checked_helpers=true;
                // Only an explicit switch may clean up its own stopped clients.
                host.upgrade_processes(true,true)?;
            }
            if rows.iter().all(|w|!w.alive) && host.retire_if_safe(state,&rows)? {
                Ok(None)
            } else { Ok(Some(rows)) }
        });
        let rows=match attempt {
            Ok(Some(rows))=>rows,
            Ok(None)=>{
                if before.is_none() && !expected.is_empty() {
                    // Another frontend may already have consumed the handoff.
                    // Always restart; report unavailable verification below.
                    before=handoff_bindings(state,&expected).ok();
                }
                break start(state)?
            }
            Err(e) if Host::connection_closed(&e)=>{
                // A concurrent frontend may be starting the replacement. Never replay input.
                break wait_for_replacement(||Host::negotiated_existing(state))?
            }
            Err(e)=>return Err(e),
        };
        if Instant::now()>=until {
            let mut rows=rows;
            label_windows(&mut rows,false);
            process_report(&host,&rows,false)?;
            for w in rows.iter().filter(|w|w.alive){println!("Still open: {}",w.name);}
            anyhow::bail!("Previous host retained. Check remaining clients and tasks. No forced termination.")
        }
        sleep(Duration::from_millis(200));
    };
    drop(host);
    ensure!(!next.skew,"Another host started. Check maid --diagnose.");
    let mut rows=next.list()?;
    label_windows(&mut rows,false);
    let after=next.upgrade_identities()?;
    let mut failures=0;
    for w in &expected {
        let row=rows.iter().find(|v|v.id==w.id);
        let reason=match row {
            None=>Some("Not listed"),
            Some(v) if v.cwd!=w.cwd || v.kind!=w.kind || v.secretary!=w.secretary=>Some("Window identity changed"),
            Some(v) if !v.alive=>Some(v.activity.as_str()),
            Some(_) if before.as_ref().is_some_and(|map|after.as_ref().is_none_or(|m|verify_binding(&w.id,map,m).is_err()))=>Some("Saved identity not verified"),
            _=>None,
        };
        if let Some(msg)=reason{
            failures+=1;
            println!("Review {}: {}",w.name,crate::plain(msg));
        }
    }
    ensure!(failures==0,"{} of {} need review. Run maid --recovery.",failures,expected.len());
    if !expected.is_empty() && before.is_none() {
        println!("Saved chat IDs could not be compared. Verify reopened chats in MAID.");
    } else if !expected.is_empty() {
        println!("Verified {} saved chat bindings.",expected.len());
    }
    ensure!(!next.upgrade_recovery()?,"Check saved conversations in Resume");
    let extra:Vec<_>=rows.iter().filter(|v|v.alive && !expected.iter().any(|w|w.id==v.id)).collect();
    println!("Host compatible. {} planned windows restarted, {} additional live, {} live total.",
        expected.len(),extra.len(),rows.iter().filter(|v|v.alive).count());
    for w in extra {println!("Additional live window: {}",w.name);}
    println!("Check client prompts in MAID.");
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
    #[cfg(windows)]
    #[test]
    #[ignore="requires compatible MAID_TEST_OLD_EXE and MAID_TEST_NEW_EXE packages"]
    fn compatible_packages_keep_writer_and_draft()->Result<()> {
        use std::{fs,process::{Child,Command}};
        struct Guard(Child);
        impl Drop for Guard {
            fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}
        }
        let root=std::env::temp_dir().join(format!("compatible-{}",crate::test_run_id()));
        fs::create_dir(&root)?;
        let index=root.join("projects.json");
        fs::write(&index,r#"{"projects":{}}"#)?;
        let state=crate::startup::installed_host_state(&index)?;
        fs::create_dir_all(&state)?;
        let install=|name:&str|->Result<Command>{
            let dir=root.join(name);
            fs::create_dir(&dir)?;
            let exe=dir.join("maid.exe");
            fs::copy(std::env::var(name)?,&exe)?;
            fs::write(dir.join("maid-install.json"),serde_json::json!({"index":index}).to_string())?;
            ensure!(crate::startup::installed_index(&exe)?==index,"Wrong isolated index");
            let mut cmd=Command::new(exe);
            for (key,_) in std::env::vars_os(){
                if key.to_string_lossy().to_ascii_uppercase().starts_with("MAID_"){cmd.env_remove(key);}
            }
            cmd.current_dir(&root).env("MAID_NO_UPDATE_CHECK","1");
            Ok(cmd)
        };
        let mut next=install("MAID_TEST_NEW_EXE")?;
        let mut guard=Guard(install("MAID_TEST_OLD_EXE")?.arg("--native-host").arg(&state).spawn()?);
        let deadline=Instant::now()+Duration::from_secs(10);
        let host=loop {
            if let Ok(h)=Host::negotiated_existing(&state){break h}
            ensure!(Instant::now()<deadline,"Isolated host startup timeout");
            sleep(Duration::from_millis(40));
        };
        ensure!(!host.skew,"Old host differs from test build");
        let id=host.create(&root,"shell",false,24,120)?.id;
        host.acquire(&id)?;
        let wait=|text:&str|->Result<()> {
            let deadline=Instant::now()+Duration::from_secs(6);
            loop {
                if let Ok(s)=host.snapshot(&id,0){
                    let mut p=vt100::Parser::new(s.rows,s.cols,0);
                    p.process(&s.data);
                    if p.screen().contents().contains(text){return Ok(())}
                }
                ensure!(Instant::now()<deadline,"Missing shell text: {text}");
                sleep(Duration::from_millis(50));
            }
        };
        wait("MAID local shell ready")?;
        // Drive the packaged MCP process from a newly created isolated shell. Its
        // window credential stays in the environment, never in the JSON stream.
        use serde_json::{json,Value};
        let role="\u{5ba1}\u{6838}\u{5458}";
        let mut requests=String::new();
        for (id,(name,args)) in [
            ("set_role",json!({"role":role})),
            ("window_context",json!({})),
            ("workspace_status",json!({"progress":true})),
            ("awo_report",json!({"delivery":"unknown","summary":"test","checks":"ok",
                "paths":["test.svg"],"issues":[]})),
        ].into_iter().enumerate(){
            let request=json!({"jsonrpc":"2.0","id":id,"method":"tools/call",
                "params":{"name":name,"arguments":args}});
            requests.push_str(&format!("{request}\n"));
        }
        fs::write(root.join("fixture.jsonl"),requests)?;
        host.input(&id,b"\"%MAID_REPLY_EXE%\" --receipt-tool < fixture.jsonl > result.jsonl\r")?;
        let deadline=Instant::now()+Duration::from_secs(10);
        let responses=loop {
            let bytes=fs::read(root.join("result.jsonl")).unwrap_or_default();
            if bytes.iter().filter(|&&b|b==b'\n').count()>=4 {break bytes}
            ensure!(Instant::now()<deadline,"Packaged MCP response timeout");
            sleep(Duration::from_millis(50));
        };
        let rows=std::str::from_utf8(&responses)?.lines().map(serde_json::from_str::<Value>)
            .collect::<Result<Vec<_>,_>>()?;
        assert_eq!(rows.len(),4);
        for (i,row) in rows.iter().enumerate(){
            assert_eq!(row["id"],i);
            assert_eq!(row["result"]["isError"],i>=2);
        }
        let ctx:Value=serde_json::from_str(rows[1]["result"]["content"][0]["text"].as_str().unwrap())?;
        assert_eq!(ctx["client"],"shell");
        assert_eq!(ctx["role"],role);
        assert_eq!(ctx["secretary"],false);
        assert_eq!(ctx["project"],root.file_name().unwrap().to_str().unwrap());
        host.input(&id,b"draft-before")?;
        wait("draft-before")?;
        let out=next.arg("--upgrade-host").output()?;
        let report=String::from_utf8_lossy(&out.stdout);
        println!("{report}");
        ensure!(out.status.success() && report.contains("Host compatible.") &&
            report.contains(&format!("Running host: {}",host.version)) &&
            !report.starts_with(&format!("Upgrade client: {} |",host.version)),
            "Expected distinct compatible packages");
        assert!(guard.0.try_wait()?.is_none());
        let other=Host::negotiated_existing(&state)?;
        assert!(other.acquire(&id).is_err());
        host.input(&id,b"-after")?;
        wait("draft-before-after")?;
        host.release(&id)?;
        other.acquire(&id)?;
        other.release(&id)?;
        host.close(&id)?;
        host.stop_if_idle()?;
        Ok(())
    }
    #[test]
    fn even_an_empty_ready_plan_cannot_override_target_conflict(){
        let error=checked_plan(Err(anyhow::anyhow!("Finish rc.11 first.")),Ok(vec![])).unwrap_err();
        assert!(error.to_string().contains("rc.11"));
        assert!(checked_plan(Ok(()),Err(anyhow::anyhow!("Wait"))).is_err());
    }
    #[test]
    fn input_lease_does_not_hide_manual_exit_requirement(){
        let held=UpgradeBlocker::InputHeld;
        assert!(held.for_client("dsh").contains("Ctrl+D"));
        assert!(held.for_client("pi").contains("No auto-resume"));
        assert!(UpgradeBlocker::UnsupportedClient.for_client("pi").contains("other writers"));
        assert!(UpgradeBlocker::AwaitingClientCheckpoint.for_client("claude").contains("exit inside"));
        assert_eq!(held.for_client("codex"),held.message());
        assert_eq!(UpgradeBlocker::UnfinishedTask.for_client("dsh"),UpgradeBlocker::UnfinishedTask.message());
    }
    #[test]
    fn same_project_windows_cannot_exchange_saved_chats() {
        use std::collections::BTreeMap;
        let original=BTreeMap::from([("a".into(),"one".into()),("b".into(),"two".into())]);
        let swapped=BTreeMap::from([("b".into(),"one".into()),("a".into(),"two".into())]);
        assert!(verify_binding("a",&original,&original).is_ok());
        assert!(verify_binding("a",&original,&swapped).is_err());
        assert!(verify_binding("b",&original,&BTreeMap::new()).is_err());
        assert!(verify_binding("missing",&original,&original).is_err());
    }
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
        assert!(!confirmed("agy",&shot));
        shot.data="────────\r\n> draft\r\n────────\r\n? for shortcuts".as_bytes().to_vec();
        assert!(!empty("agy",&shot));
        shot.data="────────\r\n> \r\n────────\r\npress ctrl+c again to exit".as_bytes().to_vec();
        assert!(confirmed("agy",&shot));
        assert!(!empty("agy",&shot));
        assert!(!confirmed("codex",&shot));
        assert!(!confirmed("grok",&shot));
        shot.hide_cursor=true;
        assert!(!confirmed("agy",&shot));
        shot.hide_cursor=false;
        shot.data="────────\r\n> unsaved\r\n────────\r\npress ctrl+c again to exit".as_bytes().to_vec();
        assert!(!confirmed("agy",&shot));
        for kind in ["unknown","shell","claude","pi","dsh"]{
            assert!(protocol(kind).is_none());
        }
    }

    #[cfg(windows)]
    #[test]
    fn batch_restores_two_windows_and_respects_a_writer()->Result<()> { batch(false,false,false) }
    #[cfg(windows)]
    #[test]
    fn staged_windows_reopen_after_unbound_client_is_resolved()->Result<()> { batch(true,false,false) }
    #[cfg(windows)]
    #[test]
    #[ignore]
    fn installed_grok_shutdown()->Result<()> {batch(false,true,false)}

    #[cfg(windows)]
    #[test]
    #[ignore="requires MAID_TEST_MSVC_BIN and Windows Job isolation"]
    fn batch_retires_verified_vctip()->Result<()> {batch(false,false,true)}

    #[cfg(windows)]
    fn batch(stage:bool,grok:bool,residue:bool)->Result<()> {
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
            if !old && !grok {cmd.env("NO_COLOR","1").env("MAID_TEST_COLOR_PROBE","1");}
            cmd.env_remove("MAID_TEST_RESIDUAL_BIN");
            if old && residue {cmd.env("MAID_TEST_RESIDUAL_BIN",std::env::var("MAID_TEST_MSVC_BIN")?);}
            if old && stage {cmd.env("MAID_NO_IDENTITY_FIXTURE","1").env("MAID_TEST_OVERDRAW","1");}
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
        if grok {
            let cwd=std::env::var("MAID_GROK_TEST_CWD")?;
            let project=Path::new(&cwd);
            let key=crate::history::catalog(project,&["grok".into()])?.rows.into_iter().next().context("Missing isolated test history")?.key;
            let w=writer.resume(project,&key,30,120)?;
            let wait_idle=|h:&Host|->Result<()> {
                for _ in 0..100 {
                    let shot=h.snapshot(&w.id,0)?;
                    if empty("grok",&shot){return Ok(())}
                    let mut parser=vt100::Parser::new(shot.rows,shot.cols,0);
                    parser.process(&shot.data);
                    if activity_label("grok",parser.screen())=="Needs input" {
                        anyhow::bail!("Grok requires user input. Check sign-in in the isolated test profile.");
                    }
                    sleep(Duration::from_millis(150));
                }
                anyhow::bail!("Grok prompt unavailable")
            };
            wait_idle(&writer)?;
            let mut current=None;
            switch(&state,false,|_|{
                assert!(old.0.wait()?.success());
                let (guard,h)=launch(false)?;
                current=Some(guard);
                Ok(h)
            })?;
            let new=Host::negotiated_existing(&state)?;
            wait_idle(&new)?;
            assert_eq!(new.resume(project,&key,30,120)?.id,w.id);
            assert_eq!(new.list()?.len(),1);
            new.close(&w.id)?;
            new.stop_if_idle()?;
            return Ok(())
        }
        for n in 1..=2{
            let id=format!("22000000-0000-0000-0000-{:012}",n);
            let file=format!("rollout-2026-12-10T00-00-00-{id}.jsonl");
            let meta=serde_json::json!({"type":"session_meta","payload":{"id":id,"cwd":base,"source":"cli"}});
            fs::write(logs.join(&file),format!("{meta}\n"))?;
            let key=crate::history::Key{client:crate::history::Client::Codex,id,log:Some(Path::new("2026/12/10").join(file))};
            let row=if stage && n==1 {writer.resume_plain_fixture(&base,&key)?}
                else {writer.resume(&base,&key,24,80)?};
            ids.push(row.id);
        }
        let original=writer.list()?;
        assert_eq!(writer.upgrade_identities()?.is_none(),stage);
        let unbound=writer.create(&base,"codex",false,24,80)?;
        let blockers=writer.upgrade_blockers()?;
        assert_eq!(blockers.get(&unbound.id),Some(&UpgradeBlocker::NoBoundHistory));
        for id in &ids {assert_eq!(blockers.get(id),Some(&UpgradeBlocker::AwaitingClientCheckpoint));}
        assert!(run(&state,true).is_err());
        assert!(run(&state,false).is_err());
        assert_eq!(writer.list()?.iter().filter(|w|w.alive).count(),3);
        if stage {
            for _ in 0..80{
                if writer.list()?.iter().filter(|w|ids.contains(&w.id)).all(|w|w.activity=="Idle"){break}
                sleep(Duration::from_millis(40));
            }
            let checker=Host::negotiated_existing(&state)?;
            let shot=writer.snapshot(&ids[0],0)?;
            let mut parser=vt100::Parser::new(shot.rows,shot.cols,0);
            parser.process(&shot.data);
            assert!(parser.screen().contents().contains("cogpt-5.4idefault \u{b7}oD:"));
            let mut plan=inspect_batch(&checker,true)?;
            assert_eq!(plan.len(),2);
            plan[0].1=u64::MAX; // harmless frame change must settle without replaying exit
            drain_batch(&checker,&plan,true)?;
            for _ in 0..80 {
                if writer.list()?.iter().filter(|w|w.alive).count()==1{break}
                sleep(Duration::from_millis(50));
            }
            let live=writer.list()?.into_iter().filter(|w|w.alive).collect::<Vec<_>>();
            assert_eq!(live.len(),1);
            assert_eq!(live[0].id,unbound.id);
            drop(checker);
            let reconnected=Host::negotiated_existing(&state)?;
            let until=Instant::now()+Duration::from_secs(4);
            while reconnected.staged_windows()?.len()!=2 {
                ensure!(Instant::now()<until,"Staged windows did not persist");
                sleep(Duration::from_millis(60));
            }
            let audit=rusqlite::Connection::open_with_flags(state.join("window-tasks.sqlite3"),rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            assert_eq!(audit.query_row("SELECT count(*) FROM upgrade_checkpoints WHERE progress='pending'",[],|r|r.get::<_,usize>(0))?,2);
            assert!(writer.close(&ids[0]).is_err());
            assert!(writer.list()?.iter().any(|w|w.id==unbound.id && w.alive));
            let expected=expected_windows(&reconnected,&[])?;
            assert_eq!(expected.len(),2);
            assert!(ids.iter().all(|id|expected.iter().any(|w|&w.id==id)));
            writer.close(&unbound.id)?;
        } else {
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
        let plan=inspect(&checker)?;
        let audit_error=drain_checked(&checker,&plan,false,||{
            assert_eq!(checker.upgrade_identities()?.unwrap().len(),2);
            anyhow::bail!("identity check failed")
        }).unwrap_err();
        assert_eq!(audit_error.to_string(),"identity check failed");
        if !residue {
            let bindings=checker.upgrade_identities()?;
            let second=&plan[1].0.id;
            let first=&plan[0].0.id;
            let saved=&bindings.as_ref().unwrap()[first];
            checker.acquire(first)?;
            checker.watch_upgrade()?;
            assert!(writer.rollback_exit(first,saved).is_err());
            assert!(checker.rollback_exit(first,saved).is_err());
            checker.release(first)?;
            let error=drain_checked(&checker,&plan,false,||{
                checker.input(second,b"d")?;
                for _ in 0..100 {
                    if !empty("codex",&checker.snapshot(second,0)?){return Ok(())}
                    sleep(Duration::from_millis(20));
                }
                anyhow::bail!("Draft not rendered")
            }).unwrap_err();
            assert!(error.to_string().contains("prompt changed"),"{error}");
            assert_eq!(checker.upgrade_identities()?,bindings);
            assert_eq!(checker.list()?.iter().filter(|w|w.alive).count(),2);
            assert!(checker.staged_windows()?.is_empty());
            assert!(checker.rollback_exit(first,saved).is_err());
            assert!(!empty("codex",&checker.snapshot(second,0)?));
            writer.acquire(second)?;
            writer.input(second,&[21])?;
            writer.release(second)?;
            for _ in 0..100 {
                if writer.list()?.iter().all(|w|w.activity=="Idle"){break}
                sleep(Duration::from_millis(40));
            }
        }
        for id in &ids {
            writer.acquire(id)?;
            writer.release(id)?;
        }
        assert_eq!(writer.list()?.iter().filter(|w|w.alive).count(),2);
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
        }
        let mut current=None;
        switch(&state,false,|_|{
            assert!(old.0.wait()?.success());
            if residue {
                assert_eq!(fs::read_dir(&base)?.flatten().filter(|e|e.file_name().to_string_lossy().starts_with("residual-")).count(),2);
            }
            let pending=handoff_bindings(&state,&original)?;
            for (n,id) in ids.iter().enumerate(){
                assert_eq!(pending[id],format!("22000000-0000-0000-0000-{:012}",n+1));
            }
            let (guard,h)=launch(false)?;
            current=Some(guard);
            Ok(h)
        })?;
        let new=Host::negotiated_existing(&state)?;
        let restored=new.list()?;
        let deadline=Instant::now()+Duration::from_secs(5);
        while fs::read_dir(&base)?.flatten().filter(|e|e.file_name().to_string_lossy().starts_with("color-")).count()!=2 {
            ensure!(Instant::now()<deadline,"Restored client inherited monochrome environment");
            sleep(Duration::from_millis(40));
        }
        assert_eq!(restored.iter().filter(|r|r.alive).count(),2);
        for id in ids {
            assert!(restored.iter().any(|r|r.id==id && r.alive));
            new.close(&id)?;
        }
        new.stop_if_idle()?;
        Ok(())
    }
}

fn assess<'a>(host:&Host,w:&'a Info,blocker:Option<UpgradeBlocker>)->Result<Result<u64,&'a str>>{
    Ok(match blocker {
        Some(UpgradeBlocker::AwaitingClientCheckpoint)=>{
            if let Some(reason)=checkpoint_wait(host,w){Err(reason)}
            else if !Path::new(&w.cwd).is_dir(){Err("Project directory unavailable")}
            else if !cfg!(test) && !crate::session::available(&w.kind){Err("Client executable unavailable")}
            else {
                let shot=host.snapshot(&w.id,0)?;
                if empty(&w.kind,&shot){Ok(shot.generation)}else{Err("Cannot confirm an empty prompt")}
            }
        }
        Some(reason)=>Err(reason.for_client(&w.kind)),
        None=>Err("Refresh the window list"),
    })
}

fn answer(prompt:&str)->Result<String>{
    use std::io::Write;
    print!("{prompt} ");
    std::io::stdout().flush()?;
    let mut line=String::new();
    std::io::stdin().read_line(&mut line)?;
    Ok(line.trim().to_owned())
}

pub(super) fn manage(state:&Path)->Result<()>{
    let host=Host::negotiated_existing(state).context("No reachable host. Run maid --diagnose.")?;
    if !host.skew {println!("Host compatible.");return Ok(())}
    loop {
        let rows=host.list()?;
        let mut labels=rows.clone();
        label_windows(&mut labels,false);
        let blockers=host.upgrade_blockers()?;
        let mut ready=0;
        let mut wait=0;
        println!("Host upgrade pending: {} -> {}",host.version,env!("CARGO_PKG_VERSION"));
        if let Err(e)=host.check_target(){println!("Target paused: {e}")}
        let processes=process_report(&host,&labels,false)?;
        for (i,w) in rows.iter().enumerate(){
            let reason=blockers.get(&w.id).copied();
            let status=if processes.contains_key(&w.id){Some("Process pending")}else if w.alive {assess(&host,w,reason)?.err()} else {reason.map(|r|r.message())};
            let label=if let Some(msg)=status {wait+=1;msg}
                else if w.alive {ready+=1;"Ready"} else {"Stopped"};
            println!("{}  {}  | {}",i+1,labels[i].name,label);
        }
        for (id,b) in &blockers {
            if !rows.iter().any(|w|&w.id==id){wait+=1;println!("Unlisted window: {}",b.message());}
        }
        println!("{ready} ready | {wait} need attention. No exit keys sent.");
        println!("Keep / Relink saves a stopped entry only. Save work and exit inside the client yourself. Do not use Close.");
        if !processes.is_empty() {
            println!("[T] Clean verified VCTIP only in stopped sessions, then refresh");
        }
        let line=answer("[O] Open MAID  [L number] Relink  [S number] Skip recovery / keep entry  [R] Refresh  [C] Cancel this check >")?;
        let mut args=line.split_whitespace();
        let action=args.next().unwrap_or("").to_ascii_lowercase();
        match action.as_str(){
            "c"|""=>return Ok(()),
            "o"=>{drop(host);ensure!(std::process::Command::new(std::env::current_exe()?).env_remove("MAID_PROJECT_INDEX").env_remove("MAID_WORKBENCH_CONFIG").status()?.success(),"Workbench closed with an error");return Ok(())},
            "t"=>{process_report(&host,&labels,true)?;sleep(Duration::from_millis(200));continue},
            "l"|"s"=>{},
            _=>continue,
        }
        let Some(i)=args.next().and_then(|n|n.parse::<usize>().ok()).and_then(|n|n.checked_sub(1)).filter(|&i|i<rows.len()) else{continue};
        let w=&rows[i];
        if w.kind=="shell" || (w.alive && !matches!(blockers.get(&w.id),Some(UpgradeBlocker::NoBoundHistory|UpgradeBlocker::UnsupportedClient))){
            println!("Only unbound, unsupported or stopped clients can be kept. Resolve work and release input first.");continue
        }
        let key=if action=="l"{
            let catalog=crate::history::catalog(Path::new(&w.cwd),std::slice::from_ref(&w.kind))?;
            for (n,row) in catalog.rows.iter().enumerate(){println!("{}  {}  {}",n+1,crate::plain(&row.title),row.key.id)}
            let Some(row)=answer("Choose verified history number or Enter to cancel:")?.parse::<usize>().ok()
                .and_then(|n|n.checked_sub(1)).and_then(|n|catalog.rows.get(n)) else{continue};
            crate::history::verify_saved_identity(&row.key,Path::new(&w.cwd))?;
            Some(row.key.clone())
        }else{None};
        println!("{}: {} (no automatic launch)",labels[i].name,key.as_ref().map_or("keep without history",|k|k.id.as_str()));
        if answer("Type KEEP to confirm:")?!="KEEP"{continue}
        ensure!(host.list()?.iter().any(|r|r.id==w.id && r.cwd==w.cwd && r.kind==w.kind && r.secretary==w.secretary),"Window changed");
        crate::host::registry::keep(state,w,key.as_ref())?;
        println!("Saved for migration. Existing verified entries take priority. After normal exit run maid --upgrade-host --check.");
    }
}

fn storage_check(state:&Path)->Result<()>{
    let file=state.join("window-tasks.sqlite3");
    std::fs::OpenOptions::new().read(true).write(true).open(&file)
        .context("Cannot open the existing recovery database for writing")?;
    ensure!(!state.metadata()?.permissions().readonly() || cfg!(windows),"State directory is read-only");
    #[cfg(windows)] {
        use std::os::windows::ffi::OsStrExt;
        let path:Vec<_>=state.as_os_str().encode_wide().chain([0]).collect();
        let mut free=0u64;
        let ok=unsafe{winapi::um::fileapi::GetDiskFreeSpaceExW(path.as_ptr(),(&mut free as *mut u64).cast(),
            std::ptr::null_mut(),std::ptr::null_mut())};
        ensure!(ok!=0,"Cannot check free disk space");
        let db=rusqlite::Connection::open_with_flags(&file,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        let migrating:bool=db.query_row("SELECT NOT EXISTS(SELECT 1 FROM sqlite_master WHERE name='conversations')",[],|r|r.get(0))?;
        let mut needed=16*1024*1024u64;
        if migrating{
            for p in [&file,&state.join("external-bindings.sqlite3"),&state.join("../roles.sqlite3")]{
                if p.try_exists()?{needed=needed.saturating_add(p.metadata()?.len());}
            }
        }
        ensure!(free>=needed,"Insufficient space for recovery and backup (need at least {} MiB)",needed.div_ceil(1048576));
    }
    Ok(())
}

pub(super) fn recovery(state:&Path,interactive:bool)->Result<()>{
    let host=Host::negotiated_existing(state).context("Open MAID first")?;
    ensure!(!host.skew,"Finish the host switch first: maid --upgrade-host --manage");
    loop{
        let (mut rows,eligible):(Vec<_>,Vec<_>)=host.recovery_list()?.into_iter().unzip();
        label_windows(&mut rows,true);
        let live=rows.iter().filter(|w|w.alive).count();
        let retry=eligible.iter().filter(|&&v|v).count();
        println!("Session recovery | {} total | {live} live | {retry} retryable | {} other stopped",rows.len(),rows.len()-live-retry);
        for (n,w) in rows.iter().enumerate(){
            let status=if !w.alive && w.starts_new{"No verified history. Open History / Relink in MAID"}else{&w.activity};
            println!("{}  {} | {} {}",n+1,w.name,crate::plain(status),if eligible[n]{"[Retry]"}else{""});
        }
        if !interactive || retry==0{return Ok(())}
        let line=answer("[F] Retry failed  [number] Retry one  [R] Refresh  [Enter] Back >")?;
        if line.is_empty(){return Ok(())}
        let all=line.eq_ignore_ascii_case("f");
        let selected=line.parse::<usize>().ok();
        for (n,w) in rows.iter().enumerate(){
            if !eligible[n] || (!all && selected!=Some(n+1)){continue}
            match host.retry_failure(&w.id){
                Ok(())=>println!("Started {}",w.name),
                Err(e)=>println!("{}: {}",w.name,crate::plain(&e.to_string())),
            }
        }
        if !host.connected(){anyhow::bail!("Connection lost. Recheck before retrying.")}
    }
}
