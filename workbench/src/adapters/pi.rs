use super::DeliveryIssue;

pub(super) fn blocker(rows: &[String]) -> Option<DeliveryIssue> {
    let rows = super::recent(rows);
    let text = super::menu_rows(rows, |_| false);
    if super::ordered(&text, "trust project folder?", "do not trust (this session only)") {
        return Some(DeliveryIssue::Trust);
    }
    let tail = rows.iter().rev().collect::<Vec<_>>();
    if tail.iter().take(8).any(|s|s.trim_start().starts_with("No models available. Use /login")
        || s.trim_start().starts_with("Warning: No models available. Use /login")) {return Some(DeliveryIssue::NoModels)}
    else if tail.iter().any(|s|s.trim_start().to_ascii_lowercase().starts_with("error") && s.contains("model_not_found")) {Some(DeliveryIssue::MissingModel)}
    else {None}
}
