//! Project-scoped Git inspection. Git runs on workers; no patches are sent to clients.
use super::*;
use std::{fs,io::Read,process::{Command,Stdio},time::{SystemTime,UNIX_EPOCH}};

const LIMIT:usize=1024*1024;

fn git(root:&Path,args:&[&str])->Result<Vec<u8>>{
    let mut cmd=Command::new("git");
    #[cfg(windows)] {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    for (k,_) in std::env::vars_os(){
        if k.to_string_lossy().to_ascii_uppercase().starts_with("GIT_"){cmd.env_remove(k);}
    }
    let mut child=cmd.current_dir(root).env("GIT_TERMINAL_PROMPT","0")
        .env("GIT_OPTIONAL_LOCKS","0").env("GIT_NO_LAZY_FETCH","1")
        .args(["--no-pager","-c",if cfg!(windows){"core.hooksPath=NUL"}else{"core.hooksPath=/dev/null"},"-c","core.fsmonitor=false",
            "-c","color.ui=false","-c","core.quotePath=false","-c","submodule.recurse=false"])
        .args(args).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null())
        .spawn().context("Git unavailable. Check Git and the project folder.")?;
    let mut out=Vec::new();
    let read=child.stdout.take().unwrap().take((LIMIT+1) as u64).read_to_end(&mut out);
    if read.is_err() || out.len()>LIMIT{let _=child.kill();}
    let status=child.wait()?;
    read?;
    ensure!(out.len()<=LIMIT,"Git output exceeds 1 MiB. Inspect it in a terminal.");
    ensure!(status.success(),"Git {} failed. Check the repository and HEAD.",args[0]);
    Ok(out)
}
fn text(root:&Path,args:&[&str])->Result<String>{
    Ok(String::from_utf8(git(root,args)?)?.trim_end_matches(['\n','\r']).to_owned())
}
fn head(root:&Path)->Result<String>{
    let top=text(root,&["rev-parse","--show-toplevel"])?;
    ensure!(fs::canonicalize(root)?==fs::canonicalize(top)?,"Select the repository root, not a subfolder.");
    let id=text(root,&["rev-parse","--verify","HEAD"])?;
    ensure!(matches!(id.len(),40|64) && id.bytes().all(|b|b.is_ascii_hexdigit()),"Invalid Git revision");
    Ok(id)
}

#[derive(Debug,PartialEq,Eq)]
struct Changes {
    head:String,
    base:String,
    branch:String,
    patch:Vec<u8>,
    untracked:Vec<u8>,
}
impl Changes {
    fn read(root:&Path)->Result<Self>{
        let revision=head(root)?;
        let branch=text(root,&["rev-parse","--abbrev-ref","HEAD"])?;
        let mut base=revision.clone();
        // The original commit is embedded in MAID-created branch names.
        if let Some((id,_))=branch.strip_prefix("maid/work-").and_then(|s|s.split_once('-')){
            ensure!(id.len()==revision.len() && id.bytes().all(|b|b.is_ascii_hexdigit()),"Invalid isolation base.");
            git(root,&["merge-base","--is-ancestor",id,&revision])?;
            base=id.to_owned();
        }
        let patch=git(root,&["diff","--no-ext-diff","--no-textconv","--full-index","--no-color","--ignore-submodules=all",&base,"--"])?;
        let untracked=git(root,&["ls-files","--others","--exclude-standard","-z","--"])?;
        ensure!(head(root)?==revision,"HEAD changed. Refresh before continuing.");
        Ok(Self{head:revision,base,branch,patch,untracked})
    }
    fn lines(&self)->Vec<String>{
        let mut lines=vec![format!("{} | HEAD {} | base {}",self.branch,&self.head[..10],&self.base[..10])];
        if !self.untracked.is_empty(){
            lines.push("Untracked (names only, excluded from review):".into());
            for name in self.untracked.split(|b|*b==0).filter(|n|!n.is_empty()){
                lines.push(format!("? {}",String::from_utf8_lossy(name)));
            }
        }
        if self.patch.is_empty(){lines.push("No tracked changes.".into())}
        else{lines.extend(String::from_utf8_lossy(&self.patch).lines().map(str::to_owned))}
        for line in &mut lines{
            *line=line.replace('\t',"    ").replace(|c:char|c.is_control()||matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}')," ");
        }
        lines
    }
    fn review(&self,root:&Path)->Result<String>{
        ensure!(!self.patch.is_empty(),"No tracked changes to review.");
        ensure!(Self::read(root)?==*self,"Changes since preview. Refresh and review again.");
        Ok(format!("Independent read-only review. Verify HEAD {} and inspect tracked changes against base {} with git diff --no-ext-diff --no-textconv --ignore-submodules=all {} --. Exclude untracked files. Report findings, checks and remaining risks. Do not modify or merge. This is a live workspace. Record the current diff hash and flag any changes during review. If HEAD differs, stop and request a fresh review.",self.head,self.base,self.base))
    }
}

