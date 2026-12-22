//! Pure screen checks. The host alone owns leases, task guards and key delivery.
use crate::host::{activity_label, Snapshot};

pub(crate) struct ExitProtocol {
    pub key: u8,
    ready: fn(&Snapshot)->bool,
    confirm: Option<fn(&Snapshot)->bool>,
    pub diagnostic: Option<fn(&Snapshot)->Option<&'static str>>,
}

impl ExitProtocol {
    pub fn needs_confirmation(&self)->bool { self.confirm.is_some() }
}

pub(super) const CODEX: ExitProtocol = ExitProtocol {
    key: 4, ready: |s| editor("codex",s), confirm: None, diagnostic: None,
};
pub(super) const AGY: ExitProtocol = ExitProtocol {
    key: 3, ready: |s| editor("agy",s), confirm: Some(confirm_agy), diagnostic: Some(agy_editor_reason),
};
pub(super) const GROK: ExitProtocol = ExitProtocol {
    key: 4, ready: |s| grok_prompt(s,false), confirm: Some(|s| grok_prompt(s,true)), diagnostic: None,
};

pub(crate) fn protocol(kind:&str)->Option<&'static ExitProtocol>{
    let adapter=super::find(kind)?;
    if adapter.handoff!=super::Handoff::Managed {return None}
    adapter.exit.as_ref()
}

fn valid(s:&Snapshot)->bool{
    !s.hide_cursor && s.scroll==0 && s.cursor_position.is_some_and(|(r,c)|r>0 && r<s.rows && c<s.cols)
}

pub(crate) fn empty(kind:&str,s:&Snapshot)->bool{
    valid(s) && protocol(kind).is_some_and(|p|(p.ready)(s))
}

pub(crate) fn confirmed(kind:&str,s:&Snapshot)->bool{
    valid(s) && protocol(kind).and_then(|p|p.confirm).is_some_and(|check|check(s))
}

fn agy_editor_reason(shot:&Snapshot)->Option<&'static str>{
    let (row,col)=shot.cursor_position?;
    if shot.hide_cursor || shot.scroll!=0 || row==0 || row>=shot.rows || col<=2 || col>=shot.cols {return None}
    let mut parser=vt100::Parser::new(shot.rows,shot.cols,0);
    parser.process(&shot.data);
    let lines:Vec<_>=parser.screen().rows(0,shot.cols).collect();
    let i=usize::from(row);
    let rule=|line:&str|line.trim().chars().count()>=8 && line.trim().chars().all(|c|c=='\u{2500}');
    if !rule(&lines[i-1]) || !lines[i].trim_start().starts_with("> ") {return None}
    if lines[..i-1].iter().rev().find(|line|!line.trim().is_empty())
        .is_some_and(|line|line.trim_start().starts_with("Error")) {
        return Some("Check the AGY error above the editor and save any draft before retrying.")
    }
    Some("AGY editor may contain a draft. Check and save it before retrying.")
}

fn editor(kind: &str, shot: &Snapshot) -> bool {
    let Some((row, 2)) = shot.cursor_position else { return false };
    if shot.hide_cursor || shot.scroll != 0 || row == 0 || row >= shot.rows { return false }
    let mut parser = vt100::Parser::new(shot.rows, shot.cols, 0);
    parser.process(&shot.data);
    let screen = parser.screen();
    if activity_label(kind, screen) != "Idle" { return false }
    let lines: Vec<_> = screen.rows(0, shot.cols).collect();
    let i = usize::from(row);
    let rule = |line: &str| line.trim().chars().count() >= 8 && line.trim().chars().all(|c| c == '─');
    if lines.iter().rev().take(12).any(|v| {
        let v=v.to_ascii_lowercase();
        v.contains("esc to interrupt") || v.contains("working (") || v.contains("again to exit")
    }) { return false }
    if !rule(&lines[i-1]) {
        // NO_COLOR replaces the divider with whitespace. Require the full
        // checkpoint signature and the same live cursor in both views.
        return kind=="codex" && screen.cursor_position()==(row,2)
            && crate::host::codex_checkpoint_prompt(screen,true)
    }
    if kind=="codex" {
        return lines[i].trim() == "\u{203a} Ask Codex to do anything"
    }
    kind=="agy" && super::agy::idle(&lines[i]) && lines.get(i+1).is_some_and(|v| rule(v))
        && lines[i+2..].iter().any(|v| v.trim().starts_with("? for shortcuts"))
}

fn grok_prompt(shot:&Snapshot,confirm:bool)->bool {
    let Some((row,6))=shot.cursor_position else{return false};
    if shot.hide_cursor || shot.scroll!=0 || row==0 {return false}
    let mut p=vt100::Parser::new(shot.rows,shot.cols,0);
    p.process(&shot.data);
    let rows:Vec<_>=p.screen().rows(0,shot.cols).collect();
    let i=row as usize;
    if i+2>=rows.len() || !rows[i-1].trim().starts_with('┌')
        || rows[i].trim().trim_matches('│').trim()!=">"
        || !rows[i+1].trim().starts_with('└') {return false}
    let mut footer=rows[i+2..].iter().map(|s|s.trim()).filter(|s|!s.is_empty());
    let Some(line)=footer.next() else{return false};
    if footer.next().is_some(){return false}
    if confirm { line.eq_ignore_ascii_case("Ctrl+d:press again to quit") }
    else { activity_label("grok",p.screen())=="Idle" }
}

fn confirm_agy(shot:&Snapshot)->bool {
    let Some((row,2))=shot.cursor_position else{return false};
    let mut p=vt100::Parser::new(shot.rows,shot.cols,0);
    p.process(&shot.data);
    let lines:Vec<_>=p.screen().rows(0,shot.cols).collect();
    let i=row as usize;
    i>0 && i+2<lines.len() && super::agy::idle(&lines[i])
        && activity_label("agy",p.screen())=="Idle"
        && lines[i+1].trim().starts_with("────────")
        && lines[i+2].trim().to_ascii_lowercase().starts_with("press ctrl+c again to exit")
}
