use crate::options::{parse_option_bool, parse_option_int};

/// The health report's line naming which property links it counts (ADR-121
/// D1), and why they are missing when the layer could not read them.
fn property_edges_lines(reading: mae_kb::PropertyEdgeReading, note: Option<&str>) -> Vec<String> {
    match (reading, note) {
        (mae_kb::PropertyEdgeReading::Declared, _) => Vec::new(),
        (_, Some(why)) => vec![format!("Property links: not counted ({why})")],
        (_, None) => {
            vec!["Property links: all (kb_show_property_edges), each fact once".to_string()]
        }
    }
}

/// Parse a `notify_route_*` option value into a notification [`Surface`].
fn parse_notify_surface(value: &str) -> Result<crate::notifications::Surface, String> {
    crate::notifications::Surface::parse(value).ok_or_else(|| {
        format!("Invalid notify surface '{value}' (expected status|badge|modal|buffer|silent)")
    })
}

impl super::Editor {
    pub fn set_local_option(&mut self, name: &str, value: &str) -> Result<String, String> {
        let def_name = self
            .option_registry
            .find(name)
            .map(|d| d.name.clone())
            .ok_or_else(|| format!("Unknown option: {}", name))?;
        let idx = self.active_buffer_idx();
        let opts = &mut self.buffers[idx].local_options;
        match def_name.as_ref() {
            "word_wrap" => {
                opts.word_wrap = Some(crate::options::parse_option_bool(value)?);
                self.buffers[idx].visual_rows_cache = None;
            }
            "line_numbers" => {
                opts.line_numbers = Some(crate::options::parse_option_bool(value)?);
            }
            "relative_line_numbers" => {
                opts.relative_line_numbers = Some(crate::options::parse_option_bool(value)?);
            }
            "break_indent" => {
                opts.break_indent = Some(crate::options::parse_option_bool(value)?);
                self.buffers[idx].visual_rows_cache = None;
            }
            "show_break" => {
                opts.show_break = Some(value.to_string());
                self.buffers[idx].visual_rows_cache = None;
            }
            "heading_scale" => {
                opts.heading_scale = Some(crate::options::parse_option_bool(value)?);
                self.buffers[idx].visual_rows_cache = None;
            }
            "link_descriptive" => {
                opts.link_descriptive = Some(crate::options::parse_option_bool(value)?);
            }
            "render_markup" => {
                opts.render_markup = Some(crate::options::parse_option_bool(value)?);
            }
            "inline_images" => {
                opts.inline_images = Some(crate::options::parse_option_bool(value)?);
            }
            _ => {
                return Err(format!(
                    "Option '{}' does not support buffer-local override",
                    def_name
                ))
            }
        }
        self.fire_hook(&format!("option-change:{}", def_name));
        Ok(format!("{} = {} (buffer-local)", def_name, value))
    }

    /// Get the current value and definition of an option by name or alias.
    pub fn get_option(&self, name: &str) -> Option<(String, &crate::options::OptionDef)> {
        let def = self.option_registry.find(name)?;
        let value = match def.name.as_ref() {
            "line_numbers" => self.show_line_numbers.to_string(),
            "relative_line_numbers" => self.relative_line_numbers.to_string(),
            "word_wrap" => self.word_wrap.to_string(),
            "tab_width" => self.tab_width.to_string(),
            "ambiguous_width" => {
                if self.ambiguous_width_wide {
                    "wide".to_string()
                } else {
                    "narrow".to_string()
                }
            }
            "control_char_width" => self.control_char_width.to_string(),
            "break_indent" => self.break_indent.to_string(),
            "show_break" => self.show_break.clone(),
            "org_hide_emphasis_markers" => self.org_hide_emphasis_markers.to_string(),
            "org_todo_keywords" => self.org_todo_keywords.clone(),
            "show_fps" => self.show_fps.to_string(),
            "font_size" => self.gui_font_size.to_string(),
            "font_family" => self.gui_font_family.clone(),
            "icon_font_family" => self.gui_icon_font_family.clone(),
            "theme" => self.theme.name.clone(),
            "keymap_flavor" => self.keymap_flavor.clone(),
            "kb_link_follow_mode" => self.kb_link_follow_mode.clone(),
            "kb_edit_surface" => self.kb.edit_surface.clone(),
            "default_mode" => self.default_mode.clone(),
            "splash_art" => self.splash_art.clone().unwrap_or_default(),
            "splash_image_width" => self.splash_image_width.to_string(),
            "splash_image_height" => self.splash_image_height.to_string(),
            "splash_show_logo" => self.splash_show_logo.to_string(),
            "debug_mode" => self.debug_mode.to_string(),
            "clipboard" => self.clipboard.clone(),
            "ai_tier" => self.ai.permission_tier.clone(),
            "ai_editor" => self.ai.editor_name.clone(),
            "ai_agent_login_shell" => self.ai.agent_login_shell.to_string(),
            "ai_provider" => self.ai.provider.clone(),
            "ai_model" => self.ai.model.clone(),
            "ai_api_key_command" => self.ai.api_key_command.clone(),
            "ai_base_url" => self.ai.base_url.clone(),
            "ai_mode" => self.ai.mode.clone(),
            "ai_profile" => self.ai.profile.clone(),
            "ai_thinking" => self.ai.thinking.clone(),
            "ai_embedding_provider" => self.ai.embedding_provider.clone(),
            "ai_embedding_model" => self.ai.embedding_model.clone(),
            "ai_embedding_base_url" => self.ai.embedding_base_url.clone(),
            "ai_embedding_api_key_command" => self.ai.embedding_api_key_command.clone(),
            "ai_embedding_chunk_version" => self.ai.embedding_chunk_version.to_string(),
            "restore_session" => self.restore_session.to_string(),
            "insert_ctrl_d" => self.insert_ctrl_d.clone(),
            "heading_scale" => self.heading_scale.to_string(),
            "ignorecase" => self.ignorecase.to_string(),
            "smartcase" => self.smartcase.to_string(),
            "autosave_interval" => self.autosave_interval.to_string(),
            "swap_file" => self.swap_file.to_string(),
            "swap_directory" => self.swap_directory.clone(),
            "scrolloff" => self.scrolloff.to_string(),
            "scrollbar" => self.scrollbar.to_string(),
            "nyan_mode" => self.nyan_mode.to_string(),
            "link_descriptive" => self.link_descriptive.to_string(),
            "render_markup" => self.render_markup.to_string(),
            "inline_images" => self.inline_images.to_string(),
            "lsp_hover_popup" => self.lsp_hover_popup.to_string(),
            "lsp_diagnostics_inline" => self.lsp_diagnostics_inline.to_string(),
            "lsp_diagnostics_virtual_text" => self.lsp_diagnostics_virtual_text.to_string(),
            "lsp_completion" => self.lsp_completion.to_string(),
            "auto_complete" => self.auto_complete.to_string(),
            "show_breadcrumbs" => self.show_breadcrumbs.to_string(),
            "mouse_autoselect_window" => self.mouse_autoselect_window.to_string(),
            "mouse_wheel_follow_mouse" => self.mouse_wheel_follow_mouse.to_string(),
            "scroll_speed" => self.scroll_speed.to_string(),
            "completion_max_items" => self.completion_max_items.to_string(),
            "code_action_max_items" => self.code_action_max_items.to_string(),
            "symbol_outline_max_items" => self.symbol_outline_max_items.to_string(),
            "hover_max_lines" => self.hover_max_lines.to_string(),
            "popup_width_pct" => self.popup_width_pct.to_string(),
            "popup_height_pct" => self.popup_height_pct.to_string(),
            "which_key_separator" => self.which_key_separator.clone(),
            "which_key_max_desc_length" => self.which_key_max_desc_length.to_string(),
            "which_key_max_height_pct" => self.which_key_max_height_pct.to_string(),
            "which_key_sort_order" => self.which_key_sort_order.clone(),
            "scrollbar_width" => self.scrollbar_width.to_string(),
            "file_picker_max_depth" => self.file_picker_max_depth.to_string(),
            "file_picker_max_candidates" => self.file_picker_max_candidates.to_string(),
            "window_title" => self.window_title.clone(),
            "heading_scale_h1" => self.heading_scale_h1.to_string(),
            "heading_scale_h2" => self.heading_scale_h2.to_string(),
            "heading_scale_h3" => self.heading_scale_h3.to_string(),
            "dashboard_dismiss_on_split" => self
                .replaceable_kinds
                .contains(&crate::BufferKind::Dashboard)
                .to_string(),
            "large_file_lines" => self.large_file_lines.to_string(),
            "degrade_threshold_chars" => self.degrade_threshold_chars.to_string(),
            "degrade_threshold_line_length" => self.degrade_threshold_line_length.to_string(),
            "display_region_debounce_ms" => self.display_region_debounce_ms.to_string(),
            "syntax_reparse_debounce_ms" => self.syntax_reparse_debounce_ms.to_string(),
            "babel_confirm" => self.babel_confirm.to_string(),
            "babel_timeout" => self.babel_timeout.to_string(),
            "babel_trust_paths" => self.babel_trust_paths.join(","),
            "babel_inherit_shell_env" => self.babel_inherit_shell_env.to_string(),
            "babel_cxx_compiler" => self.babel_cxx_compiler.clone(),
            "babel_c_compiler" => self.babel_c_compiler.clone(),
            "babel_cxx_std" => self.babel_cxx_std.clone(),
            "org_agenda_files" => self.org_agenda_files.join(", "),
            "kb_watcher_enabled" => self.kb.watcher_enabled.to_string(),
            "kb_watcher_debounce_ms" => self.kb.watcher_debounce_ms.to_string(),
            "kb_max_drain_events" => self.kb.max_drain_events.to_string(),
            "kb_max_node_bytes" => self.kb.max_node_bytes.to_string(),
            "kb_search_excerpt_length" => self.kb.search_excerpt_length.to_string(),
            "kb_search_max_results" => self.kb.search_max_results.to_string(),
            "kb_auto_register" => self.kb.auto_register.to_string(),
            "kb_notes_dir" => self
                .kb
                .notes_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            "kb_activity_tracking" => self.kb.activity_tracking.to_string(),
            "kb_activity_decay" => self.kb.activity_decay.to_string(),
            "kb_search_sort" => self.kb.search_sort.clone(),
            "kb_storage_engine" => self.kb.storage_engine.clone(),
            "kb_search_scope" => self.kb.search_scope.clone(),
            "kb_federated_max_fanout_instances" => {
                self.kb.federated_max_fanout_instances.to_string()
            }
            "kb_remote_hub_timeout_ms" => self.kb.remote_hub_timeout_ms.to_string(),
            "kb_show_property_edges" => self.kb.property_edges.as_option().to_string(),
            "kb_dailies_dir" => self
                .kb
                .dailies_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default(),
            "kb_daily_chain_gap_max" => self.kb.daily_chain_gap_max.to_string(),
            "format_on_save" => self.format_on_save.to_string(),
            "spell_enabled" => self.spell_enabled.to_string(),
            "ai_chat_enabled" => self.ai_chat_enabled.to_string(),
            "ai_guidance_kb" => self.ai_guidance_kb.clone(),
            "ai_guidance_export_live_sync" => self.ai_guidance_export_live_sync.to_string(),
            "ai_guidance_inline_budget_chars" => self.ai_guidance_inline_budget_chars.to_string(),
            "mcp_tools_tiered_by_default" => self.mcp_tools_tiered_by_default.to_string(),
            "mcp_tool_category_allowlist" => self.mcp_tool_category_allowlist.clone(),
            "file_tree_focus_on_open" => self.file_tree_focus_on_open.to_string(),
            "collab_server_address" => self.collab.server_address.clone(),
            "collab_auto_connect" => self.collab.auto_connect.to_string(),
            "collab_auto_share" => self.collab.auto_share.to_string(),
            "collab_reconnect_interval" => self.collab.reconnect_interval.to_string(),
            "collab_user_name" => self.collab.user_name.clone(),
            "collab_write_timeout_ms" => self.collab.write_timeout_ms.to_string(),
            "collab_max_pending_updates" => self.collab.max_pending_updates.to_string(),
            "collab_reconnect_backoff_factor" => self.collab.reconnect_backoff_factor.to_string(),
            "collab_max_reconnect_attempts" => self.collab.max_reconnect_attempts.to_string(),
            "collab_batch_update_ms" => self.collab.batch_update_ms.to_string(),
            "collab_command_queue_size" => self.collab.command_queue_size.to_string(),
            "collab_force_sync_debounce_secs" => self.collab.force_sync_debounce_secs.to_string(),
            "collab_daemon_start_grace_ms" => self.collab.daemon_start_grace_ms.to_string(),
            "collab_host_key_prompt_timeout_secs" => {
                self.collab.host_key_prompt_timeout_secs.to_string()
            }
            "collab_auto_resolve_paths" => self.collab.auto_resolve_paths.to_string(),
            "collab_default_save_dir" => self.collab.default_save_dir.clone(),
            "collab_save_on_remote_update" => self.collab.save_on_remote_update.to_string(),
            "collab_heartbeat_interval" => self.collab.heartbeat_interval.to_string(),
            "collab_kb_sync_mode" => self.collab.kb_sync_mode.clone(),
            "collab_fence_resolution" => self.collab.fence_resolution.clone(),
            "collab_psk" => {
                if self.collab.psk.is_empty() {
                    String::new()
                } else {
                    "********".to_string()
                }
            }
            "collab_psk_command" => self.collab.psk_command.clone(),
            "collab_auth_mode" => self.collab.auth_mode.clone(),
            "collab_host_key_policy" => self.collab.host_key_policy.clone(),
            "collab_tls" => self.collab.tls.to_string(),
            "daemon_mode" => self.kb.daemon_mode.as_str().to_string(),
            "daemon_enabled" => self.kb.daemon_enabled.to_string(),
            "daemon_socket" => self.kb.daemon_socket.display().to_string(),
            "daemon_cache_size" => self.kb.daemon_cache_size.to_string(),
            "daemon_default" => self.kb.daemon_default.to_string(),
            "fill_column" => self.fill_column.to_string(),
            "notify_route_info" => self.notifications.route_info.as_str().to_string(),
            "notify_route_success" => self.notifications.route_success.as_str().to_string(),
            "notify_route_warning" => self.notifications.route_warning.as_str().to_string(),
            "notify_route_error" => self.notifications.route_error.as_str().to_string(),
            "notify_route_action_required" => self
                .notifications
                .route_action_required
                .as_str()
                .to_string(),
            "notify_badge_min_severity" => {
                self.notifications.badge_min_severity.as_str().to_string()
            }
            "which_key_idle_delay" => self.which_key_idle_delay.to_string(),
            "kb_preview_idle_delay" => self.kb_preview_idle_delay.to_string(),
            "kb_preview_on_hover" => self.kb_preview_on_hover.to_string(),
            "kb_preview_max_lines" => self.kb_preview_max_lines.to_string(),
            "kb_graph_default_depth" => self.kb_graph_default_depth.to_string(),
            "kb_graph_include_backlinks" => self.kb_graph_include_backlinks.to_string(),
            "kb_graph_node_count_cap" => self.kb_graph_node_count_cap.to_string(),
            "kb_graph_node_radius" => self.kb_graph_node_radius.to_string(),
            "kb_graph_node_size_by_degree" => self.kb_graph_node_size_by_degree.to_string(),
            "kb_graph_node_degree_scale" => self.kb_graph_node_degree_scale.to_string(),
            "kb_graph_node_size_scales_with_zoom" => {
                self.kb_graph_node_size_scales_with_zoom.to_string()
            }
            "kb_graph_node_zoom_scale_exponent" => {
                self.kb_graph_node_zoom_scale_exponent.to_string()
            }
            "kb_graph_node_min_radius" => self.kb_graph_node_min_radius.to_string(),
            "kb_graph_node_max_radius" => self.kb_graph_node_max_radius.to_string(),
            "kb_graph_label_zoom_threshold" => self.kb_graph_label_zoom_threshold.to_string(),
            "kb_graph_label_declutter_enabled" => self.kb_graph_label_declutter_enabled.to_string(),
            "kb_graph_edge_curvature" => self.kb_graph_edge_curvature.to_string(),
            "kb_graph_edge_alpha" => self.kb_graph_edge_alpha.to_string(),
            "kb_graph_edge_width" => self.kb_graph_edge_width.to_string(),
            "kb_graph_edge_weight_alpha_floor" => self.kb_graph_edge_weight_alpha_floor.to_string(),
            "kb_graph_edge_taper_enabled" => self.kb_graph_edge_taper_enabled.to_string(),
            "kb_graph_edge_taper_strength" => self.kb_graph_edge_taper_strength.to_string(),
            "kb_graph_boundary_stub_label_always_shown" => {
                self.kb_graph_boundary_stub_label_always_shown.to_string()
            }
            "kb_graph_color_tween_enabled" => self.kb_graph_color_tween_enabled.to_string(),
            "kb_graph_color_tween_duration_ms" => self.kb_graph_color_tween_duration_ms.to_string(),
            "kb_graph_node_border_enabled" => self.kb_graph_node_border_enabled.to_string(),
            "kb_graph_node_saturation_cap" => self.kb_graph_node_saturation_cap.to_string(),
            "kb_split_ratio" => self
                .display_policy
                .ratio_for(crate::BufferKind::Kb)
                .to_string(),
            "messages_split_ratio" => self
                .display_policy
                .ratio_for(crate::BufferKind::Messages)
                .to_string(),
            "shell_split_ratio" => self
                .display_policy
                .ratio_for(crate::BufferKind::Shell)
                .to_string(),
            "debug_panel_split_ratio" => self
                .display_policy
                .ratio_for(crate::BufferKind::Debug)
                .to_string(),
            "file_tree_split_ratio" => self
                .display_policy
                .ratio_for(crate::BufferKind::FileTree)
                .to_string(),
            "notifications_split_ratio" => self
                .display_policy
                .ratio_for(crate::BufferKind::Notifications)
                .to_string(),
            "kb_graph_split_ratio" => self
                .display_policy
                .ratio_for(crate::BufferKind::Graph)
                .to_string(),
            "agent_display_split_ratio" => self.agent_display_split_ratio.to_string(),
            "ai_conversation_split_ratio" => self.ai_conversation_split_ratio.to_string(),
            "kb_graph_font_size" => self.kb_graph_font_size.to_string(),
            "kb_graph_layout_iterations" => self.kb_graph_layout_iterations.to_string(),
            "kb_graph_layout_kind_clustering" => self.kb_graph_layout_kind_clustering.to_string(),
            "kb_graph_layout_spacing_scale" => self.kb_graph_layout_spacing_scale.to_string(),
            "kb_graph_zoom_to_fit_margin" => self.kb_graph_zoom_to_fit_margin.to_string(),
            "kb_graph_layout_algorithm" => self.kb_graph_layout_algorithm.as_str().to_string(),
            "kb_graph_follow_current_node" => self.kb_graph_follow_current_node.to_string(),
            "kb_graph_animate" => self.kb_graph_animate.to_string(),
            "kb_graph_hover_enabled" => self.kb_graph_hover_enabled.to_string(),
            "kb_graph_view_overlay_dim_opacity" => {
                self.kb_graph_view_overlay_dim_opacity.to_string()
            }
            "kb_graph_view_mode" => self.kb_graph_view_mode.as_str().to_string(),
            "kb_graph_multi_kb_max_related_instances" => {
                self.kb_graph_multi_kb_max_related_instances.to_string()
            }
            "kb_graph_multi_kb_scope" => self.kb_graph_multi_kb_scope.as_str().to_string(),
            "kb_graph_multi_kb_grid_gap_factor" => {
                self.kb_graph_multi_kb_grid_gap_factor.to_string()
            }
            "kb_graph_multi_kb_full_corpus" => self.kb_graph_multi_kb_full_corpus.to_string(),
            "kb_graph_full_corpus_node_cap" => self.kb_graph_full_corpus_node_cap.to_string(),
            "kb_graph_doi_zoom_threshold" => self.kb_graph_doi_zoom_threshold.to_string(),
            "kb_graph_doi_distance_falloff" => self.kb_graph_doi_distance_falloff.to_string(),
            "kb_graph_dense_cluster_threshold" => self.kb_graph_dense_cluster_threshold.to_string(),
            "kb_graph_min_legible_radius_px" => self.kb_graph_min_legible_radius_px.to_string(),
            "kb_graph_cluster_group_by" => self.kb_graph_cluster_group_by.as_str().to_string(),
            "kb_graph_wedge_enabled" => self.kb_graph_wedge_enabled.to_string(),
            "kb_graph_wedge_corner_radius_fraction" => {
                self.kb_graph_wedge_corner_radius_fraction.to_string()
            }
            "kb_graph_wedge_hover_growth_factor" => {
                self.kb_graph_wedge_hover_growth_factor.to_string()
            }
            "kb_graph_wedge_neighbor_growth_fraction" => {
                self.kb_graph_wedge_neighbor_growth_fraction.to_string()
            }
            "kb_graph_wedge_gap_radians" => self.kb_graph_wedge_gap_radians.to_string(),
            "kb_export_default_depth" => self.kb_export_default_depth.to_string(),
            "kb_export_max_depth" => self.kb_export_max_depth.to_string(),
            "kb_export_default_node_cap" => self.kb_export_default_node_cap.to_string(),
            "kb_export_max_node_cap" => self.kb_export_max_node_cap.to_string(),
            "kb_export_hover_growth_factor" => self.kb_export_hover_growth_factor.to_string(),
            "kb_export_stroke_buffer_px" => self.kb_export_stroke_buffer_px.to_string(),
            "kb_export_cosmetic_cushion_px" => self.kb_export_cosmetic_cushion_px.to_string(),
            "kb_export_min_onscreen_radius_px" => self.kb_export_min_onscreen_radius_px.to_string(),
            "kb_export_initial_pad_px" => self.kb_export_initial_pad_px.to_string(),
            "kb_export_edge_pull_back" => self.kb_export_edge_pull_back.to_string(),
            "kb_export_wedge_gap_radians" => self.kb_export_wedge_gap_radians.to_string(),
            "kb_export_history_depth_cap" => self.kb_export_history_depth_cap.to_string(),
            "kb_export_wedge_corner_radius_fraction" => {
                self.kb_export_wedge_corner_radius_fraction.to_string()
            }
            "kb_export_search_debounce_ms" => self.kb_export_search_debounce_ms.to_string(),
            "kb_export_ui_transition_ms" => self.kb_export_ui_transition_ms.to_string(),
            // Any name reaching here already resolved via `find()` above,
            // so it's a real, registered option -- just not one of the
            // hardcoded Rust fields covered by an arm above. That's
            // exactly the shape a dynamically-registered option (Scheme's
            // `(define-option! ...)`, `crate::options::OptionRegistry::
            // register_dynamic`) has: no backing Rust field, only a
            // registry entry + a value tracked in `dynamic_value`. A real,
            // previously-confirmed gap: this used to `return None`
            // unconditionally here, silently making every dynamically-
            // registered option unreadable via `(get-option ...)` despite
            // being listed in `*option-list*`/docs.
            _ => self.get_option_rest(def.name.as_ref())?,
        };
        Some((value, def))
    }

