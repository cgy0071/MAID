//! Compatible with workbench_roles.notes and workbench_transfer.move.
//! Caller supplies a stable conversation identity, never a display name or pane location.
use anyhow::{ensure, Result};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::path::Path;

const NOTES: &str = "CREATE TABLE IF NOT EXISTS notes(identity TEXT,field TEXT,value TEXT,PRIMARY KEY(identity,field))";
const TRANSFERS: &str = "CREATE TABLE IF NOT EXISTS transfers(source TEXT,target TEXT,fields TEXT,created DEFAULT CURRENT_TIMESTAMP)";
const FIELDS: [&str; 3] = ["role", "task", "handoff"];
pub type Fields = [String; 3];

pub fn snapshot(db: &Path, id: &str) -> Result<Fields> {
    if !db.try_exists()? { return Ok(Fields::default()); }
    let mut c = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    let tx = c.transaction()?;
    if !tx.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='notes')", [], |r| r.get::<_,bool>(0))? {
        return Ok(Fields::default());
    }
    values(&tx, id)
}

fn values(c: &Connection, id: &str) -> Result<Fields> {
    Ok([read(c,id,"role")?,read(c,id,"task")?,read(c,id,"handoff")?])
}

pub fn edit_fields(db: &Path, id: &str, expected: &Fields, next: &Fields) -> Result<()> {
    ensure!(!id.trim().is_empty(), "Select a conversation first");
    ensure!(next.iter().all(|s| s.chars().count() <= 800 && !s.chars().any(char::is_control)), "Each field must be a single line of up to 800 characters");
    let mut c = Connection::open(db)?;
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(NOTES)?;
    ensure!(&values(&tx,id)? == expected, "Fields changed. Reopen the editor before saving.");
    for (field, value) in FIELDS.iter().zip(next) {
        tx.execute("INSERT OR REPLACE INTO notes(identity,field,value) VALUES (?,?,?)",params![id,field,value.trim()])?;
    }
    tx.commit()?;
    Ok(())
}

// A concurrent edit or a role cleared during handoff takes precedence.
pub fn seed_role(db:&Path,id:&str,name:&str)->Result<String>{
    ensure!(!id.is_empty() && !name.trim().is_empty() && !name.chars().any(char::is_control),"Invalid conversation name");
    let c=Connection::open(db)?;
    c.execute_batch(NOTES)?;
    c.execute_batch(TRANSFERS)?;
    c.execute("INSERT OR IGNORE INTO notes(identity,field,value)
               SELECT ?1,'role',?2 WHERE NOT EXISTS(SELECT 1 FROM transfers WHERE source=?1)",params![id,name.trim()])?;
    read(&c,id,"role")
}

pub fn role_labels(db: &Path) -> Result<std::collections::HashMap<String,String>> {
    let c = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    c.busy_timeout(std::time::Duration::ZERO)?;
    let mut stmt = c.prepare("SELECT identity,value FROM notes WHERE field='role'")?;
    let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub fn role(db: &Path, id: &str) -> Result<String> {
    if !db.try_exists()? { return Ok(String::new()); }
    let c = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    if !c.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='notes')", [], |r| r.get::<_,bool>(0))? {
        return Ok(String::new());
    }
    read(&c, id, "role")
}

fn read(c: &Connection, id: &str, field: &str) -> Result<String> {
    Ok(c.query_row("SELECT value FROM notes WHERE identity=? AND field=?", params![id, field], |r| r.get(0)).optional()?.unwrap_or_default())
}

pub fn edit(db: &Path, id: &str, role: &str) -> Result<()> {
    ensure!(!id.trim().is_empty(), "Select a conversation first");
    ensure!(role.chars().count() <= 800 && !role.chars().any(char::is_control), "Invalid role text");
    let c = Connection::open(db)?;
    c.execute_batch(NOTES)?;
    c.execute("INSERT OR REPLACE INTO notes(identity,field,value) VALUES (?,'role',?)", params![id, role.trim()])?;
    Ok(())
}

pub fn transfer(db: &Path, from: &str, to: &str) -> Result<()> {
    let expected = snapshot(db,from)?;
    transfer_checked(db,from,to,&expected)
}

