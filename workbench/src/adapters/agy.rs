use super::{clean_menu_row, menu_rows, DeliveryIssue};

// Send distinct Windows down/up pairs so AGY owns the double-Esc rewind timer.
pub(super) const WINDOWS_ESCAPE: &[u8] = b"\x1b[27;1;27;1;0;1_\x1b[27;1;27;0;0;1_";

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

// ConPTY's ordinary text path drops smart quotes in the Windows AGY editor.
// Send only these characters as Unicode key-down records, preserving paste framing.
pub(super) fn windows_input(raw: &[u8]) -> std::borrow::Cow<'_, [u8]> {
    let Ok(text) = std::str::from_utf8(raw) else { return raw.into() };
    let quote = |c| matches!(c, '\u{2018}'|'\u{2019}'|'\u{201c}'|'\u{201d}');
    if !text.contains(quote) { return raw.into() }
    let mut out = String::with_capacity(raw.len());
    for ch in text.chars() {
        if quote(ch) {
            out.push_str(&format!("\x1b[0;0;{};1;0;1_", ch as u32));
        } else { out.push(ch) }
    }
    out.into_bytes().into()
}

#[test]
fn agy_quotes_keep_paste_boundaries() {
    assert_eq!(&*windows_input("\x1b[200~\u{201c}\u{4e2d}\u{201d}\x1b[201~".as_bytes()),
        "\x1b[200~\x1b[0;0;8220;1;0;1_\u{4e2d}\x1b[0;0;8221;1;0;1_\x1b[201~".as_bytes());
    assert_eq!(&*windows_input(b"\x1b[A"), b"\x1b[A");
}

// AGY displays running background jobs between the composer and shortcuts.
fn running_job(row: &str) -> bool {
    let Some(job) = row.trim().strip_prefix("● [") else { return false };
    let Some((clock, command)) = job.split_once("] ") else { return false };
    matches!(clock.as_bytes(), [b'0'..=b'2', b'0'..=b'9', b':', b'0'..=b'5', b'0'..=b'9',
        b':', b'0'..=b'5', b'0'..=b'9'])
        && command.strip_suffix(" running").is_some_and(|cmd| !cmd.trim().is_empty())
}

pub(super) fn ready(lines: &[String]) -> bool {
    let recent = &lines[lines.len().saturating_sub(20)..];
    let Some(index) = recent.iter().rposition(|row| row.trim_start().starts_with('>')) else { return false; };
    let footer = &recent[index + 1..];
    let footer = match footer {
        [job, shortcuts] if recent[index].trim() == ">" && running_job(job)
            && shortcuts.trim_start().starts_with("? for shortcuts")
            && shortcuts.contains("/tasks") => &footer[1..],
        _ => footer,
    };
    activity(recent)!=Some("Working") && idle(&recent[index])
        && footer.iter().all(|row| {
            let row = row.trim();
            row.starts_with("? for shortcuts") || row.starts_with("auto \u{00b7}")
                || row.starts_with("plan \u{00b7}") || row.starts_with("accept edits \u{00b7}")
        })
        && !recent.iter().any(|line| {
            let line = line.trim().to_ascii_lowercase();
            line.starts_with("working (") || line.contains("esc to interrupt")
        })
}

#[test]
fn background_job_requires_idle_composer_and_task_footer() {
    let check = |prompt: &str, job: &str, footer: &str| ready(&[prompt.into(), job.into(), footer.into()]);
    let job = "  ● [23:15:12] node.exe publisher.mjs --publish running";
    let footer = "? for shortcuts    auto · 1 task(s) · /tasks";
    assert!(check(">", job, footer));
    assert!(!check("> draft", job, footer));
    assert!(!check(">", job, "? for shortcuts"));
    assert!(!check(">", "Approve command?", footer));
    assert!(!check(">", "● [23:15:12] esc to interrupt running", footer));
}
