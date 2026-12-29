use crate::audio::{
    analyze_audio_loudness, capture_noise_profile, compute_normalize_gain, detect_audio_beats,
    generate_auto_ducking_keyframes, trim_silence_from_clip,
};
use crate::compositor::{
    analyze_video_stabilization, apply_auto_reframe_to_clip, apply_tracked_path_to_clip,
    track_point_in_video, MotionTrackConfig, ReframeConfig,
};
use crate::effects::eval_five_point_curve;
use crate::media::detect_scene_cuts;
#[cfg(not(target_arch = "wasm32"))]
use crate::model::parse_cube_lut;
use crate::model::{
    eval_cubic_bezier, BlendMode, ChromaKeyFilter, ClipContent, ClipId, ClipMask, ClipTransition,
    DrawingTool, Easing, EffectPreset, GeneratorKind, GeneratorShapeKind, LutPreset, MaskShape,
    MirrorMode, ReframeTargetAspect, SceneGroupId, TextAlign, TextAnimationKind, TrackId,
    TrackKind, TrackMatteKind, TransitionKind, VideoEffect, VideoEffectKind, VideoEffectParams,
    VisualizerStyle, SCENE_GROUP_PALETTE,
};
use crate::ui::theme;
use crate::ui::{CanvasMode, EditorApp, InspectorTab};
use eframe::egui;

const TRANSITION_EASINGS: &[Easing] = &[
    Easing::Linear,
    Easing::EaseIn,
    Easing::EaseOut,
    Easing::EaseInOut,
];

