//! The prompt editor: a multi-line buffer with a cursor and a history.

/// The text being typed, the cursor (a byte offset on a char boundary) and
/// the prompts sent before.
#[derive(Debug, Default)]
pub struct Editor {
    text: String,
    cursor: usize,
    history: Vec<String>,
    /// While browsing history: the entry shown, and what was typed before.
    browsing: Option<(usize, String)>,
}

impl Editor {
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    /// Starts the history with entries from earlier sessions, oldest first.
    pub fn set_history(&mut self, history: Vec<String>) {
        self.history = history;
        self.browsing = None;
    }

    pub fn history(&self) -> &[String] {
        &self.history
    }

    /// Whether the cursor is after all of the text.
    pub fn at_end(&self) -> bool {
        self.cursor == self.text.len()
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.cursor = 0;
        self.browsing = None;
    }

    /// Replaces the text and puts the cursor at its end.
    pub fn set(&mut self, text: &str) {
        self.text = text.to_string();
        self.cursor = self.text.len();
    }

    /// Takes the text and remembers it in the history.
    pub fn take(&mut self) -> String {
        let text = std::mem::take(&mut self.text);
        self.cursor = 0;
        self.browsing = None;
        if !text.trim().is_empty() && self.history.last() != Some(&text) {
            self.history.push(text.clone());
        }
        text
    }

    pub fn insert(&mut self, c: char) {
        self.text.insert(self.cursor, c);
        self.cursor += c.len_utf8();
    }

    pub fn insert_str(&mut self, s: &str) {
        // Pasted Windows line ends become plain newlines.
        let s = s.replace("\r\n", "\n").replace('\r', "\n");
        self.text.insert_str(self.cursor, &s);
        self.cursor += s.len();
    }

    pub fn backspace(&mut self) {
        if let Some(c) = self.text[..self.cursor].chars().next_back() {
            self.cursor -= c.len_utf8();
            self.text.remove(self.cursor);
        }
    }

    pub fn delete(&mut self) {
        if self.cursor < self.text.len() {
            self.text.remove(self.cursor);
        }
    }

    pub fn left(&mut self) {
        if let Some(c) = self.text[..self.cursor].chars().next_back() {
            self.cursor -= c.len_utf8();
        }
    }

    pub fn right(&mut self) {
        if let Some(c) = self.text[self.cursor..].chars().next() {
            self.cursor += c.len_utf8();
        }
    }

    fn line_start(&self) -> usize {
        self.text[..self.cursor].rfind('\n').map_or(0, |i| i + 1)
    }

    fn line_end(&self) -> usize {
        self.text[self.cursor..]
            .find('\n')
            .map_or(self.text.len(), |i| self.cursor + i)
    }

    pub fn home(&mut self) {
        self.cursor = self.line_start();
    }

    pub fn end(&mut self) {
        self.cursor = self.line_end();
    }

    /// Ctrl+U: deletes from the start of the line to the cursor.
    pub fn kill_to_line_start(&mut self) {
        let start = self.line_start();
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    /// Ctrl+W: deletes the word before the cursor, and the spaces after it.
    pub fn delete_word_back(&mut self) {
        let before = &self.text[..self.cursor];
        let trimmed = before.trim_end_matches([' ', '\t']);
        let start = trimmed.rfind(|c: char| c.is_whitespace()).map_or(0, |i| {
            i + trimmed[i..].chars().next().map_or(1, char::len_utf8)
        });
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    /// The cursor's row and column (in chars) within the text's lines.
    pub fn cursor_position(&self) -> (usize, usize) {
        let before = &self.text[..self.cursor];
        let row = before.matches('\n').count();
        let col = before[self.line_start()..].chars().count();
        (row, col)
    }

    /// Up: a row up, or on the first row the previous history entry.
    pub fn up(&mut self) {
        let (row, col) = self.cursor_position();
        if row > 0 {
            self.move_to_row(row - 1, col);
            return;
        }
        let next = match &self.browsing {
            Some((index, _)) if *index > 0 => index - 1,
            Some(_) => return,
            None if self.history.is_empty() => return,
            None => self.history.len() - 1,
        };
        let draft = match self.browsing.take() {
            Some((_, draft)) => draft,
            None => self.text.clone(),
        };
        self.set(&self.history[next].clone());
        self.browsing = Some((next, draft));
    }

    /// Down: a row down, or on the last row the next history entry (and
    /// then back to what was being typed).
    pub fn down(&mut self) {
        let (row, col) = self.cursor_position();
        if row + 1 < self.text.split('\n').count() {
            self.move_to_row(row + 1, col);
            return;
        }
        let Some((index, draft)) = self.browsing.take() else {
            return;
        };
        if index + 1 < self.history.len() {
            self.set(&self.history[index + 1].clone());
            self.browsing = Some((index + 1, draft));
        } else {
            self.set(&draft);
        }
    }

    fn move_to_row(&mut self, row: usize, col: usize) {
        let mut offset = 0;
        for (index, line) in self.text.split('\n').enumerate() {
            if index == row {
                let within = line.char_indices().nth(col).map_or(line.len(), |(i, _)| i);
                self.cursor = offset + within;
                return;
            }
            offset += line.len() + 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editing_moves_the_cursor_by_characters() {
        let mut editor = Editor::default();
        for c in "héllo wörld".chars() {
            editor.insert(c);
        }
        editor.left();
        editor.backspace();
        assert_eq!(editor.text(), "héllo wörd");
        editor.delete_word_back();
        assert_eq!(editor.text(), "héllo d");
        editor.home();
        editor.delete();
        editor.end();
        editor.insert('!');
        assert_eq!(editor.text(), "éllo d!");
        editor.kill_to_line_start();
        assert!(editor.is_empty());
    }

    #[test]
    fn up_and_down_move_between_rows_then_through_history() {
        let mut editor = Editor::default();
        editor.insert_str("first");
        assert_eq!(editor.take(), "first");
        editor.insert_str("second\r\nline");
        assert_eq!(editor.take(), "second\nline");
        editor.insert_str("draft");
        editor.up();
        assert_eq!(editor.text(), "second\nline");
        assert_eq!(editor.cursor_position(), (1, 4));
        editor.up();
        assert_eq!(editor.cursor_position(), (0, 4));
        editor.up();
        assert_eq!(editor.text(), "first");
        editor.down();
        assert_eq!(editor.text(), "second\nline");
        editor.down();
        editor.down();
        assert_eq!(editor.text(), "draft");
    }
}
