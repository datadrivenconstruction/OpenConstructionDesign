// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Native .dwg writer, storage AC1015 (R2000): the newest generation without page compression,
//! opened by current CAD tools. Written from the open format description; [`super::read_bytes`]
//! reads every record back.
//!
//! Written: layers, linetypes, text styles, blocks with attribute definitions, model space and
//! every paper space (`*Paper_Space`, `*Paper_SpaceN`) as its own layout, LINE, LWPOLYLINE, ARC, CIRCLE, TEXT, MTEXT,
//! INSERT with ATTRIBs and HATCH with polyline boundaries. Other entities are counted in
//! [`DwgWriteReport::unsupported`]; values R2000 cannot hold (true colours, text past the code
//! page) in [`DwgWriteReport::approximated`].

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::f64::consts::FRAC_PI_2;

use super::bits::{crc16, BitW};
use super::DwgError;
use crate::dxf::lower::in_paper;
use crate::dxf::{self, Common, DxfDocument, Entity, Pair};

/// What [`write_bytes`] wrote and what it left out: the export log.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DwgWriteReport {
    /// Records in the object map (tables, dictionaries, layouts and entities).
    pub objects: usize,
    /// Entities written: model space, paper space and block contents, attributes included.
    pub entities: usize,
    /// Entities not written, by kind.
    pub unsupported: BTreeMap<String, usize>,
    /// Values stored approximately, by what changed.
    pub approximated: BTreeMap<String, usize>,
}

impl DwgWriteReport {
    /// Export log lines: one per kind not written, one per approximation.
    pub fn log(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .unsupported
            .iter()
            .map(|(k, n)| format!("{k}: {n} not written (not supported by the DWG export)"))
            .collect();
        out.extend(self.approximated.iter().map(|(k, n)| format!("{k}: {n}")));
        out
    }

    fn skip(&mut self, kind: &str) {
        *self.unsupported.entry(kind.to_string()).or_default() += 1;
    }

    fn approx(&mut self, what: &str) {
        *self.approximated.entry(what.to_string()).or_default() += 1;
    }
}

const FILE_SENTINEL: [u8; 16] = [
    0x95, 0xA0, 0x4E, 0x28, 0x99, 0x82, 0x1A, 0xE5, 0x5E, 0x41, 0xE0, 0x5F, 0x9D, 0x3A, 0x4D, 0x00,
];
const HEADER_BEGIN: [u8; 16] = [
    0xCF, 0x7B, 0x1F, 0x23, 0xFD, 0xDE, 0x38, 0xA9, 0x5F, 0x7C, 0x68, 0xB8, 0x4E, 0x6D, 0x33, 0x5F,
];
const HEADER_END: [u8; 16] = [
    0x30, 0x84, 0xE0, 0xDC, 0x02, 0x21, 0xC7, 0x56, 0xA0, 0x83, 0x97, 0x47, 0xB1, 0x92, 0xCC, 0xA0,
];
const CLASSES_BEGIN: [u8; 16] = [
    0x8D, 0xA1, 0xC4, 0xB8, 0xC4, 0xA9, 0xF8, 0xC5, 0xC0, 0xDC, 0xF4, 0x5F, 0xE7, 0xCF, 0xB6, 0x8A,
];
const CLASSES_END: [u8; 16] = [
    0x72, 0x5E, 0x3B, 0x47, 0x3B, 0x56, 0x07, 0x3A, 0x3F, 0x23, 0x0B, 0xA0, 0x18, 0x30, 0x49, 0x75,
];

/// Class table: (DXF name, class name, graphic entity); type codes 500, 501, ...
const CLASSES: [(&str, &str, bool); 5] = [
    ("ACDBDICTIONARYWDFLT", "AcDbDictionaryWithDefault", false),
    ("ACDBPLACEHOLDER", "AcDbPlaceHolder", false),
    ("LAYOUT", "AcDbLayout", false),
    ("LWPOLYLINE", "AcDbPolyline", true),
    ("HATCH", "AcDbHatch", true),
];
const T_DICT_DEFAULT: u16 = 500;
const T_PLACEHOLDER: u16 = 501;
const T_LAYOUT: u16 = 502;
const T_LWPOLYLINE: u16 = 503;
const T_HATCH: u16 = 504;

/// Lineweights (1/100 mm) by stored index; 29 by layer, 30 by block, 31 default.
const LW: [i32; 24] = [
    0, 5, 9, 13, 15, 18, 20, 25, 30, 35, 40, 50, 53, 60, 70, 80, 90, 100, 106, 120, 140, 158, 200,
    211,
];

/// Creation and update date (Julian day): fixed, so equal input gives equal bytes.
const JULIAN_DAY: u32 = 2_460_000;

/// Writes `doc` as an AC1015 .dwg file.
pub fn write_bytes(doc: &DxfDocument) -> Result<(Vec<u8>, DwgWriteReport), DwgError> {
    write_bytes_named(doc, &[])
}

/// [`write_bytes`] with layout names given per paper-space block (`*Paper_Space`,
/// `*Paper_SpaceN`); they win over the names of the document's LAYOUT objects.
pub fn write_bytes_named(
    doc: &DxfDocument,
    layouts: &[(&str, &str)],
) -> Result<(Vec<u8>, DwgWriteReport), DwgError> {
    write_bytes_sheets(doc, layouts, &[])
}

/// [`write_bytes_named`] with the paper of paper-space blocks, width and height in mm: the
/// layout is set up on that paper, its area the whole sheet at 1:1. A block without one takes
/// the extents of what it holds.
pub fn write_bytes_sheets(
    doc: &DxfDocument,
    layouts: &[(&str, &str)],
    papers: &[(&str, [f64; 2])],
) -> Result<(Vec<u8>, DwgWriteReport), DwgError> {
    let mut w = Writer::new(doc);
    w.papers = papers.iter().map(|(b, s)| (key(b), *s)).collect();
    w.plan_named(layouts);
    let objs = w.encode();
    w.file(objs)
}

// ---------------------------------------------------------------- planning

/// Resolved appearance of one entity.
#[derive(Clone, Copy)]
struct Look {
    layer: u64,
    color: i16,
    /// 0 by layer, 1 by block, 2 continuous, 3 `lt`.
    ltf: u8,
    lt: u64,
    lw: u8,
    invisible: bool,
    ltscale: f64,
    thickness: f64,
}

