//! The Linux desktop over Wayland where only the desktop itself may take
//! pictures and move the mouse, as on GNOME and KDE: through its portal.
//! The desktop asks the user once for each start of ramharness, in a window
//! of its own, and shows that the screen is shared for as long as it is.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;
use std::sync::PoisonError;
use std::sync::mpsc;
use std::time::Duration;

use ram_agent::computer::Button;
use ram_agent::computer::Desktop;
use ram_agent::computer::Frame;
use zbus::blocking::Connection;
use zbus::blocking::Proxy;
use zbus::zvariant::DynamicType;
use zbus::zvariant::OwnedObjectPath;
use zbus::zvariant::OwnedValue;
use zbus::zvariant::Value;

use crate::wayland::button_code;
use crate::x11::SHIFT;
use crate::x11::named_symbol;
use crate::x11::symbol_of;

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PLACE: &str = "/org/freedesktop/portal/desktop";
const HANDS: &str = "org.freedesktop.portal.RemoteDesktop";
const EYES: &str = "org.freedesktop.portal.ScreenCast";
const PICTURE: &str = "org.freedesktop.portal.Screenshot";
/// How long the user has to answer the desktop's question.
const ANSWER: Duration = Duration::from_secs(120);

/// The devices asked for, as the portal counts them.
const KEYBOARD_AND_MOUSE: u32 = 3;

type Options<'a> = HashMap<&'a str, Value<'a>>;
type Results = HashMap<String, OwnedValue>;

#[derive(Default)]
pub(crate) struct PortalDesktop {
    session: Mutex<Option<Session>>,
}

struct Session {
    bus: Connection,
    handle: OwnedObjectPath,
    screens: Vec<Screen>,
    /// The size of the last picture, which positions are given in.
    size: Option<(u32, u32)>,
    /// Where the pointer was last put. The desktop does not tell.
    at: Option<(i32, i32)>,
}

/// One monitor the user shared, in the desktop's own measure.
#[derive(Debug, Clone, PartialEq)]
struct Screen {
    stream: u32,
    at: (i32, i32),
    size: (i32, i32),
}

fn failed(what: &str) -> impl Fn(&dyn std::fmt::Display) -> String + '_ {
    move |err| format!("{what}: {err}")
}

fn portal<'a>(bus: &Connection, part: &'a str) -> Result<Proxy<'a>, String> {
    Proxy::new(bus, PORTAL, PLACE, part)
        .map_err(|err| failed("the desktop's portal could not be reached")(&err))
}

/// Asks the portal for something it answers later, once the user has
/// decided. `body` gets the options with the request's name in them.
fn ask<B>(
    bus: &Connection,
    part: &str,
    method: &str,
    body: impl FnOnce(Options<'static>) -> B,
) -> Result<Results, String>
where
    B: serde::Serialize + DynamicType,
{
    let broken = failed("the desktop's portal did not answer");
    let name = bus
        .unique_name()
        .ok_or("the desktop's message bus gave no name")?;
    let sender = name.trim_start_matches(':').replace('.', "_");
    let place = format!("{PLACE}/request/{sender}/ramharness_{method}");
    let request = Proxy::new(bus, PORTAL, place, "org.freedesktop.portal.Request")
        .map_err(|err| broken(&err))?;
    // Listening starts before asking, so a quick answer is not missed.
    let mut answers = request
        .receive_signal("Response")
        .map_err(|err| broken(&err))?;
    let options = Options::from([("handle_token", Value::from(format!("ramharness_{method}")))]);
    portal(bus, part)?
        .call_method(method, &body(options))
        .map_err(|err| broken(&err))?;
    let (tell, hear) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = tell.send(answers.next());
    });
    let answer = hear
        .recv_timeout(ANSWER)
        .map_err(|_| "nobody answered the desktop's question about sharing the screen")?
        .ok_or("the desktop's portal went away")?;
    let (code, results): (u32, Results) =
        answer.body().deserialize().map_err(|err| broken(&err))?;
    match code {
        0 => Ok(results),
        1 => Err(
            "the user said no when the desktop asked. Do not ask again unless they want you to"
                .to_string(),
        ),
        _ if part == PICTURE => Err(
            "the desktop refuses pictures of the screen, and remembers an earlier no. Tell the \
             user: allow screenshots for applications in the desktop's privacy settings"
                .to_string(),
        ),
        _ => Err("the desktop refused to share the screen".to_string()),
    }
}

