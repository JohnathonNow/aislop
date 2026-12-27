#[cfg(target_arch = "wasm32")]
use wasm_bindgen::JsCast;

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