enum Kind<'a> {
    Line(&'a dxf::Line),
    Lw(&'a dxf::LwPolyline),
    Circle(&'a dxf::Circle),
    Arc(&'a dxf::Arc),
    Text(&'a dxf::Text, u64),
    MText(&'a dxf::MText, u64),
    AttDef(&'a dxf::AttDef, u64),
    Insert {
        e: &'a dxf::Insert,
        block: u64,
        /// (handle, look) per attribute.
        attribs: Vec<(u64, Look)>,
        seqend: u64,
    },
    Hatch(Box<HatchD>),
}

struct Item<'a> {
    h: u64,
    look: Look,
    kind: Kind<'a>,
    common: Cow<'a, Common>,
}

struct BlockPlan<'a> {
    name: String,
    rec: u64,
    begin: u64,
    end: u64,
    layout: u64,
    layer: u64,
    flags: i32,
    base: [f64; 3],
    /// 2 model space, 1 paper space, 0 block definition.
    mode: u8,
    src: Vec<&'a Entity>,
    attdefs: &'a [dxf::AttDef],
    items: Vec<Item<'a>>,
}

struct LayerDef {
    name: String,
    h: u64,
    flags: i32,
    color: i32,
    ltype: u64,
    lw: u8,
    plot: bool,
}

struct LtypeDef<'a> {
    name: String,
    h: u64,
    src: Option<&'a dxf::LineType>,
}

struct StyleDef<'a> {
    name: String,
    h: u64,
    src: Option<&'a dxf::TextStyle>,
}

/// Handles of the fixed records.
#[derive(Default)]
struct Fixed {
    block_ctl: u64,
    layer_ctl: u64,
    style_ctl: u64,
    ltype_ctl: u64,
    view_ctl: u64,
    ucs_ctl: u64,
    vport_ctl: u64,
    appid_ctl: u64,
    dimstyle_ctl: u64,
    vpent_ctl: u64,
    nod: u64,
    groups: u64,
    mlstyles: u64,
    layouts: u64,
    plotsettings: u64,
    plotstyles: u64,
    placeholder: u64,
    lt_byblock: u64,
    lt_bylayer: u64,
    lt_cont: u64,
    appid: u64,
    dimstyle: u64,
    vport: u64,
    mlstyle: u64,
    layout_model: u64,
    layout_paper: u64,
}

struct Writer<'a> {
    doc: &'a DxfDocument,
    rep: DwgWriteReport,
    next: u64,
    f: Fixed,
    ltypes: Vec<LtypeDef<'a>>,
    layers: Vec<LayerDef>,
    styles: Vec<StyleDef<'a>>,
    blocks: Vec<BlockPlan<'a>>,
    ltype_of: HashMap<String, u64>,
    layer_of: HashMap<String, usize>,
    style_of: HashMap<String, u64>,
    block_of: HashMap<String, u64>,
    /// Layout name of the active paper space.
    paper_name: String,
    /// Further paper spaces: (layout handle, block index, layout name, tab order).
    more_layouts: Vec<(u64, usize, String, u32)>,
    /// Paper of a paper-space block, mm, by its lower-case name.
    papers: HashMap<String, [f64; 2]>,
}

fn key(s: &str) -> String {
    s.trim().to_lowercase()
}

fn num(p: &[Pair], code: i32) -> Option<f64> {
    p.iter()
        .find(|x| x.code == code)
        // num-lint: DXF group values are stored interchange text, always '.'-decimal, never typed by a user
        .and_then(|x| x.value.trim().parse::<f64>().ok())
        .filter(|v| v.is_finite())
}

/// Entity properties of a verbatim record (up to its subclass data).
fn raw_common(p: &[Pair]) -> Common {
    let mut c = Common::default();
    for x in p.iter().skip(1) {
        let int = || x.value.trim().parse::<i32>().ok();
        match x.code {
            100 if x.value.trim() != "AcDbEntity" => break,
            8 => c.layer = x.value.clone(),
            6 => c.linetype = Some(x.value.clone()),
            62 => c.color = int(),
            420 => c.true_color = int(),
            370 => c.lineweight = int(),
            39 | 48 | 60 | 67 => c.extra.push(x.clone()),
            _ => {}
        }
    }
    c
}

impl<'a> Writer<'a> {
    fn new(doc: &'a DxfDocument) -> Self {
        Writer {
            doc,
            rep: DwgWriteReport::default(),
            next: 1,
            f: Fixed::default(),
            ltypes: vec![],
            layers: vec![],
            styles: vec![],
            blocks: vec![],
            ltype_of: HashMap::new(),
            layer_of: HashMap::new(),
            style_of: HashMap::new(),
            block_of: HashMap::new(),
            paper_name: String::new(),
            more_layouts: vec![],
            papers: HashMap::new(),
        }
    }

    fn alloc(&mut self) -> u64 {
        let h = self.next;
        self.next += 1;
        h
    }

    fn plan_named(&mut self, layouts: &[(&str, &str)]) {
        let f = Fixed {
            block_ctl: self.alloc(),
            layer_ctl: self.alloc(),
            style_ctl: self.alloc(),
            ltype_ctl: self.alloc(),
            view_ctl: self.alloc(),
            ucs_ctl: self.alloc(),
            vport_ctl: self.alloc(),
            appid_ctl: self.alloc(),
            dimstyle_ctl: self.alloc(),
            vpent_ctl: self.alloc(),
            nod: self.alloc(),
            groups: self.alloc(),
            mlstyles: self.alloc(),
            layouts: self.alloc(),
            plotsettings: self.alloc(),
            plotstyles: self.alloc(),
            placeholder: self.alloc(),
            lt_byblock: self.alloc(),
            lt_bylayer: self.alloc(),
            lt_cont: self.alloc(),
            appid: self.alloc(),
            dimstyle: self.alloc(),
            vport: self.alloc(),
            mlstyle: self.alloc(),
            layout_model: self.alloc(),
            layout_paper: self.alloc(),
        };
        self.ltype_of.insert("byblock".into(), f.lt_byblock);
        self.ltype_of.insert("bylayer".into(), f.lt_bylayer);
        self.ltype_of.insert("continuous".into(), f.lt_cont);
        self.f = f;
        let doc = self.doc;
        for l in &doc.ltypes {
            if self.ltype_of.contains_key(&key(&l.name)) || l.name.trim().is_empty() {
                continue;
            }
            let h = self.alloc();
            self.ltype_of.insert(key(&l.name), h);
            self.ltypes.push(LtypeDef {
                name: l.name.clone(),
                h,
                src: Some(l),
            });
        }
        self.layer_h("0");
        for l in &doc.layers {
            // the first definition of a name wins; "0" exists already
            let known = self.layer_of.contains_key(&key(&l.name));
            if l.name.trim().is_empty() || (known && l.name.trim() != "0") {
                continue;
            }
            self.layer_h(&l.name);
            let i = self.layer_of[&key(&l.name)];
            self.set_layer(i, l);
        }
        self.style_h(Some("Standard"));
        for s in &doc.styles {
            if s.name.trim().is_empty() {
                continue;
            }
            if let Some(&h) = self.style_of.get(&key(&s.name)) {
                if let Some(d) = self.styles.iter_mut().find(|d| d.h == h) {
                    d.src = Some(s);
                }
                continue;
            }
            let h = self.alloc();
            self.style_of.insert(key(&s.name), h);
            self.styles.push(StyleDef {
                name: s.name.clone(),
                h,
                src: Some(s),
            });
        }
        // block records first: an INSERT may name a block defined later
        let model_src: Vec<&Entity> = doc.entities.iter().filter(|e| !in_paper(e)).collect();
        let paper_src: Vec<&Entity> = doc.entities.iter().filter(|e| in_paper(e)).collect();
        self.add_block("*Model_Space", 2, model_src, &[], 0, [0.0; 3], "0");
        self.add_block("*Paper_Space", 1, paper_src, &[], 0, [0.0; 3], "0");
        self.blocks[0].layout = self.f.layout_model;
        self.blocks[1].layout = self.f.layout_paper;
        let mut names = layout_names(doc);
        for (block, name) in layouts {
            let tab = names.get(&key(block)).map_or(0, |n| n.1);
            names.insert(key(block), (name.to_string(), tab));
        }
        self.paper_name = names
            .get("*paper_space")
            .map(|n| n.0.clone())
            .unwrap_or_else(|| "Layout1".into());
        let mut taken: Vec<String> = vec!["model".into(), key(&self.paper_name)];
        for b in &doc.blocks {
            let k = key(&b.name);
            if is_more_paper(&k) && !self.block_of.contains_key(&k) {
                let (mut name, tab) = names.get(&k).cloned().unwrap_or_else(|| (String::new(), 0));
                if name.trim().is_empty() || taken.contains(&key(&name)) {
                    name = (2..)
                        .map(|i| format!("Layout{i}"))
                        .find(|n| !taken.contains(&key(n)))
                        .unwrap_or_default();
                }
                taken.push(key(&name));
                for _ in &b.attdefs {
                    self.rep.skip("ATTDEF (outside a block definition)");
                }
                let src = b.entities.iter().collect();
                self.add_block(&b.name, 0, src, &[], 0, b.base, &b.layer);
                let lh = self.alloc();
                let i = self.blocks.len() - 1;
                self.blocks[i].layout = lh;
                self.more_layouts.push((lh, i, name, tab));
                continue;
            }
            if k == "*model_space" || k == "*paper_space" {
                let i = usize::from(k == "*paper_space");
                self.blocks[i].src.extend(b.entities.iter());
                for _ in &b.attdefs {
                    self.rep.skip("ATTDEF (outside a block definition)");
                }
                continue;
            }
            if self.block_of.contains_key(&k) || k.is_empty() {
                self.rep.skip("BLOCK (duplicate name)");
                continue;
            }
            let src = b.entities.iter().collect();
            self.add_block(&b.name, 0, src, &b.attdefs, b.flags, b.base, &b.layer);
        }
        // tabs: Model 0, the active layout 1, the others in their file's tab order
        self.more_layouts.sort_by_key(|l| l.3);
        for (n, l) in self.more_layouts.iter_mut().enumerate() {
            l.3 = n as u32 + 2;
        }
        for i in 0..self.blocks.len() {
            let src = std::mem::take(&mut self.blocks[i].src);
            let mut items = vec![];
            for e in src {
                self.plan_entity(e, &mut items);
            }
            let attdefs = self.blocks[i].attdefs;
            for a in attdefs {
                let style = self.style_h(None);
                let look = self.look(&a.common);
                let h = self.alloc();
                items.push(Item {
                    h,
                    look,
                    kind: Kind::AttDef(a, style),
                    common: Cow::Borrowed(&a.common),
                });
            }
            self.blocks[i].items = items;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn add_block(
        &mut self,
        name: &str,
        mode: u8,
        src: Vec<&'a Entity>,
        attdefs: &'a [dxf::AttDef],
        flags: i32,
        base: [f64; 3],
        layer: &str,
    ) {
        let rec = self.alloc();
        let begin = self.alloc();
        let end = self.alloc();
        let layer = self.layer_h(layer);
        self.block_of.insert(key(name), rec);
        self.blocks.push(BlockPlan {
            name: name.to_string(),
            rec,
            begin,
            end,
            layout: 0,
            layer,
            flags,
            base,
            mode,
            src,
            attdefs,
            items: vec![],
        });
    }

    /// Handle of a layer, created with default properties when the document lacks it.
    fn layer_h(&mut self, name: &str) -> u64 {
        let name = if name.trim().is_empty() { "0" } else { name };
        if let Some(&i) = self.layer_of.get(&key(name)) {
            return self.layers[i].h;
        }
        let h = self.alloc();
        self.layer_of.insert(key(name), self.layers.len());
        self.layers.push(LayerDef {
            name: name.to_string(),
            h,
            flags: 0,
            color: 7,
            ltype: self.f.lt_cont,
            lw: 31,
            plot: true,
        });
        h
    }

    fn set_layer(&mut self, i: usize, l: &dxf::Layer) {
        let ltype = match self.ltype_of.get(&key(&l.linetype)) {
            Some(&h) if h != self.f.lt_byblock && h != self.f.lt_bylayer => h,
            _ => self.f.lt_cont,
        };
        let lw = match num(&l.extra, 370).map(|v| v as i32) {
            Some(-3) | None => 31,
            Some(v) => self.lw_index(Some(v)),
        };
        if l.extra.iter().any(|p| p.code == 420) {
            // the layer keeps its colour index (code 62)
            self.rep
                .approx("true colour stored as nearest colour index");
        }
        let d = &mut self.layers[i];
        d.flags = l.flags;
        d.color = if l.color == 0 {
            7
        } else {
            l.color.clamp(-255, 255)
        };
        d.ltype = ltype;
        d.lw = lw;
        d.plot = !l
            .extra
            .iter()
            .any(|p| p.code == 290 && p.value.trim() == "0");
    }

    /// Text style by name; unknown names and `None` give "Standard".
    fn style_h(&mut self, name: Option<&str>) -> u64 {
        if let Some(&h) = name.and_then(|n| self.style_of.get(&key(n))) {
            return h;
        }
        if let Some(&h) = self.style_of.get("standard") {
            if name.is_some_and(|n| !n.trim().is_empty()) {
                self.rep.approx("unknown text style replaced by Standard");
            }
            return h;
        }
        let h = self.alloc();
        self.style_of.insert("standard".into(), h);
        self.styles.push(StyleDef {
            name: "Standard".into(),
            h,
            src: None,
        });
        h
    }

    fn lw_index(&mut self, v: Option<i32>) -> u8 {
        match v {
            None | Some(-1) => 29,
            Some(-2) => 30,
            Some(-3) => 31,
            Some(w) => {
                let (i, x) = LW
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, x)| (**x - w).abs())
                    .unwrap_or((0, &0));
                if *x != w {
                    self.rep.approx("lineweight rounded to a standard weight");
                }
                i as u8
            }
        }
    }

    fn look(&mut self, c: &Common) -> Look {
        let layer = self.layer_h(&c.layer);
        let color = match (c.color, c.true_color) {
            (_, Some(tc)) => {
                self.rep
                    .approx("true colour stored as nearest colour index");
                match c.color {
                    Some(i) if (1..=255).contains(&i) => i as i16,
                    _ => nearest_aci(tc),
                }
            }
            (Some(i), None) if (0..=256).contains(&i) => i as i16,
            (Some(i), None) if (-255..0).contains(&i) => -i as i16,
            _ => 256,
        };
        let (ltf, lt) = match c.linetype.as_deref().map(key).as_deref() {
            None | Some("bylayer") | Some("") => (0, 0),
            Some("byblock") => (1, 0),
            Some("continuous") => (2, 0),
            Some(n) => match self.ltype_of.get(n) {
                Some(&h) => (3, h),
                None => {
                    self.rep.approx("unknown linetype replaced by ByLayer");
                    (0, 0)
                }
            },
        };
        Look {
            layer,
            color,
            ltf,
            lt,
            lw: self.lw_index(c.lineweight),
            invisible: c
                .extra
                .iter()
                .any(|p| p.code == 60 && p.value.trim() == "1"),
            ltscale: num(&c.extra, 48).filter(|v| *v > 0.0).unwrap_or(1.0),
            thickness: num(&c.extra, 39).unwrap_or(0.0),
        }
    }

    fn plan_entity(&mut self, e: &'a Entity, out: &mut Vec<Item<'a>>) {
        let (common, mut kind): (Cow<'a, Common>, Kind<'a>) = match e {
            Entity::Line(x) => (Cow::Borrowed(&x.common), Kind::Line(x)),
            Entity::LwPolyline(x) => {
                if x.vertices.is_empty() {
                    self.rep.skip("LWPOLYLINE (no vertices)");
                    return;
                }
                (Cow::Borrowed(&x.common), Kind::Lw(x))
            }
            Entity::Circle(x) => (Cow::Borrowed(&x.common), Kind::Circle(x)),
            Entity::Arc(x) => (Cow::Borrowed(&x.common), Kind::Arc(x)),
            Entity::Text(x) => {
                let s = self.style_h(x.style.as_deref());
                (Cow::Borrowed(&x.common), Kind::Text(x, s))
            }
            Entity::MText(x) => {
                let s = self.style_h(x.style.as_deref());
                (Cow::Borrowed(&x.common), Kind::MText(x, s))
            }
            Entity::AttDef(x) => {
                let s = self.style_h(None);
                (Cow::Borrowed(&x.common), Kind::AttDef(x, s))
            }
            Entity::Insert(x) => {
                let k = key(&x.block);
                let Some(&block) = self.block_of.get(&k) else {
                    self.rep.skip("INSERT (block not defined)");
                    return;
                };
                if k == "*model_space" || k == "*paper_space" || is_more_paper(&k) {
                    self.rep.skip("INSERT (of a layout block)");
                    return;
                }
                let kind = Kind::Insert {
                    e: x,
                    block,
                    attribs: vec![],
                    seqend: 0,
                };
                (Cow::Borrowed(&x.common), kind)
            }
            Entity::Unknown(p) => {
                let name = p
                    .first()
                    .map(|x| x.value.trim().to_ascii_uppercase())
                    .unwrap_or_default();
                if name != "HATCH" {
                    self.rep.skip(if name.is_empty() {
                        "unnamed record"
                    } else {
                        &name
                    });
                    return;
                }
                match parse_hatch(p) {
                    Ok(d) => (Cow::Owned(raw_common(p)), Kind::Hatch(Box::new(d))),
                    Err(k) => {
                        self.rep.skip(k);
                        return;
                    }
                }
            }
        };
        let look = self.look(&common);
        let h = self.alloc();
        if let Kind::Insert {
            e, attribs, seqend, ..
        } = &mut kind
        {
            for a in &e.attribs {
                let look = self.look(&a.common);
                attribs.push((self.alloc(), look));
            }
            if !attribs.is_empty() {
                *seqend = self.alloc();
            }
        }
        out.push(Item {
            h,
            look,
            kind,
            common,
        });
    }

    // ------------------------------------------------------------ encoding

    fn encode(&mut self) -> Vec<Obj> {
        let f = &self.f;
        let mut v = vec![];
        let blocks: Vec<u64> = self.blocks[2..].iter().map(|b| b.rec).collect();
        v.push(control(
            f.block_ctl,
            48,
            &blocks,
            &[self.blocks[0].rec, self.blocks[1].rec],
        ));
        let layers: Vec<u64> = self.layers.iter().map(|l| l.h).collect();
        v.push(control(f.layer_ctl, 50, &layers, &[]));
        let styles: Vec<u64> = self.styles.iter().map(|s| s.h).collect();
        v.push(control(f.style_ctl, 52, &styles, &[]));
        let mut lts = vec![f.lt_cont];
        lts.extend(self.ltypes.iter().map(|l| l.h));
        v.push(control(
            f.ltype_ctl,
            56,
            &lts,
            &[f.lt_bylayer, f.lt_byblock],
        ));
        v.push(control(f.view_ctl, 60, &[], &[]));
        v.push(control(f.ucs_ctl, 62, &[], &[]));
        v.push(control(f.vport_ctl, 64, &[f.vport], &[]));
        v.push(control(f.appid_ctl, 66, &[f.appid], &[]));
        v.push(control(f.dimstyle_ctl, 68, &[f.dimstyle], &[]));
        v.push(control(f.vpent_ctl, 70, &[], &[]));
        v.push(dict(
            f.nod,
            0,
            42,
            &[
                ("ACAD_GROUP", f.groups),
                ("ACAD_LAYOUT", f.layouts),
                ("ACAD_MLINESTYLE", f.mlstyles),
                ("ACAD_PLOTSETTINGS", f.plotsettings),
                ("ACAD_PLOTSTYLENAME", f.plotstyles),
            ],
            None,
        ));
        v.push(dict(f.groups, f.nod, 42, &[], None));
        v.push(dict(
            f.mlstyles,
            f.nod,
            42,
            &[("Standard", f.mlstyle)],
            None,
        ));
        let mut entries: Vec<(&str, u64)> = vec![
            (self.paper_name.as_str(), f.layout_paper),
            ("Model", f.layout_model),
        ];
        entries.extend(self.more_layouts.iter().map(|l| (l.2.as_str(), l.0)));
        entries.sort_by_key(|e| key(e.0));
        v.push(dict(f.layouts, f.nod, 42, &entries, None));
        v.push(dict(f.plotsettings, f.nod, 42, &[], None));
        v.push(dict(
            f.plotstyles,
            f.nod,
            T_DICT_DEFAULT,
            &[("Normal", f.placeholder)],
            Some(f.placeholder),
        ));
        v.push(Obj::object(f.placeholder, T_PLACEHOLDER, f.plotstyles));
        v.push(ltype(f.lt_byblock, f.ltype_ctl, "ByBlock", "", 0.0, &[]));
        v.push(ltype(f.lt_bylayer, f.ltype_ctl, "ByLayer", "", 0.0, &[]));
        v.push(ltype(
            f.lt_cont,
            f.ltype_ctl,
            "Continuous",
            "Solid line",
            0.0,
            &[],
        ));
        for l in &self.ltypes {
            let (desc, len, pat) = match l.src {
                Some(s) => (
                    s.description.as_str(),
                    s.pattern_length,
                    s.pattern.as_slice(),
                ),
                None => ("", 0.0, &[][..]),
            };
            v.push(ltype(l.h, f.ltype_ctl, &l.name, desc, len, pat));
        }
        for l in &self.layers {
            v.push(layer(l, f.layer_ctl, f.placeholder));
        }
        for s in &self.styles {
            v.push(style(s, f.style_ctl));
        }
        let standard = self.style_of["standard"];
        v.push(appid(f.appid, f.appid_ctl));
        v.push(dimstyle(f.dimstyle, f.dimstyle_ctl, standard));
        let (model_ext, paper_ext) = (self.extents(0), self.extents(1));
        v.push(vport(f.vport, f.vport_ctl, &model_ext));
        v.push(mlstyle(f.mlstyle, f.mlstyles));
        v.push(layout(
            f.layout_model,
            f.layouts,
            "Model",
            0,
            self.blocks[0].rec,
            &model_ext,
            None,
        ));
        v.push(layout(
            f.layout_paper,
            f.layouts,
            &self.paper_name,
            1,
            self.blocks[1].rec,
            &paper_ext,
            self.papers.get(&key(&self.blocks[1].name)).copied(),
        ));
        for (lh, i, name, tab) in &self.more_layouts {
            let ext = self.extents(*i);
            v.push(layout(
                *lh,
                f.layouts,
                name,
                *tab,
                self.blocks[*i].rec,
                &ext,
                self.papers.get(&key(&self.blocks[*i].name)).copied(),
            ));
        }
        for b in &self.blocks {
            self.block(b, &mut v);
        }
        self.rep.entities = self
            .blocks
            .iter()
            .map(|b| {
                b.items
                    .iter()
                    .map(|i| {
                        1 + match &i.kind {
                            Kind::Insert { attribs, .. } => attribs.len(),
                            _ => 0,
                        }
                    })
                    .sum::<usize>()
            })
            .sum();
        v.sort_by_key(|o| o.h);
        v
    }

    fn block(&self, b: &BlockPlan, v: &mut Vec<Obj>) {
        let first = b.items.first().map_or(0, |i| i.h);
        let last = b.items.last().map_or(0, |i| i.h);
        let anonymous = b.flags & 1 != 0
            || (b.mode == 0 && b.name.starts_with('*') && !is_more_paper(&key(&b.name)));
        let has_attdefs = b.items.iter().any(|i| matches!(i.kind, Kind::AttDef(..)));
        let mut o = Obj::object(b.rec, 49, self.f.block_ctl);
        entry(&mut o, &b.name);
        o.m.b(anonymous).b(has_attdefs).b(false).b(false).b(false);
        p3(&mut o.m, b.base);
        tv(&mut o.m, "");
        o.m.rc(0); // no insert handles listed
        tv(&mut o.m, "");
        o.m.bl(0);
        o.x.h(3, b.begin)
            .h(4, first)
            .h(4, last)
            .h(3, b.end)
            .h(5, b.layout);
        v.push(o);
        let frame_look = Look {
            layer: b.layer,
            color: 256,
            ltf: 0,
            lt: 0,
            lw: 29,
            invisible: false,
            ltscale: 1.0,
            thickness: 0.0,
        };
        let own = Link {
            mode: 0,
            owner: b.rec,
            prev: 0,
            next: 0,
        };
        let mut o = Obj::entity(b.begin, 4, own, &frame_look);
        tv(&mut o.m, &b.name);
        v.push(o);
        v.push(Obj::entity(b.end, 5, own, &frame_look));
        for (k, it) in b.items.iter().enumerate() {
            let link = Link {
                mode: b.mode,
                owner: b.rec,
                prev: if k > 0 { b.items[k - 1].h } else { 0 },
                next: b.items.get(k + 1).map_or(0, |i| i.h),
            };
            self.item(it, link, v);
        }
    }

    fn item(&self, it: &Item, link: Link, v: &mut Vec<Obj>) {
        let l = &it.look;
        let standard = self.style_of["standard"];
        let o = match &it.kind {
            Kind::Line(x) => {
                let mut o = Obj::entity(it.h, 19, link, l);
                let (a, b) = (x.start.map(fin), x.end.map(fin));
                let m = &mut o.m;
                let z_zero = a[2] == 0.0 && b[2] == 0.0;
                m.b(z_zero).rd(a[0]);
                dd(m, b[0], a[0]);
                m.rd(a[1]);
                dd(m, b[1], a[1]);
                if !z_zero {
                    m.rd(a[2]);
                    dd(m, b[2], a[2]);
                }
                bt(m, l.thickness);
                m.b(true);
                o
            }
            Kind::Circle(x) => {
                let mut o = Obj::entity(it.h, 18, link, l);
                p3(&mut o.m, x.center);
                bd(&mut o.m, x.radius);
                bt(&mut o.m, l.thickness);
                o.m.b(true);
                o
            }
            Kind::Arc(x) => {
                let mut o = Obj::entity(it.h, 17, link, l);
                p3(&mut o.m, x.center);
                bd(&mut o.m, x.radius);
                bt(&mut o.m, l.thickness);
                o.m.b(true);
                bd(&mut o.m, x.start_angle.to_radians());
                bd(&mut o.m, x.end_angle.to_radians());
                o
            }
            Kind::Lw(x) => {
                let mut o = Obj::entity(it.h, T_LWPOLYLINE, link, l);
                lwpoly(&mut o.m, x, &it.common);
                o
            }
            Kind::Text(x, s) => {
                let mut o = Obj::entity(it.h, 1, link, l);
                text_body(&mut o.m, x.pos, x.height, x.rotation, &x.text);
                o.x.h(5, *s);
                o
            }
            Kind::MText(x, s) => {
                let mut o = Obj::entity(it.h, 44, link, l);
                let m = &mut o.m;
                let r = fin(x.rotation).to_radians();
                p3(m, x.pos);
                p3(m, [0.0, 0.0, 1.0]);
                p3(m, [r.cos(), r.sin(), 0.0]);
                bd(m, x.width);
                bd(m, x.height);
                m.bs(x.attach.filter(|a| (1..=9).contains(a)).unwrap_or(1) as u16);
                m.bs(1); // left to right
                bd(m, 0.0);
                bd(m, 0.0);
                tv(m, &x.text);
                m.bs(1); // line spacing "at least"
                bd(m, 1.0);
                m.b(false);
                o.x.h(5, *s);
                o
            }
            Kind::AttDef(x, s) => {
                let mut o = Obj::entity(it.h, 3, link, l);
                text_body(&mut o.m, x.pos, x.height, 0.0, &x.default);
                tv(&mut o.m, &x.tag);
                o.m.bs(0).rc(x.flags as u8);
                tv(&mut o.m, &x.prompt);
                o.x.h(5, *s);
                o
            }
            Kind::Insert {
                e,
                block,
                attribs,
                seqend,
            } => {
                let mut o = Obj::entity(it.h, 7, link, l);
                let m = &mut o.m;
                p3(m, e.pos);
                let s = e.scale.map(fin);
                if s == [1.0; 3] {
                    m.bb(3);
                } else {
                    m.bb(0).rd(s[0]);
                    dd(m, s[1], s[0]);
                    dd(m, s[2], s[0]);
                }
                bd(m, e.rotation.to_radians());
                p3(m, [0.0, 0.0, 1.0]);
                m.b(!attribs.is_empty());
                o.x.h(5, *block);
                if let (Some(a), Some(z)) = (attribs.first(), attribs.last()) {
                    o.x.h(4, a.0).h(4, z.0).h(3, *seqend);
                }
                v.push(o);
                for (k, (a, (h, al))) in e.attribs.iter().zip(attribs).enumerate() {
                    let link = Link {
                        mode: 0,
                        owner: it.h,
                        prev: if k > 0 { attribs[k - 1].0 } else { 0 },
                        next: attribs.get(k + 1).map_or(0, |x| x.0),
                    };
                    let mut o = Obj::entity(*h, 2, link, al);
                    text_body(&mut o.m, a.pos, a.height, 0.0, &a.value);
                    tv(&mut o.m, &a.tag);
                    o.m.bs(0).rc(a.flags as u8);
                    o.x.h(5, standard);
                    v.push(o);
                }
                if *seqend != 0 {
                    let link = Link {
                        mode: 0,
                        owner: it.h,
                        prev: 0,
                        next: 0,
                    };
                    v.push(Obj::entity(*seqend, 6, link, l));
                }
                return;
            }
            Kind::Hatch(d) => {
                let mut o = Obj::entity(it.h, T_HATCH, link, l);
                hatch(&mut o.m, d);
                o
            }
        };
        v.push(o);
    }

    /// Extents of model (0) or paper space (1) from the written geometry.
    fn extents(&self, block: usize) -> Ext {
        let mut e = Ext::empty();
        for it in &self.blocks[block].items {
            match &it.kind {
                Kind::Line(x) => {
                    e.add(x.start);
                    e.add(x.end);
                }
                Kind::Lw(x) => x.vertices.iter().for_each(|v| e.add([v.x, v.y, 0.0])),
                Kind::Circle(x) => e.add_circle(x.center, x.radius),
                Kind::Arc(x) => e.add_circle(x.center, x.radius),
                Kind::Text(x, _) => e.add(x.pos),
                Kind::MText(x, _) => e.add(x.pos),
                Kind::AttDef(x, _) => e.add(x.pos),
                Kind::Insert { e: x, .. } => e.add(x.pos),
                Kind::Hatch(d) => d
                    .paths
                    .iter()
                    .flat_map(|p| p.pts.iter())
                    .for_each(|(p, _)| e.add([p[0], p[1], d.elev])),
            }
        }
        e
    }

    // ------------------------------------------------------------ file

    fn file(mut self, objs: Vec<Obj>) -> Result<(Vec<u8>, DwgWriteReport), DwgError> {
        let framed: Vec<(u64, Vec<u8>)> = objs.iter().map(|o| (o.h, o.frame())).collect();
        let mut seed = 0xcbf2_9ce4_8422_2325u64;
        for (_, b) in &framed {
            for &x in b {
                seed = (seed ^ u64::from(x)).wrapping_mul(0x0100_0000_01b3);
            }
        }
        let header = section(&HEADER_BEGIN, &self.header_vars(seed).d, &HEADER_END);
        let classes = section(&CLASSES_BEGIN, &classes_data().d, &CLASSES_END);
        let mut out = vec![0u8; 0x58];
        let header_at = out.len();
        out.extend(&header);
        let classes_at = out.len();
        out.extend(&classes);
        out.extend([0u8; 0x200]);
        let objects_at = out.len();
        let mut map = Vec::with_capacity(framed.len());
        for (h, b) in &framed {
            map.push((*h, out.len()));
            out.extend(b);
        }
        let map_at = out.len();
        let map_bytes = object_map(&map);
        out.extend(&map_bytes);
        let free_at = out.len();
        out.extend(free_space(map.len(), objects_at));
        let template_at = out.len();
        let metric = self.header_num("$MEASUREMENT", 70).map_or(1, |v| v as u16);
        out.extend(0u16.to_le_bytes());
        out.extend(metric.min(1).to_le_bytes());
        if out.len() > u32::MAX as usize {
            return Err(super::err("drawing too large for the DWG format"));
        }
        out[..6].copy_from_slice(b"AC1015");
        out[0x0C] = 1;
        out[0x13..0x15].copy_from_slice(&30u16.to_le_bytes()); // ANSI_1252
        out[0x15..0x19].copy_from_slice(&5u32.to_le_bytes());
        let records = [
            (0u8, header_at, header.len()),
            (1, classes_at, classes.len()),
            (2, map_at, map_bytes.len()),
            (3, free_at, 53),
            (4, template_at, 4),
        ];
        for (i, (n, at, size)) in records.into_iter().enumerate() {
            let p = 0x19 + 9 * i;
            out[p] = n;
            out[p + 1..p + 5].copy_from_slice(&(at as u32).to_le_bytes());
            out[p + 5..p + 9].copy_from_slice(&(size as u32).to_le_bytes());
        }
        // file header CRC: seed 0, then XOR with the constant for 5 records
        let crc = crc16(0, &out[..0x46]) ^ 0x3CC4;
        out[0x46..0x48].copy_from_slice(&crc.to_le_bytes());
        out[0x48..0x58].copy_from_slice(&FILE_SENTINEL);
        self.rep.objects = map.len();
        Ok((out, self.rep))
    }

    fn header_num(&self, name: &str, code: i32) -> Option<f64> {
        self.doc
            .header
            .iter()
            .find(|h| h.name.eq_ignore_ascii_case(name))
            .and_then(|h| num(&h.values, code))
    }

    fn header_vars(&self, seed: u64) -> BitW {
        let f = &self.f;
        let mut out = BitW::default();
        let w = &mut out;
        for v in [412_148_564_080.0, 1.0, 1.0, 1.0] {
            bd(w, v);
        }
        for _ in 0..4 {
            tv(w, "");
        }
        w.bl(24).bl(0);
        w.h(5, 0); // current viewport entity header
        bits(w, &[true, true]); // DIMASO DIMSHO
                                // PLINEGEN ORTHOMODE REGENMODE FILLMODE QTEXTMODE PSLTSCALE LIMCHECK
        bits(w, &[false, false, true, true, false, true, false]);
        bits(w, &[true, false, false, false]); // USRTIMER SKPOLY ANGDIR SPLFRAME
        bits(w, &[false, true]); // MIRRTEXT WORLDVIEW
        bits(w, &[true, false, true]); // TILEMODE PLIMCHECK VISRETAIN
        bits(w, &[false, false]); // DISPSILH PELLIPSE
                                  // PROXYGRAPHICS TREEDEPTH LUNITS LUPREC AUNITS AUPREC ATTMODE PDMODE
        shorts(w, &[1, 3020, 2, 4, 0, 0, 1, 0]);
        // USERI1..5 SPLINESEGS SURFU SURFV SURFTYPE SURFTAB1 SURFTAB2 SPLINETYPE SHADEDGE
        // SHADEDIF UNITMODE MAXACTVP ISOLINES CMLJUST TEXTQLTY
        shorts(
            w,
            &[0, 0, 0, 0, 0, 8, 6, 6, 6, 6, 6, 6, 3, 70, 0, 64, 4, 0, 50],
        );
        bd(w, self.doc.ltscale());
        // TEXTSIZE TRACEWID SKETCHINC FILLETRAD THICKNESS ANGBASE PDSIZE PLINEWID USERR1..5
        // CHAMFERA..D FACETRES CMLSCALE CELTSCALE
        for v in [
            2.5, 1.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0,
            0.5, 1.0, 1.0,
        ] {
            bd(w, v);
        }
        tv(w, "acad"); // MENU
        w.bl(JULIAN_DAY).bl(0).bl(JULIAN_DAY).bl(0); // TDCREATE TDUPDATE
        w.bl(0).bl(0).bl(0).bl(0); // TDINDWG TDUSRTIMER
        w.bs(256); // CECOLOR
        w.h(0, self.next); // HANDSEED
        let layer0 = self.layers[self.layer_of["0"]].h;
        let standard = self.style_of["standard"];
        w.h(5, layer0).h(5, standard).h(5, f.lt_bylayer);
        w.h(5, f.dimstyle).h(5, f.mlstyle);
        bd(w, 0.0); // PSVPSCALE
        space(w, &self.extents(1));
        space(w, &self.extents(0));
        dim_vars(w, Some(standard));
        for h in [
            f.block_ctl,
            f.layer_ctl,
            f.style_ctl,
            f.ltype_ctl,
            f.view_ctl,
            f.ucs_ctl,
            f.vport_ctl,
            f.appid_ctl,
            f.dimstyle_ctl,
            f.vpent_ctl,
        ] {
            w.h(3, h);
        }
        w.h(5, f.groups).h(5, f.mlstyles).h(3, f.nod);
        shorts(w, &[1, 70]); // TSTACKALIGN TSTACKSIZE
        tv(w, ""); // HYPERLINKBASE
        tv(w, ""); // STYLESHEET
        w.h(5, f.layouts).h(5, f.plotsettings).h(5, f.plotstyles);
        let lw_display = self.header_num("$LWDISPLAY", 290).is_some_and(|v| v != 0.0);
        // CELWEIGHT by layer, EXTNAMES, colour-dependent plot styles; 0x200 = weights hidden
        let flags = 29 | 0x800 | 0x2000 | if lw_display { 0 } else { 0x200 };
        w.bl(flags);
        let units = self
            .header_num("$INSUNITS", 70)
            .filter(|u| (0.0..=24.0).contains(u))
            .map_or(0, |u| u as u16);
        w.bs(units);
        w.bs(0); // CEPSNTYPE by layer
        tv(w, &guid(seed));
        tv(w, &guid(seed.rotate_left(29) ^ 0x9E37_79B9_7F4A_7C15));
        w.h(5, self.blocks[1].rec).h(5, self.blocks[0].rec);
        w.h(5, f.lt_bylayer).h(5, f.lt_byblock).h(5, f.lt_cont);
        shorts(w, &[0, 0, 0, 0]);
        out
    }
}

// ---------------------------------------------------------------- records

/// One object before framing: data stream and handle stream.
struct Obj {
    h: u64,
    ty: u16,
    m: BitW,
    x: BitW,
}

#[derive(Clone, Copy)]
struct Link {
    /// 0 owned (by `owner`), 1 paper space, 2 model space.
    mode: u8,
    owner: u64,
    prev: u64,
    next: u64,
}

impl Obj {
    /// Non-graphic object: no reactors, `owner` (soft pointer), no extension dictionary.
    fn object(h: u64, ty: u16, owner: u64) -> Obj {
        let mut o = Obj {
            h,
            ty,
            m: BitW::default(),
            x: BitW::default(),
        };
        o.m.bl(0);
        o.x.h(4, owner).h(3, 0);
        o
    }

    /// Entity with its common data; prev/next links stored explicitly.
    fn entity(h: u64, ty: u16, link: Link, l: &Look) -> Obj {
        let mut o = Obj {
            h,
            ty,
            m: BitW::default(),
            x: BitW::default(),
        };
        let m = &mut o.m;
        m.b(false).bb(link.mode).bl(0).b(false);
        m.bs(l.color as u16);
        bd(m, l.ltscale);
        m.bb(l.ltf).bb(0).bs(u16::from(l.invisible)).rc(l.lw);
        if link.mode == 0 {
            o.x.h(4, link.owner);
        }
        o.x.h(3, 0).h(4, link.prev).h(4, link.next).h(5, l.layer);
        if l.ltf == 3 {
            o.x.h(5, l.lt);
        }
        o
    }

    /// MS size, type, data size in bits, own handle, no extended data, data, handles, CRC.
    fn frame(&self) -> Vec<u8> {
        let mut p = BitW::default();
        p.bs(self.ty);
        let at = p.n;
        p.rl(0);
        p.h(0, self.h);
        p.bs(0);
        p.append(&self.m);
        let data_end = p.n as u32;
        p.set_rl(at, data_end);
        p.append(&self.x);
        let mut out = vec![];
        push_ms(&mut out, p.d.len());
        out.extend(&p.d);
        let crc = crc16(0xC0C1, &out);
        out.extend(crc.to_le_bytes());
        out
    }
}

/// Name, 64-flag, xref index + 1, xref-dependent; then the xref block handle (null).
fn entry(o: &mut Obj, name: &str) {
    tv(&mut o.m, name);
    o.m.b(false).bs(0).b(false);
    o.x.h(5, 0);
}

fn control(h: u64, ty: u16, entries: &[u64], owned: &[u64]) -> Obj {
    let mut o = Obj::object(h, ty, 0);
    o.m.bl(entries.len() as u32);
    for &e in entries {
        o.x.h(2, e);
    }
    for &e in owned {
        o.x.h(3, e);
    }
    o
}

/// `*Paper_Space0`, `*Paper_Space1`, ...: the paper spaces of layouts other than the active one.
fn is_more_paper(k: &str) -> bool {
    k.strip_prefix("*paper_space")
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|c| c.is_ascii_digit()))
}

