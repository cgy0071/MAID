use anyhow::{anyhow, ensure, Context, Result};
use portable_pty::{native_pty_system, Child, CommandBuilder, MasterPty, PtySize};
use std::{
    io::{Read, Write},
    path::Path,
    sync::{mpsc::{self, SyncSender}, Arc, Mutex},
    thread,
};

const HISTORY: usize = 4000;
fn geometry(rows: u16, cols: u16) -> PtySize {
    PtySize { rows: rows.max(1), cols: cols.max(1), pixel_width: 0, pixel_height: 0 }
}

/// Only this process's terminals are managed. No enumeration or attachment to external windows.
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
enum Input {
    Raw(Vec<u8>, PendingManualInput),
    Task { expected:Option<serde_json::Value>, bytes:Vec<u8>, client:Option<String>, pending:PendingSubmit, result:mpsc::Sender<Submission> },
    UpgradeQuit(std::time::Instant, u64),
}
#[derive(Clone,Copy,Debug,PartialEq,Eq)]
pub(crate) enum Submission { ModelChanged, Submitted, BlockedBeforeInput, TransportClosed, ClientPrompt, ScreenUnavailable }

fn write_submission(writer:&mut impl Write,parser:&Mutex<vt100::Parser>,generation:&std::sync::atomic::AtomicU64,
    bytes:&[u8],client:Option<&str>,expected:Option<&serde_json::Value>)->Submission{
    use std::time::{Duration,Instant};
    let check=|kind| match parser.lock(){
        Ok(p) if crate::host::client_blocks_submission(kind, p.screen())=>Some(Submission::ClientPrompt),
        Ok(_)=>None,
        Err(_)=>Some(Submission::ScreenUnavailable),
    };
    // Only the initial check can prove that nothing reached the terminal.
    if client.and_then(check).is_some() { return Submission::BlockedBeforeInput; }
    if let (Some(kind),Some(obs))=(client,expected){
        let Ok(p)=parser.lock() else{return Submission::ScreenUnavailable};
        if crate::host::bridge::gate::observe(kind,p.screen())!=*obs{return Submission::ModelChanged}
    }
    if bytes.contains(&b'\n') && (client.is_none() || !parser.lock().is_ok_and(|p|p.screen().bracketed_paste())){
        return Submission::BlockedBeforeInput;
    }
    if writer.write_all(bytes).and_then(|_|writer.flush()).is_err(){return Submission::TransportClosed}
    if let Some(kind)=client {
        // Burst-aware clients can interpret Enter in the text burst as a pasted
        // newline. Wait off the UI thread, then check for a new modal before Enter.
        let start=Instant::now();
        let mut last=start;
        let mut seen=generation.load(Ordering::Relaxed);
        loop{
            thread::sleep(Duration::from_millis(40));
            let next=generation.load(Ordering::Relaxed);
            if next!=seen{seen=next;last=Instant::now();}
            if let Some(problem)=check(kind){return problem}
            if start.elapsed()>=Duration::from_secs(4) ||
                (start.elapsed()>=Duration::from_millis(1200) && last.elapsed()>=Duration::from_millis(200)){break}
        }
        if let Some(obs)=expected{
            let Ok(p)=parser.lock() else{return Submission::ScreenUnavailable};
            if !crate::host::bridge::gate::matches_after_paste(kind,p.screen(),obs){return Submission::ClientPrompt}
        }
        if writer.write_all(b"\r").and_then(|_|writer.flush()).is_err(){return Submission::TransportClosed}
    }
    Submission::Submitted
}

struct PendingSubmit(Arc<AtomicBool>);
impl Drop for PendingSubmit {
    fn drop(&mut self) { self.0.store(false, Ordering::Release); }
}

#[derive(Default)]
struct ManualInput {
    pending: AtomicUsize,
    next_frame: AtomicU64,
}

struct PendingManualInput(Arc<ManualInput>);
impl Drop for PendingManualInput {
    fn drop(&mut self) { self.0.pending.fetch_sub(1, Ordering::Release); }
}
fn mcp_config() -> Result<String> {
    Ok(serde_json::json!({"mcpServers":{"maid_receipts":{
        "command":std::env::current_exe()?, "args":["--receipt-tool"]
    }}}).to_string())
}
struct AgyConfig(std::path::PathBuf);
impl Drop for AgyConfig {
    fn drop(&mut self) {
        let dir=self.0.join(".agents");
        let _=std::fs::remove_file(dir.join("mcp_config.json"));
        let _=std::fs::remove_dir(dir);
        let _=std::fs::remove_dir(&self.0);
    }
}
impl AgyConfig {
    fn create()->Result<Self>{
        use std::io::Write;
        static NEXT:AtomicU64=AtomicU64::new(0);
        let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
        let root=std::env::temp_dir().join(format!("maid-mcp-{}-{stamp}-{}",std::process::id(),NEXT.fetch_add(1,Ordering::Relaxed)));
        std::fs::create_dir(&root)?;
        let overlay=Self(root);
        let dir=overlay.0.join(".agents");
        std::fs::create_dir(&dir)?;
        std::fs::OpenOptions::new().create_new(true).write(true).open(dir.join("mcp_config.json"))?.write_all(mcp_config()?.as_bytes())?;
        Ok(overlay)
    }
}
#[test]
fn isolated_mcp_config_lifetime()->Result<()>{
    let a=AgyConfig::create()?;
    let b=AgyConfig::create()?;
    let path=a.0.clone();
    assert_ne!(path,b.0);
    let config=std::fs::read_to_string(path.join(".agents/mcp_config.json"))?;
    assert_eq!(config,mcp_config()?);
    assert!(!config.contains("MAID_REPLY"));
    drop(a);
    assert!(!path.exists() && b.0.exists());
    Ok(())
}

