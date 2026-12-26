//! The Linux desktop over Wayland, for compositors with the wlroots
//! protocols (Sway, Hyprland, river, labwc, Wayfire): screen copy for the
//! picture, a virtual pointer and a virtual keyboard. Nothing needs to be
//! installed. GNOME and KDE offer none of these: `portal.rs` is for them.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::Read as _;
use std::io::Seek as _;
use std::io::Write as _;
use std::os::fd::AsFd as _;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::time::Duration;
use std::time::Instant;

use ram_agent::computer::Button;
use ram_agent::computer::Desktop;
use ram_agent::computer::Frame;
use wayland_client::Connection;
use wayland_client::Dispatch;
use wayland_client::EventQueue;
use wayland_client::Proxy as _;
use wayland_client::QueueHandle;
use wayland_client::WEnum;
use wayland_client::delegate_noop;
use wayland_client::globals::GlobalListContents;
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_keyboard::KeymapFormat;
use wayland_client::protocol::wl_output::WlOutput;
use wayland_client::protocol::wl_pointer::Axis;
use wayland_client::protocol::wl_pointer::AxisSource;
use wayland_client::protocol::wl_pointer::ButtonState;
use wayland_client::protocol::wl_registry;
use wayland_client::protocol::wl_registry::WlRegistry;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_shm::Format;
use wayland_client::protocol::wl_shm::WlShm;
use wayland_client::protocol::wl_shm_pool::WlShmPool;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_manager_v1::ZwpVirtualKeyboardManagerV1;
use wayland_protocols_misc::zwp_virtual_keyboard_v1::client::zwp_virtual_keyboard_v1::ZwpVirtualKeyboardV1;
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_frame_v1;
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_frame_v1::ZwlrScreencopyFrameV1;
use wayland_protocols_wlr::screencopy::v1::client::zwlr_screencopy_manager_v1::ZwlrScreencopyManagerV1;
use wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_manager_v1::ZwlrVirtualPointerManagerV1;
use wayland_protocols_wlr::virtual_pointer::v1::client::zwlr_virtual_pointer_v1::ZwlrVirtualPointerV1;

use crate::x11::named_symbol;
use crate::x11::symbol_of;

/// How many different characters one keyboard layout is given at most.
const KEYS_PER_LAYOUT: usize = 100;
/// What one notch of a wheel scrolls by, as compositors count it.
const NOTCH: f64 = 15.0;

/// The connection stays open between actions: a pointer that goes away
/// lets go of its buttons, which would end a drag halfway.
#[derive(Default)]
pub(crate) struct WaylandDesktop {
    session: Mutex<Option<Session>>,
}

struct Session {
    queue: EventQueue<Answers>,
    answers: Answers,
    shm: WlShm,
    output: WlOutput,
    seat: WlSeat,
    copier: ZwlrScreencopyManagerV1,
    keyboards: ZwpVirtualKeyboardManagerV1,
    pointer: ZwlrVirtualPointerV1,
    started: Instant,
    /// The picture's size, which positions are given in.
    size: Option<(u32, u32)>,
    /// Where the pointer was last put. Wayland does not tell.
    at: Option<(i32, i32)>,
}

/// What the compositor said about the picture being taken.
#[derive(Default)]
struct Answers {
    buffer: Option<(WEnum<Format>, u32, u32, u32)>,
    upside_down: bool,
    copied: Option<bool>,
}

fn failed(what: &str) -> impl Fn(&dyn std::fmt::Display) -> String + '_ {
    move |err| format!("{what}: {err}")
}

fn unsupported() -> String {
    "this Wayland desktop does not let programs use the mouse and keyboard".to_string()
}

/// Whether this desktop has what [`WaylandDesktop`] needs.
pub(crate) fn offered() -> bool {
    let Ok(connection) = Connection::connect_to_env() else {
        return false;
    };
    registry_queue_init::<Answers>(&connection).is_ok_and(|(globals, _)| {
        globals.contents().with_list(|list| {
            [
                ZwlrScreencopyManagerV1::interface().name,
                ZwlrVirtualPointerManagerV1::interface().name,
                ZwpVirtualKeyboardManagerV1::interface().name,
            ]
            .iter()
            .all(|needed| list.iter().any(|has| has.interface == *needed))
        })
    })
}

