use std::{path::PathBuf, process::Command};

pub(crate) fn version(value: &str) -> Option<[u32; 3]> {
    let mut parts = value.split('.');
    let mut out = [0; 3];
    for part in &mut out {
        let digits = parts.next()?;
        if !digits.bytes().all(|b| b.is_ascii_digit()) { return None; }
        *part = digits.parse().ok()?;
    }
    parts.next().is_none().then_some(out)
}

fn newer_tag(location: &str, current: &str) -> Option<String> {
    let tag = location.trim().strip_prefix("https://github.com/cgy0071/MAID/releases/tag/v")?;
    (version(tag)? > version(current)?).then(|| tag.to_owned())
}

pub fn available() -> Option<String> {
    let curl = PathBuf::from(std::env::var_os("SystemRoot")?).join("System32/curl.exe");
    let mut cmd = Command::new(curl);
    #[cfg(windows)] {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let output = cmd.args(["-q", "--silent", "--head", "--max-time", "4", "--output", "NUL",
        "--write-out", "%{redirect_url}", "https://github.com/cgy0071/MAID/releases/latest"]).output().ok()?;
    if !output.status.success() { return None; }
    newer_tag(std::str::from_utf8(&output.stdout).ok()?, env!("CARGO_PKG_VERSION"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_newer_official_stable_tags_trigger_notice() {
        for (tag, expected) in [("0.10.0", true), ("0.5.2", false), ("0.4.9", false),
            ("0.6.0-beta", false), ("0.6.0/extra", false)] {
            assert_eq!(newer_tag(&format!("https://github.com/cgy0071/MAID/releases/tag/v{tag}"), "0.5.2").is_some(), expected);
        }
    }
}
