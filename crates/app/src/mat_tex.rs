// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Textures of materials in the realistic 3D style. Reads the texture slots from the model,
//! hands the images to the renderer (`ddc_render::texture::publish`) and tells the scene builders
//! which texture layer a face takes. The renderer reads the layer from the face tag; styles other
//! than realistic ignore it. Images are PNG or JPEG. A material without a slot takes its library
//! look (`ddc_model::material_look`): a built-in texture tinted to the look colour, one layer per
//! look, so many material names share few layers. Images are made only once a realistic view is
//! on screen; the element query runs once per model revision.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use ddc_model::{MaterialTextureRow, TextureSource};
use ddc_render::texture::{self, TexLayer, TextureSet, MAX_LAYERS};

use crate::editor::Editor;

/// Largest image side taken from a file; bigger ones are refused, not scaled.
const MAX_SIDE: u32 = 8192;

/// Texture layer per element and per wall layer.
#[derive(Clone, Default, Debug)]
pub struct Layers {
    elem: HashMap<(&'static str, i64), u8>,
    /// Typed parts (solids) whose material is a finish: the look colour in every style.
    elem_rgb: HashMap<(&'static str, i64), ([u8; 3], bool)>,
    wall: HashMap<(i64, usize), u8>,
    /// Wall type layers drawn with their library look (finishes keep their shaded colour).
    wall_look: HashMap<(i64, usize), u8>,
    /// Layer stacks of slabs, ceilings and roofs, top first: thickness and what the layer wears.
    stack: HashMap<(&'static str, i64), Vec<(f32, Face)>>,
    /// Painted wall layers past the shader's table: their plain colour.
    wall_rgb: HashMap<(i64, usize), [u8; 3]>,
    /// Wall types with at least one textured layer.
    wall_types: HashSet<i64>,
    /// Colour of each layer whose material was given one (`TextureSet::paint`).
    paint: Vec<Option<[u8; 3]>>,
    /// Every material somebody gave a colour, read once per call of `layers`.
    painted: HashMap<String, u32>,
}

/// What one layer of a stack wears.
#[derive(Clone, Copy, Debug, PartialEq, Hash)]
enum Face {
    /// The element's own tag.
    Plain,
    Layer(u8),
    Rgb([u8; 3]),
}

impl Layers {
    /// Equal tables give equal numbers, in whatever order the maps hold them.
    pub fn fingerprint(&self) -> u64 {
        use std::hash::{BuildHasher, BuildHasherDefault, Hash};
        let h = BuildHasherDefault::<std::collections::hash_map::DefaultHasher>::default();
        fn sum<T: Hash>(h: &impl BuildHasher, k: u8, it: impl Iterator<Item = T>) -> u64 {
            it.fold(0, |s, x| s.wrapping_add(h.hash_one((k, x))))
        }
        sum(&h, 0, self.elem.iter())
            .wrapping_add(sum(&h, 1, self.elem_rgb.iter()))
            .wrapping_add(sum(&h, 2, self.wall.iter()))
            .wrapping_add(sum(&h, 3, self.wall_look.iter()))
            .wrapping_add(sum(
                &h,
                4,
                self.stack.iter().map(|(k, v)| (k, v.iter().map(|(t, l)| (t.to_bits(), l)).collect::<Vec<_>>())),
            ))
            .wrapping_add(sum(&h, 5, self.wall_types.iter()))
            .wrapping_add(sum(&h, 6, self.paint.iter().enumerate()))
            .wrapping_add(sum(&h, 7, self.wall_rgb.iter()))
            .wrapping_add(sum(&h, 8, self.painted.iter()))
    }

    pub fn is_empty(&self) -> bool {
        self.elem.is_empty() && self.elem_rgb.is_empty() && self.wall.is_empty() && self.wall_look.is_empty() && self.stack.is_empty() && self.wall_rgb.is_empty()
    }

    /// The colour the flat styles draw a face of this tag in, where the tag or its material says.
    pub fn flat_rgb(&self, tag: u32) -> Option<[u8; 3]> {
        if tag & ddc_render::TAG_RGB != 0 {
            return Some([(tag >> 16) as u8, (tag >> 8) as u8, tag as u8]);
        }
        self.paint.get(usize::from(texture::layer_of(tag)?)).copied().flatten()
    }

    /// The finish colour of a material nobody painted: a set colour goes before the name's.
    pub fn finish(&self, material: &str) -> Option<[u8; 3]> {
        crate::editor::opening_fill::finish_rgb(material).filter(|_| !self.painted.contains_key(material))
    }

    /// The plain colour of a painted wall layer that got no texture layer.
    pub fn wall_rgb(&self, wall_type: i64, layer: usize) -> Option<[u8; 3]> {
        self.wall_rgb.get(&(wall_type, layer)).copied()
    }

    /// Tag of a wall type layer drawn with its library look; the plain layer number without one.
    pub fn wall_look(&self, wall_type: i64, layer: usize) -> u32 {
        match self.wall_look.get(&(wall_type, layer)) {
            Some(&l) => texture::with_layer(layer as u32, l),
            None => layer as u32,
        }
    }

    /// Whether any layer of walls of this type has a texture (such walls get an anchor).
    pub fn wall_textured(&self, wall_type: i64) -> bool {
        self.wall_types.contains(&wall_type)
    }

    /// The faces of a slab, ceiling or roof split by layer: the top face takes the top layer,
    /// the bottom face the bottom layer and, on a flat element, the edge bands their own layers.
    /// `None` when the type has one layer or no layer has a texture. `tag` is the plain tag of the
    /// element; the thickest layer keeps serving edges that cannot be banded.
    pub fn split(
        &self,
        table: &'static str,
        id: i64,
        m: &ddc_render::SceneMesh,
        tag: u32,
    ) -> Option<Vec<ddc_render::SceneMesh>> {
        let st = self.stack.get(&(table, id)).filter(|_| !roof_edge(table, tag))?;
        let tags: Vec<(f32, u32)> = st
            .iter()
            .map(|&(t, face)| {
                let worn = match face {
                    Face::Plain => tag,
                    // a roof's finish colour is its top layer's: the layers below start from the plain tag
                    Face::Layer(l) if table == "roof" && tag & ddc_render::TAG_RGB != 0 => {
                        texture::with_layer(crate::edit3d::scene3d::TAG_ROOF | tag & ddc_render::renderer::CAT_MASK, l)
                    }
                    Face::Layer(l) => texture::with_layer(tag, l),
                    Face::Rgb(c) => ddc_render::tag_rgb(c, false) | tag & ddc_render::renderer::CAT_MASK,
                };
                (t, worn)
            })
            .collect();
        let thickest = tags
            .iter()
            .max_by(|a, b| a.0.total_cmp(&b.0))
            .map_or(tag, |t| t.1);
        let out = crate::layer_split::split(m, &tags, thickest);
        (!out.is_empty()).then_some(out)
    }

    /// The set colour of what an element shows outwards: its top layer's, else its own.
    pub fn outer_paint(&self, table: &'static str, id: i64, tag: u32) -> Option<[u8; 3]> {
        if roof_edge(table, tag) {
            return None;
        }
        match self.stack.get(&(table, id)).and_then(|s| s.first()) {
            Some(&(_, Face::Rgb(c))) => Some(c),
            Some(&(_, Face::Layer(l))) => self.paint.get(usize::from(l)).copied().flatten(),
            _ => {
                let worn = self.elem(table, id, tag);
                self.flat_rgb(worn).filter(|_| worn != tag || tag & ddc_render::TAG_RGB == 0)
            }
        }
    }

    /// The set colour of the texture layer a tag wears.
    pub fn paint_on(&self, tag: u32) -> Option<[u8; 3]> {
        self.flat_rgb(tag).filter(|_| tag & ddc_render::TAG_RGB == 0)
    }

    /// `tag` of an element's faces with its material texture, unchanged without one.
    pub fn elem(&self, table: &'static str, id: i64, tag: u32) -> u32 {
        if let Some((c, clear)) = self.elem_rgb.get(&(table, id)) {
            // voids keep their own tag
            if ddc_render::style::base_tag(tag) != ddc_render::scene::TAG_GLASS {
                return ddc_render::tag_rgb(*c, *clear) | tag & ddc_render::renderer::CAT_MASK;
            }
        }
        match self.elem.get(&(table, id)) {
            Some(&l) => texture::with_layer(tag, l),
            None => tag,
        }
    }

    /// Tag of layer `layer` (position in the type) of a wall of type `wall_type`; the plain layer
    /// number when its material has no texture.
    pub fn wall(&self, wall_type: i64, layer: usize) -> u32 {
        match self.wall.get(&(wall_type, layer)) {
            Some(&l) => texture::with_layer(layer as u32, l),
            None => layer as u32,
        }
    }
}

/// Copings, gutters and downpipes come as parts of their roof but keep stone and metal.
fn roof_edge(table: &str, tag: u32) -> bool {
    use crate::editor::opening_fill::{STEEL, STONE};
    let same = |c| (ddc_render::tag_rgb(c, false) ^ tag) & (ddc_render::TAG_RGB | 0x00FF_FFFF) == 0;
    table == "roof" && (same(STONE) || same(STEEL))
}

/// What the renderer was last given.
#[derive(Default, PartialEq)]
struct Published {
    keys: Vec<String>,
    /// Images are decoded (a realistic view has been on screen); otherwise only placeholders.
    decoded: bool,
    /// Image files behind the layers and their stamps when read.
    files: Vec<(String, String)>,
    checked: Option<web_time::Instant>,
}

struct Cached {
    /// Editor and its revision.
    rev: (u64, u64),
    /// Component looks known when the layers were collected.
    parts: usize,
    /// Keys of the slots: a slot edit does not bump the revision of the cache key alone.
    keys: Vec<String>,
    layers: Rc<Layers>,
    srcs: Rc<Vec<Src>>,
    all_keys: Rc<Vec<String>>,
}

/// A library look as a texture layer.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LookTex {
    pub texture: &'static str,
    pub rgb: [u8; 3],
    pub tile_m: f32,
    pub roughness: f32,
    pub metallic: f32,
}

impl LookTex {
    pub fn of(r: &ddc_model::material_look::Resolved) -> LookTex {
        let c = r.rgb;
        LookTex {
            texture: r.look.texture,
            rgb: [(c >> 16) as u8, (c >> 8) as u8, c as u8],
            tile_m: r.look.tile_m,
            roughness: r.roughness,
            metallic: r.metallic,
        }
    }

    fn key(&self) -> String {
        let [r, g, b] = self.rgb;
        format!("look|{}|{r:02x}{g:02x}{b:02x}|{}|{}|{}", self.texture, self.tile_m, self.roughness, self.metallic)
    }

    fn layer(&self) -> Option<TexLayer> {
        TexLayer::look(self.texture, self.rgb, self.tile_m, self.roughness, self.metallic)
    }

    fn placeholder(&self) -> TexLayer {
        TexLayer {
            pattern: None,
            rgba: vec![],
            scale_m: texture::clamp_scale(self.tile_m),
            rotation_deg: 0.0,
            roughness: self.roughness,
            metallic: self.metallic,
            maps: None,
            detail: None,
            tone: None,
        }
    }
}

/// Where the image of a layer comes from.
#[derive(Clone)]
enum Src {
    Slot(MaterialTextureRow),
    Look(LookTex),
}

thread_local! {
    static FIXED: RefCell<Option<Rc<Layers>>> = const { RefCell::new(None) };
    static CACHE: RefCell<Option<Cached>> = const { RefCell::new(None) };
    /// Looks of component parts drawn so far, by key: their faces carry the look's colour.
    static PARTS: RefCell<std::collections::BTreeMap<String, LookTex>> = const { RefCell::new(std::collections::BTreeMap::new()) };
    static IMAGES: RefCell<HashMap<String, Option<TexLayer>>> = RefCell::new(HashMap::new());
    static PUBLISHED: RefCell<Published> = RefCell::new(Published::default());
    /// The last set asked for, and the one kept on the renderer while it is held.
    static ASKED: RefCell<Set> = RefCell::default();
    static HELD: RefCell<Option<Set>> = const { RefCell::new(None) };
}

type Set = (Vec<Src>, Vec<String>);

/// Pages of a view file carry the layer numbers of the set they were written under: while they
/// are on screen the renderer keeps that set, so a material edit cannot give them wrong colours.
pub(crate) fn hold(on: bool) {
    HELD.with(|h| {
        let mut h = h.borrow_mut();
        match on {
            true if h.is_none() => *h = Some(ASKED.with(|a| a.borrow().clone())),
            true => {}
            false => *h = None,
        }
    });
}

/// The looks of component parts noted so far, for the view file and from a worker.
pub(crate) fn parts() -> Vec<LookTex> {
    PARTS.with(|p| p.borrow().values().copied().collect())
}

/// Takes over looks noted elsewhere: by the composing that wrote a view file, or by a worker.
pub(crate) fn note_looks(looks: &[LookTex]) {
    for &t in looks {
        if t.texture == "wood" {
            ddc_render::grain::mark(t.rgb);
        }
        PARTS.with(|p| {
            p.borrow_mut().entry(t.key()).or_insert(t);
        });
    }
}

/// Notes the library look of a component part, so the realistic style can draw its texture.
pub fn note_part(r: &ddc_model::material_look::Resolved) {
    if r.look.texture.is_empty() {
        return;
    }
    note_looks(&[LookTex::of(r)]);
}

fn parts_known() -> usize {
    PARTS.with(|p| p.borrow().len())
}

/// `image` stamps an embedded image (`Model::material_texture_slots`).
/// Size and modification time of an image file; empty when it cannot be read.
fn file_stamp(p: &str) -> String {
    std::fs::metadata(p)
        .ok()
        .map(|m| {
            let t = ddc_model::wtime::modified(&m)
                .ok()
                .and_then(|t| t.duration_since(web_time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_nanos());
            format!("{}:{t}", m.len())
        })
        .unwrap_or_default()
}

fn row_key(r: &MaterialTextureRow, image: &str) -> String {
    let stamp = match &r.tex.source {
        // `image` also stamps the surface maps
        TextureSource::File(p) => file_stamp(p) + image,
        TextureSource::Embedded | TextureSource::Builtin(_) => image.to_string(),
    };
    format!(
        "{}|{:?}|{}|{}|{stamp}",
        r.material, r.tex.source, r.tex.scale_m, r.tex.rotation_deg
    )
}

/// 8-bit RGBA from a PNG or a JPEG, chosen by the first bytes; None when it is neither, is
/// damaged or is too big.
pub fn decode_image(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        decode_jpeg(bytes)
    } else {
        decode_png(bytes)
    }
}

/// 8-bit RGBA from a baseline or progressive JPEG (grey, YCbCr; other colour spaces are refused
/// by the decoder).
pub fn decode_jpeg(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    use zune_jpeg::zune_core::bytestream::ZCursor;
    use zune_jpeg::zune_core::colorspace::ColorSpace;
    use zune_jpeg::zune_core::options::DecoderOptions;
    let opts = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
    let mut dec = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), opts);
    dec.decode_headers().ok()?;
    let info = dec.info()?;
    let (w, h) = (u32::from(info.width), u32::from(info.height));
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return None;
    }
    let mut out = vec![0u8; dec.output_buffer_size()?];
    dec.decode_into(&mut out).ok()?;
    ((w as usize) * (h as usize) * 4 == out.len()).then_some((w, h, out))
}