pub fn transfer_checked(db: &Path, from: &str, to: &str, expected: &Fields) -> Result<()> {
    ensure!(!from.is_empty() && !to.is_empty() && from != to, "Select two different conversations");
    let mut c = Connection::open_with_flags(db, OpenFlags::SQLITE_OPEN_READ_WRITE)?;
    let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let mut snapshot = Vec::new();
    for field in FIELDS {
        ensure!(read(&tx, to, field)?.is_empty(), "Destination already has role, task or handoff information");
        snapshot.push(read(&tx, from, field)?);
    }
    ensure!(snapshot.as_slice() == expected, "Source changed. Reopen the transfer before confirming.");
    ensure!(snapshot.iter().any(|v| !v.is_empty()), "No role, task or handoff to transfer");
    for (field, value) in FIELDS.iter().zip(&snapshot) {
        if !value.is_empty() {
            tx.execute("INSERT OR REPLACE INTO notes(identity,field,value) VALUES (?,?,?)", params![to, field, value])?;
        }
        tx.execute("DELETE FROM notes WHERE identity=? AND field=?",params![from,field])?;
    }
    tx.execute_batch(TRANSFERS)?;
    tx.execute("INSERT INTO transfers(source,target,fields) VALUES (?,?,?)",params![from,to,serde_json::to_string(&snapshot)?])?;
    tx.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::{SystemTime, UNIX_EPOCH}};
    #[test]
    fn stale_edits_and_confirmations_preserve_both_sides() -> Result<()> {
        let db = std::env::temp_dir().join(format!("maid-cas-{}-{}.sqlite", std::process::id(),SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()));
        let base = snapshot(&db,"a")?;
        let original = ["Reviewer","validate","read logs"].map(String::from);
        edit_fields(&db,"a",&base,&original)?;
        let updated = ["Reviewer","validate","fresh evidence"].map(String::from);
        edit_fields(&db,"a",&original,&updated)?;
        assert!(edit_fields(&db,"a",&original,&base).is_err());
        assert!(transfer_checked(&db,"a","b",&original).is_err());
        assert_eq!(snapshot(&db,"a")?,updated);
        assert_eq!(snapshot(&db,"b")?,base);
        edit_fields(&db,"b",&base,&["","occupied",""].map(String::from))?;
        assert!(transfer_checked(&db,"a","b",&updated).is_err());
        assert_eq!(snapshot(&db,"b")?[1],"occupied");
        fs::remove_file(db)?;
        Ok(())
    }
    #[test]
    fn reads_python_schema_and_preserves_other_fields_on_transfer() -> Result<()> {
        let db = std::env::temp_dir().join(format!("maid-roles-{}-{}.sqlite",std::process::id(),SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()));
        let src = r#"["host", "one"]"#;
        let dst = r#"["host", "two"]"#;
        assert_eq!(role(&db,src)?, "");
        assert!(!db.exists());
        let c = Connection::open(&db)?;
        c.execute_batch(NOTES)?;
        for (id, field, value) in [(src,"role","Planner"),(src,"task","plan"),(src,"handoff","phase two"),(src,"model","local"),(dst,"task","occupied")] {
            c.execute("INSERT INTO notes VALUES(?,?,?)",params![id,field,value])?;
        }
        assert!(transfer(&db,src,dst).is_err());
        assert_eq!(role(&db,src)?, "Planner");
        c.execute("DELETE FROM notes WHERE identity=?", [dst])?;
        edit(&db, src, " Reviewer ")?;
        transfer(&db,src,dst)?;
        assert!(transfer(&db,src,dst).is_err());
        assert_eq!(role(&db,src)?, "");
        assert_eq!(role(&db,dst)?, "Reviewer");
        assert_eq!(read(&c,src,"model")?, "local");
        assert_eq!(read(&c,dst,"task")?, "plan");
        let history:String = c.query_row("SELECT fields FROM transfers WHERE source=? AND target=?", params![src,dst], |r|r.get(0))?;
        assert_eq!(serde_json::from_str::<Vec<String>>(&history)?, ["Reviewer","plan","phase two"]);
        drop(c);
        fs::remove_file(db)?;
        Ok(())
    }
}
