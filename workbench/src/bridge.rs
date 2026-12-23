//! Window-authenticated local JSON API. The caller never supplies its own credential.
use super::*;
#[path="model_gate.rs"]
pub(crate) mod gate;
use rusqlite::{params, Connection, OptionalExtension};

fn recipient(list:&Value, role:&str)->Result<Value>{
    let mut found=list.as_array().context("Invalid contacts")?.iter().filter(|c|c["role"]==role);
    let target=found.next().context("No permitted contact with this role")?;
    ensure!(found.next().is_none(),"Ambiguous role. Use the exact contact identity via bridge.");
    field(&target["identity"],"session_id")?;
    Ok(target["identity"].clone())
}
#[test]
fn message_role_requires_one_contact(){
    let c=json!({"role":"draw","identity":{"session_id":"one"}});
    assert_eq!(recipient(&json!([c]),"draw").unwrap(),c["identity"]);
    assert!(recipient(&json!([c,c]),"draw").is_err());
    assert!(recipient(&json!([]),"draw").is_err());
}

fn message_file_text(s:&str)->Result<&str>{
    let s=s.strip_prefix('\u{feff}').unwrap_or(s);
    let line=s.strip_suffix("\r\n").or_else(||s.strip_suffix('\n')).unwrap_or(s);
    ensure!(!line.trim().is_empty() && !line.chars().any(char::is_control),
        "Use one non-empty line of text in --body-file");
    Ok(line)
}

#[test]
fn message_file_accepts_windows_utf8_without_submitting_extra_lines(){
    for s in ["已就绪","\u{feff}已就绪\r\n","已就绪\n"] {
        assert_eq!(message_file_text(s).unwrap(),"已就绪");
    }
    for s in ["\u{feff}\r\n","one\r\ntwo\r\n","one\n\n","one\x1b"] {
        assert!(message_file_text(s).is_err());
    }
}

pub(crate) fn msg(mut args:Vec<String>)->Result<()>{
    const HELP:&str="maid msg contacts\nmaid msg send ROLE --key KEY (--body TEXT | --body-file UTF8_FILE) [--wait SECONDS]\nmaid msg lookup KEY [--wait SECONDS]\nmaid msg setup-agy (register or update the user-level maid_receipts MCP server)";
    if args.is_empty() || matches!(args[0].as_str(),"--help"|"-h"){println!("{HELP}");return Ok(())}
    if args==["setup-agy"]{
        let status=std::process::Command::new("agy.exe")
            .args(["mcp","add","maid_receipts","--"]).arg(std::env::current_exe()?).arg("--receipt-tool")
            .env_remove("MAID_REPLY_TOKEN").env_remove("MAID_REPLY_STATE").status()?;
        ensure!(status.success(),"AGY registration failed");
        return Ok(())
    }
    let wait=if args.len()>=4 && args[args.len()-2]=="--wait"{
        let n=args.pop().unwrap().parse::<u64>()?;
        args.pop();
        ensure!(n<=300,"Maximum wait is 300 seconds");
        n
    }else{0};
    let state=std::env::var("MAID_REPLY_STATE").context("Run inside a MAID conversation")?;
    let token=std::env::var("MAID_REPLY_TOKEN").context("Missing window credential")?;
    let call=|q|submit(&state,&token,q);
    let contacts=||call(json!({"op":"contacts"}));
    let (key,mut res)=match args.as_slice(){
        [cmd] if cmd=="contacts"=>{println!("{}",contacts()?);return Ok(())},
        [cmd,k] if cmd=="lookup"=>(k,call(json!({"op":"lookup","key":k}))?),
        [cmd,role,flag,k,opt,val] if cmd=="send" && flag=="--key"=>{
            let body=match opt.as_str(){
                "--body"=>val.clone(),
                "--body-file"=>{
                    let mut s=String::new();
                    std::fs::File::open(val)?.take(65537).read_to_string(&mut s)?;
                    ensure!(s.len()<=65536,"Message file too large");
                    message_file_text(&s)?.to_owned()
                },
                _=>bail!("{HELP}"),
            };
            let to=recipient(&contacts()?,role)?;
            (k,call(json!({"op":"message","key":k,"to":to,"body":body}))?)
        }
        _=>bail!("{HELP}"),
    };
    let until=std::time::Instant::now()+std::time::Duration::from_secs(wait);
    while res["status"]=="queued" && std::time::Instant::now()<until{
        std::thread::sleep(std::time::Duration::from_millis(400));
        res=call(json!({"op":"lookup","key":key}))?;
    }
    println!("{res}");
    if wait>0 {ensure!(res["status"]=="delivered","Delivery unconfirmed. Check maid msg lookup with the original key.")}
    Ok(())
}