/// 8-bit RGBA from a PNG; None when it is not a PNG or is too big.
pub fn decode_png(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
    dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = dec.read_info().ok()?;
    let (w, h) = {
        let i = reader.info();
        (i.width, i.height)
    };
    if w == 0 || h == 0 || w > MAX_SIDE || h > MAX_SIDE {
        return None;
    }
    let mut buf = vec![0u8; reader.output_buffer_size()];
    let fr = reader.next_frame(&mut buf).ok()?;
    let data = &buf[..fr.buffer_size()];
    let px = (w as usize) * (h as usize);
    let rgba = match fr.color_type {
        png::ColorType::Rgba => data.to_vec(),
        png::ColorType::Rgb => data
            .chunks_exact(3)
            .flat_map(|p| [p[0], p[1], p[2], 255])
            .collect(),
        png::ColorType::Grayscale => data.iter().flat_map(|&g| [g, g, g, 255]).collect(),
        png::ColorType::GrayscaleAlpha => data
            .chunks_exact(2)
            .flat_map(|p| [p[0], p[0], p[0], p[1]])
            .collect(),
        png::ColorType::Indexed => return None,
    };
    (rgba.len() == px * 4).then_some((w, h, rgba))
}

/// The colour a built-in texture is tinted to: the one the material row carries (the pattern
/// keeps its light and dark). A material without a colour keeps the texture as it is.
fn slot_tint(painted: &HashMap<String, u32>, r: &MaterialTextureRow) -> Option<[u8; 3]> {
    if !matches!(r.tex.source, TextureSource::Builtin(_)) {
        return None;
    }
    let c = *painted.get(&r.material)?;
    Some([(c >> 16) as u8, (c >> 8) as u8, c as u8])
}

