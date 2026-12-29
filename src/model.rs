use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub type ClipId = u64;
pub type TrackId = u64;
pub type AssetId = u64;
pub type SceneGroupId = u64;
pub type MarkerId = u64;

/// Palette of accent colors for timeline markers.
pub const MARKER_PALETTE: &[[u8; 3]] = &[
    [245, 196, 66],  // Gold
    [90, 210, 145],  // Mint
    [240, 108, 128], // Coral
    [96, 178, 255],  // Azure
    [192, 132, 252], // Lavender
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineMarker {
    pub id: MarkerId,
    pub time: f64,
    pub label: String,
    pub color: [u8; 3],
}

impl TimelineMarker {
    pub fn new(id: MarkerId, time: f64, label: impl Into<String>, color: [u8; 3]) -> Self {
        Self {
            id,
            time: time.max(0.0),
            label: label.into(),
            color,
        }
    }
}

/// Layer compositing blend mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum BlendMode {
    #[default]
    Normal,
    Multiply,
    Screen,
    Overlay,
    Add,
    Difference,
}

impl BlendMode {
    pub const ALL: &'static [BlendMode] = &[
        BlendMode::Normal,
        BlendMode::Multiply,
        BlendMode::Screen,
        BlendMode::Overlay,
        BlendMode::Add,
        BlendMode::Difference,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Multiply => "Multiply",
            Self::Screen => "Screen",
            Self::Overlay => "Overlay",
            Self::Add => "Add (Linear Dodge)",
            Self::Difference => "Difference",
        }
    }
}

/// Normalized edge crop ratios (`0.0` = no crop, up to `0.49` from each side).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, Default)]
pub struct CropRect {
    pub left: f32,
    pub right: f32,
    pub top: f32,
    pub bottom: f32,
}

impl CropRect {
    pub fn is_active(&self) -> bool {
        self.left > 1e-4 || self.right > 1e-4 || self.top > 1e-4 || self.bottom > 1e-4
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum MaskShape {
    #[default]
    None,
    Rectangle,
    Ellipse,
    Polygon,
}

impl MaskShape {
    pub const ALL: &'static [MaskShape] = &[
        MaskShape::None,
        MaskShape::Rectangle,
        MaskShape::Ellipse,
        MaskShape::Polygon,
    ];

    pub fn label(&self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Rectangle => "Rectangle",
            Self::Ellipse => "Ellipse / Circle",
            Self::Polygon => "Polygon / Freeform Mask",
        }
    }
}

/// Animated mask state keyframe in clip-local seconds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaskKeyframe {
    pub time_offset: f64,
    pub center_x: f32,
    pub center_y: f32,
    pub width: f32,
    pub height: f32,
    pub feather: f32,
    #[serde(default)]
    pub points: Vec<[f32; 2]>,
}

/// Normalized geometric mask applied to a clip's source pixels before transform compositing.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipMask {
    pub shape: MaskShape,
    /// Mask center in normalized source coordinates (`0.5, 0.5` = center).
    pub center_x: f32,
    pub center_y: f32,
    /// Normalized mask width/height (`0.05..=1.0`).
    pub width: f32,
    pub height: f32,
    /// Soft edge feathering (`0.0..=0.5`).
    pub feather: f32,
    /// When true, keeps pixels outside the shape and hides pixels inside.
    pub invert: bool,
    /// Normalized polygon vertices `[x, y]` in `0.0..=1.0` when `shape == MaskShape::Polygon`.
    #[serde(default)]
    pub points: Vec<[f32; 2]>,
    /// Optional keyframed mask shapes over clip-local time (rotoscoping / tracking masks).
    #[serde(default)]
    pub keyframes: Vec<MaskKeyframe>,
}

impl Default for ClipMask {
    fn default() -> Self {
        Self {
            shape: MaskShape::None,
            center_x: 0.5,
            center_y: 0.5,
            width: 0.75,
            height: 0.75,
            feather: 0.04,
            invert: false,
            points: Vec::new(),
            keyframes: Vec::new(),
        }
    }
}

impl ClipMask {
    pub fn is_active(&self) -> bool {
        self.shape != MaskShape::None
    }

    pub fn default_polygon_points() -> Vec<[f32; 2]> {
        vec![[0.25, 0.25], [0.75, 0.25], [0.75, 0.75], [0.25, 0.75]]
    }

    pub fn ensure_polygon_points(&mut self) {
        if self.points.len() < 3 {
            self.points = Self::default_polygon_points();
        }
    }

    /// Evaluates the mask at `local_time`, interpolating keyframed mask shapes if any exist.
    pub fn evaluate_at(&self, local_time: f64) -> ClipMask {
        if self.keyframes.is_empty() {
            return self.clone();
        }
        let t = local_time.max(0.0);
        let apply_kf = |kf: &MaskKeyframe| {
            let mut m = self.clone();
            m.center_x = kf.center_x;
            m.center_y = kf.center_y;
            m.width = kf.width;
            m.height = kf.height;
            m.feather = kf.feather;
            if !kf.points.is_empty() {
                m.points = kf.points.clone();
            }
            m
        };
        if t <= self.keyframes[0].time_offset {
            return apply_kf(&self.keyframes[0]);
        }
        let last = &self.keyframes[self.keyframes.len() - 1];
        if t >= last.time_offset {
            return apply_kf(last);
        }
        let idx = self.keyframes.partition_point(|kf| kf.time_offset <= t);
        let a = &self.keyframes[idx - 1];
        let b = &self.keyframes[idx];
        let span = (b.time_offset - a.time_offset).max(1e-6);
        let u = ((t - a.time_offset) / span).clamp(0.0, 1.0) as f32;
        let lerp = |x: f32, y: f32| x + (y - x) * u;
        let mut out = self.clone();
        out.center_x = lerp(a.center_x, b.center_x);
        out.center_y = lerp(a.center_y, b.center_y);
        out.width = lerp(a.width, b.width);
        out.height = lerp(a.height, b.height);
        out.feather = lerp(a.feather, b.feather);
        if a.points.len() == b.points.len() && !a.points.is_empty() {
            out.points = a
                .points
                .iter()
                .zip(b.points.iter())
                .map(|(pa, pb)| [lerp(pa[0], pb[0]), lerp(pa[1], pb[1])])
                .collect();
        } else if !a.points.is_empty() {
            out.points = a.points.clone();
        }
        out
    }

    pub fn upsert_keyframe(&mut self, time_offset: f64) {
        let t = time_offset.max(0.0);
        let kf = MaskKeyframe {
            time_offset: t,
            center_x: self.center_x,
            center_y: self.center_y,
            width: self.width,
            height: self.height,
            feather: self.feather,
            points: self.points.clone(),
        };
        if let Some(existing) = self
            .keyframes
            .iter_mut()
            .find(|k| (k.time_offset - t).abs() < 0.015)
        {
            *existing = kf;
        } else {
            self.keyframes.push(kf);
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
            .position(|k| (k.time_offset - time_offset).abs() <= tolerance)
        {
            self.keyframes.remove(idx);
            true
        } else {
            false
        }
    }
}

/// Palette of pleasant accent colors for newly created scene groups.
pub const SCENE_GROUP_PALETTE: &[[u8; 3]] = &[
    [76, 154, 245],  // Sky Blue
    [72, 198, 152],  // Emerald
    [232, 152, 68],  // Amber
    [176, 114, 236], // Violet
    [232, 98, 128],  // Rose
    [82, 196, 218],  // Cyan
];

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SceneGroup {
    pub id: SceneGroupId,
    pub name: String,
    pub color: [u8; 3],
    pub collapsed: bool,
    pub muted: bool,
    pub hidden: bool,
    pub locked: bool,
}

impl SceneGroup {
    pub fn new(id: SceneGroupId, name: impl Into<String>, color: [u8; 3]) -> Self {
        Self {
            id,
            name: name.into(),
            color,
            collapsed: false,
            muted: false,
            hidden: false,
            locked: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum TransitionKind {
    #[default]
    None,
    // Dissolves & Fades
    CrossDissolve,
    DipToBlack,
    DipToWhite,
    // Directional Wipes
    WipeLeft,
    WipeRight,
    WipeUp,
    WipeDown,
    // Slides
    SlideLeft,
    SlideRight,
    SlideUp,
    SlideDown,
    // Pushes
    PushLeft,
    PushRight,
    // Zooms & Spin
    ZoomIn,
    ZoomOut,
    SpinZoom,
    // Geometric Reveals
    IrisCircle,
    ClockWipe,
    BarnDoors,
    Blinds,
    // Stylized
    Pixelate,
    Glitch,
}

impl TransitionKind {
    pub const ALL: &'static [TransitionKind] = &[
        TransitionKind::None,
        TransitionKind::CrossDissolve,
        TransitionKind::DipToBlack,
        TransitionKind::DipToWhite,
        TransitionKind::WipeLeft,
        TransitionKind::WipeRight,
        TransitionKind::WipeUp,
        TransitionKind::WipeDown,
        TransitionKind::SlideLeft,
        TransitionKind::SlideRight,
        TransitionKind::SlideUp,
        TransitionKind::SlideDown,
        TransitionKind::PushLeft,
        TransitionKind::PushRight,
        TransitionKind::ZoomIn,
        TransitionKind::ZoomOut,
        TransitionKind::SpinZoom,
        TransitionKind::IrisCircle,
        TransitionKind::ClockWipe,
        TransitionKind::BarnDoors,
        TransitionKind::Blinds,
        TransitionKind::Pixelate,
        TransitionKind::Glitch,
    ];

    pub const ACTIVE_ALL: &'static [TransitionKind] = &[
        TransitionKind::CrossDissolve,
        TransitionKind::DipToBlack,
        TransitionKind::DipToWhite,
        TransitionKind::WipeLeft,
        TransitionKind::WipeRight,
        TransitionKind::WipeUp,
        TransitionKind::WipeDown,
        TransitionKind::SlideLeft,
        TransitionKind::SlideRight,
        TransitionKind::SlideUp,
        TransitionKind::SlideDown,
        TransitionKind::PushLeft,
        TransitionKind::PushRight,
        TransitionKind::ZoomIn,
        TransitionKind::ZoomOut,
        TransitionKind::SpinZoom,
        TransitionKind::IrisCircle,
        TransitionKind::ClockWipe,
        TransitionKind::BarnDoors,
        TransitionKind::Blinds,
        TransitionKind::Pixelate,
        TransitionKind::Glitch,
    ];

    pub fn is_active(self) -> bool {
        !matches!(self, Self::None)
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None (Cut)",
            Self::CrossDissolve => "Cross Dissolve / Fade",
            Self::DipToBlack => "Dip to Black",
            Self::DipToWhite => "Dip to White",
            Self::WipeLeft => "Wipe Left",
            Self::WipeRight => "Wipe Right",
            Self::WipeUp => "Wipe Up",
            Self::WipeDown => "Wipe Down",
            Self::SlideLeft => "Slide Left",
            Self::SlideRight => "Slide Right",
            Self::SlideUp => "Slide Up",
            Self::SlideDown => "Slide Down",
            Self::PushLeft => "Push Left",
            Self::PushRight => "Push Right",
            Self::ZoomIn => "Zoom In",
            Self::ZoomOut => "Zoom Out",
            Self::SpinZoom => "Spin & Zoom",
            Self::IrisCircle => "Iris Circle",
            Self::ClockWipe => "Clock Wipe",
            Self::BarnDoors => "Barn Doors",
            Self::Blinds => "Venetian Blinds",
            Self::Pixelate => "Pixelate",
            Self::Glitch => "Digital Glitch",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::None => "Cut",
            Self::CrossDissolve => "Dissolve",
            Self::DipToBlack => "Dip Blk",
            Self::DipToWhite => "Dip Wht",
            Self::WipeLeft => "Wipe L",
            Self::WipeRight => "Wipe R",
            Self::WipeUp => "Wipe U",
            Self::WipeDown => "Wipe D",
            Self::SlideLeft => "Slide L",
            Self::SlideRight => "Slide R",
            Self::SlideUp => "Slide U",
            Self::SlideDown => "Slide D",
            Self::PushLeft => "Push L",
            Self::PushRight => "Push R",
            Self::ZoomIn => "Zoom In",
            Self::ZoomOut => "Zoom Out",
            Self::SpinZoom => "Spin",
            Self::IrisCircle => "Iris",
            Self::ClockWipe => "Clock",
            Self::BarnDoors => "Doors",
            Self::Blinds => "Blinds",
            Self::Pixelate => "Pixelate",
            Self::Glitch => "Glitch",
        }
    }

    pub fn category(self) -> &'static str {
        match self {
            Self::None => "Cut",
            Self::CrossDissolve | Self::DipToBlack | Self::DipToWhite => "Fade & Dip",
            Self::WipeLeft | Self::WipeRight | Self::WipeUp | Self::WipeDown => "Wipe",
            Self::SlideLeft
            | Self::SlideRight
            | Self::SlideUp
            | Self::SlideDown
            | Self::PushLeft
            | Self::PushRight => "Slide & Push",
            Self::ZoomIn | Self::ZoomOut | Self::SpinZoom => "Zoom & Spin",
            Self::IrisCircle | Self::ClockWipe | Self::BarnDoors | Self::Blinds => "Geometric",
            Self::Pixelate | Self::Glitch => "Stylized",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ClipTransition {
    pub kind: TransitionKind,
    /// Transition duration in seconds
    pub duration: f64,
    pub easing: Easing,
}

impl Default for ClipTransition {
    fn default() -> Self {
        Self {
            kind: TransitionKind::None,
            duration: 0.75,
            easing: Easing::EaseInOut,
        }
    }
}

impl ClipTransition {
    pub fn new(kind: TransitionKind, duration: f64) -> Self {
        Self {
            kind,
            duration: duration.max(0.05),
            easing: Easing::EaseInOut,
        }
    }

    pub fn with_easing(mut self, easing: Easing) -> Self {
        self.easing = easing;
        self
    }

    pub fn is_active(&self) -> bool {
        self.kind.is_active() && self.duration > 0.001
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ResolutionPreset {
    Uhd4K,
    Cinema4KDci,
    Ultrawide1440p,
    Qhd1440p,
    FullHd1080p,
    Hd720p,
    Sd480p,
    Low360p,
    Vertical1080x1920,
    Vertical720x1280,
    Portrait4x5,
    Square1080,
    Classic4x3,
    Cinema2K,
    GifCompact480,
    Custom,
}

impl ResolutionPreset {
    pub const ALL: &'static [ResolutionPreset] = &[
        ResolutionPreset::Uhd4K,
        ResolutionPreset::Cinema4KDci,
        ResolutionPreset::Ultrawide1440p,
        ResolutionPreset::Qhd1440p,
        ResolutionPreset::FullHd1080p,
        ResolutionPreset::Hd720p,
        ResolutionPreset::Sd480p,
        ResolutionPreset::Low360p,
        ResolutionPreset::Vertical1080x1920,
        ResolutionPreset::Vertical720x1280,
        ResolutionPreset::Portrait4x5,
        ResolutionPreset::Square1080,
        ResolutionPreset::Classic4x3,
        ResolutionPreset::Cinema2K,
        ResolutionPreset::GifCompact480,
        ResolutionPreset::Custom,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Uhd4K => "4K UHD (3840x2160, 16:9)",
            Self::Cinema4KDci => "Cinema 4K DCI (4096x2160)",
            Self::Ultrawide1440p => "Ultrawide 21:9 (3440x1440)",
            Self::Qhd1440p => "1440p QHD (2560x1440, 16:9)",
            Self::FullHd1080p => "1080p Full HD (1920x1080, 16:9)",
            Self::Hd720p => "720p HD (1280x720, 16:9)",
            Self::Sd480p => "480p SD (854x480, 16:9)",
            Self::Low360p => "360p Web (640x360, 16:9)",
            Self::Vertical1080x1920 => "Vertical Full HD (1080x1920, 9:16)",
            Self::Vertical720x1280 => "Vertical HD (720x1280, 9:16)",
            Self::Portrait4x5 => "Portrait 4:5 (1080x1350, Instagram)",
            Self::Square1080 => "Square (1080x1080, 1:1)",
            Self::Classic4x3 => "Classic 4:3 (1440x1080)",
            Self::Cinema2K => "Cinema 2K DCI (2048x1080)",
            Self::GifCompact480 => "Compact Web / GIF (480x270)",
            Self::Custom => "Custom Resolution",
        }
    }

    pub fn dimensions(self) -> Option<(u32, u32)> {
        match self {
            Self::Uhd4K => Some((3840, 2160)),
            Self::Cinema4KDci => Some((4096, 2160)),
            Self::Ultrawide1440p => Some((3440, 1440)),
            Self::Qhd1440p => Some((2560, 1440)),
            Self::FullHd1080p => Some((1920, 1080)),
            Self::Hd720p => Some((1280, 720)),
            Self::Sd480p => Some((854, 480)),
            Self::Low360p => Some((640, 360)),
            Self::Vertical1080x1920 => Some((1080, 1920)),
            Self::Vertical720x1280 => Some((720, 1280)),
            Self::Portrait4x5 => Some((1080, 1350)),
            Self::Square1080 => Some((1080, 1080)),
            Self::Classic4x3 => Some((1440, 1080)),
            Self::Cinema2K => Some((2048, 1080)),
            Self::GifCompact480 => Some((480, 270)),
            Self::Custom => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExportFormat {
    AviMjpeg,
    Mp4H264,
    Mp4Hevc,
    WebmVp9,
    WebmVp8,
    MovH264,
    MovProRes,
    MkvH264,
    Y4mRaw,
    AnimatedGif,
    PngSequence,
    JpegSequence,
    WavAudio,
    Mp3Audio,
    FlacAudio,
    StillPng,
    StillJpeg,
}

impl ExportFormat {
    pub const ALL: &'static [ExportFormat] = &[
        ExportFormat::Mp4H264,
        ExportFormat::Mp4Hevc,
        ExportFormat::WebmVp9,
        ExportFormat::WebmVp8,
        ExportFormat::MovH264,
        ExportFormat::MovProRes,
        ExportFormat::MkvH264,
        ExportFormat::AviMjpeg,
        ExportFormat::Y4mRaw,
        ExportFormat::AnimatedGif,
        ExportFormat::PngSequence,
        ExportFormat::JpegSequence,
        ExportFormat::WavAudio,
        ExportFormat::Mp3Audio,
        ExportFormat::FlacAudio,
        ExportFormat::StillPng,
        ExportFormat::StillJpeg,
    ];

    pub const WEB_SUPPORTED: &'static [ExportFormat] = &[
        ExportFormat::WebmVp9,
        ExportFormat::Mp4H264,
        ExportFormat::AviMjpeg,
        ExportFormat::Y4mRaw,
        ExportFormat::AnimatedGif,
        ExportFormat::PngSequence,
        ExportFormat::JpegSequence,
        ExportFormat::WavAudio,
        ExportFormat::StillPng,
        ExportFormat::StillJpeg,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Mp4H264 => "MP4 (H.264 + AAC, ffmpeg)",
            Self::Mp4Hevc => "MP4 (H.265 / HEVC + AAC, ffmpeg)",
            Self::WebmVp9 => "WebM (VP9 + Opus, ffmpeg)",
            Self::WebmVp8 => "WebM (VP8 + Vorbis, ffmpeg)",
            Self::MovH264 => "MOV (H.264 + AAC, ffmpeg)",
            Self::MovProRes => "MOV (Apple ProRes 422 HQ + PCM, ffmpeg)",
            Self::MkvH264 => "MKV (Matroska H.264 + FLAC, ffmpeg)",
            Self::AviMjpeg => "AVI (MJPEG + PCM Audio, built-in)",
            Self::Y4mRaw => "Y4M (YUV4MPEG2 Raw 4:2:0, built-in)",
            Self::AnimatedGif => "Animated GIF (built-in)",
            Self::PngSequence => "PNG Frame Sequence + WAV (built-in)",
            Self::JpegSequence => "JPEG Frame Sequence + WAV (built-in)",
            Self::WavAudio => "Audio Only: WAV (16-bit PCM, built-in)",
            Self::Mp3Audio => "Audio Only: MP3 (ffmpeg)",
            Self::FlacAudio => "Audio Only: FLAC Lossless (ffmpeg)",
            Self::StillPng => "Still Frame Snapshot: PNG (built-in)",
            Self::StillJpeg => "Still Frame Snapshot: JPEG (built-in)",
        }
    }

    pub fn web_label(self) -> &'static str {
        match self {
            Self::WebmVp9 => "WebM (VP9/VP8 Browser MediaRecorder)",
            Self::Mp4H264 => "MP4 (H.264 Browser MediaRecorder)",
            Self::AviMjpeg => "AVI (MJPEG + PCM Audio, pure-Rust)",
            Self::Y4mRaw => "Y4M (YUV4MPEG2 Raw 4:2:0, pure-Rust)",
            Self::AnimatedGif => "Animated GIF (pure-Rust)",
            Self::PngSequence => "PNG Frame Sequence + WAV (.zip, pure-Rust)",
            Self::JpegSequence => "JPEG Frame Sequence + WAV (.zip, pure-Rust)",
            Self::WavAudio => "Audio Only: WAV 16-bit PCM (pure-Rust)",
            Self::StillPng => "Current Frame Snapshot: PNG (pure-Rust)",
            Self::StillJpeg => "Current Frame Snapshot: JPEG (pure-Rust)",
            other => other.label(),
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Mp4H264 | Self::Mp4Hevc => "mp4",
            Self::AviMjpeg => "avi",
            Self::WebmVp9 | Self::WebmVp8 => "webm",
            Self::MovH264 | Self::MovProRes => "mov",
            Self::MkvH264 => "mkv",
            Self::Y4mRaw => "y4m",
            Self::AnimatedGif => "gif",
            Self::PngSequence | Self::StillPng => "png",
            Self::JpegSequence | Self::StillJpeg => "jpg",
            Self::WavAudio => "wav",
            Self::Mp3Audio => "mp3",
            Self::FlacAudio => "flac",
        }
    }

    pub fn web_extension(self) -> &'static str {
        match self {
            Self::PngSequence | Self::JpegSequence => "zip",
            other => other.extension(),
        }
    }

    pub fn mime_type(self) -> &'static str {
        match self {
            Self::AviMjpeg => "video/x-msvideo",
            Self::AnimatedGif => "image/gif",
            Self::PngSequence | Self::JpegSequence => "application/zip",
            Self::Mp4H264 | Self::Mp4Hevc => "video/mp4",
            Self::WebmVp9 | Self::WebmVp8 => "video/webm",
            Self::MovH264 | Self::MovProRes => "video/quicktime",
            Self::MkvH264 => "video/x-matroska",
            Self::Y4mRaw => "video/x-raw-yuv",
            Self::WavAudio => "audio/wav",
            Self::Mp3Audio => "audio/mpeg",
            Self::FlacAudio => "audio/flac",
            Self::StillPng => "image/png",
            Self::StillJpeg => "image/jpeg",
        }
    }

    pub fn requires_ffmpeg(self) -> bool {
        matches!(
            self,
            Self::Mp4H264
                | Self::Mp4Hevc
                | Self::WebmVp9
                | Self::WebmVp8
                | Self::MovH264
                | Self::MovProRes
                | Self::MkvH264
                | Self::Mp3Audio
                | Self::FlacAudio
        )
    }