pub(crate) fn cli() -> Result<()> {
    if let Err(error)=run_cli(){
        let message=error.to_string();
        let code=match message.as_str(){
            m @ ("model_unknown"|"model_mismatch"|"reasoning_unknown"|"reasoning_mismatch")=>m,
            "Idempotency conflict"|"Conflicting report"|"Target binding changed"|"Not awaiting report"=>"conflict",
            "Run inside a MAID conversation"|"Missing window credential"|"Expired window credential"|"Wrong caller or target"|"Wrong reviewer"|"Different projects"|"No verified resume identity"=>"unauthorized",
            "Bridge request exceeds 65536 bytes"|"Request too large"|"Unknown bridge operation"|"Incomplete task"=>"invalid_request",
            m if m.starts_with("Invalid ")||m.starts_with("Missing bridge")=>"invalid_request",
            _ if error.is::<std::io::Error>() || message=="Host unavailable"=>"unavailable",
            _=>"rejected",
        };
        eprintln!("{}",json!({"code":code,"retryable":code=="unavailable","message":message}));
        std::process::exit(1);
    }
    Ok(())
}

fn run_cli() -> Result<()> {
    let mut bytes=Vec::new();
    std::io::stdin().take(65537).read_to_end(&mut bytes)?;
    ensure!(bytes.len()<=65536,"Bridge request exceeds 65536 bytes");
    let request:Value=serde_json::from_slice(&bytes).context("Invalid bridge JSON")?;
    let state=std::env::var("MAID_REPLY_STATE").context("Run inside a MAID conversation")?;
    let token=std::env::var("MAID_REPLY_TOKEN").context("Missing window credential")?;
    let response=submit(&state,&token,request)?;
    println!("{response}");
    Ok(())
}

pub(crate) fn submit(state:&str,token:&str,request:Value)->Result<Value>{
    let host=Host::negotiated_existing(Path::new(state)).context("Host unavailable")?;
    ensure!(!host.skew,SKEW_NOTE);
    host.rpc(json!({"op":"bridge","token":token,"request":request}))
}

pub(super) fn init(db:&Connection)->Result<()>{
    db.execute_batch("CREATE TABLE IF NOT EXISTS bridge(
        delivery TEXT PRIMARY KEY, owner TEXT NOT NULL, external_key TEXT NOT NULL,
        notice INTEGER NOT NULL, request TEXT NOT NULL, snapshot TEXT NOT NULL,
        UNIQUE(owner,notice,external_key));
        CREATE TABLE IF NOT EXISTS bridge_reports(
        seq INTEGER PRIMARY KEY AUTOINCREMENT, delivery TEXT UNIQUE NOT NULL, report TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS bridge_pins(delivery TEXT PRIMARY KEY, observed TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS bridge_observations(delivery TEXT PRIMARY KEY, observed TEXT NOT NULL, at INTEGER NOT NULL);
        CREATE TEMP TABLE IF NOT EXISTS bridge_instance(id TEXT);
        INSERT INTO bridge_instance SELECT lower(hex(randomblob(16))) WHERE NOT EXISTS(SELECT 1 FROM bridge_instance);")?;
    Ok(())
}

fn identity(db:&Connection,e:&Entry)->Result<Value>{
    let key=e.history.as_ref().context("No verified resume identity")?;
    ensure!(key.client.kind()==e.info.kind && !key.id.is_empty(),"Invalid resume identity");
    let host:String=db.query_row("SELECT id FROM bridge_instance",[],|r|r.get(0))?;
    Ok(json!({"kind":e.info.kind,"launch_cwd":e.info.cwd,"conversation_id":key.id,
        "branch_id":key.id,"session_id":e.info.id,"host_id":host,"launch_id":e.launch_id}))
}

// Chosen by the launching frontend, never by an incoming bridge request.
pub(super) static INDEX:std::sync::OnceLock<std::path::PathBuf>=std::sync::OnceLock::new();
pub(crate) fn configure_index(path:&Path)->Result<()>{
    INDEX.set(std::path::absolute(path)?).map_err(|_|anyhow!("Index already set"))
}
pub(super) fn check_secretary_folder(root:&Path)->Result<()>{
    if let Some(index)=INDEX.get(){crate::projects::check_secretary_root(index,root)?;}
    Ok(())
}
static LEDGER:std::sync::OnceLock<std::path::PathBuf>=std::sync::OnceLock::new();
pub(crate) fn configure(path:&Path)->Result<()>{
    LEDGER.set(std::path::absolute(path)?).map_err(|_|anyhow!("Role ledger already set"))
}
pub(super) fn configure_child(cmd:&mut std::process::Command){
    cmd.env_remove("MAID_HOST_ROLES_DB").env_remove("MAID_HOST_INDEX");
    if let Some(path)=INDEX.get(){cmd.env("MAID_HOST_INDEX",path);}
    if let Some(path)=LEDGER.get(){cmd.env("MAID_HOST_ROLES_DB",path);}
}

pub(super) fn role_path(state:&str)->Result<std::path::PathBuf>{
    if let Some(path)=LEDGER.get(){return Ok(path.clone())}
    let root=Path::new(state).parent().context("Missing workspace")?;
    Ok(root.join("roles.sqlite3"))
}
fn role(state:&str,e:&Entry)->Result<String>{
    crate::ledger::role(&role_path(state)?,&e.info.id)
}

fn blocker(db:&Connection,e:&Entry,message:bool)->Result<&'static str>{
    if let Some(reason)=window_blocker(db,e,message,e.session.alive())?{return Ok(reason)}
    let parser=e.session.parser.try_lock().ok();
    let screen=parser.as_ref().map(|p|p.screen());
    let info=info_from_screen(e,screen);
    blocker_from_screen(e,message,&info,screen)
}

fn window_blocker(db:&Connection,e:&Entry,message:bool,alive:bool)->Result<Option<&'static str>>{
    if !alive{return Ok(Some("exited"))}
    let allowed=if message {messaging(e)} else {supported(e)};
    if !allowed{return Ok(Some("unsupported_client"))}
    if e.quit.in_progress(){return Ok(Some("upgrading"))}
    if e.writer.is_some(){return Ok(Some("input_held"))}
    if e.delivery.is_some() || e.session.submitting(){return Ok(Some("submitting"))}
    if !message && db.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE to_window=? AND status='sent' AND mode='awo')",[&e.info.id],|r|r.get::<_,bool>(0))?{return Ok(Some("awaiting_receipt"))}
    Ok(None)
}

