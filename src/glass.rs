//! Frosted glass: a surface that blurs and bends what has been painted under it.

use crate::style::{EDGE, PANE};
use eframe::egui::{self, Color32, Rect, Shape, Stroke, StrokeKind};
use eframe::egui_glow::CallbackFn;
use eframe::glow::{self, HasContext};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

/// Copied around the surface, in points, so its edges have something to blur.
const MARGIN: f32 = 24.0;
/// The copy, then halves of it down to an eighth.
const LEVELS: usize = 4;

const CORNERS: &str = "#version 330
out vec2 at;
void main() {
    vec2 p = vec2((gl_VertexID << 1) & 2, gl_VertexID & 2);
    at = p;
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}";

const BLUR: &str = "#version 330
in vec2 at;
out vec4 color;
uniform sampler2D from;
void main() {
    vec2 step = 1.0 / vec2(textureSize(from, 0));
    vec3 sum = texture(from, at).rgb * 4.0;
    for (int i = 0; i < 4; i++) {
        vec2 side = vec2(i % 2 * 2 - 1, i / 2 * 2 - 1);
        sum += texture(from, at + side * step).rgb * 2.0;
        sum += texture(from, at + (i < 2 ? vec2(side.x, 0.0) : vec2(0.0, side.x)) * step * 2.0).rgb;
    }
    color = vec4(sum / 16.0, 1.0);
}";

const SURFACE: &str = "#version 330
out vec4 color;
uniform sampler2D from;
uniform vec4 copied;
uniform vec4 surface;
uniform vec4 tint;
uniform float radius;
uniform float points;
void main() {
    vec2 size = surface.zw * 0.5;
    vec2 p = gl_FragCoord.xy - surface.xy - size;
    vec2 q = abs(p) - size + radius;
    float inside = -(length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - radius);
    float shape = clamp(inside + 0.5, 0.0, 1.0);
    vec2 out_ = q.x > 0.0 && q.y > 0.0 ? normalize(q) : (q.x > q.y ? vec2(1.0, 0.0) : vec2(0.0, 1.0));
    out_ *= sign(p);
    // Thick edges bend the light, as a lens does.
    float rim = 1.0 - clamp(inside / (14.0 * points), 0.0, 1.0);
    vec2 bent = gl_FragCoord.xy - out_ * rim * rim * 16.0 * points;
    vec3 under = texture(from, (bent - copied.xy) / copied.zw).rgb;
    vec3 glass = mix(under, tint.rgb, tint.a);
    float line = 1.0 - smoothstep(0.5 * points, 1.5 * points, inside);
    float light = 0.09 + 0.16 * max(dot(out_, normalize(vec2(-0.4, 1.0))), 0.0);
    color = vec4((glass + light * line + 0.03 * rim * rim) * shape, shape);
}";

pub struct Glass {
    blur: glow::Program,
    surface: glow::Program,
    corners: glow::VertexArray,
    target: glow::Framebuffer,
    levels: [glow::Texture; LEVELS],
    /// Width and height of the copy the levels were last made for.
    size: AtomicU64,
}

/// Prepares the shaders. Without them, or in tests, surfaces are plain.
pub fn install(ctx: &egui::Context, gl: Option<&Arc<glow::Context>>) {
    // SAFETY: eframe calls this with its context current.
    let glass = gl.and_then(|gl| unsafe { Glass::new(gl) }.ok());
    if let Some(glass) = glass {
        ctx.data_mut(|d| d.insert_temp(egui::Id::NULL, Arc::new(glass)));
    }
}

/// A surface to paint before what goes on it.
pub fn surface(ctx: &egui::Context, rect: Rect, radius: f32) -> Shape {
    let Some(glass) = ctx.data(|d| d.get_temp::<Arc<Glass>>(egui::Id::NULL)) else {
        let edge = Stroke::new(1.0, EDGE);
        return egui::epaint::RectShape::new(rect, radius, PANE, edge, StrokeKind::Inside).into();
    };
    let paint = CallbackFn::new(move |info, painter| {
        // SAFETY: egui_glow calls this with its context current, and sets its state again afterwards.
        unsafe { glass.paint(painter.gl(), &info, radius) }
    });
    egui::PaintCallback {
        rect,
        callback: Arc::new(paint),
    }
    .into()
}

impl Glass {
    unsafe fn new(gl: &glow::Context) -> Result<Self, String> {
        unsafe {
            let mut levels = Vec::new();
            for _ in 0..LEVELS {
                levels.push(gl.create_texture()?);
            }
            Ok(Self {
                blur: program(gl, BLUR)?,
                surface: program(gl, SURFACE)?,
                corners: gl.create_vertex_array()?,
                target: gl.create_framebuffer()?,
                levels: levels.try_into().map_err(|_| "levels")?,
                size: AtomicU64::new(0),
            })
        }
    }

