// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Component types: one type object per component type, of the subtype that matches the
//! occurrence class (IfcFurnitureType for IfcFurniture, ...), with its representation map, the
//! `DDC_ComponentType` property set of resolved type values and IfcRelDefinesByType to every
//! placed instance. Every classification code of the type (`ddc_geom::component::classify::type_codes`)
//! gives an IfcClassificationReference on the type; one IfcClassification per system.

use std::collections::BTreeMap;

use ddc_geom::component::classify;
use ddc_model::{Model, ParamKind, ParamValue};

use super::super::step::{list, r, real, text};
use super::{s, Ctx, NONE};

#[cfg(test)]
mod lib2_tests;

/// Instances and the representation map of one component type, gathered over all storeys.
#[derive(Debug, Default)]
pub(super) struct Members {
    pub members: Vec<u32>,
    pub map: Option<u32>,
}

/// IFC4 type class of an occurrence class (as the family names it) and whether it has the
/// AssemblyPlace attribute before PredefinedType. `None`: the class has no type object of its own
/// and the type goes as IfcBuildingElementProxyType.
pub fn type_class(occurrence: &str) -> Option<(&'static str, bool)> {
    Some(match occurrence.to_ascii_uppercase().as_str() {
        "IFCFURNITURE" => ("IFCFURNITURETYPE", true),
        "IFCSYSTEMFURNITUREELEMENT" => ("IFCSYSTEMFURNITUREELEMENTTYPE", false),
        "IFCBUILDINGELEMENTPROXY" => ("IFCBUILDINGELEMENTPROXYTYPE", false),
        "IFCSANITARYTERMINAL" => ("IFCSANITARYTERMINALTYPE", false),
        "IFCLIGHTFIXTURE" => ("IFCLIGHTFIXTURETYPE", false),
        "IFCAIRTERMINAL" => ("IFCAIRTERMINALTYPE", false),
        "IFCAIRTERMINALBOX" => ("IFCAIRTERMINALBOXTYPE", false),
        "IFCCOVERING" => ("IFCCOVERINGTYPE", false),
        "IFCMEMBER" => ("IFCMEMBERTYPE", false),
        "IFCRAILING" => ("IFCRAILINGTYPE", false),
        "IFCSHADINGDEVICE" => ("IFCSHADINGDEVICETYPE", false),
        "IFCSLAB" => ("IFCSLABTYPE", false),
        "IFCGEOGRAPHICELEMENT" => ("IFCGEOGRAPHICELEMENTTYPE", false),
        "IFCOUTLET" => ("IFCOUTLETTYPE", false),
        "IFCELECTRICDISTRIBUTIONBOARD" => ("IFCELECTRICDISTRIBUTIONBOARDTYPE", false),
        "IFCSPACEHEATER" => ("IFCSPACEHEATERTYPE", false),
        "IFCSWITCHINGDEVICE" => ("IFCSWITCHINGDEVICETYPE", false),
        "IFCUNITARYEQUIPMENT" => ("IFCUNITARYEQUIPMENTTYPE", false),
        "IFCFIRESUPPRESSIONTERMINAL" => ("IFCFIRESUPPRESSIONTERMINALTYPE", false),
        "IFCWASTETERMINAL" => ("IFCWASTETERMINALTYPE", false),
        "IFCLAMP" => ("IFCLAMPTYPE", false),
        "IFCELECTRICAPPLIANCE" => ("IFCELECTRICAPPLIANCETYPE", false),
        "IFCMEDICALDEVICE" => ("IFCMEDICALDEVICETYPE", false),
        "IFCTRANSPORTELEMENT" => ("IFCTRANSPORTELEMENTTYPE", false),
        "IFCPUMP" => ("IFCPUMPTYPE", false),
        "IFCVALVE" => ("IFCVALVETYPE", false),
        "IFCTANK" => ("IFCTANKTYPE", false),
        "IFCHEATEXCHANGER" => ("IFCHEATEXCHANGERTYPE", false),
        "IFCCOLUMN" => ("IFCCOLUMNTYPE", false),
        "IFCBEAM" => ("IFCBEAMTYPE", false),
        "IFCSTAIR" => ("IFCSTAIRTYPE", false),
        "IFCPIPEFITTING" => ("IFCPIPEFITTINGTYPE", false),
        "IFCDUCTFITTING" => ("IFCDUCTFITTINGTYPE", false),
        "IFCDOOR" => ("IFCDOORTYPE", false),
        "IFCWINDOW" => ("IFCWINDOWTYPE", false),
        _ => return None,
    })
}

