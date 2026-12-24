//! `view_image`: show the model a picture from the workspace.
//!
//! Offered only to models that can see images (see [`sees_images`]). The
//! loop answers the call: the tool result is a short line, and the picture
//! follows as a logged `context.note` with the image as a `data:` URL, so a
//! resumed session sends the same picture (the log keeps large payloads as
//! blobs). The call goes through the permission policy as a read of the
//! file, so a `Read(...)` deny rule covers it.

use std::path::Path;
use std::path::PathBuf;

use base64::Engine;

use crate::model::ToolSchema;

pub const IMAGE_TOOL: &str = "view_image";

/// Provider limits start at about 5 MB for one image; stay under it.
pub const MAX_IMAGE_BYTES: u64 = 5 * 1024 * 1024;

/// The largest file that is read to make a smaller picture from.
const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;

/// The longest side sent. Providers shrink larger pictures themselves, so
/// more pixels only cost time and tokens.
const MAX_SIDE: u32 = 2048;

pub fn schema() -> ToolSchema {
    let page = if crate::page::browser().is_some() {
        ", or at an `.html` file as a browser shows it"
    } else {
        ""
    };
    ToolSchema {
        name: IMAGE_TOOL.to_string(),
        description: format!(
            "Look at an image file in the workspace (PNG, JPEG, GIF or WebP): \
a screenshot, a diagram{page}. The picture is shown to you right after the result."
        ),
        parameters: serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "The file, relative to the workspace." }
            },
            "required": ["path"],
            "additionalProperties": false
        }),
    }
}

/// The path argument of a call, or a message for the model.
pub fn path_argument(arguments: &str) -> Result<String, String> {
    serde_json::from_str::<serde_json::Value>(arguments)
        .ok()
        .and_then(|value| value.get("path")?.as_str().map(str::to_string))
        .filter(|path| !path.trim().is_empty())
        .ok_or_else(|| "invalid_arguments: send {\"path\": \"file.png\"}.".to_string())
}

/// An image read from disk, ready to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedImage {
    pub path: PathBuf,
    pub mime: &'static str,
    pub bytes: usize,
    pub data_url: String,
}

/// Reads `path` (already resolved inside the workspace) as an image.
pub fn load(path: &Path) -> Result<LoadedImage, String> {
    let size = std::fs::metadata(path)
        .map_err(|err| format!("not_found: {}: {err}", path.display()))?
        .len();
    let too_large = || {
        format!(
            "too_large: {} is {} KB. Make a smaller copy first.",
            path.display(),
            size / 1024
        )
    };
    if size > MAX_FILE_BYTES {
        return Err(too_large());
    }
    let bytes = std::fs::read(path).map_err(|err| format!("io: {}: {err}", path.display()))?;
    from_bytes(path.to_path_buf(), bytes)
}

/// A picture already in memory; `path` is what it is called.
pub fn from_bytes(path: PathBuf, bytes: Vec<u8>) -> Result<LoadedImage, String> {
    let size = bytes.len();
    let mime = mime_of(&bytes).ok_or_else(|| {
        format!(
            "unsupported: {} is not a PNG, JPEG, GIF or WebP image.",
            path.display()
        )
    })?;
    let (mime, bytes) = smaller(&bytes).unwrap_or((mime, bytes));
    if bytes.len() as u64 > MAX_IMAGE_BYTES {
        return Err(format!(
            "too_large: {} is {} KB. Make a smaller copy first.",
            path.display(),
            size / 1024
        ));
    }
    let data_url = format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&bytes)
    );
    Ok(LoadedImage {
        path,
        mime,
        bytes: bytes.len(),
        data_url,
    })
}

/// A picture a tool returned as base64, made small enough to send. `None`
/// when it is not a picture models take.
pub fn from_base64(data: &str) -> Option<String> {
    let engine = &base64::engine::general_purpose::STANDARD;
    let bytes = engine.decode(data.trim()).ok()?;
    let mime = mime_of(&bytes)?;
    let (mime, bytes) = smaller(&bytes).unwrap_or((mime, bytes));
    (bytes.len() as u64 <= MAX_IMAGE_BYTES)
        .then(|| format!("data:{mime};base64,{}", engine.encode(&bytes)))
}

