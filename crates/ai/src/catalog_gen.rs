// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Inputs of the offline generator's tools (feature `generator`): their limits come from ddc-gen.

use super::*;
use crate::schema::shown;
use ddc_gen::project::{self, limits::*};

pub(super) fn deliver_project() -> Schema {
    let out = enum_(&["pdf", "ifc"]);
    obj(vec![
        ("title", opt(title())),
        ("why", why()),
        ("spec", project_spec()),
        (
            "drawings",
            opt(desc(
                "Drawing set options as in create_drawing_set, or false for no sheets; \
                 default all sheets",
                one_of(vec![bool_(), obj(dset_fields())]),
            )),
        ),
        (
            "outputs",
            desc(
                "Files written after the person's Apply: pdf (the set in one file), ifc",
                arr_max(out, 2),
            ),
        ),
        (
            "ifc_schema",
            opt(desc("IFC schema; default IFC4X3", enum_(&["IFC4X3", "IFC4", "IFC2X3"]))),
        ),
    ])
}

pub(super) fn run_generator() -> Schema {
    obj(vec![
        ("id", str_()),
        ("params", map()),
        ("variants", opt(int_range(1, 3))),
    ])
}

pub(super) fn room_reqs() -> Schema {
    arr_max(
        obj(vec![
            ("name", opt(str_max(MAX_TEXT_CHARS))),
            ("kind", enum_(&project::kinds::words())),
            ("area", desc(format!("m2 on wall centre lines, {}", ROOM_AREA.range()), num())),
            ("count", opt(int_range(1, i64::from(MAX_ROOM_COUNT)))),
            (
                "tags",
                opt(desc(
                    "Qualifiers the fit-out follows; the name never decides",
                    arr_max(enum_(&project::RoomTags::IDS), project::RoomTags::IDS.len()),
                )),
            ),
        ]),
        MAX_ROOMS_PER_FLOOR as usize,
    )
}

/// A number of the spec, its range printed from the table the reader checks against.
pub(super) fn ranged(what: &str, p: &ParamDef) -> Schema {
    let default = p.default.map(|d| format!("; default {d}")).unwrap_or_default();
    opt(desc(format!("{what}, {}{default}", p.range()), num()))
}

