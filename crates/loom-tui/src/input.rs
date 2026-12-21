//! Prompt editing and workspace file mentions: the input buffer, the
//! `@path` completion index, and expansion of mentioned files into attachments.

use std::path::Path;

/// Most prompts kept in the recall history.
const HISTORY_LIMIT: usize = 500;

#[derive(Debug, Default)]
pub(crate) struct PromptEditor {
    pub(crate) text: String,
    pub(crate) cursor: usize,
    /// Submitted prompts, oldest first, for Up/Down recall.
    pub(crate) history: Vec<String>,
    /// Entry shown while walking the history; `None` while editing a draft.
    pub(crate) history_pos: Option<usize>,
    /// The unsent text that was in the box when the walk started.
    pub(crate) draft: String,
    /// File that new prompts are appended to (unset in tests).
    pub(crate) persist: Option<std::path::PathBuf>,
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

impl PromptEditor {
    pub(crate) fn insert(&mut self, c: char) {
        self.text.insert(self.cursor, c);
        self.cursor += c.len_utf8();
    }

    pub(crate) fn insert_paste(&mut self, text: &str) {
        let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
        let pasted: String = normalized
            .chars()
            .filter(|ch| !ch.is_control() || *ch == '\n')
            .collect();
        self.text.insert_str(self.cursor, &pasted);
        self.cursor += pasted.len();
    }

    pub(crate) fn backspace(&mut self) {
        if self.cursor == 0 {
            return;
        }
        let previous = self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(index, _)| index);
        self.text.drain(previous..self.cursor);
        self.cursor = previous;
    }

    pub(crate) fn delete(&mut self) {
        if let Some(c) = self.text[self.cursor..].chars().next() {
            self.text.drain(self.cursor..self.cursor + c.len_utf8());
        }
    }

    pub(crate) fn left(&mut self) {
        self.cursor = self.text[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(index, _)| index);
    }

    pub(crate) fn right(&mut self) {
        if let Some(c) = self.text[self.cursor..].chars().next() {
            self.cursor += c.len_utf8();
        }
    }

    pub(crate) fn line_home(&mut self) {
        self.cursor -= self.text[..self.cursor]
            .rfind('\n')
            .map_or(self.cursor, |index| self.cursor - index - 1);
    }

    pub(crate) fn line_end(&mut self) {
        self.cursor += self.text[self.cursor..]
            .find('\n')
            .unwrap_or(self.text.len() - self.cursor);
    }

    /// Start of the word before the cursor: skips separators, then the word.
    fn word_start(&self) -> usize {
        let mut index = self.cursor;
        let mut chars = self.text[..self.cursor].char_indices().rev().peekable();
        while let Some((at, ch)) = chars.peek().copied() {
            if is_word_char(ch) {
                break;
            }
            index = at;
            chars.next();
        }
        for (at, ch) in chars {
            if !is_word_char(ch) {
                break;
            }
            index = at;
        }
        index
    }

    /// End of the word after the cursor: skips separators, then the word.
    fn word_end(&self) -> usize {
        let mut index = self.cursor;
        let mut chars = self.text[self.cursor..].char_indices().peekable();
        while let Some((at, ch)) = chars.peek().copied() {
            if is_word_char(ch) {
                break;
            }
            index = self.cursor + at + ch.len_utf8();
            chars.next();
        }
        for (at, ch) in chars {
            if !is_word_char(ch) {
                break;
            }
            index = self.cursor + at + ch.len_utf8();
        }
        index
    }

    pub(crate) fn word_left(&mut self) {
        self.cursor = self.word_start();
    }

    pub(crate) fn word_right(&mut self) {
        self.cursor = self.word_end();
    }

    /// Ctrl-W / Alt-Backspace: delete back to the start of the word.
    pub(crate) fn delete_word_back(&mut self) {
        let start = self.word_start();
        self.text.drain(start..self.cursor);
        self.cursor = start;
    }

    /// Alt-D: delete forward to the end of the word.
    pub(crate) fn delete_word_forward(&mut self) {
        let end = self.word_end();
        self.text.drain(self.cursor..end);
    }

