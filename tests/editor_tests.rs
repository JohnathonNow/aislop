use rust_video_editor::audio::mix_audio_range;
use rust_video_editor::compositor::{
    apply_chroma_key, composite_transition, render_frame, sample_clip_source_color, FontRegistry,
};
use rust_video_editor::export::{export_project_sync, ExportProgress, IncrementalExporter};
use rust_video_editor::media::{
    decode_mjpeg_avi, decode_mjpeg_avi_bytes, generate_greenscreen_demo_frame, MediaCache,
    RgbaFrame,
};
use rust_video_editor::model::{
    AudioProperties, ChromaKeyFilter, Clip, ClipContent, ClipTransition, DrawingProperties,
    DrawingStroke, DrawingTool, Easing, ExportFormat, ExportSettings, MediaAsset, MediaKind,
    MotionKeyframe, Project, ResolutionPreset, TextProperties, TrackKind, Transform,
    TransitionKind,
};
use rust_video_editor::ui::build_demo_project;
use std::path::PathBuf;

#[test]
fn test_keyframe_motion_and_mouse_path_processing() {
    let mut clip = Clip::new(
        1,
        "Tracked Image",
        1.0,
        4.0,
        ClipContent::Image { asset_id: 10 },
    );
    clip.mouse_track_armed = true;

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
    let mut moving_clip = Clip::new(
        cid,
        "Moving Sticker",
        0.0,
        6.0,
        ClipContent::Text(TextProperties::default()),
    );
    moving_clip.keyframes = vec![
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
    ];
    moving_clip.transition_in = ClipTransition::new(TransitionKind::CrossDissolve, 0.5);
    moving_clip.transition_out = ClipTransition::new(TransitionKind::DipToBlack, 0.5);
    project.add_clip_to_track(v1, moving_clip);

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
        Clip::new(
            draw_id,
            "All Tools Test",
            0.0,
            5.0,
            ClipContent::Drawing(DrawingProperties {
                strokes: vec![
                    DrawingStroke {
                        tool: DrawingTool::Freehand,
                        color: [255, 50, 50, 255],
                        width_rel: 0.012,
                        points: vec![[0.1, 0.1], [0.2, 0.15], [0.3, 0.1]],
                        appear_at: 0.0,
                        point_times: Vec::new(),
                        disappear_at: None,
                    },
                    DrawingStroke {
                        tool: DrawingTool::Highlighter,
                        color: [255, 255, 0, 200],
                        width_rel: 0.03,
                        points: vec![[0.1, 0.5], [0.4, 0.5]],
                        appear_at: 0.0,
                        point_times: Vec::new(),
                        disappear_at: None,
                    },
                    DrawingStroke {
                        tool: DrawingTool::Line,
                        color: [50, 255, 100, 255],
                        width_rel: 0.01,
                        points: vec![[0.1, 0.8], [0.4, 0.9]],
                        appear_at: 0.0,
                        point_times: Vec::new(),
                        disappear_at: None,
                    },
                    DrawingStroke {
                        tool: DrawingTool::Rect,
                        color: [50, 150, 255, 255],
                        width_rel: 0.01,
                        points: vec![[0.6, 0.1], [0.9, 0.3]],
                        appear_at: 0.0,
                        point_times: Vec::new(),
                        disappear_at: None,
                    },
                    DrawingStroke {
                        tool: DrawingTool::FilledRect,
                        color: [100, 100, 255, 180],
                        width_rel: 0.01,
                        points: vec![[0.6, 0.4], [0.75, 0.55]],
                        appear_at: 0.0,
                        point_times: Vec::new(),
                        disappear_at: None,
                    },
                    DrawingStroke {
                        tool: DrawingTool::FilledEllipse,
                        color: [255, 100, 200, 220],
                        width_rel: 0.01,
                        points: vec![[0.75, 0.6], [0.9, 0.8]],
                        appear_at: 0.0,
                        point_times: Vec::new(),
                        disappear_at: None,
                    },
                ],
                animate_reveal: false,
                playback_speed: 1.0,
            }),
        ),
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
        ..ExportSettings::default()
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
        ..ExportSettings::default()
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
        ..ExportSettings::default()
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
        ..ExportSettings::default()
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
        ..ExportSettings::default()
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
        ..ExportSettings::default()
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

#[test]
fn test_timed_drawing_recording_replay_speed_undo_and_split() {
    use rust_video_editor::compositor::rasterize_drawing;
    use rust_video_editor::ui::EditorApp;

    // 1. Test real-time (1.0x), sped-up (2.0x), and slowed-down (0.5x) timed freehand & shape replay
    let mut props = DrawingProperties {
        strokes: vec![
            // Freehand stroke drawn from t=1.0s to t=3.0s across the middle row (y=0.5, x=0.1 -> 0.9)
            DrawingStroke {
                tool: DrawingTool::Freehand,
                color: [255, 40, 40, 255],
                width_rel: 0.05,
                points: vec![[0.1, 0.5], [0.5, 0.5], [0.9, 0.5]],
                appear_at: 1.0,
                point_times: vec![1.0, 2.0, 3.0],
                disappear_at: Some(4.5), // Recorded undo/clear at t=4.5s
            },
            // Shape stroke dragged dynamically from t=2.0s to t=4.0s
            DrawingStroke {
                tool: DrawingTool::FilledRect,
                color: [40, 220, 90, 255],
                width_rel: 0.02,
                points: vec![[0.1, 0.1], [0.3, 0.3], [0.5, 0.35]],
                appear_at: 2.0,
                point_times: vec![2.0, 3.0, 4.0],
                disappear_at: None,
            },
        ],
        animate_reveal: true,
        playback_speed: 1.0,
    };

    assert!(props.has_recorded_timing());
    assert!((props.recorded_duration() - 4.5).abs() < 1e-6);

    let render_at = |p: &DrawingProperties, local_t: f64| -> RgbaFrame {
        let mut frame = RgbaFrame::new(100, 100, [0, 0, 0, 255]);
        rasterize_drawing(&mut frame, p, local_t, 6.0, 1.0);
        frame
    };

    // At 1.0x real-time:
    // t=0.5s: nothing drawn yet
    let f_before = render_at(&props, 0.5);
    assert_eq!(f_before.get_pixel(10, 50), [0, 0, 0, 255]);
    assert_eq!(f_before.get_pixel(50, 50), [0, 0, 0, 255]);

    // t=1.5s: interpolated midpoint between x=0.1 (t=1.0) and x=0.5 (t=2.0) => x=0.3 is drawn, x=0.5 is NOT yet drawn
    let f_quarter = render_at(&props, 1.5);
    assert!(f_quarter.get_pixel(25, 50)[0] > 200, "Expected red stroke drawn up to x=0.3");
    assert_eq!(f_quarter.get_pixel(50, 50), [0, 0, 0, 255], "x=0.5 should not be drawn yet at t=1.5s");

    // t=2.5s: x=0.5 is drawn, x=0.7 is drawn (interpolated), x=0.9 is NOT yet drawn; green rect partially dragged (up to x=0.2)
    let f_mid = render_at(&props, 2.5);
    assert!(f_mid.get_pixel(50, 50)[0] > 200);
    assert!(f_mid.get_pixel(65, 50)[0] > 200);
    assert_eq!(f_mid.get_pixel(90, 50), [0, 0, 0, 255]);
    assert!(f_mid.get_pixel(15, 15)[1] > 180, "Green rect should have started growing at t=2.5s");
    assert_eq!(f_mid.get_pixel(45, 25), [0, 0, 0, 255], "Green rect should not have reached x=0.45 yet");

    // t=4.0s: both strokes finished
    let f_full = render_at(&props, 4.0);
    assert!(f_full.get_pixel(88, 50)[0] > 200);
    assert!(f_full.get_pixel(45, 25)[1] > 180);

    // t=4.6s: red stroke disappeared via recorded undo at t=4.5s, green rect remains
    let f_after_undo = render_at(&props, 4.6);
    assert_eq!(f_after_undo.get_pixel(50, 50), [0, 0, 0, 255], "Red stroke should disappear at t=4.5s");
    assert!(f_after_undo.get_pixel(45, 25)[1] > 180, "Green rect should remain visible");

    // 2. Sped-up replay (2.0x): t=1.0s plays recorded eval_time=2.0s; t=2.0s plays eval_time=4.0s; t=2.3s plays eval_time=4.6s
    props.playback_speed = 2.0;
    assert!((props.effective_playback_duration() - 2.25).abs() < 1e-6);
    let f_fast_mid = render_at(&props, 1.0);
    assert!(f_fast_mid.get_pixel(50, 50)[0] > 200, "At 2.0x speed, x=0.5 should be drawn by t=1.0s");
    let f_fast_undo = render_at(&props, 2.3);
    assert_eq!(f_fast_undo.get_pixel(50, 50), [0, 0, 0, 255], "At 2.0x speed, undo at 4.5s occurs at t=2.25s");

    // 3. Slowed-down replay (0.5x): t=3.0s plays eval_time=1.5s (only up to x=0.3!)
    props.playback_speed = 0.5;
    assert!((props.effective_playback_duration() - 9.0).abs() < 1e-6);
    let f_slow = render_at(&props, 3.0);
    assert!(f_slow.get_pixel(25, 50)[0] > 200);
    assert_eq!(f_slow.get_pixel(50, 50), [0, 0, 0, 255], "At 0.5x speed, t=3.0s corresponds to eval_time=1.5s");

    // 4. Baking playback speed updates timestamps and resets playback_speed to 1.0
    props.playback_speed = 2.0;
    props.bake_playback_speed();
    assert!((props.playback_speed - 1.0).abs() < 1e-6);
    assert!((props.strokes[0].appear_at - 0.5).abs() < 1e-6);
    assert!((props.strokes[0].point_times[2] - 1.5).abs() < 1e-6);
    assert!((props.strokes[0].disappear_at.unwrap() - 2.25).abs() < 1e-6);

    // 5. Clip splitting mid-stroke preserves visual continuity across the split boundary
    let mut project = Project::default();
    let v3 = project.tracks[2].id;
    let draw_cid = project.alloc_id();
    project.add_clip_to_track(
        v3,
        Clip::new(
            draw_cid,
            "Timed Sketch",
            0.0,
            6.0,
            ClipContent::Drawing(DrawingProperties {
                strokes: vec![DrawingStroke {
                    tool: DrawingTool::Freehand,
                    color: [255, 80, 80, 255],
                    width_rel: 0.05,
                    points: vec![[0.1, 0.5], [0.9, 0.5]],
                    appear_at: 0.0,
                    point_times: vec![0.0, 4.0],
                    disappear_at: None,
                }],
                animate_reveal: true,
                playback_speed: 1.0,
            }),
        ),
    );
    let right_id = project.split_clip(draw_cid, 2.0).expect("split drawing clip");
    let (_, right_clip) = project.find_clip(right_id).unwrap();
    if let ClipContent::Drawing(right_props) = &right_clip.content {
        // At right clip's t=0.0 (original t=2.0), the stroke must already reach x=0.5!
        let f_right_start = render_at(right_props, 0.0);
        assert!(
            f_right_start.get_pixel(45, 50)[0] > 200,
            "Split right clip should preserve drawn portion up to midpoint"
        );
        assert_eq!(
            f_right_start.get_pixel(75, 50),
            [0, 0, 0, 255],
            "Split right clip should not draw beyond midpoint at t=0.0"
        );
        // At right clip's t=2.0 (original t=4.0), stroke finishes at x=0.9
        let f_right_end = render_at(right_props, 2.0);
        assert!(f_right_end.get_pixel(88, 50)[0] > 200);
    } else {
        panic!("Expected Drawing clip");
    }

    // 6. EditorApp drawing recorder workflow (start, commit strokes, record undo/clear, stop)
    let mut app = EditorApp::new(false);
    app.drawing_recorder.record_speed = 0.5; // slow-mo canvas -> 2x faster drawing
    app.start_drawing_recording(None);
    assert!(app.drawing_recorder.active);
    let target_cid = app.drawing_recorder.target_clip_id.expect("target clip created");

    // Simulate drawing stroke 1 at playhead 0.5s -> 1.0s
    app.playhead = 0.5;
    app.drawing.active_stroke = Some(DrawingStroke {
        tool: DrawingTool::Freehand,
        color: [255, 0, 0, 255],
        width_rel: 0.01,
        points: vec![[0.1, 0.1], [0.4, 0.4]],
        appear_at: 0.5,
        point_times: vec![0.5, 1.0],
        disappear_at: None,
    });
    app.playhead = 1.0;
    app.commit_active_drawing_stroke();
    assert_eq!(app.drawing_recorder.recorded_strokes, 1);

    // Record a timed undo at playhead 2.0s
    app.playhead = 2.0;
    assert!(app.record_drawing_undo_op());
    app.stop_drawing_recording();
    assert!(!app.drawing_recorder.active);

    let (_, rec_clip) = app.project.find_clip(target_cid).unwrap();
    if let ClipContent::Drawing(rec_props) = &rec_clip.content {
        assert!(rec_props.animate_reveal);
        assert_eq!(rec_props.strokes.len(), 1);
        assert_eq!(rec_props.strokes[0].disappear_at, Some(2.0));
    } else {
        panic!("Expected drawing clip");
    }

    // 7. Backwards-compatible JSON deserialization (legacy DrawingProperties without new fields)
    let legacy_json = r#"{
        "strokes": [{
            "tool": "Line",
            "color": [255, 255, 255, 255],
            "width_rel": 0.01,
            "points": [[0.0, 0.0], [1.0, 1.0]],
            "appear_at": 0.25
        }],
        "animate_reveal": true
    }"#;
    let parsed: DrawingProperties =
        serde_json::from_str(legacy_json).expect("legacy drawing JSON should deserialize");
    assert!((parsed.playback_speed - 1.0).abs() < 1e-6);
    assert!(parsed.strokes[0].point_times.is_empty());
    assert_eq!(parsed.strokes[0].disappear_at, None);

    // Round-trip JSON with recorded timing
    let serialized = project.to_json_bytes().expect("serialize project");
    let reloaded = Project::from_json_bytes(&serialized).expect("reload project");
    let (_, reloaded_clip) = reloaded.find_clip(right_id).unwrap();
    if let ClipContent::Drawing(rp) = &reloaded_clip.content {
        assert!(rp.has_recorded_timing());
        assert!((rp.playback_speed - 1.0).abs() < 1e-6);
    } else {
        panic!("Expected Drawing clip after round-trip");
    }
}

#[test]
fn test_chromakey_filter_despill_feather_compositing_eyedropper_and_persistence() {
    use rust_video_editor::ui::EditorApp;
    use std::sync::Arc;

    // 1. Direct pixel-level chromakey test: studio green, bright green, skin tone, red, white, black, and green-spilled gray
    let mut frame = RgbaFrame::new(8, 2, [0, 210, 40, 255]);
    let pixels: [[u8; 4]; 8] = [
        [0, 210, 40, 255],   // 0: exact key green -> transparent
        [0, 255, 0, 255],    // 1: pure digital green -> transparent
        [0, 177, 64, 255],   // 2: studio green -> transparent
        [220, 175, 145, 255],// 3: skin tone -> opaque & untouched
        [210, 45, 55, 255],  // 4: red foreground -> opaque & untouched
        [255, 255, 255, 255],// 5: pure white -> opaque
        [0, 0, 0, 255],      // 6: pure black -> opaque
        [125, 145, 125, 255],// 7: mildly green-spilled gray hair -> opaque & despilled toward neutral gray
    ];
    for y in 0..2 {
        for (x, px) in pixels.iter().enumerate() {
            let idx = (y * 8 + x) * 4;
            frame.data[idx..idx + 4].copy_from_slice(px);
        }
    }

    let filter = ChromaKeyFilter {
        spill_suppression: 1.0,
        ..ChromaKeyFilter::green_screen()
    };
    let keyed = apply_chroma_key(&frame, &filter);

    assert_eq!(keyed.get_pixel(0, 0)[3], 0, "Exact green should be transparent");
    assert_eq!(keyed.get_pixel(1, 0)[3], 0, "Pure digital green should be transparent");
    assert_eq!(keyed.get_pixel(2, 0)[3], 0, "Studio green should be transparent");
    assert_eq!(keyed.get_pixel(3, 0)[3], 255, "Skin tone should remain opaque");
    assert_eq!(keyed.get_pixel(4, 0)[3], 255, "Red foreground should remain opaque");
    assert_eq!(keyed.get_pixel(5, 0)[3], 255, "White should remain opaque");
    assert_eq!(keyed.get_pixel(6, 0)[3], 255, "Black should remain opaque");
    assert_eq!(keyed.get_pixel(7, 0)[3], 255, "Mildly spilled gray should remain opaque");

    // Skin tone & red must remain unchanged by despill
    assert_eq!(keyed.get_pixel(3, 0), [220, 175, 145, 255]);
    assert_eq!(keyed.get_pixel(4, 0), [210, 45, 55, 255]);

    // Green-spilled gray [125, 145, 125] should have green excess significantly reduced
    let despilled = keyed.get_pixel(7, 0);
    let orig_green_excess = 145i32 - 125i32;
    let new_green_excess = (despilled[1] as i32 - despilled[0] as i32).abs();
    assert!(
        new_green_excess < orig_green_excess / 2,
        "Expected despill to neutralize green tint, got {:?}",
        despilled
    );

    // 2. Smoothness produces partial alpha on transition-band colors
    let mut smooth_frame = RgbaFrame::new(2, 1, [0, 0, 0, 255]);
    // Distance from [0, 210, 40] to a muted sage green falls inside [similarity, similarity+smoothness]
    smooth_frame.data[0..4].copy_from_slice(&[80, 175, 95, 255]);
    smooth_frame.data[4..8].copy_from_slice(&[200, 40, 40, 255]);
    let smooth_filter = ChromaKeyFilter {
        enabled: true,
        key_color: [0, 210, 40],
        similarity: 0.15,
        smoothness: 0.25,
        spill_suppression: 0.0,
        luma_weight: 0.20,
        edge_feather: 0.0,
        invert: false,
    };
    let smooth_keyed = apply_chroma_key(&smooth_frame, &smooth_filter);
    let mid_a = smooth_keyed.get_pixel(0, 0)[3];
    assert!(
        mid_a > 0 && mid_a < 255,
        "Expected partial alpha in smoothness band, got {mid_a}"
    );
    assert_eq!(smooth_keyed.get_pixel(1, 0)[3], 255);

    // 3. Invert mask keeps key color and removes foreground
    let inverted = apply_chroma_key(
        &frame,
        &ChromaKeyFilter {
            invert: true,
            ..ChromaKeyFilter::green_screen()
        },
    );
    assert_eq!(inverted.get_pixel(0, 0)[3], 255, "Inverted mask keeps green");
    assert_eq!(inverted.get_pixel(4, 0)[3], 0, "Inverted mask removes red");

    // 4. Edge feather blurs hard alpha boundary
    let mut edge_frame = RgbaFrame::new(16, 16, [0, 210, 40, 255]);
    for y in 0..16 {
        for x in 8..16 {
            let idx = (y * 16 + x) * 4;
            edge_frame.data[idx..idx + 4].copy_from_slice(&[220, 50, 50, 255]);
        }
    }
    let feathered = apply_chroma_key(
        &edge_frame,
        &ChromaKeyFilter {
            edge_feather: 0.8,
            ..ChromaKeyFilter::green_screen()
        },
    );
    let seam_left = feathered.get_pixel(7, 8)[3];
    let seam_right = feathered.get_pixel(8, 8)[3];
    assert!(
        seam_left > 0 && seam_left < 255 && seam_right > 0 && seam_right < 255,
        "Expected feathered alpha seam, got left={seam_left}, right={seam_right}"
    );

    // 5. Blue screen & Black luma presets
    let mut blue_test = RgbaFrame::new(2, 1, [0, 71, 187, 255]);
    blue_test.data[4..8].copy_from_slice(&[240, 180, 50, 255]);
    let blue_keyed = apply_chroma_key(&blue_test, &ChromaKeyFilter::blue_screen());
    assert_eq!(blue_keyed.get_pixel(0, 0)[3], 0);
    assert_eq!(blue_keyed.get_pixel(1, 0)[3], 255);

    let mut black_test = RgbaFrame::new(2, 1, [5, 5, 5, 255]);
    black_test.data[4..8].copy_from_slice(&[240, 240, 240, 255]);
    let black_keyed = apply_chroma_key(&black_test, &ChromaKeyFilter::black_luma());
    assert_eq!(black_keyed.get_pixel(0, 0)[3], 0);
    assert_eq!(black_keyed.get_pixel(1, 0)[3], 255);

    // 6. Full multi-track compositor test: keyed green-screen video over solid blue background video
    let mut project = Project::default();
    let mut cache = MediaCache::new();
    let fonts = FontRegistry::new();

    let bg_asset_id = project.alloc_id();
    cache
        .images
        .insert(bg_asset_id, Arc::new(RgbaFrame::new(160, 90, [30, 60, 210, 255])));
    project.assets.push(MediaAsset {
        id: bg_asset_id,
        name: "Blue BG".into(),
        path: PathBuf::from("bg.png"),
        kind: MediaKind::Image,
        duration: 5.0,
        width: 160,
        height: 90,
        fps: 30.0,
        has_audio: false,
        procedural_tag: None,
    });

    let gs_asset_id = project.alloc_id();
    project.assets.push(MediaAsset {
        id: gs_asset_id,
        name: "Green Screen Demo".into(),
        path: PathBuf::from("<procedural:demo_greenscreen>"),
        kind: MediaKind::ProceduralDemo,
        duration: 5.0,
        width: 160,
        height: 90,
        fps: 30.0,
        has_audio: false,
        procedural_tag: Some("demo_greenscreen".into()),
    });

    let v1 = project.tracks[0].id;
    let v2 = project.tracks[1].id;
    let bg_cid = project.alloc_id();
    project.add_clip_to_track(
        v1,
        Clip::new(
            bg_cid,
            "BG",
            0.0,
            5.0,
            ClipContent::Image {
                asset_id: bg_asset_id,
            },
        ),
    );
    let gs_cid = project.alloc_id();
    let mut gs_clip = Clip::new(
        gs_cid,
        "GS Video",
        0.0,
        5.0,
        ClipContent::Video {
            asset_id: gs_asset_id,
            audio: AudioProperties::default(),
        },
    );
    gs_clip.chroma_key = ChromaKeyFilter::green_screen();
    project.add_clip_to_track(v2, gs_clip);

    let rendered = render_frame(&project, &cache, &fonts, 0.0, 160, 90);
    // Corner (5, 5) is green screen in the raw demo frame -> must reveal the blue background underneath!
    let raw_gs = generate_greenscreen_demo_frame(160, 90, 0.0);
    assert!(raw_gs.get_pixel(5, 5)[1] > 140, "Raw green screen corner should be green");
    let corner = rendered.get_pixel(5, 5);
    assert!(
        corner[2] > 180 && corner[1] < 90,
        "Keyed corner should reveal blue background, got {:?}",
        corner
    );
    // Center torso area (80, 68) is coral/crimson subject -> must remain visible (reddish, not blue)!
    let torso = rendered.get_pixel(80, 68);
    assert!(
        torso[0] > 150 && torso[0] > torso[2],
        "Foreground subject should remain visible on top of background, got {:?}",
        torso
    );

    // 7. Eyedropper source-color sampler samples the UN-KEYED green screen even while chromakey is enabled!
    let (_, gs_clip) = project.find_clip(gs_cid).unwrap();
    let sampled_corner =
        sample_clip_source_color(&project, &cache, gs_clip, 0.0, 160, 90, 0.04, 0.05)
            .expect("should sample inside clip");
    assert!(
        sampled_corner[1] > 140 && sampled_corner[0] < 40,
        "Eyedropper should sample raw un-keyed green backdrop, got {:?}",
        sampled_corner
    );

    // 8. Splitting a clip preserves ChromaKeyFilter on both halves, and JSON round-trips cleanly
    let right_id = project.split_clip(gs_cid, 2.5).expect("split should succeed");
    let (_, left_c) = project.find_clip(gs_cid).unwrap();
    let (_, right_c) = project.find_clip(right_id).unwrap();
    assert!(left_c.chroma_key.enabled);
    assert_eq!(left_c.chroma_key, right_c.chroma_key);

    let json = project.to_json_bytes().expect("serialize");
    let reloaded = Project::from_json_bytes(&json).expect("deserialize");
    let (_, reloaded_c) = reloaded.find_clip(right_id).unwrap();
    assert_eq!(reloaded_c.chroma_key, ChromaKeyFilter::green_screen());

    // Backwards compatibility: legacy Clip JSON without `chroma_key` deserializes with disabled default
    let legacy_clip_json = r#"{
        "id": 42,
        "name": "Legacy Video",
        "start_time": 0.0,
        "duration": 3.0,
        "source_in": 0.0,
        "transform": {"x": 0.5, "y": 0.5, "scale_x": 1.0, "scale_y": 1.0, "rotation_deg": 0.0, "opacity": 1.0},
        "keyframes": [],
        "mouse_track_armed": false,
        "content": {"Image": {"asset_id": 1}}
    }"#;
    let legacy_clip: Clip =
        serde_json::from_str(legacy_clip_json).expect("legacy clip JSON should deserialize");
    assert!(!legacy_clip.chroma_key.enabled);

    // 9. EditorApp helper adds sample green-screen video with chromakey enabled
    let mut app = EditorApp::new(false);
    app.add_sample_greenscreen_video();
    let sel = app.selected_clip.expect("sample green-screen clip should be selected");
    let (_, added) = app.project.find_clip(sel).unwrap();
    assert!(added.chroma_key.enabled);
    assert!(added.supports_chroma_key());
}

