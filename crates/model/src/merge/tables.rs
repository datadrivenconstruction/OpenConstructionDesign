// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Which tables merge and how: main tables (`id`) hold elements; parts without `id` belong to an
//! element and are compared as a group; derived and service tables are not compared. A new table
//! with `id` joins the merge automatically; its references must be declared in `integrity::REFS`.

use std::collections::HashSet;

use rusqlite::{Connection, OptionalExtension};

use crate::Error;

/// How a part is attached to an element.
pub(crate) enum Owner {
    /// (column, parent table).
    Col(&'static str, &'static str),
    /// (kind column holding the table name, id column).
    Poly(&'static str, &'static str),
}

/// Part of an element: `key` is the field by which the group merges row by row (otherwise as a whole).
pub(crate) struct Child {
    pub table: &'static str,
    pub owner: Owner,
    pub key: Option<&'static str>,
}

const fn col(table: &'static str, c: &'static str, parent: &'static str) -> Child {
    Child {
        table,
        owner: Owner::Col(c, parent),
        key: None,
    }
}

const fn poly(
    table: &'static str,
    kind: &'static str,
    id: &'static str,
    key: Option<&'static str>,
) -> Child {
    Child {
        table,
        owner: Owner::Poly(kind, id),
        key,
    }
}

pub(crate) static CHILDREN: &[Child] = &[
    col("wall_type_layer", "wtype", "wall_type"),
    col("slab_type_layer", "stype", "slab_type"),
    col("slab_vertex", "slab", "slab"),
    col("roof_vertex", "roof", "roof"),
    col("ceiling_vertex", "ceiling", "ceiling"),
    col("shaft_vertex", "shaft", "shaft"),
    col("railing_vertex", "railing", "railing"),
    col("railing_host", "railing", "railing"),
    col("raft_vertex", "raft", "raft"),
    col("beam_system_vertex", "sys", "beam_system"),
    col("curtain_panel", "cw", "curtain_wall"),
    col("d_vertex", "polyline", "d_polyline"),
    col("d_attdef", "block", "d_block"),
    col("d_attr", "insert_id", "d_insert"),
    col("param", "element", "element"),
    col("mass_paint", "mass", "mass"),
    // boolean link: `result` owns the row, `a` and `b` are mass ids (see EXTRA_REFS)
    col("mass_bool", "result", "mass"),
    col("slab_shape", "slab", "slab"),
    col("wall_profile", "wall", "wall"),
    col("wall_attach", "wall", "wall"),
    col("wall_attach_level", "wall", "wall"),
    col("roof_ext", "roof", "roof"),
    col("topo_point", "topo", "toposolid"),
    col("sheet_rev", "sheet", "sheet"),
    col("sheet_set_item", "sheet_set", "sheet_set"),
    col("pparam_cat", "param", "pparam"),
    col("solid_host", "solid", "solid"),
    col("load_combo_term", "combo", "load_combo"),
    poly("prop", "kind", "ref", Some("key")),
    poly("elem_phase", "kind", "ref", None),
    poly("pparam_val", "kind", "ref", Some("param")),
    poly("sketch", "host_kind", "host", None),
    poly("boundary_link", "host_kind", "host", Some("edge")),
    poly("mass_host", "kind", "ref", None),
    poly("ext_ref", "kind", "ref", Some("guid")),
    poly("option_member", "kind", "ref", None),
    poly("scope_type_uid", "kind", "ref", None),
    col("scope_on", "intent", "scope_intent"),
];

/// References missing from `integrity::REFS`.
const EXTRA_REFS: &[(&str, &str, &str)] = &[
    ("mass_host", "mass", "mass"),
    ("mass_bool", "a", "mass"),
    ("mass_bool", "b", "mass"),
    ("pparam_val", "param", "pparam"),
    ("elem_phase", "created", "phase"),
    ("elem_phase", "demolished", "phase"),
    ("design_option", "set_id", "design_option_set"),
    ("option_member", "option_id", "design_option"),
    // a linked outline edge may outlive its wall (state «source deleted»): merge-only ref
    ("boundary_link", "wall", "wall"),
];