fn blocker_from_screen(e:&Entry,message:bool,info:&Info,screen:Option<&vt100::Screen>)->Result<&'static str>{
    if !info.alive{return Ok("exited")}
    if e.info.policy==Policy::Disabled{return Ok("disabled")}
    // A startup prompt can prevent the user from granting receipt at all.
    // Surface that prerequisite even after the host has cleared the grant.
    let hint=screen.and_then(|s|target_hint(&e.info.kind,s));
    if message {
        if let Some(reason)=hint.filter(|code|crate::adapters::grant_effect(code)==Some(crate::adapters::GrantEffect::Reset)){
            return Ok(reason)
        }
    }
    if !(message && e.info.policy.automatic(&e.info.kind)) && info.receive_left==0{return Ok("awaiting_grant")}
    let Some(screen)=screen else{return Ok("refreshing_screen")};
    if let Some(reason)=hint{return Ok(reason)}
    // Manual-only clients without an editor probe follow the host pump's
    // explicit grant and startup checks, not an impossible prompt test.
    if !needs_empty_dispatch_prompt(&e.info.kind) && !e.info.policy.automatic(&e.info.kind){
        return Ok("")
    }
    if !e.session.manual_input_observed(){return Ok("waiting_for_input_echo")}
    if !empty_dispatch_prompt(&e.info.kind,screen){
        return Ok(if info.activity=="Working"{"busy"}else{"waiting_for_prompt"})
    }
    Ok("")
}

fn observation(e:&Entry)->Value{
    e.session.parser.lock().map(|p|gate::observe(&e.info.kind,p.screen())).unwrap_or(json!({"model_source":"unavailable"}))
}
pub(super) fn preflight(db:&Connection,id:&str,kind:&str,screen:&vt100::Screen)->Result<Option<Value>>{
    let rule:Option<String>=db.query_row("SELECT json_extract(request,'$.constraint') FROM bridge WHERE delivery=?",[id],|r|r.get(0))?;
    let obs=gate::observe(kind,screen);
    db.execute("INSERT OR REPLACE INTO bridge_observations VALUES(?,?,unixepoch())",params![id,obs.to_string()])?;
    if let Some(rule)=rule{
        let rule:Value=serde_json::from_str(&rule)?;
        let pinned:String=db.query_row("SELECT observed FROM bridge_pins WHERE delivery=?",[id],|r|r.get(0))?;
        let original:Value=serde_json::from_str(&pinned)?;
        let check=gate::check(&rule,&obs).and_then(|_|{
            ensure!(obs["model"]==original["model"],"model_changed");
            ensure!(obs["reasoning"]==original["reasoning"],"reasoning_changed");
            Ok(())
        });
        if let Err(err)=check{
            db.execute("UPDATE tasks SET status='failed',failure_reason=? WHERE task_id=?",params![err.to_string(),id])?;
            return Ok(None)
        }
        return Ok(Some(obs))
    }
    Ok(Some(Value::Null))
}

fn agent(h:&Hub,e:&Entry)->Result<Value>{
    let id=identity(h.db()?,e)?;
    let reason=blocker(h.db()?,e,false)?;
    let model=observation(e);
    Ok(json!({"model":model["model"],"reasoning":model["reasoning"],"model_source":model["model_source"],"role":role(&h.state,e)?,"identity":id,"readonly":!supported(e)||!e.session.alive(),
        "available":reason.is_empty(),"reason":reason,"activity":getinfo(e).activity}))
}

