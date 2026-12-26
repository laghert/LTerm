pub mod atlas;

use std::ffi::CString;
use std::sync::OnceLock;
use alacritty_terminal::term::cell::Flags as CellFlags;
use alacritty_terminal::term::{RenderableCursor, Term};
use alacritty_terminal::vte::ansi::{Color as AnsiColor, CursorShape, NamedColor};
use glow::HasContext;

use crate::config::{Config, CursorStyle};
use crate::terminal::EventProxy;
use crate::themes::{RgbColor, Theme};
use atlas::{CellMetrics, GlyphAtlas, GlyphKey};

#[derive(Debug, Clone, Copy)]
struct RenderCell {
    line: i32,
    col: usize,
    c: char,
    fg: AnsiColor,
    bg: AnsiColor,
    flags: CellFlags,
    is_selected: bool,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct QuadInstance {
    pos: [f32; 2],
    size: [f32; 2],
    uv_pos: [f32; 2],
    uv_size: [f32; 2],
    color: [f32; 4],
    mode: f32, // 0.0 = solid rect, 1.0 = tinted glyph, 2.0 = color glyph
}

pub struct GpuRenderer {
    gl: glow::Context,
    program: glow::Program,
    vao: glow::VertexArray,
    vbo: glow::Buffer,
    u_viewport: glow::UniformLocation,
    u_atlas: glow::UniformLocation,
    u_gamma: glow::UniformLocation,
    u_crt: glow::UniformLocation,
    bg_program: glow::Program,
    bg_u_viewport: Option<glow::UniformLocation>,
    bg_u_accent: Option<glow::UniformLocation>,
    bg_u_shader: Option<glow::UniformLocation>,
    bg_u_has_tex: Option<glow::UniformLocation>,
    bg_u_tex: Option<glow::UniformLocation>,
    bg_u_tex_opacity: Option<glow::UniformLocation>,
    bg_texture: Option<glow::Texture>,
    bg_image_path_loaded: String,
    pub atlas: GlyphAtlas,
    cells_buf: Vec<RenderCell>,
    bg_instances: Vec<QuadInstance>,
    fg_instances: Vec<QuadInstance>,
}

struct GlHandles {
    egl_get_proc: Option<unsafe extern "C" fn(*const libc::c_char) -> *const std::ffi::c_void>,
    glx_get_proc: Option<unsafe extern "C" fn(*const libc::c_char) -> *const std::ffi::c_void>,
    gl_lib: usize,
    gles_lib: usize,
}

static GL_HANDLES: OnceLock<GlHandles> = OnceLock::new();

fn gl_handles() -> &'static GlHandles {
    GL_HANDLES.get_or_init(|| unsafe {
        let egl = libc::dlopen(c"libEGL.so.1".as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL);
        let egl_get_proc: Option<unsafe extern "C" fn(*const libc::c_char) -> *const std::ffi::c_void> =
            if !egl.is_null() {
                let sym = libc::dlsym(egl, c"eglGetProcAddress".as_ptr());
                if !sym.is_null() {
                    Some(std::mem::transmute(sym))
                } else {
                    None
                }
            } else {
                None
            };

        let gl_lib = libc::dlopen(c"libGL.so.1".as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL);
        let glx_get_proc: Option<unsafe extern "C" fn(*const libc::c_char) -> *const std::ffi::c_void> =
            if !gl_lib.is_null() {
                let sym = libc::dlsym(gl_lib, c"glXGetProcAddressARB".as_ptr());
                if !sym.is_null() {
                    Some(std::mem::transmute(sym))
                } else {
                    None
                }
            } else {
                None
            };

        let gles_lib = libc::dlopen(c"libGLESv2.so.2".as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL);

        GlHandles {
            egl_get_proc,
            glx_get_proc,
            gl_lib: gl_lib as usize,
            gles_lib: gles_lib as usize,
        }
    })
}

fn open_gl_loader() -> impl FnMut(&str) -> *const std::ffi::c_void {
    let handles = gl_handles();
    move |name: &str| {
        let Ok(cname) = CString::new(name) else {
            return std::ptr::null();
        };
        unsafe {
            if let Some(f) = handles.egl_get_proc {
                let p = f(cname.as_ptr());
                if !p.is_null() {
                    return p;
                }
            }
            if let Some(f) = handles.glx_get_proc {
                let p = f(cname.as_ptr());
                if !p.is_null() {
                    return p;
                }
            }
            if handles.gl_lib != 0 {
                let p = libc::dlsym(handles.gl_lib as *mut libc::c_void, cname.as_ptr());
                if !p.is_null() {
                    return p;
                }
            }
            if handles.gles_lib != 0 {
                let p = libc::dlsym(handles.gles_lib as *mut libc::c_void, cname.as_ptr());
                if !p.is_null() {
                    return p;
                }
            }
        }
        std::ptr::null()
    }
}

