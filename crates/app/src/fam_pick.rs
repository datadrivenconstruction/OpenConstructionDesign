// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The one list of families a tool can place or a type can be changed to: the project's types
//! first, then every built-in and "My library" family the project does not have. A family that
//! is not loaded is loaded by the operation that places it, never by choosing it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::{Arc, Mutex};

use ddc_geom::component::{thumb, Category, Family, Hosting, Lod};
use ddc_model::{material_look, Error, Model};

use crate::complib::Source;
use crate::units::{display_length_lang, Units};

/// Which families a tool takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    /// Wall-hosted door families.
    Door,
    /// Wall-hosted window families.
    Window,
    Cats(&'static [Category]),
    One(Category),
    All,
}

impl Scope {
    pub fn takes(self, f: &Family) -> bool {
        match self {
            Scope::Door => f.hosting == Hosting::Wall && f.category == Category::Door,
            Scope::Window => f.hosting == Hosting::Wall && f.category == Category::Window,
            Scope::Cats(c) => c.contains(&f.category),
            Scope::One(c) => f.category == c,
            Scope::All => true,
        }
    }

    pub fn of_opening(model_name: &str) -> Scope {
        if model_name == "door" {
            Scope::Door
        } else {
            Scope::Window
        }
    }
}

/// One type of one family.
#[derive(Clone, Debug)]
pub struct Item {
    pub family: String,
    pub ty: String,
    /// The project type; `None`: the family is not loaded.
    pub type_id: Option<i64>,
    pub source: Source,
    pub category: Category,
    /// Definition text of a family the project does not have.
    pub def: Option<Arc<str>>,
    /// Width, height, sill in metres where the type has them.
    pub width: Option<f64>,
    pub depth: Option<f64>,
    pub height: Option<f64>,
    pub sill: Option<f64>,
    fam: Arc<Family>,
    look: u64,
}

impl Item {
    pub fn key(&self) -> (&str, &str) {
        (&self.family, &self.ty)
    }

    pub fn label(&self) -> String {
        format!("{} : {}", self.family, self.ty)
    }

    /// `Family: Type` for a menu in `lang`, the family named as in the picker. A size in the type's
    /// name keeps its order beside a right-to-left family name.
    pub fn menu_name(&self, lang: ddc_ui::Lang) -> String {
        let family = crate::shell::panels::library_win::family_label_in(lang, &self.family);
        format!("{family}: {}", ddc_ui::rtl::isolate_ltr_if(&self.ty, lang.is_rtl()))
    }

    /// `1500 mm x 1400 mm`: the sizes the type has.
    pub fn size_text(&self, u: Units, lang: ddc_ui::Lang) -> String {
        let flat = matches!(self.category, Category::Door | Category::Window);
        let v: Vec<String> = [
            self.width,
            if flat { None } else { self.depth },
            self.height,
        ]
        .iter()
        .flatten()
        .map(|&v| display_length_lang(v, u, lang))
        .collect();
        v.join(" x ")
    }

    /// As `size_text` with the unit named once, for a narrow place: `1,600×800×750 mm`.
    pub fn size_short(&self, u: Units, lang: ddc_ui::Lang) -> String {
        let full = self.size_text(u, lang);
        let parts: Vec<&str> = full.split(" x ").collect();
        let numbers = |p: &&str| p.split_once('\u{a0}').map_or(p.to_string(), |q| q.0.to_string());
        let joined = parts.iter().map(numbers).collect::<Vec<_>>().join("\u{d7}");
        match parts.last().and_then(|p| p.split_once('\u{a0}')) {
            Some((_, unit)) => format!("{joined}\u{a0}{unit}"),
            None => joined,
        }
    }
}

/// The `uid` line of a family text: the same family under another name.
fn uid_of(def: &str) -> Option<&str> {
    def.lines()
        .take_while(|l| !l.starts_with("param "))
        .find_map(|l| l.strip_prefix("uid "))
        .map(|u| u.split('#').next().unwrap_or("").trim())
}

fn item(
    fam: &Arc<Family>,
    ty: &str,
    values: &[(String, ddc_geom::component::Value)],
    source: Source,
    def: Option<Arc<str>>,
    look: u64,
) -> Item {
    let r = fam.resolve(values, &[]).ok();
    let num = |k: &str| fam.param(k).and_then(|_| r.as_ref().and_then(|r| r.num(k)));
    Item {
        family: fam.name.clone(),
        ty: ty.to_string(),
        type_id: None,
        source,
        category: fam.category,
        def,
        width: num("Width").or_else(|| num("Diameter")),
        depth: num("Depth").or_else(|| num("Length")),
        height: num("Height"),
        sill: num("Sill"),
        fam: fam.clone(),
        look,
    }
}

