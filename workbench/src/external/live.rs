use super::*;
#[derive(Default,Deserialize)]
pub(super) struct Sources{pub legacy_db:Option<PathBuf>,pub herdr:Option<PathBuf>}
pub(super) fn sources(state:&Path)->Result<Sources>{
 let path=state.join("external-sources.json");if !path.try_exists()?{return Ok(Sources::default())}
 let conf:Sources=serde_json::from_reader(fs::File::open(path)?)?;
 for p in [&conf.legacy_db,&conf.herdr].into_iter().flatten(){ensure!(p.is_absolute(),"Configure absolute source paths");}
 Ok(conf)
}
pub(super) fn command(exe:&Path,args:&[&str])->Result<Vec<u8>>{
 use std::{process::{Command,Stdio},thread,time::{Duration,Instant}};
 ensure!(exe.is_absolute() && exe.is_file() && exe.file_name().is_some_and(|v|v.eq_ignore_ascii_case("herdr.exe")),"Herdr executable unavailable");
 let mut cmd=Command::new(exe);
 #[cfg(windows)] {use std::os::windows::process::CommandExt;cmd.creation_flags(0x08000000);}
 let mut child=cmd.args(args).stdin(Stdio::null()).stderr(Stdio::null()).stdout(Stdio::piped()).spawn()?;
 let out=child.stdout.take().context("Missing pipe")?;let (tx,rx)=std::sync::mpsc::channel();
 thread::spawn(move||{let mut data=Vec::new();let result=out.take(2_097_153).read_to_end(&mut data).map(|_|data);let _=tx.send(result);});
 let end=Instant::now()+Duration::from_secs(2);
 loop{if let Some(status)=child.try_wait()?{ensure!(status.success(),"Herdr read denied or unavailable");break}
 if Instant::now()>=end{let _=child.kill();let _=child.wait();anyhow::bail!("Herdr read timed out")} thread::sleep(Duration::from_millis(12));}
 let bytes=rx.recv_timeout(end.saturating_duration_since(Instant::now()))??;ensure!(bytes.len()<=2_097_152,"Preview limit exceeded");Ok(bytes)
}
pub(super) fn panes(scope:&Path,data:&[u8])->Result<Vec<Record>>{
 let json:serde_json::Value=serde_json::from_slice(data)?;
 let mut result=Vec::new();let mut ids=HashSet::new();
 for p in json.pointer("/result/panes").and_then(|v|v.as_array()).context("Invalid Herdr list")?{
 let Some(cwd)=p["cwd"].as_str().map(Path::new) else{continue};
 if !cwd.is_absolute() || canonical(cwd).ok().as_deref()!=Some(scope){continue}
 let Some(id)=p["pane_id"].as_str().filter(|v|text_ok(v)&&!v.starts_with('-')) else{continue};
 let Some(terminal)=p["terminal_id"].as_str().filter(|v|text_ok(v)) else{continue};
 ensure!(ids.insert(id),"Ambiguous external window");
 let agent=p["agent"].as_str().filter(|s|text_ok(s)).unwrap_or("Shell");let sess=&p["agent_session"];
 let resume=if sess["kind"]=="id" && sess["agent"]==agent {sess["value"].as_str().filter(|s|text_ok(s))}else{None};
 let instance=serde_json::to_string(&(terminal,agent,resume))?;
 let status=match p["agent_status"].as_str(){Some(x@("working"|"running"|"idle"|"done"|"exited"))=>x,_=>"unknown"};
 result.push(Record{row:Row{project:scope.into(),source:"herdr".into(),id:id.into(),instance,name:agent.into(),status:status.into(),claimed:false},preview:String::new()});
 }Ok(result)
}
pub(super) fn checked_read<F>(r:&Row,mut run:F)->Result<String> where F:FnMut(&[&str])->Result<Vec<u8>>{
 let verify=|bytes:Vec<u8>|->Result<()>{ensure!(panes(&r.project,&bytes)?.iter().any(|v|v.row.id==r.id && v.row.instance==r.instance),"Window identity changed. Select it again.");Ok(())};
 verify(run(&["pane","list"])?)?;
 let bytes=run(&["pane","read",&r.id,"--lines","1000","--raw"])?;
 verify(run(&["pane","list"])?)?;
 Ok(String::from_utf8_lossy(&bytes).into_owned())
}