/// Layout name and tab order by lowercase paper-space block name, from the DXF OBJECTS LAYOUT
/// records (code 330 of `AcDbLayout` names the block record) and the BLOCK_RECORD table.
fn layout_names(doc: &DxfDocument) -> HashMap<String, (String, u32)> {
    let mut rec_name = HashMap::new();
    for t in doc.other_tables.iter().filter(|t| t.name == "BLOCK_RECORD") {
        for e in &t.entries {
            let h = e
                .iter()
                .find(|p| p.code == 5)
                .map(|p| p.value.trim().to_uppercase());
            let n = e.iter().find(|p| p.code == 2).map(|p| key(&p.value));
            if let (Some(h), Some(n)) = (h, n) {
                rec_name.insert(h, n);
            }
        }
    }
    let mut out = HashMap::new();
    for s in doc.other_sections.iter().filter(|s| s.name == "OBJECTS") {
        // (inside AcDbLayout, name, tab order)
        let mut cur: Option<(bool, String, u32)> = None;
        for p in &s.pairs {
            match (p.code, cur.as_mut()) {
                (0, _) => cur = (p.value == "LAYOUT").then(|| (false, String::new(), 0)),
                (100, Some(c)) => c.0 = p.value == "AcDbLayout",
                (1, Some(c)) if c.0 => c.1 = p.value.clone(),
                (71, Some(c)) if c.0 => c.2 = p.value.trim().parse().unwrap_or(0),
                (330, Some(c)) if c.0 => {
                    if let Some(b) = rec_name.get(&p.value.trim().to_uppercase()) {
                        out.entry(b.clone()).or_insert((c.1.clone(), c.2));
                    }
                    cur = None;
                }
                _ => {}
            }
        }
    }
    out
}

