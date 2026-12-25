//! What a command made, said in a line.
//!
//! A command that writes a picture, a video, a 3D model or a page prints
//! nothing about it, or only what the model's own script claims. Models then
//! spend steps on finding out, or believe a script that is wrong: one said a
//! 3D model was fine because its test counted an open skin as right. So the
//! result of a command names the files of these kinds it made, with the facts
//! that decide whether they can be used: size, length, sound, a closed skin,
//! nothing to be seen. The checks read the file and take milliseconds; a page
//! is opened by [`crate::page`].

use std::collections::HashMap;
use std::path::Path;
use std::path::PathBuf;
use std::time::SystemTime;

/// Files looked at in the workspace; a larger one is only seen in part.
const MAX_ENTRIES: usize = 3000;
const MAX_DEPTH: usize = 3;
/// Files named after one command. More of one sort are a batch, such as the
/// frames of a video or a test suite's output, and are left out.
const MAX_NAMED: usize = 4;
const MAX_BYTES: u64 = 200 * 1024 * 1024;
const SKIP: &[&str] = &["node_modules", "target", "dist", "venv", "__pycache__"];

/// The files of a known kind in `root` that changed at or after `since`,
/// newest first.
pub fn since(root: &Path, since: SystemTime) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut left = MAX_ENTRIES;
    let mut folders = vec![(root.to_path_buf(), 0)];
    while let Some((folder, depth)) = folders.pop() {
        for entry in std::fs::read_dir(&folder).into_iter().flatten().flatten() {
            if left == 0 {
                break;
            }
            left -= 1;
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                if depth < MAX_DEPTH && !name.starts_with('.') && !SKIP.contains(&name.as_str()) {
                    folders.push((entry.path(), depth + 1));
                }
            } else if kind.is_file()
                && (known(&name) || crate::page::is_page(&name))
                && let Ok(meta) = entry.metadata()
                && let Ok(changed) = meta.modified()
                && changed >= since
                && meta.len() <= MAX_BYTES
            {
                found.push((changed, entry.path()));
            }
        }
    }
    found.sort_by(|a, b| b.cmp(a));
    let mut found: Vec<PathBuf> = found.into_iter().map(|(_, path)| path).collect();
    for sort in [is_picture, crate::page::is_page] {
        let of_sort = |path: &PathBuf| sort(&path.to_string_lossy());
        if found.iter().filter(|path| of_sort(path)).count() > MAX_NAMED {
            found.retain(|path| !of_sort(path));
        }
    }
    found.truncate(MAX_NAMED);
    found
}

fn ending(name: &str) -> String {
    name.rsplit_once('.')
        .map(|(_, ending)| ending.to_ascii_lowercase())
        .unwrap_or_default()
}

fn is_picture(name: &str) -> bool {
    matches!(
        ending(name).as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "webp"
    )
}

fn known(name: &str) -> bool {
    is_picture(name)
        || matches!(
            ending(name).as_str(),
            "stl" | "mp4" | "m4v" | "mov" | "xlsx"
        )
}

/// The facts about one file; `None` when there is nothing to say.
pub fn facts(path: &Path) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    if bytes.is_empty() {
        return Some("empty file".to_string());
    }
    match ending(&path.to_string_lossy()).as_str() {
        "xlsx" => ram_tools::document::workbook_trouble(&bytes),
        "stl" => Some(solid(&bytes).unwrap_or_else(|| "not a readable STL file".to_string())),
        "mp4" | "m4v" | "mov" => {
            Some(film(&bytes).unwrap_or_else(|| "not a playable video".to_string()))
        }
        _ if !is_picture(&path.to_string_lossy()) => None,
        _ => Some(picture(&bytes).unwrap_or_else(|| "not a readable picture".to_string())),
    }
}

fn picture(bytes: &[u8]) -> Option<String> {
    let shown = image::load_from_memory(bytes).ok()?.to_rgba8();
    let mut out = format!("{} x {} pixels", shown.width(), shown.height());
    let first = shown.pixels().next()?;
    if shown.pixels().all(|pixel| pixel == first) {
        out.push_str(", one colour all over");
    }
    Some(out)
}

type Corner = [u32; 3];

