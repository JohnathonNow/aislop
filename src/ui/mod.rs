pub mod inspector;
pub mod media_bin;
pub mod preview;
pub mod theme;
pub mod timeline;

use crate::audio::{
    compute_fft_spectrum, compute_per_track_levels, estimate_audio_sync_offset, mix_audio_range,
    LiveAudioPlayer, VoiceoverRecorder,
};
use crate::compositor::{
    auto_reframe_project_to_aspect, composite_ab_split, render_frame_with_options, FontRegistry,
    RenderOptions,
};
use crate::gpu_compositor::{GpuCompositor, GpuGradeUniforms};
use crate::interchange::{
    export_chapters_youtube, export_edl, export_fcpxml, export_ffmpeg_chapters_metadata,
    import_edl, import_fcpxml,
};
use crate::effects::{compute_video_scopes, VideoScopes};
#[cfg(not(target_arch = "wasm32"))]
use crate::export::export_project_sync;
#[cfg(target_arch = "wasm32")]
use crate::export::{ExportedBytes, IncrementalExporter};
use crate::export::{
    estimate_export_size_mb, export_time_range, ExportJobStatus, ExportProgress, ExportQueue,
};
use crate::media::{
    export_project_bundle_bytes, import_project_bundle_bytes, MediaCache, RgbaFrame,
};
use crate::model::{
    AssetId, AudioChannelLayout, AudioProperties, BlendMode, ChromaKeyFilter, Clip, ClipContent,
    ClipId, ClipMask, ClipTransition, CropRect, DrawingProperties, DrawingStroke, DrawingTool,
    Easing, EffectPreset, ExportDeliveryPreset, ExportFormat, ExportSettings, GeneratorKind,
    MediaKind, MotionGraphicTemplate, MotionKeyframe, Project, ProjectTemplate,
    ProjectTemplateKind, RateControlMode, ReframeTargetAspect, ResolutionPreset, SceneGroupId,
    TextProperties, TrackId, TrackKind, Transform, TransitionKind, UndoHistory, VideoEffect,
    VideoEffectKind,
};
#[cfg(not(target_arch = "wasm32"))]
use crate::model::EncoderSpeedPreset;
#[cfg(target_arch = "wasm32")]
use crate::model::VideoEffectParams;
use crate::subtitles::{
    extract_subtitle_cues_from_project, format_srt, format_vtt, import_subtitles_into_project,
    parse_subtitles, SubtitleStylePreset,
};
use eframe::egui;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::PathBuf;
use std::sync::Arc;
use web_time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScopeTab {
    Histogram,
    Waveform,
    Vectorscope,
}

/// Focused tabs in the Left Media & Asset Browser panel to eliminate vertical clutter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MediaBinTab {
    #[default]
    Media,
    Create,
    Effects,
    Transitions,
}

/// Focused tabs in the Right Clip Inspector panel.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum InspectorTab {
    #[default]
    Basic,
    Effects,
    Motion,
    Audio,
}

/// Active timeline editing tool (Item 32: Select, Razor, Slip, Slide, Roll).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TimelineTool {
    #[default]
    Select,
    Razor,
    Slip,
    Slide,
    Roll,
}

impl TimelineTool {
    pub const ALL: &'static [TimelineTool] = &[
        TimelineTool::Select,
        TimelineTool::Razor,
        TimelineTool::Slip,
        TimelineTool::Slide,
        TimelineTool::Roll,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Select => "Select (V)",
            Self::Razor => "Razor (C)",
            Self::Slip => "Slip (Y)",
            Self::Slide => "Slide (U)",
            Self::Roll => "Roll (N)",
        }
    }

    pub fn tooltip(self) -> &'static str {
        match self {
            Self::Select => "Select, move & edge-trim clips (V)",
            Self::Razor => "Click anywhere on a clip to cut/split it at the cursor (C)",
            Self::Slip => "Drag a clip to shift its source In/Out without moving timeline bounds (Y)",
            Self::Slide => "Drag a clip to slide it while extending/trimming adjacent clips (U)",
            Self::Roll => "Drag a shared edit edge to roll the cut point between two adjacent clips (N)",
        }
    }
}

/// Source Monitor preview state for scrubbing assets, marking In/Out, creating subclips & 3-point editing.
#[derive(Default)]
pub struct SourceMonitorState {
    pub active: bool,
    pub asset_id: Option<AssetId>,
    pub playhead: f64,
    pub in_point: Option<f64>,
    pub out_point: Option<f64>,
    pub texture: Option<egui::TextureHandle>,
    pub last_rendered: Option<(AssetId, i64)>,
}

/// Switchable workspace layout presets tailored to editing, color grading, audio mixing, or compact screens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceLayout {
    Editing,
    Color,
    Audio,
    Compact,
}

impl WorkspaceLayout {
    pub const ALL: &'static [WorkspaceLayout] = &[
        WorkspaceLayout::Editing,
        WorkspaceLayout::Color,
        WorkspaceLayout::Audio,
        WorkspaceLayout::Compact,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Editing => "Editing",
            Self::Color => "Color",
            Self::Audio => "Audio",
            Self::Compact => "Compact",
        }
    }
}

/// Customizable keyboard shortcut actions persisted to config.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ShortcutConfig {
    pub split_key: String,
    pub marker_key: String,
    pub work_in_key: String,
    pub work_out_key: String,
    pub mouse_rec_key: String,
    pub draw_rec_key: String,
    pub bypass_fx_key: String,
}

impl Default for ShortcutConfig {
    fn default() -> Self {
        Self {
            split_key: "S".into(),
            marker_key: "M".into(),
            work_in_key: "I".into(),
            work_out_key: "O".into(),
            mouse_rec_key: "R".into(),
            draw_rec_key: "D".into(),
            bypass_fx_key: "B".into(),
        }
    }
}

impl ShortcutConfig {
    #[cfg(not(target_arch = "wasm32"))]
    fn config_path() -> PathBuf {
        std::env::temp_dir().join("rust_video_editor_shortcuts.json")
    }

    pub fn load_or_default() -> Self {
        #[cfg(not(target_arch = "wasm32"))]
        if let Ok(text) = std::fs::read_to_string(Self::config_path()) {
            if let Ok(cfg) = serde_json::from_str::<Self>(&text) {
                return cfg;
            }
        }
        Self::default()
    }

    pub fn save(&self) {
        #[cfg(not(target_arch = "wasm32"))]
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = std::fs::write(Self::config_path(), json);
        }
    }

    pub fn parse_egui_key(name: &str) -> Option<egui::Key> {
        match name.trim().to_ascii_uppercase().as_str() {
            "A" => Some(egui::Key::A),
            "B" => Some(egui::Key::B),
            "C" => Some(egui::Key::C),
            "D" => Some(egui::Key::D),
            "E" => Some(egui::Key::E),
            "F" => Some(egui::Key::F),
            "G" => Some(egui::Key::G),
            "H" => Some(egui::Key::H),
            "I" => Some(egui::Key::I),
            "J" => Some(egui::Key::J),
            "K" => Some(egui::Key::K),
            "L" => Some(egui::Key::L),
            "M" => Some(egui::Key::M),
            "N" => Some(egui::Key::N),
            "O" => Some(egui::Key::O),
            "P" => Some(egui::Key::P),
            "Q" => Some(egui::Key::Q),
            "R" => Some(egui::Key::R),
            "S" => Some(egui::Key::S),
            "T" => Some(egui::Key::T),
            "U" => Some(egui::Key::U),
            "V" => Some(egui::Key::V),
            "W" => Some(egui::Key::W),
            "X" => Some(egui::Key::X),
            "Y" => Some(egui::Key::Y),
            "Z" => Some(egui::Key::Z),
            "0" => Some(egui::Key::Num0),
            "1" => Some(egui::Key::Num1),
            "2" => Some(egui::Key::Num2),
            "3" => Some(egui::Key::Num3),
            "4" => Some(egui::Key::Num4),
            "5" => Some(egui::Key::Num5),
            "6" => Some(egui::Key::Num6),
            "7" => Some(egui::Key::Num7),
            "8" => Some(egui::Key::Num8),
            "9" => Some(egui::Key::Num9),
            "F1" => Some(egui::Key::F1),
            "F2" => Some(egui::Key::F2),
            "F3" => Some(egui::Key::F3),
            "F4" => Some(egui::Key::F4),
            "F5" => Some(egui::Key::F5),
            "F6" => Some(egui::Key::F6),
            "F7" => Some(egui::Key::F7),
            "F8" => Some(egui::Key::F8),
            "F9" => Some(egui::Key::F9),
            "F10" => Some(egui::Key::F10),
            "F11" => Some(egui::Key::F11),
            "F12" => Some(egui::Key::F12),
            _ => None,
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub enum WebMessage {
    ImportMedia { name: String, bytes: Vec<u8> },
    ImportDecodedVideo(crate::web::BrowserDecodedVideo),
    ImportError { name: String, error: String },
    OpenProject { name: String, bytes: Vec<u8> },
    OpenTemplate { name: String, bytes: Vec<u8> },
    ImportInterchange { name: String, text: String },
    ImportSubtitles { name: String, bytes: Vec<u8> },
    RelinkAsset { asset_id: AssetId, name: String, bytes: Vec<u8> },
    LoadCubeLut { clip_id: Option<ClipId>, track_id: Option<TrackId>, effect_idx: usize, text: String },
    BrowserExportReady { filename: String, mime: String, bytes: Vec<u8> },
    BrowserExportError(String),
    VoiceoverStarted { session_id: u64 },
    VoiceoverRecorded { session_id: u64, start_time: f64, wav_bytes: Vec<u8> },
    VoiceoverError { session_id: u64, error: String },
}

/// Bounded LRU cache of composited preview frames keyed by `(project_revision, frame_idx, width, height)`.
pub struct PreviewFrameCache {
    capacity: usize,
    order: VecDeque<(u64, i64, u32, u32)>,
    map: HashMap<(u64, i64, u32, u32), Arc<RgbaFrame>>,
}

impl PreviewFrameCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(8),
            order: VecDeque::new(),
            map: HashMap::new(),
        }
    }

    pub fn clear(&mut self) {
        self.order.clear();
        self.map.clear();
    }

    pub fn get(&self, key: (u64, i64, u32, u32)) -> Option<Arc<RgbaFrame>> {
        self.map.get(&key).cloned()
    }

    pub fn insert(&mut self, key: (u64, i64, u32, u32), frame: Arc<RgbaFrame>) {
        if self.map.contains_key(&key) {
            return;
        }
        while self.order.len() >= self.capacity {
            if let Some(old) = self.order.pop_front() {
                self.map.remove(&old);
            }
        }
        self.order.push_back(key);
        self.map.insert(key, frame);
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }
}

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

pub struct DrawingRecorder {
    pub active: bool,
    pub target_clip_id: Option<ClipId>,
    pub use_countdown: bool,
    pub countdown_remaining: f64,
    /// Timeline speed multiplier during drawing recording.
    /// `1.0` = real time, `<1.0` = slow-mo canvas (strokes replay faster), `>1.0` = fast canvas (strokes replay slower).
    pub record_speed: f64,
    pub clear_existing_on_start: bool,
    pub auto_extend_clip: bool,
    pub recorded_strokes: usize,
    pub recorded_points: usize,
    pub recorded_ops: usize,
}

impl Default for DrawingRecorder {
    fn default() -> Self {
        Self {
            active: false,
            target_clip_id: None,
            use_countdown: false,
            countdown_remaining: 0.0,
            record_speed: 1.0,
            clear_existing_on_start: false,
            auto_extend_clip: true,
            recorded_strokes: 0,
            recorded_points: 0,
            recorded_ops: 0,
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
    pub selected_clips: HashSet<ClipId>,
    pub selected_track: Option<TrackId>,
    pub clipboard_clips: Vec<(TrackId, Clip)>,
    pub ripple_edit_mode: bool,
    pub selected_scene_group: Option<SceneGroupId>,
    /// When set, clicking on the preview canvas samples the un-keyed RGB color of this clip for chromakey.
    pub chroma_picker_clip: Option<ClipId>,
    pub default_transition_duration: f64,
    pub effect_search_query: String,
    pub canvas_mode: CanvasMode,
    pub auto_keyframe_on_drag: bool,
    pub default_easing: Easing,
    pub uniform_scale_lock: bool,
    pub preview_quality: PreviewQuality,
    pub show_motion_path: bool,
    pub show_alignment_guides: bool,
    pub show_safe_zones: bool,
    pub canvas_snap_guides: bool,
    pub show_keyframe_lane: bool,
    pub show_filmstrips: bool,
    pub show_video_scopes: bool,
    pub active_scope_tab: ScopeTab,
    pub cached_scopes: VideoScopes,
    pub shuttle_rate: f64,
    pub audio_scrub_enabled: bool,
    pub last_scrub_audio_time: f64,
    pub voiceover_recorder: VoiceoverRecorder,
    pub thumbnail_textures: HashMap<(AssetId, usize), Vec<egui::TextureHandle>>,
    pub subtitle_style_preset: SubtitleStylePreset,
    pub subtitle_time_offset: f64,

    // Items 21, 24, 28, 29, 30 interactive state
    pub motion_track_pick_mode: bool,
    pub motion_track_point: [f32; 2],
    pub last_tracked_path: Vec<(f64, [f32; 2])>,
    pub show_audio_mixer: bool,
    pub preview_zoom: f32,
    pub preview_pan: [f32; 2],
    pub bypass_all_effects: bool,
    pub ab_split_enabled: bool,
    pub ab_split_pos: f32,
    pub multicam_grid_preview: bool,
    pub workspace_layout: WorkspaceLayout,
    pub show_command_palette: bool,
    pub command_palette_query: String,
    pub show_shortcuts_modal: bool,
    pub shortcuts: ShortcutConfig,

    // Items 31-40 state (Timeline Tools, Source Monitor, Media Bin organization, GPU, FFT, Auto-Reframe)
    pub timeline_tool: TimelineTool,
    pub source_monitor: SourceMonitorState,
    pub media_search_query: String,
    pub media_kind_filter: Option<MediaKind>,
    pub media_folder_filter: Option<u64>,
    pub media_bin_grid_view: bool,
    pub new_folder_name: String,
    pub new_tag_input: String,
    pub gpu_compositor: GpuCompositor,
    pub fft_spectrum_bars: Vec<f32>,
    pub reframe_target_aspect: ReframeTargetAspect,
    pub media_bin_tab: MediaBinTab,
    pub inspector_tab: InspectorTab,

    pub mouse_recorder: MouseTrackRecorder,
    pub drawing_recorder: DrawingRecorder,
    pub drawing: DrawingToolState,

    pub timeline_zoom: f32, // pixels per second
    pub snap_enabled: bool,
    pub timeline_drag: timeline::TimelineDragState,

    pub preview_texture: Option<egui::TextureHandle>,
    pub preview_cache: PreviewFrameCache,
    pub project_revision: u64,
    pub dirty_preview: bool,
    pub last_rendered_time: f64,
    pub last_preview_dims: (u32, u32),

    pub project_file_path: Option<PathBuf>,
    pub missing_media_assets: Vec<AssetId>,
    pub show_relink_dialog: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub autosave_dirty: bool,
    #[cfg(not(target_arch = "wasm32"))]
    pub last_autosave_at: Instant,
    #[cfg(not(target_arch = "wasm32"))]
    pub pending_autosave_recovery: Option<PathBuf>,
    pub manual_import_path: String,
    pub status_toast: String,

    pub show_export_dialog: bool,
    pub export_settings: ExportSettings,
    pub active_export: Option<Arc<ExportProgress>>,
    pub export_queue: ExportQueue,
    pub export_queue_running: bool,

    #[cfg(target_arch = "wasm32")]
    pub web_exporter: Option<IncrementalExporter>,
    #[cfg(target_arch = "wasm32")]
    pub last_exported_bytes: Option<ExportedBytes>,
    #[cfg(target_arch = "wasm32")]
    pub web_tx: std::sync::mpsc::Sender<WebMessage>,
    #[cfg(target_arch = "wasm32")]
    pub web_rx: std::sync::mpsc::Receiver<WebMessage>,
    #[cfg(target_arch = "wasm32")]
    pub egui_ctx: Option<egui::Context>,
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
        let default_ext = if cfg!(target_arch = "wasm32") {
            default_export_format.web_extension()
        } else {
            default_export_format.extension()
        };

        let (project, initial_selected) = if load_demo {
            build_demo_project(&mut cache)
        } else {
            (Project::default(), None)
        };

        let audio_player = LiveAudioPlayer::new();
        let status_toast = if cfg!(target_arch = "wasm32") {
            format!(
                "Ready (WebAssembly) | Audio: {} | Drag & drop or Import media",
                audio_player.backend_name
            )
        } else {
            format!(
                "Ready | Audio: {} | FFmpeg: {}",
                audio_player.backend_name,
                if cache.has_ffmpeg() {
                    "Detected (MP4/WebM/MOV enabled)"
                } else {
                    "Not in PATH (built-in AVI/GIF/PNG/WAV active)"
                }
            )
        };

        #[cfg(target_arch = "wasm32")]
        let (web_tx, web_rx) = std::sync::mpsc::channel();

        let mut initial_selected_set = HashSet::new();
        if let Some(id) = initial_selected {
            initial_selected_set.insert(id);
        }

        #[cfg(not(target_arch = "wasm32"))]
        let pending_autosave_recovery = {
            let p = default_autosave_path();
            if p.exists() { Some(p) } else { None }
        };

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
            selected_clips: initial_selected_set,
            selected_track: None,
            clipboard_clips: Vec::new(),
            ripple_edit_mode: false,
            selected_scene_group: None,
            chroma_picker_clip: None,
            default_transition_duration: 0.75,
            effect_search_query: String::new(),
            canvas_mode: CanvasMode::SelectAndMove,
            auto_keyframe_on_drag: true,
            default_easing: Easing::EaseInOut,
            uniform_scale_lock: true,
            preview_quality: if cfg!(target_arch = "wasm32") {
                PreviewQuality::Fast360p
            } else {
                PreviewQuality::Balanced540p
            },
            show_motion_path: true,
            show_alignment_guides: false,
            show_safe_zones: false,
            canvas_snap_guides: true,
            show_keyframe_lane: false,
            show_filmstrips: true,
            show_video_scopes: false,
            active_scope_tab: ScopeTab::Histogram,
            cached_scopes: VideoScopes::default(),
            shuttle_rate: 1.0,
            audio_scrub_enabled: true,
            last_scrub_audio_time: -1.0,
            voiceover_recorder: VoiceoverRecorder::new(),
            thumbnail_textures: HashMap::new(),
            subtitle_style_preset: SubtitleStylePreset::ClassicBottomThird,
            subtitle_time_offset: 0.0,
            motion_track_pick_mode: false,
            motion_track_point: [0.5, 0.5],
            last_tracked_path: Vec::new(),
            show_audio_mixer: false,
            preview_zoom: 1.0,
            preview_pan: [0.0, 0.0],
            bypass_all_effects: false,
            ab_split_enabled: false,
            ab_split_pos: 0.5,
            multicam_grid_preview: false,
            workspace_layout: WorkspaceLayout::Editing,
            show_command_palette: false,
            command_palette_query: String::new(),
            show_shortcuts_modal: false,
            shortcuts: ShortcutConfig::load_or_default(),
            timeline_tool: TimelineTool::Select,
            source_monitor: SourceMonitorState::default(),
            media_search_query: String::new(),
            media_kind_filter: None,
            media_folder_filter: None,
            media_bin_grid_view: false,
            new_folder_name: String::new(),
            new_tag_input: String::new(),
            gpu_compositor: GpuCompositor::new(),
            fft_spectrum_bars: vec![0.0; 24],
            reframe_target_aspect: ReframeTargetAspect::Portrait9x16,
            media_bin_tab: MediaBinTab::Media,
            inspector_tab: InspectorTab::Basic,
            mouse_recorder: MouseTrackRecorder::default(),
            drawing_recorder: DrawingRecorder::default(),
            drawing: DrawingToolState::default(),
            timeline_zoom: 95.0,
            snap_enabled: true,
            timeline_drag: timeline::TimelineDragState::default(),
            preview_texture: None,
            preview_cache: PreviewFrameCache::new(if cfg!(target_arch = "wasm32") { 48 } else { 120 }),
            project_revision: 1,
            dirty_preview: true,
            last_rendered_time: -1.0,
            last_preview_dims: (0, 0),
            project_file_path: None,
            missing_media_assets: Vec::new(),
            show_relink_dialog: false,
            #[cfg(not(target_arch = "wasm32"))]
            autosave_dirty: false,
            #[cfg(not(target_arch = "wasm32"))]
            last_autosave_at: Instant::now(),
            #[cfg(not(target_arch = "wasm32"))]
            pending_autosave_recovery,
            manual_import_path: String::new(),
            status_toast,
            show_export_dialog: false,
            export_settings: ExportSettings {
                format: default_export_format,
                output_path: PathBuf::from(format!("exported_video.{default_ext}")),
                ..ExportSettings::default()
            },
            active_export: None,
            export_queue: ExportQueue::new(),
            export_queue_running: false,
            #[cfg(target_arch = "wasm32")]
            web_exporter: None,
            #[cfg(target_arch = "wasm32")]
            last_exported_bytes: None,
            #[cfg(target_arch = "wasm32")]
            web_tx,
            #[cfg(target_arch = "wasm32")]
            web_rx,
            #[cfg(target_arch = "wasm32")]
            egui_ctx: None,
        }
    }

