//! The host desktop behind the `computer` tool (ADR 0048): the main
//! screen's pixels, the mouse and the keyboard, on Windows, macOS and Linux
//! with X11 or Wayland.

use std::sync::Arc;

use ram_agent::computer::Desktop;

#[cfg(target_os = "macos")]
mod mac;
#[cfg(all(unix, not(target_os = "macos")))]
mod portal;
#[cfg(all(unix, not(target_os = "macos")))]
mod wayland;
#[cfg(windows)]
mod windows;
#[cfg(all(unix, not(target_os = "macos")))]
mod x11;

/// This machine's desktop.
pub fn desktop() -> Arc<dyn Desktop> {
    #[cfg(windows)]
    let desktop = windows::WindowsDesktop;
    #[cfg(target_os = "macos")]
    let desktop = mac::MacDesktop::default();
    #[cfg(all(unix, not(target_os = "macos")))]
    if std::env::var_os("WAYLAND_DISPLAY").is_some_and(|value| !value.is_empty()) {
        return if wayland::offered() {
            Arc::new(wayland::WaylandDesktop::default())
        } else {
            Arc::new(portal::PortalDesktop::default())
        };
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    let desktop = x11::X11Desktop;
    Arc::new(desktop)
}

#[cfg(windows)]
/// A key name from `ram_agent::computer::parse_keys` as a Windows virtual
/// key, and whether it is an extended key. Characters are mapped by the
/// caller through the keyboard layout.
pub fn named_key(name: &str) -> Option<(u16, bool)> {
    let key = match name {
        "ctrl" => (0x11, false),
        "shift" => (0x10, false),
        "alt" => (0x12, false),
        "win" => (0x5B, true),
        "enter" => (0x0D, false),
        "tab" => (0x09, false),
        "escape" => (0x1B, false),
        "backspace" => (0x08, false),
        "space" => (0x20, false),
        "delete" => (0x2E, true),
        "insert" => (0x2D, true),
        "pageup" => (0x21, true),
        "pagedown" => (0x22, true),
        "end" => (0x23, true),
        "home" => (0x24, true),
        "left" => (0x25, true),
        "up" => (0x26, true),
        "right" => (0x27, true),
        "down" => (0x28, true),
        function if function.starts_with('f') => {
            let n: u16 = function[1..].parse().ok()?;
            if !(1..=24).contains(&n) {
                return None;
            }
            (0x70 + n - 1, false)
        }
        _ => return None,
    };
    Some(key)
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn named_keys_map_to_virtual_keys() {
        assert_eq!(named_key("enter"), Some((0x0D, false)));
        assert_eq!(named_key("left"), Some((0x25, true)));
        assert_eq!(named_key("f5"), Some((0x74, false)));
        assert_eq!(named_key("f24"), Some((0x87, false)));
        assert_eq!(named_key("f25"), None);
        assert_eq!(named_key("a"), None, "characters go through the layout");
        // Every name parse_keys can give, except single characters, maps.
        for name in [
            "ctrl",
            "shift",
            "alt",
            "win",
            "enter",
            "tab",
            "escape",
            "backspace",
            "delete",
            "insert",
            "space",
            "up",
            "down",
            "left",
            "right",
            "home",
            "end",
            "pageup",
            "pagedown",
            "f1",
            "f12",
        ] {
            let parsed = ram_agent::computer::parse_keys(name).unwrap_or_default();
            assert_eq!(parsed, [name]);
            assert!(named_key(name).is_some(), "{name}");
        }
    }
}
