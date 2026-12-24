//! Shared launch, history and delivery policy. Discovery never starts a client.
mod agy;
mod claude;
mod codex;
mod dsh;
pub(crate) mod exit;
mod grok;
mod pi;

// Read-only observations, visible rows in display order. Adapters cannot submit input.
type Blocker = fn(&[String]) -> Option<DeliveryIssue>;

// Both modes block submission. Only Reset requires a fresh user grant.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GrantEffect { Hold, Reset }

macro_rules! issues {
    ($($case:ident => ($code:literal, $effect:ident, $activity:literal, $help:expr)),+ $(,)?) => {
        pub(super) enum DeliveryIssue { $($case),+ }
        impl DeliveryIssue {
            pub fn code(self) -> &'static str {
                match self { $(Self::$case => $code),+ }
            }
        }
        pub fn grant_effect(code: &str) -> Option<GrantEffect> {
            match code { $($code => Some(GrantEffect::$effect),)+ _ => None }
        }
        pub fn issue_activity(code: &str) -> &'static str {
            match code { $($code => $activity,)+ _ => "Error" }
        }
        pub fn delivery_help(code: &str) -> Option<&'static str> {
            match code { $($code => Some($help),)+ _ => None }
        }
    };
}

issues! {
    GrokSignIn => ("grok_sign_in", Reset, "Needs input", "Finish Grok sign-in in the target window, then check Receiving."),
    Trust => ("project_trust", Reset, "Needs input", "Review project trust in the target window, then allow the task."),
    Update => ("update_available", Reset, "Needs input", "Choose Skip in the Codex update menu, then allow the task."),
    Occupied => ("codex_occupied", Reset, "Occupied", crate::occupied::GUIDE),
    Approval => ("approval_prompt", Hold, "Approval", "Review the approval in the target window."),
    Eligibility => ("agy_eligibility_failed", Hold, "Error", "Check the AGY account and network."),
    Theme => ("agy_theme_setup", Hold, "Needs input", "Choose a color scheme in AGY."),
    Consent => ("agy_data_consent", Hold, "Needs input", "Review the data consent prompt in AGY."),
    NoModels => ("pi_no_models", Reset, "Error", "Pi has no models. Check /login before allowing delivery."),
    MissingModel => ("model_error", Reset, "Error", "Pi reports model_not_found. Choose an available model with /model before allowing delivery."),
    Setup => ("dsh_setup", Reset, "Needs input", "Finish DSH provider setup with /provider or /auth before allowing delivery."),
    MissingProvider => ("dsh_provider", Reset, "Error", "Finish DSH provider setup with /provider or /auth before allowing delivery."),
    Starting => ("dsh_startup", Reset, "Needs input", "Wait for DSH to finish starting before allowing delivery."),
}

// Keep diagnostics separate from grant policy: they describe a sent task,
// but do not by themselves invalidate a user's receiving grant.
pub fn prompt_hint(kind: &str, rows: &[String]) -> Option<&'static str> {
    delivery_blocker(kind, rows).or_else(|| {
        let (needle, code) = match kind {
            "opencode" => ("unknown certificate verification error", "provider_certificate"),
            "dsh" => ("no maid window credential in this tool shell", "missing_receipt_credential"),
            _ => return None,
        };
        recent(rows).iter().any(|s| s.to_ascii_lowercase().contains(needle)).then_some(code)
    })
}

pub fn delivery_notice(status: &str, code: &str, dst: &str) -> Option<String> {
    let prefix = match status {
        "queued" => "Queued",
        "sent" => "No receipt",
        _ => return None,
    };
    let help = match code {
        "provider_certificate" => "Check certificate verification error.",
        "missing_receipt_credential" => "Receipt authentication failed.",
        "agy_eligibility_failed" => return Some(format!(
            "{prefix}: AGY eligibility check failed. Open {dst} and check its connection or sign-in.")),
        "approval_prompt" if status == "sent" => return Some(format!(
            "Sent. Open {dst} to review the approval request. No need to resend.")),
        "project_trust" if status == "sent" => "Review the folder trust prompt.",
        "update_available" if status == "sent" => "Check the Codex update menu.",
        "pi_no_models" if status == "sent" => "Pi has no models. Check /login.",
        "model_error" if status == "sent" => "Pi reports model_not_found. Check /model.",
        "dsh_setup" | "dsh_provider" if status == "sent" => "Check DSH setup with /provider or /auth.",
        "dsh_startup" if status == "sent" => "Wait for DSH to finish starting.",
        _ => delivery_help(code)?,
    };
    Some(format!("{prefix}: {help} ({dst})"))
}

