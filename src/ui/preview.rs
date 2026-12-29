use crate::compositor::sample_clip_source_color;
use crate::model::{ClipContent, DrawingStroke, DrawingTool, Easing, MaskShape};
use crate::ui::theme;
use crate::ui::{CanvasMode, EditorApp, PreviewQuality, ScopeTab};
use eframe::egui;

pub fn show_preview(app: &mut EditorApp, ui: &mut egui::Ui) {
    // Clean, uncluttered top preview bar
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;

        // Monitor switch: Program / Source
        if theme::tool_chip(ui, !app.source_monitor.active, "Program")
            .on_hover_text("Timeline Program Monitor")
            .clicked()
        {
            app.source_monitor.active = false;
        }
        if theme::tool_chip(ui, app.source_monitor.active, "Source")
            .on_hover_text("Source Monitor: scrub assets, mark In/Out, create Subclips & 3-point edit")
            .clicked()
        {
            app.source_monitor.active = true;
            if app.source_monitor.asset_id.is_none() {
                if let Some(first) = app.project.assets.first() {
                    app.open_in_source_monitor(first.id);
                }
            }
        }

        if app.source_monitor.active {
            ui.separator();
            show_source_monitor_bar(app, ui);
            return;
        }

        ui.separator();

        // Canvas interaction mode: Move / Draw
        let is_move = app.canvas_mode == CanvasMode::SelectAndMove
            && !app.mouse_recorder.active
            && !app.drawing_recorder.active;
        if theme::pill_toggle(ui, is_move, "Move")
            .on_hover_text("Select, move, scale & rotate overlays on canvas")
            .clicked()
        {
            if app.mouse_recorder.active {
                app.stop_mouse_tracking();
            }
            if app.drawing_recorder.active {
                app.stop_drawing_recording();
            }
            app.chroma_picker_clip = None;
            app.canvas_mode = CanvasMode::SelectAndMove;
        }

        let is_draw = app.canvas_mode == CanvasMode::DrawOverlay && !app.mouse_recorder.active;
        if theme::pill_toggle(ui, is_draw, "Draw")
            .on_hover_text("Draw freehand, arrows, shapes & highlights on canvas")
            .clicked()
        {
            if app.mouse_recorder.active {
                app.stop_mouse_tracking();
            }
            app.chroma_picker_clip = None;
            app.canvas_mode = CanvasMode::DrawOverlay;
            let has_active_draw = app
                .selected_clip
                .and_then(|cid| app.project.find_clip(cid))
                .map(|(_, c)| {
                    matches!(c.content, ClipContent::Drawing(_)) && c.is_active_at(app.playhead)
                })
                .unwrap_or(false);
            if !has_active_draw {
                let existing = app.project.tracks.iter().find_map(|t| {
                    t.clips.iter().find(|c| {
                        matches!(c.content, ClipContent::Drawing(_))
                            && c.is_active_at(app.playhead)
                    })
                });
                if let Some(c) = existing {
                    app.selected_clip = Some(c.id);
                } else {
                    app.add_drawing_overlay();
                }
            }
        }

        ui.separator();

        // Consolidated Record control (active stop pill while recording, clean menu otherwise)
        if app.mouse_recorder.active {
            if theme::record_stop_button(ui, "Stop Mouse Rec").clicked() {
                app.stop_mouse_tracking();
            }
            ui.label(
                egui::RichText::new(format!("{} pts", app.mouse_recorder.recorded_samples))
                    .small()
                    .strong()
                    .color(egui::Color32::from_rgb(255, 125, 125)),
            );
        } else if app.drawing_recorder.active {
            if theme::record_stop_button(ui, "Stop Draw Rec").clicked() {
                app.stop_drawing_recording();
            }
            if ui.small_button("Undo").clicked() {
                app.record_drawing_undo_op();
            }
            if ui.small_button("Clear").clicked() {
                app.record_drawing_clear_op();
            }
            ui.label(
                egui::RichText::new(format!("{} strokes", app.drawing_recorder.recorded_strokes))
                    .small()
                    .strong()
                    .color(egui::Color32::from_rgb(255, 155, 225)),
            );
        } else if app.voiceover_recorder.active {
            let label = if app.voiceover_recorder.is_waiting_for_permission() {
                "Cancel Mic..."
            } else {
                "Stop Voiceover"
            };
            if theme::record_stop_button(ui, label).clicked() {
                app.toggle_voiceover_recording();
            }
            if app.voiceover_recorder.is_recording() {
                let elapsed = (app.playhead - app.voiceover_recorder.start_timeline_time).max(0.0);
                ui.label(
                    egui::RichText::new(format!("REC {elapsed:.1}s"))
                        .small()
                        .strong()
                        .color(egui::Color32::from_rgb(255, 115, 115)),
                );
            }
        } else if app.voiceover_recorder.is_finalizing() {
            ui.label(
                egui::RichText::new("Processing VO...")
                    .small()
                    .strong()
                    .color(egui::Color32::from_rgb(255, 195, 110)),
            );
        } else {
            let track_target = app
                .selected_clip
                .filter(|&cid| {
                    app.project
                        .find_clip(cid)
                        .map(|(_, c)| c.is_visual())
                        .unwrap_or(false)
                })
                .or_else(|| {
                    app.project.tracks.iter().find_map(|t| {
                        t.clips
                            .iter()
                            .find(|c| matches!(c.content, ClipContent::Image { .. }))
                            .map(|c| c.id)
                    })
                });
            ui.menu_button(
                egui::RichText::new("Record").color(egui::Color32::from_rgb(255, 145, 150)),
                |ui| {
                    if ui
                        .add_enabled(
                            track_target.is_some(),
                            egui::Button::new("Record Mouse Motion (R)"),
                        )
                        .on_hover_text("Play timeline and record mouse trajectory as motion keyframes")
                        .clicked()
                    {
                        if let Some(cid) = track_target {
                            app.selected_clip = Some(cid);
                            app.start_mouse_tracking(cid);
                        }
                        ui.close_menu();
                    }
                    if ui
                        .button("Record Timed Drawing (D)")
                        .on_hover_text("Record live drawing strokes & operations during playback")
                        .clicked()
                    {
                        app.start_drawing_recording(None);
                        ui.close_menu();
                    }
                    if ui
                        .button("Record Voiceover (Mic)")
                        .on_hover_text("Record live microphone audio onto an audio track at the playhead")
                        .clicked()
                    {
                        app.toggle_voiceover_recording();
                        ui.close_menu();
                    }
                },
            );
        }

        // Right-aligned compact preview controls (Quality, Zoom, Scopes, View options menu)
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let short_q = match app.preview_quality {
                PreviewQuality::Fast360p => "360p",
                PreviewQuality::Balanced540p => "540p",
                PreviewQuality::Crisp720p => "720p",
            };
            egui::ComboBox::from_id_salt("preview_quality_combo")
                .selected_text(short_q)
                .width(56.0)
                .show_ui(ui, |ui| {
                    for q in [
                        PreviewQuality::Fast360p,
                        PreviewQuality::Balanced540p,
                        PreviewQuality::Crisp720p,
                    ] {
                        if ui
                            .selectable_value(&mut app.preview_quality, q, q.label())
                            .clicked()
                        {
                            app.dirty_preview = true;
                        }
                    }
                });

            egui::ComboBox::from_id_salt("preview_zoom_combo")
                .selected_text(
                    if (app.preview_zoom - 1.0).abs() < 0.01 && app.preview_pan == [0.0, 0.0] {
                        "Fit".to_string()
                    } else {
                        format!("{:.0}%", app.preview_zoom * 100.0)
                    },
                )
                .width(52.0)
                .show_ui(ui, |ui| {
                    for (lbl, z) in [
                        ("Fit", 1.0_f32),
                        ("50%", 0.5),
                        ("100%", 1.0),
                        ("150%", 1.5),
                        ("200%", 2.0),
                        ("300%", 3.0),
                    ] {
                        if ui
                            .selectable_label((app.preview_zoom - z).abs() < 0.05 && lbl != "Fit", lbl)
                            .clicked()
                        {
                            app.preview_zoom = z;
                            if lbl == "Fit" {
                                app.preview_pan = [0.0, 0.0];
                            }
                        }
                    }
                });

            if theme::pill_toggle(ui, app.show_video_scopes, "Scopes")
                .on_hover_text("Toggle live RGB Histogram, Waveform & Vectorscope")
                .clicked()
            {
                app.show_video_scopes = !app.show_video_scopes;
                if app.show_video_scopes {
                    app.dirty_preview = true;
                }
            }

            let overlays_active = app.ab_split_enabled
                || app.bypass_all_effects
                || app.project.use_proxies
                || app.show_safe_zones
                || app.show_alignment_guides
                || app.multicam_grid_preview;
            let view_lbl = if overlays_active { "View *" } else { "View" };
            ui.menu_button(view_lbl, |ui| {
                ui.label(egui::RichText::new("Comparison & Render").small().weak());
                if ui
                    .checkbox(&mut app.ab_split_enabled, "A/B Split Grade Wipe")
                    .changed()
                {
                    app.dirty_preview = true;
                }
                if ui
                    .checkbox(&mut app.bypass_all_effects, "Bypass All FX (B)")
                    .changed()
                {
                    app.mark_dirty();
                }
                if ui
                    .checkbox(&mut app.project.use_proxies, "Use Proxy Media")
                    .changed()
                {
                    app.mark_dirty();
                }
                if ui
                    .checkbox(&mut app.gpu_compositor.enabled, "GPU Shaders (OpenGL/WebGL2)")
                    .changed()
                {
                    app.mark_dirty();
                }
                if ui
                    .checkbox(&mut app.multicam_grid_preview, "Multicam 2x2 Grid")
                    .changed()
                {
                    app.mark_dirty();
                }
                ui.separator();
                ui.label(egui::RichText::new("Canvas Guides").small().weak());
                ui.checkbox(&mut app.show_motion_path, "Motion Path");
                ui.checkbox(&mut app.show_alignment_guides, "Rule-of-Thirds Guides");
                ui.checkbox(&mut app.show_safe_zones, "Broadcast Safe Zones");
            });
        });
    });

    ui.separator();

    if app.source_monitor.active {
        show_source_monitor_viewport(app, ui);
        return;
    }

    // Reserve space for transport controls at bottom of preview area
    let transport_height = 54.0;
    let avail = ui.available_size();
    let viewport_h = (avail.y - transport_height).max(140.0);
    let scopes_w = if app.show_video_scopes && avail.x > 460.0 {
        205.0
    } else {
        0.0
    };
    let preview_w = (avail.x - scopes_w - if scopes_w > 0.0 { 6.0 } else { 0.0 }).max(160.0);

    let (full_row_rect, _) =
        ui.allocate_exact_size(egui::vec2(avail.x, viewport_h), egui::Sense::hover());
    let viewport_rect = egui::Rect::from_min_size(
        full_row_rect.min,
        egui::vec2(preview_w, viewport_h),
    );
    if scopes_w > 0.0 {
        let scopes_rect = egui::Rect::from_min_size(
            egui::pos2(viewport_rect.max.x + 6.0, full_row_rect.min.y),
            egui::vec2(scopes_w, viewport_h),
        );
        draw_video_scopes_panel(app, ui, scopes_rect);
    }

    ui.painter()
        .rect_filled(viewport_rect, 4.0, egui::Color32::from_rgb(12, 14, 19));

    // Compute aspect-fitted canvas rectangle inside viewport, honoring Preview Zoom & Pan
    let proj_aspect = (app.project.width.max(1) as f32) / (app.project.height.max(1) as f32);
    let pad = 10.0;
    let inner_w = (viewport_rect.width() - pad * 2.0).max(32.0);
    let inner_h = (viewport_rect.height() - pad * 2.0).max(32.0);
    let (fit_w, fit_h) = if inner_w / inner_h > proj_aspect {
        (inner_h * proj_aspect, inner_h)
    } else {
        (inner_w, inner_w / proj_aspect)
    };
    // Ctrl + scroll zooms preview; middle-button drag pans preview
    if ui.rect_contains_pointer(viewport_rect) {
        let scroll_y = ui.input(|i| if i.modifiers.ctrl || i.modifiers.command { i.smooth_scroll_delta.y } else { 0.0 });
        if scroll_y.abs() > 0.5 {
            let factor = (1.0 + scroll_y * 0.003).clamp(0.5, 2.0);
            app.preview_zoom = (app.preview_zoom * factor).clamp(0.25, 4.0);
        }
        let mid_drag = ui.input(|i| if i.pointer.middle_down() { i.pointer.delta() } else { egui::Vec2::ZERO });
        if mid_drag.length_sq() > 0.01 {
            app.preview_pan[0] += mid_drag.x;
            app.preview_pan[1] += mid_drag.y;
        }
    }
    let zoom = app.preview_zoom.clamp(0.25, 4.0);
    let canvas_w = fit_w * zoom;
    let canvas_h = fit_h * zoom;
    let canvas_rect = egui::Rect::from_center_size(
        viewport_rect.center() + egui::vec2(app.preview_pan[0], app.preview_pan[1]),
        egui::vec2(canvas_w, canvas_h),
    );

    // Draw the live composited frame texture (clipped cleanly inside viewport)
    if let Some(tex) = &app.preview_texture {
        ui.painter().with_clip_rect(viewport_rect).image(
            tex.id(),
            canvas_rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
    }

    // Draggable A/B Split-Screen Wipe Divider ("RAW" | "GRADED")
    if app.ab_split_enabled {
        let split_x = canvas_rect.min.x + canvas_rect.width() * app.ab_split_pos.clamp(0.02, 0.98);
        let p = ui.painter().with_clip_rect(viewport_rect);
        p.line_segment(
            [egui::pos2(split_x, canvas_rect.min.y), egui::pos2(split_x, canvas_rect.max.y)],
            egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(255, 220, 85)),
        );
        p.text(
            egui::pos2(split_x - 8.0, canvas_rect.min.y + 8.0),
            egui::Align2::RIGHT_TOP,
            "RAW",
            egui::FontId::proportional(11.0),
            egui::Color32::from_rgb(255, 225, 115),
        );
        p.text(
            egui::pos2(split_x + 8.0, canvas_rect.min.y + 8.0),
            egui::Align2::LEFT_TOP,
            "GRADED",
            egui::FontId::proportional(11.0),
            egui::Color32::from_rgb(130, 235, 185),
        );
        let handle = egui::Rect::from_center_size(
            egui::pos2(split_x, canvas_rect.center().y),
            egui::vec2(18.0, canvas_rect.height()),
        );
        let ab_resp = ui.interact(handle, ui.id().with("ab_split_wipe"), egui::Sense::drag());
        if ab_resp.dragged() {
            if let Some(pos) = ab_resp.interact_pointer_pos() {
                app.ab_split_pos = ((pos.x - canvas_rect.min.x) / canvas_rect.width()).clamp(0.02, 0.98);
                app.dirty_preview = true;
            }
        }
    }

    // Interactive 2D Motion Tracker Target Box when picking track point
    if app.motion_track_pick_mode {
        let tx = canvas_rect.min.x + app.motion_track_point[0] * canvas_rect.width();
        let ty = canvas_rect.min.y + app.motion_track_point[1] * canvas_rect.height();
        let box_rect = egui::Rect::from_center_size(egui::pos2(tx, ty), egui::vec2(36.0, 36.0));
        let p = ui.painter().with_clip_rect(viewport_rect);
        p.rect_stroke(
            box_rect,
            2.0,
            egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(80, 245, 140)),
            egui::StrokeKind::Middle,
        );
        p.line_segment(
            [egui::pos2(tx - 10.0, ty), egui::pos2(tx + 10.0, ty)],
            egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(80, 245, 140)),
        );
        p.line_segment(
            [egui::pos2(tx, ty - 10.0), egui::pos2(tx, ty + 10.0)],
            egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(80, 245, 140)),
        );
        let pick_resp = ui.interact(
            canvas_rect,
            ui.id().with("motion_tracker_pick_overlay"),
            egui::Sense::click_and_drag(),
        );
        if (pick_resp.clicked() || pick_resp.dragged()) && pick_resp.interact_pointer_pos().is_some() {
            let pos = pick_resp.interact_pointer_pos().unwrap();
            app.motion_track_point = [
                ((pos.x - canvas_rect.min.x) / canvas_rect.width()).clamp(0.02, 0.98),
                ((pos.y - canvas_rect.min.y) / canvas_rect.height()).clamp(0.02, 0.98),
            ];
        }
    }

    // Interactive Polygon Mask Vertex Handles on preview canvas
    if let Some(sel_cid) = app.selected_clip {
        let poly_pts = app.project.find_clip(sel_cid).and_then(|(_, c)| {
            if c.mask.shape == MaskShape::Polygon && c.mask.points.len() >= 3 {
                Some(c.mask.points.clone())
            } else {
                None
            }
        });
        if let Some(pts) = poly_pts {
            let screen_pts: Vec<egui::Pos2> = pts
                .iter()
                .map(|p| {
                    egui::pos2(
                        canvas_rect.min.x + p[0] * canvas_rect.width(),
                        canvas_rect.min.y + p[1] * canvas_rect.height(),
                    )
                })
                .collect();
            let p = ui.painter().with_clip_rect(viewport_rect);
            p.add(egui::Shape::closed_line(
                screen_pts.clone(),
                egui::Stroke::new(1.6_f32, egui::Color32::from_rgb(245, 130, 255)),
            ));
            let mut moved_pt: Option<(usize, [f32; 2])> = None;
            for (vi, &sp) in screen_pts.iter().enumerate() {
                p.circle_filled(sp, 5.0, egui::Color32::from_rgb(245, 130, 255));
                p.circle_stroke(sp, 5.0, egui::Stroke::new(1.2_f32, egui::Color32::BLACK));
                let hrect = egui::Rect::from_center_size(sp, egui::vec2(14.0, 14.0));
                let hresp = ui.interact(
                    hrect,
                    ui.id().with(("poly_mask_vtx", sel_cid, vi)),
                    egui::Sense::drag(),
                );
                if hresp.dragged() {
                    if let Some(pos) = hresp.interact_pointer_pos() {
                        moved_pt = Some((
                            vi,
                            [
                                ((pos.x - canvas_rect.min.x) / canvas_rect.width()).clamp(0.0, 1.0),
                                ((pos.y - canvas_rect.min.y) / canvas_rect.height()).clamp(0.0, 1.0),
                            ],
                        ));
                    }
                }
            }
            if let Some((vi, new_norm)) = moved_pt {
                if let Some((_, c)) = app.project.find_clip_mut(sel_cid) {
                    if let Some(slot) = c.mask.points.get_mut(vi) {
                        *slot = new_norm;
                    }
                }
                app.mark_dirty();
            }
        }
    }

    // Border around canvas (pulsing/accented when recording mouse tracking, timed drawing, or picking chroma color!)
    let border_stroke = if app.chroma_picker_clip.is_some() {
        egui::Stroke::new(3.0_f32, egui::Color32::from_rgb(80, 235, 135))
    } else if app.mouse_recorder.active || app.voiceover_recorder.is_recording() {
        egui::Stroke::new(3.0_f32, egui::Color32::from_rgb(245, 55, 65))
    } else if app.drawing_recorder.active {
        egui::Stroke::new(3.0_f32, egui::Color32::from_rgb(235, 55, 165))
    } else if app.canvas_mode == CanvasMode::DrawOverlay {
        egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(185, 115, 255))
    } else {
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(65, 72, 90))
    };
    ui.painter()
        .rect_stroke(canvas_rect, 0.0, border_stroke, egui::StrokeKind::Outside);

    // Alignment Guides (Rule of Thirds & Center) and Broadcast Safe Zones
    if app.show_alignment_guides {
        let g_col = egui::Color32::from_rgba_unmultiplied(150, 210, 255, 110);
        let c_col = egui::Color32::from_rgba_unmultiplied(255, 220, 120, 130);
        let p = ui.painter();
        for frac in [1.0 / 3.0_f32, 2.0 / 3.0_f32] {
            let x = canvas_rect.min.x + canvas_rect.width() * frac;
            let y = canvas_rect.min.y + canvas_rect.height() * frac;
            p.line_segment(
                [egui::pos2(x, canvas_rect.min.y), egui::pos2(x, canvas_rect.max.y)],
                egui::Stroke::new(1.0_f32, g_col),
            );
            p.line_segment(
                [egui::pos2(canvas_rect.min.x, y), egui::pos2(canvas_rect.max.x, y)],
                egui::Stroke::new(1.0_f32, g_col),
            );
        }
        let cx = canvas_rect.center().x;
        let cy = canvas_rect.center().y;
        p.line_segment(
            [egui::pos2(cx, canvas_rect.min.y), egui::pos2(cx, canvas_rect.max.y)],
            egui::Stroke::new(1.0_f32, c_col),
        );
        p.line_segment(
            [egui::pos2(canvas_rect.min.x, cy), egui::pos2(canvas_rect.max.x, cy)],
            egui::Stroke::new(1.0_f32, c_col),
        );
    }
    if app.show_safe_zones {
        let p = ui.painter();
        // Action safe (90%)
        let action_rect = egui::Rect::from_center_size(
            canvas_rect.center(),
            canvas_rect.size() * 0.90,
        );
        p.rect_stroke(
            action_rect,
            0.0,
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(110, 235, 160, 130)),
            egui::StrokeKind::Inside,
        );
        // Title safe (80%)
        let title_rect = egui::Rect::from_center_size(
            canvas_rect.center(),
            canvas_rect.size() * 0.80,
        );
        p.rect_stroke(
            title_rect,
            0.0,
            egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(255, 195, 95, 145)),
            egui::StrokeKind::Inside,
        );
    }

    let canvas_resp = ui.interact(
        canvas_rect,
        ui.id().with("preview_canvas_interact"),
        egui::Sense::click_and_drag(),
    );

    // Coordinate conversion helpers
    let pos_to_norm = |pos: egui::Pos2| -> [f32; 2] {
        [
            ((pos.x - canvas_rect.min.x) / canvas_rect.width()).clamp(0.0, 1.0),
            ((pos.y - canvas_rect.min.y) / canvas_rect.height()).clamp(0.0, 1.0),
        ]
    };
    let norm_to_pos = |nx: f32, ny: f32| -> egui::Pos2 {
        egui::pos2(
            canvas_rect.min.x + nx * canvas_rect.width(),
            canvas_rect.min.y + ny * canvas_rect.height(),
        )
    };

    // 0. Handle CHROMA KEY EYEDROPPER PICKING MODE
    if let Some(pick_cid) = app.chroma_picker_clip {
        let preview_dims = if app.last_preview_dims.0 >= 64 && app.last_preview_dims.1 >= 64 {
            app.last_preview_dims
        } else {
            (app.project.width.min(960), app.project.height.min(540))
        };

        if let Some(pos) = canvas_resp.hover_pos() {
            if canvas_rect.contains(pos) {
                ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                let norm = pos_to_norm(pos);
                let hovered_rgb = app.project.find_clip(pick_cid).and_then(|(_, clip)| {
                    sample_clip_source_color(
                        &app.project,
                        &app.media_cache,
                        clip,
                        app.playhead,
                        preview_dims.0,
                        preview_dims.1,
                        norm[0],
                        norm[1],
                    )
                });
                // Crosshair + floating swatch preview
                ui.painter().circle_stroke(
                    pos,
                    10.0,
                    egui::Stroke::new(1.5_f32, egui::Color32::WHITE),
                );
                if let Some([r, g, b]) = hovered_rgb {
                    let sw_rect = egui::Rect::from_min_size(
                        pos + egui::vec2(14.0, -14.0),
                        egui::vec2(78.0, 22.0),
                    );
                    ui.painter().rect_filled(
                        sw_rect,
                        4.0,
                        egui::Color32::from_rgba_unmultiplied(18, 20, 26, 230),
                    );
                    let chip = egui::Rect::from_min_size(
                        sw_rect.min + egui::vec2(4.0, 4.0),
                        egui::vec2(14.0, 14.0),
                    );
                    ui.painter()
                        .rect_filled(chip, 2.0, egui::Color32::from_rgb(r, g, b));
                    ui.painter().text(
                        egui::pos2(chip.max.x + 5.0, sw_rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        format!("#{r:02X}{g:02X}{b:02X}"),
                        egui::FontId::monospace(10.5),
                        egui::Color32::WHITE,
                    );
                }
            }
        }

        if canvas_resp.clicked() {
            if let Some(pos) = canvas_resp.interact_pointer_pos() {
                let norm = pos_to_norm(pos);
                let sampled = app.project.find_clip(pick_cid).and_then(|(_, clip)| {
                    sample_clip_source_color(
                        &app.project,
                        &app.media_cache,
                        clip,
                        app.playhead,
                        preview_dims.0,
                        preview_dims.1,
                        norm[0],
                        norm[1],
                    )
                });
                if let Some(rgb) = sampled {
                    app.push_undo();
                    if let Some((_, clip)) = app.project.find_clip_mut(pick_cid) {
                        clip.chroma_key.key_color = rgb;
                        clip.chroma_key.enabled = true;
                    }
                    app.chroma_picker_clip = None;
                    app.dirty_preview = true;
                    app.status_toast = format!(
                        "Picked Chroma Key color RGB({}, {}, {}) (#{:02X}{:02X}{:02X}).",
                        rgb[0], rgb[1], rgb[2], rgb[0], rgb[1], rgb[2]
                    );
                } else {
                    app.status_toast =
                        "Click directly inside the selected clip on the preview to sample its color."
                            .into();
                }
            }
        }

        let badge_rect = egui::Rect::from_min_size(
            canvas_rect.min + egui::vec2(10.0, 10.0),
            egui::vec2(325.0, 26.0),
        );
        ui.painter().rect_filled(
            badge_rect,
            5.0,
            egui::Color32::from_rgba_unmultiplied(24, 130, 68, 230),
        );
        ui.painter().text(
            badge_rect.center(),
            egui::Align2::CENTER_CENTER,
            "EYEDROPPER  Click clip to pick Key Color (Esc to cancel)",
            egui::FontId::proportional(12.5),
            egui::Color32::WHITE,
        );
    } else if app.mouse_recorder.active {
        // 1. Handle LIVE MOUSE-TRACKING RECORDING!
        let pointer_pos = ui.input(|i| i.pointer.hover_pos().or(i.pointer.interact_pos()));
        if app.mouse_recorder.countdown_remaining > 0.0 {
            let secs = app.mouse_recorder.countdown_remaining.ceil() as i32;
            ui.painter().rect_filled(
                canvas_rect,
                0.0,
                egui::Color32::from_rgba_unmultiplied(0, 0, 0, 120),
            );
            ui.painter().text(
                canvas_rect.center(),
                egui::Align2::CENTER_CENTER,
                format!("Get Ready... {secs}"),
                egui::FontId::proportional(42.0),
                egui::Color32::from_rgb(255, 220, 90),
            );
        } else if let (Some(cid), Some(pos)) = (app.mouse_recorder.target_clip_id, pointer_pos) {
            let inside = canvas_rect.contains(pos);
            if inside || app.mouse_recorder.track_outside_canvas {
                let norm = pos_to_norm(pos);
                let playhead = app.playhead;
                if let Some((_, clip)) = app.project.find_clip_mut(cid) {
                    let local_t = (playhead - clip.start_time).clamp(0.0, clip.duration);
                    if (local_t - app.mouse_recorder.last_sample_local_t).abs() >= 0.016 {
                        let mut tr = clip.evaluate_transform(playhead);
                        tr.x = norm[0];
                        tr.y = norm[1];
                        clip.transform.x = norm[0];
                        clip.transform.y = norm[1];
                        clip.upsert_keyframe(local_t, tr, Easing::Linear);
                        app.mouse_recorder.last_sample_local_t = local_t;
                        app.mouse_recorder.recorded_samples += 1;
                        app.dirty_preview = true;
                    }
                }
            }
            // Draw live crosshair at cursor
            let clamped = norm_to_pos(pos_to_norm(pos)[0], pos_to_norm(pos)[1]);
            ui.painter().circle_stroke(
                clamped,
                14.0,
                egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(255, 70, 75)),
            );
        }

        // REC HUD badge
        let badge_rect = egui::Rect::from_min_size(
            canvas_rect.min + egui::vec2(10.0, 10.0),
            egui::vec2(260.0, 26.0),
        );
        ui.painter().rect_filled(
            badge_rect,
            5.0,
            egui::Color32::from_rgba_unmultiplied(195, 25, 35, 220),
        );
        ui.painter().text(
            badge_rect.center(),
            egui::Align2::CENTER_CENTER,
            format!(
                "REC  TRACKING MOUSE ({} pts, {:.2}x)",
                app.mouse_recorder.recorded_samples, app.mouse_recorder.record_speed
            ),
            egui::FontId::proportional(13.0),
            egui::Color32::WHITE,
        );
    } else if app.drawing_recorder.active {
        // 2. LIVE TIMED DRAWING RECORDING MODE
        if app.drawing_recorder.countdown_remaining > 0.0 {
            let secs = app.drawing_recorder.countdown_remaining.ceil() as i32;
            ui.painter().rect_filled(
                canvas_rect,
                0.0,
                egui::Color32::from_rgba_unmultiplied(0, 0, 0, 120),
            );
            ui.painter().text(
                canvas_rect.center(),
                egui::Align2::CENTER_CENTER,
                format!("Get Ready to Draw... {secs}"),
                egui::FontId::proportional(38.0),
                egui::Color32::from_rgb(255, 195, 245),
            );
        } else {
            let clip_start = app
                .drawing_recorder
                .target_clip_id
                .and_then(|cid| app.project.find_clip(cid))
                .map(|(_, c)| c.start_time)
                .unwrap_or(0.0);
            let local_t = (app.playhead - clip_start).max(0.0);

            if canvas_resp.drag_started() {
                if let Some(pos) = canvas_resp.interact_pointer_pos() {
                    let p = pos_to_norm(pos);
                    app.drawing.active_stroke = Some(DrawingStroke {
                        tool: app.drawing.tool,
                        color: app.drawing.color,
                        width_rel: app.drawing.width_rel,
                        points: vec![p],
                        appear_at: local_t,
                        point_times: vec![local_t],
                        disappear_at: None,
                    });
                    app.drawing_recorder.recorded_points += 1;
                }
            }
            if canvas_resp.dragged() {
                if let (Some(pos), Some(stroke)) = (
                    canvas_resp.interact_pointer_pos(),
                    &mut app.drawing.active_stroke,
                ) {
                    let p = pos_to_norm(pos);
                    let t = local_t.max(
                        stroke
                            .point_times
                            .last()
                            .copied()
                            .unwrap_or(stroke.appear_at),
                    );
                    let dist = stroke
                        .points
                        .last()
                        .map(|last| {
                            ((last[0] - p[0]).powi(2) + (last[1] - p[1]).powi(2)).sqrt()
                        })
                        .unwrap_or(1.0);
                    let should_push = match stroke.tool {
                        DrawingTool::Freehand | DrawingTool::Highlighter => dist > 0.0025,
                        _ => stroke.points.len() == 1 || dist > 0.0025,
                    };
                    if should_push {
                        stroke.points.push(p);
                        stroke.point_times.push(t);
                        app.drawing_recorder.recorded_points += 1;
                    }
                }
            }
            if let Some(stroke) = &app.drawing.active_stroke {
                draw_egui_stroke_preview(ui.painter(), stroke, &norm_to_pos, canvas_rect.height());
            }
            if canvas_resp.drag_stopped() {
                if let Some(stroke) = &mut app.drawing.active_stroke {
                    if let Some(pos) = canvas_resp.interact_pointer_pos() {
                        let p = pos_to_norm(pos);
                        let last_t = stroke
                            .point_times
                            .last()
                            .copied()
                            .unwrap_or(stroke.appear_at);
                        let t = local_t.max(last_t);
                        let moved = stroke
                            .points
                            .last()
                            .map(|last| {
                                ((last[0] - p[0]).powi(2) + (last[1] - p[1]).powi(2)).sqrt()
                                    > 0.001
                            })
                            .unwrap_or(false);
                        if moved || (stroke.points.len() >= 2 && t > last_t + 0.01) {
                            stroke.points.push(p);
                            stroke.point_times.push(t);
                            app.drawing_recorder.recorded_points += 1;
                        }
                    }
                }
                app.commit_active_drawing_stroke();
            }
        }

        // REC HUD badge
        let badge_rect = egui::Rect::from_min_size(
            canvas_rect.min + egui::vec2(10.0, 10.0),
            egui::vec2(290.0, 26.0),
        );
        ui.painter().rect_filled(
            badge_rect,
            5.0,
            egui::Color32::from_rgba_unmultiplied(178, 30, 132, 225),
        );
        ui.painter().text(
            badge_rect.center(),
            egui::Align2::CENTER_CENTER,
            format!(
                "REC  DRAWING ({} strokes, {:.2}x · {})",
                app.drawing_recorder.recorded_strokes,
                app.drawing_recorder.record_speed,
                app.drawing.tool.label()
            ),
            egui::FontId::proportional(12.5),
            egui::Color32::WHITE,
        );
    } else if app.canvas_mode == CanvasMode::DrawOverlay {
        // 3. Interactive Static Drawing Overlay Mode
        if canvas_resp.drag_started() {
            if let Some(pos) = canvas_resp.interact_pointer_pos() {
                let p = pos_to_norm(pos);
                app.drawing.active_stroke = Some(DrawingStroke {
                    tool: app.drawing.tool,
                    color: app.drawing.color,
                    width_rel: app.drawing.width_rel,
                    points: vec![p],
                    appear_at: 0.0,
                    point_times: Vec::new(),
                    disappear_at: None,
                });
            }
        }
        if canvas_resp.dragged() {
            if let (Some(pos), Some(stroke)) =
                (canvas_resp.interact_pointer_pos(), &mut app.drawing.active_stroke)
            {
                let p = pos_to_norm(pos);
                match stroke.tool {
                    DrawingTool::Freehand | DrawingTool::Highlighter => {
                        let should_push = stroke
                            .points
                            .last()
                            .map(|last| {
                                ((last[0] - p[0]).powi(2) + (last[1] - p[1]).powi(2)).sqrt() > 0.003
                            })
                            .unwrap_or(true);
                        if should_push {
                            stroke.points.push(p);
                        }
                    }
                    _ => {
                        if stroke.points.len() < 2 {
                            stroke.points.push(p);
                        } else {
                            stroke.points[1] = p;
                        }
                    }
                }
            }
        }
        // Preview in-progress stroke right on top of the canvas
        if let Some(stroke) = &app.drawing.active_stroke {
            draw_egui_stroke_preview(ui.painter(), stroke, &norm_to_pos, canvas_rect.height());
        }
        if canvas_resp.drag_stopped() {
            app.commit_active_drawing_stroke();
        }
    } else {
        // 3. Select / Drag Selected Visual Clip + Interactive On-Canvas Transform Gizmos (Scale & Rotate)
        let mut gizmo_consumed = false;
        let mut active_snap_x: Option<f32> = None;
        let mut active_snap_y: Option<f32> = None;

        if let Some(cid) = app.selected_clip {
            let gizmo_info = app.project.find_clip(cid).and_then(|(_, clip)| {
                if !clip.is_visual()
                    || matches!(clip.content, ClipContent::Drawing(_))
                    || !clip.is_active_at(app.playhead)
                {
                    return None;
                }
                let tr = clip.evaluate_transform(app.playhead);
                let (base_w_norm, base_h_norm) = match &clip.content {
                    ClipContent::Video { asset_id, .. } | ClipContent::Image { asset_id } => {
                        if let Some(a) = app.project.get_asset(*asset_id) {
                            let sw = a.width.max(1) as f32;
                            let sh = a.height.max(1) as f32;
                            let dw = app.project.width.max(1) as f32;
                            let dh = app.project.height.max(1) as f32;
                            let fit = (dw / sw).min(dh / sh);
                            ((sw * fit) / dw, (sh * fit) / dh)
                        } else {
                            (0.5, 0.5)
                        }
                    }
                    ClipContent::Text(_) => (0.42, 0.16),
                    _ => (0.4, 0.4),
                };
                Some((tr, base_w_norm, base_h_norm))
            });

            if let Some((tr, base_w_norm, base_h_norm)) = gizmo_info {
                let half_w = (base_w_norm * tr.scale_x.abs() * canvas_rect.width() * 0.5).max(12.0);
                let half_h = (base_h_norm * tr.scale_y.abs() * canvas_rect.height() * 0.5).max(12.0);
                let center = norm_to_pos(tr.x, tr.y);
                let rad = tr.rotation_deg.to_radians();
                let cos_r = rad.cos();
                let sin_r = rad.sin();
                let to_screen = |lx: f32, ly: f32| -> egui::Pos2 {
                    egui::pos2(
                        center.x + lx * cos_r - ly * sin_r,
                        center.y + lx * sin_r + ly * cos_r,
                    )
                };

                let corners = [
                    to_screen(-half_w, -half_h),
                    to_screen(half_w, -half_h),
                    to_screen(half_w, half_h),
                    to_screen(-half_w, half_h),
                ];
                let top_mid = to_screen(0.0, -half_h);
                let rot_knob = to_screen(0.0, -half_h - 22.0);

                // Draw oriented bounding box & rotation stem
                let painter = ui.painter();
                let box_col = egui::Color32::from_rgba_unmultiplied(110, 215, 255, 210);
                painter.add(egui::Shape::closed_line(
                    corners.to_vec(),
                    egui::Stroke::new(1.5_f32, box_col),
                ));
                painter.line_segment([top_mid, rot_knob], egui::Stroke::new(1.5_f32, box_col));

                // Corner scale handles
                for (ci, &cpos) in corners.iter().enumerate() {
                    let hrect = egui::Rect::from_center_size(cpos, egui::vec2(12.0, 12.0));
                    let hresp = ui.interact(
                        hrect,
                        ui.id().with(("gizmo_corner", cid, ci)),
                        egui::Sense::drag(),
                    );
                    let fill = if hresp.hovered() || hresp.dragged() {
                        egui::Color32::from_rgb(255, 220, 80)
                    } else {
                        egui::Color32::WHITE
                    };
                    painter.rect_filled(
                        egui::Rect::from_center_size(cpos, egui::vec2(8.0, 8.0)),
                        1.5,
                        fill,
                    );
                    painter.rect_stroke(
                        egui::Rect::from_center_size(cpos, egui::vec2(8.0, 8.0)),
                        1.5,
                        egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(25, 35, 50)),
                        egui::StrokeKind::Outside,
                    );
                    if hresp.drag_started() {
                        app.push_undo();
                    }
                    if hresp.dragged() {
                        gizmo_consumed = true;
                        ui.ctx().set_cursor_icon(egui::CursorIcon::ResizeNwSe);
                        if let Some(ppos) = hresp.interact_pointer_pos() {
                            let dx = ppos.x - center.x;
                            let dy = ppos.y - center.y;
                            let local_x = (dx * cos_r + dy * sin_r).abs();
                            let local_y = (-dx * sin_r + dy * cos_r).abs();
                            let new_sx = ((local_x * 2.0) / (base_w_norm * canvas_rect.width()).max(1.0))
                                .clamp(0.05, 5.0);
                            let new_sy = ((local_y * 2.0) / (base_h_norm * canvas_rect.height()).max(1.0))
                                .clamp(0.05, 5.0);
                            let shift_held = ui.input(|i| i.modifiers.shift);
                            let lock = app.uniform_scale_lock && !shift_held;
                            let playhead = app.playhead;
                            let auto_kf = app.auto_keyframe_on_drag;
                            let easing = app.default_easing;
                            if let Some((_, clip)) = app.project.find_clip_mut(cid) {
                                let mut ntr = clip.evaluate_transform(playhead);
                                if lock {
                                    let avg = (new_sx + new_sy) * 0.5;
                                    ntr.scale_x = avg;
                                    ntr.scale_y = avg;
                                } else {
                                    ntr.scale_x = new_sx;
                                    ntr.scale_y = new_sy;
                                }
                                clip.transform = ntr;
                                if auto_kf && !clip.keyframes.is_empty() && clip.is_active_at(playhead) {
                                    let local_t = (playhead - clip.start_time).clamp(0.0, clip.duration);
                                    clip.upsert_keyframe(local_t, ntr, easing);
                                }
                                app.mark_dirty();
                            }
                        }
                    }
                }

                // Rotation handle knob
                let rrect = egui::Rect::from_center_size(rot_knob, egui::vec2(14.0, 14.0));
                let rresp = ui.interact(
                    rrect,
                    ui.id().with(("gizmo_rotate", cid)),
                    egui::Sense::drag(),
                );
                let rfill = if rresp.hovered() || rresp.dragged() {
                    egui::Color32::from_rgb(255, 210, 75)
                } else {
                    egui::Color32::from_rgb(110, 220, 255)
                };
                painter.circle_filled(rot_knob, 5.5, rfill);
                painter.circle_stroke(
                    rot_knob,
                    5.5,
                    egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(20, 28, 40)),
                );
                if rresp.drag_started() {
                    app.push_undo();
                }
                if rresp.dragged() {
                    gizmo_consumed = true;
                    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    if let Some(ppos) = rresp.interact_pointer_pos() {
                        let angle_rad = (ppos.y - center.y).atan2(ppos.x - center.x);
                        let mut deg = angle_rad.to_degrees() + 90.0;
                        if ui.input(|i| i.modifiers.shift) {
                            deg = (deg / 15.0).round() * 15.0;
                        }
                        let playhead = app.playhead;
                        let auto_kf = app.auto_keyframe_on_drag;
                        let easing = app.default_easing;
                        if let Some((_, clip)) = app.project.find_clip_mut(cid) {
                            let mut ntr = clip.evaluate_transform(playhead);
                            ntr.rotation_deg = deg;
                            clip.transform = ntr;
                            if auto_kf && !clip.keyframes.is_empty() && clip.is_active_at(playhead) {
                                let local_t = (playhead - clip.start_time).clamp(0.0, clip.duration);
                                clip.upsert_keyframe(local_t, ntr, easing);
                            }
                            app.mark_dirty();
                        }
                    }
                }
            }
        }

        if !gizmo_consumed {
            if canvas_resp.drag_started() {
                app.push_undo();
            }
            if canvas_resp.dragged() {
                if let Some(cid) = app.selected_clip {
                    let delta = canvas_resp.drag_delta();
                    let dx = delta.x / canvas_rect.width().max(1.0);
                    let dy = delta.y / canvas_rect.height().max(1.0);
                    let playhead = app.playhead;
                    let auto_kf = app.auto_keyframe_on_drag;
                    let easing = app.default_easing;
                    let snap_guides = app.canvas_snap_guides && !ui.input(|i| i.modifiers.alt);
                    if let Some((_, clip)) = app.project.find_clip_mut(cid) {
                        if clip.is_visual() && !matches!(clip.content, ClipContent::Drawing(_)) {
                            let mut tr = clip.evaluate_transform(playhead);
                            tr.x = (tr.x + dx).clamp(-0.5, 1.5);
                            tr.y = (tr.y + dy).clamp(-0.5, 1.5);
                            if snap_guides {
                                for target in [1.0 / 3.0_f32, 0.5_f32, 2.0 / 3.0_f32] {
                                    if (tr.x - target).abs() < 0.015 {
                                        tr.x = target;
                                        active_snap_x = Some(target);
                                    }
                                    if (tr.y - target).abs() < 0.015 {
                                        tr.y = target;
                                        active_snap_y = Some(target);
                                    }
                                }
                            }
                            clip.transform = tr;
                            if auto_kf && !clip.keyframes.is_empty() && clip.is_active_at(playhead) {
                                let local_t = (playhead - clip.start_time).clamp(0.0, clip.duration);
                                clip.upsert_keyframe(local_t, tr, easing);
                            }
                            app.mark_dirty();
                        }
                    }
                }
            }
        }

        // Draw active magnetic snap lines while dragging
        if let Some(sx) = active_snap_x {
            let x = canvas_rect.min.x + sx * canvas_rect.width();
            ui.painter().line_segment(
                [egui::pos2(x, canvas_rect.min.y), egui::pos2(x, canvas_rect.max.y)],
                egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(255, 110, 220)),
            );
        }
        if let Some(sy) = active_snap_y {
            let y = canvas_rect.min.y + sy * canvas_rect.height();
            ui.painter().line_segment(
                [egui::pos2(canvas_rect.min.x, y), egui::pos2(canvas_rect.max.x, y)],
                egui::Stroke::new(1.5_f32, egui::Color32::from_rgb(255, 110, 220)),
            );
        }
    }

    // 4. Draw Motion Path & Keyframe Overlay for the selected visual clip
    if app.show_motion_path {
        if let Some(cid) = app.selected_clip {
            if let Some((_, clip)) = app.project.find_clip(cid) {
                if clip.is_visual() && !matches!(clip.content, ClipContent::Drawing(_)) {
                    let painter = ui.painter();
                    if clip.keyframes.len() >= 2 {
                        let mut screen_pts = Vec::with_capacity(clip.keyframes.len());
                        for kf in &clip.keyframes {
                            screen_pts.push(norm_to_pos(kf.transform.x, kf.transform.y));
                        }
                        painter.add(egui::Shape::line(
                            screen_pts.clone(),
                            egui::Stroke::new(2.0_f32, egui::Color32::from_rgba_unmultiplied(90, 220, 255, 185)),
                        ));
                        // Draw dots at sparse keyframes (skip if dense mouse-tracked > 40 pts, show every Nth)
                        let step = (clip.keyframes.len() / 24).max(1);
                        for (idx, pt) in screen_pts.iter().enumerate() {
                            if idx % step == 0 || idx == screen_pts.len() - 1 {
                                painter.circle_filled(
                                    *pt,
                                    3.5,
                                    egui::Color32::from_rgb(255, 215, 70),
                                );
                            }
                        }
                    }
                    // Draw center handle of selected clip when active
                    if clip.is_active_at(app.playhead) {
                        let tr = clip.evaluate_transform(app.playhead);
                        let center = norm_to_pos(tr.x, tr.y);
                        painter.circle_stroke(
                            center,
                            7.0,
                            egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(255, 230, 90)),
                        );
                    }
                }
            }
        }
    }

    ui.add_space(4.0);

    // Clean Transport controls bar
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;

        if ui.small_button("|<").on_hover_text("Jump to Start (Home)").clicked() {
            app.seek(0.0);
        }
        if ui.small_button("<").on_hover_text("Step Back 1 Frame (Left)").clicked() {
            app.seek(app.playhead - 1.0 / app.project.fps.max(1.0));
        }

        let play_resp = if app.is_playing {
            theme::primary_button(ui, " Pause ")
        } else {
            theme::primary_button(ui, "  Play  ")
        };
        if play_resp.on_hover_text("Play / Pause (Space)").clicked() {
            app.toggle_playback();
        }

        if ui.small_button(">").on_hover_text("Step Forward 1 Frame (Right)").clicked() {
            app.seek(app.playhead + 1.0 / app.project.fps.max(1.0));
        }
        if ui.small_button(">|").on_hover_text("Jump to End (End)").clicked() {
            app.seek(app.project.total_duration());
        }

        if theme::pill_toggle(ui, app.loop_playback, "Loop")
            .on_hover_text("Loop playback over timeline or work area")
            .clicked()
        {
            app.loop_playback = !app.loop_playback;
        }
        ui.separator();

        let total = app.project.total_duration().max(0.1);
        ui.label(
            egui::RichText::new(format!(
                "{} / {}",
                format_timecode(app.playhead),
                format_timecode(total)
            ))
            .monospace()
            .small()
            .strong()
            .color(theme::TEXT_PRIMARY),
        );

        let mut t = app.playhead;
        let scrub_w = (ui.available_width() - 180.0).max(60.0);
        ui.spacing_mut().slider_width = scrub_w;
        if ui
            .add(egui::Slider::new(&mut t, 0.0..=total.max(1.0)).show_value(false))
            .changed()
        {
            app.seek(t);
            app.trigger_audio_scrub(t);
        }

        if app.is_playing && (app.shuttle_rate - 1.0).abs() > 0.01 {
            ui.label(
                egui::RichText::new(format!("{:+.0}x", app.shuttle_rate))
                    .small()
                    .strong()
                    .color(theme::ACCENT_AMBER),
            );
        }

        // Live stereo L/R VU Peak Meter
        let meter = app.audio_player.levels();
        let (vu_rect, _) = ui.allocate_exact_size(egui::vec2(54.0, 16.0), egui::Sense::hover());
        let vp = ui.painter();
        vp.rect_filled(vu_rect, 3.0, theme::BG_APP);
        for (ch, level) in [(0usize, meter.peak_l), (1usize, meter.peak_r)] {
            let y0 = vu_rect.min.y + 2.0 + ch as f32 * 7.0;
            let bar_w = (vu_rect.width() - 4.0) * level.clamp(0.0, 1.0);
            let bar_col = if level > 0.90 {
                theme::ACCENT_RED
            } else if level > 0.65 {
                theme::ACCENT_AMBER
            } else {
                theme::ACCENT_GREEN
            };
            if bar_w > 0.5 {
                vp.rect_filled(
                    egui::Rect::from_min_size(egui::pos2(vu_rect.min.x + 2.0, y0), egui::vec2(bar_w, 5.0)),
                    1.0,
                    bar_col,
                );
            }
        }
        vp.rect_stroke(
            vu_rect,
            3.0,
            egui::Stroke::new(1.0_f32, theme::BORDER_SUBTLE),
            egui::StrokeKind::Inside,
        );

        ui.spacing_mut().slider_width = 52.0;
        ui.add(egui::Slider::new(&mut app.master_volume, 0.0..=1.0).show_value(false))
            .on_hover_text(format!("Preview Volume: {:.0}%", app.master_volume * 100.0));
    });
}

