//! Read-only adapters for the local histories of supported interactive clients.
use anyhow::{ensure, Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    cmp::Reverse,
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{BufRead, BufReader, Read},
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

const MAX_FILES: usize = 16_384;
const MAX_ROWS: usize = 100;
const LOG_PREFIX: u64 = 256 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Client { Codex, Claude, Agy }

impl Client {
    pub fn kind(self) -> &'static str {
        match self { Self::Codex => "codex", Self::Claude => "claude", Self::Agy => "agy" }
    }

    pub fn label(self) -> &'static str {
        match self { Self::Codex => "Codex", Self::Claude => "Claude", Self::Agy => "Antigravity" }
    }

    pub fn args(self, id: &str) -> Result<[&str; 2]> {
        ensure!(uuid(id), "Invalid saved conversation ID");
        Ok([match self { Self::Codex => "resume", Self::Claude => "--resume", Self::Agy => "--conversation" }, id])
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Key {
    pub client: Client,
    pub id: String,
    // Relative locator for log sources; never passed to the client as an argument.
    pub log: Option<PathBuf>,
}

#[derive(Debug)]
pub struct Row {
    pub key: Key,
    pub updated: u64,
    pub title: String,
    pub possibly_open: bool,
}

pub struct Catalog {
    pub rows: Vec<Row>,
    pub unavailable: Vec<&'static str>,
}

struct Roots { codex: PathBuf, claude: PathBuf, agy: PathBuf }

impl Roots {
    fn current() -> Result<Self> {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from).filter(|p| p.is_absolute()).context("Cannot locate local client history")?;
        let configured = |var, default: &str| std::env::var_os(var).map(PathBuf::from)
            .filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(default));
        Ok(Self { codex: configured("CODEX_HOME", ".codex"), claude: configured("CLAUDE_CONFIG_DIR", ".claude"),
            agy: home.join(".gemini/antigravity-cli") })
    }

    fn log_root(&self, client: Client) -> Option<PathBuf> {
        match client {
            Client::Codex => Some(self.codex.join("sessions")),
            Client::Claude => Some(self.claude.join("projects")),
            Client::Agy => None,
        }
    }
}

fn uuid(s: &str) -> bool {
    s.len() == 36 && s.bytes().enumerate().all(|(i, b)| {
        if [8, 13, 18, 23].contains(&i) { b == b'-' } else { b.is_ascii_hexdigit() }
    })
}

fn same_project(cwd: &Path, canonical_project: &Path) -> bool {
    cwd.is_absolute() && fs::canonicalize(cwd).ok().as_deref() == Some(canonical_project)
}

fn timestamp(t: SystemTime) -> u64 { t.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() }

pub fn recency(updated: u64) -> String {
    if updated == 0 { return "time unknown".into(); }
    match timestamp(SystemTime::now()).saturating_sub(updated) {
        0..=59 => "just now".into(),
        seconds @ 60..=3599 => format!("{}m ago", seconds / 60),
        seconds @ 3600..=86399 => format!("{}h ago", seconds / 3600),
        seconds => format!("{}d ago", seconds / 86400),
    }
}

fn label(s: &str) -> String {
    s.chars().take(1024).filter_map(|c| {
        if c.is_whitespace() { Some(' ') }
        else if c.is_control() || matches!(c, '\u{061c}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}') { None }
        else { Some(c) }
    }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ").chars().take(100).collect()
}

fn title(s: &str, client: Client) -> String {
    let text = label(s);
    if text.is_empty() { format!("Untitled {} conversation", client.label()) } else { text }
}

fn records(path: &Path, budget: u64, mut visit: impl FnMut(Value) -> bool) -> Result<()> {
    let mut reader = BufReader::new(File::open(path)?.take(budget));
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line)? != 0 {
        if let Ok(value) = serde_json::from_slice::<Value>(&line) {
            if !visit(value) { break; }
        }
        line.clear();
    }
    Ok(())
}

fn safe_log(root: &Path, relative: &Path) -> Option<PathBuf> {
    if !relative.components().all(|part| matches!(part, Component::Normal(_))) { return None; }
    let root = fs::canonicalize(root).ok()?;
    let path = fs::canonicalize(root.join(relative)).ok()?;
    (path.starts_with(root) && path.is_file()).then_some(path)
}

