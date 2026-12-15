use mae_core::theme::{NamedColor, ThemeColor};
use mae_core::Editor;

pub fn execute_editor_state(editor: &Editor) -> Result<String, String> {
    let buf = editor.active_buffer();
    let info = serde_json::json!({
        "mode": format!("{:?}", editor.mode),
        "theme": editor.theme.name,
        "buffer_count": editor.buffers.len(),
        "window_count": editor.window_mgr.window_count(),
        "active_buffer": buf.name,
        "active_buffer_modified": buf.modified,
        "message_log_entries": editor.message_log.len(),
        "debug_session_active": editor.dap.state.is_some(),
        "debug_target": editor.dap.state.as_ref().map(|s| format!("{:?}", s.target)),
        "debug_panel_open": editor.buffers.iter().any(|b| b.kind == mae_core::buffer::BufferKind::Debug),
        "breakpoint_count": editor.dap.state.as_ref().map(|s| s.breakpoint_count()).unwrap_or(0),
        "command_count": editor.commands.len(),
        "renderer": editor.renderer_name,
        "git_branch": editor.git_branch,
        "project_root": editor.project.as_ref().map(|p| p.root.display().to_string()),
        "gui_cell_width": editor.gui_cell_width,
        "gui_cell_height": editor.gui_cell_height,
        "viewport_height": editor.viewport_height,
        "text_area_width": editor.text_area_width,
        "scrolloff": editor.scrolloff,
        "modules": editor.active_modules.iter().map(|m| &m.name).collect::<Vec<_>>(),
    });
    serde_json::to_string_pretty(&info).map_err(|e| e.to_string())
}

/// Per-window layout, plus a `shared_buffer_groups` roll-up flagging any
/// `buffer_idx` shown by more than one window. Two windows sharing a buffer
/// is sometimes intentional (a singleton browser like `*Help*`), but for a
/// per-node-identity buffer kind (`Kb`, since the per-window-buffer-bleed
/// fix) it's the anomaly this surfaces at a glance instead of requiring a
/// manual cross-reference against `list_buffers`' `window_ids`.
pub fn execute_window_layout(editor: &Editor) -> Result<String, String> {
    use std::collections::HashMap;

    let mut by_buffer_idx: HashMap<usize, Vec<u32>> = HashMap::new();
    let windows: Vec<serde_json::Value> = editor
        .window_mgr
        .iter_windows()
        .map(|win| {
            by_buffer_idx
                .entry(win.buffer_idx)
                .or_default()
                .push(win.id);
            let buf = editor.buffers.get(win.buffer_idx);
            let buf_name = buf.map(|b| b.name.as_str()).unwrap_or("<invalid>");
            let buffer_kind = buf.map(|b| format!("{:?}", b.kind));
            let kb_node_id = buf.and_then(|b| b.kb_view()).map(|v| v.current.clone());
            serde_json::json!({
                "window_id": win.id,
                "buffer_idx": win.buffer_idx,
                "buffer_name": buf_name,
                "buffer_kind": buffer_kind,
                "kb_node_id": kb_node_id,
                "cursor_row": win.cursor_row,
                "cursor_col": win.cursor_col,
                "scroll_offset": win.scroll_offset,
            })
        })
        .collect();

    let mut shared_buffer_groups: Vec<serde_json::Value> = by_buffer_idx
        .into_iter()
        .filter(|(_, window_ids)| window_ids.len() > 1)
        .map(|(buffer_idx, mut window_ids)| {
            window_ids.sort();
            serde_json::json!({ "buffer_idx": buffer_idx, "window_ids": window_ids })
        })
        .collect();
    shared_buffer_groups.sort_by_key(|g| g["buffer_idx"].as_u64());

    let out = serde_json::json!({
        "windows": windows,
        "shared_buffer_groups": shared_buffer_groups,
    });
    serde_json::to_string_pretty(&out).map_err(|e| e.to_string())
}

pub fn execute_command_list(editor: &Editor, args: &serde_json::Value) -> Result<String, String> {
    let format = args
        .get("format")
        .and_then(|v| v.as_str())
        .unwrap_or("full");
    // R8: agents called this with a `filter` and were refused. Case-insensitive
    // substring of the name or the doc; absent or empty lists every command.
    let filter = args
        .get("filter")
        .and_then(|v| v.as_str())
        .map(str::to_lowercase)
        .filter(|f| !f.is_empty());
    let all = editor.commands.list_commands();
    let listed: Vec<_> = all
        .iter()
        .filter(|cmd| {
            filter.as_deref().is_none_or(|f| {
                cmd.name.to_lowercase().contains(f) || cmd.doc.to_lowercase().contains(f)
            })
        })
        .collect();

    if format == "names" {
        // Compact output: just command names, one per line
        let names: Vec<&str> = listed.iter().map(|cmd| cmd.name.as_str()).collect();
        Ok(format!("{} commands:\n{}", names.len(), names.join("\n")))
    } else {
        let commands: Vec<serde_json::Value> = listed
            .iter()
            .map(|cmd| {
                serde_json::json!({
                    "name": cmd.name,
                    "doc": cmd.doc,
                    "source": format!("{:?}", cmd.source),
                })
            })
            .collect();
        serde_json::to_string_pretty(&commands).map_err(|e| e.to_string())
    }
}

pub fn execute_get_option(editor: &Editor, args: &serde_json::Value) -> Result<String, String> {
    let name = args.get("name").and_then(|v| v.as_str()).unwrap_or("all");
    if name == "all" || name.is_empty() {
        let options: Vec<serde_json::Value> = editor
            .option_registry
            .list()
            .iter()
            .filter_map(|def| {
                let (value, _) = editor.get_option(&def.name)?;
                Some(serde_json::json!({
                    "name": def.name,
                    "value": value,
                    "type": def.kind.to_string(),
                    "default": def.default_value,
                    "doc": def.doc,
                }))
            })
            .collect();
        serde_json::to_string_pretty(&options).map_err(|e| e.to_string())
    } else {
        let (value, def) = editor
            .get_option(name)
            .ok_or_else(|| format!("Unknown option: '{}'", name))?;
        let info = serde_json::json!({
            "name": def.name,
            "value": value,
            "type": def.kind.to_string(),
            "default": def.default_value,
            "doc": def.doc,
        });
        serde_json::to_string_pretty(&info).map_err(|e| e.to_string())
    }
}