    pub fn is_audio_only(self) -> bool {
        matches!(self, Self::WavAudio | Self::Mp3Audio | Self::FlacAudio)
    }

    pub fn is_still_image(self) -> bool {
        matches!(self, Self::StillPng | Self::StillJpeg)
    }

    pub fn supports_audio(self) -> bool {
        !matches!(
            self,
            Self::AnimatedGif | Self::Y4mRaw | Self::StillPng | Self::StillJpeg
        )
    }
}

/// FFmpeg / GIF encoder speed vs compression efficiency trade-off.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum EncoderSpeedPreset {
    Ultrafast,
    Fast,
    #[default]
    Medium,
    Slow,
    Best,
}

impl EncoderSpeedPreset {
    pub const ALL: &'static [EncoderSpeedPreset] = &[
        EncoderSpeedPreset::Ultrafast,
        EncoderSpeedPreset::Fast,
        EncoderSpeedPreset::Medium,
        EncoderSpeedPreset::Slow,
        EncoderSpeedPreset::Best,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ultrafast => "Ultrafast (Draft)",
            Self::Fast => "Fast",
            Self::Medium => "Balanced (Medium)",
            Self::Slow => "Slow (Smaller File)",
            Self::Best => "Best Quality (Slower)",
        }
    }

    pub fn ffmpeg_x264_preset(self) -> &'static str {
        match self {
            Self::Ultrafast => "ultrafast",
            Self::Fast => "fast",
            Self::Medium => "medium",
            Self::Slow => "slow",
            Self::Best => "veryslow",
        }
    }

    pub fn ffmpeg_vpx_cpu_used(self) -> &'static str {
        match self {
            Self::Ultrafast => "5",
            Self::Fast => "4",
            Self::Medium => "2",
            Self::Slow => "1",
            Self::Best => "0",
        }
    }
}

/// Video bitrate / rate control mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RateControlMode {
    /// Constant visual quality (CRF / JPEG quality slider).
    #[default]
    QualityCrf,
    /// Explicit target video bitrate in kbps (great for platform upload caps).
    TargetBitrate,
}

impl RateControlMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::QualityCrf => "Constant Quality (CRF / %)",
            Self::TargetBitrate => "Target Bitrate (kbps)",
        }
    }
}

/// Output audio channel configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AudioChannelLayout {
    #[default]
    Stereo,
    Mono,
}

impl AudioChannelLayout {
    pub fn label(self) -> &'static str {
        match self {
            Self::Stereo => "Stereo (2.0)",
            Self::Mono => "Mono (1.0 Downmix)",
        }
    }
}

/// One-click delivery presets tailored to common platforms and workflows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportDeliveryPreset {
    YouTube1080p,
    YouTube4K60,
    ShortsReelsTikTok,
    InstagramPortrait4x5,
    DiscordCompact,
    WebGifLoop,
    ProResMaster,
    PodcastWav,
    ThumbnailPng,
}

impl ExportDeliveryPreset {
    pub const ALL: &'static [ExportDeliveryPreset] = &[
        ExportDeliveryPreset::YouTube1080p,
        ExportDeliveryPreset::YouTube4K60,
        ExportDeliveryPreset::ShortsReelsTikTok,
        ExportDeliveryPreset::InstagramPortrait4x5,
        ExportDeliveryPreset::DiscordCompact,
        ExportDeliveryPreset::WebGifLoop,
        ExportDeliveryPreset::ProResMaster,
        ExportDeliveryPreset::PodcastWav,
        ExportDeliveryPreset::ThumbnailPng,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::YouTube1080p => "YouTube 1080p",
            Self::YouTube4K60 => "YouTube 4K 60fps",
            Self::ShortsReelsTikTok => "Shorts / Reels (9:16)",
            Self::InstagramPortrait4x5 => "Instagram (4:5)",
            Self::DiscordCompact => "Discord / Web (Compact)",
            Self::WebGifLoop => "Web GIF Loop",
            Self::ProResMaster => "ProRes 422 Master",
            Self::PodcastWav => "Podcast Audio (WAV)",
            Self::ThumbnailPng => "Thumbnail (PNG)",
        }
    }

    pub fn apply_to(self, settings: &mut ExportSettings, has_ffmpeg: bool, is_wasm: bool) {
        let video_fmt = if has_ffmpeg || is_wasm {
            ExportFormat::Mp4H264
        } else {
            ExportFormat::AviMjpeg
        };
        let set_ext = |s: &mut ExportSettings, stem: &str| {
            let ext = if is_wasm {
                s.format.web_extension()
            } else {
                s.format.extension()
            };
            s.output_path = PathBuf::from(format!("{stem}.{ext}"));
        };

        match self {
            Self::YouTube1080p => {
                settings.preset = ResolutionPreset::FullHd1080p;
                settings.width = 1920;
                settings.height = 1080;
                settings.fps = 30.0;
                settings.format = video_fmt;
                settings.quality = 88;
                settings.rate_control = RateControlMode::QualityCrf;
                settings.video_bitrate_kbps = 12_000;
                settings.encoder_preset = EncoderSpeedPreset::Medium;
                settings.include_audio = true;
                settings.audio_bitrate_kbps = 192;
                settings.audio_channels = AudioChannelLayout::Stereo;
                settings.audio_normalize_lufs = Some(-14.0);
                set_ext(settings, "youtube_1080p");
            }
            Self::YouTube4K60 => {
                settings.preset = ResolutionPreset::Uhd4K;
                settings.width = 3840;
                settings.height = 2160;
                settings.fps = 60.0;
                settings.format = if has_ffmpeg && !is_wasm {
                    ExportFormat::Mp4Hevc
                } else {
                    video_fmt
                };
                settings.quality = 90;
                settings.rate_control = RateControlMode::QualityCrf;
                settings.video_bitrate_kbps = 45_000;
                settings.encoder_preset = EncoderSpeedPreset::Medium;
                settings.include_audio = true;
                settings.audio_bitrate_kbps = 256;
                settings.audio_channels = AudioChannelLayout::Stereo;
                settings.audio_normalize_lufs = Some(-14.0);
                set_ext(settings, "youtube_4k60");
            }
            Self::ShortsReelsTikTok => {
                settings.preset = ResolutionPreset::Vertical1080x1920;
                settings.width = 1080;
                settings.height = 1920;
                settings.fps = 30.0;
                settings.format = video_fmt;
                settings.quality = 85;
                settings.rate_control = RateControlMode::QualityCrf;
                settings.video_bitrate_kbps = 10_000;
                settings.include_audio = true;
                settings.audio_bitrate_kbps = 192;
                settings.audio_normalize_lufs = Some(-14.0);
                set_ext(settings, "vertical_short_9x16");
            }
            Self::InstagramPortrait4x5 => {
                settings.preset = ResolutionPreset::Portrait4x5;
                settings.width = 1080;
                settings.height = 1350;
                settings.fps = 30.0;
                settings.format = video_fmt;
                settings.quality = 85;
                settings.rate_control = RateControlMode::QualityCrf;
                settings.video_bitrate_kbps = 8_000;
                settings.include_audio = true;
                settings.audio_bitrate_kbps = 192;
                set_ext(settings, "instagram_4x5");
            }
            Self::DiscordCompact => {
                settings.preset = ResolutionPreset::Hd720p;
                settings.width = 1280;
                settings.height = 720;
                settings.fps = 30.0;
                settings.format = video_fmt;
                settings.quality = 68;
                settings.rate_control = RateControlMode::TargetBitrate;
                settings.video_bitrate_kbps = 2_500;
                settings.encoder_preset = EncoderSpeedPreset::Fast;
                settings.include_audio = true;
                settings.audio_bitrate_kbps = 128;
                set_ext(settings, "discord_720p");
            }
            Self::WebGifLoop => {
                settings.preset = ResolutionPreset::GifCompact480;
                settings.width = 480;
                settings.height = 270;
                settings.fps = 15.0;
                settings.format = ExportFormat::AnimatedGif;
                settings.gif_loop = true;
                settings.gif_speed = 10;
                settings.include_audio = false;
                set_ext(settings, "animation_loop");
            }
            Self::ProResMaster => {
                settings.preset = ResolutionPreset::FullHd1080p;
                settings.width = 1920;
                settings.height = 1080;
                settings.fps = 30.0;
                settings.format = if has_ffmpeg && !is_wasm {
                    ExportFormat::MovProRes
                } else {
                    ExportFormat::Y4mRaw
                };
                settings.quality = 100;
                settings.include_audio = true;
                settings.audio_channels = AudioChannelLayout::Stereo;
                set_ext(settings, "master_prores");
            }
            Self::PodcastWav => {
                settings.format = ExportFormat::WavAudio;
                settings.include_audio = true;
                settings.audio_sample_rate = 48_000;
                settings.audio_channels = AudioChannelLayout::Stereo;
                settings.audio_normalize_lufs = Some(-16.0);
                set_ext(settings, "podcast_audio");
            }
            Self::ThumbnailPng => {
                settings.preset = ResolutionPreset::FullHd1080p;
                settings.width = 1920;
                settings.height = 1080;
                settings.format = ExportFormat::StillPng;
                settings.include_audio = false;
                set_ext(settings, "thumbnail");
            }
        }
    }
}

fn default_video_bitrate_kbps() -> u32 {
    8_000
}

fn default_audio_bitrate_kbps() -> u32 {
    192
}

fn default_gif_loop() -> bool {
    true
}

fn default_gif_speed() -> u8 {
    10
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
    /// When true, exports only the project's In/Out work area instead of the full timeline.
    #[serde(default)]
    pub export_work_area_only: bool,
    /// Rate control strategy (`QualityCrf` or `TargetBitrate`).
    #[serde(default)]
    pub rate_control: RateControlMode,
    /// Target video bitrate in kbps when `rate_control == TargetBitrate` (also used by Web MediaRecorder).
    #[serde(default = "default_video_bitrate_kbps")]
    pub video_bitrate_kbps: u32,
    /// Encoder speed vs compression trade-off (FFmpeg presets / VPx cpu-used).
    #[serde(default)]
    pub encoder_preset: EncoderSpeedPreset,
    /// Audio bitrate in kbps for lossy codecs (AAC, Opus, Vorbis, MP3).
    #[serde(default = "default_audio_bitrate_kbps")]
    pub audio_bitrate_kbps: u32,
    /// Output audio sample rate in Hz (`0` = match project sample rate).
    #[serde(default)]
    pub audio_sample_rate: u32,
    /// Stereo (2.0) or Mono (1.0) audio mixdown.
    #[serde(default)]
    pub audio_channels: AudioChannelLayout,
    /// Optional master loudness normalization target in LUFS (e.g., `-14.0` streaming, `-16.0` podcast, `-23.0` broadcast).
    #[serde(default)]
    pub audio_normalize_lufs: Option<f32>,
    /// Infinite loop for Animated GIF exports (`false` = play once).
    #[serde(default = "default_gif_loop")]
    pub gif_loop: bool,
    /// GIF quantization speed (`1` = highest quality/slowest, `30` = fastest).
    #[serde(default = "default_gif_speed")]
    pub gif_speed: u8,
    /// Burn a `HH:MM:SS:FF` review timecode stamp onto exported video frames.
    #[serde(default)]
    pub burn_timecode: bool,
    /// Optional subtle corner watermark text rendered onto exported video frames.
    #[serde(default)]
    pub watermark_text: String,
    /// When true, also exports a matching `.srt` subtitle sidecar file if text layers exist.
    #[serde(default)]
    pub export_subtitles_sidecar: bool,
    /// Timestamp (seconds) used when exporting a Still PNG / JPEG frame snapshot.
    #[serde(default)]
    pub snapshot_time: Option<f64>,
    /// Container metadata title (written via FFmpeg `-metadata title=...`).
    #[serde(default)]
    pub metadata_title: String,
    /// Container metadata author/artist (written via FFmpeg `-metadata artist=...`).
    #[serde(default)]
    pub metadata_author: String,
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
            export_work_area_only: false,
            rate_control: RateControlMode::QualityCrf,
            video_bitrate_kbps: default_video_bitrate_kbps(),
            encoder_preset: EncoderSpeedPreset::Medium,
            audio_bitrate_kbps: default_audio_bitrate_kbps(),
            audio_sample_rate: 0,
            audio_channels: AudioChannelLayout::Stereo,
            audio_normalize_lufs: None,
            gif_loop: true,
            gif_speed: default_gif_speed(),
            burn_timecode: false,
            watermark_text: String::new(),
            export_subtitles_sidecar: false,
            snapshot_time: None,
            metadata_title: String::new(),
            metadata_author: String::new(),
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

fn default_track_gain() -> f32 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Track {
    pub id: TrackId,
    pub name: String,
    pub kind: TrackKind,
    pub muted: bool,
    /// When any track has `solo == true`, all non-solo tracks are muted during audio mixing.
    #[serde(default)]
    pub solo: bool,
    /// Track-level mixer fader gain (`0.0..=2.0`, default `1.0`).
    #[serde(default = "default_track_gain")]
    pub gain: f32,
    /// Track-level stereo pan (`-1.0..=1.0`, default `0.0`).
    #[serde(default)]
    pub pan: f32,
    pub hidden: bool,
    pub locked: bool,
    #[serde(default)]
    pub scene_group_id: Option<SceneGroupId>,
    /// Optional track-level video effect stack applied to the composited track output.
    #[serde(default)]
    pub effects: Vec<VideoEffect>,
    pub clips: Vec<Clip>,
}

impl Track {
    pub fn new(id: TrackId, name: impl Into<String>, kind: TrackKind) -> Self {
        Self {
            id,
            name: name.into(),
            kind,
            muted: false,
            solo: false,
            gain: 1.0,
            pan: 0.0,
            hidden: false,
            locked: false,
            scene_group_id: None,
            effects: Vec::new(),
            clips: Vec::new(),
        }
    }

    pub fn has_active_effects(&self) -> bool {
        self.effects.iter().any(|e| e.is_active())
    }

    pub fn active_effect_count(&self) -> usize {
        self.effects.iter().filter(|e| e.is_active()).count()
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Easing {
    Linear,
    EaseIn,
    EaseOut,
    EaseInOut,
    Hold,
    /// Custom cubic-Bezier easing curve with control points `P1=(x1/100, y1/100)`, `P2=(x2/100, y2/100)`.
    CubicBezier {
        x1: i16,
        y1: i16,
        x2: i16,
        y2: i16,
    },
}

impl Easing {
    pub const ALL: &'static [Easing] = &[
        Easing::Linear,
        Easing::EaseIn,
        Easing::EaseOut,
        Easing::EaseInOut,
        Easing::Hold,
        Easing::CubicBezier {
            x1: 42,
            y1: 0,
            x2: 58,
            y2: 100,
        },
    ];

    pub fn smooth_bezier() -> Self {
        Self::CubicBezier {
            x1: 42,
            y1: 0,
            x2: 58,
            y2: 100,
        }
    }

    pub fn to_bezier_controls(self) -> (f32, f32, f32, f32) {
        match self {
            Self::Linear => (0.25, 0.25, 0.75, 0.75),
            Self::EaseIn => (0.42, 0.0, 1.0, 1.0),
            Self::EaseOut => (0.0, 0.0, 0.58, 1.0),
            Self::EaseInOut => (0.42, 0.0, 0.58, 1.0),
            Self::Hold => (0.0, 0.0, 0.0, 0.0),
            Self::CubicBezier { x1, y1, x2, y2 } => (
                (x1 as f32 / 100.0).clamp(0.0, 1.0),
                (y1 as f32 / 100.0).clamp(-0.6, 1.6),
                (x2 as f32 / 100.0).clamp(0.0, 1.0),
                (y2 as f32 / 100.0).clamp(-0.6, 1.6),
            ),
        }
    }

    pub fn from_bezier_controls(x1: f32, y1: f32, x2: f32, y2: f32) -> Self {
        Self::CubicBezier {
            x1: (x1.clamp(0.0, 1.0) * 100.0).round() as i16,
            y1: (y1.clamp(-0.6, 1.6) * 100.0).round() as i16,
            x2: (x2.clamp(0.0, 1.0) * 100.0).round() as i16,
            y2: (y2.clamp(-0.6, 1.6) * 100.0).round() as i16,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::EaseIn => "Ease In",
            Self::EaseOut => "Ease Out",
            Self::EaseInOut => "Ease In-Out",
            Self::Hold => "Hold (Step)",
            Self::CubicBezier { .. } => "Cubic Bezier",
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
            Self::CubicBezier { .. } => {
                let (x1, y1, x2, y2) = self.to_bezier_controls();
                eval_cubic_bezier(x1, y1, x2, y2, t)
            }
        }
    }
}

/// Evaluates CSS/motion-graphics cubic-bezier `(x1, y1, x2, y2)` at normalized time `t`.
pub fn eval_cubic_bezier(x1: f32, y1: f32, x2: f32, y2: f32, t: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    // Binary search for curve parameter u where x(u) == t (always monotonic for x1,x2 in [0,1])
    let sample_x = |u: f32| {
        let inv = 1.0 - u;
        3.0 * inv * inv * u * x1 + 3.0 * inv * u * u * x2 + u * u * u
    };
    let sample_y = |u: f32| {
        let inv = 1.0 - u;
        3.0 * inv * inv * u * y1 + 3.0 * inv * u * u * y2 + u * u * u
    };
    let mut lo = 0.0_f32;
    let mut hi = 1.0_f32;
    for _ in 0..14 {
        let mid = 0.5 * (lo + hi);
        if sample_x(mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    sample_y(0.5 * (lo + hi))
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum TextAnimationKind {
    #[default]
    None,
    Typewriter,
    WordByWord,
    FadeIn,
    SlideUp,
    PopScale,
}

impl TextAnimationKind {
    pub const ALL: &'static [TextAnimationKind] = &[
        TextAnimationKind::None,
        TextAnimationKind::Typewriter,
        TextAnimationKind::WordByWord,
        TextAnimationKind::FadeIn,
        TextAnimationKind::SlideUp,
        TextAnimationKind::PopScale,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None (Static)",
            Self::Typewriter => "Typewriter Reveal",
            Self::WordByWord => "Word-by-Word Pop",
            Self::FadeIn => "Fade In",
            Self::SlideUp => "Slide Up & Fade",
            Self::PopScale => "Pop Scale Bounce",
        }
    }
}

fn default_line_height_mult() -> f32 {
    1.25
}

fn default_text_anim_duration() -> f64 {
    0.8
}

fn default_shadow_color() -> [u8; 4] {
    [0, 0, 0, 180]
}

fn default_shadow_offset() -> f32 {
    0.004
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
    /// Drop shadow behind glyphs
    #[serde(default)]
    pub shadow_enabled: bool,
    #[serde(default = "default_shadow_color")]
    pub shadow_color: [u8; 4],
    #[serde(default = "default_shadow_offset")]
    pub shadow_offset_x_rel: f32,
    #[serde(default = "default_shadow_offset")]
    pub shadow_offset_y_rel: f32,
    /// Extra letter spacing as fraction of canvas height (`-0.01..=0.05`)
    #[serde(default)]
    pub letter_spacing_rel: f32,
    /// Line height multiplier (`0.8..=2.5`, default `1.25`)
    #[serde(default = "default_line_height_mult")]
    pub line_height_mult: f32,
    /// Built-in text entrance animation preset
    #[serde(default)]
    pub animation: TextAnimationKind,
    /// Duration of the entrance animation in seconds
    #[serde(default = "default_text_anim_duration")]
    pub animation_duration: f64,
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
            shadow_enabled: false,
            shadow_color: default_shadow_color(),
            shadow_offset_x_rel: default_shadow_offset(),
            shadow_offset_y_rel: default_shadow_offset(),
            letter_spacing_rel: 0.0,
            line_height_mult: default_line_height_mult(),
            animation: TextAnimationKind::None,
            animation_duration: default_text_anim_duration(),
        }
    }
}

/// Reusable animated motion-graphics templates built from styled text & transforms.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum MotionGraphicTemplate {
    LowerThirdModern,
    LowerThirdNews,
    CalloutBadge,
    TitleCardCinema,
    SubscribeBanner,
}

