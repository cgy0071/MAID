//! Durable handoff for saved client conversations. No transcript, input,
//! credentials or receive grants are copied to a replacement process.
use anyhow::{ensure, Result};
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::path::Path;

#[derive(Deserialize, Serialize)]
pub(super) struct Checkpoint {
    pub info: crate::host::Info,
    pub key: crate::history::Key,
    pub rows: u16,
    pub cols: u16,
    pub color: Option<bool>,
}

impl Checkpoint {
    pub fn validate_identity(&self, id: &str) -> Result<()> {
        ensure!(self.info.id == id && id.starts_with("native-"), "Invalid window identity");
        ensure!(self.info.kind == self.key.client.kind(), "Saved client identity changed");
        ensure!(Path::new(&self.info.cwd).is_absolute(), "Missing original project");
        ensure!((1..=200).contains(&self.rows) && (1..=500).contains(&self.cols),
            "Invalid saved terminal dimensions");
        self.key.client.resume_spec(&self.key.id)?;
        Ok(())
    }
}

pub(super) fn valid_host_build(build: &str) -> bool {
    build.strip_prefix("host-1-").is_some_and(|hash|
        hash.len()==16 && hash.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

pub(super) fn init(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS upgrade_checkpoints (
            id TEXT PRIMARY KEY,
            target TEXT NOT NULL,
            record TEXT NOT NULL,
            progress TEXT NOT NULL CHECK(progress IN ('closing','pending','starting','failed'))
        );
        CREATE TABLE IF NOT EXISTS upgrade_recovered_failures (
            id TEXT, target TEXT, record TEXT, recovered_by TEXT, recovered_at TEXT
        );"
    )?;
    Ok(())
}

pub(super) fn reserve(db: &Connection, target: &str, records: &[Checkpoint]) -> Result<()> {
    persist(db, target, records, "closing")
}

pub(super) fn stage(db: &Connection, target: &str, records: &[Checkpoint]) -> Result<()> {
    persist(db, target, records, "pending")
}

fn persist(db: &Connection, target: &str, records: &[Checkpoint], progress: &str) -> Result<()> {
    if records.is_empty() { return Ok(()); }
    ensure!(valid_host_build(target), "Invalid replacement host build");
    let tx = db.unchecked_transaction()?;
    for checkpoint in records {
        let id = &checkpoint.info.id;
        checkpoint.validate_identity(id)?;
        let record = serde_json::to_string(checkpoint)?;
        let inserted = tx.execute(
            "INSERT INTO upgrade_checkpoints (id,target,record,progress) VALUES (?1,?2,?3,?4)
                ON CONFLICT(id) DO UPDATE SET record=excluded.record, progress=excluded.progress
                WHERE upgrade_checkpoints.target=excluded.target
                  AND upgrade_checkpoints.progress='closing' AND excluded.progress='pending'",
            params![id, target, record, progress],
        )?;
        if inserted == 0 {
            let unchanged: bool = tx.query_row(
                "SELECT target=?2 AND record=?3 AND progress=?4 FROM upgrade_checkpoints WHERE id=?1",
                params![id, target, record, progress], |r| r.get(0),
            )?;
            ensure!(unchanged, "A different recovery record exists for this window");
        }
    }
    tx.commit()?;
    Ok(())
}

pub(super) fn discard_reservation(db: &Connection, id: &str) -> Result<()> {
    db.execute("DELETE FROM upgrade_checkpoints WHERE id=?1 AND progress='closing'", [id])?;
    Ok(())
}

pub(super) fn pending(db: &Connection, target: &str) -> Result<Vec<(String, String)>> {
    let mut rows = db.prepare(
        "SELECT id, record FROM upgrade_checkpoints WHERE target=?1 AND progress='pending' ORDER BY rowid"
    )?;
    let pending = rows.query_map([target], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<rusqlite::Result<_>>()?;
    Ok(pending)
}

pub(super) fn begin(db: &Connection, id: &str) -> Result<()> {
    ensure!(db.execute(
        "UPDATE upgrade_checkpoints SET progress='starting' WHERE id=?1 AND progress='pending'", [id]
    )? == 1, "Saved window is no longer pending");
    Ok(())
}

pub(super) fn finish(db: &Connection, id: &str) -> Result<()> {
    let tx=db.unchecked_transaction()?;
    let record:String=tx.query_row(
        "SELECT record FROM upgrade_checkpoints WHERE id=?1 AND progress='starting'",
        [id], |r|r.get(0))?;
    let restored:Checkpoint=serde_json::from_str(&record)?;
    // Spawning consumes this checkpoint, but a trust or occupancy prompt
    // can still block recovery. Only the host's idle check clears old failures.
    restored.validate_identity(id)?;
    ensure!(tx.execute(
        "DELETE FROM upgrade_checkpoints WHERE id=?1 AND progress='starting'", [id]
    )? == 1, "Saved window launch could not be committed");
    tx.commit()?;
    Ok(())
}

pub(super) fn archive_resolved(tx:&Connection,id:&str,restored:&Checkpoint)->Result<()> {
    restored.validate_identity(id)?;
    let failed=tx.prepare("SELECT id,target,record FROM upgrade_checkpoints WHERE progress='failed'")?
        .query_map([], |r| Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    for (old,target,data) in failed {
        let Ok(cp)=serde_json::from_str::<Checkpoint>(&data) else {continue};
        if cp.validate_identity(&old).is_ok() && cp.key.client==restored.key.client &&
            cp.key.id==restored.key.id && cp.info.cwd==restored.info.cwd && cp.info.secretary==restored.info.secretary {
            tx.execute("INSERT INTO upgrade_recovered_failures VALUES (?1,?2,?3,?4,CURRENT_TIMESTAMP)",
                params![old,target,data,id])?;
            tx.execute("DELETE FROM upgrade_checkpoints WHERE id=?1 AND progress='failed'",[old])?;
        }
    }
    Ok(())
}

pub(super) fn fail(db: &Connection, id: &str) -> Result<()> {
    db.execute("UPDATE upgrade_checkpoints SET progress='failed' WHERE id=?1", [id])?;
    Ok(())
}

pub(super) fn needs_review(db: &Connection, target: &str) -> Result<bool> {
    // A pending record for another build remains inert too (e.g. rollback).
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM upgrade_checkpoints WHERE target=?1)", [target], |row| row.get(0)
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    const CURRENT: &str = "host-1-1234567890abcdef";
    const OTHER: &str = "host-1-0000000000000000";

    fn cp(id: &str) -> Checkpoint {
        Checkpoint {
            info: crate::host::Info { id:id.into(), cwd:std::env::temp_dir().to_string_lossy().into(),
                kind:"codex".into(), name:"codex #1".into(), secretary:false, alive:true, receive_left:0,policy:Default::default(),starts_new:false,activity:String::new() },
            key: crate::history::Key { client:crate::history::Client::Codex,
                id:"10000000-0000-0000-0000-000000000001".into(), log:None },
            rows:24, cols:80, color:Some(true),
        }
    }

    #[test]
    fn only_target_build_can_resume_and_ambiguous_launch_is_never_replayed() -> Result<()> {
        let db = Connection::open_in_memory()?;
        init(&db)?;
        stage(&db, CURRENT, &[cp("native-test")])?;
        stage(&db, CURRENT, &[cp("native-test")])?;
        assert!(stage(&db, OTHER, &[cp("native-test")]).is_err());
        assert!(pending(&db, OTHER)?.is_empty());
        let next = pending(&db, CURRENT)?;
        assert_eq!(next.len(), 1);
        let decoded: Checkpoint = serde_json::from_str(&next[0].1)?;
        decoded.validate_identity("native-test")?;
        assert_eq!(decoded.color, Some(true));
        begin(&db, "native-test")?;
        assert!(pending(&db, CURRENT)?.is_empty());
        assert!(needs_review(&db, CURRENT)?);
        finish(&db, "native-test")?;
        assert!(!needs_review(&db, CURRENT)?);
        Ok(())
    }

    #[test]
    fn reserved_but_unconfirmed_exit_is_not_replayed() -> Result<()> {
        let db = Connection::open_in_memory()?;
        init(&db)?;
        reserve(&db, CURRENT, &[cp("native-test")])?;
        assert!(needs_review(&db, CURRENT)?);
        assert!(pending(&db, CURRENT)?.is_empty());
        assert!(stage(&db, OTHER, &[cp("native-test")]).is_err());
        stage(&db, CURRENT, &[cp("native-test")])?;
        assert_eq!(pending(&db, CURRENT)?.len(), 1);
        discard_reservation(&db, "native-test")?;
        assert_eq!(pending(&db, CURRENT)?.len(), 1, "Close cleanup must not remove a committed transfer");
        Ok(())
    }

    #[test]
    fn spawn_preserves_failures_until_idle_reconciliation() -> Result<()> {
        let db=Connection::open_in_memory()?;
        init(&db)?;
        let mut different=cp("native-other");
        different.key.id="10000000-0000-0000-0000-000000000002".into();
        stage(&db,CURRENT,&[cp("native-first"),different,cp("native-retry")])?;
        fail(&db,"native-first")?;
        fail(&db,"native-other")?;
        begin(&db,"native-retry")?;
        finish(&db,"native-retry")?;
        assert_eq!(db.query_row("SELECT count(*) FROM upgrade_checkpoints WHERE progress='failed'",[],|r|r.get::<_,usize>(0))?,2);
        assert_eq!(db.query_row("SELECT count(*) FROM upgrade_recovered_failures",[],|r|r.get::<_,usize>(0))?,0);
        assert!(pending(&db,CURRENT)?.is_empty());
        let tx=db.unchecked_transaction()?;
        archive_resolved(&tx,"native-retry",&cp("native-retry"))?;
        tx.commit()?;
        assert!(needs_review(&db,CURRENT)?);
        assert_eq!(db.query_row("SELECT id FROM upgrade_checkpoints",[],|r|r.get::<_,String>(0))?,"native-other");
        assert_eq!(db.query_row("SELECT id FROM upgrade_recovered_failures",[],|r|r.get::<_,String>(0))?,"native-first");
        Ok(())
    }

    #[test]
    fn manual_recovery_keeps_other_projects_and_secretary_failures()->Result<()> {
        let mut db=Connection::open_in_memory()?;
        init(&db)?;
        let mut other=cp("native-other");
        other.info.cwd.push_str("/other");
        let mut sec=cp("native-sec");
        sec.info.secretary=!sec.info.secretary;
        stage(&db,OTHER,&[cp("native-a"),other,sec])?;
        for id in ["native-a","native-other","native-sec"] {fail(&db,id)?;}
        for _ in 0..2 {
            let tx=db.transaction()?;
            archive_resolved(&tx,"native-new",&cp("native-new"))?;
            tx.commit()?;
        }
        assert_eq!(db.query_row("SELECT count(*) FROM upgrade_recovered_failures",[],|r|r.get::<_,usize>(0))?,1);
        assert_eq!(db.query_row("SELECT count(*) FROM upgrade_checkpoints",[],|r|r.get::<_,usize>(0))?,2);
        Ok(())
    }

    #[test]
    fn previous_failure_is_auditable_but_does_not_flag_new_build() -> Result<()> {
        let db = Connection::open_in_memory()?;
        init(&db)?;
        stage(&db, OTHER, &[cp("native-old")])?;
        fail(&db, "native-old")?;
        stage(&db, CURRENT, &[cp("native-new")])?;
        assert!(needs_review(&db, CURRENT)?);
        begin(&db, "native-new")?;
        finish(&db, "native-new")?;
        assert!(!needs_review(&db, CURRENT)?);
        assert!(needs_review(&db, OTHER)?);
        let tx=db.unchecked_transaction()?;
        archive_resolved(&tx,"native-new",&cp("native-new"))?;
        tx.commit()?;
        assert!(!needs_review(&db, OTHER)?);
        assert_eq!(db.query_row("SELECT target FROM upgrade_recovered_failures WHERE id='native-old'",[],|r|r.get::<_,String>(0))?,OTHER);
        Ok(())
    }

    #[test]
    fn invalid_identity_rolls_back_entire_checkpoint_set() -> Result<()> {
        let db = Connection::open_in_memory()?;
        init(&db)?;
        assert!(stage(&db, CURRENT, &[cp("native-valid"), cp("external-invalid")]).is_err());
        assert!(pending(&db, CURRENT)?.is_empty());
        assert!(!needs_review(&db, CURRENT)?);
        Ok(())
    }
}