fn dict(h: u64, owner: u64, ty: u16, entries: &[(&str, u64)], default: Option<u64>) -> Obj {
    let mut o = Obj::object(h, ty, owner);
    o.m.bl(entries.len() as u32).bs(1).rc(0);
    for (name, eh) in entries {
        tv(&mut o.m, name);
        o.x.h(2, *eh);
    }
    if let Some(d) = default {
        o.x.h(5, d);
    }
    o
}

fn ltype(h: u64, owner: u64, name: &str, desc: &str, len: f64, pattern: &[f64]) -> Obj {
    let mut o = Obj::object(h, 57, owner);
    entry(&mut o, name);
    tv(&mut o.m, desc);
    let pattern = &pattern[..pattern.len().min(255)];
    let len = if len > 0.0 {
        len
    } else {
        pattern.iter().map(|d| fin(*d).abs()).sum()
    };
    bd(&mut o.m, len);
    o.m.rc(b'A').rc(pattern.len() as u8);
    for &d in pattern {
        bd(&mut o.m, d);
        o.m.bs(0).rd(0.0).rd(0.0);
        bd(&mut o.m, 1.0);
        bd(&mut o.m, 0.0);
        o.m.bs(0);
        o.x.h(5, 0);
    }
    o.m.bytes(&[0; 256]);
    o
}

