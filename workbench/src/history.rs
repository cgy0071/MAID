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
pub enum Client { Codex, Claude, Agy, Grok, Dsh, Pi }

impl Client {
    pub fn kind(self) -> &'static str {
        match self { Self::Codex => "codex", Self::Claude => "claude", Self::Pi => "pi", Self::Dsh => "dsh", Self::Grok => "grok", Self::Agy => "agy" }
    }

    pub fn label(self) -> &'static str {
        match self { Self::Codex => "Codex", Self::Claude => "Claude", Self::Pi => "Pi", Self::Dsh => "DSH", Self::Grok => "Grok", Self::Agy => "Antigravity" }
    }

    pub fn resume_spec(self, id: &str) -> Result<crate::adapters::Resume> {
        ensure!(uuid(id), "Invalid saved conversation ID");
        crate::adapters::find(self.kind()).and_then(|a|a.resume).context("Resume unavailable")
    }

    // Only match literal ID commands in a recovery shell. A session path
    // cannot safely be inferred from a UUID or parsed as shell words.
    pub fn id_args(self, id: &str) -> Result<[&str; 2]> {
        match self.resume_spec(id)? {
            crate::adapters::Resume::Id(flag) => Ok([flag, id]),
            crate::adapters::Resume::PiLog(_) => anyhow::bail!("Use Restart with a verified Pi history file"),
        }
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
    pub role_hint: Option<String>,
    pub availability: Availability,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Availability { Ready, InMaid, ClientLock, Unverified }

pub struct Catalog {
    pub rows: Vec<Row>,
    pub unavailable: Vec<&'static str>,
}

struct Roots { pi:PathBuf, dsh:PathBuf, home:PathBuf, grok: PathBuf, codex: PathBuf, claude: PathBuf, agy: PathBuf }

impl Roots {
    fn current() -> Result<Self> {
        let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from).filter(|p| p.is_absolute()).context("Cannot locate local client history")?;
        let configured = |var, default: &str| std::env::var_os(var).map(PathBuf::from)
            .filter(|p| p.is_absolute()).unwrap_or_else(|| home.join(default));
        let pi=std::env::var_os("PI_CODING_AGENT_SESSION_DIR").map(PathBuf::from)
            .unwrap_or_else(||configured("PI_CODING_AGENT_DIR",".pi/agent").join("sessions"));
        Ok(Self { pi, dsh:configured("DSH_HOME",".dsh"), home:home.clone(), grok: configured("GROK_HOME",".grok"), codex: configured("CODEX_HOME", ".codex"), claude: configured("CLAUDE_CONFIG_DIR", ".claude"),
            agy: home.join(".gemini/antigravity-cli") })
    }

    fn log_root(&self, client: Client) -> Option<PathBuf> {
        match client {
            Client::Codex => Some(self.codex.join("sessions")),
            Client::Claude => Some(self.claude.join("projects")),
            Client::Pi => Some(self.pi.clone()),
            Client::Dsh => Some(self.dsh.join("sessions")),
            Client::Grok => Some(self.grok.join("sessions")),
            Client::Agy => None,
        }
    }
    fn resume_root(&self,client:Client)->Result<PathBuf>{
        self.log_root(client).unwrap_or_else(||self.agy.join("conversations")).canonicalize()
            .context("Cannot verify local conversation storage")
    }
}

pub(crate) fn resume_root(key:&Key)->Result<PathBuf>{Roots::current()?.resume_root(key.client)}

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

#[cfg(all(test, windows))]
pub(crate) fn test_codex_key(home:&Path,project:&Path,excluded:&str)->Result<Key>{
    let roots=Roots{pi:home.join(".pi/agent/sessions"),dsh:home.join(".dsh"),home:home.into(),grok:home.into(),codex:home.into(),claude:home.into(),agy:home.into()};
    let keys=files_at(&home.join("sessions"),4)?.into_iter()
        .filter_map(|(path,_)|log_key(Client::Codex,&path))
        .filter(|k|k.id!=excluded && verify_identity_in(&roots,k,project).is_ok()).collect::<Vec<_>>();
    ensure!(keys.len()==1,"Expected one new Codex log");
    Ok(keys[0].clone())
}

fn log_key(client: Client, log: &Path) -> Option<Key> {
    let stem = log.file_stem()?.to_str()?;
    let id = match client {
        Client::Codex => {
            // Rotated Codex logs end in <thread UUID>_<segment UUID>.
            // read_log still checks session_meta.id and the canonical project.
            let suffix = stem.strip_prefix("rollout-")?;
            let thread = match suffix.rsplit_once('_') {
                Some((head, segment)) if uuid(segment) => head,
                _ => suffix,
            };
            thread.get(thread.len().checked_sub(36)?..)?
        },
        Client::Claude => stem,
        Client::Pi | Client::Dsh | Client::Grok | Client::Agy => return None,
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
                        if matched {
                            let text=claude_prompt(&v).unwrap_or("").trim_start();
                            if text.is_empty() || ["<command-","<local-command-","<system-reminder>","<task-notification>"].iter().any(|tag|text.starts_with(tag)) {
                                return true;
                            }
                            summary=label(text);
                        }
                        return false;
                    }
                }
            }
            Client::Pi | Client::Dsh | Client::Grok | Client::Agy => unreachable!(),
        }
        true
    }).ok()?;
    matched.then_some(summary)
}

// A preview or first user message is never a role.
fn named_role(text: &str) -> Option<String> {
    let name = label(text);
    if name.is_empty() || name.starts_with('<') || name.starts_with('/') ||
        name.to_ascii_lowercase().starts_with("untitled") || uuid(&name) { return None; }
    Some(name)
}