pub fn execute_set_option(editor: &mut Editor, args: &serde_json::Value) -> Result<String, String> {
    let option = args
        .get("option")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'option' parameter")?;
    let value = args
        .get("value")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'value' parameter")?;
    let result = editor.set_option(option, value)?;
    // Optional `persist` param (WS6 cross-surface-parity): `:set-save` has been a
    // command-only feature since it landed — the MCP/AI surface could change an
    // option at runtime but never persist it, so an AI-driven config change silently
    // reverted on the next editor restart with no equivalent to the human's
    // `:set-save`. Mirrors `Editor::command`'s own "set-save" arm: apply, then persist.
    if args
        .get("persist")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
    {
        let persist_msg = editor.save_option_to_init(option)?;
        return Ok(format!("{result}\n{persist_msg}"));
    }
    Ok(result)
}

pub fn execute_debug_state(editor: &Editor) -> Result<String, String> {
    match &editor.dap.state {
        None => Ok("No active debug session".into()),
        Some(state) => {
            let threads: Vec<serde_json::Value> = state
                .threads
                .iter()
                .map(|t| {
                    serde_json::json!({
                        "id": t.id,
                        "name": t.name,
                        "stopped": t.stopped,
                    })
                })
                .collect();

            let frames: Vec<serde_json::Value> = state
                .stack_frames
                .iter()
                .map(|f| {
                    serde_json::json!({
                        "id": f.id,
                        "name": f.name,
                        "source": f.source,
                        "line": f.line,
                    })
                })
                .collect();

            let breakpoints: Vec<serde_json::Value> = state
                .breakpoints
                .iter()
                .flat_map(|(source, bps)| {
                    bps.iter().map(move |bp| {
                        serde_json::json!({
                            "id": bp.id,
                            "source": source,
                            "line": bp.line,
                            "verified": bp.verified,
                        })
                    })
                })
                .collect();

            // Include variables grouped by scope.
            let variables: serde_json::Value = state
                .variables
                .iter()
                .map(|(scope_name, vars)| {
                    let var_list: Vec<serde_json::Value> = vars
                        .iter()
                        .map(|v| {
                            serde_json::json!({
                                "name": v.name,
                                "value": v.value,
                                "type": v.var_type,
                                "variables_reference": v.variables_reference,
                            })
                        })
                        .collect();
                    (scope_name.clone(), serde_json::Value::Array(var_list))
                })
                .collect::<serde_json::Map<String, serde_json::Value>>()
                .into();

            // Include recent output (last 50 lines).
            let output_len = state.output_log.len();
            let output_start = output_len.saturating_sub(50);
            let recent_output: Vec<&str> = state.output_log[output_start..]
                .iter()
                .map(|s| s.as_str())
                .collect();

            let watches: Vec<serde_json::Value> = state
                .watch_expressions
                .iter()
                .map(|w| {
                    serde_json::json!({
                        "expression": w.expression,
                        "value": w.last_value,
                        "error": w.error,
                    })
                })
                .collect();

            let info = serde_json::json!({
                "target": format!("{:?}", state.target),
                "active_thread_id": state.active_thread_id,
                "last_stop_reason": state.last_stop_reason,
                "threads": threads,
                "stack_frames": frames,
                "scopes": state.scopes.iter().map(|s| &s.name).collect::<Vec<_>>(),
                "variables": variables,
                "breakpoints": breakpoints,
                "stopped_location": state.stopped_location,
                "output_log": recent_output,
                "watch_expressions": watches,
            });
            serde_json::to_string_pretty(&info).map_err(|e| e.to_string())
        }
    }
}

fn theme_color_to_json(color: &Option<ThemeColor>) -> serde_json::Value {
    match color {
        None => serde_json::Value::Null,
        Some(ThemeColor::Rgb(r, g, b)) => serde_json::json!({
            "type": "rgb",
            "r": r,
            "g": g,
            "b": b,
        }),
        Some(ThemeColor::Named(named)) => {
            let name = match named {
                NamedColor::Black => "Black",
                NamedColor::Red => "Red",
                NamedColor::Green => "Green",
                NamedColor::Yellow => "Yellow",
                NamedColor::Blue => "Blue",
                NamedColor::Magenta => "Magenta",
                NamedColor::Cyan => "Cyan",
                NamedColor::White => "White",
                NamedColor::DarkGray => "DarkGray",
                NamedColor::LightRed => "LightRed",
                NamedColor::LightGreen => "LightGreen",
                NamedColor::LightYellow => "LightYellow",
                NamedColor::LightBlue => "LightBlue",
                NamedColor::LightMagenta => "LightMagenta",
                NamedColor::LightCyan => "LightCyan",
                NamedColor::Gray => "Gray",
            };
            // Also resolve to concrete RGB so callers get actionable values.
            let (r, g, b) = mae_core::theme::Theme::resolve_to_rgb(&ThemeColor::Named(*named));
            serde_json::json!({
                "type": "named",
                "name": name,
                "r": r,
                "g": g,
                "b": b,
            })
        }
    }
}

pub fn execute_theme_inspect(editor: &Editor, args: &serde_json::Value) -> Result<String, String> {
    let key = args
        .get("key")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'key' parameter")?;
    let style = editor.theme.style(key);
    let info = serde_json::json!({
        "fg": theme_color_to_json(&style.fg),
        "bg": theme_color_to_json(&style.bg),
        "bold": style.bold,
        "italic": style.italic,
        "dim": style.dim,
        "underline": style.underline,
    });
    serde_json::to_string_pretty(&info).map_err(|e| e.to_string())
}

pub fn execute_shell_scrollback(
    editor: &Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let buf_idx = args
        .get("buffer_index")
        .and_then(|v| v.as_u64())
        .map(|v| v as usize)
        .unwrap_or_else(|| editor.active_buffer_idx());
    let offset = args.get("offset").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
    let lines = args.get("lines").and_then(|v| v.as_u64()).unwrap_or(50) as usize;

    let viewport = editor
        .shell
        .viewports
        .get(&buf_idx)
        .ok_or_else(|| format!("No shell viewport data for buffer index {}", buf_idx))?;

    if viewport.is_empty() {
        return Ok(String::new());
    }

    let total = viewport.len();
    let start = total.saturating_sub(offset + lines);
    let end = total.saturating_sub(offset);
    let slice = &viewport[start..end];
    Ok(slice.join("\n"))
}

pub fn execute_mouse_event(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let event_type = args
        .get("event_type")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'event_type' parameter")?;

    match event_type {
        "scroll" => {
            let delta = args.get("delta").and_then(|v| v.as_i64()).unwrap_or(0) as i16;
            editor.handle_mouse_scroll(delta);
            Ok("ok".into())
        }
        "click" => {
            let row = args.get("row").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let col = args.get("col").and_then(|v| v.as_u64()).unwrap_or(0) as usize;
            let button = match args
                .get("button")
                .and_then(|v| v.as_str())
                .unwrap_or("left")
            {
                "right" => mae_core::MouseButton::Right,
                "middle" => mae_core::MouseButton::Middle,
                _ => mae_core::MouseButton::Left,
            };
            editor.handle_mouse_click(row, col, button);
            Ok("ok".into())
        }
        other => Err(format!(
            "Unknown event_type '{}': expected 'scroll' or 'click'",
            other
        )),
    }
}

