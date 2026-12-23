//! Alternate-screen client for the isolated reader recovery check.
use std::io::Write;
use std::path::Path;
use std::time::Duration;

extern "system" {
    fn GetStdHandle(n: i32) -> isize;
    fn GetConsoleMode(h: isize, mode: *mut u32) -> i32;
    fn SetConsoleMode(h: isize, mode: u32) -> i32;
    fn GetConsoleScreenBufferInfo(h: isize, buffer: *mut i16) -> i32;
}

fn main() {
    // Model a TUI draft without relying on console echo. Keep Ctrl+C enabled.
    unsafe {
        let input = GetStdHandle(-10);
        let mut mode = 0;
        assert_ne!(GetConsoleMode(input, &mut mode), 0);
        assert_ne!(SetConsoleMode(input, (mode & !6) | 1), 0);
    }
    let current = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
    let input_text = current.clone();
    std::thread::spawn(move || {
        use std::io::Read;
        let mut draft = Vec::new();
        for byte in std::io::stdin().lock().bytes() {
            let b = byte.unwrap();
            if matches!(b, b'\r' | b'\n') {
                std::fs::write("submitted.tmp", draft).unwrap();
                std::fs::rename("submitted.tmp", "submitted.txt").unwrap();
                break;
            }
            draft.push(b);
            if let Ok(text) = std::str::from_utf8(&draft) {
                let mut visible = input_text.lock().unwrap();
                text.clone_into(&mut visible);
                print!("\x1b[7;1H{text}");
                std::io::stdout().flush().unwrap();
            }
        }
    });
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
            let visible = current.lock().unwrap();
            print!("\x1b[H\x1b[2Jdemo.html:42:8\r\nnotes.md#L42\r\nWidth={width} PID={}\r\n{}\r\n\x1b[38;2;95;215;135mprompt\x1b[0m\r\n",
                   std::process::id(), "-".repeat(width as usize));
            print!("\x1b[7;1H{}", *visible);
            std::io::stdout().flush().unwrap();
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}