/// The colours somebody, by hand or through the AI, gave materials: one query for all.
fn painted_materials(m: &ddc_model::Model) -> HashMap<String, u32> {
    let rows = m.material_rows().unwrap_or_default();
    rows.into_iter().filter_map(|r| Some((r.spec.name, r.spec.color?))).collect()
}

/// The colour rides on the layer's key, so a repaint publishes the set again.
fn painted_key(key: String, colour: Option<u32>) -> String {
    match colour {
        Some(c) => format!("{key}|set{c:06x}"),
        None => key,
    }
}

fn paint_of(key: &str) -> Option<[u8; 3]> {
    let c = u32::from_str_radix(key.rsplit_once("|set")?.1, 16).ok()?;
    Some([(c >> 16) as u8, (c >> 8) as u8, c as u8])
}

/// A picture of a slot as a layer, with the detail this device can show.
fn picture(w: u32, h: u32, rgba: &[u8], scale: f32, rotation: f32) -> Option<TexLayer> {
    TexLayer::from_image(w, h, rgba, scale, rotation, 0.7).map(|l| l.with_detail(w, h, rgba, texture::target_px()))
}

/// The image of one slot, cached by what it depends on.
fn layer_of(ed: &Editor, r: &MaterialTextureRow, key: &str) -> Option<TexLayer> {
    if let Some(hit) = IMAGES.with(|c| c.borrow().get(key).cloned()) {
        return hit;
    }
    let (scale, rot) = (r.tex.scale_m as f32, r.tex.rotation_deg as f32);
    let layer = match &r.tex.source {
        TextureSource::Builtin(k) => TexLayer::builtin(k, Some(scale), rot).map(|mut l| {
            if let Some(rgb) = slot_tint(&painted_materials(&ed.model), r) {
                if let Some(img) = texture::tinted(k, rgb) {
                    l.rgba = img;
                    l.pattern = Some((k.clone(), Some(rgb)));
                }
            }
            l
        }),
        TextureSource::File(p) => std::fs::read(p)
            .ok()
            .and_then(|b| decode_image(&b))
            .and_then(|(w, h, d)| picture(w, h, &d, scale, rot)),
        TextureSource::Embedded => ed
            .model
            .material_texture_image(&r.material)
            .ok()
            .flatten()
            .as_deref()
            .and_then(decode_image)
            .and_then(|(w, h, d)| picture(w, h, &d, scale, rot)),
    };
    let layer = layer.map(|mut l| {
        l.maps = maps_of(ed, &r.material);
        l.tone = tone_of(ed, &r.material);
        l
    });
    IMAGES.with(|c| {
        let mut c = c.borrow_mut();
        // a long session editing scales must not keep every old image
        if c.len() > 4 * MAX_LAYERS {
            c.clear();
        }
        c.insert(key.to_string(), layer.clone());
    });
    layer
}

