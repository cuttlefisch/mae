//! Text buffer rendering: gutter, syntax spans, hex color preview,
//! search/selection highlights, cursorline, diagnostics, breakpoints.
//!
//! @ai-caution: [rendering] `win.col_offset`/a secondary cursor's `.col` are
//! ROPE columns; `full_chars`/`styles`/`full_display` are DISPLAY-indexed
//! whenever a line has an active display region (tab expansion #353, link
//! concealment). The two main no-wrap drawing paths remap this correctly
//! via `display_region::rope_col_to_display_col` — see the `has_display_regions`
//! branches. Known, NOT-yet-fixed gap (pre-existing for link concealment,
//! not introduced here): the secondary-cursor highlight cell and the
//! collaborative peer cursor/selection overlay (`render_collab_cursors`)
//! still index with the raw rope column. Narrow in practice (needs
//! horizontal scroll + a tab/link before the cursor + multi-cursor or an
//! active collab session), cosmetic only (a highlight cell may land one
//! tab-stop off — never affects the actual drawn TEXT), left as a scoped
//! follow-up rather than blocking this fix on every col_offset call site.

use mae_core::render_common::collab_colors;
use mae_core::render_common::collab_cursor::{
    normalize_selection_range, offscreen_side, selection_col_range, OffscreenSide,
};
use mae_core::render_common::gutter::{
    self as gutter_common, collect_breakpoints, collect_line_severities, gutter_width,
};
use mae_core::render_common::line_columns::LineColumns;
use mae_core::wrap::{content_indent_len, find_wrap_break};
use mae_core::{Editor, HighlightSpan, Mode, Window};
use ratatui::prelude::*;
use ratatui::widgets::{Block, Borders, Paragraph};

use crate::theme_convert::ts;

// ---------------------------------------------------------------------------
// Text buffer window (border + inner)
// ---------------------------------------------------------------------------

pub(crate) fn render_window(
    frame: &mut Frame,
    area: Rect,
    buf: &mae_core::Buffer,
    win: &Window,
    focused: bool,
    editor: &Editor,
    syntax_spans: Option<&[HighlightSpan]>,
) {
    let border_style = if focused {
        ts(editor, "ui.window.border.active")
    } else {
        ts(editor, "ui.window.border")
    };

    let modified = if buf.modified { " [+]" } else { "" };
    let title = format!(" {}{} ", buf.name, modified);

    let block = Block::default()
        .borders(Borders::ALL)
        .border_style(border_style)
        .title(title);

    let inner = block.inner(area);
    frame.render_widget(block, area);

    render_buffer(frame, inner, buf, win, focused, editor, syntax_spans);
}

// ---------------------------------------------------------------------------
// Buffer content rendering
// ---------------------------------------------------------------------------

