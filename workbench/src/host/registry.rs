use super::*;
use crate::history::Key;
use rusqlite::{Connection,OptionalExtension,params};

pub(super) fn init(db:&Connection)->Result<()>{
 db.execute_batch("CREATE TABLE IF NOT EXISTS conversations(
 id TEXT PRIMARY KEY, info TEXT NOT NULL, saved TEXT, was_running INTEGER NOT NULL,
 problem TEXT NOT NULL DEFAULT '');
 CREATE TABLE IF NOT EXISTS imported_pins(source_id TEXT PRIMARY KEY, target TEXT NOT NULL);")?;
 Ok(())
}
pub(crate) fn mode()->String{
 match std::env::var("MAID_RESTORE").unwrap_or_default().to_ascii_lowercase().as_str(){
 "manual"=>"manual","lazy"=>"lazy",_=>"smart"}.into()
}
fn save(db:&Connection,info:&Info,key:Option<&Key>,running:bool)->Result<()>{
 let mut clean=info.clone();
 if clean.kind.starts_with("recovery-"){clean.kind=clean.kind.splitn(3,'-').last().unwrap().into();}
 clean.receive_left=0;clean.alive=false;clean.activity.clear();clean.starts_new=key.is_none()&&clean.kind!="shell";
 let data=serde_json::to_string(&clean)?;
 let saved=key.map(serde_json::to_string).transpose()?;
 db.execute("INSERT INTO conversations(id,info,saved,was_running) VALUES(?,?,?,?)
 ON CONFLICT(id) DO UPDATE SET info=excluded.info,saved=excluded.saved,was_running=excluded.was_running,problem=''
 WHERE info!=excluded.info OR saved IS NOT excluded.saved OR was_running!=excluded.was_running OR problem!=''",params![clean.id,data,saved,running]).context("Cannot save conversation registry; check disk space")?;
 Ok(())
}
pub(super) fn record(db:&Connection,e:&Entry)->Result<()>{
 save(db,&e.info,e.history.as_ref(),e.session.alive()&&!e.info.kind.starts_with("recovery-"))
}
pub(crate) fn read(db:&Connection,id:&str)->Result<(Info,Option<Key>)>{
 let (info,key):(String,Option<String>)=db.query_row("SELECT info,saved FROM conversations WHERE id=?",[id],|r|Ok((r.get(0)?,r.get(1)?)))?;
 let info:Info=serde_json::from_str(&info)?;
 let key:Option<Key>=key.map(|v|serde_json::from_str(&v)).transpose()?;
 ensure!(info.id==id&&key.as_ref().is_none_or(|k|k.client.kind()==info.kind),"Registry identity mismatch");
 Ok((info,key))
}
fn rows(db:&Connection)->Result<Vec<Info>>{
 let mut stmt=db.prepare("SELECT info,problem,was_running FROM conversations ORDER BY rowid")?;
 let mut out=vec![];
 let mut q=stmt.query([])?;
 while let Some(r)=q.next()?{
 let mut info:Info=serde_json::from_str(&r.get::<_,String>(0)?)?;
 let issue:String=r.get(1)?;
 info.activity=if !issue.is_empty(){issue}else if info.starts_new{"No verified history".into()}else if r.get::<_,bool>(2)?{"Stopped / previous".into()}else{"Stopped".into()};
 out.push(info);
 }
 Ok(out)
}
fn previously_running(db:&Connection,id:&str)->Result<bool>{
 Ok(db.query_row("SELECT was_running FROM conversations WHERE id=?",[id],|r|r.get(0))?)
}
// Registry-only metadata: a successful explicit restart writes a fresh Info
// snapshot, clearing this flag together with the problem in the same upsert.
pub(super) fn needs_launch_review(db:&Connection,id:&str)->Result<bool>{
    Ok(db.query_row("SELECT json_extract(info,'$.review_launch') IS 1 FROM conversations WHERE id=?",
        [id],|r|r.get(0))?)
}
pub(super) fn find(db:&Connection,key:&Key)->Result<Option<String>>{
 Ok(db.query_row("SELECT id FROM conversations WHERE json_extract(saved,'$.id')=? AND json_extract(info,'$.kind')=? LIMIT 1",params![key.id,key.client.kind()],|r|r.get(0)).optional()?)
}
pub(super) fn checkpoint(db:&Connection,cp:&crate::upgrade::Checkpoint)->Result<()>{
 save(db,&cp.info,Some(&cp.key),true)
}

// Only the new pipe owner can establish that the previous launch was interrupted.
// Never requeue an ambiguous launch, or attach its warning to a relinked window.
pub(super) fn interrupted_launches(db:&Connection)->Result<()> {
    let tx=db.unchecked_transaction()?;
    let records=tx.prepare("SELECT id,record FROM upgrade_checkpoints WHERE progress='starting'")?
        .query_map([],|row|Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (id,data) in records {
        let Ok(cp)=serde_json::from_str::<crate::upgrade::Checkpoint>(&data) else {continue};
        let Ok((info,Some(key)))=read(&tx,&id) else {continue};
        if cp.validate_identity(&id).is_err() || info.cwd!=cp.info.cwd || info.secretary!=cp.info.secretary
            || key.client!=cp.key.client || key.id!=cp.key.id || key.log!=cp.key.log {continue}
        tx.execute("UPDATE conversations SET info=json_set(info,'$.review_launch',1) WHERE id=?",[&id])?;
        failure(&tx,&id,&anyhow!("Host stopped during launch. Check the original client, then use Restart individually in MAID."))?;
        crate::upgrade::fail(&tx,&id)?;
    }
    tx.commit()?;
    Ok(())
}
pub(super) fn migrate(db:&Connection,state:&Path)->Result<()>{
 // Retained IDs take precedence: never mint replacements while this source is unreadable.
 import_kept(db,state).map_err(|err|anyhow!("Retained window import (upgrade-keep.sqlite3) stopped: {err:#}"))?;
 // A damaged secretary config must not hide unrelated pinned histories.
 // Retain both errors and leave failed imports unmarked for the next startup.
 let secretary=import_secretary(db,state);
 let pins=import_history_pins(db,state);
 match (secretary,pins) {
    (Err(a),Err(b))=>Err(anyhow!("Secretary configuration: {a:#}; history pins: {b:#}")),
    (a,b)=>a.context("Secretary configuration").and(b.context("History pins")),
 }
}
fn import_secretary(db:&Connection,state:&Path)->Result<()>{
 let sec=state.join("secretary.json");
 if !imported(db,"secretary-config")? && sec.try_exists()?{
 let config:Value=serde_json::from_slice(&std::fs::read(sec)?)?;
 if let (Some(cwd),Some(kind))=(config["cwd"].as_str(),config["client"].as_str()){
 let tx=db.unchecked_transaction()?;
 if !rows(&tx)?.iter().any(|i|i.secretary)&&Path::new(cwd).is_absolute()&&crate::session::CLIENTS.contains(&kind){
 let id:String=tx.query_row("SELECT 'native-'||lower(hex(randomblob(16)))",[],|r|r.get(0))?;
 let info=Info{id,cwd:cwd.into(),kind:kind.into(),name:"Secretary".into(),secretary:true,alive:false,receive_left:0,policy:Default::default(),activity:String::new(),starts_new:true};
 save(&tx,&info,None,false)?;
 }
 tx.execute("INSERT INTO imported_pins VALUES('secretary-config','')",[])?;
 tx.commit()?;
 }
 }
 Ok(())
}
fn import_history_pins(db:&Connection,state:&Path)->Result<()>{
 let path=state.join("external-bindings.sqlite3");
 if !path.try_exists()?{return Ok(())}
 let old=Connection::open_with_flags(path,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
 let mut stmt=old.prepare("SELECT project,source,window,instance,label FROM external_claims WHERE source='history'")?;
 let mut q=stmt.query([])?;
 while let Some(row)=q.next()?{
 let [root,src,window,instance,label]:[String;5]=[row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?];
 let alias=format!("external:{}",serde_json::to_string(&(&root,&src,&window,&instance))?);
 if imported(db,&alias)?{continue}
 let Ok(key)=serde_json::from_str::<Key>(&instance) else{continue};
 let cwd=crate::projects::friendly_path(Path::new(&root)).to_string_lossy().into_owned();
 let tx=db.unchecked_transaction()?;
 let id=if let Some(id)=find(&tx,&key)?{
 if read(&tx,&id)?.0.cwd!=cwd{continue}
 id
 }else{
 let id:String=tx.query_row("SELECT 'native-'||lower(hex(randomblob(16)))",[],|r|r.get(0))?;
 let kind=key.client.kind().to_owned();
 let info=Info{id:id.clone(),cwd,kind:kind.clone(),name:kind,secretary:false,alive:false,receive_left:0,policy:Default::default(),activity:String::new(),starts_new:false};
 save(&tx,&info,Some(&key),false)?;
 let ledger=bridge::role_path(&state.to_string_lossy())?;
 let mut fields=crate::ledger::snapshot(&ledger,&alias)?;
 if fields[0].is_empty(){fields[0]=label.split_once('[').and_then(|(_,s)|s.strip_suffix(']')).unwrap_or("").into();}
 if fields!=crate::ledger::Fields::default(){crate::ledger::edit_fields(&ledger,&id,&Default::default(),&fields)?;}
 id
 };
 tx.execute("INSERT INTO imported_pins VALUES(?,?)",params![alias,id])?;
 tx.commit()?;
 }
 Ok(())
}
pub(crate) fn imported(db:&Connection,id:&str)->Result<bool>{
 Ok(db.query_row("SELECT EXISTS(SELECT 1 FROM imported_pins WHERE source_id=?)",[id],|r|r.get(0))?)
}

pub(super) fn failure(db:&Connection,id:&str,err:&anyhow::Error)->Result<()>{
    let detail:String=crate::plain(&format!("{err:#}")).chars().take(320).collect();
    db.execute("UPDATE conversations SET problem=? WHERE id=?",params![format!("Recovery failed: {detail}"),id])?;
    Ok(())
}

impl Hub {
 pub(super) fn relink(&mut self,id:&str,key:Key)->Result<Value>{
 ensure!(self.upgrading.is_none(),"Upgrade in progress");
 let (mut info,old)=read(self.db()?,id)?;
 ensure!(info.kind==key.client.kind(),"Choose the same client");
 if let Some(e)=self.entries.get(id){
 ensure!(e.session.tree_exited()&&e.delivery.is_none()&&e.writer.is_none(),"Exit the client or Shell first");
 }
 ensure!(find(self.db()?,&key)?.is_none_or(|other|other==id),"Already registered in another window");
 let cwd=Path::new(&info.cwd);
 if let Some(k)=old{ensure!(k.id==key.id||crate::history::verify_saved_identity(&k,cwd).is_err(),"Saved identity is still valid. Resume it or create another window.")}
 crate::history::validate(&key,cwd)?;
 ensure!(!crate::external::active_history(Path::new(&self.state),cwd,&key)?,"In use");
 info.alive=true;info.starts_new=false;
 let entry=self.spawn_entry(info.clone(),Some(key),24,80,None)?;
 record(self.db()?,&entry)?;
 self.entries.insert(id.into(),entry);
 Ok(json!(info))
 }

 pub(super) fn roster(&self)->Result<Vec<Info>>{
 let mut all=self.entries.values().map(getinfo).collect::<Vec<_>>();
 if let Some(db)=&self.db{
 all.extend(rows(db)?.into_iter().filter(|i|!self.entries.contains_key(&i.id)));
 }
 Ok(all)
 }
 pub(super) fn revive(&mut self,id:&str,expected:Option<(&str,&str)>)->Result<Value>{
 ensure!(self.upgrading.is_none()&&!self.entries.contains_key(id),"Host switching or client already open");
 let (mut info,key)=read(self.db()?,id)?;
 if let Some(identity)=expected {
    ensure!(key.as_ref().is_some_and(|k|(k.client.kind(),k.id.as_str())==identity),
        "Saved conversation changed. Refresh History.");
 }
 ensure!(!info.secretary||!self.entries.values().any(|e|e.info.secretary&&e.session.alive()),"Secretary already active");
 if let Some(k)=&key{
 let cwd=Path::new(&info.cwd);
 ensure!(!crate::external::active_history(Path::new(&self.state),cwd,k)?,"In use by another window");
 if crate::adapters::confirm_resume(k.client.kind()){
 ensure!(expected.is_some(),"Confirm Pi restart individually");
 crate::history::verify_saved_identity(k,cwd)?;
 }else{crate::history::validate(k,cwd)?;}
 }
 info.alive=true;info.starts_new=false;
 ensure!(self.entries.len()<256,"Session limit reached");
 let e=self.spawn_entry(info,key,24,80,None)?;
 record(self.db()?,&e)?;
 self.entries.insert(id.into(),e);
 Ok(Value::Null)
 }
 pub(super) fn restore_group(&mut self,root:Option<&str>)->Result<Value>{
 let (mut ok,mut skipped,mut failed)=(0,0,0);
 for i in rows(self.db()?)?{
    if root.is_some_and(|p|i.secretary||p!=i.cwd){continue}
    if self.entries.contains_key(&i.id)||i.starts_new||!crate::adapters::batch_resume(&i.kind)||
       needs_launch_review(self.db()?,&i.id)? || (root.is_none()&&!previously_running(self.db()?,&i.id)?){
        skipped+=1;
        continue
    }
    match self.revive(&i.id,None){
        Ok(_)=>ok+=1,
        Err(err)=>{failed+=1;failure(self.db()?,&i.id,&err)?;}
    }
 }
 Ok(json!(format!("Restarted {ok}; failed {failed}; skipped {skipped}. Details: maid --recovery")))
 }
 pub(super) fn recovery_list(&self)->Result<Value>{
    let mut out=Vec::new();
    for mut i in self.roster()?{
        let issue=self.db()?.query_row("SELECT problem FROM conversations WHERE id=?",[&i.id],|r|r.get::<_,String>(0)).optional()?.unwrap_or_default();
        let retry=!i.alive&&!i.starts_new&&!issue.is_empty()&&!self.entries.contains_key(&i.id)
            && crate::adapters::batch_resume(&i.kind) && !needs_launch_review(self.db()?,&i.id)?;
        if !i.alive && !i.starts_new && crate::adapters::confirm_resume(&i.kind) {
            i.activity.push_str(" | Confirm Restart individually in MAID");
        }
        out.push((i,retry));
    }
    Ok(json!(out))
 }
}

#[cfg(test)]
mod tests{
use super::*;
fn sample()->Info{
 Info{id:"native-test".into(),cwd:std::env::temp_dir().to_string_lossy().into_owned(),name:"Demo".into(),kind:"codex".into(),alive:true,secretary:false,receive_left:3,policy:Default::default(),activity:"Working".into(),starts_new:false}
}
#[test]
fn failed_previous_session_can_retry_and_clear_error()->Result<()>{
 let db=Connection::open_in_memory()?;
 init(&db)?;
 let info=sample();
 let key=Key{client:crate::history::Client::Codex,id:"saved".into(),log:None};
 save(&db,&info,Some(&key),true)?;
 db.execute("UPDATE conversations SET problem='Recovery failed'",[])?;
 let row=rows(&db)?.remove(0);
 assert_eq!(row.activity,"Recovery failed");
 assert!(previously_running(&db,&row.id)?);
 save(&db,&info,Some(&key),true)?;
 assert_eq!(rows(&db)?[0].activity,"Stopped / previous");
 save(&db,&info,Some(&key),false)?;
 assert!(!previously_running(&db,&row.id)?);
 Ok(())
}
#[test]
fn ten_boots_keep_identity_and_clear_runtime()->Result<()>{
 let root=std::env::temp_dir().join(format!("registry-{}",std::process::id()));
 std::fs::create_dir_all(&root)?;
 let file=root.join("ledger.db");
 let ledger=root.join("roles.db");
 let info=sample();
 let fields=["Planner".into(),"check".into(),"pending".into()];
 crate::ledger::edit_fields(&ledger,&info.id,&Default::default(),&fields)?;
 {
 let db=Connection::open(&file)?;
 start_task_ledger(&db)?;
 save(&db,&info,None,true)?;
 db.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,status) VALUES('old','a','native-test','test',0,'sent')",[])?;
 }
 for _ in 0..10{
 let db=Connection::open(&file)?;
 start_task_ledger(&db)?;
 let all=rows(&db)?;
 assert_eq!(all.len(),1);
 assert!(!all[0].alive && all[0].starts_new && all[0].receive_left==0);
 assert_eq!(crate::ledger::snapshot(&ledger,&all[0].id)?,fields);
 assert!(db.query_row("SELECT status='failed' AND failure_reason='host_restarted' FROM tasks WHERE task_id='old'",[],|r|r.get::<_,bool>(0))?);
 }
 Ok(())
}
#[test]
fn disk_full_preserves_previous_row()->Result<()>{
 let file=std::env::temp_dir().join(format!("registry-full-{}.db",crate::test_run_id()));
 let db=Connection::open(&file)?;
 init(&db)?;
 let mut i=sample();
 let original=Key{client:crate::history::Client::Codex,id:"original".into(),log:None};
 save(&db,&i,Some(&original),true)?;
 failure(&db,&i.id,&anyhow::anyhow!("missing log"))?;
 let pages:i64=db.query_row("PRAGMA page_count",[],|r|r.get(0))?;
 db.execute_batch(&format!("PRAGMA max_page_count={pages}"))?;
 i.name="x".repeat(200000);
 let err=save(&db,&i,None,false).unwrap_err();
 assert!(err.to_string().contains("disk space"));
 assert_eq!(err.downcast_ref::<rusqlite::Error>().unwrap().sqlite_error_code(),Some(rusqlite::ErrorCode::DiskFull));
 drop(db);
 let db=Connection::open(&file)?;
 assert_eq!(db.query_row("PRAGMA integrity_check",[],|r|r.get::<_,String>(0))?,"ok");
 let (saved,key)=read(&db,&i.id)?;
 assert_eq!(saved.name,"Demo");
 assert_eq!(key.unwrap().id,original.id);
 assert!(previously_running(&db,&i.id)?);
 assert!(rows(&db)?[0].activity.contains("missing log"));
 db.execute_batch("PRAGMA max_page_count=1024")?;
 save(&db,&i,Some(&original),true)?;
 assert_eq!(read(&db,&i.id)?.0.name,i.name);
 assert_eq!(rows(&db)?.len(),1);
 assert_eq!(rows(&db)?[0].activity,"Stopped / previous");
 drop(db);
 std::fs::remove_file(file)?;
 Ok(())
}
#[test]
fn interrupted_launch_requires_review_without_replay()->Result<()>{
    let db=Connection::open_in_memory()?;
    start_task_ledger(&db)?;
    crate::upgrade::init(&db)?;
    let cp=crate::upgrade::Checkpoint{info:sample(),key:Key{client:crate::history::Client::Codex,
        id:"10000000-0000-4000-8000-000000000001".into(),log:None},rows:24,cols:80,color:None};
    let id=&cp.info.id;
    let target="host-1-0123456789abcdef";
    checkpoint(&db,&cp)?;
    crate::upgrade::stage(&db,target,std::slice::from_ref(&cp))?;
    crate::upgrade::begin(&db,id)?;
    let mut changed=cp.info.clone();
    changed.secretary=!changed.secretary;
    save(&db,&changed,Some(&cp.key),true)?;
    interrupted_launches(&db)?;
    assert!(!rows(&db)?[0].activity.contains("Recovery failed"));
    checkpoint(&db,&cp)?;
    for _ in 0..2 {
        interrupted_launches(&db)?;
        assert!(crate::upgrade::pending(&db,target)?.is_empty());
        assert!(previously_running(&db,id)?);
        assert_eq!(read(&db,id)?.1.unwrap().id,cp.key.id);
        assert!(rows(&db)?[0].activity.contains("Recovery failed"));
    }
    let mut h=Hub{db:Some(db),..Default::default()};
    // A changed display message must not re-enable batch recovery.
    failure(h.db()?,id,&anyhow!("different diagnostic"))?;
    for root in [None,Some(cp.info.cwd.as_str())] {
        assert_eq!(h.restore_group(root)?,"Restarted 0; failed 0; skipped 1. Details: maid --recovery");
    }
    assert_eq!(h.recovery_list()?[0][1],false);
    assert!(h.op(1,json!({"op":"retry-failure","id":id})).unwrap_err().to_string().contains("Restart individually"));
    let db=h.db()?;
    assert!(needs_launch_review(db,id)?);
    save(db,&cp.info,Some(&cp.key),true)?;
    assert!(!needs_launch_review(db,id)?);
    crate::upgrade::archive_resolved(db,id,&cp)?;
    assert!(!crate::upgrade::needs_review(db,target)?);
    Ok(())
}

#[test]
fn all_eleven_failures_remain_retryable_without_starting_unbound_secretary()->Result<()>{
 let db=Connection::open_in_memory()?;
 start_task_ledger(&db)?;
 crate::upgrade::init(&db)?;
 for n in 0..11{
    let mut i=sample();
    i.id=format!("native-{n}");
    save(&db,&i,Some(&Key{client:crate::history::Client::Codex,id:format!("bad-{n}"),log:None}),true)?;
    db.execute("UPDATE conversations SET problem='Recovery failed' WHERE id=?",[i.id])?;
 }
 let mut sec=sample();
 sec.secretary=true;
 sec.kind="agy".into();
 save(&db,&sec,None,false)?;
 let mut h=Hub{db:Some(db),..Default::default()};
 for _ in 0..2{
    let result=h.restore_group(None)?;
    assert_eq!(result,"Restarted 0; failed 11; skipped 1. Details: maid --recovery");
    assert_eq!(h.recovery_list()?.as_array().unwrap().iter().filter(|r|r[1]==true).count(),11);
 }
 assert!(h.op(1,json!({"op":"retry-failure","id":sec.id})).is_err());
 assert!(h.entries.is_empty());
 Ok(())
}

#[test]
fn stale_restart_cannot_open_another_client_or_fresh_chat()->Result<()>{
 let db=Connection::open_in_memory()?;
 start_task_ledger(&db)?;
 crate::upgrade::init(&db)?;
 let mut info=sample();
 let mut h=Hub{db:Some(db),..Default::default()};
 for saved in [Some(Key{client:crate::history::Client::Codex,id:"original".into(),log:None}),
               Some(Key{client:crate::history::Client::Pi,id:"changed".into(),log:None}),None] {
    if let Some(k)=&saved {info.kind=k.client.kind().into();}
    save(h.db()?,&info,saved.as_ref(),false)?;
    let err=h.revive(&info.id,Some(("pi","original"))).unwrap_err();
    assert!(err.to_string().contains("Saved conversation changed"));
    assert!(h.entries.is_empty());
 }
 Ok(())
}
#[test]
fn pi_requires_individual_confirmation_even_after_failure()->Result<()>{
 let db=Connection::open_in_memory()?;
 start_task_ledger(&db)?;
 crate::upgrade::init(&db)?;
 let mut info=sample();
 info.kind="pi".into();
 save(&db,&info,Some(&Key{client:crate::history::Client::Pi,id:"test".into(),log:None}),true)?;
 failure(&db,&info.id,&anyhow::anyhow!("Missing history"))?;
 let mut h=Hub{db:Some(db),..Default::default()};
 assert_eq!(h.restore_group(None)?,"Restarted 0; failed 0; skipped 1. Details: maid --recovery");
 let rows=h.recovery_list()?;
 assert_eq!(rows[0][1],false);
 let message=rows[0][0]["activity"].as_str().unwrap();
 assert!(message.contains("Missing history") && message.contains("Confirm Restart"));
 Ok(())
}
#[test]
fn mixed_failures_keep_entries_and_remove_is_durable()->Result<()>{
 let db=Connection::open_in_memory()?;
 start_task_ledger(&db)?;
 crate::upgrade::init(&db)?;
 for client in [crate::history::Client::Codex,crate::history::Client::Agy]{
 let mut info=sample();
 info.kind=client.kind().into();info.id.push_str(&info.kind);
 save(&db,&info,Some(&Key{client,id:"invalid".into(),log:None}),true)?;
 }
 let mut h=Hub{db:Some(db),..Default::default()};
 let summary=h.restore_group(None)?;
 assert!(summary.as_str().unwrap().contains("failed 2; skipped 0"));
 assert_eq!(h.recovery_list()?.as_array().unwrap().iter().filter(|r|r[1]==true).count(),2);
 assert_eq!(h.roster()?.len(),2);
 assert!(h.roster()?.iter().all(|i|i.activity.starts_with("Recovery failed: ")));
 h.op(1,json!({"op":"close","id":"native-testcodex"}))?;
 assert_eq!(h.roster()?.len(),1);
 Ok(())
}
#[test]
#[ignore="isolated backup copy only"]
fn copied_pins()->Result<()>{
 let base=std::path::PathBuf::from(std::env::var("MAID_TEST_COPY_ROOT")?);
 let index=base.join("projects.json");
 let root=crate::startup::installed_host_state(&index)?;
 std::fs::create_dir_all(root.parent().unwrap())?;
 std::fs::create_dir(&root)?;
 for f in ["external-bindings.sqlite3","secretary.json","window-tasks.sqlite3"]{std::fs::copy(Path::new(&std::env::var("MAID_COPY_FIXTURE")?).join(f),root.join(f))?;}
 std::fs::copy(Path::new(&std::env::var("MAID_COPY_FIXTURE")?).join("roles.sqlite3"),root.parent().unwrap().join("roles.sqlite3"))?;
 let db=Connection::open(root.join("window-tasks.sqlite3"))?;
 init(&db)?;
 migrate(&db,&root)?;
 migrate(&db,&root)?;
 let all=rows(&db)?;
 assert_eq!(all.len(),15);
 assert!(all.iter().all(|i|!i.alive));
 assert_eq!(all.iter().filter(|i|i.secretary&&i.starts_new).count(),1);
 let mut verified=0;
 for i in &all{
 if let Some(key)=read(&db,&i.id)?.1{
 match crate::history::verify_saved_identity(&key,Path::new(&i.cwd)){
 Ok(())=>verified+=1,
 Err(err)=>println!("Unverified: {}: {err}",crate::ledger::role(&root.parent().unwrap().join("roles.sqlite3"),&i.id)?)
 }
 }
 }
 println!("Verified {verified}/14 identities; no clients started");
 assert_eq!(verified,14);
 if std::env::var_os("MAID_KEEP_TEST_COPY").is_some(){
 std::fs::copy(Path::new(&std::env::var("MAID_COPY_FIXTURE")?).join("projects.json"),index)?;
 return Ok(())
 }
 db.execute("DELETE FROM conversations",[])?;
 migrate(&db,&root)?;
 assert!(rows(&db)?.is_empty());
 Ok(())
}
}

// Capture committed WAL contents before the first registry schema change.
pub(super) fn backup_before_import(db:&Connection,state:&Path)->Result<()> {
    use std::fs;
    if db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='conversations')",[],|r|r.get::<_,bool>(0))? {
        return Ok(())
    }
    let has_tasks=db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table')",[],|r|r.get::<_,bool>(0))?;
    if !has_tasks && !state.join("external-bindings.sqlite3").try_exists()? && !state.join("secretary.json").try_exists()? {
        return Ok(())
    }
    let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
    let dir=state.join(format!("before-registry-{stamp}"));
    fs::create_dir(&dir)?;
    let copy=|source:&Connection,name:&str|->Result<()> {
        let path=dir.join(name);
        source.execute("VACUUM INTO ?1",[path.to_str().context("Invalid backup path")?])?;
        let check=Connection::open_with_flags(path,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        ensure!(check.query_row("PRAGMA quick_check",[],|r|r.get::<_,String>(0))?=="ok","Backup integrity check failed");
        Ok(())
    };
    copy(db,"window-tasks.sqlite3")?;
    for (path,name) in [(state.join("external-bindings.sqlite3"),"external-bindings.sqlite3"),
        (bridge::role_path(&state.to_string_lossy())?,"roles.sqlite3")] {
        if path.try_exists()? {
            copy(&Connection::open_with_flags(path,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?,name)?;
        }
    }
    let index=bridge::INDEX.get().cloned().unwrap_or_else(||state.join("../../projects.json"));
    for (path,name) in [(index,"projects.json"),(state.join("secretary.json"),"secretary.json")] {
        if path.try_exists()? { fs::copy(path,dir.join(name))?; }
    }
    Ok(())
}

#[test]
fn backup_includes_committed_wal_and_runs_once()->Result<()> {
    let root=std::env::temp_dir().join(format!("maid-backup-{}",crate::test_run_id()));
    let state=root.join("state");
    std::fs::create_dir_all(&state)?;
    let db=Connection::open(state.join("window-tasks.sqlite3"))?;
    db.execute_batch("CREATE TABLE old(id INTEGER)")?;
    let pins=Connection::open(state.join("external-bindings.sqlite3"))?;
    pins.execute_batch("PRAGMA journal_mode=WAL; CREATE TABLE pins(id INTEGER); INSERT INTO pins VALUES(42)")?;
    backup_before_import(&db,&state)?;
    init(&db)?;
    backup_before_import(&db,&state)?;
    let dirs=std::fs::read_dir(state)?.filter_map(Result::ok).filter(|e|e.path().is_dir()).collect::<Vec<_>>();
    assert_eq!(dirs.len(),1);
    let backup=Connection::open(dirs[0].path().join("external-bindings.sqlite3"))?;
    assert_eq!(backup.query_row("SELECT id FROM pins",[],|r|r.get::<_,i64>(0))?,42);
    Ok(())
}

// Never edit the running legacy host's database. Consume each explicit choice
// once, after verified upgrade checkpoints, before creating a Secretary stub.
fn supported_id(id:&str)->bool{
    let Some(value)=id.strip_prefix("native-") else{return false};
    let hex=|v:&str|!v.is_empty() && v.bytes().all(|b|b.is_ascii_hexdigit());
    // Before rc.20: hex host PID, hex creation timestamp, decimal ordinal.
    match value.split('-').collect::<Vec<_>>().as_slice(){
        [uuid]=>uuid.len()==32 && hex(uuid),
        [pid,stamp,num]=>pid.len()<=8 && hex(pid) && stamp.len()<=32 && hex(stamp)
            && !num.is_empty() && num.len()<=20 && num.bytes().all(|c|c.is_ascii_digit()),
        _=>false,
    }
}

pub(crate) fn keep(state:&Path,w:&Info,key:Option<&Key>)->Result<()>{
    ensure!(supported_id(&w.id),"Unsupported window identity; no entry saved");
    let db=Connection::open(state.join("upgrade-keep.sqlite3"))?;
    db.execute_batch("CREATE TABLE IF NOT EXISTS kept(id TEXT PRIMARY KEY,info TEXT NOT NULL,saved TEXT)")?;
    db.execute("INSERT INTO kept VALUES(?,?,?) ON CONFLICT(id) DO UPDATE SET info=excluded.info,saved=excluded.saved",
        params![w.id,serde_json::to_string(w)?,key.map(serde_json::to_string).transpose()?])?;
    Ok(())
}

fn import_kept(db:&Connection,state:&Path)->Result<()>{
    let file=state.join("upgrade-keep.sqlite3");
    if !file.try_exists()?{return Ok(())}
    let src=Connection::open_with_flags(file,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    src.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")?;
    let mut stmt=src.prepare("SELECT id,info,saved FROM kept")?;
    let mut q=stmt.query([])?;
    while let Some(row)=q.next()?{
        let id:String=row.get(0)?;
        let marker=format!("keep:{id}");
        if imported(db,&marker)?{continue}
        let Ok(mut info)=serde_json::from_str::<Info>(&row.get::<_,String>(1)?) else{continue};
        if info.id!=id || !supported_id(&id)
            || !Path::new(&info.cwd).is_absolute() || !crate::session::CLIENTS.contains(&info.kind.as_str()){continue}
        if info.secretary {
            let config=std::fs::read(state.join("secretary.json")).ok().and_then(|s|serde_json::from_slice::<Value>(&s).ok());
            if !config.is_some_and(|c|c["cwd"]==info.cwd && c["client"]==info.kind){continue}
        }
        let tx=db.unchecked_transaction()?;
        let current=rows(&tx)?;
        if !current.iter().any(|i|i.secretary&&info.secretary&&i.id!=id || i.id==id &&
            (!i.starts_new || i.cwd!=info.cwd || i.kind!=info.kind || i.secretary!=info.secretary)){
            let key=row.get::<_,Option<String>>(2)?.and_then(|s|serde_json::from_str::<Key>(&s).ok())
                .filter(|k|k.client.kind()==info.kind && crate::history::verify_saved_identity(k,Path::new(&info.cwd)).is_ok());
            let duplicate=if let Some(k)=&key{find(&tx,k)?.is_some()}else{false};
            info.policy=Default::default();
            if !duplicate || info.secretary {save(&tx,&info,if duplicate{None}else{key.as_ref()},false)?;}
        }
        tx.execute("INSERT INTO imported_pins VALUES(?,?)",params![marker,id])?;
        tx.commit()?;
    }
    Ok(())
}

#[test]
fn unreadable_keep_defers_secretary_stub_until_original_id_returns()->Result<()>{
    let state=std::env::temp_dir().join(format!("keep-retry-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state)?;
    let db=Connection::open_in_memory()?;
    init(&db)?;
    let id="native-2abc-1223344556677889-15";
    let w:Info=serde_json::from_value(json!({"id":id,"kind":"agy","cwd":state,"name":"Secretary","secretary":true,"alive":true,"receive_left":4}))?;
    keep(&state,&w,None)?;
    std::fs::write(state.join("secretary.json"),json!({"client":"agy","cwd":state}).to_string())?;
    let path=state.join("upgrade-keep.sqlite3");
    let original=std::fs::read(&path)?;
    std::fs::write(&path,b"broken fixture")?;
    assert!(migrate(&db,&state).is_err());
    assert!(rows(&db)?.is_empty());
    assert!(!imported(&db,"secretary-config")?);
    std::fs::write(path,original)?;
    migrate(&db,&state)?;
    let list=rows(&db)?;
    assert_eq!(list.len(),1);
    assert!(list[0].secretary && list[0].id==id && list[0].receive_left==0);
    Ok(())
}

#[test]
fn broken_secretary_config_does_not_block_history_import()->Result<()>{
    let state=std::env::temp_dir().join(format!("pin-retry-{}",crate::test_run_id())).join("host");
    std::fs::create_dir_all(&state)?;
    let db=Connection::open_in_memory()?;
    init(&db)?;
    let sec=state.join("secretary.json");
    std::fs::write(&sec,b"{")?;
    let key=Key{client:crate::history::Client::Codex,id:"fixture".into(),log:None};
    let pins=Connection::open(state.join("external-bindings.sqlite3"))?;
    pins.execute_batch("CREATE TABLE external_claims(project,source,window,instance,label)")?;
    pins.execute("INSERT INTO external_claims VALUES(?,'history','pin',?,'codex [Planner]')",
        params![state.to_string_lossy(),serde_json::to_string(&key)?])?;
    assert!(migrate(&db,&state).unwrap_err().to_string().contains("Secretary"));
    assert!(!imported(&db,"secretary-config")?);
    assert_eq!(std::fs::read(&sec)?,b"{");
    let id=find(&db,&key)?.unwrap();
    assert_eq!(crate::ledger::snapshot(&bridge::role_path(&state.to_string_lossy())?,&id)?[0],"Planner");
    assert_eq!(rows(&db)?.len(),1);
    std::fs::write(sec,json!({"client":"agy","cwd":state}).to_string())?;
    migrate(&db,&state)?;
    migrate(&db,&state)?;
    assert_eq!(find(&db,&key)?,Some(id));
    let list=rows(&db)?;
    assert_eq!(list.len(),2);
    assert_eq!(list.iter().filter(|i|i.secretary && !i.alive).count(),1);
    Ok(())
}

#[test]
fn kept_secretary_is_stopped_unique_and_not_resurrected()->Result<()>{
    let state=std::env::temp_dir().join(format!("kept-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state)?;
    let db=Connection::open_in_memory()?;
    init(&db)?;
    let id="native-2abc-1223344556677889-15";
    let w:Info=serde_json::from_value(json!({"id":id,"kind":"agy","cwd":state,"name":"Secretary","secretary":true,"alive":true,"receive_left":4}))?;
    keep(&state,&w,None)?;
    import_kept(&db,&state)?;
    assert!(rows(&db)?.is_empty());
    std::fs::write(state.join("secretary.json"),json!({"client":"agy","cwd":state}).to_string())?;
    migrate(&db,&state)?;
    migrate(&db,&state)?;
    let list=rows(&db)?;
    assert_eq!(list.len(),1);
    let i=&list[0];
    assert!(i.secretary && i.id==id && !i.alive && i.starts_new && i.receive_left==0);
    db.execute("DELETE FROM conversations",[])?;
    migrate(&db,&state)?;
    assert!(rows(&db)?.is_empty());
    Ok(())
}
