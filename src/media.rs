use crate::model::{AssetId, MediaAsset, MediaKind};
use anyhow::{anyhow, Context, Result};
use image::AnimationDecoder;

pub const SUPPORTED_VIDEO_EXTENSIONS: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "ogv", "flv", "f4v", "wmv", "asf", "mpg", "mpeg",
    "mpe", "ts", "m2ts", "mts", "vob", "3gp", "3g2", "mxf", "nut", "dv", "y4m", "mjpg", "mjpeg",
    "gif", "apng",
];

pub const SUPPORTED_IMAGE_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "jfif", "webp", "bmp", "tif", "tiff", "ico", "tga", "pnm", "ppm", "pgm",
    "pbm", "pam", "hdr", "dds", "ff",
];

pub const SUPPORTED_AUDIO_EXTENSIONS: &[&str] = &[
    "wav", "mp3", "mp2", "mp1", "ogg", "oga", "flac", "aac", "m4a", "m4b", "aiff", "aif", "aifc",
    "mka", "weba", "opus", "wma", "ac3",
];

pub const SUPPORTED_MEDIA_EXTENSIONS: &[&str] = &[
    // Video & animated containers
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "ogv", "flv", "f4v", "wmv", "asf", "mpg", "mpeg",
    "mpe", "ts", "m2ts", "mts", "vob", "3gp", "3g2", "mxf", "nut", "dv", "y4m", "mjpg", "mjpeg",
    "gif", "apng",
    // Images
    "png", "jpg", "jpeg", "jfif", "webp", "bmp", "tif", "tiff", "ico", "tga", "pnm", "ppm", "pgm",
    "pbm", "pam", "hdr", "dds", "ff",
    // Audio
    "wav", "mp3", "mp2", "mp1", "ogg", "oga", "flac", "aac", "m4a", "m4b", "aiff", "aif", "aifc",
    "mka", "weba", "opus", "wma", "ac3",
];

/// Returns true if `ext` is a video container extension that may require browser/FFmpeg decoding
/// when it uses codecs like H.264/HEVC/VP9/AV1.
pub fn is_video_container_ext(ext: &str) -> bool {
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "mp4"
            | "m4v"
            | "mov"
            | "mkv"
            | "webm"
            | "ogv"
            | "3gp"
            | "3g2"
            | "flv"
            | "f4v"
            | "wmv"
            | "asf"
            | "mpg"
            | "mpeg"
            | "mpe"
            | "ts"
            | "m2ts"
            | "mts"
            | "vob"
            | "mxf"
            | "nut"
            | "dv"
    )
}
use std::collections::HashMap;
#[cfg(not(target_arch = "wasm32"))]
use std::collections::VecDeque;
#[cfg(not(target_arch = "wasm32"))]
use std::fs::File;
#[cfg(not(target_arch = "wasm32"))]
use std::io::BufReader;
use std::io::{Cursor, Read, Seek, SeekFrom};
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::process::Command;
use std::sync::{Arc, Mutex};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

#[derive(Debug, Clone)]
pub struct RgbaFrame {
    pub width: u32,
    pub height: u32,
    /// Packed RGBA8 pixels, length = width * height * 4
    pub data: Vec<u8>,
}

impl RgbaFrame {
    pub fn new(width: u32, height: u32, fill: [u8; 4]) -> Self {
        let count = (width as usize).saturating_mul(height as usize);
        let mut data = Vec::with_capacity(count * 4);
        for _ in 0..count {
            data.extend_from_slice(&fill);
        }
        Self {
            width,
            height,
            data,
        }
    }

    pub fn from_rgba_image(img: image::RgbaImage) -> Self {
        let (width, height) = img.dimensions();
        Self {
            width,
            height,
            data: img.into_raw(),
        }
    }

    #[inline]
    pub fn get_pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        [
            self.data[idx],
            self.data[idx + 1],
            self.data[idx + 2],
            self.data[idx + 3],
        ]
    }

    #[inline]
    pub fn set_pixel(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        let idx = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
        self.data[idx..idx + 4].copy_from_slice(&rgba);
    }
}

#[derive(Debug, Clone)]
pub struct AudioBuffer {
    pub sample_rate: u32,
    pub channels: u16,
    /// Interleaved f32 samples in [-1.0, 1.0]
    pub samples: Vec<f32>,
    /// Precomputed waveform peak amplitudes (0.0..=1.0) at ~60 bins/sec for timeline UI
    pub waveform_peaks: Vec<f32>,
}

impl AudioBuffer {
    pub fn new(sample_rate: u32, channels: u16, samples: Vec<f32>) -> Self {
        let ch = channels.max(1) as usize;
        let total_frames = samples.len() / ch;
        let frames_per_bin = ((sample_rate as usize) / 60).max(1);
        let num_bins = (total_frames + frames_per_bin - 1) / frames_per_bin;
        let mut peaks = Vec::with_capacity(num_bins);
        for b in 0..num_bins {
            let start_f = b * frames_per_bin;
            let end_f = ((b + 1) * frames_per_bin).min(total_frames);
            let mut peak = 0.0_f32;
            for f in start_f..end_f {
                for c in 0..ch {
                    let v = samples[f * ch + c].abs();
                    if v > peak {
                        peak = v;
                    }
                }
            }
            peaks.push(peak.min(1.0));
        }
        Self {
            sample_rate,
            channels,
            samples,
            waveform_peaks: peaks,
        }
    }

    pub fn num_frames(&self) -> usize {
        let ch = self.channels.max(1) as usize;
        self.samples.len() / ch
    }

    pub fn duration(&self) -> f64 {
        self.num_frames() as f64 / self.sample_rate.max(1) as f64
    }

    /// Samples stereo (left, right) at `time_sec` using linear interpolation.
    #[inline]
    pub fn sample_stereo(&self, time_sec: f64) -> (f32, f32) {
        if self.samples.is_empty() || time_sec < 0.0 {
            return (0.0, 0.0);
        }
        let ch = self.channels.max(1) as usize;
        let total_frames = self.samples.len() / ch;
        if total_frames == 0 {
            return (0.0, 0.0);
        }
        let fpos = time_sec * self.sample_rate as f64;
        let i0 = fpos.floor() as usize;
        if i0 >= total_frames {
            return (0.0, 0.0);
        }
        let i1 = (i0 + 1).min(total_frames - 1);
        let frac = (fpos - i0 as f64) as f32;

        let l0 = self.samples[i0 * ch];
        let l1 = self.samples[i1 * ch];
        let r0 = if ch >= 2 { self.samples[i0 * ch + 1] } else { l0 };
        let r1 = if ch >= 2 { self.samples[i1 * ch + 1] } else { l1 };
        (l0 + (l1 - l0) * frac, r0 + (r1 - r0) * frac)
    }
}

#[derive(Debug)]
pub struct DecodedVideoFrames {
    pub fps: f64,
    pub frames: Vec<Arc<RgbaFrame>>,
}

#[cfg(not(target_arch = "wasm32"))]
struct FrameLru {
    capacity: usize,
    map: HashMap<(AssetId, u64), Arc<RgbaFrame>>,
    order: VecDeque<(AssetId, u64)>,
}

#[cfg(not(target_arch = "wasm32"))]
impl FrameLru {
    fn new(capacity: usize) -> Self {
        Self {
            capacity,
            map: HashMap::new(),
            order: VecDeque::new(),
        }
    }

    fn get(&self, key: &(AssetId, u64)) -> Option<Arc<RgbaFrame>> {
        self.map.get(key).cloned()
    }

    fn insert(&mut self, key: (AssetId, u64), val: Arc<RgbaFrame>) {
        if let std::collections::hash_map::Entry::Occupied(mut e) = self.map.entry(key) {
            e.insert(val);
            return;
        }
        if self.order.len() >= self.capacity {
            if let Some(old) = self.order.pop_front() {
                self.map.remove(&old);
            }
        }
        self.order.push_back(key);
        self.map.insert(key, val);
    }
}

/// Status of lightweight proxy generation for an asset.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProxyStatus {
    None,
    Generating,
    Ready { width: u32, height: u32, frames: usize },
    Failed(String),
}

pub struct MediaCache {
    pub images: HashMap<AssetId, Arc<RgbaFrame>>,
    pub audio: HashMap<AssetId, Arc<AudioBuffer>>,
    pub predecoded_videos: HashMap<AssetId, Arc<DecodedVideoFrames>>,
    /// Raw file bytes retained for in-memory/WASM assets so `.rve.zip` project bundling works everywhere.
    pub raw_asset_bytes: HashMap<AssetId, Vec<u8>>,
    /// Lightweight downscaled proxy video frames for responsive scrubbing on heavy footage.
    pub proxy_videos: Arc<Mutex<HashMap<AssetId, Arc<DecodedVideoFrames>>>>,
    /// Lightweight downscaled proxy images.
    pub proxy_images: Arc<Mutex<HashMap<AssetId, Arc<RgbaFrame>>>>,
    /// Per-asset background proxy generation status.
    pub proxy_status: Arc<Mutex<HashMap<AssetId, ProxyStatus>>>,
    /// Cached miniature thumbnail strips for timeline filmstrips `(asset_id, count) -> frames`.
    thumbnail_strips: Mutex<HashMap<(AssetId, usize), Vec<Arc<RgbaFrame>>>>,
    #[cfg(not(target_arch = "wasm32"))]
    ffmpeg_frame_cache: Mutex<FrameLru>,
    pub ffmpeg_path: Option<PathBuf>,
    pub ffprobe_path: Option<PathBuf>,
}

impl Default for MediaCache {
    fn default() -> Self {
        Self::new()
    }
}

impl Clone for MediaCache {
    fn clone(&self) -> Self {
        Self {
            images: self.images.clone(),
            audio: self.audio.clone(),
            predecoded_videos: self.predecoded_videos.clone(),
            raw_asset_bytes: self.raw_asset_bytes.clone(),
            proxy_videos: self.proxy_videos.clone(),
            proxy_images: self.proxy_images.clone(),
            proxy_status: self.proxy_status.clone(),
            thumbnail_strips: Mutex::new(HashMap::new()),
            #[cfg(not(target_arch = "wasm32"))]
            ffmpeg_frame_cache: Mutex::new(FrameLru::new(120)),
            ffmpeg_path: self.ffmpeg_path.clone(),
            ffprobe_path: self.ffprobe_path.clone(),
        }
    }
}

impl MediaCache {
    pub fn new() -> Self {
        Self {
            images: HashMap::new(),
            audio: HashMap::new(),
            predecoded_videos: HashMap::new(),
            raw_asset_bytes: HashMap::new(),
            proxy_videos: Arc::new(Mutex::new(HashMap::new())),
            proxy_images: Arc::new(Mutex::new(HashMap::new())),
            proxy_status: Arc::new(Mutex::new(HashMap::new())),
            thumbnail_strips: Mutex::new(HashMap::new()),
            #[cfg(not(target_arch = "wasm32"))]
            ffmpeg_frame_cache: Mutex::new(FrameLru::new(120)),
            ffmpeg_path: find_executable("ffmpeg"),
            ffprobe_path: find_executable("ffprobe"),
        }
    }

    pub fn has_ffmpeg(&self) -> bool {
        self.ffmpeg_path.is_some()
    }

    /// Imports an in-memory media file (used by browser file pickers, drag-and-drop, and tests).
    pub fn import_bytes(&mut self, id: AssetId, name: String, bytes: Vec<u8>) -> Result<MediaAsset> {
        let raw_copy = bytes.clone();
        let res = self.import_bytes_inner(id, name, bytes);
        if res.is_ok() {
            self.raw_asset_bytes.insert(id, raw_copy);
        }
        res
    }

    fn import_bytes_inner(&mut self, id: AssetId, name: String, bytes: Vec<u8>) -> Result<MediaAsset> {
        let ext = PathBuf::from(&name)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        match ext.as_str() {
            "png" | "apng" => self.load_png_or_apng_bytes(id, name, &bytes),
            "webp" => self.load_webp_bytes(id, name, &bytes),
            "jpg" | "jpeg" | "jfif" | "bmp" | "tif" | "tiff" | "ico" | "tga" | "pnm" | "ppm"
            | "pgm" | "pbm" | "pam" | "hdr" | "dds" | "ff" => {
                self.load_image_bytes(id, name, &bytes)
            }
            "gif" => self.load_gif_bytes(id, name, &bytes),
            "y4m" => self.load_y4m_bytes(id, name, &bytes),
            "mjpg" | "mjpeg" => self.load_raw_mjpeg_bytes(id, name, &bytes),
            "wav" | "mp3" | "mp2" | "mp1" | "ogg" | "oga" | "flac" | "m4a" | "m4b" | "aac"
            | "aiff" | "aif" | "aifc" | "mka" | "weba" | "opus" | "wma" | "ac3" => {
                self.load_audio_bytes(id, name, bytes, &ext)
            }
            "avi" => {
                if let Ok(asset) = self.load_mjpeg_avi_bytes(id, name.clone(), &bytes) {
                    return Ok(asset);
                }
                #[cfg(not(target_arch = "wasm32"))]
                if self.has_ffmpeg() {
                    return self.import_bytes_via_temp_ffmpeg(id, &name, &bytes);
                }
                Err(anyhow!(
                    "AVI video '{name}' does not use built-in MJPEG encoding. Install FFmpeg on desktop to import other AVI codecs."
                ))
            }
            "mp4" | "m4v" | "mov" | "3gp" | "3g2" => {
                let mp4_err = match self.load_isomp4_video_bytes(id, name.clone(), &bytes, &ext) {
                    Ok(asset) => return Ok(asset),
                    Err(e) => e,
                };
                #[cfg(not(target_arch = "wasm32"))]
                if self.has_ffmpeg() {
                    if let Ok(asset) = self.import_bytes_via_temp_ffmpeg(id, &name, &bytes) {
                        return Ok(asset);
                    }
                }
                // Handle audio-only MP4/MOV/3GP files via Symphonia if no video track exists
                if !isomp4_has_video_track(&bytes) {
                    if let Ok(asset) = self.load_audio_bytes(id, name.clone(), bytes, &ext) {
                        return Ok(asset);
                    }
                }
                Err(mp4_err)
            }
            "mkv" | "webm" | "ogv" | "flv" | "f4v" | "wmv" | "asf" | "mpg" | "mpeg" | "mpe"
            | "ts" | "m2ts" | "mts" | "vob" | "mxf" | "nut" | "dv" => {
                #[cfg(not(target_arch = "wasm32"))]
                if self.has_ffmpeg() {
                    return self.import_bytes_via_temp_ffmpeg(id, &name, &bytes);
                }
                Err(anyhow!(
                    "In-memory import of .{ext} video requires FFmpeg on desktop or browser video decoding in WebAssembly."
                ))
            }
            _ => {
                if let Ok(asset) = self.load_png_or_apng_bytes(id, name.clone(), &bytes) {
                    return Ok(asset);
                }
                if let Ok(asset) = self.load_webp_bytes(id, name.clone(), &bytes) {
                    return Ok(asset);
                }
                if let Ok(asset) = self.load_image_bytes(id, name.clone(), &bytes) {
                    return Ok(asset);
                }
                if let Ok(asset) = self.load_mjpeg_avi_bytes(id, name.clone(), &bytes) {
                    return Ok(asset);
                }
                if let Ok(asset) = self.load_isomp4_video_bytes(id, name.clone(), &bytes, "mp4") {
                    return Ok(asset);
                }
                if let Ok(asset) = self.load_y4m_bytes(id, name.clone(), &bytes) {
                    return Ok(asset);
                }
                self.load_audio_bytes(id, name, bytes, &ext)
            }
        }
    }

