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
    format: i32,
    size: (i32, i32),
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
        let soft = [texture(false)?, texture(false)?, texture(false)?];
        let buffers = unsafe { [gl.create_framebuffer().ok()?, gl.create_framebuffer().ok()?] };
        let ids = [sharp, soft[2]].map(|t| frame.register_native_glow_texture(t));
        let mut screen = Self {
            gl,
            sharp,
            soft,
            buffers,
            ids,
            format,
            size: (0, 0),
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
        if self.size != (1, 1) {
            self.size = (1, 1);
            self.allocate(self.sharp, self.size);
            unsafe {
                self.gl.bind_texture(glow::TEXTURE_2D, Some(self.sharp));
                self.gl.generate_mipmap(glow::TEXTURE_2D);
                self.gl.bind_texture(glow::TEXTURE_2D, None);
            }
        }
    }
    /// Copy one decoded frame, then derive its mipmaps and diffusion.
    pub fn store(&mut self, source: glow::Texture, w: u32, h: u32) -> Picture {
        let size = (w as i32, h as i32);
        if self.size != size {
            self.size = size;
            self.allocate(self.sharp, size);
        }
        let gl = &self.gl;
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
            blit(source, 0, size, self.sharp, size);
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
        Picture {
            sharp: self.ids[0],
            soft: self.ids[1],
            size: vec2(w as f32, h as f32),
        }
    }
}
