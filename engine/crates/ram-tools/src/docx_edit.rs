//! `edit` on a Word document: the model edits the text `read` showed it, and
//! the change goes back into the paragraphs it came from.
//!
//! Models edit a `.docx` like any other file they have just read. Sent away,
//! they unpacked it and changed its XML by hand, in 10 to 15 steps.
//!
//! Matching is `edit`'s own, on the rendered text. A change inside a
//! paragraph keeps the look of the words it starts in. New lines become
//! paragraphs that look like their nearest neighbour of the same kind (`#`
//! heading, `-` list item or plain text). What cannot be placed safely is
//! refused, and then nothing is written.

use std::io::Cursor;
use std::ops::Range;

use quick_xml::escape::escape;
use quick_xml::events::BytesStart;
use quick_xml::events::Event;

use crate::edit::MatchKind;
use crate::edit::replace_text;
use crate::error::ToolErrorCode;
use crate::error::ToolFailure;

const DOCUMENT: &str = "word/document.xml";

/// What an edit made of a document.
#[derive(Debug)]
pub struct Edited {
    pub bytes: Vec<u8>,
    /// The document's text afterwards, as `read` shows it.
    pub text: String,
    pub strategy: MatchKind,
    pub first_line: usize,
    pub replacements: usize,
}

/// The text inside one `<w:t>`.
#[derive(Debug, Clone)]
struct Piece {
    /// Its opening tag in the XML.
    tag: Range<usize>,
    /// What is between the tags.
    inner: Range<usize>,
    /// Where it is in the rendered text.
    shown: Range<usize>,
}

#[derive(Debug, Clone, Default)]
struct Paragraph {
    xml: Range<usize>,
    /// Its line in the rendered text, with the mark, without the line break.
    shown: Range<usize>,
    mark: String,
    /// It is alone on its line and can be copied, replaced or removed whole.
    whole: bool,
}

#[derive(Debug, Default)]
struct Layout {
    text: String,
    pieces: Vec<Piece>,
    paragraphs: Vec<Paragraph>,
}

fn attribute(tag: &BytesStart<'_>, name: &[u8]) -> Option<String> {
    tag.attributes()
        .flatten()
        .find(|attribute| attribute.key.local_name().as_ref() == name)
        .map(|attribute| String::from_utf8_lossy(&attribute.value).into_owned())
}

