//! Images for the prompt: a picture on the clipboard (Alt+V or Ctrl+V), or
//! an image file whose path was pasted (dragging a file onto the terminal
//! pastes its path).

use std::path::PathBuf;
use std::process::Command;

/// Reads the clipboard's image as a `data:` URL. The error says why there
/// is none.
pub fn read_image() -> Result<String, String> {
    let file = std::env::temp_dir().join(format!(
        "ramharness-paste-{}-{}.png",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |time| time.as_nanos())
    ));
    let result = save_clipboard_png(&file).and_then(|()| {
        ram_agent::image::load(&file)
            .map(|image| image.data_url)
            .map_err(|err| format!("the clipboard image could not be read: {err}"))
    });
    let _ = std::fs::remove_file(&file);
    result
}

/// Puts `text` on the clipboard with the platform's own tool.
pub fn write_text(text: &str) -> Result<(), String> {
    use std::io::Write;
    let (program, args): (&str, &[&str]) = if cfg!(windows) {
        // clip.exe reads the console's code page; PowerShell is told UTF-8.
        (
            "powershell",
            &[
                "-NoProfile",
                "-Command",
                "[Console]::InputEncoding = [Text.UTF8Encoding]::new(); Set-Clipboard -Value ([Console]::In.ReadToEnd())",
            ],
        )
    } else if cfg!(target_os = "macos") {
        ("pbcopy", &[])
    } else if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        ("wl-copy", &[])
    } else {
        ("xclip", &["-selection", "clipboard"])
    };
    let failed = |err: std::io::Error| format!("could not run {program}: {err}");
    let mut child = Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(failed)?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin.write_all(text.as_bytes()).map_err(failed)?;
    }
    let status = child.wait().map_err(failed)?;
    if status.success() {
        Ok(())
    } else {
        Err(format!("{program} failed"))
    }
}