fn clean_menu_row(row: &str) -> &str {
    row.trim().trim_start_matches(['>', '\u{203a}', '\u{276f}', '\u{25b8}', '\u{2728}', '\u{fe0f}', ' ']).trim_start()
}

fn recent(rows: &[String]) -> &[String] {
    &rows[rows.len().saturating_sub(20)..]
}

fn menu_rows(rows: &[String], idle: fn(&str) -> bool) -> Vec<String> {
    let rows = &rows[rows.len().saturating_sub(8)..];
    let start = rows.iter().rposition(|row| idle(row)).map_or(0, |i| i + 1);
    rows[start..].iter().map(|row| clean_menu_row(row).to_ascii_lowercase()).collect()
}

fn ordered(rows: &[String], heading: &str, choice: &str) -> bool {
    rows.iter().rposition(|row| row == heading)
        .is_some_and(|i| rows[i + 1..].iter().any(|row| row == choice))
}

type InputEncoder = fn(&[u8]) -> std::borrow::Cow<'_, [u8]>;

pub fn input_encoder(kind: &str, windows: bool) -> InputEncoder {
    if windows {
        if let Some(encode) = find(kind).and_then(|a| a.windows_input) {
            return encode;
        }
    }
    |bytes| bytes.into()
}

pub fn idle_composer(kind: &str, row: &str) -> bool {
    find(kind).and_then(|a| a.idle).is_some_and(|(_, idle)| idle(row))
}

// Older prompt rows can remain visible above a new draft after a redraw.
pub fn latest_composer_empty(kind: &str, rows: &[String]) -> bool {
    let Some((marker, idle)) = find(kind).and_then(|a| a.idle) else { return false };
    rows.iter().rev().find(|row| row.trim_start().starts_with(marker))
        .is_some_and(|row| idle(row))
}

pub fn prompt_limit(kind: &str) -> usize {
    find(kind).and_then(|a| a.prompt_limit).unwrap_or(20)
}

pub fn delivery_blocker(kind: &str, rows: &[String]) -> Option<&'static str> {
    (find(kind)?.blocker?)(rows).map(DeliveryIssue::code)
}

pub fn has_blocker_probe(kind: &str) -> bool {
    find(kind).is_some_and(|adapter| adapter.blocker.is_some())
}

// Native history support alone does not imply safe automated shutdown.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Handoff { None, ManualResume, VerifiedExit, ManualExit, Managed }

impl Handoff {
    pub fn tracks_exit(self) -> bool {
        matches!(self, Self::Managed | Self::ManualExit)
    }

    fn label(self) -> &'static str {
        match self {
            Self::None => "exit manually",
            Self::ManualResume => "manual exit + resume",
            Self::VerifiedExit => "manual exit; verify ID",
            Self::ManualExit => "manual exit; reopen",
            Self::Managed => "when idle",
        }
    }
}

pub fn handoff(kind: &str) -> Handoff {
    find(kind).map_or(Handoff::None, |a| a.handoff)
}

pub fn confirm_resume(kind: &str) -> bool {
    let client = kind.strip_prefix("recovery-resume-").unwrap_or(kind);
    matches!(handoff(client), Handoff::ManualResume)
}

pub fn batch_resume(kind: &str) -> bool {
    find(kind).is_some_and(|a| a.resume.is_some() && !matches!(a.handoff, Handoff::ManualResume))
}

type Activity = fn(&[String]) -> Option<&'static str>;

pub fn activity(kind: &str, rows: &[String]) -> Option<&'static str> {
    (find(kind)?.activity?)(rows)
}

#[derive(Clone, Copy)]
pub enum Resume {
    Id(&'static str),
    PiLog(&'static str),
}

// Only built-in launch strategies can request a per-window integration.
// The host owns credentials, child processes and temporary files.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Launch {
    #[default]
    Plain,
    Tui,
    CodexSettings,
    ClaudeConfig,
    AgyDirectory,
    DshPatch,
    PiExtension,
}

impl Launch {
    pub fn prefix(self, script: bool, args: &[&str]) -> &'static [&'static str] {
        match self {
            Self::Tui => &["tui"],
            Self::DshPatch if !script && args.contains(&"--resume") => &["--profile","dsh-tui"],
            _ => &[],
        }
    }
}

