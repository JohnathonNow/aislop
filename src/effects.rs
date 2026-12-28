use crate::media::RgbaFrame;
use crate::model::{MirrorMode, VideoEffect, VideoEffectParams};

/// Applies an ordered stack of enabled `VideoEffect`s to `frame` in-place.
/// `local_time` is the clip-local playback timestamp in seconds (used by animated effects
/// such as Film Grain, VHS Glitch, and Wave Ripple).
pub fn apply_video_effects(frame: &mut RgbaFrame, effects: &[VideoEffect], local_time: f64) {
    if frame.width == 0 || frame.height == 0 || effects.is_empty() {
        return;
    }
    for effect in effects {
        if effect.is_active() {
            apply_single_effect(frame, effect, local_time);
        }
    }
}

/// Applies a single `VideoEffect` to `frame` in-place, honoring `effect.enabled`, `effect.mix`,
/// and any animated `effect.mix_keyframes`.
pub fn apply_single_effect(frame: &mut RgbaFrame, effect: &VideoEffect, local_time: f64) {
    if !effect.enabled || frame.width == 0 || frame.height == 0 {
        return;
    }
    let mix = effect.evaluate_mix(local_time);
    if mix <= 1e-4 {
        return;
    }
    match &effect.params {
        VideoEffectParams::BrightnessContrast {
            brightness,
            contrast,
        } => apply_brightness_contrast(frame, *brightness, *contrast, mix),
        VideoEffectParams::ExposureGamma { exposure, gamma } => {
            apply_exposure_gamma(frame, *exposure, *gamma, mix)
        }
        VideoEffectParams::HueSaturation {
            hue_deg,
            saturation,
            lightness,
        } => apply_hue_saturation(frame, *hue_deg, *saturation, *lightness, mix),
        VideoEffectParams::ColorBalance {
            temperature,
            tint,
            vibrance,
        } => apply_color_balance(frame, *temperature, *tint, *vibrance, mix),
        VideoEffectParams::RgbChannels { red, green, blue } => {
            apply_rgb_channels(frame, *red, *green, *blue, mix)
        }
        VideoEffectParams::ColorWheels {
            lift,
            gamma,
            gain,
            master_lift,
            master_gamma,
            master_gain,
            saturation,
        } => apply_color_wheels(
            frame,
            *lift,
            *gamma,
            *gain,
            *master_lift,
            *master_gamma,
            *master_gain,
            *saturation,
            mix,
        ),
        VideoEffectParams::RgbCurves {
            luma,
            red,
            green,
            blue,
        } => apply_rgb_curves(frame, *luma, *red, *green, *blue, mix),
        VideoEffectParams::Lut3D { size, table, .. } => {
            apply_lut_3d(frame, *size, table, mix)
        }
        VideoEffectParams::Grayscale => apply_grayscale(frame, mix),
        VideoEffectParams::Sepia => apply_sepia(frame, mix),
        VideoEffectParams::Invert => apply_invert(frame, mix),
        VideoEffectParams::ColorTint { color } => apply_color_tint(frame, *color, mix),
        VideoEffectParams::Duotone {
            shadow_color,
            highlight_color,
        } => apply_duotone(frame, *shadow_color, *highlight_color, mix),
        VideoEffectParams::GaussianBlur { radius } => apply_gaussian_blur(frame, *radius, mix),
        VideoEffectParams::Sharpen { amount, radius } => {
            apply_sharpen(frame, *amount, *radius, mix)
        }
        VideoEffectParams::BloomGlow {
            threshold,
            intensity,
            radius,
        } => apply_bloom_glow(frame, *threshold, *intensity, *radius, mix),
        VideoEffectParams::Vignette {
            intensity,
            radius,
            softness,
        } => apply_vignette(frame, *intensity, *radius, *softness, mix),
        VideoEffectParams::Pixelate { block_size } => apply_pixelate(frame, *block_size, mix),
        VideoEffectParams::Posterize { levels } => apply_posterize(frame, *levels, mix),
        VideoEffectParams::Solarize { threshold } => apply_solarize(frame, *threshold, mix),
        VideoEffectParams::EdgeDetect { strength, overlay } => {
            apply_edge_detect(frame, *strength, *overlay, mix)
        }
        VideoEffectParams::Emboss { strength } => apply_emboss(frame, *strength, mix),
        VideoEffectParams::FilmGrain {
            amount,
            monochrome,
            animated,
        } => apply_film_grain(frame, *amount, *monochrome, *animated, local_time, mix),
        VideoEffectParams::CrtScanlines {
            intensity,
            density,
            curvature,
        } => apply_crt_scanlines(frame, *intensity, *density, *curvature, mix),
        VideoEffectParams::ChromaticAberration { offset, angle_deg } => {
            apply_chromatic_aberration(frame, *offset, *angle_deg, mix)
        }
        VideoEffectParams::VhsGlitch {
            intensity,
            speed,
            color_bleed,
        } => apply_vhs_glitch(frame, *intensity, *speed, *color_bleed, local_time, mix),
        VideoEffectParams::Flip {
            horizontal,
            vertical,
        } => apply_flip(frame, *horizontal, *vertical, mix),
        VideoEffectParams::Mirror { mode } => apply_mirror(frame, *mode, mix),
        VideoEffectParams::WaveRipple {
            amplitude,
            frequency,
            speed,
        } => apply_wave_ripple(frame, *amplitude, *frequency, *speed, local_time, mix),
        VideoEffectParams::Swirl { strength, radius } => {
            apply_swirl(frame, *strength, *radius, mix)
        }
        VideoEffectParams::Fisheye { strength } => apply_fisheye(frame, *strength, mix),
    }
}

