mod occupied;
mod update;
mod upgrade;
mod switch_host;
mod receipt_tool;
mod startup;
mod external;
mod transcript;
mod host;
mod m2_probe;
mod ui;
mod adapters;
mod session;
mod history;
mod projects;
mod ledger;
mod project_skill;
use anyhow::{bail, ensure, Context, Result};
use crossterm::{event::{self, Event, KeyCode, KeyEventKind}, execute, terminal::*};
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use ratatui::{backend::CrosstermBackend, style::{Color, Modifier, Style}, text::Line,
              widgets::{Block, Borders, List, ListItem, ListState}, Terminal};
use serde::Deserialize;
use std::{env, io::{self, IsTerminal, Read}, sync::mpsc, thread, time::Duration};

#[derive(Deserialize)]
struct Workspace { schema: String, secretary: Conversation, projects: Vec<Project> }
#[derive(Deserialize)]
struct Project { name: String, conversations: Vec<Conversation> }
#[derive(Deserialize)]
struct Conversation { name: String, status: String, #[serde(default)] role: Option<String> }

fn plain(value: &str) -> String {
    value.chars().filter(|c| !c.is_control()).collect()
}
fn rows(data: &str) -> Result<Vec<String>> {
    let w: Workspace = serde_json::from_str(data)?;
    ensure!(w.schema == "maid.workspace.v1", "Unknown workspace format");
    let mut out = vec![format!("Secretary: {} | {}", plain(&w.secretary.name), plain(&w.secretary.status))];
    for p in w.projects {
        out.push(format!("Project: {}", plain(&p.name)));
        for c in p.conversations {
            out.push(format!("  {} | {} | {}", plain(&c.name), plain(&c.status),
                             plain(c.role.as_deref().unwrap_or("unassigned"))));
        }
    }
    Ok(out)
}

struct Restore;
impl Drop for Restore {
    fn drop(&mut self) {
        let _ = execute!(io::stdout(), crossterm::cursor::Show, LeaveAlternateScreen);
        let _ = disable_raw_mode();
    }
}
fn browse(items: &[String]) -> Result<()> {
    if !io::stdout().is_terminal() || !io::stdin().is_terminal() {
        println!("{}", items.join("\n")); return Ok(());
    }
    enable_raw_mode()?;
    let _guard = Restore;
    execute!(io::stdout(), EnterAlternateScreen)?;
    let mut term = Terminal::new(CrosstermBackend::new(io::stdout()))?;
    let mut list = ListState::default().with_selected(Some(0));
    loop {
        term.draw(|f| {
            let style = if env::var_os("NO_COLOR").is_some() {
                Style::default().add_modifier(Modifier::REVERSED)
            } else { Style::default().fg(Color::Black).bg(Color::Cyan) };
            let widget = List::new(items.iter().map(|v| ListItem::new(Line::from(v.as_str()))))
                .block(Block::default().borders(Borders::ALL).title("MAID | Read only | Up / Down | Q quit"))
                .highlight_style(style).highlight_symbol("> ");
            f.render_stateful_widget(widget, f.area(), &mut list);
        })?;
        if let Event::Key(k) = event::read()? {
            if k.kind == KeyEventKind::Release {continue}
            let i = list.selected().unwrap_or(0);
            match k.code {
                KeyCode::Up => list.select(Some(i.saturating_sub(1))),
                KeyCode::Down => list.select(Some((i+1).min(items.len()-1))),
                KeyCode::Char('q') | KeyCode::Esc => break,
                _ => {}
            }
        }
    }
    Ok(())
}

// The smoke path launches only this binary's fixed, short-lived fixture.
fn smoke() -> Result<()> {
    let pair = native_pty_system().openpty(PtySize {rows: 12, cols: 40, pixel_width: 0, pixel_height: 0})?;
    let mut cmd = CommandBuilder::new(env::current_exe()?);
    cmd.arg("--fixture-child");
    let mut reader = pair.master.try_clone_reader()?;
    let mut child = pair.slave.spawn_command(cmd)?;
    drop(pair.slave);
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut parser = vt100::Parser::new(12, 40, 0);
        let mut buf = [0; 1024];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 { break; }
            parser.process(&buf[..n]);
            if parser.screen().contents().contains("MAID-PTY-END") {
                let _ = tx.send(()); break;
            }
        }
    });
    if rx.recv_timeout(Duration::from_secs(5)).is_err() {
        let _ = child.kill(); let _ = child.wait(); bail!("Synthetic PTY marker missing");
    }
    ensure!(child.wait()?.success(), "Synthetic PTY child failed");
    println!("PASS synthetic PTY output parsed"); Ok(())
}
fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        Some("--client-startup-smoke") => m2_probe::clients(),
        Some("--receipt-tool")=>receipt_tool::serve(),
        Some("reply")=>{let id=args.next().ok_or_else(||anyhow::anyhow!("Usage: maid reply TASK_ID SUMMARY"))?;let msg=args.collect::<Vec<_>>().join(" ");let state=env::var("MAID_REPLY_STATE").map_err(|_|anyhow::anyhow!("No MAID host location in this tool shell (MAID_REPLY_STATE). Reply was not recorded."))?;let token=env::var("MAID_REPLY_TOKEN").map_err(|_|anyhow::anyhow!("No MAID window credential in this tool shell (MAID_REPLY_TOKEN). Reply was not recorded."))?;host::Host::negotiated_existing(std::path::Path::new(&state)).context("Original host unavailable; reply was not recorded")?.reply(&id,&msg,&token)?;println!("Reply recorded.");Ok(())},
        Some("--m4-queue-smoke")=>m2_probe::queue_loop(),
        Some("--m4-send-smoke") => m2_probe::task_send(),
        Some("--m3-smoke") => m2_probe::lifecycle(),
        Some("--m2-smoke") => m2_probe::verify(),
        Some("--m2-probe-phase") => m2_probe::phase(&args.next().unwrap_or_default(), std::path::Path::new(&args.next().ok_or_else(||anyhow::anyhow!("Missing state directory"))?)),
        Some("msg") => host::bridge::msg(args.collect()),
        Some("bridge") => host::bridge::cli(),
        Some("--recovery")=>{
            ensure!(args.next().is_none(),"Usage: maid --recovery");
            let index=startup::resolve_index(&env::current_exe()?,None,true)?.0;
            switch_host::recovery(&startup::installed_host_state(&index)?,io::stdin().is_terminal())
        },
        Some("--upgrade-host") => {
            let check = match args.next().as_deref() {
                None => false,
                Some("--manage") if args.next().is_none() => {
                    ensure!(io::stdin().is_terminal() && io::stdout().is_terminal(),"Open upgrade management in a terminal");
                    let index=startup::installed_index(&env::current_exe()?)?;
                    return switch_host::manage(&startup::installed_host_state(&index)?)
                }
                Some("--stage-ready") if args.next().is_none() => {
                    let index=startup::installed_index(&env::current_exe()?)?;
                    return switch_host::stage_ready(&startup::installed_host_state(&index)?)
                }
                Some("--check") if args.next().is_none() => true,
                _ => bail!("Usage: maid --upgrade-host [--check | --manage | --stage-ready]"),
            };
            let index=startup::installed_index(&env::current_exe()?)?;
            switch_host::run(&startup::installed_host_state(&index)?,check)
        },
        Some("--prepare-host-upgrade") => {
            let index=startup::installed_index(&env::current_exe()?)?;
            let state=startup::installed_host_state(&index)?;
            host::Host::prepare_upgrade(&state)
        },
        Some("--retire-idle-host") => {
            let state = args.next().context("Missing host state directory")?;
            let state = std::path::Path::new(&state);
            let h = host::Host::negotiated_existing(state)?;
            if h.skew {
                let deadline=std::time::Instant::now()+std::time::Duration::from_secs(4);
                loop {
                    if h.retire_if_safe(state, &h.list()?)? {
                        println!("Previous host retired safely. Saved conversations reopen on the next MAID launch.");
                        break;
                    }
                    if std::time::Instant::now()>=deadline {
                        println!("Kept the previous host: live conversations, input or unfinished work still need it.");
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(180));
                }
            }
            Ok(())
        },
        Some("--native-host") => {
            if let Some(path)=env::var_os("MAID_HOST_INDEX"){host::bridge::configure_index(std::path::Path::new(&path))?;}
            if let Some(path)=env::var_os("MAID_HOST_ROLES_DB"){
                host::bridge::configure(std::path::Path::new(&path))?;
            }
            host::serve(std::path::Path::new(&args.next().ok_or_else(|| anyhow::anyhow!("Missing state directory"))?))
        },
        Some("--fixture-child") => { println!("\x1b[38;2;30;160;160mMAID-PTY-END\x1b[0m"); Ok(()) },
        Some("--pty-smoke") => smoke(),
        Some("--workspace") => browse(&rows(&std::fs::read_to_string(args.next().ok_or_else(|| anyhow::anyhow!("Missing JSON path"))?)?)?),
        Some("--clients") => { adapters::report(); Ok(()) },
        Some("--diagnose") => {
            let exe=env::current_exe()?;
            let index=startup::resolve_index(&exe,None,true)?.0;
            println!("MAID {}\nBinary: {}\nProject index: {} ({})",env!("CARGO_PKG_VERSION"),exe.display(),index.display(),if index.is_file(){"present"}else{"missing"});
            let state=startup::installed_host_state(&index)?;
            match host::Host::negotiated_existing(&state) {
                Ok(h)=>{
                    let mut rows=h.list()?;
                    switch_host::label_windows(&mut rows,true);
                    println!("Host: {} | {} live",h.warning().unwrap_or("compatible"),rows.iter().filter(|w|w.alive).count());
                    println!("Running host version: {}",h.version);
                    if h.skew {
                        for (id,why) in h.upgrade_blockers()? {
                            let row=rows.iter().find(|w|w.id==id);
                            println!("  {} - {}", row.map_or(id.as_str(),|w|&w.name),
                                match row {
                                    Some(w) if why==host::UpgradeBlocker::AwaitingClientCheckpoint=>match switch_host::checkpoint_wait(&h,w){Some(reason)=>reason,None=>continue},
                                    Some(w)=>why.for_client(&w.kind),
                                    None=>why.message()
                                });
                        }
                    }
                },
                Err(e)=>println!("Host unavailable: {e}"),
            }
            Ok(())
        }
        Some("--secretary-guide") => {
            let language = args.next().unwrap_or_else(|| "zh-CN".into());
            let guide = match language.to_ascii_lowercase().as_str() {
                "en" => include_str!("secretary-guide.en.md"),
                "zh" | "zh-cn" => include_str!("secretary-guide.zh-CN.md"),
                _ => bail!("Usage: maid --secretary-guide [en|zh-CN]"),
            };
            if args.next().is_some() { bail!("Usage: maid --secretary-guide [en|zh-CN]") }
            print!("{guide}");
            Ok(())
        },
        Some("--version"|"-V")=>{println!("MAID {}",env!("CARGO_PKG_VERSION"));Ok(())},
        Some("--help" | "-h") => { println!("MAID {} - Windows workbench\nmaid [--demo | --index FILE] [--roles-db FILE]\nmaid --secretary-guide [en|zh-CN] (troubleshooting guide, default zh-CN)\nmaid --clients (local discovery and capabilities)\nmaid --pty-smoke | --version | --diagnose (show active installation and index)\nmaid reply TASK_ID SUMMARY (inside the receiving session)\nmaid msg --help (contacts, send, lookup, AGY MCP setup)\nmaid bridge (one JSON request on stdin inside MAID: help, window_context, role, set_role, secretary-only workspace_status and secretary_note; workflow operations require resume)\n\nUpdates (run in a separate terminal)\n{UPDATE_HELP}\nmaid --upgrade-host --stage-ready (stage eligible windows)\n\nInstaller maintenance: --prepare-host-upgrade | --retire-idle-host STATE\nOptional Python workflow: doctor, study, request, board, inbox, register, runs, shared, direct.\nNo arguments: open saved projects. Press ? for controls.",env!("CARGO_PKG_VERSION")); Ok(()) },
        first => {
            let mut rest: Vec<_> = first.map(String::from).into_iter().chain(args).collect();
            if let Some(command)=rest.first(){if !command.starts_with("-") || command=="--thread"{return startup::legacy(&env::current_exe()?, &rest);}}
            let default_launch=rest.is_empty();
            let mut demo=false;
            let mut index = None;
            let mut db = None;
            while !rest.is_empty() {
                let flag = rest.remove(0);
                if flag=="--demo"{demo=true;continue;}
                ensure!(!rest.is_empty(), "Missing value for {}", flag);
                let path = std::path::PathBuf::from(rest.remove(0));
                match flag.as_str() {
                    "--index" => index = Some(path),
                    "--roles-db" => db = Some(path),
                    _ => bail!("Unknown option: {}. Try --help.", flag),
                }
            }
            ensure!(io::stdin().is_terminal() && io::stdout().is_terminal(), "Open the workbench in a terminal.");
            let (index,roles,sandbox)=startup::paths(&env::current_exe()?,index,db,demo)?;
            std::fs::create_dir_all(&sandbox)?;
            let projects = projects::load(&index)?;
            let state=startup::state_for_index(&index,&sandbox);
            std::fs::create_dir_all(&state)?;
            if default_launch && startup::open_previous(&state,&index,&roles)? {return Ok(())}
            startup::sources(&env::current_exe()?,&state,demo,&projects)?;
            host::bridge::configure_index(&index)?;
            host::bridge::configure(&roles)?;
            ui::run(projects,&roles, &std::path::absolute(&index)?, &state,demo)

        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn installer_resolves_the_configured_index_without_initializing_it() -> Result<()> {
        let root=std::env::temp_dir().join(format!("maid-install-index-{}",std::process::id()));
        let installs=root.join("installed");
        let data=root.join("data");
        std::fs::create_dir_all(&installs)?;
        std::fs::create_dir_all(&data)?;
        let config=data.join("workbench.json");
        std::fs::write(&config,serde_json::json!({"index":"custom.json"}).to_string())?;
        std::fs::write(installs.join("maid-install.json"),serde_json::json!({"index":root.join("old.json"),"config":config}).to_string())?;
        let chosen=startup::installed_index(&installs.join("maid.exe"))?;
        assert_eq!(chosen,data.join("custom.json"));
        assert!(!chosen.exists());
        assert!(!startup::installed_host_state(&chosen)?.exists());
        Ok(())
    }
    #[test] fn shared_fixture() {
        let r = rows(include_str!("../fixtures/workbench-example.json")).unwrap();
        assert!(r[0].starts_with("Secretary: ")); assert!(r.iter().any(|x| x.starts_with("  ")));
    }
    #[test] fn unsafe_controls_not_rendered() {
        assert!(!plain("name\x1b[2J\n").chars().any(|c| c.is_control()));
    }
    #[test] fn screen_preserves_wide_and_truecolor() {
        let mut p = vt100::Parser::new(3, 20, 0);
        p.process("\x1b[38;2;1;2;3m中X".as_bytes());
        assert!(p.screen().cell(0, 0).unwrap().is_wide());
        assert_eq!(p.screen().cell(0, 2).unwrap().contents(), "X");
        assert_eq!(p.screen().cell(0, 2).unwrap().fgcolor(), vt100::Color::Rgb(1,2,3));
    }
}

const UPDATE_HELP: &str = "Installed launcher (maid.cmd only)
  maid update          Update on the current channel
  maid install stable  Switch to stable
  maid install preview Switch to preview
Background host
  maid --recovery             Inspect sessions and retry failed restores
  maid --diagnose             Check installed version and host status
  maid --upgrade-host --manage Inspect blockers, open workspace or keep a stopped entry
  maid --upgrade-host --check Preview blockers without switching
  maid --upgrade-host         Switch a pending host and reopen saved chats";

#[cfg(test)]
fn test_run_id() -> &'static str {
    // Windows can recycle a PID while a previous run's fixture is still on disk.
    static RUN: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    RUN.get_or_init(|| {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap();
        format!("{}-{}", std::process::id(), stamp.as_nanos())
    })
}
