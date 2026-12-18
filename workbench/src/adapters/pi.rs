use super::DeliveryIssue;

pub(super) fn blocker(tail: &[&String]) -> Option<DeliveryIssue> {
    if tail.iter().take(8).any(|s|s.trim_start().starts_with("No models available. Use /login")
        || s.trim_start().starts_with("Warning: No models available. Use /login")) {return Some(DeliveryIssue::NoModels)}
    else if tail.iter().any(|s|s.trim_start().to_ascii_lowercase().starts_with("error") && s.contains("model_not_found")) {Some(DeliveryIssue::MissingModel)}
    else {None}
}
