//! Unified text layout — single source of truth for line positions.
//!
//! `compute_layout()` runs once per frame per window, producing a `FrameLayout`
//! that both the renderer and cursor code consume. This eliminates the dual
//! coordinate system (pixel-Y accumulation vs independent cursor computation)
//! that caused cursor misalignment, fold annotation overlap, and fold-unaware
//! cursor positioning.
//!
//! **Invariant**: The `syntax_spans` passed to `compute_layout()` MUST be the
//! same slice passed to `render_buffer_content()` and used for cursor
//! positioning. Layout computes heading scale from `markup.heading` spans —
//! if the renderer sees different spans, line heights will not match.

use std::hash::{Hash, Hasher};
use std::path::PathBuf;
use std::sync::Arc;

use crate::buffer_render;
use crate::gutter;
use mae_core::grapheme::WidthPolicy;
use mae_core::wrap::{char_width, content_indent_len, find_wrap_break};
use mae_core::{Buffer, Editor, HighlightSpan, Window};

/// Layout information for an inline image on a line.
///
/// When a `DisplayRegion` with `image: Some(...)` covers a line, `compute_layout`
/// computes the display dimensions of the image and stores them here. The GUI
/// renderer uses this to draw the image below the line's text area.
#[derive(Debug, Clone)]
pub struct ImageLayout {
    /// Resolved absolute path to the image file.
    pub path: PathBuf,
    /// Display width in pixels (capped to text area width).
    pub display_width: f32,
    /// Display height in pixels (capped to 400px, aspect-ratio preserved).
    pub display_height: f32,
    /// Pixel X offset of the image's left edge (= text_col * cell_width).
    pub pixel_x: f32,
}

/// Layout for one visible display row.
///
/// A single buffer line may produce multiple `LineLayout` entries if word-wrap
/// is active (one per wrap segment). The first segment has `is_wrap_continuation
/// = false`; subsequent segments have it set to `true`.
#[derive(Debug, Clone)]
pub struct LineLayout {
    /// Buffer line index.
    pub buf_row: usize,
    /// Exact pixel Y position of this display row.
    pub pixel_y: f32,
    /// Pixel height of this display row (scale * cell_height).
    pub line_height: f32,
    /// Heading scale factor (1.0 for normal lines).
    pub scale: f32,
    /// Actual per-glyph advance width in pixels for this line's font size.
    /// For scale=1.0 this equals cell_width; for scaled headings it's the
    /// font engine's grid-fitted advance at `base_size * scale`.
    pub glyph_advance: f32,
    /// True for 2nd+ segments of a wrapped line.
    pub is_wrap_continuation: bool,
    /// True if this line is the start of a folded range.
    pub is_fold_start: bool,
    /// Number of lines hidden by the fold (0 if not a fold start).
    pub folded_line_count: usize,
    /// Character index where this segment starts (0 for first/only segment).
    pub char_start: usize,
    /// Character count in this segment.
    pub char_count: usize,
    /// Maps display char index -> rope char index when display regions are active.
    /// `None` if no display regions affect this line. Arc-shared across wrap segments.
    pub display_map: Option<Arc<Vec<usize>>>,
    /// Display chars when display regions are active.
    /// `None` if no display regions affect this line. Arc-shared across wrap segments.
    pub display_chars: Option<Arc<Vec<char>>>,
    /// Content hash for this line (chars + scale). Used to detect whether a
    /// line changed between frames for the tiered redisplay optimization.
    pub content_hash: u64,
    /// Inline image layout, if this line contains an image display region.
    /// Only set on the first (non-continuation) segment of the line.
    pub image: Option<ImageLayout>,
}

/// Complete layout for one window's visible content area.
#[derive(Clone)]
pub struct FrameLayout {
    /// One entry per visible display row (including wrap continuations).
    pub lines: Vec<LineLayout>,
    /// Gutter width in columns.
    pub gutter_width: usize,
    /// First text column (area_col + gutter_width).
    pub text_col: usize,
    /// Text area width in columns (area_width - gutter_width - scrollbar).
    pub text_width: usize,
    /// Total area width in columns.
    pub area_width: usize,
    /// Base cell width in pixels.
    pub cell_width: f32,
    /// Base cell height in pixels.
    pub cell_height: f32,
    /// Area row offset (for absolute screen positioning).
    pub area_row: usize,
    /// Area col offset.
    pub area_col: usize,
    /// Pixel Y limit (area_row + area_height) * cell_height.
    pub pixel_y_limit: f32,
    /// Scrollbar column (absolute), or None if scrollbar disabled.
    pub scrollbar_col: Option<usize>,
    /// Total buffer line count (for scrollbar thumb computation).
    pub total_lines: usize,
    /// Scroll offset (for scrollbar thumb position).
    pub scroll_offset: usize,
}

impl FrameLayout {
    /// Find the first LineLayout entry for a buffer row, if visible.
    pub fn layout_for_row(&self, buf_row: usize) -> Option<&LineLayout> {
        self.lines
            .iter()
            .find(|l| l.buf_row == buf_row && !l.is_wrap_continuation)
    }

