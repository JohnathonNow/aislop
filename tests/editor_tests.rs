use rust_video_editor::audio::mix_audio_range;
use rust_video_editor::compositor::{render_frame, FontRegistry};
use rust_video_editor::export::{export_project_sync, ExportProgress};
use rust_video_editor::media::{decode_mjpeg_avi, MediaCache};
use rust_video_editor::model::{
    Clip, ClipContent, DrawingProperties, DrawingStroke, DrawingTool, Easing, ExportFormat,
    ExportSettings, MotionKeyframe, Project, ResolutionPreset, TextProperties, Transform,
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
