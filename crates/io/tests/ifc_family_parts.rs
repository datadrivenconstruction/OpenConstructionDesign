// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A family with connectors, part colours and names of several scripts through IFC: a style and
//! a material for every part, a port for every connector, and the way back. With `DDC_IFC_OUT`
//! set the files are left there for an outside validator.

use ddc_io::ifc::{export_ifc_with, import_ifc, validate_ifc, IfcOptions, IfcSchema};
use ddc_model::{
    CompSpec, Lod, MepDomain, MepSection, MepShape, Model, RunSpec, SystemKind, WorldPort,
};

const FAMILY: &str = "family Heater\ncategory equipment\nhost none\n\
param [عرض الجسم] length type 600mm\nparam Tint text type \"#1F6FB2\"\n\
extrude [Gehäuse vorn] rect(0, 0, [عرض الجسم], 400mm) z(100mm, 1m) mat(\"Steel\") color(Tint)\n\
extrude Back rect(0, 400mm, [عرض الجسم], 420mm) z(100mm, 1m) mat(\"Steel\")\n\
extrude Feet rect(0, 0, [عرض الجسم], 420mm) z(0, 100mm) mat(\"Rubber\")\n\
connector [Vorlauf 1] pipe heating inlet at([عرض الجسم], 200mm, 500mm) dir(1, 0, 0) size(25mm)\n\
connector [Обратка] pipe heating outlet at(0, 200mm, 500mm) dir(-1, 0, 0) size(20mm)\n\
connector Air duct supply_air inlet at([عرض الجسم] / 2, 200mm, 1m) dir(0, 0, 1) size(300mm, 200mm)\n\
type Standard\n";

const LABELS: &str = "label عرض_الجسم \"عرض الجسم\"\nlabel Gehäuse_vorn \"Gehäuse vorn\"\nlabel Vorlauf_1 \"Vorlauf 1\"\n";

/// The device turned by 90° at (5, 5) with a pipe on its inlet.
fn plant() -> (Model, i64) {
    let mut m = Model::open(":memory:").unwrap();
    let l = m.add_level("L1", 3.0).unwrap();
    let fid = m.load_family(&format!("{FAMILY}{LABELS}")).unwrap();
    let ty = m.comp_types(fid).unwrap()[0].0;
    let mut s = CompSpec::at(l, ty, 5.0, 5.0);
    s.rotation = std::f64::consts::FRAC_PI_2;
    let c = m.add_component(&s).unwrap();
    let hw = m.add_mep_system("HW-1", SystemKind::Heating).unwrap();
    let p = ports(&m).into_iter().find(|p| p.name == "Vorlauf_1").unwrap();
    let end = (p.at.0 + 2.0 * p.dir.0, p.at.1 + 2.0 * p.dir.1, p.at.2);
    let pipe = MepSection::new(MepDomain::Pipe, MepShape::Round { d: 0.025 });
    m.add_mep_run(&RunSpec::new(hw, l, pipe, vec![p.at, end])).unwrap();
    (m, c)
}

fn ports(m: &Model) -> Vec<WorldPort> {
    m.component_ports(None).unwrap()
}

fn text(m: &Model, schema: IfcSchema) -> String {
    let o = IfcOptions { schema, timestamp: Some("2026-01-01T00:00:00".into()), ..Default::default() };
    export_ifc_with(m, &o).unwrap().0
}

fn count(t: &str, ent: &str) -> usize {
    t.matches(&format!("={ent}(")).count()
}

/// What a connector is, without its name; coordinates in 0.01 mm.
fn port_key(p: &WorldPort) -> String {
    let k = |v: f64| (v * 1e5).round() as i64;
    format!(
        "{:?} {:?} {:?} {:?} {:?} {} {:?}",
        p.domain,
        p.system,
        p.side,
        [k(p.at.0), k(p.at.1), k(p.at.2)],
        [k(p.dir.0), k(p.dir.1), k(p.dir.2)],
        k(p.size),
        p.height.map(k)
    )
}

fn keys(m: &Model) -> Vec<String> {
    let mut v: Vec<String> = ports(m).iter().map(port_key).collect();
    v.sort();
    v
}

#[test]
fn every_part_has_its_style_and_material() {
    let (m, _) = plant();
    let t = text(&m, IfcSchema::Ifc4);
    // two finishes of one material and one of another
    assert_eq!(count(&t, "IFCMATERIALCONSTITUENT"), 3, "{t}");
    assert_eq!(count(&t, "IFCMATERIALCONSTITUENTSET"), 1);
    assert_eq!(count(&t, "IFCSHAPEASPECT"), 3);
    assert_eq!(count(&t, "IFCMATERIAL"), 2);
    let blue = t.lines().find(|l| l.contains("=IFCCOLOURRGB(") && l.contains("0.4352941")).expect("the family colour");
    assert!(blue.contains("0.1215686") && blue.contains("0.698039"), "{blue}");
    // each of the three bodies of the device and the pipe have a style of their own
    let bodies = t.lines().filter(|l| l.contains("=IFCSTYLEDITEM(#")).count();
    assert_eq!(bodies, 4, "{t}");
    // the constituents and the aspects tie by name
    let names = |ent: &str, at: usize| -> Vec<String> {
        let mut v: Vec<String> = t
            .lines()
            .filter(|l| l.contains(&format!("={ent}(")))
            .map(|l| l.split('\'').nth(at).unwrap().to_string())
            .collect();
        v.sort();
        v
    };
    assert_eq!(names("IFCMATERIALCONSTITUENT", 1), names("IFCSHAPEASPECT", 1));
    let old = text(&m, IfcSchema::Ifc2x3);
    assert_eq!((count(&old, "IFCMATERIALLIST"), count(&old, "IFCMATERIALCONSTITUENTSET")), (1, 0));
}

