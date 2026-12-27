use crate::model::{ClipContent, DrawingTool, Easing, TextAlign};
use crate::ui::{CanvasMode, EditorApp};
use eframe::egui;

pub fn show_inspector(app: &mut EditorApp, ui: &mut egui::Ui) {
    ui.heading("Inspector");
    ui.separator();

    let Some(clip_id) = app.selected_clip else {
        ui.add_space(10.0);
        ui.label(
            egui::RichText::new(
                "Select any clip on the timeline to edit its properties, motion keyframes, mouse tracking, text style, drawing overlays, or audio mix.",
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
    let mut start_mouse_track_requested = false;
    let mut stop_mouse_track_requested = false;
    let mut seek_to_time: Option<f64> = None;

    let playhead = app.playhead;
    let font_names = app.fonts.font_names().to_vec();

    egui::ScrollArea::vertical()
        .id_salt("inspector_scroll")
        .show(ui, |ui| {
            // Clip Header & Timing
            ui.horizontal(|ui| {
                ui.label("Name:");
                if ui.text_edit_singleline(&mut clip.name).changed() {
                    changed = true;
                }
            });

            egui::Grid::new("clip_timing_grid")
                .num_columns(2)
                .spacing([8.0, 4.0])
                .show(ui, |ui| {
                    ui.label("Start (s):");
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
                    ui.end_row();

                    ui.label("Duration (s):");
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
                    ui.end_row();

                    ui.label("Trim In (s):");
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
                    ui.end_row();
                });

            ui.horizontal(|ui| {
                if ui.button("Split at Playhead (S)").clicked() {
                    split_requested = true;
                }
                if ui
                    .button(egui::RichText::new("Delete").color(egui::Color32::from_rgb(255, 110, 110)))
                    .clicked()
                {
                    delete_requested = true;
                }
            });

            ui.separator();

            // Visual Transform & Motion Keyframes + Mouse Tracking
            if clip.is_visual() && !matches!(clip.content, ClipContent::Drawing(_)) {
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

                ui.add_space(6.0);
                ui.separator();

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
            }

            // Content-specific sections
            match &mut clip.content {
                ClipContent::Text(props) => {
                    ui.separator();
                    ui.label(egui::RichText::new("Text Layer Properties").strong());
                    if ui
                        .add(
                            egui::TextEdit::multiline(&mut props.text)
                                .desired_rows(3)
                                .desired_width(ui.available_width()),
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
                }
                ClipContent::Drawing(props) => {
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

                    if ui
                        .checkbox(
                            &mut props.animate_reveal,
                            "Animate strokes drawing progressively",
                        )
                        .changed()
                    {
                        changed = true;
                    }

                    if app.canvas_mode != CanvasMode::DrawOverlay {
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
                    ui.label(format!("Strokes in Layer: {}", props.strokes.len()));
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!props.strokes.is_empty(), egui::Button::new("Undo Stroke"))
                            .clicked()
                        {
                            props.strokes.pop();
                            changed = true;
                        }
                        if ui
                            .add_enabled(!props.strokes.is_empty(), egui::Button::new("Clear All"))
                            .clicked()
                        {
                            props.strokes.clear();
                            changed = true;
                        }
                    });
                }
                ClipContent::Audio { audio, .. } | ClipContent::Video { audio, .. } => {
                    ui.separator();
                    ui.label(egui::RichText::new("Audio Mix Properties").strong());
                    if ui.checkbox(&mut audio.muted, "Mute Clip Audio").changed() {
                        changed = true;
                    }
                    let mut vol_pct = audio.volume * 100.0;
                    if ui
                        .add(egui::Slider::new(&mut vol_pct, 0.0..=200.0).text("Volume").suffix("%"))
                        .changed()
                    {
                        audio.volume = vol_pct / 100.0;
                        changed = true;
                    }
                    if ui
                        .add(egui::Slider::new(&mut audio.pan, -1.0..=1.0).text("Stereo Pan"))
                        .changed()
                    {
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
                }
                ClipContent::Image { .. } => {}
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
            app.selected_clip = Some(new_id);
            app.dirty_preview = true;
        }
    }
    if delete_requested {
        app.push_undo();
        app.project.delete_clip(clip_id);
        app.selected_clip = None;
        app.dirty_preview = true;
    }
    if start_mouse_track_requested {
        app.start_mouse_tracking(clip_id);
    }
    if stop_mouse_track_requested {
        app.stop_mouse_tracking();
    }
}
