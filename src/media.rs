use crate::model::{AssetId, MediaAsset, MediaKind};
use anyhow::{anyhow, Context, Result};
use image::AnimationDecoder;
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
use std::sync::Arc;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::Mutex;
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

    pub fn duration(&self) -> f64 {
        let ch = self.channels.max(1) as usize;
        let frames = self.samples.len() / ch;
        frames as f64 / self.sample_rate.max(1) as f64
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

pub struct MediaCache {
    pub images: HashMap<AssetId, Arc<RgbaFrame>>,
    pub audio: HashMap<AssetId, Arc<AudioBuffer>>,
    pub predecoded_videos: HashMap<AssetId, Arc<DecodedVideoFrames>>,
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
        let ext = PathBuf::from(&name)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        match ext.as_str() {
            "png" | "jpg" | "jpeg" | "bmp" | "webp" | "tif" | "tiff" => {
                self.load_image_bytes(id, name, &bytes)
            }
            "gif" => self.load_gif_bytes(id, name, &bytes),
            "wav" | "mp3" | "ogg" | "flac" | "m4a" | "aac" => {
                self.load_audio_bytes(id, name, bytes, &ext)
            }
            "avi" => self.load_mjpeg_avi_bytes(id, name, &bytes),
            "mp4" | "mkv" | "webm" | "mov" | "m4v" | "flv" | "wmv" => Err(anyhow!(
                "Browser/in-memory import does not support {ext} video without FFmpeg. Supported formats: PNG/JPEG/WebP/BMP, animated GIF, MJPEG AVI, and WAV/MP3/OGG/FLAC/AAC/M4A."
            )),
            _ => {
                if let Ok(asset) = self.load_image_bytes(id, name.clone(), &bytes) {
                    return Ok(asset);
                }
                if let Ok(asset) = self.load_mjpeg_avi_bytes(id, name.clone(), &bytes) {
                    return Ok(asset);
                }
                self.load_audio_bytes(id, name, bytes, &ext)
            }
        }
    }

    fn load_image_bytes(&mut self, id: AssetId, name: String, bytes: &[u8]) -> Result<MediaAsset> {
        let img = image::load_from_memory(bytes)
            .with_context(|| format!("Failed to decode image '{name}'"))?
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

    fn load_gif_bytes(&mut self, id: AssetId, name: String, bytes: &[u8]) -> Result<MediaAsset> {
        let decoder = image::codecs::gif::GifDecoder::new(Cursor::new(bytes))?;
        let raw_frames = decoder.into_frames().collect_frames()?;
        if raw_frames.len() <= 1 {
            return self.load_image_bytes(id, name, bytes);
        }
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

    #[cfg(not(target_arch = "wasm32"))]
    pub fn import_file(&mut self, id: AssetId, path: &Path) -> Result<MediaAsset> {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();

        match ext.as_str() {
            "png" | "jpg" | "jpeg" | "bmp" | "webp" | "tif" | "tiff" => {
                self.load_image_asset(id, path)
            }
            "gif" => self.load_gif_asset(id, path),
            "wav" | "mp3" | "ogg" | "flac" | "m4a" | "aac" => self.load_audio_asset(id, path),
            "avi" => {
                if let Ok(asset) = self.load_mjpeg_avi_asset(id, path) {
                    return Ok(asset);
                }
                self.load_ffmpeg_video_asset(id, path)
            }
            "mp4" | "mkv" | "webm" | "mov" | "m4v" | "flv" | "wmv" => {
                self.load_ffmpeg_video_asset(id, path)
            }
            _ => {
                // Try image first, then audio, then ffmpeg video
                if let Ok(asset) = self.load_image_asset(id, path) {
                    return Ok(asset);
                }
                if let Ok(asset) = self.load_audio_asset(id, path) {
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
                if !self.images.contains_key(&asset.id) && asset.path.exists() {
                    let _ = self.load_image_asset(asset.id, &asset.path)?;
                }
                Ok(())
            }
            MediaKind::Audio => {
                #[cfg(not(target_arch = "wasm32"))]
                if !self.audio.contains_key(&asset.id) && asset.path.exists() {
                    let _ = self.load_audio_asset(asset.id, &asset.path)?;
                }
                Ok(())
            }
            MediaKind::Video => {
                #[cfg(not(target_arch = "wasm32"))]
                if asset.path.exists() {
                    let ext = asset
                        .path
                        .extension()
                        .and_then(|s| s.to_str())
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if ext == "gif" && !self.predecoded_videos.contains_key(&asset.id) {
                        let _ = self.load_gif_asset(asset.id, &asset.path)?;
                    } else if ext == "avi" && !self.predecoded_videos.contains_key(&asset.id) {
                        let _ = self.load_mjpeg_avi_asset(asset.id, &asset.path);
                    } else if asset.has_audio && !self.audio.contains_key(&asset.id) {
                        if let Ok(buf) = self.extract_audio_via_ffmpeg(&asset.path) {
                            self.audio.insert(asset.id, Arc::new(buf));
                        }
                    }
                }
                Ok(())
            }
        }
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
    fn load_gif_asset(&mut self, id: AssetId, path: &Path) -> Result<MediaAsset> {
        let file = File::open(path)?;
        let decoder = image::codecs::gif::GifDecoder::new(BufReader::new(file))?;
        let raw_frames = decoder.into_frames().collect_frames()?;
        if raw_frames.len() <= 1 {
            return self.load_image_asset(id, path);
        }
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
        Ok(MediaAsset {
            id,
            name: path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("GIF")
                .to_string(),
            path: path.to_path_buf(),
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
    fn load_audio_asset(&mut self, id: AssetId, path: &Path) -> Result<MediaAsset> {
        let buf = decode_audio_file(path)?;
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
        let ffprobe = self.ffprobe_path.clone().ok_or_else(|| {
            anyhow!(
                "FFmpeg/ffprobe is not installed in PATH. Install FFmpeg to import MP4/MKV/WebM/MOV files, or use built-in MJPEG AVI, animated GIF, PNG/JPEG, and WAV/MP3/OGG/FLAC."
            )
        })?;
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

        if !found_video {
            return self.load_audio_asset(id, path);
        }

        let duration = json["format"]["duration"]
            .as_str()
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(5.0)
            .max(0.1);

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

    /// Fetches a frame for an image or video asset at `source_time` seconds.
    pub fn get_visual_frame(
        &self,
        asset: &MediaAsset,
        source_time: f64,
        max_w: u32,
        max_h: u32,
    ) -> Option<Arc<RgbaFrame>> {
        match asset.kind {
            MediaKind::Image => self.images.get(&asset.id).cloned(),
            MediaKind::ProceduralDemo => match asset.procedural_tag.as_deref() {
                Some("demo_bg") => {
                    let w = max_w.clamp(160, 1280);
                    let h = max_h.clamp(90, 720);
                    Some(Arc::new(generate_demo_bg_frame(w, h, source_time)))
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

#[cfg(not(target_arch = "wasm32"))]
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
