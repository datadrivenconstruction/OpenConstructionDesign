// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;

/// Every class a family may name gets as many attributes after Tag as the schema has.
#[test]
fn an_occurrence_has_the_attribute_count_of_its_class() {
    for class in [
        "IFCDOOR", "IFCWINDOW", "IFCFURNITURE", "IFCBUILDINGELEMENTPROXY", "IFCSANITARYTERMINAL", "IFCVALVE",
        "IFCSPACEHEATER", "IFCTRANSPORTELEMENT", "IFCLIGHTFIXTURE", "IFCGEOGRAPHICELEMENT", "IFCDISCRETEACCESSORY",
        "IFCFLOWTERMINAL", "IFCCOLUMN", "IFCRAILING", "IFCSTAIRFLIGHT",
    ] {
        let want = [IfcSchema::Ifc4, IfcSchema::Ifc4x3].into_iter().find_map(|v| attrs(class, v.column())?).unwrap();
        let got = after_tag(class, "NOTDEFINED", (Some(2.0), Some(1.0)), None);
        assert_eq!(8 + got.len(), want.len(), "{class}: {got:?}");
    }
}

#[test]
fn the_operation_of_a_door_is_the_familys_unless_it_swings() {
    let size = (Some(2.1), Some(0.9));
    let op = |pre: &str, swing| after_tag("IFCDOOR", pre, size, swing)[2..].to_vec();
    assert_eq!(op("SLIDING_TO_LEFT", Some((false, false))), [".DOOR.", ".SLIDING_TO_LEFT.", "$"]);
    assert_eq!(op("SINGLE_SWING_LEFT", Some((false, true))), [".DOOR.", ".SINGLE_SWING_RIGHT.", "$"]);
    assert_eq!(op("NOTDEFINED", Some((true, true))), [".DOOR.", ".SINGLE_SWING_LEFT.", "$"]);
    assert_eq!(op("GATE", None), [".GATE.", "$", "$"]);
    let w = after_tag("IFCWINDOW", "SKYLIGHT", (None, Some(f64::NAN)), Some((true, false)));
    assert_eq!(w, ["$", "$", ".SKYLIGHT.", "$", "$"]);
}
