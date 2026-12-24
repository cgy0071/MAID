 pub(super) fn isolated_agy_startup() -> Result<(Session,std::path::PathBuf)> {
    static NEXT: std::sync::atomic::AtomicUsize=std::sync::atomic::AtomicUsize::new(0);
    let nonce=NEXT.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
    let base=std::env::temp_dir().join(format!("maid-agy-onboarding-{}-{nonce}",crate::test_run_id()));
    std::fs::create_dir(&base)?;
    let project=base.join("project");
    let profile=base.join("profile");
    std::fs::create_dir(&project)?;
    std::fs::create_dir(&profile)?;
    let home=profile.to_str().context("Invalid profile path")?;
    let s=Session::spawn_with_args(&project,"agy",36,120,Some(true),
        &[("USERPROFILE",home),("HOME",home),("APPDATA",home),("LOCALAPPDATA",home),
          ("GEMINI_CLI_HOME",home),("XDG_CONFIG_HOME",home),("XDG_DATA_HOME",home),
          ("HTTPS_PROXY","http://127.0.0.1:1"),("HTTP_PROXY","http://127.0.0.1:1")],
        &["--sandbox","--no-server"])?;
    Ok((s,project))
 }
 #[test]
 #[ignore="requires installed AGY; clean temporary profile, no input"]
 fn agy_clean_startup_gate() -> Result<()> {
    let (s,_)=isolated_agy_startup()?;
    for (rows,cols) in [(36,120),(24,84),(48,160)] {
        s.resize(rows,cols)?;
        let until=Instant::now()+Duration::from_secs(12);
        loop {
            thread::sleep(Duration::from_millis(400));
            let p=s.parser.lock().unwrap();
            let screen=p.screen();
            let hint=target_hint("agy",screen);
            if matches!(hint,Some("agy_theme_setup"|"agy_data_consent"|"project_trust"|"agy_eligibility_failed")) {
                ensure!(client_blocks_submission("agy",screen) && !empty_dispatch_prompt("agy",screen),
                    "AGY startup permitted dispatch");
                eprintln!("{cols}x{rows}: {hint:?} activity={}",activity_label("agy",screen));
                assert_eq!(activity_label("agy",screen),
                    if hint==Some("agy_eligibility_failed") {"Error"} else {"Needs input"});
                break
            }
            ensure!(s.alive() && Instant::now()<until,"AGY gate not observed: {cols}x{rows} {hint:?} alive={} activity={}",s.alive(),activity_label("agy",screen));
        }
    }
    Ok(())
 }
 #[test]
 #[ignore="read-only post-upgrade audit; requires explicit index, role snapshot and expected live count"]
 fn restored_host_has_distinct_bindings_and_preserved_roles() -> Result<()> {
    let index=std::path::PathBuf::from(std::env::var("MAID_TEST_INDEX")?);
    let snapshot=std::path::PathBuf::from(std::env::var("MAID_TEST_ROLE_SNAPSHOT")?);
    let expected=std::env::var("MAID_TEST_LIVE_COUNT")?.parse::<usize>()?;
    ensure!(expected>0,"Expected a nonempty restored workspace");
    let state=crate::startup::installed_host_state(&index)?;
    let host=Host::negotiated_existing(&state)?;
    let before=crate::ledger::role_labels(&snapshot)?;
    let now=crate::ledger::role_labels(&state.parent().context("No state root")?.join("roles.sqlite3"))?;
    let rows=host.list()?;
    let bindings=host.upgrade_identities()?.context("Missing identity support")?;
    let mut seen=std::collections::HashSet::new();
    let mut named=0;
    for row in rows.iter().filter(|r|r.alive) {
        let id=bindings.get(&row.id).filter(|s|!s.is_empty()).context("Unbound live client")?;
        ensure!(seen.insert((&row.kind,id)),"Duplicate client binding");
        ensure!(before.get(&row.id)==now.get(&row.id),"Role differs from pre-upgrade snapshot");
        if now.get(&row.id).is_some_and(|s|!s.trim().is_empty()){named+=1;}
    }
    ensure!(seen.len()==expected,"Unexpected live count");
    println!("Distinct saved bindings: {}; unchanged named roles: {named}",seen.len());
    Ok(())
 }

 #[test]
 fn old_plan_guidance_is_read_only_and_requires_an_installed_build() -> Result<()> {
    let root=std::env::temp_dir().join(format!("maid-owner's-{}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
    let old="Release input or finish upgrading to 0.12.0-rc.15 before switching targets.";
    let current=root.join("releases/current/maid.exe");
    let missing=target_advice(old,&current).unwrap();
    assert!(missing.contains("Ctrl+]") && !missing.contains("maid.exe"));
    assert!(target_advice(&old.replace("0.12.0-rc.15","../other"),&root).is_none());
    assert!(target_advice("Connection lost",&root).is_none());
    let dir=root.join("releases/0.12.0-rc.15");
    std::fs::create_dir(&root)?;
    std::fs::create_dir(root.join("releases"))?;
    std::fs::create_dir(&dir)?;
    let exe=dir.join("maid.exe");
    std::fs::write(&exe,b"fixture")?;
    assert!(!target_advice(old,&current).unwrap().contains("maid.exe"));
    let config=dir.join("maid-install.json");
    let index=crate::startup::installed_index(&current)?;
    std::fs::write(&config,json!({"index":index}).to_string())?;
    let hint=target_advice(old,&current).unwrap();
    let started=target_advice("Recovery already started. Finish upgrading to 0.12.0-rc.15 first.",&current).unwrap();
    std::fs::remove_file(config)?;
    std::fs::remove_file(exe)?;
    std::fs::remove_dir(dir)?;
    std::fs::remove_dir(root.join("releases"))?;
    std::fs::remove_dir(root)?;
    assert!(hint.contains("owner''s") && hint.ends_with("maid.exe' --upgrade-host --check"));
    assert!(!started.contains("Ctrl+]") && started.ends_with("--check"));
    Ok(())
 }
 #[test]
 fn close_releases_only_its_own_upgrade_tracking() -> Result<()> {
    let db=rusqlite::Connection::open_in_memory()?;
    init_task_ledger(&db)?;
    crate::upgrade::init(&db)?;
    let mut h=Hub{db:Some(db),..Default::default()};
    let create=json!({"op":"create","kind":"shell","cwd":std::env::temp_dir(),"rows":16,"cols":80});
    let first=h.op(1,create.clone())?["id"].as_str().unwrap().to_owned();
    let other=h.op(1,create)?["id"].as_str().unwrap().to_owned();
    let old="host-1-1111111111111111";
    let next="host-1-2222222222222222";
    h.track_upgrade(old,Some("0.12.0-rc.15"),1)?;
    h.upgrading.as_mut().unwrap().1.extend([first.clone(),other.clone()]);
    let close=json!({"op":"close","id":first});
    h.entries.get_mut(&first).unwrap().writer=Some(7);
    assert!(h.check_target(next,Some("0.12.0-rc.16"),1).unwrap_err().to_string().contains("Ctrl+]"));
    h.db()?.execute("INSERT INTO upgrade_checkpoints VALUES (?1,?2,'{}','closing')",[first.as_str(),old])?;
    assert!(h.op(1,close.clone()).is_err());
    assert!(h.check_target(next,Some("0.12.0-rc.16"),1).unwrap_err().to_string().contains("Recovery already started"));
    h.entries.get_mut(&first).unwrap().writer=None;
    h.db()?.execute_batch("CREATE TRIGGER reject_close BEFORE DELETE ON upgrade_checkpoints BEGIN SELECT RAISE(ABORT,'blocked'); END;")?;
    assert!(h.op(1,close.clone()).is_err());
    assert!(h.entries.contains_key(&first) && h.upgrading.as_ref().unwrap().1.contains(&first));
    h.db()?.execute_batch("DROP TRIGGER reject_close")?;
    h.db()?.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return) VALUES ('pending',?1,?2,'test',0)",[&other,&first])?;
    h.db()?.execute_batch("CREATE TRIGGER reject_task BEFORE UPDATE ON tasks BEGIN SELECT RAISE(ABORT,'blocked'); END;")?;
    assert!(h.op(1,close.clone()).is_err());
    assert!(h.db()?.query_row("SELECT EXISTS(SELECT 1 FROM upgrade_checkpoints WHERE id=?1)",[&first],|r|r.get::<_,bool>(0))?);
    assert!(h.entries.contains_key(&first) && h.upgrading.as_ref().unwrap().1.contains(&first));
    h.db()?.execute_batch("DROP TRIGGER reject_task")?;
    h.op(1,close)?;
    assert_eq!(h.db()?.query_row("SELECT failure_reason FROM tasks WHERE task_id='pending'",[],|r|r.get::<_,String>(0))?,"target_closed");
    let tracked=&h.upgrading.as_ref().unwrap().1;
    assert!(!tracked.contains(&first) && tracked.contains(&other));
    h.track_upgrade(next,Some("0.12.0-rc.16"),1)?;
    assert_eq!(h.upgrading.as_ref().unwrap().0,next);
    Ok(())
 }
 #[test]
 fn upgrade_plan_advances_only_before_recovery() -> Result<()> {
    let db=rusqlite::Connection::open_in_memory()?;
    crate::upgrade::init(&db)?;
    let mut h=Hub{db:Some(db),..Default::default()};
    let a="host-1-1111111111111111";
    let b="host-1-2222222222222222";
    h.track_upgrade(a,Some("0.12.0-rc.9"),1)?;
    assert!(h.check_target(b,None,2).is_err());
    assert!(h.check_target(b,Some("0.12.0-rc.9"),2).is_err());
    h.check_target(b,Some("0.12.0-rc.10"),2)?;
    assert_eq!(h.upgrading.as_ref().unwrap().0,a);
    h.upgrading.as_mut().unwrap().1.insert("tracked".into());
    assert!(h.restart_client(2,"tracked",false).unwrap_err().to_string().contains("reserved"));
    h.upgrading.as_mut().unwrap().1.clear();
    h.db()?.execute("INSERT INTO upgrade_checkpoints VALUES ('x',?1,'{}','closing')",[a])?;
    assert!(h.track_upgrade(b,Some("0.12.0-rc.10"),2).is_err());
    assert!(h.restart_client(2,"x",false).unwrap_err().to_string().contains("checkpoint"));
    h.db()?.execute("UPDATE upgrade_checkpoints SET progress='pending'",[])?;
    assert!(h.track_upgrade(b,Some("0.12.0-rc.10"),2).is_err());
    h.db()?.execute("DELETE FROM upgrade_checkpoints",[])?;
    h.track_upgrade(b,Some("0.12.0-rc.10"),2)?;
    assert!(h.track_upgrade(a,Some("0.12.0-rc.9"),1).is_err());
    assert_eq!(h.upgrading.as_ref().unwrap().0,b);
    Ok(())
 }
 use super::*;
 #[test]
 fn deep_scrollback_snapshots_keep_only_the_requested_visible_rows() {
    let mut p=vt100::Parser::new(4,20,100);
    p.process((1..=80).map(|line|format!("LINE-{line:02}")).collect::<Vec<_>>().join("\r\n").as_bytes());
    for (offset,first) in [(76,1),(73,4),(0,77)] {
        let frame=snapshot_at(&mut p,offset,1);
        assert_eq!((frame.scroll,frame.max_scroll),(offset,Some(76)));
        let mut replay=vt100::Parser::new(frame.rows,frame.cols,0);
        replay.process(&frame.data);
        let expected=(first..first+4).map(|line|format!("LINE-{line:02}")).collect::<Vec<_>>().join("\n");
        assert_eq!(replay.screen().contents(),expected);
    }
 }
 #[test]
 fn scrollback_survives_restoring_a_cursor_saved_before_resize() {
    let mut p=vt100::Parser::new(30,80,100);
    for line in 1..=80 { p.process(format!("LINE-{line:02}\r\n").as_bytes()); }
    p.process(b"\x1b[30;78H\x1b7");
    p.set_size(26,48);
    p.process(b"\x1b8X");
    let live=snapshot_at(&mut p,0,1);
    let older=snapshot_at(&mut p,3,1);
    assert_eq!((live.rows,live.cols,live.cursor_position),(26,48,Some((25,48))));
    assert_eq!(older.scroll,3);
    assert_ne!(older.data,live.data);
    assert_eq!(p.screen().scrollback(),0);
 }
 #[test]
 fn shrinking_through_a_wide_cell_allows_erase_and_redraw() {
    let mut p=vt100::Parser::new(30,80,100);
    p.process("\x1b[15;48H\u{4e2d}".as_bytes());
    p.set_size(26,48);
    p.process(b"\x1b[15;48H\x1b[KX");
    let live=snapshot_at(&mut p,0,1);
    let mut view=vt100::Parser::new(live.rows,live.cols,0);
    view.process(&live.data);
    assert_eq!(view.screen().cell(14,47).unwrap().contents(),"X");
    p.set_size(26,1);
    p.process("\x1b[1;1H\u{4e2d}".as_bytes());
    assert_eq!(p.screen().cell(0,0).unwrap().contents(),"?");
 }
 #[test]
 fn snapshots_preserve_cursor_modes_and_bound_history() -> Result<()> {
    let mut p=vt100::Parser::new(3,12,20);
    p.process(b"1\r\n2\r\n3\r\n4\r\n5");
    let history=snapshot_at(&mut p,usize::MAX,7);
    assert_eq!((history.scroll,history.max_scroll),(2,Some(2)));
    assert_eq!(p.screen().scrollback(),0);
    p.process(b"\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[2;7H");
    let s=snapshot_at(&mut p,0,8);
    assert_eq!(s.cursor_position,Some((1,6)));
    assert!(s.hide_cursor && s.mouse_mode && s.alternate_screen);
    p.process(b"\x1b[?25h\x1b[?1000l\x1b[?1049l");
    let s=snapshot_at(&mut p,0,9);
    assert!(!s.hide_cursor && !s.mouse_mode && !s.alternate_screen);
    let legacy:Snapshot=serde_json::from_value(json!({"data":[],"rows":3,"cols":12,"scroll":0,"generation":2}))?;
    assert_eq!((legacy.cursor_position,legacy.max_scroll),(None,None));
    Ok(())
 }
 #[test]
 fn native_drag_snapshot_and_encoding()->Result<()>{
    let mut p=vt100::Parser::new(20,80,0);
    p.process(b"\x1b[?1000h\x1b[?1006h");
    assert!(!drag_capable(p.screen()));
    p.process(b"\x1b[?1002h");
    let mut front=vt100::Parser::new(20,80,0);
    front.process(&snapshot_at(&mut p,0,1).data);
    assert!(drag_capable(front.screen()));
    for (phase,expected) in [("down","0;8;3M"),("move","32;8;3M"),("older","64;8;3M"),("newer","65;8;3M"),("up","0;8;3m")]{
        assert_eq!(pointer_bytes(p.screen(),(20,80),(2,7),phase)?,format!("\x1b[<{expected}").as_bytes());
    }
    assert!(pointer_bytes(p.screen(),(20,80),(20,0),"down").is_err());
    assert!(pointer_bytes(p.screen(),(20,70),(0,0),"down").is_err());
    Ok(())
 }
 #[test]
 fn wheel_uses_child_coordinates_modes_and_lease() -> Result<()> {
    let mut p=vt100::Parser::new(24,300,20);
    assert!(wheel_bytes(p.screen(),1,2,true).is_err());
    p.process(b"\x1b[?1049h");
    assert_eq!(wheel_bytes(p.screen(),1,2,true)?,b"\x1b[A");
    p.process(b"\x1b[?1h");
    assert_eq!(wheel_bytes(p.screen(),1,2,false)?,b"\x1bOB");
    p.process(b"\x1b[?1000h");
    assert_eq!(wheel_bytes(p.screen(),1,2,false)?,b"\x1b[Ma#\x22");
    assert!(wheel_bytes(p.screen(),1,230,true).is_err());
    p.process(b"\x1b[?1005h");
    assert_eq!(wheel_bytes(p.screen(),1,230,true)?,b"\x1b[M\x60\xc4\x87\x22");
    p.process(b"\x1b[?1006h");
    assert_eq!(wheel_bytes(p.screen(),1,230,true)?,b"\x1b[<64;231;2M");
    assert!(wheel_bytes(p.screen(),24,2,true).is_err());
    let mut hub=Hub{db:Some(rusqlite::Connection::open_in_memory()?),..Default::default()};
    init_task_ledger(hub.db()?)?;
    let a=hub.op(1,json!({"op":"create","kind":"shell","cwd":std::env::temp_dir(),"rows":12,"cols":60}))?;
    let id=a["id"].as_str().unwrap();
    let wheel=json!({"op":"wheel","id":id,"row":1,"col":2,"up":true});
    assert!(hub.op(1,wheel.clone()).is_err());
    hub.op(1,json!({"op":"acquire","id":id}))?;
    let e=hub.entries.get_mut(id).unwrap();
    e.grant=Some(ReceiveGrant{left:8,expires:None,explicit:true,sent:None});
    e.session.parser.lock().unwrap().process(b"\x1b[?1000h\x1b[?1006h");
    assert!(hub.op(2,wheel.clone()).is_err());
    hub.op(1,wheel.clone())?;
    assert_eq!(hub.entries[id].grant.as_ref().unwrap().left,8);
    hub.entries[id].session.parser.lock().unwrap().process(b"\x1b[?1000l");
    assert!(hub.op(1,wheel).is_err());
    Ok(())
 }
 #[test]
 fn older_codex_placeholder_cannot_authorize_a_new_draft() {
    for cols in [22, 84, 160] {
        for draft in ["› private draft", "› [Pasted Content 1363 chars]", "›"] {
            let mut p=vt100::Parser::new(18,cols,0);
            p.process(format!("› Ask Codex to do anything\r\n{draft}\r\ngpt-test high · ~/project").as_bytes());
            assert!(!empty_dispatch_prompt("codex",p.screen()),"draft at {cols} columns");
            assert_ne!(activity_label("codex",p.screen()),"Idle");
            assert!(bridge::gate::observe("codex",p.screen())["model"].is_null());
            p.process("\r\n› Ask Codex to do anything\r\ngpt-test high · ~/project".as_bytes());
            assert!(empty_dispatch_prompt("codex",p.screen()));
            assert_eq!(activity_label("codex",p.screen()),"Idle");
        }
    }
 }
 #[test]
 fn codex_idle_prompt_after_soft_wrapped_border() {
    for cols in [22, 40] {
        let mut p = vt100::Parser::new(12, cols, 0);
        p.process(format!("{}\u{203a} Ask Codex to do anything", "\u{2500}".repeat(usize::from(cols))).as_bytes());
        assert!(p.screen().contents().contains("\u{2500}\u{203a}"));
        assert!(empty_dispatch_prompt("codex", p.screen()), "empty composer at {cols} columns");
        p.process(b" draft");
        assert!(!empty_dispatch_prompt("codex", p.screen()));
        p.process("\r\nWorking (22s, esc to interrupt)\r\n\u{203a} Ask Codex to do anything".as_bytes());
        assert!(!empty_dispatch_prompt("codex", p.screen()), "busy at {cols} columns");
    }
 }
 #[test]
 fn idle_ai_accepts_messages_without_grants_only_after_release()->Result<()>{
    let db=rusqlite::Connection::open_in_memory()?;
    init_task_ledger(&db)?;
    let mut h=Hub{db:Some(db),..Default::default()};
    let create=json!({"op":"create","kind":"shell","cwd":std::env::temp_dir(),"rows":16,"cols":90});
    let src=h.op(1,create.clone())?["id"].clone();
    for (kind,prompt) in [("codex","\u{203a} Ask Codex to do anything"),("agy",">\r\n? for shortcuts")]{
        let dst=h.op(1,create.clone())?["id"].clone();
        let id=dst.as_str().unwrap();
        let e=h.entries.get_mut(id).unwrap();
        e.grant=None;
        e.info.kind=kind.into();
        let parser=e.session.parser.clone();
        let frame=|s:&str|parser.lock().unwrap().process(format!("\x1b[2J\x1b[H{s}").as_bytes());
        h.op(2,json!({"op":"acquire","id":id}))?;
        frame(prompt);
        h.op(1,json!({"op":"dispatch","from":src,"to":dst,"mode":"message","body":"rem example"}))?;
        assert!(h.entries[id].delivery.is_none());
        frame("> draft");
        h.op(2,json!({"op":"release","id":id}))?;
        h.pump()?;
        assert!(h.entries[id].delivery.is_none());
        frame(prompt);
        for policy in [Policy::Manual,Policy::Disabled,Policy::Automatic] {
            h.op(1,json!({"op":"receive-policy","id":id,"policy":policy}))?;
            assert_eq!(load_policy(h.db()?,id)?,policy);
            if policy==Policy::Disabled{
                assert!(h.op(1,json!({"op":"dispatch","from":src,"to":id,"mode":"message","body":"rem blocked"})).is_err());
            }
            h.pump()?;
            assert_eq!(h.entries[id].delivery.is_some(),policy==Policy::Automatic);
        }
    }
    Ok(())
 }
 #[test]
 #[cfg(windows)]
 fn messages_bypass_receipts_but_not_locks_or_shell_permission()->Result<()>{
    let dir=std::env::temp_dir().join(format!("maid-messages-{}",crate::test_run_id()));
    std::fs::create_dir(&dir)?;
    let db=rusqlite::Connection::open_in_memory()?;
    init_task_ledger(&db)?;
    let mut h=Hub{db:Some(db),state:dir.display().to_string(),..Default::default()};
    let mut spawn=||h.op(1,json!({"op":"create","kind":"shell","cwd":dir,"rows":16,"cols":120}));
    let src=spawn()?["id"].clone();
    let dst=spawn()?["id"].clone();
    h.db()?.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,status) VALUES('old',?,?,'old',0,'sent')",[src.as_str().unwrap(),dst.as_str().unwrap()])?;
    let send=|body:&str|json!({"op":"dispatch","mode":"message","from":src,"to":dst,"body":body});
    let first=h.op(1,send("echo {task_id}>plain.txt"))?;
    assert!(h.entries[dst.as_str().unwrap()].delivery.is_none());
    h.op(2,json!({"op":"acquire","id":dst}))?;
    let second=h.op(1,send("echo unwanted"))?;
    let cancel=|task:&Value|json!({"op":"cancel-queued","id":dst,"task":task});
    h.op(1,cancel(&second))?;
    assert!(h.op(1,cancel(&second)).is_err());
    assert!(h.op(1,json!({"op":"ready","id":dst})).is_err());
    h.op(2,json!({"op":"release","id":dst}))?;
    h.op(1,json!({"op":"ready","id":dst}))?;
    let deadline=Instant::now()+Duration::from_secs(6);
    loop{
        h.pump()?;
        if h.db()?.query_row("SELECT status='delivered' FROM tasks WHERE task_id=?",[first.as_str().unwrap()],|r|r.get::<_,bool>(0))? &&
            std::fs::read_to_string(dir.join("plain.txt")).is_ok_and(|v|v.trim()=="{task_id}"){break}
        ensure!(Instant::now()<deadline,"Message not delivered");
        thread::sleep(Duration::from_millis(30));
    }
    assert!(h.op(1,cancel(&first)).is_err());
    let mut ids=vec![];
    for _ in 0..2{
        let task=h.op(1,json!({"op":"dispatch","from":src,"to":dst,"body":"echo {task_id}","mode":"task","auto":true}))?;
        h.op(1,json!({"op":"ready","id":dst}))?;
        let limit=Instant::now()+Duration::from_secs(6);
        loop {
            h.pump()?;
            if h.db()?.query_row("SELECT status='sent' FROM tasks WHERE task_id=?",[task.as_str().unwrap()],|r|r.get::<_,bool>(0))?{break}
            ensure!(Instant::now()<limit,"Another receipt blocked delivery");
            thread::sleep(Duration::from_millis(30));
        }
        ids.push(task);
    }
    let token=h.entries[dst.as_str().unwrap()].token.clone();
    for task in ids.iter().rev(){
        h.op(1,json!({"op":"reply","task":task,"token":token,"summary":"ok"}))?;
    }
    assert!(h.db()?.query_row("SELECT status='sent' FROM tasks WHERE task_id='old'",[],|r|r.get::<_,bool>(0))?);
    Ok(())
 }
 #[cfg(windows)]
 #[test]
 fn receiving_limits_serialize_tasks_and_stop_without_draining() -> Result<()> {
    let dir=std::env::temp_dir().join(format!("maid-receive-grant-{}",crate::test_run_id()));
    std::fs::create_dir(&dir)?;
    let db=rusqlite::Connection::open_in_memory()?;
    init_task_ledger(&db)?;
    let mut h=Hub{db:Some(db),state:dir.display().to_string(),..Default::default()};
    let a=h.op(1,json!({"op":"create","kind":"shell","cwd":dir,"rows":16,"cols":120}))?;
    let b=h.op(1,json!({"op":"create","kind":"shell","cwd":dir,"rows":16,"cols":120}))?;
    let (src,dst)=(a["id"].as_str().unwrap(),b["id"].as_str().unwrap());
    let token=h.entries[dst].token.clone();
    let status=|h:&Hub,task:&Value|->Result<String>{Ok(h.db()?.query_row("SELECT status FROM tasks WHERE task_id=?",[task.as_str().unwrap()],|r|r.get(0))?)};
    let wait=|h:&mut Hub,task:&Value|->Result<()>{
        let end=Instant::now()+Duration::from_secs(6);
        while Instant::now()<end {
            h.pump()?;
            if status(h,task)?=="sent"{return Ok(())}
            thread::sleep(Duration::from_millis(40));
        }
        bail!("Task did not leave the queue");
    };
    h.op(1,json!({"op":"receive-stop","id":dst}))?;
    for (kind, dialog, hint, cols) in [
        ("dsh","Add a model provider (API key)\r\nSkip this step","dsh_setup",100),
        ("dsh","Turn error - no API key for provider route","dsh_provider",100),
        ("dsh","\u{25cf} Starting DSH\u{2026}","dsh_startup",100),
        ("grok","Approve in your browser to finish signing in.\r\nWaiting for approval...\r\nctrl+q quit","grok_sign_in",84),
        ("pi","Error: model_not_found","model_error",100),
        ("pi","No models available. Use /login to log into a provider","pi_no_models",100),
        ("claude","\u{276f} No, exit\r\nYes, I trust this folder\r\nEnter to confirm \u{b7} Esc to cancel","project_trust",84),
        ("codex","Update available!\r\n1. Update now\r\n2. Skip","update_available",120),
        ("agy","Do you trust the contents of this project?\r\nYes, I trust this folder","project_trust",30),
    ] {
        h.entries.get_mut(dst).unwrap().info.kind=kind.into();
        let screen = h.entries[dst].session.parser.clone();
        {
            let mut parser = screen.lock().unwrap();
            parser.set_size(16, cols);
            parser.process(b"\x1b[2J\x1b[H");
        }
        h.op(1,json!({"op":"ready","id":dst}))?;
        screen.lock().unwrap().process(dialog.as_bytes());
        let task=h.op(1,json!({"op":"queue","from":src,"to":dst,"body":"echo guard"}))?;
        assert_eq!(status(&h,&task)?,"queued");
        assert!(h.entries[dst].grant.is_none());
        for op in ["ready","receive-grant"] {
            assert!(h.op(1,json!({"op":op,"id":dst,"count":1,"minutes":5})).is_err());
        }
        let rows=h.op(1,json!({"op":"tasks"}))?;
        assert!(rows.as_array().unwrap().iter().any(|r|r["task_id"]==task && r["target_hint"]==hint));
        h.db()?.execute("DELETE FROM tasks WHERE task_id=?", [task.as_str().unwrap()])?;
        let mut parser = screen.lock().unwrap();
        parser.process(b"\x1b[2J\x1b[H");
        assert_eq!(target_hint(kind, parser.screen()), None);
        parser.set_size(16, 120);
    }
    h.entries.get_mut(dst).unwrap().info.kind="shell".into();
    let mut tasks=Vec::new();
    for body in ["echo FIRST", "echo SECOND", "echo THIRD", "echo FOURTH", "echo FIFTH"] {
        tasks.push(h.op(1,json!({"op":"queue","from":src,"to":dst,"body":body}))?);
    }
    h.op(1,json!({"op":"receive-grant","id":dst,"count":2,"minutes":5}))?;
    wait(&mut h,&tasks[0])?;
    h.pump()?;
    assert_eq!(status(&h,&tasks[1])?,"queued");
    assert!(h.op(1,json!({"op":"reply","task":tasks[0],"summary":"first","token":"bad"})).is_err());
    assert_eq!(status(&h,&tasks[0])?,"sent");
    h.op(1,json!({"op":"reply","task":tasks[0],"summary":"first","token":token}))?;
    h.pump()?;
    assert_eq!(status(&h,&tasks[1])?,"queued");
    wait(&mut h,&tasks[1])?;
    h.op(1,json!({"op":"reply","task":tasks[1],"summary":"second","token":token}))?;
    h.pump()?;
    assert_eq!(status(&h,&tasks[2])?,"queued");
    h.op(1,json!({"op":"receive-grant","id":dst,"count":0,"minutes":0}))?;
    assert_eq!(getinfo(&h.entries[dst]).receive_left,u64::MAX);
    // The previous receive can be acknowledged before the PTY writer has
    // returned from flush; wait for actual submission, not CPU timing.
    wait(&mut h,&tasks[2])?;
    h.op(1,json!({"op":"reply","task":tasks[2],"summary":"third","token":token}))?;
    wait(&mut h,&tasks[3])?;
    h.op(2,json!({"op":"receive-stop","id":dst}))?;
    h.op(1,json!({"op":"reply","task":tasks[3],"summary":"fourth","token":token}))?;
    assert_eq!(getinfo(&h.entries[dst]).receive_left,0);
    let deadline = Instant::now() + Duration::from_secs(1);
    while h.entries[dst].session.submitting() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!h.entries[dst].session.submitting());
    h.pump()?;
    h.op(2,json!({"op":"acquire","id":dst}))?;
    assert!(h.op(1,json!({"op":"receive-grant","id":dst,"count":0,"minutes":0})).is_err());
    h.op(2,json!({"op":"release","id":dst}))?;
    // Inject a past deadline without waiting a minute. The queued item remains intact.
    h.entries.get_mut(dst).unwrap().grant=Some(ReceiveGrant{left:3,expires:Some(Instant::now()),explicit:true,sent:None});
    h.pump()?;
    assert_eq!(getinfo(&h.entries[dst]).receive_left,0);
    assert_eq!(status(&h,&tasks[4])?,"queued");
    drop(h);
    // ConPTY can hold the child cwd briefly after the job exits.
    for _ in 0..40 {
        if std::fs::remove_dir(&dir).is_ok() {return Ok(())}
        thread::sleep(Duration::from_millis(25));
    }
    std::fs::remove_dir(dir).context("Clean up the isolated shell fixture")
 }

 #[test]
 fn numeric_codex_approval_keys_preserve_only_the_active_receipt_grant() -> Result<()> {
    let db = rusqlite::Connection::open_in_memory()?;
    init_task_ledger(&db)?;
    let mut h = Hub{db:Some(db), ..Default::default()};
    let info = h.op(1, json!({"op":"create","kind":"shell","cwd":std::env::temp_dir(),"rows":16,"cols":34}))?;
    let id = info["id"].as_str().unwrap();
    h.op(1,json!({"op":"acquire","id":id}))?;
    let entry = h.entries.get_mut(id).unwrap();
    entry.info.kind = "codex".into();
    let parser = entry.session.parser.clone();
    h.db()?.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,status)
        VALUES('fixture','source',?1,'demo',0,'sent')",[id])?;
    let approval = b"\x1b[2J\x1b[HAllow the maid_receipts MCP server to run tool \"reply\"?\r\n1. Allow once\r\n2. Allow for this session\r\n3. Reject";
    for (bytes, active_menu, task_status, expected) in [
        (b"1".as_slice(), true, "sent", 4),
        (b"2", true, "sent", 4),
        (b"3", true, "sent", 4),
        (b"\r", true, "sent", 4),
        (b"\x1b[A", true, "sent", 4),
        (b"12", true, "sent", 0),
        (b"\x03", true, "sent", 0),
        (b"\x1b", true, "sent", 0),
        (b"2", false, "sent", 0),
        (b"2", true, "done", 0),
    ] {
        h.db()?.execute("UPDATE tasks SET status=?1 WHERE task_id='fixture'",[task_status])?;
        let mut p = parser.lock().unwrap();
        p.process(approval);
        if !active_menu {p.process("\r\n\u{203a} Ask Codex to do anything".as_bytes());}
        drop(p);
        h.entries.get_mut(id).unwrap().grant = Some(ReceiveGrant{
            left:4, expires:None, explicit:true, sent:Some((Instant::now(),0)),
        });
        h.op(1,json!({"op":"input","id":id,"bytes":bytes}))?;
        assert_eq!(getinfo(&h.entries[id]).receive_left, expected, "{bytes:?}, {active_menu}, {task_status}");
    }
    Ok(())
 }

 #[test]
 fn agy_eligibility_hint_keeps_sent_and_queued_ledger_states() -> Result<()> {
    let db = rusqlite::Connection::open_in_memory()?;
    init_task_ledger(&db)?;
    let mut h = Hub{db:Some(db), ..Default::default()};
    let info = h.op(1, json!({"op":"create","kind":"shell","cwd":std::env::temp_dir(),"rows":16,"cols":22}))?;
    let id = info["id"].as_str().unwrap();
    let e = h.entries.get_mut(id).unwrap();
    e.info.kind = "agy".into();
    e.session.parser.lock().unwrap().process(b"\x1b[2J\x1b[HError: Eligibility check failed\r\n>");
    for status in ["sent","queued"] {
        h.db()?.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,status)
            VALUES(?1,'source',?2,'demo',0,?1)",[status,id])?;
    }
    let rows = h.op(1,json!({"op":"tasks"}))?;
    for status in ["sent","queued"] {
        let row=rows.as_array().unwrap().iter().find(|t|t["task_id"]==status).unwrap();
        assert_eq!(row["status"],status);
        assert_eq!(row["target_hint"],"agy_eligibility_failed");
    }
    Ok(())
 }

 #[test]
 fn agy_dispatch_waits_for_a_clean_composer_after_startup_or_client_errors() -> Result<()> {
    let db = rusqlite::Connection::open_in_memory()?;
    init_task_ledger(&db)?;
    let mut h = Hub{db:Some(db), ..Default::default()};
    let dir = std::env::temp_dir();
    let source = h.op(1, json!({"op":"create","kind":"shell","cwd":dir,"rows":16,"cols":34}))?;
    let target = h.op(1, json!({"op":"create","kind":"shell","cwd":dir,"rows":16,"cols":34}))?;
    let id = target["id"].as_str().unwrap();
    let entry = h.entries.get_mut(id).unwrap();
    entry.info.kind = "agy".into();
    entry.grant = None;
    let parser = entry.session.parser.clone();
    let set_screen = |text: &str| {
        let mut p = parser.lock().unwrap();
        p.process(b"\x1b[2J\x1b[H");
        p.process(text.as_bytes());
    };
    let task = h.op(1, json!({"op":"queue","from":source["id"],"to":id,"body":"rem synthetic-delivery"}))?;
    for (screen, hint) in [
        ("Error: Eligibility check failed\r\n>\r\n? for shortcuts", "agy_eligibility_failed"),
        (">\r\n> existing draft\r\n? for shortcuts", "waiting_for_prompt"),
        (">\r\nWorking (esc to interrupt)\r\n>\r\n? for shortcuts", "waiting_for_prompt"),
        (">\r\nRun this command?\r\n1. Yes, run command\r\n4. No, cancel", "approval_prompt"),
    ] {
        set_screen(screen);
        h.op(1, json!({"op":"ready","id":id}))?;
        h.pump()?;
        let rows = h.op(1, json!({"op":"tasks"}))?;
        let row = rows.as_array().unwrap().iter().find(|t|t["task_id"]==task).unwrap();
        assert_eq!(row["status"], "queued");
        assert_eq!(row["submitting"], false, "{screen}");
        assert_eq!(row["target_hint"], hint);
        assert_eq!(getinfo(&h.entries[id]).receive_left, 1);
    }
    set_screen("> Auto mode: edits & safe commands auto-approved\r\n? for shortcuts");
    h.pump()?;
    let rows = h.op(1, json!({"op":"tasks"}))?;
    let row = rows.as_array().unwrap().iter().find(|t|t["task_id"]==task).unwrap();
    assert_eq!(row["submitting"], true);
    assert_eq!(getinfo(&h.entries[id]).receive_left, 0);
    Ok(())
 }

 #[test]
 fn codex_exit_keeps_a_sanitized_late_startup_diagnostic() -> Result<()> {
    let db = rusqlite::Connection::open_in_memory()?;
    init_task_ledger(&db)?;
    let mut hub = Hub{db:Some(db), ..Default::default()};
    let cwd = std::env::temp_dir();
    let target = hub.op(1, json!({"op":"create","kind":"shell","cwd":cwd,"rows":20,"cols":38}))?;
    let id = target["id"].as_str().unwrap();
    let entry = hub.entries.get_mut(id).unwrap();
    entry.info.kind = "codex".into();
    entry.grant = None;
    entry.session.input(b"exit\r")?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while hub.entries[id].session.alive() {
        ensure!(Instant::now() < deadline, "Synthetic shell did not exit");
        thread::sleep(Duration::from_millis(20));
    }
    hub.db()?.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,status,failure_reason)
        VALUES('pending','source',?1,'demo',0,'queued',''),
              ('uncertain','source',?1,'demo',0,'failed','submission_uncertain')",[id])?;
    hub.pump()?;
    let reason = |hub: &Hub, task| -> Result<String> {
        Ok(hub.db()?.query_row("SELECT failure_reason FROM tasks WHERE task_id=?1", [task], |r| r.get(0))?)
    };
    assert_eq!(reason(&hub, "pending")?, "target_exited");
    let entry = &hub.entries[id];
    {
        let mut parser = entry.session.parser.lock().unwrap();
        parser.process(b"\x1b[2J\x1b[HError: failed to migrate state DB at C:\\Example\\state_5.sqlite\r\nwhile executing migration 23: unable to open database file");
        entry.session.generation.fetch_add(1, Ordering::Release);
    }
    hub.pump()?;
    assert_eq!(reason(&hub, "pending")?, "codex_state_db");
    assert_eq!(reason(&hub, "uncertain")?, "submission_uncertain");
    let mut socket = vt100::Parser::new(20, 38, 0);
    socket.process(b"Error: app-server-control.sock was unavailable\r\nCause: path must be shorter than SUN_LEN");
    assert_eq!(codex_startup_exit_reason(socket.screen()), Some("codex_socket_path"));
    Ok(())
 }

 #[test]
 fn an_inflight_task_is_not_sent_and_a_fast_authenticated_receipt_wins() -> Result<()> {
    let dir=std::env::temp_dir();
    let db=rusqlite::Connection::open_in_memory()?;
    init_task_ledger(&db)?;
    let mut h=Hub{db:Some(db),state:dir.display().to_string(),..Default::default()};
    let a=h.op(1,json!({"op":"create","kind":"shell","cwd":dir,"rows":16,"cols":80}))?;
    let b=h.op(1,json!({"op":"create","kind":"shell","cwd":dir,"rows":16,"cols":80}))?;
    let (src,dst)=(a["id"].as_str().unwrap(),b["id"].as_str().unwrap());
    h.op(1,json!({"op":"receive-stop","id":dst}))?;
    let token=h.entries[dst].token.clone();
    let task=h.op(1,json!({"op":"queue","from":src,"to":dst,"body":"echo withheld"}))?;
    let task=task.as_str().unwrap();
    let receipt=|token:&str|json!({"op":"reply","task":task,"summary":"verified reply","token":token});
    assert!(h.op(1,receipt(&token)).is_err(),"an unstarted task cannot be acknowledged");
    let (writer,ack)=std::sync::mpsc::channel();
    h.db()?.execute("UPDATE tasks SET delivery_started=1 WHERE task_id=?",[task])?;
    h.entries.get_mut(dst).unwrap().delivery=Some(TrackedDelivery{task:task.into(),ack,result:None});
    h.pump()?;
    let state=h.op(1,json!({"op":"tasks"}))?;
    assert_eq!(state[0]["status"],"queued");assert_eq!(state[0]["submitting"],true);
    assert!(h.op(1,json!({"op":"ready","id":dst})).is_err());
    assert!(h.op(1,json!({"op":"acquire","id":dst})).is_err());
    assert!(h.op(1,receipt("wrong")).is_err());
    h.op(1,receipt(&token))?;
    writer.send(Submission::Submitted)?;
    h.pump()?;
    let state=h.op(1,json!({"op":"tasks"}))?;
    assert_eq!(state[0]["status"],"done");assert_eq!(state[0]["submitting"],false);
    assert_eq!(state[0]["summary"],"verified reply");
    let changes=h.db()?.total_changes();
    assert!(h.op(1,receipt(&token)).unwrap_err().to_string().contains("Identical reply already recorded"));
    let mut conflict=receipt(&token);
    conflict["summary"]=json!("changed after timeout");
    let reason=h.op(1,conflict).unwrap_err().to_string();
    assert!(reason.contains("different reply") && !reason.contains("verified reply"));
    assert!(h.op(1,receipt("wrong")).unwrap_err().to_string().contains("target window"));
    assert_eq!(h.db()?.total_changes(),changes);
    assert_eq!(h.op(1,json!({"op":"tasks"}))?[0]["summary"],"verified reply");

    let blocked=h.op(1,json!({"op":"queue","from":src,"to":dst,"body":"echo withheld"}))?;
    let blocked=blocked.as_str().unwrap();
    let (writer,ack)=std::sync::mpsc::channel();
    h.db()?.execute("UPDATE tasks SET delivery_started=1 WHERE task_id=?",[blocked])?;
    h.entries.get_mut(dst).unwrap().delivery=Some(TrackedDelivery{task:blocked.into(),ack,result:None});
    writer.send(Submission::ClientPrompt)?;
    h.pump()?;
    let state=h.op(1,json!({"op":"tasks"}))?;
    assert_eq!(state[0]["status"],"failed");assert_eq!(state[0]["failure_reason"],"submission_blocked");
    assert_eq!(state[0]["submitting"],false);

    let deferred = h.op(1, json!({"op":"queue","from":src,"to":dst,"body":"echo reauthorized"}))?;
    let deferred = deferred.as_str().unwrap();
    let (writer, ack) = std::sync::mpsc::channel();
    h.db()?.execute("UPDATE tasks SET delivery_started=1 WHERE task_id=?", [deferred])?;
    let entry = h.entries.get_mut(dst).unwrap();
    entry.grant = Some(ReceiveGrant{left:2, expires:None, explicit:true, sent:None});
    entry.delivery = Some(TrackedDelivery{task:deferred.into(), ack, result:None});
    writer.send(Submission::BlockedBeforeInput)?;
    h.pump()?;
    h.pump()?;
    let state = h.op(1,json!({"op":"tasks"}))?;
    assert_eq!(state[0]["task_id"], deferred);
    assert_eq!(state[0]["status"], "queued");
    assert_eq!(state[0]["failure_reason"], "submission_deferred");
    assert_eq!(state[0]["submitting"], false);
    assert!(h.entries[dst].grant.is_none());
    let reply = json!({"op":"reply","task":deferred,"summary":"after explicit allow","token":token});
    assert!(h.op(1,reply.clone()).is_err());
    h.op(1,json!({"op":"ready","id":dst}))?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        h.pump()?;
        if h.op(1,json!({"op":"tasks"}))?[0]["status"] == "sent" { break; }
        ensure!(Instant::now() < deadline, "The same task did not send after a fresh grant");
        thread::sleep(Duration::from_millis(20));
    }
    h.op(1,reply)?;
    let state = h.op(1,json!({"op":"tasks"}))?;
    assert_eq!(state[0]["task_id"], deferred);
    assert_eq!(state[0]["status"], "done");
    Ok(())
 }

 #[test]
 fn a_host_restart_does_not_retry_a_reserved_submission() -> Result<()> {
    struct Guard(std::process::Child);
    impl Drop for Guard{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
    let state=std::env::temp_dir().join(format!("maid-inflight-restart-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state)?;
    let db=rusqlite::Connection::open(state.join("window-tasks.sqlite3"))?;
    init_task_ledger(&db)?;
    db.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,delivery_started)
                VALUES('original','a','b','do not resend',0,1)",[])?;
    let mut server=Guard(fixture(&state,false));
    let host=ready(&state);
    assert!(host.list()?.is_empty());
    let tasks=host.tasks()?;
    assert_eq!(tasks.len(),1);
    assert_eq!(tasks[0]["task_id"],"original");
    assert_eq!(tasks[0]["status"],"failed");
    assert_eq!(tasks[0]["failure_reason"],"host_restarted");
    assert_eq!(tasks[0]["submitting"],false);
    host.stop_if_idle()?;
    assert!(server.0.wait()?.success());
    Ok(())
 }

 #[test]
 fn stopping_one_receipt_wait_keeps_the_client_and_revokes_future_delivery() -> Result<()> {
    let dir=std::env::temp_dir();
    let db=rusqlite::Connection::open_in_memory()?;
    init_task_ledger(&db)?;
    let mut h=Hub{db:Some(db),state:dir.display().to_string(),..Default::default()};
    let source=h.op(1,json!({"op":"create","kind":"shell","cwd":dir,"rows":16,"cols":90}))?;
    let target=h.op(1,json!({"op":"create","kind":"shell","cwd":dir,"rows":16,"cols":90}))?;
    let (src,dst)=(source["id"].as_str().unwrap(),target["id"].as_str().unwrap());
    h.op(1,json!({"op":"receive-stop","id":dst}))?;
    let first=h.op(1,json!({"op":"queue","from":src,"to":dst,"body":"echo first"}))?;
    let second=h.op(1,json!({"op":"queue","from":src,"to":dst,"body":"echo second"}))?;
    h.op(1,json!({"op":"receive-grant","id":dst,"count":0,"minutes":0}))?;
    let status=|h:&Hub,id:&Value|->Result<String>{Ok(h.db()?.query_row("SELECT status FROM tasks WHERE task_id=?",[id.as_str().unwrap()],|r|r.get(0))?)};
    let wait=|h:&mut Hub,id:&Value|->Result<()> {
        let deadline=Instant::now()+Duration::from_secs(4);
        loop{
            h.pump()?;
            if status(h,id)?=="sent"{return Ok(())}
            ensure!(Instant::now()<deadline,"task never reached the terminal");
            thread::sleep(Duration::from_millis(20));
        }
    };
    wait(&mut h,&first)?;
    for item in 0..256{
        // Keep the blocked task discoverable even if it falls outside recent activity.
        h.db()?.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,status) VALUES(?1,?2,?3,'history',0,'done')",
            rusqlite::params![format!("recent-{item}"),src,dst])?;
    }
    let tasks=h.op(1,json!({"op":"tasks"}))?;
    assert!(tasks.as_array().unwrap().iter().any(|task|task["task_id"]==first && task["sent_age_secs"].is_u64()));
    let stop=|target,task:&Value|json!({"op":"close-receipt-wait","id":target,"task":task});
    assert!(h.op(1,stop(src,&first)).is_err());
    assert!(h.op(1,stop(dst,&second)).is_err());
    h.op(2,json!({"op":"acquire","id":dst}))?;
    assert!(h.op(1,stop(dst,&first)).is_err());
    h.op(2,json!({"op":"release","id":dst}))?;
    // Restore an existing grant to exercise explicit revocation on resolving.
    h.entries.get_mut(dst).unwrap().grant=Some(ReceiveGrant{left:u64::MAX,expires:None,explicit:true,sent:None});
    h.op(1,stop(dst,&first))?;
    h.pump()?;
    assert!(h.entries[dst].session.alive());
    assert!(h.entries[dst].grant.is_none());
    assert_eq!(status(&h,&first)?,"failed");
    assert_eq!(status(&h,&second)?,"queued");
    let reason:String=h.db()?.query_row("SELECT failure_reason FROM tasks WHERE task_id=?",[first.as_str().unwrap()],|row|row.get(0))?;
    assert_eq!(reason,"receipt_wait_closed");

    h.op(1,json!({"op":"ready","id":dst}))?;
    wait(&mut h,&second)?;
    assert!(h.op(1,stop(dst,&first)).is_err(),"old confirmation cannot resolve a different task");
    let token=h.entries[dst].token.clone();
    assert!(h.op(1,json!({"op":"reply","task":first,"summary":"late","token":token})).is_err());
    h.op(1,json!({"op":"reply","task":second,"summary":"valid","token":token}))?;
    assert_eq!(status(&h,&second)?,"done");
    Ok(())
 }

 #[test] fn abandoned_client_before_accept_keeps_next_connection_usable(){
    let name=format!(r"\\.\pipe\MAID-abandoned-test-{}",std::process::id());
    let first=pipe::listener(&name,true).unwrap();
    drop(pipe::open(&name).unwrap());
    assert!(!pipe::accept(&first).unwrap());
    let second=pipe::listener(&name,false).unwrap();
    drop(first);
    let mut client=pipe::open(&name).unwrap();
    assert!(pipe::accept(&second).unwrap());
    send(&mut client,&json!("next")).unwrap();
    assert_eq!(read_frame(&mut {second}).unwrap(),json!("next"));
 }
 #[test]
    fn slow_handshake_then_stalled_input_expires_without_replay() -> Result<()> {
    let name=format!(r"\\.\pipe\MAID-partial-reply-{}",std::process::id());
    let mut server=pipe::listener(&name,true)?;
    let (done,wait)=std::sync::mpsc::channel();
    let run=thread::spawn(move || -> Result<()> {
        ensure!(pipe::accept(&server)?,"no client connected");
        ensure!(read_frame(&mut server)?["op"]=="hello","expected handshake");
        // The pipe exists before ledger initialization and session restoration finish.
        thread::sleep(Duration::from_millis(2250));
        send(&mut server,&json!({"ok":{"protocol":1,"service":"maid.sessions","ready":true,
            "host_build":HOST_BUILD,"version":env!("CARGO_PKG_VERSION")}}))?;
        ensure!(read_frame(&mut server)?["op"]=="input","expected one input request");
        server.write_all(&2u32.to_le_bytes())?;
        server.write_all(b"{")?;
        // Host has read the request but not acknowledged it. A second frame
        // must never be sent down the partial stream after the deadline.
        ensure!(read_frame(&mut server).is_err(),"the client sent a second request");
        done.send(())?;
        Ok(())
    });
    let host=Host::negotiated(pipe::Client::open(&name)?)?;
    let start=Instant::now();
    let error=host.input("test",b"once").unwrap_err();
    assert_eq!(error.downcast_ref::<std::io::Error>().map(std::io::Error::kind),Some(std::io::ErrorKind::TimedOut));
    assert!(start.elapsed()<Duration::from_secs(3));
    assert!(!host.connected());
    assert!(host.input("test",b"twice").is_err());
    wait.recv_timeout(Duration::from_secs(2))?;
    run.join().unwrap()?;
    Ok(())
 }
 #[test]
 fn two_hosts_cannot_start_the_same_saved_conversation() -> Result<()> {
    struct Guard(std::process::Child);
    impl Drop for Guard{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
    let identity=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
    let base=std::env::temp_dir().join(format!("maid-resume-race-{}-{identity}",crate::test_run_id()));
    let project=base.join("project");let home=base.join("profile");
    let first=base.join("state-a");let second=base.join("state-b");
    let logs=home.join("sessions/2026/12/11");
    for dir in [&project,&logs,&first,&second]{std::fs::create_dir_all(dir)?;}
    let id=format!("10000000-0000-4000-8000-{:012x}",identity & 0xffffffffffff);
    let log=format!("rollout-2026-12-11T00-00-00-{id}.jsonl");
    std::fs::write(logs.join(&log),format!("{}\n",json!({"type":"session_meta","payload":{"id":id,"cwd":project}})))?;
    let key=crate::history::Key{client:crate::history::Client::Codex,id,log:Some(Path::new("2026/12/11").join(log))};
    let launch=|state:&Path|->Result<Guard>{Ok(Guard(std::process::Command::new(std::env::current_exe()?)
        .args(["--exact","host::tests::serve_fixture","--nocapture"])
        .env("MAID_TEST_PIPE_STATE",state).env("CODEX_HOME",&home).env("MAID_TEST_RESUME_SHELL","1").spawn()?))};
    let mut server_a=launch(&first)?;let mut server_b=launch(&second)?;
    let a=ready(&first);let b=ready(&second);
    let gate=std::sync::Barrier::new(2);
    let (a_result,b_result)=std::thread::scope(|scope|{
        let start=scope.spawn(||{gate.wait();a.resume(&project,&key,16,68)});
        gate.wait();
        let b=b.resume(&project,&key,16,68);
        (start.join().unwrap(),b)
    });
    let (winner,loser,session,denial)=match (a_result,b_result){
        (Ok(session),Err(denial))=>(&a,&b,session,denial),
        (Err(denial),Ok(session))=>(&b,&a,session,denial),
        other=>panic!("Expected exactly one launch, got {other:?}"),
    };
    assert!(denial.to_string().contains("another MAID host"));
    let root=home.join("sessions").canonicalize()?;
    assert!(resume_is_managed(&key,&root)?);
    assert!(loser.list()?.is_empty());
    assert_eq!(winner.resume(&project,&key,16,68)?.id,session.id);
    assert!(!resume_is_managed(&crate::history::Key{client:crate::history::Client::Agy,..key.clone()},&root)?);
    assert!(!resume_is_managed(&key,&project.canonicalize()?)?);

    winner.acquire(&session.id)?;
    winner.input(&session.id,b"start \"\" /b \"%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\" -NoProfile -NonInteractive -Command \"Write-Output CHILD-READY; Start-Sleep -Seconds 4\"\r")?;
    let end=Instant::now()+Duration::from_secs(8);
    loop{
        let shot=winner.snapshot(&session.id,0)?;
        let mut parser=vt100::Parser::new(shot.rows,shot.cols,0);
        parser.process(&shot.data);
        let output=parser.screen().contents();
        if output.lines().any(|line|line.trim_end().ends_with("CHILD-READY")){break}
        ensure!(Instant::now()<end,"fixture descendant did not start: {output:?}");
        thread::sleep(Duration::from_millis(25));
    }
    winner.input(&session.id,b"exit\r")?;
    winner.release(&session.id)?;
    let end=Instant::now()+Duration::from_secs(2);
    while winner.list()?[0].alive{
        ensure!(Instant::now()<end,"fixture root should exit before its descendant");
        thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(winner.upgrade_blockers()?.get(&session.id),Some(&UpgradeBlocker::ChildStillRunning));
    assert!(resume_is_managed(&key,&root)?);
    let winner_state=if std::ptr::eq(winner,&a){&first}else{&second};
    assert!(!winner.retire_if_safe(winner_state,&winner.list()?)?);
    let end=Instant::now()+Duration::from_secs(5);
    while resume_is_managed(&key,&root)?{
        ensure!(Instant::now()<end,"normal exit did not release the reservation");
        thread::sleep(Duration::from_millis(25));
    }
    // A native client outside MAID still holds the writer lock. Only a
    // deliberate native resume can defer that decision to the client.
    let locks=home.join("thread-writer-locks");
    std::fs::create_dir_all(&locks)?;
    let lock=std::fs::File::create(locks.join(format!("{}.lock",key.id)))?;
    lock.try_lock()?;
    assert!(loser.resume(&project,&key,16,68).unwrap_err().to_string().contains("in use"));
    assert!(loser.resume_selected(&base,&key,16,68,true).is_err());
    let next=loser.resume_selected(&project,&key,16,68,true)?;
    assert_eq!(loser.resume_selected(&project,&key,16,68,true)?.id,next.id);
    assert!(winner.resume_selected(&project,&key,16,68,true).is_err());
    drop(lock);
    assert_ne!(next.id,session.id);
    loser.close(&next.id)?;
    assert!(!resume_is_managed(&key,&root)?);
    a.stop_if_idle()?;b.stop_if_idle()?;
    assert!(server_a.0.wait()?.success() && server_b.0.wait()?.success());
    Ok(())
 }
 #[test]
 fn manual_resume_requires_bound_identity(){
    let key=crate::history::Key{client:crate::history::Client::Codex,id:"22000000-0000-0000-0000-000000000042".into(),log:None};
    assert!(bound_resume(&mut Some(String::new()),&key,format!("codex resume {}\r",key.id).as_bytes()));
    let pi=crate::history::Key{client:crate::history::Client::Pi,..key.clone()};
    assert!(!bound_resume(&mut Some(String::new()),&pi,format!("pi --session {}\r",pi.id).as_bytes()));
    for line in ["codex resume 22000000-0000-0000-0000-000000000043\r","claude --resume\r","codex resume --last\r","cd ..\rcodex resume\r","codex resume & echo hello\r"]{
        let mut first=Some(String::new());
        assert!(!bound_resume(&mut first,&key,line.as_bytes()));
        assert!(!bound_resume(&mut first,&key,b"codex resume\r"));
    }
 }
 #[cfg(windows)]
 #[test]
 fn interrupted_client_returns_to_shell_then_resumes_same_role()->Result<()>{
    struct Guard(std::process::Child);
    impl Drop for Guard{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
    let dir=std::env::temp_dir().join(format!("maid-interrupt-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
    let state=dir.join("state");
    let home=dir.join("home");
    let logs=home.join("sessions/2026/12/10");
    std::fs::create_dir_all(&logs)?;
    let id="22000000-0000-0000-0000-000000000042";
    let file=format!("rollout-2026-12-10T00-00-00-{id}.jsonl");
    let meta=json!({"type":"session_meta","payload":{"id":id,"cwd":dir,"source":"cli"}});
    std::fs::write(logs.join(&file),format!("{meta}\n"))?;
    let key=crate::history::Key{client:crate::history::Client::Codex,id:id.into(),log:Some(Path::new("2026/12/10").join(file))};
    let _guard=Guard(std::process::Command::new(std::env::current_exe()?)
        .args(["--exact","host::tests::serve_fixture","--nocapture"]).env("MAID_TEST_PIPE_STATE",&state)
        .env("CODEX_HOME",&home).env("MAID_TEST_INTERRUPT","1").env("MAID_TEST_AUTO_QUIT","1").spawn()?);
    let h=ready(&state);
    let w=h.resume(&dir,&key,24,80)?;
    let fields=["Reviewer".to_string(),"test".into(),"next".into()];
    let db=dir.join("roles.sqlite3");
    crate::ledger::edit_fields(&db,&w.id,&Default::default(),&fields)?;
    let wait=|needle:&str|->Result<()>{
        for _ in 0..150{
            if String::from_utf8_lossy(&h.snapshot(&w.id,0)?.data).contains(needle){return Ok(())}
            thread::sleep(Duration::from_millis(30));
        }
        bail!("missing {needle}")
    };
    wait("Ask Codex")?;
    h.acquire(&w.id)?;
    h.input(&w.id,&[3])?;
    wait("MAID local shell ready")?;
    assert!(h.input(&w.id,b"unexpected").is_err());
    let src=h.create(&dir,"shell",false,24,80)?;
    assert!(h.queue(&src.id,&w.id,"echo NEVER",false).is_err());
    h.restart_client(&w.id)?;
    wait("Ask Codex")?;
    h.acquire(&w.id)?;
    h.input(&w.id,&[3])?;
    wait("MAID local shell ready")?;
    h.acquire(&w.id)?;
    h.input(&w.id,b"codex res")?;
    h.input(&w.id,b"ume\r")?;
    wait("Ask Codex")?;
    assert!(h.list()?.iter().any(|item|item.id==w.id && item.kind=="codex"));
    h.release(&w.id)?;
    h.policy(&w.id,Policy::Automatic)?;
    h.rpc(json!({"op":"dispatch","from":src.id,"to":w.id,"mode":"message","body":"verified"}))?;
    wait("MESSAGE_RECEIVED")?;
    h.acquire(&w.id)?;
    h.input(&w.id,&[3])?;
    wait("MAID local shell ready")?;
    h.acquire(&w.id)?;
    h.input(&w.id,b"echo SHELL_ACTIVE\r")?;
    wait("SHELL_ACTIVE")?;
    assert!(h.restart_client(&w.id).is_err());
    h.input(&w.id,b"exit\r")?;
    for _ in 0..100{
        if h.list()?.iter().any(|e|e.id==w.id && !e.alive){break}
        thread::sleep(Duration::from_millis(25));
    }
    h.restart_client(&w.id)?;
    wait("Ask Codex")?;
    assert_eq!(h.resume(&dir,&key,24,80)?.id,w.id);
    assert_eq!(crate::ledger::snapshot(&db,&w.id)?,fields);
    h.close(&src.id)?;
    h.close(&w.id)?;
    Ok(())
 }
 #[test]
 #[cfg(windows)]
 #[ignore = "requires isolated DSH v4 profile with a single offline test chat"]
 fn live_dsh_shell_restart()->Result<()>{
    use std::path::PathBuf;
    struct Guard(std::process::Child);
    impl Drop for Guard{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
    let root=PathBuf::from(std::env::var("MAID_DSH_TEST_ROOT")?).canonicalize()?;
    ensure!(root.starts_with(std::env::temp_dir().canonicalize()?) && root.file_name().unwrap().to_string_lossy().starts_with("maid-dsh-"),"Need isolated DSH root");
    let dir=root.join("app");
    let state=root.join(format!("state-{}",std::process::id()));
    let mut cmd=std::process::Command::new(std::env::current_exe()?);
    cmd.env_clear();
    for name in ["PATH","SystemRoot","TEMP","TMP","ComSpec","PATHEXT","WINDIR"]{
        if let Some(value)=std::env::var_os(name){cmd.env(name,value);}
    }
    let home=crate::projects::friendly_path(&root);
    let mut old=Guard(cmd.args(["--exact","host::tests::serve_fixture","--nocapture"])
        .env("MAID_TEST_PIPE_STATE",&state).env("USERPROFILE",&home).env("HOME",&home)
        .env("LOCALAPPDATA",home.join("local")).env("APPDATA",home.join("appdata"))
        .env("MAID_FIXTURE_RECEIPT_EXE",std::env::var("MAID_FIXTURE_RECEIPT_EXE")?)
        .env("DSH_HOME",home.join(".dsh")).env("DSH_TUI_LANG","en")
        .env("NODE_OPTIONS","--preserve-symlinks --preserve-symlinks-main")
        .env("HTTPS_PROXY","http://127.0.0.1:1").env("HTTP_PROXY","http://127.0.0.1:1").spawn()?);
    let h=ready(&state);
    let log=PathBuf::from(std::env::var("MAID_DSH_TEST_LOG")?);
    let id=log.parent().unwrap().file_name().unwrap().to_string_lossy().to_string();
    let key=crate::history::Key{client:crate::history::Client::Dsh,id:id.clone(),log:Some(log)};
    let w=h.resume(&dir,&key,35,120)?;
    let db=root.join("test-roles.sqlite3");
    let fields=["Reviewer".to_string(),"test".into(),"next".into()];
    crate::ledger::edit_fields(&db,&w.id,&Default::default(),&fields)?;
    let wait=|needle:&str|->Result<()>{
        let mut text=String::new();
        for _ in 0..110{
            let shot=h.snapshot(&w.id,0)?;
            let mut p=vt100::Parser::new(shot.rows,shot.cols,0);
            p.process(&shot.data);
            text=p.screen().contents();
            if text.contains(needle){return Ok(())}
            thread::sleep(Duration::from_millis(100));
        }
        bail!("missing {needle}: {}",text.lines().rev().take(13).collect::<Vec<_>>().join(" | "))
    };
    wait("deepseek-flash")?;
    thread::sleep(Duration::from_secs(4));
    assert_eq!(h.resume(&dir,&key,35,120)?.id,w.id);
    h.acquire(&w.id)?;
    h.input(&w.id,&[4])?;
    wait("again to exit")?;
    h.input(&w.id,&[4])?;
    wait("MAID local shell ready")?;
    assert_eq!(h.list()?[0].kind,"recovery-resume-dsh");
    h.rpc(json!({"op":"watch-upgrade","build":"host-1-1111111111111111","version":"0.12.0-rc.99"}))?;
    h.restart_client(&w.id)?;
    wait("deepseek-flash")?;
    thread::sleep(Duration::from_secs(4));
    assert_eq!(h.resume(&dir,&key,35,120)?.id,w.id);
    assert_eq!(crate::ledger::snapshot(&db,&w.id)?,fields);
    // A pending switch must not create a new shell that blocks retirement.
    h.acquire(&w.id)?;
    h.input(&w.id,&[4])?;
    wait("again to exit")?;
    h.input(&w.id,&[4])?;
    h.release(&w.id)?;
    let deadline=Instant::now()+Duration::from_secs(10);
    while h.list()?[0].alive || !h.upgrade_blockers()?.is_empty(){
        ensure!(Instant::now()<deadline,"Manual DSH exit still blocks upgrade");
        thread::sleep(Duration::from_millis(100));
    }
    for _ in 0..2 {assert_eq!(h.staged_windows()?,vec![w.id.clone()]);}
    assert!(h.restart_client(&w.id).is_err());
    h.stop_if_idle()?;
    drop(h);
    assert!(old.0.wait()?.success());
    let mount_file=home.join(".dsh-tui/session-mounts.json");
    let before:Value=serde_json::from_slice(&std::fs::read(&mount_file)?)?;
    assert!(!before["owners"].as_array().unwrap().iter().any(|o|o["sessionIds"]==json!([id])));
    let _new=Guard(cmd.env("MAID_DSH_REPLACEMENT_FIXTURE","1").spawn()?);
    let h=ready(&state);
    assert_eq!(h.list()?.len(),1);
    assert_eq!(h.list()?[0].id,w.id);
    let deadline=Instant::now()+Duration::from_secs(15);
    loop {
        let mounts=std::fs::read(&mount_file).ok()
            .and_then(|data|serde_json::from_slice::<Value>(&data).ok());
        if mounts.as_ref().and_then(|m|m["owners"].as_array()).is_some_and(|owners|
            owners.iter().any(|o|o["sessionIds"]==json!([id]))) && h.list()?[0].alive {break}
        ensure!(Instant::now()<deadline,"Missing restored DSH mount");
        thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(crate::ledger::snapshot(&db,&w.id)?,fields);
    h.close(&w.id)?;
    Ok(())
 }
 #[test]
 #[ignore = "real Pi, isolated Windows host and project; no model calls"]
 fn live_pi_shell_restart()->Result<()>{
    struct Guard(std::process::Child);
    impl Drop for Guard{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
    let dir=std::env::temp_dir().join(format!("maid pi restart {}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
    let state=dir.join("state");
    let logs=dir.join("sessions");
    std::fs::create_dir_all(&logs)?;
    let id="22000000-0000-4000-8000-000000000042";
    let file=format!("test_{id}.jsonl");
    let header=json!({"type":"session","version":3,"id":id,"cwd":dir,"timestamp":"2026-12-18T00:00:00Z"});
    let name=json!({"type":"session_info","id":"abcdef01","name":"PiRestartProbe","parentId":null,"timestamp":"2026-12-18T00:00:01Z"});
    std::fs::write(logs.join(&file),format!("{header}\n{name}\n"))?;
    let key=crate::history::Key{client:crate::history::Client::Pi,id:id.into(),log:Some(file.into())};
    let _guard=Guard(std::process::Command::new(std::env::current_exe()?)
        .args(["--exact","host::tests::serve_fixture","--nocapture"]).env("MAID_TEST_PIPE_STATE",&state)
        .env("PI_CODING_AGENT_DIR",dir.join("agent")).env("PI_CODING_AGENT_SESSION_DIR",&logs)
        .env("PI_OFFLINE","1").spawn()?);
    let h=ready(&state);
    let w=h.resume_selected(&dir,&key,32,120,true)?;
    let wait=|needle:&str|->Result<()>{
        for _ in 0..150{
            let shot=h.snapshot(&w.id,0)?;
            let mut p=vt100::Parser::new(shot.rows,shot.cols,0);
            p.process(&shot.data);
            if p.screen().contents().contains(needle){return Ok(())}
            thread::sleep(Duration::from_millis(60));
        }
        bail!("missing {needle}")
    };
    wait("PiRestartProbe")?;
    h.acquire(&w.id)?;
    h.input(&w.id,&[4])?;
    wait("MAID local shell ready")?;
    assert_eq!(h.list()?[0].kind,"recovery-resume-pi");
    let other=Host::negotiated_existing(&state)?;
    let pending=other.upgrade_identities()?.unwrap()[&w.id].clone();
    assert_eq!(pending,id);
    assert!(h.restart_pi(&w.id,"wrong").is_err());
    assert!(h.restart_client(&w.id).is_err());
    h.restart_pi(&w.id,id)?;
    wait("PiRestartProbe")?;
    assert!(other.restart_pi(&w.id,&pending).is_err());
    assert_eq!(other.list()?.len(),1);
    wait("PiRestartProbe")?;
    assert_eq!(h.upgrade_identities()?.unwrap()[&w.id],id);
    h.close(&w.id)?;
    Ok(())
 }
 #[test] fn serve_fixture(){if let Some(p)=std::env::var_os("MAID_TEST_PIPE_STATE"){serve(Path::new(&p)).unwrap();}}
 pub(super) fn fixture(state:&Path,old:bool)->std::process::Child{
    let mut cmd=std::process::Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact","host::tests::serve_fixture","--nocapture"]).env("MAID_TEST_PIPE_STATE",state).env("MAID_SHORT_IDLE_FIXTURE","1");
    if old{cmd.env("MAID_LEGACY_FIXTURE","1");}
    cmd.spawn().unwrap()
 }
 fn legacy_protocol_fixture(state:&Path)->std::process::Child{
    std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact","host::tests::serve_fixture","--nocapture"])
        .env("MAID_TEST_PIPE_STATE",state).env("MAID_SHORT_IDLE_FIXTURE","1")
        .env("MAID_LEGACY_FIXTURE","1").env("MAID_OLD_PROTOCOL_FIXTURE","1")
        .spawn().unwrap()
 }
 fn compatible_legacy_protocol_fixture(state:&Path)->std::process::Child{
    if let Some(binary)=std::env::var_os("MAID_TEST_RELEASE_054") {
        return std::process::Command::new(binary).arg("--native-host").arg(state).spawn().unwrap();
    }
    std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact","host::tests::serve_fixture","--nocapture"])
        .env("MAID_TEST_PIPE_STATE",state).env("MAID_SHORT_IDLE_FIXTURE","1")
        .env("MAID_LEGACY_FIXTURE","1").env("MAID_OLD_PROTOCOL_FIXTURE","1")
        .env("MAID_COMPATIBLE_LEGACY_FIXTURE","1").spawn().unwrap()
 }
 pub(super) fn ready(state:&Path)->Host {
    // The pipe is created before SQLite initialization. Under parallel CI
    // startup a connected pipe does not yet mean the host can answer hello.
    let deadline=Instant::now()+Duration::from_secs(10);
    loop {
        // Canonicalization changes once the child creates its state directory.
        match pipe::Client::open(&pipe::name(state).unwrap()).map_err(anyhow::Error::from).and_then(Host::negotiated) {
            Ok(host)=>return host,
            Err(e) if Instant::now()<deadline && e.downcast_ref::<std::io::Error>()
                .is_some_and(|io|io.kind()==std::io::ErrorKind::TimedOut || matches!(io.raw_os_error(),Some(2|231)))=> {
                    thread::sleep(Duration::from_millis(15));
                }
            Err(e)=>panic!("Fixture host did not become ready: {e:#}"),
        }
    }
 }
 #[test]
 fn installer_does_not_retire_a_sibling_index_host() -> Result<()> {
    struct Guard(std::process::Child);
    impl Drop for Guard{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
    let base=std::env::temp_dir().join(format!("maid-install-scope-{}",crate::test_run_id()));
    std::fs::create_dir_all(&base)?;
    let primary=crate::startup::installed_host_state(&base.join("projects.json"))?;
    let sibling=crate::startup::installed_host_state(&base.join("second-index.json"))?;
    assert_ne!(primary,sibling);
    Host::prepare_upgrade(&primary)?;
    assert!(!primary.exists(),"first install must not start a host or write state");
    let mut first=Guard(fixture(&primary,true));
    let mut second=Guard(fixture(&sibling,true));
    let observer=ready(&primary);
    let other=ready(&sibling);
    let active:Info=serde_json::from_value(observer.rpc(json!({"op":"create","cwd":base,"kind":"shell","rows":16,"cols":80}))?)?;
    Host::prepare_upgrade(&primary)?;
    assert!(observer.list()?[0].alive);
    assert!(other.list()?.is_empty());
    observer.close(&active.id)?;
    Host::prepare_upgrade(&primary)?;
    let deadline=Instant::now()+Duration::from_secs(3);
    loop{
        if let Some(status)=first.0.try_wait()?{assert!(status.success());break}
        ensure!(Instant::now()<deadline,"the idle primary host should retire");
        thread::sleep(Duration::from_millis(20));
    }
    assert!(other.list()?.is_empty());
    assert!(second.0.try_wait()?.is_none(),"sibling host must remain untouched");
    other.stop_if_idle()?;
    assert!(second.0.wait()?.success());
    Ok(())
 }
 #[test]
 fn upgrade_preflight_preserves_lease_and_queued_task() -> Result<()> {
    use UpgradeBlocker::*;
    let state = std::env::temp_dir().join(format!("maid-preflight-{}", crate::test_run_id()));
    std::fs::create_dir_all(&state)?;
    let mut process = fixture(&state, true);
    let host = ready(&state);
    let result = (|| -> Result<()> {
        let start = || -> Result<Info> {
            Ok(serde_json::from_value(host.rpc(json!({
                "op":"create", "kind":"shell", "cwd":state, "rows":16, "cols":60
            }))?)?)
        };
        let source = start()?;
        let target = start()?;
        host.acquire(&target.id)?;
        let task = host.queue(&source.id, &target.id, "echo preflight-demo", false)?;
        let blockers = host.upgrade_blockers()?;
        assert_eq!(blockers.get(&source.id), Some(&UnfinishedTask));
        assert_eq!(blockers.get(&target.id), Some(&InputHeld));
        assert!(host.rpc(json!({"op":"stop-if-idle"})).is_err());
        assert_eq!(host.list()?.iter().filter(|row| row.alive).count(), 2);
        let tasks = host.tasks()?;
        assert_eq!(tasks.iter().find(|item| item["task_id"] == task).unwrap()["status"], "queued");
        host.close(&target.id)?;
        assert_eq!(host.upgrade_blockers()?.get(&source.id), Some(&UnsupportedClient));
        host.close(&source.id)?;
        assert!(host.upgrade_blockers()?.is_empty());
        host.stop_if_idle()?;
        Ok(())
    })();
    if result.is_err() { let _ = process.kill(); }
    let _ = process.wait();
    result
 }

 #[test]
 fn saved_conversation_switches_hosts_without_changing_window_and_ledger() -> Result<()> {
    resume_after_upgrade(false, false, false)
 }
 #[test]
 fn idle_native_client_quits_and_restores_automatically() -> Result<()> {
    resume_after_upgrade(true, false, false)
 }
 #[test]
 #[ignore = "requires installed Codex CLI; uses synthetic local history and a loopback-only provider"]
 fn installed_codex_migrates_offline() -> Result<()> {
    resume_after_upgrade(true, true, false)
 }
 #[test]
 #[ignore = "requires installed Codex CLI; synthetic history with NO_COLOR"]
 fn installed_codex_migrates_plain() -> Result<()> {
    run_upgrade_fixture(true,true,false,false,false)
 }
 #[test]
 #[ignore = "requires installed Codex CLI and loopback-only provider"]
 fn installed_new_codex_migrates_offline() -> Result<()> {
    resume_after_upgrade(true, true, true)
 }
 #[test]
 #[ignore = "requires installed Codex CLI and loopback-only provider"]
 fn installed_codex_interrupt_restarts_same_chat() -> Result<()> {
    run_upgrade_fixture(true,true,true,true,true)
 }
 fn offline_codex_provider(lifetime:Duration)->Result<u16>{
    offline_codex_server(lifetime,None,None)
 }
 pub(super) fn offline_codex_server(lifetime:Duration,probe:Option<std::sync::mpsc::Sender<serde_json::Value>>,
    reports:Option<std::sync::mpsc::Receiver<serde_json::Value>>)->Result<u16>{

        use std::io::{Read,Write};
        let listener=std::net::TcpListener::bind("127.0.0.1:0")?;
        let port=listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        thread::spawn(move||{
            let until=Instant::now()+lifetime;
            let mut called=false;
            let mut reported=std::collections::HashSet::new();
            while Instant::now()<until {
                let Ok((mut stream,_))=listener.accept() else {thread::sleep(Duration::from_millis(10));continue};
                let _=stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut buf=vec![0u8;1024*1024];
                let mut n=0;
                while let Ok(len)=stream.read(&mut buf[n..]){
                    if len==0 {break}
                    n+=len;
                    if let Some(end)=buf[..n].windows(4).position(|w|w==b"\r\n\r\n"){
                        let headers=String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase();
                        let body=headers.lines().find_map(|l|l.strip_prefix("content-length:")?.trim().parse::<usize>().ok()).unwrap_or_default();
                        if n>=end+4+body {break}
                    }
                }
                if !buf[..n].starts_with(b"POST /v1/responses "){
                    let _=stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    continue;
                }
                let mut item=json!({"type":"message","id":"msg_fixture","role":"assistant","phase":"final_answer","content":[{"type":"output_text","text":"Offline fixture reply"}]});
                // Keep the real CLI in Working across multiple host polls.
                if String::from_utf8_lossy(&buf[..n]).contains("MAID-notification-slow-turn") {
                    thread::sleep(Duration::from_millis(1800));
                }
                // Auxiliary requests can quote the probe. Only the tool-enabled
                // user turn may consume this fixture's one approval response.
                if !called && approval_turn(&buf[..n]) {
                    called=true;
                    item=json!({"type":"function_call","id":"fc_approval","call_id":"approval_probe",
                        "namespace":"mcp__maid_receipts","name":"reply",
                        "arguments":json!({"task_id":"00000000000000000000000000000000","summary":"Offline probe"}).to_string()});
                }
                if probe.is_some() || reports.is_some() {
                    let Some(end)=buf[..n].windows(4).position(|w|w==b"\r\n\r\n") else {continue};
                    let req=serde_json::from_slice::<serde_json::Value>(&buf[end+4..n]).unwrap_or_default();
                    let inputs=req["input"].as_array().map(Vec::as_slice).unwrap_or_default();
                    if let Some(rx)=&reports {
                        if let Some(last)=inputs.last().filter(|v|v["role"]=="user") {
                            let body=last["content"].to_string();
                            if let Some((_,tail))=body.rsplit_once("delivery=") {
                                let id=tail.split('.').next().unwrap_or_default();
                                if body.contains("AWO task ") && reported.insert(id.to_owned()) {
                                    let mut names=Vec::new();
                                    for tool in req["tools"].as_array().into_iter().flatten() {
                                        if tool["name"]=="mcp__maid_receipts" {
                                            for function in tool["tools"].as_array().into_iter().flatten() {
                                                names.push(function["name"].as_str().unwrap_or_default());
                                            }
                                        }
                                    }
                                    if names!=["awo_report"] {
                                        eprintln!("Unexpected MAID tool list in offline Codex: {names:?}");
                                        continue;
                                    }
                                    let Ok(args)=rx.recv_timeout(Duration::from_secs(15)) else {continue};
                                    if args["delivery"]!=id {continue}
                                    item=json!({"type":"function_call","id":format!("fc_{id}"),"call_id":format!("report_{id}"),
                                        "namespace":"mcp__maid_receipts","name":"awo_report","arguments":args.to_string()});
                                }
                            }
                        }
                    } else if let Some(tx)=&probe {
                    if let Some(out)=inputs.iter().find(|v|v["type"]=="function_call_output" && v["call_id"]=="ctx_probe"){
                        let _=tx.send(out["output"].clone());
                    } else if !called && inputs.iter().any(|v|v["role"]=="user" && v["content"].to_string().contains("offline-context-probe")){
                        called=true;
                        item=json!({"type":"function_call","id":"fc_probe","call_id":"ctx_probe",
                            "namespace":"mcp__maid_receipts","name":"window_context","arguments":"{}"});
                    }
                    }
                }
                let body=[
                    json!({"type":"response.created","response":{"id":"resp_fixture"}}),
                    json!({"type":"response.output_item.added","output_index":0,"item":item}),
                    json!({"type":"response.output_item.done","output_index":0,"item":item}),
                    json!({"type":"response.completed","response":{"id":"resp_fixture","status":"completed","output":[item]}})
                ].iter().map(|v|format!("event: {}\ndata: {v}\n\n",v["type"].as_str().unwrap())).collect::<String>();
                let _=write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body);
                // A resumed client can issue auxiliary requests. Keep the local
                // provider available for the whole bounded fixture interval.
            }
        });
        Ok(port)
 }
 fn approval_turn(request:&[u8])->bool {
    let Some(end)=request.windows(4).position(|w|w==b"\r\n\r\n") else{return false};
    let Ok(body)=serde_json::from_slice::<serde_json::Value>(&request[end+4..]) else{return false};
    body["tools"].as_array().is_some_and(|tools|tools.iter().any(|t|t.to_string().contains("maid_receipts")))
        && body["input"].as_array().and_then(|items|items.last()).is_some_and(|last|
            last["role"]=="user" && last["content"].to_string().contains("MAID-approval-probe"))
 }
 #[test]
 fn auxiliary_requests_cannot_consume_approval_probe(){
    let request=|role:&str,tools:serde_json::Value|format!("POST /v1/responses HTTP/1.1\r\n\r\n{}",
        json!({"tools":tools,"input":[{"role":role,"content":"MAID-approval-probe"}]}));
    let tools=json!([{"name":"mcp__maid_receipts"}]);
    assert!(!approval_turn(request("developer",tools.clone()).as_bytes()));
    assert!(!approval_turn(request("user",json!([])).as_bytes()));
    assert!(approval_turn(request("user",tools).as_bytes()));
 }
 #[test]
 #[ignore="requires local Codex and Windows ConPTY with loopback fixture"]
 fn installed_pinned_paste_offline()->Result<()>{
    let base=std::env::temp_dir().join(format!("maid-paste-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
    let home=base.join("codex");
    let project=base.join("project");
    std::fs::create_dir_all(&home)?;
    std::fs::create_dir(&project)?;
    let port=offline_codex_provider(Duration::from_secs(20))?;
    std::fs::write(home.join("config.toml"),format!(r#"check_for_update_on_startup = false
model = "gpt-5.4"
model_reasoning_effort = "medium"
model_provider = "offline_fixture"
[projects.{}]
trust_level = "trusted"
[model_providers.offline_fixture]
name = "Offline Fixture"
base_url = "http://127.0.0.1:{port}/v1"
env_key = "MAID_FIXTURE_API_KEY"
wire_api = "responses"
"#,serde_json::to_string(&project.to_string_lossy())?))?;
    let session=crate::session::Session::spawn_with_args(&project,"codex",36,180,Some(true),
        &[("CODEX_HOME",&home.to_string_lossy()),("MAID_FIXTURE_API_KEY","test-fixture")],&[])?;
    let deadline=Instant::now()+Duration::from_secs(18);
    let mut sent=false;
    loop {
        thread::sleep(Duration::from_millis(100));
        let p=session.parser.lock().unwrap();
        let obs=bridge::gate::observe("codex",p.screen());
        ensure!(Instant::now()<deadline,"Fixture timed out: {}",p.screen().contents());
        if sent && p.screen().contents().contains("Offline fixture reply"){break}
        if !sent && obs["model"].is_string(){
            ensure!(obs["reasoning"]=="medium","Unexpected fixture level");
            drop(p);
            let text=format!("AWO task {}", "synthetic 文本 ".repeat(80));
            let result=session.checked_prompt("codex",&text,Some(obs))?.recv_timeout(Duration::from_secs(6))?;
            if result!=crate::session::Submission::Submitted{
                let p=session.parser.lock().unwrap();
                let rows:Vec<_>=visible_prompt_lines(p.screen(),20).into_iter().map(|s|s.trim().chars().take(70).collect::<String>()).collect();
                anyhow::bail!("Paste failed: {result:?} {rows:?}");
            }
            sent=true;
        }
    }
    drop(session);
    Ok(())
 }
 fn resume_after_upgrade(automatic:bool, real:bool, fresh:bool) -> Result<()> {
    run_upgrade_fixture(automatic,real,fresh,false,true)
 }
 fn settled_frame(host:&Host,id:&str)->Result<Snapshot>{
    let deadline=Instant::now()+Duration::from_secs(1);
    loop {
        match host.snapshot(id,0){
            Err(err) if err.to_string()=="Frame in progress" && Instant::now()<deadline =>
                thread::sleep(Duration::from_millis(15)),
            other=>return other,
        }
    }
 }
 #[test]
 #[ignore = "requires installed Codex and MAID_TEST_OLD_EXE / MAID_TEST_NEW_EXE from verified Windows packages"]
 fn packaged_codex_upgrade_offline()->Result<()> {
    packaged_upgrade(PackageGate::Upgrade,None,None)
 }
 #[test]
 #[ignore = "requires packaged Codex upgrade fixtures and local loopback MCP"]
 fn packaged_codex_context_offline()->Result<()> {
    packaged_upgrade(PackageGate::Context,None,None)
 }
 fn check_upgrade_versions(old:&str,new:&str)->Result<()>{
    ensure!(new==env!("CARGO_PKG_VERSION"),"Target package must match the test build");
    let previous=crate::update::release_order(old).context("Invalid source package version")?;
    ensure!(previous<crate::update::release_order(new).context("Invalid target package version")?,
        "Expected an older source package");
    Ok(())
 }
 #[test]
 fn live_upgrade_rejects_wrong_package_pair(){
    let current=env!("CARGO_PKG_VERSION");
    assert!(check_upgrade_versions("0.11.2",current).is_ok());
    for (old,new) in [(current,current),("invalid",current),("9.0.0",current),("0.5.0","0.5.1")]{
        assert!(check_upgrade_versions(old,new).is_err());
    }
 }
 #[test]
 #[ignore = "package preflight only; no model calls"]
 fn packaged_agy_preflight()->Result<()>{agy_source_version().map(drop)}
 fn agy_source_version()->Result<String>{
    let version=|name:&str|->Result<String>{
        let path=std::path::PathBuf::from(std::env::var(name)?);
        ensure!(path.is_absolute() && path.is_file(),"Expected absolute package executable: {name}");
        let out=std::process::Command::new(path).arg("--version").output()?;
        ensure!(out.status.success(),"Package version check failed: {name}");
        Ok(std::str::from_utf8(&out.stdout)?.trim().strip_prefix("MAID ")
            .context("Expected MAID version output")?.to_owned())
    };
    let old=version("MAID_TEST_OLD_EXE")?;
    check_upgrade_versions(&old,&version("MAID_TEST_NEW_EXE")?)?;
    for kind in ["agy","codex"] {
        ensure!(crate::session::available(kind),"Missing client: {kind}");
    }
    Ok(old)
 }
 #[test]
 #[ignore = "requires verified packages, Codex and a trusted isolated AGY workspace; uses model quota"]
 fn packaged_mixed_upgrade_live()->Result<()> {
    let gate=if agy_source_version()?=="0.11.2" {PackageGate::Stable0112} else {PackageGate::Upgrade};
    let (dir,key)=agy_identity_fixture(true)?;
    let until=Instant::now()+Duration::from_secs(15);
    while crate::history::validate(&key,&dir).is_err(){
        ensure!(Instant::now()<until,"AGY seed still busy");
        thread::sleep(Duration::from_millis(300));
    }
    packaged_upgrade(gate,Some((dir,key)),None)
 }
 fn fresh_agy_workspace(path:&Path)->Result<std::path::PathBuf>{
    ensure!(path.is_absolute(),"AGY test workspace must be absolute");
    let dir=path.canonicalize()?;
    ensure!(dir.file_name().is_some_and(|n|n.to_string_lossy().starts_with("agy-live-"))
        && dir.is_dir() && dir.read_dir()?.next().is_none(),"Expected an empty isolated agy-live- workspace");
    Ok(dir)
 }
 #[test]
 fn agy_live_gate_rejects_existing_project_and_previous_run()->Result<()>{
    let root=std::env::temp_dir().join(format!("maid-agy-gate-{}",std::process::id()));
    std::fs::create_dir(&root)?;
    assert!(fresh_agy_workspace(&root).is_err());
    let dir=root.join("agy-live-example");
    std::fs::create_dir(&dir)?;
    assert_eq!(fresh_agy_workspace(&dir)?,dir.canonicalize()?);
    let marker=dir.join(".previous-run");
    std::fs::write(&marker,"keep")?;
    assert!(fresh_agy_workspace(&dir).is_err());
    assert_eq!(std::fs::read_to_string(&marker)?,"keep");
    std::fs::remove_file(marker)?;
    std::fs::remove_dir(dir)?;
    std::fs::remove_dir(root)?;
    Ok(())
 }
 #[test]
 #[ignore = "requires verified packages and an empty trusted AGY test directory; uses model quota"]
 fn packaged_secretary_upgrade_live()->Result<()> {
    if agy_source_version()?=="0.11.2" {
        // The old host stored only a workspace preference after normal exit.
        let (dir,key)=agy_identity_fixture(true)?;
        let deadline=Instant::now()+Duration::from_secs(15);
        while crate::history::validate(&key,&dir).is_err(){
            ensure!(Instant::now()<deadline,"Secretary seed still busy");
            thread::sleep(Duration::from_millis(250));
        }
        return packaged_upgrade(PackageGate::UnboundSecretary(dir,key),None,None)
    }
    let dir=fresh_agy_workspace(Path::new(&std::env::var("MAID_AGY_TEST_DIR")?))?;
    packaged_upgrade(PackageGate::Upgrade,None,Some(dir))
 }
 #[test]
 #[ignore = "requires installed Codex and verified MAID_TEST_NEW_EXE"]
 fn packaged_codex_ten_crashes()->Result<()> {
    packaged_upgrade(PackageGate::Crash,None,None)
 }
 #[test]
 #[ignore = "requires installed Codex and verified MAID_TEST_NEW_EXE; monochrome transcript check"]
 fn packaged_codex_ten_crashes_plain()->Result<()> {
    packaged_upgrade(PackageGate::PlainCrash,None,None)
 }
 #[test]
 #[ignore = "requires installed Codex and two verified MAID packages"]
 fn packaged_codex_partial_exit_retry()->Result<()> {
    packaged_upgrade(PackageGate::PartialExit,None,None)
 }
 #[test]
 #[ignore = "requires Codex and verified source and target packages"]
 fn packaged_codex_partial_crash()->Result<()> {
    packaged_upgrade(PackageGate::PartialCrash,None,None)
 }
 #[test]
 #[ignore = "requires Codex and a target host supporting interrupted launch review"]
 fn packaged_codex_partial_launch_review()->Result<()> {
    packaged_upgrade(PackageGate::LaunchReview,None,None)
 }
 #[test]
 #[ignore = "requires installed Codex and two packages; explicit NO_COLOR host upgrade"]
 fn packaged_plain_upgrade_offline()->Result<()> {
    packaged_upgrade(PackageGate::PlainUpgrade,None,None)
 }
 #[test]
 #[ignore = "requires published 0.11.2 and candidate packages, offline Codex"]
 fn packaged_stable_0112_upgrade()->Result<()> {
    packaged_upgrade(PackageGate::Stable0112,None,None)
 }
 enum PackageGate {Upgrade,Stable0112,UnboundSecretary(std::path::PathBuf,crate::history::Key),
    PlainUpgrade,Context,Crash,PlainCrash,PartialExit,PartialCrash,LaunchReview}
 fn packaged_upgrade(gate:PackageGate,agy:Option<(std::path::PathBuf,crate::history::Key)>,secretary:Option<std::path::PathBuf>)->Result<()> {
    let unbound=match &gate {
        PackageGate::UnboundSecretary(dir,key)=>Some((dir,key)),
        _=>None,
    };
    let probe=matches!(gate,PackageGate::Context);
    let plain=matches!(gate,PackageGate::PlainCrash|PackageGate::PlainUpgrade);
    let crash=matches!(gate,PackageGate::PlainCrash|PackageGate::Crash);
    let base=std::env::temp_dir().join(format!("maid-gate-{}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
    std::fs::create_dir(&base)?;
    let (home,project,key)=upgrade_history(&base,true,false)?;
    let (tx,rx)=std::sync::mpsc::channel();
    if probe {
        let port=offline_codex_server(Duration::from_secs(70),Some(tx),None)?;
        let config=home.join("config.toml");
        std::fs::write(&config,std::fs::read_to_string(&config)?.replace("127.0.0.1:1/", &format!("127.0.0.1:{port}/")))?;
    }
    let index=base.join("projects.json");
    let mut projects=json!({"Gate":{"repository":project}});
    if let Some((dir,_))=&agy{projects["Mixed"]=json!({"repository":dir});}
    std::fs::write(&index,json!({"projects":projects}).to_string())?;
    let state=crate::startup::installed_host_state(&index)?;
    std::fs::create_dir_all(&state)?;
    if let Some((dir,_))=unbound {
        std::fs::write(state.join("secretary.json"),json!({"client":"agy","cwd":dir}).to_string())?;
    }
    let roles=base.join("native-workbench-state/roles.sqlite3");
    let install=|name:&str,folder:&str|->Result<std::process::Command>{
        let dir=base.join(folder);
        std::fs::create_dir(&dir)?;
        let exe=dir.join("maid.exe");
        std::fs::copy(std::env::var(name)?,&exe)?;
        std::fs::write(dir.join("maid-install.json"),json!({"index":index}).to_string())?;
        assert_eq!(crate::startup::installed_index(&exe)?,index);
        let mut c=std::process::Command::new(exe);
        for (k,_) in std::env::vars_os(){
            let upper=k.to_string_lossy().to_ascii_uppercase();
            if ["MAID_","CODEX_","OPENAI_","AWO_"].iter().any(|prefix|upper.starts_with(prefix)){c.env_remove(k);}
        }
        c.env("CODEX_HOME",&home).env("CODEX_CI","1").env("MAID_FIXTURE_API_KEY","test-fixture")
            .env("MAID_NO_UPDATE_CHECK","1").env("MAID_HOST_INDEX",&index).env("MAID_HOST_ROLES_DB",&roles);
        Ok(c)
    };
    let mut next=install("MAID_TEST_NEW_EXE","new")?;
    let mut source=install(if crash{"MAID_TEST_NEW_EXE"}else{"MAID_TEST_OLD_EXE"},"old")?;
    // Group restore inherits host color settings; match the initial resume.
    if plain {source.env("NO_COLOR","1");next.env("NO_COLOR","1");} else if crash {source.env_remove("NO_COLOR");}
    let mut guard=ChildGuard(source.arg("--native-host").arg(&state).spawn()?);
    let old=ready(&state);
    let stable=matches!(gate,PackageGate::Stable0112) || unbound.is_some();
    if stable {ensure!(old.version=="0.11.2","Expected 0.11.2 source host");}
    if crash {ensure!(old.version==env!("CARGO_PKG_VERSION"),"Unexpected package version");}
    else {ensure!(old.skew,"Expected a different previous version");}
    let second_id=key.id.replacen("-8000-","-9000-",1);
    let second=write_upgrade_log(&home,&project,&second_id,"Planner history marker")?;
    let mut expected=Vec::new();
    let mut cases=vec![
        (project.clone(),key,"Synthetic history marker",["Reviewer","Inspect","Verify"],false),
        (project.clone(),second,"Planner history marker",["Planner","Plan","Delegate"],false),
    ];
    if let Some((dir,key))=agy{cases.push((dir,key,"RESUMED_OK",["Observer","Read","Report"],true));}
    for (cwd,history,marker,fields,is_agy) in cases {
        let row:Info=serde_json::from_value(old.rpc(json!({"op":"resume","cwd":cwd,"history":history,"rows":30,"cols":100,"color":!plain}))?)?;
        let fields=fields.map(String::from);
        crate::ledger::edit_fields(&roles,&row.id,&Default::default(),&fields)?;
        expected.push((row.id,history.id,marker,fields,is_agy));
    }
    ensure!(expected[0].0!=expected[1].0,"Duplicate window");
    let sec=if let Some(dir)=secretary {
        let row:Info=serde_json::from_value(old.rpc(json!({"op":"create","kind":"agy","secretary":true,
            "cwd":dir,"rows":36,"cols":120,"color":true}))?)?;
        ensure!(row.secretary && row.alive,"Secretary not created");
        let until=Instant::now()+Duration::from_secs(75);
        // Startup can briefly show an empty editor before the secretary brief runs.
        let mut candidate=None;
        let native=loop {
            let live=old.list()?.into_iter().find(|r|r.id==row.id && r.alive).context("Secretary exited")?;
            let shot=settled_frame(&old,&row.id)?;
            let mut p=vt100::Parser::new(shot.rows,shot.cols,0);
            p.process(&shot.data);
            check_agy_setup(p.screen(),"secretary startup")?;
            let id=old.upgrade_identities()?.and_then(|mut ids|ids.remove(&row.id));
            if let Some(id)=id.filter(|id|!id.is_empty() && live.activity=="Idle"
                && empty_dispatch_prompt("agy",p.screen()) && !client_blocks_submission("agy",p.screen())) {
                let (seen,generation,since)=candidate.get_or_insert((id.clone(),shot.generation,Instant::now()));
                if *seen!=id || *generation!=shot.generation {
                    candidate=Some((id,shot.generation,Instant::now()));
                }else if since.elapsed()>=Duration::from_secs(3){break id}
            }else{candidate=None;}
            ensure!(Instant::now()<until,"Secretary unbound or not idle: {}",live.activity);
            thread::sleep(Duration::from_millis(500));
        };
        Some((row,native))
    }else{None};
    if probe {
        // Configure the isolated source host before the upgrade. The project
        // preference persists; the reviewer's temporary opt-out must expire.
        let set=|window:&str,mode:&str|old.rpc(json!({"op":"project-skill",
            "root":project,"window":window,"set":mode}));
        ensure!(set("","on")?["active"]==true,"Project skill not enabled");
        ensure!(set(&expected[0].0,"off")?["active"]==false,"Override not applied");
    }
    let verify=|host:&Host|->Result<()>{
        let deadline=Instant::now()+Duration::from_secs(20);
        let mut rows=host.list()?;
        if unbound.is_some() && host.version!="0.11.2" {
            ensure!(rows.iter().filter(|r|r.secretary).count()==1,"Missing or duplicate secretary");
            rows.retain(|r|!r.secretary);
        }
        let count=expected.len()+usize::from(sec.is_some());
        ensure!(rows.len()==count,"Unexpected window count");
        // 0.11.2 exposes no binding RPC. Check each distinct history marker
        // below, require verified handoff output and exact IDs after switching.
        let legacy=stable && host.version=="0.11.2";
        let bindings=host.upgrade_identities()?;
        if legacy {ensure!(bindings.is_none(),"Unexpected 0.11.2 identity protocol");}
        else {ensure!(bindings.as_ref().is_some_and(|b|b.len()==count),"Missing or incomplete identities");}
        ensure!(rows.iter().filter(|r|r.secretary).count()==usize::from(sec.is_some()),"Secretary count changed");
        if let Some((row,native))=&sec {
            ensure!(bindings.as_ref().and_then(|b|b.get(&row.id))==Some(native),"Secretary binding changed");
            ensure!(rows.iter().any(|r|r.id==row.id && r.secretary && r.alive && r.kind=="agy"
                && r.cwd==row.cwd && r.receive_left==0),"Secretary scope or allowance changed");
            loop {
                let frame=settled_frame(host,&row.id)?;
                let mut parser=vt100::Parser::new(frame.rows,frame.cols,0);
                parser.process(&frame.data);
                check_agy_setup(parser.screen(),"secretary restore")?;
                if empty_dispatch_prompt("agy",parser.screen()) && !client_blocks_submission("agy",parser.screen()){break}
                ensure!(Instant::now()<deadline,"Secretary prompt unavailable");
                thread::sleep(Duration::from_millis(200));
            }
        }
        for (window,id,marker,fields,is_agy) in &expected {
            ensure!(rows.iter().any(|r|r.alive && r.id==*window),"Missing live window");
            if !legacy {ensure!(bindings.as_ref().and_then(|b|b.get(window))==Some(id),"Unexpected binding");}
            ensure!(crate::ledger::snapshot(&roles,window)?==*fields,"Role changed");
            loop {
                let shot=settled_frame(host,window)?;
                let mut parser=vt100::Parser::new(shot.rows,shot.cols,0);
                parser.process(&shot.data);
                let text=parser.screen().contents();
                ensure!(!expected.iter().any(|(w,_,m,..)|w!=window && text.contains(*m)),"Mixed histories");
                if *is_agy {check_agy_setup(parser.screen(),"mixed restore")?;}
                let ready=if *is_agy {empty_dispatch_prompt("agy",parser.screen()) && !client_blocks_submission("agy",parser.screen())}
                    else {codex_checkpoint_prompt(parser.screen(),plain)};
                if text.contains(*marker) && ready{break}
                ensure!(Instant::now()<deadline,
                    "Restore timeout: marker_present={}, prompt_ready={ready}, plain={plain}, size={}x{}, nonempty_lines={}",
                    text.contains(*marker),shot.cols,shot.rows,text.lines().filter(|l|!l.trim().is_empty()).count());
                thread::sleep(Duration::from_millis(150));
            }
        }
        Ok(())
    };
    verify(&old).context("Initial client startup before upgrade")?;
    if crash {
        drop(old);
        for round in 1..=10 {
            guard.0.kill()?;
            guard.0.wait()?;
            guard=ChildGuard(source.spawn()?);
            let host=ready(&state);
            let rows=host.list()?;
            ensure!(rows.len()==expected.len() && rows.iter().all(|r|!r.alive && !r.starts_new),
                "Unexpected stopped registry at round {round}");
            let result=host.restore_group(None)?;
            verify(&host).with_context(||format!("Round {round}: {result}"))?;
            ensure!(host.recovery_list()?.iter().all(|(r,retry)|r.alive && !retry && r.receive_left==0),
                "Unexpected recovery state at round {round}");
            eprintln!("Round {round}: {result}");
            if round==10 {
                for (window,..) in &expected {host.close(window)?;}
                host.stop_if_idle()?;
            }
        }
        return Ok(())
    }
    ensure!(install("MAID_TEST_NEW_EXE","check")?.args(["--upgrade-host","--check"]).status()?.success(),"Preflight failed");
    verify(&old).context("Old host before upgrade")?;
    let review=matches!(gate,PackageGate::LaunchReview);
    if matches!(gate,PackageGate::PlainUpgrade) {
        let id=&expected[0].0;
        let draft=b"unsent draft";
        old.acquire(id)?;
        old.input(id,draft)?;
        old.release(id)?;
        let visible=||->Result<bool>{
            let shot=settled_frame(&old,id)?;
            let mut parser=vt100::Parser::new(shot.rows,shot.cols,0);
            parser.process(&shot.data);
            Ok(parser.screen().contents().contains("unsent draft"))
        };
        let until=Instant::now()+Duration::from_secs(5);
        while !visible()? {
            ensure!(Instant::now()<until,"Draft not visible");
            thread::sleep(Duration::from_millis(50));
        }
        let blocked=install("MAID_TEST_NEW_EXE","blocked")?.arg("--upgrade-host").output()?;
        ensure!(!blocked.status.success() && String::from_utf8_lossy(&blocked.stdout).contains("Wait")
            && String::from_utf8_lossy(&blocked.stderr).contains("Upgrade paused"),"Expected draft blocker: {blocked:?}");
        ensure!(guard.0.try_wait()?.is_none() && old.staged_windows()?.is_empty() && visible()?,
            "Blocked upgrade must preserve host, both windows and draft");
        for (window,..) in &expected {
            old.acquire(window)?;
            if window==id {old.input(window,&[127;12])?;}
            old.release(window)?;
        }
        verify(&old)?;
    }
    if review || matches!(gate,PackageGate::PartialExit|PackageGate::PartialCrash) {
        let checker=Host::negotiated_existing(&state)?;
        crate::switch_host::interrupt_second_exit(&checker,&old)?;
        ensure!(guard.0.try_wait()?.is_none(),"Original host exited during interruption");
        if review || matches!(gate,PackageGate::PartialCrash) {
            let staged=checker.staged_windows()?;
            ensure!(staged.len()==1,"Expected exactly one confirmed exit");
            guard.0.kill()?;
            guard.0.wait()?;
            drop(checker);
            drop(old);
            let db=rusqlite::Connection::open(state.join("window-tasks.sqlite3"))?;
            if review {
                // Recreate the persisted state between begin() and finish().
                crate::upgrade::begin(&db,&staged[0])?;
            }
            db.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,status)
                VALUES('interrupted',?1,?2,'offline test',0,'sent')",
                [&expected[0].0,&expected[1].0])?;
            next.env_remove("NO_COLOR");
            let _replacement=ChildGuard(next.arg("--native-host").arg(&state).spawn()?);
            let host=ready(&state);
            let rows=host.list()?;
            ensure!(rows.len()==2 && rows.iter().all(|r|r.alive==(!review && r.id==staged[0])),
                "Only the confirmed exit should be automatically replayed");
            host.restore_group(None)?;
            if review {
                let id=&staged[0];
                ensure!(host.recovery_list()?.iter().any(|(w,retry)|w.id==*id && !w.alive && !retry),
                    "Batch restore bypassed manual review");
                ensure!(host.retry_failure(id).is_err(),"Unexpected retry");
                ensure!(host.open_stopped(id).unwrap_err().to_string().contains("Press R"),
                    "Implicit open must explain the individual restart action");
                ensure!(registry::needs_launch_review(&db,id)?,"Implicit open cleared review");
                if let Some(python)=std::env::var_os("MAID_TEST_REVIEW_PYTHON"){
                    let role=&expected.iter().find(|r|&r.0==id).context("Missing review role")?.3[0];
                    let script=Path::new(env!("CARGO_MANIFEST_DIR")).join("../tools/check_review_pane.py");
                    ensure!(std::process::Command::new(python).args(["-B","-X","utf8"]).arg(script)
                        .arg(&base).arg(role).status()?.success(),"ConPTY review test failed");
                }else{host.restart_client(id)?;}
                ensure!(!registry::needs_launch_review(&db,id)?,"Review flag still present");
            }
            verify(&host)?;
            ensure!(db.query_row("SELECT count(*)=1 AND min(status)='failed' AND min(failure_reason)='host_restarted' FROM tasks",
                [],|r|r.get::<_,bool>(0))?,"Interrupted task replayed or lost");
            let until=Instant::now()+Duration::from_secs(22);
            while db.query_row("SELECT count(*) FROM upgrade_checkpoints",[],|r|r.get::<_,usize>(0))?!=0 {
                ensure!(review && Instant::now()<until,"Stale upgrade checkpoints remain after verified recovery");
                thread::sleep(Duration::from_millis(250));
            }
            if review {
                ensure!(db.query_row("SELECT count(*) FROM upgrade_recovered_failures WHERE id=?",
                    [&staged[0]],|r|r.get::<_,usize>(0))?==1,"Expected one archived failure");
            }
            for (window,..) in &expected {host.close(window)?;}
            host.stop_if_idle()?;
            return Ok(())
        }
    }
    if let Some((row,_))=&sec {
        let checker=Host::negotiated_existing(&state)?;
        crate::switch_host::interrupt_preflight(&checker,&old,Some(&row.id))?;
        verify(&old)?;
        ensure!(guard.0.try_wait()?.is_none(),"Source host exited before retry");
        drop(checker);
        ensure!(install("MAID_TEST_NEW_EXE","retry")?.args(["--upgrade-host","--check"]).status()?.success(),
            "Preflight after clearing secretary draft failed");
    }
    // Restoring native clients must not require the optional pane provider.
    std::fs::write(state.join("external-sources.json"),json!({"herdr":base.join("missing/herdr.exe")}).to_string())?;
    if stable {
        // Capture both streams as a script would. The replacement must not
        // hold either pipe open after the upgrade command itself has exited.
        use std::process::Stdio;
        fn capture(mut stream:impl std::io::Read+Send+'static)->std::sync::mpsc::Receiver<std::io::Result<String>> {
            let (tx,rx)=std::sync::mpsc::channel();
            thread::spawn(move||{let _=tx.send(std::io::read_to_string(&mut stream));});
            rx
        }
        let mut cli=next.arg("--upgrade-host").stdout(Stdio::piped()).stderr(Stdio::piped()).spawn()?;
        let stdout=capture(cli.stdout.take().unwrap());
        let stderr=capture(cli.stderr.take().unwrap());
        let status=cli.wait()?;
        let out=stdout.recv_timeout(Duration::from_secs(3));
        let err=stderr.recv_timeout(Duration::from_secs(3));
        if out.is_err() || err.is_err() {
            if let Ok(host)=Host::negotiated_existing(&state) {
                for (window,..) in &expected {let _=host.close(window);}
                let _=host.stop_if_idle();
            }
            anyhow::bail!("Upgrade exited {status}; missing EOF stdout={} stderr={}",out.is_err(),err.is_err());
        }
        let report=out??;
        ensure!(status.success() && report.contains(&format!("Verified {} saved chat bindings.",expected.len())),
            "Legacy handoff not verified: {report} {}",err??);
    } else {
        ensure!(next.arg("--upgrade-host").status()?.success(),"Upgrade failed");
    }
    let new=Host::negotiated_existing(&state)?;
    let result=verify(&new).context("Replacement host after upgrade").and_then(|_|->Result<()>{
        if let Some((dir,key))=unbound {
            let stub=new.list()?.into_iter().find(|r|r.secretary).context("No secretary stub")?;
            ensure!(!stub.alive && stub.starts_new && stub.kind=="agy" && Path::new(&stub.cwd)==dir,
                "Secretary was started or guessed");
            new.restore_group(None)?;
            ensure!(new.recovery_list()?.iter().any(|(r,retry)|r.id==stub.id && !r.alive && !retry),
                "Batch restore touched the unbound secretary");
            let catalog=crate::history::catalog(dir,&["agy".into()])?;
            let selected=catalog.rows.iter().find(|row|row.key.id==key.id)
                .context("Verified secretary history missing from picker catalog")?;
            let linked=new.relink(&stub.id,&selected.key)?;
            ensure!(linked.id==stub.id && linked.secretary && linked.alive && !linked.starts_new
                && linked.receive_left==0,"Secretary identity or permissions changed");
            let deadline=Instant::now()+Duration::from_secs(40);
            loop {
                let frame=settled_frame(&new,&stub.id)?;
                let mut parser=vt100::Parser::new(frame.rows,frame.cols,0);
                parser.process(&frame.data);
                check_agy_setup(parser.screen(),"secretary relink")?;
                if parser.screen().contents().contains("RESUMED_OK") && empty_dispatch_prompt("agy",parser.screen()){break}
                ensure!(Instant::now()<deadline,"Relinked secretary history unavailable");
                thread::sleep(Duration::from_millis(250));
            }
            ensure!(new.upgrade_identities()?.context("Missing identities")?.get(&stub.id)==Some(&key.id),
                "Wrong secretary history");
        }
        if probe {
            let window=&expected[0].0;
            for (id,..) in &expected {
                let settings=new.project_skill(&project,id,None)?;
                ensure!(settings==json!({"project":true,"window":null,"active":true}),
                    "Restored skill did not inherit the project default");
            }
            new.acquire(window)?;
            new.input(window,b"offline-context-probe")?;
            thread::sleep(Duration::from_millis(250));
            new.input(window,b"\r")?;
            let output=rx.recv_timeout(Duration::from_secs(20)).context("No Codex MCP response")?;
            let text=output.as_str().or_else(||output.as_array()?.last()?["text"].as_str())
                .context("Missing MCP text")?;
            let ctx:serde_json::Value=serde_json::from_str(text).context("Invalid MCP context")?;
            ensure!(ctx["client"]=="codex" && ctx["project"]=="project" && ctx["verified_resume"]==true
                && ctx["role"]=="Reviewer" && ctx["task"]=="Inspect" && ctx["handoff"]=="Verify"
                && ctx["secretary"]==false,"Wrong restored context");
            ensure!(ctx["skills"]==json!([{"name":"maid-project-files","scope":"project",
                "instructions":crate::project_skill::FILES}]),"Wrong restored MCP skill");
        }
        Ok(())
    });
    if unbound.is_some() {
        for row in new.list()?.iter().filter(|r|r.secretary){new.close(&row.id)?;}
    }
    if let Some((row,_))=&sec {new.close(&row.id)?;}
    for (window,..) in &expected {new.close(window)?;}
    new.stop_if_idle()?;
    ensure!(new.version==env!("CARGO_PKG_VERSION"),"Wrong replacement version");
    result
 }
    struct ChildGuard(std::process::Child);
    impl Drop for ChildGuard { fn drop(&mut self) { let _=self.0.kill(); let _=self.0.wait(); } }
 pub(super) fn upgrade_history(base:&Path,real:bool,fresh:bool)->Result<(std::path::PathBuf,std::path::PathBuf,crate::history::Key)>{
    timed_upgrade_history(base,real,fresh,Duration::from_secs(20))
 }
 pub(super) fn timed_upgrade_history(base:&Path,real:bool,fresh:bool,lifetime:Duration)->Result<(std::path::PathBuf,std::path::PathBuf,crate::history::Key)>{
    let state=base.join("state");
    let home=base.join("codex");
    let project=base.join("project");
    std::fs::create_dir_all(state)?;
    std::fs::create_dir_all(&project)?;
    // Separate CODEX_HOME directories can still share a client conversation lock.
    static SERIAL:std::sync::atomic::AtomicU32=std::sync::atomic::AtomicU32::new(1);
    let serial=SERIAL.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
    let id=format!("{:08x}-0000-4000-8000-{serial:012x}",std::process::id());
    let key=write_upgrade_log(&home,&project,&id,"Synthetic history marker")?;
    let port=if fresh {offline_codex_provider(lifetime)?} else {1};
    if real {
        let dir = serde_json::to_string(&project.to_string_lossy())?;
        std::fs::write(home.join("config.toml"), format!(concat!(
            "check_for_update_on_startup = false\n",
            "model = \"gpt-5.4\"\nmodel_provider = \"offline_fixture\"\n",
            "[projects.{}]\ntrust_level = \"trusted\"\n",
            "[model_providers.offline_fixture]\nname = \"Offline Fixture\"\n",
            "base_url = \"http://127.0.0.1:{}/v1\"\nenv_key = \"MAID_FIXTURE_API_KEY\"\nwire_api = \"responses\"\n"
        ), dir,port))?;
    }
    Ok((home,project,key))
 }
 fn write_upgrade_log(home:&Path,project:&Path,id:&str,marker:&str)->Result<crate::history::Key>{
    let sessions=home.join("sessions/2026/12/10");
    std::fs::create_dir_all(&sessions)?;
    let at="2026-12-10T00:00:00.000Z";
    let log=format!("rollout-2026-12-10T00-00-00-{id}.jsonl");
    let meta=json!({"timestamp":at,"type":"session_meta","payload":{"id":id,"cwd":project,
        "timestamp":at,"source":"cli","originator":"codex_cli_rs","cli_version":"0.175.0","model_provider":"offline_fixture"}});
    let item=json!({"timestamp":at,"type":"response_item","payload":{"type":"message",
        "role":"user","content":[{"type":"input_text","text":marker}]}});
    let event=json!({"timestamp":at,"type":"event_msg","payload":{"type":"user_message",
        "message":marker,"images":[],"local_images":[],"text_elements":[]}});
    std::fs::write(sessions.join(&log), format!("{meta}\n{item}\n{event}\n"))?;
    let key=crate::history::Key { client:crate::history::Client::Codex, id:id.into(),
        log:Some(Path::new("2026/12/10").join(log)) };
    Ok(key)
 }
 #[cfg(windows)]
 pub(super) fn verify_awo_process_restart(state:&Path, old_token:&str, interrupted:Option<(String,i64)>)->Result<()> {
    let (home,project,key)=upgrade_history(&state.join("isolated-client"),true,false)?;
    let scenario=match &interrupted {
        None=>"pending review",Some((_,0))=>"queued",Some(_)=>"before receipt",
    };
    let verify_saved=|host:&Host,id:&str|->Result<()> {
        let saved=host.upgrade_identities()?.context("Missing identity support")?;
        ensure!(saved.len()==1 && saved.get(id)==Some(&key.id),"Native Codex identity mismatch");
        Ok(())
    };
    let mut previous=None::<String>;
    for round in 0..2 {
        let started=Instant::now();
        let stage=|name:&str|eprintln!("AWO {scenario} host {round} +{}ms: {name}",started.elapsed().as_millis());
        stage("launch");
        let mut server=ChildGuard(std::process::Command::new(std::env::current_exe()?)
            .args(["--exact","host::tests::serve_fixture","--nocapture"])
            .env("MAID_TEST_PIPE_STATE",state).env("CODEX_HOME",&home)
            .env("CODEX_CI","1").env("MAID_FIXTURE_API_KEY","test-fixture")
            .env_remove("OPENAI_API_KEY").env_remove("MAID_REPLY_TOKEN").spawn()?);
        let host=ready(state);
        stage("read registry");
        let before=host.list()?;
        assert_eq!(before.len(),round);
        if let Some(id)=&previous {
            // The registry survives the host, but the client and grant must not.
            verify_saved(&host,id).context("Stopped registry entry")?;
            assert_eq!(&before[0].id,id);
            assert!(!before[0].alive && before[0].receive_left==0 && !before[0].starts_new);
            assert!(host.receive(id,1,5).is_err());
        }
        let tasks=host.tasks()?;
        stage("check interrupted ledger");
        let failed_mode=if let Some((id,sent))=&interrupted {
            assert_eq!(tasks.len(),1);
            assert_eq!(tasks[0]["task_id"].as_str(),Some(id.as_str()));
            let db=rusqlite::Connection::open_with_flags(state.join("window-tasks.sqlite3"),
                rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
            let retained:i64=db.query_row("SELECT sent_at FROM tasks WHERE task_id=?",[id],|r|r.get(0))?;
            assert_eq!(retained,*sent);
            "awo"
        } else {
            assert_eq!(tasks.len(),4);
            assert_eq!(tasks.iter().filter(|t|t["mode"]=="awo" && t["status"]=="done").count(),2);
            "notice"
        };
        assert_eq!(tasks.iter().filter(|t|t["mode"]==failed_mode && t["status"]=="failed"
            && t["failure_reason"]=="host_restarted" && t["submitting"]==false).count(),1);
        stage("resume original client");
        let row=if let Some(id)=&previous {
            host.restart_client(id)?;
            let mut rows=host.list()?;
            assert_eq!(rows.len(),1);
            let restored=rows.remove(0);
            assert!(restored.alive && restored.id==*id && restored.kind=="codex");
            restored
        }else{host.resume(&project,&key,36,160)?};
        verify_saved(&host,&row.id).context("Resumed registry entry")?;
        stage("wait for history and empty editor");
        let deadline=Instant::now()+Duration::from_secs(18);
        loop {
            let shot=settled_frame(&host,&row.id).context("Read resumed Codex frame")?;
            let mut p=vt100::Parser::new(shot.rows,shot.cols,0);
            p.process(&shot.data);
            let history=p.screen().contents().contains("Synthetic history marker");
            let empty=empty_dispatch_prompt("codex",p.screen());
            if history && empty {break}
            ensure!(Instant::now()<deadline,"Host {round} Codex timeout: history={history}, empty={empty}");
            thread::sleep(Duration::from_millis(100));
        }
        stage("check expired authorization and unchanged tasks");
        let denied=host.rpc(json!({"op":"bridge","token":old_token,"request":{"op":"window_context"}})).unwrap_err();
        ensure!(denied.to_string().contains("Expired window credential"),"Unexpected controller rejection: {denied}");
        assert_eq!(host.list()?[0].receive_left,0);
        host.receive(&row.id,1,5)?;
        assert_eq!(host.list()?[0].receive_left,1);
        assert_eq!(host.tasks()?,tasks);
        previous=Some(row.id.clone());
        stage(if round==0 {"force isolated host exit"} else {"clean shutdown"});
        if round==0 {
            server.0.kill()?;
        } else {
            host.stop_receiving(&row.id)?;
            host.close(&row.id)?;
            host.stop_if_idle()?;
        }
        let until=Instant::now()+Duration::from_secs(8);
        while server.0.try_wait()?.is_none() {
            ensure!(Instant::now()<until,"Fixture host did not exit");
            thread::sleep(Duration::from_millis(40));
        }
        stage("exited");
    }
    Ok(())
 }

 fn run_upgrade_fixture(automatic:bool,real:bool,fresh:bool,interrupt:bool,color:bool)->Result<()> {
    let base=std::env::temp_dir().join(format!("maid-exit-resume-{}-{:?}", crate::test_run_id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
    let state=base.join("state");
    let (home,project,key)=upgrade_history(&base,real,fresh)?;
    let id=key.id.as_str();
    let launch=|old: bool|->Result<ChildGuard>{
        let mut cmd=std::process::Command::new(std::env::current_exe()?);
        cmd.args(["--exact","host::tests::serve_fixture","--nocapture"])
           .env("MAID_TEST_PIPE_STATE",&state).env("CODEX_HOME",&home);
        if real {
            cmd.env("MAID_FIXTURE_API_KEY","test-fixture").env_remove("OPENAI_API_KEY");
        } else if automatic {cmd.env("MAID_TEST_AUTO_QUIT","1");}
        else {cmd.env("MAID_TEST_RESUME_SHELL","1");}
        if old {cmd.env("MAID_LEGACY_FIXTURE","1");}
        if !old && !color {cmd.env("NO_COLOR","1");}
        Ok(ChildGuard(cmd.spawn()?))
    };
    let mut old=launch(!interrupt)?;
    let old_writer=ready(&state);
    let row:Info=if fresh {serde_json::from_value(old_writer.rpc(json!({"op":"create","cwd":project,"kind":"codex","rows":30,"cols":100,"color":true}))?)?} else {
        serde_json::from_value(old_writer.rpc(json!({"op":"resume","cwd":project,
            "history":key,"rows":30,"cols":100,"color":color}))?)?
    };
    let marker=if fresh {"New isolated history marker"} else {"Synthetic history marker"};
    let key=if fresh {
        old_writer.acquire(&row.id)?;
        let until=Instant::now()+Duration::from_secs(15);
        let mut sent=false;
        loop {
            let shot=settled_frame(&old_writer,&row.id)?;
            let mut p=vt100::Parser::new(shot.rows,shot.cols,0);
            p.process(&shot.data);
            if codex_checkpoint_prompt(p.screen(),false){
                if !sent {
                    old_writer.input(&row.id,marker.as_bytes())?;
                    thread::sleep(Duration::from_millis(200));
                    old_writer.input(&row.id,&[13])?;
                    sent=true;
                } else if p.screen().contents().contains("Offline fixture reply") {break}
            }
            ensure!(Instant::now()<until,"Fresh fixture not ready: {}",p.screen().contents());
            thread::sleep(Duration::from_millis(100));
        }
        old_writer.release(&row.id)?;
        let mut found=None;
        for _ in 0..40 {
            if old_writer.upgrade_blockers()?.get(&row.id)==Some(&UpgradeBlocker::AwaitingClientCheckpoint){
                let cat=crate::history::test_codex_key(&home,&project.canonicalize()?,id)?;
                found=Some(cat);
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        let found=found.context("Fresh chat was not bound")?;
        let until=Instant::now()+Duration::from_secs(9);
        while !resume_is_managed(&found,&home.join("sessions").canonicalize()?)? {
            ensure!(Instant::now()<until,"Host did not proactively claim the saved identity");
            thread::sleep(Duration::from_millis(100));
        }
        found
    } else {key};
    let roles=state.join("roles.sqlite3");
    let fields=["Reviewer","Inspect changes","Check test evidence"].map(String::from);
    crate::ledger::edit_fields(&roles,&row.id,&Default::default(),&fields)?;
    let db=rusqlite::Connection::open(state.join("window-tasks.sqlite3"))?;
    db.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,status,reply_summary)
        VALUES('done-task','previous',?1,'demo',0,'done','finished')",[&row.id])?;
    old_writer.acquire(&row.id)?;
    if interrupt {
        let wait_screen=|predicate:fn(&vt100::Screen)->bool|->Result<()>{
            let until=Instant::now()+Duration::from_secs(10);
            loop {
                let shot=settled_frame(&old_writer,&row.id)?;
                let mut parser=vt100::Parser::new(shot.rows,shot.cols,0);
                parser.process(&shot.data);
                if predicate(parser.screen()){return Ok(())}
                ensure!(Instant::now()<until,"Unexpected screen: {}",parser.screen().contents());
                thread::sleep(Duration::from_millis(50));
            }
        };
        // Use the loopback provider's slow turn: an immediate reply can finish
        // between observing Working and Ctrl+C, turning the interrupt into exit.
        old_writer.input(&row.id,b"MAID-notification-slow-turn interrupt probe")?;
        thread::sleep(Duration::from_millis(200));
        old_writer.input(&row.id,&[13])?;
        wait_screen(|s|s.contents().contains("esc to interrupt"))?;
        old_writer.input(&row.id,&[3])?;
        wait_screen(|s|codex_checkpoint_prompt(s,false)).context("after interrupt")?;
        // A fast completed response can also leave an empty prompt. Verify
        // the native event for the second turn before exercising idle exit.
        let log=home.join("sessions").join(key.log.as_ref().context("Missing Codex fixture log")?);
        let deadline=Instant::now()+Duration::from_secs(5);
        loop {
            let data=std::fs::read_to_string(&log)?;
            let mut turns=0;
            let mut aborted=false;
            for event in data.lines().filter_map(|line|serde_json::from_str::<serde_json::Value>(line).ok()) {
                if event["type"]!="event_msg" {continue}
                match event["payload"]["type"].as_str() {
                    Some("task_started")=>turns+=1,
                    Some("turn_aborted") if turns==2=>aborted=true,
                    Some("task_complete") if turns==2=>bail!("Second turn completed instead of being interrupted"),
                    _=>{}
                }
            }
            if aborted {break}
            ensure!(Instant::now()<deadline,"Missing native turn_aborted event; observed {turns} turns");
            thread::sleep(Duration::from_millis(50));
        }
        let live=old_writer.list()?;
        ensure!(live.len()==1 && live[0].alive && live[0].kind=="codex","Unexpected shell");
        // Repeat after resume: the restored client must retain its binding too.
        for cycle in 0..2 {
            if cycle>0 {old_writer.acquire(&row.id)?;}
            old_writer.input(&row.id,&[3])?;
            wait_screen(|s|s.contents().to_lowercase().contains("again to exit") || s.contents().contains("MAID local shell ready")).context("after exit")?;
            if old_writer.list()?[0].kind=="codex" {old_writer.input(&row.id,&[3])?;}
            let deadline=Instant::now()+Duration::from_secs(10);
            loop {
                let windows=old_writer.list()?;
                if windows[0].kind=="recovery-resume-codex" {
                    assert!(!windows[0].starts_new);
                    break
                }
                ensure!(Instant::now()<deadline,"No recovery shell: {}",windows[0].kind);
                thread::sleep(Duration::from_millis(50));
            }
            old_writer.restart_client(&row.id)?;
            wait_screen(|s|codex_checkpoint_prompt(s,false) && s.contents().contains("Offline fixture reply"))?;
            assert_eq!(old_writer.resume(&project,&key,30,100)?.id,row.id);
            assert_eq!(crate::ledger::snapshot(&roles,&row.id)?,fields);
            let windows=old_writer.list()?;
            ensure!(windows.len()==1 && windows[0].id==row.id && windows[0].alive
                && windows[0].kind=="codex","Unexpected client after recovery {cycle}");
        }
        old_writer.close(&row.id)?;
        let blank=old_writer.create(&project,"codex",false,30,100)?;
        crate::ledger::edit_fields(&roles,&blank.id,&Default::default(),&fields)?;
        let wait_empty=||->Result<()>{
            let until=Instant::now()+Duration::from_secs(10);
            let mut ready_since=None;
            loop {
                let snap=settled_frame(&old_writer,&blank.id)?;
                let mut parser=vt100::Parser::new(snap.rows,snap.cols,0);
                parser.process(&snap.data);
                if parser.screen().contents().contains("Ask Codex to do anything") &&
                    empty_dispatch_prompt("codex",parser.screen()){
                    ensure!(!parser.screen().contents().contains(marker),"Inherited previous chat");
                    if ready_since.get_or_insert_with(Instant::now).elapsed()>=Duration::from_millis(500){
                        return Ok(())
                    }
                } else {
                    ready_since=None;
                }
                ensure!(Instant::now()<until,"Missing new conversation {:?}",parser.screen().contents());
                thread::sleep(Duration::from_millis(50));
            }
        };
        wait_empty()?;
        assert_eq!(old_writer.upgrade_blockers()?.get(&blank.id),Some(&UpgradeBlocker::NoBoundHistory));
        old_writer.acquire(&blank.id)?;
        old_writer.input(&blank.id,&[3])?;
        let until=Instant::now()+Duration::from_secs(10);
        let mut confirmed=false;
        loop {
            let win=old_writer.list()?;
            if win[0].kind=="recovery-new-codex"{break}
            let snap=settled_frame(&old_writer,&blank.id)?;
            let mut parser=vt100::Parser::new(snap.rows,snap.cols,0);
            parser.process(&snap.data);
            if !confirmed && parser.screen().contents().to_lowercase().contains("again to exit"){
                old_writer.input(&blank.id,&[3])?;
                confirmed=true;
            }
            ensure!(Instant::now()<until,"Expected unbound shell, got {}",win[0].kind);
            thread::sleep(Duration::from_millis(50));
        }
        old_writer.restart_client(&blank.id)?;
        // Race the initial draw. Codex may exit, request confirmation or
        // consume the interrupt while starting. Never synthesize a retry.
        old_writer.acquire(&blank.id)?;
        old_writer.input(&blank.id,&[3])?;
        let until=Instant::now()+Duration::from_secs(12);
        let mut prompted=None;
        let mut confirmation_seen=false;
        loop {
            let windows=old_writer.list()?;
            ensure!(windows.len()==1 && windows[0].id==blank.id,"Lost or replaced startup window");
            let win=&windows[0];
            if win.kind=="recovery-new-codex" {
                ensure!(win.alive,"Recovery shell is not live");
                println!("Startup interrupt: returned to recovery shell");
                old_writer.restart_client(&blank.id)?;
                break
            }
            ensure!(win.kind=="codex" && Instant::now()<until,
                "Startup interrupt left window unavailable: {} alive={}",win.kind,win.alive);
            if win.alive {
                let snap=settled_frame(&old_writer,&blank.id)?;
                let mut parser=vt100::Parser::new(snap.rows,snap.cols,0);
                parser.process(&snap.data);
                let text=parser.screen().contents();
                if !confirmation_seen && text.to_lowercase().contains("again to exit"){
                    confirmation_seen=true;
                    println!("Startup interrupt: client requests confirmation");
                }
                if text.contains("Ask Codex to do anything") && empty_dispatch_prompt("codex",parser.screen()){
                    if prompted.get_or_insert_with(Instant::now).elapsed()>=Duration::from_millis(800){
                        old_writer.release(&blank.id)?;
                        println!("Startup interrupt: Codex stayed live");
                        break
                    }
                }else{prompted=None;}
            }
            thread::sleep(Duration::from_millis(60));
        }
        wait_empty()?;
        old_writer.acquire(&blank.id)?;
        for (bytes,visible) in [(b"maid-probe".as_slice(),true),(b"\x15".as_slice(),false)] {
            old_writer.input(&blank.id,bytes)?;
            let deadline=Instant::now()+Duration::from_secs(5);
            loop {
                let snap=settled_frame(&old_writer,&blank.id)?;
                let mut parser=vt100::Parser::new(snap.rows,snap.cols,0);
                parser.process(&snap.data);
                let text=parser.screen().contents();
                if text.contains("maid-probe")==visible &&
                    (visible || text.contains("Ask Codex to do anything")){break}
                ensure!(Instant::now()<deadline,"Draft change not visible after startup interrupt: {visible}");
                thread::sleep(Duration::from_millis(60));
            }
        }
        old_writer.release(&blank.id)?;
        assert_eq!(old_writer.upgrade_blockers()?.get(&blank.id),Some(&UpgradeBlocker::NoBoundHistory));
        assert_eq!(crate::ledger::snapshot(&roles,&blank.id)?,fields);
        old_writer.close(&blank.id)?;
        old_writer.stop_if_idle()?;
        ensure!(old.0.wait()?.success(),"Host did not shut down cleanly");
        return Ok(())
    }
    if !automatic {old_writer.input(&row.id,b"echo unfinished draft")?;}
    let watcher=Host::connect_with(&state, |_| bail!("must not replace a live host"))?;
    assert!(watcher.skew);
    // Passive connections no longer schedule a shutdown.
    watcher.watch_upgrade()?;
    assert_eq!(watcher.upgrade_blockers()?.get(&row.id), Some(&UpgradeBlocker::InputHeld));
    assert!(watcher.stop_if_idle().is_err());
    assert_eq!(watcher.list()?.iter().filter(|row|row.alive).count(),1);
    assert!(crate::upgrade::pending(&db,HOST_BUILD)?.is_empty());
    if automatic {
        thread::sleep(Duration::from_millis(1350));
        assert!(watcher.list()?[0].alive, "must not close while another frontend owns input");
        old_writer.release(&row.id)?;
        if fresh {crate::switch_host::drain_fixture(&watcher)?;}
    } else {
        old_writer.input(&row.id,b"\r")?;
        old_writer.input(&row.id,b"exit\r")?;
    }
    let deadline=Instant::now()+Duration::from_secs(if real {15}else{5});
    while watcher.list()?[0].alive {
        if Instant::now() >= deadline && real {
            let shot=watcher.snapshot(&row.id,0)?;
            let mut p=vt100::Parser::new(shot.rows,shot.cols,0);
            p.process(&shot.data);
            eprintln!("Isolated Codex fixture screen, cursor {:?}: {}", p.screen().cursor_position(),p.screen().contents());
        }
        ensure!(Instant::now()<deadline,"Fixture did not exit normally");
        thread::sleep(Duration::from_millis(25));
    }
    if !automatic {
        assert!(watcher.stop_if_idle().is_err(),"writer lease must be released");
        old_writer.release(&row.id)?;
    }
    if automatic && !fresh {
        let status:String=db.query_row("SELECT progress FROM upgrade_checkpoints WHERE id=?",
            [&row.id],|r|r.get(0))?;
        assert_eq!(status,"closing","the identity must be durable before the client quits");
    }
    let deadline=Instant::now()+Duration::from_secs(5);
    while !watcher.retire_if_safe(&state,&watcher.list()?)?{
        ensure!(Instant::now()<deadline,"The exited client's process tree did not settle");
        thread::sleep(Duration::from_millis(30));
    }
    assert!(old.0.wait()?.success());
    let rows=crate::upgrade::pending(&db,HOST_BUILD)?;
    assert_eq!(rows.len(),1);
    assert_eq!(rows[0].0,row.id);
    let mut current=launch(false)?;
    let first=ready(&state);
    let second=ready(&state);
    for client in [&first,&second] {
        let restored=client.list()?;
        assert_eq!(restored.len(),1);
        assert_eq!(restored[0].id,row.id);
        assert!(restored[0].alive);
        assert!(!client.upgrade_recovery()?);
    }
    if real {
        let deadline=Instant::now()+Duration::from_secs(8);
        loop {
            let shot=settled_frame(&first,&row.id)?;
            let mut p=vt100::Parser::new(shot.rows,shot.cols,0);
            p.process(&shot.data);
            if p.screen().contents().contains(marker) && (!fresh || p.screen().contents().contains("Offline fixture reply")) && codex_checkpoint_prompt(p.screen(),false) {
                if !color {
                    let styled=(0..shot.rows).any(|y|(0..shot.cols).any(|x|p.screen().cell(y,x).is_some_and(|cell|
                        matches!(cell.fgcolor(),vt100::Color::Rgb(..)|vt100::Color::Idx(16..=255)) ||
                        matches!(cell.bgcolor(),vt100::Color::Rgb(..)|vt100::Color::Idx(16..=255)))));
                    ensure!(styled,"Restored Codex frame lacks extended colors");
                }
                break;
            }
            if Instant::now()>=deadline {
                bail!("Restored client did not load the original saved turn: {:?}", p.screen().contents());
            }
            thread::sleep(Duration::from_millis(35));
        }
    }
    assert_eq!(first.resume(&project,&key,16,60)?.id,row.id,"same native ID must focus existing window");
    assert_eq!(crate::ledger::snapshot(&roles,&row.id)?,fields);
    assert_eq!(first.tasks()?.iter().map(|t|t["status"].as_str()).collect::<Vec<_>>(),vec![Some("done")]);
    first.acquire(&row.id)?;
    assert!(second.acquire(&row.id).is_err());
    first.close(&row.id)?;
    first.stop_if_idle()?;
    assert!(current.0.wait()?.success());
    Ok(())
 }
 #[test]
 fn legacy_054_host_is_replaced_only_after_read_only_task_check() -> Result<()> {
    let state=std::env::temp_dir().join(format!("maid-legacy-upgrade-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state)?;
    let mut old=compatible_legacy_protocol_fixture(&state);
    drop(ready(&state));
    let mut replacement=None;
    let (reader,writer)=Host::upgrade_connections(&state,|path|Host::connect_with(path,|p|{
        assert!(replacement.is_none());
        replacement=Some(fixture(p,false));
        Ok(())
    }))?.context("idle legacy host should upgrade")?;
    assert!(old.wait()?.success());
    assert!(writer.warning().is_none());
    assert!(reader.list()?.is_empty());
    let session=writer.create(&state,"shell",false,12,60)?;
    writer.close(&session.id)?;
    writer.stop_if_idle()?;
    assert!(replacement.unwrap().wait()?.success());
    Ok(())
 }
 #[test]
 fn legacy_host_with_unfinished_task_is_not_retired() -> Result<()> {
    let state=std::env::temp_dir().join(format!("maid-legacy-pending-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state)?;
    let mut old=compatible_legacy_protocol_fixture(&state);
    drop(ready(&state));
    let db=rusqlite::Connection::open(state.join("window-tasks.sqlite3"))?;
    db.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,status) VALUES('pending-legacy','a','b','demo',0,'queued')",[])?;
    let result=(||->Result<()>{
        let host=Host::connect_with(&state, |_|bail!("pending legacy work must block replacement"))?;
        assert!(host.skew);
        assert_eq!(host.upgrade_blockers()?.get("a"),Some(&UpgradeBlocker::UnfinishedTask));
        assert_eq!(host.upgrade_blockers()?.get("b"),Some(&UpgradeBlocker::UnfinishedTask));
        assert!(!host.retire_if_safe(&state,&host.list()?)?);
        assert_eq!(db.query_row("SELECT status FROM tasks WHERE task_id='pending-legacy'",[],|row|row.get::<_,String>(0))?,"queued");
        assert!(host.cancel_queued("wrong","pending-legacy").is_err());
        host.cancel_queued("b","pending-legacy")?;
        assert!(host.cancel_queued("b","pending-legacy").is_err());
        assert_eq!(db.query_row("SELECT status FROM tasks WHERE task_id='pending-legacy'",[],|row|row.get::<_,String>(0))?,"cancelled");
        assert!(host.retire_if_safe(&state,&host.list()?)?);
        Ok(())
    })();
    if result.is_err(){let _=old.kill();}
    let status=old.wait()?;
    result?;
    assert!(status.success());
    Ok(())
 }
 #[test]
 fn stop_if_idle_preserves_unfinished_tasks_without_live_sessions() -> Result<()> {
    let state=std::env::temp_dir().join(format!("maid-idle-pending-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state)?;
    let mut process=fixture(&state,false);
    let host=ready(&state);
    let result=(||->Result<()>{
        let db=rusqlite::Connection::open(state.join("window-tasks.sqlite3"))?;
        db.execute(
            "INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,status) VALUES('pending-test','gone-source','gone-target','demo',0,'queued')",
            []
        )?;
        assert_eq!(host.upgrade_blockers()?.get("gone-source"),Some(&UpgradeBlocker::UnfinishedTask));
        assert_eq!(host.upgrade_blockers()?.get("gone-target"),Some(&UpgradeBlocker::UnfinishedTask));
        assert!(host.stop_if_idle().is_err());
        db.execute("UPDATE tasks SET status='failed' WHERE task_id='pending-test'",[])?;
        host.stop_if_idle()?;
        Ok(())
    })();
    if result.is_err(){let _=process.kill();}
    let status=process.wait()?;
    result?;
    assert!(status.success());
    Ok(())
 }
 #[test]
 fn stop_if_idle_refuses_a_stale_input_lease_on_an_exited_entry() -> Result<()> {
    let state=std::env::temp_dir().join(format!("maid-dead-lease-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state)?;
    let db=rusqlite::Connection::open(state.join("lease-fixture.sqlite3"))?;
    db.execute_batch("CREATE TABLE tasks(task_id TEXT PRIMARY KEY,from_window TEXT,to_window TEXT,body TEXT,auto_return INTEGER,status TEXT,reply_summary TEXT);")?;
    let session=Session::spawn(&state,12,60)?;
    session.input(if cfg!(windows){b"exit\r"}else{b"exit\n"})?;
    let info=Info{id:"dead-lease".into(),cwd:state.to_string_lossy().into_owned(),kind:"codex".into(),name:"Codex".into(),secretary:false,alive:false,receive_left:0,policy:Default::default(),starts_new:false,activity:String::new()};
    let mut hub=Hub{db:Some(db),..Default::default()};
    hub.entries.insert(info.id.clone(),Entry{writer_epoch:0,launch_session_id:None,launch_id:String::new(),grant:None,token:String::new(),info,session,writer:Some(7),view_owner:None,history:None,color:None,quit:Default::default(),resume_claim:None,delivery:None,exit_frame:None,first_line:None,interrupt:None});
    let deadline=Instant::now()+Duration::from_secs(2);
    while hub.entries["dead-lease"].session.alive() && Instant::now()<deadline {thread::sleep(Duration::from_millis(10));}
    assert!(!hub.entries["dead-lease"].session.alive());
    assert_eq!(hub.upgrade_blockers()?.get("dead-lease"),Some(&UpgradeBlocker::InputHeld));
    assert!(!hub.can_stop_if_idle()?);
    hub.entries.get_mut("dead-lease").unwrap().writer=None;
    let deadline=Instant::now()+Duration::from_secs(3);
    while !hub.can_stop_if_idle()?{
        ensure!(Instant::now()<deadline,"the exited shell's process tree did not settle");
        thread::sleep(Duration::from_millis(20));
    }
    Ok(())
 }
 #[test]
 fn process_restart_preserves_receipts_and_stops_unconfirmed_deliveries() -> Result<()> {
    struct Server(std::process::Child);
    impl Drop for Server {
        fn drop(&mut self) { let _=self.0.kill(); let _=self.0.wait(); }
    }
    let state=std::env::temp_dir().join(format!("maid-crash-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state)?;
    let mut first=Server(fixture(&state,false));
    let client=ready(&state);
    let db=rusqlite::Connection::open(state.join("window-tasks.sqlite3"))?;
    // Retain the writer lock after commit until the first process is gone.
    // Its background pump must not consume the seeded crash snapshot.
    db.execute_batch("PRAGMA locking_mode=EXCLUSIVE;
        INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,mode,status,delivery_started,sent_at,reply_summary)
        VALUES ('inflight','lead','draw','figure',0,'awo','queued',1,0,''),
               ('waiting','lead','draw','caption',0,'awo','queued',0,0,''),
               ('submitted','lead','review','review',0,'awo','sent',0,123,''),
               ('finished','lead','draw','previous',0,'awo','done',0,122,'accepted');")?;
    first.0.kill()?;
    first.0.wait()?;
    drop(client);
    assert_eq!(db.query_row("SELECT count(*) FROM tasks WHERE status='queued'",[],|r|r.get::<_,i64>(0))?,2);
    drop(db);
    for _ in 0..2 {
        let mut next=Server(fixture(&state,false));
        let host=ready(&state);
        let db=rusqlite::Connection::open(state.join("window-tasks.sqlite3"))?;
        let rows=db.prepare("SELECT task_id,status,failure_reason,delivery_started,sent_at,reply_summary FROM tasks ORDER BY task_id")?
            .query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
                r.get::<_,i64>(3)?,r.get::<_,i64>(4)?,r.get::<_,String>(5)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert_eq!(rows,vec![
            ("finished".into(),"done".into(),"".into(),0,122,"accepted".into()),
            ("inflight".into(),"failed".into(),"host_restarted".into(),0,0,"".into()),
            ("submitted".into(),"failed".into(),"host_restarted".into(),0,123,"".into()),
            ("waiting".into(),"failed".into(),"host_restarted".into(),0,0,"".into()),
        ]);
        host.stop_if_idle()?;
        assert!(next.0.wait()?.success());
    }
    Ok(())
 }
 #[test]
 fn idle_timeout_keeps_unfinished_tasks_until_they_are_settled() -> Result<()> {
    let state=std::env::temp_dir().join(format!("maid-timeout-pending-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state)?;
    let mut process=fixture(&state,false);
    let host=ready(&state);
    let db=rusqlite::Connection::open(state.join("window-tasks.sqlite3"))?;
    db.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,status) VALUES('pending-timeout','a','b','demo',0,'sent')",[])?;
    drop(host);
    thread::sleep(Duration::from_millis(900));
    assert!(process.try_wait()?.is_none());
    db.execute("UPDATE tasks SET status='done' WHERE task_id='pending-timeout'",[])?;
    let deadline=Instant::now()+Duration::from_secs(3);
    loop{if let Some(status)=process.try_wait()?{assert!(status.success());break}
        assert!(Instant::now()<deadline,"idle host did not exit after task settlement");
        thread::sleep(Duration::from_millis(25));}
    Ok(())
 }
 #[test] fn skew_keeps_live_child_then_upgrades_empty_host(){
    let state=std::env::temp_dir().join(format!("maid-skew-test-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state).unwrap();let mut old=legacy_protocol_fixture(&state);
    let admin=ready(&state);let info=admin.rpc(json!({"op":"create","kind":"shell","secretary":false,"cwd":state,"rows":16,"cols":60})).unwrap();
    let view=Host::connect_with(&state,|_|panic!("must retain live host")).unwrap();
    assert!(view.warning().unwrap().contains("switch only after"));
    assert_eq!(view.upgrade_blockers().unwrap().get(info["id"].as_str().unwrap()),Some(&UpgradeBlocker::LegacyHostNoCheckpoint));
    assert!(view.create(&state,"shell",false,16,60).is_err());assert_eq!(view.list().unwrap().len(),1);
    assert!(Host::upgrade_connections(&state, |p| Host::connect_with(p, |_| panic!("must retain live host"))).unwrap().is_none());
    view.close(info["id"].as_str().unwrap()).unwrap();
    assert!(view.upgrade_blockers().unwrap().is_empty());
    let mut replacement=None;
    let (reader, upgraded)=Host::upgrade_connections(&state,|path|Host::connect_with(path,|p|{
        assert!(replacement.is_none());replacement=Some(fixture(p,false));Ok(())
    })).unwrap().unwrap();
    assert!(old.wait().unwrap().success());
    assert!(view.list().is_err());assert!(admin.list().is_err());
    assert!(upgraded.warning().is_none());assert!(reader.list().unwrap().is_empty());
    let next=upgraded.create(&state,"shell",false,16,60).unwrap();
    assert_eq!(reader.list().unwrap()[0].id,next.id);
    upgraded.close(&next.id).unwrap();
    upgraded.stop_if_idle().unwrap();assert!(replacement.unwrap().wait().unwrap().success());
 }
 #[test] fn idle_host_exits_only_after_last_session_and_frontend(){
    let state=std::env::temp_dir().join(format!("maid-idle-test-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state).unwrap();let mut child=fixture(&state,false);let h=ready(&state);
    thread::sleep(Duration::from_millis(900));assert!(child.try_wait().unwrap().is_none());
    let session=h.create(&state,"shell",false,16,60).unwrap();drop(h);
    thread::sleep(Duration::from_millis(900));let h=ready(&state);assert_eq!(h.list().unwrap()[0].id,session.id);
    h.close(&session.id).unwrap();drop(h);
    let deadline=std::time::Instant::now()+Duration::from_secs(4);
    loop{if let Some(exit)=child.try_wait().unwrap(){assert!(exit.success());break}
       assert!(std::time::Instant::now()<deadline);thread::sleep(Duration::from_millis(20));}
 }
 #[test]
 fn read_only_resize_preserves_the_input_lease_and_releases_geometry_on_detach() -> Result<()> {
    struct Guard(std::process::Child);
    impl Drop for Guard{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
    let dir=std::env::temp_dir();
    let state=dir.join(format!("maid-view-size-{}",std::process::id()));
    std::fs::create_dir_all(&state)?;
    let mut server=Guard(fixture(&state,false));
    let view=ready(&state);
    let other=ready(&state);
    assert!(view.view_resize);
    let session=view.create(&dir,"shell",false,12,46)?;
    let id=&session.id;
    let size=|host:&Host|->Result<_>{let s=host.snapshot(id,0)?;Ok((s.rows,s.cols))};
    assert!(view.fit_view(id,30,120)?);
    assert_eq!(size(&view)?,(30,120));
    assert!(view.input(id,b"x").is_err());
    assert!(view.fit_view(id,17,42)?);
    assert_eq!(size(&view)?,(30,120),"read-only fit never shrinks the child");
    assert!(!other.fit_view(id,36,140)?);
    assert!(other.fit_view_for_focus(id,36,140,true)?);
    view.release_view(id)?; // delayed blur must not release the new owner
    assert!(!view.fit_view(id,40,160)?);
    assert!(view.fit_view_for_focus(id,40,160,true)?);
    assert_eq!(size(&view)?,(40,160));
    other.acquire(id)?;
    assert!(!view.fit_view_for_focus(id,45,180,true)?);
    assert!(!view.fit_view(id,35,130)?);
    assert!(other.fit_view(id,17,70)?,"the input owner overrides the view owner");
    assert_eq!(size(&view)?,(17,70));
    other.release(id)?;
    assert!(!view.fit_view(id,30,120)?);
    other.release_view(id)?;
    assert!(view.fit_view(id,30,120)?);
    drop(view);
    let until=std::time::Instant::now()+Duration::from_secs(2);
    while !other.fit_view(id,36,140)? {
        ensure!(std::time::Instant::now()<until,"geometry was not released on detach");
        thread::sleep(Duration::from_millis(15));
    }
    assert_eq!(size(&other)?,(36,140));
    other.close(id)?;
    other.stop_if_idle()?;
    assert!(server.0.wait()?.success());
    Ok(())
 }
 #[test] fn shared_host_reconnect_lease_history_and_secretary(){
 let state=std::env::temp_dir().join(format!("maid-host-contract-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
 std::fs::create_dir_all(&state).unwrap();let dir=std::env::temp_dir();
 struct Guard(std::process::Child);impl Drop for Guard{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
 let mut server=Guard(std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact","host::tests::serve_fixture","--nocapture"]).env("MAID_TEST_PIPE_STATE",&state).spawn().unwrap());
 let endpoint=pipe::name(&state).unwrap();
 let open=||{let start=std::time::Instant::now();loop{match pipe::Client::open(&endpoint){Ok(f)=>break Host::negotiated(f).unwrap(),Err(e)=>{assert!(start.elapsed()<Duration::from_secs(6),"Host connect failed: {e}");thread::sleep(Duration::from_millis(10));}}}};
 let a=open();
 for request in [json!({"op":"create"}), json!({"op":"hello","protocol":999})] {
    let mut f=pipe::open(&endpoint).unwrap();send(&mut f,&request).unwrap();
    assert!(read_frame(&mut f).unwrap()["error"].is_string());
 }
 assert!(a.list().unwrap().is_empty());
 let b=open();let i=a.create(&dir,"shell",true,14,64).unwrap();
 assert_eq!(b.create(&dir,"shell",true,14,64).unwrap().id,i.id);assert_eq!(b.list().unwrap().len(),1);
 assert!(a.input(&i.id,b"x").is_err());a.acquire(&i.id).unwrap();assert!(b.acquire(&i.id).is_err());assert!(b.resize(&i.id,5,30).is_err());assert!(b.stop_if_idle().is_err());
 a.input(&i.id,b"for /l %i in (1,1,22) do @echo HISTORY-%i\r").unwrap();
 let until=std::time::Instant::now()+Duration::from_secs(5);loop{let snap=b.snapshot(&i.id,0).unwrap();if String::from_utf8_lossy(&snap.data).contains("HISTORY-22"){break;}assert!(std::time::Instant::now()<until);thread::sleep(Duration::from_millis(20));}
 let prev=b.snapshot(&i.id,10).unwrap();assert!(prev.scroll>0);let text=String::from_utf8_lossy(&prev.data);assert!(text.contains("HISTORY-"),"{text}");
 drop(a);let until=std::time::Instant::now()+Duration::from_secs(2);while b.acquire(&i.id).is_err(){assert!(std::time::Instant::now()<until);thread::yield_now();}
 b.release(&i.id).unwrap();drop(b);let c=open();assert_eq!(c.list().unwrap()[0].id,i.id);
 c.acquire(&i.id).unwrap();c.input(&i.id,b"exit\r").unwrap();
 let until=std::time::Instant::now()+Duration::from_secs(5);while c.list().unwrap()[0].alive{assert!(std::time::Instant::now()<until);thread::sleep(Duration::from_millis(10));}
 c.release(&i.id).unwrap();
 let live=c.create(&dir,"shell",false,14,64).unwrap();let observer=open();
 c.acquire(&live.id).unwrap();assert!(observer.close(&live.id).is_err());
 assert!(observer.list().unwrap().iter().any(|entry|entry.id==live.id&&entry.alive));
 c.close(&live.id).unwrap();assert!(c.input(&live.id,b"x").is_err());assert!(observer.snapshot(&live.id,0).is_err());
 assert!(observer.list().unwrap().iter().all(|entry|entry.id!=live.id));
 let until=Instant::now()+Duration::from_secs(3);
 while !c.retire_if_safe(&dir,&c.list().unwrap()).unwrap(){
    assert!(Instant::now()<until,"Exited Shell process tree was not released");
    thread::sleep(Duration::from_millis(30));
 }
 assert!(server.0.wait().unwrap().success());
 }

#[test]
fn registry_after_forced_host_exit_two_frontends()->Result<()>{
    struct Guard(std::process::Child);
    impl Drop for Guard{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
    let state=std::env::temp_dir().join(format!("maid-kill-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state)?;
    let mut child=Guard(fixture(&state,false));
    let first=ready(&state);
    let info=first.create(&state,"shell",false,24,80)?;
    child.0.kill()?;
    child.0.wait()?;
    drop(first);
    let roles=state.join("test-roles.sqlite3");
    let fields=["Planner".into(),"Review".into(),"Pending".into()];
    crate::ledger::edit_fields(&roles,&info.id,&Default::default(),&fields)?;
    for _ in 0..9 {
        let mut next=Guard(fixture(&state,false));
        let view=ready(&state);
        let rows=view.list()?;
        ensure!(rows.len()==1 && rows[0].id==info.id && !rows[0].alive,"Lost registry");
        ensure!(crate::ledger::snapshot(&roles,&info.id)?==fields,"Lost roles");
        next.0.kill()?;
        next.0.wait()?;
    }
    let _second=Guard(fixture(&state,false));
    let a=ready(&state);
    let b=ready(&state);
    let rows=a.list()?;
    assert_eq!(rows.len(),1);
    assert!(!rows[0].alive);
    assert_eq!(rows[0].id,info.id);
    // Release both independent pipe clients together, not after the first RPC returns.
    let gate=std::sync::Barrier::new(2);
    let (a,b,left,right)=thread::scope(|scope|{
        let start=&gate;
        let id=&info.id;
        let peer=scope.spawn(move ||{
            start.wait();
            let result=b.restart_client(id);
            (b,result)
        });
        gate.wait();
        let left=a.restart_client(id);
        let (b,right)=peer.join().unwrap();
        (a,b,left,right)
    });
    let rejected=match (left,right){
        (Ok(()),Err(e))|(Err(e),Ok(()))=>e,
        results=>bail!("Expected exactly one restart: {results:?}"),
    };
    ensure!(rejected.to_string().contains("Exit the client first"),"Unexpected rejection: {rejected}");
    ensure!(crate::ledger::snapshot(&roles,&info.id)?==fields,"Roles changed during restart");
    assert_eq!(b.list()?.iter().filter(|w|w.alive).count(),1);
    a.close(&info.id)?;
    assert!(b.list()?.is_empty());
    Ok(())
}

 #[test]
 #[ignore="requires AGY, an isolated trusted folder and one authorized test prompt"]
 fn isolated_secretary_agy_identity()->Result<()>{
    agy_identity_fixture(false).map(drop)
 }
 #[test]
 #[ignore="requires AGY, an isolated trusted folder and two authorized test prompts"]
 fn isolated_secretary_agy_roundtrip()->Result<()>{
    agy_identity_fixture(true).map(drop)
 }
 fn check_agy_setup(screen:&vt100::Screen,stage:&str)->Result<()> {
    if let Some(hint @ ("project_trust"|"agy_eligibility_failed"|"agy_theme_setup"|"agy_data_consent"))=target_hint("agy",screen){
        anyhow::bail!("AGY blocked during {stage}: {hint}");
    }
    Ok(())
 }
 #[test]
 fn agy_restore_reports_gate_without_transcript(){
    let mut p=vt100::Parser::new(32,96,0);
    assert!(check_agy_setup(p.screen(),"restore").is_ok());
    p.process(b"private text\r\nError: Eligibility check failed\r\n>\r\n? for shortcuts");
    assert_eq!(check_agy_setup(p.screen(),"restore").unwrap_err().to_string(),
        "AGY blocked during restore: agy_eligibility_failed");
 }
 fn agy_identity_fixture(interactive:bool)->Result<(std::path::PathBuf,crate::history::Key)>{
    let dir=fresh_agy_workspace(Path::new(&std::env::var("MAID_AGY_TEST_DIR")?))?;
    let prompt="Join MAID_ID and OK with an underscore. Reply with only the result. No tools or files.";
    let wait_reply=|session:&Session,marker:&str|->Result<()>{
        let deadline=Instant::now()+Duration::from_secs(60);
        loop{
            {
                let p=session.parser.lock().unwrap();
                let screen=p.screen();
                let hint=target_hint("agy",screen);
                let activity=activity_label("agy",screen);
                check_agy_setup(screen,marker)?;
                if screen.contents().contains(marker) && empty_dispatch_prompt("agy",screen)
                    && !client_blocks_submission("agy",screen){return Ok(())}
                ensure!(session.alive() && Instant::now()<deadline,"AGY did not finish {marker}: {hint:?}, {activity}");
            }
            thread::sleep(Duration::from_millis(250));
        }
    };
    let args=crate::adapters::secretary_args("agy",Some(prompt));
    let s=Session::spawn_with_args(&dir,"agy",36,120,Some(true),&[],&args)?;
    let until=Instant::now()+Duration::from_secs(36);
    loop {
        let result=crate::history::discover_owned(&dir,&s,"agy");
        if let Ok(key)=&result{
            crate::history::verify_saved_identity(key,&dir)?;
            let (flag,arg)=key.launch_args(&dir)?;
            if interactive{
                wait_reply(&s,"MAID_ID_OK").context("initial AGY response")?;
            }
            drop(s);
            let mut resume=crate::adapters::secretary_args("agy",None);
            resume.extend([flag,arg.as_str()]);
            let deadline=Instant::now()+Duration::from_secs(15);
            while crate::history::validate(key,&dir).is_err(){
                ensure!(Instant::now()<deadline,"AGY writer still present");
                thread::sleep(Duration::from_millis(300));
            }
            let reopened=Session::spawn_with_args(&dir,"agy",36,120,Some(true),&[],&resume)?;
            let deadline=Instant::now()+Duration::from_secs(15);
            loop {
                check_agy_setup(reopened.parser.lock().unwrap().screen(),"history reclaim")?;
                if let Ok(again)=crate::history::discover_owned(&dir,&reopened,"agy"){
                    ensure!(again.id==key.id,"AGY restored a different conversation");
                    if interactive{
                        wait_reply(&reopened,"MAID_ID_OK").context("restored AGY transcript")?;
                        let sent=reopened.prompt("agy","Join RESUMED and OK with an underscore. Reply only with the result. No tools or files.")?
                            .recv_timeout(Duration::from_secs(5))?;
                        ensure!(matches!(sent,crate::session::Submission::Submitted),"AGY submission blocked");
                        wait_reply(&reopened,"RESUMED_OK")?;
                        ensure!(crate::history::discover_owned(&dir,&reopened,"agy")?.id==key.id,"AGY switched identity after input");
                    }
                    return Ok((dir,key.clone()))
                }
                ensure!(reopened.alive() && Instant::now()<deadline,"AGY did not reclaim original history");
                thread::sleep(Duration::from_millis(300));
            }
        }
        let p=s.parser.lock().unwrap();
        let hint=target_hint("agy",p.screen());
        check_agy_setup(p.screen(),"history discovery")?;
        ensure!(s.alive() && Instant::now()<until,
            "AGY state {:?}, activity {}, binding: {:?}",hint,activity_label("agy",p.screen()),result.err());
        drop(p);
        thread::sleep(Duration::from_millis(500));
    }
 }
