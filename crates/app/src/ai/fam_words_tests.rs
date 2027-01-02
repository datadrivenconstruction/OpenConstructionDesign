// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Ten things asked for in words, none of them in the library: the text an assistant writes for
//! each goes through the one family tool, and the result has to flex, carry its types and
//! connections, draw on the plan and be counted.

use crate::ai::session::pure_exec::PureRun;
use crate::editor::Editor;
use ddc_geom::component::{Family, Value};
use ddc_model::{CompSpec, Model};
use serde_json::{json, Value as J};

/// The request, the family text, the parameter flexed, its new value in metres, the connectors.
struct Case(&'static str, &'static str, &'static str, f64, usize);

const CASES: [Case; 10] = [
    Case(
        "A fan coil unit under the ceiling. Air goes in at the back and out at the front, water in and out on one side.",
        "family Ceiling fan coil
category equipment
host none
param Width length type 900mm
param Depth length type 600mm
param Height length type 250mm
extrude Casing rect(-Width / 2, -Depth / 2, Width / 2, Depth / 2) z(0, Height)
symbol rect(-Width / 2, -Depth / 2, Width / 2, Depth / 2)
connector AirIn duct return_air at(0, -Depth / 2, Height / 2) dir(0, -1, 0) size(Width - 200mm, 150mm)
connector AirOut duct supply_air at(0, Depth / 2, Height / 2) dir(0, 1, 0) size(Width - 200mm, 150mm)
connector Flow pipe chilled_water at(Width / 2, -100mm, Height / 2) dir(1, 0, 0) size(20mm)
connector Return pipe chilled_water at(Width / 2, 100mm, Height / 2) dir(1, 0, 0) size(20mm)
type \"900\" Width=900mm
type \"1200\" Width=1200mm
",
        "Width",
        1.5,
        4,
    ),
    Case(
        "A kitchen extract hood over an island. It has one round duct spigot on top.",
        "family Island extract hood
category equipment
host none
param Width length type 1200mm
param Depth length type 700mm
param Spigot length type 250mm
blend Canopy rect(-Width / 2, -Depth / 2, Width / 2, Depth / 2) rect(-200mm, -200mm, 200mm, 200mm) z(0, 350mm)
extrude Collar circle(0, 0, Spigot / 2) z(350mm, 450mm)
symbol rect(-Width / 2, -Depth / 2, Width / 2, Depth / 2)
connector Out duct exhaust_air at(0, 0, 450mm) dir(0, 0, 1) size(Spigot)
type \"1200\" Width=1200mm
type \"1800\" Width=1800mm, Spigot=315mm
",
        "Width",
        2.4,
        1,
    ),
    Case(
        "A buried rainwater tank as a round drum. Water comes in high up and leaves by an overflow.",
        "family Rainwater tank
category plumbing
host none
param Diameter length type 1600mm
param Height length type 1800mm
extrude Shell circle(0, 0, Diameter / 2) z(0, Height)
extrude Neck circle(0, 0, 300mm) z(Height, Height + 300mm)
symbol circle(0, 0, Diameter / 2)
connector Inlet pipe at(-Diameter / 2, 0, Height - 300mm) dir(-1, 0, 0) size(100mm)
connector Overflow pipe at(Diameter / 2, 0, Height - 400mm) dir(1, 0, 0) size(100mm)
type \"3 m3\" Diameter=1600mm
type \"5 m3\" Diameter=2000mm
",
        "Diameter",
        2.4,
        2,
    ),
    Case(
        "A bike rack of steel hoops in a row. The number of hoops is typed.",
        "family Bike rack
category furniture
host floor
param Count int type 5
param Pitch length type 600mm
param Length length type = Pitch * (Count - 1)
extrude Post rect(-20mm, -300mm, 20mm, -260mm) z(0, 800mm) array(Count, Pitch, 0, 0)
extrude Back rect(-20mm, 260mm, 20mm, 300mm) z(0, 800mm) array(Count, Pitch, 0, 0)
extrude Top rect(-20mm, -300mm, 20mm, 300mm) z(760mm, 800mm) array(Count, Pitch, 0, 0)
symbol rect(-20mm, -300mm, Length + 20mm, 300mm)
type \"5 hoops\" Count=5
type \"10 hoops\" Count=10
",
        "Pitch",
        0.75,
        0,
    ),
    Case(
        "A round bollard with a cap. The height is chosen by type.",
        "family Capped bollard
category generic
host floor
param Diameter length type 150mm
param Height length type 1000mm
extrude Post circle(0, 0, Diameter / 2) z(0, Height)
extrude Cap circle(0, 0, Diameter / 2 + 10mm) z(Height, Height + 30mm)
symbol circle(0, 0, Diameter / 2)
type \"1000\" Height=1000mm
type \"600\" Height=600mm
",
        "Height",
        1.2,
        0,
    ),
    Case(
        "A park bench with a slatted seat and a back. It comes 1500 and 1800 long.",
        "family Slatted bench
category furniture
host floor
param Length length type 1800mm
param Seat length type 450mm
extrude LegL rect(-Length / 2, -200mm, -Length / 2 + 60mm, 200mm) z(0, Seat - 40mm)
extrude LegR rect(Length / 2 - 60mm, -200mm, Length / 2, 200mm) z(0, Seat - 40mm)
extrude Slat rect(-Length / 2, -200mm, Length / 2, -120mm) z(Seat - 40mm, Seat) array(4, 0, 105mm, 0)
extrude Rest rect(-Length / 2, 200mm, Length / 2, 230mm) z(Seat + 150mm, Seat + 400mm)
symbol rect(-Length / 2, -200mm, Length / 2, 230mm)
type \"1500\" Length=1500mm
type \"1800\" Length=1800mm
",
        "Length",
        2.4,
        0,
    ),
    Case(
        "A small distribution board for a wall. Power comes in from below and leaves upwards.",
        "family Small distribution board
category electrical
host none
param Width length type 400mm
param Height length type 600mm
param Depth length type 120mm
extrude Box rect(-Width / 2, 0, Width / 2, Depth) z(0, Height)
symbol rect(-Width / 2, 0, Width / 2, Depth)
connector Supply conduit power at(0, Depth / 2, 0) dir(0, 0, -1) size(32mm)
connector Feed conduit power at(0, Depth / 2, Height) dir(0, 0, 1) size(25mm)
type \"24 ways\" Height=600mm
type \"36 ways\" Height=800mm
",
        "Width",
        0.6,
        2,
    ),
    Case(
        "A square floor drain with a grate. The outlet goes down.",
        "family Square floor drain
category plumbing
host floor
param Side length type 150mm
param Outlet length type 50mm
extrude Grate rect(-Side / 2, -Side / 2, Side / 2, Side / 2) z(-8mm, 0)
extrude Trap circle(0, 0, Outlet) z(-80mm, -8mm)
symbol rect(-Side / 2, -Side / 2, Side / 2, Side / 2)
connector Waste pipe sanitary at(0, 0, -80mm) dir(0, 0, -1) size(Outlet)
type \"150\" Side=150mm
type \"200\" Side=200mm, Outlet=75mm
",
        "Side",
        0.3,
        1,
    ),
    Case(
        "An outdoor unit of a heat pump on two feet. Flow and return pipes come out of its back.",
        "family Heat pump outdoor unit
category equipment
host floor
param Width length type 1100mm
param Depth length type 450mm
param Height length type 800mm
extrude FootL rect(-Width / 2 + 100mm, -Depth / 2, -Width / 2 + 200mm, Depth / 2) z(0, 100mm)
extrude FootR rect(Width / 2 - 200mm, -Depth / 2, Width / 2 - 100mm, Depth / 2) z(0, 100mm)
extrude Casing rect(-Width / 2, -Depth / 2, Width / 2, Depth / 2) z(100mm, 100mm + Height)
symbol rect(-Width / 2, -Depth / 2, Width / 2, Depth / 2)
connector Flow pipe heating at(Width / 4, Depth / 2, 300mm) dir(0, 1, 0) size(28mm)
connector Return pipe heating at(Width / 4, Depth / 2, 200mm) dir(0, 1, 0) size(28mm)
type \"8 kW\" Height=800mm
type \"14 kW\" Height=1400mm
",
        "Height",
        1.6,
        2,
    ),
    Case(
        "A solar panel lying on a roof. It is given by its width and length.",
        "family Roof solar panel
category electrical
host none
param Width length type 1100mm
param Length length type 1700mm
extrude Frame rect(0, 0, Width, Length) z(60mm, 100mm)
extrude RailLow rect(0, 300mm, Width, 340mm) z(0, 60mm)
extrude RailHigh rect(0, Length - 340mm, Width, Length - 300mm) z(0, 60mm)
symbol rect(0, 0, Width, Length)
connector Out conduit power at(Width / 2, Length - 100mm, 60mm) dir(0, 0, -1) size(20mm)
type \"1100x1700\" Width=1100mm
type \"1000x2000\" Width=1000mm, Length=2000mm
",
        "Length",
        2.1,
        1,
    ),
];

#[test]
fn ten_things_asked_for_in_words_become_working_families() {
    let mut bad = vec![];
    for Case(asked, text, param, value, connectors) in CASES {
        let name = text.lines().next().unwrap_or_default().trim_start_matches("family ").to_string();
        let ed = Editor::new_in_memory().unwrap();
        let mut run = PureRun::of_editor(&ed, "fam_words");
        let out = run.call("family_validate", &json!({ "text": text }));
        let v: J = serde_json::from_str(&out.text).unwrap_or(J::Null);
        if v["report"]["ok"] != json!(true) {
            bad.push(format!("{name} ({asked}): {}", out.text));
            continue;
        }
        let out = run.call("family_draft", &json!({ "text": text }));
        if out.is_error {
            bad.push(format!("{name}: {}", out.text));
            continue;
        }
        let f = Family::parse(text).unwrap();
        assert_eq!(f.connectors.len(), connectors, "{name}");
        assert!(f.types.len() >= 2, "{name}");
        if let Err(e) = f.resolve(&[(param.to_string(), Value::Num(value))], &[]) {
            bad.push(format!("{name}, {param} = {value}: {e}"));
        }
        let mut model = Model::open(":memory:").unwrap();
        let level = model.add_level("L1", 0.0).unwrap();
        let fam = model.load_family(text).unwrap();
        for (k, (ty, ty_name)) in model.comp_types(fam).unwrap().into_iter().map(|t| (t.0, t.1)).enumerate() {
            if let Err(e) = model.add_component(&CompSpec::at(level, ty, k as f64 * 4.0, 0.0)) {
                bad.push(format!("{name} {ty_name}: {e}"));
            }
        }
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
