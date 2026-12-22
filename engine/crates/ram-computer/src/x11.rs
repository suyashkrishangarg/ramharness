//! The Linux desktop over X11: the root window's picture, and the XTEST
//! extension for the mouse and keyboard. Nothing needs to be installed.
//!
//! A Wayland desktop shows an X11 program neither the screen nor other
//! programs' windows, so it is refused with what to do about it.

use std::time::Duration;

use ram_agent::computer::Button;
use ram_agent::computer::Desktop;
use ram_agent::computer::Frame;
use x11rb::connection::Connection;
use x11rb::protocol::xproto::BUTTON_PRESS_EVENT;
use x11rb::protocol::xproto::BUTTON_RELEASE_EVENT;
use x11rb::protocol::xproto::ConnectionExt as _;
use x11rb::protocol::xproto::ImageFormat;
use x11rb::protocol::xproto::ImageOrder;
use x11rb::protocol::xproto::KEY_PRESS_EVENT;
use x11rb::protocol::xproto::KEY_RELEASE_EVENT;
use x11rb::protocol::xproto::MOTION_NOTIFY_EVENT;
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;
use x11rb::wrapper::ConnectionExt as _;

const SHIFT: u32 = 0xffe1;
const RETURN: u32 = 0xff0d;
const TAB: u32 = 0xff09;

pub(crate) struct X11Desktop;

fn failed(what: &str) -> impl Fn(&dyn std::fmt::Display) -> String + '_ {
    move |err| format!("{what}: {err}")
}

/// A connection for one action, and its screen's root window.
struct Screen {
    x: RustConnection,
    root: u32,
    size: (u16, u16),
}

/// Each action asks, so the model hears why the desktop cannot be used and
/// tells the user, where a missing tool would say nothing.
fn open() -> Result<Screen, String> {
    let set = |name: &str| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    if set("WAYLAND_DISPLAY") {
        return Err(
            "computer use needs an X11 desktop, and this one is Wayland. Tell the user: log out, \
             choose the \"Xorg\" or \"X11\" session on the login screen, and log in again"
                .to_string(),
        );
    }
    if !set("DISPLAY") {
        return Err("computer use needs a desktop, and this session has none".to_string());
    }
    let (x, number) =
        x11rb::connect(None).map_err(|err| failed("the X11 screen could not be opened")(&err))?;
    let screen = &x.setup().roots[number];
    let (root, size) = (
        screen.root,
        (screen.width_in_pixels, screen.height_in_pixels),
    );
    Ok(Screen { x, root, size })
}

impl Screen {
    fn input(&self, kind: u8, detail: u8, at: (i16, i16)) -> Result<(), String> {
        self.x
            .xtest_fake_input(kind, detail, 0, self.root, at.0, at.1, 0)
            .map_err(|err| failed("the input was not sent")(&err))?
            .check()
            .map_err(|err| failed("the input was refused")(&err))
    }

    /// Waits until the server has handled everything sent so far.
    fn sync(&self) -> Result<(), String> {
        self.x
            .sync()
            .map_err(|err| failed("the X11 server did not answer")(&err))
    }

    fn keyboard(&self) -> Result<Keyboard, String> {
        let setup = self.x.setup();
        let (min, max) = (setup.min_keycode, setup.max_keycode);
        let map = self
            .x
            .get_keyboard_mapping(min, max - min + 1)
            .map_err(|err| failed("the keyboard could not be read")(&err))?
            .reply()
            .map_err(|err| failed("the keyboard could not be read")(&err))?;
        Ok(Keyboard {
            min,
            width: usize::from(map.keysyms_per_keycode),
            keysyms: map.keysyms,
        })
    }

    /// Presses and releases a key for `symbol`, with shift when it needs it.
    /// A symbol the layout lacks is put on an unused key first.
    fn tap(&self, keyboard: &Keyboard, symbol: u32) -> Result<(), String> {
        if let Some((key, shift)) = keyboard.find(symbol) {
            let shift = shift.then(|| keyboard.find(SHIFT)).flatten();
            if let Some((shift, _)) = shift {
                self.input(KEY_PRESS_EVENT, shift, (0, 0))?;
            }
            let pressed = self.input(KEY_PRESS_EVENT, key, (0, 0));
            self.input(KEY_RELEASE_EVENT, key, (0, 0))?;
            if let Some((shift, _)) = shift {
                self.input(KEY_RELEASE_EVENT, shift, (0, 0))?;
            }
            return pressed;
        }
        let spare = keyboard
            .spare()
            .ok_or("the keyboard has no free key for this character")?;
        self.remap(spare, symbol)?;
        let pressed = self
            .input(KEY_PRESS_EVENT, spare, (0, 0))
            .and_then(|()| self.input(KEY_RELEASE_EVENT, spare, (0, 0)));
        self.sync()?;
        // The program looks the key up when it reads the press.
        std::thread::sleep(Duration::from_millis(40));
        self.remap(spare, 0)?;
        pressed
    }