fn field<'a>(q:&'a Value,name:&str)->Result<&'a str>{
    let s=q[name].as_str().context("Missing bridge field")?;
    ensure!(!s.trim().is_empty() && s.len()<=256 && !s.chars().any(char::is_control),"Invalid bridge field");
    Ok(s)
}

// Observe activity and message readiness from one frame, even when input is held.
fn message_progress(db:&Connection,entry:&Entry,details:bool)->Result<(Info,&'static str)>{
    let parser=entry.session.parser.try_lock().ok();
    let screen=parser.as_ref().map(|p|p.screen());
    let info=info_from_screen(entry,screen);
    let reason=if !details {""} else if let Some(reason)=window_blocker(db,entry,true,info.alive)? {
        reason
    } else {blocker_from_screen(entry,true,&info,screen)?};
    Ok((info,reason))
}

fn lookup(h:&Hub,owner:&str,key:&str,notice:bool,request:Option<&Value>)->Result<Value>{
    let db=h.db()?;
    let row=db.query_row("SELECT b.request,b.snapshot,t.task_id,t.status,t.failure_reason,r.seq,r.report
        FROM bridge b JOIN tasks t ON t.task_id=b.delivery LEFT JOIN bridge_reports r ON r.delivery=b.delivery
        WHERE b.owner=? AND b.external_key=? AND b.notice=?",params![owner,key,notice],|r|
        Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,
            r.get::<_,String>(4)?,r.get::<_,Option<i64>>(5)?,r.get::<_,Option<String>>(6)?))).optional()?;
    let Some((saved,snapshot,id,status,reason,seq,report))=row else{return Ok(Value::Null)};
    if let Some(q)=request{ensure!(serde_json::from_str::<Value>(&saved)?==*q,"Idempotency conflict");}
    let pair:Value=serde_json::from_str(&snapshot)?;
    let mut activity=None;
    let reason=if status=="queued" && reason.is_empty(){
        let dst=field(&pair[1]["identity"],"session_id")?;
        let message=serde_json::from_str::<Value>(&saved)?["op"]=="message";
        match h.entries.get(dst){
            Some(_) if message && !message_pair(h,owner,dst).is_ok_and(|current|current==pair)=>"binding_changed".into(),
            Some(e) if message=>{
                let (info,reason)=message_progress(db,e,true)?;
                activity=Some(info.activity);
                reason.into()
            }
            Some(e)=>blocker(db,e,false)?.to_string(),
            None=>"target_closed".into()
        }
    }else{reason};
    if notice{return Ok(json!({"status":if status=="done"{"sent"}else{&status},"reason":reason}))}
    let mut result=json!({"key":key,"id":id,"from":pair[0]["identity"],"to":pair[1]["identity"],"status":status,"reason":reason});
    if status=="queued"{
        if let Some(label)=activity{result["target_activity"]=json!(label);}
        result["checked_at"]=json!(db.query_row("SELECT unixepoch()",[],|r|r.get::<_,i64>(0))?);
    }
    if let Some((obs,at))=db.query_row("SELECT observed,at FROM bridge_observations WHERE delivery=?",[&id],
        |r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?))).optional()?{
        result["preflight"]=serde_json::from_str(&obs)?;
        result["preflight"]["observed_at"]=json!(at);
    }
    if let Some(report)=report {
        result["seq"]=json!(seq);
        result["report"]=serde_json::from_str(&report)?;
    }
    Ok(result)
}


fn messaging(e:&Entry)->bool{crate::adapters::bridge_access(&e.info.kind).is_some()}
fn supported(e:&Entry)->bool{
    crate::adapters::bridge_access(&e.info.kind)==Some(crate::adapters::BridgeAccess::Workflow)
}
pub(super) fn is_delivery(db:&Connection,id:&str)->Result<bool>{
    Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM bridge WHERE delivery=?)",[id],|r|r.get(0))?)
}

