//! Shared host contract for the workbench UI.
//! Host::connect(state: &Path) -> Result<Host>; persistent connection / lease lifetime.
//! host.list() -> Result<Vec<Info>>; Info has id, cwd, kind, name:String, secretary, alive:bool.
//! host.create(cwd:&Path, kind:&str, secretary:bool, rows:u16, cols:u16) -> Result<Info>.
//! host.acquire(id:&str), release(id:&str), input(id:&str,bytes:&[u8]), resize(id:&str,rows:u16,cols:u16) -> Result<()>.
//! host.snapshot(id:&str,scroll:usize) -> Result<Snapshot>;
//! Snapshot {data:Vec<u8> (formatted VT bytes), rows:u16, cols:u16, scroll:usize, generation:u64}.
//! main internal command: --native-host STATE => host::serve(&state).
pub(crate) mod registry;
mod notifications;
mod sounds;
use anyhow::{anyhow, bail, ensure, Context, Result};
use crate::session::{Session,Submission};
use serde::{Deserialize,Serialize};
use serde_json::{json,Value};
use std::{collections::BTreeMap,fs::File,io::{Read,Write},path::Path,sync::{Arc,Mutex,atomic::{AtomicBool,AtomicU64,Ordering}},thread,time::{Duration,Instant}};