/// Renders the document as `document::paragraphs` does, and notes where each
/// piece of text and each paragraph is.
fn layout(xml: &str) -> Result<Layout, String> {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut out = Layout::default();
    let mut open: Vec<Paragraph> = Vec::new();
    let mut cells = 0usize;
    let mut inside: Option<Piece> = None;
    let mut before = 0usize;
    loop {
        let event = reader.read_event().map_err(|error| error.to_string())?;
        let after = usize::try_from(reader.buffer_position()).map_err(|error| error.to_string())?;
        let empty = matches!(event, Event::Empty(_));
        match &event {
            Event::Start(tag) | Event::Empty(tag) => match tag.local_name().as_ref() {
                b"p" => {
                    if let Some(outer) = open.last_mut() {
                        outer.whole = false;
                    }
                    open.push(Paragraph {
                        xml: before..before,
                        shown: out.text.len()..out.text.len(),
                        mark: String::new(),
                        whole: cells == 0 && open.is_empty(),
                    });
                }
                b"pStyle" => {
                    let style = attribute(tag, b"val").unwrap_or_default();
                    let level = style.strip_prefix("Heading").and_then(|n| n.parse().ok());
                    if let Some(level) = level.or((style == "Title").then_some(1usize))
                        && let Some(last) = open.last_mut()
                    {
                        last.mark = format!("{} ", "#".repeat(level.min(6)));
                    }
                }
                b"numPr" => {
                    if let Some(last) = open.last_mut() {
                        last.mark = "- ".to_string();
                    }
                }
                b"t" if !empty => {
                    inside = Some(Piece {
                        tag: before..after,
                        inner: after..after,
                        shown: out.text.len()..out.text.len(),
                    });
                }
                b"tab" => out.text.push('\t'),
                b"br" | b"cr" => {
                    out.text.push('\n');
                    if let Some(last) = open.last_mut() {
                        last.whole = false;
                    }
                }
                b"tc" => cells += 1,
                // Taking a paragraph away would take the section or picture with it.
                b"sectPr" | b"drawing" | b"pict" | b"object" => {
                    if let Some(last) = open.last_mut() {
                        last.whole = false;
                    }
                }
                _ => {}
            },
            Event::Text(text) if inside.is_some() => {
                out.text
                    .push_str(&text.decode().map_err(|error| error.to_string())?);
            }
            Event::GeneralRef(name) if inside.is_some() => {
                if let Ok(Some(ch)) = name.resolve_char_ref() {
                    out.text.push(ch);
                } else if let Some(text) = name
                    .decode()
                    .ok()
                    .and_then(|name| quick_xml::escape::resolve_predefined_entity(&name))
                {
                    out.text.push_str(text);
                }
            }
            _ => {}
        }
        let closed = match &event {
            Event::End(tag) => Some(tag.local_name().as_ref().to_vec()),
            Event::Empty(tag) => Some(tag.local_name().as_ref().to_vec()),
            _ => None,
        };
        match closed.as_deref() {
            Some(b"t") => {
                if let Some(mut piece) = inside.take() {
                    piece.inner.end = before;
                    piece.shown.end = out.text.len();
                    out.pieces.push(piece);
                }
            }
            Some(b"p") => {
                if let Some(mut done) = open.pop() {
                    done.xml.end = after;
                    if cells > 0 {
                        out.text.push(' ');
                    } else {
                        let start = done.shown.start;
                        if !done.mark.is_empty() && out.text.len() > start {
                            out.text.insert_str(start, &done.mark);
                            let by = done.mark.len();
                            for piece in out
                                .pieces
                                .iter_mut()
                                .rev()
                                .take_while(|p| p.shown.start >= start)
                            {
                                piece.shown = piece.shown.start + by..piece.shown.end + by;
                            }
                        }
                        done.shown.end = out.text.len();
                        out.text.push('\n');
                    }
                    out.paragraphs.push(done);
                }
            }
            Some(b"tc") => {
                cells = cells.saturating_sub(1);
                out.text.truncate(out.text.trim_end_matches(' ').len());
                out.text.push('\t');
            }
            Some(b"tr") => {
                out.text.truncate(out.text.trim_end_matches('\t').len());
                out.text.push('\n');
            }
            _ => {}
        }
        if matches!(event, Event::Eof) {
            return Ok(out);
        }
        before = after;
    }
}

/// One place to change: `range` of the rendered text becomes `new`.
struct Change {
    range: Range<usize>,
    new: String,
}

/// The parts of `old` that differ in `new`, as narrow as they come.
fn changes(old: &str, new: &str) -> Vec<Change> {
    let (before, after): (Vec<&str>, Vec<&str>) = (
        old.split_inclusive('\n').collect(),
        new.split_inclusive('\n').collect(),
    );
    if before.len() != after.len() {
        return vec![narrow(old, new, 0)];
    }
    let mut at = 0;
    let mut found = Vec::new();
    for (one, other) in before.iter().zip(&after) {
        if one != other {
            found.push(narrow(one, other, at));
        }
        at += one.len();
    }
    found
}

/// The one stretch in which two texts differ; `at` is where they start.
fn narrow(old: &str, new: &str, at: usize) -> Change {
    let same: usize = old
        .chars()
        .zip(new.chars())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    let tail: usize = old[same..]
        .chars()
        .rev()
        .zip(new[same..].chars().rev())
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len_utf8())
        .sum();
    Change {
        range: at + same..at + old.len() - tail,
        new: new[same..new.len() - tail].to_string(),
    }
}