fn binding(h:&Hub,id:&str)->Result<Value>{
    let e=h.entries.get(id).context("Missing window")?;
    ensure!(supported(e)&&e.session.alive()&&!e.quit.in_progress(),"Window unavailable");
    let role=role(&h.state,e)?;
    ensure!(!role.is_empty(),"Assign a MAID role first");
    Ok(json!({"identity":identity(h.db()?,e)?,"role":role}))
}
// The host designates the secretary. Editable role text never grants authority.
fn secretary_pair(h:&Hub,src:&str,dst:&str)->bool{
    src!=dst && h.entries.get(src).zip(h.entries.get(dst))
        .is_some_and(|(a,b)|a.info.secretary ^ b.info.secretary)
}
fn message_binding(h:&Hub,id:&str,global:bool,local:bool)->Result<Value>{
    let e=h.entries.get(id).context("Missing window")?;
    ensure!(messaging(e)&&e.session.alive()&&!e.quit.in_progress(),"Window unavailable");
    if !global && (!local || e.history.is_some()) {
        let role=role(&h.state,e)?;
        ensure!(!role.is_empty(),"Assign a MAID role first");
        return Ok(json!({"identity":identity(h.db()?,e)?,"role":role}))
    }
    let label=if e.info.secretary{"Secretary".to_owned()}else{
        let role=role(&h.state,e)?;
        ensure!(global || !role.trim().is_empty(),"Assign a MAID role first");
        if role.trim().is_empty(){e.info.name.clone()}else{role}
    };
    let db=h.db()?;
    let who=if e.history.is_some(){identity(db,e)?}else{
        // A live window address is not a verified workflow identity.
        let host:String=db.query_row("SELECT id FROM bridge_instance",[],|r|r.get(0))?;
        json!({"host_id":host,"session_id":id,"kind":e.info.kind,"scope":"window_message","launch_id":e.launch_id,
            "project":Path::new(&e.info.cwd).file_name().and_then(|s|s.to_str())})
    };
    Ok(json!({"identity":who,"role":label,"secretary":e.info.secretary}))
}
fn contact(h:&Hub,src:&str,dst:&str)->bool{
    if src==dst{return false}
    if secretary_pair(h,src,dst){return true}
    if h.entries.get(src).zip(h.entries.get(dst)).is_some_and(|(a,b)|a.info.cwd==b.info.cwd){return true}
    contact_pairs(h).is_ok_and(|pairs|pairs.iter().any(|[a,b]|(a==src&&b==dst)||(a==dst&&b==src)))
}
fn contact_pairs(h:&Hub)->Result<Vec<[String;2]>, &'static str>{
    let bytes=std::fs::read(Path::new(&h.state).join("message-contacts.json"))
        .map_err(|e|if e.kind()==std::io::ErrorKind::NotFound{"missing"}else{"unreadable"})?;
    serde_json::from_slice(&bytes).map_err(|_|"invalid")
}
fn message_pair(h:&Hub,src:&str,dst:&str)->Result<Value>{
    ensure!(contact(h,src,dst),"Different projects");
    ensure!(h.entries.get(dst).is_some_and(|e|e.info.policy!=Policy::Disabled),"Receiving disabled");
    let global=secretary_pair(h,src,dst);
    let local=h.entries.get(src).zip(h.entries.get(dst))
        .is_some_and(|(a,b)|!a.info.cwd.is_empty() && a.info.cwd==b.info.cwd);
    Ok(json!([message_binding(h,src,global,local)?,message_binding(h,dst,global,local)?]))
}
fn pair(h:&Hub,src:&str,dst:&str)->Result<Value>{
    let a=binding(h,src)?;
    let b=binding(h,dst)?;
    ensure!(a["identity"]["launch_cwd"]==b["identity"]["launch_cwd"],"Different projects");
    Ok(json!([a,b]))
}

// This runs under the host mutex before any PTY write. A stale binding
// becomes terminal, even if a future window acquires the same display name.
pub(super) fn check_pending(h:&Hub,db:&Connection)->Result<()>{
    let mut stmt=db.prepare_cached("SELECT delivery,from_window,to_window,snapshot,mode FROM bridge JOIN tasks ON delivery=task_id WHERE status='queued' AND delivery_started=0")?;
    let rows=stmt.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?,r.get::<_,String>(4)?)))?;
    for row in rows{
        let (id,src,dst,snapshot,mode)=row?;
        let old:Value=serde_json::from_str(&snapshot)?;
        let current=if mode=="message"{message_pair(h,&src,&dst)}else{pair(h,&src,&dst)};
        if !current.is_ok_and(|p|p==old){
            db.execute("UPDATE tasks SET status='failed',failure_reason='binding_changed' WHERE task_id=?",[id])?;
        }
    }
    Ok(())
}