struct ReceiptOverlay(std::path::PathBuf);
impl Drop for ReceiptOverlay {
    fn drop(&mut self){
        if self.0.extension().is_some_and(|ext|ext=="mjs") {
            for ext in ["mjs.current","mjs.current.tmp","mjs.starting"] {
                let _=std::fs::remove_file(self.0.with_extension(ext));
            }
        }
        let _=std::fs::remove_file(&self.0);
    }
}
impl ReceiptOverlay {
    fn create(state:&Path,pi:bool)->Result<Self> {
        use std::io::Write;
        static NEXT:std::sync::atomic::AtomicU64=std::sync::atomic::AtomicU64::new(0);
        let seq=NEXT.fetch_add(1,std::sync::atomic::Ordering::Relaxed);
        let stamp=std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos();
        let path=if pi {state.join(format!("pi-session-{}-{stamp}-{seq}.mjs",std::process::id()))}
            else {state.join(format!("dsh-receipts-{}-{stamp}-{seq}.yml",std::process::id()))};
        let mut file=std::fs::OpenOptions::new().write(true).create_new(true).open(&path)?;
        let overlay=Self(path);
        if pi {
            file.write_all(include_bytes!("pi_session.mjs"))?;
            std::fs::File::create_new(overlay.0.with_extension("mjs.starting"))?;
        }
        else {file.write_all(include_bytes!("dsh_receipts.yml"))?;}
        Ok(overlay)
    }
}
pub struct Session {
    pub parser: Arc<Mutex<vt100::Parser>>,
    pub(crate) generation: Arc<std::sync::atomic::AtomicU64>,
    master: Box<dyn MasterPty + Send>,
    child: Mutex<Box<dyn Child + Send + Sync>>,
    tx: SyncSender<Input>,
    submitting: Arc<AtomicBool>,
    manual_input: Arc<ManualInput>,
    _agy: Option<AgyConfig>,
    _receipt_overlay: Option<ReceiptOverlay>,
    #[cfg(windows)]
    job: Option<job::Job>,
}

impl Session {
    pub fn spawn(cwd: &Path, rows: u16, cols: u16) -> Result<Self> {
        Self::spawn_kind(cwd,"shell",rows,cols)
    }
    pub fn spawn_kind(cwd: &Path, kind: &str, rows:u16, cols:u16) -> Result<Self> {
        Self::spawn_bound(cwd,kind,rows,cols,None,&[])
    }
    pub fn spawn_bound(cwd:&Path,kind:&str,rows:u16,cols:u16,color:Option<bool>,vars:&[(&str,&str)])->Result<Self>{
        Self::spawn_with_args(cwd,kind,rows,cols,color,vars,&[])
    }