#[test]
fn every_connector_is_a_port_with_direction_medium_and_size() {
    let (m, _) = plant();
    let t = text(&m, IfcSchema::Ifc4);
    let port = |name: &str| {
        let l = t.lines().find(|l| l.contains("=IFCDISTRIBUTIONPORT(") && l.contains(name));
        l.unwrap_or_else(|| panic!("no port {name}")).to_string()
    };
    assert_eq!(count(&t, "IFCDISTRIBUTIONPORT"), 5, "three connectors and two pipe ends");
    assert!(port(":Vorlauf_1'").contains(".SINK.,.PIPE.,.HEATING."));
    assert!(port(":Air'").contains(".SINK.,.DUCT.,.VENTILATION."));
    assert_eq!(t.matches(".SOURCE.,.PIPE.,.HEATING.").count(), 1);
    for (set, n) in [("Pset_DistributionPortTypePipe", 2), ("Pset_DistributionPortTypeDuct", 1)] {
        assert_eq!(t.matches(&format!("'{set}'")).count(), n, "{set}");
    }
    assert_eq!(count(&t, "IFCRELCONNECTSPORTS"), 1);
    // only the connected device is in the system, once
    assert_eq!(count(&t, "IFCRELASSIGNSTOGROUP"), 1);
}

#[test]
fn the_family_comes_back_whole() {
    let (m, c) = plant();
    for schema in [IfcSchema::Ifc4, IfcSchema::Ifc4x3, IfcSchema::Ifc2x3] {
        let mut back = Model::open(":memory:").unwrap();
        import_ifc(&mut back, text(&m, schema).as_bytes()).unwrap();
        let id = back.components(None).unwrap()[0];
        let (a, _, x) = m.component_built(c, Lod::Fine).unwrap();
        let (b, _, y) = back.component_built(id, Lod::Fine).unwrap();
        assert_eq!(a, b);
        assert_eq!(b.label("Vorlauf_1"), "Vorlauf 1");
        let look = |b: &ddc_geom::component::Built| -> Vec<_> {
            b.parts.iter().map(|p| (p.name.clone(), p.material.clone(), p.color)).collect()
        };
        assert_eq!(look(&x), look(&y));
        assert_eq!(look(&y)[0].2, Some(0x1F6FB2));
        assert_eq!(keys(&back), keys(&m), "{schema:?}");
        let touching = |m: &Model| m.mep_network(None).unwrap().nodes.iter().filter(|n| n.port.is_some()).count();
        assert_eq!((touching(&m), touching(&back)), (1, 1));
    }
}

#[test]
fn a_file_without_our_sets_gives_the_connectors_back() {
    let (m, _) = plant();
    // the same file as another program would write it
    let t = text(&m, IfcSchema::Ifc4).replace("'DDC_", "'Other_");
    let mut back = Model::open(":memory:").unwrap();
    let rep = import_ifc(&mut back, t.as_bytes()).unwrap();
    assert_eq!(back.components(None).unwrap().len(), 1, "{:?}", rep.as_mesh);
    assert_eq!(keys(&back), keys(&m));
}

#[test]
fn a_device_that_lies_in_the_building_itself_comes_back() {
    let (m, _) = plant();
    let t = text(&m, IfcSchema::Ifc4);
    let id = |ent: &str| t.lines().find(|l| l.contains(&format!("={ent}("))).unwrap().split('=').next().unwrap().to_string();
    let (storey, building) = (id("IFCBUILDINGSTOREY"), id("IFCBUILDING"));
    let moved: Vec<String> = t
        .lines()
        .map(|l| match l.contains("=IFCRELCONTAINEDINSPATIALSTRUCTURE(") {
            true => l.replace(&format!(",{storey});"), &format!(",{building});")),
            false => l.to_string(),
        })
        .collect();
    let moved = moved.join("\n");
    assert_ne!(moved, t.trim_end(), "the container changed");
    let mut back = Model::open(":memory:").unwrap();
    import_ifc(&mut back, moved.as_bytes()).unwrap();
    let key = |m: &Model| ports(m).iter().filter(|p| p.name == "Air").map(port_key).collect::<Vec<_>>();
    assert_eq!(key(&back).len(), 1, "the device is there");
    assert_eq!(key(&back), key(&m), "and stands where it stood");
}

/// IFC2X3 has no nesting of ports: each one is connected to its element.
#[test]
fn an_older_schema_connects_each_port_to_its_element() {
    let (m, _) = plant();
    let old = text(&m, IfcSchema::Ifc2x3);
    assert_eq!(count(&old, "IFCRELCONNECTSPORTTOELEMENT"), 5, "three connectors and two pipe ends");
    assert_eq!(count(&old, "IFCRELNESTS"), 0);
    let new = text(&m, IfcSchema::Ifc4);
    assert_eq!((count(&new, "IFCRELCONNECTSPORTTOELEMENT"), count(&new, "IFCRELNESTS")), (0, 2));
}

#[test]
fn the_files_pass_the_schema_checks() {
    let (m, _) = plant();
    for (schema, name) in [(IfcSchema::Ifc4, "ifc4"), (IfcSchema::Ifc4x3, "ifc4x3"), (IfcSchema::Ifc2x3, "ifc2x3")] {
        let t = text(&m, schema);
        let rep = validate_ifc(t.as_bytes());
        assert!(rep.errors.is_empty(), "{name}: {:?}", rep.errors);
        if let Some(dir) = std::env::var_os("DDC_IFC_OUT") {
            std::fs::write(std::path::Path::new(&dir).join(format!("family_parts.{name}.ifc")), t).unwrap();
        }
    }
}