/// The plain door or window a tool places while no family is chosen, in the sizes `w` x `h`.
pub(crate) fn simple(scope: Scope, w: f64, h: f64) -> Option<Item> {
    use ddc_geom::component::gen;
    let def = match scope {
        Scope::Door => gen::door(gen::DoorKind::Single),
        Scope::Window => gen::window(gen::WindowKind::Fixed),
        _ => return None,
    };
    let f = Arc::new(Family::parse(&def).ok()?);
    let mut it = item(&f, "", &[], Source::Project, None, hash_of(&def));
    (it.width, it.height) = (Some(w), Some(h));
    Some(it)
}

/// The mark in the used list for the plain fill of `kind` ("door", "window").
pub(crate) const SIMPLE: &str = "simple";

fn hash_of(def: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut h = DefaultHasher::new();
    def.hash(&mut h);
    h.finish()
}

/// Items of a family the project does not have, from its text.
fn library_items(def: &str, source: Source) -> Vec<Item> {
    let Ok(f) = Family::parse(def) else {
        return vec![];
    };
    let f = Arc::new(f);
    let def: Arc<str> = Arc::from(def);
    let look = hash_of(&def);
    f.types
        .iter()
        .map(|t| item(&f, &t.name, &t.values, source, Some(def.clone()), look))
        .collect()
}

fn builtin() -> Rc<Vec<Vec<Item>>> {
    thread_local!(static BUILTIN: std::cell::OnceCell<Rc<Vec<Vec<Item>>>> = const { std::cell::OnceCell::new() });
    BUILTIN.with(|c| {
        c.get_or_init(|| {
            let all = ddc_model::library_sources()
                .into_iter()
                .map(|s| library_items(s, Source::Builtin));
            Rc::new(all.filter(|v| !v.is_empty()).collect())
        })
        .clone()
    })
}

type Key = (usize, (u64, u64), Option<web_time::SystemTime>, Scope);

/// Every item of `scope`: the project's types (by family), then built-in and user families.
pub fn list(m: &Model, cache_key: (u64, u64), scope: Scope) -> Rc<Vec<Item>> {
    thread_local!(static MEMO: RefCell<HashMap<Scope, (Key, Rc<Vec<Item>>)>> = RefCell::default());
    let dir = crate::complib::user_dir();
    let stamp = dir.as_deref().and_then(|d| {
        ddc_model::fs::metadata(d)
            .and_then(|x| ddc_model::wtime::modified(&x))
            .ok()
    });
    let key = (m as *const Model as usize, cache_key, stamp, scope);
    if let Some(v) = MEMO.with(|c| {
        c.borrow()
            .get(&scope)
            .filter(|e| e.0 == key)
            .map(|e| e.1.clone())
    }) {
        return v;
    }
    let v = Rc::new(gather(m, dir.as_deref(), scope));
    MEMO.with(|c| c.borrow_mut().insert(scope, (key, v.clone())));
    v
}

fn gather(m: &Model, user: Option<&std::path::Path>, scope: Scope) -> Vec<Item> {
    let mut out = vec![];
    let mut names = std::collections::HashSet::new();
    let mut uids = std::collections::HashSet::new();
    for (id, name) in m.families().unwrap_or_default() {
        names.insert(name);
        let (Ok(f), Ok(def)) = (m.family(id), m.family_def(id)) else {
            continue;
        };
        uids.extend(uid_of(&def).map(str::to_string));
        if !scope.takes(&f) {
            continue;
        }
        let f = Arc::new(f);
        let look = hash_of(&def);
        for (t, tn) in m.comp_types(id).unwrap_or_default() {
            let values = m.comp_type_values(t).unwrap_or_default();
            let mut it = item(&f, &tn, &values, Source::Project, None, look);
            it.type_id = Some(t);
            out.push(it);
        }
    }
    let user: Vec<Vec<Item>> = user
        .map(|d| crate::complib::user_families(d).0)
        .unwrap_or_default()
        .iter()
        .map(|(_, src, _)| library_items(src, Source::User))
        .collect();
    let lib = builtin();
    let loaded = out.len();
    // a built-in family the person changed and kept is offered as the person has it
    let own: std::collections::HashSet<&str> = user.iter().filter_map(|f| Some(f.first()?.family.as_str())).collect();
    let built = lib.iter().filter(|f| f.first().is_none_or(|i| !own.contains(i.family.as_str())));
    for fam in built.chain(user.iter()) {
        let Some(first) = fam.first() else { continue };
        let uid = first.def.as_deref().and_then(uid_of);
        if !scope.takes(&first.fam)
            || uid.is_some_and(|u| uids.contains(u))
            || !names.insert(first.family.clone())
        {
            continue;
        }
        out.extend(fam.iter().cloned());
    }
    // one category after another, families kept together
    out[loaded..].sort_by_key(|i| i.category.name());
    out
}