fn refused(why: &str) -> ToolFailure {
    ToolFailure::new(
        ToolErrorCode::Unsupported,
        format!("this change to the Word document was not made: {why}"),
        "Change one paragraph or table cell at a time, or load the `docx` skill if there is one.",
    )
}

/// `<w:t>` with new text. Without `xml:space` Word drops spaces at its ends.
fn text_element(tag: &str, text: &str) -> String {
    let tag = if tag.contains("xml:space") {
        tag.to_string()
    } else {
        format!("{} xml:space=\"preserve\">", tag.trim_end_matches('>'))
    };
    format!("{tag}{}", escape(text))
}

/// The change as edits of the XML, when it stays inside one line's text.
fn inside_line(xml: &str, layout: &Layout, change: &Change) -> Option<Vec<(Range<usize>, String)>> {
    let Range { start, end } = change.range.clone();
    if change.new.contains(['\n', '\t']) {
        return None;
    }
    let touched: Vec<&Piece> = if start == end {
        // Between two pieces the new words go to the one before.
        let holds = |piece: &&Piece| piece.shown.start <= start && start <= piece.shown.end;
        layout.pieces.iter().find(holds).into_iter().collect()
    } else {
        layout
            .pieces
            .iter()
            .filter(|piece| piece.shown.start < end && start < piece.shown.end)
            .collect()
    };
    let covered: usize = touched
        .iter()
        .map(|piece| piece.shown.end.min(end) - piece.shown.start.max(start))
        .sum();
    // Otherwise a tab, a line break or a heading's mark would have to change.
    if touched.is_empty() || covered != end - start {
        return None;
    }
    Some(
        touched
            .iter()
            .enumerate()
            .map(|(index, piece)| {
                let (from, to) = (piece.shown.start.max(start), piece.shown.end.min(end));
                let text = format!(
                    "{}{}{}",
                    &layout.text[piece.shown.start..from],
                    if index == 0 { change.new.as_str() } else { "" },
                    &layout.text[to..piece.shown.end]
                );
                (
                    piece.tag.start..piece.inner.end,
                    text_element(&xml[piece.tag.clone()], &text),
                )
            })
            .collect(),
    )
}

/// A line's mark (`## `, `- ` or none) and its words.
fn marked(line: &str) -> (&str, &str) {
    let level = line.len() - line.trim_start_matches('#').len();
    let length = if (1..=6).contains(&level) && line[level..].starts_with(' ') {
        level + 1
    } else if line.starts_with("- ") {
        2
    } else {
        0
    };
    line.split_at(length)
}

/// The first `<name …>…</name>` or `<name …/>` in `xml`.
fn element<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let start = xml.match_indices(&format!("<{name}")).find(|(at, found)| {
        xml[at + found.len()..].starts_with(['>', ' ', '/', '\n', '\r', '\t'])
    })?;
    let rest = &xml[start.0..];
    let head = rest.find('>')? + 1;
    if rest[..head].ends_with("/>") {
        return Some(&rest[..head]);
    }
    let close = format!("</{name}>");
    Some(&rest[..rest.find(&close)? + close.len()])
}

/// A new paragraph with the style of another and the look of its first words.
fn made_like(like: &str, words: &str) -> String {
    let style = element(like, "w:pPr").unwrap_or_default();
    let body = &like[like.find(style).unwrap_or(0) + style.len()..];
    let look = body
        .find("<w:t>")
        .into_iter()
        .chain(body.find("<w:t "))
        .min()
        .and_then(|text| {
            let run = body[..text]
                .rfind("<w:r>")
                .into_iter()
                .chain(body[..text].rfind("<w:r "));
            element(&body[run.max()?..text], "w:rPr")
        })
        .unwrap_or_default();
    format!(
        "<w:p>{style}<w:r>{look}<w:t xml:space=\"preserve\">{}</w:t></w:r></w:p>",
        escape(words)
    )
}

