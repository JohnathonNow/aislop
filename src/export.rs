use crate::audio::{analyze_audio_loudness, compute_normalize_gain, f32_to_pcm16, mix_audio_range};
use crate::compositor::{rasterize_text, render_frame, FontRegistry};
use crate::media::{AudioBuffer, MediaCache, RgbaFrame};
use crate::model::{
    AudioChannelLayout, ExportFormat, ExportSettings, Project, RateControlMode, TextAlign,
    TextProperties,
};
#[cfg(not(target_arch = "wasm32"))]
use anyhow::Context;
use anyhow::{anyhow, Result};
use image::codecs::gif::{GifEncoder, Repeat};
use image::codecs::jpeg::JpegEncoder;
use image::{Delay, Frame, RgbaImage};
#[cfg(not(target_arch = "wasm32"))]
use std::fs::{self, File};
#[cfg(not(target_arch = "wasm32"))]
use std::io::BufWriter;
use std::io::{Cursor, Seek, SeekFrom, Write};
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;
use std::path::PathBuf;
#[cfg(not(target_arch = "wasm32"))]
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use web_time::Instant;

#[derive(Debug)]
pub struct ExportProgress {
    pub current_frame: AtomicU64,
    pub total_frames: AtomicU64,
    pub finished: AtomicBool,
    pub cancelled: AtomicBool,
    pub status_message: Mutex<String>,
    pub error: Mutex<Option<String>>,
    pub output_path: PathBuf,
    pub started_at: Instant,
}

impl ExportProgress {
    pub fn new(total_frames: u64, output_path: PathBuf) -> Arc<Self> {
        Arc::new(Self {
            current_frame: AtomicU64::new(0),
            total_frames: AtomicU64::new(total_frames.max(1)),
            finished: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
            status_message: Mutex::new("Starting export...".to_string()),
            error: Mutex::new(None),
            output_path,
            started_at: Instant::now(),
        })
    }

    pub fn fraction(&self) -> f32 {
        let total = self.total_frames.load(Ordering::Relaxed).max(1);
        let cur = self.current_frame.load(Ordering::Relaxed).min(total);
        cur as f32 / total as f32
    }

    pub fn request_cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }

    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Relaxed)
    }

    pub fn set_status(&self, msg: impl Into<String>) {
        if let Ok(mut s) = self.status_message.lock() {
            *s = msg.into();
        }
    }

    pub fn set_error(&self, err: String) {
        if let Ok(mut e) = self.error.lock() {
            *e = Some(err);
        }
    }
}

/// Helper: determines `(range_start, range_end)` for export, honoring `export_work_area_only`.
pub fn export_time_range(project: &Project, settings: &ExportSettings) -> (f64, f64) {
    if settings.export_work_area_only && project.has_work_area() {
        project.effective_work_area()
    } else {
        (0.0, project.total_duration().max(0.5))
    }
}

/// Renders a single export frame with optional burnt-in review timecode and corner watermark.
pub fn render_export_frame(
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    settings: &ExportSettings,
    timeline_time: f64,
    out_w: u32,
    out_h: u32,
) -> RgbaFrame {
    let mut frame = render_frame(project, cache, fonts, timeline_time, out_w, out_h);
    apply_export_overlays(&mut frame, fonts, settings, timeline_time, settings.fps);
    frame
}

fn apply_export_overlays(
    frame: &mut RgbaFrame,
    fonts: &FontRegistry,
    settings: &ExportSettings,
    timeline_time: f64,
    fps: f64,
) {
    let w = frame.width;
    let h = frame.height;
    if settings.burn_timecode {
        let tc = format_smpte_timecode(timeline_time, fps);
        let props = TextProperties {
            text: tc,
            font_size_rel: 0.036,
            color: [255, 255, 255, 240],
            outline_enabled: false,
            bg_enabled: true,
            bg_color: [0, 0, 0, 175],
            bg_padding_rel: 0.010,
            alignment: TextAlign::Center,
            ..TextProperties::default()
        };
        if let Some(overlay) = rasterize_text(&props, fonts, w, h) {
            let ox = (w as i32 - overlay.width as i32) / 2;
            let oy = h as i32 - overlay.height as i32 - (h as f32 * 0.035).round() as i32;
            blit_rgba_over(frame, &overlay, ox, oy);
        }
    }
    let wm = settings.watermark_text.trim();
    if !wm.is_empty() {
        let props = TextProperties {
            text: wm.to_string(),
            font_size_rel: 0.032,
            color: [255, 255, 255, 165],
            outline_enabled: true,
            outline_color: [0, 0, 0, 140],
            outline_width_rel: 0.002,
            bg_enabled: false,
            alignment: TextAlign::Right,
            ..TextProperties::default()
        };
        if let Some(overlay) = rasterize_text(&props, fonts, w, h) {
            let margin_x = (w as f32 * 0.025).round() as i32;
            let margin_y = (h as f32 * 0.025).round() as i32;
            let ox = w as i32 - overlay.width as i32 - margin_x;
            blit_rgba_over(frame, &overlay, ox, margin_y);
        }
    }
}

fn format_smpte_timecode(sec: f64, fps: f64) -> String {
    let sec = sec.max(0.0);
    let fps_i = fps.round().clamp(1.0, 120.0) as u64;
    let total_frames = (sec * fps_i as f64).floor() as u64;
    let ff = total_frames % fps_i;
    let total_secs = total_frames / fps_i;
    let ss = total_secs % 60;
    let mm = (total_secs / 60) % 60;
    let hh = total_secs / 3600;
    format!("{hh:02}:{mm:02}:{ss:02}:{ff:02}")
}

fn blit_rgba_over(dst: &mut RgbaFrame, src: &RgbaFrame, ox: i32, oy: i32) {
    let dw = dst.width as i32;
    let dh = dst.height as i32;
    let sw = src.width as i32;
    let sh = src.height as i32;
    for sy in 0..sh {
        let dy = oy + sy;
        if dy < 0 || dy >= dh {
            continue;
        }
        for sx in 0..sw {
            let dx = ox + sx;
            if dx < 0 || dx >= dw {
                continue;
            }
            let si = ((sy * sw + sx) * 4) as usize;
            let sa = src.data[si + 3] as f32 / 255.0;
            if sa <= 1e-4 {
                continue;
            }
            let di = ((dy * dw + dx) * 4) as usize;
            let inv = 1.0 - sa;
            dst.data[di] = (src.data[si] as f32 * sa + dst.data[di] as f32 * inv)
                .round()
                .clamp(0.0, 255.0) as u8;
            dst.data[di + 1] = (src.data[si + 1] as f32 * sa + dst.data[di + 1] as f32 * inv)
                .round()
                .clamp(0.0, 255.0) as u8;
            dst.data[di + 2] = (src.data[si + 2] as f32 * sa + dst.data[di + 2] as f32 * inv)
                .round()
                .clamp(0.0, 255.0) as u8;
            dst.data[di + 3] = 255;
        }
    }
}

/// Mixes master audio for export, honoring sample-rate override, optional Mono mixdown, and optional master LUFS normalization.
pub fn mix_export_audio_f32(
    project: &Project,
    cache: &MediaCache,
    settings: &ExportSettings,
    start_time: f64,
    duration: f64,
) -> (Vec<f32>, u32, u16) {
    let sr = if settings.audio_sample_rate >= 8000 {
        settings.audio_sample_rate
    } else {
        project.sample_rate.max(8000)
    };
    let num_frames = (duration.max(0.05) * sr as f64).ceil() as usize;
    let mut stereo = mix_audio_range(project, cache, start_time, num_frames, sr);

    if let Some(target_lufs) = settings.audio_normalize_lufs {
        let abuf = AudioBuffer::new(sr, 2, stereo.clone());
        let stats = analyze_audio_loudness(&abuf, 0.0, duration);
        let gain = compute_normalize_gain(stats, target_lufs, false);
        if (gain - 1.0).abs() > 1e-3 {
            for s in &mut stereo {
                let v = *s * gain;
                *s = if v > 1.0 || v < -1.0 { v.tanh() } else { v };
            }
        }
    }

    match settings.audio_channels {
        AudioChannelLayout::Stereo => (stereo, sr, 2),
        AudioChannelLayout::Mono => {
            let mut mono = Vec::with_capacity(stereo.len() / 2);
            for ch in stereo.chunks_exact(2) {
                mono.push(0.5 * (ch[0] + ch[1]));
            }
            (mono, sr, 1)
        }
    }
}

