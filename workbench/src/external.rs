//! Optional Herdr inventory only. Message content comes from local client history.
mod live;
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
            ensure!(text_ok(&r.source) && !matches!(r.source.as_str(),"legacy"|"herdr"|"history") && text_ok(&r.id) && text_ok(&r.instance) && text_ok(&r.name),"Incomplete external identity");
            ensure!(matches!(r.status.as_str(),"running"|"working"|"idle"|"exited"|"unknown"),"Unknown external status");
            r.project=scope.clone();r.claimed=false;out.push(record);
        }
    }
    let sources=live::sources(state)?;
    if let Some(exe)=sources.herdr {out.extend(live::panes(&scope,&live::inventory(&exe)?)?);}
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
            if source!="history" && !out.iter().any(|r|r.source==source && r.id==id && r.instance==instance){
                out.push(Row{project:scope.clone(),source,id,instance,name,status:"unavailable".into(),claimed:true});
            }
        }
    }
    Ok(out)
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
pub fn pin(state:&Path,project:&Path,key:&crate::history::Key)->Result<Row>{
    crate::history::verify_saved_identity(key,project)?;
    let project=canonical(project)?;
    let id=format!("{}:{}",key.client.kind(),key.id);
    let instance=serde_json::to_string(key)?;
    let mut db=Connection::open(state.join("external-bindings.sqlite3"))?;
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    tx.execute_batch(TABLE)?;
    let scope=project.to_string_lossy();
    let ordinal:i64=tx.query_row("SELECT count(*) FROM external_claims WHERE project=? AND source='history'",[&scope],|r|r.get(0))?;
    let name=format!("{} history #{}",key.client.label(),ordinal+1);
    tx.execute("INSERT OR IGNORE INTO external_claims VALUES(?,'history',?,?,?)",params![scope,id,instance,name])?;
    tx.commit()?;
    saved(state,&project)?.into_iter().find(|r|r.source=="history" && r.id==id).context("Saved chat no longer available")
}
fn linked_key(state:&Path,r:&Row)->Result<Option<crate::history::Key>>{
    let path=state.join("external-bindings.sqlite3");
    if !path.try_exists()?{return Ok(None)}
    let db=Connection::open_with_flags(path,OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if !db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='saved_links')",[],|v|v.get::<_,bool>(0))?{return Ok(None)}
    let raw:Option<String>=db.query_row("SELECT locator FROM saved_links WHERE project=? AND window=? AND instance=?",
        params![r.project.to_string_lossy(),r.id,r.instance],|v|v.get(0)).optional()?;
    Ok(raw.map(|v|serde_json::from_str(&v)).transpose()?)
}

pub fn link(state:&Path,r:&Row,key:&crate::history::Key)->Result<Row>{
    let (_,client,_)=serde_json::from_str::<(String,String,Option<String>)>(&r.instance)?;
    ensure!(r.source=="herdr" && client.eq_ignore_ascii_case(key.client.kind()),"Choose a chat from the same client.");
    crate::history::verify_saved_identity(key,&r.project)?;
    let mut db=Connection::open_with_flags(state.join("external-bindings.sqlite3"),OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx=db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    ensure!(stored(&tx,r)?.as_ref()==Some(&r.instance),"Binding changed. Select it again.");
    tx.execute_batch("CREATE TABLE IF NOT EXISTS saved_links(project TEXT,window TEXT,instance TEXT,locator TEXT NOT NULL,PRIMARY KEY(project,window,instance))")?;
    tx.execute("INSERT OR REPLACE INTO saved_links VALUES(?,?,?,?)",
        params![r.project.to_string_lossy(),r.id,r.instance,serde_json::to_string(key)?])?;
    tx.commit()?;
    Ok(r.clone())
}

pub fn unbind(state:&Path,r:&Row)->Result<()>{
    let path=state.join("external-bindings.sqlite3");
    let mut conn=Connection::open_with_flags(path,OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let db=conn.transaction()?;
    if r.source=="herdr" && db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='saved_links')",[],|v|v.get::<_,bool>(0))?{
        db.execute("DELETE FROM saved_links WHERE project=? AND window=? AND instance=?",params![r.project.to_string_lossy(),r.id,r.instance])?;
    }
    let n=db.execute("DELETE FROM external_claims WHERE project=? AND source=? AND window=? AND instance=?",params![r.project.to_string_lossy(),r.source,r.id,r.instance])?;
    ensure!(n==1,"Binding changed or was already removed");db.commit()?;Ok(())
}
pub fn preview(state:&Path,r:&Row)->Result<String>{
    if r.source=="history" {
        return crate::history::messages(&serde_json::from_str(&r.instance)?,&r.project)
    }
    if r.source=="herdr" {
        if let Some(key)=linked_key(state,r)?{return crate::history::messages(&key,&r.project)}
        let (_,client,id)=serde_json::from_str::<(String,String,Option<String>)>(&r.instance)?;
        let Some(id)=id else{return Ok("Choose History (A), select the original chat and press L to link it here.".into())};
        return crate::history::by_id(&client,&id,&r.project)
    }
    let rec=resolve(state,r)?;
    if rec.preview.is_empty(){return Ok("No output was saved for this window.".into())}
    Ok(rec.preview)

}

