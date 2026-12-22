//! The Mac desktop: `screencapture` for the picture, CoreGraphics events for
//! the mouse and keyboard. Coordinates are points of the main display, which
//! is what the events take, so the picture is scaled to points too.
//!
//! macOS asks the person for two permissions, for the app or terminal that
//! started ramharness: Screen Recording to see, Accessibility to click and
//! type.

use std::ffi::c_void;
use std::process::Command;
use std::sync::Mutex;
use std::time::Duration;
use std::time::Instant;

use ram_agent::computer::Button;
use ram_agent::computer::Desktop;
use ram_agent::computer::Frame;

#[repr(C)]
#[derive(Clone, Copy)]
struct Point {
    x: f64,
    y: f64,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Rect {
    origin: Point,
    width: f64,
    height: f64,
}

#[link(name = "CoreGraphics", kind = "framework")]
unsafe extern "C" {
    fn CGMainDisplayID() -> u32;
    fn CGDisplayBounds(display: u32) -> Rect;
    fn CGEventCreate(source: *const c_void) -> *mut c_void;
    fn CGEventGetLocation(event: *const c_void) -> Point;
    fn CGEventCreateMouseEvent(
        source: *const c_void,
        kind: u32,
        at: Point,
        button: u32,
    ) -> *mut c_void;
    fn CGEventCreateKeyboardEvent(source: *const c_void, key: u16, down: bool) -> *mut c_void;
    fn CGEventCreateScrollWheelEvent2(
        source: *const c_void,
        unit: u32,
        wheels: u32,
        vertical: i32,
        horizontal: i32,
        third: i32,
    ) -> *mut c_void;
    fn CGEventKeyboardSetUnicodeString(event: *mut c_void, length: usize, text: *const u16);
    fn CGEventSetIntegerValueField(event: *mut c_void, field: u32, value: i64);
    fn CGEventSetFlags(event: *mut c_void, flags: u64);
    fn CGEventPost(tap: u32, event: *mut c_void);
    fn CGPreflightScreenCaptureAccess() -> bool;
    fn CGRequestScreenCaptureAccess() -> bool;
    fn CGPreflightPostEventAccess() -> bool;
    fn CGRequestPostEventAccess() -> bool;
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    fn CFRelease(object: *const c_void);
}

const LEFT: u32 = 0;
const RIGHT: u32 = 1;
const MIDDLE: u32 = 2;
const MOVED: u32 = 5;
const CLICK_COUNT: u32 = 1;
const RETURN: u16 = 36;
const TAB: u16 = 48;
/// Two presses this close together are a double click.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

/// The button that is down, and the last click: macOS wants to be told that
/// a move is a drag and that a click is the second of two.
#[derive(Default)]
struct Mouse {
    down: Option<u32>,
    clicked: Option<(Instant, u32, (i64, i64), i64)>,
}

#[derive(Default)]
pub(crate) struct MacDesktop {
    mouse: Mutex<Mouse>,
}

/// An event to send; released when dropped.
struct Event(*mut c_void);

impl Event {
    fn new(event: *mut c_void) -> Result<Self, String> {
        if event.is_null() {
            return Err("macOS did not make the event".to_string());
        }
        Ok(Self(event))
    }

