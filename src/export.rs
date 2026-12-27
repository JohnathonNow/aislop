use crate::audio::{f32_to_pcm16, mix_audio_range};
use crate::compositor::{render_frame, FontRegistry};
use crate::media::MediaCache;
use crate::model::{ExportFormat, ExportSettings, Project};
use anyhow::{anyhow, Context, Result};
use image::codecs::gif::{GifEncoder, Repeat};
use image::codecs::jpeg::JpegEncoder;
use image::{Delay, Frame, RgbaImage};
use std::fs::{self, File};
use std::io::{BufWriter, Cursor, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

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

/// Runs a complete project export synchronously (typically called from a worker thread or CLI).
pub fn export_project_sync(
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    settings: &ExportSettings,
    progress: &ExportProgress,
) -> Result<()> {
    let duration = project.total_duration().max(0.5);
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
            total_frames,
            progress,
        ),
        ExportFormat::PngSequence => export_png_sequence(
            project,
            cache,
            fonts,
            settings,
            out_w,
            out_h,
            fps,
            total_frames,
            progress,
        ),
        ExportFormat::Mp4H264 | ExportFormat::WebmVp9 | ExportFormat::MovH264 => {
            export_via_ffmpeg(
                project,
                cache,
                fonts,
                settings,
                out_w,
                out_h,
                fps,
                total_frames,
                progress,
            )
        }
    };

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

