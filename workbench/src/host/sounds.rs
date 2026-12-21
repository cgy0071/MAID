use super::notifications::Cue;

pub(super) fn dispatch(events: &[Cue], mute: &std::path::Path, play: impl FnOnce(Cue)) {
    if events.is_empty() || !matches!(mute.try_exists(), Ok(false)) { return; }
    // Apply channel preferences before coalescing. A muted approval must
    // not silence another window's completion in the same poll.
    for (cue, suffix) in [(Cue::Approval, "approval"), (Cue::Finished, "finished")] {
        if events.contains(&cue) && matches!(mute.with_extension(suffix).try_exists(), Ok(false)) {
            play(cue);
            return;
        }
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
fn live_preferences_filter_before_priority() -> std::io::Result<()> {
    let root = std::env::temp_dir().join(format!("maid-sound-policy-{}", crate::test_run_id()));
    std::fs::create_dir(&root)?;
    let mute = root.join("mute-sounds");
    let batch = [Cue::Finished, Cue::Approval, Cue::Finished];
    let mut played = Vec::new();
    let mut poll = |events: &[Cue]| dispatch(events, &mute, |cue| played.push(cue));
    std::fs::write(mute.with_extension("finished"), "")?;
    poll(&batch);
    poll(&[Cue::Finished]);
    std::fs::write(mute.with_extension("approval"), "")?;
    poll(&batch);
    std::fs::remove_file(mute.with_extension("finished"))?;
    poll(&batch);
    std::fs::write(&mute, "")?;
    poll(&batch);
    std::fs::remove_file(&mute)?;
    std::fs::remove_file(mute.with_extension("approval"))?;
    poll(&[]);
    poll(&batch);
    assert_eq!(played, [Cue::Approval, Cue::Finished, Cue::Approval]);
    std::fs::remove_dir(root)
}

#[test]
fn simultaneous_transitions_play_only_the_approval_sound() {
    let mute = std::env::temp_dir().join(format!("maid-audio-{}", crate::test_run_id()));
    let mut played = Vec::new();
    dispatch(&[Cue::Finished, Cue::Approval, Cue::Finished], &mute, |cue| played.push(cue));
    dispatch(&[], &mute, |cue| played.push(cue));
    assert_eq!(played, [Cue::Approval]);
}