    pub fn spawn_with_args(cwd:&Path,kind:&str,rows:u16,cols:u16,color:Option<bool>,vars:&[(&str,&str)],args:&[&str])->Result<Self>{
        ensure!(cwd.is_dir(), "Project folder is not available");
        let size = geometry(rows, cols);
        let pair = native_pty_system().openpty(size).context("Open local terminal")?;
        #[cfg(windows)]
        let mut cmd = {
            let root = std::env::var_os("SystemRoot").context("Windows system directory unavailable")?;
            let mut c = CommandBuilder::new(Path::new(&root).join("System32").join("cmd.exe"));
            // Disable AutoRun; no scripts run before the shell is contained in our job.
            c.args(["/d", "/q", "/k", "echo MAID local shell ready."]);
            c
        };
        #[cfg(not(windows))]
        let mut cmd = CommandBuilder::new("/bin/sh");
        #[cfg(test)]
        let fixture = kind=="codex" && std::env::var_os("MAID_TEST_AUTO_QUIT").is_some();
        #[cfg(not(test))]
        let fixture = false;
        use crate::adapters::Launch;
        let launch=crate::adapters::launch(kind);
        if fixture {
            cmd=CommandBuilder::new(std::env::current_exe()?);
            cmd.args(["--exact", "session::quit_fixture", "--nocapture"]);
        } else if !kind.eq_ignore_ascii_case("shell") {
            let (program,script)=launch_spec(kind)?;
            cmd=CommandBuilder::new(program);
            let prefix=launch.prefix(script.is_some(),args);
            if let Some(script)=script {cmd.arg(script);}
            cmd.args(prefix.iter().copied());
        }
        let mut agy_config=None;
        let mut receipt_overlay=None;
        if !fixture && vars.iter().any(|(k,_)|*k=="MAID_REPLY_TOKEN") {
            match launch {
                Launch::AgyDirectory => {
                    let config=AgyConfig::create()?;
                    crate::history::record_agy_overlay(cwd,&config.0)?;
                    cmd.arg("--add-dir");
                    cmd.arg(&config.0);
                    agy_config=Some(config);
                }
                Launch::ClaudeConfig => cmd.arg(format!("--mcp-config={}",mcp_config()?)),
                Launch::DshPatch | Launch::PiExtension => {
                    let state=vars.iter().find(|(k,_)|*k=="MAID_REPLY_STATE").context("Missing host state")?.1;
                    let pi=launch==Launch::PiExtension;
                    let overlay=ReceiptOverlay::create(Path::new(state),pi)?;
                    cmd.arg(if pi {"--extension"}else{"--patch"});
                    cmd.arg(&overlay.0);
                    receipt_overlay=Some(overlay);
                }
                Launch::CodexSettings => {
                    if std::env::var_os("MAID_CODEX_COPY_ON_SELECT").as_deref()==Some(std::ffi::OsStr::new("1")){
                        cmd.args(["-c","tui.copy_on_select=always"]);
                    }
                    let image=serde_json::to_string(&std::env::current_exe()?.to_string_lossy())?;
                    for setting in [format!("mcp_servers.maid_receipts.command={image}"),
                        r#"mcp_servers.maid_receipts.args=["--receipt-tool"]"#.into(),
                        r#"mcp_servers.maid_receipts.env_vars=["MAID_REPLY_STATE","MAID_REPLY_TOKEN"]"#.into()] {
                        cmd.arg("-c");cmd.arg(setting);
                    }
                }
                Launch::Plain | Launch::Tui => {}
            }
        }
        if !fixture { cmd.args(args); }
        match color { Some(true)=>{cmd.env_remove("NO_COLOR");}, Some(false)=>{cmd.env("NO_COLOR","1");}, None=>() }
        for key in ["MAID_REPLY_TOKEN","MAID_REPLY_STATE","MAID_REPLY_EXE"]{cmd.env_remove(key);}
        for &(k,v) in vars{cmd.env(k,v);}
        cmd.cwd(crate::projects::friendly_path(cwd));
        cmd.env("TERM", "xterm-256color");
        cmd.env("COLORTERM", "truecolor");
        let mut reader = pair.master.try_clone_reader()?;
        let mut writer = pair.master.take_writer()?;
        let mut child = pair.slave.spawn_command(cmd).context("Start local shell")?;
        drop(pair.slave);
        #[cfg(windows)]
        let job = match child.as_raw_handle()
            .ok_or_else(|| anyhow!("Child has no process handle"))
            .and_then(job::Job::attach)
        {
            Ok(job) => Some(job),
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(error.context("Could not isolate child; session was stopped"));
            }
        };
        let parser = Arc::new(Mutex::new(vt100::Parser::new(size.rows, size.cols, HISTORY)));
        let state = Arc::clone(&parser);
        let state_for_input = Arc::clone(&parser);
        let generation = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let rev = Arc::clone(&generation);
        let input_generation = Arc::clone(&generation);
        let (tx, rx) = mpsc::sync_channel::<Input>(128);
        // The guard owns the child before we attempt to create fallible threads.
        let session = Self {
            parser, generation, master: pair.master, child: Mutex::new(child), tx, submitting:Arc::new(AtomicBool::new(false)),
            manual_input: Arc::new(ManualInput::default()), _agy:agy_config, _receipt_overlay:receipt_overlay,
            #[cfg(windows)]
            job,
        };
        thread::Builder::new().name("maid-pty-read".into()).spawn(move || {
            let mut buf = [0; 8192];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        if let Ok(mut parser) = state.lock() {
                            parser.process(&buf[..n]);
                            rev.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        } else { break; }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
        })?;
        let encode = crate::adapters::input_encoder(kind, cfg!(windows));
        thread::Builder::new().name("maid-pty-input".into()).spawn(move || {
            while let Ok(chunk) = rx.recv() {
                let bytes=match chunk {
                    Input::Raw(bytes, pending) => {
                        // A stale empty frame cannot authorize dispatch after this input.
                        pending.0.next_frame.store(input_generation.load(Ordering::Acquire).saturating_add(1), Ordering::Release);
                        let bytes = encode(&bytes);
                        let written = writer.write_all(&bytes).and_then(|_| writer.flush());
                        drop(pending);
                        if written.is_err() { break; }
                        continue;
                    },
                    Input::Task{bytes,client,pending,result,expected}=>{
                        let bytes = encode(&bytes);
                        let status=write_submission(&mut writer,&state_for_input,&input_generation,&bytes,client.as_deref(),expected.as_ref());
                        drop(pending);
                        let _=result.send(status);
                        if status==Submission::TransportClosed{break}
                        continue;
                    },
                    Input::UpgradeQuit(until, generation) => {
                        if std::time::Instant::now() >= until ||
                            input_generation.load(Ordering::Acquire) != generation { continue }
                        vec![4] // Native Ctrl+D; no text or submit key.
                    },
                };
                if writer.write_all(&bytes).and_then(|_| writer.flush()).is_err() { break; }
            }
        })?;
        Ok(session)
    }

    pub fn resize(&self, rows: u16, cols: u16) -> Result<()> {
        let size = geometry(rows, cols);
        let mut p = self.parser.lock().map_err(|_| anyhow!("Terminal snapshot unavailable"))?;
        if p.screen().size() != (size.rows, size.cols) {
            self.master.resize(size)?;
            p.set_size(size.rows, size.cols);
        }
        Ok(())
    }

    pub fn input(&self, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() { return Ok(()); }
        self.manual_input.pending.fetch_add(1, Ordering::AcqRel);
        self.enqueue(Input::Raw(bytes.to_vec(), PendingManualInput(self.manual_input.clone())))
    }

    // Call while holding the parser lock so the frame and its generation agree.
    pub fn manual_input_observed(&self) -> bool {
        self.manual_input.pending.load(Ordering::Acquire) == 0
            && self.generation.load(Ordering::Acquire) >= self.manual_input.next_frame.load(Ordering::Acquire)
    }

    pub fn quit_key_before(&self, until: std::time::Instant, generation: u64) -> Result<()> {
        self.enqueue(Input::UpgradeQuit(until, generation))
    }

    pub fn prompt(&self, client:&str,text:&str)->Result<mpsc::Receiver<Submission>> {
        self.checked_prompt(client,text,None)
    }
    pub fn checked_prompt(&self, client:&str,text:&str,expected:Option<serde_json::Value>)->Result<mpsc::Receiver<Submission>> {
        let parser=self.parser.lock().map_err(|_|anyhow!("Terminal state unavailable"))?;
        let bytes=prompt_frame(text, parser.screen().bracketed_paste())?;
        drop(parser);
        self.submit_checked(bytes,Some(client.to_owned()),expected)
    }

    pub fn submit_task(&self, bytes:Vec<u8>, client:Option<String>)->Result<mpsc::Receiver<Submission>> {
        self.submit_checked(bytes,client,None)
    }
    fn submit_checked(&self,bytes:Vec<u8>,client:Option<String>,expected:Option<serde_json::Value>)->Result<mpsc::Receiver<Submission>> {
        ensure!(!self.submitting.swap(true,Ordering::AcqRel),"Task delivery is still submitting");
        let (result,receipt)=mpsc::channel();
        self.enqueue(Input::Task{bytes,client,expected,pending:PendingSubmit(self.submitting.clone()),result})?;
        Ok(receipt)
    }

    pub fn submitting(&self)->bool {self.submitting.load(Ordering::Acquire)}

    fn enqueue(&self, input:Input)->Result<()> {
        if !self.alive() { anyhow::bail!("Session has exited"); }
        self.tx.try_send(input).map_err(|e| match e {
            mpsc::TrySendError::Full(_) => anyhow!("Session input is busy; retry"),
            mpsc::TrySendError::Disconnected(_) => anyhow!("Session input has closed"),
        })
    }

    fn exit_status(&self) -> Option<portable_pty::ExitStatus> {
        self.child.lock().ok().and_then(|mut c| c.try_wait().ok().flatten())
    }

    pub fn exited_cleanly(&self) -> bool { self.exit_status().is_some_and(|status| status.success()) }
    pub fn exit_confirmed(&self) -> bool { self.exit_status().is_some() }
    #[cfg(windows)]
    pub(crate) fn owns_pid(&self, pid:u32)->bool {
        self.job.as_ref().is_some_and(|job|job.contains(pid))
    }
    #[cfg(windows)]
    pub(crate) fn pi_starting(&self)->bool {
        self._receipt_overlay.as_ref().is_some_and(|o|o.0.with_extension("mjs.starting").metadata().and_then(|m|m.modified()).ok()
            .and_then(|t|t.elapsed().ok()).is_some_and(|age|age.as_secs()<5))
    }
    #[cfg(windows)]
    pub(crate) fn pi_identity(&self)->Result<(String,std::path::PathBuf)> {
        use std::io::Read;
        let path=self._receipt_overlay.as_ref().context("Missing Pi observer")?.0.with_extension("mjs.current");
        let mut data=Vec::new();
        std::fs::File::open(path)?.take(65537).read_to_end(&mut data)?;
        ensure!(data.len()<=65536,"Invalid Pi marker");
        #[derive(serde::Deserialize)]
        struct Marker { pid:u32, id:String, file:std::path::PathBuf }
        let m:Marker=serde_json::from_slice(&data)?;
        ensure!(self.owns_pid(m.pid) && m.file.is_absolute(),"Pi session owner changed");
        Ok((m.id,m.file))
    }
    pub(crate) fn upgrade_processes(&self, clean:bool) -> Result<Vec<String>> {
        #[cfg(windows)]
        if let Some(job)=&self.job {
            return job.inspect(self.exit_confirmed(),clean)
        }
        let _=clean;
        Ok(Vec::new())
    }
    pub fn tree_exited(&self) -> bool {
        if !self.exit_confirmed(){return false}
        #[cfg(windows)]
        if let Some(job)=&self.job{return job.is_empty()}
        true
    }

    pub fn alive(&self) -> bool {
        self.child.lock().ok().and_then(|mut c| c.try_wait().ok()).is_some_and(|status| status.is_none())
    }
}

