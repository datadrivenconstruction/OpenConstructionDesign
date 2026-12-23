// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What an IDS check result turns into: a report file (HTML, XLSX, PDF), issues with a BCF file,
//! and the colours of the 3D view. The Checks tab calls these; so can a tool.

use std::collections::HashSet;
use std::path::Path;
use std::sync::Arc;

use super::sets::{ref_cat, Key};
use super::view_tools::{Bucket, Legend, LegendRow};
use ddc_io::ids::issues;
use ddc_io::ids::report::{self, Labels};
use ddc_io::ids::Report;
use ddc_model::{ElKey, Model, Topic, TopicElem};
use ddc_ui::Catalog;

/// Failing elements, red; applicable elements that pass, green.
const FAIL_RGB: u32 = 0xd64545; // design-lint: data
const PASS_RGB: u32 = 0x2e9e5b; // design-lint: data

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fmt {
    Html,
    Xlsx,
    Pdf,
}

impl Fmt {
    pub fn ext(self) -> &'static str {
        match self {
            Fmt::Html => "html",
            Fmt::Xlsx => "xlsx",
            Fmt::Pdf => "pdf",
        }
    }

    pub fn parse(w: &str) -> Option<Fmt> {
        [Fmt::Html, Fmt::Xlsx, Fmt::Pdf]
            .into_iter()
            .find(|f| f.ext() == w.trim().to_ascii_lowercase())
    }
}

/// The words of a report in the person's language; the facets stay in IFC words.
pub fn labels(cat: &Catalog) -> Labels {
    labels_with(&|k, a| cat.tf(k, a))
}

/// The same words in the language in force, for code that has no catalog at hand (the worker):
/// English fills what a locale lacks.
pub fn labels_now() -> Labels {
    labels_with(&|k, a| crate::tr(k, a))
}

fn labels_with(tf: &dyn Fn(&str, &[(&str, &str)]) -> String) -> Labels {
    let t = |k: &str| tf(k, &[]);
    Labels {
        report: t("ids.rep.title"),
        source: t("ids.rep.source"),
        elements_checked: t("ids.rep.elements"),
        specs_pass: tf("ids.rep.specs_pass", &[("ok", "{ok}"), ("n", "{n}")]),
        pass: t("ids.pass"),
        fail: t("ids.fail"),
        cardinality: t("ids.rep.cardinality"),
        required: t("ids.rep.required"),
        optional: t("ids.rep.optional"),
        prohibited: t("ids.rep.prohibited"),
        applies: tf("ids.applies", &[("what", "{what}")]),
        applicable: t("ids.rep.applicable"),
        passed: t("ids.rep.passed"),
        failing: t("ids.rep.failing"),
        instructions: t("ids.rep.instructions"),
        not_checked: tf("ids.unknown", &[("what", "{what}")]),
        none_required: t("ids.none_required"),
        prohibited_found: t("ids.prohibited_found"),
        element: t("ids.rep.element"),
        table: t("ids.rep.table"),
        id: t("ids.rep.id"),
        reasons: t("ids.rep.reasons"),
        reason: t("ids.rep.reason"),
        facet: t("ids.rep.facet"),
        found: t("ids.rep.found"),
        found_none: t("ids.found_none"),
        more: tf("ids.rep.more", &[("n", "{n}")]),
        unnamed: t("ids.unnamed"),
        basis: t("ids.basis"),
        specification: t("ids.rep.specification"),
        status: t("ids.rep.status"),
        applies_col: t("ids.rep.applies_col"),
        description: t("ids.rep.description"),
        unknown_col: t("ids.rep.unknown_col"),
        summary: t("ids.rep.summary"),
        specifications: t("ids.rep.specifications"),
        failures: t("ids.rep.failures"),
        why_missing: tf("ids.why.missing", &[("facet", "{facet}")]),
        why_wrong: tf(
            "ids.why.wrong",
            &[("facet", "{facet}"), ("found", "{found}")],
        ),
        why_prohibited: tf(
            "ids.why.prohibited",
            &[("facet", "{facet}"), ("found", "{found}")],
        ),
    }
}

pub fn render(rep: &Report, source: &str, f: Fmt, l: &Labels) -> Result<Vec<u8>, String> {
    match f {
        Fmt::Html => Ok(report::html_with(rep, source, l).into_bytes()),
        Fmt::Xlsx => report::xlsx_with(rep, l),
        Fmt::Pdf => report::pdf_with(rep, source, l),
    }
}

/// Writes the report to `path`.
pub fn write_report(
    rep: &Report,
    source: &str,
    f: Fmt,
    l: &Labels,
    path: &Path,
) -> Result<(), String> {
    let bytes = render(rep, source, f, l)?;
    ddc_io::fsutil::replace_durably_bytes(path, &bytes)
}

/// What [`make_issues`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Made {
    /// Every issue of the check, new or already there.
    pub ids: Vec<i64>,
    pub created: usize,
    pub existing: usize,
}

