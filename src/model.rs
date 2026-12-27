use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub type ClipId = u64;
pub type TrackId = u64;
pub type AssetId = u64;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResolutionPreset {
    Uhd4K,
    Qhd1440p,
    FullHd1080p,
    Hd720p,
    Sd480p,
    Low360p,
    Vertical1080x1920,
    Vertical720x1280,
    Square1080,
    Cinema2K,
    Custom,
}

impl ResolutionPreset {
    pub const ALL: &'static [ResolutionPreset] = &[
        ResolutionPreset::Uhd4K,
        ResolutionPreset::Qhd1440p,
        ResolutionPreset::FullHd1080p,
        ResolutionPreset::Hd720p,
        ResolutionPreset::Sd480p,
        ResolutionPreset::Low360p,
        ResolutionPreset::Vertical1080x1920,
        ResolutionPreset::Vertical720x1280,
        ResolutionPreset::Square1080,
        ResolutionPreset::Cinema2K,
        ResolutionPreset::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Uhd4K => "4K UHD (3840x2160, 16:9)",
            Self::Qhd1440p => "1440p QHD (2560x1440, 16:9)",
            Self::FullHd1080p => "1080p Full HD (1920x1080, 16:9)",
            Self::Hd720p => "720p HD (1280x720, 16:9)",
            Self::Sd480p => "480p SD (854x480, 16:9)",
            Self::Low360p => "360p Web (640x360, 16:9)",
            Self::Vertical1080x1920 => "Vertical Full HD (1080x1920, 9:16)",
            Self::Vertical720x1280 => "Vertical HD (720x1280, 9:16)",
            Self::Square1080 => "Square (1080x1080, 1:1)",
            Self::Cinema2K => "Cinema 2K DCI (2048x1080)",
            Self::Custom => "Custom Resolution",
        }
    }

    pub fn dimensions(self) -> Option<(u32, u32)> {
        match self {
            Self::Uhd4K => Some((3840, 2160)),
            Self::Qhd1440p => Some((2560, 1440)),
            Self::FullHd1080p => Some((1920, 1080)),
            Self::Hd720p => Some((1280, 720)),
            Self::Sd480p => Some((854, 480)),
            Self::Low360p => Some((640, 360)),
            Self::Vertical1080x1920 => Some((1080, 1920)),
            Self::Vertical720x1280 => Some((720, 1280)),
            Self::Square1080 => Some((1080, 1080)),
            Self::Cinema2K => Some((2048, 1080)),
            Self::Custom => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportFormat {
    AviMjpeg,
    Mp4H264,
    WebmVp9,
    MovH264,
    AnimatedGif,
    PngSequence,
}

impl ExportFormat {
    pub const ALL: &'static [ExportFormat] = &[
        ExportFormat::Mp4H264,
        ExportFormat::AviMjpeg,
        ExportFormat::WebmVp9,
        ExportFormat::MovH264,
        ExportFormat::AnimatedGif,
        ExportFormat::PngSequence,
    ];

    pub const WEB_SUPPORTED: &'static [ExportFormat] = &[
        ExportFormat::AviMjpeg,
        ExportFormat::AnimatedGif,
        ExportFormat::PngSequence,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Mp4H264 => "MP4 (H.264 + AAC, requires ffmpeg)",
            Self::AviMjpeg => "AVI (MJPEG + PCM Audio, built-in)",
            Self::WebmVp9 => "WebM (VP9 + Opus, requires ffmpeg)",
            Self::MovH264 => "MOV (H.264 + AAC, requires ffmpeg)",
            Self::AnimatedGif => "Animated GIF (built-in)",
            Self::PngSequence => "PNG Frame Sequence + WAV (built-in)",
        }
    }

    pub fn web_label(self) -> &'static str {
        match self {
            Self::AviMjpeg => "AVI (MJPEG + PCM Audio)",
            Self::AnimatedGif => "Animated GIF",
            Self::PngSequence => "PNG Frame Sequence + WAV (.zip)",
            other => other.label(),
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp4H264 => "mp4",
            Self::AviMjpeg => "avi",
            Self::WebmVp9 => "webm",
            Self::MovH264 => "mov",
            Self::AnimatedGif => "gif",
            Self::PngSequence => "png",
        }
    }

    pub fn web_extension(self) -> &'static str {
        match self {
            Self::PngSequence => "zip",
            other => other.extension(),
        }
    }

    pub fn mime_type(self) -> &'static str {
        match self {
            Self::AviMjpeg => "video/x-msvideo",
            Self::AnimatedGif => "image/gif",
            Self::PngSequence => "application/zip",
            Self::Mp4H264 => "video/mp4",
            Self::WebmVp9 => "video/webm",
            Self::MovH264 => "video/quicktime",
        }
    }

    pub fn requires_ffmpeg(self) -> bool {
        matches!(self, Self::Mp4H264 | Self::WebmVp9 | Self::MovH264)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExportSettings {
    pub preset: ResolutionPreset,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub format: ExportFormat,
    /// Quality 1..=100 (maps to JPEG quality / CRF)
    pub quality: u8,
    pub include_audio: bool,
    pub output_path: PathBuf,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            preset: ResolutionPreset::FullHd1080p,
            width: 1920,
            height: 1080,
            fps: 30.0,
            format: ExportFormat::AviMjpeg,
            quality: 85,
            include_audio: true,
            output_path: PathBuf::from("output.avi"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaKind {
    Video,
    Audio,
    Image,
    ProceduralDemo,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaAsset {
    pub id: AssetId,
    pub name: String,
    pub path: PathBuf,
    pub kind: MediaKind,
    pub duration: f64,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub has_audio: bool,
    /// Optional procedural variant tag when kind == ProceduralDemo
    pub procedural_tag: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TrackKind {
    Video,
    Audio,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Track {
    pub id: TrackId,
    pub name: String,
    pub kind: TrackKind,
    pub muted: bool,
    pub hidden: bool,
    pub locked: bool,
    pub clips: Vec<Clip>,
}

impl Track {
    pub fn new(id: TrackId, name: impl Into<String>, kind: TrackKind) -> Self {
        Self {
            id,
            name: name.into(),
            kind,
            muted: false,
            hidden: false,
            locked: false,
            clips: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Transform {
    /// Normalized center X (0.0 = left edge, 0.5 = center, 1.0 = right edge)
    pub x: f32,
    /// Normalized center Y (0.0 = top edge, 0.5 = center, 1.0 = bottom edge)
    pub y: f32,
    /// Scale relative to fit-to-canvas (1.0 = fills canvas preserving aspect ratio)
    pub scale_x: f32,
    pub scale_y: f32,
    /// Clockwise rotation in degrees
    pub rotation_deg: f32,
    /// Opacity 0.0..=1.0
    pub opacity: f32,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            x: 0.5,
            y: 0.5,
            scale_x: 1.0,
            scale_y: 1.0,
            rotation_deg: 0.0,
            opacity: 1.0,
        }
    }
}

impl Transform {
    pub fn for_image_overlay() -> Self {
        Self {
            x: 0.5,
            y: 0.5,
            scale_x: 0.35,
            scale_y: 0.35,
            rotation_deg: 0.0,
            opacity: 1.0,
        }
    }

    pub fn lerp(a: &Transform, b: &Transform, t: f32) -> Transform {
        let t = t.clamp(0.0, 1.0);
        Transform {
            x: a.x + (b.x - a.x) * t,
            y: a.y + (b.y - a.y) * t,
            scale_x: a.scale_x + (b.scale_x - a.scale_x) * t,
            scale_y: a.scale_y + (b.scale_y - a.scale_y) * t,
            rotation_deg: a.rotation_deg + (b.rotation_deg - a.rotation_deg) * t,
            opacity: a.opacity + (b.opacity - a.opacity) * t,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Easing {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Hold,
}

impl Easing {
    pub const ALL: &'static [Easing] = &[
        Easing::Linear,
        Easing::EaseIn,
        Easing::EaseOut,
        Easing::EaseInOut,
        Easing::Hold,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::EaseIn => "Ease In",
            Self::EaseOut => "Ease Out",
            Self::EaseInOut => "Ease In-Out",
            Self::Hold => "Hold (Step)",
        }
    }

    pub fn apply(self, t: f32) -> f32 {
        let t = t.clamp(0.0, 1.0);
        match self {
            Self::Linear => t,
            Self::EaseIn => t * t,
            Self::EaseOut => 1.0 - (1.0 - t) * (1.0 - t),
            Self::EaseInOut => t * t * (3.0 - 2.0 * t),
            Self::Hold => 0.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MotionKeyframe {
    /// Seconds relative to clip start_time
    pub time_offset: f64,
    pub transform: Transform,
    pub easing: Easing,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TextAlign {
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TextProperties {
    pub text: String,
    pub font_name: String,
    /// Font size as fraction of canvas height (e.g. 0.075 => 81px at 1080p)
    pub font_size_rel: f32,
    pub color: [u8; 4],
    pub outline_enabled: bool,
    pub outline_color: [u8; 4],
    pub outline_width_rel: f32,
    pub bg_enabled: bool,
    pub bg_color: [u8; 4],
    pub bg_padding_rel: f32,
    pub alignment: TextAlign,
}

impl Default for TextProperties {
    fn default() -> Self {
        Self {
            text: "Title Text".to_string(),
            font_name: "Default Sans".to_string(),
            font_size_rel: 0.075,
            color: [255, 255, 255, 255],
            outline_enabled: true,
            outline_color: [0, 0, 0, 220],
            outline_width_rel: 0.004,
            bg_enabled: false,
            bg_color: [0, 0, 0, 140],
            bg_padding_rel: 0.015,
            alignment: TextAlign::Center,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DrawingTool {
    Freehand,
    Highlighter,
    Line,
    Arrow,
    Rect,
    FilledRect,
    Ellipse,
    FilledEllipse,
}

impl DrawingTool {
    pub const ALL: &'static [DrawingTool] = &[
        DrawingTool::Freehand,
        DrawingTool::Highlighter,
        DrawingTool::Line,
        DrawingTool::Arrow,
        DrawingTool::Rect,
        DrawingTool::FilledRect,
        DrawingTool::Ellipse,
        DrawingTool::FilledEllipse,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Freehand => "Brush",
            Self::Highlighter => "Highlighter",
            Self::Line => "Line",
            Self::Arrow => "Arrow",
            Self::Rect => "Rectangle",
            Self::FilledRect => "Filled Rect",
            Self::Ellipse => "Circle / Ellipse",
            Self::FilledEllipse => "Filled Ellipse",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrawingStroke {
    pub tool: DrawingTool,
    pub color: [u8; 4],
    /// Stroke width as fraction of canvas height (e.g., 0.008)
    pub width_rel: f32,
    /// Points in normalized canvas coordinates [0.0..=1.0, 0.0..=1.0]
    pub points: Vec<[f32; 2]>,
    /// Optional timestamp (relative to clip start) when stroke was drawn for animated reveal
    pub appear_at: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrawingProperties {
    pub strokes: Vec<DrawingStroke>,
    /// When true, strokes reveal progressively based on their `appear_at` timestamp or clip progress
    pub animate_reveal: bool,
}

impl Default for DrawingProperties {
    fn default() -> Self {
        Self {
            strokes: Vec::new(),
            animate_reveal: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AudioProperties {
    /// Gain multiplier (0.0 ..= 2.0, default 1.0)
    pub volume: f32,
    /// Stereo pan (-1.0 = left, 0.0 = center, 1.0 = right)
    pub pan: f32,
    pub fade_in: f64,
    pub fade_out: f64,
    pub muted: bool,
}

impl Default for AudioProperties {
    fn default() -> Self {
        Self {
            volume: 1.0,
            pan: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            muted: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum ClipContent {
    Video {
        asset_id: AssetId,
        audio: AudioProperties,
    },
    Image {
        asset_id: AssetId,
    },
    Audio {
        asset_id: AssetId,
        audio: AudioProperties,
    },
    Text(TextProperties),
    Drawing(DrawingProperties),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Clip {
    pub id: ClipId,
    pub name: String,
    /// Timeline start time in seconds
    pub start_time: f64,
    /// Duration on the timeline in seconds
    pub duration: f64,
    /// Source media offset (trim in) in seconds
    pub source_in: f64,
    pub transform: Transform,
    pub keyframes: Vec<MotionKeyframe>,
    /// Marks whether this clip is armed for mouse-tracking motion recording
    pub mouse_track_armed: bool,
    pub content: ClipContent,
}

impl Clip {
    pub fn end_time(&self) -> f64 {
        self.start_time + self.duration
    }

    pub fn is_active_at(&self, time: f64) -> bool {
        time >= self.start_time && time < self.end_time()
    }

    pub fn is_visual(&self) -> bool {
        !matches!(self.content, ClipContent::Audio { .. })
    }

    pub fn has_audio(&self) -> bool {
        matches!(
            self.content,
            ClipContent::Audio { .. } | ClipContent::Video { .. }
        )
    }

    /// Evaluates the clip's transform at `timeline_time`, interpolating keyframes smoothly.
    pub fn evaluate_transform(&self, timeline_time: f64) -> Transform {
        if self.keyframes.is_empty() {
            return self.transform;
        }
        let local_t = (timeline_time - self.start_time).max(0.0);
        if local_t <= self.keyframes[0].time_offset {
            return self.keyframes[0].transform;
        }
        let last = &self.keyframes[self.keyframes.len() - 1];
        if local_t >= last.time_offset {
            return last.transform;
        }
        // Binary search for surrounding keyframes
        let idx = self
            .keyframes
            .partition_point(|kf| kf.time_offset <= local_t);
        let a = &self.keyframes[idx - 1];
        let b = &self.keyframes[idx];
        let span = (b.time_offset - a.time_offset).max(1e-6);
        let raw_t = ((local_t - a.time_offset) / span) as f32;
        let eased = a.easing.apply(raw_t);
        Transform::lerp(&a.transform, &b.transform, eased)
    }

    /// Inserts or replaces a keyframe near `time_offset` (within 0.012s).
    pub fn upsert_keyframe(&mut self, time_offset: f64, transform: Transform, easing: Easing) {
        let clamped_t = time_offset.clamp(0.0, self.duration.max(0.0));
        if let Some(existing) = self
            .keyframes
            .iter_mut()
            .find(|kf| (kf.time_offset - clamped_t).abs() < 0.012)
        {
            existing.transform = transform;
            existing.easing = easing;
        } else {
            self.keyframes.push(MotionKeyframe {
                time_offset: clamped_t,
                transform,
                easing,
            });
            self.keyframes.sort_by(|a, b| {
                a.time_offset
                    .partial_cmp(&b.time_offset)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
    }

    pub fn remove_keyframe_near(&mut self, time_offset: f64, tolerance: f64) -> bool {
        if let Some(idx) = self
            .keyframes
            .iter()
            .position(|kf| (kf.time_offset - time_offset).abs() <= tolerance)
        {
            self.keyframes.remove(idx);
            true
        } else {
            false
        }
    }

    /// Applies moving-average position smoothing to keyframes (preserving endpoints).
    pub fn smooth_keyframes(&mut self, passes: usize) {
        if self.keyframes.len() < 3 || passes == 0 {
            return;
        }
        for _ in 0..passes {
            let prev = self.keyframes.clone();
            for i in 1..self.keyframes.len() - 1 {
                self.keyframes[i].transform.x = (prev[i - 1].transform.x
                    + 2.0 * prev[i].transform.x
                    + prev[i + 1].transform.x)
                    * 0.25;
                self.keyframes[i].transform.y = (prev[i - 1].transform.y
                    + 2.0 * prev[i].transform.y
                    + prev[i + 1].transform.y)
                    * 0.25;
            }
        }
    }

    /// Simplifies dense recorded mouse-tracking keyframes using Ramer-Douglas-Peucker in (t, x, y).
    pub fn simplify_keyframes(&mut self, position_epsilon: f32) {
        if self.keyframes.len() <= 2 || position_epsilon <= 0.0 {
            return;
        }
        let mut keep = vec![false; self.keyframes.len()];
        keep[0] = true;
        keep[self.keyframes.len() - 1] = true;
        rdp_mark(&self.keyframes, 0, self.keyframes.len() - 1, position_epsilon, &mut keep);
        let mut idx = 0;
        self.keyframes.retain(|_| {
            let k = keep[idx];
            idx += 1;
            k
        });
    }
}

fn rdp_mark(kfs: &[MotionKeyframe], start: usize, end: usize, eps: f32, keep: &mut [bool]) {
    if end <= start + 1 {
        return;
    }
    let a = &kfs[start];
    let b = &kfs[end];
    let span = (b.time_offset - a.time_offset).max(1e-6);
    let mut max_dist = 0.0_f32;
    let mut max_idx = start;

    for i in (start + 1)..end {
        let t = ((kfs[i].time_offset - a.time_offset) / span) as f32;
        let expected_x = a.transform.x + (b.transform.x - a.transform.x) * t;
        let expected_y = a.transform.y + (b.transform.y - a.transform.y) * t;
        let dx = kfs[i].transform.x - expected_x;
        let dy = kfs[i].transform.y - expected_y;
        let dist = (dx * dx + dy * dy).sqrt();
        if dist > max_dist {
            max_dist = dist;
            max_idx = i;
        }
    }

    if max_dist > eps {
        keep[max_idx] = true;
        rdp_mark(kfs, start, max_idx, eps, keep);
        rdp_mark(kfs, max_idx, end, eps, keep);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Project {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub sample_rate: u32,
    pub background_color: [u8; 4],
    pub assets: Vec<MediaAsset>,
    pub tracks: Vec<Track>,
    pub next_id: u64,
}

impl Default for Project {
    fn default() -> Self {
        let mut p = Self {
            name: "Untitled Project".to_string(),
            width: 1920,
            height: 1080,
            fps: 30.0,
            sample_rate: 48_000,
            background_color: [16, 18, 24, 255],
            assets: Vec::new(),
            tracks: Vec::new(),
            next_id: 1,
        };
        let v1 = p.alloc_id();
        let v2 = p.alloc_id();
        let v3 = p.alloc_id();
        let a1 = p.alloc_id();
        let a2 = p.alloc_id();
        p.tracks.push(Track::new(v1, "Video 1 (Base)", TrackKind::Video));
        p.tracks.push(Track::new(v2, "Video 2 (Images/PIP)", TrackKind::Video));
        p.tracks.push(Track::new(v3, "Video 3 (Text/Draw)", TrackKind::Video));
        p.tracks.push(Track::new(a1, "Audio 1 (Music)", TrackKind::Audio));
        p.tracks.push(Track::new(a2, "Audio 2 (SFX/Voice)", TrackKind::Audio));
        p
    }
}

impl Project {
    pub fn alloc_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    pub fn total_duration(&self) -> f64 {
        let mut max_end = 0.0_f64;
        for track in &self.tracks {
            for clip in &track.clips {
                if clip.end_time() > max_end {
                    max_end = clip.end_time();
                }
            }
        }
        max_end
    }

    pub fn get_asset(&self, asset_id: AssetId) -> Option<&MediaAsset> {
        self.assets.iter().find(|a| a.id == asset_id)
    }

    pub fn find_clip(&self, clip_id: ClipId) -> Option<(TrackId, &Clip)> {
        for track in &self.tracks {
            if let Some(c) = track.clips.iter().find(|c| c.id == clip_id) {
                return Some((track.id, c));
            }
        }
        None
    }

    pub fn find_clip_mut(&mut self, clip_id: ClipId) -> Option<(TrackId, &mut Clip)> {
        for track in &mut self.tracks {
            if let Some(c) = track.clips.iter_mut().find(|c| c.id == clip_id) {
                return Some((track.id, c));
            }
        }
        None
    }

    pub fn add_track(&mut self, name: impl Into<String>, kind: TrackKind) -> TrackId {
        let id = self.alloc_id();
        self.tracks.push(Track::new(id, name, kind));
        id
    }

    pub fn first_track_of_kind(&self, kind: TrackKind) -> Option<TrackId> {
        self.tracks.iter().find(|t| t.kind == kind).map(|t| t.id)
    }

    pub fn preferred_video_track_for(&self, content: &ClipContent) -> Option<TrackId> {
        let video_tracks: Vec<TrackId> = self
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Video)
            .map(|t| t.id)
            .collect();
        if video_tracks.is_empty() {
            return None;
        }
        match content {
            ClipContent::Video { .. } => Some(video_tracks[0]),
            ClipContent::Image { .. } => Some(*video_tracks.get(1).unwrap_or(&video_tracks[0])),
            ClipContent::Text(_) | ClipContent::Drawing(_) => {
                Some(*video_tracks.last().unwrap_or(&video_tracks[0]))
            }
            ClipContent::Audio { .. } => self.first_track_of_kind(TrackKind::Audio),
        }
    }

    pub fn add_clip_to_track(&mut self, track_id: TrackId, clip: Clip) -> Option<ClipId> {
        let id = clip.id;
        if let Some(track) = self.tracks.iter_mut().find(|t| t.id == track_id) {
            track.clips.push(clip);
            track.clips.sort_by(|a, b| {
                a.start_time
                    .partial_cmp(&b.start_time)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
            return Some(id);
        }
        None
    }

    pub fn delete_clip(&mut self, clip_id: ClipId) -> bool {
        for track in &mut self.tracks {
            if let Some(idx) = track.clips.iter().position(|c| c.id == clip_id) {
                track.clips.remove(idx);
                return true;
            }
        }
        false
    }

    /// Splits a clip at `split_time` into two clips, preserving keyframes and source trim.
    pub fn split_clip(&mut self, clip_id: ClipId, split_time: f64) -> Option<ClipId> {
        let mut found = None;
        for (ti, track) in self.tracks.iter().enumerate() {
            if let Some(ci) = track.clips.iter().position(|c| c.id == clip_id) {
                let c = &track.clips[ci];
                if split_time > c.start_time + 0.05 && split_time < c.end_time() - 0.05 {
                    found = Some((ti, ci));
                }
                break;
            }
        }
        let (ti, ci) = found?;
        let new_id = self.alloc_id();
        let orig = self.tracks[ti].clips[ci].clone();
        let left_dur = split_time - orig.start_time;
        let right_dur = orig.duration - left_dur;
        let mid_transform = orig.evaluate_transform(split_time);

        let mut left = orig.clone();
        left.duration = left_dur;
        left.keyframes.retain(|kf| kf.time_offset <= left_dur + 1e-4);
        if !orig.keyframes.is_empty() {
            left.upsert_keyframe(left_dur, mid_transform, Easing::Linear);
        }

        let mut right = orig;
        right.id = new_id;
        right.name = format!("{} (2)", right.name);
        right.start_time = split_time;
        right.duration = right_dur;
        right.source_in += left_dur;
        let mut right_kfs: Vec<MotionKeyframe> = right
            .keyframes
            .into_iter()
            .filter(|kf| kf.time_offset >= left_dur - 1e-4)
            .map(|mut kf| {
                kf.time_offset = (kf.time_offset - left_dur).max(0.0);
                kf
            })
            .collect();
        if !right_kfs.is_empty() && right_kfs[0].time_offset > 0.01 {
            right_kfs.insert(
                0,
                MotionKeyframe {
                    time_offset: 0.0,
                    transform: mid_transform,
                    easing: Easing::Linear,
                },
            );
        }
        right.keyframes = right_kfs;

        self.tracks[ti].clips[ci] = left;
        self.tracks[ti].clips.insert(ci + 1, right);
        Some(new_id)
    }

    pub fn move_clip_to_track(&mut self, clip_id: ClipId, target_track_id: TrackId) -> bool {
        let target_kind = match self.tracks.iter().find(|t| t.id == target_track_id) {
            Some(t) => t.kind,
            None => return false,
        };
        let mut removed = None;
        for track in &mut self.tracks {
            if let Some(pos) = track.clips.iter().position(|c| c.id == clip_id) {
                let clip_is_audio = matches!(track.clips[pos].content, ClipContent::Audio { .. });
                let compatible = (clip_is_audio && target_kind == TrackKind::Audio)
                    || (!clip_is_audio && target_kind == TrackKind::Video);
                if !compatible {
                    return false;
                }
                if track.id == target_track_id {
                    return true;
                }
                removed = Some(track.clips.remove(pos));
                break;
            }
        }
        if let Some(clip) = removed {
            self.add_clip_to_track(target_track_id, clip);
            return true;
        }
        false
    }

    pub fn to_json_bytes(&self) -> anyhow::Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(self)?)
    }

    pub fn from_json_bytes(bytes: &[u8]) -> anyhow::Result<Self> {
        Ok(serde_json::from_slice(bytes)?)
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn save_to_file(&self, path: &std::path::Path) -> anyhow::Result<()> {
        let json = serde_json::to_string_pretty(self)?;
        std::fs::write(path, json)?;
        Ok(())
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn load_from_file(path: &std::path::Path) -> anyhow::Result<Self> {
        let json = std::fs::read_to_string(path)?;
        let proj = serde_json::from_str(&json)?;
        Ok(proj)
    }
}

/// Simple undo/redo stack holding project snapshots.
#[derive(Debug, Default)]
pub struct UndoHistory {
    undo_stack: Vec<Project>,
    redo_stack: Vec<Project>,
    max_depth: usize,
}

impl UndoHistory {
    pub fn new(max_depth: usize) -> Self {
        Self {
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            max_depth,
        }
    }

    pub fn push(&mut self, snapshot: Project) {
        self.undo_stack.push(snapshot);
        if self.undo_stack.len() > self.max_depth {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
    }

    pub fn undo(&mut self, current: Project) -> Option<Project> {
        let prev = self.undo_stack.pop()?;
        self.redo_stack.push(current);
        Some(prev)
    }

    pub fn redo(&mut self, current: Project) -> Option<Project> {
        let next = self.redo_stack.pop()?;
        self.undo_stack.push(current);
        Some(next)
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }
}
