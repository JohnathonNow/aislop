//! Optional GPU-accelerated compositing & effects pass using `eframe::glow` (OpenGL 3.3 / WebGL2).
//! Automatically falls back to the multi-threaded CPU compositor when no GL context is present
//! (e.g., headless CLI rendering or unsupported environments).

use crate::media::RgbaFrame;
use crate::model::{ChromaKeyFilter, ClipMask, CropRect, MaskShape, VideoEffect, VideoEffectParams};
use eframe::glow::{self, HasContext};

/// Runtime status of the optional GPU compositor backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpuCompositorStatus {
    Available { renderer: String },
    Disabled,
    FallbackCpu { reason: String },
}

/// GPU shader uniforms packing color grading, chroma key, crop/mask, and A/B split parameters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GpuGradeUniforms {
    pub brightness: f32,
    pub contrast: f32,
    pub exposure: f32,
    pub gamma: f32,
    pub saturation: f32,
    pub lift: [f32; 3],
    pub gain: [f32; 3],
    pub vignette: f32,
    pub grayscale: f32,
    pub sepia: f32,
    pub invert: f32,
    pub opacity: f32,
    pub chroma_enabled: bool,
    pub chroma_key_rgb: [f32; 3],
    pub chroma_similarity: f32,
    pub chroma_smoothness: f32,
    pub chroma_spill: f32,
    pub crop_lrtb: [f32; 4],
    pub mask_mode: i32, // 0=none, 1=rect, 2=ellipse
    pub mask_rect: [f32; 4], // cx, cy, half_w, half_h
    pub mask_feather: f32,
    pub mask_invert: bool,
    pub ab_split_x: f32, // < 0.0 disables split
}

impl Default for GpuGradeUniforms {
    fn default() -> Self {
        Self {
            brightness: 0.0,
            contrast: 1.0,
            exposure: 0.0,
            gamma: 1.0,
            saturation: 1.0,
            lift: [0.0, 0.0, 0.0],
            gain: [1.0, 1.0, 1.0],
            vignette: 0.0,
            grayscale: 0.0,
            sepia: 0.0,
            invert: 0.0,
            opacity: 1.0,
            chroma_enabled: false,
            chroma_key_rgb: [0.0, 0.8, 0.2],
            chroma_similarity: 0.25,
            chroma_smoothness: 0.1,
            chroma_spill: 0.5,
            crop_lrtb: [0.0, 1.0, 0.0, 1.0],
            mask_mode: 0,
            mask_rect: [0.5, 0.5, 0.5, 0.5],
            mask_feather: 0.0,
            mask_invert: false,
            ab_split_x: -1.0,
        }
    }
}

