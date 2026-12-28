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
