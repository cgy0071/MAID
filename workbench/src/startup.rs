use anyhow::{ensure,Context,Result};
use std::{env,fs,path::{Path,PathBuf},process::Command};
use serde_json::Value;

fn settings(exe:&Path)->Result<Value>{
    let p=exe.with_file_name("maid-install.json");
    match fs::read(p) {Ok(b)=>Ok(serde_json::from_slice(&b)?), Err(e) if e.kind()==std::io::ErrorKind::NotFound=>Ok(Value::Null),Err(e)=>Err(e.into())}
}
fn opt(key:&str,v:&Value,field:&str)->Option<PathBuf>{env::var_os(key).map(PathBuf::from).or_else(||v[field].as_str().map(PathBuf::from))}
pub fn paths(exe:&Path,index:Option<PathBuf>,db:Option<PathBuf>,demo:bool)->Result<(PathBuf,PathBuf,PathBuf)>{
    let base=exe.parent().context("Missing binary directory")?;
    if demo {
        ensure!(index.is_none()&&db.is_none(),"--demo cannot be combined with real configuration");
        let root=base.join("maid-demo-data");fs::create_dir_all(&root)?;
        let idx=root.join("projects.json");
        if !idx.exists(){
            for n in ["Example app","Documentation"]{fs::create_dir_all(root.join(n))?;}
            init(&idx,br#"{"projects":{"Example app":{"repository":"Example app"},"Documentation":{"repository":"Documentation"}}}"#)?;
        }
        return Ok((idx,root.join("roles.sqlite3"),root));
    }
    let (idx,conf)=resolve_index(exe,index,true)?;
    let parent=idx.parent().context("Index must have a parent")?;
    if !idx.exists(){fs::create_dir_all(parent)?;init(&idx,br#"{"projects":{}}"#)?;}
    let root=parent.join("native-workbench-state");
    let roles=db.or_else(||conf.map(|p|p.with_extension("roles.sqlite3"))).unwrap_or_else(||root.join("roles.sqlite3"));
    Ok((idx,roles,root))
}
pub(crate) fn resolve_index(exe:&Path,index:Option<PathBuf>,use_env:bool)->Result<(PathBuf,Option<PathBuf>)>{
    let base=exe.parent().context("Missing binary directory")?;
    let v=settings(exe)?;
    // Relative install entries follow the launcher, regardless of the caller's cwd.
    let local=|p:&str|base.join(p);
    let conf=if use_env{env::var_os("MAID_WORKBENCH_CONFIG").map(PathBuf::from)}else{None}
        .or_else(||v["config"].as_str().map(local));
    let from_config=match conf.as_ref().filter(|p|p.is_file()){
        Some(p)=>{
            let cfg:Value=serde_json::from_slice(&fs::read(p)?)?;
            cfg["index"].as_str().map(|entry|p.parent().unwrap_or(base).join(entry))
        },
        None=>None,
    };
    let idx=index.or_else(||if use_env{env::var_os("MAID_PROJECT_INDEX").map(PathBuf::from)}else{None})
        .or(from_config).or_else(||v["index"].as_str().map(local))
        .unwrap_or_else(||base.join("maid-data").join("projects.json"));
    Ok((std::path::absolute(idx)?,conf))
}
pub fn installed_index(exe:&Path)->Result<PathBuf>{Ok(resolve_index(exe,None,false)?.0)}
fn init(path:&Path,data:&[u8])->Result<()>{
    let tmp=path.with_extension(format!("{}.new",std::process::id()));
    fs::write(&tmp,data)?;
    let out=fs::hard_link(&tmp,path);fs::remove_file(tmp)?;
    if !path.is_file(){out?;}Ok(())
}
pub fn state_for_index(index:&Path,root:&Path)->PathBuf{
    use std::hash::{Hash,Hasher};
    let mut hash=std::collections::hash_map::DefaultHasher::new();
    index.hash(&mut hash);
    root.join(format!("host-{:016x}",hash.finish()))
}
pub fn installed_host_state(index:&Path)->Result<PathBuf>{
    let index=std::path::absolute(index)?;
    let root=index.parent().context("Index must have a parent")?.join("native-workbench-state");
    Ok(state_for_index(&index,&root))
}
pub fn legacy(exe:&Path,args:&[String])->Result<()>{
    let v=settings(exe)?;
    let py=opt("MAID_PYTHON",&v,"python").context("Set MAID_PYTHON to the installed Python executable.")?;
    let entry=opt("MAID_CLI_SCRIPT",&v,"cli").context("Set MAID_CLI_SCRIPT to your installed maid.py.")?;
    ensure!(py.is_absolute()&&entry.is_absolute(),"Legacy CLI settings must be absolute paths");
    let result=Command::new(py).arg("-B").arg(entry).args(args).status()?;
    std::process::exit(result.code().unwrap_or(1))
}
pub fn sources(exe:&Path,state:&Path,demo:bool,projects:&[(String,PathBuf)])->Result<()>{
    if demo{
        let path=state.join("external-windows.json");
        if !path.exists(){if let Some((_name,project))=projects.iter().find(|(n,_)|n=="Example app"){
            let value=serde_json::json!({"schema":"maid.external-windows.v1","windows":[{"project":project,"source":"demo","id":"example","instance":"fixture-v1","name":"Example review transcript","status":"exited","preview":"Read-only sample: cache tests passed."}]});
            init(&path,&serde_json::to_vec(&value)?)?;
        }}
    }else{
        let cfg=settings(exe)?;
        let path=state.join("external-sources.json");
        if !path.exists() && cfg["external"].is_object(){init(&path,&serde_json::to_vec(&cfg["external"])?)?;}
    }Ok(())
}

#[cfg(test)]
#[test]
fn relative_config_keeps_index_across_release_directories()->Result<()> {
    let root=env::temp_dir().join(format!("maid-config-{}",std::process::id()));
    fs::create_dir_all(root.join("data"))?;
    let index=root.join("data/projects.json");
    let original=br#"{"projects":{},"custom":42}"#;
    fs::write(&index,original)?;
    fs::write(root.join("data/config.json"),br#"{"index":"projects.json"}"#)?;
    for version in ["old","new"] {
        let bin=root.join(version);
        fs::create_dir_all(&bin)?;
        fs::write(bin.join("maid-install.json"),br#"{"config":"../data/config.json"}"#)?;
        let (resolved,config)=resolve_index(&bin.join("maid.exe"),None,false)?;
        assert_eq!(fs::canonicalize(resolved)?,fs::canonicalize(&index)?);
        let roles=config.unwrap().with_extension("roles.sqlite3");
        if version=="old"{crate::ledger::edit(&roles,"native-test","Planner")?;}
        assert_eq!(crate::ledger::snapshot(&roles,"native-test")?[0],"Planner");
    }
    assert_eq!(fs::read(index)?,original);
    fs::remove_dir_all(root)?;
    Ok(())
}

// Only the installed sibling for the exact running version and workspace.
// Explicit --index/--roles-db also prevent delegation loops.
fn previous(exe:&Path,version:&str,index:&Path)->Option<PathBuf>{
    if crate::update::release_order(version)? >= crate::update::release_order(env!("CARGO_PKG_VERSION"))? {return None}
    let dir=exe.parent()?;
    let releases=dir.parent()?;
    if dir.file_name()?!=env!("CARGO_PKG_VERSION") || releases.file_name()?!="releases" {return None}
    let candidate=releases.join(version).join("maid.exe");
    if !candidate.is_file() || candidate.canonicalize().ok()?!=releases.canonicalize().ok()?.join(version).join("maid.exe")
        || installed_index(&candidate).ok()?!=index || installed_index(exe).ok()?!=index {return None}
    Some(candidate)
}

pub(crate) fn open_previous(state:&Path,index:&Path,roles:&Path)->Result<bool>{
    let Ok(host)=crate::host::Host::negotiated_existing(state) else{return Ok(false)};
    if !host.skew || !host.list()?.iter().any(|w|w.alive) {return Ok(false)}
    let Some(exe)=previous(&env::current_exe()?,&host.version,index) else{return Ok(false)};
    eprintln!("Host update pending. Opening {} for live windows. Use maid --upgrade-host --manage outside MAID.",host.version);
    drop(host);
    let status=Command::new(exe).arg("--index").arg(index).arg("--roles-db").arg(roles)
        .env("MAID_NO_UPDATE_CHECK","1").spawn().and_then(|mut child|{
            #[cfg(windows)]
            let _guard=crate::session::job::Job::frontend(&child).map_err(|err|{
                eprintln!("Cannot track previous frontend: {err}. Quit it with Q before switching hosts.");
            });
            child.wait()
        });
    if status.is_ok_and(|s|s.success()){return Ok(true)}
    eprintln!("Previous frontend unavailable. Trying the installed frontend.");
    Ok(false)
}

#[test]
fn fallback_requires_exact_release_and_index()->Result<()>{
    let base=env::temp_dir().join(format!("fallback-{}",crate::test_run_id()));
    let new=base.join("releases").join(env!("CARGO_PKG_VERSION")).join("maid.exe");
    let old=base.join("releases/0.12.0-rc.19/maid.exe");
    let index=base.join("projects.json");
    for file in [&new,&old]{
        fs::create_dir_all(file.parent().unwrap())?;
        fs::write(file,b"")?;
        fs::write(file.with_file_name("maid-install.json"),serde_json::json!({"index":index}).to_string())?;
    }
    assert_eq!(previous(&new,"0.12.0-rc.19",&index),Some(old.clone()));
    for bad in ["../old","0.12.0-rc.18","9.0.0",env!("CARGO_PKG_VERSION")]{
        assert!(previous(&new,bad,&index).is_none());
    }
    fs::write(old.with_file_name("maid-install.json"),"{}")?;
    assert!(previous(&new,"0.12.0-rc.19",&index).is_none());
    Ok(())
}
