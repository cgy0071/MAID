use super::*;
use std::{os::windows::ffi::OsStringExt, path::{Path,PathBuf}};
use winapi::um::{jobapi::IsProcessInJob, processthreadsapi::{OpenProcess,TerminateProcess},
    winbase::QueryFullProcessImageNameW, winnt::{JobObjectBasicProcessIdList,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_TERMINATE}};

// Exact Microsoft-signed MSVC 14.41.34120 binaries (Hostx64/x86 × x64/x86).
// Other versions stay visible for manual review. A filename alone is never authority.
fn known_helper(path:&Path)->bool {
    use windows_sys::Win32::Security::Cryptography::{BCryptHash,BCRYPT_SHA256_ALG_HANDLE};
    use std::io::Read;
    let name=path.to_string_lossy().to_ascii_lowercase();
    if !name.ends_with("\\vctip.exe") || !name.contains("\\vc\\tools\\msvc\\14.41.34120\\bin\\host")
        || !matches!(path.components().next(),Some(std::path::Component::Prefix(p)) if matches!(p.kind(),std::path::Prefix::Disk(_))) {return false}
    let Ok(file)=std::fs::File::open(path) else{return false};
    let mut data=Vec::new();
    if file.take(400001).read_to_end(&mut data).is_err() || data.len()>400000{return false}
    let mut hash=[0u8;32];
    if unsafe{BCryptHash(BCRYPT_SHA256_ALG_HANDLE,std::ptr::null(),0,data.as_ptr(),data.len() as u32,hash.as_mut_ptr(),32)}!=0{return false}
    matches!(hash.iter().map(|v|format!("{v:02X}")).collect::<String>().as_str(),
        "E9B73B339DAD886E554124EAE444D025AA4ED03ED553F8BBED040E8D89371BF8" |
        "F657B3BC6E5C7B161723A62DA755794A381D6915DD580816EA3639B6D8AFF819" |
        "AABC5A6C1117A2CE31A38E5C2B76A2DC26855BD8C96097A3EFBA5309FD96DF90" |
        "B11524B44187EFC4FD6683DCF9F1B9B88469EDA19BBBD1B6A5D3B7D0B4EE85B9")
}

impl Job {
    fn pids(&self)->Result<Vec<u32>> {
        #[repr(C)]
        struct List {assigned:u32,count:u32,ids:[usize;1024]}
        let mut list=List{assigned:0,count:0,ids:[0;1024]};
        let ok=unsafe{QueryInformationJobObject(self.0.as_raw_handle().cast(),JobObjectBasicProcessIdList,
            (&mut list as *mut List).cast(),std::mem::size_of::<List>() as u32,std::ptr::null_mut())};
        ensure!(ok!=0 && list.count==list.assigned && list.count<=1024,"Incomplete session process list; retry preflight");
        Ok(list.ids[..list.count as usize].iter().map(|id|*id as u32).collect())
    }

    fn member(&self,pid:u32,terminate:bool)->Option<(OwnedHandle,PathBuf)> {
        unsafe{
            let raw=OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION | if terminate {PROCESS_TERMINATE}else{0},0,pid);
            if raw.is_null(){return None}
            let handle=OwnedHandle::from_raw_handle(raw.cast());
            let mut inside=0;
            let mut buf=vec![0u16;32768];
            let mut len=buf.len() as u32;
            if IsProcessInJob(raw,self.0.as_raw_handle().cast(),&mut inside)==0 || inside==0 ||
                QueryFullProcessImageNameW(raw,0,buf.as_mut_ptr(),&mut len)==0{return None}
            Some((handle,std::ffi::OsString::from_wide(&buf[..len as usize]).into()))
        }
    }

    pub(in crate::session) fn inspect(&self,exited:bool,clean:bool)->Result<Vec<String>> {
        let ids=self.pids()?;
        let mut notes=Vec::new();
        for &pid in &ids {
            let candidate=exited && clean && ids.len()==1;
            let Some((handle,path))=self.member(pid,candidate).or_else(||self.member(pid,false)) else{
                notes.push(format!("Unknown process (PID {pid})"));continue
            };
            let name=path.file_name().unwrap_or_default().to_string_lossy().to_ascii_lowercase();
            if exited || matches!(name.as_str(),"cl.exe"|"link.exe"|"msbuild.exe"|"rustc.exe"|"cargo.exe"|"ninja.exe"|"cmake.exe"|"vstest.console.exe"|"vsim.exe"|"xsim.exe"|"vivado.exe"|"vctip.exe") {
                let verified=name=="vctip.exe" && known_helper(&path);
                if candidate && verified && self.pids()?==ids {
                    // Same process handle for membership, image query and termination.
                    if unsafe{TerminateProcess(handle.as_raw_handle().cast(),0)}!=0 {continue}
                }
                if !exited && verified {continue}
                let hint=if verified && ids.len()==1 {" - verified telemetry; use --manage [T]"}else{""};
                notes.push(format!("{} (PID {pid}){hint}",crate::plain(&name)));
            }
        }
        Ok(notes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{process::Command,os::windows::process::CommandExt};
    fn paused(exe:&Path)->(std::process::Child,Job){
        let mut child=Command::new(exe).creation_flags(0x08000004).spawn().unwrap();
        let job=Job::attach(child.as_raw_handle()).unwrap_or_else(|e|{let _=child.kill();panic!("{e}")});
        (child,job)
    }
    #[test]
    fn unknown_member_remains_blocking() {
        let (mut child,job)=paused(&std::env::current_exe().unwrap());
        let notes=job.inspect(true,true).unwrap();
        assert!(notes[0].contains(&format!("PID {}",child.id())));
        assert!(child.try_wait().unwrap().is_none());
        drop(job);
        child.wait().unwrap();
    }
    #[test]
    #[ignore="requires MAID_TEST_MSVC_BIN pointing to verified MSVC 14.41.34120"]
    fn msvc_upgrade_cleanup() {
        let bin=PathBuf::from(std::env::var_os("MAID_TEST_MSVC_BIN").unwrap());
        let dir=std::env::temp_dir().join(format!("maid-compiler-{}",std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::write(dir.join("probe.c"),"int probe(void){return 42;}").unwrap();
        let (mut compiler,active)=paused(&bin.join("cl.exe"));
        assert!(active.inspect(false,false).unwrap()[0].contains("cl.exe"));
        drop(active);
        compiler.wait().unwrap();
        let mut build=Command::new(bin.join("cl.exe")).current_dir(&dir)
            .args(["/nologo","/c","probe.c"]).spawn().unwrap();
        let build_job=Job::attach(build.as_raw_handle()).unwrap();
        assert!(build.wait().unwrap().success() && dir.join("probe.obj").is_file());
        let residual=build_job.inspect(true,false).unwrap();
        println!("After cl: {residual:?}");
        assert!(build_job.inspect(true,true).unwrap().is_empty());
        for _ in 0..50 {if build_job.is_empty(){break} std::thread::sleep(std::time::Duration::from_millis(20));}
        assert!(build_job.is_empty());
        // Force deterministic residue even on machines where telemetry exits immediately.
        let (mut child,job)=paused(&bin.join("vctip.exe"));
        assert!(job.inspect(false,true).unwrap().is_empty());
        assert!(job.inspect(true,false).unwrap()[0].contains("verified telemetry"));
        assert!(child.try_wait().unwrap().is_none());
        assert!(job.inspect(true,true).unwrap().is_empty());
        assert_eq!(unsafe{winapi::um::synchapi::WaitForSingleObject(child.as_raw_handle().cast(),3000)},0);
        assert!(job.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