impl GpuRenderer {
    pub fn new(config: &Config, scale_factor: f32, use_es: bool) -> anyhow::Result<Self> {
        let mut loader = open_gl_loader();
        let gl = unsafe { glow::Context::from_loader_function(|name| loader(name)) };

        let header = if use_es {
            "#version 300 es\nprecision highp float;\n"
        } else {
            "#version 330 core\n"
        };

        let vs_src = format!(
            "{header}
layout(location = 0) in vec2 a_pos;
layout(location = 1) in vec2 a_size;
layout(location = 2) in vec2 a_uv_pos;
layout(location = 3) in vec2 a_uv_size;
layout(location = 4) in vec4 a_color;
layout(location = 5) in float a_mode;

uniform vec2 u_viewport;

out vec2 v_uv;
out vec4 v_color;
out float v_mode;

void main() {{
    vec2 corner = vec2(float(gl_VertexID & 1), float((gl_VertexID >> 1) & 1));
    vec2 px = a_pos + corner * a_size;
    vec2 ndc = (px / u_viewport) * 2.0 - 1.0;
    ndc.y = -ndc.y;
    gl_Position = vec4(ndc, 0.0, 1.0);
    v_uv = a_uv_pos + corner * a_uv_size;
    v_color = a_color;
    v_mode = a_mode;
}}"
        );

        let fs_src = format!(
            "{header}
in vec2 v_uv;
in vec4 v_color;
in float v_mode;

uniform sampler2D u_atlas;
uniform float u_gamma;
uniform float u_crt;

out vec4 frag_color;

void main() {{
    vec4 out_col;
    if (v_mode < 0.5) {{
        out_col = v_color;
    }} else if (v_mode < 1.5) {{
        float a = pow(texture(u_atlas, v_uv).a, 1.0 / max(u_gamma, 0.2));
        out_col = vec4(v_color.rgb, v_color.a * a);
    }} else {{
        vec4 tex = texture(u_atlas, v_uv);
        out_col = vec4(tex.rgb, tex.a * v_color.a);
    }}
    if (u_crt > 0.5) {{
        float scan = 0.88 + 0.12 * sin(gl_FragCoord.y * 2.4);
        out_col.rgb *= scan;
    }}
    frag_color = out_col;
}}"
        );

        let program = unsafe {
            let prog = gl.create_program().map_err(|e| anyhow::anyhow!(e))?;
            let vs = Self::compile_shader(&gl, glow::VERTEX_SHADER, &vs_src)?;
            let fs = Self::compile_shader(&gl, glow::FRAGMENT_SHADER, &fs_src)?;
            gl.attach_shader(prog, vs);
            gl.attach_shader(prog, fs);
            gl.link_program(prog);
            if !gl.get_program_link_status(prog) {
                let err = gl.get_program_info_log(prog);
                anyhow::bail!("Shader link failed: {err}");
            }
            gl.delete_shader(vs);
            gl.delete_shader(fs);
            prog
        };

        let u_viewport = unsafe {
            gl.get_uniform_location(program, "u_viewport")
                .ok_or_else(|| anyhow::anyhow!("Missing u_viewport"))?
        };
        let u_atlas = unsafe {
            gl.get_uniform_location(program, "u_atlas")
                .ok_or_else(|| anyhow::anyhow!("Missing u_atlas"))?
        };
        let u_gamma = unsafe {
            gl.get_uniform_location(program, "u_gamma")
                .ok_or_else(|| anyhow::anyhow!("Missing u_gamma"))?
        };
        let u_crt = unsafe {
            gl.get_uniform_location(program, "u_crt")
                .ok_or_else(|| anyhow::anyhow!("Missing u_crt"))?
        };

        let (vao, vbo) = unsafe {
            let vao = gl.create_vertex_array().map_err(|e| anyhow::anyhow!(e))?;
            let vbo = gl.create_buffer().map_err(|e| anyhow::anyhow!(e))?;
            gl.bind_vertex_array(Some(vao));
            gl.bind_buffer(glow::ARRAY_BUFFER, Some(vbo));

            let stride = std::mem::size_of::<QuadInstance>() as i32;
            let mut offset = 0;

            // a_pos (loc 0)
            gl.enable_vertex_attrib_array(0);
            gl.vertex_attrib_pointer_f32(0, 2, glow::FLOAT, false, stride, offset);
            gl.vertex_attrib_divisor(0, 1);
            offset += 8;

            // a_size (loc 1)
            gl.enable_vertex_attrib_array(1);
            gl.vertex_attrib_pointer_f32(1, 2, glow::FLOAT, false, stride, offset);
            gl.vertex_attrib_divisor(1, 1);
            offset += 8;

            // a_uv_pos (loc 2)
            gl.enable_vertex_attrib_array(2);
            gl.vertex_attrib_pointer_f32(2, 2, glow::FLOAT, false, stride, offset);
            gl.vertex_attrib_divisor(2, 1);
            offset += 8;

            // a_uv_size (loc 3)
            gl.enable_vertex_attrib_array(3);
            gl.vertex_attrib_pointer_f32(3, 2, glow::FLOAT, false, stride, offset);
            gl.vertex_attrib_divisor(3, 1);
            offset += 8;

            // a_color (loc 4)
            gl.enable_vertex_attrib_array(4);
            gl.vertex_attrib_pointer_f32(4, 4, glow::FLOAT, false, stride, offset);
            gl.vertex_attrib_divisor(4, 1);
            offset += 16;

            // a_mode (loc 5)
            gl.enable_vertex_attrib_array(5);
            gl.vertex_attrib_pointer_f32(5, 1, glow::FLOAT, false, stride, offset);
            gl.vertex_attrib_divisor(5, 1);

            gl.bind_vertex_array(None);
            (vao, vbo)
        };

        let atlas = GlyphAtlas::new(
            &gl,
            &config.font_family,
            config.font_size,
            scale_factor,
            config.line_height,
            config.letter_spacing,
        )?;

        let bg_vs_src = format!(
            "{header}
out vec2 v_uv;
void main() {{
    vec2 corner = vec2(float(gl_VertexID & 1), float((gl_VertexID >> 1) & 1));
    v_uv = corner;
    gl_Position = vec4(corner * 2.0 - 1.0, 0.0, 1.0);
}}"
        );
        let bg_fs_src = format!(
            "{header}
in vec2 v_uv;
uniform vec2 u_viewport;
uniform vec3 u_accent;
uniform float u_shader;
uniform float u_has_tex;
uniform sampler2D u_tex;
uniform float u_tex_opacity;
out vec4 frag_color;

void main() {{
    vec4 col = vec4(0.0);
    if (u_has_tex > 0.5) {{
        vec2 uv = vec2(v_uv.x, 1.0 - v_uv.y);
        vec4 tex = texture(u_tex, uv);
        col = vec4(tex.rgb, tex.a * u_tex_opacity);
    }}
    if (u_shader > 0.5) {{
        vec2 px = v_uv * u_viewport;
        float gx = step(0.97, fract(px.x / 36.0));
        float gy = step(0.97, fract(px.y / 36.0));
        float grid = max(gx, gy) * 0.045;
        float glow = (1.0 - length(v_uv - vec2(0.5, 0.2)) * 1.1) * 0.06;
        float a = clamp(grid + max(glow, 0.0), 0.0, 0.14);
        col = vec4(mix(col.rgb, u_accent, 0.7), max(col.a, a));
    }}
    frag_color = col;
}}"
        );

        let bg_program = unsafe {
            let prog = gl.create_program().map_err(|e| anyhow::anyhow!(e))?;
            let vs = Self::compile_shader(&gl, glow::VERTEX_SHADER, &bg_vs_src)?;
            let fs = Self::compile_shader(&gl, glow::FRAGMENT_SHADER, &bg_fs_src)?;
            gl.attach_shader(prog, vs);
            gl.attach_shader(prog, fs);
            gl.link_program(prog);
            if !gl.get_program_link_status(prog) {
                let err = gl.get_program_info_log(prog);
                anyhow::bail!("BG shader link failed: {err}");
            }
            gl.delete_shader(vs);
            gl.delete_shader(fs);
            prog
        };

        let bg_u_viewport = unsafe { gl.get_uniform_location(bg_program, "u_viewport") };
        let bg_u_accent = unsafe { gl.get_uniform_location(bg_program, "u_accent") };
        let bg_u_shader = unsafe { gl.get_uniform_location(bg_program, "u_shader") };
        let bg_u_has_tex = unsafe { gl.get_uniform_location(bg_program, "u_has_tex") };
        let bg_u_tex = unsafe { gl.get_uniform_location(bg_program, "u_tex") };
        let bg_u_tex_opacity = unsafe { gl.get_uniform_location(bg_program, "u_tex_opacity") };

        Ok(Self {
            gl,
            program,
            vao,
            vbo,
            u_viewport,
            u_atlas,
            u_gamma,
            u_crt,
            bg_program,
            bg_u_viewport,
            bg_u_accent,
            bg_u_shader,
            bg_u_has_tex,
            bg_u_tex,
            bg_u_tex_opacity,
            bg_texture: None,
            bg_image_path_loaded: String::new(),
            atlas,
            cells_buf: Vec::with_capacity(4096),
            bg_instances: Vec::with_capacity(4096),
            fg_instances: Vec::with_capacity(4096),
        })
    }