fn draw_egui_stroke_preview(
    painter: &egui::Painter,
    stroke: &DrawingStroke,
    norm_to_pos: &dyn Fn(f32, f32) -> egui::Pos2,
    canvas_h: f32,
) {
    let alpha = if stroke.tool == DrawingTool::Highlighter {
        (stroke.color[3] as f32 * 0.42) as u8
    } else {
        stroke.color[3]
    };
    let color =
        egui::Color32::from_rgba_unmultiplied(stroke.color[0], stroke.color[1], stroke.color[2], alpha);
    let width = (stroke.width_rel * canvas_h).max(1.5);
    let egui_stroke = egui::Stroke::new(width, color);

    match stroke.tool {
        DrawingTool::Freehand | DrawingTool::Highlighter => {
            let pts: Vec<egui::Pos2> = stroke
                .points
                .iter()
                .map(|p| norm_to_pos(p[0], p[1]))
                .collect();
            if pts.len() >= 2 {
                painter.add(egui::Shape::line(pts, egui_stroke));
            }
        }
        DrawingTool::Line | DrawingTool::Arrow => {
            if stroke.points.len() >= 2 {
                let p0 = norm_to_pos(stroke.points[0][0], stroke.points[0][1]);
                let p1 = norm_to_pos(
                    stroke.points.last().unwrap()[0],
                    stroke.points.last().unwrap()[1],
                );
                painter.line_segment([p0, p1], egui_stroke);
                if stroke.tool == DrawingTool::Arrow {
                    let dx = p1.x - p0.x;
                    let dy = p1.y - p0.y;
                    let len = (dx * dx + dy * dy).sqrt();
                    if len > 2.0 {
                        let head_len = (width * 2.5).clamp(10.0, len * 0.45);
                        let angle = dy.atan2(dx);
                        for a in [angle + 2.55, angle - 2.55] {
                            let tip = egui::pos2(p1.x + head_len * a.cos(), p1.y + head_len * a.sin());
                            painter.line_segment([p1, tip], egui_stroke);
                        }
                    }
                }
            }
        }
        DrawingTool::Rect | DrawingTool::FilledRect => {
            if stroke.points.len() >= 2 {
                let p0 = norm_to_pos(stroke.points[0][0], stroke.points[0][1]);
                let p1 = norm_to_pos(
                    stroke.points.last().unwrap()[0],
                    stroke.points.last().unwrap()[1],
                );
                let rect = egui::Rect::from_two_pos(p0, p1);
                if stroke.tool == DrawingTool::FilledRect {
                    painter.rect_filled(rect, 0.0, color);
                } else {
                    painter.rect_stroke(rect, 0.0, egui_stroke, egui::StrokeKind::Middle);
                }
            }
        }
        DrawingTool::Ellipse | DrawingTool::FilledEllipse => {
            if stroke.points.len() >= 2 {
                let p0 = norm_to_pos(stroke.points[0][0], stroke.points[0][1]);
                let p1 = norm_to_pos(
                    stroke.points.last().unwrap()[0],
                    stroke.points.last().unwrap()[1],
                );
                let rect = egui::Rect::from_two_pos(p0, p1);
                let c = rect.center();
                let rx = (rect.width() * 0.5).max(1.0);
                let ry = (rect.height() * 0.5).max(1.0);
                let segments = 40;
                let pts: Vec<egui::Pos2> = (0..segments)
                    .map(|i| {
                        let theta = (i as f32 / segments as f32) * std::f32::consts::TAU;
                        egui::pos2(c.x + rx * theta.cos(), c.y + ry * theta.sin())
                    })
                    .collect();
                if stroke.tool == DrawingTool::FilledEllipse {
                    painter.add(egui::Shape::convex_polygon(pts, color, egui::Stroke::NONE));
                } else {
                    painter.add(egui::Shape::closed_line(pts, egui_stroke));
                }
            }
        }
    }
}

