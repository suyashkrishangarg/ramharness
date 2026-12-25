//! Reads the text of PDF, Word, Excel and PowerPoint files, so `read` opens
//! them like any other file, without Python or an office program.
//!
//! Only text comes out: no layout, pictures or styling. A scanned PDF has no
//! text, and the reader says so rather than returning nothing.

use std::io::Cursor;
use std::io::Read;
use std::panic::AssertUnwindSafe;
use std::path::Path;

use quick_xml::events::BytesStart;
use quick_xml::events::Event;
use zip::ZipArchive;

use crate::error::ToolErrorCode;
use crate::error::ToolFailure;

/// The most text taken from one part of an office file. A small archive can
/// unpack to gigabytes.
const MAX_PART: u64 = 64 * 1024 * 1024;

type Archive<'a> = ZipArchive<Cursor<&'a [u8]>>;

/// The text of a document this module knows, or `None` for any other file.
pub fn text_of(path: &Path, bytes: &[u8]) -> Option<Result<String, ToolFailure>> {
    let kind = path.extension()?.to_str()?.to_ascii_lowercase();
    let read = match kind.as_str() {
        "pdf" => pdf(bytes),
        "docx" => office(bytes, word),
        "xlsx" | "xlsm" => office(bytes, excel),
        "pptx" => office(bytes, slides),
        _ => return None,
    };
    let failure = |message: String, remedy: &str| {
        ToolFailure::new(ToolErrorCode::Unsupported, message, remedy)
    };
    Some(match read {
        Ok(text) if text.trim().is_empty() => Err(failure(
            format!("{} has no text in it", path.display()),
            "It may be a scan or hold only pictures. Tell the user instead of guessing what it says.",
        )),
        Ok(text) => Ok(text),
        Err(reason) => Err(failure(
            format!("could not read {}: {reason}", path.display()),
            "The file may be damaged or have a password. Tell the user, or try the skill for this kind of file.",
        )),
    })
}

/// Whether `edit` can change `path` as a Word document.
pub fn is_word(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ending| ending.eq_ignore_ascii_case("docx"))
}

/// What to do instead of editing `path` as text. Models edit a document they
/// have just read as text; "use `xxd`" sent them off to unpack it by hand.
pub fn binary_remedy(path: &Path) -> &'static str {
    let ending = path
        .extension()
        .and_then(|ending| ending.to_str())
        .map(str::to_ascii_lowercase);
    match ending.as_deref() {
        Some("docx" | "xlsx" | "xlsm" | "pptx" | "pdf") => {
            "The file tools change text files only. Load the skill for this kind of file and \
             change it the way that says, or use a script."
        }
        _ => "Use a shell tool with `xxd` or `od` to inspect binary data.",
    }
}

fn pdf(bytes: &[u8]) -> Result<String, String> {
    // The parser panics on some broken files; that must not end the session.
    let pages = std::panic::catch_unwind(AssertUnwindSafe(|| {
        pdf_extract::extract_text_from_mem_by_pages(bytes)
    }))
    .map_err(|_| "the PDF is not well formed".to_string())?
    .map_err(|error| error.to_string())?;
    let mut text = String::new();
    for (index, page) in pages.iter().enumerate() {
        let page = page.trim();
        if !page.is_empty() {
            text.push_str(&format!("== Page {} ==\n{page}\n\n", index + 1));
        }
    }
    Ok(text)
}

fn office(
    bytes: &[u8],
    read: fn(&mut Archive<'_>) -> Result<String, String>,
) -> Result<String, String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes)).map_err(|error| error.to_string())?;
    read(&mut archive)
}

pub(crate) fn part(archive: &mut Archive<'_>, name: &str) -> Result<String, String> {
    if archive.index_for_name(name).is_none()
        && archive.index_for_name(&name.replace('/', "\\")).is_some()
    {
        return Err(
            "its parts are named with `\\` instead of `/`, so Word, Excel and PowerPoint cannot \
             open it either. Windows' own zip tools do that; pack it again with Python's `zipfile`"
                .to_string(),
        );
    }
    let file = archive
        .by_name(name)
        .map_err(|error| format!("{name}: {error}"))?;
    let mut text = String::new();
    file.take(MAX_PART)
        .read_to_string(&mut text)
        .map_err(|error| format!("{name}: {error}"))?;
    Ok(text)
}

