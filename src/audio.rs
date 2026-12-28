use crate::media::{AudioBuffer, MediaCache};
use crate::model::{
    AudioEffects, AudioProperties, ClipContent, ClipId, Easing, Project, Track, TrackId,
};
#[cfg(not(target_arch = "wasm32"))]
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
#[cfg(not(target_arch = "wasm32"))]
use std::thread::{self, JoinHandle};

/// Live stereo peak & RMS meter snapshot (`0.0..=1.0`).
#[derive(Debug, Clone, Copy, Default)]
pub struct StereoPeakMeter {
    pub peak_l: f32,
    pub peak_r: f32,
    pub rms_l: f32,
    pub rms_r: f32,
}

/// Computes stereo peak and RMS levels from interleaved stereo f32 PCM samples.
pub fn compute_audio_levels(samples: &[f32]) -> StereoPeakMeter {
    let frames = samples.len() / 2;
    if frames == 0 {
        return StereoPeakMeter::default();
    }
    let mut peak_l = 0.0_f32;
    let mut peak_r = 0.0_f32;
    let mut sum_l = 0.0_f32;
    let mut sum_r = 0.0_f32;
    for chunk in samples.chunks_exact(2) {
        let l = chunk[0].abs();
        let r = chunk[1].abs();
        peak_l = peak_l.max(l);
        peak_r = peak_r.max(r);
        sum_l += l * l;
        sum_r += r * r;
    }
    StereoPeakMeter {
        peak_l: peak_l.min(1.0),
        peak_r: peak_r.min(1.0),
        rms_l: (sum_l / frames as f32).sqrt().min(1.0),
        rms_r: (sum_r / frames as f32).sqrt().min(1.0),
    }
}

/// Simple biquad filter state for stereo 3-band EQ.
#[derive(Clone, Copy)]
struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: [f32; 2],
    x2: [f32; 2],
    y1: [f32; 2],
    y2: [f32; 2],
}

impl Biquad {
    fn low_shelf(sample_rate: f32, freq: f32, gain_db: f32) -> Self {
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = std::f32::consts::TAU * (freq / sample_rate).clamp(0.001, 0.45);
        let cos_w = w0.cos();
        let sin_w = w0.sin();
        let alpha = sin_w * 0.5 * std::f32::consts::SQRT_2;
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        let b0 = a * ((a + 1.0) - (a - 1.0) * cos_w + two_sqrt_a_alpha);
        let b1 = 2.0 * a * ((a - 1.0) - (a + 1.0) * cos_w);
        let b2 = a * ((a + 1.0) - (a - 1.0) * cos_w - two_sqrt_a_alpha);
        let a0 = (a + 1.0) + (a - 1.0) * cos_w + two_sqrt_a_alpha;
        let a1 = -2.0 * ((a - 1.0) + (a + 1.0) * cos_w);
        let a2 = (a + 1.0) + (a - 1.0) * cos_w - two_sqrt_a_alpha;
        Self::from_raw(b0, b1, b2, a0, a1, a2)
    }

    fn peaking(sample_rate: f32, freq: f32, q: f32, gain_db: f32) -> Self {
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = std::f32::consts::TAU * (freq / sample_rate).clamp(0.001, 0.45);
        let cos_w = w0.cos();
        let sin_w = w0.sin();
        let alpha = sin_w / (2.0 * q.max(0.1));
        let b0 = 1.0 + alpha * a;
        let b1 = -2.0 * cos_w;
        let b2 = 1.0 - alpha * a;
        let a0 = 1.0 + alpha / a;
        let a1 = -2.0 * cos_w;
        let a2 = 1.0 - alpha / a;
        Self::from_raw(b0, b1, b2, a0, a1, a2)
    }

    fn high_shelf(sample_rate: f32, freq: f32, gain_db: f32) -> Self {
        let a = 10.0_f32.powf(gain_db / 40.0);
        let w0 = std::f32::consts::TAU * (freq / sample_rate).clamp(0.001, 0.45);
        let cos_w = w0.cos();
        let sin_w = w0.sin();
        let alpha = sin_w * 0.5 * std::f32::consts::SQRT_2;
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        let b0 = a * ((a + 1.0) + (a - 1.0) * cos_w + two_sqrt_a_alpha);
        let b1 = -2.0 * a * ((a - 1.0) + (a + 1.0) * cos_w);
        let b2 = a * ((a + 1.0) + (a - 1.0) * cos_w - two_sqrt_a_alpha);
        let a0 = (a + 1.0) - (a - 1.0) * cos_w + two_sqrt_a_alpha;
        let a1 = 2.0 * ((a - 1.0) - (a + 1.0) * cos_w);
        let a2 = (a + 1.0) - (a - 1.0) * cos_w - two_sqrt_a_alpha;
        Self::from_raw(b0, b1, b2, a0, a1, a2)
    }

    fn from_raw(b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) -> Self {
        let inv = 1.0 / a0.max(1e-6);
        Self {
            b0: b0 * inv,
            b1: b1 * inv,
            b2: b2 * inv,
            a1: a1 * inv,
            a2: a2 * inv,
            x1: [0.0; 2],
            x2: [0.0; 2],
            y1: [0.0; 2],
            y2: [0.0; 2],
        }
    }

    #[inline]
    fn process(&mut self, ch: usize, x: f32) -> f32 {
        let y = self.b0 * x + self.b1 * self.x1[ch] + self.b2 * self.x2[ch]
            - self.a1 * self.y1[ch]
            - self.a2 * self.y2[ch];
        self.x2[ch] = self.x1[ch];
        self.x1[ch] = x;
        self.y2[ch] = self.y1[ch];
        self.y1[ch] = y;
        y
    }
}

fn apply_audio_effects_inplace(buf: &mut [f32], sample_rate: u32, fx: &AudioEffects) {
    if !fx.is_active() || buf.len() < 2 {
        return;
    }
    let sr = sample_rate.max(8000) as f32;
    let mut low = (fx.eq_low_db.abs() > 0.05).then(|| Biquad::low_shelf(sr, 200.0, fx.eq_low_db));
    let mut mid =
        (fx.eq_mid_db.abs() > 0.05).then(|| Biquad::peaking(sr, 1000.0, 1.0, fx.eq_mid_db));
    let mut high =
        (fx.eq_high_db.abs() > 0.05).then(|| Biquad::high_shelf(sr, 4000.0, fx.eq_high_db));

    let gate_active = fx.noise_gate_db > -85.0;
    let gate_thresh = 10.0_f32.powf(fx.noise_gate_db / 20.0);
    let comp_active = fx.comp_ratio > 1.05;
    let comp_thresh = 10.0_f32.powf(fx.comp_threshold_db / 20.0);
    let comp_ratio = fx.comp_ratio.clamp(1.0, 20.0);

    let mut env = 0.0_f32;
    let mut gate_gain = 1.0_f32;
    let attack = (-1.0 / (0.005 * sr)).exp();
    let release = (-1.0 / (0.060 * sr)).exp();

    for frame in buf.chunks_exact_mut(2) {
        let mut l = frame[0];
        let mut r = frame[1];

        if let Some(f) = &mut low {
            l = f.process(0, l);
            r = f.process(1, r);
        }
        if let Some(f) = &mut mid {
            l = f.process(0, l);
            r = f.process(1, r);
        }
        if let Some(f) = &mut high {
            l = f.process(0, l);
            r = f.process(1, r);
        }

        if gate_active || comp_active {
            let level = l.abs().max(r.abs());
            let coeff = if level > env { attack } else { release };
            env = coeff * env + (1.0 - coeff) * level;

            let mut dyn_gain = 1.0_f32;
            if gate_active {
                let target = if env < gate_thresh { 0.0 } else { 1.0 };
                let g_coeff = if target > gate_gain { attack } else { release };
                gate_gain = g_coeff * gate_gain + (1.0 - g_coeff) * target;
                dyn_gain *= gate_gain;
            }
            if comp_active && env > comp_thresh && env > 1e-6 {
                let env_db = 20.0 * env.log10();
                let over_db = env_db - fx.comp_threshold_db;
                let reduced_db = over_db - over_db / comp_ratio;
                dyn_gain *= 10.0_f32.powf(-reduced_db / 20.0);
            }
            l *= dyn_gain;
            r *= dyn_gain;
        }

        frame[0] = l;
        frame[1] = r;
    }
}

