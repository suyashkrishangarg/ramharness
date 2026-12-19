//! Desktop computer use (ADR 0048): the `computer` tool sees the screen and
//! moves the mouse and keyboard, through a [`Desktop`] the host provides.
//!
//! The model sees screenshots scaled down to [`MAX_SIDE`]; coordinates it
//! sends are in that picture and are mapped back to the screen. Actions go
//! through the permission policy as browser calls, so they are asked about
//! unless a mode or rule allows them.

use std::sync::Arc;
use std::sync::Mutex;

use base64::Engine;
use serde_json::Value;
use serde_json::json;

use crate::model::ToolSchema;

pub const COMPUTER_TOOL: &str = "computer";
/// The longest side of the screenshot the model sees.
pub const MAX_SIDE: u32 = 1280;
/// The longest `wait`.
const MAX_WAIT_SECS: f64 = 10.0;
/// The most characters one `type` sends.
const MAX_TYPE_CHARS: usize = 2000;

/// The screen's pixels: RGBA, row by row, top first.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

/// What the host can do with its screen, mouse and keyboard. Coordinates are
/// screen pixels, as [`Desktop::capture`] measures them.
pub trait Desktop: Send + Sync {
    fn capture(&self) -> Result<Frame, String>;
    fn move_to(&self, x: i32, y: i32) -> Result<(), String>;
    fn cursor(&self) -> Result<(i32, i32), String>;
    fn press(&self, button: Button) -> Result<(), String>;
    fn release(&self, button: Button) -> Result<(), String>;
    /// Types text as characters, whatever the keyboard layout.
    fn type_text(&self, text: &str) -> Result<(), String>;
    /// Presses keys together and lets them go in reverse order; names come
    /// from [`parse_keys`].
    fn keys(&self, keys: &[String]) -> Result<(), String>;
    /// Wheel clicks: positive `down` scrolls down, positive `right` right.
    fn scroll(&self, down: i32, right: i32) -> Result<(), String>;
}

/// The tool: a desktop and the scale of the last screenshot.
pub struct Computer {
    desktop: Arc<dyn Desktop>,
    /// Screen pixels per screenshot pixel, and the screenshot's size.
    scale: Mutex<Option<Scale>>,
}

#[derive(Debug, Clone, Copy)]
struct Scale {
    factor: f64,
    shown: (u32, u32),
}

/// What one call gives the model: text, and a screenshot as a `data:` URL.
pub type Answer = (String, Option<String>);

pub fn schema() -> ToolSchema {
    ToolSchema {
        name: COMPUTER_TOOL.to_string(),
        description: format!(
            "Use this computer's screen, mouse and keyboard. Start with `screenshot`: \
             coordinates are pixels in the last screenshot (at most {MAX_SIDE} wide). \
             Actions: screenshot, left_click, right_click, middle_click, double_click, \
             triple_click, mouse_move, left_click_drag (from `start_coordinate` or the \
             cursor to `coordinate`), type (`text`), key (`text` such as \"ctrl+s\", \
             \"enter\", \"alt+tab\"), scroll (`scroll_direction`, `scroll_amount`, \
             optional `coordinate`), wait (`duration` seconds), cursor_position. \
             Take a screenshot after acting to see the result."
        ),
        parameters: json!({
            "type": "object",
            "properties": {
                "action": {"type": "string", "enum": [
                    "screenshot", "left_click", "right_click", "middle_click", "double_click",
                    "triple_click", "mouse_move", "left_click_drag", "type", "key", "scroll",
                    "wait", "cursor_position"
                ]},
                "coordinate": {"type": "array", "items": {"type": "integer"}, "minItems": 2, "maxItems": 2},
                "start_coordinate": {"type": "array", "items": {"type": "integer"}, "minItems": 2, "maxItems": 2},
                "text": {"type": "string"},
                "scroll_direction": {"type": "string", "enum": ["up", "down", "left", "right"]},
                "scroll_amount": {"type": "integer", "minimum": 1, "maximum": 20},
                "duration": {"type": "number", "minimum": 0, "maximum": MAX_WAIT_SECS}
            },
            "required": ["action"],
            "additionalProperties": false
        }),
    }
}