/// Calls `on` for every tag and piece of text of an XML part, in order.
fn walk(xml: &str, mut on: impl FnMut(Node<'_>)) -> Result<(), String> {
    let mut reader = quick_xml::Reader::from_str(xml);
    loop {
        match reader.read_event().map_err(|error| error.to_string())? {
            Event::Start(tag) => on(Node::Open(&tag)),
            Event::Empty(tag) => {
                on(Node::Open(&tag));
                on(Node::Close(tag.local_name().as_ref()));
            }
            Event::End(tag) => on(Node::Close(tag.local_name().as_ref())),
            Event::Text(text) => {
                on(Node::Text(
                    &text.decode().map_err(|error| error.to_string())?,
                ));
            }
            Event::GeneralRef(name) => {
                if let Ok(Some(ch)) = name.resolve_char_ref() {
                    on(Node::Text(ch.encode_utf8(&mut [0; 4])));
                } else if let Some(text) = name
                    .decode()
                    .ok()
                    .and_then(|name| quick_xml::escape::resolve_predefined_entity(&name))
                {
                    on(Node::Text(text));
                }
            }
            Event::Eof => return Ok(()),
            _ => {}
        }
    }
}

enum Node<'a> {
    Open(&'a BytesStart<'a>),
    Close(&'a [u8]),
    Text(&'a str),
}

fn attribute(tag: &BytesStart<'_>, name: &[u8]) -> Option<String> {
    tag.attributes()
        .flatten()
        .find(|attribute| attribute.key.local_name().as_ref() == name)
        .map(|attribute| {
            let value = String::from_utf8_lossy(&attribute.value).into_owned();
            match quick_xml::escape::unescape(&value) {
                Ok(plain) => plain.into_owned(),
                Err(_) => value,
            }
        })
}

/// The paragraphs of a Word or PowerPoint part: headings start with `#`, list
/// items with `-`, and table cells are split by tabs.
fn paragraphs(xml: &str) -> Result<String, String> {
    let mut text = String::new();
    let mut inside = false;
    let mut cells = 0usize;
    let mut start = 0usize;
    let mut mark = String::new();
    walk(xml, |node| match node {
        Node::Open(tag) => match tag.local_name().as_ref() {
            b"p" => {
                start = text.len();
                mark.clear();
            }
            b"pStyle" => {
                let style = attribute(tag, b"val").unwrap_or_default();
                let level = style.strip_prefix("Heading").and_then(|n| n.parse().ok());
                if let Some(level) = level.or((style == "Title").then_some(1usize)) {
                    mark = format!("{} ", "#".repeat(level.min(6)));
                }
            }
            b"numPr" => mark = "- ".to_string(),
            b"t" => inside = true,
            b"tab" => text.push('\t'),
            b"br" | b"cr" => text.push('\n'),
            b"tc" => cells += 1,
            _ => {}
        },
        Node::Close(b"t") => inside = false,
        Node::Close(b"p") if cells > 0 => text.push(' '),
        Node::Close(b"p") => {
            if !mark.is_empty() && text.len() > start {
                text.insert_str(start, &mark);
            }
            text.push('\n');
        }
        Node::Close(b"tc") => {
            cells = cells.saturating_sub(1);
            text.truncate(text.trim_end_matches(' ').len());
            text.push('\t');
        }
        Node::Close(b"tr") => {
            text.truncate(text.trim_end_matches('\t').len());
            text.push('\n');
        }
        Node::Text(piece) if inside => text.push_str(piece),
        _ => {}
    })?;
    Ok(text)
}

fn word(archive: &mut Archive<'_>) -> Result<String, String> {
    let mut text = paragraphs(&part(archive, "word/document.xml")?)?;
    for name in ["word/footnotes.xml", "word/comments.xml"] {
        if let Ok(xml) = part(archive, name) {
            let notes = paragraphs(&xml)?;
            if !notes.trim().is_empty() {
                let title = name.trim_start_matches("word/").trim_end_matches(".xml");
                text.push_str(&format!("\n== {title} ==\n{}\n", notes.trim()));
            }
        }
    }
    Ok(text)
}

/// The parts named `<stem><number>.xml`, in number order.
fn numbered(archive: &Archive<'_>, stem: &str) -> Vec<(u32, String)> {
    let mut found: Vec<(u32, String)> = archive
        .file_names()
        .filter_map(|name| {
            let name = name.ok()?;
            let number = name.strip_prefix(stem)?.strip_suffix(".xml")?;
            Some((number.parse().ok()?, name.to_string()))
        })
        .collect();
    found.sort();
    found
}

/// Where a part's links lead: id, kind and file.
fn links(archive: &mut Archive<'_>, of: &str) -> Vec<(String, String, String)> {
    let (folder, name) = of.rsplit_once('/').unwrap_or(("", of));
    let Ok(xml) = part(archive, &format!("{folder}/_rels/{name}.rels")) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    let _ = walk(&xml, |node| {
        if let Node::Open(tag) = node
            && tag.local_name().as_ref() == b"Relationship"
            && let (Some(id), Some(kind), Some(target)) = (
                attribute(tag, b"Id"),
                attribute(tag, b"Type"),
                attribute(tag, b"Target"),
            )
        {
            let file = match target.strip_prefix('/') {
                Some(whole) => whole.to_string(),
                None => {
                    let mut at: Vec<&str> = folder.split('/').collect();
                    for step in target.split('/') {
                        if step == ".." {
                            at.pop();
                        } else {
                            at.push(step);
                        }
                    }
                    at.join("/")
                }
            };
            found.push((id, kind, file));
        }
    });
    found
}

/// The slides in the order they are shown, which is not that of their files.
fn shown(archive: &mut Archive<'_>) -> Vec<String> {
    let of = links(archive, "ppt/presentation.xml");
    let mut found = Vec::new();
    if let Ok(xml) = part(archive, "ppt/presentation.xml") {
        let _ = walk(&xml, |node| {
            if let Node::Open(tag) = node
                && tag.local_name().as_ref() == b"sldId"
                // It has an `id` of its own beside that of the link.
                && let Some(id) = (tag.attributes().flatten()).find(|attribute| {
                    attribute.key.prefix().is_some()
                        && attribute.key.local_name().as_ref() == b"id"
                })
                && let Some((_, _, file)) =
                    (of.iter()).find(|(known, _, _)| known.as_bytes() == id.value.as_ref())
            {
                found.push(file.clone());
            }
        });
    }
    if found.is_empty() {
        found = (numbered(archive, "ppt/slides/slide").into_iter())
            .map(|(_, name)| name)
            .collect();
    }
    found
}

fn slides(archive: &mut Archive<'_>) -> Result<String, String> {
    let mut text = String::new();
    for (index, name) in shown(archive).into_iter().enumerate() {
        let slide = paragraphs(&part(archive, &name)?)?;
        text.push_str(&format!("== Slide {} ==\n{}\n", index + 1, slide.trim()));
        let notes = (links(archive, &name).into_iter())
            .find(|(_, kind, _)| kind.ends_with("/notesSlide"))
            .map(|(_, _, file)| file);
        if let Some(xml) = notes.and_then(|file| part(archive, &file).ok()) {
            let notes = paragraphs(&xml)?;
            if !notes.trim().is_empty() {
                text.push_str(&format!("Notes: {}\n", notes.trim()));
            }
        }
        text.push('\n');
    }
    Ok(text)
}

/// Each sheet as rows of tab-separated values, each after the name of its
/// first cell: from line numbers alone a model took row 2 for row 3 and wrote
/// its formulas for the wrong rows. A formula follows its result, or stands
/// alone in a file no spreadsheet program has calculated yet.
fn excel(archive: &mut Archive<'_>) -> Result<String, String> {
    let mut shared: Vec<String> = Vec::new();
    if let Ok(xml) = part(archive, "xl/sharedStrings.xml") {
        let mut inside = false;
        walk(&xml, |node| match node {
            Node::Open(tag) => match tag.local_name().as_ref() {
                b"si" => shared.push(String::new()),
                b"t" => inside = true,
                _ => {}
            },
            Node::Close(b"t") => inside = false,
            Node::Text(piece) if inside => {
                if let Some(last) = shared.last_mut() {
                    last.push_str(piece);
                }
            }
            _ => {}
        })?;
    }
    // The workbook names the sheets in order; its relations say which part
    // holds each.
    let mut targets = std::collections::HashMap::new();
    if let Ok(xml) = part(archive, "xl/_rels/workbook.xml.rels") {
        walk(&xml, |node| {
            if let Node::Open(tag) = node
                && let (Some(id), Some(target)) = (attribute(tag, b"Id"), attribute(tag, b"Target"))
            {
                let target = target.strip_prefix("/xl/").unwrap_or(&target);
                targets.insert(id, format!("xl/{target}"));
            }
        })?;
    }
    let mut sheets = Vec::new();
    walk(&part(archive, "xl/workbook.xml")?, |node| {
        if let Node::Open(tag) = node
            && tag.local_name().as_ref() == b"sheet"
            && let Some(target) = attribute(tag, b"id").and_then(|id| targets.get(&id))
        {
            sheets.push((attribute(tag, b"name").unwrap_or_default(), target.clone()));
        }
    })?;

    let dates = date_styles(archive)?;
    let mut text = String::new();
    for (name, part_name) in sheets {
        let mut number = 0usize;
        let mut dated = false;
        text.push_str(&format!("== Sheet: {name} ==\n"));
        let mut rows = String::new();
        let mut widest = 0usize;
        let mut filled = std::collections::HashSet::new();
        let mut formulas: Vec<(usize, usize, String)> = Vec::new();
        let mut row: Vec<String> = Vec::new();
        let mut kind = String::new();
        let mut value = String::new();
        let mut formula = String::new();
        let mut inside = false;
        let mut in_formula = false;
        walk(&part(archive, &part_name)?, |node| match node {
            Node::Open(tag) => match tag.local_name().as_ref() {
                b"row" => {
                    number = attribute(tag, b"r")
                        .and_then(|number| number.parse().ok())
                        .unwrap_or(number + 1);
                }
                b"c" => {
                    dated = attribute(tag, b"s")
                        .and_then(|style| style.parse::<usize>().ok())
                        .is_some_and(|style| dates.get(style) == Some(&true));
                    kind = attribute(tag, b"t").unwrap_or_default();
                    value.clear();
                    formula.clear();
                    // Empty cells are left out of the file: keep the columns.
                    let column = attribute(tag, b"r").map_or(row.len(), |cell| column_of(&cell));
                    if column > row.len() && column < 1024 {
                        row.resize(column, String::new());
                    }
                }
                b"v" | b"t" => inside = true,
                b"f" => in_formula = true,
                _ => {}
            },
            Node::Close(b"v" | b"t") => inside = false,
            Node::Close(b"f") => in_formula = false,
            Node::Close(b"c") => {
                let shown = if kind == "s" {
                    value
                        .parse::<usize>()
                        .ok()
                        .and_then(|index| shared.get(index).cloned())
                        .unwrap_or_default()
                } else {
                    (dated && matches!(kind.as_str(), "" | "n"))
                        .then(|| date_of(&value))
                        .flatten()
                        .unwrap_or_else(|| value.clone())
                };
                let shown = match (shown.is_empty(), formula.is_empty()) {
                    (_, true) => shown,
                    (true, false) => format!("={formula}"),
                    (false, false) => format!("{shown} (={formula})"),
                };
                if !shown.is_empty() {
                    filled.insert((row.len(), number));
                }
                if !formula.is_empty() {
                    formulas.push((row.len(), number, formula.clone()));
                }
                row.push(shown.replace(['\n', '\t'], " "));
            }
            Node::Close(b"row") => {
                let cells = row.join("\t");
                if !cells.trim_end().is_empty() {
                    widest = widest.max(cells.trim_end().split('\t').count());
                    rows.push_str(&format!("row {number}\t{}\n", cells.trim_end()));
                }
                row.clear();
            }
            Node::Text(piece) if inside => value.push_str(piece),
            Node::Text(piece) if in_formula => formula.push_str(piece),
            _ => {}
        })?;
        // The letters stand above the cells, as in a spreadsheet: with the name
        // of the first cell before each row, a model took every column for the
        // next one and wrote formulas that added nothing (2026-12-25).
        if widest > 0 {
            let letters: Vec<String> = (0..widest).map(letters_of).collect();
            text.push_str(&format!("\t{}\n{rows}", letters.join("\t")));
        }
        let empty: Vec<String> = formulas
            .iter()
            .filter_map(|(column, row, formula)| {
                let used = cells_in(formula)
                    .into_iter()
                    .find(|cell| !filled.contains(cell))?;
                let name = |column: usize, row: usize| format!("{}{row}", letters_of(column));
                Some(format!(
                    "{} uses {}",
                    name(*column, *row),
                    name(used.0, used.1)
                ))
            })
            .collect();
        if !empty.is_empty() {
            let more = match empty.len() {
                0..=3 => String::new(),
                all => format!(" and {} more", all - 3),
            };
            text.push_str(&format!(
                "{EMPTY_INPUT}{}{more}]\n",
                empty[..empty.len().min(3)].join(", ")
            ));
        }
        text.push('\n');
    }
    Ok(text)
}

/// Starts the line that names formulas whose cell has nothing in it.
const EMPTY_INPUT: &str = "[formulas that use an empty cell: ";

/// What is wrong in a workbook that was just made, if anything: formulas that
/// use an empty cell. They count it as 0, and nobody is told.
pub fn workbook_trouble(bytes: &[u8]) -> Option<String> {
    let text = office(bytes, excel).ok()?;
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| line.starts_with(EMPTY_INPUT))
        .collect();
    (!lines.is_empty()).then(|| lines.join(" ").replace(['[', ']'], ""))
}

/// The single cells of the same sheet that a formula reckons with, as column
/// (from 0) and row. Ranges may well have gaps, and one that asks whether a
/// cell is empty knows that it can be: both give none.
fn cells_in(formula: &str) -> Vec<(usize, usize)> {
    let upper = formula.to_ascii_uppercase();
    if ["IF", "BLANK", "COUNT", "\"", "'", "["]
        .iter()
        .any(|word| upper.contains(word))
    {
        return Vec::new();
    }
    let word =
        |c: char| c.is_ascii_alphanumeric() || matches!(c, '$' | '_' | '.' | '!' | ':' | '(');
    let mut cells = Vec::new();
    for piece in upper.split(|c: char| !word(c)) {
        // `SUM(A1` is a function and its first cell.
        let piece = piece.rsplit('(').next().unwrap_or(piece).replace('$', "");
        let letters = piece.bytes().take_while(u8::is_ascii_uppercase).count();
        if (1..=3).contains(&letters)
            && let Ok(row) = piece[letters..].parse::<usize>()
            && row > 0
        {
            cells.push((column_of(&piece), row));
        }
    }
    cells
}

/// For each cell style, whether it shows its number as a date or a time.
fn date_styles(archive: &mut Archive<'_>) -> Result<Vec<bool>, String> {
    let Ok(xml) = part(archive, "xl/styles.xml") else {
        return Ok(Vec::new());
    };
    let mut own = std::collections::HashSet::new();
    let mut styles = Vec::new();
    let mut inside = false;
    walk(&xml, |node| match node {
        Node::Open(tag) => match tag.local_name().as_ref() {
            b"numFmt" => {
                // Without its literal text and colours, such as "[Red]".
                let code = attribute(tag, b"formatCode").unwrap_or_default();
                let mut plain = String::new();
                let mut until = None;
                for c in code.to_ascii_lowercase().chars() {
                    match until {
                        Some(end) if c == end => until = None,
                        Some(_) => {}
                        None if c == '"' => until = Some('"'),
                        None if c == '[' => until = Some(']'),
                        None => plain.push(c),
                    }
                }
                if plain.contains(['y', 'd', 'h'])
                    && let Some(id) = attribute(tag, b"numFmtId")
                {
                    own.insert(id);
                }
            }
            b"cellXfs" => inside = true,
            b"xf" if inside => {
                let id = attribute(tag, b"numFmtId").unwrap_or_default();
                let known = matches!(id.parse::<u32>(), Ok(14..=22 | 45..=47));
                styles.push(known || own.contains(&id));
            }
            _ => {}
        },
        Node::Close(b"cellXfs") => inside = false,
        _ => {}
    })?;
    Ok(styles)
}

/// The day (and time) a spreadsheet's number stands for: days since the end
/// of 1899. A time alone stays a number.
fn date_of(value: &str) -> Option<String> {
    let value: f64 = value.parse().ok()?;
    // Below 61 lies a day that never was, 29 February 1900.
    if !(61.0..2_958_466.0).contains(&value) {
        return None;
    }
    let minutes = (value.fract() * 1440.0).round() as u32;
    // Days to a date, after Howard Hinnant's `civil_from_days`.
    let days = value.trunc() as i64 + i64::from(minutes / 1440) - 25_569 + 719_468;
    let era = days / 146_097;
    let day_of_era = days % 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted + 2) / 5 + 1;
    let month = if shifted < 10 {
        shifted + 3
    } else {
        shifted - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    let date = format!("{year:04}-{month:02}-{day:02}");
    let minutes = minutes % 1440;
    Some(match minutes {
        0 => date,
        _ => format!("{date} {:02}:{:02}", minutes / 60, minutes % 60),
    })
}

/// The letters of a column, from 0: 2 is `C`, 26 is `AA`.
fn letters_of(mut column: usize) -> String {
    let mut letters = String::new();
    loop {
        letters.insert(0, char::from(b'A' + (column % 26) as u8));
        match (column / 26).checked_sub(1) {
            Some(rest) => column = rest,
            None => return letters,
        }
    }
}

/// The column of a cell name, from 0: `C7` is 2.
fn column_of(cell: &str) -> usize {
    cell.bytes()
        .take_while(u8::is_ascii_alphabetic)
        .fold(0usize, |column, letter| {
            column
                .saturating_mul(26)
                .saturating_add(usize::from(letter.to_ascii_uppercase() - b'A') + 1)
        })
        .saturating_sub(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use std::io::Write;

    fn archive(parts: &[(&str, &str)]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, text) in parts {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .expect("part");
            writer.write_all(text.as_bytes()).expect("write");
        }
        writer.finish().expect("finish").into_inner()
    }

    fn read(name: &str, bytes: &[u8]) -> String {
        text_of(Path::new(name), bytes)
            .expect("a known kind")
            .unwrap_or_else(|failure| panic!("{}", failure.render()))
    }

    #[test]
    fn a_word_file_reads_as_paragraphs_and_rows() {
        let body = r#"<w:document xmlns:w="w"><w:body>
            <w:p><w:pPr><w:pStyle w:val="Heading2"/></w:pPr><w:r><w:t>Menu</w:t></w:r></w:p>
            <w:p><w:pPr><w:numPr/></w:pPr><w:r><w:t>one</w:t></w:r></w:p>
            <w:p><w:r><w:t>Fish &amp; chips</w:t></w:r><w:r><w:tab/><w:t xml:space="preserve"> 5&#8364;</w:t></w:r></w:p>
            <w:tbl><w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>b</w:t></w:r></w:p></w:tc></w:tr></w:tbl>
            </w:body></w:document>"#;
        let text = read("a.DOCX", &archive(&[("word/document.xml", body)]));
        assert_eq!(text, "## Menu\n- one\nFish & chips\t 5€\na\tb\n");
    }

    #[test]
    fn a_workbook_reads_as_rows_with_empty_cells_kept() {
        let text = read(
            "a.xlsx",
            &archive(&[
                (
                    "xl/workbook.xml",
                    r#"<workbook><sheets><sheet name="Costs" r:id="b"/><sheet name="Sums" r:id="a"/></sheets></workbook>"#,
                ),
                (
                    "xl/_rels/workbook.xml.rels",
                    r#"<Relationships><Relationship Id="a" Target="worksheets/sheet2.xml"/><Relationship Id="b" Target="/xl/worksheets/sheet1.xml"/></Relationships>"#,
                ),
                (
                    "xl/worksheets/sheet2.xml",
                    r#"<worksheet><sheetData><row><c r="A1"><f>SUM(Costs!C2)</f></c></row></sheetData></worksheet>"#,
                ),
                (
                    "xl/sharedStrings.xml",
                    "<sst><si><t>Item</t></si><si><r><t>Pri</t></r><r><t>ce</t></r></si></sst>",
                ),
                (
                    "xl/worksheets/sheet1.xml",
                    r#"<worksheet><sheetData>
                    <row r="1"><c r="A1" t="s"><v>0</v></c><c r="C1" t="s"><v>1</v></c></row>
                    <row r="2"><c r="A2" t="inlineStr"><is><t>Tea</t></is></c><c r="C2"><f>1+1</f><v>2</v></c></row>
                    </sheetData></worksheet>"#,
                ),
            ]),
        );
        assert_eq!(
            text,
            "== Sheet: Costs ==\n\tA\tB\tC\nrow 1\tItem\t\tPrice\nrow 2\tTea\t\t2 (=1+1)\n\n== Sheet: Sums ==\n\tA\nrow 1\t=SUM(Costs!C2)\n\n"
        );
    }

    #[test]
    fn a_formula_that_uses_an_empty_cell_is_named() {
        let sheet = r#"<worksheet><sheetData>
            <row r="1"><c r="A1"><v>2</v></c><c r="B1"><v>3</v></c></row>
            <row r="2"><c r="A2"><f>A1*B1</f></c><c r="B2"><f>SUM(C1:C9)</f></c><c r="C2"><f>$A$1*C1/100</f></c>
            <c r="D2"><f>IF(C1=0,1,C1)</f></c><c r="E2"><f>ROUND(D1,2)+LOG10(A1)</f></c></row>
            </sheetData></worksheet>"#;
        let bytes = archive(&[
            (
                "xl/workbook.xml",
                r#"<workbook><sheets><sheet name="S" r:id="a"/></sheets></workbook>"#,
            ),
            (
                "xl/_rels/workbook.xml.rels",
                r#"<Relationships><Relationship Id="a" Target="worksheets/sheet1.xml"/></Relationships>"#,
            ),
            ("xl/worksheets/sheet1.xml", sheet),
        ]);
        assert_eq!(
            workbook_trouble(&bytes).as_deref(),
            Some("formulas that use an empty cell: C2 uses C1, E2 uses D1")
        );
        assert_eq!(cells_in("Costs!C2+B2:B9+TAX_2"), vec![]);
        assert_eq!(letters_of(27), "AB");
        assert_eq!(column_of("AB7"), 27);
    }

    #[test]
    fn a_date_reads_as_a_date_and_a_row_keeps_its_number() {
        let text = read(
            "a.xlsx",
            &archive(&[
                (
                    "xl/workbook.xml",
                    r#"<workbook><sheets><sheet name="R&amp;D" r:id="a"/></sheets></workbook>"#,
                ),
                (
                    "xl/_rels/workbook.xml.rels",
                    r#"<Relationships><Relationship Id="a" Target="worksheets/sheet1.xml"/></Relationships>"#,
                ),
                (
                    "xl/styles.xml",
                    r##"<styleSheet><numFmts><numFmt numFmtId="164" formatCode="dd/mm/yyyy hh:mm"/><numFmt numFmtId="165" formatCode="[Red]0.0 &quot;days&quot;"/></numFmts>
                    <cellStyleXfs><xf numFmtId="14"/></cellStyleXfs>
                    <cellXfs><xf numFmtId="0"/><xf numFmtId="14"/><xf numFmtId="164"/><xf numFmtId="165"/></cellXfs></styleSheet>"##,
                ),
                (
                    "xl/worksheets/sheet1.xml",
                    r#"<worksheet><sheetData>
                    <row r="4"><c r="A4" s="1"><v>46081</v></c><c r="B4" s="2"><v>45351.75</v></c><c r="C4" s="3"><v>46081</v></c><c r="D4"><v>46081</v></c></row>
                    </sheetData></worksheet>"#,
                ),
            ]),
        );
        assert_eq!(
            text,
            "== Sheet: R&D ==\n\tA\tB\tC\tD\nrow 4\t2026-02-28\t2024-02-29 18:00\t46081\t46081\n\n"
        );
    }

    #[test]
    fn slides_come_in_order() {
        let slide = |text: &str| format!("<p><a:p><a:r><a:t>{text}</a:t></a:r></a:p></p>");
        let text = read(
            "a.pptx",
            &archive(&[
                ("ppt/slides/slide10.xml", &slide("last")),
                ("ppt/slides/slide2.xml", &slide("second")),
            ]),
        );
        assert_eq!(text, "== Slide 1 ==\nsecond\n\n== Slide 2 ==\nlast\n\n");
        // The order they are shown in counts, not that of the files.
        let link = |id: &str, kind: &str, to: &str| {
            format!(r#"<Relationship Id="{id}" Type="x/{kind}" Target="{to}"/>"#)
        };
        let text = read(
            "a.pptx",
            &archive(&[
                (
                    "ppt/presentation.xml",
                    r#"<p><sldIdLst><sldId id="256" r:id="b"/><sldId id="257" r:id="a"/></sldIdLst></p>"#,
                ),
                (
                    "ppt/_rels/presentation.xml.rels",
                    &format!(
                        "<Relationships>{}{}</Relationships>",
                        link("a", "slide", "slides/slide1.xml"),
                        link("b", "slide", "/ppt/slides/slide7.xml")
                    ),
                ),
                ("ppt/slides/slide1.xml", &slide("last")),
                ("ppt/slides/slide7.xml", &slide("first")),
                (
                    "ppt/slides/_rels/slide7.xml.rels",
                    &format!(
                        "<Relationships>{}</Relationships>",
                        link("n", "notesSlide", "../notesSlides/notesSlide1.xml")
                    ),
                ),
                ("ppt/notesSlides/notesSlide1.xml", &slide("say hi")),
            ]),
        );
        assert_eq!(
            text,
            "== Slide 1 ==\nfirst\nNotes: say hi\n\n== Slide 2 ==\nlast\n\n"
        );
    }

    #[test]
    fn a_broken_or_empty_document_is_an_error_not_a_crash() {
        for (name, bytes) in [
            ("a.pdf", b"%PDF-1.4 nonsense".as_slice()),
            ("a.docx", b"PK nonsense".as_slice()),
        ] {
            let failure = text_of(Path::new(name), bytes)
                .expect("known")
                .expect_err("broken");
            assert!(failure.render().contains("could not read"));
        }
        let empty = archive(&[("word/document.xml", "<w:document/>")]);
        let failure = text_of(Path::new("a.docx"), &empty)
            .expect("known")
            .expect_err("empty");
        assert!(failure.render().contains("no text in it"));
        assert!(text_of(Path::new("a.png"), b"x").is_none());
    }

    #[test]
    fn a_document_packed_by_a_windows_zip_tool_says_what_is_wrong() {
        let packed = archive(&[("word\\document.xml", "<w:document/>")]);
        let failure = text_of(Path::new("a.docx"), &packed)
            .expect("known")
            .expect_err("no such part");
        assert!(
            failure.render().contains("named with `\\`"),
            "{}",
            failure.render()
        );
    }

    #[test]
    fn editing_a_document_as_text_points_to_its_skill() {
        assert!(binary_remedy(Path::new("a.DOCX")).contains("skill"));
        assert!(binary_remedy(Path::new("a.bin")).contains("xxd"));
    }

    #[test]
    fn a_pdf_reads_page_by_page() {
        let mut pdf = String::from("%PDF-1.4\n");
        let mut offsets = Vec::new();
        let stream = "BT /F1 18 Tf 20 100 Td (The code word is heron) Tj ET";
        for (index, body) in [
            "<</Type/Catalog/Pages 2 0 R>>".to_string(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_string(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 300 200]/Contents 4 0 R/Resources<</Font<</F1 5 0 R>>>>>>".to_string(),
            format!("<</Length {}>>stream\n{stream}\nendstream", stream.len()),
            "<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>".to_string(),
        ]
        .iter()
        .enumerate()
        {
            offsets.push(pdf.len());
            pdf.push_str(&format!("{} 0 obj{body}endobj\n", index + 1));
        }
        let table = pdf.len();
        pdf.push_str("xref\n0 6\n0000000000 65535 f \n");
        for offset in offsets {
            pdf.push_str(&format!("{offset:010} 00000 n \n"));
        }
        pdf.push_str(&format!(
            "trailer<</Root 1 0 R/Size 6>>\nstartxref\n{table}\n%%EOF"
        ));
        assert_eq!(
            read("a.pdf", pdf.as_bytes()),
            "== Page 1 ==\nThe code word is heron\n\n"
        );
    }
}