    /// What `get_option`'s match does not name: the Scheme limits, then the
    /// dynamically registered options.
    fn get_option_rest(&self, name: &str) -> Option<String> {
        let l = &self.scheme_limits;
        match name {
            "scheme_read_file_max_bytes" => Some(l.read_file_max_bytes.to_string()),
            "scheme_directory_walk_max_entries" => Some(l.directory_walk_max_entries.to_string()),
            "scheme_regex_size_limit" => Some(l.regex_size_limit.to_string()),
            _ => Some(self.option_registry.dynamic_value(name)?.to_string()),
        }
    }

    /// Set an option by name or alias, returning a confirmation message.
    /// KB federation option setters, out of `set_option` to keep it from growing.
    /// What `set_option`'s match does not name: the Scheme limits, then the
    /// dynamically registered options (see the comment on the arm that calls it).
    fn set_option_rest(&mut self, def_name: &str, value: &str) -> Result<(), String> {
        if matches!(
            def_name,
            "scheme_read_file_max_bytes"
                | "scheme_directory_walk_max_entries"
                | "scheme_regex_size_limit"
        ) {
            return self.set_scheme_limit(def_name, value);
        }
        if self.option_registry.dynamic_value(def_name).is_none() {
            return Err(format!(
                "Option '{}' is registered but has no set_option handler \
                 (this is an editor bug, not a user error — file it)",
                def_name
            ));
        }
        if let Some(def) = self.option_registry.find(def_name) {
            match def.kind {
                crate::options::OptionKind::Bool => {
                    parse_option_bool(value)?;
                }
                crate::options::OptionKind::Int => {
                    parse_option_int(value)?;
                }
                crate::options::OptionKind::Float => {
                    value
                        .parse::<f64>()
                        .map_err(|_| format!("Invalid float: '{}'", value))?;
                }
                crate::options::OptionKind::String | crate::options::OptionKind::Theme => {}
            }
        }
        self.option_registry
            .set_dynamic_value(def_name, value.to_string());
        Ok(())
    }

    /// A Scheme limit: a positive integer, never zero (which would refuse every
    /// file, walk or pattern) and never clamped to something else silently.
    fn set_scheme_limit(&mut self, name: &str, value: &str) -> Result<(), String> {
        let v: usize = match value.trim().parse() {
            Ok(n) if n > 0 => n,
            _ => return Err(format!("{name} must be a positive integer, not '{value}'")),
        };
        match name {
            "scheme_read_file_max_bytes" => self.scheme_limits.read_file_max_bytes = v,
            "scheme_directory_walk_max_entries" => {
                self.scheme_limits.directory_walk_max_entries = v
            }
            _ => self.scheme_limits.regex_size_limit = v,
        }
        Ok(())
    }

    fn set_kb_federation_option(&mut self, name: &str, value: &str) -> Result<(), String> {
        let v: u64 = value
            .parse()
            .map_err(|_| format!("Invalid integer: '{}'", value))?;
        match name {
            "kb_federated_max_fanout_instances" => {
                self.kb.federated_max_fanout_instances = v.clamp(1, 100_000) as usize;
            }
            _ => {
                self.kb.remote_hub_timeout_ms = v.clamp(100, 120_000);
                // The timeout is baked into each hub's client: rebuild now rather
                // than leaving the old value live until some unrelated rebuild.
                self.kb.rebuild_query_layer();
            }
        }
        Ok(())
    }