/// Canonical key names for `keys`: modifiers `ctrl`, `shift`, `alt`, `win`;
/// named keys such as `enter`, `tab`, `escape`, `f5`, `pagedown`; or one
/// character.
pub fn parse_keys(text: &str) -> Result<Vec<String>, String> {
    let mut keys = Vec::new();
    for part in text.split('+').map(str::trim) {
        if part.is_empty() {
            return Err(format!("invalid_arguments: {text:?} has an empty key"));
        }
        let lower = part.to_ascii_lowercase();
        let name = match lower.as_str() {
            "ctrl" | "control" => "ctrl",
            "shift" => "shift",
            "alt" | "option" => "alt",
            "win" | "super" | "cmd" | "command" | "meta" => "win",
            "enter" | "return" => "enter",
            "tab" => "tab",
            "esc" | "escape" => "escape",
            "backspace" => "backspace",
            "delete" | "del" => "delete",
            "insert" => "insert",
            "space" => "space",
            "up" => "up",
            "down" => "down",
            "left" => "left",
            "right" => "right",
            "home" => "home",
            "end" => "end",
            "pageup" | "page_up" | "prior" => "pageup",
            "pagedown" | "page_down" | "next" => "pagedown",
            other
                if other.len() > 1
                    && other.starts_with('f')
                    && other[1..]
                        .parse::<u8>()
                        .is_ok_and(|n| (1..=24).contains(&n)) =>
            {
                other
            }
            _ if part.chars().count() == 1 => {
                keys.push(lower);
                continue;
            }
            _ => {
                return Err(format!(
                    "invalid_arguments: unknown key {part:?} in {text:?}"
                ));
            }
        };
        keys.push(name.to_string());
    }
    Ok(keys)
}

fn coordinate(arguments: &Value, key: &str) -> Option<Result<(i64, i64), String>> {
    let value = arguments.get(key)?;
    Some(
        match value
            .as_array()
            .map(|pair| pair.iter().map(Value::as_i64).collect::<Vec<_>>())
        {
            Some(pair) if pair.len() == 2 && pair.iter().all(Option::is_some) => {
                Ok((pair[0].unwrap_or(0), pair[1].unwrap_or(0)))
            }
            _ => Err(format!(
                "invalid_arguments: `{key}` must be [x, y] in screenshot pixels"
            )),
        },
    )
}

impl Computer {
    pub fn new(desktop: Arc<dyn Desktop>) -> Self {
        Self {
            desktop,
            scale: Mutex::new(None),
        }
    }