    fn post(self) {
        // SAFETY: the event is not null (checked in `new`) and still owned.
        unsafe { CGEventPost(0, self.0) };
        // Programs drop events that come faster than a hand could make them.
        std::thread::sleep(Duration::from_millis(8));
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: `new` took the only reference to this event.
        unsafe { CFRelease(self.0) };
    }
}

/// Input is dropped without a word when the permission is missing, so ask.
fn may_control() -> Result<(), String> {
    // SAFETY: these take nothing and only read or ask for a permission.
    if unsafe { CGPreflightPostEventAccess() || CGRequestPostEventAccess() } {
        return Ok(());
    }
    Err(
        "macOS does not let ramharness use the mouse and keyboard yet. Ask the user to turn on \
         ramharness (or the terminal it runs in) in System Settings, Privacy & Security, \
         Accessibility, then try again"
            .to_string(),
    )
}

fn location() -> Result<Point, String> {
    // SAFETY: a null source is allowed; the event is checked before use.
    let event = Event::new(unsafe { CGEventCreate(std::ptr::null()) })?;
    // SAFETY: `event` is a live event.
    Ok(unsafe { CGEventGetLocation(event.0) })
}

/// The key code on a US keyboard of a key name or character.
fn key_code(name: &str) -> Option<u16> {
    const ROWS: [(&str, &[u16]); 4] = [
        (
            "abcdefghijklmnopqrstuvwxyz",
            &[
                0, 11, 8, 2, 14, 3, 5, 4, 34, 38, 40, 37, 46, 45, 31, 35, 12, 15, 1, 17, 32, 9, 13,
                7, 16, 6,
            ],
        ),
        ("0123456789", &[29, 18, 19, 20, 21, 23, 22, 26, 28, 25]),
        (
            "=-][';\\,/.`",
            &[24, 27, 30, 33, 39, 41, 42, 43, 44, 47, 50],
        ),
        (
            "\u{1}\u{2}\u{3}\u{4}\u{5}\u{6}\u{7}\u{8}\u{9}\u{a}\u{b}\u{c}\u{d}\u{e}\u{f}\u{10}\u{11}\u{12}\u{13}\u{14}",
            &[
                122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111, 105, 107, 113, 106, 64, 79,
                80, 90,
            ],
        ),
    ];
    let find = |c: char| {
        ROWS.iter()
            .find_map(|(row, codes)| row.chars().position(|k| k == c).map(|at| codes[at]))
    };
    Some(match name {
        "enter" => RETURN,
        "tab" => TAB,
        "escape" => 53,
        "backspace" => 51,
        "space" | " " => 49,
        "delete" => 117,
        "insert" => 114,
        "pageup" => 116,
        "pagedown" => 121,
        "end" => 119,
        "home" => 115,
        "left" => 123,
        "right" => 124,
        "down" => 125,
        "up" => 126,
        _ => {
            let mut chars = name.chars();
            match (chars.next()?, chars.as_str()) {
                (c, "") => find(c)?,
                ('f', number) => {
                    let n: u32 = number.parse().ok().filter(|n| (1..=20).contains(n))?;
                    find(char::from_u32(n)?)?
                }
                _ => return None,
            }
        }
    })
}

/// A modifier's key code and event flag.
fn modifier(name: &str) -> Option<(u16, u64)> {
    Some(match name {
        "shift" => (56, 0x2_0000),
        "ctrl" => (59, 0x4_0000),
        "alt" => (58, 0x8_0000),
        "win" => (55, 0x10_0000),
        _ => return None,
    })
}

fn send_key(code: u16, down: bool, flags: u64, text: Option<&[u16]>) -> Result<(), String> {
    // SAFETY: a null source is allowed; the event is checked before use.
    let event = Event::new(unsafe { CGEventCreateKeyboardEvent(std::ptr::null(), code, down) })?;
    // SAFETY: `event` is live, and `text` is a live slice of its own length.
    unsafe {
        CGEventSetFlags(event.0, flags);
        if let Some(text) = text {
            CGEventKeyboardSetUnicodeString(event.0, text.len(), text.as_ptr());
        }
    }
    event.post();
    Ok(())
}

fn number(button: Button) -> u32 {
    match button {
        Button::Left => LEFT,
        Button::Right => RIGHT,
        Button::Middle => MIDDLE,
    }
}

impl MacDesktop {
    fn mouse(&self) -> std::sync::MutexGuard<'_, Mouse> {
        self.mouse
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn button(&self, button: u32, down: bool, count: i64) -> Result<(), String> {
        // Down and up: 1 and 2 for left, 3 and 4 for right, 25 and 26 others.
        let base = [1, 3, 25][button.min(MIDDLE) as usize];
        // SAFETY: a null source is allowed; the event is checked before use.
        let event = Event::new(unsafe {
            CGEventCreateMouseEvent(
                std::ptr::null(),
                base + u32::from(!down),
                location()?,
                button,
            )
        })?;
        // SAFETY: `event` is a live mouse event.
        unsafe { CGEventSetIntegerValueField(event.0, CLICK_COUNT, count) };
        event.post();
        Ok(())
    }
}

impl Desktop for MacDesktop {
    fn capture(&self) -> Result<Frame, String> {
        // SAFETY: these take nothing and only read or ask for a permission.
        if !unsafe { CGPreflightScreenCaptureAccess() || CGRequestScreenCaptureAccess() } {
            return Err(
                "macOS does not let ramharness see the screen yet. Ask the user to turn on \
                 ramharness (or the terminal it runs in) in System Settings, Privacy & Security, \
                 Screen Recording, then open it again"
                    .to_string(),
            );
        }
        let file = std::env::temp_dir().join(format!("ramharness-{}.png", std::process::id()));
        // -x: no sound. -m: the main display only. -C: with the cursor.
        let out = Command::new("/usr/sbin/screencapture")
            .args(["-x", "-m", "-C", "-t", "png"])
            .arg(&file)
            .output()
            .map_err(|err| format!("screencapture did not start: {err}"))?;
        let png = std::fs::read(&file);
        let _ = std::fs::remove_file(&file);
        let png = png.map_err(|_| {
            format!(
                "the screen could not be captured: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            )
        })?;
        let picture = image::load_from_memory(&png)
            .map_err(|err| format!("the screen picture could not be read: {err}"))?
            .into_rgba8();
        // SAFETY: both only read the display's state.
        let bounds = unsafe { CGDisplayBounds(CGMainDisplayID()) };
        let size = (bounds.width.round() as u32, bounds.height.round() as u32);
        if size.0 == 0 || size.1 == 0 {
            return Err("there is no screen to capture".to_string());
        }
        // A Retina screen has more pixels than points.
        let picture = if picture.dimensions() == size {
            picture
        } else {
            image::imageops::resize(
                &picture,
                size.0,
                size.1,
                image::imageops::FilterType::Triangle,
            )
        };
        Ok(Frame {
            width: size.0,
            height: size.1,
            rgba: picture.into_raw(),
        })
    }

    fn move_to(&self, x: i32, y: i32) -> Result<(), String> {
        may_control()?;
        let down = self.mouse().down;
        let kind = match down {
            None => MOVED,
            Some(LEFT) => 6,
            Some(RIGHT) => 7,
            Some(_) => 27,
        };
        let at = Point {
            x: f64::from(x),
            y: f64::from(y),
        };
        // SAFETY: a null source is allowed; the event is checked before use.
        Event::new(unsafe {
            CGEventCreateMouseEvent(std::ptr::null(), kind, at, down.unwrap_or(LEFT))
        })?
        .post();
        // The next event reads the cursor's place back: let it arrive.
        std::thread::sleep(Duration::from_millis(30));
        Ok(())
    }

    fn cursor(&self) -> Result<(i32, i32), String> {
        let at = location()?;
        Ok((at.x.round() as i32, at.y.round() as i32))
    }

    fn press(&self, button: Button) -> Result<(), String> {
        may_control()?;
        let button = number(button);
        let at = location()?;
        let at = (at.x.round() as i64, at.y.round() as i64);
        let count = {
            let mut mouse = self.mouse();
            let count = match mouse.clicked {
                Some((when, last, place, count))
                    if last == button && place == at && when.elapsed() < DOUBLE_CLICK =>
                {
                    count + 1
                }
                _ => 1,
            };
            mouse.clicked = Some((Instant::now(), button, at, count));
            mouse.down = Some(button);
            count
        };
        self.button(button, true, count)
    }

    fn release(&self, button: Button) -> Result<(), String> {
        let count = {
            let mut mouse = self.mouse();
            mouse.down = None;
            mouse.clicked.map_or(1, |(_, _, _, count)| count)
        };
        self.button(number(button), false, count)
    }

    fn type_text(&self, text: &str) -> Result<(), String> {
        may_control()?;
        for c in text.replace("\r\n", "\n").chars() {
            let mut units = [0u16; 2];
            let (code, text) = match c {
                '\n' | '\r' => (RETURN, None),
                '\t' => (TAB, None),
                c => (0, Some(&*c.encode_utf16(&mut units))),
            };
            send_key(code, true, 0, text)?;
            send_key(code, false, 0, text)?;
        }
        Ok(())
    }

    fn keys(&self, keys: &[String]) -> Result<(), String> {
        may_control()?;
        let mut flags = 0;
        let mut held = Vec::new();
        for name in keys {
            if let Some((code, flag)) = modifier(name) {
                flags |= flag;
                held.push((code, flag));
            } else {
                let code = key_code(name).ok_or(format!("{name:?} has no key on this keyboard"))?;
                held.push((code, 0));
            }
        }
        let mut on = 0;
        for (code, flag) in &held {
            on |= flag;
            send_key(*code, true, if *flag == 0 { flags } else { on }, None)?;
        }
        for (code, flag) in held.iter().rev() {
            on &= !flag;
            send_key(*code, false, if *flag == 0 { flags } else { on }, None)?;
        }
        Ok(())
    }

    fn scroll(&self, down: i32, right: i32) -> Result<(), String> {
        may_control()?;
        // Unit 1 is lines. A positive wheel goes up, or left.
        // SAFETY: a null source is allowed; the event is checked before use.
        Event::new(unsafe {
            CGEventCreateScrollWheelEvent2(std::ptr::null(), 1, 2, -down * 3, -right * 3, 0)
        })?
        .post();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_their_codes() {
        for (name, code) in [
            ("a", 0),
            ("s", 1),
            ("z", 6),
            ("1", 18),
            ("0", 29),
            ("/", 44),
            ("f1", 122),
            ("f5", 96),
            ("f12", 111),
            ("up", 126),
        ] {
            assert_eq!(key_code(name), Some(code), "{name}");
        }
        assert_eq!(key_code("nokey"), None);
        assert_eq!(key_code("f"), Some(3));
    }
}