/// Encodes export master audio into 16-bit PCM WAV bytes honoring `ExportSettings`.
pub fn encode_export_wav_bytes(
    project: &Project,
    cache: &MediaCache,
    settings: &ExportSettings,
    start_time: f64,
    duration: f64,
) -> Result<Vec<u8>> {
    let (samples, sr, channels) = mix_export_audio_f32(project, cache, settings, start_time, duration);
    let pcm16 = f32_to_pcm16(&samples);
    let spec = hound::WavSpec {
        channels,
        sample_rate: sr,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut wav_bytes = Vec::with_capacity(pcm16.len() * 2 + 64);
    {
        let mut writer = hound::WavWriter::new(Cursor::new(&mut wav_bytes), spec)?;
        for s in pcm16 {
            writer.write_sample(s)?;
        }
        writer.finalize()?;
    }
    Ok(wav_bytes)
}

/// Converts RGBA8 pixels to planar YUV420p (`Y` full-res, `U` and `V` half-res) for YUV4MPEG2 (`.y4m`) export.
pub fn rgba_to_yuv420p(frame: &RgbaFrame) -> Vec<u8> {
    let w = (frame.width as usize) & !1;
    let h = (frame.height as usize) & !1;
    let cw = w / 2;
    let ch = h / 2;
    let y_len = w * h;
    let uv_len = cw * ch;
    let mut out = vec![0u8; y_len + uv_len * 2];
    let (y_plane, uv_planes) = out.split_at_mut(y_len);
    let (u_plane, v_plane) = uv_planes.split_at_mut(uv_len);

    let stride = frame.width as usize;
    for y in 0..h {
        let row = y * stride * 4;
        for x in 0..w {
            let idx = row + x * 4;
            let r = frame.data[idx] as f32;
            let g = frame.data[idx + 1] as f32;
            let b = frame.data[idx + 2] as f32;
            let yv = (0.299 * r + 0.587 * g + 0.114 * b).round().clamp(0.0, 255.0) as u8;
            y_plane[y * w + x] = yv;
        }
    }
    for by in 0..ch {
        for bx in 0..cw {
            let mut r_sum = 0.0_f32;
            let mut g_sum = 0.0_f32;
            let mut b_sum = 0.0_f32;
            for dy in 0..2 {
                let row = (by * 2 + dy) * stride * 4;
                for dx in 0..2 {
                    let idx = row + (bx * 2 + dx) * 4;
                    r_sum += frame.data[idx] as f32;
                    g_sum += frame.data[idx + 1] as f32;
                    b_sum += frame.data[idx + 2] as f32;
                }
            }
            let r = r_sum * 0.25;
            let g = g_sum * 0.25;
            let b = b_sum * 0.25;
            let u = (-0.168736 * r - 0.331264 * g + 0.5 * b + 128.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            let v = (0.5 * r - 0.418688 * g - 0.081312 * b + 128.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            u_plane[by * cw + bx] = u;
            v_plane[by * cw + bx] = v;
        }
    }
    out
}

/// Estimates output file size in megabytes for UI display before starting export.
pub fn estimate_export_size_mb(project: &Project, settings: &ExportSettings) -> f64 {
    let (s, e) = export_time_range(project, settings);
    let dur = (e - s).max(0.1);
    let pixels = (settings.width as f64) * (settings.height as f64);
    let audio_kbps = if settings.include_audio && settings.format.supports_audio() {
        match settings.format {
            ExportFormat::WavAudio | ExportFormat::AviMjpeg | ExportFormat::MovProRes => {
                let sr = if settings.audio_sample_rate >= 8000 {
                    settings.audio_sample_rate as f64
                } else {
                    project.sample_rate.max(8000) as f64
                };
                let ch = match settings.audio_channels {
                    AudioChannelLayout::Stereo => 2.0,
                    AudioChannelLayout::Mono => 1.0,
                };
                (sr * ch * 16.0) / 1000.0
            }
            ExportFormat::FlacAudio => 900.0,
            _ => settings.audio_bitrate_kbps.clamp(64, 320) as f64,
        }
    } else {
        0.0
    };

    let total_bytes: f64 = match settings.format {
        ExportFormat::StillPng => pixels * 1.4,
        ExportFormat::StillJpeg => pixels * (0.12 + 0.45 * (settings.quality as f64 / 100.0)),
        ExportFormat::WavAudio | ExportFormat::Mp3Audio | ExportFormat::FlacAudio => {
            (audio_kbps * 1000.0 / 8.0) * dur
        }
        ExportFormat::Y4mRaw => pixels * 1.5 * settings.fps.max(1.0) * dur,
        ExportFormat::PngSequence => {
            pixels * 1.1 * settings.fps.max(1.0) * dur + (audio_kbps * 1000.0 / 8.0) * dur
        }
        ExportFormat::JpegSequence | ExportFormat::AviMjpeg => {
            let per_frame = pixels * (0.08 + 0.28 * (settings.quality as f64 / 100.0));
            per_frame * settings.fps.max(1.0) * dur + (audio_kbps * 1000.0 / 8.0) * dur
        }
        ExportFormat::AnimatedGif => pixels * 0.22 * settings.fps.clamp(1.0, 30.0) * dur,
        ExportFormat::MovProRes => {
            // ProRes 422 HQ ~180 Mbps at 1080p30
            let scale = (pixels / (1920.0 * 1080.0)) * (settings.fps / 30.0);
            (180_000.0 * scale.max(0.1) + audio_kbps) * 1000.0 / 8.0 * dur
        }
        ExportFormat::Mp4H264
        | ExportFormat::Mp4Hevc
        | ExportFormat::WebmVp9
        | ExportFormat::WebmVp8
        | ExportFormat::MovH264
        | ExportFormat::MkvH264 => {
            let video_kbps = if settings.rate_control == RateControlMode::TargetBitrate {
                settings.video_bitrate_kbps.max(300) as f64
            } else {
                let codec_eff = match settings.format {
                    ExportFormat::Mp4Hevc | ExportFormat::WebmVp9 => 0.65,
                    _ => 1.0,
                };
                let scale = (pixels / (1920.0 * 1080.0)) * (settings.fps / 30.0);
                let q_mult = 0.25 + 1.5 * (settings.quality as f64 / 100.0).powi(2);
                (8_000.0 * scale.max(0.1) * q_mult * codec_eff).max(400.0)
            };
            ((video_kbps + audio_kbps) * 1000.0 / 8.0) * dur
        }
    };

    (total_bytes / (1024.0 * 1024.0)).max(0.01)
}

/// Renders a batch of frame timestamps in parallel on native multi-core CPUs while preserving order.
#[cfg(not(target_arch = "wasm32"))]
fn render_frame_batch(
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    settings: &ExportSettings,
    times: &[f64],
    out_w: u32,
    out_h: u32,
) -> Vec<RgbaFrame> {
    if times.len() <= 1 {
        return times
            .iter()
            .map(|&t| render_export_frame(project, cache, fonts, settings, t, out_w, out_h))
            .collect();
    }
    let slots: Vec<Mutex<Option<RgbaFrame>>> =
        (0..times.len()).map(|_| Mutex::new(None)).collect();
    std::thread::scope(|s| {
        for (idx, &t) in times.iter().enumerate() {
            let slot = &slots[idx];
            s.spawn(move || {
                let frame = render_export_frame(project, cache, fonts, settings, t, out_w, out_h);
                if let Ok(mut guard) = slot.lock() {
                    *guard = Some(frame);
                }
            });
        }
    });
    slots
        .into_iter()
        .map(|m| {
            m.into_inner()
                .ok()
                .flatten()
                .unwrap_or_else(|| RgbaFrame::new(out_w, out_h, [0, 0, 0, 255]))
        })
        .collect()
}

/// Runs a complete project export synchronously (typically called from a worker thread or CLI).
#[cfg(not(target_arch = "wasm32"))]
pub fn export_project_sync(
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    settings: &ExportSettings,
    progress: &ExportProgress,
) -> Result<()> {
    let (range_start, range_end) = export_time_range(project, settings);
    let duration = (range_end - range_start).max(0.1);
    let fps = settings.fps.clamp(1.0, 120.0);
    let total_frames = ((duration * fps).ceil() as u64).max(1);
    progress.total_frames.store(total_frames, Ordering::Relaxed);

    // Ensure even dimensions for maximum codec compatibility
    let out_w = (settings.width.max(16) / 2) * 2;
    let out_h = (settings.height.max(16) / 2) * 2;

    if let Some(parent) = settings.output_path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }

    let res = match settings.format {
        ExportFormat::AviMjpeg => export_avi_mjpeg(
            project,
            cache,
            fonts,
            settings,
            out_w,
            out_h,
            fps,
            range_start,
            total_frames,
            progress,
        ),
        ExportFormat::Y4mRaw => export_y4m_raw(
            project,
            cache,
            fonts,
            settings,
            out_w,
            out_h,
            fps,
            range_start,
            total_frames,
            progress,
        ),
        ExportFormat::AnimatedGif => export_animated_gif(
            project,
            cache,
            fonts,
            settings,
            out_w,
            out_h,
            fps,
            range_start,
            total_frames,
            progress,
        ),
        ExportFormat::PngSequence => export_image_sequence(
            project,
            cache,
            fonts,
            settings,
            out_w,
            out_h,
            fps,
            range_start,
            total_frames,
            progress,
            false,
        ),
        ExportFormat::JpegSequence => export_image_sequence(
            project,
            cache,
            fonts,
            settings,
            out_w,
            out_h,
            fps,
            range_start,
            total_frames,
            progress,
            true,
        ),
        ExportFormat::WavAudio => export_audio_only_wav(
            project,
            cache,
            settings,
            range_start,
            duration,
            progress,
        ),
        ExportFormat::Mp3Audio | ExportFormat::FlacAudio => export_audio_only_ffmpeg(
            project,
            cache,
            settings,
            range_start,
            duration,
            progress,
        ),
        ExportFormat::StillPng => export_still_snapshot(
            project,
            cache,
            fonts,
            settings,
            out_w,
            out_h,
            settings.snapshot_time.unwrap_or(range_start),
            progress,
            false,
        ),
        ExportFormat::StillJpeg => export_still_snapshot(
            project,
            cache,
            fonts,
            settings,
            out_w,
            out_h,
            settings.snapshot_time.unwrap_or(range_start),
            progress,
            true,
        ),
        ExportFormat::Mp4H264
        | ExportFormat::Mp4Hevc
        | ExportFormat::WebmVp9
        | ExportFormat::WebmVp8
        | ExportFormat::MovH264
        | ExportFormat::MovProRes
        | ExportFormat::MkvH264 => export_via_ffmpeg(
            project,
            cache,
            fonts,
            settings,
            out_w,
            out_h,
            fps,
            range_start,
            total_frames,
            progress,
        ),
    };

    // Optional SRT subtitle sidecar export alongside video files
    if res.is_ok()
        && !progress.is_cancelled()
        && settings.export_subtitles_sidecar
        && !settings.format.is_still_image()
    {
        let cues = crate::subtitles::extract_subtitle_cues_from_project(project);
        if !cues.is_empty() {
            let srt_text = crate::subtitles::format_srt(&cues);
            let srt_path = settings.output_path.with_extension("srt");
            let _ = fs::write(&srt_path, srt_text);
        }
    }

    match &res {
        Ok(()) => {
            if progress.is_cancelled() {
                progress.set_status("Export cancelled.");
            } else {
                progress.set_status(format!(
                    "Export complete: {}",
                    settings.output_path.display()
                ));
            }
        }
        Err(e) => {
            progress.set_error(format!("{e:#}"));
            progress.set_status("Export failed.");
        }
    }
    progress.finished.store(true, Ordering::SeqCst);
    res
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn export_avi_mjpeg(
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    settings: &ExportSettings,
    out_w: u32,
    out_h: u32,
    fps: f64,
    range_start: f64,
    total_frames: u64,
    progress: &ExportProgress,
) -> Result<()> {
    let sample_rate = if settings.audio_sample_rate >= 8000 {
        settings.audio_sample_rate
    } else {
        project.sample_rate.max(8000)
    };
    let include_audio = settings.include_audio;
    let duration = total_frames as f64 / fps;

    // Pre-mix full audio track if audio is enabled (AVI PCM stream uses stereo; mono downmix duplicates L=R)
    let pcm16_audio: Vec<i16> = if include_audio {
        progress.set_status("Mixing multi-track audio...");
        let (mixed, _, ch) = mix_export_audio_f32(project, cache, settings, range_start, duration);
        if ch == 1 {
            let mut stereo = Vec::with_capacity(mixed.len() * 2);
            for s in mixed {
                stereo.push(s);
                stereo.push(s);
            }
            f32_to_pcm16(&stereo)
        } else {
            f32_to_pcm16(&mixed)
        }
    } else {
        Vec::new()
    };

    let file = File::create(&settings.output_path)
        .with_context(|| format!("Failed to create {}", settings.output_path.display()))?;
    let mut w = BufWriter::new(file);

    let streams_count: u32 = if include_audio { 2 } else { 1 };
    let usec_per_frame: u32 = (1_000_000.0 / fps).round() as u32;
    let fps_num: u32 = (fps * 1000.0).round() as u32;
    let fps_den: u32 = 1000;

    // Reserve RIFF AVI header
    w.write_all(b"RIFF")?;
    let riff_size_pos = w.stream_position()?;
    w.write_all(&0u32.to_le_bytes())?;
    w.write_all(b"AVI ")?;

    // LIST hdrl
    w.write_all(b"LIST")?;
    let hdrl_size_pos = w.stream_position()?;
    w.write_all(&0u32.to_le_bytes())?;
    let hdrl_start = w.stream_position()?;
    w.write_all(b"hdrl")?;

    // avih chunk (56 bytes)
    w.write_all(b"avih")?;
    w.write_all(&56u32.to_le_bytes())?;
    let avih_pos = w.stream_position()?;
    write_avih(&mut w, usec_per_frame, total_frames as u32, streams_count, out_w, out_h)?;

    // Video stream LIST strl
    w.write_all(b"LIST")?;
    let vstrl_size_pos = w.stream_position()?;
    w.write_all(&0u32.to_le_bytes())?;
    let vstrl_start = w.stream_position()?;
    w.write_all(b"strl")?;

    // Video strh (56 bytes)
    w.write_all(b"strh")?;
    w.write_all(&56u32.to_le_bytes())?;
    let vstrh_pos = w.stream_position()?;
    write_video_strh(&mut w, fps_den, fps_num, total_frames as u32, out_w, out_h)?;

    // Video strf (BITMAPINFOHEADER, 40 bytes)
    w.write_all(b"strf")?;
    w.write_all(&40u32.to_le_bytes())?;
    write_mjpg_strf(&mut w, out_w, out_h)?;

    let vstrl_end = w.stream_position()?;
    patch_u32(&mut w, vstrl_size_pos, (vstrl_end - vstrl_start) as u32)?;

    // Audio stream LIST strl (if enabled)
    let mut astrh_len_pos = None;
    if include_audio {
        w.write_all(b"LIST")?;
        let astrl_size_pos = w.stream_position()?;
        w.write_all(&0u32.to_le_bytes())?;
        let astrl_start = w.stream_position()?;
        w.write_all(b"strl")?;

        // Audio strh (56 bytes)
        w.write_all(b"strh")?;
        w.write_all(&56u32.to_le_bytes())?;
        let pos = w.stream_position()?;
        astrh_len_pos = Some(pos + 32);
        let total_audio_samples = (pcm16_audio.len() / 2) as u32;
        write_audio_strh(&mut w, sample_rate, total_audio_samples)?;

        // Audio strf (WAVEFORMATEX, 16 bytes)
        w.write_all(b"strf")?;
        w.write_all(&16u32.to_le_bytes())?;
        write_pcm_strf(&mut w, sample_rate, 2, 16)?;

        let astrl_end = w.stream_position()?;
        patch_u32(&mut w, astrl_size_pos, (astrl_end - astrl_start) as u32)?;
    }

    let hdrl_end = w.stream_position()?;
    patch_u32(&mut w, hdrl_size_pos, (hdrl_end - hdrl_start) as u32)?;

    // LIST movi
    w.write_all(b"LIST")?;
    let movi_size_pos = w.stream_position()?;
    w.write_all(&0u32.to_le_bytes())?;
    let movi_start = w.stream_position()?;
    w.write_all(b"movi")?;

    let mut index_entries: Vec<([u8; 4], u32, u32, u32)> = Vec::new();
    let mut rgb_buf = vec![0u8; (out_w as usize) * (out_h as usize) * 3];
    let mut jpeg_buf = Vec::with_capacity(64 * 1024);
    let mut audio_frame_cursor: usize = 0;
    let total_audio_frames = pcm16_audio.len() / 2;
    let mut written_video_frames: u32 = 0;

    let batch_size = std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 6))
        .unwrap_or(1) as u64;
    let mut f_idx = 0u64;
    while f_idx < total_frames {
        if progress.is_cancelled() {
            break;
        }
        let batch_end = (f_idx + batch_size).min(total_frames);
        let times: Vec<f64> = (f_idx..batch_end)
            .map(|i| range_start + i as f64 / fps)
            .collect();
        progress.set_status(format!(
            "Rendering frames {}-{}/{} ({}x{})...",
            f_idx + 1,
            batch_end,
            total_frames,
            out_w,
            out_h
        ));
        let frames = render_frame_batch(project, cache, fonts, settings, &times, out_w, out_h);

        for (offset, rgba) in frames.into_iter().enumerate() {
            if progress.is_cancelled() {
                break;
            }
            let cur_idx = f_idx + offset as u64;

            // Convert RGBA -> RGB for JPEG encoding
            for (i, px) in rgba.data.chunks_exact(4).enumerate() {
                rgb_buf[i * 3] = px[0];
                rgb_buf[i * 3 + 1] = px[1];
                rgb_buf[i * 3 + 2] = px[2];
            }

            jpeg_buf.clear();
            {
                let mut enc = JpegEncoder::new_with_quality(
                    Cursor::new(&mut jpeg_buf),
                    settings.quality.clamp(10, 100),
                );
                enc.encode(&rgb_buf, out_w, out_h, image::ExtendedColorType::Rgb8)?;
            }

            // Write 00dc chunk
            let chunk_offset = (w.stream_position()? - movi_start) as u32;
            let chunk_len = jpeg_buf.len() as u32;
            w.write_all(b"00dc")?;
            w.write_all(&chunk_len.to_le_bytes())?;
            w.write_all(&jpeg_buf)?;
            if chunk_len & 1 == 1 {
                w.write_all(&[0u8])?;
            }
            index_entries.push((*b"00dc", 0x10, chunk_offset, chunk_len));
            written_video_frames += 1;

            // Interleave matching PCM audio chunk (01wb)
            if include_audio && audio_frame_cursor < total_audio_frames {
                let target_audio_frame = ((((cur_idx + 1) as f64 / fps) * sample_rate as f64)
                    .round() as usize)
                    .min(total_audio_frames);
                if target_audio_frame > audio_frame_cursor {
                    let slice = &pcm16_audio[audio_frame_cursor * 2..target_audio_frame * 2];
                    let byte_len = (slice.len() * 2) as u32;
                    let a_off = (w.stream_position()? - movi_start) as u32;
                    w.write_all(b"01wb")?;
                    w.write_all(&byte_len.to_le_bytes())?;
                    for &sample in slice {
                        w.write_all(&sample.to_le_bytes())?;
                    }
                    if byte_len & 1 == 1 {
                        w.write_all(&[0u8])?;
                    }
                    index_entries.push((*b"01wb", 0x10, a_off, byte_len));
                    audio_frame_cursor = target_audio_frame;
                }
            }

            progress.current_frame.store(cur_idx + 1, Ordering::Relaxed);
        }
        f_idx = batch_end;
    }

    let movi_end = w.stream_position()?;
    patch_u32(&mut w, movi_size_pos, (movi_end - movi_start) as u32)?;

    // Write idx1 index chunk
    w.write_all(b"idx1")?;
    let idx_bytes = (index_entries.len() * 16) as u32;
    w.write_all(&idx_bytes.to_le_bytes())?;
    for (fourcc, flags, offset, size) in index_entries {
        w.write_all(&fourcc)?;
        w.write_all(&flags.to_le_bytes())?;
        w.write_all(&offset.to_le_bytes())?;
        w.write_all(&size.to_le_bytes())?;
    }

    let file_end = w.stream_position()?;
    patch_u32(&mut w, riff_size_pos, (file_end - 8) as u32)?;

    // Patch final written frame count into avih and video strh
    w.seek(SeekFrom::Start(avih_pos))?;
    write_avih(
        &mut w,
        usec_per_frame,
        written_video_frames,
        streams_count,
        out_w,
        out_h,
    )?;
    w.seek(SeekFrom::Start(vstrh_pos))?;
    write_video_strh(&mut w, fps_den, fps_num, written_video_frames, out_w, out_h)?;
    if let Some(apos) = astrh_len_pos {
        patch_u32(&mut w, apos, audio_frame_cursor as u32)?;
    }

    w.flush()?;
    Ok(())
}

fn patch_u32<W: Write + Seek>(w: &mut W, pos: u64, val: u32) -> Result<()> {
    let cur = w.stream_position()?;
    w.seek(SeekFrom::Start(pos))?;
    w.write_all(&val.to_le_bytes())?;
    w.seek(SeekFrom::Start(cur))?;
    Ok(())
}

fn write_avih<W: Write>(
    w: &mut W,
    usec_per_frame: u32,
    total_frames: u32,
    streams: u32,
    width: u32,
    height: u32,
) -> Result<()> {
    w.write_all(&usec_per_frame.to_le_bytes())?; // dwMicroSecPerFrame
    w.write_all(&(width * height * 3).to_le_bytes())?; // dwMaxBytesPerSec
    w.write_all(&0u32.to_le_bytes())?; // dwPaddingGranularity
    w.write_all(&0x10u32.to_le_bytes())?; // dwFlags (AVIF_HASINDEX)
    w.write_all(&total_frames.to_le_bytes())?; // dwTotalFrames
    w.write_all(&0u32.to_le_bytes())?; // dwInitialFrames
    w.write_all(&streams.to_le_bytes())?; // dwStreams
    w.write_all(&(width * height * 3).to_le_bytes())?; // dwSuggestedBufferSize
    w.write_all(&width.to_le_bytes())?; // dwWidth
    w.write_all(&height.to_le_bytes())?; // dwHeight
    w.write_all(&[0u8; 16])?; // dwReserved[4]
    Ok(())
}

fn write_video_strh<W: Write>(
    w: &mut W,
    scale: u32,
    rate: u32,
    length: u32,
    width: u32,
    height: u32,
) -> Result<()> {
    w.write_all(b"vids")?; // fccType
    w.write_all(b"MJPG")?; // fccHandler
    w.write_all(&0u32.to_le_bytes())?; // dwFlags
    w.write_all(&0u16.to_le_bytes())?; // wPriority
    w.write_all(&0u16.to_le_bytes())?; // wLanguage
    w.write_all(&0u32.to_le_bytes())?; // dwInitialFrames
    w.write_all(&scale.to_le_bytes())?; // dwScale
    w.write_all(&rate.to_le_bytes())?; // dwRate
    w.write_all(&0u32.to_le_bytes())?; // dwStart
    w.write_all(&length.to_le_bytes())?; // dwLength
    w.write_all(&(width * height * 3).to_le_bytes())?; // dwSuggestedBufferSize
    w.write_all(&10_000u32.to_le_bytes())?; // dwQuality
    w.write_all(&0u32.to_le_bytes())?; // dwSampleSize
    w.write_all(&0i16.to_le_bytes())?; // rcFrame.left
    w.write_all(&0i16.to_le_bytes())?; // rcFrame.top
    w.write_all(&(width as i16).to_le_bytes())?; // rcFrame.right
    w.write_all(&(height as i16).to_le_bytes())?; // rcFrame.bottom
    Ok(())
}

fn write_mjpg_strf<W: Write>(w: &mut W, width: u32, height: u32) -> Result<()> {
    w.write_all(&40u32.to_le_bytes())?; // biSize
    w.write_all(&(width as i32).to_le_bytes())?; // biWidth
    w.write_all(&(height as i32).to_le_bytes())?; // biHeight
    w.write_all(&1u16.to_le_bytes())?; // biPlanes
    w.write_all(&24u16.to_le_bytes())?; // biBitCount
    w.write_all(b"MJPG")?; // biCompression
    w.write_all(&(width * height * 3).to_le_bytes())?; // biSizeImage
    w.write_all(&0i32.to_le_bytes())?; // biXPelsPerMeter
    w.write_all(&0i32.to_le_bytes())?; // biYPelsPerMeter
    w.write_all(&0u32.to_le_bytes())?; // biClrUsed
    w.write_all(&0u32.to_le_bytes())?; // biClrImportant
    Ok(())
}

fn write_audio_strh<W: Write>(w: &mut W, sample_rate: u32, length_samples: u32) -> Result<()> {
    w.write_all(b"auds")?; // fccType
    w.write_all(&[0u8; 4])?; // fccHandler
    w.write_all(&0u32.to_le_bytes())?; // dwFlags
    w.write_all(&0u16.to_le_bytes())?; // wPriority
    w.write_all(&0u16.to_le_bytes())?; // wLanguage
    w.write_all(&0u32.to_le_bytes())?; // dwInitialFrames
    w.write_all(&1u32.to_le_bytes())?; // dwScale
    w.write_all(&sample_rate.to_le_bytes())?; // dwRate
    w.write_all(&0u32.to_le_bytes())?; // dwStart
    w.write_all(&length_samples.to_le_bytes())?; // dwLength
    w.write_all(&(sample_rate * 4).to_le_bytes())?; // dwSuggestedBufferSize
    w.write_all(&0xFFFF_FFFFu32.to_le_bytes())?; // dwQuality
    w.write_all(&4u32.to_le_bytes())?; // dwSampleSize (2ch * 16bit = 4 bytes)
    w.write_all(&[0u8; 8])?; // rcFrame
    Ok(())
}

fn write_pcm_strf<W: Write>(
    w: &mut W,
    sample_rate: u32,
    channels: u16,
    bits_per_sample: u16,
) -> Result<()> {
    let block_align = channels * (bits_per_sample / 8);
    let avg_bytes_per_sec = sample_rate * block_align as u32;
    w.write_all(&1u16.to_le_bytes())?; // wFormatTag = PCM
    w.write_all(&channels.to_le_bytes())?;
    w.write_all(&sample_rate.to_le_bytes())?;
    w.write_all(&avg_bytes_per_sec.to_le_bytes())?;
    w.write_all(&block_align.to_le_bytes())?;
    w.write_all(&bits_per_sample.to_le_bytes())?;
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn export_animated_gif(
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    settings: &ExportSettings,
    out_w: u32,
    out_h: u32,
    fps: f64,
    range_start: f64,
    total_frames: u64,
    progress: &ExportProgress,
) -> Result<()> {
    let file = File::create(&settings.output_path)?;
    let speed = settings.gif_speed.clamp(1, 30) as i32;
    let mut encoder = GifEncoder::new_with_speed(BufWriter::new(file), speed);
    encoder.set_repeat(if settings.gif_loop {
        Repeat::Infinite
    } else {
        Repeat::Finite(0)
    })?;

    let delay_ms = (1000.0 / fps.clamp(1.0, 50.0)).round() as u32;
    let delay = Delay::from_numer_denom_ms(delay_ms.max(20), 1);

    let batch_size = std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 6))
        .unwrap_or(1) as u64;
    let mut f_idx = 0u64;
    while f_idx < total_frames {
        if progress.is_cancelled() {
            break;
        }
        let batch_end = (f_idx + batch_size).min(total_frames);
        let times: Vec<f64> = (f_idx..batch_end)
            .map(|i| range_start + i as f64 / fps)
            .collect();
        progress.set_status(format!(
            "Encoding GIF frames {}-{}/{}...",
            f_idx + 1,
            batch_end,
            total_frames
        ));
        let frames = render_frame_batch(project, cache, fonts, settings, &times, out_w, out_h);
        for (offset, rgba) in frames.into_iter().enumerate() {
            if progress.is_cancelled() {
                break;
            }
            let img = RgbaImage::from_raw(out_w, out_h, rgba.data)
                .ok_or_else(|| anyhow!("Invalid RGBA buffer size"))?;
            let gif_frame = Frame::from_parts(img, 0, 0, delay);
            encoder.encode_frame(gif_frame)?;
            progress
                .current_frame
                .store(f_idx + offset as u64 + 1, Ordering::Relaxed);
        }
        f_idx = batch_end;
    }

    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn export_y4m_raw(
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    settings: &ExportSettings,
    out_w: u32,
    out_h: u32,
    fps: f64,
    range_start: f64,
    total_frames: u64,
    progress: &ExportProgress,
) -> Result<()> {
    let file = File::create(&settings.output_path)
        .with_context(|| format!("Failed to create {}", settings.output_path.display()))?;
    let mut w = BufWriter::new(file);
    let fps_num = (fps * 1000.0).round() as u32;
    writeln!(w, "YUV4MPEG2 W{out_w} H{out_h} F{fps_num}:1000 Ip C420jpeg")?;

    let batch_size = std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 6))
        .unwrap_or(1) as u64;
    let mut f_idx = 0u64;
    while f_idx < total_frames {
        if progress.is_cancelled() {
            break;
        }
        let batch_end = (f_idx + batch_size).min(total_frames);
        let times: Vec<f64> = (f_idx..batch_end)
            .map(|i| range_start + i as f64 / fps)
            .collect();
        progress.set_status(format!(
            "Writing Y4M frames {}-{}/{} ({}x{})...",
            f_idx + 1,
            batch_end,
            total_frames,
            out_w,
            out_h
        ));
        let frames = render_frame_batch(project, cache, fonts, settings, &times, out_w, out_h);
        for (offset, rgba) in frames.into_iter().enumerate() {
            if progress.is_cancelled() {
                break;
            }
            let yuv = rgba_to_yuv420p(&rgba);
            w.write_all(b"FRAME\n")?;
            w.write_all(&yuv)?;
            progress
                .current_frame
                .store(f_idx + offset as u64 + 1, Ordering::Relaxed);
        }
        f_idx = batch_end;
    }
    w.flush()?;
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn export_image_sequence(
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    settings: &ExportSettings,
    out_w: u32,
    out_h: u32,
    fps: f64,
    range_start: f64,
    total_frames: u64,
    progress: &ExportProgress,
    as_jpeg: bool,
) -> Result<()> {
    let out_dir = if settings.output_path.extension().is_some() {
        settings.output_path.with_extension("")
    } else {
        settings.output_path.clone()
    };
    fs::create_dir_all(&out_dir)?;

    let ext = if as_jpeg { "jpg" } else { "png" };
    let label = if as_jpeg { "JPEG" } else { "PNG" };
    let batch_size = std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 6))
        .unwrap_or(1) as u64;
    let mut rgb_buf = if as_jpeg {
        vec![0u8; (out_w as usize) * (out_h as usize) * 3]
    } else {
        Vec::new()
    };
    let mut f_idx = 0u64;
    while f_idx < total_frames {
        if progress.is_cancelled() {
            break;
        }
        let batch_end = (f_idx + batch_size).min(total_frames);
        let times: Vec<f64> = (f_idx..batch_end)
            .map(|i| range_start + i as f64 / fps)
            .collect();
        progress.set_status(format!(
            "Writing {label} frames {}-{}/{} ({}x{})...",
            f_idx + 1,
            batch_end,
            total_frames,
            out_w,
            out_h
        ));
        let frames = render_frame_batch(project, cache, fonts, settings, &times, out_w, out_h);
        for (offset, rgba) in frames.into_iter().enumerate() {
            if progress.is_cancelled() {
                break;
            }
            let cur_idx = f_idx + offset as u64;
            let frame_path = out_dir.join(format!("frame_{:06}.{ext}", cur_idx + 1));
            if as_jpeg {
                for (i, px) in rgba.data.chunks_exact(4).enumerate() {
                    rgb_buf[i * 3] = px[0];
                    rgb_buf[i * 3 + 1] = px[1];
                    rgb_buf[i * 3 + 2] = px[2];
                }
                let mut f = BufWriter::new(File::create(&frame_path)?);
                let mut enc =
                    JpegEncoder::new_with_quality(&mut f, settings.quality.clamp(10, 100));
                enc.encode(&rgb_buf, out_w, out_h, image::ExtendedColorType::Rgb8)?;
            } else {
                let img = RgbaImage::from_raw(out_w, out_h, rgba.data)
                    .ok_or_else(|| anyhow!("Invalid RGBA buffer"))?;
                img.save(&frame_path)?;
            }
            progress.current_frame.store(cur_idx + 1, Ordering::Relaxed);
        }
        f_idx = batch_end;
    }

    if settings.include_audio && !progress.is_cancelled() {
        let wav_path = out_dir.join("audio.wav");
        let wav = encode_export_wav_bytes(
            project,
            cache,
            settings,
            range_start,
            total_frames as f64 / fps,
        )?;
        fs::write(&wav_path, wav)?;
    }

    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn export_audio_only_wav(
    project: &Project,
    cache: &MediaCache,
    settings: &ExportSettings,
    range_start: f64,
    duration: f64,
    progress: &ExportProgress,
) -> Result<()> {
    progress.total_frames.store(1, Ordering::Relaxed);
    progress.set_status("Mixing & encoding WAV audio...");
    let wav = encode_export_wav_bytes(project, cache, settings, range_start, duration)?;
    fs::write(&settings.output_path, wav)?;
    progress.current_frame.store(1, Ordering::Relaxed);
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
fn export_audio_only_ffmpeg(
    project: &Project,
    cache: &MediaCache,
    settings: &ExportSettings,
    range_start: f64,
    duration: f64,
    progress: &ExportProgress,
) -> Result<()> {
    let ffmpeg = cache.ffmpeg_path.as_ref().ok_or_else(|| {
        anyhow!(
            "FFmpeg was not found in PATH. Install FFmpeg to export {}, or choose built-in WAV.",
            settings.format.label()
        )
    })?;
    progress.total_frames.store(2, Ordering::Relaxed);
    progress.set_status("Mixing master audio track...");
    let temp_wav = std::env::temp_dir().join(format!(
        "rve_export_audio_only_{}.wav",
        std::process::id()
    ));
    let wav = encode_export_wav_bytes(project, cache, settings, range_start, duration)?;
    fs::write(&temp_wav, wav)?;
    progress.current_frame.store(1, Ordering::Relaxed);

    progress.set_status(format!("Encoding {} via FFmpeg...", settings.format.label()));
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-y", "-v", "error", "-i"]).arg(&temp_wav);
    let ab = format!("{}k", settings.audio_bitrate_kbps.clamp(64, 320));
    match settings.format {
        ExportFormat::Mp3Audio => {
            cmd.args(["-c:a", "libmp3lame", "-b:a", &ab]);
        }
        ExportFormat::FlacAudio => {
            cmd.args(["-c:a", "flac", "-compression_level", "8"]);
        }
        _ => {}
    }
    if !settings.metadata_title.trim().is_empty() {
        cmd.args(["-metadata", &format!("title={}", settings.metadata_title.trim())]);
    }
    if !settings.metadata_author.trim().is_empty() {
        cmd.args(["-metadata", &format!("artist={}", settings.metadata_author.trim())]);
    }
    cmd.arg(&settings.output_path);
    let output = cmd.output().context("Failed to launch ffmpeg for audio export")?;
    let _ = fs::remove_file(&temp_wav);
    if !output.status.success() {
        return Err(anyhow!(
            "ffmpeg audio export failed: {}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    progress.current_frame.store(2, Ordering::Relaxed);
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn export_still_snapshot(
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    settings: &ExportSettings,
    out_w: u32,
    out_h: u32,
    at_time: f64,
    progress: &ExportProgress,
    as_jpeg: bool,
) -> Result<()> {
    progress.total_frames.store(1, Ordering::Relaxed);
    progress.set_status(format!(
        "Rendering {}x{} still snapshot at {:.2}s...",
        out_w, out_h, at_time
    ));
    let rgba = render_export_frame(project, cache, fonts, settings, at_time, out_w, out_h);
    if as_jpeg {
        let mut rgb = vec![0u8; (out_w as usize) * (out_h as usize) * 3];
        for (i, px) in rgba.data.chunks_exact(4).enumerate() {
            rgb[i * 3] = px[0];
            rgb[i * 3 + 1] = px[1];
            rgb[i * 3 + 2] = px[2];
        }
        let mut f = BufWriter::new(File::create(&settings.output_path)?);
        let mut enc = JpegEncoder::new_with_quality(&mut f, settings.quality.clamp(10, 100));
        enc.encode(&rgb, out_w, out_h, image::ExtendedColorType::Rgb8)?;
    } else {
        let img = RgbaImage::from_raw(out_w, out_h, rgba.data)
            .ok_or_else(|| anyhow!("Invalid RGBA buffer"))?;
        img.save(&settings.output_path)?;
    }
    progress.current_frame.store(1, Ordering::Relaxed);
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn export_via_ffmpeg(
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    settings: &ExportSettings,
    out_w: u32,
    out_h: u32,
    fps: f64,
    range_start: f64,
    total_frames: u64,
    progress: &ExportProgress,
) -> Result<()> {
    let ffmpeg = cache.ffmpeg_path.as_ref().ok_or_else(|| {
        anyhow!(
            "FFmpeg was not found in PATH. Install FFmpeg to export {}, or choose built-in AVI, Y4M, GIF, PNG/JPEG Sequence, WAV, or Still Snapshot.",
            settings.format.label()
        )
    })?;

    let temp_wav = if settings.include_audio {
        let p = std::env::temp_dir().join(format!(
            "rve_export_audio_{}.wav",
            std::process::id()
        ));
        progress.set_status("Mixing audio track for FFmpeg...");
        let wav = encode_export_wav_bytes(
            project,
            cache,
            settings,
            range_start,
            total_frames as f64 / fps,
        )?;
        fs::write(&p, wav)?;
        Some(p)
    } else {
        None
    };

    // Map quality 1..=100 -> CRF 38..=14
    let crf = (38.0 - (settings.quality.clamp(1, 100) as f32 / 100.0) * 24.0).round() as u32;
    let crf_str = crf.to_string();
    let v_bitrate = format!("{}k", settings.video_bitrate_kbps.clamp(300, 150_000));
    let a_bitrate = format!("{}k", settings.audio_bitrate_kbps.clamp(64, 320));
    let size_arg = format!("{out_w}x{out_h}");
    let fps_arg = format!("{fps:.3}");
    let x264_preset = settings.encoder_preset.ffmpeg_x264_preset();
    let vpx_cpu = settings.encoder_preset.ffmpeg_vpx_cpu_used();

    let mut cmd = Command::new(ffmpeg);
    cmd.args([
        "-y",
        "-v",
        "error",
        "-f",
        "rawvideo",
        "-pix_fmt",
        "rgba",
        "-s",
        &size_arg,
        "-r",
        &fps_arg,
        "-i",
        "pipe:0",
    ]);

    if let Some(wav) = &temp_wav {
        cmd.arg("-i").arg(wav);
    }

    match settings.format {
        ExportFormat::Mp4H264 => {
            cmd.args(["-c:v", "libx264", "-preset", x264_preset]);
            match settings.rate_control {
                RateControlMode::QualityCrf => cmd.args(["-crf", &crf_str]),
                RateControlMode::TargetBitrate => cmd.args(["-b:v", &v_bitrate]),
            };
            cmd.args(["-pix_fmt", "yuv420p", "-movflags", "+faststart"]);
            if temp_wav.is_some() {
                cmd.args(["-c:a", "aac", "-b:a", &a_bitrate, "-shortest"]);
            }
        }
        ExportFormat::Mp4Hevc => {
            cmd.args(["-c:v", "libx265", "-preset", x264_preset, "-tag:v", "hvc1"]);
            match settings.rate_control {
                RateControlMode::QualityCrf => cmd.args(["-crf", &crf_str]),
                RateControlMode::TargetBitrate => cmd.args(["-b:v", &v_bitrate]),
            };
            cmd.args(["-pix_fmt", "yuv420p", "-movflags", "+faststart"]);
            if temp_wav.is_some() {
                cmd.args(["-c:a", "aac", "-b:a", &a_bitrate, "-shortest"]);
            }
        }
        ExportFormat::WebmVp9 => {
            cmd.args(["-c:v", "libvpx-vp9", "-cpu-used", vpx_cpu]);
            match settings.rate_control {
                RateControlMode::QualityCrf => cmd.args(["-crf", &crf_str, "-b:v", "0"]),
                RateControlMode::TargetBitrate => cmd.args(["-b:v", &v_bitrate]),
            };
            cmd.args(["-pix_fmt", "yuv420p"]);
            if temp_wav.is_some() {
                cmd.args(["-c:a", "libopus", "-b:a", &a_bitrate, "-shortest"]);
            }
        }
        ExportFormat::WebmVp8 => {
            cmd.args(["-c:v", "libvpx", "-cpu-used", vpx_cpu]);
            match settings.rate_control {
                RateControlMode::QualityCrf => cmd.args(["-crf", &crf_str, "-b:v", &v_bitrate]),
                RateControlMode::TargetBitrate => cmd.args(["-b:v", &v_bitrate]),
            };
            cmd.args(["-pix_fmt", "yuv420p"]);
            if temp_wav.is_some() {
                cmd.args(["-c:a", "libvorbis", "-b:a", &a_bitrate, "-shortest"]);
            }
        }
        ExportFormat::MovH264 => {
            cmd.args(["-c:v", "libx264", "-preset", x264_preset]);
            match settings.rate_control {
                RateControlMode::QualityCrf => cmd.args(["-crf", &crf_str]),
                RateControlMode::TargetBitrate => cmd.args(["-b:v", &v_bitrate]),
            };
            cmd.args(["-pix_fmt", "yuv420p"]);
            if temp_wav.is_some() {
                cmd.args(["-c:a", "aac", "-b:a", &a_bitrate, "-shortest"]);
            }
        }
        ExportFormat::MovProRes => {
            cmd.args([
                "-c:v",
                "prores_ks",
                "-profile:v",
                "3",
                "-pix_fmt",
                "yuv422p10le",
            ]);
            if temp_wav.is_some() {
                cmd.args(["-c:a", "pcm_s16le", "-shortest"]);
            }
        }
        ExportFormat::MkvH264 => {
            cmd.args(["-c:v", "libx264", "-preset", x264_preset]);
            match settings.rate_control {
                RateControlMode::QualityCrf => cmd.args(["-crf", &crf_str]),
                RateControlMode::TargetBitrate => cmd.args(["-b:v", &v_bitrate]),
            };
            cmd.args(["-pix_fmt", "yuv420p"]);
            if temp_wav.is_some() {
                cmd.args(["-c:a", "flac", "-shortest"]);
            }
        }
        _ => {}
    }

    if !settings.metadata_title.trim().is_empty() {
        cmd.args(["-metadata", &format!("title={}", settings.metadata_title.trim())]);
    }
    if !settings.metadata_author.trim().is_empty() {
        cmd.args(["-metadata", &format!("artist={}", settings.metadata_author.trim())]);
    }

    cmd.arg(&settings.output_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().context("Failed to launch ffmpeg process")?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| anyhow!("Failed to open ffmpeg stdin"))?;

    let mut pipe_err: Option<anyhow::Error> = None;
    let batch_size = std::thread::available_parallelism()
        .map(|n| n.get().clamp(1, 6))
        .unwrap_or(1) as u64;
    let mut f_idx = 0u64;
    while f_idx < total_frames {
        if progress.is_cancelled() {
            break;
        }
        let batch_end = (f_idx + batch_size).min(total_frames);
        let times: Vec<f64> = (f_idx..batch_end)
            .map(|i| range_start + i as f64 / fps)
            .collect();
        progress.set_status(format!(
            "Encoding via FFmpeg: frames {}-{}/{} ({}x{})...",
            f_idx + 1,
            batch_end,
            total_frames,
            out_w,
            out_h
        ));
        let frames = render_frame_batch(project, cache, fonts, settings, &times, out_w, out_h);
        for (offset, rgba) in frames.into_iter().enumerate() {
            if progress.is_cancelled() {
                break;
            }
            if let Err(e) = stdin.write_all(&rgba.data) {
                pipe_err = Some(e.into());
                break;
            }
            progress
                .current_frame
                .store(f_idx + offset as u64 + 1, Ordering::Relaxed);
        }
        if pipe_err.is_some() {
            break;
        }
        f_idx = batch_end;
    }

    drop(stdin);
    let output = child.wait_with_output()?;
    if let Some(wav) = temp_wav {
        let _ = fs::remove_file(wav);
    }

    if let Some(e) = pipe_err {
        return Err(anyhow!(
            "Error piping video frames to ffmpeg: {e} ({})",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    if !output.status.success() && !progress.is_cancelled() {
        return Err(anyhow!(
            "ffmpeg exited with {}: {}",
            output.status,
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
pub fn write_mixed_wav(
    project: &Project,
    cache: &MediaCache,
    duration: f64,
    wav_path: &Path,
) -> Result<()> {
    write_mixed_wav_range(project, cache, 0.0, duration, wav_path)
}

#[cfg(not(target_arch = "wasm32"))]
pub fn write_mixed_wav_range(
    project: &Project,
    cache: &MediaCache,
    start_time: f64,
    duration: f64,
    wav_path: &Path,
) -> Result<()> {
    let bytes = encode_mixed_wav_bytes_range(project, cache, start_time, duration)?;
    fs::write(wav_path, bytes)?;
    Ok(())
}

/// Encodes the mixed stereo 16-bit PCM soundtrack into an in-memory WAV buffer.
pub fn encode_mixed_wav_bytes(
    project: &Project,
    cache: &MediaCache,
    duration: f64,
) -> Result<Vec<u8>> {
    encode_mixed_wav_bytes_range(project, cache, 0.0, duration)
}

pub fn encode_mixed_wav_bytes_range(
    project: &Project,
    cache: &MediaCache,
    start_time: f64,
    duration: f64,
) -> Result<Vec<u8>> {
    let sr = project.sample_rate.max(8000);
    let total_frames = (duration * sr as f64).ceil() as usize;
    let mixed = mix_audio_range(project, cache, start_time, total_frames, sr);
    let pcm16 = f32_to_pcm16(&mixed);

    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: sr,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut wav_bytes = Vec::with_capacity(pcm16.len() * 2 + 64);
    {
        let mut writer = hound::WavWriter::new(Cursor::new(&mut wav_bytes), spec)?;
        for sample in pcm16 {
            writer.write_sample(sample)?;
        }
        writer.finalize()?;
    }
    Ok(wav_bytes)
}

/// Completed in-memory export payload (ready for browser Blob download or saving to disk).
#[derive(Debug, Clone)]
pub struct ExportedBytes {
    pub filename: String,
    pub mime_type: &'static str,
    pub bytes: Vec<u8>,
}

enum IncrementalEncoder {
    Avi {
        cursor: Cursor<Vec<u8>>,
        riff_size_pos: u64,
        avih_pos: u64,
        vstrh_pos: u64,
        astrh_len_pos: Option<u64>,
        movi_size_pos: u64,
        movi_start: u64,
        usec_per_frame: u32,
        fps_num: u32,
        fps_den: u32,
        streams_count: u32,
        include_audio: bool,
        sample_rate: u32,
        pcm16_audio: Vec<i16>,
        audio_frame_cursor: usize,
        written_video_frames: u32,
        index_entries: Vec<([u8; 4], u32, u32, u32)>,
        rgb_buf: Vec<u8>,
        jpeg_buf: Vec<u8>,
    },
    Gif {
        encoder: Option<GifEncoder<SharedVecWriter>>,
        out: Arc<Mutex<Vec<u8>>>,
        delay: Delay,
    },
    Y4m {
        buf: Vec<u8>,
    },
    ImageZip {
        zip: StoreZipWriter,
        include_audio: bool,
        as_jpeg: bool,
        rgb_buf: Vec<u8>,
    },
    WavOnly {
        wav_bytes: Option<Vec<u8>>,
    },
    StillImage {
        as_jpeg: bool,
        at_time: f64,
        bytes: Vec<u8>,
    },
}

/// Frame-by-frame in-memory exporter that keeps single-threaded WebAssembly UIs responsive
/// while updating `ExportProgress` and honoring cancellation.
pub struct IncrementalExporter {
    project: Project,
    cache: Arc<MediaCache>,
    fonts: Arc<FontRegistry>,
    settings: ExportSettings,
    progress: Arc<ExportProgress>,
    out_w: u32,
    out_h: u32,
    fps: f64,
    range_start: f64,
    total_frames: u64,
    next_frame: u64,
    filename: String,
    encoder: IncrementalEncoder,
}

impl IncrementalExporter {
    pub fn start(
        project: Project,
        cache: Arc<MediaCache>,
        fonts: Arc<FontRegistry>,
        settings: ExportSettings,
        progress: Arc<ExportProgress>,
    ) -> Result<Self> {
        let (range_start, range_end) = export_time_range(&project, &settings);
        let duration = (range_end - range_start).max(0.1);
        let fps = settings.fps.clamp(1.0, 120.0);
        let total_frames = if settings.format.is_audio_only() || settings.format.is_still_image() {
            1
        } else {
            ((duration * fps).ceil() as u64).max(1)
        };
        progress.total_frames.store(total_frames, Ordering::Relaxed);

        let out_w = (settings.width.max(16) / 2) * 2;
        let out_h = (settings.height.max(16) / 2) * 2;

        let raw_name = settings
            .output_path
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("exported_video");
        let base_path = PathBuf::from(raw_name).with_extension(settings.format.web_extension());
        let filename = base_path.to_string_lossy().to_string();

        let encoder = match settings.format {
            ExportFormat::AviMjpeg => {
                let sample_rate = if settings.audio_sample_rate >= 8000 {
                    settings.audio_sample_rate
                } else {
                    project.sample_rate.max(8000)
                };
                let include_audio = settings.include_audio;
                let pcm16_audio = if include_audio {
                    progress.set_status("Mixing multi-track audio...");
                    let (mixed, _, ch) = mix_export_audio_f32(
                        &project,
                        &cache,
                        &settings,
                        range_start,
                        total_frames as f64 / fps,
                    );
                    if ch == 1 {
                        let mut stereo = Vec::with_capacity(mixed.len() * 2);
                        for s in mixed {
                            stereo.push(s);
                            stereo.push(s);
                        }
                        f32_to_pcm16(&stereo)
                    } else {
                        f32_to_pcm16(&mixed)
                    }
                } else {
                    Vec::new()
                };

                let mut cursor = Cursor::new(Vec::with_capacity(256 * 1024));
                let streams_count: u32 = if include_audio { 2 } else { 1 };
                let usec_per_frame: u32 = (1_000_000.0 / fps).round() as u32;
                let fps_num: u32 = (fps * 1000.0).round() as u32;
                let fps_den: u32 = 1000;

                cursor.write_all(b"RIFF")?;
                let riff_size_pos = cursor.stream_position()?;
                cursor.write_all(&0u32.to_le_bytes())?;
                cursor.write_all(b"AVI ")?;

                cursor.write_all(b"LIST")?;
                let hdrl_size_pos = cursor.stream_position()?;
                cursor.write_all(&0u32.to_le_bytes())?;
                let hdrl_start = cursor.stream_position()?;
                cursor.write_all(b"hdrl")?;

                cursor.write_all(b"avih")?;
                cursor.write_all(&56u32.to_le_bytes())?;
                let avih_pos = cursor.stream_position()?;
                write_avih(
                    &mut cursor,
                    usec_per_frame,
                    total_frames as u32,
                    streams_count,
                    out_w,
                    out_h,
                )?;

                cursor.write_all(b"LIST")?;
                let vstrl_size_pos = cursor.stream_position()?;
                cursor.write_all(&0u32.to_le_bytes())?;
                let vstrl_start = cursor.stream_position()?;
                cursor.write_all(b"strl")?;

                cursor.write_all(b"strh")?;
                cursor.write_all(&56u32.to_le_bytes())?;
                let vstrh_pos = cursor.stream_position()?;
                write_video_strh(
                    &mut cursor,
                    fps_den,
                    fps_num,
                    total_frames as u32,
                    out_w,
                    out_h,
                )?;

                cursor.write_all(b"strf")?;
                cursor.write_all(&40u32.to_le_bytes())?;
                write_mjpg_strf(&mut cursor, out_w, out_h)?;

                let vstrl_end = cursor.stream_position()?;
                patch_u32(&mut cursor, vstrl_size_pos, (vstrl_end - vstrl_start) as u32)?;

                let mut astrh_len_pos = None;
                if include_audio {
                    cursor.write_all(b"LIST")?;
                    let astrl_size_pos = cursor.stream_position()?;
                    cursor.write_all(&0u32.to_le_bytes())?;
                    let astrl_start = cursor.stream_position()?;
                    cursor.write_all(b"strl")?;

                    cursor.write_all(b"strh")?;
                    cursor.write_all(&56u32.to_le_bytes())?;
                    let pos = cursor.stream_position()?;
                    astrh_len_pos = Some(pos + 32);
                    let total_audio_samples = (pcm16_audio.len() / 2) as u32;
                    write_audio_strh(&mut cursor, sample_rate, total_audio_samples)?;

                    cursor.write_all(b"strf")?;
                    cursor.write_all(&16u32.to_le_bytes())?;
                    write_pcm_strf(&mut cursor, sample_rate, 2, 16)?;

                    let astrl_end = cursor.stream_position()?;
                    patch_u32(&mut cursor, astrl_size_pos, (astrl_end - astrl_start) as u32)?;
                }

                let hdrl_end = cursor.stream_position()?;
                patch_u32(&mut cursor, hdrl_size_pos, (hdrl_end - hdrl_start) as u32)?;

                cursor.write_all(b"LIST")?;
                let movi_size_pos = cursor.stream_position()?;
                cursor.write_all(&0u32.to_le_bytes())?;
                let movi_start = cursor.stream_position()?;
                cursor.write_all(b"movi")?;

                IncrementalEncoder::Avi {
                    cursor,
                    riff_size_pos,
                    avih_pos,
                    vstrh_pos,
                    astrh_len_pos,
                    movi_size_pos,
                    movi_start,
                    usec_per_frame,
                    fps_num,
                    fps_den,
                    streams_count,
                    include_audio,
                    sample_rate,
                    pcm16_audio,
                    audio_frame_cursor: 0,
                    written_video_frames: 0,
                    index_entries: Vec::with_capacity(total_frames as usize * 2),
                    rgb_buf: vec![0u8; (out_w as usize) * (out_h as usize) * 3],
                    jpeg_buf: Vec::with_capacity(64 * 1024),
                }
            }
            ExportFormat::AnimatedGif => {
                let out = Arc::new(Mutex::new(Vec::with_capacity(128 * 1024)));
                let speed = settings.gif_speed.clamp(1, 30) as i32;
                let mut enc = GifEncoder::new_with_speed(SharedVecWriter(out.clone()), speed);
                enc.set_repeat(if settings.gif_loop {
                    Repeat::Infinite
                } else {
                    Repeat::Finite(0)
                })?;
                let delay_ms = (1000.0 / fps.clamp(1.0, 50.0)).round() as u32;
                let delay = Delay::from_numer_denom_ms(delay_ms.max(20), 1);
                IncrementalEncoder::Gif {
                    encoder: Some(enc),
                    out,
                    delay,
                }
            }
            ExportFormat::Y4mRaw => {
                let fps_num = (fps * 1000.0).round() as u32;
                let header = format!("YUV4MPEG2 W{out_w} H{out_h} F{fps_num}:1000 Ip C420jpeg\n");
                let mut buf = Vec::with_capacity(header.len() + 256 * 1024);
                buf.extend_from_slice(header.as_bytes());
                IncrementalEncoder::Y4m { buf }
            }
            ExportFormat::PngSequence => IncrementalEncoder::ImageZip {
                zip: StoreZipWriter::new(),
                include_audio: settings.include_audio,
                as_jpeg: false,
                rgb_buf: Vec::new(),
            },
            ExportFormat::JpegSequence => IncrementalEncoder::ImageZip {
                zip: StoreZipWriter::new(),
                include_audio: settings.include_audio,
                as_jpeg: true,
                rgb_buf: vec![0u8; (out_w as usize) * (out_h as usize) * 3],
            },
            ExportFormat::WavAudio => IncrementalEncoder::WavOnly { wav_bytes: None },
            ExportFormat::StillPng => IncrementalEncoder::StillImage {
                as_jpeg: false,
                at_time: settings.snapshot_time.unwrap_or(range_start),
                bytes: Vec::new(),
            },
            ExportFormat::StillJpeg => IncrementalEncoder::StillImage {
                as_jpeg: true,
                at_time: settings.snapshot_time.unwrap_or(range_start),
                bytes: Vec::new(),
            },
            ExportFormat::Mp4H264
            | ExportFormat::Mp4Hevc
            | ExportFormat::WebmVp9
            | ExportFormat::WebmVp8
            | ExportFormat::MovH264
            | ExportFormat::MovProRes
            | ExportFormat::MkvH264
            | ExportFormat::Mp3Audio
            | ExportFormat::FlacAudio => {
                let err = format!(
                    "{} requires desktop FFmpeg (or Browser MediaRecorder for MP4/WebM). Choose a pure-Rust format like AVI, Y4M, GIF, PNG/JPEG Sequence, WAV, or Still Snapshot.",
                    settings.format.label()
                );
                progress.set_error(err.clone());
                progress.set_status("Export failed.");
                progress.finished.store(true, Ordering::SeqCst);
                return Err(anyhow!(err));
            }
        };

        Ok(Self {
            project,
            cache,
            fonts,
            settings,
            progress,
            out_w,
            out_h,
            fps,
            range_start,
            total_frames,
            next_frame: 0,
            filename,
            encoder,
        })
    }

    /// Encodes frames for up to `budget_ms` milliseconds (at least 1 frame per call).
    /// Returns `Ok(None)` while still in progress, `Ok(Some(payload))` when finished (or empty payload if cancelled).
    pub fn step_for_ms(&mut self, budget_ms: u64) -> Result<Option<ExportedBytes>> {
        let slice_start = Instant::now();

        loop {
            if self.progress.is_cancelled() {
                self.progress.set_status("Export cancelled.");
                self.progress.finished.store(true, Ordering::SeqCst);
                return Ok(Some(ExportedBytes {
                    filename: self.filename.clone(),
                    mime_type: self.settings.format.mime_type(),
                    bytes: Vec::new(),
                }));
            }

            if self.next_frame >= self.total_frames {
                let res = self.finish();
                match &res {
                    Ok(payload) => {
                        self.progress.set_status(format!(
                            "Export complete: {} ({:.1} KB)",
                            payload.filename,
                            payload.bytes.len() as f64 / 1024.0
                        ));
                    }
                    Err(e) => {
                        self.progress.set_error(format!("{e:#}"));
                        self.progress.set_status("Export failed.");
                    }
                }
                self.progress.finished.store(true, Ordering::SeqCst);
                return res.map(Some);
            }

            let f_idx = self.next_frame;
            if let Err(e) = self.encode_single_frame(f_idx) {
                self.progress.set_error(format!("{e:#}"));
                self.progress.set_status("Export failed.");
                self.progress.finished.store(true, Ordering::SeqCst);
                return Err(e);
            }
            self.next_frame += 1;
            self.progress
                .current_frame
                .store(self.next_frame, Ordering::Relaxed);

            if slice_start.elapsed().as_millis() >= budget_ms as u128 {
                return Ok(None);
            }
        }
    }

    fn encode_single_frame(&mut self, f_idx: u64) -> Result<()> {
        let t = self.range_start + f_idx as f64 / self.fps;
        match &mut self.encoder {
            IncrementalEncoder::Avi {
                cursor,
                movi_start,
                include_audio,
                sample_rate,
                pcm16_audio,
                audio_frame_cursor,
                written_video_frames,
                index_entries,
                rgb_buf,
                jpeg_buf,
                ..
            } => {
                self.progress.set_status(format!(
                    "Rendering frame {}/{} ({}x{})...",
                    f_idx + 1,
                    self.total_frames,
                    self.out_w,
                    self.out_h
                ));
                let rgba = render_export_frame(
                    &self.project,
                    &self.cache,
                    &self.fonts,
                    &self.settings,
                    t,
                    self.out_w,
                    self.out_h,
                );
                for (i, px) in rgba.data.chunks_exact(4).enumerate() {
                    rgb_buf[i * 3] = px[0];
                    rgb_buf[i * 3 + 1] = px[1];
                    rgb_buf[i * 3 + 2] = px[2];
                }
                jpeg_buf.clear();
                {
                    let mut enc = JpegEncoder::new_with_quality(
                        Cursor::new(&mut *jpeg_buf),
                        self.settings.quality.clamp(10, 100),
                    );
                    enc.encode(
                        rgb_buf,
                        self.out_w,
                        self.out_h,
                        image::ExtendedColorType::Rgb8,
                    )?;
                }

                let chunk_offset = (cursor.stream_position()? - *movi_start) as u32;
                let chunk_len = jpeg_buf.len() as u32;
                cursor.write_all(b"00dc")?;
                cursor.write_all(&chunk_len.to_le_bytes())?;
                cursor.write_all(jpeg_buf)?;
                if chunk_len & 1 == 1 {
                    cursor.write_all(&[0u8])?;
                }
                index_entries.push((*b"00dc", 0x10, chunk_offset, chunk_len));
                *written_video_frames += 1;

                let total_audio_frames = pcm16_audio.len() / 2;
                if *include_audio && *audio_frame_cursor < total_audio_frames {
                    let target_audio_frame =
                        ((((f_idx + 1) as f64 / self.fps) * *sample_rate as f64).round() as usize)
                            .min(total_audio_frames);
                    if target_audio_frame > *audio_frame_cursor {
                        let slice = &pcm16_audio[*audio_frame_cursor * 2..target_audio_frame * 2];
                        let byte_len = (slice.len() * 2) as u32;
                        let a_off = (cursor.stream_position()? - *movi_start) as u32;
                        cursor.write_all(b"01wb")?;
                        cursor.write_all(&byte_len.to_le_bytes())?;
                        for &sample in slice {
                            cursor.write_all(&sample.to_le_bytes())?;
                        }
                        if byte_len & 1 == 1 {
                            cursor.write_all(&[0u8])?;
                        }
                        index_entries.push((*b"01wb", 0x10, a_off, byte_len));
                        *audio_frame_cursor = target_audio_frame;
                    }
                }
            }
            IncrementalEncoder::Gif { encoder, delay, .. } => {
                self.progress.set_status(format!(
                    "Encoding GIF frame {}/{}...",
                    f_idx + 1,
                    self.total_frames
                ));
                let rgba = render_export_frame(
                    &self.project,
                    &self.cache,
                    &self.fonts,
                    &self.settings,
                    t,
                    self.out_w,
                    self.out_h,
                );
                let img = RgbaImage::from_raw(self.out_w, self.out_h, rgba.data)
                    .ok_or_else(|| anyhow!("Invalid RGBA buffer size"))?;
                let gif_frame = Frame::from_parts(img, 0, 0, *delay);
                if let Some(enc) = encoder.as_mut() {
                    enc.encode_frame(gif_frame)?;
                }
            }
            IncrementalEncoder::Y4m { buf } => {
                self.progress.set_status(format!(
                    "Writing Y4M frame {}/{} ({}x{})...",
                    f_idx + 1,
                    self.total_frames,
                    self.out_w,
                    self.out_h
                ));
                let rgba = render_export_frame(
                    &self.project,
                    &self.cache,
                    &self.fonts,
                    &self.settings,
                    t,
                    self.out_w,
                    self.out_h,
                );
                buf.extend_from_slice(b"FRAME\n");
                buf.extend_from_slice(&rgba_to_yuv420p(&rgba));
            }
            IncrementalEncoder::ImageZip {
                zip,
                as_jpeg,
                rgb_buf,
                ..
            } => {
                let lbl = if *as_jpeg { "JPEG" } else { "PNG" };
                self.progress.set_status(format!(
                    "Encoding {lbl} frame {}/{} ({}x{})...",
                    f_idx + 1,
                    self.total_frames,
                    self.out_w,
                    self.out_h
                ));
                let rgba = render_export_frame(
                    &self.project,
                    &self.cache,
                    &self.fonts,
                    &self.settings,
                    t,
                    self.out_w,
                    self.out_h,
                );
                if *as_jpeg {
                    for (i, px) in rgba.data.chunks_exact(4).enumerate() {
                        rgb_buf[i * 3] = px[0];
                        rgb_buf[i * 3 + 1] = px[1];
                        rgb_buf[i * 3 + 2] = px[2];
                    }
                    let mut jpg_bytes = Vec::new();
                    {
                        let mut enc = JpegEncoder::new_with_quality(
                            Cursor::new(&mut jpg_bytes),
                            self.settings.quality.clamp(10, 100),
                        );
                        enc.encode(
                            rgb_buf,
                            self.out_w,
                            self.out_h,
                            image::ExtendedColorType::Rgb8,
                        )?;
                    }
                    zip.add_stored_file(&format!("frame_{:06}.jpg", f_idx + 1), &jpg_bytes);
                } else {
                    let img = RgbaImage::from_raw(self.out_w, self.out_h, rgba.data)
                        .ok_or_else(|| anyhow!("Invalid RGBA buffer size"))?;
                    let mut png_bytes = Vec::new();
                    img.write_to(&mut Cursor::new(&mut png_bytes), image::ImageFormat::Png)?;
                    zip.add_stored_file(&format!("frame_{:06}.png", f_idx + 1), &png_bytes);
                }
            }
            IncrementalEncoder::WavOnly { wav_bytes } => {
                self.progress.set_status("Mixing & encoding WAV audio...");
                let (rs, re) = export_time_range(&self.project, &self.settings);
                let dur = (re - rs).max(0.1);
                *wav_bytes = Some(encode_export_wav_bytes(
                    &self.project,
                    &self.cache,
                    &self.settings,
                    rs,
                    dur,
                )?);
            }
            IncrementalEncoder::StillImage {
                as_jpeg,
                at_time,
                bytes,
            } => {
                self.progress.set_status(format!(
                    "Rendering {}x{} still snapshot...",
                    self.out_w, self.out_h
                ));
                let rgba = render_export_frame(
                    &self.project,
                    &self.cache,
                    &self.fonts,
                    &self.settings,
                    *at_time,
                    self.out_w,
                    self.out_h,
                );
                bytes.clear();
                if *as_jpeg {
                    let mut rgb = vec![0u8; (self.out_w as usize) * (self.out_h as usize) * 3];
                    for (i, px) in rgba.data.chunks_exact(4).enumerate() {
                        rgb[i * 3] = px[0];
                        rgb[i * 3 + 1] = px[1];
                        rgb[i * 3 + 2] = px[2];
                    }
                    let mut enc = JpegEncoder::new_with_quality(
                        Cursor::new(&mut *bytes),
                        self.settings.quality.clamp(10, 100),
                    );
                    enc.encode(
                        &rgb,
                        self.out_w,
                        self.out_h,
                        image::ExtendedColorType::Rgb8,
                    )?;
                } else {
                    let img = RgbaImage::from_raw(self.out_w, self.out_h, rgba.data)
                        .ok_or_else(|| anyhow!("Invalid RGBA buffer size"))?;
                    img.write_to(&mut Cursor::new(&mut *bytes), image::ImageFormat::Png)?;
                }
            }
        }
        Ok(())
    }

    fn finish(&mut self) -> Result<ExportedBytes> {
        let bytes = match &mut self.encoder {
            IncrementalEncoder::Avi {
                cursor,
                riff_size_pos,
                avih_pos,
                vstrh_pos,
                astrh_len_pos,
                movi_size_pos,
                movi_start,
                usec_per_frame,
                fps_num,
                fps_den,
                streams_count,
                audio_frame_cursor,
                written_video_frames,
                index_entries,
                ..
            } => {
                let movi_end = cursor.stream_position()?;
                patch_u32(cursor, *movi_size_pos, (movi_end - *movi_start) as u32)?;

                cursor.write_all(b"idx1")?;
                let idx_bytes = (index_entries.len() * 16) as u32;
                cursor.write_all(&idx_bytes.to_le_bytes())?;
                for &(fourcc, flags, offset, size) in index_entries.iter() {
                    cursor.write_all(&fourcc)?;
                    cursor.write_all(&flags.to_le_bytes())?;
                    cursor.write_all(&offset.to_le_bytes())?;
                    cursor.write_all(&size.to_le_bytes())?;
                }

                let file_end = cursor.stream_position()?;
                patch_u32(cursor, *riff_size_pos, (file_end - 8) as u32)?;

                cursor.seek(SeekFrom::Start(*avih_pos))?;
                write_avih(
                    cursor,
                    *usec_per_frame,
                    *written_video_frames,
                    *streams_count,
                    self.out_w,
                    self.out_h,
                )?;
                cursor.seek(SeekFrom::Start(*vstrh_pos))?;
                write_video_strh(
                    cursor,
                    *fps_den,
                    *fps_num,
                    *written_video_frames,
                    self.out_w,
                    self.out_h,
                )?;
                if let Some(apos) = *astrh_len_pos {
                    patch_u32(cursor, apos, *audio_frame_cursor as u32)?;
                }
                cursor.flush()?;
                std::mem::take(cursor.get_mut())
            }
            IncrementalEncoder::Gif { encoder, out, .. } => {
                // Dropping GifEncoder flushes the GIF trailer byte (0x3B)
                drop(encoder.take());
                let mut guard = out.lock().map_err(|_| anyhow!("GIF buffer lock poisoned"))?;
                std::mem::take(&mut *guard)
            }
            IncrementalEncoder::Y4m { buf } => std::mem::take(buf),
            IncrementalEncoder::ImageZip {
                zip, include_audio, ..
            } => {
                if *include_audio {
                    self.progress.set_status("Mixing WAV audio for archive...");
                    let wav = encode_export_wav_bytes(
                        &self.project,
                        &self.cache,
                        &self.settings,
                        self.range_start,
                        self.total_frames as f64 / self.fps,
                    )?;
                    zip.add_stored_file("audio.wav", &wav);
                }
                if self.settings.export_subtitles_sidecar {
                    let cues = crate::subtitles::extract_subtitle_cues_from_project(&self.project);
                    if !cues.is_empty() {
                        let srt = crate::subtitles::format_srt(&cues);
                        zip.add_stored_file("subtitles.srt", srt.as_bytes());
                    }
                }
                zip.finish()
            }
            IncrementalEncoder::WavOnly { wav_bytes } => wav_bytes.take().unwrap_or_default(),
            IncrementalEncoder::StillImage { bytes, .. } => std::mem::take(bytes),
        };

        Ok(ExportedBytes {
            filename: self.filename.clone(),
            mime_type: self.settings.format.mime_type(),
            bytes,
        })
    }
}

struct SharedVecWriter(Arc<Mutex<Vec<u8>>>);

impl Write for SharedVecWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let mut guard = self
            .0
            .lock()
            .map_err(|_| std::io::Error::other("buffer lock poisoned"))?;
        guard.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Minimal pure-Rust ZIP (STORE method) writer for bundling PNG sequences + WAV in the browser.
struct ZipEntryMeta {
    name: Vec<u8>,
    crc32: u32,
    size: u32,
    local_header_offset: u32,
}

pub(crate) struct StoreZipWriter {
    buf: Vec<u8>,
    entries: Vec<ZipEntryMeta>,
}

impl StoreZipWriter {
    pub(crate) fn new() -> Self {
        Self {
            buf: Vec::with_capacity(64 * 1024),
            entries: Vec::new(),
        }
    }

    pub(crate) fn add_stored_file(&mut self, name: &str, data: &[u8]) {
        let name_bytes = name.as_bytes();
        let crc = crc32_ieee(data);
        let size = data.len() as u32;
        let offset = self.buf.len() as u32;

        // Local file header
        self.buf.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        self.buf.extend_from_slice(&20u16.to_le_bytes()); // version needed
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // flags
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // method = STORE
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // mod time
        self.buf.extend_from_slice(&0x5421u16.to_le_bytes()); // mod date
        self.buf.extend_from_slice(&crc.to_le_bytes());
        self.buf.extend_from_slice(&size.to_le_bytes());
        self.buf.extend_from_slice(&size.to_le_bytes());
        self.buf
            .extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // extra len
        self.buf.extend_from_slice(name_bytes);
        self.buf.extend_from_slice(data);

        self.entries.push(ZipEntryMeta {
            name: name_bytes.to_vec(),
            crc32: crc,
            size,
            local_header_offset: offset,
        });
    }

    pub(crate) fn finish(&mut self) -> Vec<u8> {
        let cd_offset = self.buf.len() as u32;
        for entry in &self.entries {
            self.buf.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
            self.buf.extend_from_slice(&20u16.to_le_bytes()); // version made by
            self.buf.extend_from_slice(&20u16.to_le_bytes()); // version needed
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // flags
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // method = STORE
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // mod time
            self.buf.extend_from_slice(&0x5421u16.to_le_bytes()); // mod date
            self.buf.extend_from_slice(&entry.crc32.to_le_bytes());
            self.buf.extend_from_slice(&entry.size.to_le_bytes());
            self.buf.extend_from_slice(&entry.size.to_le_bytes());
            self.buf
                .extend_from_slice(&(entry.name.len() as u16).to_le_bytes());
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // extra len
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // comment len
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // disk start
            self.buf.extend_from_slice(&0u16.to_le_bytes()); // internal attrs
            self.buf.extend_from_slice(&0u32.to_le_bytes()); // external attrs
            self.buf
                .extend_from_slice(&entry.local_header_offset.to_le_bytes());
            self.buf.extend_from_slice(&entry.name);
        }
        let cd_size = self.buf.len() as u32 - cd_offset;
        let count = self.entries.len() as u16;

        // End of central directory record
        self.buf.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // disk number
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // cd start disk
        self.buf.extend_from_slice(&count.to_le_bytes());
        self.buf.extend_from_slice(&count.to_le_bytes());
        self.buf.extend_from_slice(&cd_size.to_le_bytes());
        self.buf.extend_from_slice(&cd_offset.to_le_bytes());
        self.buf.extend_from_slice(&0u16.to_le_bytes()); // comment len

        std::mem::take(&mut self.buf)
    }
}

fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// Minimal pure-Rust ZIP (STORE method) reader used for unpacking `.rve.zip` project bundles.
pub(crate) fn read_store_zip(bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>> {
    let mut entries = Vec::new();
    let mut pos = 0usize;
    while pos + 30 <= bytes.len() {
        let sig = u32::from_le_bytes([bytes[pos], bytes[pos + 1], bytes[pos + 2], bytes[pos + 3]]);
        if sig == 0x0201_4b50 || sig == 0x0605_4b50 {
            break; // Reached central directory / EOCD
        }
        if sig != 0x0403_4b50 {
            return Err(anyhow!("Invalid ZIP local file header at byte {pos}"));
        }
        let method = u16::from_le_bytes([bytes[pos + 8], bytes[pos + 9]]);
        if method != 0 {
            return Err(anyhow!(
                "Unsupported ZIP compression method {method} (only STORE bundles are supported)"
            ));
        }
        let expected_crc = u32::from_le_bytes([
            bytes[pos + 14],
            bytes[pos + 15],
            bytes[pos + 16],
            bytes[pos + 17],
        ]);
        let comp_size = u32::from_le_bytes([
            bytes[pos + 18],
            bytes[pos + 19],
            bytes[pos + 20],
            bytes[pos + 21],
        ]) as usize;
        let name_len = u16::from_le_bytes([bytes[pos + 26], bytes[pos + 27]]) as usize;
        let extra_len = u16::from_le_bytes([bytes[pos + 28], bytes[pos + 29]]) as usize;
        let name_start = pos + 30;
        let data_start = name_start + name_len + extra_len;
        let data_end = data_start + comp_size;
        if data_end > bytes.len() {
            return Err(anyhow!("Truncated ZIP entry at byte {pos}"));
        }
        let name = String::from_utf8_lossy(&bytes[name_start..name_start + name_len]).to_string();
        let data = bytes[data_start..data_end].to_vec();
        if expected_crc != 0 && crc32_ieee(&data) != expected_crc {
            return Err(anyhow!("CRC32 mismatch for ZIP entry '{name}'"));
        }
        entries.push((name, data));
        pos = data_end;
    }
    if entries.is_empty() {
        return Err(anyhow!("ZIP archive contained no readable entries"));
    }
    Ok(entries)
}

/// Execution status of a queued batch export job.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ExportJobStatus {
    Pending,
    Running,
    Completed,
    Failed(String),
    Cancelled,
}

impl ExportJobStatus {
    pub fn label(&self) -> String {
        match self {
            Self::Pending => "Queued".to_string(),
            Self::Running => "Rendering...".to_string(),
            Self::Completed => "Done".to_string(),
            Self::Failed(e) => format!("Failed: {e}"),
            Self::Cancelled => "Cancelled".to_string(),
        }
    }
}

/// A single configured render job inside an `ExportQueue`.
#[derive(Debug, Clone)]
pub struct ExportQueueJob {
    pub id: u64,
    pub label: String,
    pub settings: ExportSettings,
    pub status: ExportJobStatus,
}

/// Multi-job sequential batch export queue (e.g., render 16:9 1080p + 9:16 Vertical + GIF variants).
#[derive(Debug, Default)]
pub struct ExportQueue {
    pub jobs: Vec<ExportQueueJob>,
    pub active_job_idx: Option<usize>,
    next_id: u64,
}

impl ExportQueue {
    pub fn new() -> Self {
        Self {
            jobs: Vec::new(),
            active_job_idx: None,
            next_id: 1,
        }
    }

    pub fn push(&mut self, label: impl Into<String>, settings: ExportSettings) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        self.jobs.push(ExportQueueJob {
            id,
            label: label.into(),
            settings,
            status: ExportJobStatus::Pending,
        });
        id
    }

    pub fn remove(&mut self, id: u64) -> bool {
        if let Some(pos) = self.jobs.iter().position(|j| j.id == id) {
            if self.active_job_idx == Some(pos) {
                return false;
            }
            self.jobs.remove(pos);
            if let Some(active) = self.active_job_idx {
                if pos < active {
                    self.active_job_idx = Some(active - 1);
                }
            }
            true
        } else {
            false
        }
    }

    pub fn next_pending_index(&self) -> Option<usize> {
        self.jobs
            .iter()
            .position(|j| j.status == ExportJobStatus::Pending)
    }

    pub fn clear_finished(&mut self) {
        if self.active_job_idx.is_some() {
            return;
        }
        self.jobs.retain(|j| {
            matches!(j.status, ExportJobStatus::Pending | ExportJobStatus::Running)
        });
    }

    pub fn has_pending(&self) -> bool {
        self.next_pending_index().is_some()
    }
}

/// Parses a CLI `--format` string or file extension into an `ExportFormat`.
pub fn parse_export_format_str(spec: &str) -> Option<ExportFormat> {
    match spec.trim().to_ascii_lowercase().as_str() {
        "mp4" | "h264" | "mp4-h264" => Some(ExportFormat::Mp4H264),
        "hevc" | "h265" | "mp4-hevc" | "mp4-h265" => Some(ExportFormat::Mp4Hevc),
        "webm" | "vp9" | "webm-vp9" => Some(ExportFormat::WebmVp9),
        "vp8" | "webm-vp8" => Some(ExportFormat::WebmVp8),
        "mov" | "mov-h264" => Some(ExportFormat::MovH264),
        "prores" | "mov-prores" => Some(ExportFormat::MovProRes),
        "mkv" | "matroska" | "mkv-h264" => Some(ExportFormat::MkvH264),
        "avi" | "mjpeg" => Some(ExportFormat::AviMjpeg),
        "y4m" | "yuv4mpeg2" => Some(ExportFormat::Y4mRaw),
        "gif" => Some(ExportFormat::AnimatedGif),
        "png" | "png-seq" | "png-sequence" => Some(ExportFormat::PngSequence),
        "jpg" | "jpeg" | "jpg-seq" | "jpeg-sequence" => Some(ExportFormat::JpegSequence),
        "wav" => Some(ExportFormat::WavAudio),
        "mp3" => Some(ExportFormat::Mp3Audio),
        "flac" => Some(ExportFormat::FlacAudio),
        "still-png" | "snapshot-png" => Some(ExportFormat::StillPng),
        "still-jpg" | "still-jpeg" | "snapshot-jpg" => Some(ExportFormat::StillJpeg),
        _ => None,
    }
}

/// Loads a saved `.rve.json` project or `.rve.zip` project bundle from disk and renders it headlessly
/// with full `ExportSettings` customization.
#[cfg(not(target_arch = "wasm32"))]
pub fn render_project_file_with_settings(
    project_path: &Path,
    mut settings: ExportSettings,
    width_override: Option<u32>,
    height_override: Option<u32>,
    fps_override: Option<f64>,
) -> Result<()> {
    let raw = fs::read(project_path)
        .with_context(|| format!("Failed to read project file {}", project_path.display()))?;
    let (project, cache) = if raw.len() >= 4 && &raw[0..4] == b"PK\x03\x04" {
        crate::media::import_project_bundle_bytes(&raw)?
    } else {
        let proj = Project::from_json_bytes(&raw)?;
        let mut cache = MediaCache::new();
        for asset in &proj.assets {
            let _ = cache.load_asset_into_cache(asset);
        }
        (proj, cache)
    };

    settings.width = width_override.unwrap_or(project.width).max(16);
    settings.height = height_override.unwrap_or(project.height).max(16);
    settings.fps = fps_override.unwrap_or(project.fps).clamp(1.0, 120.0);

    let fonts = FontRegistry::new();
    let (start_t, end_t) = export_time_range(&project, &settings);
    let total = (((end_t - start_t).max(0.1) * settings.fps).ceil() as u64).max(1);
    let progress = ExportProgress::new(total, settings.output_path.clone());
    export_project_sync(&project, &cache, &fonts, &settings, &progress)
}

/// Loads a saved `.rve.json` project or `.rve.zip` project bundle from disk and renders it headlessly.
#[cfg(not(target_arch = "wasm32"))]
pub fn render_project_file_headless(
    project_path: &Path,
    output_path: &Path,
    width_override: Option<u32>,
    height_override: Option<u32>,
    fps_override: Option<f64>,
    quality: u8,
    include_audio: bool,
    work_area_only: bool,
) -> Result<()> {
    let ext = output_path
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("avi");
    let format = parse_export_format_str(ext).unwrap_or(ExportFormat::AviMjpeg);
    let settings = ExportSettings {
        format,
        quality: quality.clamp(1, 100),
        include_audio,
        export_work_area_only: work_area_only,
        output_path: output_path.to_path_buf(),
        ..ExportSettings::default()
    };
    render_project_file_with_settings(
        project_path,
        settings,
        width_override,
        height_override,
        fps_override,
    )
}
