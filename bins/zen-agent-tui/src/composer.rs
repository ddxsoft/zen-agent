use std::collections::VecDeque;

pub const DEFAULT_HISTORY_CAPACITY: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposerState {
    pub lines: Vec<String>,
    pub cursor_line: usize,
    pub cursor_col: usize,
    history: VecDeque<String>,
    history_capacity: usize,
    history_index: Option<usize>,
    draft_before_history: Option<Vec<String>>,
}

impl ComposerState {
    pub fn new() -> Self {
        Self {
            lines: vec![String::new()],
            cursor_line: 0,
            cursor_col: 0,
            history: VecDeque::new(),
            history_capacity: DEFAULT_HISTORY_CAPACITY,
            history_index: None,
            draft_before_history: None,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.lines.iter().all(|line| line.is_empty())
    }

    pub fn display_text(&self) -> String {
        self.lines.join("\n")
    }

    pub fn history_len(&self) -> usize {
        self.history.len()
    }

    pub fn insert_char(&mut self, ch: char) {
        self.exit_history_browse_keeping_buffer();
        let line = &mut self.lines[self.cursor_line];
        line.insert(self.cursor_col, ch);
        self.cursor_col += ch.len_utf8();
    }

    pub fn insert_str(&mut self, text: &str) {
        for ch in text.chars() {
            if ch == '\n' {
                self.insert_newline();
            } else if ch != '\r' {
                self.insert_char(ch);
            }
        }
    }

    pub fn insert_newline(&mut self) {
        self.exit_history_browse_keeping_buffer();
        let line = &mut self.lines[self.cursor_line];
        let rest = line.split_off(self.cursor_col);
        self.lines.insert(self.cursor_line + 1, rest);
        self.cursor_line += 1;
        self.cursor_col = 0;
    }

    pub fn backspace(&mut self) {
        self.exit_history_browse_keeping_buffer();
        if self.cursor_col > 0 {
            let line = &mut self.lines[self.cursor_line];
            let prev = line
                .char_indices()
                .rev()
                .find(|(idx, _)| *idx < self.cursor_col)
                .map(|(idx, ch)| (idx, ch.len_utf8()));
            if let Some((idx, len)) = prev {
                line.replace_range(idx..idx + len, "");
                self.cursor_col = idx;
            }
            return;
        }
        if self.cursor_line == 0 {
            return;
        }
        let current = self.lines.remove(self.cursor_line);
        self.cursor_line -= 1;
        self.cursor_col = self.lines[self.cursor_line].len();
        self.lines[self.cursor_line].push_str(&current);
    }

    pub fn clear(&mut self) {
        self.lines = vec![String::new()];
        self.cursor_line = 0;
        self.cursor_col = 0;
        self.history_index = None;
        self.draft_before_history = None;
    }

    pub fn history_prev(&mut self) {
        if self.history.is_empty() {
            return;
        }
        match self.history_index {
            None => {
                self.draft_before_history = Some(self.lines.clone());
                let idx = self.history.len() - 1;
                self.history_index = Some(idx);
                self.load_history_entry(idx);
            }
            Some(0) => {}
            Some(idx) => {
                let next = idx - 1;
                self.history_index = Some(next);
                self.load_history_entry(next);
            }
        }
    }

    pub fn history_next(&mut self) {
        let Some(idx) = self.history_index else {
            return;
        };
        if idx + 1 < self.history.len() {
            let next = idx + 1;
            self.history_index = Some(next);
            self.load_history_entry(next);
            return;
        }
        self.history_index = None;
        self.lines = self
            .draft_before_history
            .take()
            .unwrap_or_else(|| vec![String::new()]);
        self.cursor_line = self.lines.len().saturating_sub(1);
        self.cursor_col = self.lines[self.cursor_line].len();
    }

    pub fn take_submit_text(&mut self) -> Option<String> {
        let raw = self.display_text();
        let trimmed = trim_blank_lines(&raw);
        if trimmed.is_empty() {
            return None;
        }
        self.push_history(trimmed.clone());
        self.clear();
        Some(trimmed)
    }

    fn push_history(&mut self, text: String) {
        if self.history.back() == Some(&text) {
            return;
        }
        self.history.push_back(text);
        while self.history.len() > self.history_capacity {
            self.history.pop_front();
        }
    }

    fn load_history_entry(&mut self, idx: usize) {
        let text = self.history[idx].clone();
        self.lines = if text.is_empty() {
            vec![String::new()]
        } else {
            text.split('\n').map(str::to_owned).collect()
        };
        self.cursor_line = self.lines.len().saturating_sub(1);
        self.cursor_col = self.lines[self.cursor_line].len();
    }

    fn exit_history_browse_keeping_buffer(&mut self) {
        self.history_index = None;
        self.draft_before_history = None;
    }
}

fn trim_blank_lines(text: &str) -> String {
    trim_blank_lines_for_preview(text)
}

pub(crate) fn trim_blank_lines_for_preview(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut start = 0;
    let mut end = lines.len();
    while start < end && lines[start].trim().is_empty() {
        start += 1;
    }
    while end > start && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    lines[start..end].join("\n")
}

impl Default for ComposerState {
    fn default() -> Self {
        Self::new()
    }
}
