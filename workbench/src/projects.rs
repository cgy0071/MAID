//! Read the existing MAID project index. Relative roots are anchored to the index.
use anyhow::{ensure, Context, Result};
use serde_json::Value;
use std::{fs, path::{Path, PathBuf}};
use std::io::{ErrorKind, Write};

/// Add one folder without losing unrelated index fields. All native frontends lock
/// the same sibling file across read/modify/rename; process death releases the lock.
pub fn add(index: &Path, name: &str, folder: &Path) -> Result<()> {
    let name = name.trim();
    ensure!(!name.is_empty() && name.chars().count() <= 120 && !name.chars().any(char::is_control), "Choose a valid project name");
    let folder = fs::canonicalize(folder).context("Cannot open project folder")?;
    ensure!(folder.is_dir(), "Select a folder");
    ensure!(!internal(&folder), "Select a user project folder");
    modify(index, |rows,parent| {
    let settings=crate::startup::installed_host_state(index)?.join("secretary.json");
    match fs::read(settings) {
        Ok(bytes)=>{
            let saved:Value=serde_json::from_slice(&bytes).context("Cannot verify secretary settings")?;
            let dir=Path::new(saved["cwd"].as_str().context("Missing secretary folder")?);
            ensure!(dir.is_absolute(),"Cannot verify secretary folder");
            let root=match dir.canonicalize(){
                Ok(path)=>path,
                Err(e) if e.kind()==ErrorKind::NotFound=>dir.to_owned(),
                Err(e)=>return Err(e.into()),
            };
            check_separate(&friendly_path(&root),&friendly_path(&folder))?;
        }
        Err(e) if e.kind()==ErrorKind::NotFound=>{},
        Err(e)=>return Err(e.into()),
    }
    for (key, entry) in rows.iter() {
        let same = entry.get("repository").and_then(Value::as_str)
            .and_then(|p| fs::canonicalize(parent.join(p)).ok()).as_ref() == Some(&folder);
        if key == name && same { return Ok(false); }
        ensure!(!key.eq_ignore_ascii_case(name), "Project name is already used");
        ensure!(!same, "Folder is already registered");
    }
    // Preserve the supplied path spelling, avoiding a synthetic Windows verbatim prefix.
    let supplied = if let Ok(relative) = folder.strip_prefix(fs::canonicalize(parent)?) {
        if relative.as_os_str().is_empty() { Path::new(".").to_path_buf() } else { relative.to_path_buf() }
    } else { friendly_path(&folder) };
    rows.insert(name.to_string(), serde_json::json!({"repository":supplied}));
        Ok(true)
    })
}

/// Unregister only the confirmed project; never touch the directory contents.
pub fn remove(index:&Path,name:&str,expected_root:&Path)->Result<()> {
    ensure!(expected_root.is_absolute(),"Refresh and confirm the project folder");
    modify(index, |rows,parent| {
        let row=rows.get(name).context("Project is no longer registered; refresh")?;
        let root=row.get("repository").and_then(Value::as_str).context("Invalid registered directory")?;
        let registered=friendly_path(&parent.join(root));
        // Only a missing directory permits lexical comparison. Never equate two
        // unrelated missing paths or treat an access error as a missing folder.
        let same=match fs::canonicalize(expected_root) {
            Ok(expected)=>fs::canonicalize(&registered).context("Registered directory cannot be verified")?==expected,
            Err(e) if e.kind()==ErrorKind::NotFound=>registered==friendly_path(expected_root),
            Err(e)=>return Err(e).context("Confirmed project folder cannot be verified"),
        };
        ensure!(same,"Project location changed; refresh before removing");
        rows.remove(name);
        Ok(true)
    })
}