/// The material's tone layer.
fn tone_of(ed: &Editor, material: &str) -> Option<texture::Tone> {
    let bytes = ed.model.material_map(material, ddc_model::SurfaceMap::Tone).ok().flatten()?;
    let (w, h, rgba) = decode_image(&bytes)?;
    texture::Tone::from_image(w, h, &rgba, ed.model.material_tone_scale(material).ok()? as f32)
}

/// The material's relief and roughness pictures, packed for the renderer.
fn maps_of(ed: &Editor, material: &str) -> Option<std::sync::Arc<Vec<u8>>> {
    let [n, r] = [ddc_model::SurfaceMap::Normal, ddc_model::SurfaceMap::Rough].map(|map| {
        ed.model.material_map(material, map).ok().flatten().as_deref().and_then(decode_image)
    });
    fn src(p: &Option<(u32, u32, Vec<u8>)>) -> Option<(u32, u32, &[u8])> {
        p.as_ref().map(|(w, h, d)| (*w, *h, d.as_slice()))
    }
    texture::surface_maps(src(&n), src(&r))
}

/// Layer without pixels: keeps its index in the set until the images are wanted.
fn placeholder(r: &MaterialTextureRow) -> TexLayer {
    TexLayer {
        pattern: None,
        rgba: vec![],
        scale_m: texture::clamp_scale(r.tex.scale_m as f32),
        rotation_deg: r.tex.rotation_deg as f32,
        roughness: 0.7,
        metallic: 0.0,
        maps: None,
        detail: None,
        tone: None,
    }
}