#[inline]
fn to_u8(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

#[inline]
fn mix_rgb(orig: &mut [u8], nr: f32, ng: f32, nb: f32, mix: f32) {
    let nr = nr.clamp(0.0, 1.0);
    let ng = ng.clamp(0.0, 1.0);
    let nb = nb.clamp(0.0, 1.0);
    if mix >= 0.999 {
        orig[0] = (nr * 255.0).round() as u8;
        orig[1] = (ng * 255.0).round() as u8;
        orig[2] = (nb * 255.0).round() as u8;
    } else {
        let inv = 1.0 - mix;
        let r = (orig[0] as f32 / 255.0) * inv + nr * mix;
        let g = (orig[1] as f32 / 255.0) * inv + ng * mix;
        let b = (orig[2] as f32 / 255.0) * inv + nb * mix;
        orig[0] = to_u8(r);
        orig[1] = to_u8(g);
        orig[2] = to_u8(b);
    }
}

#[inline]
fn blend_buffers(dst: &mut [u8], effected: &[u8], mix: f32) {
    if mix >= 0.999 {
        dst.copy_from_slice(effected);
        return;
    }
    let inv = 1.0 - mix;
    for (d, e) in dst.iter_mut().zip(effected.iter()) {
        *d = ((*d as f32) * inv + (*e as f32) * mix)
            .round()
            .clamp(0.0, 255.0) as u8;
    }
}

#[inline]
fn luma(r: f32, g: f32, b: f32) -> f32 {
    0.2126 * r + 0.7152 * g + 0.0722 * b
}

#[inline]
fn hash_u32(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

#[inline]
fn rgb_to_hsl(r: f32, g: f32, b: f32) -> (f32, f32, f32) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) * 0.5;
    let d = max - min;
    if d <= 1e-6 {
        return (0.0, 0.0, l);
    }
    let s = if l > 0.5 {
        d / (2.0 - max - min).max(1e-6)
    } else {
        d / (max + min).max(1e-6)
    };
    let mut h = if (max - r).abs() <= 1e-6 {
        ((g - b) / d) + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() <= 1e-6 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h /= 6.0;
    (h, s, l)
}

#[inline]
fn hue_to_rgb(p: f32, q: f32, mut t: f32) -> f32 {
    if t < 0.0 {
        t += 1.0;
    }
    if t > 1.0 {
        t -= 1.0;
    }
    if t < 1.0 / 6.0 {
        return p + (q - p) * 6.0 * t;
    }
    if t < 0.5 {
        return q;
    }
    if t < 2.0 / 3.0 {
        return p + (q - p) * (2.0 / 3.0 - t) * 6.0;
    }
    p
}

#[inline]
fn hsl_to_rgb(h: f32, s: f32, l: f32) -> (f32, f32, f32) {
    if s <= 1e-6 {
        return (l, l, l);
    }
    let q = if l < 0.5 {
        l * (1.0 + s)
    } else {
        l + s - l * s
    };
    let p = 2.0 * l - q;
    let r = hue_to_rgb(p, q, h + 1.0 / 3.0);
    let g = hue_to_rgb(p, q, h);
    let b = hue_to_rgb(p, q, h - 1.0 / 3.0);
    (r, g, b)
}

/// Premultiplied-alpha bilinear sampler on an RGBA8 buffer.
#[inline]
fn sample_bilinear_rgba(data: &[u8], w: usize, h: usize, x: f32, y: f32) -> [u8; 4] {
    let wi = w as i32;
    let hi = h as i32;
    let x0 = x.floor() as i32;
    let y0 = y.floor() as i32;
    let fx = x - x0 as f32;
    let fy = y - y0 as f32;

    let cx0 = x0.clamp(0, wi - 1) as usize;
    let cx1 = (x0 + 1).clamp(0, wi - 1) as usize;
    let cy0 = y0.clamp(0, hi - 1) as usize;
    let cy1 = (y0 + 1).clamp(0, hi - 1) as usize;

    let i00 = (cy0 * w + cx0) * 4;
    let i10 = (cy0 * w + cx1) * 4;
    let i01 = (cy1 * w + cx0) * 4;
    let i11 = (cy1 * w + cx1) * 4;

    let w00 = (1.0 - fx) * (1.0 - fy);
    let w10 = fx * (1.0 - fy);
    let w01 = (1.0 - fx) * fy;
    let w11 = fx * fy;

    let wa00 = w00 * data[i00 + 3] as f32;
    let wa10 = w10 * data[i10 + 3] as f32;
    let wa01 = w01 * data[i01 + 3] as f32;
    let wa11 = w11 * data[i11 + 3] as f32;
    let sum_a = wa00 + wa10 + wa01 + wa11;
    if sum_a <= 1e-3 {
        return [0, 0, 0, 0];
    }
    let inv_a = 1.0 / sum_a;
    [
        ((data[i00] as f32 * wa00
            + data[i10] as f32 * wa10
            + data[i01] as f32 * wa01
            + data[i11] as f32 * wa11)
            * inv_a)
            .clamp(0.0, 255.0) as u8,
        ((data[i00 + 1] as f32 * wa00
            + data[i10 + 1] as f32 * wa10
            + data[i01 + 1] as f32 * wa01
            + data[i11 + 1] as f32 * wa11)
            * inv_a)
            .clamp(0.0, 255.0) as u8,
        ((data[i00 + 2] as f32 * wa00
            + data[i10 + 2] as f32 * wa10
            + data[i01 + 2] as f32 * wa01
            + data[i11 + 2] as f32 * wa11)
            * inv_a)
            .clamp(0.0, 255.0) as u8,
        sum_a.clamp(0.0, 255.0) as u8,
    ]
}

// =============================================================================
// Category 1: Color & Tone
// =============================================================================

fn apply_brightness_contrast(frame: &mut RgbaFrame, brightness: f32, contrast: f32, mix: f32) {
    let b = brightness.clamp(-1.0, 1.0);
    let c = contrast.clamp(-1.0, 1.0);
    // Smooth perceptual contrast factor: c=-1 => 0.0, c=0 => 1.0, c=1 => 3.0
    let factor = if c >= 0.0 {
        1.0 + c * 2.0
    } else {
        (1.0 + c).max(0.0)
    };
    let inv_255 = 1.0 / 255.0;
    for px in frame.data.chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        let r = (px[0] as f32 * inv_255 - 0.5) * factor + 0.5 + b;
        let g = (px[1] as f32 * inv_255 - 0.5) * factor + 0.5 + b;
        let bl = (px[2] as f32 * inv_255 - 0.5) * factor + 0.5 + b;
        mix_rgb(px, r, g, bl, mix);
    }
}

fn apply_exposure_gamma(frame: &mut RgbaFrame, exposure: f32, gamma: f32, mix: f32) {
    let gain = 2.0_f32.powf(exposure.clamp(-3.0, 3.0));
    let inv_gamma = 1.0 / gamma.clamp(0.15, 4.0);
    // Precompute 256-entry LUT for ultra-fast execution
    let mut lut = [0.0_f32; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        let lin = (i as f32 / 255.0) * gain;
        *slot = lin.clamp(0.0, 1.0).powf(inv_gamma);
    }
    for px in frame.data.chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        mix_rgb(
            px,
            lut[px[0] as usize],
            lut[px[1] as usize],
            lut[px[2] as usize],
            mix,
        );
    }
}

fn apply_hue_saturation(
    frame: &mut RgbaFrame,
    hue_deg: f32,
    saturation: f32,
    lightness: f32,
    mix: f32,
) {
    let hue_shift = (hue_deg / 360.0).rem_euclid(1.0);
    let sat_mul = (1.0 + saturation.clamp(-1.0, 2.0)).max(0.0);
    let light_add = lightness.clamp(-1.0, 1.0) * 0.5;
    let inv_255 = 1.0 / 255.0;

    for px in frame.data.chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        let (h, s, l) = rgb_to_hsl(
            px[0] as f32 * inv_255,
            px[1] as f32 * inv_255,
            px[2] as f32 * inv_255,
        );
        let nh = (h + hue_shift).rem_euclid(1.0);
        let ns = (s * sat_mul).clamp(0.0, 1.0);
        let nl = (l + light_add).clamp(0.0, 1.0);
        let (r, g, b) = hsl_to_rgb(nh, ns, nl);
        mix_rgb(px, r, g, b, mix);
    }
}

fn apply_color_balance(
    frame: &mut RgbaFrame,
    temperature: f32,
    tint: f32,
    vibrance: f32,
    mix: f32,
) {
    let temp = temperature.clamp(-1.0, 1.0);
    let tnt = tint.clamp(-1.0, 1.0);
    let vib = vibrance.clamp(-1.0, 1.0);
    let inv_255 = 1.0 / 255.0;

    for px in frame.data.chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        let mut r = px[0] as f32 * inv_255;
        let mut g = px[1] as f32 * inv_255;
        let mut b = px[2] as f32 * inv_255;

        // Warmth (red/yellow vs blue) and tint (magenta vs green)
        r = (r + temp * 0.18 + tnt * 0.08).clamp(0.0, 1.0);
        g = (g + temp * 0.04 - tnt * 0.14).clamp(0.0, 1.0);
        b = (b - temp * 0.18 + tnt * 0.08).clamp(0.0, 1.0);

        // Vibrance: boosts muted colors more than already-saturated ones
        if vib.abs() > 1e-4 {
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            let sat = max_c - min_c;
            let avg = (r + g + b) / 3.0;
            let boost = vib * (1.0 - sat) * 1.4;
            r += (r - avg) * boost;
            g += (g - avg) * boost;
            b += (b - avg) * boost;
        }

        mix_rgb(px, r, g, b, mix);
    }
}

fn apply_rgb_channels(frame: &mut RgbaFrame, red: f32, green: f32, blue: f32, mix: f32) {
    let rm = red.clamp(0.0, 2.5);
    let gm = green.clamp(0.0, 2.5);
    let bm = blue.clamp(0.0, 2.5);
    let inv_255 = 1.0 / 255.0;
    for px in frame.data.chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        mix_rgb(
            px,
            px[0] as f32 * inv_255 * rm,
            px[1] as f32 * inv_255 * gm,
            px[2] as f32 * inv_255 * bm,
            mix,
        );
    }
}

