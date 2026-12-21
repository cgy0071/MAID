use super::notifications::Cue;

pub(super) fn dispatch(events: &[Cue], mute: &std::path::Path, play: impl FnOnce(Cue)) {
    if let Some(&cue) = events.iter().max() {
        if matches!(mute.try_exists(), Ok(false)) { play(cue); }
    }
}

#[cfg(windows)]
pub(super) fn play(cue: Cue) {
    #[link(name = "user32")]
    extern "system" { fn MessageBeep(kind: u32) -> i32; }
    // Windows queues the configured system sound asynchronously.
    unsafe { MessageBeep(match cue { Cue::Finished => 0x40, Cue::Approval => 0x30 }); }
}

#[cfg(not(windows))]
pub(super) fn play(_: Cue) {}

#[test]
fn simultaneous_transitions_play_only_the_approval_sound() {
    let mute = std::env::temp_dir().join(format!("maid-audio-{}", crate::test_run_id()));
    let mut played = Vec::new();
    dispatch(&[Cue::Finished, Cue::Approval, Cue::Finished], &mute, |cue| played.push(cue));
    dispatch(&[], &mute, |cue| played.push(cue));
    assert_eq!(played, [Cue::Approval]);
}
