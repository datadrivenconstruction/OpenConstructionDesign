// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What of the model is ready for the ERP. Same gate and same rows as the revision package, on a
//! copy of the model: nothing is written into the open project and nothing is sent.

use std::collections::{BTreeSet, HashMap};

use ddc_io::elements_parquet::{ElementRow, LAYERS_PROP};
use ddc_model::checks::Finding;
use ddc_model::{ElKey, Model, CLASSIFICATION_PREFIX};

use crate::editor::Editor;
use crate::link::{parts, qa};

/// A fact the package goes without. Only what the model can hold for this kind of element.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Lack {
    Quantity,
    Material,
    /// Only when the project uses a classification at all.
    Code,
}

impl Lack {
    pub fn key(self) -> &'static str {
        match self {
            Lack::Quantity => "erp_panel.lack.quantity",
            Lack::Material => "erp_panel.lack.material",
            Lack::Code => "erp_panel.lack.code",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LackRow {
    pub el: ElKey,
    pub name: String,
    pub lacks: Vec<Lack>,
}

#[derive(Clone, Debug)]
pub struct Report {
    /// Elements the package would hold.
    pub total: usize,
    /// Elements without a missing fact and without a stopping error.
    pub ready: usize,
    /// Findings that stop the package (`link::qa`).
    pub stops: Vec<Finding>,
    pub lacks: Vec<LackRow>,
    /// Every row of the package, by element: for the mark in Properties.
    pub known: HashMap<ElKey, String>,
}

/// Classes whose rows read a material from the model; a missing one elsewhere says nothing.
const WITH_MATERIAL: [&str; 10] = [
    "IfcWall", "IfcSlab", "IfcRoof", "IfcCovering", "IfcColumn", "IfcBeam", "IfcMember", "IfcFooting", "IfcStair", "IfcRailing",
];

fn has_prop(r: &ElementRow, name: impl Fn(&str) -> bool) -> bool {
    r.props
        .as_deref()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(t).ok())
        .and_then(|v| v.as_object().map(|o| o.keys().any(|k| name(k))))
        .unwrap_or(false)
}

/// The facts missing in one row. `coded`: the project uses a classification.
pub fn lacks_of(r: &ElementRow, table: &str, coded: bool) -> Vec<Lack> {
    if r.ifc_class == "IfcSpace" {
        return vec![];
    }
    let mut out = vec![];
    let measured = [r.length_m, r.area_m2, r.area_gross_m2, r.volume_m3, r.volume_gross_m3].iter().any(Option::is_some);
    // components are counted by the piece
    if !measured && table != "comp" {
        out.push(Lack::Quantity);
    }
    if WITH_MATERIAL.contains(&r.ifc_class.as_str())
        && r.material.as_deref().is_none_or(|m| m.trim().is_empty())
        && !has_prop(r, |k| k == LAYERS_PROP)
    {
        out.push(Lack::Material);
    }
    if coded && !has_prop(r, |k| k.starts_with(CLASSIFICATION_PREFIX)) {
        out.push(Lack::Code);
    }
    out
}

/// Checks a copy of the model given as bytes (`Model::to_bytes`).
pub fn check(bytes: &[u8]) -> Result<Report, String> {
    check_rows(bytes).map(|(r, _)| r)
}

/// [`check`] with the package rows it was made from.
pub fn check_rows(bytes: &[u8]) -> Result<(Report, Vec<ElementRow>), String> {
    let m = Model::from_bytes(bytes).map_err(|e| e.to_string())?;
    parts::finite_only(&m).map_err(|e| e.msg)?;
    // the gate runs before the package writes anything: same order as `publish`
    let (stops, _) = qa::findings(&m, false)?;
    let coded = m.params().map_err(|e| e.to_string())?.iter().any(|p| p.spec.name.starts_with(CLASSIFICATION_PREFIX));
    let mut ed = Editor::new_in_memory().map_err(|e| e.to_string())?;
    ed.replace_model(m).map_err(|e| e.to_string())?;
    let (_, rows) = parts::parts(&mut ed, &mut vec![], &mut vec![], &mut |_| {}).map_err(|e| e.msg)?;
    let keys = ed.model.element_keys().map_err(|e| e.to_string())?;
    let of: HashMap<&str, &ElKey> = keys.iter().map(|(el, k)| (k.as_str(), el)).collect();

    let stopped: BTreeSet<ElKey> = stops.iter().flat_map(|f| f.elements.iter().cloned()).collect();
    let (mut lacks, mut known, mut ready) = (vec![], HashMap::new(), 0usize);
    for r in &rows {
        let el = of.get(r.key.as_str()).copied();
        let l = lacks_of(r, el.map_or("", |e| e.0.as_str()), coded);
        if l.is_empty() && !el.is_some_and(|e| stopped.contains(e)) {
            ready += 1;
        }
        let Some(el) = el else { continue };
        known.insert(el.clone(), r.key.clone());
        if !l.is_empty() {
            lacks.push(LackRow { el: el.clone(), name: r.name.clone(), lacks: l });
        }
    }
    let report = Report { total: rows.len(), ready, stops, lacks, known };
    Ok((report, rows))
}

impl Report {
    /// What a person sees for one element: `None` when the package has no row for it.
    pub fn mark(&self, el: &ElKey) -> Option<Mark> {
        if self.stops.iter().any(|f| f.elements.contains(el)) {
            return Some(Mark::Stops);
        }
        if let Some(l) = self.lacks.iter().find(|l| l.el == *el) {
            return Some(Mark::Without(l.lacks.clone()));
        }
        self.known.contains_key(el).then_some(Mark::Ready)
    }

    /// Elements that are not ready, each once, in list order.
    pub fn not_ready(&self) -> Vec<ElKey> {
        let mut seen = BTreeSet::new();
        self.stops
            .iter()
            .flat_map(|f| f.elements.iter())
            .chain(self.lacks.iter().map(|l| &l.el))
            .filter(|e| seen.insert((*e).clone()))
            .cloned()
            .collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Mark {
    Ready,
    Without(Vec<Lack>),
    Stops,
}
