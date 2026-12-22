use super::{activity_label, Entry};
use std::collections::BTreeMap;
use std::sync::atomic::Ordering;

#[derive(Debug, PartialEq, Eq, Clone, Copy, serde::Serialize)]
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
                // A dismissed approval can briefly expose the previous busy frame.
                if self.stable >= 2 { self.approved_alert = false; }
                self.working = !self.approved_alert;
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
    fn same_client(w: &Watch, entry: &Entry) -> bool {
        w.launch == entry.launch_id && entry.info.kind != "shell"
            && !entry.info.kind.starts_with("recovery-") && entry.session.alive()
    }

    // Keep the local event stream separate from sound coalescing and mute.
    pub(super) fn recent(&self, entry: &Entry) -> serde_json::Value {
        match self.0.get(&entry.info.id) {
            Some(w) if Self::same_client(w, entry) => serde_json::json!(w.recent),
            _ => serde_json::json!([]),
        }
    }

    pub(super) fn poll(&mut self, entries: &BTreeMap<String, Entry>) -> Vec<Cue> {
        self.0.retain(|id, w| entries.get(id).is_some_and(|e| Self::same_client(w, e)));
        let mut events = Vec::new();
        for (id, e) in entries {
            let kind = &e.info.kind;
            if kind == "shell" || kind.starts_with("recovery-") || !e.session.alive() { continue; }
            let w = self.0.entry(id.clone()).or_insert_with(|| Watch {
                launch: e.launch_id.clone(), ..Watch::default()
            });
            let generation = e.session.generation.load(Ordering::Acquire);
            // Ctrl+C may only interrupt a turn. Disarm completion without losing
            // this launch's event history or rearming the same approval dialog.
            if e.interrupt.is_some() {
                w.working = false;
                w.stable = 0;
                w.cached = None;
                continue;
            }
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
#[path = "../../tests/unit/notifications.rs"]
mod tests;