    pub fn push_undo(&mut self) {
        self.undo.push(self.project.clone());
        self.project_revision = self.project_revision.wrapping_add(1);
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.autosave_dirty = true;
        }
    }

    pub fn mark_dirty(&mut self) {
        self.dirty_preview = true;
        self.project_revision = self.project_revision.wrapping_add(1);
        #[cfg(not(target_arch = "wasm32"))]
        {
            self.autosave_dirty = true;
        }
    }

    /// Opens a Media Bin asset in the Source Monitor for scrubbing, In/Out marking & 3-point editing.
    pub fn open_in_source_monitor(&mut self, asset_id: AssetId) {
        if let Some(asset) = self.project.get_asset(asset_id) {
            self.source_monitor.active = true;
            self.source_monitor.asset_id = Some(asset_id);
            self.source_monitor.playhead = 0.0;
            self.source_monitor.in_point = Some(0.0);
            self.source_monitor.out_point = Some(asset.duration.max(0.5));
            self.source_monitor.last_rendered = None;
            self.status_toast = format!("Opened '{}' in Source Monitor.", asset.name);
        }
    }

    /// Performs a 3-point Insert (`ripple = true`) or Overwrite (`ripple = false`) edit from Source Monitor.
    pub fn source_monitor_insert_or_overwrite(&mut self, ripple: bool) {
        let Some(asset_id) = self.source_monitor.asset_id else {
            return;
        };
        let Some(asset) = self.project.get_asset(asset_id).cloned() else {
            return;
        };
        let s_in = self.source_monitor.in_point.unwrap_or(0.0).max(0.0);
        let s_out = self
            .source_monitor
            .out_point
            .unwrap_or(asset.duration.max(s_in + 1.0))
            .max(s_in + 0.1);
        let target_kind = if asset.kind == MediaKind::Audio {
            TrackKind::Audio
        } else {
            TrackKind::Video
        };
        let track_id = self
            .selected_track
            .filter(|&tid| {
                self.project
                    .tracks
                    .iter()
                    .any(|t| t.id == tid && t.kind == target_kind)
            })
            .or_else(|| {
                self.project
                    .tracks
                    .iter()
                    .find(|t| t.kind == target_kind)
                    .map(|t| t.id)
            });
        let Some(tid) = track_id else {
            return;
        };
        self.push_undo();
        if let Some(cid) =
            self.project
                .insert_range_at(tid, asset_id, self.playhead, s_in, s_out, ripple)
        {
            self.select_single_clip(cid);
            self.playhead += (s_out - s_in).max(0.1);
            self.mark_dirty();
            self.status_toast = format!(
                "{} '{}' ({:.2}s – {:.2}s) onto timeline.",
                if ripple { "Inserted" } else { "Overwrote" },
                asset.name,
                s_in,
                s_out
            );
        }
    }

    /// Saves the active Source Monitor In/Out range as a reusable Subclip in the Media Bin.
    pub fn save_source_monitor_subclip(&mut self) {
        let Some(asset_id) = self.source_monitor.asset_id else {
            return;
        };
        let Some(asset) = self.project.get_asset(asset_id).cloned() else {
            return;
        };
        let s_in = self.source_monitor.in_point.unwrap_or(0.0);
        let s_out = self
            .source_monitor
            .out_point
            .unwrap_or(asset.duration.max(0.5));
        self.push_undo();
        let idx = self.project.subclips.len() + 1;
        let name = format!("{} (Subclip {idx})", asset.name);
        if self.project.create_subclip(name.clone(), asset_id, s_in, s_out).is_some() {
            self.status_toast = format!("Saved Subclip '{name}' ({:.2}s – {:.2}s).", s_in, s_out);
        }
    }

    /// Links currently selected clips so they move & delete together (`Ctrl+L`).
    pub fn link_selected_clips(&mut self) {
        let ids = self.active_selected_clip_ids();
        if ids.len() < 2 {
            self.status_toast = "Select 2+ clips (Shift+Click) to link them.".into();
            return;
        }
        self.push_undo();
        if self.project.link_clips(&ids).is_some() {
            self.status_toast = format!("Linked {} clips together.", ids.len());
        }
    }

    /// Unlinks currently selected clips.
    pub fn unlink_selected_clips(&mut self) {
        let ids = self.active_selected_clip_ids();
        if ids.is_empty() {
            return;
        }
        self.push_undo();
        let n = self.project.unlink_clips(&ids);
        self.status_toast = format!("Unlinked {n} clip(s).");
    }

    /// Reframe entire project sequence to target social aspect ratio using saliency/motion tracking.
    pub fn run_auto_reframe_project(&mut self, aspect: ReframeTargetAspect) {
        self.push_undo();
        let cache = Arc::clone(&self.media_cache);
        let n = auto_reframe_project_to_aspect(&mut self.project, &cache, aspect);
        let (w, h) = aspect.dimensions();
        self.export_settings.width = w;
        self.export_settings.height = h;
        self.reframe_target_aspect = aspect;
        self.mark_dirty();
        self.status_toast = format!(
            "Auto-Reframed {n} clip(s) to {} ({w}x{h}).",
            aspect.label()
        );
    }

    /// Imports an EDL or FCPXML string into the editor.
    pub fn import_interchange_text(&mut self, label: &str, text: &str) {
        let res = if text.contains("<fcpxml") {
            import_fcpxml(text)
        } else {
            import_edl(text, self.project.fps)
        };
        match res {
            Ok(proj) => {
                self.stop_playback();
                self.push_undo();
                let mut cache = MediaCache::new();
                for a in &proj.assets {
                    let _ = cache.load_asset_into_cache(a);
                }
                let missing = cache.find_missing_assets(&proj);
                self.project = proj;
                self.media_cache = Arc::new(cache);
                self.missing_media_assets = missing;
                self.show_relink_dialog = !self.missing_media_assets.is_empty();
                self.clear_selection();
                self.playhead = 0.0;
                self.mark_dirty();
                self.status_toast = format!("Imported NLE timeline from '{label}'.");
            }
            Err(e) => {
                self.status_toast = format!("Interchange import failed: {e}");
            }
        }
    }

    pub fn select_single_clip(&mut self, clip_id: ClipId) {
        self.selected_clips.clear();
        self.selected_clips.insert(clip_id);
        self.selected_clip = Some(clip_id);
        self.selected_scene_group = None;
        self.selected_track = None;
    }

    pub fn select_track(&mut self, track_id: TrackId) {
        self.selected_clips.clear();
        self.selected_clip = None;
        self.selected_scene_group = None;
        self.selected_track = Some(track_id);
    }

    pub fn add_adjustment_layer(&mut self) {
        self.push_undo();
        let cid = self.project.add_adjustment_clip(self.playhead, 4.0);
        self.select_single_clip(cid);
        self.mark_dirty();
        self.status_toast = "Added Adjustment Layer at playhead — add effects in Inspector!".into();
    }

    pub fn add_generator(&mut self, kind: GeneratorKind) {
        self.push_undo();
        let lbl = kind.label();
        let cid = self.project.add_generator_clip(kind, self.playhead, 5.0);
        self.select_single_clip(cid);
        self.mark_dirty();
        self.status_toast = format!("Added '{lbl}' procedural generator clip.");
    }

    pub fn create_multicam_from_selection(&mut self) {
        let ids = self.active_selected_clip_ids();
        if ids.len() < 2 {
            self.status_toast = "Select 2 or more Video clips to create a Multicam Clip.".into();
            return;
        }
        self.push_undo();
        if let Some(mc_id) = self
            .project
            .create_multicam_clip(&ids, format!("Multicam ({} cams)", ids.len()))
        {
            self.auto_sync_multicam(mc_id);
            self.select_single_clip(mc_id);
            self.multicam_grid_preview = true;
            self.mark_dirty();
            self.status_toast = "Created Multicam Clip! Press 1-4 during playback to switch camera angles.".into();
        } else {
            self.status_toast = "Multicam requires at least 2 Video clips selected.".into();
        }
    }

    pub fn auto_sync_multicam(&mut self, clip_id: ClipId) -> usize {
        let Some((ref_aid, other_aids)) = self.project.find_clip(clip_id).and_then(|(_, c)| {
            let ClipContent::Multicam(mc) = &c.content else {
                return None;
            };
            if mc.angles.len() < 2 {
                return None;
            }
            let r = mc.angles[0].asset_id;
            let others: Vec<(usize, AssetId)> = mc
                .angles
                .iter()
                .enumerate()
                .skip(1)
                .map(|(i, a)| (i, a.asset_id))
                .collect();
            Some((r, others))
        }) else {
            return 0;
        };
        let Some(ref_buf) = self.media_cache.audio.get(&ref_aid).cloned() else {
            return 0;
        };
        let mut offsets = Vec::new();
        for (idx, aid) in other_aids {
            if let Some(obuf) = self.media_cache.audio.get(&aid) {
                let lag = estimate_audio_sync_offset(&ref_buf, obuf, 8.0);
                offsets.push((idx, lag));
            }
        }
        let synced = offsets.len();
        if let Some((_, c)) = self.project.find_clip_mut(clip_id) {
            if let ClipContent::Multicam(mc) = &mut c.content {
                for (idx, lag) in offsets {
                    if let Some(ang) = mc.angles.get_mut(idx) {
                        ang.sync_offset_secs = lag;
                    }
                }
            }
        }
        if synced > 0 {
            self.mark_dirty();
            self.status_toast = format!("Auto-synced {synced} multicam angle(s) via audio waveform correlation.");
        }
        synced
    }

    pub fn switch_multicam_angle(&mut self, angle_index: usize) {
        let target_cid = self
            .selected_clip
            .filter(|&cid| {
                self.project
                    .find_clip(cid)
                    .map(|(_, c)| matches!(c.content, ClipContent::Multicam(_)))
                    .unwrap_or(false)
            })
            .or_else(|| {
                self.project.tracks.iter().find_map(|t| {
                    t.clips
                        .iter()
                        .find(|c| {
                            matches!(c.content, ClipContent::Multicam(_))
                                && c.is_active_at(self.playhead)
                        })
                        .map(|c| c.id)
                })
            });
        let Some(cid) = target_cid else {
            return;
        };
        self.push_undo();
        let ph = self.playhead;
        let mut switched_label = None;
        if let Some((_, c)) = self.project.find_clip_mut(cid) {
            let local_t = (ph - c.start_time).clamp(0.0, c.duration);
            if let ClipContent::Multicam(mc) = &mut c.content {
                if angle_index < mc.angles.len() {
                    mc.record_cut(local_t, angle_index);
                    switched_label = Some(mc.angles[angle_index].label.clone());
                }
            }
        }
        if let Some(lbl) = switched_label {
            self.mark_dirty();
            self.status_toast = format!("Multicam cut -> {lbl} at {:.2}s.", ph);
        }
    }

    pub fn apply_workspace_layout(&mut self, layout: WorkspaceLayout) {
        self.workspace_layout = layout;
        match layout {
            WorkspaceLayout::Editing => {
                self.show_video_scopes = false;
                self.show_audio_mixer = false;
            }
            WorkspaceLayout::Color => {
                self.show_video_scopes = true;
                self.show_audio_mixer = false;
                self.dirty_preview = true;
            }
            WorkspaceLayout::Audio => {
                self.show_audio_mixer = true;
                self.show_video_scopes = false;
            }
            WorkspaceLayout::Compact => {
                self.show_video_scopes = false;
                self.show_audio_mixer = false;
            }
        }
        self.status_toast = format!("Workspace layout: {}", layout.label());
    }

    pub fn add_motion_graphic(&mut self, template: MotionGraphicTemplate) {
        self.push_undo();
        let cid = self
            .project
            .add_motion_graphic_template(template, self.playhead);
        self.select_single_clip(cid);
        self.mark_dirty();
        self.status_toast = format!("Inserted '{}' motion graphic.", template.label());
    }

    pub fn detach_audio_selected(&mut self, clip_id: ClipId) {
        self.push_undo();
        if let Some(audio_cid) = self.project.detach_audio_from_video(clip_id) {
            self.select_single_clip(audio_cid);
            self.mark_dirty();
            self.status_toast = "Detached video audio onto dedicated Audio track.".into();
        } else {
            self.status_toast = "Selected clip has no detachable video audio.".into();
        }
    }

    pub fn create_compound_from_selection(&mut self) {
        let ids = self.active_selected_clip_ids();
        if ids.is_empty() {
            self.status_toast = "Select one or more clips to create a Compound Clip.".into();
            return;
        }
        self.push_undo();
        let count = ids.len();
        if let Some(cid) = self
            .project
            .create_compound_clip(&ids, format!("Compound ({count} clips)"))
        {
            self.select_single_clip(cid);
            self.mark_dirty();
            self.status_toast = format!("Created Compound Clip from {count} clip(s).");
        } else {
            self.status_toast = "Could not create Compound Clip from selection.".into();
        }
    }

    pub fn decompose_selected_compound(&mut self, clip_id: ClipId) {
        self.push_undo();
        let restored = self.project.decompose_compound_clip(clip_id);
        if !restored.is_empty() {
            self.selected_clips = restored.iter().copied().collect();
            self.selected_clip = restored.first().copied();
            self.mark_dirty();
            self.status_toast = format!("Decomposed Compound Clip into {} clip(s).", restored.len());
        }
    }

    pub fn load_project_template(&mut self, kind: ProjectTemplateKind) {
        self.stop_playback();
        self.push_undo();
        self.project = kind.build_project();
        self.clear_selection();
        self.selected_scene_group = None;
        self.selected_track = None;
        self.playhead = 0.0;
        self.mark_dirty();
        self.status_toast = format!("Created project from template: {}", kind.label());
    }

    pub fn generate_all_proxies(&mut self) {
        let assets: Vec<_> = self
            .project
            .assets
            .iter()
            .filter(|a| a.kind != MediaKind::Audio)
            .cloned()
            .collect();
        if assets.is_empty() {
            self.status_toast = "No visual media assets to generate proxies for.".into();
            return;
        }
        let count = assets.len();
        for asset in assets {
            self.media_cache.start_proxy_generation_async(asset);
        }
        self.project.use_proxies = true;
        self.mark_dirty();
        self.status_toast = format!("Generating proxies for {count} visual asset(s)...");
    }

    /// J / K / L industry-standard shuttle scrubbing (`dir`: -1 = J reverse/slower, 0 = K stop, +1 = L forward/faster).
    pub fn shuttle_step(&mut self, dir: i32) {
        if dir == 0 {
            self.shuttle_rate = 1.0;
            self.stop_playback();
            self.status_toast = "Shuttle: Paused (K)".into();
            return;
        }
        if !self.is_playing {
            self.shuttle_rate = if dir > 0 { 1.0 } else { -1.0 };
            self.is_playing = true;
            self.last_frame_instant = Instant::now();
            if self.shuttle_rate == 1.0 {
                self.start_audio_from_playhead();
            } else {
                self.audio_player.stop();
            }
        } else if dir > 0 {
            self.shuttle_rate = match self.shuttle_rate {
                r if r < -1.5 => -1.0,
                r if r < 0.0 => 1.0,
                r if r < 1.5 => 2.0,
                r if r < 3.0 => 4.0,
                _ => 4.0,
            };
            if (self.shuttle_rate - 1.0).abs() < 0.01 {
                self.start_audio_from_playhead();
            } else {
                self.audio_player.stop();
            }
        } else {
            self.shuttle_rate = match self.shuttle_rate {
                r if r > 1.5 => 1.0,
                r if r > 0.0 => -1.0,
                r if r > -1.5 => -2.0,
                r if r > -3.0 => -4.0,
                _ => -4.0,
            };
            self.audio_player.stop();
        }
        self.status_toast = format!("Shuttle: {:+.0}x (J/K/L)", self.shuttle_rate);
    }

    /// Plays a brief (~55ms) windowed audio snippet at `time` while scrubbing the timeline playhead.
    pub fn trigger_audio_scrub(&mut self, time: f64) {
        if !self.audio_scrub_enabled || self.is_playing {
            return;
        }
        if (time - self.last_scrub_audio_time).abs() < 0.045 {
            return;
        }
        self.last_scrub_audio_time = time;
        let sr = self.project.sample_rate.max(8000);
        let frames = ((0.055 * sr as f64) as usize).max(256);
        let mut snippet = crate::audio::mix_audio_range(
            &self.project,
            &self.media_cache,
            time.max(0.0),
            frames,
            sr,
        );
        if snippet.iter().all(|s| s.abs() < 1e-4) {
            return;
        }
        // Apply short Hanning fade at edges to avoid scrub clicks
        let edge = (frames / 8).max(16);
        for i in 0..edge {
            let g = i as f32 / edge as f32;
            snippet[i * 2] *= g;
            snippet[i * 2 + 1] *= g;
            let ri = frames - 1 - i;
            snippet[ri * 2] *= g;
            snippet[ri * 2 + 1] *= g;
        }
        self.audio_player.play_pcm(snippet, sr, self.master_volume);
    }

    fn finish_voiceover_import(&mut self, start_t: f64, wav_bytes: Vec<u8>) {
        let id = self.project.alloc_id();
        let name = format!("Voiceover_{}.wav", self.project.assets.len() + 1);
        match self.cache_mut().import_bytes(id, name.clone(), wav_bytes) {
            Ok(asset) => {
                let dur = asset.duration.max(0.2);
                self.push_undo();
                self.project.assets.push(asset);
                let tid = self
                    .project
                    .first_track_of_kind(TrackKind::Audio)
                    .unwrap_or_else(|| self.project.add_track("Voiceover", TrackKind::Audio));
                let cid = self.project.alloc_id();
                let clip = Clip::new(
                    cid,
                    name,
                    start_t,
                    dur,
                    ClipContent::Audio {
                        asset_id: id,
                        audio: AudioProperties::default(),
                    },
                );
                self.project.add_clip_to_track(tid, clip);
                self.select_single_clip(cid);
                self.mark_dirty();
                self.status_toast =
                    format!("Recorded voiceover ({dur:.2}s) at {start_t:.2}s.");
            }
            Err(e) => self.status_toast = format!("Voiceover import failed: {e}"),
        }
    }

    pub fn toggle_voiceover_recording(&mut self) {
        #[cfg(not(target_arch = "wasm32"))]
        {
            if self.voiceover_recorder.active {
                self.stop_playback();
                match self.voiceover_recorder.stop() {
                    Ok((start_t, wav_bytes)) => {
                        self.finish_voiceover_import(start_t, wav_bytes);
                    }
                    Err(e) => {
                        self.status_toast = format!("Voiceover stopped: {e}");
                    }
                }
            } else {
                let ffmpeg = self.media_cache.ffmpeg_path.clone();
                match self
                    .voiceover_recorder
                    .start(self.playhead, ffmpeg.as_deref())
                {
                    Ok(()) => {
                        self.is_playing = true;
                        self.shuttle_rate = 1.0;
                        self.last_frame_instant = Instant::now();
                        self.status_toast =
                            "Recording voiceover from microphone... Click Stop Voiceover when done."
                                .into();
                    }
                    Err(e) => {
                        self.status_toast = format!("Voiceover failed: {e}");
                    }
                }
            }
        }

        #[cfg(target_arch = "wasm32")]
        {
            if self.voiceover_recorder.active {
                self.stop_playback();
                match self.voiceover_recorder.stop_web() {
                    crate::web::BrowserVoiceoverStopOutcome::Stopping => {
                        self.status_toast = "Processing recorded voiceover...".into();
                    }
                    crate::web::BrowserVoiceoverStopOutcome::CancelledBeforeStart => {
                        self.status_toast = "Voiceover recording cancelled.".into();
                    }
                }
            } else if self.voiceover_recorder.is_finalizing() {
                self.status_toast = "Still finishing previous voiceover recording...".into();
            } else {
                let tx = self.web_tx.clone();
                let egui_ctx = self.egui_ctx.clone();
                match self.voiceover_recorder.start_web(self.playhead, move |ev| {
                    let msg = match ev {
                        crate::web::BrowserVoiceoverEvent::Started { session_id } => {
                            WebMessage::VoiceoverStarted { session_id }
                        }
                        crate::web::BrowserVoiceoverEvent::Finished {
                            session_id,
                            start_time,
                            wav_bytes,
                        } => WebMessage::VoiceoverRecorded {
                            session_id,
                            start_time,
                            wav_bytes,
                        },
                        crate::web::BrowserVoiceoverEvent::Error { session_id, error } => {
                            WebMessage::VoiceoverError { session_id, error }
                        }
                    };
                    let _ = tx.send(msg);
                    if let Some(ref ctx) = egui_ctx {
                        ctx.request_repaint();
                    }
                }) {
                    Ok(_) => {
                        self.status_toast = "Requesting microphone access...".into();
                    }
                    Err(e) => {
                        self.status_toast = format!("Voiceover failed: {e}");
                    }
                }
            }
        }
    }

    pub fn toggle_select_clip(&mut self, clip_id: ClipId) {
        if self.selected_clips.contains(&clip_id) {
            self.selected_clips.remove(&clip_id);
            if self.selected_clip == Some(clip_id) {
                self.selected_clip = self.selected_clips.iter().next().copied();
            }
        } else {
            self.selected_clips.insert(clip_id);
            self.selected_clip = Some(clip_id);
            self.selected_scene_group = None;
        }
    }

    pub fn clear_selection(&mut self) {
        self.selected_clips.clear();
        self.selected_clip = None;
    }

    pub fn is_clip_selected(&self, clip_id: ClipId) -> bool {
        self.selected_clip == Some(clip_id) || self.selected_clips.contains(&clip_id)
    }

    pub fn active_selected_clip_ids(&self) -> Vec<ClipId> {
        let mut ids: Vec<ClipId> = self.selected_clips.iter().copied().collect();
        if let Some(primary) = self.selected_clip {
            if !ids.contains(&primary) {
                ids.push(primary);
            }
        }
        ids
    }

    pub fn copy_selected_clips(&mut self) {
        let ids = self.active_selected_clip_ids();
        if ids.is_empty() {
            return;
        }
        let mut copied = Vec::new();
        for cid in ids {
            if let Some((tid, clip)) = self.project.find_clip(cid) {
                copied.push((tid, clip.clone()));
            }
        }
        if !copied.is_empty() {
            let n = copied.len();
            self.clipboard_clips = copied;
            self.status_toast = format!("Copied {n} clip(s) to clipboard.");
        }
    }

    pub fn paste_clipboard_clips(&mut self) {
        if self.clipboard_clips.is_empty() {
            self.status_toast = "Clipboard is empty.".into();
            return;
        }
        self.push_undo();
        let created = self.project.paste_clips(&self.clipboard_clips, self.playhead);
        if !created.is_empty() {
            self.selected_clips = created.iter().copied().collect();
            self.selected_clip = created.first().copied();
            self.selected_scene_group = None;
            self.mark_dirty();
            self.status_toast = format!("Pasted {} clip(s) at playhead.", created.len());
        }
    }

    pub fn duplicate_selected_clips(&mut self) {
        let ids = self.active_selected_clip_ids();
        if ids.is_empty() {
            return;
        }
        self.push_undo();
        let created = self.project.duplicate_clips(&ids, 0.5);
        if !created.is_empty() {
            self.selected_clips = created.iter().copied().collect();
            self.selected_clip = created.first().copied();
            self.selected_scene_group = None;
            self.mark_dirty();
            self.status_toast = format!("Duplicated {} clip(s).", created.len());
        }
    }

    pub fn delete_selected_clips(&mut self, ripple: bool) {
        let ids = self.active_selected_clip_ids();
        if ids.is_empty() {
            return;
        }
        self.push_undo();
        let mut removed = 0usize;
        for cid in ids {
            let ok = if ripple {
                self.project.ripple_delete_clip(cid)
            } else {
                self.project.delete_clip(cid)
            };
            if ok {
                removed += 1;
            }
        }
        self.clear_selection();
        self.mark_dirty();
        self.status_toast = if ripple {
            format!("Ripple-deleted {removed} clip(s).")
        } else {
            format!("Deleted {removed} clip(s).")
        };
    }

    pub fn insert_freeze_frame_for_clip(&mut self, clip_id: ClipId, duration: f64) {
        self.push_undo();
        if let Some(new_id) = self
            .project
            .insert_freeze_frame(clip_id, self.playhead, duration)
        {
            self.select_single_clip(new_id);
            self.mark_dirty();
            self.status_toast = format!("Inserted {:.1}s freeze frame at playhead.", duration);
        } else {
            self.status_toast = "Freeze frames can only be inserted on Video clips.".into();
        }
    }

    pub fn import_subtitles_text(&mut self, label: &str, text: &str) {
        let cues = parse_subtitles(text);
        if cues.is_empty() {
            self.status_toast = format!("No valid SRT/WebVTT subtitle cues found in '{label}'.");
            return;
        }
        self.push_undo();
        let style = self.subtitle_style_preset.text_properties();
        let (_, created) = import_subtitles_into_project(
            &mut self.project,
            &cues,
            "Subtitles",
            &style,
            self.subtitle_time_offset,
        );
        if let Some(&first) = created.first() {
            self.select_single_clip(first);
        }
        self.mark_dirty();
        self.status_toast = format!(
            "Imported {} subtitle cue(s) from '{label}' onto 'Subtitles' track.",
            created.len()
        );
    }

    pub fn export_subtitles_string(&self, as_vtt: bool) -> String {
        let cues = extract_subtitle_cues_from_project(&self.project);
        if as_vtt {
            format_vtt(&cues)
        } else {
            format_srt(&cues)
        }
    }

    pub fn cache_mut(&mut self) -> &mut MediaCache {
        Arc::make_mut(&mut self.media_cache)
    }

    pub fn start_playback(&mut self) {
        let (start_bound, end_bound) = if self.project.has_work_area() {
            self.project.effective_work_area()
        } else {
            (0.0, self.project.total_duration().max(0.1))
        };
        if self.playhead < start_bound - 0.01 || self.playhead >= end_bound - 0.02 {
            self.playhead = start_bound;
        }
        self.is_playing = true;
        self.last_frame_instant = Instant::now();
        self.start_audio_from_playhead();
    }

    pub fn stop_playback(&mut self) {
        if self.mouse_recorder.active {
            self.stop_mouse_tracking();
        }
        if self.drawing_recorder.active {
            self.stop_drawing_recording();
        }
        self.is_playing = false;
        self.audio_player.stop();
    }

    pub fn toggle_playback(&mut self) {
        if self.mouse_recorder.active {
            self.stop_mouse_tracking();
            return;
        }
        if self.drawing_recorder.active {
            self.stop_drawing_recording();
            return;
        }
        if self.voiceover_recorder.active {
            self.toggle_voiceover_recording();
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
        let (range_start, range_end) = if self.project.has_work_area() {
            self.project.effective_work_area()
        } else {
            (0.0, self.project.total_duration())
        };
        let remaining = (range_end - self.playhead).max(0.0);
        if remaining <= 0.02 {
            self.audio_player.stop();
            return;
        }
        let sr = self.project.sample_rate;
        let loop_range = if self.loop_playback {
            Some((range_start, range_end))
        } else {
            None
        };
        self.audio_player.play_streaming(
            self.project.clone(),
            self.media_cache.clone(),
            self.playhead,
            range_end,
            sr,
            self.master_volume,
            loop_range,
        );
    }

    /// Starts real-time mouse-tracking recording for `clip_id`.
    pub fn start_mouse_tracking(&mut self, clip_id: ClipId) {
        if self.drawing_recorder.active {
            self.stop_drawing_recording();
        }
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
        self.chroma_picker_clip = None;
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

    /// Starts live timed drawing recording (in real, slowed-down, or sped-up time) onto a drawing clip.
    /// If `clip_id` is `None`, reuses the selected or active drawing clip at the playhead, or creates a new one.
    pub fn start_drawing_recording(&mut self, clip_id: Option<ClipId>) {
        if self.mouse_recorder.active {
            self.stop_mouse_tracking();
        }
        self.drawing.active_stroke = None;

        let mut created_new = false;
        let target_id = clip_id
            .filter(|&cid| {
                self.project
                    .find_clip(cid)
                    .map(|(_, c)| matches!(c.content, ClipContent::Drawing(_)))
                    .unwrap_or(false)
            })
            .or_else(|| {
                self.selected_clip.filter(|&cid| {
                    self.project
                        .find_clip(cid)
                        .map(|(_, c)| matches!(c.content, ClipContent::Drawing(_)))
                        .unwrap_or(false)
                })
            })
            .or_else(|| {
                let ph = self.playhead;
                self.project.tracks.iter().find_map(|t| {
                    t.clips
                        .iter()
                        .find(|c| {
                            matches!(c.content, ClipContent::Drawing(_)) && c.is_active_at(ph)
                        })
                        .map(|c| c.id)
                })
            })
            .unwrap_or_else(|| {
                created_new = true;
                self.add_drawing_overlay()
            });

        if !created_new {
            self.push_undo();
        }

        let (clip_start, clip_end) = match self.project.find_clip(target_id) {
            Some((_, c)) => (c.start_time, c.end_time()),
            None => return,
        };

        let clear_existing = self.drawing_recorder.clear_existing_on_start;
        if let Some((_, clip)) = self.project.find_clip_mut(target_id) {
            if let ClipContent::Drawing(props) = &mut clip.content {
                props.animate_reveal = true;
                if clear_existing {
                    props.strokes.clear();
                    props.playback_speed = 1.0;
                } else if (props.playback_speed - 1.0).abs() > 1e-6 {
                    props.bake_playback_speed();
                }
            }
        }

        if self.playhead < clip_start || self.playhead >= clip_end - 0.05 {
            self.playhead = clip_start;
        }

        self.selected_clip = Some(target_id);
        self.selected_scene_group = None;
        self.chroma_picker_clip = None;
        self.canvas_mode = CanvasMode::DrawOverlay;
        self.drawing_recorder.active = true;
        self.drawing_recorder.target_clip_id = Some(target_id);
        self.drawing_recorder.recorded_strokes = 0;
        self.drawing_recorder.recorded_points = 0;
        self.drawing_recorder.recorded_ops = 0;
        self.drawing_recorder.countdown_remaining = if self.drawing_recorder.use_countdown {
            3.0
        } else {
            0.0
        };
        self.last_frame_instant = Instant::now();
        self.is_playing = !self.drawing_recorder.use_countdown;
        if self.is_playing && (self.drawing_recorder.record_speed - 1.0).abs() < 0.01 {
            self.start_audio_from_playhead();
        } else {
            self.audio_player.stop();
        }
        self.dirty_preview = true;
        self.status_toast = format!(
            "Recording drawing ({:.2}x)... Draw on preview canvas. Press Space or Stop to finish.",
            self.drawing_recorder.record_speed
        );
    }

    /// Commits any in-progress `active_stroke` onto the target drawing clip.
    pub fn commit_active_drawing_stroke(&mut self) {
        let Some(mut stroke) = self.drawing.active_stroke.take() else {
            return;
        };
        let is_recording = self.drawing_recorder.active;
        let target_draw_id = if is_recording {
            self.drawing_recorder.target_clip_id
        } else {
            None
        }
        .filter(|&cid| {
            self.project
                .find_clip(cid)
                .map(|(_, c)| matches!(c.content, ClipContent::Drawing(_)))
                .unwrap_or(false)
        })
        .or_else(|| {
            self.selected_clip.filter(|&cid| {
                self.project
                    .find_clip(cid)
                    .map(|(_, c)| matches!(c.content, ClipContent::Drawing(_)))
                    .unwrap_or(false)
            })
        })
        .unwrap_or_else(|| self.add_drawing_overlay());

        if !is_recording {
            self.push_undo();
        }

        let playhead = self.playhead;
        if let Some((_, clip)) = self.project.find_clip_mut(target_draw_id) {
            let local_t = (playhead - clip.start_time).max(0.0);
            if is_recording {
                let end_t = local_t.max(
                    stroke
                        .point_times
                        .last()
                        .copied()
                        .unwrap_or(stroke.appear_at),
                );
                if stroke.points.len() == 1 {
                    stroke.points.push(stroke.points[0]);
                    if stroke.point_times.len() == 1 {
                        stroke.point_times.push(end_t);
                    }
                }
                if let ClipContent::Drawing(props) = &mut clip.content {
                    props.animate_reveal = true;
                    props.strokes.push(stroke);
                }
                self.drawing_recorder.recorded_strokes += 1;
                self.drawing_recorder.recorded_ops += 1;
            } else {
                if stroke.points.len() == 1 {
                    stroke.points.push(stroke.points[0]);
                }
                stroke.appear_at = local_t;
                stroke.point_times.clear();
                stroke.disappear_at = None;
                if let ClipContent::Drawing(props) = &mut clip.content {
                    props.strokes.push(stroke);
                }
            }
        }
        self.dirty_preview = true;
    }

    /// Records a timed "Undo Last Stroke" operation at the current playhead during drawing recording.
    pub fn record_drawing_undo_op(&mut self) -> bool {
        if !self.drawing_recorder.active {
            return false;
        }
        let Some(cid) = self.drawing_recorder.target_clip_id else {
            return false;
        };
        let playhead = self.playhead;
        if let Some((_, clip)) = self.project.find_clip_mut(cid) {
            let local_t = (playhead - clip.start_time).max(0.0);
            if let ClipContent::Drawing(props) = &mut clip.content {
                if let Some(stroke) = props
                    .strokes
                    .iter_mut()
                    .rev()
                    .find(|s| s.appear_at <= local_t && s.disappear_at.is_none())
                {
                    stroke.disappear_at = Some(local_t);
                    self.drawing_recorder.recorded_ops += 1;
                    self.dirty_preview = true;
                    return true;
                }
            }
        }
        false
    }

    /// Records a timed "Clear Canvas" operation at the current playhead during drawing recording.
    pub fn record_drawing_clear_op(&mut self) -> usize {
        if !self.drawing_recorder.active {
            return 0;
        }
        let Some(cid) = self.drawing_recorder.target_clip_id else {
            return 0;
        };
        let playhead = self.playhead;
        let mut cleared = 0usize;
        if let Some((_, clip)) = self.project.find_clip_mut(cid) {
            let local_t = (playhead - clip.start_time).max(0.0);
            if let ClipContent::Drawing(props) = &mut clip.content {
                for stroke in &mut props.strokes {
                    if stroke.appear_at <= local_t && stroke.disappear_at.is_none() {
                        stroke.disappear_at = Some(local_t);
                        cleared += 1;
                    }
                }
            }
        }
        if cleared > 0 {
            self.drawing_recorder.recorded_ops += 1;
            self.dirty_preview = true;
        }
        cleared
    }

    pub fn stop_drawing_recording(&mut self) {
        if !self.drawing_recorder.active {
            return;
        }
        if self.drawing.active_stroke.is_some() {
            self.commit_active_drawing_stroke();
        }
        self.drawing_recorder.active = false;
        self.is_playing = false;
        self.audio_player.stop();

        let strokes = self.drawing_recorder.recorded_strokes;
        let ops = self.drawing_recorder.recorded_ops;
        let spd = self.drawing_recorder.record_speed;
        self.status_toast = format!(
            "Drawing recording stopped: recorded {strokes} stroke(s) ({ops} op(s)) at {spd:.2}x."
        );
        self.dirty_preview = true;
    }

    #[cfg(not(target_arch = "wasm32"))]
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

    pub fn import_media_bytes(&mut self, name: String, bytes: Vec<u8>) {
        #[cfg(target_arch = "wasm32")]
        let fallback_bytes = {
            let ext = PathBuf::from(&name)
                .extension()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if crate::media::is_video_container_ext(&ext) || ext == "avi" {
                Some(bytes.clone())
            } else {
                None
            }
        };

        let id = self.project.alloc_id();
        let result = {
            let cache = self.cache_mut();
            cache.import_bytes(id, name.clone(), bytes)
        };
        match result {
            Ok(asset) => {
                let asset_name = asset.name.clone();
                self.project.assets.push(asset);
                self.add_asset_to_timeline(id, self.playhead);
                self.status_toast = format!("Imported '{asset_name}' and added to timeline.");
            }
            Err(e) => {
                #[cfg(target_arch = "wasm32")]
                if let Some(raw_bytes) = fallback_bytes {
                    let tx = self.web_tx.clone();
                    let label = name.clone();
                    self.status_toast = format!("Decoding '{label}' in browser...");
                    wasm_bindgen_futures::spawn_local(async move {
                        match crate::web::decode_video_in_browser(label.clone(), raw_bytes).await {
                            Ok(decoded) => {
                                let _ = tx.send(WebMessage::ImportDecodedVideo(decoded));
                            }
                            Err(err) => {
                                let _ = tx.send(WebMessage::ImportError {
                                    name: label,
                                    error: err,
                                });
                            }
                        }
                    });
                    return;
                }
                self.status_toast = format!("Import error: {e}");
            }
        }
    }

    pub fn load_project_from_bytes(&mut self, label: &str, bytes: &[u8]) {
        if label.to_ascii_lowercase().ends_with(".zip") {
            match import_project_bundle_bytes(bytes) {
                Ok((proj, cache)) => {
                    self.stop_playback();
                    let missing = cache.find_missing_assets(&proj);
                    self.project = proj;
                    self.media_cache = Arc::new(cache);
                    self.missing_media_assets = missing;
                    self.show_relink_dialog = !self.missing_media_assets.is_empty();
                    self.clear_selection();
                    self.selected_scene_group = None;
                    self.chroma_picker_clip = None;
                    self.playhead = 0.0;
                    self.mark_dirty();
                    self.status_toast = format!("Opened bundled project {label}");
                }
                Err(e) => self.status_toast = format!("Bundle open failed: {e}"),
            }
            return;
        }
        match Project::from_json_bytes(bytes) {
            Ok(proj) => {
                self.stop_playback();
                let mut cache = MediaCache::new();
                for a in &proj.assets {
                    let _ = cache.load_asset_into_cache(a);
                }
                let missing = cache.find_missing_assets(&proj);
                self.project = proj;
                self.media_cache = Arc::new(cache);
                self.missing_media_assets = missing;
                self.show_relink_dialog = !self.missing_media_assets.is_empty();
                self.clear_selection();
                self.selected_scene_group = None;
                self.chroma_picker_clip = None;
                self.playhead = 0.0;
                self.mark_dirty();
                if self.missing_media_assets.is_empty() {
                    self.status_toast = format!("Opened {label}");
                } else {
                    self.status_toast = format!(
                        "Opened {label} ({} missing media asset(s) — click Relink).",
                        self.missing_media_assets.len()
                    );
                }
            }
            Err(e) => self.status_toast = format!("Open failed: {e}"),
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

        let mut clip = Clip::new(
            clip_id,
            asset.name,
            start_time.max(0.0),
            asset.duration.max(0.5),
            content,
        );
        clip.transform = transform;
        clip.mouse_track_armed = matches!(clip.content, ClipContent::Image { .. });
        self.project.add_clip_to_track(target_track, clip);
        self.select_single_clip(clip_id);
        self.mark_dirty();
    }

    pub fn add_text_layer(&mut self) {
        self.push_undo();
        let id = self.project.alloc_id();
        let content = ClipContent::Text(TextProperties::default());
        let track_id = self
            .project
            .preferred_video_track_for(&content)
            .unwrap_or_else(|| self.project.add_track("Video Overlay", TrackKind::Video));
        let mut clip = Clip::new(id, "Text Layer", self.playhead, 4.0, content);
        clip.transform = Transform {
            x: 0.5,
            y: 0.18,
            ..Transform::default()
        };
        self.project.add_clip_to_track(track_id, clip);
        self.select_single_clip(id);
        self.mark_dirty();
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
        let clip = Clip::new(id, "Drawing Overlay", self.playhead, 5.0, content);
        self.project.add_clip_to_track(track_id, clip);
        self.select_single_clip(id);
        self.chroma_picker_clip = None;
        self.canvas_mode = CanvasMode::DrawOverlay;
        self.mark_dirty();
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

    pub fn add_sample_greenscreen_video(&mut self) {
        self.push_undo();
        let asset_id = self.project.alloc_id();
        let asset = crate::model::MediaAsset {
            id: asset_id,
            name: "Sample Green-Screen Video".to_string(),
            path: PathBuf::from("<procedural:demo_greenscreen>"),
            kind: MediaKind::ProceduralDemo,
            duration: 6.0,
            width: 1280,
            height: 720,
            fps: 30.0,
            has_audio: false,
            procedural_tag: Some("demo_greenscreen".to_string()),
        };
        self.project.assets.push(asset);

        // Place onto an overlay video track (Video 2 if available) so it composites cleanly over Video 1
        let video_tracks: Vec<u64> = self
            .project
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Video)
            .map(|t| t.id)
            .collect();
        let target_track = video_tracks
            .get(1)
            .copied()
            .or_else(|| video_tracks.first().copied())
            .unwrap_or_else(|| self.project.add_track("Video Overlay", TrackKind::Video));

        let clip_id = self.project.alloc_id();
        let mut clip = Clip::new(
            clip_id,
            "Green-Screen Video (Keyed)",
            self.playhead.max(0.0),
            6.0,
            ClipContent::Video {
                asset_id,
                audio: AudioProperties::default(),
            },
        );
        clip.transform = Transform {
            x: 0.5,
            y: 0.55,
            scale_x: 0.72,
            scale_y: 0.72,
            rotation_deg: 0.0,
            opacity: 1.0,
        };
        clip.chroma_key = ChromaKeyFilter::green_screen();
        self.project.add_clip_to_track(target_track, clip);
        self.select_single_clip(clip_id);
        self.chroma_picker_clip = None;
        self.mark_dirty();
        self.status_toast =
            "Added Sample Green-Screen Video with Chroma Key enabled (tune in Inspector!).".into();
    }

    pub fn add_effect_to_clip(&mut self, clip_id: ClipId, kind: VideoEffectKind) {
        let is_visual = self
            .project
            .find_clip(clip_id)
            .map(|(_, c)| c.is_visual())
            .unwrap_or(false);
        if !is_visual {
            self.status_toast = "Video effects can only be applied to visual clips.".into();
            return;
        }
        self.push_undo();
        let eff_id = self.project.alloc_id();
        if let Some((_, clip)) = self.project.find_clip_mut(clip_id) {
            clip.effects.push(VideoEffect::new(eff_id, kind));
        }
        self.dirty_preview = true;
        self.status_toast = format!("Added '{}' effect to selected clip.", kind.label());
    }

    pub fn apply_effect_preset_to_clip(&mut self, clip_id: ClipId, preset: EffectPreset) {
        let is_visual = self
            .project
            .find_clip(clip_id)
            .map(|(_, c)| c.is_visual())
            .unwrap_or(false);
        if !is_visual {
            self.status_toast = "Effect presets can only be applied to visual clips.".into();
            return;
        }
        self.push_undo();
        let effects = preset.build_effects(&mut || self.project.alloc_id());
        if let Some((_, clip)) = self.project.find_clip_mut(clip_id) {
            clip.effects = effects;
        }
        self.dirty_preview = true;
        self.status_toast = format!("Applied '{}' look preset to selected clip.", preset.label());
    }

    pub fn clear_clip_effects(&mut self, clip_id: ClipId) {
        let had_any = self
            .project
            .find_clip(clip_id)
            .map(|(_, c)| !c.effects.is_empty())
            .unwrap_or(false);
        if !had_any {
            return;
        }
        self.push_undo();
        if let Some((_, clip)) = self.project.find_clip_mut(clip_id) {
            clip.effects.clear();
        }
        self.dirty_preview = true;
        self.status_toast = "Cleared video effects on selected clip.".into();
    }

    fn start_export(&mut self) {
        let mut settings = self.export_settings.clone();
        if settings.format.is_still_image() && settings.snapshot_time.is_none() {
            settings.snapshot_time = Some(self.playhead);
        }
        self.start_export_with_settings(settings);
    }

    fn start_export_with_settings(&mut self, settings: ExportSettings) {
        let (r_start, r_end) = export_time_range(&self.project, &settings);
        let duration = (r_end - r_start).max(0.1);
        let total_frames = ((duration * settings.fps).ceil() as u64).max(1);
        let progress = ExportProgress::new(total_frames, settings.output_path.clone());
        let project_clone = self.project.clone();
        let cache_clone = self.media_cache.clone();
        let fonts_clone = self.fonts.clone();
        let settings_clone = settings.clone();
        let progress_clone = progress.clone();

        #[cfg(not(target_arch = "wasm32"))]
        {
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

        #[cfg(target_arch = "wasm32")]
        {
            self.last_exported_bytes = None;
            if matches!(settings.format, ExportFormat::WebmVp9 | ExportFormat::Mp4H264) {
                progress.set_status("Rendering via browser MediaRecorder / WebCodecs...");
                let tx = self.web_tx.clone();
                let prog_async = progress.clone();
                wasm_bindgen_futures::spawn_local(async move {
                    match crate::web::export_video_via_browser_mediarecorder(
                        project_clone,
                        cache_clone,
                        fonts_clone,
                        settings_clone,
                    )
                    .await
                    {
                        Ok((filename, mime, bytes)) => {
                            prog_async.current_frame.store(
                                prog_async.total_frames.load(std::sync::atomic::Ordering::Relaxed),
                                std::sync::atomic::Ordering::Relaxed,
                            );
                            prog_async.set_status(format!("Export complete: {filename}"));
                            prog_async
                                .finished
                                .store(true, std::sync::atomic::Ordering::SeqCst);
                            let _ = tx.send(WebMessage::BrowserExportReady {
                                filename,
                                mime,
                                bytes,
                            });
                        }
                        Err(err) => {
                            prog_async.set_error(err.clone());
                            prog_async.set_status("Browser export failed.");
                            prog_async
                                .finished
                                .store(true, std::sync::atomic::Ordering::SeqCst);
                            let _ = tx.send(WebMessage::BrowserExportError(err));
                        }
                    }
                });
                self.active_export = Some(progress);
            } else {
                match IncrementalExporter::start(
                    project_clone,
                    cache_clone,
                    fonts_clone,
                    settings_clone,
                    progress_clone,
                ) {
                    Ok(exporter) => {
                        self.web_exporter = Some(exporter);
                    }
                    Err(e) => {
                        self.status_toast = format!("Export error: {e}");
                    }
                }
                self.active_export = Some(progress);
            }
        }
    }

    fn poll_export_queue(&mut self, ctx: &egui::Context) {
        if !self.export_queue_running {
            return;
        }
        // Check if active job has finished
        if let Some(active_idx) = self.export_queue.active_job_idx {
            let finished_state = self.active_export.as_ref().map(|p| {
                (
                    p.is_finished(),
                    p.is_cancelled(),
                    p.error.lock().ok().and_then(|e| e.clone()),
                )
            });
            match finished_state {
                Some((false, _, _)) => {
                    ctx.request_repaint();
                    return;
                }
                Some((true, cancelled, err)) => {
                    if let Some(job) = self.export_queue.jobs.get_mut(active_idx) {
                        job.status = if cancelled {
                            ExportJobStatus::Cancelled
                        } else if let Some(e) = err {
                            ExportJobStatus::Failed(e)
                        } else {
                            ExportJobStatus::Completed
                        };
                    }
                    self.export_queue.active_job_idx = None;
                    if cancelled {
                        self.export_queue_running = false;
                        self.status_toast = "Export queue cancelled.".into();
                        return;
                    }
                }
                None => {
                    self.export_queue.active_job_idx = None;
                }
            }
        }

        // Launch next pending job if any
        if let Some(next_idx) = self.export_queue.next_pending_index() {
            self.export_queue.active_job_idx = Some(next_idx);
            self.export_queue.jobs[next_idx].status = ExportJobStatus::Running;
            let settings = self.export_queue.jobs[next_idx].settings.clone();
            let label = self.export_queue.jobs[next_idx].label.clone();
            self.status_toast = format!("Export Queue: rendering '{label}'...");
            self.start_export_with_settings(settings);
            ctx.request_repaint();
        } else {
            self.export_queue_running = false;
            self.status_toast = "Batch export queue finished!".into();
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn poll_web_tasks(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.web_rx.try_recv() {
            match msg {
                WebMessage::ImportMedia { name, bytes } => {
                    self.import_media_bytes(name, bytes);
                }
                WebMessage::ImportDecodedVideo(decoded) => {
                    let id = self.project.alloc_id();
                    let res = {
                        let cache = self.cache_mut();
                        cache.insert_predecoded_video(
                            id,
                            decoded.name.clone(),
                            decoded.width,
                            decoded.height,
                            decoded.fps,
                            decoded.duration,
                            decoded.frames,
                            decoded.audio,
                        )
                    };
                    match res {
                        Ok(asset) => {
                            let asset_name = asset.name.clone();
                            self.project.assets.push(asset);
                            self.add_asset_to_timeline(id, self.playhead);
                            self.status_toast =
                                format!("Imported '{asset_name}' via browser video decoder.");
                        }
                        Err(e) => {
                            self.status_toast = format!("Import error: {e}");
                        }
                    }
                    ctx.request_repaint();
                }
                WebMessage::ImportError { name, error } => {
                    self.status_toast = format!("Import error for '{name}': {error}");
                    ctx.request_repaint();
                }
                WebMessage::OpenProject { name, bytes } => {
                    self.load_project_from_bytes(&name, &bytes);
                }
                WebMessage::OpenTemplate { name, bytes } => {
                    match ProjectTemplate::from_json_bytes(&bytes) {
                        Ok(tpl) => {
                            self.stop_playback();
                            self.push_undo();
                            self.project = tpl.project;
                            self.clear_selection();
                            self.playhead = 0.0;
                            self.mark_dirty();
                            self.status_toast = format!("Loaded template '{}' ({name}).", tpl.name);
                        }
                        Err(e) => self.status_toast = format!("Template load failed: {e}"),
                    }
                }
                WebMessage::ImportInterchange { name, text } => {
                    self.import_interchange_text(&name, &text);
                }
                WebMessage::LoadCubeLut {
                    clip_id,
                    track_id,
                    effect_idx,
                    text,
                } => {
                    match crate::model::parse_cube_lut(&text) {
                        Ok((name, size, table)) => {
                            self.push_undo();
                            let params = VideoEffectParams::Lut3D {
                                name: name.clone(),
                                size,
                                table,
                            };
                            if let Some(cid) = clip_id {
                                if let Some((_, c)) = self.project.find_clip_mut(cid) {
                                    if let Some(eff) = c.effects.get_mut(effect_idx) {
                                        eff.params = params;
                                    }
                                }
                            } else if let Some(tid) = track_id {
                                if let Some(t) = self.project.tracks.iter_mut().find(|t| t.id == tid) {
                                    if let Some(eff) = t.effects.get_mut(effect_idx) {
                                        eff.params = params;
                                    }
                                }
                            }
                            self.mark_dirty();
                            self.status_toast = format!("Loaded 3D LUT '{name}' ({size}^3).");
                        }
                        Err(e) => self.status_toast = format!("LUT parse failed: {e}"),
                    }
                }
                WebMessage::BrowserExportReady {
                    filename,
                    mime,
                    bytes,
                } => {
                    match crate::web::trigger_browser_download(&filename, &mime, &bytes) {
                        Ok(()) => {
                            self.status_toast = format!("Downloaded {filename}!");
                        }
                        Err(e) => {
                            self.status_toast = format!("Download failed: {e}");
                        }
                    }
                    ctx.request_repaint();
                }
                WebMessage::BrowserExportError(err) => {
                    self.status_toast = format!("Browser export error: {err}");
                    ctx.request_repaint();
                }
                WebMessage::VoiceoverStarted { session_id } => {
                    if self.voiceover_recorder.mark_web_started(session_id, self.playhead) {
                        self.is_playing = true;
                        self.shuttle_rate = 1.0;
                        self.last_frame_instant = Instant::now();
                        self.status_toast =
                            "Recording voiceover from microphone... Click Stop Voiceover when done."
                                .into();
                        ctx.request_repaint();
                    }
                }
                WebMessage::VoiceoverRecorded {
                    session_id,
                    start_time,
                    wav_bytes,
                } => {
                    if self.voiceover_recorder.active
                        && self.voiceover_recorder.session_id == session_id
                    {
                        self.stop_playback();
                    }
                    self.voiceover_recorder.clear_web_session(session_id);
                    self.finish_voiceover_import(start_time, wav_bytes);
                    ctx.request_repaint();
                }
                WebMessage::VoiceoverError { session_id, error } => {
                    let was_active = self.voiceover_recorder.active
                        && self.voiceover_recorder.session_id == session_id;
                    let was_finalizing =
                        self.voiceover_recorder.finalizing_session == Some(session_id);
                    self.voiceover_recorder.clear_web_session(session_id);
                    if was_active {
                        self.stop_playback();
                    }
                    if was_active || was_finalizing {
                        self.status_toast = format!("Voiceover failed: {error}");
                        ctx.request_repaint();
                    }
                }
                WebMessage::ImportSubtitles { name, bytes } => {
                    let text = String::from_utf8_lossy(&bytes);
                    self.import_subtitles_text(&name, &text);
                }
                WebMessage::RelinkAsset {
                    asset_id,
                    name,
                    bytes,
                } => {
                    let mut asset_clone = self.project.get_asset(asset_id).cloned();
                    if let Some(ref mut asset) = asset_clone {
                        let res = self.cache_mut().relink_asset_bytes(asset, name.clone(), bytes);
                        match res {
                            Ok(()) => {
                                if let Some(slot) =
                                    self.project.assets.iter_mut().find(|a| a.id == asset_id)
                                {
                                    *slot = asset.clone();
                                }
                                self.missing_media_assets.retain(|&id| id != asset_id);
                                if self.missing_media_assets.is_empty() {
                                    self.show_relink_dialog = false;
                                }
                                self.mark_dirty();
                                self.status_toast = format!("Relinked '{name}'.");
                            }
                            Err(e) => {
                                self.status_toast = format!("Relink failed: {e}");
                            }
                        }
                    }
                }
            }
        }

        if self.voiceover_recorder.is_busy() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }

        if let Some(mut exporter) = self.web_exporter.take() {
            match exporter.step_for_ms(30) {
                Ok(None) => {
                    self.web_exporter = Some(exporter);
                    ctx.request_repaint();
                }
                Ok(Some(payload)) => {
                    if !payload.bytes.is_empty() {
                        match crate::web::trigger_browser_download(
                            &payload.filename,
                            payload.mime_type,
                            &payload.bytes,
                        ) {
                            Ok(()) => {
                                self.status_toast =
                                    format!("Downloaded {}!", payload.filename);
                            }
                            Err(e) => {
                                self.status_toast = format!("Download failed: {e}");
                            }
                        }
                        self.last_exported_bytes = Some(payload);
                    }
                }
                Err(e) => {
                    self.status_toast = format!("Export failed: {e}");
                }
            }
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped = ctx.input(|i| i.raw.dropped_files.clone());
        for file in dropped {
            if let Some(bytes) = file.bytes {
                let name = if file.name.is_empty() {
                    "dropped_file".to_string()
                } else {
                    file.name
                };
                let lower = name.to_ascii_lowercase();
                if lower.ends_with(".json") || lower.ends_with(".rve") || lower.ends_with(".rve.zip") {
                    self.load_project_from_bytes(&name, &bytes);
                } else if lower.ends_with(".srt") || lower.ends_with(".vtt") {
                    let text = String::from_utf8_lossy(&bytes);
                    self.import_subtitles_text(&name, &text);
                } else {
                    self.import_media_bytes(name, bytes.to_vec());
                }
            } else {
                #[cfg(not(target_arch = "wasm32"))]
                if let Some(path) = file.path {
                    let lower = path.to_string_lossy().to_ascii_lowercase();
                    if lower.ends_with(".srt") || lower.ends_with(".vtt") {
                        match std::fs::read_to_string(&path) {
                            Ok(txt) => {
                                let label = path
                                    .file_name()
                                    .and_then(|s| s.to_str())
                                    .unwrap_or("subtitles");
                                self.import_subtitles_text(label, &txt);
                            }
                            Err(e) => self.status_toast = format!("Subtitle read failed: {e}"),
                        }
                    } else if lower.ends_with(".rve.zip") || lower.ends_with(".json") || lower.ends_with(".rve") {
                        if let Ok(bytes) = std::fs::read(&path) {
                            let label = path.to_string_lossy().to_string();
                            self.load_project_from_bytes(&label, &bytes);
                        }
                    } else {
                        self.import_media_path(path);
                    }
                }
            }
        }
    }

    fn handle_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() {
            return;
        }
        ctx.input(|i| {
            if i.key_pressed(egui::Key::Space) {
                self.toggle_playback();
            }
            if i.key_pressed(egui::Key::Escape) {
                if self.chroma_picker_clip.take().is_some() {
                    self.status_toast = "Cancelled Chroma Key eyedropper.".into();
                }
                if self.mouse_recorder.active {
                    self.stop_mouse_tracking();
                }
                if self.drawing_recorder.active {
                    self.stop_drawing_recording();
                }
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
                let ripple = i.modifiers.shift || self.ripple_edit_mode;
                self.delete_selected_clips(ripple);
            }
            if i.modifiers.command && i.key_pressed(egui::Key::C) {
                self.copy_selected_clips();
            }
            if i.modifiers.command && i.key_pressed(egui::Key::V) {
                self.paste_clipboard_clips();
            }
            if i.modifiers.command && i.key_pressed(egui::Key::D) {
                self.duplicate_selected_clips();
            }
            if i.modifiers.command && i.key_pressed(egui::Key::A) {
                self.selected_clips.clear();
                for t in &self.project.tracks {
                    for c in &t.clips {
                        self.selected_clips.insert(c.id);
                    }
                }
                self.selected_clip = self.selected_clips.iter().next().copied();
                self.status_toast = format!("Selected all {} clip(s).", self.selected_clips.len());
            }
            let marker_key = ShortcutConfig::parse_egui_key(&self.shortcuts.marker_key)
                .unwrap_or(egui::Key::M);
            let work_in_key = ShortcutConfig::parse_egui_key(&self.shortcuts.work_in_key)
                .unwrap_or(egui::Key::I);
            let work_out_key = ShortcutConfig::parse_egui_key(&self.shortcuts.work_out_key)
                .unwrap_or(egui::Key::O);
            let split_key = ShortcutConfig::parse_egui_key(&self.shortcuts.split_key)
                .unwrap_or(egui::Key::S);
            let mouse_rec_key = ShortcutConfig::parse_egui_key(&self.shortcuts.mouse_rec_key)
                .unwrap_or(egui::Key::R);
            let draw_rec_key = ShortcutConfig::parse_egui_key(&self.shortcuts.draw_rec_key)
                .unwrap_or(egui::Key::D);

            if i.key_pressed(marker_key) && !i.modifiers.command && !i.modifiers.alt {
                self.push_undo();
                let n = self.project.markers.len() + 1;
                self.project.add_marker(self.playhead, format!("Marker {n}"), None);
                self.status_toast = format!("Added Marker {n} at {:.2}s.", self.playhead);
            }
            if i.key_pressed(work_in_key) && !i.modifiers.command && !i.modifiers.alt {
                self.push_undo();
                self.project.set_work_area_in(self.playhead);
                self.status_toast = format!("Set Work Area In to {:.2}s.", self.playhead);
            }
            if i.key_pressed(work_out_key) && !i.modifiers.command && !i.modifiers.alt {
                self.push_undo();
                self.project.set_work_area_out(self.playhead);
                self.status_toast = format!("Set Work Area Out to {:.2}s.", self.playhead);
            }
            if i.key_pressed(egui::Key::X) && i.modifiers.alt {
                self.push_undo();
                self.project.clear_work_area();
                self.status_toast = "Cleared In/Out work area.".into();
            }
            if i.key_pressed(split_key) && !i.modifiers.command && !i.modifiers.alt {
                if let Some(cid) = self.selected_clip {
                    self.push_undo();
                    if let Some(new_id) = self.project.split_clip(cid, self.playhead) {
                        self.select_single_clip(new_id);
                        self.mark_dirty();
                        self.status_toast = "Split clip at playhead.".into();
                    }
                }
            }
            if i.key_pressed(mouse_rec_key) && !i.modifiers.command && !i.modifiers.alt {
                if self.mouse_recorder.active {
                    self.stop_mouse_tracking();
                } else if let Some(cid) = self.selected_clip {
                    self.start_mouse_tracking(cid);
                }
            }
            if i.key_pressed(draw_rec_key) && !i.modifiers.command && !i.modifiers.alt {
                if self.drawing_recorder.active {
                    self.stop_drawing_recording();
                } else {
                    self.start_drawing_recording(None);
                }
            }
            if i.modifiers.command && i.key_pressed(egui::Key::Z) {
                if let Some(prev) = self.undo.undo(self.project.clone()) {
                    self.project = prev;
                    self.mark_dirty();
                    self.status_toast = "Undo.".into();
                }
            }
            if i.modifiers.command && i.key_pressed(egui::Key::Y) {
                if let Some(next) = self.undo.redo(self.project.clone()) {
                    self.project = next;
                    self.mark_dirty();
                    self.status_toast = "Redo.".into();
                }
            }
            if i.modifiers.command && i.key_pressed(egui::Key::E) {
                self.show_export_dialog = true;
            }
            if i.modifiers.command && i.key_pressed(egui::Key::K) {
                self.show_command_palette = !self.show_command_palette;
                self.command_palette_query.clear();
            }
            if i.modifiers.command && i.key_pressed(egui::Key::G) {
                self.create_compound_from_selection();
            }
            if i.modifiers.command && i.key_pressed(egui::Key::L) {
                let ids = self.active_selected_clip_ids();
                let any_linked = ids.iter().any(|&cid| {
                    self.project
                        .find_clip(cid)
                        .and_then(|(_, c)| c.linked_group_id)
                        .is_some()
                });
                if any_linked {
                    self.unlink_selected_clips();
                } else {
                    self.link_selected_clips();
                }
            }
            if !i.modifiers.command && !i.modifiers.alt {
                if i.key_pressed(egui::Key::V) {
                    self.timeline_tool = TimelineTool::Select;
                }
                if i.key_pressed(egui::Key::C) {
                    self.timeline_tool = TimelineTool::Razor;
                }
                if i.key_pressed(egui::Key::Y) {
                    self.timeline_tool = TimelineTool::Slip;
                }
                if i.key_pressed(egui::Key::U) {
                    self.timeline_tool = TimelineTool::Slide;
                }
                if i.key_pressed(egui::Key::N) {
                    self.timeline_tool = TimelineTool::Roll;
                }
                if i.key_pressed(egui::Key::Num1) {
                    self.switch_multicam_angle(0);
                }
                if i.key_pressed(egui::Key::Num2) {
                    self.switch_multicam_angle(1);
                }
                if i.key_pressed(egui::Key::Num3) {
                    self.switch_multicam_angle(2);
                }
                if i.key_pressed(egui::Key::Num4) {
                    self.switch_multicam_angle(3);
                }
                if let Some(bk) = ShortcutConfig::parse_egui_key(&self.shortcuts.bypass_fx_key) {
                    if i.key_pressed(bk) {
                        self.bypass_all_effects = !self.bypass_all_effects;
                        self.mark_dirty();
                        self.status_toast = if self.bypass_all_effects {
                            "Global FX Bypass: ON (Raw view)".into()
                        } else {
                            "Global FX Bypass: OFF".into()
                        };
                    }
                }
            }
            if i.key_pressed(egui::Key::J) && !i.modifiers.command && !i.modifiers.alt {
                self.shuttle_step(-1);
            }
            if i.key_pressed(egui::Key::K) && !i.modifiers.command && !i.modifiers.alt {
                self.shuttle_step(0);
            }
            if i.key_pressed(egui::Key::L) && !i.modifiers.command && !i.modifiers.alt {
                self.shuttle_step(1);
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

        if self.drawing_recorder.active && self.drawing_recorder.countdown_remaining > 0.0 {
            self.drawing_recorder.countdown_remaining -= dt;
            if self.drawing_recorder.countdown_remaining <= 0.0 {
                self.drawing_recorder.countdown_remaining = 0.0;
                self.is_playing = true;
                if (self.drawing_recorder.record_speed - 1.0).abs() < 0.01 {
                    self.start_audio_from_playhead();
                }
            }
            ctx.request_repaint();
            return;
        }

        if self.is_playing {
            let speed = if self.mouse_recorder.active {
                self.mouse_recorder.record_speed
            } else if self.drawing_recorder.active {
                self.drawing_recorder.record_speed.clamp(0.05, 16.0)
            } else {
                self.shuttle_rate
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
            } else if self.drawing_recorder.active {
                if let Some(cid) = self.drawing_recorder.target_clip_id {
                    let auto_extend = self.drawing_recorder.auto_extend_clip;
                    let playhead = self.playhead;
                    let mut should_stop_at: Option<f64> = None;
                    if let Some((_, clip)) = self.project.find_clip_mut(cid) {
                        if playhead >= clip.end_time() {
                            if auto_extend {
                                clip.duration = (playhead - clip.start_time + 0.05).max(clip.duration);
                            } else {
                                should_stop_at = Some(clip.end_time());
                            }
                        }
                    }
                    if let Some(end_t) = should_stop_at {
                        self.playhead = end_t;
                        self.stop_drawing_recording();
                    }
                }
            } else if self.voiceover_recorder.is_recording() {
                // Allow playhead to advance freely past the end of the timeline (or on an empty
                // timeline) while narrating a voiceover instead of stopping or looping.
            } else {
                let (start_bound, end_bound) = if self.project.has_work_area() {
                    self.project.effective_work_area()
                } else {
                    (0.0, self.project.total_duration().max(0.1))
                };
                if self.playhead >= end_bound && speed > 0.0 {
                    if self.loop_playback {
                        self.playhead = start_bound;
                        if (speed - 1.0).abs() < 0.01 {
                            self.start_audio_from_playhead();
                        }
                    } else {
                        self.playhead = end_bound;
                        self.shuttle_rate = 1.0;
                        self.stop_playback();
                    }
                } else if self.playhead <= start_bound && speed < 0.0 {
                    if self.loop_playback {
                        self.playhead = end_bound;
                    } else {
                        self.playhead = start_bound;
                        self.shuttle_rate = 1.0;
                        self.stop_playback();
                    }
                }
            }
            ctx.request_repaint();
        }
    }

    fn refresh_preview_texture(
        &mut self,
        ctx: &egui::Context,
        gl: Option<&Arc<eframe::glow::Context>>,
    ) {
        if let Some(gl_ctx) = gl {
            if self.gpu_compositor.enabled {
                self.gpu_compositor.ensure_initialized(gl_ctx);
            }
        }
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

        let opts = RenderOptions {
            use_proxy: self.project.use_proxies,
            bypass_effects: self.bypass_all_effects,
            multicam_grid_preview: self.multicam_grid_preview,
        };
        let render_current = |app: &EditorApp| -> Arc<RgbaFrame> {
            if app.ab_split_enabled {
                let raw = render_frame_with_options(
                    &app.project,
                    &app.media_cache,
                    &app.fonts,
                    app.playhead,
                    out_w,
                    out_h,
                    RenderOptions {
                        bypass_effects: true,
                        ..opts
                    },
                );
                let graded = render_frame_with_options(
                    &app.project,
                    &app.media_cache,
                    &app.fonts,
                    app.playhead,
                    out_w,
                    out_h,
                    RenderOptions {
                        bypass_effects: false,
                        ..opts
                    },
                );
                Arc::new(composite_ab_split(&raw, &graded, app.ab_split_pos))
            } else {
                Arc::new(render_frame_with_options(
                    &app.project,
                    &app.media_cache,
                    &app.fonts,
                    app.playhead,
                    out_w,
                    out_h,
                    opts,
                ))
            }
        };

        let frame_idx = (self.playhead * self.project.fps.max(1.0)).round() as i64;
        let cache_key = (self.project_revision, frame_idx, out_w, out_h);
        let frame = if !self.dirty_preview && !self.ab_split_enabled {
            if let Some(cached) = self.preview_cache.get(cache_key) {
                cached
            } else {
                let mut rendered = render_current(self);
                if let Some(gl_ctx) = gl {
                    if self.gpu_compositor.enabled && self.ab_split_enabled {
                        let u = GpuGradeUniforms {
                            ab_split_x: self.ab_split_pos,
                            ..GpuGradeUniforms::default()
                        };
                        if let Some(gpu_out) =
                            self.gpu_compositor.process_frame_gpu(gl_ctx, &rendered, &u)
                        {
                            rendered = Arc::new(gpu_out);
                        }
                    }
                }
                self.preview_cache.insert(cache_key, rendered.clone());
                rendered
            }
        } else {
            self.project_revision = self.project_revision.wrapping_add(1);
            let new_key = (self.project_revision, frame_idx, out_w, out_h);
            let rendered = render_current(self);
            if !self.ab_split_enabled {
                self.preview_cache.insert(new_key, rendered.clone());
            }
            rendered
        };
        if self.show_video_scopes {
            self.cached_scopes = compute_video_scopes(&frame);
        }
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
            .exact_height(38.0)
            .frame(
                egui::Frame::new()
                    .fill(theme::BG_PANEL)
                    .stroke(egui::Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                    .inner_margin(egui::Margin::symmetric(10, 4)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;

                    ui.label(
                        egui::RichText::new("Rust Video Editor")
                            .strong()
                            .size(14.0)
                            .color(egui::Color32::from_rgb(138, 196, 255)),
                    );
                    ui.separator();

                    // File menu (consolidates New, Demo, Open, Save, Bundle, Templates, Interchange)
                    ui.menu_button("File", |ui| {
                        if ui.button("New Blank Project").clicked() {
                            self.stop_playback();
                            self.push_undo();
                            self.project = Project::default();
                            self.selected_clip = None;
                            self.selected_scene_group = None;
                            self.chroma_picker_clip = None;
                            self.playhead = 0.0;
                            self.dirty_preview = true;
                            self.status_toast = "Created new blank project.".into();
                            ui.close_menu();
                        }
                        if ui.button("Load Interactive Demo").clicked() {
                            self.stop_playback();
                            let mut cache = MediaCache::new();
                            let (proj, sel) = build_demo_project(&mut cache);
                            self.project = proj;
                            self.media_cache = Arc::new(cache);
                            self.selected_clip = sel;
                            self.selected_scene_group = None;
                            self.selected_track = None;
                            self.chroma_picker_clip = None;
                            self.playhead = 0.0;
                            self.dirty_preview = true;
                            self.status_toast = "Loaded interactive demo project.".into();
                            ui.close_menu();
                        }
                        ui.menu_button("Templates", |ui| {
                            ui.label(egui::RichText::new("Built-in Workflows").small().weak());
                            for &kind in ProjectTemplateKind::ALL {
                                if ui.button(kind.label()).clicked() {
                                    self.load_project_template(kind);
                                    ui.close_menu();
                                }
                            }
                            ui.separator();
                            if ui.button("Save Current as Template (.rvet.json)...").clicked() {
                                let tpl = ProjectTemplate::from_project(
                                    self.project.name.clone(),
                                    "Custom reusable editor template",
                                    self.project.clone(),
                                );
                                if let Ok(bytes) = tpl.to_json_bytes() {
                                    #[cfg(not(target_arch = "wasm32"))]
                                    if let Some(path) = rfd::FileDialog::new()
                                        .set_file_name("template.rvet.json")
                                        .add_filter("Project Template", &["json"])
                                        .save_file()
                                    {
                                        if std::fs::write(&path, &bytes).is_ok() {
                                            self.status_toast =
                                                format!("Saved template {}", path.display());
                                        }
                                    }
                                    #[cfg(target_arch = "wasm32")]
                                    {
                                        let _ = crate::web::trigger_browser_download(
                                            "template.rvet.json",
                                            "application/json",
                                            &bytes,
                                        );
                                        self.status_toast = "Downloaded template.rvet.json".into();
                                    }
                                }
                                ui.close_menu();
                            }
                            if ui.button("Load Template (.rvet.json)...").clicked() {
                                #[cfg(not(target_arch = "wasm32"))]
                                if let Some(path) = rfd::FileDialog::new()
                                    .add_filter("Project Template", &["json"])
                                    .pick_file()
                                {
                                    if let Ok(bytes) = std::fs::read(&path) {
                                        match ProjectTemplate::from_json_bytes(&bytes) {
                                            Ok(tpl) => {
                                                self.stop_playback();
                                                self.push_undo();
                                                self.project = tpl.project;
                                                self.clear_selection();
                                                self.playhead = 0.0;
                                                self.mark_dirty();
                                                self.status_toast =
                                                    format!("Loaded template '{}'.", tpl.name);
                                            }
                                            Err(e) => {
                                                self.status_toast =
                                                    format!("Template load failed: {e}")
                                            }
                                        }
                                    }
                                }
                                #[cfg(target_arch = "wasm32")]
                                {
                                    let tx = self.web_tx.clone();
                                    wasm_bindgen_futures::spawn_local(async move {
                                        if let Some(file) = rfd::AsyncFileDialog::new()
                                            .add_filter("Project Template", &["json"])
                                            .pick_file()
                                            .await
                                        {
                                            let name = file.file_name();
                                            let bytes = file.read().await;
                                            let _ =
                                                tx.send(WebMessage::OpenTemplate { name, bytes });
                                        }
                                    });
                                }
                                ui.close_menu();
                            }
                        });
                        ui.separator();
                        if ui.button("Open Project / Bundle...").clicked() {
                            #[cfg(not(target_arch = "wasm32"))]
                            if let Some(path) = rfd::FileDialog::new()
                                .add_filter("Video Editor Project / Bundle", &["json", "rve", "zip"])
                                .pick_file()
                            {
                                let lower = path.to_string_lossy().to_ascii_lowercase();
                                if lower.ends_with(".zip") {
                                    match std::fs::read(&path) {
                                        Ok(bytes) => {
                                            let label = path.display().to_string();
                                            self.load_project_from_bytes(&label, &bytes);
                                        }
                                        Err(e) => self.status_toast = format!("Open failed: {e}"),
                                    }
                                } else {
                                    match Project::load_from_file(&path) {
                                        Ok(proj) => {
                                            self.stop_playback();
                                            let mut cache = MediaCache::new();
                                            for a in &proj.assets {
                                                let _ = cache.load_asset_into_cache(a);
                                            }
                                            let missing = cache.find_missing_assets(&proj);
                                            self.project = proj;
                                            self.media_cache = Arc::new(cache);
                                            self.project_file_path = Some(path.clone());
                                            self.missing_media_assets = missing;
                                            self.show_relink_dialog =
                                                !self.missing_media_assets.is_empty();
                                            self.clear_selection();
                                            self.playhead = 0.0;
                                            self.mark_dirty();
                                            if self.missing_media_assets.is_empty() {
                                                self.status_toast =
                                                    format!("Opened {}", path.display());
                                            } else {
                                                self.status_toast = format!(
                                                    "Opened {} ({} missing media asset(s))",
                                                    path.display(),
                                                    self.missing_media_assets.len()
                                                );
                                            }
                                        }
                                        Err(e) => self.status_toast = format!("Open failed: {e}"),
                                    }
                                }
                            }
                            #[cfg(target_arch = "wasm32")]
                            {
                                let tx = self.web_tx.clone();
                                wasm_bindgen_futures::spawn_local(async move {
                                    if let Some(file) = rfd::AsyncFileDialog::new()
                                        .add_filter(
                                            "Video Editor Project / Bundle",
                                            &["json", "rve", "zip"],
                                        )
                                        .pick_file()
                                        .await
                                    {
                                        let name = file.file_name();
                                        let bytes = file.read().await;
                                        let _ = tx.send(WebMessage::OpenProject { name, bytes });
                                    }
                                });
                            }
                            ui.close_menu();
                        }
                        if ui.button("Save Project (.rve.json)").clicked() {
                            #[cfg(not(target_arch = "wasm32"))]
                            {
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
                                            self.autosave_dirty = false;
                                            let _ = std::fs::remove_file(default_autosave_path());
                                            self.status_toast = format!("Saved {}", path.display());
                                        }
                                        Err(e) => self.status_toast = format!("Save failed: {e}"),
                                    }
                                }
                            }
                            #[cfg(target_arch = "wasm32")]
                            {
                                match self.project.to_json_bytes() {
                                    Ok(bytes) => {
                                        match crate::web::trigger_browser_download(
                                            "project.rve.json",
                                            "application/json",
                                            &bytes,
                                        ) {
                                            Ok(()) => {
                                                self.status_toast =
                                                    "Downloaded project.rve.json".into();
                                            }
                                            Err(e) => {
                                                self.status_toast = format!("Save failed: {e}");
                                            }
                                        }
                                    }
                                    Err(e) => self.status_toast = format!("Save failed: {e}"),
                                }
                            }
                            ui.close_menu();
                        }
                        if ui.button("Export Self-Contained Bundle (.rve.zip)...").clicked() {
                            match export_project_bundle_bytes(&self.project, &self.media_cache) {
                                Ok(bytes) => {
                                    #[cfg(not(target_arch = "wasm32"))]
                                    if let Some(path) = rfd::FileDialog::new()
                                        .set_file_name("project.rve.zip")
                                        .add_filter("Project Bundle (.rve.zip)", &["zip"])
                                        .save_file()
                                    {
                                        match std::fs::write(&path, &bytes) {
                                            Ok(()) => {
                                                self.status_toast = format!(
                                                    "Exported bundle {} ({:.1} KB)",
                                                    path.display(),
                                                    bytes.len() as f64 / 1024.0
                                                );
                                            }
                                            Err(e) => {
                                                self.status_toast =
                                                    format!("Bundle write failed: {e}")
                                            }
                                        }
                                    }
                                    #[cfg(target_arch = "wasm32")]
                                    match crate::web::trigger_browser_download(
                                        "project.rve.zip",
                                        "application/zip",
                                        &bytes,
                                    ) {
                                        Ok(()) => {
                                            self.status_toast = format!(
                                                "Downloaded project.rve.zip ({:.1} KB)",
                                                bytes.len() as f64 / 1024.0
                                            );
                                        }
                                        Err(e) => {
                                            self.status_toast =
                                                format!("Bundle download failed: {e}")
                                        }
                                    }
                                }
                                Err(e) => self.status_toast = format!("Bundle export failed: {e}"),
                            }
                            ui.close_menu();
                        }
                        ui.separator();
                        ui.menu_button("Interchange (EDL / FCPXML / Chapters)", |ui| {
                            if ui.button("Export CMX 3600 EDL (.edl)...").clicked() {
                                let edl = export_edl(&self.project);
                                #[cfg(not(target_arch = "wasm32"))]
                                if let Some(path) = rfd::FileDialog::new()
                                    .set_file_name("timeline.edl")
                                    .add_filter("CMX 3600 EDL", &["edl"])
                                    .save_file()
                                {
                                    if std::fs::write(&path, edl.as_bytes()).is_ok() {
                                        self.status_toast =
                                            format!("Exported EDL to {}", path.display());
                                    }
                                }
                                #[cfg(target_arch = "wasm32")]
                                {
                                    let _ = crate::web::trigger_browser_download(
                                        "timeline.edl",
                                        "text/plain",
                                        edl.as_bytes(),
                                    );
                                    self.status_toast = "Downloaded timeline.edl".into();
                                }
                                ui.close_menu();
                            }
                            if ui.button("Export FCPXML 1.9 (.fcpxml)...").clicked() {
                                let xml = export_fcpxml(&self.project);
                                #[cfg(not(target_arch = "wasm32"))]
                                if let Some(path) = rfd::FileDialog::new()
                                    .set_file_name("timeline.fcpxml")
                                    .add_filter("Final Cut Pro XML", &["fcpxml", "xml"])
                                    .save_file()
                                {
                                    if std::fs::write(&path, xml.as_bytes()).is_ok() {
                                        self.status_toast =
                                            format!("Exported FCPXML to {}", path.display());
                                    }
                                }
                                #[cfg(target_arch = "wasm32")]
                                {
                                    let _ = crate::web::trigger_browser_download(
                                        "timeline.fcpxml",
                                        "application/xml",
                                        xml.as_bytes(),
                                    );
                                    self.status_toast = "Downloaded timeline.fcpxml".into();
                                }
                                ui.close_menu();
                            }
                            if ui.button("Import EDL / FCPXML...").clicked() {
                                #[cfg(not(target_arch = "wasm32"))]
                                if let Some(path) = rfd::FileDialog::new()
                                    .add_filter(
                                        "NLE Interchange (EDL / FCPXML)",
                                        &["edl", "fcpxml", "xml"],
                                    )
                                    .pick_file()
                                {
                                    if let Ok(text) = std::fs::read_to_string(&path) {
                                        let lbl = path.display().to_string();
                                        self.import_interchange_text(&lbl, &text);
                                    }
                                }
                                #[cfg(target_arch = "wasm32")]
                                {
                                    let tx = self.web_tx.clone();
                                    wasm_bindgen_futures::spawn_local(async move {
                                        if let Some(file) = rfd::AsyncFileDialog::new()
                                            .add_filter("NLE Interchange", &["edl", "fcpxml", "xml"])
                                            .pick_file()
                                            .await
                                        {
                                            let name = file.file_name();
                                            let bytes = file.read().await;
                                            let text = String::from_utf8_lossy(&bytes).into_owned();
                                            let _ = tx
                                                .send(WebMessage::ImportInterchange { name, text });
                                        }
                                    });
                                }
                                ui.close_menu();
                            }
                            ui.separator();
                            if ui.button("Export YouTube Chapters (.txt)...").clicked() {
                                let ch = export_chapters_youtube(&self.project);
                                #[cfg(not(target_arch = "wasm32"))]
                                if let Some(path) = rfd::FileDialog::new()
                                    .set_file_name("chapters.txt")
                                    .add_filter("Text File", &["txt"])
                                    .save_file()
                                {
                                    if std::fs::write(&path, ch.as_bytes()).is_ok() {
                                        self.status_toast = format!(
                                            "Exported YouTube chapters to {}",
                                            path.display()
                                        );
                                    }
                                }
                                #[cfg(target_arch = "wasm32")]
                                {
                                    let _ = crate::web::trigger_browser_download(
                                        "chapters.txt",
                                        "text/plain",
                                        ch.as_bytes(),
                                    );
                                    self.status_toast = "Downloaded chapters.txt".into();
                                }
                                ui.close_menu();
                            }
                            if ui.button("Export FFmpeg Chapters Metadata...").clicked() {
                                let meta = export_ffmpeg_chapters_metadata(&self.project);
                                #[cfg(not(target_arch = "wasm32"))]
                                if let Some(path) = rfd::FileDialog::new()
                                    .set_file_name("ffmetadata_chapters.txt")
                                    .add_filter("FFMETADATA", &["txt", "ffmeta"])
                                    .save_file()
                                {
                                    if std::fs::write(&path, meta.as_bytes()).is_ok() {
                                        self.status_toast = format!(
                                            "Exported FFmpeg chapters to {}",
                                            path.display()
                                        );
                                    }
                                }
                                #[cfg(target_arch = "wasm32")]
                                {
                                    let _ = crate::web::trigger_browser_download(
                                        "ffmetadata_chapters.txt",
                                        "text/plain",
                                        meta.as_bytes(),
                                    );
                                    self.status_toast = "Downloaded ffmetadata_chapters.txt".into();
                                }
                                ui.close_menu();
                            }
                        });
                        ui.separator();
                        if ui.button("Export Video & Audio... (Ctrl+E)").clicked() {
                            self.show_export_dialog = true;
                            ui.close_menu();
                        }
                    });

                    // Edit menu (Sequence-level actions & shortcuts)
                    ui.menu_button("Edit", |ui| {
                        if ui
                            .add_enabled(self.undo.can_undo(), egui::Button::new("Undo (Ctrl+Z)"))
                            .clicked()
                        {
                            if let Some(prev) = self.undo.undo(self.project.clone()) {
                                self.project = prev;
                                self.dirty_preview = true;
                            }
                            ui.close_menu();
                        }
                        if ui
                            .add_enabled(self.undo.can_redo(), egui::Button::new("Redo (Ctrl+Y)"))
                            .clicked()
                        {
                            if let Some(next) = self.undo.redo(self.project.clone()) {
                                self.project = next;
                                self.dirty_preview = true;
                            }
                            ui.close_menu();
                        }
                        ui.separator();
                        ui.menu_button("Auto-Reframe Sequence", |ui| {
                            for &aspect in ReframeTargetAspect::ALL {
                                if ui.button(aspect.label()).clicked() {
                                    self.run_auto_reframe_project(aspect);
                                    ui.close_menu();
                                }
                            }
                        });
                        if ui.button("Generate Proxies for All Media").clicked() {
                            self.generate_all_proxies();
                            ui.close_menu();
                        }
                        ui.separator();
                        if ui.button("Command Palette... (Ctrl+K)").clicked() {
                            self.show_command_palette = true;
                            self.command_palette_query.clear();
                            ui.close_menu();
                        }
                        if ui.button("Keyboard Shortcuts...").clicked() {
                            self.show_shortcuts_modal = true;
                            ui.close_menu();
                        }
                    });

                    // View menu (Workspace layouts & tool windows)
                    ui.menu_button("View", |ui| {
                        ui.label(egui::RichText::new("Workspace Layout").small().weak());
                        for &lay in WorkspaceLayout::ALL {
                            if ui
                                .selectable_label(self.workspace_layout == lay, lay.label())
                                .clicked()
                            {
                                self.apply_workspace_layout(lay);
                                ui.close_menu();
                            }
                        }
                        ui.separator();
                        if ui
                            .checkbox(&mut self.show_audio_mixer, "Audio Mixer Console")
                            .changed()
                        {
                            ui.close_menu();
                        }
                        if ui
                            .checkbox(&mut self.show_video_scopes, "Video Scopes Monitor")
                            .changed()
                        {
                            self.dirty_preview = true;
                            ui.close_menu();
                        }
                        if ui
                            .checkbox(&mut self.gpu_compositor.enabled, "GPU Shader Compositor")
                            .changed()
                        {
                            self.mark_dirty();
                            ui.close_menu();
                        }
                    });

                    ui.separator();

                    // High-frequency quick controls only
                    if ui
                        .add_enabled(self.undo.can_undo(), egui::Button::new("Undo").small())
                        .on_hover_text("Undo (Ctrl+Z)")
                        .clicked()
                    {
                        if let Some(prev) = self.undo.undo(self.project.clone()) {
                            self.project = prev;
                            self.dirty_preview = true;
                        }
                    }
                    if ui
                        .add_enabled(self.undo.can_redo(), egui::Button::new("Redo").small())
                        .on_hover_text("Redo (Ctrl+Y)")
                        .clicked()
                    {
                        if let Some(next) = self.undo.redo(self.project.clone()) {
                            self.project = next;
                            self.dirty_preview = true;
                        }
                    }

                    ui.separator();

                    egui::ComboBox::from_id_salt("project_res_combo")
                        .selected_text(format!("{}×{}", self.project.width, self.project.height))
                        .width(96.0)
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

                    if theme::pill_toggle(ui, self.show_audio_mixer, "Mixer")
                        .on_hover_text("Toggle Multi-Track Audio Mixer Console & Master Bus")
                        .clicked()
                    {
                        self.show_audio_mixer = !self.show_audio_mixer;
                    }

                    if !self.missing_media_assets.is_empty() {
                        let relink_btn = egui::Button::new(
                            egui::RichText::new(format!(
                                "Relink ({})",
                                self.missing_media_assets.len()
                            ))
                            .small()
                            .strong()
                            .color(egui::Color32::from_rgb(255, 200, 105)),
                        )
                        .fill(egui::Color32::from_rgb(76, 52, 20))
                        .stroke(egui::Stroke::new(1.0_f32, theme::ACCENT_AMBER));
                        if ui.add(relink_btn).clicked() {
                            self.show_relink_dialog = true;
                        }
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::primary_button(ui, "  Export  ")
                            .on_hover_text("Export Video & Audio (Ctrl+E)")
                            .clicked()
                        {
                            self.show_export_dialog = true;
                        }
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new("Search Commands  Ctrl+K")
                                        .small()
                                        .color(theme::TEXT_SECONDARY),
                                )
                                .fill(theme::BG_APP)
                                .stroke(egui::Stroke::new(1.0_f32, theme::BORDER_SUBTLE)),
                            )
                            .on_hover_text("Open searchable Command Palette (Ctrl+K)")
                            .clicked()
                        {
                            self.show_command_palette = true;
                            self.command_palette_query.clear();
                        }
                    });
                });
            });
    }

    fn show_status_bar(&self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(22.0)
            .frame(
                egui::Frame::new()
                    .fill(theme::BG_APP)
                    .stroke(egui::Stroke::new(1.0_f32, theme::BORDER_SUBTLE))
                    .inner_margin(egui::Margin::symmetric(10, 2)),
            )
            .show(ctx, |ui| {
                ui.horizontal_centered(|ui| {
                    ui.label(
                        egui::RichText::new(&self.status_toast)
                            .small()
                            .color(theme::TEXT_SECONDARY),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let gpu_tag = match &self.gpu_compositor.status {
                            crate::gpu_compositor::GpuCompositorStatus::Available { .. }
                                if self.gpu_compositor.enabled =>
                            {
                                "GPU"
                            }
                            _ => "CPU",
                        };
                        ui.label(
                            egui::RichText::new(format!(
                                "{}×{}  {:.0}fps  |  {}  |  Tool: {}  |  Layout: {}",
                                self.project.width,
                                self.project.height,
                                self.project.fps,
                                gpu_tag,
                                self.timeline_tool.label(),
                                self.workspace_layout.label(),
                            ))
                            .small()
                            .monospace()
                            .color(theme::TEXT_MUTED),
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
        egui::Window::new("Export Video & Audio")
            .open(&mut open)
            .resizable(true)
            .collapsible(false)
            .default_width(560.0)
            .min_width(490.0)
            .show(ctx, |ui| {
                let is_running = self
                    .active_export
                    .as_ref()
                    .map(|p| !p.is_finished())
                    .unwrap_or(false);

                egui::ScrollArea::vertical()
                    .id_salt("export_dialog_scroll")
                    .max_height(470.0)
                    .show(ui, |ui| {
                ui.add_enabled_ui(!is_running, |ui| {
                    // 1. One-click platform / delivery presets
                    ui.label(
                        egui::RichText::new("Quick Delivery Presets")
                            .strong()
                            .color(egui::Color32::from_rgb(130, 210, 255)),
                    );
                    ui.horizontal_wrapped(|ui| {
                        let has_ff = self.media_cache.has_ffmpeg();
                        let is_wasm = cfg!(target_arch = "wasm32");
                        for &preset in ExportDeliveryPreset::ALL {
                            if ui.small_button(preset.label()).clicked() {
                                preset.apply_to(&mut self.export_settings, has_ff, is_wasm);
                                if self.export_settings.format.is_still_image() {
                                    self.export_settings.snapshot_time = Some(self.playhead);
                                }
                            }
                        }
                    });

                    ui.add_space(6.0);
                    ui.separator();
                    ui.label(egui::RichText::new("Format & Video Settings").strong());
                    ui.add_space(4.0);

                    let is_audio_only = self.export_settings.format.is_audio_only();
                    let is_still = self.export_settings.format.is_still_image();
                    let is_gif = self.export_settings.format == ExportFormat::AnimatedGif;

                    egui::Grid::new("export_grid")
                        .num_columns(2)
                        .spacing([12.0, 7.0])
                        .show(ui, |ui| {
                            ui.label("Container / Codec:");
                            #[cfg(not(target_arch = "wasm32"))]
                            egui::ComboBox::from_id_salt("export_format_combo")
                                .selected_text(self.export_settings.format.label())
                                .width(310.0)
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
                                            if fmt.is_still_image() {
                                                self.export_settings.snapshot_time =
                                                    Some(self.playhead);
                                            }
                                        }
                                    }
                                });
                            #[cfg(target_arch = "wasm32")]
                            egui::ComboBox::from_id_salt("export_format_combo")
                                .selected_text(self.export_settings.format.web_label())
                                .width(310.0)
                                .show_ui(ui, |ui| {
                                    for &fmt in ExportFormat::WEB_SUPPORTED {
                                        if ui
                                            .selectable_value(
                                                &mut self.export_settings.format,
                                                fmt,
                                                fmt.web_label(),
                                            )
                                            .clicked()
                                        {
                                            self.export_settings.output_path = self
                                                .export_settings
                                                .output_path
                                                .with_extension(fmt.web_extension());
                                            if fmt.is_still_image() {
                                                self.export_settings.snapshot_time =
                                                    Some(self.playhead);
                                            }
                                        }
                                    }
                                });
                            ui.end_row();

                            if !is_audio_only {
                                ui.label("Resolution Preset:");
                                egui::ComboBox::from_id_salt("export_res_preset")
                                    .selected_text(self.export_settings.preset.label())
                                    .width(310.0)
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
                                        egui::RichText::new("(scales overlays cleanly)")
                                            .small()
                                            .weak(),
                                    );
                                });
                                ui.end_row();
                            }

                            if is_still {
                                ui.label("Snapshot Time:");
                                ui.horizontal(|ui| {
                                    let mut snap_t =
                                        self.export_settings.snapshot_time.unwrap_or(self.playhead);
                                    if ui
                                        .add(
                                            egui::DragValue::new(&mut snap_t)
                                                .speed(0.05)
                                                .range(0.0..=self.project.total_duration().max(1.0))
                                                .suffix("s"),
                                        )
                                        .changed()
                                    {
                                        self.export_settings.snapshot_time = Some(snap_t);
                                    }
                                    if ui.small_button("Use Playhead").clicked() {
                                        self.export_settings.snapshot_time = Some(self.playhead);
                                    }
                                });
                                ui.end_row();
                            } else if !is_audio_only {
                                ui.label("Frame Rate (FPS):");
                                ui.horizontal_wrapped(|ui| {
                                    for fps in [12.0, 15.0, 24.0, 25.0, 30.0, 50.0, 60.0] {
                                        ui.selectable_value(
                                            &mut self.export_settings.fps,
                                            fps,
                                            format!("{fps:.0}"),
                                        );
                                    }
                                });
                                ui.end_row();
                            }

                            if !is_audio_only
                                && !matches!(
                                    self.export_settings.format,
                                    ExportFormat::PngSequence
                                        | ExportFormat::StillPng
                                        | ExportFormat::Y4mRaw
                                        | ExportFormat::MovProRes
                                        | ExportFormat::AnimatedGif
                                )
                            {
                                if self.export_settings.format.requires_ffmpeg()
                                    || (cfg!(target_arch = "wasm32")
                                        && matches!(
                                            self.export_settings.format,
                                            ExportFormat::Mp4H264 | ExportFormat::WebmVp9
                                        ))
                                {
                                    ui.label("Rate Control:");
                                    ui.horizontal(|ui| {
                                        ui.selectable_value(
                                            &mut self.export_settings.rate_control,
                                            RateControlMode::QualityCrf,
                                            "Constant Quality",
                                        );
                                        ui.selectable_value(
                                            &mut self.export_settings.rate_control,
                                            RateControlMode::TargetBitrate,
                                            "Target Bitrate",
                                        );
                                    });
                                    ui.end_row();
                                }

                                if self.export_settings.rate_control
                                    == RateControlMode::TargetBitrate
                                    && (self.export_settings.format.requires_ffmpeg()
                                        || cfg!(target_arch = "wasm32"))
                                {
                                    ui.label("Video Bitrate:");
                                    ui.horizontal(|ui| {
                                        ui.add(
                                            egui::Slider::new(
                                                &mut self.export_settings.video_bitrate_kbps,
                                                500..=60_000,
                                            )
                                            .logarithmic(true)
                                            .suffix(" kbps"),
                                        );
                                    });
                                    ui.end_row();
                                } else {
                                    ui.label("Quality:");
                                    ui.add(
                                        egui::Slider::new(
                                            &mut self.export_settings.quality,
                                            20..=100,
                                        )
                                        .suffix("%"),
                                    );
                                    ui.end_row();
                                }

                                #[cfg(not(target_arch = "wasm32"))]
                                if self.export_settings.format.requires_ffmpeg() {
                                    ui.label("Encoder Speed:");
                                    egui::ComboBox::from_id_salt("export_enc_preset")
                                        .selected_text(self.export_settings.encoder_preset.label())
                                        .width(210.0)
                                        .show_ui(ui, |ui| {
                                            for &p in EncoderSpeedPreset::ALL {
                                                ui.selectable_value(
                                                    &mut self.export_settings.encoder_preset,
                                                    p,
                                                    p.label(),
                                                );
                                            }
                                        });
                                    ui.end_row();
                                }
                            }

                            if is_gif {
                                ui.label("GIF Options:");
                                ui.horizontal(|ui| {
                                    ui.checkbox(&mut self.export_settings.gif_loop, "Loop Infinitely");
                                    ui.label("Speed:");
                                    ui.add(
                                        egui::Slider::new(&mut self.export_settings.gif_speed, 1..=30)
                                            .show_value(true),
                                    )
                                    .on_hover_text("1 = highest color quality (slowest), 30 = fastest");
                                });
                                ui.end_row();
                            }

                            if !is_still {
                                ui.label("Export Range:");
                                ui.horizontal(|ui| {
                                    let has_wa = self.project.has_work_area();
                                    ui.add_enabled(
                                        has_wa,
                                        egui::Checkbox::new(
                                            &mut self.export_settings.export_work_area_only,
                                            "Export Work Area Only (I/O)",
                                        ),
                                    );
                                    if has_wa {
                                        let (ws, we) = self.project.effective_work_area();
                                        ui.label(
                                            egui::RichText::new(format!("{ws:.2}s – {we:.2}s"))
                                                .small()
                                                .color(egui::Color32::from_rgb(130, 215, 255)),
                                        );
                                    } else {
                                        ui.label(
                                            egui::RichText::new("(press I / O on timeline)")
                                                .small()
                                                .weak(),
                                        );
                                    }
                                });
                                ui.end_row();
                            }

                            #[cfg(not(target_arch = "wasm32"))]
                            ui.label("Output Path:");
                            #[cfg(target_arch = "wasm32")]
                            ui.label("Output Filename:");
                            ui.horizontal(|ui| {
                                let mut path_str = self
                                    .export_settings
                                    .output_path
                                    .to_string_lossy()
                                    .to_string();
                                if ui
                                    .add(
                                        egui::TextEdit::singleline(&mut path_str)
                                            .desired_width(235.0),
                                    )
                                    .changed()
                                {
                                    self.export_settings.output_path = PathBuf::from(path_str);
                                }
                                #[cfg(not(target_arch = "wasm32"))]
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

                    // 2. Audio Encoding & Mastering Options
                    if self.export_settings.format.supports_audio() {
                        ui.add_space(4.0);
                        egui::CollapsingHeader::new(
                            egui::RichText::new("Audio Settings (Sample Rate, Channels, Bitrate & Loudness)")
                                .strong(),
                        )
                        .default_open(is_audio_only)
                        .show(ui, |ui| {
                            egui::Grid::new("export_audio_grid")
                                .num_columns(2)
                                .spacing([12.0, 6.0])
                                .show(ui, |ui| {
                                    if !is_audio_only {
                                        ui.label("Include Audio:");
                                        ui.checkbox(
                                            &mut self.export_settings.include_audio,
                                            "Mix audio tracks",
                                        );
                                        ui.end_row();
                                    }
                                    if is_audio_only || self.export_settings.include_audio {
                                        ui.label("Sample Rate:");
                                        ui.horizontal(|ui| {
                                            ui.selectable_value(
                                                &mut self.export_settings.audio_sample_rate,
                                                0,
                                                format!("Project ({} Hz)", self.project.sample_rate),
                                            );
                                            ui.selectable_value(
                                                &mut self.export_settings.audio_sample_rate,
                                                44_100,
                                                "44.1 kHz",
                                            );
                                            ui.selectable_value(
                                                &mut self.export_settings.audio_sample_rate,
                                                48_000,
                                                "48 kHz",
                                            );
                                        });
                                        ui.end_row();

                                        ui.label("Channels:");
                                        ui.horizontal(|ui| {
                                            ui.selectable_value(
                                                &mut self.export_settings.audio_channels,
                                                AudioChannelLayout::Stereo,
                                                AudioChannelLayout::Stereo.label(),
                                            );
                                            ui.selectable_value(
                                                &mut self.export_settings.audio_channels,
                                                AudioChannelLayout::Mono,
                                                AudioChannelLayout::Mono.label(),
                                            );
                                        });
                                        ui.end_row();

                                        if self.export_settings.format.requires_ffmpeg()
                                            && !matches!(
                                                self.export_settings.format,
                                                ExportFormat::MovProRes
                                                    | ExportFormat::MkvH264
                                                    | ExportFormat::FlacAudio
                                            )
                                        {
                                            ui.label("Audio Bitrate:");
                                            ui.horizontal(|ui| {
                                                for kbps in [96u32, 128, 192, 256, 320] {
                                                    ui.selectable_value(
                                                        &mut self.export_settings.audio_bitrate_kbps,
                                                        kbps,
                                                        format!("{kbps}k"),
                                                    );
                                                }
                                            });
                                            ui.end_row();
                                        }

                                        ui.label("Master Loudness:");
                                        ui.horizontal_wrapped(|ui| {
                                            ui.selectable_value(
                                                &mut self.export_settings.audio_normalize_lufs,
                                                None,
                                                "Off",
                                            );
                                            ui.selectable_value(
                                                &mut self.export_settings.audio_normalize_lufs,
                                                Some(-14.0),
                                                "-14 LUFS (Streaming)",
                                            );
                                            ui.selectable_value(
                                                &mut self.export_settings.audio_normalize_lufs,
                                                Some(-16.0),
                                                "-16 LUFS (Podcast)",
                                            );
                                            ui.selectable_value(
                                                &mut self.export_settings.audio_normalize_lufs,
                                                Some(-23.0),
                                                "-23 LUFS (Broadcast)",
                                            );
                                        });
                                        ui.end_row();
                                    }
                                });
                        });
                    }

                    // 3. Burn-in Overlays, Subtitle Sidecar & Container Metadata
                    ui.add_space(4.0);
                    egui::CollapsingHeader::new(
                        egui::RichText::new("Overlays, Subtitles Sidecar & Metadata").strong(),
                    )
                    .default_open(
                        self.export_settings.burn_timecode
                            || !self.export_settings.watermark_text.is_empty()
                            || self.export_settings.export_subtitles_sidecar,
                    )
                    .show(ui, |ui| {
                        egui::Grid::new("export_extra_grid")
                            .num_columns(2)
                            .spacing([12.0, 6.0])
                            .show(ui, |ui| {
                                if !is_audio_only {
                                    ui.label("Timecode Burn-In:");
                                    ui.checkbox(
                                        &mut self.export_settings.burn_timecode,
                                        "Burn HH:MM:SS:FF review timecode stamp",
                                    );
                                    ui.end_row();

                                    ui.label("Corner Watermark:");
                                    ui.add(
                                        egui::TextEdit::singleline(
                                            &mut self.export_settings.watermark_text,
                                        )
                                        .hint_text("e.g. DRAFT — INTERNAL REVIEW")
                                        .desired_width(250.0),
                                    );
                                    ui.end_row();
                                }

                                if !is_still {
                                    ui.label("Subtitles Sidecar:");
                                    ui.checkbox(
                                        &mut self.export_settings.export_subtitles_sidecar,
                                        "Also export matching .srt sidecar file",
                                    );
                                    ui.end_row();
                                }

                                ui.label("Metadata Title:");
                                ui.add(
                                    egui::TextEdit::singleline(
                                        &mut self.export_settings.metadata_title,
                                    )
                                    .hint_text("Optional container title tag")
                                    .desired_width(250.0),
                                );
                                ui.end_row();

                                ui.label("Metadata Author:");
                                ui.add(
                                    egui::TextEdit::singleline(
                                        &mut self.export_settings.metadata_author,
                                    )
                                    .hint_text("Optional creator / artist tag")
                                    .desired_width(250.0),
                                );
                                ui.end_row();
                            });
                    });

                    #[cfg(not(target_arch = "wasm32"))]
                    if self.export_settings.format.requires_ffmpeg()
                        && !self.media_cache.has_ffmpeg()
                    {
                        ui.add_space(6.0);
                        ui.colored_label(
                            egui::Color32::from_rgb(255, 190, 80),
                            "Note: ffmpeg was not found in PATH. Install ffmpeg for MP4/HEVC/WebM/MOV/ProRes/MKV/MP3/FLAC, or pick built-in AVI, Y4M, GIF, PNG/JPEG Sequence, WAV, or Still Snapshot.",
                        );
                    }
                    #[cfg(target_arch = "wasm32")]
                    {
                        ui.add_space(6.0);
                        ui.label(
                            egui::RichText::new(
                                "Rendered directly in your browser (WebAssembly) and downloaded automatically when finished.",
                            )
                            .small()
                            .weak(),
                        );
                    }
                });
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
                            self.export_queue_running = false;
                            self.start_export();
                        }
                        if ui
                            .button("+ Add to Queue")
                            .on_hover_text("Add current export configuration to the batch queue")
                            .clicked()
                        {
                            let s = self.export_settings.clone();
                            let label = format!(
                                "{}x{} {}fps ({})",
                                s.width,
                                s.height,
                                s.fps.round(),
                                s.format.extension().to_uppercase()
                            );
                            self.export_queue.push(label, s);
                        }
                        if ui
                            .small_button("+ 16:9 & 9:16")
                            .on_hover_text("Quickly queue both 1080p Landscape and Vertical 9:16 exports")
                            .clicked()
                        {
                            let base_ext = if cfg!(target_arch = "wasm32") {
                                self.export_settings.format.web_extension()
                            } else {
                                self.export_settings.format.extension()
                            };
                            let mut s1 = self.export_settings.clone();
                            s1.preset = ResolutionPreset::FullHd1080p;
                            s1.width = 1920;
                            s1.height = 1080;
                            s1.output_path = PathBuf::from(format!("export_16x9_1080p.{base_ext}"));
                            self.export_queue.push("1080p 16:9", s1);

                            let mut s2 = self.export_settings.clone();
                            s2.preset = ResolutionPreset::Vertical1080x1920;
                            s2.width = 1080;
                            s2.height = 1920;
                            s2.output_path = PathBuf::from(format!("export_9x16_vertical.{base_ext}"));
                            self.export_queue.push("1080x1920 Vertical 9:16", s2);
                        }
                        #[cfg(target_arch = "wasm32")]
                        if let Some(exported) = &self.last_exported_bytes {
                            if !exported.bytes.is_empty() && ui.button("Download Again").clicked() {
                                let _ = crate::web::trigger_browser_download(
                                    &exported.filename,
                                    exported.mime_type,
                                    &exported.bytes,
                                );
                            }
                        }
                    }
                    let (r_start, r_end) = export_time_range(&self.project, &self.export_settings);
                    let r_dur = (r_end - r_start).max(0.1);
                    let est_mb = estimate_export_size_mb(&self.project, &self.export_settings);
                    ui.label(
                        egui::RichText::new(format!(
                            "{:.2}s ({} f) • Est ~{:.1} MB",
                            r_dur,
                            if self.export_settings.format.is_still_image() {
                                1
                            } else {
                                (r_dur * self.export_settings.fps).ceil() as u64
                            },
                            est_mb
                        ))
                        .small(),
                    );
                });

                // Batch Export Queue section
                if !self.export_queue.jobs.is_empty() {
                    ui.add_space(6.0);
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(format!(
                                "Batch Export Queue ({} job(s))",
                                self.export_queue.jobs.len()
                            ))
                            .strong(),
                        );
                        if !self.export_queue_running && !is_running && self.export_queue.has_pending() {
                            if ui.small_button("Run Queue").clicked() {
                                self.stop_playback();
                                self.export_queue_running = true;
                            }
                        }
                        if !self.export_queue_running && ui.small_button("Clear Done").clicked() {
                            self.export_queue.clear_finished();
                        }
                    });
                    let mut remove_job_id = None;
                    egui::ScrollArea::vertical()
                        .id_salt("export_queue_list")
                        .max_height(110.0)
                        .show(ui, |ui| {
                            for job in &self.export_queue.jobs {
                                ui.horizontal(|ui| {
                                    ui.label(&job.label);
                                    ui.label(
                                        egui::RichText::new(
                                            job.settings.output_path.display().to_string(),
                                        )
                                        .small()
                                        .weak(),
                                    );
                                    let status_col = match &job.status {
                                        ExportJobStatus::Completed => egui::Color32::from_rgb(95, 220, 130),
                                        ExportJobStatus::Running => egui::Color32::from_rgb(120, 195, 255),
                                        ExportJobStatus::Failed(_) => egui::Color32::from_rgb(255, 100, 100),
                                        _ => egui::Color32::from_gray(175),
                                    };
                                    ui.label(
                                        egui::RichText::new(job.status.label())
                                            .small()
                                            .color(status_col),
                                    );
                                    if job.status != ExportJobStatus::Running
                                        && ui.small_button("X").clicked()
                                    {
                                        remove_job_id = Some(job.id);
                                    }
                                });
                            }
                        });
                    if let Some(jid) = remove_job_id {
                        self.export_queue.remove(jid);
                    }
                }
            });
        self.show_export_dialog = open;
    }

    fn show_relink_dialog(&mut self, ctx: &egui::Context) {
        if !self.show_relink_dialog || self.missing_media_assets.is_empty() {
            return;
        }
        let mut open = self.show_relink_dialog;
        #[allow(unused_mut)]
        let mut close_now = false;
        egui::Window::new("Relink Missing Media")
            .open(&mut open)
            .resizable(true)
            .min_width(480.0)
            .show(ctx, |ui| {
                ui.label(
                    "The following media files referenced by this project could not be loaded. Relink them individually or search a folder:",
                );
                ui.add_space(6.0);

                #[cfg(not(target_arch = "wasm32"))]
                if ui.button("Search Folder & Auto-Relink by Filename...").clicked() {
                    if let Some(dir) = rfd::FileDialog::new().pick_folder() {
                        let count = Arc::make_mut(&mut self.media_cache)
                            .auto_relink_in_dir(&mut self.project, &dir);
                        self.missing_media_assets =
                            self.media_cache.find_missing_assets(&self.project);
                        self.mark_dirty();
                        self.status_toast = format!("Auto-relinked {count} missing media file(s).");
                        if self.missing_media_assets.is_empty() {
                            close_now = true;
                        }
                    }
                }

                ui.separator();

                let missing_ids = self.missing_media_assets.clone();
                for aid in missing_ids {
                    let Some(asset) = self.project.get_asset(aid).cloned() else {
                        continue;
                    };
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(&asset.name).strong());
                        ui.label(
                            egui::RichText::new(asset.path.display().to_string())
                                .small()
                                .weak(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("Relink...").clicked() {
                                #[cfg(not(target_arch = "wasm32"))]
                                if let Some(new_path) = rfd::FileDialog::new().pick_file() {
                                    let mut updated = asset.clone();
                                    match self.cache_mut().relink_asset_path(&mut updated, &new_path)
                                    {
                                        Ok(()) => {
                                            if let Some(slot) = self
                                                .project
                                                .assets
                                                .iter_mut()
                                                .find(|a| a.id == aid)
                                            {
                                                *slot = updated;
                                            }
                                            self.missing_media_assets.retain(|&id| id != aid);
                                            self.mark_dirty();
                                            self.status_toast =
                                                format!("Relinked '{}'.", new_path.display());
                                        }
                                        Err(e) => {
                                            self.status_toast = format!("Relink failed: {e}");
                                        }
                                    }
                                }
                                #[cfg(target_arch = "wasm32")]
                                {
                                    let tx = self.web_tx.clone();
                                    wasm_bindgen_futures::spawn_local(async move {
                                        if let Some(file) =
                                            rfd::AsyncFileDialog::new().pick_file().await
                                        {
                                            let name = file.file_name();
                                            let bytes = file.read().await;
                                            let _ = tx.send(WebMessage::RelinkAsset {
                                                asset_id: aid,
                                                name,
                                                bytes,
                                            });
                                        }
                                    });
                                }
                            }
                        });
                    });
                }
            });
        self.show_relink_dialog = open && !close_now && !self.missing_media_assets.is_empty();
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn maybe_autosave(&mut self) {
        if self.autosave_dirty && self.last_autosave_at.elapsed().as_secs() >= 45 {
            let path = default_autosave_path();
            if self.project.save_to_file(&path).is_ok() {
                self.autosave_dirty = false;
                self.last_autosave_at = Instant::now();
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn show_autosave_recovery_banner(&mut self, ctx: &egui::Context) {
        let Some(path) = self.pending_autosave_recovery.clone() else {
            return;
        };
        egui::TopBottomPanel::top("autosave_recovery_banner").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.colored_label(
                    egui::Color32::from_rgb(255, 205, 95),
                    "Crash-recovery auto-save found from a previous session.",
                );
                if ui.small_button("Restore Auto-Save").clicked() {
                    if let Ok(bytes) = std::fs::read(&path) {
                        self.load_project_from_bytes("auto-save recovery", &bytes);
                    }
                    let _ = std::fs::remove_file(&path);
                    self.pending_autosave_recovery = None;
                }
                if ui.small_button("Dismiss").clicked() {
                    let _ = std::fs::remove_file(&path);
                    self.pending_autosave_recovery = None;
                }
            });
        });
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn default_autosave_path() -> PathBuf {
    std::env::temp_dir().join("rust_video_editor.autosave.rve.json")
}

