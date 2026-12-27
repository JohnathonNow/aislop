use crate::media::MediaCache;
use crate::model::{AudioProperties, ClipContent, Project};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

/// Mixes all active audio clips (and audio from video clips) in `[start_time, start_time + num_frames/sample_rate)`.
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
        if track.muted {
            continue;
        }
        for clip in &track.clips {
            if clip.end_time() <= start_time || clip.start_time >= end_time {
                continue;
            }
            let (asset_id, audio_props): (u64, &AudioProperties) = match &clip.content {
                ClipContent::Audio { asset_id, audio } => (*asset_id, audio),
                ClipContent::Video { asset_id, audio } => (*asset_id, audio),
                _ => continue,
            };
            if audio_props.muted || audio_props.volume <= 0.0001 {
                continue;
            }
            let Some(buf) = cache.audio.get(&asset_id) else {
                continue;
            };

            // Constant-power-ish stereo pan
            let pan = audio_props.pan.clamp(-1.0, 1.0);
            let gain_l = audio_props.volume * (1.0 - pan.max(0.0));
            let gain_r = audio_props.volume * (1.0 + pan.min(0.0));

            let first_frame = ((clip.start_time - start_time).max(0.0) * sample_rate as f64)
                .floor() as usize;
            let last_frame = (((clip.end_time() - start_time).max(0.0) * sample_rate as f64)
                .ceil() as usize)
                .min(num_frames);

            for i in first_frame..last_frame {
                let t = start_time + i as f64 * dt;
                let local_t = t - clip.start_time;
                if local_t < 0.0 || local_t >= clip.duration {
                    continue;
                }
                let mut env = 1.0_f32;
                if audio_props.fade_in > 0.001 && local_t < audio_props.fade_in {
                    env *= (local_t / audio_props.fade_in) as f32;
                }
                let rem = clip.duration - local_t;
                if audio_props.fade_out > 0.001 && rem < audio_props.fade_out {
                    env *= (rem / audio_props.fade_out) as f32;
                }

                let (sl, sr) = buf.sample_stereo(clip.source_in + local_t);
                out[i * 2] += sl * gain_l * env;
                out[i * 2 + 1] += sr * gain_r * env;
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
/// Dynamically loads PulseAudio (`libpulse-simple.so.0`) or ALSA (`libasound.so.2`) on Linux,
/// and `winmm.dll` on Windows — requiring ZERO C `-dev` libraries at compile time!
pub struct LiveAudioPlayer {
    stop_flag: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
    pub backend_name: String,
}

impl Default for LiveAudioPlayer {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveAudioPlayer {
    pub fn new() -> Self {
        Self {
            stop_flag: Arc::new(AtomicBool::new(false)),
            handle: None,
            backend_name: detect_audio_backend(),
        }
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }

    /// Starts streaming pre-mixed stereo f32 PCM samples from the current playhead.
    pub fn play_pcm(&mut self, stereo_f32: Vec<f32>, sample_rate: u32, master_volume: f32) {
        self.stop();
        if stereo_f32.is_empty() || master_volume <= 0.001 {
            return;
        }
        let pcm16: Vec<i16> = stereo_f32
            .into_iter()
            .map(|s| ((s * master_volume).clamp(-1.0, 1.0) * 32767.0) as i16)
            .collect();
        let stop_flag = Arc::new(AtomicBool::new(false));
        self.stop_flag = stop_flag.clone();
        let handle = thread::spawn(move || {
            play_pcm16_blocking(&pcm16, sample_rate, &stop_flag);
        });
        self.handle = Some(handle);
    }
}

impl Drop for LiveAudioPlayer {
    fn drop(&mut self) {
        self.stop();
    }
}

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
fn play_pcm16_blocking(pcm16: &[i16], sample_rate: u32, stop: &AtomicBool) {
    if try_pulse_simple(pcm16, sample_rate, stop) {
        return;
    }
    let _ = try_alsa_pcm(pcm16, sample_rate, stop);
}

#[cfg(target_os = "linux")]
fn try_pulse_simple(pcm16: &[i16], sample_rate: u32, stop: &AtomicBool) -> bool {
    use std::ffi::{c_char, c_int, c_void, CString};

    #[repr(C)]
    struct PaSampleSpec {
        format: c_int, // PA_SAMPLE_S16LE = 3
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

        // Write in ~40ms chunks so Stop is responsive
        let chunk_samples = ((sample_rate as usize) / 25).max(512) * 2;
        for chunk in pcm16.chunks(chunk_samples) {
            if stop.load(Ordering::Relaxed) {
                break;
            }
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
fn try_alsa_pcm(pcm16: &[i16], sample_rate: u32, stop: &AtomicBool) -> bool {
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
        // SND_PCM_FORMAT_S16_LE = 2, SND_PCM_ACCESS_RW_INTERLEAVED = 3
        if pcm_set_params(handle, 2, 3, 2, sample_rate, 1, 100_000) < 0 {
            pcm_close(handle);
            return false;
        }

        let chunk_samples = ((sample_rate as usize) / 25).max(512) * 2;
        for chunk in pcm16.chunks(chunk_samples) {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let frames = (chunk.len() / 2) as c_ulong;
            let written = pcm_writei(handle, chunk.as_ptr() as *const c_void, frames);
            if written < 0 {
                break;
            }
        }
        pcm_close(handle);
        true
    }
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
            // Wait until WHDR_DONE (0x01) or stop requested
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

#[cfg(not(any(target_os = "linux", target_os = "windows")))]
fn play_pcm16_blocking(_pcm16: &[i16], _sample_rate: u32, _stop: &AtomicBool) {}

/// Helper to keep audio state cleanly shareable if needed
pub type SharedAudioLock = Arc<Mutex<()>>;
