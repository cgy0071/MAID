    use super::*;
    #[cfg(windows)]
    #[test]
    fn host_tracks_launch_and_consumes_muted_transitions() -> anyhow::Result<()> {
        use super::super::{Hub, init_task_ledger};
        let db = rusqlite::Connection::open_in_memory()?;
        init_task_ledger(&db)?;
        let mut hub = Hub { db: Some(db), ..Default::default() };
        let cwd = std::env::temp_dir();
        let mute = cwd.join(format!("maid-mute-{}", crate::test_run_id()));
        let target = hub.op(1, serde_json::json!({"op":"create","kind":"shell",
            "cwd":cwd,"rows":20,"cols":100}))?;
        let id = target["id"].as_str().unwrap();
        let e = hub.entries.get_mut(id).unwrap();
        e.info.kind = "codex".into();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        // ConPTY can deliver the banner and prompt in separate reads. Finish
        // startup before replacing the shell screen with synthetic Codex frames.
        loop {
            let screen = e.session.parser.lock().unwrap().screen().contents();
            if screen.contains("MAID local shell ready.") && screen.trim_end().ends_with('>') {
                break;
            }
            anyhow::ensure!(std::time::Instant::now() < deadline, "shell startup timeout");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let mut monitor = Monitor::default();
        let mut tick = |hub: &Hub, frame: &str, ticks: usize| {
            let s = &hub.entries[id].session;
            let mut parser = s.parser.lock().unwrap();
            parser.process(b"\x1b[2J\x1b[H");
            parser.process(frame.as_bytes());
            s.generation.fetch_add(1, Ordering::Release);
            drop(parser);
            let mut played = Vec::new();
            for _ in 0..ticks {
                super::super::sounds::dispatch(&monitor.poll(&hub.entries), &mute, |cue| played.push(cue));
            }
            played
        };
        let busy = "Working (esc to interrupt)";
        let idle = "\u{203a} Ask Codex to do anything";
        let approval = "Allow the maid_receipts MCP server to run tool \"reply\"?\r\n2. Allow for this session";
        assert!(tick(&hub, busy, 3).is_empty());
        hub.entries.get_mut(id).unwrap().launch_id.push('x');
        assert!(tick(&hub, idle, 8).is_empty());
        assert_eq!(tick(&hub, approval, 6), [Cue::Approval]);
        assert!(tick(&hub, approval, 5).is_empty());
        std::fs::write(&mute, "")?;
        assert!(tick(&hub, busy, 3).is_empty());
        let muted = tick(&hub, idle, 6);
        std::fs::remove_file(&mute)?;
        assert!(muted.is_empty());
        assert!(tick(&hub, idle, 6).is_empty());
        assert!(tick(&hub, busy, 3).is_empty());
        assert_eq!(tick(&hub, idle, 8), [Cue::Finished]);
        assert!(tick(&hub, busy, 3).is_empty());
        hub.entries.get_mut(id).unwrap().interrupt = Some(std::time::Instant::now());
        assert!(tick(&hub, idle, 5).is_empty());
        hub.entries.get_mut(id).unwrap().interrupt = None;
        assert!(tick(&hub, idle, 6).is_empty());
        assert_eq!(tick(&hub, approval, 3), [Cue::Approval]);
        hub.entries.get_mut(id).unwrap().interrupt = Some(std::time::Instant::now());
        assert!(tick(&hub, approval, 3).is_empty());
        hub.entries.get_mut(id).unwrap().interrupt = None;
        assert!(tick(&hub, approval, 3).is_empty());
        let records = monitor.recent(&hub.entries[id]);
        assert_eq!(records[0]["kind"], "approval");
        assert_eq!(records[1]["kind"], "finished"); // muted
        assert_eq!(records[2]["sequence"], 3);
        assert_eq!(records[3]["sequence"], 4);
        assert_eq!(records[3]["kind"], "approval");
        hub.entries.get_mut(id).unwrap().launch_id.push('y');
        assert_eq!(monitor.recent(&hub.entries[id]), serde_json::json!([]));
        Ok(())
    }
    fn run(labels: &[&'static str]) -> Vec<Cue> {
        let mut watch = Watch::default();
        labels.iter().filter_map(|s| watch.observe(s)).collect()
    }
    #[test]
    fn finish_once_after_stable_idle() {
        assert_eq!(run(&["Idle","Idle","Idle","Idle","Working","Idle","Working",
            "Unknown","Idle","Idle","Idle","Idle","Idle","Idle"]), [Cue::Finished]);
    }
    #[test]
    fn approval_rearms_only_after_leaving_prompt() {
        assert_eq!(run(&["Working","Approval","Approval","Approval","Unknown","Approval",
            "Approval","Working","Working","Approval","Approval","Idle","Idle","Idle","Idle"]),
            [Cue::Approval, Cue::Approval]);
    }
    #[test]
    fn approval_redraw_does_not_signal_completion() {
        assert_eq!(run(&["Approval","Approval","Working","Idle","Idle","Idle","Idle"]),
            [Cue::Approval]);
        assert_eq!(run(&["Approval","Approval","Working","Working","Idle","Idle","Idle","Idle"]),
            [Cue::Approval, Cue::Finished]);
    }
    #[test]
    fn blockers_are_not_approvals_or_completion() {
        for label in ["Error","Needs input","Occupied","Shell","Exited"] {
            assert!(run(&["Working",label,label,"Idle","Idle","Idle","Idle"]).is_empty());
        }
    }