pub fn execute_event_recording(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let action = args
        .get("action")
        .and_then(|v| v.as_str())
        .unwrap_or("status");

    match action {
        "start" => {
            editor.event_recorder.start_recording();
            Ok("Recording started".into())
        }
        "stop" => {
            editor.event_recorder.stop_recording();
            Ok(format!(
                "Recording stopped ({} events)",
                editor.event_recorder.event_count()
            ))
        }
        "status" => {
            let status = serde_json::json!({
                "recording": editor.event_recorder.is_recording(),
                "event_count": editor.event_recorder.event_count(),
                "duration_us": editor.event_recorder.duration_us(),
            });
            serde_json::to_string_pretty(&status).map_err(|e| e.to_string())
        }
        "dump" => {
            let last_n = args.get("last_n").and_then(|v| v.as_u64()).unwrap_or(50) as usize;
            Ok(editor.event_recorder.dump_json(last_n))
        }
        other => Err(format!(
            "Unknown action: '{}'. Use: start, stop, status, dump",
            other
        )),
    }
}

pub fn execute_render_inspect(editor: &Editor, args: &serde_json::Value) -> Result<String, String> {
    let _row = args
        .get("row")
        .and_then(|v| v.as_u64())
        .ok_or("Missing 'row' parameter")? as usize;
    let _col = args
        .get("col")
        .and_then(|v| v.as_u64())
        .ok_or("Missing 'col' parameter")? as usize;

    // Window rects are computed at render time from a total area we don't store.
    // For single-window layouts (the common case), the focused window covers
    // the entire content area. For splits, we report the focused window since
    // we cannot resolve exact coordinates without the render area.
    let win = editor.window_mgr.focused_window();
    let buf = editor.buffers.get(win.buffer_idx);
    let (buffer_name, buffer_kind) = match buf {
        Some(b) => (
            serde_json::Value::String(b.name.clone()),
            format!("{:?}", b.kind),
        ),
        None => (serde_json::Value::Null, "Unknown".into()),
    };

    let style = editor.theme.style("ui.text");
    let info = serde_json::json!({
        "buffer_name": buffer_name,
        "buffer_kind": buffer_kind,
        "theme_fg": theme_color_to_json(&style.fg),
        "theme_bg": theme_color_to_json(&style.bg),
    });
    serde_json::to_string_pretty(&info).map_err(|e| e.to_string())
}

pub fn execute_trigger_hook(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let hook_name = args
        .get("hook_name")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'hook_name' parameter")?;

    editor.fire_hook(hook_name);
    Ok(format!("Hook '{}' triggered", hook_name))
}

pub fn execute_org_cycle(editor: &mut Editor) -> Result<String, String> {
    Ok(editor.org_cycle())
}

pub fn execute_org_todo_cycle(
    editor: &mut Editor,
    _args: &serde_json::Value,
) -> Result<String, String> {
    Ok(editor.org_todo_cycle())
}

pub fn execute_org_open_link(editor: &mut Editor) -> Result<String, String> {
    Ok(editor.org_open_link())
}

pub fn execute_babel_execute(editor: &mut Editor) -> Result<String, String> {
    // AI/MCP path (#269, #304) — direct passthrough, not interactive: a
    // block needing confirmation is refused outright (no dialog, no
    // silent allow), never sampled from a shared status field.
    editor.babel_execute(false)
}

pub fn execute_babel_tangle(editor: &mut Editor) -> Result<String, String> {
    Ok(editor.babel_tangle())
}

pub fn execute_org_export(editor: &mut Editor, args: &serde_json::Value) -> Result<String, String> {
    let format = args
        .get("format")
        .and_then(|v| v.as_str())
        .unwrap_or("html");
    match format {
        "html" => Ok(editor.org_export_html()),
        "markdown" | "md" => Ok(editor.org_export_markdown()),
        _ => Err(format!("Unknown export format: {}", format)),
    }
}

pub fn execute_kb_instances(editor: &mut Editor) -> Result<String, String> {
    Ok(editor.kb_instances())
}

pub fn execute_visual_buffer_add_rect(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    use mae_core::visual_buffer::VisualElement;

    let x = args
        .get("x")
        .and_then(|v| v.as_f64())
        .ok_or("Missing 'x'")? as f32;
    let y = args
        .get("y")
        .and_then(|v| v.as_f64())
        .ok_or("Missing 'y'")? as f32;
    let w = args
        .get("w")
        .and_then(|v| v.as_f64())
        .ok_or("Missing 'w'")? as f32;
    let h = args
        .get("h")
        .and_then(|v| v.as_f64())
        .ok_or("Missing 'h'")? as f32;
    let fill = args
        .get("fill")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let stroke = args
        .get("stroke")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let buf_idx = editor.active_buffer_idx();
    ensure_visual_buffer(editor, buf_idx)?;

    if let Some(vb) = editor.buffers[buf_idx].visual_mut() {
        vb.add(VisualElement::Rect {
            x,
            y,
            w,
            h,
            fill,
            stroke,
        });
        Ok(format!("Added rectangle at ({}, {})", x, y))
    } else {
        Err("Visual state missing".into())
    }
}

pub fn execute_visual_buffer_add_line(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    use mae_core::visual_buffer::VisualElement;

    let x1 = args
        .get("x1")
        .and_then(|v| v.as_f64())
        .ok_or("Missing 'x1'")? as f32;
    let y1 = args
        .get("y1")
        .and_then(|v| v.as_f64())
        .ok_or("Missing 'y1'")? as f32;
    let x2 = args
        .get("x2")
        .and_then(|v| v.as_f64())
        .ok_or("Missing 'x2'")? as f32;
    let y2 = args
        .get("y2")
        .and_then(|v| v.as_f64())
        .ok_or("Missing 'y2'")? as f32;
    let color = args
        .get("color")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'color'")?
        .to_string();
    let thickness = args
        .get("thickness")
        .and_then(|v| v.as_f64())
        .unwrap_or(1.0) as f32;

    let buf_idx = editor.active_buffer_idx();
    ensure_visual_buffer(editor, buf_idx)?;

    if let Some(vb) = editor.buffers[buf_idx].visual_mut() {
        vb.add(VisualElement::Line {
            x1,
            y1,
            x2,
            y2,
            color,
            thickness,
            dashed: false,
            alpha: 1.0,
        });
        Ok(format!(
            "Added line from ({}, {}) to ({}, {})",
            x1, y1, x2, y2
        ))
    } else {
        Err("Visual state missing".into())
    }
}

