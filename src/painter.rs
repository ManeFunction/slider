//! Draws the preview with OpenGL: photos as textures, so scrolling stays
//! smooth, and mpv's on-screen text over them.

use std::error::Error;

use glow::HasContext;
use glutin::display::{Display, GlDisplay};

use crate::collage::{BACKGROUND, Tile};
use crate::menu::Rect;

pub type Texture = glow::Texture;

/// Red, green, blue and opacity, 0 to 1.
pub type Color = [f32; 4];

const VERTEX: &str = "#version 150
uniform vec4 place;
uniform vec2 screen;
out vec2 at;
void main() {
    vec2 corner = vec2(gl_VertexID & 1, gl_VertexID >> 1);
    at = corner * place.zw;
    vec2 p = (place.xy + at) / screen;
    gl_Position = vec4(p.x * 2.0 - 1.0, 1.0 - p.y * 2.0, 0.0, 1.0);
}";

/// The output has its colour multiplied by the opacity, as mpv's has.
const FRAGMENT: &str = "#version 150
uniform vec4 place;
uniform int kind;
uniform vec4 color;
uniform float radius;
uniform float line;
uniform sampler2D image;
in vec2 at;
out vec4 result;

// How far a point is outside of the rounded box.
float outside() {
    vec2 q = abs(at - place.zw / 2.0) - place.zw / 2.0 + radius;
    return length(max(q, 0.0)) + min(max(q.x, q.y), 0.0) - radius;
}

float to_segment(vec2 p, vec2 a, vec2 b) {
    vec2 ab = b - a;
    return length(p - a - ab * clamp(dot(p - a, ab) / dot(ab, ab), 0.0, 1.0));
}

void main() {
    vec4 c = color;
    float shown = clamp(0.5 - outside(), 0.0, 1.0);
    if (kind == 1) {
        c.rgb = texture(image, at / place.zw).rgb;
    } else if (kind == 2) {
        shown *= clamp(0.5 + outside() + line, 0.0, 1.0);
    } else if (kind == 3) {
        vec2 p = at / place.zw;
        vec2 low = vec2(0.44, 0.68);
        float d = min(to_segment(p, vec2(0.28, 0.52), low), to_segment(p, low, vec2(0.73, 0.35)));
        shown = clamp(0.5 - (d * place.z - line / 2.0), 0.0, 1.0);
    } else if (kind == 4) {
        result = texture(image, at / place.zw);
        return;
    }
    float a = c.a * shown;
    result = vec4(c.rgb * a, a);
}";

/// What the fragment shader draws.
#[derive(Clone, Copy)]
enum Kind {
    Fill = 0,
    Photo = 1,
    Ring = 2,
    Check = 3,
    /// A whole picture that has its own opacity.
    Layer = 4,
}

type Uniform = Option<glow::UniformLocation>;

pub struct Painter {
    gl: glow::Context,
    program: glow::Program,
    vertices: glow::VertexArray,
    /// mpv's text is drawn here first.
    layer: (glow::Framebuffer, Texture),
    layer_size: (i32, i32),
    place: Uniform,
    screen: Uniform,
    kind: Uniform,
    color: Uniform,
    radius: Uniform,
    line: Uniform,
}