impl Session {
    fn open() -> Result<Self, String> {
        let connection = Connection::connect_to_env()
            .map_err(|err| failed("the Wayland desktop could not be opened")(&err))?;
        let (globals, queue) = registry_queue_init::<Answers>(&connection)
            .map_err(|err| failed("the Wayland desktop did not answer")(&err))?;
        let handle = queue.handle();
        let missing = |_| unsupported();
        let pointers: ZwlrVirtualPointerManagerV1 =
            globals.bind(&handle, 1..=2, ()).map_err(missing)?;
        let seat: WlSeat = globals.bind(&handle, 1..=1, ()).map_err(missing)?;
        let output: WlOutput = globals.bind(&handle, 1..=1, ()).map_err(missing)?;
        let pointer = if pointers.version() >= 2 {
            pointers.create_virtual_pointer_with_output(Some(&seat), Some(&output), &handle, ())
        } else {
            pointers.create_virtual_pointer(Some(&seat), &handle, ())
        };
        Ok(Self {
            shm: globals.bind(&handle, 1..=1, ()).map_err(missing)?,
            // Version 1 offers one kind of buffer and asks for the copy at once.
            copier: globals.bind(&handle, 1..=1, ()).map_err(missing)?,
            keyboards: globals.bind(&handle, 1..=1, ()).map_err(missing)?,
            output,
            seat,
            pointer,
            queue,
            answers: Answers::default(),
            started: Instant::now(),
            size: None,
            at: None,
        })
    }

    fn time(&self) -> u32 {
        self.started.elapsed().as_millis() as u32
    }

    /// Waits until the compositor has handled everything sent so far.
    fn sync(&mut self) -> Result<(), String> {
        self.queue
            .roundtrip(&mut self.answers)
            .map(|_| ())
            .map_err(|err| failed("the Wayland desktop did not answer")(&err))
    }

    fn wait(&mut self, ready: impl Fn(&Answers) -> bool) -> Result<(), String> {
        while !ready(&self.answers) {
            self.queue
                .blocking_dispatch(&mut self.answers)
                .map_err(|err| failed("the Wayland desktop did not answer")(&err))?;
        }
        Ok(())
    }

    fn capture(&mut self) -> Result<Frame, String> {
        let refused = || "the desktop refused a picture of the screen".to_string();
        let unwritable = failed("the picture could not be stored");
        self.answers = Answers::default();
        let handle = self.queue.handle();
        let frame = self.copier.capture_output(1, &self.output, &handle, ());
        self.wait(|answers| answers.buffer.is_some() || answers.copied.is_some())?;
        let (format, width, height, stride) = self.answers.buffer.ok_or_else(refused)?;
        let bytes = u64::from(stride) * u64::from(height);
        let mut file = tempfile::tempfile().map_err(|err| unwritable(&err))?;
        file.set_len(bytes).map_err(|err| unwritable(&err))?;
        let size = |value: u64| i32::try_from(value).map_err(|err| unwritable(&err));
        let pool = self
            .shm
            .create_pool(file.as_fd(), size(bytes)?, &handle, ());
        let format = format
            .into_result()
            .map_err(|_| "the screen has a colour format that is not supported".to_string())?;
        let buffer = pool.create_buffer(
            0,
            size(width.into())?,
            size(height.into())?,
            size(stride.into())?,
            format,
            &handle,
            (),
        );
        frame.copy(&buffer);
        let copied = self.wait(|answers| answers.copied.is_some());
        frame.destroy();
        buffer.destroy();
        pool.destroy();
        copied?;
        if self.answers.copied != Some(true) {
            return Err(refused());
        }
        let mut data = Vec::new();
        file.rewind().map_err(|err| unwritable(&err))?;
        file.read_to_end(&mut data)
            .map_err(|err| unwritable(&err))?;
        let rgba = to_rgba(
            &data,
            format,
            width as usize,
            stride as usize,
            self.answers.upside_down,
        )?;
        self.size = Some((width, height));
        Ok(Frame {
            width,
            height,
            rgba,
        })
    }