pub fn execute_visual_buffer_add_circle(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    use mae_core::visual_buffer::VisualElement;

    let cx = args
        .get("cx")
        .and_then(|v| v.as_f64())
        .ok_or("Missing 'cx'")? as f32;
    let cy = args
        .get("cy")
        .and_then(|v| v.as_f64())
        .ok_or("Missing 'cy'")? as f32;
    let r = args
        .get("r")
        .and_then(|v| v.as_f64())
        .ok_or("Missing 'r'")? as f32;
    let fill = args
        .get("fill")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());
    let stroke = args
        .get("stroke")
        .and_then(|v| v.as_str())
        .map(|s| s.to_string());

    let buf_idx = editor.active_buffer_idx();
    ensure_visual_buffer(editor, buf_idx)?;

    if let Some(vb) = editor.buffers[buf_idx].visual_mut() {
        vb.add(VisualElement::Circle {
            cx,
            cy,
            r,
            fill,
            stroke,
        });
        Ok(format!("Added circle at ({}, {})", cx, cy))
    } else {
        Err("Visual state missing".into())
    }
}

pub fn execute_visual_buffer_add_text(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    use mae_core::visual_buffer::VisualElement;

    let x = args
        .get("x")
        .and_then(|v| v.as_f64())
        .ok_or("Missing 'x'")? as f32;
    let y = args
        .get("y")
        .and_then(|v| v.as_f64())
        .ok_or("Missing 'y'")? as f32;
    let text = args
        .get("text")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'text'")?
        .to_string();
    let font_size = args
        .get("font_size")
        .and_then(|v| v.as_f64())
        .ok_or("Missing 'font_size'")? as f32;
    let color = args
        .get("color")
        .and_then(|v| v.as_str())
        .ok_or("Missing 'color'")?
        .to_string();

    let buf_idx = editor.active_buffer_idx();
    ensure_visual_buffer(editor, buf_idx)?;

    if let Some(vb) = editor.buffers[buf_idx].visual_mut() {
        vb.add(VisualElement::Text {
            x,
            y,
            text,
            font_size,
            color,
            rotation_degrees: 0.0,
            right_align: false,
        });
        Ok(format!("Added text at ({}, {})", x, y))
    } else {
        Err("Visual state missing".into())
    }
}

fn ensure_visual_buffer(editor: &mut Editor, buf_idx: usize) -> Result<(), String> {
    if editor.buffers[buf_idx].kind != mae_core::BufferKind::Visual {
        // Auto-convert current buffer to visual if it's a scratch buffer
        if (editor.buffers[buf_idx].name == "[scratch]" || editor.buffers[buf_idx].name == "*AI*")
            && !editor.buffers[buf_idx].modified
        {
            editor.buffers[buf_idx].kind = mae_core::BufferKind::Visual;
            editor.buffers[buf_idx].view = mae_core::buffer_view::BufferView::Visual(Box::new(
                mae_core::visual_buffer::VisualBuffer::new(),
            ));
        } else {
            return Err("Active buffer is not a visual buffer".into());
        }
    }
    Ok(())
}

pub fn execute_visual_buffer_clear(editor: &mut Editor) -> Result<String, String> {
    let buf_idx = editor.active_buffer_idx();
    if let Some(vb) = editor.buffers[buf_idx].visual_mut() {
        vb.clear();
        Ok("Visual buffer cleared".into())
    } else {
        Err("Active buffer is not a visual buffer".into())
    }
}

pub fn execute_read_messages(editor: &Editor, args: &serde_json::Value) -> Result<String, String> {
    let last_n = args.get("last_n").and_then(|v| v.as_u64()).unwrap_or(30) as usize;
    let min_level = match args.get("level").and_then(|v| v.as_str()).unwrap_or("info") {
        "error" => mae_core::MessageLevel::Error,
        "warn" => mae_core::MessageLevel::Warn,
        "debug" => mae_core::MessageLevel::Debug,
        "trace" => mae_core::MessageLevel::Trace,
        _ => mae_core::MessageLevel::Info,
    };
    let entries = editor.message_log.entries_filtered(min_level);
    let start = entries.len().saturating_sub(last_n);
    let lines: Vec<String> = entries[start..]
        .iter()
        .map(|e| format!("[{}] [{}] {}", e.level, e.target, e.message))
        .collect();
    if lines.is_empty() {
        Ok("(no messages)".into())
    } else {
        Ok(lines.join("\n"))
    }
}

/// ADR-024: list outstanding + recently-resolved notifications as JSON.
pub fn execute_notifications_list(editor: &Editor) -> Result<String, String> {
    let items: Vec<serde_json::Value> = editor
        .notifications
        .active_sorted()
        .iter()
        .map(|n| {
            serde_json::json!({
                "id": n.id,
                "severity": n.severity.as_str(),
                "source": n.source,
                "title": n.title,
                "body": n.body,
                "resolved": n.resolved.is_some(),
                "actions": n.actions.iter().enumerate()
                    .map(|(i, a)| serde_json::json!({ "index": i, "label": a.label }))
                    .collect::<Vec<_>>(),
            })
        })
        .collect();
    let out = serde_json::json!({
        "outstanding": editor.notifications.outstanding_count(),
        "notifications": items,
    });
    serde_json::to_string_pretty(&out).map_err(|e| e.to_string())
}

/// ADR-024: resolve a notification — run an action by index, or dismiss it.
pub fn execute_notify_resolve(
    editor: &mut Editor,
    args: &serde_json::Value,
) -> Result<String, String> {
    let id = args
        .get("id")
        .and_then(|v| v.as_u64())
        .ok_or("Missing required 'id' parameter")?;
    if let Some(action) = args.get("action").and_then(|v| v.as_u64()) {
        if editor.notify_run_action(id, action as usize) {
            Ok(serde_json::json!({ "id": id, "action": action, "ran": true }).to_string())
        } else {
            Err(format!("notification {id} has no action at index {action}"))
        }
    } else {
        let dismissed = editor.dismiss_notification(id);
        Ok(serde_json::json!({ "id": id, "dismissed": dismissed }).to_string())
    }
}

pub fn execute_editor_save_state(editor: &mut Editor) -> Result<String, String> {
    let depth = editor.save_state();
    let buf_names: Vec<&str> = editor.buffers.iter().map(|b| b.name.as_str()).collect();
    let info = serde_json::json!({
        "stack_depth": depth,
        "saved_buffers": buf_names,
        "window_count": editor.window_mgr.window_count(),
        "focused_buffer": editor.active_buffer().name,
    });
    serde_json::to_string_pretty(&info).map_err(|e| e.to_string())
}

pub fn execute_editor_restore_state(editor: &mut Editor) -> Result<String, String> {
    editor.restore_state()
}