/// Compare the client's actual resume ID when the optional read-only adapter has one.
pub fn active_history(state: &Path, project: &Path, key: &crate::history::Key) -> Result<bool> {
    // Native clients with verified writer locks can recover without Herdr.
    // Keep positive ownership matches and fail closed for clients without locks.
    let scope=canonical(project)?;
    let check=||->Result<bool>{
        let Some(exe)=live::sources(state)?.herdr else{return Ok(false)};
        let rows=live::panes(&scope,&live::inventory(&exe)?)?;
        Ok(rows.iter().any(|record|matches_history(&record.row,key)))
    };
    match check(){
        Err(_) if matches!(key.client,crate::history::Client::Codex|crate::history::Client::Agy)=>Ok(false),
        result=>result,
    }
}

// Both callers pass project-scoped inventory. Never infer ownership from cwd alone.
pub fn matches_history(row: &Row, key: &crate::history::Key) -> bool {
    !matches!(row.status.as_str(),"exited"|"unavailable") && saved_identity(row,key)
}

pub fn saved_identity(row:&Row,key:&crate::history::Key)->bool{
    if row.source=="history" {
        return serde_json::from_str::<crate::history::Key>(&row.instance).is_ok_and(|k|k.client==key.client && k.id==key.id)
    }
    if row.source != "herdr" {
        return false;
    }
    let Ok((_, agent, Some(id))) = serde_json::from_str::<(String, String, Option<String>)>(&row.instance) else { return false; };
    agent.eq_ignore_ascii_case(key.client.kind()) && id.eq_ignore_ascii_case(&key.id)
}

#[cfg(test)] mod tests {
use super::*;
use serde_json::json;
fn temp()->Result<PathBuf>{static NEXT:std::sync::atomic::AtomicUsize=std::sync::atomic::AtomicUsize::new(0);let s=std::env::temp_dir().join(format!("maid-ext-{}-{}-{}",std::process::id(),NEXT.fetch_add(1,std::sync::atomic::Ordering::Relaxed),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));fs::create_dir(&s)?;Ok(s)}
#[test] fn unavailable_herdr_does_not_block_native_lock_checks()->Result<()>{
    use crate::history::{Key, Client};
    let state=temp()?;
    fs::write(state.join("external-sources.json"),json!({"herdr":state.join("herdr.exe")}).to_string())?;
    for client in [Client::Codex,Client::Agy,Client::Pi] {
        let key=Key{client,id:"saved".into(),log:None};
        let check=active_history(&state,&state,&key);
        if client==Client::Pi {assert!(check.is_err())} else {assert!(!check?)}
    }
    fs::write(state.join("external-sources.json"),b"invalid")?;
    let key=Key{client:Client::Codex,id:"saved".into(),log:None};
    assert!(!active_history(&state,&state,&key)?);
    fs::remove_file(state.join("external-sources.json"))?;
    assert!(!active_history(&state,&state,&key)?);
    fs::remove_dir(state)?;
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
#[test] fn herdr_without_id_never_reads_a_screen()->Result<()>{
 let state=temp()?;
 let row=Row{project:state.clone(),source:"herdr".into(),id:"pane".into(),instance:r#"["term","codex",null]"#.into(),name:"Example".into(),status:"idle".into(),claimed:true};
 assert!(preview(&state,&row)?.contains("History"));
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
    let key=crate::history::Key{client:crate::history::Client::Codex,id:"first".into(),log:None};
    let newer=live::panes(&root,&list("second"))?.remove(0).row;
    row.status="unavailable".into();
    assert!(saved_identity(&row,&key));
    assert!(!matches_history(&row,&key));
    assert!(!saved_identity(&newer,&key));
    Ok(())
}