/// The building program; every field has a typology default, so a short brief is enough.
pub(super) fn project_spec() -> Schema {
    let floors = format!("Storeys above ground: {}", floors_text());
    let depth = format!(
        "m, two room bands of {} plus the corridor ({}): {}; the stair may need more, named",
        BAND_DEPTH.range(),
        CORRIDOR.range(),
        DEPTH.range()
    );
    use project::footprint as fpd;
    let point = || arr_max(num(), 3);
    let ring = |what: &str| {
        opt(desc(
            format!(
                "{what}: [[x, y] or [x, y, bulge], ...] m, either winding; \
                 bulge = tan(arc angle / 4) to the next point (0 straight, 1 half circle)"
            ),
            arr_max(point(), fpd::MAX_VERTICES),
        ))
    };
    let footprint = obj(vec![
        (
            "width",
            ranged("m; default from the program, too small names the width needed; sizes a shape", &WIDTH),
        ),
        ("depth", opt(desc(format!("{depth}; sizes a shape"), num()))),
        ("polygon", ring("Any outline instead of the bar: angled sides, arcs")),
        ("holes", opt(desc(format!("Convex courtyards inside the polygon, at most {}", fpd::MAX_HOLES), arr_max(arr_max(point(), fpd::MAX_VERTICES), fpd::MAX_HOLES)))),
        (
            "plot",
            opt(desc(
                "Site boundary from the map, points as in polygon; the building fills it less plot_setback",
                arr_max(point(), fpd::MAX_VERTICES),
            )),
        ),
        ("plot_setback", ranged("Distance from the plot boundary, m", &fpd::PLOT_SETBACK)),
        ("shape", opt(desc("Outline template sized by width/depth (angle, sides, top, thickness, arm)", enum_(&fpd::SHAPES)))),
        ("angle", ranged("l/u: angle between the wings, degrees", &fpd::ARM_ANGLE)),
        ("sides", ranged("regular: number of sides", &fpd::SIDES)),
        ("top", opt(desc("trapezoid: the short side, m", num()))),
        ("thickness", opt(desc("crescent: widest cross-section, m", num()))),
        ("arm", opt(desc("l/u/courtyard: wing depth, m", num()))),
        ("rotation", ranged("Turn of the outline, degrees counter-clockwise", &fpd::ROTATION)),
        ("tolerance", ranged("Arc chord sag, m", &fpd::TOLERANCE)),
    ]);
    let text = || opt(str_max(MAX_TEXT_CHARS));
    let apartment = obj(vec![
        ("name", text()),
        ("count", opt(int_range(1, i64::from(MAX_APARTMENTS_PER_FLOOR)))),
        ("rooms", room_reqs()),
    ]);
    let roof = obj(vec![
        (
            "kind",
            opt(desc(
                "pitched/hip slope every edge; gable: long sides slope; shed: one plane; barrel: a vault along the long axis",
                enum_(&["flat", "pitched", "hip", "gable", "shed", "barrel"]),
            )),
        ),
        ("slope", ranged("Degrees", &ROOF_SLOPE)),
        ("overhang", ranged("Eaves beyond the walls, m", &ROOF_OVERHANG)),
    ]);
    let stair = obj(vec![
        ("width", ranged("Flight width, m", &STAIR_WIDTH)),
        ("max_riser", ranged("Highest riser, m", &MAX_RISER)),
    ]);
    let max_floors = i64::from(project::slots::MAX_STOREYS);
    obj(vec![
        ("typology", enum_(&project::typology_names())),
        ("name", text()),
        (
            "lang",
            opt(desc(
                "Locale of default room and level names: the person's language",
                enum_(ddc_geom::locale::locales()),
            )),
        ),
        ("floors", opt(desc(floors, int_range(1, max_floors)))),
        ("floor_height", ranged("Floor to floor, m", &FLOOR_HEIGHT)),
        (
            "storey_heights",
            opt(desc(
                "Floor to floor per storey from the ground up, m, when they differ: [8, 4, 4]. More: help field_notes",
                arr_max(num(), 200),
            )),
        ),
        (
            "footprint",
            opt(desc(
                "Outline, m: width/depth for the bar, or one of polygon, shape, plot for any \
                 footprint (rooms, core, corridor and roof follow it)",
                footprint,
            )),
        ),
        ("band_depth", ranged("Room depth each side of the corridor, m", &BAND_DEPTH)),
        ("corridor", ranged("Corridor width, m", &CORRIDOR)),
        ("grid", ranged("Largest grid span along the facade, m", &GRID)),
        ("stair", opt(stair)),
        ("lift", opt(bool_())),
        (
            "lifts",
            opt(desc(
                "Lift cars side by side in the core; default from traffic and lift rules",
                int_range(1, 12),
            )),
        ),
        (
            "sprinklers",
            opt(desc(
                "Sprinklers with risers, mains and branches on every storey; default by the height rule",
                bool_(),
            )),
        ),
        (
            "basements",
            opt(desc(
                "Parking storeys below ground; stairs, lifts and corridors run down",
                int_range(0, i64::from(project::limits::max_basements())),
            )),
        ),
        ("rooms", opt(desc("Rooms of a typical floor, not apartments", room_reqs()))),
        ("ground_rooms", opt(desc("Ground floor rooms when they differ", room_reqs()))),
        (
            "apartments",
            opt(desc(
                "apartment_section only, per typical floor; the builder sizes the hall",
                arr_max(apartment, MAX_APARTMENTS_PER_FLOOR as usize),
            )),
        ),
        ("roof", opt(roof)),
        (
            "params",
            opt(obj(vec![
                ("fire_rating", text()),
                ("floor_finish", text()),
                ("wall_finish", text()),
                ("ceiling_finish", text()),
            ])),
        ),
        (
            "services",
            opt(desc(
                "Power, lighting, water and drainage with risers: true for all, or choose; boards per apartment (unit) or floor. More: help field_notes",
                one_of(vec![
                    bool_(),
                    obj(vec![
                        ("electrical", opt(bool_())),
                        ("water", opt(bool_())),
                        ("appliances", opt(bool_())),
                        ("boards", opt(enum_(&project::Boards::NAMES))),
                    ]),
                ]),
            )),
        ),
        ("origin", opt(desc("[x, y] of the south-west corner, m", arr_max(num(), 2)))),
        ("design", opt(desc("Architectural intent; fill it for a contemporary result; field notes: help design_fields", design()))),
        (
            "features",
            opt(desc(
                "Feature words of the brief (l_shape, balcony, setback, atrium, curved...). Organic or wave-like: include \"free-form\" (any language)",
                arr_max(str_max(40), 24),
            )),
        ),
        (
            "rules",
            opt(desc(
                "The person's rules above the built-in set: {rule id: value | {value, weight, tier}}; list_rules names them",
                map(),
            )),
        ),
        (
            "program",
            opt(desc(
                "Room programme instead of the typology's: {spaces: [{id, kind, name, area: m2 | {min, max}, count, floor, light}], floors, basements, features}",
                map(),
            )),
        ),
        (
            "site",
            opt(desc(
                "Plot and zoning: plot, setbacks, build_to, max_storeys, max_height, coverage_max, far_max; terrain {slope, downhill, z} | {points} | \"model\"; ground, pad_margin, split_slope, split_lift. Terrain notes: help field_notes",
                map(),
            )),
        ),
    ])
}

