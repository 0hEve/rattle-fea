use std::mem::{offset_of, size_of};

use eframe::glow::{self, Context, HasContext, UniformLocation};

use super::surface::Vertex;

pub(super) struct Draw {
    pub clip: [f32; 16],
    pub rotation: [f32; 9],
    pub warp: f32,
    pub radius: f32,
    pub selected: Option<usize>,
    pub hovered: Option<usize>,
    pub wireframe: bool,
    pub outline: bool,
    pub palette: Option<[[u8; 3]; 7]>,
}

#[derive(Default)]
pub(super) struct Renderer {
    // Staged on generation or field changes, consumed once with the context
    // current, even if egui discards a layout pass before painting.
    pub vertices: Option<Vec<Vertex>>,
    pub values: Option<Vec<f32>>,
    resources: Option<Resources>,
    pub error: Option<String>,
}

impl Renderer {
    pub fn paint(&mut self, gl: &Context, draw: &Draw, pixels: f32) {
        if self.error.is_some() {
            return;
        }
        // SAFETY: called only from egui_glow's paint callback with its current
        // context. All objects belong to this context and outlive their draws.
        unsafe {
            if self.resources.is_none() {
                match Resources::new(gl) {
                    Ok(resources) => self.resources = Some(resources),
                    Err(message) => {
                        self.error = Some(message);
                        return;
                    }
                }
            }
            let r = self.resources.as_mut().unwrap();
            gl.use_program(Some(r.program));
            gl.bind_vertex_array(Some(r.vao));
            if let Some(vertices) = self.vertices.take() {
                r.count = vertices.len() as i32;
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(r.geometry));
                gl.buffer_data_u8_slice(
                    glow::ARRAY_BUFFER,
                    bytemuck::cast_slice(&vertices),
                    glow::STATIC_DRAW,
                );
            }
            if let Some(values) = self.values.take() {
                gl.bind_buffer(glow::ARRAY_BUFFER, Some(r.scalars));
                gl.buffer_data_u8_slice(
                    glow::ARRAY_BUFFER,
                    bytemuck::cast_slice(&values),
                    glow::STATIC_DRAW,
                );
            }
            if let Some(palette) = draw.palette {
                gl.enable_vertex_attrib_array(5);
                let colors = palette.map(|rgb| rgb.map(|channel| channel as f32 / 255.0));
                gl.uniform_3_f32_slice(r.palette.as_ref(), bytemuck::cast_slice(&colors));
            } else {
                gl.disable_vertex_attrib_array(5);
            }
            gl.uniform_matrix_4_f32_slice(r.clip.as_ref(), false, &draw.clip);
            gl.uniform_matrix_3_f32_slice(r.rotation.as_ref(), false, &draw.rotation);
            gl.uniform_1_i32(r.selected.as_ref(), draw.selected.map_or(-1, |i| i as i32));
            gl.uniform_1_i32(r.hovered.as_ref(), draw.hovered.map_or(-1, |i| i as i32));
            gl.uniform_1_i32(r.wireframe.as_ref(), draw.wireframe as i32);
            gl.uniform_1_i32(r.results.as_ref(), draw.palette.is_some() as i32);
            gl.uniform_1_f32(r.pixels.as_ref(), pixels);
            gl.uniform_1_f32(r.radius.as_ref(), draw.radius);
            gl.uniform_1_f32(r.warp.as_ref(), draw.warp);
            gl.uniform_1_i32(r.outline.as_ref(), 0);

            // egui sets the scissor to the canvas clip rectangle. Clearing only
            // depth preserves the drafting background and neighboring panels.
            gl.disable(glow::BLEND);
            gl.enable(glow::DEPTH_TEST);
            gl.depth_mask(true);
            gl.depth_func(glow::LESS);
            gl.clear_depth(1.0);
            gl.clear(glow::DEPTH_BUFFER_BIT);
            gl.draw_arrays(glow::TRIANGLES, 0, r.count);
            if draw.outline && draw.warp != 0.0 {
                // Give the reference its own depth pass. It must remain visible
                // through the result, but not through itself (e.g. a bore).
                gl.enable(glow::CULL_FACE);
                gl.uniform_1_i32(r.outline.as_ref(), 1);
                gl.uniform_1_f32(r.warp.as_ref(), 0.0);
                gl.clear(glow::DEPTH_BUFFER_BIT);
                gl.color_mask(false, false, false, false);
                gl.draw_arrays(glow::TRIANGLES, 0, r.count);
                gl.color_mask(true, true, true, true);
                gl.depth_func(glow::EQUAL);
                gl.enable(glow::BLEND);
                gl.draw_arrays(glow::TRIANGLES, 0, r.count);
                gl.disable(glow::CULL_FACE);
                gl.depth_func(glow::LESS);
            }
            gl.disable(glow::DEPTH_TEST);
            gl.enable(glow::BLEND);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            gl.bind_vertex_array(None);
            gl.use_program(None);
        }
    }

    pub fn destroy(&mut self, gl: &Context) {
        if let Some(r) = self.resources.take() {
            // SAFETY: the shell calls this from on_exit with the same context.
            unsafe {
                gl.delete_vertex_array(r.vao);
                gl.delete_buffer(r.geometry);
                gl.delete_buffer(r.scalars);
                gl.delete_program(r.program);
            }
        }
    }
}

