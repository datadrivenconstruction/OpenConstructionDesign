// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Quantities, hours and cost of the recipes of a family for one type (library card) or one
//! placed instance (schedule). Recipes carry no prices: an optional price layer, the file
//! `prices.csv` in the user's component folder (`id;price;currency`, one row per work or
//! resource id), supplies them. Without a price the cost stays unknown, never zero.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;

use ddc_geom::component::recipe::{ResKind, Status};
use ddc_geom::component::{expr, Family, Value};

/// Price per unit by work or resource id, one currency.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Prices {
    pub currency: String,
    map: HashMap<String, f64>,
}

impl Prices {
    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }
    pub fn get(&self, id: &str) -> Option<f64> {
        self.map.get(id).copied()
    }
    pub fn with(mut self, id: &str, price: f64) -> Self {
        self.map.insert(id.to_string(), price);
        self
    }

    /// `id;price;currency` rows. A row whose price is no number (a header), whose price is
    /// negative or whose currency differs from the first row's is skipped; the count of
    /// skipped non-empty rows is returned so the caller can say so.
    pub fn parse(text: &str) -> (Prices, usize) {
        let mut p = Prices::default();
        let mut skipped = 0;
        for (n, raw) in text.lines().enumerate() {
            let line = raw.trim().trim_start_matches('\u{feff}');
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let c: Vec<&str> = line.split(';').map(str::trim).collect();
            let price = c.get(1).and_then(|s| ddc_model::parse_stored(s)).filter(|v| v.is_finite() && *v >= 0.0);
            let cur = c.get(2).copied().unwrap_or("");
            match price {
                Some(v) if !c[0].is_empty() && (p.currency.is_empty() || p.currency == cur) => {
                    if p.currency.is_empty() {
                        p.currency = cur.to_string();
                    }
                    p.map.insert(c[0].to_string(), v);
                }
                None if n == 0 => {}
                _ => skipped += 1,
            }
        }
        (p, skipped)
    }
}

type Cache = Mutex<Option<(std::path::PathBuf, Option<SystemTime>, Arc<Prices>)>>;
static CACHE: Cache = Mutex::new(None);

/// The price layer of the user's folder; empty when there is none. Re-read when the file changes.
pub fn load_prices() -> Arc<Prices> {
    let Some(path) = crate::complib::user_dir().map(|d| d.join("prices.csv")) else {
        return Arc::default();
    };
    let stamp = std::fs::metadata(&path).and_then(|m| m.modified()).ok();
    let mut g = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((p, s, v)) = g.as_ref() {
        if *p == path && *s == stamp {
            return v.clone();
        }
    }
    let v = Arc::new(std::fs::read_to_string(&path).map(|t| Prices::parse(&t).0).unwrap_or_default());
    *g = Some((path, stamp, v.clone()));
    v
}

/// One work of a recipe, its quantity for the instance.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: String,
    pub unit: String,
    pub qty: f64,
    /// Cost of this item when its id has a price.
    pub cost: Option<f64>,
}

/// One recipe evaluated for a type or an instance.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub variant: String,
    pub checked: bool,
    pub unit: String,
    /// None: the `qty_base` formula does not evaluate here.
    pub qty: Option<f64>,
    pub works: Vec<Item>,
    pub labour_h: f64,
    pub machine_h: f64,
    /// Sum of the priced works, else of the priced resources; None when nothing has a price.
    pub cost: Option<f64>,
}

/// Every recipe of `f` for type values `tv` and instance values `iv`.
pub fn lines(f: &Family, tv: &[(String, Value)], iv: &[(String, Value)], prices: &Prices) -> Vec<Line> {
    if f.recipes.is_empty() {
        return vec![];
    }
    let res = f.resolve(tv, iv).ok();
    f.recipes
        .iter()
        .map(|r| {
            let qty = res.as_ref().and_then(|res| {
                let v = expr::parse(&r.qty_base).ok()?.eval(&|n| res.nums.get(n).copied()).ok()?.v;
                v.is_finite().then_some(v)
            });
            let q = qty.unwrap_or(0.0);
            let works: Vec<Item> = r
                .works
                .iter()
                .map(|w| {
                    let n = w.qty * q;
                    Item { id: w.id.clone(), unit: w.unit.clone(), qty: n, cost: prices.get(&w.id).map(|p| p * n) }
                })
                .collect();
            // a resource's quantity is per unit of its work: scale by all the works of the recipe
            let per = if r.works.is_empty() { q } else { q * r.works.iter().map(|w| w.qty).sum::<f64>() };
            let hours = |k: ResKind| {
                r.resources.iter().filter(|x| x.kind == k && x.unit == "h").map(|x| x.qty_per_unit * per).sum::<f64>()
            };
            let by_works: Vec<f64> = works.iter().filter_map(|w| w.cost).collect();
            let by_res: Vec<f64> =
                r.resources.iter().filter_map(|x| prices.get(&x.id).map(|p| p * x.qty_per_unit * per)).collect();
            let cost = match (by_works.is_empty(), by_res.is_empty()) {
                (false, _) => Some(by_works.iter().sum()),
                (true, false) => Some(by_res.iter().sum()),
                _ => None,
            }
            .filter(|_| qty.is_some());
            Line {
                variant: r.variant.clone(),
                checked: r.status == Status::Checked,
                unit: r.qty_unit.clone(),
                qty,
                works,
                labour_h: hours(ResKind::Labour),
                machine_h: hours(ResKind::Machine),
                cost,
            }
        })
        .collect()
}

