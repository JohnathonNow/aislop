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
    let ctx = web_sys::AudioContext::new().ok()?;
    let uint8 = js_sys::Uint8Array::from(bytes);
    let array_buf = uint8.buffer();
    let promise = ctx.decode_audio_data(&array_buf).ok()?;
    let decoded_js = JsFuture::from(promise).await.ok()?;
    let abuf: web_sys::AudioBuffer = decoded_js.dyn_into().ok()?;
    let sr = abuf.sample_rate().round().max(8000.0) as u32;
    let ch = abuf.number_of_channels().clamp(1, 2) as usize;
    let len = abuf.length() as usize;
    if len == 0 {
        let _ = ctx.close();
        return None;
    }

    let left = abuf.get_channel_data(0).ok()?;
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
    let _ = ctx.close();
    Some(AudioBuffer::new(sr, ch as u16, interleaved))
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
