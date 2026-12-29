use std::mem::{offset_of, size_of};

use eframe::egui::PaintCallbackInfo;
use eframe::glow::{self, Context, HasContext, UniformLocation};

use super::{surface::Vertex, target::Target};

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
    /// Color of the undeformed reference, chosen for the canvas behind it.
    pub ghost: [f32; 3],
    /// Outward normal and offset of the removed half space.
    pub cut: Option<[f32; 4]>,
    /// The cap is current for this plane. Hide it while the plane is moving
    /// on a mesh too large to cut again every frame.
    pub cap: bool,
}

/// Vertices and one field, consumed once with the context current, even if
/// egui discards a layout pass before painting.
#[derive(Default)]
pub(super) struct Upload {
    pub vertices: Option<Vec<Vertex>>,
    pub values: Option<Vec<f32>>,
}

#[derive(Default)]
pub(super) struct Renderer {
    // Staged only when the mesh, section plane or field changes.
    pub surface: Upload,
    pub cap: Upload,
    resources: Option<Resources>,
    pub error: Option<String>,
}

impl Renderer {
    pub fn paint(&mut self, gl: &Context, draw: &Draw, info: &PaintCallbackInfo) {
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
            let window = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            if let Err(message) = r.target.begin(gl, info) {
                gl.bind_framebuffer(glow::FRAMEBUFFER, window);
                self.error = Some(message);
                return;
            }
            gl.use_program(Some(r.program));
            r.surface.upload(gl, &mut self.surface);
            r.cap.upload(gl, &mut self.cap);
            if let Some(palette) = draw.palette {
                let colors = palette.map(|rgb| rgb.map(|channel| channel as f32 / 255.0));
                gl.uniform_3_f32_slice(r.palette.as_ref(), bytemuck::cast_slice(&colors));
            }
            let results = draw.palette.is_some();
            gl.uniform_matrix_4_f32_slice(r.clip.as_ref(), false, &draw.clip);
            gl.uniform_matrix_3_f32_slice(r.rotation.as_ref(), false, &draw.rotation);
            gl.uniform_1_i32(r.selected.as_ref(), draw.selected.map_or(-1, |i| i as i32));
            gl.uniform_1_i32(r.hovered.as_ref(), draw.hovered.map_or(-1, |i| i as i32));
            gl.uniform_1_i32(r.wireframe.as_ref(), draw.wireframe as i32);
            gl.uniform_1_i32(r.results.as_ref(), results as i32);
            gl.uniform_1_f32(r.pixels.as_ref(), info.pixels_per_point);
            gl.uniform_1_f32(r.radius.as_ref(), draw.radius);
            gl.uniform_1_f32(r.warp.as_ref(), draw.warp);
            gl.uniform_1_i32(r.outline.as_ref(), 0);
            gl.uniform_1_i32(r.is_cap.as_ref(), 0);
            gl.uniform_3_f32_slice(r.ghost.as_ref(), &draw.ghost);
            // Without a cut every fragment lies on the kept side.
            gl.uniform_4_f32_slice(r.cut.as_ref(), &draw.cut.unwrap_or([0., 0., 0., 1.]));

            gl.disable(glow::BLEND);
            gl.enable(glow::DEPTH_TEST);
            gl.depth_func(glow::LESS);
            r.surface.draw(gl, results);
            if draw.cut.is_some() && draw.cap {
                gl.uniform_1_i32(r.is_cap.as_ref(), 1);
                r.cap.draw(gl, results);
                gl.uniform_1_i32(r.is_cap.as_ref(), 0);
            }
            if draw.outline && draw.warp != 0.0 {
                // Give the reference its own depth pass. It must remain visible
                // through the result, but not through itself (e.g. a bore).
                gl.enable(glow::CULL_FACE);
                gl.uniform_1_i32(r.outline.as_ref(), 1);
                gl.uniform_1_f32(r.warp.as_ref(), 0.0);
                gl.clear(glow::DEPTH_BUFFER_BIT);
                gl.color_mask(false, false, false, false);
                r.surface.draw(gl, results);
                gl.color_mask(true, true, true, true);
                gl.depth_func(glow::EQUAL);
                gl.enable(glow::BLEND);
                r.surface.draw(gl, results);
                gl.disable(glow::CULL_FACE);
                gl.depth_func(glow::LESS);
            }
            gl.disable(glow::DEPTH_TEST);
            r.target.finish(gl, info, window);
            gl.bind_buffer(glow::ARRAY_BUFFER, None);
            gl.bind_vertex_array(None);
            gl.use_program(None);
        }
    }

    pub fn destroy(&mut self, gl: &Context) {
        if let Some(r) = self.resources.take() {
            // SAFETY: the shell calls this from on_exit with the same context.
            unsafe {
                r.surface.destroy(gl);
                r.cap.destroy(gl);
                r.target.destroy(gl);
                gl.delete_program(r.program);
            }
        }
    }
}