/// The first recipe: the variant a schedule row and a quick look stand for.
pub fn first(f: &Family, tv: &[(String, Value)], iv: &[(String, Value)], prices: &Prices) -> Option<Line> {
    lines(f, tv, iv, prices).into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DEF: &str = "ddcf 3
family Panel
version 1.0.0
uid 00c0ffee
license CC-BY-4.0
author \"A\"
provenance \"own work\"
param Width length type 1m
param Height length type 2m
extrude Body rect(0, 0, Width, 0.1m) z(0, Height)
type \"Big\" Width=2m, Height=3m
recipe \"Standard\" checked m2 Width * Height
work \"Standard\" src:W1 m2 1
resource \"Standard\" src:labour labour h 0.5
resource \"Standard\" src:M1 machine h 0.25
recipe \"Bad\" draft pcs 1
work \"Bad\" src:W2 pcs 2
";

    fn fam() -> Family {
        Family::parse(DEF).unwrap()
    }

    fn big(f: &Family) -> Vec<(String, Value)> {
        f.types.iter().find(|t| t.name == "Big").unwrap().values.clone()
    }

    #[test]
    fn quantity_hours_follow_the_type() {
        let f = fam();
        let l = lines(&f, &[], &[], &Prices::default());
        assert_eq!(l.len(), 2);
        assert!((l[0].qty.unwrap() - 2.0).abs() < 1e-9, "{:?}", l[0]);
        assert!((l[0].labour_h - 1.0).abs() < 1e-9 && (l[0].machine_h - 0.5).abs() < 1e-9);
        let b = lines(&f, &big(&f), &[], &Prices::default());
        assert!((b[0].qty.unwrap() - 6.0).abs() < 1e-9 && (b[0].labour_h - 3.0).abs() < 1e-9);
        assert!(b[0].checked && !b[1].checked);
        assert_eq!((b[1].qty, b[1].works[0].qty), (Some(1.0), 2.0));
    }

    #[test]
    fn no_price_means_unknown_cost_not_zero() {
        let f = fam();
        let l = lines(&f, &[], &[], &Prices::default());
        assert!(l.iter().all(|x| x.cost.is_none() && x.works.iter().all(|w| w.cost.is_none())));
    }

    #[test]
    fn priced_work_gives_the_cost_and_resources_only_when_no_work_is_priced() {
        let f = fam();
        let p = Prices::default().with("src:W1", 10.0);
        let b = lines(&f, &big(&f), &[], &p);
        assert_eq!(b[0].cost, Some(60.0));
        assert_eq!(b[1].cost, None);
        // a priced resource counts when no work of the recipe has a price
        let r = Prices::default().with("src:labour", 40.0);
        let b = lines(&f, &big(&f), &[], &r);
        assert_eq!(b[0].cost, Some(40.0 * 0.5 * 6.0));
    }

    #[test]
    fn a_formula_that_does_not_evaluate_gives_no_quantity_and_no_cost() {
        let mut f = fam();
        f.recipes[0].qty_base = "Nope * 2".into();
        let l = lines(&f, &[], &[], &Prices::default().with("src:W1", 1.0));
        assert_eq!((l[0].qty, l[0].cost), (None, None));
    }

    #[test]
    fn a_family_without_recipes_has_no_lines() {
        let f = Family::parse("ddcf 2\nfamily A\nversion 1.0.0\nuid 00c0ffee\nparam W length type 1m\n").unwrap();
        assert!(lines(&f, &[], &[], &Prices::default()).is_empty());
        assert!(first(&f, &[], &[], &Prices::default()).is_none());
    }

    #[test]
    fn price_file_parses_header_comma_decimal_and_mixed_currency() {
        let (p, skipped) = Prices::parse("\u{feff}id;price;currency\n# c\nsrc:W1;12,5;EUR\nsrc:W2;3;EUR\nsrc:W3;4;USD\nsrc:W4;-1;EUR\n;5;EUR\n");
        assert_eq!(p.currency, "EUR");
        assert_eq!((p.get("src:W1"), p.get("src:W2"), p.get("src:W3")), (Some(12.5), Some(3.0), None));
        assert_eq!(skipped, 3);
        assert!(Prices::parse("").0.is_empty());
    }
}
