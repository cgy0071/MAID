use anyhow::{ensure, Result};
use rusqlite::{params, Connection, OptionalExtension};
use serde_json::{json, Value};

pub const FILES: &str = include_str!("../../skills/maid-project-files/SKILL.md");

pub fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS project_file_skills(root TEXT PRIMARY KEY);
         CREATE TEMP TABLE IF NOT EXISTS window_file_skills(
             root TEXT, window TEXT, enabled INTEGER NOT NULL, PRIMARY KEY(root,window));"
    )?;
    Ok(())
}

pub fn settings(db: &Connection, root: &str, id: &str, set: Option<&str>) -> Result<Value> {
    ensure!(!root.is_empty(), "Missing project path");
    if set==Some("toggle"){
        let current=settings(db,root,id,None)?;
        return settings(db,root,id,Some(if current["active"]==true{"off"}else{"on"}))
    }
    if let Some(mode) = set {
        match (id.is_empty(), mode) {
            (true, "on") => db.execute("INSERT OR IGNORE INTO project_file_skills VALUES(?)", [root])?,
            (true, "off") => db.execute("DELETE FROM project_file_skills WHERE root=?", [root])?,
            (false, "inherit") => db.execute("DELETE FROM window_file_skills WHERE root=? AND window=?", [root,id])?,
            (false, "on" | "off") => db.execute("INSERT OR REPLACE INTO window_file_skills VALUES(?,?,?)", params![root,id,mode=="on"])?,
            _ => anyhow::bail!("Invalid skill scope or mode"),
        };
    }
    let project: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM project_file_skills WHERE root=?)", [root], |r|r.get(0))?;
    let local: Option<bool> = db.query_row("SELECT enabled FROM window_file_skills WHERE root=? AND window=?", [root,id], |r|r.get(0)).optional()?;
    Ok(json!({"project":project, "window":local,"active":local.unwrap_or(project)}))
}

pub fn instructions(db:&Connection, root:&str, id:&str)->Result<Value>{
    let state=settings(db,root,id,None)?;
    Ok(if state["active"]==true{
        json!([{"name":"maid-project-files","scope":if state["window"].is_null(){"project"}else{"window"},"instructions":FILES}])
    }else{json!([])})
}

#[test]
fn project_default_survives_reopen_but_override_expires()->Result<()> {
    let path=std::env::temp_dir().join(format!("maid-skill-{}-{}.sqlite",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
    {
        let db=Connection::open(&path)?;
        init(&db)?;
        settings(&db,"docs","",Some("on"))?;
        settings(&db,"docs","draft",Some("off"))?;
        assert_eq!(settings(&db,"docs","draft",None)?["active"],false);
    }
    let db=Connection::open(&path)?;
    init(&db)?;
    assert_eq!(instructions(&db,"docs","draft")?[0]["scope"],"project");
    assert_eq!(instructions(&db,"lab","draft")?,json!([]));
    drop(db);
    std::fs::remove_file(path)?;
    Ok(())
}

#[test]
fn windows_override_only_their_own_project_until_disconnect()->Result<()> {
    let db=Connection::open_in_memory()?;
    init(&db)?;
    settings(&db,"alpha","",Some("on"))?;
    settings(&db,"alpha","a",Some("off"))?;
    assert_eq!(instructions(&db,"alpha","a")?,json!([]));
    assert_eq!(instructions(&db,"alpha","b")?[0]["scope"],"project");
    assert_eq!(instructions(&db,"beta","b")?,json!([]));
    settings(&db,"beta","a",Some("on"))?;
    assert_eq!(instructions(&db,"beta","a")?[0]["scope"],"window");
    settings(&db,"beta","a",Some("inherit"))?;
    assert_eq!(instructions(&db,"beta","a")?,json!([]));
    assert!(settings(&db,"alpha","",Some("inherit")).is_err());
    Ok(())
}