/// The issues of a check not made yet, with a camera framing their elements, and the ids of
/// those an earlier run made from the same specification.
pub fn drafts(
    m: &Model,
    rep: &Report,
    source: &str,
    l: &Labels,
) -> Result<(Vec<Topic>, Vec<i64>), String> {
    let view = |keys: &[ElKey]| {
        let els: Vec<TopicElem> = keys.iter().map(|k| TopicElem::local(&k.0, k.1)).collect();
        m.topic_frame_view(&els).ok().flatten()
    };
    let (mut fresh, mut old) = (vec![], vec![]);
    for mut t in issues::topics_with(rep, source, l, &view) {
        if let Some(id) = m
            .topic_by_source(&t.source, &t.source_key)
            .map_err(|e| e.to_string())?
        {
            old.push(id);
            continue;
        }
        if t.viewpoint.as_ref().is_some_and(|v| !v.is_valid()) {
            t.viewpoint = None;
        }
        fresh.push(t);
    }
    Ok((fresh, old))
}

/// One issue per failing specification, each with its elements and a camera framing them; every
/// issue is one undo step. An issue made earlier from the same specification is kept as it is,
/// not made twice.
pub fn make_issues(
    ed: &mut crate::editor::Editor,
    rep: &Report,
    source: &str,
    l: &Labels,
    author: &str,
) -> Result<Made, String> {
    let (fresh, old) = drafts(&ed.model, rep, source, l)?;
    let mut made = Made {
        existing: old.len(),
        ids: old,
        created: 0,
    };
    for mut t in fresh {
        t.author = author.to_string();
        let id = crate::remarks::apply(ed, crate::remarks::Cmd::Add(Box::new(t)))?;
        made.ids.push(id);
        made.created += 1;
    }
    Ok(made)
}

/// The issues `ids` as a BCF 2.1 file; viewpoints carry the element selection.
pub fn write_bcf(m: &Model, ids: &[i64], path: &Path) -> Result<usize, String> {
    if ids.is_empty() {
        return Err("no issue to export".to_string());
    }
    ddc_io::bcf::export_file(m, Some(ids), ddc_io::bcf::BcfVersion::V21, path)
        .map_err(|e| e.to_string())
}

fn key_of(k: &ElKey) -> Option<Key> {
    ref_cat(&k.0).map(|cat| Key { cat, id: k.1 })
}

/// Colours for the 3D and plan views: failing elements red, applicable ones that pass green.
/// `None` when no element has a place in the views.
pub fn colour_legend(rep: &Report, l: &Labels) -> Option<Legend> {
    let bad: HashSet<ElKey> = rep.failing().into_iter().collect();
    let mut fails: Vec<Key> = bad.iter().filter_map(key_of).collect();
    let mut seen: HashSet<ElKey> = HashSet::new();
    let mut passes: Vec<Key> = vec![];
    for k in rep.specs.iter().flat_map(|s| s.applicable.iter()) {
        if !bad.contains(k) && seen.insert(k.clone()) {
            passes.extend(key_of(k));
        }
    }
    fails.sort();
    passes.sort();
    let mut rows = vec![];
    for (value, rgb, keys) in [(&l.fail, FAIL_RGB, fails), (&l.pass, PASS_RGB, passes)] {
        if !keys.is_empty() {
            rows.push(LegendRow {
                value: value.clone(),
                bucket: Bucket::Value,
                rgb,
                keys: Arc::new(keys),
            });
        }
    }
    (!rows.is_empty()).then(|| Legend {
        by: "IDS".to_string(),
        rows,
        folded: 0,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use ddc_io::ids::{Card, Fail, Reason, SpecResult};

    fn rep() -> Report {
        let wall = |i: i64| ("wall".to_string(), i);
        Report {
            title: String::new(),
            elements: 3,
            specs: vec![SpecResult {
                name: "S".into(),
                description: String::new(),
                instructions: String::new(),
                card: Card::Required,
                applies_to: "IfcWall".into(),
                applicable: vec![wall(1), wall(2), wall(3)],
                fails: vec![Fail {
                    key: wall(2),
                    label: "W2".into(),
                    reasons: vec![Reason {
                        code: "missing",
                        facet: "P.X".into(),
                        found: vec![],
                    }],
                }],
                unknown: vec![],
            }],
        }
    }

    #[test]
    fn colours_split_failing_from_passing() {
        let lg =
            colour_legend(&rep(), &Labels::default()).expect("walls have a place in the views");
        assert_eq!(lg.rows.len(), 2);
        assert_eq!(lg.rows[0].rgb, FAIL_RGB);
        assert_eq!(lg.rows[0].keys.len(), 1);
        assert_eq!(lg.rows[0].keys[0].id, 2);
        assert_eq!(lg.rows[1].rgb, PASS_RGB);
        assert_eq!(lg.rows[1].keys.len(), 2);
    }

    #[test]
    fn formats_parse_by_extension() {
        assert_eq!(Fmt::parse("XLSX"), Some(Fmt::Xlsx));
        assert_eq!(Fmt::parse("doc"), None);
    }

    #[test]
    fn every_format_renders() {
        let l = Labels::default();
        for f in [Fmt::Html, Fmt::Xlsx, Fmt::Pdf] {
            assert!(!render(&rep(), "a.ids", f, &l).unwrap().is_empty());
        }
    }
}
