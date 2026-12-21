use super::{activity_label, Entry};
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

#[derive(Debug, PartialEq, Eq, Clone, Copy, PartialOrd, Ord, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Cue { Finished, Approval }

#[derive(serde::Serialize)]
struct Alert {
    sequence: u64,
    at_unix: u64,
    kind: Cue,
}

#[derive(Default)]
struct Watch {
    launch: String,
    cached: Option<(u64, &'static str)>,
    last: &'static str,
    stable: u8,
    working: bool,
    approved_alert: bool,
    sequence: u64,
    recent: std::collections::VecDeque<Alert>,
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
    // Keep the local event stream separate from sound coalescing and mute.
    pub(super) fn recent(&self, entry: &Entry) -> serde_json::Value {
        match self.0.get(&entry.info.id) {
            Some(w) if entry.launch_id == w.launch && entry.interrupt.is_none()
                && entry.session.alive() => serde_json::json!(w.recent),
            _ => serde_json::json!([]),
        }
    }

    pub(super) fn poll(&mut self, entries: &BTreeMap<String, Entry>) -> Vec<Cue> {
        self.0.retain(|id, w| entries.get(id).is_some_and(|e|
            e.launch_id == w.launch && e.interrupt.is_none() && e.session.alive()));
        let mut events = Vec::new();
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
                if let Some(kind) = w.observe(label) {
                    w.sequence += 1;
                    if w.recent.len() == 8 { w.recent.pop_front(); }
                    let at_unix = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs();
                    w.recent.push_back(Alert { sequence: w.sequence, at_unix, kind });
                    events.push(kind);
                }
            }
        }
        events
    }
}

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
        // ConPTY can deliver the banner and prompt in separate reads. Finish
        // startup before replacing the shell screen with synthetic Codex frames.
        loop {
            let screen = e.session.parser.lock().unwrap().screen().contents();
            if screen.contains("MAID local shell ready.") && screen.trim_end().ends_with('>') {
                break;
            }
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
                super::super::sounds::dispatch(&monitor.poll(&hub.entries), &mute, |cue| played.push(cue));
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
        let records = monitor.recent(&hub.entries[id]);
        assert_eq!(records[0]["kind"], "approval");
        assert_eq!(records[1]["kind"], "finished"); // muted
        assert_eq!(records[2]["sequence"], 3);
        hub.entries.get_mut(id).unwrap().launch_id.push('y');
        assert_eq!(monitor.recent(&hub.entries[id]), serde_json::json!([]));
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