/// Audit the editor configuration and return structured JSON with status and issues.
pub fn execute_audit_configuration(editor: &Editor) -> Result<String, String> {
    fn on_path(cmd: &str) -> bool {
        std::process::Command::new("which")
            .arg(cmd)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    }

    let mut issues = Vec::new();

    // AI Agent
    let ai_cmd = if editor.ai.editor_name.is_empty() {
        "claude".to_string()
    } else {
        editor.ai.editor_name.clone()
    };
    let ai_agent_found = on_path(&ai_cmd);
    if !ai_agent_found {
        issues.push(format!("AI Agent command '{}' not found on PATH", ai_cmd));
    }

    // AI Chat
    let provider = if editor.ai.provider.is_empty() {
        String::new()
    } else {
        editor.ai.provider.clone()
    };
    let model = editor.ai.model.clone();

    let (api_key_set, api_key_source) = match provider.as_str() {
        "claude" if std::env::var("ANTHROPIC_API_KEY").is_ok() => {
            (true, "env:ANTHROPIC_API_KEY".to_string())
        }
        "openai" if std::env::var("OPENAI_API_KEY").is_ok() => {
            (true, "env:OPENAI_API_KEY".to_string())
        }
        "gemini" if std::env::var("GEMINI_API_KEY").is_ok() => {
            (true, "env:GEMINI_API_KEY".to_string())
        }
        "deepseek" if std::env::var("DEEPSEEK_API_KEY").is_ok() => {
            (true, "env:DEEPSEEK_API_KEY".to_string())
        }
        _ if !editor.ai.api_key_command.is_empty() => {
            (true, format!("command:{}", editor.ai.api_key_command))
        }
        _ => (false, String::new()),
    };
    if !provider.is_empty() && !api_key_set {
        issues.push(format!(
            "AI Chat provider '{}' configured but no API key found",
            provider
        ));
    }

    // LSP servers
    let lsp_servers = [
        ("rust", "rust-analyzer"),
        ("python", "pyright"),
        ("typescript", "typescript-language-server"),
        ("go", "gopls"),
    ];
    let lsp_json: Vec<serde_json::Value> = lsp_servers
        .iter()
        .map(|(lang, cmd)| {
            let found = on_path(cmd);
            if !found {
                issues.push(format!("LSP server '{}' ({}) not found on PATH", cmd, lang));
            }
            serde_json::json!({
                "language": lang,
                "command": cmd,
                "binary_found": found,
            })
        })
        .collect();

    // DAP adapters
    let dap_adapters = [
        ("lldb-dap", "lldb"),
        ("codelldb", "CodeLLDB (C/C++/Rust alt)"),
        ("debugpy", "pip install debugpy"),
    ];
    let dap_json: Vec<serde_json::Value> = dap_adapters
        .iter()
        .map(|(cmd, install_hint)| {
            let found = on_path(cmd);
            if !found {
                issues.push(format!(
                    "DAP adapter '{}' not found — install with: {}",
                    cmd, install_hint
                ));
            }
            serde_json::json!({
                "name": cmd,
                "binary_found": found,
            })
        })
        .collect();

    // Init files
    let user_config_dir = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|h| std::path::PathBuf::from(h).join(".config"))
        });
    let mut init_files = Vec::new();
    if let Some(ref dir) = user_config_dir {
        let p = dir.join("mae").join("init.scm");
        let exists = p.exists();
        init_files.push(serde_json::json!({
            "path": p.display().to_string(),
            "exists": exists,
        }));
    }
    if let Ok(cwd) = std::env::current_dir() {
        let p = cwd.join(".mae").join("init.scm");
        let exists = p.exists();
        init_files.push(serde_json::json!({
            "path": p.display().to_string(),
            "exists": exists,
        }));
    }

    // Modified options
    let mut options_modified = Vec::new();
    for def in editor.option_registry.list() {
        if let Some((val, _)) = editor.get_option(&def.name) {
            if val != def.default_value.as_ref() {
                options_modified.push(def.name.to_string());
            }
        }
    }

    // Prompt tier (auto-detected from model)
    let prompt_tier = crate::context_limits::tier(&model).as_str();

    // Display policy rules
    let display_policy: std::collections::HashMap<String, String> = [
        mae_core::BufferKind::Text,
        mae_core::BufferKind::Diff,
        mae_core::BufferKind::Kb,
        mae_core::BufferKind::Messages,
        mae_core::BufferKind::Shell,
        mae_core::BufferKind::Debug,
        mae_core::BufferKind::FileTree,
        mae_core::BufferKind::GitStatus,
        mae_core::BufferKind::Dashboard,
        mae_core::BufferKind::Visual,
        mae_core::BufferKind::Preview,
        mae_core::BufferKind::Conversation,
        mae_core::BufferKind::Agenda,
        mae_core::BufferKind::Demo,
    ]
    .iter()
    .map(|kind| {
        let action = editor.display_policy.action_for(*kind);
        (
            format!("{:?}", kind),
            mae_core::display_policy::action_to_string(&action),
        )
    })
    .collect();

    // Modules
    let modules_json: Vec<serde_json::Value> = editor
        .active_modules
        .iter()
        .map(|m| {
            serde_json::json!({
                "name": m.name,
                "version": m.version,
                "status": m.status,
                "category": m.category,
            })
        })
        .collect();

    // Collaboration
    let collab_addr = editor.collab.server_address.clone();
    let collab_auto = editor.collab.auto_connect;
    let collab_configured =
        collab_auto || !matches!(editor.collab.status, mae_core::CollabStatus::Off);
    let collab_status_str = editor.collab.status.as_str();
    let daemon_found = on_path("mae-daemon");
    if collab_auto && !daemon_found {
        issues.push(
            "collab_auto_connect is true but mae-daemon binary not found on PATH".to_string(),
        );
    }

    // Agent shell startup-file environment diff: what would `.bashrc`/
    // `.zshrc` etc. add or change for the open-ai-agent shell, versus what
    // this process already sees ambiently. Turns "why doesn't my agent
    // shell have the right env" (e.g. an auth token only set in shell
    // startup files) into a concrete, data-backed diff instead of guesswork.
    let agent_shell_path = mae_shell::resolve_user_shell();
    let ambient_env: std::collections::HashMap<String, String> = std::env::vars().collect();
    let (
        agent_shell_probe_ok,
        agent_shell_probe_error,
        added_by_shell_startup,
        changed_by_shell_startup,
    ) = match mae_shell::probe_login_shell_env(&agent_shell_path) {
        Ok(login_env) => {
            let (added, changed) = mae_shell::diff_envs(&ambient_env, &login_env);
            (true, None, added, changed)
        }
        Err(e) => (false, Some(e), Vec::new(), Vec::new()),
    };

    // Setup status for AI agent guidance
    let ai_configured = !provider.is_empty() && (api_key_set || provider == "ollama");
    let kb_notes_dir_set = editor.kb.notes_dir.is_some();
    let daemon_enabled = editor.kb.daemon_enabled;
    let theme_customized = editor.theme.name != "default";

    let mut unconfigured: Vec<&str> = Vec::new();
    let mut suggested_commands: Vec<&str> = Vec::new();
    if !ai_configured {
        unconfigured.push("ai");
        suggested_commands.push(":setup-ai");
    }
    if !collab_configured {
        unconfigured.push("collab");
        suggested_commands.push(":setup-collab");
    }
    if !kb_notes_dir_set {
        unconfigured.push("kb_notes");
        suggested_commands.push(":setup-kb");
    }
    if !daemon_enabled {
        unconfigured.push("daemon");
        suggested_commands.push(":setup-daemon");
    }

    let ai_key_method = if api_key_set {
        if api_key_source.starts_with("env:") {
            "env_var"
        } else if api_key_source.starts_with("command:") {
            "key_command"
        } else {
            "config"
        }
    } else {
        "none"
    };

    // Guidance KB (system-KB split). Reported here because a missing or
    // misconfigured guidance corpus is otherwise SILENT: the reader returns
    // `None` for four different reasons and nothing distinguishes them, so an
    // AI peer can run with no standing practices and nobody finds out. That
    // already happened once undetected — see `ai_guidance_kb`'s `@ai-caution`.
    //
    // `mae --check-config --report` calls this function, so the check reaches
    // the CLI for free rather than needing its own copy.
    let guidance_status = editor
        .mae_data_dir()
        .map(|d| crate::guidance::diagnose_guidance_kb(&d, &editor.ai_guidance_kb));
    let guidance_json = match &guidance_status {
        None => serde_json::json!({
            "configured": editor.ai_guidance_kb,
            "status": "unknown",
            "detail": "could not resolve MAE's data directory",
        }),
        Some(st) => {
            if let Some(problem) = st.problem_summary() {
                issues.push(problem);
            }
            serde_json::json!({
                "configured": editor.ai_guidance_kb,
                "status": match st {
                    crate::guidance::GuidanceStatus::Ok { .. } => "ok",
                    crate::guidance::GuidanceStatus::Unset => "unset",
                    crate::guidance::GuidanceStatus::Unresolvable { .. } => "unresolvable",
                    crate::guidance::GuidanceStatus::StoreMissing { .. } => "store_missing",
                    crate::guidance::GuidanceStatus::StoreUnopenable { .. } => "store_unopenable",
                    crate::guidance::GuidanceStatus::NoIndexNode { .. } => "no_index_node",
                },
                "chars": match st {
                    crate::guidance::GuidanceStatus::Ok { chars } => Some(*chars),
                    _ => None,
                },
                "is_problem": st.is_problem(),
            })
        }
    };

    let report = serde_json::json!({
        "ai_agent": {
            "command": ai_cmd,
            "binary_found": ai_agent_found,
        },
        "agent_shell_env": {
            "login_wrap_enabled": editor.ai.agent_login_shell,
            "shell": agent_shell_path,
            "probe_succeeded": agent_shell_probe_ok,
            "probe_error": agent_shell_probe_error,
            "added_by_shell_startup": added_by_shell_startup.iter().map(|(k, v)| serde_json::json!({"key": k, "value": v})).collect::<Vec<_>>(),
            "changed_by_shell_startup": changed_by_shell_startup.iter().map(|(k, v)| serde_json::json!({"key": k, "value": v})).collect::<Vec<_>>(),
        },
        "ai_chat": {
            "provider": provider,
            "model": model,
            "api_key_set": api_key_set,
            "api_key_source": api_key_source,
            "prompt_tier": prompt_tier,
        },
        "lsp_servers": lsp_json,
        "dap_adapters": dap_json,
        "collaboration": {
            "configured": collab_configured,
            "server_address": collab_addr,
            "auto_connect": collab_auto,
            "status": collab_status_str,
            "synced_docs": editor.collab.synced_docs,
            "daemon_binary_found": daemon_found,
        },
        "guidance_kb": guidance_json,
        "init_files": init_files,
        "modules": modules_json,
        "options_modified": options_modified,
        "display_policy": display_policy,
        "setup_status": {
            "ai_configured": ai_configured,
            "ai_key_method": ai_key_method,
            "collab_configured": collab_configured,
            "kb_notes_dir_set": kb_notes_dir_set,
            "daemon_enabled": daemon_enabled,
            "theme_customized": theme_customized,
            "unconfigured": unconfigured,
            "suggested_commands": suggested_commands,
        },
        "issues": issues,
    });

    serde_json::to_string_pretty(&report).map_err(|e| e.to_string())
}

