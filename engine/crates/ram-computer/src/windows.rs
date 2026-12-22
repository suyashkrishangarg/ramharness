//! The Windows desktop: GDI for the screen, `SendInput` for the mouse and
//! keyboard. Coordinates are those of the primary screen as this process
//! sees it (logical pixels when it is not DPI aware), which is also what
//! `SetCursorPos` takes, so capture and clicks agree.

use std::mem::size_of;
use std::ptr::null_mut;

use ram_agent::computer::Button;
use ram_agent::computer::Desktop;
use ram_agent::computer::Frame;
use windows_sys::Win32::Foundation::POINT;
use windows_sys::Win32::Graphics::Gdi::BI_RGB;
use windows_sys::Win32::Graphics::Gdi::BITMAPINFO;
use windows_sys::Win32::Graphics::Gdi::BITMAPINFOHEADER;
use windows_sys::Win32::Graphics::Gdi::BitBlt;
use windows_sys::Win32::Graphics::Gdi::CAPTUREBLT;
use windows_sys::Win32::Graphics::Gdi::CreateCompatibleBitmap;
use windows_sys::Win32::Graphics::Gdi::CreateCompatibleDC;
use windows_sys::Win32::Graphics::Gdi::DIB_RGB_COLORS;
use windows_sys::Win32::Graphics::Gdi::DeleteDC;
use windows_sys::Win32::Graphics::Gdi::DeleteObject;
use windows_sys::Win32::Graphics::Gdi::GetDC;
use windows_sys::Win32::Graphics::Gdi::GetDIBits;
use windows_sys::Win32::Graphics::Gdi::ReleaseDC;
use windows_sys::Win32::Graphics::Gdi::SRCCOPY;
use windows_sys::Win32::Graphics::Gdi::SelectObject;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT_0;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT_KEYBOARD;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::INPUT_MOUSE;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::KEYBDINPUT;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::KEYEVENTF_EXTENDEDKEY;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::KEYEVENTF_KEYUP;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::KEYEVENTF_UNICODE;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_HWHEEL;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_LEFTDOWN;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_LEFTUP;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_MIDDLEDOWN;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_MIDDLEUP;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_RIGHTDOWN;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_RIGHTUP;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEEVENTF_WHEEL;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::MOUSEINPUT;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::SendInput;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::VkKeyScanW;
use windows_sys::Win32::UI::WindowsAndMessaging::GetCursorPos;
use windows_sys::Win32::UI::WindowsAndMessaging::GetSystemMetrics;
use windows_sys::Win32::UI::WindowsAndMessaging::SM_CXSCREEN;
use windows_sys::Win32::UI::WindowsAndMessaging::SM_CYSCREEN;
use windows_sys::Win32::UI::WindowsAndMessaging::SetCursorPos;
use windows_sys::Win32::UI::WindowsAndMessaging::WHEEL_DELTA;

pub(crate) struct WindowsDesktop;

fn mouse(flags: u32, data: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx: 0,
                dy: 0,
                // The wheel's signed clicks travel in an unsigned field.
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn key(vk: u16, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send(inputs: &[INPUT]) -> Result<(), String> {
    if inputs.is_empty() {
        return Ok(());
    }
    // SAFETY: `inputs` is a live slice of initialized INPUTs, and the size
    // passed is that of one INPUT, as SendInput requires.
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            size_of::<INPUT>() as i32,
        )
    };
    if sent as usize == inputs.len() {
        Ok(())
    } else {
        Err(format!(
            "Windows took {sent} of {} inputs (another program or a locked screen may block them)",
            inputs.len()
        ))
    }
}