/// A copy that fits [`MAX_SIDE`] and [`MAX_IMAGE_BYTES`], or `None` when the
/// picture already does or cannot be decoded.
fn smaller(bytes: &[u8]) -> Option<(&'static str, Vec<u8>)> {
    let reader = || {
        image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .ok()
    };
    let (width, height) = reader()?.into_dimensions().ok()?;
    let heavy = bytes.len() as u64 > MAX_IMAGE_BYTES;
    if width.max(height) <= MAX_SIDE && !heavy {
        return None;
    }
    let mut decoder = reader()?.into_decoder().ok()?;
    let turned = image::ImageDecoder::orientation(&mut decoder).ok();
    let mut picture = image::DynamicImage::from_decoder(decoder).ok()?;
    if let Some(turned) = turned {
        picture.apply_orientation(turned);
    }
    if width.max(height) > MAX_SIDE {
        picture = picture.resize(MAX_SIDE, MAX_SIDE, image::imageops::FilterType::Triangle);
    }
    let encode = |picture: &image::DynamicImage, format| {
        let mut out = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut out, format).ok()?;
        Some(out.into_inner())
    };
    // PNG keeps small text sharp; a photo that stays too big becomes a JPEG.
    let photo = mime_of(bytes) == Some("image/jpeg");
    if !photo
        && let Some(png) = encode(&picture, image::ImageFormat::Png)
        && png.len() as u64 <= MAX_IMAGE_BYTES
    {
        return Some(("image/png", png));
    }
    let picture = image::DynamicImage::ImageRgb8(picture.into_rgb8());
    Some(("image/jpeg", encode(&picture, image::ImageFormat::Jpeg)?))
}

/// The type the bytes say they are; the extension is not trusted.
fn mime_of(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// Whether a model name says the model takes images. Names that do not say
/// so get no `view_image`; `--vision` turns it on for any model.
pub fn sees_images(model: &str) -> bool {
    let model = model.to_ascii_lowercase();
    let name = model.rsplit('/').next().unwrap_or(&model);
    let tokens: Vec<&str> = name
        .split(|c: char| !c.is_ascii_alphanumeric() && c != '.')
        .collect();
    tokens
        .iter()
        .any(|token| matches!(*token, "vl" | "vision" | "omni" | "multimodal"))
        || ["gemini", "gpt-4o", "gpt-4.1", "claude", "llava", "pixtral"]
            .iter()
            .any(|family| name.starts_with(family))
        || name.strip_prefix("gpt-").is_some_and(|rest| {
            let digits = rest.split(|c: char| !c.is_ascii_digit()).next();
            digits.is_some_and(|major| major.parse::<u32>().is_ok_and(|major| major >= 5))
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    /// A 1×1 PNG.
    pub const PIXEL: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15\xc4\x89\x00\x00\x00\rIDATx\x9cc\xf8\x0f\x00\x00\x01\x01\x00\x05\x18\xd8N\x00\x00\x00\x00IEND\xaeB`\x82";

    #[test]
    fn images_are_typed_by_their_bytes() {
        let dir = tempfile::tempdir().expect("dir");
        let png = dir.path().join("shot.jpg");
        std::fs::write(&png, PIXEL).expect("png");
        let image = load(&png).expect("load");
        assert_eq!(image.mime, "image/png");
        assert!(
            image
                .data_url
                .starts_with("data:image/png;base64,iVBORw0KGgo")
        );
        let text = dir.path().join("notes.png");
        std::fs::write(&text, "not an image").expect("text");
        assert!(load(&text).expect_err("text").starts_with("unsupported:"));
    }

    #[test]
    fn a_large_picture_is_sent_smaller() {
        let dir = tempfile::tempdir().expect("dir");
        for (name, mime) in [("a.png", "image/png"), ("a.jpg", "image/jpeg")] {
            let path = dir.path().join(name);
            image::RgbImage::new(4096, 1024).save(&path).expect("save");
            let shown = load(&path).expect("load");
            assert_eq!(shown.mime, mime);
            let data = shown.data_url.split_once(',').expect("data").1;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(data)
                .expect("base64");
            let picture = image::load_from_memory(&bytes).expect("picture");
            assert_eq!((picture.width(), picture.height()), (2048, 512), "{name}");
        }
    }

    #[test]
    fn model_names_that_say_vision_get_the_tool() {
        for model in [
            "nvidia/nemotron-3.5-super-vl-120b-a12b",
            "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning",
            "qwen/qwen2.5-vl-7b-instruct",
            "gemini-3.5-flash-lite",
            "openai/gpt-4o-mini",
            "gpt-5-mini",
            "openai/gpt-6.2-sol",
            "meta/llama-3.2-11b-vision-instruct",
        ] {
            assert!(sees_images(model), "{model}");
        }
        for model in [
            "nvidia/nemotron-3.5-bolt-e4b",
            "qwen/qwen4-35b-a3b",
            "deepseek-v4",
            "openai/gpt-oss-120b",
            "devlin-7b",
        ] {
            assert!(!sees_images(model), "{model}");
        }
    }

    #[test]
    fn the_path_argument_is_required() {
        assert_eq!(
            path_argument(r#"{"path":"a.png"}"#),
            Ok("a.png".to_string())
        );
        assert!(path_argument("{}").is_err());
    }
}
