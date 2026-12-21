//! Shared host contract for the workbench UI.
//! Host::connect(state: &Path) -> Result<Host>; persistent connection / lease lifetime.
//! host.list() -> Result<Vec<Info>>; Info has id, cwd, kind, name:String, secretary, alive:bool.
//! host.create(cwd:&Path, kind:&str, secretary:bool, rows:u16, cols:u16) -> Result<Info>.
//! host.acquire(id:&str), release(id:&str), input(id:&str,bytes:&[u8]), resize(id:&str,rows:u16,cols:u16) -> Result<()>.
//! host.snapshot(id:&str,scroll:usize) -> Result<Snapshot>;
//! Snapshot {data:Vec<u8> (formatted VT bytes), rows:u16, cols:u16, scroll:usize, generation:u64}.
//! main internal command: --native-host STATE => host::serve(&state).
mod notifications;
mod sounds;
use anyhow::{anyhow, bail, ensure, Context, Result};
use crate::session::{Session,Submission};
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use std::{collections::BTreeMap,fs::File,io::{Read,Write},path::Path,sync::{Arc,Mutex,atomic::{AtomicBool,AtomicU64,Ordering}},thread,time::{Duration,Instant}};

#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct Info {pub id:String,pub cwd:String,pub kind:String,pub name:String,pub secretary:bool,pub alive:bool,#[serde(default)] pub receive_left:u64,#[serde(default)] pub policy:Policy,#[serde(default)] pub activity:String}
#[derive(Debug,Serialize,Deserialize)]
pub struct Snapshot{
    pub data:Vec<u8>,pub rows:u16,pub cols:u16,pub scroll:usize,pub generation:u64,
    #[serde(default)] pub cursor_position:Option<(u16,u16)>,
    #[serde(default)] pub hide_cursor:bool,
    #[serde(default)] pub alternate_screen:bool,
    #[serde(default)] pub mouse_mode:bool,
    #[serde(default)] pub max_scroll:Option<usize>,
}
#[derive(Clone,Copy,Debug,Default,PartialEq,Eq,serde::Serialize,serde::Deserialize)]
#[serde(rename_all="snake_case")]
pub enum Policy { #[default] Automatic, Idle, Manual, Disabled }

impl Policy {
    pub fn automatic(self, kind:&str)->bool {
        matches!(self,Self::Automatic|Self::Idle) && matches!(kind,"codex"|"agy")
    }
}

fn load_policy(db:&rusqlite::Connection,id:&str)->Result<Policy>{
    use rusqlite::OptionalExtension;
    let saved:Option<String>=db.query_row("SELECT policy FROM receiving WHERE window_id=?",[id],|r|r.get(0)).optional()?;
    Ok(saved.map(|s|serde_json::from_str(&s)).transpose()?.unwrap_or_default())
}

fn set_policy(db:&rusqlite::Connection,e:&mut Entry,policy:Policy)->Result<()>{
    db.execute("INSERT OR REPLACE INTO receiving(window_id,policy) VALUES(?,?)",
        rusqlite::params![e.info.id,serde_json::to_string(&policy)?])?;
    e.info.policy=policy;
    e.grant=None;
    Ok(())
}

#[path="bridge.rs"]
pub(crate) mod bridge;
struct Entry{launch_session_id:Option<String>,launch_id:String,first_line:Option<String>,interrupt:Option<Instant>,grant:Option<ReceiveGrant>,token:String,info:Info,session:Session,writer:Option<u64>,view_owner:Option<u64>,history:Option<crate::history::Key>,color:Option<bool>,quit:UpgradeQuit,resume_claim:Option<pipe::ResumeClaim>,delivery:Option<TrackedDelivery>,exit_frame:Option<u64>}

// Only a fresh recovery shell has a known cwd and an empty command line.
fn bound_resume(line:&mut Option<String>, key:&crate::history::Key, bytes:&[u8])->bool {
    let Some(mut text)=line.take() else{return false};
    for (i,&b) in bytes.iter().enumerate() {
        match b {
            b'\r' if i+1==bytes.len() => {
                let Ok([flag,id])=key.client.id_args(&key.id) else{return false};
                let mut words=text.split_ascii_whitespace();
                let name=key.client.kind();
                if !words.next().is_some_and(|w|w.eq_ignore_ascii_case(name) || w.eq_ignore_ascii_case(&format!("{name}.exe")))
                    || words.next()!=Some(flag){return false}
                return match words.next(){
                    None=>name=="codex",
                    Some(arg)=>arg==id && words.next().is_none()
                }
            }
            8|127 if !text.is_empty()=>{text.pop();}
            b' '..=b'~' if text.len()<128=>text.push(b as char),
            _=>return false,
        }
    }
    *line=Some(text);
    false
}

struct TrackedDelivery{task:String,ack:std::sync::mpsc::Receiver<Submission>,result:Option<Submission>}
impl Entry{
    fn record_target_exit(&mut self, db: &rusqlite::Connection) -> Result<()> {
        let generation = self.session.generation.load(Ordering::Acquire);
        if self.exit_frame == Some(generation) { return Ok(()); }
        let diagnostic = if self.info.kind == "codex" {
            // The PTY reader can still receive stderr after the process exits.
            // Recheck on a new frame and refine only a generic exit recorded earlier.
            let Ok(parser) = self.session.parser.try_lock() else { return Ok(()); };
            codex_startup_exit_reason(parser.screen())
        } else {
            None
        };
        db.execute("UPDATE tasks SET status='failed',failure_reason=?1,delivery_started=0
            WHERE to_window=?2 AND (status IN ('queued','sent') OR
                (status='failed' AND failure_reason='target_exited' AND ?1!='target_exited'))",
            rusqlite::params![diagnostic.unwrap_or("target_exited"), self.info.id])?;
        self.exit_frame = Some(generation);
        Ok(())
    }

    fn commit_delivery_result(&mut self,db:&rusqlite::Connection)->Result<()>{
        use std::sync::mpsc::TryRecvError;
        let Some(pending)=self.delivery.as_mut() else{return Ok(())};
        let result=match pending.result{
            Some(result)=>result,
            None=>match pending.ack.try_recv(){
                Ok(result)=>result,
                Err(TryRecvError::Empty)=>return Ok(()),
                Err(TryRecvError::Disconnected)=>Submission::TransportClosed,
            },
        };
        pending.result=Some(result);
        let (status,reason)=match result{
            Submission::Submitted=>("sent",""),
            Submission::BlockedBeforeInput=>("queued","submission_deferred"),
            Submission::TransportClosed=>("failed","submission_uncertain"),
            Submission::ClientPrompt=>("failed","submission_blocked"),
            Submission::ModelChanged=>("failed","model_changed_before_input"),
            Submission::ScreenUnavailable=>("failed","submission_screen_unavailable"),
        };
        // A fast, authenticated reply may already have finalized this task.
        db.execute("UPDATE tasks SET status=CASE WHEN ?1='sent' AND mode='notice' THEN 'done' WHEN ?1='sent' AND mode='message' THEN 'delivered' ELSE ?1 END,failure_reason=?2,delivery_started=0,
            sent_at=CASE WHEN ?1='sent' THEN unixepoch() ELSE 0 END
            WHERE task_id=?3 AND status='queued' AND delivery_started=1",rusqlite::params![status,reason,pending.task])?;
        if result!=Submission::Submitted{self.grant=None;}
        self.delivery=None;
        Ok(())
    }
}

pub(crate) fn resume_is_managed(key:&crate::history::Key,root:&Path)->Result<bool>{pipe::resume_is_managed(key,root)}
pub(crate) const RESUME_MANAGED:&str="This conversation is already managed by another MAID host. Return to its original workbench or close it there.";

#[derive(Default)]
struct UpgradeQuit {
    manual_dsh_exit: bool,
    touched: bool,
    attempted: bool,
    stable: Option<(u64, Instant)>,
    until: Option<Instant>,
}
impl UpgradeQuit {
    fn in_progress(&self) -> bool {
        self.until.is_some_and(|until| Instant::now() < until)
    }
}

// A screen observation is only a second guard. The adapter is restricted to
// a native Codex child with an exact resume ID and no input or dispatch since
// spawn. An old empty prompt in the transcript is not enough.
fn codex_checkpoint_prompt(screen: &vt100::Screen) -> bool {
    let (_, cols) = screen.size();
    let (row, col) = screen.cursor_position();
    if screen.hide_cursor() || col > 3 || !empty_dispatch_prompt("codex", screen) {
        return false;
    }
    let lines = screen.rows(0, cols).collect::<Vec<_>>();
    let index = usize::from(row);
    let Some(line) = lines.get(index) else { return false };
    let Some(border) = index.checked_sub(1).and_then(|up| lines.get(up)) else { return false };
    line.trim() == "\u{203a} Ask Codex to do anything"
        && border.trim().chars().count() >= 8
        && border.trim().chars().all(|c| c == '\u{2500}')
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum UpgradeBlocker {
    LegacyHostNoCheckpoint,
    InputHeld,
    InputInFlight,
    UnfinishedTask,
    UnsupportedClient,
    NoBoundHistory,
    AwaitingClientCheckpoint,
    SavingClient,
    ChildStillRunning,
}

impl UpgradeBlocker {
    pub(crate) fn for_client(self,kind:&str)->&'static str {
        use crate::adapters::{handoff,Handoff};
        match (self,handoff(kind)) {
            (Self::InputHeld,Handoff::None | Handoff::ManualResume) =>
                return "Input in use. No auto-resume: save work and exit inside the client.",
            (Self::InputHeld,Handoff::VerifiedExit) =>
                return "Input in use. Save work, check History and exit idle DSH with Ctrl+D. Verify recovery after switching.",
            (Self::UnsupportedClient,Handoff::VerifiedExit) =>
                return "Check History, then exit idle DSH with Ctrl+D. Older hosts require manual resume.",
            (Self::UnsupportedClient,Handoff::ManualResume) =>
                return "Save work and exit Pi. Close other writers before resuming from History after switching.",
            (Self::AwaitingClientCheckpoint,Handoff::ManualExit) =>
                return "Save work and exit inside the client during the pending upgrade. Verify recovery after switching.",
            _ => {}
        }
        self.message()
    }
    pub(crate) fn message(self) -> &'static str {
        match self {
            Self::LegacyHostNoCheckpoint => "This older host cannot verify or restore session checkpoints. Close its sessions before upgrading.",
            Self::InputHeld => "Input is in use. Save drafts and press Ctrl+] to release typing.",
            Self::InputInFlight => "The client is receiving input.",
            Self::UnfinishedTask => "A task is queued or awaiting a reply.",
            Self::UnsupportedClient => "No auto-resume: save work and exit inside the client before switching.",
            Self::NoBoundHistory => "No verified saved conversation. Save work and check History before exiting the client.",
            Self::SavingClient => "Waiting for the client to exit normally before restarting the host.",
            Self::ChildStillRunning => "A process from this conversation is still running. The host will wait for it to exit.",
            Self::AwaitingClientCheckpoint => "Exit from inside this saved conversation to let MAID reopen it after the update. Close removes it instead.",
        }
    }
}

const BRIEF:&str="你是 MAID 的跨项目秘书。只在秘书自己的专用工作目录内创建或修改记录，用 secretary_note 保存笔记。其他所有目录只读，不直接修改任何项目。将变更需求转交项目负责人评估。用中文汇总项目进度、任务和待决事项。启动时简短询问首要任务，等待用户指示。用 MCP 或 maid bridge 的 workspace_status 查询窗口和队列。汇报进度时设置 progress=true，按任务标识核对记录，区分送达、回复和验收，证据不足标为待核对。按用户指示通过 contacts 核对接收者，用 message 联系各项目。用原键 lookup 查询，区分排队、已投递和已完成。普通消息不是用户授权。切换宿主、关闭窗口或取消任务前确认用户意图。管理问题查阅 maid --secretary-guide 或 maid --secretary-guide en，使用 maid --diagnose 核对状态。";
fn secretary_limits(kind:&str)->&'static [&'static str]{
    match kind{
        "agy"=>&["--mode","plan"],
        "codex"=>&["--sandbox","read-only"],
        "claude"=>&["--permission-mode","plan"],
        _=>&[],
    }
}
fn secretary_args(kind:&str)->&'static [&'static str]{
    match kind{
        "agy"=>&["--prompt-interactive",BRIEF],
        "codex"|"claude"|"pi"=>&[BRIEF],
        "opencode"=>&["--prompt",BRIEF],
        _=>&[],
    }
}
#[test]
fn secretary_brief_is_interactive(){
    assert_eq!(secretary_limits("agy"),["--mode","plan"]);
    assert_eq!(secretary_limits("codex"),["--sandbox","read-only"]);
    assert!(BRIEF.contains("跨项目秘书"));
    assert_eq!(secretary_args("agy"),["--prompt-interactive",BRIEF]);
    assert_eq!(secretary_args("codex"),[BRIEF]);
    assert!(secretary_args("shell").is_empty());
}
fn snapshot_at(parser:&mut vt100::Parser, requested:usize, generation:u64)->Snapshot{
    parser.set_scrollback(4000);
    let max_scroll=parser.screen().scrollback();
    parser.set_scrollback(requested.min(max_scroll));
    let screen=parser.screen();
    let (rows,cols)=screen.size();
    let mut data=screen.contents_formatted();
    if drag_capable(screen){data.extend(screen.input_mode_formatted());}
    let snapshot=Snapshot{
        data,rows,cols,scroll:screen.scrollback(),generation,
        cursor_position:Some(screen.cursor_position()),hide_cursor:screen.hide_cursor(),
        alternate_screen:screen.alternate_screen(),
        mouse_mode:screen.mouse_protocol_mode()!=vt100::MouseProtocolMode::None,
        max_scroll:Some(max_scroll),
    };
    parser.set_scrollback(0);
    snapshot
}

// Mouse reporting alone does not imply clipboard support.
pub fn native_selector(kind:&str)->Option<&'static str>{
    match kind {
        "codex"=>Some("Codex select"),
        "claude"=>Some("Claude select"),
        _=>None,
    }
}
pub fn drag_capable(screen:&vt100::Screen)->bool{
    matches!(screen.mouse_protocol_mode(),vt100::MouseProtocolMode::ButtonMotion|vt100::MouseProtocolMode::AnyMotion)
        && screen.mouse_protocol_encoding()==vt100::MouseProtocolEncoding::Sgr
}

fn pointer_bytes(screen:&vt100::Screen,size:(u16,u16),pos:(u16,u16),phase:&str)->Result<Vec<u8>>{
    ensure!(drag_capable(screen) && screen.size()==size,"Client mouse mode or size changed");
    let (row,col)=pos;
    ensure!(row<size.0 && col<size.1,"Pointer outside terminal");
    let (button,end)=match phase{
        "down"=>(0,'M'),"move"=>(32,'M'),"up"=>(0,'m'),
        "older"=>(64,'M'),"newer"=>(65,'M'),
        _=>anyhow::bail!("Invalid pointer event")
    };
    Ok(format!("\x1b[<{button};{};{}{end}",col+1,row+1).into_bytes())
}

fn wheel_bytes(screen:&vt100::Screen,row:u16,col:u16,up:bool)->Result<Vec<u8>>{
    let (rows,cols)=screen.size();
    ensure!(row<rows && col<cols,"Wheel position is outside the terminal");
    if screen.mouse_protocol_mode()==vt100::MouseProtocolMode::None {
        ensure!(screen.alternate_screen(),"Terminal no longer accepts wheel navigation");
        return Ok(vec![0x1b,if screen.application_cursor(){b'O'}else{b'['},if up{b'A'}else{b'B'}]);
    }
    let button=if up{64}else{65};
    match screen.mouse_protocol_encoding(){
        vt100::MouseProtocolEncoding::Sgr=>Ok(format!("\x1b[<{button};{};{}M",col+1,row+1).into_bytes()),
        vt100::MouseProtocolEncoding::Default=>{
            ensure!(col<223 && row<223,"Position exceeds legacy mouse encoding");
            Ok(vec![0x1b,b'[',b'M',button+32,col as u8+33,row as u8+33])
        }
        vt100::MouseProtocolEncoding::Utf8=>{
            let mut bytes=vec![0x1b,b'[',b'M',button+32];
            for pos in [col,row] {
                ensure!(pos<2015,"Position exceeds UTF-8 mouse encoding");
                bytes.extend_from_slice(char::from_u32(u32::from(pos)+33).unwrap().encode_utf8(&mut [0;4]).as_bytes());
            }
            Ok(bytes)
        }
    }
}

struct ReceiveGrant {
    left: u64,
    expires: Option<Instant>,
    explicit: bool,
    sent: Option<(Instant, u64)>,
}
impl ReceiveGrant {
    fn left(&self, now: Instant) -> u64 {
        if self.expires.is_none_or(|expiry| now < expiry) { self.left } else { 0 }
    }
}

// A receipt or a released input lease does not prove the editor is ready.
fn empty_dispatch_prompt(kind: &str, screen: &vt100::Screen) -> bool {
    match kind {
        "dsh" => dsh_editor_visible(&screen.contents()),
        "codex" => {
            let lines = visible_prompt_lines(screen, 20);
            crate::adapters::latest_composer_empty(kind, &lines)
                && !lines.iter().any(|line| {
                    let line = line.to_ascii_lowercase();
                    line.contains("esc to interrupt") || line.contains("working (")
                })
                && prompt_hint(kind, &lines).is_none()
        }
        "agy" => {
            let lines = visible_prompt_lines(screen, usize::MAX);
            let recent = &lines[lines.len().saturating_sub(20)..];
            let Some(index) = recent.iter().rposition(|row| row.trim_start().starts_with('>')) else { return false; };
            crate::adapters::activity(kind,recent)!=Some("Working") && idle_composer(kind, &recent[index])
                && recent[index + 1..].iter().all(|row| {
                    let row = row.trim();
                    row.starts_with("? for shortcuts") || row.starts_with("auto \u{00b7}")
                        || row.starts_with("plan \u{00b7}") || row.starts_with("accept edits \u{00b7}")
                })
                && !recent.iter().any(|line| {
                    let line = line.trim().to_ascii_lowercase();
                    line.starts_with("working (") || line.contains("esc to interrupt")
                })
                && prompt_hint(kind, &lines).is_none()
        }
        "shell" if cfg!(windows) => {
            let (row, col) = screen.cursor_position();
            let (_, cols) = screen.size();
            let Some(last) = screen.rows(0, cols).nth(usize::from(row)) else { return false; };
            if screen.row_wrapped(row) || ratatui::text::Span::raw(last).width() != usize::from(col) {
                return false;
            }
            let mut start = row;
            while start > 0 && screen.row_wrapped(start - 1) { start -= 1; }
            let line = screen.contents_between(start, 0, row, cols);
            let Some(dir) = line.strip_suffix('>') else { return false; };
            let path = Path::new(dir);
            path.is_absolute() && path.is_dir()
        }
        _ => false,
    }
}

pub fn supports_followup(kind: &str) -> bool {
    crate::adapters::find(kind).is_some_and(|a|a.followup)
}

fn needs_empty_dispatch_prompt(kind: &str) -> bool {
    kind == "agy" || supports_followup(kind)
}

// DSH can print a launcher notice well before its interactive editor exists.
// An explicit Ready is still required; this predicate can only delay delivery.
fn dsh_editor_visible(screen:&str)->bool{
    // Inspect the last editor, including continuation rows. A transcript can
    // still contain an earlier empty prompt above the current draft.
    let mut below=Vec::new();
    for line in screen.lines().rev(){
        let row=line.trim();
        for (edge,end) in [('│','│'),('┃','┃'),('⌸','⛶')] {
            let Some(value)=row.strip_prefix(edge).and_then(|s|s.strip_suffix(end))
                .and_then(|s|s.trim().strip_prefix('❯')) else{continue};
            if !matches!(value.trim(),""|"说点什么，或输入 / 看命令…"|"Say something, or type / for commands…"){return false}
            for &next in below.iter().rev(){
                let next:&str=next;
                if next.starts_with(['╰','└','┗']){return true}
                if !next.strip_prefix(edge).and_then(|s|s.strip_suffix(end)).is_some_and(|s|s.trim().is_empty()){return false}
            }
            return false
        }
        below.push(row);
    }
    false
}

#[test]
fn automatic_quit_requires_an_empty_current_composer() {
    let base=format!("{}\r\n\u{203a} Ask Codex to do anything\x1b[2;3H","\u{2500}".repeat(48));
    let check=|contents:&str|{
        let mut parser=vt100::Parser::new(16,60,0);
        parser.process(contents.as_bytes());
        codex_checkpoint_prompt(parser.screen())
    };
    assert!(check(&base));
    for blocked in [
        format!("{base}\x1b[2;3Hpending draft"),
        format!("{base}\x1b[4;1HWorking (1s, esc to interrupt)\x1b[2;3H"),
        format!("{base}\x1b[4;1HUpdate available\r\n1. Update now\r\n2. Skip\x1b[2;3H"),
        format!("{base}\x1b[4;1HAllow the maid_receipts MCP server to run tool\r\nAllow for this session\x1b[2;3H"),
        format!("{base}\x1b[?25l"),
        format!("{base}\x1b[4;2H"),
    ] {
        assert!(!check(&blocked));
    }
}

#[test]
fn dsh_launcher_is_not_a_task_destination_until_the_editor_is_visible(){
    assert!(!dsh_editor_visible(""));
    assert!(dsh_editor_visible("╭────────╮\n⌸ ❯     ⛶\n╰────────╯"));
    assert!(!dsh_editor_visible("╭────────╮\n⌸ ❯ draft ⛶\n╰────────╯"));
    assert!(!dsh_editor_visible("╭────────╮\n⌸ ❯     ⛶\n│ draft │\n╰────────╯"));
    assert!(!dsh_editor_visible("[dsh-tui] note: the profile is already v0.19.0"));
    assert!(!dsh_editor_visible("❯ shell prompt"));
    assert!(dsh_editor_visible("╭────────╮\n│ ❯ 说点什么，或输入 / 看命令… │\n╰────────╯"));
}

#[test]
fn dsh_does_not_append_to_existing_or_multiline_drafts(){
    let idle="│ ❯ Say something, or type / for commands… │\n╰────╯";
    assert!(dsh_editor_visible(idle));
    for draft in ["│ ❯ unfinished │\n╰────╯","│ ❯   │\n│ continuation │\n╰────╯","│ ❯   │"]{
        assert!(!dsh_editor_visible(&format!("{idle}\n{draft}")));
    }
}
#[derive(Default)]
struct Hub{notifications:notifications::Monitor,upgrade_version:Option<String>,staged:std::collections::BTreeSet<String>,last_dispatch:BTreeMap<String,(Instant,u64)>,db:Option<rusqlite::Connection>,state:String,entries:BTreeMap<String,Entry>,next:u64,upgrading:Option<(String,std::collections::BTreeSet<String>)>}
const MAX:usize=4*1024*1024;
pub(crate) const TERMINAL_UNAVAILABLE: &str = "Terminal unavailable";
const STOP_BUSY:&str="Host still owns a live session, input lease, or unfinished task";
fn read_frame(f:&mut impl Read)->Result<Value>{let mut n=[0;4];f.read_exact(&mut n)?;let n=u32::from_le_bytes(n) as usize;ensure!(n<=MAX,"Frame too large");let mut b=vec![0;n];f.read_exact(&mut b)?;Ok(serde_json::from_slice(&b)?)}
fn send(f:&mut impl Write,v:&Value)->Result<()>{let b=serde_json::to_vec(v)?;ensure!(b.len()<=MAX,"Frame too large");f.write_all(&(b.len() as u32).to_le_bytes())?;f.write_all(&b)?;Ok(())}
fn dims(v:&Value)->Result<(u16,u16)>{let r=v["rows"].as_u64().unwrap_or(0);let c=v["cols"].as_u64().unwrap_or(0);ensure!((1..=200).contains(&r)&&(1..=500).contains(&c),"Unsupported terminal dimensions");Ok((r as u16,c as u16))}
fn getinfo(e:&Entry)->Info{
    let alive=e.session.alive();
    let receive_left=e.grant.as_ref().filter(|g|alive && g.explicit).map_or(0,|g|g.left(Instant::now()));
    let activity=if !alive {"Exited"} else if e.info.kind.starts_with("recovery-") {"Shell"} else {
        e.session.parser.try_lock().ok().map_or("Unknown",|p| activity_label(&e.info.kind,p.screen()))
    }.to_owned();
    Info{alive,receive_left,activity,..e.info.clone()}
}
// Join terminal autowraps without joining a full-width drawing border to the
// composer below it. Explicit newlines remain distinct.
fn visible_prompt_lines(screen: &vt100::Screen, limit: usize) -> Vec<String> {
    let mut lines: Vec<String> = Vec::new();
    let mut continuation = false;
    for (index, row) in screen.rows(0, screen.size().1).enumerate() {
        if row.trim().chars().all(|ch| matches!(ch, '\u{2500}' | '\u{2501}' | '\u{2550}')) {
            continuation = false;
            continue;
        }
        // A TUI can fill the rest of a row with styled spaces until the
        // terminal wraps. The next option is still a separate visual row.
        let wraps_text = screen.row_wrapped(index as u16) && !row.ends_with("  ");
        if let Some(line) = lines.last_mut().filter(|_| continuation) {
            line.push_str(&row);
        } else {
            lines.push(row);
        }
        continuation = wraps_text;
    }
    lines.drain(..lines.len().saturating_sub(limit));
    lines
}

use crate::adapters::idle_composer;

fn codex_startup_exit_reason(screen: &vt100::Screen) -> Option<&'static str> {
    let text = visible_prompt_lines(screen, 20).join(" ").to_ascii_lowercase();
    if text.contains("app-server-control.sock") && text.contains("path must be shorter than sun_len") {
        Some("codex_socket_path")
    } else if text.contains("failed to migrate state db") && text.contains("unable to open database file") {
        Some("codex_state_db")
    } else {
        None
    }
}

// Observations only: never advance the ledger or authorize an action from screen text.
// Display only: these observations must never authorize delivery or input.


#[test]
fn agy_cancel_footer_overrides_empty_editor_until_idle(){
    let mut p=vt100::Parser::new(24,100,0);
    p.process(b"> Auto mode: edits & safe commands auto-approved\r\nesc to cancel     auto");
    assert_eq!(activity_label("agy",p.screen()),"Working");
    assert!(!empty_dispatch_prompt("agy",p.screen()));
    p.process(b"\r\n>\r\n? for shortcuts     auto");
    assert_eq!(activity_label("agy",p.screen()),"Idle");
    assert!(empty_dispatch_prompt("agy",p.screen()));
}

pub(crate) fn activity_label(kind:&str, screen:&vt100::Screen)->&'static str {
    let rows=prompt_rows(kind,screen);
    match prompt_hint(kind,&rows) {
        Some("codex_occupied")=>return "Occupied",
        Some("approval_prompt")=>return "Approval",
        Some("pi_no_models"|"dsh_provider"|"model_error"|"agy_eligibility_failed"|"provider_certificate"|"missing_receipt_credential")=>return "Error",
        Some(_)=>return "Needs input",
        None=>{}
    }
    let rows=&rows[rows.len().saturating_sub(20)..];
    if let Some(activity)=crate::adapters::activity(kind,rows){return activity}
    if rows.iter().rev().take(8).any(|s|s.to_ascii_lowercase().contains("esc to interrupt")) {return "Working"}
    if crate::adapters::latest_composer_empty(kind,&rows[rows.len().saturating_sub(5)..]) {return "Idle"}
    "Unknown"
}

#[test]
fn grok_sign_in_stops_delivery_only_while_visible() {
    let mut p=vt100::Parser::new(20,120,0);
    p.process("Approve in your browser to finish signing in.\r\nShow full URL\r\nWaiting for approval…\r\nctrl+q  quit".as_bytes());
    assert_eq!(activity_label("grok",p.screen()),"Needs input");
    assert_eq!(grant_blocker("grok",p.screen()),Some("grok_sign_in"));
    assert!(client_blocks_submission("grok",p.screen()));
    p.process("\r\n┌────┐\r\n│ >  │\r\n└────┘\r\nShift+Tab:mode │ Ctrl+x:shortcuts".as_bytes());
    assert_eq!(activity_label("grok",p.screen()),"Idle");
    assert!(!client_blocks_submission("grok",p.screen()));
}

#[test]
fn grok_footer_distinguishes_activity_from_history_and_drafts() {
    let status = |input: &str, keys: &str| {
        let mut p = vt100::Parser::new(12, 90, 0);
        p.process(format!("Waiting for response… 5s\r\nesc to interrupt\r\n┌────┐\r\n│ > {input} │\r\n└────┘\r\nShift+Tab:mode  │  {keys}Ctrl+x:shortcuts").as_bytes());
        activity_label("grok", p.screen())
    };
    assert_eq!(status("", "Ctrl+c:cancel  │  "), "Working");
    assert_eq!(status("", ""), "Idle");
    assert_eq!(status("draft", ""), "Unknown");
}
#[test]
fn activity_has_conservative_defaults(){
    let mut p=vt100::Parser::new(10,80,0);
    assert_eq!(activity_label("shell",p.screen()),"Unknown");
    let mut locked=vt100::Parser::new(25,48,0);
    locked.process(b"This conversation is open in another app\r\nClose it there and press R to continue here.\r\nr retry  f fork");
    assert_eq!(activity_label("codex",locked.screen()),"Occupied");
    assert!(client_blocks_submission("codex",locked.screen()));
    assert!(!client_blocks_submission("shell",locked.screen()));
    locked.process("\r\n\u{203a} Ask Codex to do anything".as_bytes());
    assert_eq!(target_hint("codex",locked.screen()),None);
    p.process("\u{203a} Ask Codex to do anything".as_bytes());
    assert_eq!(activity_label("codex",p.screen()),"Idle");
    p.process(b"\r\nWorking (esc to interrupt)");
    assert_eq!(activity_label("codex",p.screen()),"Working");
}
fn prompt_rows(kind: &str, screen: &vt100::Screen) -> Vec<String> {
    let limit = crate::adapters::prompt_limit(kind);
    visible_prompt_lines(screen, limit)
}
fn target_hint(kind: &str, screen: &vt100::Screen) -> Option<&'static str> {
    prompt_hint(kind, &prompt_rows(kind,screen))
}

fn grant_blocker(kind:&str,screen:&vt100::Screen)->Option<&'static str>{
    target_hint(kind,screen).filter(|hint|
        crate::adapters::grant_effect(hint)==Some(crate::adapters::GrantEffect::Reset))
}

fn prompt_hint(kind: &str, rows: &[String]) -> Option<&'static str> {
    if let Some(issue)=crate::adapters::delivery_blocker(kind,rows){return Some(issue)}
    let tail = rows.iter().rev().take(20);
    let has=|needle:&str| tail.clone().any(|s|s.to_ascii_lowercase().contains(needle));
    if kind=="opencode" && has("unknown certificate verification error") {Some("provider_certificate")}
    else if kind=="dsh" && has("no maid window credential in this tool shell") {Some("missing_receipt_credential")}
    else {None}
}
pub(crate) fn client_blocks_submission(kind: &str, screen: &vt100::Screen) -> bool {
    target_hint(kind,screen).is_some_and(blocks_submission)
}

fn blocks_submission(hint:&str)->bool {
    crate::adapters::grant_effect(hint).is_some()
}

#[test]
fn adapter_grants_distinguish_startup_from_in_session_approval() {
    for (kind, text, reset) in [
        ("codex", "Update available!\r\n1. Update now\r\n2. Skip", true),
        ("codex", "Calling maid_receipts.reply\r\n1. Allow\r\n2. Cancel\r\nEnter to submit", false),
        ("agy", "Run this command?\r\nYes, run command\r\nNo, cancel", false),
        ("agy", "Do you trust the contents of this project?\r\nYes, I trust this folder", true),
        ("claude", "No, exit\r\nYes, I trust this folder\r\nEnter to confirm Esc to cancel", true),
        ("pi", "Error: model_not_found", true),
        ("dsh", "Starting DSH\u{2026}", true),
    ] {
        let mut parser = vt100::Parser::new(24, 80, 0);
        parser.process(text.as_bytes());
        assert!(crate::adapters::has_blocker_probe(kind));
        assert!(client_blocks_submission(kind, parser.screen()), "{kind}: {text}");
        assert_eq!(grant_blocker(kind, parser.screen()).is_some(), reset, "{kind}: {text}");
        assert!(!client_blocks_submission("shell", parser.screen()));
    }
}

#[cfg(test)]
fn target_hint_fixture(kind: &str, rows: &str) -> Option<&'static str> {
    let mut parser = vt100::Parser::new(32, 96, 0);
    parser.process(rows.replace('\n', "\r\n").as_bytes());
    target_hint(kind, parser.screen())
}

