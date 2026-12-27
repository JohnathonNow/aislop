pub mod inspector;
pub mod media_bin;
pub mod preview;
pub mod timeline;

use crate::audio::{mix_audio_range, LiveAudioPlayer};
use crate::compositor::{render_frame, FontRegistry};
use crate::export::{export_project_sync, ExportProgress};
use crate::media::MediaCache;
use crate::model::{
    AssetId, AudioProperties, Clip, ClipContent, ClipId, DrawingProperties, DrawingStroke,
    DrawingTool, Easing, ExportFormat, ExportSettings, MediaKind, MotionKeyframe, Project,
    ResolutionPreset, TextProperties, TrackKind, Transform, UndoHistory,
};
use eframe::egui;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanvasMode {
    SelectAndMove,
    DrawOverlay,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PreviewQuality {
    Fast360p,
    Balanced540p,
    Crisp720p,
}

impl PreviewQuality {
    pub fn max_height(self) -> u32 {
        match self {
            Self::Fast360p => 360,
            Self::Balanced540p => 540,
            Self::Crisp720p => 720,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Fast360p => "Preview: Fast (360p)",
            Self::Balanced540p => "Preview: Balanced (540p)",
            Self::Crisp720p => "Preview: Crisp (720p)",
        }
    }
}

pub struct MouseTrackRecorder {
    pub active: bool,
    pub target_clip_id: Option<ClipId>,
    pub use_countdown: bool,
    pub countdown_remaining: f64,
    pub record_speed: f64,
    pub smoothing_passes: usize,
    pub simplify_after: bool,
    pub simplify_epsilon: f32,
    pub clear_existing_on_start: bool,
    pub track_outside_canvas: bool,
    pub last_sample_local_t: f64,
    pub recorded_samples: usize,
}

impl Default for MouseTrackRecorder {
    fn default() -> Self {
        Self {
            active: false,
            target_clip_id: None,
            use_countdown: false,
            countdown_remaining: 0.0,
            record_speed: 1.0,
            smoothing_passes: 2,
            simplify_after: false,
            simplify_epsilon: 0.008,
            clear_existing_on_start: true,
            track_outside_canvas: true,
            last_sample_local_t: -1.0,
            recorded_samples: 0,
        }
    }
}

pub struct DrawingToolState {
    pub tool: DrawingTool,
    pub color: [u8; 4],
    pub width_rel: f32,
    pub active_stroke: Option<DrawingStroke>,
}

impl Default for DrawingToolState {
    fn default() -> Self {
        Self {
            tool: DrawingTool::Freehand,
            color: [255, 70, 90, 255],
            width_rel: 0.010,
            active_stroke: None,
        }
    }
}

pub struct EditorApp {
    pub project: Project,
    pub media_cache: Arc<MediaCache>,
    pub fonts: Arc<FontRegistry>,
    pub audio_player: LiveAudioPlayer,
    pub undo: UndoHistory,

    pub playhead: f64,
    pub is_playing: bool,
    pub loop_playback: bool,
    pub master_volume: f32,
    pub last_frame_instant: Instant,

    pub selected_clip: Option<ClipId>,
    pub canvas_mode: CanvasMode,
    pub auto_keyframe_on_drag: bool,
    pub default_easing: Easing,
    pub uniform_scale_lock: bool,
    pub preview_quality: PreviewQuality,
    pub show_motion_path: bool,

    pub mouse_recorder: MouseTrackRecorder,
    pub drawing: DrawingToolState,

    pub timeline_zoom: f32, // pixels per second
    pub snap_enabled: bool,
    pub timeline_drag: timeline::TimelineDragState,

    pub preview_texture: Option<egui::TextureHandle>,
    pub dirty_preview: bool,
    pub last_rendered_time: f64,
    pub last_preview_dims: (u32, u32),

    pub project_file_path: Option<PathBuf>,
    pub manual_import_path: String,
    pub status_toast: String,

    pub show_export_dialog: bool,
    pub export_settings: ExportSettings,
    pub active_export: Option<Arc<ExportProgress>>,
}

impl EditorApp {
    pub fn new(load_demo: bool) -> Self {
        let mut cache = MediaCache::new();
        let fonts = Arc::new(FontRegistry::new());
        let default_export_format = if cache.has_ffmpeg() {
            ExportFormat::Mp4H264
        } else {
            ExportFormat::AviMjpeg
        };
        let default_ext = default_export_format.extension();

        let (project, initial_selected) = if load_demo {
            build_demo_project(&mut cache)
        } else {
            (Project::default(), None)
        };

        let audio_player = LiveAudioPlayer::new();
        let status_toast = format!(
            "Ready | Audio: {} | FFmpeg: {}",
            audio_player.backend_name,
            if cache.has_ffmpeg() {
                "Detected (MP4/WebM/MOV enabled)"
            } else {
                "Not in PATH (built-in AVI/GIF/PNG/WAV active)"
            }
        );

        Self {
            project,
            media_cache: Arc::new(cache),
            fonts,
            audio_player,
            undo: UndoHistory::new(40),
            playhead: 0.0,
            is_playing: false,
            loop_playback: true,
            master_volume: 0.85,
            last_frame_instant: Instant::now(),
            selected_clip: initial_selected,
            canvas_mode: CanvasMode::SelectAndMove,
            auto_keyframe_on_drag: true,
            default_easing: Easing::EaseInOut,
            uniform_scale_lock: true,
            preview_quality: PreviewQuality::Balanced540p,
            show_motion_path: true,
            mouse_recorder: MouseTrackRecorder::default(),
            drawing: DrawingToolState::default(),
            timeline_zoom: 95.0,
            snap_enabled: true,
            timeline_drag: timeline::TimelineDragState::default(),
            preview_texture: None,
            dirty_preview: true,
            last_rendered_time: -1.0,
            last_preview_dims: (0, 0),
            project_file_path: None,
            manual_import_path: String::new(),
            status_toast,
            show_export_dialog: false,
            export_settings: ExportSettings {
                format: default_export_format,
                output_path: PathBuf::from(format!("exported_video.{default_ext}")),
                ..ExportSettings::default()
            },
            active_export: None,
        }
    }

    pub fn push_undo(&mut self) {
        self.undo.push(self.project.clone());
    }

    pub fn mark_dirty(&mut self) {
        self.dirty_preview = true;
    }

    pub fn cache_mut(&mut self) -> &mut MediaCache {
        Arc::make_mut(&mut self.media_cache)
    }

    pub fn start_playback(&mut self) {
        let total = self.project.total_duration().max(0.1);
        if self.playhead >= total - 0.02 {
            self.playhead = 0.0;
        }
        self.is_playing = true;
        self.last_frame_instant = Instant::now();
        self.start_audio_from_playhead();
    }

    pub fn stop_playback(&mut self) {
        self.is_playing = false;
        self.audio_player.stop();
    }

    pub fn toggle_playback(&mut self) {
        if self.mouse_recorder.active {
            self.stop_mouse_tracking();
            return;
        }
        if self.is_playing {
            self.stop_playback();
        } else {
            self.start_playback();
        }
    }

    pub fn seek(&mut self, new_time: f64) {
        let max_t = self.project.total_duration().max(10.0);
        self.playhead = new_time.clamp(0.0, max_t);
        self.dirty_preview = true;
        if self.is_playing {
            self.start_audio_from_playhead();
        }
    }

    fn start_audio_from_playhead(&mut self) {
        let total = self.project.total_duration();
        let remaining = (total - self.playhead).max(0.0);
        if remaining <= 0.02 {
            self.audio_player.stop();
            return;
        }
        let sr = self.project.sample_rate;
        let frames = (remaining * sr as f64).ceil() as usize;
        let pcm = mix_audio_range(&self.project, &self.media_cache, self.playhead, frames, sr);
        self.audio_player.play_pcm(pcm, sr, self.master_volume);
    }

    /// Starts real-time mouse-tracking recording for `clip_id`.
    pub fn start_mouse_tracking(&mut self, clip_id: ClipId) {
        let Some((_, clip)) = self.project.find_clip(clip_id) else {
            self.status_toast = "Select an image, video, or text clip first to track mouse.".into();
            return;
        };
        if !clip.is_visual() {
            self.status_toast = "Mouse tracking only applies to visual clips (images, video, text).".into();
            return;
        }
        let clip_start = clip.start_time;
        let clip_end = clip.end_time();
        self.push_undo();

        if self.mouse_recorder.clear_existing_on_start {
            if let Some((_, c)) = self.project.find_clip_mut(clip_id) {
                c.keyframes.clear();
                c.mouse_track_armed = true;
            }
        }

        // If playhead is outside the clip, jump to clip start
        if self.playhead < clip_start || self.playhead >= clip_end - 0.05 {
            self.playhead = clip_start;
        }

        self.canvas_mode = CanvasMode::SelectAndMove;
        self.mouse_recorder.active = true;
        self.mouse_recorder.target_clip_id = Some(clip_id);
        self.mouse_recorder.last_sample_local_t = -1.0;
        self.mouse_recorder.recorded_samples = 0;
        self.mouse_recorder.countdown_remaining = if self.mouse_recorder.use_countdown {
            3.0
        } else {
            0.0
        };
        self.last_frame_instant = Instant::now();
        self.is_playing = !self.mouse_recorder.use_countdown;
        if self.is_playing && (self.mouse_recorder.record_speed - 1.0).abs() < 0.01 {
            self.start_audio_from_playhead();
        } else {
            self.audio_player.stop();
        }
        self.status_toast = "Recording mouse path... Move cursor over preview canvas. Press Space or Stop to finish.".into();
    }

    pub fn stop_mouse_tracking(&mut self) {
        if !self.mouse_recorder.active {
            return;
        }
        self.mouse_recorder.active = false;
        self.is_playing = false;
        self.audio_player.stop();

        let count = self.mouse_recorder.recorded_samples;
        if let Some(cid) = self.mouse_recorder.target_clip_id {
            let passes = self.mouse_recorder.smoothing_passes;
            let simplify = self.mouse_recorder.simplify_after;
            let eps = self.mouse_recorder.simplify_epsilon;
            if let Some((_, clip)) = self.project.find_clip_mut(cid) {
                if passes > 0 {
                    clip.smooth_keyframes(passes);
                }
                if simplify {
                    clip.simplify_keyframes(eps);
                }
                let final_kfs = clip.keyframes.len();
                self.status_toast = format!(
                    "Mouse tracking stopped: recorded {count} samples ({final_kfs} keyframes saved)."
                );
            }
        }
        self.dirty_preview = true;
    }

    pub fn import_media_path(&mut self, path: PathBuf) {
        let id = self.project.alloc_id();
        let result = {
            let cache = self.cache_mut();
            cache.import_file(id, &path)
        };
        match result {
            Ok(asset) => {
                let name = asset.name.clone();
                self.project.assets.push(asset);
                self.add_asset_to_timeline(id, self.playhead);
                self.status_toast = format!("Imported '{name}' and added to timeline.");
            }
            Err(e) => {
                self.status_toast = format!("Import error: {e}");
            }
        }
    }

    pub fn add_asset_to_timeline(&mut self, asset_id: AssetId, start_time: f64) {
        let Some(asset) = self.project.get_asset(asset_id).cloned() else {
            return;
        };
        self.push_undo();
        let clip_id = self.project.alloc_id();
        let (content, transform) = match asset.kind {
            MediaKind::Video => (
                ClipContent::Video {
                    asset_id,
                    audio: AudioProperties::default(),
                },
                Transform::default(),
            ),
            MediaKind::Image => (
                ClipContent::Image { asset_id },
                Transform::for_image_overlay(),
            ),
            MediaKind::Audio => (
                ClipContent::Audio {
                    asset_id,
                    audio: AudioProperties::default(),
                },
                Transform::default(),
            ),
            MediaKind::ProceduralDemo => match asset.procedural_tag.as_deref() {
                Some("demo_audio") => (
                    ClipContent::Audio {
                        asset_id,
                        audio: AudioProperties::default(),
                    },
                    Transform::default(),
                ),
                Some("sticker_star") | Some("sticker_cursor") => (
                    ClipContent::Image { asset_id },
                    Transform::for_image_overlay(),
                ),
                _ => (
                    ClipContent::Video {
                        asset_id,
                        audio: AudioProperties::default(),
                    },
                    Transform::default(),
                ),
            },
        };

        let target_track = self
            .project
            .preferred_video_track_for(&content)
            .unwrap_or_else(|| {
                let kind = if matches!(content, ClipContent::Audio { .. }) {
                    TrackKind::Audio
                } else {
                    TrackKind::Video
                };
                self.project.add_track("Track", kind)
            });

        let clip = Clip {
            id: clip_id,
            name: asset.name,
            start_time: start_time.max(0.0),
            duration: asset.duration.max(0.5),
            source_in: 0.0,
            transform,
            keyframes: Vec::new(),
            mouse_track_armed: matches!(content, ClipContent::Image { .. }),
            content,
        };
        self.project.add_clip_to_track(target_track, clip);
        self.selected_clip = Some(clip_id);
        self.dirty_preview = true;
    }

    pub fn add_text_layer(&mut self) {
        self.push_undo();
        let id = self.project.alloc_id();
        let content = ClipContent::Text(TextProperties::default());
        let track_id = self
            .project
            .preferred_video_track_for(&content)
            .unwrap_or_else(|| self.project.add_track("Video Overlay", TrackKind::Video));
        let clip = Clip {
            id,
            name: "Text Layer".to_string(),
            start_time: self.playhead,
            duration: 4.0,
            source_in: 0.0,
            transform: Transform {
                x: 0.5,
                y: 0.18,
                ..Transform::default()
            },
            keyframes: Vec::new(),
            mouse_track_armed: false,
            content,
        };
        self.project.add_clip_to_track(track_id, clip);
        self.selected_clip = Some(id);
        self.dirty_preview = true;
        self.status_toast = "Added new Text Layer.".into();
    }

    pub fn add_drawing_overlay(&mut self) -> ClipId {
        self.push_undo();
        let id = self.project.alloc_id();
        let content = ClipContent::Drawing(DrawingProperties::default());
        let track_id = self
            .project
            .preferred_video_track_for(&content)
            .unwrap_or_else(|| self.project.add_track("Drawing Overlay", TrackKind::Video));
        let clip = Clip {
            id,
            name: "Drawing Overlay".to_string(),
            start_time: self.playhead,
            duration: 5.0,
            source_in: 0.0,
            transform: Transform::default(),
            keyframes: Vec::new(),
            mouse_track_armed: false,
            content,
        };
        self.project.add_clip_to_track(track_id, clip);
        self.selected_clip = Some(id);
        self.canvas_mode = CanvasMode::DrawOverlay;
        self.dirty_preview = true;
        self.status_toast = "Added Drawing Overlay — draw directly on the preview canvas!".into();
        id
    }

    pub fn add_sample_sticker(&mut self) {
        self.push_undo();
        let asset_id = self.project.alloc_id();
        let badge = crate::media::generate_sticker_badge(240, 240);
        self.cache_mut().images.insert(asset_id, Arc::new(badge));
        let asset = crate::model::MediaAsset {
            id: asset_id,
            name: "Target Badge Sticker".to_string(),
            path: PathBuf::from("<procedural:sticker_cursor>"),
            kind: MediaKind::ProceduralDemo,
            duration: 6.0,
            width: 240,
            height: 240,
            fps: 30.0,
            has_audio: false,
            procedural_tag: Some("sticker_cursor".to_string()),
        };
        self.project.assets.push(asset);
        self.add_asset_to_timeline(asset_id, self.playhead);
        self.status_toast = "Added Target Badge Sticker (try Record Mouse Tracking!).".into();
    }

    fn start_export(&mut self) {
        let duration = self.project.total_duration().max(0.5);
        let total_frames = ((duration * self.export_settings.fps).ceil() as u64).max(1);
        let progress = ExportProgress::new(total_frames, self.export_settings.output_path.clone());
        let project_clone = self.project.clone();
        let cache_clone = self.media_cache.clone();
        let fonts_clone = self.fonts.clone();
        let settings_clone = self.export_settings.clone();
        let progress_clone = progress.clone();

        std::thread::spawn(move || {
            let _ = export_project_sync(
                &project_clone,
                &cache_clone,
                &fonts_clone,
                &settings_clone,
                &progress_clone,
            );
        });
        self.active_export = Some(progress);
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() {
            return;
        }
        ctx.input(|i| {
            if i.key_pressed(egui::Key::Space) {
                self.toggle_playback();
            }
            if i.key_pressed(egui::Key::Escape) && self.mouse_recorder.active {
                self.stop_mouse_tracking();
            }
            if i.key_pressed(egui::Key::ArrowLeft) {
                let dt = 1.0 / self.project.fps.max(1.0);
                self.seek(self.playhead - dt);
            }
            if i.key_pressed(egui::Key::ArrowRight) {
                let dt = 1.0 / self.project.fps.max(1.0);
                self.seek(self.playhead + dt);
            }
            if i.key_pressed(egui::Key::Home) {
                self.seek(0.0);
            }
            if i.key_pressed(egui::Key::End) {
                self.seek(self.project.total_duration());
            }
            if i.key_pressed(egui::Key::Delete) || i.key_pressed(egui::Key::Backspace) {
                if let Some(cid) = self.selected_clip {
                    self.push_undo();
                    self.project.delete_clip(cid);
                    self.selected_clip = None;
                    self.dirty_preview = true;
                }
            }
            if i.key_pressed(egui::Key::S) && !i.modifiers.command {
                if let Some(cid) = self.selected_clip {
                    self.push_undo();
                    if let Some(new_id) = self.project.split_clip(cid, self.playhead) {
                        self.selected_clip = Some(new_id);
                        self.dirty_preview = true;
                        self.status_toast = "Split clip at playhead.".into();
                    }
                }
            }
            if i.key_pressed(egui::Key::R) && !i.modifiers.command {
                if self.mouse_recorder.active {
                    self.stop_mouse_tracking();
                } else if let Some(cid) = self.selected_clip {
                    self.start_mouse_tracking(cid);
                }
            }
            if i.modifiers.command && i.key_pressed(egui::Key::Z) {
                if let Some(prev) = self.undo.undo(self.project.clone()) {
                    self.project = prev;
                    self.dirty_preview = true;
                    self.status_toast = "Undo.".into();
                }
            }
            if i.modifiers.command && i.key_pressed(egui::Key::Y) {
                if let Some(next) = self.undo.redo(self.project.clone()) {
                    self.project = next;
                    self.dirty_preview = true;
                    self.status_toast = "Redo.".into();
                }
            }
            if i.modifiers.command && i.key_pressed(egui::Key::E) {
                self.show_export_dialog = true;
            }
        });
    }

    fn update_playback_clock(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        let dt = (now - self.last_frame_instant).as_secs_f64().min(0.1);
        self.last_frame_instant = now;

        if self.mouse_recorder.active && self.mouse_recorder.countdown_remaining > 0.0 {
            self.mouse_recorder.countdown_remaining -= dt;
            if self.mouse_recorder.countdown_remaining <= 0.0 {
                self.mouse_recorder.countdown_remaining = 0.0;
                self.is_playing = true;
                if (self.mouse_recorder.record_speed - 1.0).abs() < 0.01 {
                    self.start_audio_from_playhead();
                }
            }
            ctx.request_repaint();
            return;
        }

        if self.is_playing {
            let speed = if self.mouse_recorder.active {
                self.mouse_recorder.record_speed
            } else {
                1.0
            };
            self.playhead += dt * speed;
            self.dirty_preview = true;

            // Stop automatically at end of tracked clip during mouse recording
            if self.mouse_recorder.active {
                if let Some(cid) = self.mouse_recorder.target_clip_id {
                    if let Some((_, clip)) = self.project.find_clip(cid) {
                        if self.playhead >= clip.end_time() {
                            self.playhead = clip.end_time();
                            self.stop_mouse_tracking();
                        }
                    }
                }
            } else {
                let total = self.project.total_duration().max(0.1);
                if self.playhead >= total {
                    if self.loop_playback {
                        self.playhead = 0.0;
                        self.start_audio_from_playhead();
                    } else {
                        self.playhead = total;
                        self.stop_playback();
                    }
                }
            }
            ctx.request_repaint();
        }
    }

    fn refresh_preview_texture(&mut self, ctx: &egui::Context) {
        let aspect = (self.project.width.max(1) as f32) / (self.project.height.max(1) as f32);
        let max_h = self.preview_quality.max_height();
        let out_h = max_h.min(self.project.height.max(64));
        let out_w = ((out_h as f32 * aspect).round() as u32).clamp(64, 1920);
        let out_w = out_w - (out_w % 2);
        let out_h = out_h - (out_h % 2);

        let needs_render = self.dirty_preview
            || (self.playhead - self.last_rendered_time).abs() > 1e-4
            || self.last_preview_dims != (out_w, out_h)
            || self.preview_texture.is_none();

        if !needs_render {
            return;
        }

        let frame = render_frame(
            &self.project,
            &self.media_cache,
            &self.fonts,
            self.playhead,
            out_w,
            out_h,
        );
        let color_image = egui::ColorImage::from_rgba_unmultiplied(
            [frame.width as usize, frame.height as usize],
            &frame.data,
        );
        match &mut self.preview_texture {
            Some(tex) => tex.set(color_image, egui::TextureOptions::LINEAR),
            None => {
                self.preview_texture = Some(ctx.load_texture(
                    "video_preview",
                    color_image,
                    egui::TextureOptions::LINEAR,
                ));
            }
        }
        self.dirty_preview = false;
        self.last_rendered_time = self.playhead;
        self.last_preview_dims = (out_w, out_h);
    }

    fn show_top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top_toolbar")
            .exact_height(40.0)
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(
                        egui::RichText::new("Rust Video Editor")
                            .strong()
                            .size(15.0)
                            .color(egui::Color32::from_rgb(130, 200, 255)),
                    );
                    ui.separator();

                    if ui.button("New").on_hover_text("Create a blank project").clicked() {
                        self.stop_playback();
                        self.push_undo();
                        self.project = Project::default();
                        self.selected_clip = None;
                        self.playhead = 0.0;
                        self.dirty_preview = true;
                        self.status_toast = "Created new blank project.".into();
                    }

                    if ui.button("Demo").on_hover_text("Load interactive demo project").clicked() {
                        self.stop_playback();
                        let mut cache = MediaCache::new();
                        let (proj, sel) = build_demo_project(&mut cache);
                        self.project = proj;
                        self.media_cache = Arc::new(cache);
                        self.selected_clip = sel;
                        self.playhead = 0.0;
                        self.dirty_preview = true;
                        self.status_toast = "Loaded interactive demo project.".into();
                    }

                    if ui.button("Open").on_hover_text("Open .rve.json project").clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("Video Editor Project", &["json", "rve"])
                            .pick_file()
                        {
                            match Project::load_from_file(&path) {
                                Ok(proj) => {
                                    self.stop_playback();
                                    let mut cache = MediaCache::new();
                                    for a in &proj.assets {
                                        let _ = cache.load_asset_into_cache(a);
                                    }
                                    self.project = proj;
                                    self.media_cache = Arc::new(cache);
                                    self.project_file_path = Some(path.clone());
                                    self.selected_clip = None;
                                    self.playhead = 0.0;
                                    self.dirty_preview = true;
                                    self.status_toast = format!("Opened {}", path.display());
                                }
                                Err(e) => self.status_toast = format!("Open failed: {e}"),
                            }
                        }
                    }

                    if ui.button("Save").on_hover_text("Save .rve.json project").clicked() {
                        let target = self.project_file_path.clone().or_else(|| {
                            rfd::FileDialog::new()
                                .set_file_name("project.rve.json")
                                .add_filter("Video Editor Project", &["json"])
                                .save_file()
                        });
                        if let Some(path) = target {
                            match self.project.save_to_file(&path) {
                                Ok(()) => {
                                    self.project_file_path = Some(path.clone());
                                    self.status_toast = format!("Saved {}", path.display());
                                }
                                Err(e) => self.status_toast = format!("Save failed: {e}"),
                            }
                        }
                    }

                    ui.separator();

                    if ui
                        .add_enabled(self.undo.can_undo(), egui::Button::new("Undo"))
                        .clicked()
                    {
                        if let Some(prev) = self.undo.undo(self.project.clone()) {
                            self.project = prev;
                            self.dirty_preview = true;
                        }
                    }
                    if ui
                        .add_enabled(self.undo.can_redo(), egui::Button::new("Redo"))
                        .clicked()
                    {
                        if let Some(next) = self.undo.redo(self.project.clone()) {
                            self.project = next;
                            self.dirty_preview = true;
                        }
                    }

                    ui.separator();

                    // Project canvas aspect / resolution selector
                    ui.label("Canvas:");
                    egui::ComboBox::from_id_salt("project_res_combo")
                        .selected_text(format!("{}x{}", self.project.width, self.project.height))
                        .width(110.0)
                        .show_ui(ui, |ui| {
                            for &preset in ResolutionPreset::ALL {
                                if let Some((w, h)) = preset.dimensions() {
                                    let selected =
                                        self.project.width == w && self.project.height == h;
                                    if ui.selectable_label(selected, preset.label()).clicked() {
                                        self.project.width = w;
                                        self.project.height = h;
                                        self.export_settings.preset = preset;
                                        self.export_settings.width = w;
                                        self.export_settings.height = h;
                                        self.dirty_preview = true;
                                    }
                                }
                            }
                        });

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let export_btn = egui::Button::new(
                            egui::RichText::new("  Export Video  ")
                                .strong()
                                .color(egui::Color32::WHITE),
                        )
                        .fill(egui::Color32::from_rgb(38, 128, 224));
                        if ui.add(export_btn).clicked() {
                            self.show_export_dialog = true;
                        }

                        ui.label(
                            egui::RichText::new(&self.status_toast)
                                .small()
                                .color(egui::Color32::from_gray(175)),
                        );
                    });
                });
            });
    }

    fn show_export_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_export_dialog {
            return;
        }
        let mut open = self.show_export_dialog;
        egui::Window::new("Export Video")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .min_width(470.0)
            .show(ctx, |ui| {
                let is_running = self
                    .active_export
                    .as_ref()
                    .map(|p| !p.is_finished())
                    .unwrap_or(false);

                ui.add_enabled_ui(!is_running, |ui| {
                    ui.heading("Output Resolution & Format");
                    ui.add_space(6.0);

                    egui::Grid::new("export_grid")
                        .num_columns(2)
                        .spacing([12.0, 8.0])
                        .show(ui, |ui| {
                            ui.label("Resolution Preset:");
                            egui::ComboBox::from_id_salt("export_res_preset")
                                .selected_text(self.export_settings.preset.label())
                                .width(270.0)
                                .show_ui(ui, |ui| {
                                    for &preset in ResolutionPreset::ALL {
                                        if ui
                                            .selectable_value(
                                                &mut self.export_settings.preset,
                                                preset,
                                                preset.label(),
                                            )
                                            .clicked()
                                        {
                                            if let Some((w, h)) = preset.dimensions() {
                                                self.export_settings.width = w;
                                                self.export_settings.height = h;
                                            }
                                        }
                                    }
                                });
                            ui.end_row();

                            ui.label("Dimensions (W x H):");
                            ui.horizontal(|ui| {
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut self.export_settings.width)
                                            .range(160..=7680)
                                            .speed(2),
                                    )
                                    .changed()
                                {
                                    self.export_settings.preset = ResolutionPreset::Custom;
                                }
                                ui.label("x");
                                if ui
                                    .add(
                                        egui::DragValue::new(&mut self.export_settings.height)
                                            .range(120..=4320)
                                            .speed(2),
                                    )
                                    .changed()
                                {
                                    self.export_settings.preset = ResolutionPreset::Custom;
                                }
                                ui.label(
                                    egui::RichText::new("(scales all overlays cleanly)")
                                        .small()
                                        .weak(),
                                );
                            });
                            ui.end_row();

                            ui.label("Frame Rate (FPS):");
                            ui.horizontal(|ui| {
                                for fps in [24.0, 25.0, 30.0, 50.0, 60.0] {
                                    ui.selectable_value(
                                        &mut self.export_settings.fps,
                                        fps,
                                        format!("{fps:.0}"),
                                    );
                                }
                            });
                            ui.end_row();

                            ui.label("Container / Codec:");
                            egui::ComboBox::from_id_salt("export_format_combo")
                                .selected_text(self.export_settings.format.label())
                                .width(270.0)
                                .show_ui(ui, |ui| {
                                    for &fmt in ExportFormat::ALL {
                                        if ui
                                            .selectable_value(
                                                &mut self.export_settings.format,
                                                fmt,
                                                fmt.label(),
                                            )
                                            .clicked()
                                        {
                                            self.export_settings.output_path = self
                                                .export_settings
                                                .output_path
                                                .with_extension(fmt.extension());
                                        }
                                    }
                                });
                            ui.end_row();

                            ui.label("Quality:");
                            ui.add(
                                egui::Slider::new(&mut self.export_settings.quality, 20..=100)
                                    .suffix("%"),
                            );
                            ui.end_row();

                            ui.label("Include Audio:");
                            ui.checkbox(&mut self.export_settings.include_audio, "Mix audio tracks");
                            ui.end_row();

                            ui.label("Output Path:");
                            ui.horizontal(|ui| {
                                let mut path_str = self
                                    .export_settings
                                    .output_path
                                    .to_string_lossy()
                                    .to_string();
                                if ui
                                    .add(egui::TextEdit::singleline(&mut path_str).desired_width(210.0))
                                    .changed()
                                {
                                    self.export_settings.output_path = PathBuf::from(path_str);
                                }
                                if ui.button("Browse...").clicked() {
                                    let ext = self.export_settings.format.extension();
                                    if let Some(p) = rfd::FileDialog::new()
                                        .set_file_name(format!("exported_video.{ext}"))
                                        .save_file()
                                    {
                                        self.export_settings.output_path = p;
                                    }
                                }
                            });
                            ui.end_row();
                        });

                    if self.export_settings.format.requires_ffmpeg()
                        && !self.media_cache.has_ffmpeg()
                    {
                        ui.add_space(6.0);
                        ui.colored_label(
                            egui::Color32::from_rgb(255, 190, 80),
                            "Note: ffmpeg was not found in PATH. Install ffmpeg for MP4/WebM/MOV, or pick built-in AVI (MJPEG + PCM), Animated GIF, or PNG Sequence.",
                        );
                    }
                });

                ui.add_space(10.0);
                ui.separator();

                if let Some(prog) = &self.active_export {
                    let frac = prog.fraction();
                    let status = prog
                        .status_message
                        .lock()
                        .map(|s| s.clone())
                        .unwrap_or_default();
                    let err = prog.error.lock().ok().and_then(|e| e.clone());

                    ui.add(egui::ProgressBar::new(frac).show_percentage().animate(!prog.is_finished()));
                    ui.label(status);
                    if let Some(e) = err {
                        ui.colored_label(egui::Color32::from_rgb(255, 95, 95), e);
                    }
                    if !prog.is_finished() {
                        ctx.request_repaint();
                    }
                }

                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    if is_running {
                        if ui.button("Cancel Export").clicked() {
                            if let Some(prog) = &self.active_export {
                                prog.request_cancel();
                            }
                        }
                    } else {
                        let start_btn = egui::Button::new(
                            egui::RichText::new("Start Export")
                                .strong()
                                .color(egui::Color32::WHITE),
                        )
                        .fill(egui::Color32::from_rgb(40, 150, 85));
                        if ui.add(start_btn).clicked() {
                            self.stop_playback();
                            self.start_export();
                        }
                    }
                    ui.label(format!(
                        "Duration: {:.2}s ({} frames)",
                        self.project.total_duration().max(0.5),
                        ((self.project.total_duration().max(0.5) * self.export_settings.fps).ceil()
                            as u64)
                    ));
                });
            });
        self.show_export_dialog = open;
    }
}

