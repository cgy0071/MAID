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
    let v=settings(exe)?;
    let conf=opt("MAID_WORKBENCH_CONFIG",&v,"config");
    let cfg=match &conf{Some(p) if p.is_file()=>serde_json::from_slice(&fs::read(p)?)?,_=>Value::Null};
    let idx=index.or_else(||env::var_os("MAID_PROJECT_INDEX").map(PathBuf::from))
        .or_else(||cfg["index"].as_str().map(|v|conf.as_ref().unwrap().parent().unwrap_or(base).join(v)))
        .or_else(||v["index"].as_str().map(PathBuf::from)).unwrap_or_else(||base.join("maid-data").join("projects.json"));
    let idx=std::path::absolute(idx)?;
    let parent=idx.parent().context("Index must have a parent")?;
    if !idx.exists(){fs::create_dir_all(parent)?;init(&idx,br#"{"projects":{}}"#)?;}
    let root=parent.join("native-workbench-state");
    let roles=db.or_else(||conf.map(|p|p.with_extension("roles.sqlite3"))).unwrap_or_else(||root.join("roles.sqlite3"));
    Ok((idx,roles,root))
}
fn init(path:&Path,data:&[u8])->Result<()>{
    let tmp=path.with_extension(format!("{}.new",std::process::id()));
    fs::write(&tmp,data)?;
    let out=fs::hard_link(&tmp,path);fs::remove_file(tmp)?;
    if !path.is_file(){out?;}Ok(())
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