impl MotionGraphicTemplate {
    pub const ALL: &'static [MotionGraphicTemplate] = &[
        MotionGraphicTemplate::LowerThirdModern,
        MotionGraphicTemplate::LowerThirdNews,
        MotionGraphicTemplate::CalloutBadge,
        MotionGraphicTemplate::TitleCardCinema,
        MotionGraphicTemplate::SubscribeBanner,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::LowerThirdModern => "Lower Third (Modern)",
            Self::LowerThirdNews => "Lower Third (Breaking News)",
            Self::CalloutBadge => "Callout Badge (Pop)",
            Self::TitleCardCinema => "Cinema Title Card",
            Self::SubscribeBanner => "Subscribe / CTA Banner",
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

fn default_drawing_playback_speed() -> f64 {
    1.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrawingStroke {
    pub tool: DrawingTool,
    pub color: [u8; 4],
    /// Stroke width as fraction of canvas height (e.g., 0.008)
    pub width_rel: f32,
    /// Points in normalized canvas coordinates [0.0..=1.0, 0.0..=1.0]
    pub points: Vec<[f32; 2]>,
    /// Timestamp (relative to clip start in recorded seconds) when stroke starts
    pub appear_at: f64,
    /// Optional per-point timestamps (matching `points`, in clip-local recorded seconds)
    /// captured when recording drawing operations in real, sped-up, or slowed-down time.
    #[serde(default)]
    pub point_times: Vec<f64>,
    /// Optional timestamp (in clip-local recorded seconds) when this stroke was undone or cleared
    /// during a timed recording session.
    #[serde(default)]
    pub disappear_at: Option<f64>,
}

impl DrawingStroke {
    /// Returns true if this stroke carries recorded timestamps or a timed disappear operation.
    pub fn has_recorded_timing(&self) -> bool {
        (!self.point_times.is_empty() && self.point_times.len() == self.points.len())
            || self.disappear_at.is_some()
    }

    /// Timestamp when the stroke finishes being drawn (ignoring `disappear_at`).
    pub fn finish_draw_time(&self) -> f64 {
        self.point_times
            .last()
            .copied()
            .unwrap_or(self.appear_at)
            .max(self.appear_at)
    }

    /// Latest recorded event timestamp on this stroke (including `disappear_at`).
    pub fn end_time(&self) -> f64 {
        let draw_end = self.finish_draw_time();
        self.disappear_at.map(|d| d.max(draw_end)).unwrap_or(draw_end)
    }

    /// Rescales all recorded timestamps on this stroke by `1.0 / speed_multiplier`
    /// (`speed_multiplier > 1.0` speeds up, `< 1.0` slows down).
    pub fn retime_by_speed(&mut self, speed_multiplier: f64) {
        let speed = speed_multiplier.clamp(0.05, 50.0);
        self.appear_at = (self.appear_at / speed).max(0.0);
        for t in &mut self.point_times {
            *t = (*t / speed).max(0.0);
        }
        if let Some(d) = &mut self.disappear_at {
            *d = (*d / speed).max(0.0);
        }
    }

    /// Shifts all recorded timestamps by `delta`, clamping to `>= 0.0`.
    pub fn shift_timing(&mut self, delta: f64) {
        self.appear_at = (self.appear_at + delta).max(0.0);
        for t in &mut self.point_times {
            *t = (*t + delta).max(0.0);
        }
        if let Some(d) = &mut self.disappear_at {
            *d = (*d + delta).max(0.0);
        }
    }

    /// Inserts an interpolated point at `split_t` if `split_t` falls strictly inside a recorded segment.
    /// Keeps mid-stroke clip splits visually continuous across the cut boundary.
    pub fn insert_interpolated_point_at(&mut self, split_t: f64) {
        if self.point_times.len() != self.points.len() || self.points.len() < 2 {
            return;
        }
        let idx = self.point_times.partition_point(|&t| t <= split_t);
        if idx == 0 || idx >= self.point_times.len() {
            return;
        }
        let t0 = self.point_times[idx - 1];
        let t1 = self.point_times[idx];
        let span = t1 - t0;
        if span <= 1e-6 || (split_t - t0).abs() <= 1e-6 {
            return;
        }
        let frac = ((split_t - t0) / span).clamp(0.0, 1.0) as f32;
        let p0 = self.points[idx - 1];
        let p1 = self.points[idx];
        let mid = [p0[0] + (p1[0] - p0[0]) * frac, p0[1] + (p1[1] - p0[1]) * frac];
        self.points.insert(idx, mid);
        self.point_times.insert(idx, split_t);
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DrawingProperties {
    pub strokes: Vec<DrawingStroke>,
    /// When true, strokes reveal progressively (using recorded timestamps if present, or evenly across clip progress)
    pub animate_reveal: bool,
    /// Playback speed multiplier for recorded drawing operations (`1.0` = recorded speed, `> 1.0` = sped up, `< 1.0` = slowed down).
    #[serde(default = "default_drawing_playback_speed")]
    pub playback_speed: f64,
}

impl Default for DrawingProperties {
    fn default() -> Self {
        Self {
            strokes: Vec::new(),
            animate_reveal: false,
            playback_speed: 1.0,
        }
    }
}

impl DrawingProperties {
    /// Returns true if any stroke has per-point recorded timing or a timed erase/clear timestamp.
    pub fn has_recorded_timing(&self) -> bool {
        self.strokes.iter().any(|s| s.has_recorded_timing())
    }

    /// Returns the total recorded span (in unscaled recorded seconds) across all strokes.
    pub fn recorded_duration(&self) -> f64 {
        self.strokes
            .iter()
            .map(|s| s.end_time())
            .fold(0.0_f64, f64::max)
    }

    /// Returns how long the recorded drawing takes to play back at the current `playback_speed`.
    pub fn effective_playback_duration(&self) -> f64 {
        let speed = self.playback_speed.clamp(0.05, 50.0);
        self.recorded_duration() / speed
    }

    /// Bakes `playback_speed` directly into stroke timestamps and resets `playback_speed` to `1.0`.
    pub fn bake_playback_speed(&mut self) {
        let speed = self.playback_speed.clamp(0.05, 50.0);
        if (speed - 1.0).abs() > 1e-6 {
            for s in &mut self.strokes {
                s.retime_by_speed(speed);
            }
        }
        self.playback_speed = 1.0;
    }

    /// Removes recorded timing and converts the drawing into a static overlay reflecting its final state.
    pub fn clear_recorded_timing(&mut self) {
        self.strokes.retain(|s| s.disappear_at.is_none());
        for s in &mut self.strokes {
            s.appear_at = 0.0;
            s.point_times.clear();
            s.disappear_at = None;
        }
        self.playback_speed = 1.0;
        self.animate_reveal = false;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ChromaKeyFilter {
    /// Whether the chromakey filter is active on this clip.
    pub enabled: bool,
    /// Target RGB color to make transparent (default: green screen `[0, 210, 40]`).
    pub key_color: [u8; 3],
    /// Color distance threshold (`0.0..=1.0`) below which pixels become fully transparent.
    pub similarity: f32,
    /// Soft transition band (`0.0..=1.0`) above `similarity` for smooth anti-aliased edges.
    pub smoothness: f32,
    /// Despill strength (`0.0..=1.0`) to neutralize key-color reflection on remaining foreground edges.
    pub spill_suppression: f32,
    /// Weight (`0.0..=1.0`) given to luminance (Y) difference alongside chrominance (Cb, Cr).
    /// Low values tolerate shadows/highlights on a green/blue screen; high values enable luma keying.
    #[serde(default = "default_chroma_luma_weight")]
    pub luma_weight: f32,
    /// Optional spatial alpha matte blur (`0.0..=1.0`) to soften jagged edges.
    #[serde(default)]
    pub edge_feather: f32,
    /// When true, inverts the matte to keep only the keyed color region.
    #[serde(default)]
    pub invert: bool,
}

fn default_chroma_luma_weight() -> f32 {
    0.20
}

impl Default for ChromaKeyFilter {
    fn default() -> Self {
        Self {
            enabled: false,
            key_color: [0, 210, 40],
            similarity: 0.24,
            smoothness: 0.10,
            spill_suppression: 0.50,
            luma_weight: default_chroma_luma_weight(),
            edge_feather: 0.0,
            invert: false,
        }
    }
}

impl ChromaKeyFilter {
    /// Preset for standard bright / digital green screens.
    pub fn green_screen() -> Self {
        Self {
            enabled: true,
            key_color: [0, 210, 40],
            similarity: 0.24,
            smoothness: 0.10,
            spill_suppression: 0.50,
            luma_weight: 0.20,
            edge_feather: 0.0,
            invert: false,
        }
    }

    /// Preset for classic broadcast studio green screens (`#00B140`).
    pub fn studio_green() -> Self {
        Self {
            enabled: true,
            key_color: [0, 177, 64],
            similarity: 0.22,
            smoothness: 0.10,
            spill_suppression: 0.50,
            luma_weight: 0.20,
            edge_feather: 0.0,
            invert: false,
        }
    }

    /// Preset for studio blue screens (`#0047BB`).
    pub fn blue_screen() -> Self {
        Self {
            enabled: true,
            key_color: [0, 71, 187],
            similarity: 0.24,
            smoothness: 0.10,
            spill_suppression: 0.50,
            luma_weight: 0.20,
            edge_feather: 0.0,
            invert: false,
        }
    }

    /// Preset for magenta screens (`#FF00FF`).
    pub fn magenta_screen() -> Self {
        Self {
            enabled: true,
            key_color: [255, 0, 255],
            similarity: 0.26,
            smoothness: 0.10,
            spill_suppression: 0.50,
            luma_weight: 0.20,
            edge_feather: 0.0,
            invert: false,
        }
    }

    /// Preset for black background removal (uses high luma sensitivity).
    pub fn black_luma() -> Self {
        Self {
            enabled: true,
            key_color: [0, 0, 0],
            similarity: 0.16,
            smoothness: 0.10,
            spill_suppression: 0.0,
            luma_weight: 0.90,
            edge_feather: 0.0,
            invert: false,
        }
    }

    /// Preset for white background removal (uses high luma sensitivity).
    pub fn white_luma() -> Self {
        Self {
            enabled: true,
            key_color: [255, 255, 255],
            similarity: 0.16,
            smoothness: 0.10,
            spill_suppression: 0.0,
            luma_weight: 0.90,
            edge_feather: 0.0,
            invert: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, Default)]
pub enum MirrorMode {
    #[default]
    LeftToRight,
    RightToLeft,
    TopToBottom,
    BottomToTop,
    Quad,
}

impl MirrorMode {
    pub const ALL: &'static [MirrorMode] = &[
        MirrorMode::LeftToRight,
        MirrorMode::RightToLeft,
        MirrorMode::TopToBottom,
        MirrorMode::BottomToTop,
        MirrorMode::Quad,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::LeftToRight => "Left → Right",
            Self::RightToLeft => "Right → Left",
            Self::TopToBottom => "Top → Bottom",
            Self::BottomToTop => "Bottom → Top",
            Self::Quad => "Quad Kaleidoscope",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum VideoEffectKind {
    // Color & Tone
    BrightnessContrast,
    ExposureGamma,
    HueSaturation,
    ColorBalance,
    RgbChannels,
    ColorWheels,
    RgbCurves,
    Lut3D,
    Grayscale,
    Sepia,
    Invert,
    ColorTint,
    Duotone,
    // Blur & Sharpen
    GaussianBlur,
    Sharpen,
    BloomGlow,
    // Stylize & Artistic
    Vignette,
    Pixelate,
    Posterize,
    Solarize,
    EdgeDetect,
    Emboss,
    // Retro & Glitch
    FilmGrain,
    CrtScanlines,
    ChromaticAberration,
    VhsGlitch,
    // Distort & Transform
    Flip,
    Mirror,
    WaveRipple,
    Swirl,
    Fisheye,
}

impl VideoEffectKind {
    pub const ALL: &'static [VideoEffectKind] = &[
        // Color & Tone
        VideoEffectKind::BrightnessContrast,
        VideoEffectKind::ExposureGamma,
        VideoEffectKind::HueSaturation,
        VideoEffectKind::ColorBalance,
        VideoEffectKind::RgbChannels,
        VideoEffectKind::ColorWheels,
        VideoEffectKind::RgbCurves,
        VideoEffectKind::Lut3D,
        VideoEffectKind::Grayscale,
        VideoEffectKind::Sepia,
        VideoEffectKind::Invert,
        VideoEffectKind::ColorTint,
        VideoEffectKind::Duotone,
        // Blur & Sharpen
        VideoEffectKind::GaussianBlur,
        VideoEffectKind::Sharpen,
        VideoEffectKind::BloomGlow,
        // Stylize & Artistic
        VideoEffectKind::Vignette,
        VideoEffectKind::Pixelate,
        VideoEffectKind::Posterize,
        VideoEffectKind::Solarize,
        VideoEffectKind::EdgeDetect,
        VideoEffectKind::Emboss,
        // Retro & Glitch
        VideoEffectKind::FilmGrain,
        VideoEffectKind::CrtScanlines,
        VideoEffectKind::ChromaticAberration,
        VideoEffectKind::VhsGlitch,
        // Distort & Transform
        VideoEffectKind::Flip,
        VideoEffectKind::Mirror,
        VideoEffectKind::WaveRipple,
        VideoEffectKind::Swirl,
        VideoEffectKind::Fisheye,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::BrightnessContrast => "Brightness & Contrast",
            Self::ExposureGamma => "Exposure & Gamma",
            Self::HueSaturation => "Hue / Saturation / Lightness",
            Self::ColorBalance => "Color Temp / Tint / Vibrance",
            Self::RgbChannels => "RGB Channel Mixer",
            Self::ColorWheels => "Color Wheels (Lift / Gamma / Gain)",
            Self::RgbCurves => "RGB & Luma Tone Curves",
            Self::Lut3D => "3D Color LUT (.cube)",
            Self::Grayscale => "Black & White (Grayscale)",
            Self::Sepia => "Sepia Tone",
            Self::Invert => "Invert Colors (Negative)",
            Self::ColorTint => "Color Tint",
            Self::Duotone => "Duotone Gradient Map",
            Self::GaussianBlur => "Soft Blur (Gaussian)",
            Self::Sharpen => "Sharpen (Unsharp Mask)",
            Self::BloomGlow => "Bloom / Highlight Glow",
            Self::Vignette => "Vignette",
            Self::Pixelate => "Pixelate / Mosaic",
            Self::Posterize => "Posterize",
            Self::Solarize => "Solarize",
            Self::EdgeDetect => "Edge Detect / Comic Ink",
            Self::Emboss => "Emboss Relief",
            Self::FilmGrain => "Film Grain",
            Self::CrtScanlines => "CRT Scanlines",
            Self::ChromaticAberration => "Chromatic Aberration (RGB Split)",
            Self::VhsGlitch => "VHS / Digital Glitch",
            Self::Flip => "Flip Horizontal / Vertical",
            Self::Mirror => "Mirror / Kaleidoscope",
            Self::WaveRipple => "Wave / Ripple Distort",
            Self::Swirl => "Swirl / Twirl",
            Self::Fisheye => "Fisheye / Barrel Lens",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::BrightnessContrast => "Bright/Cont",
            Self::ExposureGamma => "Exposure",
            Self::HueSaturation => "Hue/Sat",
            Self::ColorBalance => "Temp/Tint",
            Self::RgbChannels => "RGB",
            Self::ColorWheels => "Wheels",
            Self::RgbCurves => "Curves",
            Self::Lut3D => "3D LUT",
            Self::Grayscale => "B&W",
            Self::Sepia => "Sepia",
            Self::Invert => "Invert",
            Self::ColorTint => "Tint",
            Self::Duotone => "Duotone",
            Self::GaussianBlur => "Blur",
            Self::Sharpen => "Sharpen",
            Self::BloomGlow => "Bloom",
            Self::Vignette => "Vignette",
            Self::Pixelate => "Pixelate",
            Self::Posterize => "Posterize",
            Self::Solarize => "Solarize",
            Self::EdgeDetect => "Edges",
            Self::Emboss => "Emboss",
            Self::FilmGrain => "Grain",
            Self::CrtScanlines => "CRT",
            Self::ChromaticAberration => "RGB Split",
            Self::VhsGlitch => "VHS Glitch",
            Self::Flip => "Flip",
            Self::Mirror => "Mirror",
            Self::WaveRipple => "Wave",
            Self::Swirl => "Swirl",
            Self::Fisheye => "Fisheye",
        }
    }

    pub fn category(self) -> &'static str {
        match self {
            Self::BrightnessContrast
            | Self::ExposureGamma
            | Self::HueSaturation
            | Self::ColorBalance
            | Self::RgbChannels
            | Self::ColorWheels
            | Self::RgbCurves
            | Self::Lut3D
            | Self::Grayscale
            | Self::Sepia
            | Self::Invert
            | Self::ColorTint
            | Self::Duotone => "Color & Tone",
            Self::GaussianBlur | Self::Sharpen | Self::BloomGlow => "Blur & Sharpen",
            Self::Vignette
            | Self::Pixelate
            | Self::Posterize
            | Self::Solarize
            | Self::EdgeDetect
            | Self::Emboss => "Stylize & Artistic",
            Self::FilmGrain
            | Self::CrtScanlines
            | Self::ChromaticAberration
            | Self::VhsGlitch => "Retro & Glitch",
            Self::Flip | Self::Mirror | Self::WaveRipple | Self::Swirl | Self::Fisheye => {
                "Distort & Transform"
            }
        }
    }

    pub fn default_params(self) -> VideoEffectParams {
        match self {
            Self::BrightnessContrast => VideoEffectParams::BrightnessContrast {
                brightness: 0.08,
                contrast: 0.15,
            },
            Self::ExposureGamma => VideoEffectParams::ExposureGamma {
                exposure: 0.3,
                gamma: 1.0,
            },
            Self::HueSaturation => VideoEffectParams::HueSaturation {
                hue_deg: 0.0,
                saturation: 0.30,
                lightness: 0.0,
            },
            Self::ColorBalance => VideoEffectParams::ColorBalance {
                temperature: 0.25,
                tint: 0.0,
                vibrance: 0.20,
            },
            Self::RgbChannels => VideoEffectParams::RgbChannels {
                red: 1.0,
                green: 1.0,
                blue: 1.0,
            },
            Self::ColorWheels => VideoEffectParams::ColorWheels {
                lift: [0.0, 0.0, 0.0],
                gamma: [0.0, 0.0, 0.0],
                gain: [0.0, 0.0, 0.0],
                master_lift: 0.0,
                master_gamma: 0.0,
                master_gain: 0.0,
                saturation: 1.0,
            },
            Self::RgbCurves => VideoEffectParams::RgbCurves {
                luma: [0.0, 0.25, 0.5, 0.75, 1.0],
                red: [0.0, 0.25, 0.5, 0.75, 1.0],
                green: [0.0, 0.25, 0.5, 0.75, 1.0],
                blue: [0.0, 0.25, 0.5, 0.75, 1.0],
            },
            Self::Lut3D => {
                let (name, size, table) = LutPreset::TealOrange.generate_lut(9);
                VideoEffectParams::Lut3D { name, size, table }
            }
            Self::Grayscale => VideoEffectParams::Grayscale,
            Self::Sepia => VideoEffectParams::Sepia,
            Self::Invert => VideoEffectParams::Invert,
            Self::ColorTint => VideoEffectParams::ColorTint {
                color: [40, 175, 235],
            },
            Self::Duotone => VideoEffectParams::Duotone {
                shadow_color: [18, 34, 72],
                highlight_color: [255, 178, 86],
            },
            Self::GaussianBlur => VideoEffectParams::GaussianBlur { radius: 0.22 },
            Self::Sharpen => VideoEffectParams::Sharpen {
                amount: 0.85,
                radius: 0.18,
            },
            Self::BloomGlow => VideoEffectParams::BloomGlow {
                threshold: 0.62,
                intensity: 0.65,
                radius: 0.35,
            },
            Self::Vignette => VideoEffectParams::Vignette {
                intensity: 0.60,
                radius: 0.62,
                softness: 0.45,
            },
            Self::Pixelate => VideoEffectParams::Pixelate { block_size: 0.25 },
            Self::Posterize => VideoEffectParams::Posterize { levels: 5 },
            Self::Solarize => VideoEffectParams::Solarize { threshold: 0.50 },
            Self::EdgeDetect => VideoEffectParams::EdgeDetect {
                strength: 1.0,
                overlay: false,
            },
            Self::Emboss => VideoEffectParams::Emboss { strength: 1.0 },
            Self::FilmGrain => VideoEffectParams::FilmGrain {
                amount: 0.28,
                monochrome: true,
                animated: true,
            },
            Self::CrtScanlines => VideoEffectParams::CrtScanlines {
                intensity: 0.45,
                density: 0.55,
                curvature: 0.15,
            },
            Self::ChromaticAberration => VideoEffectParams::ChromaticAberration {
                offset: 0.30,
                angle_deg: 0.0,
            },
            Self::VhsGlitch => VideoEffectParams::VhsGlitch {
                intensity: 0.45,
                speed: 1.0,
                color_bleed: 0.35,
            },
            Self::Flip => VideoEffectParams::Flip {
                horizontal: true,
                vertical: false,
            },
            Self::Mirror => VideoEffectParams::Mirror {
                mode: MirrorMode::LeftToRight,
            },
            Self::WaveRipple => VideoEffectParams::WaveRipple {
                amplitude: 0.25,
                frequency: 6.0,
                speed: 2.0,
            },
            Self::Swirl => VideoEffectParams::Swirl {
                strength: 0.45,
                radius: 0.65,
            },
            Self::Fisheye => VideoEffectParams::Fisheye { strength: 0.55 },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum VideoEffectParams {
    BrightnessContrast {
        /// -1.0..=1.0
        brightness: f32,
        /// -1.0..=1.0
        contrast: f32,
    },
    ExposureGamma {
        /// -2.0..=2.0 EV stops
        exposure: f32,
        /// 0.2..=3.0 gamma
        gamma: f32,
    },
    HueSaturation {
        /// -180.0..=180.0 degrees
        hue_deg: f32,
        /// -1.0..=2.0 (-1.0 = grayscale, 0.0 = neutral, >0 = boosted)
        saturation: f32,
        /// -1.0..=1.0
        lightness: f32,
    },
    ColorBalance {
        /// -1.0 (cool blue) ..= 1.0 (warm amber)
        temperature: f32,
        /// -1.0 (green) ..= 1.0 (magenta)
        tint: f32,
        /// -1.0..=1.0 smart saturation boost for muted colors
        vibrance: f32,
    },
    RgbChannels {
        /// 0.0..=2.0 channel gain
        red: f32,
        green: f32,
        blue: f32,
    },
    /// 3-way Lift (shadows) / Gamma (midtones) / Gain (highlights) color grading wheels.
    ColorWheels {
        /// RGB shadow lift offset (`-0.5..=0.5`)
        lift: [f32; 3],
        /// RGB midtone gamma offset (`-0.5..=0.5`)
        gamma: [f32; 3],
        /// RGB highlight gain offset (`-0.5..=0.5`)
        gain: [f32; 3],
        /// Master lift (`-0.5..=0.5`)
        master_lift: f32,
        /// Master gamma (`-0.5..=0.5`)
        master_gamma: f32,
        /// Master gain (`-0.5..=0.5`)
        master_gain: f32,
        /// Post-grade saturation (`0.0..=2.0`, default `1.0`)
        saturation: f32,
    },
    /// 5-point Luma / Red / Green / Blue spline tone curves at x = [0.0, 0.25, 0.5, 0.75, 1.0].
    RgbCurves {
        luma: [f32; 5],
        red: [f32; 5],
        green: [f32; 5],
        blue: [f32; 5],
    },
    /// Trilinear-interpolated 3D Color Lookup Table (`.cube` standard ordering: R fastest, then G, then B).
    Lut3D {
        name: String,
        size: usize,
        table: Vec<[f32; 3]>,
    },
    Grayscale,
    Sepia,
    Invert,
    ColorTint {
        color: [u8; 3],
    },
    Duotone {
        shadow_color: [u8; 3],
        highlight_color: [u8; 3],
    },
    GaussianBlur {
        /// 0.0..=1.0 resolution-independent blur radius
        radius: f32,
    },
    Sharpen {
        /// 0.0..=2.5 unsharp mask strength
        amount: f32,
        /// 0.05..=1.0 unsharp mask radius
        radius: f32,
    },
    BloomGlow {
        /// 0.0..=1.0 luminance threshold
        threshold: f32,
        /// 0.0..=2.0 glow intensity
        intensity: f32,
        /// 0.05..=1.0 glow spread radius
        radius: f32,
    },
    Vignette {
        /// 0.0..=1.0 edge darkening intensity
        intensity: f32,
        /// 0.1..=1.2 clear inner radius
        radius: f32,
        /// 0.05..=1.0 falloff softness
        softness: f32,
    },
    Pixelate {
        /// 0.02..=1.0 resolution-independent block size
        block_size: f32,
    },
    Posterize {
        /// 2..=16 color levels per channel
        levels: u8,
    },
    Solarize {
        /// 0.0..=1.0 inversion threshold
        threshold: f32,
    },
    EdgeDetect {
        /// 0.1..=3.0 Sobel gradient gain
        strength: f32,
        /// When true, draws dark comic ink edges over original colors; when false, shows glowing edges on dark background.
        overlay: bool,
    },
    Emboss {
        /// 0.1..=3.0 emboss relief strength
        strength: f32,
    },
    FilmGrain {
        /// 0.0..=1.0 grain amplitude
        amount: f32,
        monochrome: bool,
        animated: bool,
    },
    CrtScanlines {
        /// 0.0..=1.0 scanline darkness
        intensity: f32,
        /// 0.1..=1.0 scanline density
        density: f32,
        /// 0.0..=1.0 subtle CRT screen barrel curvature
        curvature: f32,
    },
    ChromaticAberration {
        /// 0.0..=1.0 RGB split distance
        offset: f32,
        /// 0.0..=360.0 split direction angle
        angle_deg: f32,
    },
    VhsGlitch {
        /// 0.0..=1.0 overall glitch intensity
        intensity: f32,
        /// 0.1..=4.0 animation speed
        speed: f32,
        /// 0.0..=1.0 horizontal chroma smear / RGB split
        color_bleed: f32,
    },
    Flip {
        horizontal: bool,
        vertical: bool,
    },
    Mirror {
        mode: MirrorMode,
    },
    WaveRipple {
        /// 0.0..=1.0 wave displacement amplitude
        amplitude: f32,
        /// 1.0..=24.0 spatial wave frequency
        frequency: f32,
        /// 0.0..=6.0 temporal wave animation speed
        speed: f32,
    },
    Swirl {
        /// -1.0..=1.0 twist angle & direction
        strength: f32,
        /// 0.1..=1.0 active swirl radius
        radius: f32,
    },
    Fisheye {
        /// -1.0 (pincushion) ..= 1.0 (fisheye barrel)
        strength: f32,
    },
}

impl VideoEffectParams {
    pub fn kind(&self) -> VideoEffectKind {
        match self {
            Self::BrightnessContrast { .. } => VideoEffectKind::BrightnessContrast,
            Self::ExposureGamma { .. } => VideoEffectKind::ExposureGamma,
            Self::HueSaturation { .. } => VideoEffectKind::HueSaturation,
            Self::ColorBalance { .. } => VideoEffectKind::ColorBalance,
            Self::RgbChannels { .. } => VideoEffectKind::RgbChannels,
            Self::ColorWheels { .. } => VideoEffectKind::ColorWheels,
            Self::RgbCurves { .. } => VideoEffectKind::RgbCurves,
            Self::Lut3D { .. } => VideoEffectKind::Lut3D,
            Self::Grayscale => VideoEffectKind::Grayscale,
            Self::Sepia => VideoEffectKind::Sepia,
            Self::Invert => VideoEffectKind::Invert,
            Self::ColorTint { .. } => VideoEffectKind::ColorTint,
            Self::Duotone { .. } => VideoEffectKind::Duotone,
            Self::GaussianBlur { .. } => VideoEffectKind::GaussianBlur,
            Self::Sharpen { .. } => VideoEffectKind::Sharpen,
            Self::BloomGlow { .. } => VideoEffectKind::BloomGlow,
            Self::Vignette { .. } => VideoEffectKind::Vignette,
            Self::Pixelate { .. } => VideoEffectKind::Pixelate,
            Self::Posterize { .. } => VideoEffectKind::Posterize,
            Self::Solarize { .. } => VideoEffectKind::Solarize,
            Self::EdgeDetect { .. } => VideoEffectKind::EdgeDetect,
            Self::Emboss { .. } => VideoEffectKind::Emboss,
            Self::FilmGrain { .. } => VideoEffectKind::FilmGrain,
            Self::CrtScanlines { .. } => VideoEffectKind::CrtScanlines,
            Self::ChromaticAberration { .. } => VideoEffectKind::ChromaticAberration,
            Self::VhsGlitch { .. } => VideoEffectKind::VhsGlitch,
            Self::Flip { .. } => VideoEffectKind::Flip,
            Self::Mirror { .. } => VideoEffectKind::Mirror,
            Self::WaveRipple { .. } => VideoEffectKind::WaveRipple,
            Self::Swirl { .. } => VideoEffectKind::Swirl,
            Self::Fisheye { .. } => VideoEffectKind::Fisheye,
        }
    }
}

fn default_effect_mix() -> f32 {
    1.0
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EffectMixKeyframe {
    /// Clip-local time offset in seconds
    pub time_offset: f64,
    /// Effect wet/dry mix (`0.0..=1.0`)
    pub mix: f32,
    pub easing: Easing,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoEffect {
    pub id: u64,
    pub enabled: bool,
    /// Wet/dry blend factor (`0.0` = bypass, `1.0` = full effect) when no mix keyframes exist.
    #[serde(default = "default_effect_mix")]
    pub mix: f32,
    /// Optional animated wet/dry mix keyframes over clip-local time.
    #[serde(default)]
    pub mix_keyframes: Vec<EffectMixKeyframe>,
    pub params: VideoEffectParams,
}

impl VideoEffect {
    pub fn new(id: u64, kind: VideoEffectKind) -> Self {
        let default_mix = match kind {
            VideoEffectKind::ColorTint => 0.40,
            _ => 1.0,
        };
        Self {
            id,
            enabled: true,
            mix: default_mix,
            mix_keyframes: Vec::new(),
            params: kind.default_params(),
        }
    }

    pub fn with_params(id: u64, params: VideoEffectParams, mix: f32) -> Self {
        Self {
            id,
            enabled: true,
            mix: mix.clamp(0.0, 1.0),
            mix_keyframes: Vec::new(),
            params,
        }
    }

    pub fn kind(&self) -> VideoEffectKind {
        self.params.kind()
    }

    pub fn label(&self) -> &'static str {
        self.kind().label()
    }

    pub fn short_label(&self) -> &'static str {
        self.kind().short_label()
    }

    pub fn is_active(&self) -> bool {
        if !self.enabled {
            return false;
        }
        if !self.mix_keyframes.is_empty() {
            return self.mix_keyframes.iter().any(|k| k.mix > 1e-4);
        }
        self.mix > 1e-4
    }

    /// Evaluates the effect's wet/dry mix at clip-local `local_time`.
    pub fn evaluate_mix(&self, local_time: f64) -> f32 {
        if !self.enabled {
            return 0.0;
        }
        if self.mix_keyframes.is_empty() {
            return self.mix.clamp(0.0, 1.0);
        }
        let t = local_time.max(0.0);
        if t <= self.mix_keyframes[0].time_offset {
            return self.mix_keyframes[0].mix.clamp(0.0, 1.0);
        }
        let last = &self.mix_keyframes[self.mix_keyframes.len() - 1];
        if t >= last.time_offset {
            return last.mix.clamp(0.0, 1.0);
        }
        let idx = self
            .mix_keyframes
            .partition_point(|kf| kf.time_offset <= t);
        let a = &self.mix_keyframes[idx - 1];
        let b = &self.mix_keyframes[idx];
        let span = (b.time_offset - a.time_offset).max(1e-6);
        let raw_t = ((t - a.time_offset) / span) as f32;
        let eased = a.easing.apply(raw_t);
        (a.mix + (b.mix - a.mix) * eased).clamp(0.0, 1.0)
    }

    pub fn upsert_mix_keyframe(&mut self, time_offset: f64, mix: f32, easing: Easing) {
        let t = time_offset.max(0.0);
        let mix = mix.clamp(0.0, 1.0);
        if let Some(existing) = self
            .mix_keyframes
            .iter_mut()
            .find(|kf| (kf.time_offset - t).abs() < 0.015)
        {
            existing.mix = mix;
            existing.easing = easing;
        } else {
            self.mix_keyframes.push(EffectMixKeyframe {
                time_offset: t,
                mix,
                easing,
            });
            self.mix_keyframes.sort_by(|a, b| {
                a.time_offset
                    .partial_cmp(&b.time_offset)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
    }

    pub fn remove_mix_keyframe_near(&mut self, time_offset: f64, tolerance: f64) -> bool {
        if let Some(idx) = self
            .mix_keyframes
            .iter()
            .position(|kf| (kf.time_offset - time_offset).abs() <= tolerance)
        {
            self.mix_keyframes.remove(idx);
            true
        } else {
            false
        }
    }

    pub fn reset_to_defaults(&mut self) {
        let kind = self.kind();
        self.params = kind.default_params();
        self.mix_keyframes.clear();
        self.mix = match kind {
            VideoEffectKind::ColorTint => 0.40,
            _ => 1.0,
        };
    }
}

/// Built-in procedural 3D color LUT presets plus `.cube` file parser.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LutPreset {
    Neutral,
    TealOrange,
    KodakWarm,
    FujiCool,
    BleachBypass,
}

impl LutPreset {
    pub const ALL: &'static [LutPreset] = &[
        LutPreset::TealOrange,
        LutPreset::KodakWarm,
        LutPreset::FujiCool,
        LutPreset::BleachBypass,
        LutPreset::Neutral,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Neutral => "Identity (Neutral)",
            Self::TealOrange => "Cinema Teal & Orange",
            Self::KodakWarm => "Kodak 2383 Warm Film",
            Self::FujiCool => "Fuji Eterna Cool",
            Self::BleachBypass => "Bleach Bypass High-Contrast",
        }
    }

    pub fn generate_lut(self, size: usize) -> (String, usize, Vec<[f32; 3]>) {
        let size = size.clamp(2, 33);
        let mut table = Vec::with_capacity(size * size * size);
        let denom = (size - 1) as f32;
        for b_i in 0..size {
            let b = b_i as f32 / denom;
            for g_i in 0..size {
                let g = g_i as f32 / denom;
                for r_i in 0..size {
                    let r = r_i as f32 / denom;
                    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                    let (mut nr, mut ng, mut nb) = (r, g, b);
                    match self {
                        Self::Neutral => {}
                        Self::TealOrange => {
                            let shadow_w = (1.0 - luma).powf(1.4);
                            let hi_w = luma.powf(1.2);
                            nr = (r + 0.14 * hi_w - 0.08 * shadow_w).clamp(0.0, 1.0);
                            ng = (g + 0.03 * hi_w + 0.04 * shadow_w).clamp(0.0, 1.0);
                            nb = (b - 0.12 * hi_w + 0.14 * shadow_w).clamp(0.0, 1.0);
                            // Gentle S-curve
                            nr = s_curve(nr, 0.12);
                            ng = s_curve(ng, 0.12);
                            nb = s_curve(nb, 0.12);
                        }
                        Self::KodakWarm => {
                            nr = s_curve((r * 1.06 + 0.02).clamp(0.0, 1.0), 0.15);
                            ng = s_curve((g * 1.01 + 0.01).clamp(0.0, 1.0), 0.14);
                            nb = s_curve((b * 0.90 + 0.02 * (1.0 - luma)).clamp(0.0, 1.0), 0.14);
                        }
                        Self::FujiCool => {
                            nr = s_curve((r * 0.94 + 0.01).clamp(0.0, 1.0), 0.10);
                            ng = s_curve((g * 1.03 + 0.015).clamp(0.0, 1.0), 0.10);
                            nb = s_curve((b * 1.08 + 0.02).clamp(0.0, 1.0), 0.10);
                        }
                        Self::BleachBypass => {
                            let desat_r = r * 0.45 + luma * 0.55;
                            let desat_g = g * 0.45 + luma * 0.55;
                            let desat_b = b * 0.45 + luma * 0.55;
                            nr = s_curve(desat_r, 0.35);
                            ng = s_curve(desat_g, 0.35);
                            nb = s_curve(desat_b, 0.35);
                        }
                    }
                    table.push([nr.clamp(0.0, 1.0), ng.clamp(0.0, 1.0), nb.clamp(0.0, 1.0)]);
                }
            }
        }
        (self.label().to_string(), size, table)
    }
}

fn s_curve(x: f32, amount: f32) -> f32 {
    let smooth = x * x * (3.0 - 2.0 * x);
    (x * (1.0 - amount) + smooth * amount).clamp(0.0, 1.0)
}

/// Parses an industry-standard Adobe/Resolve `.cube` 3D LUT file.
pub fn parse_cube_lut(input: &str) -> anyhow::Result<(String, usize, Vec<[f32; 3]>)> {
    let mut title = "Custom LUT".to_string();
    let mut size: usize = 0;
    let mut table: Vec<[f32; 3]> = Vec::new();
    let mut domain_min = [0.0_f32; 3];
    let mut domain_max = [1.0_f32; 3];

    for raw_line in input.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(rest) = line.strip_prefix("TITLE") {
            let t = rest.trim().trim_matches('"').trim();
            if !t.is_empty() {
                title = t.to_string();
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("LUT_3D_SIZE") {
            size = rest
                .trim()
                .parse::<usize>()
                .map_err(|_| anyhow::anyhow!("Invalid LUT_3D_SIZE in .cube file"))?;
            continue;
        }
        if let Some(rest) = line.strip_prefix("DOMAIN_MIN") {
            let vals: Vec<f32> = rest
                .split_whitespace()
                .filter_map(|s| s.parse().ok())
                .collect();
            if vals.len() == 3 {
                domain_min = [vals[0], vals[1], vals[2]];
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix("DOMAIN_MAX") {
            let vals: Vec<f32> = rest
                .split_whitespace()
                .filter_map(|s| s.parse().ok())
                .collect();
            if vals.len() == 3 {
                domain_max = [vals[0], vals[1], vals[2]];
            }
            continue;
        }
        if line.starts_with("LUT_1D_SIZE") {
            anyhow::bail!("Only 3D .cube LUTs (LUT_3D_SIZE) are currently supported");
        }
        let nums: Vec<f32> = line
            .split_whitespace()
            .filter_map(|s| s.parse::<f32>().ok())
            .collect();
        if nums.len() == 3 {
            let norm = |v: f32, lo: f32, hi: f32| {
                let span = (hi - lo).abs().max(1e-5);
                ((v - lo) / span).clamp(0.0, 1.0)
            };
            table.push([
                norm(nums[0], domain_min[0], domain_max[0]),
                norm(nums[1], domain_min[1], domain_max[1]),
                norm(nums[2], domain_min[2], domain_max[2]),
            ]);
        }
    }

    if size < 2 || size > 65 {
        anyhow::bail!("Invalid or missing LUT_3D_SIZE ({size}) in .cube file");
    }
    let expected = size * size * size;
    if table.len() != expected {
        anyhow::bail!(
            ".cube LUT entry count mismatch: expected {expected} ({size}^3), got {}",
            table.len()
        );
    }
    Ok((title, size, table))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum EffectPreset {
    CinematicTealOrange,
    VintageFilm,
    NoirBlackWhite,
    CyberpunkNeon,
    VhsTape,
    DreamyGlow,
    Retro8Bit,
    ComicInk,
}

impl EffectPreset {
    pub const ALL: &'static [EffectPreset] = &[
        EffectPreset::CinematicTealOrange,
        EffectPreset::VintageFilm,
        EffectPreset::NoirBlackWhite,
        EffectPreset::CyberpunkNeon,
        EffectPreset::VhsTape,
        EffectPreset::DreamyGlow,
        EffectPreset::Retro8Bit,
        EffectPreset::ComicInk,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::CinematicTealOrange => "Cinematic",
            Self::VintageFilm => "Vintage Film",
            Self::NoirBlackWhite => "Noir B&W",
            Self::CyberpunkNeon => "Cyberpunk",
            Self::VhsTape => "VHS Tape",
            Self::DreamyGlow => "Dreamy Glow",
            Self::Retro8Bit => "Retro 8-Bit",
            Self::ComicInk => "Comic Ink",
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Self::CinematicTealOrange => "Teal & orange duotone lift, punchy contrast, and subtle vignette",
            Self::VintageFilm => "Warm sepia fade, organic film grain, and soft dark corners",
            Self::NoirBlackWhite => "High-contrast monochrome with film grain and dramatic vignette",
            Self::CyberpunkNeon => "Vibrant neon glow, RGB split, and CRT scanlines",
            Self::VhsTape => "Animated VHS glitch distortion, scanlines, chroma split, and grain",
            Self::DreamyGlow => "Soft highlight bloom, warm color balance, and gentle lift",
            Self::Retro8Bit => "Chunky mosaic pixels with posterized 6-level color palette",
            Self::ComicInk => "Bold comic ink outlines with posterized vibrant colors",
        }
    }

    pub fn build_effects(self, alloc_id: &mut dyn FnMut() -> u64) -> Vec<VideoEffect> {
        match self {
            Self::CinematicTealOrange => vec![
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::Duotone {
                        shadow_color: [16, 54, 78],
                        highlight_color: [255, 174, 96],
                    },
                    0.35,
                ),
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::BrightnessContrast {
                        brightness: 0.02,
                        contrast: 0.22,
                    },
                    1.0,
                ),
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::Vignette {
                        intensity: 0.50,
                        radius: 0.65,
                        softness: 0.50,
                    },
                    1.0,
                ),
            ],
            Self::VintageFilm => vec![
                VideoEffect::with_params(alloc_id(), VideoEffectParams::Sepia, 0.55),
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::ColorBalance {
                        temperature: 0.25,
                        tint: 0.06,
                        vibrance: -0.15,
                    },
                    1.0,
                ),
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::FilmGrain {
                        amount: 0.26,
                        monochrome: false,
                        animated: true,
                    },
                    1.0,
                ),
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::Vignette {
                        intensity: 0.55,
                        radius: 0.58,
                        softness: 0.50,
                    },
                    1.0,
                ),
            ],
            Self::NoirBlackWhite => vec![
                VideoEffect::with_params(alloc_id(), VideoEffectParams::Grayscale, 1.0),
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::BrightnessContrast {
                        brightness: -0.02,
                        contrast: 0.42,
                    },
                    1.0,
                ),
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::FilmGrain {
                        amount: 0.22,
                        monochrome: true,
                        animated: true,
                    },
                    1.0,
                ),
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::Vignette {
                        intensity: 0.72,
                        radius: 0.52,
                        softness: 0.45,
                    },
                    1.0,
                ),
            ],
            Self::CyberpunkNeon => vec![
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::HueSaturation {
                        hue_deg: -12.0,
                        saturation: 0.48,
                        lightness: 0.0,
                    },
                    1.0,
                ),
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::BloomGlow {
                        threshold: 0.55,
                        intensity: 0.75,
                        radius: 0.35,
                    },
                    1.0,
                ),
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::ChromaticAberration {
                        offset: 0.32,
                        angle_deg: 0.0,
                    },
                    0.85,
                ),
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::CrtScanlines {
                        intensity: 0.30,
                        density: 0.60,
                        curvature: 0.08,
                    },
                    1.0,
                ),
            ],
            Self::VhsTape => vec![
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::VhsGlitch {
                        intensity: 0.48,
                        speed: 1.2,
                        color_bleed: 0.45,
                    },
                    1.0,
                ),
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::CrtScanlines {
                        intensity: 0.38,
                        density: 0.55,
                        curvature: 0.10,
                    },
                    1.0,
                ),
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::FilmGrain {
                        amount: 0.28,
                        monochrome: false,
                        animated: true,
                    },
                    1.0,
                ),
            ],
            Self::DreamyGlow => vec![
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::BloomGlow {
                        threshold: 0.48,
                        intensity: 0.85,
                        radius: 0.48,
                    },
                    1.0,
                ),
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::ColorBalance {
                        temperature: 0.22,
                        tint: 0.12,
                        vibrance: 0.15,
                    },
                    0.85,
                ),
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::BrightnessContrast {
                        brightness: 0.06,
                        contrast: -0.08,
                    },
                    1.0,
                ),
            ],
            Self::Retro8Bit => vec![
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::Pixelate { block_size: 0.28 },
                    1.0,
                ),
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::Posterize { levels: 6 },
                    1.0,
                ),
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::HueSaturation {
                        hue_deg: 0.0,
                        saturation: 0.28,
                        lightness: 0.0,
                    },
                    1.0,
                ),
            ],
            Self::ComicInk => vec![
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::Posterize { levels: 5 },
                    0.85,
                ),
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::HueSaturation {
                        hue_deg: 0.0,
                        saturation: 0.35,
                        lightness: 0.02,
                    },
                    1.0,
                ),
                VideoEffect::with_params(
                    alloc_id(),
                    VideoEffectParams::EdgeDetect {
                        strength: 1.25,
                        overlay: true,
                    },
                    0.85,
                ),
            ],
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AudioKeyframe {
    /// Clip-local time offset in seconds
    pub time_offset: f64,
    /// Volume multiplier (`0.0..=2.0`)
    pub volume: f32,
    /// Stereo pan (`-1.0..=1.0`)
    pub pan: f32,
    pub easing: Easing,
}