    /// Ctrl-U: delete from the start of the line to the cursor.
    pub(crate) fn kill_line_start(&mut self) {
        let start = self.text[..self.cursor].rfind('\n').map_or(0, |at| at + 1);
        self.text.drain(start..self.cursor);
        self.cursor = start;
    }

    /// Ctrl-K: delete from the cursor to the end of the line (or the newline
    /// itself when the cursor is already at the end of a line).
    pub(crate) fn kill_line_end(&mut self) {
        let rest = &self.text[self.cursor..];
        let end = match rest.find('\n') {
            Some(0) => self.cursor + 1,
            Some(at) => self.cursor + at,
            None => self.text.len(),
        };
        self.text.drain(self.cursor..end);
    }

    /// Column (in characters) of the cursor within its line.
    fn column(&self) -> usize {
        let start = self.text[..self.cursor].rfind('\n').map_or(0, |at| at + 1);
        self.text[start..self.cursor].chars().count()
    }

    /// Byte index of `column` characters into the line starting at `start`.
    fn offset_in_line(&self, start: usize, column: usize) -> usize {
        let line = self.text[start..].split('\n').next().unwrap_or("");
        start
            + line
                .char_indices()
                .nth(column)
                .map_or(line.len(), |(at, _)| at)
    }

    /// Moves the cursor up one line, keeping its column. `false` when it is
    /// already on the first line.
    pub(crate) fn line_up(&mut self) -> bool {
        let Some(newline) = self.text[..self.cursor].rfind('\n') else {
            return false;
        };
        let column = self.column();
        let previous = self.text[..newline].rfind('\n').map_or(0, |at| at + 1);
        self.cursor = self.offset_in_line(previous, column);
        true
    }

    /// Moves the cursor down one line, keeping its column. `false` when it is
    /// already on the last line.
    pub(crate) fn line_down(&mut self) -> bool {
        let Some(newline) = self.text[self.cursor..].find('\n') else {
            return false;
        };
        let column = self.column();
        self.cursor = self.offset_in_line(self.cursor + newline + 1, column);
        true
    }

    /// History that survives restarts, loaded from `path` (one JSON string
    /// per line). Unreadable or malformed lines are skipped.
    pub(crate) fn with_persistent_history(path: &Path) -> Self {
        let mut history: Vec<String> = std::fs::read_to_string(path)
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str::<String>(line).ok())
            .collect();
        let excess = history.len().saturating_sub(HISTORY_LIMIT);
        history.drain(..excess);
        Self {
            history,
            persist: Some(path.to_path_buf()),
            ..Self::default()
        }
    }

    /// Records a submitted prompt (skipping blanks and immediate repeats) and
    /// ends any history walk.
    pub(crate) fn remember(&mut self, prompt: &str) {
        self.history_pos = None;
        self.draft.clear();
        if prompt.trim().is_empty() || self.history.last().is_some_and(|last| last == prompt) {
            return;
        }
        self.history.push(prompt.to_owned());
        if self.history.len() > HISTORY_LIMIT {
            self.history.remove(0);
        }
        if let Some(path) = &self.persist
            && let Ok(line) = serde_json::to_string(prompt)
            && let Ok(mut file) = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(path)
        {
            use std::io::Write;
            let _ = writeln!(file, "{line}");
        }
    }

    /// Seeds an empty history from a prompt the session already holds
    /// (a resumed session's last task).
    pub(crate) fn seed_history(&mut self, prompt: &str) {
        if self.history.is_empty() && !prompt.trim().is_empty() {
            self.history.push(prompt.to_owned());
        }
    }

    pub(crate) fn history_prev(&mut self) {
        if self.history.is_empty() {
            return;
        }
        let next = match self.history_pos {
            None => {
                self.draft = std::mem::take(&mut self.text);
                self.history.len() - 1
            }
            Some(position) => position.saturating_sub(1),
        };
        self.show_history(next);
    }

    pub(crate) fn history_next(&mut self) {
        let Some(position) = self.history_pos else {
            return;
        };
        if position + 1 < self.history.len() {
            self.show_history(position + 1);
        } else {
            self.history_pos = None;
            self.text = std::mem::take(&mut self.draft);
            self.cursor = self.text.len();
        }
    }

    fn show_history(&mut self, position: usize) {
        self.history_pos = Some(position);
        self.text.clone_from(&self.history[position]);
        self.cursor = self.text.len();
    }

    pub(crate) fn has_file_mention(&self) -> bool {
        self.mention_query().is_some()
    }

    pub(crate) fn mention_query(&self) -> Option<&str> {
        self.text[..self.cursor]
            .rfind('@')
            .filter(|at| !self.text[*at + 1..self.cursor].contains(char::is_whitespace))
            .map(|at| &self.text[at + 1..self.cursor])
    }

    pub(crate) fn complete_file(&mut self, workspace: &Path) {
        let Some(at) = self.text[..self.cursor].rfind('@') else {
            return;
        };
        let query = &self.text[at + 1..self.cursor];
        let Some(candidate) = workspace_files(workspace)
            .into_iter()
            .find(|path| path.starts_with(query))
        else {
            return;
        };
        self.text.replace_range(at + 1..self.cursor, &candidate);
        self.cursor = at + 1 + candidate.len();
    }
}

