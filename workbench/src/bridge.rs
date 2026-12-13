//! Window-authenticated local JSON API. The caller never supplies its own credential.
use super::*;
use rusqlite::{params, Connection, OptionalExtension};

pub(crate) fn cli() -> Result<()> {
    if let Err(error)=run_cli(){
        let message=error.to_string();
        let code=match message.as_str(){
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
static LEDGER:std::sync::OnceLock<std::path::PathBuf>=std::sync::OnceLock::new();
pub(crate) fn configure(path:&Path)->Result<()>{
    LEDGER.set(std::path::absolute(path)?).map_err(|_|anyhow!("Role ledger already set"))
}
pub(super) fn configure_child(cmd:&mut std::process::Command){
    cmd.env_remove("MAID_HOST_ROLES_DB");
    if let Some(path)=LEDGER.get(){cmd.env("MAID_HOST_ROLES_DB",path);}
}

fn role(state:&str,e:&Entry)->Result<String>{
    if let Some(path)=LEDGER.get(){return crate::ledger::role(path,&e.info.id)}
    let root=Path::new(state).parent().context("Missing workspace")?;
    crate::ledger::role(&root.join("roles.sqlite3"),&e.info.id)
}

fn blocker(db:&Connection,e:&Entry)->Result<&'static str>{
    if !e.session.alive(){return Ok("exited")}
    if !supported(e){return Ok("unsupported_client")}
    if e.quit.in_progress(){return Ok("upgrading")}
    if e.writer.is_some(){return Ok("input_held")}
    if e.delivery.is_some() || e.session.submitting(){return Ok("submitting")}
    if db.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE to_window=? AND status='sent' AND mode='awo')",[&e.info.id],|r|r.get::<_,bool>(0))?{return Ok("awaiting_receipt")}
    if e.info.policy==Policy::Disabled{return Ok("disabled")}
    if getinfo(e).receive_left==0{return Ok("awaiting_grant")}
    let Ok(parser)=e.session.parser.try_lock() else{return Ok("busy")};
    if !e.session.manual_input_observed()||!empty_dispatch_prompt(&e.info.kind,parser.screen()){return Ok("busy")}
    Ok("")
}

fn agent(h:&Hub,e:&Entry)->Result<Value>{
    let id=identity(h.db()?,e)?;
    let reason=blocker(h.db()?,e)?;
    Ok(json!({"role":role(&h.state,e)?,"identity":id,"readonly":!supported(e)||!e.session.alive(),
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
            Some(e)=>blocker(db,e)?.to_string(),
            None=>"target_closed".into()
        }
    }else{reason};
    if notice{return Ok(json!({"status":if status=="done"{"sent"}else{&status},"reason":reason}))}
    let mut result=json!({"key":key,"id":id,"from":pair[0]["identity"],"to":pair[1]["identity"],"status":status,"reason":reason});
    if let Some(report)=report {
        result["seq"]=json!(seq);
        result["report"]=serde_json::from_str(&report)?;
    }
    Ok(result)
}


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
fn pair(h:&Hub,src:&str,dst:&str)->Result<Value>{
    let a=binding(h,src)?;
    let b=binding(h,dst)?;
    ensure!(a["identity"]["launch_cwd"]==b["identity"]["launch_cwd"],"Different projects");
    Ok(json!([a,b]))
}

// This runs under the host mutex before any PTY write. A stale binding
// becomes terminal, even if a future window acquires the same display name.
pub(super) fn check_pending(h:&Hub,db:&Connection)->Result<()>{
    let mut stmt=db.prepare_cached("SELECT delivery,from_window,to_window,snapshot FROM bridge JOIN tasks ON delivery=task_id WHERE status='queued' AND delivery_started=0")?;
    let rows=stmt.query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,r.get::<_,String>(3)?)))?;
    for row in rows{
        let (id,src,dst,snapshot)=row?;
        let old:Value=serde_json::from_str(&snapshot)?;
        if !pair(h,&src,&dst).is_ok_and(|p|p==old){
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
    let snap=pair(h,owner,target)?;
    let tx=db.unchecked_transaction()?;
    let id:String=tx.query_row("SELECT lower(hex(randomblob(16)))",[],|r|r.get(0))?;
    let body=if notice{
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
    tx.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,mode) VALUES(?,?,?,?,0,?)",params![id,owner,target,body,if notice{"notice"}else{"awo"}])?;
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
    let snapshot:String=tx.query_row("SELECT snapshot FROM bridge JOIN tasks ON delivery=task_id WHERE delivery=? AND notice=0 AND to_window=?",params![id,owner],|r|r.get(0))?;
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

pub(super) fn handle(h:&mut Hub,v:&Value)->Result<Value>{
    let token=field(v,"token")?;
    let src=h.entries.values().find(|e|e.token==token&&e.session.alive()).context("Expired window credential")?;
    let owner=src.info.id.clone();
    let q=&v["request"];
    ensure!(q.to_string().len()<=65536,"Request too large");
    let db=h.db()?;
    let who=identity(db,src)?;
    match field(q,"op")?{
        "caller"=>Ok(who),
        "agents"=>Ok(Value::Array(h.entries.values().filter(|e|e.info.cwd==src.info.cwd&&e.history.is_some()&&e.session.alive()).map(|e|agent(h,e)).collect::<Result<Vec<_>>>()?)),
        "queue"|"notify"=>enqueue(h,&owner,q,q["op"]=="notify"),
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
        let dir=std::env::temp_dir().join(format!("bridge-{name}-{}",std::process::id()));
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
            crate::ledger::edit_fields(&dir.join("roles.sqlite3"),id,&Default::default(),&[name.into(),String::new(),String::new()])?;
            ids.push(identity(h.db()?,&h.entries[id])?);
        }
        Ok((h,ids[0].clone(),ids[1].clone()))
    }
    fn call(h:&mut Hub,who:&Value,req:Value)->Result<Value>{
        let token=&h.entries[who["session_id"].as_str().unwrap()].token;
        let envelope=json!({"op":"bridge","token":token,"request":req});
        h.op(1,envelope)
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
        let q=request(&a,&b);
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