pub fn show_inspector(app: &mut EditorApp, ui: &mut egui::Ui) {
    ui.heading("Inspector");
    ui.separator();

    let Some(clip_id) = app.selected_clip else {
        if let Some(track_id) = app.selected_track {
            show_track_inspector(app, ui, track_id);
            return;
        }
        if let Some(group_id) = app.selected_scene_group {
            show_scene_group_inspector(app, ui, group_id);
            return;
        }
        ui.add_space(10.0);
        ui.label(
            egui::RichText::new(
                "Select any clip or scene group on the timeline to edit its properties, transitions, motion keyframes, mouse tracking, text style, drawing overlays, or audio mix.",
            )
            .weak(),
        );
        ui.add_space(12.0);
        ui.separator();
        ui.label(egui::RichText::new("Project Settings").strong());
        ui.horizontal(|ui| {
            ui.label("Project Name:");
            ui.text_edit_singleline(&mut app.project.name);
        });
        ui.horizontal(|ui| {
            ui.label("FPS:");
            ui.add(egui::DragValue::new(&mut app.project.fps).range(10.0..=120.0));
        });
        ui.horizontal(|ui| {
            ui.label("Background:");
            if ui
                .color_edit_button_srgba_unmultiplied(&mut app.project.background_color)
                .changed()
            {
                app.dirty_preview = true;
            }
        });
        return;
    };

    let Some((_, clip_snapshot)) = app.project.find_clip(clip_id) else {
        app.selected_clip = None;
        return;
    };
    let mut clip = clip_snapshot.clone();
    let mut changed = false;
    let mut delete_requested = false;
    let mut split_requested = false;
    let mut freeze_frame_requested = false;
    let mut detach_audio_requested = false;
    let mut decompose_compound_requested = false;
    let mut auto_duck_track_req: Option<TrackId> = None;
    let mut detect_beats_requested = false;
    let mut trim_silence_requested = false;
    let mut run_motion_track_requested = false;
    let mut bake_track_target_req: Option<ClipId> = None;
    let mut detect_cuts_markers_req = false;
    let mut auto_split_cuts_req = false;
    let mut auto_sync_multicam_req = false;
    let mut run_stabilize_req = false;
    let mut run_auto_reframe_clip_req: Option<ReframeTargetAspect> = None;
    let mut start_mouse_track_requested = false;
    let mut stop_mouse_track_requested = false;
    let mut start_draw_record_requested = false;
    let mut stop_draw_record_requested = false;
    let mut record_draw_undo_requested = false;
    let mut record_draw_clear_requested = false;
    let mut toggle_chroma_picker = false;
    let mut add_effect_req: Option<VideoEffectKind> = None;
    let mut apply_preset_req: Option<EffectPreset> = None;
    let mut clear_effects_req = false;
    let mut seek_to_time: Option<f64> = None;

    let playhead = app.playhead;
    let font_names = app.fonts.font_names().to_vec();

    let is_visual_clip = clip.is_visual();
    let has_audio_clip = matches!(
        clip.content,
        ClipContent::Audio { .. } | ClipContent::Video { .. }
    );
    // Keep active tab valid for the selected clip type
    if !is_visual_clip && has_audio_clip {
        app.inspector_tab = InspectorTab::Audio;
    } else if !has_audio_clip && app.inspector_tab == InspectorTab::Audio {
        app.inspector_tab = InspectorTab::Basic;
    }

    // Compact Clip Header (Name + Action Bar) pinned above scroll area
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 5.0;
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if theme::danger_button(ui, "Del", true)
                .on_hover_text("Delete Clip")
                .clicked()
            {
                delete_requested = true;
            }
            let has_more = matches!(
                clip.content,
                ClipContent::Video { .. } | ClipContent::Compound(_)
            );
            if has_more {
                ui.menu_button("...", |ui| {
                    if matches!(clip.content, ClipContent::Video { .. }) {
                        if ui.button("Insert Freeze Frame (2s)").clicked() {
                            freeze_frame_requested = true;
                            ui.close_menu();
                        }
                        if ui.button("Detach Audio to Track").clicked() {
                            detach_audio_requested = true;
                            ui.close_menu();
                        }
                    }
                    if matches!(clip.content, ClipContent::Compound(_))
                        && ui.button("Decompose Compound Clip").clicked()
                    {
                        decompose_compound_requested = true;
                        ui.close_menu();
                    }
                });
            }
            if ui
                .small_button("Split")
                .on_hover_text("Split at Playhead (S)")
                .clicked()
            {
                split_requested = true;
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                if ui
                    .add(
                        egui::TextEdit::singleline(&mut clip.name)
                            .desired_width(f32::INFINITY),
                    )
                    .changed()
                {
                    changed = true;
                }
            });
        });
    });

    ui.add_space(4.0);

    // Focused Inspector Tab Bar (eliminates endless vertical scrolling!)
    if is_visual_clip {
        let fx_cnt = clip.active_effect_count() + usize::from(clip.chroma_key.enabled);
        let fx_label = if fx_cnt > 0 {
            format!("FX ({fx_cnt})")
        } else {
            "FX".to_string()
        };
        if has_audio_clip {
            theme::segmented_tabs(
                ui,
                &mut app.inspector_tab,
                &[
                    (InspectorTab::Basic, "Basic"),
                    (InspectorTab::Effects, &fx_label),
                    (InspectorTab::Motion, "Motion"),
                    (InspectorTab::Audio, "Audio"),
                ],
            );
        } else {
            theme::segmented_tabs(
                ui,
                &mut app.inspector_tab,
                &[
                    (InspectorTab::Basic, "Basic"),
                    (InspectorTab::Effects, &fx_label),
                    (InspectorTab::Motion, "Motion"),
                ],
            );
        }
        ui.add_space(6.0);
    }

    let active_tab = app.inspector_tab;
    let show_basic = active_tab == InspectorTab::Basic || !is_visual_clip;
    let show_fx = active_tab == InspectorTab::Effects && is_visual_clip;
    let show_motion = active_tab == InspectorTab::Motion && is_visual_clip;
    let show_audio = active_tab == InspectorTab::Audio && has_audio_clip;

    egui::ScrollArea::vertical()
        .id_salt("inspector_scroll")
        .show(ui, |ui| {
            // Compact Timing strip (visible in Basic tab & Audio-only clips)
            if show_basic {
                theme::card_frame(None).show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        ui.label(egui::RichText::new("Start").small().color(theme::TEXT_MUTED));
                        if ui
                            .add(
                                egui::DragValue::new(&mut clip.start_time)
                                    .speed(0.05)
                                    .range(0.0..=3600.0)
                                    .suffix("s"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.label(egui::RichText::new("Dur").small().color(theme::TEXT_MUTED));
                        if ui
                            .add(
                                egui::DragValue::new(&mut clip.duration)
                                    .speed(0.05)
                                    .range(0.1..=3600.0)
                                    .suffix("s"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.label(egui::RichText::new("In").small().color(theme::TEXT_MUTED));
                        if ui
                            .add(
                                egui::DragValue::new(&mut clip.source_in)
                                    .speed(0.05)
                                    .range(0.0..=3600.0)
                                    .suffix("s"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                    });
                });
                ui.add_space(4.0);
            }

            // Speed, Reverse & Freeze Frame controls (Video & Audio clips)
            if show_basic && clip.supports_speed_control() {
                ui.separator();
                egui::CollapsingHeader::new(
                    egui::RichText::new("Speed, Reverse & Freeze")
                        .strong()
                        .color(egui::Color32::from_rgb(135, 225, 255)),
                )
                .default_open(
                    (clip.playback_rate - 1.0).abs() > 0.01
                        || clip.reverse
                        || clip.freeze_frame.is_some(),
                )
                .show(ui, |ui| {
                    if let Some(frozen_t) = clip.freeze_frame {
                        ui.horizontal(|ui| {
                            ui.colored_label(
                                egui::Color32::from_rgb(125, 225, 255),
                                format!("Frozen at source {:.2}s", frozen_t),
                            );
                            if ui.small_button("Unfreeze").clicked() {
                                clip.freeze_frame = None;
                                changed = true;
                            }
                        });
                    } else {
                        ui.horizontal(|ui| {
                            ui.label("Speed:");
                            if ui
                                .add(
                                    egui::Slider::new(&mut clip.playback_rate, 0.1..=8.0)
                                        .logarithmic(true)
                                        .suffix("x")
                                        .fixed_decimals(2),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                        });
                        ui.horizontal(|ui| {
                            for (lbl, spd) in [
                                ("0.25x", 0.25),
                                ("0.5x", 0.5),
                                ("1x", 1.0),
                                ("2x", 2.0),
                                ("4x", 4.0),
                            ] {
                                if ui.small_button(lbl).clicked() {
                                    clip.playback_rate = spd;
                                    changed = true;
                                }
                            }
                        });
                        if ui.checkbox(&mut clip.reverse, "Reverse Playback").changed() {
                            changed = true;
                        }
                        if matches!(clip.content, ClipContent::Video { .. })
                            && ui
                                .checkbox(&mut clip.frame_blending, "Frame Blending (Slow-Mo)")
                                .on_hover_text("Linearly blends adjacent video frames for smoother slow-motion and speed ramps")
                                .changed()
                        {
                            changed = true;
                        }

                        // Speed Ramp Keyframes (Time Remapping)
                        ui.add_space(4.0);
                        let local_t = (playhead - clip.start_time).clamp(0.0, clip.duration);
                        let cur_spd = clip.evaluate_speed_at(local_t);
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .small_button("+ Speed Ramp KF")
                                .on_hover_text("Keyframe playback speed at the current playhead")
                                .clicked()
                            {
                                clip.upsert_speed_keyframe(local_t, cur_spd, app.default_easing);
                                changed = true;
                            }
                            if ui
                                .small_button("Slow-Mo Dip")
                                .on_hover_text("Preset: 1.0x -> 0.35x -> 1.0x smooth speed ramp")
                                .clicked()
                            {
                                let d = clip.duration.max(0.5);
                                clip.speed_keyframes.clear();
                                clip.upsert_speed_keyframe(0.0, 1.0, Easing::EaseInOut);
                                clip.upsert_speed_keyframe(d * 0.25, 1.0, Easing::EaseInOut);
                                clip.upsert_speed_keyframe(d * 0.50, 0.35, Easing::EaseInOut);
                                clip.upsert_speed_keyframe(d * 0.75, 1.0, Easing::EaseInOut);
                                clip.frame_blending = true;
                                changed = true;
                            }
                            if ui
                                .small_button("Fast -> Slow")
                                .on_hover_text("Preset: 2.5x -> 0.5x smooth deceleration")
                                .clicked()
                            {
                                let d = clip.duration.max(0.5);
                                clip.speed_keyframes.clear();
                                clip.upsert_speed_keyframe(0.0, 2.5, Easing::EaseOut);
                                clip.upsert_speed_keyframe(d * 0.65, 0.5, Easing::EaseInOut);
                                clip.frame_blending = true;
                                changed = true;
                            }
                            if !clip.speed_keyframes.is_empty() && ui.small_button("Clear Ramp").clicked() {
                                clip.speed_keyframes.clear();
                                changed = true;
                            }
                        });
                        if !clip.speed_keyframes.is_empty() {
                            ui.label(
                                egui::RichText::new(format!(
                                    "Speed Ramp active ({} KF, now {:.2}x)",
                                    clip.speed_keyframes.len(),
                                    cur_spd
                                ))
                                .small()
                                .color(egui::Color32::from_rgb(130, 230, 255)),
                            );
                            let mut rm_skf = None;
                            for (si, skf) in clip.speed_keyframes.iter_mut().enumerate() {
                                ui.horizontal(|ui| {
                                    if ui
                                        .small_button(format!("{:.2}s", skf.time_offset))
                                        .clicked()
                                    {
                                        seek_to_time = Some(clip.start_time + skf.time_offset);
                                    }
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut skf.speed)
                                                .speed(0.05)
                                                .range(0.1..=8.0)
                                                .suffix("x"),
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                    if ui.small_button("x").clicked() {
                                        rm_skf = Some(si);
                                    }
                                });
                            }
                            if let Some(si) = rm_skf {
                                clip.speed_keyframes.remove(si);
                                changed = true;
                            }
                        }
                    }
                });
            }

            // Blend Mode, Crop & Feathered Shape Mask (FX tab)
            if show_fx && clip.is_visual() {
                ui.separator();
                egui::CollapsingHeader::new(
                    egui::RichText::new("Blend Mode, Crop & Mask")
                        .strong()
                        .color(egui::Color32::from_rgb(190, 175, 255)),
                )
                .default_open(
                    clip.blend_mode != BlendMode::Normal
                        || clip.crop.is_active()
                        || clip.mask.is_active(),
                )
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label("Blend Mode:");
                        egui::ComboBox::from_id_salt("clip_blend_mode")
                            .selected_text(clip.blend_mode.label())
                            .width(155.0)
                            .show_ui(ui, |ui| {
                                for &m in BlendMode::ALL {
                                    if ui
                                        .selectable_value(&mut clip.blend_mode, m, m.label())
                                        .clicked()
                                    {
                                        changed = true;
                                    }
                                }
                            });
                    });

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Edge Crop").small().strong());
                        if clip.crop.is_active() && ui.small_button("Reset").clicked() {
                            clip.crop.reset();
                            changed = true;
                        }
                    });
                    for (lbl, val) in [
                        ("Left", &mut clip.crop.left),
                        ("Right", &mut clip.crop.right),
                        ("Top", &mut clip.crop.top),
                        ("Bottom", &mut clip.crop.bottom),
                    ] {
                        let mut pct = *val * 100.0;
                        if ui
                            .add(
                                egui::Slider::new(&mut pct, 0.0..=49.0)
                                    .text(lbl)
                                    .suffix("%")
                                    .fixed_decimals(0),
                            )
                            .changed()
                        {
                            *val = pct / 100.0;
                            changed = true;
                        }
                    }

                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Shape Mask:").small().strong());
                        egui::ComboBox::from_id_salt("clip_mask_shape")
                            .selected_text(clip.mask.shape.label())
                            .width(135.0)
                            .show_ui(ui, |ui| {
                                for &sh in MaskShape::ALL {
                                    if ui
                                        .selectable_value(&mut clip.mask.shape, sh, sh.label())
                                        .clicked()
                                    {
                                        if sh == MaskShape::Polygon {
                                            clip.mask.ensure_polygon_points();
                                        }
                                        changed = true;
                                    }
                                }
                            });
                    });
                    if clip.mask.is_active() {
                        if clip.mask.shape == MaskShape::Polygon {
                            ui.label(
                                egui::RichText::new("Drag pink vertices directly on the preview canvas.")
                                    .small()
                                    .weak(),
                            );
                            ui.horizontal_wrapped(|ui| {
                                if ui.small_button("+ Add Vertex").clicked() {
                                    clip.mask.ensure_polygon_points();
                                    let n = clip.mask.points.len();
                                    let a = clip.mask.points[n - 1];
                                    let b = clip.mask.points[0];
                                    clip.mask.points.push([(a[0] + b[0]) * 0.5, (a[1] + b[1]) * 0.5]);
                                    changed = true;
                                }
                                if clip.mask.points.len() > 3 && ui.small_button("- Vertex").clicked() {
                                    clip.mask.points.pop();
                                    changed = true;
                                }
                                if ui.small_button("Reset Quad").clicked() {
                                    clip.mask.points = ClipMask::default_polygon_points();
                                    changed = true;
                                }
                            });
                        } else {
                            if ui
                                .add(egui::Slider::new(&mut clip.mask.center_x, 0.0..=1.0).text("Center X"))
                                .changed()
                            {
                                changed = true;
                            }
                            if ui
                                .add(egui::Slider::new(&mut clip.mask.center_y, 0.0..=1.0).text("Center Y"))
                                .changed()
                            {
                                changed = true;
                            }
                            if ui
                                .add(egui::Slider::new(&mut clip.mask.width, 0.05..=1.5).text("Width"))
                                .changed()
                            {
                                changed = true;
                            }
                            if ui
                                .add(egui::Slider::new(&mut clip.mask.height, 0.05..=1.5).text("Height"))
                                .changed()
                            {
                                changed = true;
                            }
                        }
                        if ui
                            .add(egui::Slider::new(&mut clip.mask.feather, 0.0..=0.4).text("Feather"))
                            .changed()
                        {
                            changed = true;
                        }
                        if ui.checkbox(&mut clip.mask.invert, "Invert Mask").changed() {
                            changed = true;
                        }
                        // Animated Rotoscoping Mask Keyframes
                        let mask_local_t = (playhead - clip.start_time).clamp(0.0, clip.duration);
                        ui.horizontal_wrapped(|ui| {
                            if ui.small_button("+ Mask KF").clicked() {
                                clip.mask.upsert_keyframe(mask_local_t);
                                changed = true;
                            }
                            if !clip.mask.keyframes.is_empty() {
                                if ui.small_button("Del Mask KF").clicked() {
                                    clip.mask.remove_keyframe_near(mask_local_t, 0.15);
                                    changed = true;
                                }
                                if ui.small_button("Clear KF").clicked() {
                                    clip.mask.keyframes.clear();
                                    changed = true;
                                }
                                ui.label(
                                    egui::RichText::new(format!("{} KF", clip.mask.keyframes.len()))
                                        .small()
                                        .color(egui::Color32::from_rgb(245, 145, 255)),
                                );
                            }
                        });
                    }
                });
            }

            // 2D Point Motion Tracker & Scene-Cut Detection (Motion tab)
            if show_motion && matches!(clip.content, ClipContent::Video { .. }) {
                ui.separator();
                egui::CollapsingHeader::new(
                    egui::RichText::new("2D Motion Tracker & Scene Cuts")
                        .strong()
                        .color(egui::Color32::from_rgb(100, 235, 165)),
                )
                .default_open(app.motion_track_pick_mode || !app.last_tracked_path.is_empty())
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .selectable_label(app.motion_track_pick_mode, "Pick Track Target")
                            .on_hover_text("Click or drag the green target box on the preview canvas")
                            .clicked()
                        {
                            app.motion_track_pick_mode = !app.motion_track_pick_mode;
                        }
                        if ui
                            .small_button("Run 2D Track")
                            .on_hover_text("Track target point across video frames using SAD block matching")
                            .clicked()
                        {
                            run_motion_track_requested = true;
                        }
                    });
                    ui.label(
                        egui::RichText::new(format!(
                            "Target: ({:.2}, {:.2})  |  Tracked: {} pts",
                            app.motion_track_point[0],
                            app.motion_track_point[1],
                            app.last_tracked_path.len()
                        ))
                        .small()
                        .weak(),
                    );
                    if !app.last_tracked_path.is_empty() {
                        ui.label(egui::RichText::new("Pin Tracked Path to Overlay:").small());
                        ui.horizontal_wrapped(|ui| {
                            for tr in &app.project.tracks {
                                for other in &tr.clips {
                                    if other.id != clip_id && other.is_visual() {
                                        if ui.small_button(&other.name).clicked() {
                                            bake_track_target_req = Some(other.id);
                                        }
                                    }
                                }
                            }
                        });
                    }
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .small_button("Detect Scene Cuts -> Markers")
                            .on_hover_text("Scan footage for editorial scene cuts and drop markers")
                            .clicked()
                        {
                            detect_cuts_markers_req = true;
                        }
                        if ui
                            .small_button("Auto-Split Shots")
                            .on_hover_text("Automatically split this video clip at every detected scene cut")
                            .clicked()
                        {
                            auto_split_cuts_req = true;
                        }
                    });
                });

                // Item 31: Camera-Shake Video Stabilization
                ui.separator();
                egui::CollapsingHeader::new(
                    egui::RichText::new("Video Stabilization")
                        .strong()
                        .color(egui::Color32::from_rgb(130, 220, 255)),
                )
                .default_open(clip.stabilization.is_active())
                .show(ui, |ui| {
                    if ui
                        .add(
                            egui::Slider::new(&mut clip.stabilization.smoothness, 0.05..=1.0)
                                .text("Smoothness")
                                .fixed_decimals(2),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    if ui
                        .add(
                            egui::Slider::new(&mut clip.stabilization.max_zoom, 1.0..=1.5)
                                .text("Max Auto-Zoom")
                                .suffix("x")
                                .fixed_decimals(2),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .small_button("Analyze & Stabilize")
                            .on_hover_text("Estimate camera shake via multi-block motion analysis and smooth trajectory")
                            .clicked()
                        {
                            run_stabilize_req = true;
                        }
                        if !clip.stabilization.samples.is_empty() {
                            if ui
                                .checkbox(&mut clip.stabilization.enabled, "Enabled")
                                .changed()
                            {
                                changed = true;
                            }
                            if ui.small_button("Clear").clicked() {
                                clip.stabilization.samples.clear();
                                clip.stabilization.enabled = false;
                                changed = true;
                            }
                        }
                    });
                    if !clip.stabilization.samples.is_empty() {
                        let zoom = clip
                            .stabilization
                            .samples
                            .first()
                            .map(|s| s.scale)
                            .unwrap_or(1.0);
                        ui.label(
                            egui::RichText::new(format!(
                                "{} analyzed frames  |  Auto-Zoom: {:.2}x",
                                clip.stabilization.samples.len(),
                                zoom
                            ))
                            .small()
                            .weak(),
                        );
                    }
                });

                // Item 39: Smart Auto-Reframe (16:9 -> 9:16 / 1:1 / 4:5)
                ui.separator();
                egui::CollapsingHeader::new(
                    egui::RichText::new("Smart Auto-Reframe (Social Aspect)")
                        .strong()
                        .color(egui::Color32::from_rgb(255, 190, 120)),
                )
                .default_open(false)
                .show(ui, |ui| {
                    egui::ComboBox::from_id_salt("reframe_aspect_combo")
                        .selected_text(app.reframe_target_aspect.label())
                        .width(190.0)
                        .show_ui(ui, |ui| {
                            for &asp in ReframeTargetAspect::ALL {
                                ui.selectable_value(
                                    &mut app.reframe_target_aspect,
                                    asp,
                                    asp.label(),
                                );
                            }
                        });
                    if ui
                        .small_button("Auto-Reframe This Clip")
                        .on_hover_text("Track subject saliency/motion and generate smooth pan keyframes for target aspect")
                        .clicked()
                    {
                        run_auto_reframe_clip_req = Some(app.reframe_target_aspect);
                    }
                });
            }

            // Item 35: 3D Corner-Pin, Anchor, Drop Shadow & Motion Blur (Basic tab)
            if show_basic && clip.is_visual() {
                ui.separator();
                egui::CollapsingHeader::new(
                    egui::RichText::new("3D Perspective, Anchor, Shadow & Motion Blur")
                        .strong()
                        .color(egui::Color32::from_rgb(175, 185, 255)),
                )
                .default_open(
                    clip.corner_pin.is_active()
                        || clip.drop_shadow.enabled
                        || clip.motion_blur_shutter_deg > 1.0,
                )
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Anchor Pivot:").small());
                        if ui
                            .add(
                                egui::DragValue::new(&mut clip.anchor[0])
                                    .speed(0.01)
                                    .range(0.0..=1.0)
                                    .prefix("X:"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .add(
                                egui::DragValue::new(&mut clip.anchor[1])
                                    .speed(0.01)
                                    .range(0.0..=1.0)
                                    .prefix("Y:"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if clip.anchor != [0.5, 0.5] && ui.small_button("Center").clicked() {
                            clip.anchor = [0.5, 0.5];
                            changed = true;
                        }
                    });
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui
                            .checkbox(&mut clip.corner_pin.enabled, "3D Tilt / Corner Pin")
                            .changed()
                        {
                            changed = true;
                        }
                        if clip.corner_pin.is_active() && ui.small_button("Reset").clicked() {
                            clip.corner_pin.reset();
                            changed = true;
                        }
                    });
                    if clip.corner_pin.enabled {
                        if ui
                            .add(
                                egui::Slider::new(&mut clip.corner_pin.pitch_deg, -65.0..=65.0)
                                    .text("3D Pitch")
                                    .suffix("°"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut clip.corner_pin.yaw_deg, -65.0..=65.0)
                                    .text("3D Yaw")
                                    .suffix("°"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        egui::Grid::new("corner_pin_grid")
                            .num_columns(3)
                            .spacing([6.0, 4.0])
                            .show(ui, |ui| {
                                for (lbl, pt) in [
                                    ("TL", &mut clip.corner_pin.tl),
                                    ("TR", &mut clip.corner_pin.tr),
                                    ("BR", &mut clip.corner_pin.br),
                                    ("BL", &mut clip.corner_pin.bl),
                                ] {
                                    ui.label(egui::RichText::new(lbl).small());
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut pt[0])
                                                .speed(0.01)
                                                .range(-0.5..=1.5)
                                                .prefix("x:"),
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut pt[1])
                                                .speed(0.01)
                                                .range(-0.5..=1.5)
                                                .prefix("y:"),
                                        )
                                        .changed()
                                    {
                                        changed = true;
                                    }
                                    ui.end_row();
                                }
                            });
                    }
                    ui.separator();
                    if ui
                        .checkbox(&mut clip.drop_shadow.enabled, "Clip Drop Shadow")
                        .changed()
                    {
                        changed = true;
                    }
                    if clip.drop_shadow.enabled {
                        ui.horizontal(|ui| {
                            ui.label("Color:");
                            if ui
                                .color_edit_button_srgba_unmultiplied(&mut clip.drop_shadow.color)
                                .changed()
                            {
                                changed = true;
                            }
                            if ui
                                .add(
                                    egui::Slider::new(&mut clip.drop_shadow.opacity, 0.0..=1.0)
                                        .text("Alpha")
                                        .fixed_decimals(2),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                        });
                        if ui
                            .add(
                                egui::Slider::new(&mut clip.drop_shadow.offset_x, -0.08..=0.08)
                                    .text("Offset X")
                                    .fixed_decimals(3),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut clip.drop_shadow.offset_y, -0.08..=0.08)
                                    .text("Offset Y")
                                    .fixed_decimals(3),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut clip.drop_shadow.blur_px, 0.0..=32.0)
                                    .text("Blur")
                                    .suffix(" px"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                    }
                    ui.separator();
                    if ui
                        .add(
                            egui::Slider::new(&mut clip.motion_blur_shutter_deg, 0.0..=360.0)
                                .text("Motion Blur Shutter")
                                .suffix("°"),
                        )
                        .on_hover_text("Multi-sample shutter-angle motion blur on keyframed / parented motion (180° = cinematic)")
                        .changed()
                    {
                        changed = true;
                    }
                    if clip.motion_blur_shutter_deg > 1.0 {
                        let mut smp = clip.motion_blur_samples as u32;
                        if ui
                            .add(egui::Slider::new(&mut smp, 2..=8).text("Blur Samples"))
                            .changed()
                        {
                            clip.motion_blur_samples = smp as u8;
                            changed = true;
                        }
                    }
                });
            }

            // Item 34: Layer Parenting, Clip Linking & Track Matte (Motion tab)
            if show_motion && clip.is_visual() {
                ui.separator();
                egui::CollapsingHeader::new(
                    egui::RichText::new("Layer Parenting & Track Matte")
                        .strong()
                        .color(egui::Color32::from_rgb(135, 230, 200)),
                )
                .default_open(true)
                .show(ui, |ui| {
                    let parent_label = clip
                        .parent_clip_id
                        .and_then(|pid| app.project.find_clip(pid).map(|(_, c)| c.name.clone()))
                        .unwrap_or_else(|| "None".to_string());
                    egui::ComboBox::from_id_salt("parent_clip_combo")
                        .selected_text(format!("Parent: {parent_label}"))
                        .width(195.0)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(clip.parent_clip_id.is_none(), "None")
                                .clicked()
                            {
                                clip.parent_clip_id = None;
                                changed = true;
                            }
                            for tr in &app.project.tracks {
                                for other in &tr.clips {
                                    if other.id != clip_id && other.is_visual() {
                                        if ui
                                            .selectable_label(
                                                clip.parent_clip_id == Some(other.id),
                                                &other.name,
                                            )
                                            .clicked()
                                        {
                                            clip.parent_clip_id = Some(other.id);
                                            changed = true;
                                        }
                                    }
                                }
                            }
                        });

                    let matte_track_label = clip
                        .track_matte
                        .source_track_id
                        .and_then(|tid| {
                            app.project
                                .tracks
                                .iter()
                                .find(|t| t.id == tid)
                                .map(|t| t.name.clone())
                        })
                        .unwrap_or_else(|| "None".to_string());
                    egui::ComboBox::from_id_salt("track_matte_src_combo")
                        .selected_text(format!("Matte Track: {matte_track_label}"))
                        .width(195.0)
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_label(clip.track_matte.source_track_id.is_none(), "None")
                                .clicked()
                            {
                                clip.track_matte.source_track_id = None;
                                changed = true;
                            }
                            for tr in &app.project.tracks {
                                if tr.kind == TrackKind::Video {
                                    if ui
                                        .selectable_label(
                                            clip.track_matte.source_track_id == Some(tr.id),
                                            &tr.name,
                                        )
                                        .clicked()
                                    {
                                        clip.track_matte.source_track_id = Some(tr.id);
                                        if clip.track_matte.kind == TrackMatteKind::None {
                                            clip.track_matte.kind = TrackMatteKind::Alpha;
                                        }
                                        changed = true;
                                    }
                                }
                            }
                        });
                    egui::ComboBox::from_id_salt("track_matte_mode_combo")
                        .selected_text(format!("Matte Mode: {}", clip.track_matte.kind.label()))
                        .width(195.0)
                        .show_ui(ui, |ui| {
                            for &mk in TrackMatteKind::ALL {
                                if ui
                                    .selectable_label(clip.track_matte.kind == mk, mk.label())
                                    .clicked()
                                {
                                    clip.track_matte.kind = mk;
                                    changed = true;
                                }
                            }
                        });
                    if clip.linked_group_id.is_some() {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("Linked Clip Group Active")
                                    .small()
                                    .color(egui::Color32::from_rgb(255, 215, 115)),
                            );
                            if ui.small_button("Unlink").clicked() {
                                clip.linked_group_id = None;
                                changed = true;
                            }
                        });
                    }
                });
            }

            // Video Filters & Effects Stack (FX tab)
            if show_fx && clip.is_visual() {
                let active_fx = clip.active_effect_count();
                let total_fx = clip.effects.len();
                let fx_color = if active_fx > 0 {
                    egui::Color32::from_rgb(255, 200, 95)
                } else {
                    egui::Color32::from_rgb(210, 185, 145)
                };
                let fx_title = if active_fx > 0 {
                    format!("Video Filters & Effects ({active_fx} active)")
                } else if total_fx > 0 {
                    format!("Video Filters & Effects ({total_fx} bypassed)")
                } else {
                    "Video Filters & Effects".to_string()
                };
                egui::CollapsingHeader::new(
                    egui::RichText::new(fx_title).strong().color(fx_color),
                )
                .default_open(total_fx > 0)
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.menu_button("+ Add Effect", |ui| {
                            egui::ScrollArea::vertical()
                                .id_salt("inspector_add_effect_menu")
                                .max_height(320.0)
                                .show(ui, |ui| {
                                    let mut last_cat = "";
                                    for &kind in VideoEffectKind::ALL {
                                        let cat = kind.category();
                                        if cat != last_cat {
                                            if !last_cat.is_empty() {
                                                ui.separator();
                                            }
                                            ui.label(egui::RichText::new(cat).small().strong().weak());
                                            last_cat = cat;
                                        }
                                        if ui.button(kind.label()).clicked() {
                                            add_effect_req = Some(kind);
                                            ui.close_menu();
                                        }
                                    }
                                });
                        });

                        ui.menu_button("Look Presets", |ui| {
                            for &preset in EffectPreset::ALL {
                                if ui
                                    .button(preset.label())
                                    .on_hover_text(preset.description())
                                    .clicked()
                                {
                                    apply_preset_req = Some(preset);
                                    ui.close_menu();
                                }
                            }
                        });

                        if !clip.effects.is_empty() {
                            let all_enabled = clip.effects.iter().all(|e| e.enabled);
                            let toggle_lbl = if all_enabled { "Bypass All" } else { "Enable All" };
                            if ui.small_button(toggle_lbl).clicked() {
                                let target = !all_enabled;
                                for e in &mut clip.effects {
                                    e.enabled = target;
                                }
                                changed = true;
                            }
                            if ui
                                .small_button(
                                    egui::RichText::new("Clear")
                                        .color(egui::Color32::from_rgb(255, 130, 120)),
                                )
                                .clicked()
                            {
                                clear_effects_req = true;
                            }
                        }
                    });

                    if clip.effects.is_empty() {
                        ui.label(
                            egui::RichText::new(
                                "No effects added yet. Stack color grading, blur/glow, stylize, retro/glitch, or lens distortions.",
                            )
                            .small()
                            .weak(),
                        );
                    } else {
                        ui.add_space(4.0);
                        let mut move_up: Option<usize> = None;
                        let mut move_down: Option<usize> = None;
                        let mut remove_idx: Option<usize> = None;
                        let fx_len = clip.effects.len();

                        for (idx, effect) in clip.effects.iter_mut().enumerate() {
                            egui::Frame::group(ui.style())
                                .fill(egui::Color32::from_rgb(28, 31, 40))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        if ui.checkbox(&mut effect.enabled, "").changed() {
                                            changed = true;
                                        }
                                        let lbl = egui::RichText::new(effect.label()).small().strong();
                                        ui.label(if effect.enabled {
                                            lbl.color(egui::Color32::from_rgb(255, 220, 135))
                                        } else {
                                            lbl.weak()
                                        });
                                        ui.with_layout(
                                            egui::Layout::right_to_left(egui::Align::Center),
                                            |ui| {
                                                if ui
                                                    .small_button("×")
                                                    .on_hover_text("Remove effect")
                                                    .clicked()
                                                {
                                                    remove_idx = Some(idx);
                                                }
                                                if ui
                                                    .small_button("↺")
                                                    .on_hover_text("Reset parameters to defaults")
                                                    .clicked()
                                                {
                                                    effect.reset_to_defaults();
                                                    changed = true;
                                                }
                                                if ui
                                                    .add_enabled(
                                                        idx + 1 < fx_len,
                                                        egui::Button::new("▼").small(),
                                                    )
                                                    .on_hover_text("Move effect down")
                                                    .clicked()
                                                {
                                                    move_down = Some(idx);
                                                }
                                                if ui
                                                    .add_enabled(
                                                        idx > 0,
                                                        egui::Button::new("▲").small(),
                                                    )
                                                    .on_hover_text("Move effect up")
                                                    .clicked()
                                                {
                                                    move_up = Some(idx);
                                                }
                                            },
                                        );
                                    });

                                    if effect.enabled {
                                        if show_video_effect_params(ui, effect) {
                                            changed = true;
                                        }
                                        ui.horizontal(|ui| {
                                            let mix_label = match effect.params {
                                                VideoEffectParams::Grayscale
                                                | VideoEffectParams::Sepia
                                                | VideoEffectParams::Invert => "Intensity:",
                                                _ => "Mix:",
                                            };
                                            ui.label(egui::RichText::new(mix_label).small().weak());
                                            let local_t =
                                                (playhead - clip.start_time).clamp(0.0, clip.duration);
                                            let mut mix_pct = if effect.mix_keyframes.is_empty() {
                                                effect.mix * 100.0
                                            } else {
                                                effect.evaluate_mix(local_t) * 100.0
                                            };
                                            if ui
                                                .add(
                                                    egui::Slider::new(&mut mix_pct, 0.0..=100.0)
                                                        .suffix("%")
                                                        .fixed_decimals(0),
                                                )
                                                .changed()
                                            {
                                                let new_mix = (mix_pct / 100.0).clamp(0.0, 1.0);
                                                effect.mix = new_mix;
                                                if !effect.mix_keyframes.is_empty() {
                                                    effect.upsert_mix_keyframe(
                                                        local_t,
                                                        new_mix,
                                                        app.default_easing,
                                                    );
                                                }
                                                changed = true;
                                            }
                                        });
                                        // Animated Effect Mix Keyframes
                                        ui.horizontal(|ui| {
                                            let local_t =
                                                (playhead - clip.start_time).clamp(0.0, clip.duration);
                                            if ui
                                                .small_button("+ Mix KF")
                                                .on_hover_text(
                                                    "Keyframe this effect's Mix/Intensity at the playhead",
                                                )
                                                .clicked()
                                            {
                                                let cur = effect.evaluate_mix(local_t);
                                                effect.upsert_mix_keyframe(
                                                    local_t,
                                                    cur,
                                                    app.default_easing,
                                                );
                                                changed = true;
                                            }
                                            if !effect.mix_keyframes.is_empty() {
                                                if ui.small_button("Del KF").clicked() {
                                                    effect.remove_mix_keyframe_near(local_t, 0.15);
                                                    changed = true;
                                                }
                                                ui.label(
                                                    egui::RichText::new(format!(
                                                        "{} KF",
                                                        effect.mix_keyframes.len()
                                                    ))
                                                    .small()
                                                    .color(egui::Color32::from_rgb(120, 225, 255)),
                                                );
                                            }
                                        });
                                    }
                                });
                            ui.add_space(3.0);
                        }

                        if let Some(i) = move_up {
                            if i > 0 {
                                clip.effects.swap(i, i - 1);
                                changed = true;
                            }
                        } else if let Some(i) = move_down {
                            if i + 1 < clip.effects.len() {
                                clip.effects.swap(i, i + 1);
                                changed = true;
                            }
                        } else if let Some(i) = remove_idx {
                            clip.effects.remove(i);
                            changed = true;
                        }
                    }
                });
                ui.separator();
            }

            // Chroma Key (Green Screen) Filter (FX tab)
            if show_fx && clip.supports_chroma_key() {
                let ck_header_color = if clip.chroma_key.enabled {
                    egui::Color32::from_rgb(95, 235, 140)
                } else {
                    egui::Color32::from_rgb(160, 215, 175)
                };
                let ck_title = if clip.chroma_key.enabled {
                    "Chroma Key (Active)"
                } else {
                    "Chroma Key (Green Screen)"
                };
                egui::CollapsingHeader::new(
                    egui::RichText::new(ck_title).strong().color(ck_header_color),
                )
                .default_open(clip.chroma_key.enabled)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        if ui
                            .checkbox(&mut clip.chroma_key.enabled, "Enable Chroma Key")
                            .changed()
                        {
                            changed = true;
                        }
                        if clip.chroma_key.enabled {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .small_button("Reset")
                                        .on_hover_text("Reset Chroma Key settings to green screen defaults")
                                        .clicked()
                                    {
                                        clip.chroma_key = ChromaKeyFilter::green_screen();
                                        changed = true;
                                    }
                                },
                            );
                        }
                    });

                    let is_picking = app.chroma_picker_clip == Some(clip_id);
                    ui.horizontal(|ui| {
                        ui.label("Key Color:");
                        if ui
                            .color_edit_button_srgb(&mut clip.chroma_key.key_color)
                            .changed()
                        {
                            clip.chroma_key.enabled = true;
                            changed = true;
                        }
                        let [kr, kg, kb] = clip.chroma_key.key_color;
                        ui.label(
                            egui::RichText::new(format!("#{kr:02X}{kg:02X}{kb:02X}"))
                                .small()
                                .monospace()
                                .weak(),
                        );
                        let pick_btn = if is_picking {
                            egui::Button::new(
                                egui::RichText::new("Picking...")
                                    .small()
                                    .strong()
                                    .color(egui::Color32::BLACK),
                            )
                            .fill(egui::Color32::from_rgb(95, 235, 140))
                        } else {
                            egui::Button::new("Pick Color").small()
                        };
                        if ui
                            .add(pick_btn)
                            .on_hover_text(
                                "Click on the preview canvas to sample the exact key color from this clip",
                            )
                            .clicked()
                        {
                            toggle_chroma_picker = true;
                        }
                    });

                    ui.label(egui::RichText::new("Presets:").small().weak());
                    ui.horizontal_wrapped(|ui| {
                        let presets: &[(&str, [u8; 3], ChromaKeyFilter)] = &[
                            ("Green", [0, 210, 40], ChromaKeyFilter::green_screen()),
                            ("Studio", [0, 177, 64], ChromaKeyFilter::studio_green()),
                            ("Blue", [0, 71, 187], ChromaKeyFilter::blue_screen()),
                            ("Magenta", [255, 0, 255], ChromaKeyFilter::magenta_screen()),
                            ("Black", [24, 24, 24], ChromaKeyFilter::black_luma()),
                            ("White", [235, 235, 235], ChromaKeyFilter::white_luma()),
                        ];
                        for (lbl, swatch, preset) in presets {
                            let sw = egui::Color32::from_rgb(swatch[0], swatch[1], swatch[2]);
                            let (rect, _) = ui.allocate_exact_size(
                                egui::vec2(10.0, 10.0),
                                egui::Sense::hover(),
                            );
                            ui.painter().rect_filled(rect, 2.0, sw);
                            if ui.small_button(*lbl).clicked() {
                                clip.chroma_key = *preset;
                                changed = true;
                            }
                        }
                    });

                    if clip.chroma_key.enabled {
                        ui.add_space(4.0);
                        egui::Grid::new("chroma_key_grid")
                            .num_columns(2)
                            .spacing([8.0, 4.0])
                            .show(ui, |ui| {
                                ui.label("Similarity:")
                                    .on_hover_text("Color distance threshold below which pixels become fully transparent");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut clip.chroma_key.similarity, 0.0..=0.80)
                                            .fixed_decimals(2),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                ui.end_row();

                                ui.label("Smoothness:")
                                    .on_hover_text("Soft transition band above Similarity for smooth anti-aliased edges");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut clip.chroma_key.smoothness, 0.0..=0.60)
                                            .fixed_decimals(2),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                ui.end_row();

                                ui.label("Spill Suppress:")
                                    .on_hover_text("Removes green/blue key-color reflection from foreground edges");
                                if ui
                                    .add(
                                        egui::Slider::new(
                                            &mut clip.chroma_key.spill_suppression,
                                            0.0..=1.0,
                                        )
                                        .fixed_decimals(2),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                ui.end_row();

                                ui.label("Luma Sens:")
                                    .on_hover_text("Low = ignore shadows/highlights on green screen; High = luma keying");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut clip.chroma_key.luma_weight, 0.0..=1.0)
                                            .fixed_decimals(2),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                ui.end_row();

                                ui.label("Edge Feather:")
                                    .on_hover_text("Softens the alpha matte boundary to reduce jagged edges");
                                if ui
                                    .add(
                                        egui::Slider::new(&mut clip.chroma_key.edge_feather, 0.0..=1.0)
                                            .fixed_decimals(2),
                                    )
                                    .changed()
                                {
                                    changed = true;
                                }
                                ui.end_row();
                            });

                        if ui
                            .checkbox(&mut clip.chroma_key.invert, "Invert Mask (Keep Key Color Only)")
                            .changed()
                        {
                            changed = true;
                        }
                    }
                });
                ui.separator();
            }

            // Visual Transitions (In / Out) (FX tab)
            if show_fx && clip.is_visual() {
                egui::CollapsingHeader::new(
                    egui::RichText::new("Transitions (In / Out)")
                        .strong()
                        .color(egui::Color32::from_rgb(130, 230, 255)),
                )
                .default_open(true)
                .show(ui, |ui| {
                    if show_transition_editor(
                        ui,
                        "Transition In",
                        "clip_tr_in",
                        &mut clip.transition_in,
                        clip.duration,
                    ) {
                        changed = true;
                    }
                    ui.add_space(4.0);
                    if show_transition_editor(
                        ui,
                        "Transition Out",
                        "clip_tr_out",
                        &mut clip.transition_out,
                        clip.duration,
                    ) {
                        changed = true;
                    }

                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("Quick Presets:").small().weak());
                    ui.horizontal_wrapped(|ui| {
                        let d = app.default_transition_duration.min((clip.duration * 0.45).max(0.1));
                        if ui.small_button("Fade In/Out").clicked() {
                            clip.transition_in = ClipTransition::new(TransitionKind::CrossDissolve, d);
                            clip.transition_out = ClipTransition::new(TransitionKind::CrossDissolve, d);
                            changed = true;
                        }
                        if ui.small_button("Dip Black").clicked() {
                            clip.transition_in = ClipTransition::new(TransitionKind::DipToBlack, d);
                            clip.transition_out = ClipTransition::new(TransitionKind::DipToBlack, d);
                            changed = true;
                        }
                        if ui.small_button("Wipe").clicked() {
                            clip.transition_in = ClipTransition::new(TransitionKind::WipeRight, d);
                            clip.transition_out = ClipTransition::new(TransitionKind::WipeLeft, d);
                            changed = true;
                        }
                        if ui.small_button("Slide").clicked() {
                            clip.transition_in = ClipTransition::new(TransitionKind::SlideLeft, d);
                            clip.transition_out = ClipTransition::new(TransitionKind::SlideRight, d);
                            changed = true;
                        }
                        if ui.small_button("Zoom").clicked() {
                            clip.transition_in = ClipTransition::new(TransitionKind::ZoomIn, d);
                            clip.transition_out = ClipTransition::new(TransitionKind::ZoomOut, d);
                            changed = true;
                        }
                        if ui.small_button("Iris").clicked() {
                            clip.transition_in = ClipTransition::new(TransitionKind::IrisCircle, d);
                            changed = true;
                        }
                        if ui.small_button("Glitch").clicked() {
                            clip.transition_in = ClipTransition::new(TransitionKind::Glitch, d);
                            changed = true;
                        }
                        if ui.small_button("Clear").clicked() {
                            clip.transition_in = ClipTransition::default();
                            clip.transition_out = ClipTransition::default();
                            changed = true;
                        }
                    });
                });
                ui.separator();
            }

            // Visual Transform & Motion Keyframes (Basic tab) + Mouse Tracking (Motion tab)
            if (show_basic || show_motion)
                && clip.is_visual()
                && !matches!(clip.content, ClipContent::Drawing(_))
            {
                if show_basic {
                    ui.label(egui::RichText::new("Transform & Animation").strong());
                let mut tr = clip.evaluate_transform(playhead);
                let mut tr_changed = false;

                egui::Grid::new("transform_grid")
                    .num_columns(2)
                    .spacing([8.0, 4.0])
                    .show(ui, |ui| {
                        ui.label("Position X / Y:");
                        ui.horizontal(|ui| {
                            if ui
                                .add(egui::DragValue::new(&mut tr.x).speed(0.005).range(-0.5..=1.5))
                                .changed()
                            {
                                tr_changed = true;
                            }
                            if ui
                                .add(egui::DragValue::new(&mut tr.y).speed(0.005).range(-0.5..=1.5))
                                .changed()
                            {
                                tr_changed = true;
                            }
                        });
                        ui.end_row();

                        ui.label("Scale X / Y:");
                        ui.horizontal(|ui| {
                            let old_sx = tr.scale_x;
                            if ui
                                .add(
                                    egui::DragValue::new(&mut tr.scale_x)
                                        .speed(0.01)
                                        .range(0.02..=5.0),
                                )
                                .changed()
                            {
                                if app.uniform_scale_lock && old_sx.abs() > 1e-4 {
                                    tr.scale_y *= tr.scale_x / old_sx;
                                }
                                tr_changed = true;
                            }
                            if ui
                                .add(
                                    egui::DragValue::new(&mut tr.scale_y)
                                        .speed(0.01)
                                        .range(0.02..=5.0),
                                )
                                .changed()
                            {
                                tr_changed = true;
                            }
                            ui.checkbox(&mut app.uniform_scale_lock, "Lock");
                        });
                        ui.end_row();

                        ui.label("Rotation:");
                        if ui
                            .add(egui::Slider::new(&mut tr.rotation_deg, -360.0..=360.0).suffix("°"))
                            .changed()
                        {
                            tr_changed = true;
                        }
                        ui.end_row();

                        ui.label("Opacity:");
                        if ui
                            .add(egui::Slider::new(&mut tr.opacity, 0.0..=1.0))
                            .changed()
                        {
                            tr_changed = true;
                        }
                        ui.end_row();
                    });

                if tr_changed {
                    clip.transform = tr;
                    if !clip.keyframes.is_empty() && clip.is_active_at(playhead) {
                        let local_t = (playhead - clip.start_time).clamp(0.0, clip.duration);
                        clip.upsert_keyframe(local_t, tr, app.default_easing);
                    }
                    changed = true;
                }
                } // end if show_basic

                if show_motion {
                // Dedicated Mouse-Tracking Recording Section
                egui::CollapsingHeader::new(
                    egui::RichText::new("Mouse-Tracking Motion Recorder")
                        .strong()
                        .color(egui::Color32::from_rgb(255, 145, 130)),
                )
                .default_open(true)
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new(
                            "Record your mouse cursor moving over the preview while the video plays to animate this image/layer automatically.",
                        )
                        .small()
                        .weak(),
                    );
                    ui.add_space(4.0);

                    if app.mouse_recorder.active && app.mouse_recorder.target_clip_id == Some(clip_id)
                    {
                        if ui
                            .add_sized(
                                [ui.available_width(), 28.0],
                                egui::Button::new(
                                    egui::RichText::new("STOP Recording Mouse")
                                        .strong()
                                        .color(egui::Color32::WHITE),
                                )
                                .fill(egui::Color32::from_rgb(215, 45, 55)),
                            )
                            .clicked()
                        {
                            stop_mouse_track_requested = true;
                        }
                    } else if ui
                        .add_sized(
                            [ui.available_width(), 28.0],
                            egui::Button::new(
                                egui::RichText::new("Record Mouse Path (R)")
                                    .strong()
                                    .color(egui::Color32::WHITE),
                            )
                            .fill(egui::Color32::from_rgb(185, 52, 62)),
                        )
                        .clicked()
                    {
                        start_mouse_track_requested = true;
                    }

                    ui.horizontal(|ui| {
                        ui.label("Speed:");
                        for (lbl, spd) in [("0.25x", 0.25), ("0.5x", 0.5), ("1.0x", 1.0)] {
                            ui.selectable_value(&mut app.mouse_recorder.record_speed, spd, lbl);
                        }
                    });
                    ui.checkbox(
                        &mut app.mouse_recorder.use_countdown,
                        "3-second countdown before recording",
                    );
                    ui.checkbox(
                        &mut app.mouse_recorder.clear_existing_on_start,
                        "Replace existing keyframes on start",
                    );
                    ui.checkbox(
                        &mut app.mouse_recorder.track_outside_canvas,
                        "Continue tracking near/outside edges",
                    );
                    ui.add(
                        egui::Slider::new(&mut app.mouse_recorder.smoothing_passes, 0..=8)
                            .text("Smooth"),
                    );
                    ui.checkbox(
                        &mut app.mouse_recorder.simplify_after,
                        "Simplify recorded path into fewer keyframes",
                    );
                });

                ui.add_space(4.0);
                // Keyframe editor
                egui::CollapsingHeader::new(format!("Motion Keyframes ({})", clip.keyframes.len()))
                    .default_open(true)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.label("Easing:");
                            egui::ComboBox::from_id_salt("kf_easing_combo")
                                .selected_text(app.default_easing.label())
                                .show_ui(ui, |ui| {
                                    for &e in Easing::ALL {
                                        ui.selectable_value(&mut app.default_easing, e, e.label());
                                    }
                                });
                        });

                        // Interactive Cubic Bezier Curve Editor (Value & Speed Graph)
                        egui::CollapsingHeader::new(
                            egui::RichText::new("Keyframe Curve Editor (Cubic Bezier)")
                                .small()
                                .strong()
                                .color(egui::Color32::from_rgb(255, 200, 105)),
                        )
                        .default_open(matches!(app.default_easing, Easing::CubicBezier { .. }))
                        .show(ui, |ui| {
                            if draw_bezier_curve_editor(ui, clip_id, &mut app.default_easing) {
                                // Also update nearest preceding keyframe on this clip if present
                                let lt = (playhead - clip.start_time).clamp(0.0, clip.duration);
                                if let Some(kf) = clip
                                    .keyframes
                                    .iter_mut()
                                    .rev()
                                    .find(|k| k.time_offset <= lt + 0.05)
                                {
                                    kf.easing = app.default_easing;
                                    changed = true;
                                }
                            }
                            if !clip.keyframes.is_empty()
                                && ui
                                    .small_button("Apply Curve to All KFs")
                                    .clicked()
                            {
                                for kf in &mut clip.keyframes {
                                    kf.easing = app.default_easing;
                                }
                                changed = true;
                            }
                        });

                        let local_t = (playhead - clip.start_time).clamp(0.0, clip.duration);
                        ui.horizontal(|ui| {
                            if ui.button("+ Keyframe Here").clicked() {
                                let cur = clip.evaluate_transform(playhead);
                                clip.upsert_keyframe(local_t, cur, app.default_easing);
                                changed = true;
                            }
                            if ui.button("- Remove Near").clicked() {
                                if clip.remove_keyframe_near(local_t, 0.08) {
                                    changed = true;
                                }
                            }
                        });

                        if !clip.keyframes.is_empty() {
                            ui.horizontal(|ui| {
                                if ui.small_button("Smooth Path").clicked() {
                                    clip.smooth_keyframes(2);
                                    changed = true;
                                }
                                if ui.small_button("Simplify").clicked() {
                                    clip.simplify_keyframes(0.01);
                                    changed = true;
                                }
                                if ui.small_button("Clear All").clicked() {
                                    clip.keyframes.clear();
                                    changed = true;
                                }
                            });

                            egui::ScrollArea::vertical()
                                .id_salt("kf_list")
                                .max_height(110.0)
                                .show(ui, |ui| {
                                    let max_show = 40;
                                    let step = (clip.keyframes.len() / max_show).max(1);
                                    for (i, kf) in clip.keyframes.iter().enumerate() {
                                        if i % step != 0 && i != clip.keyframes.len() - 1 {
                                            continue;
                                        }
                                        ui.horizontal(|ui| {
                                            if ui
                                                .small_button(format!("{:.2}s", kf.time_offset))
                                                .clicked()
                                            {
                                                seek_to_time =
                                                    Some(clip.start_time + kf.time_offset);
                                            }
                                            ui.label(
                                                egui::RichText::new(format!(
                                                    "({:.2}, {:.2}) {:.0}% {}",
                                                    kf.transform.x,
                                                    kf.transform.y,
                                                    kf.transform.scale_x * 100.0,
                                                    kf.easing.label()
                                                ))
                                                .small()
                                                .weak(),
                                            );
                                        });
                                    }
                                });
                        }
                    });
                } // end if show_motion
            }

            // Content-specific sections
            match &mut clip.content {
                ClipContent::Text(props) if show_basic => {
                    ui.separator();
                    ui.label(egui::RichText::new("Text Layer Properties").strong());
                    if ui
                        .add(
                            egui::TextEdit::multiline(&mut props.text)
                                .desired_rows(3)
                                .desired_width(f32::INFINITY),
                        )
                        .changed()
                    {
                        changed = true;
                    }

                    ui.horizontal(|ui| {
                        ui.label("Font:");
                        egui::ComboBox::from_id_salt("text_font_combo")
                            .selected_text(&props.font_name)
                            .show_ui(ui, |ui| {
                                for name in &font_names {
                                    if ui
                                        .selectable_value(&mut props.font_name, name.clone(), name)
                                        .clicked()
                                    {
                                        changed = true;
                                    }
                                }
                            });
                    });

                    let mut size_pct = props.font_size_rel * 100.0;
                    if ui
                        .add(egui::Slider::new(&mut size_pct, 2.0..=25.0).text("Size %"))
                        .changed()
                    {
                        props.font_size_rel = size_pct / 100.0;
                        changed = true;
                    }

                    ui.horizontal(|ui| {
                        ui.label("Align:");
                        for (lbl, al) in [
                            ("Left", TextAlign::Left),
                            ("Center", TextAlign::Center),
                            ("Right", TextAlign::Right),
                        ] {
                            if ui.selectable_value(&mut props.alignment, al, lbl).clicked() {
                                changed = true;
                            }
                        }
                    });

                    ui.horizontal(|ui| {
                        ui.label("Text Color:");
                        if ui
                            .color_edit_button_srgba_unmultiplied(&mut props.color)
                            .changed()
                        {
                            changed = true;
                        }
                    });

                    if ui.checkbox(&mut props.outline_enabled, "Text Outline").changed() {
                        changed = true;
                    }
                    if props.outline_enabled {
                        ui.horizontal(|ui| {
                            ui.label("Outline Color:");
                            if ui
                                .color_edit_button_srgba_unmultiplied(&mut props.outline_color)
                                .changed()
                            {
                                changed = true;
                            }
                        });
                        let mut ow = props.outline_width_rel * 1000.0;
                        if ui
                            .add(egui::Slider::new(&mut ow, 1.0..=15.0).text("Outline Width"))
                            .changed()
                        {
                            props.outline_width_rel = ow / 1000.0;
                            changed = true;
                        }
                    }

                    if ui
                        .checkbox(&mut props.bg_enabled, "Background Box")
                        .changed()
                    {
                        changed = true;
                    }
                    if props.bg_enabled {
                        ui.horizontal(|ui| {
                            ui.label("Box Color:");
                            if ui
                                .color_edit_button_srgba_unmultiplied(&mut props.bg_color)
                                .changed()
                            {
                                changed = true;
                            }
                        });
                    }

                    // Drop Shadow
                    if ui.checkbox(&mut props.shadow_enabled, "Drop Shadow").changed() {
                        changed = true;
                    }
                    if props.shadow_enabled {
                        ui.horizontal(|ui| {
                            ui.label("Shadow:");
                            if ui
                                .color_edit_button_srgba_unmultiplied(&mut props.shadow_color)
                                .changed()
                            {
                                changed = true;
                            }
                            let mut ox = props.shadow_offset_x_rel * 1000.0;
                            let mut oy = props.shadow_offset_y_rel * 1000.0;
                            if ui
                                .add(egui::DragValue::new(&mut ox).speed(0.5).range(-30.0..=30.0).prefix("X:"))
                                .changed()
                            {
                                props.shadow_offset_x_rel = ox / 1000.0;
                                changed = true;
                            }
                            if ui
                                .add(egui::DragValue::new(&mut oy).speed(0.5).range(-30.0..=30.0).prefix("Y:"))
                                .changed()
                            {
                                props.shadow_offset_y_rel = oy / 1000.0;
                                changed = true;
                            }
                        });
                    }

                    // Letter spacing & line height
                    let mut ls = props.letter_spacing_rel * 1000.0;
                    if ui
                        .add(egui::Slider::new(&mut ls, -10.0..=40.0).text("Letter Spacing"))
                        .changed()
                    {
                        props.letter_spacing_rel = ls / 1000.0;
                        changed = true;
                    }
                    if ui
                        .add(
                            egui::Slider::new(&mut props.line_height_mult, 0.8..=2.2)
                                .text("Line Height")
                                .fixed_decimals(2),
                        )
                        .changed()
                    {
                        changed = true;
                    }

                    // Entrance Text Animation Preset
                    ui.horizontal(|ui| {
                        ui.label("Animation:");
                        egui::ComboBox::from_id_salt("text_anim_combo")
                            .selected_text(props.animation.label())
                            .width(150.0)
                            .show_ui(ui, |ui| {
                                for &anim in TextAnimationKind::ALL {
                                    if ui
                                        .selectable_value(&mut props.animation, anim, anim.label())
                                        .clicked()
                                    {
                                        changed = true;
                                    }
                                }
                            });
                    });
                    if props.animation != TextAnimationKind::None {
                        if ui
                            .add(
                                egui::Slider::new(&mut props.animation_duration, 0.1..=5.0)
                                    .text("Anim Dur (s)")
                                    .fixed_decimals(2),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                    }
                }
                ClipContent::Drawing(props) if show_basic => {
                    ui.separator();
                    ui.label(egui::RichText::new("Drawing Overlay Properties").strong());

                    if ui
                        .add(
                            egui::Slider::new(&mut clip.transform.opacity, 0.0..=1.0)
                                .text("Layer Opacity"),
                        )
                        .changed()
                    {
                        changed = true;
                    }

                    let has_recorded = props.has_recorded_timing();
                    let reveal_label = if has_recorded {
                        "Play recorded drawing timing"
                    } else {
                        "Animate strokes drawing progressively"
                    };
                    if ui.checkbox(&mut props.animate_reveal, reveal_label).changed() {
                        changed = true;
                    }

                    ui.add_space(4.0);
                    let is_recording_this = app.drawing_recorder.active
                        && app.drawing_recorder.target_clip_id == Some(clip_id);

                    // Dedicated Timed Drawing Recorder section
                    egui::CollapsingHeader::new(
                        egui::RichText::new("Timed Drawing Recorder")
                            .strong()
                            .color(egui::Color32::from_rgb(235, 140, 255)),
                    )
                    .default_open(true)
                    .show(ui, |ui| {
                        ui.label(
                            egui::RichText::new(
                                "Record drawing strokes and undo/clear operations live while the timeline runs in real, slow-motion, or sped-up time.",
                            )
                            .small()
                            .weak(),
                        );
                        ui.add_space(4.0);

                        if is_recording_this {
                            if ui
                                .add_sized(
                                    [ui.available_width(), 28.0],
                                    egui::Button::new(
                                        egui::RichText::new("STOP Recording Drawing")
                                            .strong()
                                            .color(egui::Color32::WHITE),
                                    )
                                    .fill(egui::Color32::from_rgb(215, 45, 130)),
                                )
                                .clicked()
                            {
                                stop_draw_record_requested = true;
                            }
                        } else if ui
                            .add_sized(
                                [ui.available_width(), 28.0],
                                egui::Button::new(
                                    egui::RichText::new("Record Drawing (D)")
                                        .strong()
                                        .color(egui::Color32::WHITE),
                                )
                                .fill(egui::Color32::from_rgb(165, 54, 178)),
                            )
                            .clicked()
                        {
                            start_draw_record_requested = true;
                        }

                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Record Speed:");
                            for (lbl, spd) in [
                                ("0.25x", 0.25),
                                ("0.5x", 0.5),
                                ("1.0x", 1.0),
                                ("1.5x", 1.5),
                                ("2.0x", 2.0),
                                ("4.0x", 4.0),
                            ] {
                                ui.selectable_value(
                                    &mut app.drawing_recorder.record_speed,
                                    spd,
                                    lbl,
                                );
                            }
                            ui.add(
                                egui::DragValue::new(&mut app.drawing_recorder.record_speed)
                                    .speed(0.05)
                                    .range(0.1..=8.0)
                                    .suffix("x"),
                            );
                        });
                        let rec_spd = app.drawing_recorder.record_speed.clamp(0.1, 8.0);
                        let speed_hint = if (rec_spd - 1.0).abs() < 0.01 {
                            "Real-time: 1.0s drawing = 1.0s on timeline.".to_string()
                        } else if rec_spd < 1.0 {
                            format!(
                                "Slow-mo timeline ({rec_spd:.2}x) → drawing replays {:.2}x faster.",
                                1.0 / rec_spd
                            )
                        } else {
                            format!(
                                "Fast timeline ({rec_spd:.2}x) → drawing replays {:.2}x slower.",
                                1.0 / rec_spd
                            )
                        };
                        ui.label(egui::RichText::new(speed_hint).small().weak());

                        ui.checkbox(
                            &mut app.drawing_recorder.use_countdown,
                            "3-second countdown before recording",
                        );
                        ui.checkbox(
                            &mut app.drawing_recorder.clear_existing_on_start,
                            "Clear existing strokes on start",
                        );
                        ui.checkbox(
                            &mut app.drawing_recorder.auto_extend_clip,
                            "Auto-extend clip duration while recording",
                        );
                    });

                    // Post-recording Playback Speed & Retiming Controls
                    if has_recorded || props.animate_reveal {
                        ui.add_space(4.0);
                        egui::CollapsingHeader::new(
                            egui::RichText::new("Drawing Playback Speed")
                                .strong()
                                .color(egui::Color32::from_rgb(135, 225, 255)),
                        )
                        .default_open(true)
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                for (lbl, spd) in [
                                    ("0.25x", 0.25),
                                    ("0.5x", 0.5),
                                    ("1.0x", 1.0),
                                    ("1.5x", 1.5),
                                    ("2.0x", 2.0),
                                    ("4.0x", 4.0),
                                ] {
                                    if ui
                                        .selectable_value(&mut props.playback_speed, spd, lbl)
                                        .clicked()
                                    {
                                        changed = true;
                                    }
                                }
                            });
                            if ui
                                .add(
                                    egui::Slider::new(&mut props.playback_speed, 0.1..=10.0)
                                        .text("Replay Speed")
                                        .suffix("x")
                                        .logarithmic(true),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                            if has_recorded {
                                let rec_dur = props.recorded_duration();
                                let play_dur = props.effective_playback_duration();
                                ui.label(
                                    egui::RichText::new(format!(
                                        "Recorded span: {rec_dur:.2}s → Plays in: {play_dur:.2}s"
                                    ))
                                    .small()
                                    .weak(),
                                );
                                ui.horizontal_wrapped(|ui| {
                                    if ui
                                        .small_button("Fit Clip Duration")
                                        .on_hover_text(
                                            "Adjusts this clip's duration to match the recorded drawing playback length",
                                        )
                                        .clicked()
                                    {
                                        clip.duration = play_dur.max(0.5);
                                        changed = true;
                                    }
                                    if ui
                                        .add_enabled(
                                            (props.playback_speed - 1.0).abs() > 0.01,
                                            egui::Button::new("Bake Speed").small(),
                                        )
                                        .on_hover_text(
                                            "Applies current replay speed directly into stroke timestamps and resets speed to 1.0x",
                                        )
                                        .clicked()
                                    {
                                        props.bake_playback_speed();
                                        changed = true;
                                    }
                                    if ui
                                        .small_button("Make Static")
                                        .on_hover_text(
                                            "Flattens recorded timing into a static drawing overlay",
                                        )
                                        .clicked()
                                    {
                                        props.clear_recorded_timing();
                                        changed = true;
                                    }
                                });
                            }
                        });
                    }

                    if app.canvas_mode != CanvasMode::DrawOverlay {
                        ui.add_space(4.0);
                        if ui.button("Activate Draw Mode on Canvas").clicked() {
                            app.canvas_mode = CanvasMode::DrawOverlay;
                        }
                    }

                    ui.add_space(4.0);
                    ui.label("Active Drawing Tool:");
                    ui.horizontal_wrapped(|ui| {
                        for &tool in DrawingTool::ALL {
                            if ui
                                .selectable_label(app.drawing.tool == tool, tool.label())
                                .clicked()
                            {
                                app.drawing.tool = tool;
                                app.canvas_mode = CanvasMode::DrawOverlay;
                            }
                        }
                    });
                    ui.horizontal(|ui| {
                        ui.label("Brush Color:");
                        ui.color_edit_button_srgba_unmultiplied(&mut app.drawing.color);
                    });
                    let mut w_val = app.drawing.width_rel * 1000.0;
                    if ui
                        .add(egui::Slider::new(&mut w_val, 2.0..=50.0).text("Brush Size"))
                        .changed()
                    {
                        app.drawing.width_rel = w_val / 1000.0;
                    }

                    ui.add_space(6.0);
                    let erased_count = props
                        .strokes
                        .iter()
                        .filter(|s| s.disappear_at.is_some())
                        .count();
                    let stroke_summary = if erased_count > 0 {
                        format!(
                            "Strokes in Layer: {} ({} timed-erased)",
                            props.strokes.len(),
                            erased_count
                        )
                    } else {
                        format!("Strokes in Layer: {}", props.strokes.len())
                    };
                    ui.label(stroke_summary);
                    ui.horizontal(|ui| {
                        if is_recording_this {
                            if ui
                                .add_enabled(
                                    !props.strokes.is_empty(),
                                    egui::Button::new("Record Undo Stroke"),
                                )
                                .on_hover_text(
                                    "Records hiding the latest visible stroke at the current playhead time",
                                )
                                .clicked()
                            {
                                record_draw_undo_requested = true;
                            }
                            if ui
                                .add_enabled(
                                    !props.strokes.is_empty(),
                                    egui::Button::new("Record Clear"),
                                )
                                .on_hover_text(
                                    "Records clearing all visible strokes at the current playhead time",
                                )
                                .clicked()
                            {
                                record_draw_clear_requested = true;
                            }
                        } else {
                            if ui
                                .add_enabled(
                                    !props.strokes.is_empty(),
                                    egui::Button::new("Undo Stroke"),
                                )
                                .clicked()
                            {
                                props.strokes.pop();
                                changed = true;
                            }
                            if ui
                                .add_enabled(
                                    !props.strokes.is_empty(),
                                    egui::Button::new("Clear All"),
                                )
                                .clicked()
                            {
                                props.strokes.clear();
                                changed = true;
                            }
                        }
                    });
                }
                ClipContent::Audio { asset_id, audio } | ClipContent::Video { asset_id, audio }
                    if show_audio =>
                {
                    let clip_asset_id = *asset_id;
                    ui.separator();
                    ui.label(egui::RichText::new("Audio Mix Properties").strong());
                    let local_t = (playhead - clip.start_time).clamp(0.0, clip.duration);
                    if ui.checkbox(&mut audio.muted, "Mute Clip Audio").changed() {
                        changed = true;
                    }
                    let (eval_vol, eval_pan) = audio.evaluate_volume_pan(local_t);
                    let mut vol_pct = if audio.keyframes.is_empty() {
                        audio.volume * 100.0
                    } else {
                        eval_vol * 100.0
                    };
                    if ui
                        .add(egui::Slider::new(&mut vol_pct, 0.0..=200.0).text("Volume").suffix("%"))
                        .changed()
                    {
                        audio.volume = vol_pct / 100.0;
                        if !audio.keyframes.is_empty() {
                            audio.upsert_keyframe(
                                local_t,
                                audio.volume,
                                eval_pan,
                                app.default_easing,
                            );
                        }
                        changed = true;
                    }
                    let mut pan_val = if audio.keyframes.is_empty() {
                        audio.pan
                    } else {
                        eval_pan
                    };
                    if ui
                        .add(egui::Slider::new(&mut pan_val, -1.0..=1.0).text("Stereo Pan"))
                        .changed()
                    {
                        audio.pan = pan_val;
                        if !audio.keyframes.is_empty() {
                            audio.upsert_keyframe(
                                local_t,
                                eval_vol,
                                audio.pan,
                                app.default_easing,
                            );
                        }
                        changed = true;
                    }
                    if ui
                        .add(egui::Slider::new(&mut audio.fade_in, 0.0..=5.0).text("Fade In (s)"))
                        .changed()
                    {
                        changed = true;
                    }
                    if ui
                        .add(egui::Slider::new(&mut audio.fade_out, 0.0..=5.0).text("Fade Out (s)"))
                        .changed()
                    {
                        changed = true;
                    }
                    if ui
                        .checkbox(&mut audio.auto_crossfade, "Equal-Power Auto-Crossfade")
                        .on_hover_text("Automatically blends overlapping audio clips on the same track with an equal-power sin/cos curve")
                        .changed()
                    {
                        changed = true;
                    }
                    if ui
                        .checkbox(&mut audio.preserve_pitch, "Preserve Pitch on Speed Change")
                        .on_hover_text("Uses WSOLA granular time-stretching to maintain natural vocal pitch when clip speed != 1.0x")
                        .changed()
                    {
                        changed = true;
                    }

                    // Audio Volume / Pan Envelope Keyframes (Ducking)
                    ui.horizontal(|ui| {
                        if ui
                            .small_button("+ Vol/Pan KF")
                            .on_hover_text("Add volume/pan envelope keyframe at playhead (great for music ducking)")
                            .clicked()
                        {
                            audio.upsert_keyframe(local_t, eval_vol, eval_pan, app.default_easing);
                            changed = true;
                        }
                        if !audio.keyframes.is_empty() {
                            if ui.small_button("Del KF").clicked() {
                                audio.remove_keyframe_near(local_t, 0.15);
                                changed = true;
                            }
                            if ui.small_button("Clear").clicked() {
                                audio.keyframes.clear();
                                changed = true;
                            }
                            ui.label(
                                egui::RichText::new(format!("{} KF", audio.keyframes.len()))
                                    .small()
                                    .color(egui::Color32::from_rgb(120, 235, 165)),
                            );
                        }
                    });

                    // Per-Clip Audio Effects (3-Band EQ, Noise Gate, Compressor)
                    egui::CollapsingHeader::new(
                        egui::RichText::new("Audio Effects (EQ / Gate / Comp)")
                            .small()
                            .strong(),
                    )
                    .default_open(audio.effects.is_active())
                    .show(ui, |ui| {
                        if ui
                            .add(
                                egui::Slider::new(&mut audio.effects.eq_low_db, -12.0..=12.0)
                                    .text("Low EQ")
                                    .suffix(" dB"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut audio.effects.eq_mid_db, -12.0..=12.0)
                                    .text("Mid EQ")
                                    .suffix(" dB"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut audio.effects.eq_high_db, -12.0..=12.0)
                                    .text("High EQ")
                                    .suffix(" dB"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut audio.effects.noise_gate_db, -90.0..=-10.0)
                                    .text("Noise Gate")
                                    .suffix(" dB"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut audio.effects.comp_threshold_db, -40.0..=0.0)
                                    .text("Comp Thresh")
                                    .suffix(" dB"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut audio.effects.comp_ratio, 1.0..=12.0)
                                    .text("Comp Ratio")
                                    .suffix(":1"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        ui.separator();
                        if ui
                            .add(
                                egui::Slider::new(&mut audio.effects.high_pass_hz, 0.0..=800.0)
                                    .text("High-Pass")
                                    .suffix(" Hz"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut audio.effects.low_pass_hz, 0.0..=16000.0)
                                    .text("Low-Pass")
                                    .suffix(" Hz"),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut audio.effects.pitch_semitones, -12.0..=12.0)
                                    .text("Pitch Shift")
                                    .suffix(" st")
                                    .fixed_decimals(1),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut audio.effects.delay_mix, 0.0..=1.0)
                                    .text("Delay Mix")
                                    .fixed_decimals(2),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if audio.effects.delay_mix > 0.01 {
                            if ui
                                .add(
                                    egui::Slider::new(&mut audio.effects.delay_ms, 20.0..=1000.0)
                                        .text("Delay Time")
                                        .suffix(" ms"),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                            if ui
                                .add(
                                    egui::Slider::new(&mut audio.effects.delay_feedback, 0.0..=0.85)
                                        .text("Feedback")
                                        .fixed_decimals(2),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut audio.effects.reverb_mix, 0.0..=1.0)
                                    .text("Reverb Mix")
                                    .fixed_decimals(2),
                            )
                            .changed()
                        {
                            changed = true;
                        }
                        if audio.effects.reverb_mix > 0.01 {
                            if ui
                                .add(
                                    egui::Slider::new(&mut audio.effects.reverb_room, 0.1..=1.0)
                                        .text("Room Size")
                                        .fixed_decimals(2),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                        }

                        // Item 38: Spectral Audio Noise Reduction & Split-Band De-Esser
                        ui.separator();
                        if ui
                            .add(
                                egui::Slider::new(&mut audio.effects.denoise_strength, 0.0..=1.0)
                                    .text("Spectral Denoise")
                                    .fixed_decimals(2),
                            )
                            .on_hover_text("STFT spectral subtraction noise reduction")
                            .changed()
                        {
                            changed = true;
                        }
                        if let Some(abuf) = app.media_cache.audio.get(&clip_asset_id) {
                            ui.horizontal(|ui| {
                                if ui
                                    .small_button("Capture Noise Profile (0.5s)")
                                    .on_hover_text("Samples 0.5s at the playhead as the room-tone noise floor for Spectral Denoise")
                                    .clicked()
                                {
                                    let local_t = (playhead - clip.start_time).clamp(0.0, clip.duration);
                                    let src_t = clip.source_in + local_t;
                                    audio.effects.noise_profile =
                                        capture_noise_profile(abuf, src_t, src_t + 0.5);
                                    if audio.effects.denoise_strength < 0.05 {
                                        audio.effects.denoise_strength = 0.55;
                                    }
                                    changed = true;
                                }
                                if audio.effects.has_noise_profile() {
                                    ui.label(
                                        egui::RichText::new("Profile OK")
                                            .small()
                                            .color(egui::Color32::from_rgb(120, 230, 155)),
                                    );
                                    if ui.small_button("Clr").clicked() {
                                        audio.effects.noise_profile = [0.0; 32];
                                        changed = true;
                                    }
                                }
                            });
                        }
                        if ui
                            .add(
                                egui::Slider::new(&mut audio.effects.deesser_amount, 0.0..=1.0)
                                    .text("De-Esser")
                                    .fixed_decimals(2),
                            )
                            .on_hover_text("Split-band vocal sibilance attenuation")
                            .changed()
                        {
                            changed = true;
                        }
                        if audio.effects.deesser_amount > 0.01 {
                            if ui
                                .add(
                                    egui::Slider::new(
                                        &mut audio.effects.deesser_freq_hz,
                                        4000.0..=10000.0,
                                    )
                                    .text("De-Ess Freq")
                                    .suffix(" Hz"),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                        }
                        if audio.effects.is_active() && ui.small_button("Reset Audio FX").clicked() {
                            audio.effects.reset();
                            changed = true;
                        }
                    });

                    // Smart Audio Tools: Loudness Normalization, Auto-Ducking, Beat Detection & Silence Trim
                    egui::CollapsingHeader::new(
                        egui::RichText::new("Loudness, Auto-Duck, Beats & Silence")
                            .small()
                            .strong()
                            .color(egui::Color32::from_rgb(130, 235, 175)),
                    )
                    .default_open(false)
                    .show(ui, |ui| {
                        if let Some(abuf) = app.media_cache.audio.get(&clip_asset_id) {
                            let stats = analyze_audio_loudness(
                                abuf,
                                clip.source_in,
                                clip.source_in + clip.duration,
                            );
                            ui.label(
                                egui::RichText::new(format!(
                                    "Peak: {:.1} dBFS  |  Est: {:.1} LUFS",
                                    stats.peak_db, stats.approx_lufs
                                ))
                                .small()
                                .weak(),
                            );
                            ui.horizontal_wrapped(|ui| {
                                if ui
                                    .small_button("Normalize -14 LUFS")
                                    .on_hover_text("Set clip volume to streaming loudness standard (-14 LUFS)")
                                    .clicked()
                                {
                                    audio.volume = compute_normalize_gain(stats, -14.0, false);
                                    changed = true;
                                }
                                if ui
                                    .small_button("Peak -1 dB")
                                    .on_hover_text("Normalize peak level to -1.0 dBFS")
                                    .clicked()
                                {
                                    audio.volume = compute_normalize_gain(stats, -1.0, true);
                                    changed = true;
                                }
                            });
                        }

                        ui.add_space(4.0);
                        ui.label(egui::RichText::new("Auto-Duck Under Track:").small());
                        ui.horizontal_wrapped(|ui| {
                            for tr in &app.project.tracks {
                                let has_audio_clips = tr.clips.iter().any(|c| c.has_audio() && c.id != clip_id);
                                if has_audio_clips
                                    && ui
                                        .small_button(format!("Duck: {}", tr.name))
                                        .on_hover_text("Automatically generate smooth ducking keyframes (-12 dB) whenever this track speaks")
                                        .clicked()
                                {
                                    auto_duck_track_req = Some(tr.id);
                                }
                            }
                        });

                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            if ui
                                .small_button("Detect Beats -> Markers")
                                .on_hover_text("Detect rhythmic transients and drop timeline markers on every beat")
                                .clicked()
                            {
                                detect_beats_requested = true;
                            }
                            if ui
                                .small_button("Remove Silence")
                                .on_hover_text("Split and ripple-delete silent pauses (< -38 dB for >= 0.45s)")
                                .clicked()
                            {
                                trim_silence_requested = true;
                            }
                        });
                    });
                }
                ClipContent::Adjustment if show_basic => {
                    ui.separator();
                    ui.colored_label(
                        egui::Color32::from_rgb(245, 200, 110),
                        "Adjustment Layer — applies all Color Grading, Filters, Blend Mode & Masks above to every composited layer underneath it.",
                    );
                }
                ClipContent::Compound(data) if show_basic => {
                    ui.separator();
                    let nested_clips: usize = data.tracks.iter().map(|t| t.clips.len()).sum();
                    ui.label(
                        egui::RichText::new(format!(
                            "Compound Clip (Nested Sequence): {} track(s), {} clip(s), {:.2}s internal",
                            data.tracks.len(),
                            nested_clips,
                            data.internal_duration
                        ))
                        .strong()
                        .color(egui::Color32::from_rgb(135, 220, 255)),
                    );
                    if ui.button("Decompose Back Into Timeline Clips").clicked() {
                        decompose_compound_requested = true;
                    }
                }
                ClipContent::Generator(gen_kind) if show_basic => {
                    ui.separator();
                    ui.label(
                        egui::RichText::new(format!("Generator: {}", gen_kind.label()))
                            .strong()
                            .color(egui::Color32::from_rgb(130, 215, 255)),
                    );
                    match gen_kind {
                        GeneratorKind::SolidColor { color } => {
                            ui.horizontal(|ui| {
                                ui.label("Color:");
                                if ui.color_edit_button_srgba_unmultiplied(color).changed() {
                                    changed = true;
                                }
                            });
                        }
                        GeneratorKind::LinearGradient {
                            start_color,
                            end_color,
                            angle_deg,
                            animate_speed,
                        } => {
                            ui.horizontal(|ui| {
                                ui.label("Start:");
                                if ui.color_edit_button_srgba_unmultiplied(start_color).changed() {
                                    changed = true;
                                }
                                ui.label("End:");
                                if ui.color_edit_button_srgba_unmultiplied(end_color).changed() {
                                    changed = true;
                                }
                            });
                            if ui.add(egui::Slider::new(angle_deg, 0.0..=360.0).text("Angle°")).changed() {
                                changed = true;
                            }
                            if ui.add(egui::Slider::new(animate_speed, -120.0..=120.0).text("Spin °/s")).changed() {
                                changed = true;
                            }
                        }
                        GeneratorKind::Shape {
                            shape_kind,
                            fill_color,
                            stroke_color,
                            stroke_width_rel,
                            corner_radius,
                        } => {
                            egui::ComboBox::from_id_salt("gen_shape_kind")
                                .selected_text(shape_kind.label())
                                .show_ui(ui, |ui| {
                                    for &sk in GeneratorShapeKind::ALL {
                                        if ui.selectable_value(shape_kind, sk, sk.label()).clicked() {
                                            changed = true;
                                        }
                                    }
                                });
                            ui.horizontal(|ui| {
                                ui.label("Fill:");
                                if ui.color_edit_button_srgba_unmultiplied(fill_color).changed() {
                                    changed = true;
                                }
                                ui.label("Stroke:");
                                if ui.color_edit_button_srgba_unmultiplied(stroke_color).changed() {
                                    changed = true;
                                }
                            });
                            if ui.add(egui::Slider::new(stroke_width_rel, 0.0..=0.08).text("Stroke W")).changed() {
                                changed = true;
                            }
                            if *shape_kind == GeneratorShapeKind::Rectangle
                                && ui.add(egui::Slider::new(corner_radius, 0.0..=0.4).text("Corners")).changed()
                            {
                                changed = true;
                            }
                        }
                        GeneratorKind::CountdownTimer {
                            start_seconds,
                            count_up,
                            color,
                            bg_color,
                            font_size_rel,
                        } => {
                            if ui.add(egui::DragValue::new(start_seconds).speed(0.5).range(0.0..=3600.0).prefix("Start: ").suffix("s")).changed() {
                                changed = true;
                            }
                            if ui.checkbox(count_up, "Count Up (Stopwatch)").changed() {
                                changed = true;
                            }
                            ui.horizontal(|ui| {
                                ui.label("Text:");
                                if ui.color_edit_button_srgba_unmultiplied(color).changed() {
                                    changed = true;
                                }
                                ui.label("Box:");
                                if ui.color_edit_button_srgba_unmultiplied(bg_color).changed() {
                                    changed = true;
                                }
                            });
                            if ui.add(egui::Slider::new(font_size_rel, 0.04..=0.30).text("Size")).changed() {
                                changed = true;
                            }
                        }
                        GeneratorKind::AudioVisualizer {
                            bar_count,
                            color_low,
                            color_high,
                            style,
                        } => {
                            egui::ComboBox::from_id_salt("gen_viz_style")
                                .selected_text(style.label())
                                .show_ui(ui, |ui| {
                                    for &st in VisualizerStyle::ALL {
                                        if ui.selectable_value(style, st, st.label()).clicked() {
                                            changed = true;
                                        }
                                    }
                                });
                            if ui.add(egui::Slider::new(bar_count, 8..=64).text("Bars")).changed() {
                                changed = true;
                            }
                            ui.horizontal(|ui| {
                                ui.label("Low:");
                                if ui.color_edit_button_srgba_unmultiplied(color_low).changed() {
                                    changed = true;
                                }
                                ui.label("High:");
                                if ui.color_edit_button_srgba_unmultiplied(color_high).changed() {
                                    changed = true;
                                }
                            });
                        }
                    }
                }
                ClipContent::Multicam(mc) if show_basic => {
                    ui.separator();
                    ui.label(
                        egui::RichText::new(format!(
                            "Multicam Clip ({} angles, {} cuts)",
                            mc.angles.len(),
                            mc.cuts.len()
                        ))
                        .strong()
                        .color(egui::Color32::from_rgb(255, 175, 110)),
                    );
                    ui.label(
                        egui::RichText::new("Press keys 1–4 during playback to switch camera angles live!")
                            .small()
                            .weak(),
                    );
                    ui.horizontal(|ui| {
                        if ui
                            .checkbox(&mut app.multicam_grid_preview, "2×2 Angle Grid")
                            .changed()
                        {
                            changed = true;
                        }
                        if ui.small_button("Auto-Sync Audio").clicked() {
                            auto_sync_multicam_req = true;
                        }
                    });
                    let local_t = (playhead - clip.start_time).clamp(0.0, clip.duration);
                    let active_ang = mc.angle_at(local_t);
                    let mut cut_to_angle: Option<usize> = None;
                    for (ai, ang) in mc.angles.iter_mut().enumerate() {
                        ui.horizontal(|ui| {
                            if ui
                                .selectable_label(active_ang == ai, format!("[{}] {}", ai + 1, ang.label))
                                .clicked()
                            {
                                cut_to_angle = Some(ai);
                            }
                            if ui
                                .add(
                                    egui::DragValue::new(&mut ang.sync_offset_secs)
                                        .speed(0.02)
                                        .suffix("s"),
                                )
                                .on_hover_text("Camera sync offset in seconds")
                                .changed()
                            {
                                changed = true;
                            }
                        });
                    }
                    if let Some(ai) = cut_to_angle {
                        mc.record_cut(local_t, ai);
                        changed = true;
                    }
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Audio Source:").small());
                        for ai in 0..mc.angles.len() {
                            if ui
                                .selectable_value(&mut mc.active_audio_angle, ai, format!("Cam {}", ai + 1))
                                .clicked()
                            {
                                changed = true;
                            }
                        }
                    });
                }
                _ => {}
            }
        });

    if changed {
        if let Some((_, target)) = app.project.find_clip_mut(clip_id) {
            *target = clip;
        }
        app.dirty_preview = true;
    }
    if let Some(t) = seek_to_time {
        app.seek(t);
    }
    if split_requested {
        app.push_undo();
        if let Some(new_id) = app.project.split_clip(clip_id, app.playhead) {
            app.select_single_clip(new_id);
            app.mark_dirty();
        }
    }
    if freeze_frame_requested {
        app.insert_freeze_frame_for_clip(clip_id, 2.0);
    }
    if detach_audio_requested {
        app.detach_audio_selected(clip_id);
    }
    if decompose_compound_requested {
        app.decompose_selected_compound(clip_id);
    }
    if let Some(dialogue_tid) = auto_duck_track_req {
        app.push_undo();
        let n = generate_auto_ducking_keyframes(
            &mut app.project,
            &app.media_cache,
            clip_id,
            dialogue_tid,
            -12.0,
            -32.0,
            0.18,
            0.40,
        );
        app.mark_dirty();
        app.status_toast = if n > 0 {
            format!("Auto-ducked music clip with {n} volume envelope keyframe(s).")
        } else {
            "No active dialogue above threshold found on selected track.".into()
        };
    }
    if detect_beats_requested {
        if let Some((c_start, c_src_in, c_dur, aid)) =
            app.project.find_clip(clip_id).and_then(|(_, c)| {
                let aid = match &c.content {
                    ClipContent::Audio { asset_id, .. } | ClipContent::Video { asset_id, .. } => {
                        *asset_id
                    }
                    _ => return None,
                };
                Some((c.start_time, c.source_in, c.duration, aid))
            })
        {
            if let Some(abuf) = app.media_cache.audio.get(&aid) {
                let beats = detect_audio_beats(abuf, c_src_in, c_dur, 0.55);
                if !beats.is_empty() {
                    app.push_undo();
                    for (idx, b) in beats.iter().enumerate() {
                        app.project.add_marker(
                            c_start + *b,
                            format!("Beat {}", idx + 1),
                            Some([96, 178, 255]),
                        );
                    }
                    app.status_toast = format!("Detected {} beat(s) and added timeline markers.", beats.len());
                } else {
                    app.status_toast = "No strong rhythmic beats detected in clip.".into();
                }
            }
        }
    }
    if trim_silence_requested {
        app.push_undo();
        let removed = trim_silence_from_clip(&mut app.project, &app.media_cache, clip_id, -38.0, 0.45);
        app.mark_dirty();
        app.status_toast = if removed > 0 {
            format!("Removed {removed} silent gap(s) via ripple split.")
        } else {
            "No silent gaps (< -38 dB for >= 0.45s) found.".into()
        };
    }
    if run_motion_track_requested {
        let cfg = MotionTrackConfig {
            start_norm: app.motion_track_point,
            ..MotionTrackConfig::default()
        };
        let samples = track_point_in_video(&app.project, &app.media_cache, clip_id, cfg);
        let n = samples.len();
        app.last_tracked_path = samples;
        app.motion_track_pick_mode = false;
        app.status_toast = format!("2D Motion Tracker completed: {n} tracked samples ready to pin.");
    }
    if let Some(target_cid) = bake_track_target_req {
        app.push_undo();
        let path = app.last_tracked_path.clone();
        let baked = apply_tracked_path_to_clip(&mut app.project, target_cid, &path, false);
        app.mark_dirty();
        app.status_toast = format!("Pinned overlay with {baked} tracked motion keyframe(s).");
    }
    if detect_cuts_markers_req || auto_split_cuts_req {
        if let Some((c_start, c_src_in, c_dur, aid)) =
            app.project.find_clip(clip_id).and_then(|(_, c)| {
                if let ClipContent::Video { asset_id, .. } = &c.content {
                    Some((c.start_time, c.source_in, c.duration, *asset_id))
                } else {
                    None
                }
            })
        {
            if let Some(asset) = app.project.get_asset(aid).cloned() {
                let cuts = detect_scene_cuts(&asset, &app.media_cache, c_src_in, c_dur, 0.55);
                if cuts.is_empty() {
                    app.status_toast = "No strong scene cuts detected in clip.".into();
                } else {
                    app.push_undo();
                    let abs_cuts: Vec<f64> = cuts.iter().map(|t| c_start + *t).collect();
                    if auto_split_cuts_req {
                        let created = app.project.split_clip_at_times(clip_id, &abs_cuts);
                        app.mark_dirty();
                        app.status_toast = format!(
                            "Auto-split video at {} scene cut(s) into {} shot(s).",
                            abs_cuts.len(),
                            created.len() + 1
                        );
                    } else {
                        for (idx, t) in abs_cuts.iter().enumerate() {
                            app.project.add_marker(*t, format!("Cut {}", idx + 1), Some([240, 108, 128]));
                        }
                        app.status_toast = format!("Detected {} scene cut(s) and added markers.", abs_cuts.len());
                    }
                }
            }
        }
    }
    if auto_sync_multicam_req {
        app.auto_sync_multicam(clip_id);
    }
    if run_stabilize_req {
        let (smoothness, max_zoom) = app
            .project
            .find_clip(clip_id)
            .map(|(_, c)| (c.stabilization.smoothness, c.stabilization.max_zoom))
            .unwrap_or((0.5, 1.2));
        let stab = analyze_video_stabilization(
            &app.project,
            &app.media_cache,
            clip_id,
            smoothness,
            max_zoom,
            12.0,
        );
        let n = stab.samples.len();
        app.push_undo();
        if let Some((_, c)) = app.project.find_clip_mut(clip_id) {
            c.stabilization = stab;
        }
        app.mark_dirty();
        app.status_toast = format!("Video Stabilization complete ({n} smoothed camera samples).");
    }
    if let Some(target_aspect) = run_auto_reframe_clip_req {
        app.push_undo();
        let cfg = ReframeConfig {
            target_aspect,
            ..ReframeConfig::default()
        };
        let cache = std::sync::Arc::clone(&app.media_cache);
        let kfs = apply_auto_reframe_to_clip(&mut app.project, &cache, clip_id, cfg);
        app.mark_dirty();
        app.status_toast = format!(
            "Auto-Reframed clip to {} ({kfs} pan keyframes).",
            target_aspect.label()
        );
    }
    if delete_requested {
        app.push_undo();
        app.project.delete_clip(clip_id);
        app.clear_selection();
        app.mark_dirty();
    }
    if start_mouse_track_requested {
        app.start_mouse_tracking(clip_id);
    }
    if stop_mouse_track_requested {
        app.stop_mouse_tracking();
    }
    if start_draw_record_requested {
        app.start_drawing_recording(Some(clip_id));
    }
    if stop_draw_record_requested {
        app.stop_drawing_recording();
    }
    if record_draw_undo_requested {
        app.record_drawing_undo_op();
    }
    if record_draw_clear_requested {
        app.record_drawing_clear_op();
    }
    if let Some(kind) = add_effect_req {
        app.add_effect_to_clip(clip_id, kind);
    }
    if let Some(preset) = apply_preset_req {
        app.apply_effect_preset_to_clip(clip_id, preset);
    }
    if clear_effects_req {
        app.clear_clip_effects(clip_id);
    }
    if toggle_chroma_picker {
        if app.chroma_picker_clip == Some(clip_id) {
            app.chroma_picker_clip = None;
            app.status_toast = "Cancelled Chroma Key eyedropper.".into();
        } else {
            if app.mouse_recorder.active {
                app.stop_mouse_tracking();
            }
            if app.drawing_recorder.active {
                app.stop_drawing_recording();
            }
            app.canvas_mode = CanvasMode::SelectAndMove;
            app.chroma_picker_clip = Some(clip_id);
            app.status_toast =
                "Eyedropper active: click on the preview canvas to pick the Chroma Key color."
                    .into();
        }
    }
}

