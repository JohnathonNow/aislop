use crate::model::{ClipContent, ClipId, TrackId, TrackKind};
use crate::ui::EditorApp;
use eframe::egui;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipDragMode {
    Move,
    TrimLeft,
    TrimRight,
}

#[derive(Debug, Default)]
pub struct TimelineDragState {
    pub clip_id: Option<ClipId>,
    pub mode: Option<ClipDragMode>,
    pub orig_start: f64,
    pub orig_duration: f64,
    pub orig_source_in: f64,
    pub drag_origin_x: f32,
}

pub fn show_timeline(app: &mut EditorApp, ui: &mut egui::Ui) {
    // Timeline toolbar
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Timeline").strong());
        ui.separator();

        if ui.small_button("+ Video Track").clicked() {
            app.push_undo();
            let count = app
                .project
                .tracks
                .iter()
                .filter(|t| t.kind == TrackKind::Video)
                .count()
                + 1;
            app.project
                .add_track(format!("Video {count}"), TrackKind::Video);
        }
        if ui.small_button("+ Audio Track").clicked() {
            app.push_undo();
            let count = app
                .project
                .tracks
                .iter()
                .filter(|t| t.kind == TrackKind::Audio)
                .count()
                + 1;
            app.project
                .add_track(format!("Audio {count}"), TrackKind::Audio);
        }

        ui.separator();

        if ui
            .add_enabled(app.selected_clip.is_some(), egui::Button::new("Split (S)").small())
            .clicked()
        {
            if let Some(cid) = app.selected_clip {
                app.push_undo();
                if let Some(new_id) = app.project.split_clip(cid, app.playhead) {
                    app.selected_clip = Some(new_id);
                    app.dirty_preview = true;
                }
            }
        }
        if ui
            .add_enabled(app.selected_clip.is_some(), egui::Button::new("Delete").small())
            .clicked()
        {
            if let Some(cid) = app.selected_clip {
                app.push_undo();
                app.project.delete_clip(cid);
                app.selected_clip = None;
                app.dirty_preview = true;
            }
        }

        ui.separator();
        ui.checkbox(&mut app.snap_enabled, "Snap");

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.add(
                egui::Slider::new(&mut app.timeline_zoom, 25.0..=300.0)
                    .text("Zoom")
                    .show_value(false),
            );
        });
    });

    ui.separator();

    // Order tracks for display: Video tracks top-down (highest layer first), then Audio tracks
    let mut display_track_indices: Vec<usize> = app
        .project
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.kind == TrackKind::Video)
        .map(|(i, _)| i)
        .rev()
        .collect();
    display_track_indices.extend(
        app.project
            .tracks
            .iter()
            .enumerate()
            .filter(|(_, t)| t.kind == TrackKind::Audio)
            .map(|(i, _)| i),
    );

    let header_w = 165.0;
    let ruler_h = 24.0;
    let row_h = 44.0;
    let total_dur = (app.project.total_duration() + 6.0).max(16.0);
    let pps = app.timeline_zoom;
    let content_w = (total_dur as f32 * pps).max(ui.available_width() - header_w - 16.0);
    let total_h = ruler_h + display_track_indices.len() as f32 * row_h + 12.0;

    // Collect snap targets (playhead + clip boundaries)
    let mut snap_points: Vec<f64> = vec![0.0, app.playhead];
    for track in &app.project.tracks {
        for c in &track.clips {
            if Some(c.id) != app.timeline_drag.clip_id {
                snap_points.push(c.start_time);
                snap_points.push(c.end_time());
            }
        }
    }

    let mut pending_move_track: Option<(ClipId, TrackId)> = None;
    let mut pending_delete_track: Option<TrackId> = None;

    egui::ScrollArea::both()
        .id_salt("timeline_scroll")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            let (full_rect, _) = ui.allocate_exact_size(
                egui::vec2(header_w + content_w, total_h),
                egui::Sense::hover(),
            );
            let painter = ui.painter_at(full_rect);

            let tracks_origin_x = full_rect.min.x + header_w;

            // 1. Time Ruler
            let ruler_rect = egui::Rect::from_min_size(
                egui::pos2(tracks_origin_x, full_rect.min.y),
                egui::vec2(content_w, ruler_h),
            );
            painter.rect_filled(ruler_rect, 0.0, egui::Color32::from_rgb(24, 27, 35));
            let header_corner = egui::Rect::from_min_size(
                full_rect.min,
                egui::vec2(header_w, ruler_h),
            );
            painter.rect_filled(header_corner, 0.0, egui::Color32::from_rgb(20, 22, 29));
            painter.text(
                header_corner.center(),
                egui::Align2::CENTER_CENTER,
                "Tracks",
                egui::FontId::proportional(12.0),
                egui::Color32::from_gray(165),
            );

            // Adaptive ruler ticks
            let major_step = if pps > 160.0 {
                0.5
            } else if pps > 75.0 {
                1.0
            } else if pps > 40.0 {
                2.0
            } else {
                5.0
            };
            let mut t = 0.0;
            while t <= total_dur {
                let x = tracks_origin_x + (t as f32) * pps;
                painter.line_segment(
                    [egui::pos2(x, ruler_rect.min.y + 8.0), egui::pos2(x, ruler_rect.max.y)],
                    egui::Stroke::new(1.0_f32, egui::Color32::from_gray(110)),
                );
                painter.text(
                    egui::pos2(x + 3.0, ruler_rect.min.y + 2.0),
                    egui::Align2::LEFT_TOP,
                    format!("{t:.1}s"),
                    egui::FontId::monospace(10.0),
                    egui::Color32::from_gray(175),
                );
                t += major_step;
            }

            // Ruler scrubbing
            let ruler_resp = ui.interact(
                ruler_rect,
                ui.id().with("timeline_ruler"),
                egui::Sense::click_and_drag(),
            );
            if ruler_resp.clicked() || ruler_resp.dragged() {
                if let Some(pos) = ruler_resp.interact_pointer_pos() {
                    let sec = ((pos.x - tracks_origin_x) / pps).max(0.0) as f64;
                    app.seek(sec);
                }
            }

            // Record row rects for vertical cross-track dragging
            let mut row_rects: Vec<(TrackId, TrackKind, egui::Rect)> = Vec::new();

            // 2. Track Rows & Clips
            for (row_idx, &track_idx) in display_track_indices.iter().enumerate() {
                let row_y = full_rect.min.y + ruler_h + row_idx as f32 * row_h;
                let header_rect = egui::Rect::from_min_size(
                    egui::pos2(full_rect.min.x, row_y),
                    egui::vec2(header_w, row_h),
                );
                let lane_rect = egui::Rect::from_min_size(
                    egui::pos2(tracks_origin_x, row_y),
                    egui::vec2(content_w, row_h),
                );

                let track_id = app.project.tracks[track_idx].id;
                let track_kind = app.project.tracks[track_idx].kind;
                row_rects.push((track_id, track_kind, lane_rect));

                let lane_bg = if track_kind == TrackKind::Video {
                    if row_idx % 2 == 0 {
                        egui::Color32::from_rgb(28, 31, 40)
                    } else {
                        egui::Color32::from_rgb(24, 27, 35)
                    }
                } else if row_idx % 2 == 0 {
                    egui::Color32::from_rgb(24, 34, 32)
                } else {
                    egui::Color32::from_rgb(21, 30, 28)
                };
                painter.rect_filled(lane_rect, 0.0, lane_bg);
                painter.line_segment(
                    [
                        egui::pos2(full_rect.min.x, lane_rect.max.y),
                        egui::pos2(full_rect.max.x, lane_rect.max.y),
                    ],
                    egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(42, 46, 58)),
                );

                // Track header UI
                painter.rect_filled(header_rect, 0.0, egui::Color32::from_rgb(31, 34, 44));
                let mut child_ui = ui.new_child(
                    egui::UiBuilder::new()
                        .max_rect(header_rect.shrink(4.0))
                        .layout(egui::Layout::top_down(egui::Align::LEFT)),
                );
                let can_delete_track = app.project.tracks.len() > 2;
                let track = &mut app.project.tracks[track_idx];
                child_ui.horizontal(|ui| {
                    let tag = if track.kind == TrackKind::Video {
                        egui::RichText::new("V")
                            .small()
                            .strong()
                            .color(egui::Color32::from_rgb(100, 180, 255))
                    } else {
                        egui::RichText::new("A")
                            .small()
                            .strong()
                            .color(egui::Color32::from_rgb(100, 225, 140))
                    };
                    ui.label(tag);
                    ui.label(egui::RichText::new(&track.name).small().strong());
                });
                child_ui.horizontal(|ui| {
                    if ui
                        .selectable_label(track.muted, egui::RichText::new("M").small())
                        .on_hover_text("Mute Track")
                        .clicked()
                    {
                        track.muted = !track.muted;
                    }
                    if track.kind == TrackKind::Video
                        && ui
                            .selectable_label(track.hidden, egui::RichText::new("H").small())
                            .on_hover_text("Hide Video Track")
                            .clicked()
                    {
                        track.hidden = !track.hidden;
                        app.dirty_preview = true;
                    }
                    if ui
                        .selectable_label(track.locked, egui::RichText::new("L").small())
                        .on_hover_text("Lock Track")
                        .clicked()
                    {
                        track.locked = !track.locked;
                    }
                    if can_delete_track
                        && ui
                            .small_button("x")
                            .on_hover_text("Remove Track")
                            .clicked()
                    {
                        pending_delete_track = Some(track.id);
                    }
                });

                // Render clips on this track
                let track_locked = app.project.tracks[track_idx].locked;
                let clip_count = app.project.tracks[track_idx].clips.len();
                for c_idx in 0..clip_count {
                    let clip = app.project.tracks[track_idx].clips[c_idx].clone();
                    let x0 = tracks_origin_x + (clip.start_time as f32) * pps;
                    let w = ((clip.duration as f32) * pps).max(16.0);
                    let clip_rect = egui::Rect::from_min_size(
                        egui::pos2(x0, row_y + 4.0),
                        egui::vec2(w, row_h - 8.0),
                    );

                    let is_selected = app.selected_clip == Some(clip.id);
                    let fill = clip_color(&clip.content, is_selected);
                    painter.rect_filled(clip_rect, 4.0, fill);

                    // Draw waveform inside Audio clips
                    if let ClipContent::Audio { asset_id, .. } | ClipContent::Video { asset_id, .. } =
                        &clip.content
                    {
                        if let Some(abuf) = app.media_cache.audio.get(asset_id) {
                            draw_waveform(
                                &painter,
                                clip_rect,
                                abuf,
                                clip.source_in,
                                clip.duration,
                                matches!(clip.content, ClipContent::Audio { .. }),
                            );
                        }
                    }

                    // Draw keyframe diamonds on clips with motion keyframes
                    if !clip.keyframes.is_empty() {
                        let step = (clip.keyframes.len() / 25).max(1);
                        for (k_i, kf) in clip.keyframes.iter().enumerate() {
                            if k_i % step != 0 && k_i != clip.keyframes.len() - 1 {
                                continue;
                            }
                            let kx = x0 + (kf.time_offset as f32) * pps;
                            let ky = clip_rect.max.y - 6.0;
                            if kx >= clip_rect.min.x + 3.0 && kx <= clip_rect.max.x - 3.0 {
                                let pts = vec![
                                    egui::pos2(kx, ky - 3.5),
                                    egui::pos2(kx + 3.5, ky),
                                    egui::pos2(kx, ky + 3.5),
                                    egui::pos2(kx - 3.5, ky),
                                ];
                                painter.add(egui::Shape::convex_polygon(
                                    pts,
                                    egui::Color32::from_rgb(255, 225, 70),
                                    egui::Stroke::NONE,
                                ));
                            }
                        }
                    }

                    // Clip border
                    let border = if is_selected {
                        egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(255, 235, 110))
                    } else {
                        egui::Stroke::new(1.0_f32, egui::Color32::from_rgba_unmultiplied(0, 0, 0, 120))
                    };
                    painter.rect_stroke(clip_rect, 4.0, border, egui::StrokeKind::Inside);

                    // Clip title text (clipped to clip rect)
                    let clip_painter = painter.with_clip_rect(clip_rect.shrink(3.0));
                    clip_painter.text(
                        clip_rect.min + egui::vec2(6.0, 5.0),
                        egui::Align2::LEFT_TOP,
                        &clip.name,
                        egui::FontId::proportional(12.0),
                        egui::Color32::WHITE,
                    );

                    // Interactive clip drag + left/right edge trim
                    let resp = ui.interact(
                        clip_rect,
                        ui.id().with(("clip_rect", clip.id)),
                        egui::Sense::click_and_drag(),
                    );
                    if resp.clicked() || resp.drag_started() {
                        app.selected_clip = Some(clip.id);
                    }

                    if !track_locked {
                        if resp.drag_started() {
                            app.push_undo();
                            let ptr_x = resp
                                .interact_pointer_pos()
                                .map(|p| p.x)
                                .unwrap_or(clip_rect.center().x);
                            let edge = 8.0_f32.min(clip_rect.width() * 0.25);
                            let mode = if (ptr_x - clip_rect.min.x).abs() <= edge {
                                ClipDragMode::TrimLeft
                            } else if (ptr_x - clip_rect.max.x).abs() <= edge {
                                ClipDragMode::TrimRight
                            } else {
                                ClipDragMode::Move
                            };
                            app.timeline_drag = TimelineDragState {
                                clip_id: Some(clip.id),
                                mode: Some(mode),
                                orig_start: clip.start_time,
                                orig_duration: clip.duration,
                                orig_source_in: clip.source_in,
                                drag_origin_x: ptr_x,
                            };
                        }

                        if resp.dragged() && app.timeline_drag.clip_id == Some(clip.id) {
                            if let Some(pos) = resp.interact_pointer_pos() {
                                let dt = (pos.x - app.timeline_drag.drag_origin_x) as f64 / pps as f64;
                                let snap_tol = 8.0 / pps as f64;
                                match app.timeline_drag.mode {
                                    Some(ClipDragMode::Move) => {
                                        let mut new_start = (app.timeline_drag.orig_start + dt).max(0.0);
                                        if app.snap_enabled {
                                            new_start = snap_time(new_start, &snap_points, snap_tol);
                                        }
                                        if let Some((_, c)) = app.project.find_clip_mut(clip.id) {
                                            c.start_time = new_start;
                                        }
                                        // Check if pointer moved vertically onto another compatible track
                                        for &(tid, tkind, rect) in &row_rects {
                                            if rect.y_range().contains(pos.y) && tid != track_id {
                                                let clip_is_audio =
                                                    matches!(clip.content, ClipContent::Audio { .. });
                                                let compat = (clip_is_audio
                                                    && tkind == TrackKind::Audio)
                                                    || (!clip_is_audio
                                                        && tkind == TrackKind::Video);
                                                if compat {
                                                    pending_move_track = Some((clip.id, tid));
                                                }
                                            }
                                        }
                                        app.dirty_preview = true;
                                    }
                                    Some(ClipDragMode::TrimRight) => {
                                        let mut new_end =
                                            (app.timeline_drag.orig_start
                                                + app.timeline_drag.orig_duration
                                                + dt)
                                                .max(app.timeline_drag.orig_start + 0.15);
                                        if app.snap_enabled {
                                            new_end = snap_time(new_end, &snap_points, snap_tol);
                                        }
                                        if let Some((_, c)) = app.project.find_clip_mut(clip.id) {
                                            c.duration = (new_end - c.start_time).max(0.15);
                                        }
                                        app.dirty_preview = true;
                                    }
                                    Some(ClipDragMode::TrimLeft) => {
                                        let orig_end = app.timeline_drag.orig_start
                                            + app.timeline_drag.orig_duration;
                                        let mut new_start = (app.timeline_drag.orig_start + dt)
                                            .clamp(0.0, orig_end - 0.15);
                                        if app.snap_enabled {
                                            new_start = snap_time(new_start, &snap_points, snap_tol);
                                            new_start = new_start.clamp(0.0, orig_end - 0.15);
                                        }
                                        let delta = new_start - app.timeline_drag.orig_start;
                                        if let Some((_, c)) = app.project.find_clip_mut(clip.id) {
                                            c.start_time = new_start;
                                            c.duration = (orig_end - new_start).max(0.15);
                                            c.source_in =
                                                (app.timeline_drag.orig_source_in + delta).max(0.0);
                                        }
                                        app.dirty_preview = true;
                                    }
                                    None => {}
                                }
                            }
                        }

                        if resp.drag_stopped() && app.timeline_drag.clip_id == Some(clip.id) {
                            app.timeline_drag = TimelineDragState::default();
                        }
                    }
                }
            }

            // 3. Red Playhead Vertical Line
            let ph_x = tracks_origin_x + (app.playhead as f32) * pps;
            painter.line_segment(
                [egui::pos2(ph_x, full_rect.min.y), egui::pos2(ph_x, full_rect.max.y)],
                egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(245, 70, 75)),
            );
            let head_pts = vec![
                egui::pos2(ph_x - 6.0, full_rect.min.y),
                egui::pos2(ph_x + 6.0, full_rect.min.y),
                egui::pos2(ph_x, full_rect.min.y + 11.0),
            ];
            painter.add(egui::Shape::convex_polygon(
                head_pts,
                egui::Color32::from_rgb(245, 70, 75),
                egui::Stroke::NONE,
            ));
        });

    if let Some((cid, target_tid)) = pending_move_track {
        app.project.move_clip_to_track(cid, target_tid);
        app.dirty_preview = true;
    }
    if let Some(tid) = pending_delete_track {
        app.push_undo();
        app.project.tracks.retain(|t| t.id != tid);
        app.dirty_preview = true;
    }
}

