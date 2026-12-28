use rust_video_editor::audio::mix_audio_range;
use rust_video_editor::compositor::{composite_transition, render_frame, FontRegistry};
use rust_video_editor::export::{export_project_sync, ExportProgress, IncrementalExporter};
use rust_video_editor::media::{decode_mjpeg_avi, decode_mjpeg_avi_bytes, MediaCache, RgbaFrame};
use rust_video_editor::model::{
    Clip, ClipContent, ClipTransition, DrawingProperties, DrawingStroke, DrawingTool, Easing,
    ExportFormat, ExportSettings, MotionKeyframe, Project, ResolutionPreset, TextProperties,
    Transform, TransitionKind,
};
use rust_video_editor::ui::build_demo_project;
use std::path::PathBuf;

#[test]
fn test_keyframe_motion_and_mouse_path_processing() {
    let mut clip = Clip {
        id: 1,
        name: "Tracked Image".into(),
        start_time: 1.0,
        duration: 4.0,
        source_in: 0.0,
        transform: Transform::default(),
        keyframes: Vec::new(),
        mouse_track_armed: true,
        transition_in: ClipTransition::default(),
        transition_out: ClipTransition::default(),
        content: ClipContent::Image { asset_id: 10 },
    };

    // Simulate 40 recorded mouse-tracking samples moving diagonally with tiny jitter
    for i in 0..=40 {
        let local_t = i as f64 * 0.1;
        let frac = i as f32 / 40.0;
        let jitter = if i % 2 == 0 { 0.002 } else { -0.002 };
        clip.upsert_keyframe(
            local_t,
            Transform {
                x: 0.1 + 0.8 * frac + jitter,
                y: 0.2 + 0.6 * frac - jitter,
                scale_x: 0.3,
                scale_y: 0.3,
                rotation_deg: 0.0,
                opacity: 1.0,
            },
            Easing::Linear,
        );
    }
    assert_eq!(clip.keyframes.len(), 41);

    // Evaluate midpoint at timeline t = 3.0s (local_t = 2.0s => frac = 0.5)
    let mid = clip.evaluate_transform(3.0);
    assert!((mid.x - 0.5).abs() < 0.01);
    assert!((mid.y - 0.5).abs() < 0.01);

    // Smoothing should preserve endpoints and reduce jitter
    clip.smooth_keyframes(2);
    assert_eq!(clip.keyframes.len(), 41);

    // Simplifying a nearly straight path should drastically reduce keyframe count
    clip.simplify_keyframes(0.01);
    assert!(
        clip.keyframes.len() < 10,
        "Expected simplified path < 10 kfs, got {}",
        clip.keyframes.len()
    );
}

#[test]
fn test_clip_split_preserves_keyframes_and_timing() {
    let mut project = Project::default();
    let v1 = project.tracks[0].id;
    let cid = project.alloc_id();
    project.add_clip_to_track(
        v1,
        Clip {
            id: cid,
            name: "Moving Sticker".into(),
            start_time: 0.0,
            duration: 6.0,
            source_in: 0.0,
            transform: Transform::default(),
            keyframes: vec![
                MotionKeyframe {
                    time_offset: 0.0,
                    transform: Transform {
                        x: 0.0,
                        y: 0.0,
                        ..Transform::default()
                    },
                    easing: Easing::Linear,
                },
                MotionKeyframe {
                    time_offset: 6.0,
                    transform: Transform {
                        x: 1.0,
                        y: 1.0,
                        ..Transform::default()
                    },
                    easing: Easing::Linear,
                },
            ],
            mouse_track_armed: false,
            transition_in: ClipTransition::new(TransitionKind::CrossDissolve, 0.5),
            transition_out: ClipTransition::new(TransitionKind::DipToBlack, 0.5),
            content: ClipContent::Text(TextProperties::default()),
        },
    );

    let right_id = project.split_clip(cid, 3.0).expect("split should succeed");
    let (_, left) = project.find_clip(cid).unwrap();
    let (_, right) = project.find_clip(right_id).unwrap();

    assert!((left.duration - 3.0).abs() < 1e-6);
    assert!((right.start_time - 3.0).abs() < 1e-6);
    assert!((right.duration - 3.0).abs() < 1e-6);

    let left_end_tr = left.evaluate_transform(3.0);
    let right_start_tr = right.evaluate_transform(3.0);
    assert!((left_end_tr.x - 0.5).abs() < 0.01);
    assert!((right_start_tr.x - 0.5).abs() < 0.01);
}

