//! Tessera diagnostics: source line/column mapping and readable error rendering.
//!
//! Deliberately dependency-free for the first milestone. Later this can swap the
//! renderer for `codespan-reporting` while keeping the same [`SourceFile`] API.

pub struct SourceFile {
    pub name: String,
    pub src: String,
    /// Byte offset of the first byte of each line. Always starts with 0.
    line_starts: Vec<usize>,
}

impl SourceFile {
    pub fn new(name: impl Into<String>, src: impl Into<String>) -> Self {
        let src = src.into();
        let mut line_starts = vec![0usize];
        for (idx, ch) in src.char_indices() {
            if ch == '\n' {
                line_starts.push(idx + 1);
            }
        }
        SourceFile { name: name.into(), src, line_starts }
    }

    /// 1-based (line, Unicode scalar column) for a 0-based byte offset.
    /// Offsets inside a UTF-8 character point to the start of that character.
    pub fn line_col(&self, offset: usize) -> (usize, usize) {
        let offset = self.src.floor_char_boundary(offset);
        let line_idx = match self.line_starts.binary_search(&offset) {
            Ok(l) => l,
            Err(l) => l - 1,
        };
        let start = self.line_starts[line_idx];
        let col = self.src[start..offset].chars().count();
        (line_idx + 1, col + 1)
    }

    fn line_text(&self, line_1based: usize) -> &str {
        let start = self.line_starts[line_1based - 1];
        let end = self
            .line_starts
            .get(line_1based)
            .copied()
            .unwrap_or(self.src.len());
        self.src[start..end].trim_end_matches(['\n', '\r'])
    }

    /// Render a single diagnostic with a caret underline spanning `span`.
    ///
    /// `label` points at the offending span (may be empty); `help` is an optional
    /// trailing hint line.
    pub fn render(
        &self,
        code: &str,
        message: &str,
        span: (usize, usize),
        label: &str,
        help: &str,
    ) -> String {
        let (line, col) = self.line_col(span.0);
        let gutter = " ".repeat(line.to_string().len());
        let src_line = self.line_text(line);

        // Only the first line is displayed. Clamp both ends to that line and
        // preserve tabs in the padding so the caret follows the source text.
        let base = self.line_starts[line - 1];
        let lo = src_line.floor_char_boundary(span.0.saturating_sub(base));
        let hi = src_line.ceil_char_boundary(span.1.saturating_sub(base)).max(lo);
        // Keep an error on a single very long line readable, even at EOF.
        let (start, end) = if src_line.len() > 160 {
            let start = src_line[..lo].char_indices().rev().nth(63).map_or(0, |(i, _)| i);
            let end = src_line[lo..].char_indices().nth(96).map_or(src_line.len(), |(i, _)| lo + i);
            (start, end)
        } else {
            (0, src_line.len())
        };
        let left = if start > 0 { "..." } else { "" };
        let right = if end < src_line.len() { "..." } else { "" };
        let mut padding = " ".repeat(left.len());
        padding.extend(src_line[start..lo].chars().map(|c| if c == '\t' { '\t' } else { ' ' }));
        let width = src_line[lo..hi.min(end)].chars().count().max(1);
        let snippet = &src_line[start..end];

        let mut out = String::new();
        out.push_str(&format!("error[{code}]: {message}\n"));
        out.push_str(&format!("{gutter}--> {}:{line}:{col}\n", self.name));
        out.push_str(&format!("{gutter} |\n"));
        out.push_str(&format!("{line} | {left}{snippet}{right}\n"));
        out.push_str(&format!(
            "{gutter} | {padding}{} {}\n",
            "^".repeat(width),
            label
        ));
        if !help.is_empty() {
            out.push_str(&format!("{gutter} = help: {help}\n"));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::SourceFile;

    #[test]
    fn columns_count_characters_but_spans_are_byte_offsets() {
        let f = SourceFile::new("a.ter", "é\r\n\tλ🙂x\n");
        let lo = f.src.find('🙂').unwrap();
        assert_eq!(f.line_col(lo), (2, 3));
        assert_eq!(f.line_col(lo + 1), (2, 3));
        assert_eq!(f.line_col(lo + 4), (2, 4));
        let out = f.render("E1", "bad", (lo, lo + 4), "here", "fix");
        assert!(out.contains("a.ter:2:3"));
        assert!(out.contains("2 | \tλ🙂x\n  | \t ^ here\n"), "{out}");
        assert!(out.contains("help: fix"));
    }

    #[test]
    fn multiline_spans_stop_at_line_end_and_invalid_offsets_are_clamped() {
        let f = SourceFile::new("a.ter", "abé\r\nabcdef\n");
        let out = f.render("E", "bad", (1, 11), "here", "");
        assert!(out.contains("1 | abé\n  |  ^^ here\n"), "{out}");
        for span in [(usize::MAX, 0), (2, 2), (3, usize::MAX), (4, 1)] {
            assert!(f.render("E", "bad", span, "here", "").contains("^ here"));
        }
        assert_eq!(f.line_col(usize::MAX), (3, 1));
        let empty = SourceFile::new("empty.ter", "");
        assert!(empty.render("E", "bad", (0, 0), "", "").contains("empty.ter:1:1"));
    }

    #[test]
    fn long_lines_show_the_offending_text_and_keep_the_original_column() {
        let text = format!("{}bad{}", "界".repeat(5000), "é".repeat(5000));
        let lo = text.find("bad").unwrap();
        let f = SourceFile::new("long.ter", text);
        let out = f.render("E", "invalid", (lo, lo + 3), "here", "");
        assert!(out.contains("long.ter:1:5001"));
        assert!(out.contains("bad") && out.contains("^^^ here"));
        assert!(out.len() < 1024);
    }
}