fn default_comp_ratio() -> f32 {
    1.0
}

fn default_noise_gate_db() -> f32 {
    -90.0
}

fn default_master_vol() -> f32 {
    1.0
}

fn default_stereo_width() -> f32 {
    1.0
}

fn default_limiter_ceiling() -> f32 {
    -0.3
}

/// Global Master Audio Bus processor (applied after all tracks are summed).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MasterAudioBus {
    #[serde(default = "default_master_vol")]
    pub volume: f32,
    #[serde(default)]
    pub eq_low_db: f32,
    #[serde(default)]
    pub eq_mid_db: f32,
    #[serde(default)]
    pub eq_high_db: f32,
    /// Stereo width multiplier (`0.0` = mono, `1.0` = normal, `2.0` = extra wide).
    #[serde(default = "default_stereo_width")]
    pub stereo_width: f32,
    /// Master output limiter ceiling in dBFS (`-12.0..=0.0`, default `-0.3`).
    #[serde(default = "default_limiter_ceiling")]
    pub limiter_ceiling_db: f32,
}

impl Default for MasterAudioBus {
    fn default() -> Self {
        Self {
            volume: 1.0,
            eq_low_db: 0.0,
            eq_mid_db: 0.0,
            eq_high_db: 0.0,
            stereo_width: 1.0,
            limiter_ceiling_db: -0.3,
        }
    }
}