    fn remap(&self, key: u8, symbol: u32) -> Result<(), String> {
        self.x
            .change_keyboard_mapping(1, key, 2, &[symbol, symbol])
            .map_err(|err| failed("the keyboard could not be changed")(&err))?
            .check()
            .map_err(|err| failed("the keyboard could not be changed")(&err))?;
        self.sync()?;
        std::thread::sleep(Duration::from_millis(20));
        Ok(())
    }
}

/// The layout: the symbols on each key, plain and with shift first.
struct Keyboard {
    min: u8,
    width: usize,
    keysyms: Vec<u32>,
}

impl Keyboard {
    fn rows(&self) -> impl Iterator<Item = (u8, &[u32])> {
        self.keysyms
            .chunks(self.width.max(1))
            .enumerate()
            .map(|(at, row)| (self.min.saturating_add(at as u8), row))
    }

    /// The key with `symbol`, and whether it needs shift.
    fn find(&self, symbol: u32) -> Option<(u8, bool)> {
        let at = |level: usize| {
            self.rows()
                .find(|(_, row)| row.get(level) == Some(&symbol))
                .map(|(key, _)| (key, level == 1))
        };
        at(0).or_else(|| at(1))
    }

    /// A key with nothing on it.
    fn spare(&self) -> Option<u8> {
        self.rows()
            .filter(|(_, row)| row.iter().all(|symbol| *symbol == 0))
            .last()
            .map(|(key, _)| key)
    }
}

/// The X11 symbol of a character: Latin-1 as it is, the rest by code point.
fn symbol_of(c: char) -> u32 {
    match c {
        '\n' | '\r' => RETURN,
        '\t' => TAB,
        c if (' '..='~').contains(&c) || ('\u{a0}'..='\u{ff}').contains(&c) => c as u32,
        c => 0x0100_0000 | c as u32,
    }
}

/// The X11 symbol of a key name from `ram_agent::computer::parse_keys`.
fn named_symbol(name: &str) -> Option<u32> {
    Some(match name {
        "ctrl" => 0xffe3,
        "shift" => SHIFT,
        "alt" => 0xffe9,
        "win" => 0xffeb,
        "enter" => RETURN,
        "tab" => TAB,
        "escape" => 0xff1b,
        "backspace" => 0xff08,
        "space" => 0x20,
        "delete" => 0xffff,
        "insert" => 0xff63,
        "pageup" => 0xff55,
        "pagedown" => 0xff56,
        "end" => 0xff57,
        "home" => 0xff50,
        "left" => 0xff51,
        "up" => 0xff52,
        "right" => 0xff53,
        "down" => 0xff54,
        _ => {
            let mut chars = name.chars();
            match (chars.next()?, chars.as_str()) {
                (c, "") => symbol_of(c),
                ('f', number) => {
                    let n: u32 = number.parse().ok().filter(|n| (1..=24).contains(n))?;
                    0xffbe + n - 1
                }
                _ => return None,
            }
        }
    })
}

fn button_number(button: Button) -> u8 {
    match button {
        Button::Left => 1,
        Button::Middle => 2,
        Button::Right => 3,
    }
}