fn isolate(index:&Path,root:&Path,expected:&str)->Result<(String,PathBuf)>{
    ensure!(head(root)?==expected,"HEAD changed. Refresh before creating a workspace.");
    let parent=fs::canonicalize(index.parent().context("Missing index folder")?)?;
    let root=fs::canonicalize(root)?;
    ensure!(!parent.starts_with(&root),"Use a project index outside the repository.");
    let parent=parent.join("maid-worktrees");
    if !parent.try_exists()?{fs::create_dir(&parent)?}
    ensure!(fs::canonicalize(&parent)?==parent,"Workspace directory must not redirect.");
    let stamp=SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let name=format!("work-{stamp:x}");
    let path=projects::friendly_path(&parent.join(&name));
    ensure!(!path.try_exists()?,"Workspace already exists.");
    let branch=format!("maid/work-{expected}-{stamp:x}");
    git(&root,&["worktree","add","-b",&branch,"--",path.to_str().context("Invalid workspace path")?,expected])?;
    projects::add(index,&name,&path).with_context(||format!("Worktree created at {}. Register it with Add project.",path.display()))?;
    Ok((name,path))
}

enum Action{Read(Changes),Created(String,PathBuf),Review(String,String,String)}
type Job=mpsc::Receiver<Result<Action>>;
fn spawn(work:impl FnOnce()->Result<Action>+Send+'static)->Result<Job>{
    let (tx,rx)=mpsc::channel();
    std::thread::Builder::new().name("maid-changes".into()).spawn(move||{let _=tx.send(work());})?;
    Ok(rx)
}

enum Mode{Browse,Create,Reviewer(Vec<(String,String)>,usize),Confirm(String,String)}
pub(super) struct View{
    root:PathBuf,
    source:Option<String>,
    mode:Mode,
    job:Option<Job>,
    data:Option<Arc<Changes>>,
    lines:Vec<String>,
    offset:usize,
    limit:usize,
    note:String,
}
impl View{
    fn refresh(&mut self)->Result<()>{
        let root=self.root.clone();
        self.job=Some(spawn(move||Ok(Action::Read(Changes::read(&root)?)))?);
        self.mode=Mode::Browse;
        self.data=None;self.lines.clear();self.offset=0;
        self.note="Checking tracked changes...".into();
        Ok(())
    }
    pub fn scroll(&mut self,down:bool,n:usize){
        if !matches!(self.mode,Mode::Browse){return}
        self.offset=if down{self.offset.saturating_add(n).min(self.limit)}else{self.offset.saturating_sub(n)};
    }
    pub fn draw(&mut self,f:&mut Frame,r:Rect,foot:Rect,color:bool,error:&str,buttons:&mut Vec<(Rect,Click)>){
        let (headline,actions): (String,&[ActionKey])=match &self.mode{
            Mode::Create=>("Create a registered Git worktree from HEAD? Uncommitted edits stay here.".into(),&[("Enter","Create"),("Esc","Cancel")]),
            Mode::Reviewer(rows,i)=>(format!("[<] [>] Reviewer: {} ({}/{})",rows[*i].1,*i+1,rows.len()),&[("Left/Right","Choose"),("Enter","Review"),("Esc","Back")]),
            Mode::Confirm(_,label)=>(format!("Queue a read-only review for {label}? Only commit references and instructions are sent."),&[("Enter","Send"),("Esc","Cancel")]),
            Mode::Browse=>(if !error.is_empty(){error.into()}else if self.note.is_empty(){"Git | Tracked changes".into()}else{self.note.clone()},&[("W","Worktree"),("V","Review"),("R","Refresh"),("Esc","Back")]),
        };
        if !r.is_empty(){
            if matches!(self.mode,Mode::Reviewer(..)) && r.width>=7{
                for (offset,right) in [(0,false),(4,true)]{
                    buttons.push((Rect::new(r.x+offset,r.y,3,1),Click::Cycle(right)));
                }
            }
            let header=Paragraph::new(headline).style(themed(color,Color::Cyan).add_modifier(Modifier::BOLD)).wrap(Wrap{trim:false});
            let h=(header.line_count(r.width) as u16).min(r.height);
            f.render_widget(header,Rect::new(r.x,r.y,r.width,h));
            let body=Rect::new(r.x,r.y+h,r.width,r.height-h);
            let lines:Vec<_>=self.lines.iter().map(|s|{
                let c=match s.as_bytes().first(){Some(b'+')=>Color::Green,Some(b'-')=>Color::Red,Some(b'@')=>Color::Cyan,Some(b'?')=>Color::Yellow,_=>Color::Gray};
                Line::styled(s.as_str(),themed(color,c))
            }).collect();
            let p=Paragraph::new(lines).wrap(Wrap{trim:false});
            self.limit=p.line_count(body.width).saturating_sub(body.height as usize).min(u16::MAX as usize);
            self.offset=self.offset.min(self.limit);
            f.render_widget(p.scroll((self.offset as u16,0)),body);
        }
        footer(f,foot,if self.job.is_some(){&[]}else{actions},color);
    }
}
type ActionKey=(&'static str,&'static str);