impl GpuGradeUniforms {
    /// Packs supported real-time GPU effects into uniform values, returning `true` if every active
    /// effect in `effects` can be evaluated natively on the GPU shader path.
    pub fn from_effects(
        effects: &[VideoEffect],
        local_time: f64,
        chroma: Option<&ChromaKeyFilter>,
        crop: Option<&CropRect>,
        mask: Option<&ClipMask>,
    ) -> (Self, bool) {
        let mut u = Self::default();
        let mut all_gpu_supported = true;

        if let Some(ck) = chroma {
            if ck.enabled {
                u.chroma_enabled = true;
                u.chroma_key_rgb = [
                    ck.key_color[0] as f32 / 255.0,
                    ck.key_color[1] as f32 / 255.0,
                    ck.key_color[2] as f32 / 255.0,
                ];
                u.chroma_similarity = ck.similarity;
                u.chroma_smoothness = ck.smoothness;
                u.chroma_spill = ck.spill_suppression;
            }
        }
        if let Some(c) = crop {
            if c.is_active() {
                u.crop_lrtb = [
                    c.left.clamp(0.0, 0.49),
                    1.0 - c.right.clamp(0.0, 0.49),
                    c.top.clamp(0.0, 0.49),
                    1.0 - c.bottom.clamp(0.0, 0.49),
                ];
            }
        }
        if let Some(m) = mask {
            if m.is_active() {
                match m.shape {
                    MaskShape::Rectangle => {
                        u.mask_mode = 1;
                        u.mask_rect = [
                            m.center_x,
                            m.center_y,
                            (m.width * 0.5).max(0.01),
                            (m.height * 0.5).max(0.01),
                        ];
                        u.mask_feather = m.feather;
                        u.mask_invert = m.invert;
                    }
                    MaskShape::Ellipse => {
                        u.mask_mode = 2;
                        u.mask_rect = [
                            m.center_x,
                            m.center_y,
                            (m.width * 0.5).max(0.01),
                            (m.height * 0.5).max(0.01),
                        ];
                        u.mask_feather = m.feather;
                        u.mask_invert = m.invert;
                    }
                    MaskShape::Polygon | MaskShape::None => {
                        all_gpu_supported = false;
                    }
                }
            }
        }

        for eff in effects {
            if !eff.is_active() {
                continue;
            }
            let mix = eff.evaluate_mix(local_time).clamp(0.0, 1.0);
            if mix <= 1e-4 {
                continue;
            }
            match &eff.params {
                VideoEffectParams::BrightnessContrast {
                    brightness,
                    contrast,
                } => {
                    u.brightness += *brightness * mix;
                    u.contrast *= 1.0 + (*contrast - 1.0) * mix;
                }
                VideoEffectParams::ExposureGamma { exposure, gamma } => {
                    u.exposure += *exposure * mix;
                    u.gamma *= 1.0 + (*gamma - 1.0) * mix;
                }
                VideoEffectParams::HueSaturation {
                    hue_deg,
                    saturation,
                    lightness,
                } if hue_deg.abs() < 0.5 => {
                    u.saturation *= 1.0 + (*saturation - 1.0) * mix;
                    u.brightness += *lightness * mix;
                }
                VideoEffectParams::ColorWheels {
                    lift,
                    gain,
                    saturation,
                    ..
                } => {
                    for c in 0..3 {
                        u.lift[c] += lift[c] * 0.35 * mix;
                        u.gain[c] *= 1.0 + (gain[c] * 0.5) * mix;
                    }
                    u.saturation *= 1.0 + (*saturation - 1.0) * mix;
                }
                VideoEffectParams::Vignette { intensity, .. } => {
                    u.vignette = (u.vignette + *intensity * mix).clamp(0.0, 1.5);
                }
                VideoEffectParams::Grayscale => {
                    u.grayscale = (u.grayscale + mix).clamp(0.0, 1.0);
                }
                VideoEffectParams::Sepia => {
                    u.sepia = (u.sepia + mix).clamp(0.0, 1.0);
                }
                VideoEffectParams::Invert => {
                    u.invert = (u.invert + mix).clamp(0.0, 1.0);
                }
                _ => {
                    all_gpu_supported = false;
                }
            }
        }

        (u, all_gpu_supported)
    }

    pub fn is_identity(&self) -> bool {
        self.brightness.abs() < 1e-4
            && (self.contrast - 1.0).abs() < 1e-4
            && self.exposure.abs() < 1e-4
            && (self.gamma - 1.0).abs() < 1e-4
            && (self.saturation - 1.0).abs() < 1e-4
            && self.lift.iter().all(|&v| v.abs() < 1e-4)
            && self.gain.iter().all(|&v| (v - 1.0).abs() < 1e-4)
            && self.vignette.abs() < 1e-4
            && self.grayscale.abs() < 1e-4
            && self.sepia.abs() < 1e-4
            && self.invert.abs() < 1e-4
            && (self.opacity - 1.0).abs() < 1e-4
            && !self.chroma_enabled
            && self.crop_lrtb == [0.0, 1.0, 0.0, 1.0]
            && self.mask_mode == 0
            && self.ab_split_x < 0.0
    }
}