fn layer(l: &LayerDef, owner: u64, plotstyle: u64) -> Obj {
    let mut o = Obj::object(l.h, 51, owner);
    entry(&mut o, &l.name);
    let off = l.color < 0;
    let mut f = 0u16;
    if l.flags & 1 != 0 {
        f |= 1;
    }
    if off {
        f |= 2;
    }
    if l.flags & 2 != 0 {
        f |= 4;
    }
    if l.flags & 4 != 0 {
        f |= 8;
    }
    if l.plot {
        f |= 16;
    }
    f |= u16::from(l.lw) << 5;
    o.m.bs(f).bs(l.color as i16 as u16);
    o.x.h(5, plotstyle).h(5, l.ltype);
    o
}

fn style(s: &StyleDef, owner: u64) -> Obj {
    let mut o = Obj::object(s.h, 53, owner);
    entry(&mut o, &s.name);
    let (flags, height, width, oblique, font, big) = match s.src {
        Some(t) => (
            t.flags,
            t.height,
            if t.width_factor > 0.0 {
                t.width_factor
            } else {
                1.0
            },
            t.oblique,
            t.font.as_str(),
            t.big_font.as_str(),
        ),
        None => (0, 0.0, 1.0, 0.0, "txt", ""),
    };
    // shape file, then vertical: the order real files use (and the independent reader in CI reads), not the
    // vertical-first order of the open format description
    o.m.b(flags & 1 != 0).b(flags & 4 != 0);
    bd(&mut o.m, height);
    bd(&mut o.m, width);
    bd(&mut o.m, oblique.to_radians());
    o.m.rc(0);
    bd(&mut o.m, if height > 0.0 { height } else { 2.5 });
    tv(&mut o.m, font);
    tv(&mut o.m, big);
    o
}

fn appid(h: u64, owner: u64) -> Obj {
    let mut o = Obj::object(h, 67, owner);
    entry(&mut o, "ACAD");
    o.m.rc(0);
    o
}

fn dimstyle(h: u64, owner: u64, text_style: u64) -> Obj {
    let mut o = Obj::object(h, 69, owner);
    entry(&mut o, "Standard");
    dim_vars(&mut o.m, None);
    o.m.b(false);
    o.x.h(5, text_style).h(5, 0).h(5, 0).h(5, 0).h(5, 0);
    o
}