pub fn execute_list_modules(editor: &Editor) -> Result<String, String> {
    let modules: Vec<serde_json::Value> = editor
        .active_modules
        .iter()
        .map(|m| {
            serde_json::json!({
                "name": m.name,
                "version": m.version,
                "status": m.status,
                "category": m.category,
                "description": m.description,
                "commands": m.commands,
                "options": m.options,
                "flags": m.flags.iter().map(|(k, v)| serde_json::json!({"name": k, "doc": v})).collect::<Vec<_>>(),
                "path": m.path,
            })
        })
        .collect();
    if modules.is_empty() {
        Ok("{\"modules\": [], \"count\": 0}".into())
    } else {
        let result = serde_json::json!({
            "modules": modules,
            "count": modules.len(),
        });
        serde_json::to_string_pretty(&result).map_err(|e| e.to_string())
    }
}

pub fn execute_pkg_command(editor: &mut Editor, command: &str) -> Result<String, String> {
    // Package management runs git commands — queue as a pending operation.
    // The binary crate drains these in the event loop where async I/O is available.
    let action = match command {
        "pkg_sync" => "sync",
        "pkg_upgrade" => "upgrade",
        "pkg_doctor" => "doctor",
        _ => return Err(format!("Unknown pkg command: {}", command)),
    };
    editor.pending_pkg_commands.push(action.to_string());
    Ok(format!(
        "Package {} queued — restart to apply changes",
        action
    ))
}

