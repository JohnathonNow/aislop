#[cfg(target_arch = "wasm32")]
use crate::media::{AudioBuffer, RgbaFrame};
#[cfg(target_arch = "wasm32")]
use std::sync::Arc;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::closure::Closure;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen::JsCast;
#[cfg(target_arch = "wasm32")]
use wasm_bindgen_futures::JsFuture;

#[cfg(target_arch = "wasm32")]
pub struct BrowserDecodedVideo {
    pub name: String,
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub duration: f64,
    pub frames: Vec<Arc<RgbaFrame>>,
    pub audio: Option<AudioBuffer>,
}

/// Decodes browser-supported video formats (MP4/H.264/HEVC/AV1, WebM/VP9/VP8, MOV, M4V, OGV, MKV, 3GP)
/// into RGBA frames + optional stereo AudioBuffer using HTML5 `<video>`, Canvas 2D, and Web Audio API.
#[cfg(target_arch = "wasm32")]
pub async fn decode_video_in_browser(
    name: String,
    bytes: Vec<u8>,
) -> Result<BrowserDecodedVideo, String> {
    let window = web_sys::window().ok_or_else(|| "No browser window available".to_string())?;
    let document = window
        .document()
        .ok_or_else(|| "No browser document available".to_string())?;

    let ext = std::path::Path::new(&name)
        .extension()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mime = match ext.as_str() {
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "ogv" | "ogg" => "video/ogg",
        "mkv" => "video/x-matroska",
        "3gp" | "3g2" => "video/3gpp",
        "avi" => "video/x-msvideo",
        "mpg" | "mpeg" => "video/mpeg",
        _ => "video/mp4",
    };

    let uint8 = js_sys::Uint8Array::from(bytes.as_slice());
    let array = js_sys::Array::new();
    array.push(&uint8.buffer());
    let props = web_sys::BlobPropertyBag::new();
    props.set_type(mime);
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&array, &props)
        .map_err(|e| format!("Failed to create video Blob: {e:?}"))?;
    let url = web_sys::Url::create_object_url_with_blob(&blob)
        .map_err(|e| format!("Failed to create video Object URL: {e:?}"))?;

    let decode_result = decode_video_from_url(&document, &url, &name, &ext, &bytes).await;
    let _ = web_sys::Url::revoke_object_url(&url);
    decode_result
}