/// Design intent of a brief: every field optional, the reader supplies the rest.
pub(super) fn design() -> Schema {
    use ddc_gen::project::{limits, Balconies, FacadeSystem, Massing, Structure};
    use ddc_gen::project::footprint as fpd;
    // Longer notes live in the help topic `design_fields`; these keep the ranges the reader checks.
    let num_in = |what: &str, p: &limits::ParamDef| opt(desc(format!("{what} {}", p.range()), num()));
    let level = obj(vec![
        ("from", int()),
        ("setback", num_in("Inset, m", &fpd::LEVEL_SETBACK)),
        ("offset", opt(desc(format!("[dx, dy] m {}", fpd::LEVEL_OFFSET.range()), arr_max(num(), 2)))),
        ("rotation", opt(num())),
    ]);
    obj(vec![
        ("twist", num_in("Footprint: deg per storey", &fpd::TWIST)),
        ("taper", num_in("Footprint: inset per storey, m", &fpd::TAPER)),
        ("levels", opt(arr_max(level, fpd::MAX_LEVELS))),
        ("massing", opt(enum_(&Massing::NAMES))),
        ("upper_from", opt(int())),
        ("setback", num_in("Upper inset, m", &limits::SETBACK)),
        ("cantilever", num_in("Upper overhang, m", &limits::CANTILEVER)),
        ("facade", opt(enum_(&FacadeSystem::NAMES))),
        ("rhythm", num_in("Panel spacing, m", &limits::RHYTHM)),
        ("balconies", opt(enum_(&Balconies::NAMES))),
        ("terrace", opt(bool_())),
        ("atrium", opt(bool_())),
        ("curve", num_in("South bow, m", &limits::CURVE)),
        ("curve_north", num_in("North bow, m", &limits::CURVE_NORTH)),
        ("shell", opt(bool_())),
        ("structure", opt(enum_(&Structure::NAMES))),
        ("canopy", opt(bool_())),
        ("paving", num_in("Paving band, m", &limits::PAVING)),
        ("trees", opt(int_range(0, i64::from(limits::max_trees())))),
    ])
}

