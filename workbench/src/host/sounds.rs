use super::{activity_label, Entry};
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

#[derive(Debug, PartialEq, Eq, Clone, Copy, PartialOrd, Ord)]
pub(super) enum Cue { Finished, Approval }

#[derive(Default)]
struct Watch {
    launch: String,
    cached: Option<(u64, &'static str)>,
    last: &'static str,
    stable: u8,
    working: bool,
    approved_alert: bool,
}

impl Watch {
    fn observe(&mut self, label: &'static str) -> Option<Cue> {
        if self.last != label {
            self.last = label;
            self.stable = 0;
        }
        self.stable = self.stable.saturating_add(1);
        match label {
            "Unknown" => {
                if self.stable >= 20 { self.working = false; }
            }
            "Working" => {
                self.working = true;
                if self.stable >= 2 { self.approved_alert = false; }
            }
            "Approval" => {
                self.working = false;
                if self.stable == 2 && !self.approved_alert {
                    self.approved_alert = true;
                    return Some(Cue::Approval);
                }
            }
            "Idle" => {
                if self.stable == 4 {
                    self.approved_alert = false;
                    if std::mem::take(&mut self.working) { return Some(Cue::Finished); }
                }
            }
            _ => {
                self.working = false;
                if self.stable >= 2 { self.approved_alert = false; }
            }
        }
        None
    }
}

#[derive(Default)]
pub(super) struct Monitor(BTreeMap<String, Watch>);

impl Monitor {
    // One watcher per launch, shared by all frontends. Coalesce simultaneous
    // transitions, preferring the actionable sound.
    pub(super) fn poll(&mut self, entries: &BTreeMap<String, Entry>) -> Option<Cue> {
        self.0.retain(|id, w| entries.get(id).is_some_and(|e|
            e.launch_id == w.launch && e.interrupt.is_none() && e.session.alive()));
        let mut cue = None;
        for (id, e) in entries {
            let kind = &e.info.kind;
            if kind == "shell" || kind.starts_with("recovery-") || e.interrupt.is_some()
                || !e.session.alive() { continue; }
            let w = self.0.entry(id.clone()).or_insert_with(|| Watch {
                launch: e.launch_id.clone(), ..Watch::default()
            });
            let generation = e.session.generation.load(Ordering::Acquire);
            if w.cached.map(|x| x.0) != Some(generation) {
                let Ok(parser) = e.session.parser.try_lock() else { continue };
                w.cached = Some((generation, activity_label(kind, parser.screen())));
            }
            if let Some((_, label)) = w.cached {
                cue = cue.max(w.observe(label));
            }
        }
        cue
    }
}

pub(super) fn dispatch(cue: Option<Cue>, mute: &std::path::Path, play: impl FnOnce(Cue)) {
    if let Some(cue) = cue {
        if matches!(mute.try_exists(), Ok(false)) { play(cue); }
    }
}

#[cfg(windows)]
pub(super) fn play(cue: Cue) {
    #[link(name = "user32")]
    extern "system" { fn MessageBeep(kind: u32) -> i32; }
    // Windows queues the configured system sound asynchronously.
    unsafe { MessageBeep(match cue { Cue::Finished => 0x40, Cue::Approval => 0x30 }); }
}

#[cfg(not(windows))]
pub(super) fn play(_: Cue) {}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(windows)]
    #[test]
    fn host_tracks_launch_and_consumes_muted_transitions() -> anyhow::Result<()> {
        use super::super::{Hub, init_task_ledger};
        let db = rusqlite::Connection::open_in_memory()?;
        init_task_ledger(&db)?;
        let mut hub = Hub { db: Some(db), ..Default::default() };
        let cwd = std::env::temp_dir();
        let mute = cwd.join(format!("maid-mute-{}", crate::test_run_id()));
        let target = hub.op(1, serde_json::json!({"op":"create","kind":"shell",
            "cwd":cwd,"rows":20,"cols":100}))?;
        let id = target["id"].as_str().unwrap();
        let e = hub.entries.get_mut(id).unwrap();
        e.info.kind = "codex".into();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while e.session.generation.load(Ordering::Acquire) == 0 {
            anyhow::ensure!(std::time::Instant::now() < deadline, "shell startup timeout");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let mut monitor = Monitor::default();
        let mut tick = |hub: &Hub, frame: &str, ticks: usize| {
            let s = &hub.entries[id].session;
            let mut parser = s.parser.lock().unwrap();
            parser.process(b"\x1b[2J\x1b[H");
            parser.process(frame.as_bytes());
            s.generation.fetch_add(1, Ordering::Release);
            drop(parser);
            let mut played = Vec::new();
            for _ in 0..ticks {
                dispatch(monitor.poll(&hub.entries), &mute, |cue| played.push(cue));
            }
            played
        };
        let busy = "Working (esc to interrupt)";
        let idle = "\u{203a} Ask Codex to do anything";
        let approval = "Allow the maid_receipts MCP server to run tool \"reply\"?\r\n2. Allow for this session";
        assert!(tick(&hub, busy, 3).is_empty());
        hub.entries.get_mut(id).unwrap().launch_id.push('x');
        assert!(tick(&hub, idle, 8).is_empty());
        assert_eq!(tick(&hub, approval, 6), [Cue::Approval]);
        assert!(tick(&hub, approval, 5).is_empty());
        std::fs::write(&mute, "")?;
        assert!(tick(&hub, busy, 3).is_empty());
        let muted = tick(&hub, idle, 6);
        std::fs::remove_file(&mute)?;
        assert!(muted.is_empty());
        assert!(tick(&hub, idle, 6).is_empty());
        assert!(tick(&hub, busy, 3).is_empty());
        assert_eq!(tick(&hub, idle, 8), [Cue::Finished]);
        Ok(())
    }
    fn run(labels: &[&'static str]) -> Vec<Cue> {
        let mut watch = Watch::default();
        labels.iter().filter_map(|s| watch.observe(s)).collect()
    }
    #[test]
    fn finish_once_after_stable_idle() {
        assert_eq!(run(&["Idle","Idle","Idle","Idle","Working","Idle","Working",
            "Unknown","Idle","Idle","Idle","Idle","Idle","Idle"]), [Cue::Finished]);
    }
    #[test]
    fn approval_rearms_only_after_leaving_prompt() {
        assert_eq!(run(&["Working","Approval","Approval","Approval","Unknown","Approval",
            "Approval","Working","Working","Approval","Approval","Idle","Idle","Idle","Idle"]),
            [Cue::Approval, Cue::Approval]);
    }
    #[test]
    fn blockers_are_not_approvals_or_completion() {
        for label in ["Error","Needs input","Occupied","Shell","Exited"] {
            assert!(run(&["Working",label,label,"Idle","Idle","Idle","Idle"]).is_empty());
        }
    }
}
