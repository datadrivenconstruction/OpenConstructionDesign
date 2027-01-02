// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The kinds the assistant and outside agents may change (`ddc_model::access`) as the program
//! names and shows them.

pub use ddc_model::access::{before, Access, Kind, KEY};

use ddc_model::access::MARK;
use ddc_model::Model;

/// Texts whose list names the kind.
pub fn name_keys(k: Kind) -> &'static [&'static str] {
    match k {
        Kind::Walls => &["geom_props.kind.wall"],
        Kind::Openings => &["geom_props.kind.opening"],
        Kind::Floors => &["geom_props.kind.slab", "geom_props.kind.ceiling", "geom_props.kind.roof"],
        Kind::Stairs => &["geom_props.kind.stair", "geom_props.kind.railing"],
        Kind::Structure => &["depth.disc_full.struct"],
        Kind::Services => &["depth.disc_full.mep"],
        Kind::Components => &["view_gfx.cat.comp"],
        Kind::Rooms => &["geom_props.kind.room"],
        Kind::Forms => &["geom_props.kind.mass", "geom_props.kind.solid"],
        Kind::Levels => &["doctext.levels", "view_gfx.cat.grid"],
        Kind::Terrain => &["geom_props.kind.toposolid"],
        Kind::Drawings => &["sheet.sec.sheets", "elem.anno.many"],
    }
}

pub fn name(k: Kind, t: &dyn Fn(&str) -> String) -> String {
    name_keys(k).iter().map(|k| t(k)).collect::<Vec<_>>().join(", ")
}

/// The choice for a drawn frame.
pub fn shown(m: &Model) -> Access {
    Access::parse(&super::ui::connect::shown(m, KEY).unwrap_or_default())
}

/// A refusal of the model's check in the person's language; `None`: another text.
pub fn said(text: &str) -> Option<String> {
    let (head, _) = text.split_once(MARK)?;
    let (el, code) = head.rsplit_once(" [")?;
    let kind = name(Kind::parse(code)?, &|k| crate::tr(k, &[]));
    let el = el.rsplit(": ").next().unwrap_or(el);
    Some(crate::tr("ai.access.refused", &[("what", el), ("kind", &kind), ("setting", &crate::tr("ai.access.title", &[]))]))
}

#[cfg(test)]
#[path = "access_tests.rs"]
mod tests;
