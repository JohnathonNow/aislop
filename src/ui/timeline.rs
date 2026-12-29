use crate::model::{
    ClipContent, ClipId, ClipTransition, Easing, EffectPreset, MarkerId, SceneGroupId, TrackId,
    TrackKind, TransitionKind, VideoEffectKind,
};
use crate::ui::theme;
use crate::ui::{EditorApp, TimelineTool};
use eframe::egui;
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClipDragMode {
    Move,
    TrimLeft,
    TrimRight,
    Slip,
    Slide,
    Roll,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyframeLaneKind {
    Motion,
    EffectMix(usize),
    AudioVol,
    Speed,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct KeyframeDragState {
    pub clip_id: ClipId,
    pub kind: KeyframeLaneKind,
    pub kf_index: usize,
    pub drag_origin_x: f32,
    pub orig_time_offset: f64,
}

#[derive(Debug, Clone, Default)]
pub struct SceneGroupDragState {
    pub group_id: SceneGroupId,
    pub drag_origin_x: f32,
    pub orig_min_start: f64,
    pub last_applied_dt: f64,
}

#[derive(Debug, Default)]
pub struct TimelineDragState {
    pub clip_id: Option<ClipId>,
    pub mode: Option<ClipDragMode>,
    pub orig_start: f64,
    pub orig_duration: f64,
    pub orig_source_in: f64,
    pub last_trim_end: f64,
    pub last_drag_dt: f64,
    pub roll_partner_clip: Option<(ClipId, bool)>,
    pub drag_origin_x: f32,
    pub multi_orig_starts: HashMap<ClipId, f64>,
    pub marquee_origin: Option<egui::Pos2>,
    pub marquee_current: Option<egui::Pos2>,
    pub keyframe_drag: Option<KeyframeDragState>,
    pub scene_group_drag: Option<SceneGroupDragState>,
}

enum TimelineRow {
    SceneHeader {
        group_idx: usize,
        group_id: SceneGroupId,
        collapsed: bool,
    },
    TrackRow {
        track_idx: usize,
        group_color: Option<[u8; 3]>,
        group_id: Option<SceneGroupId>,
    },
}

enum PendingTimelineAction {
    MoveClipToTrack(ClipId, TrackId),
    DeleteTrack(TrackId),
    AddTrackToGroup(SceneGroupId, TrackKind),
    AssignTrackToGroup(TrackId, Option<SceneGroupId>),
    CreateGroupForTrack(TrackId),
    UngroupScene(SceneGroupId),
    ToggleGroupCollapsed(SceneGroupId),
    SetClipTransition {
        clip_id: ClipId,
        is_in: bool,
        kind: TransitionKind,
    },
    ToggleChromaKey(ClipId),
    AddClipEffect(ClipId, VideoEffectKind),
    ApplyClipPreset(ClipId, EffectPreset),
    ClearClipEffects(ClipId),
    SplitClip(ClipId),
    DeleteClip(ClipId),
    RippleDeleteClip(ClipId),
    DuplicateClip(ClipId),
    InsertFreezeFrame(ClipId),
    DetachAudio(ClipId),
    DecomposeCompound(ClipId),
    SelectTrack(TrackId),
    CloseTrackGaps(TrackId),
    RazorCut(ClipId, f64),
    DeleteMarker(MarkerId),
}

pub fn show_timeline(app: &mut EditorApp, ui: &mut egui::Ui) {
    // Clean, compact Timeline toolbar (never overflows even on narrower screens)
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;

        // Compact segmented tool chips (V / C / Y / U / N)
        for &(tool, short_lbl) in &[
            (TimelineTool::Select, "V"),
            (TimelineTool::Razor, "C"),
            (TimelineTool::Slip, "Y"),
            (TimelineTool::Slide, "U"),
            (TimelineTool::Roll, "N"),
        ] {
            if theme::tool_chip(ui, app.timeline_tool == tool, short_lbl)
                .on_hover_text(format!("{}: {}", tool.label(), tool.tooltip()))
                .clicked()
            {
                app.timeline_tool = tool;
            }
        }

        ui.separator();

        // Consolidated + Track menu
        ui.menu_button("+ Track", |ui| {
            if ui.button("+ Video Track").clicked() {
                app.push_undo();
                let count = app
                    .project
                    .tracks
                    .iter()
                    .filter(|t| t.kind == TrackKind::Video)
                    .count()
                    + 1;
                app.project.add_track_to_scene_group(
                    format!("Video {count}"),
                    TrackKind::Video,
                    app.selected_scene_group,
                );
                ui.close_menu();
            }
            if ui.button("+ Audio Track").clicked() {
                app.push_undo();
                let count = app
                    .project
                    .tracks
                    .iter()
                    .filter(|t| t.kind == TrackKind::Audio)
                    .count()
                    + 1;
                app.project.add_track_to_scene_group(
                    format!("Audio {count}"),
                    TrackKind::Audio,
                    app.selected_scene_group,
                );
                ui.close_menu();
            }
            if ui.button("+ Collapsible Scene Group").clicked() {
                app.push_undo();
                let scene_num = app.project.scene_groups.len() + 1;
                let gid = app
                    .project
                    .add_scene_group(format!("Scene {scene_num}"), None);
                let v_count = app
                    .project
                    .tracks
                    .iter()
                    .filter(|t| t.kind == TrackKind::Video)
                    .count()
                    + 1;
                app.project.add_track_to_scene_group(
                    format!("Scene {scene_num} Video {v_count}"),
                    TrackKind::Video,
                    Some(gid),
                );
                app.selected_scene_group = Some(gid);
                app.selected_clip = None;
                app.status_toast = format!("Created Scene Group 'Scene {scene_num}'.");
                ui.close_menu();
            }
            if !app.project.scene_groups.is_empty() {
                let any_expanded = app.project.scene_groups.iter().any(|g| !g.collapsed);
                let lbl = if any_expanded {
                    "Collapse All Scenes"
                } else {
                    "Expand All Scenes"
                };
                if ui.button(lbl).clicked() {
                    app.project.set_all_scene_groups_collapsed(any_expanded);
                    ui.close_menu();
                }
            }
            ui.separator();
            if ui.button("Close All Gaps on Track").clicked() {
                let target_tid = app
                    .selected_track
                    .or_else(|| {
                        app.selected_clip
                            .and_then(|cid| app.project.find_clip(cid).map(|(tid, _)| tid))
                    })
                    .or_else(|| app.project.tracks.first().map(|t| t.id));
                if let Some(tid) = target_tid {
                    app.push_undo();
                    let moved = app.project.close_gaps_on_track(tid);
                    app.mark_dirty();
                    app.status_toast = format!("Closed gaps on track ({moved} clip(s) shifted).");
                }
                ui.close_menu();
            }
        });

        ui.separator();

        // Core clip actions + Clip submenu
        let has_sel = !app.selected_clips.is_empty() || app.selected_clip.is_some();
        if ui
            .add_enabled(
                app.selected_clip.is_some(),
                egui::Button::new("Split").small(),
            )
            .on_hover_text("Split selected clip at playhead (S)")
            .clicked()
        {
            if let Some(cid) = app.selected_clip {
                app.push_undo();
                if let Some(new_id) = app.project.split_clip(cid, app.playhead) {
                    app.select_single_clip(new_id);
                    app.mark_dirty();
                }
            }
        }
        if theme::danger_button(ui, "Delete", has_sel)
            .on_hover_text("Delete selected clip(s) (Shift+Del or Ripple mode for Ripple Delete)")
            .clicked()
        {
            let ripple = app.ripple_edit_mode;
            app.delete_selected_clips(ripple);
        }
        ui.menu_button("Clip", |ui| {
            if ui
                .add_enabled(has_sel, egui::Button::new("Duplicate (Ctrl+D)"))
                .clicked()
            {
                app.duplicate_selected_clips();
                ui.close_menu();
            }
            if ui
                .add_enabled(
                    app.selected_clips.len() >= 2,
                    egui::Button::new("Link Selected Clips (Ctrl+L)"),
                )
                .clicked()
            {
                app.link_selected_clips();
                ui.close_menu();
            }
            if ui
                .add_enabled(has_sel, egui::Button::new("Unlink Selected Clips"))
                .clicked()
            {
                app.unlink_selected_clips();
                ui.close_menu();
            }
            ui.separator();
            if ui
                .add_enabled(has_sel, egui::Button::new("Create Compound Clip (Ctrl+G)"))
                .clicked()
            {
                app.create_compound_from_selection();
                ui.close_menu();
            }
            if ui
                .add_enabled(
                    app.selected_clips.len() >= 2,
                    egui::Button::new("Create Multicam Clip (Keys 1–4)"),
                )
                .clicked()
            {
                app.create_multicam_from_selection();
                ui.close_menu();
            }
        });

        ui.separator();

        // Compact Marker / Work Area menu
        ui.menu_button(
            if app.project.has_work_area() {
                "Marks *"
            } else {
                "Marks"
            },
            |ui| {
                if ui.button("+ Add Marker at Playhead (M)").clicked() {
                    app.push_undo();
                    let n = app.project.markers.len() + 1;
                    app.project.add_marker(app.playhead, format!("Marker {n}"), None);
                    app.status_toast = format!("Added Marker {n} at {:.2}s.", app.playhead);
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("Set Work Area In (I)").clicked() {
                    app.push_undo();
                    app.project.set_work_area_in(app.playhead);
                    ui.close_menu();
                }
                if ui.button("Set Work Area Out (O)").clicked() {
                    app.push_undo();
                    app.project.set_work_area_out(app.playhead);
                    ui.close_menu();
                }
                if app.project.has_work_area()
                    && ui.button("Clear Work Area (Alt+X)").clicked()
                {
                    app.push_undo();
                    app.project.clear_work_area();
                    ui.close_menu();
                }
            },
        );

        ui.separator();

        // Clean pill toggles for Snap, Ripple, and View popover
        if theme::pill_toggle(ui, app.snap_enabled, "Snap")
            .on_hover_text("Snap clips to playhead and edges")
            .clicked()
        {
            app.snap_enabled = !app.snap_enabled;
        }
        if theme::pill_toggle(ui, app.ripple_edit_mode, "Ripple")
            .on_hover_text("Ripple Delete & Ripple Trim shift downstream clips automatically")
            .clicked()
        {
            app.ripple_edit_mode = !app.ripple_edit_mode;
        }
        if theme::pill_toggle(ui, app.show_keyframe_lane, "KF")
            .on_hover_text("Toggle interactive Keyframe Lane for selected clip")
            .clicked()
        {
            app.show_keyframe_lane = !app.show_keyframe_lane;
        }
        if theme::pill_toggle(ui, app.show_filmstrips, "Thumbs")
            .on_hover_text("Show miniature video/image filmstrips inside timeline clips")
            .clicked()
        {
            app.show_filmstrips = !app.show_filmstrips;
        }

        if app.selected_clips.len() > 1 {
            ui.label(
                egui::RichText::new(format!("{} sel", app.selected_clips.len()))
                    .small()
                    .color(theme::ACCENT_AMBER),
            );
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.spacing_mut().slider_width = 95.0;
            ui.add(
                egui::Slider::new(&mut app.timeline_zoom, 25.0..=300.0)
                    .show_value(false),
            )
            .on_hover_text("Timeline horizontal zoom");
            ui.label(egui::RichText::new("Zoom").small().color(theme::TEXT_MUTED));
        });
    });

    ui.separator();

    // Build ordered display rows: Scene Groups (with their nested Video top-down & Audio tracks),
    // followed by any ungrouped tracks.
    let mut rows: Vec<TimelineRow> = Vec::new();
    for (g_idx, group) in app.project.scene_groups.iter().enumerate() {
        rows.push(TimelineRow::SceneHeader {
            group_idx: g_idx,
            group_id: group.id,
            collapsed: group.collapsed,
        });
        if !group.collapsed {
            let video_indices: Vec<usize> = app
                .project
                .tracks
                .iter()
                .enumerate()
                .filter(|(_, t)| t.scene_group_id == Some(group.id) && t.kind == TrackKind::Video)
                .map(|(i, _)| i)
                .rev()
                .collect();
            for ti in video_indices {
                rows.push(TimelineRow::TrackRow {
                    track_idx: ti,
                    group_color: Some(group.color),
                    group_id: Some(group.id),
                });
            }
            for (ti, t) in app.project.tracks.iter().enumerate() {
                if t.scene_group_id == Some(group.id) && t.kind == TrackKind::Audio {
                    rows.push(TimelineRow::TrackRow {
                        track_idx: ti,
                        group_color: Some(group.color),
                        group_id: Some(group.id),
                    });
                }
            }
        }
    }

    // Ungrouped tracks
    let ungrouped_video: Vec<usize> = app
        .project
        .tracks
        .iter()
        .enumerate()
        .filter(|(_, t)| t.scene_group_id.is_none() && t.kind == TrackKind::Video)
        .map(|(i, _)| i)
        .rev()
        .collect();
    for ti in ungrouped_video {
        rows.push(TimelineRow::TrackRow {
            track_idx: ti,
            group_color: None,
            group_id: None,
        });
    }
    for (ti, t) in app.project.tracks.iter().enumerate() {
        if t.scene_group_id.is_none() && t.kind == TrackKind::Audio {
            rows.push(TimelineRow::TrackRow {
                track_idx: ti,
                group_color: None,
                group_id: None,
            });
        }
    }

    let header_w = 185.0;
    let ruler_h = 24.0;
    let track_row_h = 44.0;
    let total_dur = (app.project.total_duration() + 6.0).max(16.0);
    let pps = app.timeline_zoom;
    let content_w = (total_dur as f32 * pps).max(ui.available_width() - header_w - 16.0);

    let row_heights: Vec<f32> = rows
        .iter()
        .map(|r| match r {
            TimelineRow::SceneHeader { collapsed, .. } => {
                if *collapsed {
                    42.0
                } else {
                    36.0
                }
            }
            TimelineRow::TrackRow { .. } => track_row_h,
        })
        .collect();
    let kf_lane_h = if app.show_keyframe_lane && app.selected_clip.is_some() {
        48.0
    } else {
        0.0
    };
    let total_rows_h: f32 = row_heights.iter().sum();
    let total_h = ruler_h + total_rows_h + kf_lane_h + 12.0;

    // Collect snap targets (playhead + clip boundaries outside active drag)
    let dragged_group_id = app
        .timeline_drag
        .scene_group_drag
        .as_ref()
        .map(|d| d.group_id);
    let mut snap_points: Vec<f64> = vec![0.0, app.playhead];
    for m in &app.project.markers {
        snap_points.push(m.time);
    }
    if let Some(wi) = app.project.work_area_in {
        snap_points.push(wi);
    }
    if let Some(wo) = app.project.work_area_out {
        snap_points.push(wo);
    }
    for track in &app.project.tracks {
        if dragged_group_id.is_some() && track.scene_group_id == dragged_group_id {
            continue;
        }
        for c in &track.clips {
            if Some(c.id) != app.timeline_drag.clip_id && !app.timeline_drag.multi_orig_starts.contains_key(&c.id) {
                snap_points.push(c.start_time);
                snap_points.push(c.end_time());
            }
        }
    }

    let scene_group_choices: Vec<(SceneGroupId, String)> = app
        .project
        .scene_groups
        .iter()
        .map(|g| (g.id, g.name.clone()))
        .collect();

    let mut pending_actions: Vec<PendingTimelineAction> = Vec::new();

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
            let header_corner =
                egui::Rect::from_min_size(full_rect.min, egui::vec2(header_w, ruler_h));
            painter.rect_filled(header_corner, 0.0, egui::Color32::from_rgb(20, 22, 29));
            painter.text(
                header_corner.center(),
                egui::Align2::CENTER_CENTER,
                "Scenes & Tracks",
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
                    [
                        egui::pos2(x, ruler_rect.min.y + 8.0),
                        egui::pos2(x, ruler_rect.max.y),
                    ],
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

            // Work-area In/Out shaded bracket bar on the ruler
            if app.project.has_work_area() {
                let (wa_in, wa_out) = app.project.effective_work_area();
                let x_in = tracks_origin_x + (wa_in as f32) * pps;
                let x_out = tracks_origin_x + (wa_out as f32) * pps;
                let wa_rect = egui::Rect::from_min_max(
                    egui::pos2(x_in, ruler_rect.min.y),
                    egui::pos2(x_out.max(x_in + 4.0), ruler_rect.max.y),
                );
                painter.rect_filled(
                    wa_rect,
                    0.0,
                    egui::Color32::from_rgba_unmultiplied(64, 158, 255, 58),
                );
                painter.line_segment(
                    [
                        egui::pos2(x_in, ruler_rect.min.y + 1.0),
                        egui::pos2(x_out, ruler_rect.min.y + 1.0),
                    ],
                    egui::Stroke::new(2.5_f32, egui::Color32::from_rgb(95, 195, 255)),
                );
                // Draggable In handle
                let in_handle = egui::Rect::from_center_size(
                    egui::pos2(x_in, ruler_rect.center().y),
                    egui::vec2(10.0, ruler_h),
                );
                let in_resp = ui.interact(
                    in_handle,
                    ui.id().with("work_area_in_handle"),
                    egui::Sense::drag(),
                );
                painter.rect_filled(
                    egui::Rect::from_min_size(egui::pos2(x_in - 2.0, ruler_rect.min.y), egui::vec2(4.0, ruler_h)),
                    1.0,
                    egui::Color32::from_rgb(100, 210, 255),
                );
                if in_resp.dragged() {
                    if let Some(pos) = in_resp.interact_pointer_pos() {
                        let sec = ((pos.x - tracks_origin_x) / pps).max(0.0) as f64;
                        app.project.set_work_area_in(sec);
                    }
                }
                // Draggable Out handle
                let out_handle = egui::Rect::from_center_size(
                    egui::pos2(x_out, ruler_rect.center().y),
                    egui::vec2(10.0, ruler_h),
                );
                let out_resp = ui.interact(
                    out_handle,
                    ui.id().with("work_area_out_handle"),
                    egui::Sense::drag(),
                );
                painter.rect_filled(
                    egui::Rect::from_min_size(egui::pos2(x_out - 2.0, ruler_rect.min.y), egui::vec2(4.0, ruler_h)),
                    1.0,
                    egui::Color32::from_rgb(100, 210, 255),
                );
                if out_resp.dragged() {
                    if let Some(pos) = out_resp.interact_pointer_pos() {
                        let sec = ((pos.x - tracks_origin_x) / pps).max(0.1) as f64;
                        app.project.set_work_area_out(sec);
                    }
                }
            }

            // Timeline Markers rendered as colored flag pins on the ruler
            let markers_snapshot = app.project.markers.clone();
            for m in &markers_snapshot {
                let mx = tracks_origin_x + (m.time as f32) * pps;
                let col = egui::Color32::from_rgb(m.color[0], m.color[1], m.color[2]);
                painter.line_segment(
                    [
                        egui::pos2(mx, ruler_rect.min.y + 4.0),
                        egui::pos2(mx, full_rect.max.y),
                    ],
                    egui::Stroke::new(
                        1.0_f32,
                        egui::Color32::from_rgba_unmultiplied(m.color[0], m.color[1], m.color[2], 70),
                    ),
                );
                let pin_rect = egui::Rect::from_min_size(
                    egui::pos2(mx - 5.0, ruler_rect.max.y - 12.0),
                    egui::vec2(10.0, 12.0),
                );
                let flag = vec![
                    egui::pos2(mx - 5.0, ruler_rect.max.y - 12.0),
                    egui::pos2(mx + 5.0, ruler_rect.max.y - 12.0),
                    egui::pos2(mx + 5.0, ruler_rect.max.y - 5.0),
                    egui::pos2(mx, ruler_rect.max.y),
                    egui::pos2(mx - 5.0, ruler_rect.max.y - 5.0),
                ];
                painter.add(egui::Shape::convex_polygon(flag, col, egui::Stroke::NONE));
                let m_resp = ui.interact(
                    pin_rect,
                    ui.id().with(("timeline_marker", m.id)),
                    egui::Sense::click(),
                );
                m_resp
                    .clone()
                    .on_hover_text(format!("{} ({:.2}s) — Click to seek, right-click to remove", m.label, m.time));
                if m_resp.clicked() {
                    app.seek(m.time);
                }
                m_resp.context_menu(|ui| {
                    ui.label(egui::RichText::new(&m.label).strong());
                    if ui.button("Jump to Marker").clicked() {
                        app.seek(m.time);
                        ui.close_menu();
                    }
                    if ui.button("Delete Marker").clicked() {
                        pending_actions.push(PendingTimelineAction::DeleteMarker(m.id));
                        ui.close_menu();
                    }
                });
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
                    if ruler_resp.dragged() {
                        app.trigger_audio_scrub(sec);
                    }
                }
            }

            // Empty timeline background marquee selection
            let tracks_bg_rect = egui::Rect::from_min_size(
                egui::pos2(tracks_origin_x, full_rect.min.y + ruler_h),
                egui::vec2(content_w, total_rows_h),
            );
            let bg_resp = ui.interact(
                tracks_bg_rect,
                ui.id().with("timeline_marquee_bg"),
                egui::Sense::click_and_drag(),
            );
            if bg_resp.clicked() && !ui.input(|i| i.modifiers.shift) {
                app.clear_selection();
            }
            if bg_resp.drag_started() {
                app.timeline_drag.marquee_origin = bg_resp.interact_pointer_pos();
                app.timeline_drag.marquee_current = app.timeline_drag.marquee_origin;
            }
            if bg_resp.dragged() {
                app.timeline_drag.marquee_current = bg_resp.interact_pointer_pos();
            }
            if bg_resp.drag_stopped() {
                if let (Some(a), Some(b)) = (
                    app.timeline_drag.marquee_origin.take(),
                    app.timeline_drag.marquee_current.take(),
                ) {
                    let mrect = egui::Rect::from_two_pos(a, b);
                    if mrect.width() > 4.0 || mrect.height() > 4.0 {
                        if !ui.input(|i| i.modifiers.shift) {
                            app.clear_selection();
                        }
                        let mut y_scan = full_rect.min.y + ruler_h;
                        for (row, &rh) in rows.iter().zip(row_heights.iter()) {
                            if let TimelineRow::TrackRow { track_idx, .. } = row {
                                let trk = &app.project.tracks[*track_idx];
                                for c in &trk.clips {
                                    let cx0 = tracks_origin_x + (c.start_time as f32) * pps;
                                    let cw = ((c.duration as f32) * pps).max(16.0);
                                    let crect = egui::Rect::from_min_size(
                                        egui::pos2(cx0, y_scan + 4.0),
                                        egui::vec2(cw, rh - 8.0),
                                    );
                                    if mrect.intersects(crect) {
                                        app.selected_clips.insert(c.id);
                                        app.selected_clip = Some(c.id);
                                    }
                                }
                            }
                            y_scan += rh;
                        }
                    }
                }
            }

            // Precompute visible track rects for vertical cross-track dragging
            let mut row_rects: Vec<(TrackId, TrackKind, egui::Rect)> = Vec::new();
            {
                let mut y_cursor = full_rect.min.y + ruler_h;
                for (row, &rh) in rows.iter().zip(row_heights.iter()) {
                    if let TimelineRow::TrackRow { track_idx, .. } = row {
                        let lane_rect = egui::Rect::from_min_size(
                            egui::pos2(tracks_origin_x, y_cursor),
                            egui::vec2(content_w, rh),
                        );
                        let trk = &app.project.tracks[*track_idx];
                        row_rects.push((trk.id, trk.kind, lane_rect));
                    }
                    y_cursor += rh;
                }
            }

            // 2. Render Rows (Scene Group Headers & Track Rows)
            let mut y_cursor = full_rect.min.y + ruler_h;
            for (row_idx, (row, &rh)) in rows.iter().zip(row_heights.iter()).enumerate() {
                let row_y = y_cursor;
                y_cursor += rh;

                let header_rect = egui::Rect::from_min_size(
                    egui::pos2(full_rect.min.x, row_y),
                    egui::vec2(header_w, rh),
                );
                let lane_rect = egui::Rect::from_min_size(
                    egui::pos2(tracks_origin_x, row_y),
                    egui::vec2(content_w, rh),
                );

                match *row {
                    TimelineRow::SceneHeader {
                        group_idx,
                        group_id,
                        collapsed,
                    } => {
                        let group_snapshot = app.project.scene_groups[group_idx].clone();
                        let accent = egui::Color32::from_rgb(
                            group_snapshot.color[0],
                            group_snapshot.color[1],
                            group_snapshot.color[2],
                        );
                        let is_selected = app.selected_scene_group == Some(group_id);

                        // Header & Lane backgrounds tinted with scene accent
                        let hdr_bg = if is_selected {
                            egui::Color32::from_rgb(44, 48, 64)
                        } else {
                            egui::Color32::from_rgb(34, 37, 49)
                        };
                        let lane_bg = egui::Color32::from_rgba_unmultiplied(
                            group_snapshot.color[0] / 4 + 18,
                            group_snapshot.color[1] / 4 + 20,
                            group_snapshot.color[2] / 4 + 26,
                            255,
                        );
                        painter.rect_filled(header_rect, 0.0, hdr_bg);
                        painter.rect_filled(lane_rect, 0.0, lane_bg);

                        // Left accent stripe
                        let stripe = egui::Rect::from_min_size(
                            header_rect.min,
                            egui::vec2(5.0, rh),
                        );
                        painter.rect_filled(stripe, 0.0, accent);

                        // Top & bottom separators
                        painter.line_segment(
                            [
                                egui::pos2(full_rect.min.x, row_y),
                                egui::pos2(full_rect.max.x, row_y),
                            ],
                            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(56, 62, 78)),
                        );
                        painter.line_segment(
                            [
                                egui::pos2(full_rect.min.x, row_y + rh),
                                egui::pos2(full_rect.max.x, row_y + rh),
                            ],
                            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(48, 54, 68)),
                        );

                        // Count child tracks
                        let child_track_count = app
                            .project
                            .tracks
                            .iter()
                            .filter(|t| t.scene_group_id == Some(group_id))
                            .count();

                        // Scene header controls
                        let inner_hdr = egui::Rect::from_min_max(
                            header_rect.min + egui::vec2(7.0, 2.0),
                            header_rect.max - egui::vec2(3.0, 2.0),
                        );
                        let mut child_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(inner_hdr)
                                .layout(egui::Layout::top_down(egui::Align::LEFT)),
                        );
                        child_ui.spacing_mut().item_spacing = egui::vec2(3.0, 1.0);
                        child_ui.horizontal(|ui| {
                            let chevron = if collapsed { "▶" } else { "▼" };
                            if ui
                                .small_button(egui::RichText::new(chevron).color(accent))
                                .on_hover_text(if collapsed {
                                    "Expand Scene Group"
                                } else {
                                    "Collapse Scene Group"
                                })
                                .clicked()
                            {
                                pending_actions
                                    .push(PendingTimelineAction::ToggleGroupCollapsed(group_id));
                            }
                            let name_text = egui::RichText::new(&group_snapshot.name)
                                .small()
                                .strong()
                                .color(if is_selected {
                                    egui::Color32::from_rgb(255, 235, 130)
                                } else {
                                    egui::Color32::WHITE
                                });
                            let name_resp = ui.selectable_label(is_selected, name_text);
                            if name_resp.clicked() {
                                app.selected_scene_group = Some(group_id);
                                app.selected_clip = None;
                            }
                            if name_resp.double_clicked() {
                                pending_actions
                                    .push(PendingTimelineAction::ToggleGroupCollapsed(group_id));
                            }
                        });
                        child_ui.horizontal(|ui| {
                            let g = &mut app.project.scene_groups[group_idx];
                            if ui
                                .selectable_label(g.muted, egui::RichText::new("M").small())
                                .on_hover_text("Mute Scene Group")
                                .clicked()
                            {
                                g.muted = !g.muted;
                            }
                            if ui
                                .selectable_label(g.hidden, egui::RichText::new("H").small())
                                .on_hover_text("Hide Scene Group")
                                .clicked()
                            {
                                g.hidden = !g.hidden;
                                app.dirty_preview = true;
                            }
                            if ui
                                .selectable_label(g.locked, egui::RichText::new("L").small())
                                .on_hover_text("Lock Scene Group")
                                .clicked()
                            {
                                g.locked = !g.locked;
                            }
                            if ui
                                .small_button("+V")
                                .on_hover_text("Add Video Track to Scene")
                                .clicked()
                            {
                                pending_actions.push(PendingTimelineAction::AddTrackToGroup(
                                    group_id,
                                    TrackKind::Video,
                                ));
                            }
                            if ui
                                .small_button("+A")
                                .on_hover_text("Add Audio Track to Scene")
                                .clicked()
                            {
                                pending_actions.push(PendingTimelineAction::AddTrackToGroup(
                                    group_id,
                                    TrackKind::Audio,
                                ));
                            }
                            if ui
                                .small_button("×")
                                .on_hover_text("Ungroup Scene (keeps all tracks)")
                                .clicked()
                            {
                                pending_actions
                                    .push(PendingTimelineAction::UngroupScene(group_id));
                            }
                        });

                        // Scene Group Summary Bar in the timeline lane
                        let bounds = app.project.scene_group_bounds(group_id);
                        if let Some((min_start, max_end, clip_count)) = bounds {
                            let bar_x0 = tracks_origin_x + (min_start as f32) * pps;
                            let bar_w = (((max_end - min_start) as f32) * pps).max(32.0);
                            let pad_y = if collapsed { 4.0 } else { 5.0 };
                            let bar_rect = egui::Rect::from_min_size(
                                egui::pos2(bar_x0, row_y + pad_y),
                                egui::vec2(bar_w, rh - pad_y * 2.0),
                            );

                            let fill_alpha = if collapsed { 215 } else { 90 };
                            let bar_fill = egui::Color32::from_rgba_unmultiplied(
                                (group_snapshot.color[0] as u16 * 6 / 10) as u8,
                                (group_snapshot.color[1] as u16 * 6 / 10) as u8,
                                (group_snapshot.color[2] as u16 * 6 / 10) as u8,
                                fill_alpha,
                            );
                            painter.rect_filled(bar_rect, 5.0, bar_fill);

                            // When collapsed, draw miniature clip strips inside the summary bar
                            if collapsed {
                                let child_tracks: Vec<_> = app
                                    .project
                                    .tracks
                                    .iter()
                                    .filter(|t| t.scene_group_id == Some(group_id))
                                    .collect();
                                let lane_count = child_tracks.len().max(1);
                                let strips_top = bar_rect.min.y + 15.0;
                                let strips_h = (bar_rect.max.y - strips_top - 3.0).max(4.0);
                                let sub_h = (strips_h / lane_count as f32).clamp(2.5, 6.0);
                                let clip_p = painter.with_clip_rect(bar_rect.shrink(2.0));
                                for (li, trk) in child_tracks.iter().enumerate() {
                                    let sy = strips_top + (li as f32) * sub_h;
                                    for c in &trk.clips {
                                        let cx0 = tracks_origin_x + (c.start_time as f32) * pps;
                                        let cw = ((c.duration as f32) * pps).max(4.0);
                                        let mini_r = egui::Rect::from_min_size(
                                            egui::pos2(cx0, sy),
                                            egui::vec2(cw, (sub_h - 1.0).max(2.0)),
                                        );
                                        clip_p.rect_filled(
                                            mini_r,
                                            1.5,
                                            clip_color(&c.content, false),
                                        );
                                    }
                                }
                            }

                            let border_col = if is_selected {
                                egui::Color32::from_rgb(255, 235, 110)
                            } else {
                                accent
                            };
                            painter.rect_stroke(
                                bar_rect,
                                5.0,
                                egui::Stroke::new(
                                    if is_selected { 2.0_f32 } else { 1.2_f32 },
                                    border_col,
                                ),
                                egui::StrokeKind::Inside,
                            );

                            // Summary text inside scene bar
                            let dur = (max_end - min_start).max(0.0);
                            let summary = if collapsed {
                                format!(
                                    "▶ {}  ·  {} tracks, {} clips ({:.1}s)",
                                    group_snapshot.name, child_track_count, clip_count, dur
                                )
                            } else {
                                format!(
                                    "{}  ({} tracks · {:.1}s–{:.1}s)",
                                    group_snapshot.name, child_track_count, min_start, max_end
                                )
                            };
                            let text_p = painter.with_clip_rect(bar_rect.shrink(4.0));
                            text_p.text(
                                egui::pos2(bar_rect.min.x + 6.0, bar_rect.min.y + 3.0),
                                egui::Align2::LEFT_TOP,
                                summary,
                                egui::FontId::proportional(11.0),
                                egui::Color32::WHITE,
                            );

                            // Interactive drag to move entire scene group in time + double-click to collapse/expand
                            let bar_resp = ui.interact(
                                bar_rect,
                                ui.id().with(("scene_bar", group_id)),
                                egui::Sense::click_and_drag(),
                            );
                            if bar_resp.clicked() || bar_resp.drag_started() {
                                app.selected_scene_group = Some(group_id);
                                app.selected_clip = None;
                            }
                            if bar_resp.double_clicked() {
                                pending_actions
                                    .push(PendingTimelineAction::ToggleGroupCollapsed(group_id));
                            }
                            if !group_snapshot.locked {
                                if bar_resp.drag_started() {
                                    app.push_undo();
                                    let ptr_x = bar_resp
                                        .interact_pointer_pos()
                                        .map(|p| p.x)
                                        .unwrap_or(bar_rect.center().x);
                                    app.timeline_drag.scene_group_drag = Some(SceneGroupDragState {
                                        group_id,
                                        drag_origin_x: ptr_x,
                                        orig_min_start: min_start,
                                        last_applied_dt: 0.0,
                                    });
                                }
                                if bar_resp.dragged() {
                                    if let Some(drag) = &app.timeline_drag.scene_group_drag {
                                        if drag.group_id == group_id {
                                            if let Some(pos) = bar_resp.interact_pointer_pos() {
                                                let raw_dt = (pos.x - drag.drag_origin_x) as f64
                                                    / pps as f64;
                                                let mut target_start =
                                                    (drag.orig_min_start + raw_dt).max(0.0);
                                                if app.snap_enabled {
                                                    let snap_tol = 8.0 / pps as f64;
                                                    target_start = snap_time(
                                                        target_start,
                                                        &snap_points,
                                                        snap_tol,
                                                    );
                                                }
                                                let desired_dt =
                                                    target_start - drag.orig_min_start;
                                                let inc = desired_dt - drag.last_applied_dt;
                                                let applied = app
                                                    .project
                                                    .shift_scene_group_clips(group_id, inc);
                                                if let Some(d) =
                                                    &mut app.timeline_drag.scene_group_drag
                                                {
                                                    d.last_applied_dt += applied;
                                                }
                                                app.dirty_preview = true;
                                            }
                                        }
                                    }
                                }
                                if bar_resp.drag_stopped() {
                                    if app
                                        .timeline_drag
                                        .scene_group_drag
                                        .as_ref()
                                        .map(|d| d.group_id == group_id)
                                        .unwrap_or(false)
                                    {
                                        app.timeline_drag.scene_group_drag = None;
                                    }
                                }
                            }
                            bar_resp.on_hover_text(
                                "Drag horizontally to shift all clips in this scene · Double-click to collapse/expand",
                            );
                        } else {
                            // Empty scene group lane hint
                            let empty_resp = ui.interact(
                                lane_rect,
                                ui.id().with(("scene_empty", group_id)),
                                egui::Sense::click(),
                            );
                            if empty_resp.clicked() {
                                app.selected_scene_group = Some(group_id);
                                app.selected_clip = None;
                            }
                            if empty_resp.double_clicked() {
                                pending_actions
                                    .push(PendingTimelineAction::ToggleGroupCollapsed(group_id));
                            }
                            painter.text(
                                egui::pos2(lane_rect.min.x + 10.0, lane_rect.center().y),
                                egui::Align2::LEFT_CENTER,
                                format!("Empty scene ({child_track_count} tracks)"),
                                egui::FontId::proportional(11.0),
                                egui::Color32::from_gray(130),
                            );
                        }
                    }

                    TimelineRow::TrackRow {
                        track_idx,
                        group_color,
                        group_id,
                    } => {
                        let track_id = app.project.tracks[track_idx].id;
                        let track_kind = app.project.tracks[track_idx].kind;
                        let effective_locked =
                            app.project.is_track_effectively_locked(&app.project.tracks[track_idx]);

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

                        // Track header UI (indented with accent rail when nested inside a Scene Group)
                        painter.rect_filled(header_rect, 0.0, egui::Color32::from_rgb(31, 34, 44));
                        let left_pad = if let Some(rgb) = group_color {
                            let rail = egui::Rect::from_min_size(
                                header_rect.min,
                                egui::vec2(5.0, rh),
                            );
                            painter.rect_filled(
                                rail,
                                0.0,
                                egui::Color32::from_rgba_unmultiplied(rgb[0], rgb[1], rgb[2], 190),
                            );
                            10.0
                        } else {
                            4.0
                        };

                        let hdr_inner = egui::Rect::from_min_max(
                            header_rect.min + egui::vec2(left_pad, 3.0),
                            header_rect.max - egui::vec2(4.0, 3.0),
                        );
                        let mut child_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(hdr_inner)
                                .layout(egui::Layout::top_down(egui::Align::LEFT)),
                        );
                        child_ui.spacing_mut().item_spacing = egui::vec2(3.0, 1.0);
                        let can_delete_track = app.project.tracks.len() > 2;
                        let is_track_selected = app.selected_track == Some(track_id);
                        let track = &mut app.project.tracks[track_idx];
                        let track_fx_count = track.active_effect_count();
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
                            let name_rt = egui::RichText::new(&track.name)
                                .small()
                                .strong()
                                .color(if is_track_selected {
                                    egui::Color32::from_rgb(255, 225, 120)
                                } else {
                                    egui::Color32::from_gray(230)
                                });
                            if ui.selectable_label(is_track_selected, name_rt).clicked() {
                                pending_actions.push(PendingTimelineAction::SelectTrack(track_id));
                            }
                        });
                        child_ui.horizontal(|ui| {
                            if ui
                                .selectable_label(track.muted, egui::RichText::new("M").small())
                                .on_hover_text("Mute Track")
                                .clicked()
                            {
                                track.muted = !track.muted;
                            }
                            if ui
                                .selectable_label(
                                    track.solo,
                                    egui::RichText::new("S")
                                        .small()
                                        .color(egui::Color32::from_rgb(255, 215, 80)),
                                )
                                .on_hover_text("Solo Track Audio")
                                .clicked()
                            {
                                track.solo = !track.solo;
                            }
                            if track.kind == TrackKind::Video
                                && ui
                                    .selectable_label(
                                        track.hidden,
                                        egui::RichText::new("H").small(),
                                    )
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
                            if track.kind == TrackKind::Video {
                                let fx_lbl = if track_fx_count > 0 {
                                    format!("FX×{track_fx_count}")
                                } else {
                                    "FX".to_string()
                                };
                                let fx_col = if track_fx_count > 0 {
                                    egui::Color32::from_rgb(255, 205, 95)
                                } else {
                                    egui::Color32::from_gray(165)
                                };
                                if ui
                                    .selectable_label(
                                        is_track_selected,
                                        egui::RichText::new(fx_lbl).small().color(fx_col),
                                    )
                                    .on_hover_text("Open Track-Level Effect Stack in Inspector")
                                    .clicked()
                                {
                                    pending_actions
                                        .push(PendingTimelineAction::SelectTrack(track_id));
                                }
                            }
                            // Consolidated Track options menu (Scene Group, Close Gaps, Delete Track)
                            ui.menu_button(egui::RichText::new("...").small(), |ui| {
                                ui.label(egui::RichText::new("Scene Group").small().weak());
                                if group_id.is_some()
                                    && ui.button("Remove from Scene Group").clicked()
                                {
                                    pending_actions.push(
                                        PendingTimelineAction::AssignTrackToGroup(track_id, None),
                                    );
                                    ui.close_menu();
                                }
                                for (gid, gname) in &scene_group_choices {
                                    let is_cur = group_id == Some(*gid);
                                    if ui.selectable_label(is_cur, gname).clicked() {
                                        pending_actions.push(
                                            PendingTimelineAction::AssignTrackToGroup(
                                                track_id,
                                                Some(*gid),
                                            ),
                                        );
                                        ui.close_menu();
                                    }
                                }
                                ui.separator();
                                if ui.button("+ New Scene Group...").clicked() {
                                    pending_actions.push(
                                        PendingTimelineAction::CreateGroupForTrack(track_id),
                                    );
                                    ui.close_menu();
                                }
                                ui.separator();
                                if ui.button("Close All Gaps on Track").clicked() {
                                    pending_actions
                                        .push(PendingTimelineAction::CloseTrackGaps(track_id));
                                    ui.close_menu();
                                }
                                if can_delete_track {
                                    ui.separator();
                                    if ui
                                        .button(
                                            egui::RichText::new("Remove Track")
                                                .color(egui::Color32::from_rgb(255, 130, 135)),
                                        )
                                        .clicked()
                                    {
                                        pending_actions
                                            .push(PendingTimelineAction::DeleteTrack(track_id));
                                        ui.close_menu();
                                    }
                                }
                            });
                        });

                        // Render clips on this track
                        let clip_count = app.project.tracks[track_idx].clips.len();
                        for c_idx in 0..clip_count {
                            let clip = app.project.tracks[track_idx].clips[c_idx].clone();
                            let x0 = tracks_origin_x + (clip.start_time as f32) * pps;
                            let w = ((clip.duration as f32) * pps).max(16.0);
                            let clip_rect = egui::Rect::from_min_size(
                                egui::pos2(x0, row_y + 4.0),
                                egui::vec2(w, rh - 8.0),
                            );

                            let is_selected = app.is_clip_selected(clip.id);
                            let fill = clip_color(&clip.content, is_selected);
                            painter.rect_filled(clip_rect, 4.0, fill);

                            // Draw video/image filmstrip thumbnails inside clips when enabled
                            if app.show_filmstrips && clip_rect.width() >= 34.0 {
                                if let ClipContent::Video { asset_id, .. }
                                | ClipContent::Image { asset_id } = &clip.content
                                {
                                    if let Some(asset) = app.project.get_asset(*asset_id).cloned() {
                                        let strip_count = if matches!(clip.content, ClipContent::Image { .. }) {
                                            1usize
                                        } else {
                                            8usize
                                        };
                                        let key = (*asset_id, strip_count);
                                        if !app.thumbnail_textures.contains_key(&key) {
                                            let frames = app
                                                .media_cache
                                                .get_thumbnail_strip(&asset, strip_count, 48, 28);
                                            if !frames.is_empty() {
                                                let handles: Vec<egui::TextureHandle> = frames
                                                    .iter()
                                                    .enumerate()
                                                    .map(|(fi, f)| {
                                                        let img = egui::ColorImage::from_rgba_unmultiplied(
                                                            [f.width as usize, f.height as usize],
                                                            &f.data,
                                                        );
                                                        ui.ctx().load_texture(
                                                            format!("thumb_{}_{}", asset_id, fi),
                                                            img,
                                                            egui::TextureOptions::LINEAR,
                                                        )
                                                    })
                                                    .collect();
                                                app.thumbnail_textures.insert(key, handles);
                                            }
                                        }
                                        if let Some(handles) = app.thumbnail_textures.get(&key) {
                                            if !handles.is_empty() {
                                                let thumb_h = (clip_rect.height() - 4.0).max(8.0);
                                                let thumb_w = (thumb_h * (16.0 / 9.0)).clamp(24.0, 56.0);
                                                let slots = ((clip_rect.width() / thumb_w).ceil() as usize).clamp(1, 32);
                                                let clip_painter = painter.with_clip_rect(clip_rect.shrink(1.0));
                                                let asset_dur = asset.duration.max(0.1);
                                                for s_i in 0..slots {
                                                    let frac = (s_i as f64 + 0.5) / slots as f64;
                                                    let t_clip = clip.start_time + frac * clip.duration;
                                                    let src_t = clip.source_time_at(t_clip, asset_dur);
                                                    let idx = ((src_t / asset_dur) * handles.len() as f64)
                                                        .floor()
                                                        .clamp(0.0, (handles.len() - 1) as f64)
                                                        as usize;
                                                    let tr = egui::Rect::from_min_size(
                                                        egui::pos2(
                                                            clip_rect.min.x + s_i as f32 * thumb_w,
                                                            clip_rect.min.y + 2.0,
                                                        ),
                                                        egui::vec2(thumb_w, thumb_h),
                                                    );
                                                    clip_painter.image(
                                                        handles[idx].id(),
                                                        tr,
                                                        egui::Rect::from_min_max(
                                                            egui::pos2(0.0, 0.0),
                                                            egui::pos2(1.0, 1.0),
                                                        ),
                                                        egui::Color32::from_rgba_unmultiplied(255, 255, 255, 135),
                                                    );
                                                }
                                                // Subtle top gradient band so clip title remains legible
                                                clip_painter.rect_filled(
                                                    egui::Rect::from_min_size(
                                                        clip_rect.min,
                                                        egui::vec2(clip_rect.width(), 16.0),
                                                    ),
                                                    0.0,
                                                    egui::Color32::from_rgba_unmultiplied(12, 16, 24, 145),
                                                );
                                            }
                                        }
                                    }
                                }
                            }

                            // Draw equal-power crossfade X overlay when same-track audio clips overlap
                            if let ClipContent::Audio { audio, .. } = &clip.content {
                                if audio.auto_crossfade {
                                    for o_idx in 0..clip_count {
                                        if o_idx == c_idx {
                                            continue;
                                        }
                                        let other = &app.project.tracks[track_idx].clips[o_idx];
                                        if other.start_time < clip.start_time && other.end_time() > clip.start_time {
                                            let ov_end = other.end_time().min(clip.end_time());
                                            let ov_w = ((ov_end - clip.start_time) as f32 * pps).max(4.0);
                                            let xr = egui::Rect::from_min_size(
                                                clip_rect.min,
                                                egui::vec2(ov_w.min(clip_rect.width()), clip_rect.height()),
                                            );
                                            painter.rect_filled(
                                                xr,
                                                2.0,
                                                egui::Color32::from_rgba_unmultiplied(255, 225, 110, 50),
                                            );
                                            painter.line_segment(
                                                [xr.min, xr.max],
                                                egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(255, 225, 110)),
                                            );
                                            painter.line_segment(
                                                [egui::pos2(xr.min.x, xr.max.y), egui::pos2(xr.max.x, xr.min.y)],
                                                egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(255, 225, 110)),
                                            );
                                        }
                                    }
                                }
                            }

                            // Draw waveform inside Audio/Video clips
                            if let ClipContent::Audio { asset_id, .. }
                            | ClipContent::Video { asset_id, .. } = &clip.content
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

                            // Draw transition-in / transition-out visual wedges and badges
                            if clip.is_visual() {
                                let (in_d, out_d) = clip.effective_transition_durations();
                                if in_d > 0.001 {
                                    let tw = ((in_d as f32) * pps)
                                        .clamp(10.0, (clip_rect.width() * 0.5).max(10.0));
                                    let wedge = vec![
                                        clip_rect.min,
                                        egui::pos2(clip_rect.min.x + tw, clip_rect.min.y),
                                        egui::pos2(clip_rect.min.x, clip_rect.max.y),
                                    ];
                                    painter.add(egui::Shape::convex_polygon(
                                        wedge,
                                        egui::Color32::from_rgba_unmultiplied(110, 235, 255, 95),
                                        egui::Stroke::NONE,
                                    ));
                                    painter.line_segment(
                                        [
                                            egui::pos2(clip_rect.min.x, clip_rect.max.y),
                                            egui::pos2(clip_rect.min.x + tw, clip_rect.min.y),
                                        ],
                                        egui::Stroke::new(
                                            1.4_f32,
                                            egui::Color32::from_rgb(130, 240, 255),
                                        ),
                                    );
                                    if tw >= 24.0 {
                                        let pill = egui::Rect::from_min_size(
                                            egui::pos2(clip_rect.min.x + 2.0, clip_rect.max.y - 14.0),
                                            egui::vec2((tw - 4.0).clamp(22.0, 56.0), 12.0),
                                        );
                                        painter.rect_filled(
                                            pill,
                                            2.5,
                                            egui::Color32::from_rgba_unmultiplied(16, 42, 56, 200),
                                        );
                                        let p_clip = painter.with_clip_rect(pill);
                                        p_clip.text(
                                            pill.center(),
                                            egui::Align2::CENTER_CENTER,
                                            clip.transition_in.kind.short_label(),
                                            egui::FontId::proportional(9.0),
                                            egui::Color32::from_rgb(155, 245, 255),
                                        );
                                    }
                                }
                                if out_d > 0.001 {
                                    let tw = ((out_d as f32) * pps)
                                        .clamp(10.0, (clip_rect.width() * 0.5).max(10.0));
                                    let wedge = vec![
                                        egui::pos2(clip_rect.max.x - tw, clip_rect.min.y),
                                        egui::pos2(clip_rect.max.x, clip_rect.min.y),
                                        clip_rect.max,
                                    ];
                                    painter.add(egui::Shape::convex_polygon(
                                        wedge,
                                        egui::Color32::from_rgba_unmultiplied(255, 175, 95, 95),
                                        egui::Stroke::NONE,
                                    ));
                                    painter.line_segment(
                                        [
                                            egui::pos2(clip_rect.max.x - tw, clip_rect.min.y),
                                            clip_rect.max,
                                        ],
                                        egui::Stroke::new(
                                            1.4_f32,
                                            egui::Color32::from_rgb(255, 195, 115),
                                        ),
                                    );
                                    if tw >= 24.0 {
                                        let pw = (tw - 4.0).clamp(22.0, 56.0);
                                        let pill = egui::Rect::from_min_size(
                                            egui::pos2(
                                                clip_rect.max.x - pw - 2.0,
                                                clip_rect.max.y - 14.0,
                                            ),
                                            egui::vec2(pw, 12.0),
                                        );
                                        painter.rect_filled(
                                            pill,
                                            2.5,
                                            egui::Color32::from_rgba_unmultiplied(58, 34, 14, 200),
                                        );
                                        let p_clip = painter.with_clip_rect(pill);
                                        p_clip.text(
                                            pill.center(),
                                            egui::Align2::CENTER_CENTER,
                                            clip.transition_out.kind.short_label(),
                                            egui::FontId::proportional(9.0),
                                            egui::Color32::from_rgb(255, 215, 140),
                                        );
                                    }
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

                            // Draw timed stroke markers & replay speed badge on recorded drawing clips
                            if let ClipContent::Drawing(props) = &clip.content {
                                if props.animate_reveal && props.has_recorded_timing() {
                                    let speed = props.playback_speed.clamp(0.05, 50.0);
                                    let step = (props.strokes.len() / 32).max(1);
                                    for (s_i, stroke) in props.strokes.iter().enumerate() {
                                        if s_i % step != 0 && s_i != props.strokes.len() - 1 {
                                            continue;
                                        }
                                        let sx = x0 + ((stroke.appear_at / speed) as f32) * pps;
                                        let sy = clip_rect.max.y - 6.0;
                                        if sx >= clip_rect.min.x + 3.0
                                            && sx <= clip_rect.max.x - 3.0
                                        {
                                            painter.circle_filled(
                                                egui::pos2(sx, sy),
                                                2.8,
                                                egui::Color32::from_rgb(255, 165, 240),
                                            );
                                        }
                                    }
                                    if (speed - 1.0).abs() > 0.01 && clip_rect.width() >= 48.0 {
                                        let badge = egui::Rect::from_min_size(
                                            egui::pos2(clip_rect.max.x - 34.0, clip_rect.min.y + 3.0),
                                            egui::vec2(30.0, 13.0),
                                        );
                                        painter.rect_filled(
                                            badge,
                                            3.0,
                                            egui::Color32::from_rgba_unmultiplied(45, 16, 62, 210),
                                        );
                                        painter.text(
                                            badge.center(),
                                            egui::Align2::CENTER_CENTER,
                                            format!("{speed:.1}x"),
                                            egui::FontId::proportional(9.5),
                                            egui::Color32::from_rgb(245, 190, 255),
                                        );
                                    }
                                }
                            }

                            // Draw KEY and FX badges on top-right of clips
                            let mut badge_right_x = clip_rect.max.x - 4.0;
                            if clip.supports_chroma_key()
                                && clip.chroma_key.enabled
                                && clip_rect.width() >= 44.0
                            {
                                let badge_w = 28.0;
                                let badge = egui::Rect::from_min_size(
                                    egui::pos2(badge_right_x - badge_w, clip_rect.min.y + 3.0),
                                    egui::vec2(badge_w, 13.0),
                                );
                                painter.rect_filled(
                                    badge,
                                    3.0,
                                    egui::Color32::from_rgba_unmultiplied(20, 74, 42, 225),
                                );
                                painter.text(
                                    badge.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "KEY",
                                    egui::FontId::proportional(9.0),
                                    egui::Color32::from_rgb(125, 250, 165),
                                );
                                badge_right_x -= badge_w + 3.0;
                            }
                            let active_fx_count = clip.active_effect_count();
                            if clip.is_visual() && active_fx_count > 0 && clip_rect.width() >= 48.0
                            {
                                let fx_text = if active_fx_count == 1 {
                                    "FX".to_string()
                                } else {
                                    format!("FX×{active_fx_count}")
                                };
                                let badge_w = if active_fx_count == 1 { 22.0 } else { 34.0 };
                                if badge_right_x - badge_w >= clip_rect.min.x + 12.0 {
                                    let badge = egui::Rect::from_min_size(
                                        egui::pos2(badge_right_x - badge_w, clip_rect.min.y + 3.0),
                                        egui::vec2(badge_w, 13.0),
                                    );
                                    painter.rect_filled(
                                        badge,
                                        3.0,
                                        egui::Color32::from_rgba_unmultiplied(82, 54, 14, 230),
                                    );
                                    painter.text(
                                        badge.center(),
                                        egui::Align2::CENTER_CENTER,
                                        fx_text,
                                        egui::FontId::proportional(9.0),
                                        egui::Color32::from_rgb(255, 210, 105),
                                    );
                                }
                            }

                            // Clip border
                            let border = if is_selected {
                                egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(255, 235, 110))
                            } else {
                                egui::Stroke::new(
                                    1.0_f32,
                                    egui::Color32::from_rgba_unmultiplied(0, 0, 0, 120),
                                )
                            };
                            painter.rect_stroke(clip_rect, 4.0, border, egui::StrokeKind::Inside);

                            // Clip title text + speed/reverse/freeze/link/stab badges (clipped to clip rect)
                            let clip_painter = painter.with_clip_rect(clip_rect.shrink(3.0));
                            let mut title_display = clip.name.clone();
                            if clip.linked_group_id.is_some() {
                                title_display.push_str(" [LNK]");
                            }
                            if clip.stabilization.is_active() {
                                title_display.push_str(" [STAB]");
                            }
                            if clip.corner_pin.is_active() {
                                title_display.push_str(" [3D]");
                            }
                            if clip.track_matte.is_active() {
                                title_display.push_str(" [MATTE]");
                            }
                            if clip.freeze_frame.is_some() {
                                title_display.push_str(" [FREEZE]");
                            } else {
                                if (clip.playback_rate - 1.0).abs() > 0.01 {
                                    title_display
                                        .push_str(&format!(" [{:.2}x]", clip.playback_rate));
                                }
                                if clip.reverse {
                                    title_display.push_str(" [REV]");
                                }
                            }
                            clip_painter.text(
                                clip_rect.min + egui::vec2(6.0, 4.0),
                                egui::Align2::LEFT_TOP,
                                &title_display,
                                egui::FontId::proportional(11.5),
                                egui::Color32::WHITE,
                            );

                            // Interactive clip drag + left/right edge trim + Razor/Slip/Slide/Roll tools + right-click menu
                            let resp = ui.interact(
                                clip_rect,
                                ui.id().with(("clip_rect", clip.id)),
                                egui::Sense::click_and_drag(),
                            );
                            if resp.clicked() {
                                if app.timeline_tool == TimelineTool::Razor && !effective_locked {
                                    let cut_t = resp
                                        .interact_pointer_pos()
                                        .map(|p| {
                                            ((p.x - lane_rect.min.x) / pps).max(0.0) as f64
                                        })
                                        .unwrap_or(app.playhead);
                                    pending_actions
                                        .push(PendingTimelineAction::RazorCut(clip.id, cut_t));
                                } else if ui.input(|i| i.modifiers.shift) {
                                    app.toggle_select_clip(clip.id);
                                } else {
                                    app.select_single_clip(clip.id);
                                }
                            } else if resp.drag_started() || resp.secondary_clicked() {
                                if !app.is_clip_selected(clip.id) {
                                    app.select_single_clip(clip.id);
                                } else {
                                    app.selected_clip = Some(clip.id);
                                    app.selected_scene_group = None;
                                }
                            }

                            if clip.is_visual() {
                                let mut tip = format!(
                                    "{} ({:.2}s – {:.2}s)",
                                    clip.name,
                                    clip.start_time,
                                    clip.end_time()
                                );
                                if clip.transition_in.is_active() {
                                    tip.push_str(&format!(
                                        "\nIn: {} ({:.2}s)",
                                        clip.transition_in.kind.label(),
                                        clip.transition_in.duration
                                    ));
                                }
                                if clip.transition_out.is_active() {
                                    tip.push_str(&format!(
                                        "\nOut: {} ({:.2}s)",
                                        clip.transition_out.kind.label(),
                                        clip.transition_out.duration
                                    ));
                                }
                                if clip.supports_chroma_key() && clip.chroma_key.enabled {
                                    let [kr, kg, kb] = clip.chroma_key.key_color;
                                    tip.push_str(&format!(
                                        "\nChroma Key: #{kr:02X}{kg:02X}{kb:02X} (sim {:.2}, smooth {:.2})",
                                        clip.chroma_key.similarity, clip.chroma_key.smoothness
                                    ));
                                }
                                if clip.has_active_effects() {
                                    let names: Vec<&str> = clip
                                        .effects
                                        .iter()
                                        .filter(|e| e.is_active())
                                        .map(|e| e.short_label())
                                        .collect();
                                    tip.push_str(&format!("\nEffects: {}", names.join(" → ")));
                                }
                                if let ClipContent::Drawing(props) = &clip.content {
                                    if props.has_recorded_timing() {
                                        tip.push_str(&format!(
                                            "\nTimed Drawing: {} strokes @ {:.2}x",
                                            props.strokes.len(),
                                            props.playback_speed
                                        ));
                                    }
                                }
                                tip.push_str("\nRight-click for quick transitions");
                                resp.clone().on_hover_text(tip);

                                resp.context_menu(|ui| {
                                    ui.menu_button("Transition In", |ui| {
                                        for &kind in TransitionKind::ALL {
                                            let sel = clip.transition_in.kind == kind;
                                            if ui.selectable_label(sel, kind.label()).clicked() {
                                                pending_actions.push(
                                                    PendingTimelineAction::SetClipTransition {
                                                        clip_id: clip.id,
                                                        is_in: true,
                                                        kind,
                                                    },
                                                );
                                                ui.close_menu();
                                            }
                                        }
                                    });
                                    ui.menu_button("Transition Out", |ui| {
                                        for &kind in TransitionKind::ALL {
                                            let sel = clip.transition_out.kind == kind;
                                            if ui.selectable_label(sel, kind.label()).clicked() {
                                                pending_actions.push(
                                                    PendingTimelineAction::SetClipTransition {
                                                        clip_id: clip.id,
                                                        is_in: false,
                                                        kind,
                                                    },
                                                );
                                                ui.close_menu();
                                            }
                                        }
                                    });
                                    ui.separator();
                                    ui.menu_button("Video Filters & Effects", |ui| {
                                        ui.menu_button("Look Presets", |ui| {
                                            for &preset in EffectPreset::ALL {
                                                if ui
                                                    .button(preset.label())
                                                    .on_hover_text(preset.description())
                                                    .clicked()
                                                {
                                                    pending_actions.push(
                                                        PendingTimelineAction::ApplyClipPreset(
                                                            clip.id, preset,
                                                        ),
                                                    );
                                                    ui.close_menu();
                                                }
                                            }
                                        });
                                        ui.menu_button("Add Effect", |ui| {
                                            for &kind in &[
                                                VideoEffectKind::BrightnessContrast,
                                                VideoEffectKind::HueSaturation,
                                                VideoEffectKind::Grayscale,
                                                VideoEffectKind::Sepia,
                                                VideoEffectKind::GaussianBlur,
                                                VideoEffectKind::Sharpen,
                                                VideoEffectKind::BloomGlow,
                                                VideoEffectKind::Vignette,
                                                VideoEffectKind::Pixelate,
                                                VideoEffectKind::FilmGrain,
                                                VideoEffectKind::CrtScanlines,
                                                VideoEffectKind::ChromaticAberration,
                                                VideoEffectKind::VhsGlitch,
                                                VideoEffectKind::Mirror,
                                                VideoEffectKind::WaveRipple,
                                                VideoEffectKind::Fisheye,
                                            ] {
                                                if ui.button(kind.label()).clicked() {
                                                    pending_actions.push(
                                                        PendingTimelineAction::AddClipEffect(
                                                            clip.id, kind,
                                                        ),
                                                    );
                                                    ui.close_menu();
                                                }
                                            }
                                        });
                                        if !clip.effects.is_empty() {
                                            ui.separator();
                                            if ui.button("Clear All Effects").clicked() {
                                                pending_actions.push(
                                                    PendingTimelineAction::ClearClipEffects(
                                                        clip.id,
                                                    ),
                                                );
                                                ui.close_menu();
                                            }
                                        }
                                    });
                                    if clip.supports_chroma_key() {
                                        let ck_label = if clip.chroma_key.enabled {
                                            "Disable Chroma Key"
                                        } else {
                                            "Enable Chroma Key (Green Screen)"
                                        };
                                        if ui.button(ck_label).clicked() {
                                            pending_actions
                                                .push(PendingTimelineAction::ToggleChromaKey(clip.id));
                                            ui.close_menu();
                                        }
                                        ui.separator();
                                    }
                                    if ui.button("Split at Playhead (S)").clicked() {
                                        pending_actions
                                            .push(PendingTimelineAction::SplitClip(clip.id));
                                        ui.close_menu();
                                    }
                                    if matches!(clip.content, ClipContent::Video { .. })
                                        && ui.button("Insert Freeze Frame (2s)").clicked()
                                    {
                                        pending_actions.push(
                                            PendingTimelineAction::InsertFreezeFrame(clip.id),
                                        );
                                        ui.close_menu();
                                    }
                                    if matches!(clip.content, ClipContent::Video { .. })
                                        && ui.button("Detach Audio to Track").clicked()
                                    {
                                        pending_actions
                                            .push(PendingTimelineAction::DetachAudio(clip.id));
                                        ui.close_menu();
                                    }
                                    if matches!(clip.content, ClipContent::Compound(_))
                                        && ui.button("Decompose Compound Clip").clicked()
                                    {
                                        pending_actions.push(
                                            PendingTimelineAction::DecomposeCompound(clip.id),
                                        );
                                        ui.close_menu();
                                    }
                                    if ui.button("Duplicate Clip (Ctrl+D)").clicked() {
                                        pending_actions
                                            .push(PendingTimelineAction::DuplicateClip(clip.id));
                                        ui.close_menu();
                                    }
                                    if ui.button("Ripple Delete (Shift+Del)").clicked() {
                                        pending_actions
                                            .push(PendingTimelineAction::RippleDeleteClip(clip.id));
                                        ui.close_menu();
                                    }
                                    if ui.button("Delete Clip").clicked() {
                                        pending_actions
                                            .push(PendingTimelineAction::DeleteClip(clip.id));
                                        ui.close_menu();
                                    }
                                });
                            } else {
                                resp.context_menu(|ui| {
                                    if ui.button("Split at Playhead (S)").clicked() {
                                        pending_actions
                                            .push(PendingTimelineAction::SplitClip(clip.id));
                                        ui.close_menu();
                                    }
                                    if ui.button("Duplicate Clip (Ctrl+D)").clicked() {
                                        pending_actions
                                            .push(PendingTimelineAction::DuplicateClip(clip.id));
                                        ui.close_menu();
                                    }
                                    if ui.button("Ripple Delete (Shift+Del)").clicked() {
                                        pending_actions
                                            .push(PendingTimelineAction::RippleDeleteClip(clip.id));
                                        ui.close_menu();
                                    }
                                    if ui.button("Delete Clip").clicked() {
                                        pending_actions
                                            .push(PendingTimelineAction::DeleteClip(clip.id));
                                        ui.close_menu();
                                    }
                                });
                            }

                            if !effective_locked && app.timeline_tool != TimelineTool::Razor {
                                if resp.drag_started() {
                                    app.push_undo();
                                    let ptr_x = resp
                                        .interact_pointer_pos()
                                        .map(|p| p.x)
                                        .unwrap_or(clip_rect.center().x);
                                    let edge = 8.0_f32.min(clip_rect.width() * 0.25);
                                    let mut roll_partner = None;
                                    let mode = match app.timeline_tool {
                                        TimelineTool::Slip => ClipDragMode::Slip,
                                        TimelineTool::Slide => ClipDragMode::Slide,
                                        TimelineTool::Roll => {
                                            let near_left = (ptr_x - clip_rect.min.x).abs()
                                                < (ptr_x - clip_rect.max.x).abs();
                                            if let Some(tr) = app
                                                .project
                                                .tracks
                                                .iter()
                                                .find(|t| t.id == track_id)
                                            {
                                                if near_left {
                                                    roll_partner = tr
                                                        .clips
                                                        .iter()
                                                        .find(|c| {
                                                            c.id != clip.id
                                                                && (c.end_time() - clip.start_time)
                                                                    .abs()
                                                                    <= 0.08
                                                        })
                                                        .map(|c| (c.id, true));
                                                } else {
                                                    roll_partner = tr
                                                        .clips
                                                        .iter()
                                                        .find(|c| {
                                                            c.id != clip.id
                                                                && (c.start_time - clip.end_time())
                                                                    .abs()
                                                                    <= 0.08
                                                        })
                                                        .map(|c| (c.id, false));
                                                }
                                            }
                                            ClipDragMode::Roll
                                        }
                                        TimelineTool::Select | TimelineTool::Razor => {
                                            if (ptr_x - clip_rect.min.x).abs() <= edge {
                                                ClipDragMode::TrimLeft
                                            } else if (ptr_x - clip_rect.max.x).abs() <= edge {
                                                ClipDragMode::TrimRight
                                            } else {
                                                ClipDragMode::Move
                                            }
                                        }
                                    };
                                    app.timeline_drag.clip_id = Some(clip.id);
                                    app.timeline_drag.mode = Some(mode);
                                    app.timeline_drag.orig_start = clip.start_time;
                                    app.timeline_drag.orig_duration = clip.duration;
                                    app.timeline_drag.orig_source_in = clip.source_in;
                                    app.timeline_drag.last_trim_end = clip.end_time();
                                    app.timeline_drag.last_drag_dt = 0.0;
                                    app.timeline_drag.roll_partner_clip = roll_partner;
                                    app.timeline_drag.drag_origin_x = ptr_x;
                                    app.timeline_drag.multi_orig_starts.clear();
                                    if mode == ClipDragMode::Move {
                                        let mut move_set: Vec<ClipId> =
                                            if app.selected_clips.len() > 1 {
                                                app.selected_clips.iter().copied().collect()
                                            } else {
                                                vec![clip.id]
                                            };
                                        // Automatically include linked clips in synchronized move
                                        for linked_id in app.project.linked_clip_ids(clip.id) {
                                            if !move_set.contains(&linked_id) {
                                                move_set.push(linked_id);
                                            }
                                        }
                                        if move_set.len() > 1 {
                                            for sid in move_set {
                                                if let Some((_, sc)) = app.project.find_clip(sid) {
                                                    app.timeline_drag
                                                        .multi_orig_starts
                                                        .insert(sid, sc.start_time);
                                                }
                                            }
                                        }
                                    }
                                }

                                if resp.dragged() && app.timeline_drag.clip_id == Some(clip.id) {
                                    if let Some(pos) = resp.interact_pointer_pos() {
                                        let dt = (pos.x - app.timeline_drag.drag_origin_x) as f64
                                            / pps as f64;
                                        let snap_tol = 8.0 / pps as f64;
                                        match app.timeline_drag.mode {
                                            Some(ClipDragMode::Move) => {
                                                let mut new_start =
                                                    (app.timeline_drag.orig_start + dt).max(0.0);
                                                if app.snap_enabled {
                                                    new_start =
                                                        snap_time(new_start, &snap_points, snap_tol);
                                                }
                                                let applied_dt =
                                                    new_start - app.timeline_drag.orig_start;
                                                if app.timeline_drag.multi_orig_starts.len() > 1 {
                                                    let min_orig = app
                                                        .timeline_drag
                                                        .multi_orig_starts
                                                        .values()
                                                        .copied()
                                                        .fold(f64::INFINITY, f64::min);
                                                    let clamped_dt = applied_dt.max(-min_orig);
                                                    let pairs: Vec<(ClipId, f64)> = app
                                                        .timeline_drag
                                                        .multi_orig_starts
                                                        .iter()
                                                        .map(|(&id, &st)| (id, st))
                                                        .collect();
                                                    for (sid, orig_s) in pairs {
                                                        if let Some((_, sc)) =
                                                            app.project.find_clip_mut(sid)
                                                        {
                                                            sc.start_time =
                                                                (orig_s + clamped_dt).max(0.0);
                                                        }
                                                    }
                                                } else {
                                                    if let Some((_, c)) =
                                                        app.project.find_clip_mut(clip.id)
                                                    {
                                                        c.start_time = new_start;
                                                    }
                                                    for &(tid, tkind, rect) in &row_rects {
                                                        if rect.y_range().contains(pos.y)
                                                            && tid != track_id
                                                        {
                                                            let clip_is_audio = matches!(
                                                                clip.content,
                                                                ClipContent::Audio { .. }
                                                            );
                                                            let compat = (clip_is_audio
                                                                && tkind == TrackKind::Audio)
                                                                || (!clip_is_audio
                                                                    && tkind == TrackKind::Video);
                                                            if compat {
                                                                pending_actions.push(
                                                                    PendingTimelineAction::MoveClipToTrack(
                                                                        clip.id, tid,
                                                                    ),
                                                                );
                                                            }
                                                        }
                                                    }
                                                }
                                                app.mark_dirty();
                                            }
                                            Some(ClipDragMode::TrimRight) => {
                                                let mut new_end = (app.timeline_drag.orig_start
                                                    + app.timeline_drag.orig_duration
                                                    + dt)
                                                    .max(app.timeline_drag.orig_start + 0.15);
                                                if app.snap_enabled {
                                                    new_end =
                                                        snap_time(new_end, &snap_points, snap_tol);
                                                }
                                                let ripple_delta =
                                                    new_end - app.timeline_drag.last_trim_end;
                                                if let Some((_, c)) =
                                                    app.project.find_clip_mut(clip.id)
                                                {
                                                    c.duration = (new_end - c.start_time).max(0.15);
                                                }
                                                if app.ripple_edit_mode && ripple_delta.abs() > 1e-6
                                                {
                                                    app.project.ripple_shift_after(
                                                        track_id,
                                                        app.timeline_drag.last_trim_end,
                                                        ripple_delta,
                                                        clip.id,
                                                    );
                                                }
                                                app.timeline_drag.last_trim_end = new_end;
                                                app.mark_dirty();
                                            }
                                            Some(ClipDragMode::TrimLeft) => {
                                                let orig_end = app.timeline_drag.orig_start
                                                    + app.timeline_drag.orig_duration;
                                                let mut new_start =
                                                    (app.timeline_drag.orig_start + dt)
                                                        .clamp(0.0, orig_end - 0.15);
                                                if app.snap_enabled {
                                                    new_start = snap_time(
                                                        new_start,
                                                        &snap_points,
                                                        snap_tol,
                                                    );
                                                    new_start =
                                                        new_start.clamp(0.0, orig_end - 0.15);
                                                }
                                                let delta =
                                                    new_start - app.timeline_drag.orig_start;
                                                if let Some((_, c)) =
                                                    app.project.find_clip_mut(clip.id)
                                                {
                                                    c.start_time = new_start;
                                                    c.duration = (orig_end - new_start).max(0.15);
                                                    c.source_in =
                                                        (app.timeline_drag.orig_source_in + delta)
                                                            .max(0.0);
                                                }
                                                app.mark_dirty();
                                            }
                                            Some(ClipDragMode::Slip) => {
                                                let asset_dur = match &clip.content {
                                                    ClipContent::Video { asset_id, .. }
                                                    | ClipContent::Audio { asset_id, .. } => app
                                                        .project
                                                        .get_asset(*asset_id)
                                                        .map(|a| a.duration),
                                                    _ => None,
                                                };
                                                let step_dt = dt - app.timeline_drag.last_drag_dt;
                                                app.timeline_drag.last_drag_dt = dt;
                                                if app.project.slip_clip(clip.id, -step_dt, asset_dur)
                                                {
                                                    app.mark_dirty();
                                                }
                                            }
                                            Some(ClipDragMode::Slide) => {
                                                let step_dt = dt - app.timeline_drag.last_drag_dt;
                                                app.timeline_drag.last_drag_dt = dt;
                                                if app.project.slide_clip(clip.id, step_dt) {
                                                    app.mark_dirty();
                                                }
                                            }
                                            Some(ClipDragMode::Roll) => {
                                                let step_dt = dt - app.timeline_drag.last_drag_dt;
                                                app.timeline_drag.last_drag_dt = dt;
                                                if let Some((partner_id, partner_is_left)) =
                                                    app.timeline_drag.roll_partner_clip
                                                {
                                                    let (l_id, r_id) = if partner_is_left {
                                                        (partner_id, clip.id)
                                                    } else {
                                                        (clip.id, partner_id)
                                                    };
                                                    if app.project.roll_edit(l_id, r_id, step_dt) {
                                                        app.mark_dirty();
                                                    }
                                                }
                                            }
                                            None => {}
                                        }
                                    }
                                }

                                if resp.drag_stopped()
                                    && app.timeline_drag.clip_id == Some(clip.id)
                                {
                                    app.timeline_drag.clip_id = None;
                                    app.timeline_drag.mode = None;
                                    app.timeline_drag.multi_orig_starts.clear();
                                }
                            }
                        }
                    }
                }
            }

            // 2b. Optional Interactive Keyframe Editor Lane for the selected clip
            if kf_lane_h > 0.0 {
                if let Some(sel_cid) = app.selected_clip {
                    if let Some((_, sel_clip)) = app.project.find_clip(sel_cid).map(|(tid, c)| (tid, c.clone())) {
                        let kf_hdr = egui::Rect::from_min_size(
                            egui::pos2(full_rect.min.x, y_cursor),
                            egui::vec2(header_w, kf_lane_h),
                        );
                        let kf_lane = egui::Rect::from_min_size(
                            egui::pos2(tracks_origin_x, y_cursor),
                            egui::vec2(content_w, kf_lane_h),
                        );
                        painter.rect_filled(kf_hdr, 0.0, egui::Color32::from_rgb(24, 28, 38));
                        painter.rect_filled(kf_lane, 0.0, egui::Color32::from_rgb(18, 21, 30));
                        painter.line_segment(
                            [egui::pos2(full_rect.min.x, y_cursor), egui::pos2(full_rect.max.x, y_cursor)],
                            egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(65, 80, 110)),
                        );
                        painter.text(
                            kf_hdr.min + egui::vec2(8.0, 6.0),
                            egui::Align2::LEFT_TOP,
                            "Keyframes (Drag/R-Click)",
                            egui::FontId::proportional(10.5),
                            egui::Color32::from_rgb(255, 220, 110),
                        );
                        painter.text(
                            kf_hdr.min + egui::vec2(8.0, 24.0),
                            egui::Align2::LEFT_TOP,
                            "●Motion  ●FX Mix  ●Audio",
                            egui::FontId::proportional(9.5),
                            egui::Color32::from_gray(165),
                        );

                        // Highlight selected clip's active span inside keyframe lane
                        let span_x0 = tracks_origin_x + (sel_clip.start_time as f32) * pps;
                        let span_w = ((sel_clip.duration as f32) * pps).max(12.0);
                        painter.rect_filled(
                            egui::Rect::from_min_size(egui::pos2(span_x0, y_cursor + 2.0), egui::vec2(span_w, kf_lane_h - 4.0)),
                            3.0,
                            egui::Color32::from_rgba_unmultiplied(70, 90, 130, 35),
                        );

                        // Collect all keyframe diamonds: (kind, index, time_offset, easing, row_y, color, label)
                        let mut diamonds: Vec<(KeyframeLaneKind, usize, f64, Easing, f32, egui::Color32, String)> = Vec::new();
                        for (i, kf) in sel_clip.keyframes.iter().enumerate() {
                            diamonds.push((
                                KeyframeLaneKind::Motion,
                                i,
                                kf.time_offset,
                                kf.easing,
                                y_cursor + 12.0,
                                egui::Color32::from_rgb(255, 215, 75),
                                format!("Motion KF #{} ({:.2}s)", i + 1, kf.time_offset),
                            ));
                        }
                        for (ei, eff) in sel_clip.effects.iter().enumerate() {
                            for (ki, kf) in eff.mix_keyframes.iter().enumerate() {
                                diamonds.push((
                                    KeyframeLaneKind::EffectMix(ei),
                                    ki,
                                    kf.time_offset,
                                    kf.easing,
                                    y_cursor + 25.0,
                                    egui::Color32::from_rgb(95, 225, 255),
                                    format!("{} Mix {:.0}% ({:.2}s)", eff.short_label(), kf.mix * 100.0, kf.time_offset),
                                ));
                            }
                        }
                        if let ClipContent::Audio { audio, .. } | ClipContent::Video { audio, .. } = &sel_clip.content {
                            for (i, kf) in audio.keyframes.iter().enumerate() {
                                diamonds.push((
                                    KeyframeLaneKind::AudioVol,
                                    i,
                                    kf.time_offset,
                                    kf.easing,
                                    y_cursor + 38.0,
                                    egui::Color32::from_rgb(100, 235, 145),
                                    format!("Audio Vol {:.0}% ({:.2}s)", kf.volume * 100.0, kf.time_offset),
                                ));
                            }
                        }
                        for (i, skf) in sel_clip.speed_keyframes.iter().enumerate() {
                            diamonds.push((
                                KeyframeLaneKind::Speed,
                                i,
                                skf.time_offset,
                                skf.easing,
                                y_cursor + 46.0,
                                egui::Color32::from_rgb(255, 130, 195),
                                format!("Speed Ramp {:.2}x ({:.2}s)", skf.speed, skf.time_offset),
                            ));
                        }

                        for (kind, kf_idx, t_off, easing, dy, col, tip) in diamonds {
                            let abs_t = sel_clip.start_time + t_off;
                            let kx = tracks_origin_x + (abs_t as f32) * pps;
                            let d = 5.0_f32;
                            let pts = vec![
                                egui::pos2(kx, dy - d),
                                egui::pos2(kx + d, dy),
                                egui::pos2(kx, dy + d),
                                egui::pos2(kx - d, dy),
                            ];
                            painter.add(egui::Shape::convex_polygon(
                                pts,
                                col,
                                egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(20, 22, 28)),
                            ));
                            let krect = egui::Rect::from_center_size(egui::pos2(kx, dy), egui::vec2(12.0, 12.0));
                            let kresp = ui.interact(
                                krect,
                                ui.id().with(("kf_diamond", sel_cid, kind_id(kind), kf_idx)),
                                egui::Sense::click_and_drag(),
                            );
                            kresp.clone().on_hover_text(format!("{tip} [{}]", easing.label()));
                            if kresp.clicked() {
                                app.seek(abs_t);
                            }
                            if kresp.drag_started() {
                                app.push_undo();
                                app.timeline_drag.keyframe_drag = Some(KeyframeDragState {
                                    clip_id: sel_cid,
                                    kind,
                                    kf_index: kf_idx,
                                    drag_origin_x: kresp.interact_pointer_pos().map(|p| p.x).unwrap_or(kx),
                                    orig_time_offset: t_off,
                                });
                            }
                            if kresp.dragged() {
                                if let (Some(kd), Some(pos)) = (app.timeline_drag.keyframe_drag, kresp.interact_pointer_pos()) {
                                    if kd.clip_id == sel_cid && kd.kind == kind && kd.kf_index == kf_idx {
                                        let dt = (pos.x - kd.drag_origin_x) as f64 / pps as f64;
                                        let new_off = (kd.orig_time_offset + dt).clamp(0.0, sel_clip.duration);
                                        if let Some((_, c)) = app.project.find_clip_mut(sel_cid) {
                                            match kind {
                                                KeyframeLaneKind::Motion => {
                                                    if let Some(k) = c.keyframes.get_mut(kf_idx) {
                                                        k.time_offset = new_off;
                                                    }
                                                }
                                                KeyframeLaneKind::EffectMix(ei) => {
                                                    if let Some(eff) = c.effects.get_mut(ei) {
                                                        if let Some(k) = eff.mix_keyframes.get_mut(kf_idx) {
                                                            k.time_offset = new_off;
                                                        }
                                                    }
                                                }
                                                KeyframeLaneKind::AudioVol => {
                                                    if let ClipContent::Audio { audio, .. } | ClipContent::Video { audio, .. } = &mut c.content {
                                                        if let Some(k) = audio.keyframes.get_mut(kf_idx) {
                                                            k.time_offset = new_off;
                                                        }
                                                    }
                                                }
                                                KeyframeLaneKind::Speed => {
                                                    if let Some(k) = c.speed_keyframes.get_mut(kf_idx) {
                                                        k.time_offset = new_off;
                                                    }
                                                }
                                            }
                                            app.mark_dirty();
                                        }
                                    }
                                }
                            }
                            if kresp.drag_stopped() {
                                if let Some(kd) = app.timeline_drag.keyframe_drag.take() {
                                    if let Some((_, c)) = app.project.find_clip_mut(kd.clip_id) {
                                        match kd.kind {
                                            KeyframeLaneKind::Motion => c.keyframes.sort_by(|a, b| a.time_offset.partial_cmp(&b.time_offset).unwrap_or(std::cmp::Ordering::Equal)),
                                            KeyframeLaneKind::EffectMix(ei) => {
                                                if let Some(eff) = c.effects.get_mut(ei) {
                                                    eff.mix_keyframes.sort_by(|a, b| a.time_offset.partial_cmp(&b.time_offset).unwrap_or(std::cmp::Ordering::Equal));
                                                }
                                            }
                                            KeyframeLaneKind::AudioVol => {
                                                if let ClipContent::Audio { audio, .. } | ClipContent::Video { audio, .. } = &mut c.content {
                                                    audio.keyframes.sort_by(|a, b| a.time_offset.partial_cmp(&b.time_offset).unwrap_or(std::cmp::Ordering::Equal));
                                                }
                                            }
                                            KeyframeLaneKind::Speed => {
                                                c.speed_keyframes.sort_by(|a, b| a.time_offset.partial_cmp(&b.time_offset).unwrap_or(std::cmp::Ordering::Equal));
                                            }
                                        }
                                    }
                                }
                            }
                            kresp.context_menu(|ui| {
                                ui.label(egui::RichText::new(&tip).small().strong());
                                for &e in Easing::ALL {
                                    if ui.selectable_label(easing == e, e.label()).clicked() {
                                        app.push_undo();
                                        if let Some((_, c)) = app.project.find_clip_mut(sel_cid) {
                                            match kind {
                                                KeyframeLaneKind::Motion => {
                                                    if let Some(k) = c.keyframes.get_mut(kf_idx) { k.easing = e; }
                                                }
                                                KeyframeLaneKind::EffectMix(ei) => {
                                                    if let Some(eff) = c.effects.get_mut(ei) {
                                                        if let Some(k) = eff.mix_keyframes.get_mut(kf_idx) { k.easing = e; }
                                                    }
                                                }
                                                KeyframeLaneKind::AudioVol => {
                                                    if let ClipContent::Audio { audio, .. } | ClipContent::Video { audio, .. } = &mut c.content {
                                                        if let Some(k) = audio.keyframes.get_mut(kf_idx) { k.easing = e; }
                                                    }
                                                }
                                                KeyframeLaneKind::Speed => {
                                                    if let Some(k) = c.speed_keyframes.get_mut(kf_idx) { k.easing = e; }
                                                }
                                            }
                                            app.mark_dirty();
                                        }
                                        ui.close_menu();
                                    }
                                }
                                ui.separator();
                                if ui.button("Delete Keyframe").clicked() {
                                    app.push_undo();
                                    if let Some((_, c)) = app.project.find_clip_mut(sel_cid) {
                                        match kind {
                                            KeyframeLaneKind::Motion => {
                                                if kf_idx < c.keyframes.len() { c.keyframes.remove(kf_idx); }
                                            }
                                            KeyframeLaneKind::EffectMix(ei) => {
                                                if let Some(eff) = c.effects.get_mut(ei) {
                                                    if kf_idx < eff.mix_keyframes.len() { eff.mix_keyframes.remove(kf_idx); }
                                                }
                                            }
                                            KeyframeLaneKind::AudioVol => {
                                                if let ClipContent::Audio { audio, .. } | ClipContent::Video { audio, .. } = &mut c.content {
                                                    if kf_idx < audio.keyframes.len() { audio.keyframes.remove(kf_idx); }
                                                }
                                            }
                                            KeyframeLaneKind::Speed => {
                                                if kf_idx < c.speed_keyframes.len() { c.speed_keyframes.remove(kf_idx); }
                                            }
                                        }
                                        app.mark_dirty();
                                    }
                                    ui.close_menu();
                                }
                            });
                        }
                    }
                }
            }

            // Draw active marquee selection box
            if let (Some(a), Some(b)) = (
                app.timeline_drag.marquee_origin,
                app.timeline_drag.marquee_current,
            ) {
                let mrect = egui::Rect::from_two_pos(a, b);
                painter.rect_filled(
                    mrect,
                    0.0,
                    egui::Color32::from_rgba_unmultiplied(100, 180, 255, 45),
                );
                painter.rect_stroke(
                    mrect,
                    0.0,
                    egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(120, 200, 255)),
                    egui::StrokeKind::Inside,
                );
            }

            // 3. Red Playhead Vertical Line
            let ph_x = tracks_origin_x + (app.playhead as f32) * pps;
            painter.line_segment(
                [
                    egui::pos2(ph_x, full_rect.min.y),
                    egui::pos2(ph_x, full_rect.max.y),
                ],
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

    // Apply deferred timeline actions cleanly
    for action in pending_actions {
        match action {
            PendingTimelineAction::MoveClipToTrack(cid, target_tid) => {
                app.project.move_clip_to_track(cid, target_tid);
                app.dirty_preview = true;
            }
            PendingTimelineAction::DeleteTrack(tid) => {
                app.push_undo();
                app.project.tracks.retain(|t| t.id != tid);
                app.dirty_preview = true;
            }
            PendingTimelineAction::AddTrackToGroup(gid, kind) => {
                app.push_undo();
                let prefix = if kind == TrackKind::Video {
                    "Video"
                } else {
                    "Audio"
                };
                let count = app
                    .project
                    .tracks
                    .iter()
                    .filter(|t| t.kind == kind)
                    .count()
                    + 1;
                app.project
                    .add_track_to_scene_group(format!("{prefix} {count}"), kind, Some(gid));
                if let Some(g) = app.project.get_scene_group_mut(gid) {
                    g.collapsed = false;
                }
            }
            PendingTimelineAction::AssignTrackToGroup(tid, gid) => {
                app.push_undo();
                app.project.assign_track_to_scene_group(tid, gid);
                app.dirty_preview = true;
            }
            PendingTimelineAction::CreateGroupForTrack(tid) => {
                app.push_undo();
                let num = app.project.scene_groups.len() + 1;
                let gid = app.project.add_scene_group(format!("Scene {num}"), None);
                app.project.assign_track_to_scene_group(tid, Some(gid));
                app.selected_scene_group = Some(gid);
                app.selected_clip = None;
            }
            PendingTimelineAction::UngroupScene(gid) => {
                app.push_undo();
                app.project.ungroup_scene_group(gid);
                if app.selected_scene_group == Some(gid) {
                    app.selected_scene_group = None;
                }
                app.dirty_preview = true;
            }
            PendingTimelineAction::ToggleGroupCollapsed(gid) => {
                app.project.toggle_scene_group_collapsed(gid);
            }
            PendingTimelineAction::SetClipTransition {
                clip_id,
                is_in,
                kind,
            } => {
                app.push_undo();
                let default_dur = app.default_transition_duration;
                if let Some((_, c)) = app.project.find_clip_mut(clip_id) {
                    let target = if is_in {
                        &mut c.transition_in
                    } else {
                        &mut c.transition_out
                    };
                    if kind == TransitionKind::None {
                        *target = ClipTransition::default();
                    } else {
                        target.kind = kind;
                        if target.duration < 0.05 {
                            target.duration = default_dur;
                        }
                    }
                }
                app.dirty_preview = true;
            }
            PendingTimelineAction::ToggleChromaKey(cid) => {
                app.push_undo();
                if let Some((_, c)) = app.project.find_clip_mut(cid) {
                    if c.supports_chroma_key() {
                        c.chroma_key.enabled = !c.chroma_key.enabled;
                    }
                }
                app.dirty_preview = true;
            }
            PendingTimelineAction::AddClipEffect(cid, kind) => {
                app.add_effect_to_clip(cid, kind);
            }
            PendingTimelineAction::ApplyClipPreset(cid, preset) => {
                app.apply_effect_preset_to_clip(cid, preset);
            }
            PendingTimelineAction::ClearClipEffects(cid) => {
                app.clear_clip_effects(cid);
            }
            PendingTimelineAction::SplitClip(cid) => {
                app.push_undo();
                if let Some(new_id) = app.project.split_clip(cid, app.playhead) {
                    app.select_single_clip(new_id);
                    app.mark_dirty();
                }
            }
            PendingTimelineAction::DeleteClip(cid) => {
                app.push_undo();
                app.project.delete_clip(cid);
                app.selected_clips.remove(&cid);
                if app.selected_clip == Some(cid) {
                    app.selected_clip = app.selected_clips.iter().next().copied();
                }
                app.mark_dirty();
            }
            PendingTimelineAction::RippleDeleteClip(cid) => {
                app.push_undo();
                app.project.ripple_delete_clip(cid);
                app.selected_clips.remove(&cid);
                if app.selected_clip == Some(cid) {
                    app.selected_clip = app.selected_clips.iter().next().copied();
                }
                app.mark_dirty();
                app.status_toast = "Ripple-deleted clip.".into();
            }
            PendingTimelineAction::DuplicateClip(cid) => {
                app.select_single_clip(cid);
                app.duplicate_selected_clips();
            }
            PendingTimelineAction::InsertFreezeFrame(cid) => {
                app.insert_freeze_frame_for_clip(cid, 2.0);
            }
            PendingTimelineAction::DetachAudio(cid) => {
                app.detach_audio_selected(cid);
            }
            PendingTimelineAction::DecomposeCompound(cid) => {
                app.decompose_selected_compound(cid);
            }
            PendingTimelineAction::SelectTrack(tid) => {
                app.select_track(tid);
            }
            PendingTimelineAction::CloseTrackGaps(tid) => {
                app.push_undo();
                let n = app.project.close_gaps_on_track(tid);
                app.mark_dirty();
                app.status_toast = format!("Closed gaps on track ({n} clip(s) shifted).");
            }
            PendingTimelineAction::RazorCut(cid, cut_t) => {
                app.push_undo();
                if let Some(new_id) = app.project.split_clip(cid, cut_t) {
                    app.select_single_clip(new_id);
                    app.mark_dirty();
                    app.status_toast = format!("Razor cut clip at {:.2}s.", cut_t);
                }
            }
            PendingTimelineAction::DeleteMarker(mid) => {
                app.push_undo();
                app.project.remove_marker(mid);
                app.status_toast = "Removed timeline marker.".into();
            }
        }
    }
}

fn kind_id(kind: KeyframeLaneKind) -> u64 {
    match kind {
        KeyframeLaneKind::Motion => 0,
        KeyframeLaneKind::AudioVol => 1,
        KeyframeLaneKind::Speed => 2,
        KeyframeLaneKind::EffectMix(i) => 100 + i as u64,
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
        ClipContent::Adjustment => [196, 86, 152],
        ClipContent::Compound(_) => [42, 156, 198],
        ClipContent::Generator(_) => [92, 116, 214],
        ClipContent::Multicam(_) => [206, 110, 56],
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
