use crate::media::{
    ProxyStatus, SUPPORTED_AUDIO_EXTENSIONS, SUPPORTED_IMAGE_EXTENSIONS,
    SUPPORTED_MEDIA_EXTENSIONS, SUPPORTED_VIDEO_EXTENSIONS,
};
use crate::model::{
    ClipTransition, DrawingTool, EffectPreset, GeneratorKind, MediaKind, MotionGraphicTemplate,
    TransitionKind, VideoEffectKind,
};
use crate::subtitles::{apply_text_style_to_track, shift_track_clips, SubtitleStylePreset};
use crate::ui::theme;
use crate::ui::{CanvasMode, EditorApp, MediaBinTab};
use eframe::egui;
#[cfg(not(target_arch = "wasm32"))]
use std::path::PathBuf;

pub fn show_media_bin(app: &mut EditorApp, ui: &mut egui::Ui) {
    // Sleek 4-tab switcher eliminating vertical sidebar clutter
    theme::segmented_tabs(
        ui,
        &mut app.media_bin_tab,
        &[
            (MediaBinTab::Media, "Media"),
            (MediaBinTab::Create, "Create"),
            (MediaBinTab::Effects, "FX"),
            (MediaBinTab::Transitions, "Trans"),
        ],
    );
    ui.add_space(6.0);

    // Compact contextual Drawing Brush card whenever DrawOverlay mode is active
    if app.canvas_mode == CanvasMode::DrawOverlay {
        show_drawing_brush_card(app, ui);
        ui.add_space(6.0);
    }

    match app.media_bin_tab {
        MediaBinTab::Media => show_media_tab(app, ui),
        MediaBinTab::Create => show_create_tab(app, ui),
        MediaBinTab::Effects => show_effects_tab(app, ui),
        MediaBinTab::Transitions => show_transitions_tab(app, ui),
    }
}

