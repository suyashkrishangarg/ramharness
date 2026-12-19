//! Lightweight Markdown renderer for assistant messages in `ramharness-desktop`.
//!
//! Renders fenced code blocks (with language tag & Copy button), headings,
//! bullet items, and inline `code` / **bold** spans without pulling a heavy
//! HTML or Chromium renderer.

use eframe::egui;
use eframe::egui::Align;
use eframe::egui::CornerRadius;
use eframe::egui::Frame;
use eframe::egui::Layout;
use eframe::egui::Margin;
use eframe::egui::RichText;
use eframe::egui::Stroke;
use eframe::egui::TextFormat;
use eframe::egui::text::LayoutJob;

use crate::theme::Palette;

#[derive(Debug, PartialEq, Eq)]
enum Block<'a> {
    Code { lang: &'a str, body: String },
    Heading { level: usize, text: &'a str },
    Bullet { text: &'a str },
    Paragraph(String),
}

fn parse_blocks(input: &str) -> Vec<Block<'_>> {
    let mut blocks = Vec::new();
    let mut lines = input.lines().peekable();
    let mut para: Vec<&str> = Vec::new();

    let flush_para = |para: &mut Vec<&str>, blocks: &mut Vec<Block<'_>>| {
        if !para.is_empty() {
            blocks.push(Block::Paragraph(para.join("\n")));
            para.clear();
        }
    };

    while let Some(line) = lines.next() {
        let trimmed = line.trim_start();
        if let Some(rest) = trimmed.strip_prefix("```") {
            flush_para(&mut para, &mut blocks);
            let lang = rest.trim();
            let mut body = Vec::new();
            for code_line in lines.by_ref() {
                if code_line.trim_start().starts_with("```") {
                    break;
                }
                body.push(code_line);
            }
            blocks.push(Block::Code {
                lang,
                body: body.join("\n"),
            });
            continue;
        }
        if trimmed.is_empty() {
            flush_para(&mut para, &mut blocks);
            continue;
        }
        if trimmed.starts_with('#') {
            let level = trimmed.bytes().take_while(|b| *b == b'#').count();
            if level <= 4 && trimmed.as_bytes().get(level) == Some(&b' ') {
                flush_para(&mut para, &mut blocks);
                blocks.push(Block::Heading {
                    level,
                    text: trimmed[level + 1..].trim(),
                });
                continue;
            }
        }
        if let Some(rest) = trimmed
            .strip_prefix("- ")
            .or_else(|| trimmed.strip_prefix("* "))
            .or_else(|| trimmed.strip_prefix("+ "))
        {
            flush_para(&mut para, &mut blocks);
            blocks.push(Block::Bullet { text: rest });
            continue;
        }
        para.push(line);
    }
    flush_para(&mut para, &mut blocks);
    blocks
}

fn inline_job(text: &str, p: Palette, size: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    let normal = TextFormat {
        font_id: egui::FontId::proportional(size),
        color: p.text,
        ..Default::default()
    };
    let bold = TextFormat {
        font_id: egui::FontId::proportional(size),
        color: p.text,
        ..Default::default()
    };
    let code = TextFormat {
        font_id: egui::FontId::monospace((size - 1.0).max(10.0)),
        color: p.code_text,
        background: p.code_bg,
        ..Default::default()
    };

    let mut rest = text;
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('`')
            && let Some(end) = after.find('`')
        {
            job.append(&after[..end], 0.0, code.clone());
            rest = &after[end + 1..];
            continue;
        }
        if let Some(after) = rest.strip_prefix("**")
            && let Some(end) = after.find("**")
            && end > 0
        {
            job.append(&after[..end], 0.0, bold.clone());
            rest = &after[end + 2..];
            continue;
        }
        let next = rest
            .char_indices()
            .skip(1)
            .find(|(_, c)| *c == '`' || *c == '*')
            .map_or(rest.len(), |(i, _)| i);
        job.append(&rest[..next], 0.0, normal.clone());
        rest = &rest[next..];
    }
    job
}

/// Renders an assistant message with Markdown formatting and Copy buttons on code blocks.
pub fn render_markdown(ui: &mut egui::Ui, p: Palette, text: &str) {
    for block in parse_blocks(text) {
        match block {
            Block::Code { lang, body } => {
                Frame::new()
                    .fill(p.code_bg)
                    .stroke(Stroke::new(1.0, p.border))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Margin::symmetric(12, 8))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            let label = if lang.is_empty() { "code" } else { lang };
                            ui.label(RichText::new(label).size(11.0).color(p.muted));
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui.small_button("Copy").clicked() {
                                    ui.ctx().copy_text(body.clone());
                                }
                            });
                        });
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(&body)
                                .monospace()
                                .size(12.5)
                                .color(p.code_text),
                        );
                    });
                ui.add_space(6.0);
            }
            Block::Heading { level, text } => {
                let size = match level {
                    1 => 20.0,
                    2 => 17.5,
                    3 => 15.5,
                    _ => 14.5,
                };
                ui.label(RichText::new(text).size(size).strong().color(p.text));
                ui.add_space(3.0);
            }
            Block::Bullet { text } => {
                ui.horizontal_top(|ui| {
                    ui.label(RichText::new("•").size(14.0).color(p.accent));
                    ui.label(inline_job(text, p, 14.0));
                });
            }
            Block::Paragraph(text) => {
                ui.label(inline_job(&text, p, 14.0));
                ui.add_space(4.0);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headings_bullets_code_fences_and_paragraphs() {
        let src = "# Title\n\nHello **world**.\n\n- one\n- two\n\n```rust\nfn main() {}\n```";
        let blocks = parse_blocks(src);
        assert_eq!(blocks.len(), 5);
        assert_eq!(
            blocks[0],
            Block::Heading {
                level: 1,
                text: "Title"
            }
        );
        assert_eq!(
            blocks[4],
            Block::Code {
                lang: "rust",
                body: "fn main() {}".to_string()
            }
        );
    }
}