    fn move_to(&mut self, x: i32, y: i32) -> Result<(), String> {
        let (width, height) = match self.size {
            Some(size) => size,
            None => {
                let frame = self.capture()?;
                (frame.width, frame.height)
            }
        };
        let inside = |value: i32, end: u32| value.clamp(0, end.saturating_sub(1) as i32);
        let (x, y) = (inside(x, width), inside(y, height));
        self.pointer
            .motion_absolute(self.time(), x as u32, y as u32, width, height);
        self.pointer.frame();
        self.at = Some((x, y));
        self.sync()
    }

    fn button(&mut self, button: Button, state: ButtonState) -> Result<(), String> {
        self.pointer.button(self.time(), button_code(button), state);
        self.pointer.frame();
        self.sync()
    }

    fn scroll(&mut self, down: i32, right: i32) -> Result<(), String> {
        for (amount, axis) in [
            (down, Axis::VerticalScroll),
            (right, Axis::HorizontalScroll),
        ] {
            let step = amount.signum();
            for _ in 0..amount.unsigned_abs() {
                self.pointer.axis_source(AxisSource::Wheel);
                self.pointer
                    .axis_discrete(self.time(), axis, f64::from(step) * NOTCH, step);
                self.pointer.frame();
            }
        }
        self.sync()
    }

    /// A keyboard with `layout`, for one action.
    fn keyboard(&mut self, layout: &Layout) -> Result<ZwpVirtualKeyboardV1, String> {
        let unwritable = failed("the keyboard layout could not be stored");
        let mut text = layout.keymap();
        text.push('\0');
        let mut file = tempfile::tempfile().map_err(|err| unwritable(&err))?;
        file.write_all(text.as_bytes())
            .map_err(|err| unwritable(&err))?;
        let handle = self.queue.handle();
        let keyboard = self
            .keyboards
            .create_virtual_keyboard(&self.seat, &handle, ());
        keyboard.keymap(KeymapFormat::XkbV1 as u32, file.as_fd(), text.len() as u32);
        self.sync()?;
        // Programs read the new layout before the first key arrives.
        std::thread::sleep(Duration::from_millis(30));
        Ok(keyboard)
    }

    fn type_text(&mut self, text: &str) -> Result<(), String> {
        let symbols: Vec<u32> = text.replace("\r\n", "\n").chars().map(symbol_of).collect();
        for part in parts(&symbols) {
            let layout = Layout::of(part);
            let keyboard = self.keyboard(&layout)?;
            for symbol in part {
                let code = layout.code(*symbol).ok_or("a character has no key")?;
                keyboard.key(self.time(), code, 1);
                keyboard.key(self.time(), code, 0);
                self.sync()?;
                std::thread::sleep(Duration::from_millis(2));
            }
            self.sync()?;
            std::thread::sleep(Duration::from_millis(20));
            keyboard.destroy();
        }
        self.sync()
    }

    fn keys(&mut self, keys: &[String]) -> Result<(), String> {
        let symbols = keys
            .iter()
            .map(|name| named_symbol(name).ok_or(format!("unknown key {name:?}")))
            .collect::<Result<Vec<_>, _>>()?;
        let layout = Layout::of(&symbols);
        let codes: Vec<u32> = symbols.iter().filter_map(|s| layout.code(*s)).collect();
        let keyboard = self.keyboard(&layout)?;
        let mut held = 0;
        for (name, code) in keys.iter().zip(&codes) {
            keyboard.key(self.time(), *code, 1);
            if let Some(modifier) = modifier(name) {
                held |= modifier;
                keyboard.modifiers(held, 0, 0, 0);
            }
        }
        for code in codes.iter().rev() {
            keyboard.key(self.time(), *code, 0);
        }
        keyboard.modifiers(0, 0, 0, 0);
        self.sync()?;
        std::thread::sleep(Duration::from_millis(20));
        keyboard.destroy();
        self.sync()
    }
}

