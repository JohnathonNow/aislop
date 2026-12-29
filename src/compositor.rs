use crate::media::{downscale_rgba_frame, MediaCache, RgbaFrame};
use crate::model::{
    BlendMode, ChromaKeyFilter, Clip, ClipContent, ClipDropShadow, ClipId, ClipMask, CornerPin,
    CropRect, DrawingProperties, DrawingStroke, DrawingTool, Easing, GeneratorKind,
    GeneratorShapeKind, MaskShape, MulticamClipData, Project, ReframeTargetAspect,
    StabilizationSample, TextAlign, TextAnimationKind, TextProperties, Track, TrackKind,
    TrackMatteKind, Transform, TransitionKind, VideoStabilization, VisualizerStyle,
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

/// Options controlling preview/export compositing behavior.
#[derive(Debug, Clone, Copy, Default)]
pub struct RenderOptions {
    pub use_proxy: bool,
    pub bypass_effects: bool,
    /// When true, renders active Multicam clips as a 2x2 angle preview grid with active highlight.
    pub multicam_grid_preview: bool,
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
    render_frame_with_options(
        project,
        cache,
        fonts,
        timeline_time,
        out_w,
        out_h,
        RenderOptions::default(),
    )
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
    render_frame_with_options(
        project,
        cache,
        fonts,
        timeline_time,
        out_w,
        out_h,
        RenderOptions {
            use_proxy,
            ..RenderOptions::default()
        },
    )
}

/// Renders a composited frame with explicit `RenderOptions` (proxy, FX bypass, multicam quad grid).
pub fn render_frame_with_options(
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    timeline_time: f64,
    out_w: u32,
    out_h: u32,
    opts: RenderOptions,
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
        opts,
        0,
    );
    canvas
}

