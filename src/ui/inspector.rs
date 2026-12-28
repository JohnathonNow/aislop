use crate::model::{
    BlendMode, ChromaKeyFilter, ClipContent, ClipTransition, DrawingTool, Easing, EffectPreset,
    MaskShape, MirrorMode, SceneGroupId, TextAlign, TrackKind, TransitionKind, VideoEffect,
    VideoEffectKind, VideoEffectParams, SCENE_GROUP_PALETTE,
};
use crate::ui::{CanvasMode, EditorApp};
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

            ui.horizontal_wrapped(|ui| {
                if ui.button("Split at Playhead (S)").clicked() {
                    split_requested = true;
                }
                if matches!(clip.content, ClipContent::Video { .. })
                    && ui
                        .button("Freeze Frame (2s)")
                        .on_hover_text("Insert a 2-second frozen frame at the current playhead")
                        .clicked()
                {
                    freeze_frame_requested = true;
                }
                if ui
                    .button(egui::RichText::new("Delete").color(egui::Color32::from_rgb(255, 110, 110)))
                    .clicked()
                {
                    delete_requested = true;
                }
            });

            // Speed, Reverse & Freeze Frame controls (Video & Audio clips)
            if clip.supports_speed_control() {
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
                    }
                });
            }

            // Blend Mode, Crop & Feathered Shape Mask (Visual clips)
            if clip.is_visual() {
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
                                        changed = true;
                                    }
                                }
                            });
                    });
                    if clip.mask.is_active() {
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
                        if ui
                            .add(egui::Slider::new(&mut clip.mask.feather, 0.0..=0.4).text("Feather"))
                            .changed()
                        {
                            changed = true;
                        }
                        if ui.checkbox(&mut clip.mask.invert, "Invert Mask").changed() {
                            changed = true;
                        }
                    }
                });
            }

            ui.separator();

            // Video Filters & Effects Stack for all visual clips
            if clip.is_visual() {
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

            // Chroma Key (Green Screen) Filter for Video & Image clips
            if clip.supports_chroma_key() {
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

            // Visual Transitions (In / Out) for all visual clips
            if clip.is_visual() {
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
                ClipContent::Audio { audio, .. } | ClipContent::Video { audio, .. } => {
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
                        if audio.effects.is_active() && ui.small_button("Reset Audio FX").clicked() {
                            audio.effects.reset();
                            changed = true;
                        }
                    });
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
            app.select_single_clip(new_id);
            app.mark_dirty();
        }
    }
    if freeze_frame_requested {
        app.insert_freeze_frame_for_clip(clip_id, 2.0);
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