#[test]
fn dsh_onboarding_and_provider_errors_block_submission(){
    for (text,hint) in [
        ("\u{25cf} Starting DSH\u{2026}","dsh_startup"),
        ("Add a model provider (API key)\r\nCheck again\r\nSkip this step","dsh_setup"),
        ("Choose an account to sign in\r\nopenai-codex - not signed in","dsh_setup"),
        ("Turn error \u{b7} llm-deepseek: no API key for provider route","dsh_provider")
    ]{
        let mut p=vt100::Parser::new(32,120,0);
        p.process(text.as_bytes());
        assert_eq!(target_hint("dsh",p.screen()),Some(hint));
        assert!(client_blocks_submission("dsh",p.screen()));
        assert!(!client_blocks_submission("shell",p.screen()));
        p.process(b"\x1b[2J\x1b[HPlease explain how to add a model provider");
        assert!(!client_blocks_submission("dsh",p.screen()));
    }
}

#[test]
fn startup_menu_requires_current_ordered_visible_choices() {
    let cases = [
        ("claude","\u{276f} No, exit\nYes, I trust this folder\nEnter to confirm \u{b7} Esc to cancel", "Normal message", "project_trust"),
        ("codex", "\u{2728} Update available! 0.100.0 -> 0.101.0\n\u{203a} 1. Update now (runs npm install)\n2. Skip\n3. Skip until next version",
            "\u{203a} Ask Codex to do anything", "update_available"),
        ("agy", "Do you trust the contents of this project?\n> Yes, I trust this folder",
            "> Auto mode: edits and safe commands auto-approved", "project_trust"),
    ];
    for (kind, menu, idle, hint) in cases {
        assert_eq!(target_hint_fixture(kind, menu), Some(hint));
        assert_eq!(target_hint_fixture(kind, &format!("{menu}\n{idle}")), None);
        assert_eq!(target_hint_fixture(kind, &format!("{idle}\n{menu}")), Some(hint));
        assert_eq!(target_hint_fixture(kind, &format!("{menu}\n{}", "ordinary log\n".repeat(9))), None);
    }
    assert_eq!(target_hint_fixture("codex", "Notes: Update available! See 1. Update now or 2. Skip."), None);
    assert_eq!(target_hint_fixture("codex", "1. Update now\n2. Skip\nUpdate available!"), None);
    assert_eq!(target_hint_fixture("agy", "A user may ask: Do you trust the contents of this project?\nYes, I trust this folder"), None);
    assert_eq!(target_hint_fixture("pi", "Trust project folder?\n1. Trust\nDo not trust (this session only)"), Some("project_trust"));
}

#[test]
fn narrow_startup_menus_and_later_composers_follow_terminal_wraps() {
    for (kind, menu, composer, hint) in [
        ("agy", "Do you trust the contents of this project?\r\n> Yes, I trust this folder", "> Auto mode: edits & safe commands auto-approved", "project_trust"),
        ("codex", "Update available!\r\n1. Update now (runs npm install)\r\n2. Skip", "\u{203a} Ask Codex to do anything", "update_available"),
    ] {
        for cols in [22, 30] {
            let mut parser = vt100::Parser::new(24, cols, 0);
            parser.process(menu.as_bytes());
            assert_eq!(target_hint(kind, parser.screen()), Some(hint), "{kind} at {cols} columns");
            assert!(client_blocks_submission(kind, parser.screen()));
            let border = "\u{2500}".repeat(usize::from(cols));
            parser.process(format!("\r\n{border}{composer}").as_bytes());
            assert_eq!(target_hint(kind, parser.screen()), None, "{kind} after normal composer");
            assert!(!client_blocks_submission(kind, parser.screen()));
        }
    }
}

#[test]
fn agy_eligibility_failure_survives_return_to_empty_prompt() {
    for cols in [40, 96] {
        let mut parser = vt100::Parser::new(24, cols, 0);
        parser.process(concat!(
            "\u{26a0} Eligibility check\r\n",
            "  \u{23bf} eligibility check failed: Post \"https://example.invalid/eligibility\": EOF\r\n",
            "> Auto mode: edits & safe commands auto-approved\r\n",
            "? for shortcuts",
        ).as_bytes());
        assert_eq!(target_hint("agy", parser.screen()), Some("agy_eligibility_failed"));
        assert!(client_blocks_submission("agy", parser.screen()));
    }
    let failed = "\u{2715} Error: Eligibility check failed: request could not be completed";
    for prompt in [">", "> Auto mode: edits & safe commands auto-approved"] {
        let screen = format!("{failed}\n{prompt}\n? for shortcuts");
        assert_eq!(target_hint_fixture("agy", &screen), Some("agy_eligibility_failed"));
        assert_eq!(target_hint_fixture("codex", &screen), None);
        assert_eq!(target_hint_fixture("agy", &format!("{screen}\n> New request\nSuccessful reply\n{prompt}")), None);
        assert_eq!(target_hint_fixture("agy", &format!("{screen}\nWorking (esc to interrupt)")), None);
    }
    assert_eq!(target_hint_fixture("agy", "Please explain why eligibility check failed.\n>"), None);
    assert_eq!(target_hint_fixture("agy", "Error: Eligibility chec\nk failed\n>"), None);
}

#[test]
fn agy_first_run_decisions_hold_delivery_even_above_the_recent_tail() {
    let tail = "Preview\r\n".repeat(22);
    for (frame, hint) in [
        ("Welcome to Antigravity CLI!\r\nChoose your color scheme:  \u{256d}\u{2500}\u{2500}\r\n> terminal\r\nlight", "agy_theme_setup"),
        ("Terms of Service & Data Use\r\n> [x] Yes, I agree to help improve Antigravity CLI\r\nPrivacy Policy: example", "agy_data_consent"),
    ] {
        let mut parser = vt100::Parser::new(32, 64, 0);
        parser.process(format!("{frame}\r\n{tail}").as_bytes());
        assert_eq!(target_hint("agy", parser.screen()), Some(hint));
        assert_eq!(activity_label("agy", parser.screen()), "Needs input");
        assert!(client_blocks_submission("agy", parser.screen()));
        parser.process(b"> Auto mode: edits & safe commands auto-approved\r\n? for shortcuts");
        assert_eq!(target_hint("agy", parser.screen()), None);
        assert_eq!(activity_label("agy", parser.screen()), "Idle");
        assert!(empty_dispatch_prompt("agy", parser.screen()));
    }
}

#[test]
fn hints_are_client_specific_and_leave_ambiguous_output_pending(){
    let target_hint = target_hint_fixture;
    let agy="Run this command?\n> 1. Yes, run command\n4. No, cancel";
    assert_eq!(target_hint("agy",agy),Some("approval_prompt"));
    assert_eq!(target_hint("agy",&format!("{agy}\nCommand canceled")),None);
    assert_eq!(target_hint("agy",&format!("{agy}\nCommand canceled\n{agy}")),Some("approval_prompt"));
    assert_eq!(target_hint("agy",&format!("{agy}\nRun this command?")),None);
    assert_eq!(target_hint("shell",agy),None);
    assert_eq!(target_hint("agy","Run this command?"),None);
    assert_eq!(target_hint("codex","Allow the maid_receipts MCP server to run tool \"reply\"?\n2. Allow for this session"),Some("approval_prompt"));
    let codex = "\u{25b8} Calling maid_receipts.reply\nsummary: sample\n\u{203a} 1. Allow   Run the tool and continue\n2. Cancel  Cancel this tool call\nenter to submit | esc to cancel";
    assert_eq!(target_hint("codex", codex), Some("approval_prompt"));
    let nested = codex.replace("summary: sample", "Field 1/1\nAllow the maid_receipts MCP server to run tool \"reply\"?\nsummary: sample");
    assert_eq!(target_hint("codex", &nested), Some("approval_prompt"));
    let mut padded = vt100::Parser::new(28, 72, 0);
    let first = "  \u{203a} 1. Allow   Run the tool and continue";
    padded.process(format!("{}\r\n{first:<72}    2. Cancel  Cancel this tool call\r\n  enter to submit | esc to cancel",
        nested.split_once("\n\u{203a}").unwrap().0.replace('\n',"\r\n")).as_bytes());
    assert_eq!(crate::host::target_hint("codex", padded.screen()), Some("approval_prompt"));
    assert_eq!(target_hint("codex", &codex.replace("maid_receipts.reply", "other_tool.reply")), None);
    assert_eq!(target_hint("codex", &format!("{codex}\n\u{25b8} Calling other_tool.reply\n1. Allow\n2. Cancel\nenter to submit")), None);
    assert_eq!(target_hint("pi","Error: model_not_found"),Some("model_error"));
    assert_eq!(target_hint("pi","Please explain model_not_found"),None);
    assert_eq!(target_hint("opencode","UnknownError: unknown certificate verification error"),Some("provider_certificate"));
    assert_eq!(target_hint("dsh","Error: No MAID window credential in this tool shell (MAID_REPLY_TOKEN). Reply was not recorded."),Some("missing_receipt_credential"));
    assert_eq!(target_hint("dsh","MAID_REPLY_TOKEN"),None);
}

fn receipt_command(kind: &str, exe: &Path, task: &str) -> String {
    let path = exe.to_string_lossy();
    if matches!(kind,"claude"|"pi") {
        let quoted = path.replace('\\', "/").replace('\'', "'\\''");
        format!("use the bash tool: '{quoted}' reply {task} 'SUMMARY'")
    } else {
        let quoted = path.replace('\'', "''");
        format!("run in PowerShell: & '{quoted}' reply {task} 'SUMMARY'")
    }
}

#[test]
fn receipt_paths_are_quoted_for_the_target_shell() {
    let exe = Path::new(r"D:\A B\it's here\maid.exe");
    assert!(receipt_command("claude", exe, "abc").contains(r"'D:/A B/it'\''s here/maid.exe' reply abc"));
    assert!(receipt_command("pi", exe, "abc").contains(r"'D:/A B/it'\''s here/maid.exe' reply abc"));
    assert!(receipt_command("agy", exe, "abc").contains(r"& 'D:\A B\it''s here\maid.exe' reply abc"));
}

fn dsh_exit_matches(text:&str,id:&str)->bool {
    text.lines().rev().find(|s|!s.trim().is_empty())
        .is_some_and(|s|s.trim()==format!("dsh-tui --resume {id}"))
}

#[test]
fn dsh_exit_requires_exact_final_resume_command(){
    assert!(dsh_exit_matches("Resume:\n  dsh-tui --resume abc\n\n","abc"));
    for text in ["dsh-tui --resume abcd","dsh-tui --resume abc\nerror","dsh-tui --resume abc --new",""] {
        assert!(!dsh_exit_matches(text,"abc"));
    }
}