pub(super) const GENERATE_PROJECT_HELP: &str = "Plan: a whole building from a brief. Fill the typed spec; deterministic code builds levels, grid, typed walls, slabs, core, doors, windows by daylight, numbered rooms, roof, fire rating and finishes as one item. Never place the geometry yourself. \
Typologies: house; apartment_section (apartments of rooms); office; school. Templates on them: hotel (guest rooms, reception, restaurant), clinic (consulting rooms, wards), warehouse (storage halls, office corner), mixed_use (shops below, offices above), school_campus (canteen, sports hall), residential (apartment section). A template is an approximation: say \"approximated as ...\" with the reply's note. \
design examples: {\"massing\": \"u\", \"facade\": \"curtain\", \"balconies\": \"balcony\", \"terrace\": true}; {\"massing\": \"tower_podium\", \"upper_from\": 2, \"setback\": 4}; {\"cantilever\": 2}. Setback and cantilever step a bar or tower_podium, never l/u/courtyard wings. \
Data centre: tag rooms data_hall, ups_room, battery_room, cooling_plant (or name them so) and size each data hall at about dc.hall_m2_rack (3) m2 per rack; help equipment_fitout gives the fit-out. Put the brief's features in features. Room areas are built within 2 % of the asked: for a minimum, ask a little more. A total area is not a field: compare brief_check.gross_floor_area_m2 and resize rooms or the footprint. Replies with counts, metrics, gates, brief_check (with a repair patch for revise_project) and why (the rule id and value behind each decision); refused with every spec problem listed. A schematic starting point, not a checked design.";

pub(super) fn generate_project() -> Schema {
    obj(vec![
        ("title", opt(title())),
        ("why", why()),
        ("spec", shown(project_spec())),
        (
            "pack",
            opt(desc(
                "Norm pack id such as de, default the stored one; sets egress, light, access, fire limits",
                str_(),
            )),
        ),
    ])
}

pub(super) fn revise_project() -> Schema {
    obj(vec![
        ("title", opt(title())),
        ("why", why()),
        ("item", opt(desc("Plan item of a drafted project; default the last one", int()))),
        (
            "project",
            opt(desc(
                "Id of an applied project such as P1; default the last drafted, else applied",
                str_(),
            )),
        ),
        (
            "changes",
            desc(
                "Merge patch on the spec: only what changes; null resets a field; a list is replaced whole (get_context shows each spec)",
                map(),
            ),
        ),
    ])
}

pub(super) const GENERATE_BLOCK_HELP: &str = "Plan: a block of buildings, one on each plot, from shared site rules: set-backs to streets (block.street_setback) and to neighbours (block.side_setback), clear spacing (block.spacing), sun spacing as a share of the taller height (block.sun_ratio), reach from a street (block.fire_access), storeys from the floor-area target (block.far_target, block.storeys_min, block.storeys_max) and the program by street exposure (block.corner_program, block.street_program). \
Plots and streets are rings [[x, y], ...] in metres in one frame; streets are areas. overrides is a spec merge patch for one plot (typology, floors, design); spec is the shared brief without footprint or origin; rules sets shared rules. \
Plots need not touch: a plot nearer than the clear distance pushes the facing edges back. Storeys set in overrides are kept; a plot they leave too narrow is refused with the rule. Give the streets around the block; an inner building reached across a yard needs a larger block.fire_access. \
Every plot is built in parallel by the same builder and gates as generate_project and becomes its own project (P1, P2...) and plan item; Apply writes the block in one step. Use one call for all the buildings of a site, not one generate_project each. Refused with every plot's reason when one does not build or the block breaks a rule; nothing is drafted then. revise_project changes one building afterwards.";

pub(super) fn plan_station() -> Schema {
    obj(vec![
        ("title", opt(title())),
        ("why", why()),
        ("rules", opt(desc("{station.* rule id: value}: depth, platform, flows, escalators, walls; see list_rules group station", map()))),
        ("origin", opt(desc("[x, y] m of the inner corner of the box; default [0, 0]", arr(num())))),
        ("lang", words_lang("Locale of the names of new levels and rooms")),
    ])
}

pub(super) fn generate_block() -> Schema {
    let ring = || arr_max(arr_max(num(), 2), 64);
    let plot = obj(vec![
        ("id", opt(desc("Plot name such as A3; default its number", str_()))),
        ("ring", desc("Plot outline [[x, y], ...] m", ring())),
        ("overrides", opt(desc("Spec merge patch for this plot only", map()))),
    ]);
    obj(vec![
        ("title", opt(title())),
        ("why", why()),
        ("plots", arr_max(plot, 200)),
        ("streets", opt(desc("Street areas, rings [[x, y], ...] m", arr_max(ring(), 64)))),
        ("spec", opt(desc("Shared brief as generate_project takes it, without footprint and origin", map()))),
        ("rules", opt(desc("{rule id: value} for every plot: block.* and any generation rule", map()))),
        (
            "pack",
            opt(desc("Norm pack id such as de, default the stored one", str_())),
        ),
    ])
}