pub(crate) fn render_buffer(
    frame: &mut Frame,
    area: Rect,
    buf: &mae_core::Buffer,
    win: &Window,
    focused: bool,
    editor: &Editor,
    syntax_spans: Option<&[HighlightSpan]>,
) {
    let viewport_height = area.height as usize;
    let display_lines = buf.display_line_count();
    let gutter_w = if editor.show_line_numbers {
        gutter_width(display_lines)
    } else {
        2 // marker column + 1 padding
    };
    let gutter_style = ts(editor, "ui.gutter");
    let text_style = ts(editor, "ui.text");
    let search_style = ts(editor, "ui.search.match");
    let selection_style = ts(editor, "ui.selection");
    let highlight_search =
        editor.search_state.highlight_active && !editor.search_state.matches.is_empty();
    let highlight_selection = matches!(editor.mode, Mode::Visual(_));
    let is_block_visual = matches!(editor.mode, Mode::Visual(mae_core::VisualType::Block));
    let (sel_start, sel_end) = if highlight_selection && !is_block_visual {
        editor.visual_selection_range()
    } else {
        (0, 0)
    };
    let block_rect = if is_block_visual {
        Some(editor.block_selection_rect())
    } else {
        None
    };
    let has_syntax = syntax_spans.map(|s| !s.is_empty()).unwrap_or(false);
    // Cursorline: subtle background on the cursor's line (Emacs hl-line-mode).
    // Only in the focused window, and not in visual mode (selection is enough).
    let cursorline_style = ts(editor, "ui.cursorline");
    let show_cursorline = focused && !highlight_selection && cursorline_style.bg.is_some();
    let needs_spans = highlight_search || highlight_selection || has_syntax || show_cursorline;

    // Per-line diagnostic severities + breakpoints from shared gutter logic.
    let line_severities = collect_line_severities(buf, editor);
    let (breakpoint_lines, stopped_line) = collect_breakpoints(buf, editor);
    let stopped_line_style = ts(editor, "debug.current_line");

    let mut lines = Vec::with_capacity(viewport_height);

    let col_offset = win.col_offset;
    let text_width = (area.width as usize).saturating_sub(gutter_w);
    let wrap = buf.local_options.word_wrap.unwrap_or(editor.word_wrap) && text_width > 0;
    let show_break_width = if wrap {
        editor.show_break.chars().count()
    } else {
        0
    };

    // Pre-compute effective display regions (org-appear: cursor reveals its region).
    let effective_regions = mae_core::display_region::regions_with_cursor_reveal(
        &buf.display_regions,
        buf.display_reveal_cursor,
    );

    let mut display_row = 0;
    let mut line_idx = win.scroll_offset;

    // Narrow range: if set, clamp rendering to visible lines.
    let narrow = buf.narrowed_range;
    if let Some((ns, _)) = narrow {
        if line_idx < ns {
            line_idx = ns;
        }
    }

    while display_row < viewport_height && line_idx < display_lines {
        // Skip lines outside narrowed range
        if let Some((_, ne)) = narrow {
            if line_idx >= ne {
                break;
            }
        }
        // Skip folded lines
        if buf.is_line_folded(line_idx) {
            line_idx += 1;
            continue;
        }

        let line_text = buf.rope().line(line_idx);
        let rope_chars: Vec<char> = line_text
            .chars()
            .filter(|c| *c != '\n' && *c != '\r')
            .collect();

        // Apply display regions (link concealment).
        let line_char_start_dr = buf.rope().line_to_char(line_idx);
        let line_byte_start_dr = buf.rope().char_to_byte(line_char_start_dr);
        let line_byte_end_dr = buf
            .rope()
            .char_to_byte(line_char_start_dr + rope_chars.len());
        let has_display_regions = !effective_regions.is_empty() && {
            let idx = effective_regions.partition_point(|r| r.byte_end <= line_byte_start_dr);
            idx < effective_regions.len() && effective_regions[idx].byte_start < line_byte_end_dr
        };
        let (display_chars_vec, display_map_vec) = if has_display_regions {
            mae_core::display_region::apply_display_regions_to_line(
                &rope_chars,
                line_byte_start_dr,
                line_byte_end_dr,
                &effective_regions,
            )
        } else {
            (Vec::new(), Vec::new())
        };
        let full_display: String = if has_display_regions {
            display_chars_vec.iter().collect()
        } else {
            rope_chars.iter().collect()
        };

        // Check for an image display region on this line. When found, the
        // replacement text is already set to "[Image: filename]" by
        // compute_image_regions(). We detect the image region here so we can
        // apply the `markup.image` style to that replacement span.
        let image_region_on_line = effective_regions.iter().find(|r| {
            r.byte_start < line_byte_end_dr && r.byte_end > line_byte_start_dr && r.image.is_some()
        });

        let line_num = gutter_common::format_line_number(
            line_idx,
            win.cursor_row,
            gutter_w,
            editor.show_line_numbers,
            editor.relative_line_numbers,
        );
        let line_idx_u32 = line_idx as u32;
        let marker = gutter_common::resolve_gutter_marker(
            stopped_line == Some(line_idx_u32),
            breakpoint_lines.contains(&line_idx_u32),
            line_severities.get(&line_idx_u32).copied(),
        );
        let (marker_char, marker_style) = match marker.glyph_and_theme_key() {
            Some((ch, key)) => (ch, ts(editor, key)),
            None if gutter_common::git_line_marker(buf, line_idx).is_some() => {
                let (ch, key) = gutter_common::git_line_marker(buf, line_idx).unwrap();
                (ch, ts(editor, key))
            }
            None if gutter_common::is_line_changed(buf, line_idx) => {
                ('│', ts(editor, "diff.modified"))
            }
            None => (' ', gutter_style),
        };
        let line_text_style = if image_region_on_line.is_some() {
            ts(editor, "markup.image")
        } else if stopped_line == Some(line_idx_u32) {
            stopped_line_style
        } else {
            text_style
        };

        if needs_spans {
            let line_char_start = buf.rope().line_to_char(line_idx);
            let full_chars: Vec<char> = full_display.chars().collect();
            let full_count = full_chars.len();
            let rope_char_count = rope_chars.len();
            let line_char_end = line_char_start + rope_char_count;

            let mut styles: Vec<Style> = vec![line_text_style; full_count];
            let columns = LineColumns {
                rope_chars: &rope_chars,
                line_byte_start: line_byte_start_dr,
                regions: &effective_regions,
                display_map: has_display_regions.then_some(display_map_vec.as_slice()),
                display_len: full_count,
            };

            // Apply tree-sitter syntax highlights (lowest priority).
            if let Some(spans) = syntax_spans {
                let line_byte_start = buf.rope().char_to_byte(line_char_start);
                let line_byte_end = buf.rope().char_to_byte(line_char_end);
                for span in spans {
                    if span.byte_end <= line_byte_start || span.byte_start >= line_byte_end {
                        continue;
                    }
                    let sb = span.byte_start.max(line_byte_start);
                    let eb = span.byte_end.min(line_byte_end);
                    let rope_sc = buf.rope().byte_to_char(sb).saturating_sub(line_char_start);
                    let rope_ec = buf
                        .rope()
                        .byte_to_char(eb)
                        .saturating_sub(line_char_start)
                        .min(rope_char_count);
                    // Map rope char offsets to display char offsets when display regions are active.
                    let (sc, ec) = if has_display_regions {
                        let dsc = mae_core::display_region::rope_col_to_display_col(
                            rope_sc,
                            &display_map_vec,
                        );
                        let dec = mae_core::display_region::rope_col_to_display_col(
                            rope_ec,
                            &display_map_vec,
                        );
                        (dsc.min(full_count), dec.min(full_count))
                    } else {
                        (rope_sc.min(full_count), rope_ec.min(full_count))
                    };

                    if editor.org_hide_emphasis_markers
                        && (span.theme_key == "markup.bold.marker"
                            || span.theme_key == "markup.italic.marker")
                    {
                        // Hide these by setting them to the background color or empty style.
                        // Actually, just skip patching the style.
                        continue;
                    }

                    let style = ts(editor, span.theme_key);
                    for s in styles[sc..ec].iter_mut() {
                        *s = s.patch(style);
                    }
                }
            }

            // Display region link styling (underline + markup.link color).
            if has_display_regions {
                let link_style = ts(editor, "markup.link");
                let line_byte_start = buf.rope().char_to_byte(line_char_start);
                let line_byte_end = buf.rope().char_to_byte(line_char_end);
                for region in effective_regions.iter() {
                    if region.byte_start >= line_byte_end || region.byte_end <= line_byte_start {
                        continue;
                    }
                    if region.link_target.is_none() {
                        continue;
                    }
                    let rope_start = buf
                        .rope()
                        .byte_to_char(region.byte_start.max(line_byte_start))
                        .saturating_sub(line_char_start);
                    let dsc = mae_core::display_region::rope_col_to_display_col(
                        rope_start,
                        &display_map_vec,
                    );
                    let replacement_len = region
                        .replacement
                        .as_ref()
                        .map(|r| r.chars().count())
                        .unwrap_or(0);
                    let dec = (dsc + replacement_len).min(full_count);
                    let ul_style = link_style.add_modifier(ratatui::style::Modifier::UNDERLINED);
                    for s in styles[dsc..dec].iter_mut() {
                        *s = s.patch(ul_style);
                    }
                }
            }

            // Inline hex color preview.
            apply_hex_color_preview(&full_chars, &mut styles);

            // Cursorline: apply bg to every cell on the cursor row.
            if show_cursorline && line_idx == win.cursor_row {
                if let Some(bg) = cursorline_style.bg {
                    for s in styles.iter_mut() {
                        *s = s.patch(Style::default().bg(bg));
                    }
                }
            }

            // LSP document highlights (background-only, behind selection).
            if !editor.lsp.highlight_ranges.is_empty() {
                for hr in &editor.lsp.highlight_ranges {
                    if line_idx < hr.start_line || line_idx > hr.end_line {
                        continue;
                    }
                    let key = match hr.kind {
                        mae_core::HighlightKind::Read => "lsp.highlight.read",
                        mae_core::HighlightKind::Write => "lsp.highlight.write",
                        mae_core::HighlightKind::Text => "lsp.highlight.text",
                    };
                    let hl_style = editor.theme.style(key);
                    if let Some(bg) = hl_style.bg {
                        let bg_rat = crate::theme_convert::to_ratatui_color(bg);
                        let sc = if line_idx == hr.start_line {
                            hr.start_col
                        } else {
                            0
                        };
                        let ec = if line_idx == hr.end_line {
                            hr.end_col
                        } else {
                            full_count
                        };
                        let sc = sc.min(full_count);
                        let ec = ec.min(full_count);
                        for s in styles[sc..ec].iter_mut() {
                            *s = s.patch(ratatui::style::Style::default().bg(bg_rat));
                        }
                    }
                }
            }

            // Apply selection highlight (overrides syntax).
            if let Some((br_min, br_max, bc_min, bc_max)) = block_rect {
                if line_idx >= br_min && line_idx <= br_max {
                    // Block columns are inclusive BYTE columns (ADR-087 Rule 4).
                    for style in styles[columns.byte_range(bc_min, bc_max + 1)].iter_mut() {
                        *style = selection_style;
                    }
                }
            } else if highlight_selection && sel_start < line_char_end && sel_end > line_char_start
            {
                let range = columns.char_range(line_char_start, sel_start, sel_end);
                for style in styles[range].iter_mut() {
                    *style = selection_style;
                }
            }

            // Apply search highlights (highest priority).
            if highlight_search {
                for m in &editor.search_state.matches {
                    if m.end <= line_char_start || m.start >= line_char_end {
                        continue;
                    }
                    let range = columns.char_range(line_char_start, m.start, m.end);
                    for style in styles[range].iter_mut() {
                        *style = search_style;
                    }
                }
            }

            // Image region: apply markup.image style to the placeholder text.
            if image_region_on_line.is_some() {
                let image_style = ts(editor, "markup.image");
                for s in styles.iter_mut() {
                    *s = image_style;
                }
            }

            // Diagnostic underlines (wavy in GUI, underlined in TUI).
            if editor.lsp_diagnostics_inline {
                if let Some(path) = buf.file_path() {
                    let uri = mae_core::path_to_uri(path);
                    let diag_spans = mae_core::render_common::diagnostics::compute_diagnostic_spans(
                        &editor.lsp.diagnostics,
                        &uri,
                        line_idx,
                        line_idx + 1,
                    );
                    for ds in &diag_spans {
                        let diag_style = ts(editor, ds.severity.theme_key())
                            .add_modifier(ratatui::style::Modifier::UNDERLINED);
                        let cs = ds.col_start.min(full_count);
                        let ce = ds.col_end.max(cs + 1).min(full_count);
                        for s in styles[cs..ce].iter_mut() {
                            *s = s.patch(diag_style);
                        }
                    }
                }
            }

            // Secondary cursors: highlight the cell at each secondary cursor position.
            if focused && !win.cursor_set.is_single() {
                let sec_style = ts(editor, "ui.cursor.secondary");
                for sc in win.cursor_set.secondaries() {
                    if sc.row == line_idx {
                        let sc_col = sc.col.saturating_sub(col_offset);
                        if sc_col < full_count {
                            styles[sc_col] = styles[sc_col].patch(if let Some(bg) = sec_style.bg {
                                ratatui::style::Style::default().bg(bg)
                            } else {
                                ratatui::style::Style::default()
                                    .bg(ratatui::style::Color::Rgb(100, 100, 180))
                            });
                        }
                    }
                }
            }

            // Gutter spans — cursorline bg on gutter cells too.
            let gutter_line_style = if show_cursorline && line_idx == win.cursor_row {
                if let Some(bg) = cursorline_style.bg {
                    gutter_style.patch(Style::default().bg(bg))
                } else {
                    gutter_style
                }
            } else {
                gutter_style
            };

            if wrap {
                // Word wrap with word-boundary breaks + breakindent.
                let indent_len = if editor.break_indent {
                    content_indent_len(&full_chars, editor.width_policy())
                } else {
                    0
                };
                // Width available for continuation text (after gutter + indent + showbreak).
                let cont_prefix_w = indent_len + show_break_width;
                let cont_text_w = if text_width > cont_prefix_w {
                    text_width - cont_prefix_w
                } else {
                    text_width
                };

                let mut pos = 0;
                let mut is_first = true;
                loop {
                    if display_row >= viewport_height {
                        break;
                    }

                    let avail = if is_first { text_width } else { cont_text_w };
                    let end = find_wrap_break(&full_chars, pos, avail, editor.width_policy());
                    let chunk_chars = &full_chars[pos..end];
                    let chunk_styles = &styles[pos..end];

                    let mut spans: Vec<Span> = Vec::new();
                    if is_first {
                        spans.push(Span::styled(line_num.clone(), gutter_line_style));
                        spans.push(Span::styled(marker_char.to_string(), marker_style));
                    } else {
                        // Gutter: blank line number area.
                        let gutter_pad = " ".repeat(gutter_w);
                        spans.push(Span::styled(gutter_pad, gutter_line_style));
                        // Breakindent + showbreak prefix.
                        if indent_len > 0 {
                            spans.push(Span::styled(" ".repeat(indent_len), gutter_line_style));
                        }
                        if !editor.show_break.is_empty() {
                            spans.push(Span::styled(editor.show_break.clone(), gutter_line_style));
                        }
                    }

                    if !chunk_chars.is_empty() {
                        emit_styled_spans(chunk_chars, chunk_styles, &mut spans);
                    }

                    lines.push(Line::from(spans));
                    display_row += 1;
                    is_first = false;
                    pos = end;
                    if pos >= full_count {
                        break;
                    }
                }
                // Empty line still needs one display row.
                if is_first {
                    lines.push(Line::from(vec![
                        Span::styled(line_num, gutter_line_style),
                        Span::styled(marker_char.to_string(), marker_style),
                    ]));
                    display_row += 1;
                }
            } else {
                // No wrap: apply horizontal scroll. #353: col_offset is a
                // ROPE column; full_chars/styles are DISPLAY-indexed when
                // regions are active (tab expansion, link concealment) --
                // remap through the same display_map_vec used above, or
                // col_offset itself when no regions touch this line.
                let visible_start = if has_display_regions {
                    mae_core::display_region::rope_col_to_display_col(col_offset, &display_map_vec)
                } else {
                    col_offset
                }
                .min(full_count);
                let display_chars = &full_chars[visible_start..];
                let visible_styles = &styles[visible_start..];

                let mut spans = vec![
                    Span::styled(line_num, gutter_line_style),
                    Span::styled(marker_char.to_string(), marker_style),
                ];
                if !display_chars.is_empty() {
                    emit_styled_spans(display_chars, visible_styles, &mut spans);
                }

                // Fold indicator
                if let Some(end) = buf.fold_end_at(line_idx) {
                    let folded_count = end - line_idx - 1;
                    let comment_style = ts(editor, "comment");
                    spans.push(Span::styled(
                        format!(" ··· {} lines", folded_count),
                        comment_style,
                    ));
                }

                lines.push(Line::from(spans));
                display_row += 1;
            }
        } else if wrap {
            // Word wrap without syntax spans.
            let full_chars: Vec<char> = full_display.chars().collect();
            let full_count = full_chars.len();
            let indent_len = if editor.break_indent {
                content_indent_len(&full_chars, editor.width_policy())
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
                if display_row >= viewport_height {
                    break;
                }
                let avail = if is_first { text_width } else { cont_text_w };
                let end = find_wrap_break(&full_chars, pos, avail, editor.width_policy());
                let chunk: String = full_chars[pos..end].iter().collect();
                let mut spans: Vec<Span> = Vec::new();
                if is_first {
                    spans.push(Span::styled(line_num.clone(), gutter_style));
                    spans.push(Span::styled(marker_char.to_string(), marker_style));
                } else {
                    let gutter_pad = " ".repeat(gutter_w);
                    spans.push(Span::styled(gutter_pad, gutter_style));
                    if indent_len > 0 {
                        spans.push(Span::styled(" ".repeat(indent_len), gutter_style));
                    }
                    if !editor.show_break.is_empty() {
                        spans.push(Span::styled(editor.show_break.clone(), gutter_style));
                    }
                }
                spans.push(Span::styled(chunk, line_text_style));
                lines.push(Line::from(spans));
                display_row += 1;
                is_first = false;
                pos = end;
                if pos >= full_count {
                    break;
                }
            }
            if is_first {
                lines.push(Line::from(vec![
                    Span::styled(line_num, gutter_style),
                    Span::styled(marker_char.to_string(), marker_style),
                ]));
                display_row += 1;
            }
        } else {
            // No wrap, no spans: apply horizontal scroll to simple lines.
            // #353: col_offset is a ROPE column (window.rs sets it from
            // cursor_col); full_display is already DISPLAY text when
            // regions are active (tab expansion, link concealment) -- skip
            // by the REMAPPED display column, or col_offset itself when no
            // regions touch this line (rope col == display col there).
            let display_col_offset = if has_display_regions {
                mae_core::display_region::rope_col_to_display_col(col_offset, &display_map_vec)
            } else {
                col_offset
            };
            let display: String = full_display.chars().skip(display_col_offset).collect();
            let mut spans = vec![
                Span::styled(line_num, gutter_style),
                Span::styled(marker_char.to_string(), marker_style),
                Span::styled(display, line_text_style),
            ];
            // Fold indicator
            if let Some(end) = buf.fold_end_at(line_idx) {
                let folded_count = end - line_idx - 1;
                let comment_style = ts(editor, "comment");
                spans.push(Span::styled(
                    format!(" ··· {} lines", folded_count),
                    comment_style,
                ));
            }
            lines.push(Line::from(spans));
            display_row += 1;
        }

        line_idx += 1;
    }

    // Fill remaining viewport with ~ lines.
    while display_row < viewport_height {
        let padding = " ".repeat(gutter_w.saturating_sub(1));
        lines.push(Line::from(vec![Span::styled(
            format!("{}~", padding),
            gutter_style,
        )]));
        display_row += 1;
    }

    let paragraph = Paragraph::new(lines);
    frame.render_widget(paragraph, area);
}