/// Dimension variables in the shared order of the header and DIMSTYLE; the header also
/// carries the five handles before the lineweights.
fn dim_vars(w: &mut BitW, header_style: Option<u64>) {
    tv(w, ""); // DIMPOST
    tv(w, ""); // DIMAPOST
               // DIMSCALE DIMASZ DIMEXO DIMDLI DIMEXE DIMRND DIMDLE DIMTP DIMTM
    for v in [1.0, 2.5, 0.625, 3.75, 1.25, 0.0, 0.0, 0.0, 0.0] {
        bd(w, v);
    }
    bits(w, &[false; 6]); // DIMTOL DIMLIM DIMTIH DIMTOH DIMSE1 DIMSE2
    shorts(w, &[1, 8, 0]); // DIMTAD DIMZIN DIMAZIN
                           // DIMTXT DIMCEN DIMTSZ DIMALTF DIMLFAC DIMTVP DIMTFAC DIMGAP
    for v in [2.5, 2.5, 0.0, 25.4, 1.0, 0.0, 1.0, 0.625] {
        bd(w, v);
    }
    bd(w, 0.0); // DIMALTRND
    w.b(false).bs(3); // DIMALT DIMALTD
    bits(w, &[true, false, false, false]); // DIMTOFL DIMSAH DIMTIX DIMSOXD
    shorts(w, &[0, 0, 0]); // DIMCLRD DIMCLRE DIMCLRT
                           // DIMADEC DIMDEC DIMTDEC DIMALTU DIMALTTD DIMAUNIT DIMFRAC DIMLUNIT DIMDSEP DIMTMOVE DIMJUST
    shorts(w, &[0, 2, 2, 2, 2, 0, 0, 2, 46, 0, 0]);
    bits(w, &[false, false]); // DIMSD1 DIMSD2
    shorts(w, &[0, 8, 0, 0]); // DIMTOLJ DIMTZIN DIMALTZ DIMALTTZ
    w.b(false); // DIMUPT
    w.bs(3); // DIMATFIT
    if let Some(s) = header_style {
        // DIMTXSTY DIMLDRBLK DIMBLK DIMBLK1 DIMBLK2
        w.h(5, s).h(5, 0).h(5, 0).h(5, 0).h(5, 0);
    }
    w.bs(0xFFFE).bs(0xFFFE); // DIMLWD DIMLWE by block
}

fn vport(h: u64, owner: u64, model: &Ext) -> Obj {
    let mut o = Obj::object(h, 65, owner);
    entry(&mut o, "*Active");
    let (c, size) = model.view();
    let m = &mut o.m;
    bd(m, size[1]); // view height
    bd(m, size[0] / size[1]); // aspect ratio
    m.rd(c[0]).rd(c[1]); // view centre
    p3(m, [0.0; 3]); // target
    p3(m, [0.0, 0.0, 1.0]); // direction
    for v in [0.0, 50.0, 0.0, 0.0] {
        bd(m, v); // twist, lens length, front and back clip
    }
    m.bits(0, 4).rc(0); // view mode, render mode
    m.rd(0.0).rd(0.0).rd(1.0).rd(1.0); // lower left, upper right
    m.b(false).bs(1000).b(true).bits(3, 2); // UCSFOLLOW, circle zoom, fast zoom, UCSICON
    m.b(false).rd(10.0).rd(10.0); // grid
    m.b(false).b(false).bs(0); // snap on, style, isopair
    bd(m, 0.0); // snap rotation
    m.rd(0.0).rd(0.0).rd(10.0).rd(10.0); // snap base, spacing
    m.b(false).b(true); // unknown, UCS per viewport
    p3(m, [0.0; 3]);
    p3(m, [1.0, 0.0, 0.0]);
    p3(m, [0.0, 1.0, 0.0]);
    bd(m, 0.0);
    m.bs(0);
    o.x.h(5, 0).h(5, 0); // named UCS, base UCS
    o
}

fn mlstyle(h: u64, owner: u64) -> Obj {
    let mut o = Obj::object(h, 73, owner);
    let m = &mut o.m;
    tv(m, "Standard");
    tv(m, "");
    m.bs(0).bs(256);
    bd(m, FRAC_PI_2);
    bd(m, FRAC_PI_2);
    m.rc(2);
    for off in [0.5, -0.5] {
        bd(m, off);
        m.bs(256).bs(0);
    }
    o
}

fn layout(h: u64, owner: u64, name: &str, tab: u32, rec: u64, ext: &Ext, sheet: Option<[f64; 2]>) -> Obj {
    let mut o = Obj::object(h, T_LAYOUT, owner);
    let m = &mut o.m;
    let paper = tab > 0;
    let (lo, hi) = sheet.map_or_else(|| ext.limits(paper), |s| ([0.0; 2], s));
    tv(m, ""); // page setup
    tv(m, "none_device");
    m.bs(if paper { 688 } else { 1712 });
    for v in [7.5, 20.0, 7.5, 20.0] {
        // a sheet of known paper is drawn from the paper's corner
        let v = if sheet.is_some() { 0.0 } else { v };
        bd(m, v); // margins
    }
    bd(m, (hi[0] - lo[0]).max(1.0));
    bd(m, (hi[1] - lo[1]).max(1.0));
    tv(m, "");
    bd(m, 0.0);
    bd(m, 0.0); // plot origin
    m.bs(1).bs(0).bs(if paper { 5 } else { 0 }); // mm, rotation, plot type
    for _ in 0..4 {
        bd(m, 0.0); // window
    }
    tv(m, ""); // plot view name
    bd(m, 1.0);
    bd(m, 1.0); // real world and drawing units
    tv(m, ""); // style sheet
    m.bs(16); // scale 1:1
    bd(m, 1.0);
    bd(m, 0.0);
    bd(m, 0.0); // paper image origin
    tv(m, name);
    // tab order: the short codes (zero, one byte) read the same as a BS and as a BL
    match u8::try_from(tab) {
        Ok(0) => m.bb(2),
        Ok(t) => m.bb(1).rc(t),
        Err(_) => m.bl(tab),
    };
    m.bs(if paper { 1 } else { 0 });
    p3(m, [0.0; 3]); // insertion base
    m.rd(lo[0]).rd(lo[1]).rd(hi[0]).rd(hi[1]); // limits
    p3(m, [0.0; 3]); // UCS origin
    p3(m, [1.0, 0.0, 0.0]);
    p3(m, [0.0, 1.0, 0.0]);
    bd(m, 0.0);
    m.bs(0);
    p3(m, ext.min);
    p3(m, ext.max);
    o.x.h(4, rec).h(4, 0).h(5, 0).h(5, 0);
    o
}

fn text_body(m: &mut BitW, pos: [f64; 3], height: f64, rotation_deg: f64, text: &str) {
    let pos = pos.map(fin);
    let rot = fin(rotation_deg).to_radians();
    // no alignment point, zero oblique, width 1, generation and alignment 0
    let mut df: u8 = 0x02 | 0x04 | 0x10 | 0x20 | 0x40 | 0x80;
    if pos[2] == 0.0 {
        df |= 0x01;
    }
    if rot == 0.0 {
        df |= 0x08;
    }
    m.rc(df);
    if df & 0x01 == 0 {
        m.rd(pos[2]);
    }
    m.rd(pos[0]).rd(pos[1]);
    m.b(true).b(true); // default extrusion, zero thickness
    if df & 0x08 == 0 {
        m.rd(rot);
    }
    m.rd(fin(height));
    // the file holds the text itself, the document its DXF spelling
    tv(m, &crate::dxf::text::caret_codes(text));
}

fn lwpoly(m: &mut BitW, x: &dxf::LwPolyline, c: &Common) {
    let v = &x.vertices;
    let bulges = v.iter().any(|p| p.bulge != 0.0);
    let widths = v.iter().any(|p| p.start_width != 0.0 || p.end_width != 0.0);
    let const_w = num(&c.extra, 43).filter(|w| *w != 0.0);
    let elev = num(&c.extra, 38).filter(|e| *e != 0.0);
    let th = num(&c.extra, 39).filter(|t| *t != 0.0);
    let mut flag = 0u16;
    if x.closed() {
        flag |= 512;
    }
    if x.flags & 128 != 0 {
        flag |= 256;
    }
    for (on, bit) in [
        (const_w.is_some(), 4),
        (elev.is_some(), 8),
        (th.is_some(), 2),
        (bulges, 16),
        (widths, 32),
    ] {
        if on {
            flag |= bit;
        }
    }
    m.bs(flag);
    for o in [const_w, elev, th].into_iter().flatten() {
        bd(m, o);
    }
    m.bl(v.len() as u32);
    if bulges {
        m.bl(v.len() as u32);
    }
    if widths {
        m.bl(v.len() as u32);
    }
    let mut prev = [0.0; 2];
    for (i, p) in v.iter().enumerate() {
        let q = [fin(p.x), fin(p.y)];
        if i == 0 {
            m.rd(q[0]).rd(q[1]);
        } else {
            dd(m, q[0], prev[0]);
            dd(m, q[1], prev[1]);
        }
        prev = q;
    }
    if bulges {
        v.iter().for_each(|p| bd(m, p.bulge));
    }
    if widths {
        for p in v {
            bd(m, p.start_width);
            bd(m, p.end_width);
        }
    }
}

// ---------------------------------------------------------------- hatch

struct HatchPath {
    flag: u32,
    closed: bool,
    pts: Vec<([f64; 2], f64)>,
}

struct PatLine {
    angle: f64,
    base: [f64; 2],
    offset: [f64; 2],
    dashes: Vec<f64>,
}

struct HatchD {
    elev: f64,
    name: String,
    solid: bool,
    assoc: bool,
    paths: Vec<HatchPath>,
    style: u16,
    ptype: u16,
    angle: f64,
    scale: f64,
    double: bool,
    lines: Vec<PatLine>,
    seeds: Vec<[f64; 2]>,
}