pub fn launch(kind: &str) -> Launch {
    find(kind).map(|a|a.launch).unwrap_or_default()
}

#[derive(Clone, Copy)]
pub enum DispatchEditor {
    Shell,
    Text(fn(&str) -> bool),
    Rows(fn(&[String]) -> bool),
}

pub fn dispatch_editor(kind: &str) -> Option<DispatchEditor> {
    if kind == "shell" && !cfg!(windows) { return None; }
    find(kind)?.editor
}

pub fn automatic_delivery(kind: &str) -> bool {
    find(kind).is_some_and(|a| a.automatic && a.editor.is_some())
}

struct Secretary {
    limits: &'static [&'static str],
    prompt_flag: Option<&'static str>,
}

pub fn secretary_limits(kind: &str) -> &'static [&'static str] {
    find(kind).and_then(|a| a.secretary.as_ref()).map_or(&[], |p| p.limits)
}

// Restrictions apply on every launch. Only fresh chats receive the brief.
pub fn secretary_args<'a>(kind: &str, brief: Option<&'a str>) -> Vec<&'a str> {
    let Some(profile) = find(kind).and_then(|a| a.secretary.as_ref()) else {
        return Vec::new();
    };
    let mut args = profile.limits.to_vec();
    if let Some(text) = brief {
        args.extend(profile.prompt_flag);
        args.push(text);
    }
    args
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum BridgeAccess { Messages, Workflow }

pub fn bridge_access(kind: &str) -> Option<BridgeAccess> {
    find(kind).and_then(|adapter| adapter.bridge)
}

#[derive(Clone, Copy, Default)]
enum Receipt {
    #[default]
    PowerShell,
    Bash,
    CodexTool,
    DshTool,
}

pub fn task_prompt(kind: &str, body: &str, task: &str) -> std::io::Result<String> {
    let receipt = find(kind).map(|a| a.receipt).unwrap_or_default();
    let instruction = match receipt {
        Receipt::CodexTool => format!("Use the maid_receipts reply tool exactly once, with task_id {task} and your result as summary."),
        Receipt::DshTool => format!("Call the mcp__maid_receipts__reply tool once with task_id {task} and your result as summary."),
        Receipt::Bash | Receipt::PowerShell => {
            let command = receipt_command(receipt, &std::env::current_exe()?, task);
            let fallback = format!("{command} (replace SUMMARY with your result as one quoted argument).");
            if matches!(launch(kind), Launch::ClaudeConfig | Launch::AgyDirectory) {
                format!("When finished, use the maid_receipts reply tool once with task_id {task} and your result as summary. Never retry via shell after a tool attempt, denial or timeout. Only if the tool is absent, {fallback}")
            } else {
                format!("When finished, {fallback}")
            }
        }
    };
    Ok(format!("{body} [MAID task {task}. {instruction}]"))
}

fn receipt_command(receipt: Receipt, exe: &std::path::Path, task: &str) -> String {
    let path = exe.to_string_lossy();
    if matches!(receipt, Receipt::Bash) {
        let quoted = path.replace('\\', "/").replace('\'', "'\\''");
        format!("use the bash tool: '{quoted}' reply {task} 'SUMMARY'")
    } else {
        let quoted = path.replace('\'', "''");
        format!("run in PowerShell: & '{quoted}' reply {task} 'SUMMARY'")
    }
}

#[test]
fn receipt_paths_are_quoted_for_the_target_shell() {
    let exe = std::path::Path::new(r"D:\A B\it's here\maid.exe");
    assert!(receipt_command(find("claude").unwrap().receipt, exe, "abc").contains(r"'D:/A B/it'\''s here/maid.exe' reply abc"));
    assert!(receipt_command(find("pi").unwrap().receipt, exe, "abc").contains(r"'D:/A B/it'\''s here/maid.exe' reply abc"));
    assert!(receipt_command(find("agy").unwrap().receipt, exe, "abc").contains(r"& 'D:\A B\it''s here\maid.exe' reply abc"));
}