// ---------------------------------------------------------------------------

/// Coalesce consecutive chars with the same style into `Span`s and append to `out`.
fn emit_styled_spans(chars: &[char], styles: &[Style], out: &mut Vec<Span<'static>>) {
    if chars.is_empty() {
        return;
    }
    let mut run_start = 0;
    let mut run_style = styles[0];
    for j in 1..chars.len() {
        if styles[j] != run_style {
            let s: String = chars[run_start..j].iter().collect();
            out.push(Span::styled(s, run_style));
            run_start = j;
            run_style = styles[j];
        }
    }
    let s: String = chars[run_start..].iter().collect();
    out.push(Span::styled(s, run_style));
}

// ---------------------------------------------------------------------------
// Hex color preview
// ---------------------------------------------------------------------------

/// Detect `#rrggbb` and `#rgb` hex color strings in a line and set
/// their background to the parsed color. Foreground auto-adjusts to
/// black or white for readability (relative luminance threshold).
pub(crate) fn apply_hex_color_preview(chars: &[char], styles: &mut [Style]) {
    for (range, (r, g, b)) in mae_core::render_common::color::find_hex_color_runs(chars) {
        let fg = contrast_fg(r, g, b);
        let bg = Color::Rgb(r, g, b);
        for s in styles[range].iter_mut() {
            *s = Style::default().fg(fg).bg(bg);
        }
    }
}

