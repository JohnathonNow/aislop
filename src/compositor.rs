use crate::media::{MediaCache, RgbaFrame};
use crate::model::{
    BlendMode, ChromaKeyFilter, Clip, ClipContent, ClipId, ClipMask, CropRect, DrawingProperties,
    DrawingStroke, DrawingTool, MaskShape, Project, TextAlign, TextAnimationKind, TextProperties,
    Track, TrackKind, Transform, TransitionKind,
};
use ab_glyph::{Font, FontArc, PxScale, ScaleFont};
use std::collections::HashMap;
#[cfg(not(target_arch = "wasm32"))]
use std::path::Path;

/// Holds loaded TrueType/OpenType fonts for cross-platform text rendering (Linux & Windows).
pub struct FontRegistry {
    fonts: HashMap<String, FontArc>,
    order: Vec<String>,
}

impl Default for FontRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl FontRegistry {
    pub fn new() -> Self {
        let mut reg = Self {
            fonts: HashMap::new(),
            order: Vec::new(),
        };

        // 1. Always load egui's bundled cross-platform TTF fonts first so text works everywhere!
        let egui_fonts = egui::FontDefinitions::default();
        if let Some(data) = egui_fonts.font_data.get("Ubuntu-Light") {
            if let Ok(font) = FontArc::try_from_vec(data.font.as_ref().to_vec()) {
                reg.insert("Default Sans", font);
            }
        }
        if let Some(data) = egui_fonts.font_data.get("Hack") {
            if let Ok(font) = FontArc::try_from_vec(data.font.as_ref().to_vec()) {
                reg.insert("Monospace (Hack)", font);
            }
        }

        // 2. Probe common system fonts on Linux and Windows (native only).
        #[cfg(not(target_arch = "wasm32"))]
        {
            let candidates: &[(&str, &[&str])] = &[
                (
                    "Sans Bold",
                    &[
                        "/usr/share/fonts/truetype/dejavu/DejaVuSans-Bold.ttf",
                        "/usr/share/fonts/TTF/DejaVuSans-Bold.ttf",
                        "C:\\Windows\\Fonts\\arialbd.ttf",
                        "C:\\Windows\\Fonts\\segoeuib.ttf",
                    ],
                ),
                (
                    "Sans Regular",
                    &[
                        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
                        "/usr/share/fonts/TTF/DejaVuSans.ttf",
                        "C:\\Windows\\Fonts\\arial.ttf",
                        "C:\\Windows\\Fonts\\segoeui.ttf",
                    ],
                ),
                (
                    "Serif Bold",
                    &[
                        "/usr/share/fonts/truetype/dejavu/DejaVuSerif-Bold.ttf",
                        "/usr/share/fonts/TTF/DejaVuSerif-Bold.ttf",
                        "C:\\Windows\\Fonts\\timesbd.ttf",
                        "C:\\Windows\\Fonts\\georgiab.ttf",
                    ],
                ),
                (
                    "Serif Regular",
                    &[
                        "/usr/share/fonts/truetype/dejavu/DejaVuSerif.ttf",
                        "/usr/share/fonts/TTF/DejaVuSerif.ttf",
                        "C:\\Windows\\Fonts\\times.ttf",
                        "C:\\Windows\\Fonts\\georgia.ttf",
                    ],
                ),
                (
                    "Mono Bold",
                    &[
                        "/usr/share/fonts/truetype/dejavu/DejaVuSansMono-Bold.ttf",
                        "/usr/share/fonts/TTF/DejaVuSansMono-Bold.ttf",
                        "C:\\Windows\\Fonts\\consolab.ttf",
                    ],
                ),
            ];

            for (label, paths) in candidates {
                for p in *paths {
                    if Path::new(p).is_file() {
                        if let Ok(bytes) = std::fs::read(p) {
                            if let Ok(font) = FontArc::try_from_vec(bytes) {
                                reg.insert(label, font);
                                break;
                            }
                        }
                    }
                }
            }
        }

        reg
    }

    fn insert(&mut self, name: &str, font: FontArc) {
        if !self.fonts.contains_key(name) {
            self.order.push(name.to_string());
            self.fonts.insert(name.to_string(), font);
        }
    }

    pub fn font_names(&self) -> &[String] {
        &self.order
    }

    pub fn get(&self, name: &str) -> Option<&FontArc> {
        self.fonts
            .get(name)
            .or_else(|| self.order.first().and_then(|k| self.fonts.get(k)))
    }
}

/// Renders a single composited RGBA8 frame at `timeline_time` in resolution `(out_w, out_h)`.
/// Always uses full-resolution sources (for exports & crisp captures).
pub fn render_frame(
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    timeline_time: f64,
    out_w: u32,
    out_h: u32,
) -> RgbaFrame {
    render_frame_with_proxy(project, cache, fonts, timeline_time, out_w, out_h, false)
}

/// Renders a composited RGBA8 frame at `timeline_time`, optionally using lightweight proxy media for preview.
pub fn render_frame_with_proxy(
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    timeline_time: f64,
    out_w: u32,
    out_h: u32,
    use_proxy: bool,
) -> RgbaFrame {
    let out_w = out_w.max(2);
    let out_h = out_h.max(2);
    let mut canvas = RgbaFrame::new(out_w, out_h, project.background_color);
    render_tracks_onto(
        &mut canvas,
        &project.tracks,
        project,
        cache,
        fonts,
        timeline_time,
        out_w,
        out_h,
        use_proxy,
        0,
    );
    canvas
}

#[allow(clippy::too_many_arguments)]
fn render_tracks_onto(
    canvas: &mut RgbaFrame,
    tracks: &[Track],
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    timeline_time: f64,
    out_w: u32,
    out_h: u32,
    use_proxy: bool,
    depth: usize,
) {
    if depth > 6 {
        return;
    }

    // Composite Video tracks from lowest index (background) to highest index (foreground).
    for track in tracks {
        if track.kind != TrackKind::Video || project.is_track_effectively_hidden(track) {
            continue;
        }

        let has_track_fx = track.has_active_effects();
        let mut track_layer = if has_track_fx {
            Some(RgbaFrame::new(out_w, out_h, [0, 0, 0, 0]))
        } else {
            None
        };

        // First identify any clips consumed as the outgoing "from" frame by a following
        // adjacent/overlapping clip's active transition_in so they aren't drawn twice.
        let mut consumed_as_from: Vec<ClipId> = Vec::new();
        for clip in &track.clips {
            if !clip.is_active_at(timeline_time) || !clip.is_visual() {
                continue;
            }
            if matches!(clip.content, ClipContent::Adjustment) {
                continue;
            }
            let (in_d, _) = clip.effective_transition_durations();
            let local_time = (timeline_time - clip.start_time).max(0.0);
            if in_d > 1e-4 && local_time < in_d {
                if let Some(prev) = find_transition_predecessor(&track.clips, clip) {
                    consumed_as_from.push(prev.id);
                }
            }
        }

        for clip in &track.clips {
            if !clip.is_active_at(timeline_time) || !clip.is_visual() {
                continue;
            }
            if consumed_as_from.contains(&clip.id) {
                continue;
            }

            // Adjustment layers grade/filter the current composited canvas directly
            if matches!(clip.content, ClipContent::Adjustment) {
                if let Some(tl) = track_layer.as_mut() {
                    crate::effects::apply_video_effects(tl, &track.effects, timeline_time);
                    composite_over_layer_mode(canvas, tl, BlendMode::Normal);
                    *tl = RgbaFrame::new(out_w, out_h, [0, 0, 0, 0]);
                }
                apply_adjustment_clip(canvas, clip, timeline_time);
                continue;
            }

            let target_canvas = track_layer.as_mut().unwrap_or(canvas);

            let local_time = (timeline_time - clip.start_time).max(0.0);
            let (in_d, out_d) = clip.effective_transition_durations();

            if in_d > 1e-4 && local_time < in_d {
                let raw_p = (local_time / in_d).clamp(0.0, 1.0) as f32;
                let p = clip.transition_in.easing.apply(raw_p);
                let mut to_layer = RgbaFrame::new(out_w, out_h, [0, 0, 0, 0]);
                render_clip_onto(
                    &mut to_layer,
                    project,
                    cache,
                    fonts,
                    clip,
                    timeline_time,
                    out_w,
                    out_h,
                    use_proxy,
                    depth,
                );
                if let Some(prev) = find_transition_predecessor(&track.clips, clip) {
                    let mut from_layer = RgbaFrame::new(out_w, out_h, [0, 0, 0, 0]);
                    render_clip_onto(
                        &mut from_layer,
                        project,
                        cache,
                        fonts,
                        prev,
                        timeline_time,
                        out_w,
                        out_h,
                        use_proxy,
                        depth,
                    );
                    composite_transition(
                        target_canvas,
                        Some(&from_layer),
                        Some(&to_layer),
                        clip.transition_in.kind,
                        p,
                    );
                } else {
                    composite_transition(
                        target_canvas,
                        None,
                        Some(&to_layer),
                        clip.transition_in.kind,
                        p,
                    );
                }
            } else if out_d > 1e-4 && local_time > clip.duration - out_d {
                let raw_p =
                    ((local_time - (clip.duration - out_d)) / out_d).clamp(0.0, 1.0) as f32;
                let p = clip.transition_out.easing.apply(raw_p);
                let mut from_layer = RgbaFrame::new(out_w, out_h, [0, 0, 0, 0]);
                render_clip_onto(
                    &mut from_layer,
                    project,
                    cache,
                    fonts,
                    clip,
                    timeline_time,
                    out_w,
                    out_h,
                    use_proxy,
                    depth,
                );
                composite_transition(
                    target_canvas,
                    Some(&from_layer),
                    None,
                    clip.transition_out.kind,
                    p,
                );
            } else {
                render_clip_onto(
                    target_canvas,
                    project,
                    cache,
                    fonts,
                    clip,
                    timeline_time,
                    out_w,
                    out_h,
                    use_proxy,
                    depth,
                );
            }
        }

        if let Some(mut tl) = track_layer {
            crate::effects::apply_video_effects(&mut tl, &track.effects, timeline_time);
            composite_over_layer_mode(canvas, &tl, BlendMode::Normal);
        }
    }
}