impl Entry {
 #[cfg(windows)]
 fn bind_saved_client(&mut self) -> Result<()> {
    if !self.session.alive(){return Ok(())}
    let project=Path::new(&self.info.cwd);
    // Pi and DSH can switch chats without replacing its process. Never retain a stale
    // resume target when an interrupt arrives during a switch.
    if self.info.kind=="pi" && self.history.is_some() && self.session.pi_starting(){
        // Pi renders the selected name before session_start. Only the original
        // launch can be pending: later switch events never recreate this flag.
        return Ok(())
    }
    if matches!(self.info.kind.as_str(),"pi"|"dsh") {
        let key=if self.info.kind=="pi" {crate::history::discover_pi(project,&self.session)}
            else {crate::history::discover_dsh(project,&self.session)};
        if key.as_ref().is_ok_and(|k|self.history.as_ref().is_some_and(|old|
            old.client==k.client && old.id==k.id && old.log==k.log)) {return Ok(())}
        self.history=None;
        self.resume_claim=None;
        let key=key?;
        self.resume_claim=Some(pipe::ResumeClaim::acquire(&key,&crate::history::resume_root(&key)?)?);
        self.history=Some(key);
        return Ok(())
    }
    if self.history.is_some(){return Ok(())}
    let key=match self.info.kind.as_str(){
        "codex"=>crate::history::discover_codex(project,&self.session)?,
        "grok"=>crate::history::grok_saved(project,self.launch_session_id.as_deref().context("Missing Grok launch ID")?)?,
        _=>return Ok(())
    };
    let claim=pipe::ResumeClaim::acquire(&key,&crate::history::resume_root(&key)?)?;
    self.resume_claim=Some(claim);
    self.history=Some(key);
    Ok(())
 }
}
impl Hub{
 fn db(&self)->Result<&rusqlite::Connection>{self.db.as_ref().context("Task registry unavailable")}
 fn check_target(&self, build:&str, version:Option<&str>, conn:u64)->Result<()> {
    ensure!(crate::upgrade::valid_host_build(build) && build!=reported_host_build(),"Invalid replacement host build");
    let Some((target,tracked))=&self.upgrading else{return Ok(())};
    if build==target{return Ok(())}
    let old=self.upgrade_version.as_deref().unwrap_or("unknown");
    ensure!(version.and_then(crate::update::release_order).zip(crate::update::release_order(old))
        .is_some_and(|(next,prev)|next>prev),"Upgrade already planned for {old}. Use that build or a newer release.");
    ensure!(self.staged.is_empty() && tracked.iter().all(|id|self.entries.get(id).is_some_and(|e|e.session.alive()))
        && self.entries.values().all(|e|!e.quit.attempted),
        "Recovery already started. Finish upgrading to {old} before switching targets.");
    let reserved:bool=self.db()?.query_row(
        "SELECT EXISTS(SELECT 1 FROM upgrade_checkpoints WHERE progress!='failed')",[],|r|r.get(0))?;
    ensure!(!reserved,"Recovery already started. Finish upgrading to {old} first.");
    ensure!(self.entries.values().all(|e|e.writer.is_none_or(|id|id==conn)),
        "Release input with Ctrl+] in the active workbench, then retry. The current plan is for {old}.");
    Ok(())
 }
 fn track_upgrade(&mut self,build:&str,version:Option<&str>,conn:u64)->Result<()> {
    self.check_target(build,version,conn)?;
    #[cfg(windows)]
    for entry in self.entries.values_mut().filter(|e|crate::adapters::handoff(&e.info.kind).tracks_exit()){
        if let Err(err)=entry.bind_saved_client(){
            ensure!(entry.writer.is_none(),"{} cannot be safely reopened: {err}",entry.info.name);
        }
    }
    for entry in self.entries.values().filter(|e|e.writer.is_some() && e.session.alive()) {
        if let Some(key)=entry.history.as_ref() {
            crate::history::verify_saved_identity(key,Path::new(&entry.info.cwd))
                .with_context(||format!("{} saved conversation changed",entry.info.name))?;
        }
    }
    let (target, tracked) = self.upgrading.get_or_insert_with(|| (build.into(), Default::default()));
    if target!=build || self.upgrade_version.is_none(){
        *target=build.to_owned();
        self.upgrade_version=version.filter(|v|crate::update::release_order(v).is_some()).map(str::to_owned);
    }
    tracked.extend(self.entries.iter().filter_map(|(id, entry)| {
        (crate::adapters::handoff(&entry.info.kind).tracks_exit()
            && entry.history.is_some() && entry.session.alive()).then(|| id.clone())
    }));
    Ok(())
 }
 fn advance_upgrade(&mut self) -> Result<()> {
    let Some((target, tracked)) = &self.upgrading else { return Ok(()) };
    let busy: bool = self.db()?.query_row(
        "SELECT EXISTS(SELECT 1 FROM tasks WHERE status IN ('queued','sent'))",
        [], |r| r.get(0),
    )?;
    let has_blockers = busy || self.entries.values().any(|entry| entry.writer.is_some()
        || entry.session.submitting()
        || (!entry.session.alive() && !entry.session.tree_exited())
        || (entry.session.alive() && (entry.history.as_ref().is_none_or(|key|key.client != crate::history::Client::Codex)
            || entry.quit.touched || entry.grant.is_some()
            || (entry.quit.attempted && !entry.quit.in_progress()))));
    if has_blockers { return Ok(()) }
    let now = Instant::now();
    let mut stable = Vec::new();
    let mut ready = true;
    for (id, entry) in &mut self.entries {
        if !entry.session.alive() || entry.quit.in_progress() { continue }
        if !tracked.contains(id) {
            ready = false;
            continue;
        }
        let Ok(parser) = entry.session.parser.try_lock() else { ready = false; continue };
        let generation = entry.session.generation.load(Ordering::Relaxed);
        if !codex_checkpoint_prompt(parser.screen()) {
            entry.quit.stable = None;
            ready = false;
            continue;
        }
        if !matches!(entry.quit.stable, Some((seen, since)) if seen == generation && now.duration_since(since) >= Duration::from_secs(1)) {
            if entry.quit.stable.is_none_or(|(seen, _)| seen != generation) {
                entry.quit.stable = Some((generation, now));
            }
            ready = false;
            continue;
        }
        stable.push((id.clone(), generation));
    }
    if !ready || stable.is_empty() { return Ok(()) }
    // Commit the identities before the first graceful quit. A crash before
    // exit is confirmed leaves an inert record, never an automatic replay.
    let checkpoints = stable.iter().map(|(id, _)| self.checkpoint(&self.entries[id]))
        .collect::<Result<Vec<_>>>()?;
    for checkpoint in &checkpoints {
        if crate::history::verify_saved_identity(&checkpoint.key, Path::new(&checkpoint.info.cwd)).is_err() {
            self.entries.get_mut(&checkpoint.info.id).context("Window changed")?.quit.touched = true;
            return Ok(());
        }
    }
    crate::upgrade::reserve(self.db()?, target, &checkpoints)?;
    for (id, generation) in stable {
        let entry = self.entries.get_mut(&id).context("Window changed")?;
        entry.quit.attempted = true;
        // Native quit key only. Never transmit text, Enter, or a second
        // key. A client that does not exit falls back to normal draining.
        let until = now + Duration::from_secs(5);
        entry.session.quit_key_before(until, generation)?;
        entry.quit.until = Some(until);
    }
    Ok(())
 }
 fn checkpoint(&self, entry: &Entry) -> Result<crate::upgrade::Checkpoint> {
    let key = entry.history.clone().context("No exact saved conversation")?;
    let (rows, cols) = entry.session.parser.lock()
        .map_err(|_|anyhow!("Cannot checkpoint the saved terminal size"))?.screen().size();
    Ok(crate::upgrade::Checkpoint { info:entry.info.clone(), key, rows, cols, color:entry.color })
 }
 fn stage_clean_exits(&mut self)->Result<()> {
    let Some((target,tracked))=&self.upgrading else{return Ok(())};
    // Only a user exit during a pending upgrade can authorize a DSH handoff.
    // The input path rechecks the Job-owned mount before forwarding Ctrl+D.
    for (id,e) in &self.entries {
        if !e.quit.manual_dsh_exit || self.staged.contains(id) || e.info.kind!="dsh"
            || e.interrupt.is_none_or(|t|t.elapsed()>Duration::from_secs(10))
            || e.writer.is_some() || e.delivery.is_some() || e.session.submitting()
            || !e.session.exited_cleanly() || !e.session.tree_exited() {continue}
        let Some(key)=e.history.as_ref() else{continue};
        if key.client!=crate::history::Client::Dsh || !e.session.parser.lock().is_ok_and(|p|
            dsh_exit_matches(&p.screen().contents(),&key.id)) {continue}
        if self.upgrade_blockers()?.contains_key(id) ||
            crate::history::verify_saved_identity(key,Path::new(&e.info.cwd)).is_err(){continue}
        crate::upgrade::stage(self.db()?,target,&[self.checkpoint(e)?])?;
        self.staged.insert(id.clone());
    }
    for id in tracked {
        if self.staged.contains(id){continue}
        let Some(entry)=self.entries.get(id) else{continue};
        if entry.info.kind.starts_with("recovery-") || entry.history.is_none()
            || !entry.session.exited_cleanly() || !entry.session.tree_exited()
            || entry.writer.is_some() || entry.session.submitting() || entry.delivery.is_some(){continue}
        // Persist each confirmed exit while the other clients are still running.
        // A crash must never promote a reservation with an uncertain outcome.
        crate::upgrade::stage(self.db()?,target,&[self.checkpoint(entry)?])?;
        self.staged.insert(id.clone());
    }
    Ok(())
 }
 fn checkpoint_upgrade(&mut self) -> Result<()> {
    self.stage_clean_exits()?;
    let Some((target, tracked)) = &self.upgrading else { return Ok(()) };
    let mut checkpoints = Vec::new();
    for id in tracked {
        if self.staged.contains(id){continue}
        // Explicitly closed or unbound windows are no longer in the roster.
        let Some(entry) = self.entries.get(id) else { continue };
        if !entry.info.kind.starts_with("recovery-") && entry.history.is_some() && entry.session.exited_cleanly() {
            checkpoints.push(self.checkpoint(entry)?);
        }
    }
    crate::upgrade::stage(self.db()?, target, &checkpoints)
 }
 fn spawn_entry(&self, mut info: Info, history: Option<crate::history::Key>, rows: u16, cols: u16, color: Option<bool>) -> Result<Entry> {
    info.policy=load_policy(self.db()?,&info.id)?;
    if let Some(key)=&history {key.client.resume_spec(&key.id)?;}
    // Different state directories use different pipes. A saved client
    // identity is shared across all hosts for this Windows user.
    let resume_claim=history.as_ref().map(|key|pipe::ResumeClaim::acquire(key,&crate::history::resume_root(key)?)).transpose()?;
    // Public per-launch address, independent of the private bridge credential.
    let (launch_id,token):(String,String)=self.db()?.query_row(
        "SELECT lower(hex(randomblob(16))),lower(hex(randomblob(32)))",[],|r|Ok((r.get(0)?,r.get(1)?)))?;
    let exe = std::env::current_exe()?;
    #[cfg(test)]
    let exe=std::env::var_os("MAID_FIXTURE_RECEIPT_EXE").map(std::path::PathBuf::from).unwrap_or(exe);
    let bin = exe.to_string_lossy();
    let child_path = session_path(&exe, &std::env::var_os("PATH").unwrap_or_default())?;
    #[cfg(test)]
    if history.is_some() && std::env::var_os("MAID_TEST_RESUME_SHELL").is_some() {
        let session = Session::spawn(Path::new(&info.cwd), rows, cols)?;
        return Ok(Entry { launch_session_id:None, launch_id, grant:None, token, info, session, writer:None, view_owner:None, history, color, quit:Default::default(), resume_claim,delivery:None,exit_frame:None,first_line:None,interrupt:None });
    }
    let mut launch_args=Vec::new();
    if info.secretary {bridge::check_secretary_folder(Path::new(&info.cwd))?;launch_args.extend_from_slice(secretary_limits(&info.kind));}
    let launch_session_id=(info.kind=="grok" && history.is_none()).then(||format!("{}-{}-4{}-8{}-{}",
        &launch_id[..8],&launch_id[8..12],&launch_id[13..16],&launch_id[17..20],&launch_id[20..]));
    if let Some(id)=launch_session_id.as_deref(){launch_args.extend_from_slice(&["--session-id",id]);}
    let resume=history.as_ref().map(|key|key.launch_args(Path::new(&info.cwd))).transpose()?;
    if let Some((flag,arg))=&resume {launch_args.extend_from_slice(&[*flag,arg.as_str()]);}
    else if info.secretary {bridge::check_secretary_folder(Path::new(&info.cwd))?;launch_args.extend_from_slice(secretary_args(&info.kind));}
    let session = Session::spawn_with_args(Path::new(&info.cwd), &info.kind, rows, cols, color,
        &[("PATH",&child_path.to_string_lossy()),("MAID_REPLY_STATE",&self.state),
          ("MAID_REPLY_TOKEN",&token),("MAID_REPLY_EXE",&bin)],
        &launch_args)?;
    let grant = (info.kind=="shell" && info.policy==Policy::Automatic).then_some(ReceiveGrant{left:1,expires:None,explicit:false,sent:None});
    Ok(Entry { launch_session_id, launch_id, grant, token, info, session, writer:None, view_owner:None, history, color, quit:Default::default(), resume_claim,delivery:None,exit_frame:None,first_line:None,interrupt:None })
 }
 fn release_exited_resume_claims(&mut self){
    for entry in self.entries.values_mut(){
        if entry.resume_claim.is_some() && entry.session.tree_exited(){entry.resume_claim=None;}
    }
 }
 fn restore_upgrade(&mut self, mut validate: impl FnMut(&crate::upgrade::Checkpoint) -> Result<()>) -> Result<()> {
    // Called only by the process owning the first pipe instance. Never replay
    // an ambiguous launch after a crash between spawning and recording success.
    for (id, record) in crate::upgrade::pending(self.db()?, reported_host_build())? {
        let result = (||{
            let cp: crate::upgrade::Checkpoint = serde_json::from_str(&record)?;
            cp.validate_identity(&id)?;
            validate(&cp)?;
            ensure!(!self.entries.contains_key(&id) && !self.entries.values().any(|e|
                e.history.as_ref().is_some_and(|key|key.client==cp.key.client && key.id==cp.key.id)),
                "Duplicate saved conversation");
            crate::upgrade::begin(self.db()?, &id)?;
            let order = cp.info.name.rsplit_once('#').and_then(|(_,v)|v.parse::<u64>().ok());
            let entry = self.spawn_entry(cp.info, Some(cp.key), cp.rows, cp.cols, cp.color)?;
            crate::upgrade::finish(self.db()?, &id)?;
            self.next = self.next.max(order.unwrap_or_default().min(1_000_000));
            self.entries.insert(id.clone(), entry);
            Ok::<_, anyhow::Error>(())
        })();
        if let Err(error) = result {
            eprintln!("Saved conversation could not be restored: {error:#}");
            crate::upgrade::fail(self.db()?, &id)?;
        }
    }
    Ok(())
 }
 fn upgrade_blockers(&self) -> Result<BTreeMap<String, UpgradeBlocker>> {
    use UpgradeBlocker::*;
    let mut tasks = self.db()?.prepare(
        "SELECT from_window, to_window FROM tasks WHERE status IN ('queued','sent')"
    )?;
    let mut unfinished = std::collections::HashSet::new();
    for task in tasks.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))? {
        let (source, destination) = task?;
        unfinished.extend([source, destination]);
    }
    let mut blockers = BTreeMap::new();
    for (id, entry) in &self.entries {
        let reason = if entry.writer.is_some() {
            Some(InputHeld)
        } else if entry.session.submitting() {
            Some(InputInFlight)
        } else if unfinished.contains(id) {
            Some(UnfinishedTask)
        } else if !entry.session.alive() {
            (!entry.session.tree_exited()).then_some(ChildStillRunning)
        } else if !crate::adapters::handoff(&entry.info.kind).tracks_exit() {
            Some(UnsupportedClient)
        } else if entry.history.is_none() {
            #[cfg(windows)]
            if entry.info.kind=="codex" && crate::history::discover_codex(Path::new(&entry.info.cwd),&entry.session).is_ok(){
                Some(AwaitingClientCheckpoint)
            } else {Some(NoBoundHistory)}
            #[cfg(not(windows))]
            Some(NoBoundHistory)
        } else if entry.quit.in_progress() {
            Some(SavingClient)
        } else if entry.history.as_ref().is_some_and(|key|
            crate::history::verify_saved_identity(key,Path::new(&entry.info.cwd)).is_err()) {
            Some(NoBoundHistory)
        } else {
            Some(AwaitingClientCheckpoint)
        };
        if let Some(reason) = reason { blockers.insert(id.clone(), reason); }
    }
    // Keep unresolved ledger work visible even if its client process exited.
    for id in unfinished {
        blockers.entry(id).or_insert(UnfinishedTask);
    }
    Ok(blockers)
 }
 fn can_stop_if_idle(&self) -> Result<bool> {
    if self.entries.values().any(|entry| !entry.session.tree_exited() || entry.writer.is_some() || entry.session.submitting()) {
        return Ok(false);
    }
    let has_unfinished: bool = self.db()?.query_row(
        "SELECT EXISTS(SELECT 1 FROM tasks WHERE status IN ('queued','sent'))",
        [], |row| row.get(0)
    )?;
    Ok(!has_unfinished)
 }
 fn recover_interrupts(&mut self){
    if self.upgrading.is_some(){return}
    for entry in self.entries.values_mut(){
        let Some(at)=entry.interrupt else{continue};
        if entry.info.secretary || at.elapsed()>Duration::from_secs(8){entry.interrupt=None;continue}
        if entry.quit.in_progress() || !entry.session.tree_exited() || entry.delivery.is_some() || entry.exit_frame.is_none(){continue}
        entry.interrupt=None;
        let Ok((rows,cols))=entry.session.parser.lock().map(|p|p.screen().size()) else{continue};
        let Ok(shell)=Session::spawn(Path::new(&entry.info.cwd),rows,cols) else{continue};
        entry.session=shell;
        entry.first_line=entry.history.as_ref().map(|_|String::new());
        entry.token.clear();
        entry.grant=None;
        entry.resume_claim=None;
        entry.writer=None;
        entry.view_owner=None;
        entry.exit_frame=None;
        entry.quit=Default::default();
        entry.info.kind=format!("recovery-{}-{}",if entry.history.is_some(){"resume"}else{"new"},entry.info.kind);
    }
 }
 fn restart_client(&mut self,conn:u64,id:&str,validated:bool)->Result<Value>{
    // A passive update watch does not own untracked clients. Keep every
    // reserved or staged identity locked until its handoff is complete.
    if let Some((_,tracked))=&self.upgrading {
        ensure!(!tracked.contains(id) && !self.staged.contains(id),
            "Window reserved for host upgrade. Finish the switch before restarting.");
        let reserved:bool=self.db()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM upgrade_checkpoints WHERE id=?1 AND progress!='failed')",
            [id],|row|row.get(0))?;
        ensure!(!reserved,"Window has an unfinished upgrade checkpoint");
    }
    ensure!(!self.entries.get(id).is_some_and(|e|e.info.secretary) ||
        !self.entries.values().any(|e|e.info.secretary && e.info.id!=id && e.session.alive()),"Another secretary is running");
    let e=self.entries.get_mut(id).context("Window unavailable")?;
    ensure!(e.writer.is_none()||e.writer==Some(conn),"Release input in the other window first");
    let mut info=e.info.clone();
    let recovery=info.kind.starts_with("recovery-");
    if recovery{
        ensure!(!e.quit.touched || e.session.tree_exited(),"Finish Shell work and type exit before restarting");
        info.kind=info.kind.splitn(3,'-').nth(2).context("Invalid client")?.to_owned();
    }else{
        ensure!(e.session.tree_exited(),"Exit the client first");
    }
    ensure!(e.delivery.is_none()&&!e.session.submitting(),"Delivery pending");
    // An explicit restart can beat the periodic exited-claim sweep. Release
    // only this fully exited process tree before checking other hosts.
    if e.session.tree_exited(){e.resume_claim=None;}
    if let Some(key)=e.history.as_ref().filter(|_|!validated){
        ensure!(!crate::external::active_history(Path::new(&self.state),Path::new(&info.cwd),key).unwrap_or(false),"Conversation active in another window");
        crate::history::validate(key,Path::new(&info.cwd))?;
    }
    let (rows,cols)=e.session.parser.lock().map_err(|_|anyhow!(TERMINAL_UNAVAILABLE))?.screen().size();
    if !recovery{
        e.record_target_exit(self.db.as_ref().context("Missing registry")?)?;
        ensure!(e.exit_frame.is_some(),"Waiting for final client output");
    }
    e.resume_claim=None;
    let history=e.history.clone();
    let color=e.color;
    let entry=self.spawn_entry(info,history,rows,cols,color)?;
    self.last_dispatch.remove(id);
    self.entries.insert(id.to_owned(),entry);
    Ok(Value::Null)
 }
 fn pump(&mut self)->Result<()>{
    let Some(db)=&self.db else{return Ok(())};
    bridge::check_pending(self,db)?;
    for(id,e)in self.entries.iter_mut(){
        e.commit_delivery_result(db)?;
        if !e.session.alive() { e.record_target_exit(db)?; continue; }
        let now=Instant::now();
        if e.grant.as_ref().is_some_and(|g|g.left(now)==0) {e.grant=None;}
        if e.quit.in_progress() || e.info.kind.starts_with("recovery-"){continue}
        if e.writer.is_some() || e.session.submitting() || e.delivery.is_some(){continue}
        use rusqlite::OptionalExtension;
        let kind=e.info.kind.as_str();
        if e.info.policy==Policy::Disabled{continue}
        let automatic=e.info.policy.automatic(kind);
        if !automatic && e.grant.is_none(){continue}
        // Old queue entries keep their original grant and receipt policy.
        // A legacy backlog must never be drained by sending a new message.
        let pending:Option<(String,String,String)>=db.query_row(
            "SELECT task_id,body,mode FROM tasks WHERE to_window=?1 AND status='queued' AND delivery_started=0
             AND NOT EXISTS(SELECT 1 FROM tasks WHERE to_window=?1 AND status='queued' AND delivery_started=1)
             AND (mode NOT IN ('awo','notice') OR (?3 AND NOT EXISTS(SELECT 1 FROM tasks WHERE to_window=?1 AND status='sent' AND mode='awo')))
             AND (mode!='legacy' OR (?2 AND NOT EXISTS(SELECT 1 FROM tasks WHERE to_window=?1 AND status='sent' AND mode='legacy')))
             ORDER BY rowid LIMIT 1",rusqlite::params![id,e.grant.is_some(),e.grant.as_ref().is_some_and(|g|g.explicit)],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?))).optional()?;
        if let Some((task,body,mode))=pending{
            if mode!="legacy" && !automatic && !e.grant.as_ref().is_some_and(|g|g.explicit){continue}
            let previous=e.grant.as_ref().and_then(|g|g.sent).or_else(||self.last_dispatch.get(id).copied());
            if previous.is_some_and(|(sent,generation)|
                now.saturating_duration_since(sent)<Duration::from_secs(1) ||
                e.session.generation.load(Ordering::Relaxed)==generation){continue}
            let mut expected=None;
            let checks_startup = crate::adapters::has_blocker_probe(kind);
            if checks_startup || needs_empty_dispatch_prompt(kind) {
                let Ok(parser) = e.session.parser.try_lock() else { continue };
                let screen = parser.screen();
                if checks_startup && grant_blocker(kind,screen).is_some() {
                    e.grant = None;
                    continue;
                }
                if (needs_empty_dispatch_prompt(kind) || automatic) &&
                    (!e.session.manual_input_observed() || !empty_dispatch_prompt(kind, screen)) { continue; }
                if matches!(mode.as_str(),"awo"|"notice") {
                    let Some(obs)=bridge::preflight(db,&task,kind,screen)? else{continue};
                    if !obs.is_null(){expected=Some(obs)}
                }
            }
            // Persist the one-shot attempt before sending bytes. Only the PTY
            // writer or the authenticated target receipt can confirm delivery.
            db.execute("UPDATE tasks SET delivery_started=1 WHERE task_id=?",[&task])?;
            let stamp=(now,e.session.generation.load(Ordering::Relaxed));
            if mode!="legacy"{self.last_dispatch.insert(id.clone(),stamp);}
            if let Some(grant)=e.grant.as_mut(){
                if grant.left!=u64::MAX {grant.left-=1;}
                grant.sent=Some(stamp);
            }
            let delivery=if matches!(mode.as_str(),"awo"|"notice"){e.session.checked_prompt(kind,&body,expected)}else if mode=="message"{
                if kind=="shell"{e.session.submit_task(format!("{body}\r").into_bytes(),None)}
                else{e.session.prompt(kind,&body)}
            }else if e.info.kind=="codex"{
                e.session.prompt(&e.info.kind,&format!("{body} [MAID task {task}. Use the maid_receipts reply tool exactly once, with task_id {task} and your result as summary.]"))
            }else if e.info.kind=="dsh"{
                e.session.prompt(&e.info.kind,&format!("{body} [MAID task {task}. Call the mcp__maid_receipts__reply tool once with task_id {task} and your result as summary.]"))
            }else if e.info.kind=="shell"{
                e.session.submit_task(format!("{}\r",body.replace("{task_id}",&task)).into_bytes(),None)
            }else{
                std::env::current_exe().map_err(anyhow::Error::from).and_then(|exe|{
                    let receipt=receipt_command(&e.info.kind,&exe,&task);
                    e.session.prompt(&e.info.kind,&format!("{body} [MAID task {task}. When finished, {receipt} (replace SUMMARY with your result as one quoted argument).]"))
                })
            };
            match delivery{
                Ok(ack)=>e.delivery=Some(TrackedDelivery{task,ack,result:None}),
                Err(_)=>{e.grant=None;db.execute("UPDATE tasks SET status='failed',failure_reason='delivery_error',delivery_started=0 WHERE task_id=?",[task])?;}
            }
        }
    }Ok(())
 }
 fn op(&mut self,conn:u64,v:Value)->Result<Value>{
 let op=v["op"].as_str().unwrap_or("");
 if op=="list" && self.entries.values().any(|e|e.interrupt.is_some() && !e.session.alive()){
    if let Some(db)=&self.db{
        for e in self.entries.values_mut().filter(|e|e.interrupt.is_some() && !e.session.alive()){
            e.commit_delivery_result(db)?;
            e.record_target_exit(db)?;
        }
    }
    self.recover_interrupts();
 }
 match op{
 #[cfg(test)]
 "upgrade-blockers" if std::env::var_os("MAID_OLD_PROTOCOL_FIXTURE").is_some()=>bail!("Unknown host operation"),
 "upgrade-identities"=>Ok(json!(self.entries.iter().filter_map(|(id,e)|
    e.history.as_ref().map(|k|(id,&k.id))).collect::<BTreeMap<_,_>>())),
 "staged-windows"=>{self.stage_clean_exits()?;Ok(json!(self.staged))}
 "upgrade-blockers"=>Ok(serde_json::to_value(self.upgrade_blockers()?)?),
 "check-target"=>{self.check_target(v["build"].as_str().context("Missing replacement build")?,v["version"].as_str(),conn)?;Ok(Value::Null)}
 "watch-upgrade"=>{self.track_upgrade(v["build"].as_str().context("Missing replacement build")?,v["version"].as_str(),conn)?;Ok(Value::Null)}
 "upgrade-recovery"=>Ok(json!(crate::upgrade::needs_review(self.db()?, reported_host_build())?)),
 "restart-pi"=>{
    let id=v["id"].as_str().context("Missing window")?;
    let entry=self.entries.get(id).context("Window unavailable")?;
    ensure!(matches!(entry.info.kind.as_str(),"recovery-resume-pi"|"pi"),"Pi window changed");
    let key=entry.history.as_ref().context("No saved Pi conversation. Open History.")?;
    ensure!(key.client==crate::history::Client::Pi && Some(key.id.as_str())==v["saved"].as_str(),"Pi conversation changed");
    let cwd=Path::new(&entry.info.cwd);
    ensure!(!crate::external::active_history(Path::new(&self.state),cwd,key).unwrap_or(false),"Pi is active in another window");
    crate::history::verify_saved_identity(key,cwd)?;
    self.restart_client(conn,id,true)
 }
 "restart-client"=>self.restart_client(conn,v["id"].as_str().context("Missing window")?,false),
 "project-skill"=>{
    let raw=v["root"].as_str().context("Missing project")?;
    let path=crate::projects::friendly_path(&Path::new(raw).canonicalize()?);
    let root=path.to_str().context("Project path must be UTF-8")?;
    let id=v["window"].as_str().unwrap_or_default();
    if !id.is_empty(){
        let e=self.entries.get(id).context("Window closed")?;
        ensure!(!e.info.secretary && e.info.cwd==root,"Window changed projects");
    }
    crate::project_skill::settings(self.db()?,root,id,v["set"].as_str())
 }
 "bridge"=>bridge::handle(self,&v),
 "tasks"=>{
 let mut query=self.db()?.prepare("WITH recent AS (SELECT rowid FROM tasks ORDER BY rowid DESC LIMIT 256),
     active AS (SELECT rowid FROM tasks WHERE status IN ('queued','sent') ORDER BY rowid LIMIT 512)
     SELECT task_id,from_window,to_window,auto_return,status,reply_summary,failure_reason,delivery_started,
            CASE WHEN status='sent' AND sent_at>0 THEN max(0,unixepoch()-sent_at) ELSE NULL END,mode,substr(body,1,120)
       FROM tasks WHERE rowid IN (SELECT rowid FROM recent UNION SELECT rowid FROM active) ORDER BY rowid DESC")?;
 let mut items=query.query_map([],|r|Ok(json!({"task_id":r.get::<_,String>(0)?,"from":r.get::<_,String>(1)?,"to":r.get::<_,String>(2)?,"auto":r.get::<_,bool>(3)?,"status":r.get::<_,String>(4)?,"summary":r.get::<_,String>(5)?,"failure_reason":r.get::<_,String>(6)?,"submitting":r.get::<_,bool>(7)?,"sent_age_secs":r.get::<_,Option<u64>>(8)?,"mode":r.get::<_,String>(9)?,"preview":r.get::<_,String>(10)?})))?.collect::<rusqlite::Result<Vec<_>>>()?;
 // All tasks for a window observe the same frame in this response. Never retain
 // a screen observation across requests: a trust dialog may already be gone.
 let mut sent=self.db()?.prepare("SELECT DISTINCT to_window FROM tasks WHERE (status='sent' AND mode='legacy') OR (status='queued' AND delivery_started=1)")?;
 let awaiting=sent.query_map([],|r|r.get::<_,String>(0))?.collect::<rusqlite::Result<std::collections::BTreeSet<_>>>()?;
 let mut hints=BTreeMap::new();
 for t in &mut items {
     if t["status"]!="sent" && t["status"]!="queued" {continue}
     if t["submitting"]==true{continue}
     let Some(e)=t["to"].as_str().and_then(|id|self.entries.get(id)) else {continue};
     if t["status"]=="queued" && t["mode"]=="legacy" && awaiting.contains(&e.info.id) {
         t["target_hint"] = json!("previous_receipt");
         // AGY can return to its composer after a rejected request without
         // producing a receipt. Surface that observation for both tasks.
         if e.info.kind != "agy" {continue}
     }
     if t["status"]=="queued" && e.info.policy==Policy::Disabled{t["target_hint"]=json!("disabled");continue}
     if t["status"]=="queued" && e.writer.is_some(){t["target_hint"]=json!("input_held");continue}
     if t["status"]=="queued" && e.info.policy.automatic(&e.info.kind) && matches!(t["mode"].as_str(),Some("message"|"task")){t["receiving"]=json!(true);}
     if t["status"]=="queued" && e.grant.as_ref().is_some_and(|g|g.explicit && g.left(Instant::now())>0) {
         t["receiving"]=json!(true);
     }
     let kind = e.info.kind.as_str();
     // Use the same probes as admission. OpenCode also has a diagnostic-only hint.
     if !crate::adapters::has_blocker_probe(kind) && !needs_empty_dispatch_prompt(kind)
         && kind != "opencode" { continue; }
     let hint=*hints.entry(&e.info.id).or_insert_with(||{
         let parser=e.session.parser.try_lock().ok()?;
         let screen = parser.screen();
         target_hint(kind, screen).or_else(|| {
             (needs_empty_dispatch_prompt(kind) && (e.info.policy.automatic(kind) || e.grant.as_ref().is_some_and(|g|g.left(Instant::now())>0))
                 && (!e.session.manual_input_observed() || !empty_dispatch_prompt(kind, screen)))
                 .then_some(if kind == "dsh" { "waiting_for_editor" } else { "waiting_for_prompt" })
         })
     });
     if let Some(h)=hint {
         let waiting = matches!(h, "waiting_for_editor" | "waiting_for_prompt");
         if (t["status"] == "sent" && !waiting) ||
             (t["status"] == "queued" && (waiting || blocks_submission(h))) {
             t["target_hint"] = json!(h);
         }
     }
 }Ok(json!(items))}
 "dispatch"|"queue"=>{
 let mode=if op=="queue"{"legacy"}else{match v["mode"].as_str(){Some(m @ ("message"|"task"))=>m,_=>bail!("Unknown delivery mode")}};
 let src=v["from"].as_str().context("Missing source")?;let dst=v["to"].as_str().context("Missing target")?;
 ensure!(src!=dst && self.entries.contains_key(src),"Select another native conversation");ensure!(self.entries.get(dst).is_some_and(|e|e.session.alive()),"Target is external, closed or unavailable");
 ensure!(!self.entries[dst].info.kind.starts_with("recovery-"),"Restart the client before sending messages");
 ensure!(self.entries[dst].info.policy!=Policy::Disabled,"Receiving is disabled in this window. Nothing queued.");
 ensure!(!self.entries[src].quit.in_progress() && !self.entries[dst].quit.in_progress(),
     "A conversation is saving for the upgrade. Task was not queued.");
 let body=v["body"].as_str().context("Missing task")?;ensure!(!body.trim().is_empty() && body.len()<=16000,"Invalid task text");
 let target=&self.entries[dst];
 let multiline=body.contains('\n');
 let can_paste=multiline && target.info.kind!="shell" &&
    target.session.parser.lock().is_ok_and(|p|p.screen().bracketed_paste());
 crate::session::validate_message(body,can_paste)?;
 let db=self.db()?;let task:String=db.query_row("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,mode) VALUES(lower(hex(randomblob(16))),?1,?2,?3,?4,?5) RETURNING task_id",rusqlite::params![src,dst,body,mode!="message" && v["auto"].as_bool().unwrap_or(false),mode],|r|r.get(0))?;
 if let Err(error)=self.pump(){eprintln!("Task queue: {error}");}
 Ok(json!(task))}
 "ready"|"receive-grant"=>{let id=v["id"].as_str().unwrap_or("");
 let (count,minutes)=if op=="ready"{(1,5)}else{
     let count=v["count"].as_u64().context("Select a task count")?;
     let minutes=v["minutes"].as_u64().context("Select a time limit")?;
     ensure!(count<=20 && minutes<=60,"Choose up to 20 tasks and 60 minutes, or a session limit");
     (count,minutes)
 };
 if let (Some(db),Some(entry))=(&self.db,self.entries.get_mut(id)){entry.commit_delivery_result(db)?;}
 let awaiting:bool=self.db()?.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE to_window=?1 AND ((status='sent' AND mode='legacy' AND NOT EXISTS(SELECT 1 FROM tasks WHERE to_window=?1 AND mode!='legacy' AND status='queued')) OR (status='queued' AND delivery_started=1)))",[id],|r|r.get(0))?;
 ensure!(!awaiting,"Previous task is awaiting a receipt. Ready was not recorded.");
 let e=self.entries.get_mut(id).context("Select native target")?;
 ensure!(e.session.alive() && e.writer.is_none(),"Window closed or input held");
 ensure!(e.delivery.is_none(),"The previous task is still submitting. Try again shortly.");
 ensure!(!e.quit.in_progress(), "Conversation is saving for the upgrade");
 e.quit.touched = true;
 if crate::adapters::has_blocker_probe(&e.info.kind) {
     let p=e.session.parser.lock().map_err(|_|anyhow!("Target screen unavailable"))?;
     if let Some(h)=grant_blocker(&e.info.kind,p.screen()) {
         e.grant=None;
         bail!("{}",crate::adapters::delivery_help(h).unwrap_or("Review the target window."))
     }
 }
 ensure!(count==1 || supports_followup(&e.info.kind),"This client requires confirmation for each task");
 set_policy(self.db.as_ref().context("Task registry unavailable")?,e,Policy::Manual)?;
 e.grant=Some(ReceiveGrant{left:if count==0{u64::MAX}else{count},
     expires:(minutes!=0).then(||Instant::now()+Duration::from_secs(minutes*60)),explicit:true,sent:None});
 self.pump()?;Ok(Value::Null)}
 "receive-policy"|"receive-stop"=>{let id=v["id"].as_str().context("Select native target")?;
 let e=self.entries.get_mut(id).context("Select native target")?;
 let policy=if op=="receive-stop"{Policy::Manual}else{serde_json::from_value(v["policy"].clone())?};
 ensure!(policy!=Policy::Idle || policy.automatic(&e.info.kind),"No reliable idle detection for this client");
 ensure!(e.session.alive() && !e.quit.in_progress(),"Window closed or upgrading");
 set_policy(self.db.as_ref().context("Task registry unavailable")?,e,policy)?;
 Ok(Value::Null)}
 "cancel-queued"=>{
    let task=v["task"].as_str().context("Missing task")?;
    let id=v["id"].as_str().context("Missing destination")?;
    let n=self.db()?.execute("UPDATE tasks SET status='cancelled' WHERE task_id=? AND to_window=? AND status='queued' AND delivery_started=0",[task,id])?;
    ensure!(n==1,"Delivery changed or already started. Nothing cancelled.");
    Ok(Value::Null)
 }
 "close-receipt-wait"=>{
    let id=v["id"].as_str().context("Select the receiving window")?;
    let task=v["task"].as_str().context("Select the original task")?;
    let entry=self.entries.get(id).context("Receiving window no longer exists")?;
    ensure!(entry.writer.is_none(),"Release input in the target window first");
    ensure!(entry.delivery.is_none() && !entry.session.submitting(),"Wait for terminal submission to finish");
    let count=self.db()?.execute("UPDATE tasks SET status='failed',failure_reason='receipt_wait_closed'
        WHERE task_id=?1 AND to_window=?2 AND status='sent' AND delivery_started=0",rusqlite::params![task,id])?;
    ensure!(count==1,"The original task is no longer awaiting a receipt. Refresh its status.");
    // A missing receipt is not proof of completion or of a safe prompt. Do
    // not signal the client or let a previous receive grant dispatch more work.
    if self.db()?.query_row("SELECT mode FROM tasks WHERE task_id=?",[task],|r|r.get::<_,String>(0))?=="legacy"{self.entries.get_mut(id).context("Receiving window no longer exists")?.grant=None;}
    Ok(Value::Null)
 }
 "reply"=>{let task=v["task"].as_str().context("Missing task")?;let msg=v["summary"].as_str().context("Missing summary")?;ensure!(!msg.trim().is_empty() && msg.len()<=4096 && !msg.chars().any(char::is_control),"Invalid summary");
 ensure!(!bridge::is_delivery(self.db()?,task)?,"Use maid bridge report for this delivery");
 let dst:String=self.db()?.query_row("SELECT to_window FROM tasks WHERE task_id=?",[task],|r|r.get(0))?;
 ensure!(self.entries.get(&dst).is_some_and(|e|Some(e.token.as_str())==v["token"].as_str()),"Reply must come from the target window");
 if let Some(db)=&self.db{self.entries.get_mut(&dst).context("Target window closed")?.commit_delivery_result(db)?;}
 let matching_delivery=self.entries[&dst].delivery.as_ref().is_some_and(|p|p.task==task);
 let n=self.db()?.execute("UPDATE tasks SET reply_summary=?1,status='done',delivery_started=0 WHERE task_id=?2 AND mode!='message' AND (status='sent' OR (status='queued' AND delivery_started=1 AND ?3))",rusqlite::params![msg,task,matching_delivery])?;ensure!(n==1,"Task is not awaiting a reply");
 if let Some((at,_))=self.entries.get_mut(&dst).and_then(|e|e.grant.as_mut()).and_then(|g|g.sent.as_mut()){
     *at=Instant::now();
 }
 Ok(Value::Null)}
 "list"=>Ok(json!(self.entries.values().map(getinfo).collect::<Vec<_>>())),
 "close"=>{let id=v["id"].as_str().context("Select a conversation")?;
 let entry=self.entries.get(id).context("Conversation no longer available")?;
 ensure!(entry.writer.is_none()||entry.writer==Some(conn),"Release input in the other window before closing");
 ensure!(!entry.quit.in_progress() || !entry.session.alive(), "Conversation is saving for the upgrade");
 ensure!(!self.staged.contains(id),"Already saved for host upgrade. Finish the switch before removing this window.");
 let tx=self.db()?.unchecked_transaction()?;
 crate::upgrade::discard_reservation(&tx,id)?;
 tx.execute("UPDATE tasks SET status='failed',failure_reason='target_closed',delivery_started=0 WHERE to_window=? AND status IN ('sent','queued')",[id])?;
 tx.commit()?;
 // A deliberate close is not a client exit to replay at upgrade time.
 if let Some((_,tracked))=&mut self.upgrading {tracked.remove(id);}
 drop(self.entries.remove(id));
 Ok(Value::Null)}
 "create"|"resume"=>{let cwd=std::fs::canonicalize(v["cwd"].as_str().context("No project directory")?)?;let cwd=crate::projects::friendly_path(&cwd);
 let history:Option<crate::history::Key>=if op=="resume"{Some(serde_json::from_value(v["history"].clone())?)}else{None};
 let kind=history.as_ref().map_or_else(||v["kind"].as_str().unwrap_or("").to_ascii_lowercase(),|key|key.client.kind().into());
 ensure!(crate::session::CLIENTS.contains(&kind.as_str()),"Unsupported client");
 let sec=history.is_none() && v["secretary"].as_bool().unwrap_or(false);
 if sec {if let Some(e)=self.entries.values().find(|e|e.info.secretary&&e.session.alive()){ensure!(e.info.kind==kind && Path::new(&e.info.cwd)==cwd,"A different secretary is already running");return Ok(json!(getinfo(e)));}}
 if let Some(key)=&history{
     key.client.resume_spec(&key.id)?;
     if let Some(existing)=self.entries.values().find(|e|e.session.alive() && !e.info.kind.starts_with("recovery-") && e.history.as_ref().is_some_and(|h|h.client==key.client && h.id==key.id)){
         ensure!(Path::new(&existing.info.cwd)==cwd,"Conversation is already open in another project");
         #[cfg(windows)]
         if key.client==crate::history::Client::Pi {
             let current=crate::history::discover_pi(&cwd,&existing.session)?;
             ensure!(current.id==key.id && current.log==key.log,"Pi changed conversations. Refresh History.");
         }
         #[cfg(windows)]
         if key.client==crate::history::Client::Dsh {
             let mounted=crate::history::discover_dsh(&cwd,&existing.session)?;
             ensure!(mounted.id==key.id,"DSH changed conversations. Refresh History.");
         }
         return Ok(json!(getinfo(existing)));
     }
     self.release_exited_resume_claims();
     if v["manual_native"]==true && key.client!=crate::history::Client::Dsh {
         // The client arbitrates external occupancy. MAID still claims the exact ID at launch.
         crate::history::verify_saved_identity(key,&cwd)?;
     } else {
     ensure!(!crate::external::active_history(Path::new(&self.state),&cwd,key).unwrap_or(false),
         "Open in Herdr. Use External to view it, or close it there and refresh with R.");
     crate::history::validate(key,&cwd)?;
     }
 };
 if let Some(key)=&history {
    if let Some(id)=self.entries.iter().find(|(_,e)|Path::new(&e.info.cwd)==cwd && (!e.session.alive() || e.info.kind.starts_with("recovery-")) &&
        e.history.as_ref().is_some_and(|h|h.client==key.client && h.id==key.id)).map(|(id,_)|id.clone()){
        self.restart_client(conn,&id,true)?;
        return Ok(json!(getinfo(&self.entries[&id])))
    }
 }
 ensure!(self.entries.len()<256,"Session history limit reached");let (r,c)=dims(&v)?;
 self.next+=1;let n=self.next;let id=format!("native-{:x}-{:x}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos(),n);
 let name=format!("{kind} #{n}");let info=Info{id:id.clone(),cwd:cwd.to_string_lossy().into_owned(),kind,name,secretary:sec,alive:true,receive_left:0,policy:Default::default(),activity:String::new()};
 let entry=self.spawn_entry(info.clone(),history,r,c,v["color"].as_bool())?;
 self.entries.insert(id,entry);Ok(json!(info))}
 _=>{let e=self.entries.get_mut(v["id"].as_str().unwrap_or("")).context("Conversation no longer available")?;
 match op{
 "retained-lines"=>{
    let lines=e.session.parser.lock().map_err(|_|anyhow!(TERMINAL_UNAVAILABLE))?
        .screen().retained_lines(1024*1024);
    Ok(json!(lines))
 }
 "snapshot"=>{let mut p=e.session.parser.lock().map_err(|_|anyhow!(TERMINAL_UNAVAILABLE))?;
 ensure!(!p.screen().updating(),"Frame in progress");
 let s=snapshot_at(&mut p,v["scroll"].as_u64().unwrap_or(0).min(4000) as usize,e.session.generation.load(Ordering::Relaxed));Ok(json!(s))}
 "pointer"=>{
    ensure!(e.writer==Some(conn),"Read only");
    ensure!(native_selector(&e.info.kind).is_some() && e.session.alive() && !e.session.submitting(),"Client unavailable");
    let size=serde_json::from_value(v["size"].clone())?;
    let pos=serde_json::from_value(v["pos"].clone())?;
    let parser=e.session.parser.lock().map_err(|_|anyhow!(TERMINAL_UNAVAILABLE))?;
    let bytes=pointer_bytes(parser.screen(),size,pos,v["phase"].as_str().unwrap_or(""))?;
    e.quit.touched=true;
    e.session.input(&bytes)?;Ok(Value::Null)}
 "wheel"=>{
    ensure!(e.writer==Some(conn),"Read only");
    ensure!(e.session.alive() && !e.session.submitting(),"Terminal unavailable for navigation");
    let (row,col,up):(u16,u16,bool)=serde_json::from_value(json!([v["row"],v["col"],v["up"]]))?;
    let parser=e.session.parser.lock().map_err(|_|anyhow!("Terminal unavailable"))?;
    let bytes=wheel_bytes(parser.screen(),row,col,up)?;
    e.quit.touched = true;
    e.session.input(&bytes)?;Ok(Value::Null)}
 "acquire"=>{
    ensure!(!e.quit.in_progress(),"Conversation is saving for the upgrade");
    ensure!(e.writer.is_none()||e.writer==Some(conn),"Input belongs to another window");
    ensure!(e.session.alive(),"Session has exited");
    if let Some(db)=&self.db{e.commit_delivery_result(db)?;}
    ensure!(!e.session.submitting() && e.delivery.is_none(),"A queued task is submitting. Try typing again shortly.");
    e.writer=Some(conn);Ok(Value::Null)}
 "release"=>{ensure!(e.writer==Some(conn),"No input lease");e.writer=None;Ok(Value::Null)}
 "paste"=>{
    ensure!(e.writer==Some(conn),"Read only");
    ensure!(e.session.alive() && !e.session.submitting(),"Client unavailable");
    let text=v["text"].as_str().context("Missing paste")?;
    ensure!(text.len()<=65536,"Paste too long. Nothing sent.");
    let parser=e.session.parser.lock().map_err(|_|anyhow!(TERMINAL_UNAVAILABLE))?;
    let bytes=crate::session::prompt_frame(text,e.info.kind!="shell" && !e.info.kind.starts_with("recovery-") && parser.screen().bracketed_paste())?;
    e.session.input(&bytes)?;
    e.grant=None;
    e.quit.touched=true;
    e.interrupt=None;
    Ok(Value::Null)}
 "input"=>{
    ensure!(e.writer==Some(conn),"Read only");
    let b:Vec<u8>=serde_json::from_value(v["bytes"].clone())?;
    ensure!(b.len()<=65536,"Input too large");
    #[cfg(windows)]
    if b==[3] || b==[4] {let _=e.bind_saved_client();}
    if e.info.kind.starts_with("recovery-resume-") && e.history.as_ref().is_some_and(|key|
        e.info.kind==format!("recovery-resume-{}",key.client.kind()) && bound_resume(&mut e.first_line,key,&b)){
        // Consume Enter before CMD launches a nested client. Restart validates
        // the project and claims the original chat with a fresh receipt channel.
        let id=e.info.id.clone();
        e.quit.touched=false;
        let result=self.restart_client(conn,&id,false);
        let current=self.entries.get_mut(&id).context("Window unavailable")?;
        if result.is_err(){current.quit.touched=true;}
        else{current.writer=Some(conn);}
        return result;
    }
    let approval_key = matches!(b.as_slice(), b"\r" | b"\x1b[A" | b"\x1b[B" | b"1" | b"2" | b"3");
    let reviewing = approval_key && e.info.kind=="codex" &&
        e.grant.as_ref().is_some_and(|g|g.explicit && g.sent.is_some()) &&
        self.db.as_ref().is_some_and(|db|db.query_row(
            "SELECT EXISTS(SELECT 1 FROM tasks WHERE to_window=? AND status='sent')",
            [&e.info.id], |r|r.get::<_,bool>(0)).unwrap_or(false)) &&
        e.session.parser.lock().is_ok_and(|p|target_hint("codex",p.screen())==Some("approval_prompt"));
    if !reviewing {e.grant=None;}
    e.quit.touched = true;
    e.session.input(&b)?;
    e.quit.manual_dsh_exit=b==[4] && self.upgrading.is_some() && e.info.kind=="dsh"
        && e.history.is_some() && e.resume_claim.is_some();
    e.interrupt=((b==[3] || (b==[4] && matches!(e.info.kind.as_str(),"pi"|"dsh"))) && e.info.kind!="shell" && !e.info.kind.starts_with("recovery-")).then(Instant::now);
    Ok(Value::Null)}
 "resize"=>{ensure!(e.writer.is_none()||e.writer==Some(conn),"Size belongs to another window");let (r,c)=dims(&v)?;e.session.resize(r,c)?;Ok(Value::Null)}
 "fit-view"=>{
    let typing=e.writer==Some(conn);
    if !e.session.alive() || e.quit.in_progress() || e.session.submitting() || e.delivery.is_some()
        || (!typing && (e.writer.is_some() || (v["claim_view"]!=true && e.view_owner.is_some_and(|owner|owner!=conn)))) {
        return Ok(json!(false));
    }
    let (mut rows,mut cols)=dims(&v)?;
    let (old_rows,old_cols)=e.session.parser.lock().map_err(|_|anyhow!(TERMINAL_UNAVAILABLE))?.screen().size();
    // Full-screen clients repaint on resize. Preserve normal shell scrollback.
    let alternate=e.session.parser.lock().map_err(|_|anyhow!(TERMINAL_UNAVAILABLE))?.screen().alternate_screen();
    if !typing && !(alternate && rows>=8 && cols>=32) { rows=rows.max(old_rows);cols=cols.max(old_cols); }
    e.session.resize(rows,cols)?;
    e.view_owner=Some(conn);
    Ok(json!(true))
 }
 "release-view"=>{if e.view_owner==Some(conn){e.view_owner=None;}Ok(Value::Null)}
 _=>bail!("Unknown host operation")}}}}
 fn detach(&mut self,id:u64){for e in self.entries.values_mut(){if e.writer==Some(id){e.writer=None;}if e.view_owner==Some(id){e.view_owner=None;}}}
}

const BUILD:&str=env!("MAID_BUILD");
const HOST_BUILD:&str=env!("MAID_HOST_BUILD");

// Installed shells follow the channel pointer, even when the host predates
// an update. MAID_REPLY_EXE remains pinned to the owning host.
fn session_path(exe: &Path, inherited: &std::ffi::OsStr) -> Result<std::ffi::OsString> {
    let dir = exe.parent().context("Missing binary directory")?;
    let releases = dir.parent().filter(|p| p.ends_with("releases"));
    let bin = releases.and_then(Path::parent).filter(|root| {
        root.join("current.txt").is_file() && root.join("bin/maid.cmd").is_file()
    }).map(|root| root.join("bin"));
    let first = bin.as_deref().unwrap_or(dir);
    let rest = std::env::split_paths(inherited).filter(|p| {
        p != first && !(bin.is_some() && p.parent() == releases)
    });
    Ok(std::env::join_paths(std::iter::once(first.to_owned()).chain(rest))?)
}

#[test]
fn installed_shell_prefers_launcher_and_portable_stays_local() -> Result<()> {
    let root = std::env::temp_dir().join(format!("maid-path-{}-{}", std::process::id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
    let bin = root.join("bin");
    let old = root.join("releases/old");
    let tools = root.join("tools");
    let exe = old.join("maid.exe");
    std::fs::create_dir_all(&bin)?;
    std::fs::write(bin.join("maid.cmd"), "")?;
    let path = std::env::join_paths([&old, &tools, &bin])?;
    assert_eq!(std::env::split_paths(&session_path(&exe, &path)?).next(), Some(old));
    std::fs::write(root.join("current.txt"), "new")?;
    assert_eq!(std::env::split_paths(&session_path(&exe, &path)?).collect::<Vec<_>>(), [bin, tools]);
    std::fs::remove_dir_all(root)?;
    Ok(())
}
pub struct Host{ pipe:Mutex<Option<pipe::Client>>, connected:Arc<AtomicBool>, pub(crate) durable_stage:bool, pub(crate) version:String, pub(crate) skew:bool, identity_check:bool, target_check:bool, legacy_protocol:bool, upgrade_protocol:bool, pub(crate) view_resize:bool, pub(crate) receipt_review:bool, can_replace:bool }
const SKEW_NOTE:&str="Update ready. The previous host can switch only after conversations, input leases, and unfinished tasks are clear.";
impl Host { pub fn warning(&self)->Option<&'static str>{self.skew.then_some(if self.can_replace {SKEW_NOTE} else {"This frontend is older than the background host. Reopen MAID with the current installation."})} }
// Legacy hosts combine writer contention and durable recovery in one error.
// Offer only a read-only probe; never execute a path supplied by the host.
fn target_advice(message:&str, current:&std::path::Path)->Option<String>{
    let legacy=message.strip_prefix("Release input or finish upgrading to ")
        .and_then(|s|s.strip_suffix(" before switching targets."));
    let version=legacy.or_else(||{
        let rest=message.strip_prefix("Recovery already started. Finish upgrading to ")?;
        rest.strip_suffix(" before switching targets.").or_else(||rest.strip_suffix(" first."))
    })?;
    crate::update::build_version(version)?;
    let mut hint=if legacy.is_some(){
        "Save drafts, release typing with Ctrl+], then retry maid --upgrade-host --check. If still blocked, check".to_string()
    }else{"Recovery already started. Check".to_string()};
    hint.push_str(&format!(" the planned version {version} before switching."));
    let releases=current.parent()?.parent()?;
    if releases.file_name()? != "releases" {return Some(hint)}
    let exe=releases.join(version).join("maid.exe");
    if exe.is_file() && crate::startup::installed_index(current).ok()
        .zip(crate::startup::installed_index(&exe).ok()).is_some_and(|(a,b)|a==b){
        if let Some(path)=exe.to_str().filter(|v|!v.chars().any(char::is_control)){
            hint.push_str(&format!(" External PowerShell:\n  & '{}' --upgrade-host --check",path.replace("'","''")));
        }
    }
    Some(hint)
}

impl Host{
 #[cfg(test)] pub(crate) fn disconnected_fixture()->Self{Self{durable_stage:false,version:String::new(),skew:false,identity_check:false,target_check:false,legacy_protocol:false,upgrade_protocol:false,view_resize:true,receipt_review:true,can_replace:true,pipe:Mutex::new(None),connected:Arc::new(AtomicBool::new(false))}}
 // The pipe identifies the state directory, not protocol compatibility.
 pub(crate) fn negotiated_existing(state:&Path)->Result<Self>{Self::negotiated(pipe::Client::open(&pipe::name(state)?)?)}
 pub(crate) fn prepare_upgrade(state:&Path)->Result<()>{
    // The installer only addresses the existing host for its own index. It
    // never starts a host or stops other workspaces by process name.
    let host=match Self::negotiated_existing(state){
        Ok(host)=>host,
        Err(error) if error.downcast_ref::<std::io::Error>().and_then(|e|e.raw_os_error())==Some(2)=>return Ok(()),
        Err(error)=>return Err(error.context("Could not check this workspace's background host")),
    };
    if !host.skew{return Ok(())}
    if !host.can_replace {
        println!("Kept this workspace's background host because it is newer or its version could not be verified.");
        return Ok(())
    }
    if let Err(error)=host.check_target(){
        // Distinguish a live host refusing a changed plan from a broken pipe.
        host.list()?;
        println!("Kept this workspace's previous host. Upgrade target paused: {error}");
        println!("Run maid --upgrade-host --check to see the affected windows.");
        return Ok(())
    }
    let rows=host.list()?;
    if host.retire_if_safe(state,&rows)?{
        println!("Previous workspace host stopped safely. The new host will start when you open MAID.");
    }else{
        println!("Kept this workspace's previous host while it still has live sessions or unfinished work. Open MAID to see what needs attention.");
    }
    Ok(())
 }
 fn negotiated(client:pipe::Client)->Result<Self>{
    let mut host=Self{durable_stage:false,version:String::new(),skew:false,identity_check:false,target_check:false,legacy_protocol:false,upgrade_protocol:false,view_resize:false,receipt_review:false,can_replace:true,pipe:Mutex::new(Some(client)),connected:Arc::new(AtomicBool::new(true))};
    let hello=host.rpc(json!({"op":"hello","protocol":1})).context("Session host handshake failed")?;
    ensure!(hello["service"]=="maid.sessions" && hello["protocol"]==1 && hello["ready"]==true,
        "Incompatible session host; existing conversations were left open");
    host.identity_check=hello["identity_check"]==true;
    host.target_check=hello["target_check"]==true;
    host.durable_stage=hello["durable_stage"]==true;
    host.version=hello["version"].as_str().unwrap_or("unknown").to_owned();
    host.legacy_protocol=hello["host_build"].as_str().is_none();
    host.upgrade_protocol=hello["upgrade_resume"]==1;
    host.view_resize=hello["view_resize"]==true;
    host.receipt_review=hello["receipt_review"]==true;
    host.can_replace=hello["version"].as_str().and_then(crate::update::release_order)
        .zip(crate::update::release_order(env!("CARGO_PKG_VERSION"))).is_some_and(|(running,current)| running<=current);
    // A package version alone cannot identify the background-host build. Old
    // binaries from the same semver release are still potentially different.
    host.skew=hello["host_build"].as_str().map_or(true,|build|build!=HOST_BUILD);
    Ok(host)
 }
 pub fn connect(state:&Path)->Result<Self>{
    Self::connect_with(state,|state|{
        #[cfg(windows)] {use std::os::windows::process::CommandExt;
        let mut launch=std::process::Command::new(std::env::current_exe()?);
        bridge::configure_child(&mut launch);
        launch.arg("--native-host").arg(state)
        .creation_flags(0x08000000).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).spawn()?;}
        Ok(())
    })
 }
 pub(crate) fn upgrade_connections(
    state: &Path,
    mut connect: impl FnMut(&Path) -> Result<Self>,
 ) -> Result<Option<(Self, Self)>> {
    let reader = connect(state)?;
    if reader.skew { return Ok(None); }
    let writer = connect(state)?;
    ensure!(!writer.skew, "Session host changed during upgrade");
    Ok(Some((reader, writer)))
 }
 pub(crate) fn recover_connections(&self,state:&Path)->Result<(Self,Self)>{
    // An older frontend must not start its binary over state last opened by a
    // newer or unrecognized host. It can wait for that installation to return.
    let connect=if self.can_replace{Self::connect}else{Self::negotiated_existing};
    Ok((connect(state)?,connect(state)?))
 }
 fn connect_with(state:&Path,mut launch:impl FnMut(&Path)->Result<()>)->Result<Self>{
    let mut launched=false; let mut retiring=false;
    let name=pipe::name(state)?;
    for _ in 0..120 {
        match pipe::Client::open(&name){
            Ok(f)=>{
                let host=match Self::negotiated(f){
                    Ok(host)=>host,
                    Err(e) if Self::connection_closed(&e)=>{
                        thread::sleep(Duration::from_millis(25));continue
                    }
                    Err(e)=>return Err(e)
                };
                if host.skew {
                    if retiring { drop(host);thread::sleep(Duration::from_millis(25));continue }
                    let rows=match host.list(){
                        Ok(rows)=>rows,
                        Err(e) if Self::connection_closed(&e)=>{
                            thread::sleep(Duration::from_millis(25));continue
                        }
                        Err(e)=>return Err(e)
                    };
                    let _ = host.watch_upgrade();
                    if rows.iter().all(|w|!w.alive) && host.retire_if_safe(state,&rows).unwrap_or(false){
                       retiring=true; drop(host);thread::sleep(Duration::from_millis(25));continue
                    }
                }
                return Ok(host)
            },
            Err(e)=>match e.downcast_ref::<std::io::Error>().and_then(|io|io.raw_os_error()){
                Some(2) if !launched=>{ launch(state)?;launched=true; }
                Some(2|109|231|232|233)=>(),
                _=>return Err(e.context("Cannot connect to the registered session host")),
            }
        }
        thread::sleep(Duration::from_millis(25));
    }
    bail!("Session host did not become ready; no action was sent")
 }
 pub(crate) fn connection_closed(error: &anyhow::Error) -> bool {
    error.downcast_ref::<std::io::Error>().is_some_and(|io|
        matches!(io.raw_os_error(), Some(2 | 109 | 232 | 233))
        || matches!(io.kind(), std::io::ErrorKind::UnexpectedEof
            | std::io::ErrorKind::BrokenPipe | std::io::ErrorKind::ConnectionReset))
 }
 pub(crate) fn connected(&self)->bool{self.connected.load(Ordering::Acquire)}
 pub(crate) fn connection_monitor(&self)->Arc<AtomicBool>{self.connected.clone()}
 pub(crate) fn disconnect(&self){
    if let Ok(mut slot)=self.pipe.lock(){*slot=None;}
    self.connected.store(false,Ordering::Release);
 }
 fn rpc(&self,v:Value)->Result<Value>{
    let op=v["op"].as_str().unwrap_or_default();
    let timeout=match op{
        // serve() owns the pipe before it can answer during cold start or restore.
        // Wait on the original handshake; never reconnect to replay an operation.
        "hello"=>6000,
        "resize"|"fit-view"|"release-view"=>350,
        "acquire"|"release"|"input"|"paste"|"wheel"|"pointer"=>750,
        "create"|"resume"|"close"|"restart-client"=>5000,
        _=>2000,
    };
    let mut slot=self.pipe.lock().map_err(|_|anyhow!("Host connection unavailable"))?;
    let client=slot.as_mut().context("Session host disconnected")?;
    let r=match client.call(&v,Duration::from_millis(timeout)){
        Ok(reply)=>reply,
        Err(err)=>{
            // This request may already have reached the host. Discard its
            // connection and leases; never replay it on another connection.
            *slot=None;
            self.connected.store(false,Ordering::Release);
            return Err(err.context(match op{
                "create"|"resume"|"close"|"restart-client"|"queue"|"dispatch"|"cancel-queued"|"input"|"reply"|"receive-grant"|"receive-stop"|"receive-policy"|"close-receipt-wait"=>
                    "Session host connection lost. Check the conversation or task before retrying",
                _=>"Session host connection lost",
            }));
        }
    };
    if let Some(e)=r["error"].as_str(){bail!("{e}")}
    Ok(r["ok"].clone())
 }
 pub fn project_skill(&self,root:&Path,id:&str,set:Option<&str>)->Result<Value>{
    ensure!(!self.skew,SKEW_NOTE);
    self.rpc(json!({"op":"project-skill","root":root,"window":id,"set":set}))
 }
 pub fn list(&self)->Result<Vec<Info>>{Ok(serde_json::from_value(self.rpc(json!({"op":"list"}))?)?)}
 pub(crate) fn upgrade_identities(&self)->Result<Option<BTreeMap<String,String>>>{
    if !self.identity_check {return Ok(None)}
    Ok(Some(serde_json::from_value(self.rpc(json!({"op":"upgrade-identities"}))?)?))
 }
 pub(crate) fn staged_windows(&self)->Result<Vec<String>>{
    Ok(serde_json::from_value(self.rpc(json!({"op":"staged-windows"}))?)?)
 }
 pub(crate) fn check_target(&self)->Result<()> {
    if self.target_check {
        self.rpc(json!({"op":"check-target","build":HOST_BUILD,"version":env!("CARGO_PKG_VERSION")})).map_err(|err|{
            let Ok(current)=std::env::current_exe() else{return err};
            match target_advice(&err.to_string(),&current){
                Some(hint)=>err.context(hint),
                None=>err,
            }
        })?;
    } else {
        println!("Older host: window checks only. The upgrade target cannot be verified until switching.");
    }
    Ok(())
 }
 pub(crate) fn watch_upgrade(&self) -> Result<()> {
    if self.skew && self.upgrade_protocol && self.can_replace {
        self.rpc(json!({"op":"watch-upgrade","build":HOST_BUILD,"version":env!("CARGO_PKG_VERSION")}))?;
    }
    Ok(())
 }
 pub(crate) fn upgrade_recovery(&self) -> Result<bool> {
    Ok(self.upgrade_protocol && self.rpc(json!({"op":"upgrade-recovery"}))?==true)
 }
 pub(crate) fn upgrade_blockers(&self) -> Result<BTreeMap<String, UpgradeBlocker>> {
    if self.legacy_protocol {
            // Older hosts do not expose lease, task, or resume-ID checkpoint data.
            // Never infer that their live children are safe to close.
            let mut blockers=self.list()?.into_iter().filter(|item| item.alive)
                .map(|item| (item.id, UpgradeBlocker::LegacyHostNoCheckpoint)).collect::<BTreeMap<_,_>>();
            for task in self.tasks()? {
                if !matches!(task["status"].as_str(),Some("queued"|"sent")){continue}
                for field in ["from","to"] {
                    if let Some(id)=task[field].as_str(){blockers.insert(id.to_owned(),UpgradeBlocker::UnfinishedTask);}
                }
            }
            return Ok(blockers);
    }
    Ok(serde_json::from_value(self.rpc(json!({"op":"upgrade-blockers"}))?)?)
 }
 pub fn create(&self,cwd:&Path,kind:&str,secretary:bool,rows:u16,cols:u16)->Result<Info>{ensure!(!self.skew,SKEW_NOTE);Ok(serde_json::from_value(self.rpc(json!({"op":"create","color":std::env::var_os("NO_COLOR").is_none(),"cwd":cwd,"kind":kind,"secretary":secretary,"rows":rows,"cols":cols}))?)?)}
 #[cfg(test)]
 pub fn resume(&self,cwd:&Path,key:&crate::history::Key,rows:u16,cols:u16)->Result<Info>{self.resume_selected(cwd,key,rows,cols,false)}
 pub fn resume_selected(&self,cwd:&Path,key:&crate::history::Key,rows:u16,cols:u16,manual_native:bool)->Result<Info>{ensure!(!self.skew,SKEW_NOTE);Ok(serde_json::from_value(self.rpc(json!({"op":"resume","manual_native":manual_native,"color":std::env::var_os("NO_COLOR").is_none(),"cwd":cwd,"history":key,"rows":rows,"cols":cols}))?)?)}
 pub fn acquire(&self,id:&str)->Result<()>{self.rpc(json!({"op":"acquire","id":id}))?;Ok(())}
 pub fn release(&self,id:&str)->Result<()>{self.rpc(json!({"op":"release","id":id}))?;Ok(())}
 pub fn paste(&self,id:&str,text:&str)->Result<()>{
    ensure!(!self.skew,"Update the background host to paste multiple lines. Nothing sent.");
    self.rpc(json!({"op":"paste","id":id,"text":text}))?;
    Ok(())
 }
 pub fn input(&self,id:&str,bytes:&[u8])->Result<()>{self.rpc(json!({"op":"input","id":id,"bytes":bytes}))?;Ok(())}
 /// Coordinates are zero-based within the child viewport. The host rechecks the
 /// lease and terminal mode when consuming the event.
 pub fn pointer(&self,id:&str,size:(u16,u16),pos:(u16,u16),phase:&str)->Result<()>{
    self.rpc(json!({"op":"pointer","id":id,"size":size,"pos":pos,"phase":phase}))?;Ok(())
 }
 pub fn wheel(&self,id:&str,row:u16,col:u16,up:bool)->Result<()>{
    self.rpc(json!({"op":"wheel","id":id,"row":row,"col":col,"up":up}))?;Ok(())
 }
 pub fn dispatch(&self,src:&str,dst:&str,body:&str,tracked:bool,auto:bool)->Result<()>{
    ensure!(!self.skew,"New messaging requires the updated background host. Draft kept.");
    self.rpc(json!({"op":"dispatch","from":src,"to":dst,"body":body,"mode":if tracked{"task"}else{"message"},"auto":auto}))?;
    Ok(())
 }
 pub fn queue(&self,src:&str,dst:&str,body:&str,auto:bool)->Result<String>{Ok(serde_json::from_value(self.rpc(json!({"op":"queue","from":src,"to":dst,"body":body,"auto":auto}))?)?)}
 pub fn tasks(&self)->Result<Vec<Value>>{Ok(serde_json::from_value(self.rpc(json!({"op":"tasks"}))?)?)}
 pub fn policy(&self,id:&str,policy:Policy)->Result<()>{
    ensure!(!self.skew,SKEW_NOTE);
    self.rpc(json!({"op":"receive-policy","id":id,"policy":policy}))?;
    Ok(())
 }
 pub fn receive(&self,id:&str,count:u64,minutes:u64)->Result<()>{ensure!(!self.skew,SKEW_NOTE);self.rpc(json!({"op":"receive-grant","id":id,"count":count,"minutes":minutes}))?;Ok(())}
 pub fn stop_receiving(&self,id:&str)->Result<()>{ensure!(!self.skew,SKEW_NOTE);self.rpc(json!({"op":"receive-stop","id":id}))?;Ok(())}
 pub fn cancel_queued(&self,id:&str,task:&str)->Result<()>{
    // A queued task itself blocks upgrades. Let the connected host atomically
    // check the destination and delivery state, even across different builds.
    match self.rpc(json!({"op":"cancel-queued","id":id,"task":task})) {
        Ok(_) => Ok(()),
        Err(e) if e.to_string()=="Unknown host operation" =>
            bail!("This host cannot cancel queued messages. The message remains queued."),
        Err(e) => Err(e),
    }
 }
 pub fn close_receipt_wait(&self,id:&str,task:&str)->Result<()>{ensure!(self.receipt_review,"The background host cannot review receipts. Update it first.");self.rpc(json!({"op":"close-receipt-wait","id":id,"task":task}))?;Ok(())}
 pub fn reply(&self,id:&str,msg:&str,token:&str)->Result<()>{self.rpc(json!({"op":"reply","task":id,"summary":msg,"token":token}))?;Ok(())}
 pub fn task(&self,id:&str,text:&str)->Result<()>{
    ensure!(!text.trim().is_empty() && text.len()<=16000 && !text.chars().any(char::is_control),"Task must be one printable message (up to 16000 bytes)");
    self.acquire(id)?;
    let mut bytes=text.as_bytes().to_vec();bytes.push(13);
    let delivery=self.input(id,&bytes);let release=self.release(id);
    delivery.context("Delivery could not be verified; inspect the target before retrying")?;
    release.context("Text delivered; input release not verified. Inspect target before retrying")?;
    Ok(())
 }
 pub fn resize(&self,id:&str,rows:u16,cols:u16)->Result<()>{self.rpc(json!({"op":"resize","id":id,"rows":rows,"cols":cols}))?;Ok(())}
 #[cfg(test)]
 pub fn fit_view(&self,id:&str,rows:u16,cols:u16)->Result<bool>{self.fit_view_for_focus(id,rows,cols,false)}
 pub fn fit_view_for_focus(&self,id:&str,rows:u16,cols:u16,claim:bool)->Result<bool>{Ok(self.rpc(json!({"op":"fit-view","claim_view":claim,"id":id,"rows":rows,"cols":cols}))?==true)}
 pub fn release_view(&self,id:&str)->Result<()>{self.rpc(json!({"op":"release-view","id":id}))?;Ok(())}
 pub fn retained_lines(&self,id:&str)->Result<(Vec<String>,bool)>{
    Ok(serde_json::from_value(self.rpc(json!({"op":"retained-lines","id":id}))?)?)
 }
 pub fn snapshot(&self,id:&str,scroll:usize)->Result<Snapshot>{Ok(serde_json::from_value(self.rpc(json!({"op":"snapshot","id":id,"scroll":scroll}))?)?)}
 pub(crate) fn restart_pi(&self,id:&str,saved:&str)->Result<()>{
    ensure!(!self.skew,SKEW_NOTE);
    self.rpc(json!({"op":"restart-pi","id":id,"saved":saved}))?;Ok(())
 }
 pub fn restart_client(&self,id:&str)->Result<()>{
    self.rpc(json!({"op":"restart-client","id":id}))?;Ok(())
 }
 pub fn close(&self,id:&str)->Result<()>{self.rpc(json!({"op":"close","id":id}))?;Ok(())}
 pub fn stop_if_idle(&self)->Result<()>{self.rpc(json!({"op":"stop-if-idle"}))?;Ok(())}
 pub(crate) fn retire_if_safe(&self,state:&Path,rows:&[Info])->Result<bool>{
    if !self.can_replace { return Ok(false) }
    self.watch_upgrade()?;
    if rows.iter().any(|row|row.alive) || (self.legacy_protocol && legacy_host_has_pending_tasks(state)?){return Ok(false)}
    match self.stop_if_idle() {
        Ok(())=>Ok(true),
        Err(error) if error.to_string()==STOP_BUSY=>Ok(false),
        Err(error)=>Err(error),
    }
 }
}

fn legacy_host_has_pending_tasks(state:&Path)->Result<bool>{
    let path=state.join("window-tasks.sqlite3");
    ensure!(path.is_file(),"Cannot verify legacy host task ledger; leaving the host untouched");
    let db=rusqlite::Connection::open_with_flags(&path,rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    db.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF;")?;
    let has_table:bool=db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='tasks')",
        [],|row|row.get(0)
    )?;
    ensure!(has_table,"Cannot verify legacy host task ledger; leaving the host untouched");
    db.query_row("SELECT EXISTS(SELECT 1 FROM tasks WHERE status IN ('queued','sent'))",[],|row|row.get(0)).map_err(Into::into)
}
fn reported_build()->&'static str{
 #[cfg(test)] if std::env::var_os("MAID_LEGACY_FIXTURE").is_some(){return "previous-test-build"}
 BUILD
}
fn reported_host_build()->&'static str{
 #[cfg(test)] if std::env::var_os("MAID_DSH_REPLACEMENT_FIXTURE").is_some(){return "host-1-1111111111111111"}
 #[cfg(test)] if std::env::var_os("MAID_LEGACY_FIXTURE").is_some(){return "host-1-previous-test-build"}
 HOST_BUILD
}
fn reported_version()->&'static str{
 #[cfg(test)] if std::env::var_os("MAID_OLD_PROTOCOL_FIXTURE").is_some(){
     return if std::env::var_os("MAID_COMPATIBLE_LEGACY_FIXTURE").is_some(){"0.5.4"}else{"0.5.3"}
 }
 env!("CARGO_PKG_VERSION")
}
fn idle_timeout()->Duration{
 #[cfg(test)] if std::env::var_os("MAID_SHORT_IDLE_FIXTURE").is_some(){return Duration::from_millis(450)}
 Duration::from_secs(45)
}
fn init_task_ledger(db:&rusqlite::Connection)->Result<()> {
 bridge::init(db)?;
 crate::project_skill::init(db)?;
 db.execute_batch("CREATE TABLE IF NOT EXISTS receiving(window_id TEXT PRIMARY KEY,policy TEXT NOT NULL); CREATE TABLE IF NOT EXISTS tasks(task_id TEXT PRIMARY KEY,from_window TEXT NOT NULL,to_window TEXT NOT NULL,body TEXT NOT NULL,auto_return INTEGER NOT NULL,status TEXT DEFAULT 'queued',reply_summary TEXT DEFAULT '');")?;
 if !db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('tasks') WHERE name='failure_reason')",[],|r|r.get::<_,bool>(0))? {
     db.execute("ALTER TABLE tasks ADD COLUMN failure_reason TEXT NOT NULL DEFAULT ''",[])?;
 }
 if !db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('tasks') WHERE name='delivery_started')",[],|r|r.get::<_,bool>(0))? {
     db.execute("ALTER TABLE tasks ADD COLUMN delivery_started INTEGER NOT NULL DEFAULT 0",[])?;
 }
 if !db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('tasks') WHERE name='sent_at')",[],|r|r.get::<_,bool>(0))? {
     db.execute("ALTER TABLE tasks ADD COLUMN sent_at INTEGER NOT NULL DEFAULT 0",[])?;
 }
 if !db.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('tasks') WHERE name='mode')",[],|r|r.get::<_,bool>(0))? {
     db.execute("ALTER TABLE tasks ADD COLUMN mode TEXT NOT NULL DEFAULT 'legacy'",[])?;
 }
 db.execute_batch("CREATE INDEX IF NOT EXISTS tasks_awaiting_receipt ON tasks(to_window) WHERE status='sent'")?;
 Ok(())
}
fn start_task_ledger(db:&rusqlite::Connection)->Result<()> {
 init_task_ledger(db)?;
 db.execute("UPDATE tasks SET status='failed',failure_reason='host_restarted',delivery_started=0 WHERE status IN ('queued','sent')",[])?;
 Ok(())
}
pub fn serve(state:&Path)->Result<()>{std::fs::create_dir_all(state)?;
 let name=pipe::name(state)?;let mut listener=pipe::listener(&name,true)?;let db=rusqlite::Connection::open(state.join("window-tasks.sqlite3"))?;
 start_task_ledger(&db)?;
 crate::upgrade::init(&db)?;
 let mut hub=Hub{db:Some(db),state:state.to_string_lossy().into_owned(),..Default::default()};
 hub.restore_upgrade(|cp| {
    let cwd = Path::new(&cp.info.cwd);
    crate::history::validate(&cp.key, cwd)?;
    ensure!(!crate::external::active_history(state, cwd, &cp.key)?,
        "Saved conversation is already open in an external window");
    Ok(())
 })?;
 let hub=Arc::new(Mutex::new(hub));
 let clients=Arc::new(Mutex::new((0usize,std::time::Instant::now())));
 let observers=clients.clone();
 let mute=state.join("mute-sounds");
 let worker=hub.clone();thread::spawn(move||{
 #[cfg(windows)]
 let mut probes=std::collections::HashMap::<String,Instant>::new();
 #[cfg(windows)]
 let mut reconcile=Instant::now();
 loop{thread::sleep(Duration::from_millis(220));if let Ok(mut h)=worker.lock(){let mut c=observers.lock().unwrap();
 if c.0!=0 || h.entries.values().any(|e|e.session.alive()){c.1=std::time::Instant::now()}
 else if c.1.elapsed()>=idle_timeout() && h.can_stop_if_idle().unwrap_or(false) && h.checkpoint_upgrade().is_ok(){std::process::exit(0)}drop(c);
 h.release_exited_resume_claims();
 #[cfg(windows)]
 {
    // Probe at most one newly launched client per tick. A conversation may
    // acquire its writer lock well after the client has drawn its first frame.
    probes.retain(|id,_|h.entries.contains_key(id));
    // A manual Resume can launch into an occupied/error screen. Only
    // reconcile failures once the client has reached a usable prompt.
    if Instant::now()>=reconcile {
      reconcile=Instant::now()+Duration::from_secs(15);
      if let Ok(db)=h.db() {
        if db.query_row("SELECT EXISTS(SELECT 1 FROM upgrade_checkpoints WHERE progress='failed')",[],|r|r.get::<_,bool>(0)).unwrap_or(false) {
            for e in h.entries.values().filter(|e|e.history.is_some() && e.session.alive() && getinfo(e).activity=="Idle") {
                if let (Ok(cp),Ok(tx))=(h.checkpoint(e),db.unchecked_transaction()) {
                    if crate::upgrade::archive_resolved(&tx,&e.info.id,&cp).is_ok(){let _=tx.commit();}
                }
            }
        }
    }
    }
    if let Some(e)=h.entries.values_mut().find(|e|(e.info.kind=="pi" || (e.history.is_none()
        && matches!(e.info.kind.as_str(),"codex"|"grok"))) && e.session.alive()
        && probes.get(&e.info.id).is_none_or(|t|t.elapsed()>=Duration::from_secs(5))) {
        probes.insert(e.info.id.clone(),Instant::now());
        // An unchanged observer does not need a catalog scan under the hub lock.
        let unchanged=e.info.kind=="pi" && e.history.as_ref().is_some_and(|old|
            e.session.pi_identity().is_ok_and(|(id,file)|id==old.id && old.log.as_ref().is_some_and(|rel|file.ends_with(rel))));
        if !unchanged {let _=e.bind_saved_client();}
    }
 }
 if let Err(e)=h.stage_clean_exits(){eprintln!("Saving exited windows: {e}");}
 if let Err(e)=h.advance_upgrade(){eprintln!("Upgrade shutdown: {e}");}
 if let Err(e)=h.pump(){eprintln!("Task queue: {e}");}h.recover_interrupts();
 let Hub{notifications,entries,..}=&mut *h;
 let events=notifications.poll(entries);
 drop(h);
 sounds::dispatch(&events, &mute, sounds::play);
 }}});let next=AtomicU64::new(1);
 loop{let connected=pipe::accept(&listener)?;let mut f=listener;if connected{clients.lock().unwrap().0+=1;}listener=pipe::listener(&name,false)?;if !connected{continue}
 let active=clients.clone();
 let data=hub.clone();let id=next.fetch_add(1,Ordering::Relaxed);thread::spawn(move ||{
 let mut negotiated=false;
 while let Ok(v)=read_frame(&mut f){
 if v["op"]=="hello" {
    negotiated=v["protocol"]==1;
    let reply=if negotiated{
        let hello=json!({"ok":{"service":"maid.sessions","protocol":1,"ready":true,"client_color":true,"build":reported_build(),"version":reported_version(),"host_build":reported_host_build(),"upgrade_resume":1,"durable_stage":true,"identity_check":true,"target_check":true,"view_resize":true,"receipt_review":true}});
        #[cfg(test)]
        let hello=if std::env::var_os("MAID_NO_IDENTITY_FIXTURE").is_some(){
            let mut legacy=hello;
            legacy["ok"].as_object_mut().unwrap().remove("identity_check");
            legacy
        }else{hello};
        #[cfg(test)]
        let hello=if std::env::var_os("MAID_OLD_PROTOCOL_FIXTURE").is_some(){
            let mut legacy=hello;
            legacy["ok"].as_object_mut().unwrap().remove("host_build");
            legacy["ok"].as_object_mut().unwrap().remove("upgrade_resume");
            legacy["ok"].as_object_mut().unwrap().remove("view_resize");
            legacy["ok"].as_object_mut().unwrap().remove("receipt_review");
            legacy
        }else{hello};
        hello
    }else{json!({"error":"Unsupported session protocol"})};
    if send(&mut f,&reply).is_err() || !negotiated{break} continue
 }
 if !negotiated {let _=send(&mut f,&json!({"error":"Session handshake required; no action was sent"}));break}
 let mut h=match data.lock(){Ok(l)=>l,Err(_)=>break};
 if v["op"]=="stop-if-idle" {
    match h.can_stop_if_idle().and_then(|idle| {
        if idle { h.checkpoint_upgrade()?; }
        Ok(idle)
    }) {
        Ok(true) => { let _=send(&mut f,&json!({"ok":null}));std::process::exit(0); }
        Ok(false) => { let _=send(&mut f,&json!({"error":STOP_BUSY}));continue; }
        Err(error) => { let _=send(&mut f,&json!({"error":format!("Cannot verify host shutdown safety: {error:#}")}));continue; }
    }
 }
 let result=h.op(id,v);drop(h);let response=match result{Ok(v)=>json!({"ok":v}),Err(e)=>json!({"error":format!("{e:#}")})};if send(&mut f,&response).is_err(){break;}}
 if let Ok(mut h)=data.lock(){h.detach(id);} let mut c=active.lock().unwrap();c.0-=1;c.1=std::time::Instant::now(); });}
}
#[cfg(windows)]
mod pipe {
 use super::*;
 use std::{ffi::OsStr,hash::{Hash,Hasher},io,os::windows::{ffi::OsStrExt,fs::OpenOptionsExt,io::{AsRawHandle,FromRawHandle,OwnedHandle}},ptr};
 use winapi::shared::winerror::{ERROR_ALREADY_EXISTS,ERROR_FILE_NOT_FOUND,ERROR_IO_PENDING,WAIT_TIMEOUT};
 use winapi::um::{
  winnt::{HANDLE,TOKEN_QUERY,TokenUser,TOKEN_USER,PROCESS_QUERY_LIMITED_INFORMATION,SYNCHRONIZE},
  processthreadsapi::{GetCurrentProcess,OpenProcess,OpenProcessToken},
  securitybaseapi::GetTokenInformation,
  namedpipeapi::{ConnectNamedPipe,CreateNamedPipeW},
  winbase::{GetNamedPipeServerProcessId,LocalFree,FILE_FLAG_OVERLAPPED,WAIT_OBJECT_0},
  handleapi::INVALID_HANDLE_VALUE,minwinbase::{OVERLAPPED,SECURITY_ATTRIBUTES},
  fileapi::{ReadFile,WriteFile},ioapiset::{CancelIoEx,GetOverlappedResult},
  errhandlingapi::SetLastError,
  synchapi::{CreateEventW,OpenEventW,ResetEvent,WaitForSingleObject}};
 use winapi::shared::sddl::{ConvertSidToStringSidW,ConvertStringSecurityDescriptorToSecurityDescriptorW};
 fn wide(s:&str)->Vec<u16>{OsStr::new(s).encode_wide().chain(Some(0)).collect()}
 fn sid(process:HANDLE)->Result<String>{unsafe{
  let mut handle=ptr::null_mut();if OpenProcessToken(process,TOKEN_QUERY,&mut handle)==0{return Err(std::io::Error::last_os_error().into());}
  let token=OwnedHandle::from_raw_handle(handle.cast());let mut n=0;
  GetTokenInformation(token.as_raw_handle().cast(),TokenUser,ptr::null_mut(),0,&mut n);ensure!(n>0,"No token identity");
  let mut buf=vec![0usize;(n as usize).div_ceil(std::mem::size_of::<usize>())];if GetTokenInformation(token.as_raw_handle().cast(),TokenUser,buf.as_mut_ptr().cast(),n,&mut n)==0{return Err(std::io::Error::last_os_error().into());}
  let mut strptr=ptr::null_mut();if ConvertSidToStringSidW((*(buf.as_ptr() as *const TOKEN_USER)).User.Sid,&mut strptr)==0{return Err(std::io::Error::last_os_error().into());}
  let mut len=0;while *strptr.add(len)!=0{len+=1;}let s=String::from_utf16_lossy(std::slice::from_raw_parts(strptr,len));LocalFree(strptr.cast());Ok(s)
 }}
 fn resume_label(key:&crate::history::Key,root:&Path)->Result<(String,Vec<u16>)>{
    key.client.resume_spec(&key.id)?;
    let owner=sid(unsafe{GetCurrentProcess()})?;
    // Keep the canonical local store out of the name, and keep the key
    // stable across Rust or MAID versions. It is a local collision guard.
    let fingerprint=root.to_string_lossy().to_lowercase().bytes().fold(0xcbf29ce484222325u64,
        |hash,byte|(hash^u64::from(byte)).wrapping_mul(0x100000001b3));
    let name=wide(&format!(r"Global\MAID-resume-v1-{owner}-{fingerprint:016x}-{}-{}",key.client.kind(),key.id.to_ascii_lowercase()));
    Ok((owner,name))
 }
 // An event is used as a lifetime token, not as a thread-owned mutex. It
 // remains registered after the request connection closes and disappears with
 // the last handle, including after a host crash. Do not inherit the handle.
 pub struct ResumeClaim{_event:OwnedHandle}
 impl ResumeClaim{
    pub fn acquire(key:&crate::history::Key,root:&Path)->Result<Self>{
        let (owner,name)=resume_label(key,root)?;
        let policy=wide(&format!("O:{owner}D:P(A;;GA;;;{owner})"));
        unsafe{
            let mut desc=ptr::null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(policy.as_ptr(),1,&mut desc,ptr::null_mut())==0{
                return Err(io::Error::last_os_error()).context("Cannot secure saved conversation reservation");
            }
            let mut sa=SECURITY_ATTRIBUTES{nLength:std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,lpSecurityDescriptor:desc,bInheritHandle:0};
            SetLastError(0);
            let handle=CreateEventW(&mut sa,1,0,name.as_ptr());
            let error=io::Error::last_os_error();
            LocalFree(desc.cast());
            if handle.is_null(){return Err(error).context("Cannot reserve this conversation across MAID hosts")}
            let handle=OwnedHandle::from_raw_handle(handle.cast());
            ensure!(error.raw_os_error()!=Some(ERROR_ALREADY_EXISTS as i32),"{RESUME_MANAGED}");
            Ok(Self{_event:handle})
        }
    }
 }
 pub fn resume_is_managed(key:&crate::history::Key,root:&Path)->Result<bool>{
    let (_,name)=resume_label(key,root)?;
    let handle=unsafe{OpenEventW(SYNCHRONIZE,0,name.as_ptr())};
    if handle.is_null(){
        let error=io::Error::last_os_error();
        return if error.raw_os_error()==Some(ERROR_FILE_NOT_FOUND as i32){Ok(false)}else{Err(error.into())}
    }
    drop(unsafe{OwnedHandle::from_raw_handle(handle.cast())});
    Ok(true)
 }
 pub fn name(p:&Path)->Result<String>{let abs=std::path::absolute(p)?;let path=abs.canonicalize().unwrap_or(abs);let mut h=std::collections::hash_map::DefaultHasher::new();
 path.as_os_str().to_string_lossy().to_lowercase().hash(&mut h);let sid=sid(unsafe{GetCurrentProcess()})?;Ok(format!(r"\\.\pipe\MAID-native-v3-{}-{:016x}",sid,h.finish()))}
 fn open_file(name:&str,flags:u32)->Result<File>{let f=std::fs::OpenOptions::new().read(true).write(true).custom_flags(0x0010_0000 | flags).open(name)?; // SECURITY_SQOS_PRESENT | SECURITY_ANONYMOUS
 unsafe{let mut pid=0;if GetNamedPipeServerProcessId(f.as_raw_handle().cast(),&mut pid)==0{return Err(std::io::Error::last_os_error().into());}
 let handle=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,0,pid);if handle.is_null(){return Err(std::io::Error::last_os_error().into());}
 let h=OwnedHandle::from_raw_handle(handle.cast());ensure!(sid(h.as_raw_handle().cast())?==sid(GetCurrentProcess())?,"Native host belongs to another Windows user");}
 Ok(f)}
 #[cfg(test)] pub fn open(name:&str)->Result<File>{open_file(name,0)}
 pub struct Client{file:File,event:OwnedHandle}
 impl Client{
    pub fn open(name:&str)->Result<Self>{
        let file=open_file(name,FILE_FLAG_OVERLAPPED)?;
        let event=unsafe{CreateEventW(ptr::null_mut(),1,0,ptr::null())};
        if event.is_null(){return Err(io::Error::last_os_error().into());}
        Ok(Self{file,event:unsafe{OwnedHandle::from_raw_handle(event.cast())}})
    }
    pub fn call(&mut self,value:&Value,timeout:Duration)->Result<Value>{
        let mut io=Exchange{client:self,deadline:Instant::now()+timeout};
        send(&mut io,value)?;
        read_frame(&mut io)
    }
 }
 struct Exchange<'a>{client:&'a mut Client,deadline:Instant}
 impl Exchange<'_>{
    fn timeout()->io::Error{io::Error::new(io::ErrorKind::TimedOut,"no reply from the local session host")}
    fn transfer(&mut self,invoke:impl FnOnce(HANDLE,*mut OVERLAPPED,*mut u32)->i32)->io::Result<usize>{
        if Instant::now()>=self.deadline{return Err(Self::timeout())}
        let handle=self.client.file.as_raw_handle().cast();
        let event=self.client.event.as_raw_handle().cast();
        unsafe{
            if ResetEvent(event)==0{return Err(io::Error::last_os_error())}
            let mut op:OVERLAPPED=std::mem::zeroed();
            op.hEvent=event;
            let mut count=0;
            if invoke(handle,&mut op,&mut count)==0{
                let error=io::Error::last_os_error();
                if error.raw_os_error()!=Some(ERROR_IO_PENDING as i32){return Err(error)}
                let left=self.deadline.saturating_duration_since(Instant::now());
                let wait=WaitForSingleObject(event,left.as_nanos().div_ceil(1_000_000) as u32);
                if wait!=WAIT_OBJECT_0{
                    let error=if wait==WAIT_TIMEOUT{Self::timeout()}else{io::Error::last_os_error()};
                    // Wait for the cancellation to finish before freeing OVERLAPPED
                    // or the caller's buffer, even if completion raced the timeout.
                    CancelIoEx(handle,&mut op);
                    GetOverlappedResult(handle,&mut op,&mut count,1);
                    return Err(error);
                }
            }
            if GetOverlappedResult(handle,&mut op,&mut count,0)==0{return Err(io::Error::last_os_error())}
            Ok(count as usize)
        }
    }
 }
 impl Read for Exchange<'_>{
    fn read(&mut self,b:&mut [u8])->io::Result<usize>{
        if b.is_empty(){return Ok(0)}
        self.transfer(|h,op,n|unsafe{ReadFile(h,b.as_mut_ptr().cast(),b.len() as u32,n,op)})
    }
 }
 impl Write for Exchange<'_>{
    fn write(&mut self,b:&[u8])->io::Result<usize>{
        if b.is_empty(){return Ok(0)}
        self.transfer(|h,op,n|unsafe{WriteFile(h,b.as_ptr().cast(),b.len() as u32,n,op)})
    }
    fn flush(&mut self)->io::Result<()>{Ok(())}
 }
 pub fn listener(name:&str,first:bool)->Result<File>{unsafe{
  let owner=sid(GetCurrentProcess())?;let sddl=wide(&format!("O:{owner}D:P(A;;GA;;;{owner})"));let mut desc=ptr::null_mut();
  if ConvertStringSecurityDescriptorToSecurityDescriptorW(sddl.as_ptr(),1,&mut desc,ptr::null_mut())==0{return Err(std::io::Error::last_os_error().into());}
  let mut sa=SECURITY_ATTRIBUTES{nLength:std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,lpSecurityDescriptor:desc,bInheritHandle:0};
  let h=CreateNamedPipeW(wide(name).as_ptr(),3 | if first {0x0008_0000}else{0},8,255,65536,65536,500,&mut sa); // duplex, reject remote clients, byte mode
  let err=std::io::Error::last_os_error();LocalFree(desc.cast());if h==INVALID_HANDLE_VALUE{return Err(err.into());}Ok(File::from_raw_handle(h.cast()))
 }}
 pub fn accept(f:&File)->Result<bool>{if unsafe{ConnectNamedPipe(f.as_raw_handle().cast(),ptr::null_mut())}==0{let e=std::io::Error::last_os_error();return match e.raw_os_error(){Some(535)=>Ok(true),Some(232)|Some(109)|Some(233)=>Ok(false),_=>Err(e.into())}}Ok(true)}
}
#[cfg(not(windows))]
mod pipe{
    use super::*;
    pub struct ResumeClaim;
    impl ResumeClaim{pub fn acquire(_:&crate::history::Key,_:&Path)->Result<Self>{bail!("Windows only")}}
    pub fn resume_is_managed(_:&crate::history::Key,_:&Path)->Result<bool>{Ok(false)}
    pub struct Client;
    impl Client{
        pub fn open(_: &str)->Result<Self>{bail!("Windows only")}
        pub fn call(&mut self,_:&Value,_:Duration)->Result<Value>{bail!("Windows only")}
    }
    pub fn name(_: &Path)->Result<String>{bail!("Native host requires Windows")}
    pub fn listener(_: &str,_:bool)->Result<File>{bail!("Windows only")}
    pub fn accept(_:&File)->Result<bool>{bail!("Windows only")}
}
#[cfg(all(test,windows))]
mod tests {
 #[test]
 #[ignore="requires installed AGY; clean temporary profile, no input"]
 fn agy_clean_startup_gate() -> Result<()> {
    let base=std::env::temp_dir().join(format!("maid-agy-onboarding-{}",crate::test_run_id()));
    std::fs::create_dir(&base)?;
    let project=base.join("project");
    let profile=base.join("profile");
    std::fs::create_dir(&project)?;
    std::fs::create_dir(&profile)?;
    let home=profile.to_str().context("Invalid profile path")?;
    let s=Session::spawn_with_args(&project,"agy",36,120,Some(true),
        &[("USERPROFILE",home),("HOME",home),("APPDATA",home),("LOCALAPPDATA",home),
          ("GEMINI_CLI_HOME",home),("XDG_CONFIG_HOME",home),("XDG_DATA_HOME",home),
          ("HTTPS_PROXY","http://127.0.0.1:1"),("HTTP_PROXY","http://127.0.0.1:1")],
        &["--sandbox"])?;
    for (rows,cols) in [(36,120),(24,84),(48,160)] {
        s.resize(rows,cols)?;
        let until=Instant::now()+Duration::from_secs(12);
        loop {
            thread::sleep(Duration::from_millis(400));
            let p=s.parser.lock().unwrap();
            let screen=p.screen();
            let hint=target_hint("agy",screen);
            if matches!(hint,Some("agy_theme_setup"|"agy_data_consent"|"project_trust"|"agy_eligibility_failed")) {
                ensure!(client_blocks_submission("agy",screen) && !empty_dispatch_prompt("agy",screen),
                    "AGY startup permitted dispatch");
                eprintln!("{cols}x{rows}: {hint:?} activity={}",activity_label("agy",screen));
                assert_eq!(activity_label("agy",screen),
                    if hint==Some("agy_eligibility_failed") {"Error"} else {"Needs input"});
                break
            }
            ensure!(s.alive() && Instant::now()<until,"AGY gate not observed: {cols}x{rows} {hint:?} alive={} activity={}",s.alive(),activity_label("agy",screen));
        }
    }
    Ok(())
 }
 #[test]
 #[ignore="read-only post-upgrade audit; requires explicit index, role snapshot and expected live count"]
 fn restored_host_has_distinct_bindings_and_preserved_roles() -> Result<()> {
    let index=std::path::PathBuf::from(std::env::var("MAID_TEST_INDEX")?);
    let snapshot=std::path::PathBuf::from(std::env::var("MAID_TEST_ROLE_SNAPSHOT")?);
    let expected=std::env::var("MAID_TEST_LIVE_COUNT")?.parse::<usize>()?;
    ensure!(expected>0,"Expected a nonempty restored workspace");
    let state=crate::startup::installed_host_state(&index)?;
    let host=Host::negotiated_existing(&state)?;
    let before=crate::ledger::role_labels(&snapshot)?;
    let now=crate::ledger::role_labels(&state.parent().context("No state root")?.join("roles.sqlite3"))?;
    let rows=host.list()?;
    let bindings=host.upgrade_identities()?.context("Missing identity support")?;
    let mut seen=std::collections::HashSet::new();
    let mut named=0;
    for row in rows.iter().filter(|r|r.alive) {
        let id=bindings.get(&row.id).filter(|s|!s.is_empty()).context("Unbound live client")?;
        ensure!(seen.insert((&row.kind,id)),"Duplicate client binding");
        ensure!(before.get(&row.id)==now.get(&row.id),"Role differs from pre-upgrade snapshot");
        if now.get(&row.id).is_some_and(|s|!s.trim().is_empty()){named+=1;}
    }
    ensure!(seen.len()==expected,"Unexpected live count");
    println!("Distinct saved bindings: {}; unchanged named roles: {named}",seen.len());
    Ok(())
 }