    /// Registers a pre-decoded video (e.g., decoded natively by the browser in WebAssembly) into the cache.
    pub fn insert_predecoded_video(
        &mut self,
        id: AssetId,
        name: String,
        width: u32,
        height: u32,
        fps: f64,
        duration: f64,
        frames: Vec<Arc<RgbaFrame>>,
        audio: Option<AudioBuffer>,
    ) -> Result<MediaAsset> {
        if frames.is_empty() {
            return Err(anyhow!("Decoded video '{name}' contained zero frames"));
        }
        let fps = fps.clamp(1.0, 120.0);
        let duration = duration.max(frames.len() as f64 / fps).max(0.1);
        let has_audio = audio.is_some();
        if let Some(abuf) = audio {
            self.audio.insert(id, Arc::new(abuf));
        }
        self.predecoded_videos
            .insert(id, Arc::new(DecodedVideoFrames { fps, frames }));
        Ok(MediaAsset {
            id,
            path: PathBuf::from(&name),
            name,
            kind: MediaKind::Video,
            duration,
            width,
            height,
            fps,
            has_audio,
            procedural_tag: None,
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn import_bytes_via_temp_ffmpeg(
        &mut self,
        id: AssetId,
        name: &str,
        bytes: &[u8],
    ) -> Result<MediaAsset> {
        let safe_name: String = name
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let dir = std::env::temp_dir().join("rve_dropped_media");
        std::fs::create_dir_all(&dir)?;
        let temp_path = dir.join(format!("{}_{}_{}", std::process::id(), id, safe_name));
        std::fs::write(&temp_path, bytes)?;
        let mut asset = self.load_ffmpeg_video_asset(id, &temp_path)?;
        asset.name = name.to_string();
        Ok(asset)
    }

    fn frames_to_video_asset(
        &mut self,
        id: AssetId,
        name: String,
        path: PathBuf,
        raw_frames: Vec<image::Frame>,
    ) -> MediaAsset {
        let mut frames = Vec::with_capacity(raw_frames.len());
        let mut total_ms = 0.0_f64;
        let (mut w, mut h) = (1, 1);
        for rf in raw_frames {
            let (num, den) = rf.delay().numer_denom_ms();
            let ms = if den > 0 && num > 0 {
                num as f64 / den as f64
            } else {
                100.0
            };
            total_ms += ms;
            let rgba = rf.into_buffer();
            w = rgba.width();
            h = rgba.height();
            frames.push(Arc::new(RgbaFrame::from_rgba_image(rgba)));
        }
        let duration = (total_ms / 1000.0).max(0.1);
        let fps = (frames.len() as f64 / duration).clamp(1.0, 60.0);
        self.predecoded_videos
            .insert(id, Arc::new(DecodedVideoFrames { fps, frames }));
        MediaAsset {
            id,
            path,
            name,
            kind: MediaKind::Video,
            duration,
            width: w,
            height: h,
            fps,
            has_audio: false,
            procedural_tag: None,
        }
    }

    fn load_image_bytes(&mut self, id: AssetId, name: String, bytes: &[u8]) -> Result<MediaAsset> {
        // Try extension-hinted format first (required for headerless formats like TGA),
        // then fall back to magic-byte guessing.
        let decoded = image::ImageFormat::from_path(&name)
            .ok()
            .and_then(|fmt| image::load_from_memory_with_format(bytes, fmt).ok());
        let img = match decoded {
            Some(img) => img,
            None => image::load_from_memory(bytes)
                .with_context(|| format!("Failed to decode image '{name}'"))?,
        }
        .to_rgba8();
        let (width, height) = img.dimensions();
        let frame = Arc::new(RgbaFrame::from_rgba_image(img));
        self.images.insert(id, frame);
        Ok(MediaAsset {
            id,
            path: PathBuf::from(&name),
            name,
            kind: MediaKind::Image,
            duration: 5.0,
            width,
            height,
            fps: 30.0,
            has_audio: false,
            procedural_tag: None,
        })
    }

    fn load_png_or_apng_bytes(
        &mut self,
        id: AssetId,
        name: String,
        bytes: &[u8],
    ) -> Result<MediaAsset> {
        if let Ok(decoder) = image::codecs::png::PngDecoder::new(Cursor::new(bytes)) {
            if decoder.is_apng().unwrap_or(false) {
                if let Ok(apng) = decoder.apng() {
                    if let Ok(raw_frames) = apng.into_frames().collect_frames() {
                        if raw_frames.len() > 1 {
                            let path = PathBuf::from(&name);
                            return Ok(self.frames_to_video_asset(id, name, path, raw_frames));
                        }
                    }
                }
            }
        }
        self.load_image_bytes(id, name, bytes)
    }

    fn load_webp_bytes(&mut self, id: AssetId, name: String, bytes: &[u8]) -> Result<MediaAsset> {
        if let Ok(decoder) = image::codecs::webp::WebPDecoder::new(Cursor::new(bytes)) {
            if decoder.has_animation() {
                if let Ok(raw_frames) = decoder.into_frames().collect_frames() {
                    if raw_frames.len() > 1 {
                        let path = PathBuf::from(&name);
                        return Ok(self.frames_to_video_asset(id, name, path, raw_frames));
                    }
                }
            }
        }
        self.load_image_bytes(id, name, bytes)
    }

    fn load_gif_bytes(&mut self, id: AssetId, name: String, bytes: &[u8]) -> Result<MediaAsset> {
        let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(bytes))?;
        let raw_frames = decoder.into_frames().collect_frames()?;
        if raw_frames.len() <= 1 {
            return self.load_image_bytes(id, name, bytes);
        }
        let path = PathBuf::from(&name);
        Ok(self.frames_to_video_asset(id, name, path, raw_frames))
    }

    fn load_audio_bytes(
        &mut self,
        id: AssetId,
        name: String,
        bytes: Vec<u8>,
        ext: &str,
    ) -> Result<MediaAsset> {
        let buf = decode_audio_bytes(bytes, if ext.is_empty() { None } else { Some(ext) })?;
        let duration = buf.duration();
        self.audio.insert(id, Arc::new(buf));
        Ok(MediaAsset {
            id,
            path: PathBuf::from(&name),
            name,
            kind: MediaKind::Audio,
            duration,
            width: 0,
            height: 0,
            fps: 0.0,
            has_audio: true,
            procedural_tag: None,
        })
    }

    fn load_mjpeg_avi_bytes(
        &mut self,
        id: AssetId,
        name: String,
        bytes: &[u8],
    ) -> Result<MediaAsset> {
        let (frames, fps, w, h, audio_opt) = decode_mjpeg_avi_bytes(bytes)?;
        if frames.is_empty() {
            return Err(anyhow!("AVI contains no MJPEG frames"));
        }
        let duration = frames.len() as f64 / fps.max(1.0);
        let has_audio = audio_opt.is_some();
        if let Some(abuf) = audio_opt {
            self.audio.insert(id, Arc::new(abuf));
        }
        self.predecoded_videos
            .insert(id, Arc::new(DecodedVideoFrames { fps, frames }));
        Ok(MediaAsset {
            id,
            path: PathBuf::from(&name),
            name,
            kind: MediaKind::Video,
            duration,
            width: w,
            height: h,
            fps,
            has_audio,
            procedural_tag: None,
        })
    }

    fn load_isomp4_video_bytes(
        &mut self,
        id: AssetId,
        name: String,
        bytes: &[u8],
        ext: &str,
    ) -> Result<MediaAsset> {
        let (frames, fps, w, h, audio_opt) = decode_isomp4_video_bytes(bytes, ext)?;
        if frames.is_empty() {
            return Err(anyhow!("MP4/MOV '{name}' contains no decodable video frames"));
        }
        let duration = frames.len() as f64 / fps.max(1.0);
        let has_audio = audio_opt.is_some();
        if let Some(abuf) = audio_opt {
            self.audio.insert(id, Arc::new(abuf));
        }
        self.predecoded_videos
            .insert(id, Arc::new(DecodedVideoFrames { fps, frames }));
        Ok(MediaAsset {
            id,
            path: PathBuf::from(&name),
            name,
            kind: MediaKind::Video,
            duration,
            width: w,
            height: h,
            fps,
            has_audio,
            procedural_tag: None,
        })
    }

    fn load_y4m_bytes(&mut self, id: AssetId, name: String, bytes: &[u8]) -> Result<MediaAsset> {
        let (frames, fps, w, h) = decode_y4m_bytes(bytes)?;
        if frames.is_empty() {
            return Err(anyhow!("Y4M file '{name}' contains no frames"));
        }
        let duration = frames.len() as f64 / fps.max(1.0);
        self.predecoded_videos
            .insert(id, Arc::new(DecodedVideoFrames { fps, frames }));
        Ok(MediaAsset {
            id,
            path: PathBuf::from(&name),
            name,
            kind: MediaKind::Video,
            duration,
            width: w,
            height: h,
            fps,
            has_audio: false,
            procedural_tag: None,
        })
    }

    fn load_raw_mjpeg_bytes(
        &mut self,
        id: AssetId,
        name: String,
        bytes: &[u8],
    ) -> Result<MediaAsset> {
        let (frames, fps, w, h) = decode_raw_mjpeg_bytes(bytes, 30.0)?;
        if frames.is_empty() {
            return Err(anyhow!("MJPEG stream '{name}' contains no JPEG frames"));
        }
        let duration = frames.len() as f64 / fps.max(1.0);
        self.predecoded_videos
            .insert(id, Arc::new(DecodedVideoFrames { fps, frames }));
        Ok(MediaAsset {
            id,
            path: PathBuf::from(&name),
            name,
            kind: MediaKind::Video,
            duration,
            width: w,
            height: h,
            fps,
            has_audio: false,
            procedural_tag: None,
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    pub fn import_file(&mut self, id: AssetId, path: &Path) -> Result<MediaAsset> {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        match ext.as_str() {
            "png" | "apng" => self.load_png_or_apng_asset(id, path),
            "webp" => self.load_webp_asset(id, path),
            "jpg" | "jpeg" | "jfif" | "bmp" | "tif" | "tiff" | "ico" | "tga" | "pnm" | "ppm"
            | "pgm" | "pbm" | "pam" | "hdr" | "dds" | "ff" => self.load_image_asset(id, path),
            "gif" => self.load_gif_asset(id, path),
            "y4m" => self.load_y4m_asset(id, path),
            "mjpg" | "mjpeg" => self.load_raw_mjpeg_asset(id, path),
            "wav" | "mp3" | "mp2" | "mp1" | "ogg" | "oga" | "flac" | "m4a" | "m4b" | "aac"
            | "aiff" | "aif" | "aifc" | "mka" | "weba" | "opus" | "wma" | "ac3" => {
                self.load_audio_asset(id, path)
            }
            "avi" => {
                if let Ok(asset) = self.load_mjpeg_avi_asset(id, path) {
                    return Ok(asset);
                }
                self.load_ffmpeg_video_asset(id, path)
            }
            "mp4" | "m4v" | "mov" | "3gp" | "3g2" => {
                // When FFmpeg is installed, prefer streaming via FFmpeg (handles H.264/HEVC/AV1/etc. smoothly).
                if self.has_ffmpeg() {
                    if let Ok(asset) = self.load_ffmpeg_video_asset(id, path) {
                        return Ok(asset);
                    }
                }
                // Pure-Rust ISO BMFF MP4/MOV fallback (decodes MJPEG/PNG/Raw video + Symphonia audio with no FFmpeg!)
                match self.load_isomp4_video_asset(id, path) {
                    Ok(asset) => Ok(asset),
                    Err(mp4_err) => {
                        if let Ok(bytes) = std::fs::read(path) {
                            if !isomp4_has_video_track(&bytes) {
                                if let Ok(asset) = self.load_audio_asset(id, path) {
                                    return Ok(asset);
                                }
                            }
                        }
                        if self.has_ffmpeg() {
                            self.load_ffmpeg_video_asset(id, path)
                        } else {
                            Err(mp4_err)
                        }
                    }
                }
            }
            "mkv" | "webm" | "ogv" | "flv" | "f4v" | "wmv" | "asf" | "mpg" | "mpeg" | "mpe"
            | "ts" | "m2ts" | "mts" | "vob" | "mxf" | "nut" | "dv" => {
                self.load_ffmpeg_video_asset(id, path)
            }
            _ => {
                // Try image/animated image first, then audio, then pure-Rust video containers, then ffmpeg
                if let Ok(asset) = self.load_image_asset(id, path) {
                    return Ok(asset);
                }
                if let Ok(asset) = self.load_audio_asset(id, path) {
                    return Ok(asset);
                }
                if let Ok(asset) = self.load_isomp4_video_asset(id, path) {
                    return Ok(asset);
                }
                if let Ok(asset) = self.load_y4m_asset(id, path) {
                    return Ok(asset);
                }
                self.load_ffmpeg_video_asset(id, path)
            }
        }
    }

    pub fn load_asset_into_cache(&mut self, asset: &MediaAsset) -> Result<()> {
        match asset.kind {
            MediaKind::ProceduralDemo => {
                if let Some(tag) = &asset.procedural_tag {
                    match tag.as_str() {
                        "sticker_star" => {
                            self.images
                                .insert(asset.id, Arc::new(generate_sticker_star(256, 256)));
                        }
                        "sticker_cursor" => {
                            self.images
                                .insert(asset.id, Arc::new(generate_sticker_badge(240, 240)));
                        }
                        "demo_audio" => {
                            self.audio
                                .insert(asset.id, Arc::new(generate_demo_music(asset.duration, 48_000)));
                        }
                        _ => {}
                    }
                }
                Ok(())
            }
            MediaKind::Image => {
                #[cfg(not(target_arch = "wasm32"))]
                if !self.images.contains_key(&asset.id) {
                    if asset.path.exists() {
                        let _ = self.load_image_asset(asset.id, &asset.path)?;
                    } else {
                        return Err(anyhow!("Missing image file: {}", asset.path.display()));
                    }
                }
                Ok(())
            }
            MediaKind::Audio => {
                #[cfg(not(target_arch = "wasm32"))]
                if !self.audio.contains_key(&asset.id) {
                    if asset.path.exists() {
                        let _ = self.load_audio_asset(asset.id, &asset.path)?;
                    } else {
                        return Err(anyhow!("Missing audio file: {}", asset.path.display()));
                    }
                }
                Ok(())
            }
            MediaKind::Video => {
                #[cfg(not(target_arch = "wasm32"))]
                if !asset.path.exists() && !self.predecoded_videos.contains_key(&asset.id) {
                    return Err(anyhow!("Missing video file: {}", asset.path.display()));
                }
                #[cfg(not(target_arch = "wasm32"))]
                if asset.path.exists() {
                    let ext = asset
                        .path
                        .extension()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if !self.predecoded_videos.contains_key(&asset.id) {
                        match ext.as_str() {
                            "gif" => {
                                let _ = self.load_gif_asset(asset.id, &asset.path);
                            }
                            "png" | "apng" => {
                                let _ = self.load_png_or_apng_asset(asset.id, &asset.path);
                            }
                            "webp" => {
                                let _ = self.load_webp_asset(asset.id, &asset.path);
                            }
                            "avi" => {
                                let _ = self.load_mjpeg_avi_asset(asset.id, &asset.path);
                            }
                            "y4m" => {
                                let _ = self.load_y4m_asset(asset.id, &asset.path);
                            }
                            "mjpg" | "mjpeg" => {
                                let _ = self.load_raw_mjpeg_asset(asset.id, &asset.path);
                            }
                            "mp4" | "m4v" | "mov" | "3gp" | "3g2" if !self.has_ffmpeg() => {
                                let _ = self.load_isomp4_video_asset(asset.id, &asset.path);
                            }
                            _ => {}
                        }
                    }
                    if asset.has_audio && !self.audio.contains_key(&asset.id) {
                        if let Ok(buf) = self.extract_audio_via_ffmpeg(&asset.path) {
                            self.audio.insert(asset.id, Arc::new(buf));
                        }
                    }
                }
                Ok(())
            }
        }
    }

    /// Returns `true` if the asset's media payload is available in memory or on disk.
    pub fn is_asset_available(&self, asset: &MediaAsset) -> bool {
        match asset.kind {
            MediaKind::ProceduralDemo => true,
            MediaKind::Image => self.images.contains_key(&asset.id),
            MediaKind::Audio => self.audio.contains_key(&asset.id),
            MediaKind::Video => {
                if self.predecoded_videos.contains_key(&asset.id) {
                    return true;
                }
                #[cfg(not(target_arch = "wasm32"))]
                {
                    asset.path.exists()
                }
                #[cfg(target_arch = "wasm32")]
                {
                    false
                }
            }
        }
    }

    /// Returns IDs of all non-procedural assets in `project` whose media could not be loaded.
    pub fn find_missing_assets(&self, project: &crate::model::Project) -> Vec<AssetId> {
        project
            .assets
            .iter()
            .filter(|a| !self.is_asset_available(a))
            .map(|a| a.id)
            .collect()
    }

    /// Relinks a missing asset to a new file path on desktop and loads it into cache.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn relink_asset_path(&mut self, asset: &mut MediaAsset, new_path: &Path) -> Result<()> {
        let imported = self.import_file(asset.id, new_path)?;
        asset.path = imported.path;
        asset.name = imported.name;
        asset.width = imported.width;
        asset.height = imported.height;
        asset.fps = imported.fps;
        asset.duration = imported.duration;
        asset.has_audio = imported.has_audio;
        Ok(())
    }

    /// Relinks a missing asset using in-memory file bytes (works on desktop & WASM).
    pub fn relink_asset_bytes(
        &mut self,
        asset: &mut MediaAsset,
        name: String,
        bytes: Vec<u8>,
    ) -> Result<()> {
        let imported = self.import_bytes(asset.id, name, bytes)?;
        asset.path = imported.path;
        asset.name = imported.name;
        asset.width = imported.width;
        asset.height = imported.height;
        asset.fps = imported.fps;
        asset.duration = imported.duration;
        asset.has_audio = imported.has_audio;
        Ok(())
    }

    /// Attempts to relink all missing assets in `project` by matching filenames inside `search_dir`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn auto_relink_in_dir(
        &mut self,
        project: &mut crate::model::Project,
        search_dir: &Path,
    ) -> usize {
        let missing_ids = self.find_missing_assets(project);
        let mut relinked = 0usize;
        for id in missing_ids {
            let Some(asset) = project.assets.iter_mut().find(|a| a.id == id) else {
                continue;
            };
            let fname = asset
                .path
                .file_name()
                .map(|s| s.to_os_string())
                .unwrap_or_else(|| std::ffi::OsString::from(&asset.name));
            let candidate = search_dir.join(&fname);
            if candidate.exists() && self.relink_asset_path(asset, &candidate).is_ok() {
                relinked += 1;
            }
        }
        relinked
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn load_image_asset(&mut self, id: AssetId, path: &Path) -> Result<MediaAsset> {
        let img = image::open(path)
            .with_context(|| format!("Failed to open image {}", path.display()))?
            .to_rgba8();
        let (width, height) = img.dimensions();
        let frame = Arc::new(RgbaFrame::from_rgba_image(img));
        self.images.insert(id, frame);
        Ok(MediaAsset {
            id,
            name: path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Image")
                .to_string(),
            path: path.to_path_buf(),
            kind: MediaKind::Image,
            duration: 5.0,
            width,
            height,
            fps: 30.0,
            has_audio: false,
            procedural_tag: None,
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn load_png_or_apng_asset(&mut self, id: AssetId, path: &Path) -> Result<MediaAsset> {
        let bytes = std::fs::read(path)
            .with_context(|| format!("Failed to read {}", path.display()))?;
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Image.png")
            .to_string();
        let mut asset = self.load_png_or_apng_bytes(id, name, &bytes)?;
        asset.path = path.to_path_buf();
        Ok(asset)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn load_webp_asset(&mut self, id: AssetId, path: &Path) -> Result<MediaAsset> {
        let bytes = std::fs::read(path)
            .with_context(|| format!("Failed to read {}", path.display()))?;
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Image.webp")
            .to_string();
        let mut asset = self.load_webp_bytes(id, name, &bytes)?;
        asset.path = path.to_path_buf();
        Ok(asset)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn load_gif_asset(&mut self, id: AssetId, path: &Path) -> Result<MediaAsset> {
        let file = File::open(path)?;
        let decoder = image::codecs::gif::GifDecoder::new(BufReader::new(file))?;
        let raw_frames = decoder.into_frames().collect_frames()?;
        if raw_frames.len() <= 1 {
            return self.load_image_asset(id, path);
        }
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("GIF")
            .to_string();
        Ok(self.frames_to_video_asset(id, name, path.to_path_buf(), raw_frames))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn load_isomp4_video_asset(&mut self, id: AssetId, path: &Path) -> Result<MediaAsset> {
        let bytes = std::fs::read(path)
            .with_context(|| format!("Failed to read {}", path.display()))?;
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("mp4")
            .to_ascii_lowercase();
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Video.mp4")
            .to_string();
        let mut asset = self.load_isomp4_video_bytes(id, name, &bytes, &ext)?;
        asset.path = path.to_path_buf();
        Ok(asset)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn load_y4m_asset(&mut self, id: AssetId, path: &Path) -> Result<MediaAsset> {
        let bytes = std::fs::read(path)
            .with_context(|| format!("Failed to read {}", path.display()))?;
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Video.y4m")
            .to_string();
        let mut asset = self.load_y4m_bytes(id, name, &bytes)?;
        asset.path = path.to_path_buf();
        Ok(asset)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn load_raw_mjpeg_asset(&mut self, id: AssetId, path: &Path) -> Result<MediaAsset> {
        let bytes = std::fs::read(path)
            .with_context(|| format!("Failed to read {}", path.display()))?;
        let name = path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("Video.mjpg")
            .to_string();
        let mut asset = self.load_raw_mjpeg_bytes(id, name, &bytes)?;
        asset.path = path.to_path_buf();
        Ok(asset)
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn load_audio_asset(&mut self, id: AssetId, path: &Path) -> Result<MediaAsset> {
        let buf = match decode_audio_file(path) {
            Ok(b) => b,
            Err(sym_err) => {
                if self.ffmpeg_path.is_some() {
                    self.extract_audio_via_ffmpeg(path).map_err(|_| sym_err)?
                } else {
                    return Err(sym_err);
                }
            }
        };
        let duration = buf.duration();
        self.audio.insert(id, Arc::new(buf));
        Ok(MediaAsset {
            id,
            name: path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Audio")
                .to_string(),
            path: path.to_path_buf(),
            kind: MediaKind::Audio,
            duration,
            width: 0,
            height: 0,
            fps: 0.0,
            has_audio: true,
            procedural_tag: None,
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn load_mjpeg_avi_asset(&mut self, id: AssetId, path: &Path) -> Result<MediaAsset> {
        let (frames, fps, w, h, audio_opt) = decode_mjpeg_avi(path)?;
        if frames.is_empty() {
            return Err(anyhow!("AVI contains no MJPEG frames"));
        }
        let duration = frames.len() as f64 / fps.max(1.0);
        let has_audio = audio_opt.is_some();
        if let Some(abuf) = audio_opt {
            self.audio.insert(id, Arc::new(abuf));
        }
        self.predecoded_videos
            .insert(id, Arc::new(DecodedVideoFrames { fps, frames }));
        Ok(MediaAsset {
            id,
            name: path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Video.avi")
                .to_string(),
            path: path.to_path_buf(),
            kind: MediaKind::Video,
            duration,
            width: w,
            height: h,
            fps,
            has_audio,
            procedural_tag: None,
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn load_ffmpeg_video_asset(&mut self, id: AssetId, path: &Path) -> Result<MediaAsset> {
        let (width, height, fps, duration, found_video, has_audio) =
            if let Some(ffprobe) = self.ffprobe_path.clone() {
                let output = Command::new(&ffprobe)
                    .args([
                        "-v",
                        "error",
                        "-print_format",
                        "json",
                        "-show_format",
                        "-show_streams",
                    ])
                    .arg(path)
                    .output()
                    .context("Failed to execute ffprobe")?;

                if !output.status.success() {
                    return Err(anyhow!(
                        "ffprobe failed: {}",
                        String::from_utf8_lossy(&output.stderr)
                    ));
                }

                let json: serde_json::Value = serde_json::from_slice(&output.stdout)?;
                let streams = json["streams"]
                    .as_array()
                    .ok_or_else(|| anyhow!("No streams found in media file"))?;

                let mut width = 1280_u32;
                let mut height = 720_u32;
                let mut fps = 30.0_f64;
                let mut has_audio = false;
                let mut found_video = false;

                for st in streams {
                    match st["codec_type"].as_str() {
                        Some("video") if !found_video => {
                            found_video = true;
                            width = st["width"].as_u64().unwrap_or(1280) as u32;
                            height = st["height"].as_u64().unwrap_or(720) as u32;
                            if let Some(r_str) = st["avg_frame_rate"]
                                .as_str()
                                .or_else(|| st["r_frame_rate"].as_str())
                            {
                                fps = parse_fraction(r_str).unwrap_or(30.0).clamp(1.0, 120.0);
                            }
                        }
                        Some("audio") => {
                            has_audio = true;
                        }
                        _ => {}
                    }
                }

                let duration = json["format"]["duration"]
                    .as_str()
                    .and_then(|s| s.parse::<f64>().ok())
                    .unwrap_or(5.0)
                    .max(0.1);
                (width, height, fps, duration, found_video, has_audio)
            } else if let Some(ffmpeg) = self.ffmpeg_path.clone() {
                // Fallback metadata probing using `ffmpeg -i` when `ffprobe` is not installed
                let output = Command::new(&ffmpeg)
                    .args(["-hide_banner", "-i"])
                    .arg(path)
                    .output()
                    .context("Failed to execute ffmpeg")?;
                let stderr = String::from_utf8_lossy(&output.stderr);
                parse_ffmpeg_probe_stderr(&stderr)
                    .ok_or_else(|| anyhow!("Could not probe media streams via ffmpeg"))?
            } else {
                return Err(anyhow!(
                    "FFmpeg is not installed in PATH. Install FFmpeg to import H.264/HEVC/VP9 MP4/MKV/WebM/MOV/MPEG/TS files, or use built-in MJPEG/PNG MP4/MOV, MJPEG AVI, Y4M, animated GIF/WebP/APNG, images, and WAV/MP3/OGG/FLAC/AAC/M4A/AIFF/MKA."
                ));
            };

        if !found_video {
            return self.load_audio_asset(id, path);
        }

        if has_audio {
            if let Ok(abuf) = self.extract_audio_via_ffmpeg(path) {
                self.audio.insert(id, Arc::new(abuf));
            }
        }

        Ok(MediaAsset {
            id,
            name: path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("Video")
                .to_string(),
            path: path.to_path_buf(),
            kind: MediaKind::Video,
            duration,
            width,
            height,
            fps,
            has_audio,
            procedural_tag: None,
        })
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn extract_audio_via_ffmpeg(&self, path: &Path) -> Result<AudioBuffer> {
        let ffmpeg = self
            .ffmpeg_path
            .as_ref()
            .ok_or_else(|| anyhow!("ffmpeg not found"))?;
        let output = Command::new(ffmpeg)
            .args(["-v", "error", "-i"])
            .arg(path)
            .args([
                "-vn",
                "-acodec",
                "pcm_f32le",
                "-ar",
                "48000",
                "-ac",
                "2",
                "-f",
                "f32le",
                "pipe:1",
            ])
            .output()?;
        if !output.status.success() {
            return Err(anyhow!("ffmpeg audio extraction failed"));
        }
        let mut samples = Vec::with_capacity(output.stdout.len() / 4);
        for chunk in output.stdout.chunks_exact(4) {
            samples.push(f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]));
        }
        Ok(AudioBuffer::new(48_000, 2, samples))
    }

    /// Registers procedural sample assets (demo animated background, moving sticker image, and soundtrack).
    pub fn register_procedural_assets(
        &mut self,
        video_id: AssetId,
        sticker_id: AssetId,
        audio_id: AssetId,
    ) -> (MediaAsset, MediaAsset, MediaAsset) {
        let video = MediaAsset {
            id: video_id,
            name: "Demo Background Video".to_string(),
            path: PathBuf::from("<procedural:demo_bg>"),
            kind: MediaKind::ProceduralDemo,
            duration: 8.0,
            width: 1280,
            height: 720,
            fps: 30.0,
            has_audio: false,
            procedural_tag: Some("demo_bg".to_string()),
        };

        let sticker_frame = Arc::new(generate_sticker_star(256, 256));
        self.images.insert(sticker_id, sticker_frame);
        let sticker = MediaAsset {
            id: sticker_id,
            name: "Star Sticker (PNG)".to_string(),
            path: PathBuf::from("<procedural:sticker_star>"),
            kind: MediaKind::ProceduralDemo,
            duration: 8.0,
            width: 256,
            height: 256,
            fps: 30.0,
            has_audio: false,
            procedural_tag: Some("sticker_star".to_string()),
        };

        let music_buf = Arc::new(generate_demo_music(8.0, 48_000));
        self.audio.insert(audio_id, music_buf);
        let audio = MediaAsset {
            id: audio_id,
            name: "Demo Synth Track (WAV)".to_string(),
            path: PathBuf::from("<procedural:demo_audio>"),
            kind: MediaKind::ProceduralDemo,
            duration: 8.0,
            width: 0,
            height: 0,
            fps: 0.0,
            has_audio: true,
            procedural_tag: Some("demo_audio".to_string()),
        };

        (video, sticker, audio)
    }

    /// Fetches a full-resolution frame for an image or video asset at `source_time` seconds.
    pub fn get_visual_frame(
        &self,
        asset: &MediaAsset,
        source_time: f64,
        max_w: u32,
        max_h: u32,
    ) -> Option<Arc<RgbaFrame>> {
        self.get_visual_frame_with_proxy(asset, source_time, max_w, max_h, false)
    }

    /// Fetches a frame for an image or video asset, optionally preferring lightweight proxy media for fast preview.
    pub fn get_visual_frame_with_proxy(
        &self,
        asset: &MediaAsset,
        source_time: f64,
        max_w: u32,
        max_h: u32,
        use_proxy: bool,
    ) -> Option<Arc<RgbaFrame>> {
        if use_proxy {
            if let Ok(pv) = self.proxy_videos.lock() {
                if let Some(pre) = pv.get(&asset.id) {
                    if !pre.frames.is_empty() {
                        let idx = ((source_time.max(0.0) * pre.fps).floor() as usize)
                            .min(pre.frames.len() - 1);
                        return Some(pre.frames[idx].clone());
                    }
                }
            }
            if let Ok(pi) = self.proxy_images.lock() {
                if let Some(img) = pi.get(&asset.id) {
                    return Some(img.clone());
                }
            }
        }
        match asset.kind {
            MediaKind::Image => self.images.get(&asset.id).cloned(),
            MediaKind::ProceduralDemo => match asset.procedural_tag.as_deref() {
                Some("demo_bg") => {
                    let w = if use_proxy {
                        max_w.clamp(160, 480)
                    } else {
                        max_w.clamp(160, 1280)
                    };
                    let h = if use_proxy {
                        max_h.clamp(90, 270)
                    } else {
                        max_h.clamp(90, 720)
                    };
                    Some(Arc::new(generate_demo_bg_frame(w, h, source_time)))
                }
                Some("demo_greenscreen") => {
                    let w = if use_proxy {
                        max_w.clamp(160, 480)
                    } else {
                        max_w.clamp(160, 1280)
                    };
                    let h = if use_proxy {
                        max_h.clamp(90, 270)
                    } else {
                        max_h.clamp(90, 720)
                    };
                    Some(Arc::new(generate_greenscreen_demo_frame(w, h, source_time)))
                }
                Some("sticker_star") => self.images.get(&asset.id).cloned(),
                Some("sticker_cursor") => self.images.get(&asset.id).cloned(),
                _ => self.images.get(&asset.id).cloned(),
            },
            MediaKind::Video => {
                if let Some(pre) = self.predecoded_videos.get(&asset.id) {
                    if pre.frames.is_empty() {
                        return None;
                    }
                    let idx = ((source_time.max(0.0) * pre.fps).floor() as usize)
                        .min(pre.frames.len() - 1);
                    return Some(pre.frames[idx].clone());
                }
                // Decode on demand via ffmpeg with LRU cache (native only)
                #[cfg(not(target_arch = "wasm32"))]
                {
                    let fps = asset.fps.max(1.0);
                    let frame_idx = (source_time.max(0.0) * fps).floor() as u64;
                    if let Ok(cache) = self.ffmpeg_frame_cache.lock() {
                        if let Some(hit) = cache.get(&(asset.id, frame_idx)) {
                            return Some(hit);
                        }
                    }
                    let decoded =
                        self.decode_ffmpeg_frame(asset, frame_idx as f64 / fps, max_w, max_h)?;
                    let arc = Arc::new(decoded);
                    if let Ok(mut cache) = self.ffmpeg_frame_cache.lock() {
                        cache.insert((asset.id, frame_idx), arc.clone());
                    }
                    Some(arc)
                }
                #[cfg(target_arch = "wasm32")]
                {
                    let _ = (max_w, max_h);
                    None
                }
            }
            MediaKind::Audio => None,
        }
    }

    /// Fetches a linearly frame-blended video frame when `source_time` lies between adjacent source frames
    /// (for smooth slow-motion and speed ramps).
    pub fn get_visual_frame_blended(
        &self,
        asset: &MediaAsset,
        source_time: f64,
        max_w: u32,
        max_h: u32,
        use_proxy: bool,
    ) -> Option<Arc<RgbaFrame>> {
        if asset.kind != MediaKind::Video {
            return self.get_visual_frame_with_proxy(asset, source_time, max_w, max_h, use_proxy);
        }
        let fps = if use_proxy {
            self.proxy_videos
                .lock()
                .ok()
                .and_then(|m| m.get(&asset.id).map(|p| p.fps))
                .unwrap_or_else(|| {
                    self.predecoded_videos
                        .get(&asset.id)
                        .map(|p| p.fps)
                        .unwrap_or(asset.fps)
                })
        } else {
            self.predecoded_videos
                .get(&asset.id)
                .map(|p| p.fps)
                .unwrap_or(asset.fps)
        }
        .max(1.0);

        let exact = source_time.max(0.0) * fps;
        let f0 = exact.floor();
        let frac = (exact - f0) as f32;
        let t0 = f0 / fps;
        let frame0 = self.get_visual_frame_with_proxy(asset, t0, max_w, max_h, use_proxy)?;
        if frac < 0.02 || frac > 0.98 {
            return Some(frame0);
        }
        let t1 = (f0 + 1.0) / fps;
        let Some(frame1) = self.get_visual_frame_with_proxy(asset, t1, max_w, max_h, use_proxy)
        else {
            return Some(frame0);
        };
        if frame0.width != frame1.width || frame0.height != frame1.height {
            return Some(frame0);
        }
        Some(Arc::new(blend_rgba_frames(&frame0, &frame1, frac)))
    }

    /// Returns the current proxy generation status for `asset_id`.
    pub fn get_proxy_status(&self, asset_id: AssetId) -> ProxyStatus {
        self.proxy_status
            .lock()
            .ok()
            .and_then(|m| m.get(&asset_id).cloned())
            .unwrap_or(ProxyStatus::None)
    }

    /// Generates a lightweight low-resolution proxy (max 480x270) synchronously for an asset.
    pub fn generate_proxy_sync(&self, asset: &MediaAsset) -> Result<ProxyStatus> {
        if asset.kind == MediaKind::Audio {
            return Ok(ProxyStatus::None);
        }
        if let Ok(mut st) = self.proxy_status.lock() {
            st.insert(asset.id, ProxyStatus::Generating);
        }
        let max_pw = 480u32;
        let max_ph = 270u32;

        // Pre-decoded videos: downscale existing frames cleanly
        if let Some(pre) = self.predecoded_videos.get(&asset.id) {
            if !pre.frames.is_empty() {
                let (pw, ph) = fit_dimensions(pre.frames[0].width, pre.frames[0].height, max_pw, max_ph);
                let step = if pre.frames.len() > 240 { 2 } else { 1 };
                let proxy_fps = (pre.fps / step as f64).max(1.0);
                let mut frames = Vec::with_capacity(pre.frames.len() / step + 1);
                for f in pre.frames.iter().step_by(step) {
                    frames.push(Arc::new(downscale_rgba_frame(f, pw, ph)));
                }
                let count = frames.len();
                if let Ok(mut pv) = self.proxy_videos.lock() {
                    pv.insert(
                        asset.id,
                        Arc::new(DecodedVideoFrames {
                            fps: proxy_fps,
                            frames,
                        }),
                    );
                }
                let status = ProxyStatus::Ready {
                    width: pw,
                    height: ph,
                    frames: count,
                };
                if let Ok(mut st) = self.proxy_status.lock() {
                    st.insert(asset.id, status.clone());
                }
                return Ok(status);
            }
        }

        // Static images: downscale once
        if let Some(img) = self.images.get(&asset.id) {
            let (pw, ph) = fit_dimensions(img.width, img.height, max_pw, max_ph);
            let small = Arc::new(downscale_rgba_frame(img, pw, ph));
            if let Ok(mut pi) = self.proxy_images.lock() {
                pi.insert(asset.id, small);
            }
            let status = ProxyStatus::Ready {
                width: pw,
                height: ph,
                frames: 1,
            };
            if let Ok(mut st) = self.proxy_status.lock() {
                st.insert(asset.id, status.clone());
            }
            return Ok(status);
        }

        // Procedural demo videos: pre-render lightweight proxy strip
        if asset.kind == MediaKind::ProceduralDemo {
            let (pw, ph) = fit_dimensions(asset.width.max(320), asset.height.max(180), max_pw, max_ph);
            let proxy_fps = 12.0_f64;
            let num_frames = ((asset.duration.max(0.5) * proxy_fps).ceil() as usize).clamp(1, 180);
            let mut frames = Vec::with_capacity(num_frames);
            for i in 0..num_frames {
                let t = i as f64 / proxy_fps;
                if let Some(f) = self.get_visual_frame_with_proxy(asset, t, pw, ph, false) {
                    frames.push(Arc::new(downscale_rgba_frame(&f, pw, ph)));
                }
            }
            let count = frames.len();
            if let Ok(mut pv) = self.proxy_videos.lock() {
                pv.insert(
                    asset.id,
                    Arc::new(DecodedVideoFrames {
                        fps: proxy_fps,
                        frames,
                    }),
                );
            }
            let status = ProxyStatus::Ready {
                width: pw,
                height: ph,
                frames: count,
            };
            if let Ok(mut st) = self.proxy_status.lock() {
                st.insert(asset.id, status.clone());
            }
            return Ok(status);
        }

        // Native FFmpeg-backed video: extract lightweight proxy stream in a single ffmpeg pass
        #[cfg(not(target_arch = "wasm32"))]
        if asset.kind == MediaKind::Video && asset.path.exists() {
            if let Some(ffmpeg) = &self.ffmpeg_path {
                let (pw, ph) = fit_dimensions(asset.width.max(320), asset.height.max(180), max_pw, max_ph);
                let proxy_fps = asset.fps.clamp(6.0, 15.0);
                let max_frames = 300usize;
                let max_secs = (max_frames as f64 / proxy_fps).min(asset.duration.max(1.0));
                let out = Command::new(ffmpeg)
                    .args(["-v", "error", "-i"])
                    .arg(&asset.path)
                    .args([
                        "-t",
                        &format!("{max_secs:.3}"),
                        "-vf",
                        &format!("fps={proxy_fps:.2},scale={pw}:{ph}"),
                        "-pix_fmt",
                        "rgba",
                        "-f",
                        "rawvideo",
                        "pipe:1",
                    ])
                    .output();
                if let Ok(output) = out {
                    if output.status.success() {
                        let frame_bytes = (pw as usize) * (ph as usize) * 4;
                        let mut frames = Vec::new();
                        if frame_bytes > 0 {
                            for chunk in output.stdout.chunks_exact(frame_bytes).take(max_frames) {
                                frames.push(Arc::new(RgbaFrame {
                                    width: pw,
                                    height: ph,
                                    data: chunk.to_vec(),
                                }));
                            }
                        }
                        if !frames.is_empty() {
                            let count = frames.len();
                            if let Ok(mut pv) = self.proxy_videos.lock() {
                                pv.insert(
                                    asset.id,
                                    Arc::new(DecodedVideoFrames {
                                        fps: proxy_fps,
                                        frames,
                                    }),
                                );
                            }
                            let status = ProxyStatus::Ready {
                                width: pw,
                                height: ph,
                                frames: count,
                            };
                            if let Ok(mut st) = self.proxy_status.lock() {
                                st.insert(asset.id, status.clone());
                            }
                            return Ok(status);
                        }
                    }
                }
            }
        }

        let err_msg = format!("Proxy generation unavailable for '{}'", asset.name);
        if let Ok(mut st) = self.proxy_status.lock() {
            st.insert(asset.id, ProxyStatus::Failed(err_msg.clone()));
        }
        Err(anyhow!(err_msg))
    }

    /// Launches proxy generation asynchronously on a background thread (native) or inline (WASM).
    pub fn start_proxy_generation_async(&self, asset: MediaAsset) {
        if matches!(
            self.get_proxy_status(asset.id),
            ProxyStatus::Generating | ProxyStatus::Ready { .. }
        ) {
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            let cache_clone = self.clone();
            std::thread::spawn(move || {
                let _ = cache_clone.generate_proxy_sync(&asset);
            });
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = self.generate_proxy_sync(&asset);
        }
    }

    /// Clears generated proxies to reclaim memory.
    pub fn clear_proxies(&self) {
        if let Ok(mut pv) = self.proxy_videos.lock() {
            pv.clear();
        }
        if let Ok(mut pi) = self.proxy_images.lock() {
            pi.clear();
        }
        if let Ok(mut st) = self.proxy_status.lock() {
            st.clear();
        }
    }

    /// Returns a cached filmstrip of `count` miniature thumbnails (`thumb_w x thumb_h`) evenly sampled across `asset`.
    pub fn get_thumbnail_strip(
        &self,
        asset: &MediaAsset,
        count: usize,
        thumb_w: u32,
        thumb_h: u32,
    ) -> Vec<Arc<RgbaFrame>> {
        let count = count.clamp(1, 24);
        if asset.kind == MediaKind::Audio {
            return Vec::new();
        }
        if let Ok(guard) = self.thumbnail_strips.lock() {
            if let Some(hit) = guard.get(&(asset.id, count)) {
                return hit.clone();
            }
        }
        let tw = thumb_w.clamp(16, 128);
        let th = thumb_h.clamp(12, 96);
        let mut strip = Vec::with_capacity(count);
        let dur = asset.duration.max(0.1);
        for i in 0..count {
            let t = if count == 1 {
                0.0
            } else {
                (i as f64 / count as f64) * dur
            };
            if let Some(frame) = self.get_visual_frame_with_proxy(asset, t, tw * 2, th * 2, true) {
                strip.push(Arc::new(downscale_rgba_frame(&frame, tw, th)));
            }
        }
        if !strip.is_empty() {
            if let Ok(mut guard) = self.thumbnail_strips.lock() {
                guard.insert((asset.id, count), strip.clone());
            }
        }
        strip
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn decode_ffmpeg_frame(
        &self,
        asset: &MediaAsset,
        time_sec: f64,
        max_w: u32,
        max_h: u32,
    ) -> Option<RgbaFrame> {
        let ffmpeg = self.ffmpeg_path.as_ref()?;
        let (target_w, target_h) = fit_dimensions(asset.width, asset.height, max_w, max_h);
        let scale_arg = format!("scale={}:{}", target_w, target_h);
        let ts = format!("{:.4}", time_sec.max(0.0));
        let output = Command::new(ffmpeg)
            .args(["-v", "error", "-ss", &ts, "-i"])
            .arg(&asset.path)
            .args([
                "-frames:v",
                "1",
                "-vf",
                &scale_arg,
                "-pix_fmt",
                "rgba",
                "-f",
                "rawvideo",
                "pipe:1",
            ])
            .output()
            .ok()?;
        let expected = (target_w as usize) * (target_h as usize) * 4;
        if output.status.success() && output.stdout.len() == expected {
            Some(RgbaFrame {
                width: target_w,
                height: target_h,
                data: output.stdout,
            })
        } else {
            None
        }
    }
}

fn fit_dimensions(src_w: u32, src_h: u32, max_w: u32, max_h: u32) -> (u32, u32) {
    if src_w == 0 || src_h == 0 {
        return (max_w.max(2), max_h.max(2));
    }
    let scale = (max_w as f64 / src_w as f64)
        .min(max_h as f64 / src_h as f64)
        .min(1.0);
    let w = ((src_w as f64 * scale).round() as u32).max(2);
    let h = ((src_h as f64 * scale).round() as u32).max(2);
    (w - (w % 2), h - (h % 2))
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_fraction(s: &str) -> Option<f64> {
    if let Some((a, b)) = s.split_once('/') {
        let num = a.trim().parse::<f64>().ok()?;
        let den = b.trim().parse::<f64>().ok()?;
        if den > 0.0 {
            return Some(num / den);
        }
    }
    s.trim().parse::<f64>().ok()
}

/// Parses stream metadata from `ffmpeg -i` stderr when `ffprobe` is unavailable.
#[cfg(not(target_arch = "wasm32"))]
fn parse_ffmpeg_probe_stderr(stderr: &str) -> Option<(u32, u32, f64, f64, bool, bool)> {
    let mut width = 1280_u32;
    let mut height = 720_u32;
    let mut fps = 30.0_f64;
    let mut duration = 5.0_f64;
    let mut found_video = false;
    let mut has_audio = false;

    for line in stderr.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Duration:") {
            if let Some(ts) = rest.split(',').next() {
                let parts: Vec<&str> = ts.trim().split(':').collect();
                if parts.len() == 3 {
                    if let (Ok(h), Ok(m), Ok(s)) = (
                        parts[0].parse::<f64>(),
                        parts[1].parse::<f64>(),
                        parts[2].parse::<f64>(),
                    ) {
                        duration = (h * 3600.0 + m * 60.0 + s).max(0.1);
                    }
                }
            }
        } else if trimmed.starts_with("Stream #") && trimmed.contains("Video:") && !found_video {
            found_video = true;
            for token in trimmed.split([',', ' ']) {
                let tok = token.trim();
                if let Some((w_s, h_s)) = tok.split_once('x') {
                    if let (Ok(w), Ok(h)) = (w_s.parse::<u32>(), h_s.parse::<u32>()) {
                        if (16..=16384).contains(&w) && (16..=16384).contains(&h) {
                            width = w;
                            height = h;
                            break;
                        }
                    }
                }
            }
            for seg in trimmed.split(',') {
                let seg = seg.trim();
                if let Some(num) = seg.strip_suffix(" fps").or_else(|| seg.strip_suffix(" tbr")) {
                    if let Ok(v) = num.trim().parse::<f64>() {
                        if (1.0..=240.0).contains(&v) {
                            fps = v.clamp(1.0, 120.0);
                            break;
                        }
                    }
                }
            }
        } else if trimmed.starts_with("Stream #") && trimmed.contains("Audio:") {
            has_audio = true;
        }
    }

    if found_video || has_audio {
        Some((width, height, fps, duration, found_video, has_audio))
    } else {
        None
    }
}

pub fn find_executable(name: &str) -> Option<PathBuf> {
    #[cfg(target_arch = "wasm32")]
    {
        let _ = name;
        None
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let exe_name = if cfg!(windows) {
            format!("{name}.exe")
        } else {
            name.to_string()
        };
        if let Ok(path_var) = std::env::var("PATH") {
            for dir in std::env::split_paths(&path_var) {
                let candidate = dir.join(&exe_name);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
        None
    }
}

/// Decodes in-memory WAV, MP3, OGG, FLAC, AAC, M4A via Hound / Symphonia (pure Rust).
pub fn decode_audio_bytes(bytes: Vec<u8>, ext: Option<&str>) -> Result<AudioBuffer> {
    if ext.map(|s| s.eq_ignore_ascii_case("wav")).unwrap_or(false) {
        if let Ok(buf) = decode_wav_hound_reader(Cursor::new(bytes.as_slice())) {
            return Ok(buf);
        }
    }
    let mss = MediaSourceStream::new(Box::new(Cursor::new(bytes)), Default::default());
    decode_audio_from_source(mss, ext)
}

/// Decodes WAV, MP3, OGG, FLAC, AAC, M4A via Symphonia (pure Rust) into interleaved f32 AudioBuffer.
#[cfg(not(target_arch = "wasm32"))]
pub fn decode_audio_file(path: &Path) -> Result<AudioBuffer> {
    // Fast path for PCM WAV via hound if symphonia fails or for direct reliability
    if path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.eq_ignore_ascii_case("wav"))
        .unwrap_or(false)
    {
        if let Ok(buf) = decode_wav_hound(path) {
            return Ok(buf);
        }
    }

    let file = File::open(path).with_context(|| format!("Failed to open {}", path.display()))?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let ext = path.extension().and_then(|s| s.to_str());
    decode_audio_from_source(mss, ext)
        .with_context(|| format!("Unsupported audio format: {}", path.display()))
}

fn decode_audio_from_source(mss: MediaSourceStream, ext: Option<&str>) -> Result<AudioBuffer> {
    let mut hint = Hint::new();
    if let Some(ext) = ext {
        hint.with_extension(ext);
    }

    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .context("Unsupported audio format")?;

    let mut format = probed.format;
    let track = format
        .default_track()
        .ok_or_else(|| anyhow!("No audio track found"))?;
    let track_id = track.id;
    let sample_rate = track.codec_params.sample_rate.unwrap_or(44_100);
    let mut channels = track
        .codec_params
        .channels
        .map(|c| c.count() as u16)
        .unwrap_or(2);

    let mut decoder =
        symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default())?;

    let mut samples = Vec::new();
    let mut sample_buf: Option<SampleBuffer<f32>> = None;

    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                break;
            }
            Err(SymphoniaError::ResetRequired) => {
                decoder.reset();
                continue;
            }
            Err(_) => break,
        };
        if packet.track_id() != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                channels = spec.channels.count() as u16;
                let sbuf = sample_buf
                    .get_or_insert_with(|| SampleBuffer::<f32>::new(decoded.capacity() as u64, spec));
                sbuf.copy_interleaved_ref(decoded);
                samples.extend_from_slice(sbuf.samples());
            }
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(_) => break,
        }
    }

    if samples.is_empty() {
        return Err(anyhow!("Decoded audio file contained zero samples"));
    }
    Ok(AudioBuffer::new(sample_rate, channels, samples))
}

#[cfg(not(target_arch = "wasm32"))]
fn decode_wav_hound(path: &Path) -> Result<AudioBuffer> {
    let reader = BufReader::new(File::open(path)?);
    decode_wav_hound_reader(reader)
}

fn decode_wav_hound_reader<R: Read>(r: R) -> Result<AudioBuffer> {
    let mut reader = hound::WavReader::new(r)?;
    let spec = reader.spec();
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().filter_map(|s| s.ok()).collect(),
        hound::SampleFormat::Int => {
            let max_val = (1_i64 << (spec.bits_per_sample.saturating_sub(1))) as f32;
            reader
                .samples::<i32>()
                .filter_map(|s| s.ok())
                .map(|s| s as f32 / max_val)
                .collect()
        }
    };
    Ok(AudioBuffer::new(spec.sample_rate, spec.channels, samples))
}

/// Pure-Rust RIFF AVI parser for MJPEG video frames (00dc/00db) + optional PCM audio (01wb) from bytes.
pub fn decode_mjpeg_avi_bytes(
    bytes: &[u8],
) -> Result<(Vec<Arc<RgbaFrame>>, f64, u32, u32, Option<AudioBuffer>)> {
    let mut cursor = Cursor::new(bytes);
    decode_mjpeg_avi_reader(&mut cursor, bytes.len() as u64)
}

/// Pure-Rust RIFF AVI parser for MJPEG video frames (00dc/00db) + optional PCM audio (01wb).
#[cfg(not(target_arch = "wasm32"))]
pub fn decode_mjpeg_avi(
    path: &Path,
) -> Result<(Vec<Arc<RgbaFrame>>, f64, u32, u32, Option<AudioBuffer>)> {
    let mut f = File::open(path)?;
    let file_len = f.metadata()?.len();
    decode_mjpeg_avi_reader(&mut f, file_len)
}

fn decode_mjpeg_avi_reader<R: Read + Seek>(
    f: &mut R,
    file_len: u64,
) -> Result<(Vec<Arc<RgbaFrame>>, f64, u32, u32, Option<AudioBuffer>)> {
    let mut header = [0u8; 12];
    f.read_exact(&mut header)?;
    if &header[0..4] != b"RIFF" || &header[8..12] != b"AVI " {
        return Err(anyhow!("Not an AVI file"));
    }

    let mut fps = 30.0_f64;
    let mut width = 0_u32;
    let mut height = 0_u32;
    let mut audio_rate = 48_000_u32;
    let mut audio_channels = 2_u16;
    let mut audio_bits = 16_u16;
    let mut frames = Vec::new();
    let mut pcm_bytes = Vec::new();

    fn parse_chunks<R: Read + Seek>(
        f: &mut R,
        end: u64,
        fps: &mut f64,
        width: &mut u32,
        height: &mut u32,
        audio_rate: &mut u32,
        audio_channels: &mut u16,
        audio_bits: &mut u16,
        frames: &mut Vec<Arc<RgbaFrame>>,
        pcm_bytes: &mut Vec<u8>,
    ) -> Result<()> {
        while f.stream_position()? + 8 <= end {
            let mut ch = [0u8; 8];
            if f.read_exact(&mut ch).is_err() {
                break;
            }
            let fourcc = &ch[0..4];
            let size = u32::from_le_bytes([ch[4], ch[5], ch[6], ch[7]]) as u64;
            let data_start = f.stream_position()?;
            let next_pos = (data_start + size + (size & 1)).min(end);

            if fourcc == b"LIST" && size >= 4 {
                let mut list_type = [0u8; 4];
                f.read_exact(&mut list_type)?;
                parse_chunks(
                    f,
                    (data_start + size).min(end),
                    fps,
                    width,
                    height,
                    audio_rate,
                    audio_channels,
                    audio_bits,
                    frames,
                    pcm_bytes,
                )?;
            } else if fourcc == b"avih" && size >= 40 {
                let mut buf = [0u8; 40];
                f.read_exact(&mut buf)?;
                let usec_per_frame = u32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
                if usec_per_frame > 0 {
                    *fps = 1_000_000.0 / usec_per_frame as f64;
                }
                *width = u32::from_le_bytes([buf[32], buf[33], buf[34], buf[35]]);
                *height = u32::from_le_bytes([buf[36], buf[37], buf[38], buf[39]]);
            } else if fourcc == b"strf" && size == 16 || (fourcc == b"strf" && size == 18) {
                let mut buf = vec![0u8; size as usize];
                f.read_exact(&mut buf)?;
                let fmt_tag = u16::from_le_bytes([buf[0], buf[1]]);
                if fmt_tag == 1 {
                    *audio_channels = u16::from_le_bytes([buf[2], buf[3]]).max(1);
                    *audio_rate = u32::from_le_bytes([buf[4], buf[5], buf[6], buf[7]]).max(8000);
                    *audio_bits = u16::from_le_bytes([buf[14], buf[15]]);
                }
            } else if fourcc == b"00dc" || fourcc == b"00db" {
                if size > 0 {
                    let mut jpeg = vec![0u8; size as usize];
                    f.read_exact(&mut jpeg)?;
                    if let Ok(img) = image::load(Cursor::new(&jpeg), image::ImageFormat::Jpeg) {
                        let rgba = img.to_rgba8();
                        if *width == 0 {
                            *width = rgba.width();
                            *height = rgba.height();
                        }
                        frames.push(Arc::new(RgbaFrame::from_rgba_image(rgba)));
                    }
                }
            } else if fourcc == b"01wb" && size > 0 {
                let mut chunk = vec![0u8; size as usize];
                f.read_exact(&mut chunk)?;
                pcm_bytes.extend_from_slice(&chunk);
            }

            f.seek(SeekFrom::Start(next_pos))?;
        }
        Ok(())
    }

    parse_chunks(
        f,
        file_len,
        &mut fps,
        &mut width,
        &mut height,
        &mut audio_rate,
        &mut audio_channels,
        &mut audio_bits,
        &mut frames,
        &mut pcm_bytes,
    )?;

    let audio_opt = if !pcm_bytes.is_empty() && audio_bits == 16 {
        let mut samples = Vec::with_capacity(pcm_bytes.len() / 2);
        for pair in pcm_bytes.chunks_exact(2) {
            let s = i16::from_le_bytes([pair[0], pair[1]]);
            samples.push(s as f32 / 32768.0);
        }
        Some(AudioBuffer::new(audio_rate, audio_channels, samples))
    } else {
        None
    };

    Ok((frames, fps, width, height, audio_opt))
}

struct Mp4BoxIter<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Mp4BoxIter<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
}

impl<'a> Iterator for Mp4BoxIter<'a> {
    type Item = ([u8; 4], &'a [u8]);

    fn next(&mut self) -> Option<Self::Item> {
        if self.pos + 8 > self.data.len() {
            return None;
        }
        let size32 = u32::from_be_bytes([
            self.data[self.pos],
            self.data[self.pos + 1],
            self.data[self.pos + 2],
            self.data[self.pos + 3],
        ]) as u64;
        let fourcc = [
            self.data[self.pos + 4],
            self.data[self.pos + 5],
            self.data[self.pos + 6],
            self.data[self.pos + 7],
        ];
        let (header_len, total_size) = if size32 == 0 {
            (8usize, (self.data.len() - self.pos) as u64)
        } else if size32 == 1 {
            if self.pos + 16 > self.data.len() {
                return None;
            }
            let size64 = u64::from_be_bytes([
                self.data[self.pos + 8],
                self.data[self.pos + 9],
                self.data[self.pos + 10],
                self.data[self.pos + 11],
                self.data[self.pos + 12],
                self.data[self.pos + 13],
                self.data[self.pos + 14],
                self.data[self.pos + 15],
            ]);
            if size64 < 16 {
                return None;
            }
            (16usize, size64)
        } else if size32 < 8 {
            return None;
        } else {
            (8usize, size32)
        };

        let box_end = (self.pos as u64).saturating_add(total_size);
        if box_end > self.data.len() as u64 {
            return None;
        }
        let end = box_end as usize;
        let payload = &self.data[self.pos + header_len..end];
        self.pos = end;
        Some((fourcc, payload))
    }
}

fn find_mp4_box<'a>(data: &'a [u8], target: &[u8; 4]) -> Option<&'a [u8]> {
    Mp4BoxIter::new(data)
        .find(|(cc, _)| cc == target)
        .map(|(_, payload)| payload)
}

/// Returns true if an ISO BMFF (MP4/MOV/M4V/3GP) byte buffer contains a video track (`hdlr == vide`).
pub fn isomp4_has_video_track(bytes: &[u8]) -> bool {
    let Some(moov) = find_mp4_box(bytes, b"moov") else {
        return false;
    };
    for (cc, trak) in Mp4BoxIter::new(moov) {
        if cc != *b"trak" {
            continue;
        }
        if let Some(mdia) = find_mp4_box(trak, b"mdia") {
            if let Some(hdlr) = find_mp4_box(mdia, b"hdlr") {
                if hdlr.len() >= 12 && &hdlr[8..12] == b"vide" {
                    return true;
                }
            }
        }
    }
    false
}

/// Pure-Rust ISO BMFF (MP4 / MOV / M4V / 3GP) demuxer and decoder for MJPEG, PNG, and uncompressed
/// RGB/RGBA video tracks plus optional Symphonia-decoded audio tracks (AAC/MP3/PCM/ADPCM).
pub fn decode_isomp4_video_bytes(
    bytes: &[u8],
    ext: &str,
) -> Result<(Vec<Arc<RgbaFrame>>, f64, u32, u32, Option<AudioBuffer>)> {
    let moov = find_mp4_box(bytes, b"moov")
        .ok_or_else(|| anyhow!("Not a valid MP4/MOV file (missing 'moov' atom)"))?;

    let mut video_stbl: Option<&[u8]> = None;
    let mut timescale: u32 = 30_000;
    let mut track_duration_ticks: u64 = 0;

    for (cc, trak) in Mp4BoxIter::new(moov) {
        if cc != *b"trak" {
            continue;
        }
        let Some(mdia) = find_mp4_box(trak, b"mdia") else {
            continue;
        };
        let Some(hdlr) = find_mp4_box(mdia, b"hdlr") else {
            continue;
        };
        if hdlr.len() < 12 || &hdlr[8..12] != b"vide" {
            continue;
        }
        if let Some(mdhd) = find_mp4_box(mdia, b"mdhd") {
            if mdhd.len() >= 20 && mdhd[0] == 0 {
                timescale = u32::from_be_bytes([mdhd[12], mdhd[13], mdhd[14], mdhd[15]]).max(1);
                track_duration_ticks =
                    u32::from_be_bytes([mdhd[16], mdhd[17], mdhd[18], mdhd[19]]) as u64;
            } else if mdhd.len() >= 32 && mdhd[0] == 1 {
                timescale = u32::from_be_bytes([mdhd[20], mdhd[21], mdhd[22], mdhd[23]]).max(1);
                track_duration_ticks = u64::from_be_bytes([
                    mdhd[24], mdhd[25], mdhd[26], mdhd[27], mdhd[28], mdhd[29], mdhd[30], mdhd[31],
                ]);
            }
        }
        if let Some(minf) = find_mp4_box(mdia, b"minf") {
            if let Some(stbl) = find_mp4_box(minf, b"stbl") {
                video_stbl = Some(stbl);
                break;
            }
        }
    }

    let stbl = video_stbl.ok_or_else(|| anyhow!("MP4/MOV contains no video track"))?;

    // Parse stsd for codec fourcc & frame dimensions
    let mut codec_fourcc = *b"????";
    let mut width = 0_u32;
    let mut height = 0_u32;
    if let Some(stsd) = find_mp4_box(stbl, b"stsd") {
        if stsd.len() >= 16 {
            let entry_data = &stsd[8..];
            if entry_data.len() >= 8 {
                codec_fourcc.copy_from_slice(&entry_data[4..8]);
                if entry_data.len() >= 36 {
                    width = u16::from_be_bytes([entry_data[32], entry_data[33]]) as u32;
                    height = u16::from_be_bytes([entry_data[34], entry_data[35]]) as u32;
                }
            }
        }
    }

    // Parse stsz (sample sizes)
    let stsz = find_mp4_box(stbl, b"stsz")
        .ok_or_else(|| anyhow!("MP4/MOV video track missing 'stsz' sample size table"))?;
    if stsz.len() < 12 {
        return Err(anyhow!("Truncated 'stsz' box in MP4/MOV"));
    }
    let default_sample_size = u32::from_be_bytes([stsz[4], stsz[5], stsz[6], stsz[7]]);
    let sample_count = u32::from_be_bytes([stsz[8], stsz[9], stsz[10], stsz[11]]) as usize;
    if sample_count == 0 {
        return Err(anyhow!("MP4/MOV video track has 0 samples"));
    }
    let mut sample_sizes = Vec::with_capacity(sample_count);
    if default_sample_size > 0 {
        sample_sizes.resize(sample_count, default_sample_size as usize);
    } else {
        if stsz.len() < 12 + sample_count * 4 {
            return Err(anyhow!("Truncated 'stsz' sample size entries"));
        }
        for i in 0..sample_count {
            let off = 12 + i * 4;
            let sz =
                u32::from_be_bytes([stsz[off], stsz[off + 1], stsz[off + 2], stsz[off + 3]])
                    as usize;
            sample_sizes.push(sz);
        }
    }

    // Parse stco or co64 (chunk offsets)
    let mut chunk_offsets: Vec<u64> = Vec::new();
    if let Some(stco) = find_mp4_box(stbl, b"stco") {
        if stco.len() >= 8 {
            let count = u32::from_be_bytes([stco[4], stco[5], stco[6], stco[7]]) as usize;
            let max_entries = ((stco.len() - 8) / 4).min(count);
            for i in 0..max_entries {
                let off = 8 + i * 4;
                chunk_offsets.push(u32::from_be_bytes([
                    stco[off],
                    stco[off + 1],
                    stco[off + 2],
                    stco[off + 3],
                ]) as u64);
            }
        }
    } else if let Some(co64) = find_mp4_box(stbl, b"co64") {
        if co64.len() >= 8 {
            let count = u32::from_be_bytes([co64[4], co64[5], co64[6], co64[7]]) as usize;
            let max_entries = ((co64.len() - 8) / 8).min(count);
            for i in 0..max_entries {
                let off = 8 + i * 8;
                chunk_offsets.push(u64::from_be_bytes([
                    co64[off],
                    co64[off + 1],
                    co64[off + 2],
                    co64[off + 3],
                    co64[off + 4],
                    co64[off + 5],
                    co64[off + 6],
                    co64[off + 7],
                ]));
            }
        }
    }
    if chunk_offsets.is_empty() {
        return Err(anyhow!("MP4/MOV video track missing chunk offsets ('stco'/'co64')"));
    }

    // Parse stsc (sample-to-chunk runs)
    let mut stsc_entries: Vec<(usize, usize)> = Vec::new();
    if let Some(stsc) = find_mp4_box(stbl, b"stsc") {
        if stsc.len() >= 8 {
            let count = u32::from_be_bytes([stsc[4], stsc[5], stsc[6], stsc[7]]) as usize;
            let max_entries = ((stsc.len() - 8) / 12).min(count);
            for i in 0..max_entries {
                let off = 8 + i * 12;
                let first_chunk =
                    u32::from_be_bytes([stsc[off], stsc[off + 1], stsc[off + 2], stsc[off + 3]])
                        .max(1) as usize;
                let spc = u32::from_be_bytes([
                    stsc[off + 4],
                    stsc[off + 5],
                    stsc[off + 6],
                    stsc[off + 7],
                ]) as usize;
                stsc_entries.push((first_chunk, spc));
            }
        }
    }
    if stsc_entries.is_empty() {
        stsc_entries.push((1, 1));
    }

    // Compute FPS from stts (or mdhd duration fallback)
    let mut fps = 30.0_f64;
    if let Some(stts) = find_mp4_box(stbl, b"stts") {
        if stts.len() >= 8 {
            let count = u32::from_be_bytes([stts[4], stts[5], stts[6], stts[7]]) as usize;
            let max_entries = ((stts.len() - 8) / 8).min(count);
            let mut total_samples: u64 = 0;
            let mut total_ticks: u64 = 0;
            for i in 0..max_entries {
                let off = 8 + i * 8;
                let sc = u32::from_be_bytes([stts[off], stts[off + 1], stts[off + 2], stts[off + 3]])
                    as u64;
                let sd = u32::from_be_bytes([
                    stts[off + 4],
                    stts[off + 5],
                    stts[off + 6],
                    stts[off + 7],
                ]) as u64;
                total_samples = total_samples.saturating_add(sc);
                total_ticks = total_ticks.saturating_add(sc.saturating_mul(sd));
            }
            if total_samples > 0 && total_ticks > 0 {
                fps = (timescale as f64 * total_samples as f64 / total_ticks as f64).clamp(1.0, 120.0);
            }
        }
    } else if track_duration_ticks > 0 {
        let dur_sec = track_duration_ticks as f64 / timescale as f64;
        if dur_sec > 0.01 {
            fps = (sample_count as f64 / dur_sec).clamp(1.0, 120.0);
        }
    }

    // Assemble exact (offset, size) pairs for every sample
    let mut sample_spans: Vec<(usize, usize)> = Vec::with_capacity(sample_count);
    let mut sample_idx = 0usize;
    for (run_idx, &(first_chunk, spc)) in stsc_entries.iter().enumerate() {
        let next_first_chunk = stsc_entries
            .get(run_idx + 1)
            .map(|e| e.0)
            .unwrap_or(chunk_offsets.len() + 1);
        for chunk_1based in first_chunk..next_first_chunk {
            if chunk_1based > chunk_offsets.len() || sample_idx >= sample_count {
                break;
            }
            let mut offset = chunk_offsets[chunk_1based - 1] as usize;
            for _ in 0..spc {
                if sample_idx >= sample_count {
                    break;
                }
                let sz = sample_sizes[sample_idx];
                if offset + sz <= bytes.len() {
                    sample_spans.push((offset, sz));
                }
                offset = offset.saturating_add(sz);
                sample_idx += 1;
            }
        }
    }

    if sample_spans.is_empty() {
        return Err(anyhow!("MP4/MOV contained no readable video sample payloads"));
    }

    // Decode frames (supports MJPEG/Photo-JPEG, PNG-in-MOV/MP4, and uncompressed raw RGB/RGBA)
    let mut frames = Vec::with_capacity(sample_spans.len());
    for (off, sz) in sample_spans {
        let payload = &bytes[off..off + sz];
        if payload.len() >= 2 && payload[0] == 0xFF && payload[1] == 0xD8 {
            if let Ok(img) = image::load_from_memory_with_format(payload, image::ImageFormat::Jpeg) {
                let rgba = img.to_rgba8();
                if width == 0 || height == 0 {
                    width = rgba.width();
                    height = rgba.height();
                }
                frames.push(Arc::new(RgbaFrame::from_rgba_image(rgba)));
            }
        } else if payload.len() >= 8 && &payload[0..8] == b"\x89PNG\r\n\x1a\n" {
            if let Ok(img) = image::load_from_memory_with_format(payload, image::ImageFormat::Png) {
                let rgba = img.to_rgba8();
                if width == 0 || height == 0 {
                    width = rgba.width();
                    height = rgba.height();
                }
                frames.push(Arc::new(RgbaFrame::from_rgba_image(rgba)));
            }
        } else if &codec_fourcc == b"raw " && width > 0 && height > 0 {
            let px_count = (width as usize).saturating_mul(height as usize);
            if payload.len() == px_count * 3 {
                let mut rgba = Vec::with_capacity(px_count * 4);
                for rgb in payload.chunks_exact(3) {
                    rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
                }
                frames.push(Arc::new(RgbaFrame {
                    width,
                    height,
                    data: rgba,
                }));
            } else if payload.len() == px_count * 4 {
                frames.push(Arc::new(RgbaFrame {
                    width,
                    height,
                    data: payload.to_vec(),
                }));
            }
        }
    }

    if frames.is_empty() {
        let codec_name: String = codec_fourcc
            .iter()
            .map(|&b| if b.is_ascii_graphic() { b as char } else { '?' })
            .collect();
        return Err(anyhow!(
            "MP4/MOV video uses codec '{codec_name}' ({width}x{height}), which requires FFmpeg on desktop or browser video decoding in WebAssembly."
        ));
    }

    // Attempt pure-Rust audio extraction from the same MP4/MOV via Symphonia
    let audio_opt = decode_audio_bytes(bytes.to_vec(), Some(ext)).ok();

    Ok((frames, fps, width, height, audio_opt))
}

/// Pure-Rust YUV4MPEG2 (`.y4m`) video decoder supporting 4:2:0, 4:2:2, 4:4:4, and monochrome frames.
pub fn decode_y4m_bytes(bytes: &[u8]) -> Result<(Vec<Arc<RgbaFrame>>, f64, u32, u32)> {
    let header_end = bytes
        .iter()
        .position(|&b| b == b'\n')
        .ok_or_else(|| anyhow!("Invalid Y4M file (missing header newline)"))?;
    let header = std::str::from_utf8(&bytes[..header_end])
        .context("Invalid UTF-8 in Y4M header")?
        .trim_end_matches('\r');
    if !header.starts_with("YUV4MPEG2") {
        return Err(anyhow!("Not a YUV4MPEG2 (.y4m) file"));
    }

    let mut width = 0_u32;
    let mut height = 0_u32;
    let mut fps = 30.0_f64;
    let mut chroma = "420";

    for token in header.split_ascii_whitespace().skip(1) {
        if let Some(w_s) = token.strip_prefix('W') {
            width = w_s.parse::<u32>().unwrap_or(0);
        } else if let Some(h_s) = token.strip_prefix('H') {
            height = h_s.parse::<u32>().unwrap_or(0);
        } else if let Some(f_s) = token.strip_prefix('F') {
            if let Some((num_s, den_s)) = f_s.split_once(':') {
                if let (Ok(n), Ok(d)) = (num_s.parse::<f64>(), den_s.parse::<f64>()) {
                    if d > 0.0 && n > 0.0 {
                        fps = (n / d).clamp(1.0, 120.0);
                    }
                }
            }
        } else if let Some(c_s) = token.strip_prefix('C') {
            chroma = c_s;
        }
    }

    if width == 0 || height == 0 {
        return Err(anyhow!("Y4M header missing valid width/height"));
    }

    let w = width as usize;
    let h = height as usize;
    let (cw, ch, has_chroma) = if chroma.starts_with("444") {
        (w, h, true)
    } else if chroma.starts_with("422") {
        ((w + 1) / 2, h, true)
    } else if chroma.starts_with("mono") {
        (0, 0, false)
    } else {
        // 420, 420jpeg, 420mpeg2, 420paldv
        ((w + 1) / 2, (h + 1) / 2, true)
    };

    let y_len = w * h;
    let c_len = cw * ch;
    let frame_payload_len = y_len + if has_chroma { c_len * 2 } else { 0 };

    let mut frames = Vec::new();
    let mut pos = header_end + 1;
    while pos < bytes.len() {
        let Some(rel_nl) = bytes[pos..].iter().position(|&b| b == b'\n') else {
            break;
        };
        let frame_hdr = std::str::from_utf8(&bytes[pos..pos + rel_nl])
            .unwrap_or("")
            .trim_end_matches('\r');
        pos += rel_nl + 1;
        if !frame_hdr.starts_with("FRAME") {
            break;
        }
        if pos + frame_payload_len > bytes.len() {
            break;
        }

        let y_plane = &bytes[pos..pos + y_len];
        let mut rgba = vec![255u8; y_len * 4];
        if !has_chroma {
            for i in 0..y_len {
                let v = y_plane[i];
                rgba[i * 4] = v;
                rgba[i * 4 + 1] = v;
                rgba[i * 4 + 2] = v;
            }
        } else {
            let cb_plane = &bytes[pos + y_len..pos + y_len + c_len];
            let cr_plane = &bytes[pos + y_len + c_len..pos + y_len + c_len * 2];
            let full_range = chroma.contains("jpeg");
            for py in 0..h {
                let cy = (py * ch) / h;
                for px in 0..w {
                    let cx = (px * cw) / w;
                    let y_raw = y_plane[py * w + px] as f32;
                    let cb = cb_plane[cy * cw + cx] as f32 - 128.0;
                    let cr = cr_plane[cy * cw + cx] as f32 - 128.0;
                    let (r, g, b) = if full_range {
                        (
                            y_raw + 1.402 * cr,
                            y_raw - 0.344136 * cb - 0.714136 * cr,
                            y_raw + 1.772 * cb,
                        )
                    } else {
                        let y_scaled = (y_raw - 16.0) * 1.164383;
                        (
                            y_scaled + 1.596027 * cr,
                            y_scaled - 0.391762 * cb - 0.812968 * cr,
                            y_scaled + 2.017232 * cb,
                        )
                    };
                    let idx = (py * w + px) * 4;
                    rgba[idx] = r.round().clamp(0.0, 255.0) as u8;
                    rgba[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
                    rgba[idx + 2] = b.round().clamp(0.0, 255.0) as u8;
                }
            }
        }

        frames.push(Arc::new(RgbaFrame {
            width,
            height,
            data: rgba,
        }));
        pos += frame_payload_len;
    }

    if frames.is_empty() {
        return Err(anyhow!("Y4M file contained no valid frames"));
    }
    Ok((frames, fps, width, height))
}

/// Pure-Rust decoder for raw concatenated MJPEG streams (`.mjpg` / `.mjpeg`).
pub fn decode_raw_mjpeg_bytes(
    bytes: &[u8],
    default_fps: f64,
) -> Result<(Vec<Arc<RgbaFrame>>, f64, u32, u32)> {
    let mut frames = Vec::new();
    let mut width = 0_u32;
    let mut height = 0_u32;
    let mut i = 0usize;

    while i + 3 < bytes.len() {
        // Find SOI (FF D8)
        if !(bytes[i] == 0xFF && bytes[i + 1] == 0xD8) {
            i += 1;
            continue;
        }
        let start = i;
        let mut p = i + 2;
        let mut end = None;

        // Walk JPEG markers so we don't stop at FF D9 inside metadata segments
        while p + 1 < bytes.len() {
            if bytes[p] != 0xFF {
                p += 1;
                continue;
            }
            while p < bytes.len() && bytes[p] == 0xFF {
                p += 1;
            }
            if p >= bytes.len() {
                break;
            }
            let marker = bytes[p];
            p += 1;
            if marker == 0xD9 {
                end = Some(p);
                break;
            } else if marker == 0x00 || (0xD0..=0xD8).contains(&marker) || marker == 0x01 {
                continue;
            } else if marker == 0xDA {
                // Start of Scan: skip SOS header then scan entropy data until FF D9
                if p + 2 <= bytes.len() {
                    let seg_len = u16::from_be_bytes([bytes[p], bytes[p + 1]]) as usize;
                    p = (p + seg_len).min(bytes.len());
                }
                while p + 1 < bytes.len() {
                    if bytes[p] == 0xFF && bytes[p + 1] == 0xD9 {
                        end = Some(p + 2);
                        break;
                    }
                    p += 1;
                }
                break;
            } else if p + 2 <= bytes.len() {
                let seg_len = u16::from_be_bytes([bytes[p], bytes[p + 1]]) as usize;
                if seg_len < 2 {
                    break;
                }
                p = (p + seg_len).min(bytes.len());
            } else {
                break;
            }
        }

        let Some(frame_end) = end else {
            break;
        };
        if let Ok(img) =
            image::load_from_memory_with_format(&bytes[start..frame_end], image::ImageFormat::Jpeg)
        {
            let rgba = img.to_rgba8();
            if width == 0 || height == 0 {
                width = rgba.width();
                height = rgba.height();
            }
            frames.push(Arc::new(RgbaFrame::from_rgba_image(rgba)));
        }
        i = frame_end;
    }

    if frames.is_empty() {
        return Err(anyhow!("No valid JPEG frames found in MJPEG stream"));
    }
    Ok((frames, default_fps.clamp(1.0, 120.0), width, height))
}

/// Generates an animated procedural demo background frame at `t` seconds.
pub fn generate_demo_bg_frame(width: u32, height: u32, t: f64) -> RgbaFrame {
    let mut data = vec![0u8; (width as usize) * (height as usize) * 4];
    let w = width.max(1) as f32;
    let h = height.max(1) as f32;
    let tf = t as f32;

    let orb1_x = 0.25 + 0.18 * (tf * 0.7).sin();
    let orb1_y = 0.35 + 0.14 * (tf * 0.9).cos();
    let orb2_x = 0.75 + 0.16 * (tf * 0.6 + 1.4).cos();
    let orb2_y = 0.65 + 0.14 * (tf * 0.8 + 0.7).sin();

    for y in 0..height {
        let v = y as f32 / h;
        for x in 0..width {
            let u = x as f32 / w;
            // Deep twilight gradient
            let mut r = 18.0 + 26.0 * (1.0 - v) + 22.0 * u;
            let mut g = 24.0 + 30.0 * (1.0 - v) + 14.0 * (tf * 0.5 + u * 2.0).sin().abs();
            let mut b = 52.0 + 60.0 * (1.0 - v) + 35.0 * (1.0 - u);

            // Soft glowing orbs
            let d1 = ((u - orb1_x).powi(2) + (v - orb1_y).powi(2)).sqrt();
            let glow1 = (1.0 - (d1 / 0.38)).max(0.0).powi(2);
            r += glow1 * 120.0;
            g += glow1 * 55.0;
            b += glow1 * 180.0;

            let d2 = ((u - orb2_x).powi(2) + (v - orb2_y).powi(2)).sqrt();
            let glow2 = (1.0 - (d2 / 0.35)).max(0.0).powi(2);
            r += glow2 * 30.0;
            g += glow2 * 145.0;
            b += glow2 * 175.0;

            // Subtle perspective grid lines
            let gx = ((u * 12.0 + tf * 0.25).fract() - 0.5).abs();
            let gy = ((v * 7.0).fract() - 0.5).abs();
            if gx < 0.015 || gy < 0.015 {
                r += 16.0;
                g += 22.0;
                b += 34.0;
            }

            let idx = ((y * width + x) as usize) * 4;
            data[idx] = r.clamp(0.0, 255.0) as u8;
            data[idx + 1] = g.clamp(0.0, 255.0) as u8;
            data[idx + 2] = b.clamp(0.0, 255.0) as u8;
            data[idx + 3] = 255;
        }
    }

    RgbaFrame {
        width,
        height,
        data,
    }
}

/// Generates an animated green-screen demo video frame at `t` seconds (realistic uneven studio green
/// backdrop with an animated foreground presenter/emblem subject) for testing the chromakey filter.
pub fn generate_greenscreen_demo_frame(width: u32, height: u32, t: f64) -> RgbaFrame {
    let mut data = vec![0u8; (width as usize) * (height as usize) * 4];
    let w = width.max(1) as f32;
    let h = height.max(1) as f32;
    let aspect = w / h;
    let tf = t as f32;

    // Gentle bobbing foreground emblem + orbiting accent ring
    let subj_x = 0.5 + 0.06 * (tf * 1.4).sin();
    let subj_y = 0.52 + 0.03 * (tf * 2.2).cos();
    let orb_angle = tf * 2.0;
    let orb_x = subj_x + (0.24 * orb_angle.cos()) / aspect;
    let orb_y = subj_y + 0.24 * orb_angle.sin();

    for y in 0..height {
        let v = (y as f32 + 0.5) / h;
        for x in 0..width {
            let u = (x as f32 + 0.5) / w;
            let idx = ((y * width + x) as usize) * 4;

            // Realistic slightly shaded studio green screen backdrop
            let vig = ((u - 0.5).powi(2) + (v - 0.5).powi(2)).sqrt();
            let shade = (1.0 - vig * 0.28).clamp(0.75, 1.05);
            let bg_r = (8.0 * shade).clamp(0.0, 255.0);
            let bg_g = (196.0 * shade).clamp(0.0, 255.0);
            let bg_b = (52.0 * shade).clamp(0.0, 255.0);

            // Aspect-corrected distances to foreground elements
            let dx = (u - subj_x) * aspect;
            let dy = v - subj_y;

            // Stylized presenter silhouette (head + shoulders) with crisp coral/navy colors
            let head_d = ((dx).powi(2) + (dy + 0.14).powi(2)).sqrt();
            let head_r = 0.115;

            let body_dx = dx / 0.22;
            let body_dy = (dy - 0.22) / 0.26;
            let body_d = (body_dx * body_dx + body_dy * body_dy).sqrt();

            // Orbiting golden sphere
            let odx = (u - orb_x) * aspect;
            let ody = v - orb_y;
            let orb_d = (odx * odx + ody * ody).sqrt();
            let orb_r = 0.055;

            let mut r = bg_r;
            let mut g = bg_g;
            let mut b = bg_b;

            // Paint shoulders/torso (coral/crimson jacket)
            if body_d < 1.05 && dy > -0.02 {
                let cov = ((1.05 - body_d) / 0.08).clamp(0.0, 1.0);
                let fr = 225.0 - 45.0 * body_d.min(1.0);
                let fg = 68.0 + 20.0 * (1.0 - body_dy.abs()).max(0.0);
                let fb = 82.0 + 30.0 * (dx + 0.2).clamp(0.0, 1.0);
                r = r * (1.0 - cov) + fr * cov;
                g = g * (1.0 - cov) + fg * cov;
                b = b * (1.0 - cov) + fb * cov;
            }

            // Paint head (warm skin tone)
            if head_d < head_r + 0.012 {
                let cov = ((head_r + 0.012 - head_d) / 0.015).clamp(0.0, 1.0);
                let light = (1.0 - ((dx + 0.03).powi(2) + (dy + 0.17).powi(2)).sqrt() * 2.2)
                    .clamp(0.7, 1.08);
                let fr = (238.0 * light).min(255.0);
                let fg = (192.0 * light).min(255.0);
                let fb = (158.0 * light).min(255.0);
                r = r * (1.0 - cov) + fr * cov;
                g = g * (1.0 - cov) + fg * cov;
                b = b * (1.0 - cov) + fb * cov;
            }

            // Paint orbiting golden accent sphere
            if orb_d < orb_r + 0.01 {
                let cov = ((orb_r + 0.01 - orb_d) / 0.012).clamp(0.0, 1.0);
                let fr = 250.0;
                let fg = 195.0;
                let fb = 48.0;
                r = r * (1.0 - cov) + fr * cov;
                g = g * (1.0 - cov) + fg * cov;
                b = b * (1.0 - cov) + fb * cov;
            }

            data[idx] = r.clamp(0.0, 255.0) as u8;
            data[idx + 1] = g.clamp(0.0, 255.0) as u8;
            data[idx + 2] = b.clamp(0.0, 255.0) as u8;
            data[idx + 3] = 255;
        }
    }

    RgbaFrame {
        width,
        height,
        data,
    }
}

/// Generates a crisp RGBA star sticker with transparent background for motion / mouse tracking demos.
pub fn generate_sticker_star(width: u32, height: u32) -> RgbaFrame {
    let mut data = vec![0u8; (width as usize) * (height as usize) * 4];
    let cx = width as f32 * 0.5;
    let cy = height as f32 * 0.5;
    let outer_r = (width.min(height) as f32) * 0.44;
    let inner_r = outer_r * 0.46;

    for y in 0..height {
        for x in 0..width {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let dist = (dx * dx + dy * dy).sqrt();
            let angle = dy.atan2(dx) + std::f32::consts::FRAC_PI_2;
            let sector = std::f32::consts::TAU / 5.0;
            let local = ((angle % sector) + sector) % sector;
            let half = sector * 0.5;
            let frac = (local - half).abs() / half; // 0 at inner, 1 at outer
            let star_r = inner_r + (outer_r - inner_r) * frac;

            let idx = ((y * width + x) as usize) * 4;
            if dist <= star_r + 1.5 {
                let aa = ((star_r + 1.5 - dist) / 3.0).clamp(0.0, 1.0);
                let rim = ((star_r - dist) / (outer_r * 0.14)).clamp(0.0, 1.0);
                let r = (255.0 * (0.95 + 0.05 * rim)) as u8;
                let g = (175.0 + 68.0 * rim) as u8;
                let b = (28.0 + 52.0 * rim) as u8;
                data[idx] = r;
                data[idx + 1] = g;
                data[idx + 2] = b;
                data[idx + 3] = (aa * 255.0) as u8;
            }
        }
    }
    RgbaFrame {
        width,
        height,
        data,
    }
}

/// Generates a circular target/cursor badge sticker.
pub fn generate_sticker_badge(width: u32, height: u32) -> RgbaFrame {
    let mut data = vec![0u8; (width as usize) * (height as usize) * 4];
    let cx = width as f32 * 0.5;
    let cy = height as f32 * 0.5;
    let r_max = (width.min(height) as f32) * 0.45;
    for y in 0..height {
        for x in 0..width {
            let dx = x as f32 - cx;
            let dy = y as f32 - cy;
            let d = (dx * dx + dy * dy).sqrt();
            let idx = ((y * width + x) as usize) * 4;
            if d < r_max {
                let norm = d / r_max;
                let (r, g, b, a) = if norm < 0.35 {
                    (255, 70, 95, 255)
                } else if norm < 0.65 {
                    (250, 250, 255, 240)
                } else {
                    (40, 190, 255, 235)
                };
                let edge_aa = ((r_max - d) / 2.0).clamp(0.0, 1.0);
                data[idx] = r;
                data[idx + 1] = g;
                data[idx + 2] = b;
                data[idx + 3] = (a as f32 * edge_aa) as u8;
            }
        }
    }
    RgbaFrame {
        width,
        height,
        data,
    }
}

/// Synthesizes a pleasant stereo ambient chord progression for the built-in demo project.
pub fn generate_demo_music(duration: f64, sample_rate: u32) -> AudioBuffer {
    let num_frames = (duration * sample_rate as f64) as usize;
    let mut samples = Vec::with_capacity(num_frames * 2);
    // 4 chords over the duration: Cmaj, Am, Fmaj, Gmaj
    let chords: [[f64; 3]; 4] = [
        [261.63, 329.63, 392.00],
        [220.00, 261.63, 329.63],
        [174.61, 220.00, 261.63],
        [196.00, 246.94, 293.66],
    ];

    for i in 0..num_frames {
        let t = i as f64 / sample_rate as f64;
        let chord_idx = ((t / 2.0).floor() as usize) % chords.len();
        let chord = chords[chord_idx];
        let local_t = t % 2.0;
        let env = (local_t / 0.08).min(1.0) * ((2.0 - local_t) / 0.15).min(1.0);
        let beat = (t * 2.0 * std::f64::consts::PI * 2.0).sin().abs().powf(0.4);

        let mut left = 0.0_f64;
        let mut right = 0.0_f64;
        for (k, &freq) in chord.iter().enumerate() {
            let phase = 2.0 * std::f64::consts::PI * freq * t;
            let tone = 0.14 * phase.sin() + 0.05 * (phase * 2.0).sin();
            if k == 0 {
                left += tone;
                right += tone;
            } else if k == 1 {
                left += tone * 1.1;
                right += tone * 0.7;
            } else {
                left += tone * 0.7;
                right += tone * 1.1;
            }
        }
        // Gentle master fade
        let master = (t / 0.25).min(1.0) * ((duration - t) / 0.35).min(1.0);
        let scale = (env * (0.65 + 0.35 * beat) * master) as f32;
        samples.push((left as f32 * scale).clamp(-0.95, 0.95));
        samples.push((right as f32 * scale).clamp(-0.95, 0.95));
    }

    AudioBuffer::new(sample_rate, 2, samples)
}

/// Packages a project and all available non-procedural media assets into a self-contained `.rve.zip` bundle.
pub fn export_project_bundle_bytes(
    project: &crate::model::Project,
    cache: &MediaCache,
) -> Result<Vec<u8>> {
    let mut zip = crate::export::StoreZipWriter::new();
    let mut bundled = project.clone();

    for asset in &mut bundled.assets {
        if asset.kind == MediaKind::ProceduralDemo {
            continue;
        }
        let raw_opt: Option<Vec<u8>> = if let Some(bytes) = cache.raw_asset_bytes.get(&asset.id) {
            Some(bytes.clone())
        } else {
            #[cfg(not(target_arch = "wasm32"))]
            {
                std::fs::read(&asset.path).ok()
            }
            #[cfg(target_arch = "wasm32")]
            {
                None
            }
        };
        if let Some(raw) = raw_opt {
            let fname = asset
                .path
                .file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(&asset.name);
            let safe_fname: String = fname
                .chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let entry_name = format!("media/{}_{}", asset.id, safe_fname);
            zip.add_stored_file(&entry_name, &raw);
            asset.path = PathBuf::from(entry_name);
        }
    }

    let json_bytes = bundled.to_json_bytes()?;
    zip.add_stored_file("project.rve.json", &json_bytes);
    Ok(zip.finish())
}

/// Unpacks a `.rve.zip` project bundle into a `(Project, MediaCache)` ready to edit on desktop or WASM.
pub fn import_project_bundle_bytes(bytes: &[u8]) -> Result<(crate::model::Project, MediaCache)> {
    let entries = crate::export::read_store_zip(bytes)?;
    let mut map: HashMap<String, Vec<u8>> = HashMap::new();
    for (name, data) in entries {
        map.insert(name, data);
    }
    let proj_bytes = map
        .get("project.rve.json")
        .ok_or_else(|| anyhow!("Bundle is missing project.rve.json"))?;
    let mut project = crate::model::Project::from_json_bytes(proj_bytes)?;
    let mut cache = MediaCache::new();

    for asset in &mut project.assets {
        if asset.kind == MediaKind::ProceduralDemo {
            let _ = cache.load_asset_into_cache(asset);
            continue;
        }
        let key = asset.path.to_string_lossy().replace('\\', "/");
        if let Some(raw) = map.remove(&key) {
            let display_name = asset.name.clone();
            let _ = cache.relink_asset_bytes(asset, display_name, raw);
        } else {
            let _ = cache.load_asset_into_cache(asset);
        }
    }

    Ok((project, cache))
}

/// Fast bilinear downscale helper for proxy media and timeline filmstrip thumbnails.
pub fn downscale_rgba_frame(src: &RgbaFrame, dst_w: u32, dst_h: u32) -> RgbaFrame {
    let dst_w = dst_w.max(2);
    let dst_h = dst_h.max(2);
    if src.width == dst_w && src.height == dst_h {
        return src.clone();
    }
    let sw = src.width.max(1) as usize;
    let sh = src.height.max(1) as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    let mut data = vec![0u8; dw * dh * 4];
    let sx_step = sw as f32 / dw as f32;
    let sy_step = sh as f32 / dh as f32;

    for y in 0..dh {
        let sy = ((y as f32 + 0.5) * sy_step - 0.5).clamp(0.0, (sh - 1) as f32);
        let y0 = sy.floor() as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let fy = sy - y0 as f32;
        let row0 = y0 * sw * 4;
        let row1 = y1 * sw * 4;
        let drow = y * dw * 4;
        for x in 0..dw {
            let sx = ((x as f32 + 0.5) * sx_step - 0.5).clamp(0.0, (sw - 1) as f32);
            let x0 = sx.floor() as usize;
            let x1 = (x0 + 1).min(sw - 1);
            let fx = sx - x0 as f32;
            let i00 = row0 + x0 * 4;
            let i10 = row0 + x1 * 4;
            let i01 = row1 + x0 * 4;
            let i11 = row1 + x1 * 4;
            let di = drow + x * 4;
            let w00 = (1.0 - fx) * (1.0 - fy);
            let w10 = fx * (1.0 - fy);
            let w01 = (1.0 - fx) * fy;
            let w11 = fx * fy;
            for c in 0..4 {
                let v = src.data[i00 + c] as f32 * w00
                    + src.data[i10 + c] as f32 * w10
                    + src.data[i01 + c] as f32 * w01
                    + src.data[i11 + c] as f32 * w11;
                data[di + c] = v.round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    RgbaFrame {
        width: dst_w,
        height: dst_h,
        data,
    }
}

/// Linearly blends two same-sized RGBA frames (`t = 0.0` => `a`, `t = 1.0` => `b`).
pub fn blend_rgba_frames(a: &RgbaFrame, b: &RgbaFrame, t: f32) -> RgbaFrame {
    let t = t.clamp(0.0, 1.0);
    if a.width != b.width || a.height != b.height || t <= 1e-4 {
        return a.clone();
    }
    if t >= 0.999 {
        return b.clone();
    }
    let inv = 1.0 - t;
    let mut data = vec![0u8; a.data.len()];
    for ((out, &pa), &pb) in data.iter_mut().zip(a.data.iter()).zip(b.data.iter()) {
        *out = (pa as f32 * inv + pb as f32 * t).round().clamp(0.0, 255.0) as u8;
    }
    RgbaFrame {
        width: a.width,
        height: a.height,
        data,
    }
}

/// Analyzes a video asset using frame-to-frame 16-bin RGB histogram + mean-luma difference scoring
/// to detect editorial scene cuts automatically. Returns cut timestamps relative to `start_t`.
pub fn detect_scene_cuts(
    asset: &MediaAsset,
    cache: &MediaCache,
    start_t: f64,
    duration: f64,
    sensitivity: f32,
) -> Vec<f64> {
    let dur = duration.max(0.0);
    if asset.kind == MediaKind::Audio || dur < 0.4 {
        return Vec::new();
    }
    let sample_fps = 4.0_f64;
    let total_steps = ((dur * sample_fps).ceil() as usize).clamp(2, 600);
    let mut scores: Vec<(f64, f32)> = Vec::with_capacity(total_steps);
    let mut prev_hist: Option<[f32; 48]> = None;

    for i in 0..total_steps {
        let local_t = (i as f64 / sample_fps).min(dur);
        let src_t = (start_t + local_t).max(0.0);
        let Some(frame) = cache.get_visual_frame_with_proxy(asset, src_t, 96, 54, true) else {
            continue;
        };
        let mut hist = [0.0_f32; 48];
        let mut count = 0.0_f32;
        let stride = (frame.data.len() / 4 / 1200).max(1);
        for px in frame.data.chunks_exact(4).step_by(stride) {
            hist[(px[0] >> 4) as usize] += 1.0;
            hist[16 + (px[1] >> 4) as usize] += 1.0;
            hist[32 + (px[2] >> 4) as usize] += 1.0;
            count += 1.0;
        }
        if count > 0.0 {
            let inv = 1.0 / (count * 3.0);
            for h in &mut hist {
                *h *= inv;
            }
        }
        if let Some(prev) = prev_hist {
            // L1 histogram difference in [0.0, 2.0]
            let diff: f32 = hist
                .iter()
                .zip(prev.iter())
                .map(|(a, b)| (a - b).abs())
                .sum();
            scores.push((local_t, diff));
        }
        prev_hist = Some(hist);
    }

    if scores.is_empty() {
        return Vec::new();
    }
    let mean: f32 = scores.iter().map(|(_, s)| *s).sum::<f32>() / scores.len() as f32;
    // Higher sensitivity => lower threshold
    let base_thresh = 0.58 - sensitivity.clamp(0.1, 1.0) * 0.36;
    let threshold = base_thresh.max(mean * 2.2);

    let min_gap = 0.55_f64;
    let mut cuts = Vec::new();
    let mut last_cut = -10.0_f64;
    for i in 0..scores.len() {
        let (t, sc) = scores[i];
        let prev_sc = if i > 0 { scores[i - 1].1 } else { 0.0 };
        let next_sc = if i + 1 < scores.len() { scores[i + 1].1 } else { 0.0 };
        if sc >= threshold && sc >= prev_sc && sc >= next_sc && (t - last_cut) >= min_gap {
            cuts.push(t);
            last_cut = t;
        }
    }
    cuts
}