    /// Display row index (0-based from top of viewport) for a buffer row.
    /// Returns the index of the first segment for that row.
    pub fn display_row_of(&self, buf_row: usize) -> Option<usize> {
        self.lines
            .iter()
            .position(|l| l.buf_row == buf_row && !l.is_wrap_continuation)
    }

    /// Pixel Y for a buffer row. Returns None if not visible.
    pub fn pixel_y_for_row(&self, buf_row: usize) -> Option<f32> {
        self.layout_for_row(buf_row).map(|l| l.pixel_y)
    }

    /// Scale factor for a buffer row. Returns 1.0 if not visible.
    pub fn scale_for_row(&self, buf_row: usize) -> f32 {
        self.layout_for_row(buf_row).map(|l| l.scale).unwrap_or(1.0)
    }

    /// Actual glyph advance for a buffer row. Returns cell_width if not visible.
    pub fn glyph_advance_for_row(&self, buf_row: usize) -> f32 {
        self.layout_for_row(buf_row)
            .map(|l| l.glyph_advance)
            .unwrap_or(self.cell_width)
    }

    /// Pixel Y for a display row index. Used by cursor rendering.
    pub fn pixel_y_for_display_row(&self, display_row: usize) -> Option<f32> {
        self.lines.get(display_row).map(|l| l.pixel_y)
    }

    /// Reverse lookup: given a display row index, return the buffer row.
    pub fn buf_row_for_display_row(&self, display_row: usize) -> Option<usize> {
        self.lines.get(display_row).map(|l| l.buf_row)
    }

    /// Compute scaled column offset for chars `0..target_col` at `scale`.
    ///
    /// This is THE single implementation of column offset computation.
    /// Both the renderer's `draw_styled_at` col_offsets and the cursor
    /// positioning call this function, eliminating divergence.
    pub fn scaled_col(
        line_text: &str,
        target_col: usize,
        scale: f32,
        policy: WidthPolicy,
    ) -> usize {
        if scale == 1.0 {
            line_text
                .chars()
                .take(target_col)
                .map(|c| char_width(c, policy))
                .sum()
        } else {
            let mut acc = 0.0f32;
            for (i, ch) in line_text.chars().enumerate() {
                if i >= target_col {
                    break;
                }
                acc += char_width(ch, policy) as f32 * scale;
            }
            acc.round() as usize
        }
    }

    /// Exact fractional scaled column offset (no rounding).
    /// Returns value in cell-width units (multiply by cell_width for pixels).
    /// Used by cursor rendering to avoid column-grid quantization on scaled lines.
    pub fn scaled_col_precise(
        line_text: &str,
        target_col: usize,
        scale: f32,
        policy: WidthPolicy,
    ) -> f32 {
        if scale == 1.0 {
            line_text
                .chars()
                .take(target_col)
                .map(|ch| char_width(ch, policy) as f32)
                .sum()
        } else {
            line_text
                .chars()
                .take(target_col)
                .map(|ch| char_width(ch, policy) as f32 * scale)
                .sum()
        }
    }

    /// Compute the exact pixel X offset for `target_col` chars using the
    /// font's actual glyph advance (not `scale * cell_width`).
    ///
    /// This is the CORRECT way to compute cursor position for scaled lines.
    /// Font engines grid-fit advances to integer pixels at each size, so
    /// `char_width * scale * cell_width` diverges from Skia's actual layout.
    pub fn pixel_x_for_col(
        line_text: &str,
        target_col: usize,
        glyph_advance: f32,
        policy: WidthPolicy,
    ) -> f32 {
        line_text
            .chars()
            .take(target_col)
            .map(|ch| char_width(ch, policy) as f32 * glyph_advance)
            .sum()
    }

    /// Convert pixel coordinates to a (buffer_row, char_col) position.
    ///
    /// Used by the GUI mouse handler to resolve clicks on scaled/folded lines
    /// without falling back to grid-based `pixel / cell_size` math.
    /// Returns `None` if the click is outside the text area.
    pub fn pixel_to_buffer_position(&self, pixel_x: f32, pixel_y: f32) -> Option<(usize, usize)> {
        // Find which display row the click falls into.
        let line = self
            .lines
            .iter()
            .find(|l| pixel_y >= l.pixel_y && pixel_y < l.pixel_y + l.line_height)?;

        // Compute the text-area pixel offset.
        let text_pixel_x = pixel_x - (self.text_col as f32 * self.cell_width);
        if text_pixel_x < 0.0 {
            return Some((line.buf_row, 0));
        }

        // Compute char column from pixel offset using glyph advance.
        // Monospace + scaled headings: uniform advance per char.
        let chars_from_start = (text_pixel_x / line.glyph_advance).floor() as usize;
        let char_col = line.char_start + chars_from_start.min(line.char_count);

        Some((line.buf_row, char_col))
    }