 #[test]
 fn old_plan_guidance_is_read_only_and_requires_an_installed_build() -> Result<()> {
    let root=std::env::temp_dir().join(format!("maid-owner's-{}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
    let old="Release input or finish upgrading to 0.12.0-rc.15 before switching targets.";
    let current=root.join("releases/current/maid.exe");
    let missing=target_advice(old,&current).unwrap();
    assert!(missing.contains("Ctrl+]") && !missing.contains("maid.exe"));
    assert!(target_advice(&old.replace("0.12.0-rc.15","../other"),&root).is_none());
    assert!(target_advice("Connection lost",&root).is_none());
    let dir=root.join("releases/0.12.0-rc.15");
    std::fs::create_dir(&root)?;
    std::fs::create_dir(root.join("releases"))?;
    std::fs::create_dir(&dir)?;
    let exe=dir.join("maid.exe");
    std::fs::write(&exe,b"fixture")?;
    assert!(!target_advice(old,&current).unwrap().contains("maid.exe"));
    let config=dir.join("maid-install.json");
    let index=crate::startup::installed_index(&current)?;
    std::fs::write(&config,json!({"index":index}).to_string())?;
    let hint=target_advice(old,&current).unwrap();
    let started=target_advice("Recovery already started. Finish upgrading to 0.12.0-rc.15 first.",&current).unwrap();
    std::fs::remove_file(config)?;
    std::fs::remove_file(exe)?;
    std::fs::remove_dir(dir)?;
    std::fs::remove_dir(root.join("releases"))?;
    std::fs::remove_dir(root)?;
    assert!(hint.contains("owner''s") && hint.ends_with("maid.exe' --upgrade-host --check"));
    assert!(!started.contains("Ctrl+]") && started.ends_with("--check"));
    Ok(())
 }
 #[test]
 fn close_releases_only_its_own_upgrade_tracking() -> Result<()> {
    let db=rusqlite::Connection::open_in_memory()?;
    init_task_ledger(&db)?;
    crate::upgrade::init(&db)?;
    let mut h=Hub{db:Some(db),..Default::default()};
    let create=json!({"op":"create","kind":"shell","cwd":std::env::temp_dir(),"rows":16,"cols":80});
    let first=h.op(1,create.clone())?["id"].as_str().unwrap().to_owned();
    let other=h.op(1,create)?["id"].as_str().unwrap().to_owned();
    let old="host-1-1111111111111111";
    let next="host-1-2222222222222222";
    h.track_upgrade(old,Some("0.12.0-rc.15"),1)?;
    h.upgrading.as_mut().unwrap().1.extend([first.clone(),other.clone()]);
    let close=json!({"op":"close","id":first});
    h.entries.get_mut(&first).unwrap().writer=Some(7);
    assert!(h.check_target(next,Some("0.12.0-rc.16"),1).unwrap_err().to_string().contains("Ctrl+]"));
    h.db()?.execute("INSERT INTO upgrade_checkpoints VALUES (?1,?2,'{}','closing')",[first.as_str(),old])?;
    assert!(h.op(1,close.clone()).is_err());
    assert!(h.check_target(next,Some("0.12.0-rc.16"),1).unwrap_err().to_string().contains("Recovery already started"));
    h.entries.get_mut(&first).unwrap().writer=None;
    h.db()?.execute_batch("CREATE TRIGGER reject_close BEFORE DELETE ON upgrade_checkpoints BEGIN SELECT RAISE(ABORT,'blocked'); END;")?;
    assert!(h.op(1,close.clone()).is_err());
    assert!(h.entries.contains_key(&first) && h.upgrading.as_ref().unwrap().1.contains(&first));
    h.db()?.execute_batch("DROP TRIGGER reject_close")?;
    h.db()?.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return) VALUES ('pending',?1,?2,'test',0)",[&other,&first])?;
    h.db()?.execute_batch("CREATE TRIGGER reject_task BEFORE UPDATE ON tasks BEGIN SELECT RAISE(ABORT,'blocked'); END;")?;
    assert!(h.op(1,close.clone()).is_err());
    assert!(h.db()?.query_row("SELECT EXISTS(SELECT 1 FROM upgrade_checkpoints WHERE id=?1)",[&first],|r|r.get::<_,bool>(0))?);
    assert!(h.entries.contains_key(&first) && h.upgrading.as_ref().unwrap().1.contains(&first));
    h.db()?.execute_batch("DROP TRIGGER reject_task")?;
    h.op(1,close)?;
    assert_eq!(h.db()?.query_row("SELECT failure_reason FROM tasks WHERE task_id='pending'",[],|r|r.get::<_,String>(0))?,"target_closed");
    let tracked=&h.upgrading.as_ref().unwrap().1;
    assert!(!tracked.contains(&first) && tracked.contains(&other));
    h.track_upgrade(next,Some("0.12.0-rc.16"),1)?;
    assert_eq!(h.upgrading.as_ref().unwrap().0,next);
    Ok(())
 }
 #[test]
 fn upgrade_plan_advances_only_before_recovery() -> Result<()> {
    let db=rusqlite::Connection::open_in_memory()?;
    crate::upgrade::init(&db)?;
    let mut h=Hub{db:Some(db),..Default::default()};
    let a="host-1-1111111111111111";
    let b="host-1-2222222222222222";
    h.track_upgrade(a,Some("0.12.0-rc.9"),1)?;
    assert!(h.check_target(b,None,2).is_err());
    assert!(h.check_target(b,Some("0.12.0-rc.9"),2).is_err());
    h.check_target(b,Some("0.12.0-rc.10"),2)?;
    assert_eq!(h.upgrading.as_ref().unwrap().0,a);
    h.upgrading.as_mut().unwrap().1.insert("tracked".into());
    assert!(h.restart_client(2,"tracked",false).unwrap_err().to_string().contains("reserved"));
    h.upgrading.as_mut().unwrap().1.clear();
    h.db()?.execute("INSERT INTO upgrade_checkpoints VALUES ('x',?1,'{}','closing')",[a])?;
    assert!(h.track_upgrade(b,Some("0.12.0-rc.10"),2).is_err());
    assert!(h.restart_client(2,"x",false).unwrap_err().to_string().contains("checkpoint"));
    h.db()?.execute("UPDATE upgrade_checkpoints SET progress='pending'",[])?;
    assert!(h.track_upgrade(b,Some("0.12.0-rc.10"),2).is_err());
    h.db()?.execute("DELETE FROM upgrade_checkpoints",[])?;
    h.track_upgrade(b,Some("0.12.0-rc.10"),2)?;
    assert!(h.track_upgrade(a,Some("0.12.0-rc.9"),1).is_err());
    assert_eq!(h.upgrading.as_ref().unwrap().0,b);
    Ok(())
 }
 use super::*;
 #[test]
 fn deep_scrollback_snapshots_keep_only_the_requested_visible_rows() {
    let mut p=vt100::Parser::new(4,20,100);
    p.process((1..=80).map(|line|format!("LINE-{line:02}")).collect::<Vec<_>>().join("\r\n").as_bytes());
    for (offset,first) in [(76,1),(73,4),(0,77)] {
        let frame=snapshot_at(&mut p,offset,1);
        assert_eq!((frame.scroll,frame.max_scroll),(offset,Some(76)));
        let mut replay=vt100::Parser::new(frame.rows,frame.cols,0);
        replay.process(&frame.data);
        let expected=(first..first+4).map(|line|format!("LINE-{line:02}")).collect::<Vec<_>>().join("\n");
        assert_eq!(replay.screen().contents(),expected);
    }
 }
 #[test]
 fn scrollback_survives_restoring_a_cursor_saved_before_resize() {
    let mut p=vt100::Parser::new(30,80,100);
    for line in 1..=80 { p.process(format!("LINE-{line:02}\r\n").as_bytes()); }
    p.process(b"\x1b[30;78H\x1b7");
    p.set_size(26,48);
    p.process(b"\x1b8X");
    let live=snapshot_at(&mut p,0,1);
    let older=snapshot_at(&mut p,3,1);
    assert_eq!((live.rows,live.cols,live.cursor_position),(26,48,Some((25,48))));
    assert_eq!(older.scroll,3);
    assert_ne!(older.data,live.data);
    assert_eq!(p.screen().scrollback(),0);
 }
 #[test]
 fn shrinking_through_a_wide_cell_allows_erase_and_redraw() {
    let mut p=vt100::Parser::new(30,80,100);
    p.process("\x1b[15;48H\u{4e2d}".as_bytes());
    p.set_size(26,48);
    p.process(b"\x1b[15;48H\x1b[KX");
    let live=snapshot_at(&mut p,0,1);
    let mut view=vt100::Parser::new(live.rows,live.cols,0);
    view.process(&live.data);
    assert_eq!(view.screen().cell(14,47).unwrap().contents(),"X");
    p.set_size(26,1);
    p.process("\x1b[1;1H\u{4e2d}".as_bytes());
    assert_eq!(p.screen().cell(0,0).unwrap().contents(),"?");
 }
 #[test]
 fn snapshots_preserve_cursor_modes_and_bound_history() -> Result<()> {
    let mut p=vt100::Parser::new(3,12,20);
    p.process(b"1\r\n2\r\n3\r\n4\r\n5");
    let history=snapshot_at(&mut p,usize::MAX,7);
    assert_eq!((history.scroll,history.max_scroll),(2,Some(2)));
    assert_eq!(p.screen().scrollback(),0);
    p.process(b"\x1b[?1049h\x1b[?25l\x1b[?1000h\x1b[2;7H");
    let s=snapshot_at(&mut p,0,8);
    assert_eq!(s.cursor_position,Some((1,6)));
    assert!(s.hide_cursor && s.mouse_mode && s.alternate_screen);
    p.process(b"\x1b[?25h\x1b[?1000l\x1b[?1049l");
    let s=snapshot_at(&mut p,0,9);
    assert!(!s.hide_cursor && !s.mouse_mode && !s.alternate_screen);
    let legacy:Snapshot=serde_json::from_value(json!({"data":[],"rows":3,"cols":12,"scroll":0,"generation":2}))?;
    assert_eq!((legacy.cursor_position,legacy.max_scroll),(None,None));
    Ok(())
 }
 #[test]
 fn native_drag_snapshot_and_encoding()->Result<()>{
    let mut p=vt100::Parser::new(20,80,0);
    p.process(b"\x1b[?1000h\x1b[?1006h");
    assert!(!drag_capable(p.screen()));
    p.process(b"\x1b[?1002h");
    let mut front=vt100::Parser::new(20,80,0);
    front.process(&snapshot_at(&mut p,0,1).data);
    assert!(drag_capable(front.screen()));
    for (phase,expected) in [("down","0;8;3M"),("move","32;8;3M"),("older","64;8;3M"),("newer","65;8;3M"),("up","0;8;3m")]{
        assert_eq!(pointer_bytes(p.screen(),(20,80),(2,7),phase)?,format!("\x1b[<{expected}").as_bytes());
    }
    assert!(pointer_bytes(p.screen(),(20,80),(20,0),"down").is_err());
    assert!(pointer_bytes(p.screen(),(20,70),(0,0),"down").is_err());
    Ok(())
 }
 #[test]
 fn wheel_uses_child_coordinates_modes_and_lease() -> Result<()> {
    let mut p=vt100::Parser::new(24,300,20);
    assert!(wheel_bytes(p.screen(),1,2,true).is_err());
    p.process(b"\x1b[?1049h");
    assert_eq!(wheel_bytes(p.screen(),1,2,true)?,b"\x1b[A");
    p.process(b"\x1b[?1h");
    assert_eq!(wheel_bytes(p.screen(),1,2,false)?,b"\x1bOB");
    p.process(b"\x1b[?1000h");
    assert_eq!(wheel_bytes(p.screen(),1,2,false)?,b"\x1b[Ma#\x22");
    assert!(wheel_bytes(p.screen(),1,230,true).is_err());
    p.process(b"\x1b[?1005h");
    assert_eq!(wheel_bytes(p.screen(),1,230,true)?,b"\x1b[M\x60\xc4\x87\x22");
    p.process(b"\x1b[?1006h");
    assert_eq!(wheel_bytes(p.screen(),1,230,true)?,b"\x1b[<64;231;2M");
    assert!(wheel_bytes(p.screen(),24,2,true).is_err());
    let mut hub=Hub{db:Some(rusqlite::Connection::open_in_memory()?),..Default::default()};
    init_task_ledger(hub.db()?)?;
    let a=hub.op(1,json!({"op":"create","kind":"shell","cwd":std::env::temp_dir(),"rows":12,"cols":60}))?;
    let id=a["id"].as_str().unwrap();
    let wheel=json!({"op":"wheel","id":id,"row":1,"col":2,"up":true});
    assert!(hub.op(1,wheel.clone()).is_err());
    hub.op(1,json!({"op":"acquire","id":id}))?;
    let e=hub.entries.get_mut(id).unwrap();
    e.grant=Some(ReceiveGrant{left:8,expires:None,explicit:true,sent:None});
    e.session.parser.lock().unwrap().process(b"\x1b[?1000h\x1b[?1006h");
    assert!(hub.op(2,wheel.clone()).is_err());
    hub.op(1,wheel.clone())?;
    assert_eq!(hub.entries[id].grant.as_ref().unwrap().left,8);
    hub.entries[id].session.parser.lock().unwrap().process(b"\x1b[?1000l");
    assert!(hub.op(1,wheel).is_err());
    Ok(())
 }
 #[test]
 fn older_codex_placeholder_cannot_authorize_a_new_draft() {
    for cols in [22, 84, 160] {
        for draft in ["› private draft", "› [Pasted Content 1363 chars]", "›"] {
            let mut p=vt100::Parser::new(18,cols,0);
            p.process(format!("› Ask Codex to do anything\r\n{draft}\r\ngpt-test high · ~/project").as_bytes());
            assert!(!empty_dispatch_prompt("codex",p.screen()),"draft at {cols} columns");
            assert_ne!(activity_label("codex",p.screen()),"Idle");
            assert!(bridge::gate::observe("codex",p.screen())["model"].is_null());
            p.process("\r\n› Ask Codex to do anything\r\ngpt-test high · ~/project".as_bytes());
            assert!(empty_dispatch_prompt("codex",p.screen()));
            assert_eq!(activity_label("codex",p.screen()),"Idle");
        }
    }
 }
 #[test]
 fn codex_idle_prompt_after_soft_wrapped_border() {
    for cols in [22, 40] {
        let mut p = vt100::Parser::new(12, cols, 0);
        p.process(format!("{}\u{203a} Ask Codex to do anything", "\u{2500}".repeat(usize::from(cols))).as_bytes());
        assert!(p.screen().contents().contains("\u{2500}\u{203a}"));
        assert!(empty_dispatch_prompt("codex", p.screen()), "empty composer at {cols} columns");
        p.process(b" draft");
        assert!(!empty_dispatch_prompt("codex", p.screen()));
        p.process("\r\nWorking (22s, esc to interrupt)\r\n\u{203a} Ask Codex to do anything".as_bytes());
        assert!(!empty_dispatch_prompt("codex", p.screen()), "busy at {cols} columns");
    }
 }
 #[test]
 fn idle_ai_accepts_messages_without_grants_only_after_release()->Result<()>{
    let db=rusqlite::Connection::open_in_memory()?;
    init_task_ledger(&db)?;
    let mut h=Hub{db:Some(db),..Default::default()};
    let create=json!({"op":"create","kind":"shell","cwd":std::env::temp_dir(),"rows":16,"cols":90});
    let src=h.op(1,create.clone())?["id"].clone();
    for (kind,prompt) in [("codex","\u{203a} Ask Codex to do anything"),("agy",">\r\n? for shortcuts")]{
        let dst=h.op(1,create.clone())?["id"].clone();
        let id=dst.as_str().unwrap();
        let e=h.entries.get_mut(id).unwrap();
        e.grant=None;
        e.info.kind=kind.into();
        let parser=e.session.parser.clone();
        let frame=|s:&str|parser.lock().unwrap().process(format!("\x1b[2J\x1b[H{s}").as_bytes());
        h.op(2,json!({"op":"acquire","id":id}))?;
        frame(prompt);
        h.op(1,json!({"op":"dispatch","from":src,"to":dst,"mode":"message","body":"rem example"}))?;
        assert!(h.entries[id].delivery.is_none());
        frame("> draft");
        h.op(2,json!({"op":"release","id":id}))?;
        h.pump()?;
        assert!(h.entries[id].delivery.is_none());
        frame(prompt);
        for policy in [Policy::Manual,Policy::Disabled,Policy::Automatic] {
            h.op(1,json!({"op":"receive-policy","id":id,"policy":policy}))?;
            assert_eq!(load_policy(h.db()?,id)?,policy);
            if policy==Policy::Disabled{
                assert!(h.op(1,json!({"op":"dispatch","from":src,"to":id,"mode":"message","body":"rem blocked"})).is_err());
            }
            h.pump()?;
            assert_eq!(h.entries[id].delivery.is_some(),policy==Policy::Automatic);
        }
    }
    Ok(())
 }
 #[test]
 #[cfg(windows)]
 fn messages_bypass_receipts_but_not_locks_or_shell_permission()->Result<()>{
    let dir=std::env::temp_dir().join(format!("maid-messages-{}",crate::test_run_id()));
    std::fs::create_dir(&dir)?;
    let db=rusqlite::Connection::open_in_memory()?;
    init_task_ledger(&db)?;
    let mut h=Hub{db:Some(db),state:dir.display().to_string(),..Default::default()};
    let mut spawn=||h.op(1,json!({"op":"create","kind":"shell","cwd":dir,"rows":16,"cols":120}));
    let src=spawn()?["id"].clone();
    let dst=spawn()?["id"].clone();
    h.db()?.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,status) VALUES('old',?,?,'old',0,'sent')",[src.as_str().unwrap(),dst.as_str().unwrap()])?;
    let send=|body:&str|json!({"op":"dispatch","mode":"message","from":src,"to":dst,"body":body});
    let first=h.op(1,send("echo {task_id}>plain.txt"))?;
    assert!(h.entries[dst.as_str().unwrap()].delivery.is_none());
    h.op(2,json!({"op":"acquire","id":dst}))?;
    let second=h.op(1,send("echo unwanted"))?;
    let cancel=|task:&Value|json!({"op":"cancel-queued","id":dst,"task":task});
    h.op(1,cancel(&second))?;
    assert!(h.op(1,cancel(&second)).is_err());
    assert!(h.op(1,json!({"op":"ready","id":dst})).is_err());
    h.op(2,json!({"op":"release","id":dst}))?;
    h.op(1,json!({"op":"ready","id":dst}))?;
    let deadline=Instant::now()+Duration::from_secs(6);
    loop{
        h.pump()?;
        if h.db()?.query_row("SELECT status='delivered' FROM tasks WHERE task_id=?",[first.as_str().unwrap()],|r|r.get::<_,bool>(0))? &&
            std::fs::read_to_string(dir.join("plain.txt")).is_ok_and(|v|v.trim()=="{task_id}"){break}
        ensure!(Instant::now()<deadline,"Message not delivered");
        thread::sleep(Duration::from_millis(30));
    }
    assert!(h.op(1,cancel(&first)).is_err());
    let mut ids=vec![];
    for _ in 0..2{
        let task=h.op(1,json!({"op":"dispatch","from":src,"to":dst,"body":"echo {task_id}","mode":"task","auto":true}))?;
        h.op(1,json!({"op":"ready","id":dst}))?;
        let limit=Instant::now()+Duration::from_secs(6);
        loop {
            h.pump()?;
            if h.db()?.query_row("SELECT status='sent' FROM tasks WHERE task_id=?",[task.as_str().unwrap()],|r|r.get::<_,bool>(0))?{break}
            ensure!(Instant::now()<limit,"Another receipt blocked delivery");
            thread::sleep(Duration::from_millis(30));
        }
        ids.push(task);
    }
    let token=h.entries[dst.as_str().unwrap()].token.clone();
    for task in ids.iter().rev(){
        h.op(1,json!({"op":"reply","task":task,"token":token,"summary":"ok"}))?;
    }
    assert!(h.db()?.query_row("SELECT status='sent' FROM tasks WHERE task_id='old'",[],|r|r.get::<_,bool>(0))?);
    Ok(())
 }
 #[cfg(windows)]
 #[test]
 fn receiving_limits_serialize_tasks_and_stop_without_draining() -> Result<()> {
    let dir=std::env::temp_dir().join(format!("maid-receive-grant-{}",crate::test_run_id()));
    std::fs::create_dir(&dir)?;
    let db=rusqlite::Connection::open_in_memory()?;
    init_task_ledger(&db)?;
    let mut h=Hub{db:Some(db),state:dir.display().to_string(),..Default::default()};
    let a=h.op(1,json!({"op":"create","kind":"shell","cwd":dir,"rows":16,"cols":120}))?;
    let b=h.op(1,json!({"op":"create","kind":"shell","cwd":dir,"rows":16,"cols":120}))?;
    let (src,dst)=(a["id"].as_str().unwrap(),b["id"].as_str().unwrap());
    let token=h.entries[dst].token.clone();
    let status=|h:&Hub,task:&Value|->Result<String>{Ok(h.db()?.query_row("SELECT status FROM tasks WHERE task_id=?",[task.as_str().unwrap()],|r|r.get(0))?)};
    let wait=|h:&mut Hub,task:&Value|->Result<()>{
        let end=Instant::now()+Duration::from_secs(6);
        while Instant::now()<end {
            h.pump()?;
            if status(h,task)?=="sent"{return Ok(())}
            thread::sleep(Duration::from_millis(40));
        }
        bail!("Task did not leave the queue");
    };
    h.op(1,json!({"op":"receive-stop","id":dst}))?;
    for (kind, dialog, hint, cols) in [
        ("dsh","Add a model provider (API key)\r\nSkip this step","dsh_setup",100),
        ("dsh","Turn error - no API key for provider route","dsh_provider",100),
        ("dsh","\u{25cf} Starting DSH\u{2026}","dsh_startup",100),
        ("grok","Approve in your browser to finish signing in.\r\nWaiting for approval...\r\nctrl+q quit","grok_sign_in",84),
        ("pi","Error: model_not_found","model_error",100),
        ("pi","No models available. Use /login to log into a provider","pi_no_models",100),
        ("claude","\u{276f} No, exit\r\nYes, I trust this folder\r\nEnter to confirm \u{b7} Esc to cancel","project_trust",84),
        ("codex","Update available!\r\n1. Update now\r\n2. Skip","update_available",120),
        ("agy","Do you trust the contents of this project?\r\nYes, I trust this folder","project_trust",30),
    ] {
        h.entries.get_mut(dst).unwrap().info.kind=kind.into();
        let screen = h.entries[dst].session.parser.clone();
        {
            let mut parser = screen.lock().unwrap();
            parser.set_size(16, cols);
            parser.process(b"\x1b[2J\x1b[H");
        }
        h.op(1,json!({"op":"ready","id":dst}))?;
        screen.lock().unwrap().process(dialog.as_bytes());
        let task=h.op(1,json!({"op":"queue","from":src,"to":dst,"body":"echo guard"}))?;
        assert_eq!(status(&h,&task)?,"queued");
        assert!(h.entries[dst].grant.is_none());
        for op in ["ready","receive-grant"] {
            assert!(h.op(1,json!({"op":op,"id":dst,"count":1,"minutes":5})).is_err());
        }
        let rows=h.op(1,json!({"op":"tasks"}))?;
        assert!(rows.as_array().unwrap().iter().any(|r|r["task_id"]==task && r["target_hint"]==hint));
        h.db()?.execute("DELETE FROM tasks WHERE task_id=?", [task.as_str().unwrap()])?;
        let mut parser = screen.lock().unwrap();
        parser.process(b"\x1b[2J\x1b[H");
        assert_eq!(target_hint(kind, parser.screen()), None);
        parser.set_size(16, 120);
    }
    h.entries.get_mut(dst).unwrap().info.kind="shell".into();
    let mut tasks=Vec::new();
    for body in ["echo FIRST", "echo SECOND", "echo THIRD", "echo FOURTH", "echo FIFTH"] {
        tasks.push(h.op(1,json!({"op":"queue","from":src,"to":dst,"body":body}))?);
    }
    h.op(1,json!({"op":"receive-grant","id":dst,"count":2,"minutes":5}))?;
    wait(&mut h,&tasks[0])?;
    h.pump()?;
    assert_eq!(status(&h,&tasks[1])?,"queued");
    assert!(h.op(1,json!({"op":"reply","task":tasks[0],"summary":"first","token":"bad"})).is_err());
    assert_eq!(status(&h,&tasks[0])?,"sent");
    h.op(1,json!({"op":"reply","task":tasks[0],"summary":"first","token":token}))?;
    h.pump()?;
    assert_eq!(status(&h,&tasks[1])?,"queued");
    wait(&mut h,&tasks[1])?;
    h.op(1,json!({"op":"reply","task":tasks[1],"summary":"second","token":token}))?;
    h.pump()?;
    assert_eq!(status(&h,&tasks[2])?,"queued");
    h.op(1,json!({"op":"receive-grant","id":dst,"count":0,"minutes":0}))?;
    assert_eq!(getinfo(&h.entries[dst]).receive_left,u64::MAX);
    // The previous receive can be acknowledged before the PTY writer has
    // returned from flush; wait for actual submission, not CPU timing.
    wait(&mut h,&tasks[2])?;
    h.op(1,json!({"op":"reply","task":tasks[2],"summary":"third","token":token}))?;
    wait(&mut h,&tasks[3])?;
    h.op(2,json!({"op":"receive-stop","id":dst}))?;
    h.op(1,json!({"op":"reply","task":tasks[3],"summary":"fourth","token":token}))?;
    assert_eq!(getinfo(&h.entries[dst]).receive_left,0);
    let deadline = Instant::now() + Duration::from_secs(1);
    while h.entries[dst].session.submitting() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(!h.entries[dst].session.submitting());
    h.pump()?;
    h.op(2,json!({"op":"acquire","id":dst}))?;
    assert!(h.op(1,json!({"op":"receive-grant","id":dst,"count":0,"minutes":0})).is_err());
    h.op(2,json!({"op":"release","id":dst}))?;
    // Inject a past deadline without waiting a minute. The queued item remains intact.
    h.entries.get_mut(dst).unwrap().grant=Some(ReceiveGrant{left:3,expires:Some(Instant::now()),explicit:true,sent:None});
    h.pump()?;
    assert_eq!(getinfo(&h.entries[dst]).receive_left,0);
    assert_eq!(status(&h,&tasks[4])?,"queued");
    drop(h);
    // ConPTY can hold the child cwd briefly after the job exits.
    for _ in 0..40 {
        if std::fs::remove_dir(&dir).is_ok() {return Ok(())}
        thread::sleep(Duration::from_millis(25));
    }
    std::fs::remove_dir(dir).context("Clean up the isolated shell fixture")
 }