/// HATCH from its DXF record; `Err` names the kind for the export log.
fn parse_hatch(p: &[Pair]) -> Result<HatchD, &'static str> {
    const BAD: &str = "HATCH (record not understood)";
    let mut c = Cur { p, i: 0 };
    while c.i < p.len() && !(p[c.i].code == 100 && p[c.i].value.trim() == "AcDbHatch") {
        c.i += 1;
    }
    let mut d = HatchD {
        elev: 0.0,
        name: "SOLID".into(),
        solid: true,
        assoc: false,
        paths: vec![],
        style: 0,
        ptype: 1,
        angle: 0.0,
        scale: 1.0,
        double: false,
        lines: vec![],
        seeds: vec![],
    };
    while c.i < p.len() && p[c.i].code != 91 {
        let x = &p[c.i];
        match x.code {
            30 => d.elev = c.f(c.i).ok_or(BAD)?,
            2 => d.name = x.value.trim().to_string(),
            70 => d.solid = x.value.trim() == "1",
            71 => d.assoc = x.value.trim() == "1",
            _ => {}
        }
        c.i += 1;
    }
    let np = c.int(91).ok_or(BAD)?;
    for _ in 0..np {
        let flag = c.int(92).ok_or(BAD)? as u32;
        if flag & 2 == 0 {
            return Err("HATCH (edge boundary)");
        }
        let has_bulge = c.int(72).ok_or(BAD)? != 0;
        let closed = c.int(73).ok_or(BAD)? != 0;
        let n = c.int(93).ok_or(BAD)?;
        let mut pts = Vec::with_capacity(n.min(p.len()));
        for _ in 0..n {
            let x = c.num(10).ok_or(BAD)?;
            let y = c.num(20).ok_or(BAD)?;
            let b = if has_bulge && c.peek() == Some(42) {
                c.num(42).ok_or(BAD)?
            } else {
                0.0
            };
            pts.push(([x, y], b));
        }
        if c.peek() == Some(97) {
            let k = c.int(97).ok_or(BAD)?;
            for _ in 0..k {
                c.num(330);
            }
        }
        d.paths.push(HatchPath { flag, closed, pts });
    }
    while c.i < p.len() {
        let code = p[c.i].code;
        match code {
            75 => d.style = c.int(75).ok_or(BAD)? as u16,
            76 => d.ptype = c.int(76).ok_or(BAD)? as u16,
            52 => d.angle = c.num(52).ok_or(BAD)?,
            41 => d.scale = c.num(41).ok_or(BAD)?,
            77 => d.double = c.int(77).ok_or(BAD)? != 0,
            78 => {
                let n = c.int(78).ok_or(BAD)?;
                for _ in 0..n {
                    let angle = c.num(53).ok_or(BAD)?;
                    let base = [c.num(43).ok_or(BAD)?, c.num(44).ok_or(BAD)?];
                    let offset = [c.num(45).ok_or(BAD)?, c.num(46).ok_or(BAD)?];
                    let nd = c.int(79).ok_or(BAD)?;
                    let dashes = (0..nd).map(|_| c.num(49)).collect::<Option<Vec<_>>>();
                    d.lines.push(PatLine {
                        angle,
                        base,
                        offset,
                        dashes: dashes.ok_or(BAD)?,
                    });
                }
            }
            98 => {
                let n = c.int(98).ok_or(BAD)?;
                for _ in 0..n {
                    d.seeds.push([c.num(10).ok_or(BAD)?, c.num(20).ok_or(BAD)?]);
                }
            }
            450..=470 => return Err("HATCH (gradient fill)"),
            _ => c.i += 1,
        }
    }
    Ok(d)
}

/// Cursor over pairs: each read takes the next pair when its code matches.
struct Cur<'p> {
    p: &'p [Pair],
    i: usize,
}

impl Cur<'_> {
    fn peek(&self) -> Option<i32> {
        self.p.get(self.i).map(|x| x.code)
    }
    fn f(&self, i: usize) -> Option<f64> {
        self.p[i]
            .value
            .trim()
            // num-lint: DXF group values are stored interchange text, always '.'-decimal, never typed by a user
            .parse::<f64>()
            .ok()
            .filter(|v| v.is_finite())
    }
    fn num(&mut self, code: i32) -> Option<f64> {
        if self.peek() != Some(code) {
            return None;
        }
        let v = self.f(self.i);
        self.i += 1;
        v
    }
    fn int(&mut self, code: i32) -> Option<usize> {
        let v = self.num(code)?;
        (v >= 0.0 && v.fract() == 0.0 && v <= self.p.len() as f64 + 64.0).then_some(v as usize)
    }
}

fn hatch(m: &mut BitW, d: &HatchD) {
    bd(m, d.elev);
    p3(m, [0.0, 0.0, 1.0]);
    tv(m, &d.name);
    m.b(d.solid).b(d.assoc).bl(d.paths.len() as u32);
    let mut pixel = false;
    for p in &d.paths {
        pixel |= p.flag & 4 != 0;
        let bulges = p.pts.iter().any(|x| x.1 != 0.0);
        m.bl(p.flag).b(bulges).b(p.closed).bl(p.pts.len() as u32);
        for (q, b) in &p.pts {
            m.rd(fin(q[0])).rd(fin(q[1]));
            if bulges {
                bd(m, *b);
            }
        }
        m.bl(0); // no boundary objects
    }
    m.bs(d.style).bs(d.ptype);
    if !d.solid {
        bd(m, d.angle.to_radians());
        bd(m, d.scale);
        m.b(d.double).bs(d.lines.len() as u16);
        for l in &d.lines {
            bd(m, l.angle.to_radians());
            for v in [l.base[0], l.base[1], l.offset[0], l.offset[1]] {
                bd(m, v);
            }
            m.bs(l.dashes.len() as u16);
            l.dashes.iter().for_each(|x| bd(m, *x));
        }
    }
    if pixel {
        bd(m, 0.0);
    }
    m.bl(d.seeds.len() as u32);
    for s in &d.seeds {
        m.rd(fin(s[0])).rd(fin(s[1]));
    }
}

// ---------------------------------------------------------------- sections

fn classes_data() -> BitW {
    let mut w = BitW::default();
    for (i, (dxf_name, class, graphic)) in CLASSES.iter().enumerate() {
        w.bs(500 + i as u16).bs(0);
        tv(&mut w, "ObjectDBX Classes");
        tv(&mut w, class);
        tv(&mut w, dxf_name);
        w.b(false).bs(if *graphic { 0x1F2 } else { 0x1F3 });
    }
    w
}

/// Sentinel, RL size, data, CRC (seed 0xC0C1 over size and data), end sentinel.
fn section(begin: &[u8; 16], data: &[u8], end: &[u8; 16]) -> Vec<u8> {
    let mut body = (data.len() as u32).to_le_bytes().to_vec();
    body.extend(data);
    let crc = crc16(0xC0C1, &body);
    let mut s = begin.to_vec();
    s.extend(body);
    s.extend(crc.to_le_bytes());
    s.extend(end);
    s
}

/// Object map: chunks of (handle delta, offset delta) under 2032 bytes, each with a
/// big-endian size and CRC; an empty chunk ends the map.
fn object_map(map: &[(u64, usize)]) -> Vec<u8> {
    let mut out = vec![];
    let mut i = 0;
    while i < map.len() {
        let mut body = vec![];
        let (mut h, mut off) = (0u64, 0i64);
        while i < map.len() && body.len() < 2000 {
            push_umc(&mut body, map[i].0 - h);
            push_mc(&mut body, map[i].1 as i64 - off);
            (h, off) = (map[i].0, map[i].1 as i64);
            i += 1;
        }
        let mut chunk = ((body.len() + 2) as u16).to_be_bytes().to_vec();
        chunk.extend(body);
        let crc = crc16(0xC0C1, &chunk);
        out.extend(chunk);
        out.extend(crc.to_be_bytes());
    }
    let last = [0u8, 2];
    out.extend(last);
    out.extend(crc16(0xC0C1, &last).to_be_bytes());
    out
}

/// Free-space record (53 bytes): object count, update date, objects offset, 4 size pairs.
fn free_space(count: usize, objects_at: usize) -> Vec<u8> {
    let mut v = vec![0u8; 4];
    v.extend((count as u32).to_le_bytes());
    v.extend(JULIAN_DAY.to_le_bytes());
    v.extend(0u32.to_le_bytes());
    v.extend((objects_at as u32).to_le_bytes());
    v.push(4);
    for n in [0x32u32, 0x64, 0x200, 0xFFFF_FFFF] {
        v.extend(n.to_le_bytes());
        v.extend(0u32.to_le_bytes());
    }
    v
}

// ---------------------------------------------------------------- extents

struct Ext {
    min: [f64; 3],
    max: [f64; 3],
}

impl Ext {
    fn empty() -> Ext {
        Ext {
            min: [1e20; 3],
            max: [-1e20; 3],
        }
    }
    fn add(&mut self, p: [f64; 3]) {
        if p.iter().all(|v| v.is_finite()) {
            for k in 0..3 {
                self.min[k] = self.min[k].min(p[k]);
                self.max[k] = self.max[k].max(p[k]);
            }
        }
    }
    fn add_circle(&mut self, c: [f64; 3], r: f64) {
        let r = fin(r).abs();
        self.add([c[0] - r, c[1] - r, c[2]]);
        self.add([c[0] + r, c[1] + r, c[2]]);
    }
    fn is_empty(&self) -> bool {
        self.min[0] > self.max[0]
    }
    /// Limits: the extents, or A3 landscape (paper) / 12 x 9 (model) when empty.
    fn limits(&self, paper: bool) -> ([f64; 2], [f64; 2]) {
        if self.is_empty() {
            return ([0.0; 2], if paper { [420.0, 297.0] } else { [12.0, 9.0] });
        }
        ([self.min[0], self.min[1]], [self.max[0], self.max[1]])
    }
    /// View centre and size (width, height) covering the extents.
    fn view(&self) -> ([f64; 2], [f64; 2]) {
        let (lo, hi) = self.limits(false);
        let w = (hi[0] - lo[0]).max(1e-6);
        let h = (hi[1] - lo[1]).max(1e-6);
        (
            [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0],
            [w * 1.1, h * 1.1],
        )
    }
}

/// INSBASE .. UCS block of one space in the header.
fn space(w: &mut BitW, e: &Ext) {
    let (lo, hi) = e.limits(false);
    p3(w, [0.0; 3]); // INSBASE
    p3(w, e.min);
    p3(w, e.max);
    w.rd(lo[0]).rd(lo[1]).rd(hi[0]).rd(hi[1]);
    bd(w, 0.0); // ELEVATION
    p3(w, [0.0; 3]);
    p3(w, [1.0, 0.0, 0.0]);
    p3(w, [0.0, 1.0, 0.0]);
    w.h(5, 0).h(5, 0).bs(0).h(5, 0); // UCSNAME ORTHOREF ORTHOVIEW UCSBASE
    for _ in 0..6 {
        p3(w, [0.0; 3]);
    }
}

// ---------------------------------------------------------------- field helpers

fn fin(v: f64) -> f64 {
    if v.is_finite() {
        v
    } else {
        0.0
    }
}

fn bd(w: &mut BitW, v: f64) {
    w.bd(fin(v));
}

fn p3(w: &mut BitW, p: [f64; 3]) {
    for v in p {
        bd(w, v);
    }
}

