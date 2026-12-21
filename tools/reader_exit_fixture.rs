//! Alternate-screen client for the isolated reader recovery check.
use std::io::Write;
use std::path::Path;
use std::time::Duration;

extern "system" {
    fn GetStdHandle(n: i32) -> isize;
    fn GetConsoleScreenBufferInfo(h: isize, buffer: *mut i16) -> i32;
}

fn main() {
    print!("\x1b[?1049h");
    let mut last = 0;
    let mut refreshed = false;
    for _ in 0..500 {
        if Path::new("exit-test").exists() {
            return;
        }
        // CONSOLE_SCREEN_BUFFER_INFO consists of eleven 16-bit fields.
        let mut info = [0i16; 11];
        let ok = unsafe { GetConsoleScreenBufferInfo(GetStdHandle(-11), info.as_mut_ptr()) };
        assert_ne!(ok, 0);
        let width = info[0];
        if !refreshed && Path::new("refresh-test").exists() {
            print!("\x1b[8;1HREAD-ONLY-UPDATE");
            std::io::stdout().flush().unwrap();
            refreshed = true;
        }
        if last != width {
            last = width;
            print!("\x1b[H\x1b[2Jdemo.html:42:8\r\nnotes.md#L42\r\nWidth={width} PID={}\r\n{}\r\nprompt\r\n",
                   std::process::id(), "-".repeat(width as usize));
            std::io::stdout().flush().unwrap();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
