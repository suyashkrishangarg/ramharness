# ADR 0048: Desktop computer use

Status: Accepted, 19 December 2026.

## Context

Claude Cowork and Claude Code's computer use let the model see the screen and use the mouse and
keyboard, so it can work in apps that have no API. ramharness could see image files
(`view_image`) and pasted pictures. It could not look at the screen or act on it.

The desktop is outside every sandbox. Whatever the model clicks or types reaches real apps, with
the user's own rights. A screenshot can show anything that is open, and it goes to the model's
provider.

## Decision

`--computer-use` (on `run`, `chat` and `serve`) offers a `computer` tool to the session's main
agent. It is off by default.
- Subagents and teammates never get the tool.
- A model that does not take images is not offered it.

**Actions.** They follow the action names models already know from Anthropic's computer-use
tool:
- `screenshot` and `cursor_position`;
- `left_click`, `right_click`, `middle_click`, `double_click` and `triple_click`;
- `mouse_move` and `left_click_drag`;
- `type`, which takes at most 2,000 characters per call;
- `key`, with chords such as `ctrl+s`;
- `scroll`;
- `wait`, which lasts at most 10 seconds.

**Coordinates.** The screenshot is scaled so its longest side is at most 1,280 pixels, and sent
as a PNG the model sees after the step. Coordinates are pixels in the last screenshot and are
mapped back to the screen. A call with coordinates before any screenshot is refused. So is a
point outside the picture.

**Policy.** Every call goes through the permission policy as a `Browser` call, screenshots
included, before anything happens:
- read-only and workspace-write modes ask;
- danger-full-access allows;
- with no approver, an ask is a denial.

The sandbox does not apply to these calls.

**Code.** ram-agent holds the tool, the scaling and the key parser behind a `Desktop` trait. The
new `ram-computer` crate implements that trait for Windows:
- GDI `BitBlt` and `GetDIBits` capture the primary screen;
- `SetCursorPos` moves the mouse;
- `SendInput` sends buttons, the wheel and keys. Text is sent as Unicode, so the keyboard layout
  does not matter. Named keys and chords use virtual keys, and characters go through
  `VkKeyScanW`.

Other systems get a clear refusal for now.

The process is not made DPI aware. Capture and `SetCursorPos` then both use the same logical
pixels, so clicks land where the model saw them. On a scaled display, the screenshot is less
sharp than the screen.

## Consequences

- One screenshot costs roughly one image's worth of input tokens per step.
- Only the primary screen is used.
- The policy asks per call, unless a rule or mode allows `computer`. Approving a call can add a
  session rule that allows it.

## Evidence

- Unit tests in ram-agent cover:
  - the scaled screenshot: 2560x1440 is shown as 1280x720 and decodes as a PNG;
  - the coordinate mapping and its two refusals;
  - keys, text, drag and scroll reaching the desktop in order.
- Unit tests in ram-computer cover the virtual keys and the chord order: press in order, release
  in reverse, extended keys flagged.
- Agent-loop tests with a fake desktop:
  - The screenshot reaches the next request as a picture.
  - A click at 640,360 in the picture lands at 960,540 on a 1920x1080 screen.
  - A model that cannot see is not offered the tool.
  - Read-only mode with no approver denies a screenshot, and the desktop is not touched.
- Mutation checks each made a test fail:
  - skipping the policy;
  - ignoring vision;
  - dropping the scale.
- On this machine, the ignored real-desktop tests passed:
  - The screen was captured locally: a real picture with opaque pixels.
  - The mouse moved to (5, 7) and back.
- No test clicks or types on the real desktop. No real screenshot was sent to a cloud model.
- A live Gemini 3.5 Flash Lite run with `--computer-use` in read-only mode, with no approver,
  checked that the API accepts the tool's schema and that the call was denied before any capture.

## Addendum, 22 December 2026: macOS and Linux

- **macOS:** `screencapture` for the picture, scaled to points, and CoreGraphics events for the
  mouse and keyboard. The person allows Screen Recording and Accessibility once, for the app or
  terminal that started ramharness; without them each call says what to turn on.
- **Linux:** the X11 root window and the XTEST extension, in Rust, so nothing is installed. A
  character the layout lacks is put on a free key for a moment. A Wayland desktop hides the screen
  from X11 programs; see the next addendum.
- The tool is offered wherever `--computer-use` is on; a desktop that cannot be used says why.
- `ram-computer/tests/live.rs` moves the mouse, types into a program and reads the text back. CI
  runs it on Linux (Xvfb), macOS and Windows.

## Addendum, 26 December 2026: Wayland

- Desktops with the wlroots protocols (Sway, Hyprland, river, labwc, Wayfire) are used directly: screen copy for the
  picture, a virtual pointer and a virtual keyboard, in Rust, so nothing is installed. Tried on Sway without a screen.
- Each action brings its own keyboard layout with just the characters it needs, so any script can be typed whatever the
  user's layout is. Keys that exist on a usual keyboard keep their place, as some programs look at that.
- Wayland does not tell where the pointer is. `cursor` answers with where the agent last put it.
- The connection stays open between actions: a pointer that goes away lets go of its button, which would end a drag.
- **GNOME and KDE** have none of these protocols and are used through the desktop's portal: `RemoteDesktop` with
  `ScreenCast` for the mouse and keyboard, `Screenshot` for the picture. The desktop asks the user in a window of its own at
  every start of ramharness, and shows that the screen is shared. No answer is stored on our side. Tried on GNOME 46 without
  a screen; KDE uses the same portal and is not tried.
- What the trial on GNOME showed: sharing without "Allow Remote Interaction" gives a picture and no hands, so that is said;
  a no to screenshots is remembered by GNOME for good, so the message names the setting; the first key is lost while the
  desktop makes its keyboard, so shift is pressed first; characters the user's layout lacks are left out in silence, so the
  answer names them.
