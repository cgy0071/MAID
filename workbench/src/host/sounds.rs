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