/// PredefinedType and the attributes after it. A door family may name its operation
/// (SLIDING_TO_LEFT, ...) in place of the type: it goes to OperationType.
fn predefined_and_tail(type_class: &str, pre: &str) -> (String, Vec<String>) {
    let e = |v: &str| format!(".{v}.");
    match type_class {
        "IFCDOORTYPE" => {
            let own = matches!(pre, "DOOR" | "GATE" | "TRAPDOOR" | "USERDEFINED" | "NOTDEFINED");
            let (ty, op) = if own { (pre, "NOTDEFINED") } else { ("DOOR", pre) };
            (e(ty), vec![e(op), s(NONE), s(NONE)])
        }
        // PartitioningType, ParameterTakesPrecedence, UserDefinedPartitioningType
        "IFCWINDOWTYPE" => (e(pre), vec![e("NOTDEFINED"), s(NONE), s(NONE)]),
        _ => (e(pre), vec![]),
    }
}

/// Typed IFC value of a resolved parameter.
fn measure(kind: ParamKind, num: Option<f64>, txt: Option<&str>) -> Option<String> {
    Some(match (kind, num, txt) {
        (ParamKind::Length, Some(v), _) => format!("IFCLENGTHMEASURE({})", real(v)),
        (ParamKind::Area, Some(v), _) => format!("IFCAREAMEASURE({})", real(v)),
        (ParamKind::Volume, Some(v), _) => format!("IFCVOLUMEMEASURE({})", real(v)),
        (ParamKind::Angle, Some(v), _) => format!("IFCPLANEANGLEMEASURE({})", real(v)),
        (ParamKind::Int, Some(v), _) => format!("IFCINTEGER({})", v.round() as i64),
        (ParamKind::Bool, Some(v), _) => {
            format!("IFCBOOLEAN({})", if v != 0.0 { ".T." } else { ".F." })
        }
        (_, Some(v), _) if v.is_finite() => format!("IFCREAL({})", real(v)),
        (_, _, Some(t)) => format!("IFCLABEL({})", text(t)),
        _ => return None,
    })
}