/// The text in pieces that fit one layout each.
fn parts(symbols: &[u32]) -> Vec<&[u32]> {
    let mut parts = Vec::new();
    let mut seen = BTreeSet::new();
    let mut start = 0;
    for (at, symbol) in symbols.iter().enumerate() {
        seen.insert(*symbol);
        if seen.len() > KEYS_PER_LAYOUT {
            parts.push(&symbols[start..at]);
            start = at;
            seen = BTreeSet::from([*symbol]);
        }
    }
    if start < symbols.len() {
        parts.push(&symbols[start..]);
    }
    parts
}

/// A keyboard layout made for one action: a key for every symbol in it.
struct Layout(Vec<(u32, u32)>);

impl Layout {
    fn of(symbols: &[u32]) -> Self {
        let symbols: BTreeSet<u32> = symbols.iter().copied().collect();
        // Codes no key of the table below has.
        let mut spare = 128..=247;
        Self(
            symbols
                .into_iter()
                .filter_map(|symbol| Some((symbol, usual_code(symbol).or_else(|| spare.next())?)))
                .collect(),
        )
    }

    fn code(&self, symbol: u32) -> Option<u32> {
        self.0
            .iter()
            .find(|(of, _)| *of == symbol)
            .map(|(_, code)| *code)
    }

    fn keymap(&self) -> String {
        let (mut codes, mut symbols) = (String::new(), String::new());
        for (symbol, code) in &self.0 {
            // A layout counts keys from 8.
            let _ = writeln!(codes, "<K{code}> = {};", code + 8);
            let shifted = u8::try_from(*symbol)
                .ok()
                .filter(u8::is_ascii_lowercase)
                .map(|letter| format!(", {:#x}", letter.to_ascii_uppercase()))
                .unwrap_or_default();
            let _ = writeln!(symbols, "key <K{code}> {{ [ {symbol:#x}{shifted} ] }};");
        }
        format!(
            "xkb_keymap {{\n\
             xkb_keycodes \"ramharness\" {{\nminimum = 8;\nmaximum = 255;\n{codes}}};\n\
             xkb_types \"ramharness\" {{ include \"complete\" }};\n\
             xkb_compatibility \"ramharness\" {{ include \"complete\" }};\n\
             xkb_symbols \"ramharness\" {{\n{symbols}}};\n}};\n"
        )
    }
}

/// The code a usual keyboard sends for a symbol. Some programs look at
/// where a key is, not only at what is on it.
fn usual_code(symbol: u32) -> Option<u32> {
    const ROWS: [(u32, &str); 4] = [
        (2, "1234567890-="),
        (16, "qwertyuiop[]"),
        (30, "asdfghjkl;'`"),
        (43, "\\zxcvbnm,./"),
    ];
    if let Some(c) = char::from_u32(symbol).filter(char::is_ascii_graphic) {
        return ROWS
            .iter()
            .find_map(|(first, row)| Some(first + row.find(c)? as u32));
    }
    Some(match symbol {
        0x20 => 57,
        0xff1b => 1,
        0xff08 => 14,
        0xff09 => 15,
        0xff0d => 28,
        0xffe3 => 29,
        0xffe1 => 42,
        0xffe9 => 56,
        0xffeb => 125,
        0xff50 => 102,
        0xff52 => 103,
        0xff55 => 104,
        0xff51 => 105,
        0xff53 => 106,
        0xff57 => 107,
        0xff54 => 108,
        0xff56 => 109,
        0xff63 => 110,
        0xffff => 111,
        // F1 to F10, then F11 and F12.
        0xffbe..=0xffc7 => 59 + symbol - 0xffbe,
        0xffc8 | 0xffc9 => 87 + symbol - 0xffc8,
        _ => return None,
    })
}

/// The bit a held key sets for the keys after it.
fn modifier(name: &str) -> Option<u32> {
    Some(match name {
        "shift" => 1,
        "ctrl" => 4,
        "alt" => 8,
        "win" => 64,
        _ => return None,
    })
}

pub(crate) fn button_code(button: Button) -> u32 {
    match button {
        Button::Left => 0x110,
        Button::Right => 0x111,
        Button::Middle => 0x112,
    }
}