fn enqueue(h:&Hub,owner:&str,q:&Value,notice:bool)->Result<Value>{
    let db=h.db()?;
    let key=field(q,if notice{"event"}else{"key"})?;
    let prior=lookup(h,owner,key,notice,Some(q))?;
    if !prior.is_null(){return Ok(prior)}
    let target=if notice {owner} else {field(&q["to"],"session_id")?};
    let message=q["op"]=="message";
    let snap=if message{message_pair(h,owner,target)?}else{pair(h,owner,target)?};
    let pin=if q["op"]=="queue_checked" || (notice && q.get("constraint").is_some()){
        let obs=observation(&h.entries[target]);
        gate::check(&q["constraint"],&obs)?;
        Some(obs)
    }else{ensure!(q.get("constraint").is_none(),"Invalid constraint operation");None};
    let tx=db.unchecked_transaction()?;
    let id:String=tx.query_row("SELECT lower(hex(randomblob(16)))",[],|r|r.get(0))?;
    let body=if message{
        ensure!(q["to"]==snap[1]["identity"],"Wrong caller or target");
        let text=q["body"].as_str().context("Invalid message")?;
        ensure!(!text.trim().is_empty(),"Invalid message");
        format!("[MAID message from {}] {}",snap[0]["role"].as_str().unwrap(),text)
    }else if notice{
        let task=field(q,"task")?;
        ensure!([task,key].iter().all(|s|s.bytes().all(|c|c.is_ascii_alphanumeric()||b"_.:-".contains(&c))),"Invalid task or event ID");
        ensure!(snap[0]["identity"]==q["lead"],"Wrong reviewer");
        let verified:bool=tx.query_row("SELECT EXISTS(SELECT 1 FROM bridge b JOIN bridge_reports r USING(delivery)
           WHERE owner=? AND notice=0 AND json_extract(request,'$.packet.task_id')=? AND json_extract(snapshot,'$[0]')=?)",
            params![owner,task,snap[0].to_string()],|r|r.get(0))?;
        ensure!(verified,"No completed delivery for this reviewer");
        format!("AWO review requested for task {task}, event {key}. Recheck the AWO ledger before review. No MAID reply needed.")
    }else{
        ensure!(owner!=target&&q["from"]==snap[0]["identity"]&&q["to"]==snap[1]["identity"],"Wrong caller or target");
        let packet=&q["packet"];
        field(packet,"task_id")?;
        field(packet,"nonce")?;
        ensure!(packet["maid"].is_object()&&packet["completion"].is_object(),"Incomplete task");
        if snap[1]["identity"]["kind"]=="codex" {
            format!("AWO task {packet} [Submit via maid_receipts awo_report tool. delivery={id}. Include summary, paths, checks and issues. Do not use ordinary reply.]")
        } else {
        format!("AWO task {packet} [Submit UTF-8 JSON to maid bridge via stdin: {{\"op\":\"report\",\"delivery\":\"{id}\",\"report\":{{\"summary\":\"...\",\"paths\":[\"...\"],\"checks\":\"...\",\"issues\":[]}}}}]")
        }
    };
    ensure!(body.len()<=16000&&!body.chars().any(char::is_control),"Invalid or oversized delivery");
    tx.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,mode) VALUES(?,?,?,?,0,?)",params![id,owner,target,body,if notice{"notice"}else if message{"message"}else{"awo"}])?;
    if let Some(pin)=pin{
        tx.execute("INSERT INTO bridge_pins VALUES(?,?)",params![id,pin.to_string()])?;
    }
    tx.execute("INSERT INTO bridge(delivery,owner,external_key,notice,request,snapshot) VALUES(?,?,?,?,?,?)",params![id,owner,key,notice,q.to_string(),snap.to_string()])?;
    tx.commit()?;
    lookup(h,owner,key,notice,None)
}

fn report(h:&Hub,owner:&str,q:&Value)->Result<Value>{
    let db=h.db()?;
    let id=field(q,"delivery")?;
    let obj=&q["report"];
    let summary=obj["summary"].as_str().context("Missing summary")?;
    ensure!(!summary.trim().is_empty()&&summary.len()<=4096&&!summary.chars().any(char::is_control)
        &&obj["paths"].as_array().is_some_and(|xs|!xs.is_empty()&&xs.iter().all(|p|p.as_str().is_some_and(|s|!s.is_empty())))
        &&(obj["checks"].is_string()||obj["checks"].is_array())&&obj["issues"].is_array()
        &&obj.to_string().len()<=32000,"Invalid report");
    let tx=db.unchecked_transaction()?;
    let snapshot:String=tx.query_row("SELECT snapshot FROM bridge JOIN tasks ON delivery=task_id WHERE delivery=? AND notice=0 AND mode='awo' AND to_window=?",params![id,owner],|r|r.get(0))?;
    ensure!(serde_json::from_str::<Value>(&snapshot)?[1]==binding(h,owner)?,"Target binding changed");
    let old:Option<(i64,String)>=tx.query_row("SELECT seq,report FROM bridge_reports WHERE delivery=?",[id],|r|Ok((r.get(0)?,r.get(1)?))).optional()?;
    let seq=if let Some((seq,old))=old{
        ensure!(serde_json::from_str::<Value>(&old)?==*obj,"Conflicting report");seq
    }else{
        let matched=h.entries[owner].delivery.as_ref().is_some_and(|d|d.task==id);
        ensure!(tx.execute("UPDATE tasks SET status='done',delivery_started=0,reply_summary=? WHERE task_id=? AND (status='sent' OR (status='queued' AND delivery_started=1 AND ?))",params![summary,id,matched])?==1,"Not awaiting report");
        tx.execute("INSERT INTO bridge_reports(delivery,report) VALUES(?,?)",params![id,obj.to_string()])?;
        tx.last_insert_rowid()
    };
    tx.commit()?;
    Ok(json!({"status":"done","id":id,"seq":seq}))
}