impl MasterAudioBus {
    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

fn default_deesser_freq() -> f32 {
    6500.0
}

fn default_noise_profile() -> [f32; 32] {
    [0.0; 32]
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AudioEffects {
    /// Low shelf gain in dB (`-12.0..=+12.0`) around 200 Hz
    #[serde(default)]
    pub eq_low_db: f32,
    /// Mid peaking gain in dB (`-12.0..=+12.0`) around 1000 Hz
    #[serde(default)]
    pub eq_mid_db: f32,
    /// High shelf gain in dB (`-12.0..=+12.0`) around 4000 Hz
    #[serde(default)]
    pub eq_high_db: f32,
    /// High-pass filter cutoff in Hz (`0.0` = off, `20.0..=1000.0` Hz to remove rumble)
    #[serde(default)]
    pub high_pass_hz: f32,
    /// Low-pass filter cutoff in Hz (`0.0` = off, `800.0..=18000.0` Hz for muffled/telephone effect)
    #[serde(default)]
    pub low_pass_hz: f32,
    /// Noise gate threshold in dBFS (`-90.0` = off, up to `-10.0`)
    #[serde(default = "default_noise_gate_db")]
    pub noise_gate_db: f32,
    /// Compressor threshold in dBFS (`-40.0..=0.0`)
    #[serde(default)]
    pub comp_threshold_db: f32,
    /// Compressor ratio (`1.0` = off, up to `12.0`)
    #[serde(default = "default_comp_ratio")]
    pub comp_ratio: f32,
    /// Stereo delay time in ms (`0.0..=1000.0`)
    #[serde(default)]
    pub delay_ms: f32,
    /// Delay feedback (`0.0..=0.85`)
    #[serde(default)]
    pub delay_feedback: f32,
    /// Delay wet/dry mix (`0.0..=1.0`)
    #[serde(default)]
    pub delay_mix: f32,
    /// Algorithmic Schroeder reverb room size (`0.1..=1.0`)
    #[serde(default)]
    pub reverb_room: f32,
    /// Reverb wet/dry mix (`0.0..=1.0`)
    #[serde(default)]
    pub reverb_mix: f32,
    /// Pitch shift in semitones (`-12.0..=+12.0`)
    #[serde(default)]
    pub pitch_semitones: f32,
    /// Spectral subtraction noise reduction strength (`0.0` = off, `0.0..=1.0`)
    #[serde(default)]
    pub denoise_strength: f32,
    /// Captured 32-band STFT noise-floor magnitude profile (used by spectral denoiser)
    #[serde(default = "default_noise_profile")]
    pub noise_profile: [f32; 32],
    /// Split-band vocal De-Esser reduction amount (`0.0` = off, `0.0..=1.0`)
    #[serde(default)]
    pub deesser_amount: f32,
    /// De-Esser sibilance center frequency in Hz (`4000.0..=10000.0`, default `6500.0`)
    #[serde(default = "default_deesser_freq")]
    pub deesser_freq_hz: f32,
}

impl Default for AudioEffects {
    fn default() -> Self {
        Self {
            eq_low_db: 0.0,
            eq_mid_db: 0.0,
            eq_high_db: 0.0,
            high_pass_hz: 0.0,
            low_pass_hz: 0.0,
            noise_gate_db: -90.0,
            comp_threshold_db: -12.0,
            comp_ratio: 1.0,
            delay_ms: 240.0,
            delay_feedback: 0.35,
            delay_mix: 0.0,
            reverb_room: 0.55,
            reverb_mix: 0.0,
            pitch_semitones: 0.0,
            denoise_strength: 0.0,
            noise_profile: [0.0; 32],
            deesser_amount: 0.0,
            deesser_freq_hz: default_deesser_freq(),
        }
    }
}

impl AudioEffects {
    pub fn has_noise_profile(&self) -> bool {
        self.noise_profile.iter().any(|&v| v > 1e-6)
    }

    pub fn is_active(&self) -> bool {
        self.eq_low_db.abs() > 0.05
            || self.eq_mid_db.abs() > 0.05
            || self.eq_high_db.abs() > 0.05
            || self.high_pass_hz > 15.0
            || self.low_pass_hz > 200.0
            || self.noise_gate_db > -85.0
            || self.comp_ratio > 1.05
            || (self.delay_mix > 0.01 && self.delay_ms >= 5.0)
            || self.reverb_mix > 0.01
            || self.pitch_semitones.abs() > 0.05
            || self.denoise_strength > 0.01
            || self.deesser_amount > 0.01
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }
}

fn default_auto_crossfade() -> bool {
    true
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
    /// Optional clip-local volume & pan envelope keyframes (for ducking / swells).
    #[serde(default)]
    pub keyframes: Vec<AudioKeyframe>,
    /// Per-clip audio effects (3-band EQ, noise gate, dynamics compressor).
    #[serde(default)]
    pub effects: AudioEffects,
    /// When true, overlapping same-track audio clips blend with an equal-power crossfade.
    #[serde(default = "default_auto_crossfade")]
    pub auto_crossfade: bool,
    /// When true, uses WSOLA granular time-stretching to preserve vocal pitch during speed changes.
    #[serde(default)]
    pub preserve_pitch: bool,
}

impl Default for AudioProperties {
    fn default() -> Self {
        Self {
            volume: 1.0,
            pan: 0.0,
            fade_in: 0.0,
            fade_out: 0.0,
            muted: false,
            keyframes: Vec::new(),
            effects: AudioEffects::default(),
            auto_crossfade: true,
            preserve_pitch: false,
        }
    }
}

impl AudioProperties {
    /// Evaluates `(volume, pan)` at clip-local time `local_t`, interpolating audio keyframes if any.
    pub fn evaluate_volume_pan(&self, local_t: f64) -> (f32, f32) {
        if self.keyframes.is_empty() {
            return (self.volume.clamp(0.0, 2.0), self.pan.clamp(-1.0, 1.0));
        }
        let t = local_t.max(0.0);
        if t <= self.keyframes[0].time_offset {
            let kf = &self.keyframes[0];
            return (kf.volume.clamp(0.0, 2.0), kf.pan.clamp(-1.0, 1.0));
        }
        let last = &self.keyframes[self.keyframes.len() - 1];
        if t >= last.time_offset {
            return (last.volume.clamp(0.0, 2.0), last.pan.clamp(-1.0, 1.0));
        }
        let idx = self.keyframes.partition_point(|kf| kf.time_offset <= t);
        let a = &self.keyframes[idx - 1];
        let b = &self.keyframes[idx];
        let span = (b.time_offset - a.time_offset).max(1e-6);
        let raw_t = ((t - a.time_offset) / span) as f32;
        let e = a.easing.apply(raw_t);
        let vol = (a.volume + (b.volume - a.volume) * e).clamp(0.0, 2.0);
        let pan = (a.pan + (b.pan - a.pan) * e).clamp(-1.0, 1.0);
        (vol, pan)
    }

    pub fn upsert_keyframe(&mut self, time_offset: f64, volume: f32, pan: f32, easing: Easing) {
        let t = time_offset.max(0.0);
        let vol = volume.clamp(0.0, 2.0);
        let pan = pan.clamp(-1.0, 1.0);
        if let Some(existing) = self
            .keyframes
            .iter_mut()
            .find(|kf| (kf.time_offset - t).abs() < 0.015)
        {
            existing.volume = vol;
            existing.pan = pan;
            existing.easing = easing;
        } else {
            self.keyframes.push(AudioKeyframe {
                time_offset: t,
                volume: vol,
                pan,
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

    pub fn has_nonzero_volume(&self) -> bool {
        if self.muted {
            return false;
        }
        if !self.keyframes.is_empty() {
            return self.keyframes.iter().any(|k| k.volume > 0.0001);
        }
        self.volume > 0.0001
    }
}

/// Keyframed speed ramp point in clip-local time.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpeedKeyframe {
    /// Clip-local time offset in seconds
    pub time_offset: f64,
    /// Playback speed multiplier (`0.1..=8.0`) at this point
    pub speed: f64,
    pub easing: Easing,
}

/// Geometric vector shape types for Procedural Generators.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum GeneratorShapeKind {
    #[default]
    Rectangle,
    Circle,
    Triangle,
    Star,
}

impl GeneratorShapeKind {
    pub const ALL: &'static [GeneratorShapeKind] = &[
        GeneratorShapeKind::Rectangle,
        GeneratorShapeKind::Circle,
        GeneratorShapeKind::Triangle,
        GeneratorShapeKind::Star,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Rectangle => "Rounded Rectangle",
            Self::Circle => "Circle / Ellipse",
            Self::Triangle => "Triangle",
            Self::Star => "5-Point Star",
        }
    }
}

/// Visual style for the reactive Audio Visualizer generator.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum VisualizerStyle {
    #[default]
    Bars,
    MirrorBars,
    Waveform,
}

impl VisualizerStyle {
    pub const ALL: &'static [VisualizerStyle] = &[
        VisualizerStyle::Bars,
        VisualizerStyle::MirrorBars,
        VisualizerStyle::Waveform,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Bars => "Spectrum Bars",
            Self::MirrorBars => "Mirrored EQ Bars",
            Self::Waveform => "Oscilloscope Wave",
        }
    }
}

/// Built-in procedural video generators (zero external media required).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum GeneratorKind {
    SolidColor {
        color: [u8; 4],
    },
    LinearGradient {
        start_color: [u8; 4],
        end_color: [u8; 4],
        angle_deg: f32,
        animate_speed: f32,
    },
    Shape {
        shape_kind: GeneratorShapeKind,
        fill_color: [u8; 4],
        stroke_color: [u8; 4],
        stroke_width_rel: f32,
        corner_radius: f32,
    },
    CountdownTimer {
        start_seconds: f64,
        count_up: bool,
        color: [u8; 4],
        bg_color: [u8; 4],
        font_size_rel: f32,
    },
    AudioVisualizer {
        bar_count: usize,
        color_low: [u8; 4],
        color_high: [u8; 4],
        style: VisualizerStyle,
    },
}

impl GeneratorKind {
    pub fn default_solid() -> Self {
        Self::SolidColor {
            color: [32, 86, 178, 255],
        }
    }

    pub fn default_gradient() -> Self {
        Self::LinearGradient {
            start_color: [28, 36, 98, 255],
            end_color: [224, 72, 138, 255],
            angle_deg: 35.0,
            animate_speed: 18.0,
        }
    }

    pub fn default_shape() -> Self {
        Self::Shape {
            shape_kind: GeneratorShapeKind::Rectangle,
            fill_color: [62, 165, 255, 220],
            stroke_color: [255, 255, 255, 240],
            stroke_width_rel: 0.012,
            corner_radius: 0.12,
        }
    }

    pub fn default_timer() -> Self {
        Self::CountdownTimer {
            start_seconds: 10.0,
            count_up: false,
            color: [255, 255, 255, 255],
            bg_color: [14, 18, 28, 200],
            font_size_rel: 0.14,
        }
    }

    pub fn default_visualizer() -> Self {
        Self::AudioVisualizer {
            bar_count: 28,
            color_low: [65, 225, 165, 240],
            color_high: [255, 95, 145, 240],
            style: VisualizerStyle::MirrorBars,
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            Self::SolidColor { .. } => "Color Matte",
            Self::LinearGradient { .. } => "Animated Gradient",
            Self::Shape { .. } => "Vector Shape",
            Self::CountdownTimer { .. } => "Countdown Timer",
            Self::AudioVisualizer { .. } => "Audio Visualizer",
        }
    }
}

/// One synchronized camera source inside a Multicam Clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MulticamAngle {
    pub label: String,
    pub asset_id: AssetId,
    /// Time offset (seconds) added to clip-local time to align this camera with Angle 1.
    pub sync_offset_secs: f64,
    #[serde(default)]
    pub audio: AudioProperties,
}

/// Recorded camera angle switch at `time_offset` (seconds from clip start).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct MulticamCut {
    pub time_offset: f64,
    pub angle_index: usize,
}

/// Multi-camera synchronized clip with live angle switching.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MulticamClipData {
    pub angles: Vec<MulticamAngle>,
    pub cuts: Vec<MulticamCut>,
    /// Index of the primary audio angle (usually the best microphone source).
    #[serde(default)]
    pub active_audio_angle: usize,
}

impl MulticamClipData {
    /// Returns the active camera angle index at clip-local time `local_t`.
    pub fn angle_at(&self, local_t: f64) -> usize {
        if self.angles.is_empty() {
            return 0;
        }
        let t = local_t.max(0.0);
        let mut active = 0usize;
        for cut in &self.cuts {
            if cut.time_offset <= t + 1e-4 {
                active = cut.angle_index.min(self.angles.len() - 1);
            } else {
                break;
            }
        }
        active
    }

    /// Inserts or replaces a camera angle switch at `local_t`.
    pub fn record_cut(&mut self, local_t: f64, angle_index: usize) {
        if self.angles.is_empty() {
            return;
        }
        let idx = angle_index.min(self.angles.len() - 1);
        let t = local_t.max(0.0);
        if let Some(existing) = self
            .cuts
            .iter_mut()
            .find(|c| (c.time_offset - t).abs() < 0.05)
        {
            existing.angle_index = idx;
        } else {
            self.cuts.push(MulticamCut {
                time_offset: t,
                angle_index: idx,
            });
            self.cuts.sort_by(|a, b| {
                a.time_offset
                    .partial_cmp(&b.time_offset)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
    }
}

/// Nested multi-track sequence inside a Compound Clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CompoundClipData {
    pub tracks: Vec<Track>,
    pub internal_duration: f64,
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
    /// Applies its effect stack, crop/mask, opacity, and blend mode to all composited layers beneath it.
    Adjustment,
    /// Nested multi-track sequence rendered and mixed as a single clip.
    Compound(CompoundClipData),
    /// Procedural video generator (matte, gradient, vector shape, timer, reactive audio visualizer).
    Generator(GeneratorKind),
    /// Synchronized multi-camera clip supporting 2x2 angle preview and live 1-4 angle switching.
    Multicam(MulticamClipData),
}

fn default_playback_rate() -> f64 {
    1.0
}

fn default_anchor() -> [f32; 2] {
    [0.5, 0.5]
}

fn default_motion_blur_samples() -> u8 {
    4
}

/// Per-frame baked camera stabilization compensation sample.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct StabilizationSample {
    pub time_offset: f64,
    /// Normalized horizontal compensation shift (`-0.25..=0.25`).
    pub dx: f32,
    /// Normalized vertical compensation shift (`-0.25..=0.25`).
    pub dy: f32,
    /// Counter-rotation in degrees.
    pub rotation_deg: f32,
    /// Auto-zoom scale multiplier (`>= 1.0`) to hide stabilized edge borders.
    pub scale: f32,
}

/// Camera-shake video stabilization settings & analyzed compensation trajectory.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct VideoStabilization {
    #[serde(default)]
    pub enabled: bool,
    /// Smoothing strength `0.0..=1.0` (higher = smoother camera path, slightly larger auto-zoom).
    #[serde(default = "default_stab_smoothness")]
    pub smoothness: f32,
    /// Maximum auto-zoom factor (`1.0..=1.5`) allowed to crop black borders.
    #[serde(default = "default_stab_max_zoom")]
    pub max_zoom: f32,
    #[serde(default)]
    pub samples: Vec<StabilizationSample>,
}

fn default_stab_smoothness() -> f32 {
    0.5
}

fn default_stab_max_zoom() -> f32 {
    1.20
}

impl Default for VideoStabilization {
    fn default() -> Self {
        Self {
            enabled: false,
            smoothness: default_stab_smoothness(),
            max_zoom: default_stab_max_zoom(),
            samples: Vec::new(),
        }
    }
}

impl VideoStabilization {
    pub fn is_active(&self) -> bool {
        self.enabled && !self.samples.is_empty()
    }

    /// Evaluates interpolated `(dx, dy, rotation_deg, scale)` at clip-local time `local_t`.
    pub fn evaluate_at(&self, local_t: f64) -> (f32, f32, f32, f32) {
        if !self.enabled || self.samples.is_empty() {
            return (0.0, 0.0, 0.0, 1.0);
        }
        let t = local_t.max(0.0);
        if t <= self.samples[0].time_offset {
            let s = &self.samples[0];
            return (s.dx, s.dy, s.rotation_deg, s.scale.max(1.0));
        }
        let last = &self.samples[self.samples.len() - 1];
        if t >= last.time_offset {
            return (last.dx, last.dy, last.rotation_deg, last.scale.max(1.0));
        }
        let idx = self.samples.partition_point(|s| s.time_offset <= t);
        let a = &self.samples[idx - 1];
        let b = &self.samples[idx];
        let span = (b.time_offset - a.time_offset).max(1e-6);
        let u = ((t - a.time_offset) / span).clamp(0.0, 1.0) as f32;
        (
            a.dx + (b.dx - a.dx) * u,
            a.dy + (b.dy - a.dy) * u,
            a.rotation_deg + (b.rotation_deg - a.rotation_deg) * u,
            (a.scale + (b.scale - a.scale) * u).max(1.0),
        )
    }
}

/// Track Matte compositing mode (uses another video track's alpha or luma as a dynamic mask).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum TrackMatteKind {
    #[default]
    None,
    Alpha,
    AlphaInverted,
    Luma,
    LumaInverted,
}

impl TrackMatteKind {
    pub const ALL: &'static [TrackMatteKind] = &[
        TrackMatteKind::None,
        TrackMatteKind::Alpha,
        TrackMatteKind::AlphaInverted,
        TrackMatteKind::Luma,
        TrackMatteKind::LumaInverted,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::None => "None",
            Self::Alpha => "Alpha Matte",
            Self::AlphaInverted => "Alpha Inverted",
            Self::Luma => "Luma Matte",
            Self::LumaInverted => "Luma Inverted",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct TrackMatte {
    #[serde(default)]
    pub source_track_id: Option<TrackId>,
    #[serde(default)]
    pub kind: TrackMatteKind,
}

impl TrackMatte {
    pub fn is_active(&self) -> bool {
        self.kind != TrackMatteKind::None && self.source_track_id.is_some()
    }
}

/// 4-point perspective Corner Pin + 3D Pitch/Yaw tilt transform.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CornerPin {
    #[serde(default)]
    pub enabled: bool,
    /// Normalized `[x, y]` corner coordinates relative to clip bounds (default `[0,0], [1,0], [1,1], [0,1]`).
    #[serde(default = "default_cp_tl")]
    pub tl: [f32; 2],
    #[serde(default = "default_cp_tr")]
    pub tr: [f32; 2],
    #[serde(default = "default_cp_br")]
    pub br: [f32; 2],
    #[serde(default = "default_cp_bl")]
    pub bl: [f32; 2],
    /// 3D tilt around horizontal X axis in degrees (`-65..=65`).
    #[serde(default)]
    pub pitch_deg: f32,
    /// 3D turn around vertical Y axis in degrees (`-65..=65`).
    #[serde(default)]
    pub yaw_deg: f32,
}

fn default_cp_tl() -> [f32; 2] {
    [0.0, 0.0]
}
fn default_cp_tr() -> [f32; 2] {
    [1.0, 0.0]
}
fn default_cp_br() -> [f32; 2] {
    [1.0, 1.0]
}
fn default_cp_bl() -> [f32; 2] {
    [0.0, 1.0]
}

impl Default for CornerPin {
    fn default() -> Self {
        Self {
            enabled: false,
            tl: [0.0, 0.0],
            tr: [1.0, 0.0],
            br: [1.0, 1.0],
            bl: [0.0, 1.0],
            pitch_deg: 0.0,
            yaw_deg: 0.0,
        }
    }
}

impl CornerPin {
    pub fn is_active(&self) -> bool {
        if !self.enabled {
            return false;
        }
        let corners_moved = (self.tl[0] - 0.0).abs() > 1e-3
            || (self.tl[1] - 0.0).abs() > 1e-3
            || (self.tr[0] - 1.0).abs() > 1e-3
            || (self.tr[1] - 0.0).abs() > 1e-3
            || (self.br[0] - 1.0).abs() > 1e-3
            || (self.br[1] - 1.0).abs() > 1e-3
            || (self.bl[0] - 0.0).abs() > 1e-3
            || (self.bl[1] - 1.0).abs() > 1e-3;
        corners_moved || self.pitch_deg.abs() > 0.1 || self.yaw_deg.abs() > 0.1
    }

    pub fn reset(&mut self) {
        let en = self.enabled;
        *self = Self::default();
        self.enabled = en;
    }

    /// Computes effective destination quad `[TL, TR, BR, BL]` in normalized `[0..1]` space,
    /// combining corner pins with 3D pitch/yaw perspective projection.
    pub fn effective_quad(&self) -> [[f32; 2]; 4] {
        let raw = [self.tl, self.tr, self.br, self.bl];
        if self.pitch_deg.abs() < 0.05 && self.yaw_deg.abs() < 0.05 {
            return raw;
        }
        let pitch = self.pitch_deg.clamp(-70.0, 70.0).to_radians();
        let yaw = self.yaw_deg.clamp(-70.0, 70.0).to_radians();
        let (sp, cp) = pitch.sin_cos();
        let (sy, cy) = yaw.sin_cos();
        let focal = 2.2_f32;
        let mut out = [[0.0_f32; 2]; 4];
        for (i, p) in raw.iter().enumerate() {
            let x0 = p[0] - 0.5;
            let y0 = p[1] - 0.5;
            // Rotate around Y (yaw) then X (pitch)
            let x1 = x0 * cy;
            let z1 = -x0 * sy;
            let y2 = y0 * cp - z1 * sp;
            let z2 = y0 * sp + z1 * cp;
            let denom = (focal + z2).max(0.35);
            let proj = focal / denom;
            out[i] = [x1 * proj + 0.5, y2 * proj + 0.5];
        }
        out
    }
}

/// Per-clip drop shadow composited behind visual clips (images, PIPs, text, shapes).
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ClipDropShadow {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_clip_shadow_color")]
    pub color: [u8; 4],
    /// Horizontal offset normalized to canvas width (`-0.1..=0.1`).
    #[serde(default = "default_shadow_off")]
    pub offset_x: f32,
    /// Vertical offset normalized to canvas height (`-0.1..=0.1`).
    #[serde(default = "default_shadow_off")]
    pub offset_y: f32,
    /// Softness / blur radius in pixels (at 1080p reference, scaled proportionally).
    #[serde(default = "default_shadow_blur")]
    pub blur_px: f32,
    #[serde(default = "default_shadow_opacity")]
    pub opacity: f32,
}

fn default_clip_shadow_color() -> [u8; 4] {
    [0, 0, 0, 255]
}
fn default_shadow_off() -> f32 {
    0.012
}
fn default_shadow_blur() -> f32 {
    12.0
}
fn default_shadow_opacity() -> f32 {
    0.65
}

impl Default for ClipDropShadow {
    fn default() -> Self {
        Self {
            enabled: false,
            color: default_clip_shadow_color(),
            offset_x: default_shadow_off(),
            offset_y: default_shadow_off(),
            blur_px: default_shadow_blur(),
            opacity: default_shadow_opacity(),
        }
    }
}

/// Target social/delivery aspect ratios for Smart Auto-Reframe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ReframeTargetAspect {
    Portrait9x16,
    Square1x1,
    Portrait4x5,
    Landscape16x9,
}

impl ReframeTargetAspect {
    pub const ALL: &'static [ReframeTargetAspect] = &[
        ReframeTargetAspect::Portrait9x16,
        ReframeTargetAspect::Square1x1,
        ReframeTargetAspect::Portrait4x5,
        ReframeTargetAspect::Landscape16x9,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Portrait9x16 => "9:16 Vertical (1080x1920)",
            Self::Square1x1 => "1:1 Square (1080x1080)",
            Self::Portrait4x5 => "4:5 Feed (1080x1350)",
            Self::Landscape16x9 => "16:9 Widescreen (1920x1080)",
        }
    }

    pub fn dimensions(self) -> (u32, u32) {
        match self {
            Self::Portrait9x16 => (1080, 1920),
            Self::Square1x1 => (1080, 1080),
            Self::Portrait4x5 => (1080, 1350),
            Self::Landscape16x9 => (1920, 1080),
        }
    }
}

/// Reusable trimmed segment of a Media Bin asset (created via Source Monitor).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Subclip {
    pub id: u64,
    pub name: String,
    pub asset_id: AssetId,
    pub in_time: f64,
    pub out_time: f64,
}

/// Virtual folder/bin for organizing Media Bin assets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaBinFolder {
    pub id: u64,
    pub name: String,
    pub color: [u8; 3],
}

