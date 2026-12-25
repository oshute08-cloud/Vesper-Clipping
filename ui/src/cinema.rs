//! The current clip frame as ordinary app textures: sharp for the picture and
//! diffused for the glass above it. Created and used on eframe's GL thread.
use eframe::{
    egui::*,
    glow::{self, HasContext, PixelUnpackData},
};
use std::sync::Arc;

/// Reduced sizes for the diffusion pass. Upsampling twice hides the grid.
const SOFT: [(i32, i32); 3] = [(60, 34), (120, 68), (240, 136)];

#[derive(Clone, Copy)]
pub struct Picture {
    pub sharp: TextureId,
    pub soft: TextureId,
    pub size: Vec2,
}

pub struct Screen {
    gl: Arc<glow::Context>,
    sharp: glow::Texture,
    soft: [glow::Texture; 3],
    buffers: [glow::Framebuffer; 2],
    ids: [TextureId; 2],
    /// The last picture of a piece, while the next one blends in.
    held: glow::Texture,
    held_id: TextureId,
    held_size: (i32, i32),
    format: i32,
    size: (i32, i32),
    /// Applies a colour grade. Made when Studio first needs one.
    press: Option<Press>,
    broken: bool,
    /// Keep a copy of each frame from before its grade.
    pub editing: bool,
}
/// Draws the ungraded frame through a 3D table.
struct Press {
    program: glow::Program,
    vao: glow::VertexArray,
    /// The frame as recorded, and its size.
    raw: glow::Texture,
    size: (i32, i32),
    table: glow::Texture,
    version: u64,
    active: bool,
}
const VERTEX: &str = "void main() {
    vec2 p = vec2(gl_VertexID == 1 ? 3. : -1., gl_VertexID == 2 ? 3. : -1.);
    gl_Position = vec4(p, 0., 1.);
}";
const FRAGMENT: &str = "uniform sampler2D raw;
uniform sampler3D table;
out vec4 color;
void main() {
    vec3 c = texelFetch(raw, ivec2(gl_FragCoord.xy), 0).rgb;
    float n = float(textureSize(table, 0).x);
    color = vec4(texture(table, (c * (n - 1.) + .5) / n).rgb, 1.);
}";
impl Press {
    fn new(gl: &glow::Context) -> Option<Self> {
        unsafe {
            let program = gl.create_program().ok()?;
            for (kind, source) in [
                (glow::VERTEX_SHADER, VERTEX),
                (glow::FRAGMENT_SHADER, FRAGMENT),
            ] {
                let shader = gl.create_shader(kind).ok()?;
                gl.shader_source(shader, &format!("#version 330\n{source}"));
                gl.compile_shader(shader);
                if !gl.get_shader_compile_status(shader) {
                    eprintln!("Grade shader: {}", gl.get_shader_info_log(shader));
                }
                gl.attach_shader(program, shader);
                gl.delete_shader(shader);
            }
            gl.link_program(program);
            if !gl.get_program_link_status(program) {
                gl.delete_program(program);
                return None;
            }
            gl.use_program(Some(program));
            for (name, unit) in [("raw", 0), ("table", 1)] {
                let at = gl.get_uniform_location(program, name);
                gl.uniform_1_i32(at.as_ref(), unit);
            }
            gl.use_program(None);
            let table = gl.create_texture().ok()?;
            gl.bind_texture(glow::TEXTURE_3D, Some(table));
            for (key, value) in [
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_R, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (glow::TEXTURE_MIN_FILTER, glow::LINEAR),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_3D, key, value as i32);
            }
            gl.bind_texture(glow::TEXTURE_3D, None);
            let raw = gl.create_texture().ok()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(raw));
            for key in [glow::TEXTURE_MAG_FILTER, glow::TEXTURE_MIN_FILTER] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, key, glow::NEAREST as i32);
            }
            gl.bind_texture(glow::TEXTURE_2D, None);
            Some(Self {
                program,
                vao: gl.create_vertex_array().ok()?,
                raw,
                size: (0, 0),
                table,
                version: 0,
                active: false,
            })
        }
    }
    fn upload(&mut self, gl: &glow::Context, table: &[[f32; 3]]) {
        let n = crate::grade::GRID as i32;
        let bytes: Vec<u8> = table
            .iter()
            .flatten()
            .flat_map(|v| v.to_ne_bytes())
            .collect();
        unsafe {
            gl.bind_texture(glow::TEXTURE_3D, Some(self.table));
            gl.tex_image_3d(
                glow::TEXTURE_3D,
                0,
                glow::RGB16F as i32,
                n,
                n,
                n,
                0,
                glow::RGB,
                glow::FLOAT,
                PixelUnpackData::Slice(Some(&bytes)),
            );
            gl.bind_texture(glow::TEXTURE_3D, None);
        }
    }
}