    unsafe fn compile_shader(
        gl: &glow::Context,
        shader_type: u32,
        src: &str,
    ) -> anyhow::Result<glow::Shader> {
        unsafe {
            let shader = gl.create_shader(shader_type).map_err(|e| anyhow::anyhow!(e))?;
            gl.shader_source(shader, src);
            gl.compile_shader(shader);
            if !gl.get_shader_compile_status(shader) {
                let err = gl.get_shader_info_log(shader);
                anyhow::bail!("Shader compile failed: {err}");
            }
            Ok(shader)
        }
    }

    pub fn update_font(&mut self, config: &Config, scale_factor: f32) {
        self.atlas.reconfigure(
            &self.gl,
            &config.font_family,
            config.font_size,
            scale_factor,
            config.line_height,
            config.letter_spacing,
        );
        self.sync_bg_image(&config.bg_image_path);
    }

    fn sync_bg_image(&mut self, path: &str) {
        let trimmed = path.trim();
        if trimmed == self.bg_image_path_loaded {
            return;
        }
        self.bg_image_path_loaded = trimmed.to_string();
        if let Some(old) = self.bg_texture.take() {
            unsafe { self.gl.delete_texture(old); }
        }
        if trimmed.is_empty() {
            return;
        }
        let expanded = if let Some(rest) = trimmed.strip_prefix("~/") {
            dirs::home_dir()
                .map(|h| h.join(rest))
                .unwrap_or_else(|| std::path::PathBuf::from(trimmed))
        } else {
            std::path::PathBuf::from(trimmed)
        };
        if let Ok(pixbuf) = gtk4::gdk_pixbuf::Pixbuf::from_file(&expanded) {
            let pb = if pixbuf.has_alpha() {
                pixbuf
            } else {
                pixbuf.add_alpha(false, 0, 0, 0).unwrap_or(pixbuf)
            };
            let w = pb.width();
            let h = pb.height();
            let pixels = unsafe { pb.pixels() };
            let stride = pb.rowstride() as usize;
            let row_bytes = (w * 4) as usize;
            let mut tight = Vec::with_capacity(row_bytes * h as usize);
            for y in 0..h as usize {
                tight.extend_from_slice(&pixels[y * stride..y * stride + row_bytes]);
            }
            unsafe {
                if let Ok(tex) = self.gl.create_texture() {
                    self.gl.bind_texture(glow::TEXTURE_2D, Some(tex));
                    self.gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
                    self.gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
                    self.gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
                    self.gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);
                    self.gl.tex_image_2d(
                        glow::TEXTURE_2D,
                        0,
                        glow::RGBA8 as i32,
                        w,
                        h,
                        0,
                        glow::RGBA,
                        glow::UNSIGNED_BYTE,
                        glow::PixelUnpackData::Slice(Some(&tight)),
                    );
                    self.bg_texture = Some(tex);
                }
            }
        }
    }

    pub fn cell_metrics(&self) -> CellMetrics {
        self.atlas.metrics
    }

    #[allow(clippy::too_many_arguments)]
    pub fn render(
        &mut self,
        term: &Term<EventProxy>,
        config: &Config,
        theme: &Theme,
        viewport_w: i32,
        viewport_h: i32,
        scale_factor: f32,
        cursor_visible_phase: bool,
        is_focused: bool,
        bell_flash: f32,
        scroll_pixel_offset: f32,
        hovered_link: Option<(i32, usize, usize)>,
    ) {
        if viewport_w <= 0 || viewport_h <= 0 {
            return;
        }

        let vw = viewport_w as f32;
        let vh = viewport_h as f32;
        let pad_x = (config.padding_x * scale_factor).round();
        let pad_y = (config.padding_y * scale_factor).round() + scroll_pixel_offset;

        let metrics = self.atlas.metrics;
        let cw = metrics.width;
        let ch = metrics.height;

        self.bg_instances.clear();
        self.fg_instances.clear();

        let content = term.renderable_content();
        let display_offset = content.display_offset as i32;
        let selection = content.selection;
        let cursor = content.cursor;
        let colors = content.colors;

        // Reuse buffer across frames to avoid per-frame allocations
        self.cells_buf.clear();
        for indexed in content.display_iter {
            let point = indexed.point;
            let cell = indexed.cell;
            let is_selected = selection
                .as_ref()
                .is_some_and(|sel| sel.contains_cell(&indexed, point, cursor.shape));
            self.cells_buf.push(RenderCell {
                line: point.line.0,
                col: point.column.0,
                c: cell.c,
                fg: cell.fg,
                bg: cell.bg,
                flags: cell.flags,
                is_selected,
            });
        }

        // If the atlas overflowed previously, clear it cleanly before building quads.
        self.atlas.reset_if_full(&self.gl);

        for attempt in 0..2 {
            self.bg_instances.clear();
            self.fg_instances.clear();

            let len = self.cells_buf.len();
            let mut idx = 0;

            while idx < len {
                let cell = self.cells_buf[idx];

                if cell.flags.contains(CellFlags::WIDE_CHAR_SPACER)
                    || cell.flags.contains(CellFlags::LEADING_WIDE_CHAR_SPACER)
                {
                    idx += 1;
                    continue;
                }

                let row = cell.line + display_offset;
                if row < 0 {
                    idx += 1;
                    continue;
                }

                // Detect ligature run if enabled
                let mut run_len = 1usize;
                if config.enable_ligatures
                    && !cell.flags.contains(CellFlags::WIDE_CHAR)
                    && is_ligature_char(cell.c)
                {
                    let mut k = idx + 1;
                    while k < len && run_len < 8 {
                        let next = self.cells_buf[k];
                        if next.line == cell.line
                            && next.col == cell.col + run_len
                            && !next.flags.contains(CellFlags::WIDE_CHAR)
                            && next.fg == cell.fg
                            && next.flags == cell.flags
                            && is_ligature_char(next.c)
                        {
                            run_len += 1;
                            k += 1;
                        } else {
                            break;
                        }
                    }
                }

                if run_len >= 2 {
                    let mut seq_str = String::with_capacity(run_len);
                    for offset in 0..run_len {
                        let c = self.cells_buf[idx + offset];
                        seq_str.push(c.c);

                        let x = pad_x + c.col as f32 * cw;
                        let y = pad_y + row as f32 * ch;

                        let mut fg = Self::resolve_color(
                            c.fg,
                            theme,
                            colors,
                            false,
                            c.flags.contains(CellFlags::BOLD),
                            config.bold_is_bright,
                        );
                        let mut bg = Self::resolve_color(c.bg, theme, colors, true, false, false);
                        if c.flags.contains(CellFlags::INVERSE) {
                            std::mem::swap(&mut fg, &mut bg);
                        }
                        let has_explicit_bg = !matches!(c.bg, AnsiColor::Named(NamedColor::Background))
                            || c.flags.contains(CellFlags::INVERSE);
                        if c.is_selected {
                            bg = theme.selection_bg;
                        }
                        if c.is_selected || has_explicit_bg {
                            self.bg_instances.push(QuadInstance {
                                pos: [x, y],
                                size: [cw, ch],
                                uv_pos: [0.0, 0.0],
                                uv_size: [0.0, 0.0],
                                color: bg.to_f32_rgba(if c.is_selected { 0.92 } else { 1.0 }),
                                mode: 0.0,
                            });
                        }
                        let is_link = hovered_link.is_some_and(|(hl, sc, ec)| {
                            hl == c.line && c.col >= sc && c.col <= ec
                        });
                        if is_link || c.flags.intersects(CellFlags::UNDERLINE | CellFlags::DOUBLE_UNDERLINE | CellFlags::UNDERCURL) {
                            let ucol = if is_link { theme.accent } else { fg };
                            self.fg_instances.push(QuadInstance {
                                pos: [x, y + metrics.underline_offset],
                                size: [cw, metrics.stroke_thickness],
                                uv_pos: [0.0, 0.0],
                                uv_size: [0.0, 0.0],
                                color: ucol.to_f32_rgba(1.0),
                                mode: 0.0,
                            });
                        }
                    }

                    let mut fg = Self::resolve_color(
                        cell.fg,
                        theme,
                        colors,
                        false,
                        cell.flags.contains(CellFlags::BOLD),
                        config.bold_is_bright,
                    );
                    if cell.flags.contains(CellFlags::INVERSE) {
                        fg = Self::resolve_color(cell.bg, theme, colors, true, false, false);
                    }
                    if cell.flags.contains(CellFlags::DIM) {
                        fg.r = (fg.r as f32 * 0.65) as u8;
                        fg.g = (fg.g as f32 * 0.65) as u8;
                        fg.b = (fg.b as f32 * 0.65) as u8;
                    }

                    let base_x = pad_x + cell.col as f32 * cw;
                    let base_y = pad_y + row as f32 * ch;
                    let glyphs = self.atlas.get_or_insert_sequence(
                        &self.gl,
                        &seq_str,
                        cell.flags.contains(CellFlags::BOLD),
                        cell.flags.contains(CellFlags::ITALIC),
                    );
                    for (gx_off, glyph) in glyphs {
                        if glyph.width > 0.0 && glyph.height > 0.0 {
                            self.fg_instances.push(QuadInstance {
                                pos: [base_x + gx_off + glyph.left, base_y + metrics.ascent - glyph.top],
                                size: [glyph.width, glyph.height],
                                uv_pos: [glyph.uv_x, glyph.uv_y],
                                uv_size: [glyph.uv_w, glyph.uv_h],
                                color: fg.to_f32_rgba(1.0),
                                mode: if glyph.is_color { 2.0 } else { 1.0 },
                            });
                        }
                    }

                    if self.atlas.is_full() && attempt == 0 {
                        self.atlas.reset_if_full(&self.gl);
                        break;
                    }

                    idx += run_len;
                    continue;
                }

                let col = cell.col;
                let x = pad_x + col as f32 * cw;
                let y = pad_y + row as f32 * ch;
                let cell_span = if cell.flags.contains(CellFlags::WIDE_CHAR) {
                    2.0
                } else {
                    1.0
                };

                let mut fg = Self::resolve_color(cell.fg, theme, colors, false, cell.flags.contains(CellFlags::BOLD), config.bold_is_bright);
                let mut bg = Self::resolve_color(cell.bg, theme, colors, true, false, false);

                if cell.flags.contains(CellFlags::INVERSE) {
                    std::mem::swap(&mut fg, &mut bg);
                }

                if cell.flags.contains(CellFlags::DIM) {
                    fg.r = (fg.r as f32 * 0.65) as u8;
                    fg.g = (fg.g as f32 * 0.65) as u8;
                    fg.b = (fg.b as f32 * 0.65) as u8;
                }

                let has_explicit_bg = !matches!(cell.bg, AnsiColor::Named(NamedColor::Background))
                    || cell.flags.contains(CellFlags::INVERSE);

                if cell.is_selected {
                    bg = theme.selection_bg;
                    if let Some(sfg) = theme.selection_fg {
                        fg = sfg;
                    }
                }

                if cell.is_selected || has_explicit_bg {
                    self.bg_instances.push(QuadInstance {
                        pos: [x, y],
                        size: [cw * cell_span, ch],
                        uv_pos: [0.0, 0.0],
                        uv_size: [0.0, 0.0],
                        color: bg.to_f32_rgba(if cell.is_selected { 0.92 } else { 1.0 }),
                        mode: 0.0,
                    });
                }

                let is_link = hovered_link.is_some_and(|(hl, sc, ec)| {
                    hl == cell.line && col >= sc && col <= ec
                });

                // Decorations: underline / strikeout / hovered link
                if is_link || cell.flags.intersects(CellFlags::UNDERLINE | CellFlags::DOUBLE_UNDERLINE | CellFlags::UNDERCURL | CellFlags::DOTTED_UNDERLINE | CellFlags::DASHED_UNDERLINE) {
                    let ucol = if is_link { theme.accent } else { fg };
                    self.fg_instances.push(QuadInstance {
                        pos: [x, y + metrics.underline_offset],
                        size: [cw * cell_span, metrics.stroke_thickness],
                        uv_pos: [0.0, 0.0],
                        uv_size: [0.0, 0.0],
                        color: ucol.to_f32_rgba(1.0),
                        mode: 0.0,
                    });
                }
                if cell.flags.contains(CellFlags::STRIKEOUT) {
                    self.fg_instances.push(QuadInstance {
                        pos: [x, y + metrics.strikeout_offset],
                        size: [cw * cell_span, metrics.stroke_thickness],
                        uv_pos: [0.0, 0.0],
                        uv_size: [0.0, 0.0],
                        color: fg.to_f32_rgba(1.0),
                        mode: 0.0,
                    });
                }

                if !cell.flags.contains(CellFlags::HIDDEN) && cell.c != ' ' && cell.c != '\0' {
                    let key = GlyphKey {
                        ch: cell.c,
                        bold: cell.flags.contains(CellFlags::BOLD),
                        italic: cell.flags.contains(CellFlags::ITALIC),
                    };
                    if let Some(glyph) = self.atlas.get_or_insert(&self.gl, key) {
                        if glyph.width > 0.0 && glyph.height > 0.0 {
                            let gx = x + glyph.left;
                            let gy = y + metrics.ascent - glyph.top;
                            self.fg_instances.push(QuadInstance {
                                pos: [gx, gy],
                                size: [glyph.width, glyph.height],
                                uv_pos: [glyph.uv_x, glyph.uv_y],
                                uv_size: [glyph.uv_w, glyph.uv_h],
                                color: fg.to_f32_rgba(1.0),
                                mode: if glyph.is_color { 2.0 } else { 1.0 },
                            });
                        }
                    } else if self.atlas.is_full() && attempt == 0 {
                        self.atlas.reset_if_full(&self.gl);
                        break;
                    }
                }
                idx += 1;
            }

            if idx >= len || !self.atlas.is_full() {
                break;
            }
        }

        // Cursor rendering
        self.push_cursor(
            term,
            &cursor,
            display_offset,
            pad_x,
            pad_y,
            cw,
            ch,
            scale_factor,
            config,
            theme,
            cursor_visible_phase,
            is_focused,
        );

        // Visual bell overlay
        if bell_flash > 0.005 {
            self.fg_instances.push(QuadInstance {
                pos: [0.0, 0.0],
                size: [vw, vh],
                uv_pos: [0.0, 0.0],
                uv_size: [0.0, 0.0],
                color: theme.accent.to_f32_rgba(bell_flash * 0.18),
                mode: 0.0,
            });
        }

        // Execute GPU draw calls
        unsafe {
            self.gl.viewport(0, 0, viewport_w, viewport_h);
            let bg_rgba = theme.background.to_f32_rgba(config.background_opacity);
            self.gl.clear_color(
                bg_rgba[0] * bg_rgba[3],
                bg_rgba[1] * bg_rgba[3],
                bg_rgba[2] * bg_rgba[3],
                bg_rgba[3],
            );
            self.gl.clear(glow::COLOR_BUFFER_BIT);

            self.gl.enable(glow::BLEND);
            self.gl
                .blend_func(glow::SRC_ALPHA, glow::ONE_MINUS_SRC_ALPHA);

            if config.bg_shader || self.bg_texture.is_some() {
                self.gl.use_program(Some(self.bg_program));
                if let Some(loc) = &self.bg_u_viewport {
                    self.gl.uniform_2_f32(Some(loc), vw, vh);
                }
                let acc = theme.accent.to_f32_rgba(1.0);
                if let Some(loc) = &self.bg_u_accent {
                    self.gl.uniform_3_f32(Some(loc), acc[0], acc[1], acc[2]);
                }
                if let Some(loc) = &self.bg_u_shader {
                    self.gl.uniform_1_f32(Some(loc), if config.bg_shader { 1.0 } else { 0.0 });
                }
                if let Some(loc) = &self.bg_u_has_tex {
                    self.gl.uniform_1_f32(Some(loc), if self.bg_texture.is_some() { 1.0 } else { 0.0 });
                }
                if let Some(loc) = &self.bg_u_tex_opacity {
                    self.gl.uniform_1_f32(Some(loc), config.bg_image_opacity);
                }
                if let Some(loc) = &self.bg_u_tex {
                    self.gl.uniform_1_i32(Some(loc), 0);
                }
                self.gl.active_texture(glow::TEXTURE0);
                self.gl.bind_texture(glow::TEXTURE_2D, self.bg_texture);
                self.gl.bind_vertex_array(Some(self.vao));
                self.gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            }

            self.gl.use_program(Some(self.program));
            self.gl.uniform_2_f32(Some(&self.u_viewport), vw, vh);
            self.gl.uniform_1_i32(Some(&self.u_atlas), 0);
            self.gl.uniform_1_f32(Some(&self.u_gamma), config.text_gamma);
            self.gl
                .uniform_1_f32(Some(&self.u_crt), if config.crt_effect { 1.0 } else { 0.0 });

            self.gl.active_texture(glow::TEXTURE0);
            self.gl
                .bind_texture(glow::TEXTURE_2D, Some(self.atlas.texture));
            self.gl.bind_vertex_array(Some(self.vao));
            self.gl.bind_buffer(glow::ARRAY_BUFFER, Some(self.vbo));

            if !self.bg_instances.is_empty() {
                let bytes = std::slice::from_raw_parts(
                    self.bg_instances.as_ptr().cast::<u8>(),
                    std::mem::size_of_val(self.bg_instances.as_slice()),
                );
                self.gl
                    .buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STREAM_DRAW);
                self.gl
                    .draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 4, self.bg_instances.len() as i32);
            }

            if !self.fg_instances.is_empty() {
                let bytes = std::slice::from_raw_parts(
                    self.fg_instances.as_ptr().cast::<u8>(),
                    std::mem::size_of_val(self.fg_instances.as_slice()),
                );
                self.gl
                    .buffer_data_u8_slice(glow::ARRAY_BUFFER, bytes, glow::STREAM_DRAW);
                self.gl
                    .draw_arrays_instanced(glow::TRIANGLE_STRIP, 0, 4, self.fg_instances.len() as i32);
            }

            self.gl.bind_vertex_array(None);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn push_cursor(
        &mut self,
        _term: &Term<EventProxy>,
        cursor: &RenderableCursor,
        display_offset: i32,
        pad_x: f32,
        pad_y: f32,
        cw: f32,
        ch: f32,
        scale_factor: f32,
        config: &Config,
        theme: &Theme,
        cursor_visible_phase: bool,
        is_focused: bool,
    ) {
        if cursor.shape == CursorShape::Hidden {
            return;
        }
        if config.cursor_blink && is_focused && !cursor_visible_phase {
            return;
        }

        let row = cursor.point.line.0 + display_offset;
        if row < 0 {
            return;
        }
        let col = cursor.point.column.0;
        let x = pad_x + col as f32 * cw;
        let y = pad_y + row as f32 * ch;

        let effective_style = match cursor.shape {
            CursorShape::Block => match config.cursor_style {
                CursorStyle::Block => CursorShape::Block,
                CursorStyle::Underline => CursorShape::Underline,
                CursorStyle::Beam => CursorShape::Beam,
            },
            other => other,
        };

        let color = theme.cursor.to_f32_rgba(if is_focused { 0.85 } else { 0.5 });
        let thickness = (2.0 * scale_factor).round().max(1.0);

        match effective_style {
            CursorShape::Block if is_focused => {
                self.bg_instances.push(QuadInstance {
                    pos: [x, y],
                    size: [cw, ch],
                    uv_pos: [0.0, 0.0],
                    uv_size: [0.0, 0.0],
                    color,
                    mode: 0.0,
                });
            }
            CursorShape::Block | CursorShape::HollowBlock => {
                // Hollow outline when unfocused
                let rects = [
                    ([x, y], [cw, thickness]),
                    ([x, y + ch - thickness], [cw, thickness]),
                    ([x, y], [thickness, ch]),
                    ([x + cw - thickness, y], [thickness, ch]),
                ];
                for (pos, size) in rects {
                    self.fg_instances.push(QuadInstance {
                        pos,
                        size,
                        uv_pos: [0.0, 0.0],
                        uv_size: [0.0, 0.0],
                        color,
                        mode: 0.0,
                    });
                }
            }
            CursorShape::Underline => {
                self.fg_instances.push(QuadInstance {
                    pos: [x, y + ch - thickness],
                    size: [cw, thickness],
                    uv_pos: [0.0, 0.0],
                    uv_size: [0.0, 0.0],
                    color,
                    mode: 0.0,
                });
            }
            CursorShape::Beam => {
                self.fg_instances.push(QuadInstance {
                    pos: [x, y],
                    size: [thickness, ch],
                    uv_pos: [0.0, 0.0],
                    uv_size: [0.0, 0.0],
                    color,
                    mode: 0.0,
                });
            }
            CursorShape::Hidden => {}
        }
    }

    fn resolve_color(
        color: AnsiColor,
        theme: &Theme,
        overrides: &alacritty_terminal::term::color::Colors,
        is_bg: bool,
        is_bold: bool,
        bold_is_bright: bool,
    ) -> RgbColor {
        match color {
            AnsiColor::Spec(rgb) => RgbColor::new(rgb.r, rgb.g, rgb.b),
            AnsiColor::Named(named) => {
                if let Some(rgb) = overrides[named] {
                    return RgbColor::new(rgb.r, rgb.g, rgb.b);
                }
                match named {
                    NamedColor::Foreground | NamedColor::BrightForeground => theme.foreground,
                    NamedColor::Background => theme.background,
                    NamedColor::Cursor => theme.cursor,
                    NamedColor::Black => {
                        if !is_bg && is_bold && bold_is_bright {
                            theme.palette[8]
                        } else {
                            theme.palette[0]
                        }
                    }
                    NamedColor::Red => {
                        if !is_bg && is_bold && bold_is_bright {
                            theme.palette[9]
                        } else {
                            theme.palette[1]
                        }
                    }
                    NamedColor::Green => {
                        if !is_bg && is_bold && bold_is_bright {
                            theme.palette[10]
                        } else {
                            theme.palette[2]
                        }
                    }
                    NamedColor::Yellow => {
                        if !is_bg && is_bold && bold_is_bright {
                            theme.palette[11]
                        } else {
                            theme.palette[3]
                        }
                    }
                    NamedColor::Blue => {
                        if !is_bg && is_bold && bold_is_bright {
                            theme.palette[12]
                        } else {
                            theme.palette[4]
                        }
                    }
                    NamedColor::Magenta => {
                        if !is_bg && is_bold && bold_is_bright {
                            theme.palette[13]
                        } else {
                            theme.palette[5]
                        }
                    }
                    NamedColor::Cyan => {
                        if !is_bg && is_bold && bold_is_bright {
                            theme.palette[14]
                        } else {
                            theme.palette[6]
                        }
                    }
                    NamedColor::White => {
                        if !is_bg && is_bold && bold_is_bright {
                            theme.palette[15]
                        } else {
                            theme.palette[7]
                        }
                    }
                    NamedColor::BrightBlack => theme.palette[8],
                    NamedColor::BrightRed => theme.palette[9],
                    NamedColor::BrightGreen => theme.palette[10],
                    NamedColor::BrightYellow => theme.palette[11],
                    NamedColor::BrightBlue => theme.palette[12],
                    NamedColor::BrightMagenta => theme.palette[13],
                    NamedColor::BrightCyan => theme.palette[14],
                    NamedColor::BrightWhite => theme.palette[15],
                    NamedColor::DimBlack => theme.palette[0],
                    NamedColor::DimRed => theme.palette[1],
                    NamedColor::DimGreen => theme.palette[2],
                    NamedColor::DimYellow => theme.palette[3],
                    NamedColor::DimBlue => theme.palette[4],
                    NamedColor::DimMagenta => theme.palette[5],
                    NamedColor::DimCyan => theme.palette[6],
                    NamedColor::DimWhite => theme.palette[7],
                    NamedColor::DimForeground => theme.foreground,
                }
            }
            AnsiColor::Indexed(idx) => {
                if let Some(rgb) = overrides[idx as usize] {
                    return RgbColor::new(rgb.r, rgb.g, rgb.b);
                }
                if idx < 16 {
                    let i = if !is_bg && is_bold && bold_is_bright && idx < 8 {
                        idx as usize + 8
                    } else {
                        idx as usize
                    };
                    theme.palette[i]
                } else if idx < 232 {
                    let idx = idx - 16;
                    let r = (idx / 36) % 6;
                    let g = (idx / 6) % 6;
                    let b = idx % 6;
                    let map = |v: u8| if v == 0 { 0 } else { 55 + v * 40 };
                    RgbColor::new(map(r), map(g), map(b))
                } else {
                    let gray = 8 + (idx - 232) * 10;
                    RgbColor::new(gray, gray, gray)
                }
            }
        }
    }

    pub fn destroy(&self) {
        self.atlas.destroy(&self.gl);
        unsafe {
            if let Some(tex) = self.bg_texture {
                self.gl.delete_texture(tex);
            }
            self.gl.delete_program(self.bg_program);
            self.gl.delete_buffer(self.vbo);
            self.gl.delete_vertex_array(self.vao);
            self.gl.delete_program(self.program);
        }
    }
}

fn is_ligature_char(c: char) -> bool {
    matches!(
        c,
        '-' | '=' | '!' | '<' | '>' | '&' | '|' | ':' | '/' | '*' | '.' | '+' | '~' | '^' | '?' | '#'
    )
}