pub fn format_timecode(sec: f64) -> String {
    let sec = sec.max(0.0);
    let mins = (sec / 60.0).floor() as u32;
    let rem = sec - (mins as f64 * 60.0);
    format!("{:02}:{:05.2}", mins, rem)
}

/// Renders the live dockable RGB Histogram / Luma Waveform / CbCr Vectorscope monitor.
fn draw_video_scopes_panel(app: &mut EditorApp, ui: &mut egui::Ui, rect: egui::Rect) {
    let painter = ui.painter();
    painter.rect_filled(rect, 4.0, egui::Color32::from_rgb(16, 18, 25));
    painter.rect_stroke(
        rect,
        4.0,
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(52, 58, 72)),
        egui::StrokeKind::Inside,
    );

    // Tab buttons at top of scopes panel
    let tab_rect = egui::Rect::from_min_size(
        egui::pos2(rect.min.x + 6.0, rect.min.y + 4.0),
        egui::vec2(rect.width() - 12.0, 22.0),
    );
    ui.allocate_new_ui(egui::UiBuilder::new().max_rect(tab_rect), |ui| {
        ui.horizontal(|ui| {
            ui.selectable_value(&mut app.active_scope_tab, ScopeTab::Histogram, "Hist");
            ui.selectable_value(&mut app.active_scope_tab, ScopeTab::Waveform, "Wave");
            ui.selectable_value(&mut app.active_scope_tab, ScopeTab::Vectorscope, "Vector");
        });
    });

    let plot = egui::Rect::from_min_max(
        egui::pos2(rect.min.x + 8.0, rect.min.y + 30.0),
        egui::pos2(rect.max.x - 8.0, rect.max.y - 8.0),
    );
    if plot.width() < 20.0 || plot.height() < 20.0 {
        return;
    }
    let p = ui.painter();
    p.rect_filled(plot, 3.0, egui::Color32::from_rgb(10, 12, 17));

    // Subtle IRE grid lines (25%, 50%, 75%)
    for frac in [0.25_f32, 0.5, 0.75] {
        let y = plot.min.y + plot.height() * frac;
        p.line_segment(
            [egui::pos2(plot.min.x, y), egui::pos2(plot.max.x, y)],
            egui::Stroke::new(0.7_f32, egui::Color32::from_rgba_unmultiplied(90, 100, 120, 75)),
        );
    }

    let scopes = &app.cached_scopes;
    match app.active_scope_tab {
        ScopeTab::Histogram => {
            let max_val = scopes
                .hist_r
                .iter()
                .chain(scopes.hist_g.iter())
                .chain(scopes.hist_b.iter())
                .copied()
                .max()
                .unwrap_or(1)
                .max(1) as f32;
            let bins = 64usize;
            let bw = plot.width() / bins as f32;
            for (hist, col) in [
                (&scopes.hist_luma, egui::Color32::from_rgba_unmultiplied(220, 225, 235, 90)),
                (&scopes.hist_r, egui::Color32::from_rgba_unmultiplied(240, 80, 80, 130)),
                (&scopes.hist_g, egui::Color32::from_rgba_unmultiplied(80, 225, 115, 130)),
                (&scopes.hist_b, egui::Color32::from_rgba_unmultiplied(80, 150, 250, 130)),
            ] {
                let mut pts = Vec::with_capacity(bins);
                for b in 0..bins {
                    let sum: u32 = hist[b * 4..(b + 1) * 4].iter().sum();
                    let norm = ((sum as f32 / 4.0) / max_val).sqrt().clamp(0.0, 1.0);
                    let x = plot.min.x + (b as f32 + 0.5) * bw;
                    let y = plot.max.y - norm * (plot.height() - 4.0);
                    pts.push(egui::pos2(x, y));
                }
                if pts.len() >= 2 {
                    p.add(egui::Shape::line(pts, egui::Stroke::new(1.3_f32, col)));
                }
            }
        }
        ScopeTab::Waveform => {
            let ww = scopes.waveform_w.max(1);
            let wh = scopes.waveform_h.max(1);
            let max_d = scopes.waveform.iter().copied().max().unwrap_or(1).max(1) as f32;
            let cell_w = plot.width() / ww as f32;
            let cell_h = plot.height() / wh as f32;
            for wy in 0..wh {
                for wx in 0..ww {
                    let cnt = scopes.waveform[wy * ww + wx];
                    if cnt == 0 {
                        continue;
                    }
                    let intensity = (cnt as f32 / max_d).powf(0.45).clamp(0.15, 1.0);
                    let a = (intensity * 235.0) as u8;
                    let r = egui::Rect::from_min_size(
                        egui::pos2(
                            plot.min.x + wx as f32 * cell_w,
                            plot.min.y + wy as f32 * cell_h,
                        ),
                        egui::vec2(cell_w.max(1.5), cell_h.max(1.5)),
                    );
                    p.rect_filled(r, 0.0, egui::Color32::from_rgba_unmultiplied(90, 235, 165, a));
                }
            }
        }
        ScopeTab::Vectorscope => {
            let center = plot.center();
            let radius = (plot.width().min(plot.height()) * 0.46).max(10.0);
            p.circle_stroke(
                center,
                radius,
                egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(105, 115, 140, 120)),
            );
            p.circle_stroke(
                center,
                radius * 0.5,
                egui::Stroke::new(0.7_f32, egui::Color32::from_rgba_unmultiplied(90, 100, 120, 80)),
            );
            // Crosshair
            p.line_segment(
                [egui::pos2(center.x - radius, center.y), egui::pos2(center.x + radius, center.y)],
                egui::Stroke::new(0.7_f32, egui::Color32::from_rgba_unmultiplied(90, 100, 120, 80)),
            );
            p.line_segment(
                [egui::pos2(center.x, center.y - radius), egui::pos2(center.x, center.y + radius)],
                egui::Stroke::new(0.7_f32, egui::Color32::from_rgba_unmultiplied(90, 100, 120, 80)),
            );

            let vs = scopes.vector_size.max(1);
            let max_d = scopes.vectorscope.iter().copied().max().unwrap_or(1).max(1) as f32;
            let dot_sz = ((radius * 2.0) / vs as f32).max(1.8);
            for vy in 0..vs {
                for vx in 0..vs {
                    let cnt = scopes.vectorscope[vy * vs + vx];
                    if cnt == 0 {
                        continue;
                    }
                    let nx = (vx as f32 / (vs - 1) as f32) * 2.0 - 1.0;
                    let ny = (vy as f32 / (vs - 1) as f32) * 2.0 - 1.0;
                    let px = center.x + nx * radius;
                    let py = center.y + ny * radius;
                    let intensity = (cnt as f32 / max_d).powf(0.45).clamp(0.18, 1.0);
                    // Tint dot by approximate Cb/Cr hue
                    let cr = -ny * 0.5;
                    let cb = nx * 0.5;
                    let r_c = ((0.65 + 1.4 * cr).clamp(0.2, 1.0) * 255.0) as u8;
                    let g_c = ((0.65 - 0.34 * cb - 0.71 * cr).clamp(0.2, 1.0) * 255.0) as u8;
                    let b_c = ((0.65 + 1.77 * cb).clamp(0.2, 1.0) * 255.0) as u8;
                    let a = (intensity * 240.0) as u8;
                    p.rect_filled(
                        egui::Rect::from_center_size(egui::pos2(px, py), egui::vec2(dot_sz, dot_sz)),
                        0.0,
                        egui::Color32::from_rgba_unmultiplied(r_c, g_c, b_c, a),
                    );
                }
            }
        }
    }
}