/// The change as edits of whole paragraphs.
fn whole_lines(
    xml: &str,
    layout: &Layout,
    updated: &str,
) -> Result<Vec<(Range<usize>, String)>, ToolFailure> {
    let old: Vec<&str> = layout.text.lines().collect();
    let new: Vec<&str> = updated.lines().collect();
    let first = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let last = old[first..]
        .iter()
        .rev()
        .zip(new[first..].iter().rev())
        .take_while(|(a, b)| a == b)
        .count();
    // Models put empty lines between paragraphs, as in Markdown. They count
    // only in a document that is written that way itself.
    let spaced = old.iter().any(|line| line.is_empty());
    let new: Vec<&str> = new[first..new.len() - last]
        .iter()
        .copied()
        .filter(|line| spaced || !line.trim().is_empty())
        .collect();
    let mut at = 0;
    let starts: Vec<usize> = layout
        .text
        .split_inclusive('\n')
        .map(|line| {
            at += line.len();
            at - line.len()
        })
        .collect();
    let on_line = |line: usize| {
        let start = *starts.get(line)?;
        layout
            .paragraphs
            .iter()
            .position(|paragraph| paragraph.whole && paragraph.shown.start == start)
    };
    let gone: Vec<usize> = (first..old.len() - last)
        .map(on_line)
        .collect::<Option<_>>()
        .ok_or_else(|| refused("it reaches into a table, a line break or a picture"))?;
    let near = gone
        .first()
        .copied()
        .or_else(|| first.checked_sub(1).and_then(on_line))
        .or_else(|| on_line(first));
    let Some(near) = near else {
        return Err(refused("there is no paragraph next to it to go by"));
    };
    let mut edits: Vec<(Range<usize>, String)> = Vec::new();
    let mut added = String::new();
    for (index, line) in new.iter().enumerate() {
        let (mark, words) = marked(line);
        if words.contains('\t') {
            return Err(refused("a new paragraph cannot hold a tab"));
        }
        let own = gone.get(index).map(|&own| &layout.paragraphs[own]);
        if let Some(own) = own
            && own.mark == mark
        {
            // Its own words change; what stays of them keeps its look.
            let shown = &layout.text[own.shown.clone()];
            if shown != *line {
                let change = narrow(shown, line, own.shown.start);
                match inside_line(xml, layout, &change) {
                    Some(parts) => edits.extend(parts),
                    None => edits.push((own.xml.clone(), made_like(&xml[own.xml.clone()], words))),
                }
            }
            continue;
        }
        // The nearest paragraph of the same kind, looking back first.
        let same = |paragraph: &&Paragraph| {
            paragraph.whole && paragraph.mark == mark && !paragraph.shown.is_empty()
        };
        let like = layout.paragraphs[..=near]
            .iter()
            .rev()
            .find(same)
            .or_else(|| layout.paragraphs[near..].iter().find(same));
        let made = match (like, mark.trim_end()) {
            (Some(like), _) => made_like(&xml[like.xml.clone()], words),
            (None, "") => made_like("", words),
            (None, "-") => return Err(refused("the document has no list to take the look from")),
            (None, heading) => made_like(
                &format!(
                    "<w:pPr><w:pStyle w:val=\"Heading{}\"/></w:pPr>",
                    heading.len()
                ),
                words,
            ),
        };
        match own {
            Some(own) => edits.push((own.xml.clone(), made)),
            None => added.push_str(&made),
        }
    }
    for own in gone.iter().skip(new.len()) {
        edits.push((layout.paragraphs[*own].xml.clone(), String::new()));
    }
    if !added.is_empty() {
        let place = &layout.paragraphs[gone.last().copied().unwrap_or(near)];
        // In front of the first line there is nothing to stand behind.
        let at = if gone.is_empty() && first == 0 {
            place.xml.start
        } else {
            place.xml.end
        };
        edits.push((at..at, added));
    }
    Ok(edits)
}