struct Buffers {
    vao: glow::VertexArray,
    geometry: glow::Buffer,
    scalars: glow::Buffer,
    count: i32,
}

impl Buffers {
    unsafe fn new(gl: &Context) -> Result<Self, String> {
        let vao = gl.create_vertex_array()?;
        let geometry = gl
            .create_buffer()
            .inspect_err(|_| gl.delete_vertex_array(vao))?;
        let scalars = gl.create_buffer().inspect_err(|_| {
            gl.delete_buffer(geometry);
            gl.delete_vertex_array(vao);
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
        Ok(Self {
            vao,
            geometry,
            scalars,
            count: 0,
        })
    }

    unsafe fn upload(&mut self, gl: &Context, staged: &mut Upload) {
        if let Some(vertices) = staged.vertices.take() {
            self.count = vertices.len() as i32;
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.geometry));
            gl.buffer_data_u8_slice(
                glow::ARRAY_BUFFER,
                bytemuck::cast_slice(&vertices),
                glow::STATIC_DRAW,
            );
        }
        if let Some(values) = staged.values.take() {
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.scalars));
            gl.buffer_data_u8_slice(
                glow::ARRAY_BUFFER,
                bytemuck::cast_slice(&values),
                glow::STATIC_DRAW,
            );
        }
    }

    unsafe fn draw(&self, gl: &Context, results: bool) {
        gl.bind_vertex_array(Some(self.vao));
        if results {
            gl.enable_vertex_attrib_array(5);
        } else {
            gl.disable_vertex_attrib_array(5);
        }
        gl.draw_arrays(glow::TRIANGLES, 0, self.count);
    }

    unsafe fn destroy(&self, gl: &Context) {
        gl.delete_vertex_array(self.vao);
        gl.delete_buffer(self.geometry);
        gl.delete_buffer(self.scalars);
    }
}

struct Resources {
    program: glow::Program,
    target: Target,
    surface: Buffers,
    cap: Buffers,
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
    ghost: Option<UniformLocation>,
    cut: Option<UniformLocation>,
    is_cap: Option<UniformLocation>,
}

impl Resources {
    unsafe fn new(gl: &Context) -> Result<Self, String> {
        let attributes = ["position", "motion", "normal", "neighbor", "face", "value"];
        let program = program(
            gl,
            include_str!("surface.vert"),
            include_str!("surface.frag"),
            &attributes,
        )?;
        let target = Target::new(gl).inspect_err(|_| gl.delete_program(program))?;
        let surface = Buffers::new(gl).inspect_err(|_| {
            target.destroy(gl);
            gl.delete_program(program);
        })?;
        let cap = Buffers::new(gl).inspect_err(|_| {
            surface.destroy(gl);
            target.destroy(gl);
            gl.delete_program(program);
        })?;
        let location = |name| gl.get_uniform_location(program, name);
        Ok(Self {
            program,
            target,
            surface,
            cap,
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
            ghost: location("ghost"),
            cut: location("cut"),
            is_cap: location("cap"),
        })
    }
}

pub(super) unsafe fn program(
    gl: &Context,
    vertex: &str,
    fragment: &str,
    attributes: &[&str],
) -> Result<glow::Program, String> {
    let program = gl.create_program()?;
    match link(gl, program, vertex, fragment, attributes) {
        Ok(()) => Ok(program),
        Err(message) => {
            gl.delete_program(program);
            Err(message)
        }
    }
}

unsafe fn link(
    gl: &Context,
    program: glow::Program,
    vertex: &str,
    fragment: &str,
    attributes: &[&str],
) -> Result<(), String> {
    let prefix = if gl.version().is_embedded {
        "#version 300 es\nprecision highp float;\nprecision highp int;\n"
    } else {
        "#version 150\n"
    };
    for (kind, source) in [
        (glow::VERTEX_SHADER, vertex),
        (glow::FRAGMENT_SHADER, fragment),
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
    for (i, name) in attributes.iter().enumerate() {
        gl.bind_attrib_location(program, i as u32, name);
    }
    gl.link_program(program);
    if gl.get_program_link_status(program) {
        Ok(())
    } else {
        Err(gl.get_program_info_log(program))
    }
}