/// Returns the GLSL vertex shader source (OpenGL 3.3 Core on desktop, GLSL ES 3.00 on WebGL2).
pub fn vertex_shader_source() -> &'static str {
    if cfg!(target_arch = "wasm32") {
        r#"#version 300 es
precision highp float;
const vec2 POS[4] = vec2[4](
    vec2(-1.0, -1.0),
    vec2( 1.0, -1.0),
    vec2(-1.0,  1.0),
    vec2( 1.0,  1.0)
);
out vec2 v_uv;
void main() {
    vec2 p = POS[gl_VertexID];
    v_uv = p * 0.5 + 0.5;
    gl_Position = vec4(p, 0.0, 1.0);
}
"#
    } else {
        r#"#version 330 core
const vec2 POS[4] = vec2[4](
    vec2(-1.0, -1.0),
    vec2( 1.0, -1.0),
    vec2(-1.0,  1.0),
    vec2( 1.0,  1.0)
);
out vec2 v_uv;
void main() {
    vec2 p = POS[gl_VertexID];
    v_uv = p * 0.5 + 0.5;
    gl_Position = vec4(p, 0.0, 1.0);
}
"#
    }
}

/// Returns the GLSL fragment shader source for GPU color grading, chroma key, crop/mask & A/B split.
pub fn fragment_shader_source() -> &'static str {
    let header = if cfg!(target_arch = "wasm32") {
        "#version 300 es\nprecision highp float;\n"
    } else {
        "#version 330 core\n"
    };
    if cfg!(target_arch = "wasm32") {
        concat!(
            "#version 300 es\nprecision highp float;\n",
            r#"in vec2 v_uv;
out vec4 frag_color;
uniform sampler2D u_tex;
uniform float u_brightness;
uniform float u_contrast;
uniform float u_exposure;
uniform float u_gamma;
uniform float u_saturation;
uniform vec3 u_lift;
uniform vec3 u_gain;
uniform float u_vignette;
uniform float u_grayscale;
uniform float u_sepia;
uniform float u_invert;
uniform float u_opacity;
uniform int u_chroma_enabled;
uniform vec3 u_chroma_rgb;
uniform float u_chroma_sim;
uniform float u_chroma_smooth;
uniform float u_chroma_spill;
uniform vec4 u_crop;
uniform int u_mask_mode;
uniform vec4 u_mask_rect;
uniform float u_mask_feather;
uniform int u_mask_invert;
uniform float u_ab_split;

vec2 rgb_to_cbcr(vec3 c) {
    float cb = -0.168736 * c.r - 0.331264 * c.g + 0.5 * c.b;
    float cr =  0.5      * c.r - 0.418688 * c.g - 0.081312 * c.b;
    return vec2(cb, cr);
}

void main() {
    vec4 raw = texture(u_tex, v_uv);
    if (u_ab_split >= 0.0 && v_uv.x < u_ab_split) {
        frag_color = raw;
        return;
    }
    vec3 rgb = raw.rgb;
    float a = raw.a * u_opacity;

    if (v_uv.x < u_crop.x || v_uv.x > u_crop.y || v_uv.y < u_crop.z || v_uv.y > u_crop.w) {
        a = 0.0;
    }
    if (u_mask_mode == 1) {
        vec2 d = abs(v_uv - u_mask_rect.xy) - u_mask_rect.zw;
        float sdf = max(d.x, d.y);
        float m = 1.0 - smoothstep(-max(u_mask_feather, 0.0001), max(u_mask_feather, 0.0001), sdf);
        a *= (u_mask_invert != 0) ? (1.0 - m) : m;
    } else if (u_mask_mode == 2) {
        vec2 q = (v_uv - u_mask_rect.xy) / max(u_mask_rect.zw, vec2(0.001));
        float sdf = length(q) - 1.0;
        float f = max(u_mask_feather * 2.0, 0.0001);
        float m = 1.0 - smoothstep(-f, f, sdf);
        a *= (u_mask_invert != 0) ? (1.0 - m) : m;
    }
    if (u_chroma_enabled != 0) {
        float dist = length(rgb_to_cbcr(rgb) - rgb_to_cbcr(u_chroma_rgb));
        float k = smoothstep(u_chroma_sim, u_chroma_sim + max(u_chroma_smooth, 0.001), dist);
        a *= k;
        if (u_chroma_spill > 0.01) {
            float luma = dot(rgb, vec3(0.299, 0.587, 0.114));
            rgb = mix(rgb, vec3(luma), (1.0 - k) * u_chroma_spill);
        }
    }

    rgb = rgb * exp2(u_exposure);
    rgb = rgb * u_gain + u_lift;
    rgb = (rgb - 0.5) * u_contrast + 0.5 + u_brightness;
    rgb = pow(max(rgb, vec3(0.0)), vec3(1.0 / max(u_gamma, 0.05)));
    float luma = dot(rgb, vec3(0.299, 0.587, 0.114));
    rgb = mix(vec3(luma), rgb, u_saturation);
    if (u_grayscale > 0.001) {
        rgb = mix(rgb, vec3(luma), u_grayscale);
    }
    if (u_sepia > 0.001) {
        vec3 sep = vec3(
            dot(rgb, vec3(0.393, 0.769, 0.189)),
            dot(rgb, vec3(0.349, 0.686, 0.168)),
            dot(rgb, vec3(0.272, 0.534, 0.131))
        );
        rgb = mix(rgb, sep, u_sepia);
    }
    if (u_invert > 0.001) {
        rgb = mix(rgb, 1.0 - rgb, u_invert);
    }
    if (u_vignette > 0.001) {
        float dist = length((v_uv - 0.5) * 2.0);
        rgb *= clamp(1.0 - u_vignette * dist * dist * 0.5, 0.0, 1.0);
    }
    frag_color = vec4(clamp(rgb, 0.0, 1.0), clamp(a, 0.0, 1.0));
}
"#
        )
    } else {
        let _ = header;
        concat!(
            "#version 330 core\n",
            r#"in vec2 v_uv;
out vec4 frag_color;
uniform sampler2D u_tex;
uniform float u_brightness;
uniform float u_contrast;
uniform float u_exposure;
uniform float u_gamma;
uniform float u_saturation;
uniform vec3 u_lift;
uniform vec3 u_gain;
uniform float u_vignette;
uniform float u_grayscale;
uniform float u_sepia;
uniform float u_invert;
uniform float u_opacity;
uniform int u_chroma_enabled;
uniform vec3 u_chroma_rgb;
uniform float u_chroma_sim;
uniform float u_chroma_smooth;
uniform float u_chroma_spill;
uniform vec4 u_crop;
uniform int u_mask_mode;
uniform vec4 u_mask_rect;
uniform float u_mask_feather;
uniform int u_mask_invert;
uniform float u_ab_split;

vec2 rgb_to_cbcr(vec3 c) {
    float cb = -0.168736 * c.r - 0.331264 * c.g + 0.5 * c.b;
    float cr =  0.5      * c.r - 0.418688 * c.g - 0.081312 * c.b;
    return vec2(cb, cr);
}

void main() {
    vec4 raw = texture(u_tex, v_uv);
    if (u_ab_split >= 0.0 && v_uv.x < u_ab_split) {
        frag_color = raw;
        return;
    }
    vec3 rgb = raw.rgb;
    float a = raw.a * u_opacity;

    if (v_uv.x < u_crop.x || v_uv.x > u_crop.y || v_uv.y < u_crop.z || v_uv.y > u_crop.w) {
        a = 0.0;
    }
    if (u_mask_mode == 1) {
        vec2 d = abs(v_uv - u_mask_rect.xy) - u_mask_rect.zw;
        float sdf = max(d.x, d.y);
        float m = 1.0 - smoothstep(-max(u_mask_feather, 0.0001), max(u_mask_feather, 0.0001), sdf);
        a *= (u_mask_invert != 0) ? (1.0 - m) : m;
    } else if (u_mask_mode == 2) {
        vec2 q = (v_uv - u_mask_rect.xy) / max(u_mask_rect.zw, vec2(0.001));
        float sdf = length(q) - 1.0;
        float f = max(u_mask_feather * 2.0, 0.0001);
        float m = 1.0 - smoothstep(-f, f, sdf);
        a *= (u_mask_invert != 0) ? (1.0 - m) : m;
    }
    if (u_chroma_enabled != 0) {
        float dist = length(rgb_to_cbcr(rgb) - rgb_to_cbcr(u_chroma_rgb));
        float k = smoothstep(u_chroma_sim, u_chroma_sim + max(u_chroma_smooth, 0.001), dist);
        a *= k;
        if (u_chroma_spill > 0.01) {
            float luma = dot(rgb, vec3(0.299, 0.587, 0.114));
            rgb = mix(rgb, vec3(luma), (1.0 - k) * u_chroma_spill);
        }
    }

    rgb = rgb * exp2(u_exposure);
    rgb = rgb * u_gain + u_lift;
    rgb = (rgb - 0.5) * u_contrast + 0.5 + u_brightness;
    rgb = pow(max(rgb, vec3(0.0)), vec3(1.0 / max(u_gamma, 0.05)));
    float luma = dot(rgb, vec3(0.299, 0.587, 0.114));
    rgb = mix(vec3(luma), rgb, u_saturation);
    if (u_grayscale > 0.001) {
        rgb = mix(rgb, vec3(luma), u_grayscale);
    }
    if (u_sepia > 0.001) {
        vec3 sep = vec3(
            dot(rgb, vec3(0.393, 0.769, 0.189)),
            dot(rgb, vec3(0.349, 0.686, 0.168)),
            dot(rgb, vec3(0.272, 0.534, 0.131))
        );
        rgb = mix(rgb, sep, u_sepia);
    }
    if (u_invert > 0.001) {
        rgb = mix(rgb, 1.0 - rgb, u_invert);
    }
    if (u_vignette > 0.001) {
        float dist = length((v_uv - 0.5) * 2.0);
        rgb *= clamp(1.0 - u_vignette * dist * dist * 0.5, 0.0, 1.0);
    }
    frag_color = vec4(clamp(rgb, 0.0, 1.0), clamp(a, 0.0, 1.0));
}
"#
        )
    }
}