/// Applies an Adjustment Layer clip to all pixels already composited on `canvas`.
fn apply_adjustment_clip(canvas: &mut RgbaFrame, clip: &Clip, timeline_time: f64) {
    let local_time = (timeline_time - clip.start_time).clamp(0.0, clip.duration.max(0.0));
    let transform = clip.evaluate_transform(clip.start_time + local_time);
    let mut opacity = transform.opacity.clamp(0.0, 1.0);
    // Respect fade-in/out transitions as opacity ramps on adjustment layers
    let (in_d, out_d) = clip.effective_transition_durations();
    if in_d > 1e-4 && local_time < in_d {
        let p = clip
            .transition_in
            .easing
            .apply((local_time / in_d).clamp(0.0, 1.0) as f32);
        opacity *= p;
    } else if out_d > 1e-4 && local_time > clip.duration - out_d {
        let p = clip
            .transition_out
            .easing
            .apply(((local_time - (clip.duration - out_d)) / out_d).clamp(0.0, 1.0) as f32);
        opacity *= 1.0 - p;
    }
    if opacity <= 0.001 || (!clip.has_active_effects() && clip.blend_mode == BlendMode::Normal) {
        return;
    }

    let mut graded = canvas.clone();
    if clip.has_active_effects() {
        crate::effects::apply_video_effects(&mut graded, &clip.effects, local_time);
    }
    if clip.crop.is_active() || clip.mask.is_active() {
        graded = apply_crop_and_mask(&graded, &clip.crop, &clip.mask);
    }
    if opacity < 0.999 {
        for px in graded.data.chunks_exact_mut(4) {
            px[3] = (px[3] as f32 * opacity).round().clamp(0.0, 255.0) as u8;
        }
    }
    if clip.blend_mode == BlendMode::Normal && !clip.crop.is_active() && !clip.mask.is_active() && opacity >= 0.999 {
        *canvas = graded;
    } else {
        composite_over_layer_mode(canvas, &graded, clip.blend_mode);
    }
}

fn find_transition_predecessor<'a>(clips: &'a [Clip], incoming: &Clip) -> Option<&'a Clip> {
    clips
        .iter()
        .filter(|c| {
            c.id != incoming.id
                && c.is_visual()
                && !matches!(c.content, ClipContent::Adjustment)
                && c.start_time < incoming.start_time
                && ((incoming.start_time - c.end_time()).abs() <= 0.06
                    || c.end_time() > incoming.start_time)
        })
        .max_by(|a, b| {
            a.end_time()
                .partial_cmp(&b.end_time())
                .unwrap_or(std::cmp::Ordering::Equal)
        })
}

#[allow(clippy::too_many_arguments)]
fn render_clip_onto(
    dst: &mut RgbaFrame,
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    clip: &Clip,
    timeline_time: f64,
    out_w: u32,
    out_h: u32,
    use_proxy: bool,
    depth: usize,
) {
    let local_time = (timeline_time - clip.start_time).clamp(0.0, clip.duration.max(0.0));
    let transform = clip.evaluate_transform(clip.start_time + local_time);
    if transform.opacity <= 0.001 {
        return;
    }

    match &clip.content {
        ClipContent::Video { asset_id, .. } | ClipContent::Image { asset_id } => {
            if let Some(asset) = project.get_asset(*asset_id) {
                let source_time = clip.source_time_at(timeline_time, asset.duration);
                let frame_opt = if clip.frame_blending && matches!(clip.content, ClipContent::Video { .. }) {
                    cache.get_visual_frame_blended(asset, source_time, out_w, out_h, use_proxy)
                } else {
                    cache.get_visual_frame_with_proxy(asset, source_time, out_w, out_h, use_proxy)
                };
                if let Some(src) = frame_opt {
                    let has_chroma = clip.chroma_key.enabled;
                    let has_effects = clip.has_active_effects();
                    let has_crop_mask = clip.crop.is_active() || clip.mask.is_active();
                    if has_chroma || has_effects || has_crop_mask {
                        let mut processed = if has_chroma {
                            apply_chroma_key(&src, &clip.chroma_key)
                        } else {
                            (*src).clone()
                        };
                        if has_effects {
                            crate::effects::apply_video_effects(
                                &mut processed,
                                &clip.effects,
                                local_time,
                            );
                        }
                        if has_crop_mask {
                            processed = apply_crop_and_mask(&processed, &clip.crop, &clip.mask);
                        }
                        composite_transformed_frame(dst, &processed, &transform, clip.blend_mode);
                    } else {
                        composite_transformed_frame(dst, &src, &transform, clip.blend_mode);
                    }
                }
            }
        }
        ClipContent::Text(props) => {
            if let Some((mut text_frame, anim_t)) =
                rasterize_text_animated(props, fonts, out_w, out_h, local_time, clip.duration)
            {
                let mut eff_transform = transform;
                eff_transform.x += anim_t.dx;
                eff_transform.y += anim_t.dy;
                eff_transform.scale_x *= anim_t.scale;
                eff_transform.scale_y *= anim_t.scale;
                eff_transform.opacity *= anim_t.opacity;
                if eff_transform.opacity <= 0.001 {
                    return;
                }
                if clip.has_active_effects() {
                    crate::effects::apply_video_effects(&mut text_frame, &clip.effects, local_time);
                }
                if clip.crop.is_active() || clip.mask.is_active() {
                    text_frame = apply_crop_and_mask(&text_frame, &clip.crop, &clip.mask);
                }
                composite_text_or_overlay(dst, &text_frame, &eff_transform, clip.blend_mode);
            }
        }
        ClipContent::Drawing(props) => {
            let needs_layer = clip.has_active_effects()
                || clip.crop.is_active()
                || clip.mask.is_active()
                || clip.blend_mode != BlendMode::Normal;
            if needs_layer {
                let mut draw_layer = RgbaFrame::new(out_w, out_h, [0, 0, 0, 0]);
                rasterize_drawing(
                    &mut draw_layer,
                    props,
                    local_time,
                    clip.duration,
                    transform.opacity,
                );
                if clip.has_active_effects() {
                    crate::effects::apply_video_effects(&mut draw_layer, &clip.effects, local_time);
                }
                if clip.crop.is_active() || clip.mask.is_active() {
                    draw_layer = apply_crop_and_mask(&draw_layer, &clip.crop, &clip.mask);
                }
                composite_over_layer_mode(dst, &draw_layer, clip.blend_mode);
            } else {
                rasterize_drawing(dst, props, local_time, clip.duration, transform.opacity);
            }
        }
        ClipContent::Compound(data) => {
            let nested_t = clip.source_time_at(timeline_time, data.internal_duration);
            let mut nested_canvas = RgbaFrame::new(out_w, out_h, [0, 0, 0, 0]);
            render_tracks_onto(
                &mut nested_canvas,
                &data.tracks,
                project,
                cache,
                fonts,
                nested_t,
                out_w,
                out_h,
                use_proxy,
                depth + 1,
            );
            if clip.chroma_key.enabled {
                nested_canvas = apply_chroma_key(&nested_canvas, &clip.chroma_key);
            }
            if clip.has_active_effects() {
                crate::effects::apply_video_effects(&mut nested_canvas, &clip.effects, local_time);
            }
            if clip.crop.is_active() || clip.mask.is_active() {
                nested_canvas = apply_crop_and_mask(&nested_canvas, &clip.crop, &clip.mask);
            }
            composite_transformed_frame(dst, &nested_canvas, &transform, clip.blend_mode);
        }
        ClipContent::Adjustment | ClipContent::Audio { .. } => {}
    }
}

/// Alpha-composites a same-sized `src` layer directly over `dst` using `mode`.
fn composite_over_layer_mode(dst: &mut RgbaFrame, src: &RgbaFrame, mode: BlendMode) {
    if dst.width != src.width || dst.height != src.height {
        return;
    }
    for (d, s) in dst
        .data
        .chunks_exact_mut(4)
        .zip(src.data.chunks_exact(4))
    {
        if s[3] == 0 {
            continue;
        }
        let sa = s[3] as f32 / 255.0;
        blend_pixel_mode(d, s[0], s[1], s[2], sa, mode);
    }
}

