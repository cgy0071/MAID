pub const GUIDE: &str = "Occupied: close the original Codex chat, then press R in typing mode.";

pub fn codex_lock<'a>(rows: impl Iterator<Item=&'a str>) -> bool {
    let text: String = rows.flat_map(str::chars).filter(|c| !c.is_whitespace())
        .map(|c| c.to_ascii_lowercase()).collect();
    let Some((_, tail)) = text.rsplit_once("thisconversationisopeninanotherapp") else {return false};
    tail.contains("closeitthereandpressrtocontinuehere")
        && !tail.contains('\u{203a}') && !tail.contains("esctointerrupt")
}

#[test]
fn only_live_codex_retry_menu_is_occupied() {
    let rows=["This conversation is open in another app", "Close it there and press R to", "continue here."];
    assert!(codex_lock(rows.into_iter()));
    assert!(!codex_lock(rows[..1].iter().copied()));
    assert!(!codex_lock(rows.into_iter().chain(["\u{203a} Draft"])));
}