/// The virtual key for a key name or one character, whether it is
/// extended, and the modifiers a character needs (bit 1 shift, 2 ctrl,
/// 4 alt).
fn virtual_key(name: &str) -> Result<(u16, bool, u8), String> {
    if let Some((vk, extended)) = crate::named_key(name) {
        return Ok((vk, extended, 0));
    }
    let mut chars = name.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else {
        return Err(format!("unknown key {name:?}"));
    };
    let mut units = [0u16; 2];
    if c.encode_utf16(&mut units).len() != 1 {
        return Err(format!("{c:?} has no key on this keyboard"));
    }
    // SAFETY: VkKeyScanW only reads its argument.
    let scan = unsafe { VkKeyScanW(units[0]) };
    if scan == -1 {
        return Err(format!("{c:?} has no key on this keyboard layout"));
    }
    let [low, high] = (scan as u16).to_le_bytes();
    Ok((u16::from(low), false, high))
}

/// Inputs that press `keys` together, then let them go in reverse.
pub(crate) fn chord(keys: &[String]) -> Result<Vec<INPUT>, String> {
    let mut held: Vec<(u16, bool)> = Vec::new();
    for name in keys {
        let (vk, extended, modifiers) = virtual_key(name)?;
        for (bit, modifier) in [(1u8, 0x10u16), (2, 0x11), (4, 0x12)] {
            if modifiers & bit != 0 && !held.iter().any(|(held, _)| *held == modifier) {
                held.push((modifier, false));
            }
        }
        held.push((vk, extended));
    }
    let extended = |on: bool| if on { KEYEVENTF_EXTENDEDKEY } else { 0 };
    let mut inputs: Vec<INPUT> = held
        .iter()
        .map(|(vk, ext)| key(*vk, 0, extended(*ext)))
        .collect();
    inputs.extend(
        held.iter()
            .rev()
            .map(|(vk, ext)| key(*vk, 0, KEYEVENTF_KEYUP | extended(*ext))),
    );
    Ok(inputs)
}