fn export_avi_mjpeg(
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    settings: &ExportSettings,
    out_w: u32,
    out_h: u32,
    fps: f64,
    total_frames: u64,
    progress: &ExportProgress,
) -> Result<()> {
    let sample_rate = project.sample_rate.max(8000);
    let include_audio = settings.include_audio;
    let duration = total_frames as f64 / fps;

    // Pre-mix full audio track if audio is enabled
    let pcm16_audio: Vec<i16> = if include_audio {
        progress.set_status("Mixing multi-track audio...");
        let total_audio_frames = (duration * sample_rate as f64).ceil() as usize;
        let mixed = mix_audio_range(project, cache, 0.0, total_audio_frames, sample_rate);
        f32_to_pcm16(&mixed)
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

    for f_idx in 0..total_frames {
        if progress.is_cancelled() {
            break;
        }
        let t = f_idx as f64 / fps;
        progress.set_status(format!(
            "Rendering frame {}/{} ({}x{})...",
            f_idx + 1,
            total_frames,
            out_w,
            out_h
        ));

        let rgba = render_frame(project, cache, fonts, t, out_w, out_h);

        // Convert RGBA -> RGB for JPEG encoding
        for (i, px) in rgba.data.chunks_exact(4).enumerate() {
            rgb_buf[i * 3] = px[0];
            rgb_buf[i * 3 + 1] = px[1];
            rgb_buf[i * 3 + 2] = px[2];
        }

        jpeg_buf.clear();
        {
            let mut enc = JpegEncoder::new_with_quality(Cursor::new(&mut jpeg_buf), settings.quality.clamp(10, 100));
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
            let target_audio_frame = ((((f_idx + 1) as f64 / fps) * sample_rate as f64).round()
                as usize)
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

        progress.current_frame.store(f_idx + 1, Ordering::Relaxed);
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

fn export_animated_gif(
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    settings: &ExportSettings,
    out_w: u32,
    out_h: u32,
    fps: f64,
    total_frames: u64,
    progress: &ExportProgress,
) -> Result<()> {
    let file = File::create(&settings.output_path)?;
    let mut encoder = GifEncoder::new_with_speed(BufWriter::new(file), 10);
    encoder.set_repeat(Repeat::Infinite)?;

    let delay_ms = (1000.0 / fps.clamp(1.0, 50.0)).round() as u32;
    let delay = Delay::from_numer_denom_ms(delay_ms.max(20), 1);

    for f_idx in 0..total_frames {
        if progress.is_cancelled() {
            break;
        }
        progress.set_status(format!("Encoding GIF frame {}/{}...", f_idx + 1, total_frames));
        let t = f_idx as f64 / fps;
        let rgba = render_frame(project, cache, fonts, t, out_w, out_h);
        let img = RgbaImage::from_raw(out_w, out_h, rgba.data)
            .ok_or_else(|| anyhow!("Invalid RGBA buffer size"))?;
        let gif_frame = Frame::from_parts(img, 0, 0, delay);
        encoder.encode_frame(gif_frame)?;
        progress.current_frame.store(f_idx + 1, Ordering::Relaxed);
    }

    Ok(())
}

fn export_png_sequence(
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    settings: &ExportSettings,
    out_w: u32,
    out_h: u32,
    fps: f64,
    total_frames: u64,
    progress: &ExportProgress,
) -> Result<()> {
    let out_dir = if settings.output_path.extension().is_some() {
        settings.output_path.with_extension("")
    } else {
        settings.output_path.clone()
    };
    fs::create_dir_all(&out_dir)?;

    for f_idx in 0..total_frames {
        if progress.is_cancelled() {
            break;
        }
        progress.set_status(format!(
            "Writing PNG frame {}/{} ({}x{})...",
            f_idx + 1,
            total_frames,
            out_w,
            out_h
        ));
        let t = f_idx as f64 / fps;
        let rgba = render_frame(project, cache, fonts, t, out_w, out_h);
        let img = RgbaImage::from_raw(out_w, out_h, rgba.data)
            .ok_or_else(|| anyhow!("Invalid RGBA buffer"))?;
        let frame_path = out_dir.join(format!("frame_{:06}.png", f_idx + 1));
        img.save(&frame_path)?;
        progress.current_frame.store(f_idx + 1, Ordering::Relaxed);
    }

    if settings.include_audio && !progress.is_cancelled() {
        let wav_path = out_dir.join("audio.wav");
        write_mixed_wav(project, cache, total_frames as f64 / fps, &wav_path)?;
    }

    Ok(())
}

fn export_via_ffmpeg(
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    settings: &ExportSettings,
    out_w: u32,
    out_h: u32,
    fps: f64,
    total_frames: u64,
    progress: &ExportProgress,
) -> Result<()> {
    let ffmpeg = cache.ffmpeg_path.as_ref().ok_or_else(|| {
        anyhow!(
            "FFmpeg was not found in PATH. Install FFmpeg to export {}, or choose built-in AVI (MJPEG + PCM), Animated GIF, or PNG Sequence.",
            settings.format.label()
        )
    })?;

    let temp_wav = if settings.include_audio {
        let p = std::env::temp_dir().join(format!(
            "rve_export_audio_{}.wav",
            std::process::id()
        ));
        progress.set_status("Mixing audio track for FFmpeg...");
        write_mixed_wav(project, cache, total_frames as f64 / fps, &p)?;
        Some(p)
    } else {
        None
    };

    // Map quality 1..=100 -> CRF 38..=14
    let crf = (38.0 - (settings.quality.clamp(1, 100) as f32 / 100.0) * 24.0).round() as u32;
    let size_arg = format!("{out_w}x{out_h}");
    let fps_arg = format!("{fps:.3}");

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
            cmd.args([
                "-c:v",
                "libx264",
                "-preset",
                "medium",
                "-crf",
                &crf.to_string(),
                "-pix_fmt",
                "yuv420p",
                "-movflags",
                "+faststart",
            ]);
            if temp_wav.is_some() {
                cmd.args(["-c:a", "aac", "-b:a", "192k", "-shortest"]);
            }
        }
        ExportFormat::WebmVp9 => {
            cmd.args([
                "-c:v",
                "libvpx-vp9",
                "-crf",
                &crf.to_string(),
                "-b:v",
                "0",
                "-pix_fmt",
                "yuv420p",
            ]);
            if temp_wav.is_some() {
                cmd.args(["-c:a", "libopus", "-b:a", "160k", "-shortest"]);
            }
        }
        ExportFormat::MovH264 => {
            cmd.args([
                "-c:v",
                "libx264",
                "-crf",
                &crf.to_string(),
                "-pix_fmt",
                "yuv420p",
            ]);
            if temp_wav.is_some() {
                cmd.args(["-c:a", "aac", "-b:a", "192k", "-shortest"]);
            }
        }
        _ => {}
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
    for f_idx in 0..total_frames {
        if progress.is_cancelled() {
            break;
        }
        progress.set_status(format!(
            "Encoding via FFmpeg: frame {}/{} ({}x{})...",
            f_idx + 1,
            total_frames,
            out_w,
            out_h
        ));
        let t = f_idx as f64 / fps;
        let rgba = render_frame(project, cache, fonts, t, out_w, out_h);
        if let Err(e) = stdin.write_all(&rgba.data) {
            pipe_err = Some(e.into());
            break;
        }
        progress.current_frame.store(f_idx + 1, Ordering::Relaxed);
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

pub fn write_mixed_wav(
    project: &Project,
    cache: &MediaCache,
    duration: f64,
    wav_path: &Path,
) -> Result<()> {
    let sr = project.sample_rate.max(8000);
    let total_frames = (duration * sr as f64).ceil() as usize;
    let mixed = mix_audio_range(project, cache, 0.0, total_frames, sr);
    let pcm16 = f32_to_pcm16(&mixed);

    let spec = hound::WavSpec {
        channels: 2,
        sample_rate: sr,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut writer = hound::WavWriter::create(wav_path, spec)?;
    for sample in pcm16 {
        writer.write_sample(sample)?;
    }
    writer.finalize()?;
    Ok(())
}