fn claude_name(root: &Path, key: &Key) -> Option<String> {
    use std::io::{Seek, SeekFrom};
    let mut file = File::open(safe_log(root, key.log.as_deref()?)?).ok()?;
    let start = file.metadata().ok()?.len().saturating_sub(LOG_PREFIX);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut tail = Vec::new();
    file.take(LOG_PREFIX).read_to_end(&mut tail).ok()?;
    for line in tail.split(|b| *b == b'\n').rev() {
        if !line.windows(12).any(|s|s==b"custom-title") {continue}
        let Ok(v) = serde_json::from_slice::<Value>(line) else {continue};
        if v["type"]=="custom-title" && v["sessionId"].as_str().is_some_and(|id|id.eq_ignore_ascii_case(&key.id)) {
            return named_role(v["customTitle"].as_str()?);
        }
    }
    None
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
            let role_hint = if client==Client::Claude {claude_name(&root,&key)} else {None};
            let title = role_hint.clone().unwrap_or_else(||title(&text,client));
            rows.push(Row { key, updated, title, role_hint, availability: Availability::Ready });
        }
        if rows.len() >= MAX_ROWS { break; }
    }
    if client == Client::Codex {
        let lookup = rows.iter().enumerate().map(|(i, r)| (r.key.id.clone(), i)).collect::<HashMap<_, _>>();
        let _ = records(&roots.codex.join("session_index.jsonl"), 8 * 1024 * 1024, |v| {
            if let Some(i) = v["id"].as_str().and_then(|id| lookup.get(id)) {
                let named = label(v["thread_name"].as_str().unwrap_or(""));
                rows[*i].role_hint = named_role(&named);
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

// AGY persists --add-dir in its workspace list even after the MCP overlay
// is removed. Keep the association outside the client and project directories.
fn overlay_record(path: &Path) -> Option<PathBuf> {
    let temp = path.parent()?;
    // A launcher may override TEMP. Accept only our own temp or the user's
    // conventional Windows temp, and still require an exact recorded project.
    let local=std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
        .filter(|p|p.is_absolute()).map(|p|p.join("Temp"));
    if temp!=std::env::temp_dir() && local.as_deref()!=Some(temp){return None}
    let leaf = path.file_name()?.to_str()?;
    let suffix = leaf.strip_prefix("maid-mcp-")?;
    if suffix.len() > 72 ||
        suffix.split('-').count() != 3 ||
        !suffix.split('-').all(|v| !v.is_empty() && v.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    Some(temp.join("maid-overlay-index").join(leaf))
}

pub(crate) fn record_agy_overlay(project: &Path, overlay: &Path) -> Result<()> {
    use std::io::Write;
    let record = overlay_record(overlay).context("Invalid MAID overlay path")?;
    fs::create_dir_all(record.parent().unwrap())?;
    let project = project.canonicalize()?;
    File::create_new(record)?.write_all(file_uri(&project).as_bytes())?;
    Ok(())
}

fn agy_scope(uris: &[String], project: &Path) -> bool {
    let Some((first, extras)) = uris.split_first() else { return false };
    if !agy_workspace(first).is_some_and(|p| same_project(&p,project)) { return false }
    extras.iter().all(|uri| {
        let Some(path) = agy_workspace(uri) else { return false };
        let Some(record) = overlay_record(&path) else { return false };
        let Ok(meta) = fs::symlink_metadata(&record) else { return false };
        meta.is_file() && meta.len() <= 8192 &&
            fs::read_to_string(record).is_ok_and(|s| s == file_uri(project))
    })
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
        substr(coalesce(nullif(title,''),preview,''),1,1024), substr(title,1,1024) FROM conversation_summaries
        WHERE (?1 IS NULL OR conversation_id=?1) AND coalesce(parent_conversation_id,'')='' ORDER BY last_modified_time DESC LIMIT 16384")?;
    let mut iter = stmt.query([id])?;
    let mut rows = Vec::new();
    while let Some(row) = iter.next()? {
        let Ok(id) = row.get::<_, String>(0) else { continue; };
        if !uuid(&id) { continue; }
        let uris: Vec<String> = serde_json::from_str(&row.get::<_, String>(1).unwrap_or_default()).unwrap_or_default();
        if !agy_scope(&uris, project) { continue; }
        if safe_log(&roots.agy.join("conversations"), Path::new(&format!("{id}.db"))).is_none() { continue; }
        let key = Key { client: Client::Agy, id: id.to_ascii_lowercase(), log: None };
        let role_hint = named_role(&row.get::<_,String>(4).unwrap_or_default());
        rows.push(Row { key, role_hint, updated: row.get::<_, u64>(2).unwrap_or(0), title: title(&row.get::<_, String>(3).unwrap_or_default(), Client::Agy), availability: Availability::Ready });
        if rows.len() >= MAX_ROWS { break; }
    }
    Ok(rows)
}

#[derive(Deserialize)]
struct DshOwner {
    pid: u32,
    #[serde(rename="startedAt")] started: u64,
    #[serde(rename="sessionIds")] ids: Vec<String>,
}

fn dsh_owners(roots: &Roots) -> std::io::Result<Vec<DshOwner>> {
    #[derive(Deserialize)]
    struct Mounts { version: u32, owners: Vec<DshOwner> }
    let file = File::open(roots.home.join(".dsh-tui/session-mounts.json"))?;
    if file.metadata()?.len()>1024*1024 {return Err(std::io::Error::other("DSH mounts too large"));}
    let mounts: Mounts = serde_json::from_reader(file.take(1024 * 1024))?;
    if mounts.version != 1 || mounts.owners.iter().flat_map(|o| &o.ids).any(|id| !uuid(id)) {
        return Err(std::io::Error::other("Unverified DSH mounts"));
    }
    if mounts.owners.iter().any(|o|o.pid==0 || o.started==0) {
        return Err(std::io::Error::other("Invalid DSH owner"));
    }
    // DSH leaves mounts after an abrupt exit. Match its PID witness without
    // deleting client data. An inaccessible process still counts as occupied.
    #[cfg(windows)]
    return Ok(mounts.owners.into_iter().filter(|o|windows_process_alive(o.pid,None,false).unwrap_or(true)).collect());
    #[cfg(not(windows))]
    Ok(mounts.owners)
}

fn dsh_mounts(roots: &Roots) -> std::io::Result<HashSet<String>> {
    Ok(dsh_owners(roots)?.into_iter().flat_map(|o| o.ids).map(|id| id.to_ascii_lowercase()).collect())
}

#[cfg(any(test,windows))]
fn discover_dsh_in(roots:&Roots, project:&Path, owns:impl Fn(u32)->bool)->Result<Key>{
    let mounted = || -> Result<(u32,u64,String)> {
        let owners=dsh_owners(roots)?;
        let mut local=owners.iter().filter(|o|owns(o.pid));
        let owner=local.next().context("No mounted DSH session in this window")?;
        ensure!(local.next().is_none() && owner.ids.len()==1, "Ambiguous DSH session");
        let id=owner.ids[0].to_ascii_lowercase();
        ensure!(owners.iter().flat_map(|o| &o.ids).filter(|s|s.eq_ignore_ascii_case(&id)).count()==1,
                "DSH session mounted elsewhere");
        Ok((owner.pid,owner.started,id))
    };
    let first=mounted()?;
    let row=scan_dsh(roots,&project.canonicalize()?,Some(&first.2))?.pop()
        .context("No verified DSH history in this project")?;
    ensure!(first==mounted()?,"DSH session changed while checking history");
    Ok(row.key)
}

#[cfg(windows)]
pub(crate) fn discover_dsh(project:&Path,session:&crate::session::Session)->Result<Key>{
    discover_dsh_in(&Roots::current()?,project,|pid|session.owns_pid(pid))
}

fn dsh_header(path: &Path) -> Result<Value> {
    let mut decoder = zstd::Decoder::new(File::open(path)?.take(LOG_PREFIX))?;
    decoder.window_log_max(23)?;
    let mut line = Vec::new();
    BufReader::new(decoder.take(LOG_PREFIX)).read_until(b'\n', &mut line)?;
    ensure!(line.last()==Some(&b'\n'), "Incomplete DSH metadata");
    Ok(serde_json::from_slice(&line)?)
}

fn scan_dsh(roots: &Roots, project: &Path, wanted: Option<&str>) -> Result<Vec<Row>> {
    let root = roots.dsh.join("sessions");
    if !root.try_exists()? { return Ok(vec![]); }
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    let mut ambiguous = HashSet::new();
    let mut visited = 0;
    for folder in fs::read_dir(&root)? {
        let folder = folder?;
        visited += 1;
        ensure!(visited <= MAX_FILES, "DSH scan limit");
        if !folder.file_type()?.is_dir() || !folder.path().canonicalize()?.starts_with(root.canonicalize()?) { continue; }
        for item in fs::read_dir(folder.path())? {
            let item = item?;
            visited += 1;
            ensure!(visited <= MAX_FILES, "DSH scan limit");
            let id = item.file_name().to_string_lossy().to_ascii_lowercase();
            if !uuid(&id) || wanted.is_some_and(|v|v!=id) || !item.file_type()?.is_dir() { continue; }
            if !seen.insert(id.clone()) { ambiguous.insert(id); continue; }
            let rel = PathBuf::from(folder.file_name()).join(item.file_name()).join("session.v4.jsonl.zstd");
            let Some(path) = safe_log(&root, &rel) else {continue};
            let Ok(meta) = dsh_header(&path) else {continue};
            if meta["type"]!="session" || meta["version"]!=4 || meta["id"]!=id
                || meta["delegationDepth"]!=0
                || !meta["cwd"].as_str().is_some_and(|v|same_project(Path::new(v), project)) { continue; }
            rows.push(Row {
                title: format!("DSH conversation {}", &id[..8]), role_hint:None,
                key:Key { client:Client::Dsh, id, log:Some(rel) },
                updated:timestamp(path.metadata()?.modified()?), availability:Availability::Ready,
            });
        }
    }
    rows.retain(|r| !ambiguous.contains(&r.key.id));
    Ok(rows)
}

fn scan_pi(roots:&Roots,project:&Path,wanted:Option<&str>)->Result<Vec<Row>> {
    ensure!(roots.pi.is_absolute(),"Pi session directory must be absolute");
    let mut rows=Vec::new();
    let mut counts=std::collections::HashMap::new();
    for depth in [1,2] {
        for (rel,updated) in files_at(&roots.pi,depth)? {
            let Some(path)=safe_log(&roots.pi,&rel) else {continue};
            let Ok(file)=File::open(&path) else {continue};
            let Some(Ok(first))=BufReader::new(file.take(65536)).lines().next() else {continue};
            let Ok(header)=serde_json::from_str::<Value>(&first) else {continue};
            let Some(id)=header["id"].as_str().filter(|s|uuid(s)) else {continue};
            if wanted.is_some_and(|w|w!=id) || header["type"]!="session" || header["version"]!=3 {continue}
            *counts.entry(id.to_ascii_lowercase()).or_insert(0usize)+=1;
            if !header["cwd"].as_str().is_some_and(|cwd|same_project(Path::new(cwd),project)){continue}
            let mut name=None;
            let mut prompt=String::new();
            records(&path, 4*1024*1024, |v|{
                if v["type"]=="session_info" {name=v["name"].as_str().map(label).filter(|s|!s.is_empty());}
                let msg=&v["message"];
                if prompt.is_empty() && v["type"]=="message" && msg["role"]=="user" {
                    let content=&msg["content"];
                    prompt=content.as_str().or_else(||content.as_array()?.iter().find(|p|p["type"]=="text")?["text"].as_str()).map(label).unwrap_or_default();
                }
                true
            })?;
            rows.push(Row{key:Key{client:Client::Pi,id:id.into(),log:Some(rel)},updated,
                title:title(name.as_deref().unwrap_or(&prompt),Client::Pi),role_hint:name,availability:Availability::Unverified});
        }
    }
    rows.retain(|r|counts.get(&r.key.id.to_ascii_lowercase())==Some(&1));
    Ok(rows)
}

#[cfg(windows)]
pub(crate) fn discover_pi(project:&Path,session:&crate::session::Session)->Result<Key>{
    let observed=session.pi_identity()?;
    let roots=Roots::current()?;
    let key=scan_pi(&roots,&project.canonicalize()?,Some(&observed.0))?.pop()
        .context("No unique saved Pi conversation")?.key;
    let path=safe_log(&roots.pi,key.log.as_deref().context("Missing Pi log")?).context("Pi history moved")?;
    ensure!(observed.1.canonicalize()?==path && session.pi_identity()?==observed,"Pi changed conversations");
    Ok(key)
}

impl Key {
    pub(crate) fn launch_args(&self, project: &Path) -> Result<(&'static str, String)> {
        match self.client.resume_spec(&self.id)? {
            crate::adapters::Resume::Id(flag) => Ok((flag, self.id.clone())),
            crate::adapters::Resume::PiLog(flag) => Ok((flag, self.pi_path_in(&Roots::current()?, project)?)),
        }
    }

    fn pi_path_in(&self, roots: &Roots, project: &Path) -> Result<String> {
        verify_identity_in(roots, self, &project.canonicalize()?)?;
        let path = safe_log(&roots.pi, self.log.as_deref().context("Missing Pi history")?)
            .context("Pi history moved")?;
        Ok(path.to_str().context("Invalid Pi path")?.to_owned())
    }
}

fn scan_grok(roots:&Roots, project:&Path, wanted:Option<&str>)->Result<Vec<Row>> {
    let root=roots.grok.join("sessions");
    if !root.try_exists()? {return Ok(vec![])}
    let mut rows=Vec::new();
    for folder in fs::read_dir(&root)?.flatten().take(MAX_FILES) {
        if !folder.file_type()?.is_dir(){continue}
        let Some(name)=folder.file_name().to_str().map(str::to_owned) else{continue};
        let encoded=name.replace("%5C","/").replace("%5c","/");
        if !agy_workspace(&format!("file:///{encoded}")).is_some_and(|p|same_project(&p,project)){continue}
        for dir in fs::read_dir(folder.path())?.flatten().take(MAX_FILES) {
            let id=dir.file_name().to_string_lossy().into_owned();
            if !uuid(&id) || wanted.is_some_and(|v|v!=id) || !dir.file_type()?.is_dir(){continue}
            let rel=Path::new(&name).join(&id).join("summary.json");
            let Some(path)=safe_log(&root,&rel) else{continue};
            let Some(log)=safe_log(&root,&rel.with_file_name("chat_history.jsonl")) else{continue};
            if log.metadata()?.len()==0 || path.metadata()?.len()>2*1024*1024 {continue}
            let Ok(meta)=serde_json::from_reader::<_,Value>(File::open(path)?) else{continue};
            if meta["info"]["id"]!=id || !meta["info"]["cwd"].as_str().is_some_and(|v|same_project(Path::new(v),project))
                || meta["num_chat_messages"].as_u64().unwrap_or_default()==0 {continue}
            let key=Key{client:Client::Grok,id,log:Some(rel)};
            rows.push(Row{key,updated:timestamp(log.metadata()?.modified()?),role_hint:None,
                title:title(meta["generated_title"].as_str().unwrap_or_default(),Client::Grok),availability:Availability::Ready});
        }
    }
    Ok(rows)
}

pub(crate) fn grok_saved(project:&Path,id:&str)->Result<Key>{
    let mut rows=scan_grok(&Roots::current()?,&project.canonicalize()?,Some(id))?;
    ensure!(rows.len()==1,"Expected one saved Grok conversation");
    Ok(rows.remove(0).key)
}

fn lock_held(path: &Path) -> std::io::Result<bool> {
    // Existing lockfiles can outlive the process. Check the OS lock and never create a file.
    match File::open(path) {
        Ok(f) if f.metadata()?.is_file() => lock_conflicts(&f),
        Ok(_) => Err(std::io::Error::other("Invalid client lock file")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            // Windows also returns PATH_NOT_FOUND for a regular file in
            // place of the lock folder. That is not an absent lock.
            if let Some(parent)=path.parent(){
                match fs::metadata(parent){
                    Ok(info) if !info.is_dir()=>return Err(std::io::Error::other("Invalid client lock directory")),
                    Err(error) if error.kind()!=std::io::ErrorKind::NotFound=>return Err(error),
                    _=>(),
                }
            }
            Ok(false)
        },
        Err(e) => Err(e),
    }
}

#[cfg(windows)]
fn lock_conflicts(file: &File) -> std::io::Result<bool> {
    use std::os::windows::io::AsRawHandle;
    use winapi::{shared::winerror::ERROR_LOCK_VIOLATION, um::{fileapi::LockFileEx,
        minwinbase::{LOCKFILE_EXCLUSIVE_LOCK, LOCKFILE_FAIL_IMMEDIATELY, OVERLAPPED}}};
    // Match the client's exclusive writer lock, but use only GENERIC_READ.
    // The probe handle is immediately closed by lock_held, including on success.
    let mut region: OVERLAPPED = unsafe { std::mem::zeroed() };
    if unsafe { LockFileEx(file.as_raw_handle().cast(), LOCKFILE_EXCLUSIVE_LOCK | LOCKFILE_FAIL_IMMEDIATELY,
        0, u32::MAX, u32::MAX, &mut region) } != 0 { return Ok(false); }
    let error = std::io::Error::last_os_error();
    if error.raw_os_error() == Some(ERROR_LOCK_VIOLATION as i32) { Ok(true) } else { Err(error) }
}

#[cfg(not(windows))]
fn lock_conflicts(file: &File) -> std::io::Result<bool> {
    match file.try_lock() {
        Ok(()) => Ok(false),
        Err(std::fs::TryLockError::WouldBlock) => Ok(true),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

#[cfg(windows)]
fn claude_process_alive(value: &Value) -> std::io::Result<bool> {
    let pid = value["pid"].as_u64().and_then(|p| u32::try_from(p).ok()).filter(|p|*p!=0)
        .ok_or_else(||std::io::Error::other("No valid client process ID"))?;
    let started = value["procStart"].as_str().and_then(|s| s.parse::<u64>().ok());
    windows_process_alive(pid,started,true)
}

#[cfg(windows)]
fn windows_process_alive(pid:u32,started:Option<u64>,require_time:bool)->std::io::Result<bool>{
    use winapi::{shared::minwindef::FILETIME, um::{handleapi::CloseHandle, processthreadsapi::{GetExitCodeProcess, GetProcessTimes, OpenProcess}, winnt::PROCESS_QUERY_LIMITED_INFORMATION}};
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if handle.is_null() {
            let error=std::io::Error::last_os_error();
            return if error.raw_os_error()==Some(87){Ok(false)}else{Err(error)};
        }
        let mut status = 0;
        let mut times: [FILETIME; 4] = std::mem::zeroed();
        let p = times.as_mut_ptr();
        let opened = GetExitCodeProcess(handle, &mut status) != 0;
        let timed = GetProcessTimes(handle, p, p.add(1), p.add(2), p.add(3)) != 0;
        CloseHandle(handle);
        let born = (u64::from(times[0].dwHighDateTime) << 32) | u64::from(times[0].dwLowDateTime);
        if opened && status != 259{return Ok(false)}
        if opened && !require_time {return Ok(true)}
        if !opened || !timed || started.is_none(){return Err(std::io::Error::other("Cannot verify client process identity"))}
        Ok(started==Some(born))
    }
}

#[cfg(not(windows))]
fn claude_process_alive(value: &Value) -> std::io::Result<bool> {
    let id=value["pid"].as_u64().ok_or_else(||std::io::Error::other("No valid client process ID"))?;
    Path::new("/proc").join(id.to_string()).try_exists()
}

#[derive(Default)]
struct ClaudePresence { live:HashSet<String>, uncertain:HashSet<String>, incomplete:bool }
impl ClaudePresence {
    fn active(&self,id:&str)->std::io::Result<bool>{
        if self.live.contains(id){return Ok(true)}
        if self.incomplete || self.uncertain.contains(id){return Err(std::io::Error::other("Cannot check Claude session presence"))}
        Ok(false)
    }
}
fn active_claude(roots: &Roots) -> ClaudePresence {
    let mut presence=ClaudePresence::default();
    let files=match fs::read_dir(roots.claude.join("sessions")){
        Ok(files)=>files,
        Err(error)=>{presence.incomplete=error.kind()!=std::io::ErrorKind::NotFound;return presence}
    };
    for (index,item) in files.enumerate(){
        if index>=4096{presence.incomplete=true;break}
        let Ok(item)=item else{presence.incomplete=true;continue};
        if item.path().extension().is_none_or(|ext|ext!="json"){continue}
        let Ok(kind)=item.file_type() else{presence.incomplete=true;continue};
        if !kind.is_file(){continue}
        let value=File::open(item.path()).ok().and_then(|file|serde_json::from_reader::<_,Value>(file.take(64*1024)).ok());
        let Some(value)=value else{presence.incomplete=true;continue};
        let Some(id)=value["sessionId"].as_str().filter(|id|uuid(id)) else{presence.incomplete=true;continue};
        match claude_process_alive(&value){
            Ok(true)=>{presence.live.insert(id.to_ascii_lowercase());},
            Err(_)=>{presence.uncertain.insert(id.to_ascii_lowercase());},
            Ok(false)=>(),
        }
    }
    presence
}

// Require a locked writer file with exactly one external opener in the
// corresponding ConPTY job. A directory match alone never identifies a chat.
#[cfg(windows)]
fn writer_pid(file: &File) -> Result<Option<u32>> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Wdk::Storage::FileSystem::{NtQueryInformationFile, FileProcessIdsUsingFileInformation};
    if !lock_conflicts(file)? { return Ok(None) }
    #[repr(C)]
    struct Owners { count:u32, pids:[usize;32] }
    let mut owners=Owners{ count:0, pids:[0;32] };
    let mut io=Default::default();
    // Synchronous File::open handle. Reject overflow and unsupported volumes.
    let status=unsafe {NtQueryInformationFile(file.as_raw_handle(), &mut io,
        std::ptr::addr_of_mut!(owners).cast(),std::mem::size_of::<Owners>() as u32,
        FileProcessIdsUsingFileInformation)};
    ensure!(status==0 && owners.count<=32, "Cannot verify writer ownership");
    let mut external=owners.pids[..owners.count as usize].iter().copied()
        .filter(|&p|p!=std::process::id() as usize);
    let pid=external.next();
    ensure!(external.next().is_none(),"Multiple writer candidates");
    Ok(pid.and_then(|p|u32::try_from(p).ok()))
}

#[cfg(windows)]
fn owned_agy(roots:&Roots,project:&Path,owns:impl Fn(u32)->bool)->Result<Key>{
    let mut found=Vec::new();
        for row in scan_agy(roots,project,None)?{
            let file=format!("{}.lock",row.key.id);
            let mut owned=false;
            let mut foreign=false;
            for path in [roots.agy.join("presence").join(&file),
                         roots.agy.parent().context("Missing AGY home")?.join("antigravity/presence").join(&file)] {
                let handle=match File::open(path){
                    Ok(f)=>f,
                    Err(e) if e.kind()==std::io::ErrorKind::NotFound=>continue,
                    Err(e)=>return Err(e.into()),
                };
                if let Some(pid)=writer_pid(&handle)? {
                    if owns(pid){owned=true}else{foreign=true}
                }
            }
            if owned {ensure!(!foreign,"Conflicting AGY writers");found.push(row.key)}
        }
    ensure!(found.len()==1,"Need one verified AGY writer");
    Ok(found.pop().unwrap())
}

#[cfg(windows)]
pub(crate) fn discover_owned(project:&Path,session:&crate::session::Session,kind:&str)->Result<Key>{
    let roots=Roots::current()?;
    let project=project.canonicalize()?;
    let mut found=Vec::new();
    if kind=="agy"{
        return owned_agy(&roots,&project,|pid|session.owns_pid(pid))
    }else{
        let mut owned=std::collections::HashSet::new();
        for item in fs::read_dir(roots.claude.join("sessions"))?{
            let item=item?;
            if !item.file_type()?.is_file()||item.path().extension().is_none_or(|e|e!="json"){continue}
            let Ok(v)=serde_json::from_reader::<_,Value>(File::open(item.path())?.take(65536)) else{continue};
            if v["pid"].as_u64().and_then(|p|u32::try_from(p).ok()).is_some_and(|pid|session.owns_pid(pid)) && claude_process_alive(&v)?{
                if let Some(id)=v["sessionId"].as_str(){owned.insert(id.to_ascii_lowercase());}
            }
        }
        ensure!(owned.len()==1,"Need one verified Claude writer");
        for row in scan_logs(&roots,Client::Claude,&project)?{if owned.contains(&row.key.id){found.push(row.key)}}
    }
    ensure!(found.len()==1,"Need one verified client writer");
    Ok(found.pop().unwrap())
}

#[cfg(windows)]
pub(crate) fn discover_codex(project:&Path, session:&crate::session::Session)->Result<Key>{
    discover_in(&Roots::current()?,project,|pid|session.owns_pid(pid))
}

#[cfg(windows)]
fn discover_in(roots:&Roots,project:&Path,owns:impl Fn(u32)->bool)->Result<Key>{
    let project=project.canonicalize()?;
    let mut candidates=Vec::new();
    for item in fs::read_dir(roots.codex.join("thread-writer-locks"))? {
        let item=item?;
        let name=item.file_name();
        let Some(id)=name.to_str().and_then(|n|n.strip_suffix(".lock")).filter(|id|uuid(id)) else {continue};
        ensure!(item.file_type()?.is_file(),"Invalid writer file");
        let f=File::open(item.path())?;
        if let Some(pid)=writer_pid(&f)?.filter(|p|owns(*p)){
            candidates.push((id.to_owned(),pid,f));
        }
    }
    ensure!(candidates.len()==1,"Expected exactly one verified writer");
    let root=roots.log_root(Client::Codex).unwrap();
    let files=files_at(&root,4)?;
    let (id,pid,file)=candidates.pop().unwrap();
    let key=files.iter().filter_map(|(path,_)|log_key(Client::Codex,path))
        .find(|k|k.id==id && verify_identity_in(roots,k,&project).is_ok())
        .context("No matching saved conversation in this project")?;
    ensure!(writer_pid(&file)?==Some(pid) && owns(pid),"Writer changed");
    Ok(key)
}

fn active(roots: &Roots, key: &Key, claude: &ClaudePresence) -> std::io::Result<bool> {
    let file = format!("{}.lock", key.id);
    match key.client {
        Client::Pi => Err(std::io::Error::other("Pi does not expose a writer lock")),
        Client::Dsh => dsh_mounts(roots).map(|ids|ids.contains(&key.id.to_ascii_lowercase())),
        Client::Codex => lock_held(&roots.codex.join("thread-writer-locks").join(file)),
        Client::Grok => {
            let rel=key.log.as_ref().ok_or_else(||std::io::Error::other("Missing Grok history"))?;
            lock_held(&roots.grok.join("sessions").join(rel).with_file_name("chat_history.jsonl.lock"))
        }
        Client::Claude => claude.active(&key.id),
        Client::Agy => {
            let own=lock_held(&roots.agy.join("presence").join(&file));
            if matches!(own,Ok(true)){return Ok(true)}
            let previous=roots.agy.parent().map_or(Ok(false), |parent| lock_held(&parent.join("antigravity/presence").join(file)));
            if matches!(previous,Ok(true)){return Ok(true)}
            own.and(previous)
        }
    }
}

pub fn catalog(project: &Path, clients: &[String]) -> Result<Catalog> {
    scan(&Roots::current()?, &project.canonicalize()?, clients)
}

fn scan(roots: &Roots, project: &Path, clients: &[String]) -> Result<Catalog> {
    let mut catalog = Catalog { rows: Vec::new(), unavailable: Vec::new() };
    let open_claude = if clients.iter().any(|kind|kind==Client::Claude.kind()){active_claude(roots)}else{ClaudePresence::default()};
    for client in [Client::Codex, Client::Claude, Client::Agy, Client::Grok, Client::Dsh, Client::Pi] {
        if !clients.iter().any(|kind| kind == client.kind()) { continue; }
        let result = if client==Client::Pi { scan_pi(roots,project,None) } else if client == Client::Dsh { scan_dsh(roots,project,None) } else if client == Client::Grok { scan_grok(roots,project,None) } else if client == Client::Agy { scan_agy(roots, project, None) } else { scan_logs(roots, client, project) };
        match result {
            Ok(mut rows) => {
                let root=roots.resume_root(client);
                for row in &mut rows {
                    use Availability::*;
                    let managed=root.as_ref().ok().and_then(|root|crate::host::resume_is_managed(&row.key,root).ok());
                    row.availability = match (managed, active(roots, &row.key, &open_claude)) {
                        (Some(true), _) => InMaid,
                        (_, Ok(true)) => ClientLock,
                        (Some(false), Ok(false)) => Ready,
                        _ => Unverified,
                    };
                }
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

pub fn by_id(client:&str,id:&str,project:&Path)->Result<String>{
    let roots=Roots::current()?;
    let client=match client.to_ascii_lowercase().as_str(){
        "codex"=>Client::Codex,"claude"=>Client::Claude,
        _=>anyhow::bail!("No local message reader for this client. Use native Resume if available.")
    };
    let root=roots.log_root(client).context("Missing client history")?;
    let levels=if client==Client::Codex{4}else{2};
    thread_local! {
        static LAST:std::cell::RefCell<Option<(PathBuf,Key)>>=const{std::cell::RefCell::new(None)};
    }
    if let Some(key)=LAST.with(|slot|slot.borrow().as_ref().filter(|(dir,key)|
        dir==&root && key.client==client && key.id.eq_ignore_ascii_case(id)).map(|(_,k)|k.clone())){
        if let Ok(body)=messages(&key,project){return Ok(body)}
    }
    let key=files_at(&root,levels)?.into_iter().filter_map(|(path,_)|log_key(client,&path))
        .find(|key|key.id.eq_ignore_ascii_case(id)).context("No matching saved chat. A: choose history.")?;
    let body=messages(&key,project)?;
    LAST.with(|slot|*slot.borrow_mut()=Some((root,key)));
    Ok(body)
}

pub fn messages(key:&Key,project:&Path)->Result<String>{
    let roots=Roots::current()?;
    let project=project.canonicalize()?;
    let root=roots.log_root(key.client).context("Use native Resume for this client.")?;
    let path=safe_log(&root,key.log.as_deref().context("Missing log")?).context("History moved")?;
    let meta=path.metadata()?;
    let stamp=(project.clone(),path,key.client,key.id.clone(),meta.len(),meta.modified()?);
    type Stamp=(PathBuf,PathBuf,Client,String,u64,SystemTime);
    thread_local! {
        static CACHE:std::cell::RefCell<Option<(Stamp,String)>>=const{std::cell::RefCell::new(None)};
    }
    CACHE.with(|slot|{
        if let Some((_,body))=slot.borrow().as_ref().filter(|(old,_)|old==&stamp){return Ok(body.clone())}
        let body=messages_in(&roots,key,&project)?;
        *slot.borrow_mut()=Some((stamp,body.clone()));
        Ok(body)
    })
}

fn messages_in(roots:&Roots,key:&Key,project:&Path)->Result<String>{
    ensure!(key.client!=Client::Pi,"Pi: use Shift+Enter to resume after closing other writers.");
    ensure!(key.client!=Client::Dsh,"DSH: use native Resume to read this conversation.");
    ensure!(key.client!=Client::Grok,"Grok: use native Resume to read this conversation.");
    ensure!(key.client!=Client::Agy,"Antigravity: use native Resume to read this conversation.");
    verify_identity_in(roots,key,project)?;
    let root=roots.log_root(key.client).context("History unavailable")?;
    let file=safe_log(&root,key.log.as_deref().context("Missing log")?).context("History moved")?;
    let mut valid=false;
    let mut result=std::collections::VecDeque::new();
    let mut bytes=0;
    let size=file.metadata()?.len();
    ensure!(size<=128*1024*1024,"Large history. Use native Resume when available.");
    records(&file,size,|v|{
        let m=&v["payload"];
        if key.client==Client::Codex && v["type"]=="session_meta"{
            valid=m["id"].as_str().is_some_and(|id|id.eq_ignore_ascii_case(&key.id))
                && m["cwd"].as_str().is_some_and(|dir|same_project(Path::new(dir),project))
                && m["parent_thread_id"].as_str().is_none() && m["source"].get("subagent").is_none();
            return valid
        }
        if key.client==Client::Claude{valid=true;}
        if !valid{return true}
        let (speaker,body)=if key.client==Client::Claude {
            if v["isSidechain"]==true || v["isMeta"]==true ||
                !v["sessionId"].as_str().is_some_and(|id|id.eq_ignore_ascii_case(&key.id)) ||
                !v["cwd"].as_str().is_some_and(|dir|same_project(Path::new(dir),project)){return true}
            let speaker=match v["type"].as_str(){Some("user")=>"You",Some("assistant")=>"Claude",_=>return true};
            let content=&v["message"]["content"];
            let text=content.as_str().map(str::to_owned).unwrap_or_else(||content.as_array().into_iter().flatten()
                .filter(|b|b["type"]=="text").filter_map(|b|b["text"].as_str()).collect::<Vec<_>>().join("\n"));
            (speaker,text)
        }else if v["type"]=="response_item" && m["type"]=="message" {
            let (speaker,kind)=match m["role"].as_str(){
                Some("user")=>("You","input_text"),Some("assistant")=>("Codex","output_text"),_=>return true
            };
            let text=m["content"].as_array().into_iter().flatten().filter(|part|part["type"]==kind)
                .filter_map(|part|part["text"].as_str())
                .filter(|t|!["<environment_context>","<permissions instructions>","# AGENTS.md instructions"]
                    .iter().any(|prefix|t.trim_start().starts_with(*prefix)))
                .collect::<Vec<_>>().join("\n");
            (speaker,text)
        }else if v["type"]=="event_msg" {
            let speaker=match m["type"].as_str(){Some("user_message")=>"You",Some("agent_message")=>"Codex",_=>return true};
            (speaker,m["message"].as_str().unwrap_or("").to_owned())
        }else{return true};
        if !body.trim().is_empty(){
            let msg=body.as_str();
            let clean:String=msg.chars().filter(|c|!c.is_control() || matches!(c,'\n'|'\t')).collect();
            let line=format!("{speaker}: {clean}\n");
            if result.back()==Some(&line){return true}
            bytes+=line.len();
            result.push_back(line);
            while bytes>1048576 && result.len()>1 {bytes-=result.pop_front().unwrap().len();}
        }
        true
    })?;
    ensure!(valid && !result.is_empty(),"No verified messages for this project.");
    Ok(result.into_iter().collect::<Vec<_>>().join("\n"))
}

pub fn validate(key: &Key, project: &Path) -> Result<()> {
    validate_in(&Roots::current()?, key, &project.canonicalize()?)
}

pub fn verify_saved_identity(key: &Key, project: &Path) -> Result<()> {
    verify_identity_in(&Roots::current()?, key, &project.canonicalize()?)
}

fn verify_identity_in(roots: &Roots, key: &Key, project: &Path) -> Result<()> {
    key.client.resume_spec(&key.id)?;
    let matches = match key.client {
        Client::Pi => scan_pi(roots,project,Some(&key.id))?.iter().any(|r|r.key.log==key.log),
        Client::Dsh => scan_dsh(roots,project,Some(&key.id))?.iter().any(|r|r.key.log==key.log),
        Client::Grok => scan_grok(roots,project,Some(&key.id))?.iter().any(|r|r.key.log==key.log),
        Client::Agy => key.log.is_none() && !scan_agy(roots, project, Some(&key.id))?.is_empty(),
        _ => read_log(roots, key, project).is_some(),
    };
    ensure!(matches, "Saved conversation changed or does not belong to this project. Reopen Resume.");
    Ok(())
}

fn validate_in(roots: &Roots, key: &Key, project: &Path) -> Result<()> {
    verify_identity_in(roots, key, project)?;
    let root=roots.resume_root(key.client)?;
    ensure!(!crate::host::resume_is_managed(key,&root).context("Cannot check whether MAID already manages this conversation")?,
        "{}",crate::host::RESUME_MANAGED);
    let claude = if key.client == Client::Claude { active_claude(roots) } else { ClaudePresence::default() };
    let client = key.client.label();
    match active(roots, key, &claude) {
        Ok(false) => (),
        Ok(true) => anyhow::bail!("{client} still reports this chat in use. Check the original client or its background host, then refresh."),
        Err(_) => anyhow::bail!("Could not verify the {client} session lock. Check access to the local client data, then refresh."),
    }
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

    #[cfg(windows)]
    #[test]
    #[ignore = "child process for the writer ownership test"]
    fn writer_fixture() -> Result<()> {
        let id = std::env::var("MAID_FIXTURE_LOCK")?;
        ensure!(id == OLD || id == NEW, "Invalid fixture ID");
        let path = Path::new("../codex/thread-writer-locks").join(format!("{id}.lock"));
        let file = File::options().read(true).write(true).create_new(true).open(&path)?;
        file.lock()?;
        fs::write(path.with_extension("ready"), std::process::id().to_string())?;
        std::thread::sleep(Duration::from_secs(60));
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn new_codex_requires_matching_live_writer_job_and_project() -> Result<()> {
        let f=Fixture::new()?;
        f.log(Client::Codex,OLD,&f.project,1,"correct")?;
        f.log(Client::Codex,NEW,&f.project,2,"wrong")?;
        let locks=f.roots.codex.join("thread-writer-locks");
        fs::create_dir_all(&locks)?;
        let start = |id: &str| -> Result<crate::session::Session> {
            let session = crate::session::Session::spawn(&crate::projects::friendly_path(&f.project),24,100)?;
            let exe = crate::projects::friendly_path(&std::env::current_exe()?);
            session.input(format!("set MAID_FIXTURE_LOCK={id}\r\"{}\" --exact history::tests::writer_fixture --ignored\r",exe.display()).as_bytes())?;
            let ready = locks.join(format!("{id}.ready"));
            for _ in 0..200 {
                if let Some(pid) = fs::read_to_string(&ready).ok().and_then(|v|v.parse::<u32>().ok()) {
                    ensure!(session.owns_pid(pid), "Fixture writer outside terminal job");
                    return Ok(session);
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            anyhow::bail!("Writer fixture did not acquire its lock")
        };
        let session=start(OLD)?;
        let owns=|pid|session.owns_pid(pid);
        assert_eq!(discover_in(&f.roots,&f.project,owns)?.id,OLD);
        assert!(discover_in(&f.roots,&f.project,|_|false).is_err());
        assert!(discover_in(&f.roots,&f.other,owns).is_err());
        let second=start(NEW)?;
        let other=|pid|second.owns_pid(pid);
        assert_eq!(discover_in(&f.roots,&f.project,other)?.id,NEW);
        assert_eq!(discover_in(&f.roots,&f.project,owns)?.id,OLD);
        assert!(discover_in(&f.roots,&f.project,|pid|owns(pid)||other(pid)).is_err());
        Ok(())
    }

    #[test]
    fn rotated_codex_log_uses_thread_not_segment() -> Result<()> {
        let f=Fixture::new()?;
        let key=f.log(Client::Codex,OLD,&f.project,1,"planner")?;
        let root=f.roots.log_root(Client::Codex).unwrap();
        let path=root.join(key.log.unwrap());
        let dest=path.with_file_name(format!("rollout-2026-01-01T00-00-00-{OLD}_{NEW}.jsonl"));
        fs::rename(path,&dest)?;
        let rows=scan_logs(&f.roots,Client::Codex,&f.project)?;
        assert_eq!(rows.len(),1);
        assert_eq!(rows[0].key.id,OLD);
        verify_identity_in(&f.roots,&rows[0].key,&f.project)?;
        assert!(verify_identity_in(&f.roots,&rows[0].key,&f.other).is_err());
        let mut wrong=rows[0].key.clone();
        wrong.id=NEW.into();
        assert!(verify_identity_in(&f.roots,&wrong,&f.project).is_err());
        Ok(())
    }

    #[test]
    fn readable_history_is_project_scoped_and_excludes_tool_events()->Result<()>{
        let f=Fixture::new()?;
        let key=f.log(Client::Codex,OLD,&f.project,100,"question")?;
        let path=f.roots.log_root(Client::Codex).unwrap().join(key.log.as_ref().unwrap());
        let mut data=fs::read_to_string(&path)?;
        data.push_str(&format!("\n{}\n{}\n",json!({"type":"event_msg","payload":{"type":"agent_message","message":"answer"}}),
            json!({"type":"event_msg","payload":{"type":"tool","message":"hidden"}})));
        data.push_str(&format!("{}\n",json!({"type":"response_item","payload":{"type":"message","role":"assistant","content":[{"type":"output_text","text":"modern"}]}})));
        fs::write(path,data)?;
        let body=messages_in(&f.roots,&key,&f.project.canonicalize()?)?;
        assert!(body.contains("question") && body.contains("answer") && body.contains("modern") && !body.contains("hidden"));
        assert!(messages_in(&f.roots,&key,&f.other.canonicalize()?).is_err());
        Ok(())
    }

    #[test]
    fn claude_messages_skip_other_sessions_and_tools()->Result<()>{
        let f=Fixture::new()?;
        let key=f.log(Client::Claude,OLD,&f.project,100,"question")?;
        let path=f.roots.log_root(Client::Claude).unwrap().join(key.log.as_ref().unwrap());
        let mut data=fs::read_to_string(&path)?;
        for cwd in [&f.project,&f.other] {
            data.push_str(&format!("\n{}",json!({"type":"assistant","sessionId":OLD,"cwd":cwd,
                "message":{"content":[{"type":"tool_use","text":"hidden"},{"type":"text","text":if cwd==&f.project{"answer"}else{"foreign"}}]}})));
        }
        fs::write(path,data)?;
        let body=messages_in(&f.roots,&key,&f.project.canonicalize()?)?;
        assert_eq!(body.trim(),"You: question\n\nClaude: answer");
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn grok_identity_requires_project_id_and_saved_messages()->Result<()> {
        let f=Fixture::new()?;
        let name=file_uri(&f.project).trim_start_matches("file:///").replace(":","%3A").replace("/","%5C");
        let dir=f.roots.grok.join("sessions").join(name).join(OLD);
        fs::create_dir_all(&dir)?;
        fs::write(dir.join("chat_history.jsonl"),"{}")?;
        for (id,cwd,count,expected) in [(OLD,&f.project,1,1),(NEW,&f.project,1,0),(OLD,&f.other,1,0),(OLD,&f.project,0,0)]{
            fs::write(dir.join("summary.json"),json!({"info":{"id":id,"cwd":cwd},"num_chat_messages":count}).to_string())?;
            assert_eq!(scan_grok(&f.roots,&f.project,None)?.len(),expected);
        }
        assert_eq!(Client::Grok.id_args(OLD)?,["--resume",OLD]);
        Ok(())
    }

    struct Fixture { base: PathBuf, roots: Roots, project: PathBuf, other: PathBuf }

    #[test]
    #[ignore="requires an exited local DSH conversation; read-only recovery preflight"]
    fn exited_dsh_history_can_be_recovered() -> Result<()> {
        let dir=PathBuf::from(std::env::var("MAID_TEST_PROJECT")?);
        let id=std::env::var("MAID_TEST_DSH_ID")?;
        let rows=catalog(&dir,&["dsh".into()])?.rows;
        let mut matches=rows.iter().filter(|r|r.key.client==Client::Dsh && r.key.id==id);
        let row=matches.next().context("Exited DSH history missing")?;
        ensure!(matches.next().is_none(),"Ambiguous DSH history");
        ensure!(matches!(row.availability,Availability::Ready),"DSH history not ready");
        validate(&row.key,&dir)
    }

    #[test]
    #[ignore="requires a mounted local DSH test conversation"]
    fn mounted_dsh_history_is_visible_but_busy() -> Result<()> {
        let dir=PathBuf::from(std::env::var("MAID_TEST_PROJECT")?);
        let id=std::env::var("MAID_TEST_DSH_ID")?;
        let rows=catalog(&dir,&["dsh".into()])?.rows;
        if let Ok(value)=std::env::var("MAID_TEST_DSH_PID"){
            let expected=value.parse::<u32>()?;
            ensure!(discover_dsh_in(&Roots::current()?,&dir,|pid|pid==expected)?.id==id,
                "Mounted DSH identity mismatch");
        }
        let row=rows.iter().find(|r|r.key.id==id).context("Mounted DSH history missing")?;
        assert!(matches!(row.availability,Availability::ClientLock|Availability::InMaid));
        verify_saved_identity(&row.key,&dir)?;
        assert!(validate(&row.key,&dir).is_err());
        Ok(())
    }

    #[test]
    #[cfg(windows)]
    fn dsh_ignores_only_exited_owners_without_editing_mounts()->Result<()> {
        let f=Fixture::new()?;
        let mut child=std::process::Command::new("cmd.exe").args(["/d","/c","exit","0"]).spawn()?;
        let pid=child.id();
        child.wait()?;
        let file=f.base.join(".dsh-tui/session-mounts.json");
        fs::create_dir_all(file.parent().unwrap())?;
        let data=serde_json::json!({"version":1,"owners":[
            {"pid":pid,"startedAt":1,"sessionIds":[OLD]},
            {"pid":std::process::id(),"startedAt":2,"sessionIds":[NEW]}]}).to_string();
        fs::write(&file,&data)?;
        let active=dsh_mounts(&f.roots)?;
        assert!(!active.contains(OLD));
        assert!(active.contains(NEW));
        assert_eq!(fs::read_to_string(&file)?,data);
        Ok(())
    }

    #[test]
    fn dsh_v4_requires_unique_top_level_project_identity() -> Result<()> {
        let f=Fixture::new()?;
        let root=f.base.join(".dsh/sessions");
        let dir=root.join("a").join(OLD);
        fs::create_dir_all(&dir)?;
        let file=dir.join("session.v4.jsonl.zstd");
        let save=|id:&str,cwd:&Path,depth:u32|->Result<()> {
            let header=json!({"type":"session","version":4,"id":id,"cwd":cwd,"delegationDepth":depth});
            let raw=format!("{header}\nprivate message");
            fs::write(&file,zstd::encode_all(raw.as_bytes(),1)?)?;
            Ok(())
        };
        for (id,cwd,depth) in [(OLD,&f.other,0),(NEW,&f.project,0),(OLD,&f.project,1)] {
            save(id,cwd,depth)?;
            assert!(scan_dsh(&f.roots,&f.project,None)?.is_empty());
        }
        save(OLD,&f.project,0)?;
        let row=scan_dsh(&f.roots,&f.project,None)?.pop().unwrap();
        assert!(!row.title.contains("private"));
        assert_eq!(row.key.client.id_args(&row.key.id)?,["--resume",OLD]);
        let mounts=f.base.join(".dsh-tui/session-mounts.json");
        fs::create_dir_all(mounts.parent().unwrap())?;
        fs::write(&mounts,json!({"version":1,"owners":[{"pid":std::process::id(),"startedAt":1,"sessionIds":[OLD]}]}).to_string())?;
        assert!(validate_in(&f.roots,&row.key,&f.project).is_err());
        assert_eq!(discover_dsh_in(&f.roots,&f.project,|pid|pid==std::process::id())?.id,OLD);
        assert!(discover_dsh_in(&f.roots,&f.project,|pid|pid!=std::process::id()).is_err());
        assert!(discover_dsh_in(&f.roots,&f.other,|_|true).is_err());
        let swapped=std::cell::Cell::new(false);
        let result=discover_dsh_in(&f.roots,&f.project,|_|{
            if !swapped.replace(true) {
                fs::write(&mounts,json!({"version":1,"owners":[{"pid":std::process::id(),"startedAt":1,"sessionIds":[NEW]}]}).to_string()).unwrap();
            }
            true
        });
        assert!(result.unwrap_err().to_string().contains("changed while checking"));
        fs::write(&mounts,json!({"version":1,"owners":[
            {"pid":std::process::id(),"startedAt":1,"sessionIds":[OLD]},
            {"pid":std::process::id(),"startedAt":2,"sessionIds":[OLD]}]}).to_string())?;
        assert!(discover_dsh_in(&f.roots,&f.project,|pid|pid==std::process::id()).is_err());
        for ids in [vec![OLD,NEW],vec![NEW]] {
            fs::write(&mounts,json!({"version":1,"owners":[{"pid":std::process::id(),"startedAt":1,"sessionIds":ids}]}).to_string())?;
            assert!(discover_dsh_in(&f.roots,&f.project,|_|true).is_err());
        }
        fs::write(&mounts,"broken")?;
        assert!(validate_in(&f.roots,&row.key,&f.project).is_err());
        fs::write(&mounts,r#"{"version":1,"owners":[]}"#)?;
        validate_in(&f.roots,&row.key,&f.project)?;
        fs::write(&file,"broken")?;
        assert!(scan_dsh(&f.roots,&f.project,None)?.is_empty());
        save(OLD,&f.project,0)?;
        fs::create_dir_all(root.join("b").join(OLD))?;
        assert!(verify_identity_in(&f.roots,&row.key,&f.project).is_err());

        Ok(())
    }

    #[test]
    fn pi_history_is_scoped_unique_and_revalidated()->Result<()> {
        let f=Fixture::new()?;
        let root=&f.roots.pi;
        fs::create_dir_all(root.join("nested"))?;
        let log=root.join("nested/saved.jsonl");
        let header=serde_json::json!({"type":"session","version":3,"cwd":f.project,"id":OLD});
        fs::write(&log,format!("{header}\n{}\n",serde_json::json!({"type":"session_info","name":"Planner"})))?;
        fs::write(root.join("broken.jsonl"),"bad\n")?;
        assert!(scan_pi(&f.roots,&f.other,None)?.is_empty());
        let catalog=scan(&f.roots,&f.project,&["pi".into()])?;
        assert_eq!(catalog.rows.len(),1);
        let row=&catalog.rows[0];
        assert_eq!(row.role_hint.as_deref(),Some("Planner"));
        assert_eq!(row.availability,Availability::Unverified);
        verify_identity_in(&f.roots,&row.key,&f.project)?;
        assert!(row.key.client.id_args(OLD).is_err());
        assert_eq!(PathBuf::from(row.key.pi_path_in(&f.roots,&f.project)?).canonicalize()?,log.canonicalize()?);
        assert!(row.key.pi_path_in(&f.roots,&f.other).is_err());
        fs::copy(&log,root.join("another.jsonl"))?;
        assert!(verify_identity_in(&f.roots,&row.key,&f.project).is_err());
        fs::remove_file(&log)?;
        assert!(verify_identity_in(&f.roots,&row.key,&f.project).is_err());
        Ok(())
    }

    impl Fixture {
        fn new() -> Result<Self> {
            static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let base = std::env::temp_dir().join(format!("maid history {} {n}", crate::test_run_id()));
            fs::create_dir(&base)?;
            let roots = Roots { pi:base.join("pi"),dsh:base.join(".dsh"),home:base.clone(), grok:base.join("grok"), codex: base.join("codex"), claude: base.join("claude"), agy: base.join("antigravity-cli") };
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
                Client::Pi | Client::Dsh | Client::Grok | Client::Agy => unreachable!(),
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

    #[cfg(windows)]
    #[test]
    fn agy_ownership_requires_live_matching_writer_in_either_presence_directory()->Result<()>{
        let f=Fixture::new()?;
        f.agy_index()?;
        for root in [f.roots.agy.clone(),f.roots.agy.parent().unwrap().join("antigravity")]{
            let dir=root.join("presence");
            fs::create_dir_all(&dir)?;
            let file=dir.join(format!("{AGY}.lock"));
            fs::write(&file,b"x")?;
            assert!(owned_agy(&f.roots,&f.project,|_|true).is_err());
            let mut child=std::process::Command::new("powershell.exe")
                .args(["-NoProfile","-NonInteractive","-Command",
                    "$f=[IO.File]::Open($env:MAID_TEST_LOCK,'Open','ReadWrite','ReadWrite'); $f.Lock(0,1); [Console]::WriteLine('locked'); [Console]::ReadLine() | Out-Null; $f.Dispose()"])
                .env("MAID_TEST_LOCK",&file)
                .stdin(std::process::Stdio::piped()).stdout(std::process::Stdio::piped()).spawn()?;
            let mut line=String::new();
            BufReader::new(child.stdout.take().unwrap()).read_line(&mut line)?;
            assert_eq!(line.trim(),"locked");
            let result=owned_agy(&f.roots,&f.project,|pid|pid==child.id());
            assert!(owned_agy(&f.roots,&f.project,|_|false).is_err());
            drop(child.stdin.take());
            child.wait()?;
            assert_eq!(result?.id,AGY);
        }
        Ok(())
    }

    #[test]
    fn oversized_preview_does_not_reject_native_identity()->Result<()>{
        let f=Fixture::new()?;
        let key=f.log(Client::Codex,OLD,&f.project,10,"large")?;
        let path=f.roots.codex.join("sessions").join(key.log.as_ref().unwrap());
        File::options().write(true).open(path)?.set_len(128*1024*1024+1)?;
        verify_identity_in(&f.roots,&key,&f.project)?;
        assert!(messages_in(&f.roots,&key,&f.project).unwrap_err().to_string().contains("Large history"));
        Ok(())
    }

    #[test]
    fn history_filters_exact_directories_before_display_and_sorts_across_clients() -> Result<()> {
        let f = Fixture::new()?;
        let old = f.log(Client::Codex, OLD, &f.project, 10, "old cache note")?;
        let new = f.log(Client::Claude, NEW, &f.project, 20, "new test note")?;
        let foreign = f.log(Client::Codex, OTHER, &f.other, 100, "secret other project")?;
        fs::write(f.roots.codex.join("session_index.jsonl"), json!({"id":OLD,"thread_name":"named cache chat"}).to_string())?;
        let rows = scan(&f.roots, &f.project, &["codex".into(), "claude".into()])?.rows;
        assert_eq!(rows.iter().map(|r| (r.key.id.as_str(), r.title.as_str())).collect::<Vec<_>>(), [(NEW,"new test note"),(OLD,"named cache chat")]);
        assert_eq!(rows[0].role_hint,None);
        assert_eq!(rows[1].role_hint.as_deref(),Some("named cache chat"));
        validate_in(&f.roots, &old, &f.project)?;
        validate_in(&f.roots, &new, &f.project)?;
        assert!(validate_in(&f.roots, &foreign, &f.project).is_err());
        assert!(validate_in(&f.roots, &Key { log: Some("../outside.jsonl".into()), ..old }, &f.project).is_err());
        Ok(())
    }

    #[test]
    fn claude_picker_skips_commands_without_borrowing_another_chat() -> Result<()> {
        use std::io::Write;
        let f = Fixture::new()?;
        let key = f.log(Client::Claude, NEW, &f.project, 1, "<command-name>/model</command-name>")?;
        let path = f.roots.log_root(Client::Claude).unwrap().join(key.log.as_ref().unwrap());
        let mut file = File::options().append(true).open(path)?;
        for (id, text) in [(OTHER, "other session"), (NEW, "<local-command-stdout>ok"), (NEW, "Review changes")] {
            writeln!(file, "\n{}", json!({"type":"user","sessionId":id,"cwd":f.project,"message":{"content":text}}))?;
            let rows = scan_logs(&f.roots, Client::Claude, &f.project)?;
            assert_eq!(rows[0].title, if text == "Review changes" { text } else { "Untitled Claude conversation" });
            assert!(rows[0].role_hint.is_none());
        }
        Ok(())
    }

    #[test]
    fn role_from_named_history_is_scoped_and_preserves_handoff() -> Result<()> {
        use crate::ledger;
        use std::io::Write;
        let f=Fixture::new()?;
        let key=f.log(Client::Claude,NEW,&f.project,1,"first prompt")?;
        let path=f.roots.log_root(Client::Claude).unwrap().join(key.log.unwrap());
        let mut file=File::options().append(true).open(path)?;
        for (id,title) in [(NEW,"初稿"),(NEW,"复核"),(OTHER,"unrelated")]{
            writeln!(file,"\n{}",json!({"type":"custom-title","sessionId":id,"customTitle":title}))?;
        }
        let rows=scan_logs(&f.roots,Client::Claude,&f.project)?;
        assert_eq!(rows[0].role_hint.as_deref(),Some("复核"));
        let index=f.agy_index()?;
        rusqlite::Connection::open(index)?.execute("UPDATE conversation_summaries SET title='Planner' WHERE conversation_id=?1",[AGY])?;
        assert_eq!(scan_agy(&f.roots,&f.project,None)?[0].role_hint.as_deref(),Some("Planner"));
        let db=f.base.join("roles.sqlite3");
        assert_eq!(ledger::seed_role(&db,"source","复核")?,"复核");
        let old=ledger::snapshot(&db,"source")?;
        let edited=["Reviewer".into(),"Review".into(),"Next".into()];
        ledger::edit_fields(&db,"source",&old,&edited)?;
        assert_eq!(ledger::seed_role(&db,"source","Other")?,"Reviewer");
        assert_eq!(ledger::snapshot(&db,"source")?,edited);
        ledger::transfer_checked(&db,"source","target",&edited)?;
        assert_eq!(ledger::seed_role(&db,"source","Other")?,"");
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
        assert_eq!(rows[0].role_hint,None);
        validate_in(&f.roots, &rows[0].key, &f.project)?;
        assert!(validate_in(&f.roots, &rows[0].key, &f.other).is_err());
        assert_eq!(fs::read(&index)?, before);
        assert!(!f.roots.agy.join("conversation_summaries.db-shm").exists());
        Ok(())
    }

    #[test]
    fn antigravity_overlay_is_bound_to_its_original_project() -> Result<()> {
        let f = Fixture::new()?;
        let db = rusqlite::Connection::open(f.agy_index()?)?;
        let overlay = std::env::temp_dir().join(format!("maid-mcp-{}-{}-0",
            std::process::id(), SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()));
        let set = |p:&Path, extra:&Path| db.execute(
            "UPDATE conversation_summaries SET workspace_uris=?1 WHERE conversation_id=?2",
            [json!([file_uri(p),file_uri(extra)]).to_string(),AGY.into()]);
        fs::create_dir(&overlay)?;
        set(&f.project,&overlay)?;
        assert!(scan_agy(&f.roots,&f.project,None)?.is_empty());
        let record = overlay_record(&overlay).unwrap();
        assert!(!record.exists());
        record_agy_overlay(&f.project,&overlay)?;
        fs::remove_dir(&overlay)?;
        let rows=scan_agy(&f.roots,&f.project,None)?;
        assert_eq!(rows.len(),1);
        validate_in(&f.roots,&rows[0].key,&f.project)?;
        assert!(!overlay.exists());
        fs::remove_file(&record)?;
        assert!(validate_in(&f.roots,&rows[0].key,&f.project).is_err());
        assert!(!record.exists());
        record_agy_overlay(&f.project,&overlay)?;
        set(&f.other,&overlay)?;
        let other=scan_agy(&f.roots,&f.other,None)?;
        assert_eq!(other.len(),1);
        assert_eq!(other[0].key.id,NEW);
        assert!(validate_in(&f.roots,&rows[0].key,&f.other).is_err());
        set(&f.project,&f.other)?;
        assert!(validate_in(&f.roots,&rows[0].key,&f.project).is_err());
        fs::remove_file(overlay_record(&overlay).unwrap())?;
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
        assert!(validate_in(&f.roots, &key, &f.project).unwrap_err().to_string().contains("in use"));
        assert_eq!(scan(&f.roots, &f.project, &["codex".into()])?.rows[0].availability, Availability::ClientLock);
        drop(lock);
        assert_eq!(scan(&f.roots, &f.project, &["codex".into()])?.rows[0].availability, Availability::Ready);
        validate_in(&f.roots, &key, &f.project)?;
        Ok(())
    }

    #[test]
    fn read_only_resume_probe_distinguishes_shared_conflicts_and_unverified_data() -> Result<()> {
        let f = Fixture::new()?;
        let key = f.log(Client::Codex, OLD, &f.project, 10, "draft")?;
        let dir = f.roots.codex.join("thread-writer-locks");
        fs::create_dir(&dir)?;
        let path=dir.join(format!("{OLD}.lock"));
        let file=File::create_new(&path)?;
        file.try_lock_shared()?;
        assert_eq!(scan(&f.roots,&f.project,&["codex".into()])?.rows[0].availability,Availability::ClientLock);
        drop(file);
        assert_eq!(scan(&f.roots,&f.project,&["codex".into()])?.rows[0].availability,Availability::Ready);
        assert_eq!(fs::metadata(&path)?.len(),0);
        // The lock parent is not readable as a directory. This is not proof
        // that its conversation is open or safe to resume.
        fs::remove_file(&path)?;
        fs::remove_dir(&dir)?;
        fs::write(&dir,b"synthetic invalid lock directory")?;
        assert_eq!(scan(&f.roots,&f.project,&["codex".into()])?.rows[0].availability,Availability::Unverified);
        assert!(validate_in(&f.roots,&key,&f.project).unwrap_err().to_string().contains("Could not verify"));
        assert_eq!(fs::read(dir)?,b"synthetic invalid lock directory");
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn claude_pid_without_matching_creation_time_does_not_prove_an_active_chat() -> Result<()> {
        let f=Fixture::new()?;
        let key=f.log(Client::Claude,OLD,&f.project,10,"draft")?;
        let sessions=f.roots.claude.join("sessions");
        fs::create_dir(&sessions)?;
        let pid=std::process::id();
        let record=sessions.join(format!("{pid}.json"));
        fs::write(&record,json!({"pid":pid,"sessionId":OLD}).to_string())?;
        assert_eq!(scan(&f.roots,&f.project,&["claude".into()])?.rows[0].availability,Availability::Unverified);
        fs::write(&record,json!({"pid":pid,"sessionId":OLD,"procStart":"1"}).to_string())?;
        assert_eq!(scan(&f.roots,&f.project,&["claude".into()])?.rows[0].availability,Availability::Ready);
        validate_in(&f.roots,&key,&f.project)?;
        Ok(())
    }

    #[test]
    fn native_resume_args_contain_only_the_verified_id() -> Result<()> {
        for (client, command) in [(Client::Codex,"resume"),(Client::Claude,"--resume"),(Client::Agy,"--conversation")] {
            assert_eq!(client.id_args(OLD)?, [command,OLD]);
            assert!(client.id_args("--last").is_err());
            assert!(client.id_args(&format!("{OLD} --print")).is_err());
        }
        assert!(agy_workspace("file://remote.example/project").is_none());
        Ok(())
    }
}
