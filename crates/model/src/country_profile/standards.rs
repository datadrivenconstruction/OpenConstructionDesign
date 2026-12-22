// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Values that only a paid standard gives. The program ships none of them: it names the document
//! and the table, and the project holds the numbers the user enters from an own copy.

use super::{num, pairs, Field};

const fn amps(key: &'static str) -> Field {
    pairs(key, "A", (0.5, 1000.0), (0.5, 2000.0))
}
const fn by_temp(key: &'static str) -> Field {
    pairs(key, "ratio", (-40.0, 120.0), (0.05, 2.0))
}
const fn by_count(key: &'static str) -> Field {
    pairs(key, "ratio", (2.0, 200.0), (0.05, 1.0))
}

pub const FIELDS: &[Field] = &[
    amps("cable.iz.cu.2.b1"),
    amps("cable.iz.cu.2.c"),
    amps("cable.iz.cu.2.d2"),
    amps("cable.iz.cu.3.b1"),
    amps("cable.iz.cu.3.c"),
    amps("cable.iz.al.2.b1"),
    amps("cable.iz.al.2.c"),
    amps("cable.iz.al.2.d2"),
    amps("cable.iz.al.3.b1"),
    amps("cable.iz.al.3.c"),
    by_temp("cable.temp.air"),
    by_count("cable.group.air"),
    by_temp("cable.temp.soil"),
    by_count("cable.group.soil"),
    num("drain.slope_min", "%", 0.05, 20.0),
    num("drain.turn_max_deg", "deg", 5.0, 90.0),
    num("water.speed_max", "m/s", 0.1, 10.0),
    num("acoustic.rw_party", "dB", 30.0, 70.0),
    num("acoustic.rw_floor", "dB", 30.0, 70.0),
];

/// No country file states one of these values.
pub const FILES: &[&str] = &[];

/// Document, table and column of a value; `None` for a key of another topic.
pub fn document(key: &str) -> Option<&'static str> {
    Some(match key {
        "cable.iz.cu.2.b1" => "IEC 60364-5-52, table B.52.2, copper, method B1",
        "cable.iz.cu.2.c" => "IEC 60364-5-52, table B.52.2, copper, method C",
        "cable.iz.cu.2.d2" => "IEC 60364-5-52, table B.52.2, copper, method D2",
        "cable.iz.cu.3.b1" => "IEC 60364-5-52, table B.52.4, copper, method B1",
        "cable.iz.cu.3.c" => "IEC 60364-5-52, table B.52.4, copper, method C",
        "cable.iz.al.2.b1" => "IEC 60364-5-52, table B.52.2, aluminium, method B1",
        "cable.iz.al.2.c" => "IEC 60364-5-52, table B.52.2, aluminium, method C",
        "cable.iz.al.2.d2" => "IEC 60364-5-52, table B.52.2, aluminium, method D2",
        "cable.iz.al.3.b1" => "IEC 60364-5-52, table B.52.4, aluminium, method B1",
        "cable.iz.al.3.c" => "IEC 60364-5-52, table B.52.4, aluminium, method C",
        "cable.temp.air" => "IEC 60364-5-52, table B.52.14, PVC column",
        "cable.group.air" => "IEC 60364-5-52, table B.52.17, bunched or enclosed",
        "cable.temp.soil" => "IEC 60364-5-52, table B.52.15, PVC column",
        "cable.group.soil" => "IEC 60364-5-52, table B.52.18, cables touching",
        "drain.slope_min" => {
            "EN 12056-2, annex B; DIN 1986-100; OENORM B 2501; SN 592000; NF DTU 60.11 P2"
        }
        "drain.turn_max_deg" => "DIN 1986-100, turns in lying pipes",
        "water.speed_max" => "EN 806-3, clause 4.4",
        "acoustic.rw_party" => "DIN 4109-1, table 2, walls between dwellings",
        "acoustic.rw_floor" => "DIN 4109-1, table 2, floors between dwellings",
        _ => return None,
    })
}