impl Screen {
    pub fn new(frame: &mut eframe::Frame) -> Option<Self> {
        let gl = frame.gl()?.clone();
        // Match the texture encoding which egui_glow expects.
        let srgb = gl.supported_extensions().iter().any(|e| e.contains("sRGB"));
        let format = if srgb {
            glow::SRGB8_ALPHA8
        } else {
            glow::RGBA8
        } as i32;
        let texture = |mip| unsafe {
            let t = gl.create_texture().ok()?;
            gl.bind_texture(glow::TEXTURE_2D, Some(t));
            for (key, value) in [
                (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
                (glow::TEXTURE_MAG_FILTER, glow::LINEAR),
                (
                    glow::TEXTURE_MIN_FILTER,
                    if mip {
                        glow::LINEAR_MIPMAP_LINEAR
                    } else {
                        glow::LINEAR
                    },
                ),
                (glow::TEXTURE_SWIZZLE_A, glow::ONE),
            ] {
                gl.tex_parameter_i32(glow::TEXTURE_2D, key, value as i32);
            }
            Some(t)
        };
        let sharp = texture(true)?;
        let held = texture(false)?;
        let held_id = frame.register_native_glow_texture(held);
        let soft = [texture(false)?, texture(false)?, texture(false)?];
        let buffers = unsafe { [gl.create_framebuffer().ok()?, gl.create_framebuffer().ok()?] };
        let ids = [sharp, soft[2]].map(|t| frame.register_native_glow_texture(t));
        let mut screen = Self {
            gl,
            sharp,
            soft,
            buffers,
            ids,
            held,
            held_id,
            held_size: (0, 0),
            format,
            size: (0, 0),
            press: None,
            broken: false,
            editing: false,
        };
        for (i, size) in SOFT.into_iter().enumerate() {
            screen.allocate(screen.soft[i], size);
        }
        screen.release();
        Some(screen)
    }
    pub fn gl(&self) -> &Arc<glow::Context> {
        &self.gl
    }
    fn allocate(&self, texture: glow::Texture, (w, h): (i32, i32)) {
        unsafe {
            self.gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            self.gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                self.format,
                w,
                h,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                PixelUnpackData::Slice(None),
            );
            self.gl.bind_texture(glow::TEXTURE_2D, None);
        }
    }
    /// Give the full-size texture back while no clip is open.
    pub fn release(&mut self) {
        if self.held_size != (1, 1) {
            self.held_size = (1, 1);
            self.allocate(self.held, self.held_size);
        }
        if self.size != (1, 1) {
            self.size = (1, 1);
            self.allocate(self.sharp, self.size);
            unsafe {
                self.gl.bind_texture(glow::TEXTURE_2D, Some(self.sharp));
                self.gl.generate_mipmap(glow::TEXTURE_2D);
                self.gl.bind_texture(glow::TEXTURE_2D, None);
                if let Some(press) = &mut self.press {
                    press.size = (1, 1);
                    Self::plain(&self.gl, press.raw, press.size);
                }
            }
        }
    }
    /// Storage without the sRGB flag, so shaders read the recorded values.
    fn plain(gl: &glow::Context, texture: glow::Texture, (w, h): (i32, i32)) {
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(texture));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                w,
                h,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                PixelUnpackData::Slice(None),
            );
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
    }
    /// Whether this PC could not draw grades.
    pub fn colourless(&self) -> bool {
        self.broken
    }
    /// Use this grade from now on. Changes the picture that is already shown.
    pub fn grade(&mut self, shown: &crate::grade::Shown) {
        if self.press.is_none() {
            if self.broken {
                return;
            }
            self.press = Press::new(&self.gl);
            self.broken = self.press.is_none();
        }
        let Some(press) = &mut self.press else {
            return;
        };
        if press.version == shown.version {
            return;
        }
        press.version = shown.version;
        press.active = shown.table.is_some();
        if let Some(table) = &shown.table {
            press.upload(&self.gl, table);
        }
        if press.size == self.size && self.size != (1, 1) {
            self.develop(None);
        }
    }
    /// Keep a copy of the picture that is shown now.
    pub fn hold(&mut self) -> TextureId {
        let (w, h) = self.size;
        if self.held_size != self.size {
            self.held_size = self.size;
            self.allocate(self.held, self.size);
        }
        let gl = &self.gl;
        unsafe {
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.buffers[0]));
            gl.framebuffer_texture_2d(
                glow::READ_FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(self.sharp),
                0,
            );
            gl.bind_texture(glow::TEXTURE_2D, Some(self.held));
            gl.copy_tex_sub_image_2d(glow::TEXTURE_2D, 0, 0, 0, 0, 0, w, h);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        }
        self.held_id
    }
    /// Copy one decoded frame, then derive its mipmaps and diffusion.
    pub fn store(&mut self, source: glow::Texture, w: u32, h: u32) -> Picture {
        let size = (w as i32, h as i32);
        if self.size != size {
            self.size = size;
            self.allocate(self.sharp, size);
        }
        self.develop(Some(source));
        Picture {
            sharp: self.ids[0],
            soft: self.ids[1],
            size: vec2(w as f32, h as f32),
        }
    }
    /// Draw a new frame, or the last one again after its grade changed.
    fn develop(&mut self, source: Option<glow::Texture>) {
        let size = self.size;
        let gl = &self.gl;
        let mut press = self.press.as_mut().filter(|_| self.editing);
        if let Some(press) = &mut press
            && press.size != size
        {
            press.size = size;
            Self::plain(gl, press.raw, size);
        }
        unsafe {
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::FRAMEBUFFER_SRGB);
            let blit = |from, level, a: (i32, i32), to, b: (i32, i32)| {
                for (target, texture, level) in [
                    (glow::READ_FRAMEBUFFER, from, level),
                    (glow::DRAW_FRAMEBUFFER, to, 0),
                ] {
                    gl.framebuffer_texture_2d(
                        target,
                        glow::COLOR_ATTACHMENT0,
                        glow::TEXTURE_2D,
                        Some(texture),
                        level,
                    );
                }
                let filter = if a == b { glow::NEAREST } else { glow::LINEAR };
                gl.blit_framebuffer(
                    0,
                    0,
                    a.0,
                    a.1,
                    0,
                    0,
                    b.0,
                    b.1,
                    glow::COLOR_BUFFER_BIT,
                    filter,
                );
            };
            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(self.buffers[0]));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(self.buffers[1]));
            if let (Some(press), Some(source)) = (&press, source) {
                blit(source, 0, size, press.raw, size);
            }
            match (press.as_ref().filter(|p| p.active), source) {
                (Some(press), _) => {
                    gl.framebuffer_texture_2d(
                        glow::DRAW_FRAMEBUFFER,
                        glow::COLOR_ATTACHMENT0,
                        glow::TEXTURE_2D,
                        Some(self.sharp),
                        0,
                    );
                    for state in [
                        glow::BLEND,
                        glow::DEPTH_TEST,
                        glow::CULL_FACE,
                        glow::STENCIL_TEST,
                    ] {
                        gl.disable(state);
                    }
                    gl.color_mask(true, true, true, true);
                    gl.viewport(0, 0, size.0, size.1);
                    gl.use_program(Some(press.program));
                    gl.bind_vertex_array(Some(press.vao));
                    gl.active_texture(glow::TEXTURE1);
                    gl.bind_texture(glow::TEXTURE_3D, Some(press.table));
                    gl.bind_sampler(1, None);
                    gl.active_texture(glow::TEXTURE0);
                    gl.bind_texture(glow::TEXTURE_2D, Some(press.raw));
                    gl.bind_sampler(0, None);
                    gl.draw_arrays(glow::TRIANGLES, 0, 3);
                    gl.bind_vertex_array(None);
                    gl.use_program(None);
                    gl.active_texture(glow::TEXTURE1);
                    gl.bind_texture(glow::TEXTURE_3D, None);
                    gl.active_texture(glow::TEXTURE0);
                }
                (None, Some(source)) => blit(source, 0, size, self.sharp, size),
                (None, None) => {
                    if let Some(press) = &press {
                        blit(press.raw, 0, size, self.sharp, size);
                    }
                }
            }
            gl.bind_texture(glow::TEXTURE_2D, Some(self.sharp));
            gl.generate_mipmap(glow::TEXTURE_2D);
            gl.bind_texture(glow::TEXTURE_2D, None);
            // Start near the smallest size, so a moving edge never shimmers.
            let level = (size.0.max(1) / SOFT[0].0).max(1).ilog2() as i32;
            let mip = ((size.0 >> level).max(1), (size.1 >> level).max(1));
            blit(self.sharp, level, mip, self.soft[0], SOFT[0]);
            blit(self.soft[0], 0, SOFT[0], self.soft[1], SOFT[1]);
            blit(self.soft[1], 0, SOFT[1], self.soft[2], SOFT[2]);
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
        }
    }
}