/// Top bar controls when Source Monitor mode is active (Item 33).
fn show_source_monitor_bar(app: &mut EditorApp, ui: &mut egui::Ui) {
    let assets = app.project.assets.clone();
    let cur_name = app
        .source_monitor
        .asset_id
        .and_then(|aid| app.project.get_asset(aid))
        .map(|a| a.name.clone())
        .unwrap_or_else(|| "(Select Asset)".to_string());

    egui::ComboBox::from_id_salt("source_mon_asset")
        .selected_text(cur_name)
        .width(155.0)
        .show_ui(ui, |ui| {
            for a in &assets {
                if ui
                    .selectable_label(app.source_monitor.asset_id == Some(a.id), &a.name)
                    .clicked()
                {
                    app.open_in_source_monitor(a.id);
                }
            }
        });

    let has_asset = app.source_monitor.asset_id.is_some();
    if ui
        .add_enabled(has_asset, egui::Button::new("Mark In").small())
        .clicked()
    {
        app.source_monitor.in_point = Some(app.source_monitor.playhead);
        if let Some(o) = app.source_monitor.out_point {
            if o <= app.source_monitor.playhead + 0.05 {
                app.source_monitor.out_point = Some(app.source_monitor.playhead + 0.5);
            }
        }
    }
    if ui
        .add_enabled(has_asset, egui::Button::new("Mark Out").small())
        .clicked()
    {
        app.source_monitor.out_point = Some(app.source_monitor.playhead);
        if let Some(i) = app.source_monitor.in_point {
            if i >= app.source_monitor.playhead - 0.05 {
                app.source_monitor.in_point = Some((app.source_monitor.playhead - 0.5).max(0.0));
            }
        }
    }
    if ui
        .add_enabled(has_asset, egui::Button::new("Save Subclip").small())
        .on_hover_text("Save the marked In–Out range as a reusable Subclip in the Media Bin")
        .clicked()
    {
        app.save_source_monitor_subclip();
    }
    ui.separator();
    if ui
        .add_enabled(
            has_asset,
            egui::Button::new(
                egui::RichText::new("Insert (Ripple)")
                    .small()
                    .color(egui::Color32::WHITE),
            )
            .fill(egui::Color32::from_rgb(46, 138, 96)),
        )
        .on_hover_text("3-point Insert: inserts In–Out range at timeline playhead and shifts downstream clips right")
        .clicked()
    {
        app.source_monitor_insert_or_overwrite(true);
    }
    if ui
        .add_enabled(
            has_asset,
            egui::Button::new(
                egui::RichText::new("Overwrite")
                    .small()
                    .color(egui::Color32::WHITE),
            )
            .fill(egui::Color32::from_rgb(56, 112, 198)),
        )
        .on_hover_text("3-point Overwrite: places In–Out range at timeline playhead, trimming/replacing overlapping clips")
        .clicked()
    {
        app.source_monitor_insert_or_overwrite(false);
    }
}