#[cfg(windows)]
#[test]
fn quit_fixture() -> Result<()> {
    if std::env::var_os("MAID_TEST_AUTO_QUIT").is_none() { return Ok(()); }
    crossterm::terminal::enable_raw_mode()?;
    if std::env::var_os("MAID_TEST_COLOR_PROBE").is_some() && std::env::var_os("NO_COLOR").is_none(){
        print!("\x1b[38;2;95;215;135mCOLOR_RESTORED\x1b[0m\r\n");
        std::fs::write(format!("color-{}",std::process::id()),b"color")?;
    }
    let mut out=std::io::stdout();
    if std::env::var_os("MAID_TEST_OVERDRAW").is_some() && std::env::var_os("NO_COLOR").is_some() {
        write!(out,"\x1b[2J\x1b[21;1H\u{203a} Ask Codex to do anything\r\n\r\ncogpt-5.4idefault \u{b7}oD:\\scratch\\project\r\n  \u{2190} for agents \u{b7} ? for shortcuts\x1b[21;3H")?;
    } else {
        write!(out,"\x1b[2J\x1b[H{}\r\n\u{203a} Ask Codex to do anything\x1b[2;3H","\u{2500}".repeat(40))?;
    }
    out.flush()?;
    let mut key=[0];
    std::io::stdin().read_exact(&mut key)?;
    if key==[b'd'] {
        write!(out,"\x1b[2;3Hdraft\x1b[K")?;
        out.flush()?;
        std::io::stdin().read_exact(&mut key)?;
        ensure!(key==[21],"Draft must not receive an exit key");
        write!(out,"\x1b[2;3HAsk Codex to do anything\x1b[2;3H")?;
        out.flush()?;
        std::io::stdin().read_exact(&mut key)?;
    }
    if key==[b'v'] && std::env::var_os("MAID_TEST_INTERRUPT").is_some(){
        let mut rest=[0;8];
        std::io::stdin().read_exact(&mut rest)?;
        ensure!(&rest==b"erified\r","Unexpected delivery");
        write!(out,"\r\nMESSAGE_RECEIVED\r\n")?;
        out.flush()?;
        std::io::stdin().read_exact(&mut key)?;
    }
    ensure!(key == [4] || (key==[3] && std::env::var_os("MAID_TEST_INTERRUPT").is_some()), "A graceful upgrade must send exactly the native quit key");
    #[cfg(windows)]
    if let Some(bin)=std::env::var_os("MAID_TEST_RESIDUAL_BIN"){
        use std::os::windows::process::CommandExt;
        let child=std::process::Command::new(Path::new(&bin).join("vctip.exe"))
            .creation_flags(0x08000004).spawn()?;
        std::fs::write(format!("residual-{}",child.id()),b"created")?;
    }
    crossterm::terminal::disable_raw_mode()?;
    Ok(())
}

// Respect the input mode negotiated by the child; do not include the submit key in the paste.
pub(crate) fn validate_message(text:&str,bracketed:bool)->Result<()>{
    ensure!(!text.chars().any(|c|c.is_control() && c!='\n'),"Invalid control character");
    ensure!(bracketed || !text.contains('\n'),"Multiline paste unavailable. Nothing sent. Wait for the client or use one line.");
    Ok(())
}
pub(crate) fn prompt_frame(text:&str, bracketed:bool)->Result<Vec<u8>> {
    validate_message(text,bracketed)?;
    if bracketed { Ok(format!("\x1b[200~{text}\x1b[201~").into_bytes()) }
    else { Ok(text.as_bytes().to_vec()) }
}