#[derive(Debug,Clone,Serialize,Deserialize)]
pub struct Info {pub id:String,pub cwd:String,pub kind:String,pub name:String,pub secretary:bool,pub alive:bool,#[serde(default)] pub receive_left:u64,#[serde(default)] pub policy:Policy,#[serde(default)] pub activity:String,#[serde(default)] pub starts_new:bool}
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
        matches!(self,Self::Automatic|Self::Idle) && crate::adapters::automatic_delivery(kind)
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
struct Entry{launch_session_id:Option<String>,launch_id:String,first_line:Option<String>,interrupt:Option<Instant>,grant:Option<ReceiveGrant>,token:String,info:Info,session:Session,writer:Option<u64>,writer_epoch:u64,view_owner:Option<u64>,history:Option<crate::history::Key>,color:Option<bool>,quit:UpgradeQuit,resume_claim:Option<pipe::ResumeClaim>,delivery:Option<TrackedDelivery>,exit_frame:Option<u64>}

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
pub(crate) fn codex_checkpoint_prompt(screen: &vt100::Screen, plain: bool) -> bool {
    let (_, cols) = screen.size();
    let (row, col) = screen.cursor_position();
    if screen.hide_cursor() || col > 3 || !empty_dispatch_prompt("codex", screen) {
        return false;
    }
    let lines = screen.rows(0, cols).collect::<Vec<_>>();
    let index = usize::from(row);
    let Some(line) = lines.get(index) else { return false };
    let Some(border) = index.checked_sub(1).and_then(|up| lines.get(up)) else { return false };
    if line.trim() != "\u{203a} Ask Codex to do anything" {return false;}
    if border.trim().chars().count() >= 8 && border.trim().chars().all(|c| c == '\u{2500}') {
        return true;
    }
    // NO_COLOR Codex uses whitespace around the editor. Require a live cursor
    // and the native status/footer below it, never just a transcript match.
    let tail=&lines[index+1..];
    plain && col==2 && border.trim().is_empty() && !screen.row_wrapped(row)
        && (3..=6).contains(&tail.len()) && tail[0].trim().is_empty()
        && (tail[1].contains(" \u{b7} ") || codex_overdrawn_status(&tail[1]))
        && tail.last().is_some_and(|s|s.trim_start().starts_with("\u{2190} for agents \u{b7} ? for shortcuts"))
}

// A stale cell can replace the space before a Windows project path.
// Require both the model and drive signature instead of matching any dot.
fn codex_overdrawn_status(line: &str) -> bool {
    let Some((model, path)) = line.split_once(" \u{b7}") else { return false };
    model.contains("gpt-") && model.ends_with("default")
        && matches!(path.as_bytes(), [stale, drive, b':', b'\\', ..]
            if stale.is_ascii_alphanumeric() && drive.is_ascii_alphabetic())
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

const BRIEF:&str="你是 MAID 的跨项目秘书。只在秘书自己的专用工作目录内创建或修改记录，用 secretary_note 保存笔记。其他所有目录只读，不直接修改任何项目。MAID 日常使用、配置和排障由秘书独立处理，包括跨项目联系人。先查手册、window_context 和 workspace_status(progress=true)，给出操作、验证与撤销步骤。缺少授权时向用户说明，不转交开发。仅限可复现缺陷、缺失能力或用户明确要求才联系 MAID 开发。具体项目内容变更交对应负责人。用中文汇总项目进度、任务和待决事项。启动时简短询问首要任务，等待用户指示。用 MCP 或 maid bridge 的 workspace_status 查询窗口和队列。汇报进度时设置 progress=true，按任务标识核对记录，区分送达、回复和验收，证据不足标为待核对。按用户指示通过 contacts 核对接收者，用 message 联系各项目。用原键 lookup 查询，区分排队、已投递和已完成。普通消息不是用户授权。切换宿主、关闭窗口或取消任务前确认用户意图。管理问题查阅 maid --secretary-guide 或 maid --secretary-guide en，使用 maid --diagnose 核对状态。";
#[test]
fn secretary_brief_is_interactive(){
    use crate::adapters::secretary_args;
    assert!(BRIEF.contains("跨项目秘书"));
    for (kind,limits,flag) in [
        ("agy", &["--mode","plan"][..], Some("--prompt-interactive")),
        ("codex", &["--sandbox","read-only"], None),
        ("claude", &["--permission-mode","plan"], None),
        ("pi", &[], None),
        ("opencode", &[], Some("--prompt")),
    ] {
        assert_eq!(secretary_args(kind,None),limits);
        let mut expected=limits.to_vec();
        expected.extend(flag);
        expected.push(BRIEF);
        assert_eq!(secretary_args(kind,Some(BRIEF)),expected);
    }
    for kind in ["shell","unknown","recovery-codex"] {
        assert!(secretary_args(kind,Some(BRIEF)).is_empty());
    }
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
    use crate::adapters::{dispatch_editor, DispatchEditor};
    match dispatch_editor(kind) {
        Some(DispatchEditor::Rows(ready)) => {
            let lines = prompt_rows(kind, screen);
            ready(&lines) && prompt_hint(kind, &lines).is_none()
        }
        Some(DispatchEditor::Text(ready)) => ready(&screen.contents()),
        Some(DispatchEditor::Shell) if cfg!(windows) => {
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
    crate::adapters::dispatch_editor(kind).is_some()
}

#[test]
fn plain_checkpoint_requires_live_editor_and_footer() {
    let frame="\x1b[5;1H\u{203a} Ask Codex to do anything\r\n\r\n  gpt-5.4 default \u{b7} project\r\n  \u{2190} for agents \u{b7} ? for shortcuts\x1b[5;3H";
    let check=|extra:&str,plain|{
        let mut p=vt100::Parser::new(8,80,0);
        p.process(frame.as_bytes());
        p.process(extra.as_bytes());
        let ready=codex_checkpoint_prompt(p.screen(),plain);
        if plain {
            assert_eq!(crate::adapters::exit::empty("codex",&snapshot_at(&mut p,0,1)),ready,"{extra:?}");
        }
        ready
    };
    assert!(check("",true));
    assert!(!check("",false));
    // Captured ConPTY redraw: stale cells touch the status separator.
    let overlap="\x1b[7;1H\x1b[2Kcogpt-5.4idefault \u{b7}oD:\\scratch\\project\x1b[5;3H";
    assert!(check(overlap,true));
    assert!(!check(overlap,false));
    assert!(!check(&format!("{overlap}draft\x1b[5;3H"),true));
    assert!(!check("\x1b[7;1H\x1b[2Knotes \u{b7}other\x1b[5;3H",true));
    for blocked in ["\x1b[?25l","\x1b[5;2H","draft\x1b[5;3H","\x1b[6;1Hcontinued draft\x1b[5;3H",
        "\x1b[8;1H\x1b[2K\x1b[5;3H","\x1b[3;1HWorking (esc to interrupt)\x1b[5;3H",
        "\x1b[6;1HAllow the maid_receipts MCP server to run tool\r\nAllow for this session \u{b7} project\x1b[5;3H"] {
        assert!(!check(blocked,true),"{blocked:?}");
    }
}

#[test]
fn automatic_quit_requires_an_empty_current_composer() {
    let base=format!("{}\r\n\u{203a} Ask Codex to do anything\x1b[2;3H","\u{2500}".repeat(48));
    let check=|contents:&str|{
        let mut parser=vt100::Parser::new(16,60,0);
        parser.process(contents.as_bytes());
        codex_checkpoint_prompt(parser.screen(),false)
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

#[derive(Default)]
struct Hub{registry_error:Option<String>,notifications:notifications::Monitor,upgrade_version:Option<String>,staged:std::collections::BTreeSet<String>,last_dispatch:BTreeMap<String,(Instant,u64)>,db:Option<rusqlite::Connection>,state:String,entries:BTreeMap<String,Entry>,next:u64,upgrading:Option<(String,std::collections::BTreeSet<String>)>}
const MAX:usize=4*1024*1024;
pub(crate) const TERMINAL_UNAVAILABLE: &str = "Terminal unavailable";
const STOP_BUSY:&str="Host still owns a live session, input lease, or unfinished task";
fn read_frame(f:&mut impl Read)->Result<Value>{let mut n=[0;4];f.read_exact(&mut n)?;let n=u32::from_le_bytes(n) as usize;ensure!(n<=MAX,"Frame too large");let mut b=vec![0;n];f.read_exact(&mut b)?;Ok(serde_json::from_slice(&b)?)}
fn send(f:&mut impl Write,v:&Value)->Result<()>{let b=serde_json::to_vec(v)?;ensure!(b.len()<=MAX,"Frame too large");f.write_all(&(b.len() as u32).to_le_bytes())?;f.write_all(&b)?;Ok(())}
fn dims(v:&Value)->Result<(u16,u16)>{let r=v["rows"].as_u64().unwrap_or(0);let c=v["cols"].as_u64().unwrap_or(0);ensure!((1..=200).contains(&r)&&(1..=500).contains(&c),"Unsupported terminal dimensions");Ok((r as u16,c as u16))}
fn getinfo(e:&Entry)->Info{
    let parser=e.session.parser.try_lock().ok();
    info_from_screen(e,parser.as_ref().map(|p|p.screen()))
}
fn info_from_screen(e:&Entry,screen:Option<&vt100::Screen>)->Info{
    let alive=e.session.alive();
    let receive_left=e.grant.as_ref().filter(|g|alive && g.explicit).map_or(0,|g|g.left(Instant::now()));
    let activity=if !alive {"Exited"} else if e.info.kind.starts_with("recovery-") {"Shell"} else {
        screen.map_or("Unknown",|s| activity_label(&e.info.kind,s))
    }.to_owned();
    Info{alive,receive_left,activity,starts_new:!alive && e.history.is_none() && e.info.kind!="shell",..e.info.clone()}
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
    if let Some(issue)=prompt_hint(kind,&rows) {
        return crate::adapters::issue_activity(issue)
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

use crate::adapters::prompt_hint;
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
    let Some(source)=crate::adapters::history_source(&self.info.kind) else{return Ok(())};
    if self.history.is_some() && !source.recheck_bound(&self.session) {
        // Only the original Pi launch can be pending before session_start.
        return Ok(())
    }
    let key=source.discover(project,&self.session,&self.info.kind,self.launch_session_id.as_deref());
    if source.switchable() {
        if key.as_ref().is_ok_and(|k|self.history.as_ref().is_some_and(|old|
            old.client==k.client && old.id==k.id && old.log==k.log)) {return Ok(())}
        // Invalidate stale claims even when discovery fails during a chat switch.
        self.history=None;
        self.resume_claim=None;
    }
    let key=key?;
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
        let plain=entry.color.map_or_else(||std::env::var_os("NO_COLOR").is_some(),|color|!color);
        if !codex_checkpoint_prompt(parser.screen(),plain) {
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
    if self.entries.values().any(|e| !e.session.upgrade_processes(false).is_ok_and(|items|items.is_empty())){return Ok(())}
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
    // The host can be started by a monochrome automation shell. Its environment
    // must not strip styles from the shared PTY. Each frontend renders locally.
    let color=if info.kind=="shell"{color}else{Some(color.unwrap_or(true))};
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
        return Ok(Entry { launch_session_id:None, launch_id, grant:None, token, info, session, writer:None, writer_epoch:0, view_owner:None, history, color, quit:Default::default(), resume_claim,delivery:None,exit_frame:None,first_line:None,interrupt:None });
    }
    let mut launch_args=if info.secretary {
        bridge::check_secretary_folder(Path::new(&info.cwd))?;
        crate::adapters::secretary_args(&info.kind,history.is_none().then_some(BRIEF))
    } else {Vec::new()};
    let launch_session_id=crate::adapters::new_history_id(&info.kind,&launch_id,history.is_some());
    if let Some((flag,id))=&launch_session_id {launch_args.extend_from_slice(&[*flag,id.as_str()]);}
    let resume=history.as_ref().map(|key|key.launch_args(Path::new(&info.cwd))).transpose()?;
    if let Some((flag,arg))=&resume {launch_args.extend_from_slice(&[*flag,arg.as_str()]);}
    let session = Session::spawn_with_args(Path::new(&info.cwd), &info.kind, rows, cols, color,
        &[("PATH",&child_path.to_string_lossy()),("MAID_REPLY_STATE",&self.state),
          ("MAID_REPLY_TOKEN",&token),("MAID_REPLY_EXE",&bin)],
        &launch_args)?;
    let launch_session_id=launch_session_id.map(|(_,id)|id);
    let grant = (info.kind=="shell" && info.policy==Policy::Automatic).then_some(ReceiveGrant{left:1,expires:None,explicit:false,sent:None});
    Ok(Entry { launch_session_id, launch_id, grant, token, info, session, writer:None, writer_epoch:0, view_owner:None, history, color, quit:Default::default(), resume_claim,delivery:None,exit_frame:None,first_line:None,interrupt:None })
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
            registry::checkpoint(self.db()?,&cp)?;
            if registry::mode()!="smart" {
                crate::upgrade::begin(self.db()?,&id)?;
                crate::upgrade::finish(self.db()?,&id)?;
                return Ok(())
            }
            validate(&cp)?;
            ensure!(!self.entries.contains_key(&id) && !self.entries.values().any(|e|
                e.history.as_ref().is_some_and(|key|key.client==cp.key.client && key.id==cp.key.id)),
                "Duplicate saved conversation");
            crate::upgrade::begin(self.db()?, &id)?;
            let order = cp.info.name.rsplit_once('#').and_then(|(_,v)|v.parse::<u64>().ok());
            let entry = self.spawn_entry(cp.info, Some(cp.key), cp.rows, cp.cols, Some(true))?;
            crate::upgrade::finish(self.db()?, &id)?;
            self.next = self.next.max(order.unwrap_or_default().min(1_000_000));
            self.entries.insert(id.clone(), entry);
            Ok::<_, anyhow::Error>(())
        })();
        if let Err(error) = result {
            eprintln!("Saved conversation could not be restored: {error:#}");
            crate::upgrade::fail(self.db()?, &id)?;
            registry::failure(self.db()?,&id,&error)?;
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
 fn rollback_exit(&mut self,conn:u64,id:&str,target:&str,saved:&str)->Result<Value>{
    let (build,tracked)=self.upgrading.as_ref().context("No upgrade in progress")?;
    ensure!(build==target && tracked.contains(id) && !self.staged.contains(id),"Upgrade reservation changed");
    let e=self.entries.get(id).context("Window unavailable")?;
    ensure!(e.writer==Some(conn) && e.session.exited_cleanly() && e.session.tree_exited(),
        "Original lease or clean process exit not confirmed");
    let key=e.history.as_ref().context("Missing saved conversation")?;
    ensure!(!saved.is_empty() && key.id==saved && key.client.kind()==e.info.kind,"Saved client changed");
    crate::history::verify_saved_identity(key,Path::new(&e.info.cwd))?;
    ensure!(!self.db()?.query_row("SELECT EXISTS(SELECT 1 FROM upgrade_checkpoints WHERE id=?1)
        OR EXISTS(SELECT 1 FROM tasks WHERE status IN ('queued','sent') AND (from_window=?1 OR to_window=?1))",
        [id],|r|r.get::<_,bool>(0))?,"Checkpoint or task pending");
    self.restart_exited(conn,id,false)?;
    // Keep this client out of passive auto-quit until another explicit attempt.
    self.entries.get_mut(id).context("Restart unavailable")?.quit.touched=true;
    Ok(Value::Null)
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
    self.restart_exited(conn,id,validated)
 }
 fn restart_exited(&mut self,conn:u64,id:&str,validated:bool)->Result<Value>{
    if !self.entries.contains_key(id){return self.revive(id,None)}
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
    let color=if info.kind=="shell"{e.color}else{Some(true)};
    let entry=self.spawn_entry(info,history,rows,cols,color)?;
    registry::record(self.db()?,&entry)?;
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
            }else if kind=="shell"{
                e.session.submit_task(format!("{}\r",body.replace("{task_id}",&task)).into_bytes(),None)
            }else{
                crate::adapters::task_prompt(kind,&body,&task).map_err(anyhow::Error::from)
                    .and_then(|prompt|e.session.prompt(kind,&prompt))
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
 "upgrade-identities"=>{let mut map=BTreeMap::new();
 for i in self.roster()?{
 if let Some(k)=self.entries.get(&i.id).and_then(|e|e.history.clone()).or_else(||registry::read(self.db.as_ref()?,&i.id).ok()?.1){map.insert(i.id,k.id);}
 } Ok(json!(map))},
 "staged-windows"=>{self.stage_clean_exits()?;Ok(json!(self.staged))}
 "upgrade-processes"=>{
    let clean=v["clean"]==true;
    let auto=v["tracked_only"]==true;
    let blockers=if clean {self.upgrade_blockers()?}else{BTreeMap::new()};
    let mut map=BTreeMap::new();
    for (id,e) in &self.entries {
        let tracked=self.upgrading.as_ref().is_some_and(|(_,ids)|ids.contains(id));
        let allow=clean && (!auto || tracked) && blockers.get(id)==Some(&UpgradeBlocker::ChildStillRunning)
            && e.delivery.is_none() && e.session.exited_cleanly();
        let notes=e.session.upgrade_processes(allow).unwrap_or_else(|err|vec![err.to_string()]);
        if !notes.is_empty(){map.insert(id,notes);}
    }
    Ok(json!(map))
 }
 "upgrade-blockers"=>Ok(serde_json::to_value(self.upgrade_blockers()?)?),
 "check-target"=>{self.check_target(v["build"].as_str().context("Missing replacement build")?,v["version"].as_str(),conn)?;Ok(Value::Null)}
 "watch-upgrade"=>{self.track_upgrade(v["build"].as_str().context("Missing replacement build")?,v["version"].as_str(),conn)?;Ok(Value::Null)}
 "rollback-exit"=>self.rollback_exit(conn,v["id"].as_str().context("Missing window")?,
    v["build"].as_str().context("Missing target")?,v["saved"].as_str().context("Missing identity")?),
 "upgrade-recovery"=>Ok(json!(crate::upgrade::needs_review(self.db()?, reported_host_build())?)),
 "restart-pi"=>{
    let id=v["id"].as_str().context("Missing window")?;
    if !self.entries.contains_key(id){return self.revive(id,Some(("pi",v["saved"].as_str().context("Missing Pi conversation")?)))}
    let entry=self.entries.get(id).context("Window unavailable")?;
    ensure!(crate::adapters::confirm_resume(&entry.info.kind),"Pi window changed");
    let key=entry.history.as_ref().context("No saved Pi conversation. Open History.")?;
    ensure!(key.client==crate::history::Client::Pi && Some(key.id.as_str())==v["saved"].as_str(),"Pi conversation changed");
    let cwd=Path::new(&entry.info.cwd);
    ensure!(!crate::external::active_history(Path::new(&self.state),cwd,key).unwrap_or(false),"Pi is active in another window");
    crate::history::verify_saved_identity(key,cwd)?;
    self.restart_client(conn,id,true)
 }
 "restart-client"=>{
    let id=v["id"].as_str().context("Missing window")?;
    if v["explicit"]!=true && !self.entries.contains_key(id) {
        ensure!(!registry::needs_launch_review(self.db()?,id)?,
            "Check the original client first. Press R or click Restart to reopen this conversation.");
    }
    self.restart_client(conn,id,false)
 }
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
 let (dst,recorded,same):(String,bool,bool)=self.db()?.query_row(
     "SELECT to_window,COALESCE(status='done' AND mode IN ('legacy','task') AND length(reply_summary)>0,0),
             COALESCE(reply_summary=?2,0) FROM tasks WHERE task_id=?1",
     rusqlite::params![task,msg],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?)))?;
 ensure!(self.entries.get(&dst).is_some_and(|e|Some(e.token.as_str())==v["token"].as_str()),"Reply must come from the target window");
 if recorded {
     ensure!(!same,"Identical reply already recorded. Do not submit again.");
     bail!("A different reply is already recorded. Original kept; check the task in MAID.");
 }
 if let Some(db)=&self.db{self.entries.get_mut(&dst).context("Target window closed")?.commit_delivery_result(db)?;}
 let matching_delivery=self.entries[&dst].delivery.as_ref().is_some_and(|p|p.task==task);
 let n=self.db()?.execute("UPDATE tasks SET reply_summary=?1,status='done',delivery_started=0 WHERE task_id=?2 AND mode!='message' AND (status='sent' OR (status='queued' AND delivery_started=1 AND ?3))",rusqlite::params![msg,task,matching_delivery])?;ensure!(n==1,"Task is not awaiting a reply");
 if let Some((at,_))=self.entries.get_mut(&dst).and_then(|e|e.grant.as_mut()).and_then(|g|g.sent.as_mut()){
     *at=Instant::now();
 }
 Ok(Value::Null)}
 "list"=>{let mut roster=self.roster()?;
 if self.registry_error.is_some(){for row in &mut roster{row.activity="Registry write failed - check disk".into();}}
 Ok(json!(roster))},
 "relink"=>self.relink(v["id"].as_str().context("Missing window")?,serde_json::from_value(v["key"].clone())?),
 "recovery-list"=>self.recovery_list(),
 "retry-failure"=>{
    let id=v["id"].as_str().context("Missing window")?;
    let (info,key)=registry::read(self.db()?,id)?;
    ensure!(!registry::needs_launch_review(self.db()?,id)?,"Check the original client and use Restart individually in MAID.");
    ensure!(key.is_some() && !info.starts_new && !self.entries.contains_key(id)
        && self.db()?.query_row("SELECT problem!='' FROM conversations WHERE id=?",[id],|r|r.get::<_,bool>(0))?,
        "Recovery state changed. Refresh first.");
    let result=self.revive(id,None);
    if let Err(e)=&result {registry::failure(self.db()?,id,e)?;}
    result
 }

 "restore-group"=>self.restore_group(v["root"].as_str()),
 "close"=>{let id=v["id"].as_str().context("Select a conversation")?;
 if let Some(entry)=self.entries.get(id){
 ensure!(entry.writer.is_none()||entry.writer==Some(conn),"Release input in the other window before closing");
 ensure!(!entry.quit.in_progress() || !entry.session.alive(), "Conversation is saving for the upgrade");
 ensure!(!self.staged.contains(id),"Already saved for host upgrade. Finish the switch before removing this window.");}
 let tx=self.db()?.unchecked_transaction()?;
 crate::upgrade::discard_reservation(&tx,id)?;
 tx.execute("DELETE FROM conversations WHERE id=?",[id])?;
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
 if sec {ensure!(!self.roster()?.iter().any(|i|i.secretary&&!i.alive),"Restart the saved secretary or remove it first");if let Some(e)=self.entries.values().find(|e|e.info.secretary&&e.session.alive()){ensure!(e.info.kind==kind && Path::new(&e.info.cwd)==cwd,"A different secretary is already running");return Ok(json!(getinfo(e)));}}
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
 if let Some(key)=&history{
 if let Some(id)=registry::find(self.db()?,key)?{
 let (old,_)=registry::read(self.db()?,&id)?;
 ensure!(Path::new(&old.cwd)==cwd && !old.secretary,"Original window is in a different scope");
 self.revive(&id,Some((key.client.kind(),&key.id)))?;
 return Ok(json!(getinfo(&self.entries[&id])))
 }
 }
 ensure!(self.entries.len()<256,"Session history limit reached");let (r,c)=dims(&v)?;
 self.next+=1;let n=self.next;let id:String=self.db()?.query_row("SELECT 'native-'||lower(hex(randomblob(16)))",[],|r|r.get(0))?;
 let name=format!("{kind} #{n}");let info=Info{id:id.clone(),cwd:cwd.to_string_lossy().into_owned(),kind,name,secretary:sec,alive:true,receive_left:0,policy:Default::default(),activity:String::new(),starts_new:false};
 let entry=self.spawn_entry(info.clone(),history,r,c,v["color"].as_bool())?;
 registry::record(self.db()?,&entry)?;
 if sec{self.db()?.execute("INSERT OR IGNORE INTO imported_pins VALUES('secretary-config','')",[])?;}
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
    ensure!(crate::adapters::pointer(&e.info.kind).selector.is_some() && e.session.alive() && !e.session.submitting(),"Client unavailable");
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
 "input-owner"=>Ok(json!({"mine":e.writer==Some(conn),
    "ticket":e.writer.filter(|&owner|owner!=conn).map(|_|format!("{}:{}",e.launch_id,e.writer_epoch))})),
 "acquire"|"take-input"=>{
    ensure!(!e.quit.in_progress(),"Conversation is saving for the upgrade");
    if op=="take-input" {
        ensure!(e.writer.is_some_and(|owner|owner!=conn) &&
            v["ticket"]==format!("{}:{}",e.launch_id,e.writer_epoch),
            "Input changed. Press Enter to check again.");
    } else {
        ensure!(e.writer.is_none()||e.writer==Some(conn),"Input belongs to another window");
    }
    ensure!(e.session.alive(),"Session has exited");
    if let Some(db)=&self.db{e.commit_delivery_result(db)?;}
    ensure!(!e.session.submitting() && e.delivery.is_none(),"A queued task is submitting. Try typing again shortly.");
    e.writer_epoch+=1;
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
    if b==[3] || b==[4] {
        let _=e.bind_saved_client();
        if let Some(db)=&self.db{registry::record(db,e)?;}
    }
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
    let reviewing = crate::adapters::approval_key(&e.info.kind,&b) &&
        e.grant.as_ref().is_some_and(|g|g.explicit && g.sent.is_some()) &&
        self.db.as_ref().is_some_and(|db|db.query_row(
            "SELECT EXISTS(SELECT 1 FROM tasks WHERE to_window=? AND status='sent')",
            [&e.info.id], |r|r.get::<_,bool>(0)).unwrap_or(false)) &&
        e.session.parser.lock().is_ok_and(|p|target_hint(&e.info.kind,p.screen())==Some("approval_prompt"));
    if !reviewing {e.grant=None;}
    e.quit.touched = true;
    e.session.input(&b)?;
    e.quit.manual_dsh_exit=b==[4] && self.upgrading.is_some() && e.info.kind=="dsh"
        && e.history.is_some() && e.resume_claim.is_some();
    e.interrupt=crate::adapters::interrupts_turn(&e.info.kind,&b).then(Instant::now);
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
pub struct Host{ pipe:Mutex<Option<pipe::Client>>, connected:Arc<AtomicBool>, process_check:bool, pub(crate) durable_stage:bool, pub(crate) version:String, pub(crate) skew:bool, identity_check:bool, target_check:bool, legacy_protocol:bool, upgrade_protocol:bool, pub(crate) view_resize:bool, pub(crate) receipt_review:bool, can_replace:bool }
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
 #[cfg(test)] pub(crate) fn disconnected_fixture()->Self{Self{process_check:false,durable_stage:false,version:String::new(),skew:false,identity_check:false,target_check:false,legacy_protocol:false,upgrade_protocol:false,view_resize:true,receipt_review:true,can_replace:true,pipe:Mutex::new(None),connected:Arc::new(AtomicBool::new(false))}}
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
    let mut host=Self{process_check:false,durable_stage:false,version:String::new(),skew:false,identity_check:false,target_check:false,legacy_protocol:false,upgrade_protocol:false,view_resize:false,receipt_review:false,can_replace:true,pipe:Mutex::new(Some(client)),connected:Arc::new(AtomicBool::new(true))};
    let hello=host.rpc(json!({"op":"hello","protocol":1})).context("Session host handshake failed")?;
    ensure!(hello["service"]=="maid.sessions" && hello["protocol"]==1 && hello["ready"]==true,
        "Incompatible session host; existing conversations were left open");
    host.identity_check=hello["identity_check"]==true;
    host.target_check=hello["target_check"]==true;
    host.process_check=hello["process_check"]==true;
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
        // Stdio::null redirects the child's standard streams, but Windows
        // can also copy the caller's original pipes as unrelated handles.
        // A background host would then keep a script waiting for EOF.
        use std::os::windows::io::AsRawHandle;
        use std::io::IsTerminal;
        use windows_sys::Win32::Foundation::{SetHandleInformation,HANDLE_FLAG_INHERIT};
        for (terminal,handle) in [
            (std::io::stdout().is_terminal(),std::io::stdout().as_raw_handle()),
            (std::io::stderr().is_terminal(),std::io::stderr().as_raw_handle()),
        ] {
            if !terminal && !handle.is_null() {
                // SAFETY: borrowed standard handle; only clear inheritance,
                // never close or redirect the caller's stream.
                unsafe { SetHandleInformation(handle,HANDLE_FLAG_INHERIT,0); }
            }
        }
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
        "input-owner"|"take-input"|"acquire"|"release"|"input"|"paste"|"wheel"|"pointer"=>750,
        "restore-group"=>60000,
        "retry-failure"=>5000,
        "create"|"resume"|"close"|"restart-client"|"rollback-exit"=>5000,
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
                "retry-failure"|"restore-group"|"create"|"resume"|"close"|"restart-client"|"queue"|"dispatch"|"cancel-queued"|"input"|"reply"|"receive-grant"|"receive-stop"|"receive-policy"|"close-receipt-wait"=>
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
 pub(crate) fn rollback_exit(&self,id:&str,saved:&str)->Result<()> {
    self.rpc(json!({"op":"rollback-exit","build":HOST_BUILD,"id":id,"saved":saved}))?;
    Ok(())
 }
 pub(crate) fn upgrade_recovery(&self) -> Result<bool> {
    Ok(self.upgrade_protocol && self.rpc(json!({"op":"upgrade-recovery"}))?==true)
 }
 pub(crate) fn upgrade_processes(&self,clean:bool,tracked_only:bool)->Result<BTreeMap<String,Vec<String>>>{
    if !self.process_check {ensure!(!clean || tracked_only,"Previous host lacks telemetry cleanup");return Ok(BTreeMap::new())}
    Ok(serde_json::from_value(self.rpc(json!({"op":"upgrade-processes","clean":clean,"tracked_only":tracked_only}))?)?)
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
 pub fn create(&self,cwd:&Path,kind:&str,secretary:bool,rows:u16,cols:u16)->Result<Info>{ensure!(!self.skew,SKEW_NOTE);Ok(serde_json::from_value(self.rpc(json!({"op":"create","color":kind!="shell" || std::env::var_os("NO_COLOR").is_none(),"cwd":cwd,"kind":kind,"secretary":secretary,"rows":rows,"cols":cols}))?)?)}
 #[cfg(test)]
 #[cfg(all(test,windows))]
 pub(crate) fn resume_plain_fixture(&self,cwd:&Path,key:&crate::history::Key)->Result<Info>{
    ensure!(!self.skew,SKEW_NOTE);
    Ok(serde_json::from_value(self.rpc(json!({"op":"resume","color":false,"cwd":cwd,"history":key,"rows":24,"cols":80}))?)?)
 }
 pub fn resume(&self,cwd:&Path,key:&crate::history::Key,rows:u16,cols:u16)->Result<Info>{self.resume_selected(cwd,key,rows,cols,false)}
 pub fn resume_selected(&self,cwd:&Path,key:&crate::history::Key,rows:u16,cols:u16,manual_native:bool)->Result<Info>{ensure!(!self.skew,SKEW_NOTE);Ok(serde_json::from_value(self.rpc(json!({"op":"resume","manual_native":manual_native,"color":true,"cwd":cwd,"history":key,"rows":rows,"cols":cols}))?)?)}
 pub fn input_owner(&self,id:&str)->Result<Value>{self.rpc(json!({"op":"input-owner","id":id}))}
 pub fn take_input(&self,id:&str,ticket:&str)->Result<()>{
    self.rpc(json!({"op":"take-input","id":id,"ticket":ticket}))?;
    Ok(())
 }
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
 pub fn relink(&self,id:&str,key:&crate::history::Key)->Result<Info>{Ok(serde_json::from_value(self.rpc(json!({"op":"relink","id":id,"key":key}))?)?)}
 pub fn retry_failure(&self,id:&str)->Result<()>{
    self.rpc(json!({"op":"retry-failure","id":id}))?;Ok(())
 }
 pub fn recovery_list(&self)->Result<Vec<(Info,bool)>>{
    Ok(serde_json::from_value(self.rpc(json!({"op":"recovery-list"}))?)?)
 }
 pub fn restore_group(&self,root:Option<&Path>)->Result<String>{Ok(serde_json::from_value(self.rpc(json!({"op":"restore-group","root":root}))?)?)}
 pub fn restart_client(&self,id:&str)->Result<()>{
    self.rpc(json!({"op":"restart-client","id":id,"explicit":true}))?;Ok(())
 }
 pub fn open_stopped(&self,id:&str)->Result<()>{
    self.rpc(json!({"op":"restart-client","id":id,"explicit":false}))?;Ok(())
 }
 pub fn close(&self,id:&str)->Result<()>{self.rpc(json!({"op":"close","id":id}))?;Ok(())}
 pub fn stop_if_idle(&self)->Result<()>{self.rpc(json!({"op":"stop-if-idle"}))?;Ok(())}
 pub(crate) fn retire_if_safe(&self,state:&Path,rows:&[Info])->Result<bool>{
    if !self.can_replace { return Ok(false) }
    if rows.iter().any(|row|row.alive) || (self.legacy_protocol && legacy_host_has_pending_tasks(state)?){return Ok(false)}
    self.watch_upgrade()?;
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
 registry::init(db)?;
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
 registry::backup_before_import(&db,state).context("Cannot back up workspace before registry migration")?;
 start_task_ledger(&db)?;
 crate::upgrade::init(&db)?;
 registry::interrupted_launches(&db)?;
 let mut hub=Hub{db:Some(db),state:state.to_string_lossy().into_owned(),..Default::default()};
 hub.restore_upgrade(|cp| {
    let cwd = Path::new(&cp.info.cwd);
    crate::history::validate(&cp.key, cwd)?;
    ensure!(!crate::external::active_history(state, cwd, &cp.key)?,
        "Saved conversation is already open in an external window");
    Ok(())
 })?;
 if let Err(err)=registry::migrate(hub.db()?,state){eprintln!("Pin import: {err}");}
 let hub=Arc::new(Mutex::new(hub));
 let clients=Arc::new(Mutex::new((0usize,std::time::Instant::now())));
 let observers=clients.clone();
 let mute=state.join("mute-sounds");
 let worker=hub.clone();thread::spawn(move||{
 let mut persisted=BTreeMap::new();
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
    if let Some(e)=h.entries.values_mut().find(|e|crate::adapters::history_source(&e.info.kind)
        .is_some_and(|source|e.history.is_none() || source.probe_bound()) && e.session.alive()
        && probes.get(&e.info.id).is_none_or(|t|t.elapsed()>=Duration::from_secs(5))) {
        probes.insert(e.info.id.clone(),Instant::now());
        // An unchanged observer does not need a catalog scan under the hub lock.
        let unchanged=e.history.as_ref().is_some_and(|old|crate::adapters::history_source(&e.info.kind)
            .is_some_and(|source|source.observer_matches(&e.session,old)));
        if !unchanged {let _=e.bind_saved_client();}
    }
 }
 if let Err(e)=h.stage_clean_exits(){eprintln!("Saving exited windows: {e}");}
 if let Err(e)=h.advance_upgrade(){eprintln!("Upgrade shutdown: {e}");}
 if let Err(e)=h.pump(){eprintln!("Task queue: {e}");}h.recover_interrupts();
 let mut write_error=None;
 persisted.retain(|id,_|h.entries.contains_key(id));
 if let Some(db)=&h.db{for e in h.entries.values(){
 let stamp=(e.launch_id.clone(),e.info.kind.clone(),e.session.alive(),e.history.as_ref().map(|k|(k.id.clone(),k.log.clone())));
 if persisted.get(&e.info.id)!=Some(&stamp){
 match registry::record(db,e){
 Ok(())=>{persisted.insert(e.info.id.clone(),stamp);}
 Err(err)=>write_error=Some(err.to_string()),
 }
 }
 }}
 h.registry_error=write_error;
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
        let hello=json!({"ok":{"service":"maid.sessions","protocol":1,"ready":true,"client_color":true,"build":reported_build(),"version":reported_version(),"host_build":reported_host_build(),"upgrade_resume":1,"process_check":true,"durable_stage":true,"identity_check":true,"target_check":true,"view_resize":true,"receipt_review":true}});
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
#[path = "../tests/unit/host.rs"]
mod tests;