/// References only a merge (or a comparison with another file) follows: a file read alone keeps
/// the order and the text hash of older releases.
const MERGE_REFS: &[(&str, &str, &str)] = &[
    ("opening", "etype", "elem_type"),
    ("stair", "etype", "elem_type"),
    ("railing", "etype", "elem_type"),
    ("curtain_wall", "etype", "elem_type"),
    ("ramp", "etype", "elem_type"),
    ("iso_footing", "etype", "elem_type"),
    ("strip_footing", "etype", "elem_type"),
    ("raft", "etype", "elem_type"),
    ("iso_footing", "col", "col"),
    ("strip_footing", "wall", "wall"),
    ("group_inst", "grp", "el_group"),
    ("group_inst", "level", "level"),
    ("mep_port", "comp", "comp"),
    ("mep_port", "system", "mep_system"),
    ("mep_port", "stub", "mep_run"),
    ("asm_joint", "a", "comp"),
    ("asm_joint", "b", "comp"),
    ("freeform", "level", "level"),
    ("shell_elem", "level", "level"),
    ("shell_elem", "host", "freeform"),
    ("panel_system", "host", "freeform"),
    ("gridshell", "level", "level"),
    ("gridshell", "mtype", "member_type"),
    ("gridshell", "edge_type", "member_type"),
    ("mesh", "level", "level"),
    ("steel_conn", "level", "level"),
    ("wall_spline", "level", "level"),
    ("wall_spline", "wtype", "wall_type"),
    ("viewport", "view3d", "view_def"),
    ("mass_host", "level", "level"),
    ("opening_comp", "comp", "comp"),
    ("solid_comp", "comp", "comp"),
    ("wall_spline_piece", "spline", "wall_spline"),
    ("steel_conn_part", "solid", "solid"),
];

/// "Kind + id" references only a merge follows; the kind is a table or one of [`KIND_ALIASES`].
const MERGE_POLY: &[(&str, &str, &str)] = &[
    ("analytical_adj", "kind", "ref"),
    ("rebar_cover", "host_kind", "host"),
    ("rebar_set", "host_kind", "host"),
    ("brace", "host_a", "ref_a"),
    ("brace", "host_b", "ref_b"),
    ("recipe_part", "tbl", "el"),
];

/// Parts without `id` only a merge carries with their element.
static MERGE_CHILDREN: &[Child] = &[
    col("opening_comp", "opening", "opening"),
    col("solid_comp", "solid", "solid"),
    col("wall_spline_piece", "wall", "wall"),
    col("gridshell_node", "shell", "gridshell"),
    col("gridshell_bar", "shell", "gridshell"),
    col("steel_conn_part", "conn", "steel_conn"),
    col("recipe_part", "recipe", "recipe"),
    poly("boundary_link_auto", "host_kind", "host", None),
];

/// Kind words that are not the name of the element's table.
pub(crate) const KIND_ALIASES: &[(&str, &str)] = &[
    ("column", "col"),
    ("footing", "iso_footing"),
    ("pile", "iso_footing"),
    ("view3d", "view_def"),
    ("room_height", "room"),
    ("well_stair", "stair"),
    ("well_ramp", "ramp"),
    ("stair_well", "shaft"),
    ("roof_ext", "roof"),
];

/// The table of a kind word.
pub(crate) fn alias_table(kind: &str) -> &str {
    KIND_ALIASES.iter().find(|a| a.0 == kind).map_or(kind, |a| a.1)
}

/// SQL: the table of the kind word `expr`.
pub(crate) fn kind_table(expr: &str) -> String {
    let whens: String = KIND_ALIASES.iter().map(|(k, t)| format!(" WHEN '{k}' THEN '{t}'")).collect();
    format!("(CASE {expr}{whens} ELSE {expr} END)")
}

