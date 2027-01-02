// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Content of the colleague's file a merge does not take over, counted by kind for the preview
//! and the report.

use rusqlite::Connection;

use super::settings::{has_table, no_base};
use super::Prepared;
use crate::Error;

/// Rows of a table a merge leaves in the other file.
struct Kind {
    name: &'static str,
    table: &'static str,
    /// What one entry is: rows with the same value count once.
    key: &'static str,
    /// Columns that make a difference.
    cols: &'static str,
    only: &'static str,
    /// Written outside the undo log: the common state is not known, only this file is.
    unlogged: bool,
    /// An entry of its own, so one deleted there is news too.
    own: bool,
}

const fn kind(name: &'static str, table: &'static str, key: &'static str, cols: &'static str) -> Kind {
    Kind { name, table, key, cols, only: "1", unlogged: false, own: false }
}

const KINDS: &[Kind] = &[
    Kind { own: true, ..kind("measurements", "measure", "id", "kind,view_kind,view_ref,anchors,label") },
    Kind { unlogged: true, ..kind("underlays", "underlay", "name", "source,unit,off_x,off_y,rot") },
    Kind { own: true, ..kind("attachments", "attachment", "name", "mime,length(data)") },
    kind("attachments", "value_source", "tbl||':'||id||':'||name", "url,page,quote,confidence"),
    Kind { unlogged: true, ..kind("family_drafts", "fam_doc", "name", "def") },
    kind("materials", "material_image", "hash", "length(bytes)"),
    kind("materials", "mesh_material", "scope||':'||key", "material"),
    kind("phases", "view_phase", "vkind||':'||ref", "*"),
    kind("options", "view_option", "vkind||':'||ref||':'||set_id", "option_id"),
    kind("view_graphics", "view_gfx", "vkind||':'||ref", "template,spec"),
    kind("view_graphics", "view_hidden", "vkind||':'||ref||':'||tbl||':'||elem", "1"),
    kind("object_styles", "object_style", "category", "spec"),
    kind("pinned", "el_pin", "kind||':'||ref", "1"),
    kind("groups", "group_member", "kind||':'||ref", "inst,key"),
    kind("legends", "anno_legend_row", "legend||':'||idx", "swatch,label"),
    kind("clashes", "coord_test", "name", "def"),
    Kind {
        only: "comment<>'' OR status IN ('reviewed','approved')",
        unlogged: true,
        ..kind("clashes", "clash_item", "test||':'||ka||ia||':'||kb||ib", "status,comment")
    },
    Kind {
        only: "ref=0 AND kind IN ('project_info','project_logo','country_profile','norm_project','hvac_profile','mep_std')",
        ..kind("project_info", "prop", "kind||':'||key", "value,unit")
    },
    Kind { only: "verified_at IS NOT NULL", ..kind("other", "value_src", "tbl||':'||id||':'||name", "verified_at") },
    kind("other", "param_lock", "tbl||':'||id||':'||name", "1"),
    kind("other", "elem_depth", "tbl||':'||id", "depth,discipline"),
    kind("other", "depth_cfg", "key", "value"),
    kind("other", "calc_settings", "key", "value"),
    kind("other", "zone_room", "room", "zone"),
    kind("other", "geom_join", "winner_kind||':'||winner||':'||loser_kind||':'||loser", "1"),
    Kind {
        only: "key IN ('query_filters','work_planes','elec_standard','insulation_lambda','roof_trim.reach',\
               'roof_trim.min_cover','roof_trim.min_height')",
        ..kind("other", "meta", "key", "value")
    },
    Kind { only: "key='pointclouds'", unlogged: true, ..kind("other", "meta", "key", "value") },
];

/// Entries by kind that are in the colleague's file, not here, and stay there.
pub(crate) fn out(db: &Connection, p: &Prepared) -> Result<Vec<(&'static str, usize)>, Error> {
    let mut out = vec![];
    for k in KINDS {
        if !has_table(db, "their", k.table)? {
            continue;
        }
        let here = has_table(db, "main", k.table)?;
        // after an earlier merge the base is their file of that time, with what was left out in it
        let base = !k.unlogged && !no_base(p) && p.peer.is_none() && has_table(db, "base", k.table)?;
        let of = |s: &str| format!("SELECT {} AS entry, {} FROM {s}.{} WHERE {}", k.key, k.cols, k.table, k.only);
        let mut sql = format!("SELECT entry FROM ({}", of("their"));
        if base {
            sql += &format!(" EXCEPT {}", of("base"));
        }
        if here {
            sql += &format!(" EXCEPT {}", of("main"));
        }
        sql += ")";
        if k.own && base && here {
            sql += &format!(
                " UNION SELECT entry FROM ({} INTERSECT {}) WHERE entry NOT IN (SELECT {} FROM their.{} WHERE {})",
                of("base"),
                of("main"),
                k.key,
                k.table,
                k.only
            );
        }
        let n: i64 = db.query_row(&format!("SELECT count(DISTINCT entry) FROM ({sql})"), [], |r| r.get(0))?;
        add(&mut out, k.name, n as usize);
    }
    Ok(out)
}

/// Adds `n` entries of a kind to a list; none adds nothing.
pub(crate) fn add(list: &mut Vec<(&'static str, usize)>, name: &'static str, n: usize) {
    match list.iter_mut().find(|x| x.0 == name) {
        Some(x) => x.1 += n,
        None if n > 0 => list.push((name, n)),
        None => {}
    }
}
