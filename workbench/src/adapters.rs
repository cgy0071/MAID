//! Shared launch, history and delivery policy. Discovery never starts a client.
mod dsh;
mod pi;

// Read-only observations, newest visible row first. Adapters cannot submit input.
type Blocker = fn(&[&String]) -> Option<DeliveryIssue>;

macro_rules! issues {
    ($($case:ident => ($code:literal, $help:literal)),+ $(,)?) => {
        pub(super) enum DeliveryIssue { $($case),+ }
        impl DeliveryIssue {
            pub fn code(self) -> &'static str {
                match self { $(Self::$case => $code),+ }
            }
        }
        pub fn delivery_help(code: &str) -> Option<&'static str> {
            match code { $($code => Some($help),)+ _ => None }
        }
    };
}

issues! {
    NoModels => ("pi_no_models", "Pi has no models. Check /login before allowing delivery."),
    MissingModel => ("model_error", "Pi reports model_not_found. Choose an available model with /model before allowing delivery."),
    Setup => ("dsh_setup", "Finish DSH provider setup with /provider or /auth before allowing delivery."),
    MissingProvider => ("dsh_provider", "Finish DSH provider setup with /provider or /auth before allowing delivery."),
    Starting => ("dsh_startup", "Wait for DSH to finish starting before allowing delivery."),
}

pub fn delivery_blocker(kind: &str, tail: &[&String]) -> Option<&'static str> {
    (find(kind)?.blocker?)(tail).map(DeliveryIssue::code)
}

pub fn has_blocker_probe(kind: &str) -> bool {
    find(kind).is_some_and(|adapter| adapter.blocker.is_some())
}

pub struct Adapter {
    blocker: Option<Blocker>,
    pub kind: &'static str,
    pub package: Option<&'static str>,
    pub resume: Option<&'static str>,
    pub followup: bool,
}

macro_rules! adapters {
    ($(($kind:literal, $package:expr, $resume:expr, $followup:expr $(, $probe:path)?)),+ $(,)?) => {
        pub const CLIENTS: &[&str] = &[$($kind),+];
        const ALL: &[Adapter] = &[$(Adapter {
            blocker: adapters!(@probe $($probe)?), kind: $kind, package: $package, resume: $resume, followup: $followup,
        }),+];
    };
    (@probe) => { None };
    (@probe $probe:path) => { Some($probe) };
}

adapters! {
    ("shell", None, None, cfg!(windows)),
    ("codex", None, Some("resume"), true),
    ("claude", None, Some("--resume"), false),
    ("agy", None, Some("--conversation"), false),
    ("dsh", None, Some("--resume"), true, dsh::blocker),
    ("grok", None, Some("--resume"), false),
    ("opencode", None, None, false),
    ("pi", None, Some("--session"), false, pi::blocker),
    ("gemini", Some("@google/gemini-cli"), None, false),
    ("openclaw", Some("openclaw"), None, false),
    ("hermes", None, None, false),
    ("mcode", Some("@minimax-ai/code"), None, false),
    ("kimi", None, None, false),
    ("omp", Some("@oh-my-pi/pi-coding-agent"), None, false),
    ("codebuddy", Some("@tencent-ai/codebuddy-code"), None, false),
    ("qodercli", Some("@qoder-ai/qodercli"), None, false),
}

pub fn find(kind: &str) -> Option<&'static Adapter> {
    ALL.iter().find(|a| a.kind == kind)
}

#[test]
fn delivery_probes_are_scoped_to_their_client() {
    for (owner, text, expected) in [
        ("pi", "Error: model_not_found", "model_error"),
        ("dsh", "Turn error - no API key for provider route", "dsh_provider"),
    ] {
        let row = text.to_owned();
        for kind in CLIENTS {
            assert_eq!(delivery_blocker(kind, &[&row]), (*kind == owner).then_some(expected));
        }
        assert!(delivery_help(expected).is_some());
        assert_eq!(delivery_blocker("unknown", &[&row]), None);
    }
}

pub fn report() {
    println!("Client       Detected   Resume     Receive");
    for a in ALL {
        println!("{:<12} {:<10} {:<10} {}", a.kind,
            if crate::session::available(a.kind) { "yes" } else { "no" },
            if a.resume.is_some() { "yes" } else { "-" },
            if a.followup { "multiple allowed" } else { "one at a time" });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn delivery_and_upgrade_matrix() {
        let mut seen = std::collections::HashSet::new();
        for a in ALL {
            assert!(seen.insert(a.kind));
            assert_eq!(a.resume.is_some(), matches!(a.kind, "codex" | "claude" | "agy" | "grok" | "dsh" | "pi"));
            assert_eq!(crate::host::supports_followup(a.kind),
                matches!(a.kind,"codex" | "dsh") || cfg!(windows) && a.kind=="shell");
        }
        assert!(!crate::host::supports_followup("unknown"));
        assert!(find("unknown").is_none());
    }
}