    pub fn set_option(&mut self, name: &str, value: &str) -> Result<String, String> {
        if let Some(why) = crate::options::retired_option(name) {
            return Ok(format!("{name} was removed and has no effect: {why}"));
        }
        let def_name = self
            .option_registry
            .find(name)
            .map(|d| d.name.clone())
            .ok_or_else(|| format!("Unknown option: {}", name))?;
        match def_name.as_ref() {
            "line_numbers" => {
                self.show_line_numbers = parse_option_bool(value)?;
            }
            "relative_line_numbers" => {
                self.relative_line_numbers = parse_option_bool(value)?;
            }
            "word_wrap" => {
                self.word_wrap = parse_option_bool(value)?;
                for buf in &mut self.buffers {
                    buf.visual_rows_cache = None;
                }
            }
            "break_indent" => {
                self.break_indent = parse_option_bool(value)?;
                for buf in &mut self.buffers {
                    buf.visual_rows_cache = None;
                }
            }
            "show_break" => {
                self.show_break = value.to_string();
                for buf in &mut self.buffers {
                    buf.visual_rows_cache = None;
                }
            }
            "org_todo_keywords" => {
                crate::editor::org_ops::parse_todo_keywords(value)?;
                self.org_todo_keywords = value.trim().to_string();
            }
            "org_hide_emphasis_markers" => {
                self.org_hide_emphasis_markers = parse_option_bool(value)?;
            }
            "show_fps" => {
                self.show_fps = parse_option_bool(value)?;
            }
            "font_size" => {
                let size: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                if !(6.0..=72.0).contains(&size) {
                    return Err("Font size must be between 6 and 72".into());
                }
                self.gui_font_size = size;
                self.gui_font_size_default = size;
            }
            "font_family" => {
                self.gui_font_family = value.to_string();
            }
            "icon_font_family" => {
                self.gui_icon_font_family = value.to_string();
            }
            "theme" => {
                self.set_theme_by_name(value);
            }
            "keymap_flavor" => {
                // Selects the `keymap-<flavor>` module loaded at startup. Set in
                // init.scm/the mae! block — module loading reads this before
                // autoloads run, so changing it at runtime requires :reload-modules.
                self.keymap_flavor = value.to_string();
            }
            "default_mode" => {
                // Set by the keymap flavor's autoloads; bootstrap applies it
                // (set_mode) after modules + config load.
                self.default_mode = value.to_string();
            }
            "splash_art" => {
                self.splash_art = Some(value.to_string());
            }
            "splash_image_width" => {
                let v: u32 = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.splash_image_width = v.clamp(10, 80);
            }
            "splash_image_height" => {
                let v: u32 = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.splash_image_height = v.clamp(5, 50);
            }
            "splash_show_logo" => {
                self.splash_show_logo = parse_option_bool(value)?;
            }
            "debug_mode" => {
                self.debug_mode = parse_option_bool(value)?;
                if self.debug_mode {
                    self.show_fps = true;
                }
            }
            "clipboard" => match value {
                "unnamedplus" | "unnamed" | "internal" => {
                    self.clipboard = value.to_string();
                }
                _ => {
                    return Err(format!(
                        "Invalid clipboard mode: '{}' (expected unnamedplus, unnamed, or internal)",
                        value
                    ))
                }
            },
            // #640: validated through `PermissionTier::parse` — the single tier
            // vocabulary — rather than a second, stricter list. This arm used to
            // accept ONLY `ReadOnly`/`Write`/`Shell`/`Privileged`, exactly, so
            // `:set ai-tier shell` (the spelling config.toml uses, that
            // `config_name()` emits, and that `mae-agent --permission-mode`
            // takes) was rejected outright, while `kb_seed/terminology.rs` told
            // users the values were case-insensitive.
            //
            // Stored in canonical `config_name()` form so every surface agrees
            // on one spelling: what `get_option` returns, what `:set-save`
            // writes to init.scm, and what config.toml holds are now the same
            // string.
            "ai_tier" => match crate::PermissionTier::parse(value) {
                Some(tier) => {
                    self.ai.permission_tier = tier.config_name().to_string();
                    // ADR-084 D7: push to the shared cell so the change reaches
                    // the ENFORCED policy — including the already-spawned
                    // AgentSession, which holds a clone of it. Without this line
                    // the option is back to painting the status bar (#640).
                    self.ai.tier_live.set(tier);
                }
                None => {
                    return Err(format!(
                        "Invalid AI tier: '{}' (expected one of: {})",
                        value,
                        crate::PermissionTier::VALID_SPELLINGS.join(", ")
                    ))
                }
            },
            "kb_edit_surface" | "kb_link_follow_mode" => {
                self.set_kb_enum_option(name, value)?
            }
            "ai_editor" => {
                self.ai.editor_name = value.to_string();
            }
            "ai_agent_login_shell" => {
                self.ai.agent_login_shell = crate::options::parse_option_bool(value)?;
            }
            "ai_provider" => {
                self.ai.provider = value.to_string();
            }
            "ai_model" => {
                self.ai.model = value.to_string();
            }
            "ai_api_key_command" => {
                self.ai.api_key_command = value.to_string();
            }
            "ai_base_url" => {
                self.ai.base_url = value.to_string();
            }
            "ai_mode" => {
                let valid = ["standard", "plan", "auto-accept"];
                if !valid.contains(&value) {
                    return Err(format!(
                        "Invalid AI mode: '{}' (expected: standard, plan, auto-accept)",
                        value
                    ));
                }
                self.ai.mode = value.to_string();
            }
            "ai_profile" => {
                self.ai.profile = value.to_string();
            }
            "ai_thinking" => {
                let valid = ["", "true", "false", "high", "medium", "low"];
                if !valid.contains(&value) {
                    return Err(format!(
                        "Invalid ai_thinking: '{}' (expected: true, false, high, medium, low, or empty for provider default)",
                        value
                    ));
                }
                self.ai.thinking = value.to_string();
            }
            "ai_embedding_provider" => {
                self.ai.embedding_provider = value.to_string();
            }
            "ai_embedding_model" => {
                self.ai.embedding_model = value.to_string();
            }
            "ai_embedding_base_url" => {
                self.ai.embedding_base_url = value.to_string();
            }
            "ai_embedding_api_key_command" => {
                self.ai.embedding_api_key_command = value.to_string();
            }
            "ai_embedding_chunk_version" => {
                self.ai.embedding_chunk_version = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
            }
            "restore_session" => {
                self.restore_session = parse_option_bool(value)?;
            }
            "insert_ctrl_d" => {
                let valid = ["dedent", "delete-forward"];
                if !valid.contains(&value) {
                    return Err(format!(
                        "Invalid insert_ctrl_d: '{}' (expected: dedent, delete-forward)",
                        value
                    ));
                }
                self.insert_ctrl_d = value.to_string();
            }
            "heading_scale" => {
                self.heading_scale = parse_option_bool(value)?;
                for buf in &mut self.buffers {
                    buf.visual_rows_cache = None;
                }
            }
            "ignorecase" => {
                self.ignorecase = parse_option_bool(value)?;
            }
            "smartcase" => {
                self.smartcase = parse_option_bool(value)?;
            }
            "autosave_interval" => {
                let secs: u64 = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.autosave_interval = secs;
            }
            "swap_file" => {
                self.swap_file = parse_option_bool(value)?;
            }
            "swap_directory" => {
                self.swap_directory = value.to_string();
            }
            "scrolloff" => {
                let n: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.scrolloff = n;
            }
            "scrollbar" => {
                self.scrollbar = parse_option_bool(value)?;
            }
            "nyan_mode" => {
                self.nyan_mode = parse_option_bool(value)?;
            }
            "link_descriptive" => {
                self.link_descriptive = parse_option_bool(value)?;
            }
            "render_markup" => {
                self.render_markup = parse_option_bool(value)?;
            }
            "inline_images" => {
                self.inline_images = parse_option_bool(value)?;
            }
            "lsp_hover_popup" => {
                self.lsp_hover_popup = parse_option_bool(value)?;
            }
            "lsp_diagnostics_inline" => {
                self.lsp_diagnostics_inline = parse_option_bool(value)?;
            }
            "lsp_diagnostics_virtual_text" => {
                self.lsp_diagnostics_virtual_text = parse_option_bool(value)?;
            }
            "lsp_completion" => {
                self.lsp_completion = parse_option_bool(value)?;
            }
            "auto_complete" => {
                self.auto_complete = parse_option_bool(value)?;
            }
            "show_breadcrumbs" => {
                self.show_breadcrumbs = parse_option_bool(value)?;
            }
            "mouse_autoselect_window" => {
                self.mouse_autoselect_window = parse_option_bool(value)?;
            }
            "mouse_wheel_follow_mouse" => {
                self.mouse_wheel_follow_mouse = parse_option_bool(value)?;
            }
            "scroll_speed" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.scroll_speed = v.clamp(1, 50);
            }
            "completion_max_items" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.completion_max_items = v.clamp(1, 50);
            }
            "code_action_max_items" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.code_action_max_items = v.clamp(1, 50);
            }
            "symbol_outline_max_items" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.symbol_outline_max_items = v.clamp(1, 100);
            }
            "hover_max_lines" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.hover_max_lines = v.clamp(1, 50);
            }
            "popup_width_pct" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.popup_width_pct = v.clamp(10, 100);
            }
            "popup_height_pct" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.popup_height_pct = v.clamp(10, 100);
            }
            "which_key_separator" => {
                self.which_key_separator = value.to_string();
            }
            "which_key_max_desc_length" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.which_key_max_desc_length = v.clamp(1, 200);
            }
            "which_key_max_height_pct" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.which_key_max_height_pct = v.clamp(
                    crate::text_utils::WK_MAX_HEIGHT_PCT_MIN,
                    crate::text_utils::WK_MAX_HEIGHT_PCT_MAX,
                );
            }
            "which_key_sort_order" => match value {
                "key" | "desc" | "none" => {
                    self.which_key_sort_order = value.to_string();
                }
                _ => {
                    return Err(format!(
                        "Invalid which_key_sort_order: '{}' (expected: key, desc, none)",
                        value
                    ))
                }
            },
            "scrollbar_width" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.scrollbar_width = v.clamp(1.0, 20.0);
            }
            "file_picker_max_depth" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.file_picker_max_depth = v.clamp(1, 100);
            }
            "file_picker_max_candidates" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.file_picker_max_candidates = v.clamp(100, 500000);
            }
            "window_title" => {
                self.window_title = value.to_string();
            }
            "heading_scale_h1" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.heading_scale_h1 = v.clamp(0.5, 3.0);
                for buf in &mut self.buffers {
                    buf.visual_rows_cache = None;
                }
            }
            "heading_scale_h2" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.heading_scale_h2 = v.clamp(0.5, 3.0);
                for buf in &mut self.buffers {
                    buf.visual_rows_cache = None;
                }
            }
            "heading_scale_h3" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.heading_scale_h3 = v.clamp(0.5, 3.0);
                for buf in &mut self.buffers {
                    buf.visual_rows_cache = None;
                }
            }
            "dashboard_dismiss_on_split" => {
                let val = parse_option_bool(value)?;
                if val {
                    if !self
                        .replaceable_kinds
                        .contains(&crate::BufferKind::Dashboard)
                    {
                        self.replaceable_kinds.push(crate::BufferKind::Dashboard);
                    }
                } else {
                    self.replaceable_kinds
                        .retain(|k| *k != crate::BufferKind::Dashboard);
                }
            }
            "large_file_lines" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.large_file_lines = v.clamp(100, 1_000_000);
            }
            "degrade_threshold_chars" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.degrade_threshold_chars = v.clamp(10_000, 100_000_000);
            }
            "degrade_threshold_line_length" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.degrade_threshold_line_length = v.clamp(100, 1_000_000);
            }
            "display_region_debounce_ms" => {
                let v: u64 = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.display_region_debounce_ms = v.clamp(0, 5000);
            }
            "tab_width" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.tab_width = v.clamp(1, 32);
                // Force-recompute display regions on the next tick (existing
                // cached tab-expansion regions were sized for the OLD
                // tab_width) -- same explicit-force mechanism
                // toggle-inline-images/toggle-image-at-point already use.
                for buf in self.buffers.iter_mut() {
                    buf.display_regions_gen = u64::MAX;
                }
            }
            "syntax_reparse_debounce_ms" => {
                let v: u64 = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.syntax_reparse_debounce_ms = v.clamp(0, 5000);
            }
            "ambiguous_width" => {
                self.ambiguous_width_wide = match value {
                    "narrow" => false,
                    "wide" => true,
                    _ => return Err(format!("Invalid ambiguous_width: '{}' (expected narrow or wide)", value)),
                };
            }
            "control_char_width" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.control_char_width = v.clamp(0, 16);
            }
            // Babel options were registered + persisted but never applied to
            // their editor fields (dead config); wire them here so `:set` works.
            "babel_confirm" => {
                self.babel_confirm = parse_option_bool(value)?;
            }
            "babel_timeout" => {
                let v: u64 = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.babel_timeout = v.clamp(1, 3600);
            }
            "babel_trust_paths" => {
                // Comma-separated patterns; blank entries dropped so a trailing
                // comma can't become an empty pattern that matches by accident.
                self.babel_trust_paths = value
                    .split(',')
                    .map(str::trim)
                    .filter(|p| !p.is_empty())
                    .map(str::to_string)
                    .collect();
            }
            "babel_inherit_shell_env" => {
                self.babel_inherit_shell_env = parse_option_bool(value)?;
            }
            "babel_cxx_compiler" => {
                self.babel_cxx_compiler = value.to_string();
            }
            "babel_c_compiler" => {
                self.babel_c_compiler = value.to_string();
            }
            "babel_cxx_std" => {
                self.babel_cxx_std = value.to_string();
            }
            "org_agenda_files" => {
                return Err("Use :agenda-add / :agenda-remove to manage agenda files".to_string());
            }
            "kb_watcher_enabled" => {
                self.kb.watcher_enabled = parse_option_bool(value)?;
            }
            "kb_watcher_debounce_ms" => {
                let v: u64 = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb.watcher_debounce_ms = v.clamp(0, 60_000);
            }
            "kb_max_drain_events" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb.max_drain_events = v.clamp(1, 10_000);
            }
            "kb_max_node_bytes" => {
                self.kb.max_node_bytes = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
            }
            "kb_search_excerpt_length" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb.search_excerpt_length = v.clamp(50, 10_000);
            }
            "kb_search_max_results" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb.search_max_results = v.clamp(1, 100);
            }
            "kb_auto_register" => {
                self.kb.auto_register = parse_option_bool(value)?;
            }
            "kb_notes_dir" => {
                if value.is_empty() {
                    self.kb.notes_dir = None;
                } else {
                    let expanded = crate::file_picker::expand_tilde(value);
                    self.kb.notes_dir = Some(std::path::PathBuf::from(expanded));
                }
            }
            "kb_activity_tracking" => {
                self.kb.activity_tracking = parse_option_bool(value)?;
            }
            "kb_activity_decay" => {
                let v: f64 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb.activity_decay = v.clamp(0.0001, 1.0);
            }
            "kb_search_sort" => match value {
                "relevance" | "activity" | "alphabetical" | "recency" => {
                    self.kb.search_sort = value.to_string();
                }
                _ => {
                    return Err(format!(
                    "Invalid kb_search_sort: '{}' (expected: relevance, activity, alphabetical, recency)",
                    value
                ))
                }
            },
            "kb_storage_engine" => match value {
                "sqlite" | "sled" => {
                    self.kb.storage_engine = value.to_string();
                }
                _ => {
                    return Err(format!(
                        "Invalid kb_storage_engine: '{}' (expected: sqlite, sled)",
                        value
                    ))
                }
            },
            "kb_search_scope" => {
                // Freeform: "all" / "local" / "remote" / "project" / "<instance-name>".
                // A named instance must exist; the keywords always validate.
                // "project"/"project-only" mirror `resolve_kb_scope`'s own
                // token-matching exactly (case-insensitive, both spellings
                // accepted) — without both spellings here, the setter would
                // reject a token `resolve_kb_scope` fully supports and has
                // an existing test for.
                let trimmed = value.trim();
                let keyword = matches!(
                    trimmed.to_ascii_lowercase().as_str(),
                    "" | "all"
                        | "local"
                        | "local-only"
                        | "remote"
                        | "remote-only"
                        | "project"
                        | "project-only"
                );
                if !keyword && self.kb.registry.find(trimmed).is_none() {
                    return Err(format!(
                        "Invalid kb_search_scope: no KB instance named '{}' (expected: all, local, remote, project, or a registered instance name)",
                        trimmed
                    ));
                }
                self.kb.search_scope = if trimmed.is_empty() {
                    "all".to_string()
                } else {
                    trimmed.to_string()
                };
            }
            "kb_dailies_dir" => {
                if value.is_empty() {
                    self.kb.dailies_dir = None;
                } else {
                    let expanded = crate::file_picker::expand_tilde(value);
                    self.kb.dailies_dir = Some(std::path::PathBuf::from(expanded));
                }
            }
            "kb_daily_chain_gap_max" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb.daily_chain_gap_max = v.clamp(1, 365);
            }
            "kb_federated_max_fanout_instances" | "kb_remote_hub_timeout_ms" => {
                self.set_kb_federation_option(name, value)?
            }
            "kb_show_property_edges" => {
                self.kb.property_edges = mae_kb::PropertyEdgeReading::parse(value)
                    .ok_or_else(|| format!("Invalid value '{value}': expected declared or all"))?;
            }
            "format_on_save" => {
                self.format_on_save = parse_option_bool(value)?;
            }
            "spell_enabled" => {
                self.spell_enabled = parse_option_bool(value)?;
            }
            "ai_chat_enabled" => {
                self.ai_chat_enabled = parse_option_bool(value)?;
            }
            "ai_guidance_kb" => {
                // Deliberately NOT validated against `self.kb.registry` the
                // way `kb_search_scope` is (issue #370 drift fix): init.scm
                // evaluates BEFORE `init_kb_federation` populates the
                // registry (other options like `kb_notes_dir`/`daemon_mode`/
                // `kb_storage_engine` depend on that exact ordering, so
                // reordering bootstrap isn't an option), so an init.scm-set
                // name — including the shipped default "DevPractices" —
                // would ALWAYS fail eager validation here even though it
                // resolves correctly moments later. That's inconsistent with
                // this option's own documented contract: `guidance.rs`'s
                // `read_guidance_kb_context` is deliberately best-effort and
                // silently returns nothing for an unresolvable name rather
                // than erroring, specifically so "a missing/misconfigured
                // guidance KB must never break session startup" — the
                // setter rejecting the value outright was violating that
                // same guarantee at set-time instead of read-time. Accept
                // any string unconditionally; resolution happens lazily,
                // every time guidance context is built.
                let trimmed = value.trim();
                self.ai_guidance_kb = trimmed.to_string();
            }
            "ai_guidance_export_live_sync" => {
                self.ai_guidance_export_live_sync = parse_option_bool(value)?;
            }
            "ai_guidance_inline_budget_chars" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.ai_guidance_inline_budget_chars = v.clamp(0, 1_000_000);
            }
            "mcp_tools_tiered_by_default" => {
                self.mcp_tools_tiered_by_default = parse_option_bool(value)?;
            }
            "mcp_tool_category_allowlist" => {
                // Accept any string unconditionally, same posture as
                // `ai_guidance_kb` above: validation (unrecognized category
                // tokens are simply ignored) happens at read time via
                // `mae_ai::parse_categories`, never at set-time.
                self.mcp_tool_category_allowlist = value.trim().to_string();
            }
            "file_tree_focus_on_open" => {
                self.file_tree_focus_on_open = parse_option_bool(value)?;
            }
            "collab_server_address" => {
                self.collab.server_address = value.to_string();
            }
            "collab_auto_connect" => {
                self.collab.auto_connect = parse_option_bool(value)?;
            }
            "collab_auto_share" => {
                self.collab.auto_share = parse_option_bool(value)?;
            }
            "collab_reconnect_interval" => {
                let v: u64 = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.collab.reconnect_interval = v.clamp(1, 300);
            }
            "collab_user_name" => {
                self.collab.user_name = value.to_string();
            }
            "collab_write_timeout_ms" => {
                let v: u64 = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.collab.write_timeout_ms = v.clamp(500, 60_000);
            }
            "collab_max_pending_updates" => {
                self.collab.max_pending_updates = parse_option_int(value)? as u64;
            }
            "collab_reconnect_backoff_factor" => {
                let v = parse_option_int(value)? as u64;
                self.collab.reconnect_backoff_factor = v.clamp(1, 10);
            }
            "collab_max_reconnect_attempts" => {
                self.collab.max_reconnect_attempts = parse_option_int(value)? as u64;
            }
            "collab_batch_update_ms" => {
                self.collab.batch_update_ms = parse_option_int(value)? as u64;
            }
            "collab_command_queue_size" => {
                let v = parse_option_int(value)? as u64;
                // Bounded channel capacity: keep at least 1 slot; cap to avoid an
                // unbounded-in-practice queue that would defeat backpressure.
                self.collab.command_queue_size = v.clamp(1, 65_536);
            }
            "collab_force_sync_debounce_secs" => {
                self.collab.force_sync_debounce_secs = parse_option_int(value)? as u64;
            }
            "collab_daemon_start_grace_ms" => {
                let v = parse_option_int(value)? as u64;
                self.collab.daemon_start_grace_ms = v.clamp(0, 60_000);
            }
            "collab_host_key_prompt_timeout_secs" => {
                let v = parse_option_int(value)? as u64;
                // Fail-closed prompt wait; keep a sane floor so it can't be set to
                // effectively "never prompt / instantly reject".
                self.collab.host_key_prompt_timeout_secs = v.clamp(5, 3600);
            }
            "collab_auto_resolve_paths" => {
                self.collab.auto_resolve_paths = parse_option_bool(value)?;
            }
            "collab_default_save_dir" => {
                self.collab.default_save_dir = value.to_string();
            }
            "collab_save_on_remote_update" => {
                self.collab.save_on_remote_update = parse_option_bool(value)?;
            }
            "collab_heartbeat_interval" => {
                self.collab.heartbeat_interval = parse_option_int(value)? as u64;
            }
            "collab_kb_sync_mode" => match value {
                "manual" | "on_save" => self.collab.kb_sync_mode = value.to_string(),
                _ => {
                    return Err(format!(
                        "Invalid kb_sync_mode: '{}' (expected 'manual' or 'on_save')",
                        value
                    ))
                }
            },
            "collab_fence_resolution" => match value {
                "prompt" | "auto" => self.collab.fence_resolution = value.to_string(),
                _ => {
                    return Err(format!(
                        "Invalid collab_fence_resolution: '{}' (expected 'prompt' or 'auto')",
                        value
                    ))
                }
            },
            "collab_psk" => {
                self.collab.psk = value.to_string();
            }
            "collab_psk_command" => {
                self.collab.psk_command = value.to_string();
            }
            "collab_auth_mode" => match value {
                "none" | "psk" | "key" => self.collab.auth_mode = value.to_string(),
                _ => {
                    return Err(format!(
                        "Invalid collab_auth_mode: '{value}' (expected 'none', 'psk', or 'key')"
                    ))
                }
            },
            "collab_host_key_policy" => match value {
                "prompt" | "accept-new" | "strict" => {
                    self.collab.host_key_policy = value.to_string();
                    // B-21: propagate to the live cell the background collab task's
                    // host-key verifier reads, so the change is honored on the next
                    // connect without a relaunch.
                    if let Ok(mut p) = self.collab.host_key_policy_live.lock() {
                        *p = value.to_string();
                    }
                }
                _ => {
                    return Err(format!(
                        "Invalid collab_host_key_policy: '{value}' (expected 'prompt', \
                         'accept-new', or 'strict')"
                    ))
                }
            },
            "collab_tls" => {
                self.collab.tls = parse_option_bool(value)?;
            }
            "daemon_mode" => {
                let mode = crate::editor::kb_state::DaemonMode::parse(value).ok_or_else(|| {
                    format!("Invalid daemon_mode '{value}' (expected off|on-demand|shared)")
                })?;
                self.kb.daemon_mode = mode;
                // Keep the runtime connection gate in sync with the configured mode.
                self.kb.daemon_enabled = mode.connects();
                self.kb.daemon_alias.mode_explicit = true;
                self.kb_report_daemon_alias();
            }
            "daemon_enabled" => {
                // Back-compat alias (true ⇒ on-demand, false ⇒ off). It only
                // decides while `daemon_mode` has not been set: #1309.
                let enabled = parse_option_bool(value)?;
                self.kb.daemon_alias.value = Some(enabled);
                if !self.kb.daemon_alias.mode_explicit {
                    self.kb.daemon_enabled = enabled;
                    self.kb.daemon_mode = crate::editor::kb_state::DaemonMode::from_alias(enabled);
                }
                self.kb_report_daemon_alias();
            }
            "daemon_default" => {
                self.kb.daemon_default = parse_option_bool(value)?;
                // Recompute whether the daemon hosts the primary right now (Phase D).
                self.refresh_daemon_host_state();
            }
            "daemon_socket" => {
                // Empty ⇒ auto-resolve to the daemon's runtime socket (the option's
                // default), so a config with `daemon.socket = ""` / an unset value
                // still connects without a hardcoded path.
                self.kb.daemon_socket = if value.trim().is_empty() {
                    crate::editor::kb_state::default_daemon_socket()
                } else {
                    std::path::PathBuf::from(value)
                };
            }
            "daemon_cache_size" => {
                let v = parse_option_int(value)?;
                if v < 0 {
                    return Err("daemon_cache_size must be non-negative".into());
                }
                self.kb.daemon_cache_size = v as usize;
            }
            "fill_column" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.fill_column = v.clamp(20, 200);
            }
            "notify_route_info" => self.notifications.route_info = parse_notify_surface(value)?,
            "notify_route_success" => {
                self.notifications.route_success = parse_notify_surface(value)?
            }
            "notify_route_warning" => {
                self.notifications.route_warning = parse_notify_surface(value)?
            }
            "notify_route_error" => self.notifications.route_error = parse_notify_surface(value)?,
            "notify_route_action_required" => {
                self.notifications.route_action_required = parse_notify_surface(value)?
            }
            "notify_badge_min_severity" => {
                self.notifications.badge_min_severity =
                    crate::notifications::Severity::parse(value).ok_or_else(|| {
                        format!(
                            "Invalid severity '{}' (expected info|success|warning|error|action-required)",
                            value
                        )
                    })?
            }
            "which_key_idle_delay" => {
                let v: u64 = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.which_key_idle_delay = v.clamp(0, 60_000);
            }
            "kb_preview_idle_delay" => {
                let v: u64 = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_preview_idle_delay = v.clamp(0, 60_000);
            }
            "kb_preview_on_hover" => {
                self.kb_preview_on_hover = parse_option_bool(value)?;
            }
            "kb_preview_max_lines" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_preview_max_lines = v.clamp(1, 50);
            }
            "kb_graph_default_depth" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_graph_default_depth = v.clamp(0, 10);
            }
            "kb_graph_include_backlinks" => {
                self.kb_graph_include_backlinks = parse_option_bool(value)?;
            }
            "kb_graph_node_count_cap" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_graph_node_count_cap = v.clamp(10, 5000);
            }
            "kb_graph_node_radius" => {
                let v: u32 = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_graph_node_radius = v.clamp(1, 500);
            }
            "kb_graph_node_size_by_degree" => {
                self.kb_graph_node_size_by_degree = parse_option_bool(value)?;
            }
            "kb_graph_node_degree_scale" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_graph_node_degree_scale = v.clamp(0.0, 200.0);
            }
            "kb_graph_node_size_scales_with_zoom" => {
                self.kb_graph_node_size_scales_with_zoom = parse_option_bool(value)?;
            }
            "kb_graph_node_zoom_scale_exponent" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_graph_node_zoom_scale_exponent = v.clamp(0.0, 2.0);
            }
            "kb_graph_node_min_radius" => {
                let v: u32 = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_graph_node_min_radius = v.clamp(1, 500);
            }
            "kb_graph_node_max_radius" => {
                let v: u32 = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_graph_node_max_radius = v.clamp(1, 500);
            }
            "kb_graph_label_zoom_threshold" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_graph_label_zoom_threshold = v.clamp(0.0, 10.0);
            }
            "kb_graph_label_declutter_enabled" => {
                self.kb_graph_label_declutter_enabled = parse_option_bool(value)?;
            }
            "kb_graph_edge_curvature" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_graph_edge_curvature = v.clamp(0.0, 1.0);
            }
            "kb_graph_edge_alpha" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_graph_edge_alpha = v.clamp(0.0, 1.0);
            }
            "kb_graph_edge_width" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_graph_edge_width = v.clamp(0.1, 20.0);
            }
            "kb_graph_edge_weight_alpha_floor" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_graph_edge_weight_alpha_floor = v.clamp(0.0, 1.0);
            }
            "kb_graph_edge_taper_enabled" => {
                self.kb_graph_edge_taper_enabled = parse_option_bool(value)?;
            }
            "kb_graph_edge_taper_strength" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_graph_edge_taper_strength = v.clamp(0.0, 1.0);
            }
            "kb_graph_boundary_stub_label_always_shown" => {
                self.kb_graph_boundary_stub_label_always_shown = parse_option_bool(value)?;
            }
            "kb_graph_color_tween_enabled" => {
                self.kb_graph_color_tween_enabled = parse_option_bool(value)?;
            }
            "kb_graph_color_tween_duration_ms" => {
                let v: u32 = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_graph_color_tween_duration_ms = v.clamp(0, 10_000);
            }
            "kb_graph_node_border_enabled" => {
                self.kb_graph_node_border_enabled = parse_option_bool(value)?;
            }
            "kb_graph_node_saturation_cap" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_graph_node_saturation_cap = v.clamp(0.0, 1.0);
            }
            "kb_split_ratio" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.display_policy.set_ratio_override(crate::BufferKind::Kb, v);
            }
            "messages_split_ratio" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.display_policy
                    .set_ratio_override(crate::BufferKind::Messages, v);
            }
            "shell_split_ratio" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.display_policy
                    .set_ratio_override(crate::BufferKind::Shell, v);
            }
            "debug_panel_split_ratio" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.display_policy
                    .set_ratio_override(crate::BufferKind::Debug, v);
            }
            "file_tree_split_ratio" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.display_policy
                    .set_ratio_override(crate::BufferKind::FileTree, v);
            }
            "notifications_split_ratio" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.display_policy
                    .set_ratio_override(crate::BufferKind::Notifications, v);
            }
            "kb_graph_split_ratio" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.display_policy
                    .set_ratio_override(crate::BufferKind::Graph, v);
            }
            "agent_display_split_ratio" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.agent_display_split_ratio = v.clamp(0.1, 0.9);
            }
            "ai_conversation_split_ratio" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.ai_conversation_split_ratio = v.clamp(0.1, 0.9);
            }
            "kb_graph_font_size" => {
                let v: u32 = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_graph_font_size = v.clamp(1, 200);
            }
            "kb_graph_layout_iterations" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_graph_layout_iterations = v.clamp(0, 10_000);
            }
            "kb_graph_layout_kind_clustering" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_graph_layout_kind_clustering = v.clamp(0.0, 1.0);
            }
            "kb_graph_layout_spacing_scale" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_graph_layout_spacing_scale = v.clamp(0.1, 25.0);
            }
            "kb_graph_zoom_to_fit_margin" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_graph_zoom_to_fit_margin = v.clamp(0.05, 1.0);
            }
            "kb_graph_layout_algorithm" => {
                let algo = crate::graph_view::GraphLayoutAlgorithm::parse(value).ok_or_else(
                    || format!("Invalid kb_graph_layout_algorithm '{value}' (expected force|chord)"),
                )?;
                self.kb_graph_layout_algorithm = algo;
            }
            "kb_graph_follow_current_node" => {
                self.kb_graph_follow_current_node = parse_option_bool(value)?;
            }
            "kb_graph_animate" => {
                self.kb_graph_animate = parse_option_bool(value)?;
            }
            "kb_graph_hover_enabled" => {
                self.kb_graph_hover_enabled = parse_option_bool(value)?;
            }
            "kb_graph_view_overlay_dim_opacity" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_graph_view_overlay_dim_opacity = v.clamp(0.0, 1.0);
            }
            "kb_graph_view_mode" => {
                let mode = crate::graph_view::GraphViewMode::parse(value).ok_or_else(|| {
                    format!("Invalid kb_graph_view_mode '{value}' (expected single|multi)")
                })?;
                self.kb_graph_view_mode = mode;
            }
            "kb_graph_multi_kb_max_related_instances" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_graph_multi_kb_max_related_instances = v.clamp(1, 50);
            }
            "kb_graph_multi_kb_scope" => {
                let scope = crate::graph_view::GraphMultiKbScope::parse(value).ok_or_else(|| {
                    format!("Invalid kb_graph_multi_kb_scope '{value}' (expected linked|all)")
                })?;
                self.kb_graph_multi_kb_scope = scope;
            }
            "kb_graph_multi_kb_grid_gap_factor" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_graph_multi_kb_grid_gap_factor = v.clamp(0.0, 10.0);
            }
            "kb_graph_multi_kb_full_corpus" => {
                self.kb_graph_multi_kb_full_corpus = parse_option_bool(value)?;
            }
            "kb_graph_full_corpus_node_cap" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_graph_full_corpus_node_cap = v.clamp(100, 50_000);
            }
            "kb_graph_doi_zoom_threshold" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_graph_doi_zoom_threshold = v.clamp(0.0, 10.0);
            }
            "kb_graph_doi_distance_falloff" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_graph_doi_distance_falloff = v.clamp(0, 50);
            }
            "kb_graph_dense_cluster_threshold" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_graph_dense_cluster_threshold = v.clamp(1, 100_000);
            }
            "kb_graph_min_legible_radius_px" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_graph_min_legible_radius_px = v.clamp(0.0, 1000.0);
            }
            "kb_graph_cluster_group_by" => {
                let group_by = crate::graph_view::ClusterGroupBy::parse(value).ok_or_else(|| {
                    format!("Invalid kb_graph_cluster_group_by '{value}' (expected kind|degree_bucket)")
                })?;
                self.kb_graph_cluster_group_by = group_by;
            }
            "kb_graph_wedge_enabled" => {
                self.kb_graph_wedge_enabled = parse_option_bool(value)?;
            }
            "kb_graph_wedge_corner_radius_fraction" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_graph_wedge_corner_radius_fraction = v.clamp(0.0, 1.0);
            }
            "kb_graph_wedge_hover_growth_factor" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_graph_wedge_hover_growth_factor = v.clamp(1.0, 10.0);
            }
            "kb_graph_wedge_neighbor_growth_fraction" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_graph_wedge_neighbor_growth_fraction = v.clamp(0.0, 10.0);
            }
            "kb_graph_wedge_gap_radians" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_graph_wedge_gap_radians = v.clamp(0.0, std::f32::consts::PI);
            }
            "kb_export_default_depth" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_export_default_depth = v.clamp(1, 20);
            }
            "kb_export_max_depth" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_export_max_depth = v.clamp(1, 20);
            }
            "kb_export_default_node_cap" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_export_default_node_cap = v.clamp(1, 5000);
            }
            "kb_export_max_node_cap" => {
                let v: usize = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_export_max_node_cap = v.clamp(10, 5000);
            }
            "kb_export_hover_growth_factor" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_export_hover_growth_factor = v.clamp(1.0, 5.0);
            }
            "kb_export_stroke_buffer_px" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_export_stroke_buffer_px = v.clamp(0.0, 50.0);
            }
            "kb_export_cosmetic_cushion_px" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_export_cosmetic_cushion_px = v.clamp(0.0, 200.0);
            }
            "kb_export_min_onscreen_radius_px" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_export_min_onscreen_radius_px = v.clamp(1.0, 200.0);
            }
            "kb_export_initial_pad_px" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_export_initial_pad_px = v.clamp(0.0, 500.0);
            }
            "kb_export_edge_pull_back" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_export_edge_pull_back = v.clamp(0.0, 1.0);
            }
            "kb_export_wedge_gap_radians" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_export_wedge_gap_radians = v.clamp(0.0, 0.5);
            }
            "kb_export_history_depth_cap" => {
                let v: u32 = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_export_history_depth_cap = v.clamp(1, 100);
            }
            "kb_export_wedge_corner_radius_fraction" => {
                let v: f32 = value
                    .parse()
                    .map_err(|_| format!("Invalid float: '{}'", value))?;
                self.kb_export_wedge_corner_radius_fraction = v.clamp(0.0, 1.0);
            }
            "kb_export_search_debounce_ms" => {
                let v: u32 = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_export_search_debounce_ms = v.clamp(0, 5000);
            }
            "kb_export_ui_transition_ms" => {
                let v: u32 = value
                    .parse()
                    .map_err(|_| format!("Invalid integer: '{}'", value))?;
                self.kb_export_ui_transition_ms = v.clamp(0, 5000);
            }
            // Same real gap `get_option`'s matching fallback comment
            // describes, on the write side: `def_name` already resolved
            // via `find()` above, so it's a REGISTERED option, just with
            // no hardcoded Rust field above -- but that's true of two
            // different cases, and they must not be handled the same way.
            //
            // Case 1: a genuine dynamically-registered option
            // (`OptionRegistry::register_dynamic`, e.g. Scheme's
            // `(define-option! ...)`) -- `dynamic_value` returns `Some`,
            // seeded at registration time. This is the case this fix
            // exists for: validate (kind-aware, matching the
            // parse-then-assign shape every hardcoded arm above already
            // follows), then write through to `OptionRegistry`'s value
            // store.
            //
            // Case 2: a HARDCODED option (registered via `register`, not
            // `register_dynamic`) that's simply missing a match arm above
            // -- an editor bug, not a user error. `dynamic_value` returns
            // `None` here, since it was never seeded via
            // `register_dynamic`. The registry-wide completeness guard
            // this codebase already has for the read side
            // (`every_registered_option_is_reachable_via_get_option`,
            // `crates/core/src/editor/tests/option_tests.rs`) exists
            // specifically because this exact gap shape (registered but
            // unwired) has happened for real more than once. Silently
            // calling `set_dynamic_value` here would be a no-op (nothing
            // to update — this name was never in `dynamic_values`) that
            // reports success anyway, converting what used to be a loud
            // `Err("Unknown option: ...")` — the exact signal that caught
            // those earlier gaps — into a value that looks like it was
            // set but never actually changed anywhere. Must still error,
            // not silently no-op.
            _ => self.set_option_rest(&def_name, value)?,
        }
        // ADR-063 Phase B: record that this option was explicitly set (by init.scm,
        // `:set`, or an MCP/Scheme `set-option!` call) — distinct from "still at its
        // Rust-level initial value by coincidence". This is the single chokepoint every
        // explicit set already passes through, so tracking it here is reusable for any
        // future option wanting a runtime-computed conditional default (not just
        // `ai_guidance_export_live_sync`) without re-deriving this per-option.
        self.explicitly_set_options.insert(def_name.to_string());
        let (current, _) = self
            .get_option(&def_name)
            .ok_or_else(|| format!("internal: option '{}' not found after set", def_name))?;
        // Fire parameterized option-change hook (e.g. "option-change:font_size")
        self.fire_hook(&format!("option-change:{}", def_name));
        Ok(format!("{} = {}", def_name, current))
    }

    /// Persist an option's current value to `~/.config/mae/init.scm`.
    ///
    /// Writes a `(set-option! "name" "value")` call between sentinel markers.
    /// User's own `(set-option!)` calls outside the markers take precedence
    /// (evaluated after, since Scheme is sequential).
    /// @ai-caution: [security] Principle #16's **fourth** config-write path.
    /// CLAUDE.md named three surfaces that refuse `~/.config/mae/**` for an
    /// agent (`create_file`, `rename_file`, AI-originated buffer saves); this
    /// writes the same file and was in none of them. Four surfaces funnel
    /// here — the `set_option` MCP tool's `persist` flag, `(set-option-save!)`
    /// through `eval_scheme`, the `:set-save` command mirror, and the
    /// `--set-save` CLI flag — so the check belongs at this chokepoint, not
    /// replicated at each of them (principle #15: one owner, not N copies).
    ///
    /// The condition is AI-origin, not tier, matching
    /// `Editor::refuse_untrusted_write`: a human's `:set-save`
    /// must keep working, since init.scm is *their* primary config surface.
    /// Gating on tier instead would break the human path and still leave a
    /// Privileged agent able to make its own authority permanent.
    pub fn save_option_to_init(&self, name: &str) -> Result<String, String> {
        // @ai-caution: [test-safety] This writes the *developer's own*
        // `~/.config/mae/init.scm` when a test reaches it, because the path
        // comes from ambient `$XDG_CONFIG_HOME`/`$HOME`. Dispatching every
        // builtin in a test did exactly that. A test that means to exercise
        // persistence must point XDG at scratch space and say so via
        // `effect_sandbox::with_external_effects`. See [`crate::effect_sandbox`].
        if crate::external_effects_blocked!() {
            return Err(format!(
                "Refused: persisting '{name}' would write the real user config \
                 directory from a test. Point XDG_CONFIG_HOME at a temp dir and wrap \
                 the call in effect_sandbox::with_external_effects.",
            ));
        }
        if self.is_ai_originated_dispatch() {
            return Err(format!(
                "Refused: persisting '{name}' would write MAE's own configuration \
                 (init.scm), which governs what tools are permitted and is evaluated \
                 at full authority on the next launch. An AI session may not write it \
                 — ask the user to make this change. The runtime value was still set \
                 for this session.",
            ));
        }
        let (value, def) = self
            .get_option(name)
            .ok_or_else(|| format!("Unknown option: {}", name))?;

        let config_dir = if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME") {
            std::path::PathBuf::from(xdg).join("mae")
        } else if let Ok(home) = std::env::var("HOME") {
            std::path::PathBuf::from(home).join(".config").join("mae")
        } else {
            return Err("Cannot determine config directory".into());
        };

        std::fs::create_dir_all(&config_dir)
            .map_err(|e| format!("Failed to create config dir: {}", e))?;

        let init_path = config_dir.join("init.scm");
        let content = if init_path.exists() {
            std::fs::read_to_string(&init_path)
                .map_err(|e| format!("Failed to read init.scm: {}", e))?
        } else {
            String::new()
        };

        // Escape backslashes and quotes so a value containing either (e.g. a
        // shell command in ai_api_key_command) still writes a valid Scheme
        // string literal instead of corrupting init.scm on next load.
        let escaped_value = crate::options::scheme_string_literal(&value);
        let set_line = format!("(set-option! \"{}\" \"{}\")", def.name, escaped_value);
        let pattern = format!("(set-option! \"{}\"", def.name);

        const MARKER_START: &str = ";; --- MAE managed options ---";
        const MARKER_END: &str = ";; --- end managed options ---";

        // Audit #599.1: the branch predicate MUST be the same predicate the
        // rewrite below uses. It was `content.contains(&pattern)` — a
        // substring test — while the rewrite only replaces lines that *start*
        // with the pattern. Any commented-out (`;; (set-option! "x" ...)`) or
        // nested (`(begin (set-option! "x" ...))`) occurrence therefore
        // selected the replace branch, replaced nothing, wrote the file back
        // unchanged, and still reported "Saved". A commented-out example line
        // is exactly what MAE's own init.scm template is full of, so this fired
        // on the most ordinary config there is.
        let has_settable_line = |c: &str| {
            c.lines()
                .any(|line| line.trim_start().starts_with(&pattern))
        };
        let new_content = if has_settable_line(&content) {
            // Replace existing line containing this option
            content
                .lines()
                .map(|line| {
                    if line.trim_start().starts_with(&pattern) {
                        set_line.as_str()
                    } else {
                        line
                    }
                })
                .collect::<Vec<_>>()
                .join("\n")
        } else if content.contains(MARKER_START) {
            // Append before end marker
            content.replace(MARKER_END, &format!("{}\n{}", set_line, MARKER_END))
        } else {
            // Create managed section
            format!(
                "{}\n\n{}\n{}\n{}\n",
                content.trim_end(),
                MARKER_START,
                set_line,
                MARKER_END,
            )
        };

        std::fs::write(&init_path, new_content)
            .map_err(|e| format!("Failed to write init.scm: {}", e))?;

        Ok(format!(
            "Saved {} = {} to {}",
            def.name,
            value,
            init_path.display()
        ))
    }

    /// Legacy: persist to config.toml. Kept for backward compatibility
    /// with `persist_editor_preference()` in the binary crate.
    pub fn save_option_to_config(&self, name: &str) -> Result<String, String> {
        // Delegate to init.scm — the sole user config surface going forward
        self.save_option_to_init(name)
    }

    /// Open a scratch `*Options*` buffer listing all options with current values.
    pub fn show_all_options(&mut self) {
        let mut lines = Vec::new();
        lines.push("Editor Options".to_string());
        lines.push("==============".to_string());
        lines.push(String::new());
        lines.push(format!(
            "{:<25} {:<10} {:<15} {}",
            "Option", "Type", "Current", "Default"
        ));
        lines.push(format!(
            "{:<25} {:<10} {:<15} {}",
            "------", "----", "-------", "-------"
        ));
        for def in self.option_registry.list() {
            let current = match self.get_option(&def.name) {
                Some((v, _)) => v,
                None => "?".to_string(),
            };
            lines.push(format!(
                "{:<25} {:<10} {:<15} {}",
                def.name, def.kind, current, def.default_value
            ));
        }
        lines.push(String::new());
        lines.push(
            "Use :set <option> <value> to change, :set <option> to toggle booleans.".to_string(),
        );
        lines.push("Use :set-save <option> [value] to persist to init.scm.".to_string());
        lines.push("Use :describe-option <name> or SPC h o for documentation.".to_string());

        let content = lines.join("\n");
        let mut buf = crate::buffer::Buffer::new();
        buf.name = "*Options*".to_string();
        buf.replace_contents(&content);
        buf.modified = false;
        buf.read_only = true;

        let buf_idx = self.buffers.len();
        self.buffers.push(buf);
        self.display_buffer(buf_idx);
    }

    /// Show active modules in a read-only buffer.
    ///
    /// - No argument: summary table with description column + totals.
    /// - With argument (`:describe-module org`): full detail for one module.
    pub fn show_module_report(&mut self, module_name: Option<&str>) {
        if let Some(name) = module_name {
            self.show_module_detail(name);
        } else {
            self.show_module_summary();
        }
    }

    fn show_module_summary(&mut self) {
        let mut lines = Vec::new();
        lines.push("Active Modules".to_string());
        lines.push("==============".to_string());
        lines.push(String::new());

        if self.active_modules.is_empty() {
            lines.push("No modules loaded.".to_string());
        } else {
            lines.push(format!(
                "{:<20} {:<10} {:<10} {:<12} {}",
                "Module", "Version", "Status", "Category", "Description"
            ));
            lines.push(format!(
                "{:<20} {:<10} {:<10} {:<12} {}",
                "------", "-------", "------", "--------", "-----------"
            ));
            let mut loaded = 0usize;
            let mut failed = 0usize;
            for m in &self.active_modules {
                lines.push(format!(
                    "{:<20} {:<10} {:<10} {:<12} {}",
                    m.name, m.version, m.status, m.category, m.description
                ));
                if m.status == "loaded" {
                    loaded += 1;
                } else if m.status.starts_with("failed") {
                    failed += 1;
                }
            }
            lines.push(String::new());
            lines.push(format!(
                "Total: {} modules ({} loaded, {} failed)",
                self.active_modules.len(),
                loaded,
                failed
            ));
            lines.push(String::new());
            lines.push("Press Enter on a module name to see details.".to_string());
        }

        let content = lines.join("\n");
        let mut buf = crate::buffer::Buffer::new();
        buf.name = "*Modules*".to_string();
        buf.replace_contents(&content);
        buf.modified = false;
        buf.read_only = true;
        buf.kind = crate::buffer::BufferKind::Modules;

        let buf_idx = self.buffers.len();
        self.buffers.push(buf);
        self.display_buffer(buf_idx);
    }

    fn show_module_detail(&mut self, name: &str) {
        let m = match self.active_modules.iter().find(|m| m.name == name) {
            Some(m) => m.clone(),
            None => {
                self.set_status(format!("Module '{}' not found", name));
                return;
            }
        };

        let mut lines = Vec::new();
        lines.push(format!(
            "Module: {}  v{}  [{}]",
            m.name, m.version, m.status
        ));
        lines.push("================================".to_string());
        lines.push(m.description.clone());
        lines.push(String::new());

        lines.push(format!("{:<16}{}", "Category:", m.category));
        lines.push(format!("{:<16}{}", "Path:", m.path));
        if m.depends.is_empty() {
            lines.push(format!("{:<16}(none)", "Dependencies:"));
        } else {
            lines.push(format!("{:<16}{}", "Dependencies:", m.depends.join(", ")));
        }
        lines.push(String::new());

        // Flags section
        if !m.flags.is_empty() {
            lines.push("Flags:".to_string());
            for (flag, doc) in &m.flags {
                let enabled = m.enabled_flags.contains(&format!("+{}", flag));
                let tag = if enabled { "[enabled]" } else { "[disabled]" };
                lines.push(format!("  +{:<14} {:<40} {}", flag, doc, tag));
            }
            lines.push(String::new());
        }

        // Commands section
        lines.push(format!("Commands ({}):", m.commands.len()));
        if m.commands.is_empty() {
            lines.push("  (none)".to_string());
        } else {
            // Show in rows of 4
            for chunk in m.commands.chunks(4) {
                lines.push(format!("  {}", chunk.join(", ")));
            }
        }
        lines.push(String::new());

        // Options section
        lines.push(format!("Options ({}):", m.options.len()));
        if m.options.is_empty() {
            lines.push("  (none)".to_string());
        } else {
            for opt in &m.options {
                lines.push(format!("  {}", opt));
            }
        }
        lines.push(String::new());

        // Keybindings section — look up keymap with same name as module
        if let Some(km) = self.keymaps.get(&m.name) {
            let bindings: Vec<_> = km.bindings().collect();
            lines.push(format!(
                "Keybindings ({} keymap, {} bindings):",
                m.name,
                bindings.len()
            ));
            let mut sorted: Vec<_> = bindings
                .iter()
                .map(|(seq, cmd)| (crate::keymap::format_key_seq(seq), (*cmd).clone()))
                .collect();
            sorted.sort_by(|a, b| a.0.cmp(&b.0));
            for (key, cmd) in &sorted {
                lines.push(format!("  {:<20} {}", key, cmd));
            }
        } else {
            lines.push("Keybindings: (no dedicated keymap)".to_string());
        }

        let content = lines.join("\n");
        let mut buf = crate::buffer::Buffer::new();
        buf.name = format!("*Module: {}*", m.name);
        buf.replace_contents(&content);
        buf.modified = false;
        buf.read_only = true;

        let buf_idx = self.buffers.len();
        self.buffers.push(buf);
        self.display_buffer(buf_idx);
    }

    /// The health report a health surface shows, under
    /// `kb_show_property_edges` (ADR-121 D1), and why property links are left
    /// out when the layer cannot read them. Prefer the query layer (Phase D:
    /// the daemon's cozo under a thin primary, else the local cozo via
    /// FederatedQuery), then the local store. Under a thin primary the local
    /// store is empty, so routing through the query layer is what makes the
    /// report accurate. No error channel on this display path: log and fall
    /// back to the local store rather than show an empty report (ADR-086).
    pub(crate) fn kb_health_report_for_display(
        &self,
    ) -> (Option<mae_kb::store::HealthReport>, Option<String>) {
        let reading = self.kb.property_edges;
        let local_store_report = || {
            self.kb.store.as_ref().and_then(|s| {
                let (read, _) = mae_kb::read_or_declared(reading, |r| s.health_report_for(r));
                read.map_err(
                    |e| tracing::warn!(error = %e, "Local KB store failed computing health report"),
                )
                .ok()
            })
        };
        let Some(q) = self.kb.query_layer() else {
            return (local_store_report(), None);
        };
        let (read, note) = mae_kb::read_or_declared(reading, |r| q.health_report_for(r));
        let report = match read {
            Ok(report) => report.or_else(local_store_report),
            Err(e) => {
                tracing::warn!(
                    error = %e,
                    "KB query layer failed computing health report; falling back to the local store"
                );
                local_store_report()
            }
        };
        (report, note)
    }

    pub fn show_kb_health_report(&mut self) {
        let mut lines = Vec::new();
        lines.push("KB Health Report".to_string());
        lines.push("================".to_string());
        lines.push(String::new());

        let (store_report, note) = self.kb_health_report_for_display();
        if let Some(ref report) = store_report {
            lines.push(format!(
                "Source: CozoDB ({})",
                self.kb
                    .store
                    .as_ref()
                    .map(|s| s.backend_name())
                    .unwrap_or("?")
            ));
            lines.extend(property_edges_lines(
                self.kb.property_edges,
                note.as_deref(),
            ));
            lines.push(format!("Total nodes: {}", report.total_nodes));
            lines.push(format!("Total links: {}", report.total_links));
            if report.total_nodes > 0 {
                lines.push(format!(
                    "Avg links/node: {:.1}",
                    report.total_links as f64 / report.total_nodes as f64
                ));
            }
            lines.push(String::new());

            // Namespace counts.
            lines.push("Namespace Counts".to_string());
            lines.push("----------------".to_string());
            let mut ns: Vec<_> = report.namespace_counts.iter().collect();
            ns.sort_by(|a, b| b.1.cmp(a.1));
            for (name, count) in &ns {
                lines.push(format!("  {:<20} {}", name, count));
            }
            lines.push(String::new());

            // By kind.
            lines.push("By Kind".to_string());
            lines.push("-------".to_string());
            let mut kinds: Vec<_> = report.by_kind.iter().collect();
            kinds.sort_by(|a, b| b.1.cmp(a.1));
            for (kind, count) in &kinds {
                lines.push(format!("  {:<20} {}", kind, count));
            }
            lines.push(String::new());

            // By relationship type.
            if !report.by_rel_type.is_empty() {
                lines.push("By Relationship Type".to_string());
                lines.push("--------------------".to_string());
                let mut rels: Vec<_> = report.by_rel_type.iter().collect();
                rels.sort_by(|a, b| b.1.cmp(a.1));
                for (rt, count) in &rels {
                    lines.push(format!("  {:<20} {}", rt, count));
                }
                lines.push(String::new());
            }

            // Orphan nodes.
            lines.push(format!("Orphan Nodes ({})", report.orphan_ids.len()));
            lines.push("------------".to_string());
            if report.orphan_ids.is_empty() {
                lines.push("  (none)".to_string());
            } else {
                for id in &report.orphan_ids {
                    lines.push(format!("  {}", id));
                }
            }
            lines.push(String::new());

            // Broken links.
            lines.push(format!("Broken Links ({})", report.broken_links.len()));
            lines.push("------------".to_string());
            if report.broken_links.is_empty() {
                lines.push("  (none)".to_string());
            } else {
                use mae_kb::BrokenLinkReason;
                let mut deleted: Vec<_> = report
                    .broken_links
                    .iter()
                    .filter(|b| b.reason == BrokenLinkReason::TargetNotFound)
                    .collect();
                let mut malformed: Vec<_> = report
                    .broken_links
                    .iter()
                    .filter(|b| b.reason == BrokenLinkReason::MalformedId)
                    .collect();
                deleted.sort_by_key(|b| &b.target);
                malformed.sort_by_key(|b| &b.target);
                if !deleted.is_empty() {
                    lines.push(format!("  Missing targets ({}):", deleted.len()));
                    for b in &deleted {
                        lines.push(format!("    {} —[{}]→ {}", b.source, b.rel_type, b.target));
                    }
                }
                if !malformed.is_empty() {
                    lines.push(format!("  Malformed IDs ({}):", malformed.len()));
                    for b in &malformed {
                        lines.push(format!("    {} → {:?}", b.source, b.target));
                    }
                }
            }
            lines.push(String::new());

            // Hub nodes.
            if !report.hub_nodes.is_empty() {
                lines.push("Hub Nodes (top 10 by in-degree)".to_string());
                lines.push("-------------------------------".to_string());
                for (id, degree) in &report.hub_nodes {
                    lines.push(format!("  {:<40} {}", id, degree));
                }
                lines.push(String::new());
            }
        } else {
            // Fallback: in-memory KnowledgeBase report.
            lines.push("Source: in-memory (CozoDB store not available)".to_string());
            let why = "the in-memory report reads note-text links only";
            lines.extend(property_edges_lines(self.kb.property_edges, Some(why)));
            let report = self.kb.primary.health_report();
            lines.push(format!("Total nodes: {}", report.total_nodes));
            lines.push(format!("Total links: {}", report.total_links));
            lines.push(String::new());

            lines.push("Namespace Counts".to_string());
            lines.push("----------------".to_string());
            let mut ns: Vec<_> = report.namespace_counts.iter().collect();
            ns.sort_by(|a, b| b.1.cmp(a.1));
            for (name, count) in &ns {
                lines.push(format!("  {:<20} {}", name, count));
            }
            lines.push(String::new());

            lines.push(format!("Orphan Nodes ({})", report.orphan_ids.len()));
            lines.push("------------".to_string());
            if report.orphan_ids.is_empty() {
                lines.push("  (none)".to_string());
            } else {
                for id in &report.orphan_ids {
                    lines.push(format!("  {}", id));
                }
            }
            lines.push(String::new());

            lines.push(format!("Broken Links ({})", report.broken_links.len()));
            lines.push("------------".to_string());
            if report.broken_links.is_empty() {
                lines.push("  (none)".to_string());
            } else {
                for b in &report.broken_links {
                    lines.push(format!("    {} → {}", b.source, b.target));
                }
            }
            lines.push(String::new());
        }

        // Stale nodes (source file deleted — detected from the in-memory mirror).
        // Under a thin primary the mirror is empty and there is no daemon RPC for
        // stale detection yet, so report that honestly instead of a misleading
        // "(none)" (no silent caps — #118 tracks the daemon-side capability).
        if self.kb.primary_thin() {
            lines.push("Stale Nodes".to_string());
            lines.push("-------------------".to_string());
            lines.push("  (not available — primary is daemon-hosted; stale".to_string());
            lines.push("   detection has no daemon RPC yet — see #118)".to_string());
        } else {
            let stale_nodes = self.kb.primary.detect_stale_nodes();
            lines.push(format!("Stale Nodes ({})", stale_nodes.len()));
            lines.push("-------------------".to_string());
            if stale_nodes.is_empty() {
                lines.push("  (none)".to_string());
            } else {
                for s in &stale_nodes {
                    lines.push(format!(
                        "  {} — {} (was: {})",
                        s.id,
                        s.title,
                        s.source_file.display()
                    ));
                }
            }
        }
        lines.push(String::new());

        // Watcher performance metrics.
        let ws = &self.kb.watcher_stats;
        lines.push("Watcher Metrics".to_string());
        lines.push("---------------".to_string());
        lines.push(format!("  Reimports total:     {}", ws.reimports_total));
        lines.push(format!("  Events upserted:     {}", ws.events_upserted));
        lines.push(format!("  Events removed:      {}", ws.events_removed));
        lines.push(format!("  Suppressed debounce: {}", ws.suppressed_debounce));
        lines.push(format!("  Suppressed timebox:  {}", ws.suppressed_timebox));
        lines.push(format!(
            "  Suppressed write-guard: {}",
            ws.events_suppressed
        ));
        lines.push(format!("  Errors:              {}", ws.errors));
        let avg_ms = if ws.drain_count > 0 {
            format!(
                "{:.1}ms",
                ws.drain_us_sum as f64 / ws.drain_count as f64 / 1000.0
            )
        } else {
            "n/a".to_string()
        };
        lines.push(format!("  Avg reimport time:   {}", avg_ms));
        lines.push(format!("  Total drain cycles:  {}", ws.drain_count));

        let content = lines.join("\n");
        let mut buf = crate::buffer::Buffer::new();
        buf.name = "*KB Health*".to_string();
        buf.replace_contents(&content);
        buf.modified = false;
        buf.read_only = true;

        let buf_idx = self.buffers.len();
        self.buffers.push(buf);
        self.display_buffer(buf_idx);
    }

    /// Show current buffer's mode, keymap, and active options.
    pub fn show_mode_report(&mut self) {
        let mode = self.mode;
        let (primary_map, parent_map) = self.current_keymap_names().unwrap_or(("normal", None));

        let buf_idx = self.active_buffer_idx();
        let buf = &self.buffers[buf_idx];
        let buf_name = buf.name.clone();
        let buf_kind = format!("{:?}", buf.kind);
        let buf_modified = buf.modified;
        let buf_read_only = buf.read_only;
        let line_count = buf.line_count();

        let mut lines = Vec::new();
        lines.push("Mode Report".to_string());
        lines.push("===========".to_string());
        lines.push(String::new());
        lines.push(format!("Mode:      {:?}", mode));
        lines.push(format!("Keymap:    {}", primary_map));
        if let Some(parent) = parent_map {
            lines.push(format!("Parent:    {}", parent));
        }
        if let Some(lang) = self.syntax.language_of(buf_idx) {
            lines.push(format!("Language:  {}", lang.id()));
        }
        lines.push(String::new());
        lines.push("Buffer".to_string());
        lines.push("------".to_string());
        lines.push(format!("Name:      {}", buf_name));
        lines.push(format!("Kind:      {}", buf_kind));
        lines.push(format!("Lines:     {}", line_count));
        lines.push(format!("Modified:  {}", buf_modified));
        lines.push(format!("Read-only: {}", buf_read_only));
        lines.push(String::new());

        // Show active modules
        if !self.active_modules.is_empty() {
            lines.push(format!("Modules: {} loaded", self.active_modules.len()));
        }

        // Show a few key options
        lines.push(String::new());
        lines.push("Options (selected)".to_string());
        lines.push("------------------".to_string());
        for name in &[
            "line_numbers",
            "relative_line_numbers",
            "word_wrap",
            "tab_width",
            "theme",
            "auto_complete",
            "show_breadcrumbs",
        ] {
            if let Some((val, _def)) = self.get_option(name) {
                lines.push(format!("  {:<25} = {}", name, val));
            }
        }

        let content = lines.join("\n");
        let mut buf = crate::buffer::Buffer::new();
        buf.name = "*Mode*".to_string();
        buf.replace_contents(&content);
        buf.modified = false;
        buf.read_only = true;

        let buf_idx = self.buffers.len();
        self.buffers.push(buf);
        self.display_buffer(buf_idx);
    }

    /// Show all keybindings for the current mode in a read-only buffer.
    pub fn show_bindings_report(&mut self) {
        use crate::Key;

        fn format_key(kp: &crate::KeyPress) -> String {
            let mut s = String::new();
            if kp.ctrl {
                s.push_str("C-");
            }
            if kp.alt {
                s.push_str("M-");
            }
            match kp.key {
                Key::Char(' ') => s.push_str("SPC"),
                Key::Char(c) => s.push(c),
                Key::Enter => s.push_str("RET"),
                Key::Escape => s.push_str("ESC"),
                Key::Tab => s.push_str("TAB"),
                Key::Backspace => s.push_str("BS"),
                Key::Delete => s.push_str("DEL"),
                Key::Up => s.push_str("Up"),
                Key::Down => s.push_str("Down"),
                Key::Left => s.push_str("Left"),
                Key::Right => s.push_str("Right"),
                Key::Home => s.push_str("Home"),
                Key::End => s.push_str("End"),
                Key::PageUp => s.push_str("PgUp"),
                Key::PageDown => s.push_str("PgDn"),
                ref k => s.push_str(&format!("{:?}", k)),
            }
            s
        }

        fn format_seq(seq: &[crate::KeyPress]) -> String {
            seq.iter().map(format_key).collect::<Vec<_>>().join(" ")
        }

        let chain = self.keymap_chain();
        if chain.is_empty() {
            self.set_status("No keymap for current mode".to_string());
            return;
        }
        let primary_map = chain[0].clone();
        let mode = self.mode;

        let mut lines = Vec::new();
        lines.push(format!(
            "Keybindings — {:?} mode (keymap: {})",
            mode, primary_map
        ));
        lines.push("=".repeat(60));
        lines.push(String::new());

        // Collect bindings across the full resolution chain (most-specific first;
        // the same `keymap_chain()` dispatch uses, so the report matches reality).
        let mut all_bindings: Vec<(String, String)> = Vec::new();
        for map_name in &chain {
            if let Some(km) = self.keymaps.get(map_name) {
                for (seq, cmd) in km.bindings() {
                    let key_str = format_seq(seq);
                    if !all_bindings.iter().any(|(k, _)| k == &key_str) {
                        all_bindings.push((key_str, cmd.clone()));
                    }
                }
            }
        }

        all_bindings.sort_by(|a, b| a.0.cmp(&b.0));

        lines.push(format!("{:<30} {}", "Key", "Command"));
        lines.push(format!("{:<30} {}", "---", "-------"));
        for (key, cmd) in &all_bindings {
            lines.push(format!("{:<30} {}", key, cmd));
        }
        lines.push(String::new());
        lines.push(format!("Total: {} bindings", all_bindings.len()));

        let content = lines.join("\n");
        let mut buf = crate::buffer::Buffer::new();
        buf.name = "*Bindings*".to_string();
        buf.replace_contents(&content);
        buf.modified = false;
        buf.read_only = true;

        let buf_idx = self.buffers.len();
        self.buffers.push(buf);
        self.display_buffer(buf_idx);
    }

    /// Generate a configuration health report and open it in a read-only buffer.
    pub fn show_configuration_report(&mut self) {
        fn find_on_path(cmd: &str) -> bool {
            std::process::Command::new("which")
                .arg(cmd)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        }
        let mut lines = vec![
            "MAE Configuration Report".to_string(),
            "========================".to_string(),
            String::new(),
            "AI Agent (SPC a a):".to_string(),
        ];
        let ai_cmd = if self.ai.editor_name.is_empty() {
            "mae-agent"
        } else {
            &self.ai.editor_name
        };
        let ai_found = find_on_path(ai_cmd);
        lines.push(format!(
            "  Command: {:<20} [{}]",
            ai_cmd,
            if ai_found {
                "found on PATH"
            } else {
                "not found"
            }
        ));
        lines.push(String::new());

        // AI Chat
        lines.push("AI Chat (SPC a p):".to_string());
        if self.ai_chat_enabled {
            lines.push("  Embedded chat: enabled (built-in conversation buffer)".to_string());
        } else {
            lines.push(
                "  Embedded chat: disabled (ADR-049) \u{2014} SPC a p launches the AI Agent \
                 shell above instead. :set ai_chat_enabled true to restore it."
                    .to_string(),
            );
        }
        let provider = if self.ai.provider.is_empty() {
            "(not configured)"
        } else {
            &self.ai.provider
        };
        lines.push(format!("  Provider: {}", provider));
        if !self.ai.model.is_empty() {
            lines.push(format!("  Model: {}", self.ai.model));
        }
        // Check API key from env
        let key_env = match provider {
            "claude" => std::env::var("ANTHROPIC_API_KEY").ok(),
            "openai" => std::env::var("OPENAI_API_KEY").ok(),
            "gemini" => std::env::var("GEMINI_API_KEY").ok(),
            "deepseek" => std::env::var("DEEPSEEK_API_KEY").ok(),
            _ => None,
        };
        if let Some(key) = &key_env {
            let masked = if key.len() > 4 {
                format!("****...{}", &key[key.len() - 4..])
            } else {
                "****".to_string()
            };
            lines.push(format!("  API Key: {}", masked));
        } else if !self.ai.api_key_command.is_empty() {
            lines.push(format!(
                "  API Key: via command `{}`",
                self.ai.api_key_command
            ));
        } else {
            lines.push("  API Key: [not set]".to_string());
        }
        lines.push(String::new());

        // LSP Servers
        lines.push("LSP Servers:".to_string());
        for (lang, cmd) in &[
            ("rust", "rust-analyzer"),
            ("python", "pyright"),
            ("typescript", "typescript-language-server"),
            ("go", "gopls"),
        ] {
            let found = find_on_path(cmd);
            lines.push(format!(
                "  {:<28} [{}]  {}",
                cmd,
                if found {
                    "found on PATH"
                } else {
                    "not found    "
                },
                if found { "✓" } else { "✗" }
            ));
            let _ = lang; // suppress unused
        }
        lines.push(String::new());

        // DAP Adapters
        lines.push("DAP Adapters:".to_string());
        for cmd in &["lldb-dap", "codelldb", "debugpy"] {
            let found = find_on_path(cmd);
            lines.push(format!(
                "  {:<28} [{}]  {}",
                cmd,
                if found {
                    "found on PATH"
                } else {
                    "not found    "
                },
                if found { "✓" } else { "✗" }
            ));
        }
        lines.push(String::new());

        // Init files
        lines.push("Init Files:".to_string());
        // Check user init
        let user_config_dir = std::env::var("XDG_CONFIG_HOME")
            .ok()
            .map(std::path::PathBuf::from)
            .or_else(|| {
                std::env::var("HOME")
                    .ok()
                    .map(|h| std::path::PathBuf::from(h).join(".config"))
            });
        if let Some(ref dir) = user_config_dir {
            let user_init = dir.join("mae").join("init.scm");
            let exists = user_init.exists();
            lines.push(format!(
                "  {:<40} [{}]",
                user_init.display(),
                if exists { "found" } else { "not found" }
            ));
        }
        if let Ok(cwd) = std::env::current_dir() {
            let project_init = cwd.join(".mae").join("init.scm");
            let exists = project_init.exists();
            lines.push(format!(
                "  {:<40} [{}]",
                project_init.display(),
                if exists { "found" } else { "not found" }
            ));
        }
        lines.push(String::new());

        // Modified options
        let mut modified = Vec::new();
        for def in self.option_registry.list() {
            if let Some((val, _)) = self.get_option(&def.name) {
                if val != def.default_value.as_ref() {
                    modified.push(def.name.to_string());
                }
            }
        }
        if modified.is_empty() {
            lines.push("Options Modified: (none)".to_string());
        } else {
            lines.push(format!(
                "Options Modified: {} ({})",
                modified.len(),
                modified.join(", ")
            ));
        }

        let content = lines.join("\n");
        let mut buf = crate::buffer::Buffer::new();
        buf.name = "*Configuration*".to_string();
        buf.replace_contents(&content);
        buf.modified = false;
        buf.read_only = true;

        let buf_idx = self.buffers.len();
        self.buffers.push(buf);
        self.display_buffer(buf_idx);
    }
    /// Effective word-wrap for a specific buffer index.
    pub fn word_wrap_for(&self, buf_idx: usize) -> bool {
        self.buffers[buf_idx]
            .local_options
            .word_wrap
            .unwrap_or(self.word_wrap)
    }

    /// Effective word-wrap for the currently focused buffer.
    pub fn effective_word_wrap(&self) -> bool {
        self.word_wrap_for(self.active_buffer_idx())
    }

    /// Effective show_line_numbers for a specific buffer index.
    pub fn line_numbers_for(&self, buf_idx: usize) -> bool {
        self.buffers[buf_idx]
            .local_options
            .line_numbers
            .unwrap_or(self.show_line_numbers)
    }

    /// Effective relative_line_numbers for a specific buffer index.
    pub fn relative_line_numbers_for(&self, buf_idx: usize) -> bool {
        self.buffers[buf_idx]
            .local_options
            .relative_line_numbers
            .unwrap_or(self.relative_line_numbers)
    }

    /// Effective break_indent for a specific buffer index.
    pub fn break_indent_for(&self, buf_idx: usize) -> bool {
        self.buffers[buf_idx]
            .local_options
            .break_indent
            .unwrap_or(self.break_indent)
    }

    /// Effective show_break for a specific buffer index.
    pub fn show_break_for(&self, buf_idx: usize) -> &str {
        self.buffers[buf_idx]
            .local_options
            .show_break
            .as_deref()
            .unwrap_or(&self.show_break)
    }

    /// Effective heading_scale for a specific buffer index.
    pub fn heading_scale_for(&self, buf_idx: usize) -> bool {
        self.buffers[buf_idx]
            .local_options
            .heading_scale
            .unwrap_or(self.heading_scale)
    }

    /// Effective link_descriptive for a specific buffer index.
    pub fn link_descriptive_for(&self, buf_idx: usize) -> bool {
        self.buffers[buf_idx]
            .local_options
            .link_descriptive
            .unwrap_or(self.link_descriptive)
    }

    /// Effective render_markup for a specific buffer index.
    pub fn render_markup_for(&self, buf_idx: usize) -> bool {
        self.buffers[buf_idx]
            .local_options
            .render_markup
            .unwrap_or(self.render_markup)
    }

    /// Effective inline_images for a specific buffer index.
    pub fn inline_images_for(&self, buf_idx: usize) -> bool {
        self.buffers[buf_idx]
            .local_options
            .inline_images
            .unwrap_or(self.inline_images)
    }

    /// Resolve the effective markup flavor for a buffer, respecting the
    /// priority chain: BufferMode → Language → None, gated by render_markup.
    pub fn effective_markup_flavor(&self, buf_idx: usize) -> crate::syntax::MarkupFlavor {
        use crate::buffer_mode::BufferMode;
        if !self.render_markup_for(buf_idx) {
            return crate::syntax::MarkupFlavor::None;
        }
        let buf = &self.buffers[buf_idx];
        if let Some(flavor) = buf.kind.markup_flavor() {
            return flavor;
        }
        if let Some(lang) = self.syntax.language_of(buf_idx) {
            return lang.markup_flavor();
        }
        crate::syntax::MarkupFlavor::None
    }

    /// Detect whether a buffer is too large for full feature rendering.
    /// Returns true for files exceeding `degrade_threshold_chars` or any line
    /// exceeding `degrade_threshold_line_length` (both user-configurable).
    /// Callers should skip markup spans, display regions, code block
    /// detection, and heading scale for such buffers (Emacs `so-long` pattern).
    ///
    /// Result is cached per buffer (`buffer.degraded`). The cache is set on
    /// first access and on file open — degradation status is monotonic during
    /// normal editing so re-scanning every frame is unnecessary.
    pub fn should_degrade_features(&self, buf_idx: usize) -> bool {
        if buf_idx >= self.buffers.len() {
            return false;
        }
        if let Some(cached) = self.buffers[buf_idx].degraded {
            return cached;
        }
        let buf = &self.buffers[buf_idx];
        let rope = buf.rope();
        if rope.len_chars() > self.degrade_threshold_chars {
            return true;
        }
        // Sample first 200 lines + last 50 for long-line detection (avoid O(n) full scan).
        let lc = rope.len_lines();
        let check_lines = (0..200.min(lc)).chain(lc.saturating_sub(50)..lc);
        for li in check_lines {
            let line = rope.line(li);
            if line.len_chars() > self.degrade_threshold_line_length {
                return true;
            }
        }
        false
    }

    /// Compute and cache the degradation status for a buffer.
    pub fn cache_degraded(&mut self, buf_idx: usize) {
        let degraded = self.should_degrade_features(buf_idx);
        self.buffers[buf_idx].degraded = Some(degraded);
    }

    /// Get or compute cached markup spans for a buffer. Returns empty if
    /// flavor is None. The cache is keyed by buffer generation so editing
    /// invalidates it but pure scrolling reuses cached spans.
    pub fn get_or_compute_markup_spans(
        &mut self,
        buf_idx: usize,
        flavor: crate::syntax::MarkupFlavor,
    ) -> Vec<crate::syntax::HighlightSpan> {
        if flavor == crate::syntax::MarkupFlavor::None {
            return Vec::new();
        }
        let gen = self.buffers[buf_idx].generation;
        if let Some(cached) = self.markup_cache.get(&buf_idx) {
            if cached.generation == gen && cached.flavor == flavor {
                return cached.spans.clone();
            }
        }
        let rope = self.buffers[buf_idx].rope();
        let line_count = rope.len_lines();
        let source: String = rope.chars().collect();
        let spans = crate::syntax::compute_markup_spans(&source, flavor);
        self.markup_cache.insert(
            buf_idx,
            crate::syntax::MarkupCache {
                generation: gen,
                flavor,
                line_start: 0,
                line_end: line_count,
                byte_offset: 0,
                spans: spans.clone(),
            },
        );
        spans
    }

    /// Clamp all window cursors to their buffer bounds. Safety net against
    /// stale cursor positions after buffer mutations (MCP tools, AI edits).
    /// Also clamps visual anchors and last_visual so rendering never panics.
    pub fn clamp_all_cursors(&mut self) {
        for win in self.window_mgr.iter_windows_mut() {
            let buf_idx = win.buffer_idx;
            if buf_idx < self.buffers.len() {
                win.clamp_cursor(&self.buffers[buf_idx]);
            }
        }

        // Clamp visual anchor to focused buffer bounds.
        let idx = self.active_buffer_idx();
        let line_count = self.buffers[idx].display_line_count();
        if line_count == 0 {
            self.vi.visual_anchor_row = 0;
            self.vi.visual_anchor_col = 0;
        } else {
            let max_row = line_count.saturating_sub(1);
            if self.vi.visual_anchor_row > max_row {
                self.vi.visual_anchor_row = max_row;
            }
            let max_col = self.buffers[idx].line_byte_len(self.vi.visual_anchor_row);
            if self.vi.visual_anchor_col > max_col {
                self.vi.visual_anchor_col = max_col;
            }
        }

        // Clamp last_visual so `gv` reselect never panics.
        if let Some((ref mut ar, ref mut ac, ref mut cr, ref mut cc, _)) = self.vi.last_visual {
            if line_count == 0 {
                *ar = 0;
                *ac = 0;
                *cr = 0;
                *cc = 0;
            } else {
                let max_row = line_count.saturating_sub(1);
                if *ar > max_row {
                    *ar = max_row;
                }
                *ac = (*ac).min(self.buffers[idx].line_byte_len(*ar));
                if *cr > max_row {
                    *cr = max_row;
                }
                *cc = (*cc).min(self.buffers[idx].line_byte_len(*cr));
            }
        }
    }
}