fn show_media_tab(app: &mut EditorApp, ui: &mut egui::Ui) {
    // Primary Import CTA
    if ui
        .add_sized(
            [ui.available_width(), 28.0],
            egui::Button::new(
                egui::RichText::new("+ Import Media...")
                    .strong()
                    .color(egui::Color32::WHITE),
            )
            .fill(theme::ACCENT_BLUE)
            .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(82, 152, 255)))
            .corner_radius(egui::CornerRadius::same(5)),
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

    #[cfg(not(target_arch = "wasm32"))]
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            let load_clicked = ui.small_button("Load").clicked();
            let resp = ui
                .with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut app.manual_import_path)
                            .hint_text("Paste file path...")
                            .desired_width(f32::INFINITY),
                    )
                })
                .inner;
            let enter_pressed =
                resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
            if load_clicked || enter_pressed {
                let trimmed = app.manual_import_path.trim().to_string();
                if !trimmed.is_empty() {
                    app.import_media_path(PathBuf::from(trimmed));
                    app.manual_import_path.clear();
                }
            }
        });
    });

    ui.add_space(4.0);

    // Search + View & Maintenance Menu
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            ui.menu_button("...", |ui| {
                if ui.button("Generate Proxies for All Media").clicked() {
                    app.generate_all_proxies();
                    ui.close_menu();
                }
                let unused_count = app.project.unused_asset_ids().len();
                if ui
                    .add_enabled(
                        unused_count > 0,
                        egui::Button::new(format!("Purge Unused Media ({unused_count})")),
                    )
                    .clicked()
                {
                    app.push_undo();
                    let n = app.project.purge_unused_assets();
                    app.status_toast = format!("Purged {n} unused asset(s).");
                    ui.close_menu();
                }
                ui.separator();
                ui.label(egui::RichText::new("New Virtual Bin").small().weak());
                ui.horizontal(|ui| {
                    ui.add(
                        egui::TextEdit::singleline(&mut app.new_folder_name)
                            .hint_text("Bin name...")
                            .desired_width(105.0),
                    );
                    if ui.small_button("Add").clicked() {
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
                            ui.close_menu();
                        }
                    }
                });
            })
            .response
            .on_hover_text("Bin actions: Proxies, Purge Unused, New Bin");

            if theme::pill_toggle(
                ui,
                app.media_bin_grid_view,
                if app.media_bin_grid_view { "Grid" } else { "List" },
            )
            .on_hover_text("Toggle compact view")
            .clicked()
            {
                app.media_bin_grid_view = !app.media_bin_grid_view;
            }

            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut app.media_search_query)
                        .hint_text("Search media or #tag...")
                        .desired_width(f32::INFINITY),
                );
            });
        });
    });

    // Clean filter chips (Media Kind + Bins)
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        if theme::pill_toggle(ui, app.media_kind_filter.is_none(), "All").clicked() {
            app.media_kind_filter = None;
        }
        for (lbl, kind) in [
            ("Video", MediaKind::Video),
            ("Image", MediaKind::Image),
            ("Audio", MediaKind::Audio),
        ] {
            if theme::pill_toggle(ui, app.media_kind_filter == Some(kind), lbl).clicked() {
                app.media_kind_filter = Some(kind);
            }
        }
    });

    if !app.project.media_folders.is_empty() {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(4.0, 3.0);
            if theme::pill_toggle(ui, app.media_folder_filter.is_none(), "All Bins").clicked() {
                app.media_folder_filter = None;
            }
            let folders = app.project.media_folders.clone();
            for f in &folders {
                if theme::pill_toggle(ui, app.media_folder_filter == Some(f.id), &f.name).clicked()
                {
                    app.media_folder_filter = Some(f.id);
                }
            }
        });
    }

    // Subclips quick section
    if !app.project.subclips.is_empty() {
        ui.add_space(2.0);
        let subclips = app.project.subclips.clone();
        egui::CollapsingHeader::new(
            egui::RichText::new(format!("Subclips ({})", subclips.len()))
                .small()
                .strong()
                .color(theme::ACCENT_AMBER),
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
                        if ui.small_button("×").clicked() {
                            remove_sub = Some(sc.id);
                        }
                        if ui.small_button("+").on_hover_text("Insert onto timeline").clicked() {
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
    }

    ui.separator();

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
        ui.add_space(16.0);
        ui.vertical_centered(|ui| {
            ui.label(
                egui::RichText::new("No matching media.\nImport or drag & drop files here.")
                    .small()
                    .color(theme::TEXT_MUTED),
            );
        });
        return;
    }

    egui::ScrollArea::vertical()
        .id_salt("media_bin_scroll")
        .show(ui, |ui| {
            for asset in assets {
                let (badge, badge_color) = match asset.kind {
                    MediaKind::Video => ("VID", egui::Color32::from_rgb(90, 165, 250)),
                    MediaKind::Image => ("IMG", egui::Color32::from_rgb(72, 200, 178)),
                    MediaKind::Audio => ("AUD", egui::Color32::from_rgb(95, 210, 125)),
                    MediaKind::ProceduralDemo => ("DEMO", egui::Color32::from_rgb(188, 138, 245)),
                };
                let proxy_st = app.media_cache.get_proxy_status(asset.id);
                let usage = app.project.asset_usage_count(asset.id);
                let meta = app.project.asset_meta_or_default(asset.id);
                let fill_col = if meta.color_label != [0, 0, 0] {
                    Some(egui::Color32::from_rgb(
                        (meta.color_label[0] as u16 / 6 + 24) as u8,
                        (meta.color_label[1] as u16 / 6 + 27) as u8,
                        (meta.color_label[2] as u16 / 6 + 36) as u8,
                    ))
                } else {
                    None
                };

                theme::card_frame(fill_col).show(ui, |ui| {
                    // Header row: Badge + Name + Quick Add/Menu
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(badge)
                                .small()
                                .strong()
                                .color(badge_color),
                        );
                        ui.add(
                            egui::Label::new(egui::RichText::new(&asset.name).strong())
                                .truncate(),
                        );
                    });

                    if !app.media_bin_grid_view {
                        ui.horizontal_wrapped(|ui| {
                            let info = if asset.width > 0 {
                                format!("{}×{} · {:.1}s", asset.width, asset.height, asset.duration)
                            } else {
                                format!("{:.1}s audio", asset.duration)
                            };
                            ui.label(egui::RichText::new(info).small().color(theme::TEXT_MUTED));
                            if usage > 0 {
                                ui.label(
                                    egui::RichText::new(format!("· ×{usage}"))
                                        .small()
                                        .color(egui::Color32::from_rgb(130, 195, 250)),
                                );
                            }
                            if let ProxyStatus::Ready { .. } = proxy_st {
                                ui.label(
                                    egui::RichText::new("· Proxy")
                                        .small()
                                        .color(theme::ACCENT_GREEN),
                                );
                            } else if matches!(proxy_st, ProxyStatus::Generating) {
                                ui.label(
                                    egui::RichText::new("· Indexing...")
                                        .small()
                                        .color(theme::ACCENT_AMBER),
                                );
                            }
                            for tag in &meta.tags {
                                ui.label(
                                    egui::RichText::new(format!("#{tag}"))
                                        .small()
                                        .color(egui::Color32::from_rgb(185, 218, 148)),
                                );
                            }
                        });
                    }

                    // Clean 3-button action row: + Timeline | Source | ...
                    ui.horizontal(|ui| {
                        if ui
                            .small_button("+ Timeline")
                            .on_hover_text("Append clip to timeline at playhead")
                            .clicked()
                        {
                            app.add_asset_to_timeline(asset.id, app.playhead);
                        }
                        if ui
                            .small_button("Source")
                            .on_hover_text("Preview in Source Monitor to mark In/Out or 3-point edit")
                            .clicked()
                        {
                            app.open_in_source_monitor(asset.id);
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.menu_button("...", |ui| {
                                if usage > 0
                                    && ui.button("Select Clips Using Asset").clicked()
                                {
                                    let cids = app.project.clips_using_asset(asset.id);
                                    app.selected_clips = cids.iter().copied().collect();
                                    app.selected_clip = cids.first().copied();
                                    ui.close_menu();
                                }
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
                                ui.separator();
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
                                            .hint_text("Add tag...")
                                            .desired_width(82.0),
                                    );
                                    if ui.small_button("+").clicked() {
                                        let t = app.new_tag_input.clone();
                                        app.project.add_asset_tag(asset.id, t);
                                        app.new_tag_input.clear();
                                    }
                                });
                            });
                        });
                    });
                });
                ui.add_space(5.0);
            }
        });
}