impl eframe::App for EditorApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        #[cfg(target_arch = "wasm32")]
        {
            if self.egui_ctx.is_none() {
                self.egui_ctx = Some(ctx.clone());
            }
            self.poll_web_tasks(ctx);
        }
        self.poll_export_queue(ctx);
        #[cfg(not(target_arch = "wasm32"))]
        self.maybe_autosave();
        self.handle_dropped_files(ctx);
        self.handle_shortcuts(ctx);
        self.update_playback_clock(ctx);
        self.refresh_preview_texture(ctx, frame.gl());

        self.show_top_bar(ctx);
        #[cfg(not(target_arch = "wasm32"))]
        self.show_autosave_recovery_banner(ctx);
        self.show_status_bar(ctx);

        // Bottom Multi-Track Timeline
        egui::TopBottomPanel::bottom("timeline_panel")
            .resizable(true)
            .default_height(255.0)
            .min_height(165.0)
            .show(ctx, |ui| {
                timeline::show_timeline(self, ui);
            });

        // Left Media Bin & Tools Panel (hidden in Compact layout for maximum canvas space)
        if self.workspace_layout != WorkspaceLayout::Compact {
            egui::SidePanel::left("media_bin_panel")
                .resizable(true)
                .default_width(245.0)
                .min_width(190.0)
                .show(ctx, |ui| {
                    media_bin::show_media_bin(self, ui);
                });
        }

        // Right Property Inspector Panel (wider in Color layout)
        let insp_default_w = if self.workspace_layout == WorkspaceLayout::Color {
            350.0
        } else {
            295.0
        };
        egui::SidePanel::right("inspector_panel")
            .resizable(true)
            .default_width(insp_default_w)
            .min_width(230.0)
            .show(ctx, |ui| {
                inspector::show_inspector(self, ui);
            });

        // Center Live Video Preview + Interactive Canvas + Transport Bar
        egui::CentralPanel::default().show(ctx, |ui| {
            preview::show_preview(self, ui);
        });

        self.show_audio_mixer_window(ctx);
        self.show_command_palette_window(ctx);
        self.show_shortcuts_window(ctx);
        self.show_export_dialog(ctx);
        self.show_relink_dialog(ctx);
    }
}

