use std::{env,fs,path::{Path,PathBuf}};
fn files(p:&Path,v:&mut Vec<PathBuf>){if p.is_dir(){for e in fs::read_dir(p).unwrap(){files(&e.unwrap().path(),v)}}else{v.push(p.to_owned())}}
fn main(){
 let mut paths=vec![];for p in ["src","Cargo.toml","Cargo.lock","build.rs"]{println!("cargo:rerun-if-changed={p}");files(Path::new(p),&mut paths)}paths.sort();
 let mut hash=0xcbf29ce484222325u64;
 for p in paths{for b in p.to_string_lossy().replace('\\',"/").bytes().chain([0]).chain(fs::read(p).unwrap()).chain([0]){hash=(hash^b as u64).wrapping_mul(0x100000001b3)}}
 println!("cargo:rustc-env=MAID_BUILD={}-{:016x}",env::var("CARGO_PKG_VERSION").unwrap(),hash);
}