impl Desktop for X11Desktop {
    fn capture(&self) -> Result<Frame, String> {
        let screen = open()?;
        let (width, height) = screen.size;
        let image = screen
            .x
            .get_image(
                ImageFormat::Z_PIXMAP,
                screen.root,
                0,
                0,
                width,
                height,
                u32::MAX,
            )
            .map_err(|err| failed("the screen could not be read")(&err))?
            .reply()
            .map_err(|err| failed("the screen could not be read")(&err))?;
        let pixels = usize::from(width) * usize::from(height);
        if image.data.len() != pixels * 4 {
            return Err("the screen has a colour depth that is not supported (24-bit is)".into());
        }
        let little = screen.x.setup().image_byte_order == ImageOrder::LSB_FIRST;
        let mut rgba = image.data;
        for pixel in rgba.as_chunks_mut::<4>().0 {
            *pixel = if little {
                [pixel[2], pixel[1], pixel[0], 255]
            } else {
                [pixel[1], pixel[2], pixel[3], 255]
            };
        }
        Ok(Frame {
            width: u32::from(width),
            height: u32::from(height),
            rgba,
        })
    }

    fn move_to(&self, x: i32, y: i32) -> Result<(), String> {
        let at = |value: i32| value.clamp(0, i32::from(i16::MAX)) as i16;
        let screen = open()?;
        screen.input(MOTION_NOTIFY_EVENT, 0, (at(x), at(y)))?;
        screen.sync()
    }

    fn cursor(&self) -> Result<(i32, i32), String> {
        let screen = open()?;
        let at = screen
            .x
            .query_pointer(screen.root)
            .map_err(|err| failed("the cursor position could not be read")(&err))?
            .reply()
            .map_err(|err| failed("the cursor position could not be read")(&err))?;
        Ok((i32::from(at.root_x), i32::from(at.root_y)))
    }

    fn press(&self, button: Button) -> Result<(), String> {
        let screen = open()?;
        screen.input(BUTTON_PRESS_EVENT, button_number(button), (0, 0))?;
        screen.sync()
    }

    fn release(&self, button: Button) -> Result<(), String> {
        let screen = open()?;
        screen.input(BUTTON_RELEASE_EVENT, button_number(button), (0, 0))?;
        screen.sync()
    }

    fn type_text(&self, text: &str) -> Result<(), String> {
        let screen = open()?;
        let keyboard = screen.keyboard()?;
        for c in text.replace("\r\n", "\n").chars() {
            screen.tap(&keyboard, symbol_of(c))?;
        }
        screen.sync()
    }

    fn keys(&self, keys: &[String]) -> Result<(), String> {
        let screen = open()?;
        let keyboard = screen.keyboard()?;
        let mut held = Vec::new();
        for name in keys {
            let symbol = named_symbol(name).ok_or(format!("unknown key {name:?}"))?;
            let (key, shift) = keyboard
                .find(symbol)
                .ok_or(format!("{name:?} has no key on this keyboard layout"))?;
            if let Some((shift, _)) = shift.then(|| keyboard.find(SHIFT)).flatten()
                && !held.contains(&shift)
            {
                held.push(shift);
            }
            held.push(key);
        }
        let pressed = held
            .iter()
            .try_for_each(|key| screen.input(KEY_PRESS_EVENT, *key, (0, 0)));
        // Let go whatever happened, so no key is left down.
        for key in held.iter().rev() {
            screen.input(KEY_RELEASE_EVENT, *key, (0, 0))?;
        }
        pressed?;
        screen.sync()
    }

    fn scroll(&self, down: i32, right: i32) -> Result<(), String> {
        let screen = open()?;
        // The wheel is four buttons: up, down, left, right.
        for (amount, less, more) in [(down, 4, 5), (right, 6, 7)] {
            let button = if amount < 0 { less } else { more };
            for _ in 0..amount.unsigned_abs() {
                screen.input(BUTTON_PRESS_EVENT, button, (0, 0))?;
                screen.input(BUTTON_RELEASE_EVENT, button, (0, 0))?;
            }
        }
        screen.sync()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn symbols_come_from_the_layout_or_a_free_key() {
        let keyboard = Keyboard {
            min: 8,
            width: 2,
            keysyms: vec![0x61, 0x41, SHIFT, 0, 0, 0],
        };
        assert_eq!(keyboard.find(symbol_of('a')), Some((8, false)));
        assert_eq!(keyboard.find(symbol_of('A')), Some((8, true)));
        assert_eq!(keyboard.find(symbol_of('€')), None);
        assert_eq!(keyboard.spare(), Some(10));
        assert_eq!(symbol_of('€'), 0x0100_20ac);
        assert_eq!(named_symbol("f5"), Some(0xffc2));
        assert_eq!(named_symbol("f"), Some(0x66));
        assert_eq!(named_symbol("nokey"), None);
    }
}
