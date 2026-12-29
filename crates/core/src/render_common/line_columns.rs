//! Rope ranges on one buffer line, mapped to the DISPLAY char indices the
//! backends index their per-char style arrays with (#574). Shared by the TUI
//! and GUI (CLAUDE.md principle #8).

use std::ops::Range;

use crate::display_region::{rope_col_to_display_col, DisplayRegion};

/// What a backend already knows about the line it is styling.
pub struct LineColumns<'a> {
    /// The rope line without `\n` / `\r`.
    pub rope_chars: &'a [char],
    /// Byte offset of the line start in the rope.
    pub line_byte_start: usize,
    /// The effective display regions (after cursor reveal).
    pub regions: &'a [DisplayRegion],
    /// From `apply_display_regions_to_line`; `None` when no region touches
    /// the line.
    pub display_map: Option<&'a [usize]>,
    /// Char count of the display line, i.e. the style array's length.
    pub display_len: usize,
}

impl LineColumns<'_> {
    /// Map line-relative rope **byte** columns `[start, end)`. A range that
    /// touches a replaced region (a concealed link) covers the whole
    /// replacement. The result is always a valid slice range of the display
    /// line, and may be empty.
    pub fn byte_range(&self, start: usize, end: usize) -> Range<usize> {
        let (s, e) = match self.display_map {
            Some(map) => (
                rope_col_to_display_col(self.snap(start, false), map),
                rope_col_to_display_col(self.snap(end, true), map),
            ),
            None => (self.char_of(start), self.char_of(end)),
        };
        let e = e.min(self.display_len);
        s.min(e)..e
    }

    /// Like [`Self::byte_range`] for a rope **char** offset range in the whole
    /// buffer (search matches, visual selection). `line_char_start` is this
    /// line's first char offset; the range may extend past either line end.
    pub fn char_range(&self, line_char_start: usize, start: usize, end: usize) -> Range<usize> {
        let byte = |offset: usize| -> usize {
            let col = offset.saturating_sub(line_char_start);
            self.rope_chars.iter().take(col).map(|c| c.len_utf8()).sum()
        };
        self.byte_range(byte(start), byte(end))
    }

    /// Chars of the unconcealed line that start before byte column `col`.
    fn char_of(&self, col: usize) -> usize {
        let mut at = 0;
        self.rope_chars
            .iter()
            .take_while(|c| {
                let before = at < col;
                at += c.len_utf8();
                before
            })
            .count()
    }

    /// Widen a column that falls strictly inside a replaced region to that
    /// region's edge: its replacement chars have no finer rope position.
    fn snap(&self, col: usize, to_end: bool) -> usize {
        let at = self.line_byte_start + col;
        self.regions
            .iter()
            .find(|r| r.replacement.is_some() && r.byte_start < at && at < r.byte_end)
            .map(|r| if to_end { r.byte_end } else { r.byte_start })
            .map_or(col, |byte| byte.saturating_sub(self.line_byte_start))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::display_region::apply_display_regions_to_line;
    use crate::Buffer;

    /// Display text covered by the buffer char range of `needle..=last`.
    fn shown(line: &str, from: &str, to: &str) -> String {
        let mut buf = Buffer::new();
        buf.insert_text_at(0, &format!("first\n{line}\n"));
        buf.recompute_display_regions(true, false, 4);
        let chars: Vec<char> = line.chars().collect();
        let (start_byte, end_byte) = (6, 6 + line.len());
        let (display, map) =
            apply_display_regions_to_line(&chars, start_byte, end_byte, &buf.display_regions);
        let cols = LineColumns {
            rope_chars: &chars,
            line_byte_start: start_byte,
            regions: &buf.display_regions,
            display_map: Some(&map),
            display_len: display.len(),
        };
        let char_at = |byte: usize| 6 + line[..byte].chars().count();
        let start = char_at(line.find(from).unwrap());
        let end = char_at(line.find(to).unwrap() + to.len());
        display[cols.char_range(6, start, end)].iter().collect()
    }

    const LINK: &str = "Check [the docs](https://example.com/a/b/c) now";

    #[test]
    fn range_after_a_concealed_link() {
        assert_eq!(shown(LINK, "now", "now"), "now");
    }

    #[test]
    fn range_across_a_concealed_link() {
        assert_eq!(shown(LINK, "eck", "no"), "eck the docs no");
    }

    #[test]
    fn range_inside_a_concealed_link_covers_its_label() {
        assert_eq!(shown(LINK, "docs", "docs"), "the docs");
        assert_eq!(shown(LINK, "example", "example"), "the docs");
        assert_eq!(shown(LINK, "example", ") now"), "the docs now");
    }

    #[test]
    fn multibyte_text_before_the_link() {
        let line = "é ü [ñandú](https://example.com/x) après";
        assert_eq!(shown(line, "après", "après"), "après");
        assert_eq!(shown(line, "ü", "ü"), "ü");
    }

    #[test]
    fn ranges_outside_the_line_are_clamped() {
        let chars: Vec<char> = "héllo".chars().collect();
        let cols = LineColumns {
            rope_chars: &chars,
            line_byte_start: 0,
            regions: &[],
            display_map: None,
            display_len: chars.len(),
        };
        assert_eq!(cols.char_range(10, 0, 100), 0..5);
        assert_eq!(cols.char_range(10, 20, 30), 5..5);
        assert_eq!(cols.char_range(10, 0, 3), 0..0);
        // Block selection columns are bytes: "é" is two of them.
        assert_eq!(cols.byte_range(3, 4), 2..3);
    }
}