/// Source Monitor video preview & In/Out scrubber (Item 33).
fn show_source_monitor_viewport(app: &mut EditorApp, ui: &mut egui::Ui) {
    let Some(asset_id) = app.source_monitor.asset_id else {
        ui.centered_and_justified(|ui| {
            ui.label(
                egui::RichText::new(
                    "Source Monitor — click 'Source' on any Media Bin asset to preview, mark In/Out, create Subclips, or 3-point Insert/Overwrite.",
                )
                .weak(),
            );
        });
        return;
    };
    let Some(asset) = app.project.get_asset(asset_id).cloned() else {
        return;
    };

    let dur = asset.duration.max(0.1);
    app.source_monitor.playhead = app.source_monitor.playhead.clamp(0.0, dur);
    let avail = ui.available_size();
    let vp_h = (avail.y - 62.0).max(120.0);
    let (vp_rect, _) = ui.allocate_exact_size(egui::vec2(avail.x, vp_h), egui::Sense::hover());
    ui.painter()
        .rect_filled(vp_rect, 4.0, egui::Color32::from_rgb(12, 14, 19));

    if asset.kind != crate::model::MediaKind::Audio {
        let frame_key = (asset.id, (app.source_monitor.playhead * 30.0).round() as i64);
        if app.source_monitor.last_rendered != Some(frame_key)
            || app.source_monitor.texture.is_none()
        {
            if let Some(frame) = app.media_cache.get_visual_frame_with_proxy(
                &asset,
                app.source_monitor.playhead,
                640,
                360,
                app.project.use_proxies,
            ) {
                let ci = egui::ColorImage::from_rgba_unmultiplied(
                    [frame.width as usize, frame.height as usize],
                    &frame.data,
                );
                app.source_monitor.texture = Some(ui.ctx().load_texture(
                    "source_monitor_tex",
                    ci,
                    egui::TextureOptions::LINEAR,
                ));
                app.source_monitor.last_rendered = Some(frame_key);
            }
        }
        if let Some(tex) = &app.source_monitor.texture {
            let sz = tex.size_vec2();
            let ar = (sz.x / sz.y.max(1.0)).max(0.1);
            let iw = (vp_rect.width() - 16.0).max(32.0);
            let ih = (vp_rect.height() - 16.0).max(32.0);
            let (dw, dh) = if iw / ih > ar {
                (ih * ar, ih)
            } else {
                (iw, iw / ar)
            };
            let dest = egui::Rect::from_center_size(vp_rect.center(), egui::vec2(dw, dh));
            ui.painter().image(
                tex.id(),
                dest,
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                egui::Color32::WHITE,
            );
        }
    } else {
        ui.painter().text(
            vp_rect.center(),
            egui::Align2::CENTER_CENTER,
            format!("Audio Source: {} ({:.2}s)", asset.name, dur),
            egui::FontId::proportional(15.0),
            egui::Color32::from_rgb(130, 225, 155),
        );
    }

    // Source scrubber & In/Out readout
    ui.add_space(4.0);
    let in_t = app.source_monitor.in_point.unwrap_or(0.0).clamp(0.0, dur);
    let out_t = app.source_monitor.out_point.unwrap_or(dur).clamp(in_t, dur);
    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(format!(
                "SRC {}  |  In: {}  Out: {}  Dur: {:.2}s",
                format_timecode(app.source_monitor.playhead),
                format_timecode(in_t),
                format_timecode(out_t),
                (out_t - in_t).max(0.0)
            ))
            .monospace()
            .small(),
        );
    });
    ui.add(
        egui::Slider::new(&mut app.source_monitor.playhead, 0.0..=dur)
            .suffix("s")
            .fixed_decimals(2),
    );
}