impl EditorApp {
    /// Multi-track Audio Mixer Console with per-track faders, pan, Solo/Mute, VU meters & Master Bus FX.
    fn show_audio_mixer_window(&mut self, ctx: &egui::Context) {
        if !self.show_audio_mixer {
            return;
        }
        let mut open = self.show_audio_mixer;
        let track_levels = compute_per_track_levels(&self.project, &self.media_cache, self.playhead);
        let master_meter = self.audio_player.levels();

        egui::Window::new("Audio Mixer Console & Master Bus")
            .open(&mut open)
            .resizable(true)
            .default_width(640.0)
            .default_height(290.0)
            .show(ctx, |ui| {
                let mut changed = false;
                egui::ScrollArea::horizontal()
                    .id_salt("audio_mixer_strips")
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for track in &mut self.project.tracks {
                                let meter = track_levels
                                    .get(&track.id)
                                    .copied()
                                    .unwrap_or_default();
                                egui::Frame::group(ui.style())
                                    .fill(egui::Color32::from_rgb(24, 28, 36))
                                    .show(ui, |ui| {
                                        ui.set_width(92.0);
                                        ui.vertical_centered(|ui| {
                                            ui.label(
                                                egui::RichText::new(&track.name)
                                                    .small()
                                                    .strong(),
                                            );
                                            ui.horizontal(|ui| {
                                                if ui
                                                    .selectable_label(
                                                        track.muted,
                                                        egui::RichText::new("M")
                                                            .small()
                                                            .color(egui::Color32::from_rgb(255, 115, 115)),
                                                    )
                                                    .clicked()
                                                {
                                                    track.muted = !track.muted;
                                                    changed = true;
                                                }
                                                if ui
                                                    .selectable_label(
                                                        track.solo,
                                                        egui::RichText::new("S")
                                                            .small()
                                                            .color(egui::Color32::from_rgb(255, 215, 75)),
                                                    )
                                                    .clicked()
                                                {
                                                    track.solo = !track.solo;
                                                    changed = true;
                                                }
                                            });
                                            // Vertical fader + dual L/R VU bar
                                            ui.horizontal(|ui| {
                                                let mut pct = track.gain * 100.0;
                                                if ui
                                                    .add(
                                                        egui::Slider::new(&mut pct, 0.0..=200.0)
                                                            .vertical()
                                                            .show_value(false),
                                                    )
                                                    .changed()
                                                {
                                                    track.gain = pct / 100.0;
                                                    changed = true;
                                                }
                                                draw_vertical_vu(ui, meter.peak_l, meter.peak_r, 110.0);
                                            });
                                            ui.label(
                                                egui::RichText::new(format!("{:.0}%", track.gain * 100.0))
                                                    .small(),
                                            );
                                            ui.spacing_mut().slider_width = 76.0;
                                            if ui
                                                .add(
                                                    egui::Slider::new(&mut track.pan, -1.0..=1.0)
                                                        .show_value(false),
                                                )
                                                .on_hover_text("Track Stereo Pan")
                                                .changed()
                                            {
                                                changed = true;
                                            }
                                            ui.label(
                                                egui::RichText::new(format!("Pan {:+.2}", track.pan))
                                                    .small()
                                                    .weak(),
                                            );
                                        });
                                    });
                            }

                            // Master Audio Bus strip
                            egui::Frame::group(ui.style())
                                .fill(egui::Color32::from_rgb(30, 34, 48))
                                .stroke(egui::Stroke::new(1.2_f32, egui::Color32::from_rgb(95, 165, 255)))
                                .show(ui, |ui| {
                                    ui.set_width(185.0);
                                    ui.label(
                                        egui::RichText::new("MASTER BUS")
                                            .strong()
                                            .color(egui::Color32::from_rgb(130, 210, 255)),
                                    );
                                    let bus = &mut self.project.master_bus;
                                    ui.horizontal(|ui| {
                                        let mut mv = bus.volume * 100.0;
                                        if ui
                                            .add(
                                                egui::Slider::new(&mut mv, 0.0..=200.0)
                                                    .vertical()
                                                    .show_value(false),
                                            )
                                            .changed()
                                        {
                                            bus.volume = mv / 100.0;
                                            changed = true;
                                        }
                                        draw_vertical_vu(ui, master_meter.peak_l, master_meter.peak_r, 110.0);
                                        ui.vertical(|ui| {
                                            ui.spacing_mut().slider_width = 75.0;
                                            if ui.add(egui::Slider::new(&mut bus.eq_low_db, -12.0..=12.0).text("Low")).changed() {
                                                changed = true;
                                            }
                                            if ui.add(egui::Slider::new(&mut bus.eq_mid_db, -12.0..=12.0).text("Mid")).changed() {
                                                changed = true;
                                            }
                                            if ui.add(egui::Slider::new(&mut bus.eq_high_db, -12.0..=12.0).text("High")).changed() {
                                                changed = true;
                                            }
                                            if ui.add(egui::Slider::new(&mut bus.stereo_width, 0.0..=2.0).text("Width")).changed() {
                                                changed = true;
                                            }
                                            if ui.add(egui::Slider::new(&mut bus.limiter_ceiling_db, -12.0..=0.0).text("Ceil")).changed() {
                                                changed = true;
                                            }
                                        });
                                    });
                                    if ui.small_button("Reset Master Bus").clicked() {
                                        bus.reset();
                                        changed = true;
                                    }
                                });
                        });
                    });

                // Live 24-band Log-Frequency FFT Spectrum Analyzer
                ui.add_space(6.0);
                ui.separator();
                let mix_slice = mix_audio_range(
                    &self.project,
                    &self.media_cache,
                    self.playhead,
                    512,
                    self.project.sample_rate.max(8000),
                );
                let live_bars = compute_fft_spectrum(&mix_slice, self.project.sample_rate.max(8000), 24);
                if self.fft_spectrum_bars.len() != live_bars.len() {
                    self.fft_spectrum_bars = live_bars;
                } else {
                    for (cur, &tgt) in self.fft_spectrum_bars.iter_mut().zip(live_bars.iter()) {
                        *cur = if tgt > *cur {
                            tgt
                        } else {
                            (*cur * 0.80 + tgt * 0.20).clamp(0.0, 1.0)
                        };
                    }
                }
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Live FFT Spectrum (35 Hz – 18 kHz)").small().strong());
                });
                let (spec_rect, _) = ui.allocate_exact_size(
                    egui::vec2(ui.available_width().max(260.0), 62.0),
                    egui::Sense::hover(),
                );
                let sp = ui.painter_at(spec_rect);
                sp.rect_filled(spec_rect, 4.0, egui::Color32::from_rgb(16, 18, 24));
                let n = self.fft_spectrum_bars.len().max(1);
                let bar_w = (spec_rect.width() - 8.0) / n as f32;
                for (i, &val) in self.fft_spectrum_bars.iter().enumerate() {
                    let bh = (val.clamp(0.0, 1.0) * (spec_rect.height() - 6.0)).max(2.0);
                    let bx = spec_rect.min.x + 4.0 + i as f32 * bar_w;
                    let col = if val > 0.82 {
                        egui::Color32::from_rgb(245, 85, 85)
                    } else if val > 0.55 {
                        egui::Color32::from_rgb(245, 200, 75)
                    } else {
                        egui::Color32::from_rgb(75, 205, 165)
                    };
                    sp.rect_filled(
                        egui::Rect::from_min_max(
                            egui::pos2(bx + 1.0, spec_rect.max.y - 3.0 - bh),
                            egui::pos2(bx + (bar_w - 2.0).max(2.0), spec_rect.max.y - 3.0),
                        ),
                        1.5,
                        col,
                    );
                }
                if changed {
                    self.mark_dirty();
                }
            });
        self.show_audio_mixer = open;
    }

    /// Searchable Ctrl+K Command Palette for instant keyboard-first workflow.
    fn show_command_palette_window(&mut self, ctx: &egui::Context) {
        if !self.show_command_palette {
            return;
        }
        let mut open = self.show_command_palette;
        let mut close_now = false;
        let mut chosen_cmd: Option<&'static str> = None;

        egui::Window::new("Command Palette (Ctrl+K)")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 56.0))
            .default_width(420.0)
            .max_width(420.0)
            .show(ctx, |ui| {
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut self.command_palette_query)
                        .hint_text("Type a command (e.g. adjustment, scopes, mixer, multicam, export, lut)...")
                        .desired_width(ui.available_width()),
                );
                edit.request_focus();
                let q = self.command_palette_query.trim().to_ascii_lowercase();

                let commands: &[(&str, &str)] = &[
                    ("add_adjustment", "Add Adjustment Layer at Playhead"),
                    ("add_text", "Add Text Overlay"),
                    ("add_drawing", "Add Drawing Overlay"),
                    ("gen_matte", "Generator: Add Solid Color Matte"),
                    ("gen_gradient", "Generator: Add Animated Gradient"),
                    ("gen_shape", "Generator: Add Vector Shape"),
                    ("gen_timer", "Generator: Add Countdown Timer"),
                    ("gen_viz", "Generator: Add Audio Visualizer"),
                    ("tpl_lower3", "Motion Graphic: Lower Third (Modern)"),
                    ("tpl_title", "Motion Graphic: Cinema Title Card"),
                    ("compound", "Create Compound Clip from Selection (Ctrl+G)"),
                    ("multicam", "Create Multicam Clip from Selected Videos"),
                    ("toggle_scopes", "Toggle Video Scopes (Histogram / Waveform / Vectorscope)"),
                    ("toggle_mixer", "Toggle Audio Mixer Console & Master Bus"),
                    ("toggle_ab", "Toggle A/B Split-Screen Grade Comparison"),
                    ("toggle_bypass", "Toggle Global FX Bypass"),
                    ("toggle_proxy", "Toggle Proxy Preview Mode"),
                    ("gen_proxies", "Generate Lightweight Proxies for All Media"),
                    ("layout_edit", "Workspace Layout: Editing"),
                    ("layout_color", "Workspace Layout: Color Grading"),
                    ("layout_audio", "Workspace Layout: Audio Mixing"),
                    ("layout_compact", "Workspace Layout: Compact"),
                    ("open_export", "Open Export Video & Audio Dialog (Ctrl+E)"),
                    ("open_shortcuts", "Customize Keyboard Shortcuts"),
                    ("add_marker", "Add Timeline Marker at Playhead (M)"),
                    ("split", "Split Selected Clip at Playhead (S)"),
                    ("tool_select", "Timeline Tool: Select (V)"),
                    ("tool_razor", "Timeline Tool: Razor Cut (C)"),
                    ("tool_slip", "Timeline Tool: Slip Edit (Y)"),
                    ("tool_slide", "Timeline Tool: Slide Edit (U)"),
                    ("tool_roll", "Timeline Tool: Roll Edit (N)"),
                    ("link_clips", "Link Selected Clips (Ctrl+L)"),
                    ("unlink_clips", "Unlink Selected Clips"),
                    ("reframe_9x16", "Auto-Reframe Sequence -> 9:16 Vertical"),
                    ("reframe_1x1", "Auto-Reframe Sequence -> 1:1 Square"),
                    ("purge_unused", "Media Bin: Purge Unused Assets"),
                    ("toggle_gpu", "Toggle GPU Shader Compositor"),
                    ("toggle_source_mon", "Toggle Source / Program Monitor"),
                ];

                let filtered: Vec<(&str, &str)> = commands
                    .iter()
                    .copied()
                    .filter(|(_, label)| q.is_empty() || label.to_ascii_lowercase().contains(&q))
                    .collect();

                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    if let Some((id, _)) = filtered.first() {
                        chosen_cmd = Some(*id);
                    }
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    close_now = true;
                }

                ui.add_space(4.0);
                egui::ScrollArea::vertical()
                    .id_salt("cmd_palette_list")
                    .max_height(260.0)
                    .show(ui, |ui| {
                        for (id, label) in filtered {
                            if ui
                                .add_sized([ui.available_width(), 24.0], egui::Button::new(label))
                                .clicked()
                            {
                                chosen_cmd = Some(id);
                            }
                        }
                    });
            });

        if close_now {
            open = false;
        }

        if let Some(cmd) = chosen_cmd {
            open = false;
            match cmd {
                "add_adjustment" => self.add_adjustment_layer(),
                "add_text" => self.add_text_layer(),
                "add_drawing" => {
                    self.add_drawing_overlay();
                }
                "gen_matte" => self.add_generator(GeneratorKind::default_solid()),
                "gen_gradient" => self.add_generator(GeneratorKind::default_gradient()),
                "gen_shape" => self.add_generator(GeneratorKind::default_shape()),
                "gen_timer" => self.add_generator(GeneratorKind::default_timer()),
                "gen_viz" => self.add_generator(GeneratorKind::default_visualizer()),
                "tpl_lower3" => self.add_motion_graphic(MotionGraphicTemplate::LowerThirdModern),
                "tpl_title" => self.add_motion_graphic(MotionGraphicTemplate::TitleCardCinema),
                "compound" => self.create_compound_from_selection(),
                "multicam" => self.create_multicam_from_selection(),
                "toggle_scopes" => {
                    self.show_video_scopes = !self.show_video_scopes;
                    self.dirty_preview = true;
                }
                "toggle_mixer" => self.show_audio_mixer = !self.show_audio_mixer,
                "toggle_ab" => {
                    self.ab_split_enabled = !self.ab_split_enabled;
                    self.dirty_preview = true;
                }
                "toggle_bypass" => {
                    self.bypass_all_effects = !self.bypass_all_effects;
                    self.mark_dirty();
                }
                "toggle_proxy" => {
                    self.project.use_proxies = !self.project.use_proxies;
                    self.mark_dirty();
                }
                "gen_proxies" => self.generate_all_proxies(),
                "layout_edit" => self.apply_workspace_layout(WorkspaceLayout::Editing),
                "layout_color" => self.apply_workspace_layout(WorkspaceLayout::Color),
                "layout_audio" => self.apply_workspace_layout(WorkspaceLayout::Audio),
                "layout_compact" => self.apply_workspace_layout(WorkspaceLayout::Compact),
                "open_export" => self.show_export_dialog = true,
                "open_shortcuts" => self.show_shortcuts_modal = true,
                "add_marker" => {
                    self.push_undo();
                    let n = self.project.markers.len() + 1;
                    self.project.add_marker(self.playhead, format!("Marker {n}"), None);
                }
                "split" => {
                    if let Some(cid) = self.selected_clip {
                        self.push_undo();
                        if let Some(nid) = self.project.split_clip(cid, self.playhead) {
                            self.select_single_clip(nid);
                            self.mark_dirty();
                        }
                    }
                }
                "tool_select" => self.timeline_tool = TimelineTool::Select,
                "tool_razor" => self.timeline_tool = TimelineTool::Razor,
                "tool_slip" => self.timeline_tool = TimelineTool::Slip,
                "tool_slide" => self.timeline_tool = TimelineTool::Slide,
                "tool_roll" => self.timeline_tool = TimelineTool::Roll,
                "link_clips" => self.link_selected_clips(),
                "unlink_clips" => self.unlink_selected_clips(),
                "reframe_9x16" => self.run_auto_reframe_project(ReframeTargetAspect::Portrait9x16),
                "reframe_1x1" => self.run_auto_reframe_project(ReframeTargetAspect::Square1x1),
                "purge_unused" => {
                    self.push_undo();
                    let n = self.project.purge_unused_assets();
                    self.status_toast = format!("Purged {n} unused asset(s) from Media Bin.");
                }
                "toggle_gpu" => {
                    self.gpu_compositor.enabled = !self.gpu_compositor.enabled;
                    self.mark_dirty();
                }
                "toggle_source_mon" => {
                    self.source_monitor.active = !self.source_monitor.active;
                }
                _ => {}
            }
        }
        self.show_command_palette = open;
    }

    /// Customizable Keyboard Shortcuts configuration modal.
    fn show_shortcuts_window(&mut self, ctx: &egui::Context) {
        if !self.show_shortcuts_modal {
            return;
        }
        let mut open = self.show_shortcuts_modal;
        egui::Window::new("Keyboard Shortcuts")
            .open(&mut open)
            .resizable(false)
            .collapsible(false)
            .min_width(360.0)
            .show(ctx, |ui| {
                ui.label(
                    egui::RichText::new("Customize single-letter editor hotkeys (A–Z):")
                        .small()
                        .weak(),
                );
                ui.add_space(6.0);
                let mut changed = false;
                egui::Grid::new("shortcuts_cfg_grid")
                    .num_columns(2)
                    .spacing([14.0, 6.0])
                    .show(ui, |ui| {
                        for (lbl, val) in [
                            ("Split Clip at Playhead:", &mut self.shortcuts.split_key),
                            ("Add Marker:", &mut self.shortcuts.marker_key),
                            ("Set Work Area In:", &mut self.shortcuts.work_in_key),
                            ("Set Work Area Out:", &mut self.shortcuts.work_out_key),
                            ("Record Mouse Track:", &mut self.shortcuts.mouse_rec_key),
                            ("Record Drawing:", &mut self.shortcuts.draw_rec_key),
                            ("Toggle FX Bypass:", &mut self.shortcuts.bypass_fx_key),
                        ] {
                            ui.label(lbl);
                            if ui
                                .add(egui::TextEdit::singleline(val).desired_width(48.0))
                                .changed()
                            {
                                *val = val.trim().chars().next().map(|c| c.to_ascii_uppercase().to_string()).unwrap_or_default();
                                changed = true;
                            }
                            ui.end_row();
                        }
                    });
                ui.add_space(6.0);
                ui.label(
                    egui::RichText::new("Built-in: Space (Play), J/K/L (Shuttle), 1-4 (Multicam), Ctrl+K (Palette), Ctrl+G (Compound), Ctrl+Z/Y (Undo/Redo)")
                        .small()
                        .weak(),
                );
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if ui.button("Reset Defaults").clicked() {
                        self.shortcuts = ShortcutConfig::default();
                        changed = true;
                    }
                    if changed {
                        self.shortcuts.save();
                        self.status_toast = "Saved keyboard shortcut bindings.".into();
                    }
                });
            });
        self.show_shortcuts_modal = open;
    }
}