#[test]
fn optional_mcp_receipts_precede_shell_fallback_only_for_configured_clients() {
    for (kind, shell) in [("agy", "run in PowerShell"), ("claude", "use the bash tool")] {
        let prompt = task_prompt(kind, "交付", "abc").unwrap();
        let (native, fallback) = prompt.split_once("Only if the tool is absent").unwrap();
        assert!(native.contains("maid_receipts reply tool once with task_id abc"));
        assert!(native.contains("Never retry via shell") && !native.contains(shell));
        assert!(fallback.contains(shell) && fallback.contains("reply abc"));
    }
    for kind in ["pi", "grok", "unknown"] {
        assert!(!task_prompt(kind, "text", "abc").unwrap().contains("maid_receipts"));
    }
    for kind in ["codex", "dsh"] {
        assert!(!task_prompt(kind, "text", "abc").unwrap().contains("SUMMARY"));
    }
}

#[test]
fn task_instructions_follow_registered_receipt_protocol() {
    for (kind, marker) in [("codex", "maid_receipts reply tool exactly once"),
                           ("dsh", "mcp__maid_receipts__reply tool once"),
                           ("claude", "use the bash tool"), ("pi", "use the bash tool"),
                           ("agy", "run in PowerShell"), ("unknown", "run in PowerShell")] {
        let prompt = task_prompt(kind, "正文 {task_id}", "abc").unwrap();
        assert!(prompt.starts_with("正文 {task_id} [MAID task abc. "));
        assert!(prompt.contains(marker), "{kind}: {prompt}");
    }
}

// Mouse reporting alone does not establish clipboard or history support.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Pointer {
    pub selector: Option<&'static str>,
    pub copy_hint: bool,
    pub click: bool,
    pub history: bool,
}

impl Pointer {
    const LOCAL: Self = Self { selector: None, copy_hint: true, click: false, history: false };
    const CLAUDE: Self = Self { selector: Some("Claude select"), ..Self::LOCAL };
    const CODEX: Self = Self { selector: Some("Codex select"), click: true, history: true, ..Self::LOCAL };
}

pub fn pointer(kind: &str) -> Pointer {
    find(kind).and_then(|a| a.pointer).unwrap_or_default()
}

#[test]
fn pointer_forwarding_requires_explicit_support() {
    for kind in ["shell", "pi", "grok", "unknown", "recovery-codex"] {
        assert_eq!(pointer(kind), Pointer::default());
    }
    assert!(pointer("agy").copy_hint && pointer("agy").selector.is_none());
    let claude = pointer("claude");
    assert!(claude.selector.is_some() && !claude.history && !claude.click);
    let codex = pointer("codex");
    assert!(codex.selector.is_some() && codex.history && codex.click);
}

pub fn windows_escape(kind: &str) -> Option<&'static [u8]> {
    find(kind).and_then(|a| a.escape)
}

pub fn approval_key(kind: &str, bytes: &[u8]) -> bool {
    find(kind).and_then(|a| a.approval_keys).is_some_and(|keys| keys.contains(&bytes))
}

pub fn interrupts_turn(kind: &str, bytes: &[u8]) -> bool {
    if kind == "shell" || kind.starts_with("recovery-") { return false; }
    bytes == [3] || (bytes == [4] && find(kind).is_some_and(|a| a.eof_interrupt))
}

#[test]
fn interrupt_keys_are_scoped_to_live_clients() {
    for kind in CLIENTS.iter().copied().chain(["unknown", "recovery-pi", "recovery-resume-dsh"]) {
        assert_eq!(interrupts_turn(kind, &[3]), kind != "shell" && !kind.starts_with("recovery-"));
        assert_eq!(interrupts_turn(kind, &[4]), matches!(kind, "pi" | "dsh"));
        assert!(!interrupts_turn(kind, &[3, 4]));
        assert_eq!(windows_escape(kind).is_some(), kind == "agy");
        assert_eq!(approval_key(kind, b"1"), kind == "codex");
        assert!(!approval_key(kind, b"1\r"));
    }
}

pub struct Adapter {
    escape: Option<&'static [u8]>,
    eof_interrupt: bool,
    approval_keys: Option<&'static [&'static [u8]]>,
    pointer: Option<Pointer>,
    receipt: Receipt,
    bridge: Option<BridgeAccess>,
    secretary: Option<Secretary>,
    editor: Option<DispatchEditor>,
    automatic: bool,
    idle: Option<(char, fn(&str) -> bool)>,
    windows_input: Option<InputEncoder>,
    prompt_limit: Option<usize>,
    exit: Option<exit::ExitProtocol>,
    launch: Launch,
    activity: Option<Activity>,
    handoff: Handoff,
    blocker: Option<Blocker>,
    pub kind: &'static str,
    pub windows_entry: Option<&'static str>,
    pub package: Option<&'static str>,
    history: Option<HistorySource>,
    pub resume: Option<Resume>,
    pub followup: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistorySource {
    Codex, Owned, Grok, Pi, Dsh,
}

