use crate::media::{
    ProxyStatus, SUPPORTED_AUDIO_EXTENSIONS, SUPPORTED_IMAGE_EXTENSIONS,
    SUPPORTED_MEDIA_EXTENSIONS, SUPPORTED_VIDEO_EXTENSIONS,
};
use crate::model::{
    ClipTransition, DrawingTool, EffectPreset, GeneratorKind, MediaKind, MotionGraphicTemplate,
    TransitionKind, VideoEffectKind,
};
use crate::subtitles::{
    apply_text_style_to_track, shift_track_clips, SubtitleStylePreset,
};
use crate::ui::{CanvasMode, EditorApp};
use eframe::egui;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

pub fn show_media_bin(app: &mut EditorApp, ui: &mut egui::Ui) {
    ui.heading("Media & Layers");
    ui.add_space(4.0);

    // Primary import button (native file picker on Linux/Windows, async file picker in browser)
    if ui
        .add_sized(
            [ui.available_width(), 30.0],
            egui::Button::new("Import Video / Audio / Image..."),
        )
        .clicked()
    {
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(files) = rfd::FileDialog::new()
            .add_filter("All Supported Media", SUPPORTED_MEDIA_EXTENSIONS)
            .add_filter("Video & Animated Files", SUPPORTED_VIDEO_EXTENSIONS)
            .add_filter("Image Files", SUPPORTED_IMAGE_EXTENSIONS)
            .add_filter("Audio Files", SUPPORTED_AUDIO_EXTENSIONS)
            .pick_files()
        {
            for path in files {
                app.import_media_path(path);
            }
        }

        #[cfg(target_arch = "wasm32")]
        {
            let tx = app.web_tx.clone();
            wasm_bindgen_futures::spawn_local(async move {
                if let Some(files) = rfd::AsyncFileDialog::new()
                    .add_filter("All Supported Media", SUPPORTED_MEDIA_EXTENSIONS)
                    .add_filter("Video & Animated Files", SUPPORTED_VIDEO_EXTENSIONS)
                    .add_filter("Image Files", SUPPORTED_IMAGE_EXTENSIONS)
                    .add_filter("Audio Files", SUPPORTED_AUDIO_EXTENSIONS)
                    .pick_files()
                    .await
                {
                    for file in files {
                        let name = file.file_name();
                        let bytes = file.read().await;
                        let _ = tx.send(crate::ui::WebMessage::ImportMedia { name, bytes });
                    }
                }
            });
        }
    }

    // Direct path import fallback on desktop; drag-and-drop hint in browser
    #[cfg(not(target_arch = "wasm32"))]
    ui.horizontal(|ui| {
        let resp = ui.add(
            egui::TextEdit::singleline(&mut app.manual_import_path)
                .hint_text("or paste file path...")
                .desired_width(ui.available_width() - 52.0),
        );
        let enter_pressed = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        if ui.button("Load").clicked() || enter_pressed {
            let trimmed = app.manual_import_path.trim().to_string();
            if !trimmed.is_empty() {
                app.import_media_path(PathBuf::from(trimmed));
                app.manual_import_path.clear();
            }
        }
    });

    #[cfg(target_arch = "wasm32")]
    ui.label(
        egui::RichText::new("Tip: Drag & drop MP4/WebM/MOV/AVI/Y4M/GIF/APNG/WebP, images, or WAV/MP3/OGG/FLAC/AAC/M4A/AIFF files here.")
            .small()
            .weak(),
    );

    ui.add_space(6.0);
    ui.separator();
    ui.label(egui::RichText::new("Create Overlays").strong());
    ui.add_space(4.0);

    ui.columns(2, |cols| {
        if cols[0]
            .add_sized([cols[0].available_width(), 26.0], egui::Button::new("+ Text"))
            .clicked()
        {
            app.add_text_layer();
        }
        if cols[1]
            .add_sized(
                [cols[1].available_width(), 26.0],
                egui::Button::new("+ Drawing"),
            )
            .clicked()
        {
            app.add_drawing_overlay();
        }
    });

    if ui
        .add_sized(
            [ui.available_width(), 24.0],
            egui::Button::new("+ Adjustment Layer"),
        )
        .on_hover_text("Adds an Adjustment Layer clip that applies color grading & effects to all layers below it")
        .clicked()
    {
        app.add_adjustment_layer();
    }

    if ui
        .add_sized(
            [ui.available_width(), 24.0],
            egui::Button::new("+ Sample Trackable Sticker"),
        )
        .on_hover_text("Adds a transparent badge image you can animate with Record Mouse Tracking")
        .clicked()
    {
        app.add_sample_sticker();
    }

    if ui
        .add_sized(
            [ui.available_width(), 24.0],
            egui::Button::new("+ Sample Green-Screen Video"),
        )
        .on_hover_text("Adds an animated green-screen video clip with the Chroma Key filter enabled")
        .clicked()
    {
        app.add_sample_greenscreen_video();
    }

    ui.add_space(4.0);
    egui::CollapsingHeader::new(
        egui::RichText::new("Video Generators")
            .strong()
            .color(egui::Color32::from_rgb(130, 215, 255)),
    )
    .default_open(false)
    .show(ui, |ui| {
        for (lbl, kind) in [
            ("+ Color Matte", GeneratorKind::default_solid()),
            ("+ Animated Gradient", GeneratorKind::default_gradient()),
            ("+ Vector Shape", GeneratorKind::default_shape()),
            ("+ Countdown Timer", GeneratorKind::default_timer()),
            ("+ Audio Visualizer", GeneratorKind::default_visualizer()),
        ] {
            if ui
                .add_sized([ui.available_width(), 22.0], egui::Button::new(lbl).small())
                .clicked()
            {
                app.add_generator(kind);
            }
        }
    });

    ui.add_space(4.0);
    egui::CollapsingHeader::new(
        egui::RichText::new("Motion Graphics Templates")
            .strong()
            .color(egui::Color32::from_rgb(160, 235, 190)),
    )
    .default_open(false)
    .show(ui, |ui| {
        for &tpl in MotionGraphicTemplate::ALL {
            if ui
                .add_sized([ui.available_width(), 22.0], egui::Button::new(tpl.label()).small())
                .clicked()
            {
                app.add_motion_graphic(tpl);
            }
        }
    });

    ui.add_space(6.0);
    ui.separator();

    // Transitions Library browser
    egui::CollapsingHeader::new(
        egui::RichText::new("Transitions Library")
            .strong()
            .color(egui::Color32::from_rgb(130, 230, 255)),
    )
    .default_open(false)
    .show(ui, |ui| {
        let selected_visual = app.selected_clip.filter(|&cid| {
            app.project
                .find_clip(cid)
                .map(|(_, c)| c.is_visual())
                .unwrap_or(false)
        });
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Default Dur:").small());
            ui.add(
                egui::DragValue::new(&mut app.default_transition_duration)
                    .speed(0.05)
                    .range(0.1..=4.0)
                    .suffix("s"),
            );
        });
        if selected_visual.is_none() {
            ui.label(
                egui::RichText::new("Select a visual clip to apply a transition.")
                    .small()
                    .weak(),
            );
        }
        let mut apply_req: Option<(TransitionKind, bool)> = None;
        egui::ScrollArea::vertical()
            .id_salt("transitions_lib_scroll")
            .max_height(190.0)
            .show(ui, |ui| {
                let mut last_cat = "";
                for &kind in TransitionKind::ACTIVE_ALL {
                    let cat = kind.category();
                    if cat != last_cat {
                        if !last_cat.is_empty() {
                            ui.add_space(3.0);
                        }
                        ui.label(egui::RichText::new(cat).small().strong().weak());
                        last_cat = cat;
                    }
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(kind.label()).small());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(
                                    selected_visual.is_some(),
                                    egui::Button::new("Out").small(),
                                )
                                .clicked()
                            {
                                apply_req = Some((kind, false));
                            }
                            if ui
                                .add_enabled(
                                    selected_visual.is_some(),
                                    egui::Button::new("In").small(),
                                )
                                .clicked()
                            {
                                apply_req = Some((kind, true));
                            }
                        });
                    });
                }
            });

        if let (Some(cid), Some((kind, is_in))) = (selected_visual, apply_req) {
            app.push_undo();
            let dur = app.default_transition_duration;
            if let Some((_, clip)) = app.project.find_clip_mut(cid) {
                let tr = ClipTransition::new(kind, dur);
                if is_in {
                    clip.transition_in = tr;
                } else {
                    clip.transition_out = tr;
                }
            }
            app.dirty_preview = true;
            app.status_toast = format!(
                "Applied {} transition ({}) to selected clip.",
                kind.label(),
                if is_in { "In" } else { "Out" }
            );
        }
    });

    ui.separator();

    // Video Filters & Effects Library browser
    egui::CollapsingHeader::new(
        egui::RichText::new("Filters & Effects Library")
            .strong()
            .color(egui::Color32::from_rgb(255, 200, 95)),
    )
    .default_open(false)
    .show(ui, |ui| {
        let selected_visual = app.selected_clip.filter(|&cid| {
            app.project
                .find_clip(cid)
                .map(|(_, c)| c.is_visual())
                .unwrap_or(false)
        });
        if selected_visual.is_none() {
            ui.label(
                egui::RichText::new("Select a visual clip to add filters & effects.")
                    .small()
                    .weak(),
            );
        }

        ui.label(egui::RichText::new("Look Presets:").small().strong().weak());
        let mut preset_req: Option<EffectPreset> = None;
        ui.horizontal_wrapped(|ui| {
            for &preset in EffectPreset::ALL {
                if ui
                    .add_enabled(
                        selected_visual.is_some(),
                        egui::Button::new(preset.label()).small(),
                    )
                    .on_hover_text(preset.description())
                    .clicked()
                {
                    preset_req = Some(preset);
                }
            }
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut app.effect_search_query)
                    .hint_text("Filter effects...")
                    .desired_width((ui.available_width() - 28.0).max(60.0)),
            );
            if !app.effect_search_query.is_empty() && ui.small_button("×").clicked() {
                app.effect_search_query.clear();
            }
        });

        let query = app.effect_search_query.trim().to_ascii_lowercase();
        let mut add_fx_req: Option<VideoEffectKind> = None;
        egui::ScrollArea::vertical()
            .id_salt("effects_lib_scroll")
            .max_height(210.0)
            .show(ui, |ui| {
                let mut last_cat = "";
                for &kind in VideoEffectKind::ALL {
                    if !query.is_empty()
                        && !kind.label().to_ascii_lowercase().contains(&query)
                        && !kind.category().to_ascii_lowercase().contains(&query)
                    {
                        continue;
                    }
                    let cat = kind.category();
                    if cat != last_cat {
                        if !last_cat.is_empty() {
                            ui.add_space(3.0);
                        }
                        ui.label(egui::RichText::new(cat).small().strong().weak());
                        last_cat = cat;
                    }
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(kind.label()).small());
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui
                                .add_enabled(
                                    selected_visual.is_some(),
                                    egui::Button::new("+ Add").small(),
                                )
                                .clicked()
                            {
                                add_fx_req = Some(kind);
                            }
                        });
                    });
                }
            });

        if let (Some(cid), Some(preset)) = (selected_visual, preset_req) {
            app.apply_effect_preset_to_clip(cid, preset);
        }
        if let (Some(cid), Some(kind)) = (selected_visual, add_fx_req) {
            app.add_effect_to_clip(cid, kind);
        }
    });

    ui.separator();

    // Subtitles & Captions (SRT / WebVTT)
    egui::CollapsingHeader::new(
        egui::RichText::new("Subtitles & Captions (SRT/VTT)")
            .strong()
            .color(egui::Color32::from_rgb(165, 235, 175)),
    )
    .default_open(false)
    .show(ui, |ui| {
        ui.horizontal(|ui| {
            if ui.small_button("Import SRT/VTT...").clicked() {
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(path) = rfd::FileDialog::new()
                    .add_filter("Subtitles (SRT, WebVTT)", &["srt", "vtt"])
                    .pick_file()
                {
                    match std::fs::read_to_string(&path) {
                        Ok(txt) => {
                            let label = path
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("subtitles");
                            app.import_subtitles_text(label, &txt);
                        }
                        Err(e) => app.status_toast = format!("Subtitle read failed: {e}"),
                    }
                }
                #[cfg(target_arch = "wasm32")]
                {
                    let tx = app.web_tx.clone();
                    wasm_bindgen_futures::spawn_local(async move {
                        if let Some(file) = rfd::AsyncFileDialog::new()
                            .add_filter("Subtitles (SRT, WebVTT)", &["srt", "vtt"])
                            .pick_file()
                            .await
                        {
                            let name = file.file_name();
                            let bytes = file.read().await;
                            let _ = tx.send(crate::ui::WebMessage::ImportSubtitles { name, bytes });
                        }
                    });
                }
            }
            if ui.small_button("Export SRT").clicked() {
                let content = app.export_subtitles_string(false);
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(p) = rfd::FileDialog::new()
                    .set_file_name("subtitles.srt")
                    .add_filter("SubRip Subtitle", &["srt"])
                    .save_file()
                {
                    match std::fs::write(&p, content) {
                        Ok(()) => app.status_toast = format!("Exported {}", p.display()),
                        Err(e) => app.status_toast = format!("Export SRT failed: {e}"),
                    }
                }
                #[cfg(target_arch = "wasm32")]
                {
                    let _ = crate::web::trigger_browser_download(
                        "subtitles.srt",
                        "text/plain",
                        content.as_bytes(),
                    );
                    app.status_toast = "Downloaded subtitles.srt".into();
                }
            }
            if ui.small_button("VTT").clicked() {
                let content = app.export_subtitles_string(true);
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(p) = rfd::FileDialog::new()
                    .set_file_name("subtitles.vtt")
                    .add_filter("WebVTT Subtitle", &["vtt"])
                    .save_file()
                {
                    match std::fs::write(&p, content) {
                        Ok(()) => app.status_toast = format!("Exported {}", p.display()),
                        Err(e) => app.status_toast = format!("Export VTT failed: {e}"),
                    }
                }
                #[cfg(target_arch = "wasm32")]
                {
                    let _ = crate::web::trigger_browser_download(
                        "subtitles.vtt",
                        "text/vtt",
                        content.as_bytes(),
                    );
                    app.status_toast = "Downloaded subtitles.vtt".into();
                }
            }
        });

        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Style:").small());
            egui::ComboBox::from_id_salt("sub_style_preset")
                .selected_text(app.subtitle_style_preset.label())
                .width(135.0)
                .show_ui(ui, |ui| {
                    for &preset in SubtitleStylePreset::ALL {
                        ui.selectable_value(&mut app.subtitle_style_preset, preset, preset.label());
                    }
                });
        });

        let sub_track_id = app
            .project
            .tracks
            .iter()
            .find(|t| t.name.eq_ignore_ascii_case("Subtitles"))
            .map(|t| t.id);

        if let Some(tid) = sub_track_id {
            ui.horizontal(|ui| {
                if ui.small_button("Apply Style to Track").clicked() {
                    app.push_undo();
                    let style = app.subtitle_style_preset.text_properties();
                    let n = apply_text_style_to_track(&mut app.project, tid, &style);
                    app.mark_dirty();
                    app.status_toast = format!("Updated style on {n} subtitle clip(s).");
                }
            });
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Shift:").small());
                for (lbl, dt) in [("-0.5s", -0.5), ("-0.1s", -0.1), ("+0.1s", 0.1), ("+0.5s", 0.5)]
                {
                    if ui.small_button(lbl).clicked() {
                        app.push_undo();
                        let n = shift_track_clips(&mut app.project, tid, dt);
                        app.mark_dirty();
                        app.status_toast = format!("Shifted {n} subtitle(s) by {dt:+.1}s.");
                    }
                }
            });
        }
    });

    ui.separator();

    // Quick Drawing Palette when DrawOverlay mode is active
    if app.canvas_mode == CanvasMode::DrawOverlay {
        ui.label(
            egui::RichText::new("Drawing Brush Palette")
                .strong()
                .color(egui::Color32::from_rgb(200, 145, 255)),
        );
        ui.horizontal_wrapped(|ui| {
            for &tool in DrawingTool::ALL {
                let selected = app.drawing.tool == tool;
                if ui.selectable_label(selected, tool.label()).clicked() {
                    app.drawing.tool = tool;
                }
            }
        });
        ui.horizontal(|ui| {
            ui.label("Color:");
            ui.color_edit_button_srgba_unmultiplied(&mut app.drawing.color);
            for preset in [
                [255, 65, 85, 255],
                [65, 225, 165, 255],
                [60, 175, 255, 255],
                [255, 225, 60, 255],
                [255, 255, 255, 255],
            ] {
                let c = egui::Color32::from_rgba_unmultiplied(
                    preset[0], preset[1], preset[2], preset[3],
                );
                let (rect, resp) =
                    ui.allocate_exact_size(egui::vec2(16.0, 16.0), egui::Sense::click());
                ui.painter().rect_filled(rect, 3.0, c);
                if resp.clicked() {
                    app.drawing.color = preset;
                }
            }
        });
        let mut thickness_px = app.drawing.width_rel * 1000.0;
        if ui
            .add(egui::Slider::new(&mut thickness_px, 2.0..=50.0).text("Width"))
            .changed()
        {
            app.drawing.width_rel = thickness_px / 1000.0;
        }
        ui.horizontal_wrapped(|ui| {
            if app.drawing_recorder.active {
                let stop_btn = egui::Button::new(
                    egui::RichText::new("Stop Draw Rec")
                        .small()
                        .strong()
                        .color(egui::Color32::WHITE),
                )
                .fill(egui::Color32::from_rgb(215, 45, 130));
                if ui.add(stop_btn).clicked() {
                    app.stop_drawing_recording();
                }
            } else {
                let rec_btn = egui::Button::new(
                    egui::RichText::new("Record Draw (D)")
                        .small()
                        .strong()
                        .color(egui::Color32::WHITE),
                )
                .fill(egui::Color32::from_rgb(165, 54, 178));
                if ui.add(rec_btn).clicked() {
                    app.start_drawing_recording(None);
                }
            }
            for (lbl, spd) in [("0.5x", 0.5), ("1x", 1.0), ("2x", 2.0)] {
                ui.selectable_value(&mut app.drawing_recorder.record_speed, spd, lbl);
            }
        });
        ui.separator();
    }

    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Project Media Bin").strong());
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let unused_count = app.project.unused_asset_ids().len();
            if unused_count > 0
                && ui
                    .small_button(format!("Purge ({unused_count})"))
                    .on_hover_text("Remove media assets not referenced by any clip on the timeline")
                    .clicked()
            {
                app.push_undo();
                let n = app.project.purge_unused_assets();
                app.status_toast = format!("Purged {n} unused asset(s).");
            }
            if ui
                .small_button("Proxies")
                .on_hover_text("Generate lightweight 270p proxies for faster preview scrubbing (exports always use full-res)")
                .clicked()
            {
                app.generate_all_proxies();
            }
        });
    });

    // Item 37: Search, Media Kind Filter, Folder Bar & List/Grid Toggle
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut app.media_search_query)
                .hint_text("Search media / #tag...")
                .desired_width(ui.available_width() - 44.0),
        );
        if ui
            .selectable_label(app.media_bin_grid_view, if app.media_bin_grid_view { "Grid" } else { "List" })
            .on_hover_text("Toggle compact grid vs detailed list view")
            .clicked()
        {
            app.media_bin_grid_view = !app.media_bin_grid_view;
        }
    });
    ui.horizontal_wrapped(|ui| {
        if ui.selectable_label(app.media_kind_filter.is_none(), "All").clicked() {
            app.media_kind_filter = None;
        }
        for (lbl, kind) in [
            ("VID", MediaKind::Video),
            ("IMG", MediaKind::Image),
            ("AUD", MediaKind::Audio),
        ] {
            if ui
                .selectable_label(app.media_kind_filter == Some(kind), lbl)
                .clicked()
            {
                app.media_kind_filter = Some(kind);
            }
        }
    });

    // Virtual Folders / Bins bar
    ui.horizontal_wrapped(|ui| {
        if ui
            .selectable_label(app.media_folder_filter.is_none(), "All Bins")
            .clicked()
        {
            app.media_folder_filter = None;
        }
        let folders = app.project.media_folders.clone();
        for f in &folders {
            let col = egui::Color32::from_rgb(f.color[0], f.color[1], f.color[2]);
            let sel = app.media_folder_filter == Some(f.id);
            if ui
                .selectable_label(sel, egui::RichText::new(&f.name).color(col).small())
                .clicked()
            {
                app.media_folder_filter = Some(f.id);
            }
        }
    });
    ui.horizontal(|ui| {
        ui.add(
            egui::TextEdit::singleline(&mut app.new_folder_name)
                .hint_text("New bin name...")
                .desired_width(ui.available_width() - 58.0),
        );
        if ui.small_button("+ Bin").clicked() {
            let name = app.new_folder_name.trim().to_string();
            if !name.is_empty() {
                app.push_undo();
                let palette = [
                    [110, 185, 255],
                    [115, 225, 160],
                    [250, 195, 95],
                    [235, 130, 215],
                ];
                let col = palette[app.project.media_folders.len() % palette.len()];
                let fid = app.project.add_media_folder(name, col);
                app.media_folder_filter = Some(fid);
                app.new_folder_name.clear();
            }
        }
    });
    ui.add_space(4.0);

    // Subclips quick section (Item 33)
    if !app.project.subclips.is_empty() {
        let subclips = app.project.subclips.clone();
        egui::CollapsingHeader::new(
            egui::RichText::new(format!("Subclips ({})", subclips.len()))
                .small()
                .strong()
                .color(egui::Color32::from_rgb(255, 205, 120)),
        )
        .default_open(true)
        .show(ui, |ui| {
            let mut remove_sub: Option<u64> = None;
            for sc in subclips {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "{} ({:.1}s–{:.1}s)",
                            sc.name, sc.in_time, sc.out_time
                        ))
                        .small(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("x").clicked() {
                            remove_sub = Some(sc.id);
                        }
                        if ui.small_button("+ TL").clicked() {
                            app.source_monitor.asset_id = Some(sc.asset_id);
                            app.source_monitor.in_point = Some(sc.in_time);
                            app.source_monitor.out_point = Some(sc.out_time);
                            app.source_monitor_insert_or_overwrite(false);
                        }
                    });
                });
            }
            if let Some(sid) = remove_sub {
                app.push_undo();
                app.project.subclips.retain(|s| s.id != sid);
            }
        });
        ui.add_space(4.0);
    }

    let q = app.media_search_query.trim().to_ascii_lowercase();
    let folders = app.project.media_folders.clone();
    let assets: Vec<_> = app
        .project
        .assets
        .iter()
        .filter(|a| {
            if let Some(kf) = app.media_kind_filter {
                let matches_kind = match kf {
                    MediaKind::Video => {
                        matches!(a.kind, MediaKind::Video | MediaKind::ProceduralDemo)
                    }
                    other => a.kind == other,
                };
                if !matches_kind {
                    return false;
                }
            }
            let meta = app.project.asset_meta_or_default(a.id);
            if let Some(ff) = app.media_folder_filter {
                if meta.folder_id != Some(ff) {
                    return false;
                }
            }
            if !q.is_empty() {
                let q_clean = q.trim_start_matches('#');
                let in_name = a.name.to_ascii_lowercase().contains(q_clean);
                let in_tags = meta
                    .tags
                    .iter()
                    .any(|t| t.to_ascii_lowercase().contains(q_clean));
                if !in_name && !in_tags {
                    return false;
                }
            }
            true
        })
        .cloned()
        .collect();

    if assets.is_empty() {
        ui.label(
            egui::RichText::new("No matching media.\nImport video, audio, or images above, or clear filters.")
                .small()
                .weak(),
        );
    } else {
        egui::ScrollArea::vertical()
            .id_salt("media_bin_scroll")
            .show(ui, |ui| {
                for asset in assets {
                    let (badge, badge_color) = match asset.kind {
                        MediaKind::Video => ("VID", egui::Color32::from_rgb(70, 145, 235)),
                        MediaKind::Image => ("IMG", egui::Color32::from_rgb(55, 185, 165)),
                        MediaKind::Audio => ("AUD", egui::Color32::from_rgb(80, 195, 105)),
                        MediaKind::ProceduralDemo => {
                            ("DEMO", egui::Color32::from_rgb(185, 130, 240))
                        }
                    };
                    let proxy_st = app.media_cache.get_proxy_status(asset.id);
                    let usage = app.project.asset_usage_count(asset.id);
                    let meta = app.project.asset_meta_or_default(asset.id);
                    let fill_col = if meta.color_label != [0, 0, 0] {
                        egui::Color32::from_rgb(
                            (meta.color_label[0] as u16 / 5 + 24) as u8,
                            (meta.color_label[1] as u16 / 5 + 26) as u8,
                            (meta.color_label[2] as u16 / 5 + 34) as u8,
                        )
                    } else {
                        egui::Color32::from_rgb(30, 33, 42)
                    };
                    egui::Frame::group(ui.style())
                        .fill(fill_col)
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new(badge)
                                        .small()
                                        .strong()
                                        .color(badge_color),
                                );
                                ui.label(egui::RichText::new(&asset.name).strong());
                                if usage > 0 {
                                    ui.label(
                                        egui::RichText::new(format!("×{usage}"))
                                            .small()
                                            .color(egui::Color32::from_rgb(145, 215, 255)),
                                    );
                                } else {
                                    ui.label(
                                        egui::RichText::new("unused")
                                            .small()
                                            .color(egui::Color32::from_gray(125)),
                                    );
                                }
                                match &proxy_st {
                                    ProxyStatus::Ready { width, height, .. } => {
                                        ui.label(
                                            egui::RichText::new(format!("P:{width}x{height}"))
                                                .small()
                                                .color(egui::Color32::from_rgb(110, 225, 165)),
                                        );
                                    }
                                    ProxyStatus::Generating => {
                                        ui.label(
                                            egui::RichText::new("Idx...")
                                                .small()
                                                .color(egui::Color32::from_rgb(245, 200, 90)),
                                        );
                                    }
                                    _ => {}
                                }
                            });
                            if !app.media_bin_grid_view {
                                let info = if asset.width > 0 {
                                    format!(
                                        "{}x{}  {:.1}s",
                                        asset.width, asset.height, asset.duration
                                    )
                                } else {
                                    format!("{:.1}s audio", asset.duration)
                                };
                                ui.horizontal_wrapped(|ui| {
                                    ui.label(egui::RichText::new(info).small().weak());
                                    for tag in &meta.tags {
                                        ui.label(
                                            egui::RichText::new(format!("#{tag}"))
                                                .small()
                                                .color(egui::Color32::from_rgb(190, 220, 145)),
                                        );
                                    }
                                });
                            }
                            ui.horizontal_wrapped(|ui| {
                                if ui.small_button("+ TL").on_hover_text("Add full clip to timeline").clicked() {
                                    app.add_asset_to_timeline(asset.id, app.playhead);
                                }
                                if ui
                                    .small_button("Source")
                                    .on_hover_text("Open in Source Monitor to mark In/Out, create Subclips, or 3-point Insert/Overwrite")
                                    .clicked()
                                {
                                    app.open_in_source_monitor(asset.id);
                                }
                                if usage > 0
                                    && ui
                                        .small_button("Sel")
                                        .on_hover_text("Select all timeline clips using this asset")
                                        .clicked()
                                {
                                    let cids = app.project.clips_using_asset(asset.id);
                                    app.selected_clips = cids.iter().copied().collect();
                                    app.selected_clip = cids.first().copied();
                                }
                                ui.menu_button("Org", |ui| {
                                    ui.label(egui::RichText::new("Assign Bin").small().weak());
                                    if ui
                                        .selectable_label(meta.folder_id.is_none(), "(Root)")
                                        .clicked()
                                    {
                                        app.project.set_asset_folder(asset.id, None);
                                        ui.close_menu();
                                    }
                                    for f in &folders {
                                        if ui
                                            .selectable_label(meta.folder_id == Some(f.id), &f.name)
                                            .clicked()
                                        {
                                            app.project.set_asset_folder(asset.id, Some(f.id));
                                            ui.close_menu();
                                        }
                                    }
                                    ui.separator();
                                    ui.label(egui::RichText::new("Color Label").small().weak());
                                    ui.horizontal(|ui| {
                                        for c in [
                                            [0, 0, 0],
                                            [230, 85, 85],
                                            [90, 195, 115],
                                            [85, 165, 245],
                                            [240, 195, 75],
                                            [195, 115, 235],
                                        ] {
                                            let col = if c == [0, 0, 0] {
                                                egui::Color32::from_gray(70)
                                            } else {
                                                egui::Color32::from_rgb(c[0], c[1], c[2])
                                            };
                                            let (r, resp) = ui.allocate_exact_size(
                                                egui::vec2(14.0, 14.0),
                                                egui::Sense::click(),
                                            );
                                            ui.painter().rect_filled(r, 3.0, col);
                                            if resp.clicked() {
                                                app.project.set_asset_color_label(asset.id, c);
                                                ui.close_menu();
                                            }
                                        }
                                    });
                                    ui.separator();
                                    ui.horizontal(|ui| {
                                        ui.add(
                                            egui::TextEdit::singleline(&mut app.new_tag_input)
                                                .hint_text("tag...")
                                                .desired_width(80.0),
                                        );
                                        if ui.small_button("+Tag").clicked() {
                                            let t = app.new_tag_input.clone();
                                            app.project.add_asset_tag(asset.id, t);
                                            app.new_tag_input.clear();
                                        }
                                    });
                                    if asset.kind != MediaKind::Audio
                                        && matches!(
                                            proxy_st,
                                            ProxyStatus::None | ProxyStatus::Failed(_)
                                        )
                                        && ui.button("Generate Proxy").clicked()
                                    {
                                        app.media_cache
                                            .start_proxy_generation_async(asset.clone());
                                        app.project.use_proxies = true;
                                        app.mark_dirty();
                                        ui.close_menu();
                                    }
                                });
                            });
                        });
                    ui.add_space(4.0);
                }
            });
    }
}