fn modify(index:&Path,f:impl FnOnce(&mut serde_json::Map<String, Value>, &Path)->Result<bool>) -> Result<()> {
    let parent = index.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let file_name = index.file_name().context("Invalid project index name")?;
    let sibling = |suffix: &str| { let mut n = file_name.to_os_string(); n.push(suffix); parent.join(n) };
    let lock = fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(sibling(".maid-lock"))?;
    lock.try_lock().map_err(|_| anyhow::anyhow!("Project index is busy. Try again."))?;
    let old = match fs::read(index) {
        Ok(bytes) => Some(bytes), Err(e) if e.kind() == ErrorKind::NotFound => None, Err(e) => return Err(e.into()),
    };
    let mut index_data: Value = match old.as_ref() {
        Some(raw) => serde_json::from_slice(raw.strip_prefix(&[0xef,0xbb,0xbf]).unwrap_or(raw)).context("Invalid project index JSON")?,
        None => serde_json::json!({"projects":{}}),
    };
    let rows = index_data.get_mut("projects").and_then(Value::as_object_mut).context("Missing projects map")?;
    if !f(rows,parent)? { return Ok(()); }
    let temp = sibling(&format!(".{}.{}.tmp",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
    let mut out = fs::OpenOptions::new().write(true).create_new(true).open(&temp)?;
    let save = (|| -> Result<()> {
        serde_json::to_writer_pretty(&mut out,&index_data)?;
        out.write_all(b"\n")?;
        out.sync_all()?;
        drop(out);
        let current = match fs::read(index) {
            Ok(bytes) => Some(bytes), Err(e) if e.kind()==ErrorKind::NotFound => None, Err(e)=>return Err(e.into())
        };
        ensure!(old==current,"Project index changed. Refresh before saving.");
        fs::rename(&temp,index)?;
        Ok(())
    })();
    if save.is_err() { let _ = fs::remove_file(&temp); }
    save
}

fn internal(path: &Path) -> bool {
    path.components().any(|p| p.as_os_str().to_string_lossy().to_ascii_lowercase().ends_with(".embedded-secretary"))
}

pub fn friendly_path(path: &Path) -> PathBuf {
    #[cfg(windows)] {
        let text=path.to_string_lossy();
        if let Some(after)=text.strip_prefix(r"\\?\UNC\") {return PathBuf::from(format!(r"\\{}",after));}
        if let Some(after)=text.strip_prefix(r"\\?\") {return PathBuf::from(after);}
    }
    path.to_owned()
}

fn check_separate(root:&Path,project:&Path)->Result<()> {
    ensure!(!root.starts_with(project) && !project.starts_with(root),"Project and secretary folders must be separate. Choose another folder.");
    Ok(())
}

pub fn check_secretary_root(index:&Path,dir:&Path)->Result<()>{
    let root=friendly_path(&dir.canonicalize()?);
    check_secretary_location(index,&root)
}

pub fn check_secretary_location(index:&Path,root:&Path)->Result<()>{
    for (_,project) in load(index)?{
        let project=project.canonicalize().map(|p|friendly_path(&p)).unwrap_or(project);
        check_separate(root,&project)?;
    }
    Ok(())
}

pub fn load(path: &Path) -> Result<Vec<(String, PathBuf)>> {
    let raw = fs::read_to_string(path).context("Cannot read project index")?;
    let value: Value = serde_json::from_str(raw.trim_start_matches('\u{feff}')).context("Invalid project index JSON")?;
    let rows = value.get("projects").and_then(Value::as_object).context("Missing projects map")?;
    let mut out = Vec::new();
    for (name, entry) in rows {
        let Some(root) = entry.get("repository").and_then(Value::as_str) else { continue };
        if name.trim().is_empty() || root.trim().is_empty() || name.chars().any(char::is_control) || root.chars().any(char::is_control) { continue; }
        let abs = friendly_path(&path.parent().unwrap_or(Path::new(".")).join(root));
        if internal(&abs) { continue; }
        out.push((name.clone(), abs));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn secretary_requires_a_separate_folder()->Result<()> {
        let base=std::env::temp_dir().join(format!("maid-sec-index-{}",std::process::id()));
        fs::create_dir_all(base.join("repo/src"))?;
        fs::create_dir_all(base.join("notes"))?;
        let idx=base.join("projects.json");
        fs::write(&idx,r#"{"projects":{"sample":{"repository":"repo"}}}"#)?;
        for dir in [&base,&base.join("repo"),&base.join("repo/src")] {
            assert!(check_secretary_root(&idx,dir).is_err());
        }
        check_secretary_root(&idx,&base.join("notes"))?;
        fs::remove_dir_all(base)?;
        Ok(())
    }
    #[test]
    fn index_write_is_restartable_respects_contention_and_preserves_unrelated_records() -> Result<()> {
        let root = std::env::temp_dir().join(format!("maid-index-add-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
        let index=root.join("projects.json");
        let one=root.join("one");
        let two=root.join("two");
        fs::create_dir_all(&one)?;
        fs::create_dir_all(&two)?;
        let original=serde_json::json!({"other":{"api":3},"projects":{"original":{"repository":"one","runs":{"r":{"foo":1}}}}});
        fs::write(&index,serde_json::to_vec(&original)?)?;
        let guard = fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(root.join("projects.json.maid-lock"))?;
        guard.lock()?;
        assert!(add(&index,"second",&two).is_err());
        drop(guard);
        assert!(add(&index,"Original",&two).is_err());
        assert!(add(&index,"duplicate-folder",&one).is_err());
        add(&index,"second",&two)?;
        let saved=fs::read(&index)?;
        add(&index,"second",&two)?;
        assert_eq!(saved,fs::read(&index)?);
        let decoded:Value=serde_json::from_slice(&saved)?;
        assert_eq!(decoded["other"],original["other"]);
        assert_eq!(decoded["projects"]["original"],original["projects"]["original"]);
        assert_eq!(load(&index)?.len(),2);
        fs::remove_file(index)?;
        fs::remove_file(root.join("projects.json.maid-lock"))?;
        fs::remove_dir(one)?;
        fs::remove_dir(two)?;
        fs::remove_dir(root)?;
        Ok(())
    }
    #[test]
    fn remove_deleted_folder_requires_matching_index_path() -> Result<()> {
        let base=std::env::temp_dir().join(format!("maid-missing-{}",std::process::id()));
        fs::create_dir(&base)?;
        let idx=base.join("projects.json");
        let gone=base.join("gone");
        fs::create_dir(&gone)?;
        add(&idx,"A",&gone)?;
        let confirmed=load(&idx)?[0].1.clone();
        fs::remove_dir(&gone)?;
        let changed=serde_json::json!({"projects":{"A":{"repository":"other"}}});
        fs::write(&idx,changed.to_string())?;
        assert!(remove(&idx,"A",&confirmed).is_err());
        assert_eq!(fs::read_to_string(&idx)?,changed.to_string());
        for root in [Path::new("gone"),gone.as_path()] {
            let mut data=serde_json::json!({"projects":{"A":{"repository":root},"B":{"repository":"other"}},"extra":42});
            fs::write(&idx,data.to_string())?;
            remove(&idx,"A",&confirmed)?;
            data["projects"].as_object_mut().unwrap().remove("A");
            assert_eq!(serde_json::from_slice::<Value>(&fs::read(&idx)?)?,data);
            assert!(!gone.exists());
        }
        fs::remove_file(idx)?;
        fs::remove_file(base.join("projects.json.maid-lock"))?;
        fs::remove_dir(base)?;
        Ok(())
    }
    #[test]
    fn remove_checks_confirmed_root_and_preserves_files() -> Result<()> {
        let base=std::env::temp_dir().join(format!("maid-remove-{}-{}",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
        fs::create_dir_all(base.join("a"))?;
        fs::create_dir_all(base.join("b"))?;
        let idx=base.join("projects.json");
        let note=base.join("a/keep.txt");fs::write(&note,b"keep")?;
        add(&idx,"A",&base.join("a"))?;add(&idx,"B",&base.join("b"))?;
        let prior=fs::read(&idx)?;
        assert!(remove(&idx,"A",&base.join("b")).is_err());assert_eq!(prior,fs::read(&idx)?);
        remove(&idx,"A",&base.join("a"))?;
        assert_eq!(fs::read(&note)?,b"keep");assert!(base.join("b").is_dir());
        assert_eq!(load(&idx)?.iter().map(|p|p.0.as_str()).collect::<Vec<_>>(),vec!["B"]);
        assert!(remove(&idx,"A",&base.join("a")).is_err());
        fs::remove_file(note)?;fs::remove_file(idx)?;fs::remove_file(base.join("projects.json.maid-lock"))?;
        fs::remove_dir(base.join("a"))?;fs::remove_dir(base.join("b"))?;fs::remove_dir(base)?;Ok(())
    }
    #[test]
    fn reads_legacy_index_without_modifying_or_opening_repositories() -> Result<()> {
        let path = std::env::temp_dir().join(format!("maid-index-{}-{}.json",std::process::id(),std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_nanos()));
        let text = "\u{feff}{\"projects\":{\"paper\":{\"repository\":\"not-created\",\"runs\":{}},\"system\":{\"repository\":\"state/workbench.local.embedded-secretary/agy\"},\"other\":{}}}";
        fs::write(&path,text)?;
        assert_eq!(load(&path)?,vec![("paper".into(),path.parent().unwrap().join("not-created"))]);
        assert_eq!(fs::read_to_string(&path)?,text);
        fs::remove_file(path)?;
        Ok(())
    }
}