pub(crate) fn workspace_files(workspace: &Path) -> Vec<String> {
    pub(crate) fn visit(root: &Path, dir: &Path, files: &mut Vec<String>, depth: usize) {
        if depth > 8 || files.len() >= 2_000 {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            if name.to_string_lossy().starts_with('.')
                || matches!(name.to_str(), Some("target" | "node_modules" | "vendor"))
            {
                continue;
            }
            if path.is_dir() {
                visit(root, &path, files, depth + 1);
            } else if path.is_file()
                && let Ok(relative) = path.strip_prefix(root)
            {
                files.push(relative.to_string_lossy().replace('\\', "/"));
            }
        }
    }
    let mut files = Vec::new();
    visit(workspace, workspace, &mut files, 0);
    files.sort();
    files
}

pub(crate) fn expand_file_mentions(
    message: &str,
    workspace: &Path,
) -> (String, Vec<crate::reducer::FileAttachment>) {
    let attachments = mentioned_file_attachments(message, workspace);
    let Ok(workspace) = workspace.canonicalize() else {
        return (message.to_owned(), attachments);
    };
    let mut expanded = message.to_owned();
    for token in message.split_whitespace() {
        let Some(path) = token.strip_prefix('@') else {
            continue;
        };
        let path = path.trim_end_matches(['.', ',', ':', ';', ')', ']']);
        if path.is_empty() || path.contains(['*', '?']) {
            continue;
        }
        let candidate = workspace.join(path);
        let Ok(canonical) = candidate.canonicalize() else {
            continue;
        };
        if !canonical.starts_with(&workspace) || !canonical.is_file() {
            continue;
        }
        let Ok(metadata) = canonical.metadata() else {
            continue;
        };
        if metadata.len() > 128 * 1024 {
            continue;
        }
        let Ok(contents) = std::fs::read_to_string(&canonical) else {
            continue;
        };
        let reference = format!("@{path}");
        let attachment = format!(
            "{reference}\n\n<attached file: {path}>\n```\n{contents}\n```\n</attached file>"
        );
        expanded = expanded.replacen(&reference, &attachment, 1);
    }
    (expanded, attachments)
}

pub(crate) fn mentioned_file_attachments(
    message: &str,
    workspace: &Path,
) -> Vec<crate::reducer::FileAttachment> {
    let Ok(workspace) = workspace.canonicalize() else {
        return Vec::new();
    };
    let mut attachments = Vec::new();
    for token in message.split_whitespace() {
        let Some(path) = token.strip_prefix('@') else {
            continue;
        };
        let path = path.trim_end_matches(['.', ',', ':', ';', ')', ']']);
        if path.is_empty() || path.contains(['*', '?']) {
            continue;
        }
        let candidate = workspace.join(path);
        let Ok(canonical) = candidate.canonicalize() else {
            continue;
        };
        if !canonical.starts_with(&workspace) || !canonical.is_file() {
            continue;
        }
        let Ok(metadata) = canonical.metadata() else {
            continue;
        };
        if metadata.len() > 128 * 1024 {
            continue;
        }
        if std::fs::read_to_string(&canonical).is_err() {
            continue;
        }
        attachments.push(crate::reducer::FileAttachment {
            path: path.to_owned(),
            bytes: metadata.len(),
        });
    }
    attachments
}