/// Per-asset organizational metadata (folder assignment, color label, custom tags).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct MediaAssetMeta {
    #[serde(default)]
    pub folder_id: Option<u64>,
    #[serde(default)]
    pub color_label: [u8; 3],
    #[serde(default)]
    pub tags: Vec<String>,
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
    /// Playback speed multiplier (`0.1`..=`8.0`, default `1.0`) for video & audio clips
    #[serde(default = "default_playback_rate")]
    pub playback_rate: f64,
    /// Optional keyframed speed-ramp curve (overrides constant `playback_rate` when non-empty)
    #[serde(default)]
    pub speed_keyframes: Vec<SpeedKeyframe>,
    /// Linearly blends neighboring video source frames during slow-motion / speed ramps
    #[serde(default)]
    pub frame_blending: bool,
    /// Play video/audio source in reverse
    #[serde(default)]
    pub reverse: bool,
    /// Optional frozen source timestamp in seconds (freezes video on a single frame; silences audio)
    #[serde(default)]
    pub freeze_frame: Option<f64>,
    pub transform: Transform,
    /// Normalized anchor/pivot point `[ax, ay]` (`[0.5, 0.5]` = center) used for scale & rotation.
    #[serde(default = "default_anchor")]
    pub anchor: [f32; 2],
    pub keyframes: Vec<MotionKeyframe>,
    /// Marks whether this clip is armed for mouse-tracking motion recording
    pub mouse_track_armed: bool,
    #[serde(default)]
    pub transition_in: ClipTransition,
    #[serde(default)]
    pub transition_out: ClipTransition,
    #[serde(default)]
    pub chroma_key: ChromaKeyFilter,
    #[serde(default)]
    pub effects: Vec<VideoEffect>,
    #[serde(default)]
    pub blend_mode: BlendMode,
    #[serde(default)]
    pub crop: CropRect,
    #[serde(default)]
    pub mask: ClipMask,
    /// Optional baked camera-shake video stabilization trajectory.
    #[serde(default)]
    pub stabilization: VideoStabilization,
    /// Optional parent clip ID whose animated transform this clip dynamically inherits.
    #[serde(default)]
    pub parent_clip_id: Option<ClipId>,
    /// Optional linked clip group ID (linked video+audio clips move & delete together).
    #[serde(default)]
    pub linked_group_id: Option<u64>,
    /// Optional Track Matte referencing another video track's alpha or luminance.
    #[serde(default)]
    pub track_matte: TrackMatte,
    /// Optional 4-point perspective Corner Pin & 3D Pitch/Yaw tilt.
    #[serde(default)]
    pub corner_pin: CornerPin,
    /// Optional per-clip drop shadow composited behind the clip.
    #[serde(default)]
    pub drop_shadow: ClipDropShadow,
    /// Shutter angle in degrees (`0.0` = off, `180.0` = cinematic) for keyframed motion blur.
    #[serde(default)]
    pub motion_blur_shutter_deg: f32,
    /// Sub-frame sample count (`2..=8`) used when `motion_blur_shutter_deg > 0`.
    #[serde(default = "default_motion_blur_samples")]
    pub motion_blur_samples: u8,
    pub content: ClipContent,
}

impl Clip {
    /// Constructs a new clip with sensible defaults for optional editing properties.
    pub fn new(
        id: ClipId,
        name: impl Into<String>,
        start_time: f64,
        duration: f64,
        content: ClipContent,
    ) -> Self {
        Self {
            id,
            name: name.into(),
            start_time: start_time.max(0.0),
            duration: duration.max(0.05),
            source_in: 0.0,
            playback_rate: 1.0,
            speed_keyframes: Vec::new(),
            frame_blending: false,
            reverse: false,
            freeze_frame: None,
            transform: Transform::default(),
            anchor: default_anchor(),
            keyframes: Vec::new(),
            mouse_track_armed: false,
            transition_in: ClipTransition::default(),
            transition_out: ClipTransition::default(),
            chroma_key: ChromaKeyFilter::default(),
            effects: Vec::new(),
            blend_mode: BlendMode::Normal,
            crop: CropRect::default(),
            mask: ClipMask::default(),
            stabilization: VideoStabilization::default(),
            parent_clip_id: None,
            linked_group_id: None,
            track_matte: TrackMatte::default(),
            corner_pin: CornerPin::default(),
            drop_shadow: ClipDropShadow::default(),
            motion_blur_shutter_deg: 0.0,
            motion_blur_samples: default_motion_blur_samples(),
            content,
        }
    }

    /// Evaluates the instantaneous playback speed multiplier at clip-local time `local_t`.
    pub fn evaluate_speed_at(&self, local_t: f64) -> f64 {
        if self.speed_keyframes.is_empty() {
            return self.playback_rate.clamp(0.1, 8.0);
        }
        let t = local_t.max(0.0);
        if t <= self.speed_keyframes[0].time_offset {
            return self.speed_keyframes[0].speed.clamp(0.1, 8.0);
        }
        let last = &self.speed_keyframes[self.speed_keyframes.len() - 1];
        if t >= last.time_offset {
            return last.speed.clamp(0.1, 8.0);
        }
        let idx = self
            .speed_keyframes
            .partition_point(|kf| kf.time_offset <= t);
        let a = &self.speed_keyframes[idx - 1];
        let b = &self.speed_keyframes[idx];
        let span = (b.time_offset - a.time_offset).max(1e-6);
        let raw_t = ((t - a.time_offset) / span) as f32;
        let eased = a.easing.apply(raw_t) as f64;
        (a.speed + (b.speed - a.speed) * eased).clamp(0.1, 8.0)
    }

    /// Computes exact integral of speed over `[0, local_t]` in source seconds.
    pub fn integrated_source_offset(&self, local_t: f64) -> f64 {
        let t = local_t.max(0.0);
        if self.speed_keyframes.is_empty() {
            return t * self.playback_rate.clamp(0.1, 8.0);
        }
        let mut total = 0.0_f64;
        let first = &self.speed_keyframes[0];
        if t <= first.time_offset {
            return t * first.speed.clamp(0.1, 8.0);
        }
        total += first.time_offset.max(0.0) * first.speed.clamp(0.1, 8.0);
        for pair in self.speed_keyframes.windows(2) {
            let a = &pair[0];
            let b = &pair[1];
            if t <= a.time_offset {
                break;
            }
            let seg_end = t.min(b.time_offset);
            let dt = (seg_end - a.time_offset).max(0.0);
            if dt <= 1e-9 {
                continue;
            }
            let span = (b.time_offset - a.time_offset).max(1e-6);
            let sa = a.speed.clamp(0.1, 8.0);
            let sb = b.speed.clamp(0.1, 8.0);
            // Closed-form antiderivative of easing on [0, u] where u = dt / span
            let u = (dt / span).clamp(0.0, 1.0);
            let ease_integral = match a.easing {
                Easing::Linear => 0.5 * u * u,
                Easing::EaseIn => (u * u * u) / 3.0,
                Easing::EaseOut => u * u - (u * u * u) / 3.0,
                Easing::EaseInOut => u * u * u - 0.5 * u * u * u * u,
                Easing::Hold => 0.0,
                Easing::CubicBezier { .. } => {
                    // 16-step midpoint numerical quadrature over [0, u]
                    let steps = 16usize;
                    let du = u / steps as f64;
                    let mut sum = 0.0_f64;
                    for k in 0..steps {
                        let mid = (k as f64 + 0.5) * du;
                        sum += a.easing.apply(mid as f32) as f64;
                    }
                    sum * du
                }
            };
            total += sa * dt + (sb - sa) * span * ease_integral;
            if t <= b.time_offset {
                return total;
            }
        }
        let last = &self.speed_keyframes[self.speed_keyframes.len() - 1];
        if t > last.time_offset {
            total += (t - last.time_offset) * last.speed.clamp(0.1, 8.0);
        }
        total
    }

    pub fn upsert_speed_keyframe(&mut self, time_offset: f64, speed: f64, easing: Easing) {
        let clamped_t = time_offset.clamp(0.0, self.duration.max(0.0));
        let spd = speed.clamp(0.1, 8.0);
        if let Some(existing) = self
            .speed_keyframes
            .iter_mut()
            .find(|kf| (kf.time_offset - clamped_t).abs() < 0.015)
        {
            existing.speed = spd;
            existing.easing = easing;
        } else {
            self.speed_keyframes.push(SpeedKeyframe {
                time_offset: clamped_t,
                speed: spd,
                easing,
            });
            self.speed_keyframes.sort_by(|a, b| {
                a.time_offset
                    .partial_cmp(&b.time_offset)
                    .unwrap_or(std::cmp::Ordering::Equal)
            });
        }
    }

    pub fn remove_speed_keyframe_near(&mut self, time_offset: f64, tolerance: f64) -> bool {
        if let Some(idx) = self
            .speed_keyframes
            .iter()
            .position(|kf| (kf.time_offset - time_offset).abs() <= tolerance)
        {
            self.speed_keyframes.remove(idx);
            true
        } else {
            false
        }
    }

    /// Computes the source media timestamp for this clip at `timeline_time`,
    /// taking `source_in`, `playback_rate`, `speed_keyframes`, `reverse`, and `freeze_frame` into account.
    pub fn source_time_at(&self, timeline_time: f64, asset_duration: f64) -> f64 {
        if let Some(frozen) = self.freeze_frame {
            return frozen.max(0.0);
        }
        let local_t = (timeline_time - self.start_time).max(0.0);
        let mapped = self.integrated_source_offset(local_t);
        if self.reverse {
            let span = self.integrated_source_offset(self.duration.max(0.0));
            let raw_end = self.source_in + span;
            let start_from = if asset_duration > 0.0 {
                raw_end.min(asset_duration)
            } else {
                raw_end
            };
            (start_from - mapped).max(0.0)
        } else {
            self.source_in + mapped
        }
    }

    pub fn supports_speed_control(&self) -> bool {
        matches!(
            self.content,
            ClipContent::Video { .. }
                | ClipContent::Audio { .. }
                | ClipContent::Compound(_)
                | ClipContent::Multicam(_)
        )
    }

    /// Returns true if this clip supports chromakey filtering (Video, Image, Compound, Generator, Multicam).
    pub fn supports_chroma_key(&self) -> bool {
        matches!(
            self.content,
            ClipContent::Video { .. }
                | ClipContent::Image { .. }
                | ClipContent::Compound(_)
                | ClipContent::Generator(_)
                | ClipContent::Multicam(_)
        )
    }

    /// Returns true if this clip has at least one enabled video effect with non-zero mix.
    pub fn has_active_effects(&self) -> bool {
        self.effects.iter().any(|e| e.is_active())
    }

    /// Number of active video effects on this clip.
    pub fn active_effect_count(&self) -> usize {
        self.effects.iter().filter(|e| e.is_active()).count()
    }

    pub fn end_time(&self) -> f64 {
        self.start_time + self.duration
    }

    pub fn effective_transition_durations(&self) -> (f64, f64) {
        let mut in_d = if self.transition_in.is_active() {
            self.transition_in.duration.max(0.0)
        } else {
            0.0
        };
        let mut out_d = if self.transition_out.is_active() {
            self.transition_out.duration.max(0.0)
        } else {
            0.0
        };
        let total = in_d + out_d;
        if total > self.duration && total > 1e-6 {
            let scale = self.duration / total;
            in_d *= scale;
            out_d *= scale;
        }
        (in_d, out_d)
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
            ClipContent::Audio { .. }
                | ClipContent::Video { .. }
                | ClipContent::Compound(_)
                | ClipContent::Multicam(_)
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
    /// Virtual folders/bins for organizing Media Bin assets.
    #[serde(default)]
    pub media_folders: Vec<MediaBinFolder>,
    /// Per-asset folder assignment, color label, and custom tags.
    #[serde(default)]
    pub asset_meta: std::collections::HashMap<AssetId, MediaAssetMeta>,
    /// Reusable trimmed Subclips created from the Source Monitor.
    #[serde(default)]
    pub subclips: Vec<Subclip>,
    pub tracks: Vec<Track>,
    #[serde(default)]
    pub scene_groups: Vec<SceneGroup>,
    #[serde(default)]
    pub markers: Vec<TimelineMarker>,
    #[serde(default)]
    pub work_area_in: Option<f64>,
    #[serde(default)]
    pub work_area_out: Option<f64>,
    /// When true, timeline preview prefers lightweight proxy media when available (exports always use full-res).
    #[serde(default)]
    pub use_proxies: bool,
    /// Global master audio bus (volume, 3-band EQ, stereo width, ceiling limiter).
    #[serde(default)]
    pub master_bus: MasterAudioBus,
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
            media_folders: Vec::new(),
            asset_meta: std::collections::HashMap::new(),
            subclips: Vec::new(),
            tracks: Vec::new(),
            scene_groups: Vec::new(),
            markers: Vec::new(),
            work_area_in: None,
            work_area_out: None,
            use_proxies: false,
            master_bus: MasterAudioBus::default(),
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

    pub fn add_track_to_scene_group(
        &mut self,
        name: impl Into<String>,
        kind: TrackKind,
        group_id: Option<SceneGroupId>,
    ) -> TrackId {
        let id = self.alloc_id();
        let mut track = Track::new(id, name, kind);
        track.scene_group_id = group_id;
        self.tracks.push(track);
        id
    }

    pub fn add_scene_group(&mut self, name: impl Into<String>, color: Option<[u8; 3]>) -> SceneGroupId {
        let id = self.alloc_id();
        let col = color.unwrap_or_else(|| {
            SCENE_GROUP_PALETTE[self.scene_groups.len() % SCENE_GROUP_PALETTE.len()]
        });
        self.scene_groups.push(SceneGroup::new(id, name, col));
        id
    }

    pub fn get_scene_group(&self, id: SceneGroupId) -> Option<&SceneGroup> {
        self.scene_groups.iter().find(|g| g.id == id)
    }

    pub fn get_scene_group_mut(&mut self, id: SceneGroupId) -> Option<&mut SceneGroup> {
        self.scene_groups.iter_mut().find(|g| g.id == id)
    }

    pub fn assign_track_to_scene_group(
        &mut self,
        track_id: TrackId,
        group_id: Option<SceneGroupId>,
    ) -> bool {
        if let Some(gid) = group_id {
            if self.get_scene_group(gid).is_none() {
                return false;
            }
        }
        if let Some(track) = self.tracks.iter_mut().find(|t| t.id == track_id) {
            track.scene_group_id = group_id;
            true
        } else {
            false
        }
    }

    pub fn ungroup_scene_group(&mut self, group_id: SceneGroupId) -> bool {
        let existed = self.scene_groups.iter().any(|g| g.id == group_id);
        if !existed {
            return false;
        }
        for track in &mut self.tracks {
            if track.scene_group_id == Some(group_id) {
                track.scene_group_id = None;
            }
        }
        self.scene_groups.retain(|g| g.id != group_id);
        true
    }

    pub fn delete_scene_group_and_tracks(&mut self, group_id: SceneGroupId) -> bool {
        let existed = self.scene_groups.iter().any(|g| g.id == group_id);
        if !existed {
            return false;
        }
        let remaining_tracks = self
            .tracks
            .iter()
            .filter(|t| t.scene_group_id != Some(group_id))
            .count();
        if remaining_tracks >= 1 {
            self.tracks.retain(|t| t.scene_group_id != Some(group_id));
        } else {
            // Keep at least one track by ungrouping instead of emptying the project
            for track in &mut self.tracks {
                if track.scene_group_id == Some(group_id) {
                    track.scene_group_id = None;
                }
            }
        }
        self.scene_groups.retain(|g| g.id != group_id);
        true
    }

    pub fn toggle_scene_group_collapsed(&mut self, group_id: SceneGroupId) -> bool {
        if let Some(g) = self.get_scene_group_mut(group_id) {
            g.collapsed = !g.collapsed;
            true
        } else {
            false
        }
    }

    pub fn set_all_scene_groups_collapsed(&mut self, collapsed: bool) {
        for g in &mut self.scene_groups {
            g.collapsed = collapsed;
        }
    }

    pub fn is_track_effectively_hidden(&self, track: &Track) -> bool {
        track.hidden
            || track
                .scene_group_id
                .and_then(|gid| self.get_scene_group(gid))
                .map(|g| g.hidden)
                .unwrap_or(false)
    }

    pub fn any_track_soloed(&self) -> bool {
        self.tracks.iter().any(|t| t.solo)
    }

    pub fn is_track_effectively_muted(&self, track: &Track) -> bool {
        if self.any_track_soloed() && !track.solo {
            return true;
        }
        track.muted
            || track
                .scene_group_id
                .and_then(|gid| self.get_scene_group(gid))
                .map(|g| g.muted)
                .unwrap_or(false)
    }

    pub fn is_track_effectively_locked(&self, track: &Track) -> bool {
        track.locked
            || track
                .scene_group_id
                .and_then(|gid| self.get_scene_group(gid))
                .map(|g| g.locked)
                .unwrap_or(false)
    }

    /// Returns `(min_start, max_end, clip_count)` across all tracks belonging to `group_id`.
    pub fn scene_group_bounds(&self, group_id: SceneGroupId) -> Option<(f64, f64, usize)> {
        let mut min_start = f64::INFINITY;
        let mut max_end = f64::NEG_INFINITY;
        let mut count = 0usize;
        for track in &self.tracks {
            if track.scene_group_id == Some(group_id) {
                for clip in &track.clips {
                    min_start = min_start.min(clip.start_time);
                    max_end = max_end.max(clip.end_time());
                    count += 1;
                }
            }
        }
        if count > 0 {
            Some((min_start, max_end, count))
        } else {
            None
        }
    }

    /// Shifts all unlocked clips inside `group_id` by `delta_secs`, clamped so no clip starts below 0.0.
    pub fn shift_scene_group_clips(&mut self, group_id: SceneGroupId, delta_secs: f64) -> f64 {
        if self
            .get_scene_group(group_id)
            .map(|g| g.locked)
            .unwrap_or(true)
        {
            return 0.0;
        }
        let mut min_start = f64::INFINITY;
        for track in &self.tracks {
            if track.scene_group_id == Some(group_id) && !track.locked {
                for clip in &track.clips {
                    min_start = min_start.min(clip.start_time);
                }
            }
        }
        if !min_start.is_finite() {
            return 0.0;
        }
        let applied = delta_secs.max(-min_start);
        if applied.abs() < 1e-9 {
            return 0.0;
        }
        for track in &mut self.tracks {
            if track.scene_group_id == Some(group_id) && !track.locked {
                for clip in &mut track.clips {
                    clip.start_time = (clip.start_time + applied).max(0.0);
                }
            }
        }
        applied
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
            ClipContent::Video { .. }
            | ClipContent::Compound(_)
            | ClipContent::Multicam(_) => Some(video_tracks[0]),
            ClipContent::Image { .. } | ClipContent::Generator(_) => {
                Some(*video_tracks.get(1).unwrap_or(&video_tracks[0]))
            }
            ClipContent::Text(_) | ClipContent::Drawing(_) | ClipContent::Adjustment => {
                Some(*video_tracks.last().unwrap_or(&video_tracks[0]))
            }
            ClipContent::Audio { .. } => self.first_track_of_kind(TrackKind::Audio),
        }
    }

    /// Creates and inserts a procedural video generator clip (matte, gradient, shape, timer, visualizer).
    pub fn add_generator_clip(
        &mut self,
        kind: GeneratorKind,
        start_time: f64,
        duration: f64,
    ) -> ClipId {
        let name = kind.label().to_string();
        let content = ClipContent::Generator(kind);
        let track_id = self
            .preferred_video_track_for(&content)
            .unwrap_or_else(|| self.add_track("Generators", TrackKind::Video));
        let id = self.alloc_id();
        let mut clip = Clip::new(id, name, start_time.max(0.0), duration.max(0.25), content);
        if matches!(
            clip.content,
            ClipContent::Generator(GeneratorKind::Shape { .. })
        ) {
            clip.transform = Transform::for_image_overlay();
        }
        self.add_clip_to_track(track_id, clip);
        id
    }

    /// Splits a single clip sequentially at multiple absolute timeline timestamps (used by auto scene-cut detection).
    pub fn split_clip_at_times(&mut self, clip_id: ClipId, abs_times: &[f64]) -> Vec<ClipId> {
        let mut sorted: Vec<f64> = abs_times.to_vec();
        sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let mut created = Vec::new();
        let mut current_id = clip_id;
        for t in sorted {
            if let Some(new_id) = self.split_clip(current_id, t) {
                created.push(new_id);
                current_id = new_id;
            }
        }
        created
    }

    /// Combines 2+ selected Video clips into a synchronized Multicam Clip with live angle switching.
    pub fn create_multicam_clip(
        &mut self,
        clip_ids: &[ClipId],
        name: impl Into<String>,
    ) -> Option<ClipId> {
        let mut sources: Vec<(TrackId, Clip, AssetId, AudioProperties)> = Vec::new();
        for &cid in clip_ids {
            if let Some((tid, c)) = self.find_clip(cid) {
                if let ClipContent::Video { asset_id, audio } = &c.content {
                    sources.push((tid, c.clone(), *asset_id, audio.clone()));
                }
            }
        }
        if sources.len() < 2 {
            return None;
        }
        let min_start = sources
            .iter()
            .map(|(_, c, _, _)| c.start_time)
            .fold(f64::INFINITY, f64::min);
        let max_end = sources
            .iter()
            .map(|(_, c, _, _)| c.end_time())
            .fold(0.0_f64, f64::max);
        let dest_track = sources[0].0;

        let mut angles = Vec::with_capacity(sources.len());
        for (i, (_, c, asset_id, audio)) in sources.iter().enumerate() {
            angles.push(MulticamAngle {
                label: format!("Cam {} ({})", i + 1, c.name),
                asset_id: *asset_id,
                sync_offset_secs: c.source_in - (c.start_time - min_start),
                audio: audio.clone(),
            });
        }
        for (_, c, _, _) in &sources {
            self.delete_clip(c.id);
        }
        let mc_id = self.alloc_id();
        let data = MulticamClipData {
            angles,
            cuts: vec![MulticamCut {
                time_offset: 0.0,
                angle_index: 0,
            }],
            active_audio_angle: 0,
        };
        let clip = Clip::new(
            mc_id,
            name,
            min_start,
            (max_end - min_start).max(0.5),
            ClipContent::Multicam(data),
        );
        self.add_clip_to_track(dest_track, clip);
        Some(mc_id)
    }

    /// Creates and adds an Adjustment Layer clip at `start_time` with `duration` on the top video track.
    pub fn add_adjustment_clip(&mut self, start_time: f64, duration: f64) -> ClipId {
        let track_id = self
            .preferred_video_track_for(&ClipContent::Adjustment)
            .unwrap_or_else(|| self.add_track("Adjustment Track", TrackKind::Video));
        let id = self.alloc_id();
        let clip = Clip::new(
            id,
            "Adjustment Layer",
            start_time.max(0.0),
            duration.max(0.25),
            ClipContent::Adjustment,
        );
        self.add_clip_to_track(track_id, clip);
        id
    }

    /// Detaches embedded audio from a Video clip onto an Audio track, muting the Video clip's audio.
    pub fn detach_audio_from_video(&mut self, clip_id: ClipId) -> Option<ClipId> {
        let (orig_clip, asset_id, audio_props) = {
            let (_, clip) = self.find_clip(clip_id)?;
            let ClipContent::Video { asset_id, audio } = &clip.content else {
                return None;
            };
            (clip.clone(), *asset_id, audio.clone())
        };
        let audio_track_id = self
            .first_track_of_kind(TrackKind::Audio)
            .unwrap_or_else(|| self.add_track("Audio (Detached)", TrackKind::Audio));
        let new_id = self.alloc_id();
        let mut audio_clip = Clip::new(
            new_id,
            format!("{} (Audio)", orig_clip.name),
            orig_clip.start_time,
            orig_clip.duration,
            ClipContent::Audio {
                asset_id,
                audio: AudioProperties {
                    muted: false,
                    ..audio_props
                },
            },
        );
        audio_clip.source_in = orig_clip.source_in;
        audio_clip.playback_rate = orig_clip.playback_rate;
        audio_clip.speed_keyframes = orig_clip.speed_keyframes.clone();
        audio_clip.reverse = orig_clip.reverse;
        audio_clip.freeze_frame = orig_clip.freeze_frame;

        if let Some((_, vid)) = self.find_clip_mut(clip_id) {
            if let ClipContent::Video { audio, .. } = &mut vid.content {
                audio.muted = true;
            }
        }
        self.add_clip_to_track(audio_track_id, audio_clip);
        Some(new_id)
    }