#[cfg(target_arch = "wasm32")]
async fn decode_video_from_url(
    document: &web_sys::Document,
    url: &str,
    name: &str,
    ext: &str,
    bytes: &[u8],
) -> Result<BrowserDecodedVideo, String> {
    let video: web_sys::HtmlVideoElement = document
        .create_element("video")
        .map_err(|e| format!("Failed to create <video>: {e:?}"))?
        .dyn_into()
        .map_err(|_| "Element is not HtmlVideoElement".to_string())?;

    video.set_muted(true);
    video.set_preload("auto");
    let _ = video.set_attribute("playsinline", "true");
    video.set_src(url);

    // Wait for `loadeddata` so dimensions, duration, and frame 0 are available
    {
        let mut on_ok: Option<Closure<dyn FnMut(web_sys::Event)>> = None;
        let mut on_err: Option<Closure<dyn FnMut(web_sys::Event)>> = None;
        let promise = js_sys::Promise::new(&mut |resolve, reject| {
            let cb_ok = Closure::once(move |_ev: web_sys::Event| {
                let _ = resolve.call0(&wasm_bindgen::JsValue::NULL);
            });
            let cb_err = Closure::once(move |_ev: web_sys::Event| {
                let _ = reject.call1(
                    &wasm_bindgen::JsValue::NULL,
                    &wasm_bindgen::JsValue::from_str("Browser could not decode this video codec/format."),
                );
            });
            video.set_onloadeddata(Some(cb_ok.as_ref().unchecked_ref()));
            video.set_onerror(Some(cb_err.as_ref().unchecked_ref()));
            on_ok = Some(cb_ok);
            on_err = Some(cb_err);
        });
        video.load();
        let res = JsFuture::from(promise).await;
        video.set_onloadeddata(None);
        video.set_onerror(None);
        drop(on_ok);
        drop(on_err);
        res.map_err(|e| format!("Browser video decode failed for '{name}': {e:?}"))?;
    }

    let raw_w = video.video_width().max(2);
    let raw_h = video.video_height().max(2);
    let raw_dur = video.duration();
    let duration = if raw_dur.is_finite() && raw_dur > 0.05 {
        raw_dur
    } else {
        5.0
    };

    // Fit decoded frame size within 960x540 (even dimensions) to keep WASM memory fast & bounded
    let scale = (960.0 / raw_w as f64).min(540.0 / raw_h as f64).min(1.0);
    let out_w = (((raw_w as f64 * scale).round() as u32).max(2) / 2) * 2;
    let out_h = (((raw_h as f64 * scale).round() as u32).max(2) / 2) * 2;

    let canvas: web_sys::HtmlCanvasElement = document
        .create_element("canvas")
        .map_err(|e| format!("Failed to create <canvas>: {e:?}"))?
        .dyn_into()
        .map_err(|_| "Element is not HtmlCanvasElement".to_string())?;
    canvas.set_width(out_w);
    canvas.set_height(out_h);

    let ctx: web_sys::CanvasRenderingContext2d = canvas
        .get_context("2d")
        .map_err(|e| format!("Failed to get 2D canvas context: {e:?}"))?
        .ok_or_else(|| "2D canvas context unavailable".to_string())?
        .dyn_into()
        .map_err(|_| "Context is not CanvasRenderingContext2d".to_string())?;

    // Choose adaptive FPS capped at 300 frames total so short videos decode smoothly without OOM
    let max_frames: usize = 300;
    let target_fps = if duration <= 10.0 {
        24.0
    } else if duration <= 20.0 {
        15.0
    } else {
        (max_frames as f64 / duration).clamp(2.0, 15.0)
    };
    let num_frames = ((duration * target_fps).ceil() as usize).clamp(1, max_frames);
    let effective_fps = (num_frames as f64 / duration).clamp(1.0, 60.0);

    let mut frames = Vec::with_capacity(num_frames);
    for i in 0..num_frames {
        let t = ((i as f64) / effective_fps).min((duration - 0.01).max(0.0));
        if i > 0 {
            let mut on_seek: Option<Closure<dyn FnMut(web_sys::Event)>> = None;
            let mut on_err: Option<Closure<dyn FnMut(web_sys::Event)>> = None;
            let promise = js_sys::Promise::new(&mut |resolve, reject| {
                let cb_ok = Closure::once(move |_ev: web_sys::Event| {
                    let _ = resolve.call0(&wasm_bindgen::JsValue::NULL);
                });
                let cb_err = Closure::once(move |_ev: web_sys::Event| {
                    let _ = reject.call1(
                        &wasm_bindgen::JsValue::NULL,
                        &wasm_bindgen::JsValue::from_str("Seek failed"),
                    );
                });
                video.set_onseeked(Some(cb_ok.as_ref().unchecked_ref()));
                video.set_onerror(Some(cb_err.as_ref().unchecked_ref()));
                on_seek = Some(cb_ok);
                on_err = Some(cb_err);
            });
            video.set_current_time(t);
            let seek_res = JsFuture::from(promise).await;
            video.set_onseeked(None);
            video.set_onerror(None);
            drop(on_seek);
            drop(on_err);
            if seek_res.is_err() {
                break;
            }
        }

        if ctx
            .draw_image_with_html_video_element_and_dw_and_dh(
                &video,
                0.0,
                0.0,
                out_w as f64,
                out_h as f64,
            )
            .is_ok()
        {
            if let Ok(img_data) = ctx.get_image_data(0.0, 0.0, out_w as f64, out_h as f64) {
                let raw_rgba = img_data.data().0;
                if raw_rgba.len() == (out_w as usize) * (out_h as usize) * 4 {
                    frames.push(Arc::new(RgbaFrame {
                        width: out_w,
                        height: out_h,
                        data: raw_rgba,
                    }));
                }
            }
        }
    }

    if frames.is_empty() {
        return Err(format!("Browser decoded 0 video frames from '{name}'."));
    }

    // Extract audio: try fast pure-Rust Symphonia first (MP4/AAC, MKV/Vorbis, OGG), then Web Audio API
    let audio = match crate::media::decode_audio_bytes(bytes.to_vec(), Some(ext)) {
        Ok(buf) => Some(buf),
        Err(_) => decode_audio_via_webaudio(bytes).await,
    };

    Ok(BrowserDecodedVideo {
        name: name.to_string(),
        width: out_w,
        height: out_h,
        fps: effective_fps,
        duration,
        frames,
        audio,
    })
}

#[cfg(target_arch = "wasm32")]
async fn decode_audio_via_webaudio(bytes: &[u8]) -> Option<AudioBuffer> {
    decode_audio_via_webaudio_result(bytes).await.ok()
}

#[cfg(target_arch = "wasm32")]
async fn decode_audio_via_webaudio_result(bytes: &[u8]) -> Result<AudioBuffer, String> {
    let ctx = web_sys::AudioContext::new()
        .map_err(|e| format!("Failed to create AudioContext: {}", format_js_error(&e)))?;
    let res = async {
        let uint8 = js_sys::Uint8Array::from(bytes);
        let array_buf = uint8.buffer();
        let promise = ctx
            .decode_audio_data(&array_buf)
            .map_err(|e| format!("decodeAudioData call failed: {}", format_js_error(&e)))?;
        let decoded_js = JsFuture::from(promise).await.map_err(|e| {
            format!(
                "Browser could not decode recorded audio: {}",
                format_js_error(&e)
            )
        })?;
        let abuf: web_sys::AudioBuffer = decoded_js
            .dyn_into()
            .map_err(|_| "Decoded result is not an AudioBuffer".to_string())?;
        let sr = abuf.sample_rate().round().max(8000.0) as u32;
        let ch = abuf.number_of_channels().clamp(1, 2) as usize;
        let len = abuf.length() as usize;
        if len == 0 {
            return Err("Decoded audio contained zero samples".to_string());
        }

        let left = abuf
            .get_channel_data(0)
            .map_err(|e| format!("Failed to read audio channel 0: {}", format_js_error(&e)))?;
        let right = if ch >= 2 {
            abuf.get_channel_data(1).ok()
        } else {
            None
        };

        let mut interleaved = Vec::with_capacity(len * ch);
        for i in 0..len {
            interleaved.push(left.get(i).copied().unwrap_or(0.0));
            if ch >= 2 {
                interleaved.push(
                    right
                        .as_ref()
                        .and_then(|r| r.get(i).copied())
                        .unwrap_or(0.0),
                );
            }
        }
        Ok(AudioBuffer::new(sr, ch as u16, interleaved))
    }
    .await;
    let _ = ctx.close();
    res
}