fn reviewer(a:&App,root:&Path,w:&Win)->bool{
    w.visible && w.alive && w.external.is_none() && !w.secretary &&
        w.kind!="shell" && a.projects.get(w.p).is_some_and(|(_,p)|p==root)
}

pub(super) fn poll(a:&mut App)->bool{
    let Page::Changes(v)=&mut a.page else{return false};
    let Some(rx)=&v.job else{return false};
    let result=match rx.try_recv(){
        Err(mpsc::TryRecvError::Empty)=>return false,
        Err(_)=>Err(anyhow::anyhow!("Git worker stopped.")),
        Ok(result)=>result
    };
    v.job=None;v.mode=Mode::Browse;
    match result{
        Ok(Action::Read(data))=>{v.lines=data.lines();v.data=Some(Arc::new(data));v.note.clear();}
        Ok(Action::Created(name,path))=>{
            a.projects.push((name,path));a.page=Page::Home;a.navigate(Node::Project(a.projects.len()-1));
            a.note="Isolated worktree registered. N opens a new conversation.".into();
        }
        Ok(Action::Review(src,dst,msg))=>{
            let root=v.root.clone();
            let result=if a.wins.iter().any(|w|w.id==dst && reviewer(a,&root,w)) && src!=dst && a.window().is_some_and(|i|a.wins[i].id==src){
                a.host.dispatch(&src,&dst,&msg,true,true)
            }else{Err(anyhow::anyhow!("Review target changed. Select another reviewer."))};
            if let Page::Changes(v)=&mut a.page{
                v.note=match result{Ok(_)=>{v.source=None;"Review queued. Track its receipt in Tasks.".into()},Err(e)=>e.to_string()};
            }
        }
        Err(e)=>v.note=format!("{e:#}"),
    }
    true
}

