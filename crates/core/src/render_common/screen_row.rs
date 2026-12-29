//! Which screen row a buffer line is drawn on, for backends without a
//! computed frame layout (the TUI). The GUI reads the same answer from
//! `FrameLayout::display_row_of`; a test there holds the two together (#575).

use crate::Buffer;

/// Screen row (0 = top of the window) of `line`'s first display row, walking
/// from `scroll_offset` the way the draw loop does: folded lines take no row,
/// narrowing moves the top. `line_rows` is the number of display rows a line
/// wraps to (1 without wrap). `None` when the line is not drawn: folded away,
/// above the top, or past the narrowed range. The bottom of the viewport is
/// the caller's to check.
pub fn screen_row_of(
    buf: &Buffer,
    scroll_offset: usize,
    line: usize,
    line_rows: impl Fn(usize) -> usize,
) -> Option<usize> {
    let mut top = scroll_offset;
    if let Some((start, end)) = buf.narrowed_range {
        if line >= end {
            return None;
        }
        top = top.max(start);
    }
    if line < top || buf.is_line_folded(line) {
        return None;
    }
    Some(
        (top..line)
            .filter(|&l| !buf.is_line_folded(l))
            .map(line_rows)
            .sum(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folds_wrapping_and_narrowing() {
        let mut buf = Buffer::new();
        buf.insert_text_at(0, &"x\n".repeat(20));
        buf.folded_ranges.push((1, 5));
        let one = |_| 1;
        assert_eq!(screen_row_of(&buf, 0, 1, one), Some(1));
        assert_eq!(screen_row_of(&buf, 0, 3, one), None);
        assert_eq!(screen_row_of(&buf, 0, 10, one), Some(7));
        assert_eq!(screen_row_of(&buf, 0, 10, |_| 3), Some(21));
        assert_eq!(screen_row_of(&buf, 3, 10, one), Some(5));
        assert_eq!(screen_row_of(&buf, 11, 10, one), None);
        buf.narrowed_range = Some((8, 12));
        assert_eq!(screen_row_of(&buf, 0, 10, one), Some(2));
        assert_eq!(screen_row_of(&buf, 0, 7, one), None);
        assert_eq!(screen_row_of(&buf, 0, 12, one), None);
    }
}