#[cfg(windows)]
fn save_clipboard_png(file: &std::path::Path) -> Result<(), String> {
    let path = file.display().to_string().replace('\'', "''");
    let script = format!(
        "Add-Type -AssemblyName System.Windows.Forms; Add-Type -AssemblyName System.Drawing; \
         $i = [System.Windows.Forms.Clipboard]::GetImage(); \
         if ($null -eq $i) {{ exit 3 }}; \
         $i.Save('{path}', [System.Drawing.Imaging.ImageFormat]::Png)"
    );
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-STA", "-Command", &script])
        .output()
        .map_err(|err| format!("could not run PowerShell to read the clipboard: {err}"))?;
    match output.status.code() {
        Some(0) if file.is_file() => Ok(()),
        Some(3) => Err("no image on the clipboard".to_string()),
        _ => Err(format!(
            "reading the clipboard failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        )),
    }
}

#[cfg(target_os = "macos")]
fn save_clipboard_png(file: &std::path::Path) -> Result<(), String> {
    let path = file.display().to_string().replace('"', "\\\"");
    let output = Command::new("osascript")
        .args([
            "-e",
            "try",
            "-e",
            "set png to the clipboard as «class PNGf»",
            "-e",
            "on error",
            "-e",
            "return \"none\"",
            "-e",
            "end try",
            "-e",
            &format!("set f to open for access POSIX file \"{path}\" with write permission"),
            "-e",
            "write png to f",
            "-e",
            "close access f",
        ])
        .output()
        .map_err(|err| format!("could not run osascript to read the clipboard: {err}"))?;
    if String::from_utf8_lossy(&output.stdout).trim() == "none" {
        return Err("no image on the clipboard".to_string());
    }
    if output.status.success() && file.is_file() {
        Ok(())
    } else {
        Err(format!(
            "reading the clipboard failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ))
    }
}

#[cfg(all(unix, not(target_os = "macos")))]
fn save_clipboard_png(file: &std::path::Path) -> Result<(), String> {
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let (program, args): (&str, &[&str]) = if wayland {
        ("wl-paste", &["--no-newline", "--type", "image/png"])
    } else {
        (
            "xclip",
            &["-selection", "clipboard", "-t", "image/png", "-o"],
        )
    };
    let output = Command::new(program)
        .args(args)
        .output()
        .map_err(|err| format!("could not run {program} to read the clipboard: {err}"))?;
    if !output.status.success() || output.stdout.is_empty() {
        return Err("no image on the clipboard".to_string());
    }
    std::fs::write(file, &output.stdout).map_err(|err| format!("{}: {err}", file.display()))
}

/// The image file a paste names, when the whole paste is one path to an
/// existing PNG, JPEG, GIF or WebP file (quotes and `file://` allowed).
pub fn pasted_image_path(text: &str) -> Option<PathBuf> {
    let text = text.trim();
    if text.is_empty() || text.contains('\n') {
        return None;
    }
    let unquoted = ['"', '\'']
        .iter()
        .find_map(|quote| {
            text.strip_prefix(*quote)
                .and_then(|rest| rest.strip_suffix(*quote))
        })
        .unwrap_or(text);
    let raw = unquoted.strip_prefix("file://").unwrap_or(unquoted);
    // A terminal may escape spaces in a dropped path.
    let raw = raw.replace("\\ ", " ");
    let path = PathBuf::from(raw);
    let image = path
        .extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "png" | "jpg" | "jpeg" | "gif" | "webp"
            )
        });
    (image && path.is_file()).then_some(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pasted_image_path_is_recognized() {
        let dir = tempfile::tempdir().expect("dir");
        let png = dir.path().join("shot one.PNG");
        std::fs::write(&png, b"x").expect("png");
        let shown = png.display().to_string();
        assert_eq!(pasted_image_path(&shown), Some(png.clone()));
        assert_eq!(
            pasted_image_path(&format!("\"{shown}\"\n")),
            Some(png.clone())
        );
        assert_eq!(pasted_image_path(&format!("'{shown}'")), Some(png));
        // Not an image, missing, or more than a path: pasted as text.
        let text = dir.path().join("notes.txt");
        std::fs::write(&text, b"x").expect("text");
        assert_eq!(pasted_image_path(&text.display().to_string()), None);
        assert_eq!(
            pasted_image_path(&dir.path().join("gone.png").display().to_string()),
            None
        );
        assert_eq!(pasted_image_path(&format!("look at {shown}")), None);
        assert_eq!(pasted_image_path(&format!("{shown}\n{shown}")), None);
    }

    /// Puts a 3x2 bitmap on the real clipboard, reads it back, then puts
    /// back the text that was there.
    #[cfg(windows)]
    #[test]
    #[ignore = "uses the real clipboard"]
    fn reads_an_image_from_the_windows_clipboard() {
        let run = |script: &str| {
            Command::new("powershell.exe")
                .args(["-NoProfile", "-NonInteractive", "-STA", "-Command", script])
                .output()
                .expect("powershell")
        };
        let saved = run("Get-Clipboard -Raw");
        let set = run(
            "Add-Type -AssemblyName System.Windows.Forms; Add-Type -AssemblyName System.Drawing; \
             $b = New-Object System.Drawing.Bitmap 3, 2; $b.SetPixel(0, 0, [System.Drawing.Color]::Red); \
             [System.Windows.Forms.Clipboard]::SetImage($b)",
        );
        assert!(
            set.status.success(),
            "{}",
            String::from_utf8_lossy(&set.stderr)
        );
        let image = read_image();
        let text = String::from_utf8_lossy(&saved.stdout)
            .trim_end()
            .to_string();
        let restore = if text.is_empty() {
            "[System.Windows.Forms.Clipboard]::Clear()".to_string()
        } else {
            format!("Set-Clipboard -Value '{}'", text.replace('\'', "''"))
        };
        run(&format!(
            "Add-Type -AssemblyName System.Windows.Forms; {restore}"
        ));
        let image = image.expect("image");
        assert!(
            image.starts_with("data:image/png;base64,iVBORw0KGgo"),
            "{image}"
        );
        // With text on the clipboard there is no image.
        run("Set-Clipboard -Value 'just text'");
        let none = read_image();
        run(&format!(
            "Add-Type -AssemblyName System.Windows.Forms; {restore}"
        ));
        assert_eq!(none, Err("no image on the clipboard".to_string()));
    }
}