fn mp4_box(fourcc: &[u8; 4], payload: &[u8]) -> Vec<u8> {
    let total = (8 + payload.len()) as u32;
    let mut out = Vec::with_capacity(total as usize);
    out.extend_from_slice(&total.to_be_bytes());
    out.extend_from_slice(fourcc);
    out.extend_from_slice(payload);
    out
}

/// Builds a minimal spec-compliant ISO BMFF (MP4/MOV) file with a single video track.
fn build_test_mp4(codec_fourcc: &[u8; 4], width: u16, height: u16, fps: u32, samples: &[Vec<u8>]) -> Vec<u8> {
    let ftyp = mp4_box(b"ftyp", b"isom\x00\x00\x02\x00isommp41");

    // mdat payload holds concatenated video frames
    let mut mdat_payload = Vec::new();
    for s in samples {
        mdat_payload.extend_from_slice(s);
    }
    let mdat_offset = (ftyp.len() + 8) as u32;
    let mdat = mp4_box(b"mdat", &mdat_payload);

    // mdhd (v0, 24 bytes)
    let timescale = fps * 1000;
    let duration = (samples.len() as u32) * 1000;
    let mut mdhd_payload = vec![0u8; 24];
    mdhd_payload[12..16].copy_from_slice(&timescale.to_be_bytes());
    mdhd_payload[16..20].copy_from_slice(&duration.to_be_bytes());
    let mdhd = mp4_box(b"mdhd", &mdhd_payload);

    // hdlr (vide)
    let mut hdlr_payload = vec![0u8; 24];
    hdlr_payload[8..12].copy_from_slice(b"vide");
    let hdlr = mp4_box(b"hdlr", &hdlr_payload);

    // stsd (VisualSampleEntry)
    let mut entry_payload = vec![0u8; 78];
    entry_payload[24..26].copy_from_slice(&width.to_be_bytes());
    entry_payload[26..28].copy_from_slice(&height.to_be_bytes());
    let sample_entry = mp4_box(codec_fourcc, &entry_payload);
    let mut stsd_payload = Vec::new();
    stsd_payload.extend_from_slice(&0u32.to_be_bytes()); // version + flags
    stsd_payload.extend_from_slice(&1u32.to_be_bytes()); // entry_count = 1
    stsd_payload.extend_from_slice(&sample_entry);
    let stsd = mp4_box(b"stsd", &stsd_payload);

    // stts (all samples have delta = 1000 ticks)
    let mut stts_payload = Vec::new();
    stts_payload.extend_from_slice(&0u32.to_be_bytes());
    stts_payload.extend_from_slice(&1u32.to_be_bytes());
    stts_payload.extend_from_slice(&(samples.len() as u32).to_be_bytes());
    stts_payload.extend_from_slice(&1000u32.to_be_bytes());
    let stts = mp4_box(b"stts", &stts_payload);

    // stsc (1 chunk containing all samples)
    let mut stsc_payload = Vec::new();
    stsc_payload.extend_from_slice(&0u32.to_be_bytes());
    stsc_payload.extend_from_slice(&1u32.to_be_bytes());
    stsc_payload.extend_from_slice(&1u32.to_be_bytes()); // first_chunk = 1
    stsc_payload.extend_from_slice(&(samples.len() as u32).to_be_bytes());
    stsc_payload.extend_from_slice(&1u32.to_be_bytes()); // sample_desc_idx = 1
    let stsc = mp4_box(b"stsc", &stsc_payload);

    // stsz
    let mut stsz_payload = Vec::new();
    stsz_payload.extend_from_slice(&0u32.to_be_bytes());
    stsz_payload.extend_from_slice(&0u32.to_be_bytes()); // variable sizes
    stsz_payload.extend_from_slice(&(samples.len() as u32).to_be_bytes());
    for s in samples {
        stsz_payload.extend_from_slice(&(s.len() as u32).to_be_bytes());
    }
    let stsz = mp4_box(b"stsz", &stsz_payload);

    // stco (single chunk pointing to start of mdat payload)
    let mut stco_payload = Vec::new();
    stco_payload.extend_from_slice(&0u32.to_be_bytes());
    stco_payload.extend_from_slice(&1u32.to_be_bytes());
    stco_payload.extend_from_slice(&mdat_offset.to_be_bytes());
    let stco = mp4_box(b"stco", &stco_payload);

    let mut stbl_payload = Vec::new();
    stbl_payload.extend_from_slice(&stsd);
    stbl_payload.extend_from_slice(&stts);
    stbl_payload.extend_from_slice(&stsc);
    stbl_payload.extend_from_slice(&stsz);
    stbl_payload.extend_from_slice(&stco);
    let stbl = mp4_box(b"stbl", &stbl_payload);
    let minf = mp4_box(b"minf", &stbl);

    let mut mdia_payload = Vec::new();
    mdia_payload.extend_from_slice(&mdhd);
    mdia_payload.extend_from_slice(&hdlr);
    mdia_payload.extend_from_slice(&minf);
    let mdia = mp4_box(b"mdia", &mdia_payload);
    let trak = mp4_box(b"trak", &mdia);
    let moov = mp4_box(b"moov", &trak);

    let mut out = Vec::new();
    out.extend_from_slice(&ftyp);
    out.extend_from_slice(&mdat);
    out.extend_from_slice(&moov);
    out
}