fn apply_grayscale(frame: &mut RgbaFrame, mix: f32) {
    let inv_255 = 1.0 / 255.0;
    for px in frame.data.chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        let y = luma(
            px[0] as f32 * inv_255,
            px[1] as f32 * inv_255,
            px[2] as f32 * inv_255,
        );
        mix_rgb(px, y, y, y, mix);
    }
}

fn apply_sepia(frame: &mut RgbaFrame, mix: f32) {
    let inv_255 = 1.0 / 255.0;
    for px in frame.data.chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        let r = px[0] as f32 * inv_255;
        let g = px[1] as f32 * inv_255;
        let b = px[2] as f32 * inv_255;
        let sr = 0.393 * r + 0.769 * g + 0.189 * b;
        let sg = 0.349 * r + 0.686 * g + 0.168 * b;
        let sb = 0.272 * r + 0.534 * g + 0.131 * b;
        mix_rgb(px, sr, sg, sb, mix);
    }
}

fn apply_invert(frame: &mut RgbaFrame, mix: f32) {
    let inv_255 = 1.0 / 255.0;
    for px in frame.data.chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        mix_rgb(
            px,
            1.0 - px[0] as f32 * inv_255,
            1.0 - px[1] as f32 * inv_255,
            1.0 - px[2] as f32 * inv_255,
            mix,
        );
    }
}

fn apply_color_tint(frame: &mut RgbaFrame, color: [u8; 3], mix: f32) {
    let tr = color[0] as f32 / 255.0;
    let tg = color[1] as f32 / 255.0;
    let tb = color[2] as f32 / 255.0;
    let inv_255 = 1.0 / 255.0;
    for px in frame.data.chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        let r = px[0] as f32 * inv_255;
        let g = px[1] as f32 * inv_255;
        let b = px[2] as f32 * inv_255;
        // Soft-light / luma-preserving tint
        let y = luma(r, g, b);
        let nr = (y * tr * 1.45).min(1.0);
        let ng = (y * tg * 1.45).min(1.0);
        let nb = (y * tb * 1.45).min(1.0);
        mix_rgb(px, nr, ng, nb, mix);
    }
}

fn apply_duotone(
    frame: &mut RgbaFrame,
    shadow_color: [u8; 3],
    highlight_color: [u8; 3],
    mix: f32,
) {
    let sr = shadow_color[0] as f32 / 255.0;
    let sg = shadow_color[1] as f32 / 255.0;
    let sb = shadow_color[2] as f32 / 255.0;
    let hr = highlight_color[0] as f32 / 255.0;
    let hg = highlight_color[1] as f32 / 255.0;
    let hb = highlight_color[2] as f32 / 255.0;
    let inv_255 = 1.0 / 255.0;

    for px in frame.data.chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        let y = luma(
            px[0] as f32 * inv_255,
            px[1] as f32 * inv_255,
            px[2] as f32 * inv_255,
        );
        let nr = sr + (hr - sr) * y;
        let ng = sg + (hg - sg) * y;
        let nb = sb + (hb - sb) * y;
        mix_rgb(px, nr, ng, nb, mix);
    }
}

// =============================================================================
// Category 2: Blur & Sharpen
// =============================================================================

/// Fast O(W*H) separable box blur on premultiplied RGBA f32 buffer (2 passes approximate Gaussian).
fn blur_rgba_premul(src: &[u8], w: usize, h: usize, radius: usize, passes: usize) -> Vec<u8> {
    if w == 0 || h == 0 || radius == 0 || passes == 0 {
        return src.to_vec();
    }
    let len = w * h * 4;
    let mut cur = vec![0.0_f32; len];
    let mut tmp = vec![0.0_f32; len];

    // Premultiply RGB by alpha so transparent pixels never bleed dark halos
    for (dst_p, src_p) in cur.chunks_exact_mut(4).zip(src.chunks_exact(4)) {
        let a = src_p[3] as f32 / 255.0;
        dst_p[0] = (src_p[0] as f32 / 255.0) * a;
        dst_p[1] = (src_p[1] as f32 / 255.0) * a;
        dst_p[2] = (src_p[2] as f32 / 255.0) * a;
        dst_p[3] = a;
    }

    let r = radius as isize;
    let inv_diam = 1.0 / (radius * 2 + 1) as f32;
    let w_max = (w - 1) as isize;
    let h_max = (h - 1) as isize;

    for _ in 0..passes {
        // Horizontal pass: cur -> tmp
        for y in 0..h {
            let row = y * w * 4;
            let mut sr = 0.0_f32;
            let mut sg = 0.0_f32;
            let mut sb = 0.0_f32;
            let mut sa = 0.0_f32;
            for dx in -r..=r {
                let sx = dx.clamp(0, w_max) as usize;
                let idx = row + sx * 4;
                sr += cur[idx];
                sg += cur[idx + 1];
                sb += cur[idx + 2];
                sa += cur[idx + 3];
            }
            for x in 0..w {
                let out_idx = row + x * 4;
                tmp[out_idx] = sr * inv_diam;
                tmp[out_idx + 1] = sg * inv_diam;
                tmp[out_idx + 2] = sb * inv_diam;
                tmp[out_idx + 3] = sa * inv_diam;

                let rem_x = (x as isize - r).clamp(0, w_max) as usize;
                let add_x = (x as isize + r + 1).clamp(0, w_max) as usize;
                let r_i = row + rem_x * 4;
                let a_i = row + add_x * 4;
                sr += cur[a_i] - cur[r_i];
                sg += cur[a_i + 1] - cur[r_i + 1];
                sb += cur[a_i + 2] - cur[r_i + 2];
                sa += cur[a_i + 3] - cur[r_i + 3];
            }
        }

        // Vertical pass: tmp -> cur
        for x in 0..w {
            let mut sr = 0.0_f32;
            let mut sg = 0.0_f32;
            let mut sb = 0.0_f32;
            let mut sa = 0.0_f32;
            for dy in -r..=r {
                let sy = dy.clamp(0, h_max) as usize;
                let idx = (sy * w + x) * 4;
                sr += tmp[idx];
                sg += tmp[idx + 1];
                sb += tmp[idx + 2];
                sa += tmp[idx + 3];
            }
            for y in 0..h {
                let out_idx = (y * w + x) * 4;
                cur[out_idx] = sr * inv_diam;
                cur[out_idx + 1] = sg * inv_diam;
                cur[out_idx + 2] = sb * inv_diam;
                cur[out_idx + 3] = sa * inv_diam;

                let rem_y = (y as isize - r).clamp(0, h_max) as usize;
                let add_y = (y as isize + r + 1).clamp(0, h_max) as usize;
                let r_i = (rem_y * w + x) * 4;
                let a_i = (add_y * w + x) * 4;
                sr += tmp[a_i] - tmp[r_i];
                sg += tmp[a_i + 1] - tmp[r_i + 1];
                sb += tmp[a_i + 2] - tmp[r_i + 2];
                sa += tmp[a_i + 3] - tmp[r_i + 3];
            }
        }
    }

    // Unpremultiply back to RGBA8
    let mut out = vec![0u8; len];
    for (dst_p, src_p) in out.chunks_exact_mut(4).zip(cur.chunks_exact(4)) {
        let a = src_p[3].clamp(0.0, 1.0);
        if a > 1e-4 {
            let inv_a = 1.0 / a;
            dst_p[0] = to_u8(src_p[0] * inv_a);
            dst_p[1] = to_u8(src_p[1] * inv_a);
            dst_p[2] = to_u8(src_p[2] * inv_a);
            dst_p[3] = to_u8(a);
        }
    }
    out
}

fn apply_gaussian_blur(frame: &mut RgbaFrame, radius: f32, mix: f32) {
    let r = radius.clamp(0.0, 1.0);
    if r <= 1e-4 {
        return;
    }
    let min_dim = frame.width.min(frame.height) as f32;
    let px_r = (r * min_dim * 0.055).round().clamp(1.0, 48.0) as usize;
    let blurred = blur_rgba_premul(&frame.data, frame.width as usize, frame.height as usize, px_r, 2);
    blend_buffers(&mut frame.data, &blurred, mix);
}