#[test]
fn multiline_paste_never_sends_raw_enter(){
    assert_eq!(prompt_frame("a\n\n  b\n",true).unwrap(),b"\x1b[200~a\n\n  b\n\x1b[201~");
    for bad in ["a\rb","a\x1b[201~\nb","a\x03b"] {assert!(prompt_frame(bad,true).is_err());}
    assert!(prompt_frame("a\nb",false).is_err());
    let mut out=Vec::new();
    let parser=Mutex::new(vt100::Parser::new(4,20,0));
    let bytes=prompt_frame("a\nb",true).unwrap();
    assert_eq!(write_submission(&mut out,&parser,&AtomicU64::new(0),&bytes,Some("codex"),None),Submission::BlockedBeforeInput);
    assert!(out.is_empty());
}
#[test]
fn task_input_respects_client_paste_mode() {
    let mut vt=vt100::Parser::new(4,20,0);
    for (mode, expected) in [(b"\x1b[?2004h".as_slice(), b"\x1b[200~hello\x1b[201~".as_slice()),
                             (b"\x1b[?2004l".as_slice(), b"hello".as_slice())] {
        vt.process(mode);
        assert_eq!(prompt_frame("hello",vt.screen().bracketed_paste()).unwrap(),expected);
    }
    assert!(prompt_frame("test\x1b[201~",true).is_err());
}