 #[test]
 fn numeric_codex_approval_keys_preserve_only_the_active_receipt_grant() -> Result<()> {
    let db = rusqlite::Connection::open_in_memory()?;
    init_task_ledger(&db)?;
    let mut h = Hub{db:Some(db), ..Default::default()};
    let info = h.op(1, json!({"op":"create","kind":"shell","cwd":std::env::temp_dir(),"rows":16,"cols":34}))?;
    let id = info["id"].as_str().unwrap();
    h.op(1,json!({"op":"acquire","id":id}))?;
    let entry = h.entries.get_mut(id).unwrap();
    entry.info.kind = "codex".into();
    let parser = entry.session.parser.clone();
    h.db()?.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,status)
        VALUES('fixture','source',?1,'demo',0,'sent')",[id])?;
    let approval = b"\x1b[2J\x1b[HAllow the maid_receipts MCP server to run tool \"reply\"?\r\n1. Allow once\r\n2. Allow for this session\r\n3. Reject";
    for (bytes, active_menu, task_status, expected) in [
        (b"1".as_slice(), true, "sent", 4),
        (b"2", true, "sent", 4),
        (b"3", true, "sent", 4),
        (b"\r", true, "sent", 4),
        (b"\x1b[A", true, "sent", 4),
        (b"12", true, "sent", 0),
        (b"\x03", true, "sent", 0),
        (b"\x1b", true, "sent", 0),
        (b"2", false, "sent", 0),
        (b"2", true, "done", 0),
    ] {
        h.db()?.execute("UPDATE tasks SET status=?1 WHERE task_id='fixture'",[task_status])?;
        let mut p = parser.lock().unwrap();
        p.process(approval);
        if !active_menu {p.process("\r\n\u{203a} Ask Codex to do anything".as_bytes());}
        drop(p);
        h.entries.get_mut(id).unwrap().grant = Some(ReceiveGrant{
            left:4, expires:None, explicit:true, sent:Some((Instant::now(),0)),
        });
        h.op(1,json!({"op":"input","id":id,"bytes":bytes}))?;
        assert_eq!(getinfo(&h.entries[id]).receive_left, expected, "{bytes:?}, {active_menu}, {task_status}");
    }
    Ok(())
 }

 #[test]
 fn agy_eligibility_hint_keeps_sent_and_queued_ledger_states() -> Result<()> {
    let db = rusqlite::Connection::open_in_memory()?;
    init_task_ledger(&db)?;
    let mut h = Hub{db:Some(db), ..Default::default()};
    let info = h.op(1, json!({"op":"create","kind":"shell","cwd":std::env::temp_dir(),"rows":16,"cols":22}))?;
    let id = info["id"].as_str().unwrap();
    let e = h.entries.get_mut(id).unwrap();
    e.info.kind = "agy".into();
    e.session.parser.lock().unwrap().process(b"\x1b[2J\x1b[HError: Eligibility check failed\r\n>");
    for status in ["sent","queued"] {
        h.db()?.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,status)
            VALUES(?1,'source',?2,'demo',0,?1)",[status,id])?;
    }
    let rows = h.op(1,json!({"op":"tasks"}))?;
    for status in ["sent","queued"] {
        let row=rows.as_array().unwrap().iter().find(|t|t["task_id"]==status).unwrap();
        assert_eq!(row["status"],status);
        assert_eq!(row["target_hint"],"agy_eligibility_failed");
    }
    Ok(())
 }

 #[test]
 fn agy_dispatch_waits_for_a_clean_composer_after_startup_or_client_errors() -> Result<()> {
    let db = rusqlite::Connection::open_in_memory()?;
    init_task_ledger(&db)?;
    let mut h = Hub{db:Some(db), ..Default::default()};
    let dir = std::env::temp_dir();
    let source = h.op(1, json!({"op":"create","kind":"shell","cwd":dir,"rows":16,"cols":34}))?;
    let target = h.op(1, json!({"op":"create","kind":"shell","cwd":dir,"rows":16,"cols":34}))?;
    let id = target["id"].as_str().unwrap();
    let entry = h.entries.get_mut(id).unwrap();
    entry.info.kind = "agy".into();
    entry.grant = None;
    let parser = entry.session.parser.clone();
    let set_screen = |text: &str| {
        let mut p = parser.lock().unwrap();
        p.process(b"\x1b[2J\x1b[H");
        p.process(text.as_bytes());
    };
    let task = h.op(1, json!({"op":"queue","from":source["id"],"to":id,"body":"rem synthetic-delivery"}))?;
    for (screen, hint) in [
        ("Error: Eligibility check failed\r\n>\r\n? for shortcuts", "agy_eligibility_failed"),
        (">\r\n> existing draft\r\n? for shortcuts", "waiting_for_prompt"),
        (">\r\nWorking (esc to interrupt)\r\n>\r\n? for shortcuts", "waiting_for_prompt"),
        (">\r\nRun this command?\r\n1. Yes, run command\r\n4. No, cancel", "approval_prompt"),
    ] {
        set_screen(screen);
        h.op(1, json!({"op":"ready","id":id}))?;
        h.pump()?;
        let rows = h.op(1, json!({"op":"tasks"}))?;
        let row = rows.as_array().unwrap().iter().find(|t|t["task_id"]==task).unwrap();
        assert_eq!(row["status"], "queued");
        assert_eq!(row["submitting"], false, "{screen}");
        assert_eq!(row["target_hint"], hint);
        assert_eq!(getinfo(&h.entries[id]).receive_left, 1);
    }
    set_screen("> Auto mode: edits & safe commands auto-approved\r\n? for shortcuts");
    h.pump()?;
    let rows = h.op(1, json!({"op":"tasks"}))?;
    let row = rows.as_array().unwrap().iter().find(|t|t["task_id"]==task).unwrap();
    assert_eq!(row["submitting"], true);
    assert_eq!(getinfo(&h.entries[id]).receive_left, 0);
    Ok(())
 }

 #[test]
 fn codex_exit_keeps_a_sanitized_late_startup_diagnostic() -> Result<()> {
    let db = rusqlite::Connection::open_in_memory()?;
    init_task_ledger(&db)?;
    let mut hub = Hub{db:Some(db), ..Default::default()};
    let cwd = std::env::temp_dir();
    let target = hub.op(1, json!({"op":"create","kind":"shell","cwd":cwd,"rows":20,"cols":38}))?;
    let id = target["id"].as_str().unwrap();
    let entry = hub.entries.get_mut(id).unwrap();
    entry.info.kind = "codex".into();
    entry.grant = None;
    entry.session.input(b"exit\r")?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while hub.entries[id].session.alive() {
        ensure!(Instant::now() < deadline, "Synthetic shell did not exit");
        thread::sleep(Duration::from_millis(20));
    }
    hub.db()?.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,status,failure_reason)
        VALUES('pending','source',?1,'demo',0,'queued',''),
              ('uncertain','source',?1,'demo',0,'failed','submission_uncertain')",[id])?;
    hub.pump()?;
    let reason = |hub: &Hub, task| -> Result<String> {
        Ok(hub.db()?.query_row("SELECT failure_reason FROM tasks WHERE task_id=?1", [task], |r| r.get(0))?)
    };
    assert_eq!(reason(&hub, "pending")?, "target_exited");
    let entry = &hub.entries[id];
    {
        let mut parser = entry.session.parser.lock().unwrap();
        parser.process(b"\x1b[2J\x1b[HError: failed to migrate state DB at C:\\Example\\state_5.sqlite\r\nwhile executing migration 23: unable to open database file");
        entry.session.generation.fetch_add(1, Ordering::Release);
    }
    hub.pump()?;
    assert_eq!(reason(&hub, "pending")?, "codex_state_db");
    assert_eq!(reason(&hub, "uncertain")?, "submission_uncertain");
    let mut socket = vt100::Parser::new(20, 38, 0);
    socket.process(b"Error: app-server-control.sock was unavailable\r\nCause: path must be shorter than SUN_LEN");
    assert_eq!(codex_startup_exit_reason(socket.screen()), Some("codex_socket_path"));
    Ok(())
 }

 #[test]
 fn an_inflight_task_is_not_sent_and_a_fast_authenticated_receipt_wins() -> Result<()> {
    let dir=std::env::temp_dir();
    let db=rusqlite::Connection::open_in_memory()?;
    init_task_ledger(&db)?;
    let mut h=Hub{db:Some(db),state:dir.display().to_string(),..Default::default()};
    let a=h.op(1,json!({"op":"create","kind":"shell","cwd":dir,"rows":16,"cols":80}))?;
    let b=h.op(1,json!({"op":"create","kind":"shell","cwd":dir,"rows":16,"cols":80}))?;
    let (src,dst)=(a["id"].as_str().unwrap(),b["id"].as_str().unwrap());
    h.op(1,json!({"op":"receive-stop","id":dst}))?;
    let token=h.entries[dst].token.clone();
    let task=h.op(1,json!({"op":"queue","from":src,"to":dst,"body":"echo withheld"}))?;
    let task=task.as_str().unwrap();
    let receipt=|token:&str|json!({"op":"reply","task":task,"summary":"verified reply","token":token});
    assert!(h.op(1,receipt(&token)).is_err(),"an unstarted task cannot be acknowledged");
    let (writer,ack)=std::sync::mpsc::channel();
    h.db()?.execute("UPDATE tasks SET delivery_started=1 WHERE task_id=?",[task])?;
    h.entries.get_mut(dst).unwrap().delivery=Some(TrackedDelivery{task:task.into(),ack,result:None});
    h.pump()?;
    let state=h.op(1,json!({"op":"tasks"}))?;
    assert_eq!(state[0]["status"],"queued");assert_eq!(state[0]["submitting"],true);
    assert!(h.op(1,json!({"op":"ready","id":dst})).is_err());
    assert!(h.op(1,json!({"op":"acquire","id":dst})).is_err());
    assert!(h.op(1,receipt("wrong")).is_err());
    h.op(1,receipt(&token))?;
    writer.send(Submission::Submitted)?;
    h.pump()?;
    let state=h.op(1,json!({"op":"tasks"}))?;
    assert_eq!(state[0]["status"],"done");assert_eq!(state[0]["submitting"],false);
    assert_eq!(state[0]["summary"],"verified reply");
    assert!(h.op(1,receipt(&token)).is_err(),"duplicate reply must not change the ledger");

    let blocked=h.op(1,json!({"op":"queue","from":src,"to":dst,"body":"echo withheld"}))?;
    let blocked=blocked.as_str().unwrap();
    let (writer,ack)=std::sync::mpsc::channel();
    h.db()?.execute("UPDATE tasks SET delivery_started=1 WHERE task_id=?",[blocked])?;
    h.entries.get_mut(dst).unwrap().delivery=Some(TrackedDelivery{task:blocked.into(),ack,result:None});
    writer.send(Submission::ClientPrompt)?;
    h.pump()?;
    let state=h.op(1,json!({"op":"tasks"}))?;
    assert_eq!(state[0]["status"],"failed");assert_eq!(state[0]["failure_reason"],"submission_blocked");
    assert_eq!(state[0]["submitting"],false);

    let deferred = h.op(1, json!({"op":"queue","from":src,"to":dst,"body":"echo reauthorized"}))?;
    let deferred = deferred.as_str().unwrap();
    let (writer, ack) = std::sync::mpsc::channel();
    h.db()?.execute("UPDATE tasks SET delivery_started=1 WHERE task_id=?", [deferred])?;
    let entry = h.entries.get_mut(dst).unwrap();
    entry.grant = Some(ReceiveGrant{left:2, expires:None, explicit:true, sent:None});
    entry.delivery = Some(TrackedDelivery{task:deferred.into(), ack, result:None});
    writer.send(Submission::BlockedBeforeInput)?;
    h.pump()?;
    h.pump()?;
    let state = h.op(1,json!({"op":"tasks"}))?;
    assert_eq!(state[0]["task_id"], deferred);
    assert_eq!(state[0]["status"], "queued");
    assert_eq!(state[0]["failure_reason"], "submission_deferred");
    assert_eq!(state[0]["submitting"], false);
    assert!(h.entries[dst].grant.is_none());
    let reply = json!({"op":"reply","task":deferred,"summary":"after explicit allow","token":token});
    assert!(h.op(1,reply.clone()).is_err());
    h.op(1,json!({"op":"ready","id":dst}))?;
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        h.pump()?;
        if h.op(1,json!({"op":"tasks"}))?[0]["status"] == "sent" { break; }
        ensure!(Instant::now() < deadline, "The same task did not send after a fresh grant");
        thread::sleep(Duration::from_millis(20));
    }
    h.op(1,reply)?;
    let state = h.op(1,json!({"op":"tasks"}))?;
    assert_eq!(state[0]["task_id"], deferred);
    assert_eq!(state[0]["status"], "done");
    Ok(())
 }

 #[test]
 fn a_host_restart_does_not_retry_a_reserved_submission() -> Result<()> {
    struct Guard(std::process::Child);
    impl Drop for Guard{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
    let state=std::env::temp_dir().join(format!("maid-inflight-restart-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state)?;
    let db=rusqlite::Connection::open(state.join("window-tasks.sqlite3"))?;
    init_task_ledger(&db)?;
    db.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,delivery_started)
                VALUES('original','a','b','do not resend',0,1)",[])?;
    let mut server=Guard(fixture(&state,false));
    let host=ready(&state);
    assert!(host.list()?.is_empty());
    let tasks=host.tasks()?;
    assert_eq!(tasks.len(),1);
    assert_eq!(tasks[0]["task_id"],"original");
    assert_eq!(tasks[0]["status"],"failed");
    assert_eq!(tasks[0]["failure_reason"],"host_restarted");
    assert_eq!(tasks[0]["submitting"],false);
    host.stop_if_idle()?;
    assert!(server.0.wait()?.success());
    Ok(())
 }

 #[test]
 fn stopping_one_receipt_wait_keeps_the_client_and_revokes_future_delivery() -> Result<()> {
    let dir=std::env::temp_dir();
    let db=rusqlite::Connection::open_in_memory()?;
    init_task_ledger(&db)?;
    let mut h=Hub{db:Some(db),state:dir.display().to_string(),..Default::default()};
    let source=h.op(1,json!({"op":"create","kind":"shell","cwd":dir,"rows":16,"cols":90}))?;
    let target=h.op(1,json!({"op":"create","kind":"shell","cwd":dir,"rows":16,"cols":90}))?;
    let (src,dst)=(source["id"].as_str().unwrap(),target["id"].as_str().unwrap());
    h.op(1,json!({"op":"receive-stop","id":dst}))?;
    let first=h.op(1,json!({"op":"queue","from":src,"to":dst,"body":"echo first"}))?;
    let second=h.op(1,json!({"op":"queue","from":src,"to":dst,"body":"echo second"}))?;
    h.op(1,json!({"op":"receive-grant","id":dst,"count":0,"minutes":0}))?;
    let status=|h:&Hub,id:&Value|->Result<String>{Ok(h.db()?.query_row("SELECT status FROM tasks WHERE task_id=?",[id.as_str().unwrap()],|r|r.get(0))?)};
    let wait=|h:&mut Hub,id:&Value|->Result<()> {
        let deadline=Instant::now()+Duration::from_secs(4);
        loop{
            h.pump()?;
            if status(h,id)?=="sent"{return Ok(())}
            ensure!(Instant::now()<deadline,"task never reached the terminal");
            thread::sleep(Duration::from_millis(20));
        }
    };
    wait(&mut h,&first)?;
    for item in 0..256{
        // Keep the blocked task discoverable even if it falls outside recent activity.
        h.db()?.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,status) VALUES(?1,?2,?3,'history',0,'done')",
            rusqlite::params![format!("recent-{item}"),src,dst])?;
    }
    let tasks=h.op(1,json!({"op":"tasks"}))?;
    assert!(tasks.as_array().unwrap().iter().any(|task|task["task_id"]==first && task["sent_age_secs"].is_u64()));
    let stop=|target,task:&Value|json!({"op":"close-receipt-wait","id":target,"task":task});
    assert!(h.op(1,stop(src,&first)).is_err());
    assert!(h.op(1,stop(dst,&second)).is_err());
    h.op(2,json!({"op":"acquire","id":dst}))?;
    assert!(h.op(1,stop(dst,&first)).is_err());
    h.op(2,json!({"op":"release","id":dst}))?;
    // Restore an existing grant to exercise explicit revocation on resolving.
    h.entries.get_mut(dst).unwrap().grant=Some(ReceiveGrant{left:u64::MAX,expires:None,explicit:true,sent:None});
    h.op(1,stop(dst,&first))?;
    h.pump()?;
    assert!(h.entries[dst].session.alive());
    assert!(h.entries[dst].grant.is_none());
    assert_eq!(status(&h,&first)?,"failed");
    assert_eq!(status(&h,&second)?,"queued");
    let reason:String=h.db()?.query_row("SELECT failure_reason FROM tasks WHERE task_id=?",[first.as_str().unwrap()],|row|row.get(0))?;
    assert_eq!(reason,"receipt_wait_closed");

    h.op(1,json!({"op":"ready","id":dst}))?;
    wait(&mut h,&second)?;
    assert!(h.op(1,stop(dst,&first)).is_err(),"old confirmation cannot resolve a different task");
    let token=h.entries[dst].token.clone();
    assert!(h.op(1,json!({"op":"reply","task":first,"summary":"late","token":token})).is_err());
    h.op(1,json!({"op":"reply","task":second,"summary":"valid","token":token}))?;
    assert_eq!(status(&h,&second)?,"done");
    Ok(())
 }

 #[test] fn abandoned_client_before_accept_keeps_next_connection_usable(){
    let name=format!(r"\\.\pipe\MAID-abandoned-test-{}",std::process::id());
    let first=pipe::listener(&name,true).unwrap();
    drop(pipe::open(&name).unwrap());
    assert!(!pipe::accept(&first).unwrap());
    let second=pipe::listener(&name,false).unwrap();
    drop(first);
    let mut client=pipe::open(&name).unwrap();
    assert!(pipe::accept(&second).unwrap());
    send(&mut client,&json!("next")).unwrap();
    assert_eq!(read_frame(&mut {second}).unwrap(),json!("next"));
 }
 #[test]
    fn slow_handshake_then_stalled_input_expires_without_replay() -> Result<()> {
    let name=format!(r"\\.\pipe\MAID-partial-reply-{}",std::process::id());
    let mut server=pipe::listener(&name,true)?;
    let (done,wait)=std::sync::mpsc::channel();
    let run=thread::spawn(move || -> Result<()> {
        ensure!(pipe::accept(&server)?,"no client connected");
        ensure!(read_frame(&mut server)?["op"]=="hello","expected handshake");
        // The pipe exists before ledger initialization and session restoration finish.
        thread::sleep(Duration::from_millis(2250));
        send(&mut server,&json!({"ok":{"protocol":1,"service":"maid.sessions","ready":true,
            "host_build":HOST_BUILD,"version":env!("CARGO_PKG_VERSION")}}))?;
        ensure!(read_frame(&mut server)?["op"]=="input","expected one input request");
        server.write_all(&2u32.to_le_bytes())?;
        server.write_all(b"{")?;
        // Host has read the request but not acknowledged it. A second frame
        // must never be sent down the partial stream after the deadline.
        ensure!(read_frame(&mut server).is_err(),"the client sent a second request");
        done.send(())?;
        Ok(())
    });
    let host=Host::negotiated(pipe::Client::open(&name)?)?;
    let start=Instant::now();
    let error=host.input("test",b"once").unwrap_err();
    assert_eq!(error.downcast_ref::<std::io::Error>().map(std::io::Error::kind),Some(std::io::ErrorKind::TimedOut));
    assert!(start.elapsed()<Duration::from_secs(3));
    assert!(!host.connected());
    assert!(host.input("test",b"twice").is_err());
    wait.recv_timeout(Duration::from_secs(2))?;
    run.join().unwrap()?;
    Ok(())
 }
 #[test]
 fn two_hosts_cannot_start_the_same_saved_conversation() -> Result<()> {
    struct Guard(std::process::Child);
    impl Drop for Guard{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
    let identity=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
    let base=std::env::temp_dir().join(format!("maid-resume-race-{}-{identity}",crate::test_run_id()));
    let project=base.join("project");let home=base.join("profile");
    let first=base.join("state-a");let second=base.join("state-b");
    let logs=home.join("sessions/2026/12/11");
    for dir in [&project,&logs,&first,&second]{std::fs::create_dir_all(dir)?;}
    let id=format!("10000000-0000-4000-8000-{:012x}",identity & 0xffffffffffff);
    let log=format!("rollout-2026-12-11T00-00-00-{id}.jsonl");
    std::fs::write(logs.join(&log),format!("{}\n",json!({"type":"session_meta","payload":{"id":id,"cwd":project}})))?;
    let key=crate::history::Key{client:crate::history::Client::Codex,id,log:Some(Path::new("2026/12/11").join(log))};
    let launch=|state:&Path|->Result<Guard>{Ok(Guard(std::process::Command::new(std::env::current_exe()?)
        .args(["--exact","host::tests::serve_fixture","--nocapture"])
        .env("MAID_TEST_PIPE_STATE",state).env("CODEX_HOME",&home).env("MAID_TEST_RESUME_SHELL","1").spawn()?))};
    let mut server_a=launch(&first)?;let mut server_b=launch(&second)?;
    let a=ready(&first);let b=ready(&second);
    let gate=std::sync::Barrier::new(2);
    let (a_result,b_result)=std::thread::scope(|scope|{
        let start=scope.spawn(||{gate.wait();a.resume(&project,&key,16,68)});
        gate.wait();
        let b=b.resume(&project,&key,16,68);
        (start.join().unwrap(),b)
    });
    let (winner,loser,session,denial)=match (a_result,b_result){
        (Ok(session),Err(denial))=>(&a,&b,session,denial),
        (Err(denial),Ok(session))=>(&b,&a,session,denial),
        other=>panic!("Expected exactly one launch, got {other:?}"),
    };
    assert!(denial.to_string().contains("another MAID host"));
    let root=home.join("sessions").canonicalize()?;
    assert!(resume_is_managed(&key,&root)?);
    assert!(loser.list()?.is_empty());
    assert_eq!(winner.resume(&project,&key,16,68)?.id,session.id);
    assert!(!resume_is_managed(&crate::history::Key{client:crate::history::Client::Agy,..key.clone()},&root)?);
    assert!(!resume_is_managed(&key,&project.canonicalize()?)?);

    winner.acquire(&session.id)?;
    winner.input(&session.id,b"start \"\" /b \"%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe\" -NoProfile -NonInteractive -Command \"Write-Output CHILD-READY; Start-Sleep -Seconds 4\"\r")?;
    let end=Instant::now()+Duration::from_secs(8);
    loop{
        let shot=winner.snapshot(&session.id,0)?;
        let mut parser=vt100::Parser::new(shot.rows,shot.cols,0);
        parser.process(&shot.data);
        let output=parser.screen().contents();
        if output.lines().any(|line|line.trim_end().ends_with("CHILD-READY")){break}
        ensure!(Instant::now()<end,"fixture descendant did not start: {output:?}");
        thread::sleep(Duration::from_millis(25));
    }
    winner.input(&session.id,b"exit\r")?;
    winner.release(&session.id)?;
    let end=Instant::now()+Duration::from_secs(2);
    while winner.list()?[0].alive{
        ensure!(Instant::now()<end,"fixture root should exit before its descendant");
        thread::sleep(Duration::from_millis(25));
    }
    assert_eq!(winner.upgrade_blockers()?.get(&session.id),Some(&UpgradeBlocker::ChildStillRunning));
    assert!(resume_is_managed(&key,&root)?);
    let winner_state=if std::ptr::eq(winner,&a){&first}else{&second};
    assert!(!winner.retire_if_safe(winner_state,&winner.list()?)?);
    let end=Instant::now()+Duration::from_secs(5);
    while resume_is_managed(&key,&root)?{
        ensure!(Instant::now()<end,"normal exit did not release the reservation");
        thread::sleep(Duration::from_millis(25));
    }
    // A native client outside MAID still holds the writer lock. Only a
    // deliberate native resume can defer that decision to the client.
    let locks=home.join("thread-writer-locks");
    std::fs::create_dir_all(&locks)?;
    let lock=std::fs::File::create(locks.join(format!("{}.lock",key.id)))?;
    lock.try_lock()?;
    assert!(loser.resume(&project,&key,16,68).unwrap_err().to_string().contains("in use"));
    assert!(loser.resume_selected(&base,&key,16,68,true).is_err());
    let next=loser.resume_selected(&project,&key,16,68,true)?;
    assert_eq!(loser.resume_selected(&project,&key,16,68,true)?.id,next.id);
    assert!(winner.resume_selected(&project,&key,16,68,true).is_err());
    drop(lock);
    assert_ne!(next.id,session.id);
    loser.close(&next.id)?;
    assert!(!resume_is_managed(&key,&root)?);
    a.stop_if_idle()?;b.stop_if_idle()?;
    assert!(server_a.0.wait()?.success() && server_b.0.wait()?.success());
    Ok(())
 }
 #[test]
 fn manual_resume_requires_bound_identity(){
    let key=crate::history::Key{client:crate::history::Client::Codex,id:"22000000-0000-0000-0000-000000000042".into(),log:None};
    assert!(bound_resume(&mut Some(String::new()),&key,format!("codex resume {}\r",key.id).as_bytes()));
    let pi=crate::history::Key{client:crate::history::Client::Pi,..key.clone()};
    assert!(!bound_resume(&mut Some(String::new()),&pi,format!("pi --session {}\r",pi.id).as_bytes()));
    for line in ["codex resume 22000000-0000-0000-0000-000000000043\r","claude --resume\r","codex resume --last\r","cd ..\rcodex resume\r","codex resume & echo hello\r"]{
        let mut first=Some(String::new());
        assert!(!bound_resume(&mut first,&key,line.as_bytes()));
        assert!(!bound_resume(&mut first,&key,b"codex resume\r"));
    }
 }
 #[cfg(windows)]
 #[test]
 fn interrupted_client_returns_to_shell_then_resumes_same_role()->Result<()>{
    struct Guard(std::process::Child);
    impl Drop for Guard{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
    let dir=std::env::temp_dir().join(format!("maid-interrupt-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
    let state=dir.join("state");
    let home=dir.join("home");
    let logs=home.join("sessions/2026/12/10");
    std::fs::create_dir_all(&logs)?;
    let id="22000000-0000-0000-0000-000000000042";
    let file=format!("rollout-2026-12-10T00-00-00-{id}.jsonl");
    let meta=json!({"type":"session_meta","payload":{"id":id,"cwd":dir,"source":"cli"}});
    std::fs::write(logs.join(&file),format!("{meta}\n"))?;
    let key=crate::history::Key{client:crate::history::Client::Codex,id:id.into(),log:Some(Path::new("2026/12/10").join(file))};
    let _guard=Guard(std::process::Command::new(std::env::current_exe()?)
        .args(["--exact","host::tests::serve_fixture","--nocapture"]).env("MAID_TEST_PIPE_STATE",&state)
        .env("CODEX_HOME",&home).env("MAID_TEST_INTERRUPT","1").env("MAID_TEST_AUTO_QUIT","1").spawn()?);
    let h=ready(&state);
    let w=h.resume(&dir,&key,24,80)?;
    let fields=["Reviewer".to_string(),"test".into(),"next".into()];
    let db=dir.join("roles.sqlite3");
    crate::ledger::edit_fields(&db,&w.id,&Default::default(),&fields)?;
    let wait=|needle:&str|->Result<()>{
        for _ in 0..150{
            if String::from_utf8_lossy(&h.snapshot(&w.id,0)?.data).contains(needle){return Ok(())}
            thread::sleep(Duration::from_millis(30));
        }
        bail!("missing {needle}")
    };
    wait("Ask Codex")?;
    h.acquire(&w.id)?;
    h.input(&w.id,&[3])?;
    wait("MAID local shell ready")?;
    assert!(h.input(&w.id,b"unexpected").is_err());
    let src=h.create(&dir,"shell",false,24,80)?;
    assert!(h.queue(&src.id,&w.id,"echo NEVER",false).is_err());
    h.restart_client(&w.id)?;
    wait("Ask Codex")?;
    h.acquire(&w.id)?;
    h.input(&w.id,&[3])?;
    wait("MAID local shell ready")?;
    h.acquire(&w.id)?;
    h.input(&w.id,b"codex res")?;
    h.input(&w.id,b"ume\r")?;
    wait("Ask Codex")?;
    assert!(h.list()?.iter().any(|item|item.id==w.id && item.kind=="codex"));
    h.release(&w.id)?;
    h.policy(&w.id,Policy::Automatic)?;
    h.rpc(json!({"op":"dispatch","from":src.id,"to":w.id,"mode":"message","body":"verified"}))?;
    wait("MESSAGE_RECEIVED")?;
    h.acquire(&w.id)?;
    h.input(&w.id,&[3])?;
    wait("MAID local shell ready")?;
    h.acquire(&w.id)?;
    h.input(&w.id,b"echo SHELL_ACTIVE\r")?;
    wait("SHELL_ACTIVE")?;
    assert!(h.restart_client(&w.id).is_err());
    h.input(&w.id,b"exit\r")?;
    for _ in 0..100{
        if h.list()?.iter().any(|e|e.id==w.id && !e.alive){break}
        thread::sleep(Duration::from_millis(25));
    }
    h.restart_client(&w.id)?;
    wait("Ask Codex")?;
    assert_eq!(h.resume(&dir,&key,24,80)?.id,w.id);
    assert_eq!(crate::ledger::snapshot(&db,&w.id)?,fields);
    h.close(&src.id)?;
    h.close(&w.id)?;
    Ok(())
 }
 #[test]
 #[cfg(windows)]
 #[ignore = "requires isolated DSH v4 profile with a single offline test chat"]
 fn live_dsh_shell_restart()->Result<()>{
    use std::path::PathBuf;
    struct Guard(std::process::Child);
    impl Drop for Guard{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
    let root=PathBuf::from(std::env::var("MAID_DSH_TEST_ROOT")?).canonicalize()?;
    ensure!(root.starts_with(std::env::temp_dir().canonicalize()?) && root.file_name().unwrap().to_string_lossy().starts_with("maid-dsh-"),"Need isolated DSH root");
    let dir=root.join("app");
    let state=root.join(format!("state-{}",std::process::id()));
    let mut cmd=std::process::Command::new(std::env::current_exe()?);
    cmd.env_clear();
    for name in ["PATH","SystemRoot","TEMP","TMP","ComSpec","PATHEXT","WINDIR"]{
        if let Some(value)=std::env::var_os(name){cmd.env(name,value);}
    }
    let home=crate::projects::friendly_path(&root);
    let mut old=Guard(cmd.args(["--exact","host::tests::serve_fixture","--nocapture"])
        .env("MAID_TEST_PIPE_STATE",&state).env("USERPROFILE",&home).env("HOME",&home)
        .env("LOCALAPPDATA",home.join("local")).env("APPDATA",home.join("appdata"))
        .env("MAID_FIXTURE_RECEIPT_EXE",std::env::var("MAID_FIXTURE_RECEIPT_EXE")?)
        .env("DSH_HOME",home.join(".dsh")).env("DSH_TUI_LANG","en")
        .env("NODE_OPTIONS","--preserve-symlinks --preserve-symlinks-main")
        .env("HTTPS_PROXY","http://127.0.0.1:1").env("HTTP_PROXY","http://127.0.0.1:1").spawn()?);
    let h=ready(&state);
    let log=PathBuf::from(std::env::var("MAID_DSH_TEST_LOG")?);
    let id=log.parent().unwrap().file_name().unwrap().to_string_lossy().to_string();
    let key=crate::history::Key{client:crate::history::Client::Dsh,id:id.clone(),log:Some(log)};
    let w=h.resume(&dir,&key,35,120)?;
    let db=root.join("test-roles.sqlite3");
    let fields=["Reviewer".to_string(),"test".into(),"next".into()];
    crate::ledger::edit_fields(&db,&w.id,&Default::default(),&fields)?;
    let wait=|needle:&str|->Result<()>{
        let mut text=String::new();
        for _ in 0..110{
            let shot=h.snapshot(&w.id,0)?;
            let mut p=vt100::Parser::new(shot.rows,shot.cols,0);
            p.process(&shot.data);
            text=p.screen().contents();
            if text.contains(needle){return Ok(())}
            thread::sleep(Duration::from_millis(100));
        }
        bail!("missing {needle}: {}",text.lines().rev().take(13).collect::<Vec<_>>().join(" | "))
    };
    wait("deepseek-flash")?;
    thread::sleep(Duration::from_secs(4));
    assert_eq!(h.resume(&dir,&key,35,120)?.id,w.id);
    h.acquire(&w.id)?;
    h.input(&w.id,&[4])?;
    wait("again to exit")?;
    h.input(&w.id,&[4])?;
    wait("MAID local shell ready")?;
    assert_eq!(h.list()?[0].kind,"recovery-resume-dsh");
    h.rpc(json!({"op":"watch-upgrade","build":"host-1-1111111111111111","version":"0.12.0-rc.99"}))?;
    h.restart_client(&w.id)?;
    wait("deepseek-flash")?;
    thread::sleep(Duration::from_secs(4));
    assert_eq!(h.resume(&dir,&key,35,120)?.id,w.id);
    assert_eq!(crate::ledger::snapshot(&db,&w.id)?,fields);
    // A pending switch must not create a new shell that blocks retirement.
    h.acquire(&w.id)?;
    h.input(&w.id,&[4])?;
    wait("again to exit")?;
    h.input(&w.id,&[4])?;
    h.release(&w.id)?;
    let deadline=Instant::now()+Duration::from_secs(10);
    while h.list()?[0].alive || !h.upgrade_blockers()?.is_empty(){
        ensure!(Instant::now()<deadline,"Manual DSH exit still blocks upgrade");
        thread::sleep(Duration::from_millis(100));
    }
    for _ in 0..2 {assert_eq!(h.staged_windows()?,vec![w.id.clone()]);}
    assert!(h.restart_client(&w.id).is_err());
    h.stop_if_idle()?;
    drop(h);
    assert!(old.0.wait()?.success());
    let mount_file=home.join(".dsh-tui/session-mounts.json");
    let before:Value=serde_json::from_slice(&std::fs::read(&mount_file)?)?;
    assert!(!before["owners"].as_array().unwrap().iter().any(|o|o["sessionIds"]==json!([id])));
    let _new=Guard(cmd.env("MAID_DSH_REPLACEMENT_FIXTURE","1").spawn()?);
    let h=ready(&state);
    assert_eq!(h.list()?.len(),1);
    assert_eq!(h.list()?[0].id,w.id);
    let deadline=Instant::now()+Duration::from_secs(15);
    loop {
        let mounts=std::fs::read(&mount_file).ok()
            .and_then(|data|serde_json::from_slice::<Value>(&data).ok());
        if mounts.as_ref().and_then(|m|m["owners"].as_array()).is_some_and(|owners|
            owners.iter().any(|o|o["sessionIds"]==json!([id]))) && h.list()?[0].alive {break}
        ensure!(Instant::now()<deadline,"Missing restored DSH mount");
        thread::sleep(Duration::from_millis(100));
    }
    assert_eq!(crate::ledger::snapshot(&db,&w.id)?,fields);
    h.close(&w.id)?;
    Ok(())
 }
 #[test]
 #[ignore = "real Pi, isolated Windows host and project; no model calls"]
 fn live_pi_shell_restart()->Result<()>{
    struct Guard(std::process::Child);
    impl Drop for Guard{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
    let dir=std::env::temp_dir().join(format!("maid pi restart {}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
    let state=dir.join("state");
    let logs=dir.join("sessions");
    std::fs::create_dir_all(&logs)?;
    let id="22000000-0000-4000-8000-000000000042";
    let file=format!("test_{id}.jsonl");
    let header=json!({"type":"session","version":3,"id":id,"cwd":dir,"timestamp":"2026-12-18T00:00:00Z"});
    let name=json!({"type":"session_info","id":"abcdef01","name":"PiRestartProbe","parentId":null,"timestamp":"2026-12-18T00:00:01Z"});
    std::fs::write(logs.join(&file),format!("{header}\n{name}\n"))?;
    let key=crate::history::Key{client:crate::history::Client::Pi,id:id.into(),log:Some(file.into())};
    let _guard=Guard(std::process::Command::new(std::env::current_exe()?)
        .args(["--exact","host::tests::serve_fixture","--nocapture"]).env("MAID_TEST_PIPE_STATE",&state)
        .env("PI_CODING_AGENT_DIR",dir.join("agent")).env("PI_CODING_AGENT_SESSION_DIR",&logs)
        .env("PI_OFFLINE","1").spawn()?);
    let h=ready(&state);
    let w=h.resume_selected(&dir,&key,32,120,true)?;
    let wait=|needle:&str|->Result<()>{
        for _ in 0..150{
            let shot=h.snapshot(&w.id,0)?;
            let mut p=vt100::Parser::new(shot.rows,shot.cols,0);
            p.process(&shot.data);
            if p.screen().contents().contains(needle){return Ok(())}
            thread::sleep(Duration::from_millis(60));
        }
        bail!("missing {needle}")
    };
    wait("PiRestartProbe")?;
    h.acquire(&w.id)?;
    h.input(&w.id,&[4])?;
    wait("MAID local shell ready")?;
    assert_eq!(h.list()?[0].kind,"recovery-resume-pi");
    assert!(h.restart_pi(&w.id,"wrong").is_err());
    assert!(h.restart_client(&w.id).is_err());
    h.restart_pi(&w.id,id)?;
    wait("PiRestartProbe")?;
    assert_eq!(h.upgrade_identities()?.unwrap()[&w.id],id);
    h.close(&w.id)?;
    Ok(())
 }
 #[test] fn serve_fixture(){if let Some(p)=std::env::var_os("MAID_TEST_PIPE_STATE"){serve(Path::new(&p)).unwrap();}}
 pub(super) fn fixture(state:&Path,old:bool)->std::process::Child{
    let mut cmd=std::process::Command::new(std::env::current_exe().unwrap());
    cmd.args(["--exact","host::tests::serve_fixture","--nocapture"]).env("MAID_TEST_PIPE_STATE",state).env("MAID_SHORT_IDLE_FIXTURE","1");
    if old{cmd.env("MAID_LEGACY_FIXTURE","1");}
    cmd.spawn().unwrap()
 }
 fn legacy_protocol_fixture(state:&Path)->std::process::Child{
    std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact","host::tests::serve_fixture","--nocapture"])
        .env("MAID_TEST_PIPE_STATE",state).env("MAID_SHORT_IDLE_FIXTURE","1")
        .env("MAID_LEGACY_FIXTURE","1").env("MAID_OLD_PROTOCOL_FIXTURE","1")
        .spawn().unwrap()
 }
 fn compatible_legacy_protocol_fixture(state:&Path)->std::process::Child{
    if let Some(binary)=std::env::var_os("MAID_TEST_RELEASE_054") {
        return std::process::Command::new(binary).arg("--native-host").arg(state).spawn().unwrap();
    }
    std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact","host::tests::serve_fixture","--nocapture"])
        .env("MAID_TEST_PIPE_STATE",state).env("MAID_SHORT_IDLE_FIXTURE","1")
        .env("MAID_LEGACY_FIXTURE","1").env("MAID_OLD_PROTOCOL_FIXTURE","1")
        .env("MAID_COMPATIBLE_LEGACY_FIXTURE","1").spawn().unwrap()
 }
 pub(super) fn ready(state:&Path)->Host {
    // The pipe is created before SQLite initialization. Under parallel CI
    // startup a connected pipe does not yet mean the host can answer hello.
    let deadline=Instant::now()+Duration::from_secs(10);
    loop {
        // Canonicalization changes once the child creates its state directory.
        match pipe::Client::open(&pipe::name(state).unwrap()).map_err(anyhow::Error::from).and_then(Host::negotiated) {
            Ok(host)=>return host,
            Err(e) if Instant::now()<deadline && e.downcast_ref::<std::io::Error>()
                .is_some_and(|io|io.kind()==std::io::ErrorKind::TimedOut || matches!(io.raw_os_error(),Some(2|231)))=> {
                    thread::sleep(Duration::from_millis(15));
                }
            Err(e)=>panic!("Fixture host did not become ready: {e:#}"),
        }
    }
 }
 #[test]
 fn installer_does_not_retire_a_sibling_index_host() -> Result<()> {
    struct Guard(std::process::Child);
    impl Drop for Guard{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
    let base=std::env::temp_dir().join(format!("maid-install-scope-{}",crate::test_run_id()));
    std::fs::create_dir_all(&base)?;
    let primary=crate::startup::installed_host_state(&base.join("projects.json"))?;
    let sibling=crate::startup::installed_host_state(&base.join("second-index.json"))?;
    assert_ne!(primary,sibling);
    Host::prepare_upgrade(&primary)?;
    assert!(!primary.exists(),"first install must not start a host or write state");
    let mut first=Guard(fixture(&primary,true));
    let mut second=Guard(fixture(&sibling,true));
    let observer=ready(&primary);
    let other=ready(&sibling);
    let active:Info=serde_json::from_value(observer.rpc(json!({"op":"create","cwd":base,"kind":"shell","rows":16,"cols":80}))?)?;
    Host::prepare_upgrade(&primary)?;
    assert!(observer.list()?[0].alive);
    assert!(other.list()?.is_empty());
    observer.close(&active.id)?;
    Host::prepare_upgrade(&primary)?;
    let deadline=Instant::now()+Duration::from_secs(3);
    loop{
        if let Some(status)=first.0.try_wait()?{assert!(status.success());break}
        ensure!(Instant::now()<deadline,"the idle primary host should retire");
        thread::sleep(Duration::from_millis(20));
    }
    assert!(other.list()?.is_empty());
    assert!(second.0.try_wait()?.is_none(),"sibling host must remain untouched");
    other.stop_if_idle()?;
    assert!(second.0.wait()?.success());
    Ok(())
 }
 #[test]
 fn upgrade_preflight_preserves_lease_and_queued_task() -> Result<()> {
    use UpgradeBlocker::*;
    let state = std::env::temp_dir().join(format!("maid-preflight-{}", crate::test_run_id()));
    std::fs::create_dir_all(&state)?;
    let mut process = fixture(&state, true);
    let host = ready(&state);
    let result = (|| -> Result<()> {
        let start = || -> Result<Info> {
            Ok(serde_json::from_value(host.rpc(json!({
                "op":"create", "kind":"shell", "cwd":state, "rows":16, "cols":60
            }))?)?)
        };
        let source = start()?;
        let target = start()?;
        host.acquire(&target.id)?;
        let task = host.queue(&source.id, &target.id, "echo preflight-demo", false)?;
        let blockers = host.upgrade_blockers()?;
        assert_eq!(blockers.get(&source.id), Some(&UnfinishedTask));
        assert_eq!(blockers.get(&target.id), Some(&InputHeld));
        assert!(host.rpc(json!({"op":"stop-if-idle"})).is_err());
        assert_eq!(host.list()?.iter().filter(|row| row.alive).count(), 2);
        let tasks = host.tasks()?;
        assert_eq!(tasks.iter().find(|item| item["task_id"] == task).unwrap()["status"], "queued");
        host.close(&target.id)?;
        assert_eq!(host.upgrade_blockers()?.get(&source.id), Some(&UnsupportedClient));
        host.close(&source.id)?;
        assert!(host.upgrade_blockers()?.is_empty());
        host.stop_if_idle()?;
        Ok(())
    })();
    if result.is_err() { let _ = process.kill(); }
    let _ = process.wait();
    result
 }

 #[test]
 fn saved_conversation_switches_hosts_without_changing_window_and_ledger() -> Result<()> {
    resume_after_upgrade(false, false, false)
 }
 #[test]
 fn idle_native_client_quits_and_restores_automatically() -> Result<()> {
    resume_after_upgrade(true, false, false)
 }
 #[test]
 #[ignore = "requires installed Codex CLI; uses synthetic local history and a loopback-only provider"]
 fn installed_codex_migrates_offline() -> Result<()> {
    resume_after_upgrade(true, true, false)
 }
 #[test]
 #[ignore = "requires installed Codex CLI and loopback-only provider"]
 fn installed_new_codex_migrates_offline() -> Result<()> {
    resume_after_upgrade(true, true, true)
 }
 #[test]
 #[ignore = "requires installed Codex CLI and loopback-only provider"]
 fn installed_codex_interrupt_restarts_same_chat() -> Result<()> {
    run_upgrade_fixture(true,true,true,true)
 }
 fn offline_codex_provider(lifetime:Duration)->Result<u16>{
    offline_codex_server(lifetime,None,None)
 }
 pub(super) fn offline_codex_server(lifetime:Duration,probe:Option<std::sync::mpsc::Sender<serde_json::Value>>,
    reports:Option<std::sync::mpsc::Receiver<serde_json::Value>>)->Result<u16>{

        use std::io::{Read,Write};
        let listener=std::net::TcpListener::bind("127.0.0.1:0")?;
        let port=listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        thread::spawn(move||{
            let until=Instant::now()+lifetime;
            let mut called=false;
            let mut reported=std::collections::HashSet::new();
            while Instant::now()<until {
                let Ok((mut stream,_))=listener.accept() else {thread::sleep(Duration::from_millis(10));continue};
                let _=stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut buf=vec![0u8;1024*1024];
                let mut n=0;
                while let Ok(len)=stream.read(&mut buf[n..]){
                    if len==0 {break}
                    n+=len;
                    if let Some(end)=buf[..n].windows(4).position(|w|w==b"\r\n\r\n"){
                        let headers=String::from_utf8_lossy(&buf[..end]).to_ascii_lowercase();
                        let body=headers.lines().find_map(|l|l.strip_prefix("content-length:")?.trim().parse::<usize>().ok()).unwrap_or_default();
                        if n>=end+4+body {break}
                    }
                }
                if !buf[..n].starts_with(b"POST /v1/responses "){
                    let _=stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                    continue;
                }
                let mut item=json!({"type":"message","id":"msg_fixture","role":"assistant","phase":"final_answer","content":[{"type":"output_text","text":"Offline fixture reply"}]});
                if probe.is_some() || reports.is_some() {
                    let Some(end)=buf[..n].windows(4).position(|w|w==b"\r\n\r\n") else {continue};
                    let req=serde_json::from_slice::<serde_json::Value>(&buf[end+4..n]).unwrap_or_default();
                    let inputs=req["input"].as_array().map(Vec::as_slice).unwrap_or_default();
                    if let Some(rx)=&reports {
                        if let Some(last)=inputs.last().filter(|v|v["role"]=="user") {
                            let body=last["content"].to_string();
                            if let Some((_,tail))=body.rsplit_once("delivery=") {
                                let id=tail.split('.').next().unwrap_or_default();
                                if body.contains("AWO task ") && reported.insert(id.to_owned()) {
                                    let mut names=Vec::new();
                                    for tool in req["tools"].as_array().into_iter().flatten() {
                                        if tool["name"]=="mcp__maid_receipts" {
                                            for function in tool["tools"].as_array().into_iter().flatten() {
                                                names.push(function["name"].as_str().unwrap_or_default());
                                            }
                                        }
                                    }
                                    if names!=["awo_report"] {
                                        eprintln!("Unexpected MAID tool list in offline Codex: {names:?}");
                                        continue;
                                    }
                                    let Ok(args)=rx.recv_timeout(Duration::from_secs(15)) else {continue};
                                    if args["delivery"]!=id {continue}
                                    item=json!({"type":"function_call","id":format!("fc_{id}"),"call_id":format!("report_{id}"),
                                        "namespace":"mcp__maid_receipts","name":"awo_report","arguments":args.to_string()});
                                }
                            }
                        }
                    } else if let Some(tx)=&probe {
                    if let Some(out)=inputs.iter().find(|v|v["type"]=="function_call_output" && v["call_id"]=="ctx_probe"){
                        let _=tx.send(out["output"].clone());
                    } else if !called && inputs.iter().any(|v|v["role"]=="user" && v["content"].to_string().contains("offline-context-probe")){
                        called=true;
                        item=json!({"type":"function_call","id":"fc_probe","call_id":"ctx_probe",
                            "namespace":"mcp__maid_receipts","name":"window_context","arguments":"{}"});
                    }
                    }
                }
                let body=[
                    json!({"type":"response.created","response":{"id":"resp_fixture"}}),
                    json!({"type":"response.output_item.added","output_index":0,"item":item}),
                    json!({"type":"response.output_item.done","output_index":0,"item":item}),
                    json!({"type":"response.completed","response":{"id":"resp_fixture","status":"completed","output":[item]}})
                ].iter().map(|v|format!("event: {}\ndata: {v}\n\n",v["type"].as_str().unwrap())).collect::<String>();
                let _=write!(stream,"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body);
                // A resumed client can issue auxiliary requests. Keep the local
                // provider available for the whole bounded fixture interval.
            }
        });
        Ok(port)
 }
 #[test]
 #[ignore="requires local Codex and Windows ConPTY with loopback fixture"]
 fn installed_pinned_paste_offline()->Result<()>{
    let base=std::env::temp_dir().join(format!("maid-paste-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
    let home=base.join("codex");
    let project=base.join("project");
    std::fs::create_dir_all(&home)?;
    std::fs::create_dir(&project)?;
    let port=offline_codex_provider(Duration::from_secs(20))?;
    std::fs::write(home.join("config.toml"),format!(r#"check_for_update_on_startup = false
model = "gpt-5.4"
model_reasoning_effort = "medium"
model_provider = "offline_fixture"
[projects.{}]
trust_level = "trusted"
[model_providers.offline_fixture]
name = "Offline Fixture"
base_url = "http://127.0.0.1:{port}/v1"
env_key = "MAID_FIXTURE_API_KEY"
wire_api = "responses"
"#,serde_json::to_string(&project.to_string_lossy())?))?;
    let session=crate::session::Session::spawn_with_args(&project,"codex",36,180,Some(true),
        &[("CODEX_HOME",&home.to_string_lossy()),("MAID_FIXTURE_API_KEY","test-fixture")],&[])?;
    let deadline=Instant::now()+Duration::from_secs(18);
    let mut sent=false;
    loop {
        thread::sleep(Duration::from_millis(100));
        let p=session.parser.lock().unwrap();
        let obs=bridge::gate::observe("codex",p.screen());
        ensure!(Instant::now()<deadline,"Fixture timed out: {}",p.screen().contents());
        if sent && p.screen().contents().contains("Offline fixture reply"){break}
        if !sent && obs["model"].is_string(){
            ensure!(obs["reasoning"]=="medium","Unexpected fixture level");
            drop(p);
            let text=format!("AWO task {}", "synthetic 文本 ".repeat(80));
            let result=session.checked_prompt("codex",&text,Some(obs))?.recv_timeout(Duration::from_secs(6))?;
            if result!=crate::session::Submission::Submitted{
                let p=session.parser.lock().unwrap();
                let rows:Vec<_>=visible_prompt_lines(p.screen(),20).into_iter().map(|s|s.trim().chars().take(70).collect::<String>()).collect();
                anyhow::bail!("Paste failed: {result:?} {rows:?}");
            }
            sent=true;
        }
    }
    drop(session);
    Ok(())
 }
 fn resume_after_upgrade(automatic:bool, real:bool, fresh:bool) -> Result<()> {
    run_upgrade_fixture(automatic,real,fresh,false)
 }
 fn settled_frame(host:&Host,id:&str)->Result<Snapshot>{
    let deadline=Instant::now()+Duration::from_secs(1);
    loop {
        match host.snapshot(id,0){
            Err(err) if err.to_string()=="Frame in progress" && Instant::now()<deadline =>
                thread::sleep(Duration::from_millis(15)),
            other=>return other,
        }
    }
 }
 #[test]
 #[ignore = "requires installed Codex and MAID_TEST_OLD_EXE / MAID_TEST_NEW_EXE from verified Windows packages"]
 fn packaged_codex_upgrade_offline()->Result<()> {
    packaged_upgrade(false)
 }
 #[test]
 #[ignore = "requires packaged Codex upgrade fixtures and local loopback MCP"]
 fn packaged_codex_context_offline()->Result<()> {
    packaged_upgrade(true)
 }
 fn packaged_upgrade(probe:bool)->Result<()> {
    let base=std::env::temp_dir().join(format!("maid-gate-{}",std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
    std::fs::create_dir(&base)?;
    let (home,project,key)=upgrade_history(&base,true,false)?;
    let (tx,rx)=std::sync::mpsc::channel();
    if probe {
        let port=offline_codex_server(Duration::from_secs(70),Some(tx),None)?;
        let config=home.join("config.toml");
        std::fs::write(&config,std::fs::read_to_string(&config)?.replace("127.0.0.1:1/", &format!("127.0.0.1:{port}/")))?;
    }
    let index=base.join("projects.json");
    std::fs::write(&index,json!({"projects":{"Gate":{"repository":project}}}).to_string())?;
    let state=crate::startup::installed_host_state(&index)?;
    std::fs::create_dir_all(&state)?;
    let roles=base.join("native-workbench-state/roles.sqlite3");
    let install=|name:&str,folder:&str|->Result<std::process::Command>{
        let dir=base.join(folder);
        std::fs::create_dir(&dir)?;
        let exe=dir.join("maid.exe");
        std::fs::copy(std::env::var(name)?,&exe)?;
        std::fs::write(dir.join("maid-install.json"),json!({"index":index}).to_string())?;
        assert_eq!(crate::startup::installed_index(&exe)?,index);
        let mut c=std::process::Command::new(exe);
        for (k,_) in std::env::vars_os(){
            let upper=k.to_string_lossy().to_ascii_uppercase();
            if ["MAID_","CODEX_","OPENAI_","AWO_"].iter().any(|prefix|upper.starts_with(prefix)){c.env_remove(k);}
        }
        c.env("CODEX_HOME",&home).env("CODEX_CI","1").env("MAID_FIXTURE_API_KEY","test-fixture")
            .env("MAID_NO_UPDATE_CHECK","1").env("MAID_HOST_INDEX",&index).env("MAID_HOST_ROLES_DB",&roles);
        Ok(c)
    };
    let mut next=install("MAID_TEST_NEW_EXE","new")?;
    let _guard=ChildGuard(install("MAID_TEST_OLD_EXE","old")?.arg("--native-host").arg(&state).spawn()?);
    let old=ready(&state);
    ensure!(old.skew,"Expected a different previous version");
    let second=write_upgrade_log(&home,&project,"10000000-0000-0000-0000-000000000002","Planner history marker")?;
    let mut expected=Vec::new();
    for (history,marker,fields) in [
        (key,"Synthetic history marker",["Reviewer","Inspect","Verify"]),
        (second,"Planner history marker",["Planner","Plan","Delegate"]),
    ] {
        let row:Info=serde_json::from_value(old.rpc(json!({"op":"resume","cwd":project,"history":history,"rows":30,"cols":100,"color":true}))?)?;
        let fields=fields.map(String::from);
        crate::ledger::edit_fields(&roles,&row.id,&Default::default(),&fields)?;
        expected.push((row.id,history.id,marker,fields));
    }
    ensure!(expected[0].0!=expected[1].0,"Duplicate window");
    let verify=|host:&Host|->Result<()>{
        let deadline=Instant::now()+Duration::from_secs(20);
        let rows=host.list()?;
        ensure!(rows.len()==expected.len(),"Unexpected window count");
        let bindings=host.upgrade_identities()?.context("Missing identities")?;
        ensure!(bindings.len()==expected.len(),"Unexpected binding count");
        for (window,id,marker,fields) in &expected {
            ensure!(rows.iter().any(|r|r.alive && r.id==*window),"Missing live window");
            ensure!(bindings.get(window)==Some(id),"Unexpected binding");
            ensure!(crate::ledger::snapshot(&roles,window)?==*fields,"Role changed");
            loop {
                let shot=settled_frame(host,window)?;
                let mut parser=vt100::Parser::new(shot.rows,shot.cols,0);
                parser.process(&shot.data);
                let text=parser.screen().contents();
                ensure!(!expected.iter().any(|(w,_,m,_)|w!=window && text.contains(*m)),"Mixed histories");
                if text.contains(*marker) && codex_checkpoint_prompt(parser.screen()){break}
                ensure!(Instant::now()<deadline,"Codex did not restore {marker} and reach its prompt");
                thread::sleep(Duration::from_millis(150));
            }
        }
        Ok(())
    };
    verify(&old)?;
    ensure!(install("MAID_TEST_NEW_EXE","check")?.args(["--upgrade-host","--check"]).status()?.success(),"Preflight failed");
    verify(&old)?;
    ensure!(next.arg("--upgrade-host").status()?.success(),"Upgrade failed");
    let new=Host::negotiated_existing(&state)?;
    let result=verify(&new).and_then(|_|->Result<()>{
        if probe {
            let window=&expected[0].0;
            new.acquire(window)?;
            new.input(window,b"offline-context-probe")?;
            thread::sleep(Duration::from_millis(250));
            new.input(window,b"\r")?;
            let output=rx.recv_timeout(Duration::from_secs(20)).context("No Codex MCP response")?;
            let text=output.as_str().or_else(||output.as_array()?.last()?["text"].as_str())
                .context("Missing MCP text")?;
            let ctx:serde_json::Value=serde_json::from_str(text).context("Invalid MCP context")?;
            ensure!(ctx["client"]=="codex" && ctx["project"]=="project" && ctx["verified_resume"]==true
                && ctx["role"]=="Reviewer" && ctx["task"]=="Inspect" && ctx["handoff"]=="Verify"
                && ctx["secretary"]==false,"Wrong restored context");
        }
        Ok(())
    });
    for (window,..) in &expected {new.close(window)?;}
    new.stop_if_idle()?;
    ensure!(new.version==env!("CARGO_PKG_VERSION"),"Wrong replacement version");
    result
 }
    struct ChildGuard(std::process::Child);
    impl Drop for ChildGuard { fn drop(&mut self) { let _=self.0.kill(); let _=self.0.wait(); } }
 pub(super) fn upgrade_history(base:&Path,real:bool,fresh:bool)->Result<(std::path::PathBuf,std::path::PathBuf,crate::history::Key)>{
    timed_upgrade_history(base,real,fresh,Duration::from_secs(20))
 }
 pub(super) fn timed_upgrade_history(base:&Path,real:bool,fresh:bool,lifetime:Duration)->Result<(std::path::PathBuf,std::path::PathBuf,crate::history::Key)>{
    let state=base.join("state");
    let home=base.join("codex");
    let project=base.join("project");
    std::fs::create_dir_all(state)?;
    std::fs::create_dir_all(&project)?;
    // Separate CODEX_HOME directories can still share a client conversation lock.
    static SERIAL:std::sync::atomic::AtomicU32=std::sync::atomic::AtomicU32::new(1);
    let serial=SERIAL.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
    let id=format!("{:08x}-0000-4000-8000-{serial:012x}",std::process::id());
    let key=write_upgrade_log(&home,&project,&id,"Synthetic history marker")?;
    let port=if fresh {offline_codex_provider(lifetime)?} else {1};
    if real {
        let dir = serde_json::to_string(&project.to_string_lossy())?;
        std::fs::write(home.join("config.toml"), format!(concat!(
            "check_for_update_on_startup = false\n",
            "model = \"gpt-5.4\"\nmodel_provider = \"offline_fixture\"\n",
            "[projects.{}]\ntrust_level = \"trusted\"\n",
            "[model_providers.offline_fixture]\nname = \"Offline Fixture\"\n",
            "base_url = \"http://127.0.0.1:{}/v1\"\nenv_key = \"MAID_FIXTURE_API_KEY\"\nwire_api = \"responses\"\n"
        ), dir,port))?;
    }
    Ok((home,project,key))
 }
 fn write_upgrade_log(home:&Path,project:&Path,id:&str,marker:&str)->Result<crate::history::Key>{
    let sessions=home.join("sessions/2026/12/10");
    std::fs::create_dir_all(&sessions)?;
    let at="2026-12-10T00:00:00.000Z";
    let log=format!("rollout-2026-12-10T00-00-00-{id}.jsonl");
    let meta=json!({"timestamp":at,"type":"session_meta","payload":{"id":id,"cwd":project,
        "timestamp":at,"source":"cli","originator":"codex_cli_rs","cli_version":"0.175.0","model_provider":"offline_fixture"}});
    let item=json!({"timestamp":at,"type":"response_item","payload":{"type":"message",
        "role":"user","content":[{"type":"input_text","text":marker}]}});
    let event=json!({"timestamp":at,"type":"event_msg","payload":{"type":"user_message",
        "message":marker,"images":[],"local_images":[],"text_elements":[]}});
    std::fs::write(sessions.join(&log), format!("{meta}\n{item}\n{event}\n"))?;
    let key=crate::history::Key { client:crate::history::Client::Codex, id:id.into(),
        log:Some(Path::new("2026/12/10").join(log)) };
    Ok(key)
 }
 fn run_upgrade_fixture(automatic:bool,real:bool,fresh:bool,interrupt:bool)->Result<()> {
    let base=std::env::temp_dir().join(format!("maid-exit-resume-{}-{:?}", crate::test_run_id(),
        std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
    let state=base.join("state");
    let (home,project,key)=upgrade_history(&base,real,fresh)?;
    let id=key.id.as_str();
    let launch=|old: bool|->Result<ChildGuard>{
        let mut cmd=std::process::Command::new(std::env::current_exe()?);
        cmd.args(["--exact","host::tests::serve_fixture","--nocapture"])
           .env("MAID_TEST_PIPE_STATE",&state).env("CODEX_HOME",&home);
        if real {
            cmd.env("MAID_FIXTURE_API_KEY","test-fixture").env_remove("OPENAI_API_KEY");
        } else if automatic {cmd.env("MAID_TEST_AUTO_QUIT","1");}
        else {cmd.env("MAID_TEST_RESUME_SHELL","1");}
        if old {cmd.env("MAID_LEGACY_FIXTURE","1");}
        Ok(ChildGuard(cmd.spawn()?))
    };
    let mut old=launch(!interrupt)?;
    let old_writer=ready(&state);
    let row:Info=if fresh {serde_json::from_value(old_writer.rpc(json!({"op":"create","cwd":project,"kind":"codex","rows":30,"cols":100,"color":true}))?)?} else {
        serde_json::from_value(old_writer.rpc(json!({"op":"resume","cwd":project,
            "history":key,"rows":30,"cols":100,"color":true}))?)?
    };
    let marker=if fresh {"New isolated history marker"} else {"Synthetic history marker"};
    let key=if fresh {
        old_writer.acquire(&row.id)?;
        let until=Instant::now()+Duration::from_secs(15);
        let mut sent=false;
        loop {
            let shot=settled_frame(&old_writer,&row.id)?;
            let mut p=vt100::Parser::new(shot.rows,shot.cols,0);
            p.process(&shot.data);
            if codex_checkpoint_prompt(p.screen()){
                if !sent {
                    old_writer.input(&row.id,marker.as_bytes())?;
                    thread::sleep(Duration::from_millis(200));
                    old_writer.input(&row.id,&[13])?;
                    sent=true;
                } else if p.screen().contents().contains("Offline fixture reply") {break}
            }
            ensure!(Instant::now()<until,"Fresh fixture not ready: {}",p.screen().contents());
            thread::sleep(Duration::from_millis(100));
        }
        old_writer.release(&row.id)?;
        let mut found=None;
        for _ in 0..40 {
            if old_writer.upgrade_blockers()?.get(&row.id)==Some(&UpgradeBlocker::AwaitingClientCheckpoint){
                let cat=crate::history::test_codex_key(&home,&project.canonicalize()?,id)?;
                found=Some(cat);
                break;
            }
            thread::sleep(Duration::from_millis(100));
        }
        let found=found.context("Fresh chat was not bound")?;
        let until=Instant::now()+Duration::from_secs(9);
        while !resume_is_managed(&found,&home.join("sessions").canonicalize()?)? {
            ensure!(Instant::now()<until,"Host did not proactively claim the saved identity");
            thread::sleep(Duration::from_millis(100));
        }
        found
    } else {key};
    let roles=state.join("roles.sqlite3");
    let fields=["Reviewer","Inspect changes","Check test evidence"].map(String::from);
    crate::ledger::edit_fields(&roles,&row.id,&Default::default(),&fields)?;
    let db=rusqlite::Connection::open(state.join("window-tasks.sqlite3"))?;
    db.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,status,reply_summary)
        VALUES('done-task','previous',?1,'demo',0,'done','finished')",[&row.id])?;
    old_writer.acquire(&row.id)?;
    if interrupt {
        let wait_screen=|predicate:fn(&vt100::Screen)->bool|->Result<()>{
            let until=Instant::now()+Duration::from_secs(10);
            loop {
                let shot=settled_frame(&old_writer,&row.id)?;
                let mut parser=vt100::Parser::new(shot.rows,shot.cols,0);
                parser.process(&shot.data);
                if predicate(parser.screen()){return Ok(())}
                ensure!(Instant::now()<until,"Unexpected screen: {}",parser.screen().contents());
                thread::sleep(Duration::from_millis(50));
            }
        };
        old_writer.input(&row.id,b"Interrupt this request")?;
        thread::sleep(Duration::from_millis(200));
        old_writer.input(&row.id,&[13])?;
        wait_screen(|s|s.contents().contains("esc to interrupt"))?;
        old_writer.input(&row.id,&[3])?;
        wait_screen(codex_checkpoint_prompt).context("after interrupt")?;
        let live=old_writer.list()?;
        ensure!(live.len()==1 && live[0].alive && live[0].kind=="codex","Unexpected shell");
        old_writer.input(&row.id,&[3])?;
        wait_screen(|s|s.contents().to_lowercase().contains("again to exit") || s.contents().contains("MAID local shell ready")).context("after exit")?;
        if old_writer.list()?[0].kind=="codex" {old_writer.input(&row.id,&[3])?;}
        let deadline=Instant::now()+Duration::from_secs(10);
        loop {
            let windows=old_writer.list()?;
            if windows[0].kind=="recovery-resume-codex" {break}
            ensure!(Instant::now()<deadline,"No recovery shell: {}",windows[0].kind);
            thread::sleep(Duration::from_millis(50));
        }
        old_writer.restart_client(&row.id)?;
        wait_screen(|s|codex_checkpoint_prompt(s) && s.contents().contains("Offline fixture reply"))?;
        assert_eq!(old_writer.resume(&project,&key,30,100)?.id,row.id);
        assert_eq!(crate::ledger::snapshot(&roles,&row.id)?,fields);
        old_writer.close(&row.id)?;
        let blank=old_writer.create(&project,"codex",false,30,100)?;
        crate::ledger::edit_fields(&roles,&blank.id,&Default::default(),&fields)?;
        let wait_empty=||->Result<()>{
            let until=Instant::now()+Duration::from_secs(10);
            let mut ready_since=None;
            loop {
                let snap=settled_frame(&old_writer,&blank.id)?;
                let mut parser=vt100::Parser::new(snap.rows,snap.cols,0);
                parser.process(&snap.data);
                if parser.screen().contents().contains("Ask Codex to do anything") &&
                    empty_dispatch_prompt("codex",parser.screen()){
                    ensure!(!parser.screen().contents().contains(marker),"Inherited previous chat");
                    if ready_since.get_or_insert_with(Instant::now).elapsed()>=Duration::from_millis(500){
                        return Ok(())
                    }
                } else {
                    ready_since=None;
                }
                ensure!(Instant::now()<until,"Missing new conversation {:?}",parser.screen().contents());
                thread::sleep(Duration::from_millis(50));
            }
        };
        wait_empty()?;
        assert_eq!(old_writer.upgrade_blockers()?.get(&blank.id),Some(&UpgradeBlocker::NoBoundHistory));
        old_writer.acquire(&blank.id)?;
        old_writer.input(&blank.id,&[3])?;
        let until=Instant::now()+Duration::from_secs(10);
        let mut confirmed=false;
        loop {
            let win=old_writer.list()?;
            if win[0].kind=="recovery-new-codex"{break}
            let snap=settled_frame(&old_writer,&blank.id)?;
            let mut parser=vt100::Parser::new(snap.rows,snap.cols,0);
            parser.process(&snap.data);
            if !confirmed && parser.screen().contents().to_lowercase().contains("again to exit"){
                old_writer.input(&blank.id,&[3])?;
                confirmed=true;
            }
            ensure!(Instant::now()<until,"Expected unbound shell, got {}",win[0].kind);
            thread::sleep(Duration::from_millis(50));
        }
        old_writer.restart_client(&blank.id)?;
        // Race the initial draw. Codex may exit, request confirmation or
        // consume the interrupt while starting. Never synthesize a retry.
        old_writer.acquire(&blank.id)?;
        old_writer.input(&blank.id,&[3])?;
        let until=Instant::now()+Duration::from_secs(12);
        let mut prompted=None;
        let mut confirmation_seen=false;
        loop {
            let windows=old_writer.list()?;
            ensure!(windows.len()==1 && windows[0].id==blank.id,"Lost or replaced startup window");
            let win=&windows[0];
            if win.kind=="recovery-new-codex" {
                ensure!(win.alive,"Recovery shell is not live");
                println!("Startup interrupt: returned to recovery shell");
                old_writer.restart_client(&blank.id)?;
                break
            }
            ensure!(win.kind=="codex" && Instant::now()<until,
                "Startup interrupt left window unavailable: {} alive={}",win.kind,win.alive);
            if win.alive {
                let snap=settled_frame(&old_writer,&blank.id)?;
                let mut parser=vt100::Parser::new(snap.rows,snap.cols,0);
                parser.process(&snap.data);
                let text=parser.screen().contents();
                if !confirmation_seen && text.to_lowercase().contains("again to exit"){
                    confirmation_seen=true;
                    println!("Startup interrupt: client requests confirmation");
                }
                if text.contains("Ask Codex to do anything") && empty_dispatch_prompt("codex",parser.screen()){
                    if prompted.get_or_insert_with(Instant::now).elapsed()>=Duration::from_millis(800){
                        old_writer.release(&blank.id)?;
                        println!("Startup interrupt: Codex stayed live");
                        break
                    }
                }else{prompted=None;}
            }
            thread::sleep(Duration::from_millis(60));
        }
        wait_empty()?;
        old_writer.acquire(&blank.id)?;
        for (bytes,visible) in [(b"maid-probe".as_slice(),true),(b"\x15".as_slice(),false)] {
            old_writer.input(&blank.id,bytes)?;
            let deadline=Instant::now()+Duration::from_secs(5);
            loop {
                let snap=settled_frame(&old_writer,&blank.id)?;
                let mut parser=vt100::Parser::new(snap.rows,snap.cols,0);
                parser.process(&snap.data);
                let text=parser.screen().contents();
                if text.contains("maid-probe")==visible &&
                    (visible || text.contains("Ask Codex to do anything")){break}
                ensure!(Instant::now()<deadline,"Draft change not visible after startup interrupt: {visible}");
                thread::sleep(Duration::from_millis(60));
            }
        }
        old_writer.release(&blank.id)?;
        assert_eq!(old_writer.upgrade_blockers()?.get(&blank.id),Some(&UpgradeBlocker::NoBoundHistory));
        assert_eq!(crate::ledger::snapshot(&roles,&blank.id)?,fields);
        old_writer.close(&blank.id)?;
        old_writer.stop_if_idle()?;
        ensure!(old.0.wait()?.success(),"Host did not shut down cleanly");
        return Ok(())
    }
    if !automatic {old_writer.input(&row.id,b"echo unfinished draft")?;}
    let watcher=Host::connect_with(&state, |_| bail!("must not replace a live host"))?;
    assert!(watcher.skew);
    assert_eq!(watcher.upgrade_blockers()?.get(&row.id), Some(&UpgradeBlocker::InputHeld));
    assert!(watcher.stop_if_idle().is_err());
    assert_eq!(watcher.list()?.iter().filter(|row|row.alive).count(),1);
    assert!(crate::upgrade::pending(&db,HOST_BUILD)?.is_empty());
    if automatic {
        thread::sleep(Duration::from_millis(1350));
        assert!(watcher.list()?[0].alive, "must not close while another frontend owns input");
        old_writer.release(&row.id)?;
        if fresh {crate::switch_host::drain_fixture(&watcher)?;}
    } else {
        old_writer.input(&row.id,b"\r")?;
        old_writer.input(&row.id,b"exit\r")?;
    }
    let deadline=Instant::now()+Duration::from_secs(if real {15}else{5});
    while watcher.list()?[0].alive {
        if Instant::now() >= deadline && real {
            let shot=watcher.snapshot(&row.id,0)?;
            let mut p=vt100::Parser::new(shot.rows,shot.cols,0);
            p.process(&shot.data);
            eprintln!("Isolated Codex fixture screen, cursor {:?}: {}", p.screen().cursor_position(),p.screen().contents());
        }
        ensure!(Instant::now()<deadline,"Fixture did not exit normally");
        thread::sleep(Duration::from_millis(25));
    }
    if !automatic {
        assert!(watcher.stop_if_idle().is_err(),"writer lease must be released");
        old_writer.release(&row.id)?;
    }
    if automatic && !fresh {
        let status:String=db.query_row("SELECT progress FROM upgrade_checkpoints WHERE id=?",
            [&row.id],|r|r.get(0))?;
        assert_eq!(status,"closing","the identity must be durable before the client quits");
    }
    let deadline=Instant::now()+Duration::from_secs(5);
    while !watcher.retire_if_safe(&state,&watcher.list()?)?{
        ensure!(Instant::now()<deadline,"The exited client's process tree did not settle");
        thread::sleep(Duration::from_millis(30));
    }
    assert!(old.0.wait()?.success());
    let rows=crate::upgrade::pending(&db,HOST_BUILD)?;
    assert_eq!(rows.len(),1);
    assert_eq!(rows[0].0,row.id);
    let mut current=launch(false)?;
    let first=ready(&state);
    let second=ready(&state);
    for client in [&first,&second] {
        let restored=client.list()?;
        assert_eq!(restored.len(),1);
        assert_eq!(restored[0].id,row.id);
        assert!(restored[0].alive);
        assert!(!client.upgrade_recovery()?);
    }
    if real {
        let deadline=Instant::now()+Duration::from_secs(8);
        loop {
            let shot=settled_frame(&first,&row.id)?;
            let mut p=vt100::Parser::new(shot.rows,shot.cols,0);
            p.process(&shot.data);
            if p.screen().contents().contains(marker) && (!fresh || p.screen().contents().contains("Offline fixture reply")) && codex_checkpoint_prompt(p.screen()) {break;}
            if Instant::now()>=deadline {
                bail!("Restored client did not load the original saved turn: {:?}", p.screen().contents());
            }
            thread::sleep(Duration::from_millis(35));
        }
    }
    assert_eq!(first.resume(&project,&key,16,60)?.id,row.id,"same native ID must focus existing window");
    assert_eq!(crate::ledger::snapshot(&roles,&row.id)?,fields);
    assert_eq!(first.tasks()?.iter().map(|t|t["status"].as_str()).collect::<Vec<_>>(),vec![Some("done")]);
    first.acquire(&row.id)?;
    assert!(second.acquire(&row.id).is_err());
    first.close(&row.id)?;
    first.stop_if_idle()?;
    assert!(current.0.wait()?.success());
    Ok(())
 }
 #[test]
 fn legacy_054_host_is_replaced_only_after_read_only_task_check() -> Result<()> {
    let state=std::env::temp_dir().join(format!("maid-legacy-upgrade-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state)?;
    let mut old=compatible_legacy_protocol_fixture(&state);
    drop(ready(&state));
    let mut replacement=None;
    let (reader,writer)=Host::upgrade_connections(&state,|path|Host::connect_with(path,|p|{
        assert!(replacement.is_none());
        replacement=Some(fixture(p,false));
        Ok(())
    }))?.context("idle legacy host should upgrade")?;
    assert!(old.wait()?.success());
    assert!(writer.warning().is_none());
    assert!(reader.list()?.is_empty());
    let session=writer.create(&state,"shell",false,12,60)?;
    writer.close(&session.id)?;
    writer.stop_if_idle()?;
    assert!(replacement.unwrap().wait()?.success());
    Ok(())
 }
 #[test]
 fn legacy_host_with_unfinished_task_is_not_retired() -> Result<()> {
    let state=std::env::temp_dir().join(format!("maid-legacy-pending-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state)?;
    let mut old=compatible_legacy_protocol_fixture(&state);
    drop(ready(&state));
    let db=rusqlite::Connection::open(state.join("window-tasks.sqlite3"))?;
    db.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,status) VALUES('pending-legacy','a','b','demo',0,'queued')",[])?;
    let result=(||->Result<()>{
        let host=Host::connect_with(&state, |_|bail!("pending legacy work must block replacement"))?;
        assert!(host.skew);
        assert_eq!(host.upgrade_blockers()?.get("a"),Some(&UpgradeBlocker::UnfinishedTask));
        assert_eq!(host.upgrade_blockers()?.get("b"),Some(&UpgradeBlocker::UnfinishedTask));
        assert!(!host.retire_if_safe(&state,&host.list()?)?);
        assert_eq!(db.query_row("SELECT status FROM tasks WHERE task_id='pending-legacy'",[],|row|row.get::<_,String>(0))?,"queued");
        assert!(host.cancel_queued("wrong","pending-legacy").is_err());
        host.cancel_queued("b","pending-legacy")?;
        assert!(host.cancel_queued("b","pending-legacy").is_err());
        assert_eq!(db.query_row("SELECT status FROM tasks WHERE task_id='pending-legacy'",[],|row|row.get::<_,String>(0))?,"cancelled");
        assert!(host.retire_if_safe(&state,&host.list()?)?);
        Ok(())
    })();
    if result.is_err(){let _=old.kill();}
    let status=old.wait()?;
    result?;
    assert!(status.success());
    Ok(())
 }
 #[test]
 fn stop_if_idle_preserves_unfinished_tasks_without_live_sessions() -> Result<()> {
    let state=std::env::temp_dir().join(format!("maid-idle-pending-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state)?;
    let mut process=fixture(&state,false);
    let host=ready(&state);
    let result=(||->Result<()>{
        let db=rusqlite::Connection::open(state.join("window-tasks.sqlite3"))?;
        db.execute(
            "INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,status) VALUES('pending-test','gone-source','gone-target','demo',0,'queued')",
            []
        )?;
        assert_eq!(host.upgrade_blockers()?.get("gone-source"),Some(&UpgradeBlocker::UnfinishedTask));
        assert_eq!(host.upgrade_blockers()?.get("gone-target"),Some(&UpgradeBlocker::UnfinishedTask));
        assert!(host.stop_if_idle().is_err());
        db.execute("UPDATE tasks SET status='failed' WHERE task_id='pending-test'",[])?;
        host.stop_if_idle()?;
        Ok(())
    })();
    if result.is_err(){let _=process.kill();}
    let status=process.wait()?;
    result?;
    assert!(status.success());
    Ok(())
 }
 #[test]
 fn stop_if_idle_refuses_a_stale_input_lease_on_an_exited_entry() -> Result<()> {
    let state=std::env::temp_dir().join(format!("maid-dead-lease-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state)?;
    let db=rusqlite::Connection::open(state.join("lease-fixture.sqlite3"))?;
    db.execute_batch("CREATE TABLE tasks(task_id TEXT PRIMARY KEY,from_window TEXT,to_window TEXT,body TEXT,auto_return INTEGER,status TEXT,reply_summary TEXT);")?;
    let session=Session::spawn(&state,12,60)?;
    session.input(if cfg!(windows){b"exit\r"}else{b"exit\n"})?;
    let info=Info{id:"dead-lease".into(),cwd:state.to_string_lossy().into_owned(),kind:"codex".into(),name:"Codex".into(),secretary:false,alive:false,receive_left:0,policy:Default::default(),activity:String::new()};
    let mut hub=Hub{db:Some(db),..Default::default()};
    hub.entries.insert(info.id.clone(),Entry{launch_session_id:None,launch_id:String::new(),grant:None,token:String::new(),info,session,writer:Some(7),view_owner:None,history:None,color:None,quit:Default::default(),resume_claim:None,delivery:None,exit_frame:None,first_line:None,interrupt:None});
    let deadline=Instant::now()+Duration::from_secs(2);
    while hub.entries["dead-lease"].session.alive() && Instant::now()<deadline {thread::sleep(Duration::from_millis(10));}
    assert!(!hub.entries["dead-lease"].session.alive());
    assert_eq!(hub.upgrade_blockers()?.get("dead-lease"),Some(&UpgradeBlocker::InputHeld));
    assert!(!hub.can_stop_if_idle()?);
    hub.entries.get_mut("dead-lease").unwrap().writer=None;
    let deadline=Instant::now()+Duration::from_secs(3);
    while !hub.can_stop_if_idle()?{
        ensure!(Instant::now()<deadline,"the exited shell's process tree did not settle");
        thread::sleep(Duration::from_millis(20));
    }
    Ok(())
 }
 #[test]
 fn process_restart_preserves_receipts_and_stops_unconfirmed_deliveries() -> Result<()> {
    struct Server(std::process::Child);
    impl Drop for Server {
        fn drop(&mut self) { let _=self.0.kill(); let _=self.0.wait(); }
    }
    let state=std::env::temp_dir().join(format!("maid-crash-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state)?;
    let mut first=Server(fixture(&state,false));
    let client=ready(&state);
    let db=rusqlite::Connection::open(state.join("window-tasks.sqlite3"))?;
    // Retain the writer lock after commit until the first process is gone.
    // Its background pump must not consume the seeded crash snapshot.
    db.execute_batch("PRAGMA locking_mode=EXCLUSIVE;
        INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,mode,status,delivery_started,sent_at,reply_summary)
        VALUES ('inflight','lead','draw','figure',0,'awo','queued',1,0,''),
               ('waiting','lead','draw','caption',0,'awo','queued',0,0,''),
               ('submitted','lead','review','review',0,'awo','sent',0,123,''),
               ('finished','lead','draw','previous',0,'awo','done',0,122,'accepted');")?;
    first.0.kill()?;
    first.0.wait()?;
    drop(client);
    assert_eq!(db.query_row("SELECT count(*) FROM tasks WHERE status='queued'",[],|r|r.get::<_,i64>(0))?,2);
    drop(db);
    for _ in 0..2 {
        let mut next=Server(fixture(&state,false));
        let host=ready(&state);
        let db=rusqlite::Connection::open(state.join("window-tasks.sqlite3"))?;
        let rows=db.prepare("SELECT task_id,status,failure_reason,delivery_started,sent_at,reply_summary FROM tasks ORDER BY task_id")?
            .query_map([],|r|Ok((r.get::<_,String>(0)?,r.get::<_,String>(1)?,r.get::<_,String>(2)?,
                r.get::<_,i64>(3)?,r.get::<_,i64>(4)?,r.get::<_,String>(5)?)))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        assert_eq!(rows,vec![
            ("finished".into(),"done".into(),"".into(),0,122,"accepted".into()),
            ("inflight".into(),"failed".into(),"host_restarted".into(),0,0,"".into()),
            ("submitted".into(),"failed".into(),"host_restarted".into(),0,123,"".into()),
            ("waiting".into(),"failed".into(),"host_restarted".into(),0,0,"".into()),
        ]);
        host.stop_if_idle()?;
        assert!(next.0.wait()?.success());
    }
    Ok(())
 }
 #[test]
 fn idle_timeout_keeps_unfinished_tasks_until_they_are_settled() -> Result<()> {
    let state=std::env::temp_dir().join(format!("maid-timeout-pending-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state)?;
    let mut process=fixture(&state,false);
    let host=ready(&state);
    let db=rusqlite::Connection::open(state.join("window-tasks.sqlite3"))?;
    db.execute("INSERT INTO tasks(task_id,from_window,to_window,body,auto_return,status) VALUES('pending-timeout','a','b','demo',0,'sent')",[])?;
    drop(host);
    thread::sleep(Duration::from_millis(900));
    assert!(process.try_wait()?.is_none());
    db.execute("UPDATE tasks SET status='done' WHERE task_id='pending-timeout'",[])?;
    let deadline=Instant::now()+Duration::from_secs(3);
    loop{if let Some(status)=process.try_wait()?{assert!(status.success());break}
        assert!(Instant::now()<deadline,"idle host did not exit after task settlement");
        thread::sleep(Duration::from_millis(25));}
    Ok(())
 }
 #[test] fn skew_keeps_live_child_then_upgrades_empty_host(){
    let state=std::env::temp_dir().join(format!("maid-skew-test-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state).unwrap();let mut old=legacy_protocol_fixture(&state);
    let admin=ready(&state);let info=admin.rpc(json!({"op":"create","kind":"shell","secretary":false,"cwd":state,"rows":16,"cols":60})).unwrap();
    let view=Host::connect_with(&state,|_|panic!("must retain live host")).unwrap();
    assert!(view.warning().unwrap().contains("switch only after"));
    assert_eq!(view.upgrade_blockers().unwrap().get(info["id"].as_str().unwrap()),Some(&UpgradeBlocker::LegacyHostNoCheckpoint));
    assert!(view.create(&state,"shell",false,16,60).is_err());assert_eq!(view.list().unwrap().len(),1);
    assert!(Host::upgrade_connections(&state, |p| Host::connect_with(p, |_| panic!("must retain live host"))).unwrap().is_none());
    view.close(info["id"].as_str().unwrap()).unwrap();
    assert!(view.upgrade_blockers().unwrap().is_empty());
    let mut replacement=None;
    let (reader, upgraded)=Host::upgrade_connections(&state,|path|Host::connect_with(path,|p|{
        assert!(replacement.is_none());replacement=Some(fixture(p,false));Ok(())
    })).unwrap().unwrap();
    assert!(old.wait().unwrap().success());
    assert!(view.list().is_err());assert!(admin.list().is_err());
    assert!(upgraded.warning().is_none());assert!(reader.list().unwrap().is_empty());
    let next=upgraded.create(&state,"shell",false,16,60).unwrap();
    assert_eq!(reader.list().unwrap()[0].id,next.id);
    upgraded.close(&next.id).unwrap();
    upgraded.stop_if_idle().unwrap();assert!(replacement.unwrap().wait().unwrap().success());
 }
 #[test] fn idle_host_exits_only_after_last_session_and_frontend(){
    let state=std::env::temp_dir().join(format!("maid-idle-test-{}",crate::test_run_id()));
    std::fs::create_dir_all(&state).unwrap();let mut child=fixture(&state,false);let h=ready(&state);
    thread::sleep(Duration::from_millis(900));assert!(child.try_wait().unwrap().is_none());
    let session=h.create(&state,"shell",false,16,60).unwrap();drop(h);
    thread::sleep(Duration::from_millis(900));let h=ready(&state);assert_eq!(h.list().unwrap()[0].id,session.id);
    h.close(&session.id).unwrap();drop(h);
    let deadline=std::time::Instant::now()+Duration::from_secs(4);
    loop{if let Some(exit)=child.try_wait().unwrap(){assert!(exit.success());break}
       assert!(std::time::Instant::now()<deadline);thread::sleep(Duration::from_millis(20));}
 }
 #[test]
 fn read_only_resize_preserves_the_input_lease_and_releases_geometry_on_detach() -> Result<()> {
    struct Guard(std::process::Child);
    impl Drop for Guard{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
    let dir=std::env::temp_dir();
    let state=dir.join(format!("maid-view-size-{}",std::process::id()));
    std::fs::create_dir_all(&state)?;
    let mut server=Guard(fixture(&state,false));
    let view=ready(&state);
    let other=ready(&state);
    assert!(view.view_resize);
    let session=view.create(&dir,"shell",false,12,46)?;
    let id=&session.id;
    let size=|host:&Host|->Result<_>{let s=host.snapshot(id,0)?;Ok((s.rows,s.cols))};
    assert!(view.fit_view(id,30,120)?);
    assert_eq!(size(&view)?,(30,120));
    assert!(view.input(id,b"x").is_err());
    assert!(view.fit_view(id,17,42)?);
    assert_eq!(size(&view)?,(30,120),"read-only fit never shrinks the child");
    assert!(!other.fit_view(id,36,140)?);
    assert!(other.fit_view_for_focus(id,36,140,true)?);
    view.release_view(id)?; // delayed blur must not release the new owner
    assert!(!view.fit_view(id,40,160)?);
    assert!(view.fit_view_for_focus(id,40,160,true)?);
    assert_eq!(size(&view)?,(40,160));
    other.acquire(id)?;
    assert!(!view.fit_view_for_focus(id,45,180,true)?);
    assert!(!view.fit_view(id,35,130)?);
    assert!(other.fit_view(id,17,70)?,"the input owner overrides the view owner");
    assert_eq!(size(&view)?,(17,70));
    other.release(id)?;
    assert!(!view.fit_view(id,30,120)?);
    other.release_view(id)?;
    assert!(view.fit_view(id,30,120)?);
    drop(view);
    let until=std::time::Instant::now()+Duration::from_secs(2);
    while !other.fit_view(id,36,140)? {
        ensure!(std::time::Instant::now()<until,"geometry was not released on detach");
        thread::sleep(Duration::from_millis(15));
    }
    assert_eq!(size(&other)?,(36,140));
    other.close(id)?;
    other.stop_if_idle()?;
    assert!(server.0.wait()?.success());
    Ok(())
 }
 #[test] fn shared_host_reconnect_lease_history_and_secretary(){
 let state=std::env::temp_dir().join(format!("maid-host-contract-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos()));
 std::fs::create_dir_all(&state).unwrap();let dir=std::env::temp_dir();
 struct Guard(std::process::Child);impl Drop for Guard{fn drop(&mut self){let _=self.0.kill();let _=self.0.wait();}}
 let mut server=Guard(std::process::Command::new(std::env::current_exe().unwrap()).args(["--exact","host::tests::serve_fixture","--nocapture"]).env("MAID_TEST_PIPE_STATE",&state).spawn().unwrap());
 let endpoint=pipe::name(&state).unwrap();
 let open=||{let start=std::time::Instant::now();loop{match pipe::Client::open(&endpoint){Ok(f)=>break Host::negotiated(f).unwrap(),Err(e)=>{assert!(start.elapsed()<Duration::from_secs(6),"Host connect failed: {e}");thread::sleep(Duration::from_millis(10));}}}};
 let a=open();
 for request in [json!({"op":"create"}), json!({"op":"hello","protocol":999})] {
    let mut f=pipe::open(&endpoint).unwrap();send(&mut f,&request).unwrap();
    assert!(read_frame(&mut f).unwrap()["error"].is_string());
 }
 assert!(a.list().unwrap().is_empty());
 let b=open();let i=a.create(&dir,"shell",true,14,64).unwrap();
 assert_eq!(b.create(&dir,"shell",true,14,64).unwrap().id,i.id);assert_eq!(b.list().unwrap().len(),1);
 assert!(a.input(&i.id,b"x").is_err());a.acquire(&i.id).unwrap();assert!(b.acquire(&i.id).is_err());assert!(b.resize(&i.id,5,30).is_err());assert!(b.stop_if_idle().is_err());
 a.input(&i.id,b"for /l %i in (1,1,22) do @echo HISTORY-%i\r").unwrap();
 let until=std::time::Instant::now()+Duration::from_secs(5);loop{let snap=b.snapshot(&i.id,0).unwrap();if String::from_utf8_lossy(&snap.data).contains("HISTORY-22"){break;}assert!(std::time::Instant::now()<until);thread::sleep(Duration::from_millis(20));}
 let prev=b.snapshot(&i.id,10).unwrap();assert!(prev.scroll>0);let text=String::from_utf8_lossy(&prev.data);assert!(text.contains("HISTORY-"),"{text}");
 drop(a);let until=std::time::Instant::now()+Duration::from_secs(2);while b.acquire(&i.id).is_err(){assert!(std::time::Instant::now()<until);thread::yield_now();}
 b.release(&i.id).unwrap();drop(b);let c=open();assert_eq!(c.list().unwrap()[0].id,i.id);
 c.acquire(&i.id).unwrap();c.input(&i.id,b"exit\r").unwrap();
 let until=std::time::Instant::now()+Duration::from_secs(5);while c.list().unwrap()[0].alive{assert!(std::time::Instant::now()<until);thread::sleep(Duration::from_millis(10));}
 c.release(&i.id).unwrap();
 let live=c.create(&dir,"shell",false,14,64).unwrap();let observer=open();
 c.acquire(&live.id).unwrap();assert!(observer.close(&live.id).is_err());
 assert!(observer.list().unwrap().iter().any(|entry|entry.id==live.id&&entry.alive));
 c.close(&live.id).unwrap();assert!(c.input(&live.id,b"x").is_err());assert!(observer.snapshot(&live.id,0).is_err());
 assert!(observer.list().unwrap().iter().all(|entry|entry.id!=live.id));
 let until=Instant::now()+Duration::from_secs(3);
 while !c.retire_if_safe(&dir,&c.list().unwrap()).unwrap(){
    assert!(Instant::now()<until,"Exited Shell process tree was not released");
    thread::sleep(Duration::from_millis(30));
 }
 assert!(server.0.wait().unwrap().success());
 }
}