/// A 3D model: its size, and whether its skin is closed, which a printer needs.
fn solid(bytes: &[u8]) -> Option<String> {
    let faces = binary_faces(bytes).or_else(|| text_faces(bytes))?;
    let mut low = [f32::MAX; 3];
    let mut high = [f32::MIN; 3];
    let mut edges: HashMap<(Corner, Corner), i32> = HashMap::new();
    for face in &faces {
        // `-0.0` and `0.0` are one place.
        let corners = face.map(|corner| corner.map(|value| (value + 0.0).to_bits()));
        for corner in face {
            for axis in 0..3 {
                low[axis] = low[axis].min(corner[axis]);
                high[axis] = high[axis].max(corner[axis]);
            }
        }
        for at in 0..3 {
            let (a, b) = (corners[at], corners[(at + 1) % 3]);
            *edges.entry((a.min(b), a.max(b))).or_default() += 1;
        }
    }
    let size: Vec<String> = (0..3)
        .map(|axis| {
            let long = format!("{:.2}", high[axis] - low[axis]);
            long.trim_end_matches('0').trim_end_matches('.').to_string()
        })
        .collect();
    let open = edges.values().filter(|count| **count == 1).count();
    let shared = edges.values().filter(|count| **count > 2).count();
    let mut out = format!("{} triangles, {} units", faces.len(), size.join(" x "));
    if open + shared == 0 {
        out.push_str(", closed skin");
    } else {
        out.push_str(&format!(
            ", NOT closed: {open} edges belong to one triangle only and {shared} to more than two. A solid for printing has exactly two at every edge, also around an opening, where the inner and the outer wall meet"
        ));
    }
    Some(out)
}

fn binary_faces(bytes: &[u8]) -> Option<Vec<[[f32; 3]; 3]>> {
    let count = usize::try_from(u32::from_le_bytes(bytes.get(80..84)?.try_into().ok()?)).ok()?;
    let body = bytes.get(84..)?;
    if count == 0 || body.len() != count.checked_mul(50)? {
        return None;
    }
    let number = |part: &[u8]| part.try_into().map(f32::from_le_bytes).unwrap_or(f32::NAN);
    Some(
        body.as_chunks::<50>()
            .0
            .iter()
            .map(|face| {
                // Twelve bytes of direction, then the three corners.
                [12, 24, 36].map(|at| [0, 4, 8].map(|axis| number(&face[at + axis..at + axis + 4])))
            })
            .collect(),
    )
}

fn text_faces(bytes: &[u8]) -> Option<Vec<[[f32; 3]; 3]>> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut corners = Vec::new();
    for line in text.lines() {
        if let Some(rest) = line.trim_start().strip_prefix("vertex") {
            let mut values = rest.split_whitespace().map(str::parse::<f32>);
            corners.push([
                values.next()?.ok()?,
                values.next()?.ok()?,
                values.next()?.ok()?,
            ]);
        }
    }
    let faces = corners.as_chunks::<3>().0.to_vec();
    (!faces.is_empty()).then_some(faces)
}

/// A video: its length, picture size and whether it has sound, from the boxes
/// at the head of every MP4 and MOV file.
fn film(bytes: &[u8]) -> Option<String> {
    let moov = inside(bytes, *b"moov")?;
    let head = inside(moov, *b"mvhd")?;
    let (scale, length) = if *head.first()? == 1 {
        (whole(head, 20, 4)?, whole(head, 24, 8)?)
    } else {
        (whole(head, 12, 4)?, whole(head, 16, 4)?)
    };
    let mut size = None;
    let mut sound = false;
    for track in all(moov, *b"trak") {
        let media = inside(track, *b"mdia")?;
        match inside(media, *b"hdlr").and_then(|handler| handler.get(8..12)) {
            Some(b"vide") => {
                // Width and height close the track's head, in 16.16 numbers.
                let head = inside(track, *b"tkhd")?;
                let at = head.len().checked_sub(8)?;
                size = Some((whole(head, at, 2)?, whole(head, at + 4, 2)?));
            }
            Some(b"soun") => sound = true,
            _ => {}
        }
    }
    let tenths = length * 10 / scale.max(1);
    let mut out = format!("{}.{} s", tenths / 10, tenths % 10);
    if let Some((width, height)) = size {
        out.push_str(&format!(", {width} x {height}"));
    }
    out.push_str(if sound {
        ", with sound"
    } else {
        ", no sound track"
    });
    Some(out)
}

fn whole(bytes: &[u8], at: usize, long: usize) -> Option<u64> {
    let part = bytes.get(at..at.checked_add(long)?)?;
    Some(part.iter().fold(0, |sum, byte| sum << 8 | u64::from(*byte)))
}

fn inside(bytes: &[u8], name: [u8; 4]) -> Option<&[u8]> {
    all(bytes, name).into_iter().next()
}