    /// Inserts a styled, animated motion-graphics template clip at `at_time`.
    pub fn add_motion_graphic_template(
        &mut self,
        template: MotionGraphicTemplate,
        at_time: f64,
    ) -> ClipId {
        let track_id = self
            .preferred_video_track_for(&ClipContent::Text(TextProperties::default()))
            .unwrap_or_else(|| self.add_track("Graphics", TrackKind::Video));
        let id = self.alloc_id();
        let (name, duration, props, transform, tr_in, tr_out) = match template {
            MotionGraphicTemplate::LowerThirdModern => (
                "Lower Third (Modern)",
                4.5,
                TextProperties {
                    text: "JORDAN TAYLOR\nLead Designer & Director".into(),
                    font_size_rel: 0.044,
                    color: [255, 255, 255, 255],
                    outline_enabled: false,
                    bg_enabled: true,
                    bg_color: [24, 96, 210, 220],
                    bg_padding_rel: 0.018,
                    alignment: TextAlign::Left,
                    shadow_enabled: true,
                    shadow_color: [0, 0, 0, 170],
                    shadow_offset_x_rel: 0.003,
                    shadow_offset_y_rel: 0.004,
                    animation: TextAnimationKind::SlideUp,
                    animation_duration: 0.65,
                    ..TextProperties::default()
                },
                Transform {
                    x: 0.24,
                    y: 0.84,
                    ..Transform::default()
                },
                ClipTransition::new(TransitionKind::SlideRight, 0.35),
                ClipTransition::new(TransitionKind::CrossDissolve, 0.35),
            ),
            MotionGraphicTemplate::LowerThirdNews => (
                "Breaking News Banner",
                5.0,
                TextProperties {
                    text: "LIVE UPDATE  |  RUST VIDEO EDITOR".into(),
                    font_size_rel: 0.042,
                    color: [255, 255, 255, 255],
                    outline_enabled: false,
                    bg_enabled: true,
                    bg_color: [200, 32, 42, 235],
                    bg_padding_rel: 0.016,
                    alignment: TextAlign::Center,
                    shadow_enabled: true,
                    letter_spacing_rel: 0.002,
                    animation: TextAnimationKind::Typewriter,
                    animation_duration: 1.0,
                    ..TextProperties::default()
                },
                Transform {
                    x: 0.5,
                    y: 0.89,
                    ..Transform::default()
                },
                ClipTransition::new(TransitionKind::WipeRight, 0.3),
                ClipTransition::new(TransitionKind::WipeLeft, 0.3),
            ),
            MotionGraphicTemplate::CalloutBadge => (
                "Callout Badge",
                3.5,
                TextProperties {
                    text: "PRO TIP!".into(),
                    font_size_rel: 0.052,
                    color: [20, 22, 28, 255],
                    outline_enabled: false,
                    bg_enabled: true,
                    bg_color: [250, 204, 42, 245],
                    bg_padding_rel: 0.018,
                    alignment: TextAlign::Center,
                    shadow_enabled: true,
                    animation: TextAnimationKind::PopScale,
                    animation_duration: 0.5,
                    ..TextProperties::default()
                },
                Transform {
                    x: 0.78,
                    y: 0.20,
                    ..Transform::default()
                },
                ClipTransition::default(),
                ClipTransition::new(TransitionKind::ZoomOut, 0.25),
            ),
            MotionGraphicTemplate::TitleCardCinema => (
                "Cinema Title Card",
                4.0,
                TextProperties {
                    text: "CHAPTER ONE\nTHE JOURNEY BEGINS".into(),
                    font_size_rel: 0.072,
                    color: [248, 245, 236, 255],
                    outline_enabled: false,
                    bg_enabled: false,
                    alignment: TextAlign::Center,
                    shadow_enabled: true,
                    shadow_color: [0, 0, 0, 210],
                    shadow_offset_x_rel: 0.004,
                    shadow_offset_y_rel: 0.006,
                    letter_spacing_rel: 0.005,
                    line_height_mult: 1.35,
                    animation: TextAnimationKind::FadeIn,
                    animation_duration: 1.1,
                    ..TextProperties::default()
                },
                Transform {
                    x: 0.5,
                    y: 0.48,
                    ..Transform::default()
                },
                ClipTransition::new(TransitionKind::CrossDissolve, 0.5),
                ClipTransition::new(TransitionKind::CrossDissolve, 0.6),
            ),
            MotionGraphicTemplate::SubscribeBanner => (
                "Subscribe CTA",
                3.5,
                TextProperties {
                    text: "LIKE & SUBSCRIBE".into(),
                    font_size_rel: 0.048,
                    color: [255, 255, 255, 255],
                    outline_enabled: true,
                    outline_color: [120, 10, 20, 230],
                    bg_enabled: true,
                    bg_color: [224, 38, 48, 240],
                    bg_padding_rel: 0.018,
                    alignment: TextAlign::Center,
                    shadow_enabled: true,
                    animation: TextAnimationKind::WordByWord,
                    animation_duration: 0.7,
                    ..TextProperties::default()
                },
                Transform {
                    x: 0.5,
                    y: 0.82,
                    ..Transform::default()
                },
                ClipTransition::new(TransitionKind::SlideUp, 0.3),
                ClipTransition::new(TransitionKind::SlideDown, 0.3),
            ),
        };
        let mut clip = Clip::new(
            id,
            name,
            at_time.max(0.0),
            duration,
            ClipContent::Text(props),
        );
        clip.transform = transform;
        clip.transition_in = tr_in;
        clip.transition_out = tr_out;
        self.add_clip_to_track(track_id, clip);
        id
    }

    /// Groups one or more timeline clips into a single nested Compound Clip preserving track order & timing.
    pub fn create_compound_clip(
        &mut self,
        clip_ids: &[ClipId],
        name: impl Into<String>,
    ) -> Option<ClipId> {
        if clip_ids.is_empty() {
            return None;
        }
        let id_set: std::collections::HashSet<ClipId> = clip_ids.iter().copied().collect();
        let mut min_start = f64::INFINITY;
        let mut max_end = 0.0_f64;
        let mut target_video_track: Option<TrackId> = None;

        for track in &self.tracks {
            for c in &track.clips {
                if id_set.contains(&c.id) {
                    min_start = min_start.min(c.start_time);
                    max_end = max_end.max(c.end_time());
                    if track.kind == TrackKind::Video && target_video_track.is_none() {
                        target_video_track = Some(track.id);
                    }
                }
            }
        }
        if !min_start.is_finite() || max_end <= min_start {
            return None;
        }

        let mut nested_tracks: Vec<Track> = Vec::new();
        for track in &mut self.tracks {
            let mut extracted: Vec<Clip> = Vec::new();
            let mut i = 0;
            while i < track.clips.len() {
                if id_set.contains(&track.clips[i].id) {
                    let mut c = track.clips.remove(i);
                    c.start_time = (c.start_time - min_start).max(0.0);
                    extracted.push(c);
                } else {
                    i += 1;
                }
            }
            if !extracted.is_empty() {
                let mut t_copy = Track::new(track.id, track.name.clone(), track.kind);
                t_copy.muted = track.muted;
                t_copy.hidden = track.hidden;
                t_copy.effects = track.effects.clone();
                t_copy.clips = extracted;
                nested_tracks.push(t_copy);
            }
        }
        if nested_tracks.is_empty() {
            return None;
        }

        let dur = (max_end - min_start).max(0.1);
        let dest_track = target_video_track
            .or_else(|| self.first_track_of_kind(TrackKind::Video))
            .unwrap_or_else(|| self.add_track("Compound Track", TrackKind::Video));
        let comp_id = self.alloc_id();
        let comp_clip = Clip::new(
            comp_id,
            name,
            min_start,
            dur,
            ClipContent::Compound(CompoundClipData {
                tracks: nested_tracks,
                internal_duration: dur,
            }),
        );
        self.add_clip_to_track(dest_track, comp_clip);
        Some(comp_id)
    }