fn files_at(root: &Path, levels: usize) -> Result<Vec<(PathBuf, u64)>> {
    if !root.try_exists()? { return Ok(Vec::new()); }
    let mut dirs = vec![(PathBuf::new(), levels)];
    let mut found = Vec::new();
    let mut visited = 0;
    while let Some((dir, levels)) = dirs.pop() {
        for entry in fs::read_dir(root.join(&dir))?.flatten() {
            visited += 1;
            ensure!(visited <= MAX_FILES, "Client history directory exceeds scan limit");
            let name = entry.file_name();
            let relative = dir.join(name);
            let Ok(kind) = entry.file_type() else { continue; };
            if kind.is_dir() && levels > 1 {
                if entry.path().canonicalize().ok().zip(root.canonicalize().ok()).is_some_and(|(p, r)| p.starts_with(r)) {
                    dirs.push((relative, levels - 1));
                }
            } else if kind.is_file() && levels == 1 && relative.extension().is_some_and(|s| s == "jsonl") {
                let updated = entry.metadata().and_then(|m| m.modified()).map(timestamp).unwrap_or(0);
                found.push((relative, updated));
            }
        }
    }
    found.sort_unstable_by_key(|(path, updated)| (Reverse(*updated), path.clone()));
    Ok(found)
}

fn log_key(client: Client, log: &Path) -> Option<Key> {
    let stem = log.file_stem()?.to_str()?;
    let id = match client {
        Client::Codex => stem.strip_prefix("rollout-").and_then(|s| s.get(s.len().checked_sub(36)?..))?,
        Client::Claude => stem,
        Client::Agy => return None,
    };
    uuid(id).then(|| Key { client, id: id.to_ascii_lowercase(), log: Some(log.to_owned()) })
}

fn claude_prompt(value: &Value) -> Option<&str> {
    let content = value.pointer("/message/content")?;
    if let Some(text) = content.as_str() { return Some(text); }
    content.as_array()?.iter().find(|item| item["type"] == "text").and_then(|item| item["text"].as_str())
}

fn read_log(roots: &Roots, key: &Key, project: &Path) -> Option<String> {
    let relative = key.log.as_deref()?;
    if log_key(key.client, relative)?.id != key.id { return None; }
    let path = safe_log(&roots.log_root(key.client)?, relative)?;
    let mut matched = false;
    let mut summary = String::new();
    records(&path, LOG_PREFIX, |v| {
        match key.client {
            Client::Codex => {
                if v["type"] == "session_meta" {
                    let meta = &v["payload"];
                    matched = meta["id"].as_str().is_some_and(|id| id.eq_ignore_ascii_case(&key.id))
                        && meta["cwd"].as_str().is_some_and(|cwd| same_project(Path::new(cwd), project))
                        && meta["parent_thread_id"].as_str().is_none()
                        && meta["source"].get("subagent").is_none();
                    return matched;
                }
                if matched && v["type"] == "event_msg" && v["payload"]["type"] == "user_message" {
                    summary = label(v["payload"]["message"].as_str().unwrap_or(""));
                    return summary.is_empty();
                }
            }
            Client::Claude => {
                if v["type"] == "user" && v["isSidechain"] != true && v["isMeta"] != true
                    && v["sessionId"].as_str().is_some_and(|id| id.eq_ignore_ascii_case(&key.id)) {
                    if let Some(cwd) = v["cwd"].as_str() {
                        matched = same_project(Path::new(cwd), project);
                        if matched { summary = label(claude_prompt(&v).unwrap_or("")); }
                        return false;
                    }
                }
            }
            Client::Agy => unreachable!(),
        }
        true
    }).ok()?;
    matched.then_some(summary)
}

