    use super::*;
    use crate::history::{Key,Client};

    fn fixture(name:&str)->Result<(Hub,Value,Value)>{
        fixture_with_roles(name,true)
    }
    fn fixture_with_roles(name:&str,assigned:bool)->Result<(Hub,Value,Value)>{
        let nonce=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
        let dir=std::env::temp_dir().join(format!("bridge-{name}-{}-{nonce}",std::process::id()));
        std::fs::create_dir(&dir)?;
        std::fs::create_dir_all(dir.join("state"))?;
        let db=Connection::open_in_memory()?;
        init_task_ledger(&db)?;
        let mut h=Hub{db:Some(db),state:dir.join("state").display().to_string(),..Default::default()};
        let mut ids=vec![];
        for (name,client) in [("lead",Client::Agy),("draw",Client::Codex)]{
            let row=h.op(1,json!({"op":"create","kind":"shell","cwd":dir,"rows":12,"cols":80}))?;
            let id=row["id"].as_str().unwrap();
            let e=h.entries.get_mut(id).unwrap();
            e.info.kind=client.kind().into();
            e.history=Some(Key{client,id:name.into(),log:None});
            e.grant=None;
            if assigned {
                crate::ledger::edit_fields(&dir.join("roles.sqlite3"),id,&Default::default(),&[name.into(),String::new(),String::new()])?;
            }
            ids.push(identity(h.db()?,&h.entries[id])?);
        }
        // Wait for the actual shell prompt before injecting synthetic client frames.
        // Keep the reader, dispatch preflight and writer on the same parser.
        #[cfg(windows)]
        {
            let draw=ids[1]["session_id"].as_str().unwrap();
            let session=&h.entries[draw].session;
            let deadline=std::time::Instant::now()+Duration::from_secs(8);
            loop {
                let screen=session.parser.lock().unwrap().screen().contents();
                if screen.contains("MAID local shell ready.") && screen.trim_end().ends_with('>'){break}
                ensure!(std::time::Instant::now()<deadline,"Fixture shell prompt not ready");
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        Ok((h,ids[0].clone(),ids[1].clone()))
    }
    fn call(h:&mut Hub,who:&Value,req:Value)->Result<Value>{
        let token=&h.entries[who["session_id"].as_str().unwrap()].token;
        let envelope=json!({"op":"bridge","token":token,"request":req});
        h.op(1,envelope)
    }
    #[test]
    fn secretary_policy_requires_host_designation()->Result<()> {
        let (mut h,_,codex)=fixture_with_roles("secretary-policy",false)?;
        call(&mut h,&codex,json!({"op":"set_role","role":"Secretary"}))?;
        assert!(call(&mut h,&codex,json!({"op":"window_context"}))?.get("secretary_policy").is_none());
        h.entries.get_mut(codex["session_id"].as_str().unwrap()).unwrap().info.secretary=true;
        let row=call(&mut h,&codex,json!({"op":"window_context"}))?;
        assert_eq!(row["secretary_policy"],json!({"configured_launch_flags":["--sandbox","read-only"],
            "write_scope":"secretary_workspace_only","client_isolation_verified":false}));
        Ok(())
    }
    #[test]
    fn secretary_contact_diagnosis_is_read_only()->Result<()> {
        let (mut h,a,b)=fixture("contact-diagnosis")?;
        let request=json!({"op":"workspace_status","progress":true});
        assert!(call(&mut h,&a,request.clone()).is_err());
        h.entries.get_mut(a["session_id"].as_str().unwrap()).unwrap().info.secretary=true;
        let path=Path::new(&h.state).join("message-contacts.json");
        let mut inspect=||call(&mut h,&a,request.clone()).map(|s|s["message_contacts"].clone());
        assert_eq!(inspect()?["state"],"missing");
        assert!(!path.exists());
        std::fs::write(&path,b"bad")?;
        assert_eq!(inspect()?["state"],"invalid");
        let pair=json!([a["session_id"],b["session_id"]]);
        let data=json!([pair,["old","stale"]]).to_string();
        std::fs::write(&path,&data)?;
        assert_eq!(inspect()?,json!({"state":"loaded","live_pairs":[pair]}));
        assert_eq!(std::fs::read_to_string(path)?,data);
        Ok(())
    }
    #[test]
    fn secretary_progress_uses_one_screen_frame()->Result<()> {
        let (mut h,agy,codex)=fixture("screen-frame")?;
        h.entries.get_mut(codex["session_id"].as_str().unwrap()).unwrap().info.secretary=true;
        let id=agy["session_id"].as_str().unwrap();
        let entry=h.entries.get_mut(id).unwrap();
        entry.info.policy=Policy::Automatic;
        let parser=entry.session.parser.clone();
        let mut frame=parser.lock().unwrap();
        frame.process(b"\x1b[2J\x1b[HWelcome to Antigravity CLI!\r\nChoose your color scheme:\r\nterminal");
        let mut check=|activity:&str,reason:&str|->Result<()>{
            let status=call(&mut h,&codex,json!({"op":"workspace_status","progress":true}))?;
            let row=status["windows"].as_array().unwrap().iter().find(|w|w["progress"]["window"]==id).unwrap();
            assert_eq!(row["activity"],activity);
            assert_eq!(row["progress"]["message_blocker"],reason);
            Ok(())
        };
        check("Unknown","refreshing_screen")?;
        drop(frame);
        check("Needs input","agy_theme_setup")
    }
    #[test]
    #[ignore = "requires AWO_ROOT and AWO_PYTHON"]
    fn awo_two_round_contract() -> Result<()> {
        run_awo_contract(false,None)
    }
    #[test]
    #[ignore = "requires AWO_ROOT, AWO_PYTHON and an offline AWO_TEST_PLAN"]
    fn awo_figure_caption_contract() -> Result<()> {
        run_awo_contract(true,None)
    }
    #[test]
    #[ignore = "requires AWO_ROOT and AWO_PYTHON with serve-plans support"]
    fn awo_scheduler_contract() -> Result<()> {
        run_awo_contract(true,Some("--scheduler"))
    }
    #[test]
    #[ignore = "requires isolated AWO checkout and 45s of real scheduler polling"]
    fn awo_continuous_scheduler_contract() -> Result<()> {
        run_awo_contract(true,Some("--continuous"))
    }
    #[test]
    #[ignore = "requires AWO_ROOT and AWO_PYTHON with serve-plans support"]
    fn awo_service_restart_contract() -> Result<()> {
        run_awo_contract(true,Some("--recovery"))
    }
    #[test]
    #[ignore = "requires offline AWO scheduler and installed Codex on Windows; restart during review"]
    fn awo_pending_review_restart_contract() -> Result<()> {
        run_awo_contract(true,Some("--pending-review-restart"))
    }
    #[test]
    #[ignore = "requires AWO_ROOT and AWO_PYTHON with serve-plans support"]
    fn awo_lost_enqueue_ack_contract() -> Result<()> {
        run_awo_contract(true,Some("--lost-ack"))
    }
    #[test]
    #[ignore = "requires offline AWO scheduler; restart after each committed review"]
    fn awo_restart_after_review_contract() -> Result<()> {
        run_awo_contract(true,Some("--restart-review"))
    }
    #[test]
    #[ignore = "requires offline AWO scheduler; interrupts three notice acknowledgements"]
    fn awo_lost_notice_ack_contract() -> Result<()> {
        run_awo_contract(true,Some("--lost-notice"))
    }
    #[test]
    #[ignore = "requires AWO_ROOT and AWO_PYTHON with serve-plans support"]
    fn awo_restart_before_receipt_contract() -> Result<()> {
        run_awo_contract(true,Some("--before-receipt"))
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "requires installed Codex, offline AWO checkout and loopback provider"]
    fn awo_codex_continuous_contract() -> Result<()> {
        run_awo_contract(true,Some("--codex"))
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires installed Codex, offline AWO checkout and loopback provider"]
    fn awo_codex_scheduler_restart_contract() -> Result<()> {
        run_awo_contract(true,Some("--codex-restart"))
    }

    // Use the production JSON-RPC handler with an isolated in-memory host transport.
    fn mcp_report(h:&mut Hub,who:&Value,q:&Value)->Result<Value>{
        let mut args=q["report"].clone();
        ensure!(args["checks"].is_string(),"MCP checks must be text");
        args["delivery"]=q["delivery"].clone();
        let input=format!("{}\n",json!({"jsonrpc":"2.0","id":17,"method":"tools/call",
            "params":{"name":"awo_report","arguments":args}}));
        let mut output=Vec::new();
        crate::receipt_tool::protocol(input.as_bytes(),&mut output,|request|{
            assert_eq!(&request,q);
            call(h,who,request)
        },|_,_|panic!("AWO report routed as ordinary reply"))?;
        let response:Value=serde_json::from_slice(&output)?;
        assert_eq!(response["id"],17);
        let result=&response["result"];
        let text=result["content"][0]["text"].as_str().context("Missing MCP result")?;
        ensure!(result["isError"]==false,"MCP report rejected: {text}");
        Ok(serde_json::from_str(text)?)
    }

    #[test]
    fn mcp_report_requires_assigned_window_and_immutable_receipt()->Result<()> {
        let (mut h,lead,draw)=fixture("mcp-report")?;
        let row=call(&mut h,&lead,request(&lead,&draw))?;
        let id=field(&row,"id")?;
        let mut q=json!({"op":"report","delivery":id,"report":{"summary":"10 ms",
            "paths":["figure.svg"],"checks":"unit checked","issues":[]}});
        assert!(mcp_report(&mut h,&draw,&q).unwrap_err().to_string().contains("Not awaiting report"));
        h.db()?.execute("UPDATE tasks SET status='sent' WHERE task_id=?",[id])?;
        assert!(mcp_report(&mut h,&lead,&q).is_err());
        let ack=mcp_report(&mut h,&draw,&q)?;
        assert_eq!(ack,mcp_report(&mut h,&draw,&q)?);
        let original=q["report"].clone();
        q["report"]["summary"]=json!("changed");
        assert!(mcp_report(&mut h,&draw,&q).unwrap_err().to_string().contains("Conflicting report"));
        let saved=call(&mut h,&lead,json!({"op":"lookup","key":"digest"}))?;
        assert_eq!(saved["report"],original);
        assert_eq!(saved["seq"],ack["seq"]);
        assert_eq!(saved["status"],"done");
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires local Claude CLI and MAID_TEST_PYTHON"]
    fn claude_reply_offline()->Result<()> {
        let (mut h,a,b)=fixture("claude-reply")?;
        let dst=field(&b,"session_id")?;
        let entry=h.entries.get_mut(dst).unwrap();
        entry.info.kind="claude".into();
        entry.history=None;
        let token=entry.token.clone();
        h.op(1,json!({"op":"receive-stop","id":dst}))?;
        let task=h.op(1,json!({"op":"queue","from":a["session_id"],"to":dst,"body":"fixture"}))?;
        let task=task.as_str().unwrap();
        assert_eq!(h.db()?.execute("UPDATE tasks SET status='sent',mode='task' WHERE task_id=?",[task])?,1);
        let dir=Path::new(&h.state).join("claude");
        std::fs::create_dir(&dir)?;
        let mut child=std::process::Command::new(std::env::var("MAID_TEST_PYTHON")?)
            .args(["-I","-B","tests/claude_reply.py"]).arg(&dir).arg(task).spawn()?;
        let start=std::time::Instant::now();
        let calls=std::cell::Cell::new(0);
        loop {
            if let Some(status)=child.try_wait()? {
                assert!(status.success());
                break
            }
            let hub=std::cell::RefCell::new(&mut h);
            let result=relay_with_reply(&dir,|_|bail!("Unexpected bridge call"),|id,msg|{
                calls.set(calls.get()+1);
                hub.borrow_mut().op(1,json!({"op":"reply","task":id,"summary":msg,"token":token}))?;
                Ok(())
            });
            if result.is_err() || start.elapsed().as_secs()>45 {
                let _=child.kill();
                let _=child.wait();
                result?;
                bail!("Claude fixture timeout")
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert_eq!(calls.get(),1);
        assert_eq!(h.db()?.query_row("SELECT count(*) FROM tasks WHERE task_id=? AND status='done' AND reply_summary='回执 ‘验证’'",[task],|r|r.get::<_,i64>(0))?,1);
        Ok(())
    }

    fn relay_mcp(dir:&Path,submit:impl FnMut(Value)->Result<Value>)->Result<()> {
        relay_with_reply(dir,submit,|_,_|bail!("Unexpected reply"))
    }
    fn relay_with_reply(dir:&Path,mut submit:impl FnMut(Value)->Result<Value>,reply:impl Fn(&str,&str)->Result<()>)->Result<()> {
        let request=dir.join("request");
        if !request.try_exists()? {return Ok(())}
        let data=std::fs::read(&request)?;
        std::fs::remove_file(request)?;
        let mut output=Vec::new();
        crate::receipt_tool::protocol(&data[..],&mut output,&mut submit,reply)?;
        let temp=dir.join("response.tmp");
        std::fs::write(&temp,output)?;
        std::fs::rename(temp,dir.join("response"))?;
        Ok(())
    }

    #[cfg(windows)]
    fn supervise_contract(child:&mut std::process::Child,limit:Duration)
        ->Result<(std::sync::mpsc::Sender<()>,std::thread::JoinHandle<bool>)> {
        use std::os::windows::io::AsRawHandle;
        use std::io::Write;
        let job=crate::session::job::Job::attach(child.as_raw_handle()).inspect_err(|_|{
            let _=child.kill();
            let _=child.wait();
        })?;
        let (stop,rx)=std::sync::mpsc::channel();
        let watcher=std::thread::spawn(move ||{
            let expired=matches!(rx.recv_timeout(limit),Err(std::sync::mpsc::RecvTimeoutError::Timeout));
            if expired {
                eprintln!("Offline workflow exceeded {limit:?}; stopping its process tree");
            }
            drop(job);
            expired
        });
        child.stdin.as_mut().context("Missing supervisor pipe")?.write_all(b"start\n")?;
        Ok((stop,watcher))
    }

    #[cfg(windows)]
    #[test]
    #[ignore="requires MAID_TEST_PYTHON; local sleeping processes only"]
    fn offline_supervisor_releases_descendants()->Result<()> {
        use std::process::{Command,Stdio};
        use std::io::{BufRead,BufReader};
        for cancel in [true,false] {
            let mut child=Command::new(std::env::var("MAID_TEST_PYTHON")?)
                .args(["-I","-B","-c",r#"
import subprocess, sys, time
if input() != 'start': sys.exit(2)
p = subprocess.Popen([sys.executable, '-I', '-c', 'import time; time.sleep(10)'], stdout=sys.stdout)
print('ready', flush=True)
time.sleep(10)
"#]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
            let start=Instant::now();
            let (stop,watcher)=supervise_contract(&mut child,Duration::from_secs(if cancel {8}else{2}))?;
            let mut lines=BufReader::new(child.stdout.take().unwrap()).lines();
            assert_eq!(lines.next().context("Missing worker")??,"ready");
            if cancel {drop(stop);}
            // The grandchild holds a duplicate of stdout. EOF requires both exits.
            assert!(lines.next().is_none());
            child.wait()?;
            assert_eq!(watcher.join().unwrap(),!cancel);
            assert!(start.elapsed()<Duration::from_secs(6));
        }
        Ok(())
    }

    fn run_awo_contract(plan:bool,service:Option<&str>) -> Result<()> {
        use std::io::{BufRead, BufReader, Write};
        use std::process::{Command, Stdio};
        let awaiting=service==Some("--before-receipt");
        let pending_review=service==Some("--pending-review-restart");
        let recovery=awaiting || matches!(service,Some("--recovery"|"--lost-ack"));
        let (mut h, lead, draw) = fixture(if service==Some("--lost-ack") {"awo-lost-ack"} else if recovery {"awo-recovery"} else if service.is_some() {"awo-scheduler"} else if plan {"awo-plan"} else {"awo-rounds"})?;
        let real_draw=matches!(service,Some("--codex"|"--codex-restart"));
        let relay=Path::new(&h.state).join("relay");
        let (reports,rx)=std::sync::mpsc::channel::<Value>();
        let mut reported=std::collections::HashSet::new();
        let mut history=None::<std::path::PathBuf>;
        #[cfg(windows)]
        let (lead,draw)=if real_draw {
            let base=Path::new(&h.state).join("offline");
            let (home,project,key)=super::super::tests::upgrade_history(&base,true,false)?;
            let port=super::super::tests::offline_codex_server(Duration::from_secs(120),None,Some(rx))?;
            std::fs::create_dir(&relay)?;
            let config=home.join("config.toml");
            let original=std::fs::read_to_string(&config)?.replace("127.0.0.1:1/", &format!("127.0.0.1:{port}/"));
            let python=std::env::var("AWO_PYTHON")?;
            let script=Path::new("tests/awo_stdio.py").canonicalize()?;
            std::fs::write(&config,format!("model_reasoning_effort = \"high\"\n{original}\n[mcp_servers.maid_receipts]\ncommand={}\nargs={}\nenabled_tools=[\"awo_report\"]\n[mcp_servers.maid_receipts.tools.awo_report]\napproval_mode=\"approve\"\n",
                json!(python),json!(["-I","-B",script,relay])))?;
            let src=lead["session_id"].as_str().unwrap();
            let dst=draw["session_id"].as_str().unwrap();
            h.entries.get_mut(src).unwrap().info.cwd=project.display().to_string();
            let entry=h.entries.get_mut(dst).unwrap();
            entry.session=crate::session::Session::spawn_with_args(&project,"codex",36,210,Some(true),
                &[("CODEX_HOME",&home.to_string_lossy()),("CODEX_CI","1"),
                  ("MAID_FIXTURE_API_KEY","test-fixture")],&["resume","-c","model_reasoning_effort=\"high\"",&key.id])?;
            history=Some(home.join("sessions").join(key.log.as_ref().unwrap()));
            entry.info.cwd=project.display().to_string();
            entry.history=Some(key);
            entry.info.policy=Policy::Automatic;
            let deadline=Instant::now()+Duration::from_secs(18);
            loop {
                relay_mcp(&relay,|_|bail!("Unexpected call during initialization"))?;
                let parser=entry.session.parser.lock().unwrap();
                if parser.screen().contents().contains("Synthetic history marker")
                    && empty_dispatch_prompt("codex",parser.screen())
                    && gate::observe("codex",parser.screen())["reasoning"]=="high"{break}
                ensure!(entry.session.alive() && Instant::now()<deadline,"Codex not ready: {:?}",
                    visible_prompt_lines(parser.screen(),6));
                drop(parser);
                thread::sleep(Duration::from_millis(80));
            }
            h.op(1,json!({"op":"receive-grant","id":dst,"count":3,"minutes":5}))?;
            (identity(h.db()?,&h.entries[src])?,identity(h.db()?,&h.entries[dst])?)
        } else {(lead,draw)};
        let mut deliveries=Vec::<(String,Value)>::new();
        let root = Path::new(lead["launch_cwd"].as_str().unwrap());
        let ledger=Path::new(&h.state).join("window-tasks.sqlite3");
        let saved_reports=|db:&Connection|->Result<Vec<(i64,String,String)>>{
            let mut stmt=db.prepare("SELECT seq,delivery,report FROM bridge_reports ORDER BY seq")?;
            let rows=stmt.query_map([],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
            Ok(rows.collect::<rusqlite::Result<_>>()?)
        };
        let reopen=||->Result<Connection>{
            let db=Connection::open(&ledger)?;
            start_task_ledger(&db)?;
            Ok(db)
        };
        if recovery || pending_review {
            ensure!(!ledger.exists(),"Expected fresh test ledger");
            h.db=Some(reopen()?);
        }
        crate::ledger::edit_fields(&Path::new(&h.state).parent().unwrap().join("roles.sqlite3"), lead["session_id"].as_str().unwrap(),
            &["lead".into(), String::new(), String::new()], &["PaperLead".into(), String::new(), String::new()])?;
        let (mut lead,mut draw)=(lead.clone(),draw);
        let mut command=Command::new(std::env::var("AWO_PYTHON")?);
        command
            .args(["-I", "-B", "-X", "utf8", "tests/awo_rounds.py"]);
        #[cfg(windows)]
        command.arg("--guarded");
        command.arg(std::env::var("AWO_ROOT")?).arg(root);
        if let Some(mode)=service {
            command.arg(Path::new(&std::env::var("AWO_ROOT")?).join("examples/maid-plan.json")).arg(mode);
        }else if plan {command.arg(std::env::var("AWO_TEST_PLAN")?);}
        let mut child = command
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        #[cfg(windows)]
        let (stop,watcher)=supervise_contract(&mut child,Duration::from_secs(300))?;
        let mut input = child.stdin.take().unwrap();
        let mut replacement=false;
        for line in BufReader::new(child.stdout.take().unwrap()).lines() {
            let q: Value = serde_json::from_str(&line?)?;
            let lead_id=field(&lead,"session_id")?;
            if replacement {
                ensure!(matches!(q["op"].as_str(),Some("caller"|"agents"|"lookup"|"events")),
                    "Replacement preflight attempted a write");
            }
            if q["op"]=="fixture_secretary_snapshot" {
                let request=json!({"op":"workspace_status","progress":true});
                assert!(call(&mut h,&lead,request.clone()).is_err());
                let dir=root.join("secretary");
                std::fs::create_dir(&dir)?;
                let row=h.op(1,json!({"op":"create","kind":"shell","cwd":dir,"rows":12,"cols":80}))?;
                let id=field(&row,"id")?;
                let e=h.entries.get_mut(id).unwrap();
                e.info.kind="codex".into();
                e.info.secretary=true;
                let snapshot=call(&mut h,&json!({"session_id":id}),request)?;
                writeln!(input,"{snapshot}")?;
                input.flush()?;
                continue
            }
            if (recovery || pending_review) && q["op"]=="fixture_restart" {
                let old=identity(h.db()?,&h.entries[lead_id])?;
                let before=saved_reports(h.db()?)?;
                #[cfg(windows)]
                let interrupted=if recovery {
                    let (id,sent):(String,i64)=h.db()?.query_row(
                        "SELECT task_id,sent_at FROM tasks WHERE mode='awo' AND status IN ('queued','sent')",
                        [],|r|Ok((r.get(0)?,r.get(1)?)))?;
                    assert_eq!(sent>0,awaiting);
                    Some((id,sent))
                } else {None};
                drop(h.db.take());
                #[cfg(windows)]
                super::super::tests::verify_awo_process_restart(Path::new(&h.state),&h.entries[lead_id].token,interrupted)?;
                h.db=Some(reopen()?);
                assert_ne!(old["host_id"],identity(h.db()?,&h.entries[lead_id])?["host_id"]);
                h.pump()?;
                assert_eq!(saved_reports(h.db()?)?,before);
                if pending_review {
                    let (next,a,b)=fixture_with_roles("replacement-preflight",false)?;
                    h.entries=next.entries;
                    let src=field(&a,"session_id")?;
                    let dst=field(&b,"session_id")?;
                    let roles=role_path(&h.state)?;
                    for (id,role) in [(src,"PaperLead"),(dst,"draw")] {
                        assert_eq!(crate::ledger::seed_role(&roles,id,role)?,role);
                        let entry=h.entries.get_mut(id).unwrap();
                        entry.history.as_mut().unwrap().id=format!("fresh-{id}");
                        assert!(entry.grant.is_none());
                    }
                    lead=identity(h.db()?,&h.entries[src])?;
                    draw=identity(h.db()?,&h.entries[dst])?;
                    replacement=true;
                }
                writeln!(input,"true")?;
                input.flush()?;
                continue
            }
            if !real_draw && matches!(q["op"].as_str(),Some("queue_checked"|"agents")){
                h.entries[draw["session_id"].as_str().unwrap()].session.parser.lock().unwrap()
                    .process("\x1b[2J\x1b[H› Ask Codex to do anything\r\ngpt-test high · 90% left".as_bytes());
            }
            let who = if q["op"]=="report" { &draw } else { &lead };
            if matches!(q["op"].as_str(),Some("notify"|"agents")) {
                h.entries[lead_id].session.parser.lock().unwrap()
                    .process("\x1b[2J\x1b[H>\r\n? for shortcuts    auto · Gemini 4 Neon · medium".as_bytes());
            }
            if q["op"]=="notify" && call(&mut h, who, q.clone())?["status"]=="queued" {
                h.op(2,json!({"op":"acquire","id":lead_id}))?;
                let blocked = call(&mut h, who, q.clone())?;
                assert_eq!(blocked["reason"],"input_held");
                h.pump()?;
                assert_eq!(call(&mut h,who,q.clone())?["status"],"queued");
                h.op(2,json!({"op":"release","id":lead_id}))?;
            }
            let wait_turn=real_draw && q["op"]=="fixture_wait_turn";
            let mut reply = if wait_turn {Value::Null}
                else if real_draw && q["op"]=="report" && reported.insert(q["delivery"].clone()) {
                    let mut args=q["report"].clone();
                    args["delivery"]=q["delivery"].clone();
                    reports.send(args)?;
                    let deadline=Instant::now()+Duration::from_secs(15);
                    let mut ack=None;
                    loop {
                        let client=&h.entries[draw["session_id"].as_str().unwrap()].session;
                        ensure!(target_hint("codex",client.parser.lock().unwrap().screen())!=Some("approval_prompt"),
                            "Unattended fixture blocked by approval; no input sent");
                        relay_mcp(&relay,|request|{
                            ensure!(request==q && ack.is_none(),"Unexpected Codex MCP report");
                            let result=call(&mut h,who,request)?;
                            ack=Some(result.clone());
                            Ok(result)
                        })?;
                        if let Some(expected)=ack.as_ref() {
                            let log=std::fs::read_to_string(history.as_ref().unwrap())?;
                            let mut replies=0;
                            let mut outputs=0;
                            let call_id=format!("report_{}",field(&q,"delivery")?);
                            for event in log.lines().filter_map(|s|serde_json::from_str::<Value>(s).ok()) {
                                let p=&event["payload"];
                                if event["type"]=="event_msg" && p["type"]=="agent_message"
                                    && p["message"]=="Offline fixture reply" {replies+=1}
                                if p["type"]=="function_call_output" && p["call_id"]==call_id {
                                    let output=&p["output"];
                                    let text=output.as_str().or_else(||output.as_array()?.last()?["text"].as_str())
                                        .context("Missing report output")?;
                                    ensure!(&serde_json::from_str::<Value>(text)?==expected,"Codex received wrong acknowledgement");
                                    outputs+=1;
                                }
                            }
                            if replies==deliveries.len() {
                                ensure!(outputs==1,"Expected exactly one Codex receipt");
                                break expected.clone()
                            }
                        }
                        if Instant::now()>=deadline {
                            let parser=h.entries[draw["session_id"].as_str().unwrap()].session.parser.lock().unwrap();
                            bail!("Missing Codex MCP report or final reply: ack={} {:?}",ack.is_some(),visible_prompt_lines(parser.screen(),10));
                        }
                        thread::sleep(Duration::from_millis(40));
                    }
                }
                else if real_draw && q["op"]=="report" {mcp_report(&mut h,who,&q)?}
                else {call(&mut h, who, q.clone())?};
            // Simulate terminal acknowledgement only, never send to real clients.
            let notices:i64=h.db()?.query_row("SELECT count(*) FROM bridge WHERE notice=1",[],|r|r.get(0))?;
            // Leave the second reminder queued until the controller records the verdict.
            if real_draw && q["op"]=="queue_checked" {
                deliveries.push((reply["id"].as_str().context("No delivery")?.to_owned(),q["key"].clone()));
            } else if wait_turn {
                let (id,key)=deliveries.last().context("Missing queued turn")?;
                assert_eq!(q["delivery"],*id);
                let deadline=Instant::now()+Duration::from_secs(18);
                loop {
                    h.pump()?;
                    let state=call(&mut h,&lead,json!({"op":"lookup","key":key}))?;
                    if state["status"]=="failed" {
                        let parser=h.entries[draw["session_id"].as_str().unwrap()].session.parser.lock().unwrap();
                        bail!("Offline delivery failed: {} {:?}",state["reason"],visible_prompt_lines(parser.screen(),5));
                    }
                    let log=std::fs::read_to_string(history.as_ref().unwrap())?;
                    let mut inputs=Vec::new();
                    let mut replies=0;
                    for event in log.lines().filter_map(|s|serde_json::from_str::<Value>(s).ok()) {
                        if event["type"]!="event_msg"{continue}
                        let p=&event["payload"];
                        let msg=p["message"].as_str().unwrap_or_default();
                        if p["type"]=="user_message" && msg.contains("AWO task "){inputs.push(msg.to_owned())}
                        if p["type"]=="agent_message" && msg.contains("Offline fixture reply"){replies+=1}
                    }
                    ensure!(inputs.len()<=deliveries.len() && replies<=deliveries.len(),"Duplicate Codex turn");
                    if state["status"]=="sent" && inputs.len()==deliveries.len() && replies+1==inputs.len() {
                        for (msg,(id,_)) in inputs.iter().zip(&deliveries) {
                            ensure!(msg.matches(&format!("delivery={id}")).count()==1,"Wrong Codex delivery");
                            let expected:String=h.db()?.query_row("SELECT body FROM tasks WHERE task_id=?",
                                [id],|r|r.get(0))?;
                            ensure!(msg==&expected,"Codex task text changed in transit");
                            let raw=msg.strip_prefix("AWO task ")
                                .and_then(|s|s.rsplit_once(" [Submit via maid_receipts awo_report tool."))
                                .context("Missing packet in Codex history")?.0;
                            reply=serde_json::from_str(raw)?;
                        }
                        break
                    }
                    ensure!(Instant::now()<deadline,"Codex delivery timeout: {} {} inputs={} replies={}",state["status"],state["reason"],inputs.len(),replies);
                    std::thread::sleep(std::time::Duration::from_millis(80));
                }
            } else if (!recovery || awaiting) && (q["op"]=="queue_checked" || (q["op"]=="notify" && notices!=2)) && reply["status"]=="queued" {
                let notice = q["op"]=="notify";
                let key = if notice { &q["event"] } else { &q["key"] };
                let id: String = h.db()?.query_row(
                    "SELECT delivery FROM bridge WHERE external_key=? AND notice=?",
                    params![key.as_str().unwrap(), notice], |r|r.get(0))?;
                let dst = if notice { &lead } else { &draw };
                h.db()?.execute("UPDATE tasks SET delivery_started=1 WHERE task_id=?", [&id])?;
                let (tx, ack) = std::sync::mpsc::channel();
                h.entries.get_mut(dst["session_id"].as_str().unwrap()).unwrap().delivery =
                    Some(TrackedDelivery { task:id, ack, result:None });
                tx.send(Submission::Submitted).unwrap();
                h.pump()?;
            }
            writeln!(input, "{reply}")?;
            input.flush()?;
        }
        drop(input);
        let status=child.wait()?;
        #[cfg(windows)]
        {
            drop(stop);
            ensure!(!watcher.join().map_err(|_|anyhow::anyhow!("Supervisor failed"))?,
                "AWO workflow timed out");
        }
        ensure!(status.success(), "AWO workflow failed");
        if pending_review {
            let db=h.db()?;
            assert_eq!(saved_reports(db)?.len(),2);
            assert_eq!(db.query_row("SELECT count(*) FROM tasks WHERE mode='notice' AND status='done'",[],|r|r.get::<_,i64>(0))?,1);
            assert_eq!(db.query_row("SELECT count(*) FROM tasks",[],|r|r.get::<_,i64>(0))?,4);
            assert_eq!(db.query_row("SELECT count(*) FROM bridge_reports JOIN tasks ON delivery=task_id
                WHERE mode='awo' AND status='done' AND seq IN (1,2)",[],|r|r.get::<_,i64>(0))?,2);
            assert_eq!(db.query_row("SELECT count(*) FROM tasks WHERE mode='notice' AND status='failed'
                AND failure_reason='host_restarted' AND sent_at=0",[],|r|r.get::<_,i64>(0))?,1);
            return Ok(())
        }
        if real_draw {assert_eq!(deliveries.len(),3);assert_eq!(reported.len(),3)}
        if recovery {
            assert_eq!(h.db()?.query_row("SELECT count(*) FROM tasks",[],|r|r.get::<_,i64>(0))?,1);
            assert_eq!(h.db()?.query_row("SELECT count(*) FROM tasks WHERE status='failed' AND failure_reason='host_restarted' AND delivery_started=0 AND (sent_at>0)=?",[awaiting],|r|r.get::<_,i64>(0))?,1);
            return Ok(())
        }
        for notice in [false,true] {
            if matches!(service,Some("--lost-notice"|"--restart-review"|"--codex-restart")){
                assert_eq!(h.db()?.query_row("SELECT count(*) FROM bridge WHERE notice=?",
                    [notice],|r|r.get::<_,i64>(0))?,3);
            }
            let n:i64=h.db()?.query_row("SELECT count(*) FROM bridge JOIN tasks ON delivery=task_id WHERE notice=? AND status='done'",[notice],|r|r.get(0))?;
            assert_eq!(n,(if plan {3} else {2}) - i64::from(notice));
        }
        assert_eq!(h.db()?.query_row("SELECT count(*) FROM tasks WHERE mode='notice' AND status='cancelled' AND failure_reason='already_reviewed'",[],|r|r.get::<_,i64>(0))?,1);
        Ok(())
    }

    #[test]
    fn secretary_notes_are_scoped()->Result<()>{
        let base=std::env::temp_dir().join(format!("maid-notes-{}",std::process::id()));
        std::fs::create_dir_all(base.join("work"))?;
        let root=base.join("work").canonicalize()?;
        let outside=base.join("project.md");
        std::fs::write(&outside,"original")?;
        let file=root.join("secretary-daily.md");
        std::fs::hard_link(&outside,&file)?;
        for name in ["../project",r"..\project","C:project","file:stream","a/b"]{
            assert!(save_note(&root,name,"bad").is_err());
        }
        save_note(&root,"daily","one")?;
        save_note(&root,"daily","two")?;
        assert_eq!(std::fs::read_to_string(file)?,"two");
        assert_eq!(std::fs::read_to_string(outside)?,"original");
        std::fs::remove_dir_all(base)?;
        Ok(())
    }
    #[test]
    fn secretary_messages_follow_the_host_designation_only()->Result<()>{
        let(mut h,a,b)=fixture("secretary-global")?;
        let src=a["session_id"].as_str().unwrap();
        let dst=b["session_id"].as_str().unwrap();
        let path=role_path(&h.state)?;
        for (id,label) in [(src,"Secretary"),(dst,"")]{
            crate::ledger::edit_fields(&path,id,&crate::ledger::snapshot(&path,id)?,&[label.into(),String::new(),String::new()])?;
        }
        h.entries.get_mut(dst).unwrap().info.cwd.push_str("-other");
        let contacts=json!({"op":"contacts"});
        assert_eq!(call(&mut h,&a,contacts.clone())?,json!([]));
        assert!(call(&mut h,&a,json!({"op":"workspace_status"})).is_err());
        let e=h.entries.get_mut(src).unwrap();
        e.info.secretary=true;
        e.history=None;
        let peer=call(&mut h,&a,contacts.clone())?[0].clone();
        assert_eq!(peer["identity"]["session_id"],dst);
        let sec=call(&mut h,&b,contacts.clone())?[0].clone();
        assert_eq!(sec["secretary"],true);
        assert_eq!(sec["identity"]["scope"],"window_message");
        assert!(call(&mut h,&a,json!({"op":"caller"})).is_err());
        h.op(2,json!({"op":"acquire","id":dst}))?;
        let msg=json!({"op":"message","to":peer["identity"],"key":"status","body":"Status?"});
        assert_eq!(call(&mut h,&a,msg)?["reason"],"input_held");
        assert_eq!(call(&mut h,&a,json!({"op":"lookup","key":"status"}))?["status"],"queued");
        h.entries.get_mut(src).unwrap().info.secretary=false;
        h.pump()?;
        assert_eq!(call(&mut h,&a,json!({"op":"lookup","key":"status"}))?["reason"],"binding_changed");
        assert_eq!(call(&mut h,&b,contacts)?,json!([]));
        Ok(())
    }
    #[test]
    fn fresh_named_window_can_report_locally_without_workflow_authority()->Result<()>{
        let(mut h,a,b)=fixture("fresh-report")?;
        let src=a["session_id"].as_str().unwrap();
        let dst=b["session_id"].as_str().unwrap();
        h.entries.get_mut(src).unwrap().history=None;
        let contacts=json!({"op":"contacts"});
        assert_eq!(call(&mut h,&a,contacts.clone())?[0]["identity"],b);
        assert_eq!(call(&mut h,&b,contacts.clone())?[0]["identity"]["scope"],"window_message");
        assert!(call(&mut h,&a,json!({"op":"caller"})).is_err());
        assert!(call(&mut h,&a,request(&a,&b)).is_err());
        h.op(3,json!({"op":"acquire","id":dst}))?;
        let q=json!({"op":"message","to":b,"key":"check-in","body":"Ready"});
        assert_eq!(call(&mut h,&a,q)?["reason"],"input_held");
        h.entries.get_mut(dst).unwrap().info.cwd.push_str("-other");
        assert_eq!(call(&mut h,&a,contacts)?,json!([]));
        h.pump()?;
        assert_eq!(call(&mut h,&a,json!({"op":"lookup","key":"check-in"}))?["reason"],"binding_changed");
        Ok(())
    }

    #[test]
    fn ordinary_message_contacts_and_revocation()->Result<()>{
        let(mut h,a,b)=fixture("contacts")?;
        let dst=b["session_id"].as_str().unwrap();
        let contacts=json!({"op":"contacts"});
        assert_eq!(call(&mut h,&a,contacts.clone())?[0]["identity"],b);
        h.entries.get_mut(dst).unwrap().info.cwd.push_str("-other");
        let b=identity(h.db()?,&h.entries[dst])?;
        assert_eq!(call(&mut h,&a,contacts.clone())?,json!([]));
        let q=json!({"op":"message","to":b,"key":"discussion","body":"接口讨论"});
        assert!(call(&mut h,&a,q.clone()).is_err());
        let path=Path::new(&h.state).join("message-contacts.json");
        std::fs::write(&path,json!([[a["session_id"],dst]]).to_string())?;
        assert_eq!(call(&mut h,&a,json!({"op":"contacts"}))?[0]["identity"],b);
        assert_eq!(call(&mut h,&b,contacts.clone())?[0]["identity"],a);
        assert!(call(&mut h,&a,request(&a,&b)).is_err());
        h.op(2,json!({"op":"acquire","id":dst}))?;
        let row=call(&mut h,&a,q.clone())?;
        assert_eq!(row["reason"],"input_held");
        assert_eq!(call(&mut h,&a,q)?["id"],row["id"]);
        assert_eq!(h.db()?.query_row("SELECT count(*) FROM tasks WHERE mode='message' AND auto_return=0",[],|r|r.get::<_,i64>(0))?,1);
        std::fs::write(path,"[]")?;
        assert_eq!(call(&mut h,&a,contacts)?,json!([]));
        let stale=call(&mut h,&a,json!({"op":"lookup","key":"discussion"}))?;
        assert_eq!(stale["status"],"queued");
        assert_eq!(stale["reason"],"binding_changed");
        assert!(stale.get("target_activity").is_none());
        h.pump()?;
        assert_eq!(call(&mut h,&a,json!({"op":"lookup","key":"discussion"}))?["reason"],"binding_changed");
        Ok(())
    }

    #[test]
    fn mcp_role_initialization_and_contacts()->Result<()>{
        let(mut h,a,b)=fixture_with_roles("mcp-checkin",false)?;
        let name="审".repeat(256);
        for (who,role) in [(&a,"Planner"),(&b,name.as_str())]{
            h.entries.get_mut(who["session_id"].as_str().unwrap()).unwrap().history=None;
            let mut input=vec![];
            for (id,(method,params)) in [
                ("tools/list",json!({})),
                ("tools/call",json!({"name":"set_role","arguments":{"role":"审".repeat(257)}})),
                ("tools/call",json!({"name":"set_role","arguments":{"role":role}})),
                ("tools/call",json!({"name":"set_role","arguments":{"role":"Changed"}})),
                ("tools/call",json!({"name":"window_context","arguments":{}})),
                ("tools/call",json!({"name":"contacts","arguments":{}})),
            ].into_iter().enumerate(){
                input.extend_from_slice(format!("{}\n",json!({"jsonrpc":"2.0","id":id,"method":method,"params":params})).as_bytes());
            }
            let mut output=vec![];
            crate::receipt_tool::protocol(&input[..],&mut output,|q|call(&mut h,who,q),|_,_|panic!("Unexpected reply"))?;
            let rows=std::str::from_utf8(&output)?.lines().map(serde_json::from_str::<Value>).collect::<Result<Vec<_>,_>>()?;
            assert_eq!(rows.len(),6);
            assert!(rows[0]["result"]["tools"].as_array().unwrap().iter().any(|t|t["name"]=="set_role"));
            for i in 1..6 {assert_eq!(rows[i]["result"]["isError"],i==1||i==3);}
            let read=|i:usize|serde_json::from_str::<Value>(rows[i]["result"]["content"][0]["text"].as_str().unwrap());
            assert_eq!(read(4)?["role"],role);
            if who==&b {assert_eq!(read(5)?[0]["role"],"Planner");}
        }
        Ok(())
    }

    #[test]
    fn fresh_codex_checkin_rechecks_planner_before_delivery()->Result<()>{
        let(mut h,a,b)=fixture_with_roles("fresh-codex-pair",false)?;
        let path=role_path(&h.state)?;
        for (who,name) in [(&a,"BoardExecutor"),(&b,"Planner")] {
            let id=who["session_id"].as_str().unwrap();
            let e=h.entries.get_mut(id).unwrap();
            e.history=None;
            e.info.kind="codex".into();
            assert_eq!(call(&mut h,who,json!({"op":"set_role","role":name}))?["role"],name);
        }
        let contacts=json!({"op":"contacts"});
        let to=recipient(&call(&mut h,&a,contacts.clone())?,"Planner")?;
        assert_eq!(to["scope"],"window_message");
        assert_eq!(recipient(&call(&mut h,&b,contacts)?,"BoardExecutor")?["session_id"],a["session_id"]);
        let dst=b["session_id"].as_str().unwrap();
        h.op(3,json!({"op":"acquire","id":dst}))?;
        let q=json!({"op":"message","key":"round-53","to":to,"body":"Ready for round 53"});
        assert_eq!(call(&mut h,&a,q)?["reason"],"input_held");
        crate::ledger::edit_fields(&path,dst,&crate::ledger::snapshot(&path,dst)?,&["Other".into(),String::new(),String::new()])?;
        h.pump()?;
        assert_eq!(call(&mut h,&a,json!({"op":"lookup","key":"round-53"}))?["reason"],"binding_changed");
        Ok(())
    }

    #[test]
    fn message_delivered_without_receipt()->Result<()>{
        check_message_delivery("msg-delivery",false,false)
    }
    #[test]
    fn fresh_recipient_relaunch_invalidates_old_contact_and_queue()->Result<()>{
        let(mut h,a,b)=fixture("fresh-relaunch")?;
        let dst=b["session_id"].as_str().unwrap();
        h.entries.get_mut(dst).unwrap().history=None;
        let contacts=json!({"op":"contacts"});
        let old=recipient(&call(&mut h,&a,contacts.clone())?,"draw")?;
        h.op(3,json!({"op":"acquire","id":dst}))?;
        let mut q=json!({"op":"message","key":"before-restart","to":old,"body":"check"});
        assert_eq!(call(&mut h,&a,q.clone())?["reason"],"input_held");
        let mut info=h.entries[dst].info.clone();
        info.kind="shell".into();
        let mut replacement=h.spawn_entry(info,None,12,80,None)?;
        replacement.info.kind="codex".into();
        h.entries.insert(dst.to_owned(),replacement);
        let current=recipient(&call(&mut h,&a,contacts)?,"draw")?;
        assert_ne!(old,current);
        h.pump()?;
        assert_eq!(call(&mut h,&a,json!({"op":"lookup","key":"before-restart"}))?["reason"],"binding_changed");
        q["key"]=json!("after-restart");
        assert!(call(&mut h,&a,q.clone()).is_err());
        q["to"]=current;
        assert_eq!(call(&mut h,&a,q)?["status"],"queued");
        Ok(())
    }

    #[test]
    fn fresh_pair_delivers_once_after_input_release()->Result<()>{
        check_message_delivery("msg-new-pair",true,false)
    }
    #[test]
    fn secretary_cross_project_delivers_once_after_input_release()->Result<()>{
        check_message_delivery("msg-secretary",false,true)
    }
    #[cfg(windows)]
    #[test]
    #[ignore="requires installed Codex; synthetic resume and loopback-only provider"]
    fn secretary_resumed_codex_offline()->Result<()> {
        secretary_rounds(3,Duration::ZERO)
    }
    #[cfg(windows)]
    #[test]
    #[ignore="20 spaced deliveries to isolated Codex with loopback-only provider"]
    fn secretary_codex_soak_offline()->Result<()> {
        secretary_rounds(20,Duration::from_secs(3))
    }
    #[cfg(windows)]
    fn resume_peer(h:&mut Hub,dst:&str,folder:&str,lifetime:Duration)->Result<(std::path::PathBuf,Key)>{
        let base=Path::new(&h.state).join(folder);
        let budget=Duration::from_secs(18);
        let (home,project,key)=super::super::tests::timed_upgrade_history(&base,true,true,lifetime)?;
        let session=crate::session::Session::spawn_with_args(&project,"codex",36,160,Some(true),
            &[("CODEX_HOME",&home.to_string_lossy()),("CODEX_CI","1"),
              ("MAID_FIXTURE_API_KEY","test-fixture")],&["resume",&key.id])?;
        let entry=h.entries.get_mut(dst).unwrap();
        entry.session=session;
        entry.info.kind="codex".into();
        entry.info.cwd=project.to_string_lossy().into_owned();
        entry.history=Some(key.clone());
        entry.info.policy=Policy::Automatic;
        let deadline=Instant::now()+budget;
        loop {
            let parser=entry.session.parser.lock().unwrap();
            if parser.screen().contents().contains("Synthetic history marker")
                && empty_dispatch_prompt("codex",parser.screen()){break}
            ensure!(entry.session.alive(),
                "Isolated Codex exited before resume: reason={} home_chars={} state_db={} marker={}",
                fixture_exit_reason(parser.screen()),home.as_os_str().len(),
                home.join("state_5.sqlite").is_file(),parser.screen().contents().contains("Synthetic history marker"));
            ensure!(Instant::now()<deadline,"Isolated Codex resume timeout: alive={} activity={} marker={} hint={:?}",
                entry.session.alive(),activity_label("codex",parser.screen()),
                parser.screen().contents().contains("Synthetic history marker"),
                prompt_hint("codex",&visible_prompt_lines(parser.screen(),20)));
            drop(parser);
            thread::sleep(Duration::from_millis(60));
        }
        Ok((home,key))
    }

    // Report only a fixed category, never terminal contents, paths or account data.
    fn fixture_exit_reason(screen:&vt100::Screen)->&'static str {
        if let Some(reason)=codex_startup_exit_reason(screen){return reason}
        let text=screen.contents().to_ascii_lowercase();
        if ["os error 112","disk is full","not enough space on the disk","no space left on device"]
            .iter().any(|needle|text.contains(needle)) {"disk_full"}
        else if text.contains("os error 206") {"path_length"}
        else if text.contains("database is locked") {"database_locked"}
        else if text.trim().is_empty() {"empty_frame"}
        else {"unclassified"}
    }
    #[test]
    fn isolated_exit_diagnostics_do_not_echo_terminal_contents(){
        for (message,expected) in [
            ("Private example (os error 112)","disk_full"),
            ("database is locked","database_locked"),
            ("unrelated private example","unclassified"),
            ("","empty_frame"),
            ("app-server-control.sock path must be shorter than SUN_LEN","codex_socket_path")
        ] {
            let mut parser=vt100::Parser::new(24,120,0);
            parser.process(message.as_bytes());
            assert_eq!(fixture_exit_reason(parser.screen()),expected);
        }
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "requires installed Codex and MAID_TEST_NEW_EXE for isolated MCP"]
    fn codex_approval_notification_offline()->Result<()> {
        use super::super::notifications::Cue;
        let (mut h,_,codex)=fixture("approval")?;
        let id=field(&codex,"session_id")?;
        let base=Path::new(&h.state).join("approval");
        let (home,project,key)=super::super::tests::timed_upgrade_history(&base,true,true,Duration::from_secs(50))?;
        let config=home.join("config.toml");
        let exe=std::env::var("MAID_TEST_NEW_EXE")?;
        std::fs::write(&config,format!(r#"{}
[mcp_servers.maid_receipts]
command = {}
args = ["--receipt-tool"]
default_tools_approval_mode = "prompt"
env = {{ MAID_REPLY_STATE = {}, MAID_REPLY_TOKEN = "offline-only" }}
"#,std::fs::read_to_string(&config)?,json!(exe),json!(base.join("unused"))))?;
        let s=crate::session::Session::spawn_with_args(&project,"codex",36,120,Some(true),
            &[("CODEX_HOME",&home.to_string_lossy()),("CODEX_CI","1"),("MAID_FIXTURE_API_KEY","test-fixture")],
            &["resume",&key.id])?;
        h.entries.get_mut(id).unwrap().session=s;
        let s=&h.entries[id].session;
        let mut events=Vec::new();
        let mut sent=false;
        let mut count=0;
        let deadline=Instant::now()+Duration::from_secs(23);
        loop {
            thread::sleep(Duration::from_millis(220));
            events.extend(h.notifications.poll(&h.entries));
            let p=s.parser.lock().unwrap();
            let text=p.screen().contents();
            ensure!(Instant::now()<deadline,"Approval timeout: sent={sent}, samples={count}, events={events:?}");
            if !sent && text.contains("Synthetic history marker") && empty_dispatch_prompt("codex",p.screen()) {
                drop(p);
                s.input(b"MAID-approval-probe")?;
                thread::sleep(Duration::from_millis(350));
                s.input(b"\r")?;
                sent=true;
            } else if activity_label("codex",p.screen())=="Approval" {
                count+=1;
                drop(p);
                match count {
                    5=>s.resize(24,84)?,
                    10=>s.resize(48,160)?,
                    15=>break,
                    _=>{}
                }
            }
        }
        assert_eq!(events,[Cue::Approval]);
        s.input(b"\x1b")?;
        let mut idle=0;
        while idle<6 {
            thread::sleep(Duration::from_millis(220));
            events.extend(h.notifications.poll(&h.entries));
            let p=s.parser.lock().unwrap();
            let activity=activity_label("codex",p.screen());
            ensure!(Instant::now()<deadline,"After cancellation: {activity}, events={events:?}");
            if activity=="Idle" {idle+=1} else {idle=0}
        }
        assert_eq!(events,[Cue::Approval]);
        assert_eq!(h.notifications.recent(&h.entries[id]).as_array().unwrap().len(),1);
        Ok(())
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "requires installed Codex and an isolated loopback provider"]
    fn resumed_codex_notifications_offline()->Result<()> {
        use super::super::{notifications::Cue,sounds};
        let (mut h,_,codex)=fixture("notification")?;
        let id=field(&codex,"session_id")?;
        let (home,_)=resume_peer(&mut h,id,"alerts",Duration::from_secs(60))?;
        let mute=home.join("mute-sounds");
        let mut played=Vec::new();
        for turn in 0..=2 {
            if turn>0 {
                h.entries[id].session.input(format!("MAID-notification-slow-turn {turn}").as_bytes())?;
                thread::sleep(Duration::from_millis(350));
                h.entries[id].session.input(b"\r")?;
            }
            let deadline=Instant::now()+Duration::from_secs(16);
            let mut stable=0;
            loop {
                thread::sleep(Duration::from_millis(220));
                sounds::dispatch(&h.notifications.poll(&h.entries),&mute,|cue|played.push(cue));
                let parser=h.entries[id].session.parser.lock().unwrap();
                let screen=parser.screen();
                let activity=activity_label("codex",screen);
                if activity=="Idle" && screen.contents().matches("Offline fixture reply").count()>=turn {
                    stable+=1;
                    if stable>=8 {break}
                } else {stable=0}
                ensure!(Instant::now()<deadline,"turn {turn}: {activity}, cues={played:?}");
            }
            assert_eq!(played,vec![Cue::Finished;turn]);
            assert_eq!(h.notifications.recent(&h.entries[id]).as_array().unwrap().len(),turn);
        }
        Ok(())
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "requires installed AGY and Codex, isolated profiles and a loopback provider"]
    fn mixed_agy_codex_startup_offline()->Result<()> {
        let (mut h,agy,codex)=fixture("mixed")?;
        let src=field(&codex,"session_id")?;
        let dst=field(&agy,"session_id")?;
        let (home,key)=resume_peer(&mut h,src,"secretary",Duration::from_secs(75))?;
        let log=home.join("sessions").join(key.log.context("Missing secretary log")?);
        let (session,project)=super::super::tests::isolated_agy_startup()?;
        let target=h.entries.get_mut(dst).unwrap();
        target.session=session;
        target.info.cwd=project.to_string_lossy().into_owned();
        target.info.policy=Policy::Automatic;
        target.history=None;
        let contacts=json!({"op":"contacts"});
        assert_eq!(call(&mut h,&codex,contacts.clone())?,json!([]));
        h.entries.get_mut(src).unwrap().info.secretary=true;
        let to=call(&mut h,&codex,contacts.clone())?[0]["identity"].clone();
        assert_eq!(to["scope"],"window_message");
        assert_eq!(to["session_id"],dst);
        let secretary=call(&mut h,&agy,contacts.clone())?[0]["identity"].clone();
        assert_eq!(secretary["conversation_id"],key.id);
        let mut delivery=None;
        for (rows,cols) in [(36,120),(24,84),(48,160)] {
            h.entries[dst].session.resize(rows,cols)?;
            let deadline=Instant::now()+Duration::from_secs(10);
            let hint=loop {
                thread::sleep(Duration::from_millis(300));
                let status=call(&mut h,&codex,json!({"op":"workspace_status","progress":true}))?;
                let row=status["windows"].as_array().unwrap().iter()
                    .find(|row|row["progress"]["window"]==dst).context("AGY window missing")?;
                let reason=&row["progress"]["message_blocker"];
                if matches!(reason.as_str(),Some("agy_theme_setup"|"agy_data_consent"|"project_trust"|"agy_eligibility_failed")){
                    assert_eq!(row["activity"],if reason=="agy_eligibility_failed" {"Error"}else{"Needs input"});
                    break reason.clone()
                }
                ensure!(Instant::now()<deadline,"AGY startup not detected: {reason}");
            };
            let message=json!({"op":"message","to":to,"key":"setup","body":"Offline blocked probe"});
            let row=call(&mut h,&codex,message)?;
            assert!(row["id"].as_str().is_some_and(|id|!id.is_empty()));
            assert_eq!(row["id"],*delivery.get_or_insert(row["id"].clone()));
            h.pump()?;
            // The progress snapshot and lookup need not observe the same frame.
            // Force contention once, then only re-read the original delivery.
            let parser=h.entries[dst].session.parser.clone();
            let mut held=Some(parser.lock().unwrap());
            let until=Instant::now()+Duration::from_secs(2);
            loop {
                let state=call(&mut h,&codex,json!({"op":"lookup","key":"setup"}))?;
                assert_eq!(state["id"],row["id"]);
                assert_eq!(state["status"],"queued");
                if held.take().is_some() {
                    assert_eq!(state["reason"],"refreshing_screen");
                    assert_eq!(state["target_activity"],"Unknown");
                } else if state["reason"]!="refreshing_screen" {
                    assert_eq!(state["reason"],hint,"{cols}x{rows}");
                    break
                }
                ensure!(Instant::now()<until,"AGY frame unavailable at {cols}x{rows}");
                thread::sleep(Duration::from_millis(20));
            }
            eprintln!("{cols}x{rows}: {hint}");
        }
        // Exercise the live-window sender through the test hub. No input to AGY onboarding.
        let marker="隔离回传 ‘等待初始化’";
        let reverse=json!({"op":"message","key":"setup","body":marker,"to":secretary});
        h.op(3,json!({"op":"acquire","id":src}))?;
        let sent=call(&mut h,&agy,reverse.clone())?;
        assert_ne!(sent["id"],delivery.unwrap());
        for _ in 0..3 {
            h.pump()?;
            let held=call(&mut h,&agy,json!({"op":"lookup","key":"setup"}))?;
            assert_eq!(held["id"],sent["id"]);
            assert_eq!(held["status"],"queued");
            assert_eq!(held["reason"],"input_held");
        }
        assert!(!std::fs::read_to_string(&log)?.contains(marker));
        h.op(3,json!({"op":"release","id":src}))?;
        let deadline=Instant::now()+Duration::from_secs(18);
        loop {
            h.pump()?;
            let row=call(&mut h,&agy,json!({"op":"lookup","key":"setup"}))?;
            assert_eq!(row["id"],sent["id"]);
            if row["status"]=="delivered" && std::fs::read_to_string(&log)?.contains("Offline fixture reply"){break}
            ensure!(Instant::now()<deadline,"Reverse delivery: {} {}",row["status"],row["reason"]);
            thread::sleep(Duration::from_millis(80));
        }
        assert_eq!(call(&mut h,&agy,reverse)?["id"],sent["id"]);
        h.entries.get_mut(src).unwrap().info.secretary=false;
        h.pump()?;
        assert!(call(&mut h,&agy,json!({"op":"message","key":"revoked","body":"After revocation","to":secretary})).is_err());
        let history=std::fs::read_to_string(&log)?;
        let count=history.lines().filter_map(|line|serde_json::from_str::<Value>(line).ok())
            .filter(|e|e["type"]=="event_msg" && e["payload"]["type"]=="user_message")
            .map(|e|e["payload"]["message"].as_str().unwrap_or_default().matches(marker).count()).sum::<usize>();
        assert_eq!(count,1);
        assert!(!history.contains("After revocation"));
        assert_eq!(call(&mut h,&codex,contacts)?,json!([]));
        let state=call(&mut h,&codex,json!({"op":"lookup","key":"setup"}))?;
        assert_eq!(state["reason"],"binding_changed");
        assert_eq!(h.db()?.query_row("SELECT count(*) FROM tasks",[],|r|r.get::<_,i64>(0))?,2);
        assert_eq!(h.db()?.query_row("SELECT count(*) FROM tasks WHERE delivery_started=0 AND sent_at=0 AND status='failed'",[],|r|r.get::<_,i64>(0))?,1);
        Ok(())
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "requires two isolated Codex clients and local loopback providers"]
    fn resumed_codex_project_pair_offline()->Result<()> {
        let (mut h,a,b)=fixture("pair")?;
        let ids=[field(&a,"session_id")?,field(&b,"session_id")?];
        let mut peers=Vec::new();
        for (id,folder) in ids.into_iter().zip(["first","second"]) {
            let (home,key)=resume_peer(&mut h,id,folder,Duration::from_secs(75))?;
            let who=identity(h.db()?,&h.entries[id])?;
            assert_eq!(who["conversation_id"],key.id);
            peers.push((who,home.join("sessions").join(key.log.context("Missing log")?)));
        }
        assert_ne!(peers[0].0["conversation_id"],peers[1].0["conversation_id"]);
        let acl=Path::new(&h.state).join("message-contacts.json");
        let contacts=json!({"op":"contacts"});
        for (peer,_) in &peers {
            assert_eq!(call(&mut h,peer,contacts.clone())?,json!([]));
        }
        std::fs::write(&acl,json!([ids]).to_string())?;
        let mut deliveries=Vec::new();
        for i in 0..2 {
            let from=&peers[i].0;
            let (to,log)=&peers[1-i];
            assert_eq!(&call(&mut h,from,contacts.clone())?[0]["identity"],to);
            assert!(call(&mut h,from,request(from,to)).is_err());
            let marker=format!("Ordinary probe direction {i}");
            let q=json!({"op":"message","to":to,"body":marker,"key":"same-local-key"});
            let row=call(&mut h,from,q.clone())?;
            let until=Instant::now()+Duration::from_secs(18);
            loop {
                h.pump()?;
                let result=call(&mut h,from,json!({"op":"lookup","key":"same-local-key"}))?;
                assert_eq!(result["id"],row["id"]);
                let history=std::fs::read_to_string(log)?;
                if result["status"]=="delivered" && history.contains("Offline fixture reply") {break}
                ensure!(Instant::now()<until,"Direction {i}: {} {}",result["status"],result["reason"]);
                thread::sleep(Duration::from_millis(80));
            }
            assert_eq!(call(&mut h,from,q)?["id"],row["id"]);
            deliveries.push(row["id"].clone());
        }
        assert_ne!(deliveries[0],deliveries[1]);
        for id in ids { h.op(3,json!({"op":"acquire","id":id}))?; }
        for i in 0..2 {
            let held=call(&mut h,&peers[i].0,json!({"op":"message","key":"withdraw",
                "body":"Withdrawn probe","to":peers[1-i].0}))?;
            assert_eq!(held["reason"],"input_held");
        }
        std::fs::write(&acl,"[]")?;
        for id in ids { h.op(3,json!({"op":"release","id":id}))?; }
        h.pump()?;
        for (i,(peer,log)) in peers.iter().enumerate() {
            assert_eq!(call(&mut h,peer,contacts.clone())?,json!([]));
            let prior=call(&mut h,peer,json!({"op":"lookup","key":"same-local-key"}))?;
            assert_eq!(prior["id"],deliveries[i]);
            assert_eq!(prior["status"],"delivered");
            assert_eq!(call(&mut h,peer,json!({"op":"lookup","key":"withdraw"}))?["reason"],"binding_changed");
            let history=std::fs::read_to_string(log)?;
            assert!(!history.contains("Withdrawn probe"));
            let messages=history.lines().filter_map(|line|serde_json::from_str::<Value>(line).ok())
                .filter(|e|e["type"]=="event_msg" && e["payload"]["type"]=="user_message")
                .map(|e|e["payload"]["message"].as_str().unwrap_or_default().to_owned())
                .filter(|s|s.contains("Ordinary probe")).collect::<Vec<_>>();
            assert_eq!(messages.len(),1);
            assert_eq!(messages[0].matches("Ordinary probe").count(),1);
            assert!(messages[0].contains(&format!("Ordinary probe direction {}",1-i)));
        }
        assert_eq!(h.db()?.query_row("SELECT count(*) FROM tasks",[],|r|r.get::<_,i64>(0))?,4);
        Ok(())
    }

    #[cfg(windows)]
    fn secretary_rounds(rounds:i64, gap:Duration)->Result<()> {
        let (mut h,a,b)=fixture("secretary-resume")?;
        let src=a["session_id"].as_str().unwrap();
        let dst=b["session_id"].as_str().unwrap();
        let budget=Duration::from_secs(18);
        let lifetime=(budget+gap)*rounds as u32+Duration::from_secs(5);
        let (home,key)=resume_peer(&mut h,dst,"isolated",lifetime)?;
        let deadline=Instant::now()+budget;
        let contacts=json!({"op":"contacts"});
        assert_eq!(call(&mut h,&a,contacts.clone())?,json!([]));
        let acl=Path::new(&h.state).join("message-contacts.json");
        std::fs::write(&acl,json!([[src,dst]]).to_string())?;
        let to=recipient(&call(&mut h,&a,contacts.clone())?,"draw")?;
        assert_eq!(to["conversation_id"],key.id);
        assert!(call(&mut h,&a,request(&a,&to)).is_err());
        h.op(3,json!({"op":"acquire","id":dst}))?;
        let held=call(&mut h,&a,json!({"op":"message","key":"withdrawn","to":to,
            "body":"Revoked ordinary probe"}))?;
        assert_eq!(held["reason"],"input_held");
        std::fs::write(&acl,"[]")?;
        assert_eq!(call(&mut h,&a,contacts.clone())?,json!([]));
        h.op(3,json!({"op":"release","id":dst}))?;
        h.pump()?;
        let lookup=json!({"op":"lookup","key":"withdrawn"});
        assert_eq!(call(&mut h,&a,lookup.clone())?["reason"],"binding_changed");
        h.entries.get_mut(src).unwrap().info.secretary=true;
        assert_eq!(recipient(&call(&mut h,&a,contacts)?,"draw")?,to);
        h.op(3,json!({"op":"acquire","id":dst}))?;
        let q=json!({"op":"message","key":"resume-probe","to":to,"body":"Offline secretary check"});
        let row=call(&mut h,&a,q.clone())?;
        assert_eq!(row["reason"],"input_held");
        h.pump()?;
        assert_eq!(call(&mut h,&a,q.clone())?["status"],"queued");
        h.op(3,json!({"op":"release","id":dst}))?;
        loop {
            h.pump()?;
            let status=call(&mut h,&a,json!({"op":"lookup","key":"resume-probe"}))?;
            assert_eq!(status["id"],row["id"]);
            if status["status"]=="delivered" && h.entries[dst].session.parser.lock().unwrap()
                .screen().contents().contains("Offline fixture reply"){break}
            ensure!(Instant::now()<deadline,"No offline reply: {} {} {}",status["status"],status["reason"],
                h.entries[dst].session.parser.lock().unwrap().screen().contents().lines()
                    .filter(|s|s.contains("Reconnecting") || s.contains("error") || s.contains("Working"))
                    .map(|s|s.chars().take(55).collect::<String>()).collect::<Vec<_>>().join(" "));
            thread::sleep(Duration::from_millis(60));
        }
        assert_eq!(call(&mut h,&a,q)?["id"],row["id"]);
        let log=home.join("sessions").join(key.log.context("Missing synthetic log")?);
        let mut expected=Vec::new();
        let mut delivery=row["id"].clone();
        let mut external="resume-probe".to_owned();
        for round in 1..=rounds {
            let until=Instant::now()+gap;
            if round>1 {
                while Instant::now()<until {
                    h.pump()?;
                    thread::sleep(Duration::from_millis(100));
                }
            }
            let deadline=Instant::now()+budget;
            let marker=if round==1 {"Offline secretary check".to_owned()} else {
                external=format!("followup-{round}");
                let body=format!("Secretary followup {round:03}");
                let request=json!({"op":"message","key":external,"to":to,"body":body});
                delivery=call(&mut h,&a,request.clone())?["id"].clone();
                assert_eq!(call(&mut h,&a,request)?["id"],delivery);
                body
            };
            expected.push(marker);
            expected.push("Offline fixture reply".to_owned());
            loop {
                h.pump()?;
                let state=call(&mut h,&a,json!({"op":"lookup","key":external}))?;
                assert_eq!(state["id"],delivery);
                let events=std::fs::read_to_string(&log)?;
                assert!(!events.contains("Revoked ordinary probe"));
                let mut actual=Vec::new();
                for line in events.lines() {
                    let Ok(event)=serde_json::from_str::<Value>(line) else {continue};
                    if event["type"]!="event_msg" {continue}
                    let payload=&event["payload"];
                    if payload["type"]=="user_message" {
                        let text=payload["message"].as_str().unwrap_or_default();
                        if text.contains("Offline secretary check") || text.contains("Secretary followup") {
                            assert_eq!(actual.len()%2,0,"Duplicate input before reply");
                            let marker=expected.get(actual.len()).context("Unexpected extra input")?;
                            assert_eq!(text.matches("Offline secretary check").count()
                                + text.matches("Secretary followup").count(),1,"Merged inputs");
                            assert_eq!(text.matches(marker).count(),1);
                            actual.push(marker.clone());
                        }
                    } else if payload["type"]=="agent_message" && line.contains("Offline fixture reply"){
                        actual.push("Offline fixture reply".to_owned());
                    }
                }
                assert!(expected.starts_with(&actual),"Unexpected event sequence: {actual:?}");
                if actual==expected && state["status"]=="delivered" {
                    eprintln!("Verified round {round}/{rounds}");
                    break
                }
                ensure!(Instant::now()<deadline,"Round {round}: {} {} events={actual:?}",state["status"],state["reason"]);
                thread::sleep(Duration::from_millis(80));
            }
        }
        let revoked=call(&mut h,&a,lookup)?;
        assert_eq!(revoked["id"],held["id"]);
        assert_eq!(revoked["reason"],"binding_changed");
        assert_eq!(h.db()?.query_row("SELECT count(*) FROM tasks WHERE status='delivered'",[],|r|r.get::<_,i64>(0))?,rounds);
        assert_eq!(h.db()?.query_row("SELECT count(*) FROM tasks",[],|r|r.get::<_,i64>(0))?,rounds+1);
        Ok(())
    }
    #[test]
    fn queued_message_observes_only_original_recipient()->Result<()>{
        let (mut h,a,b)=fixture("lookup-frame")?;
        let dst=b["session_id"].as_str().unwrap();
        let entry=h.entries.get_mut(dst).unwrap();
        entry.info.policy=Policy::Automatic;
        let parser=entry.session.parser.clone();
        parser.lock().unwrap().process("\x1b[2J\x1b[H› Ask Codex to do anything".as_bytes());
        h.op(3,json!({"op":"acquire","id":dst}))?;
        let row=call(&mut h,&a,json!({"op":"message","key":"frame","to":b,"body":"test"}))?;
        assert_eq!(row["target_activity"],"Idle");
        assert_eq!(row["reason"],"input_held");
        h.op(3,json!({"op":"release","id":dst}))?;
        let query=json!({"op":"lookup","key":"frame"});
        let mut frame=parser.lock().unwrap();
        frame.process(b"\x1b[2J\x1b[HWorking (esc to interrupt)");
        let refreshing=call(&mut h,&a,query.clone())?;
        assert_eq!(refreshing["target_activity"],"Unknown");
        assert_eq!(refreshing["reason"],"refreshing_screen");
        drop(frame);
        let busy=call(&mut h,&a,query.clone())?;
        assert_eq!(busy["target_activity"],"Working");
        assert_eq!(busy["reason"],"busy");
        h.entries.get_mut(dst).unwrap().history=None;
        let stale=call(&mut h,&a,query)?;
        assert_eq!(stale["id"],row["id"]);
        assert_eq!(stale["status"],"queued");
        assert_eq!(stale["reason"],"binding_changed");
        assert!(stale.get("target_activity").is_none());
        Ok(())
    }
    fn check_message_delivery(name:&str,fresh_target:bool,secretary:bool)->Result<()>{
        let(mut h,a,b)=fixture(name)?;
        let src=a["session_id"].as_str().unwrap();
        h.entries.get_mut(src).unwrap().history=None;
        let dst=b["session_id"].as_str().unwrap();
        if fresh_target {h.entries.get_mut(dst).unwrap().history=None;}
        if secretary {
            h.entries.get_mut(src).unwrap().info.secretary=true;
            h.entries.get_mut(src).unwrap().info.cwd.push_str("-secretary");
        }
        let to=recipient(&call(&mut h,&a,json!({"op":"contacts"}))?,"draw")?;
        if fresh_target {assert_eq!(to["scope"],"window_message");}else{assert_eq!(to,b);}
        let entry=h.entries.get_mut(dst).unwrap();
        entry.info.policy=Policy::Automatic;
        let parser=entry.session.parser.clone();
        h.op(3,json!({"op":"acquire","id":dst}))?;
        let q=json!({"op":"message","key":"update","to":to,"body":"integration check"});
        let row=call(&mut h,&a,q.clone())?;
        assert_eq!(row["reason"],"input_held");
        assert!(row["checked_at"].is_number());
        for _ in 0..3 {
            h.pump()?;
            let pending=call(&mut h,&a,json!({"op":"lookup","key":"update"}))?;
            assert_eq!(pending["id"],row["id"]);
            assert_eq!(pending["status"],"queued");
            assert_eq!(pending["reason"],"input_held");
        }
        parser.lock().unwrap().process(b"\x1b[2J\x1b[HWorking (1s, esc to interrupt)");
        h.op(3,json!({"op":"release","id":dst}))?;
        for (frame,reason) in [
            ("Working (1s, esc to interrupt)", "busy"),
            ("› unfinished draft", "waiting_for_prompt"),
        ] {
            parser.lock().unwrap().process(format!("\x1b[2J\x1b[H{frame}").as_bytes());
            for _ in 0..3 {
                h.pump()?;
                let pending=call(&mut h,&a,json!({"op":"lookup","key":"update"}))?;
                assert_eq!(pending["id"],row["id"]);
                assert_eq!(pending["status"],"queued");
                assert_eq!(pending["reason"],reason);
                assert_eq!(call(&mut h,&a,q.clone())?["id"],row["id"]);
            }
        }
        parser.lock().unwrap().process("\x1b[2J\x1b[H› Ask Codex to do anything".as_bytes());
        for _ in 0..100{
            h.pump()?;
            let current=call(&mut h,&a,json!({"op":"lookup","key":"update"}))?;
            assert_eq!(current["id"],row["id"]);
            if current["status"]=="delivered"{
                assert_eq!(call(&mut h,&a,q)?["id"],row["id"]);
                assert_eq!(h.db()?.query_row("SELECT count(*) FROM tasks",[],|r|r.get::<_,i64>(0))?,1);
                return Ok(())
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        bail!("message did not reach the isolated PTY")
    }

    #[test]
    fn checked_model_queue()->Result<()>{
        let(mut h,a,b)=fixture("model")?;
        let mut q=request(&a,&b);
        q["op"]=json!("queue_checked");
        q["constraint"]=json!({"models":["gpt-primary","gpt-test"],"reasoning":"high"});
        assert_eq!(call(&mut h,&a,q.clone()).unwrap_err().to_string(),"model_unknown");
        let dst=b["session_id"].as_str().unwrap();
        let set=|h:&Hub,level:&str|{
            let mut p=h.entries[dst].session.parser.lock().unwrap();
            p.process(format!("\x1b[2J\x1b[H› Ask Codex to do anything\r\ngpt-test {level} · 90% left").as_bytes());
        };
        set(&h,"high");
        let row=call(&mut h,&a,q.clone())?;
        q["constraint"]["models"]=json!(["gpt-test"]);
        assert_eq!(call(&mut h,&a,q).unwrap_err().to_string(),"Idempotency conflict");
        set(&h,"low");
        {
            let p=h.entries[dst].session.parser.lock().unwrap();
            assert!(preflight(h.db()?,row["id"].as_str().unwrap(),"codex",p.screen())?.is_none());
        }
        let result=call(&mut h,&a,json!({"op":"lookup","key":"digest"}))?;
        assert_eq!(result["reason"],"reasoning_mismatch");
        assert_eq!(result["preflight"]["model"],"gpt-test");
        assert!(result["preflight"]["observed_at"].is_number());
        let mut p=vt100::Parser::new(10,100,0);
        p.process(">\r\n? for shortcuts    auto · Gemini 4 Hydrogen · medium".as_bytes());
        assert_eq!(gate::observe("agy",p.screen())["model"],"Gemini 4 Hydrogen");
        Ok(())
    }

    #[test]
    fn queued_effort_drift_is_terminal_even_after_original_setting_returns()->Result<()>{
        let (mut h,a,b)=fixture("effort-drift")?;
        let dst=field(&b,"session_id")?;
        let parser=h.entries[dst].session.parser.clone();
        let set=|effort:&str|parser.lock().unwrap().process(format!(
            "\x1b[2J\x1b[H› Ask Codex to do anything\r\ngpt-test {effort} · 80% left").as_bytes());
        let mut q=request(&a,&b);
        q["op"]=json!("queue_checked");
        // No explicit effort: pin the observed value at enqueue time.
        q["constraint"]=json!({"models":["gpt-test"]});
        set("high");
        h.op(2,json!({"op":"acquire","id":dst}))?;
        let queued=call(&mut h,&a,q.clone())?;
        assert_eq!(queued["status"],"queued");
        h.entries.get_mut(dst).unwrap().grant=Some(ReceiveGrant{left:1,expires:None,explicit:true,sent:None});
        set("low");
        h.pump()?;
        let lookup=json!({"op":"lookup","key":"digest"});
        assert_eq!(call(&mut h,&a,lookup.clone())?["status"],"queued");
        h.op(2,json!({"op":"release","id":dst}))?;
        h.pump()?;
        let failed=call(&mut h,&a,lookup.clone())?;
        assert_eq!(failed["id"],queued["id"]);
        assert_eq!(failed["status"],"failed");
        assert_eq!(failed["reason"],"reasoning_changed");
        assert_eq!(failed["preflight"]["reasoning"],"low");
        set("high");
        h.pump()?;
        assert_eq!(call(&mut h,&a,lookup)?,failed);
        assert_eq!(call(&mut h,&a,q)?,failed);
        let e=&h.entries[dst];
        assert!(e.delivery.is_none() && !e.session.submitting());
        assert_eq!(e.grant.as_ref().unwrap().left,1);
        assert_eq!(h.db()?.query_row("SELECT count(*) FROM tasks",[],|r|r.get::<_,i64>(0))?,1);
        Ok(())
    }

    #[test]
    fn queued_model_switch_even_to_allowed_alternative_fails()->Result<()>{
        let (mut h,a,b)=fixture("drift")?;
        let dst=b["session_id"].as_str().unwrap();
        let parser=h.entries[dst].session.parser.clone();
        let mut q=request(&a,&b);
        q["op"]=json!("queue_checked");
        q["constraint"]=json!({"models":["gpt-a","gpt-b","gpt-c"]});
        let set=|model:&str|parser.lock().unwrap().process(format!("\x1b[2J\x1b[H› Ask Codex to do anything\r\n{model} high · 80% left").as_bytes());
        for model in ["gpt-a","gpt-c","unknown"]{
            set("gpt-b");
            q["key"]=json!(model);
            let row=call(&mut h,&a,q.clone())?;
            assert_eq!(row["status"],"queued");
            set(model);
            h.entries.get_mut(dst).unwrap().grant=Some(ReceiveGrant{left:1,expires:None,explicit:true,sent:None});
            h.pump()?;
            let r=call(&mut h,&a,json!({"op":"lookup","key":model}))?;
            assert_eq!(r["id"],row["id"]);
            assert_eq!(r["status"],"failed");
            assert_eq!(r["reason"],if model=="unknown"{"model_unknown"}else{"model_changed"});
            assert!(h.entries[dst].delivery.is_none() && !h.entries[dst].session.submitting());
            assert!(h.entries[dst].grant.as_ref().unwrap().sent.is_none());
            assert_eq!(call(&mut h,&a,q.clone())?["id"],row["id"]);
            println!("{model} {} {} {}",r["status"],r["reason"],r["preflight"]);
        }
        Ok(())
    }

    #[test]
    #[ignore = "requires MAID_TEST_PYTHON for offline work account contract"]
    fn secretary_channel_snapshot_contract()->Result<()>{
        use std::{io::Write, process::{Command,Stdio}};
        let (mut h,a,b)=fixture("secretary-channel")?;
        crate::ledger::edit_fields(&role_path(&h.state)?,field(&b,"session_id")?,
            &["draw".into(),String::new(),String::new()],&["draw".into(),"核对图注".into(),"仅本地交接".into()])?;
        h.entries.get_mut(a["session_id"].as_str().unwrap()).unwrap().info.secretary=true;
        for (text,ticks) in [("Working (esc to interrupt)",2),("› Ask Codex to do anything",4),("",1)] {
            let s=&h.entries[field(&b,"session_id")?].session;
            s.parser.lock().unwrap().process(format!("\x1b[2J\x1b[H{text}").as_bytes());
            s.generation.fetch_add(1,std::sync::atomic::Ordering::Release);
            for _ in 0..ticks { h.notifications.poll(&h.entries); }
        }
        for mode in ["awo", "notice"] {
            h.db()?.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,mode,status)
                VALUES(?1,?2,?3,'private',0,?1,'done')",
                params![mode,a["session_id"].as_str().unwrap(),b["session_id"].as_str().unwrap()])?;
        }
        h.op(2,json!({"op":"acquire","id":b["session_id"]}))?;
        let task=h.op(1,json!({"op":"dispatch","mode":"task","from":a["session_id"],
            "to":b["session_id"],"body":"Private workbench task"}))?;
        let snapshot=call(&mut h,&a,json!({"op":"workspace_status","progress":true}))?;
        let mut child=Command::new(std::env::var("MAID_TEST_PYTHON")?)
            .args(["-I","-B","-X","utf8","../tools/test_secretary_channel.py"])
            .stdin(Stdio::piped()).spawn()?;
        child.stdin.take().unwrap().write_all(&serde_json::to_vec(&json!({
            "window":b["session_id"],"snapshot":snapshot,"task":task
        }))?)?;
        ensure!(child.wait()?.success(),"Channel status contract failed");
        Ok(())
    }
    #[cfg(windows)]
    #[test]
    #[ignore = "requires MAID_TEST_PYTHON"]
    fn secretary_private_queue_contract()->Result<()> {
        use std::{io::Write, process::{Command,Stdio}};
        for (channel,scenario) in ["qq","weixin"].into_iter().flat_map(|c|
            ["model","revoke","retire","receipt"].into_iter().map(move |s|(c,s))) {
            let revoke=scenario=="revoke";
            let (mut h,a,b)=fixture("private-queue")?;
            let dst=field(&b,"session_id")?;
            let parser=h.entries[dst].session.parser.clone();
            let frame=|model:&str| parser.lock().unwrap().process(
                format!("\x1b[2J\x1b[H\u{203a} Ask Codex to do anything\r\n{model} high \u{b7} 80% left").as_bytes());
            let context=json!({"channel":channel,"revoke":revoke,"retire":scenario=="retire","source":a,"target":b,"launch":h.entries[dst].launch_id,
                "store":Path::new(&h.state).join("private.sqlite")});
            let spawn=|record:Value,claim:bool|->Result<std::process::Child>{
                let mut input=context.clone();
                input["record"]=record;
                input["claim"]=json!(claim);
                let mut child=Command::new(std::env::var("MAID_TEST_PYTHON")?)
                    .args(["-I","-B","-X","utf8","tests/secretary_queue.py"])
                    .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
                writeln!(child.stdin.as_mut().unwrap(),"{input}")?;
                Ok(child)
            };
            let run=|record:Value,claim:bool|->Result<Value>{
                let child=spawn(record,claim)?;
                let out=child.wait_with_output()?;
                ensure!(out.status.success(),"Private queue fixture failed");
                Ok(serde_json::from_slice(&out.stdout)?)
            };
            let packet=run(Value::Null,false)?;
            assert_eq!(packet["target"],json!(["fixture",dst,"draw",h.entries[dst].launch_id]));
            let mut q=request(&a,&b);
            q["key"]=packet["key"].clone();
            q["packet"]["instructions"]=packet["body"].clone();
            q["packet"]["output"]=packet["output"].clone();
            q["op"]=json!("queue_checked");
            q["constraint"]=json!({"models":["gpt-a","gpt-b"],"reasoning":"high"});
            frame("gpt-a");
            h.op(3,json!({"op":"acquire","id":dst}))?;
            let first=call(&mut h,&a,q)?;
            assert_eq!(first["reason"],"input_held");
            let lookup=json!({"op":"lookup","key":packet["key"]});
            h.pump()?;
            let held=call(&mut h,&a,lookup.clone())?;
            assert_eq!(held["reason"],"input_held");
            if scenario=="retire" {
                use std::io::{BufRead,BufReader};
                let mut child=spawn(held,false)?;
                let mut lines=BufReader::new(child.stdout.take().unwrap()).lines();
                let mut read=||->Result<Value>{
                    Ok(serde_json::from_str(&lines.next().context("Private worker exited")??)?)
                };
                for state in ["queued","cancelled"] {
                    assert_eq!(read()?,lookup);
                    let observed=call(&mut h,&a,lookup.clone())?;
                    assert_eq!(observed["status"],state);
                    assert_eq!(observed["id"],first["id"]);
                    writeln!(child.stdin.as_mut().unwrap(),"{observed}")?;
                    if state=="queued" {
                        let cancel=read()?;
                        assert_eq!(cancel,json!({"op":"cancel-queued","id":dst,"task":first["id"]}));
                        h.op(1,cancel)?;
                    }
                }
                assert_eq!(read()?,json!({"status":"retired"}));
                ensure!(child.wait()?.success(),"Target retirement failed");
                h.op(3,json!({"op":"release","id":dst}))?;
                h.op(1,json!({"op":"receive-grant","id":dst,"count":1,"minutes":5}))?;
                h.pump()?;
                assert_eq!(getinfo(&h.entries[dst]).receive_left,1);
                assert_eq!(h.db()?.query_row("SELECT count(*) FROM tasks",[],|r|r.get::<_,i64>(0))?,1);
                continue;
            }
            if revoke {
                let intent=run(held,false)?;
                assert_eq!(intent["status"],"revoked_pending");
                assert_eq!(intent["task"],first["id"]);
                let cancel=json!({"op":"cancel-queued","id":intent["window"],"task":intent["task"]});
                // Simulate a writer winning the race after the adapter read queued.
                let task=field(&intent,"task")?;
                h.db()?.execute("UPDATE tasks SET delivery_started=1 WHERE task_id=?",[task])?;
                assert!(h.op(1,cancel.clone()).is_err());
                h.db()?.execute("UPDATE tasks SET delivery_started=0 WHERE task_id=?",[task])?;
                h.op(1,cancel.clone())?;
                assert!(h.op(1,cancel).is_err());
                h.op(3,json!({"op":"release","id":dst}))?;
                h.op(1,json!({"op":"receive-grant","id":dst,"count":1,"minutes":5}))?;
                h.pump()?;
                assert_eq!(run(call(&mut h,&a,lookup)?,false)?["status"],"revoked_cancelled");
                assert_eq!(getinfo(&h.entries[dst]).receive_left,1);
                continue;
            }
            assert_eq!(run(held,false)?["delivery"],first["id"]);
            if scenario=="receipt" {
                // Simulate client acceptance without writing private text into a shell.
                h.db()?.execute("UPDATE tasks SET status='sent' WHERE task_id=?",[field(&first,"id")?])?;
                let report=json!({"op":"report","delivery":first["id"],"report":{
                    "summary":"private result","paths":["private.svg"],"checks":"ok","issues":[]}});
                let ack=call(&mut h,&b,report.clone())?;
                assert_eq!(call(&mut h,&b,report)?,ack);
                let done=call(&mut h,&a,lookup)?;
                let initial=run(done.clone(),false)?;
                if channel=="weixin" {
                    assert_eq!(initial["stats"],json!({"waiting":1}));
                    assert_eq!(initial["notifications"],0);
                    let resumed=run(done.clone(),true)?;
                    assert_eq!(resumed["stats"],json!({"accepted":1}));
                    assert_eq!(resumed["notifications"],1);
                }else{
                    assert_eq!(initial["stats"],json!({"accepted":1}));
                    assert_eq!(initial["notifications"],1);
                }
                assert_eq!(run(done,false)?,json!({"stats":{},"notifications":0}));
                continue;
            }
            frame("gpt-b");
            h.op(3,json!({"op":"release","id":dst}))?;
            assert_eq!(call(&mut h,&a,lookup.clone())?["reason"],"awaiting_grant");
            h.op(1,json!({"op":"receive-grant","id":dst,"count":1,"minutes":5}))?;
            h.pump()?;
            let end=call(&mut h,&a,lookup)?;
            assert_eq!(end["reason"],"model_changed");
            assert_eq!(run(end,false)?["status"],"failed");
            assert_eq!(getinfo(&h.entries[dst]).receive_left,1);
            assert_eq!(h.db()?.query_row("SELECT count(*) FROM tasks",[],|r|r.get::<_,i64>(0))?,1);
        }
        Ok(())
    }
    #[test]
    fn secretary_progress_keeps_bounded_launch_alerts()->Result<()> {
        let (mut h,a,b)=fixture("secretary-alerts")?;
        let id=b["session_id"].as_str().unwrap();
        h.entries.get_mut(a["session_id"].as_str().unwrap()).unwrap().info.secretary=true;
        let request=json!({"op":"workspace_status","progress":true});
        assert!(call(&mut h,&b,request.clone()).is_err());
        for _ in 0..10 {
            for (text,ticks) in [("Working (esc to interrupt)",2),("› Ask Codex to do anything",4)] {
                let s=&h.entries[id].session;
                s.parser.lock().unwrap().process(format!("\x1b[2J\x1b[H{text}").as_bytes());
                s.generation.fetch_add(1,std::sync::atomic::Ordering::Release);
                for _ in 0..ticks { h.notifications.poll(&h.entries); }
            }
        }
        let alerts=|h:&mut Hub|->Result<Value>{
            let status=call(h,&a,request.clone())?;
            let row=status["windows"].as_array().unwrap().iter()
                .find(|row|row["progress"]["window"]==id).unwrap();
            Ok(row["progress"]["recent_alerts"].clone())
        };
        let records=alerts(&mut h)?;
        assert_eq!(records.as_array().unwrap().len(),8);
        for (index,event) in records.as_array().unwrap().iter().enumerate() {
            assert_eq!(event.as_object().unwrap().len(),3);
            assert_eq!(event["sequence"],index+3);
            assert_eq!(event["kind"],"finished");
            assert!(event["at_unix"].as_u64().unwrap()>0);
        }
        assert_eq!(alerts(&mut h)?,records);
        h.entries.get_mut(id).unwrap().launch_id.push('x');
        assert_eq!(alerts(&mut h)?,json!([]));
        Ok(())
    }
    #[test]
    fn secretary_status_is_scoped_and_excludes_private_content()->Result<()>{
        let(mut h,a,b)=fixture("secretary-status")?;
        let request=json!({"op":"workspace_status","secretary":true});
        assert!(call(&mut h,&b,request.clone()).is_err());
        let src=h.entries.get_mut(a["session_id"].as_str().unwrap()).unwrap();
        src.info.secretary=true;
        src.history=None;
        assert_eq!(call(&mut h,&a,json!({"op":"help"}))?["management"][0],"workspace_status");
        let result=call(&mut h,&a,request)?;
        let progress=call(&mut h,&a,json!({"op":"workspace_status","progress":true}))?;
        assert!(progress["windows"].as_array().unwrap().iter().all(|w|w["progress"]["recent_incoming"].is_array()));
        assert!(result["windows"][0].get("progress").is_none());
        let rows=result["windows"].as_array().unwrap();
        assert!(rows.iter().any(|r|r["role"]=="draw" && r["queued"]==0));
        assert!(rows.iter().all(|r|r.get("token").is_none() && r.get("body").is_none() && r.get("cwd").is_none()));
        Ok(())
    }
    #[test]
    fn role_transfer_uses_destination_skill_policy()->Result<()> {
        let (mut h,a,b)=fixture_with_roles("skill-transfer",false)?;
        let from=field(&a,"session_id")?;
        let to=field(&b,"session_id")?;
        let root=field(&a,"launch_cwd")?;
        let other=Path::new(root).join("experiment");
        std::fs::create_dir(&other)?;
        h.entries.get_mut(to).unwrap().info.cwd=other.to_string_lossy().into_owned();
        let ledger=role_path(&h.state)?;
        let fields=["Reviewer".into(),"Verify batch".into(),"Keep originals".into()];
        crate::ledger::edit_fields(&ledger,from,&Default::default(),&fields)?;
        let context=|hub:&mut Hub,who:&Value|call(hub,who,json!({"op":"window_context"}));
        h.op(1,json!({"op":"project-skill","root":root,"set":"on"}))?;
        crate::ledger::transfer_checked(&ledger,from,to,&fields)?;
        let target=context(&mut h,&b)?;
        assert_eq!(target["role"],"Reviewer");
        assert_eq!(target["handoff"],"Keep originals");
        assert_eq!(target["skills"],json!([]));
        assert_eq!(context(&mut h,&a)?["skills"][0]["scope"],"project");
        h.op(1,json!({"op":"project-skill","root":other,"window":to,"set":"on"}))?;
        crate::ledger::transfer_checked(&ledger,to,from,&fields)?;
        assert_eq!(context(&mut h,&b)?["skills"][0]["scope"],"window");
        assert_eq!(context(&mut h,&a)?["skills"][0]["scope"],"project");
        assert!(!other.join("AI").exists() && !other.join("AGENTS.md").exists());
        Ok(())
    }
    #[test]
    fn window_context_scopes_project_skill_across_host_reopen()->Result<()> {
        let (mut h,a,b)=fixture("skill-context")?;
        let root=a["launch_cwd"].as_str().unwrap();
        let id=b["session_id"].as_str().unwrap();
        let path=Path::new(root).join("skill-context.sqlite");
        let reopen=||->Result<Connection>{
            let db=Connection::open(&path)?;
            init_task_ledger(&db)?;
            Ok(db)
        };
        h.db=Some(reopen()?);
        let skill=|h:&mut Hub,window:&str,mode:&str|h.op(1,json!({
            "op":"project-skill","root":root,"window":window,"set":mode
        }));
        let context=|h:&mut Hub,who:&Value|call(h,who,json!({"op":"window_context"}));
        assert_eq!(skill(&mut h,"","on")?["active"],true);
        assert_eq!(context(&mut h,&a)?["skills"][0]["instructions"],crate::project_skill::FILES);
        skill(&mut h,id,"off")?;
        assert_eq!(context(&mut h,&b)?["skills"],json!([]));
        h.db=Some(reopen()?);
        assert_eq!(context(&mut h,&b)?["skills"][0]["scope"],"project");
        h.entries.get_mut(id).unwrap().info.secretary=true;
        assert_eq!(context(&mut h,&b)?["skills"],json!([]));
        assert!(skill(&mut h,id,"on").is_err());
        let e=h.entries.get_mut(id).unwrap();
        e.info.secretary=false;
        e.info.cwd=Path::new(root).join("state").display().to_string();
        assert!(skill(&mut h,id,"on").is_err());
        assert_eq!(context(&mut h,&b)?["skills"],json!([]));
        Ok(())
    }
    #[test]
    fn window_context_reads_own_current_fields()->Result<()>{
        let(mut h,a,b)=fixture("window-context")?;
        let id=a["session_id"].as_str().unwrap();
        h.entries.get_mut(id).unwrap().history=None;
        let path=role_path(&h.state)?;
        let old=crate::ledger::snapshot(&path,id)?;
        crate::ledger::edit_fields(&path,id,&old,&["lead".into(),"review".into(),"verify".into()])?;
        let row=call(&mut h,&a,json!({"op":"window_context"}))?;
        assert_eq!(row["task"],"review");
        let root=h.entries[id].info.cwd.clone();
        h.op(1,json!({"op":"project-skill","root":root,"set":"toggle"}))?;
        assert_eq!(call(&mut h,&a,json!({"op":"window_context"}))?["skills"][0]["scope"],"project");
        h.op(1,json!({"op":"project-skill","root":root,"window":id,"set":"toggle"}))?;
        assert_eq!(call(&mut h,&a,json!({"op":"window_context"}))?["skills"],json!([]));
        assert!(h.op(1,json!({"op":"project-skill","root":"other","window":id,"set":"on"})).is_err());
        assert_eq!(row["handoff"],"verify");
        assert_eq!(row["verified_resume"],false);
        assert!(row.get("token").is_none());
        assert!(call(&mut h,&a,json!({"op":"window_context","to":b})).is_err());
        Ok(())
    }
    #[test]
    fn new_window_can_label_only_itself()->Result<()>{
        let(mut h,a,b)=fixture("local-role")?;
        let id=a["session_id"].as_str().unwrap();
        h.entries.get_mut(id).unwrap().history=None;
        let db=role_path(&h.state)?;
        Connection::open(&db)?.execute("DELETE FROM notes WHERE identity=?",[id])?;
        assert_eq!(call(&mut h,&a,json!({"op":"help"}))?["verified_resume"],false);
        assert!(call(&mut h,&a,json!({"op":"agents"})).is_err());
        assert!(call(&mut h,&a,json!({"op":"set_role","role":"bad","to":b})).is_err());
        for _ in 0..2{
            assert_eq!(call(&mut h,&a,json!({"op":"set_role","role":"设计文档负责人"}))?["role"],"设计文档负责人");
        }
        let context=call(&mut h,&a,json!({"op":"window_context"}))?;
        assert!(context["capabilities"].as_array().unwrap().contains(&json!("set_role")));
        assert_eq!(context["role"],call(&mut h,&a,json!({"op":"role"}))?["role"]);
        assert!(call(&mut h,&a,json!({"op":"set_role","role":"replacement"})).is_err());
        assert_eq!(call(&mut h,&a,json!({"op":"role"}))?["role"],"设计文档负责人");
        assert_eq!(call(&mut h,&b,json!({"op":"role"}))?["role"],"draw");
        Ok(())
    }

    fn request(a:&Value,b:&Value)->Value{
        json!({"op":"queue","key":"digest","from":a,"to":b,"packet":{"task_id":"round","nonce":"nonce","maid":{},"completion":{}}})
    }
    #[test] fn transaction_rolls_back_and_restart_freezes_old_binding()->Result<()>{
        let(mut h,a,b)=fixture("atomic")?;
        let file=Path::new(&h.state).join("test.sqlite3");
        let db=Connection::open(&file)?;
        init_task_ledger(&db)?;
        h.db=Some(db);
        let who=|h:&Hub,w:&Value|identity(h.db().unwrap(),&h.entries[w["session_id"].as_str().unwrap()]);
        let a=who(&h,&a)?;
        let b=who(&h,&b)?;
        let mut q=request(&a,&b);
        q["op"]=json!("queue_checked");
        q["constraint"]=json!({"models":["gpt-b"]});
        h.entries[b["session_id"].as_str().unwrap()].session.parser.lock().unwrap()
            .process("\x1b[2J\x1b[H› Ask Codex to do anything\r\ngpt-b high · 80% left".as_bytes());
        h.db()?.execute_batch("CREATE TEMP TRIGGER fail_insert BEFORE INSERT ON bridge BEGIN SELECT RAISE(ABORT,'test'); END;")?;
        assert!(call(&mut h,&a,q.clone()).is_err());
        assert_eq!(h.db()?.query_row("SELECT count(*) FROM tasks",[],|r|r.get::<_,i64>(0))?,0);
        h.db()?.execute_batch("DROP TRIGGER fail_insert")?;
        let saved=call(&mut h,&a,q.clone())?;
        assert_eq!(saved["reason"],"awaiting_grant");
        let db=Connection::open(&file)?;
        init_task_ledger(&db)?;
        h.db=Some(db);
        assert_ne!(who(&h,&a)?,a);
        h.pump()?;
        let record=call(&mut h,&a,json!({"op":"lookup","key":"digest"}))?;
        assert_eq!(record["id"],saved["id"]);
        assert_eq!(record["status"],"failed");
        assert_eq!(record["reason"],"binding_changed");
        assert!(record.get("preflight").is_none());
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    #[ignore="requires Claude Code, isolated profile, no input or remote model"]
    fn claude_trust_offline()->Result<()>{
        let (mut h,a,b)=fixture("claude-trust")?;
        let id=field(&b,"session_id")?;
        let base=Path::new(&h.state);
        let project=base.join("empty-project");
        let profile=base.join("profile");
        std::fs::create_dir(&project)?;
        std::fs::create_dir(&profile)?;
        std::fs::write(profile.join(".claude.json"),json!({
            "hasCompletedOnboarding":true,"theme":"dark","lastOnboardingVersion":"2.1.348",
            "customApiKeyResponses":{"approved":["offline-fixture"],"rejected":[]}
        }).to_string())?;
        let home=profile.to_str().context("Invalid profile")?;
        let local="http://127.0.0.1:1";
        let s=crate::session::Session::spawn_with_args(&project,"claude",36,120,Some(true),
            &[("HOME",home),("USERPROFILE",home),("APPDATA",home),("LOCALAPPDATA",home),
              ("CLAUDE_CONFIG_DIR",home),("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC","1"),
              ("ANTHROPIC_BASE_URL",local),("ANTHROPIC_API_KEY","offline-fixture"),
              ("ANTHROPIC_AUTH_TOKEN",""),("CLAUDE_CODE_OAUTH_TOKEN",""),
              ("HTTP_PROXY",local),("HTTPS_PROXY",local)],&["--strict-mcp-config"])?;
        let entry=h.entries.get_mut(id).unwrap();
        entry.info.kind="claude".into();
        entry.info.cwd=project.display().to_string();
        entry.history=None;
        entry.session=s;
        h.entries.get_mut(field(&a,"session_id")?).unwrap().info.secretary=true;
        let to=recipient(&call(&mut h,&a,json!({"op":"contacts"}))?,"draw")?;
        let queued=call(&mut h,&a,json!({"op":"message","key":"trust","to":to,"body":"fixture"}))?;
        for (rows,cols) in [(36,120),(24,84),(48,160)] {
            let s=&h.entries[id].session;
            s.resize(rows,cols)?;
            let until=Instant::now()+Duration::from_secs(12);
            loop {
                thread::sleep(Duration::from_millis(300));
                let p=s.parser.lock().unwrap();
                if target_hint("claude",p.screen())==Some("project_trust"){break}
                let text=p.screen().contents().to_lowercase();
                ensure!(s.alive() && Instant::now()<until,
                    "No trust probe at {cols}: markers {:?}",["trust","onboarding","login","api key","theme","error","exit","confirm","cancel"].iter().filter(|m|text.contains(**m)).collect::<Vec<_>>());
            }
            assert!(h.op(1,json!({"op":"receive-grant","id":id,"count":1,"minutes":5})).is_err());
            let row=call(&mut h,&a,json!({"op":"lookup","key":"trust"}))?;
            assert_eq!(row["id"],queued["id"]);
            assert_eq!(row["status"],"queued");
            assert_eq!(row["reason"],"project_trust");
        }
        Ok(())
    }
    #[test]
    fn claude_message_access_does_not_enable_workflow()->Result<()>{
        let (mut h,a,b)=fixture("claude-msg")?;
        let id=b["session_id"].as_str().unwrap();
        let e=h.entries.get_mut(id).unwrap();
        e.info.kind="claude".into();
        e.history.as_mut().unwrap().client=Client::Claude;
        let target=identity(h.db()?,&h.entries[id])?;
        let list=call(&mut h,&a,json!({"op":"contacts"}))?;
        assert_eq!(recipient(&list,"draw")?,target);
        assert!(call(&mut h,&a,request(&a,&target)).is_err());
        let msg=json!({"op":"message","key":"claude-manual","to":target,"body":"status"});
        let queued=call(&mut h,&a,msg)?;
        assert_eq!(queued["reason"],"awaiting_grant");
        // Observe the granted state before receive-grant would pump the queue.
        h.entries.get_mut(id).unwrap().grant=Some(ReceiveGrant{left:1,expires:None,explicit:true,sent:None});
        let query=json!({"op":"lookup","key":"claude-manual"});
        assert_eq!(call(&mut h,&a,query.clone())?["reason"],"");
        let parser=h.entries[id].session.parser.clone();
        parser.lock().unwrap().process("\x1b[2J\x1b[H❯ No, exit\r\nYes, I trust this folder\r\nEnter to confirm · Esc to cancel".as_bytes());
        let blocked=call(&mut h,&a,query)?;
        assert_eq!(blocked["reason"],"project_trust");
        assert_eq!(blocked["id"],queued["id"]);
        h.pump()?;
        assert!(h.entries[id].grant.is_none());
        assert_eq!(call(&mut h,&a,json!({"op":"lookup","key":"claude-manual"}))?["reason"],"project_trust");
        parser.lock().unwrap().process(b"\x1b[2J\x1b[H");
        assert_eq!(call(&mut h,&a,json!({"op":"lookup","key":"claude-manual"}))?["reason"],"awaiting_grant");
        h.op(1,json!({"op":"receive-grant","id":id,"count":1,"minutes":5}))?;
        for _ in 0..100 {
            h.pump()?;
            if call(&mut h,&a,json!({"op":"lookup","key":"claude-manual"}))?["status"]=="delivered"{break}
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(call(&mut h,&a,json!({"op":"lookup","key":"claude-manual"}))?["status"],"delivered");
        assert!(call(&mut h,&a,request(&a,&target)).is_err());
        Ok(())
    }
    #[test] fn identity_is_authenticated_scoped_and_rechecked()->Result<()>{
        let(mut h,a,b)=fixture("binding")?;
        let q=request(&a,&b);
        assert_eq!(call(&mut h,&a,json!({"op":"caller"}))?,a);
        assert!(call(&mut h,&b,q.clone()).is_err());
        let id=b["session_id"].as_str().unwrap();
        h.entries.get_mut(id).unwrap().info.cwd.push_str("-other");
        assert_eq!(call(&mut h,&a,json!({"op":"agents"}))?.as_array().unwrap().len(),1);
        assert!(call(&mut h,&a,q.clone()).is_err());
        h.entries.get_mut(id).unwrap().info.cwd=b["launch_cwd"].as_str().unwrap().into();
        let task=call(&mut h,&a,q.clone())?;
        assert_eq!(call(&mut h,&a,q.clone())?,task);
        let mut conflict=q.clone();
        conflict["packet"]["nonce"]=json!("different");
        assert!(call(&mut h,&a,conflict).is_err());
        assert!(call(&mut h,&b,json!({"op":"lookup","key":"digest"}))?.is_null());
        h.entries.get_mut(id).unwrap().history.as_mut().unwrap().id="changed".into();
        h.pump()?;
        assert_eq!(call(&mut h,&a,q)?["reason"],"binding_changed");
        Ok(())
    }

    #[test]
    fn constrained_notice_survives_cancellation_and_host_restart_without_replay()->Result<()>{
        let(mut h,a,b)=fixture("notice-restart")?;
        let state=std::path::PathBuf::from(&h.state);
        let file=state.join("window-tasks.sqlite3");
        let db=Connection::open(&file)?;
        init_task_ledger(&db)?;
        h.db=Some(db);
        let current=|w:&Value|identity(h.db().unwrap(),&h.entries[w["session_id"].as_str().unwrap()]);
        let (a,b)=(current(&a)?,current(&b)?);
        let id=a["session_id"].as_str().unwrap();
        let parser=h.entries[id].session.parser.clone();
        h.entries.get_mut(id).unwrap().writer=Some(1);
        for event in ["reviewed","pending"]{
            let mut req=request(&a,&b);
            req["key"]=json!(event);
            req["packet"]["task_id"]=json!(event);
            let task=call(&mut h,&a,req)?;
            h.db()?.execute("UPDATE tasks SET status='sent' WHERE task_id=?",[task["id"].as_str().unwrap()])?;
            call(&mut h,&b,json!({"op":"report","delivery":task["id"],"report":{"summary":"ok","paths":["drawing"],"issues":[],"checks":"ok"}}))?;
            parser.lock().unwrap().process("\x1b[2J\x1b[H>\r\n? for shortcuts    auto · Gemini 4 Neon · medium".as_bytes());
            let notice=json!({"op":"notify","task":event,"event":event,"lead":a,
                "constraint":{"models":["Gemini 4 Neon"],"reasoning":"medium"}});
            assert_eq!(call(&mut h,&a,notice.clone())?["reason"],"input_held");
            let mut changed=notice.clone();
            changed.as_object_mut().unwrap().remove("constraint");
            assert!(call(&mut h,&a,changed).is_err());
            if event=="reviewed"{
                let dismiss=json!({"op":"dismiss_notice","task":event,"event":event,"lead":a});
                assert_eq!(call(&mut h,&a,dismiss)?["status"],"cancelled");
            }
            assert_eq!(call(&mut h,&a,notice)?["status"],if event=="reviewed"{"cancelled"}else{"queued"});
        }
        drop(h);
        let mut server=crate::host::tests::fixture(&state,false);
        let host=crate::host::tests::ready(&state);
        host.stop_if_idle()?;
        assert!(server.wait()?.success());
        let db=Connection::open(file)?;
        for (key,status,reason) in [("reviewed","cancelled","already_reviewed"),("pending","failed","host_restarted")]{
            let count:i64=db.query_row("SELECT count(*) FROM bridge b JOIN tasks t ON b.delivery=t.task_id
                WHERE b.external_key=? AND b.notice=1 AND t.status=? AND t.failure_reason=? AND t.delivery_started=0",
                params![key,status,reason],|r|r.get(0))?;
            assert_eq!(count,1);
        }
        assert_eq!(db.query_row("SELECT count(*) FROM bridge_reports",[],|r|r.get::<_,i64>(0))?,2);
        Ok(())
    }

    #[test]
    fn reviewer_notice_rechecks_model_before_consuming_grant()->Result<()>{
        let (mut h,a,b)=fixture("notice-model")?;
        let task=call(&mut h,&a,request(&a,&b))?;
        h.db()?.execute("UPDATE tasks SET status='sent' WHERE task_id=?",[task["id"].as_str().unwrap()])?;
        call(&mut h,&b,json!({"op":"report","delivery":task["id"],"report":{"summary":"ok","paths":["drawing"],"issues":[],"checks":"ok"}}))?;
        let notice=json!({"op":"notify","task":"round","event":"review","lead":a,
            "constraint":{"models":["Gemini 4 Neon"],"reasoning":"medium"}});
        let id=a["session_id"].as_str().unwrap();
        let parser=h.entries[id].session.parser.clone();
        let set=|model:&str|parser.lock().unwrap().process(format!("\x1b[2J\x1b[H>\r\n? for shortcuts    auto · {model} · medium").as_bytes());
        set("Gemini 4 Hydrogen");
        assert_eq!(call(&mut h,&a,notice.clone()).unwrap_err().to_string(),"model_mismatch");
        set("Gemini 4 Neon");
        assert_eq!(call(&mut h,&a,notice.clone())?["status"],"queued");
        set("Gemini 4 Hydrogen");
        h.entries.get_mut(id).unwrap().grant=Some(ReceiveGrant{left:1,expires:None,explicit:true,sent:None});
        h.pump()?;
        let row=call(&mut h,&a,notice)?;
        assert_eq!(row["status"],"failed");
        assert_eq!(row["reason"],"model_mismatch");
        assert_eq!(h.entries[id].grant.as_ref().unwrap().left,1);
        assert!(h.entries[id].delivery.is_none());
        Ok(())
    }

    #[test]
    fn only_owner_can_dismiss_matching_unsent_notice()->Result<()> {
        let (mut h,a,b)=fixture("dismiss")?;
        let task=call(&mut h,&a,request(&a,&b))?;
        h.db()?.execute("UPDATE tasks SET status='sent' WHERE task_id=?",[task["id"].as_str().unwrap()])?;
        call(&mut h,&b,json!({"op":"report","delivery":task["id"],"report":{"summary":"ok","paths":["drawing"],"issues":[],"checks":"ok"}}))?;
        let notice=json!({"op":"notify","task":"round","event":"event","lead":a});
        let mut dismiss=json!({"op":"dismiss_notice","task":"wrong","event":"event","lead":a});
        call(&mut h,&a,notice.clone())?;
        assert!(call(&mut h,&a,dismiss.clone()).is_err());
        dismiss["task"]=json!("round");
        assert!(call(&mut h,&b,dismiss.clone()).is_err());
        h.db()?.execute("UPDATE tasks SET delivery_started=1 WHERE mode='notice'",[])?;
        assert_eq!(call(&mut h,&a,dismiss.clone())?["status"],"queued");
        h.db()?.execute("UPDATE tasks SET delivery_started=0 WHERE mode='notice'",[])?;
        assert_eq!(call(&mut h,&a,dismiss.clone())?["status"],"cancelled");
        assert_eq!(call(&mut h,&a,dismiss)?["reason"],"already_reviewed");
        assert_eq!(call(&mut h,&a,notice)?["status"],"cancelled");
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires two isolated Codex reviewers and local loopback providers"]
    fn parallel_project_notices_offline()->Result<()> {
        let (mut h,a,b)=fixture("parallel-notices")?;
        let mut projects=Vec::new();
        for (index,lead) in [&a,&b].into_iter().enumerate() {
            let id=field(lead,"session_id")?;
            let (home,key)=resume_peer(&mut h,id,&format!("review-{index}"),Duration::from_secs(75))?;
            let who=identity(h.db()?,&h.entries[id])?;
            let dir=field(&who,"launch_cwd")?;
            let row=h.op(1,json!({"op":"create","kind":"shell","cwd":dir,"rows":12,"cols":80}))?;
            let worker=field(&row,"id")?;
            let e=h.entries.get_mut(worker).unwrap();
            e.info.kind="codex".into();
            e.history=Some(Key{client:Client::Codex,id:format!("worker-{index}"),log:None});
            e.grant=None;
            crate::ledger::edit_fields(&role_path(&h.state)?,worker,&Default::default(),
                &["Illustrator".into(),String::new(),String::new()])?;
            let other=identity(h.db()?,&h.entries[worker])?;
            let task=call(&mut h,&who,request(&who,&other))?;
            h.db()?.execute("UPDATE tasks SET status='sent' WHERE task_id=?",[field(&task,"id")?])?;
            call(&mut h,&other,json!({"op":"report","delivery":task["id"],
                "report":{"summary":"ready","paths":["drawing"],"issues":[],"checks":"ok"}}))?;
            let notice=json!({"op":"notify","task":"round","event":"same-event","lead":who});
            projects.push((who,notice,home.join("sessions").join(key.log.context("Missing log")?)));
        }
        let (held,first,held_log)=&projects[0];
        let (free,second,free_log)=&projects[1];
        assert_ne!(held["launch_cwd"],free["launch_cwd"]);
        h.op(3,json!({"op":"ready","id":held["session_id"]}))?;
        h.op(3,json!({"op":"acquire","id":held["session_id"]}))?;
        assert_eq!(call(&mut h,held,first.clone())?["reason"],"input_held");
        assert_eq!(call(&mut h,free,second.clone())?["reason"],"awaiting_grant");
        h.op(3,json!({"op":"ready","id":free["session_id"]}))?;
        let deadline=Instant::now()+Duration::from_secs(18);
        loop {
            h.pump()?;
            let status=call(&mut h,free,second.clone())?;
            if status["status"]=="sent" && std::fs::read_to_string(free_log)?.contains("Offline fixture reply"){break}
            ensure!(Instant::now()<deadline,"Free reviewer: {status}");
            thread::sleep(Duration::from_millis(80));
        }
        assert_eq!(call(&mut h,held,first.clone())?["reason"],"input_held");
        let dismiss=json!({"op":"dismiss_notice","task":"round","event":"same-event","lead":held});
        assert!(call(&mut h,free,dismiss.clone()).is_err());
        assert_eq!(call(&mut h,held,dismiss)?["status"],"cancelled");
        h.op(3,json!({"op":"release","id":held["session_id"]}))?;
        h.pump()?;
        assert_eq!(call(&mut h,held,first.clone())?["status"],"cancelled");
        assert_eq!(call(&mut h,free,second.clone())?["status"],"sent");
        assert!(!std::fs::read_to_string(held_log)?.contains("same-event"));
        assert!(std::fs::read_to_string(free_log)?.contains("same-event"));
        assert_eq!(h.db()?.query_row("SELECT count(*) FROM tasks WHERE mode='notice'",[],|r|r.get::<_,i64>(0))?,2);
        Ok(())
    }

    #[test] fn receipt_replay_and_busy_notification()->Result<()>{
        let(mut h,a,b)=fixture("report")?;
        let task=call(&mut h,&a,request(&a,&b))?;
        let mut report=json!({"op":"report","delivery":task["id"],"report":{"summary":"tested","paths":["drawing"],"issues":[],"checks":"ok"}});
        assert!(call(&mut h,&b,report.clone()).is_err());
        h.db()?.execute("UPDATE tasks SET status='sent'",[])?;
        assert!(call(&mut h,&a,report.clone()).is_err());
        let token=h.entries[b["session_id"].as_str().unwrap()].token.clone();
        assert!(h.op(1,json!({"op":"reply","token":token,"task":task["id"],"summary":"bypass"})).is_err());
        let result=call(&mut h,&b,report.clone())?;
        assert_eq!(call(&mut h,&b,report.clone())?,result);
        report["report"]["summary"]=json!("changed");
        assert!(call(&mut h,&b,report).is_err());
        assert_eq!(call(&mut h,&a,json!({"op":"lookup","key":"digest"}))?["report"]["summary"],"tested");
        assert_eq!(call(&mut h,&a,json!({"op":"events","after":0}))?[0]["seq"],result["seq"]);
        assert_eq!(call(&mut h,&a,json!({"op":"events","after":result["seq"]}))?,json!([]));
        let n=json!({"op":"notify","task":"round","event":"event","lead":a});
        let id=a["session_id"].as_str().unwrap();
        h.entries.get_mut(id).unwrap().writer=Some(1);
        assert_eq!(call(&mut h,&a,n.clone())?["reason"],"input_held");
        h.pump()?;
        assert_eq!(call(&mut h,&a,n.clone())?["status"],"queued");
        let delivery:String=h.db()?.query_row("UPDATE tasks SET delivery_started=1 WHERE status='queued' RETURNING task_id",[],|r|r.get(0))?;
        let(tx,ack)=std::sync::mpsc::channel();
        h.entries.get_mut(id).unwrap().delivery=Some(TrackedDelivery{task:delivery,ack,result:None});
        tx.send(Submission::Submitted).unwrap();
        h.pump()?;
        assert_eq!(call(&mut h,&a,n)?["status"],"sent");
        assert_eq!(h.db()?.query_row("SELECT count(*) FROM tasks WHERE status='done'",[],|r|r.get::<_,i64>(0))?,2);
        Ok(())
    }