/// Double with a default: the default itself takes two bits.
fn dd(w: &mut BitW, v: f64, def: f64) {
    if v.to_bits() == def.to_bits() {
        w.bb(0);
    } else {
        w.bb(3).rd(fin(v));
    }
}

/// Thickness: one set bit for zero.
fn bt(w: &mut BitW, v: f64) {
    let v = fin(v);
    if v == 0.0 {
        w.b(true);
    } else {
        w.b(false);
        w.bd(v);
    }
}

fn bits(w: &mut BitW, v: &[bool]) {
    for &b in v {
        w.b(b);
    }
}

fn shorts(w: &mut BitW, v: &[u16]) {
    for &s in v {
        w.bs(s);
    }
}

/// Text in code page ANSI_1252 with a closing zero; other characters as `\U+XXXX`.
fn tv(w: &mut BitW, s: &str) {
    let mut b = Vec::with_capacity(s.len());
    let mut buf = [0u16; 2];
    for ch in s.chars() {
        // the length is a 16-bit count (closing zero included)
        if b.len() + 14 >= u16::MAX as usize {
            break;
        }
        let u = ch as u32;
        if (1..0x80).contains(&u) || (0xA0..=0xFF).contains(&u) {
            b.push(u as u8);
        } else if u != 0 {
            for unit in ch.encode_utf16(&mut buf) {
                b.extend(format!("\\U+{unit:04X}").bytes());
            }
        }
    }
    if b.is_empty() {
        w.bs(0);
        return;
    }
    w.bs(b.len() as u16 + 1).bytes(&b).rc(0);
}

fn push_ms(out: &mut Vec<u8>, mut v: usize) {
    while v >= 0x8000 {
        out.extend((((v & 0x7FFF) as u16) | 0x8000).to_le_bytes());
        v >>= 15;
    }
    out.extend((v as u16).to_le_bytes());
}

fn push_umc(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v & 0x7F) as u8 | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn push_mc(out: &mut Vec<u8>, v: i64) {
    let neg = v < 0;
    let mut u = v.unsigned_abs();
    while u >= 0x40 {
        out.push((u & 0x7F) as u8 | 0x80);
        u >>= 7;
    }
    out.push(u as u8 | if neg { 0x40 } else { 0 });
}

fn guid(seed: u64) -> String {
    let a = seed ^ 0x5DEE_CE66_D1CE_4E5B;
    let b = a.wrapping_mul(0x2545_F491_4F6C_DD1D);
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:04X}-{:012X}}}",
        a >> 32,
        (a >> 16) & 0xFFFF,
        a & 0xFFFF,
        b >> 48,
        b & 0xFFFF_FFFF_FFFF
    )
}

// ---------------------------------------------------------------- colours

/// RGB of a colour index (1..255) of the standard palette.
fn aci_rgb(i: u8) -> [u8; 3] {
    const BASE: [[u8; 3]; 10] = [
        [0, 0, 0],
        [255, 0, 0],
        [255, 255, 0],
        [0, 255, 0],
        [0, 255, 255],
        [0, 0, 255],
        [255, 0, 255],
        [255, 255, 255],
        [128, 128, 128],
        [192, 192, 192],
    ];
    match i {
        0..=9 => BASE[i as usize],
        250..=255 => {
            let g = [51, 91, 132, 173, 214, 255][(i - 250) as usize];
            [g; 3]
        }
        _ => {
            let hue = f64::from(i / 10 - 1) * 15.0;
            let s = i % 10;
            let v = [255.0, 204.0, 153.0, 127.0, 76.0][(s / 2) as usize];
            let x = 1.0 - ((hue / 60.0) % 2.0 - 1.0).abs();
            let full = match (hue / 60.0) as u32 {
                0 => [1.0, x, 0.0],
                1 => [x, 1.0, 0.0],
                2 => [0.0, 1.0, x],
                3 => [0.0, x, 1.0],
                4 => [x, 0.0, 1.0],
                _ => [1.0, 0.0, x],
            };
            full.map(|c: f64| {
                let c = if s % 2 == 1 { 0.5 + 0.5 * c } else { c };
                (v * c).round() as u8
            })
        }
    }
}

/// Index 7 is black on paper and white on a dark screen: it stands for black, never for white
/// or a pale tint, which would print as a black area.
fn nearest_aci(rgb: i32) -> i16 {
    let t = [(rgb >> 16) & 255, (rgb >> 8) & 255, rgb & 255];
    if t.iter().all(|c| *c < 26) {
        return 7;
    }
    (1..=255u8)
        .filter(|i| *i != 7)
        .min_by_key(|&i| {
            let c = aci_rgb(i);
            (0..3).map(|k| (i32::from(c[k]) - t[k]).pow(2)).sum::<i32>()
        })
        .map_or(7, i16::from)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The LAYOUT object read field by field with the widths of the format (R2000): every field
    /// must end where the next one starts and the last one at the end of the data. A field
    /// written wider or narrower than the format shifts all later ones for any other reader.
    #[test]
    fn layout_fields_have_the_widths_of_the_format() {
        use super::super::bits::Bits;
        #[derive(Clone, Copy)]
        enum F {
            Bl,
            Bs,
            Bd,
            Tv,
            Rd,
        }
        use F::*;
        let mut spec = vec![Bl, Tv, Tv, Bs]; // reactors, printer, paper size, plot flags
        spec.extend([Bd; 6]); // margins, paper width and height
        spec.extend([Tv, Bd, Bd, Bs, Bs, Bs]); // media, plot origin, units, rotation, type
        spec.extend([Bd; 4]); // plot window
        spec.extend([Tv, Bd, Bd, Tv, Bs, Bd, Bd, Bd]); // view, units, style sheet, scale, image origin
        spec.extend([Tv, Bs, Bs]); // name, tab order, flags
        spec.extend([Bd; 3]); // insertion base
        spec.extend([Rd; 4]); // limits
        spec.extend([Bd; 9]); // UCS origin, x axis, y axis
        spec.extend([Bd, Bs]); // elevation, orthographic type
        spec.extend([Bd; 6]); // extents
        for (tab, ext) in [(0u32, Ext::empty()), (1, Ext::empty()), (7, Ext::empty())] {
            let o = layout(0x40, 0x1F, "Sheet", tab, 0x41, &ext, None);
            let mut r = Bits::new(&o.m.d);
            r.end = o.m.n;
            let mut at = vec![];
            for f in &spec {
                at.push(r.pos);
                match f {
                    Bl => drop(r.bl().unwrap()),
                    Bs => drop(r.bs().unwrap()),
                    Bd => drop(r.bd().unwrap()),
                    Tv => drop(r.tv_raw().unwrap()),
                    Rd => drop(r.rd().unwrap()),
                }
            }
            assert_eq!(r.pos, o.m.n, "tab {tab}: the fields end where the data ends");
            // the tab order is a short field: 2 bits for zero, 10 for one byte, never the 18 of a BS
            let order = at[at.len() - 26];
            assert!(at[at.len() - 25] - order <= 10, "tab {tab}: tab order too wide");
        }
    }

    #[test]
    fn a_layout_is_set_up_on_the_paper_of_its_sheet() {
        use super::super::bits::Bits;
        let o = layout(0x40, 0x1F, "Sheet", 1, 0x41, &Ext::empty(), Some([841.0, 594.0]));
        let mut r = Bits::new(&o.m.d);
        r.end = o.m.n;
        r.bl().unwrap();
        r.tv_raw().unwrap();
        r.tv_raw().unwrap();
        r.bs().unwrap();
        let v: Vec<f64> = (0..6).map(|_| r.bd().unwrap()).collect();
        assert_eq!(v, [0.0, 0.0, 0.0, 0.0, 841.0, 594.0], "margins, paper width and height");
    }

    #[test]
    fn modular_encodings_read_back() {
        for v in [0u64, 1, 0x7F, 0x80, 0x3FFF, 0x4000, 1 << 40] {
            let mut b = vec![];
            push_umc(&mut b, v);
            let mut p = 0;
            assert_eq!(super::super::bits::umc(&b, &mut p).unwrap(), v);
            assert_eq!(p, b.len());
        }
        for v in [0i64, 1, -1, 63, 64, -64, -65, 0x1234_5678, -0x1234_5678] {
            let mut b = vec![];
            push_mc(&mut b, v);
            let mut p = 0;
            assert_eq!(super::super::bits::mc(&b, &mut p).unwrap(), v, "{v}");
            assert_eq!(p, b.len());
        }
        for v in [0usize, 1, 0x7FFF, 0x8000, 0x12_3456] {
            let mut b = vec![];
            push_ms(&mut b, v);
            let mut p = 0;
            assert_eq!(super::super::bits::ms(&b, &mut p).unwrap() as usize, v);
        }
    }

    #[test]
    fn palette_and_nearest_index() {
        assert_eq!(aci_rgb(10), [255, 0, 0]);
        assert_eq!(aci_rgb(11), [255, 128, 128]);
        assert_eq!(aci_rgb(30), [255, 128, 0]);
        assert_eq!(nearest_aci(0xFF0000), 1);
        assert_eq!(nearest_aci(0x0000FF), 5);
        assert_eq!(nearest_aci(0x808080), 8);
        assert_eq!(nearest_aci(0x000000), 7);
        for pale in [0xFFFFFF, 0xF0F0F0, 0xFAF0E6] {
            assert_eq!(nearest_aci(pale), 255, "{pale:06X} must not print black");
        }
    }

    #[test]
    fn a_text_is_written_without_the_caret_spelling_of_dxf() {
        let mut w = BitW::default();
        text_body(&mut w, [0.0; 3], 2.5, 0.0, "x^ J 2^ 3");
        let mut r = super::super::bits::Bits::new(&w.d);
        r.rc().unwrap();
        assert_eq!((r.rd().unwrap(), r.rd().unwrap()), (0.0, 0.0));
        assert!(r.b().unwrap() && r.b().unwrap());
        assert_eq!(r.rd().unwrap(), 2.5);
        assert_eq!(r.tv_raw().unwrap(), b"x^J 2^3".to_vec());
    }

    #[test]
    fn text_outside_the_code_page_is_escaped() {
        let mut w = BitW::default();
        tv(&mut w, "a\u{e9}\u{3a9}\u{1F600}");
        let mut r = super::super::bits::Bits::new(&w.d);
        let raw = r.tv_raw().unwrap();
        assert_eq!(raw, b"a\xe9\\U+03A9\\U+D83D\\U+DE00".to_vec());
        let s = crate::dxf::codepage::decode(&raw, super::super::header::codepage_index(30));
        assert_eq!(
            crate::dxf::text::decode_unicode(&s),
            "a\u{e9}\u{3a9}\u{1F600}"
        );
    }
}
