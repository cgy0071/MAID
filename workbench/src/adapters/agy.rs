use super::{clean_menu_row, menu_rows, DeliveryIssue};

pub(super) fn idle(row: &str) -> bool {
    let row = row.trim();
    row == ">" || row.starts_with("> Auto mode:") || row.starts_with("> Plan mode:")
        || row.starts_with("> Accept edits mode:")
}

pub(super) fn blocker(rows: &[String]) -> Option<DeliveryIssue> {
    if let Some(issue) = agy_onboarding_hint(rows) { return Some(issue); }
    let rows = super::recent(rows);
    let text = menu_rows(rows, idle);
    if super::ordered(&text, "do you trust the contents of this project?", "yes, i trust this folder") {
        return Some(DeliveryIssue::Trust);
    }
    if approval(rows) { return Some(DeliveryIssue::Approval); }
    agy_eligibility_error(rows).then_some(DeliveryIssue::Eligibility)
}

fn approval(rows: &[String]) -> bool {
    let tail = rows.iter().rev().collect::<Vec<_>>();
    // Newest first: choices and cancellation belong to the current
    // prompt only when they occur after its most recent question.
    tail.iter().position(|s|s.trim().eq_ignore_ascii_case("Run this command?")).is_some_and(|i|{
        let menu=&tail[..i];
        !menu.iter().any(|s|matches!(s.trim().to_ascii_lowercase().trim_end_matches('.'),"command canceled"|"command cancelled"))
        && ["yes, run command","no, cancel"].iter().all(|v|menu.iter().any(|s|s.to_ascii_lowercase().contains(v)))
    })
}

fn agy_eligibility_error(rows: &[String]) -> bool {
    let mut returned_to_prompt = false;
    for row in rows.iter().rev().take(8) {
        let line = row.trim();
        if idle(line) {
            if returned_to_prompt { return false; }
            returned_to_prompt = true;
        } else if line.starts_with('>') || line.to_ascii_lowercase().contains("esc to interrupt") {
            // A new turn or in-progress request supersedes the failed request.
            return false;
        }
        let line = line.trim_start_matches(['\u{2715}', '\u{2716}', '\u{2022}', '\u{23bf}', '\u{26a0}', '\u{fe0f}', ' '])
            .to_ascii_lowercase();
        let detail = line.strip_prefix("error:").map(str::trim_start).unwrap_or(&line);
        if detail.strip_prefix("eligibility check failed").is_some_and(|suffix|
            suffix.is_empty() || suffix.starts_with([':', '.', ' ', '('])) {
            return true;
        }
    }
    false
}

fn agy_onboarding_hint(rows: &[String]) -> Option<DeliveryIssue> {
    // First-run pages can fill the entire terminal with a theme preview or
    // policy text. Require both an on-screen heading and its matching affordance.
    let rows = rows.iter().rposition(|row| idle(row))
        .map_or(rows, |index| &rows[index + 1..]);
    for (index, row) in rows.iter().enumerate().rev() {
        let heading = row.trim();
        if heading == "Terms of Service & Data Use"
            && rows[index + 1..].iter().any(|line| line.contains("Privacy Policy:")
                || line.contains("I agree to help improve Antigravity CLI")) {
            return Some(DeliveryIssue::Consent);
        }
        if heading.starts_with("Choose your color scheme:")
            && rows[..index].iter().any(|line| line.trim() == "Welcome to Antigravity CLI!")
            && rows[index + 1..].iter().any(|line| clean_menu_row(line).starts_with("terminal")) {
            return Some(DeliveryIssue::Theme);
        }
    }
    None
}

pub(super) fn busy_footer(rows: &[String]) -> bool {
    for row in rows.iter().rev().take(6) {
        let text=row.trim().to_ascii_lowercase();
        if text.starts_with('>') || text.starts_with("? for shortcuts"){break}
        if text.starts_with("esc to cancel") || text.starts_with("esc to stop"){return true}
    }
    false
}

pub(super) fn activity(rows: &[String]) -> Option<&'static str> {
    busy_footer(rows).then_some("Working")
}