/// Manages OpenGL 3.3 / WebGL2 shader program, FBO, and scratch textures for GPU frame grading.
pub struct GpuCompositor {
    program: Option<glow::Program>,
    vao: Option<glow::VertexArray>,
    fbo: Option<glow::Framebuffer>,
    src_tex: Option<glow::Texture>,
    dst_tex: Option<glow::Texture>,
    alloc_dims: (u32, u32),
    pub status: GpuCompositorStatus,
    pub enabled: bool,
    pub frames_processed_gpu: u64,
}

impl Default for GpuCompositor {
    fn default() -> Self {
        Self::new()
    }
}

impl GpuCompositor {
    pub fn new() -> Self {
        Self {
            program: None,
            vao: None,
            fbo: None,
            src_tex: None,
            dst_tex: None,
            alloc_dims: (0, 0),
            status: GpuCompositorStatus::FallbackCpu {
                reason: "Awaiting GL context".to_string(),
            },
            enabled: true,
            frames_processed_gpu: 0,
        }
    }

    /// Lazily initializes shaders & GL objects on the active `glow::Context`.
    pub fn ensure_initialized(&mut self, gl: &glow::Context) -> bool {
        if self.program.is_some() {
            return true;
        }
        unsafe {
            let renderer = gl.get_parameter_string(glow::RENDERER);
            let vs = match gl.create_shader(glow::VERTEX_SHADER) {
                Ok(s) => s,
                Err(e) => {
                    self.status = GpuCompositorStatus::FallbackCpu { reason: e };
                    return false;
                }
            };
            gl.shader_source(vs, vertex_shader_source());
            gl.compile_shader(vs);
            if !gl.get_shader_compile_status(vs) {
                let log = gl.get_shader_info_log(vs);
                gl.delete_shader(vs);
                self.status = GpuCompositorStatus::FallbackCpu {
                    reason: format!("VS compile error: {log}"),
                };
                return false;
            }

            let fs = match gl.create_shader(glow::FRAGMENT_SHADER) {
                Ok(s) => s,
                Err(e) => {
                    gl.delete_shader(vs);
                    self.status = GpuCompositorStatus::FallbackCpu { reason: e };
                    return false;
                }
            };
            gl.shader_source(fs, fragment_shader_source());
            gl.compile_shader(fs);
            if !gl.get_shader_compile_status(fs) {
                let log = gl.get_shader_info_log(fs);
                gl.delete_shader(vs);
                gl.delete_shader(fs);
                self.status = GpuCompositorStatus::FallbackCpu {
                    reason: format!("FS compile error: {log}"),
                };
                return false;
            }

            let prog = match gl.create_program() {
                Ok(p) => p,
                Err(e) => {
                    gl.delete_shader(vs);
                    gl.delete_shader(fs);
                    self.status = GpuCompositorStatus::FallbackCpu { reason: e };
                    return false;
                }
            };
            gl.attach_shader(prog, vs);
            gl.attach_shader(prog, fs);
            gl.link_program(prog);
            gl.delete_shader(vs);
            gl.delete_shader(fs);
            if !gl.get_program_link_status(prog) {
                let log = gl.get_program_info_log(prog);
                gl.delete_program(prog);
                self.status = GpuCompositorStatus::FallbackCpu {
                    reason: format!("Program link error: {log}"),
                };
                return false;
            }

            let vao = gl.create_vertex_array().ok();
            let fbo = gl.create_framebuffer().ok();
            let src_tex = gl.create_texture().ok();
            let dst_tex = gl.create_texture().ok();
            if vao.is_none() || fbo.is_none() || src_tex.is_none() || dst_tex.is_none() {
                gl.delete_program(prog);
                self.status = GpuCompositorStatus::FallbackCpu {
                    reason: "Failed to allocate GL objects".to_string(),
                };
                return false;
            }

            self.program = Some(prog);
            self.vao = vao;
            self.fbo = fbo;
            self.src_tex = src_tex;
            self.dst_tex = dst_tex;
            self.status = GpuCompositorStatus::Available { renderer };
            true
        }
    }