#[test]
fn test_compositor_renders_video_moving_image_text_and_drawings_at_multiple_resolutions() {
    let mut cache = MediaCache::new();
    let (mut project, _) = build_demo_project(&mut cache);
    let fonts = FontRegistry::new();

    // Add every drawing tool type onto a drawing overlay to ensure all rasterizers work
    let v3 = project.tracks[2].id;
    let draw_id = project.alloc_id();
    project.add_clip_to_track(
        v3,
        Clip {
            id: draw_id,
            name: "All Tools Test".into(),
            start_time: 0.0,
            duration: 5.0,
            source_in: 0.0,
            transform: Transform::default(),
            keyframes: Vec::new(),
            mouse_track_armed: false,
            transition_in: ClipTransition::default(),
            transition_out: ClipTransition::default(),
            content: ClipContent::Drawing(DrawingProperties {
                strokes: vec![
                    DrawingStroke {
                        tool: DrawingTool::Freehand,
                        color: [255, 50, 50, 255],
                        width_rel: 0.012,
                        points: vec![[0.1, 0.1], [0.2, 0.15], [0.3, 0.1]],
                        appear_at: 0.0,
                    },
                    DrawingStroke {
                        tool: DrawingTool::Highlighter,
                        color: [255, 255, 0, 200],
                        width_rel: 0.03,
                        points: vec![[0.1, 0.5], [0.4, 0.5]],
                        appear_at: 0.0,
                    },
                    DrawingStroke {
                        tool: DrawingTool::Line,
                        color: [50, 255, 100, 255],
                        width_rel: 0.01,
                        points: vec![[0.1, 0.8], [0.4, 0.9]],
                        appear_at: 0.0,
                    },
                    DrawingStroke {
                        tool: DrawingTool::Rect,
                        color: [50, 150, 255, 255],
                        width_rel: 0.01,
                        points: vec![[0.6, 0.1], [0.9, 0.3]],
                        appear_at: 0.0,
                    },
                    DrawingStroke {
                        tool: DrawingTool::FilledRect,
                        color: [100, 100, 255, 180],
                        width_rel: 0.01,
                        points: vec![[0.6, 0.4], [0.75, 0.55]],
                        appear_at: 0.0,
                    },
                    DrawingStroke {
                        tool: DrawingTool::FilledEllipse,
                        color: [255, 100, 200, 220],
                        width_rel: 0.01,
                        points: vec![[0.75, 0.6], [0.9, 0.8]],
                        appear_at: 0.0,
                    },
                ],
                animate_reveal: false,
            }),
        },
    );

    // Render at landscape 16:9, portrait 9:16, and square 1:1
    for (w, h) in [(640, 360), (360, 640), (480, 480)] {
        let f1 = render_frame(&project, &cache, &fonts, 0.5, w, h);
        let f2 = render_frame(&project, &cache, &fonts, 2.5, w, h);
        assert_eq!(f1.width, w);
        assert_eq!(f1.height, h);
        assert_eq!(f1.data.len(), (w * h * 4) as usize);
        // Moving image + animated background must produce visually distinct frames over time
        assert_ne!(f1.data, f2.data, "Frames at 0.5s and 2.5s should differ");
    }
}