fn apply_sharpen(frame: &mut RgbaFrame, amount: f32, radius: f32, mix: f32) {
    let amt = amount.clamp(0.0, 3.0);
    if amt <= 1e-4 {
        return;
    }
    let min_dim = frame.width.min(frame.height) as f32;
    let px_r = (radius.clamp(0.05, 1.0) * min_dim * 0.015)
        .round()
        .clamp(1.0, 10.0) as usize;
    let blurred = blur_rgba_premul(&frame.data, frame.width as usize, frame.height as usize, px_r, 1);
    let inv_255 = 1.0 / 255.0;
    for (px, bpx) in frame.data.chunks_exact_mut(4).zip(blurred.chunks_exact(4)) {
        if px[3] == 0 {
            continue;
        }
        let or = px[0] as f32 * inv_255;
        let og = px[1] as f32 * inv_255;
        let ob = px[2] as f32 * inv_255;
        let br = bpx[0] as f32 * inv_255;
        let bg = bpx[1] as f32 * inv_255;
        let bb = bpx[2] as f32 * inv_255;
        let nr = or + (or - br) * amt;
        let ng = og + (og - bg) * amt;
        let nb = ob + (ob - bb) * amt;
        mix_rgb(px, nr, ng, nb, mix);
    }
}

fn apply_bloom_glow(
    frame: &mut RgbaFrame,
    threshold: f32,
    intensity: f32,
    radius: f32,
    mix: f32,
) {
    let inten = intensity.clamp(0.0, 2.5);
    if inten <= 1e-4 {
        return;
    }
    let thresh = threshold.clamp(0.0, 0.98);
    let inv_span = 1.0 / (1.0 - thresh).max(0.02);
    let inv_255 = 1.0 / 255.0;

    let mut highlights = vec![0u8; frame.data.len()];
    for (hpx, spx) in highlights
        .chunks_exact_mut(4)
        .zip(frame.data.chunks_exact(4))
    {
        if spx[3] == 0 {
            continue;
        }
        let r = spx[0] as f32 * inv_255;
        let g = spx[1] as f32 * inv_255;
        let b = spx[2] as f32 * inv_255;
        let y = luma(r, g, b);
        if y > thresh {
            let k = ((y - thresh) * inv_span).clamp(0.0, 1.0);
            hpx[0] = to_u8(r * k);
            hpx[1] = to_u8(g * k);
            hpx[2] = to_u8(b * k);
            hpx[3] = spx[3];
        }
    }

    let min_dim = frame.width.min(frame.height) as f32;
    let px_r = (radius.clamp(0.05, 1.0) * min_dim * 0.045)
        .round()
        .clamp(1.0, 36.0) as usize;
    let glow = blur_rgba_premul(
        &highlights,
        frame.width as usize,
        frame.height as usize,
        px_r,
        2,
    );

    for (px, gpx) in frame.data.chunks_exact_mut(4).zip(glow.chunks_exact(4)) {
        let ga = gpx[3] as f32 * inv_255;
        if px[3] == 0 && ga <= 1e-4 {
            continue;
        }
        let gr = gpx[0] as f32 * inv_255 * inten * ga;
        let gg = gpx[1] as f32 * inv_255 * inten * ga;
        let gb = gpx[2] as f32 * inv_255 * inten * ga;
        if px[3] == 0 {
            let glow_a = (ga * inten * mix).clamp(0.0, 1.0);
            if glow_a > 1e-4 {
                px[0] = to_u8(gpx[0] as f32 * inv_255);
                px[1] = to_u8(gpx[1] as f32 * inv_255);
                px[2] = to_u8(gpx[2] as f32 * inv_255);
                px[3] = to_u8(glow_a);
            }
        } else {
            let nr = px[0] as f32 * inv_255 + gr;
            let ng = px[1] as f32 * inv_255 + gg;
            let nb = px[2] as f32 * inv_255 + gb;
            mix_rgb(px, nr, ng, nb, mix);
            if px[3] < 255 {
                let oa = px[3] as f32 * inv_255;
                let na = (oa + ga * inten * 0.5 * mix).clamp(0.0, 1.0);
                px[3] = to_u8(na);
            }
        }
    }
}

// =============================================================================
// Category 3: Stylize & Artistic
// =============================================================================

fn apply_vignette(frame: &mut RgbaFrame, intensity: f32, radius: f32, softness: f32, mix: f32) {
    let inten = intensity.clamp(0.0, 1.0) * mix;
    if inten <= 1e-4 {
        return;
    }
    let w = frame.width as usize;
    let h = frame.height as usize;
    let inv_w = 1.0 / (w.max(1) as f32);
    let inv_h = 1.0 / (h.max(1) as f32);
    let inner_r = radius.clamp(0.05, 1.4);
    let soft = softness.clamp(0.05, 1.2);
    let inv_255 = 1.0 / 255.0;

    for y in 0..h {
        let ny = ((y as f32 + 0.5) * inv_h - 0.5) * 2.0;
        let row = y * w;
        for x in 0..w {
            let idx = (row + x) * 4;
            if frame.data[idx + 3] == 0 {
                continue;
            }
            let nx = ((x as f32 + 0.5) * inv_w - 0.5) * 2.0;
            let dist = (nx * nx + ny * ny).sqrt();
            let t = ((dist - inner_r) / soft).clamp(0.0, 1.0);
            let smooth = t * t * (3.0 - 2.0 * t);
            let mult = 1.0 - smooth * inten;
            frame.data[idx] = to_u8(frame.data[idx] as f32 * inv_255 * mult);
            frame.data[idx + 1] = to_u8(frame.data[idx + 1] as f32 * inv_255 * mult);
            frame.data[idx + 2] = to_u8(frame.data[idx + 2] as f32 * inv_255 * mult);
        }
    }
}

fn apply_pixelate(frame: &mut RgbaFrame, block_size: f32, mix: f32) {
    let w = frame.width as usize;
    let h = frame.height as usize;
    let min_dim = w.min(h) as f32;
    let blk = (block_size.clamp(0.02, 1.0) * min_dim * 0.12)
        .round()
        .clamp(2.0, 128.0) as usize;

    let mut out = vec![0u8; frame.data.len()];
    let mut by = 0;
    while by < h {
        let y_end = (by + blk).min(h);
        let mut bx = 0;
        while bx < w {
            let x_end = (bx + blk).min(w);
            let mut sr: u64 = 0;
            let mut sg: u64 = 0;
            let mut sb: u64 = 0;
            let mut sa: u64 = 0;
            let mut count: u64 = 0;
            for y in by..y_end {
                let row = y * w;
                for x in bx..x_end {
                    let idx = (row + x) * 4;
                    let a = frame.data[idx + 3] as u64;
                    sr += frame.data[idx] as u64 * a;
                    sg += frame.data[idx + 1] as u64 * a;
                    sb += frame.data[idx + 2] as u64 * a;
                    sa += a;
                    count += 1;
                }
            }
            let avg = if sa > 0 {
                [
                    (sr / sa).min(255) as u8,
                    (sg / sa).min(255) as u8,
                    (sb / sa).min(255) as u8,
                    (sa / count.max(1)).min(255) as u8,
                ]
            } else {
                [0, 0, 0, 0]
            };
            for y in by..y_end {
                let row = y * w;
                for x in bx..x_end {
                    let idx = (row + x) * 4;
                    out[idx..idx + 4].copy_from_slice(&avg);
                }
            }
            bx = x_end;
        }
        by = y_end;
    }

    blend_buffers(&mut frame.data, &out, mix);
}

fn apply_posterize(frame: &mut RgbaFrame, levels: u8, mix: f32) {
    let lv = (levels.clamp(2, 16) - 1) as f32;
    let inv_lv = 1.0 / lv;
    let inv_255 = 1.0 / 255.0;
    for px in frame.data.chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        let r = ((px[0] as f32 * inv_255 * lv).round()) * inv_lv;
        let g = ((px[1] as f32 * inv_255 * lv).round()) * inv_lv;
        let b = ((px[2] as f32 * inv_255 * lv).round()) * inv_lv;
        mix_rgb(px, r, g, b, mix);
    }
}

