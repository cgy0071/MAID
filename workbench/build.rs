use std::{env, fs, path::{Path, PathBuf}};

fn files(path: &Path, out: &mut Vec<PathBuf>) {
    if path.is_dir() {
        for entry in fs::read_dir(path).unwrap() {
            files(&entry.unwrap().path(), out);
        }
    } else {
        out.push(path.to_owned());
    }
}

fn digest(paths: impl IntoIterator<Item = PathBuf>, lock: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325u64;
    for path in paths {
        let normalized = path.to_string_lossy().replace('\\', "/");
        // Rust normalizes CRLF before parsing. Match that behavior so a
        // Windows checkout and a Git archive agree on host compatibility.
        // Keep embedded assets byte-exact.
        let content = if normalized == "Cargo.lock" {
            lock.to_vec()
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            fs::read_to_string(&path).unwrap().replace("\r\n", "\n").into_bytes()
        } else {
            fs::read(&path).unwrap()
        };
        for byte in normalized.bytes().chain([0]).chain(content).chain([0]) {
            hash = (hash ^ byte as u64).wrapping_mul(0x100000001b3);
        }
    }
    hash
}

fn without_maid_package_version(lock: &str) -> Vec<u8> {
    let mut normalized = String::with_capacity(lock.len());
    let mut in_maid = false;
    for line in lock.lines() {
        if line == "[[package]]" {
            in_maid = false;
        } else if line == "name = \"maid\"" {
            in_maid = true;
        } else if in_maid && line.starts_with("version = ") {
            normalized.push_str("version = \"<app-version>\"\n");
            continue;
        }
        normalized.push_str(line);
        normalized.push('\n');
    }
    normalized.into_bytes()
}

fn main() {
    const PROJECT_FILES: &str = "../skills/maid-project-files/SKILL.md";
    let mut app_paths = vec![];
    for path in ["src", "Cargo.toml", "Cargo.lock", "build.rs", "third_party/vt100", PROJECT_FILES] {
        println!("cargo:rerun-if-changed={path}");
        files(Path::new(path), &mut app_paths);
    }
    app_paths.sort();
    let lock = fs::read_to_string("Cargo.lock").unwrap();
    let app_hash = digest(app_paths, lock.as_bytes());
    println!("cargo:rustc-env=MAID_BUILD={}-{:016x}", env::var("CARGO_PKG_VERSION").unwrap(), app_hash);

    // Only code that changes the background session service participates here.
    // Frontend-only releases can then reuse a healthy host and its live PTYs.
    let mut host_paths = [
        "src/model_gate.rs", "src/ledger.rs", "src/project_skill.rs", PROJECT_FILES,
        "src/occupied.rs", "src/adapters.rs", "src/host.rs", "src/bridge.rs", "src/upgrade.rs", "src/session.rs", "src/history.rs", "src/external.rs",
        "src/external/live.rs", "src/projects.rs", "src/update.rs", "src/receipt_tool.rs", "src/dsh_receipts.yml", "src/pi_session.mjs",
    ].into_iter().map(PathBuf::from).collect::<Vec<_>>();
    files(Path::new("src/adapters"), &mut host_paths);
    files(Path::new("src/host"), &mut host_paths);
    files(Path::new("src/session"), &mut host_paths);
    host_paths.push(PathBuf::from("Cargo.lock"));
    files(Path::new("third_party/vt100/src"), &mut host_paths);
    host_paths.push(PathBuf::from("third_party/vt100/Cargo.toml"));
    host_paths.sort();
    for path in &host_paths {
        println!("cargo:rerun-if-changed={}", path.display());
    }
    let host_lock = without_maid_package_version(&lock);
    let host_hash = digest(host_paths, &host_lock);
    println!("cargo:rustc-env=MAID_HOST_BUILD=host-1-{host_hash:016x}");
}