impl eframe::App for EditorApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_shortcuts(ctx);
        self.update_playback_clock(ctx);
        self.refresh_preview_texture(ctx);

        self.show_top_bar(ctx);

        // Bottom Multi-Track Timeline
        egui::TopBottomPanel::bottom("timeline_panel")
            .resizable(true)
            .default_height(255.0)
            .min_height(165.0)
            .show(ctx, |ui| {
                timeline::show_timeline(self, ui);
            });

        // Left Media Bin & Tools Panel
        egui::SidePanel::left("media_bin_panel")
            .resizable(true)
            .default_width(245.0)
            .min_width(190.0)
            .show(ctx, |ui| {
                media_bin::show_media_bin(self, ui);
            });

        // Right Property Inspector Panel
        egui::SidePanel::right("inspector_panel")
            .resizable(true)
            .default_width(295.0)
            .min_width(230.0)
            .show(ctx, |ui| {
                inspector::show_inspector(self, ui);
            });

        // Center Live Video Preview + Interactive Canvas + Transport Bar
        egui::CentralPanel::default().show(ctx, |ui| {
            preview::show_preview(self, ui);
        });

        self.show_export_dialog(ctx);
    }
}

/// Creates a rich built-in demo project showcasing video, moving image, text, drawing overlay, and audio.
pub fn build_demo_project(cache: &mut MediaCache) -> (Project, Option<ClipId>) {
    let mut project = Project {
        name: "Interactive Demo Project".to_string(),
        ..Project::default()
    };

    let bg_asset_id = project.alloc_id();
    let sticker_asset_id = project.alloc_id();
    let audio_asset_id = project.alloc_id();
    let (bg_asset, sticker_asset, audio_asset) =
        cache.register_procedural_assets(bg_asset_id, sticker_asset_id, audio_asset_id);
    project.assets.push(bg_asset);
    project.assets.push(sticker_asset);
    project.assets.push(audio_asset);

    let v1 = project.tracks[0].id;
    let v2 = project.tracks[1].id;
    let v3 = project.tracks[2].id;
    let a1 = project.tracks[3].id;

    // 1. Background video clip on Video 1
    let bg_clip_id = project.alloc_id();
    project.add_clip_to_track(
        v1,
        Clip {
            id: bg_clip_id,
            name: "Demo Background Video".to_string(),
            start_time: 0.0,
            duration: 8.0,
            source_in: 0.0,
            transform: Transform::default(),
            keyframes: Vec::new(),
            mouse_track_armed: false,
            content: ClipContent::Video {
                asset_id: bg_asset_id,
                audio: AudioProperties::default(),
            },
        },
    );

    // 2. Animated moving Star Sticker image on Video 2 (armed for Mouse Tracking!)
    let sticker_clip_id = project.alloc_id();
    project.add_clip_to_track(
        v2,
        Clip {
            id: sticker_clip_id,
            name: "Star Sticker (Mouse Trackable)".to_string(),
            start_time: 0.0,
            duration: 8.0,
            source_in: 0.0,
            transform: Transform {
                x: 0.2,
                y: 0.65,
                scale_x: 0.22,
                scale_y: 0.22,
                rotation_deg: 0.0,
                opacity: 1.0,
            },
            keyframes: vec![
                MotionKeyframe {
                    time_offset: 0.0,
                    transform: Transform {
                        x: 0.18,
                        y: 0.68,
                        scale_x: 0.22,
                        scale_y: 0.22,
                        rotation_deg: 0.0,
                        opacity: 1.0,
                    },
                    easing: Easing::EaseInOut,
                },
                MotionKeyframe {
                    time_offset: 2.5,
                    transform: Transform {
                        x: 0.50,
                        y: 0.36,
                        scale_x: 0.28,
                        scale_y: 0.28,
                        rotation_deg: 90.0,
                        opacity: 1.0,
                    },
                    easing: Easing::EaseInOut,
                },
                MotionKeyframe {
                    time_offset: 5.5,
                    transform: Transform {
                        x: 0.80,
                        y: 0.62,
                        scale_x: 0.24,
                        scale_y: 0.24,
                        rotation_deg: 210.0,
                        opacity: 1.0,
                    },
                    easing: Easing::EaseInOut,
                },
                MotionKeyframe {
                    time_offset: 8.0,
                    transform: Transform {
                        x: 0.25,
                        y: 0.50,
                        scale_x: 0.22,
                        scale_y: 0.22,
                        rotation_deg: 360.0,
                        opacity: 1.0,
                    },
                    easing: Easing::Linear,
                },
            ],
            mouse_track_armed: true,
            content: ClipContent::Image {
                asset_id: sticker_asset_id,
            },
        },
    );

    // 3. Text layer on Video 3
    let text_clip_id = project.alloc_id();
    project.add_clip_to_track(
        v3,
        Clip {
            id: text_clip_id,
            name: "Title Overlay".to_string(),
            start_time: 0.2,
            duration: 5.5,
            source_in: 0.0,
            transform: Transform {
                x: 0.5,
                y: 0.16,
                scale_x: 1.0,
                scale_y: 1.0,
                rotation_deg: 0.0,
                opacity: 1.0,
            },
            keyframes: Vec::new(),
            mouse_track_armed: false,
            content: ClipContent::Text(TextProperties {
                text: "Rust Graphical Video Editor\nPress 'Record Mouse' to trace live!".to_string(),
                font_name: "Sans Bold".to_string(),
                font_size_rel: 0.058,
                color: [255, 255, 255, 255],
                outline_enabled: true,
                outline_color: [10, 14, 24, 235],
                outline_width_rel: 0.004,
                bg_enabled: true,
                bg_color: [12, 18, 36, 145],
                bg_padding_rel: 0.018,
                alignment: crate::model::TextAlign::Center,
            }),
        },
    );

    // 4. Drawing overlay clip on Video 3 (after title or overlapping)
    let draw_clip_id = project.alloc_id();
    project.add_clip_to_track(
        v3,
        Clip {
            id: draw_clip_id,
            name: "Annotation Drawing".to_string(),
            start_time: 1.0,
            duration: 6.5,
            source_in: 0.0,
            transform: Transform::default(),
            keyframes: Vec::new(),
            mouse_track_armed: false,
            content: ClipContent::Drawing(DrawingProperties {
                strokes: vec![
                    DrawingStroke {
                        tool: DrawingTool::Arrow,
                        color: [90, 235, 195, 245],
                        width_rel: 0.009,
                        points: vec![[0.68, 0.78], [0.54, 0.44]],
                        appear_at: 0.0,
                    },
                    DrawingStroke {
                        tool: DrawingTool::Ellipse,
                        color: [255, 210, 70, 230],
                        width_rel: 0.008,
                        points: vec![[0.42, 0.27], [0.58, 0.46]],
                        appear_at: 0.5,
                    },
                ],
                animate_reveal: false,
            }),
        },
    );

    // 5. Audio clip on Audio 1
    let audio_clip_id = project.alloc_id();
    project.add_clip_to_track(
        a1,
        Clip {
            id: audio_clip_id,
            name: "Demo Synth Soundtrack".to_string(),
            start_time: 0.0,
            duration: 8.0,
            source_in: 0.0,
            transform: Transform::default(),
            keyframes: Vec::new(),
            mouse_track_armed: false,
            content: ClipContent::Audio {
                asset_id: audio_asset_id,
                audio: AudioProperties {
                    volume: 0.85,
                    pan: 0.0,
                    fade_in: 0.4,
                    fade_out: 0.8,
                    muted: false,
                },
            },
        },
    );

    (project, Some(sticker_clip_id))
}