pub(crate) fn matching_file_suggestions(file_index: &[String], query: &str) -> Vec<String> {
    file_index
        .iter()
        .filter(|path| path.starts_with(query))
        .take(5)
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(text: &str, cursor: usize) -> PromptEditor {
        PromptEditor {
            text: text.to_owned(),
            cursor,
            ..PromptEditor::default()
        }
    }

    #[test]
    fn word_motion_and_deletion_follow_word_boundaries() {
        let mut input = editor("hello brave new world", 21);
        input.word_left();
        assert_eq!(input.cursor, 16, "start of `world`");
        input.word_left();
        assert_eq!(input.cursor, 12, "start of `new`");
        input.word_right();
        assert_eq!(input.cursor, 15, "end of `new`");
        input.delete_word_back();
        assert_eq!(input.text, "hello brave  world");
        input.cursor = 6;
        input.delete_word_forward();
        assert_eq!(input.text, "hello   world");
    }

    #[test]
    fn word_motion_skips_punctuation_and_handles_edges() {
        let mut input = editor("a.b/c", 5);
        input.word_left();
        assert_eq!(input.cursor, 4);
        input.cursor = 0;
        input.word_left();
        assert_eq!(input.cursor, 0, "no word before the start");
        input.cursor = input.text.len();
        input.word_right();
        assert_eq!(input.cursor, input.text.len());
        let mut unicode = editor("héllo wörld", "héllo wörld".len());
        unicode.delete_word_back();
        assert_eq!(unicode.text, "héllo ");
    }

    #[test]
    fn line_kills_stay_inside_the_current_line() {
        let mut input = editor("one\ntwo three\nfour", 8);
        input.kill_line_start();
        assert_eq!(input.text, "one\nthree\nfour");
        assert_eq!(input.cursor, 4);
        input.cursor = 6;
        input.kill_line_end();
        assert_eq!(input.text, "one\nth\nfour");
        input.cursor = 6;
        input.kill_line_end();
        assert_eq!(
            input.text, "one\nthfour",
            "at a line end it joins the next line"
        );
    }

    #[test]
    fn up_and_down_move_between_lines_keeping_the_column() {
        let mut input = editor("abcdef\nxy\nlonger line", 17);
        assert!(input.line_up());
        assert_eq!(input.cursor, 9, "clamped to the end of the short line");
        assert!(input.line_up());
        assert_eq!(input.cursor, 2);
        assert!(!input.line_up(), "already on the first line");
        assert!(input.line_down());
        assert!(input.line_down());
        assert!(!input.line_down(), "already on the last line");
    }

    #[test]
    fn history_walks_back_and_forward_and_restores_the_draft() {
        let mut input = PromptEditor::default();
        input.remember("first");
        input.remember("second");
        input.remember("second");
        input.text = "draft".into();
        input.cursor = 5;
        input.history_prev();
        assert_eq!(input.text, "second");
        input.history_prev();
        assert_eq!(input.text, "first");
        input.history_prev();
        assert_eq!(input.text, "first", "stops at the oldest");
        input.history_next();
        assert_eq!(input.text, "second");
        input.history_next();
        assert_eq!(
            input.text, "draft",
            "walking off the end restores the draft"
        );
        assert_eq!(input.cursor, 5);
    }

    #[test]
    fn history_persists_across_editors_and_skips_blanks() {
        let path = std::env::temp_dir().join(format!("loom-history-{}.jsonl", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut first = PromptEditor::with_persistent_history(&path);
        first.remember("line one\nline two");
        first.remember("   ");
        first.remember("second");
        let mut second = PromptEditor::with_persistent_history(&path);
        second.history_prev();
        assert_eq!(second.text, "second");
        second.history_prev();
        assert_eq!(
            second.text, "line one\nline two",
            "multi-line prompts round-trip"
        );
        let _ = std::fs::remove_file(&path);
    }
}