#[cfg(test)]
mod daemon_mode_tests {
    use crate::editor::{DaemonMode, Editor};

    #[test]
    fn daemon_mode_parse_and_as_str_roundtrip() {
        for (s, m) in [
            ("off", DaemonMode::Off),
            ("on-demand", DaemonMode::OnDemand),
            ("shared", DaemonMode::Shared),
        ] {
            assert_eq!(DaemonMode::parse(s), Some(m));
            assert_eq!(m.as_str(), s);
        }
        // Conveniences + case-insensitivity.
        assert_eq!(DaemonMode::parse("ON_DEMAND"), Some(DaemonMode::OnDemand));
        assert_eq!(DaemonMode::parse("OnDemand"), Some(DaemonMode::OnDemand));
        assert_eq!(DaemonMode::parse("bogus"), None);
        assert!(!DaemonMode::Off.connects());
        assert!(DaemonMode::OnDemand.connects());
        assert!(DaemonMode::Shared.connects());
    }

    #[test]
    fn daemon_mode_option_set_get_and_gate_sync() {
        let mut editor = Editor::new();
        // Default is the in-process floor.
        assert_eq!(editor.get_option("daemon_mode").unwrap().0, "off");
        assert!(!editor.kb.daemon_enabled);

        // Each mode round-trips and keeps the runtime gate in sync.
        editor.set_option("daemon_mode", "shared").unwrap();
        assert_eq!(editor.get_option("daemon_mode").unwrap().0, "shared");
        assert_eq!(editor.kb.daemon_mode, DaemonMode::Shared);
        assert!(editor.kb.daemon_enabled, "shared connects");

        editor.set_option("daemon_mode", "off").unwrap();
        assert_eq!(editor.kb.daemon_mode, DaemonMode::Off);
        assert!(
            !editor.kb.daemon_enabled,
            "off is the floor — no connection"
        );

        editor.set_option("daemon_mode", "on-demand").unwrap();
        assert_eq!(editor.kb.daemon_mode, DaemonMode::OnDemand);
        assert!(editor.kb.daemon_enabled);

        // Invalid value is rejected, state unchanged.
        assert!(editor.set_option("daemon_mode", "nonsense").is_err());
        assert_eq!(editor.kb.daemon_mode, DaemonMode::OnDemand);
    }