/// Applies one edit to the bytes of a `.docx`.
pub fn edit(bytes: &[u8], old: &str, new: &str, all: bool) -> Result<Edited, ToolFailure> {
    let broken = |reason: String| {
        ToolFailure::new(
            ToolErrorCode::Unsupported,
            format!("could not change the Word document: {reason}"),
            "The file may be damaged or have a password. Tell the user.",
        )
    };
    let mut archive =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|error| broken(error.to_string()))?;
    let xml = crate::document::part(&mut archive, DOCUMENT).map_err(broken)?;
    let before = layout(&xml).map_err(broken)?;
    let (updated, strategy, first_line, replacements) = replace_text(&before.text, old, new, all)?;
    let mut edits = Vec::new();
    for change in changes(&before.text, &updated) {
        if let Some(parts) = inside_line(&xml, &before, &change) {
            edits.extend(parts);
        } else {
            edits = whole_lines(&xml, &before, &updated)?;
            break;
        }
    }
    edits.sort_by_key(|(range, _)| (range.start, range.end));
    if edits.windows(2).any(|pair| pair[1].0.start < pair[0].0.end) {
        // Two changes in one piece of text, from `replace_all` on one line.
        return Err(refused("two changes meet in the same words"));
    }
    let mut changed = xml.clone();
    for (range, text) in edits.iter().rev() {
        changed.replace_range(range.clone(), text);
    }
    if changed == xml {
        return Err(ToolFailure::invalid(
            "the edit produced no change",
            "Check old_string and new_string.",
        ));
    }
    let text = layout(&changed).map_err(broken)?.text;
    let bytes = repack(&mut archive, &changed).map_err(broken)?;
    Ok(Edited {
        bytes,
        text,
        strategy,
        first_line,
        replacements,
    })
}

