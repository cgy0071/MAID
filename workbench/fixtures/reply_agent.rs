//! Isolated CLI fixture: no terminal, shell, network or model.
use std::{env, fs, io::Write};

fn main() {
    let exe = env::current_exe().unwrap();
    let root = exe.parent().unwrap();
    let args: Vec<String> = env::args().skip(1).collect();
    match (args[0].as_str(), args[1].as_str()) {
        ("pane", "list") => print!("{}", fs::read_to_string(root.join("list.json")).unwrap()),
        ("pane", "read") if args[2] == "mock" => {
            print!("{}", fs::read_to_string(root.join("output")).unwrap());
        }
        ("agent", "prompt") if args.len() == 4 && args[2] == "mock" => {
            fs::OpenOptions::new().create(true).append(true)
                .open(root.join("calls")).unwrap().write_all(b"1").unwrap();
            fs::write(root.join("output"), format!("received: {}", args[3])).unwrap();
            println!("{{\"result\":{{}}}}");
        }
        ("agent","send-keys") if args[2]=="mock" => {
            let mut log=fs::OpenOptions::new().create(true).append(true)
                .open(root.join("keys")).unwrap();
            for key in &args[3..] { writeln!(log,"{key}").unwrap(); }
        }
        _ => std::process::exit(2),
    }
}