/// Mixes all active audio clips (and audio from video & compound clips) in `[start_time, start_time + num_frames/sample_rate)`.
/// Honors clip speed/speed-ramps, reverse playback, freeze-frames, equal-power overlap crossfades,
/// audio volume/pan keyframes, fades, and per-clip EQ/gate/compressor.
/// Returns interleaved stereo f32 samples (length = `num_frames * 2`).
pub fn mix_audio_range(
    project: &Project,
    cache: &MediaCache,
    start_time: f64,
    num_frames: usize,
    sample_rate: u32,
) -> Vec<f32> {
    let mut out = vec![0.0_f32; num_frames * 2];
    if num_frames == 0 || sample_rate == 0 {
        return out;
    }

    mix_tracks_into(
        &mut out,
        &project.tracks,
        project,
        cache,
        start_time,
        num_frames,
        sample_rate,
        0,
    );

    // Soft-clipping limiter to prevent harsh digital wrap-around
    for s in &mut out {
        if *s > 1.0 || *s < -1.0 {
            *s = s.tanh();
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn mix_tracks_into(
    out: &mut [f32],
    tracks: &[Track],
    project: &Project,
    cache: &MediaCache,
    start_time: f64,
    num_frames: usize,
    sample_rate: u32,
    depth: usize,
) {
    if depth > 6 {
        return;
    }
    let dt = 1.0 / sample_rate as f64;
    let end_time = start_time + num_frames as f64 * dt;

    for track in tracks {
        if project.is_track_effectively_muted(track) {
            continue;
        }
        for (clip_idx, clip) in track.clips.iter().enumerate() {
            if clip.end_time() <= start_time || clip.start_time >= end_time {
                continue;
            }
            // Frozen video frames have silent audio
            if clip.freeze_frame.is_some() {
                continue;
            }

            // Recursive audio mixing for Compound Clips
            if let ClipContent::Compound(data) = &clip.content {
                let first_frame = ((clip.start_time - start_time).max(0.0) * sample_rate as f64)
                    .floor() as usize;
                let last_frame = (((clip.end_time() - start_time).max(0.0) * sample_rate as f64)
                    .ceil() as usize)
                    .min(num_frames);
                if first_frame >= last_frame {
                    continue;
                }
                let nested_frames = last_frame - first_frame;
                let nested_start_t = clip.source_time_at(
                    start_time + first_frame as f64 * dt,
                    data.internal_duration,
                );
                // If constant 1x forward speed, mix nested chunk directly for full fidelity
                if !clip.reverse
                    && clip.speed_keyframes.is_empty()
                    && (clip.playback_rate - 1.0).abs() < 1e-3
                {
                    let mut nested_buf = vec![0.0_f32; nested_frames * 2];
                    mix_tracks_into(
                        &mut nested_buf,
                        &data.tracks,
                        project,
                        cache,
                        nested_start_t,
                        nested_frames,
                        sample_rate,
                        depth + 1,
                    );
                    for i in first_frame..last_frame {
                        let k = (i - first_frame) * 2;
                        out[i * 2] += nested_buf[k];
                        out[i * 2 + 1] += nested_buf[k + 1];
                    }
                } else {
                    // Resample nested compound mix when speed-ramped or reversed
                    let span_secs = data.internal_duration.max(0.1);
                    let total_nested = ((span_secs * sample_rate as f64).ceil() as usize).min(sample_rate as usize * 120);
                    let mut full_nested = vec![0.0_f32; total_nested * 2];
                    mix_tracks_into(
                        &mut full_nested,
                        &data.tracks,
                        project,
                        cache,
                        0.0,
                        total_nested,
                        sample_rate,
                        depth + 1,
                    );
                    let temp_buf = AudioBuffer::new(sample_rate, 2, full_nested);
                    for i in first_frame..last_frame {
                        let t = start_time + i as f64 * dt;
                        let src_t = clip.source_time_at(t, data.internal_duration);
                        let (sl, sr) = temp_buf.sample_stereo(src_t);
                        out[i * 2] += sl;
                        out[i * 2 + 1] += sr;
                    }
                }
                continue;
            }

            let (asset_id, audio_props): (u64, &AudioProperties) = match &clip.content {
                ClipContent::Audio { asset_id, audio } => (*asset_id, audio),
                ClipContent::Video { asset_id, audio } => (*asset_id, audio),
                _ => continue,
            };
            if !audio_props.has_nonzero_volume() {
                continue;
            }
            let Some(buf) = cache.audio.get(&asset_id) else {
                continue;
            };
            let asset_dur = buf.duration();

            let first_frame = ((clip.start_time - start_time).max(0.0) * sample_rate as f64)
                .floor() as usize;
            let last_frame = (((clip.end_time() - start_time).max(0.0) * sample_rate as f64)
                .ceil() as usize)
                .min(num_frames);
            if first_frame >= last_frame {
                continue;
            }

            // Detect equal-power crossfade overlap regions with neighboring same-track audio clips
            let mut xfade_in_dur = 0.0_f64;
            let mut xfade_out_dur = 0.0_f64;
            if audio_props.auto_crossfade {
                for (other_idx, other) in track.clips.iter().enumerate() {
                    if other_idx == clip_idx || !other.has_audio() || other.freeze_frame.is_some() {
                        continue;
                    }
                    // Other clip overlaps our start => we fade in across the overlap
                    if other.start_time < clip.start_time && other.end_time() > clip.start_time {
                        let ov = (other.end_time().min(clip.end_time()) - clip.start_time).max(0.0);
                        xfade_in_dur = xfade_in_dur.max(ov);
                    }
                    // Other clip overlaps our end => we fade out across the overlap
                    if other.start_time > clip.start_time && other.start_time < clip.end_time() {
                        let ov = (clip.end_time() - other.start_time).max(0.0);
                        xfade_out_dur = xfade_out_dur.max(ov);
                    }
                }
            }

            let has_fx = audio_props.effects.is_active();
            let mut clip_buf = if has_fx {
                vec![0.0_f32; (last_frame - first_frame) * 2]
            } else {
                Vec::new()
            };

            for i in first_frame..last_frame {
                let t = start_time + i as f64 * dt;
                let local_t = t - clip.start_time;
                if local_t < 0.0 || local_t >= clip.duration {
                    continue;
                }
                let (vol, pan) = audio_props.evaluate_volume_pan(local_t);
                if vol <= 0.0001 {
                    continue;
                }
                let gain_l = vol * (1.0 - pan.max(0.0));
                let gain_r = vol * (1.0 + pan.min(0.0));

                let mut env = 1.0_f32;
                if audio_props.fade_in > 0.001 && local_t < audio_props.fade_in {
                    env *= (local_t / audio_props.fade_in) as f32;
                }
                let rem = clip.duration - local_t;
                if audio_props.fade_out > 0.001 && rem < audio_props.fade_out {
                    env *= (rem / audio_props.fade_out) as f32;
                }
                // Equal-power crossfade curves (sin / cos quarter-wave)
                if xfade_in_dur > 0.005 && local_t < xfade_in_dur {
                    let p = (local_t / xfade_in_dur).clamp(0.0, 1.0) as f32;
                    env *= (p * std::f32::consts::FRAC_PI_2).sin();
                }
                if xfade_out_dur > 0.005 && rem < xfade_out_dur {
                    let p = (rem / xfade_out_dur).clamp(0.0, 1.0) as f32;
                    env *= (p * std::f32::consts::FRAC_PI_2).sin();
                }

                let src_t = clip.source_time_at(t, asset_dur);
                let (sl, sr) = buf.sample_stereo(src_t);
                let out_l = sl * gain_l * env;
                let out_r = sr * gain_r * env;
                if has_fx {
                    let k = (i - first_frame) * 2;
                    clip_buf[k] = out_l;
                    clip_buf[k + 1] = out_r;
                } else {
                    out[i * 2] += out_l;
                    out[i * 2 + 1] += out_r;
                }
            }

            if has_fx {
                apply_audio_effects_inplace(&mut clip_buf, sample_rate, &audio_props.effects);
                for i in first_frame..last_frame {
                    let k = (i - first_frame) * 2;
                    out[i * 2] += clip_buf[k];
                    out[i * 2 + 1] += clip_buf[k + 1];
                }
            }
        }
    }
}

/// Converts interleaved stereo f32 samples in [-1, 1] into interleaved stereo i16 PCM.
pub fn f32_to_pcm16(samples: &[f32]) -> Vec<i16> {
    samples
        .iter()
        .map(|&s| (s.clamp(-1.0, 1.0) * 32767.0) as i16)
        .collect()
}

/// Cross-platform background audio preview player.
/// On Linux/Windows: dynamically loads PulseAudio / ALSA / WinMM with zero C `-dev` libraries
/// and streams audio in small chunks while updating a live stereo VU meter.
/// On WebAssembly: plays stereo preview audio through the browser's Web Audio API.
#[cfg(not(target_arch = "wasm32"))]
pub struct LiveAudioPlayer {
    stop_flag: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    levels: Arc<Mutex<StereoPeakMeter>>,
    pub backend_name: String,
}

#[cfg(not(target_arch = "wasm32"))]
impl Default for LiveAudioPlayer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl LiveAudioPlayer {
    pub fn new() -> Self {
        Self {
            stop_flag: Arc::new(AtomicBool::new(false)),
            handle: None,
            levels: Arc::new(Mutex::new(StereoPeakMeter::default())),
            backend_name: detect_audio_backend(),
        }
    }

    pub fn levels(&self) -> StereoPeakMeter {
        self.levels.lock().map(|g| *g).unwrap_or_default()
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
        if let Ok(mut g) = self.levels.lock() {
            *g = StereoPeakMeter::default();
        }
    }

    /// Streams audio incrementally in small chunks (~60ms) directly from the project and media cache,
    /// avoiding upfront full-timeline allocations on every seek/play while updating live VU levels.
    pub fn play_streaming(
        &mut self,
        project: Project,
        cache: Arc<MediaCache>,
        start_time: f64,
        end_time: f64,
        sample_rate: u32,
        master_volume: f32,
        loop_range: Option<(f64, f64)>,
    ) {
        self.stop();
        if master_volume <= 0.001 || sample_rate == 0 || end_time <= start_time + 0.01 {
            return;
        }
        let stop_flag = Arc::new(AtomicBool::new(false));
        self.stop_flag = stop_flag.clone();
        let levels = self.levels.clone();
        let handle = thread::spawn(move || {
            stream_project_audio(
                &project,
                &cache,
                start_time,
                end_time,
                sample_rate,
                master_volume,
                loop_range,
                &stop_flag,
                &levels,
            );
            if let Ok(mut g) = levels.lock() {
                *g = StereoPeakMeter::default();
            }
        });
        self.handle = Some(handle);
    }

    /// Starts streaming pre-mixed stereo f32 PCM samples from the current playhead.
    pub fn play_pcm(&mut self, stereo_f32: Vec<f32>, sample_rate: u32, master_volume: f32) {
        self.stop();
        if stereo_f32.is_empty() || master_volume <= 0.001 {
            return;
        }
        let scaled: Vec<f32> = stereo_f32
            .into_iter()
            .map(|s| (s * master_volume).clamp(-1.0, 1.0))
            .collect();
        let pcm16: Vec<i16> = scaled.iter().map(|&s| (s * 32767.0) as i16).collect();
        let stop_flag = Arc::new(AtomicBool::new(false));
        self.stop_flag = stop_flag.clone();
        let levels = self.levels.clone();
        let handle = thread::spawn(move || {
            if let Ok(mut g) = levels.lock() {
                *g = compute_audio_levels(&scaled);
            }
            play_pcm16_blocking(&pcm16, sample_rate, &stop_flag);
            if let Ok(mut g) = levels.lock() {
                *g = StereoPeakMeter::default();
            }
        });
        self.handle = Some(handle);
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for LiveAudioPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(not(target_arch = "wasm32"))]
#[allow(clippy::too_many_arguments)]
fn stream_project_audio(
    project: &Project,
    cache: &MediaCache,
    start_time: f64,
    end_time: f64,
    sample_rate: u32,
    master_volume: f32,
    loop_range: Option<(f64, f64)>,
    stop: &AtomicBool,
    levels: &Mutex<StereoPeakMeter>,
) {
    let chunk_frames = ((sample_rate as usize) / 16).max(512); // ~62.5ms chunks
    let mut cursor = start_time;

    let mut next_chunk = || -> Option<Vec<i16>> {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        let mut remaining = end_time - cursor;
        if remaining <= 1e-4 {
            if let Some((ls, le)) = loop_range {
                if le > ls + 0.05 {
                    cursor = ls;
                    remaining = le - cursor;
                } else {
                    return None;
                }
            } else {
                return None;
            }
        }
        let frames = ((remaining * sample_rate as f64).ceil() as usize)
            .min(chunk_frames)
            .max(1);
        let mut mixed = mix_audio_range(project, cache, cursor, frames, sample_rate);
        for s in &mut mixed {
            *s = (*s * master_volume).clamp(-1.0, 1.0);
        }
        let meter = compute_audio_levels(&mixed);
        if let Ok(mut g) = levels.lock() {
            *g = meter;
        }
        cursor += frames as f64 / sample_rate as f64;
        Some(f32_to_pcm16(&mixed))
    };

    #[cfg(target_os = "linux")]
    {
        if try_pulse_stream(sample_rate, stop, &mut next_chunk) {
            return;
        }
        if try_alsa_stream(sample_rate, stop, &mut next_chunk) {
            return;
        }
    }

    // Fallback (Windows or silent/headless Linux): pace chunks in real time so VU meter still animates
    let chunk_ms = ((chunk_frames as f64 / sample_rate as f64) * 1000.0).round() as u64;
    while let Some(chunk) = next_chunk() {
        #[cfg(target_os = "windows")]
        {
            play_pcm16_blocking(&chunk, sample_rate, stop);
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = chunk;
            std::thread::sleep(std::time::Duration::from_millis(chunk_ms.max(10)));
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub struct LiveAudioPlayer {
    ctx: Option<web_sys::AudioContext>,
    active_source: Option<web_sys::AudioBufferSourceNode>,
    levels: StereoPeakMeter,
    pub backend_name: String,
}

#[cfg(target_arch = "wasm32")]
impl Default for LiveAudioPlayer {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(target_arch = "wasm32")]
impl LiveAudioPlayer {
    pub fn new() -> Self {
        Self {
            ctx: None,
            active_source: None,
            levels: StereoPeakMeter::default(),
            backend_name: "Web Audio API".to_string(),
        }
    }

    pub fn levels(&self) -> StereoPeakMeter {
        self.levels
    }

    pub fn update_levels_snapshot(&mut self, meter: StereoPeakMeter) {
        self.levels = meter;
    }

    pub fn stop(&mut self) {
        if let Some(src) = self.active_source.take() {
            let _ = web_sys::AudioScheduledSourceNode::stop(&src);
            let _ = src.disconnect();
        }
        self.levels = StereoPeakMeter::default();
    }

    pub fn play_streaming(
        &mut self,
        project: Project,
        cache: Arc<MediaCache>,
        start_time: f64,
        end_time: f64,
        sample_rate: u32,
        master_volume: f32,
        _loop_range: Option<(f64, f64)>,
    ) {
        let remaining = (end_time - start_time).max(0.0);
        if remaining <= 0.02 {
            self.stop();
            return;
        }
        let frames = (remaining * sample_rate as f64).ceil() as usize;
        let pcm = mix_audio_range(&project, &cache, start_time, frames, sample_rate);
        self.play_pcm(pcm, sample_rate, master_volume);
    }

    /// Plays pre-mixed stereo f32 PCM samples via the browser Web Audio API.
    pub fn play_pcm(&mut self, stereo_f32: Vec<f32>, sample_rate: u32, master_volume: f32) {
        self.stop();
        if stereo_f32.is_empty() || master_volume <= 0.001 || sample_rate == 0 {
            return;
        }
        let num_frames = stereo_f32.len() / 2;
        if num_frames == 0 {
            return;
        }
        self.levels = compute_audio_levels(&stereo_f32);

        if self.ctx.is_none() {
            self.ctx = web_sys::AudioContext::new().ok();
        }
        let Some(ctx) = &self.ctx else {
            return;
        };
        let _ = ctx.resume();

        let Ok(audio_buf) = ctx.create_buffer(2, num_frames as u32, sample_rate as f32) else {
            return;
        };

        let mut left = Vec::with_capacity(num_frames);
        let mut right = Vec::with_capacity(num_frames);
        for frame in stereo_f32.chunks_exact(2) {
            left.push(frame[0].clamp(-1.0, 1.0));
            right.push(frame[1].clamp(-1.0, 1.0));
        }

        if audio_buf.copy_to_channel(&left, 0).is_err()
            || audio_buf.copy_to_channel(&right, 1).is_err()
        {
            return;
        }

        let Ok(source) = ctx.create_buffer_source() else {
            return;
        };
        source.set_buffer(Some(&audio_buf));

        if let Ok(gain) = ctx.create_gain() {
            gain.gain().set_value(master_volume.clamp(0.0, 1.0));
            if source.connect_with_audio_node(&gain).is_ok()
                && gain.connect_with_audio_node(&ctx.destination()).is_ok()
                && source.start().is_ok()
            {
                self.active_source = Some(source);
            }
        } else if source.connect_with_audio_node(&ctx.destination()).is_ok()
            && source.start().is_ok()
        {
            self.active_source = Some(source);
        }
    }
}

#[cfg(target_arch = "wasm32")]
impl Drop for LiveAudioPlayer {
    fn drop(&mut self) {
        self.stop();
        if let Some(ctx) = self.ctx.take() {
            let _ = ctx.close();
        }
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn detect_audio_backend() -> String {
    #[cfg(target_os = "linux")]
    {
        if unsafe { libloading::Library::new("libpulse-simple.so.0") }.is_ok() {
            return "PulseAudio".to_string();
        }
        if unsafe { libloading::Library::new("libasound.so.2") }.is_ok() {
            return "ALSA".to_string();
        }
        "Silent (no audio daemon)".to_string()
    }
    #[cfg(target_os = "windows")]
    {
        if unsafe { libloading::Library::new("winmm.dll") }.is_ok() {
            return "Windows WinMM".to_string();
        }
        "Silent".to_string()
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        "Silent".to_string()
    }
}

#[cfg(target_os = "linux")]
fn try_pulse_stream(
    sample_rate: u32,
    stop: &AtomicBool,
    next_chunk: &mut dyn FnMut() -> Option<Vec<i16>>,
) -> bool {
    use std::ffi::{c_char, c_int, c_void, CString};

    #[repr(C)]
    struct PaSampleSpec {
        format: c_int,
        rate: u32,
        channels: u8,
    }

    let Ok(lib) = (unsafe { libloading::Library::new("libpulse-simple.so.0") }) else {
        return false;
    };

    type PaSimpleNew = unsafe extern "C" fn(
        *const c_char,
        *const c_char,
        c_int,
        *const c_char,
        *const c_char,
        *const PaSampleSpec,
        *const c_void,
        *const c_void,
        *mut c_int,
    ) -> *mut c_void;
    type PaSimpleWrite =
        unsafe extern "C" fn(*mut c_void, *const c_void, usize, *mut c_int) -> c_int;
    type PaSimpleFree = unsafe extern "C" fn(*mut c_void);

    unsafe {
        let Ok(pa_new) = lib.get::<PaSimpleNew>(b"pa_simple_new\0") else {
            return false;
        };
        let Ok(pa_write) = lib.get::<PaSimpleWrite>(b"pa_simple_write\0") else {
            return false;
        };
        let Ok(pa_free) = lib.get::<PaSimpleFree>(b"pa_simple_free\0") else {
            return false;
        };

        let app = CString::new("RustVideoEditor").unwrap();
        let desc = CString::new("Timeline Preview").unwrap();
        let spec = PaSampleSpec {
            format: 3, // PA_SAMPLE_S16LE
            rate: sample_rate,
            channels: 2,
        };
        let mut err: c_int = 0;
        let handle = pa_new(
            std::ptr::null(),
            app.as_ptr(),
            1, // PA_STREAM_PLAYBACK
            std::ptr::null(),
            desc.as_ptr(),
            &spec,
            std::ptr::null(),
            std::ptr::null(),
            &mut err,
        );
        if handle.is_null() {
            return false;
        }

        while !stop.load(Ordering::Relaxed) {
            let Some(chunk) = next_chunk() else {
                break;
            };
            let bytes = chunk.len() * std::mem::size_of::<i16>();
            if pa_write(handle, chunk.as_ptr() as *const c_void, bytes, &mut err) < 0 {
                break;
            }
        }
        pa_free(handle);
        true
    }
}

#[cfg(target_os = "linux")]
fn try_alsa_stream(
    sample_rate: u32,
    stop: &AtomicBool,
    next_chunk: &mut dyn FnMut() -> Option<Vec<i16>>,
) -> bool {
    use std::ffi::{c_char, c_int, c_uint, c_ulong, c_void, CString};

    let Ok(lib) = (unsafe { libloading::Library::new("libasound.so.2") }) else {
        return false;
    };

    type SndPcmOpen =
        unsafe extern "C" fn(*mut *mut c_void, *const c_char, c_int, c_int) -> c_int;
    type SndPcmSetParams = unsafe extern "C" fn(
        *mut c_void,
        c_int,
        c_int,
        c_uint,
        c_uint,
        c_int,
        c_uint,
    ) -> c_int;
    type SndPcmWriteI = unsafe extern "C" fn(*mut c_void, *const c_void, c_ulong) -> isize;
    type SndPcmClose = unsafe extern "C" fn(*mut c_void) -> c_int;

    unsafe {
        let Ok(pcm_open) = lib.get::<SndPcmOpen>(b"snd_pcm_open\0") else {
            return false;
        };
        let Ok(pcm_set_params) = lib.get::<SndPcmSetParams>(b"snd_pcm_set_params\0") else {
            return false;
        };
        let Ok(pcm_writei) = lib.get::<SndPcmWriteI>(b"snd_pcm_writei\0") else {
            return false;
        };
        let Ok(pcm_close) = lib.get::<SndPcmClose>(b"snd_pcm_close\0") else {
            return false;
        };

        let dev = CString::new("default").unwrap();
        let mut handle: *mut c_void = std::ptr::null_mut();
        if pcm_open(&mut handle, dev.as_ptr(), 0, 0) < 0 || handle.is_null() {
            return false;
        }
        if pcm_set_params(handle, 2, 3, 2, sample_rate, 1, 100_000) < 0 {
            pcm_close(handle);
            return false;
        }

        while !stop.load(Ordering::Relaxed) {
            let Some(chunk) = next_chunk() else {
                break;
            };
            let frames = (chunk.len() / 2) as c_ulong;
            if pcm_writei(handle, chunk.as_ptr() as *const c_void, frames) < 0 {
                break;
            }
        }
        pcm_close(handle);
        true
    }
}

#[cfg(target_os = "linux")]
fn play_pcm16_blocking(pcm16: &[i16], sample_rate: u32, stop: &AtomicBool) {
    let chunk_samples = ((sample_rate as usize) / 25).max(512) * 2;
    let mut offset = 0usize;
    let mut next_chunk = || {
        if offset >= pcm16.len() {
            return None;
        }
        let end = (offset + chunk_samples).min(pcm16.len());
        let slice = pcm16[offset..end].to_vec();
        offset = end;
        Some(slice)
    };
    if try_pulse_stream(sample_rate, stop, &mut next_chunk) {
        return;
    }
    offset = 0;
    let mut next_chunk_alsa = || {
        if offset >= pcm16.len() {
            return None;
        }
        let end = (offset + chunk_samples).min(pcm16.len());
        let slice = pcm16[offset..end].to_vec();
        offset = end;
        Some(slice)
    };
    let _ = try_alsa_stream(sample_rate, stop, &mut next_chunk_alsa);
}

#[cfg(target_os = "windows")]
fn play_pcm16_blocking(pcm16: &[i16], sample_rate: u32, stop: &AtomicBool) {
    use std::ffi::c_void;

    #[repr(C)]
    struct WaveFormatEx {
        w_format_tag: u16,
        n_channels: u16,
        n_samples_per_sec: u32,
        n_avg_bytes_per_sec: u32,
        n_block_align: u16,
        w_bits_per_sample: u16,
        cb_size: u16,
    }

    #[repr(C)]
    struct WaveHdr {
        lp_data: *mut u8,
        dw_buffer_length: u32,
        dw_bytes_recorded: u32,
        dw_user: usize,
        dw_flags: u32,
        dw_loops: u32,
        lp_next: *mut WaveHdr,
        reserved: usize,
    }

    let Ok(lib) = (unsafe { libloading::Library::new("winmm.dll") }) else {
        return;
    };

    type WaveOutOpen = unsafe extern "system" fn(
        *mut *mut c_void,
        u32,
        *const WaveFormatEx,
        usize,
        usize,
        u32,
    ) -> u32;
    type WaveOutPrepareHeader =
        unsafe extern "system" fn(*mut c_void, *mut WaveHdr, u32) -> u32;
    type WaveOutWrite = unsafe extern "system" fn(*mut c_void, *mut WaveHdr, u32) -> u32;
    type WaveOutUnprepareHeader =
        unsafe extern "system" fn(*mut c_void, *mut WaveHdr, u32) -> u32;
    type WaveOutReset = unsafe extern "system" fn(*mut c_void) -> u32;
    type WaveOutClose = unsafe extern "system" fn(*mut c_void) -> u32;

    unsafe {
        let Ok(wo_open) = lib.get::<WaveOutOpen>(b"waveOutOpen\0") else {
            return;
        };
        let Ok(wo_prep) = lib.get::<WaveOutPrepareHeader>(b"waveOutPrepareHeader\0") else {
            return;
        };
        let Ok(wo_write) = lib.get::<WaveOutWrite>(b"waveOutWrite\0") else {
            return;
        };
        let Ok(wo_unprep) = lib.get::<WaveOutUnprepareHeader>(b"waveOutUnprepareHeader\0") else {
            return;
        };
        let Ok(wo_reset) = lib.get::<WaveOutReset>(b"waveOutReset\0") else {
            return;
        };
        let Ok(wo_close) = lib.get::<WaveOutClose>(b"waveOutClose\0") else {
            return;
        };

        let fmt = WaveFormatEx {
            w_format_tag: 1, // WAVE_FORMAT_PCM
            n_channels: 2,
            n_samples_per_sec: sample_rate,
            n_avg_bytes_per_sec: sample_rate * 4,
            n_block_align: 4,
            w_bits_per_sample: 16,
            cb_size: 0,
        };
        let mut hwo: *mut c_void = std::ptr::null_mut();
        if wo_open(&mut hwo, 0xFFFF_FFFF, &fmt, 0, 0, 0) != 0 || hwo.is_null() {
            return;
        }

        let mut bytes: Vec<u8> = Vec::with_capacity(pcm16.len() * 2);
        for &s in pcm16 {
            bytes.extend_from_slice(&s.to_le_bytes());
        }

        let mut hdr = WaveHdr {
            lp_data: bytes.as_mut_ptr(),
            dw_buffer_length: bytes.len() as u32,
            dw_bytes_recorded: 0,
            dw_user: 0,
            dw_flags: 0,
            dw_loops: 0,
            lp_next: std::ptr::null_mut(),
            reserved: 0,
        };
        let hdr_size = std::mem::size_of::<WaveHdr>() as u32;
        if wo_prep(hwo, &mut hdr, hdr_size) == 0 {
            let _ = wo_write(hwo, &mut hdr, hdr_size);
            while (hdr.dw_flags & 0x01) == 0 {
                if stop.load(Ordering::Relaxed) {
                    let _ = wo_reset(hwo);
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            let _ = wo_unprep(hwo, &mut hdr, hdr_size);
        }
        let _ = wo_close(hwo);
    }
}

#[cfg(not(any(target_os = "linux", target_os = "windows", target_arch = "wasm32")))]
fn play_pcm16_blocking(_pcm16: &[i16], _sample_rate: u32, _stop: &AtomicBool) {}

/// Helper to keep audio state cleanly shareable if needed
pub type SharedAudioLock = Arc<Mutex<()>>;

/// Loudness & peak statistics for an audio clip/region.
#[derive(Debug, Clone, Copy, Default)]
pub struct AudioLoudnessStats {
    pub peak_linear: f32,
    pub peak_db: f32,
    pub rms_db: f32,
    /// Approximate integrated loudness in LUFS (K-weighted-approximated stereo RMS).
    pub approx_lufs: f32,
}

/// Analyzes peak dBFS, RMS dBFS, and approximate integrated LUFS over `[start_t, end_t]`.
pub fn analyze_audio_loudness(buf: &AudioBuffer, start_t: f64, end_t: f64) -> AudioLoudnessStats {
    let sr = buf.sample_rate.max(1) as f64;
    let total_frames = buf.num_frames();
    if total_frames == 0 {
        return AudioLoudnessStats {
            peak_linear: 0.0,
            peak_db: -96.0,
            rms_db: -96.0,
            approx_lufs: -96.0,
        };
    }
    let f0 = ((start_t.max(0.0) * sr).floor() as usize).min(total_frames);
    let f1 = ((end_t.max(start_t) * sr).ceil() as usize).min(total_frames);
    if f1 <= f0 {
        return AudioLoudnessStats {
            peak_linear: 0.0,
            peak_db: -96.0,
            rms_db: -96.0,
            approx_lufs: -96.0,
        };
    }
    let mut peak = 0.0_f32;
    let mut sum_sq = 0.0_f64;
    let mut count = 0usize;
    let step = ((f1 - f0) / 120_000).max(1);
    for fi in (f0..f1).step_by(step) {
        let t = fi as f64 / sr;
        let (l, r) = buf.sample_stereo(t);
        peak = peak.max(l.abs()).max(r.abs());
        sum_sq += (l as f64 * l as f64 + r as f64 * r as f64) * 0.5;
        count += 1;
    }
    let rms = if count > 0 {
        (sum_sq / count as f64).sqrt() as f32
    } else {
        0.0
    };
    let to_db = |v: f32| {
        if v <= 1e-5 {
            -96.0
        } else {
            20.0 * v.log10()
        }
    };
    let rms_db = to_db(rms);
    AudioLoudnessStats {
        peak_linear: peak,
        peak_db: to_db(peak),
        rms_db,
        // ITU-R BS.1770 stereo integrated loudness offset (-0.691 dB for stereo sum)
        approx_lufs: (rms_db - 0.691).max(-96.0),
    }
}

/// Computes a clamped volume gain (`0.05..=2.0`) to normalize audio to `target_db` (either LUFS or peak).
pub fn compute_normalize_gain(
    stats: AudioLoudnessStats,
    target_db: f32,
    use_peak: bool,
) -> f32 {
    let current = if use_peak {
        stats.peak_db
    } else {
        stats.approx_lufs
    };
    if current <= -90.0 {
        return 1.0;
    }
    let delta_db = target_db - current;
    let gain = 10.0_f32.powf(delta_db / 20.0);
    // Avoid hard clipping if normalizing by LUFS when peaks are already high
    let safe_max = if !use_peak && stats.peak_linear > 1e-4 {
        (0.98 / stats.peak_linear).max(0.2)
    } else {
        2.0
    };
    gain.min(safe_max).clamp(0.05, 2.0)
}

/// Scans `dialogue_track_id` for active speech energy and inserts smooth volume ducking keyframes
/// onto `music_clip_id`. Returns the number of keyframes inserted.
#[allow(clippy::too_many_arguments)]
pub fn generate_auto_ducking_keyframes(
    project: &mut Project,
    cache: &MediaCache,
    music_clip_id: ClipId,
    dialogue_track_id: TrackId,
    duck_db: f32,
    threshold_db: f32,
    attack_s: f64,
    release_s: f64,
) -> usize {
    let Some((music_start, music_dur, base_vol, base_pan)) =
        project.find_clip(music_clip_id).and_then(|(_, c)| {
            let (vol, pan) = match &c.content {
                ClipContent::Audio { audio, .. } | ClipContent::Video { audio, .. } => {
                    (audio.volume, audio.pan)
                }
                _ => return None,
            };
            Some((c.start_time, c.duration, vol, pan))
        })
    else {
        return 0;
    };

    // Build a temporary single-track project view containing only the dialogue track
    let Some(dialogue_track) = project
        .tracks
        .iter()
        .find(|t| t.id == dialogue_track_id)
        .cloned()
    else {
        return 0;
    };
    let mut probe_proj = project.clone();
    probe_proj.tracks = vec![dialogue_track];

    let window_s = 0.10_f64;
    let sr = 8000u32;
    let win_frames = (window_s * sr as f64) as usize;
    let num_windows = ((music_dur / window_s).ceil() as usize).max(1);
    let thresh_lin = 10.0_f32.powf(threshold_db.clamp(-60.0, -3.0) / 20.0);
    let duck_mult = 10.0_f32.powf(duck_db.clamp(-30.0, -1.0) / 20.0);
    let ducked_vol = (base_vol * duck_mult).clamp(0.02, 2.0);
    let attack_s = attack_s.clamp(0.03, 1.5);
    let release_s = release_s.clamp(0.05, 2.5);

    // Detect active speech windows
    let mut active = vec![false; num_windows];
    for (wi, slot) in active.iter_mut().enumerate() {
        let t = music_start + wi as f64 * window_s;
        let samples = mix_audio_range(&probe_proj, cache, t, win_frames, sr);
        let vu = compute_audio_levels(&samples);
        *slot = vu.rms_l.max(vu.rms_r) >= thresh_lin;
    }

    // Merge tiny <0.35s gaps between speech windows so music doesn't pump frantically
    let mut i = 0;
    while i < active.len() {
        if active[i] {
            let mut j = i + 1;
            while j < active.len() && !active[j] {
                j += 1;
            }
            if j < active.len() && (j - i - 1) <= 3 {
                for slot in &mut active[i..j] {
                    *slot = true;
                }
            }
            i = j;
        } else {
            i += 1;
        }
    }

    // Collect contiguous speech spans in music-clip-local seconds
    let mut spans: Vec<(f64, f64)> = Vec::new();
    let mut idx = 0;
    while idx < active.len() {
        if active[idx] {
            let start_i = idx;
            while idx < active.len() && active[idx] {
                idx += 1;
            }
            spans.push((
                start_i as f64 * window_s,
                (idx as f64 * window_s).min(music_dur),
            ));
        } else {
            idx += 1;
        }
    }

    if spans.is_empty() {
        return 0;
    }

    let Some((_, music_clip)) = project.find_clip_mut(music_clip_id) else {
        return 0;
    };
    let audio = match &mut music_clip.content {
        ClipContent::Audio { audio, .. } | ClipContent::Video { audio, .. } => audio,
        _ => return 0,
    };

    audio.keyframes.clear();
    audio.upsert_keyframe(0.0, base_vol, base_pan, Easing::EaseInOut);
    for (s, e) in spans {
        let pre = (s - attack_s).max(0.0);
        let post = (e + release_s).min(music_dur);
        if pre > 0.02 {
            audio.upsert_keyframe(pre, base_vol, base_pan, Easing::EaseInOut);
        }
        audio.upsert_keyframe(s, ducked_vol, base_pan, Easing::Linear);
        audio.upsert_keyframe(e, ducked_vol, base_pan, Easing::EaseInOut);
        if post > e + 0.02 {
            audio.upsert_keyframe(post, base_vol, base_pan, Easing::EaseInOut);
        }
    }
    audio.keyframes.len()
}

/// Detects rhythmic beat / transient onsets in `[start_t, start_t + duration]` using energy-flux peak picking.
/// Returns timestamps in seconds relative to `start_t`.
pub fn detect_audio_beats(
    buf: &AudioBuffer,
    start_t: f64,
    duration: f64,
    sensitivity: f32,
) -> Vec<f64> {
    let dur = duration.max(0.0);
    if dur < 0.1 || buf.num_frames() == 0 {
        return Vec::new();
    }
    let hop_s = 0.020_f64; // 50 Hz onset envelope
    let sr = buf.sample_rate.max(8000) as f64;
    let hop_samples = ((hop_s * sr).round() as usize).max(64);
    let num_hops = ((dur / hop_s).floor() as usize).max(1);

    let mut energies = Vec::with_capacity(num_hops);
    for h in 0..num_hops {
        let t0 = start_t + h as f64 * hop_s;
        let mut e = 0.0_f32;
        let step = (hop_samples / 64).max(1);
        let mut n = 0usize;
        for k in (0..hop_samples).step_by(step) {
            let (l, r) = buf.sample_stereo(t0 + k as f64 / sr);
            let m = 0.5 * (l + r);
            e += m * m;
            n += 1;
        }
        energies.push(if n > 0 { (e / n as f32).sqrt() } else { 0.0 });
    }

    // Positive half-wave rectified energy flux
    let mut flux = vec![0.0_f32; energies.len()];
    for i in 1..energies.len() {
        flux[i] = (energies[i] - energies[i - 1]).max(0.0);
    }

    // Adaptive local threshold (sensitivity 0.1..=1.0 -> higher sensitivity = lower multiplier)
    let mult = 2.6 - sensitivity.clamp(0.1, 1.0) * 1.4;
    let min_gap_hops = (0.22 / hop_s).round() as usize; // max ~270 BPM
    let mut beats = Vec::new();
    let mut last_beat_hop: Option<usize> = None;

    for i in 2..flux.len().saturating_sub(1) {
        let win_lo = i.saturating_sub(12);
        let win_hi = (i + 12).min(flux.len());
        let local_mean: f32 =
            flux[win_lo..win_hi].iter().sum::<f32>() / (win_hi - win_lo).max(1) as f32;
        let threshold = (local_mean * mult).max(0.025);
        if flux[i] > threshold && flux[i] >= flux[i - 1] && flux[i] > flux[i + 1] {
            if last_beat_hop.is_none_or(|prev| i >= prev + min_gap_hops) {
                beats.push(i as f64 * hop_s);
                last_beat_hop = Some(i);
            }
        }
    }
    beats
}

/// Detects silent regions `(local_start, local_end)` in `[start_t, start_t + duration]`
/// where RMS stays below `threshold_db` for at least `min_silence_s`.
pub fn detect_silent_regions(
    buf: &AudioBuffer,
    start_t: f64,
    duration: f64,
    threshold_db: f32,
    min_silence_s: f64,
) -> Vec<(f64, f64)> {
    let dur = duration.max(0.0);
    if dur < 0.05 || buf.num_frames() == 0 {
        return Vec::new();
    }
    let win_s = 0.025_f64;
    let sr = buf.sample_rate.max(8000) as f64;
    let win_samples = ((win_s * sr).round() as usize).max(32);
    let num_wins = ((dur / win_s).ceil() as usize).max(1);
    let thresh = 10.0_f32.powf(threshold_db.clamp(-70.0, -5.0) / 20.0);
    let min_dur = min_silence_s.max(0.1);

    let mut is_silent = vec![false; num_wins];
    for (w, slot) in is_silent.iter_mut().enumerate() {
        let t0 = start_t + w as f64 * win_s;
        let mut sum_sq = 0.0_f32;
        let step = (win_samples / 32).max(1);
        let mut n = 0usize;
        for k in (0..win_samples).step_by(step) {
            let (l, r) = buf.sample_stereo(t0 + k as f64 / sr);
            sum_sq += 0.5 * (l * l + r * r);
            n += 1;
        }
        let rms = if n > 0 { (sum_sq / n as f32).sqrt() } else { 0.0 };
        *slot = rms < thresh;
    }

    let mut regions = Vec::new();
    let mut i = 0;
    while i < is_silent.len() {
        if is_silent[i] {
            let s = i;
            while i < is_silent.len() && is_silent[i] {
                i += 1;
            }
            let t_start = s as f64 * win_s;
            let t_end = (i as f64 * win_s).min(dur);
            if t_end - t_start >= min_dur {
                regions.push((t_start, t_end));
            }
        } else {
            i += 1;
        }
    }
    regions
}

/// Splits and ripple-removes silent gaps from an audio/video clip. Returns number of silent gaps removed.
pub fn trim_silence_from_clip(
    project: &mut Project,
    cache: &MediaCache,
    clip_id: ClipId,
    threshold_db: f32,
    min_silence_s: f64,
) -> usize {
    let Some((clip_start, clip_dur, source_in, asset_id)) =
        project.find_clip(clip_id).and_then(|(_, c)| {
            let aid = match &c.content {
                ClipContent::Audio { asset_id, .. } | ClipContent::Video { asset_id, .. } => {
                    *asset_id
                }
                _ => return None,
            };
            Some((c.start_time, c.duration, c.source_in, aid))
        })
    else {
        return 0;
    };
    let Some(buf) = cache.audio.get(&asset_id) else {
        return 0;
    };

    let silent = detect_silent_regions(buf, source_in, clip_dur, threshold_db, min_silence_s);
    if silent.is_empty() {
        return 0;
    }

    // Leave tiny 0.04s breathing margins around speech edges and work back-to-front so earlier timestamps stay valid
    let mut removed = 0usize;
    let margin = 0.04_f64;
    for &(s, e) in silent.iter().rev() {
        let cut_s = (s + margin).clamp(0.0, clip_dur);
        let cut_e = (e - margin).clamp(0.0, clip_dur);
        if cut_e - cut_s < 0.08 {
            continue;
        }
        let abs_s = clip_start + cut_s;
        let abs_e = clip_start + cut_e;
        // Find whichever split piece currently covers [abs_s, abs_e]
        let target_cid = project.tracks.iter().find_map(|t| {
            t.clips
                .iter()
                .find(|c| abs_s >= c.start_time - 1e-3 && abs_e <= c.end_time() + 1e-3)
                .map(|c| c.id)
        });
        let Some(cid) = target_cid else {
            continue;
        };
        let mut mid_cid = cid;
        if let Some(right_of_s) = project.split_clip(cid, abs_s) {
            mid_cid = right_of_s;
        }
        let _ = project.split_clip(mid_cid, abs_e);
        if project.ripple_delete_clip(mid_cid) {
            removed += 1;
        }
    }
    removed
}

/// Encodes an `AudioBuffer` into standard 16-bit PCM WAV bytes (used for voiceover import & bundling).
pub fn encode_audio_buffer_to_wav(buf: &AudioBuffer) -> anyhow::Result<Vec<u8>> {
    let spec = hound::WavSpec {
        channels: buf.channels.clamp(1, 2),
        sample_rate: buf.sample_rate.max(8000),
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = hound::WavWriter::new(&mut cursor, spec)?;
        for &s in &buf.samples {
            let pcm = (s.clamp(-1.0, 1.0) * 32767.0).round() as i16;
            writer.write_sample(pcm)?;
        }
        writer.finalize()?;
    }
    Ok(cursor.into_inner())
}

/// Live microphone voiceover recorder (captures via `ffmpeg` / `arecord` on desktop).
pub struct VoiceoverRecorder {
    pub active: bool,
    pub start_timeline_time: f64,
    #[cfg(not(target_arch = "wasm32"))]
    child: Option<std::process::Child>,
    #[cfg(not(target_arch = "wasm32"))]
    temp_wav: Option<std::path::PathBuf>,
}

impl Default for VoiceoverRecorder {
    fn default() -> Self {
        Self {
            active: false,
            start_timeline_time: 0.0,
            #[cfg(not(target_arch = "wasm32"))]
            child: None,
            #[cfg(not(target_arch = "wasm32"))]
            temp_wav: None,
        }
    }
}

impl VoiceoverRecorder {
    pub fn new() -> Self {
        Self::default()
    }

    /// Starts microphone recording into a temporary WAV file at `timeline_time`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn start(&mut self, timeline_time: f64, ffmpeg_path: Option<&std::path::Path>) -> anyhow::Result<()> {
        if self.active {
            return Ok(());
        }
        let stamp = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let wav_path = std::env::temp_dir().join(format!("rve_voiceover_{stamp}.wav"));
        let _ = std::fs::remove_file(&wav_path);

        // Try native OS audio capture tools: arecord on Linux, or ffmpeg with pulse/alsa/dshow
        let mut spawned: Option<std::process::Child> = None;

        #[cfg(target_os = "linux")]
        {
            if let Some(arecord) = crate::media::find_executable("arecord") {
                if let Ok(child) = std::process::Command::new(arecord)
                    .args(["-f", "S16_LE", "-r", "48000", "-c", "2", "-t", "wav"])
                    .arg(&wav_path)
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                {
                    spawned = Some(child);
                }
            }
            if spawned.is_none() {
                if let Some(ffmpeg) = ffmpeg_path {
                    for (fmt, dev) in [("pulse", "default"), ("alsa", "default")] {
                        if let Ok(child) = std::process::Command::new(ffmpeg)
                            .args(["-y", "-f", fmt, "-i", dev, "-ar", "48000", "-ac", "2"])
                            .arg(&wav_path)
                            .stdin(std::process::Stdio::piped())
                            .stdout(std::process::Stdio::null())
                            .stderr(std::process::Stdio::null())
                            .spawn()
                        {
                            spawned = Some(child);
                            break;
                        }
                    }
                }
            }
        }

        #[cfg(target_os = "windows")]
        {
            if let Some(ffmpeg) = ffmpeg_path {
                if let Ok(child) = std::process::Command::new(ffmpeg)
                    .args(["-y", "-f", "dshow", "-i", "audio=default", "-ar", "48000", "-ac", "2"])
                    .arg(&wav_path)
                    .stdin(std::process::Stdio::piped())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                {
                    spawned = Some(child);
                }
            }
        }

        let child = spawned.ok_or_else(|| {
            anyhow::anyhow!(
                "No microphone capture tool found (install `arecord` or `ffmpeg` with audio input)"
            )
        })?;
        self.child = Some(child);
        self.temp_wav = Some(wav_path);
        self.start_timeline_time = timeline_time.max(0.0);
        self.active = true;
        Ok(())
    }

    /// Stops recording and returns `(start_timeline_time, wav_bytes)`.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn stop(&mut self) -> anyhow::Result<(f64, Vec<u8>)> {
        self.active = false;
        if let Some(mut child) = self.child.take() {
            // Ask ffmpeg to quit gracefully if stdin is piped, otherwise terminate cleanly
            if let Some(mut stdin) = child.stdin.take() {
                use std::io::Write;
                let _ = stdin.write_all(b"q\n");
                let _ = stdin.flush();
                std::thread::sleep(std::time::Duration::from_millis(120));
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        let wav_path = self
            .temp_wav
            .take()
            .ok_or_else(|| anyhow::anyhow!("No voiceover recording file found"))?;
        let bytes = std::fs::read(&wav_path)?;
        let _ = std::fs::remove_file(&wav_path);
        if bytes.len() <= 44 {
            anyhow::bail!("Voiceover recording was empty (check microphone permissions/device)");
        }
        Ok((self.start_timeline_time, bytes))
    }

    #[cfg(target_arch = "wasm32")]
    pub fn start(&mut self, timeline_time: f64, _ffmpeg_path: Option<&std::path::Path>) -> anyhow::Result<()> {
        self.start_timeline_time = timeline_time.max(0.0);
        self.active = true;
        Ok(())
    }

    #[cfg(target_arch = "wasm32")]
    pub fn stop(&mut self) -> anyhow::Result<(f64, Vec<u8>)> {
        self.active = false;
        anyhow::bail!("Browser voiceover capture delivers audio asynchronously via WebMessage")
    }
}
