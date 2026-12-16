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

pub fn schema() -> ToolSchema {
    ToolSchema {
        name: IMAGE_TOOL.to_string(),
        description: "Look at an image file in the workspace (PNG, JPEG, GIF or WebP, up to \
5 MB): a screenshot, a diagram, a rendered page. The picture is shown to you right after the \
result."
            .to_string(),
        parameters: serde_json::json!({
            "type": "object",
            "properties": {
                "path": { "type": "string", "description": "The image file, relative to the workspace." }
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
    if size > MAX_IMAGE_BYTES {
        return Err(format!(
            "too_large: {} is {} KB; images up to {} KB can be shown. Make a smaller copy first.",
            path.display(),
            size / 1024,
            MAX_IMAGE_BYTES / 1024
        ));
    }
    let bytes = std::fs::read(path).map_err(|err| format!("io: {}: {err}", path.display()))?;
    let mime = mime_of(&bytes).ok_or_else(|| {
        format!(
            "unsupported: {} is not a PNG, JPEG, GIF or WebP image.",
            path.display()
        )
    })?;
    let data_url = format!(
        "data:{mime};base64,{}",
        base64::engine::general_purpose::STANDARD.encode(&bytes)
    );
    Ok(LoadedImage {
        path: path.to_path_buf(),
        mime,
        bytes: bytes.len(),
        data_url,
    })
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
        || [
            "gemini", "gpt-4o", "gpt-4.1", "gpt-5", "claude", "llava", "pixtral",
        ]
        .iter()
        .any(|family| name.starts_with(family))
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
    fn model_names_that_say_vision_get_the_tool() {
        for model in [
            "nvidia/nemotron-3.5-super-vl-120b-a12b",
            "nvidia/nemotron-3-nano-omni-30b-a3b-reasoning",
            "qwen/qwen2.5-vl-7b-instruct",
            "gemini-3.5-flash-lite",
            "openai/gpt-4o-mini",
            "meta/llama-3.2-11b-vision-instruct",
        ] {
            assert!(sees_images(model), "{model}");
        }
        for model in [
            "nvidia/nemotron-3.5-bolt-e4b",
            "qwen/qwen4-35b-a3b",
            "deepseek-v4",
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