/// The tinted image of a look, cached by its key.
fn look_layer(t: &LookTex, key: &str) -> Option<TexLayer> {
    if let Some(hit) = IMAGES.with(|c| c.borrow().get(key).cloned()) {
        return hit;
    }
    let layer = t.layer();
    IMAGES.with(|c| {
        let mut c = c.borrow_mut();
        if c.len() > 4 * MAX_LAYERS {
            c.clear();
        }
        c.insert(key.to_string(), layer.clone());
    });
    layer
}

/// Gives the renderer the layers of the slots and looks, made only once a realistic view asked
/// for them. A slot whose image cannot be read stays a grey layer, so the layer numbers in face
/// tags hold.
fn publish_set(ed: &Editor, srcs: &[Src], keys: &[String]) -> bool {
    let decoded = texture::wanted();
    let same = PUBLISHED.with(|p| {
        let p = p.borrow();
        p.keys == keys && p.decoded == decoded
    });
    if same {
        return false;
    }
    let mut set = TextureSet { paint: keys.iter().map(|k| paint_of(k)).collect(), ..TextureSet::default() };
    let mut files = vec![];
    for (src, key) in srcs.iter().zip(keys) {
        let r = match src {
            Src::Slot(r) => {
                set.faces.push(None);
                r
            }
            Src::Look(t) => {
                set.faces.push(Some(t.rgb));
                set.layers.push(if decoded {
                    look_layer(t, key).unwrap_or_else(|| t.placeholder())
                } else {
                    t.placeholder()
                });
                continue;
            }
        };
        if let TextureSource::File(path) = &r.tex.source {
            files.push((path.clone(), file_stamp(path)));
        }
        set.layers.push(if decoded {
            layer_of(ed, r, key)
                .or_else(|| {
                    TexLayer::from_image(1, 1, &[128, 128, 128, 255], r.tex.scale_m as f32, 0.0, 0.7)
                })
                .unwrap_or_else(|| placeholder(r))
        } else {
            placeholder(r)
        });
    }
    texture::publish(set);
    PUBLISHED.with(|p| {
        *p.borrow_mut() = Published {
            keys: keys.to_vec(),
            decoded,
            files,
            checked: Some(web_time::Instant::now()),
        }
    });
    true
}

/// Per-frame upkeep: decodes the images when a realistic view has just appeared and notices an
/// image file changed on disk (checked every two seconds). True when new layers were published
/// and a repaint is due.
pub fn sync(ed: &Editor) -> bool {
    let parts = CACHE.with(|c| c.borrow().as_ref().is_some_and(|c| c.parts != parts_known()));
    let due = parts || PUBLISHED.with(|p| {
        let mut p = p.borrow_mut();
        if p.keys.is_empty() {
            return false;
        }
        if texture::wanted() && !p.decoded {
            return true;
        }
        let now = web_time::Instant::now();
        if p.files.is_empty() || p.checked.is_some_and(|t| now.duration_since(t).as_secs() < 2) {
            return false;
        }
        p.checked = Some(now);
        p.files.iter().any(|(f, st)| file_stamp(f) != *st)
    });
    if !due {
        return false;
    }
    // the keys or the decoded flag differ now, so this publishes
    let _ = layers(ed);
    true
}

/// Opacity from which a body counts as solid: the blended pass has one fixed strength.
const SOLID_OPACITY: f32 = 0.95;