    /// Unpacks a Compound Clip back onto main timeline tracks at its current start time.
    pub fn decompose_compound_clip(&mut self, clip_id: ClipId) -> Vec<ClipId> {
        let Some((base_start, base_source_in, data)) = ({
            let mut found = None;
            for track in &mut self.tracks {
                if let Some(pos) = track.clips.iter().position(|c| c.id == clip_id) {
                    if let ClipContent::Compound(data) = &track.clips[pos].content {
                        let start = track.clips[pos].start_time;
                        let src_in = track.clips[pos].source_in;
                        let cloned = data.clone();
                        track.clips.remove(pos);
                        found = Some((start, src_in, cloned));
                    }
                    break;
                }
            }
            found
        }) else {
            return Vec::new();
        };

        let mut restored_ids = Vec::new();
        for nested_track in data.tracks {
            let dest_tid = if self.tracks.iter().any(|t| t.id == nested_track.id && t.kind == nested_track.kind) {
                nested_track.id
            } else {
                self.first_track_of_kind(nested_track.kind)
                    .unwrap_or_else(|| self.add_track(nested_track.name.clone(), nested_track.kind))
            };
            for mut c in nested_track.clips {
                let new_id = self.alloc_id();
                c.id = new_id;
                c.start_time = (base_start + c.start_time - base_source_in).max(0.0);
                self.add_clip_to_track(dest_tid, c);
                restored_ids.push(new_id);
            }
        }
        restored_ids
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

    /// Deletes a clip and shifts all subsequent clips on the same track earlier by the deleted clip's duration.
    pub fn ripple_delete_clip(&mut self, clip_id: ClipId) -> bool {
        for track in &mut self.tracks {
            if let Some(idx) = track.clips.iter().position(|c| c.id == clip_id) {
                let removed = track.clips.remove(idx);
                let shift = removed.duration;
                let cut_after = removed.start_time;
                for c in &mut track.clips {
                    if c.start_time >= cut_after - 1e-4 {
                        c.start_time = (c.start_time - shift).max(0.0);
                    }
                }
                return true;
            }
        }
        false
    }

    /// Shifts clips starting after `after_time` on `track_id` by `delta` (for ripple trimming).
    pub fn ripple_shift_after(
        &mut self,
        track_id: TrackId,
        after_time: f64,
        delta: f64,
        exclude_clip: ClipId,
    ) {
        if delta.abs() < 1e-9 {
            return;
        }
        if let Some(track) = self.tracks.iter_mut().find(|t| t.id == track_id) {
            for c in &mut track.clips {
                if c.id != exclude_clip && c.start_time >= after_time - 1e-4 {
                    c.start_time = (c.start_time + delta).max(0.0);
                }
            }
        }
    }

    /// Duplicates the specified clips onto their current tracks shifted by `time_offset` seconds.
    pub fn duplicate_clips(&mut self, clip_ids: &[ClipId], time_offset: f64) -> Vec<ClipId> {
        let mut to_insert: Vec<(TrackId, Clip)> = Vec::new();
        for &cid in clip_ids {
            if let Some((tid, clip)) = self.find_clip(cid) {
                to_insert.push((tid, clip.clone()));
            }
        }
        let mut created = Vec::with_capacity(to_insert.len());
        for (tid, mut clip) in to_insert {
            let new_id = self.alloc_id();
            clip.id = new_id;
            clip.name = format!("{} (Copy)", clip.name);
            clip.start_time = (clip.start_time + time_offset).max(0.0);
            for eff in &mut clip.effects {
                eff.id = self.alloc_id();
            }
            if self.add_clip_to_track(tid, clip).is_some() {
                created.push(new_id);
            }
        }
        created
    }

    /// Pastes a snapshot of `(TrackId, Clip)` items so the earliest pasted clip starts at `target_time`.
    pub fn paste_clips(&mut self, clipboard: &[(TrackId, Clip)], target_time: f64) -> Vec<ClipId> {
        if clipboard.is_empty() {
            return Vec::new();
        }
        let min_start = clipboard
            .iter()
            .map(|(_, c)| c.start_time)
            .fold(f64::INFINITY, f64::min);
        let shift = target_time.max(0.0) - min_start;
        let mut created = Vec::with_capacity(clipboard.len());
        for (orig_tid, orig_clip) in clipboard {
            let mut clip = orig_clip.clone();
            let new_id = self.alloc_id();
            clip.id = new_id;
            clip.start_time = (clip.start_time + shift).max(0.0);
            for eff in &mut clip.effects {
                eff.id = self.alloc_id();
            }
            let target_tid = if self.tracks.iter().any(|t| t.id == *orig_tid) {
                *orig_tid
            } else {
                self.preferred_video_track_for(&clip.content)
                    .unwrap_or_else(|| {
                        let kind = if matches!(clip.content, ClipContent::Audio { .. }) {
                            TrackKind::Audio
                        } else {
                            TrackKind::Video
                        };
                        self.add_track("Pasted Track", kind)
                    })
            };
            if self.add_clip_to_track(target_tid, clip).is_some() {
                created.push(new_id);
            }
        }
        created
    }

    /// Inserts a freeze-frame clip at `at_time` for `freeze_duration` seconds on a Video clip,
    /// splitting the clip if `at_time` is inside it and shifting the trailing half forward.
    pub fn insert_freeze_frame(
        &mut self,
        clip_id: ClipId,
        at_time: f64,
        freeze_duration: f64,
    ) -> Option<ClipId> {
        let freeze_duration = freeze_duration.clamp(0.1, 60.0);
        let (track_id, orig) = {
            let (tid, c) = self.find_clip(clip_id)?;
            if !matches!(c.content, ClipContent::Video { .. }) {
                return None;
            }
            (tid, c.clone())
        };
        let asset_dur = match &orig.content {
            ClipContent::Video { asset_id, .. } => self
                .get_asset(*asset_id)
                .map(|a| a.duration)
                .unwrap_or(0.0),
            _ => 0.0,
        };
        let clamped_t = at_time.clamp(orig.start_time, orig.end_time());
        let frozen_src_t = orig.source_time_at(clamped_t, asset_dur);

        // If strictly inside the clip, split it first and push the right segment forward
        if clamped_t > orig.start_time + 0.05 && clamped_t < orig.end_time() - 0.05 {
            if let Some(right_id) = self.split_clip(clip_id, clamped_t) {
                if let Some((_, right_clip)) = self.find_clip_mut(right_id) {
                    right_clip.start_time += freeze_duration;
                }
            }
        } else if (clamped_t - orig.start_time).abs() <= 0.05 {
            if let Some((_, c)) = self.find_clip_mut(clip_id) {
                c.start_time += freeze_duration;
            }
        }

        let freeze_id = self.alloc_id();
        let mut freeze_clip = orig.clone();
        freeze_clip.id = freeze_id;
        freeze_clip.name = format!("{} (Freeze)", orig.name);
        freeze_clip.start_time = clamped_t;
        freeze_clip.duration = freeze_duration;
        freeze_clip.freeze_frame = Some(frozen_src_t);
        freeze_clip.keyframes.clear();
        freeze_clip.transform = orig.evaluate_transform(clamped_t);
        freeze_clip.transition_in = ClipTransition::default();
        freeze_clip.transition_out = ClipTransition::default();
        for eff in &mut freeze_clip.effects {
            eff.id = self.alloc_id();
        }
        self.add_clip_to_track(track_id, freeze_clip);
        Some(freeze_id)
    }

    pub fn add_marker(
        &mut self,
        time: f64,
        label: impl Into<String>,
        color: Option<[u8; 3]>,
    ) -> MarkerId {
        let id = self.alloc_id();
        let col = color.unwrap_or_else(|| MARKER_PALETTE[self.markers.len() % MARKER_PALETTE.len()]);
        self.markers
            .push(TimelineMarker::new(id, time.max(0.0), label, col));
        self.markers.sort_by(|a, b| {
            a.time
                .partial_cmp(&b.time)
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        id
    }

    pub fn remove_marker(&mut self, marker_id: MarkerId) -> bool {
        let before = self.markers.len();
        self.markers.retain(|m| m.id != marker_id);
        self.markers.len() != before
    }

    pub fn set_work_area_in(&mut self, time: f64) {
        let t = time.max(0.0);
        self.work_area_in = Some(t);
        if let Some(out) = self.work_area_out {
            if out <= t + 0.05 {
                self.work_area_out = Some((t + 0.5).max(self.total_duration()));
            }
        }
    }

    pub fn set_work_area_out(&mut self, time: f64) {
        let t = time.max(0.1);
        self.work_area_out = Some(t);
        if let Some(in_t) = self.work_area_in {
            if in_t >= t - 0.05 {
                self.work_area_in = Some((t - 0.5).max(0.0));
            }
        }
    }

    pub fn clear_work_area(&mut self) {
        self.work_area_in = None;
        self.work_area_out = None;
    }

    pub fn has_work_area(&self) -> bool {
        self.work_area_in.is_some() || self.work_area_out.is_some()
    }

    /// Returns `(start, end)` for the active work area (or `(0.0, total_duration)` if unset).
    pub fn effective_work_area(&self) -> (f64, f64) {
        let total = self.total_duration().max(0.5);
        let start = self.work_area_in.unwrap_or(0.0).clamp(0.0, total);
        let end = self.work_area_out.unwrap_or(total).max(start + 0.05);
        (start, end)
    }

    /// Splits a clip at `split_time` into two clips, preserving keyframes, effect mix keyframes, audio keyframes, and source trim.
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
        let left_src_span = orig.integrated_source_offset(left_dur);
        let total_src_span = orig.integrated_source_offset(orig.duration);
        let right_src_span = (total_src_span - left_src_span).max(0.0);

        let mut left = orig.clone();
        left.duration = left_dur;
        left.transition_out = ClipTransition::default();
        if orig.reverse && orig.freeze_frame.is_none() {
            // In reverse, the left segment covers the later source range
            left.source_in += right_src_span;
        }
        if !orig.speed_keyframes.is_empty() {
            let mid_speed = orig.evaluate_speed_at(left_dur);
            left.speed_keyframes
                .retain(|kf| kf.time_offset <= left_dur + 1e-4);
            left.upsert_speed_keyframe(left_dur, mid_speed, Easing::Linear);
        }
        left.keyframes.retain(|kf| kf.time_offset <= left_dur + 1e-4);
        if !orig.keyframes.is_empty() {
            left.upsert_keyframe(left_dur, mid_transform, Easing::Linear);
        }
        for eff in &mut left.effects {
            if !eff.mix_keyframes.is_empty() {
                let mid_mix = eff.evaluate_mix(left_dur);
                eff.mix_keyframes.retain(|kf| kf.time_offset <= left_dur + 1e-4);
                eff.upsert_mix_keyframe(left_dur, mid_mix, Easing::Linear);
            }
        }
        match &mut left.content {
            ClipContent::Audio { audio, .. } | ClipContent::Video { audio, .. } => {
                if !audio.keyframes.is_empty() {
                    let (mv, mp) = audio.evaluate_volume_pan(left_dur);
                    audio.keyframes.retain(|kf| kf.time_offset <= left_dur + 1e-4);
                    audio.upsert_keyframe(left_dur, mv, mp, Easing::Linear);
                }
            }
            ClipContent::Drawing(props) => {
                if props.animate_reveal && props.has_recorded_timing() {
                    let cut_rec_t = left_dur * props.playback_speed.clamp(0.05, 50.0);
                    props.strokes.retain(|s| s.appear_at <= cut_rec_t + 1e-4);
                }
            }
            _ => {}
        }

        let mut right = orig;
        right.id = new_id;
        right.name = format!("{} (2)", right.name);
        right.start_time = split_time;
        right.duration = right_dur;
        if !right.reverse && right.freeze_frame.is_none() {
            right.source_in += left_src_span;
        }
        if !right.speed_keyframes.is_empty() {
            let mid_speed = right.evaluate_speed_at(left_dur);
            let mut r_skfs: Vec<SpeedKeyframe> = right
                .speed_keyframes
                .into_iter()
                .filter(|kf| kf.time_offset >= left_dur - 1e-4)
                .map(|mut kf| {
                    kf.time_offset = (kf.time_offset - left_dur).max(0.0);
                    kf
                })
                .collect();
            if !r_skfs.is_empty() && r_skfs[0].time_offset > 0.01 {
                r_skfs.insert(
                    0,
                    SpeedKeyframe {
                        time_offset: 0.0,
                        speed: mid_speed,
                        easing: Easing::Linear,
                    },
                );
            }
            right.speed_keyframes = r_skfs;
        }
        right.transition_in = ClipTransition::default();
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
        for eff in &mut right.effects {
            if !eff.mix_keyframes.is_empty() {
                let mid_mix = eff.evaluate_mix(left_dur);
                let mut r_kfs: Vec<EffectMixKeyframe> = eff
                    .mix_keyframes
                    .iter()
                    .filter(|kf| kf.time_offset >= left_dur - 1e-4)
                    .copied()
                    .map(|mut kf| {
                        kf.time_offset = (kf.time_offset - left_dur).max(0.0);
                        kf
                    })
                    .collect();
                if !r_kfs.is_empty() && r_kfs[0].time_offset > 0.01 {
                    r_kfs.insert(
                        0,
                        EffectMixKeyframe {
                            time_offset: 0.0,
                            mix: mid_mix,
                            easing: Easing::Linear,
                        },
                    );
                }
                eff.mix_keyframes = r_kfs;
            }
        }
        match &mut right.content {
            ClipContent::Audio { audio, .. } | ClipContent::Video { audio, .. } => {
                if !audio.keyframes.is_empty() {
                    let (mv, mp) = audio.evaluate_volume_pan(left_dur);
                    let mut r_kfs: Vec<AudioKeyframe> = audio
                        .keyframes
                        .iter()
                        .filter(|kf| kf.time_offset >= left_dur - 1e-4)
                        .copied()
                        .map(|mut kf| {
                            kf.time_offset = (kf.time_offset - left_dur).max(0.0);
                            kf
                        })
                        .collect();
                    if !r_kfs.is_empty() && r_kfs[0].time_offset > 0.01 {
                        r_kfs.insert(
                            0,
                            AudioKeyframe {
                                time_offset: 0.0,
                                volume: mv,
                                pan: mp,
                                easing: Easing::Linear,
                            },
                        );
                    }
                    audio.keyframes = r_kfs;
                }
            }
            ClipContent::Drawing(props) => {
                if props.animate_reveal && props.has_recorded_timing() {
                    let cut_rec_t = left_dur * props.playback_speed.clamp(0.05, 50.0);
                    props
                        .strokes
                        .retain(|s| !s.disappear_at.is_some_and(|d| d <= cut_rec_t + 1e-4));
                    for s in &mut props.strokes {
                        s.insert_interpolated_point_at(cut_rec_t);
                        s.shift_timing(-cut_rec_t);
                    }
                }
            }
            _ => {}
        }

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

    // -----------------------------------------------------------------------
    // Item 32: Professional Timeline Trim Tools (Slip, Slide, Roll, Close Gaps)
    // -----------------------------------------------------------------------

    fn find_clip_indices(&self, clip_id: ClipId) -> Option<(usize, usize)> {
        for (ti, t) in self.tracks.iter().enumerate() {
            if let Some(ci) = t.clips.iter().position(|c| c.id == clip_id) {
                return Some((ti, ci));
            }
        }
        None
    }

    /// Slip edit: shifts `source_in` by `delta_source` without moving the clip on the timeline.
    pub fn slip_clip(&mut self, clip_id: ClipId, delta_source: f64, asset_duration: Option<f64>) -> bool {
        let Some((_, clip)) = self.find_clip_mut(clip_id) else {
            return false;
        };
        let mut new_in = (clip.source_in + delta_source).max(0.0);
        if let Some(ad) = asset_duration {
            let max_in = (ad - clip.duration * clip.playback_rate.clamp(0.1, 8.0)).max(0.0);
            new_in = new_in.min(max_in);
        }
        if (new_in - clip.source_in).abs() < 1e-6 {
            return false;
        }
        clip.source_in = new_in;
        true
    }

    /// Slide edit: moves `clip_id` by `delta_time` while extending/trimming immediately adjacent
    /// predecessor/successor clips on the same track so overall track timing stays locked.
    pub fn slide_clip(&mut self, clip_id: ClipId, delta_time: f64) -> bool {
        if delta_time.abs() < 1e-6 {
            return false;
        }
        let Some((ti, ci)) = self.find_clip_indices(clip_id) else {
            return false;
        };
        let track = &mut self.tracks[ti];
        let orig_start = track.clips[ci].start_time;
        let orig_end = track.clips[ci].end_time();

        let prev_idx = track
            .clips
            .iter()
            .enumerate()
            .filter(|&(i, c)| i != ci && c.end_time() <= orig_start + 0.05)
            .max_by(|a, b| a.1.end_time().total_cmp(&b.1.end_time()))
            .map(|(i, _)| i);
        let next_idx = track
            .clips
            .iter()
            .enumerate()
            .filter(|&(i, c)| i != ci && c.start_time >= orig_end - 0.05)
            .min_by(|a, b| a.1.start_time.total_cmp(&b.1.start_time))
            .map(|(i, _)| i);

        // Clamp delta so neither clip shrinks below 0.05s or goes before t=0
        let mut dt = delta_time;
        if orig_start + dt < 0.0 {
            dt = -orig_start;
        }
        if let Some(pi) = prev_idx {
            let prev = &track.clips[pi];
            if (prev.end_time() - orig_start).abs() <= 0.05 {
                let min_dt = -(prev.duration - 0.05).max(0.0);
                if dt < min_dt {
                    dt = min_dt;
                }
            }
        }
        if let Some(ni) = next_idx {
            let next = &track.clips[ni];
            if (next.start_time - orig_end).abs() <= 0.05 {
                let max_dt = (next.duration - 0.05).max(0.0);
                if dt > max_dt {
                    dt = max_dt;
                }
            }
        }
        if dt.abs() < 1e-6 {
            return false;
        }

        track.clips[ci].start_time = (orig_start + dt).max(0.0);
        if let Some(pi) = prev_idx {
            if (track.clips[pi].end_time() - orig_start).abs() <= 0.05 {
                track.clips[pi].duration = (track.clips[pi].duration + dt).max(0.05);
            }
        }
        if let Some(ni) = next_idx {
            if (track.clips[ni].start_time - orig_end).abs() <= 0.05 {
                let old_dur = track.clips[ni].duration;
                let new_dur = (old_dur - dt).max(0.05);
                let actual_dt = old_dur - new_dur;
                track.clips[ni].start_time = (track.clips[ni].start_time + actual_dt).max(0.0);
                track.clips[ni].source_in = (track.clips[ni].source_in + actual_dt).max(0.0);
                track.clips[ni].duration = new_dur;
            }
        }
        track
            .clips
            .sort_by(|a, b| a.start_time.total_cmp(&b.start_time));
        true
    }

    /// Roll edit: moves the shared edit point between `left_clip_id` and `right_clip_id` by `delta_time`.
    pub fn roll_edit(&mut self, left_clip_id: ClipId, right_clip_id: ClipId, delta_time: f64) -> bool {
        if delta_time.abs() < 1e-6 || left_clip_id == right_clip_id {
            return false;
        }
        let Some((ti_l, ci_l)) = self.find_clip_indices(left_clip_id) else {
            return false;
        };
        let Some((ti_r, ci_r)) = self.find_clip_indices(right_clip_id) else {
            return false;
        };
        if ti_l != ti_r {
            return false;
        }
        let track = &mut self.tracks[ti_l];
        let min_dt = -(track.clips[ci_l].duration - 0.05).max(0.0);
        let max_dt = (track.clips[ci_r].duration - 0.05).max(0.0);
        let dt = delta_time.clamp(min_dt, max_dt);
        if dt.abs() < 1e-6 {
            return false;
        }
        track.clips[ci_l].duration = (track.clips[ci_l].duration + dt).max(0.05);
        track.clips[ci_r].start_time = (track.clips[ci_r].start_time + dt).max(0.0);
        track.clips[ci_r].source_in = (track.clips[ci_r].source_in + dt).max(0.0);
        track.clips[ci_r].duration = (track.clips[ci_r].duration - dt).max(0.05);
        true
    }

    /// Packs all clips on `track_id` back-to-back starting at `0.0`, removing empty gaps.
    /// Returns the number of clips shifted.
    pub fn close_gaps_on_track(&mut self, track_id: TrackId) -> usize {
        let Some(track) = self.tracks.iter_mut().find(|t| t.id == track_id) else {
            return 0;
        };
        track
            .clips
            .sort_by(|a, b| a.start_time.total_cmp(&b.start_time));
        let mut cursor = 0.0_f64;
        let mut moved = 0usize;
        for clip in &mut track.clips {
            if (clip.start_time - cursor).abs() > 1e-4 {
                clip.start_time = cursor;
                moved += 1;
            }
            cursor = clip.end_time();
        }
        moved
    }

    // -----------------------------------------------------------------------
    // Item 33: Source Monitor Subclips & 3-Point Editing (Insert / Overwrite)
    // -----------------------------------------------------------------------

    pub fn create_subclip(
        &mut self,
        name: impl Into<String>,
        asset_id: AssetId,
        in_time: f64,
        out_time: f64,
    ) -> Option<u64> {
        let asset = self.get_asset(asset_id)?;
        let a_in = in_time.clamp(0.0, asset.duration.max(0.05));
        let a_out = out_time.clamp(a_in + 0.05, asset.duration.max(a_in + 0.05));
        let id = self.alloc_id();
        self.subclips.push(Subclip {
            id,
            name: name.into(),
            asset_id,
            in_time: a_in,
            out_time: a_out,
        });
        Some(id)
    }

    /// Performs a 3-point Insert (`ripple = true`) or Overwrite (`ripple = false`) edit of
    /// `[source_in, source_out]` from `asset_id` onto `track_id` at `timeline_time`.
    pub fn insert_range_at(
        &mut self,
        track_id: TrackId,
        asset_id: AssetId,
        timeline_time: f64,
        source_in: f64,
        source_out: f64,
        ripple: bool,
    ) -> Option<ClipId> {
        let asset = self.get_asset(asset_id)?.clone();
        let t_in = timeline_time.max(0.0);
        let s_in = source_in.max(0.0);
        let dur = (source_out - s_in).max(0.1);
        let t_out = t_in + dur;

        let track_idx = self.tracks.iter().position(|t| t.id == track_id)?;
        let track_kind = self.tracks[track_idx].kind;
        let content = match (track_kind, asset.kind) {
            (TrackKind::Audio, _) => ClipContent::Audio {
                asset_id,
                audio: AudioProperties::default(),
            },
            (TrackKind::Video, MediaKind::Image) => ClipContent::Image { asset_id },
            (TrackKind::Video, MediaKind::Video | MediaKind::ProceduralDemo) => ClipContent::Video {
                asset_id,
                audio: AudioProperties::default(),
            },
            (TrackKind::Video, MediaKind::Audio) => return None,
        };

        if ripple {
            // Split any clip straddling t_in first, then shift everything >= t_in right by `dur`.
            let straddling: Option<ClipId> = self.tracks[track_idx]
                .clips
                .iter()
                .find(|c| c.start_time < t_in - 1e-4 && c.end_time() > t_in + 1e-4)
                .map(|c| c.id);
            if let Some(cid) = straddling {
                self.split_clip(cid, t_in);
            }
            for c in &mut self.tracks[track_idx].clips {
                if c.start_time >= t_in - 1e-4 {
                    c.start_time += dur;
                }
            }
        } else {
            // Overwrite: trim, split, or remove clips overlapping [t_in, t_out]
            let mut next_clips = Vec::with_capacity(self.tracks[track_idx].clips.len() + 2);
            let existing = std::mem::take(&mut self.tracks[track_idx].clips);
            for mut c in existing {
                let cs = c.start_time;
                let ce = c.end_time();
                if ce <= t_in + 1e-4 || cs >= t_out - 1e-4 {
                    next_clips.push(c);
                } else if cs < t_in - 1e-4 && ce > t_out + 1e-4 {
                    // Straddles entire overwrite range -> left + right remnants
                    let mut right = c.clone();
                    right.id = self.alloc_id();
                    let right_offset = t_out - cs;
                    right.start_time = t_out;
                    right.duration = (ce - t_out).max(0.05);
                    right.source_in += right_offset * right.playback_rate.clamp(0.1, 8.0);
                    c.duration = (t_in - cs).max(0.05);
                    next_clips.push(c);
                    next_clips.push(right);
                } else if cs < t_in - 1e-4 {
                    // Trim right end of overlapping predecessor
                    c.duration = (t_in - cs).max(0.05);
                    next_clips.push(c);
                } else if ce > t_out + 1e-4 {
                    // Trim left end of overlapping successor
                    let cut = t_out - cs;
                    c.start_time = t_out;
                    c.duration = (ce - t_out).max(0.05);
                    c.source_in += cut * c.playback_rate.clamp(0.1, 8.0);
                    next_clips.push(c);
                }
                // else completely covered -> dropped
            }
            self.tracks[track_idx].clips = next_clips;
        }

        let new_id = self.alloc_id();
        let mut clip = Clip::new(new_id, asset.name, t_in, dur, content);
        clip.source_in = s_in;
        self.add_clip_to_track(track_id, clip);
        Some(new_id)
    }

    // -----------------------------------------------------------------------
    // Item 34: Layer Parenting & Clip Linking
    // -----------------------------------------------------------------------

    /// Evaluates a clip's world transform by recursively composing any `parent_clip_id` chain
    /// (with cycle protection up to depth 8).
    pub fn evaluate_world_transform(&self, clip_id: ClipId, timeline_time: f64) -> Option<Transform> {
        let (_, clip) = self.find_clip(clip_id)?;
        let mut chain = Vec::new();
        let mut cur = clip;
        let mut visited = Vec::new();
        for _ in 0..8 {
            if visited.contains(&cur.id) {
                break;
            }
            visited.push(cur.id);
            chain.push(cur);
            match cur.parent_clip_id {
                Some(pid) => match self.find_clip(pid) {
                    Some((_, parent)) => cur = parent,
                    None => break,
                },
                None => break,
            }
        }
        // Start from root-most parent and fold down to child
        let mut acc = chain[0].evaluate_transform(timeline_time);
        if chain.len() == 1 {
            return Some(acc);
        }
        let root = chain[chain.len() - 1];
        let mut world = root.evaluate_transform(timeline_time);
        for parent_idx in (0..chain.len() - 1).rev() {
            let child = chain[parent_idx];
            let ct = child.evaluate_transform(timeline_time);
            // Child position is offset from canvas center (0.5, 0.5), rotated & scaled by parent delta
            let dx = (ct.x - 0.5) * world.scale_x;
            let dy = (ct.y - 0.5) * world.scale_y;
            let rad = world.rotation_deg.to_radians();
            let (s, c) = rad.sin_cos();
            let rx = dx * c - dy * s;
            let ry = dx * s + dy * c;
            world = Transform {
                x: world.x + rx,
                y: world.y + ry,
                scale_x: world.scale_x * ct.scale_x,
                scale_y: world.scale_y * ct.scale_y,
                rotation_deg: world.rotation_deg + ct.rotation_deg,
                opacity: (world.opacity * ct.opacity).clamp(0.0, 1.0),
            };
        }
        acc = world;
        Some(acc)
    }

    /// Assigns a shared `linked_group_id` to all specified clips (`>= 2`).
    pub fn link_clips(&mut self, clip_ids: &[ClipId]) -> Option<u64> {
        if clip_ids.len() < 2 {
            return None;
        }
        let gid = self.alloc_id();
        let mut count = 0usize;
        for track in &mut self.tracks {
            for clip in &mut track.clips {
                if clip_ids.contains(&clip.id) {
                    clip.linked_group_id = Some(gid);
                    count += 1;
                }
            }
        }
        (count >= 2).then_some(gid)
    }

    /// Clears `linked_group_id` on the specified clips.
    pub fn unlink_clips(&mut self, clip_ids: &[ClipId]) -> usize {
        let mut count = 0usize;
        for track in &mut self.tracks {
            for clip in &mut track.clips {
                if clip_ids.contains(&clip.id) && clip.linked_group_id.take().is_some() {
                    count += 1;
                }
            }
        }
        count
    }

    /// Returns all clip IDs sharing `clip_id`'s `linked_group_id` (or just `[clip_id]`).
    pub fn linked_clip_ids(&self, clip_id: ClipId) -> Vec<ClipId> {
        let Some((_, c)) = self.find_clip(clip_id) else {
            return Vec::new();
        };
        let Some(gid) = c.linked_group_id else {
            return vec![clip_id];
        };
        let mut out = Vec::new();
        for track in &self.tracks {
            for clip in &track.clips {
                if clip.linked_group_id == Some(gid) {
                    out.push(clip.id);
                }
            }
        }
        out
    }

    // -----------------------------------------------------------------------
    // Item 37: Media Bin Folders, Tags & Unused-Media Cleanup
    // -----------------------------------------------------------------------

    pub fn add_media_folder(&mut self, name: impl Into<String>, color: [u8; 3]) -> u64 {
        let id = self.alloc_id();
        self.media_folders.push(MediaBinFolder {
            id,
            name: name.into(),
            color,
        });
        id
    }

    pub fn delete_media_folder(&mut self, folder_id: u64) -> bool {
        let before = self.media_folders.len();
        self.media_folders.retain(|f| f.id != folder_id);
        if self.media_folders.len() == before {
            return false;
        }
        for meta in self.asset_meta.values_mut() {
            if meta.folder_id == Some(folder_id) {
                meta.folder_id = None;
            }
        }
        true
    }

    pub fn asset_meta_or_default(&self, asset_id: AssetId) -> MediaAssetMeta {
        self.asset_meta.get(&asset_id).cloned().unwrap_or_default()
    }

    pub fn set_asset_folder(&mut self, asset_id: AssetId, folder_id: Option<u64>) {
        self.asset_meta.entry(asset_id).or_default().folder_id = folder_id;
    }

    pub fn set_asset_color_label(&mut self, asset_id: AssetId, color: [u8; 3]) {
        self.asset_meta.entry(asset_id).or_default().color_label = color;
    }

    pub fn add_asset_tag(&mut self, asset_id: AssetId, tag: impl Into<String>) {
        let t = tag.into().trim().to_string();
        if t.is_empty() {
            return;
        }
        let meta = self.asset_meta.entry(asset_id).or_default();
        if !meta.tags.iter().any(|existing| existing.eq_ignore_ascii_case(&t)) {
            meta.tags.push(t);
        }
    }

    pub fn remove_asset_tag(&mut self, asset_id: AssetId, tag: &str) {
        if let Some(meta) = self.asset_meta.get_mut(&asset_id) {
            meta.tags.retain(|t| !t.eq_ignore_ascii_case(tag));
        }
    }

    fn count_asset_in_tracks(tracks: &[Track], asset_id: AssetId) -> usize {
        let mut count = 0usize;
        for track in tracks {
            for clip in &track.clips {
                match &clip.content {
                    ClipContent::Video { asset_id: aid, .. }
                    | ClipContent::Image { asset_id: aid }
                    | ClipContent::Audio { asset_id: aid, .. } => {
                        if *aid == asset_id {
                            count += 1;
                        }
                    }
                    ClipContent::Compound(data) => {
                        count += Self::count_asset_in_tracks(&data.tracks, asset_id);
                    }
                    ClipContent::Multicam(mc) => {
                        count += mc.angles.iter().filter(|a| a.asset_id == asset_id).count();
                    }
                    _ => {}
                }
            }
        }
        count
    }

    pub fn asset_usage_count(&self, asset_id: AssetId) -> usize {
        Self::count_asset_in_tracks(&self.tracks, asset_id)
    }

    pub fn clips_using_asset(&self, asset_id: AssetId) -> Vec<ClipId> {
        let mut out = Vec::new();
        for track in &self.tracks {
            for clip in &track.clips {
                let uses = match &clip.content {
                    ClipContent::Video { asset_id: aid, .. }
                    | ClipContent::Image { asset_id: aid }
                    | ClipContent::Audio { asset_id: aid, .. } => *aid == asset_id,
                    ClipContent::Compound(data) => {
                        Self::count_asset_in_tracks(&data.tracks, asset_id) > 0
                    }
                    ClipContent::Multicam(mc) => mc.angles.iter().any(|a| a.asset_id == asset_id),
                    _ => false,
                };
                if uses {
                    out.push(clip.id);
                }
            }
        }
        out
    }

    pub fn unused_asset_ids(&self) -> Vec<AssetId> {
        self.assets
            .iter()
            .filter(|a| self.asset_usage_count(a.id) == 0)
            .map(|a| a.id)
            .collect()
    }

    pub fn purge_unused_assets(&mut self) -> usize {
        let unused = self.unused_asset_ids();
        if unused.is_empty() {
            return 0;
        }
        let n = unused.len();
        self.assets.retain(|a| !unused.contains(&a.id));
        self.subclips.retain(|s| !unused.contains(&s.asset_id));
        for id in &unused {
            self.asset_meta.remove(id);
        }
        n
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

/// Built-in project templates for common video workflows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProjectTemplateKind {
    YouTube16x9,
    VerticalShorts9x16,
    PipTutorial,
    PodcastAudiogram1x1,
}

impl ProjectTemplateKind {
    pub const ALL: &'static [ProjectTemplateKind] = &[
        ProjectTemplateKind::YouTube16x9,
        ProjectTemplateKind::VerticalShorts9x16,
        ProjectTemplateKind::PipTutorial,
        ProjectTemplateKind::PodcastAudiogram1x1,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::YouTube16x9 => "YouTube 16:9 (Intro + Main + Outro)",
            Self::VerticalShorts9x16 => "Vertical Shorts / Reels (9:16)",
            Self::PipTutorial => "Picture-in-Picture Tutorial (16:9)",
            Self::PodcastAudiogram1x1 => "Podcast Audiogram (Square 1:1)",
        }
    }

    pub fn build_project(self) -> Project {
        let mut p = Project::default();
        p.tracks.clear();
        p.scene_groups.clear();
        p.markers.clear();
        match self {
            Self::YouTube16x9 => {
                p.name = "YouTube Video (16:9)".into();
                p.width = 1920;
                p.height = 1080;
                p.fps = 30.0;
                let g_intro = p.add_scene_group("Intro", Some([76, 154, 245]));
                let g_main = p.add_scene_group("Main Content", Some([72, 198, 152]));
                p.add_track_to_scene_group("V1 Main Footage", TrackKind::Video, Some(g_main));
                p.add_track_to_scene_group("V2 B-Roll / Overlays", TrackKind::Video, Some(g_main));
                p.add_track_to_scene_group("V3 Titles & Graphics", TrackKind::Video, Some(g_intro));
                p.add_track_to_scene_group("A1 Dialogue", TrackKind::Audio, Some(g_main));
                p.add_track_to_scene_group("A2 Music Bed", TrackKind::Audio, Some(g_main));
                p.add_motion_graphic_template(MotionGraphicTemplate::TitleCardCinema, 0.0);
                p.add_motion_graphic_template(MotionGraphicTemplate::LowerThirdModern, 4.5);
                p.add_motion_graphic_template(MotionGraphicTemplate::SubscribeBanner, 10.0);
                p.add_marker(0.0, "Intro", None);
                p.add_marker(4.5, "Main Segment", None);
                p.add_marker(10.0, "CTA / Outro", None);
            }
            Self::VerticalShorts9x16 => {
                p.name = "Vertical Short (9:16)".into();
                p.width = 1080;
                p.height = 1920;
                p.fps = 30.0;
                p.add_track("V1 Vertical Video", TrackKind::Video);
                p.add_track("V2 Captions & Hook", TrackKind::Video);
                p.add_track("V3 Color Adjustment", TrackKind::Video);
                p.add_track("A1 Voice & Music", TrackKind::Audio);
                p.add_motion_graphic_template(MotionGraphicTemplate::CalloutBadge, 0.0);
                let adj = p.add_adjustment_clip(0.0, 15.0);
                let eid = p.alloc_id();
                if let Some((_, c)) = p.find_clip_mut(adj) {
                    c.effects.push(VideoEffect::new(eid, VideoEffectKind::ColorBalance));
                }
                p.add_marker(0.0, "Hook (0-3s)", None);
                p.add_marker(3.0, "Body", None);
            }
            Self::PipTutorial => {
                p.name = "Tutorial (PiP)".into();
                p.width = 1920;
                p.height = 1080;
                p.fps = 30.0;
                p.add_track("V1 Screen Recording", TrackKind::Video);
                p.add_track("V2 Webcam (PiP)", TrackKind::Video);
                p.add_track("V3 Annotations & Callouts", TrackKind::Video);
                p.add_track("A1 Voiceover", TrackKind::Audio);
                p.add_motion_graphic_template(MotionGraphicTemplate::LowerThirdModern, 0.5);
                p.add_marker(0.0, "Step 1", None);
                p.add_marker(5.0, "Step 2", None);
            }
            Self::PodcastAudiogram1x1 => {
                p.name = "Podcast Clip (1:1)".into();
                p.width = 1080;
                p.height = 1080;
                p.fps = 30.0;
                p.background_color = [18, 22, 34, 255];
                p.add_track("V1 Cover Art", TrackKind::Video);
                p.add_track("V2 Captions & Header", TrackKind::Video);
                p.add_track("A1 Podcast Audio", TrackKind::Audio);
                p.add_motion_graphic_template(MotionGraphicTemplate::TitleCardCinema, 0.0);
                p.add_marker(0.0, "Quote Start", None);
            }
        }
        p
    }
}

/// Serializable reusable project template file (`.rvet.json`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectTemplate {
    pub name: String,
    pub description: String,
    pub project: Project,
}

impl ProjectTemplate {
    pub fn from_project(name: impl Into<String>, description: impl Into<String>, mut project: Project) -> Self {
        // Strip external file references so the template acts as a clean structural scaffold
        project.assets.clear();
        for track in &mut project.tracks {
            track.clips.retain(|c| {
                matches!(
                    c.content,
                    ClipContent::Text(_) | ClipContent::Drawing(_) | ClipContent::Adjustment
                )
            });
        }
        Self {
            name: name.into(),
            description: description.into(),
            project,
        }
    }

    pub fn to_json_bytes(&self) -> anyhow::Result<Vec<u8>> {
        Ok(serde_json::to_vec_pretty(self)?)
    }

    pub fn from_json_bytes(bytes: &[u8]) -> anyhow::Result<Self> {
        Ok(serde_json::from_slice(bytes)?)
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
