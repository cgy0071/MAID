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
        "branch_id":key.id,"session_id":e.info.id,"host_id":host}))
}

// Chosen by the launching frontend, never by an incoming bridge request.
static INDEX:std::sync::OnceLock<std::path::PathBuf>=std::sync::OnceLock::new();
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

fn role_path(state:&str)->Result<std::path::PathBuf>{
    if let Some(path)=LEDGER.get(){return Ok(path.clone())}
    let root=Path::new(state).parent().context("Missing workspace")?;
    Ok(root.join("roles.sqlite3"))
}
fn role(state:&str,e:&Entry)->Result<String>{
    crate::ledger::role(&role_path(state)?,&e.info.id)
}

fn blocker(db:&Connection,e:&Entry,message:bool)->Result<&'static str>{
    if !e.session.alive(){return Ok("exited")}
    if !supported(e){return Ok("unsupported_client")}
    if e.quit.in_progress(){return Ok("upgrading")}
    if e.writer.is_some(){return Ok("input_held")}
    if e.delivery.is_some() || e.session.submitting(){return Ok("submitting")}
    if !message && db.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE to_window=? AND status='sent' AND mode='awo')",[&e.info.id],|r|r.get::<_,bool>(0))?{return Ok("awaiting_receipt")}
    if e.info.policy==Policy::Disabled{return Ok("disabled")}
    if !(message && e.info.policy.automatic(&e.info.kind)) && getinfo(e).receive_left==0{return Ok("awaiting_grant")}
    let Ok(parser)=e.session.parser.try_lock() else{return Ok("refreshing_screen")};
    if let Some(reason)=target_hint(&e.info.kind,parser.screen()){return Ok(reason)}
    if !e.session.manual_input_observed(){return Ok("waiting_for_input_echo")}
    if !empty_dispatch_prompt(&e.info.kind,parser.screen()){
        return Ok(if activity_label(&e.info.kind,parser.screen())=="Working"{"busy"}else{"waiting_for_prompt"})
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
    let reason=if status=="queued" && reason.is_empty(){
        let dst=field(&pair[1]["identity"],"session_id")?;
        match h.entries.get(dst){
            Some(e)=>blocker(db,e,serde_json::from_str::<Value>(&saved)?["op"]=="message")?.to_string(),
            None=>"target_closed".into()
        }
    }else{reason};
    if notice{return Ok(json!({"status":if status=="done"{"sent"}else{&status},"reason":reason}))}
    let mut result=json!({"key":key,"id":id,"from":pair[0]["identity"],"to":pair[1]["identity"],"status":status,"reason":reason});
    if status=="queued"{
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


fn messaging(e:&Entry)->bool{supported(e)||e.info.kind=="claude"}
fn supported(e:&Entry)->bool{matches!(e.info.kind.as_str(),"agy"|"codex")}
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
    std::fs::read(Path::new(&h.state).join("message-contacts.json")).ok()
        .and_then(|b|serde_json::from_slice::<Vec<[String;2]>>(&b).ok())
        .is_some_and(|pairs|pairs.iter().any(|[a,b]|(a==src&&b==dst)||(a==dst&&b==src)))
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
            return Ok(json!({"skills":skills,"project":Path::new(&src.info.cwd).file_name().and_then(|p|p.to_str()),
                "client":src.info.kind,"secretary":src.info.secretary,"role":role,"task":task,"handoff":handoff,
                "verified_resume":verified,"capabilities":capabilities}))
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
                let info=getinfo(entry);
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
                        "recent_alerts":h.notifications.recent(entry),"message_blocker":blocker(db,entry,true)?});
                }
                windows.push(row);
            }
            return Ok(json!({"host_version":env!("CARGO_PKG_VERSION"),"windows":windows}))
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
mod tests{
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
    #[ignore = "requires AWO_ROOT and AWO_PYTHON with serve-plans support"]
    fn awo_lost_enqueue_ack_contract() -> Result<()> {
        run_awo_contract(true,Some("--lost-ack"))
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

    fn relay_mcp(dir:&Path,mut submit:impl FnMut(Value)->Result<Value>)->Result<()> {
        let request=dir.join("request");
        if !request.try_exists()? {return Ok(())}
        let data=std::fs::read(&request)?;
        std::fs::remove_file(request)?;
        let mut output=Vec::new();
        crate::receipt_tool::protocol(&data[..],&mut output,&mut submit,|_,_|bail!("Unexpected reply"))?;
        let temp=dir.join("response.tmp");
        std::fs::write(&temp,output)?;
        std::fs::rename(temp,dir.join("response"))?;
        Ok(())
    }

    fn run_awo_contract(plan:bool,service:Option<&str>) -> Result<()> {
        use std::io::{BufRead, BufReader, Write};
        use std::process::{Command, Stdio};
        let awaiting=service==Some("--before-receipt");
        let recovery=awaiting || matches!(service,Some("--recovery"|"--lost-ack"));
        let (mut h, lead, draw) = fixture(if service==Some("--lost-ack") {"awo-lost-ack"} else if recovery {"awo-recovery"} else if service.is_some() {"awo-scheduler"} else if plan {"awo-plan"} else {"awo-rounds"})?;
        let real_draw=service==Some("--codex");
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
            std::fs::write(&config,format!("model_reasoning_effort = \"high\"\n{original}\n[mcp_servers.maid_receipts]\ncommand={}\nargs={}\n",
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
        let ledger=root.join("host.sqlite3");
        let reopen=||->Result<Connection>{
            let db=Connection::open(&ledger)?;
            start_task_ledger(&db)?;
            Ok(db)
        };
        if recovery {
            ensure!(!ledger.exists(),"Expected fresh test ledger");
            h.db=Some(reopen()?);
        }
        crate::ledger::edit_fields(&Path::new(&h.state).parent().unwrap().join("roles.sqlite3"), lead["session_id"].as_str().unwrap(),
            &["lead".into(), String::new(), String::new()], &["PaperLead".into(), String::new(), String::new()])?;
        let lead_id = lead["session_id"].as_str().unwrap();
        let mut command=Command::new(std::env::var("AWO_PYTHON")?);
        command
            .args(["-I", "-B", "-X", "utf8", "tests/awo_rounds.py"])
            .arg(std::env::var("AWO_ROOT")?).arg(root);
        if let Some(mode)=service {
            command.arg(Path::new(&std::env::var("AWO_ROOT")?).join("examples/maid-plan.json")).arg(mode);
        }else if plan {command.arg(std::env::var("AWO_TEST_PLAN")?);}
        let mut child = command
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let mut input = child.stdin.take().unwrap();
        for line in BufReader::new(child.stdout.take().unwrap()).lines() {
            let q: Value = serde_json::from_str(&line?)?;
            if recovery && q["op"]=="fixture_restart" {
                h.db=Some(reopen()?);
                h.pump()?;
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
                    let mut simulated_choice=false;
                    loop {
                        // Exercise a simulated operator's one-time choice only on the
                        // isolated draw fixture. Never persist an approval.
                        let client=&h.entries[draw["session_id"].as_str().unwrap()].session;
                        if !simulated_choice && ack.is_none() {
                            let parser=client.parser.lock().unwrap();
                            let screen=parser.screen().contents();
                            if screen.contains("Allow the maid_receipts MCP server to run tool \"awo_report\"?")
                                && screen.contains(&format!("delivery: {}",field(&q,"delivery")?))
                                && screen.contains("\u{203a} 1. Allow ") && screen.contains("enter to submit | esc to cancel") {
                                ensure!(target_hint("codex",parser.screen())==Some("approval_prompt"),"Unrecognized approval");
                                drop(parser);
                                client.input(b"\r")?;
                                simulated_choice=true;
                            }
                        }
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
        ensure!(child.wait()?.success(), "AWO workflow failed");
        if real_draw {assert_eq!(deliveries.len(),3);assert_eq!(reported.len(),3)}
        if recovery {
            assert_eq!(h.db()?.query_row("SELECT count(*) FROM tasks",[],|r|r.get::<_,i64>(0))?,1);
            assert_eq!(h.db()?.query_row("SELECT count(*) FROM tasks WHERE status='failed' AND failure_reason='host_restarted' AND delivery_started=0 AND (sent_at>0)=?",[awaiting],|r|r.get::<_,i64>(0))?,1);
            return Ok(())
        }
        for notice in [false,true] {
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
    fn secretary_rounds(rounds:i64, gap:Duration)->Result<()> {
        let (mut h,a,b)=fixture("secretary-resume")?;
        let src=a["session_id"].as_str().unwrap();
        let dst=b["session_id"].as_str().unwrap();
        let base=Path::new(&h.state).join("isolated");
        let budget=Duration::from_secs(18);
        let lifetime=(budget+gap)*rounds as u32+Duration::from_secs(5);
        let (home,project,key)=super::super::tests::timed_upgrade_history(&base,true,true,lifetime)?;
        let session=crate::session::Session::spawn_with_args(&project,"codex",36,160,Some(true),
            &[("CODEX_HOME",&home.to_string_lossy()),("CODEX_CI","1"),
              ("MAID_FIXTURE_API_KEY","test-fixture")],&["resume",&key.id])?;
        let entry=h.entries.get_mut(dst).unwrap();
        entry.session=session;
        entry.info.cwd=project.to_string_lossy().into_owned();
        entry.history=Some(key.clone());
        entry.info.policy=Policy::Automatic;
        let deadline=Instant::now()+budget;
        loop {
            let parser=entry.session.parser.lock().unwrap();
            if parser.screen().contents().contains("Synthetic history marker")
                && empty_dispatch_prompt("codex",parser.screen()){break}
            ensure!(entry.session.alive(),"Isolated Codex exited before resume; check fixture storage and CLI setup");
            ensure!(Instant::now()<deadline,"Isolated Codex resume timeout: alive={} activity={} marker={} hint={:?}",
                entry.session.alive(),activity_label("codex",parser.screen()),
                parser.screen().contents().contains("Synthetic history marker"),
                prompt_hint("codex",&visible_prompt_lines(parser.screen(),20)));
            drop(parser);
            thread::sleep(Duration::from_millis(60));
        }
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
        parser.lock().unwrap().process("\x1b[2J\x1b[H› Ask Codex to do anything".as_bytes());
        h.op(3,json!({"op":"release","id":dst}))?;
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
    #[ignore="Starts real Codex and AGY in isolated directories; requires explicit opt-in"]
    fn live_m03()->Result<()>{
        let root=std::path::PathBuf::from(std::env::var("MAID_M03_ROOT")?).join(format!("probe-{}",std::process::id()));
        std::fs::create_dir(&root)?;
        std::fs::create_dir(root.join("state"))?;
        let db=Connection::open_in_memory()?;
        init_task_ledger(&db)?;
        let mut h=Hub{db:Some(db),state:root.join("state").display().to_string(),..Default::default()};
        let mut ids=vec![];
        for client in [Client::Agy,Client::Codex]{
            let kind=client.kind();
            let cwd=root.join(kind);
            std::fs::create_dir(&cwd)?;
            let row=h.op(1,json!({"op":"create","kind":kind,"cwd":cwd,"rows":32,"cols":160}))?;
            let id=row["id"].as_str().unwrap();
            let e=h.entries.get_mut(id).unwrap();
            e.history=Some(Key{client,id:kind.into(),log:None});
            e.info.policy=Policy::Automatic;
            crate::ledger::edit_fields(&root.join("roles.sqlite3"),id,&Default::default(),&[kind.into(),String::new(),String::new()])?;
            ids.push(identity(h.db()?,&h.entries[id])?);
        }
        let pause=|ms|std::thread::sleep(Duration::from_millis(ms));
        pause(4500);
        for who in &ids{
            let id=who["session_id"].as_str().unwrap();
            let e=&h.entries[id];
            let screen=||e.session.parser.lock().unwrap().screen().contents();
            let initial=screen();
            if initial.contains("Yes, I trust this folder") || initial.contains("Yes, continue") && initial.contains("trust"){
                println!("trust {}",e.info.kind);
                e.session.input(b"\r")?;
                pause(3500);
            }
            println!("{} idle {}",e.info.kind,observation(e));
            if empty_dispatch_prompt(&e.info.kind,e.session.parser.lock().unwrap().screen()){
                e.session.input(b"/model")?;
                pause(700);
                assert!(observation(e)["model"].is_null());
                println!("menu {} {}",e.info.kind,observation(e));
                e.session.input(b"\x1b")?;
                pause(400);
                if screen().contains("/model"){e.session.input(b"\x15")?;pause(400);}
            }
        }
        if std::env::var("MAID_M03_SEND").is_ok(){
            std::fs::write(root.join("state/message-contacts.json"),json!([[ids[0]["session_id"],ids[1]["session_id"]]]).to_string())?;
            for i in 0..2{
                let dst=ids[i]["session_id"].as_str().unwrap();
                let src=&ids[1-i];
                let q=json!({"op":"message","key":"ping","to":ids[i],"body":"M03 isolated test. Reply only OK. Do not use tools."});
                let r=call(&mut h,src,q)?;
                println!("{} queued {}",ids[i]["kind"],r["reason"]);
                let mut status=Value::Null;
                let mut busy=false;
                for _ in 0..120{
                    h.pump()?;
                    pause(120);
                    status=call(&mut h,src,json!({"op":"lookup","key":"ping"}))?["status"].clone();
                    let e=&h.entries[dst];
                    let screen=||e.session.parser.lock().unwrap().screen().contents();
                    if (screen().contains("esc to interrupt") || screen().contains("esc to cancel") || format!("{:?}",getinfo(e).activity)=="Working") && !busy{
                        assert!(observation(e)["model"].is_null());
                        println!("busy {} {}",e.info.kind,observation(e));busy=true;
                    }
                    if status=="delivered" && busy{break}
                }
                println!("{} {status}",ids[i]["kind"]);
                assert_eq!(status,"delivered");
            }
            pause(3000);
        }
        Ok(())
    }
    #[test]
    #[ignore = "requires MAID_TEST_PYTHON for offline work account contract"]
    fn secretary_channel_snapshot_contract()->Result<()>{
        use std::{io::Write, process::{Command,Stdio}};
        let (mut h,a,b)=fixture("secretary-channel")?;
        h.entries.get_mut(a["session_id"].as_str().unwrap()).unwrap().info.secretary=true;
        for mode in ["awo", "notice"] {
            h.db()?.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,mode,status)
                VALUES(?1,?2,?3,'private',0,?1,'done')",
                params![mode,a["session_id"].as_str().unwrap(),b["session_id"].as_str().unwrap()])?;
        }
        let snapshot=call(&mut h,&a,json!({"op":"workspace_status","progress":true}))?;
        let mut child=Command::new(std::env::var("MAID_TEST_PYTHON")?)
            .args(["-I","-B","-X","utf8","../tools/test_secretary_channel.py"])
            .stdin(Stdio::piped()).spawn()?;
        child.stdin.take().unwrap().write_all(&serde_json::to_vec(&json!({
            "window":b["session_id"],"snapshot":snapshot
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
            ["model","revoke","receipt"].into_iter().map(move |s|(c,s))) {
            let revoke=scenario=="revoke";
            let (mut h,a,b)=fixture("private-queue")?;
            let dst=field(&b,"session_id")?;
            let parser=h.entries[dst].session.parser.clone();
            let frame=|model:&str| parser.lock().unwrap().process(
                format!("\x1b[2J\x1b[H\u{203a} Ask Codex to do anything\r\n{model} high \u{b7} 80% left").as_bytes());
            let context=json!({"channel":channel,"revoke":revoke,"source":a,"target":b,"launch":h.entries[dst].launch_id,
                "store":Path::new(&h.state).join("private.sqlite")});
            let run=|record:Value,claim:bool|->Result<Value>{
                let mut input=context.clone();
                input["record"]=record;
                input["claim"]=json!(claim);
                let mut child=Command::new(std::env::var("MAID_TEST_PYTHON")?)
                    .args(["-I","-B","-X","utf8","tests/secretary_queue.py"])
                    .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
                child.stdin.take().unwrap().write_all(&serde_json::to_vec(&input)?)?;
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
}