/// References of annotations and circuits. They do not move a table in the order of a file read alone: the
/// text hash of older releases walks the tables in that order.
const NOTE_REFS: &[(&str, &str, &str)] = &[
    ("dim", "annot_type", "tag_type"),
    ("dim", "annot_view", "view_def"),
    ("tag_type", "text_style", "anno_text_style"),
    ("dim", "annot_style", "anno_dim_style"),
    ("anno", "dim_style", "anno_dim_style"),
    ("anno", "text_style", "anno_text_style"),
    ("anno", "line_style", "anno_line_style"),
    ("elec_circuit", "panel", "comp"),
    ("elec_circuit", "system", "mep_system"),
    ("elec_circuit_dev", "circuit", "elec_circuit"),
    ("elec_circuit_dev", "comp", "comp"),
    ("elec_cable", "circuit", "elec_circuit"),
    ("elec_cable", "level", "level"),
];

/// The view a row is drawn on: (table, kind column, id column, parent by kind).
type ViewRef = (&'static str, Option<&'static str>, &'static str, &'static [(&'static str, &'static str)]);
const VIEW_REFS: &[ViewRef] = &[
    // 0 is a tag of a section, which has no level
    ("dim", None, "level", &[("", "level")]),
    (
        "anno",
        Some("view_kind"),
        "view_id",
        &[("plan", "level"), ("section", "view_def"), ("legend", "anno_legend"), ("drafting", "anno_drafting")],
    ),
];

/// References to a look only: a row whose look is gone from this side has the built-in one.
pub(crate) const LOOKS: &[(&str, &str)] = &[
    ("dim", "annot_type"),
    ("dim", "annot_style"),
    ("anno", "dim_style"),
    ("anno", "text_style"),
    ("anno", "line_style"),
    ("tag_type", "text_style"),
    ("opening", "etype"),
    ("stair", "etype"),
    ("railing", "etype"),
    ("curtain_wall", "etype"),
    ("ramp", "etype"),
    ("iso_footing", "etype"),
    ("strip_footing", "etype"),
    ("raft", "etype"),
    ("iso_footing", "col"),
    ("strip_footing", "wall"),
    ("mep_port", "system"),
    ("mep_port", "stub"),
    ("mesh", "level"),
];

/// "Kind + id" references in main tables and parts (kind is a table name).
const POLY_REFS: &[(&str, &str, &str)] = &[
    ("host_opening", "host_kind", "host"),
    ("solid_host", "kind", "ref"),
    ("railing_host", "host_kind", "host"),
    ("datum_extent", "kind", "ref"),
    ("scope_on", "kind", "ref"),
    ("scope_fact", "kind", "ref"),
];

pub(crate) fn skipped(n: &str) -> bool {
    n.starts_with("sqlite_")
        || n.starts_with("src_")
        || n.ends_with("_qty")
        || matches!(
            n,
            "op" | "meta"
                | "ai_chat"
                | "ai_audit"
                | "ai_policy"
                | "ai_option"
                | "ai_option_merge"
                | "dim_geo"
                | "measure"
                | "measure_geo"
                | "measure_ref"
                | "join_cache"
                | "mass_cache"
                | "mesh_proto"
                | "mesh_geo"
                | "solid_cut"
                | "host_cut"
                | "comp_lean"
                | "host_cut_reveal"
                | "opening_shape"
                | "solid_base"
                | "shaft_cut"
                | "underlay"
                | "struct_issue"
                | "comp_thumb"
                | "fam_doc"
                | "ext_ref_v7"
                | "geom_join"
                | "clash_item"
                | "issue"
                | "issue_elem"
                | "issue_comment"
                | "issue_doc"
                | "merge_peer"
                | "gid_gen"
                | "merge_map"
                | "view_phase"
                | "view_option"
                | "mesh_material"
                | "material_image"
                // per-project settings: a merge keeps this side's locks as they are
                | "param_lock"
                // who set a value and its check stay with this side's values
                | "value_src"
                | "value_source"
                | "attachment"
                // depth marks and the setting stay with this side's elements
                | "elem_depth"
                | "depth_cfg"
                // gap rules stay with this side's elements, as measurements do
                | "gap_rule"
        )
        || crate::calc_store::is_run_table(n)
}