/// Colour and clearness of a free body's material in every style: the row colour or the class
/// colour. The opacity of the row decides whether it is see-through, without one the glass-like
/// classes are. None for a textured structural class (it keeps its texture).
pub fn body_rgb(ed: &Editor, material: &str) -> Option<([u8; 3], bool)> {
    let Some(r) = ed.model.material_look(material).ok().flatten() else {
        // a name of no class and without a colour can still be made see-through: it shows as glass
        let o = ed.model.material_surface(material).ok()?.opacity?;
        let c = ddc_model::material_look::resolve("glass", None)?.rgb;
        return ((o as f32) < SOLID_OPACITY).then_some(([(c >> 16) as u8, (c >> 8) as u8, c as u8], true));
    };
    let clear = r.opacity.map_or(matches!(r.look.key, "glass" | "polycarbonate"), |o| o < SOLID_OPACITY);
    // a textured structural class keeps its texture layer; the flat colour is for finishes, glass and untextured looks
    if !clear && !r.look.finish && !r.look.texture.is_empty() {
        return None;
    }
    Some(([(r.rgb >> 16) as u8, (r.rgb >> 8) as u8, r.rgb as u8], clear))
}

/// This thread (a worker over a copy of the model) uses the window's layers as they are and
/// publishes nothing to the renderer.
pub(crate) fn fix_layers(l: Layers) {
    FIXED.with(|f| *f.borrow_mut() = Some(Rc::new(l)));
}