pub fn history_source(kind: &str) -> Option<HistorySource> {
    find(kind).and_then(|a| a.history)
}

pub fn new_history_id(kind: &str, launch: &str, resuming: bool) -> Option<(&'static str, String)> {
    if resuming || history_source(kind) != Some(HistorySource::Grok) {
        return None;
    }
    Some(("--session-id", format!("{}-{}-4{}-8{}-{}", &launch[..8], &launch[8..12],
                                  &launch[13..16], &launch[17..20], &launch[20..])))
}

#[test]
fn saved_identity_policy_is_scoped_to_registered_clients() {
    let launch = "0123456789abcdef0123456789abcdef";
    assert_eq!(new_history_id("grok", launch, false),
               Some(("--session-id", "01234567-89ab-4def-8123-456789abcdef".into())));
    for &kind in CLIENTS {
        assert!(new_history_id(kind, launch, true).is_none());
        assert_eq!(new_history_id(kind, launch, false).is_some(), kind == "grok");
        assert_eq!(history_source(kind).is_some_and(HistorySource::probe_bound), kind == "pi");
        assert_eq!(history_source(kind).is_some_and(HistorySource::switchable), matches!(kind, "pi" | "dsh"));
    }
    assert!(history_source("unknown").is_none());
}

impl HistorySource {
    pub fn recheck_bound(self, session: &crate::session::Session) -> bool {
        self.switchable() && !(self == Self::Pi && session.pi_starting())
    }

    pub fn observer_matches(self, session: &crate::session::Session, old: &crate::history::Key) -> bool {
        self == Self::Pi && session.pi_identity().is_ok_and(|(id, file)|
            id == old.id && old.log.as_ref().is_some_and(|rel| file.ends_with(rel)))
    }

    pub fn probe_bound(self) -> bool {
        // Only Pi provides a cheap identity observer for periodic checks.
        self == Self::Pi
    }

    pub fn switchable(self) -> bool {
        matches!(self, Self::Pi | Self::Dsh)
    }

    pub fn discover(self, project: &std::path::Path, session: &crate::session::Session,
                    kind: &str, launch_id: Option<&str>) -> anyhow::Result<crate::history::Key> {
        use crate::history;
        match self {
            Self::Codex => history::discover_codex(project, session),
            Self::Owned => history::discover_owned(project, session, kind),
            Self::Grok => history::grok_saved(project, launch_id.ok_or_else(|| anyhow::anyhow!("Missing Grok launch ID"))?),
            Self::Pi => history::discover_pi(project, session),
            Self::Dsh => history::discover_dsh(project, session),
        }
    }
}

macro_rules! adapters {
    ($(($kind:literal, $package:expr, $resume:expr, $followup:expr, $mode:ident $(, history=$source:ident)? $(, windows_entry=$entry:literal)? $(, escape=$esc:path)? $(, eof_interrupt=$eof:literal)? $(, approval_keys=$keys:path)? $(, pointer=$pointer:expr)? $(, receipt=$receipt:ident)? $(, bridge=$bridge:expr)? $(, secretary=$secretary:expr)? $(, exit=$exit:path)? $(, launch=$launch:ident)? $(, blocker=$probe:path)? $(, activity=$activity:path)? $(, idle=$idle:expr)? $(, windows_input=$input:path)? $(, prompt_limit=$limit:path)? $(, editor=$editor:expr)? $(, automatic=$auto:literal)?)),+ $(,)?) => {
        pub const CLIENTS: &[&str] = &[$($kind),+];
        const ALL: &[Adapter] = &[$(Adapter {
            history: adapters!(@probe $(HistorySource::$source)?),
            windows_entry: adapters!(@probe $($entry)?),
            escape: adapters!(@probe $($esc)?),
            eof_interrupt: adapters!(@auto $($eof)?),
            approval_keys: adapters!(@probe $($keys)?),
            pointer: adapters!(@probe $($pointer)?),
            receipt: adapters!(@receipt $($receipt)?),
            bridge: adapters!(@probe $($bridge)?),
            secretary: adapters!(@probe $($secretary)?),
            editor: adapters!(@probe $($editor)?),
            automatic: adapters!(@auto $($auto)?),
            idle: adapters!(@probe $($idle)?),
            windows_input: adapters!(@probe $($input)?),
            prompt_limit: adapters!(@probe $($limit)?),
            exit: adapters!(@probe $($exit)?),
            launch: adapters!(@launch $($launch)?),
            handoff: Handoff::$mode, activity: adapters!(@probe $($activity)?),
            blocker: adapters!(@probe $($probe)?), kind: $kind, package: $package, resume: $resume, followup: $followup,
        }),+];
    };
    (@auto) => { false };
    (@auto $value:literal) => { $value };
    (@receipt) => { Receipt::PowerShell };
    (@receipt $receipt:ident) => { Receipt::$receipt };
    (@launch) => { Launch::Plain };
    (@launch $launch:ident) => { Launch::$launch };
    (@probe) => { None };
    (@probe $probe:expr) => { Some($probe) };
}