pub fn execute_keymap_query(editor: &Editor, args: &serde_json::Value) -> Result<String, String> {
    let keymap = args.get("keymap").and_then(|v| v.as_str());
    let command = args.get("command").and_then(|v| v.as_str());
    let prefix = args.get("prefix").and_then(|v| v.as_str());

    let results = editor.query_keybindings(keymap, command, prefix);
    let bindings: Vec<serde_json::Value> = results
        .into_iter()
        .map(|(key, cmd, km)| {
            serde_json::json!({
                "key": key,
                "command": cmd,
                "keymap": km,
            })
        })
        .collect();
    let output = serde_json::json!({
        "bindings": bindings,
        "count": bindings.len(),
    });
    serde_json::to_string_pretty(&output).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// R8: `filter` narrows the list by name or doc, case-insensitively, in
    /// both formats; a filter matching nothing lists nothing rather than all.
    #[test]
    fn command_list_filter_narrows_by_name_or_doc() {
        let editor = Editor::new();
        let total = editor.commands.list_commands().len();
        let names = execute_command_list(
            &editor,
            &serde_json::json!({"format": "names", "filter": "SAVE"}),
        )
        .unwrap();
        let listed: Vec<&str> = names.lines().skip(1).collect();
        assert!(listed.contains(&"save"), "{names}");
        assert!(listed.len() < total, "{} of {total}", listed.len());
        assert!(listed.iter().all(|n| {
            let doc = &editor.commands.get(n).unwrap().doc;
            n.contains("save") || doc.to_lowercase().contains("save")
        }));
        let full: Vec<serde_json::Value> = serde_json::from_str(
            &execute_command_list(&editor, &serde_json::json!({"filter": "save"})).unwrap(),
        )
        .unwrap();
        assert_eq!(full.len(), listed.len());
        let none = execute_command_list(
            &editor,
            &serde_json::json!({"format": "names", "filter": "zz-no-such-command-zz"}),
        )
        .unwrap();
        assert_eq!(none.trim_end(), "0 commands:");
    }

    // --- #304: wrappers reflect the command's own outcome, not status_msg ---

    #[test]
    fn execute_org_todo_cycle_reflects_own_outcome_not_clobbered_status() {
        let mut editor = Editor::new();
        editor.buffers[0].insert_text_at(0, "* Heading\nBody\n");
        editor.window_mgr.focused_window_mut().cursor_row = 0;
        let result = execute_org_todo_cycle(&mut editor, &serde_json::json!({})).unwrap();
        // Deliberately clobber status_msg AFTER the wrapper already
        // returned — proves the returned value isn't a lazy read of a
        // shared field that anything else could still stomp on.
        editor.set_status("unrelated clobbering status");
        assert!(
            result.contains("TODO"),
            "expected TODO in outcome, got: {}",
            result
        );
        assert_ne!(result, "unrelated clobbering status");
    }

    #[test]
    fn execute_org_todo_cycle_on_non_heading_reports_accurately_not_stale() {
        // Regression: previously a non-heading line never called
        // `set_status` at all, so the wrapper returned whatever was stale
        // in `status_msg` from some unrelated prior action.
        let mut editor = Editor::new();
        editor.buffers[0].insert_text_at(0, "just plain text\n");
        editor.set_status("stale from something else");
        let result = execute_org_todo_cycle(&mut editor, &serde_json::json!({})).unwrap();
        assert_eq!(result, "Not a heading");
    }

    #[test]
    fn execute_babel_tangle_returns_outcome_specific_message() {
        let mut editor = Editor::new();
        editor.buffers[0].insert_text_at(0, "no blocks here\n");
        editor.set_status("stale from something else");
        let result = execute_babel_tangle(&mut editor).unwrap();
        assert!(result.contains("No blocks with :tangle directive"));
    }

    #[test]
    fn execute_org_export_rejects_unknown_format() {
        let mut editor = Editor::new();
        let result = execute_org_export(&mut editor, &serde_json::json!({"format": "bogus"}));
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("Unknown export format"));
    }

    #[test]
    fn audit_configuration_returns_valid_json() {
        let editor = Editor::new();
        let result = execute_audit_configuration(&editor);
        assert!(result.is_ok(), "audit_configuration should succeed");
        let json: serde_json::Value =
            serde_json::from_str(&result.unwrap()).expect("should be valid JSON");
        assert!(json.get("ai_agent").is_some());
        assert!(json.get("ai_chat").is_some());
        assert!(json.get("lsp_servers").is_some());
        assert!(json.get("dap_adapters").is_some());
        assert!(json.get("collaboration").is_some());
        assert!(json.get("init_files").is_some());
        assert!(json.get("options_modified").is_some());
        assert!(json.get("issues").is_some());
        // Verify collaboration section structure
        let collab = &json["collaboration"];
        assert!(collab.get("configured").is_some());
        assert!(collab.get("server_address").is_some());
        assert!(collab.get("auto_connect").is_some());
        assert!(collab.get("status").is_some());
        assert!(collab.get("synced_docs").is_some());
    }

    #[test]
    fn audit_configuration_issues_populated() {
        let editor = Editor::new();
        let result = execute_audit_configuration(&editor).unwrap();
        let json: serde_json::Value = serde_json::from_str(&result).unwrap();
        let issues = json["issues"].as_array().unwrap();
        // At minimum, some LSP servers or DAP adapters won't be on PATH in test env
        // The issues array should exist and be an array (may or may not be empty)
        assert!(json["issues"].is_array());
        // lsp_servers should have entries
        let lsp = json["lsp_servers"].as_array().unwrap();
        assert!(lsp.len() >= 4, "should list at least 4 LSP servers");
        let _ = issues; // suppress unused
    }

    #[test]
    fn audit_configuration_includes_agent_shell_env_section() {
        let mut editor = Editor::new();
        let result = execute_audit_configuration(&editor).unwrap();
        let json: serde_json::Value = serde_json::from_str(&result).unwrap();
        let section = json
            .get("agent_shell_env")
            .expect("agent_shell_env section must be present");
        assert_eq!(section["login_wrap_enabled"], true);
        assert!(section.get("shell").is_some());
        assert!(section.get("probe_succeeded").is_some());
        assert!(section["added_by_shell_startup"].is_array());
        assert!(section["changed_by_shell_startup"].is_array());

        editor.ai.agent_login_shell = false;
        let result = execute_audit_configuration(&editor).unwrap();
        let json: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(json["agent_shell_env"]["login_wrap_enabled"], false);
    }

    #[test]
    fn audit_configuration_is_readonly_tier() {
        use crate::tools::{classify_tool_tier, ToolTier};
        assert_eq!(
            classify_tool_tier("audit_configuration"),
            ToolTier::Core,
            "audit_configuration should be Core tier"
        );
    }

    #[test]
    fn audit_configuration_includes_modules() {
        let mut editor = Editor::new();
        editor.active_modules.push(mae_core::editor::ModuleInfo {
            name: "test-mod".into(),
            version: "0.1.0".into(),
            status: "loaded".into(),
            category: "editor".into(),
            ..Default::default()
        });
        let result = execute_audit_configuration(&editor).unwrap();
        let json: serde_json::Value = serde_json::from_str(&result).unwrap();
        let modules = json["modules"].as_array().unwrap();
        assert_eq!(modules.len(), 1);
        assert_eq!(modules[0]["name"], "test-mod");
        assert_eq!(modules[0]["status"], "loaded");
    }

    #[test]
    fn editor_state_includes_modules() {
        let mut editor = Editor::new();
        editor.active_modules.push(mae_core::editor::ModuleInfo {
            name: "surround".into(),
            ..Default::default()
        });
        let result = execute_editor_state(&editor).unwrap();
        let json: serde_json::Value = serde_json::from_str(&result).unwrap();
        let mods = json["modules"].as_array().unwrap();
        assert_eq!(mods.len(), 1);
        assert_eq!(mods[0], "surround");
    }

    #[test]
    fn list_modules_returns_structured_json() {
        let mut editor = Editor::new();
        editor.active_modules.push(mae_core::editor::ModuleInfo {
            name: "dashboard".into(),
            version: "0.2.0".into(),
            status: "loaded".into(),
            category: "ui".into(),
            description: "Startup dashboard".into(),
            commands: vec!["dashboard".into()],
            ..Default::default()
        });
        let result = execute_list_modules(&editor).unwrap();
        let json: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(json["count"], 1);
        let m = &json["modules"][0];
        assert_eq!(m["name"], "dashboard");
        assert_eq!(m["category"], "ui");
        assert!(!m["commands"].as_array().unwrap().is_empty());
    }

    #[test]
    fn list_modules_empty_when_no_modules() {
        let editor = Editor::new();
        let result = execute_list_modules(&editor).unwrap();
        let json: serde_json::Value = serde_json::from_str(&result).unwrap();
        assert_eq!(json["count"], 0);
        assert!(json["modules"].as_array().unwrap().is_empty());
    }

    #[test]
    fn pkg_tools_are_extended_tier() {
        use crate::tools::{classify_tool_tier, ToolTier};
        // pkg_sync and pkg_upgrade require Shell permission (set in tool definition)
        // but are Extended in the tool-tier classification
        assert_eq!(classify_tool_tier("pkg_sync"), ToolTier::Extended);
        assert_eq!(classify_tool_tier("pkg_upgrade"), ToolTier::Extended);
        assert_eq!(classify_tool_tier("pkg_doctor"), ToolTier::Extended);
    }

    // --- set_option `persist` param (WS6 cross-surface-parity: `:set-save` ---
    // --- parity for the MCP/AI tool surface) ---
    //
    // `save_option_to_init` does real filesystem I/O keyed off XDG_CONFIG_HOME,
    // so these tests serialize (env vars are process-global) and use an
    // isolated tmp dir — never a shared/well-known path (principle #14 test
    // isolation), mirroring `option_tests.rs`'s `set_save_tests` module.
    mod set_option_persist_tests {
        use super::*;

        fn with_isolated_config_home<T>(f: impl FnOnce(&std::path::Path) -> T) -> T {
            // Poison-tolerant: propagating it turns one real failure in this
            // module into a cascade of `PoisonError`s that hides which test
            // actually broke. The guarded data is `()`.
            let _lock = mae_effect_sandbox::lock_env();
            let tmp = tempfile::tempdir().expect("tmpdir");
            let prev = std::env::var("XDG_CONFIG_HOME").ok();
            std::env::set_var("XDG_CONFIG_HOME", tmp.path());
            // Redirecting XDG_CONFIG_HOME above is what licenses the opt-in:
            // the init.scm write lands in `tmp`, not the contributor's real
            // config. See `mae_core::effect_sandbox`.
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                mae_core::effect_sandbox::with_external_effects(|| f(tmp.path()))
            }));
            match prev {
                Some(v) => std::env::set_var("XDG_CONFIG_HOME", v),
                None => std::env::remove_var("XDG_CONFIG_HOME"),
            }
            result.unwrap()
        }

        #[test]
        fn default_is_runtime_only_and_does_not_write_init_scm() {
            with_isolated_config_home(|config_home| {
                let mut editor = Editor::new();
                let result = execute_set_option(
                    &mut editor,
                    &serde_json::json!({"option": "tab_width", "value": "4"}),
                )
                .unwrap();
                assert!(!result.to_lowercase().contains("init.scm"));
                assert!(
                    !config_home.join("mae").join("init.scm").exists(),
                    "set_option without persist must not write init.scm — this is the exact \
                     :set-save-vs-:set distinction; the AI surface must not silently upgrade a \
                     runtime-only change into a persisted one"
                );
                assert_eq!(
                    editor.get_option("tab_width").map(|(v, _)| v).as_deref(),
                    Some("4"),
                    "the runtime value must still have changed"
                );
            });
        }

        #[test]
        fn persist_true_writes_init_scm_with_the_new_value() {
            with_isolated_config_home(|config_home| {
                let mut editor = Editor::new();
                let result = execute_set_option(
                    &mut editor,
                    &serde_json::json!({"option": "tab_width", "value": "4", "persist": true}),
                )
                .unwrap();
                assert!(
                    result.contains("init.scm"),
                    "persist=true's result should confirm the init.scm write, got: {result}"
                );
                let content =
                    std::fs::read_to_string(config_home.join("mae").join("init.scm")).unwrap();
                assert!(
                    content.contains("tab_width") && content.contains('4'),
                    "init.scm should persist the new value, got: {content}"
                );
            });
        }

        #[test]
        fn persist_false_is_indistinguishable_from_omitting_the_param() {
            with_isolated_config_home(|config_home| {
                let mut a = Editor::new();
                let mut b = Editor::new();
                let omitted = execute_set_option(
                    &mut a,
                    &serde_json::json!({"option": "tab_width", "value": "6"}),
                )
                .unwrap();
                let explicit_false = execute_set_option(
                    &mut b,
                    &serde_json::json!({"option": "tab_width", "value": "6", "persist": false}),
                )
                .unwrap();
                assert_eq!(omitted, explicit_false);
                assert!(!config_home.join("mae").join("init.scm").exists());
            });
        }

        #[test]
        fn persist_true_on_an_unknown_option_errors_and_does_not_partially_apply() {
            // Adversarial case (principle #14): `option` is validated by
            // `editor.set_option` before persistence is ever attempted, so an
            // unknown option must error cleanly with no init.scm side effect —
            // not silently persist garbage.
            with_isolated_config_home(|config_home| {
                let mut editor = Editor::new();
                let result = execute_set_option(
                    &mut editor,
                    &serde_json::json!({
                        "option": "definitely_not_a_real_option",
                        "value": "x",
                        "persist": true
                    }),
                );
                assert!(result.is_err());
                assert!(!config_home.join("mae").join("init.scm").exists());
            });
        }
    }
}