    fn scale(&self) -> Option<Scale> {
        *self
            .scale
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Screenshot pixels to screen pixels.
    fn to_screen(&self, (x, y): (i64, i64)) -> Result<(i32, i32), String> {
        let scale = self.scale().ok_or(
            "take a screenshot first: coordinates are pixels in the last screenshot".to_string(),
        )?;
        let (width, height) = scale.shown;
        if x < 0 || y < 0 || x >= i64::from(width) || y >= i64::from(height) {
            return Err(format!(
                "invalid_arguments: ({x}, {y}) is outside the {width}x{height} screenshot"
            ));
        }
        let map = |value: i64| (value as f64 * scale.factor).round() as i32;
        Ok((map(x), map(y)))
    }

    /// Screen pixels to screenshot pixels.
    fn to_shown(&self, (x, y): (i32, i32)) -> (i64, i64) {
        let factor = self.scale().map_or(1.0, |scale| scale.factor);
        let map = |value: i32| (f64::from(value) / factor).round() as i64;
        (map(x), map(y))
    }

    fn screenshot(&self) -> Result<Answer, String> {
        let frame = self.desktop.capture()?;
        let (width, height) = (frame.width, frame.height);
        let image = image::RgbaImage::from_raw(width, height, frame.rgba)
            .ok_or("the screen capture has the wrong size")?;
        let longest = width.max(height).max(1);
        let (shown, factor) = if longest > MAX_SIDE {
            let ratio = f64::from(MAX_SIDE) / f64::from(longest);
            let shown = (
                ((f64::from(width) * ratio).round() as u32).max(1),
                ((f64::from(height) * ratio).round() as u32).max(1),
            );
            (shown, f64::from(width) / f64::from(shown.0))
        } else {
            ((width, height), 1.0)
        };
        let image = if shown == (width, height) {
            image
        } else {
            image::imageops::resize(
                &image,
                shown.0,
                shown.1,
                image::imageops::FilterType::Triangle,
            )
        };
        // Opaque RGB is a third smaller than RGBA.
        let rgb = image::DynamicImage::ImageRgba8(image).into_rgb8();
        let mut png = Vec::new();
        rgb.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .map_err(|err| format!("the screenshot could not be encoded: {err}"))?;
        *self
            .scale
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(Scale { factor, shown });
        let url = format!(
            "data:image/png;base64,{}",
            base64::engine::general_purpose::STANDARD.encode(&png)
        );
        Ok((
            format!(
                "Screenshot {}x{} (the screen is {width}x{height}); the picture follows.",
                shown.0, shown.1
            ),
            Some(url),
        ))
    }

    fn click(&self, button: Button, count: u32) -> Result<(), String> {
        for _ in 0..count {
            self.desktop.press(button)?;
            self.desktop.release(button)?;
        }
        Ok(())
    }

    /// Runs one call. Blocking: run it off the async threads.
    pub fn run(&self, arguments: &Value) -> Result<Answer, String> {
        let action = arguments
            .get("action")
            .and_then(Value::as_str)
            .ok_or("invalid_arguments: `action` is required")?;
        let target = match coordinate(arguments, "coordinate") {
            Some(Ok(point)) => Some(self.to_screen(point)?),
            Some(Err(message)) => return Err(message),
            None => None,
        };
        let text = || {
            arguments
                .get("text")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .ok_or(format!("invalid_arguments: `{action}` needs `text`"))
        };
        let at = |target: Option<(i32, i32)>| -> Result<(), String> {
            if let Some((x, y)) = target {
                self.desktop.move_to(x, y)?;
            }
            Ok(())
        };
        let done = |what: &str| {
            Ok((
                format!("{what}. Take a screenshot to see the result."),
                None,
            ))
        };
        match action {
            "screenshot" => self.screenshot(),
            "cursor_position" => {
                let (x, y) = self.to_shown(self.desktop.cursor()?);
                Ok((
                    format!("The cursor is at ({x}, {y}) in the screenshot."),
                    None,
                ))
            }
            "mouse_move" => {
                let point = target.ok_or("invalid_arguments: `mouse_move` needs `coordinate`")?;
                at(Some(point))?;
                done("Moved the mouse")
            }
            "left_click" | "right_click" | "middle_click" | "double_click" | "triple_click" => {
                at(target)?;
                let (button, count) = match action {
                    "right_click" => (Button::Right, 1),
                    "middle_click" => (Button::Middle, 1),
                    "double_click" => (Button::Left, 2),
                    "triple_click" => (Button::Left, 3),
                    _ => (Button::Left, 1),
                };
                self.click(button, count)?;
                done(&format!("Did {}", action.replace('_', " ")))
            }
            "left_click_drag" => {
                let end =
                    target.ok_or("invalid_arguments: `left_click_drag` needs `coordinate`")?;
                match coordinate(arguments, "start_coordinate") {
                    Some(Ok(point)) => at(Some(self.to_screen(point)?))?,
                    Some(Err(message)) => return Err(message),
                    None => {}
                }
                self.desktop.press(Button::Left)?;
                let moved = self.desktop.move_to(end.0, end.1);
                // Let go whatever happened, so the button is not left down.
                self.desktop.release(Button::Left)?;
                moved?;
                done("Dragged")
            }
            "type" => {
                let text = text()?;
                if text.chars().count() > MAX_TYPE_CHARS {
                    return Err(format!(
                        "invalid_arguments: type at most {MAX_TYPE_CHARS} characters at a time"
                    ));
                }
                at(target)?;
                self.desktop.type_text(text)?;
                done(&format!("Typed {} characters", text.chars().count()))
            }
            "key" => {
                let keys = parse_keys(text()?)?;
                at(target)?;
                self.desktop.keys(&keys)?;
                done(&format!("Pressed {}", keys.join("+")))
            }
            "scroll" => {
                let amount = arguments
                    .get("scroll_amount")
                    .and_then(Value::as_i64)
                    .unwrap_or(3)
                    .clamp(1, 20) as i32;
                let (down, right) = match arguments
                    .get("scroll_direction")
                    .and_then(Value::as_str)
                    .unwrap_or("down")
                {
                    "up" => (-amount, 0),
                    "down" => (amount, 0),
                    "left" => (0, -amount),
                    "right" => (0, amount),
                    other => {
                        return Err(format!(
                            "invalid_arguments: scroll_direction {other:?}: use up, down, left or right"
                        ));
                    }
                };
                at(target)?;
                self.desktop.scroll(down, right)?;
                done("Scrolled")
            }
            "wait" => {
                let seconds = arguments
                    .get("duration")
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0)
                    .clamp(0.0, MAX_WAIT_SECS);
                std::thread::sleep(std::time::Duration::from_secs_f64(seconds));
                done(&format!("Waited {seconds} s"))
            }
            other => Err(format!("invalid_arguments: unknown action {other:?}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    pub(crate) struct Fake {
        pub log: Mutex<Vec<String>>,
        pub cursor: Mutex<(i32, i32)>,
    }

    impl Fake {
        fn push(&self, entry: String) {
            self.log.lock().expect("log").push(entry);
        }
    }

    impl Desktop for Fake {
        fn capture(&self) -> Result<Frame, String> {
            let (width, height) = (2560, 1440);
            Ok(Frame {
                width,
                height,
                rgba: vec![200; (width * height * 4) as usize],
            })
        }
        fn move_to(&self, x: i32, y: i32) -> Result<(), String> {
            *self.cursor.lock().expect("cursor") = (x, y);
            self.push(format!("move {x} {y}"));
            Ok(())
        }
        fn cursor(&self) -> Result<(i32, i32), String> {
            Ok(*self.cursor.lock().expect("cursor"))
        }
        fn press(&self, button: Button) -> Result<(), String> {
            self.push(format!("press {button:?}"));
            Ok(())
        }
        fn release(&self, button: Button) -> Result<(), String> {
            self.push(format!("release {button:?}"));
            Ok(())
        }
        fn type_text(&self, text: &str) -> Result<(), String> {
            self.push(format!("type {text}"));
            Ok(())
        }
        fn keys(&self, keys: &[String]) -> Result<(), String> {
            self.push(format!("keys {}", keys.join("+")));
            Ok(())
        }
        fn scroll(&self, down: i32, right: i32) -> Result<(), String> {
            self.push(format!("scroll {down} {right}"));
            Ok(())
        }
    }

    fn take(fake: &Fake) -> Vec<String> {
        std::mem::take(&mut *fake.log.lock().expect("log"))
    }

    #[test]
    fn coordinates_are_in_the_scaled_screenshot() {
        let fake = Arc::new(Fake::default());
        let computer = Computer::new(fake.clone());
        let early = computer.run(&json!({"action": "left_click", "coordinate": [1, 1]}));
        assert!(early.is_err_and(|e| e.contains("take a screenshot first")));

        let (text, url) = computer
            .run(&json!({"action": "screenshot"}))
            .expect("shot");
        assert!(
            text.starts_with("Screenshot 1280x720 (the screen is 2560x1440)"),
            "{text}"
        );
        let url = url.expect("picture");
        let png = base64::engine::general_purpose::STANDARD
            .decode(url.trim_start_matches("data:image/png;base64,"))
            .expect("base64");
        let decoded = image::load_from_memory(&png).expect("png");
        assert_eq!((decoded.width(), decoded.height()), (1280, 720));

        computer
            .run(&json!({"action": "double_click", "coordinate": [100, 50]}))
            .expect("click");
        assert_eq!(
            take(&fake),
            [
                "move 200 100",
                "press Left",
                "release Left",
                "press Left",
                "release Left"
            ]
        );
        let (where_, _) = computer
            .run(&json!({"action": "cursor_position"}))
            .expect("cursor");
        assert!(where_.contains("(100, 50)"), "{where_}");
        let outside = computer.run(&json!({"action": "mouse_move", "coordinate": [1280, 10]}));
        assert!(outside.is_err_and(|e| e.contains("outside the 1280x720")));
    }

    #[test]
    fn keys_text_drag_and_scroll_reach_the_desktop() {
        let fake = Arc::new(Fake::default());
        let computer = Computer::new(fake.clone());
        computer
            .run(&json!({"action": "screenshot"}))
            .expect("shot");
        computer
            .run(&json!({"action": "key", "text": "Ctrl+Shift+S"}))
            .expect("key");
        computer
            .run(&json!({"action": "type", "text": "héllo"}))
            .expect("type");
        computer
            .run(&json!({"action": "left_click_drag", "start_coordinate": [10, 10], "coordinate": [20, 30]}))
            .expect("drag");
        computer
            .run(&json!({"action": "scroll", "scroll_direction": "up", "scroll_amount": 2}))
            .expect("scroll");
        assert_eq!(
            take(&fake),
            [
                "keys ctrl+shift+s",
                "type héllo",
                "move 20 20",
                "press Left",
                "move 40 60",
                "release Left",
                "scroll -2 0",
            ]
        );
        assert!(parse_keys("ctrl+hyper").is_err());
        assert_eq!(parse_keys("F5").expect("f5"), ["f5"]);
        assert!(
            computer
                .run(&json!({"action": "key"}))
                .is_err_and(|e| e.contains("needs `text`"))
        );
    }
}