/// Applies normalized edge cropping and optional feathered rectangle/ellipse masking to `src`.
pub fn apply_crop_and_mask(src: &RgbaFrame, crop: &CropRect, mask: &ClipMask) -> RgbaFrame {
    if src.width == 0 || src.height == 0 || (!crop.is_active() && !mask.is_active()) {
        return src.clone();
    }
    let w = src.width as usize;
    let h = src.height as usize;
    let mut out = src.clone();

    let cl = crop.left.clamp(0.0, 0.49);
    let cr = 1.0 - crop.right.clamp(0.0, 0.49);
    let ct = crop.top.clamp(0.0, 0.49);
    let cb = 1.0 - crop.bottom.clamp(0.0, 0.49);

    let do_crop = crop.is_active();
    let do_mask = mask.is_active();
    let mcx = mask.center_x.clamp(0.0, 1.0);
    let mcy = mask.center_y.clamp(0.0, 1.0);
    let mhw = (mask.width.clamp(0.02, 2.0) * 0.5).max(0.01);
    let mhh = (mask.height.clamp(0.02, 2.0) * 0.5).max(0.01);
    let feather = mask.feather.clamp(0.0, 0.5);
    let inv_w = 1.0 / w as f32;
    let inv_h = 1.0 / h as f32;

    for y in 0..h {
        let v = (y as f32 + 0.5) * inv_h;
        let row = y * w * 4;
        for x in 0..w {
            let idx = row + x * 4;
            let a8 = out.data[idx + 3];
            if a8 == 0 {
                continue;
            }
            let u = (x as f32 + 0.5) * inv_w;
            if do_crop && (u < cl || u > cr || v < ct || v > cb) {
                out.data[idx + 3] = 0;
                continue;
            }
            if do_mask {
                // Signed distance <= 0 inside shape, > 0 outside shape
                let sdf = match mask.shape {
                    MaskShape::None => -1.0,
                    MaskShape::Rectangle => {
                        let dx = (u - mcx).abs() - mhw;
                        let dy = (v - mcy).abs() - mhh;
                        dx.max(dy)
                    }
                    MaskShape::Ellipse => {
                        let nx = (u - mcx) / mhw;
                        let ny = (v - mcy) / mhh;
                        let r = (nx * nx + ny * ny).sqrt();
                        (r - 1.0) * mhw.min(mhh)
                    }
                };
                let mut cov = if feather <= 1e-4 {
                    if sdf <= 0.0 { 1.0 } else { 0.0 }
                } else {
                    let t = ((feather - sdf) / (2.0 * feather)).clamp(0.0, 1.0);
                    t * t * (3.0 - 2.0 * t)
                };
                if mask.invert {
                    cov = 1.0 - cov;
                }
                out.data[idx + 3] = ((a8 as f32) * cov).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

#[inline]
fn rgb_to_ycbcr(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let y = 0.299 * r + 0.587 * g + 0.114 * b;
    let cb = -0.168736 * r - 0.331264 * g + 0.5 * b;
    let cr = 0.5 * r - 0.418688 * g - 0.081312 * b;
    (y, cb, cr)
}

#[inline]
fn ycbcr_to_rgb(y: f32, cb: f32, cr: f32) -> (f32, f32, f32) {
    let r = (y + 1.402 * cr).clamp(0.0, 1.0);
    let g = (y - 0.344136 * cb - 0.714136 * cr).clamp(0.0, 1.0);
    let b = (y + 1.772 * cb).clamp(0.0, 1.0);
    (r, g, b)
}

/// Applies YCbCr chromakey filtering with smoothstep edge blending, hue-projected spill suppression,
/// optional mask inversion, and resolution-independent alpha edge feathering.
pub fn apply_chroma_key(src: &RgbaFrame, filter: &ChromaKeyFilter) -> RgbaFrame {
    if !filter.enabled || src.width == 0 || src.height == 0 {
        return src.clone();
    }

    let kr = filter.key_color[0] as f32 / 255.0;
    let kg = filter.key_color[1] as f32 / 255.0;
    let kb = filter.key_color[2] as f32 / 255.0;
    let (key_y, key_cb, key_cr) = rgb_to_ycbcr(kr, kg, kb);

    let key_chroma_len = (key_cb * key_cb + key_cr * key_cr).sqrt();
    let (u_cb, u_cr) = if key_chroma_len > 0.02 {
        (key_cb / key_chroma_len, key_cr / key_chroma_len)
    } else {
        (0.0, 0.0)
    };

    let sim = filter.similarity.clamp(0.0, 1.0);
    let smooth = filter.smoothness.clamp(0.0, 1.0);
    let spill = filter.spill_suppression.clamp(0.0, 1.0);
    let luma_w = filter.luma_weight.clamp(0.0, 1.0);
    let feather = filter.edge_feather.clamp(0.0, 1.0);
    let do_despill = !filter.invert && spill > 1e-4 && key_chroma_len > 0.02;

    let mut out = vec![0u8; src.data.len()];
    let inv_255 = 1.0 / 255.0;

    let process_chunk = |dst_chunk: &mut [u8], src_chunk: &[u8]| {
        for (dst_px, src_px) in dst_chunk.chunks_exact_mut(4).zip(src_chunk.chunks_exact(4)) {
            let a8 = src_px[3];
            if a8 == 0 {
                continue;
            }
            let r = src_px[0] as f32 * inv_255;
            let g = src_px[1] as f32 * inv_255;
            let b = src_px[2] as f32 * inv_255;
            let (y, cb, cr) = rgb_to_ycbcr(r, g, b);

            let dcb = cb - key_cb;
            let dcr = cr - key_cr;
            let dy = (y - key_y) * luma_w;
            let dist = (dcb * dcb + dcr * dcr + dy * dy).sqrt();

            let mut matte = if dist <= sim {
                0.0
            } else if smooth > 1e-5 && dist < sim + smooth {
                let t = ((dist - sim) / smooth).clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            } else {
                1.0
            };
            if filter.invert {
                matte = 1.0 - matte;
            }

            let (out_r, out_g, out_b) = if do_despill {
                let proj = cb * u_cb + cr * u_cr;
                if proj > 0.0 {
                    let suppress = proj * spill;
                    let (nr, ng, nb) = ycbcr_to_rgb(y, cb - u_cb * suppress, cr - u_cr * suppress);
                    (
                        (nr * 255.0).round().clamp(0.0, 255.0) as u8,
                        (ng * 255.0).round().clamp(0.0, 255.0) as u8,
                        (nb * 255.0).round().clamp(0.0, 255.0) as u8,
                    )
                } else {
                    (src_px[0], src_px[1], src_px[2])
                }
            } else {
                (src_px[0], src_px[1], src_px[2])
            };

            dst_px[0] = out_r;
            dst_px[1] = out_g;
            dst_px[2] = out_b;
            dst_px[3] = ((a8 as f32) * matte).round().clamp(0.0, 255.0) as u8;
        }
    };

    #[cfg(not(target_arch = "wasm32"))]
    {
        let threads = compositor_thread_count(src.height as usize);
        if threads > 1 {
            let row_bytes = (src.width as usize) * 4;
            let rows_per = ((src.height as usize) + threads - 1) / threads;
            let chunk_bytes = rows_per * row_bytes;
            std::thread::scope(|s| {
                for (dst_c, src_c) in out
                    .chunks_mut(chunk_bytes)
                    .zip(src.data.chunks(chunk_bytes))
                {
                    s.spawn(move || process_chunk(dst_c, src_c));
                }
            });
        } else {
            process_chunk(&mut out, &src.data);
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        process_chunk(&mut out, &src.data);
    }

    if feather > 0.001 {
        let radius = (feather * (src.height as f32 * 0.008))
            .round()
            .clamp(1.0, 6.0) as usize;
        blur_alpha_channel(&mut out, src.width as usize, src.height as usize, radius);
    }

    RgbaFrame {
        width: src.width,
        height: src.height,
        data: out,
    }
}

/// Fast separable box blur on the alpha channel of an RGBA8 buffer.
fn blur_alpha_channel(rgba: &mut [u8], w: usize, h: usize, radius: usize) {
    if w == 0 || h == 0 || radius == 0 {
        return;
    }
    let mut tmp = vec![0u8; w * h];
    let diam = (radius * 2 + 1) as u32;

    // Horizontal pass
    for y in 0..h {
        let row_rgba = y * w * 4;
        let row_tmp = y * w;
        let mut sum: u32 = 0;
        for dx in -(radius as isize)..=(radius as isize) {
            let sx = dx.clamp(0, (w - 1) as isize) as usize;
            sum += rgba[row_rgba + sx * 4 + 3] as u32;
        }
        for x in 0..w {
            tmp[row_tmp + x] = ((sum + diam / 2) / diam).min(255) as u8;
            let remove_x = (x as isize - radius as isize).clamp(0, (w - 1) as isize) as usize;
            let add_x = (x as isize + radius as isize + 1).clamp(0, (w - 1) as isize) as usize;
            sum = sum - rgba[row_rgba + remove_x * 4 + 3] as u32
                + rgba[row_rgba + add_x * 4 + 3] as u32;
        }
    }

    // Vertical pass
    for x in 0..w {
        let mut sum: u32 = 0;
        for dy in -(radius as isize)..=(radius as isize) {
            let sy = dy.clamp(0, (h - 1) as isize) as usize;
            sum += tmp[sy * w + x] as u32;
        }
        for y in 0..h {
            rgba[(y * w + x) * 4 + 3] = ((sum + diam / 2) / diam).min(255) as u8;
            let remove_y = (y as isize - radius as isize).clamp(0, (h - 1) as isize) as usize;
            let add_y = (y as isize + radius as isize + 1).clamp(0, (h - 1) as isize) as usize;
            sum = sum - tmp[remove_y * w + x] as u32 + tmp[add_y * w + x] as u32;
        }
    }
}

/// Samples the un-keyed RGB pixel color of `clip` at normalized canvas coordinates `(norm_x, norm_y)`.
/// Used by the preview canvas eyedropper tool so users can pick the exact key color even when
/// chromakey is already enabled or the clip is transformed/scaled/rotated.
pub fn sample_clip_source_color(
    project: &Project,
    cache: &MediaCache,
    clip: &Clip,
    timeline_time: f64,
    out_w: u32,
    out_h: u32,
    norm_x: f32,
    norm_y: f32,
) -> Option<[u8; 3]> {
    let asset_id = match &clip.content {
        ClipContent::Video { asset_id, .. } | ClipContent::Image { asset_id } => *asset_id,
        _ => return None,
    };
    let asset = project.get_asset(asset_id)?;
    let source_time = clip.source_in + (timeline_time - clip.start_time).max(0.0);
    let src = cache.get_visual_frame(asset, source_time, out_w.max(2), out_h.max(2))?;
    if src.width == 0 || src.height == 0 {
        return None;
    }

    let tr = clip.evaluate_transform(timeline_time);
    if tr.scale_x.abs() < 1e-4 || tr.scale_y.abs() < 1e-4 {
        return None;
    }

    let dw = out_w.max(2) as f32;
    let dh = out_h.max(2) as f32;
    let sw = src.width as f32;
    let sh = src.height as f32;

    let fit = (dw / sw).min(dh / sh);
    let draw_w = sw * fit * tr.scale_x.abs();
    let draw_h = sh * fit * tr.scale_y.abs();
    if draw_w < 1.0 || draw_h < 1.0 {
        return None;
    }

    let cx = tr.x * dw;
    let cy = tr.y * dh;
    let dx = norm_x * dw - cx;
    let dy = norm_y * dh - cy;
    let rad = tr.rotation_deg.to_radians();
    let cos_r = rad.cos();
    let sin_r = rad.sin();
    let lx = dx * cos_r + dy * sin_r;
    let ly = -dx * sin_r + dy * cos_r;

    let sx = (lx + draw_w * 0.5) * (sw / draw_w);
    let sy = (ly + draw_h * 0.5) * (sh / draw_h);
    if sx < 0.0 || sy < 0.0 || sx >= sw || sy >= sh {
        return None;
    }

    let px = src.get_pixel(sx as u32, sy as u32);
    Some([px[0], px[1], px[2]])
}

/// Smoothstep threshold mask: 0.0 everywhere at `p == 0`, 1.0 everywhere at `p == 1`,
/// with a soft feathered edge of width `2 * feather` across `val in [0, 1]`.
#[inline]
fn smooth_reveal(val: f32, p: f32, feather: f32) -> f32 {
    if p <= 0.0 {
        return 0.0;
    }
    if p >= 1.0 {
        return 1.0;
    }
    let f = feather.max(1e-4);
    let edge = p * (1.0 + 2.0 * f) - f;
    let t = ((edge + f - val) / (2.0 * f)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn blend_from_to_pixel(dst: &mut [u8], fp: [u8; 4], tp: [u8; 4], m: f32) {
    let fa = (fp[3] as f32 / 255.0) * (1.0 - m);
    let ta = (tp[3] as f32 / 255.0) * m;
    let out_a = fa + ta;
    if out_a <= 0.001 {
        return;
    }
    let inv_a = 1.0 / out_a;
    let r = (fp[0] as f32 * fa + tp[0] as f32 * ta) * inv_a;
    let g = (fp[1] as f32 * fa + tp[1] as f32 * ta) * inv_a;
    let b = (fp[2] as f32 * fa + tp[2] as f32 * ta) * inv_a;
    blend_pixel(dst, r as u8, g as u8, b as u8, out_a.min(1.0));
}

#[inline]
fn sample_layer_opt(layer: Option<&RgbaFrame>, x: u32, y: u32) -> [u8; 4] {
    match layer {
        Some(f) => f.get_pixel(x, y),
        None => [0, 0, 0, 0],
    }
}

/// Composites a transition between optional `from` and `to` full-canvas layers onto `dst`
/// at normalized progress `p in [0.0, 1.0]`.
pub fn composite_transition(
    dst: &mut RgbaFrame,
    from: Option<&RgbaFrame>,
    to: Option<&RgbaFrame>,
    kind: TransitionKind,
    progress: f32,
) {
    let p = progress.clamp(0.0, 1.0);
    let w = dst.width;
    let h = dst.height;
    let wf = w as f32;
    let hf = h as f32;
    let cx = wf * 0.5;
    let cy = hf * 0.5;

    match kind {
        TransitionKind::None => {
            if let Some(layer) = if p < 0.5 { from } else { to } {
                blit_transformed(dst, layer, cx, cy, wf, hf, 0.0, 1.0);
            }
        }
        TransitionKind::CrossDissolve => {
            for y in 0..h {
                let row = (y as usize) * (w as usize);
                for x in 0..w {
                    let fp = sample_layer_opt(from, x, y);
                    let tp = sample_layer_opt(to, x, y);
                    let idx = (row + x as usize) * 4;
                    blend_from_to_pixel(&mut dst.data[idx..idx + 4], fp, tp, p);
                }
            }
        }
        TransitionKind::DipToBlack | TransitionKind::DipToWhite => {
            let dip: f32 = if kind == TransitionKind::DipToWhite {
                255.0
            } else {
                0.0
            };
            for y in 0..h {
                let row = (y as usize) * (w as usize);
                for x in 0..w {
                    let fp = sample_layer_opt(from, x, y);
                    let tp = sample_layer_opt(to, x, y);
                    let idx = (row + x as usize) * 4;
                    if p < 0.5 {
                        let q = p * 2.0;
                        if from.is_some() {
                            let fa = fp[3] as f32 / 255.0;
                            if fa > 0.001 {
                                let r = fp[0] as f32 * (1.0 - q) + dip * q;
                                let g = fp[1] as f32 * (1.0 - q) + dip * q;
                                let b = fp[2] as f32 * (1.0 - q) + dip * q;
                                blend_pixel(&mut dst.data[idx..idx + 4], r as u8, g as u8, b as u8, fa);
                            }
                        } else {
                            // Standalone transition in: ramp dip color in where `to` exists
                            let ta = (tp[3] as f32 / 255.0) * q;
                            if ta > 0.001 {
                                blend_pixel(
                                    &mut dst.data[idx..idx + 4],
                                    dip as u8,
                                    dip as u8,
                                    dip as u8,
                                    ta,
                                );
                            }
                        }
                    } else {
                        let q = (p - 0.5) * 2.0;
                        if to.is_some() {
                            let ta = tp[3] as f32 / 255.0;
                            if ta > 0.001 {
                                let r = dip * (1.0 - q) + tp[0] as f32 * q;
                                let g = dip * (1.0 - q) + tp[1] as f32 * q;
                                let b = dip * (1.0 - q) + tp[2] as f32 * q;
                                blend_pixel(&mut dst.data[idx..idx + 4], r as u8, g as u8, b as u8, ta);
                            }
                        } else {
                            // Standalone transition out: fade dip color out where `from` exists
                            let fa = (fp[3] as f32 / 255.0) * (1.0 - q);
                            if fa > 0.001 {
                                blend_pixel(
                                    &mut dst.data[idx..idx + 4],
                                    dip as u8,
                                    dip as u8,
                                    dip as u8,
                                    fa,
                                );
                            }
                        }
                    }
                }
            }
        }
        TransitionKind::WipeLeft
        | TransitionKind::WipeRight
        | TransitionKind::WipeUp
        | TransitionKind::WipeDown
        | TransitionKind::IrisCircle
        | TransitionKind::ClockWipe
        | TransitionKind::BarnDoors
        | TransitionKind::Blinds => {
            let aspect = wf / hf.max(1.0);
            let max_r = ((0.5 * aspect).powi(2) + 0.25).sqrt();
            for y in 0..h {
                let v = (y as f32 + 0.5) / hf;
                let dy = v - 0.5;
                let row = (y as usize) * (w as usize);
                for x in 0..w {
                    let u = (x as f32 + 0.5) / wf;
                    let m = match kind {
                        TransitionKind::WipeRight => smooth_reveal(u, p, 0.03),
                        TransitionKind::WipeLeft => smooth_reveal(1.0 - u, p, 0.03),
                        TransitionKind::WipeDown => smooth_reveal(v, p, 0.03),
                        TransitionKind::WipeUp => smooth_reveal(1.0 - v, p, 0.03),
                        TransitionKind::IrisCircle => {
                            let dx = (u - 0.5) * aspect;
                            let r_norm = (dx * dx + dy * dy).sqrt() / max_r;
                            smooth_reveal(r_norm, p, 0.035)
                        }
                        TransitionKind::ClockWipe => {
                            let dx = (u - 0.5) * aspect;
                            let mut angle = dx.atan2(-dy);
                            if angle < 0.0 {
                                angle += std::f32::consts::TAU;
                            }
                            let a_norm = angle / std::f32::consts::TAU;
                            smooth_reveal(a_norm, p, 0.02)
                        }
                        TransitionKind::BarnDoors => {
                            let dist = (u - 0.5).abs() * 2.0;
                            smooth_reveal(dist, p, 0.03)
                        }
                        TransitionKind::Blinds => {
                            let slat = (v * 8.0).fract();
                            smooth_reveal(slat, p, 0.04)
                        }
                        _ => p,
                    };
                    let fp = sample_layer_opt(from, x, y);
                    let tp = sample_layer_opt(to, x, y);
                    let idx = (row + x as usize) * 4;
                    blend_from_to_pixel(&mut dst.data[idx..idx + 4], fp, tp, m);
                }
            }
        }
        TransitionKind::SlideLeft => {
            if let Some(t) = to {
                if let Some(f) = from {
                    blit_transformed(dst, f, cx, cy, wf, hf, 0.0, 1.0);
                }
                blit_transformed(dst, t, cx + (1.0 - p) * wf, cy, wf, hf, 0.0, 1.0);
            } else if let Some(f) = from {
                blit_transformed(dst, f, cx - p * wf, cy, wf, hf, 0.0, 1.0);
            }
        }
        TransitionKind::SlideRight => {
            if let Some(t) = to {
                if let Some(f) = from {
                    blit_transformed(dst, f, cx, cy, wf, hf, 0.0, 1.0);
                }
                blit_transformed(dst, t, cx - (1.0 - p) * wf, cy, wf, hf, 0.0, 1.0);
            } else if let Some(f) = from {
                blit_transformed(dst, f, cx + p * wf, cy, wf, hf, 0.0, 1.0);
            }
        }
        TransitionKind::SlideUp => {
            if let Some(t) = to {
                if let Some(f) = from {
                    blit_transformed(dst, f, cx, cy, wf, hf, 0.0, 1.0);
                }
                blit_transformed(dst, t, cx, cy + (1.0 - p) * hf, wf, hf, 0.0, 1.0);
            } else if let Some(f) = from {
                blit_transformed(dst, f, cx, cy - p * hf, wf, hf, 0.0, 1.0);
            }
        }
        TransitionKind::SlideDown => {
            if let Some(t) = to {
                if let Some(f) = from {
                    blit_transformed(dst, f, cx, cy, wf, hf, 0.0, 1.0);
                }
                blit_transformed(dst, t, cx, cy - (1.0 - p) * hf, wf, hf, 0.0, 1.0);
            } else if let Some(f) = from {
                blit_transformed(dst, f, cx, cy + p * hf, wf, hf, 0.0, 1.0);
            }
        }
        TransitionKind::PushLeft => {
            if let Some(f) = from {
                blit_transformed(dst, f, cx - p * wf, cy, wf, hf, 0.0, 1.0);
            }
            if let Some(t) = to {
                blit_transformed(dst, t, cx + (1.0 - p) * wf, cy, wf, hf, 0.0, 1.0);
            }
        }
        TransitionKind::PushRight => {
            if let Some(f) = from {
                blit_transformed(dst, f, cx + p * wf, cy, wf, hf, 0.0, 1.0);
            }
            if let Some(t) = to {
                blit_transformed(dst, t, cx - (1.0 - p) * wf, cy, wf, hf, 0.0, 1.0);
            }
        }
        TransitionKind::ZoomIn => {
            if let Some(f) = from {
                let s = 1.0 + 0.5 * p;
                blit_transformed(dst, f, cx, cy, wf * s, hf * s, 0.0, 1.0 - p);
            }
            if let Some(t) = to {
                let s = 0.5 + 0.5 * p;
                blit_transformed(dst, t, cx, cy, wf * s, hf * s, 0.0, p);
            }
        }
        TransitionKind::ZoomOut => {
            if let Some(f) = from {
                let s = (1.0 - 0.5 * p).max(0.05);
                blit_transformed(dst, f, cx, cy, wf * s, hf * s, 0.0, 1.0 - p);
            }
            if let Some(t) = to {
                let s = 1.5 - 0.5 * p;
                blit_transformed(dst, t, cx, cy, wf * s, hf * s, 0.0, p);
            }
        }
        TransitionKind::SpinZoom => {
            if let Some(f) = from {
                let s = 1.0 + 0.4 * p;
                blit_transformed(dst, f, cx, cy, wf * s, hf * s, 120.0 * p, 1.0 - p);
            }
            if let Some(t) = to {
                let s = 0.5 + 0.5 * p;
                blit_transformed(
                    dst,
                    t,
                    cx,
                    cy,
                    wf * s,
                    hf * s,
                    -120.0 * (1.0 - p),
                    p,
                );
            }
        }
        TransitionKind::Pixelate => {
            let strength = (p * std::f32::consts::PI).sin().clamp(0.0, 1.0);
            let max_block = (wf.min(hf) * 0.06).max(6.0);
            let block = (1.0 + strength * max_block).round().max(1.0) as u32;
            let half_b = block / 2;
            let mix_t = ((p - 0.35) / 0.30).clamp(0.0, 1.0);
            let m = mix_t * mix_t * (3.0 - 2.0 * mix_t);
            for y in 0..h {
                let sy = ((y / block) * block + half_b).min(h - 1);
                let row = (y as usize) * (w as usize);
                for x in 0..w {
                    let sx = ((x / block) * block + half_b).min(w - 1);
                    let fp = sample_layer_opt(from, sx, sy);
                    let tp = sample_layer_opt(to, sx, sy);
                    let idx = (row + x as usize) * 4;
                    blend_from_to_pixel(&mut dst.data[idx..idx + 4], fp, tp, m);
                }
            }
        }
        TransitionKind::Glitch => {
            let intensity = (p * std::f32::consts::PI).sin().clamp(0.0, 1.0);
            let phase = (p * 18.0) as u32;
            let rgb_off = (wf * 0.025 * intensity).round() as i32;
            let max_shift = (wf * 0.12 * intensity).round() as i32;
            let w_i = w as i32;
            for y in 0..h {
                let band = (y * 24) / h.max(1);
                let hash = band
                    .wrapping_mul(2_654_435_761)
                    .xor_mix(phase.wrapping_mul(374_761_393));
                let band_f = (hash & 0xFFFF) as f32 / 65535.0;
                let shift_f = (((hash >> 16) & 0xFFFF) as f32 / 65535.0) * 2.0 - 1.0;
                let shift_x = if band_f > 0.35 {
                    (shift_f * max_shift as f32) as i32
                } else {
                    0
                };
                let thresh = 0.12 + band_f * 0.76;
                let use_to = p >= thresh;
                let src_layer = if use_to { to } else { from };
                let row = (y as usize) * (w as usize);
                if let Some(src) = src_layer {
                    for x in 0..w {
                        let bx = (x as i32 + shift_x).clamp(0, w_i - 1);
                        let rx = (bx - rgb_off).clamp(0, w_i - 1) as u32;
                        let gx = bx as u32;
                        let bx_c = (bx + rgb_off).clamp(0, w_i - 1) as u32;
                        let pr = src.get_pixel(rx, y);
                        let pg = src.get_pixel(gx, y);
                        let pb = src.get_pixel(bx_c, y);
                        let a = (pr[3].max(pg[3]).max(pb[3]) as f32) / 255.0;
                        if a > 0.001 {
                            let idx = (row + x as usize) * 4;
                            blend_pixel(&mut dst.data[idx..idx + 4], pr[0], pg[1], pb[2], a);
                        }
                    }
                }
            }
        }
    }
}

trait HashMix {
    fn xor_mix(self, other: Self) -> Self;
}

impl HashMix for u32 {
    #[inline]
    fn xor_mix(self, other: Self) -> Self {
        let mut x = self ^ other;
        x ^= x >> 16;
        x = x.wrapping_mul(0x7feb_352d);
        x ^= x >> 15;
        x = x.wrapping_mul(0x846c_a68b);
        x ^ (x >> 16)
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn compositor_thread_count(row_count: usize) -> usize {
    if row_count < 160 {
        return 1;
    }
    std::thread::available_parallelism()
        .map(|n| n.get().min(8))
        .unwrap_or(1)
}

/// Composites `src` onto `dst` using aspect-preserving fit-to-canvas base size + Transform (x, y, scale, rotation, opacity) + BlendMode.
fn composite_transformed_frame(
    dst: &mut RgbaFrame,
    src: &RgbaFrame,
    tr: &Transform,
    mode: BlendMode,
) {
    if src.width == 0 || src.height == 0 || tr.scale_x.abs() < 1e-4 || tr.scale_y.abs() < 1e-4 {
        return;
    }

    let dw = dst.width as f32;
    let dh = dst.height as f32;
    let sw = src.width as f32;
    let sh = src.height as f32;

    // Fit-to-canvas size preserving source aspect ratio
    let fit = (dw / sw).min(dh / sh);
    let draw_w = sw * fit * tr.scale_x.abs();
    let draw_h = sh * fit * tr.scale_y.abs();
    if draw_w < 1.0 || draw_h < 1.0 {
        return;
    }

    let cx = tr.x * dw;
    let cy = tr.y * dh;
    blit_transformed_mode(
        dst,
        src,
        cx,
        cy,
        draw_w,
        draw_h,
        tr.rotation_deg,
        tr.opacity,
        mode,
    );
}

/// Composites a pre-sized text buffer (whose pixel size is already proportional to canvas) at `tr`.
fn composite_text_or_overlay(
    dst: &mut RgbaFrame,
    src: &RgbaFrame,
    tr: &Transform,
    mode: BlendMode,
) {
    if src.width == 0 || src.height == 0 {
        return;
    }
    let cx = tr.x * dst.width as f32;
    let cy = tr.y * dst.height as f32;
    let draw_w = src.width as f32 * tr.scale_x.abs();
    let draw_h = src.height as f32 * tr.scale_y.abs();
    blit_transformed_mode(
        dst,
        src,
        cx,
        cy,
        draw_w,
        draw_h,
        tr.rotation_deg,
        tr.opacity,
        mode,
    );
}

#[allow(clippy::too_many_arguments)]
fn blit_transformed(
    dst: &mut RgbaFrame,
    src: &RgbaFrame,
    cx: f32,
    cy: f32,
    draw_w: f32,
    draw_h: f32,
    rotation_deg: f32,
    opacity: f32,
) {
    blit_transformed_mode(
        dst,
        src,
        cx,
        cy,
        draw_w,
        draw_h,
        rotation_deg,
        opacity,
        BlendMode::Normal,
    );
}

#[allow(clippy::too_many_arguments)]
fn blit_transformed_mode(
    dst: &mut RgbaFrame,
    src: &RgbaFrame,
    cx: f32,
    cy: f32,
    draw_w: f32,
    draw_h: f32,
    rotation_deg: f32,
    opacity: f32,
    mode: BlendMode,
) {
    let opacity = opacity.clamp(0.0, 1.0);
    let rad = rotation_deg.to_radians();
    let cos_r = rad.cos();
    let sin_r = rad.sin();

    let half_w = draw_w * 0.5;
    let half_h = draw_h * 0.5;

    // Compute rotated bounding box in destination pixel coordinates
    let corners = [
        (-half_w, -half_h),
        (half_w, -half_h),
        (half_w, half_h),
        (-half_w, half_h),
    ];
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for (lx, ly) in corners {
        let rx = cx + lx * cos_r - ly * sin_r;
        let ry = cy + lx * sin_r + ly * cos_r;
        min_x = min_x.min(rx);
        max_x = max_x.max(rx);
        min_y = min_y.min(ry);
        max_y = max_y.max(ry);
    }

    let x0 = (min_x.floor() as i32).max(0) as u32;
    let y0 = (min_y.floor() as i32).max(0) as u32;
    let x1 = (max_x.ceil() as i32).min(dst.width as i32) as u32;
    let y1 = (max_y.ceil() as i32).min(dst.height as i32) as u32;
    if x0 >= x1 || y0 >= y1 {
        return;
    }

    let inv_w = src.width as f32 / draw_w;
    let inv_h = src.height as f32 / draw_h;
    let sw_i = src.width as i32;
    let sh_i = src.height as i32;
    let dst_w = dst.width as usize;

    let render_band = |band_data: &mut [u8], start_y: u32, row_count: u32| {
        for local_y in 0..row_count {
            let py = start_y + local_y;
            let dy = (py as f32 + 0.5) - cy;
            let row_offset = (local_y as usize) * dst_w;
            for px in x0..x1 {
                let dx = (px as f32 + 0.5) - cx;
                let lx = dx * cos_r + dy * sin_r;
                let ly = -dx * sin_r + dy * cos_r;

                let sx = (lx + half_w) * inv_w - 0.5;
                let sy = (ly + half_h) * inv_h - 0.5;
                if sx < -0.5
                    || sy < -0.5
                    || sx >= src.width as f32 - 0.5
                    || sy >= src.height as f32 - 0.5
                {
                    continue;
                }

                let sample = sample_bilinear(src, sx, sy, sw_i, sh_i);
                let sa = (sample[3] as f32 / 255.0) * opacity;
                if sa <= 0.001 {
                    continue;
                }
                let idx = (row_offset + px as usize) * 4;
                blend_pixel_mode(
                    &mut band_data[idx..idx + 4],
                    sample[0],
                    sample[1],
                    sample[2],
                    sa,
                    mode,
                );
            }
        }
    };

    let total_rows = (y1 - y0) as usize;
    let row_bytes = dst_w * 4;
    let slice_start = (y0 as usize) * row_bytes;
    let slice_end = (y1 as usize) * row_bytes;
    let active_slice = &mut dst.data[slice_start..slice_end];

    #[cfg(not(target_arch = "wasm32"))]
    {
        let threads = compositor_thread_count(total_rows);
        if threads > 1 {
            let rows_per = (total_rows + threads - 1) / threads;
            let chunk_bytes = rows_per * row_bytes;
            std::thread::scope(|s| {
                for (band_idx, band) in active_slice.chunks_mut(chunk_bytes).enumerate() {
                    let start_y = y0 + (band_idx * rows_per) as u32;
                    let rows = (band.len() / row_bytes) as u32;
                    s.spawn(move || render_band(band, start_y, rows));
                }
            });
        } else {
            render_band(active_slice, y0, total_rows as u32);
        }
    }
    #[cfg(target_arch = "wasm32")]
    {
        render_band(active_slice, y0, total_rows as u32);
    }
}

#[inline]
fn sample_bilinear(src: &RgbaFrame, x: f32, y: f32, w: i32, h: i32) -> [u8; 4] {
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;

    let cx0 = x0.clamp(0, w - 1) as u32;
    let cx1 = (x0 + 1).clamp(0, w - 1) as u32;
    let cy0 = y0.clamp(0, h - 1) as u32;
    let cy1 = (y0 + 1).clamp(0, h - 1) as u32;

    let p00 = src.get_pixel(cx0, cy0);
    let p10 = src.get_pixel(cx1, cy0);
    let p01 = src.get_pixel(cx0, cy1);
    let p11 = src.get_pixel(cx1, cy1);

    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;

    // Alpha-weighted (premultiplied) bilinear interpolation prevents transparent background RGB
    // (such as keyed-out green screen pixels) from bleeding colored halos into foreground edges.
    let wa00 = w00 * p00[3] as f32;
    let wa10 = w10 * p10[3] as f32;
    let wa01 = w01 * p01[3] as f32;
    let wa11 = w11 * p11[3] as f32;
    let sum_a = wa00 + wa10 + wa01 + wa11;
    if sum_a <= 1e-3 {
        return [0, 0, 0, 0];
    }
    let inv_a = 1.0 / sum_a;
    [
        ((p00[0] as f32 * wa00
            + p10[0] as f32 * wa10
            + p01[0] as f32 * wa01
            + p11[0] as f32 * wa11)
            * inv_a)
            .clamp(0.0, 255.0) as u8,
        ((p00[1] as f32 * wa00
            + p10[1] as f32 * wa10
            + p01[1] as f32 * wa01
            + p11[1] as f32 * wa11)
            * inv_a)
            .clamp(0.0, 255.0) as u8,
        ((p00[2] as f32 * wa00
            + p10[2] as f32 * wa10
            + p01[2] as f32 * wa01
            + p11[2] as f32 * wa11)
            * inv_a)
            .clamp(0.0, 255.0) as u8,
        sum_a.clamp(0.0, 255.0) as u8,
    ]
}

#[inline]
fn blend_pixel(dst: &mut [u8], sr: u8, sg: u8, sb: u8, sa: f32) {
    blend_pixel_mode(dst, sr, sg, sb, sa, BlendMode::Normal);
}

#[inline]
fn blend_channel(d: f32, s: f32, mode: BlendMode) -> f32 {
    match mode {
        BlendMode::Normal => s,
        BlendMode::Multiply => d * s,
        BlendMode::Screen => 1.0 - (1.0 - d) * (1.0 - s),
        BlendMode::Overlay => {
            if d < 0.5 {
                2.0 * d * s
            } else {
                1.0 - 2.0 * (1.0 - d) * (1.0 - s)
            }
        }
        BlendMode::Add => (d + s).min(1.0),
        BlendMode::Difference => (d - s).abs(),
    }
}

#[inline]
fn blend_pixel_mode(dst: &mut [u8], sr: u8, sg: u8, sb: u8, sa: f32, mode: BlendMode) {
    let inv = 1.0 - sa;
    if mode == BlendMode::Normal {
        dst[0] = (sr as f32 * sa + dst[0] as f32 * inv).clamp(0.0, 255.0) as u8;
        dst[1] = (sg as f32 * sa + dst[1] as f32 * inv).clamp(0.0, 255.0) as u8;
        dst[2] = (sb as f32 * sa + dst[2] as f32 * inv).clamp(0.0, 255.0) as u8;
    } else {
        let dr = dst[0] as f32 / 255.0;
        let dg = dst[1] as f32 / 255.0;
        let db = dst[2] as f32 / 255.0;
        let fr = blend_channel(dr, sr as f32 / 255.0, mode);
        let fg = blend_channel(dg, sg as f32 / 255.0, mode);
        let fb = blend_channel(db, sb as f32 / 255.0, mode);
        dst[0] = ((fr * sa + dr * inv) * 255.0).clamp(0.0, 255.0) as u8;
        dst[1] = ((fg * sa + dg * inv) * 255.0).clamp(0.0, 255.0) as u8;
        dst[2] = ((fb * sa + db * inv) * 255.0).clamp(0.0, 255.0) as u8;
    }
    let da = dst[3] as f32 / 255.0;
    let out_a = sa + da * inv;
    dst[3] = (out_a * 255.0).clamp(0.0, 255.0) as u8;
}

struct TextAnimOffset {
    dx: f32,
    dy: f32,
    scale: f32,
    opacity: f32,
}

impl Default for TextAnimOffset {
    fn default() -> Self {
        Self {
            dx: 0.0,
            dy: 0.0,
            scale: 1.0,
            opacity: 1.0,
        }
    }
}

/// Rasterizes multiline text with optional drop shadow, outline, background box, letter spacing,
/// line height, and static full reveal using `ab_glyph`.
pub fn rasterize_text(
    props: &TextProperties,
    fonts: &FontRegistry,
    canvas_w: u32,
    canvas_h: u32,
) -> Option<RgbaFrame> {
    rasterize_text_animated(props, fonts, canvas_w, canvas_h, 9999.0, 9999.0).map(|(f, _)| f)
}

/// Rasterizes multiline text with entrance animation at `local_time` inside `clip_duration`.
fn rasterize_text_animated(
    props: &TextProperties,
    fonts: &FontRegistry,
    canvas_w: u32,
    canvas_h: u32,
    local_time: f64,
    clip_duration: f64,
) -> Option<(RgbaFrame, TextAnimOffset)> {
    if props.text.trim().is_empty() {
        return None;
    }

    let anim_dur = props
        .animation_duration
        .clamp(0.05, clip_duration.max(0.05));
    let raw_p = (local_time / anim_dur).clamp(0.0, 1.0) as f32;
    let ease_out = 1.0 - (1.0 - raw_p) * (1.0 - raw_p);

    let mut anim = TextAnimOffset::default();
    let display_text: String = match props.animation {
        TextAnimationKind::None => props.text.clone(),
        TextAnimationKind::Typewriter => {
            let total_chars = props.text.chars().count();
            let show_n = ((total_chars as f32) * raw_p).ceil() as usize;
            if show_n == 0 {
                return None;
            }
            props.text.chars().take(show_n).collect()
        }
        TextAnimationKind::WordByWord => {
            let words: Vec<&str> = props.text.split_inclusive(|c: char| c.is_whitespace()).collect();
            let total_w = words.len().max(1);
            let show_w = ((total_w as f32) * raw_p).ceil() as usize;
            if show_w == 0 {
                return None;
            }
            words.into_iter().take(show_w).collect()
        }
        TextAnimationKind::FadeIn => {
            anim.opacity = ease_out;
            props.text.clone()
        }
        TextAnimationKind::SlideUp => {
            anim.dy = (1.0 - ease_out) * 0.06;
            anim.opacity = ease_out;
            props.text.clone()
        }
        TextAnimationKind::PopScale => {
            // Smooth elastic overshoot: 0.35 -> 1.08 -> 1.0
            let s = if raw_p < 0.7 {
                let u = raw_p / 0.7;
                0.35 + (1.08 - 0.35) * (1.0 - (1.0 - u) * (1.0 - u))
            } else {
                let u = (raw_p - 0.7) / 0.3;
                1.08 - 0.08 * u
            };
            anim.scale = s.max(0.05);
            anim.opacity = (raw_p * 3.0).clamp(0.0, 1.0);
            props.text.clone()
        }
    };

    if display_text.trim().is_empty() {
        return None;
    }

    let font = fonts.get(&props.font_name)?;
    let font_px = (props.font_size_rel * canvas_h as f32).clamp(8.0, canvas_h as f32 * 0.8);
    let scale = PxScale::from(font_px);
    let scaled = font.as_scaled(scale);

    let base_lh = (scaled.ascent() - scaled.descent() + scaled.line_gap()).max(font_px);
    let line_height = (base_lh * props.line_height_mult.clamp(0.7, 2.5)).max(font_px * 0.7);
    let letter_spacing_px = props.letter_spacing_rel.clamp(-0.02, 0.08) * canvas_h as f32;

    // Measure full text lines for stable layout during Typewriter/WordByWord
    let layout_lines: Vec<&str> = props.text.lines().collect();
    let lines: Vec<&str> = display_text.lines().collect();
    if lines.is_empty() {
        return None;
    }

    let measure_line = |line: &str| -> f32 {
        let mut x = 0.0_f32;
        let mut prev = None;
        for ch in line.chars() {
            let gid = font.glyph_id(ch);
            if let Some(p) = prev {
                x += scaled.kern(p, gid) + letter_spacing_px;
            }
            x += scaled.h_advance(gid);
            prev = Some(gid);
        }
        x.max(0.0)
    };

    let mut max_line_w = 1.0_f32;
    for l in &layout_lines {
        max_line_w = max_line_w.max(measure_line(l));
    }
    let line_widths: Vec<f32> = lines.iter().map(|l| measure_line(l)).collect();
    let layout_line_count = layout_lines.len().max(lines.len());

    let outline_px = if props.outline_enabled {
        (props.outline_width_rel * canvas_h as f32)
            .clamp(1.0, 14.0)
            .round() as i32
    } else {
        0
    };
    let shadow_dx = if props.shadow_enabled {
        (props.shadow_offset_x_rel * canvas_h as f32).round() as i32
    } else {
        0
    };
    let shadow_dy = if props.shadow_enabled {
        (props.shadow_offset_y_rel * canvas_h as f32).round() as i32
    } else {
        0
    };
    let extra_pad = shadow_dx.abs().max(shadow_dy.abs()) as f32;
    let pad = if props.bg_enabled {
        (props.bg_padding_rel * canvas_h as f32).max(4.0) + extra_pad * 0.5
    } else {
        (outline_px as f32) + 4.0 + extra_pad
    };

    let total_w = (max_line_w + pad * 2.0)
        .ceil()
        .clamp(4.0, (canvas_w as f32 * 2.0).max(64.0)) as u32;
    let total_h = (line_height * layout_line_count as f32 + pad * 2.0)
        .ceil()
        .clamp(4.0, (canvas_h as f32 * 2.0).max(64.0)) as u32;

    let bg = if props.bg_enabled {
        props.bg_color
    } else {
        [0, 0, 0, 0]
    };
    let mut frame = RgbaFrame::new(total_w, total_h, bg);

    // Build alpha coverage mask first so shadow, outline & fill composite crisply
    let mut mask = vec![0.0_f32; (total_w as usize) * (total_h as usize)];

    for (line_idx, line) in lines.iter().enumerate() {
        let lw = line_widths[line_idx];
        let start_x = match props.alignment {
            TextAlign::Left => pad,
            TextAlign::Center => pad + (max_line_w - lw) * 0.5,
            TextAlign::Right => pad + (max_line_w - lw),
        };
        let baseline_y = pad + line_idx as f32 * line_height + scaled.ascent();

        let mut cursor_x = start_x;
        let mut prev = None;
        for ch in line.chars() {
            let gid = font.glyph_id(ch);
            if let Some(p) = prev {
                cursor_x += scaled.kern(p, gid) + letter_spacing_px;
            }
            let glyph = gid.with_scale_and_position(scale, ab_glyph::point(cursor_x, baseline_y));
            if let Some(outlined) = font.outline_glyph(glyph) {
                let bounds = outlined.px_bounds();
                outlined.draw(|gx, gy, cov| {
                    let px = bounds.min.x as i32 + gx as i32;
                    let py = bounds.min.y as i32 + gy as i32;
                    if px >= 0 && py >= 0 && (px as u32) < total_w && (py as u32) < total_h {
                        let idx = (py as usize) * (total_w as usize) + (px as usize);
                        if cov > mask[idx] {
                            mask[idx] = cov;
                        }
                    }
                });
            }
            cursor_x += scaled.h_advance(gid);
            prev = Some(gid);
        }
    }

    // Draw soft drop shadow behind glyphs if enabled
    if props.shadow_enabled {
        let sa = props.shadow_color[3] as f32 / 255.0;
        for y in 0..total_h as i32 {
            let sy = y - shadow_dy;
            if sy < 0 || sy >= total_h as i32 {
                continue;
            }
            for x in 0..total_w as i32 {
                let sx = x - shadow_dx;
                if sx < 0 || sx >= total_w as i32 {
                    continue;
                }
                let cov = mask[(sy as usize) * (total_w as usize) + (sx as usize)];
                if cov > 0.01 {
                    let idx = ((y as usize) * (total_w as usize) + (x as usize)) * 4;
                    blend_pixel(
                        &mut frame.data[idx..idx + 4],
                        props.shadow_color[0],
                        props.shadow_color[1],
                        props.shadow_color[2],
                        cov * sa,
                    );
                }
            }
        }
    }

    // Draw outline by dilating mask if enabled
    if outline_px > 0 {
        let r = outline_px;
        let r2 = (r * r) as f32;
        let oa = props.outline_color[3] as f32 / 255.0;
        for y in 0..total_h as i32 {
            for x in 0..total_w as i32 {
                let mut max_cov = 0.0_f32;
                for oy in -r..=r {
                    let ny = y + oy;
                    if ny < 0 || ny >= total_h as i32 {
                        continue;
                    }
                    let row = (ny as usize) * (total_w as usize);
                    for ox in -r..=r {
                        if (ox * ox + oy * oy) as f32 > r2 + 0.5 {
                            continue;
                        }
                        let nx = x + ox;
                        if nx < 0 || nx >= total_w as i32 {
                            continue;
                        }
                        let c = mask[row + nx as usize];
                        if c > max_cov {
                            max_cov = c;
                        }
                    }
                }
                if max_cov > 0.01 {
                    let idx = ((y as usize) * (total_w as usize) + (x as usize)) * 4;
                    blend_pixel(
                        &mut frame.data[idx..idx + 4],
                        props.outline_color[0],
                        props.outline_color[1],
                        props.outline_color[2],
                        max_cov * oa,
                    );
                }
            }
        }
    }

    // Draw main fill over outline
    let fa = props.color[3] as f32 / 255.0;
    for y in 0..total_h as usize {
        for x in 0..total_w as usize {
            let cov = mask[y * (total_w as usize) + x];
            if cov > 0.005 {
                let idx = (y * (total_w as usize) + x) * 4;
                blend_pixel(
                    &mut frame.data[idx..idx + 4],
                    props.color[0],
                    props.color[1],
                    props.color[2],
                    cov * fa,
                );
            }
        }
    }

    Some((frame, anim))
}

/// Rasterizes all drawing strokes in a DrawingProperties overlay onto `canvas`.
pub fn rasterize_drawing(
    canvas: &mut RgbaFrame,
    props: &DrawingProperties,
    local_time: f64,
    clip_duration: f64,
    layer_opacity: f32,
) {
    let w = canvas.width as f32;
    let h = canvas.height as f32;
    let speed = props.playback_speed.clamp(0.05, 50.0);

    if props.animate_reveal && props.has_recorded_timing() {
        let eval_time = (local_time * speed).max(0.0);
        for stroke in &props.strokes {
            draw_stroke_at_recorded_time(canvas, stroke, w, h, layer_opacity, eval_time);
        }
        return;
    }

    let progress = if clip_duration > 1e-4 {
        ((local_time * speed) / clip_duration).clamp(0.0, 1.0)
    } else {
        1.0
    };

    let visible_strokes: Vec<&DrawingStroke> = props
        .strokes
        .iter()
        .filter(|s| !s.points.is_empty() && s.disappear_at.is_none())
        .collect();
    let n_strokes = visible_strokes.len();
    for (idx, stroke) in visible_strokes.iter().enumerate() {
        let stroke_progress = if props.animate_reveal && n_strokes > 0 {
            let slice = 1.0 / n_strokes as f64;
            let start_p = idx as f64 * slice;
            if progress <= start_p {
                continue;
            }
            ((progress - start_p) / slice).clamp(0.0, 1.0) as f32
        } else {
            1.0
        };
        draw_stroke(canvas, stroke, w, h, layer_opacity, stroke_progress);
    }
}

fn effective_stroke_color_and_radius(
    stroke: &DrawingStroke,
    h: f32,
    layer_opacity: f32,
) -> Option<([u8; 4], f32)> {
    let mut color = stroke.color;
    let base_alpha = (color[3] as f32 / 255.0) * layer_opacity.clamp(0.0, 1.0);
    let alpha = match stroke.tool {
        DrawingTool::Highlighter => (base_alpha * 0.42).min(0.65),
        _ => base_alpha,
    };
    if alpha <= 0.002 {
        return None;
    }
    color[3] = (alpha * 255.0) as u8;
    let radius = (stroke.width_rel * h * 0.5).max(1.0);
    Some((color, radius))
}

fn draw_stroke_at_recorded_time(
    canvas: &mut RgbaFrame,
    stroke: &DrawingStroke,
    w: f32,
    h: f32,
    layer_opacity: f32,
    eval_time: f64,
) {
    if stroke.points.is_empty() {
        return;
    }
    if stroke.disappear_at.is_some_and(|d| eval_time >= d) {
        return;
    }
    if eval_time < stroke.appear_at {
        return;
    }

    if stroke.point_times.is_empty() || stroke.point_times.len() != stroke.points.len() {
        draw_stroke(canvas, stroke, w, h, layer_opacity, 1.0);
        return;
    }

    let idx = stroke.point_times.partition_point(|&t| t <= eval_time);
    if idx == 0 {
        return;
    }

    let Some((color, radius)) = effective_stroke_color_and_radius(stroke, h, layer_opacity) else {
        return;
    };
    let to_px = |p: [f32; 2]| (p[0] * w, p[1] * h);

    match stroke.tool {
        DrawingTool::Freehand | DrawingTool::Highlighter => {
            let pts = &stroke.points[..idx];
            let interp_tip = if idx < stroke.points.len() {
                let t0 = stroke.point_times[idx - 1];
                let t1 = stroke.point_times[idx];
                let span = t1 - t0;
                let frac = if span > 1e-6 {
                    ((eval_time - t0) / span).clamp(0.0, 1.0) as f32
                } else {
                    1.0
                };
                if frac > 1e-4 {
                    let p0 = stroke.points[idx - 1];
                    let p1 = stroke.points[idx];
                    Some([p0[0] + (p1[0] - p0[0]) * frac, p0[1] + (p1[1] - p0[1]) * frac])
                } else {
                    None
                }
            } else {
                None
            };

            if pts.len() == 1 && interp_tip.is_none() {
                let (x, y) = to_px(pts[0]);
                draw_disc(canvas, x, y, radius, color);
            } else {
                for seg in pts.windows(2) {
                    let (x0, y0) = to_px(seg[0]);
                    let (x1, y1) = to_px(seg[1]);
                    draw_capsule(canvas, x0, y0, x1, y1, radius, color);
                }
                if let Some(tip) = interp_tip {
                    let (x0, y0) = to_px(*pts.last().unwrap());
                    let (x1, y1) = to_px(tip);
                    draw_capsule(canvas, x0, y0, x1, y1, radius, color);
                }
            }
        }
        _ => {
            let end_pt = if idx >= stroke.points.len() {
                *stroke.points.last().unwrap()
            } else {
                let t0 = stroke.point_times[idx - 1];
                let t1 = stroke.point_times[idx];
                let span = t1 - t0;
                let frac = if span > 1e-6 {
                    ((eval_time - t0) / span).clamp(0.0, 1.0) as f32
                } else {
                    1.0
                };
                let p0 = stroke.points[idx - 1];
                let p1 = stroke.points[idx];
                [p0[0] + (p1[0] - p0[0]) * frac, p0[1] + (p1[1] - p0[1]) * frac]
            };
            draw_shape_endpoints(
                canvas,
                stroke.tool,
                stroke.points[0],
                end_pt,
                w,
                h,
                radius,
                color,
            );
        }
    }
}

fn draw_stroke(
    canvas: &mut RgbaFrame,
    stroke: &DrawingStroke,
    w: f32,
    h: f32,
    layer_opacity: f32,
    reveal: f32,
) {
    let Some((color, radius)) = effective_stroke_color_and_radius(stroke, h, layer_opacity) else {
        return;
    };
    let to_px = |p: [f32; 2]| (p[0] * w, p[1] * h);

    match stroke.tool {
        DrawingTool::Freehand | DrawingTool::Highlighter => {
            let max_pts = ((stroke.points.len() as f32 * reveal).ceil() as usize)
                .clamp(1, stroke.points.len());
            let pts = &stroke.points[..max_pts];
            if pts.len() == 1 {
                let (x, y) = to_px(pts[0]);
                draw_disc(canvas, x, y, radius, color);
            } else {
                for seg in pts.windows(2) {
                    let (x0, y0) = to_px(seg[0]);
                    let (x1, y1) = to_px(seg[1]);
                    draw_capsule(canvas, x0, y0, x1, y1, radius, color);
                }
            }
        }
        _ => {
            if stroke.points.len() >= 2 {
                let p0 = stroke.points[0];
                let p_last = *stroke.points.last().unwrap();
                let p1 = [
                    p0[0] + (p_last[0] - p0[0]) * reveal,
                    p0[1] + (p_last[1] - p0[1]) * reveal,
                ];
                draw_shape_endpoints(canvas, stroke.tool, p0, p1, w, h, radius, color);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_shape_endpoints(
    canvas: &mut RgbaFrame,
    tool: DrawingTool,
    p0: [f32; 2],
    p1: [f32; 2],
    w: f32,
    h: f32,
    radius: f32,
    color: [u8; 4],
) {
    let (ax, ay) = (p0[0] * w, p0[1] * h);
    let (bx, by) = (p1[0] * w, p1[1] * h);

    match tool {
        DrawingTool::Line => {
            draw_capsule(canvas, ax, ay, bx, by, radius, color);
        }
        DrawingTool::Arrow => {
            draw_capsule(canvas, ax, ay, bx, by, radius, color);
            let dx = bx - ax;
            let dy = by - ay;
            let len = (dx * dx + dy * dy).sqrt();
            if len > 2.0 {
                let head_len = (radius * 5.0).clamp(12.0, len * 0.45);
                let angle = dy.atan2(dx);
                let a1 = angle + 2.55;
                let a2 = angle - 2.55;
                draw_capsule(
                    canvas,
                    bx,
                    by,
                    bx + head_len * a1.cos(),
                    by + head_len * a1.sin(),
                    radius,
                    color,
                );
                draw_capsule(
                    canvas,
                    bx,
                    by,
                    bx + head_len * a2.cos(),
                    by + head_len * a2.sin(),
                    radius,
                    color,
                );
            }
        }
        DrawingTool::Rect => {
            let (x0, x1) = (ax.min(bx), ax.max(bx));
            let (y0, y1) = (ay.min(by), ay.max(by));
            draw_capsule(canvas, x0, y0, x1, y0, radius, color);
            draw_capsule(canvas, x1, y0, x1, y1, radius, color);
            draw_capsule(canvas, x1, y1, x0, y1, radius, color);
            draw_capsule(canvas, x0, y1, x0, y0, radius, color);
        }
        DrawingTool::FilledRect => {
            let x0 = (ax.min(bx).floor() as i32).max(0) as u32;
            let x1 = (ax.max(bx).ceil() as i32).min(canvas.width as i32) as u32;
            let y0 = (ay.min(by).floor() as i32).max(0) as u32;
            let y1 = (ay.max(by).ceil() as i32).min(canvas.height as i32) as u32;
            let sa = color[3] as f32 / 255.0;
            for py in y0..y1 {
                let row = (py as usize) * (canvas.width as usize);
                for px in x0..x1 {
                    let idx = (row + px as usize) * 4;
                    blend_pixel(&mut canvas.data[idx..idx + 4], color[0], color[1], color[2], sa);
                }
            }
        }
        DrawingTool::Ellipse | DrawingTool::FilledEllipse => {
            let cx = (ax + bx) * 0.5;
            let cy = (ay + by) * 0.5;
            let rx = ((bx - ax).abs() * 0.5).max(1.0);
            let ry = ((by - ay).abs() * 0.5).max(1.0);
            let filled = tool == DrawingTool::FilledEllipse;
            draw_ellipse(canvas, cx, cy, rx, ry, radius * 2.0, filled, color);
        }
        DrawingTool::Freehand | DrawingTool::Highlighter => {}
    }
}

fn draw_disc(canvas: &mut RgbaFrame, cx: f32, cy: f32, radius: f32, color: [u8; 4]) {
    let r_pad = radius + 1.5;
    let x0 = ((cx - r_pad).floor() as i32).max(0) as u32;
    let x1 = ((cx + r_pad).ceil() as i32).min(canvas.width as i32) as u32;
    let y0 = ((cy - r_pad).floor() as i32).max(0) as u32;
    let y1 = ((cy + r_pad).ceil() as i32).min(canvas.height as i32) as u32;
    let base_a = color[3] as f32 / 255.0;

    for py in y0..y1 {
        let dy = py as f32 + 0.5 - cy;
        let row = (py as usize) * (canvas.width as usize);
        for px in x0..x1 {
            let dx = px as f32 + 0.5 - cx;
            let d = (dx * dx + dy * dy).sqrt();
            if d < radius + 1.0 {
                let aa = (radius + 0.5 - d).clamp(0.0, 1.0);
                let idx = (row + px as usize) * 4;
                blend_pixel(
                    &mut canvas.data[idx..idx + 4],
                    color[0],
                    color[1],
                    color[2],
                    base_a * aa,
                );
            }
        }
    }
}

/// Anti-aliased round-capped line segment using exact point-to-segment distance.
fn draw_capsule(
    canvas: &mut RgbaFrame,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    radius: f32,
    color: [u8; 4],
) {
    let pad = radius + 1.5;
    let min_x = ((x0.min(x1) - pad).floor() as i32).max(0) as u32;
    let max_x = ((x0.max(x1) + pad).ceil() as i32).min(canvas.width as i32) as u32;
    let min_y = ((y0.min(y1) - pad).floor() as i32).max(0) as u32;
    let max_y = ((y0.max(y1) + pad).ceil() as i32).min(canvas.height as i32) as u32;

    let vx = x1 - x0;
    let vy = y1 - y0;
    let len2 = vx * vx + vy * vy;
    let base_a = color[3] as f32 / 255.0;

    for py in min_y..max_y {
        let p_y = py as f32 + 0.5;
        let row = (py as usize) * (canvas.width as usize);
        for px in min_x..max_x {
            let p_x = px as f32 + 0.5;
            let t = if len2 > 1e-4 {
                (((p_x - x0) * vx + (p_y - y0) * vy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let proj_x = x0 + t * vx;
            let proj_y = y0 + t * vy;
            let d = ((p_x - proj_x).powi(2) + (p_y - proj_y).powi(2)).sqrt();
            if d < radius + 1.0 {
                let aa = (radius + 0.5 - d).clamp(0.0, 1.0);
                let idx = (row + px as usize) * 4;
                blend_pixel(
                    &mut canvas.data[idx..idx + 4],
                    color[0],
                    color[1],
                    color[2],
                    base_a * aa,
                );
            }
        }
    }
}

fn draw_ellipse(
    canvas: &mut RgbaFrame,
    cx: f32,
    cy: f32,
    rx: f32,
    ry: f32,
    stroke_w: f32,
    filled: bool,
    color: [u8; 4],
) {
    let half_sw = stroke_w * 0.5;
    let pad = half_sw + 2.0;
    let min_x = ((cx - rx - pad).floor() as i32).max(0) as u32;
    let max_x = ((cx + rx + pad).ceil() as i32).min(canvas.width as i32) as u32;
    let min_y = ((cy - ry - pad).floor() as i32).max(0) as u32;
    let max_y = ((cy + ry + pad).ceil() as i32).min(canvas.height as i32) as u32;
    let base_a = color[3] as f32 / 255.0;

    for py in min_y..max_y {
        let dy = (py as f32 + 0.5) - cy;
        let row = (py as usize) * (canvas.width as usize);
        for px in min_x..max_x {
            let dx = (px as f32 + 0.5) - cx;
            // Approximate Euclidean SDF to ellipse boundary using gradient normalization
            let nx = dx / rx;
            let ny = dy / ry;
            let f = (nx * nx + ny * ny).sqrt() - 1.0;
            let gx = nx / rx;
            let gy = ny / ry;
            let grad = (gx * gx + gy * gy).sqrt().max(1e-5);
            let approx_dist = f / grad;

            let aa = if filled {
                (0.5 - approx_dist).clamp(0.0, 1.0)
            } else {
                (half_sw + 0.5 - approx_dist.abs()).clamp(0.0, 1.0)
            };

            if aa > 0.005 {
                let idx = (row + px as usize) * 4;
                blend_pixel(
                    &mut canvas.data[idx..idx + 4],
                    color[0],
                    color[1],
                    color[2],
                    base_a * aa,
                );
            }
        }
    }
}