impl Desktop for WindowsDesktop {
    fn capture(&self) -> Result<Frame, String> {
        // SAFETY: GetSystemMetrics only reads system state.
        let (width, height) =
            unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
        if width <= 0 || height <= 0 {
            return Err("there is no screen to capture".to_string());
        }
        let mut bgra = vec![0u8; width as usize * height as usize * 4];
        // SAFETY: every handle is checked before use and released on every
        // path; `bgra` holds width * height 32-bit pixels, which is what the
        // top-down 32-bit BITMAPINFO asks GetDIBits to write.
        let lines = unsafe {
            let screen = GetDC(null_mut());
            if screen.is_null() {
                return Err("the screen could not be opened".to_string());
            }
            let memory = CreateCompatibleDC(screen);
            let bitmap = CreateCompatibleBitmap(screen, width, height);
            let mut lines = 0;
            if !memory.is_null() && !bitmap.is_null() {
                let old = SelectObject(memory, bitmap);
                let copied = BitBlt(
                    memory,
                    0,
                    0,
                    width,
                    height,
                    screen,
                    0,
                    0,
                    SRCCOPY | CAPTUREBLT,
                );
                SelectObject(memory, old);
                if copied != 0 {
                    let mut info = BITMAPINFO {
                        bmiHeader: BITMAPINFOHEADER {
                            biSize: size_of::<BITMAPINFOHEADER>() as u32,
                            biWidth: width,
                            // Negative: rows top first.
                            biHeight: -height,
                            biPlanes: 1,
                            biBitCount: 32,
                            biCompression: BI_RGB,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    lines = GetDIBits(
                        memory,
                        bitmap,
                        0,
                        height as u32,
                        bgra.as_mut_ptr().cast(),
                        &mut info,
                        DIB_RGB_COLORS,
                    );
                }
            }
            if !bitmap.is_null() {
                DeleteObject(bitmap);
            }
            if !memory.is_null() {
                DeleteDC(memory);
            }
            ReleaseDC(null_mut(), screen);
            lines
        };
        if lines != height {
            return Err(format!(
                "the screen could not be read ({lines} of {height} rows; is the session locked?)"
            ));
        }
        for pixel in bgra.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
            pixel[3] = 255;
        }
        Ok(Frame {
            width: width as u32,
            height: height as u32,
            rgba: bgra,
        })
    }

    fn move_to(&self, x: i32, y: i32) -> Result<(), String> {
        // SAFETY: SetCursorPos takes plain integers.
        if unsafe { SetCursorPos(x, y) } == 0 {
            return Err(format!("the cursor could not move to ({x}, {y})"));
        }
        Ok(())
    }

    fn cursor(&self) -> Result<(i32, i32), String> {
        let mut point = POINT { x: 0, y: 0 };
        // SAFETY: `point` is a valid POINT for GetCursorPos to fill.
        if unsafe { GetCursorPos(&mut point) } == 0 {
            return Err("the cursor position could not be read".to_string());
        }
        Ok((point.x, point.y))
    }

    fn press(&self, button: Button) -> Result<(), String> {
        let flag = match button {
            Button::Left => MOUSEEVENTF_LEFTDOWN,
            Button::Right => MOUSEEVENTF_RIGHTDOWN,
            Button::Middle => MOUSEEVENTF_MIDDLEDOWN,
        };
        send(&[mouse(flag, 0)])
    }

    fn release(&self, button: Button) -> Result<(), String> {
        let flag = match button {
            Button::Left => MOUSEEVENTF_LEFTUP,
            Button::Right => MOUSEEVENTF_RIGHTUP,
            Button::Middle => MOUSEEVENTF_MIDDLEUP,
        };
        send(&[mouse(flag, 0)])
    }

    fn type_text(&self, text: &str) -> Result<(), String> {
        let mut inputs = Vec::new();
        for unit in text.replace("\r\n", "\n").encode_utf16() {
            // Many programs take a new line only from the Enter key.
            if unit == u16::from(b'\n') {
                inputs.push(key(0x0D, 0, 0));
                inputs.push(key(0x0D, 0, KEYEVENTF_KEYUP));
                continue;
            }
            inputs.push(key(0, unit, KEYEVENTF_UNICODE));
            inputs.push(key(0, unit, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP));
        }
        send(&inputs)
    }

    fn keys(&self, keys: &[String]) -> Result<(), String> {
        send(&chord(keys)?)
    }

    fn scroll(&self, down: i32, right: i32) -> Result<(), String> {
        let delta = WHEEL_DELTA as i32;
        let mut inputs = Vec::new();
        if down != 0 {
            // The wheel's positive direction is away from the user: up.
            inputs.push(mouse(MOUSEEVENTF_WHEEL, -down * delta));
        }
        if right != 0 {
            inputs.push(mouse(MOUSEEVENTF_HWHEEL, right * delta));
        }
        send(&inputs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn summary(inputs: &[INPUT]) -> Vec<String> {
        inputs
            .iter()
            .map(|input| {
                // SAFETY: chord builds keyboard inputs only.
                let ki = unsafe { input.Anonymous.ki };
                let up = if ki.dwFlags & KEYEVENTF_KEYUP != 0 {
                    "up"
                } else {
                    "down"
                };
                let ext = if ki.dwFlags & KEYEVENTF_EXTENDEDKEY != 0 {
                    "+ext"
                } else {
                    ""
                };
                format!("{:#04x} {up}{ext}", ki.wVk)
            })
            .collect()
    }

    #[test]
    fn a_chord_presses_in_order_and_releases_in_reverse() {
        let keys: Vec<String> = ["ctrl", "shift", "left"].map(String::from).to_vec();
        assert_eq!(
            summary(&chord(&keys).expect("chord")),
            [
                "0x11 down",
                "0x10 down",
                "0x25 down+ext",
                "0x25 up+ext",
                "0x10 up",
                "0x11 up"
            ]
        );
        // A letter maps through the layout: 's' is VK 0x53 on Latin layouts.
        let save = chord(&["ctrl".to_string(), "s".to_string()]).expect("ctrl+s");
        assert_eq!(summary(&save)[1], "0x53 down");
        assert!(chord(&["nokey".to_string()]).is_err());
    }
}