fn show_create_tab(app: &mut EditorApp, ui: &mut egui::Ui) {
    egui::ScrollArea::vertical()
        .id_salt("create_tab_scroll")
        .show(ui, |ui| {
            // Core Overlays
            ui.label(egui::RichText::new("Overlays").small().strong().color(theme::TEXT_SECONDARY));
            ui.add_space(3.0);
            ui.columns(2, |cols| {
                if cols[0]
                    .add_sized([cols[0].available_width(), 26.0], egui::Button::new("+ Text"))
                    .clicked()
                {
                    app.add_text_layer();
                }
                if cols[1]
                    .add_sized([cols[1].available_width(), 26.0], egui::Button::new("+ Drawing"))
                    .clicked()
                {
                    app.add_drawing_overlay();
                }
            });
            ui.add_space(3.0);
            if ui
                .add_sized(
                    [ui.available_width(), 26.0],
                    egui::Button::new("+ Adjustment Layer"),
                )
                .on_hover_text("Applies color grading & effects to all layers below it")
                .clicked()
            {
                app.add_adjustment_layer();
            }

            ui.add_space(8.0);
            ui.label(egui::RichText::new("Generators").small().strong().color(theme::TEXT_SECONDARY));
            ui.add_space(3.0);
            for (lbl, kind) in [
                ("+ Color Matte", GeneratorKind::default_solid()),
                ("+ Animated Gradient", GeneratorKind::default_gradient()),
                ("+ Vector Shape", GeneratorKind::default_shape()),
                ("+ Countdown Timer", GeneratorKind::default_timer()),
                ("+ Audio Visualizer", GeneratorKind::default_visualizer()),
            ] {
                if ui
                    .add_sized([ui.available_width(), 24.0], egui::Button::new(lbl))
                    .clicked()
                {
                    app.add_generator(kind);
                }
            }

            ui.add_space(8.0);
            ui.label(
                egui::RichText::new("Motion Graphics Templates")
                    .small()
                    .strong()
                    .color(theme::TEXT_SECONDARY),
            );
            ui.add_space(3.0);
            for &tpl in MotionGraphicTemplate::ALL {
                if ui
                    .add_sized([ui.available_width(), 24.0], egui::Button::new(tpl.label()))
                    .clicked()
                {
                    app.add_motion_graphic(tpl);
                }
            }

            ui.add_space(8.0);
            ui.separator();
            egui::CollapsingHeader::new(
                egui::RichText::new("Subtitles & Captions (SRT/VTT)")
                    .strong()
                    .color(egui::Color32::from_rgb(160, 230, 175)),
            )
            .default_open(false)
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    if ui.small_button("Import SRT/VTT").clicked() {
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
                                    let _ = tx.send(crate::ui::WebMessage::ImportSubtitles {
                                        name,
                                        bytes,
                                    });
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
                        .width(140.0)
                        .show_ui(ui, |ui| {
                            for &preset in SubtitleStylePreset::ALL {
                                ui.selectable_value(
                                    &mut app.subtitle_style_preset,
                                    preset,
                                    preset.label(),
                                );
                            }
                        });
                });
                if let Some(tid) = app
                    .project
                    .tracks
                    .iter()
                    .find(|t| t.name.eq_ignore_ascii_case("Subtitles"))
                    .map(|t| t.id)
                {
                    if ui.small_button("Apply Style to Track").clicked() {
                        app.push_undo();
                        let style = app.subtitle_style_preset.text_properties();
                        let n = apply_text_style_to_track(&mut app.project, tid, &style);
                        app.mark_dirty();
                        app.status_toast = format!("Updated style on {n} subtitle clip(s).");
                    }
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new("Shift:").small());
                        for (lbl, dt) in [("-0.5s", -0.5), ("-0.1s", -0.1), ("+0.1s", 0.1), ("+0.5s", 0.5)] {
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

            ui.add_space(6.0);
            egui::CollapsingHeader::new(
                egui::RichText::new("Sample Test Assets")
                    .small()
                    .color(theme::TEXT_SECONDARY),
            )
            .default_open(false)
            .show(ui, |ui| {
                if ui
                    .add_sized([ui.available_width(), 24.0], egui::Button::new("+ Trackable Sticker"))
                    .clicked()
                {
                    app.add_sample_sticker();
                }
                if ui
                    .add_sized(
                        [ui.available_width(), 24.0],
                        egui::Button::new("+ Green-Screen Video"),
                    )
                    .clicked()
                {
                    app.add_sample_greenscreen_video();
                }
            });
        });
}

