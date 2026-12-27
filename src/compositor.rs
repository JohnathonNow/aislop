use crate::media::{MediaCache, RgbaFrame};
use crate::model::{
    ClipContent, DrawingProperties, DrawingStroke, DrawingTool, Project, TextAlign, TextProperties,
    TrackKind, Transform,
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
/// Because all transforms, text sizes, and drawing coordinates are normalized, this scales cleanly
/// to any export resolution (360p, 720p, 1080p, 4K, Vertical 9:16, Square, or Custom).
pub fn render_frame(
    project: &Project,
    cache: &MediaCache,
    fonts: &FontRegistry,
    timeline_time: f64,
    out_w: u32,
    out_h: u32,
) -> RgbaFrame {
    let out_w = out_w.max(2);
    let out_h = out_h.max(2);
    let mut canvas = RgbaFrame::new(out_w, out_h, project.background_color);

    // Composite Video tracks from lowest index (background) to highest index (foreground).
    for track in &project.tracks {
        if track.kind != TrackKind::Video || track.hidden {
            continue;
        }
        for clip in &track.clips {
            if !clip.is_active_at(timeline_time) {
                continue;
            }
            let local_time = (timeline_time - clip.start_time).max(0.0);
            let transform = clip.evaluate_transform(timeline_time);
            if transform.opacity <= 0.001 {
                continue;
            }

            match &clip.content {
                ClipContent::Video { asset_id, .. } | ClipContent::Image { asset_id } => {
                    if let Some(asset) = project.get_asset(*asset_id) {
                        let source_time = clip.source_in + local_time;
                        if let Some(src) = cache.get_visual_frame(asset, source_time, out_w, out_h) {
                            composite_transformed_frame(&mut canvas, &src, &transform);
                        }
                    }
                }
                ClipContent::Text(props) => {
                    if let Some(text_frame) = rasterize_text(props, fonts, out_w, out_h) {
                        composite_text_or_overlay(&mut canvas, &text_frame, &transform);
                    }
                }
                ClipContent::Drawing(props) => {
                    rasterize_drawing(
                        &mut canvas,
                        props,
                        local_time,
                        clip.duration,
                        transform.opacity,
                    );
                }
                ClipContent::Audio { .. } => {}
            }
        }
    }

    canvas
}

/// Composites `src` onto `dst` using aspect-preserving fit-to-canvas base size + Transform (x, y, scale, rotation, opacity).
fn composite_transformed_frame(dst: &mut RgbaFrame, src: &RgbaFrame, tr: &Transform) {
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
    blit_transformed(dst, src, cx, cy, draw_w, draw_h, tr.rotation_deg, tr.opacity);
}

/// Composites a pre-sized text buffer (whose pixel size is already proportional to canvas) at `tr`.
fn composite_text_or_overlay(dst: &mut RgbaFrame, src: &RgbaFrame, tr: &Transform) {
    if src.width == 0 || src.height == 0 {
        return;
    }
    let cx = tr.x * dst.width as f32;
    let cy = tr.y * dst.height as f32;
    let draw_w = src.width as f32 * tr.scale_x.abs();
    let draw_h = src.height as f32 * tr.scale_y.abs();
    blit_transformed(dst, src, cx, cy, draw_w, draw_h, tr.rotation_deg, tr.opacity);
}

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

    for py in y0..y1 {
        let dy = (py as f32 + 0.5) - cy;
        let row_offset = (py as usize) * (dst.width as usize);
        for px in x0..x1 {
            let dx = (px as f32 + 0.5) - cx;
            // Inverse rotate into local sprite space
            let lx = dx * cos_r + dy * sin_r;
            let ly = -dx * sin_r + dy * cos_r;

            let sx = (lx + half_w) * inv_w - 0.5;
            let sy = (ly + half_h) * inv_h - 0.5;
            if sx < -0.5 || sy < -0.5 || sx >= src.width as f32 - 0.5 || sy >= src.height as f32 - 0.5
            {
                continue;
            }

            let sample = sample_bilinear(src, sx, sy, sw_i, sh_i);
            let sa = (sample[3] as f32 / 255.0) * opacity;
            if sa <= 0.001 {
                continue;
            }
            let idx = (row_offset + px as usize) * 4;
            blend_pixel(&mut dst.data[idx..idx + 4], sample[0], sample[1], sample[2], sa);
        }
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

    [
        (p00[0] as f32 * w00 + p10[0] as f32 * w10 + p01[0] as f32 * w01 + p11[0] as f32 * w11)
            as u8,
        (p00[1] as f32 * w00 + p10[1] as f32 * w10 + p01[1] as f32 * w01 + p11[1] as f32 * w11)
            as u8,
        (p00[2] as f32 * w00 + p10[2] as f32 * w10 + p01[2] as f32 * w01 + p11[2] as f32 * w11)
            as u8,
        (p00[3] as f32 * w00 + p10[3] as f32 * w10 + p01[3] as f32 * w01 + p11[3] as f32 * w11)
            as u8,
    ]
}

#[inline]
fn blend_pixel(dst: &mut [u8], sr: u8, sg: u8, sb: u8, sa: f32) {
    let inv = 1.0 - sa;
    dst[0] = (sr as f32 * sa + dst[0] as f32 * inv).clamp(0.0, 255.0) as u8;
    dst[1] = (sg as f32 * sa + dst[1] as f32 * inv).clamp(0.0, 255.0) as u8;
    dst[2] = (sb as f32 * sa + dst[2] as f32 * inv).clamp(0.0, 255.0) as u8;
    let da = dst[3] as f32 / 255.0;
    let out_a = sa + da * inv;
    dst[3] = (out_a * 255.0).clamp(0.0, 255.0) as u8;
}

/// Rasterizes multiline text with optional outline & background box using `ab_glyph`.
pub fn rasterize_text(
    props: &TextProperties,
    fonts: &FontRegistry,
    canvas_w: u32,
    canvas_h: u32,
) -> Option<RgbaFrame> {
    if props.text.trim().is_empty() {
        return None;
    }
    let font = fonts.get(&props.font_name)?;
    let font_px = (props.font_size_rel * canvas_h as f32).clamp(8.0, canvas_h as f32 * 0.8);
    let scale = PxScale::from(font_px);
    let scaled = font.as_scaled(scale);

    let line_height = (scaled.ascent() - scaled.descent() + scaled.line_gap()).max(font_px);
    let lines: Vec<&str> = props.text.lines().collect();
    if lines.is_empty() {
        return None;
    }

    // Measure each line width
    let mut line_widths = Vec::with_capacity(lines.len());
    let mut max_line_w = 1.0_f32;
    for line in &lines {
        let mut x = 0.0_f32;
        let mut prev = None;
        for ch in line.chars() {
            let gid = font.glyph_id(ch);
            if let Some(p) = prev {
                x += scaled.kern(p, gid);
            }
            x += scaled.h_advance(gid);
            prev = Some(gid);
        }
        max_line_w = max_line_w.max(x);
        line_widths.push(x);
    }

    let outline_px = if props.outline_enabled {
        (props.outline_width_rel * canvas_h as f32).clamp(1.0, 14.0).round() as i32
    } else {
        0
    };
    let pad = if props.bg_enabled {
        (props.bg_padding_rel * canvas_h as f32).max(4.0)
    } else {
        (outline_px as f32) + 4.0
    };

    let total_w = (max_line_w + pad * 2.0)
        .ceil()
        .clamp(4.0, (canvas_w as f32 * 2.0).max(64.0)) as u32;
    let total_h = (line_height * lines.len() as f32 + pad * 2.0)
        .ceil()
        .clamp(4.0, (canvas_h as f32 * 2.0).max(64.0)) as u32;

    let bg = if props.bg_enabled {
        props.bg_color
    } else {
        [0, 0, 0, 0]
    };
    let mut frame = RgbaFrame::new(total_w, total_h, bg);

    // Build alpha coverage mask first so outline & fill composite crisply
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
                cursor_x += scaled.kern(p, gid);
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

    Some(frame)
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
    let progress = if clip_duration > 1e-4 {
        (local_time / clip_duration).clamp(0.0, 1.0)
    } else {
        1.0
    };

    let n_strokes = props.strokes.len();
    for (idx, stroke) in props.strokes.iter().enumerate() {
        if stroke.points.is_empty() {
            continue;
        }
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

fn draw_stroke(
    canvas: &mut RgbaFrame,
    stroke: &DrawingStroke,
    w: f32,
    h: f32,
    layer_opacity: f32,
    reveal: f32,
) {
    let mut color = stroke.color;
    let base_alpha = (color[3] as f32 / 255.0) * layer_opacity.clamp(0.0, 1.0);
    let alpha = match stroke.tool {
        DrawingTool::Highlighter => (base_alpha * 0.42).min(0.65),
        _ => base_alpha,
    };
    if alpha <= 0.002 {
        return;
    }
    color[3] = (alpha * 255.0) as u8;

    let radius = (stroke.width_rel * h * 0.5).max(1.0);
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
        DrawingTool::Line => {
            if stroke.points.len() >= 2 {
                let (x0, y0) = to_px(stroke.points[0]);
                let (x1, y1) = to_px(*stroke.points.last().unwrap());
                let rx1 = x0 + (x1 - x0) * reveal;
                let ry1 = y0 + (y1 - y0) * reveal;
                draw_capsule(canvas, x0, y0, rx1, ry1, radius, color);
            }
        }
        DrawingTool::Arrow => {
            if stroke.points.len() >= 2 {
                let (x0, y0) = to_px(stroke.points[0]);
                let (x1, y1) = to_px(*stroke.points.last().unwrap());
                let rx1 = x0 + (x1 - x0) * reveal;
                let ry1 = y0 + (y1 - y0) * reveal;
                draw_capsule(canvas, x0, y0, rx1, ry1, radius, color);

                let dx = rx1 - x0;
                let dy = ry1 - y0;
                let len = (dx * dx + dy * dy).sqrt();
                if len > 2.0 {
                    let head_len = (radius * 5.0).clamp(12.0, len * 0.45);
                    let angle = dy.atan2(dx);
                    let a1 = angle + 2.55;
                    let a2 = angle - 2.55;
                    draw_capsule(
                        canvas,
                        rx1,
                        ry1,
                        rx1 + head_len * a1.cos(),
                        ry1 + head_len * a1.sin(),
                        radius,
                        color,
                    );
                    draw_capsule(
                        canvas,
                        rx1,
                        ry1,
                        rx1 + head_len * a2.cos(),
                        ry1 + head_len * a2.sin(),
                        radius,
                        color,
                    );
                }
            }
        }
        DrawingTool::Rect => {
            if stroke.points.len() >= 2 {
                let (ax, ay) = to_px(stroke.points[0]);
                let (bx, by) = to_px(*stroke.points.last().unwrap());
                let (x0, x1) = (ax.min(bx), ax.max(bx));
                let (y0, y1) = (ay.min(by), ay.max(by));
                draw_capsule(canvas, x0, y0, x1, y0, radius, color);
                draw_capsule(canvas, x1, y0, x1, y1, radius, color);
                draw_capsule(canvas, x1, y1, x0, y1, radius, color);
                draw_capsule(canvas, x0, y1, x0, y0, radius, color);
            }
        }
        DrawingTool::FilledRect => {
            if stroke.points.len() >= 2 {
                let (ax, ay) = to_px(stroke.points[0]);
                let (bx, by) = to_px(*stroke.points.last().unwrap());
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
        }
        DrawingTool::Ellipse | DrawingTool::FilledEllipse => {
            if stroke.points.len() >= 2 {
                let (ax, ay) = to_px(stroke.points[0]);
                let (bx, by) = to_px(*stroke.points.last().unwrap());
                let cx = (ax + bx) * 0.5;
                let cy = (ay + by) * 0.5;
                let rx = ((bx - ax).abs() * 0.5).max(1.0);
                let ry = ((by - ay).abs() * 0.5).max(1.0);
                let filled = stroke.tool == DrawingTool::FilledEllipse;
                draw_ellipse(canvas, cx, cy, rx, ry, radius * 2.0, filled, color);
            }
        }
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