/// Composites an A/B split-screen comparison: left of `split_x_norm` shows `raw`, right shows `graded`.
pub fn composite_ab_split(raw: &RgbaFrame, graded: &RgbaFrame, split_x_norm: f32) -> RgbaFrame {
    if raw.width != graded.width || raw.height != graded.height {
        return graded.clone();
    }
    let w = raw.width as usize;
    let h = raw.height as usize;
    let split_col = ((split_x_norm.clamp(0.0, 1.0) * w as f32).round() as usize).min(w);
    let mut out = graded.clone();
    for y in 0..h {
        let row = y * w * 4;
        let bytes = split_col * 4;
        out.data[row..row + bytes].copy_from_slice(&raw.data[row..row + bytes]);
    }
    out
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
    opts: RenderOptions,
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

        let has_track_fx = !opts.bypass_effects && track.has_active_effects();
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
                if opts.bypass_effects {
                    continue;
                }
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
                    opts,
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
                        opts,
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
                    opts,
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
                    opts,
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

    let eff_mask = clip.mask.evaluate_at(local_time);
    let mut graded = canvas.clone();
    if clip.has_active_effects() {
        crate::effects::apply_video_effects(&mut graded, &clip.effects, local_time);
    }
    if clip.crop.is_active() || eff_mask.is_active() {
        graded = apply_crop_and_mask(&graded, &clip.crop, &eff_mask);
    }
    if opacity < 0.999 {
        for px in graded.data.chunks_exact_mut(4) {
            px[3] = (px[3] as f32 * opacity).round().clamp(0.0, 255.0) as u8;
        }
    }
    if clip.blend_mode == BlendMode::Normal
        && !clip.crop.is_active()
        && !eff_mask.is_active()
        && opacity >= 0.999
    {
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
    opts: RenderOptions,
    depth: usize,
) {
    // Track Matte wrapper: render clip to isolated layer, modulate alpha by matte track, then composite
    if clip.track_matte.is_active() && depth < 6 {
        if let Some(matte_tid) = clip.track_matte.source_track_id {
            if let Some(matte_track) = project.tracks.iter().find(|t| t.id == matte_tid) {
                let mut clip_layer = RgbaFrame::new(out_w, out_h, [0, 0, 0, 0]);
                let mut matte_layer = RgbaFrame::new(out_w, out_h, [0, 0, 0, 0]);
                let mut unmatted_clip = clip.clone();
                unmatted_clip.track_matte.kind = TrackMatteKind::None;
                render_clip_onto(
                    &mut clip_layer,
                    project,
                    cache,
                    fonts,
                    &unmatted_clip,
                    timeline_time,
                    out_w,
                    out_h,
                    opts,
                    depth + 1,
                );
                render_tracks_onto(
                    &mut matte_layer,
                    std::slice::from_ref(matte_track),
                    project,
                    cache,
                    fonts,
                    timeline_time,
                    out_w,
                    out_h,
                    opts,
                    depth + 1,
                );
                apply_track_matte(&mut clip_layer, &matte_layer, clip.track_matte.kind);
                composite_over_layer_mode(dst, &clip_layer, clip.blend_mode);
                return;
            }
        }
    }

    // Shutter-angle Motion Blur: multi-sample sub-frame accumulation for animated clips
    let has_motion = !clip.keyframes.is_empty() || clip.parent_clip_id.is_some();
    if !opts.bypass_effects
        && clip.motion_blur_shutter_deg > 1.0
        && has_motion
        && depth < 5
    {
        let samples = (clip.motion_blur_samples.clamp(2, 8)) as usize;
        let shutter_sec =
            (clip.motion_blur_shutter_deg.clamp(1.0, 360.0) as f64 / 360.0) / project.fps.max(1.0);
        let mut accum_r = vec![0.0_f32; (out_w as usize) * (out_h as usize)];
        let mut accum_g = vec![0.0_f32; (out_w as usize) * (out_h as usize)];
        let mut accum_b = vec![0.0_f32; (out_w as usize) * (out_h as usize)];
        let mut accum_a = vec![0.0_f32; (out_w as usize) * (out_h as usize)];
        let mut no_blur = clip.clone();
        no_blur.motion_blur_shutter_deg = 0.0;
        for s in 0..samples {
            let frac = (s as f64 / (samples - 1) as f64) - 0.5;
            let sample_t = (timeline_time + frac * shutter_sec)
                .clamp(clip.start_time, clip.end_time());
            let mut sub = RgbaFrame::new(out_w, out_h, [0, 0, 0, 0]);
            render_clip_single_sample(
                &mut sub,
                project,
                cache,
                fonts,
                &no_blur,
                sample_t,
                out_w,
                out_h,
                opts,
                depth + 1,
            );
            for (i, px) in sub.data.chunks_exact(4).enumerate() {
                let a = px[3] as f32 / 255.0;
                accum_r[i] += px[0] as f32 * a;
                accum_g[i] += px[1] as f32 * a;
                accum_b[i] += px[2] as f32 * a;
                accum_a[i] += a;
            }
        }
        let inv_n = 1.0 / samples as f32;
        let mut blurred = RgbaFrame::new(out_w, out_h, [0, 0, 0, 0]);
        for i in 0..accum_a.len() {
            let avg_a = accum_a[i] * inv_n;
            if avg_a > 1e-4 {
                let inv_a = 1.0 / (accum_a[i].max(1e-5));
                blurred.data[i * 4] = (accum_r[i] * inv_a).clamp(0.0, 255.0) as u8;
                blurred.data[i * 4 + 1] = (accum_g[i] * inv_a).clamp(0.0, 255.0) as u8;
                blurred.data[i * 4 + 2] = (accum_b[i] * inv_a).clamp(0.0, 255.0) as u8;
                blurred.data[i * 4 + 3] = (avg_a * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
        composite_over_layer_mode(dst, &blurred, clip.blend_mode);
        return;
    }

    render_clip_single_sample(
        dst,
        project,
        cache,
        fonts,
        clip,
        timeline_time,
        out_w,
        out_h,
        opts,
        depth,
    );
}

#[allow(clippy::too_many_arguments)]
fn render_clip_single_sample(
    dst: &mut RgbaFrame,
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    clip: &Clip,
    timeline_time: f64,
    out_w: u32,
    out_h: u32,
    opts: RenderOptions,
    depth: usize,
) {
    let local_time = (timeline_time - clip.start_time).clamp(0.0, clip.duration.max(0.0));
    let mut transform = if clip.parent_clip_id.is_some() {
        project
            .evaluate_world_transform(clip.id, clip.start_time + local_time)
            .unwrap_or_else(|| clip.evaluate_transform(clip.start_time + local_time))
    } else {
        clip.evaluate_transform(clip.start_time + local_time)
    };
    let allow_fx = !opts.bypass_effects;
    if allow_fx && clip.stabilization.is_active() {
        let (sdx, sdy, srot, sscale) = clip.stabilization.evaluate_at(local_time);
        transform.x += sdx;
        transform.y += sdy;
        transform.rotation_deg += srot;
        transform.scale_x *= sscale;
        transform.scale_y *= sscale;
    }
    if transform.opacity <= 0.001 {
        return;
    }
    let eff_mask = clip.mask.evaluate_at(local_time);
    let corner_pin = if allow_fx && clip.corner_pin.is_active() {
        Some(&clip.corner_pin)
    } else {
        None
    };
    let drop_shadow = if allow_fx && clip.drop_shadow.enabled {
        Some(&clip.drop_shadow)
    } else {
        None
    };

    match &clip.content {
        ClipContent::Video { asset_id, .. } | ClipContent::Image { asset_id } => {
            if let Some(asset) = project.get_asset(*asset_id) {
                let source_time = clip.source_time_at(timeline_time, asset.duration);
                let frame_opt =
                    if clip.frame_blending && matches!(clip.content, ClipContent::Video { .. }) {
                        cache.get_visual_frame_blended(
                            asset,
                            source_time,
                            out_w,
                            out_h,
                            opts.use_proxy,
                        )
                    } else {
                        cache.get_visual_frame_with_proxy(
                            asset,
                            source_time,
                            out_w,
                            out_h,
                            opts.use_proxy,
                        )
                    };
                if let Some(src) = frame_opt {
                    let has_chroma = allow_fx && clip.chroma_key.enabled;
                    let has_effects = allow_fx && clip.has_active_effects();
                    let has_crop_mask = clip.crop.is_active() || eff_mask.is_active();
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
                            processed = apply_crop_and_mask(&processed, &clip.crop, &eff_mask);
                        }
                        composite_clip_surface(
                            dst,
                            &processed,
                            &transform,
                            clip.anchor,
                            corner_pin,
                            drop_shadow,
                            clip.blend_mode,
                            true,
                        );
                    } else {
                        composite_clip_surface(
                            dst,
                            &src,
                            &transform,
                            clip.anchor,
                            corner_pin,
                            drop_shadow,
                            clip.blend_mode,
                            true,
                        );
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
                if allow_fx && clip.has_active_effects() {
                    crate::effects::apply_video_effects(&mut text_frame, &clip.effects, local_time);
                }
                if clip.crop.is_active() || eff_mask.is_active() {
                    text_frame = apply_crop_and_mask(&text_frame, &clip.crop, &eff_mask);
                }
                composite_clip_surface(
                    dst,
                    &text_frame,
                    &eff_transform,
                    clip.anchor,
                    corner_pin,
                    drop_shadow,
                    clip.blend_mode,
                    false,
                );
            }
        }
        ClipContent::Drawing(props) => {
            let needs_layer = (allow_fx && clip.has_active_effects())
                || clip.crop.is_active()
                || eff_mask.is_active()
                || clip.blend_mode != BlendMode::Normal
                || corner_pin.is_some()
                || drop_shadow.is_some()
                || clip.parent_clip_id.is_some();
            if needs_layer {
                let mut draw_layer = RgbaFrame::new(out_w, out_h, [0, 0, 0, 0]);
                rasterize_drawing(
                    &mut draw_layer,
                    props,
                    local_time,
                    clip.duration,
                    transform.opacity,
                );
                if allow_fx && clip.has_active_effects() {
                    crate::effects::apply_video_effects(&mut draw_layer, &clip.effects, local_time);
                }
                if clip.crop.is_active() || eff_mask.is_active() {
                    draw_layer = apply_crop_and_mask(&draw_layer, &clip.crop, &eff_mask);
                }
                if corner_pin.is_some() || drop_shadow.is_some() || clip.parent_clip_id.is_some() {
                    composite_clip_surface(
                        dst,
                        &draw_layer,
                        &transform,
                        clip.anchor,
                        corner_pin,
                        drop_shadow,
                        clip.blend_mode,
                        true,
                    );
                } else {
                    composite_over_layer_mode(dst, &draw_layer, clip.blend_mode);
                }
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
                opts,
                depth + 1,
            );
            if allow_fx && clip.chroma_key.enabled {
                nested_canvas = apply_chroma_key(&nested_canvas, &clip.chroma_key);
            }
            if allow_fx && clip.has_active_effects() {
                crate::effects::apply_video_effects(&mut nested_canvas, &clip.effects, local_time);
            }
            if clip.crop.is_active() || eff_mask.is_active() {
                nested_canvas = apply_crop_and_mask(&nested_canvas, &clip.crop, &eff_mask);
            }
            composite_clip_surface(
                dst,
                &nested_canvas,
                &transform,
                clip.anchor,
                corner_pin,
                drop_shadow,
                clip.blend_mode,
                true,
            );
        }
        ClipContent::Generator(gen_kind) => {
            let mut gen_frame = rasterize_generator(
                gen_kind,
                project,
                cache,
                fonts,
                timeline_time,
                local_time,
                out_w,
                out_h,
            );
            if allow_fx && clip.chroma_key.enabled {
                gen_frame = apply_chroma_key(&gen_frame, &clip.chroma_key);
            }
            if allow_fx && clip.has_active_effects() {
                crate::effects::apply_video_effects(&mut gen_frame, &clip.effects, local_time);
            }
            if clip.crop.is_active() || eff_mask.is_active() {
                gen_frame = apply_crop_and_mask(&gen_frame, &clip.crop, &eff_mask);
            }
            composite_clip_surface(
                dst,
                &gen_frame,
                &transform,
                clip.anchor,
                corner_pin,
                drop_shadow,
                clip.blend_mode,
                true,
            );
        }
        ClipContent::Multicam(mc_data) => {
            if let Some(mut mc_frame) = render_multicam_frame(
                mc_data,
                project,
                cache,
                fonts,
                clip,
                timeline_time,
                local_time,
                out_w,
                out_h,
                opts,
            ) {
                if allow_fx && clip.chroma_key.enabled {
                    mc_frame = apply_chroma_key(&mc_frame, &clip.chroma_key);
                }
                if allow_fx && clip.has_active_effects() {
                    crate::effects::apply_video_effects(&mut mc_frame, &clip.effects, local_time);
                }
                if clip.crop.is_active() || eff_mask.is_active() {
                    mc_frame = apply_crop_and_mask(&mc_frame, &clip.crop, &eff_mask);
                }
                composite_clip_surface(
                    dst,
                    &mc_frame,
                    &transform,
                    clip.anchor,
                    corner_pin,
                    drop_shadow,
                    clip.blend_mode,
                    true,
                );
            }
        }
        ClipContent::Adjustment | ClipContent::Audio { .. } => {}
    }
}

/// Applies an Alpha or Luma Track Matte (optionally inverted) from `matte` onto `layer`'s alpha channel.
pub fn apply_track_matte(layer: &mut RgbaFrame, matte: &RgbaFrame, kind: TrackMatteKind) {
    if kind == TrackMatteKind::None || layer.width != matte.width || layer.height != matte.height {
        return;
    }
    for (lpx, mpx) in layer
        .data
        .chunks_exact_mut(4)
        .zip(matte.data.chunks_exact(4))
    {
        if lpx[3] == 0 {
            continue;
        }
        let m_val = match kind {
            TrackMatteKind::None => 1.0,
            TrackMatteKind::Alpha => mpx[3] as f32 / 255.0,
            TrackMatteKind::AlphaInverted => 1.0 - (mpx[3] as f32 / 255.0),
            TrackMatteKind::Luma => {
                let luma = (0.299 * mpx[0] as f32 + 0.587 * mpx[1] as f32 + 0.114 * mpx[2] as f32)
                    / 255.0;
                luma * (mpx[3] as f32 / 255.0)
            }
            TrackMatteKind::LumaInverted => {
                let luma = (0.299 * mpx[0] as f32 + 0.587 * mpx[1] as f32 + 0.114 * mpx[2] as f32)
                    / 255.0;
                1.0 - luma * (mpx[3] as f32 / 255.0)
            }
        };
        lpx[3] = (lpx[3] as f32 * m_val.clamp(0.0, 1.0)).round() as u8;
    }
}

/// Unified clip surface compositor supporting anchor pivot, 3D corner-pin homography, and drop shadow.
#[allow(clippy::too_many_arguments)]
fn composite_clip_surface(
    dst: &mut RgbaFrame,
    src: &RgbaFrame,
    tr: &Transform,
    anchor: [f32; 2],
    corner_pin: Option<&CornerPin>,
    drop_shadow: Option<&ClipDropShadow>,
    mode: BlendMode,
    fit_to_canvas: bool,
) {
    if src.width == 0 || src.height == 0 || tr.scale_x.abs() < 1e-4 || tr.scale_y.abs() < 1e-4 {
        return;
    }
    let dw = dst.width as f32;
    let dh = dst.height as f32;
    let sw = src.width as f32;
    let sh = src.height as f32;
    let (draw_w, draw_h) = if fit_to_canvas {
        let fit = (dw / sw).min(dh / sh);
        (sw * fit * tr.scale_x.abs(), sh * fit * tr.scale_y.abs())
    } else {
        (sw * tr.scale_x.abs(), sh * tr.scale_y.abs())
    };
    if draw_w < 1.0 || draw_h < 1.0 {
        return;
    }

    // Apply custom anchor/pivot offset: shifting pivot shifts the rendered center after rotation
    let ax = (anchor[0] - 0.5) * draw_w;
    let ay = (anchor[1] - 0.5) * draw_h;
    let rad = tr.rotation_deg.to_radians();
    let (sr, cr) = rad.sin_cos();
    let cx = tr.x * dw - (ax * cr - ay * sr);
    let cy = tr.y * dh - (ax * sr + ay * cr);

    // Optional drop shadow rendered behind the clip surface
    if let Some(shd) = drop_shadow {
        if shd.opacity > 0.01 {
            let mut shadow_layer = RgbaFrame::new(dst.width, dst.height, [0, 0, 0, 0]);
            let sh_tr = Transform {
                x: tr.x + shd.offset_x,
                y: tr.y + shd.offset_y,
                ..*tr
            };
            let sh_cx = sh_tr.x * dw - (ax * cr - ay * sr);
            let sh_cy = sh_tr.y * dh - (ax * sr + ay * cr);
            if let Some(cp) = corner_pin {
                blit_corner_pin(
                    &mut shadow_layer,
                    src,
                    sh_cx,
                    sh_cy,
                    draw_w,
                    draw_h,
                    tr.rotation_deg,
                    tr.opacity * shd.opacity,
                    cp,
                    BlendMode::Normal,
                );
            } else {
                blit_transformed_mode(
                    &mut shadow_layer,
                    src,
                    sh_cx,
                    sh_cy,
                    draw_w,
                    draw_h,
                    tr.rotation_deg,
                    tr.opacity * shd.opacity,
                    BlendMode::Normal,
                );
            }
            // Tint silhouette to shadow color
            let sc = shd.color;
            let sa_scale = sc[3] as f32 / 255.0;
            for px in shadow_layer.data.chunks_exact_mut(4) {
                if px[3] > 0 {
                    px[0] = sc[0];
                    px[1] = sc[1];
                    px[2] = sc[2];
                    px[3] = (px[3] as f32 * sa_scale).round().clamp(0.0, 255.0) as u8;
                }
            }
            let blur_r = ((shd.blur_px * (dh / 1080.0)).round() as usize).clamp(0, 24);
            if blur_r >= 1 {
                box_blur_alpha_rgba(&mut shadow_layer, blur_r);
            }
            composite_over_layer_mode(dst, &shadow_layer, BlendMode::Normal);
        }
    }

    if let Some(cp) = corner_pin {
        blit_corner_pin(
            dst,
            src,
            cx,
            cy,
            draw_w,
            draw_h,
            tr.rotation_deg,
            tr.opacity,
            cp,
            mode,
        );
    } else {
        blit_transformed_mode(dst, src, cx, cy, draw_w, draw_h, tr.rotation_deg, tr.opacity, mode);
    }
}

/// Fast separable box blur on RGBA premultiplied-alpha buffer (used for drop shadows).
fn box_blur_alpha_rgba(frame: &mut RgbaFrame, radius: usize) {
    let w = frame.width as usize;
    let h = frame.height as usize;
    if w < 2 || h < 2 || radius == 0 {
        return;
    }
    let r = radius.min(w.min(h) / 2).max(1);
    let win = (2 * r + 1) as f32;
    let mut tmp = vec![0u8; frame.data.len()];
    // Horizontal pass (only alpha needs blurring since RGB is uniform shadow color)
    for y in 0..h {
        let row = y * w * 4;
        let mut sum_a = 0.0_f32;
        for dx in -(r as isize)..=(r as isize) {
            let sx = dx.clamp(0, (w - 1) as isize) as usize;
            sum_a += frame.data[row + sx * 4 + 3] as f32;
        }
        for x in 0..w {
            let idx = row + x * 4;
            tmp[idx] = frame.data[idx];
            tmp[idx + 1] = frame.data[idx + 1];
            tmp[idx + 2] = frame.data[idx + 2];
            tmp[idx + 3] = (sum_a / win).round().clamp(0.0, 255.0) as u8;
            let add_x = (x + r + 1).min(w - 1);
            let sub_x = x.saturating_sub(r);
            sum_a += frame.data[row + add_x * 4 + 3] as f32
                - frame.data[row + sub_x * 4 + 3] as f32;
        }
    }
    // Vertical pass
    for x in 0..w {
        let mut sum_a = 0.0_f32;
        for dy in -(r as isize)..=(r as isize) {
            let sy = dy.clamp(0, (h - 1) as isize) as usize;
            sum_a += tmp[(sy * w + x) * 4 + 3] as f32;
        }
        for y in 0..h {
            let idx = (y * w + x) * 4;
            frame.data[idx + 3] = (sum_a / win).round().clamp(0.0, 255.0) as u8;
            let add_y = (y + r + 1).min(h - 1);
            let sub_y = y.saturating_sub(r);
            sum_a += tmp[(add_y * w + x) * 4 + 3] as f32
                - tmp[(sub_y * w + x) * 4 + 3] as f32;
        }
    }
}

/// Solves a 3x3 projective homography mapping `src_pts` (`[TL, TR, BR, BL]`) to `dst_pts`.
/// Returns row-major 3x3 matrix `[h0..h8]` with `h8 = 1.0`, or `None` if degenerate.
pub fn solve_homography_3x3(src: [[f32; 2]; 4], dst: [[f32; 2]; 4]) -> Option<[f32; 9]> {
    // 8x8 linear system A * h = b solved via Gaussian elimination with partial pivoting
    let mut a = [[0.0_f64; 9]; 8];
    for i in 0..4 {
        let (x, y) = (src[i][0] as f64, src[i][1] as f64);
        let (u, v) = (dst[i][0] as f64, dst[i][1] as f64);
        a[2 * i] = [x, y, 1.0, 0.0, 0.0, 0.0, -u * x, -u * y, u];
        a[2 * i + 1] = [0.0, 0.0, 0.0, x, y, 1.0, -v * x, -v * y, v];
    }
    for col in 0..8 {
        let mut pivot = col;
        let mut best = a[col][col].abs();
        for row in (col + 1)..8 {
            if a[row][col].abs() > best {
                best = a[row][col].abs();
                pivot = row;
            }
        }
        if best < 1e-10 {
            return None;
        }
        a.swap(col, pivot);
        let diag = a[col][col];
        for c in col..9 {
            a[col][c] /= diag;
        }
        for row in 0..8 {
            if row != col {
                let factor = a[row][col];
                for c in col..9 {
                    a[row][c] -= factor * a[col][c];
                }
            }
        }
    }
    Some([
        a[0][8] as f32,
        a[1][8] as f32,
        a[2][8] as f32,
        a[3][8] as f32,
        a[4][8] as f32,
        a[5][8] as f32,
        a[6][8] as f32,
        a[7][8] as f32,
        1.0,
    ])
}

/// Blits `src` onto `dst` using 4-point projective Corner Pin + 3D pitch/yaw homography.
#[allow(clippy::too_many_arguments)]
fn blit_corner_pin(
    dst: &mut RgbaFrame,
    src: &RgbaFrame,
    cx: f32,
    cy: f32,
    draw_w: f32,
    draw_h: f32,
    rotation_deg: f32,
    opacity: f32,
    cp: &CornerPin,
    mode: BlendMode,
) {
    let quad_norm = cp.effective_quad();
    let rad = rotation_deg.to_radians();
    let (sr, cr) = rad.sin_cos();
    let mut dst_pts = [[0.0_f32; 2]; 4];
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for i in 0..4 {
        let lx = (quad_norm[i][0] - 0.5) * draw_w;
        let ly = (quad_norm[i][1] - 0.5) * draw_h;
        let px = cx + lx * cr - ly * sr;
        let py = cy + lx * sr + ly * cr;
        dst_pts[i] = [px, py];
        min_x = min_x.min(px);
        max_x = max_x.max(px);
        min_y = min_y.min(py);
        max_y = max_y.max(py);
    }
    let unit = [[0.0, 0.0], [1.0, 0.0], [1.0, 1.0], [0.0, 1.0]];
    // Inverse homography: destination canvas pixel -> source normalized UV [0..1]
    let Some(h) = solve_homography_3x3(dst_pts, unit) else {
        return;
    };
    let x0 = (min_x.floor() as i32).max(0) as u32;
    let y0 = (min_y.floor() as i32).max(0) as u32;
    let x1 = (max_x.ceil() as i32).min(dst.width as i32) as u32;
    let y1 = (max_y.ceil() as i32).min(dst.height as i32) as u32;
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let opacity = opacity.clamp(0.0, 1.0);
    let sw_f = src.width as f32;
    let sh_f = src.height as f32;
    let sw_i = src.width as i32;
    let sh_i = src.height as i32;
    let dst_w = dst.width as usize;

    for py in y0..y1 {
        let y = py as f32 + 0.5;
        let row = py as usize * dst_w;
        for px in x0..x1 {
            let x = px as f32 + 0.5;
            let denom = h[6] * x + h[7] * y + h[8];
            if denom.abs() < 1e-6 {
                continue;
            }
            let u = (h[0] * x + h[1] * y + h[2]) / denom;
            let v = (h[3] * x + h[4] * y + h[5]) / denom;
            if u < 0.0 || u > 1.0 || v < 0.0 || v > 1.0 {
                continue;
            }
            let sx = u * sw_f - 0.5;
            let sy = v * sh_f - 0.5;
            let sample = sample_bilinear(src, sx, sy, sw_i, sh_i);
            let sa = (sample[3] as f32 / 255.0) * opacity;
            if sa <= 0.001 {
                continue;
            }
            let idx = (row + px as usize) * 4;
            blend_pixel_mode(
                &mut dst.data[idx..idx + 4],
                sample[0],
                sample[1],
                sample[2],
                sa,
                mode,
            );
        }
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
                    MaskShape::Polygon => {
                        if mask.points.len() >= 3 {
                            polygon_sdf(u, v, &mask.points)
                        } else {
                            let dx = (u - mcx).abs() - mhw;
                            let dy = (v - mcy).abs() - mhh;
                            dx.max(dy)
                        }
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
#[allow(dead_code)]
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
#[allow(dead_code)]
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

/// Exact signed distance to a closed polygon (`<= 0` inside, `> 0` outside) in normalized coordinates.
fn polygon_sdf(px: f32, py: f32, pts: &[[f32; 2]]) -> f32 {
    let n = pts.len();
    if n < 3 {
        return 1.0;
    }
    let mut min_d2 = f32::INFINITY;
    let mut inside = false;
    let mut j = n - 1;
    for i in 0..n {
        let a = pts[j];
        let b = pts[i];
        // Ray-casting even-odd interior test
        if ((a[1] > py) != (b[1] > py))
            && (px < (b[0] - a[0]) * (py - a[1]) / (b[1] - a[1] + 1e-9) + a[0])
        {
            inside = !inside;
        }
        // Squared distance to edge segment a..b
        let ex = b[0] - a[0];
        let ey = b[1] - a[1];
        let wx = px - a[0];
        let wy = py - a[1];
        let len2 = ex * ex + ey * ey;
        let t = if len2 > 1e-9 {
            ((wx * ex + wy * ey) / len2).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let dx = wx - ex * t;
        let dy = wy - ey * t;
        let d2 = dx * dx + dy * dy;
        if d2 < min_d2 {
            min_d2 = d2;
        }
        j = i;
    }
    let dist = min_d2.sqrt();
    if inside { -dist } else { dist }
}

/// Rasterizes a procedural video generator (`SolidColor`, `LinearGradient`, `Shape`, `CountdownTimer`, `AudioVisualizer`).
#[allow(clippy::too_many_arguments)]
pub fn rasterize_generator(
    kind: &GeneratorKind,
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    timeline_time: f64,
    local_time: f64,
    out_w: u32,
    out_h: u32,
) -> RgbaFrame {
    let w = out_w.max(2);
    let h = out_h.max(2);
    match kind {
        GeneratorKind::SolidColor { color } => RgbaFrame::new(w, h, *color),
        GeneratorKind::LinearGradient {
            start_color,
            end_color,
            angle_deg,
            animate_speed,
        } => {
            let mut frame = RgbaFrame::new(w, h, [0, 0, 0, 255]);
            let rad = ((*angle_deg as f64 + local_time * (*animate_speed as f64))
                .to_radians()) as f32;
            let dx = rad.cos();
            let dy = rad.sin();
            let wf = w as f32;
            let hf = h as f32;
            for y in 0..h as usize {
                let ny = (y as f32 + 0.5) / hf - 0.5;
                let row = y * w as usize * 4;
                for x in 0..w as usize {
                    let nx = (x as f32 + 0.5) / wf - 0.5;
                    let t = (nx * dx + ny * dy + 0.5).clamp(0.0, 1.0);
                    let inv = 1.0 - t;
                    let idx = row + x * 4;
                    for c in 0..4 {
                        frame.data[idx + c] =
                            (start_color[c] as f32 * inv + end_color[c] as f32 * t)
                                .round()
                                .clamp(0.0, 255.0) as u8;
                    }
                }
            }
            frame
        }
        GeneratorKind::Shape {
            shape_kind,
            fill_color,
            stroke_color,
            stroke_width_rel,
            corner_radius,
        } => {
            let sz = w.min(h).clamp(64, 720);
            let mut frame = RgbaFrame::new(sz, sz, [0, 0, 0, 0]);
            let sw = stroke_width_rel.clamp(0.0, 0.15);
            let cr = corner_radius.clamp(0.0, 0.45);
            let star_pts: Vec<[f32; 2]> = if *shape_kind == GeneratorShapeKind::Star {
                (0..10)
                    .map(|i| {
                        let a = -std::f32::consts::FRAC_PI_2
                            + (i as f32) * std::f32::consts::TAU / 10.0;
                        let r = if i % 2 == 0 { 0.44 } else { 0.19 };
                        [0.5 + r * a.cos(), 0.5 + r * a.sin()]
                    })
                    .collect()
            } else {
                Vec::new()
            };
            let tri_pts = [[0.5, 0.08], [0.92, 0.88], [0.08, 0.88]];
            let sf = sz as f32;
            for y in 0..sz as usize {
                let v = (y as f32 + 0.5) / sf;
                let row = y * sz as usize * 4;
                for x in 0..sz as usize {
                    let u = (x as f32 + 0.5) / sf;
                    let sdf = match shape_kind {
                        GeneratorShapeKind::Circle => {
                            ((u - 0.5).hypot(v - 0.5)) - 0.44
                        }
                        GeneratorShapeKind::Rectangle => {
                            let half = 0.42 - cr;
                            let qx = (u - 0.5).abs() - half;
                            let qy = (v - 0.5).abs() - half;
                            qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - cr
                        }
                        GeneratorShapeKind::Triangle => polygon_sdf(u, v, &tri_pts),
                        GeneratorShapeKind::Star => polygon_sdf(u, v, &star_pts),
                    };
                    let idx = row + x * 4;
                    let aa = 1.5 / sf;
                    if sdf <= aa {
                        let fill_a = ((aa - sdf) / (2.0 * aa)).clamp(0.0, 1.0);
                        blend_pixel(
                            &mut frame.data[idx..idx + 4],
                            fill_color[0],
                            fill_color[1],
                            fill_color[2],
                            (fill_color[3] as f32 / 255.0) * fill_a,
                        );
                    }
                    if sw > 1e-4 {
                        let edge_d = sdf.abs() - sw * 0.5;
                        if edge_d <= aa {
                            let st_a = ((aa - edge_d) / (2.0 * aa)).clamp(0.0, 1.0);
                            blend_pixel(
                                &mut frame.data[idx..idx + 4],
                                stroke_color[0],
                                stroke_color[1],
                                stroke_color[2],
                                (stroke_color[3] as f32 / 255.0) * st_a,
                            );
                        }
                    }
                }
            }
            frame
        }
        GeneratorKind::CountdownTimer {
            start_seconds,
            count_up,
            color,
            bg_color,
            font_size_rel,
        } => {
            let val = if *count_up {
                (*start_seconds + local_time).max(0.0)
            } else {
                (*start_seconds - local_time).max(0.0)
            };
            let mins = (val / 60.0).floor() as u32;
            let secs = (val % 60.0).floor() as u32;
            let tenths = ((val - val.floor()) * 10.0).floor() as u32;
            let label = format!("{mins:02}:{secs:02}.{tenths}");
            let props = TextProperties {
                text: label,
                font_size_rel: font_size_rel.clamp(0.04, 0.35),
                color: *color,
                outline_enabled: true,
                outline_color: [0, 0, 0, 210],
                bg_enabled: bg_color[3] > 0,
                bg_color: *bg_color,
                bg_padding_rel: 0.024,
                alignment: TextAlign::Center,
                ..TextProperties::default()
            };
            rasterize_text(&props, fonts, w, h).unwrap_or_else(|| RgbaFrame::new(w, h, [0, 0, 0, 0]))
        }
        GeneratorKind::AudioVisualizer {
            bar_count,
            color_low,
            color_high,
            style,
        } => {
            let mut frame = RgbaFrame::new(w, h, [0, 0, 0, 0]);
            let bars = (*bar_count).clamp(8, 64);
            let sr = 16_000u32;
            let win_frames = 512usize;
            let samples = crate::audio::mix_audio_range(
                project,
                cache,
                (timeline_time - 0.016).max(0.0),
                win_frames,
                sr,
            );
            let mono: Vec<f32> = samples
                .chunks_exact(2)
                .map(|c| 0.5 * (c[0] + c[1]))
                .collect();

            match style {
                VisualizerStyle::Waveform => {
                    let mid_y = h as f32 * 0.5;
                    let amp_h = h as f32 * 0.42;
                    let stroke_w = (h as f32 * 0.010).max(2.0);
                    let n = mono.len().max(2);
                    for i in 0..n - 1 {
                        let x0 = (i as f32 / (n - 1) as f32) * w as f32;
                        let x1 = ((i + 1) as f32 / (n - 1) as f32) * w as f32;
                        let y0 = mid_y - mono[i].clamp(-1.0, 1.0) * amp_h;
                        let y1 = mid_y - mono[i + 1].clamp(-1.0, 1.0) * amp_h;
                        let frac = i as f32 / (n - 1) as f32;
                        let col = lerp_rgba(*color_low, *color_high, frac);
                        draw_capsule(&mut frame, x0, y0, x1, y1, stroke_w * 0.5, col);
                    }
                }
                VisualizerStyle::Bars | VisualizerStyle::MirrorBars => {
                    // Band-energy approximation via Goertzel magnitudes across log-spaced frequencies
                    let mut mags = vec![0.0_f32; bars];
                    let n = mono.len();
                    for (bi, mag) in mags.iter_mut().enumerate() {
                        let frac = bi as f32 / (bars.saturating_sub(1).max(1)) as f32;
                        let freq = 60.0 * (4500.0_f32 / 60.0).powf(frac);
                        let omega = std::f32::consts::TAU * freq / sr as f32;
                        let coeff = 2.0 * omega.cos();
                        let mut s1 = 0.0_f32;
                        let mut s2 = 0.0_f32;
                        for &x in &mono {
                            let s0 = x + coeff * s1 - s2;
                            s2 = s1;
                            s1 = s0;
                        }
                        let power = (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0);
                        let val = (power.sqrt() / (n.max(1) as f32 * 0.14)).powf(0.65);
                        *mag = val.clamp(0.03, 1.0);
                    }

                    let pad_x = w as f32 * 0.06;
                    let avail_w = (w as f32 - pad_x * 2.0).max(8.0);
                    let slot_w = avail_w / bars as f32;
                    let bar_w = (slot_w * 0.72).max(2.0);
                    for (bi, &mag) in mags.iter().enumerate() {
                        let frac = bi as f32 / (bars.saturating_sub(1).max(1)) as f32;
                        let col = lerp_rgba(*color_low, *color_high, frac);
                        let x0 = (pad_x + bi as f32 * slot_w).round() as u32;
                        let x1 = ((x0 as f32 + bar_w).round() as u32).min(w);
                        let (y0, y1) = if *style == VisualizerStyle::MirrorBars {
                            let half = (mag * h as f32 * 0.42).max(2.0);
                            let cy = h as f32 * 0.5;
                            ((cy - half).max(0.0) as u32, (cy + half).min(h as f32) as u32)
                        } else {
                            let bh = (mag * h as f32 * 0.78).max(3.0);
                            let bottom = (h as f32 * 0.90) as u32;
                            (bottom.saturating_sub(bh as u32), bottom.min(h))
                        };
                        let a = col[3] as f32 / 255.0;
                        for py in y0..y1 {
                            let row = py as usize * w as usize * 4;
                            for px in x0..x1 {
                                let idx = row + px as usize * 4;
                                blend_pixel(&mut frame.data[idx..idx + 4], col[0], col[1], col[2], a);
                            }
                        }
                    }
                }
            }
            frame
        }
    }
}

#[inline]
fn lerp_rgba(a: [u8; 4], b: [u8; 4], t: f32) -> [u8; 4] {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    [
        (a[0] as f32 * inv + b[0] as f32 * t).round() as u8,
        (a[1] as f32 * inv + b[1] as f32 * t).round() as u8,
        (a[2] as f32 * inv + b[2] as f32 * t).round() as u8,
        (a[3] as f32 * inv + b[3] as f32 * t).round() as u8,
    ]
}

/// Renders either the active angle or a 2x2 angle preview grid for a Multicam Clip.
#[allow(clippy::too_many_arguments)]
fn render_multicam_frame(
    mc: &MulticamClipData,
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    clip: &Clip,
    timeline_time: f64,
    local_time: f64,
    out_w: u32,
    out_h: u32,
    opts: RenderOptions,
) -> Option<RgbaFrame> {
    if mc.angles.is_empty() {
        return None;
    }
    let active_idx = mc.angle_at(local_time);
    if !opts.multicam_grid_preview || mc.angles.len() == 1 {
        let angle = &mc.angles[active_idx];
        let asset = project.get_asset(angle.asset_id)?;
        let src_t = (clip.source_time_at(timeline_time, asset.duration) + angle.sync_offset_secs)
            .max(0.0);
        let frame = cache.get_visual_frame_with_proxy(asset, src_t, out_w, out_h, opts.use_proxy)?;
        return Some((*frame).clone());
    }

    // 2x2 Multicam Angle Grid preview
    let mut grid = RgbaFrame::new(out_w, out_h, [10, 12, 16, 255]);
    let cell_w = (out_w / 2).max(2);
    let cell_h = (out_h / 2).max(2);
    for (i, angle) in mc.angles.iter().take(4).enumerate() {
        let gx = (i % 2) as u32 * cell_w;
        let gy = (i / 2) as u32 * cell_h;
        if let Some(asset) = project.get_asset(angle.asset_id) {
            let src_t =
                (clip.source_time_at(timeline_time, asset.duration) + angle.sync_offset_secs)
                    .max(0.0);
            if let Some(src) =
                cache.get_visual_frame_with_proxy(asset, src_t, cell_w, cell_h, opts.use_proxy)
            {
                let small = downscale_rgba_frame(&src, cell_w, cell_h);
                for y in 0..cell_h {
                    let srow = y as usize * cell_w as usize * 4;
                    let drow = (gy + y) as usize * out_w as usize * 4 + gx as usize * 4;
                    let len = (cell_w as usize * 4).min(grid.data.len().saturating_sub(drow));
                    grid.data[drow..drow + len].copy_from_slice(&small.data[srow..srow + len]);
                }
            }
        }
        // Highlight active angle border in red/gold
        let border_col = if i == active_idx {
            [245, 70, 75, 255]
        } else {
            [60, 68, 86, 255]
        };
        let bw = if i == active_idx { 4u32 } else { 1u32 };
        for y in gy..(gy + cell_h).min(out_h) {
            for x in gx..(gx + cell_w).min(out_w) {
                if x < gx + bw || x + bw >= gx + cell_w || y < gy + bw || y + bw >= gy + cell_h {
                    grid.set_pixel(x, y, border_col);
                }
            }
        }
        // Small camera badge label
        let badge_props = TextProperties {
            text: format!("{} {}", i + 1, angle.label),
            font_size_rel: 0.045,
            color: [255, 255, 255, 240],
            outline_enabled: false,
            bg_enabled: true,
            bg_color: if i == active_idx {
                [210, 42, 48, 220]
            } else {
                [16, 20, 30, 180]
            },
            bg_padding_rel: 0.01,
            alignment: TextAlign::Left,
            ..TextProperties::default()
        };
        if let Some(badge) = rasterize_text(&badge_props, fonts, cell_w, cell_h) {
            for by in 0..badge.height {
                let dy = gy + 6 + by;
                if dy >= out_h {
                    break;
                }
                for bx in 0..badge.width {
                    let dx = gx + 6 + bx;
                    if dx >= out_w {
                        break;
                    }
                    let s = badge.get_pixel(bx, by);
                    if s[3] > 0 {
                        let idx = (dy as usize * out_w as usize + dx as usize) * 4;
                        blend_pixel(&mut grid.data[idx..idx + 4], s[0], s[1], s[2], s[3] as f32 / 255.0);
                    }
                }
            }
        }
    }
    Some(grid)
}

/// Configuration for the pure-Rust 2D SAD block-matching motion tracker.
#[derive(Debug, Clone, Copy)]
pub struct MotionTrackConfig {
    /// Initial normalized target position `[x, y]` in `0.0..=1.0` at clip start (or `start_time`).
    pub start_norm: [f32; 2],
    /// Half-width of the tracked patch in pixels (on the 320x180 tracking proxy).
    pub template_radius_px: usize,
    /// Half-width of the per-frame search window in pixels.
    pub search_radius_px: usize,
    /// Tracking sample rate (e.g., `15.0` fps).
    pub step_fps: f64,
}

impl Default for MotionTrackConfig {
    fn default() -> Self {
        Self {
            start_norm: [0.5, 0.5],
            template_radius_px: 10,
            search_radius_px: 20,
            step_fps: 15.0,
        }
    }
}

/// Tracks a 2D point across a video clip using SAD (Sum of Absolute Differences) block matching.
/// Returns a sequence of `(timeline_time, [norm_x, norm_y])` samples.
pub fn track_point_in_video(
    project: &Project,
    cache: &MediaCache,
    source_clip_id: ClipId,
    config: MotionTrackConfig,
) -> Vec<(f64, [f32; 2])> {
    let Some((_, clip)) = project.find_clip(source_clip_id) else {
        return Vec::new();
    };
    let asset_id = match &clip.content {
        ClipContent::Video { asset_id, .. } => *asset_id,
        _ => return Vec::new(),
    };
    let Some(asset) = project.get_asset(asset_id) else {
        return Vec::new();
    };

    let tw = 320u32;
    let th = 180u32;
    let step_fps = config.step_fps.clamp(4.0, 30.0);
    let total_steps = ((clip.duration * step_fps).ceil() as usize).clamp(2, 600);
    let r = config.template_radius_px.clamp(4, 24) as i32;
    let sr = config.search_radius_px.clamp(6, 48) as i32;
    let patch_side = (r * 2 + 1) as usize;

    let frame_to_luma = |f: &RgbaFrame| -> Vec<u8> {
        let small = downscale_rgba_frame(f, tw, th);
        small
            .data
            .chunks_exact(4)
            .map(|p| ((77 * p[0] as u32 + 150 * p[1] as u32 + 29 * p[2] as u32) >> 8) as u8)
            .collect()
    };

    let mut cur_x = (config.start_norm[0].clamp(0.02, 0.98) * tw as f32).round() as i32;
    let mut cur_y = (config.start_norm[1].clamp(0.02, 0.98) * th as f32).round() as i32;
    let mut template: Vec<f32> = Vec::new();
    let mut results = Vec::with_capacity(total_steps);

    for step in 0..total_steps {
        let local_t = (step as f64 / step_fps).min(clip.duration);
        let tl_t = clip.start_time + local_t;
        let src_t = clip.source_time_at(tl_t, asset.duration);
        let Some(frame) = cache.get_visual_frame_with_proxy(asset, src_t, tw, th, false) else {
            continue;
        };
        let luma = frame_to_luma(&frame);

        if template.is_empty() {
            template = vec![0.0; patch_side * patch_side];
            for dy in -r..=r {
                for dx in -r..=r {
                    let sx = (cur_x + dx).clamp(0, tw as i32 - 1) as usize;
                    let sy = (cur_y + dy).clamp(0, th as i32 - 1) as usize;
                    template[((dy + r) as usize) * patch_side + (dx + r) as usize] =
                        luma[sy * tw as usize + sx] as f32;
                }
            }
            results.push((tl_t, [cur_x as f32 / tw as f32, cur_y as f32 / th as f32]));
            continue;
        }

        // Coarse-to-fine 2px then 1px SAD search within search window
        let mut best_x = cur_x;
        let mut best_y = cur_y;
        let mut best_sad = f32::INFINITY;
        let eval_sad = |cx: i32, cy: i32| -> f32 {
            let mut sad = 0.0_f32;
            for dy in (-r..=r).step_by(2) {
                let sy = (cy + dy).clamp(0, th as i32 - 1) as usize;
                let row = sy * tw as usize;
                let trow = ((dy + r) as usize) * patch_side;
                for dx in (-r..=r).step_by(2) {
                    let sx = (cx + dx).clamp(0, tw as i32 - 1) as usize;
                    let diff = luma[row + sx] as f32 - template[trow + (dx + r) as usize];
                    sad += diff.abs();
                }
            }
            sad
        };

        let min_x = (cur_x - sr).max(r);
        let max_x = (cur_x + sr).min(tw as i32 - 1 - r);
        let min_y = (cur_y - sr).max(r);
        let max_y = (cur_y + sr).min(th as i32 - 1 - r);

        for cy in (min_y..=max_y).step_by(2) {
            for cx in (min_x..=max_x).step_by(2) {
                let s = eval_sad(cx, cy);
                if s < best_sad {
                    best_sad = s;
                    best_x = cx;
                    best_y = cy;
                }
            }
        }
        // 1px local refinement around coarse best
        let rx0 = (best_x - 2).max(r);
        let rx1 = (best_x + 2).min(tw as i32 - 1 - r);
        let ry0 = (best_y - 2).max(r);
        let ry1 = (best_y + 2).min(th as i32 - 1 - r);
        for cy in ry0..=ry1 {
            for cx in rx0..=rx1 {
                let s = eval_sad(cx, cy);
                if s < best_sad {
                    best_sad = s;
                    best_x = cx;
                    best_y = cy;
                }
            }
        }

        cur_x = best_x;
        cur_y = best_y;
        // Gentle exponential moving average template update to adapt to lighting without drifting
        for dy in -r..=r {
            for dx in -r..=r {
                let sx = (cur_x + dx).clamp(0, tw as i32 - 1) as usize;
                let sy = (cur_y + dy).clamp(0, th as i32 - 1) as usize;
                let tidx = ((dy + r) as usize) * patch_side + (dx + r) as usize;
                template[tidx] = template[tidx] * 0.85 + luma[sy * tw as usize + sx] as f32 * 0.15;
            }
        }
        results.push((tl_t, [cur_x as f32 / tw as f32, cur_y as f32 / th as f32]));
    }
    results
}

/// Bakes a tracked 2D trajectory `[(timeline_time, [norm_x, norm_y])]` into motion keyframes on `target_clip_id`.
pub fn apply_tracked_path_to_clip(
    project: &mut Project,
    target_clip_id: ClipId,
    samples: &[(f64, [f32; 2])],
    preserve_initial_offset: bool,
) -> usize {
    if samples.is_empty() {
        return 0;
    }
    let Some((_, clip)) = project.find_clip_mut(target_clip_id) else {
        return 0;
    };
    let base_t = clip.transform;
    let (off_x, off_y) = if preserve_initial_offset {
        (base_t.x - samples[0].1[0], base_t.y - samples[0].1[1])
    } else {
        (0.0, 0.0)
    };
    clip.keyframes.clear();
    for &(tl_t, pos) in samples {
        let local_t = tl_t - clip.start_time;
        if local_t >= -1e-3 && local_t <= clip.duration + 1e-3 {
            let mut tr = base_t;
            tr.x = (pos[0] + off_x).clamp(0.0, 1.0);
            tr.y = (pos[1] + off_y).clamp(0.0, 1.0);
            clip.upsert_keyframe(local_t.clamp(0.0, clip.duration), tr, Easing::Linear);
        }
    }
    clip.smooth_keyframes(1);
    clip.keyframes.len()
}

// ---------------------------------------------------------------------------
// Item 31: Pure-Rust Camera-Shake Video Stabilization Analyzer
// ---------------------------------------------------------------------------

/// Analyzes frame-to-frame camera shake on `clip_id` using a 3x3 grid of SAD motion blocks,
/// smooths the cumulative camera trajectory with a Gaussian filter, and computes automatic
/// border-hiding zoom crop factors.
pub fn analyze_video_stabilization(
    project: &Project,
    cache: &MediaCache,
    clip_id: ClipId,
    smoothness: f32,
    max_zoom: f32,
    step_fps: f64,
) -> VideoStabilization {
    let smoothness = smoothness.clamp(0.05, 1.0);
    let max_zoom = max_zoom.clamp(1.0, 1.5);
    let Some((_, clip)) = project.find_clip(clip_id) else {
        return VideoStabilization::default();
    };
    let asset_id = match &clip.content {
        ClipContent::Video { asset_id, .. } => *asset_id,
        _ => return VideoStabilization::default(),
    };
    let Some(asset) = project.get_asset(asset_id) else {
        return VideoStabilization::default();
    };

    let tw = 240u32;
    let th = 136u32;
    let fps = step_fps.clamp(4.0, 24.0);
    let n_steps = ((clip.duration * fps).ceil() as usize).clamp(2, 480);

    let frame_luma = |f: &RgbaFrame| -> Vec<u8> {
        let small = downscale_rgba_frame(f, tw, th);
        small
            .data
            .chunks_exact(4)
            .map(|p| ((77 * p[0] as u32 + 150 * p[1] as u32 + 29 * p[2] as u32) >> 8) as u8)
            .collect()
    };

    let mut times = Vec::with_capacity(n_steps);
    let mut raw_x = vec![0.0_f32; n_steps];
    let mut raw_y = vec![0.0_f32; n_steps];
    let mut raw_rot = vec![0.0_f32; n_steps];

    let mut prev_luma: Option<Vec<u8>> = None;
    let anchors = [
        (tw as i32 / 4, th as i32 / 4),
        (tw as i32 / 2, th as i32 / 4),
        (3 * tw as i32 / 4, th as i32 / 4),
        (tw as i32 / 4, th as i32 / 2),
        (tw as i32 / 2, th as i32 / 2),
        (3 * tw as i32 / 4, th as i32 / 2),
        (tw as i32 / 4, 3 * th as i32 / 4),
        (tw as i32 / 2, 3 * th as i32 / 4),
        (3 * tw as i32 / 4, 3 * th as i32 / 4),
    ];
    let patch_r = 8i32;
    let search_r = 12i32;

    for step in 0..n_steps {
        let local_t = (step as f64 / fps).min(clip.duration);
        times.push(local_t);
        let src_t = clip.source_time_at(clip.start_time + local_t, asset.duration);
        let Some(frame) = cache.get_visual_frame_with_proxy(asset, src_t, tw, th, false) else {
            if step > 0 {
                raw_x[step] = raw_x[step - 1];
                raw_y[step] = raw_y[step - 1];
                raw_rot[step] = raw_rot[step - 1];
            }
            continue;
        };
        let cur = frame_luma(&frame);
        if let Some(prev) = &prev_luma {
            let mut dxs = Vec::with_capacity(anchors.len());
            let mut dys = Vec::with_capacity(anchors.len());
            let mut rots = Vec::with_capacity(anchors.len());
            let cx0 = tw as f32 * 0.5;
            let cy0 = th as f32 * 0.5;

            for &(ax, ay) in &anchors {
                let mut best_dx = 0i32;
                let mut best_dy = 0i32;
                let mut best_sad = u32::MAX;
                for dy in (-search_r..=search_r).step_by(2) {
                    for dx in (-search_r..=search_r).step_by(2) {
                        let mut sad = 0u32;
                        for py in (-patch_r..=patch_r).step_by(2) {
                            let y0 = (ay + py).clamp(0, th as i32 - 1) as usize;
                            let y1 = (ay + py + dy).clamp(0, th as i32 - 1) as usize;
                            let r0 = y0 * tw as usize;
                            let r1 = y1 * tw as usize;
                            for px in (-patch_r..=patch_r).step_by(2) {
                                let x0 = (ax + px).clamp(0, tw as i32 - 1) as usize;
                                let x1 = (ax + px + dx).clamp(0, tw as i32 - 1) as usize;
                                sad += prev[r0 + x0].abs_diff(cur[r1 + x1]) as u32;
                            }
                        }
                        if sad < best_sad {
                            best_sad = sad;
                            best_dx = dx;
                            best_dy = dy;
                        }
                    }
                }
                let ndx = best_dx as f32 / tw as f32;
                let ndy = best_dy as f32 / th as f32;
                dxs.push(ndx);
                dys.push(ndy);
                // Estimate local angular motion around frame center
                let rx = ax as f32 - cx0;
                let ry = ay as f32 - cy0;
                let r2 = rx * rx + ry * ry;
                if r2 > 100.0 {
                    let dtheta = ((rx * best_dy as f32 - ry * best_dx as f32) / r2).to_degrees();
                    rots.push(dtheta.clamp(-3.0, 3.0));
                }
            }
            dxs.sort_by(|a, b| a.total_cmp(b));
            dys.sort_by(|a, b| a.total_cmp(b));
            rots.sort_by(|a, b| a.total_cmp(b));
            let med_dx = dxs[dxs.len() / 2];
            let med_dy = dys[dys.len() / 2];
            let med_rot = if rots.is_empty() {
                0.0
            } else {
                rots[rots.len() / 2]
            };
            raw_x[step] = raw_x[step - 1] + med_dx;
            raw_y[step] = raw_y[step - 1] + med_dy;
            raw_rot[step] = raw_rot[step - 1] + med_rot;
        }
        prev_luma = Some(cur);
    }

    // Gaussian trajectory smoothing
    let radius = ((smoothness * 14.0).round() as usize).clamp(1, 20);
    let sigma = (radius as f32 * 0.5).max(0.8);
    let smooth_series = |src: &[f32]| -> Vec<f32> {
        let mut out = vec![0.0_f32; src.len()];
        for i in 0..src.len() {
            let mut sum = 0.0_f32;
            let mut wsum = 0.0_f32;
            let lo = i.saturating_sub(radius);
            let hi = (i + radius).min(src.len() - 1);
            for (j, &val) in src.iter().enumerate().take(hi + 1).skip(lo) {
                let d = (j as f32 - i as f32) / sigma;
                let w = (-0.5 * d * d).exp();
                sum += val * w;
                wsum += w;
            }
            out[i] = if wsum > 1e-6 { sum / wsum } else { src[i] };
        }
        out
    };

    let sx = smooth_series(&raw_x);
    let sy = smooth_series(&raw_y);
    let sr = smooth_series(&raw_rot);

    // Compute maximum compensation to determine uniform border-hiding auto-zoom
    let mut max_shift = 0.0_f32;
    let mut max_rot = 0.0_f32;
    let mut comp = Vec::with_capacity(n_steps);
    for i in 0..n_steps {
        let cdx = (sx[i] - raw_x[i]).clamp(-0.18, 0.18);
        let cdy = (sy[i] - raw_y[i]).clamp(-0.18, 0.18);
        let crot = (sr[i] - raw_rot[i]).clamp(-8.0, 8.0);
        max_shift = max_shift.max(cdx.abs()).max(cdy.abs());
        max_rot = max_rot.max(crot.abs());
        comp.push((times[i], cdx, cdy, crot));
    }
    let rot_margin = max_rot.to_radians().sin().abs() * 0.5;
    let needed_scale = (1.0 + 2.0 * (max_shift + rot_margin)).clamp(1.0, max_zoom);

    let samples = comp
        .into_iter()
        .map(|(time_offset, dx, dy, rotation_deg)| StabilizationSample {
            time_offset,
            dx,
            dy,
            rotation_deg,
            scale: needed_scale,
        })
        .collect();

    VideoStabilization {
        enabled: true,
        smoothness,
        max_zoom,
        samples,
    }
}

// ---------------------------------------------------------------------------
// Item 39: Smart Auto-Reframe Analyzer (16:9 -> 9:16 / 1:1 / 4:5)
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct ReframeConfig {
    pub target_aspect: ReframeTargetAspect,
    pub step_fps: f64,
    pub smoothing_window: usize,
}

impl Default for ReframeConfig {
    fn default() -> Self {
        Self {
            target_aspect: ReframeTargetAspect::Portrait9x16,
            step_fps: 6.0,
            smoothing_window: 5,
        }
    }
}

/// Analyzes per-frame visual saliency (edge + inter-frame motion energy) to locate the active
/// subject centroid `[cx, cy]` in normalized `[0..1]` source space across `clip_id`.
pub fn analyze_reframe_path(
    project: &Project,
    cache: &MediaCache,
    clip_id: ClipId,
    config: ReframeConfig,
) -> Vec<(f64, [f32; 2])> {
    let Some((_, clip)) = project.find_clip(clip_id) else {
        return Vec::new();
    };
    let asset_id = match &clip.content {
        ClipContent::Video { asset_id, .. } | ClipContent::Image { asset_id } => *asset_id,
        _ => return Vec::new(),
    };
    let Some(asset) = project.get_asset(asset_id) else {
        return Vec::new();
    };

    let tw = 160u32;
    let th = 90u32;
    let fps = config.step_fps.clamp(2.0, 20.0);
    let n_steps = ((clip.duration * fps).ceil() as usize).clamp(2, 360);
    let mut prev_luma: Option<Vec<u8>> = None;
    let mut raw_samples = Vec::with_capacity(n_steps);

    for step in 0..n_steps {
        let local_t = (step as f64 / fps).min(clip.duration);
        let src_t = clip.source_time_at(clip.start_time + local_t, asset.duration);
        let Some(frame) = cache.get_visual_frame_with_proxy(asset, src_t, tw, th, false) else {
            raw_samples.push((local_t, [0.5, 0.5]));
            continue;
        };
        let small = downscale_rgba_frame(&frame, tw, th);
        let luma: Vec<u8> = small
            .data
            .chunks_exact(4)
            .map(|p| ((77 * p[0] as u32 + 150 * p[1] as u32 + 29 * p[2] as u32) >> 8) as u8)
            .collect();

        let mut wx = 0.0_f64;
        let mut wy = 0.0_f64;
        let mut wsum = 0.0_f64;
        let w = tw as usize;
        let h = th as usize;
        for y in 1..(h - 1) {
            let row = y * w;
            for x in 1..(w - 1) {
                let gx = (luma[row + x + 1] as i32 - luma[row + x - 1] as i32).abs() as f64;
                let gy = (luma[row + w + x] as i32 - luma[row - w + x] as i32).abs() as f64;
                let edge = gx + gy;
                let motion = prev_luma
                    .as_ref()
                    .map(|p| luma[row + x].abs_diff(p[row + x]) as f64 * 2.5)
                    .unwrap_or(0.0);
                // Gentle center prior prevents sudden jumps on uniform backgrounds
                let nx = (x as f64 + 0.5) / w as f64;
                let ny = (y as f64 + 0.5) / h as f64;
                let center_prior = 1.0 - 0.35 * ((nx - 0.5).abs() + (ny - 0.5).abs());
                let weight = (edge + motion) * center_prior;
                if weight > 8.0 {
                    wx += nx * weight;
                    wy += ny * weight;
                    wsum += weight;
                }
            }
        }
        let cx = if wsum > 1.0 {
            (wx / wsum).clamp(0.15, 0.85) as f32
        } else {
            0.5
        };
        let cy = if wsum > 1.0 {
            (wy / wsum).clamp(0.20, 0.80) as f32
        } else {
            0.5
        };
        raw_samples.push((local_t, [cx, cy]));
        prev_luma = Some(luma);
    }

    // Moving-average smoothing to keep camera pans silky-smooth
    let half = config.smoothing_window.clamp(1, 15);
    let mut smoothed = Vec::with_capacity(raw_samples.len());
    for i in 0..raw_samples.len() {
        let lo = i.saturating_sub(half);
        let hi = (i + half).min(raw_samples.len() - 1);
        let count = (hi - lo + 1) as f32;
        let mut sx = 0.0_f32;
        let mut sy = 0.0_f32;
        for &(_, p) in &raw_samples[lo..=hi] {
            sx += p[0];
            sy += p[1];
        }
        smoothed.push((raw_samples[i].0, [sx / count, sy / count]));
    }
    smoothed
}

/// Applies analyzed Auto-Reframe centroids onto `clip_id` as cover-scaled pan keyframes for `target_aspect`.
pub fn apply_auto_reframe_to_clip(
    project: &mut Project,
    cache: &MediaCache,
    clip_id: ClipId,
    config: ReframeConfig,
) -> usize {
    let samples = analyze_reframe_path(project, cache, clip_id, config);
    if samples.is_empty() {
        return 0;
    }
    let (target_w, target_h) = config.target_aspect.dimensions();
    let target_ar = target_w as f32 / target_h as f32;

    let asset_ar = project
        .find_clip(clip_id)
        .and_then(|(_, c)| match &c.content {
            ClipContent::Video { asset_id, .. } | ClipContent::Image { asset_id } => {
                project.get_asset(*asset_id)
            }
            _ => None,
        })
        .map(|a| a.width.max(1) as f32 / a.height.max(1) as f32)
        .unwrap_or(16.0 / 9.0);

    // Cover-fill scale so the source fills the target aspect ratio without black bars
    let cover_scale = if asset_ar > target_ar {
        asset_ar / target_ar
    } else {
        target_ar / asset_ar
    };
    let max_pan_x = ((cover_scale - 1.0) * 0.5).max(0.0);
    let max_pan_y = ((cover_scale - 1.0) * 0.5).max(0.0);

    let Some((_, clip)) = project.find_clip_mut(clip_id) else {
        return 0;
    };
    clip.keyframes.clear();
    let base = clip.transform;
    for (local_t, [cx, cy]) in samples {
        let mut tr = base;
        tr.scale_x = cover_scale;
        tr.scale_y = cover_scale;
        // Shift source opposite to subject offset so subject lands at canvas center (0.5, 0.5)
        if asset_ar >= target_ar {
            let desired_x = 0.5 + (0.5 - cx) * cover_scale;
            tr.x = desired_x.clamp(0.5 - max_pan_x, 0.5 + max_pan_x);
            tr.y = 0.5;
        } else {
            let desired_y = 0.5 + (0.5 - cy) * cover_scale;
            tr.x = 0.5;
            tr.y = desired_y.clamp(0.5 - max_pan_y, 0.5 + max_pan_y);
        }
        clip.upsert_keyframe(local_t, tr, Easing::EaseInOut);
    }
    if let Some(first) = clip.keyframes.first() {
        clip.transform = first.transform;
    }
    clip.keyframes.len()
}

/// Switches `project` resolution to `target_aspect` and auto-reframes all video/image clips on the timeline.
pub fn auto_reframe_project_to_aspect(
    project: &mut Project,
    cache: &MediaCache,
    target_aspect: ReframeTargetAspect,
) -> usize {
    let (tw, th) = target_aspect.dimensions();
    project.width = tw;
    project.height = th;
    let clip_ids: Vec<ClipId> = project
        .tracks
        .iter()
        .flat_map(|t| t.clips.iter())
        .filter(|c| matches!(c.content, ClipContent::Video { .. } | ClipContent::Image { .. }))
        .map(|c| c.id)
        .collect();
    let cfg = ReframeConfig {
        target_aspect,
        ..ReframeConfig::default()
    };
    let mut reframed = 0usize;
    for cid in clip_ids {
        if apply_auto_reframe_to_clip(project, cache, cid, cfg) > 0 {
            reframed += 1;
        }
    }
    reframed
}