pub(super) fn handle(a:&mut App,k:KeyEvent,page:usize)->Result<bool>{
    if matches!(a.page,Page::Home) && !a.typing && k.modifiers==Mod::ALT && k.code==K::Char('d'){
        let p=a.project().context("Select a project or a project conversation.")?;
        let root=a.projects.get(p).context("Select a project.")?.1.clone();
        let source=a.window().map(|i|&a.wins[i]).filter(|w|w.alive && w.external.is_none()).map(|w|w.id.clone());
        let mut v=View{root,source,mode:Mode::Browse,job:None,data:None,lines:vec![],offset:0,limit:0,note:String::new()};
        v.refresh()?;a.page=Page::Changes(v);a.note.clear();return Ok(true)
    }
    let Page::Changes(v)=&a.page else{return Ok(false)};
    if v.job.is_some() && k.code==K::Esc && v.data.is_none(){a.page=Page::Home;return Ok(true)}
    if v.job.is_some() || k.kind==KeyEventKind::Repeat && !matches!(k.code,K::Up|K::Down|K::PageUp|K::PageDown){return Ok(true)}
    if matches!(v.mode,Mode::Browse) && matches!(k.code,K::Char('v'|'V')){
        let src=v.source.as_ref().context("Open changes from a live project conversation.")?;
        ensure!(v.data.as_ref().is_some_and(|d|!d.patch.is_empty()),"No tracked changes to review.");
        let targets:Vec<_>=a.wins.iter().filter(|w|w.id!=*src && reviewer(a,&v.root,w))
            .map(|w|(w.id.clone(),format!("{} {}",a.display_name(w),w.role))).collect();
        ensure!(!targets.is_empty(),"Start another AI conversation in this project first.");
        if let Page::Changes(v)=&mut a.page{v.mode=Mode::Reviewer(targets,0);a.note.clear();}
        return Ok(true)
    }
    let Page::Changes(v)=&mut a.page else{unreachable!()};
    a.note.clear();
    match (&mut v.mode,k.code){
        (Mode::Browse,K::Esc)=>a.page=Page::Home,
        (_,K::Esc)=>v.mode=Mode::Browse,
        (Mode::Browse,K::Char('r'|'R'))=>v.refresh()?,
        (Mode::Browse,K::Char('w'|'W')) if v.data.is_some()=>v.mode=Mode::Create,
        (Mode::Browse,K::Down|K::Up|K::PageUp|K::PageDown)=>v.scroll(matches!(k.code,K::Down|K::PageDown),if matches!(k.code,K::PageUp|K::PageDown){page}else{1}),
        (Mode::Reviewer(rows,i),K::Left|K::Right|K::Down|K::Up)=>*i=step(*i,rows.len(),k.code),
        (Mode::Reviewer(rows,i),K::Enter)=>{let (id,name)=rows[*i].clone();v.mode=Mode::Confirm(id,name);}
        (Mode::Create,K::Enter)=>{
            let index=a.index.clone();let root=v.root.clone();let expected=v.data.as_ref().unwrap().head.clone();
            v.job=Some(spawn(move||{let (name,path)=isolate(&index,&root,&expected)?;Ok(Action::Created(name,path))})?);
            v.mode=Mode::Browse;v.note="Creating isolated worktree...".into();
        }
        (Mode::Confirm(id,_),K::Enter)=>{
            let data=v.data.as_ref().unwrap().clone();let root=v.root.clone();let src=v.source.clone().unwrap();let dst=id.clone();
            v.job=Some(spawn(move||Ok(Action::Review(src,dst,data.review(&root)?)))?);
            v.mode=Mode::Browse;v.note="Rechecking changes...".into();
        }
        _=>{}
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn isolated_checkout_and_review_guard()->Result<()> {
        let dir=std::env::temp_dir().join(format!("maid-git-{}",SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos()));
        let repo=dir.join("example repo");
        fs::create_dir_all(repo.join("sub"))?;
        git(&repo,&["init","-q"])?;
        for file in ["a","b"]{fs::write(repo.join(file),"base\n")?;}
        git(&repo,&["add","a","b"])?;
        let commit=["-c","user.name=Test","-c","user.email=test@example.invalid","commit","--no-gpg-sign","-qm","demo"];
        git(&repo,&commit)?;
        assert!(head(&repo.join("sub")).is_err());
        fs::write(repo.join("a"),"staged\n")?;
        git(&repo,&["add","a"])?;
        fs::write(repo.join("b"),"local\n")?;
        fs::write(repo.join("extra"),"private")?;
        let before=Changes::read(&repo)?;
        let display=before.lines().join("\n");
        assert!(display.contains("+staged") && display.contains("+local") && display.contains("? extra") && !display.contains("private"));
        assert!(!before.review(&repo)?.contains("staged"));
        let index=dir.join("projects.json");
        projects::add(&index,"original",&repo)?;
        let (_,copy)=isolate(&index,&repo,&before.head)?;
        assert_eq!(projects::load(&index)?.len(),2);
        assert_eq!(before,Changes::read(&repo)?);
        assert!(Changes::read(&copy)?.patch.is_empty());
        assert!(!copy.join("extra").exists());
        fs::write(repo.join("b"),"later")?;
        assert!(before.review(&repo).is_err());
        git(&repo,&commit)?;
        assert!(isolate(&index,&repo,&before.head).is_err());
        fs::remove_dir_all(dir)?;
        Ok(())
    }
}