fn to_rgba(
    data: &[u8],
    format: Format,
    width: usize,
    stride: usize,
    upside_down: bool,
) -> Result<Vec<u8>, String> {
    // Formats are named from the highest byte, and stored from the lowest.
    let (bytes, red, blue) = match format {
        Format::Xrgb8888 | Format::Argb8888 => (4, 2, 0),
        Format::Xbgr8888 | Format::Abgr8888 => (4, 0, 2),
        Format::Rgb888 => (3, 2, 0),
        Format::Bgr888 => (3, 0, 2),
        other => {
            return Err(format!(
                "the screen has a colour format that is not supported ({other:?})"
            ));
        }
    };
    if width == 0 || stride < width * bytes {
        return Err("the screen's picture has no usable size".to_string());
    }
    let mut rows: Vec<&[u8]> = data.chunks_exact(stride).collect();
    if upside_down {
        rows.reverse();
    }
    let pixels = rows
        .into_iter()
        .flat_map(|row| row[..width * bytes].chunks_exact(bytes));
    Ok(pixels
        .flat_map(|pixel| [pixel[red], pixel[1], pixel[blue], 255])
        .collect())
}

impl WaylandDesktop {
    /// Does one action. After a failure the next one starts a new
    /// connection, as the desktop may have been restarted.
    fn with<T>(&self, act: impl FnOnce(&mut Session) -> Result<T, String>) -> Result<T, String> {
        let mut slot: MutexGuard<'_, Option<Session>> =
            self.session.lock().unwrap_or_else(PoisonError::into_inner);
        let mut session = match slot.take() {
            Some(session) => session,
            None => Session::open()?,
        };
        let done = act(&mut session)?;
        *slot = Some(session);
        Ok(done)
    }
}

impl Desktop for WaylandDesktop {
    fn capture(&self) -> Result<Frame, String> {
        self.with(Session::capture)
    }

    fn move_to(&self, x: i32, y: i32) -> Result<(), String> {
        self.with(|session| session.move_to(x, y))
    }

    fn cursor(&self) -> Result<(i32, i32), String> {
        self.with(|session| Ok(session.at))?.ok_or_else(|| {
            "a Wayland desktop does not tell where the pointer is: move it first".to_string()
        })
    }

    fn press(&self, button: Button) -> Result<(), String> {
        self.with(|session| session.button(button, ButtonState::Pressed))
    }

    fn release(&self, button: Button) -> Result<(), String> {
        self.with(|session| session.button(button, ButtonState::Released))
    }

    fn type_text(&self, text: &str) -> Result<(), String> {
        self.with(|session| session.type_text(text))
    }

    fn keys(&self, keys: &[String]) -> Result<(), String> {
        self.with(|session| session.keys(keys))
    }

    fn scroll(&self, down: i32, right: i32) -> Result<(), String> {
        self.with(|session| session.scroll(down, right))
    }
}

impl Dispatch<ZwlrScreencopyFrameV1, ()> for Answers {
    fn event(
        answers: &mut Self,
        _: &ZwlrScreencopyFrameV1,
        event: zwlr_screencopy_frame_v1::Event,
        (): &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwlr_screencopy_frame_v1::Event;
        use zwlr_screencopy_frame_v1::Flags;
        match event {
            Event::Buffer {
                format,
                width,
                height,
                stride,
            } => answers.buffer = Some((format, width, height, stride)),
            Event::Flags { flags } => {
                answers.upside_down = flags
                    .into_result()
                    .is_ok_and(|flags| flags.contains(Flags::YInvert));
            }
            Event::Ready { .. } => answers.copied = Some(true),
            Event::Failed => answers.copied = Some(false),
            _ => {}
        }
    }
}