// ---- generation rules (group gen): the model writes rules and locks, never geometry ----

pub(super) fn gen_project() -> (&'static str, Schema) {
    ("project", opt(desc("Project id such as P1; default the last drafted, else applied", str_())))
}

pub(super) fn gen_vary() -> Schema {
    arr_max(enum_(&["massing.form", "grid.span", "depth.band", "facade.system"]), 4)
}

pub(super) fn list_rules() -> Schema {
    obj(vec![
        ("group", opt(str_())),
        ("q", opt(desc("Words of the rule id", str_()))),
        ("changed", opt(desc("Only rules set above the built-in set", bool_()))),
        gen_project(),
    ])
}

pub(super) fn get_rule() -> Schema {
    obj(vec![("id", str_()), gen_project()])
}

pub(super) fn set_rule() -> Schema {
    obj(vec![
        ("title", opt(title())),
        ("why", why()),
        ("rules", desc("{rule id: value | {value, weight, tier} | null to reset}", map())),
        gen_project(),
    ])
}

pub(super) fn lock_targets() -> Schema {
    let t = obj(vec![
        ("rule", opt(str_())),
        ("storey", opt(int_range(0, 39))),
        ("room", opt(desc("Room number on the storey", str_()))),
        ("zone", opt(desc("[[x, y], ...] m on the storey", arr_max(arr_max(num(), 2), 64)))),
        ("keep", opt(enum_(&["geometry", "program"]))),
    ]);
    arr_max(t, 20)
}

pub(super) fn lock() -> Schema {
    obj(vec![("title", opt(title())), ("why", why()), ("targets", lock_targets()), gen_project()])
}

pub(super) fn unlock() -> Schema {
    obj(vec![
        ("title", opt(title())),
        ("why", why()),
        ("targets", opt(lock_targets())),
        ("all", opt(bool_())),
        gen_project(),
    ])
}

pub(super) fn explain() -> Schema {
    obj(vec![
        ("ref", opt(desc("massing, grid, core, facade, rooms, storey:N, basement, site, a rule id, or score", str_()))),
        ("element", opt(desc("wall:12 or selection", str_()))),
        gen_project(),
    ])
}

pub(super) fn conflicts() -> Schema {
    obj(vec![("changes", opt(desc("Spec merge patch to test first", map()))), gen_project()])
}

pub(super) fn compare_variants() -> Schema {
    obj(vec![("n", opt(int_range(1, crate::limits::VARIANTS.hi() as i64))), ("seed", opt(int())), ("vary", opt(gen_vary())), gen_project()])
}

pub(super) fn regenerate() -> Schema {
    obj(vec![
        ("title", opt(title())),
        ("why", why()),
        ("changes", opt(desc("Spec merge patch", map()))),
        ("variant", opt(desc("From compare_variants, same seed and vary", int_range(1, crate::limits::VARIANTS.hi() as i64)))),
        ("seed", opt(int())),
        ("vary", opt(gen_vary())),
        gen_project(),
    ])
}

pub(super) fn list_options() -> Schema {
    obj(vec![("set", opt(str_()))])
}

pub(super) fn discard_option() -> Schema {
    obj(vec![("id", int())])
}

pub(super) fn generate_options() -> Schema {
    obj(vec![
        (
            "request",
            obj(vec![
                ("generator", str_()),
                ("params", opt(map())),
                ("level", opt(int())),
            ]),
        ),
        ("n", opt(int_range(1, 8))),
        (
            "vary",
            opt(desc(
                "Parameters to vary: {name: {min, max}} or {name: [values]}",
                map(),
            )),
        ),
        ("sampler", opt(enum_(&["grid", "lhs", "random"]))),
        ("seed", opt(int())),
        ("set", opt(str_())),
    ])
}