fn snap_time(val: f64, targets: &[f64], tol: f64) -> f64 {
    let mut best = val;
    let mut best_dist = tol;
    for &t in targets {
        let d = (val - t).abs();
        if d < best_dist {
            best_dist = d;
            best = t;
        }
    }
    best
}

fn clip_color(content: &ClipContent, selected: bool) -> egui::Color32 {
    let base: [u8; 3] = match content {
        ClipContent::Video { .. } => [50, 112, 195],
        ClipContent::Image { .. } => [38, 148, 138],
        ClipContent::Text(_) => [190, 128, 40],
        ClipContent::Drawing(_) => [138, 72, 192],
        ClipContent::Audio { .. } => [52, 152, 86],
    };
    if selected {
        egui::Color32::from_rgb(
            base[0].saturating_add(30),
            base[1].saturating_add(30),
            base[2].saturating_add(30),
        )
    } else {
        egui::Color32::from_rgb(base[0], base[1], base[2])
    }
}

fn draw_waveform(
    painter: &egui::Painter,
    rect: egui::Rect,
    abuf: &crate::media::AudioBuffer,
    source_in: f64,
    duration: f64,
    is_audio_track: bool,
) {
    if abuf.waveform_peaks.is_empty() || rect.width() < 6.0 {
        return;
    }
    let bins_per_sec = 60.0_f64;
    let mid_y = if is_audio_track {
        rect.center().y + 4.0
    } else {
        rect.max.y - 6.0
    };
    let max_amp = if is_audio_track {
        rect.height() * 0.34
    } else {
        5.0
    };
    let color = egui::Color32::from_rgba_unmultiplied(220, 255, 225, 110);
    let cols = (rect.width() as usize / 2).clamp(2, 400);
    for i in 0..cols {
        let frac = i as f64 / cols as f64;
        let t = source_in + frac * duration;
        let bin = (t * bins_per_sec) as usize;
        if bin >= abuf.waveform_peaks.len() {
            break;
        }
        let amp = abuf.waveform_peaks[bin] * max_amp;
        let x = rect.min.x + (frac as f32) * rect.width();
        painter.line_segment(
            [egui::pos2(x, mid_y - amp), egui::pos2(x, mid_y + amp)],
            egui::Stroke::new(1.5_f32, color),
        );
    }
}