fn draw_vertical_vu(ui: &mut egui::Ui, peak_l: f32, peak_r: f32, height: f32) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(18.0, height), egui::Sense::hover());
    let p = ui.painter();
    p.rect_filled(rect, 2.0, egui::Color32::from_rgb(12, 14, 20));
    for (ch, lvl) in [(0usize, peak_l), (1usize, peak_r)] {
        let x0 = rect.min.x + 2.0 + ch as f32 * 8.0;
        let bh = (rect.height() - 4.0) * lvl.clamp(0.0, 1.0);
        let col = if lvl > 0.90 {
            egui::Color32::from_rgb(245, 70, 70)
        } else if lvl > 0.65 {
            egui::Color32::from_rgb(245, 205, 65)
        } else {
            egui::Color32::from_rgb(72, 220, 130)
        };
        if bh > 1.0 {
            p.rect_filled(
                egui::Rect::from_min_max(
                    egui::pos2(x0, rect.max.y - 2.0 - bh),
                    egui::pos2(x0 + 6.0, rect.max.y - 2.0),
                ),
                1.0,
                col,
            );
        }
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
    let a2 = project.tracks[4].id;

    // Organize tracks into collapsible scene groups to showcase timeline grouping
    let visual_scene_id = project.add_scene_group("Scene 1: Visual Showcase", Some([76, 154, 245]));
    let audio_scene_id = project.add_scene_group("Scene 2: Audio & Soundtrack", Some([72, 198, 152]));
    project.assign_track_to_scene_group(v1, Some(visual_scene_id));
    project.assign_track_to_scene_group(v2, Some(visual_scene_id));
    project.assign_track_to_scene_group(v3, Some(visual_scene_id));
    project.assign_track_to_scene_group(a1, Some(audio_scene_id));
    project.assign_track_to_scene_group(a2, Some(audio_scene_id));

    // 1. Background video clips on Video 1 (split into two scenes with an Iris Circle transition!)
    let bg_clip_id = project.alloc_id();
    let mut bg1 = Clip::new(
        bg_clip_id,
        "Demo Background (Part 1)",
        0.0,
        4.0,
        ClipContent::Video {
            asset_id: bg_asset_id,
            audio: AudioProperties::default(),
        },
    );
    bg1.transition_in = ClipTransition::new(TransitionKind::CrossDissolve, 0.6);
    project.add_clip_to_track(v1, bg1);

    let bg_clip_2_id = project.alloc_id();
    let mut bg2 = Clip::new(
        bg_clip_2_id,
        "Demo Background (Part 2)",
        4.0,
        4.0,
        ClipContent::Video {
            asset_id: bg_asset_id,
            audio: AudioProperties::default(),
        },
    );
    bg2.source_in = 4.0;
    bg2.transition_in = ClipTransition::new(TransitionKind::IrisCircle, 0.9);
    bg2.transition_out = ClipTransition::new(TransitionKind::DipToBlack, 0.7);
    project.add_clip_to_track(v1, bg2);

    // 2. Animated moving Star Sticker image on Video 2 (armed for Mouse Tracking!)
    let sticker_clip_id = project.alloc_id();
    let mut sticker = Clip::new(
        sticker_clip_id,
        "Star Sticker (Mouse Trackable)",
        0.0,
        8.0,
        ClipContent::Image {
            asset_id: sticker_asset_id,
        },
    );
    sticker.transform = Transform {
        x: 0.2,
        y: 0.65,
        scale_x: 0.22,
        scale_y: 0.22,
        rotation_deg: 0.0,
        opacity: 1.0,
    };
    sticker.keyframes = vec![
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
    ];
    sticker.mouse_track_armed = true;
    sticker.transition_in = ClipTransition::new(TransitionKind::ZoomIn, 0.5);
    sticker.transition_out = ClipTransition::new(TransitionKind::ZoomOut, 0.5);
    project.add_clip_to_track(v2, sticker);

    // 3. Text layer on Video 3
    let text_clip_id = project.alloc_id();
    let mut title_clip = Clip::new(
        text_clip_id,
        "Title Overlay",
        0.2,
        5.5,
        ClipContent::Text(TextProperties {
            text: "Rust Graphical Video Editor\nPress 'Record Mouse' to trace live!".to_string(),
            font_name: if cfg!(target_arch = "wasm32") {
                "Default Sans".to_string()
            } else {
                "Sans Bold".to_string()
            },
            font_size_rel: 0.058,
            color: [255, 255, 255, 255],
            outline_enabled: true,
            outline_color: [10, 14, 24, 235],
            outline_width_rel: 0.004,
            bg_enabled: true,
            bg_color: [12, 18, 36, 145],
            bg_padding_rel: 0.018,
            alignment: crate::model::TextAlign::Center,
            ..TextProperties::default()
        }),
    );
    title_clip.transform = Transform {
        x: 0.5,
        y: 0.16,
        scale_x: 1.0,
        scale_y: 1.0,
        rotation_deg: 0.0,
        opacity: 1.0,
    };
    title_clip.transition_in = ClipTransition::new(TransitionKind::SlideDown, 0.6);
    title_clip.transition_out = ClipTransition::new(TransitionKind::CrossDissolve, 0.5);
    project.add_clip_to_track(v3, title_clip);

    // 4. Drawing overlay clip on Video 3 (after title or overlapping)
    let draw_clip_id = project.alloc_id();
    let mut draw_clip = Clip::new(
        draw_clip_id,
        "Annotation Drawing",
        1.0,
        6.5,
        ClipContent::Drawing(DrawingProperties {
            strokes: vec![
                DrawingStroke {
                    tool: DrawingTool::Arrow,
                    color: [90, 235, 195, 245],
                    width_rel: 0.009,
                    points: vec![[0.68, 0.78], [0.54, 0.44]],
                    appear_at: 0.0,
                    point_times: Vec::new(),
                    disappear_at: None,
                },
                DrawingStroke {
                    tool: DrawingTool::Ellipse,
                    color: [255, 210, 70, 230],
                    width_rel: 0.008,
                    points: vec![[0.42, 0.27], [0.58, 0.46]],
                    appear_at: 0.5,
                    point_times: Vec::new(),
                    disappear_at: None,
                },
            ],
            animate_reveal: false,
            playback_speed: 1.0,
        }),
    );
    draw_clip.transition_in = ClipTransition::new(TransitionKind::WipeRight, 0.6);
    project.add_clip_to_track(v3, draw_clip);

    // 5. Audio clip on Audio 1
    let audio_clip_id = project.alloc_id();
    let audio_clip = Clip::new(
        audio_clip_id,
        "Demo Synth Soundtrack",
        0.0,
        8.0,
        ClipContent::Audio {
            asset_id: audio_asset_id,
            audio: AudioProperties {
                volume: 0.85,
                pan: 0.0,
                fade_in: 0.4,
                fade_out: 0.8,
                muted: false,
                ..AudioProperties::default()
            },
        },
    );
    project.add_clip_to_track(a1, audio_clip);

    // Add two demo markers to showcase timeline markers
    project.add_marker(4.0, "Scene Transition", None);
    project.add_marker(6.5, "Outro", None);

    let _ = (BlendMode::Normal, CropRect::default(), ClipMask::default());

    (project, Some(sticker_clip_id))
}