#[cfg(target_arch = "wasm32")]
fn format_js_error(val: &wasm_bindgen::JsValue) -> String {
    if let Some(s) = val.as_string() {
        return s;
    }
    let name = js_sys::Reflect::get(val, &"name".into())
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_default();
    let msg = js_sys::Reflect::get(val, &"message".into())
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_default();
    match name.as_str() {
        "NotAllowedError" | "PermissionDeniedError" => {
            "Microphone permission denied. Please allow microphone access in your browser."
                .to_string()
        }
        "NotFoundError" | "DevicesNotFoundError" => {
            "No microphone found. Please connect a microphone and try again.".to_string()
        }
        "NotReadableError" | "TrackStartError" => {
            "Microphone is already in use or could not be opened by the browser.".to_string()
        }
        "OverconstrainedError" => "Requested microphone constraints could not be satisfied.".to_string(),
        _ if !name.is_empty() && !msg.is_empty() => format!("{name}: {msg}"),
        _ if !msg.is_empty() => msg,
        _ if !name.is_empty() => name,
        _ => format!("{val:?}"),
    }
}

#[cfg(target_arch = "wasm32")]
fn stop_media_stream(stream: &wasm_bindgen::JsValue) {
    if let Ok(get_tracks) = js_sys::Reflect::get(stream, &"getTracks".into())
        .and_then(|v| v.dyn_into::<js_sys::Function>())
    {
        if let Ok(tracks_val) = get_tracks.call0(stream) {
            let tracks = js_sys::Array::from(&tracks_val);
            for track in tracks.iter() {
                if let Ok(stop_fn) = js_sys::Reflect::get(&track, &"stop".into())
                    .and_then(|v| v.dyn_into::<js_sys::Function>())
                {
                    let _ = stop_fn.call0(&track);
                }
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
fn stop_mediarecorder_if_active(recorder: &wasm_bindgen::JsValue) {
    let state = js_sys::Reflect::get(recorder, &"state".into())
        .ok()
        .and_then(|v| v.as_string())
        .unwrap_or_default();
    if state == "recording" || state == "paused" {
        if let Ok(stop_fn) = js_sys::Reflect::get(recorder, &"stop".into())
            .and_then(|v| v.dyn_into::<js_sys::Function>())
        {
            let _ = stop_fn.call0(recorder);
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub enum BrowserVoiceoverEvent {
    Started {
        session_id: u64,
    },
    Finished {
        session_id: u64,
        start_time: f64,
        wav_bytes: Vec<u8>,
    },
    Error {
        session_id: u64,
        error: String,
    },
}

#[cfg(target_arch = "wasm32")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrowserVoiceoverStopOutcome {
    Stopping,
    CancelledBeforeStart,
}

#[cfg(target_arch = "wasm32")]
struct VoiceoverSessionInner {
    cancelled: bool,
    stopping: bool,
    start_time: f64,
    stream: Option<wasm_bindgen::JsValue>,
    recorder: Option<wasm_bindgen::JsValue>,
}

#[cfg(target_arch = "wasm32")]
pub struct BrowserVoiceoverHandle {
    inner: std::rc::Rc<std::cell::RefCell<VoiceoverSessionInner>>,
}

#[cfg(target_arch = "wasm32")]
impl BrowserVoiceoverHandle {
    pub fn set_start_time(&self, start_time: f64) {
        self.inner.borrow_mut().start_time = start_time.max(0.0);
    }

    pub fn stop(&self) -> BrowserVoiceoverStopOutcome {
        let mut st = self.inner.borrow_mut();
        if let Some(rec) = st.recorder.clone() {
            st.stopping = true;
            drop(st);
            stop_mediarecorder_if_active(&rec);
            BrowserVoiceoverStopOutcome::Stopping
        } else {
            st.cancelled = true;
            BrowserVoiceoverStopOutcome::CancelledBeforeStart
        }
    }
}

#[cfg(target_arch = "wasm32")]
impl Drop for BrowserVoiceoverHandle {
    fn drop(&mut self) {
        let mut st = self.inner.borrow_mut();
        if st.stopping {
            return;
        }
        st.cancelled = true;
        let recorder = st.recorder.take();
        let stream = st.stream.take();
        drop(st);
        if let Some(rec) = recorder {
            stop_mediarecorder_if_active(&rec);
        }
        if let Some(s) = stream {
            stop_media_stream(&s);
        }
    }
}

/// Starts live microphone recording in the browser via `navigator.mediaDevices.getUserMedia`
/// and `MediaRecorder`, decoding the captured audio via Web Audio API and encoding standard
/// 16-bit PCM WAV bytes on stop.
#[cfg(target_arch = "wasm32")]
pub fn start_browser_voiceover<F>(
    session_id: u64,
    initial_start_time: f64,
    on_event: F,
) -> Result<BrowserVoiceoverHandle, String>
where
    F: Fn(BrowserVoiceoverEvent) + 'static,
{
    let window = web_sys::window().ok_or_else(|| "No browser window available".to_string())?;
    let navigator = js_sys::Reflect::get(&window, &"navigator".into())
        .map_err(|_| "Browser navigator is unavailable".to_string())?;
    let media_devices = js_sys::Reflect::get(&navigator, &"mediaDevices".into())
        .map_err(|_| "navigator.mediaDevices is unavailable".to_string())?;
    if media_devices.is_undefined() || media_devices.is_null() {
        return Err(
            "Microphone recording requires HTTPS or localhost (navigator.mediaDevices is unavailable)."
                .to_string(),
        );
    }
    let get_user_media: js_sys::Function =
        js_sys::Reflect::get(&media_devices, &"getUserMedia".into())
            .map_err(|_| "navigator.mediaDevices.getUserMedia is unavailable".to_string())?
            .dyn_into()
            .map_err(|_| "navigator.mediaDevices.getUserMedia is not supported".to_string())?;

    let media_recorder_ctor = js_sys::Reflect::get(&window, &"MediaRecorder".into())
        .map_err(|_| "MediaRecorder is not available in this browser".to_string())?;
    if media_recorder_ctor.is_undefined() || media_recorder_ctor.is_null() {
        return Err("This browser does not support MediaRecorder audio capture.".to_string());
    }
    let ctor_fn: js_sys::Function = media_recorder_ctor
        .clone()
        .dyn_into()
        .map_err(|_| "MediaRecorder is not a constructor".to_string())?;

    // Initiate getUserMedia synchronously inside the user-click call stack so browsers
    // with strict user-gesture checks (e.g. Safari) accept the microphone permission prompt.
    let constraints = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&constraints, &"audio".into(), &wasm_bindgen::JsValue::TRUE);
    let _ = js_sys::Reflect::set(&constraints, &"video".into(), &wasm_bindgen::JsValue::FALSE);
    let gum_promise_val = get_user_media
        .call1(&media_devices, &constraints)
        .map_err(|e| format_js_error(&e))?;
    let gum_promise: js_sys::Promise = gum_promise_val
        .dyn_into()
        .map_err(|_| "getUserMedia did not return a Promise".to_string())?;

    let inner = std::rc::Rc::new(std::cell::RefCell::new(VoiceoverSessionInner {
        cancelled: false,
        stopping: false,
        start_time: initial_start_time.max(0.0),
        stream: None,
        recorder: None,
    }));
    let handle = BrowserVoiceoverHandle {
        inner: inner.clone(),
    };

    wasm_bindgen_futures::spawn_local(async move {
        let stream = match JsFuture::from(gum_promise).await {
            Ok(s) => s,
            Err(e) => {
                if !inner.borrow().cancelled {
                    on_event(BrowserVoiceoverEvent::Error {
                        session_id,
                        error: format_js_error(&e),
                    });
                }
                return;
            }
        };

        // If user cancelled while waiting for microphone permission, release the mic immediately.
        if inner.borrow().cancelled {
            stop_media_stream(&stream);
            return;
        }

        // Choose best browser-supported audio MIME type
        let candidates = [
            "audio/webm;codecs=opus",
            "audio/webm",
            "audio/mp4;codecs=mp4a.40.2",
            "audio/mp4",
            "audio/ogg;codecs=opus",
            "audio/ogg",
        ];
        let is_supported_fn = js_sys::Reflect::get(&media_recorder_ctor, &"isTypeSupported".into())
            .ok()
            .and_then(|v| v.dyn_into::<js_sys::Function>().ok());
        let mut chosen_mime: Option<String> = None;
        if let Some(check_fn) = is_supported_fn {
            for &cand in &candidates {
                if let Ok(res) = check_fn.call1(&media_recorder_ctor, &cand.into()) {
                    if res.as_bool().unwrap_or(false) {
                        chosen_mime = Some(cand.to_string());
                        break;
                    }
                }
            }
        }

        let args = js_sys::Array::new();
        args.push(&stream);
        if let Some(ref mime) = chosen_mime {
            let opts = js_sys::Object::new();
            let _ = js_sys::Reflect::set(&opts, &"mimeType".into(), &mime.clone().into());
            args.push(&opts);
        }

        let recorder = match js_sys::Reflect::construct(&ctor_fn, &args) {
            Ok(rec) => rec,
            Err(e) => {
                stop_media_stream(&stream);
                on_event(BrowserVoiceoverEvent::Error {
                    session_id,
                    error: format!("Failed to create MediaRecorder: {}", format_js_error(&e)),
                });
                return;
            }
        };

        let chunks = js_sys::Array::new();
        let chunks_cb = chunks.clone();
        let on_data = Closure::wrap(Box::new(move |ev: web_sys::Event| {
            if let Ok(data) = js_sys::Reflect::get(&ev, &"data".into()) {
                let size = js_sys::Reflect::get(&data, &"size".into())
                    .ok()
                    .and_then(|v| v.as_f64())
                    .unwrap_or(0.0);
                if size > 0.0 {
                    chunks_cb.push(&data);
                }
            }
        }) as Box<dyn FnMut(web_sys::Event)>);
        let _ = js_sys::Reflect::set(
            &recorder,
            &"ondataavailable".into(),
            on_data.as_ref().unchecked_ref(),
        );

        let mut on_stop_holder: Option<Closure<dyn FnMut(web_sys::Event)>> = None;
        let mut on_err_holder: Option<Closure<dyn FnMut(web_sys::Event)>> = None;
        let stop_promise = js_sys::Promise::new(&mut |resolve, reject| {
            let mut resolve_opt = Some(resolve);
            let cb_stop = Closure::wrap(Box::new(move |_ev: web_sys::Event| {
                if let Some(res_fn) = resolve_opt.take() {
                    let _ = res_fn.call0(&wasm_bindgen::JsValue::NULL);
                }
            }) as Box<dyn FnMut(web_sys::Event)>);
            let _ = js_sys::Reflect::set(
                &recorder,
                &"onstop".into(),
                cb_stop.as_ref().unchecked_ref(),
            );
            on_stop_holder = Some(cb_stop);

            let mut reject_opt = Some(reject);
            let cb_err = Closure::wrap(Box::new(move |ev: web_sys::Event| {
                if let Some(rej_fn) = reject_opt.take() {
                    let err_val = js_sys::Reflect::get(&ev, &"error".into())
                        .ok()
                        .filter(|v| !v.is_undefined() && !v.is_null())
                        .unwrap_or_else(|| ev.into());
                    let msg = format_js_error(&err_val);
                    let _ = rej_fn.call1(
                        &wasm_bindgen::JsValue::NULL,
                        &wasm_bindgen::JsValue::from_str(&msg),
                    );
                }
            }) as Box<dyn FnMut(web_sys::Event)>);
            let _ = js_sys::Reflect::set(
                &recorder,
                &"onerror".into(),
                cb_err.as_ref().unchecked_ref(),
            );
            on_err_holder = Some(cb_err);
        });

        // Start MediaRecorder with 250ms timeslice so chunks flush smoothly
        let start_res = js_sys::Reflect::get(&recorder, &"start".into())
            .and_then(|v| v.dyn_into::<js_sys::Function>().map_err(|_| wasm_bindgen::JsValue::from_str("MediaRecorder.start is not callable")))
            .and_then(|start_fn| start_fn.call1(&recorder, &wasm_bindgen::JsValue::from_f64(250.0)));
        if let Err(e) = start_res {
            let _ = js_sys::Reflect::set(&recorder, &"ondataavailable".into(), &wasm_bindgen::JsValue::NULL);
            let _ = js_sys::Reflect::set(&recorder, &"onstop".into(), &wasm_bindgen::JsValue::NULL);
            let _ = js_sys::Reflect::set(&recorder, &"onerror".into(), &wasm_bindgen::JsValue::NULL);
            drop(on_stop_holder);
            drop(on_err_holder);
            drop(on_data);
            stop_media_stream(&stream);
            on_event(BrowserVoiceoverEvent::Error {
                session_id,
                error: format!("MediaRecorder.start failed: {}", format_js_error(&e)),
            });
            return;
        }

        {
            let mut st = inner.borrow_mut();
            st.stream = Some(stream.clone());
            st.recorder = Some(recorder.clone());
        }
        on_event(BrowserVoiceoverEvent::Started { session_id });

        // Wait until user clicks Stop (or microphone ends / errors)
        let stop_res = JsFuture::from(stop_promise).await;

        // Clean up event handlers & release microphone immediately
        let _ = js_sys::Reflect::set(&recorder, &"ondataavailable".into(), &wasm_bindgen::JsValue::NULL);
        let _ = js_sys::Reflect::set(&recorder, &"onstop".into(), &wasm_bindgen::JsValue::NULL);
        let _ = js_sys::Reflect::set(&recorder, &"onerror".into(), &wasm_bindgen::JsValue::NULL);
        drop(on_stop_holder);
        drop(on_err_holder);
        drop(on_data);
        stop_media_stream(&stream);

        let (cancelled, start_time) = {
            let mut st = inner.borrow_mut();
            st.stream = None;
            st.recorder = None;
            (st.cancelled, st.start_time)
        };
        if cancelled {
            return;
        }

        if let Err(e) = stop_res {
            on_event(BrowserVoiceoverEvent::Error {
                session_id,
                error: format!("Voiceover recording error: {}", format_js_error(&e)),
            });
            return;
        }

        if chunks.length() == 0 {
            on_event(BrowserVoiceoverEvent::Error {
                session_id,
                error: "Voiceover recording was empty (check microphone permissions/device)."
                    .to_string(),
            });
            return;
        }

        let actual_mime = js_sys::Reflect::get(&recorder, &"mimeType".into())
            .ok()
            .and_then(|v| v.as_string())
            .filter(|s| !s.is_empty())
            .or(chosen_mime);
        let props = web_sys::BlobPropertyBag::new();
        if let Some(ref mime) = actual_mime {
            props.set_type(mime);
        }
        let blob = match web_sys::Blob::new_with_blob_sequence_and_options(&chunks, &props) {
            Ok(b) => b,
            Err(e) => {
                on_event(BrowserVoiceoverEvent::Error {
                    session_id,
                    error: format!("Failed to assemble voiceover Blob: {}", format_js_error(&e)),
                });
                return;
            }
        };

        let ab_val = match JsFuture::from(blob.array_buffer()).await {
            Ok(v) => v,
            Err(e) => {
                on_event(BrowserVoiceoverEvent::Error {
                    session_id,
                    error: format!("Failed to read recorded audio bytes: {}", format_js_error(&e)),
                });
                return;
            }
        };
        let recorded_bytes = js_sys::Uint8Array::new(&ab_val).to_vec();
        if recorded_bytes.is_empty() {
            on_event(BrowserVoiceoverEvent::Error {
                session_id,
                error: "Voiceover recording was empty (check microphone permissions/device)."
                    .to_string(),
            });
            return;
        }

        let ext_hint = actual_mime.as_deref().map(|m| {
            if m.contains("mp4") {
                "m4a"
            } else if m.contains("ogg") {
                "ogg"
            } else if m.contains("wav") {
                "wav"
            } else {
                "webm"
            }
        });

        let decoded_buf = match decode_audio_via_webaudio_result(&recorded_bytes).await {
            Ok(buf) => buf,
            Err(webaudio_err) => {
                match crate::media::decode_audio_bytes(recorded_bytes, ext_hint) {
                    Ok(buf) => buf,
                    Err(symphonia_err) => {
                        on_event(BrowserVoiceoverEvent::Error {
                            session_id,
                            error: format!(
                                "Could not decode recorded microphone audio ({webaudio_err}; {symphonia_err})"
                            ),
                        });
                        return;
                    }
                }
            }
        };

        match crate::audio::encode_audio_buffer_to_wav(&decoded_buf) {
            Ok(wav_bytes) => {
                on_event(BrowserVoiceoverEvent::Finished {
                    session_id,
                    start_time,
                    wav_bytes,
                });
            }
            Err(e) => {
                on_event(BrowserVoiceoverEvent::Error {
                    session_id,
                    error: format!("Failed to encode recorded voiceover WAV: {e}"),
                });
            }
        }
    });

    Ok(handle)
}

/// Triggers a browser file download from an in-memory byte slice using a temporary Blob URL.
#[cfg(target_arch = "wasm32")]
pub fn trigger_browser_download(
    filename: &str,
    mime_type: &str,
    bytes: &[u8],
) -> Result<(), String> {
    let window = web_sys::window().ok_or_else(|| "No browser window available".to_string())?;
    let document = window
        .document()
        .ok_or_else(|| "No browser document available".to_string())?;

    let uint8 = js_sys::Uint8Array::from(bytes);
    let array = js_sys::Array::new();
    array.push(&uint8.buffer());

    let props = web_sys::BlobPropertyBag::new();
    props.set_type(mime_type);

    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&array, &props)
        .map_err(|e| format!("Failed to create Blob: {e:?}"))?;

    let url = web_sys::Url::create_object_url_with_blob(&blob)
        .map_err(|e| format!("Failed to create Object URL: {e:?}"))?;

    let anchor = document
        .create_element("a")
        .map_err(|e| format!("Failed to create anchor element: {e:?}"))?
        .dyn_into::<web_sys::HtmlAnchorElement>()
        .map_err(|_| "Element is not HtmlAnchorElement".to_string())?;

    anchor.set_href(&url);
    anchor.set_download(filename);
    let _ = anchor.set_attribute("style", "display:none");

    if let Some(body) = document.body() {
        let _ = body.append_child(&anchor);
        anchor.click();
        let _ = body.remove_child(&anchor);
    } else {
        anchor.click();
    }

    let _ = web_sys::Url::revoke_object_url(&url);
    Ok(())
}

/// Browser-native WebM (VP9/VP8) or MP4 (H.264) export using HTML5 `<canvas>.captureStream()`,
/// Web Audio API `MediaStreamAudioDestinationNode`, and `MediaRecorder` / WebCodecs browser encoders.
#[cfg(target_arch = "wasm32")]
pub async fn export_video_via_browser_mediarecorder(
    project: crate::model::Project,
    cache: std::sync::Arc<crate::media::MediaCache>,
    fonts: std::sync::Arc<crate::compositor::FontRegistry>,
    settings: crate::model::ExportSettings,
) -> Result<(String, String, Vec<u8>), String> {
    let window = web_sys::window().ok_or_else(|| "No browser window available".to_string())?;
    let document = window
        .document()
        .ok_or_else(|| "No browser document available".to_string())?;

    let media_recorder_ctor = js_sys::Reflect::get(&window, &"MediaRecorder".into())
        .map_err(|_| "MediaRecorder is not available in this browser".to_string())?;
    if media_recorder_ctor.is_undefined() || media_recorder_ctor.is_null() {
        return Err("Browser does not support MediaRecorder video export; use AVI, GIF, or PNG Sequence instead.".to_string());
    }

    let is_mp4 = settings.format == crate::model::ExportFormat::Mp4H264;
    let candidates: &[&str] = if is_mp4 {
        &[
            "video/mp4;codecs=avc1.42E01E,mp4a.40.2",
            "video/mp4;codecs=avc1",
            "video/mp4",
            "video/webm;codecs=vp9,opus",
            "video/webm;codecs=vp8,opus",
            "video/webm",
        ]
    } else {
        &[
            "video/webm;codecs=vp9,opus",
            "video/webm;codecs=vp8,opus",
            "video/webm",
        ]
    };

    let is_supported_fn = js_sys::Reflect::get(&media_recorder_ctor, &"isTypeSupported".into())
        .ok()
        .and_then(|v| v.dyn_into::<js_sys::Function>().ok());

    let mut chosen_mime = if is_mp4 {
        "video/mp4".to_string()
    } else {
        "video/webm".to_string()
    };
    if let Some(check_fn) = is_supported_fn {
        for &cand in candidates {
            if let Ok(res) = check_fn.call1(&media_recorder_ctor, &cand.into()) {
                if res.as_bool().unwrap_or(false) {
                    chosen_mime = cand.to_string();
                    break;
                }
            }
        }
    }

    let (range_start, range_end) = crate::export::export_time_range(&project, &settings);
    let duration = (range_end - range_start).max(0.1);
    let fps = settings.fps.clamp(5.0, 60.0);
    let total_frames = ((duration * fps).ceil() as u64).max(1);
    let out_w = (settings.width.max(16) / 2) * 2;
    let out_h = (settings.height.max(16) / 2) * 2;

    let canvas: web_sys::HtmlCanvasElement = document
        .create_element("canvas")
        .map_err(|e| format!("Failed to create export canvas: {e:?}"))?
        .dyn_into()
        .map_err(|_| "Not HtmlCanvasElement".to_string())?;
    canvas.set_width(out_w);
    canvas.set_height(out_h);

    let ctx: web_sys::CanvasRenderingContext2d = canvas
        .get_context("2d")
        .map_err(|e| format!("Failed to get 2D context: {e:?}"))?
        .ok_or_else(|| "2D context unavailable".to_string())?
        .dyn_into()
        .map_err(|_| "Not CanvasRenderingContext2d".to_string())?;

    // Obtain MediaStream from canvas.captureStream(fps)
    let capture_fn: js_sys::Function = js_sys::Reflect::get(&canvas, &"captureStream".into())
        .map_err(|_| "canvas.captureStream is unsupported in this browser".to_string())?
        .dyn_into()
        .map_err(|_| "captureStream is not callable".to_string())?;
    let stream = capture_fn
        .call1(&canvas, &wasm_bindgen::JsValue::from_f64(fps))
        .map_err(|e| format!("captureStream failed: {e:?}"))?;

    // Optionally attach mixed Web Audio track to the MediaStream
    let mut audio_ctx_opt: Option<web_sys::AudioContext> = None;
    if settings.include_audio {
        let sr = project.sample_rate.max(8000);
        let num_audio_frames = (duration * sr as f64).ceil() as usize;
        let mixed = crate::audio::mix_audio_range(&project, &cache, range_start, num_audio_frames, sr);
        if mixed.iter().any(|s| s.abs() > 1e-4) {
            if let Ok(actx) = web_sys::AudioContext::new() {
                if let Ok(dest_fn) = js_sys::Reflect::get(&actx, &"createMediaStreamDestination".into())
                    .and_then(|v| v.dyn_into::<js_sys::Function>())
                {
                    if let Ok(dest) = dest_fn.call0(&actx) {
                        if let Ok(abuf) = actx.create_buffer(2, num_audio_frames as u32, sr as f32) {
                            let mut left = Vec::with_capacity(num_audio_frames);
                            let mut right = Vec::with_capacity(num_audio_frames);
                            for c in mixed.chunks_exact(2) {
                                left.push(c[0]);
                                right.push(c[1]);
                            }
                            let _ = abuf.copy_to_channel(&left, 0);
                            let _ = abuf.copy_to_channel(&right, 1);
                            if let Ok(src) = actx.create_buffer_source() {
                                src.set_buffer(Some(&abuf));
                                if let Ok(connect_fn) = js_sys::Reflect::get(&src, &"connect".into())
                                    .and_then(|v| v.dyn_into::<js_sys::Function>())
                                {
                                    let _ = connect_fn.call1(&src, &dest);
                                    let _ = src.start();
                                    // Add audio tracks to canvas stream
                                    if let Ok(astream) = js_sys::Reflect::get(&dest, &"stream".into()) {
                                        if let Ok(get_at) = js_sys::Reflect::get(&astream, &"getAudioTracks".into())
                                            .and_then(|v| v.dyn_into::<js_sys::Function>())
                                        {
                                            if let Ok(tracks_val) = get_at.call0(&astream) {
                                                let tracks_arr = js_sys::Array::from(&tracks_val);
                                                if let Ok(add_track) = js_sys::Reflect::get(&stream, &"addTrack".into())
                                                    .and_then(|v| v.dyn_into::<js_sys::Function>())
                                                {
                                                    for t in tracks_arr.iter() {
                                                        let _ = add_track.call1(&stream, &t);
                                                    }
                                                }
                                            }
                                        }
                                    }
                                    audio_ctx_opt = Some(actx);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    // Construct MediaRecorder(stream, { mimeType, videoBitsPerSecond })
    let opts = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&opts, &"mimeType".into(), &chosen_mime.clone().into());
    let bps = if settings.rate_control == crate::model::RateControlMode::TargetBitrate {
        (settings.video_bitrate_kbps.clamp(300, 50_000) as f64) * 1000.0
    } else {
        ((settings.quality as f64 / 100.0).clamp(0.2, 1.0) * 8_000_000.0) as f64
    };
    let _ = js_sys::Reflect::set(&opts, &"videoBitsPerSecond".into(), &bps.into());

    let args = js_sys::Array::new();
    args.push(&stream);
    args.push(&opts);
    let ctor_fn: js_sys::Function = media_recorder_ctor
        .dyn_into()
        .map_err(|_| "MediaRecorder is not a constructor".to_string())?;
    let recorder = js_sys::Reflect::construct(&ctor_fn, &args)
        .map_err(|e| format!("Failed to create MediaRecorder: {e:?}"))?;

    let chunks = js_sys::Array::new();
    let chunks_cb = chunks.clone();
    let on_data = Closure::wrap(Box::new(move |ev: web_sys::Event| {
        if let Ok(data) = js_sys::Reflect::get(&ev, &"data".into()) {
            let size = js_sys::Reflect::get(&data, &"size".into())
                .ok()
                .and_then(|v| v.as_f64())
                .unwrap_or(0.0);
            if size > 0.0 {
                chunks_cb.push(&data);
            }
        }
    }) as Box<dyn FnMut(web_sys::Event)>);
    let _ = js_sys::Reflect::set(
        &recorder,
        &"ondataavailable".into(),
        on_data.as_ref().unchecked_ref(),
    );

    let mut on_stop_holder: Option<Closure<dyn FnMut(web_sys::Event)>> = None;
    let stop_promise = js_sys::Promise::new(&mut |resolve, _reject| {
        let cb = Closure::once(move |_ev: web_sys::Event| {
            let _ = resolve.call0(&wasm_bindgen::JsValue::NULL);
        });
        let _ = js_sys::Reflect::set(&recorder, &"onstop".into(), cb.as_ref().unchecked_ref());
        on_stop_holder = Some(cb);
    });

    // Start MediaRecorder
    let start_fn: js_sys::Function = js_sys::Reflect::get(&recorder, &"start".into())
        .map_err(|_| "MediaRecorder.start missing".to_string())?
        .dyn_into()
        .map_err(|_| "MediaRecorder.start not callable".to_string())?;
    start_fn
        .call0(&recorder)
        .map_err(|e| format!("MediaRecorder.start failed: {e:?}"))?;

    // Paint composited frames paced to target FPS
    let frame_ms = (1000.0 / fps).max(16.0);
    for idx in 0..total_frames {
        let t = range_start + (idx as f64) / fps;
        let frame = crate::export::render_export_frame(
            &project,
            &cache,
            &fonts,
            &settings,
            t,
            out_w,
            out_h,
        );
        if let Ok(img) = web_sys::ImageData::new_with_u8_clamped_array_and_sh(
            wasm_bindgen::Clamped(frame.data.as_slice()),
            out_w,
            out_h,
        ) {
            let _ = ctx.put_image_data(&img, 0.0, 0.0);
        }
        // Yield for frame pacing so MediaRecorder captures each frame smoothly
        let delay = js_sys::Promise::new(&mut |resolve, _| {
            let _ = window.set_timeout_with_callback_and_timeout_and_arguments_0(
                &resolve,
                frame_ms.round() as i32,
            );
        });
        let _ = JsFuture::from(delay).await;
    }

    // Stop MediaRecorder and wait for final chunks
    let stop_fn: js_sys::Function = js_sys::Reflect::get(&recorder, &"stop".into())
        .map_err(|_| "MediaRecorder.stop missing".to_string())?
        .dyn_into()
        .map_err(|_| "MediaRecorder.stop not callable".to_string())?;
    let _ = stop_fn.call0(&recorder);
    let _ = JsFuture::from(stop_promise).await;
    drop(on_stop_holder);
    drop(on_data);
    if let Some(actx) = audio_ctx_opt {
        let _ = actx.close();
    }

    let props = web_sys::BlobPropertyBag::new();
    props.set_type(&chosen_mime);
    let blob = web_sys::Blob::new_with_blob_sequence_and_options(&chunks, &props)
        .map_err(|e| format!("Failed to assemble video Blob: {e:?}"))?;
    let ab_promise = blob.array_buffer();
    let ab_val = JsFuture::from(ab_promise)
        .await
        .map_err(|e| format!("Failed to read exported video bytes: {e:?}"))?;
    let bytes = js_sys::Uint8Array::new(&ab_val).to_vec();

    let ext = if chosen_mime.contains("mp4") { "mp4" } else { "webm" };
    let stem = settings
        .output_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("video_export");
    let filename = format!("{stem}.{ext}");
    Ok((filename, chosen_mime, bytes))
}
