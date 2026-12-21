use super::DeliveryIssue;

pub(super) fn blocker(rows: &[String]) -> Option<DeliveryIssue> {
    let rows = super::recent(rows);
    let tail = rows.iter().rev().collect::<Vec<_>>();
        let recent=|needle:&str|tail.iter().take(10).any(|s|s.to_ascii_lowercase().contains(needle));
        if (recent("add a model provider") && recent("skip this step"))
            || (recent("\u{6dfb}\u{52a0}\u{6a21}\u{578b}\u{63d0}\u{4f9b}\u{65b9}") && recent("\u{8df3}\u{8fc7}\u{8fd9}\u{4e00}\u{6b65}"))
            || (recent("choose an account to sign in") && recent("not signed in"))
        {return Some(DeliveryIssue::Setup)}
        if tail.iter().take(7).any(|s|{
            let line=s.trim_start_matches(|c:char|c.is_whitespace() || matches!(c,'\u{25cf}'|'\u{2717}'|'\u{2502}')).to_ascii_lowercase();
            line.starts_with("starting dsh\u{2026}") || line.starts_with("dsh did not start")
                || line.starts_with("[dsh-tui] dsh profile exited")
        }) {return Some(DeliveryIssue::Starting)}
        if tail.iter().take(8).any(|s|{
            let line=s.trim().to_ascii_lowercase();
            line.contains("turn error") && line.contains("no api key for provider route")
        }) {return Some(DeliveryIssue::MissingProvider)}
    None
}

// DSH can print a launcher notice well before its interactive editor exists.
// An explicit Ready is still required; this predicate can only delay delivery.
pub(super) fn dsh_editor_visible(screen:&str)->bool{
    // Inspect the last editor, including continuation rows. A transcript can
    // still contain an earlier empty prompt above the current draft.
    let mut below=Vec::new();
    for line in screen.lines().rev(){
        let row=line.trim();
        for (edge,end) in [('│','│'),('┃','┃'),('⌸','⛶')] {
            let Some(value)=row.strip_prefix(edge).and_then(|s|s.strip_suffix(end))
                .and_then(|s|s.trim().strip_prefix('❯')) else{continue};
            if !matches!(value.trim(),""|"说点什么，或输入 / 看命令…"|"Say something, or type / for commands…"){return false}
            for &next in below.iter().rev(){
                let next:&str=next;
                if next.starts_with(['╰','└','┗']){return true}
                if !next.strip_prefix(edge).and_then(|s|s.strip_suffix(end)).is_some_and(|s|s.trim().is_empty()){return false}
            }
            return false
        }
        below.push(row);
    }
    false
}

#[test]
fn dsh_launcher_is_not_a_task_destination_until_the_editor_is_visible(){
    assert!(!dsh_editor_visible(""));
    assert!(dsh_editor_visible("╭────────╮\n⌸ ❯     ⛶\n╰────────╯"));
    assert!(!dsh_editor_visible("╭────────╮\n⌸ ❯ draft ⛶\n╰────────╯"));
    assert!(!dsh_editor_visible("╭────────╮\n⌸ ❯     ⛶\n│ draft │\n╰────────╯"));
    assert!(!dsh_editor_visible("[dsh-tui] note: the profile is already v0.19.0"));
    assert!(!dsh_editor_visible("❯ shell prompt"));
    assert!(dsh_editor_visible("╭────────╮\n│ ❯ 说点什么，或输入 / 看命令… │\n╰────────╯"));
}

#[test]
fn dsh_does_not_append_to_existing_or_multiline_drafts(){
    let idle="│ ❯ Say something, or type / for commands… │\n╰────╯";
    assert!(dsh_editor_visible(idle));
    for draft in ["│ ❯ unfinished │\n╰────╯","│ ❯   │\n│ continuation │\n╰────╯","│ ❯   │"]{
        assert!(!dsh_editor_visible(&format!("{idle}\n{draft}")));
    }
}
