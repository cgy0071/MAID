pub(super) fn blocker(rows: &[String]) -> Option<super::DeliveryIssue> {
    let mut tail = rows.iter().rev().map(|s| s.trim()).filter(|s| !s.is_empty());
    if !tail.next()?.split_whitespace().eq(["ctrl+q", "quit"]) {
        return None;
    }
    if !matches!(tail.next()?, "Waiting for approval…" | "Waiting for approval...") {
        return None;
    }
    tail.take(8).any(|line| line == "Approve in your browser to finish signing in.")
        .then_some(super::DeliveryIssue::GrokSignIn)
}

// Only the current footer can establish readiness. Ignore older shortcut text.
pub(super) fn activity(rows: &[String]) -> Option<&'static str> {
    let mut tail = rows.iter().rev().map(|s| s.trim()).filter(|s| !s.is_empty());
    let footer = tail.next().unwrap_or_default();
    let mut keys = footer.split('│').map(str::trim);
    if !keys.next().is_some_and(|s| s.eq_ignore_ascii_case("Shift+Tab:mode")) {
        return Some("Unknown");
    }
    if keys.clone().any(|s| s.eq_ignore_ascii_case("Ctrl+c:cancel")) {
        return Some("Working");
    }
    if keys.any(|s| s.eq_ignore_ascii_case("Ctrl+x:shortcuts"))
        && tail.next().is_some_and(|s| s.starts_with('└'))
        && tail.next().is_some_and(|s| s.trim_matches('│').trim() == ">")
        && tail.next().is_some_and(|s| s.starts_with('┌'))
    {
        return Some("Idle");
    }
    return Some("Unknown");
}