pub use crate::adapters::CLIENTS;
fn launch_spec(kind:&str)->Result<(std::path::PathBuf,Option<std::path::PathBuf>)>{
    let entry=executable(kind)?;
    if entry.extension().is_some_and(|e|e=="js" || e=="mjs" || e=="cjs"){
        let paths=std::env::var_os("PATH").unwrap_or_default();
        let node=std::env::split_paths(&paths).filter(|p|p.is_absolute()).map(|p|p.join("node.exe")).find(|p|p.is_file()).context("Node.js is required for this client")?;
        Ok((node,Some(entry)))
    }else{Ok((entry,None))}
}
pub fn available(kind:&str)->bool{kind=="shell" || launch_spec(kind).is_ok()}
// Read the installed package declaration; do not evaluate shell wrappers.
fn package_entry(dir:&Path, kind:&str)->Option<std::path::PathBuf>{
    let package=crate::adapters::find(kind)?.package?;
    let root=dir.join("node_modules").join(package).canonicalize().ok()?;
    let meta:serde_json::Value=serde_json::from_slice(&std::fs::read(root.join("package.json")).ok()?).ok()?;
    let bin=&meta["bin"];let rel=bin.get(kind).and_then(|v|v.as_str()).or_else(||bin.as_str())?;
    let dest=root.join(rel).canonicalize().ok()?;
    (dest.starts_with(&root) && dest.is_file() && dest.extension().is_some_and(|e|e=="js"||e=="mjs"||e=="cjs"||e=="exe")).then_some(dest)
}
#[cfg(test)] #[test]fn package_entry_cannot_leave_installation(){
 let t=std::env::temp_dir().join(format!("maid-package-test-{}",std::process::id()));let r=t.join("node_modules/openclaw");std::fs::create_dir_all(&r).unwrap();
 std::fs::write(r.join("entry.mjs"),"").unwrap();std::fs::write(r.join("package.json"),r#"{"bin":{"openclaw":"entry.mjs"}}"#).unwrap();assert!(package_entry(&t,"openclaw").is_some());
 std::fs::write(t.join("other.js"),"").unwrap();std::fs::write(r.join("package.json"),r#"{"bin":{"openclaw":"../../other.js"}}"#).unwrap();assert!(package_entry(&t,"openclaw").is_none());std::fs::remove_dir_all(t).unwrap();
}
fn installed_entry(dir: &Path, kind: &str, filename: &str) -> Option<std::path::PathBuf> {
    let native = dir.join(filename);
    if native.is_file() { return Some(native); }
    if !cfg!(windows) { return None; }
    package_entry(dir, kind).or_else(|| {
        let fallback = dir.join(crate::adapters::find(kind)?.windows_entry?);
        fallback.is_file().then_some(fallback)
    })
}

#[cfg(all(test, windows))]
#[test]
fn windows_launch_prefers_native_and_ignores_unrelated_wrappers() {
    let dir = std::env::temp_dir().join(format!("maid-entry-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let launcher = dir.join("pi-launcher.js");
    let native = dir.join("pi.exe");
    std::fs::write(dir.join("pi.cmd"), "").unwrap();
    assert_eq!(installed_entry(&dir, "pi", "pi.exe"), None);
    std::fs::write(&launcher, "").unwrap();
    assert_eq!(installed_entry(&dir, "pi", "pi.exe"), Some(launcher));
    assert_eq!(installed_entry(&dir, "codex", "codex.exe"), None);
    std::fs::write(&native, "").unwrap();
    assert_eq!(installed_entry(&dir, "pi", "pi.exe"), Some(native));
    std::fs::remove_dir_all(dir).unwrap();
}

pub fn executable(kind: &str) -> Result<std::path::PathBuf> {
    let k = kind.to_ascii_lowercase();
    ensure!(CLIENTS.contains(&k.as_str()) && k!="shell", "Unsupported client");
    let filename = if cfg!(windows) {format!("{k}.exe")} else {k.clone()};
    let home = std::env::var_os("USERPROFILE").map(std::path::PathBuf::from);
    let mut dirs = Vec::new();
    if let Some(h) = home { dirs.push(h.join(".local/bin")); dirs.push(h.join("AppData/Local/agy/bin")); }
    if let Some(path) = std::env::var_os("PATH") { dirs.extend(std::env::split_paths(&path)); }
    for dir in dirs.into_iter().filter(|p|p.is_absolute()) {
        if let Some(entry) = installed_entry(&dir, &k, &filename) { return Ok(entry); }
    }
    anyhow::bail!("Native {k} executable not installed")
}

impl Drop for Session {
    fn drop(&mut self) {
        // The Windows job closes descendants even if the shell already exited.
        #[cfg(windows)]
        drop(self.job.take());
        if let Ok(c) = self.child.get_mut() {
            if matches!(c.try_wait(), Ok(None)) { let _ = c.kill(); }
            let _ = c.wait();
        }
    }
}

#[cfg(windows)]
pub(crate) mod job {
    mod inspection;
    use anyhow::{ensure, Context, Result};
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};
    use winapi::um::{jobapi2::{AssignProcessToJobObject, CreateJobObjectW, QueryInformationJobObject, SetInformationJobObject},
        winnt::{JobObjectBasicAccountingInformation, JobObjectExtendedLimitInformation, JOBOBJECT_BASIC_ACCOUNTING_INFORMATION,
                JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE}};

    pub(crate) struct Job(OwnedHandle);
    impl Job {
        pub(super) fn contains(&self, pid:u32)->bool {
            use winapi::um::{jobapi::IsProcessInJob,processthreadsapi::OpenProcess,winnt::PROCESS_QUERY_LIMITED_INFORMATION};
            unsafe {
                let raw=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION,0,pid);
                if raw.is_null(){return false}
                let process=OwnedHandle::from_raw_handle(raw.cast());
                let mut inside=0;
                IsProcessInJob(process.as_raw_handle().cast(),self.0.as_raw_handle().cast(),&mut inside)!=0 && inside!=0
            }
        }
        pub(super) fn is_empty(&self) -> bool {
            unsafe {
                let mut info: JOBOBJECT_BASIC_ACCOUNTING_INFORMATION=std::mem::zeroed();
                QueryInformationJobObject(self.0.as_raw_handle().cast(),JobObjectBasicAccountingInformation,
                    (&mut info as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                    std::mem::size_of_val(&info) as u32,std::ptr::null_mut())!=0 && info.ActiveProcesses==0
            }
        }
        pub(crate) fn attach(process: RawHandle) -> Result<Self> {
            Self::with_flags(process, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE)
        }
        pub(crate) fn frontend(child: &std::process::Child) -> Result<Self> {
            // A replacement host started by the UI must outlive its launcher.
            Self::with_flags(child.as_raw_handle(), JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE |
                winapi::um::winnt::JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK)
        }
        fn with_flags(process: RawHandle, flags: u32) -> Result<Self> {
            ensure!(!process.is_null(), "Invalid child process handle");
            // All input handles are live, owned handles, not discovered or recycled PIDs.
            unsafe {
                let raw = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
                if raw.is_null() { return Err(std::io::Error::last_os_error()).context("Create process job"); }
                let job = OwnedHandle::from_raw_handle(raw.cast());
                let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
                limits.BasicLimitInformation.LimitFlags = flags;
                if SetInformationJobObject(job.as_raw_handle().cast(), JobObjectExtendedLimitInformation,
                        (&mut limits as *mut JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                        std::mem::size_of_val(&limits) as u32) == 0 {
                    return Err(std::io::Error::last_os_error()).context("Configure process job");
                }
                if AssignProcessToJobObject(job.as_raw_handle().cast(), process.cast()) == 0 {
                    return Err(std::io::Error::last_os_error()).context("Bind process job");
                }
                Ok(Self(job))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};
    #[test]
    fn model_changed_before_input_writes_zero_bytes(){
        let parser=Mutex::new(vt100::Parser::new(8,90,0));
        let mut bytes=Vec::new();
        let observed=serde_json::json!({"model":"gpt-test","reasoning":"high","model_source":"live_footer"});
        assert_eq!(write_submission(&mut bytes,&parser,&AtomicU64::new(0),b"test",Some("codex"),Some(&observed)),Submission::ModelChanged);
        assert!(bytes.is_empty());
    }
    #[test]
    fn codex_narrow_collapsed_paste_only_submits_the_pinned_model(){
        struct Draft<'a>{screen:&'a Mutex<vt100::Parser>, frame:String, sent:Vec<u8>}
        impl Write for Draft<'_>{
            fn write(&mut self,b:&[u8])->std::io::Result<usize>{
                self.sent.extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self)->std::io::Result<()>{
                self.screen.lock().unwrap().process(self.frame.as_bytes());
                Ok(())
            }
        }
        let bytes=vec![b'x';1813];
        for (model,effort,allowed) in [("gpt-test","medium",true),("gpt-other","medium",false),("gpt-test","high",false)]{
            let mut p=vt100::Parser::new(24,84,0);
            p.process("› Ask Codex to do anything\r\n  gpt-test medium · project".as_bytes());
            let pin=crate::host::bridge::gate::observe("codex",p.screen());
            assert_eq!(pin["model"],"gpt-test");
            let screen=Mutex::new(p);
            let frame=format!("\x1b[2J\x1b[H› [Pasted Content 1813 chars]\r\n  {model} {effort} · E:\\project\\\r\n  work\\review · test\r\n  history… · 5h 76% left · weekly 89% left\r\n  esc latest                   ⚠ 5 warnings · f2 to view");
            let mut draft=Draft{screen:&screen,frame,sent:vec![]};
            let result=write_submission(&mut draft,&screen,&AtomicU64::new(0),&bytes,Some("codex"),Some(&pin));
            assert_eq!(result,if allowed{Submission::Submitted}else{Submission::ClientPrompt});
            assert_eq!(draft.sent.strip_prefix(bytes.as_slice()).unwrap(),if allowed{&b"\r"[..]}else{b""});
        }
    }
    #[test]
    fn pinned_model_rechecked_after_draft_redraw(){
        struct Echo<'a>{parser:&'a Mutex<vt100::Parser>, data:Vec<u8>, footer:&'a str}
        impl Write for Echo<'_>{
            fn write(&mut self,b:&[u8])->std::io::Result<usize>{
                self.data.extend_from_slice(b);
                Ok(b.len())
            }
            fn flush(&mut self)->std::io::Result<()>{
                let frame=format!("\x1b[2J\x1b[H› AWO task\r\n  {}","text\r\n".repeat(10)+self.footer);
                self.parser.lock().unwrap().process(frame.as_bytes());
                Ok(())
            }
        }
        let footer="gpt-test medium · 90% left";
        for (after,expected) in [(footer,Submission::Submitted),("gpt-test high · 90% left",Submission::ClientPrompt),("",Submission::ClientPrompt)]{
            let mut p=vt100::Parser::new(24,100,0);
            p.process(format!("› Ask Codex to do anything\r\n{footer}").as_bytes());
            let pin=crate::host::bridge::gate::observe("codex",p.screen());
            assert_eq!(pin["model"],"gpt-test");
            let parser=Mutex::new(p);
            let mut echo=Echo{parser:&parser,data:vec![],footer:after};
            assert_eq!(write_submission(&mut echo,&parser,&AtomicU64::new(0),b"AWO task",Some("codex"),Some(&pin)),expected);
            assert_eq!(echo.data,if after==footer{&b"AWO task\r"[..]}else{b"AWO task"});
        }
    }
    #[test]
    fn a_prompt_appearing_during_paste_never_receives_enter(){
        for (client,menu) in [
            ("codex","Update available!\r\n1. Update now\r\n2. Skip"),
            ("agy","Do you trust the contents of this project?\r\nYes, I trust this folder"),
            ("agy","Error: Eligibility check failed\r\n>\r\n? for shortcuts"),
        ]{
            struct OpensMenu<'a>{bytes:Vec<u8>,parser:&'a Mutex<vt100::Parser>,menu:&'a str}
            impl Write for OpensMenu<'_>{
                fn write(&mut self,bytes:&[u8])->std::io::Result<usize>{self.bytes.extend_from_slice(bytes);Ok(bytes.len())}
                fn flush(&mut self)->std::io::Result<()>{self.parser.lock().unwrap().process(self.menu.as_bytes());Ok(())}
            }
            let parser=Mutex::new(vt100::Parser::new(8,80,0));
            let generation=std::sync::atomic::AtomicU64::new(0);
            let mut writer=OpensMenu{bytes:vec![],parser:&parser,menu};
            assert_eq!(write_submission(&mut writer,&parser,&generation,b"synthetic text",Some(client),None),Submission::ClientPrompt);
            assert_eq!(writer.bytes,b"synthetic text");
            writer.bytes.clear();
            assert_eq!(write_submission(&mut writer,&parser,&generation,b"never type into the menu",Some(client),None),Submission::BlockedBeforeInput);
            assert!(writer.bytes.is_empty());
        }
    }
    #[cfg(windows)]
    #[test]
    fn cmd_reports_project_cwd_without_unc_warning() {
        let dir = std::env::temp_dir().join(format!("MAID cwd test {}",std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let extended = dir.canonicalize().unwrap();
        let expected = crate::projects::friendly_path(&extended);
        let s = Session::spawn(&extended, 50, 240).unwrap();
        s.input(b"cd\r").unwrap();
        let end = Instant::now() + Duration::from_secs(6);
        loop {
            let out = s.parser.lock().unwrap().screen().contents();
            assert!(!out.to_ascii_uppercase().contains("UNC"), "Unexpected startup warning: {out}");
            if out.lines().any(|l|l.trim().eq_ignore_ascii_case(&expected.to_string_lossy())) {break;}
            assert!(Instant::now()<end,"Actual CMD output: {out}");
            thread::sleep(Duration::from_millis(30));
        }
        drop(s);
        for _ in 0..100 { if std::fs::remove_dir(&dir).is_ok() { return; } thread::sleep(Duration::from_millis(20)); } assert!(!dir.exists());
    }
    #[test]
    fn local_pty_input_output_resize_exit() {
        let s = Session::spawn(&std::env::temp_dir(), 12, 70).unwrap();
        s.resize(18, 61).unwrap();
        assert_eq!(s.parser.lock().unwrap().screen().size(), (18, 61));
        #[cfg(windows)]
        let cmd = b"echo MAID-MARK-%NUMBER_OF_PROCESSORS%\r".as_slice();
        #[cfg(not(windows))]
        let cmd = b"echo MAID-MARK-1\n".as_slice();
        s.input(cmd).unwrap();
        let timeout = Instant::now() + Duration::from_secs(10);
        loop {
            let text = s.parser.lock().unwrap().screen().contents();
            if text.lines().any(|line| line.trim().strip_prefix("MAID-MARK-")
                    .is_some_and(|suffix| suffix.parse::<u32>().is_ok())) { break; }
            assert!(Instant::now() < timeout, "Shell did not execute the marker command: {text}");
            thread::sleep(Duration::from_millis(20));
        }
        s.input(if cfg!(windows) { b"exit\r" } else { b"exit\n" }).unwrap();
        let timeout = Instant::now() + Duration::from_secs(5);
        while s.alive() {
            assert!(Instant::now() < timeout, "Shell did not exit");
            thread::sleep(Duration::from_millis(20));
        }
        assert!(s.input(b"x").is_err());
    }
    #[cfg(windows)]
    #[test]
    fn closing_session_stops_its_descendant() {
        use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
        use winapi::um::{processthreadsapi::OpenProcess, synchapi::WaitForSingleObject,
                        winbase::WAIT_OBJECT_0};
        let s = Session::spawn(&std::env::temp_dir(), 18, 80).unwrap();
        s.input(b"%SystemRoot%\\System32\\WindowsPowerShell\\v1.0\\powershell.exe -NoProfile -NonInteractive -Command \"Write-Output ('MAID-CHILD-' + $PID); Start-Sleep -Seconds 20\"\r").unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        let id = loop {
            let t = s.parser.lock().unwrap().screen().contents();
            if let Some(id) = t.lines().find_map(|l| l.trim().strip_prefix("MAID-CHILD-")?.parse::<u32>().ok()) {
                break id;
            }
            assert!(Instant::now() < deadline, "No child marker: {t}");
            thread::sleep(Duration::from_millis(10));
        };
        // Hold this specific process object across session shutdown, avoiding PID reuse.
        let raw = unsafe { OpenProcess(0x0010_0000, 0, id) }; // SYNCHRONIZE only
        assert!(!raw.is_null());
        let process = unsafe { OwnedHandle::from_raw_handle(raw.cast()) };
        drop(s);
        assert_eq!(unsafe { WaitForSingleObject(process.as_raw_handle().cast(), 3000) }, WAIT_OBJECT_0);
    }

}

#[cfg(windows)]
#[test]
#[ignore = "real Pi 1.6 isolated local history; no model calls"]
fn live_pi_identity_switch() -> Result<()> {
    let root=std::path::PathBuf::from(std::env::var("MAID_PI_TEST_ROOT")?);
    ensure!(root.is_absolute() && root.starts_with(std::env::temp_dir()) && !root.exists(),"Need fresh isolated root");
    // discover_pi reads the host environment, not the child PTY overrides.
    // Run the host side in a private process so sibling tests keep their roots.
    if std::env::var_os("PI_CODING_AGENT_SESSION_DIR").as_deref() != Some(root.as_os_str()) {
        let status = std::process::Command::new(std::env::current_exe()?)
            .args(["--exact", "session::live_pi_identity_switch", "--ignored", "--nocapture"])
            .env("PI_CODING_AGENT_SESSION_DIR", &root)
            .status()?;
        ensure!(status.success(), "Isolated Pi identity check failed");
        return Ok(());
    }
    std::fs::create_dir(&root)?;
    let dir=root.to_str().unwrap();
    let agent=root.join("agent");
    let id="10000000-0000-4000-8000-000000000001";
    let log=root.join(format!("test_{id}.jsonl"));
    let header=serde_json::json!({"type":"session","version":3,"id":id,"cwd":dir,"timestamp":"2026-12-18T00:00:00Z"});
    std::fs::write(&log,format!("{header}\n"))?;
    let s=Session::spawn_with_args(&root,"pi",32,120,Some(true),
        &[("PI_CODING_AGENT_DIR",agent.to_str().unwrap()),("PI_CODING_AGENT_SESSION_DIR",dir),("PI_OFFLINE","1"),
          ("MAID_REPLY_STATE",dir),("MAID_REPLY_TOKEN","offline-fixture")],
        &["-ne","--no-skills","--no-themes","--no-prompt-templates","--session",log.to_str().unwrap()])?;
    let wait=|test:&dyn Fn()->bool|->Result<()> {
        for _ in 0..120 {
            if test(){return Ok(())}
            thread::sleep(std::time::Duration::from_millis(75));
        }
        anyhow::bail!("Timed out waiting for isolated Pi: {} / {:?}",s.parser.lock().unwrap().screen().contents().chars().take(230).collect::<String>(),s.pi_identity().map(|v|v.0))
    };
    let trust=||s.parser.lock().unwrap().screen().contents().contains("Trust (this session only)");
    wait(&||trust() || s.pi_identity().is_ok())?;
    if trust(){
        s.input(b"\x1b[B")?;
        thread::sleep(std::time::Duration::from_millis(200));
        s.input(b"\r")?;
    }
    wait(&||s.pi_identity().is_ok_and(|v|v.0==id && v.1==log))?;
    assert_eq!(crate::history::discover_pi(&root,&s)?.id,id);
    wait(&||s.parser.lock().unwrap().screen().contents().contains("/ commands"))?;
    thread::sleep(std::time::Duration::from_millis(400));
    s.input(b"/new")?;
    thread::sleep(std::time::Duration::from_millis(400));
    s.input(b"\r")?;
    wait(&||s.pi_identity().is_ok_and(|v|v.0!=id))?;
    assert!(crate::history::discover_pi(&root,&s).is_err(),"unsaved chat must not inherit old ID");
    s.input(b"\x04")?;
    wait(&||s.tree_exited())?;
    drop(s);
    assert!(!std::fs::read_dir(&root)?.flatten().any(|e|e.file_name().to_string_lossy().starts_with("pi-session-")));
    Ok(())
}

#[cfg(windows)]
#[test]
#[ignore = "isolated trusted AGY directory; only edits a temporary draft"]
fn live_agy_draft_model() -> Result<()> {
    use crate::host::bridge::gate;
    let dir=std::env::var("MAID_AGY_TEST_DIR")?;
    let s=Session::spawn_with_args(Path::new(&dir),"agy",36,180,Some(true),&[],&["--sandbox","--model","gemini-4-neon-medium"])?;
    let deadline=std::time::Instant::now()+std::time::Duration::from_secs(18);
    let pin=loop {
        let obs=gate::observe("agy",s.parser.lock().unwrap().screen());
        if obs["model"]=="Gemini 4 Neon" && obs["reasoning"]=="medium"{break obs}
        if std::time::Instant::now()>=deadline{anyhow::bail!("No matching AGY footer")}
        thread::sleep(std::time::Duration::from_millis(100));
    };
    let text="MAID isolated draft verification ".repeat(16);
    s.input(&prompt_frame(&text,true)?)?;
    thread::sleep(std::time::Duration::from_millis(1500));
    let p=s.parser.lock().unwrap();
    let screen=p.screen();
    assert!(screen.contents().contains("draft verification"));
    assert!(gate::observe("agy",screen)["model"].is_null());
    assert!(gate::matches_after_paste("agy",screen,&pin));
    Ok(())
}

#[cfg(windows)]
#[test]
#[ignore = "requires an isolated trusted AGY project and installed client"]
fn live_agy_quotes() -> Result<()> {
    let dir=std::env::var("MAID_AGY_TEST_DIR")?;
    let s=Session::spawn_with_args(Path::new(&dir),"agy",35,110,Some(true),&[],&["--sandbox"])?;
    let wait=|text:&str|->Result<()>{
        for _ in 0..120 {
            if s.parser.lock().unwrap().screen().contents().contains(text){return Ok(())}
            thread::sleep(std::time::Duration::from_millis(100));
        }
        Err(anyhow!("Expected AGY editor text missing"))
    };
    wait("shortcuts")?;
    for c in "A\u{201c}\u{4e2d}\u{201d}B".chars(){
        s.input(c.to_string().as_bytes())?;
        thread::sleep(std::time::Duration::from_millis(80));
    }
    wait("A\u{201c}\u{4e2d}\u{201d}B")?;
    s.input("\x1b[200~C\u{2018}\u{6587}\u{2019}D\x1b[201~".as_bytes())?;
    wait("C\u{2018}\u{6587}\u{2019}D")
}