/// Pick black or white foreground for readability on the given bg color.
fn contrast_fg(r: u8, g: u8, b: u8) -> Color {
    if mae_core::render_common::color::prefers_dark_fg(r, g, b) {
        Color::Black
    } else {
        Color::White
    }
}

// ---------------------------------------------------------------------------
// Remote collaborative cursor overlay
// ---------------------------------------------------------------------------

/// Overlay remote collaborative cursors on a buffer window in the TUI.
///
/// For each remote user on this buffer's document:
/// - Underline + color on the cursor cell
/// - User initial in the adjacent cell (bold + color)
/// - Selection: background color on selected cells
pub(crate) fn render_remote_cursors(
    frame: &mut Frame,
    area: Rect,
    editor: &Editor,
    win: &Window,
    buf: &mae_core::Buffer,
    gutter_w: usize,
) {
    let doc_id = match &buf.collab_doc_id {
        Some(id) => id.as_str(),
        None => return,
    };

    let remote_users = editor.collab.remote_users.users_for_doc(doc_id);
    if remote_users.is_empty() {
        return;
    }

    let viewport_height = area.height as usize;

    for user in &remote_users {
        let color_idx = user.color_index;
        let palette = if editor.theme.is_dark() {
            &collab_colors::DARK_PALETTE
        } else {
            &collab_colors::LIGHT_PALETTE
        };
        let (r, g, b) = palette[color_idx % collab_colors::COLLAB_PALETTE_SIZE];
        let color = Color::Rgb(r, g, b);

        // Render selection background.
        if let Some((start, end)) = user.selection.map(|(sr, sc, er, ec)| ((sr, sc), (er, ec))) {
            let ((sr, sc), (er, ec)) = normalize_selection_range(start, end);

            for row in sr..=er {
                let screen_row = row.saturating_sub(win.scroll_offset);
                if screen_row >= viewport_height {
                    continue;
                }

                let (vis_start, vis_end) = selection_col_range(
                    row,
                    sr,
                    sc,
                    er,
                    ec,
                    buf.line_byte_len(row),
                    win.col_offset,
                );

                for col in vis_start..vis_end {
                    let x = area.x + gutter_w as u16 + col as u16;
                    let y = area.y + screen_row as u16;
                    if x < area.x + area.width && y < area.y + area.height {
                        let cell = &mut frame.buffer_mut()[(x, y)];
                        cell.set_bg(color);
                    }
                }
            }
        }

        // Render cursor: underline the cell at cursor position.
        let screen_row = user.cursor_row.saturating_sub(win.scroll_offset);
        if screen_row >= viewport_height {
            continue;
        }
        let vis_col = user.cursor_col.saturating_sub(win.col_offset);
        let x = area.x + gutter_w as u16 + vis_col as u16;
        let y = area.y + screen_row as u16;
        if x < area.x + area.width && y < area.y + area.height {
            let cell = &mut frame.buffer_mut()[(x, y)];
            cell.set_style(
                Style::default()
                    .fg(color)
                    .add_modifier(Modifier::UNDERLINED),
            );
        }

        // Render user initial in the next cell (if space).
        let initial_x = x + 1;
        if initial_x < area.x + area.width && y < area.y + area.height {
            let initial = user.user_name.chars().next().unwrap_or('?');
            let cell = &mut frame.buffer_mut()[(initial_x, y)];
            cell.set_char(initial);
            cell.set_style(Style::default().fg(color).add_modifier(Modifier::BOLD));
        }
    }

    // Off-screen indicators: ▲/▼ arrows in the gutter for remote users
    // whose cursors are above or below the viewport.
    let mut above_colors: Vec<Color> = Vec::new();
    let mut below_colors: Vec<Color> = Vec::new();
    for user in &remote_users {
        let palette = if editor.theme.is_dark() {
            &collab_colors::DARK_PALETTE
        } else {
            &collab_colors::LIGHT_PALETTE
        };
        let (r, g, b) = palette[user.color_index % collab_colors::COLLAB_PALETTE_SIZE];
        let color = Color::Rgb(r, g, b);

        match offscreen_side(user.cursor_row, win.scroll_offset, viewport_height) {
            Some(OffscreenSide::Above) => above_colors.push(color),
            Some(OffscreenSide::Below) => below_colors.push(color),
            None => {}
        }
    }

    // Draw ▲ indicators at the top-right of viewport, stacked horizontally.
    for (i, &color) in above_colors.iter().enumerate() {
        let x = area.x + area.width.saturating_sub(1 + above_colors.len() as u16) + i as u16;
        if x < area.x + area.width {
            let cell = &mut frame.buffer_mut()[(x, area.y)];
            cell.set_char('▲');
            cell.set_style(Style::default().fg(color).add_modifier(Modifier::BOLD));
        }
    }

    // Draw ▼ indicators at the bottom-right of viewport.
    let bottom_y = area.y + area.height.saturating_sub(1);
    for (i, &color) in below_colors.iter().enumerate() {
        let x = area.x + area.width.saturating_sub(1 + below_colors.len() as u16) + i as u16;
        if x < area.x + area.width {
            let cell = &mut frame.buffer_mut()[(x, bottom_y)];
            cell.set_char('▼');
            cell.set_style(Style::default().fg(color).add_modifier(Modifier::BOLD));
        }
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;

    // --- Hex color preview ---

    #[test]
    fn hex6_color_sets_bg() {
        let chars: Vec<char> = "color #ff5733 here".chars().collect();
        let mut styles = vec![Style::default(); chars.len()];
        apply_hex_color_preview(&chars, &mut styles);
        assert_eq!(styles[6].bg, Some(Color::Rgb(0xff, 0x57, 0x33)));
        assert_eq!(styles[12].bg, Some(Color::Rgb(0xff, 0x57, 0x33)));
        assert_eq!(styles[0].bg, None);
        assert_eq!(styles[13].bg, None);
    }

    #[test]
    fn hex3_color_sets_bg() {
        let chars: Vec<char> = "#f00".chars().collect();
        let mut styles = vec![Style::default(); chars.len()];
        apply_hex_color_preview(&chars, &mut styles);
        assert_eq!(styles[0].bg, Some(Color::Rgb(0xff, 0x00, 0x00)));
        assert_eq!(styles[3].bg, Some(Color::Rgb(0xff, 0x00, 0x00)));
    }

    #[test]
    fn hex_color_contrast_fg_light_bg_gets_black() {
        assert_eq!(contrast_fg(255, 255, 255), Color::Black);
    }

    #[test]
    fn hex_color_contrast_fg_dark_bg_gets_white() {
        assert_eq!(contrast_fg(0, 0, 0), Color::White);
    }

    #[test]
    fn hex_color_no_false_positive_on_non_hex() {
        let chars: Vec<char> = "#zzzzzz".chars().collect();
        let mut styles = vec![Style::default(); chars.len()];
        apply_hex_color_preview(&chars, &mut styles);
        assert!(styles.iter().all(|s| s.bg.is_none()));
    }

    #[test]
    fn hex_color_multiple_on_same_line() {
        let chars: Vec<char> = "#000000 #ffffff".chars().collect();
        let mut styles = vec![Style::default(); chars.len()];
        apply_hex_color_preview(&chars, &mut styles);
        assert_eq!(styles[0].bg, Some(Color::Rgb(0, 0, 0)));
        assert_eq!(styles[8].bg, Some(Color::Rgb(255, 255, 255)));
    }

    // --- #574: highlights on a line with a concealed link ---

    use mae_core::{Buffer, SearchMatch, VisualType};
    use ratatui::{backend::TestBackend, Terminal};

    const LINK_LINE: &str = "Check [the docs](https://example.com/a/b/c) now";

    fn link_editor() -> Editor {
        let mut buf = Buffer::new();
        buf.insert_text_at(0, &format!("{LINK_LINE}\nnext\n"));
        buf.recompute_display_regions(true, false, 4);
        Editor::with_buffer(buf)
    }

    /// The text of screen row `y` whose cells carry `bg`.
    fn highlighted(editor: &Editor, y: u16, theme_key: &str) -> String {
        let bg = ts(editor, theme_key).bg.expect("theme bg");
        let mut term = Terminal::new(TestBackend::new(60, 5)).unwrap();
        term.draw(|f| {
            render_buffer(
                f,
                f.area(),
                &editor.buffers[0],
                editor.window_mgr.focused_window(),
                true,
                editor,
                None,
            )
        })
        .unwrap();
        let screen = term.backend().buffer();
        (0..60u16)
            .filter(|&x| screen[(x, y)].bg == bg)
            .map(|x| screen[(x, y)].symbol())
            .collect()
    }

    #[test]
    fn search_match_after_concealed_link_highlights_the_match() {
        let mut editor = link_editor();
        let start = LINK_LINE.find("now").unwrap();
        editor.search_state.matches = vec![SearchMatch {
            start,
            end: start + 3,
        }];
        editor.search_state.highlight_active = true;
        editor.window_mgr.focused_window_mut().cursor_col = start;
        assert_eq!(highlighted(&editor, 0, "ui.search.match"), "now");
    }

    #[test]
    fn visual_selection_after_concealed_link_highlights_the_selection() {
        let mut editor = link_editor();
        editor.mode = Mode::Visual(VisualType::Char);
        editor.vi.visual_anchor_row = 0;
        editor.vi.visual_anchor_col = LINK_LINE.find("now").unwrap();
        let win = editor.window_mgr.focused_window_mut();
        win.cursor_row = 1;
        win.cursor_col = 1;
        assert_eq!(highlighted(&editor, 0, "ui.selection"), "now");
        assert_eq!(highlighted(&editor, 1, "ui.selection"), "ne");
    }
}