fn show_video_effect_params(ui: &mut egui::Ui, effect: &mut VideoEffect) -> bool {
    let mut changed = false;
    let id_base = effect.id;

    match &mut effect.params {
        VideoEffectParams::BrightnessContrast {
            brightness,
            contrast,
        } => {
            egui::Grid::new(("fx_bc", id_base))
                .num_columns(2)
                .spacing([6.0, 3.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Brightness:").small());
                    if ui
                        .add(egui::Slider::new(brightness, -1.0..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Contrast:").small());
                    if ui
                        .add(egui::Slider::new(contrast, -1.0..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                });
        }
        VideoEffectParams::ExposureGamma { exposure, gamma } => {
            egui::Grid::new(("fx_eg", id_base))
                .num_columns(2)
                .spacing([6.0, 3.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Exposure:").small());
                    if ui
                        .add(
                            egui::Slider::new(exposure, -2.0..=2.0)
                                .suffix(" EV")
                                .fixed_decimals(2),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Gamma:").small());
                    if ui
                        .add(egui::Slider::new(gamma, 0.20..=3.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                });
        }
        VideoEffectParams::HueSaturation {
            hue_deg,
            saturation,
            lightness,
        } => {
            egui::Grid::new(("fx_hsl", id_base))
                .num_columns(2)
                .spacing([6.0, 3.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Hue:").small());
                    if ui
                        .add(
                            egui::Slider::new(hue_deg, -180.0..=180.0)
                                .suffix("°")
                                .fixed_decimals(0),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Saturation:").small());
                    if ui
                        .add(egui::Slider::new(saturation, -1.0..=2.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Lightness:").small());
                    if ui
                        .add(egui::Slider::new(lightness, -1.0..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                });
        }
        VideoEffectParams::ColorBalance {
            temperature,
            tint,
            vibrance,
        } => {
            egui::Grid::new(("fx_cb", id_base))
                .num_columns(2)
                .spacing([6.0, 3.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Temp:").small());
                    if ui
                        .add(egui::Slider::new(temperature, -1.0..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Tint:").small());
                    if ui
                        .add(egui::Slider::new(tint, -1.0..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Vibrance:").small());
                    if ui
                        .add(egui::Slider::new(vibrance, -1.0..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                });
        }
        VideoEffectParams::RgbChannels { red, green, blue } => {
            egui::Grid::new(("fx_rgb", id_base))
                .num_columns(2)
                .spacing([6.0, 3.0])
                .show(ui, |ui| {
                    ui.label(
                        egui::RichText::new("Red:")
                            .small()
                            .color(egui::Color32::from_rgb(255, 120, 120)),
                    );
                    if ui
                        .add(egui::Slider::new(red, 0.0..=2.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(
                        egui::RichText::new("Green:")
                            .small()
                            .color(egui::Color32::from_rgb(120, 240, 145)),
                    );
                    if ui
                        .add(egui::Slider::new(green, 0.0..=2.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(
                        egui::RichText::new("Blue:")
                            .small()
                            .color(egui::Color32::from_rgb(120, 175, 255)),
                    );
                    if ui
                        .add(egui::Slider::new(blue, 0.0..=2.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                });
        }
        VideoEffectParams::ColorWheels {
            lift,
            gamma,
            gain,
            master_lift,
            master_gamma,
            master_gain,
            saturation,
        } => {
            ui.columns(3, |cols| {
                if draw_color_wheel(&mut cols[0], ("wheel_lift", id_base), "Lift", lift) {
                    changed = true;
                }
                if draw_color_wheel(&mut cols[1], ("wheel_gamma", id_base), "Gamma", gamma) {
                    changed = true;
                }
                if draw_color_wheel(&mut cols[2], ("wheel_gain", id_base), "Gain", gain) {
                    changed = true;
                }
            });
            egui::Grid::new(("fx_cw_masters", id_base))
                .num_columns(2)
                .spacing([6.0, 3.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Lift Y:").small());
                    if ui.add(egui::Slider::new(master_lift, -0.5..=0.5).fixed_decimals(2)).changed() {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Gamma Y:").small());
                    if ui.add(egui::Slider::new(master_gamma, -0.5..=0.5).fixed_decimals(2)).changed() {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Gain Y:").small());
                    if ui.add(egui::Slider::new(master_gain, -0.5..=0.8).fixed_decimals(2)).changed() {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Saturation:").small());
                    if ui.add(egui::Slider::new(saturation, 0.0..=2.0).fixed_decimals(2)).changed() {
                        changed = true;
                    }
                    ui.end_row();
                });
        }
        VideoEffectParams::RgbCurves {
            luma,
            red,
            green,
            blue,
        } => {
            let chan_id = ui.id().with(("curve_chan", id_base));
            let mut active_chan: usize = ui.data_mut(|d| *d.get_temp_mut_or_default(chan_id));
            ui.horizontal(|ui| {
                for (i, lbl) in [(0, "Luma"), (1, "R"), (2, "G"), (3, "B")] {
                    if ui.selectable_label(active_chan == i, lbl).clicked() {
                        active_chan = i;
                    }
                }
                if ui.small_button("S-Curve").clicked() {
                    let s = [0.0, 0.18, 0.5, 0.82, 1.0];
                    match active_chan {
                        0 => *luma = s,
                        1 => *red = s,
                        2 => *green = s,
                        _ => *blue = s,
                    }
                    changed = true;
                }
                if ui.small_button("Flat").clicked() {
                    let flat = [0.0, 0.25, 0.5, 0.75, 1.0];
                    match active_chan {
                        0 => *luma = flat,
                        1 => *red = flat,
                        2 => *green = flat,
                        _ => *blue = flat,
                    }
                    changed = true;
                }
            });
            ui.data_mut(|d| d.insert_temp(chan_id, active_chan));
            let (pts, col) = match active_chan {
                1 => (red, egui::Color32::from_rgb(245, 95, 95)),
                2 => (green, egui::Color32::from_rgb(90, 235, 130)),
                3 => (blue, egui::Color32::from_rgb(95, 165, 255)),
                _ => (luma, egui::Color32::from_rgb(235, 238, 245)),
            };
            if draw_curve_editor(ui, ("curve_plot", id_base, active_chan), pts, col) {
                changed = true;
            }
        }
        VideoEffectParams::Lut3D { name, size, table } => {
            ui.label(
                egui::RichText::new(format!("Active LUT: {name} ({size}³)"))
                    .small()
                    .color(egui::Color32::from_rgb(155, 225, 255)),
            );
            ui.horizontal_wrapped(|ui| {
                for &preset in LutPreset::ALL {
                    if ui.small_button(preset.label()).clicked() {
                        let (n, sz, tbl) = preset.generate_lut(9);
                        *name = n;
                        *size = sz;
                        *table = tbl;
                        changed = true;
                    }
                }
            });
            #[cfg(not(target_arch = "wasm32"))]
            if ui.small_button("Load .cube 3D LUT File...").clicked() {
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("3D LUT (.cube)", &["cube"])
                    .pick_file()
                {
                    if let Ok(text) = std::fs::read_to_string(&path) {
                        if let Ok((n, sz, tbl)) = parse_cube_lut(&text) {
                            *name = n;
                            *size = sz;
                            *table = tbl;
                            changed = true;
                        }
                    }
                }
            }
        }
        VideoEffectParams::Grayscale | VideoEffectParams::Sepia | VideoEffectParams::Invert => {}
        VideoEffectParams::ColorTint { color } => {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Tint Color:").small());
                if ui.color_edit_button_srgb(color).changed() {
                    changed = true;
                }
            });
        }
        VideoEffectParams::Duotone {
            shadow_color,
            highlight_color,
        } => {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Shadows:").small());
                if ui.color_edit_button_srgb(shadow_color).changed() {
                    changed = true;
                }
                ui.label(egui::RichText::new("Highlights:").small());
                if ui.color_edit_button_srgb(highlight_color).changed() {
                    changed = true;
                }
            });
        }
        VideoEffectParams::GaussianBlur { radius } => {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Radius:").small());
                if ui
                    .add(egui::Slider::new(radius, 0.0..=1.0).fixed_decimals(2))
                    .changed()
                {
                    changed = true;
                }
            });
        }
        VideoEffectParams::Sharpen { amount, radius } => {
            egui::Grid::new(("fx_sharp", id_base))
                .num_columns(2)
                .spacing([6.0, 3.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Amount:").small());
                    if ui
                        .add(egui::Slider::new(amount, 0.0..=2.5).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Radius:").small());
                    if ui
                        .add(egui::Slider::new(radius, 0.05..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                });
        }
        VideoEffectParams::BloomGlow {
            threshold,
            intensity,
            radius,
        } => {
            egui::Grid::new(("fx_bloom", id_base))
                .num_columns(2)
                .spacing([6.0, 3.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Threshold:").small());
                    if ui
                        .add(egui::Slider::new(threshold, 0.05..=0.95).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Intensity:").small());
                    if ui
                        .add(egui::Slider::new(intensity, 0.0..=2.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Spread:").small());
                    if ui
                        .add(egui::Slider::new(radius, 0.05..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                });
        }
        VideoEffectParams::Vignette {
            intensity,
            radius,
            softness,
        } => {
            egui::Grid::new(("fx_vig", id_base))
                .num_columns(2)
                .spacing([6.0, 3.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Strength:").small());
                    if ui
                        .add(egui::Slider::new(intensity, 0.0..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Radius:").small());
                    if ui
                        .add(egui::Slider::new(radius, 0.1..=1.2).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Softness:").small());
                    if ui
                        .add(egui::Slider::new(softness, 0.05..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                });
        }
        VideoEffectParams::Pixelate { block_size } => {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Block Size:").small());
                if ui
                    .add(egui::Slider::new(block_size, 0.02..=1.0).fixed_decimals(2))
                    .changed()
                {
                    changed = true;
                }
            });
        }
        VideoEffectParams::Posterize { levels } => {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Levels:").small());
                if ui.add(egui::Slider::new(levels, 2..=16)).changed() {
                    changed = true;
                }
            });
        }
        VideoEffectParams::Solarize { threshold } => {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Threshold:").small());
                if ui
                    .add(egui::Slider::new(threshold, 0.0..=1.0).fixed_decimals(2))
                    .changed()
                {
                    changed = true;
                }
            });
        }
        VideoEffectParams::EdgeDetect { strength, overlay } => {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Strength:").small());
                if ui
                    .add(egui::Slider::new(strength, 0.1..=3.0).fixed_decimals(2))
                    .changed()
                {
                    changed = true;
                }
            });
            if ui
                .checkbox(overlay, "Comic Ink Overlay (keep fill colors)")
                .changed()
            {
                changed = true;
            }
        }
        VideoEffectParams::Emboss { strength } => {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Strength:").small());
                if ui
                    .add(egui::Slider::new(strength, 0.1..=3.0).fixed_decimals(2))
                    .changed()
                {
                    changed = true;
                }
            });
        }
        VideoEffectParams::FilmGrain {
            amount,
            monochrome,
            animated,
        } => {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Amount:").small());
                if ui
                    .add(egui::Slider::new(amount, 0.0..=1.0).fixed_decimals(2))
                    .changed()
                {
                    changed = true;
                }
            });
            ui.horizontal(|ui| {
                if ui.checkbox(monochrome, "Monochrome").changed() {
                    changed = true;
                }
                if ui.checkbox(animated, "Animated").changed() {
                    changed = true;
                }
            });
        }
        VideoEffectParams::CrtScanlines {
            intensity,
            density,
            curvature,
        } => {
            egui::Grid::new(("fx_crt", id_base))
                .num_columns(2)
                .spacing([6.0, 3.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Intensity:").small());
                    if ui
                        .add(egui::Slider::new(intensity, 0.0..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Density:").small());
                    if ui
                        .add(egui::Slider::new(density, 0.1..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Curvature:").small());
                    if ui
                        .add(egui::Slider::new(curvature, 0.0..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                });
        }
        VideoEffectParams::ChromaticAberration { offset, angle_deg } => {
            egui::Grid::new(("fx_ca", id_base))
                .num_columns(2)
                .spacing([6.0, 3.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Offset:").small());
                    if ui
                        .add(egui::Slider::new(offset, 0.0..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Angle:").small());
                    if ui
                        .add(
                            egui::Slider::new(angle_deg, 0.0..=360.0)
                                .suffix("°")
                                .fixed_decimals(0),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                });
        }
        VideoEffectParams::VhsGlitch {
            intensity,
            speed,
            color_bleed,
        } => {
            egui::Grid::new(("fx_vhs", id_base))
                .num_columns(2)
                .spacing([6.0, 3.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Intensity:").small());
                    if ui
                        .add(egui::Slider::new(intensity, 0.0..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Speed:").small());
                    if ui
                        .add(
                            egui::Slider::new(speed, 0.1..=4.0)
                                .suffix("x")
                                .fixed_decimals(2),
                        )
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Color Bleed:").small());
                    if ui
                        .add(egui::Slider::new(color_bleed, 0.0..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                });
        }
        VideoEffectParams::Flip {
            horizontal,
            vertical,
        } => {
            ui.horizontal(|ui| {
                if ui.checkbox(horizontal, "Horizontal").changed() {
                    changed = true;
                }
                if ui.checkbox(vertical, "Vertical").changed() {
                    changed = true;
                }
            });
        }
        VideoEffectParams::Mirror { mode } => {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Mode:").small());
                egui::ComboBox::from_id_salt(("fx_mirror", id_base))
                    .selected_text(mode.label())
                    .width(145.0)
                    .show_ui(ui, |ui| {
                        for &m in MirrorMode::ALL {
                            if ui.selectable_value(mode, m, m.label()).clicked() {
                                changed = true;
                            }
                        }
                    });
            });
        }
        VideoEffectParams::WaveRipple {
            amplitude,
            frequency,
            speed,
        } => {
            egui::Grid::new(("fx_wave", id_base))
                .num_columns(2)
                .spacing([6.0, 3.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Amplitude:").small());
                    if ui
                        .add(egui::Slider::new(amplitude, 0.0..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Frequency:").small());
                    if ui
                        .add(egui::Slider::new(frequency, 1.0..=24.0).fixed_decimals(1))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Speed:").small());
                    if ui
                        .add(egui::Slider::new(speed, 0.0..=6.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                });
        }
        VideoEffectParams::Swirl { strength, radius } => {
            egui::Grid::new(("fx_swirl", id_base))
                .num_columns(2)
                .spacing([6.0, 3.0])
                .show(ui, |ui| {
                    ui.label(egui::RichText::new("Twist:").small());
                    if ui
                        .add(egui::Slider::new(strength, -1.0..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                    ui.label(egui::RichText::new("Radius:").small());
                    if ui
                        .add(egui::Slider::new(radius, 0.1..=1.0).fixed_decimals(2))
                        .changed()
                    {
                        changed = true;
                    }
                    ui.end_row();
                });
        }
        VideoEffectParams::Fisheye { strength } => {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Strength:").small());
                if ui
                    .add(egui::Slider::new(strength, -1.0..=1.0).fixed_decimals(2))
                    .changed()
                {
                    changed = true;
                }
            });
        }
    }

    changed
}

fn show_transition_editor(
    ui: &mut egui::Ui,
    title: &str,
    id_prefix: &str,
    tr: &mut ClipTransition,
    clip_duration: f64,
) -> bool {
    let mut changed = false;
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new(title).small().strong());
        egui::ComboBox::from_id_salt(format!("{id_prefix}_kind"))
            .selected_text(tr.kind.label())
            .width(155.0)
            .show_ui(ui, |ui| {
                let mut last_cat = "";
                for &kind in TransitionKind::ALL {
                    let cat = kind.category();
                    if cat != last_cat && !last_cat.is_empty() {
                        ui.separator();
                    }
                    if cat != last_cat && kind != TransitionKind::None {
                        ui.label(egui::RichText::new(cat).small().weak());
                    }
                    last_cat = cat;
                    if ui.selectable_value(&mut tr.kind, kind, kind.label()).clicked() {
                        if kind != TransitionKind::None && tr.duration < 0.05 {
                            tr.duration = 0.75;
                        }
                        changed = true;
                    }
                }
            });
    });

    if tr.kind.is_active() {
        let max_dur = clip_duration.max(0.2).min(5.0);
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Dur:").small());
            if ui
                .add(
                    egui::Slider::new(&mut tr.duration, 0.05..=max_dur)
                        .suffix("s")
                        .fixed_decimals(2),
                )
                .changed()
            {
                changed = true;
            }
        });
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Ease:").small());
            egui::ComboBox::from_id_salt(format!("{id_prefix}_ease"))
                .selected_text(tr.easing.label())
                .width(120.0)
                .show_ui(ui, |ui| {
                    for &e in TRANSITION_EASINGS {
                        if ui.selectable_value(&mut tr.easing, e, e.label()).clicked() {
                            changed = true;
                        }
                    }
                });
        });
    }

    changed
}

fn show_scene_group_inspector(app: &mut EditorApp, ui: &mut egui::Ui, group_id: SceneGroupId) {
    let Some(group_snapshot) = app.project.get_scene_group(group_id).cloned() else {
        app.selected_scene_group = None;
        return;
    };
    let mut group = group_snapshot;
    let mut changed = false;
    let mut dirty_visuals = false;
    let mut ungroup_req = false;
    let mut delete_req = false;
    let mut add_track_req: Option<TrackKind> = None;
    let mut assign_track_req: Option<(u64, Option<SceneGroupId>)> = None;
    let mut shift_req: f64 = 0.0;
    let mut batch_transition_req: Option<TransitionKind> = None;
    let mut batch_effect_preset_req: Option<Option<EffectPreset>> = None;

    let bounds = app.project.scene_group_bounds(group_id);
    let tracks_in_group: Vec<(u64, String, TrackKind, usize)> = app
        .project
        .tracks
        .iter()
        .filter(|t| t.scene_group_id == Some(group_id))
        .map(|t| (t.id, t.name.clone(), t.kind, t.clips.len()))
        .collect();
    let ungrouped_tracks: Vec<(u64, String, TrackKind)> = app
        .project
        .tracks
        .iter()
        .filter(|t| t.scene_group_id.is_none())
        .map(|t| (t.id, t.name.clone(), t.kind))
        .collect();

    egui::ScrollArea::vertical()
        .id_salt("scene_group_inspector_scroll")
        .show(ui, |ui| {
            ui.label(
                egui::RichText::new("Scene Group")
                    .strong()
                    .color(egui::Color32::from_rgb(
                        group.color[0],
                        group.color[1],
                        group.color[2],
                    )),
            );
            ui.add_space(4.0);

            ui.horizontal(|ui| {
                ui.label("Name:");
                if ui.text_edit_singleline(&mut group.name).changed() {
                    changed = true;
                }
            });

            ui.horizontal(|ui| {
                ui.label("Color:");
                if ui.color_edit_button_srgb(&mut group.color).changed() {
                    changed = true;
                }
                for &swatch in SCENE_GROUP_PALETTE {
                    let c = egui::Color32::from_rgb(swatch[0], swatch[1], swatch[2]);
                    let (rect, resp) =
                        ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::click());
                    ui.painter().rect_filled(rect, 3.0, c);
                    if resp.clicked() {
                        group.color = swatch;
                        changed = true;
                    }
                }
            });

            ui.horizontal(|ui| {
                if ui.checkbox(&mut group.collapsed, "Collapsed").changed() {
                    changed = true;
                }
                if ui.checkbox(&mut group.hidden, "Hidden").changed() {
                    changed = true;
                    dirty_visuals = true;
                }
            });
            ui.horizontal(|ui| {
                if ui.checkbox(&mut group.muted, "Muted").changed() {
                    changed = true;
                }
                if ui.checkbox(&mut group.locked, "Locked").changed() {
                    changed = true;
                }
            });

            ui.separator();
            ui.label(egui::RichText::new("Scene Overview").strong());
            if let Some((min_s, max_e, clip_count)) = bounds {
                ui.label(format!(
                    "Tracks: {}  ·  Clips: {}",
                    tracks_in_group.len(),
                    clip_count
                ));
                ui.label(format!(
                    "Range: {:.2}s – {:.2}s  ({:.2}s)",
                    min_s,
                    max_e,
                    (max_e - min_s).max(0.0)
                ));
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.label("Shift Scene:");
                    for (lbl, dt) in [("-1s", -1.0), ("-0.5s", -0.5), ("+0.5s", 0.5), ("+1s", 1.0)]
                    {
                        if ui
                            .add_enabled(!group.locked, egui::Button::new(lbl).small())
                            .clicked()
                        {
                            shift_req = dt;
                        }
                    }
                });
            } else {
                ui.label(
                    egui::RichText::new("No clips in this scene group yet.")
                        .small()
                        .weak(),
                );
            }

            ui.separator();
            ui.label(egui::RichText::new("Tracks in Scene").strong());
            ui.horizontal(|ui| {
                if ui.small_button("+ Video Track").clicked() {
                    add_track_req = Some(TrackKind::Video);
                }
                if ui.small_button("+ Audio Track").clicked() {
                    add_track_req = Some(TrackKind::Audio);
                }
            });
            ui.add_space(4.0);
            if tracks_in_group.is_empty() {
                ui.label(egui::RichText::new("No tracks assigned.").small().weak());
            } else {
                for (tid, tname, tkind, ccount) in &tracks_in_group {
                    ui.horizontal(|ui| {
                        let tag = if *tkind == TrackKind::Video { "V" } else { "A" };
                        ui.label(egui::RichText::new(tag).small().strong());
                        ui.label(format!("{tname} ({ccount})"));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .small_button("Remove")
                                .on_hover_text("Remove track from scene group")
                                .clicked()
                            {
                                assign_track_req = Some((*tid, None));
                            }
                        });
                    });
                }
            }

            if !ungrouped_tracks.is_empty() {
                ui.add_space(6.0);
                ui.label(egui::RichText::new("Add Ungrouped Track:").small().weak());
                for (tid, tname, tkind) in &ungrouped_tracks {
                    ui.horizontal(|ui| {
                        let tag = if *tkind == TrackKind::Video { "V" } else { "A" };
                        ui.label(egui::RichText::new(tag).small().weak());
                        ui.label(egui::RichText::new(tname).small());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("+ Add").clicked() {
                                assign_track_req = Some((*tid, Some(group_id)));
                            }
                        });
                    });
                }
            }

            ui.separator();
            ui.label(egui::RichText::new("Batch Scene Transitions").strong());
            ui.label(
                egui::RichText::new("Apply a transition-in to all visual clips in this scene:")
                    .small()
                    .weak(),
            );
            ui.horizontal_wrapped(|ui| {
                for kind in [
                    TransitionKind::CrossDissolve,
                    TransitionKind::DipToBlack,
                    TransitionKind::WipeRight,
                    TransitionKind::SlideLeft,
                    TransitionKind::ZoomIn,
                    TransitionKind::IrisCircle,
                    TransitionKind::Glitch,
                    TransitionKind::None,
                ] {
                    if ui.small_button(kind.short_label()).clicked() {
                        batch_transition_req = Some(kind);
                    }
                }
            });

            ui.separator();
            ui.label(egui::RichText::new("Batch Scene Video Looks").strong());
            ui.label(
                egui::RichText::new("Apply a filter preset to all visual clips in this scene:")
                    .small()
                    .weak(),
            );
            ui.horizontal_wrapped(|ui| {
                for &preset in EffectPreset::ALL {
                    if ui
                        .small_button(preset.label())
                        .on_hover_text(preset.description())
                        .clicked()
                    {
                        batch_effect_preset_req = Some(Some(preset));
                    }
                }
                if ui.small_button("Clear FX").clicked() {
                    batch_effect_preset_req = Some(None);
                }
            });

            ui.separator();
            ui.horizontal(|ui| {
                if ui.button("Ungroup (Keep Tracks)").clicked() {
                    ungroup_req = true;
                }
                if ui
                    .button(
                        egui::RichText::new("Delete Scene")
                            .color(egui::Color32::from_rgb(255, 110, 110)),
                    )
                    .clicked()
                {
                    delete_req = true;
                }
            });
        });

    if changed {
        if let Some(target) = app.project.get_scene_group_mut(group_id) {
            *target = group;
        }
        if dirty_visuals {
            app.dirty_preview = true;
        }
    }
    if shift_req.abs() > 1e-6 {
        app.push_undo();
        app.project.shift_scene_group_clips(group_id, shift_req);
        app.dirty_preview = true;
    }
    if let Some(kind) = add_track_req {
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
            .add_track_to_scene_group(format!("{prefix} {count}"), kind, Some(group_id));
    }
    if let Some((tid, target_gid)) = assign_track_req {
        app.push_undo();
        app.project.assign_track_to_scene_group(tid, target_gid);
        app.dirty_preview = true;
    }
    if let Some(kind) = batch_transition_req {
        app.push_undo();
        let dur = app.default_transition_duration;
        for track in &mut app.project.tracks {
            if track.scene_group_id == Some(group_id) {
                for clip in &mut track.clips {
                    if clip.is_visual() {
                        clip.transition_in = if kind == TransitionKind::None {
                            ClipTransition::default()
                        } else {
                            ClipTransition::new(kind, dur)
                        };
                    }
                }
            }
        }
        app.dirty_preview = true;
        app.status_toast = format!("Applied '{}' transition to scene clips.", kind.label());
    }
    if let Some(preset_opt) = batch_effect_preset_req {
        app.push_undo();
        let mut clip_ids = Vec::new();
        for track in &app.project.tracks {
            if track.scene_group_id == Some(group_id) {
                for clip in &track.clips {
                    if clip.is_visual() {
                        clip_ids.push(clip.id);
                    }
                }
            }
        }
        for cid in clip_ids {
            let new_effects = match preset_opt {
                Some(preset) => preset.build_effects(&mut || app.project.alloc_id()),
                None => Vec::new(),
            };
            if let Some((_, clip)) = app.project.find_clip_mut(cid) {
                clip.effects = new_effects;
            }
        }
        app.dirty_preview = true;
        app.status_toast = match preset_opt {
            Some(preset) => format!("Applied '{}' look to scene clips.", preset.label()),
            None => "Cleared video effects on scene clips.".to_string(),
        };
    }
    if ungroup_req {
        app.push_undo();
        app.project.ungroup_scene_group(group_id);
        app.selected_scene_group = None;
        app.dirty_preview = true;
    }
    if delete_req {
        app.push_undo();
        app.project.delete_scene_group_and_tracks(group_id);
        app.selected_scene_group = None;
        app.dirty_preview = true;
    }
}

/// Track Inspector for editing Track-Level Effect Stacks (applies to every clip on a Video track).
fn show_track_inspector(app: &mut EditorApp, ui: &mut egui::Ui, track_id: TrackId) {
    let Some(track_snapshot) = app
        .project
        .tracks
        .iter()
        .find(|t| t.id == track_id)
        .cloned()
    else {
        app.selected_track = None;
        return;
    };
    let mut track = track_snapshot;
    let mut changed = false;
    let mut add_fx: Option<VideoEffectKind> = None;

    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new("Track Inspector")
                .strong()
                .color(egui::Color32::from_rgb(135, 210, 255)),
        );
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui.small_button("Close").clicked() {
                app.selected_track = None;
            }
        });
    });
    ui.separator();

    ui.horizontal(|ui| {
        ui.label("Name:");
        if ui.text_edit_singleline(&mut track.name).changed() {
            changed = true;
        }
    });
    ui.horizontal(|ui| {
        if ui.checkbox(&mut track.hidden, "Hidden").changed() {
            changed = true;
        }
        if ui.checkbox(&mut track.muted, "Muted").changed() {
            changed = true;
        }
        if ui.checkbox(&mut track.locked, "Locked").changed() {
            changed = true;
        }
    });

    if track.kind == TrackKind::Video {
        ui.separator();
        ui.label(
            egui::RichText::new("Track-Level Video Effect Stack")
                .strong()
                .color(egui::Color32::from_rgb(255, 200, 105)),
        );
        ui.label(
            egui::RichText::new("Effects here apply to the composited output of this entire track.")
                .small()
                .weak(),
        );
        ui.add_space(4.0);

        ui.horizontal(|ui| {
            egui::ComboBox::from_id_salt("add_track_fx_combo")
                .selected_text("+ Add Track Effect...")
                .width(175.0)
                .show_ui(ui, |ui| {
                    for &kind in VideoEffectKind::ALL {
                        if ui.selectable_label(false, kind.label()).clicked() {
                            add_fx = Some(kind);
                        }
                    }
                });
            if !track.effects.is_empty() && ui.small_button("Clear All").clicked() {
                track.effects.clear();
                changed = true;
            }
        });

        ui.add_space(4.0);
        let mut remove_idx = None;
        let mut swap_req: Option<(usize, usize)> = None;
        let fx_len = track.effects.len();

        egui::ScrollArea::vertical()
            .id_salt("track_fx_scroll")
            .show(ui, |ui| {
                for (idx, eff) in track.effects.iter_mut().enumerate() {
                    egui::Frame::group(ui.style())
                        .fill(egui::Color32::from_rgb(30, 34, 44))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                if ui.checkbox(&mut eff.enabled, "").changed() {
                                    changed = true;
                                }
                                ui.label(egui::RichText::new(eff.label()).small().strong());
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button("X").clicked() {
                                            remove_idx = Some(idx);
                                        }
                                        if idx + 1 < fx_len && ui.small_button("v").clicked() {
                                            swap_req = Some((idx, idx + 1));
                                        }
                                        if idx > 0 && ui.small_button("^").clicked() {
                                            swap_req = Some((idx, idx - 1));
                                        }
                                    },
                                );
                            });
                            if ui
                                .add(
                                    egui::Slider::new(&mut eff.mix, 0.0..=1.0)
                                        .text("Mix")
                                        .fixed_decimals(2),
                                )
                                .changed()
                            {
                                changed = true;
                            }
                            if show_video_effect_params(ui, eff) {
                                changed = true;
                            }
                        });
                    ui.add_space(4.0);
                }
            });

        if let Some((a, b)) = swap_req {
            track.effects.swap(a, b);
            changed = true;
        }
        if let Some(rm) = remove_idx {
            track.effects.remove(rm);
            changed = true;
        }
    }

    if let Some(kind) = add_fx {
        app.push_undo();
        let eid = app.project.alloc_id();
        track.effects.push(VideoEffect::new(eid, kind));
        changed = true;
    }

    if changed {
        if let Some(slot) = app.project.tracks.iter_mut().find(|t| t.id == track_id) {
            *slot = track;
        }
        app.mark_dirty();
    }
}

/// Interactive 2D circular color wheel widget for Lift / Gamma / Gain grading.
fn draw_color_wheel(
    ui: &mut egui::Ui,
    id_salt: (&str, u64),
    label: &str,
    rgb: &mut [f32; 3],
) -> bool {
    let mut changed = false;
    ui.vertical_centered(|ui| {
        ui.label(egui::RichText::new(label).small().strong());
        let diameter = 68.0_f32;
        let (rect, resp) = ui.allocate_exact_size(
            egui::vec2(diameter, diameter),
            egui::Sense::click_and_drag(),
        );
        let center = rect.center();
        let radius = diameter * 0.45;
        let p = ui.painter();

        // Draw subtle chromatic wheel ring + dark center
        p.circle_filled(center, radius, egui::Color32::from_rgb(24, 27, 36));
        let ring_steps = 24usize;
        for i in 0..ring_steps {
            let a0 = (i as f32 / ring_steps as f32) * std::f32::consts::TAU;
            let a1 = ((i + 1) as f32 / ring_steps as f32) * std::f32::consts::TAU;
            let hue_r = (0.5 + 0.5 * a0.cos()) * 210.0 + 40.0;
            let hue_g = (0.5 + 0.5 * (a0 - std::f32::consts::TAU / 3.0).cos()) * 210.0 + 40.0;
            let hue_b = (0.5 + 0.5 * (a0 + std::f32::consts::TAU / 3.0).cos()) * 210.0 + 40.0;
            let p0 = egui::pos2(center.x + radius * a0.cos(), center.y + radius * a0.sin());
            let p1 = egui::pos2(center.x + radius * a1.cos(), center.y + radius * a1.sin());
            p.line_segment(
                [p0, p1],
                egui::Stroke::new(3.0_f32, egui::Color32::from_rgb(hue_r as u8, hue_g as u8, hue_b as u8)),
            );
        }
        p.line_segment(
            [egui::pos2(center.x - radius + 4.0, center.y), egui::pos2(center.x + radius - 4.0, center.y)],
            egui::Stroke::new(0.7_f32, egui::Color32::from_rgba_unmultiplied(120, 130, 150, 80)),
        );
        p.line_segment(
            [egui::pos2(center.x, center.y - radius + 4.0), egui::pos2(center.x, center.y + radius - 4.0)],
            egui::Stroke::new(0.7_f32, egui::Color32::from_rgba_unmultiplied(120, 130, 150, 80)),
        );

        // Convert RGB offset -> 2D wheel vector (R at 0°, G at 120°, B at 240°)
        let max_offset = 0.45_f32;
        let wx = (rgb[0] - 0.5 * rgb[1] - 0.5 * rgb[2]) / max_offset;
        let wy = (0.866 * (rgb[1] - rgb[2])) / max_offset;
        let dot_pos = egui::pos2(
            center.x + wx.clamp(-1.0, 1.0) * radius * 0.85,
            center.y + wy.clamp(-1.0, 1.0) * radius * 0.85,
        );
        p.circle_filled(dot_pos, 4.5, egui::Color32::WHITE);
        p.circle_stroke(dot_pos, 4.5, egui::Stroke::new(1.2_f32, egui::Color32::BLACK));

        if resp.double_clicked() {
            *rgb = [0.0, 0.0, 0.0];
            changed = true;
        } else if (resp.dragged() || resp.clicked()) && resp.interact_pointer_pos().is_some() {
            let pos = resp.interact_pointer_pos().unwrap();
            let mut dx = (pos.x - center.x) / (radius * 0.85);
            let mut dy = (pos.y - center.y) / (radius * 0.85);
            let len = (dx * dx + dy * dy).sqrt();
            if len > 1.0 {
                dx /= len;
                dy /= len;
            }
            rgb[0] = (dx * max_offset).clamp(-0.5, 0.5);
            rgb[1] = ((-0.5 * dx + 0.866 * dy) * max_offset).clamp(-0.5, 0.5);
            rgb[2] = ((-0.5 * dx - 0.866 * dy) * max_offset).clamp(-0.5, 0.5);
            changed = true;
        }
        let _ = id_salt;
        if ui.small_button("Reset").clicked() {
            *rgb = [0.0, 0.0, 0.0];
            changed = true;
        }
    });
    changed
}

/// Interactive 5-point spline curve editor widget for Luma / R / G / B tone curves.
fn draw_curve_editor(
    ui: &mut egui::Ui,
    id_salt: (&str, u64, usize),
    pts: &mut [f32; 5],
    stroke_col: egui::Color32,
) -> bool {
    let mut changed = false;
    let size = egui::vec2(ui.available_width().min(220.0), 110.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click_and_drag());
    let p = ui.painter();
    p.rect_filled(rect, 3.0, egui::Color32::from_rgb(15, 17, 23));
    p.rect_stroke(
        rect,
        3.0,
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(55, 62, 78)),
        egui::StrokeKind::Inside,
    );
    // Diagonal reference & quadrant grid
    p.line_segment(
        [egui::pos2(rect.min.x, rect.max.y), egui::pos2(rect.max.x, rect.min.y)],
        egui::Stroke::new(0.8_f32, egui::Color32::from_rgba_unmultiplied(110, 120, 140, 80)),
    );
    for q in [0.25_f32, 0.5, 0.75] {
        let x = rect.min.x + rect.width() * q;
        let y = rect.min.y + rect.height() * q;
        p.line_segment(
            [egui::pos2(x, rect.min.y), egui::pos2(x, rect.max.y)],
            egui::Stroke::new(0.6_f32, egui::Color32::from_rgba_unmultiplied(80, 90, 110, 55)),
        );
        p.line_segment(
            [egui::pos2(rect.min.x, y), egui::pos2(rect.max.x, y)],
            egui::Stroke::new(0.6_f32, egui::Color32::from_rgba_unmultiplied(80, 90, 110, 55)),
        );
    }

    // Drag nearest knot vertically
    if (resp.dragged() || resp.clicked()) && resp.interact_pointer_pos().is_some() {
        let pos = resp.interact_pointer_pos().unwrap();
        let nx = ((pos.x - rect.min.x) / rect.width()).clamp(0.0, 1.0);
        let ny = (1.0 - (pos.y - rect.min.y) / rect.height()).clamp(0.0, 1.0);
        let nearest = (nx * 4.0).round().clamp(0.0, 4.0) as usize;
        pts[nearest] = ny;
        changed = true;
    }
    let _ = id_salt;

    // Draw smooth evaluated spline
    let samples = 48usize;
    let curve_pts: Vec<egui::Pos2> = (0..=samples)
        .map(|i| {
            let x = i as f32 / samples as f32;
            let y = eval_five_point_curve(pts, x);
            egui::pos2(
                rect.min.x + x * rect.width(),
                rect.max.y - y * rect.height(),
            )
        })
        .collect();
    p.add(egui::Shape::line(curve_pts, egui::Stroke::new(1.8_f32, stroke_col)));

    // Draw 5 draggable knot handles
    for (i, &vy) in pts.iter().enumerate() {
        let kx = rect.min.x + (i as f32 * 0.25) * rect.width();
        let ky = rect.max.y - vy.clamp(0.0, 1.0) * rect.height();
        p.circle_filled(egui::pos2(kx, ky), 4.0, stroke_col);
        p.circle_stroke(egui::pos2(kx, ky), 4.0, egui::Stroke::new(1.0_f32, egui::Color32::BLACK));
    }

    changed
}

/// Interactive 2D Cubic Bezier Keyframe Curve Editor (Value Curve + Speed Derivative Overlay).
fn draw_bezier_curve_editor(ui: &mut egui::Ui, id_salt: u64, easing: &mut Easing) -> bool {
    let mut changed = false;
    let (mut x1, mut y1, mut x2, mut y2) = easing.to_bezier_controls();

    ui.horizontal_wrapped(|ui| {
        for (lbl, nx1, ny1, nx2, ny2) in [
            ("Smooth", 0.42_f32, 0.0_f32, 0.58_f32, 1.0_f32),
            ("Snap In", 0.12, 0.88, 0.25, 1.0),
            ("Whip", 0.78, 0.0, 0.22, 1.0),
            ("Overshoot", 0.34, 1.42, 0.64, 1.0),
        ] {
            if ui.small_button(lbl).clicked() {
                *easing = Easing::from_bezier_controls(nx1, ny1, nx2, ny2);
                changed = true;
                (x1, y1, x2, y2) = easing.to_bezier_controls();
            }
        }
    });

    let size = egui::vec2(ui.available_width().min(220.0), 108.0);
    let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
    let inner = rect.shrink(12.0);
    let p = ui.painter();
    p.rect_filled(rect, 3.0, egui::Color32::from_rgb(15, 18, 25));
    p.rect_stroke(
        rect,
        3.0,
        egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(55, 62, 78)),
        egui::StrokeKind::Inside,
    );

    let to_screen = |u: f32, v: f32| -> egui::Pos2 {
        egui::pos2(
            inner.min.x + u * inner.width(),
            inner.max.y - v * inner.height(),
        )
    };

    // Baseline 0..1 box & diagonal
    p.rect_stroke(
        inner,
        0.0,
        egui::Stroke::new(0.6_f32, egui::Color32::from_rgba_unmultiplied(90, 100, 120, 75)),
        egui::StrokeKind::Inside,
    );

    // Draw Speed Graph (derivative dy/dt) faintly in cyan beneath Value Graph
    let steps = 40usize;
    let mut val_pts = Vec::with_capacity(steps + 1);
    let mut spd_pts = Vec::with_capacity(steps);
    let mut prev_y = 0.0_f32;
    for i in 0..=steps {
        let t = i as f32 / steps as f32;
        let y = eval_cubic_bezier(x1, y1, x2, y2, t);
        val_pts.push(to_screen(t, y));
        if i > 0 {
            let dy = ((y - prev_y) * steps as f32 * 0.35).clamp(0.0, 1.0);
            spd_pts.push(to_screen(t - 0.5 / steps as f32, dy));
        }
        prev_y = y;
    }
    if spd_pts.len() >= 2 {
        p.add(egui::Shape::line(
            spd_pts,
            egui::Stroke::new(1.1_f32, egui::Color32::from_rgba_unmultiplied(85, 200, 240, 110)),
        ));
    }
    p.add(egui::Shape::line(
        val_pts,
        egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(255, 205, 85)),
    ));

    // Tangent lines & draggable P1 / P2 control knobs
    let p0_s = to_screen(0.0, 0.0);
    let p3_s = to_screen(1.0, 1.0);
    let p1_s = to_screen(x1, y1);
    let p2_s = to_screen(x2, y2);
    p.line_segment([p0_s, p1_s], egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(255, 130, 175)));
    p.line_segment([p3_s, p2_s], egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(120, 225, 175)));

    for (idx, (pt_s, col)) in [
        (p1_s, egui::Color32::from_rgb(255, 130, 175)),
        (p2_s, egui::Color32::from_rgb(120, 225, 175)),
    ]
    .into_iter()
    .enumerate()
    {
        p.circle_filled(pt_s, 5.0, col);
        p.circle_stroke(pt_s, 5.0, egui::Stroke::new(1.0_f32, egui::Color32::BLACK));
        let hrect = egui::Rect::from_center_size(pt_s, egui::vec2(14.0, 14.0));
        let hresp = ui.interact(hrect, ui.id().with(("bezier_pt", id_salt, idx)), egui::Sense::drag());
        if hresp.dragged() {
            if let Some(pos) = hresp.interact_pointer_pos() {
                let nu = ((pos.x - inner.min.x) / inner.width()).clamp(0.0, 1.0);
                let nv = (1.0 - (pos.y - inner.min.y) / inner.height()).clamp(-0.5, 1.5);
                if idx == 0 {
                    x1 = nu;
                    y1 = nv;
                } else {
                    x2 = nu;
                    y2 = nv;
                }
                *easing = Easing::from_bezier_controls(x1, y1, x2, y2);
                changed = true;
            }
        }
    }

    changed
}