/// A library type a tool holds before its family is loaded.
#[derive(Clone, Debug, PartialEq)]
pub struct LibType {
    pub family: String,
    pub ty: String,
    pub def: Arc<str>,
}

static HELD: Mutex<Vec<LibType>> = Mutex::new(Vec::new());

/// The id a type field holds for `t`: negative, so no project type has it.
pub fn hold(t: LibType) -> i64 {
    let mut v = HELD.lock().unwrap_or_else(|e| e.into_inner());
    let at = v.iter().position(|x| *x == t).unwrap_or_else(|| {
        v.push(t);
        v.len() - 1
    });
    -(at as i64) - 1
}

/// The library type behind a negative id of [`hold`].
pub fn held(id: Option<i64>) -> Option<LibType> {
    let at = usize::try_from(-(id?) - 1).ok()?;
    HELD.lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(at)
        .cloned()
}

/// The id `it` is chosen by: its project type, else a held library type.
pub fn id_of(it: &Item) -> i64 {
    match (it.type_id, &it.def) {
        (Some(id), _) => id,
        (None, def) => hold(LibType {
            family: it.family.clone(),
            ty: it.ty.clone(),
            def: def.clone().unwrap_or_else(|| Arc::from("")),
        }),
    }
}

/// The project's family for `def`, by name, then uid.
pub fn present(m: &Model, name: &str, def: &str) -> Result<Option<i64>, Error> {
    if let Some(id) = m.family_id(name)? {
        return Ok(Some(id));
    }
    if let Some(u) = uid_of(def) {
        for (id, _) in m.families()? {
            if uid_of(&m.family_def(id)?) == Some(u) {
                return Ok(Some(id));
            }
        }
    }
    Ok(None)
}

/// The project's family for `def`, loading it when there is none. A family the project has is
/// taken as it is, never overwritten.
pub fn ensure_family(m: &mut Model, name: &str, def: &str) -> Result<i64, Error> {
    match present(m, name, def)? {
        Some(id) => Ok(id),
        None => m.load_family(def),
    }
}

impl LibType {
    /// The project type of this library type, its family loaded if need be.
    pub fn ensure(&self, m: &mut Model) -> Result<i64, Error> {
        let fid = ensure_family(m, &self.family, &self.def)?;
        let types = m.comp_types(fid)?;
        types
            .iter()
            .find(|t| t.1 == self.ty)
            .or(types.first())
            .map(|t| t.0)
            .ok_or_else(|| Error::Invalid(format!("no type {}", self.ty)))
    }
}

thread_local!(static USED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) });

/// An element of this family type was placed: it leads the next list.
pub fn note_used(family: &str, ty: &str) {
    USED.with(|u| u.borrow_mut().push(format!("{family} : {ty}")));
}

/// The families placed since the last [`take_used`].
pub(crate) fn used_families() -> Vec<String> {
    USED.with(|u| u.borrow().iter().filter_map(|l| Some(l.split_once(" : ")?.0.to_string())).collect())
}

pub const RECENT_MAX: usize = 8;

/// Moves what was placed since the last call to the front of `recent`; true if it changed.
pub fn take_used(recent: &mut Vec<String>) -> bool {
    let used = USED.with(|u| std::mem::take(&mut *u.borrow_mut()));
    let before = recent.clone();
    for u in used {
        recent.retain(|r| *r != u);
        recent.insert(0, u);
    }
    recent.truncate(RECENT_MAX);
    *recent != before
}

/// RGBA picture of `f`'s type values in the colours of its materials, glass let through;
/// `None` when it builds no body. Drawn at twice the size and averaged down.
pub fn colored_rgba(
    f: &Family,
    values: &[(String, ddc_geom::component::Value)],
    size: u32,
) -> Option<Vec<u8>> {
    let r = f.resolve(values, &[]).ok()?;
    paint_built(
        f,
        &f.pictured(&r, f.build_screen(&r, Lod::Medium).ok()?),
        size,
    )
}