/// A pair of numbers in a stream's facts, such as its size.
fn pair(facts: &Results, name: &str) -> Option<(i32, i32)> {
    facts.get(name)?.try_clone().ok()?.try_into().ok()
}

fn screens(results: &Results) -> Vec<Screen> {
    let streams: Vec<(u32, Results)> = results
        .get("streams")
        .and_then(|streams| streams.try_clone().ok()?.try_into().ok())
        .unwrap_or_default();
    streams
        .into_iter()
        .filter_map(|(stream, facts)| {
            Some(Screen {
                stream,
                at: pair(&facts, "position").unwrap_or_default(),
                size: pair(&facts, "size").filter(|(w, h)| *w > 0 && *h > 0)?,
            })
        })
        .collect()
}

/// The monitor and the place on it for a point of the picture. The picture
/// shows all monitors, in pixels; the desktop measures in its own units,
/// which are larger on a screen that is scaled.
fn on_screen(
    screens: &[Screen],
    picture: (u32, u32),
    point: (i32, i32),
) -> Result<(u32, f64, f64), String> {
    let edge = |at: fn(&Screen) -> i32| screens.iter().map(at);
    let left = edge(|s| s.at.0).min().unwrap_or_default();
    let top = edge(|s| s.at.1).min().unwrap_or_default();
    let width = edge(|s| s.at.0 + s.size.0).max().unwrap_or_default() - left;
    let height = edge(|s| s.at.1 + s.size.1).max().unwrap_or_default() - top;
    let across = f64::from(width) / f64::from(picture.0.max(1));
    let along = f64::from(height) / f64::from(picture.1.max(1));
    if (across / along - 1.0).abs() > 0.02 || !(across / along).is_finite() {
        return Err(
            "only some of the screens are shared. Tell the user: restart ramharness and pick all \
             screens when the desktop asks"
                .to_string(),
        );
    }
    let x = f64::from(point.0) * across + f64::from(left);
    let y = f64::from(point.1) * along + f64::from(top);
    screens
        .iter()
        .find_map(|screen| {
            let (x, y) = (x - f64::from(screen.at.0), y - f64::from(screen.at.1));
            let inside = x >= 0.0
                && y >= 0.0
                && x < f64::from(screen.size.0)
                && y < f64::from(screen.size.1);
            inside.then_some((screen.stream, x, y))
        })
        .ok_or_else(|| "no screen is at that place".to_string())
}

/// The file behind a `file://` address.
fn file_of(uri: &str) -> Option<PathBuf> {
    let mut bytes = uri.strip_prefix("file://")?.bytes();
    let mut path = Vec::new();
    while let Some(byte) = bytes.next() {
        path.push(if byte == b'%' {
            let code = [bytes.next()?, bytes.next()?];
            u8::from_str_radix(std::str::from_utf8(&code).ok()?, 16).ok()?
        } else {
            byte
        });
    }
    use std::os::unix::ffi::OsStringExt as _;
    Some(PathBuf::from(std::ffi::OsString::from_vec(path)))
}

impl Session {
    fn open() -> Result<Self, String> {
        let bus = Connection::session()
            .map_err(|err| failed("the desktop's message bus could not be reached")(&err))?;
        let made = ask(&bus, HANDS, "CreateSession", |mut options| {
            options.insert("session_handle_token", "ramharness".into());
            (options,)
        })?;
        let handle: String = made
            .get("session_handle")
            .and_then(|handle| handle.try_clone().ok()?.try_into().ok())
            .ok_or("the desktop started no session")?;
        let handle = OwnedObjectPath::try_from(handle)
            .map_err(|err| failed("the desktop started no session")(&err))?;
        ask(&bus, HANDS, "SelectDevices", |mut options| {
            options.insert("types", KEYBOARD_AND_MOUSE.into());
            (&handle, options)
        })?;
        ask(&bus, EYES, "SelectSources", |mut options| {
            // Whole screens, and all of them.
            options.insert("types", 1u32.into());
            options.insert("multiple", true.into());
            (&handle, options)
        })?;
        let shared = ask(&bus, HANDS, "Start", |options| (&handle, "", options))?;
        let devices: u32 = shared
            .get("devices")
            .and_then(|devices| devices.try_clone().ok()?.try_into().ok())
            .unwrap_or_default();
        if devices & KEYBOARD_AND_MOUSE != KEYBOARD_AND_MOUSE {
            return Err(
                "the user shared the screen without the mouse and keyboard. Tell them: when the \
                 desktop asks again, turn on \"Allow Remote Interaction\" before choosing Share"
                    .to_string(),
            );
        }
        let screens = screens(&shared);
        if screens.is_empty() {
            return Err("the desktop shared no screen".to_string());
        }
        let session = Self {
            bus,
            handle,
            screens,
            size: None,
            at: None,
        };
        // The desktop makes the keyboard with the first key, and loses that key.
        session.keys(&[SHIFT])?;
        std::thread::sleep(Duration::from_millis(300));
        Ok(session)
    }