fn scan_logs(roots: &Roots, client: Client, project: &Path) -> Result<Vec<Row>> {
    let root = roots.log_root(client).context("Client history unavailable")?;
    let levels = if client == Client::Codex { 4 } else { 2 };
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    for (log, updated) in files_at(&root, levels)? {
        let Some(key) = log_key(client, &log) else { continue; };
        let Some(text) = read_log(roots, &key, project) else { continue; };
        if seen.insert(key.id.clone()) {
            rows.push(Row { key, updated, title: title(&text, client), possibly_open: false });
        }
        if rows.len() >= MAX_ROWS { break; }
    }
    if client == Client::Codex {
        let lookup = rows.iter().enumerate().map(|(i, r)| (r.key.id.clone(), i)).collect::<HashMap<_, _>>();
        let _ = records(&roots.codex.join("session_index.jsonl"), 8 * 1024 * 1024, |v| {
            if let Some(i) = v["id"].as_str().and_then(|id| lookup.get(id)) {
                let named = label(v["thread_name"].as_str().unwrap_or(""));
                if !named.is_empty() { rows[*i].title = named; }
            }
            true
        });
    }
    Ok(rows)
}

fn agy_workspace(uri: &str) -> Option<PathBuf> {
    let raw = uri.strip_prefix("file://")?;
    if !raw.starts_with('/') || raw.starts_with("//") || raw.contains(['?', '#', '\\']) { return None; }
    let mut path = Vec::new();
    let mut bytes = raw.bytes();
    while let Some(b) = bytes.next() {
        path.push(if b == b'%' {
            let hi = (bytes.next()? as char).to_digit(16)?;
            let lo = (bytes.next()? as char).to_digit(16)?;
            (16 * hi + lo) as u8
        } else { b });
    }
    let decoded = String::from_utf8(path).ok()?;
    if decoded.contains(['\0', '\\']) { return None; }
    let local = if cfg!(windows) { decoded.strip_prefix('/')? } else { &decoded };
    let path = PathBuf::from(local);
    path.is_absolute().then_some(path)
}

fn file_uri(path: &Path) -> String {
    let path = crate::projects::friendly_path(path).to_string_lossy().replace('\\', "/");
    let encoded = path.bytes().map(|b| {
        if b.is_ascii_alphanumeric() || b"/:-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }
    }).collect::<String>();
    format!("file://{}{encoded}", if cfg!(windows) { "/" } else { "" })
}