impl Painter {
    /// The window's GL context must be current, here and in all the methods.
    pub fn new(display: &Display) -> Result<Self, Box<dyn Error>> {
        unsafe {
            let gl =
                glow::Context::from_loader_function_cstr(|name| display.get_proc_address(name));
            let program = gl.create_program()?;
            for (stage, source) in [
                (glow::VERTEX_SHADER, VERTEX),
                (glow::FRAGMENT_SHADER, FRAGMENT),
            ] {
                let shader = gl.create_shader(stage)?;
                gl.shader_source(shader, source);
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    return Err(gl.get_shader_info_log(shader).into());
                }
                gl.attach_shader(program, shader);
                gl.delete_shader(shader);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                return Err(gl.get_program_info_log(program).into());
            }
            let uniform = |name| gl.get_uniform_location(program, name);
            Ok(Self {
                place: uniform("place"),
                screen: uniform("screen"),
                kind: uniform("kind"),
                color: uniform("color"),
                radius: uniform("radius"),
                line: uniform("line"),
                vertices: gl.create_vertex_array()?,
                layer: (gl.create_framebuffer()?, gl.create_texture()?),
                layer_size: (0, 0),
                program,
                gl,
            })
        }
    }

    /// Fills the bound texture; `None` leaves it undefined.
    unsafe fn fill_texture(&self, (w, h): (i32, i32), format: u32, pixels: Option<&[u8]>) {
        let gl = &self.gl;
        unsafe {
            for (key, value) in [
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, key, value as i32);
            }
            let inner = if format == glow::RGB {
                glow::RGB8
            } else {
                glow::RGBA8
            };
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 1);
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                inner as i32,
                w,
                h,
                0,
                format,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(pixels),
            );
            gl.pixel_store_i32(glow::UNPACK_ALIGNMENT, 4);
        }
    }

    pub fn upload(&self, tile: &Tile) -> Option<Texture> {
        unsafe {
            let texture = self.gl.create_texture().ok()?;
            self.gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            let size = (tile.w as i32, tile.h() as i32);
            self.fill_texture(size, glow::RGB, Some(&tile.rgb));
            self.gl.bind_texture(glow::TEXTURE_2D, None);
            Some(texture)
        }
    }

    pub fn delete(&self, texture: Texture) {
        unsafe { self.gl.delete_texture(texture) }
    }

    /// Lets `draw` fill the text layer: it gets the number of a framebuffer,
    /// and the first row has to be the top one.
    pub fn fill_layer(&mut self, size: (i32, i32), draw: impl FnOnce(i32)) {
        let (framebuffer, texture) = self.layer;
        if self.layer_size != size {
            self.layer_size = size;
            unsafe {
                let gl = &self.gl;
                gl.bind_texture(glow::TEXTURE_2D, Some(texture));
                self.fill_texture(size, glow::RGBA, None);
                gl.bind_texture(glow::TEXTURE_2D, None);
                gl.bind_framebuffer(glow::FRAMEBUFFER, Some(framebuffer));
                gl.framebuffer_texture_2d(
                    glow::FRAMEBUFFER,
                    glow::COLOR_ATTACHMENT0,
                    glow::TEXTURE_2D,
                    Some(texture),
                    0,
                );
                gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            }
        }
        draw(framebuffer.0.get() as i32);
    }

    /// Draws a frame: what `content` draws, and the text layer over it. mpv
    /// gets GL back in the state it expects.
    pub fn frame(&self, (w, h): (i32, i32), content: impl FnOnce(&Painter)) {
        let gl = &self.gl;
        let [r, g, b] = BACKGROUND.map(|c| f32::from(c) / 255.0);
        unsafe {
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.viewport(0, 0, w, h);
            gl.clear_color(r, g, b, 1.0);
            gl.clear(glow::COLOR_BUFFER_BIT);
            gl.enable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ONE_MINUS_SRC_ALPHA);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_vertex_array(Some(self.vertices));
            gl.use_program(Some(self.program));
            gl.uniform_2_f32(self.screen.as_ref(), w as f32, h as f32);
        }
        content(self);
        let all = Rect {
            x: 0.0,
            y: 0.0,
            w: f64::from(w),
            h: f64::from(h),
        };
        unsafe { gl.bind_texture(glow::TEXTURE_2D, Some(self.layer.1)) };
        self.draw(Kind::Layer, all, [0.0; 4], 0.0, 0.0);
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.use_program(None);
            gl.bind_vertex_array(None);
            gl.disable(glow::BLEND);
            gl.blend_func(glow::ONE, glow::ZERO);
            gl.clear_color(0.0, 0.0, 0.0, 0.0);
        }
    }

    fn draw(&self, kind: Kind, r: Rect, color: Color, radius: f64, line: f64) {
        let gl = &self.gl;
        let [red, green, blue, opacity] = color;
        let radius = radius.min(r.w / 2.0).min(r.h / 2.0);
        unsafe {
            gl.uniform_1_i32(self.kind.as_ref(), kind as i32);
            gl.uniform_4_f32(
                self.place.as_ref(),
                r.x as f32,
                r.y as f32,
                r.w as f32,
                r.h as f32,
            );
            gl.uniform_4_f32(self.color.as_ref(), red, green, blue, opacity);
            gl.uniform_1_f32(self.radius.as_ref(), radius as f32);
            gl.uniform_1_f32(self.line.as_ref(), line as f32);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
        }
    }

    /// A box with rounded corners.
    pub fn fill(&self, r: Rect, radius: f64, color: Color) {
        self.draw(Kind::Fill, r, color, radius, 0.0);
    }

    /// The outline of such a box, `line` wide and inside of it.
    pub fn ring(&self, r: Rect, radius: f64, line: f64, color: Color) {
        self.draw(Kind::Ring, r, color, radius, line);
    }

    /// A check mark in a square.
    pub fn check(&self, r: Rect, line: f64, color: Color) {
        self.draw(Kind::Check, r, color, 0.0, line);
    }

    pub fn photo(&self, texture: Texture, r: Rect, radius: f64, opacity: f32) {
        unsafe { self.gl.bind_texture(glow::TEXTURE_2D, Some(texture)) };
        self.draw(Kind::Photo, r, [0.0, 0.0, 0.0, opacity], radius, 0.0);
    }
}