fn apply_solarize(frame: &mut RgbaFrame, threshold: f32, mix: f32) {
    let th = threshold.clamp(0.0, 1.0);
    let inv_255 = 1.0 / 255.0;
    for px in frame.data.chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        let r = px[0] as f32 * inv_255;
        let g = px[1] as f32 * inv_255;
        let b = px[2] as f32 * inv_255;
        let nr = if r > th { 1.0 - r } else { r };
        let ng = if g > th { 1.0 - g } else { g };
        let nb = if b > th { 1.0 - b } else { b };
        mix_rgb(px, nr, ng, nb, mix);
    }
}

fn apply_edge_detect(frame: &mut RgbaFrame, strength: f32, overlay: bool, mix: f32) {
    let w = frame.width as usize;
    let h = frame.height as usize;
    let strn = strength.clamp(0.1, 4.0);
    let inv_255 = 1.0 / 255.0;

    let mut lum = vec![0.0_f32; w * h];
    for (i, px) in frame.data.chunks_exact(4).enumerate() {
        lum[i] = luma(
            px[0] as f32 * inv_255,
            px[1] as f32 * inv_255,
            px[2] as f32 * inv_255,
        );
    }

    let mut out = frame.data.clone();
    for y in 0..h {
        let ym = y.saturating_sub(1);
        let yp = (y + 1).min(h - 1);
        for x in 0..w {
            let idx = (y * w + x) * 4;
            if frame.data[idx + 3] == 0 {
                continue;
            }
            let xm = x.saturating_sub(1);
            let xp = (x + 1).min(w - 1);

            let tl = lum[ym * w + xm];
            let tc = lum[ym * w + x];
            let tr = lum[ym * w + xp];
            let ml = lum[y * w + xm];
            let mr = lum[y * w + xp];
            let bl = lum[yp * w + xm];
            let bc = lum[yp * w + x];
            let br = lum[yp * w + xp];

            let gx = -tl - 2.0 * ml - bl + tr + 2.0 * mr + br;
            let gy = -tl - 2.0 * tc - tr + bl + 2.0 * bc + br;
            let mag = ((gx * gx + gy * gy).sqrt() * strn).clamp(0.0, 1.0);

            if overlay {
                let ink = (1.0 - mag * 1.15).clamp(0.0, 1.0);
                out[idx] = to_u8(frame.data[idx] as f32 * inv_255 * ink);
                out[idx + 1] = to_u8(frame.data[idx + 1] as f32 * inv_255 * ink);
                out[idx + 2] = to_u8(frame.data[idx + 2] as f32 * inv_255 * ink);
            } else {
                // Tinted glowing edges preserving local hue
                let r = frame.data[idx] as f32 * inv_255;
                let g = frame.data[idx + 1] as f32 * inv_255;
                let b = frame.data[idx + 2] as f32 * inv_255;
                let boost_r = (0.35 + r * 0.65) * mag;
                let boost_g = (0.35 + g * 0.65) * mag;
                let boost_b = (0.35 + b * 0.65) * mag;
                out[idx] = to_u8(boost_r);
                out[idx + 1] = to_u8(boost_g);
                out[idx + 2] = to_u8(boost_b);
            }
        }
    }

    blend_buffers(&mut frame.data, &out, mix);
}

fn apply_emboss(frame: &mut RgbaFrame, strength: f32, mix: f32) {
    let w = frame.width as usize;
    let h = frame.height as usize;
    let strn = strength.clamp(0.1, 4.0);
    let inv_255 = 1.0 / 255.0;
    let src = frame.data.clone();
    let mut out = src.clone();

    for y in 0..h {
        let ym = y.saturating_sub(1);
        let yp = (y + 1).min(h - 1);
        for x in 0..w {
            let idx = (y * w + x) * 4;
            if src[idx + 3] == 0 {
                continue;
            }
            let xm = x.saturating_sub(1);
            let xp = (x + 1).min(w - 1);

            let i_tl = (ym * w + xm) * 4;
            let i_tc = (ym * w + x) * 4;
            let i_ml = (y * w + xm) * 4;
            let i_mr = (y * w + xp) * 4;
            let i_bc = (yp * w + x) * 4;
            let i_br = (yp * w + xp) * 4;

            for c in 0..3 {
                let d = (-2.0 * src[i_tl + c] as f32
                    - src[i_tc + c] as f32
                    - src[i_ml + c] as f32
                    + src[i_mr + c] as f32
                    + src[i_bc + c] as f32
                    + 2.0 * src[i_br + c] as f32)
                    * inv_255;
                let val = 0.5 + d * 0.5 * strn;
                out[idx + c] = to_u8(val);
            }
        }
    }

    blend_buffers(&mut frame.data, &out, mix);
}

// =============================================================================
// Category 4: Retro & Glitch
// =============================================================================

fn apply_film_grain(
    frame: &mut RgbaFrame,
    amount: f32,
    monochrome: bool,
    animated: bool,
    local_time: f64,
    mix: f32,
) {
    let amt = amount.clamp(0.0, 1.0) * mix * 0.42;
    if amt <= 1e-4 {
        return;
    }
    let w = frame.width as usize;
    let h = frame.height as usize;
    let frame_seed = if animated {
        ((local_time * 24.0).floor() as u32).wrapping_mul(0x9E37_79B9)
    } else {
        0x1234_5678
    };
    let inv_255 = 1.0 / 255.0;

    for y in 0..h {
        let y_seed = (y as u32).wrapping_mul(0x45D9_F3B) ^ frame_seed;
        let row = y * w;
        for x in 0..w {
            let idx = (row + x) * 4;
            if frame.data[idx + 3] == 0 {
                continue;
            }
            let base_h = hash_u32((x as u32).wrapping_mul(0x27D4_EB2D) ^ y_seed);
            if monochrome {
                let n = ((base_h & 0xFFFF) as f32 / 32767.5 - 1.0) * amt;
                frame.data[idx] = to_u8(frame.data[idx] as f32 * inv_255 + n);
                frame.data[idx + 1] = to_u8(frame.data[idx + 1] as f32 * inv_255 + n);
                frame.data[idx + 2] = to_u8(frame.data[idx + 2] as f32 * inv_255 + n);
            } else {
                let nr = ((base_h & 0x3FF) as f32 / 511.5 - 1.0) * amt;
                let ng = (((base_h >> 10) & 0x3FF) as f32 / 511.5 - 1.0) * amt;
                let nb = (((base_h >> 20) & 0x3FF) as f32 / 511.5 - 1.0) * amt;
                frame.data[idx] = to_u8(frame.data[idx] as f32 * inv_255 + nr);
                frame.data[idx + 1] = to_u8(frame.data[idx + 1] as f32 * inv_255 + ng);
                frame.data[idx + 2] = to_u8(frame.data[idx + 2] as f32 * inv_255 + nb);
            }
        }
    }
}