    /// Return all display row indices for a buffer row (including wrap continuations).
    pub fn display_rows_for(&self, buf_row: usize) -> Vec<usize> {
        self.lines
            .iter()
            .enumerate()
            .filter(|(_, l)| l.buf_row == buf_row)
            .map(|(i, _)| i)
            .collect()
    }
}

/// Compute the layout for a window's visible content area.
///
/// This extracts the layout-computing logic from `render_buffer_content()`:
/// scroll offset iteration, fold skipping, heading scale lookup, pixel Y
/// accumulation, and visible char range. No drawing is done here.
///
/// `glyph_advance_fn` maps a heading scale to the font's actual per-glyph
/// advance width at that scale. Font engines grid-fit advances to integer
/// pixels, so `cell_width * scale` is incorrect. Pass `None` in tests to
/// use the linear approximation (for logic-only tests that don't care about
/// pixel accuracy).
pub fn compute_layout(
    editor: &Editor,
    buf: &Buffer,
    win: &Window,
    area_row: usize,
    area_col: usize,
    area_width: usize,
    area_height: usize,
    cell_height: f32,
    cell_width: f32,
    syntax_spans: Option<&[HighlightSpan]>,
    glyph_advance_fn: Option<&dyn Fn(f32) -> f32>,
) -> FrameLayout {
    let total_lines = buf.display_line_count();
    let gutter_w = if !mae_core::BufferMode::has_gutter(&buf.kind) {
        0
    } else if editor.show_line_numbers {
        gutter::gutter_width(buf.display_line_count())
    } else {
        2
    };
    let scrollbar_enabled = editor.scrollbar;
    let scrollbar_w = if scrollbar_enabled { 1 } else { 0 };
    let text_col = area_col + gutter_w;
    let text_width = area_width
        .saturating_sub(gutter_w)
        .saturating_sub(scrollbar_w);
    let scrollbar_col = if scrollbar_enabled {
        Some(text_col + text_width)
    } else {
        None
    };

    let wrap = buf.local_options.word_wrap.unwrap_or(editor.word_wrap) && text_width > 0;
    let show_break_width = if wrap {
        mae_core::grapheme::display_width_with(editor.show_break.as_str(), editor.width_policy())
    } else {
        0
    };

    // Sub-line scroll: offset pixel_y upward to hide top rows of scroll_offset line.
    //
    // pixel_y accumulates via += per emitted row below (segment heights vary:
    // heading scale, wrapped-row count, inline images — not a uniform
    // row_index * cell_height, so it can't be recomputed by direct
    // multiplication each iteration). Accumulating in f64 rather than f32
    // keeps rounding error negligible (~1e-13 vs f32's ~1e-3 over a full
    // screen of lines) so PIXEL_Y_EPSILON below is a boundary-comparison
    // safety margin, not a drift-tolerance workaround.
    let skip_px = win.scroll_pixel_offset as f64;
    let mut pixel_y = area_row as f64 * cell_height as f64 - skip_px;
    let pixel_y_limit = (area_row + area_height) as f64 * cell_height as f64;
    const PIXEL_Y_EPSILON: f64 = 1e-6;

    // Pre-compute effective display regions (org-appear: cursor reveals its region).
    let effective_regions = mae_core::display_region::regions_with_cursor_reveal(
        &buf.display_regions,
        buf.display_reveal_cursor,
    );

    let mut lines: Vec<LineLayout> = Vec::with_capacity(area_height + 1);
    let mut line_idx = win.scroll_offset;

    // Sequential rope offset cache: avoids O(log n) B-tree traversals per line.
    // Stores (line_idx, char_start_of_next_line, byte_start_of_next_line).
    let mut seq_cache: Option<(usize, usize, usize)> = None;

    // Narrow range: clamp to visible lines.
    let narrow = buf.narrowed_range;
    if let Some((ns, _)) = narrow {
        if line_idx < ns {
            line_idx = ns;
        }
    }

    // Use 0.5px tolerance for FP drift: accumulated pixel_y via repeated += cell_height
    // can drift ~0.002px over 40 lines vs the single-multiply pixel_y_limit.
    while pixel_y < pixel_y_limit + PIXEL_Y_EPSILON && line_idx < total_lines {
        // Skip lines outside narrowed range.
        if let Some((_, ne)) = narrow {
            if line_idx >= ne {
                break;
            }
        }

        // Skip folded lines.
        if buf.is_line_folded(line_idx) {
            line_idx += 1;
            continue;
        }

        // Compute heading scale using editor-configured values.
        // Skip for degraded files — syntax spans may be empty or huge.
        let org_heading_scale = if editor.heading_scale && !buf.degraded.unwrap_or(false) {
            buffer_render::line_heading_scale_with(
                buf,
                syntax_spans,
                line_idx,
                editor.heading_scale_h1,
                editor.heading_scale_h2,
                editor.heading_scale_h3,
            )
        } else {
            1.0
        };

        // Check if this line starts a fold.
        let fold_info = buf
            .fold_end_at(line_idx)
            .map(|end| end - line_idx - 1)
            .unwrap_or(0);
        let is_fold_start = fold_info > 0;

        // --- Sequential rope offset cache + chunk-based line extraction ---
        // Avoids rope.line() (2 walks) by using chunk_at_byte (1 walk) + string scan.
        let (line_char_start, line_byte_start) = match seq_cache {
            Some((prev, ch, by)) if line_idx == prev + 1 => (ch, by),
            _ => {
                let ch = buf.rope().line_to_char(line_idx);
                (ch, buf.rope().char_to_byte(ch))
            }
        };

        // Get chunk containing this line's start byte (1 tree walk, or 0 if same chunk).
        let (chunk_str, chunk_byte_start, _, _) = buf.rope().chunk_at_byte(line_byte_start);
        let offset_in_chunk = line_byte_start - chunk_byte_start;
        let from_line_start = &chunk_str[offset_in_chunk..];

        // Extract line content from chunk. Fast path: line fits in single chunk (>99%).
        let (rope_chars, line_len_chars, line_len_bytes) =
            if let Some(nl_pos) = from_line_start.find('\n') {
                // Line ends within this chunk. Strip trailing \r for CRLF.
                let has_cr = nl_pos > 0 && from_line_start.as_bytes()[nl_pos - 1] == b'\r';
                let line_str = if has_cr {
                    &from_line_start[..nl_pos - 1]
                } else {
                    &from_line_start[..nl_pos]
                };
                let chars: Vec<char> = line_str.chars().collect();
                let eol_chars = if has_cr { 2 } else { 1 }; // \r\n = 2, \n = 1
                let len_chars = chars.len() + eol_chars;
                let len_bytes = nl_pos + 1; // +1 for \n byte
                (chars, len_chars, len_bytes)
            } else if line_idx + 1 >= total_lines {
                // Last line of file (no trailing newline).
                let chars: Vec<char> = from_line_start.chars().collect();
                let len_chars = chars.len();
                let len_bytes = from_line_start.len();
                (chars, len_chars, len_bytes)
            } else {
                // Line spans chunks — fall back to rope.line() (rare: <1% of lines).
                let line_text = buf.rope().line(line_idx);
                let chars: Vec<char> = line_text
                    .chars()
                    .filter(|c| *c != '\n' && *c != '\r')
                    .collect();
                let len_chars = line_text.len_chars();
                let len_bytes = line_text.len_bytes();
                (chars, len_chars, len_bytes)
            };

        // Cache next line's start offsets.
        seq_cache = Some((
            line_idx,
            line_char_start + line_len_chars,
            line_byte_start + line_len_bytes,
        ));

        // Byte end for display region overlap checks.
        let line_byte_end =
            line_byte_start + rope_chars.iter().map(|c| c.len_utf8()).sum::<usize>();
        let has_display_regions = !effective_regions.is_empty() && {
            // Binary search: find first region whose byte_end > line_byte_start.
            let idx = effective_regions.partition_point(|r| r.byte_end <= line_byte_start);
            idx < effective_regions.len() && effective_regions[idx].byte_start < line_byte_end
        };

        // Check for an image display region covering this line (binary search).
        let image_layout = {
            let idx = effective_regions.partition_point(|r| r.byte_end <= line_byte_start);
            effective_regions[idx..]
                .iter()
                .take_while(|r| r.byte_start < line_byte_end)
                .find(|r| r.image.is_some())
        }
        .and_then(|r| r.image.as_ref())
        .map(|attrs| {
            let text_area_px = (text_width as f32) * cell_width;
            let max_w = if let Some(explicit_w) = attrs.width {
                (explicit_w as f32).min(text_area_px)
            } else {
                text_area_px
            };
            const MAX_H: f32 = 400.0;
            // Use cached dimensions from ImageAttrs (populated at region creation).
            // Fall back to disk read, then to a square if unreadable.
            let (img_w, img_h) = if attrs.natural_width > 0 && attrs.natural_height > 0 {
                (attrs.natural_width as f32, attrs.natural_height as f32)
            } else {
                image_natural_size(&attrs.path)
            };
            let (display_width, display_height) = if img_w > 0.0 && img_h > 0.0 {
                let aspect = img_w / img_h;
                let w = max_w;
                let h = w / aspect;
                if h <= MAX_H {
                    (w, h)
                } else {
                    (MAX_H * aspect, MAX_H)
                }
            } else {
                (max_w.min(MAX_H), max_w.min(MAX_H))
            };
            ImageLayout {
                path: attrs.path.clone(),
                display_width,
                display_height,
                pixel_x: text_col as f32 * cell_width,
            }
        });

        let (display_chars_arc, display_map_arc) = if has_display_regions {
            let (chars_vec, map_vec) = mae_core::display_region::apply_display_regions_to_line(
                &rope_chars,
                line_byte_start,
                line_byte_end,
                &effective_regions,
            );
            (Some(Arc::new(chars_vec)), Some(Arc::new(map_vec)))
        } else {
            (None, None)
        };

        let full_chars: &[char] = if let Some(ref arc) = display_chars_arc {
            arc.as_slice()
        } else {
            &rope_chars
        };
        let full_count = full_chars.len();

        // Compute content hash (chars + scale) for tiered redisplay optimization.
        // For long lines (>500 chars), hash only the visible window + margins
        // to avoid O(line_length) hashing when only ~80 chars are on screen.
        let content_hash = {
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            let hash_limit = 500;
            if full_chars.len() > hash_limit && !wrap {
                let col_offset = win.col_offset;
                let hash_start = col_offset.saturating_sub(20).min(full_chars.len());
                let hash_end = (col_offset + text_width + 20).min(full_chars.len());
                col_offset.hash(&mut hasher);
                for &ch in &full_chars[hash_start..hash_end] {
                    ch.hash(&mut hasher);
                }
            } else {
                for &ch in full_chars.iter() {
                    ch.hash(&mut hasher);
                }
            }
            org_heading_scale.to_bits().hash(&mut hasher);
            hasher.finish()
        };

        // Heading spacing: add top padding before heading lines (Emacs display margin).
        if org_heading_scale > 1.0 {
            let padding = if org_heading_scale >= 1.5 {
                4.0 // h1
            } else if org_heading_scale >= 1.3 {
                3.0 // h2
            } else {
                2.0 // h3
            };
            pixel_y += padding;
        }

        if wrap {
            // `full_chars` is already `&[char]`; all consumers below take a
            // slice, so avoid a per-wrapped-line heap copy.
            let indent_len = if editor.break_indent {
                content_indent_len(full_chars, editor.width_policy())
            } else {
                0
            };
            let cont_prefix_w = indent_len + show_break_width;
            let cont_text_w = if text_width > cont_prefix_w {
                text_width - cont_prefix_w
            } else {
                text_width
            };

            let mut pos = 0;
            let mut is_first = true;
            loop {
                if pixel_y >= pixel_y_limit + PIXEL_Y_EPSILON {
                    break;
                }
                let seg_scale = if is_first { org_heading_scale } else { 1.0 };
                let seg_height = seg_scale * cell_height;

                // Don't emit lines whose bottom overflows the viewport (0.5px FP tolerance).
                if pixel_y + seg_height as f64 > pixel_y_limit + PIXEL_Y_EPSILON {
                    break;
                }

                let base_avail = if is_first { text_width } else { cont_text_w };
                let avail = if seg_scale > 1.0 {
                    (base_avail as f32 / seg_scale).floor() as usize
                } else {
                    base_avail
                };
                let end = find_wrap_break(full_chars, pos, avail, editor.width_policy());

                let seg_glyph_advance = if seg_scale != 1.0 {
                    glyph_advance_fn
                        .map(|f| f(seg_scale))
                        .unwrap_or(cell_width * seg_scale)
                } else {
                    cell_width
                };
                lines.push(LineLayout {
                    buf_row: line_idx,
                    pixel_y: pixel_y as f32,
                    line_height: seg_height,
                    scale: seg_scale,
                    glyph_advance: seg_glyph_advance,
                    is_wrap_continuation: !is_first,
                    is_fold_start: is_first && is_fold_start,
                    folded_line_count: if is_first { fold_info } else { 0 },
                    char_start: pos,
                    char_count: end - pos,
                    display_map: display_map_arc.clone(),
                    display_chars: display_chars_arc.clone(),
                    content_hash,
                    image: if is_first { image_layout.clone() } else { None },
                });

                pixel_y += seg_height as f64;
                is_first = false;
                pos = end;
                if pos >= full_count {
                    break;
                }
            }
            // Reserve vertical space for inline image below the text line.
            if let Some(ref img) = image_layout {
                pixel_y += img.display_height as f64;
            }
        } else {
            // No wrap — single entry per line.
            let line_height = org_heading_scale * cell_height;

            // Don't emit lines whose bottom overflows the viewport (0.5px FP tolerance).
            if pixel_y + line_height as f64 > pixel_y_limit + PIXEL_Y_EPSILON {
                break;
            }

            // ADR-087 Rule 4: `win.col_offset` is a BYTE column; `full_chars`
            // is indexed by CHAR. Convert rather than reusing the number.
            let line_prefix: String = full_chars.iter().collect();
            let visible_start = mae_core::grapheme::floor_char_boundary(
                &line_prefix,
                win.col_offset.min(line_prefix.len()),
            );
            let visible_start = line_prefix[..visible_start].chars().count().min(full_count);

            // Compute visible char count (matching renderer's effective_width logic).
            let effective_width = if org_heading_scale > 1.0 {
                (text_width as f32 / org_heading_scale).floor() as usize
            } else {
                text_width
            };
            let mut vis_width = 0;
            let mut visible_end = visible_start;
            for &ch in &full_chars[visible_start..] {
                let w = char_width(ch, editor.width_policy());
                if vis_width + w > effective_width {
                    break;
                }
                vis_width += w;
                visible_end += 1;
            }

            let line_glyph_advance = if org_heading_scale != 1.0 {
                glyph_advance_fn
                    .map(|f| f(org_heading_scale))
                    .unwrap_or(cell_width * org_heading_scale)
            } else {
                cell_width
            };
            lines.push(LineLayout {
                buf_row: line_idx,
                pixel_y: pixel_y as f32,
                line_height,
                scale: org_heading_scale,
                glyph_advance: line_glyph_advance,
                is_wrap_continuation: false,
                is_fold_start,
                folded_line_count: fold_info,
                char_start: visible_start,
                char_count: visible_end - visible_start,
                display_map: display_map_arc.clone(),
                display_chars: display_chars_arc.clone(),
                content_hash,
                image: image_layout.clone(),
            });

            pixel_y += line_height as f64;
            // Reserve vertical space for inline image below the text line.
            if let Some(ref img) = image_layout {
                pixel_y += img.display_height as f64;
            }
        }

        line_idx += 1;
    }

    FrameLayout {
        lines,
        gutter_width: gutter_w,
        text_col,
        text_width,
        area_width,
        cell_width,
        cell_height,
        area_row,
        area_col,
        pixel_y_limit: pixel_y_limit as f32,
        scrollbar_col,
        total_lines: buf.display_line_count(),
        scroll_offset: win.scroll_offset,
    }
}

