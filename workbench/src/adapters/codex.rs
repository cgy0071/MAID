use super::{clean_menu_row, menu_rows, DeliveryIssue};

pub(super) fn idle(row: &str) -> bool {
    row.trim() == "\u{203a} Ask Codex to do anything"
}

pub(super) fn blocker(rows: &[String]) -> Option<DeliveryIssue> {
    let text = menu_rows(rows, idle);
    if crate::occupied::codex_lock(text.iter().map(String::as_str)) {
        return Some(DeliveryIssue::Occupied);
    }
    let menu = |heading: fn(&str) -> bool, choices: &[&str]| {
        let Some(start) = text.iter().rposition(|row| heading(row)) else { return false; };
        let mut after = text[start + 1..].iter();
        choices.iter().all(|choice| after.any(|row| row == choice ||
            (*choice == "1. update now" && row.starts_with("1. update now (runs "))))
    };
    if menu(|row| row == "update available" || row == "update available!"
            || row.strip_prefix("update available").is_some_and(|rest|
                rest.trim_start_matches(['!', ':', ' ', '\u{b7}']).starts_with(|c: char| c.is_ascii_digit())),
            &["1. update now", "2. skip"]) {
        return Some(DeliveryIssue::Update);
    }
    approval(super::recent(rows)).then_some(DeliveryIssue::Approval)
}

pub(super) const APPROVAL_KEYS: &[&[u8]] = &[b"\r", b"\x1b[A", b"\x1b[B", b"1", b"2", b"3"];

fn approval(rows: &[String]) -> bool {
    let current = rows.iter().rposition(|row| idle(row))
        .map_or(rows, |i| &rows[i + 1..]);
    let current: Vec<_> = current.iter().map(|row| clean_menu_row(row).to_ascii_lowercase()).collect();
    let legacy = "allow the maid_receipts mcp server to run tool";
    current.iter().rposition(|row| row.starts_with(legacy) || row.starts_with("calling "))
        .is_some_and(|i| {
            let choices = &current[i + 1..];
            let titled_question = current[i].starts_with(legacy);
            if !titled_question && current[i] != "calling maid_receipts.reply" { return false; }
            if titled_question && choices.iter().any(|row| row.contains("allow for this session")) {
                return true;
            }
            let mut choices = choices.iter();
            ["1. allow", "2. cancel", "enter to submit"].into_iter()
                .all(|prefix| choices.any(|row| row.starts_with(prefix)))
        })
}

pub(super) fn ready(lines: &[String]) -> bool {
    super::latest_composer_empty("codex", lines)
        && !lines.iter().any(|line| {
            let line = line.to_ascii_lowercase();
            line.contains("esc to interrupt") || line.contains("working (")
        })
}