    unsafe fn paint(&self, gl: &glow::Context, info: &egui::PaintCallbackInfo, radius: f32) {
        let points = info.pixels_per_point;
        let [width, height] = info.screen_size_px.map(|n| n as i32);
        let at = info.viewport_in_pixels();
        let margin = (MARGIN * points) as i32;
        let left = (at.left_px - margin).max(0);
        let bottom = (at.from_bottom_px - margin).max(0);
        let w = (at.left_px + at.width_px + margin).min(width) - left;
        let h = (at.from_bottom_px + at.height_px + margin).min(height) - bottom;
        if w < 16 || h < 16 {
            return;
        }
        unsafe {
            let window = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::BLEND);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_vertex_array(Some(self.corners));
            // Making them anew each frame costs the driver memory.
            let size = w as u64 * (1 << 32) + h as u64;
            if self.size.swap(size, Ordering::Relaxed) != size {
                for (i, level) in self.levels.iter().enumerate() {
                    gl.bind_texture(glow::TEXTURE_2D, Some(*level));
                    gl.tex_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        glow::RGBA8 as i32,
                        w >> i,
                        h >> i,
                        0,
                        glow::RGBA,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(None),
                    );
                    for (name, value) in [
                        (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                        (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                        (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                        (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
                    ] {
                        gl.tex_parameter_i32(glow::TEXTURE_2D, name, value as i32);
                    }
                }
            }
            gl.bind_texture(glow::TEXTURE_2D, Some(self.levels[0]));
            gl.copy_tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, left, bottom, w, h);

            gl.use_program(Some(self.blur));
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(self.target));
            for (from, to) in [(0, 1), (1, 2), (2, 3), (3, 2), (2, 1)] {
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(self.levels[to]),
                    0,
                );
                gl.viewport(0, 0, w >> to, h >> to);
                gl.bind_texture(glow::TEXTURE_2D, Some(self.levels[from]));
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
            }

            gl.bind_framebuffer(glow::FRAMEBUFFER, window);
            gl.bind_texture(glow::TEXTURE_2D, Some(self.levels[1]));
            gl.enable(glow::SCISSOR_TEST);
            gl.enable(glow::BLEND);
            gl.viewport(at.left_px, at.from_bottom_px, at.width_px, at.height_px);
            gl.use_program(Some(self.surface));
            let uniform = |name| gl.get_uniform_location(self.surface, name);
            let four = |name, v: [f32; 4]| gl.uniform_4_f32_slice(uniform(name).as_ref(), &v);
            four("copied", [left, bottom, w, h].map(|n| n as f32));
            let place = [at.left_px, at.from_bottom_px, at.width_px, at.height_px];
            four("surface", place.map(|n| n as f32));
            let [r, g, b, _] = PANE.to_normalized_gamma_f32();
            four("tint", [r, g, b, 0.62]);
            gl.uniform_1_f32(uniform("radius").as_ref(), radius * points);
            gl.uniform_1_f32(uniform("points").as_ref(), points);
            gl.draw_arrays(glow::TRIANGLES, 0, 3);
        }
    }
}

unsafe fn program(gl: &glow::Context, fragment: &str) -> Result<glow::Program, String> {
    unsafe {
        let program = gl.create_program()?;
        for (kind, source) in [
            (glow::VERTEX_SHADER, CORNERS),
            (glow::FRAGMENT_SHADER, fragment),
        ] {
            let shader = gl.create_shader(kind)?;
            gl.shader_source(shader, source);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                return Err(gl.get_shader_info_log(shader));
            }
            gl.attach_shader(program, shader);
            gl.delete_shader(shader);
        }
        gl.link_program(program);
        if !gl.get_program_link_status(program) {
            return Err(gl.get_program_info_log(program));
        }
        Ok(program)
    }
}

/// The page: dark, with soft light rising from below for the glass to catch.
pub fn backdrop(painter: &egui::Painter, rect: Rect, page: Color32) {
    painter.rect_filled(rect, 0, page);
    let size = rect.size().max_elem();
    for (across, [r, g, b]) in [(0.22, [70, 92, 190]), (0.86, [198, 97, 63])] {
        let middle = egui::pos2(
            rect.left() + rect.width() * across,
            rect.bottom() + size * 0.12,
        );
        let mut mesh = egui::Mesh::default();
        const RINGS: u32 = 10;
        const SPOKES: u32 = 48;
        for ring in 0..=RINGS {
            let far = ring as f32 / RINGS as f32;
            let strength = 0.15 * (1.0 - far * far).powi(2);
            let color = Color32::from_rgb(r, g, b).gamma_multiply(strength);
            for spoke in 0..SPOKES {
                let angle = spoke as f32 / SPOKES as f32 * std::f32::consts::TAU;
                let to = egui::vec2(angle.cos(), angle.sin() * 0.7) * far * size * 0.55;
                mesh.colored_vertex(middle + to, color);
                if ring > 0 {
                    let next = (spoke + 1) % SPOKES;
                    let (inner, outer) = ((ring - 1) * SPOKES, ring * SPOKES);
                    mesh.add_triangle(inner + spoke, outer + spoke, outer + next);
                    mesh.add_triangle(inner + spoke, outer + next, inner + next);
                }
            }
        }
        painter.add(mesh);
    }
}