fn apply_crt_scanlines(
    frame: &mut RgbaFrame,
    intensity: f32,
    density: f32,
    curvature: f32,
    mix: f32,
) {
    let w = frame.width as usize;
    let h = frame.height as usize;
    let inten = intensity.clamp(0.0, 1.0);
    let curv = curvature.clamp(0.0, 1.0) * 0.25;
    // Resolution-independent scanline count (~60 to ~260 lines across frame height)
    let line_freq = (40.0 + density.clamp(0.05, 1.0) * 220.0) * std::f32::consts::PI;
    let wf = w as f32;
    let hf = h as f32;
    let inv_255 = 1.0 / 255.0;

    if curv <= 1e-4 {
        // Fast in-place scanlines without curvature resampling
        for y in 0..h {
            let v = (y as f32 + 0.5) / hf;
            let wave = (v * line_freq).sin();
            let scan = 1.0 - inten * (0.5 - 0.5 * wave);
            let row = y * w;
            for x in 0..w {
                let idx = (row + x) * 4;
                if frame.data[idx + 3] == 0 {
                    continue;
                }
                let r = frame.data[idx] as f32 * inv_255 * scan;
                let g = frame.data[idx + 1] as f32 * inv_255 * scan;
                let b = frame.data[idx + 2] as f32 * inv_255 * scan;
                mix_rgb(&mut frame.data[idx..idx + 4], r, g, b, mix);
            }
        }
        return;
    }

    let src = frame.data.clone();
    let mut out = vec![0u8; src.len()];
    for y in 0..h {
        let ny = ((y as f32 + 0.5) / hf) * 2.0 - 1.0;
        let row = y * w;
        for x in 0..w {
            let nx = ((x as f32 + 0.5) / wf) * 2.0 - 1.0;
            let r2 = nx * nx + ny * ny;
            let scale = 1.0 + curv * r2;
            let su = (nx * scale * 0.5 + 0.5) * wf - 0.5;
            let sv = (ny * scale * 0.5 + 0.5) * hf - 0.5;
            let idx = (row + x) * 4;
            if su < -0.5 || sv < -0.5 || su > wf - 0.5 || sv > hf - 0.5 {
                out[idx..idx + 4].copy_from_slice(&[0, 0, 0, 255]);
                continue;
            }
            let sample = sample_bilinear_rgba(&src, w, h, su, sv);
            let v = (sv + 0.5) / hf;
            let wave = (v * line_freq).sin();
            let scan = 1.0 - inten * (0.5 - 0.5 * wave);
            // Subtle CRT corner darkening
            let corner = (1.0 - r2 * curv * 0.65).clamp(0.2, 1.0);
            let m = scan * corner;
            out[idx] = to_u8(sample[0] as f32 * inv_255 * m);
            out[idx + 1] = to_u8(sample[1] as f32 * inv_255 * m);
            out[idx + 2] = to_u8(sample[2] as f32 * inv_255 * m);
            out[idx + 3] = sample[3];
        }
    }
    blend_buffers(&mut frame.data, &out, mix);
}

fn apply_chromatic_aberration(frame: &mut RgbaFrame, offset: f32, angle_deg: f32, mix: f32) {
    let off = offset.clamp(0.0, 1.0);
    if off <= 1e-4 {
        return;
    }
    let w = frame.width as usize;
    let h = frame.height as usize;
    let rad = angle_deg.to_radians();
    let shift = (off * (w.max(h) as f32) * 0.035).max(1.0);
    let dx = rad.cos() * shift;
    let dy = rad.sin() * shift;

    let src = frame.data.clone();
    let mut out = vec![0u8; src.len()];

    for y in 0..h {
        let yf = y as f32;
        let row = y * w;
        for x in 0..w {
            let xf = x as f32;
            let idx = (row + x) * 4;
            let pr = sample_bilinear_rgba(&src, w, h, xf + dx, yf + dy);
            let pg = &src[idx..idx + 4];
            let pb = sample_bilinear_rgba(&src, w, h, xf - dx, yf - dy);
            let a = pr[3].max(pg[3]).max(pb[3]);
            out[idx] = pr[0];
            out[idx + 1] = pg[1];
            out[idx + 2] = pb[2];
            out[idx + 3] = a;
        }
    }

    blend_buffers(&mut frame.data, &out, mix);
}

fn apply_vhs_glitch(
    frame: &mut RgbaFrame,
    intensity: f32,
    speed: f32,
    color_bleed: f32,
    local_time: f64,
    mix: f32,
) {
    let inten = intensity.clamp(0.0, 1.0);
    if inten <= 1e-4 {
        return;
    }
    let w = frame.width as usize;
    let h = frame.height as usize;
    let wi = w as i32;
    let src = frame.data.clone();
    let mut out = vec![0u8; src.len()];

    let phase = ((local_time * speed.clamp(0.05, 6.0) as f64 * 12.0).floor() as u32)
        .wrapping_mul(374_761_393);
    let max_shift = (w as f32 * 0.085 * inten).round() as i32;
    let rgb_split = ((w as f32 * 0.022 * (color_bleed.clamp(0.0, 1.0) + inten * 0.5)).round()
        as i32)
        .max(1);

    // Moving VHS tracking noise bar
    let track_bar_y = (((local_time * speed as f64 * 0.35).fract()) * h as f64) as i32;
    let track_bar_h = (h as i32 / 14).max(3);

    for y in 0..h {
        let band = ((y * 28) / h.max(1)) as u32;
        let bh = hash_u32(band.wrapping_mul(2_654_435_761) ^ phase);
        let band_prob = (bh & 0xFFFF) as f32 / 65535.0;
        let band_dir = (((bh >> 16) & 0xFFFF) as f32 / 65535.0) * 2.0 - 1.0;

        let in_track_bar = ((y as i32) - track_bar_y).abs() < track_bar_h;
        let mut shift_x = if band_prob > (1.0 - inten * 0.55) {
            (band_dir * max_shift as f32) as i32
        } else {
            0
        };
        if in_track_bar {
            let line_h = hash_u32((y as u32).wrapping_mul(0x27D4_EB2D) ^ phase);
            let jitter = ((line_h & 0xFF) as f32 / 127.5 - 1.0) * (max_shift as f32 * 1.35);
            shift_x += jitter as i32;
        }

        let row = y * w;
        for x in 0..w {
            let bx = (x as i32 + shift_x).clamp(0, wi - 1);
            let rx = (bx - rgb_split).clamp(0, wi - 1) as usize;
            let gx = bx as usize;
            let blx = (bx + rgb_split).clamp(0, wi - 1) as usize;

            let ir = (row + rx) * 4;
            let ig = (row + gx) * 4;
            let ib = (row + blx) * 4;
            let idx = (row + x) * 4;

            let mut r = src[ir];
            let mut g = src[ig + 1];
            let mut b = src[ib + 2];
            let a = src[ir + 3].max(src[ig + 3]).max(src[ib + 3]);

            if in_track_bar && a > 0 {
                let nh = hash_u32((x as u32 ^ ((y as u32) << 11)).wrapping_add(phase));
                if (nh & 0xFF) < (inten * 95.0) as u32 {
                    let snow = ((nh >> 8) & 0xFF) as u8;
                    r = r.saturating_add(snow / 2);
                    g = g.saturating_add(snow / 2);
                    b = b.saturating_add(snow / 2);
                }
            }

            out[idx] = r;
            out[idx + 1] = g;
            out[idx + 2] = b;
            out[idx + 3] = a;
        }
    }

    blend_buffers(&mut frame.data, &out, mix);
}

// =============================================================================
// Category 5: Distort & Transform
// =============================================================================

fn apply_flip(frame: &mut RgbaFrame, horizontal: bool, vertical: bool, mix: f32) {
    if !horizontal && !vertical {
        return;
    }
    let w = frame.width as usize;
    let h = frame.height as usize;
    let src = frame.data.clone();
    let mut out = vec![0u8; src.len()];

    for y in 0..h {
        let sy = if vertical { h - 1 - y } else { y };
        for x in 0..w {
            let sx = if horizontal { w - 1 - x } else { x };
            let s_idx = (sy * w + sx) * 4;
            let d_idx = (y * w + x) * 4;
            out[d_idx..d_idx + 4].copy_from_slice(&src[s_idx..s_idx + 4]);
        }
    }

    blend_buffers(&mut frame.data, &out, mix);
}