/// Texture layers for the current model: one query per model revision, then cached.
pub fn layers(ed: &Editor) -> Rc<Layers> {
    if let Some(l) = FIXED.with(|f| f.borrow().clone()) {
        return l;
    }
    // no blobs here: this runs several times per scene build
    let slots: Vec<_> = ed
        .model
        .material_texture_slots()
        .unwrap_or_default()
        .into_iter()
        .take(MAX_LAYERS)
        .collect();
    let painted = painted_materials(&ed.model);
    let keys: Vec<String> = slots
        .iter()
        .map(|(r, s)| {
            let key = match slot_tint(&painted, r) {
                Some([a, b, c]) => format!("{}|tint{a:02x}{b:02x}{c:02x}", row_key(r, s)),
                None => row_key(r, s),
            };
            painted_key(key, painted.get(&r.material).copied())
        })
        .collect();
    let parts = parts_known();
    let hit = CACHE.with(|c| {
        c.borrow()
            .as_ref()
            .filter(|c| c.rev == (ed.uid, ed.revision) && c.parts == parts && c.keys == keys)
            .map(|c| (c.layers.clone(), c.srcs.clone(), c.all_keys.clone()))
    });
    if let Some((l, srcs, all)) = hit {
        publish(ed, &srcs, &all);
        return l;
    }
    // slot layers first, by slot position, whether or not the image is decoded yet
    let by_name: HashMap<&str, u8> = slots
        .iter()
        .enumerate()
        .map(|(i, (r, _))| (r.material.as_str(), i as u8))
        .collect();
    let elems = ed.model.element_materials().unwrap_or_default();
    let walls = ed.model.all_wall_layer_materials().unwrap_or_default();
    // then one layer per look, the most used first, while the table has room
    let mut resolved: HashMap<String, Option<(LookTex, String)>> = HashMap::new();
    let mut set_looks: HashMap<String, u32> = HashMap::new();
    let mut look = |name: &str| -> Option<(LookTex, String)> {
        if let Some(t) = resolved.get(name) {
            return t.clone();
        }
        let t = ed.model.material_look(name).ok().flatten().map(|r| {
            let t = LookTex::of(&r);
            let colour = painted.get(name).copied();
            let key = painted_key(t.key(), colour);
            if let Some(c) = colour {
                set_looks.insert(key.clone(), c);
            }
            (t, key)
        });
        resolved.insert(name.to_string(), t.clone());
        t
    };
    let mut uses: HashMap<String, (LookTex, usize)> = HashMap::new();
    let mut elem_look: Vec<((&'static str, i64), String)> = vec![];
    let mut elem_rgb: HashMap<(&'static str, i64), ([u8; 3], bool)> = HashMap::new();
    let mut body: HashMap<&str, Option<([u8; 3], bool)>> = HashMap::new();
    for (table, id, material) in &elems {
        let Some(table) = static_table(table) else { continue };
        let slot = by_name.get(material.as_str());
        let flat = matches!(table, "solid" | "freeform")
            .then(|| body.entry(material.as_str()).or_insert_with(|| body_rgb(ed, material)))
            .and_then(|c| *c);
        // a texture layer is opaque: a see-through body keeps its colour and shows no texture
        if let Some(&l) = slot.filter(|_| !flat.is_some_and(|c| c.1)) {
            elem_look.push(((table, *id), format!("#{l}")));
        } else if let Some(c) = flat {
            if let Some((t, k)) = look(material).filter(|t| !t.0.texture.is_empty()) {
                uses.entry(k).or_insert((t, 0)).1 += 1;
            }
            elem_rgb.insert((table, *id), c);
        } else if let Some((t, k)) = look(material) {
            uses.entry(k.clone()).or_insert((t, 0)).1 += 1;
            elem_look.push(((table, *id), k));
        }
    }
    let mut wall_look: Vec<((i64, usize), String, bool)> = vec![];
    let mut rank: HashMap<i64, usize> = HashMap::new();
    for (wtype, material) in &walls {
        let n = rank.entry(*wtype).or_insert(0);
        if let Some(&l) = by_name.get(material.as_str()) {
            wall_look.push(((*wtype, *n), format!("#{l}"), true));
        } else if crate::editor::opening_fill::finish_rgb(material).is_none() || painted.contains_key(material) {
            // unpainted finishes keep their colour in every style; other layers take the look
            if let Some((t, k)) = look(material) {
                uses.entry(k.clone()).or_insert((t, 0)).1 += 1;
                wall_look.push(((*wtype, *n), k, false));
            }
        }
        *n += 1;
    }
    // painted layers of a stack wear their own colour, whichever material the element goes by
    let typed = ed.model.typed_layers().unwrap_or_default();
    let mut layer_key: HashMap<&str, (String, u32)> = HashMap::new();
    for (_, _, material, _) in &typed {
        let Some(&c) = painted.get(material) else { continue };
        if let Some((t, k)) = look(material) {
            uses.entry(k.clone()).or_insert((t, 0)).1 += 1;
            layer_key.insert(material.as_str(), (k, c));
        }
    }
    // component parts last: they fill the room the building's own materials leave
    PARTS.with(|p| {
        for (k, t) in p.borrow().iter() {
            uses.entry(k.clone()).or_insert((*t, 0));
        }
    });
    let mut order: Vec<(String, LookTex, usize)> = uses.into_iter().map(|(k, (t, n))| (k, t, n)).collect();
    order.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
    order.truncate(MAX_LAYERS - slots.len());
    let mut srcs: Vec<Src> = slots.iter().map(|(r, _)| Src::Slot(r.clone())).collect();
    let mut all = keys.clone();
    let mut index: HashMap<String, u8> = (0..slots.len()).map(|i| (format!("#{i}"), i as u8)).collect();
    for (k, t, _) in order {
        index.insert(k.clone(), srcs.len() as u8);
        srcs.push(Src::Look(t));
        all.push(k);
    }
    // a railing's plain tag is already a colour and carries no layer
    for (table, id, material) in &elems {
        if let (true, Some(&c)) = (table == "railing", painted.get(material)) {
            elem_rgb.insert(("railing", *id), ([(c >> 16) as u8, (c >> 8) as u8, c as u8], false));
        }
    }
    let mut out = Layers { elem_rgb, paint: all.iter().map(|k| paint_of(k)).collect(), painted, ..Layers::default() };
    let rgb = |c: u32| [(c >> 16) as u8, (c >> 8) as u8, c as u8];
    // past the shader's table a painted material keeps its plain colour, never another's layer
    for (at, k) in elem_look {
        if let Some(&l) = index.get(&k) {
            out.elem.insert(at, l);
        } else if let Some(&c) = set_looks.get(&k) {
            out.elem_rgb.insert(at, (rgb(c), false));
        }
    }
    for (at, k, slot) in wall_look {
        if let Some(&l) = index.get(&k) {
            if slot {
                out.wall.insert(at, l);
                out.wall_types.insert(at.0);
            } else {
                out.wall_look.insert(at, l);
            }
        } else if let Some(&c) = set_looks.get(&k) {
            out.wall_rgb.insert(at, rgb(c));
        }
    }
    // a stack splits when a layer has a texture or a colour of its own
    let mut stacks: HashMap<(&'static str, i64), Vec<(f32, Face)>> = HashMap::new();
    for (table, id, material, thickness) in &typed {
        if let Some(table) = static_table(table) {
            let face = match (by_name.get(material.as_str()), layer_key.get(material.as_str())) {
                (Some(&l), _) => Face::Layer(l),
                (None, Some((k, c))) => index.get(k).map_or(Face::Rgb(rgb(*c)), |&l| Face::Layer(l)),
                (None, None) => Face::Plain,
            };
            stacks.entry((table, *id)).or_default().push((*thickness as f32, face));
        }
    }
    // one layer is the plain element texture; plain stacks need no splitting
    out.stack = stacks
        .into_iter()
        .filter(|(_, v)| v.len() > 1 && v.iter().any(|l| l.1 != Face::Plain))
        .collect();
    let out = Rc::new(out);
    let (srcs, all) = (Rc::new(srcs), Rc::new(all));
    publish(ed, &srcs, &all);
    CACHE.with(|c| {
        *c.borrow_mut() = Some(Cached {
            rev: (ed.uid, ed.revision),
            parts,
            keys,
            layers: out.clone(),
            srcs,
            all_keys: all,
        })
    });
    out
}

#[cfg(test)]
pub(crate) fn published_keys() -> Vec<String> {
    PUBLISHED.with(|p| p.borrow().keys.clone())
}

#[cfg(test)]
pub(crate) fn published_layers() -> usize {
    PUBLISHED.with(|p| p.borrow().keys.len())
}

/// Publishes the layers, or an empty set once none is left.
fn publish(ed: &Editor, srcs: &[Src], keys: &[String]) {
    let held = HELD.with(|h| h.borrow().clone());
    if held.is_none() {
        ASKED.with(|a| *a.borrow_mut() = (srcs.to_vec(), keys.to_vec()));
    }
    let (srcs, keys) = held.as_ref().map_or((srcs, keys), |(s, k)| (s.as_slice(), k.as_slice()));
    if srcs.is_empty() {
        if PUBLISHED.with(|p| !p.borrow().keys.is_empty()) {
            texture::publish(TextureSet::default());
            PUBLISHED.with(|p| *p.borrow_mut() = Published::default());
        }
        return;
    }
    publish_set(ed, srcs, keys);
}

/// Table of an element row that can carry a material: the drawn tables and every table of the
/// material check.
pub(crate) fn static_table(t: &str) -> Option<&'static str> {
    ["wall", "slab", "ceiling", "roof", "col", "beam", "stair", "railing", "mep_run", "mesh"]
        .into_iter()
        .chain(ddc_model::material_look::CHECKED.iter().map(|c| c.0))
        .find(|k| *k == t)
}

#[cfg(test)]
#[path = "mat_look_tests.rs"]
mod look_tests;

#[cfg(test)]
mod tests {
    use super::*;

    fn png_bytes(w: u32, h: u32, color: png::ColorType, data: &[u8]) -> Vec<u8> {
        let mut out = vec![];
        {
            let mut enc = png::Encoder::new(&mut out, w, h);
            enc.set_color(color);
            enc.set_depth(png::BitDepth::Eight);
            let mut wr = enc.write_header().unwrap();
            wr.write_image_data(data).unwrap();
        }
        out
    }

    #[test]
    fn png_variants_become_rgba() {
        let rgb = png_bytes(2, 1, png::ColorType::Rgb, &[1, 2, 3, 4, 5, 6]);
        assert_eq!(
            decode_png(&rgb),
            Some((2, 1, vec![1, 2, 3, 255, 4, 5, 6, 255]))
        );
        let gray = png_bytes(1, 2, png::ColorType::Grayscale, &[7, 9]);
        assert_eq!(
            decode_png(&gray),
            Some((1, 2, vec![7, 7, 7, 255, 9, 9, 9, 255]))
        );
        let ga = png_bytes(1, 1, png::ColorType::GrayscaleAlpha, &[5, 128]);
        assert_eq!(decode_png(&ga), Some((1, 1, vec![5, 5, 5, 128])));
        assert!(decode_png(b"not a png").is_none());
        assert!(decode_png(&[]).is_none());
    }

    #[test]
    fn tags_get_a_layer_only_for_known_elements() {
        let mut l = Layers::default();
        l.elem.insert(("slab", 4), 2);
        l.wall.insert((1, 1), 0);
        assert_eq!(texture::layer_of(l.elem("slab", 4, 11)), Some(2));
        assert_eq!(l.elem("slab", 5, 11), 11);
        assert_eq!(texture::layer_of(l.wall(1, 1)), Some(0));
        assert_eq!(l.wall(1, 0), 0);
        assert_eq!(l.wall(2, 1), 1);
        assert!(!l.is_empty() && Layers::default().is_empty());
    }

    #[test]
    fn slot_keys_change_with_scale_and_source() {
        let row = |scale| MaterialTextureRow {
            material: "Brick".into(),
            tex: ddc_model::MaterialTexture::builtin("brick", scale),
            image: None,
        };
        assert_ne!(row_key(&row(0.5), ""), row_key(&row(0.6), ""));
        assert_eq!(row_key(&row(0.5), ""), row_key(&row(0.5), ""));
    }

    #[test]
    fn a_built_in_texture_takes_the_colour_of_its_material() {
        let mut ed = Editor::new_in_memory().unwrap();
        let spec = |name: &str, color| ddc_model::MaterialSpec {
            name: name.into(),
            color,
            hatch: "none".into(),
            density: None,
            conductivity: None,
            specific_heat: None,
            note: String::new(),
        };
        ed.model.add_material(&spec("Lawn", Some(0x3C9A3C))).unwrap();
        ed.model.add_material(&spec("Plain", None)).unwrap();
        let row = |m: &str| MaterialTextureRow { material: m.into(), tex: ddc_model::MaterialTexture::builtin("grass", 1.0), image: None };
        let mean = |l: &TexLayer| {
            let n = (l.rgba.len() / 4) as f32;
            let mut s = [0f32; 3];
            for p in l.rgba.chunks_exact(4) {
                for c in 0..3 {
                    s[c] += f32::from(p[c]);
                }
            }
            s.map(|v| v / n)
        };
        let lawn = layer_of(&ed, &row("Lawn"), "k-lawn").unwrap();
        let plain = layer_of(&ed, &row("Plain"), "k-plain").unwrap();
        assert_eq!(plain.rgba, TexLayer::builtin("grass", Some(1.0), 0.0).unwrap().rgba, "no colour: the texture as it is");
        let m = mean(&lawn);
        assert!(m[1] > m[0] && m[1] > m[2], "green material, green lawn: {m:?}");
        assert_ne!(lawn.rgba, plain.rgba);
        assert_eq!(slot_tint(&painted_materials(&ed.model), &row("Lawn")), Some([0x3C, 0x9A, 0x3C]));
        assert_eq!(slot_tint(&painted_materials(&ed.model), &row("Plain")), None);
    }
}
