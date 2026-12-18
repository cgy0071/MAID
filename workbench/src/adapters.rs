//! Shared launch, history and delivery policy. Discovery never starts a client.
pub struct Adapter {
    pub kind: &'static str,
    pub package: Option<&'static str>,
    pub resume: Option<&'static str>,
    pub followup: bool,
}

macro_rules! adapters {
    ($(($kind:literal, $package:expr, $resume:expr, $followup:expr)),+ $(,)?) => {
        pub const CLIENTS: &[&str] = &[$($kind),+];
        const ALL: &[Adapter] = &[$(Adapter {
            kind: $kind, package: $package, resume: $resume, followup: $followup,
        }),+];
    }
}

adapters! {
    ("shell", None, None, cfg!(windows)),
    ("codex", None, Some("resume"), true),
    ("claude", None, Some("--resume"), false),
    ("agy", None, Some("--conversation"), false),
    ("dsh", None, Some("--resume"), true),
    ("grok", None, Some("--resume"), false),
    ("opencode", None, None, false),
    ("pi", None, Some("--session"), false),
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