fn apply_mirror(frame: &mut RgbaFrame, mode: MirrorMode, mix: f32) {
    let w = frame.width as usize;
    let h = frame.height as usize;
    let half_w = w / 2;
    let half_h = h / 2;
    let src = frame.data.clone();
    let mut out = vec![0u8; src.len()];

    for y in 0..h {
        let sy = match mode {
            MirrorMode::TopToBottom | MirrorMode::Quad => {
                if y >= half_h {
                    (h - 1 - y).min(h - 1)
                } else {
                    y
                }
            }
            MirrorMode::BottomToTop => {
                if y < half_h {
                    (h - 1 - y).min(h - 1)
                } else {
                    y
                }
            }
            MirrorMode::LeftToRight | MirrorMode::RightToLeft => y,
        };
        for x in 0..w {
            let sx = match mode {
                MirrorMode::LeftToRight | MirrorMode::Quad => {
                    if x >= half_w {
                        (w - 1 - x).min(w - 1)
                    } else {
                        x
                    }
                }
                MirrorMode::RightToLeft => {
                    if x < half_w {
                        (w - 1 - x).min(w - 1)
                    } else {
                        x
                    }
                }
                MirrorMode::TopToBottom | MirrorMode::BottomToTop => x,
            };
            let s_idx = (sy * w + sx) * 4;
            let d_idx = (y * w + x) * 4;
            out[d_idx..d_idx + 4].copy_from_slice(&src[s_idx..s_idx + 4]);
        }
    }

    blend_buffers(&mut frame.data, &out, mix);
}

fn apply_wave_ripple(
    frame: &mut RgbaFrame,
    amplitude: f32,
    frequency: f32,
    speed: f32,
    local_time: f64,
    mix: f32,
) {
    let amp = amplitude.clamp(0.0, 1.0) * 0.065;
    if amp <= 1e-5 {
        return;
    }
    let w = frame.width as usize;
    let h = frame.height as usize;
    let wf = w as f32;
    let hf = h as f32;
    let freq = frequency.clamp(0.5, 30.0) * std::f32::consts::TAU;
    let phase = (local_time as f32) * speed.clamp(0.0, 10.0) * std::f32::consts::TAU * 0.5;

    let src = frame.data.clone();
    let mut out = vec![0u8; src.len()];

    for y in 0..h {
        let v = (y as f32 + 0.5) / hf;
        let dx_uv = (v * freq + phase).sin() * amp;
        let row = y * w;
        for x in 0..w {
            let u = (x as f32 + 0.5) / wf;
            let dy_uv = (u * freq + phase * 0.85).cos() * amp;
            let su = (u + dx_uv) * wf - 0.5;
            let sv = (v + dy_uv) * hf - 0.5;
            let sample = sample_bilinear_rgba(&src, w, h, su, sv);
            let idx = (row + x) * 4;
            out[idx..idx + 4].copy_from_slice(&sample);
        }
    }

    blend_buffers(&mut frame.data, &out, mix);
}

fn apply_swirl(frame: &mut RgbaFrame, strength: f32, radius: f32, mix: f32) {
    let strn = strength.clamp(-1.0, 1.0);
    if strn.abs() <= 1e-4 {
        return;
    }
    let w = frame.width as usize;
    let h = frame.height as usize;
    let wf = w as f32;
    let hf = h as f32;
    let cx = wf * 0.5;
    let cy = hf * 0.5;
    let max_r = (wf.min(hf) * 0.5 * radius.clamp(0.05, 1.5)).max(1.0);
    let max_angle = strn * std::f32::consts::TAU;

    let src = frame.data.clone();
    let mut out = vec![0u8; src.len()];

    for y in 0..h {
        let dy = (y as f32 + 0.5) - cy;
        let row = y * w;
        for x in 0..w {
            let dx = (x as f32 + 0.5) - cx;
            let dist = (dx * dx + dy * dy).sqrt();
            let idx = (row + x) * 4;
            if dist < max_r {
                let pct = 1.0 - dist / max_r;
                let theta = pct * pct * max_angle;
                let cos_t = theta.cos();
                let sin_t = theta.sin();
                let sx = cx + dx * cos_t - dy * sin_t - 0.5;
                let sy = cy + dx * sin_t + dy * cos_t - 0.5;
                let sample = sample_bilinear_rgba(&src, w, h, sx, sy);
                out[idx..idx + 4].copy_from_slice(&sample);
            } else {
                out[idx..idx + 4].copy_from_slice(&src[idx..idx + 4]);
            }
        }
    }

    blend_buffers(&mut frame.data, &out, mix);
}

fn apply_fisheye(frame: &mut RgbaFrame, strength: f32, mix: f32) {
    let strn = strength.clamp(-1.0, 1.0);
    if strn.abs() <= 1e-4 {
        return;
    }
    let w = frame.width as usize;
    let h = frame.height as usize;
    let wf = w as f32;
    let hf = h as f32;
    let src = frame.data.clone();
    let mut out = vec![0u8; src.len()];

    // Barrel (> 0) pulls corners inward (fisheye zoom center), Pincushion (< 0) pushes outward
    let power = if strn > 0.0 {
        1.0 + strn * 1.15
    } else {
        1.0 / (1.0 - strn * 1.15)
    };

    for y in 0..h {
        let ny = ((y as f32 + 0.5) / hf) * 2.0 - 1.0;
        let row = y * w;
        for x in 0..w {
            let nx = ((x as f32 + 0.5) / wf) * 2.0 - 1.0;
            let r = (nx * nx + ny * ny).sqrt();
            let idx = (row + x) * 4;
            if r > 1e-5 {
                let r_norm = (r / std::f32::consts::SQRT_2).min(1.0);
                let new_r = r_norm.powf(power) * std::f32::consts::SQRT_2;
                let scale = new_r / r;
                let sx = (nx * scale * 0.5 + 0.5) * wf - 0.5;
                let sy = (ny * scale * 0.5 + 0.5) * hf - 0.5;
                let sample = sample_bilinear_rgba(&src, w, h, sx, sy);
                out[idx..idx + 4].copy_from_slice(&sample);
            } else {
                out[idx..idx + 4].copy_from_slice(&src[idx..idx + 4]);
            }
        }
    }

    blend_buffers(&mut frame.data, &out, mix);
}

#[allow(clippy::too_many_arguments)]
fn apply_color_wheels(
    frame: &mut RgbaFrame,
    lift: [f32; 3],
    gamma: [f32; 3],
    gain: [f32; 3],
    master_lift: f32,
    master_gamma: f32,
    master_gain: f32,
    saturation: f32,
    mix: f32,
) {
    let lift_c = [
        (lift[0] + master_lift).clamp(-0.8, 0.8),
        (lift[1] + master_lift).clamp(-0.8, 0.8),
        (lift[2] + master_lift).clamp(-0.8, 0.8),
    ];
    let gain_c = [
        (1.0 + gain[0] + master_gain).clamp(0.1, 3.0),
        (1.0 + gain[1] + master_gain).clamp(0.1, 3.0),
        (1.0 + gain[2] + master_gain).clamp(0.1, 3.0),
    ];
    let gamma_pow = [
        (1.0 / (1.0 + (gamma[0] + master_gamma).clamp(-0.75, 1.5))).clamp(0.25, 4.0),
        (1.0 / (1.0 + (gamma[1] + master_gamma).clamp(-0.75, 1.5))).clamp(0.25, 4.0),
        (1.0 / (1.0 + (gamma[2] + master_gamma).clamp(-0.75, 1.5))).clamp(0.25, 4.0),
    ];
    let sat = saturation.clamp(0.0, 2.5);

    for px in frame.data.chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        let mut c = [
            px[0] as f32 / 255.0,
            px[1] as f32 / 255.0,
            px[2] as f32 / 255.0,
        ];
        for i in 0..3 {
            let v = (c[i] * gain_c[i] + lift_c[i] * (1.0 - c[i])).clamp(0.0, 1.0);
            c[i] = v.powf(gamma_pow[i]).clamp(0.0, 1.0);
        }
        if (sat - 1.0).abs() > 1e-3 {
            let y = luma(c[0], c[1], c[2]);
            c[0] = (y + (c[0] - y) * sat).clamp(0.0, 1.0);
            c[1] = (y + (c[1] - y) * sat).clamp(0.0, 1.0);
            c[2] = (y + (c[2] - y) * sat).clamp(0.0, 1.0);
        }
        mix_rgb(px, c[0], c[1], c[2], mix);
    }
}