    #[test]
    fn collab_config_options_roundtrip_and_reach_editor_state() {
        let mut editor = Editor::new();

        // Defaults match the wired editor.collab fields (single source of truth).
        assert_eq!(
            editor.get_option("collab_command_queue_size").unwrap().0,
            "256"
        );
        assert_eq!(
            editor
                .get_option("collab_force_sync_debounce_secs")
                .unwrap()
                .0,
            "2"
        );
        assert_eq!(
            editor.get_option("collab_daemon_start_grace_ms").unwrap().0,
            "500"
        );
        assert_eq!(
            editor
                .get_option("collab_host_key_prompt_timeout_secs")
                .unwrap()
                .0,
            "120"
        );

        // set_option round-trips through both get_option AND the editor.collab
        // field the network task actually reads (the parity that matters — an
        // option that doesn't reach its use site is theatre).
        editor
            .set_option("collab_command_queue_size", "1024")
            .unwrap();
        assert_eq!(editor.collab.command_queue_size, 1024);
        assert_eq!(
            editor.get_option("collab_command_queue_size").unwrap().0,
            "1024"
        );

        editor
            .set_option("collab_force_sync_debounce_secs", "9")
            .unwrap();
        assert_eq!(editor.collab.force_sync_debounce_secs, 9);

        editor
            .set_option("collab_daemon_start_grace_ms", "0")
            .unwrap();
        assert_eq!(editor.collab.daemon_start_grace_ms, 0);

        editor
            .set_option("collab_host_key_prompt_timeout_secs", "300")
            .unwrap();
        assert_eq!(editor.collab.host_key_prompt_timeout_secs, 300);
    }

