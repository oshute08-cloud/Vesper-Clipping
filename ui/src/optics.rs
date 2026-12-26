//! GL objects are created and released on eframe's render thread.
//! Never copy the framebuffer. Both inputs are existing egui paper textures.
use eframe::{
    egui::*,
    egui_glow,
    glow::{self, HasContext},
};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub enum Quality {
    #[default]
    Adaptive,
    Full,
    Light,
}
#[derive(Clone, Copy)]
pub struct Program {
    handle: glow::Program,
    vao: glow::VertexArray,
    params: [Option<glow::UniformLocation>; 7],
}
#[derive(Clone, Copy, Default)]
pub struct Frame {
    pub program: Option<Program>,
    pub light: bool,
}
/// Optical settings for one surface, in design points and display colour.
#[derive(Clone, Copy)]
pub struct Material {
    pub radius: f32,
    /// Slab depth relative to the corner radius. Controls how far edges bend.
    pub depth: f32,
    pub dim: f32,
    pub diffusion: f32,
    /// Share of the undiffused backdrop visible through the centre.
    pub clarity: f32,
    pub rim: f32,
    pub recessed: bool,
    pub coat: [f32; 4],
    pub tint: [f32; 4],
}
impl Frame {
    pub fn begin(ctx: &Context, program: Option<Program>, quality: Quality) {
        let light = quality == Quality::Light
            || (quality == Quality::Adaptive && !ctx.input(|i| i.focused));
        ctx.data_mut(|d| d.insert_temp(Id::new("glass-frame"), Self { program, light }));
    }
    pub fn get(ctx: &Context) -> Self {
        ctx.data(|d| d.get_temp(Id::new("glass-frame")))
            .unwrap_or_default()
    }
}

const VERTEX: &str = "#version 330 core
void main(){
    vec2 p=vec2((gl_VertexID<<1)&2,gl_VertexID&2);
    gl_Position=vec4(p*2.0-1.0,0.0,1.0);
}";
impl Program {
    pub fn create(gl: &glow::Context) -> Result<Self, String> {
        let v = gl.version();
        if v.is_embedded || (v.major, v.minor) < (3, 3) {
            return Err("OpenGL 3.3 unavailable".into());
        }
        let mut fragment = include_str!("glass.frag").to_owned();
        // Match the texture format selected by egui_glow 0.31.
        if gl.supported_extensions().iter().any(|e| e.contains("sRGB")) {
            fragment = fragment.replacen('\n', "\n#define DECODED_SRGB\n", 1);
        }
        unsafe {
            let handle = gl.create_program()?;
            let build = || -> Result<Self, String> {
                for (stage, source) in [
                    (glow::VERTEX_SHADER, VERTEX),
                    (glow::FRAGMENT_SHADER, fragment.as_str()),
                ] {
                    let shader = gl.create_shader(stage)?;
                    gl.shader_source(shader, source);
                    gl.compile_shader(shader);
                    if !gl.get_shader_compile_status(shader) {
                        let error = gl.get_shader_info_log(shader);
                        gl.delete_shader(shader);
                        return Err(error);
                    }
                    gl.attach_shader(handle, shader);
                    gl.delete_shader(shader);
                }
                gl.link_program(handle);
                if !gl.get_program_link_status(handle) {
                    return Err(gl.get_program_info_log(handle));
                }
                let loc = |name| gl.get_uniform_location(handle, name);
                let params = [
                    "viewportPx",
                    "wallpaper",
                    "material",
                    "light",
                    "fade",
                    "coat",
                    "tint",
                ]
                .map(loc);
                gl.use_program(Some(handle));
                gl.uniform_1_i32(loc("paper").as_ref(), 0);
                gl.uniform_1_i32(loc("haze").as_ref(), 1);
                gl.use_program(None);
                Ok(Self {
                    handle,
                    vao: gl.create_vertex_array()?,
                    params,
                })
            };
            let result = build();
            if result.is_err() {
                gl.delete_program(handle);
            }
            result
        }
    }
    pub fn destroy(self, gl: &glow::Context) {
        unsafe {
            gl.delete_vertex_array(self.vao);
            gl.delete_program(self.handle);
        }
    }
    pub fn paint(self, ui: &Ui, r: Rect, textures: [TextureId; 2], uv: Rect, material: Material) {
        let screen = ui.ctx().screen_rect();
        let pointer = if ui.style().animation_time > 0. {
            ui.ctx().pointer_hover_pos()
        } else {
            None
        };
        let opacity = ui.opacity();
        let callback = egui_glow::CallbackFn::new(move |info, painter| {
            let [Some(sharp), Some(soft)] = textures.map(|id| painter.texture(id)) else {
                return;
            };
            let vp = info.viewport_in_pixels();
            if vp.width_px < 1 || vp.height_px < 1 {
                return;
            }
            // The callback viewport is clamped by egui. Preserve the full
            // lens bounds when scrolling or animating partly off screen.
            let pixels = info.viewport.size() * info.pixels_per_point;
            let scale = pixels.y / r.height();
            let origin = uv.min + uv.size() * ((info.viewport.min - screen.min) / screen.size());
            let step = uv.size() / (screen.size() * info.pixels_per_point);
            let mouse = pointer.map_or(vec2(-1e5, -1e5), |p| {
                (p - info.viewport.min) * info.pixels_per_point
            });
            let values = [
                [
                    info.viewport.left() * info.pixels_per_point,
                    info.screen_size_px[1] as f32 - info.viewport.bottom() * info.pixels_per_point,
                    pixels.x,
                    pixels.y,
                ],
                [origin.x, origin.y, step.x, step.y],
                [
                    material.radius * scale,
                    material.depth,
                    material.dim,
                    material.diffusion,
                ],
                [mouse.x, mouse.y, 165. * scale, material.rim],
                [
                    opacity,
                    scale,
                    material.clarity,
                    u8::from(material.recessed) as f32,
                ],
                material.coat,
                material.tint,
            ];
            let gl = painter.gl();
            unsafe {
                gl.use_program(Some(self.handle));
                gl.bind_vertex_array(Some(self.vao));
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, Some(soft));
                gl.active_texture(glow::TEXTURE0);
                gl.bind_texture(glow::TEXTURE_2D, Some(sharp));
                for (loc, value) in self.params.iter().zip(values) {
                    gl.uniform_4_f32_slice(loc.as_ref(), &value);
                }
                gl.draw_arrays(glow::TRIANGLES, 0, 3);
                gl.active_texture(glow::TEXTURE1);
                gl.bind_texture(glow::TEXTURE_2D, None);
                gl.active_texture(glow::TEXTURE0);
                gl.bind_vertex_array(None);
            }
        });
        ui.painter().add(PaintCallback {
            rect: r,
            callback: Arc::new(callback),
        });
    }
}
