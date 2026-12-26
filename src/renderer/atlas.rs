use std::cell::RefCell;
use std::collections::HashMap;
use cosmic_text::{
    Attrs, Buffer, Family, FontSystem, Metrics, Shaping, Style, SwashCache, SwashContent, Weight,
};
use glow::HasContext;

thread_local! {
    static SHARED_FONT_SYSTEM: RefCell<FontSystem> = RefCell::new(FontSystem::new());
}

fn with_font_system<R>(f: impl FnOnce(&mut FontSystem) -> R) -> R {
    SHARED_FONT_SYSTEM.with(|fs| f(&mut fs.borrow_mut()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GlyphKey {
    pub ch: char,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SequenceKey {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct CachedGlyph {
    pub uv_x: f32,
    pub uv_y: f32,
    pub uv_w: f32,
    pub uv_h: f32,
    pub width: f32,
    pub height: f32,
    pub left: f32,
    pub top: f32,
    pub is_color: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct CellMetrics {
    pub width: f32,
    pub height: f32,
    pub ascent: f32,
    pub underline_offset: f32,
    pub strikeout_offset: f32,
    pub stroke_thickness: f32,
}

pub struct GlyphAtlas {
    pub texture: glow::Texture,
    pub atlas_size: i32,
    cursor_x: i32,
    cursor_y: i32,
    row_height: i32,
    swash_cache: SwashCache,
    cache: HashMap<GlyphKey, CachedGlyph>,
    seq_cache: HashMap<SequenceKey, Vec<(f32, CachedGlyph)>>,
    atlas_full: bool,
    font_family: String,
    font_size_px: f32,
    line_height_mult: f32,
    letter_spacing_px: f32,
    pub metrics: CellMetrics,
}

impl GlyphAtlas {
    pub fn new(
        gl: &glow::Context,
        font_family: &str,
        font_size_pt: f32,
        scale_factor: f32,
        line_height_mult: f32,
        letter_spacing_px: f32,
    ) -> anyhow::Result<Self> {
        let atlas_size = 2048;
        let texture = unsafe {
            let tex = gl.create_texture().map_err(|e| anyhow::anyhow!(e))?;
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MIN_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_MAG_FILTER,
                glow::LINEAR as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_S,
                glow::CLAMP_TO_EDGE as i32,
            );
            gl.tex_parameter_i32(
                glow::TEXTURE_2D,
                glow::TEXTURE_WRAP_T,
                glow::CLAMP_TO_EDGE as i32,
            );
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                atlas_size,
                atlas_size,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            tex
        };

        let swash_cache = SwashCache::new();
        let font_size_px = (font_size_pt * (96.0 / 72.0) * scale_factor).max(6.0);

        let metrics = with_font_system(|font_system| {
            Self::compute_metrics(
                font_system,
                font_family,
                font_size_px,
                line_height_mult,
                letter_spacing_px * scale_factor,
            )
        });

        Ok(Self {
            texture,
            atlas_size,
            cursor_x: 1,
            cursor_y: 1,
            row_height: 0,
            swash_cache,
            cache: HashMap::new(),
            seq_cache: HashMap::new(),
            atlas_full: false,
            font_family: font_family.to_string(),
            font_size_px,
            line_height_mult,
            letter_spacing_px: letter_spacing_px * scale_factor,
            metrics,
        })
    }

    pub fn list_monospace_fonts() -> Vec<String> {
        let mut names: Vec<String> = with_font_system(|fs| {
            fs.db()
                .faces()
                .filter(|f| f.monospaced)
                .filter_map(|f| f.families.first().map(|(name, _)| name.clone()))
                .collect()
        });
        names.sort();
        names.dedup();
        if names.is_empty() {
            names.push("Monospace".to_string());
        }
        names
    }

    pub fn reconfigure(
        &mut self,
        gl: &glow::Context,
        font_family: &str,
        font_size_pt: f32,
        scale_factor: f32,
        line_height_mult: f32,
        letter_spacing_px: f32,
    ) {
        let new_px = (font_size_pt * (96.0 / 72.0) * scale_factor).max(6.0);
        let new_ls = letter_spacing_px * scale_factor;

        if self.font_family == font_family
            && (self.font_size_px - new_px).abs() < 0.05
            && (self.line_height_mult - line_height_mult).abs() < 0.005
            && (self.letter_spacing_px - new_ls).abs() < 0.05
        {
            return;
        }

        self.font_family = font_family.to_string();
        self.font_size_px = new_px;
        self.line_height_mult = line_height_mult;
        self.letter_spacing_px = new_ls;
        self.metrics = with_font_system(|font_system| {
            Self::compute_metrics(font_system, font_family, new_px, line_height_mult, new_ls)
        });
        self.clear_atlas(gl);
    }

    pub fn is_full(&self) -> bool {
        self.atlas_full
    }

    pub fn reset_if_full(&mut self, gl: &glow::Context) -> bool {
        if self.atlas_full {
            self.clear_atlas(gl);
            return true;
        }
        false
    }

    fn clear_atlas(&mut self, gl: &glow::Context) {
        self.cache.clear();
        self.seq_cache.clear();
        self.cursor_x = 1;
        self.cursor_y = 1;
        self.row_height = 0;
        self.atlas_full = false;
        unsafe {
            gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
            // Re-allocate backing storage with NULL data instead of allocating a 16MB CPU zero buffer.
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                self.atlas_size,
                self.atlas_size,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
        }
    }

    fn resolve_monospace_family<'a>(font_system: &FontSystem, requested: &'a str) -> Family<'a> {
        let req = requested.trim();
        if !req.is_empty() && !req.eq_ignore_ascii_case("monospace") {
            let exists = font_system.db().faces().any(|f| {
                f.families
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case(req))
            });
            if exists {
                return Family::Name(req);
            }
        }
        for fallback in ["JetBrains Mono", "Adwaita Mono", "DejaVu Sans Mono", "Liberation Mono"] {
            let exists = font_system.db().faces().any(|f| {
                f.families
                    .iter()
                    .any(|(name, _)| name.eq_ignore_ascii_case(fallback))
            });
            if exists {
                return Family::Name(fallback);
            }
        }
        Family::Monospace
    }

    fn compute_metrics(
        font_system: &mut FontSystem,
        font_family: &str,
        font_size_px: f32,
        line_height_mult: f32,
        letter_spacing_px: f32,
    ) -> CellMetrics {
        let raw_line_h = (font_size_px * line_height_mult).ceil().max(8.0);
        let metrics = Metrics::new(font_size_px, raw_line_h);
        let mut buffer = Buffer::new(font_system, metrics);
        let family = Self::resolve_monospace_family(font_system, font_family);
        buffer.set_text(
            "0",
            &Attrs::new().family(family),
            Shaping::Advanced,
            None,
        );
        buffer.shape_until_scroll(font_system, false);

        let mut advance_w = (font_size_px * 0.6).ceil();
        let mut ascent = (font_size_px * 0.85).ceil();

        for run in buffer.layout_runs() {
            ascent = run.line_y;
            if let Some(glyph) = run.glyphs.first() {
                if glyph.w > 1.0 {
                    advance_w = glyph.w;
                }
            }
        }

        let cell_width = (advance_w + letter_spacing_px).round().max(4.0);
        let cell_height = raw_line_h.round().max(6.0);
        let stroke = (font_size_px / 14.0).max(1.0).round();

        CellMetrics {
            width: cell_width,
            height: cell_height,
            ascent,
            underline_offset: (ascent + stroke * 2.0).min(cell_height - stroke),
            strikeout_offset: (ascent * 0.62).round(),
            stroke_thickness: stroke,
        }
    }

    pub fn get_or_insert(
        &mut self,
        gl: &glow::Context,
        key: GlyphKey,
    ) -> Option<CachedGlyph> {
        if let Some(cached) = self.cache.get(&key) {
            return Some(*cached);
        }

        if key.ch == ' ' || key.ch == '\0' {
            let empty = CachedGlyph {
                uv_x: 0.0,
                uv_y: 0.0,
                uv_w: 0.0,
                uv_h: 0.0,
                width: 0.0,
                height: 0.0,
                left: 0.0,
                top: 0.0,
                is_color: false,
            };
            self.cache.insert(key, empty);
            return Some(empty);
        }

        let metrics = Metrics::new(self.font_size_px, self.metrics.height);
        let font_family = &self.font_family;
        let swash_cache = &mut self.swash_cache;
        let mut rasterized = None;

        with_font_system(|font_system| {
            let mut buffer = Buffer::new(font_system, metrics);
            let family = Self::resolve_monospace_family(font_system, font_family);

            let mut attrs = Attrs::new().family(family);
            if key.bold {
                attrs = attrs.weight(Weight::BOLD);
            }
            if key.italic {
                attrs = attrs.style(Style::Italic);
            }

            let mut utf8 = [0u8; 4];
            let s = key.ch.encode_utf8(&mut utf8);
            buffer.set_text(s, &attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(font_system, false);

            for run in buffer.layout_runs() {
                if let Some(glyph) = run.glyphs.first() {
                    let phys = glyph.physical((0.0, 0.0), 1.0);
                    if let Some(image) = swash_cache.get_image(font_system, phys.cache_key) {
                        let placement = image.placement;
                        let w = placement.width as i32;
                        let h = placement.height as i32;
                        if w > 0 && h > 0 {
                            let is_color = matches!(image.content, SwashContent::Color);
                            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
                            match image.content {
                                SwashContent::Mask => {
                                    for &a in &image.data {
                                        rgba.extend_from_slice(&[255, 255, 255, a]);
                                    }
                                }
                                SwashContent::Color => {
                                    rgba.extend_from_slice(&image.data);
                                }
                                SwashContent::SubpixelMask => {
                                    for chunk in image.data.chunks_exact(3) {
                                        let a = ((chunk[0] as u16 + chunk[1] as u16 + chunk[2] as u16) / 3) as u8;
                                        rgba.extend_from_slice(&[chunk[0], chunk[1], chunk[2], a]);
                                    }
                                }
                            }
                            rasterized = Some((w, h, placement.left as f32, placement.top as f32, is_color, rgba));
                        }
                    }
                }
                break;
            }
        });

        let mut found = None;
        if let Some((w, h, left, top, is_color, rgba)) = rasterized {
            if self.cursor_x + w + 1 >= self.atlas_size {
                self.cursor_x = 1;
                self.cursor_y += self.row_height + 1;
                self.row_height = 0;
            }
            if self.cursor_y + h + 1 >= self.atlas_size {
                self.atlas_full = true;
                return None;
            }

            let ax = self.cursor_x;
            let ay = self.cursor_y;
            self.cursor_x += w + 1;
            self.row_height = self.row_height.max(h);

            unsafe {
                gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
                gl.tex_sub_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    ax,
                    ay,
                    w,
                    h,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(&rgba)),
                );
            }

            let inv = 1.0 / self.atlas_size as f32;
            found = Some(CachedGlyph {
                uv_x: ax as f32 * inv,
                uv_y: ay as f32 * inv,
                uv_w: w as f32 * inv,
                uv_h: h as f32 * inv,
                width: w as f32,
                height: h as f32,
                left,
                top,
                is_color,
            });
        }

        let entry = found.unwrap_or(CachedGlyph {
            uv_x: 0.0,
            uv_y: 0.0,
            uv_w: 0.0,
            uv_h: 0.0,
            width: 0.0,
            height: 0.0,
            left: 0.0,
            top: 0.0,
            is_color: false,
        });
        self.cache.insert(key, entry);
        Some(entry)
    }

    pub fn get_or_insert_sequence(
        &mut self,
        gl: &glow::Context,
        text: &str,
        bold: bool,
        italic: bool,
    ) -> Vec<(f32, CachedGlyph)> {
        let key = SequenceKey {
            text: text.to_string(),
            bold,
            italic,
        };
        if let Some(cached) = self.seq_cache.get(&key) {
            return cached.clone();
        }

        let metrics = Metrics::new(self.font_size_px, self.metrics.height);
        let font_family = &self.font_family;
        let swash_cache = &mut self.swash_cache;
        let mut rasterized = Vec::new();

        with_font_system(|font_system| {
            let mut buffer = Buffer::new(font_system, metrics);
            let family = Self::resolve_monospace_family(font_system, font_family);

            let mut attrs = Attrs::new().family(family);
            if bold {
                attrs = attrs.weight(Weight::BOLD);
            }
            if italic {
                attrs = attrs.style(Style::Italic);
            }

            buffer.set_text(text, &attrs, Shaping::Advanced, None);
            buffer.shape_until_scroll(font_system, false);

            for run in buffer.layout_runs() {
                for glyph in run.glyphs.iter() {
                    let phys = glyph.physical((0.0, 0.0), 1.0);
                    if let Some(image) = swash_cache.get_image(font_system, phys.cache_key) {
                        let placement = image.placement;
                        let w = placement.width as i32;
                        let h = placement.height as i32;
                        if w > 0 && h > 0 {
                            let is_color = matches!(image.content, SwashContent::Color);
                            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
                            match image.content {
                                SwashContent::Mask => {
                                    for &a in &image.data {
                                        rgba.extend_from_slice(&[255, 255, 255, a]);
                                    }
                                }
                                SwashContent::Color => {
                                    rgba.extend_from_slice(&image.data);
                                }
                                SwashContent::SubpixelMask => {
                                    for chunk in image.data.chunks_exact(3) {
                                        let a = ((chunk[0] as u16 + chunk[1] as u16 + chunk[2] as u16) / 3) as u8;
                                        rgba.extend_from_slice(&[chunk[0], chunk[1], chunk[2], a]);
                                    }
                                }
                            }
                            rasterized.push((
                                glyph.x,
                                w,
                                h,
                                placement.left as f32,
                                placement.top as f32,
                                is_color,
                                rgba,
                            ));
                        }
                    }
                }
                break;
            }
        });

        let mut out = Vec::with_capacity(rasterized.len());
        for (gx, w, h, left, top, is_color, rgba) in rasterized {
            if self.cursor_x + w + 1 >= self.atlas_size {
                self.cursor_x = 1;
                self.cursor_y += self.row_height + 1;
                self.row_height = 0;
            }
            if self.cursor_y + h + 1 >= self.atlas_size {
                self.atlas_full = true;
                return Vec::new();
            }

            let ax = self.cursor_x;
            let ay = self.cursor_y;
            self.cursor_x += w + 1;
            self.row_height = self.row_height.max(h);

            unsafe {
                gl.bind_texture(glow::TEXTURE_2D, Some(self.texture));
                gl.tex_sub_image_2d(
                    glow::TEXTURE_2D,
                    0,
                    ax,
                    ay,
                    w,
                    h,
                    glow::RGBA,
                    glow::UNSIGNED_BYTE,
                    glow::PixelUnpackData::Slice(Some(&rgba)),
                );
            }

            let inv = 1.0 / self.atlas_size as f32;
            out.push((
                gx,
                CachedGlyph {
                    uv_x: ax as f32 * inv,
                    uv_y: ay as f32 * inv,
                    uv_w: w as f32 * inv,
                    uv_h: h as f32 * inv,
                    width: w as f32,
                    height: h as f32,
                    left,
                    top,
                    is_color,
                },
            ));
        }

        self.seq_cache.insert(key, out.clone());
        out
    }

    pub fn destroy(&self, gl: &glow::Context) {
        unsafe {
            gl.delete_texture(self.texture);
        }
    }
}