impl Dispatch<WlRegistry, GlobalListContents> for Answers {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

delegate_noop!(Answers: ignore WlShm);
delegate_noop!(Answers: ignore WlOutput);
delegate_noop!(Answers: ignore WlSeat);
delegate_noop!(Answers: ignore WlBuffer);
delegate_noop!(Answers: WlShmPool);
delegate_noop!(Answers: ZwlrScreencopyManagerV1);
delegate_noop!(Answers: ZwpVirtualKeyboardManagerV1);
delegate_noop!(Answers: ZwpVirtualKeyboardV1);
delegate_noop!(Answers: ZwlrVirtualPointerManagerV1);
delegate_noop!(Answers: ZwlrVirtualPointerV1);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_layout_has_a_key_for_every_symbol() {
        let symbols: Vec<u32> = "aA€\n".chars().map(symbol_of).collect();
        let layout = Layout::of(&symbols);
        let codes: BTreeSet<u32> = symbols.iter().filter_map(|s| layout.code(*s)).collect();
        assert_eq!(codes.len(), 4, "each has its own key");
        assert_eq!(layout.code(symbol_of('a')), Some(30));
        assert_eq!(usual_code(symbol_of('z')), Some(44));
        assert_eq!(usual_code(0xffc9), Some(88), "F12");
        let keymap = layout.keymap();
        assert!(keymap.contains("<K30> = 38;"), "{keymap}");
        assert!(keymap.contains("key <K30> { [ 0x61, 0x41 ] };"), "{keymap}");
        assert!(keymap.contains("0x10020ac"), "{keymap}");
    }

    #[test]
    fn long_texts_are_typed_with_several_layouts() {
        let symbols: Vec<u32> = (0x4e00..0x4e00 + 250).collect();
        let parts = parts(&symbols);
        assert_eq!(
            parts.iter().map(|part| part.len()).collect::<Vec<_>>(),
            [100, 100, 50]
        );
        for part in parts {
            let layout = Layout::of(part);
            assert!(part.iter().all(|symbol| layout.code(*symbol).is_some()));
        }
        assert!(super::parts(&[]).is_empty());
    }

    #[test]
    fn pictures_become_rgba() {
        // Two rows of one pixel, with four bytes of padding each.
        let data = [1, 2, 3, 0, 9, 9, 9, 9, 4, 5, 6, 0, 9, 9, 9, 9];
        let picture = |format, flip| to_rgba(&data, format, 1, 8, flip);
        assert_eq!(
            picture(Format::Xrgb8888, false),
            Ok(vec![3, 2, 1, 255, 6, 5, 4, 255])
        );
        assert_eq!(
            picture(Format::Xbgr8888, true),
            Ok(vec![4, 5, 6, 255, 1, 2, 3, 255])
        );
        assert!(picture(Format::C8, false).is_err());
    }

    /// Runs only where a test desktop is set up for it.
    #[test]
    #[ignore = "needs a wlroots desktop with a terminal in front"]
    fn a_real_desktop_is_seen_and_used() -> Result<(), String> {
        let desktop = WaylandDesktop::default();
        let frame = desktop.capture()?;
        assert_eq!(
            frame.rgba.len(),
            frame.width as usize * frame.height as usize * 4
        );
        desktop.move_to(200, 150)?;
        assert_eq!(desktop.cursor()?, (200, 150));
        desktop.press(Button::Left)?;
        desktop.move_to(400, 150)?;
        desktop.release(Button::Left)?;
        desktop.scroll(2, 0)?;
        desktop.type_text("echo 'Héllo €, Ünï 漢字' > \"$XDG_RUNTIME_DIR/native\"")?;
        desktop.keys(&["enter".to_string()])?;
        desktop.type_text("wrong")?;
        desktop.keys(&["ctrl".to_string(), "u".to_string()])?;
        desktop.type_text("touch \"$XDG_RUNTIME_DIR/erased\"\n")?;
        std::thread::sleep(Duration::from_millis(500));
        let folder =
            std::path::PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default());
        let typed = std::fs::read_to_string(folder.join("native")).unwrap_or_default();
        assert_eq!(typed, "Héllo €, Ünï 漢字\n");
        assert!(
            folder.join("erased").exists(),
            "Ctrl+U took the wrong word away"
        );
        let after = desktop.capture()?;
        assert_ne!(frame.rgba, after.rgba, "the typing is on the picture");
        Ok(())
    }
}