/// A column's reference to an element: its id is translated into this file's id space.
#[derive(Clone, Debug)]
pub(crate) enum RefCol {
    To { col: String, parent: String },
    Poly { kind: String, col: String },
    /// The view of a row ([`VIEW_REFS`]): the id is translated and a row without its view is not
    /// inserted; no conflict and no deletion follows from it.
    View { kind: Option<&'static str>, col: &'static str, parents: &'static [(&'static str, &'static str)] },
}

pub(crate) struct Table {
    pub name: String,
    /// Columns without `id`.
    pub cols: Vec<String>,
    pub notnull: HashSet<String>,
    pub refs: Vec<RefCol>,
    pub uniq: Vec<Vec<String>>,
}

pub(crate) struct ChildTable {
    pub spec: &'static Child,
    pub cols: Vec<String>,
    pub refs: Vec<RefCol>,
}

impl ChildTable {
    pub fn owner_col(&self) -> &'static str {
        match self.spec.owner {
            Owner::Col(c, _) | Owner::Poly(_, c) => c,
        }
    }

    pub fn owned_by(&self, parent: &str) -> bool {
        match self.spec.owner {
            Owner::Col(_, p) => p == parent,
            Owner::Poly(..) => true,
        }
    }

    /// "Row of this kind" condition for a query with alias `alias`; empty for `Owner::Col`.
    pub fn kind_filter(&self, alias: &str, parent: &str) -> String {
        match self.spec.owner {
            Owner::Col(..) => String::new(),
            Owner::Poly(k, _) => format!(" AND {}='{parent}'", kind_table(&format!("{alias}.{}", q(k)))),
        }
    }

    /// [`canon`] for a column of a part: a `prop` key may name an element too.
    pub fn canon(&self, alias: &str, col: &str) -> String {
        let value = canon(&self.refs, alias, col);
        if self.spec.table != "prop" || col != "key" {
            return value;
        }
        let slab = mapped(&format!("CAST(substr({value},6) AS INTEGER)"), "slab");
        format!(
            "(CASE WHEN {alias}.kind IN ('well_stair','well_ramp') AND substr({value},1,5)='slab:' \
             THEN 'slab:'||{slab} ELSE {value} END)"
        )
    }

    /// SQL: the key a row is merged by; a row of an alias kind carries the kind, so it does not
    /// meet the element's own row of the same key.
    pub fn key_sql(&self, parent: &str, kind: &str, key: &str) -> String {
        match self.spec.owner {
            Owner::Col(..) => format!("CAST({key} AS TEXT)"),
            Owner::Poly(..) => format!(
                "(CASE WHEN {kind}='{parent}' THEN CAST({key} AS TEXT) ELSE {kind}||'/'||CAST({key} AS TEXT) END)"
            ),
        }
    }
}

pub(crate) struct Schema {
    /// Parents before children.
    pub tables: Vec<Table>,
    pub children: Vec<ChildTable>,
}

impl Schema {
    pub fn table(&self, name: &str) -> Option<&Table> {
        self.tables.iter().find(|t| t.name == name)
    }

    pub fn index(&self, name: &str) -> Option<usize> {
        self.tables.iter().position(|t| t.name == name)
    }

    pub fn kids_of<'s>(
        &'s self,
        parent: &'s str,
    ) -> impl Iterator<Item = (usize, &'s ChildTable)> + 's {
        self.children
            .iter()
            .enumerate()
            .filter(move |(_, c)| c.owned_by(parent))
    }
}

pub(crate) fn q(c: &str) -> String {
    format!("\"{c}\"")
}

/// Expression: peer file id to this file's id in table `tbl`.
pub(crate) fn mapped(expr: &str, tbl: &str) -> String {
    format!(
        "COALESCE((SELECT x.mine FROM temp.mg_map x WHERE x.tbl='{tbl}' AND x.their={expr}),{expr})"
    )
}