adapters! {
    ("shell", None, None, cfg!(windows), None, editor=DispatchEditor::Shell),
    ("codex", None, Some(Resume::Id("resume")), true, Managed, history=Codex, windows_entry="node_modules/@openai/codex/node_modules/@openai/codex-win32-x64/vendor/x86_64-pc-windows-msvc/codex/codex.exe", approval_keys=codex::APPROVAL_KEYS, pointer=Pointer::CODEX, receipt=CodexTool, bridge=BridgeAccess::Workflow, secretary=Secretary { limits: &["--sandbox", "read-only"], prompt_flag: None }, exit=exit::CODEX, launch=CodexSettings, blocker=codex::blocker, idle=('›',codex::idle), editor=DispatchEditor::Rows(codex::ready), automatic=true),
    ("claude", None, Some(Resume::Id("--resume")), false, ManualExit, history=Owned, pointer=Pointer::CLAUDE, receipt=Bash, bridge=BridgeAccess::Messages, secretary=Secretary { limits: &["--permission-mode", "plan"], prompt_flag: None }, launch=ClaudeConfig, blocker=claude::blocker),
    ("agy", None, Some(Resume::Id("--conversation")), false, Managed, history=Owned, escape=agy::WINDOWS_ESCAPE, pointer=Pointer::LOCAL, bridge=BridgeAccess::Workflow, secretary=Secretary { limits: &["--mode", "plan"], prompt_flag: Some("--prompt-interactive") }, exit=exit::AGY, launch=AgyDirectory, blocker=agy::blocker, activity=agy::activity, idle=('>',agy::idle), windows_input=agy::windows_input, prompt_limit=usize::MAX, editor=DispatchEditor::Rows(agy::ready), automatic=true),
    ("dsh", None, Some(Resume::Id("--resume")), true, VerifiedExit, history=Dsh, windows_entry="node_modules/@deepseek-harness-tui/dsh-tui/bin/dsh-tui.js", eof_interrupt=true, receipt=DshTool, launch=DshPatch, blocker=dsh::blocker, editor=DispatchEditor::Text(dsh::dsh_editor_visible)),
    ("grok", None, Some(Resume::Id("--resume")), false, Managed, history=Grok, exit=exit::GROK, blocker=grok::blocker, activity=grok::activity),
    ("opencode", None, None, false, None, windows_entry="node_modules/opencode-ai/bin/opencode.exe", secretary=Secretary { limits: &[], prompt_flag: Some("--prompt") }),
    ("pi", None, Some(Resume::PiLog("--session")), false, ManualResume, history=Pi, windows_entry="pi-launcher.js", eof_interrupt=true, receipt=Bash, secretary=Secretary { limits: &[], prompt_flag: None }, launch=PiExtension, blocker=pi::blocker),
    ("gemini", Some("@google/gemini-cli"), None, false, None),
    ("openclaw", Some("openclaw"), None, false, None, launch=Tui),
    ("hermes", None, None, false, None),
    ("mcode", Some("@minimax-ai/code"), None, false, None),
    ("kimi", None, None, false, None),
    ("omp", Some("@oh-my-pi/pi-coding-agent"), None, false, None),
    ("codebuddy", Some("@tencent-ai/codebuddy-code"), None, false, None),
    ("qodercli", Some("@qoder-ai/qodercli"), None, false, None),
}