/// Evaluates a 5-point Catmull-Rom tone curve at `x` in `0.0..=1.0` where knots are at `0, 0.25, 0.5, 0.75, 1.0`.
pub fn eval_five_point_curve(pts: &[f32; 5], x: f32) -> f32 {
    let x = x.clamp(0.0, 1.0);
    let scaled = x * 4.0;
    let idx = (scaled.floor() as usize).min(3);
    let t = (scaled - idx as f32).clamp(0.0, 1.0);
    let p0 = pts[idx.saturating_sub(1)];
    let p1 = pts[idx];
    let p2 = pts[idx + 1];
    let p3 = pts[(idx + 2).min(4)];
    let t2 = t * t;
    let t3 = t2 * t;
    let v = 0.5
        * ((2.0 * p1)
            + (-p0 + p2) * t
            + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
            + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3);
    v.clamp(0.0, 1.0)
}

fn build_curve_lut(pts: &[f32; 5]) -> [f32; 256] {
    let mut lut = [0.0_f32; 256];
    for (i, slot) in lut.iter_mut().enumerate() {
        *slot = eval_five_point_curve(pts, i as f32 / 255.0);
    }
    lut
}

fn apply_rgb_curves(
    frame: &mut RgbaFrame,
    luma_pts: [f32; 5],
    red_pts: [f32; 5],
    green_pts: [f32; 5],
    blue_pts: [f32; 5],
    mix: f32,
) {
    let luma_lut = build_curve_lut(&luma_pts);
    let r_lut = build_curve_lut(&red_pts);
    let g_lut = build_curve_lut(&green_pts);
    let b_lut = build_curve_lut(&blue_pts);

    for px in frame.data.chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        let r1 = (luma_lut[px[0] as usize] * 255.0).round().clamp(0.0, 255.0) as usize;
        let g1 = (luma_lut[px[1] as usize] * 255.0).round().clamp(0.0, 255.0) as usize;
        let b1 = (luma_lut[px[2] as usize] * 255.0).round().clamp(0.0, 255.0) as usize;
        let nr = r_lut[r1];
        let ng = g_lut[g1];
        let nb = b_lut[b1];
        mix_rgb(px, nr, ng, nb, mix);
    }
}

/// Applies a 3D LUT with trilinear interpolation (standard `.cube` order: R fastest, G middle, B slowest).
fn apply_lut_3d(frame: &mut RgbaFrame, size: usize, table: &[[f32; 3]], mix: f32) {
    if size < 2 || table.len() != size * size * size {
        return;
    }
    let max_idx = (size - 1) as f32;
    let s = size;
    let s2 = size * size;

    let sample = |ri: usize, gi: usize, bi: usize| -> [f32; 3] {
        table[bi * s2 + gi * s + ri]
    };

    for px in frame.data.chunks_exact_mut(4) {
        if px[3] == 0 {
            continue;
        }
        let rf = (px[0] as f32 / 255.0) * max_idx;
        let gf = (px[1] as f32 / 255.0) * max_idx;
        let bf = (px[2] as f32 / 255.0) * max_idx;

        let r0 = (rf.floor() as usize).min(size - 1);
        let g0 = (gf.floor() as usize).min(size - 1);
        let b0 = (bf.floor() as usize).min(size - 1);
        let r1 = (r0 + 1).min(size - 1);
        let g1 = (g0 + 1).min(size - 1);
        let b1 = (b0 + 1).min(size - 1);

        let dr = rf - r0 as f32;
        let dg = gf - g0 as f32;
        let db = bf - b0 as f32;

        let c000 = sample(r0, g0, b0);
        let c100 = sample(r1, g0, b0);
        let c010 = sample(r0, g1, b0);
        let c110 = sample(r1, g1, b0);
        let c001 = sample(r0, g0, b1);
        let c101 = sample(r1, g0, b1);
        let c011 = sample(r0, g1, b1);
        let c111 = sample(r1, g1, b1);

        let mut out = [0.0_f32; 3];
        for ch in 0..3 {
            let c00 = c000[ch] + (c100[ch] - c000[ch]) * dr;
            let c10 = c010[ch] + (c110[ch] - c010[ch]) * dr;
            let c01 = c001[ch] + (c101[ch] - c001[ch]) * dr;
            let c11 = c011[ch] + (c111[ch] - c011[ch]) * dr;
            let c0 = c00 + (c10 - c00) * dg;
            let c1 = c01 + (c11 - c01) * dg;
            out[ch] = (c0 + (c1 - c0) * db).clamp(0.0, 1.0);
        }
        mix_rgb(px, out[0], out[1], out[2], mix);
    }
}

/// Real-time color analysis scopes computed from a composited preview frame.
#[derive(Debug, Clone)]
pub struct VideoScopes {
    pub hist_r: [u32; 256],
    pub hist_g: [u32; 256],
    pub hist_b: [u32; 256],
    pub hist_luma: [u32; 256],
    /// Luma waveform monitor (`waveform_w x waveform_h`, row 0 = top/brightest).
    pub waveform: Vec<u16>,
    pub waveform_w: usize,
    pub waveform_h: usize,
    /// Cb/Cr vectorscope (`vector_size x vector_size`, x = Cb, y = -Cr).
    pub vectorscope: Vec<u16>,
    pub vector_size: usize,
}

impl Default for VideoScopes {
    fn default() -> Self {
        Self {
            hist_r: [0; 256],
            hist_g: [0; 256],
            hist_b: [0; 256],
            hist_luma: [0; 256],
            waveform: vec![0; 64 * 48],
            waveform_w: 64,
            waveform_h: 48,
            vectorscope: vec![0; 64 * 64],
            vector_size: 64,
        }
    }
}

/// Computes Histogram, Luma Waveform, and Cb/Cr Vectorscope from `frame` (subsampled for 60fps UI).
pub fn compute_video_scopes(frame: &RgbaFrame) -> VideoScopes {
    let mut scopes = VideoScopes::default();
    let w = frame.width as usize;
    let h = frame.height as usize;
    if w == 0 || h == 0 {
        return scopes;
    }
    let step_x = (w / 160).max(1);
    let step_y = (h / 120).max(1);
    let wf_w = scopes.waveform_w;
    let wf_h = scopes.waveform_h;
    let vs = scopes.vector_size;

    for y in (0..h).step_by(step_y) {
        let row = y * w * 4;
        for x in (0..w).step_by(step_x) {
            let idx = row + x * 4;
            let r = frame.data[idx];
            let g = frame.data[idx + 1];
            let b = frame.data[idx + 2];
            let rf = r as f32 / 255.0;
            let gf = g as f32 / 255.0;
            let bf = b as f32 / 255.0;
            let y_val = (0.2126 * rf + 0.7152 * gf + 0.0722 * bf).clamp(0.0, 1.0);
            let y_bin = (y_val * 255.0).round() as usize;

            scopes.hist_r[r as usize] += 1;
            scopes.hist_g[g as usize] += 1;
            scopes.hist_b[b as usize] += 1;
            scopes.hist_luma[y_bin.min(255)] += 1;

            let wx = ((x * wf_w) / w).min(wf_w - 1);
            let wy = ((1.0 - y_val) * (wf_h - 1) as f32).round() as usize;
            let w_idx = wy.min(wf_h - 1) * wf_w + wx;
            scopes.waveform[w_idx] = scopes.waveform[w_idx].saturating_add(1);

            let cb = (-0.1146 * rf - 0.3854 * gf + 0.5 * bf).clamp(-0.5, 0.5);
            let cr = (0.5 * rf - 0.4542 * gf - 0.0458 * bf).clamp(-0.5, 0.5);
            let vx = ((cb + 0.5) * (vs - 1) as f32).round() as usize;
            let vy = ((0.5 - cr) * (vs - 1) as f32).round() as usize;
            let v_idx = vy.min(vs - 1) * vs + vx.min(vs - 1);
            scopes.vectorscope[v_idx] = scopes.vectorscope[v_idx].saturating_add(1);
        }
    }
    scopes
}