fn show_effects_tab(app: &mut EditorApp, ui: &mut egui::Ui) {
    let selected_visual = app.selected_clip.filter(|&cid| {
        app.project
            .find_clip(cid)
            .map(|(_, c)| c.is_visual())
            .unwrap_or(false)
    });
    if selected_visual.is_none() {
        ui.label(
            egui::RichText::new("Select a visual clip to apply looks or effects.")
                .small()
                .color(theme::TEXT_MUTED),
        );
        ui.add_space(4.0);
    }

    ui.label(egui::RichText::new("Look Presets").small().strong().color(theme::TEXT_SECONDARY));
    let mut preset_req: Option<EffectPreset> = None;
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
        for &preset in EffectPreset::ALL {
            if ui
                .add_enabled(
                    selected_visual.is_some(),
                    egui::Button::new(egui::RichText::new(preset.label()).small()),
                )
                .on_hover_text(preset.description())
                .clicked()
            {
                preset_req = Some(preset);
            }
        }
    });

    ui.add_space(6.0);
    ui.horizontal(|ui| {
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if !app.effect_search_query.is_empty() && ui.small_button("×").clicked() {
                app.effect_search_query.clear();
            }
            ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                ui.add(
                    egui::TextEdit::singleline(&mut app.effect_search_query)
                        .hint_text("Search effects...")
                        .desired_width(f32::INFINITY),
                );
            });
        });
    });
    ui.add_space(4.0);

    let query = app.effect_search_query.trim().to_ascii_lowercase();
    let mut add_fx_req: Option<VideoEffectKind> = None;
    egui::ScrollArea::vertical()
        .id_salt("effects_lib_scroll")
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
                        ui.add_space(6.0);
                    }
                    ui.label(
                        egui::RichText::new(cat)
                            .small()
                            .strong()
                            .color(theme::TEXT_MUTED),
                    );
                    last_cat = cat;
                }
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(kind.label()).small());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                selected_visual.is_some(),
                                egui::Button::new("+").small(),
                            )
                            .on_hover_text("Add effect to selected clip")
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
}