/// Column value of a peer-file row in this file's id space.
pub(crate) fn canon(refs: &[RefCol], alias: &str, col: &str) -> String {
    let raw = format!("{alias}.{}", q(col));
    for r in refs {
        match r {
            RefCol::To { col: c, parent } if c == col => return mapped(&raw, parent),
            RefCol::Poly { kind, col: c } if c == col => {
                return format!(
                    "COALESCE((SELECT x.mine FROM temp.mg_map x WHERE x.tbl={} AND x.their={raw}),{raw})",
                    kind_table(&format!("{alias}.{}", q(kind)))
                );
            }
            RefCol::View { kind: None, col: c, parents } if *c == col => return mapped(&raw, parents[0].1),
            RefCol::View { kind: Some(k), col: c, parents } if *c == col => {
                let by_kind: String = parents.iter().map(|(v, p)| format!(" WHEN '{v}' THEN {}", mapped(&raw, p))).collect();
                return format!("(CASE {alias}.{}{by_kind} ELSE {raw} END)", q(k));
            }
            _ => {}
        }
    }
    raw
}

fn columns(db: &Connection, table: &str) -> Result<Vec<(String, i64, bool)>, Error> {
    let mut st = db.prepare("SELECT name, pk, \"notnull\" FROM pragma_table_info(?1, 'main')")?;
    let v = st
        .query_map([table], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, i64>(1)?,
                r.get::<_, i64>(2)? != 0,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(v)
}

fn column_names(db: &Connection, schema: &str, table: &str) -> Result<Vec<String>, Error> {
    let mut st = db.prepare("SELECT name FROM pragma_table_info(?1, ?2)")?;
    let v = st
        .query_map([table, schema], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(v)
}

fn uniques(db: &Connection, table: &str) -> Result<Vec<Vec<String>>, Error> {
    let mut st = db.prepare(
        "SELECT name FROM pragma_index_list(?1, 'main') WHERE \"unique\"=1 AND origin<>'pk' AND partial=0",
    )?;
    let names: Vec<String> = st
        .query_map([table], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut out = vec![];
    for n in names {
        let mut c = db.prepare("SELECT name FROM pragma_index_info(?1, 'main') ORDER BY seqno")?;
        let cols: Vec<Option<String>> =
            c.query_map([&n], |r| r.get(0))?.collect::<Result<_, _>>()?;
        // expression indexes have no column names and cannot be matched here
        if let Some(cols) = cols.into_iter().collect::<Option<Vec<_>>>() {
            out.push(cols);
        }
    }
    Ok(out)
}

fn in_schema(db: &Connection, schema: &str, table: &str) -> Result<bool, Error> {
    Ok(db
        .query_row(
            &format!("SELECT 1 FROM {schema}.sqlite_master WHERE type='table' AND name=?1"),
            [table],
            |_| Ok(()),
        )
        .optional()?
        .is_some())
}

/// Names of the tables [`load`] returns for this file alone, by name. One statement: `load`
/// prepares several per table for references and unique keys, which a checksum does not need.
pub(crate) fn content_names(db: &Connection) -> Result<Vec<String>, Error> {
    let mut st = db.prepare(
        "SELECT m.name, EXISTS(SELECT 1 FROM pragma_table_info(m.name, 'main') AS c WHERE c.name='id' AND c.pk=1) \
         FROM main.sqlite_master AS m WHERE m.type='table' ORDER BY m.name",
    )?;
    let all: Vec<(String, bool)> = st
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
        .collect::<Result<_, _>>()?;
    Ok(all
        .into_iter()
        .filter(|(n, has_id)| !skipped(n) && (*has_id || CHILDREN.iter().any(|c| c.table == n.as_str())))
        .map(|(n, _)| n)
        .collect())
}

/// Tables of this file that also exist in all `also` (attached files).
pub(crate) fn load(db: &Connection, also: &[&str]) -> Result<Schema, Error> {
    let names: Vec<String> = db
        .prepare("SELECT name FROM main.sqlite_master WHERE type='table' ORDER BY name")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut declared = crate::integrity::all_refs();
    declared.extend_from_slice(EXTRA_REFS);
    declared.extend_from_slice(NOTE_REFS);
    let merging = !also.is_empty();
    let (mut poly_refs, mut parts) = (POLY_REFS.to_vec(), CHILDREN.iter().collect::<Vec<_>>());
    if merging {
        declared.extend_from_slice(MERGE_REFS);
        poly_refs.extend_from_slice(MERGE_POLY);
        parts.extend(MERGE_CHILDREN);
    }
    let present: HashSet<&str> = names.iter().map(String::as_str).collect();
    let mut tables = vec![];
    let mut children = vec![];
    for n in &names {
        if skipped(n) {
            continue;
        }
        let mut everywhere = true;
        for s in also {
            everywhere &= in_schema(db, s, n)?;
        }
        if !everywhere {
            continue;
        }
        // a colleague's older file may lack columns added in place (material textures)
        let mut info = columns(db, n)?;
        for s in also {
            let theirs = column_names(db, s, n)?;
            info.retain(|c| theirs.contains(&c.0));
        }
        let has = |c: &str| info.iter().any(|x| x.0 == c);
        let mut refs: Vec<RefCol> = declared
            .iter()
            .filter(|(child, c, parent)| *child == n.as_str() && has(c) && present.contains(parent))
            .map(|(_, c, parent)| RefCol::To {
                col: (*c).to_string(),
                parent: (*parent).to_string(),
            })
            .collect();
        refs.extend(
            poly_refs
                .iter()
                .filter(|(child, k, c)| *child == n.as_str() && has(k) && has(c))
                .map(|(_, k, c)| RefCol::Poly {
                    kind: (*k).to_string(),
                    col: (*c).to_string(),
                }),
        );
        refs.extend(
            VIEW_REFS
                .iter()
                .filter(|(child, k, c, _)| *child == n.as_str() && has(c) && k.is_none_or(&has))
                .map(|(_, kind, col, parents)| RefCol::View { kind: *kind, col: *col, parents: *parents }),
        );
        if let Some(spec) = parts.iter().copied().find(|c| c.table == n.as_str()) {
            let known = |c: &str| {
                refs.iter().any(|r| match r {
                    RefCol::To { col, .. } | RefCol::Poly { col, .. } => col == c,
                    RefCol::View { col, .. } => *col == c,
                })
            };
            let extra = match spec.owner {
                Owner::Col(c, parent) if !known(c) => Some(RefCol::To {
                    col: c.to_string(),
                    parent: parent.to_string(),
                }),
                Owner::Poly(k, c) if !known(c) => Some(RefCol::Poly {
                    kind: k.to_string(),
                    col: c.to_string(),
                }),
                _ => None,
            };
            refs.extend(extra);
            children.push(ChildTable {
                spec,
                cols: info.iter().map(|x| x.0.clone()).collect(),
                refs,
            });
        } else if info.iter().any(|x| x.0 == "id" && x.1 == 1) {
            tables.push(Table {
                name: n.clone(),
                cols: info
                    .iter()
                    .filter(|x| x.0 != "id")
                    .map(|x| x.0.clone())
                    .collect(),
                notnull: info.iter().filter(|x| x.2).map(|x| x.0.clone()).collect(),
                refs,
                uniq: uniques(db, n)?,
            });
        }
    }
    Ok(Schema {
        tables: parents_first(tables, !also.is_empty()),
        children,
    })
}

/// "Parents before children" order; a reference cycle is appended as is. `notes`: [`NOTE_REFS`]
/// and [`VIEW_REFS`] count too.
fn parents_first(mut rest: Vec<Table>, notes: bool) -> Vec<Table> {
    let note = |t: &str, c: &str| NOTE_REFS.iter().any(|r| r.0 == t && r.1 == c);
    let mut out: Vec<Table> = Vec::with_capacity(rest.len());
    while !rest.is_empty() {
        let names: HashSet<String> = rest.iter().map(|t| t.name.clone()).collect();
        let ready = rest.iter().position(|t| {
            !t.refs.iter().any(|r| match r {
                RefCol::To { col, parent } => {
                    *parent != t.name && names.contains(parent) && (notes || !note(&t.name, col))
                }
                RefCol::Poly { .. } => false,
                RefCol::View { parents, .. } => notes && parents.iter().any(|p| names.contains(p.1)),
            })
        });
        out.push(rest.remove(ready.unwrap_or(0)));
    }
    out
}
