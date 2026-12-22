//! Uses the real screen, mouse and keyboard, so it runs only when asked:
//! `cargo test -p ram-computer --test live -- --ignored`. It needs a desktop
//! nobody is using: xterm on Linux, TextEdit on a Mac, Notepad on Windows.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::Command;
use std::time::Duration;

#[cfg(target_os = "linux")]
use ram_agent::computer::Button;
use ram_agent::computer::Desktop;

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

#[test]
#[ignore = "moves the mouse and types"]
fn the_desktop_is_seen_and_used() {
    let desktop = ram_computer::desktop();
    let frame = desktop.capture().expect("capture");
    assert_eq!(
        frame.rgba.len(),
        frame.width as usize * frame.height as usize * 4
    );
    let (x, y) = (frame.width as i32 / 2, frame.height as i32 / 2);
    desktop.move_to(x, y).expect("move");
    pause(200);
    let (at_x, at_y) = desktop.cursor().expect("cursor");
    assert!(
        (at_x - x).abs() <= 1 && (at_y - y).abs() <= 1,
        "({at_x}, {at_y}) is not ({x}, {y})"
    );
    let open = types_into_a_program(desktop.as_ref(), (x, y));
    // `assert!`, not `assert_ne!`: a failure must not print two pictures.
    assert!(
        open != frame.rgba,
        "the program's window is not in the picture"
    );
}

const TEXT: &str = "Hello, World! 1+1=2 é € ok";

#[cfg(target_os = "linux")]
/// Types into a program and gives the picture of its window.
fn types_into_a_program(desktop: &dyn Desktop, at: (i32, i32)) -> Vec<u8> {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("typed.txt");
    let mut xterm = Command::new("xterm")
        .args(["-u8", "-geometry", "80x24+0+0", "-e", "sh", "-c"])
        .arg(format!("cat > '{}'", file.display()))
        .spawn()
        .expect("xterm");
    pause(3000);
    // Without a window manager the keyboard follows the mouse.
    desktop.move_to(at.0.min(200), at.1.min(150)).unwrap();
    desktop.press(Button::Left).unwrap();
    desktop.release(Button::Left).unwrap();
    pause(300);
    desktop.type_text(&format!("{TEXT}\nx")).unwrap();
    pause(300);
    let open = desktop.capture().unwrap().rgba;
    desktop
        .keys(&["ctrl".to_string(), "u".to_string()])
        .unwrap();
    desktop
        .keys(&["ctrl".to_string(), "d".to_string()])
        .unwrap();
    pause(1000);
    let _ = xterm.kill();
    let _ = xterm.wait();
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        format!("{TEXT}\n"),
        "ctrl+u clears the second line"
    );
    open
}

#[cfg(target_os = "macos")]
fn types_into_a_program(desktop: &dyn Desktop, _: (i32, i32)) -> Vec<u8> {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("typed.txt");
    std::fs::write(&file, "").unwrap();
    assert!(
        Command::new("open")
            .args(["-a", "TextEdit"])
            .arg(&file)
            .status()
            .unwrap()
            .success()
    );
    pause(5000);
    desktop.type_text(TEXT).unwrap();
    pause(500);
    for key in ["a", "c"] {
        desktop.keys(&["win".to_string(), key.to_string()]).unwrap();
        pause(300);
    }
    let copied = Command::new("pbpaste")
        .env("LC_CTYPE", "UTF-8")
        .output()
        .unwrap();
    let open = desktop.capture().unwrap().rgba;
    let _ = Command::new("pkill").args(["-x", "TextEdit"]).status();
    assert_eq!(String::from_utf8_lossy(&copied.stdout), TEXT);
    open
}

#[cfg(windows)]
fn types_into_a_program(desktop: &dyn Desktop, _: (i32, i32)) -> Vec<u8> {
    let mut notepad = Command::new("notepad.exe").spawn().expect("notepad");
    pause(4000);
    desktop.type_text(TEXT).unwrap();
    pause(500);
    for key in ["a", "c"] {
        desktop
            .keys(&["ctrl".to_string(), key.to_string()])
            .unwrap();
        pause(300);
    }
    let copied = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-Command",
            "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-Clipboard -Raw",
        ])
        .output()
        .unwrap();
    let open = desktop.capture().unwrap().rgba;
    let _ = notepad.kill();
    let _ = notepad.wait();
    assert_eq!(String::from_utf8_lossy(&copied.stdout).trim_end(), TEXT);
    open
}