    /// Hands one event of the mouse or the keyboard to the desktop.
    fn send<B>(
        &self,
        method: &str,
        body: impl FnOnce(OwnedObjectPath, Options<'static>) -> B,
    ) -> Result<(), String>
    where
        B: serde::Serialize + DynamicType,
    {
        portal(&self.bus, HANDS)?
            .call_method(method, &body(self.handle.clone(), Options::new()))
            .map(|_| ())
            .map_err(|err| failed("the desktop did not take the input")(&err))
    }

    fn capture(&mut self) -> Result<Frame, String> {
        let shot = ask(&self.bus, PICTURE, "Screenshot", |mut options| {
            options.insert("interactive", false.into());
            options.insert("modal", false.into());
            ("", options)
        })?;
        let uri: String = shot
            .get("uri")
            .and_then(|uri| uri.try_clone().ok()?.try_into().ok())
            .ok_or("the desktop gave no picture")?;
        let file = file_of(&uri).ok_or("the desktop gave no picture")?;
        let bytes = std::fs::read(&file);
        // The desktop puts it among the user's pictures.
        let _ = std::fs::remove_file(&file);
        let unreadable = failed("the picture could not be read");
        let bytes = bytes.map_err(|err| unreadable(&err))?;
        let picture = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
            .map_err(|err| unreadable(&err))?
            .into_rgba8();
        let (width, height) = picture.dimensions();
        self.size = Some((width, height));
        Ok(Frame {
            width,
            height,
            rgba: picture.into_raw(),
        })
    }

    fn move_to(&mut self, x: i32, y: i32) -> Result<(), String> {
        let size = match self.size {
            Some(size) => size,
            None => {
                let frame = self.capture()?;
                (frame.width, frame.height)
            }
        };
        let inside = |value: i32, end: u32| value.clamp(0, end.saturating_sub(1) as i32);
        let point = (inside(x, size.0), inside(y, size.1));
        let (stream, x, y) = on_screen(&self.screens, size, point)?;
        self.send("NotifyPointerMotionAbsolute", |session, options| {
            (session, options, stream, x, y)
        })?;
        self.at = Some(point);
        Ok(())
    }

    fn button(&self, button: Button, down: bool) -> Result<(), String> {
        self.send("NotifyPointerButton", |session, options| {
            (
                session,
                options,
                button_code(button) as i32,
                u32::from(down),
            )
        })
    }

    fn key(&self, symbol: u32, down: bool) -> Result<(), String> {
        self.send("NotifyKeyboardKeysym", |session, options| {
            (session, options, symbol as i32, u32::from(down))
        })
    }

    fn type_text(&self, text: &str) -> Result<(), String> {
        for c in text.replace("\r\n", "\n").chars() {
            self.key(symbol_of(c), true)?;
            self.key(symbol_of(c), false)?;
            std::thread::sleep(Duration::from_millis(2));
        }
        Ok(())
    }

    fn keys(&self, symbols: &[u32]) -> Result<(), String> {
        let pressed = symbols
            .iter()
            .try_for_each(|symbol| self.key(*symbol, true));
        // Let go whatever happened, so no key is left down.
        for symbol in symbols.iter().rev() {
            self.key(*symbol, false)?;
        }
        pressed
    }

    fn scroll(&self, down: i32, right: i32) -> Result<(), String> {
        for (steps, axis) in [(down, 0u32), (right, 1u32)] {
            for _ in 0..steps.unsigned_abs() {
                self.send("NotifyPointerAxisDiscrete", |session, options| {
                    (session, options, axis, steps.signum())
                })?;
            }
        }
        Ok(())
    }
}

impl PortalDesktop {
    /// Does one action. After a failure the next one asks the desktop anew,
    /// as the user may have ended the sharing.
    fn with<T>(&self, act: impl FnOnce(&mut Session) -> Result<T, String>) -> Result<T, String> {
        let mut slot = self.session.lock().unwrap_or_else(PoisonError::into_inner);
        let mut session = match slot.take() {
            Some(session) => session,
            None => Session::open()?,
        };
        let done = act(&mut session)?;
        *slot = Some(session);
        Ok(done)
    }
}

impl Desktop for PortalDesktop {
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
        self.with(|session| session.button(button, true))
    }