    #[test]
    fn collab_config_options_clamp_hostile_values() {
        let mut editor = Editor::new();

        // Queue size must keep at least one slot even if set to 0 (else the
        // bounded channel would panic / deadlock).
        editor.set_option("collab_command_queue_size", "0").unwrap();
        assert!(
            editor.collab.command_queue_size >= 1,
            "queue size floored to >=1, got {}",
            editor.collab.command_queue_size
        );

        // The host-key prompt wait must not be settable to an instant-reject
        // value (fail-closed floor) — that would silently defeat the trust prompt.
        editor
            .set_option("collab_host_key_prompt_timeout_secs", "0")
            .unwrap();
        assert!(
            editor.collab.host_key_prompt_timeout_secs >= 5,
            "prompt wait floored, got {}",
            editor.collab.host_key_prompt_timeout_secs
        );

        // Non-numeric input is rejected, state unchanged.
        let before = editor.collab.daemon_start_grace_ms;
        assert!(editor
            .set_option("collab_daemon_start_grace_ms", "not-a-number")
            .is_err());
        assert_eq!(editor.collab.daemon_start_grace_ms, before);
    }

    /// Every way the two can be set: `:set` (both spellings) and `set_option`,
    /// which is what `set-option!` and config.toml reach.
    type Surface = fn(&mut Editor, &str, &str);
    const SURFACES: [Surface; 2] = [
        |e, name, value| {
            e.set_option(name, value).unwrap();
        },
        |e, name, value| {
            e.execute_command(&format!("set {} {value}", name.replace('_', "-")));
        },
    ];

    fn daemon_warnings(editor: &Editor, needle: &str) -> usize {
        editor
            .message_log
            .entries()
            .iter()
            .filter(|m| m.target == "daemon" && m.message.contains(needle))
            .count()
    }