fn show_transitions_tab(app: &mut EditorApp, ui: &mut egui::Ui) {
    let selected_visual = app.selected_clip.filter(|&cid| {
        app.project
            .find_clip(cid)
            .map(|(_, c)| c.is_visual())
            .unwrap_or(false)
    });
    ui.horizontal(|ui| {
        ui.label(egui::RichText::new("Duration:").small().color(theme::TEXT_SECONDARY));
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
                .color(theme::TEXT_MUTED),
        );
    }
    ui.add_space(4.0);

    let mut apply_req: Option<(TransitionKind, bool)> = None;
    egui::ScrollArea::vertical()
        .id_salt("transitions_lib_scroll")
        .show(ui, |ui| {
            let mut last_cat = "";
            for &kind in TransitionKind::ACTIVE_ALL {
                let cat = kind.category();
                if cat != last_cat {
                    if !last_cat.is_empty() {
                        ui.add_space(6.0);
                    }
                    ui.label(
                        egui::RichText::new(cat)
                            .small()
                            .strong()
                            .color(theme::TEXT_MUTED),
                    );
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
}

fn show_drawing_brush_card(app: &mut EditorApp, ui: &mut egui::Ui) {
    theme::card_frame(Some(egui::Color32::from_rgb(32, 26, 44))).show(ui, |ui| {
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("Drawing Brush")
                    .small()
                    .strong()
                    .color(egui::Color32::from_rgb(205, 160, 255)),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.small_button("Done").clicked() {
                    app.canvas_mode = CanvasMode::SelectAndMove;
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(3.0, 3.0);
            for &tool in DrawingTool::ALL {
                if theme::pill_toggle(ui, app.drawing.tool == tool, tool.label()).clicked() {
                    app.drawing.tool = tool;
                }
            }
        });
        ui.horizontal(|ui| {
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
                    ui.allocate_exact_size(egui::vec2(14.0, 14.0), egui::Sense::click());
                ui.painter().rect_filled(rect, 3.0, c);
                if resp.clicked() {
                    app.drawing.color = preset;
                }
            }
        });
        let mut thickness_px = app.drawing.width_rel * 1000.0;
        if ui
            .add(egui::Slider::new(&mut thickness_px, 2.0..=50.0).text("Size"))
            .changed()
        {
            app.drawing.width_rel = thickness_px / 1000.0;
        }
    });
}
