use crate::media::MediaCache;
use crate::model::{AudioEffects, AudioProperties, ClipContent, Project};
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

/// Mixes all active audio clips (and audio from video clips) in `[start_time, start_time + num_frames/sample_rate)`.
/// Honors clip speed, reverse playback, freeze-frames, audio volume/pan keyframes, fades, and per-clip EQ/gate/compressor.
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

    let dt = 1.0 / sample_rate as f64;
    let end_time = start_time + num_frames as f64 * dt;

    for track in &project.tracks {
        if project.is_track_effectively_muted(track) {
            continue;
        }
        for clip in &track.clips {
            if clip.end_time() <= start_time || clip.start_time >= end_time {
                continue;
            }
            // Frozen video frames have silent audio
            if clip.freeze_frame.is_some() {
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

    // Soft-clipping limiter to prevent harsh digital wrap-around
    for s in &mut out {
        if *s > 1.0 || *s < -1.0 {
            *s = s.tanh();
        }
    }
    out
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