    /// #1309: an explicit `daemon_mode` survives the alias, whichever is set
    /// first and whatever value the alias has.
    #[test]
    fn explicit_daemon_mode_wins_over_the_alias_in_every_order() {
        for set in SURFACES {
            for (mode, expected) in [
                ("shared", DaemonMode::Shared),
                ("on-demand", DaemonMode::OnDemand),
                ("off", DaemonMode::Off),
            ] {
                for alias in ["true", "false"] {
                    for mode_first in [true, false] {
                        let mut editor = Editor::new();
                        let mut order = [("daemon_mode", mode), ("daemon_enabled", alias)];
                        if !mode_first {
                            order.reverse();
                        }
                        for (name, value) in order {
                            set(&mut editor, name, value);
                        }
                        let case = format!("{mode} / {alias} / mode first: {mode_first}");
                        assert_eq!(editor.kb.daemon_mode, expected, "{case}");
                        assert_eq!(editor.kb.daemon_enabled, expected.connects(), "{case}");
                        let conflict = DaemonMode::from_alias(alias == "true") != expected;
                        assert_eq!(
                            daemon_warnings(&editor, "is ignored"),
                            usize::from(conflict),
                            "{case}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_alias_warnings_are_said_once() {
        let mut editor = Editor::new();
        editor.set_option("daemon_enabled", "true").unwrap();
        editor.set_option("daemon_enabled", "true").unwrap();
        assert_eq!(daemon_warnings(&editor, "is deprecated"), 1);
        editor.set_option("daemon_mode", "shared").unwrap();
        editor.set_option("daemon_enabled", "true").unwrap();
        editor.set_option("daemon_enabled", "false").unwrap();
        assert_eq!(editor.kb.daemon_mode, DaemonMode::Shared);
        assert_eq!(daemon_warnings(&editor, "is ignored"), 1);
        assert_eq!(daemon_warnings(&editor, "is deprecated"), 1);
    }

    /// The toggle command writes `daemon_mode`, so it still works once a mode
    /// has been set explicitly.
    #[test]
    fn setup_daemon_toggles_an_explicit_mode() {
        let mut editor = Editor::new();
        // Persisting is refused under test, so no real init.scm is written.
        editor.set_option("daemon_mode", "shared").unwrap();
        editor.execute_command("setup-daemon");
        assert_eq!(editor.kb.daemon_mode, DaemonMode::Off);
        editor.execute_command("setup-daemon");
        assert_eq!(editor.kb.daemon_mode, DaemonMode::OnDemand);
    }

    #[test]
    fn legacy_daemon_enabled_aliases_daemon_mode() {
        let mut editor = Editor::new();
        // true ⇒ on-demand
        editor.set_option("daemon_enabled", "true").unwrap();
        assert_eq!(editor.kb.daemon_mode, DaemonMode::OnDemand);
        assert_eq!(editor.get_option("daemon_mode").unwrap().0, "on-demand");
        assert_eq!(editor.get_option("daemon_enabled").unwrap().0, "true");

        // false ⇒ off
        editor.set_option("daemon_enabled", "false").unwrap();
        assert_eq!(editor.kb.daemon_mode, DaemonMode::Off);
        assert_eq!(editor.get_option("daemon_enabled").unwrap().0, "false");
        // Toggling it back still works while no mode was set explicitly.
        editor.set_option("daemon_enabled", "true").unwrap();
        assert_eq!(editor.kb.daemon_mode, DaemonMode::OnDemand);

        // Setting the mode reflects back through the legacy bool.
        editor.set_option("daemon_mode", "shared").unwrap();
        assert_eq!(editor.get_option("daemon_enabled").unwrap().0, "true");
    }
}

#[cfg(test)]
mod graph_view_option_tests {
    use crate::editor::Editor;

    #[test]
    fn kb_graph_layout_spacing_scale_option_roundtrips_and_clamps() {
        let mut editor = Editor::new();
        assert_eq!(
            editor
                .get_option("kb_graph_layout_spacing_scale")
                .unwrap()
                .0,
            "2.25"
        );

        editor
            .set_option("kb_graph_layout_spacing_scale", "5.0")
            .unwrap();
        assert_eq!(
            editor
                .get_option("kb_graph_layout_spacing_scale")
                .unwrap()
                .0,
            "5"
        );
        assert_eq!(editor.kb_graph_layout_spacing_scale, 5.0);

        // Out-of-range values clamp rather than error.
        editor
            .set_option("kb_graph_layout_spacing_scale", "0.0")
            .unwrap();
        assert_eq!(editor.kb_graph_layout_spacing_scale, 0.1);
        editor
            .set_option("kb_graph_layout_spacing_scale", "100.0")
            .unwrap();
        assert_eq!(editor.kb_graph_layout_spacing_scale, 25.0);

        // Invalid input is rejected, state unchanged.
        let before = editor.kb_graph_layout_spacing_scale;
        assert!(editor
            .set_option("kb_graph_layout_spacing_scale", "not-a-number")
            .is_err());
        assert_eq!(editor.kb_graph_layout_spacing_scale, before);
    }

    #[test]
    fn kb_graph_default_depth_defaults_to_1() {
        // Regression: was 2, which let a densely cross-referenced KB's
        // backlinks compound into near-whole-KB subgraphs for almost any
        // well-connected node. See kb_graph_node_count_cap for the
        // independent safety-net cap.
        let editor = Editor::new();
        assert_eq!(editor.kb_graph_default_depth, 1);
        assert_eq!(editor.get_option("kb_graph_default_depth").unwrap().0, "1");
    }

    #[test]
    fn kb_graph_node_count_cap_option_roundtrips_and_clamps() {
        let mut editor = Editor::new();
        assert_eq!(
            editor.get_option("kb_graph_node_count_cap").unwrap().0,
            "300"
        );

        editor.set_option("kb_graph_node_count_cap", "50").unwrap();
        assert_eq!(editor.kb_graph_node_count_cap, 50);
        assert_eq!(
            editor.get_option("kb_graph_node_count_cap").unwrap().0,
            "50"
        );

        // Out-of-range values clamp rather than error.
        editor.set_option("kb_graph_node_count_cap", "1").unwrap();
        assert_eq!(editor.kb_graph_node_count_cap, 10);
        editor
            .set_option("kb_graph_node_count_cap", "999999")
            .unwrap();
        assert_eq!(editor.kb_graph_node_count_cap, 5000);

        // Invalid input is rejected, state unchanged.
        let before = editor.kb_graph_node_count_cap;
        assert!(editor
            .set_option("kb_graph_node_count_cap", "not-a-number")
            .is_err());
        assert_eq!(editor.kb_graph_node_count_cap, before);
    }

    #[test]
    fn kb_export_max_node_cap_option_roundtrips_and_clamps() {
        let mut editor = Editor::new();
        assert_eq!(
            editor.get_option("kb_export_max_node_cap").unwrap().0,
            "200"
        );

        editor.set_option("kb_export_max_node_cap", "500").unwrap();
        assert_eq!(editor.kb_export_max_node_cap, 500);
        assert_eq!(
            editor.get_option("kb_export_max_node_cap").unwrap().0,
            "500"
        );

        // The kebab-case alias resolves to the same option.
        editor.set_option("kb-export-max-node-cap", "1000").unwrap();
        assert_eq!(editor.kb_export_max_node_cap, 1000);

        // Out-of-range values clamp rather than error.
        editor.set_option("kb_export_max_node_cap", "1").unwrap();
        assert_eq!(editor.kb_export_max_node_cap, 10);
        editor
            .set_option("kb_export_max_node_cap", "999999")
            .unwrap();
        assert_eq!(editor.kb_export_max_node_cap, 5000);

        // Invalid input is rejected, state unchanged.
        let before = editor.kb_export_max_node_cap;
        assert!(editor
            .set_option("kb_export_max_node_cap", "not-a-number")
            .is_err());
        assert_eq!(editor.kb_export_max_node_cap, before);
    }

    #[test]
    fn kb_export_hover_growth_factor_option_roundtrips_and_clamps() {
        let mut editor = Editor::new();
        assert_eq!(
            editor
                .get_option("kb_export_hover_growth_factor")
                .unwrap()
                .0,
            "1.6"
        );

        editor
            .set_option("kb_export_hover_growth_factor", "2.5")
            .unwrap();
        assert_eq!(editor.kb_export_hover_growth_factor, 2.5);
        assert_eq!(
            editor
                .get_option("kb_export_hover_growth_factor")
                .unwrap()
                .0,
            "2.5"
        );

        // Out-of-range values clamp rather than error (1.0 disables growth
        // entirely, so 1.0 is the real floor -- see the option's own doc).
        editor
            .set_option("kb_export_hover_growth_factor", "0.1")
            .unwrap();
        assert_eq!(editor.kb_export_hover_growth_factor, 1.0);
        editor
            .set_option("kb_export_hover_growth_factor", "50")
            .unwrap();
        assert_eq!(editor.kb_export_hover_growth_factor, 5.0);

        let before = editor.kb_export_hover_growth_factor;
        assert!(editor
            .set_option("kb_export_hover_growth_factor", "not-a-number")
            .is_err());
        assert_eq!(editor.kb_export_hover_growth_factor, before);
    }

    #[test]
    fn kb_graph_label_declutter_enabled_option_roundtrips() {
        let mut editor = Editor::new();
        assert_eq!(
            editor
                .get_option("kb_graph_label_declutter_enabled")
                .unwrap()
                .0,
            "true"
        );

        editor
            .set_option("kb_graph_label_declutter_enabled", "false")
            .unwrap();
        assert!(!editor.kb_graph_label_declutter_enabled);
        assert_eq!(
            editor
                .get_option("kb_graph_label_declutter_enabled")
                .unwrap()
                .0,
            "false"
        );

        editor
            .set_option("kb_graph_label_declutter_enabled", "true")
            .unwrap();
        assert!(editor.kb_graph_label_declutter_enabled);
    }

    /// A retired option still loads from an old config: setting it (by name or
    /// Scheme alias) reports the removal instead of failing, and reading it is
    /// refused like any unknown option.
    #[test]
    fn a_retired_option_can_still_be_set_but_does_nothing() {
        let mut editor = Editor::new();
        for name in [
            "org_export_allow_raw_html_blocks",
            "org-export-allow-raw-html-blocks",
        ] {
            let msg = editor
                .set_option(name, "true")
                .expect("a retired option must not break an old config");
            assert!(msg.contains("was removed"), "{name}: {msg}");
        }
        assert!(editor
            .get_option("org_export_allow_raw_html_blocks")
            .is_none());
        assert!(editor.set_option("no_such_option_anywhere", "1").is_err());
    }

    #[test]
    fn kb_graph_node_saturation_cap_option_roundtrips_and_clamps() {
        let mut editor = Editor::new();
        assert_eq!(
            editor.get_option("kb_graph_node_saturation_cap").unwrap().0,
            "0.55"
        );

        editor
            .set_option("kb_graph_node_saturation_cap", "0.3")
            .unwrap();
        assert_eq!(editor.kb_graph_node_saturation_cap, 0.3);

        // Out-of-range values clamp rather than error.
        editor
            .set_option("kb_graph_node_saturation_cap", "-1.0")
            .unwrap();
        assert_eq!(editor.kb_graph_node_saturation_cap, 0.0);
        editor
            .set_option("kb_graph_node_saturation_cap", "5.0")
            .unwrap();
        assert_eq!(editor.kb_graph_node_saturation_cap, 1.0);

        let before = editor.kb_graph_node_saturation_cap;
        assert!(editor
            .set_option("kb_graph_node_saturation_cap", "not-a-number")
            .is_err());
        assert_eq!(editor.kb_graph_node_saturation_cap, before);
    }

    #[test]
    fn kb_graph_edge_alpha_option_roundtrips_and_clamps() {
        let mut editor = Editor::new();
        assert_eq!(editor.get_option("kb_graph_edge_alpha").unwrap().0, "0.5");

        editor.set_option("kb_graph_edge_alpha", "0.3").unwrap();
        assert_eq!(editor.kb_graph_edge_alpha, 0.3);

        // Out-of-range values clamp rather than error.
        editor.set_option("kb_graph_edge_alpha", "-1.0").unwrap();
        assert_eq!(editor.kb_graph_edge_alpha, 0.0);
        editor.set_option("kb_graph_edge_alpha", "5.0").unwrap();
        assert_eq!(editor.kb_graph_edge_alpha, 1.0);

        let before = editor.kb_graph_edge_alpha;
        assert!(editor
            .set_option("kb_graph_edge_alpha", "not-a-number")
            .is_err());
        assert_eq!(editor.kb_graph_edge_alpha, before);
    }

    #[test]
    fn kb_graph_edge_width_option_roundtrips_and_clamps() {
        let mut editor = Editor::new();
        assert_eq!(editor.get_option("kb_graph_edge_width").unwrap().0, "0.75");

        editor.set_option("kb_graph_edge_width", "2.0").unwrap();
        assert_eq!(editor.kb_graph_edge_width, 2.0);

        editor.set_option("kb_graph_edge_width", "-5.0").unwrap();
        assert_eq!(editor.kb_graph_edge_width, 0.1);
        editor.set_option("kb_graph_edge_width", "999.0").unwrap();
        assert_eq!(editor.kb_graph_edge_width, 20.0);

        let before = editor.kb_graph_edge_width;
        assert!(editor
            .set_option("kb_graph_edge_width", "not-a-number")
            .is_err());
        assert_eq!(editor.kb_graph_edge_width, before);
    }

    #[test]
    fn kb_graph_edge_weight_alpha_floor_option_roundtrips_and_clamps() {
        let mut editor = Editor::new();
        assert_eq!(
            editor
                .get_option("kb_graph_edge_weight_alpha_floor")
                .unwrap()
                .0,
            "0.3"
        );

        editor
            .set_option("kb_graph_edge_weight_alpha_floor", "0.5")
            .unwrap();
        assert_eq!(editor.kb_graph_edge_weight_alpha_floor, 0.5);

        editor
            .set_option("kb_graph_edge_weight_alpha_floor", "-1.0")
            .unwrap();
        assert_eq!(editor.kb_graph_edge_weight_alpha_floor, 0.0);
        editor
            .set_option("kb_graph_edge_weight_alpha_floor", "5.0")
            .unwrap();
        assert_eq!(editor.kb_graph_edge_weight_alpha_floor, 1.0);
    }

    #[test]
    fn kb_graph_edge_taper_enabled_option_roundtrips() {
        let mut editor = Editor::new();
        assert_eq!(
            editor.get_option("kb_graph_edge_taper_enabled").unwrap().0,
            "false"
        );
        editor
            .set_option("kb_graph_edge_taper_enabled", "true")
            .unwrap();
        assert!(editor.kb_graph_edge_taper_enabled);
    }

    #[test]
    fn kb_graph_edge_taper_strength_option_roundtrips_and_clamps() {
        let mut editor = Editor::new();
        assert_eq!(
            editor.get_option("kb_graph_edge_taper_strength").unwrap().0,
            "0.6"
        );
        editor
            .set_option("kb_graph_edge_taper_strength", "0.9")
            .unwrap();
        assert_eq!(editor.kb_graph_edge_taper_strength, 0.9);
        editor
            .set_option("kb_graph_edge_taper_strength", "-1.0")
            .unwrap();
        assert_eq!(editor.kb_graph_edge_taper_strength, 0.0);
        editor
            .set_option("kb_graph_edge_taper_strength", "5.0")
            .unwrap();
        assert_eq!(editor.kb_graph_edge_taper_strength, 1.0);
    }

    #[test]
    fn kb_graph_boundary_stub_label_always_shown_option_roundtrips() {
        let mut editor = Editor::new();
        assert_eq!(
            editor
                .get_option("kb_graph_boundary_stub_label_always_shown")
                .unwrap()
                .0,
            "false"
        );

        editor
            .set_option("kb_graph_boundary_stub_label_always_shown", "true")
            .unwrap();
        assert!(editor.kb_graph_boundary_stub_label_always_shown);

        editor
            .set_option("kb_graph_boundary_stub_label_always_shown", "false")
            .unwrap();
        assert!(!editor.kb_graph_boundary_stub_label_always_shown);

        assert!(editor
            .set_option("kb_graph_boundary_stub_label_always_shown", "not-a-bool")
            .is_err());
    }

    /// Roundtrip + clamp for every DisplayPolicy-backed split-ratio option:
    /// (option name, BufferKind, default). Table-driven so all 7 share one
    /// test body instead of 7 near-identical copies.
    #[test]
    fn display_policy_split_ratio_options_roundtrip_and_clamp() {
        let cases: &[(&str, crate::BufferKind, &str)] = &[
            ("kb_split_ratio", crate::BufferKind::Kb, "0.5"),
            ("messages_split_ratio", crate::BufferKind::Messages, "0.3"),
            ("shell_split_ratio", crate::BufferKind::Shell, "0.35"),
            ("debug_panel_split_ratio", crate::BufferKind::Debug, "0.4"),
            ("file_tree_split_ratio", crate::BufferKind::FileTree, "0.2"),
            (
                "notifications_split_ratio",
                crate::BufferKind::Notifications,
                "0.4",
            ),
            ("kb_graph_split_ratio", crate::BufferKind::Graph, "0.6"),
        ];
        for &(name, kind, default) in cases {
            let mut editor = Editor::new();
            assert_eq!(
                editor.get_option(name).unwrap().0,
                default,
                "{name} default"
            );

            editor.set_option(name, "0.7").unwrap();
            assert_eq!(
                editor.display_policy.ratio_for(kind),
                0.7,
                "{name} setter must reach DisplayPolicy"
            );
            assert_eq!(editor.get_option(name).unwrap().0, "0.7", "{name} getter");

            // Out-of-range clamps to WindowManager::split_with_ratio's own bound.
            editor.set_option(name, "0.0").unwrap();
            assert_eq!(
                editor.display_policy.ratio_for(kind),
                0.1,
                "{name} low clamp"
            );
            editor.set_option(name, "1.0").unwrap();
            assert_eq!(
                editor.display_policy.ratio_for(kind),
                0.9,
                "{name} high clamp"
            );

            assert!(
                editor.set_option(name, "not-a-number").is_err(),
                "{name} invalid input"
            );
        }
    }

    #[test]
    fn kb_graph_split_ratio_option_preserves_direction_set_via_display_rule() {
        // Interop guard: set-display-rule!-style direct override and the
        // new option must never diverge on one kind's effective action.
        let mut editor = Editor::new();
        editor.display_policy.set_override(
            crate::BufferKind::Graph,
            crate::display_policy::DisplayAction::ReuseOrSplit {
                direction: crate::window::SplitDirection::Horizontal,
                ratio: 0.3,
            },
        );
        editor.set_option("kb_graph_split_ratio", "0.7").unwrap();
        assert_eq!(
            editor.display_policy.action_for(crate::BufferKind::Graph),
            crate::display_policy::DisplayAction::ReuseOrSplit {
                direction: crate::window::SplitDirection::Horizontal,
                ratio: 0.7,
            },
            "the option setter must preserve a direction override, not clobber it"
        );
    }

    #[test]
    fn agent_display_split_ratio_option_roundtrips_clamps_and_changes_the_actual_split() {
        let mut editor = Editor::new();
        assert_eq!(
            editor.get_option("agent_display_split_ratio").unwrap().0,
            "0.5"
        );

        editor
            .set_option("agent_display_split_ratio", "0.75")
            .unwrap();
        assert_eq!(editor.agent_display_split_ratio, 0.75);

        editor
            .set_option("agent_display_split_ratio", "0.0")
            .unwrap();
        assert_eq!(editor.agent_display_split_ratio, 0.1);
        editor
            .set_option("agent_display_split_ratio", "1.0")
            .unwrap();
        assert_eq!(editor.agent_display_split_ratio, 0.9);

        let before = editor.agent_display_split_ratio;
        assert!(editor
            .set_option("agent_display_split_ratio", "not-a-number")
            .is_err());
        assert_eq!(editor.agent_display_split_ratio, before);

        // Actually changes the produced split: an agent shell placed via
        // display_buffer_for_agent's fallback split must land at the new ratio.
        // ratio is the pre-existing window's share (WindowManager::split_root's
        // own doc comment), so the LARGER pane should be ~75% of the total —
        // checked without assuming which window stays focused post-split.
        editor
            .set_option("agent_display_split_ratio", "0.75")
            .unwrap();
        let mut shell_buf = crate::buffer::Buffer::new();
        shell_buf.agent_shell = true;
        editor.buffers.push(shell_buf);
        let shell_idx = editor.buffers.len() - 1;
        editor.display_buffer_for_agent(shell_idx);
        let area = editor.default_area();
        let rects = editor.window_mgr.layout_rects(area);
        assert_eq!(rects.len(), 2, "must have split into two windows");
        let total_width: u16 = rects.iter().map(|(_, r)| r.width).sum();
        let larger_pane_width = rects.iter().map(|(_, r)| r.width).max().unwrap_or(0);
        // Allow rounding slack — ratio is applied in integer cell space.
        let expected = (total_width as f32 * 0.75) as i32;
        assert!(
            (larger_pane_width as i32 - expected).abs() <= 2,
            "larger pane width {larger_pane_width} should be ~75% of {total_width}"
        );
    }

    #[test]
    fn ai_conversation_split_ratio_option_roundtrips_clamps_and_changes_the_actual_split() {
        let mut editor = Editor::new();
        assert_eq!(
            editor.get_option("ai_conversation_split_ratio").unwrap().0,
            "0.85"
        );

        editor
            .set_option("ai_conversation_split_ratio", "0.6")
            .unwrap();
        assert_eq!(editor.ai_conversation_split_ratio, 0.6);

        editor
            .set_option("ai_conversation_split_ratio", "0.0")
            .unwrap();
        assert_eq!(editor.ai_conversation_split_ratio, 0.1);
        editor
            .set_option("ai_conversation_split_ratio", "1.0")
            .unwrap();
        assert_eq!(editor.ai_conversation_split_ratio, 0.9);

        let before = editor.ai_conversation_split_ratio;
        assert!(editor
            .set_option("ai_conversation_split_ratio", "not-a-number")
            .is_err());
        assert_eq!(editor.ai_conversation_split_ratio, before);

        editor
            .set_option("ai_conversation_split_ratio", "0.6")
            .unwrap();
        editor.open_conversation_buffer();
        let area = editor.default_area();
        let rects = editor.window_mgr.layout_rects(area);
        assert_eq!(rects.len(), 2, "output+input must both be visible");
        let total_height: u16 = rects.iter().map(|(_, r)| r.height).sum();
        let output_height = rects.iter().map(|(_, r)| r.height).max().unwrap_or(0);
        let expected = (total_height as f32 * 0.6) as i32;
        assert!(
            (output_height as i32 - expected).abs() <= 2,
            "output pane height {output_height} should be ~60% of {total_height}"
        );
    }

    #[test]
    fn kb_graph_layout_algorithm_option_roundtrips_and_rejects_invalid_values() {
        use crate::graph_view::GraphLayoutAlgorithm;

        let mut editor = Editor::new();
        // Default is chord (#367).
        assert_eq!(
            editor.get_option("kb_graph_layout_algorithm").unwrap().0,
            "chord"
        );
        assert_eq!(
            editor.kb_graph_layout_algorithm,
            GraphLayoutAlgorithm::Chord
        );

        editor
            .set_option("kb_graph_layout_algorithm", "force")
            .unwrap();
        assert_eq!(
            editor.get_option("kb_graph_layout_algorithm").unwrap().0,
            "force"
        );
        assert_eq!(
            editor.kb_graph_layout_algorithm,
            GraphLayoutAlgorithm::Force
        );

        editor
            .set_option("kb_graph_layout_algorithm", "chord")
            .unwrap();
        assert_eq!(
            editor.kb_graph_layout_algorithm,
            GraphLayoutAlgorithm::Chord
        );

        // Invalid value is rejected, state unchanged -- mirrors
        // daemon_mode_option_set_get_and_gate_sync's shape exactly.
        assert!(editor
            .set_option("kb_graph_layout_algorithm", "nonsense")
            .is_err());
        assert_eq!(
            editor.kb_graph_layout_algorithm,
            GraphLayoutAlgorithm::Chord
        );
    }

    #[test]
    fn kb_graph_view_mode_option_roundtrips_and_rejects_invalid_values() {
        use crate::graph_view::GraphViewMode;

        let mut editor = Editor::new();
        assert_eq!(editor.get_option("kb_graph_view_mode").unwrap().0, "single");
        assert_eq!(editor.kb_graph_view_mode, GraphViewMode::Single);

        editor.set_option("kb_graph_view_mode", "multi").unwrap();
        assert_eq!(editor.get_option("kb_graph_view_mode").unwrap().0, "multi");
        assert_eq!(editor.kb_graph_view_mode, GraphViewMode::Multi);

        editor.set_option("kb_graph_view_mode", "single").unwrap();
        assert_eq!(editor.kb_graph_view_mode, GraphViewMode::Single);

        assert!(editor.set_option("kb_graph_view_mode", "nonsense").is_err());
        assert_eq!(editor.kb_graph_view_mode, GraphViewMode::Single);
    }

    #[test]
    fn kb_graph_multi_kb_max_related_instances_option_roundtrips_and_clamps() {
        let mut editor = Editor::new();
        assert_eq!(
            editor
                .get_option("kb_graph_multi_kb_max_related_instances")
                .unwrap()
                .0,
            "6"
        );

        editor
            .set_option("kb_graph_multi_kb_max_related_instances", "20")
            .unwrap();
        assert_eq!(editor.kb_graph_multi_kb_max_related_instances, 20);

        editor
            .set_option("kb_graph_multi_kb_max_related_instances", "0")
            .unwrap();
        assert_eq!(
            editor.kb_graph_multi_kb_max_related_instances, 1,
            "clamped to the floor, not zero"
        );

        editor
            .set_option("kb_graph_multi_kb_max_related_instances", "999")
            .unwrap();
        assert_eq!(editor.kb_graph_multi_kb_max_related_instances, 50);

        let before = editor.kb_graph_multi_kb_max_related_instances;
        assert!(editor
            .set_option("kb_graph_multi_kb_max_related_instances", "not-a-number")
            .is_err());
        assert_eq!(editor.kb_graph_multi_kb_max_related_instances, before);
    }

    #[test]
    fn kb_graph_multi_kb_scope_option_roundtrips_and_rejects_invalid_values() {
        use crate::graph_view::GraphMultiKbScope;

        let mut editor = Editor::new();
        assert_eq!(
            editor.get_option("kb_graph_multi_kb_scope").unwrap().0,
            "linked"
        );
        assert_eq!(editor.kb_graph_multi_kb_scope, GraphMultiKbScope::Linked);

        editor.set_option("kb_graph_multi_kb_scope", "all").unwrap();
        assert_eq!(editor.kb_graph_multi_kb_scope, GraphMultiKbScope::All);

        assert!(editor
            .set_option("kb_graph_multi_kb_scope", "nonsense")
            .is_err());
        assert_eq!(editor.kb_graph_multi_kb_scope, GraphMultiKbScope::All);
    }

    #[test]
    fn kb_graph_multi_kb_grid_gap_factor_option_roundtrips_and_clamps() {
        // A6 config-gap fix: DIAGRAM_GRID_GAP_FACTOR was a hardcoded 0.6
        // constant in mae-canvas with no OptionRegistry entry at all -- this
        // proves it's now a real, settable option whose default matches the
        // old hardcoded behavior exactly.
        let mut editor = Editor::new();
        assert_eq!(
            editor
                .get_option("kb_graph_multi_kb_grid_gap_factor")
                .unwrap()
                .0,
            "0.6"
        );
        assert_eq!(editor.kb_graph_multi_kb_grid_gap_factor, 0.6);

        editor
            .set_option("kb_graph_multi_kb_grid_gap_factor", "1.5")
            .unwrap();
        assert_eq!(editor.kb_graph_multi_kb_grid_gap_factor, 1.5);
        assert_eq!(
            editor
                .get_option("kb_graph_multi_kb_grid_gap_factor")
                .unwrap()
                .0,
            "1.5"
        );

        // Out-of-range values clamp rather than error.
        editor
            .set_option("kb_graph_multi_kb_grid_gap_factor", "-5.0")
            .unwrap();
        assert_eq!(editor.kb_graph_multi_kb_grid_gap_factor, 0.0);
        editor
            .set_option("kb_graph_multi_kb_grid_gap_factor", "999")
            .unwrap();
        assert_eq!(editor.kb_graph_multi_kb_grid_gap_factor, 10.0);

        let before = editor.kb_graph_multi_kb_grid_gap_factor;
        assert!(editor
            .set_option("kb_graph_multi_kb_grid_gap_factor", "not-a-number")
            .is_err());
        assert_eq!(editor.kb_graph_multi_kb_grid_gap_factor, before);
    }

    #[test]
    fn kb_graph_multi_kb_full_corpus_option_roundtrips_and_defaults_off() {
        // Phase B1 (#462 full-corpus retrieval): default MUST be off so
        // kb_graph_view_mode=multi's extraction is byte-for-byte unchanged
        // until a user explicitly opts in.
        let mut editor = Editor::new();
        assert_eq!(
            editor
                .get_option("kb_graph_multi_kb_full_corpus")
                .unwrap()
                .0,
            "false"
        );
        assert!(!editor.kb_graph_multi_kb_full_corpus);

        editor
            .set_option("kb_graph_multi_kb_full_corpus", "true")
            .unwrap();
        assert!(editor.kb_graph_multi_kb_full_corpus);
        assert_eq!(
            editor
                .get_option("kb_graph_multi_kb_full_corpus")
                .unwrap()
                .0,
            "true"
        );

        editor
            .set_option("kb_graph_multi_kb_full_corpus", "false")
            .unwrap();
        assert!(!editor.kb_graph_multi_kb_full_corpus);
    }

    #[test]
    fn kb_graph_full_corpus_node_cap_option_roundtrips_and_clamps() {
        let mut editor = Editor::new();
        assert_eq!(
            editor
                .get_option("kb_graph_full_corpus_node_cap")
                .unwrap()
                .0,
            "5000"
        );
        assert_eq!(editor.kb_graph_full_corpus_node_cap, 5000);

        editor
            .set_option("kb_graph_full_corpus_node_cap", "1200")
            .unwrap();
        assert_eq!(editor.kb_graph_full_corpus_node_cap, 1200);
        assert_eq!(
            editor
                .get_option("kb_graph_full_corpus_node_cap")
                .unwrap()
                .0,
            "1200"
        );

        // Out-of-range values clamp rather than error.
        editor
            .set_option("kb_graph_full_corpus_node_cap", "1")
            .unwrap();
        assert_eq!(editor.kb_graph_full_corpus_node_cap, 100);
        editor
            .set_option("kb_graph_full_corpus_node_cap", "999999")
            .unwrap();
        assert_eq!(editor.kb_graph_full_corpus_node_cap, 50_000);

        let before = editor.kb_graph_full_corpus_node_cap;
        assert!(editor
            .set_option("kb_graph_full_corpus_node_cap", "not-a-number")
            .is_err());
        assert_eq!(editor.kb_graph_full_corpus_node_cap, before);
    }

    // --- ADR-068 Phase B6: the 4 remaining DOI/LOD tiering options ---

    #[test]
    fn kb_graph_doi_zoom_threshold_option_roundtrips_and_clamps() {
        let mut editor = Editor::new();
        assert_eq!(
            editor.get_option("kb_graph_doi_zoom_threshold").unwrap().0,
            "0.5"
        );
        assert_eq!(editor.kb_graph_doi_zoom_threshold, 0.5);

        editor
            .set_option("kb_graph_doi_zoom_threshold", "1.5")
            .unwrap();
        assert_eq!(editor.kb_graph_doi_zoom_threshold, 1.5);
        assert_eq!(
            editor.get_option("kb_graph_doi_zoom_threshold").unwrap().0,
            "1.5"
        );

        editor
            .set_option("kb_graph_doi_zoom_threshold", "-5.0")
            .unwrap();
        assert_eq!(editor.kb_graph_doi_zoom_threshold, 0.0);
        editor
            .set_option("kb_graph_doi_zoom_threshold", "999.0")
            .unwrap();
        assert_eq!(editor.kb_graph_doi_zoom_threshold, 10.0);

        let before = editor.kb_graph_doi_zoom_threshold;
        assert!(editor
            .set_option("kb_graph_doi_zoom_threshold", "not-a-number")
            .is_err());
        assert_eq!(editor.kb_graph_doi_zoom_threshold, before);
    }

    #[test]
    fn kb_graph_doi_distance_falloff_option_roundtrips_and_clamps() {
        let mut editor = Editor::new();
        assert_eq!(
            editor
                .get_option("kb_graph_doi_distance_falloff")
                .unwrap()
                .0,
            "2"
        );
        assert_eq!(editor.kb_graph_doi_distance_falloff, 2);

        editor
            .set_option("kb_graph_doi_distance_falloff", "5")
            .unwrap();
        assert_eq!(editor.kb_graph_doi_distance_falloff, 5);
        assert_eq!(
            editor
                .get_option("kb_graph_doi_distance_falloff")
                .unwrap()
                .0,
            "5"
        );

        editor
            .set_option("kb_graph_doi_distance_falloff", "0")
            .unwrap();
        assert_eq!(editor.kb_graph_doi_distance_falloff, 0);
        editor
            .set_option("kb_graph_doi_distance_falloff", "999999")
            .unwrap();
        assert_eq!(editor.kb_graph_doi_distance_falloff, 50);

        let before = editor.kb_graph_doi_distance_falloff;
        assert!(editor
            .set_option("kb_graph_doi_distance_falloff", "not-a-number")
            .is_err());
        assert_eq!(editor.kb_graph_doi_distance_falloff, before);
    }

    #[test]
    fn kb_graph_dense_cluster_threshold_option_roundtrips_and_clamps() {
        let mut editor = Editor::new();
        assert_eq!(
            editor
                .get_option("kb_graph_dense_cluster_threshold")
                .unwrap()
                .0,
            "20"
        );
        assert_eq!(editor.kb_graph_dense_cluster_threshold, 20);

        editor
            .set_option("kb_graph_dense_cluster_threshold", "50")
            .unwrap();
        assert_eq!(editor.kb_graph_dense_cluster_threshold, 50);
        assert_eq!(
            editor
                .get_option("kb_graph_dense_cluster_threshold")
                .unwrap()
                .0,
            "50"
        );

        editor
            .set_option("kb_graph_dense_cluster_threshold", "0")
            .unwrap();
        assert_eq!(editor.kb_graph_dense_cluster_threshold, 1);

        let before = editor.kb_graph_dense_cluster_threshold;
        assert!(editor
            .set_option("kb_graph_dense_cluster_threshold", "not-a-number")
            .is_err());
        assert_eq!(editor.kb_graph_dense_cluster_threshold, before);
    }

    #[test]
    fn kb_graph_cluster_group_by_option_roundtrips_and_rejects_invalid_values() {
        let mut editor = Editor::new();
        assert_eq!(
            editor.get_option("kb_graph_cluster_group_by").unwrap().0,
            "kind"
        );
        assert_eq!(
            editor.kb_graph_cluster_group_by,
            crate::graph_view::ClusterGroupBy::Kind
        );

        editor
            .set_option("kb_graph_cluster_group_by", "degree_bucket")
            .unwrap();
        assert_eq!(
            editor.kb_graph_cluster_group_by,
            crate::graph_view::ClusterGroupBy::DegreeBucket
        );
        assert_eq!(
            editor.get_option("kb_graph_cluster_group_by").unwrap().0,
            "degree_bucket"
        );

        assert!(editor
            .set_option("kb_graph_cluster_group_by", "nonsense")
            .is_err());
        assert_eq!(
            editor.kb_graph_cluster_group_by,
            crate::graph_view::ClusterGroupBy::DegreeBucket
        );
    }

    #[test]
    fn kb_graph_wedge_enabled_option_roundtrips() {
        let mut editor = Editor::new();
        assert_eq!(
            editor.get_option("kb_graph_wedge_enabled").unwrap().0,
            "false"
        );
        editor.set_option("kb_graph_wedge_enabled", "true").unwrap();
        assert!(editor.kb_graph_wedge_enabled);
        assert_eq!(
            editor.get_option("kb_graph_wedge_enabled").unwrap().0,
            "true"
        );
    }

    #[test]
    fn kb_graph_wedge_corner_radius_fraction_option_roundtrips_and_clamps() {
        let mut editor = Editor::new();
        assert_eq!(
            editor
                .get_option("kb_graph_wedge_corner_radius_fraction")
                .unwrap()
                .0,
            "0.6"
        );
        editor
            .set_option("kb_graph_wedge_corner_radius_fraction", "0.9")
            .unwrap();
        assert_eq!(editor.kb_graph_wedge_corner_radius_fraction, 0.9);
        editor
            .set_option("kb_graph_wedge_corner_radius_fraction", "5.0")
            .unwrap();
        assert_eq!(editor.kb_graph_wedge_corner_radius_fraction, 1.0);
        editor
            .set_option("kb_graph_wedge_corner_radius_fraction", "-1.0")
            .unwrap();
        assert_eq!(editor.kb_graph_wedge_corner_radius_fraction, 0.0);
    }

    #[test]
    fn kb_graph_wedge_hover_growth_factor_option_roundtrips_and_clamps() {
        let mut editor = Editor::new();
        assert_eq!(
            editor
                .get_option("kb_graph_wedge_hover_growth_factor")
                .unwrap()
                .0,
            "1.6"
        );
        editor
            .set_option("kb_graph_wedge_hover_growth_factor", "2.5")
            .unwrap();
        assert_eq!(editor.kb_graph_wedge_hover_growth_factor, 2.5);
        // Below 1.0 would mean "shrinks on hover" — clamp to the floor.
        editor
            .set_option("kb_graph_wedge_hover_growth_factor", "0.1")
            .unwrap();
        assert_eq!(editor.kb_graph_wedge_hover_growth_factor, 1.0);
    }

    #[test]
    fn kb_graph_wedge_neighbor_growth_fraction_option_roundtrips_and_clamps() {
        let mut editor = Editor::new();
        assert_eq!(
            editor
                .get_option("kb_graph_wedge_neighbor_growth_fraction")
                .unwrap()
                .0,
            "0.35"
        );
        editor
            .set_option("kb_graph_wedge_neighbor_growth_fraction", "1.0")
            .unwrap();
        assert_eq!(editor.kb_graph_wedge_neighbor_growth_fraction, 1.0);
        editor
            .set_option("kb_graph_wedge_neighbor_growth_fraction", "-1.0")
            .unwrap();
        assert_eq!(editor.kb_graph_wedge_neighbor_growth_fraction, 0.0);
    }

    #[test]
    fn kb_graph_wedge_gap_radians_option_roundtrips_and_clamps() {
        let mut editor = Editor::new();
        assert_eq!(
            editor.get_option("kb_graph_wedge_gap_radians").unwrap().0,
            "0"
        );
        editor
            .set_option("kb_graph_wedge_gap_radians", "0.5")
            .unwrap();
        assert_eq!(editor.kb_graph_wedge_gap_radians, 0.5);
        // Clamped to [0, PI] — a gap can't be negative or exceed a full
        // half-turn per wedge.
        editor
            .set_option("kb_graph_wedge_gap_radians", "-1.0")
            .unwrap();
        assert_eq!(editor.kb_graph_wedge_gap_radians, 0.0);
        editor
            .set_option("kb_graph_wedge_gap_radians", "10.0")
            .unwrap();
        assert_eq!(editor.kb_graph_wedge_gap_radians, std::f32::consts::PI);
    }
}

#[cfg(test)]
mod ai_option_tests {
    use crate::editor::Editor;

    #[test]
    fn ai_agent_login_shell_option_registered_and_roundtrips() {
        let mut editor = Editor::new();
        assert!(editor
            .option_registry
            .find("ai_agent_login_shell")
            .is_some());
        assert!(editor
            .option_registry
            .find("ai-agent-login-shell")
            .is_some());

        // Defaults to enabled (fixes the reported bug out of the box).
        assert_eq!(editor.get_option("ai_agent_login_shell").unwrap().0, "true");
        assert!(editor.ai.agent_login_shell);

        editor.set_option("ai_agent_login_shell", "false").unwrap();
        assert_eq!(
            editor.get_option("ai_agent_login_shell").unwrap().0,
            "false"
        );
        assert!(!editor.ai.agent_login_shell);

        editor.set_option("ai_agent_login_shell", "true").unwrap();
        assert!(editor.ai.agent_login_shell);
    }
}

impl crate::Editor {
    /// The KB options whose values are a small fixed vocabulary.
    ///
    /// Extracted from `set_option`'s match, which is ~1,370 lines against an
    /// 80-line ceiling — the structural gate is per-function so that the remedy
    /// for touching it is local rather than architectural.
    fn set_kb_enum_option(&mut self, name: &str, value: &str) -> Result<(), String> {
        match (name, value) {
            ("kb_edit_surface", "auto" | "file" | "node") => {
                self.kb.edit_surface = value.to_string();
                Ok(())
            }
            ("kb_edit_surface", _) => Err(format!(
                "Invalid kb_edit_surface: '{value}' (expected auto, file or node)"
            )),
            ("kb_link_follow_mode", "kb-view" | "source-file") => {
                self.kb_link_follow_mode = value.to_string();
                Ok(())
            }
            ("kb_link_follow_mode", _) => Err(format!(
                "Invalid kb_link_follow_mode: '{value}' (expected kb-view or source-file)"
            )),
            _ => Err(format!("not a KB enum option: {name}")),
        }
    }
}