fn save_note(root:&Path,name:&str,text:&str)->Result<Value>{
    use std::io::Write;
    ensure!(!name.is_empty() && name.len()<=80 && name.chars().all(|c|c.is_alphanumeric()||matches!(c,'-'|'_')), "Use a short note name without paths or extensions");
    ensure!(root.is_absolute() && root.is_dir() && crate::projects::friendly_path(&root.canonicalize()?)==crate::projects::friendly_path(root),"Secretary folder changed");
    check_secretary_folder(root)?;
    let file=format!("secretary-{name}.md");
    let dest=root.join(&file);
    // Replace the directory entry without writing through links.
    let tmp=root.join(format!(".{file}.{}.tmp",std::process::id()));
    let mut out=std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    let saved=out.write_all(text.as_bytes()).and_then(|_|out.sync_all());
    drop(out);
    if let Err(e)=saved.and_then(|_|std::fs::rename(&tmp,dest)){
        let _=std::fs::remove_file(tmp);
        return Err(e.into())
    }
    Ok(json!({"file":file}))
}

pub(super) fn handle(h:&mut Hub,v:&Value)->Result<Value>{
    let token=field(v,"token")?;
    let src=h.entries.values().find(|e|!e.token.is_empty()&&e.token==token&&e.session.alive()).context("Expired window credential")?;
    let owner=src.info.id.clone();
    let q=&v["request"];
    ensure!(q.to_string().len()<=65536,"Request too large");
    let db=h.db()?;
    // Window-local metadata requires the live credential, not a resumed chat ID.
    match field(q,"op")?{
        "help"=>return Ok(json!({"window":["help","role","set_role","window_context"],
            "example":{"op":"set_role","role":"Reviewer"},
            "scope":"Role edits affect only this window. Existing roles are preserved. Use Alt+E to edit.",
            "management":if src.info.secretary {vec!["workspace_status","secretary_note"]} else {vec![]},
            "verified_resume":identity(db,src).is_ok()})),
        "window_context"=>{
            ensure!(q.as_object().is_some_and(|o|o.len()==1),"Only the current window can be queried");
            let [role,task,handoff]=crate::ledger::snapshot(&role_path(&h.state)?,&owner)?;
            let verified=identity(db,src).is_ok();
            let mut capabilities=vec!["role","set_role","window_context"];
            if src.info.secretary{capabilities.extend(["workspace_status","secretary_note"]);}
            if messaging(src){capabilities.extend(["contacts","message","lookup"]);}
            let skills=if src.info.secretary{json!([])}else{crate::project_skill::instructions(db,&src.info.cwd,&owner)?};
            let mut context=json!({"skills":skills,"project":Path::new(&src.info.cwd).file_name().and_then(|p|p.to_str()),
                "client":src.info.kind,"secretary":src.info.secretary,"role":role,"task":task,"handoff":handoff,
                "verified_resume":verified,"capabilities":capabilities});
            if src.info.secretary {
                context["management_guidance"]=json!("Handle normal MAID usage, configuration and troubleshooting yourself. Read maid --secretary-guide; check workspace_status(progress=true).message_contacts for cross-project pairs. Ask the user for missing authorization. Escalate only confirmed bugs, missing capabilities or explicit requests.");
                context["secretary_policy"]=json!({
                    "configured_launch_flags":crate::adapters::secretary_limits(&src.info.kind),
                    "write_scope":"secretary_workspace_only",
                    "client_isolation_verified":false
                });
            }
            return Ok(context)
        }
        "secretary_note"=>{
            ensure!(src.info.secretary,"Only the workspace secretary can save notes");
            ensure!(q.as_object().is_some_and(|o|o.len()==3),"Expected only op, name and text");
            return save_note(Path::new(&src.info.cwd),field(q,"name")?,field(q,"text")?)
        }
        "workspace_status"=>{
            ensure!(src.info.secretary,"Only the workspace secretary can inspect workspace status");
            let mut windows=Vec::new();
            let details=q["progress"]==true;
            for entry in h.entries.values(){
                let (info,message_blocker)=message_progress(db,entry,details)?;
                let (queued,sent):(i64,i64)=db.query_row(
                    "SELECT count(CASE WHEN status='queued' THEN 1 END),count(CASE WHEN status='sent' THEN 1 END) FROM tasks WHERE to_window=?1",
                    [&info.id],|row|Ok((row.get(0)?,row.get(1)?)))?;
                let mut row=json!({"folder":Path::new(&info.cwd).file_name().and_then(|n|n.to_str()),
                    "name":info.name,"secretary":info.secretary,"role":role(&h.state,entry)?,
                    "alive":info.alive,"activity":info.activity,"input_held":entry.writer.is_some(),
                    "queued":queued,"sent":sent});
                if details {
                    let [_,task,handoff]=crate::ledger::snapshot(&role_path(&h.state)?,&info.id)?;
                    let mut stmt=db.prepare_cached("SELECT task_id,status,failure_reason,mode FROM tasks WHERE to_window=? ORDER BY rowid DESC LIMIT 5")?;
                    let recent=stmt.query_map([&info.id],|r|Ok(json!({"id":r.get::<_,String>(0)?,"status":r.get::<_,String>(1)?,"reason":r.get::<_,String>(2)?,"mode":r.get::<_,String>(3)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
                    row["progress"]=json!({"window":info.id,"task":task,"handoff":handoff,"recent_incoming":recent,
                        "recent_alerts":h.notifications.recent(entry),"message_blocker":message_blocker});
                }
                windows.push(row);
            }
            let mut status=json!({"host_version":env!("CARGO_PKG_VERSION"),"windows":windows});
            if details {
                let live=|id:&String|windows.iter().any(|w|w["alive"]==true && w["progress"]["window"]==id.as_str());
                status["message_contacts"]=match contact_pairs(h){
                    Ok(pairs)=>json!({"state":"loaded","live_pairs":pairs.iter().filter(|[a,b]|live(a)&&live(b)).collect::<Vec<_>>()}),
                    Err(state)=>json!({"state":state,"live_pairs":[]}),
                };
            }
            return Ok(status)
        }
        "role"=>return Ok(json!({"role":role(&h.state,src)?})),
        "set_role"=>{
            ensure!(q.as_object().unwrap().len()==2,"Invalid set_role fields");
            let role=q["role"].as_str().context("Missing role")?;
            ensure!(role.chars().count()<=256 && !role.chars().any(char::is_control),"Use at most 256 characters on one line");
            let name=role.trim();
            let saved=crate::ledger::seed_role(&role_path(&h.state)?,&owner,name)?;
            ensure!(saved==name,"Role already assigned or transferred. Use Alt+E to edit.");
            return Ok(json!({"role":saved}))
        }
        _=>{}
    }
    if messaging(src){
        match field(q,"op")?{
            "contacts"=>return Ok(Value::Array(h.entries.keys()
                .filter_map(|id|message_pair(h,&owner,id).ok().map(|pair|pair[1].clone())).collect())),
            "message"=>return enqueue(h,&owner,q,false),
            "lookup" if src.history.is_none()=>{
                let key=field(q,"key")?;
                let ordinary:bool=db.query_row("SELECT EXISTS(SELECT 1 FROM bridge JOIN tasks ON delivery=task_id WHERE owner=? AND external_key=? AND mode='message')",params![owner,key],|r|r.get(0))?;
                if ordinary{return lookup(h,&owner,key,false,None)}
                return Ok(Value::Null)
            }
            _=>{}
        }
    }
    let who=identity(db,src)?;
    match field(q,"op")?{
        "caller"=>Ok(who),
        "agents"=>Ok(Value::Array(h.entries.values().filter(|e|e.info.cwd==src.info.cwd&&supported(e)&&e.history.is_some()&&e.session.alive()).map(|e|agent(h,e)).collect::<Result<Vec<_>>>()?)),
        "queue_checked"|"queue"|"notify"=>enqueue(h,&owner,q,q["op"]=="notify"),
        "dismiss_notice"=>{
            let event=field(q,"event")?;
            let task=field(q,"task")?;
            let current=binding(h,&owner)?;
            ensure!(current["identity"]==q["lead"],"Wrong reviewer");
            let (id,request,snapshot):(String,String,String)=db.query_row(
                "SELECT delivery,request,snapshot FROM bridge WHERE owner=? AND external_key=? AND notice=1",
                params![owner,event],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
            ensure!(serde_json::from_str::<Value>(&request)?["task"]==task
                && serde_json::from_str::<Value>(&snapshot)?[0]==current,"Wrong reviewer");
            db.execute("UPDATE tasks SET status='cancelled',failure_reason='already_reviewed'
                WHERE task_id=? AND mode='notice' AND status='queued' AND delivery_started=0",[id])?;
            lookup(h,&owner,event,true,None)
        },
        "lookup"=>lookup(h,&owner,field(q,"key")?,false,None),
        "events"=>{
            let after=q["after"].as_i64().filter(|n|*n>=0).context("Invalid event cursor")?;
            let mut stmt=db.prepare("SELECT seq,external_key,delivery FROM bridge_reports JOIN bridge USING(delivery) WHERE owner=? AND seq>? ORDER BY seq LIMIT 64")?;
            let rows=stmt.query_map(params![owner,after],|r|Ok(json!({"seq":r.get::<_,i64>(0)?,"key":r.get::<_,String>(1)?,"id":r.get::<_,String>(2)?})))?;
            Ok(Value::Array(rows.collect::<rusqlite::Result<Vec<_>>>()?))
        },
        "report"=>{
            let db=h.db.as_ref().unwrap();
            let dst=h.entries.get_mut(&owner).unwrap();
            dst.commit_delivery_result(db)?;
            report(h,&owner,q)
        },
        _=>bail!("Unknown bridge operation"),
    }
}

#[cfg(all(test,windows))]
#[path = "../tests/unit/bridge.rs"]
mod tests;
