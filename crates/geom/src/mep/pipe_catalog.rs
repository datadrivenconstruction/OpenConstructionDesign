// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Reference pipe catalogue by series (PE100, PP-R, PVC-U, copper EN 1057 and ASTM B88, steel
//! Sch 40), read from `data/pipes/pipes.tsv`. Reference only: every row carries the page it was
//! read from and the words "check with your supplier"; where sources disagree, all values are kept.

/// Mark shown with every catalogue value.
pub const VERIFY: &str = "check with your supplier";

const TSV: &str = include_str!("../../data/pipes/pipes.tsv");

/// One catalogue row; sizes in mm.
#[derive(Clone, Debug, PartialEq)]
pub struct CatalogPipe {
    pub series: &'static str,
    pub nominal: &'static str,
    pub od_mm: f64,
    pub wall_mm: f64,
    /// Another source or an inferred mapping gives a different value for this size.
    pub conflict: bool,
    pub source: &'static str,
    pub note: &'static str,
}

impl CatalogPipe {
    pub fn id_mm(&self) -> f64 {
        self.od_mm - 2.0 * self.wall_mm
    }

    /// «PE100 SDR11 (ISO 4437 gas table) 110 x 10 mm, check with your supplier; source: <url>».
    pub fn label(&self) -> String {
        format!(
            "{} {} x {} mm, {}; source: {}",
            self.series, self.od_mm, self.wall_mm, VERIFY, self.source
        )
    }
}

/// All rows in file order.
pub fn rows() -> Vec<CatalogPipe> {
    TSV.lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .skip(1)
        .map(|l| {
            let f: Vec<&'static str> = l.split('\t').collect();
            let num = |i: usize| -> f64 {
                f[i].parse()
                    .unwrap_or_else(|_| panic!("pipes.tsv: bad number {:?} in {l:?}", f[i]))
            };
            CatalogPipe {
                series: f[0],
                nominal: f[1],
                od_mm: num(2),
                wall_mm: num(3),
                conflict: f[4] == "1",
                source: f[5],
                note: f.get(6).copied().unwrap_or(""),
            }
        })
        .collect()
}

/// Series names in file order, each once.
pub fn series() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for r in rows() {
        if !out.contains(&r.series) {
            out.push(r.series);
        }
    }
    out
}

/// Every row whose series starts with `prefix` and whose outer diameter is `od_mm` (to 0.05 mm),
/// from all sources: a size the sources disagree on returns each value.
pub fn by_od(prefix: &str, od_mm: f64) -> Vec<CatalogPipe> {
    rows()
        .into_iter()
        .filter(|r| r.series.starts_with(prefix) && (r.od_mm - od_mm).abs() < 0.05)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mep::PipeMaterial;

    #[test]
    fn every_row_has_a_source_and_a_sane_wall() {
        let rows = rows();
        assert_eq!(rows.len(), 214);
        for r in &rows {
            assert!(r.source.starts_with("https://"), "{r:?}");
            assert!(r.wall_mm > 0.0 && r.id_mm() > 0.0, "{r:?}");
            let l = r.label();
            assert!(l.contains(VERIFY) && l.contains(r.source), "{l}");
        }
    }

    #[test]
    fn covers_the_listed_materials() {
        let s = series();
        for p in [
            "PE100 SDR11",
            "PE100 SDR17",
            "PP-R",
            "PVC-U",
            "Cu EN 1057",
            "Cu ASTM B88",
            "Steel",
        ] {
            assert!(s.iter().any(|x| x.starts_with(p)), "no series {p} in {s:?}");
        }
    }

    #[test]
    fn disagreeing_sources_keep_both_values() {
        let pe = by_od("PE100 SDR11", 90.0);
        let walls: Vec<f64> = pe.iter().map(|r| r.wall_mm).collect();
        assert!(walls.contains(&8.2) && walls.contains(&8.6), "{pe:?}");
        assert!(pe.iter().all(|r| r.conflict), "{pe:?}");
        let pvc: Vec<f64> = by_od("PVC-U PN10", 75.0)
            .iter()
            .map(|r| r.wall_mm)
            .collect();
        assert!(pvc.contains(&3.6) && pvc.contains(&2.9), "{pvc:?}");
    }

    #[test]
    fn built_in_steel_sizes_agree_with_the_catalogue() {
        let sch40 = by_series("Steel ASME B36.10 Sch 40");
        for s in PipeMaterial::Steel.sizes() {
            let (od, wall) = (s.od * 1000.0, s.wall * 1000.0);
            assert!(
                sch40
                    .iter()
                    .any(|r| (r.od_mm - od).abs() < 0.1 && (r.wall_mm - wall).abs() < 0.01),
                "DN{} {od} x {wall} not in the catalogue",
                s.dn
            );
        }
    }

    fn by_series(name: &str) -> Vec<CatalogPipe> {
        rows().into_iter().filter(|r| r.series == name).collect()
    }
}