/// The contents of the boxes called `name`, side by side in `bytes`.
fn all(bytes: &[u8], name: [u8; 4]) -> Vec<&[u8]> {
    let mut found = Vec::new();
    let mut rest = bytes;
    while let Some(short) = whole(rest, 0, 4) {
        let (head, long) = match short {
            1 => (16, whole(rest, 8, 8).unwrap_or(0)),
            0 => (8, rest.len() as u64),
            _ => (8, short),
        };
        let long = usize::try_from(long).unwrap_or(usize::MAX);
        if long < head {
            break;
        }
        if rest.get(4..8) == Some(&name) {
            found.push(rest.get(head..long).unwrap_or_default());
        }
        let Some(next) = rest.get(long..) else {
            break;
        };
        rest = next;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;

    fn stl(faces: &[[[f32; 3]; 3]]) -> Vec<u8> {
        let mut out = vec![0u8; 80];
        out.extend(u32::try_from(faces.len()).expect("count").to_le_bytes());
        for face in faces {
            out.extend([0u8; 12]);
            for value in face.iter().flatten() {
                out.extend(value.to_le_bytes());
            }
            out.extend([0u8; 2]);
        }
        out
    }

    #[test]
    fn an_open_skin_is_named() {
        let (a, b, c, d) = (
            [0.0, 0.0, 0.0],
            [10.0, 0.0, 0.0],
            [0.0, 10.0, 0.0],
            [0.0, -0.0, 2.5],
        );
        let all = [[a, c, b], [a, b, d], [b, c, d], [c, a, d]];
        assert_eq!(
            solid(&stl(&all)).expect("facts"),
            "4 triangles, 10 x 10 x 2.5 units, closed skin"
        );
        let open = solid(&stl(&all[..3])).expect("facts");
        assert!(open.contains("NOT closed: 3 edges"), "{open}");
        let text = "solid x\nfacet normal 0 0 1\nouter loop\nvertex 0 0 0\nvertex 1 0 0\nvertex 0 1 0\nendloop\nendfacet\nendsolid";
        assert!(
            solid(text.as_bytes())
                .expect("facts")
                .starts_with("1 triangles, 1 x 1 x 0 units")
        );
        assert_eq!(solid(b"nothing of the kind"), None);
    }

    fn a_box(name: &str, inside: &[u8]) -> Vec<u8> {
        let mut out = u32::try_from(inside.len() + 8)
            .expect("size")
            .to_be_bytes()
            .to_vec();
        out.extend(name.bytes());
        out.extend(inside);
        out
    }

    #[test]
    fn a_video_tells_its_length_size_and_sound() {
        let mut head = vec![0u8; 100];
        head[12..16].copy_from_slice(&1000u32.to_be_bytes());
        head[16..20].copy_from_slice(&12_050u32.to_be_bytes());
        let track = |kind: &str| {
            let mut place = vec![0u8; 84];
            place[76..78].copy_from_slice(&1280u16.to_be_bytes());
            place[80..82].copy_from_slice(&720u16.to_be_bytes());
            let handler = [&[0u8; 8], kind.as_bytes(), &[0u8; 12]].concat();
            let media = a_box("mdia", &a_box("hdlr", &handler));
            a_box("trak", &[a_box("tkhd", &place), media].concat())
        };
        let film_with = |tracks: &[Vec<u8>]| {
            let moov = [a_box("mvhd", &head), tracks.concat()].concat();
            [a_box("ftyp", b"isom"), a_box("moov", &moov)].concat()
        };
        assert_eq!(
            film(&film_with(&[track("vide"), track("soun")])).expect("facts"),
            "12.0 s, 1280 x 720, with sound"
        );
        assert_eq!(
            film(&film_with(&[track("vide")])).expect("facts"),
            "12.0 s, 1280 x 720, no sound track"
        );
        assert_eq!(film(&[0, 0, 0, 1, b'm']), None);
        assert_eq!(film(b"no video at all"), None);
    }

    #[test]
    fn only_new_files_of_known_kinds_are_named() {
        let dir = tempfile::tempdir().expect("dir");
        let root = dir.path();
        std::fs::create_dir_all(root.join("out/node_modules")).expect("folders");
        let plain = image::RgbaImage::from_pixel(8, 4, image::Rgba([9, 9, 9, 255]));
        plain.save(root.join("out/a.png")).expect("picture");
        plain
            .save(root.join("out/node_modules/b.png"))
            .expect("picture");
        std::fs::write(root.join("notes.txt"), "x").expect("text");
        let start = SystemTime::now() - std::time::Duration::from_secs(60);
        let found = since(root, start);
        assert_eq!(found, vec![root.join("out").join("a.png")]);
        assert_eq!(
            facts(&found[0]).as_deref(),
            Some("8 x 4 pixels, one colour all over")
        );
        for frame in 0..5 {
            plain
                .save(root.join(format!("frame{frame}.png")))
                .expect("picture");
        }
        assert_eq!(since(root, start), Vec::<PathBuf>::new());
        let later = SystemTime::now() + std::time::Duration::from_secs(60);
        assert!(since(root, later).is_empty());
    }
}