/// The type objects of every component type that has a placed instance.
pub(super) fn write(
    c: &mut Ctx,
    model: &Model,
    types: &BTreeMap<i64, Members>,
) -> Result<(), String> {
    let mut systems: BTreeMap<String, u32> = BTreeMap::new();
    for (&ctype, t) in types {
        if t.members.is_empty() && t.map.is_none() {
            continue;
        }
        let (fid, tname): (i64, String) = model
            .sql()
            .query_row(
                "SELECT family, name FROM comp_type WHERE id=?1",
                [ctype],
                |x| Ok((x.get(0)?, x.get(1)?)),
            )
            .map_err(|e| e.to_string())?;
        let fam = model.family(fid).map_err(|e| e.to_string())?;
        let tv: Vec<(String, ParamValue)> =
            model.comp_type_values(ctype).map_err(|e| e.to_string())?;
        let res = fam.resolve(&tv, &[]).map_err(|e| e.to_string())?;
        let mut props = vec![];
        for p in fam.params.iter().filter(|p| !p.instance) {
            let num = res.nums.get(&p.name).map(|q| q.v).filter(|v| v.is_finite());
            let txt = res.texts.get(&p.name).map(String::as_str);
            if let Some(v) = measure(p.kind, num, txt) {
                props.push(c.s.add(
                    "IFCPROPERTYSINGLEVALUE",
                    &[text(fam.label(&p.name)), s(NONE), v, s(NONE)],
                ));
            }
        }
        let pset = (!props.is_empty()).then(|| {
            c.rooted(
                "IFCPROPERTYSET",
                "comp-type-pset",
                ctype,
                "DDC_ComponentType",
                &[list(&props)],
            )
        });
        let (class, pre) = &fam.ifc;
        let (type_class, assembly, pre) = match type_class(class) {
            Some((tc, a)) => (tc, a, pre.as_str()),
            None => ("IFCBUILDINGELEMENTPROXYTYPE", false, "NOTDEFINED"),
        };
        // a door without a stated operation takes the one its joints show
        let moving = (type_class == "IFCDOORTYPE" && matches!(pre, "" | "DOOR" | "NOTDEFINED")).then(|| fam.door_operation(&res)).flatten();
        let pre = moving.unwrap_or(pre);
        let pre = if pre.is_empty() { "NOTDEFINED" } else { pre };
        let mut rest = vec![
            s(NONE),
            pset.map_or_else(|| s(NONE), |p| list(&[p])),
            t.map.map_or_else(|| s(NONE), |m| list(&[m])),
            s(NONE),
            text(&fam.name),
        ];
        if assembly {
            // AssemblyPlace is required (FACTORY, SITE or NOTDEFINED)
            rest.push(".NOTDEFINED.".into());
        }
        let (pre, tail) = predefined_and_tail(type_class, pre);
        rest.push(pre);
        rest.extend(tail);
        let ty = c.rooted(type_class, "comp-type", ctype, &tname, &rest);
        if !t.members.is_empty() {
            c.rel("IFCRELDEFINESBYTYPE", "comp-type-rel", ctype, &[list(&t.members), r(ty)]);
        } else if let Some(&mat) = t.map.and_then(|m| c.comp_finish.get(&m)) {
            c.rel("IFCRELASSOCIATESMATERIAL", "comp-type-mat", ctype, &[list(&[ty]), r(mat)]);
        }
        for (sys, code) in classify::type_codes(&fam, &res) {
            let cls = match systems.get(&sys) {
                Some(&x) => x,
                None => {
                    // Source is required in IFC2X3; the system name is all we know of its publisher
                    let x = c.s.add(
                        "IFCCLASSIFICATION",
                        &[text(&sys), text(""), s(NONE), text(&sys), s(NONE), s(NONE), s(NONE)],
                    );
                    systems.insert(sys.clone(), x);
                    x
                }
            };
            let refe = c.s.add(
                "IFCCLASSIFICATIONREFERENCE",
                &[s(NONE), text(&code), s(NONE), r(cls), s(NONE), s(NONE)],
            );
            // one relation per system: a GlobalId key is (kind, id), so the system is in the kind
            c.rel(
                "IFCRELASSOCIATESCLASSIFICATION",
                &format!("comp-type-class/{sys}"),
                ctype,
                &[list(&[ty]), r(refe)],
            );
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_category_default_class_has_a_type_class() {
        for c in ddc_model::CompCategory::ALL {
            let (class, _) = c.ifc();
            assert!(type_class(class).is_some(), "{class}");
        }
        for f in ddc_model::library().unwrap() {
            assert!(type_class(&f.ifc.0).is_some(), "{}: {}", f.name, f.ifc.0);
        }
        assert_eq!(type_class("IfcFurniture"), Some(("IFCFURNITURETYPE", true)));
        assert_eq!(type_class("IfcTransportElement"), Some(("IFCTRANSPORTELEMENTTYPE", false)));
        assert_eq!(type_class("IfcUnknownThing"), None);
    }

    /// Every door, window, kitchen, lighting and steel family of the library exports as its
    /// own IFC type object with the occurrence class named in the family.
    #[test]
    fn library_opening_kitchen_lighting_steel_families_export_types() {
        use ddc_model::{CompCategory as C, CompHost, CompSpec, Hosting, LayerSpec, Model, WallSpec};
        let mut m = Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let fams: Vec<_> = ddc_model::library()
            .unwrap()
            .into_iter()
            .filter(|f| {
                matches!(f.category, C::Door | C::Window | C::Lighting | C::Structural)
                    || f.name.starts_with("Kitchen ")
            })
            .collect();
        assert!(fams.len() >= 36, "{}", fams.len());
        let wt = m.add_wall_type("w", &[LayerSpec { material: "brick".into(), thickness: 0.2 }]).unwrap();
        let wall = m
            .add_wall(&WallSpec {
                a: (0.0, 0.0),
                b: (3.0 * fams.len() as f64 + 3.0, 0.0),
                level: l,
                base_offset: 0.0,
                height: 3.0,
                wall_type: wt,
                offset0: None,
            })
            .unwrap();
        for (i, f) in fams.iter().enumerate() {
            let id = m.load_library_family(&f.name).unwrap();
            let ct = m.comp_types(id).unwrap()[0].0;
            let mut spec = CompSpec::at(l, ct, 3.0 * i as f64 + 1.5, 0.0);
            if f.hosting == Hosting::Wall {
                spec.host = CompHost::Wall(wall);
            }
            m.add_component(&spec)
                .unwrap_or_else(|e| panic!("{}: {e}", f.name));
        }
        let t = crate::ifc::export_ifc(&m).unwrap();
        for f in &fams {
            let (ty, _) = type_class(&f.ifc.0).unwrap();
            let line = t
                .lines()
                .find(|x| x.contains(&format!("={ty}(")) && x.contains(&format!("'{}", f.name)))
                .unwrap_or_else(|| panic!("{}: no {ty}", f.name));
            assert!(line.contains(&format!(".{}.", predefined_and_tail(ty, &f.ifc.1).0.trim_matches('.'))), "{line}");
        }
    }

    #[test]
    fn door_operation_goes_to_operation_type() {
        let t = |c, p| predefined_and_tail(c, p);
        assert_eq!(t("IFCDOORTYPE", "SLIDING_TO_LEFT").0, ".DOOR.");
        assert_eq!(t("IFCDOORTYPE", "SLIDING_TO_LEFT").1[0], ".SLIDING_TO_LEFT.");
        assert_eq!(t("IFCDOORTYPE", "GATE"), (".GATE.".into(), vec![".NOTDEFINED.".into(), "$".into(), "$".into()]));
        assert_eq!(t("IFCWINDOWTYPE", "WINDOW").1.len(), 3);
        assert_eq!(t("IFCMEMBERTYPE", "MULLION"), (".MULLION.".into(), vec![]));
    }
}