fn scan_agy(roots: &Roots, project: &Path, id: Option<&str>) -> Result<Vec<Row>> {
    use rusqlite::{Connection, OpenFlags};
    let index = roots.agy.join("conversation_summaries.db");
    if !index.try_exists()? { return Ok(Vec::new()); }
    // Use SQLite's read-only reader so scope changes committed to the WAL are visible too.
    let uri = format!("{}?mode=ro", file_uri(&index.canonicalize()?));
    let db = Connection::open_with_flags(uri, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI)?;
    db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")?;
    let mut stmt = db.prepare("SELECT conversation_id, substr(workspace_uris,1,8192), CAST(strftime('%s',last_modified_time) AS INTEGER),
        substr(coalesce(nullif(title,''),preview,''),1,1024) FROM conversation_summaries
        WHERE (?1 IS NULL OR conversation_id=?1) AND coalesce(parent_conversation_id,'')='' ORDER BY last_modified_time DESC LIMIT 16384")?;
    let mut iter = stmt.query([id])?;
    let mut rows = Vec::new();
    while let Some(row) = iter.next()? {
        let Ok(id) = row.get::<_, String>(0) else { continue; };
        if !uuid(&id) { continue; }
        let uris: Vec<String> = serde_json::from_str(&row.get::<_, String>(1).unwrap_or_default()).unwrap_or_default();
        let [uri] = &uris[..] else { continue; };
        if !agy_workspace(uri).is_some_and(|p| same_project(&p, project)) { continue; }
        if safe_log(&roots.agy.join("conversations"), Path::new(&format!("{id}.db"))).is_none() { continue; }
        let key = Key { client: Client::Agy, id: id.to_ascii_lowercase(), log: None };
        rows.push(Row { key, updated: row.get::<_, u64>(2).unwrap_or(0), title: title(&row.get::<_, String>(3).unwrap_or_default(), Client::Agy), possibly_open: false });
        if rows.len() >= MAX_ROWS { break; }
    }
    Ok(rows)
}

fn lock_held(path: &Path) -> std::io::Result<bool> {
    // Existing lockfiles can outlive the process. Check the OS lock and never create a file.
    match File::open(path) {
        Ok(f) => match f.try_lock_shared() {
            Ok(()) => Ok(false),
            Err(std::fs::TryLockError::WouldBlock) => Ok(true),
            Err(std::fs::TryLockError::Error(e)) => Err(e),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

#[cfg(windows)]
fn claude_process_alive(value: &Value) -> bool {
    use winapi::{shared::minwindef::FILETIME, um::{handleapi::CloseHandle, processthreadsapi::{GetExitCodeProcess, GetProcessTimes, OpenProcess}, winnt::PROCESS_QUERY_LIMITED_INFORMATION}};
    let Some(pid) = value["pid"].as_u64().and_then(|p| u32::try_from(p).ok()) else { return false; };
    let started = value["procStart"].as_str().and_then(|s| s.parse::<u64>().ok());
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() { return std::io::Error::last_os_error().raw_os_error() != Some(87); }
        let mut status = 0;
        let mut times: [FILETIME; 4] = std::mem::zeroed();
        let p = times.as_mut_ptr();
        let opened = GetExitCodeProcess(handle, &mut status) != 0;
        let timed = GetProcessTimes(handle, p, p.add(1), p.add(2), p.add(3)) != 0;
        CloseHandle(handle);
        let born = (u64::from(times[0].dwHighDateTime) << 32) | u64::from(times[0].dwLowDateTime);
        (!opened || status == 259) && (!timed || started.is_none_or(|time| time == born))
    }
}

#[cfg(not(windows))]
fn claude_process_alive(value: &Value) -> bool {
    value["pid"].as_u64().is_some_and(|id| Path::new("/proc").join(id.to_string()).exists())
}

fn active_claude(roots: &Roots) -> HashSet<String> {
    let Ok(files) = fs::read_dir(roots.claude.join("sessions")) else { return HashSet::new(); };
    files.flatten().take(4096).filter_map(|item| {
        if item.path().extension()? != "json" || !item.file_type().ok()?.is_file() { return None; }
        let value: Value = serde_json::from_reader(File::open(item.path()).ok()?.take(64 * 1024)).ok()?;
        let id = value["sessionId"].as_str().filter(|id| uuid(id))?;
        claude_process_alive(&value).then(|| id.to_ascii_lowercase())
    }).collect()
}

fn active(roots: &Roots, key: &Key, claude: &HashSet<String>) -> std::io::Result<bool> {
    let file = format!("{}.lock", key.id);
    match key.client {
        Client::Codex => lock_held(&roots.codex.join("thread-writer-locks").join(file)),
        Client::Claude => Ok(claude.contains(&key.id)),
        Client::Agy => {
            if lock_held(&roots.agy.join("presence").join(&file))? { return Ok(true); }
            roots.agy.parent().map_or(Ok(false), |parent| lock_held(&parent.join("antigravity/presence").join(file)))
        }
    }
}

pub fn catalog(project: &Path, clients: &[String]) -> Result<Catalog> {
    scan(&Roots::current()?, &project.canonicalize()?, clients)
}

fn scan(roots: &Roots, project: &Path, clients: &[String]) -> Result<Catalog> {
    let mut catalog = Catalog { rows: Vec::new(), unavailable: Vec::new() };
    let open_claude = active_claude(roots);
    for client in [Client::Codex, Client::Claude, Client::Agy] {
        if !clients.iter().any(|kind| kind == client.kind()) { continue; }
        let result = if client == Client::Agy { scan_agy(roots, project, None) } else { scan_logs(roots, client, project) };
        match result {
            Ok(mut rows) => {
                for row in &mut rows { row.possibly_open = active(roots, &row.key, &open_claude).unwrap_or(true); }
                catalog.rows.append(&mut rows);
            }
            Err(_) => catalog.unavailable.push(client.label()),
        }
    }
    catalog.rows.sort_unstable_by(|a, b| (Reverse(a.updated), a.key.client.kind(), &a.key.id)
        .cmp(&(Reverse(b.updated), b.key.client.kind(), &b.key.id)));
    catalog.rows.truncate(MAX_ROWS);
    Ok(catalog)
}

pub fn validate(key: &Key, project: &Path) -> Result<()> {
    validate_in(&Roots::current()?, key, &project.canonicalize()?)
}

pub fn verify_saved_identity(key: &Key, project: &Path) -> Result<()> {
    verify_identity_in(&Roots::current()?, key, &project.canonicalize()?)
}

fn verify_identity_in(roots: &Roots, key: &Key, project: &Path) -> Result<()> {
    key.client.args(&key.id)?;
    let matches = match key.client {
        Client::Agy => key.log.is_none() && !scan_agy(roots, project, Some(&key.id))?.is_empty(),
        _ => read_log(roots, key, project).is_some(),
    };
    ensure!(matches, "Saved conversation changed or does not belong to this project. Reopen Resume.");
    Ok(())
}

fn validate_in(roots: &Roots, key: &Key, project: &Path) -> Result<()> {
    verify_identity_in(roots, key, project)?;
    let claude = if key.client == Client::Claude { active_claude(roots) } else { HashSet::new() };
    ensure!(!active(roots, key, &claude).context("Cannot check the client session lock. Refresh and try again.")?, "Conversation is open elsewhere. Close it there before resuming, or select External read-only.");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

    const OLD: &str = "10000000-0000-0000-0000-000000000001";
    const NEW: &str = "10000000-0000-0000-0000-000000000002";
    const OTHER: &str = "10000000-0000-0000-0000-000000000003";
    const AGY: &str = "10000000-0000-0000-0000-000000000004";

    struct Fixture { base: PathBuf, roots: Roots, project: PathBuf, other: PathBuf }

    impl Fixture {
        fn new() -> Result<Self> {
            static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let base = std::env::temp_dir().join(format!("maid history {} {n}", std::process::id()));
            fs::create_dir(&base)?;
            let roots = Roots { codex: base.join("codex"), claude: base.join("claude"), agy: base.join("antigravity-cli") };
            let project = base.join("app one");
            let other = base.join("app one copy");
            fs::create_dir(&project)?;
            fs::create_dir(&other)?;
            Ok(Self { base, roots, project: project.canonicalize()?, other: other.canonicalize()? })
        }

        fn log(&self, client: Client, id: &str, cwd: &Path, when: u64, text: &str) -> Result<Key> {
            let (relative, content) = match client {
                Client::Codex => (PathBuf::from(format!("2026/01/01/rollout-2026-01-01T00-00-00-{id}.jsonl")),
                    vec![json!({"type":"session_meta","payload":{"id":id,"cwd":cwd}}),
                         json!({"type":"event_msg","payload":{"type":"user_message","message":text}})]),
                Client::Claude => (PathBuf::from(format!("workspace/{id}.jsonl")),
                    vec![json!({"type":"mode","sessionId":id}),
                         json!({"type":"user","sessionId":id,"cwd":cwd,"message":{"content":[{"type":"text","text":text}]}})]),
                Client::Agy => unreachable!(),
            };
            let path = self.roots.log_root(client).unwrap().join(&relative);
            fs::create_dir_all(path.parent().unwrap())?;
            fs::write(&path, content.iter().map(Value::to_string).collect::<Vec<_>>().join("\n"))?;
            File::options().write(true).open(path)?.set_modified(UNIX_EPOCH + Duration::from_secs(when))?;
            Ok(Key { client, id: id.into(), log: Some(relative) })
        }

        fn agy_index(&self) -> Result<PathBuf> {
            fs::create_dir_all(self.roots.agy.join("conversations"))?;
            let index = self.roots.agy.join("conversation_summaries.db");
            let db = rusqlite::Connection::open(&index)?;
            db.execute_batch("CREATE TABLE conversation_summaries(conversation_id TEXT, workspace_uris TEXT, last_modified_time TEXT, title TEXT, preview TEXT, parent_conversation_id TEXT);")?;
            let exact = file_uri(&self.project);
            let other = file_uri(&self.other);
            for (id, roots, text, parent) in [
                (AGY, json!([exact]), "local note", ""),
                (NEW, json!([other]), "secret other project", ""),
                (OLD, json!([exact, other]), "cross-project chat", ""),
                (OTHER, json!([exact]), "subagent chat", AGY),
            ] {
                fs::write(self.roots.agy.join("conversations").join(format!("{id}.db")), [])?;
                db.execute("INSERT INTO conversation_summaries VALUES(?1, ?2, '2026-01-01 00:00:00', '', ?3, ?4)", [id, &roots.to_string(), text, parent])?;
            }
            Ok(index)
        }
    }

    impl Drop for Fixture { fn drop(&mut self) { let _ = fs::remove_dir_all(&self.base); } }

    #[test]
    fn history_filters_exact_directories_before_display_and_sorts_across_clients() -> Result<()> {
        let f = Fixture::new()?;
        let old = f.log(Client::Codex, OLD, &f.project, 10, "old cache note")?;
        let new = f.log(Client::Claude, NEW, &f.project, 20, "new test note")?;
        let foreign = f.log(Client::Codex, OTHER, &f.other, 100, "secret other project")?;
        fs::write(f.roots.codex.join("session_index.jsonl"), json!({"id":OLD,"thread_name":"named cache chat"}).to_string())?;
        let rows = scan(&f.roots, &f.project, &["codex".into(), "claude".into()])?.rows;
        assert_eq!(rows.iter().map(|r| (r.key.id.as_str(), r.title.as_str())).collect::<Vec<_>>(), [(NEW,"new test note"),(OLD,"named cache chat")]);
        validate_in(&f.roots, &old, &f.project)?;
        validate_in(&f.roots, &new, &f.project)?;
        assert!(validate_in(&f.roots, &foreign, &f.project).is_err());
        assert!(validate_in(&f.roots, &Key { log: Some("../outside.jsonl".into()), ..old }, &f.project).is_err());
        Ok(())
    }

    #[test]
    fn antigravity_index_is_read_only_and_filters_other_or_multi_root_chats() -> Result<()> {
        let f = Fixture::new()?;
        let index = f.agy_index()?;
        let before = fs::read(&index)?;
        let rows = scan(&f.roots, &f.project, &["agy".into()])?.rows;
        assert_eq!(rows.len(), 1);
        assert_eq!((&*rows[0].key.id, &*rows[0].title), (AGY, "local note"));
        validate_in(&f.roots, &rows[0].key, &f.project)?;
        assert!(validate_in(&f.roots, &rows[0].key, &f.other).is_err());
        assert_eq!(fs::read(&index)?, before);
        assert!(!f.roots.agy.join("conversation_summaries.db-shm").exists());
        Ok(())
    }

    #[test]
    fn antigravity_resume_rechecks_directory_changes_in_the_wal() -> Result<()> {
        let f = Fixture::new()?;
        let index = f.agy_index()?;
        let db = rusqlite::Connection::open(&index)?;
        db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA wal_autocheckpoint=0;")?;
        let row = scan_agy(&f.roots, &f.project, None)?.remove(0);
        db.execute("UPDATE conversation_summaries SET workspace_uris=?1 WHERE conversation_id=?2", [json!([file_uri(&f.other)]).to_string(), AGY.into()])?;
        assert!(validate_in(&f.roots, &row.key, &f.project).is_err());
        assert!(scan_agy(&f.roots, &f.project, None)?.is_empty());
        assert!(validate_in(&f.roots, &row.key, &f.other).is_ok());
        Ok(())
    }

    #[test]
    fn occupied_history_is_blocked_and_stale_lock_files_do_not_block() -> Result<()> {
        let f = Fixture::new()?;
        let key = f.log(Client::Codex, OLD, &f.project, 10, "a draft")?;
        let dir = f.roots.codex.join("thread-writer-locks");
        fs::create_dir(&dir)?;
        let lock = File::create(dir.join(format!("{OLD}.lock")))?;
        lock.try_lock()?;
        assert!(validate_in(&f.roots, &key, &f.project).unwrap_err().to_string().contains("open elsewhere"));
        assert!(scan(&f.roots, &f.project, &["codex".into()])?.rows[0].possibly_open);
        drop(lock);
        assert!(!scan(&f.roots, &f.project, &["codex".into()])?.rows[0].possibly_open);
        validate_in(&f.roots, &key, &f.project)?;
        Ok(())
    }

    #[test]
    fn native_resume_args_contain_only_the_verified_id() -> Result<()> {
        for (client, command) in [(Client::Codex,"resume"),(Client::Claude,"--resume"),(Client::Agy,"--conversation")] {
            assert_eq!(client.args(OLD)?, [command,OLD]);
            assert!(client.args("--last").is_err());
            assert!(client.args(&format!("{OLD} --print")).is_err());
        }
        assert!(agy_workspace("file://remote.example/project").is_none());
        Ok(())
    }
}
