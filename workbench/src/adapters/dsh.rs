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