/// The archive with a new document part; everything else is copied as it is.
fn repack(archive: &mut zip::ZipArchive<Cursor<&[u8]>>, document: &str) -> Result<Vec<u8>, String> {
    use std::io::Write;
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..archive.len() {
        let file = archive
            .by_index_raw(index)
            .map_err(|error| error.to_string())?;
        if file.name().is_ok_and(|name| name == DOCUMENT) {
            drop(file);
            writer
                .start_file(DOCUMENT, zip::write::SimpleFileOptions::default())
                .map_err(|error| error.to_string())?;
            writer
                .write_all(document.as_bytes())
                .map_err(|error| error.to_string())?;
        } else {
            writer
                .raw_copy_file(file)
                .map_err(|error| error.to_string())?;
        }
    }
    Ok(writer
        .finish()
        .map_err(|error| error.to_string())?
        .into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const HEAD: &str =
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>1. Fee</w:t></w:r></w:p>"#;
    const FEE: &str = r#"<w:p><w:r><w:t xml:space="preserve">The client </w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t>pays [F</w:t></w:r><w:r><w:t>EE] &amp; tax.</w:t></w:r></w:p>"#;
    const LIST: &str =
        r#"<w:p><w:pPr><w:numPr/></w:pPr><w:r><w:rPr><w:i/></w:rPr><w:t>one</w:t></w:r></w:p>"#;
    const TABLE: &str = r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>a</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>b</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;

    fn docx(body: &str) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, text) in [
            ("[Content_Types].xml", "<Types/>".to_string()),
            (
                DOCUMENT,
                format!("<w:document><w:body>{body}<w:sectPr/></w:body></w:document>"),
            ),
            ("word/styles.xml", "<w:styles/>".to_string()),
        ] {
            writer
                .start_file(name, zip::write::SimpleFileOptions::default())
                .expect("part");
            writer.write_all(text.as_bytes()).expect("write");
        }
        writer.finish().expect("finish").into_inner()
    }

    fn body(bytes: &[u8]) -> String {
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).expect("a zip file");
        assert_eq!(archive.len(), 3);
        crate::document::part(&mut archive, DOCUMENT).expect("document")
    }

    fn run(content: &str, old: &str, new: &str) -> (String, String) {
        let done =
            edit(&docx(content), old, new, false).unwrap_or_else(|f| panic!("{}", f.render()));
        // What the edit reports is what `read` shows.
        let shown = crate::document::text_of(std::path::Path::new("a.docx"), &done.bytes)
            .expect("known")
            .unwrap_or_else(|f| panic!("{}", f.render()));
        assert_eq!(shown, done.text);
        (done.text, body(&done.bytes))
    }

    #[test]
    fn words_split_over_runs_change_and_keep_their_look() {
        let (text, xml) = run(&format!("{HEAD}{FEE}{TABLE}"), "[FEE]", "5 < 6 euros");
        assert_eq!(text, "# 1. Fee\nThe client pays 5 < 6 euros & tax.\na\tb\n");
        assert!(
            xml.contains(r#"<w:b/></w:rPr><w:t xml:space="preserve">pays 5 &lt; 6 euros</w:t>"#),
            "{xml}"
        );
        assert!(xml.contains(HEAD) && xml.contains(TABLE));
    }

    #[test]
    fn new_lines_become_paragraphs_like_their_kind() {
        let content = format!("{HEAD}{FEE}{LIST}");
        let (text, xml) = run(
            &content,
            "- one",
            "- one\n- two\n\n# 2. Winter\n\nNo work in frost.",
        );
        assert_eq!(
            text,
            "# 1. Fee\nThe client pays [FEE] & tax.\n- one\n- two\n# 2. Winter\nNo work in frost.\n"
        );
        assert!(xml.contains(FEE) && xml.contains(LIST));
        assert!(xml.contains(r#"<w:rPr><w:i/></w:rPr><w:t xml:space="preserve">two</w:t>"#));
        assert!(xml.contains(
            r#"<w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t xml:space="preserve">2. Winter"#
        ));
    }

    #[test]
    fn a_paragraph_changes_and_others_follow_in_one_edit() {
        let (text, _) = run(
            &format!("{HEAD}{FEE}"),
            "# 1. Fee\nThe client pays [FEE] & tax.",
            "# 1. Fee\nThe client pays 9 & tax.\n# 2. End\nThirty days.",
        );
        assert_eq!(
            text,
            "# 1. Fee\nThe client pays 9 & tax.\n# 2. End\nThirty days.\n"
        );
    }

    #[test]
    fn a_line_goes_and_a_line_comes_first() {
        let content = format!("{HEAD}{FEE}{LIST}");
        let (text, _) = run(&content, "The client pays [FEE] & tax.\n", "");
        assert_eq!(text, "# 1. Fee\n- one\n");
        let (text, _) = run(&content, "# 1. Fee\n", "Draft\n# 1. Fee\n");
        assert!(text.starts_with("Draft\n# 1. Fee\n"), "{text}");
    }

    #[test]
    fn a_table_cell_changes_and_its_shape_does_not() {
        let (text, _) = run(&format!("{FEE}{TABLE}"), "a\tb", "a\tbig");
        assert!(text.ends_with("a\tbig\n"), "{text}");
        let failure = edit(&docx(TABLE), "a\tb", "a\tb\tc", false).expect_err("a new cell");
        assert!(failure.render().contains("not made"));
    }

    #[test]
    fn every_place_changes_with_replace_all() {
        let done = edit(&docx(&format!("{FEE}{FEE}")), "[FEE]", "9", true).expect("edit");
        assert_eq!(done.replacements, 2);
        assert_eq!(done.text.matches("pays 9").count(), 2);
    }

    #[test]
    fn words_that_are_not_there_change_nothing() {
        assert!(edit(&docx(FEE), "nowhere to be found", "x", false).is_err());
    }
}