#[test]
fn test_audio_mixer_and_export_avi_roundtrip_and_png_sequence() {
    let mut cache = MediaCache::new();
    let (mut project, _) = build_demo_project(&mut cache);
    // Shorten clips to 1.0s for super-fast test export
    for track in &mut project.tracks {
        for clip in &mut track.clips {
            clip.start_time = clip.start_time.min(0.2);
            clip.duration = (1.0 - clip.start_time).max(0.5);
        }
    }
    let fonts = FontRegistry::new();

    // 1. Verify audio mixing produces non-silent stereo signal
    let mixed = mix_audio_range(&project, &cache, 0.0, 24_000, 48_000);
    assert_eq!(mixed.len(), 48_000);
    let max_amp = mixed.iter().fold(0.0_f32, |m, &v| m.max(v.abs()));
    assert!(max_amp > 0.05, "Expected audible audio mix, got peak {max_amp}");

    let tmp_dir = std::env::temp_dir().join(format!("rve_test_{}", std::process::id()));
    std::fs::create_dir_all(&tmp_dir).unwrap();

    // 2. Export pure-Rust AVI (MJPEG + PCM audio) at 480x270 @ 10fps and re-import it!
    let avi_path = tmp_dir.join("test_out.avi");
    let settings = ExportSettings {
        preset: ResolutionPreset::Custom,
        width: 480,
        height: 270,
        fps: 10.0,
        format: ExportFormat::AviMjpeg,
        quality: 80,
        include_audio: true,
        output_path: avi_path.clone(),
    };
    let prog = ExportProgress::new(10, avi_path.clone());
    export_project_sync(&project, &cache, &fonts, &settings, &prog).expect("AVI export failed");
    assert!(avi_path.is_file());
    assert!(std::fs::metadata(&avi_path).unwrap().len() > 5_000);

    // Round-trip decode the exported AVI using our pure-Rust AVI decoder!
    let (frames, fps, w, h, audio_opt) =
        decode_mjpeg_avi(&avi_path).expect("Round-trip AVI decode failed");
    assert_eq!(w, 480);
    assert_eq!(h, 270);
    assert_eq!(frames.len(), 10);
    assert!((fps - 10.0).abs() < 0.2);
    assert!(audio_opt.is_some(), "Exported AVI should contain PCM audio track");

    // 3. Export Animated GIF at vertical 180x320
    let gif_path = tmp_dir.join("test_vertical.gif");
    let gif_settings = ExportSettings {
        preset: ResolutionPreset::Custom,
        width: 180,
        height: 320,
        fps: 6.0,
        format: ExportFormat::AnimatedGif,
        quality: 80,
        include_audio: false,
        output_path: gif_path.clone(),
    };
    let gif_prog = ExportProgress::new(6, gif_path.clone());
    export_project_sync(&project, &cache, &fonts, &gif_settings, &gif_prog)
        .expect("GIF export failed");
    assert!(gif_path.is_file());

    // 4. Export PNG Sequence + WAV at square 240x240
    let seq_path = tmp_dir.join("seq_out");
    let png_settings = ExportSettings {
        preset: ResolutionPreset::Custom,
        width: 240,
        height: 240,
        fps: 4.0,
        format: ExportFormat::PngSequence,
        quality: 90,
        include_audio: true,
        output_path: seq_path.clone(),
    };
    let png_prog = ExportProgress::new(4, seq_path.clone());
    export_project_sync(&project, &cache, &fonts, &png_settings, &png_prog)
        .expect("PNG sequence export failed");
    assert!(seq_path.join("frame_000001.png").is_file());
    assert!(seq_path.join("audio.wav").is_file());

    // 5. Verify Project JSON save & load round-trip
    let proj_path: PathBuf = tmp_dir.join("project.rve.json");
    project.save_to_file(&proj_path).unwrap();
    let loaded = Project::load_from_file(&proj_path).unwrap();
    assert_eq!(loaded.name, project.name);
    assert_eq!(loaded.tracks.len(), project.tracks.len());

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_incremental_in_memory_export_and_bytes_import() {
    use std::sync::Arc;

    let mut cache = MediaCache::new();
    let (mut project, _) = build_demo_project(&mut cache);
    for track in &mut project.tracks {
        for clip in &mut track.clips {
            clip.start_time = clip.start_time.min(0.1);
            clip.duration = (0.5 - clip.start_time).max(0.3);
        }
    }
    let cache = Arc::new(cache);
    let fonts = Arc::new(FontRegistry::new());

    // 1. Incremental in-memory AVI export + round-trip bytes decode & import_bytes
    let avi_settings = ExportSettings {
        preset: ResolutionPreset::Custom,
        width: 320,
        height: 180,
        fps: 8.0,
        format: ExportFormat::AviMjpeg,
        quality: 80,
        include_audio: true,
        output_path: PathBuf::from("web_demo.avi"),
    };
    let avi_prog = ExportProgress::new(4, avi_settings.output_path.clone());
    let mut avi_exp = IncrementalExporter::start(
        project.clone(),
        cache.clone(),
        fonts.clone(),
        avi_settings,
        avi_prog.clone(),
    )
    .expect("Incremental AVI start failed");
    let avi_payload = loop {
        if let Some(done) = avi_exp.step_for_ms(5).expect("AVI step failed") {
            break done;
        }
    };
    assert_eq!(avi_payload.filename, "web_demo.avi");
    assert_eq!(avi_payload.mime_type, "video/x-msvideo");
    assert!(avi_prog.is_finished());

    let (frames, fps, w, h, audio_opt) =
        decode_mjpeg_avi_bytes(&avi_payload.bytes).expect("In-memory AVI decode failed");
    assert_eq!((w, h), (320, 180));
    assert_eq!(frames.len(), 4);
    assert!((fps - 8.0).abs() < 0.2);
    assert!(audio_opt.is_some());

    let mut import_cache = MediaCache::new();
    let imported = import_cache
        .import_bytes(99, avi_payload.filename.clone(), avi_payload.bytes)
        .expect("import_bytes AVI failed");
    assert_eq!((imported.width, imported.height), (320, 180));
    assert!(imported.has_audio);

    // 2. Incremental in-memory Animated GIF export
    let gif_settings = ExportSettings {
        preset: ResolutionPreset::Custom,
        width: 160,
        height: 90,
        fps: 6.0,
        format: ExportFormat::AnimatedGif,
        quality: 80,
        include_audio: false,
        output_path: PathBuf::from("clip.gif"),
    };
    let gif_prog = ExportProgress::new(3, gif_settings.output_path.clone());
    let mut gif_exp = IncrementalExporter::start(
        project.clone(),
        cache.clone(),
        fonts.clone(),
        gif_settings,
        gif_prog,
    )
    .expect("Incremental GIF start failed");
    let gif_payload = loop {
        if let Some(done) = gif_exp.step_for_ms(5).expect("GIF step failed") {
            break done;
        }
    };
    assert!(gif_payload.bytes.starts_with(b"GIF89a"));
    assert_eq!(*gif_payload.bytes.last().unwrap(), 0x3B);

    // 3. Incremental in-memory PNG Sequence + WAV ZIP export
    let zip_settings = ExportSettings {
        preset: ResolutionPreset::Custom,
        width: 160,
        height: 160,
        fps: 4.0,
        format: ExportFormat::PngSequence,
        quality: 90,
        include_audio: true,
        output_path: PathBuf::from("frames.png"),
    };
    let zip_prog = ExportProgress::new(2, zip_settings.output_path.clone());
    let mut zip_exp = IncrementalExporter::start(
        project.clone(),
        cache.clone(),
        fonts.clone(),
        zip_settings,
        zip_prog,
    )
    .expect("Incremental PNG ZIP start failed");
    let zip_payload = loop {
        if let Some(done) = zip_exp.step_for_ms(5).expect("ZIP step failed") {
            break done;
        }
    };
    assert_eq!(zip_payload.filename, "frames.zip");
    assert!(zip_payload.bytes.starts_with(b"PK\x03\x04"));
    assert!(zip_payload
        .bytes
        .windows(b"frame_000001.png".len())
        .any(|w| w == b"frame_000001.png"));
    assert!(zip_payload
        .bytes
        .windows(b"audio.wav".len())
        .any(|w| w == b"audio.wav"));
}

#[test]
fn test_all_transition_kinds_render_and_blend_between_clips() {
    let from = RgbaFrame::new(96, 64, [220, 40, 40, 255]);
    let to = RgbaFrame::new(96, 64, [40, 80, 230, 255]);

    for &kind in TransitionKind::ACTIVE_ALL {
        // Test A -> B transition at start (0.0), middle (0.5), and end (1.0)
        let mut f_start = RgbaFrame::new(96, 64, [0, 0, 0, 255]);
        let mut f_mid = RgbaFrame::new(96, 64, [0, 0, 0, 255]);
        let mut f_end = RgbaFrame::new(96, 64, [0, 0, 0, 255]);

        composite_transition(&mut f_start, Some(&from), Some(&to), kind, 0.0);
        composite_transition(&mut f_mid, Some(&from), Some(&to), kind, 0.5);
        composite_transition(&mut f_end, Some(&from), Some(&to), kind, 1.0);

        assert_eq!(
            f_start.data, from.data,
            "Transition {kind:?} at p=0.0 should match `from` frame"
        );
        assert_eq!(
            f_end.data, to.data,
            "Transition {kind:?} at p=1.0 should match `to` frame"
        );
        assert_ne!(
            f_mid.data, from.data,
            "Transition {kind:?} at p=0.5 should differ from `from`"
        );
        assert_ne!(
            f_mid.data, to.data,
            "Transition {kind:?} at p=0.5 should differ from `to`"
        );

        // Also test standalone transition IN (None -> Some) and OUT (Some -> None)
        let mut solo_in = RgbaFrame::new(96, 64, [10, 12, 16, 255]);
        let mut solo_out = RgbaFrame::new(96, 64, [10, 12, 16, 255]);
        composite_transition(&mut solo_in, None, Some(&to), kind, 0.5);
        composite_transition(&mut solo_out, Some(&from), None, kind, 0.5);
        assert_eq!(solo_in.data.len(), 96 * 64 * 4);
        assert_eq!(solo_out.data.len(), 96 * 64 * 4);
    }

    // Verify adjacent same-track A->B clip transition through full render_frame pipeline
    let mut cache = MediaCache::new();
    let (project, _) = build_demo_project(&mut cache);
    let fonts = FontRegistry::new();
    // In demo project, Video 1 has Part 1 (0..4s) and Part 2 (4..8s, IrisCircle 0.9s)
    let before_cut = render_frame(&project, &cache, &fonts, 3.9, 160, 90);
    let mid_iris = render_frame(&project, &cache, &fonts, 4.45, 160, 90);
    let after_iris = render_frame(&project, &cache, &fonts, 5.1, 160, 90);
    assert_ne!(before_cut.data, mid_iris.data);
    assert_ne!(mid_iris.data, after_iris.data);
}

#[test]
fn test_collapsible_scene_groups_behavior_and_persistence() {
    let mut cache = MediaCache::new();
    let (mut project, _) = build_demo_project(&mut cache);
    let fonts = FontRegistry::new();

    assert_eq!(project.scene_groups.len(), 2);
    let visual_gid = project.scene_groups[0].id;
    let audio_gid = project.scene_groups[1].id;

    // 1. Bounds & collapsing
    let (min_s, max_e, clip_count) = project
        .scene_group_bounds(visual_gid)
        .expect("visual scene group should have clips");
    assert!((min_s - 0.0).abs() < 1e-6);
    assert!((max_e - 8.0).abs() < 1e-6);
    assert!(clip_count >= 4);

    assert!(!project.get_scene_group(visual_gid).unwrap().collapsed);
    project.toggle_scene_group_collapsed(visual_gid);
    assert!(project.get_scene_group(visual_gid).unwrap().collapsed);

    project.set_all_scene_groups_collapsed(false);
    assert!(project.scene_groups.iter().all(|g| !g.collapsed));
    project.set_all_scene_groups_collapsed(true);
    assert!(project.scene_groups.iter().all(|g| g.collapsed));

    // 2. Group-level hide silences visual tracks in compositor
    let visible_frame = render_frame(&project, &cache, &fonts, 2.0, 128, 72);
    project.get_scene_group_mut(visual_gid).unwrap().hidden = true;
    let hidden_frame = render_frame(&project, &cache, &fonts, 2.0, 128, 72);
    let bg_only = RgbaFrame::new(128, 72, project.background_color);
    assert_ne!(visible_frame.data, bg_only.data);
    assert_eq!(hidden_frame.data, bg_only.data);
    project.get_scene_group_mut(visual_gid).unwrap().hidden = false;

    // 3. Group-level mute silences audio tracks in mixer
    let audible = mix_audio_range(&project, &cache, 1.0, 4800, 48_000);
    let peak_before = audible.iter().fold(0.0_f32, |m, &v| m.max(v.abs()));
    assert!(peak_before > 0.05);
    project.get_scene_group_mut(audio_gid).unwrap().muted = true;
    let muted = mix_audio_range(&project, &cache, 1.0, 4800, 48_000);
    let peak_after = muted.iter().fold(0.0_f32, |m, &v| m.max(v.abs()));
    assert!(peak_after < 1e-6);
    project.get_scene_group_mut(audio_gid).unwrap().muted = false;

    // 4. Shifting scene group moves all clips together and clamps >= 0.0
    let applied = project.shift_scene_group_clips(visual_gid, 1.5);
    assert!((applied - 1.5).abs() < 1e-6);
    let (new_min, new_max, _) = project.scene_group_bounds(visual_gid).unwrap();
    assert!((new_min - 1.5).abs() < 1e-6);
    assert!((new_max - 9.5).abs() < 1e-6);

    // Trying to shift past 0.0 clamps to -1.5
    let clamped = project.shift_scene_group_clips(visual_gid, -5.0);
    assert!((clamped - (-1.5)).abs() < 1e-6);
    let (reset_min, _, _) = project.scene_group_bounds(visual_gid).unwrap();
    assert!(reset_min.abs() < 1e-6);

    // Locked scene group refuses shifts
    project.get_scene_group_mut(visual_gid).unwrap().locked = true;
    assert_eq!(project.shift_scene_group_clips(visual_gid, 2.0), 0.0);
    project.get_scene_group_mut(visual_gid).unwrap().locked = false;

    // 5. JSON round-trip preserves scene groups and transitions
    let json = project.to_json_bytes().expect("serialize failed");
    let reloaded = Project::from_json_bytes(&json).expect("deserialize failed");
    assert_eq!(reloaded.scene_groups.len(), 2);
    assert_eq!(reloaded.scene_groups[0].collapsed, true);
    assert_eq!(
        reloaded.tracks[0].clips[1].transition_in.kind,
        TransitionKind::IrisCircle
    );

    // 6. Ungroup preserves tracks and removes scene group
    let track_count_before = project.tracks.len();
    assert!(project.ungroup_scene_group(visual_gid));
    assert_eq!(project.tracks.len(), track_count_before);
    assert_eq!(project.scene_groups.len(), 1);
    assert!(project.tracks[0].scene_group_id.is_none());
}
