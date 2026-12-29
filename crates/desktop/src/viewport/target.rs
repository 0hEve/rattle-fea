//! An off-screen buffer with its own depth and up to four samples per pixel.
//! It keeps edges smooth on 96 dpi displays without asking the window for a
//! multisampled configuration, which some drivers do not offer.
use eframe::egui::PaintCallbackInfo;
use eframe::glow::{self, Context, HasContext, PixelUnpackData};

const VERTEX: &str = "
out vec2 uv;
void main() {
    vec2 p = vec2(gl_VertexID == 1 ? 3.0 : -1.0, gl_VertexID == 2 ? 3.0 : -1.0);
    uv = p * 0.5 + 0.5;
    gl_Position = vec4(p, 0.0, 1.0);
}
";
const FRAGMENT: &str = "
uniform sampler2D image;
in vec2 uv;
out vec4 color;
void main() {
    color = texture(image, uv);
}
";

pub(super) struct Target {
    program: glow::Program,
    vao: glow::VertexArray,
    buffers: Option<Buffers>,
}

struct Buffers {
    size: [i32; 2],
    draw: glow::Framebuffer,
    color: glow::Renderbuffer,
    depth: glow::Renderbuffer,
    resolve: glow::Framebuffer,
    texture: glow::Texture,
}

impl Target {
    pub unsafe fn new(gl: &Context) -> Result<Self, String> {
        let program = super::gpu::program(gl, VERTEX, FRAGMENT, &[])?;
        let vao = gl
            .create_vertex_array()
            .inspect_err(|_| gl.delete_program(program))?;
        Ok(Self {
            program,
            vao,
            buffers: None,
        })
    }

    /// Clear a buffer the size of the canvas and direct drawing into it.
    pub unsafe fn begin(&mut self, gl: &Context, info: &PaintCallbackInfo) -> Result<(), String> {
        let view = info.viewport_in_pixels();
        let size = [view.width_px.max(1), view.height_px.max(1)];
        if self.buffers.as_ref().is_none_or(|b| b.size != size) {
            if let Some(old) = self.buffers.take() {
                old.destroy(gl);
            }
            let most = gl.get_parameter_i32(glow::MAX_SAMPLES).clamp(0, 4);
            // Drop to one sample if the driver rejects the combination.
            let buffers = Buffers::new(gl, size, most).or_else(|_| Buffers::new(gl, size, 0))?;
            self.buffers = Some(buffers);
        }
        let buffers = self.buffers.as_ref().unwrap();
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(buffers.draw));
        gl.viewport(0, 0, size[0], size[1]);
        gl.disable(glow::SCISSOR_TEST);
        gl.depth_mask(true);
        gl.clear_depth(1.0);
        gl.clear_color(0.0, 0.0, 0.0, 0.0);
        gl.clear(glow::COLOR_BUFFER_BIT | glow::DEPTH_BUFFER_BIT);
        Ok(())
    }

    /// Blend the finished picture over the canvas in `window`.
    pub unsafe fn finish(
        &self,
        gl: &Context,
        info: &PaintCallbackInfo,
        window: Option<glow::Framebuffer>,
    ) {
        let Some(buffers) = &self.buffers else { return };
        let [w, h] = buffers.size;
        gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(buffers.draw));
        gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, Some(buffers.resolve));
        let color = glow::COLOR_BUFFER_BIT;
        gl.blit_framebuffer(0, 0, w, h, 0, 0, w, h, color, glow::NEAREST);
        gl.bind_framebuffer(glow::FRAMEBUFFER, window);
        let (view, clip) = (info.viewport_in_pixels(), info.clip_rect_in_pixels());
        gl.viewport(
            view.left_px,
            view.from_bottom_px,
            view.width_px,
            view.height_px,
        );
        gl.scissor(
            clip.left_px,
            clip.from_bottom_px,
            clip.width_px,
            clip.height_px,
        );
        gl.enable(glow::SCISSOR_TEST);
        gl.enable(glow::BLEND);
        gl.use_program(Some(self.program));
        gl.bind_vertex_array(Some(self.vao));
        gl.active_texture(glow::TEXTURE0);
        gl.bind_texture(glow::TEXTURE_2D, Some(buffers.texture));
        gl.draw_arrays(glow::TRIANGLES, 0, 3);
        gl.bind_texture(glow::TEXTURE_2D, None);
    }

    pub unsafe fn destroy(&self, gl: &Context) {
        if let Some(buffers) = &self.buffers {
            buffers.destroy(gl);
        }
        gl.delete_vertex_array(self.vao);
        gl.delete_program(self.program);
    }
}

impl Buffers {
    unsafe fn new(gl: &Context, [w, h]: [i32; 2], samples: i32) -> Result<Self, String> {
        // Only judge the calls below. An older error may still be queued.
        for _ in 0..8 {
            if gl.get_error() == glow::NO_ERROR {
                break;
            }
        }
        let buffers = Self {
            size: [w, h],
            draw: gl.create_framebuffer()?,
            color: gl.create_renderbuffer()?,
            depth: gl.create_renderbuffer()?,
            resolve: gl.create_framebuffer()?,
            texture: gl.create_texture()?,
        };
        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(buffers.draw));
        for (buffer, format, attachment) in [
            (buffers.color, glow::RGBA8, glow::COLOR_ATTACHMENT0),
            (
                buffers.depth,
                glow::DEPTH_COMPONENT24,
                glow::DEPTH_ATTACHMENT,
            ),
        ] {
            gl.bind_renderbuffer(glow::RENDERBUFFER, Some(buffer));
            gl.renderbuffer_storage_multisample(glow::RENDERBUFFER, samples, format, w, h);
            let kind = glow::RENDERBUFFER;
            gl.framebuffer_renderbuffer(glow::FRAMEBUFFER, attachment, kind, Some(buffer));
        }
        gl.bind_renderbuffer(glow::RENDERBUFFER, None);
        let mut status = gl.check_framebuffer_status(glow::FRAMEBUFFER);

        gl.bind_framebuffer(glow::FRAMEBUFFER, Some(buffers.resolve));
        gl.bind_texture(glow::TEXTURE_2D, Some(buffers.texture));
        for (name, value) in [
            (glow::TEXTURE_MIN_FILTER, glow::NEAREST),
            (glow::TEXTURE_MAG_FILTER, glow::NEAREST),
            (glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE),
            (glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE),
        ] {
            gl.tex_parameter_i32(glow::TEXTURE_2D, name, value as i32);
        }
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
        gl.framebuffer_texture_2d(
            glow::FRAMEBUFFER,
            glow::COLOR_ATTACHMENT0,
            glow::TEXTURE_2D,
            Some(buffers.texture),
            0,
        );
        gl.bind_texture(glow::TEXTURE_2D, None);
        if status == glow::FRAMEBUFFER_COMPLETE {
            status = gl.check_framebuffer_status(glow::FRAMEBUFFER);
        }
        // Clear any error from a rejected size, so egui does not report it.
        let error = gl.get_error();
        if status == glow::FRAMEBUFFER_COMPLETE && error == glow::NO_ERROR {
            Ok(buffers)
        } else {
            buffers.destroy(gl);
            Err(format!(
                "The 3D view could not allocate a {w} × {h} buffer ({status:#x}, {error:#x})."
            ))
        }
    }

    unsafe fn destroy(&self, gl: &Context) {
        gl.delete_framebuffer(self.draw);
        gl.delete_framebuffer(self.resolve);
        gl.delete_renderbuffer(self.color);
        gl.delete_renderbuffer(self.depth);
        gl.delete_texture(self.texture);
    }
}