/// Read the natural (pixel) dimensions of an image file.
///
/// Uses Skia's image decoding to avoid an extra dependency. Returns `(0.0, 0.0)`
/// on any error (file not found, unsupported format, I/O failure).
fn image_natural_size(path: &std::path::Path) -> (f32, f32) {
    // SVG: the same parser the canvas draws with (`crate::svg`).
    if path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("svg"))
        .unwrap_or(false)
    {
        return std::fs::read(path)
            .ok()
            .and_then(|bytes| crate::svg::parse(&bytes))
            .map(|tree| crate::svg::intrinsic_size(&tree))
            .unwrap_or((0.0, 0.0));
    }
    // Raster path: decode with Skia.
    let data = match std::fs::read(path) {
        Ok(d) => d,
        Err(_) => return (0.0, 0.0),
    };
    let skia_data = skia_safe::Data::new_copy(&data);
    match skia_safe::Image::from_encoded(skia_data) {
        Some(img) => (img.width() as f32, img.height() as f32),
        None => (0.0, 0.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mae_core::Editor;

    fn make_editor(text: &str) -> Editor {
        let mut e = Editor::new();
        e.show_line_numbers = true;
        e.heading_scale = true;
        let idx = e.active_buffer_idx();
        e.buffers[idx].insert_text_at(0, text);
        e
    }

    #[test]
    fn layout_basic_no_folds() {
        // 5 lines + trailing newline = display_line_count() == 5 (phantom excluded)
        let e = make_editor("line 1\nline 2\nline 3\nline 4\nline 5\n");
        let idx = e.active_buffer_idx();
        let buf = &e.buffers[idx];
        let win = e.window_mgr.focused_window();
        let layout = compute_layout(&e, buf, win, 0, 0, 80, 20, 16.0, 8.0, None, None);
        assert_eq!(layout.lines.len(), 5);
        for (i, ll) in layout.lines.iter().enumerate() {
            assert_eq!(ll.buf_row, i);
            assert!(!ll.is_wrap_continuation);
            assert_eq!(ll.scale, 1.0);
            assert_eq!(ll.line_height, 16.0);
            assert_eq!(ll.pixel_y, i as f32 * 16.0);
        }
    }

    #[test]
    fn layout_with_fold() {
        let mut e = make_editor("a\nb\nc\nd\ne\nf\ng\nh\ni\nj\n");
        let idx = e.active_buffer_idx();
        // Fold lines 2-7 (line 1 is fold start, lines 2-6 hidden, line 7 is fold end)
        e.buffers[idx].folded_ranges.push((1, 7));
        let buf = &e.buffers[idx];
        let win = e.window_mgr.focused_window();
        let layout = compute_layout(&e, buf, win, 0, 0, 80, 20, 16.0, 8.0, None, None);
        // Visible: line 0, line 1 (fold start), line 7, 8, 9 (phantom excluded)
        assert_eq!(layout.lines.len(), 5);
        assert_eq!(layout.lines[0].buf_row, 0);
        assert_eq!(layout.lines[1].buf_row, 1);
        assert!(layout.lines[1].is_fold_start);
        assert_eq!(layout.lines[1].folded_line_count, 5);
        assert_eq!(layout.lines[2].buf_row, 7);
        assert_eq!(layout.lines[3].buf_row, 8);
        assert_eq!(layout.lines[4].buf_row, 9);
        // Pixel Y should be contiguous (no gaps for folded lines)
        for i in 0..layout.lines.len() {
            assert_eq!(layout.lines[i].pixel_y, i as f32 * 16.0);
        }
    }

    /// #575: the TUI caret uses `screen_row_of`; it must agree with the row
    /// this layout gives the GUI caret.
    #[test]
    fn display_row_of_agrees_with_screen_row_of() {
        let mut e = make_editor(&"line\n".repeat(30));
        let idx = e.active_buffer_idx();
        e.buffers[idx].folded_ranges.push((1, 5));
        e.buffers[idx].folded_ranges.push((8, 14));
        let buf = &e.buffers[idx];
        let win = e.window_mgr.focused_window();
        let layout = compute_layout(&e, buf, win, 0, 0, 80, 40, 16.0, 8.0, None, None);
        for line in 0..30 {
            assert_eq!(
                layout.display_row_of(line),
                mae_core::render_common::screen_row::screen_row_of(buf, 0, line, |_| 1),
                "line {line}"
            );
        }
    }

    #[test]
    fn layout_display_row_of() {
        let mut e = make_editor("a\nb\nc\nd\ne\nf\ng\nh\n");
        let idx = e.active_buffer_idx();
        e.buffers[idx].folded_ranges.push((1, 5));
        let buf = &e.buffers[idx];
        let win = e.window_mgr.focused_window();
        let layout = compute_layout(&e, buf, win, 0, 0, 80, 20, 16.0, 8.0, None, None);
        // Visible: 0, 1(fold), 5, 6, 7
        assert_eq!(layout.display_row_of(0), Some(0));
        assert_eq!(layout.display_row_of(1), Some(1));
        assert_eq!(layout.display_row_of(2), None); // folded
        assert_eq!(layout.display_row_of(5), Some(2));
        assert_eq!(layout.display_row_of(6), Some(3));
    }

    #[test]
    fn layout_buf_row_for_display_row() {
        let mut e = make_editor("a\nb\nc\nd\ne\nf\ng\nh\n");
        let idx = e.active_buffer_idx();
        e.buffers[idx].folded_ranges.push((1, 5));
        let buf = &e.buffers[idx];
        let win = e.window_mgr.focused_window();
        let layout = compute_layout(&e, buf, win, 0, 0, 80, 20, 16.0, 8.0, None, None);
        assert_eq!(layout.buf_row_for_display_row(0), Some(0));
        assert_eq!(layout.buf_row_for_display_row(1), Some(1));
        assert_eq!(layout.buf_row_for_display_row(2), Some(5));
    }

    #[test]
    fn scaled_col_ascii() {
        // "## Hello" at scale 1.3, cursor at char 5
        let result = FrameLayout::scaled_col(
            "## Hello",
            5,
            1.3,
            mae_core::grapheme::WidthPolicy::default(),
        );
        // Accumulated: 1.3 + 1.3 + 1.3 + 1.3 + 1.3 = 6.5 → round = 7
        assert_eq!(result, 7);
    }

    #[test]
    fn scaled_col_identity() {
        let result = FrameLayout::scaled_col(
            "hello world",
            5,
            1.0,
            mae_core::grapheme::WidthPolicy::default(),
        );
        assert_eq!(result, 5);
    }

    #[test]
    fn scaled_col_empty() {
        assert_eq!(
            FrameLayout::scaled_col("", 0, 1.3, mae_core::grapheme::WidthPolicy::default()),
            0
        );
        assert_eq!(
            FrameLayout::scaled_col("abc", 0, 1.3, mae_core::grapheme::WidthPolicy::default()),
            0
        );
    }

    #[test]
    fn scaled_col_precise_no_rounding() {
        // "## Hello" at scale 1.3, cursor at char 5:
        // 5 * 1.3 = 6.5 exactly (no rounding).
        let result = FrameLayout::scaled_col_precise(
            "## Hello",
            5,
            1.3,
            mae_core::grapheme::WidthPolicy::default(),
        );
        assert!((result - 6.5).abs() < 1e-6);
    }

    #[test]
    fn scaled_col_precise_identity() {
        let result = FrameLayout::scaled_col_precise(
            "hello",
            5,
            1.0,
            mae_core::grapheme::WidthPolicy::default(),
        );
        assert!((result - 5.0).abs() < 1e-6);
    }

    #[test]
    fn scaled_col_precise_zero() {
        assert_eq!(
            FrameLayout::scaled_col_precise(
                "abc",
                0,
                1.5,
                mae_core::grapheme::WidthPolicy::default()
            ),
            0.0
        );
    }

    #[test]
    fn layout_renders_all_viewport_lines() {
        // Regression: FP drift in accumulated pixel_y vs single-multiply limit
        // caused the last line to be rejected. Use a fractional cell_height
        // to stress the accumulation path.
        let cell_height = 20.3; // fractional to trigger FP drift
        let area_height = 40; // 40 lines
        let text = (0..50)
            .map(|i| format!("line {}", i))
            .collect::<Vec<_>>()
            .join("\n");
        let mut e = make_editor(&text);
        e.heading_scale = false;
        let idx = e.active_buffer_idx();
        let buf = &e.buffers[idx];
        let win = e.window_mgr.focused_window();
        let layout = compute_layout(
            &e,
            buf,
            win,
            0,
            0,
            80,
            area_height,
            cell_height,
            8.0,
            None,
            None,
        );
        assert_eq!(
            layout.lines.len(),
            area_height,
            "expected {} lines but got {} (FP drift rejected the last line)",
            area_height,
            layout.lines.len()
        );
    }

    #[test]
    fn layout_no_overflow_scaled_heading() {
        // With a scaled heading at the bottom, the layout should not emit
        // a line whose bottom exceeds the pixel limit.
        let mut e = make_editor("line 1\nline 2\nline 3\nline 4\nline 5\n");
        e.heading_scale = true;
        let idx = e.active_buffer_idx();
        let buf = &e.buffers[idx];
        let win = e.window_mgr.focused_window();
        // Use a tight area: 3 rows * 16px = 48px limit.
        let layout = compute_layout(&e, buf, win, 0, 0, 80, 3, 16.0, 8.0, None, None);
        for ll in &layout.lines {
            assert!(
                ll.pixel_y + ll.line_height <= 48.0,
                "line at pixel_y={} height={} overflows limit 48.0",
                ll.pixel_y,
                ll.line_height
            );
        }
    }

    /// Churn-hotspot property test (git-history root-cause pass): the `+0.5`
    /// tolerance this file used to carry was a symptom patch for f32
    /// accumulation drift, not a genuine boundary-case need — it hid the
    /// real invariant (`pixel_y` strictly increases; no row's bottom edge
    /// legitimately overflows the viewport) instead of enforcing it. Builds
    /// buffers with a mix of fold ranges + wrapped long lines across a range
    /// of scroll_offsets and a fractional cell_height (the actual drift
    /// trigger — see `layout_renders_all_viewport_lines`), and checks the
    /// invariant holds with an epsilon far tighter than the old 0.5px.
    ///
    /// The buffer/viewport are deliberately large (2000 lines, 900-row
    /// viewport): verified empirically that this is the scale where f32
    /// accumulation drift actually becomes measurable — reverting the fix
    /// (f64 accumulator -> plain f32) makes this exact test fail with a real
    /// ~0.02px overflow at this scale, confirming the old `+0.5` was masking
    /// a genuine (if usually sub-visible) numerical bug, not a phantom one.
    #[test]
    fn compute_layout_pixel_y_is_monotonic_and_never_overflows_with_tight_epsilon() {
        const EPS: f32 = 1e-4; // far tighter than the old 0.5px fudge

        // A mix of short/long lines so word-wrap actually produces multiple
        // segments per buffer line for the "wrap" variant below.
        let long_line = "the quick brown fox jumps over the lazy dog ".repeat(4);
        let text: String = (0..2000)
            .map(|i| {
                if i % 7 == 0 {
                    format!("{long_line} {i}")
                } else {
                    format!("line {i}")
                }
            })
            .collect::<Vec<_>>()
            .join("\n");

        for wrap in [false, true] {
            let mut e = make_editor(&text);
            e.word_wrap = wrap;
            let idx = e.active_buffer_idx();
            // A handful of non-overlapping fold ranges, spread through the
            // buffer, so folded regions interact with scroll + wrap.
            e.buffers[idx].folded_ranges.push((10, 15));
            e.buffers[idx].folded_ranges.push((40, 44));
            e.buffers[idx].folded_ranges.push((90, 100));

            let total_lines = e.buffers[idx].display_line_count();
            let area_height = 900; // large enough to accumulate measurable f32 drift
            let cell_height = 17.7; // fractional — the actual FP-drift trigger

            for scroll_offset in (0..total_lines).step_by(3) {
                e.window_mgr.focused_window_mut().scroll_offset = scroll_offset;
                let buf = &e.buffers[idx];
                let win = e.window_mgr.focused_window();
                let layout = compute_layout(
                    &e,
                    buf,
                    win,
                    0,
                    0,
                    80,
                    area_height,
                    cell_height,
                    8.0,
                    None,
                    None,
                );

                let pixel_y_limit = area_height as f32 * cell_height;
                let mut prev_pixel_y: Option<f32> = None;
                for ll in &layout.lines {
                    if let Some(prev) = prev_pixel_y {
                        assert!(
                            ll.pixel_y >= prev - EPS,
                            "wrap={wrap} scroll_offset={scroll_offset}: pixel_y went \
                             backward ({prev} -> {}), not monotonic",
                            ll.pixel_y
                        );
                    }
                    assert!(
                        ll.pixel_y + ll.line_height <= pixel_y_limit + EPS,
                        "wrap={wrap} scroll_offset={scroll_offset}: line at \
                         pixel_y={} height={} overflows limit {pixel_y_limit} \
                         by more than {EPS}px",
                        ll.pixel_y,
                        ll.line_height
                    );
                    prev_pixel_y = Some(ll.pixel_y);
                }
            }
        }
    }
}