#[test]
fn test_extended_media_import_formats_mp4_mov_y4m_mjpeg_images_and_aiff() {
    use image::codecs::jpeg::JpegEncoder;
    use image::{ImageFormat, Rgba, RgbaImage};
    use rust_video_editor::media::{
        SUPPORTED_AUDIO_EXTENSIONS, SUPPORTED_IMAGE_EXTENSIONS, SUPPORTED_MEDIA_EXTENSIONS,
        SUPPORTED_VIDEO_EXTENSIONS,
    };
    use std::io::Cursor;

    // Verify extension registries include mp4 and new formats
    for ext in ["mp4", "mov", "m4v", "webm", "mkv", "ogv", "y4m", "mjpeg", "apng"] {
        assert!(SUPPORTED_VIDEO_EXTENSIONS.contains(&ext), "missing video ext {ext}");
        assert!(SUPPORTED_MEDIA_EXTENSIONS.contains(&ext), "missing media ext {ext}");
    }
    for ext in ["ico", "tga", "ppm", "hdr", "dds", "ff", "webp"] {
        assert!(SUPPORTED_IMAGE_EXTENSIONS.contains(&ext), "missing image ext {ext}");
    }
    for ext in ["aiff", "aif", "mka", "weba", "mp2", "opus"] {
        assert!(SUPPORTED_AUDIO_EXTENSIONS.contains(&ext), "missing audio ext {ext}");
    }

    let mut cache = MediaCache::new();

    // Helper: encode solid-color JPEG and PNG frame bytes
    let make_jpeg = |r: u8, g: u8, b: u8| -> Vec<u8> {
        let mut rgb = Vec::with_capacity(16 * 12 * 3);
        for _ in 0..(16 * 12) {
            rgb.extend_from_slice(&[r, g, b]);
        }
        let mut buf = Vec::new();
        JpegEncoder::new_with_quality(Cursor::new(&mut buf), 95)
            .encode(&rgb, 16, 12, image::ExtendedColorType::Rgb8)
            .unwrap();
        buf
    };
    let make_png = |r: u8, g: u8, b: u8| -> Vec<u8> {
        let img = RgbaImage::from_pixel(16, 12, Rgba([r, g, b, 255]));
        let mut buf = Vec::new();
        img.write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
            .unwrap();
        buf
    };

    // 1. Built-in MP4 (MJPEG) import via import_bytes AND import_file (no FFmpeg required!)
    let mp4_samples = vec![
        make_jpeg(220, 40, 40),
        make_jpeg(40, 210, 50),
        make_jpeg(40, 60, 225),
    ];
    let mp4_bytes = build_test_mp4(b"jpeg", 16, 12, 12, &mp4_samples);
    let mp4_asset = cache
        .import_bytes(101, "sample_clip.mp4".into(), mp4_bytes.clone())
        .expect("Pure-Rust MP4 import_bytes should succeed");
    assert_eq!(mp4_asset.kind, MediaKind::Video);
    assert_eq!((mp4_asset.width, mp4_asset.height), (16, 12));
    assert!((mp4_asset.fps - 12.0).abs() < 0.1);
    assert!((mp4_asset.duration - 0.25).abs() < 0.02);

    let f0 = cache.get_visual_frame(&mp4_asset, 0.01, 64, 64).unwrap();
    let f2 = cache.get_visual_frame(&mp4_asset, 0.20, 64, 64).unwrap();
    assert!(f0.get_pixel(8, 6)[0] > 180, "Frame 0 should be red");
    assert!(f2.get_pixel(8, 6)[2] > 180, "Frame 2 should be blue");

    // Also test MP4 import_file from disk
    let tmp_dir = std::env::temp_dir().join(format!("rve_media_fmt_{}", std::process::id()));
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let mp4_path = tmp_dir.join("disk_clip.mp4");
    std::fs::write(&mp4_path, &mp4_bytes).unwrap();
    let disk_mp4 = cache
        .import_file(102, &mp4_path)
        .expect("MP4 import_file should succeed");
    assert_eq!(disk_mp4.kind, MediaKind::Video);
    assert_eq!((disk_mp4.width, disk_mp4.height), (16, 12));

    // 2. Built-in MOV (PNG frames) import
    let mov_samples = vec![make_png(250, 200, 30), make_png(30, 200, 250)];
    let mov_bytes = build_test_mp4(b"png ", 16, 12, 10, &mov_samples);
    let mov_asset = cache
        .import_bytes(103, "overlay.mov".into(), mov_bytes)
        .expect("Pure-Rust MOV (PNG) import should succeed");
    assert_eq!(mov_asset.kind, MediaKind::Video);
    assert_eq!((mov_asset.width, mov_asset.height), (16, 12));
    let mf0 = cache.get_visual_frame(&mov_asset, 0.0, 64, 64).unwrap();
    assert_eq!(mf0.get_pixel(4, 4), [250, 200, 30, 255]);

    // 3. H.264 MP4 without FFmpeg reports the exact detected codec cleanly
    if !cache.has_ffmpeg() {
        let avc_bytes = build_test_mp4(b"avc1", 1920, 1080, 30, &[vec![0, 0, 0, 1, 0x67]]);
        let err = cache
            .import_bytes(104, "h264.mp4".into(), avc_bytes)
            .expect_err("H.264 without FFmpeg should return helpful error");
        let msg = format!("{err}");
        assert!(msg.contains("avc1"), "Error should mention avc1 codec: {msg}");
    }

    // 4. YUV4MPEG2 (.y4m) import
    let mut y4m = Vec::new();
    y4m.extend_from_slice(b"YUV4MPEG2 W8 H8 F24:1 Ip C420jpeg\n");
    for (y_val, cb_val, cr_val) in [(235u8, 128u8, 128u8), (76u8, 84u8, 255u8)] {
        y4m.extend_from_slice(b"FRAME\n");
        y4m.extend(std::iter::repeat_n(y_val, 8 * 8));
        y4m.extend(std::iter::repeat_n(cb_val, 4 * 4));
        y4m.extend(std::iter::repeat_n(cr_val, 4 * 4));
    }
    let y4m_asset = cache
        .import_bytes(105, "capture.y4m".into(), y4m)
        .expect("Y4M import should succeed");
    assert_eq!(y4m_asset.kind, MediaKind::Video);
    assert_eq!((y4m_asset.width, y4m_asset.height), (8, 8));
    assert!((y4m_asset.fps - 24.0).abs() < 0.1);
    let yf0 = cache.get_visual_frame(&y4m_asset, 0.0, 64, 64).unwrap();
    let yf1 = cache.get_visual_frame(&y4m_asset, 0.06, 64, 64).unwrap();
    assert!(yf0.get_pixel(4, 4)[0] > 220 && yf0.get_pixel(4, 4)[1] > 220);
    assert!(yf1.get_pixel(4, 4)[0] > 200 && yf1.get_pixel(4, 4)[1] < 60);

    // 5. Raw MJPEG stream (.mjpeg) import
    let mut raw_mjpeg = Vec::new();
    for s in &mp4_samples {
        raw_mjpeg.extend_from_slice(s);
    }
    let mjpeg_asset = cache
        .import_bytes(106, "webcam.mjpeg".into(), raw_mjpeg)
        .expect("Raw MJPEG import should succeed");
    assert_eq!(mjpeg_asset.kind, MediaKind::Video);
    assert_eq!((mjpeg_asset.width, mjpeg_asset.height), (16, 12));

    // 6. New image formats: ICO, TGA, PPM (PNM), Farbfeld (.ff)
    let sample_img = RgbaImage::from_pixel(16, 16, Rgba([40, 180, 230, 255]));
    for (idx, (fname, fmt)) in [
        ("icon.ico", ImageFormat::Ico),
        ("sprite.tga", ImageFormat::Tga),
        ("still.ppm", ImageFormat::Pnm),
        ("raw.ff", ImageFormat::Farbfeld),
    ]
    .iter()
    .enumerate()
    {
        let mut buf = Vec::new();
        if *fmt == ImageFormat::Pnm {
            image::DynamicImage::ImageRgba8(sample_img.clone())
                .to_rgb8()
                .write_to(&mut Cursor::new(&mut buf), *fmt)
                .unwrap();
        } else if *fmt == ImageFormat::Farbfeld {
            image::DynamicImage::ImageRgba8(sample_img.clone())
                .to_rgba16()
                .write_to(&mut Cursor::new(&mut buf), *fmt)
                .unwrap();
        } else {
            sample_img.write_to(&mut Cursor::new(&mut buf), *fmt).unwrap();
        }
        let img_asset = cache
            .import_bytes(110 + idx as u64, (*fname).to_string(), buf)
            .unwrap_or_else(|e| panic!("Image import failed for {fname}: {e}"));
        assert_eq!(img_asset.kind, MediaKind::Image);
        assert_eq!((img_asset.width, img_asset.height), (16, 16));
    }

    // 7. AIFF audio import via Symphonia
    let num_frames: u32 = 4410; // 0.1s @ 44.1kHz mono 16-bit big-endian PCM
    let mut pcm_be = Vec::with_capacity((num_frames * 2) as usize);
    for i in 0..num_frames {
        let s = ((i as f32 / 44100.0 * 440.0 * std::f32::consts::TAU).sin() * 12000.0) as i16;
        pcm_be.extend_from_slice(&s.to_be_bytes());
    }
    let mut comm = Vec::new();
    comm.extend_from_slice(&1u16.to_be_bytes()); // channels = 1
    comm.extend_from_slice(&num_frames.to_be_bytes()); // numSampleFrames
    comm.extend_from_slice(&16u16.to_be_bytes()); // sampleSize = 16 bit
    // 80-bit IEEE 754 extended float for 44100.0 Hz: exp = 16383 + 15 = 0x400E, mantissa = 44100 << 48 = 0xAC44_0000_0000_0000
    comm.extend_from_slice(&[0x40, 0x0E, 0xAC, 0x44, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    let mut ssnd = Vec::new();
    ssnd.extend_from_slice(&0u32.to_be_bytes()); // offset
    ssnd.extend_from_slice(&0u32.to_be_bytes()); // blockSize
    ssnd.extend_from_slice(&pcm_be);

    let mut form_body = Vec::new();
    form_body.extend_from_slice(b"AIFF");
    form_body.extend_from_slice(b"COMM");
    form_body.extend_from_slice(&(comm.len() as u32).to_be_bytes());
    form_body.extend_from_slice(&comm);
    form_body.extend_from_slice(b"SSND");
    form_body.extend_from_slice(&(ssnd.len() as u32).to_be_bytes());
    form_body.extend_from_slice(&ssnd);

    let mut aiff_bytes = Vec::new();
    aiff_bytes.extend_from_slice(b"FORM");
    aiff_bytes.extend_from_slice(&(form_body.len() as u32).to_be_bytes());
    aiff_bytes.extend_from_slice(&form_body);

    let aiff_asset = cache
        .import_bytes(120, "tone.aiff".into(), aiff_bytes)
        .expect("AIFF audio import should succeed");
    assert_eq!(aiff_asset.kind, MediaKind::Audio);
    assert!((aiff_asset.duration - 0.1).abs() < 0.02);

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_video_filters_and_effects_engine_presets_compositor_and_persistence() {
    use rust_video_editor::effects::{apply_single_effect, apply_video_effects};
    use rust_video_editor::model::{EffectPreset, MirrorMode, VideoEffect, VideoEffectKind, VideoEffectParams};
    use rust_video_editor::ui::EditorApp;

    // Create a colorful, high-contrast 64x48 synthetic test frame with gradients, bright box, and stripes
    let make_test_frame = || -> RgbaFrame {
        let mut f = RgbaFrame::new(64, 48, [0, 0, 0, 255]);
        for y in 0..48u32 {
            for x in 0..64u32 {
                let mut r = ((x * 4) as u8).saturating_add(10);
                let mut g = ((y * 5) as u8).saturating_add(15);
                let mut b = (220u32.saturating_sub(x * 3)) as u8;
                // Bright white square in upper-left quadrant for bloom/edge/flip/mirror assertions
                if (6..18).contains(&x) && (6..18).contains(&y) {
                    r = 250;
                    g = 245;
                    b = 240;
                }
                // Dark crimson stripe on the right
                if (44..56).contains(&x) && (20..40).contains(&y) {
                    r = 190;
                    g = 25;
                    b = 35;
                }
                f.set_pixel(x, y, [r, g, b, 255]);
            }
        }
        f
    };

    let base = make_test_frame();

    // 1. Every single VideoEffectKind renders cleanly, respects enabled/mix bypass, and modifies pixels
    for (idx, &kind) in VideoEffectKind::ALL.iter().enumerate() {
        let mut eff = VideoEffect::new(idx as u64 + 1, kind);
        // Neutral-default grading effects: tweak one parameter so they visibly change the frame
        match &mut eff.params {
            VideoEffectParams::RgbChannels { red, .. } => *red = 1.6,
            VideoEffectParams::ColorWheels { gain, .. } => gain[0] = 0.25,
            VideoEffectParams::RgbCurves { luma, .. } => luma[2] = 0.70,
            _ => {}
        }

        // Disabled effect must be a no-op
        let mut disabled_eff = eff.clone();
        disabled_eff.enabled = false;
        let mut f_disabled = base.clone();
        apply_single_effect(&mut f_disabled, &disabled_eff, 1.25);
        assert_eq!(
            f_disabled.data, base.data,
            "Disabled effect {kind:?} should not alter frame"
        );

        // Zero-mix effect must be a no-op
        let mut zero_mix = eff.clone();
        zero_mix.mix = 0.0;
        let mut f_zero = base.clone();
        apply_single_effect(&mut f_zero, &zero_mix, 1.25);
        assert_eq!(
            f_zero.data, base.data,
            "Zero-mix effect {kind:?} should not alter frame"
        );

        // Full effect must alter pixels and preserve dimensions
        let mut f_full = base.clone();
        apply_single_effect(&mut f_full, &eff, 1.25);
        assert_eq!((f_full.width, f_full.height), (64, 48));
        assert_ne!(
            f_full.data, base.data,
            "Active effect {kind:?} should visually change the test frame"
        );

        // Half mix should differ from both base and full (for continuous effects)
        let mut half_eff = eff.clone();
        half_eff.mix = 0.5;
        let mut f_half = base.clone();
        apply_single_effect(&mut f_half, &half_eff, 1.25);
        assert_ne!(
            f_half.data, base.data,
            "Half-mix effect {kind:?} should differ from base"
        );
    }

    // 2. Semantic correctness checks for core filters
    // Grayscale produces R == G == B on every opaque pixel
    {
        let mut f = base.clone();
        apply_single_effect(&mut f, &VideoEffect::new(1, VideoEffectKind::Grayscale), 0.0);
        for px in f.data.chunks_exact(4) {
            assert_eq!(px[0], px[1]);
            assert_eq!(px[1], px[2]);
            assert_eq!(px[3], 255);
        }
    }

    // Invert twice returns original pixels
    {
        let mut f = base.clone();
        let inv = VideoEffect::new(2, VideoEffectKind::Invert);
        apply_single_effect(&mut f, &inv, 0.0);
        assert_eq!(f.get_pixel(10, 10)[0], 255 - base.get_pixel(10, 10)[0]);
        apply_single_effect(&mut f, &inv, 0.0);
        assert_eq!(f.data, base.data);
    }

    // Horizontal Flip moves pixel (10, 10) to (63 - 10, 10)
    {
        let mut f = base.clone();
        apply_single_effect(
            &mut f,
            &VideoEffect::with_params(
                3,
                VideoEffectParams::Flip {
                    horizontal: true,
                    vertical: false,
                },
                1.0,
            ),
            0.0,
        );
        assert_eq!(f.get_pixel(53, 10), base.get_pixel(10, 10));
    }

    // Quad Mirror makes all 4 corners identical to top-left corner
    {
        let mut f = base.clone();
        apply_single_effect(
            &mut f,
            &VideoEffect::with_params(
                4,
                VideoEffectParams::Mirror {
                    mode: MirrorMode::Quad,
                },
                1.0,
            ),
            0.0,
        );
        let tl = f.get_pixel(4, 4);
        assert_eq!(f.get_pixel(59, 4), tl);
        assert_eq!(f.get_pixel(4, 43), tl);
        assert_eq!(f.get_pixel(59, 43), tl);
    }

    // Vignette darkens corners significantly more than center
    {
        let mut f = RgbaFrame::new(64, 48, [200, 200, 200, 255]);
        apply_single_effect(&mut f, &VideoEffect::new(5, VideoEffectKind::Vignette), 0.0);
        let center_l = f.get_pixel(32, 24)[0];
        let corner_l = f.get_pixel(0, 0)[0];
        assert!(
            center_l > corner_l + 60,
            "Vignette center ({center_l}) should be much brighter than corner ({corner_l})"
        );
    }

    // Animated FilmGrain & VhsGlitch change over time while static grain stays constant
    {
        let grain_anim = VideoEffect::with_params(
            6,
            VideoEffectParams::FilmGrain {
                amount: 0.4,
                monochrome: true,
                animated: true,
            },
            1.0,
        );
        let mut g1 = base.clone();
        let mut g2 = base.clone();
        apply_single_effect(&mut g1, &grain_anim, 0.0);
        apply_single_effect(&mut g2, &grain_anim, 1.0);
        assert_ne!(g1.data, g2.data, "Animated film grain should vary with time");

        let grain_static = VideoEffect::with_params(
            7,
            VideoEffectParams::FilmGrain {
                amount: 0.4,
                monochrome: true,
                animated: false,
            },
            1.0,
        );
        let mut s1 = base.clone();
        let mut s2 = base.clone();
        apply_single_effect(&mut s1, &grain_static, 0.0);
        apply_single_effect(&mut s2, &grain_static, 1.0);
        assert_eq!(s1.data, s2.data, "Static film grain should be time-invariant");
    }

    // Alpha transparency preservation on point ops (transparent pixels remain alpha == 0)
    {
        let mut sticker = RgbaFrame::new(32, 32, [0, 0, 0, 0]);
        for y in 8..24 {
            for x in 8..24 {
                sticker.set_pixel(x, y, [240, 120, 40, 255]);
            }
        }
        let stack = vec![
            VideoEffect::new(10, VideoEffectKind::HueSaturation),
            VideoEffect::new(11, VideoEffectKind::Sepia),
            VideoEffect::new(12, VideoEffectKind::BrightnessContrast),
        ];
        apply_video_effects(&mut sticker, &stack, 0.5);
        assert_eq!(sticker.get_pixel(0, 0)[3], 0, "Transparent background must stay alpha=0");
        assert_eq!(sticker.get_pixel(16, 16)[3], 255, "Opaque foreground must stay alpha=255");
    }

    // 3. All Look Presets build non-empty effect stacks and render cleanly
    let mut next_id = 100u64;
    for &preset in EffectPreset::ALL {
        let effects = preset.build_effects(&mut || {
            let id = next_id;
            next_id += 1;
            id
        });
        assert!(
            !effects.is_empty(),
            "Preset {preset:?} should contain at least one effect"
        );
        let mut f = base.clone();
        apply_video_effects(&mut f, &effects, 0.75);
        assert_ne!(
            f.data, base.data,
            "Preset {preset:?} should visually transform the frame"
        );
    }

    // 4. Full compositor pipeline: Video, Image, Text, and Drawing clips with effects + split + JSON persistence
    let mut cache = MediaCache::new();
    let (mut project, sticker_opt) = build_demo_project(&mut cache);
    let fonts = FontRegistry::new();
    let sticker_id = sticker_opt.expect("demo sticker");

    let before_fx = render_frame(&project, &cache, &fonts, 2.0, 160, 90);

    // Apply effects to background video, sticker image, text overlay, and drawing overlay
    let fx_id_1 = project.alloc_id();
    let fx_id_2 = project.alloc_id();
    let fx_id_3 = project.alloc_id();
    let fx_id_4 = project.alloc_id();

    // Video 1 clip 0 (background)
    project.tracks[0].clips[0]
        .effects
        .push(VideoEffect::new(fx_id_1, VideoEffectKind::Duotone));
    // Sticker clip on Video 2
    if let Some((_, c)) = project.find_clip_mut(sticker_id) {
        c.effects
            .push(VideoEffect::new(fx_id_2, VideoEffectKind::ChromaticAberration));
    }
    // Text & Drawing clips on Video 3
    for clip in &mut project.tracks[2].clips {
        let id = if matches!(clip.content, ClipContent::Text(_)) {
            fx_id_3
        } else {
            fx_id_4
        };
        clip.effects
            .push(VideoEffect::new(id, VideoEffectKind::BloomGlow));
    }

    let after_fx = render_frame(&project, &cache, &fonts, 2.0, 160, 90);
    assert_ne!(
        before_fx.data, after_fx.data,
        "Applying video effects across visual layers must alter composited output"
    );

    // Clip splitting preserves effects stack on both halves
    let right_id = project
        .split_clip(sticker_id, 4.0)
        .expect("splitting sticker clip should succeed");
    let (_, left_c) = project.find_clip(sticker_id).unwrap();
    let (_, right_c) = project.find_clip(right_id).unwrap();
    assert_eq!(left_c.effects.len(), 1);
    assert_eq!(left_c.effects, right_c.effects);

    // JSON round-trip preserves effect stacks
    let json = project.to_json_bytes().expect("serialize with effects");
    let reloaded = Project::from_json_bytes(&json).expect("reload with effects");
    let (_, reloaded_bg) = reloaded.find_clip(reloaded.tracks[0].clips[0].id).unwrap();
    assert_eq!(reloaded_bg.effects.len(), 1);
    assert_eq!(reloaded_bg.effects[0].kind(), VideoEffectKind::Duotone);

    // Backwards-compatible JSON deserialization without `effects` field
    let legacy_clip_json = r#"{
        "id": 77,
        "name": "Legacy Clip",
        "start_time": 0.0,
        "duration": 2.0,
        "source_in": 0.0,
        "transform": {"x":0.5,"y":0.5,"scale_x":1.0,"scale_y":1.0,"rotation_deg":0.0,"opacity":1.0},
        "keyframes": [],
        "mouse_track_armed": false,
        "content": {"Image": {"asset_id": 1}}
    }"#;
    let legacy_clip: Clip =
        serde_json::from_str(legacy_clip_json).expect("legacy clip without effects should parse");
    assert!(legacy_clip.effects.is_empty());
    assert!(!legacy_clip.has_active_effects());

    // 5. EditorApp helper methods (add effect, apply preset, undo, clear)
    let mut app = EditorApp::new(true);
    let cid = app.selected_clip.expect("demo selects sticker");
    app.add_effect_to_clip(cid, VideoEffectKind::Pixelate);
    assert_eq!(app.project.find_clip(cid).unwrap().1.effects.len(), 1);

    app.apply_effect_preset_to_clip(cid, EffectPreset::CyberpunkNeon);
    assert!(app.project.find_clip(cid).unwrap().1.effects.len() >= 3);

    app.clear_clip_effects(cid);
    assert!(app.project.find_clip(cid).unwrap().1.effects.is_empty());
}

#[test]
fn test_speed_reverse_and_freeze_frame() {
    let mut cache = MediaCache::new();
    let (mut project, _) = build_demo_project(&mut cache);
    let bg_id = project.tracks[0].clips[0].id;

    // 1. Speed & Reverse source timestamp calculations
    if let Some((_, clip)) = project.find_clip_mut(bg_id) {
        clip.playback_rate = 2.0;
        assert!((clip.source_time_at(1.5, 8.0) - 3.0).abs() < 1e-6);

        clip.reverse = true;
        // start=0, dur=4, rate=2 => span=8, at t=1.5 => 8.0 - 3.0 = 5.0
        assert!((clip.source_time_at(1.5, 8.0) - 5.0).abs() < 1e-6);

        clip.playback_rate = 1.0;
        clip.reverse = false;
    }

    // 2. Insert freeze frame splits clip, freezes frame, and shifts trailing half forward
    let freeze_id = project
        .insert_freeze_frame(bg_id, 2.0, 1.5)
        .expect("freeze frame should succeed");
    let (_, frozen) = project.find_clip(freeze_id).unwrap();
    assert!((frozen.start_time - 2.0).abs() < 1e-6);
    assert!((frozen.duration - 1.5).abs() < 1e-6);
    assert!((frozen.freeze_frame.unwrap() - 2.0).abs() < 1e-6);
    assert!((frozen.source_time_at(2.0, 8.0) - frozen.source_time_at(3.4, 8.0)).abs() < 1e-6);

    // 3. Frozen frame produces identical pixels across its duration
    let fonts = FontRegistry::new();
    let f1 = render_frame(&project, &cache, &fonts, 2.1, 160, 90);
    let f2 = render_frame(&project, &cache, &fonts, 3.3, 160, 90);
    assert_eq!(f1.get_pixel(80, 45), f2.get_pixel(80, 45));
}

#[test]
fn test_multi_select_copy_paste_duplicate_and_ripple_edit() {
    use rust_video_editor::ui::EditorApp;

    let mut app = EditorApp::new(false);
    let v1 = app.project.tracks[0].id;
    let c1 = app.project.alloc_id();
    let c2 = app.project.alloc_id();
    app.project.add_clip_to_track(
        v1,
        Clip::new(c1, "Clip A", 0.0, 2.0, ClipContent::Text(TextProperties::default())),
    );
    app.project.add_clip_to_track(
        v1,
        Clip::new(c2, "Clip B", 2.0, 3.0, ClipContent::Text(TextProperties::default())),
    );

    // Multi-select + Copy + Paste
    app.select_single_clip(c1);
    app.toggle_select_clip(c2);
    assert_eq!(app.selected_clips.len(), 2);
    app.copy_selected_clips();
    app.playhead = 10.0;
    app.paste_clipboard_clips();
    assert_eq!(app.project.tracks[0].clips.len(), 4);
    let pasted_starts: Vec<f64> = app
        .selected_clips
        .iter()
        .map(|&id| app.project.find_clip(id).unwrap().1.start_time)
        .collect();
    assert!(pasted_starts.iter().any(|&t| (t - 10.0).abs() < 1e-6));
    assert!(pasted_starts.iter().any(|&t| (t - 12.0).abs() < 1e-6));

    // Duplicate
    app.select_single_clip(c1);
    app.duplicate_selected_clips();
    assert_eq!(app.project.tracks[0].clips.len(), 5);

    // Ripple delete c1 (dur 2.0s) shifts c2 from 2.0s -> 0.0s
    assert!(app.project.ripple_delete_clip(c1));
    let (_, c2_after) = app.project.find_clip(c2).unwrap();
    assert!((c2_after.start_time - 0.0).abs() < 1e-6);
}

#[test]
fn test_crop_shape_masks_and_blend_modes() {
    use rust_video_editor::compositor::apply_crop_and_mask;
    use rust_video_editor::model::{BlendMode, ClipMask, CropRect, MaskShape};

    // 1. Edge crop zeroes alpha outside crop bounds
    let solid = RgbaFrame::new(100, 100, [200, 100, 50, 255]);
    let crop = CropRect {
        left: 0.2,
        right: 0.2,
        top: 0.2,
        bottom: 0.2,
    };
    let cropped = apply_crop_and_mask(&solid, &crop, &ClipMask::default());
    assert_eq!(cropped.get_pixel(5, 5)[3], 0);
    assert_eq!(cropped.get_pixel(50, 50)[3], 255);

    // 2. Feathered ellipse mask + invert
    let mut mask = ClipMask {
        shape: MaskShape::Ellipse,
        center_x: 0.5,
        center_y: 0.5,
        width: 0.5,
        height: 0.5,
        feather: 0.05,
        invert: false,
        ..ClipMask::default()
    };
    let masked = apply_crop_and_mask(&solid, &CropRect::default(), &mask);
    assert_eq!(masked.get_pixel(50, 50)[3], 255);
    assert_eq!(masked.get_pixel(2, 2)[3], 0);

    mask.invert = true;
    let inv_masked = apply_crop_and_mask(&solid, &CropRect::default(), &mask);
    assert_eq!(inv_masked.get_pixel(50, 50)[3], 0);
    assert_eq!(inv_masked.get_pixel(2, 2)[3], 255);

    // 3. Blend modes render distinct results (Multiply vs Add vs Screen vs Difference)
    let mut project = Project::default();
    project.background_color = [120, 120, 120, 255];
    let mut cache = MediaCache::new();
    let aid = project.alloc_id();
    cache
        .images
        .insert(aid, std::sync::Arc::new(RgbaFrame::new(64, 64, [180, 80, 40, 255])));
    project.assets.push(MediaAsset {
        id: aid,
        name: "Layer".into(),
        path: PathBuf::from("layer.png"),
        kind: MediaKind::Image,
        duration: 5.0,
        width: 64,
        height: 64,
        fps: 30.0,
        has_audio: false,
        procedural_tag: None,
    });
    let cid = project.alloc_id();
    let v1 = project.tracks[0].id;
    project.add_clip_to_track(v1, Clip::new(cid, "Blend", 0.0, 5.0, ClipContent::Image { asset_id: aid }));
    let fonts = FontRegistry::new();

    project.find_clip_mut(cid).unwrap().1.blend_mode = BlendMode::Multiply;
    let mul_px = render_frame(&project, &cache, &fonts, 0.5, 64, 64).get_pixel(32, 32);
    project.find_clip_mut(cid).unwrap().1.blend_mode = BlendMode::Add;
    let add_px = render_frame(&project, &cache, &fonts, 0.5, 64, 64).get_pixel(32, 32);
    assert!(add_px[0] > mul_px[0] + 100, "Add ({add_px:?}) should be much brighter than Multiply ({mul_px:?})");
}

#[test]
fn test_markers_work_area_and_range_export() {
    let mut cache = MediaCache::new();
    let (mut project, _) = build_demo_project(&mut cache);
    let fonts = FontRegistry::new();

    let mid = project.add_marker(2.5, "Beat Drop", None);
    assert!(project.markers.iter().any(|m| m.id == mid));
    assert!(project.remove_marker(mid));

    // Set 1.5s work area (from 2.0s to 3.5s) and export via IncrementalExporter
    project.set_work_area_in(2.0);
    project.set_work_area_out(3.5);
    assert_eq!(project.effective_work_area(), (2.0, 3.5));

    let settings = ExportSettings {
        preset: ResolutionPreset::Custom,
        width: 120,
        height: 80,
        fps: 10.0,
        format: ExportFormat::AviMjpeg,
        quality: 75,
        include_audio: true,
        export_work_area_only: true,
        output_path: PathBuf::from("work_area.avi"),
        ..ExportSettings::default()
    };
    let prog = ExportProgress::new(1, PathBuf::from("work_area.avi"));
    let mut exp = IncrementalExporter::start(
        project.clone(),
        std::sync::Arc::new(cache),
        std::sync::Arc::new(fonts),
        settings,
        prog.clone(),
    )
    .expect("start work-area export");
    let mut result = None;
    while result.is_none() {
        result = exp.step_for_ms(500).expect("step");
    }
    let payload = result.unwrap();
    let (frames, _, _, _, _) = decode_mjpeg_avi_bytes(&payload.bytes).expect("decode AVI");
    assert_eq!(frames.len(), 15, "1.5s @ 10fps should export exactly 15 frames");
}

#[test]
fn test_audio_keyframes_effects_and_vu_meter() {
    use rust_video_editor::audio::compute_audio_levels;
    use rust_video_editor::model::AudioEffects;

    let mut cache = MediaCache::new();
    let (mut project, _) = build_demo_project(&mut cache);
    let audio_clip_id = project.tracks[3].clips[0].id;

    // Duck audio volume from 1.0 at t=0.0 down to 0.05 at t=2.0
    if let Some((_, c)) = project.find_clip_mut(audio_clip_id) {
        if let ClipContent::Audio { audio, .. } = &mut c.content {
            audio.fade_in = 0.0;
            audio.upsert_keyframe(0.0, 1.0, 0.0, Easing::Linear);
            audio.upsert_keyframe(2.0, 0.05, 0.0, Easing::Linear);
            audio.effects = AudioEffects {
                eq_low_db: 3.0,
                eq_mid_db: -2.0,
                eq_high_db: 2.0,
                noise_gate_db: -90.0,
                comp_threshold_db: -18.0,
                comp_ratio: 3.0,
                ..AudioEffects::default()
            };
        }
    }

    let loud_chunk = mix_audio_range(&project, &cache, 0.1, 4800, 48_000);
    let quiet_chunk = mix_audio_range(&project, &cache, 2.0, 4800, 48_000);
    let loud_vu = compute_audio_levels(&loud_chunk);
    let quiet_vu = compute_audio_levels(&quiet_chunk);
    assert!(
        loud_vu.rms_l > quiet_vu.rms_l * 3.0,
        "Expected ducked audio RMS ({:.4}) to be much quieter than loud RMS ({:.4})",
        quiet_vu.rms_l,
        loud_vu.rms_l
    );
}

#[test]
fn test_subtitles_srt_and_vtt_roundtrip() {
    use rust_video_editor::subtitles::{
        apply_text_style_to_track, extract_subtitle_cues_from_project, format_srt, format_vtt,
        import_subtitles_into_project, parse_subtitles, shift_track_clips, SubtitleStylePreset,
    };

    let sample_srt = "1\n00:00:01,000 --> 00:00:03,500\nHello <i>world</i>!\nSecond line\n\n2\n00:00:04,250 --> 00:00:06,000\nRust Video Editor\n";
    let cues = parse_subtitles(sample_srt);
    assert_eq!(cues.len(), 2);
    assert!((cues[0].start_time - 1.0).abs() < 1e-3);
    assert!((cues[0].end_time - 3.5).abs() < 1e-3);
    assert_eq!(cues[0].text, "Hello world!\nSecond line");

    // Round-trip through WebVTT
    let vtt = format_vtt(&cues);
    assert!(vtt.starts_with("WEBVTT"));
    let reparsed = parse_subtitles(&vtt);
    assert_eq!(reparsed.len(), 2);
    assert_eq!(reparsed[1].text, "Rust Video Editor");

    // Import into Project, shift, restyle, and export back to SRT
    let mut project = Project::default();
    let (tid, created) = import_subtitles_into_project(
        &mut project,
        &cues,
        "Subtitles",
        &SubtitleStylePreset::ClassicBottomThird.text_properties(),
        0.0,
    );
    assert_eq!(created.len(), 2);
    assert_eq!(shift_track_clips(&mut project, tid, 0.5), 2);
    assert_eq!(
        apply_text_style_to_track(
            &mut project,
            tid,
            &SubtitleStylePreset::YellowCinema.text_properties()
        ),
        2
    );

    let extracted = extract_subtitle_cues_from_project(&project);
    assert_eq!(extracted.len(), 2);
    assert!((extracted[0].start_time - 1.5).abs() < 1e-3);
    let exported_srt = format_srt(&extracted);
    assert!(exported_srt.contains("00:00:01,500 --> 00:00:04,000"));
}

#[test]
fn test_keyframed_effect_mix_animation() {
    use rust_video_editor::effects::apply_video_effects;
    use rust_video_editor::model::{VideoEffect, VideoEffectKind};

    let mut eff = VideoEffect::new(1, VideoEffectKind::Invert);
    eff.upsert_mix_keyframe(0.0, 0.0, Easing::Linear);
    eff.upsert_mix_keyframe(2.0, 1.0, Easing::Linear);

    assert!((eff.evaluate_mix(0.0) - 0.0).abs() < 1e-4);
    assert!((eff.evaluate_mix(1.0) - 0.5).abs() < 1e-4);
    assert!((eff.evaluate_mix(2.0) - 1.0).abs() < 1e-4);

    let mut f_start = RgbaFrame::new(16, 16, [20, 40, 60, 255]);
    apply_video_effects(&mut f_start, &[eff.clone()], 0.0);
    assert_eq!(f_start.get_pixel(8, 8)[0], 20);

    let mut f_end = RgbaFrame::new(16, 16, [20, 40, 60, 255]);
    apply_video_effects(&mut f_end, &[eff], 2.0);
    assert_eq!(f_end.get_pixel(8, 8)[0], 235);
}

#[test]
fn test_project_bundle_zip_and_missing_media_relink() {
    use rust_video_editor::media::{export_project_bundle_bytes, import_project_bundle_bytes};

    // Create a tiny in-memory PNG asset, bundle into .rve.zip, and unpack cleanly
    let img = image::RgbaImage::from_pixel(16, 16, image::Rgba([40, 200, 120, 255]));
    let mut png_bytes = Vec::new();
    img.write_to(
        &mut std::io::Cursor::new(&mut png_bytes),
        image::ImageFormat::Png,
    )
    .expect("encode png");

    let mut project = Project::default();
    let mut cache = MediaCache::new();
    let aid = project.alloc_id();
    let asset = cache
        .import_bytes(aid, "green_tile.png".into(), png_bytes.clone())
        .expect("import png bytes");
    project.assets.push(asset);

    let bundle = export_project_bundle_bytes(&project, &cache).expect("export .rve.zip bundle");
    let (unpacked_proj, unpacked_cache) =
        import_project_bundle_bytes(&bundle).expect("unpack .rve.zip bundle");
    assert!(unpacked_cache.find_missing_assets(&unpacked_proj).is_empty());
    assert!(unpacked_cache.images.contains_key(&aid));
    assert_eq!(unpacked_cache.images[&aid].get_pixel(4, 4), [40, 200, 120, 255]);

    // Missing media detection & relinking
    let mut empty_cache = MediaCache::new();
    let missing = empty_cache.find_missing_assets(&project);
    assert_eq!(missing, vec![aid]);
    empty_cache
        .relink_asset_bytes(&mut project.assets[0], "green_tile.png".into(), png_bytes)
        .expect("relink bytes");
    assert!(empty_cache.find_missing_assets(&project).is_empty());
}

#[test]
fn test_adjustment_layers_and_track_level_effects() {
    use rust_video_editor::compositor::render_frame;
    use rust_video_editor::model::{ClipMask, MaskShape, VideoEffect, VideoEffectKind};

    let mut project = Project::default();
    let cache = MediaCache::new();
    let fonts = FontRegistry::new();
    project.background_color = [30, 60, 120, 255];

    // Add an adjustment layer covering t=[0.5, 2.5] with an Invert effect
    let adj_id = project.add_adjustment_clip(0.5, 2.0);
    let eff_id = project.alloc_id();
    if let Some((_, adj)) = project.find_clip_mut(adj_id) {
        adj.effects.push(VideoEffect::new(eff_id, VideoEffectKind::Invert));
    }

    let before = render_frame(&project, &cache, &fonts, 0.2, 64, 36);
    let during = render_frame(&project, &cache, &fonts, 1.0, 64, 36);
    assert_eq!(before.get_pixel(32, 18)[0], 30);
    assert_eq!(during.get_pixel(32, 18)[0], 225);

    // Mask the adjustment layer to a small center ellipse so corners remain un-inverted
    if let Some((_, adj)) = project.find_clip_mut(adj_id) {
        adj.mask = ClipMask {
            shape: MaskShape::Ellipse,
            center_x: 0.5,
            center_y: 0.5,
            width: 0.4,
            height: 0.4,
            feather: 0.0,
            invert: false,
            ..ClipMask::default()
        };
    }
    let masked = render_frame(&project, &cache, &fonts, 1.0, 64, 36);
    assert_eq!(masked.get_pixel(32, 18)[0], 225);
    assert_eq!(masked.get_pixel(2, 2)[0], 30);

    // Track-level effect stack applied to a video track containing a solid color image
    let mut p2 = Project::default();
    let mut c2 = MediaCache::new();
    let aid = p2.alloc_id();
    c2.images.insert(aid, std::sync::Arc::new(RgbaFrame::new(32, 32, [20, 40, 200, 255])));
    p2.assets.push(MediaAsset {
        id: aid,
        name: "blue.png".into(),
        path: std::path::PathBuf::from("blue.png"),
        kind: MediaKind::Image,
        duration: 5.0,
        width: 32,
        height: 32,
        fps: 0.0,
        has_audio: false,
        procedural_tag: None,
    });
    let tid = p2.first_track_of_kind(TrackKind::Video).unwrap();
    let cid = p2.alloc_id();
    p2.add_clip_to_track(tid, Clip::new(cid, "Img", 0.0, 4.0, ClipContent::Image { asset_id: aid }));
    let fx_id = p2.alloc_id();
    p2.tracks
        .iter_mut()
        .find(|t| t.id == tid)
        .unwrap()
        .effects
        .push(VideoEffect::new(fx_id, VideoEffectKind::Grayscale));

    let graded = render_frame(&p2, &c2, &fonts, 1.0, 64, 64);
    let px = graded.get_pixel(32, 32);
    assert!(
        (px[0] as i32 - px[2] as i32).abs() <= 2,
        "Track-level Grayscale effect should neutralize blue image, got {px:?}"
    );
}

#[test]
fn test_color_grading_wheels_curves_cube_lut_and_scopes() {
    use rust_video_editor::effects::{apply_video_effects, compute_video_scopes};
    use rust_video_editor::model::{
        parse_cube_lut, LutPreset, VideoEffect, VideoEffectKind, VideoEffectParams,
    };

    // 1. Color Wheels warm highlights
    let mut f1 = RgbaFrame::new(32, 32, [120, 120, 120, 255]);
    let mut cw = VideoEffect::new(1, VideoEffectKind::ColorWheels);
    if let VideoEffectParams::ColorWheels { gain, .. } = &mut cw.params {
        gain[0] = 0.35;
        gain[2] = -0.25;
    }
    apply_video_effects(&mut f1, &[cw], 0.0);
    let px1 = f1.get_pixel(16, 16);
    assert!(px1[0] > px1[2] + 30, "Warm gain should boost red over blue: {px1:?}");

    // 2. RGB Curves boost midtones
    let mut f2 = RgbaFrame::new(32, 32, [128, 128, 128, 255]);
    let mut cv = VideoEffect::new(2, VideoEffectKind::RgbCurves);
    if let VideoEffectParams::RgbCurves { luma, .. } = &mut cv.params {
        luma[2] = 0.78;
    }
    apply_video_effects(&mut f2, &[cv], 0.0);
    assert!(f2.get_pixel(16, 16)[0] > 180);

    // 3. .cube 3D LUT parser & trilinear lookup (2x2x2 channel-swap LUT: R<->B)
    let cube = "\
TITLE \"Swap RB\"
LUT_3D_SIZE 2
0.0 0.0 0.0
0.0 0.0 1.0
0.0 1.0 0.0
0.0 1.0 1.0
1.0 0.0 0.0
1.0 0.0 1.0
1.0 1.0 0.0
1.0 1.0 1.0
";
    let (name, size, table) = parse_cube_lut(cube).expect("parse .cube");
    assert_eq!(name, "Swap RB");
    assert_eq!(size, 2);
    let mut f3 = RgbaFrame::new(16, 16, [220, 50, 20, 255]);
    let lut_fx = VideoEffect::with_params(3, VideoEffectParams::Lut3D { name, size, table }, 1.0);
    apply_video_effects(&mut f3, &[lut_fx], 0.0);
    let px3 = f3.get_pixel(8, 8);
    assert!(px3[2] > 200 && px3[0] < 35, "Expected R/B swap LUT, got {px3:?}");

    // Built-in preset LUT generation sanity
    let (_, psz, ptbl) = LutPreset::TealOrange.generate_lut(9);
    assert_eq!(ptbl.len(), psz * psz * psz);

    // 4. Video Scopes computation
    let scopes = compute_video_scopes(&f3);
    assert!(scopes.hist_b.iter().sum::<u32>() > 0);
    assert!(scopes.waveform.iter().any(|&v| v > 0));
    assert!(scopes.vectorscope.iter().any(|&v| v > 0));
}

#[test]
fn test_speed_ramps_and_frame_blending() {
    use rust_video_editor::compositor::render_frame;
    use rust_video_editor::media::DecodedVideoFrames;

    // Create a 2-frame video (frame 0 = black, frame 1 = white) at 1 fps
    let mut project = Project::default();
    let mut cache = MediaCache::new();
    let fonts = FontRegistry::new();
    let aid = project.alloc_id();
    cache.predecoded_videos.insert(
        aid,
        std::sync::Arc::new(DecodedVideoFrames {
            fps: 1.0,
            frames: vec![
                std::sync::Arc::new(RgbaFrame::new(16, 16, [0, 0, 0, 255])),
                std::sync::Arc::new(RgbaFrame::new(16, 16, [200, 200, 200, 255])),
            ],
        }),
    );
    project.assets.push(MediaAsset {
        id: aid,
        name: "two_frames.avi".into(),
        path: std::path::PathBuf::from("two_frames.avi"),
        kind: MediaKind::Video,
        duration: 2.0,
        width: 16,
        height: 16,
        fps: 1.0,
        has_audio: false,
        procedural_tag: None,
    });

    let tid = project.first_track_of_kind(TrackKind::Video).unwrap();
    let cid = project.alloc_id();
    let mut clip = Clip::new(
        cid,
        "SlowRamp",
        0.0,
        4.0,
        ClipContent::Video {
            asset_id: aid,
            audio: AudioProperties::default(),
        },
    );
    // Linear ramp from 1.0x at t=0 to 3.0x at t=2 => integral over [0, 2] = 0.5*(1+3)*2 = 4.0s
    clip.upsert_speed_keyframe(0.0, 1.0, Easing::Linear);
    clip.upsert_speed_keyframe(2.0, 3.0, Easing::Linear);
    assert!((clip.integrated_source_offset(2.0) - 4.0).abs() < 1e-4);
    assert!((clip.evaluate_speed_at(1.0) - 2.0).abs() < 1e-4);

    // Test frame blending at source_time = 0.5s (0.5x constant speed at t=1.0s)
    clip.speed_keyframes.clear();
    clip.playback_rate = 0.5;
    clip.frame_blending = true;
    project.add_clip_to_track(tid, clip);

    let mid = render_frame(&project, &cache, &fonts, 1.0, 16, 16);
    let v = mid.get_pixel(8, 8)[0];
    assert!(
        (85..=115).contains(&v),
        "Expected ~50% blended gray (~100) between frame 0 (0) and frame 1 (200), got {v}"
    );
}

#[test]
fn test_detach_audio_equal_power_crossfade_and_voiceover_wav() {
    use rust_video_editor::audio::{encode_audio_buffer_to_wav, mix_audio_range};
    use rust_video_editor::media::{decode_audio_bytes, AudioBuffer};

    let mut project = Project::default();
    let mut cache = MediaCache::new();
    let aid = project.alloc_id();
    let sr = 48_000u32;
    // Constant DC +0.5 stereo buffer (4 seconds)
    let samples = vec![0.5_f32; sr as usize * 4 * 2];
    cache
        .audio
        .insert(aid, std::sync::Arc::new(AudioBuffer::new(sr, 2, samples)));
    project.assets.push(MediaAsset {
        id: aid,
        name: "clip.mp4".into(),
        path: std::path::PathBuf::from("clip.mp4"),
        kind: MediaKind::Video,
        duration: 4.0,
        width: 320,
        height: 180,
        fps: 30.0,
        has_audio: true,
        procedural_tag: None,
    });

    // 1. Detach audio from video clip
    let vtid = project.first_track_of_kind(TrackKind::Video).unwrap();
    let vcid = project.alloc_id();
    project.add_clip_to_track(
        vtid,
        Clip::new(
            vcid,
            "Interview",
            1.0,
            3.0,
            ClipContent::Video {
                asset_id: aid,
                audio: AudioProperties::default(),
            },
        ),
    );
    let detached_id = project
        .detach_audio_from_video(vcid)
        .expect("detach audio");
    if let Some((_, vclip)) = project.find_clip(vcid) {
        if let ClipContent::Video { audio, .. } = &vclip.content {
            assert!(audio.muted, "Video clip audio should be muted after detach");
        }
    }
    let (atid, aclip) = project.find_clip(detached_id).expect("detached clip exists");
    assert!((aclip.start_time - 1.0).abs() < 1e-4);

    // 2. Equal-power overlap crossfade on same track:
    // Overlap clip 2 at [2.0, 5.0] -> overlap is [2.0, 4.0]; midpoint t=3.0 has sin(pi/4)+sin(pi/4) = sqrt(2) * 0.5 ≈ 0.707
    let cid2 = project.alloc_id();
    project.add_clip_to_track(
        atid,
        Clip::new(
            cid2,
            "Overlap",
            2.0,
            3.0,
            ClipContent::Audio {
                asset_id: aid,
                audio: AudioProperties::default(),
            },
        ),
    );
    let mid_mix = mix_audio_range(&project, &cache, 3.0, 128, sr);
    let avg = mid_mix.iter().sum::<f32>() / mid_mix.len() as f32;
    assert!(
        avg > 0.65 && avg < 0.76,
        "Expected equal-power crossfade sum ~0.707 (not linear 0.5 or un-faded 1.0), got {avg:.4}"
    );

    // 3. Voiceover WAV encode & decode roundtrip
    let vo_buf = AudioBuffer::new(48_000, 2, vec![0.25_f32; 4800 * 2]);
    let wav_bytes = encode_audio_buffer_to_wav(&vo_buf).expect("encode wav");
    let decoded = decode_audio_bytes(wav_bytes, Some("wav")).expect("decode wav");
    assert!(decoded.duration() >= 0.09);
}

#[test]
fn test_animated_text_drop_shadow_and_motion_graphics_templates() {
    use rust_video_editor::compositor::render_frame;
    use rust_video_editor::model::{MotionGraphicTemplate, TextAnimationKind, TextProperties};

    let mut project = Project::default();
    let cache = MediaCache::new();
    let fonts = FontRegistry::new();
    project.background_color = [10, 12, 18, 255];

    // Typewriter animation reveals fewer pixels early than at completion
    let tid = project.first_track_of_kind(TrackKind::Video).unwrap();
    let cid = project.alloc_id();
    let props = TextProperties {
        text: "HELLO WORLD ANIMATION".into(),
        font_size_rel: 0.12,
        shadow_enabled: true,
        letter_spacing_rel: 0.004,
        line_height_mult: 1.3,
        animation: TextAnimationKind::Typewriter,
        animation_duration: 2.0,
        ..TextProperties::default()
    };
    project.add_clip_to_track(tid, Clip::new(cid, "AnimText", 0.0, 3.0, ClipContent::Text(props)));

    let early = render_frame(&project, &cache, &fonts, 0.2, 320, 180);
    let full = render_frame(&project, &cache, &fonts, 2.2, 320, 180);
    let bright_count = |f: &RgbaFrame| {
        f.data
            .chunks_exact(4)
            .filter(|p| p[0] > 180 && p[1] > 180 && p[2] > 180)
            .count()
    };
    assert!(
        bright_count(&full) > bright_count(&early) * 2,
        "Full typewriter frame ({}) should have far more white glyph pixels than early frame ({})",
        bright_count(&full),
        bright_count(&early)
    );

    // Motion graphics templates all create valid clips
    for &tpl in MotionGraphicTemplate::ALL {
        let id = project.add_motion_graphic_template(tpl, 0.0);
        assert!(project.find_clip(id).is_some());
    }
}

#[test]
fn test_timeline_filmstrip_thumbnail_strips() {
    let mut cache = MediaCache::new();
    let (demo_vid, _, _) = cache.register_procedural_assets(1, 2, 3);
    let strip = cache.get_thumbnail_strip(&demo_vid, 6, 48, 28);
    assert_eq!(strip.len(), 6);
    assert_eq!(strip[0].width, 48);
    assert_eq!(strip[0].height, 28);
    // Second call hits cache and returns identical Arc count
    let strip2 = cache.get_thumbnail_strip(&demo_vid, 6, 48, 28);
    assert_eq!(strip2.len(), 6);
}

#[test]
fn test_compound_clips_and_project_templates() {
    use rust_video_editor::audio::mix_audio_range;
    use rust_video_editor::compositor::render_frame;
    use rust_video_editor::model::{ProjectTemplate, ProjectTemplateKind};

    let mut cache = MediaCache::new();
    let (mut project, _) = rust_video_editor::ui::build_demo_project(&mut cache);
    let fonts = FontRegistry::new();

    let all_ids: Vec<u64> = project
        .tracks
        .iter()
        .flat_map(|t| t.clips.iter().map(|c| c.id))
        .collect();
    assert!(all_ids.len() >= 3);

    // Render baseline before compounding
    let before_frame = render_frame(&project, &cache, &fonts, 2.0, 160, 90);
    let before_audio = mix_audio_range(&project, &cache, 1.0, 1024, 48_000);

    // Group into Compound Clip
    let comp_id = project
        .create_compound_clip(&all_ids, "Demo Scene Compound")
        .expect("create compound");
    let comp_frame = render_frame(&project, &cache, &fonts, 2.0, 160, 90);
    let comp_audio = mix_audio_range(&project, &cache, 1.0, 1024, 48_000);
    assert_eq!(comp_frame.width, before_frame.width);
    assert!(
        comp_audio.iter().any(|s| s.abs() > 0.01) && before_audio.iter().any(|s| s.abs() > 0.01),
        "Compound clip should recursively mix nested audio"
    );

    // Decompose back to individual clips
    let restored = project.decompose_compound_clip(comp_id);
    assert_eq!(restored.len(), all_ids.len());

    // Reusable project templates build & serialize cleanly
    for &kind in ProjectTemplateKind::ALL {
        let p = kind.build_project();
        assert!(!p.tracks.is_empty());
        let tpl = ProjectTemplate::from_project(kind.label(), "Test template", p);
        let bytes = tpl.to_json_bytes().expect("serialize template");
        let parsed = ProjectTemplate::from_json_bytes(&bytes).expect("parse template");
        assert_eq!(parsed.name, kind.label());
    }
}

#[test]
fn test_loudness_auto_ducking_beat_detection_and_silence_trim() {
    use rust_video_editor::audio::{
        analyze_audio_loudness, compute_normalize_gain, detect_audio_beats, detect_silent_regions,
        generate_auto_ducking_keyframes, trim_silence_from_clip,
    };
    use rust_video_editor::media::AudioBuffer;

    let sr = 48_000u32;
    // 1. Quiet 440Hz sine (amp 0.1) -> normalize to -14 LUFS increases gain > 1.0
    let quiet_samples: Vec<f32> = (0..(sr as usize * 2))
        .flat_map(|i| {
            let v = (i as f32 * 440.0 * std::f32::consts::TAU / sr as f32).sin() * 0.1;
            [v, v]
        })
        .collect();
    let quiet_buf = AudioBuffer::new(sr, 2, quiet_samples);
    let stats = analyze_audio_loudness(&quiet_buf, 0.0, 2.0);
    assert!(stats.peak_db < -18.0);
    let norm_gain = compute_normalize_gain(stats, -14.0, false);
    assert!(norm_gain > 1.5, "Expected normalization boost, got {norm_gain}");

    // 2. Beat detection: 4 sharp impulses spaced 0.5s apart
    let mut beat_samples = vec![0.0_f32; sr as usize * 3 * 2];
    for beat_sec in [0.5_f64, 1.0, 1.5, 2.0] {
        let start_f = (beat_sec * sr as f64) as usize;
        for k in 0..1600 {
            if start_f + k < sr as usize * 3 {
                let env = (-(k as f32) / 350.0).exp();
                let v = (k as f32 * 0.25).sin() * env * 0.9;
                beat_samples[(start_f + k) * 2] = v;
                beat_samples[(start_f + k) * 2 + 1] = v;
            }
        }
    }
    let beat_buf = AudioBuffer::new(sr, 2, beat_samples);
    let beats = detect_audio_beats(&beat_buf, 0.0, 3.0, 0.6);
    assert!(
        beats.len() >= 3,
        "Expected at least 3 detected beats, got {:?}",
        beats
    );

    // 3. Silence detection & ripple trim + Auto-ducking
    let mut voice_samples = vec![0.0_f32; sr as usize * 4 * 2];
    // Speech in [0.0, 1.0] and [2.5, 3.5], silence in [1.0, 2.5]
    for &(s0, s1) in &[(0.0_f64, 1.0_f64), (2.5, 3.5)] {
        let f0 = (s0 * sr as f64) as usize;
        let f1 = (s1 * sr as f64) as usize;
        for f in f0..f1 {
            let v = (f as f32 * 300.0 * std::f32::consts::TAU / sr as f32).sin() * 0.4;
            voice_samples[f * 2] = v;
            voice_samples[f * 2 + 1] = v;
        }
    }
    let voice_buf = AudioBuffer::new(sr, 2, voice_samples);
    let silent = detect_silent_regions(&voice_buf, 0.0, 4.0, -35.0, 0.5);
    assert!(!silent.is_empty(), "Expected silent gap around [1.0, 2.5]");

    let mut project = Project::default();
    let mut cache = MediaCache::new();
    let m_aid = project.alloc_id();
    let v_aid = project.alloc_id();
    cache.audio.insert(m_aid, std::sync::Arc::new(quiet_buf));
    cache.audio.insert(v_aid, std::sync::Arc::new(voice_buf));

    let a_tracks: Vec<u64> = project
        .tracks
        .iter()
        .filter(|t| t.kind == TrackKind::Audio)
        .map(|t| t.id)
        .collect();
    let music_cid = project.alloc_id();
    project.add_clip_to_track(
        a_tracks[0],
        Clip::new(
            music_cid,
            "Music",
            0.0,
            4.0,
            ClipContent::Audio {
                asset_id: m_aid,
                audio: AudioProperties::default(),
            },
        ),
    );
    let voice_cid = project.alloc_id();
    project.add_clip_to_track(
        a_tracks[1],
        Clip::new(
            voice_cid,
            "Voice",
            0.0,
            4.0,
            ClipContent::Audio {
                asset_id: v_aid,
                audio: AudioProperties::default(),
            },
        ),
    );

    let duck_kfs = generate_auto_ducking_keyframes(
        &mut project,
        &cache,
        music_cid,
        a_tracks[1],
        -12.0,
        -30.0,
        0.15,
        0.30,
    );
    assert!(duck_kfs >= 4, "Expected auto-ducking keyframes, got {duck_kfs}");

    let removed_gaps = trim_silence_from_clip(&mut project, &cache, voice_cid, -35.0, 0.5);
    assert!(removed_gaps >= 1, "Expected at least 1 silent gap trimmed");
}

#[test]
fn test_proxy_media_workflow_and_full_res_render() {
    use rust_video_editor::compositor::{render_frame, render_frame_with_proxy};
    use rust_video_editor::media::ProxyStatus;

    let mut cache = MediaCache::new();
    let (mut project, _) = rust_video_editor::ui::build_demo_project(&mut cache);
    let fonts = FontRegistry::new();
    let vid_asset = project.assets[0].clone();

    let status = cache
        .generate_proxy_sync(&vid_asset)
        .expect("generate proxy");
    assert!(matches!(status, ProxyStatus::Ready { frames, .. } if frames >= 5));
    assert_eq!(cache.get_proxy_status(vid_asset.id), status);

    project.use_proxies = true;
    let proxy_frame = render_frame_with_proxy(&project, &cache, &fonts, 1.0, 320, 180, true);
    let full_frame = render_frame(&project, &cache, &fonts, 1.0, 320, 180);
    assert_eq!(proxy_frame.width, 320);
    assert_eq!(full_frame.width, 320);
}

#[test]
fn test_export_queue_and_headless_cli_project_render() {
    use rust_video_editor::export::{render_project_file_headless, ExportJobStatus, ExportQueue};
    use rust_video_editor::media::export_project_bundle_bytes;

    // 1. Export queue lifecycle
    let mut queue = ExportQueue::new();
    let id1 = queue.push("1080p", ExportSettings::default());
    let id2 = queue.push("720p", ExportSettings::default());
    assert_eq!(queue.jobs.len(), 2);
    assert_eq!(queue.next_pending_index(), Some(0));
    queue.jobs[0].status = ExportJobStatus::Completed;
    assert_eq!(queue.next_pending_index(), Some(1));
    assert!(queue.remove(id2));
    queue.clear_finished();
    assert!(queue.jobs.is_empty());
    let _ = id1;

    // 2. Headless CLI renderer from a bundled .rve.zip project
    let mut cache = MediaCache::new();
    let (mut project, _) = rust_video_editor::ui::build_demo_project(&mut cache);
    project.set_work_area_in(0.0);
    project.set_work_area_out(0.5);

    let tmp_dir = std::env::temp_dir().join("rve_test_headless_cli");
    let _ = std::fs::create_dir_all(&tmp_dir);
    let bundle_path = tmp_dir.join("test_proj.rve.zip");
    let out_avi = tmp_dir.join("cli_out.avi");
    let bundle_bytes = export_project_bundle_bytes(&project, &cache).expect("bundle");
    std::fs::write(&bundle_path, &bundle_bytes).expect("write bundle");

    render_project_file_headless(
        &bundle_path,
        &out_avi,
        Some(160),
        Some(90),
        Some(10.0),
        75,
        true,
        true,
    )
    .expect("headless render");
    assert!(out_avi.exists());
    assert!(std::fs::metadata(&out_avi).unwrap().len() > 1000);
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn test_extended_export_formats_presets_overlays_and_audio_mastering() {
    use rust_video_editor::export::{
        estimate_export_size_mb, export_project_sync, parse_export_format_str, render_export_frame,
        ExportProgress, IncrementalExporter,
    };
    use rust_video_editor::media::{decode_audio_bytes, decode_y4m_bytes};
    use rust_video_editor::model::{
        AudioChannelLayout, ExportDeliveryPreset, ExportFormat, ExportSettings,
    };

    let mut cache = MediaCache::new();
    let (mut project, _) = build_demo_project(&mut cache);
    project.set_work_area_in(0.0);
    project.set_work_area_out(0.4);
    let fonts = FontRegistry::new();

    // 1. Delivery presets & format parser sanity
    for &preset in ExportDeliveryPreset::ALL {
        let mut s = ExportSettings::default();
        preset.apply_to(&mut s, true, false);
        assert!(estimate_export_size_mb(&project, &s) > 0.0);
    }
    assert_eq!(parse_export_format_str("hevc"), Some(ExportFormat::Mp4Hevc));
    assert_eq!(parse_export_format_str("prores"), Some(ExportFormat::MovProRes));
    assert_eq!(parse_export_format_str("y4m"), Some(ExportFormat::Y4mRaw));
    assert_eq!(parse_export_format_str("flac"), Some(ExportFormat::FlacAudio));
    assert_eq!(parse_export_format_str("still-png"), Some(ExportFormat::StillPng));

    // 2. Burn-in timecode & corner watermark alter rendered export frame
    let plain = render_export_frame(&project, &cache, &fonts, &ExportSettings::default(), 1.0, 240, 136);
    let overlay_settings = ExportSettings {
        burn_timecode: true,
        watermark_text: "DRAFT REVIEW".into(),
        ..ExportSettings::default()
    };
    let stamped = render_export_frame(&project, &cache, &fonts, &overlay_settings, 1.0, 240, 136);
    assert_ne!(plain.data, stamped.data, "Timecode + watermark should visibly stamp frame");

    let tmp_dir = std::env::temp_dir().join("rve_test_extended_exports");
    let _ = std::fs::remove_dir_all(&tmp_dir);
    std::fs::create_dir_all(&tmp_dir).unwrap();

    // 3. Pure-Rust Y4M export & roundtrip decode with built-in Y4M decoder
    let y4m_path = tmp_dir.join("out.y4m");
    let y4m_settings = ExportSettings {
        width: 128,
        height: 72,
        fps: 10.0,
        format: ExportFormat::Y4mRaw,
        export_work_area_only: true,
        export_subtitles_sidecar: true,
        output_path: y4m_path.clone(),
        ..ExportSettings::default()
    };
    export_project_sync(
        &project,
        &cache,
        &fonts,
        &y4m_settings,
        &ExportProgress::new(4, y4m_path.clone()),
    )
    .expect("export y4m");
    let y4m_bytes = std::fs::read(&y4m_path).expect("read y4m");
    let (decoded_frames, _, dw, dh) = decode_y4m_bytes(&y4m_bytes).expect("decode exported y4m");
    assert_eq!((dw, dh), (128, 72));
    assert!(decoded_frames.len() >= 4);
    // Sidecar .srt should also have been written because demo project has text overlay
    assert!(y4m_path.with_extension("srt").exists(), "Expected .srt sidecar file");

    // 4. Pure-Rust WAV Audio-Only export with Mono downmix & -14 LUFS mastering
    let wav_path = tmp_dir.join("podcast.wav");
    let wav_settings = ExportSettings {
        format: ExportFormat::WavAudio,
        export_work_area_only: true,
        audio_sample_rate: 44_100,
        audio_channels: AudioChannelLayout::Mono,
        audio_normalize_lufs: Some(-14.0),
        output_path: wav_path.clone(),
        ..ExportSettings::default()
    };
    export_project_sync(
        &project,
        &cache,
        &fonts,
        &wav_settings,
        &ExportProgress::new(1, wav_path.clone()),
    )
    .expect("export wav");
    let wav_bytes = std::fs::read(&wav_path).unwrap();
    let decoded_wav = decode_audio_bytes(wav_bytes, Some("wav")).expect("decode wav");
    assert_eq!(decoded_wav.sample_rate, 44_100);
    assert_eq!(decoded_wav.channels, 1);

    // 5. Still PNG & Still JPEG snapshot exports
    for (fmt, fname) in [
        (ExportFormat::StillPng, "thumb.png"),
        (ExportFormat::StillJpeg, "thumb.jpg"),
    ] {
        let p = tmp_dir.join(fname);
        let s = ExportSettings {
            width: 320,
            height: 180,
            format: fmt,
            quality: 90,
            snapshot_time: Some(1.5),
            burn_timecode: true,
            output_path: p.clone(),
            ..ExportSettings::default()
        };
        export_project_sync(&project, &cache, &fonts, &s, &ExportProgress::new(1, p.clone()))
            .expect("export still snapshot");
        let img = image::open(&p).expect("open exported snapshot");
        assert_eq!((img.width(), img.height()), (320, 180));
    }

    // 6. JPEG Frame Sequence export
    let jpg_seq_path = tmp_dir.join("jpg_seq");
    let jpg_seq_settings = ExportSettings {
        width: 120,
        height: 68,
        fps: 10.0,
        format: ExportFormat::JpegSequence,
        quality: 80,
        include_audio: true,
        export_work_area_only: true,
        output_path: jpg_seq_path.clone(),
        ..ExportSettings::default()
    };
    export_project_sync(
        &project,
        &cache,
        &fonts,
        &jpg_seq_settings,
        &ExportProgress::new(4, jpg_seq_path.clone()),
    )
    .expect("export jpeg sequence");
    assert!(jpg_seq_path.join("frame_000001.jpg").exists());
    assert!(jpg_seq_path.join("audio.wav").exists());

    // 7. In-memory IncrementalExporter (WASM path) for Y4M, JPEG zip, WAV, and Still PNG
    let cache_arc = std::sync::Arc::new(cache);
    let fonts_arc = std::sync::Arc::new(fonts);
    for fmt in [
        ExportFormat::Y4mRaw,
        ExportFormat::JpegSequence,
        ExportFormat::WavAudio,
        ExportFormat::StillPng,
        ExportFormat::StillJpeg,
    ] {
        let s = ExportSettings {
            width: 96,
            height: 54,
            fps: 10.0,
            format: fmt,
            export_work_area_only: true,
            export_subtitles_sidecar: true,
            snapshot_time: Some(0.2),
            output_path: PathBuf::from(format!("web_out.{}", fmt.web_extension())),
            ..ExportSettings::default()
        };
        let prog = ExportProgress::new(4, s.output_path.clone());
        let mut inc = IncrementalExporter::start(
            project.clone(),
            cache_arc.clone(),
            fonts_arc.clone(),
            s,
            prog,
        )
        .expect("start incremental");
        let mut finished = None;
        for _ in 0..50 {
            if let Some(payload) = inc.step_for_ms(500).expect("step incremental") {
                finished = Some(payload);
                break;
            }
        }
        let payload = finished.expect("incremental finished");
        assert!(
            payload.bytes.len() > 100,
            "Expected non-empty bytes for {fmt:?}, got {}",
            payload.bytes.len()
        );
    }

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

// =========================================================================
// Tests for TODO Items 21–30
// =========================================================================

#[test]
fn test_2d_motion_tracker_and_pinning_overlay() {
    use rust_video_editor::compositor::{
        apply_tracked_path_to_clip, track_point_in_video, MotionTrackConfig,
    };
    use rust_video_editor::model::{AudioProperties, TextProperties};

    let mut project = Project::default();
    let mut cache = MediaCache::new();
    let w = 160u32;
    let h = 90u32;
    let fps = 15.0_f64;
    let total_frames = 16usize; // ~1.0s

    // Build synthetic video: a bright white 20x20 square moving horizontally from x=0.25 to x=0.65
    let mut frames = Vec::with_capacity(total_frames);
    for i in 0..total_frames {
        let mut f = RgbaFrame::new(w, h, [18, 22, 30, 255]);
        let frac = i as f32 / (total_frames - 1) as f32;
        let cx = ((0.25 + 0.40 * frac) * w as f32).round() as i32;
        let cy = (0.50 * h as f32).round() as i32;
        for dy in -10..=10 {
            for dx in -10..=10 {
                let px = (cx + dx).clamp(0, w as i32 - 1) as u32;
                let py = (cy + dy).clamp(0, h as i32 - 1) as u32;
                f.set_pixel(px, py, [250, 250, 250, 255]);
            }
        }
        frames.push(std::sync::Arc::new(f));
    }

    let aid = project.alloc_id();
    let asset = cache
        .insert_predecoded_video(aid, "moving_box.avi".into(), w, h, fps, 1.0, frames, None)
        .expect("insert moving box video");
    project.assets.push(asset);

    let v1 = project.first_track_of_kind(TrackKind::Video).unwrap();
    let vid_cid = project.alloc_id();
    project.add_clip_to_track(
        v1,
        Clip::new(
            vid_cid,
            "Tracked Footage",
            0.0,
            1.0,
            ClipContent::Video {
                asset_id: aid,
                audio: AudioProperties::default(),
            },
        ),
    );

    let samples = track_point_in_video(
        &project,
        &cache,
        vid_cid,
        MotionTrackConfig {
            start_norm: [0.25, 0.50],
            template_radius_px: 10,
            search_radius_px: 20,
            step_fps: 15.0,
        },
    );
    assert!(samples.len() >= 10, "Expected >=10 tracked samples, got {}", samples.len());
    let first = samples.first().unwrap().1;
    let last = samples.last().unwrap().1;
    assert!((first[0] - 0.25).abs() < 0.05, "Start X should be near 0.25, got {}", first[0]);
    assert!(last[0] > 0.55, "Tracked end X should follow moving square >0.55, got {}", last[0]);
    assert!((last[1] - 0.50).abs() < 0.08, "Tracked Y should stay near 0.50, got {}", last[1]);

    // Pin tracked path onto a Text callout overlay
    let text_cid = project.alloc_id();
    project.add_clip_to_track(
        v1,
        Clip::new(
            text_cid,
            "Pinned Label",
            0.0,
            1.0,
            ClipContent::Text(TextProperties::default()),
        ),
    );
    let baked = apply_tracked_path_to_clip(&mut project, text_cid, &samples, false);
    assert!(baked >= 10, "Expected >=10 baked motion keyframes, got {baked}");
    let (_, pinned) = project.find_clip(text_cid).unwrap();
    let tr_start = pinned.evaluate_transform(0.0);
    let tr_end = pinned.evaluate_transform(1.0);
    assert!(
        tr_end.x > tr_start.x + 0.25,
        "Pinned overlay should move right: start={} end={}",
        tr_start.x,
        tr_end.x
    );
}

#[test]
fn test_polygon_mask_and_mask_keyframes() {
    use rust_video_editor::compositor::apply_crop_and_mask;
    use rust_video_editor::model::{ClipMask, CropRect, MaskShape};

    let solid = RgbaFrame::new(100, 100, [220, 120, 40, 255]);
    let mut mask = ClipMask {
        shape: MaskShape::Polygon,
        points: vec![[0.5, 0.2], [0.8, 0.5], [0.5, 0.8], [0.2, 0.5]],
        feather: 0.0,
        invert: false,
        ..ClipMask::default()
    };

    let masked = apply_crop_and_mask(&solid, &CropRect::default(), &mask);
    assert_eq!(masked.get_pixel(50, 50)[3], 255, "Center inside diamond should be opaque");
    assert_eq!(masked.get_pixel(5, 5)[3], 0, "Corner outside diamond should be transparent");
    assert_eq!(masked.get_pixel(95, 95)[3], 0, "Opposite corner should be transparent");

    // Keyframe polygon vertices across time and verify smooth interpolation
    mask.points = vec![[0.1, 0.2], [0.3, 0.2], [0.3, 0.8], [0.1, 0.8]];
    mask.center_x = 0.2;
    mask.upsert_keyframe(0.0);

    mask.points = vec![[0.7, 0.2], [0.9, 0.2], [0.9, 0.8], [0.7, 0.8]];
    mask.center_x = 0.8;
    mask.upsert_keyframe(2.0);
    assert_eq!(mask.keyframes.len(), 2);

    let mid = mask.evaluate_at(1.0);
    assert!((mid.center_x - 0.5).abs() < 1e-3, "Midpoint center_x should be 0.5, got {}", mid.center_x);
    assert!((mid.points[0][0] - 0.4).abs() < 1e-3, "Midpoint vertex 0 X should be 0.4, got {}", mid.points[0][0]);
    let mid_frame = apply_crop_and_mask(&solid, &CropRect::default(), &mid);
    assert_eq!(mid_frame.get_pixel(50, 50)[3], 255, "Midpoint polygon covers center (0.5, 0.5)");
    assert_eq!(mid_frame.get_pixel(15, 50)[3], 0, "Left edge outside midpoint polygon");

    assert!(mask.remove_keyframe_near(0.0, 0.05));
    assert_eq!(mask.keyframes.len(), 1);
}

#[test]
fn test_cubic_bezier_easing_and_speed_ramp_quadrature() {
    let smooth = Easing::smooth_bezier();
    assert!((smooth.apply(0.0) - 0.0).abs() < 1e-5);
    assert!((smooth.apply(1.0) - 1.0).abs() < 1e-5);
    let q1 = smooth.apply(0.25);
    let q2 = smooth.apply(0.50);
    let q3 = smooth.apply(0.75);
    assert!(q1 > 0.0 && q1 < q2 && q2 < q3 && q3 < 1.0, "Smooth bezier should be monotonic: {q1}, {q2}, {q3}");

    // Overshoot cubic-bezier (y1 > 1.0)
    let overshoot = Easing::from_bezier_controls(0.3, 1.5, 0.7, 1.5);
    let (x1, y1, x2, y2) = overshoot.to_bezier_controls();
    assert!((x1 - 0.3).abs() < 0.01 && (y1 - 1.5).abs() < 0.01);
    assert!((x2 - 0.7).abs() < 0.01 && (y2 - 1.5).abs() < 0.01);
    assert!(overshoot.apply(0.5) > 1.0, "Overshoot bezier should exceed 1.0 at t=0.5");

    // Speed ramp with CubicBezier easing integrates smoothly via quadrature
    let mut clip = Clip::new(
        1,
        "Bezier Ramp",
        0.0,
        2.0,
        ClipContent::Adjustment,
    );
    clip.upsert_speed_keyframe(0.0, 1.0, Easing::Linear);
    clip.upsert_speed_keyframe(2.0, 3.0, Easing::smooth_bezier());
    let integrated = clip.integrated_source_offset(2.0);
    assert!(
        (integrated - 4.0).abs() < 0.15,
        "Symmetric S-curve ramp from 1x to 3x over 2s should integrate near 4.0s, got {integrated}"
    );
}

#[test]
fn test_audio_mixer_solo_gain_pan_and_master_bus() {
    use rust_video_editor::audio::{compute_audio_levels, compute_per_track_levels};
    use rust_video_editor::media::AudioBuffer;
    use rust_video_editor::model::{AudioProperties, MasterAudioBus};

    let sr = 24_000u32;
    let frames = sr as usize; // 1.0s
    let make_sine = |freq: f32, amp: f32| -> AudioBuffer {
        let mut s = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = (std::f32::consts::TAU * freq * i as f32 / sr as f32).sin() * amp;
            s.push(v);
            s.push(v);
        }
        AudioBuffer::new(sr, 2, s)
    };

    let mut project = Project::default();
    let mut cache = MediaCache::new();
    let a1 = project.alloc_id();
    let a2 = project.alloc_id();
    cache.audio.insert(a1, std::sync::Arc::new(make_sine(440.0, 0.4)));
    cache.audio.insert(a2, std::sync::Arc::new(make_sine(880.0, 0.4)));
    for (id, name) in [(a1, "tone1.wav"), (a2, "tone2.wav")] {
        project.assets.push(MediaAsset {
            id,
            name: name.into(),
            path: PathBuf::from(name),
            kind: MediaKind::Audio,
            duration: 1.0,
            width: 0,
            height: 0,
            fps: 0.0,
            has_audio: true,
            procedural_tag: None,
        });
    }

    let t1 = project.add_track("Audio A", TrackKind::Audio);
    let t2 = project.add_track("Audio B", TrackKind::Audio);
    let c1 = project.alloc_id();
    let c2 = project.alloc_id();
    project.add_clip_to_track(
        t1,
        Clip::new(c1, "Tone A", 0.0, 1.0, ClipContent::Audio { asset_id: a1, audio: AudioProperties::default() }),
    );
    project.add_clip_to_track(
        t2,
        Clip::new(c2, "Tone B", 0.0, 1.0, ClipContent::Audio { asset_id: a2, audio: AudioProperties::default() }),
    );

    // 1. Track Solo mutes non-soloed tracks
    project.tracks.iter_mut().find(|t| t.id == t1).unwrap().solo = true;
    assert!(project.any_track_soloed());
    let levels = compute_per_track_levels(&project, &cache, 0.2);
    assert!(levels[&t1].rms_l > 0.1, "Soloed track A should be audible");
    assert!(levels[&t2].rms_l < 1e-4, "Non-soloed track B should be muted");

    // 2. Track Pan hard-left
    project.tracks.iter_mut().find(|t| t.id == t1).unwrap().pan = -1.0;
    let panned = mix_audio_range(&project, &cache, 0.2, 2400, sr);
    let panned_vu = compute_audio_levels(&panned);
    assert!(panned_vu.rms_l > panned_vu.rms_r * 5.0, "Hard-left pan should isolate left channel");

    // 3. Master Bus stereo_width = 0.0 collapses stereo to mono
    project.master_bus = MasterAudioBus {
        stereo_width: 0.0,
        ..MasterAudioBus::default()
    };
    let mono_mix = mix_audio_range(&project, &cache, 0.2, 2400, sr);
    let max_diff = mono_mix
        .chunks_exact(2)
        .map(|c| (c[0] - c[1]).abs())
        .fold(0.0_f32, f32::max);
    assert!(max_diff < 1e-3, "Master stereo_width=0.0 should collapse L/R to mono, diff={max_diff}");

    // 4. Master Bus limiter clamps boosted signal near ceiling (-6 dB ~= 0.501)
    project.tracks.iter_mut().find(|t| t.id == t1).unwrap().pan = 0.0;
    project.tracks.iter_mut().find(|t| t.id == t1).unwrap().gain = 3.0;
    project.master_bus = MasterAudioBus {
        limiter_ceiling_db: -6.0,
        ..MasterAudioBus::default()
    };
    let limited = mix_audio_range(&project, &cache, 0.2, 2400, sr);
    let peak = limited.iter().map(|v| v.abs()).fold(0.0_f32, f32::max);
    assert!(peak <= 0.52, "Master bus -6 dB limiter should clamp peak near 0.50, got {peak}");
}

#[test]
fn test_creative_audio_fx_and_pitch_preserving_time_stretch() {
    use rust_video_editor::audio::{apply_pitch_shift_inplace, compute_audio_levels};
    use rust_video_editor::media::AudioBuffer;
    use rust_video_editor::model::{AudioEffects, AudioProperties};

    let sr = 24_000u32;
    let frames = sr as usize; // 1.0s
    let make_tone = |freq: f32| -> AudioBuffer {
        let mut s = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = (std::f32::consts::TAU * freq * i as f32 / sr as f32).sin() * 0.5;
            s.push(v);
            s.push(v);
        }
        AudioBuffer::new(sr, 2, s)
    };
    let make_burst = || -> AudioBuffer {
        let mut s = vec![0.0_f32; frames * 2];
        for i in 0..(sr as usize / 10) {
            let v = (std::f32::consts::TAU * 660.0 * i as f32 / sr as f32).sin() * 0.7;
            s[i * 2] = v;
            s[i * 2 + 1] = v;
        }
        AudioBuffer::new(sr, 2, s)
    };

    let mut project = Project::default();
    let mut cache = MediaCache::new();
    let low_id = project.alloc_id();
    let high_id = project.alloc_id();
    let burst_id = project.alloc_id();
    cache.audio.insert(low_id, std::sync::Arc::new(make_tone(120.0)));
    cache.audio.insert(high_id, std::sync::Arc::new(make_tone(3500.0)));
    cache.audio.insert(burst_id, std::sync::Arc::new(make_burst()));
    for (id, name) in [(low_id, "low.wav"), (high_id, "high.wav"), (burst_id, "burst.wav")] {
        project.assets.push(MediaAsset {
            id,
            name: name.into(),
            path: PathBuf::from(name),
            kind: MediaKind::Audio,
            duration: 1.0,
            width: 0,
            height: 0,
            fps: 0.0,
            has_audio: true,
            procedural_tag: None,
        });
    }

    let tid = project.first_track_of_kind(TrackKind::Audio).unwrap();
    let cid = project.alloc_id();
    project.add_clip_to_track(
        tid,
        Clip::new(
            cid,
            "FX Test",
            0.0,
            1.0,
            ClipContent::Audio {
                asset_id: low_id,
                audio: AudioProperties {
                    effects: AudioEffects {
                        high_pass_hz: 1500.0,
                        ..AudioEffects::default()
                    },
                    ..AudioProperties::default()
                },
            },
        ),
    );
    let hpf_low = compute_audio_levels(&mix_audio_range(&project, &cache, 0.2, 4800, sr));

    // Switch same HPF clip to 3500 Hz tone -> should pass much louder
    if let Some((_, c)) = project.find_clip_mut(cid) {
        if let ClipContent::Audio { asset_id, .. } = &mut c.content {
            *asset_id = high_id;
        }
    }
    let hpf_high = compute_audio_levels(&mix_audio_range(&project, &cache, 0.2, 4800, sr));
    assert!(
        hpf_high.rms_l > hpf_low.rms_l * 3.0,
        "1500Hz HPF should attenuate 120Hz ({}) vs 3500Hz ({})",
        hpf_low.rms_l,
        hpf_high.rms_l
    );

    // LPF @ 400Hz should attenuate 3500Hz
    if let Some((_, c)) = project.find_clip_mut(cid) {
        if let ClipContent::Audio { audio, .. } = &mut c.content {
            audio.effects = AudioEffects {
                low_pass_hz: 400.0,
                ..AudioEffects::default()
            };
        }
    }
    let lpf_high = compute_audio_levels(&mix_audio_range(&project, &cache, 0.2, 4800, sr));
    assert!(lpf_high.rms_l < hpf_high.rms_l * 0.35, "400Hz LPF should strongly attenuate 3500Hz");

    // Stereo Delay + Schroeder Reverb add tail after a short 0.1s burst ends
    if let Some((_, c)) = project.find_clip_mut(cid) {
        if let ClipContent::Audio { asset_id, audio } = &mut c.content {
            *asset_id = burst_id;
            audio.effects = AudioEffects {
                delay_ms: 150.0,
                delay_feedback: 0.5,
                delay_mix: 0.6,
                reverb_room: 0.75,
                reverb_mix: 0.5,
                ..AudioEffects::default()
            };
        }
    }
    let full_wet = mix_audio_range(&project, &cache, 0.0, (sr as f64 * 0.6) as usize, sr);
    let tail_start = (sr as f64 * 0.22) as usize * 2;
    let tail_vu = compute_audio_levels(&full_wet[tail_start..]);
    assert!(tail_vu.rms_l > 0.01, "Delay + Reverb should produce audible tail after burst, got {}", tail_vu.rms_l);

    // Pitch-preserving time stretch (2x speed + preserve_pitch) & direct pitch shifter
    if let Some((_, c)) = project.find_clip_mut(cid) {
        c.playback_rate = 2.0;
        if let ClipContent::Audio { asset_id, audio } = &mut c.content {
            *asset_id = low_id;
            audio.preserve_pitch = true;
            audio.effects = AudioEffects::default();
        }
    }
    let stretched = mix_audio_range(&project, &cache, 0.0, 4800, sr);
    assert!(stretched.iter().all(|v| v.is_finite()));
    assert!(compute_audio_levels(&stretched).rms_l > 0.05);

    let mut pitch_buf = make_tone(440.0).samples;
    apply_pitch_shift_inplace(&mut pitch_buf, sr, 5.0);
    assert!(pitch_buf.iter().all(|v| v.is_finite()));
    assert!(compute_audio_levels(&pitch_buf).rms_l > 0.05);
}

#[test]
fn test_procedural_video_generators() {
    use rust_video_editor::model::{GeneratorKind, GeneratorShapeKind, VisualizerStyle};

    let mut cache = MediaCache::new();
    let (mut project, _) = build_demo_project(&mut cache);
    // Clear existing visual clips so we inspect each generator cleanly (keep audio for visualizer)
    for t in &mut project.tracks {
        if t.kind == TrackKind::Video {
            t.clips.clear();
        }
    }
    project.background_color = [10, 10, 10, 255];
    let fonts = FontRegistry::new();

    // 1. SolidColor
    let c_solid = project.add_generator_clip(
        GeneratorKind::SolidColor { color: [200, 50, 80, 255] },
        0.0,
        2.0,
    );
    let f_solid = render_frame(&project, &cache, &fonts, 0.5, 64, 36);
    assert_eq!(f_solid.get_pixel(32, 18), [200, 50, 80, 255]);
    project.delete_clip(c_solid);

    // 2. LinearGradient
    let c_grad = project.add_generator_clip(
        GeneratorKind::LinearGradient {
            start_color: [240, 20, 20, 255],
            end_color: [20, 20, 240, 255],
            angle_deg: 0.0,
            animate_speed: 0.0,
        },
        0.0,
        2.0,
    );
    let f_grad = render_frame(&project, &cache, &fonts, 0.5, 64, 36);
    let left_px = f_grad.get_pixel(2, 18);
    let right_px = f_grad.get_pixel(61, 18);
    assert!(left_px[0] > right_px[0] + 100 && right_px[2] > left_px[2] + 100);
    project.delete_clip(c_grad);

    // 3. Vector Shape
    let c_shape = project.add_generator_clip(
        GeneratorKind::Shape {
            shape_kind: GeneratorShapeKind::Circle,
            fill_color: [40, 220, 100, 255],
            stroke_color: [255, 255, 255, 255],
            stroke_width_rel: 0.04,
            corner_radius: 0.1,
        },
        0.0,
        2.0,
    );
    let f_shape = render_frame(&project, &cache, &fonts, 0.5, 64, 64);
    assert_eq!(f_shape.get_pixel(32, 32), [40, 220, 100, 255]);
    assert_eq!(f_shape.get_pixel(2, 2), [10, 10, 10, 255]);
    project.delete_clip(c_shape);

    // 4. CountdownTimer
    let c_timer = project.add_generator_clip(
        GeneratorKind::CountdownTimer {
            start_seconds: 10.0,
            count_up: false,
            color: [255, 255, 255, 255],
            bg_color: [20, 20, 20, 220],
            font_size_rel: 0.14,
        },
        0.0,
        4.0,
    );
    let f_t0 = render_frame(&project, &cache, &fonts, 0.2, 160, 90);
    let f_t1 = render_frame(&project, &cache, &fonts, 2.2, 160, 90);
    assert_ne!(f_t0.data, f_t1.data, "Countdown timer frame should update over time");
    project.delete_clip(c_timer);

    // 5. AudioVisualizer (Bars & Waveform)
    for style in [VisualizerStyle::Bars, VisualizerStyle::Waveform] {
        let c_viz = project.add_generator_clip(
            GeneratorKind::AudioVisualizer {
                style,
                bar_count: 16,
                color_low: [40, 200, 255, 255],
                color_high: [255, 80, 160, 255],
            },
            0.0,
            3.0,
        );
        let f_viz = render_frame(&project, &cache, &fonts, 0.5, 160, 90);
        let lit_pixels = f_viz
            .data
            .chunks_exact(4)
            .filter(|p| p[0] > 30 || p[1] > 30 || p[2] > 30)
            .count();
        assert!(lit_pixels > 20, "AudioVisualizer {style:?} should draw reactive pixels, got {lit_pixels}");
        project.delete_clip(c_viz);
    }
}

#[test]
fn test_scene_cut_detection_and_smart_split() {
    use rust_video_editor::media::detect_scene_cuts;
    use rust_video_editor::model::AudioProperties;

    let mut project = Project::default();
    let mut cache = MediaCache::new();
    let fps = 8.0_f64;
    let mut frames = Vec::new();
    // Shot 1 [0..1s]: dark blue, Shot 2 [1..2s]: bright red, Shot 3 [2..3s]: bright green
    for i in 0..24 {
        let col = if i < 8 {
            [15, 25, 180, 255]
        } else if i < 16 {
            [240, 30, 20, 255]
        } else {
            [30, 235, 40, 255]
        };
        frames.push(std::sync::Arc::new(RgbaFrame::new(96, 54, col)));
    }
    let aid = project.alloc_id();
    let asset = cache
        .insert_predecoded_video(aid, "three_shots.avi".into(), 96, 54, fps, 3.0, frames, None)
        .expect("insert 3-shot video");
    project.assets.push(asset.clone());

    let cuts = detect_scene_cuts(&asset, &cache, 0.0, 3.0, 0.5);
    assert_eq!(cuts.len(), 2, "Should detect 2 scene cuts, got {cuts:?}");
    assert!((cuts[0] - 1.0).abs() < 0.35, "First cut near 1.0s, got {}", cuts[0]);
    assert!((cuts[1] - 2.0).abs() < 0.35, "Second cut near 2.0s, got {}", cuts[1]);

    // Smart-split the clip at detected cut times
    let v1 = project.first_track_of_kind(TrackKind::Video).unwrap();
    let cid = project.alloc_id();
    project.add_clip_to_track(
        v1,
        Clip::new(
            cid,
            "MultiShot",
            0.0,
            3.0,
            ClipContent::Video {
                asset_id: aid,
                audio: AudioProperties::default(),
            },
        ),
    );
    let created = project.split_clip_at_times(cid, &cuts);
    assert_eq!(created.len(), 2, "Splitting at 2 cuts should create 2 new clips");
    let track = project.tracks.iter().find(|t| t.id == v1).unwrap();
    assert_eq!(track.clips.len(), 3, "Track should now contain 3 shot clips");
    let total_dur: f64 = track.clips.iter().map(|c| c.duration).sum();
    assert!((total_dur - 3.0).abs() < 1e-3, "Split clips should preserve total duration 3.0s");
}

#[test]
fn test_ab_split_screen_and_global_fx_bypass() {
    use rust_video_editor::compositor::{composite_ab_split, render_frame_with_options, RenderOptions};
    use rust_video_editor::model::{VideoEffect, VideoEffectKind};

    let mut project = Project::default();
    let mut cache = MediaCache::new();
    let fonts = FontRegistry::new();
    let aid = project.alloc_id();
    cache
        .images
        .insert(aid, std::sync::Arc::new(RgbaFrame::new(64, 64, [20, 40, 200, 255])));
    project.assets.push(MediaAsset {
        id: aid,
        name: "blue.png".into(),
        path: PathBuf::from("blue.png"),
        kind: MediaKind::Image,
        duration: 4.0,
        width: 64,
        height: 64,
        fps: 0.0,
        has_audio: false,
        procedural_tag: None,
    });
    let v1 = project.first_track_of_kind(TrackKind::Video).unwrap();
    let cid = project.alloc_id();
    let mut clip = Clip::new(cid, "Graded", 0.0, 4.0, ClipContent::Image { asset_id: aid });
    clip.effects.push(VideoEffect::new(project.alloc_id(), VideoEffectKind::Invert));
    project.add_clip_to_track(v1, clip);

    let raw = render_frame_with_options(
        &project,
        &cache,
        &fonts,
        1.0,
        64,
        64,
        RenderOptions {
            bypass_effects: true,
            ..RenderOptions::default()
        },
    );
    let graded = render_frame_with_options(
        &project,
        &cache,
        &fonts,
        1.0,
        64,
        64,
        RenderOptions::default(),
    );
    assert_eq!(raw.get_pixel(32, 32), [20, 40, 200, 255]);
    assert_eq!(graded.get_pixel(32, 32), [235, 215, 55, 255]);

    let split = composite_ab_split(&raw, &graded, 0.5);
    assert_eq!(split.get_pixel(10, 32), [20, 40, 200, 255], "Left of wipe should show raw frame");
    assert_eq!(split.get_pixel(54, 32), [235, 215, 55, 255], "Right of wipe should show graded frame");
}

#[test]
fn test_multicam_audio_sync_switching_and_quad_grid() {
    use rust_video_editor::audio::estimate_audio_sync_offset;
    use rust_video_editor::compositor::{render_frame_with_options, RenderOptions};
    use rust_video_editor::media::AudioBuffer;
    use rust_video_editor::model::AudioProperties;

    // 1. Audio waveform cross-correlation sync recovers a known 0.40s offset
    let sr = 16_000u32;
    let total_s = 3.0_f64;
    let n = (sr as f64 * total_s) as usize;
    let make_claps = |shift_s: f64| -> AudioBuffer {
        let mut s = vec![0.0_f32; n * 2];
        for clap_t in [0.5_f64, 1.15, 1.85] {
            let start = ((clap_t + shift_s) * sr as f64).round() as isize;
            for k in 0..800 {
                let idx = start + k;
                if idx >= 0 && (idx as usize) < n {
                    let v = (k as f32 * 0.2).sin() * 0.85;
                    s[idx as usize * 2] = v;
                    s[idx as usize * 2 + 1] = v;
                }
            }
        }
        AudioBuffer::new(sr, 2, s)
    };
    let ref_buf = make_claps(0.0);
    let shifted_buf = make_claps(0.40);
    let est = estimate_audio_sync_offset(&ref_buf, &shifted_buf, 1.5);
    assert!(
        (est - 0.40).abs() < 0.06,
        "Expected multicam audio sync offset ~0.40s, got {est:.3}s"
    );

    // 2. Group 2 video clips into a Multicam Clip, record a live angle cut, and render both active + 2x2 grid
    let mut project = Project::default();
    let mut cache = MediaCache::new();
    let fonts = FontRegistry::new();

    let cam1_id = project.alloc_id();
    let cam2_id = project.alloc_id();
    let red_frames: Vec<_> = (0..20)
        .map(|_| std::sync::Arc::new(RgbaFrame::new(64, 36, [230, 30, 30, 255])))
        .collect();
    let green_frames: Vec<_> = (0..20)
        .map(|_| std::sync::Arc::new(RgbaFrame::new(64, 36, [30, 220, 40, 255])))
        .collect();
    let a1 = cache
        .insert_predecoded_video(cam1_id, "cam1.avi".into(), 64, 36, 10.0, 2.0, red_frames, Some(ref_buf))
        .unwrap();
    let a2 = cache
        .insert_predecoded_video(cam2_id, "cam2.avi".into(), 64, 36, 10.0, 2.0, green_frames, Some(shifted_buf))
        .unwrap();
    project.assets.push(a1);
    project.assets.push(a2);

    let v1 = project.first_track_of_kind(TrackKind::Video).unwrap();
    let c1 = project.alloc_id();
    let c2 = project.alloc_id();
    project.add_clip_to_track(
        v1,
        Clip::new(c1, "Cam 1", 0.0, 2.0, ClipContent::Video { asset_id: cam1_id, audio: AudioProperties::default() }),
    );
    project.add_clip_to_track(
        v1,
        Clip::new(c2, "Cam 2", 0.0, 2.0, ClipContent::Video { asset_id: cam2_id, audio: AudioProperties::default() }),
    );

    let mc_id = project
        .create_multicam_clip(&[c1, c2], "Interview Multicam")
        .expect("create multicam clip");
    if let Some((_, mc_clip)) = project.find_clip_mut(mc_id) {
        if let ClipContent::Multicam(mc) = &mut mc_clip.content {
            mc.record_cut(1.0, 1);
            assert_eq!(mc.angle_at(0.5), 0);
            assert_eq!(mc.angle_at(1.5), 1);
        }
    }

    let f_cam1 = render_frame(&project, &cache, &fonts, 0.5, 64, 36);
    let f_cam2 = render_frame(&project, &cache, &fonts, 1.5, 64, 36);
    assert!(f_cam1.get_pixel(32, 18)[0] > 200, "Before cut should render Cam 1 (red)");
    assert!(f_cam2.get_pixel(32, 18)[1] > 190, "After cut should render Cam 2 (green)");

    // 2x2 multicam grid preview shows Cam 1 top-left and Cam 2 top-right simultaneously
    let f_grid = render_frame_with_options(
        &project,
        &cache,
        &fonts,
        0.5,
        128,
        72,
        RenderOptions {
            multicam_grid_preview: true,
            ..RenderOptions::default()
        },
    );
    assert!(f_grid.get_pixel(32, 28)[0] > 180, "Quad grid top-left should show Cam 1 (red)");
    assert!(f_grid.get_pixel(96, 28)[1] > 180, "Quad grid top-right should show Cam 2 (green)");
}

#[test]
fn test_shortcuts_config_and_workspace_layouts() {
    use rust_video_editor::ui::{ShortcutConfig, WorkspaceLayout};

    assert_eq!(WorkspaceLayout::ALL.len(), 4);
    assert_eq!(ShortcutConfig::parse_egui_key("s"), Some(egui::Key::S));
    assert_eq!(ShortcutConfig::parse_egui_key("B"), Some(egui::Key::B));
    assert_eq!(ShortcutConfig::parse_egui_key("F5"), Some(egui::Key::F5));
    assert_eq!(ShortcutConfig::parse_egui_key("invalid_key"), None);

    let mut cfg = ShortcutConfig::default();
    cfg.split_key = "Q".to_string();
    cfg.bypass_fx_key = "F2".to_string();
    let json = serde_json::to_string(&cfg).expect("serialize ShortcutConfig");
    let loaded: ShortcutConfig = serde_json::from_str(&json).expect("deserialize ShortcutConfig");
    assert_eq!(loaded.split_key, "Q");
    assert_eq!(loaded.bypass_fx_key, "F2");
}

#[test]
fn test_video_stabilization_analysis_and_render() {
    use rust_video_editor::compositor::analyze_video_stabilization;

    let mut project = Project::default();
    let mut cache = MediaCache::new();
    let fonts = FontRegistry::new();

    // Create a synthetic 12-frame video with a bright textured box shaking back & forth
    let mut frames = Vec::new();
    for i in 0..12 {
        let mut f = RgbaFrame::new(160, 90, [20, 24, 30, 255]);
        let jitter_x: i32 = if i % 2 == 0 { -6 } else { 6 };
        let jitter_y: i32 = if i % 3 == 0 { -4 } else { 4 };
        for y in 20..70 {
            for x in 40..120 {
                let px = (x + jitter_x).clamp(0, 159) as u32;
                let py = (y + jitter_y).clamp(0, 89) as u32;
                let checker = (((x / 8) + (y / 8)) % 2) as u8 * 180 + 40;
                f.set_pixel(px, py, [checker, checker, 220, 255]);
            }
        }
        frames.push(std::sync::Arc::new(f));
    }

    let aid = project.alloc_id();
    let asset = cache
        .insert_predecoded_video(aid, "shaky.avi".into(), 160, 90, 12.0, 1.0, frames, None)
        .unwrap();
    project.assets.push(asset);

    let v1 = project.first_track_of_kind(TrackKind::Video).unwrap();
    let cid = project.alloc_id();
    project.add_clip_to_track(
        v1,
        Clip::new(
            cid,
            "Shaky Clip",
            0.0,
            1.0,
            ClipContent::Video {
                asset_id: aid,
                audio: AudioProperties::default(),
            },
        ),
    );

    let stab = analyze_video_stabilization(&project, &cache, cid, 0.7, 1.25, 12.0);
    assert!(stab.is_active());
    assert!(stab.samples.len() >= 10);
    let (_, _, _, scale) = stab.evaluate_at(0.5);
    assert!((1.0..=1.25).contains(&scale));

    if let Some((_, c)) = project.find_clip_mut(cid) {
        c.stabilization = stab;
    }
    let out = render_frame(&project, &cache, &fonts, 0.5, 160, 90);
    assert_eq!(out.width, 160);
    assert_eq!(out.height, 90);

    // JSON round-trip preserves stabilization data
    let bytes = project.to_json_bytes().unwrap();
    let loaded = Project::from_json_bytes(&bytes).unwrap();
    let (_, loaded_clip) = loaded.find_clip(cid).unwrap();
    assert!(loaded_clip.stabilization.is_active());
}

#[test]
fn test_timeline_slip_slide_roll_and_close_gaps() {
    let mut project = Project::default();
    let v1 = project.first_track_of_kind(TrackKind::Video).unwrap();

    let c1 = project.alloc_id();
    let c2 = project.alloc_id();
    let c3 = project.alloc_id();
    project.add_clip_to_track(v1, Clip::new(c1, "A", 0.0, 2.0, ClipContent::Adjustment));
    project.add_clip_to_track(v1, Clip::new(c2, "B", 2.0, 2.0, ClipContent::Adjustment));
    project.add_clip_to_track(v1, Clip::new(c3, "C", 4.0, 2.0, ClipContent::Adjustment));

    // Slip: shifts source_in without changing timeline start/duration
    assert!(project.slip_clip(c2, 1.5, Some(10.0)));
    let (_, b) = project.find_clip(c2).unwrap();
    assert!((b.source_in - 1.5).abs() < 1e-6);
    assert!((b.start_time - 2.0).abs() < 1e-6);
    assert!((b.duration - 2.0).abs() < 1e-6);

    // Slide: move B +0.5s -> A grows to 2.5s, B is at 2.5..4.5, C shrinks to 4.5..6.0
    assert!(project.slide_clip(c2, 0.5));
    assert!((project.find_clip(c1).unwrap().1.duration - 2.5).abs() < 1e-6);
    assert!((project.find_clip(c2).unwrap().1.start_time - 2.5).abs() < 1e-6);
    assert!((project.find_clip(c3).unwrap().1.start_time - 4.5).abs() < 1e-6);
    assert!((project.find_clip(c3).unwrap().1.duration - 1.5).abs() < 1e-6);

    // Roll edit between A and B by -0.5s -> A is 0..2.0, B is 2.0..4.5
    assert!(project.roll_edit(c1, c2, -0.5));
    assert!((project.find_clip(c1).unwrap().1.duration - 2.0).abs() < 1e-6);
    assert!((project.find_clip(c2).unwrap().1.start_time - 2.0).abs() < 1e-6);
    assert!((project.find_clip(c2).unwrap().1.duration - 2.5).abs() < 1e-6);

    // Introduce gaps and close them
    project.find_clip_mut(c2).unwrap().1.start_time = 5.0;
    project.find_clip_mut(c3).unwrap().1.start_time = 10.0;
    let moved = project.close_gaps_on_track(v1);
    assert_eq!(moved, 2);
    assert!((project.find_clip(c1).unwrap().1.start_time - 0.0).abs() < 1e-6);
    assert!((project.find_clip(c2).unwrap().1.start_time - 2.0).abs() < 1e-6);
    assert!((project.find_clip(c3).unwrap().1.start_time - 4.5).abs() < 1e-6);
}

#[test]
fn test_source_monitor_subclips_and_three_point_editing() {
    let mut project = Project::default();
    let aid = project.alloc_id();
    project.assets.push(MediaAsset {
        id: aid,
        name: "interview.mp4".into(),
        path: PathBuf::from("interview.mp4"),
        kind: MediaKind::Video,
        duration: 20.0,
        width: 1920,
        height: 1080,
        fps: 30.0,
        has_audio: true,
        procedural_tag: None,
    });

    // Save Subclip
    let sub_id = project
        .create_subclip("Best Answer", aid, 4.0, 7.5)
        .expect("create subclip");
    assert_eq!(project.subclips.len(), 1);
    assert_eq!(project.subclips[0].id, sub_id);
    assert!((project.subclips[0].out_time - project.subclips[0].in_time - 3.5).abs() < 1e-6);

    let v1 = project.first_track_of_kind(TrackKind::Video).unwrap();
    // Place an initial 10s base clip
    let base_id = project
        .insert_range_at(v1, aid, 0.0, 0.0, 10.0, false)
        .expect("insert base");
    assert!(project.find_clip(base_id).is_some());

    // 3-point Overwrite [2.0..5.0] -> splits base clip into 0..2, new 2..5 (source_in 4.0), remnant 5..10
    let ow_id = project
        .insert_range_at(v1, aid, 2.0, 4.0, 7.0, false)
        .expect("overwrite");
    let track = project.tracks.iter().find(|t| t.id == v1).unwrap();
    assert_eq!(track.clips.len(), 3);
    assert!((project.find_clip(ow_id).unwrap().1.source_in - 4.0).abs() < 1e-6);

    // 3-point Insert (ripple) at t=2.0 for 2.0s -> shifts existing clips >= 2.0 right by 2.0s
    let ins_id = project
        .insert_range_at(v1, aid, 2.0, 10.0, 12.0, true)
        .expect("insert ripple");
    let track = project.tracks.iter().find(|t| t.id == v1).unwrap();
    assert_eq!(track.clips.len(), 4);
    assert!((project.find_clip(ins_id).unwrap().1.start_time - 2.0).abs() < 1e-6);
    assert!((project.find_clip(ow_id).unwrap().1.start_time - 4.0).abs() < 1e-6);
}

#[test]
fn test_layer_parenting_clip_linking_and_track_mattes() {
    use rust_video_editor::model::{GeneratorKind, TrackMatte, TrackMatteKind};

    let mut project = Project::default();
    let cache = MediaCache::new();
    let fonts = FontRegistry::new();

    let v1 = project.tracks[0].id;
    let v2 = project.tracks[1].id;
    let v3 = project.tracks[2].id;

    // Parent clip moves from x=0.5 to x=0.75
    let parent_id = project.alloc_id();
    let mut parent = Clip::new(
        parent_id,
        "Parent",
        0.0,
        2.0,
        ClipContent::Generator(GeneratorKind::SolidColor {
            color: [220, 40, 40, 255],
        }),
    );
    parent.transform.x = 0.70;
    parent.transform.y = 0.60;
    parent.transform.scale_x = 0.5;
    parent.transform.scale_y = 0.5;
    project.add_clip_to_track(v1, parent);

    // Child clip inherits parent transform
    let child_id = project.alloc_id();
    let mut child = Clip::new(
        child_id,
        "Child",
        0.0,
        2.0,
        ClipContent::Generator(GeneratorKind::SolidColor {
            color: [40, 220, 60, 255],
        }),
    );
    child.parent_clip_id = Some(parent_id);
    child.transform.x = 0.60; // +0.10 offset from center -> scaled by 0.5 -> +0.05 -> 0.75
    child.transform.y = 0.50;
    project.add_clip_to_track(v2, child);

    let wt = project.evaluate_world_transform(child_id, 0.5).unwrap();
    assert!((wt.x - 0.75).abs() < 1e-4, "Expected child world x=0.75, got {}", wt.x);
    assert!((wt.y - 0.60).abs() < 1e-4, "Expected child world y=0.60, got {}", wt.y);
    assert!((wt.scale_x - 0.5).abs() < 1e-4);

    // Clip Linking
    let gid = project.link_clips(&[parent_id, child_id]).expect("link clips");
    assert_eq!(project.linked_clip_ids(parent_id).len(), 2);
    assert_eq!(project.find_clip(child_id).unwrap().1.linked_group_id, Some(gid));
    assert_eq!(project.unlink_clips(&[parent_id, child_id]), 2);
    assert_eq!(project.linked_clip_ids(parent_id), vec![parent_id]);

    // Track Matte: use v3 (centered white circle on transparent background) as Alpha Matte for a full-frame blue clip on v2
    let mut matte_proj = Project::default();
    matte_proj.background_color = [0, 0, 0, 255];
    let mv1 = matte_proj.tracks[0].id;
    let mv2 = matte_proj.tracks[1].id;
    let blue_id = matte_proj.alloc_id();
    let mut blue_clip = Clip::new(
        blue_id,
        "Blue Fill",
        0.0,
        2.0,
        ClipContent::Generator(GeneratorKind::SolidColor {
            color: [30, 80, 240, 255],
        }),
    );
    blue_clip.track_matte = TrackMatte {
        source_track_id: Some(mv2),
        kind: TrackMatteKind::Alpha,
    };
    matte_proj.add_clip_to_track(mv1, blue_clip);

    let shape_id = matte_proj.alloc_id();
    matte_proj.add_clip_to_track(
        mv2,
        Clip::new(
            shape_id,
            "Circle Matte",
            0.0,
            2.0,
            ClipContent::Generator(GeneratorKind::default_shape()),
        ),
    );
    // Hide matte track from final direct draw while still letting it mask mv1?
    // Note: mv2 stays visible if unhidden; test apply_track_matte directly for exact pixel alpha verification
    let mut layer = RgbaFrame::new(32, 32, [30, 80, 240, 255]);
    let mut matte = RgbaFrame::new(32, 32, [0, 0, 0, 0]);
    for y in 10..22 {
        for x in 10..22 {
            matte.set_pixel(x, y, [255, 255, 255, 255]);
        }
    }
    rust_video_editor::compositor::apply_track_matte(&mut layer, &matte, TrackMatteKind::Alpha);
    assert_eq!(layer.get_pixel(16, 16)[3], 255, "Inside matte should remain opaque");
    assert_eq!(layer.get_pixel(2, 2)[3], 0, "Outside matte should become transparent");

    let mut inv_layer = RgbaFrame::new(32, 32, [30, 80, 240, 255]);
    rust_video_editor::compositor::apply_track_matte(
        &mut inv_layer,
        &matte,
        TrackMatteKind::LumaInverted,
    );
    assert_eq!(inv_layer.get_pixel(16, 16)[3], 0, "Inverted luma matte masks bright interior");
    assert_eq!(inv_layer.get_pixel(2, 2)[3], 255, "Inverted luma matte keeps dark exterior");

    let rendered = render_frame(&matte_proj, &cache, &fonts, 0.5, 64, 36);
    assert_eq!(rendered.width, 64);
    let _ = v3;
}

#[test]
fn test_3d_corner_pin_anchor_drop_shadow_and_motion_blur() {
    use rust_video_editor::compositor::solve_homography_3x3;
    use rust_video_editor::model::{ClipDropShadow, CornerPin, GeneratorKind, MotionKeyframe};

    // 1. Homography exactness
    let src = [[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
    let dst = [[10.0, 5.0], [90.0, 15.0], [95.0, 95.0], [5.0, 85.0]];
    let h = solve_homography_3x3(src, dst).expect("solve homography");
    for i in 0..4 {
        let x = src[i][0];
        let y = src[i][1];
        let d = h[6] * x + h[7] * y + h[8];
        let u = (h[0] * x + h[1] * y + h[2]) / d;
        let v = (h[3] * x + h[4] * y + h[5]) / d;
        assert!((u - dst[i][0]).abs() < 1e-3 && (v - dst[i][1]).abs() < 1e-3);
    }

    // 2. 3D Pitch/Yaw + CornerPin + Anchor + DropShadow + Motion Blur full render
    let mut project = Project::default();
    project.background_color = [240, 240, 240, 255];
    let cache = MediaCache::new();
    let fonts = FontRegistry::new();
    let v1 = project.first_track_of_kind(TrackKind::Video).unwrap();

    let cid = project.alloc_id();
    let mut clip = Clip::new(
        cid,
        "3D Card",
        0.0,
        2.0,
        ClipContent::Generator(GeneratorKind::SolidColor {
            color: [40, 120, 240, 255],
        }),
    );
    clip.transform.scale_x = 0.4;
    clip.transform.scale_y = 0.4;
    clip.anchor = [0.25, 0.25];
    clip.corner_pin = CornerPin {
        enabled: true,
        pitch_deg: 20.0,
        yaw_deg: -25.0,
        ..CornerPin::default()
    };
    assert!(clip.corner_pin.is_active());
    clip.drop_shadow = ClipDropShadow {
        enabled: true,
        color: [0, 0, 0, 255],
        offset_x: 0.04,
        offset_y: 0.04,
        blur_px: 4.0,
        opacity: 0.8,
    };
    clip.motion_blur_shutter_deg = 180.0;
    clip.motion_blur_samples = 4;
    clip.keyframes = vec![
        MotionKeyframe {
            time_offset: 0.0,
            transform: Transform {
                x: 0.25,
                y: 0.5,
                scale_x: 0.4,
                scale_y: 0.4,
                rotation_deg: 0.0,
                opacity: 1.0,
            },
            easing: Easing::Linear,
        },
        MotionKeyframe {
            time_offset: 1.0,
            transform: Transform {
                x: 0.75,
                y: 0.5,
                scale_x: 0.4,
                scale_y: 0.4,
                rotation_deg: 0.0,
                opacity: 1.0,
            },
            easing: Easing::Linear,
        },
    ];
    project.add_clip_to_track(v1, clip);

    let frame = render_frame(&project, &cache, &fonts, 0.5, 160, 90);
    // Verify blue card pixels exist near center and darker shadow/background contrast exists
    let center_px = frame.get_pixel(80, 45);
    assert!(center_px[2] > center_px[0], "3D card should render blue pixels near center");
}

#[test]
fn test_gpu_compositor_uniforms_and_shader_sources() {
    use rust_video_editor::gpu_compositor::{
        fragment_shader_source, vertex_shader_source, GpuCompositor, GpuCompositorStatus,
        GpuGradeUniforms,
    };
    use rust_video_editor::model::{
        ChromaKeyFilter, ClipMask, CropRect, MaskShape, VideoEffect, VideoEffectParams,
    };

    assert!(vertex_shader_source().contains("gl_Position"));
    assert!(fragment_shader_source().contains("u_chroma_enabled"));
    assert!(fragment_shader_source().contains("u_ab_split"));

    let gpu = GpuCompositor::new();
    assert!(matches!(gpu.status, GpuCompositorStatus::FallbackCpu { .. }));
    assert!(GpuGradeUniforms::default().is_identity());

    let effects = vec![
        VideoEffect {
            id: 1,
            enabled: true,
            mix: 1.0,
            mix_keyframes: Vec::new(),
            params: VideoEffectParams::BrightnessContrast {
                brightness: 0.15,
                contrast: 1.25,
            },
        },
        VideoEffect {
            id: 2,
            enabled: true,
            mix: 0.5,
            mix_keyframes: Vec::new(),
            params: VideoEffectParams::Grayscale,
        },
    ];
    let mut ck = ChromaKeyFilter::default();
    ck.enabled = true;
    let crop = CropRect {
        left: 0.1,
        right: 0.1,
        top: 0.0,
        bottom: 0.0,
    };
    let mask = ClipMask {
        shape: MaskShape::Ellipse,
        ..ClipMask::default()
    };
    let (u, all_gpu) =
        GpuGradeUniforms::from_effects(&effects, 0.0, Some(&ck), Some(&crop), Some(&mask));
    assert!(all_gpu);
    assert!(!u.is_identity());
    assert!((u.brightness - 0.15).abs() < 1e-4);
    assert!((u.contrast - 1.25).abs() < 1e-4);
    assert!((u.grayscale - 0.5).abs() < 1e-4);
    assert!(u.chroma_enabled);
    assert_eq!(u.mask_mode, 2);
}

#[test]
fn test_media_bin_folders_tags_and_unused_cleanup() {
    let mut project = Project::default();
    let v1 = project.first_track_of_kind(TrackKind::Video).unwrap();

    let a_used = project.alloc_id();
    let a_unused = project.alloc_id();
    for (id, name) in [(a_used, "broll.mp4"), (a_unused, "scratch.mp4")] {
        project.assets.push(MediaAsset {
            id,
            name: name.into(),
            path: PathBuf::from(name),
            kind: MediaKind::Video,
            duration: 5.0,
            width: 1280,
            height: 720,
            fps: 30.0,
            has_audio: false,
            procedural_tag: None,
        });
    }
    let cid = project.alloc_id();
    project.add_clip_to_track(
        v1,
        Clip::new(
            cid,
            "B-Roll",
            0.0,
            5.0,
            ClipContent::Video {
                asset_id: a_used,
                audio: AudioProperties::default(),
            },
        ),
    );

    let bin_id = project.add_media_folder("B-Roll Shots", [100, 180, 255]);
    project.set_asset_folder(a_used, Some(bin_id));
    project.set_asset_color_label(a_used, [85, 165, 245]);
    project.add_asset_tag(a_used, "drone");
    project.add_asset_tag(a_used, "outdoor");
    assert_eq!(project.asset_meta_or_default(a_used).tags.len(), 2);
    project.remove_asset_tag(a_used, "DRONE");
    assert_eq!(project.asset_meta_or_default(a_used).tags, vec!["outdoor"]);

    assert_eq!(project.asset_usage_count(a_used), 1);
    assert_eq!(project.asset_usage_count(a_unused), 0);
    assert_eq!(project.clips_using_asset(a_used), vec![cid]);
    assert_eq!(project.unused_asset_ids(), vec![a_unused]);

    assert_eq!(project.purge_unused_assets(), 1);
    assert_eq!(project.assets.len(), 1);
    assert!(project.delete_media_folder(bin_id));
    assert_eq!(project.asset_meta_or_default(a_used).folder_id, None);
}

#[test]
fn test_spectral_denoise_deesser_and_fft_spectrum() {
    use rust_video_editor::audio::{
        apply_spectral_denoise_inplace, capture_noise_profile, compute_fft_spectrum, fft_radix2,
        mix_audio_range,
    };
    use rust_video_editor::media::AudioBuffer;
    use rust_video_editor::model::AudioEffects;

    // 1. Radix-2 FFT forward + inverse round-trip
    let mut re = [1.0_f32, -0.5, 0.25, 0.75, -0.25, 0.5, -1.0, 0.0];
    let orig = re;
    let mut im = [0.0_f32; 8];
    fft_radix2(&mut re, &mut im, false);
    fft_radix2(&mut re, &mut im, true);
    for i in 0..8 {
        assert!((re[i] - orig[i]).abs() < 1e-4, "FFT round-trip mismatch at {i}");
    }

    // 2. Capture noise profile & verify spectral subtraction lowers noise RMS
    let sr = 48_000u32;
    let n_frames = sr as usize; // 1 second
    let mut noise_pcm = vec![0.0_f32; n_frames * 2];
    let mut seed = 123456789u32;
    for i in 0..n_frames {
        seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
        let n = ((seed >> 16) as f32 / 32768.0 - 1.0) * 0.12;
        noise_pcm[i * 2] = n;
        noise_pcm[i * 2 + 1] = n;
    }
    let noise_buf = AudioBuffer::new(sr, 2, noise_pcm.clone());
    let profile = capture_noise_profile(&noise_buf, 0.0, 0.5);
    assert!(profile.iter().any(|&v| v > 0.01));

    let rms_before: f32 =
        (noise_pcm.iter().map(|s| s * s).sum::<f32>() / noise_pcm.len() as f32).sqrt();
    let mut cleaned = noise_pcm.clone();
    apply_spectral_denoise_inplace(&mut cleaned, 0.9, &profile);
    let rms_after: f32 =
        (cleaned.iter().map(|s| s * s).sum::<f32>() / cleaned.len() as f32).sqrt();
    assert!(
        rms_after < rms_before * 0.5,
        "Spectral denoise should cut noise RMS significantly ({rms_before:.4} -> {rms_after:.4})"
    );

    // 3. Split-band De-Esser attenuates harsh 6.5 kHz sibilance
    let mut project = Project::default();
    let mut cache = MediaCache::new();
    let a1 = project.first_track_of_kind(TrackKind::Audio).unwrap();
    let aid = project.alloc_id();
    let mut sib_samples = vec![0.0_f32; (sr as usize / 2) * 2];
    for i in 0..(sr as usize / 2) {
        let t = i as f32 / sr as f32;
        let v = (std::f32::consts::TAU * 6500.0 * t).sin() * 0.7;
        sib_samples[i * 2] = v;
        sib_samples[i * 2 + 1] = v;
    }
    cache
        .audio
        .insert(aid, std::sync::Arc::new(AudioBuffer::new(sr, 2, sib_samples)));
    project.assets.push(MediaAsset {
        id: aid,
        name: "sib.wav".into(),
        path: PathBuf::from("sib.wav"),
        kind: MediaKind::Audio,
        duration: 0.5,
        width: 0,
        height: 0,
        fps: 0.0,
        has_audio: true,
        procedural_tag: None,
    });
    let cid = project.alloc_id();
    project.add_clip_to_track(
        a1,
        Clip::new(
            cid,
            "Sibilant",
            0.0,
            0.5,
            ClipContent::Audio {
                asset_id: aid,
                audio: AudioProperties::default(),
            },
        ),
    );
    let raw_mix = mix_audio_range(&project, &cache, 0.0, 8192, sr);
    if let Some((_, c)) = project.find_clip_mut(cid) {
        if let ClipContent::Audio { audio, .. } = &mut c.content {
            audio.effects = AudioEffects {
                deesser_amount: 0.95,
                deesser_freq_hz: 6500.0,
                ..AudioEffects::default()
            };
        }
    }
    let deess_mix = mix_audio_range(&project, &cache, 0.0, 8192, sr);
    let raw_rms: f32 = raw_mix.iter().map(|s| s * s).sum::<f32>().sqrt();
    let deess_rms: f32 = deess_mix.iter().map(|s| s * s).sum::<f32>().sqrt();
    assert!(
        deess_rms < raw_rms * 0.75,
        "De-Esser should attenuate 6.5 kHz sibilance ({raw_rms:.3} -> {deess_rms:.3})"
    );

    // 4. Live FFT Spectrum Analyzer produces strong mid-band peak for 1 kHz sine wave
    let mut sine = vec![0.0_f32; 1024 * 2];
    for i in 0..1024 {
        let v = (std::f32::consts::TAU * 1000.0 * (i as f32 / sr as f32)).sin() * 0.8;
        sine[i * 2] = v;
        sine[i * 2 + 1] = v;
    }
    let bars = compute_fft_spectrum(&sine, sr, 24);
    assert_eq!(bars.len(), 24);
    let max_bar = bars.iter().copied().fold(0.0_f32, f32::max);
    assert!(max_bar > 0.7, "1 kHz sine wave should register high bar in FFT spectrum");
}

#[test]
fn test_smart_auto_reframe_vertical_and_square() {
    use rust_video_editor::compositor::{
        analyze_reframe_path, apply_auto_reframe_to_clip, auto_reframe_project_to_aspect,
        ReframeConfig,
    };
    use rust_video_editor::model::ReframeTargetAspect;

    let mut project = Project::default();
    let mut cache = MediaCache::new();

    // 16:9 video with a high-contrast subject positioned on the right side (x ~ 0.78)
    let mut frames = Vec::new();
    for i in 0..10 {
        let mut f = RgbaFrame::new(160, 90, [15, 15, 18, 255]);
        let cx = 122 + (i % 3) as u32;
        for y in 25..65 {
            for x in (cx - 12)..(cx + 12) {
                let c = if (x + y) % 2 == 0 { 250 } else { 20 };
                f.set_pixel(x.min(159), y, [c, c, c, 255]);
            }
        }
        frames.push(std::sync::Arc::new(f));
    }
    let aid = project.alloc_id();
    let asset = cache
        .insert_predecoded_video(aid, "wide.avi".into(), 160, 90, 10.0, 1.0, frames, None)
        .unwrap();
    project.assets.push(asset);

    let v1 = project.first_track_of_kind(TrackKind::Video).unwrap();
    let cid = project.alloc_id();
    project.add_clip_to_track(
        v1,
        Clip::new(
            cid,
            "Wide Shot",
            0.0,
            1.0,
            ClipContent::Video {
                asset_id: aid,
                audio: AudioProperties::default(),
            },
        ),
    );

    let path = analyze_reframe_path(&project, &cache, cid, ReframeConfig::default());
    assert!(!path.is_empty());
    let avg_cx: f32 = path.iter().map(|(_, p)| p[0]).sum::<f32>() / path.len() as f32;
    assert!(avg_cx > 0.65, "Expected subject centroid on right side, got {avg_cx:.3}");

    let kfs = apply_auto_reframe_to_clip(
        &mut project,
        &cache,
        cid,
        ReframeConfig {
            target_aspect: ReframeTargetAspect::Portrait9x16,
            ..ReframeConfig::default()
        },
    );
    assert!(kfs >= 2);
    let (_, c) = project.find_clip(cid).unwrap();
    assert!(c.transform.scale_x > 2.5, "9:16 cover scale for 16:9 should be > 2.5");
    assert!(c.transform.x < 0.5, "Pan X should shift left to center right-side subject");

    let count = auto_reframe_project_to_aspect(&mut project, &cache, ReframeTargetAspect::Square1x1);
    assert_eq!(count, 1);
    assert_eq!((project.width, project.height), (1080, 1080));
}

#[test]
fn test_edl_fcpxml_interchange_and_chapter_markers() {
    use rust_video_editor::interchange::{
        export_chapters_youtube, export_edl, export_fcpxml, export_ffmpeg_chapters_metadata,
        import_edl, import_fcpxml,
    };

    let mut project = Project::default();
    project.name = "Documentary Cut".into();
    project.fps = 30.0;
    let aid = project.alloc_id();
    project.assets.push(MediaAsset {
        id: aid,
        name: "scene_01.mp4".into(),
        path: PathBuf::from("/media/scene_01.mp4"),
        kind: MediaKind::Video,
        duration: 15.0,
        width: 1920,
        height: 1080,
        fps: 30.0,
        has_audio: true,
        procedural_tag: None,
    });

    let v1 = project.first_track_of_kind(TrackKind::Video).unwrap();
    let c1 = project.alloc_id();
    let mut clip1 = Clip::new(
        c1,
        "Opening Shot",
        0.0,
        4.0,
        ClipContent::Video {
            asset_id: aid,
            audio: AudioProperties::default(),
        },
    );
    clip1.source_in = 1.0;
    project.add_clip_to_track(v1, clip1);

    let c2 = project.alloc_id();
    let mut clip2 = Clip::new(
        c2,
        "Interview Close-Up",
        4.0,
        5.0,
        ClipContent::Video {
            asset_id: aid,
            audio: AudioProperties::default(),
        },
    );
    clip2.source_in = 6.0;
    clip2.transition_in = ClipTransition {
        kind: TransitionKind::CrossDissolve,
        duration: 0.5,
        easing: Easing::EaseInOut,
    };
    project.add_clip_to_track(v1, clip2);

    project.add_marker(0.0, "Intro", None);
    project.add_marker(4.0, "Main Interview", None);
    project.add_marker(75.0, "Conclusion", None);

    // 1. CMX 3600 EDL round-trip
    let edl = export_edl(&project);
    assert!(edl.contains("TITLE: Documentary Cut"));
    assert!(edl.contains("* FROM CLIP NAME: Opening Shot"));
    assert!(edl.contains("D    015"));
    let from_edl = import_edl(&edl, 30.0).expect("import EDL");
    assert_eq!(from_edl.name, "Documentary Cut");
    assert_eq!(from_edl.markers.len(), 3);
    let edl_vclips: usize = from_edl.tracks.iter().map(|t| t.clips.len()).sum();
    assert_eq!(edl_vclips, 2);

    // 2. FCPXML 1.9 round-trip
    let xml = export_fcpxml(&project);
    assert!(xml.contains("<fcpxml version=\"1.9\">"));
    assert!(xml.contains("<asset-clip"));
    assert!(xml.contains("<marker"));
    let from_xml = import_fcpxml(&xml).expect("import FCPXML");
    assert_eq!(from_xml.name, "Documentary Cut");
    assert_eq!(from_xml.markers.len(), 3);
    let xml_clips: usize = from_xml.tracks.iter().map(|t| t.clips.len()).sum();
    assert_eq!(xml_clips, 2);

    // 3. YouTube & FFmpeg Chapter Markers
    let yt = export_chapters_youtube(&project);
    assert!(yt.contains("00:00 Intro"));
    assert!(yt.contains("00:04 Main Interview"));
    assert!(yt.contains("01:15 Conclusion"));

    let ffmeta = export_ffmpeg_chapters_metadata(&project);
    assert!(ffmeta.starts_with(";FFMETADATA1"));
    assert!(ffmeta.contains("[CHAPTER]"));
    assert!(ffmeta.contains("title=Main Interview"));
}

#[test]
fn test_side_panels_do_not_expand_indefinitely() {
    use rust_video_editor::ui::{
        inspector, media_bin, theme, CanvasMode, EditorApp, InspectorTab, MediaBinTab,
    };

    let mut failures = Vec::new();

    let mut run_media_bin_case = |label: &str, setup: &dyn Fn(&mut EditorApp)| {
        let ctx = egui::Context::default();
        theme::apply_studio_theme(&ctx);
        let mut app = EditorApp::new(true);
        setup(&mut app);

        let mut widths = Vec::new();
        for i in 0..20 {
            let mut raw = egui::RawInput::default();
            raw.screen_rect = Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(1400.0, 900.0),
            ));
            raw.events.push(egui::Event::PointerMoved(egui::pos2(
                80.0 + (i % 5) as f32,
                120.0 + (i % 5) as f32,
            )));
            let mut panel_w = 0.0_f32;
            let _ = ctx.run(raw, |ctx| {
                let resp = egui::SidePanel::left("media_bin_panel")
                    .resizable(true)
                    .default_width(245.0)
                    .min_width(190.0)
                    .show(ctx, |ui| {
                        media_bin::show_media_bin(&mut app, ui);
                    });
                panel_w = resp.response.rect.width();
                egui::CentralPanel::default().show(ctx, |_ui| {});
            });
            widths.push(panel_w);
        }
        let w5 = widths[5];
        let w19 = widths[19];
        if (w19 - w5).abs() >= 0.5 || w19 > 265.0 {
            failures.push(format!(
                "Media bin ({label}) expanded: w[0]={} w[5]={} w[19]={}",
                widths[0], w5, w19
            ));
        }
    };

    run_media_bin_case("Media tab default", &|app| {
        app.media_bin_tab = MediaBinTab::Media;
    });
    run_media_bin_case("Media tab long inputs", &|app| {
        app.media_bin_tab = MediaBinTab::Media;
        app.manual_import_path = "/very/long/path/to/some/nested/directory/with/a/super_long_video_filename_1080p_60fps.mp4".into();
        app.media_search_query = "a very long search query string with #multiple #tags".into();
    });
    run_media_bin_case("Media tab grid + draw", &|app| {
        app.media_bin_tab = MediaBinTab::Media;
        app.media_bin_grid_view = true;
        app.canvas_mode = CanvasMode::DrawOverlay;
    });
    run_media_bin_case("Create tab", &|app| {
        app.media_bin_tab = MediaBinTab::Create;
    });
    run_media_bin_case("Effects tab empty query", &|app| {
        app.media_bin_tab = MediaBinTab::Effects;
    });
    run_media_bin_case("Effects tab with query", &|app| {
        app.media_bin_tab = MediaBinTab::Effects;
        app.effect_search_query = "blur".into();
    });
    run_media_bin_case("Transitions tab", &|app| {
        app.media_bin_tab = MediaBinTab::Transitions;
    });

    // Also verify Right Inspector panel across all tabs and clip types in demo project
    let mut run_inspector_case = |label: &str, setup: &dyn Fn(&mut EditorApp)| {
        let ctx = egui::Context::default();
        theme::apply_studio_theme(&ctx);
        let mut app = EditorApp::new(true);
        setup(&mut app);

        let mut widths = Vec::new();
        for i in 0..20 {
            let mut raw = egui::RawInput::default();
            raw.screen_rect = Some(egui::Rect::from_min_size(
                egui::pos2(0.0, 0.0),
                egui::vec2(1400.0, 900.0),
            ));
            raw.events.push(egui::Event::PointerMoved(egui::pos2(
                1300.0 + (i % 5) as f32,
                120.0 + (i % 5) as f32,
            )));
            let mut panel_w = 0.0_f32;
            let _ = ctx.run(raw, |ctx| {
                let resp = egui::SidePanel::right("inspector_panel")
                    .resizable(true)
                    .default_width(295.0)
                    .min_width(230.0)
                    .show(ctx, |ui| {
                        inspector::show_inspector(&mut app, ui);
                    });
                panel_w = resp.response.rect.width();
                egui::CentralPanel::default().show(ctx, |_ui| {});
            });
            widths.push(panel_w);
        }
        let w5 = widths[5];
        let w19 = widths[19];
        if (w19 - w5).abs() >= 0.5 || w19 > 320.0 {
            failures.push(format!(
                "Inspector ({label}) expanded: w[0]={} w[5]={} w[19]={}",
                widths[0], w5, w19
            ));
        }
    };

    for tab in [
        InspectorTab::Basic,
        InspectorTab::Effects,
        InspectorTab::Motion,
        InspectorTab::Audio,
    ] {
        run_inspector_case(&format!("Default clip {tab:?}"), &|app| {
            app.inspector_tab = tab;
        });
    }
    run_inspector_case("Video clip Basic (with ... menu)", &|app| {
        let v_track = app
            .project
            .tracks
            .iter()
            .find(|t| t.kind == TrackKind::Video)
            .map(|t| t.id)
            .unwrap();
        let aid = app.project.alloc_id();
        let cid = app.project.alloc_id();
        app.project.add_clip_to_track(
            v_track,
            Clip::new(
                cid,
                "Long Video Clip Name That Should Not Expand Panel",
                0.0,
                5.0,
                ClipContent::Video {
                    asset_id: aid,
                    audio: AudioProperties::default(),
                },
            ),
        );
        app.selected_clip = Some(cid);
        app.inspector_tab = InspectorTab::Basic;
    });
    run_inspector_case("Text clip Basic", &|app| {
        let txt_id = app
            .project
            .tracks
            .iter()
            .flat_map(|t| t.clips.iter())
            .find(|c| matches!(c.content, ClipContent::Text(_)))
            .map(|c| c.id);
        app.selected_clip = txt_id;
        app.inspector_tab = InspectorTab::Basic;
    });
    run_inspector_case("Drawing clip Basic", &|app| {
        app.add_drawing_overlay();
        app.inspector_tab = InspectorTab::Basic;
    });
    run_inspector_case("No clip selected", &|app| {
        app.selected_clip = None;
    });

    assert!(
        failures.is_empty(),
        "Panel expansion regressions:\n{}",
        failures.join("\n")
    );
}