    fn release(&self, button: Button) -> Result<(), String> {
        self.with(|session| session.button(button, false))
    }

    fn type_text(&self, text: &str) -> Result<(), String> {
        self.with(|session| session.type_text(text))?;
        let foreign: String = text.chars().filter(|c| !c.is_ascii()).take(20).collect();
        if foreign.is_empty() {
            return Ok(());
        }
        Err(format!(
            "typed, but this desktop leaves out characters that are not on the user's keyboard. \
             Look at a screenshot whether these arrived: {foreign}"
        ))
    }

    fn keys(&self, keys: &[String]) -> Result<(), String> {
        let symbols = keys
            .iter()
            .map(|name| named_symbol(name).ok_or(format!("unknown key {name:?}")))
            .collect::<Result<Vec<_>, _>>()?;
        self.with(|session| session.keys(&symbols))
    }

    fn scroll(&self, down: i32, right: i32) -> Result<(), String> {
        self.with(|session| session.scroll(down, right))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_point_of_the_picture_is_found_on_its_screen() {
        let one = [Screen {
            stream: 7,
            at: (0, 0),
            size: (1280, 720),
        }];
        // Twice the pixels: a screen scaled to 200%.
        assert_eq!(
            on_screen(&one, (2560, 1440), (100, 50)),
            Ok((7, 50.0, 25.0))
        );
        let two = [
            one[0].clone(),
            Screen {
                stream: 8,
                at: (1280, 0),
                size: (1280, 720),
            },
        ];
        assert_eq!(on_screen(&two, (2560, 720), (1300, 5)), Ok((8, 20.0, 5.0)));
        assert!(
            on_screen(&one, (2560, 720), (1300, 5)).is_err(),
            "one is not shared"
        );
    }

    #[test]
    fn a_file_address_becomes_a_path() {
        assert_eq!(
            file_of("file:///home/me/Bild%20schirm/%C3%A4.png"),
            Some(PathBuf::from("/home/me/Bild schirm/ä.png"))
        );
        assert_eq!(file_of("https://example.com"), None);
    }

    /// Runs only where a test desktop is set up for it.
    #[test]
    #[ignore = "needs a GNOME or KDE desktop with a terminal in front, and a yes to its question"]
    fn a_real_desktop_is_seen_and_used() -> Result<(), String> {
        let desktop = PortalDesktop::default();
        let frame = desktop.capture()?;
        desktop.move_to(600, 400)?;
        assert_eq!(desktop.cursor()?, (600, 400));
        desktop.press(Button::Left)?;
        desktop.release(Button::Left)?;
        desktop.scroll(1, 0)?;
        desktop.type_text("echo 'Hello, World: 100%' > \"$XDG_RUNTIME_DIR/native\"")?;
        desktop.keys(&["enter".to_string()])?;
        desktop.type_text("wrong")?;
        desktop.keys(&["ctrl".to_string(), "u".to_string()])?;
        desktop.type_text("touch \"$XDG_RUNTIME_DIR/erased\"\n")?;
        std::thread::sleep(Duration::from_millis(800));
        let folder = PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR").unwrap_or_default());
        let typed = std::fs::read_to_string(folder.join("native")).unwrap_or_default();
        assert_eq!(typed, "Hello, World: 100%\n");
        assert!(
            folder.join("erased").exists(),
            "Ctrl+U took the wrong word away"
        );
        assert!(
            desktop.type_text("é").is_err(),
            "it may be missing, so it is said"
        );
        assert_ne!(
            frame.rgba,
            desktop.capture()?.rgba,
            "the typing is on the picture"
        );
        Ok(())
    }
}
