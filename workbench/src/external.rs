//! External windows default to snapshots. Herdr input requires an explicit user action.
//! or arbitrary transcript paths. A live adapter exports an atomically replaced project-scoped
//! snapshot. Historical Python host sessions supply metadata only.
mod live;

pub fn can_reply(r:&Row)->bool{
    r.claimed && !matches!(r.status.as_str(),"unavailable"|"exited") && r.source=="herdr" &&
        serde_json::from_str::<(String,String,Option<String>)>(&r.instance)
            .is_ok_and(|(terminal,agent,_)| text_ok(&terminal) && text_ok(&agent) && !agent.eq_ignore_ascii_case("shell"))
}
pub fn keyboard(state:&Path,r:&Row,keys:&[String],cancel:&std::sync::atomic::AtomicBool)->Result<()> {
    ensure!(can_reply(r) && !r.id.starts_with('-'),"Not a linked AI window");
    let exe=live::sources(state)?.herdr.context("Herdr disabled")?;
    let mut db=Connection::open_with_flags(state.join("external-bindings.sqlite3"),OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    ensure!(stored(&tx,r)?.as_ref()==Some(&r.instance),"Binding changed");
    let list=live::command(&exe,&["pane","list"])?;
    let rows=live::panes(&r.project,&list)?;
    ensure!(rows.iter().any(|v|v.row.id==r.id && v.row.instance==r.instance && v.row.status!="exited"),"Agent changed or exited");
    if keys.is_empty() || cancel.load(std::sync::atomic::Ordering::Acquire){return Ok(())}
    let mut args=vec!["agent","send-keys",&r.id];
    args.extend(keys.iter().map(String::as_str));
    live::command(&exe,&args).map_err(|_|anyhow::anyhow!("Key delivery uncertain. Check Herdr."))?;
    Ok(())
}

pub fn reply(state:&Path,r:&Row,message:&str,expected:&str)->Result<()> {
    let exe=live::sources(state)?.herdr.context("Herdr disabled")?;
    let mut db=Connection::open_with_flags(state.join("external-bindings.sqlite3"),OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    ensure!(stored(&tx,r)?.as_ref()==Some(&r.instance),"Binding changed");
    ensure!(!expected.trim().is_empty() && live::checked_read(r,|args|live::command(&exe,args))? == expected,
            "Output changed. Check the chat and reopen Reply.");
    checked_prompt(r,message,|args|live::command(&exe,args))
}

fn checked_prompt(r:&Row,message:&str,mut run:impl FnMut(&[&str])->Result<Vec<u8>>)->Result<()>{
    ensure!(can_reply(r) && !message.starts_with('-') && !message.trim().is_empty() && message.len()<=8192 && !message.chars().any(|c|c.is_control() && c!='\n'),"Invalid reply or target");
    let list=run(&["pane","list"])?;
    let current=live::panes(&r.project,&list)?.into_iter().find(|v|v.row.id==r.id && v.row.instance==r.instance).context("Window changed. Reopen it.")?;
    ensure!(matches!(current.row.status.as_str(),"idle"|"done"),"Agent not idle. Check Herdr.");
    run(&["agent","prompt",&r.id,message]).map_err(|_|anyhow::anyhow!("Delivery uncertain. Check Herdr before retrying."))?;
    Ok(())
}
use anyhow::{ensure, Context, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, fs, io::Read, path::{Path, PathBuf}};

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Row {
    pub project: PathBuf, pub source:String, pub id:String, pub instance:String,
    pub name:String, pub status:String, #[serde(default)] pub claimed:bool,
}
#[derive(Deserialize)]
struct Export { schema:String, windows:Vec<Record> }
#[derive(Deserialize)]
struct Record { #[serde(flatten)] row:Row, #[serde(default)] preview:String }
const TABLE:&str="CREATE TABLE IF NOT EXISTS external_claims(project TEXT NOT NULL,source TEXT NOT NULL,window TEXT NOT NULL,instance TEXT NOT NULL,label TEXT NOT NULL, PRIMARY KEY(project,source,window))";
fn text_ok(t:&str)->bool{!t.trim().is_empty() && t.chars().count()<=256 && !t.chars().any(char::is_control)}
fn canonical(p:&Path)->Result<PathBuf>{Ok(fs::canonicalize(p)?)}
fn candidates(state:&Path,project:&Path)->Result<Vec<Record>> {
    let scope=canonical(project)?;
    let mut out=Vec::new();
    let path=state.join("external-windows.json");
    if path.try_exists()? {
        let mut bytes=Vec::new();
        fs::File::open(path)?.take(2_097_153).read_to_end(&mut bytes)?;
        ensure!(bytes.len()<=2_097_152,"External snapshot too large");
        let data:Export=serde_json::from_slice(&bytes)?;
        ensure!(data.schema=="maid.external-windows.v1" && data.windows.len()<=512,"Unsupported external snapshot");
        for mut record in data.windows {
            let r=&mut record.row;
            if !r.project.is_absolute() || canonical(&r.project).ok().as_ref()!=Some(&scope){continue}
            ensure!(text_ok(&r.source) && !matches!(r.source.as_str(),"legacy"|"herdr") && text_ok(&r.id) && text_ok(&r.instance) && text_ok(&r.name),"Incomplete external identity");
            ensure!(matches!(r.status.as_str(),"running"|"working"|"idle"|"exited"|"unknown"),"Unknown external status");
            r.project=scope.clone();r.claimed=false;out.push(record);
        }
    }
    let sources=live::sources(state)?;
    if let Some(exe)=sources.herdr {out.extend(live::panes(&scope,&live::command(&exe,&["pane","list"])?)?);}
    let legacy=sources.legacy_db.unwrap_or_else(||state.join("workbench.sessions.sqlite3"));
    if legacy.try_exists()? {
        let db=Connection::open_with_flags(&legacy,OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        if db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='sessions')",[],|r|r.get::<_,bool>(0))?{
            // Mixed Windows long/short components can spell the same on-disk folder.
            // Resolve only project metadata before selecting any session record.
            let wanted=scope.clone();
            db.create_scalar_function("maid_project_matches",1,rusqlite::functions::FunctionFlags::SQLITE_UTF8 | rusqlite::functions::FunctionFlags::SQLITE_DIRECTONLY,move |ctx| {
                let raw=ctx.get::<Option<String>>(0)?;
                Ok(raw.as_deref().map(Path::new).filter(|p|p.is_absolute()).and_then(|p|canonical(p).ok()).as_ref()==Some(&wanted))
            })?;
            let mut st=db.prepare("SELECT id,record FROM sessions WHERE json_valid(record) AND maid_project_matches(json_extract(record,'$.project')) ORDER BY rowid DESC LIMIT 512")?;
            let mut rows=st.query([])?;
            while let Some(row)=rows.next()? {
                let id:String=row.get(0)?;let data:serde_json::Value=serde_json::from_str(&row.get::<_,String>(1)?)?;
                if data["id"].as_str()!=Some(&id)||data["kind"]=="secretary"||!text_ok(&id){continue}
                let Some(label)=data["label"].as_str().filter(|s|text_ok(s)) else {continue};
                let Some(prj)=data["project"].as_str() else {continue};
                if canonical(Path::new(prj)).ok().as_ref()!=Some(&scope){continue}
                let inst=serde_json::to_string(&(id.as_str(),&data["created"],&data["pid"],&data["client"]))?;
                out.push(Record{row:Row{project:scope.clone(),source:"legacy".into(),id,instance:inst,name:label.into(),status:(if data["state"]=="exited"{"exited"}else{"unknown"}).into(),claimed:false},preview:String::new()});
            }
        }
    }
    let mut seen=HashSet::new();
    for rec in &out{ensure!(seen.insert((&rec.row.source,&rec.row.id)),"Ambiguous external identity; refresh the source");}
    Ok(out)
}
pub fn list(state:&Path,project:&Path)->Result<Vec<Row>>{
    let path=state.join("external-bindings.sqlite3");
    let conn=if path.try_exists()?{Some(Connection::open_with_flags(path,OpenFlags::SQLITE_OPEN_READ_ONLY)?)}else{None};
    let mut out=Vec::new();
    for rec in candidates(state,project)?{
        let mut r=rec.row;
        if let Some(db)=conn.as_ref(){r.claimed=stored(db,&r)?.as_ref()==Some(&r.instance);}
        out.push(r);
    }
    if let Some(db)=conn.as_ref(){
        let scope=canonical(project)?;
        let mut stmt=db.prepare("SELECT source,window,instance,label FROM external_claims WHERE project=?")?;
        let mut rows=stmt.query([scope.to_string_lossy()])?;
        while let Some(rec)=rows.next()?{
            let (source,id,instance,name):(String,String,String,String)=(rec.get(0)?,rec.get(1)?,rec.get(2)?,rec.get(3)?);
            if !out.iter().any(|r|r.source==source && r.id==id && r.instance==instance){
                out.push(Row{project:scope.clone(),source,id,instance,name,status:"unavailable".into(),claimed:true});
            }
        }
    }
    Ok(out)
}
/// Reopen the navigation tree without requesting another application's pane list or transcript.
pub fn inventory(state:&Path)->Option<Vec<u8>>{
    let exe=live::sources(state).ok()?.herdr?;
    live::command(&exe,&["pane","list"]).ok()
}
pub fn update_link(r:&mut Row,inventory:Option<&[u8]>) -> bool {
    if r.source!="herdr"{return false}
    r.status="unavailable".into();
    let Some(items)=inventory.and_then(|bytes|live::panes(&r.project,bytes).ok()) else{return false};
    let Some(current)=items.into_iter().find(|v|v.row.id==r.id).map(|v|v.row) else{return false};
    if current.instance==r.instance {r.status=current.status;return false}
    let parse=|v:&str|serde_json::from_str::<(String,String,Option<String>)>(v).ok();
    matches!((parse(&r.instance),parse(&current.instance)),
        (Some((t,a,Some(old))),Some((u,b,Some(new)))) if t==u && a==b && old!=new)
}
pub fn saved(state:&Path,project:&Path)->Result<Vec<Row>>{
    let path=state.join("external-bindings.sqlite3");
    if !path.try_exists()?{return Ok(vec![])}
    let db=Connection::open_with_flags(path,OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let scope=canonical(project)?;
    let mut q=db.prepare("SELECT source,window,instance,label FROM external_claims WHERE project=?")?;
    let entries=q.query_map([scope.to_string_lossy()],|r|Ok(Row{project:scope.clone(),source:r.get(0)?,id:r.get(1)?,instance:r.get(2)?,name:r.get(3)?,status:"unknown".into(),claimed:true}))?;
    Ok(entries.collect::<rusqlite::Result<Vec<_>>>()?)
}
fn stored(db:&Connection,r:&Row)->Result<Option<String>>{
    Ok(db.query_row("SELECT instance FROM external_claims WHERE project=? AND source=? AND window=?",params![r.project.to_string_lossy(),r.source,r.id],|v|v.get(0)).optional()?)
}
fn resolve(state:&Path,r:&Row)->Result<Record>{
    candidates(state,&r.project)?.into_iter().find(|v|v.row.id==r.id && v.row.source==r.source && v.row.instance==r.instance).context("Window changed or closed; refresh the project")
}
pub fn claim(state:&Path,r:&Row)->Result<()>{
    let mut db=Connection::open(state.join("external-bindings.sqlite3"))?;
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute_batch(TABLE)?;
    let rec=resolve(state,r)?.row;
    if let Some(old)=stored(&tx,&rec)?{ensure!(old==rec.instance,"Previous binding exists. Unbind it before attaching a reused window");}
    else{tx.execute("INSERT INTO external_claims VALUES(?,?,?,?,?)",params![rec.project.to_string_lossy(),rec.source,rec.id,rec.instance,rec.name])?;}
    tx.commit()?;Ok(())
}
pub fn unbind(state:&Path,r:&Row)->Result<()>{
    let path=state.join("external-bindings.sqlite3");
    let db=Connection::open_with_flags(path,OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let n=db.execute("DELETE FROM external_claims WHERE project=? AND source=? AND window=? AND instance=?",params![r.project.to_string_lossy(),r.source,r.id,r.instance])?;
    ensure!(n==1,"Binding changed or was already removed");Ok(())
}
pub fn current_preview(state:&Path,old:&Row)->Result<String>{
    ensure!(old.source=="herdr","Select a Herdr window");
    let bytes=inventory(state).context("Cannot read Herdr inventory")?;
    let row=live::panes(&old.project,&bytes)?.into_iter().map(|v|v.row)
        .find(|r|r.id==old.id && r.status!="exited").context("Original pane closed or moved")?;
    let identity=|r:&Row|serde_json::from_str::<(String,String,Option<String>)>(&r.instance);
    let (terminal,agent,_)=identity(old)?;
    let (current,client,_)=identity(&row)?;
    ensure!(terminal==current && agent==client,"Terminal or client changed. Select a live window in External.");
    preview(state,&row)
}

pub fn preview(state:&Path,r:&Row)->Result<String>{
    if r.source=="herdr"{let exe=live::sources(state)?.herdr.context("External source disabled")?;return live::checked_read(r,|args|live::command(&exe,args));}
    let rec=resolve(state,r)?;
    if rec.preview.is_empty(){return Ok("No output was saved for this window.".into())}
    Ok(rec.preview)

}

/// Compare the client's actual resume ID when the optional read-only adapter has one.
pub fn active_history(state: &Path, project: &Path, key: &crate::history::Key) -> Result<bool> {
    let Some(exe) = live::sources(state)?.herdr else { return Ok(false); };
    let scope = canonical(project)?;
    let rows = live::panes(&scope, &live::command(&exe, &["pane", "list"])?)?;
    Ok(rows.iter().any(|record| matches_history(&record.row, key)))
}

// Both callers pass project-scoped inventory. Never infer ownership from cwd alone.
pub fn matches_history(row: &Row, key: &crate::history::Key) -> bool {
    if row.source != "herdr" || matches!(row.status.as_str(), "exited" | "unavailable") {
        return false;
    }
    let Ok((_, agent, Some(id))) = serde_json::from_str::<(String, String, Option<String>)>(&row.instance) else { return false; };
    agent.eq_ignore_ascii_case(key.client.kind()) && id.eq_ignore_ascii_case(&key.id)
}

#[cfg(test)] mod tests {
use super::*;
use serde_json::json;
fn temp()->Result<PathBuf>{static NEXT:std::sync::atomic::AtomicUsize=std::sync::atomic::AtomicUsize::new(0);let s=std::env::temp_dir().join(format!("maid-ext-{}-{}-{}",std::process::id(),NEXT.fetch_add(1,std::sync::atomic::Ordering::Relaxed),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));fs::create_dir(&s)?;Ok(s)}
#[test]
fn reply_only_submits_once_to_matching_idle_agent()->Result<()>{
    let root=temp()?.canonicalize()?;
    let list=|terminal:&str,status:&str|json!({"result":{"panes":[{
        "cwd":root,"agent":"codex","terminal_id":terminal,"pane_id":"w1:p1","agent_status":status
    }]}}).to_string().into_bytes();
    let mut row=live::panes(&root,&list("one","idle"))?.remove(0).row;
    row.claimed=true;
    update_link(&mut row,Some(&list("two","idle")));
    assert!(!can_reply(&row));
    update_link(&mut row,Some(&list("one","working")));
    assert!(can_reply(&row) && row.status=="working");
    row.name="Reviewer".into(); // Saved display labels are independent of the bound client.
    let mut shell=row.clone();
    shell.instance=serde_json::to_string(&("one","Shell",None::<String>))?;
    assert!(!can_reply(&shell));
    checked_prompt(&row,"hello",|args|{
        if args==["pane","list"] {return Ok(list("one","done"))}
        assert_eq!(args,["agent","prompt","w1:p1","hello"]);
        Ok(vec![])
    })?;
    for (terminal,status) in [("two","idle"),("one","working"),("one","blocked"),("one","unknown")]{
        assert!(checked_prompt(&row,"hello",|args|{
            assert_eq!(args,["pane","list"]);Ok(list(terminal,status))
        }).is_err());
    }
    let mut sends=0;
    let result=checked_prompt(&row,"hello",|args|{
        if args==["pane","list"] {return Ok(list("one","idle"))}
        assert_eq!(args,["agent","prompt","w1:p1","hello"]);
        sends+=1;anyhow::bail!("lost response")
    });
    assert!(result.is_err());assert_eq!(sends,1);
    row.claimed=false;
    assert!(checked_prompt(&row,"no",|_|panic!()).is_err());
    fs::remove_dir(root)?;
    Ok(())
}
#[test] fn fake_transport_refuses_recycled_pane_and_keeps_unbind_safe()->Result<()>{
 let state=temp()?;let p=state.join("alpha");let q=state.join("beta");fs::create_dir(&p)?;fs::create_dir(&q)?;
 let source=|instance:&str,output:&str|{
    let mut windows=vec![];
    for (project,body) in [(&p,output),(&q,"other project")]{
       windows.push(json!({"project":project,"source":"fixture","id":"slot-1","instance":instance,"status":"running","name":"Reviewer","preview":body}));
    }
    fs::write(state.join("external-windows.json"),json!({"schema":"maid.external-windows.v1","windows":windows}).to_string())
 };
 source("first","visible")?;
 let old=list(&state,&p)?.pop().unwrap();
 assert!(!old.claimed);assert_eq!(preview(&state,&old)?,"visible");
 assert!(!state.join("external-bindings.sqlite3").exists());
 claim(&state,&old)?;assert!(list(&state,&p)?[0].claimed);
 source("second","new conversation")?;
 assert!(preview(&state,&old).is_err());assert!(claim(&state,&old).is_err());
 let rows=list(&state,&p)?;assert_eq!(rows.len(),2);assert_eq!(rows[1].status,"unavailable");
 assert!(claim(&state,&rows[0]).is_err());unbind(&state,&rows[1])?;
 claim(&state,&rows[0])?;assert!(unbind(&state,&old).is_err());assert!(list(&state,&p)?[0].claimed);
 assert_eq!(preview(&state,&rows[0])?,"new conversation");
 Ok(())
}
#[test] fn historical_db_without_transcript_is_not_a_live_session()->Result<()>{
 let state=temp()?;let p=state.join("alpha");fs::create_dir(&p)?;
 let db=Connection::open(state.join("workbench.sessions.sqlite3"))?;
 db.execute_batch("CREATE TABLE sessions(id TEXT PRIMARY KEY, record TEXT NOT NULL)")?;
 let rec=json!({"id":"one","label":"Old session","client":"codex","kind":"executor","project":p,"state":"running","pid":15,"created":7});
 db.execute("INSERT INTO sessions VALUES('one',?)",[rec.to_string()])?;drop(db);
 let rows=list(&state,&p)?;assert_eq!(rows.len(),1);assert_eq!(rows[0].status,"unknown");assert!(preview(&state,&rows[0])?.contains("No output"));
 Ok(())
}
#[test] fn native_adapter_discards_body_if_terminal_changes_during_read()->Result<()>{
 let state=temp()?;let scope=canonical(&state)?;
 let reply=|term:&str| serde_json::to_vec(&json!({"result":{"panes":[{"pane_id":"slot","terminal_id":term,"cwd":state,"agent":"codex","agent_status":"working","agent_session":{"kind":"id","agent":"codex","value":"thread"}}]}}));
 let row=live::panes(&scope,&reply("old")?)?.remove(0).row;
 let mut calls=vec![];
 let stale=live::checked_read(&row,|args|{calls.push(args.join(" "));Ok(match calls.len(){1=>reply("old")?,2=>b"must not return".to_vec(),_=>reply("new")?})});
 assert!(stale.is_err());assert_eq!(calls,["pane list","pane read slot --lines 150 --raw","pane list"]);
 let ok=live::checked_read(&row,|args|Ok(if args[1]=="list"{reply("old")?}else{b"expected".to_vec()}))?;
 assert_eq!(ok,"expected");
 fs::write(state.join("external-sources.json"),r#"{"herdr":"relative.exe"}"#)?;
 assert!(live::sources(&state).is_err());
 Ok(())
}
}

#[test]
fn changed_chat_is_distinct_from_reused_terminal() -> Result<()> {
    let root=std::env::current_dir()?.canonicalize()?;
    let list=|id:&str|serde_json::json!({"result":{"panes":[{
        "cwd":root,"agent":"codex","terminal_id":"one","pane_id":"pane","agent_status":"idle",
        "agent_session":{"agent":"codex","kind":"id","value":id}
    }]}}).to_string().into_bytes();
    let mut row=live::panes(&root,&list("first"))?.remove(0).row;
    row.claimed=true;
    let saved=row.instance.clone();
    assert!(update_link(&mut row,Some(&list("second"))));
    assert_eq!(row.instance,saved);
    assert!(!can_reply(&row));
    assert!(!update_link(&mut row,Some(&list("first"))));
    assert!(can_reply(&row));
    Ok(())
}