pub fn find(kind: &str) -> Option<&'static Adapter> {
    ALL.iter().find(|a| a.kind == kind)
}

#[test]
fn input_and_prompt_capabilities_are_opt_in() {
    let paste = "\x1b[200~\u{2018}text\u{2019}\x1b[201~".as_bytes();
    for kind in CLIENTS.iter().copied().chain(["unknown"]) {
        assert_eq!(automatic_delivery(kind), matches!(kind, "codex" | "agy"));
        assert_eq!(dispatch_editor(kind).is_some(),
            matches!(kind, "codex" | "agy" | "dsh") || (cfg!(windows) && kind == "shell"));
        if find(kind).is_some_and(|a| a.followup) {
            assert!(dispatch_editor(kind).is_some(), "Unverified follow-up editor: {kind}");
        }
        assert_eq!(input_encoder(kind, false)(paste).as_ref(), paste);
        let encode = input_encoder(kind, true);
        assert_eq!(encode(b"\xff\x1b[A").as_ref(), b"\xff\x1b[A");
        if kind == "agy" {
            assert_eq!(encode(paste).as_ref(), b"\x1b[200~\x1b[0;0;8216;1;0;1_text\x1b[0;0;8217;1;0;1_\x1b[201~");
            assert_eq!(prompt_limit(kind), usize::MAX);
        } else {
            assert_eq!(encode(paste).as_ref(), paste);
            assert_eq!(prompt_limit(kind), 20);
        }
        if !matches!(kind, "agy" | "codex") {
            assert!(!idle_composer(kind, "› Ask Codex to do anything"));
            assert!(!idle_composer(kind, ">"));
        }
    }
}

#[test]
fn delivery_probes_are_scoped_to_their_client() {
    for (owner, text, expected) in [
        ("pi", "Error: model_not_found", "model_error"),
        ("dsh", "Turn error - no API key for provider route", "dsh_provider"),
    ] {
        let row = text.to_owned();
        for kind in CLIENTS {
            assert_eq!(delivery_blocker(kind, std::slice::from_ref(&row)), (*kind == owner).then_some(expected));
        }
        assert!(delivery_help(expected).is_some());
        assert_eq!(delivery_blocker("unknown", std::slice::from_ref(&row)), None);
    }
}

pub fn report() {
    println!("Client       Detected   Resume     Receive            Host upgrade");
    for a in ALL {
        println!("{:<12} {:<10} {:<10} {:<18} {}", a.kind,
            if crate::session::available(a.kind) { "yes" } else { "no" },
            if a.resume.is_some() { "yes" } else { "-" },
            if a.followup { "multiple allowed" } else { "one at a time" }, a.handoff.label());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn launch_prefixes_are_client_and_entry_specific() {
        let args = ["--resume", "id"];
        assert_eq!(launch("dsh").prefix(false,&args), ["--profile","dsh-tui"]);
        assert!(launch("dsh").prefix(true,&args).is_empty());
        assert!(launch("dsh").prefix(false,&[]).is_empty());
        assert!(launch("claude").prefix(false,&args).is_empty());
        assert_eq!(launch("openclaw").prefix(true,&[]), ["tui"]);
        assert_eq!(launch("unknown"),Launch::Plain);
    }

    #[test]
    fn delivery_and_upgrade_matrix() {
        let mut seen = std::collections::HashSet::new();
        for a in ALL {
            assert!(seen.insert(a.kind));
            assert_eq!(a.resume.is_some(), a.history.is_some(), "{}", a.kind);
            assert_eq!(a.resume.is_some(), a.handoff != Handoff::None);
            assert_eq!(a.exit.is_some(), a.handoff == Handoff::Managed);
            assert_eq!(a.handoff.tracks_exit(), matches!(a.kind,"codex"|"agy"|"grok"|"claude"));
            assert_eq!(a.handoff == Handoff::Managed, matches!(a.kind,"codex"|"agy"|"grok"));
            assert_eq!(a.resume.is_some(), matches!(a.kind, "codex" | "claude" | "agy" | "grok" | "dsh" | "pi"));
            assert_eq!(crate::host::supports_followup(a.kind),
                matches!(a.kind,"codex" | "dsh") || cfg!(windows) && a.kind=="shell");
        }
        assert!(!crate::host::supports_followup("unknown"));
        assert!(find("unknown").is_none());
    }
}