/// `colored_rgba` of an already built body.
pub(crate) fn paint_built(
    f: &Family,
    b: &ddc_geom::component::Built,
    size: u32,
) -> Option<Vec<u8>> {
    if b.mesh.triangles.is_empty() {
        return None;
    }
    let looks: Vec<([u8; 3], bool)> = b
        .parts
        .iter()
        .map(|p| {
            let named = material_look::resolve(&p.material, p.color);
            let look = named.or_else(|| {
                material_look::resolve(
                    material_look::default_material(f.category.name(), &p.name),
                    p.color,
                )
            });
            let mut rgb = p.color.or(look.map(|l| l.rgb)).unwrap_or(0xB0A08C);
            // a leaf of the frame's material would merge with it: a shade lighter
            if p.name.starts_with("Leaf") {
                let light = |v: u32| v + (255 - v) / 4;
                rgb = light(rgb >> 16 & 255) << 16 | light(rgb >> 8 & 255) << 8 | light(rgb & 255);
            }
            let glass = look.is_some_and(|l| l.look.key == "glass");
            ([(rgb >> 16) as u8, (rgb >> 8) as u8, rgb as u8], glass)
        })
        .collect();
    let paint = |face: u32| {
        looks
            .get(face as usize)
            .copied()
            .unwrap_or(([176, 160, 140], false))
    };
    // what a wall carries is seen from the room, nearly face on: frame and leaf read apart
    let look = match f.hosting {
        Hosting::Wall => ddc_geom::v3(-0.45, 1.0, -0.3),
        _ => ddc_geom::v3(-1.0, 1.0, -0.8),
    };
    let big = thumb::render_along(&b.mesh, size * 2, look, &paint);
    Some(halve(&big, thumb::clamp_size(size * 2) as usize))
}

/// Averages 2x2 pixels of an RGBA square, colours weighted by their coverage.
fn halve(src: &[u8], n: usize) -> Vec<u8> {
    let h = n / 2;
    let mut out = vec![0u8; h * h * 4];
    for y in 0..h {
        for x in 0..h {
            let mut sum = [0u32; 4];
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let i = ((2 * y + dy) * n + 2 * x + dx) * 4;
                let a = u32::from(src[i + 3]);
                for c in 0..3 {
                    sum[c] += u32::from(src[i + c]) * a;
                }
                sum[3] += a;
            }
            let o = (y * h + x) * 4;
            for c in 0..3 {
                out[o + c] = sum[c].checked_div(sum[3]).unwrap_or(0) as u8;
            }
            out[o + 3] = (sum[3] / 4) as u8;
        }
    }
    out
}

pub const THUMB_PX: u32 = 80;
/// Time one frame may spend drawing thumbnails.
const FRAME_BUDGET: std::time::Duration = std::time::Duration::from_millis(12);

type Pixels = Option<Arc<Vec<u8>>>;

#[derive(Default)]
struct Thumbs {
    frame: u64,
    spent: std::time::Duration,
    pixels: HashMap<(u64, String), Pixels>,
    textures: HashMap<(u64, String), egui::TextureHandle>,
}

thread_local!(static THUMBS: RefCell<Thumbs> = RefCell::default());

/// The thumbnail pixels of `it`, `THUMB_PX` square: from the cache, else drawn while the frame's
/// time lasts, the rest on the frames that follow. Outer `None`: not drawn yet; inner: no body.
pub fn pixels(ctx: &egui::Context, it: &Item) -> Option<Pixels> {
    let key = (it.look, it.ty.clone());
    let frame = ctx.cumulative_pass_nr();
    let (hit, may) = THUMBS.with(|t| {
        let mut t = t.borrow_mut();
        if t.frame != frame {
            t.frame = frame;
            t.spent = Default::default();
        }
        (t.pixels.get(&key).cloned(), t.spent < FRAME_BUDGET)
    });
    if hit.is_some() {
        return hit;
    }
    if !may {
        ctx.request_repaint();
        return None;
    }
    let start = web_time::Instant::now();
    let values = it
        .fam
        .types
        .iter()
        .find(|t| t.name == it.ty)
        .map(|t| t.values.clone())
        .unwrap_or_default();
    let px = colored_rgba(&it.fam, &values, THUMB_PX).map(Arc::new);
    THUMBS.with(|t| {
        let mut t = t.borrow_mut();
        t.spent += start.elapsed();
        t.pixels.insert(key, px.clone());
    });
    Some(px)
}

/// [`pixels`] as a texture; `None`: not drawn yet or nothing to draw.
pub fn texture(ctx: &egui::Context, it: &Item) -> Option<egui::TextureHandle> {
    let key = (it.look, it.ty.clone());
    if let Some(t) = THUMBS.with(|t| t.borrow().textures.get(&key).cloned()) {
        return Some(t);
    }
    let px = pixels(ctx, it)??;
    let n = THUMB_PX as usize;
    let img = egui::ColorImage::from_rgba_unmultiplied([n, n], &px);
    let tex = ctx.load_texture("fam_pick.thumb", img, egui::TextureOptions::LINEAR);
    THUMBS.with(|t| t.borrow_mut().textures.insert(key, tex.clone()));
    Some(tex)
}

#[cfg(test)]
#[path = "fam_pick_tests.rs"]
mod tests;