    /// Runs the GPU fragment shader on `src` using `uniforms` and reads back the graded RGBA8 frame.
    /// Returns `None` if GPU is disabled or unavailable so the caller seamlessly falls back to CPU.
    pub fn process_frame_gpu(
        &mut self,
        gl: &glow::Context,
        src: &RgbaFrame,
        uniforms: &GpuGradeUniforms,
    ) -> Option<RgbaFrame> {
        if !self.enabled || src.width == 0 || src.height == 0 {
            return None;
        }
        if !self.ensure_initialized(gl) {
            return None;
        }
        let (prog, vao, fbo, src_tex, dst_tex) = (
            self.program?,
            self.vao?,
            self.fbo?,
            self.src_tex?,
            self.dst_tex?,
        );
        let w = src.width as i32;
        let h = src.height as i32;

        unsafe {
            // Save minimal GL state touched by our offscreen pass
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(src_tex));
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                w,
                h,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(Some(&src.data)),
            );

            gl.bind_texture(glow::TEXTURE_2D, Some(dst_tex));
            if self.alloc_dims != (src.width, src.height) {
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
                gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
                gl.tex_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    glow::RGBA8 as i32,
                    w,
                    h,
                    0,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(None),
                );
                self.alloc_dims = (src.width, src.height);
            }

            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(dst_tex),
                0,
            );
            if gl.check_framebuffer_status(glow::FRAMEBUFFER) != glow::FRAMEBUFFER_COMPLETE {
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
                return None;
            }

            gl.viewport(0, 0, w, h);
            gl.disable(glow::BLEND);
            gl.disable(glow::SCISSOR_TEST);
            gl.use_program(Some(prog));
            gl.bind_texture(glow::TEXTURE_2D, Some(src_tex));

            if let Some(loc) = gl.get_uniform_location(prog, "u_tex") {
                gl.uniform_1_i32(Some(&loc), 0);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_brightness") {
                gl.uniform_1_f32(Some(&loc), uniforms.brightness);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_contrast") {
                gl.uniform_1_f32(Some(&loc), uniforms.contrast);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_exposure") {
                gl.uniform_1_f32(Some(&loc), uniforms.exposure);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_gamma") {
                gl.uniform_1_f32(Some(&loc), uniforms.gamma);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_saturation") {
                gl.uniform_1_f32(Some(&loc), uniforms.saturation);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_lift") {
                gl.uniform_3_f32_slice(Some(&loc), &uniforms.lift);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_gain") {
                gl.uniform_3_f32_slice(Some(&loc), &uniforms.gain);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_vignette") {
                gl.uniform_1_f32(Some(&loc), uniforms.vignette);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_grayscale") {
                gl.uniform_1_f32(Some(&loc), uniforms.grayscale);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_sepia") {
                gl.uniform_1_f32(Some(&loc), uniforms.sepia);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_invert") {
                gl.uniform_1_f32(Some(&loc), uniforms.invert);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_opacity") {
                gl.uniform_1_f32(Some(&loc), uniforms.opacity);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_chroma_enabled") {
                gl.uniform_1_i32(Some(&loc), i32::from(uniforms.chroma_enabled));
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_chroma_rgb") {
                gl.uniform_3_f32_slice(Some(&loc), &uniforms.chroma_key_rgb);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_chroma_sim") {
                gl.uniform_1_f32(Some(&loc), uniforms.chroma_similarity);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_chroma_smooth") {
                gl.uniform_1_f32(Some(&loc), uniforms.chroma_smoothness);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_chroma_spill") {
                gl.uniform_1_f32(Some(&loc), uniforms.chroma_spill);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_crop") {
                gl.uniform_4_f32_slice(Some(&loc), &uniforms.crop_lrtb);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_mask_mode") {
                gl.uniform_1_i32(Some(&loc), uniforms.mask_mode);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_mask_rect") {
                gl.uniform_4_f32_slice(Some(&loc), &uniforms.mask_rect);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_mask_feather") {
                gl.uniform_1_f32(Some(&loc), uniforms.mask_feather);
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_mask_invert") {
                gl.uniform_1_i32(Some(&loc), i32::from(uniforms.mask_invert));
            }
            if let Some(loc) = gl.get_uniform_location(prog, "u_ab_split") {
                gl.uniform_1_f32(Some(&loc), uniforms.ab_split_x);
            }

            gl.bind_vertex_array(Some(vao));
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);

            let mut out_bytes = vec![0u8; (src.width as usize) * (src.height as usize) * 4];
            gl.read_pixels(
                0,
                0,
                w,
                h,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelPackData::Slice(Some(&mut out_bytes)),
            );

            gl.bind_vertex_array(None);
            gl.use_program(None);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.bind_texture(glow::TEXTURE_2D, None);

            self.frames_processed_gpu += 1;
            Some(RgbaFrame {
                width: src.width,
                height: src.height,
                data: out_bytes,
            })
        }
    }

    pub fn destroy(&mut self, gl: &glow::Context) {
        unsafe {
            if let Some(p) = self.program.take() {
                gl.delete_program(p);
            }
            if let Some(v) = self.vao.take() {
                gl.delete_vertex_array(v);
            }
            if let Some(f) = self.fbo.take() {
                gl.delete_framebuffer(f);
            }
            if let Some(t) = self.src_tex.take() {
                gl.delete_texture(t);
            }
            if let Some(t) = self.dst_tex.take() {
                gl.delete_texture(t);
            }
        }
    }
}