struct Resources {
    program: glow::Program,
    vao: glow::VertexArray,
    geometry: glow::Buffer,
    scalars: glow::Buffer,
    count: i32,
    clip: Option<UniformLocation>,
    rotation: Option<UniformLocation>,
    selected: Option<UniformLocation>,
    hovered: Option<UniformLocation>,
    warp: Option<UniformLocation>,
    wireframe: Option<UniformLocation>,
    results: Option<UniformLocation>,
    outline: Option<UniformLocation>,
    pixels: Option<UniformLocation>,
    radius: Option<UniformLocation>,
    palette: Option<UniformLocation>,
}

impl Resources {
    unsafe fn new(gl: &Context) -> Result<Self, String> {
        let attachment = if gl
            .get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING)
            .is_none()
        {
            glow::DEPTH
        } else {
            glow::DEPTH_ATTACHMENT
        };
        if gl.get_framebuffer_attachment_parameter_i32(
            glow::DRAW_FRAMEBUFFER,
            attachment,
            glow::FRAMEBUFFER_ATTACHMENT_DEPTH_SIZE,
        ) == 0
        {
            return Err("The 3D viewport requires a depth buffer.".into());
        }
        let program = gl.create_program()?;
        if let Err(message) = link(gl, program) {
            gl.delete_program(program);
            return Err(message);
        }
        let vao = gl
            .create_vertex_array()
            .inspect_err(|_| gl.delete_program(program))?;
        let geometry = gl.create_buffer().inspect_err(|_| {
            gl.delete_vertex_array(vao);
            gl.delete_program(program);
        })?;
        let scalars = gl.create_buffer().inspect_err(|_| {
            gl.delete_buffer(geometry);
            gl.delete_vertex_array(vao);
            gl.delete_program(program);
        })?;
        gl.bind_vertex_array(Some(vao));
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(geometry));
        let stride = size_of::<Vertex>() as i32;
        for (index, size, ty, offset) in [
            (0, 3, glow::FLOAT, offset_of!(Vertex, position)),
            (1, 3, glow::FLOAT, offset_of!(Vertex, motion)),
            (2, 4, glow::BYTE, offset_of!(Vertex, normal)),
            (3, 4, glow::BYTE, offset_of!(Vertex, neighbor)),
        ] {
            gl.vertex_attrib_pointer_f32(index, size, ty, ty == glow::BYTE, stride, offset as i32);
            gl.enable_vertex_attrib_array(index);
        }
        gl.vertex_attrib_pointer_i32(
            4,
            1,
            glow::UNSIGNED_INT,
            stride,
            offset_of!(Vertex, face) as i32,
        );
        gl.enable_vertex_attrib_array(4);
        gl.bind_buffer(glow::ARRAY_BUFFER, Some(scalars));
        gl.vertex_attrib_pointer_f32(5, 1, glow::FLOAT, false, 0, 0);
        let location = |name| gl.get_uniform_location(program, name);
        Ok(Self {
            program,
            vao,
            geometry,
            scalars,
            count: 0,
            clip: location("clip"),
            rotation: location("rotation"),
            selected: location("selected"),
            hovered: location("hovered"),
            warp: location("warp"),
            wireframe: location("wireframe"),
            results: location("results"),
            outline: location("outline"),
            pixels: location("pixels"),
            radius: location("radius"),
            palette: location("palette[0]"),
        })
    }
}

unsafe fn link(gl: &Context, program: glow::Program) -> Result<(), String> {
    let prefix = if gl.version().is_embedded {
        "#version 300 es\nprecision highp float;\nprecision highp int;\n"
    } else {
        "#version 150\n"
    };
    for (kind, source) in [
        (glow::VERTEX_SHADER, include_str!("surface.vert")),
        (glow::FRAGMENT_SHADER, include_str!("surface.frag")),
    ] {
        let shader = gl.create_shader(kind)?;
        gl.shader_source(shader, &format!("{prefix}{source}"));
        gl.compile_shader(shader);
        if !gl.get_shader_compile_status(shader) {
            let error = gl.get_shader_info_log(shader);
            gl.delete_shader(shader);
            return Err(error);
        }
        gl.attach_shader(program, shader);
        gl.delete_shader(shader);
    }
    for (i, name) in ["position", "motion", "normal", "neighbor", "face", "value"]
        .iter()
        .enumerate()
    {
        gl.bind_attrib_location(program, i as u32, name);
    }
    gl.link_program(program);
    if gl.get_program_link_status(program) {
        Ok(())
    } else {
        Err(gl.get_program_info_log(program))
    }
}
