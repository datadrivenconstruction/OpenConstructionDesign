// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Brief against built: the facts a reviewer counts (storeys, area, rooms by kind) and, for
//! every feature the brief named, whether the project has it. A feature the spec could have
//! but does not gets a merge patch for revise_project; one the builder cannot make is named
//! so the reply calls it an approximation instead of dropping it silently.

use super::why::{fixes_of, RuleFix};
use super::{Balconies, FacadeSystem, GProject, Massing, ProjectSpec, RoofKind, Structure};
use serde_json::{json, Value as J};
use std::collections::BTreeMap;

/// Rounds of generate, check and repair before the loop gives up.
pub const MAX_ROUNDS: usize = 3;

#[derive(Clone, Debug, PartialEq)]
enum Need {
    Met,
    /// Built, but only as the stated stand-in.
    Approx(&'static str),
    /// The spec can say it: the patch adds it.
    Missing(J),
    /// The spec can say it, but not together with what it already says.
    Conflict(&'static str),
    /// Not made by the generator: the hint names another way.
    Unsupported(&'static str),
}

const OTHER_TOOLS: &str = "not made by the generator: add it after Apply with create_geometry \
    or run_script (help recipes), or name it as approximated";

fn massing(want: Massing, s: &ProjectSpec) -> Need {
    if s.design.massing == want {
        return Need::Met;
    }
    if want.wings() > 0 && (s.design.setback > 0.0 || s.design.cantilever > 0.0) {
        return Need::Conflict("wings exclude setback and cantilever: drop those or use tower_podium");
    }
    if s.notes.iter().any(|n| n.starts_with("design.massing is ignored")) {
        return Need::Conflict("the footprint polygon or shape is the massing (see the note on design.massing): edit the footprint, a repair cannot add a wing shape");
    }
    Need::Missing(json!({"design": {"massing": want.name()}}))
}

/// Keywords that ask for a glazed curtain wall facade.
pub fn asks_curtain_wall(f: &str) -> bool {
    crate::lang::brief_words("curtain_wall").iter().any(|w| w == f)
        || matches!(
        f,
        "curtain_wall" | "curtain_facade" | "glass_curtain_wall" | "glass_facade" | "glazed_facade"
            | "glass_curtain" | "glazed_curtain_wall" | "curtain" | "glass" | "glazed" | "glazing"
            | "glass_tower" | "glass_envelope" | "all_glass" | "fully_glazed"
            | "vorhangfassade" | "glasfassade" | "pfosten_riegel" | "pfosten-riegel-fassade"
            | "muro_cortina" | "fachada_cortina" | "muro_cortina_de_vidrio"
            | "幕墙" | "玻璃幕墙"
    )
}

/// Keywords that ask for a sprinkler system, in en, ru, de, es and zh.
pub fn asks_sprinklers(f: &str) -> bool {
    crate::lang::brief_words("sprinklers").iter().any(|w| w == f)
        || matches!(
        f,
        "sprinkler" | "sprinklers" | "sprinkler_system" | "fire_sprinklers"
            | "sprinkleranlage" | "sprinkleranlagen"
            | "rociadores" | "sistema_de_rociadores"
            | "喷淋" | "自动喷水灭火系统"
    )
}

/// The timber structure a feature keyword asks for, if any.
pub fn asks_timber(f: &str) -> Option<Structure> {
    match f {
        "glulam" | "timber_frame" | "post_and_beam" => Some(Structure::TimberFrame),
        "timber" | "clt" | "mass_timber" | "wood" => Some(Structure::Timber),
        _ => None,
    }
}

/// Feature words that ask for a free-form double-curved envelope: the shell, not the single bow.
pub fn asks_shell(f: &str) -> bool {
    matches!(
        f,
        "freeform" | "free_form" | "shell" | "double_curved" | "doubly_curved" | "double_curvature" | "organic"
            | "sculptural" | "flowing" | "wave" | "wavy" | "curved_roof" | "curved_shell" | "gridshell"
            | "curvy" | "undulating" | "fluid" | "double_curve" | "two_way_curved" | "curved_walls"
            | "curved_envelope" | "free_form_shell" | "blob"
    )
}

/// Words of a request (any language) that ask for a free-form double-curved envelope.
pub fn text_asks_shell(text: &str) -> bool {
    let t = text.to_lowercase();
    [
        "free-form", "free form", "freeform", "organic", "sculptural", "double-curved", "doubly curved",
        "doubly-curved", "double curved", "double curvature", "gridshell", "like a wave",
        "freiform", "organisch", "doppelt gekrümmt", "doppelt gekrummt",
        "forma libre", "orgánic", "doble curvatura", "曲面", "波浪", "流线", "有机", "自由形",
    ]
    .iter()
    .any(|w| t.contains(w))
        || crate::lang::brief_words("shell").iter().any(|w| t.contains(w.as_str()))
}

thread_local! {
    static REQUEST: std::cell::RefCell<String> = const { std::cell::RefCell::new(String::new()) };
}

/// The person's own request for the chat turn in progress; the AI layer sets it before it
/// parses a spec, so the free-form words of the brief reach the shell rule without the model.
pub fn set_request_text(text: &str) {
    REQUEST.with(|r| *r.borrow_mut() = text.to_string());
}

pub fn request_text() -> String {
    REQUEST.with(|r| r.borrow().clone())
}

/// A curtain wall is met by curtain wall elements in the project, not by the facade name: a
/// facade system whose bays carried none would pass a check on the name alone.
fn curtain_need(s: &ProjectSpec, p: &GProject) -> Need {
    if s.design.facade != FacadeSystem::Curtain {
        return Need::Missing(json!({"design": {"facade": "curtain"}}));
    }
    let (storeys, walls) = curtain_counts(p);
    let blocks = p.storeys.len();
    if walls == 0 {
        return Need::Conflict(
            "the curtain facade built no curtain wall: no outer bay is long enough or all are doors; widen the footprint or lower facade.curtain_module",
        );
    }
    if storeys < blocks {
        return Need::Approx("curtain walls on some storeys only; the others keep their windows");
    }
    Need::Met
}

/// Storeys with a curtain wall, and curtain walls in all.
pub fn curtain_counts(p: &GProject) -> (usize, usize) {
    let with = p.storeys.iter().filter(|t| !t.curtains.is_empty()).count();
    (with, p.storeys.iter().map(|t| t.curtains.len()).sum())
}

/// Storeys with a balcony or loggia, and balconies and loggias in all: the fixtures the facade
/// placed, not the design setting, which places none where no habitable room has a wide outer bay.
pub fn balcony_counts(p: &GProject) -> (usize, usize) {
    let n = |t: &super::PStorey| t.layout.fixtures.iter().filter(|f| matches!(f.family, "Balcony" | "Loggia")).count();
    (p.storeys.iter().filter(|t| n(t) > 0).count(), p.storeys.iter().map(n).sum())
}

fn balcony_need(asked: Balconies, s: &ProjectSpec, p: &GProject) -> Need {
    let (key, name) = if asked == Balconies::Loggia { (Balconies::Loggia, "loggia") } else { (Balconies::Balcony, "balcony") };
    let set = if key == Balconies::Loggia { s.design.balconies == Balconies::Loggia } else { s.design.balconies != Balconies::None };
    if !set {
        return Need::Missing(json!({"design": {"balconies": name}}));
    }
    if balcony_counts(p).1 > 0 {
        return Need::Met;
    }
    if s.floors < 2 {
        return Need::Missing(json!({"floors": 2}));
    }
    Need::Unsupported(
        "the setting placed none: balconies go on upper storeys, one per habitable room on its widest outer bay without a door, and no room has one wide enough",
    )
}

/// Fixtures of a family on the ground storey of the built model.
fn ground_count(p: &GProject, family: &str) -> usize {
    p.storeys.first().map_or(0, |g| g.layout.fixtures.iter().filter(|f| f.family == family).count())
}

/// Some storey of the built model stands turned against the ground storey: the outer walls
/// meet the axes at another angle (mod 90 deg).
pub fn plates_turned(p: &GProject) -> bool {
    let turn = |st: &super::PStorey| {
        st.layout.walls.iter().find(|w| w.role == crate::WallRole::Exterior).map(|w| {
            (w.b.1 - w.a.1).atan2(w.b.0 - w.a.0).to_degrees().rem_euclid(90.0)
        })
    };
    let Some(t0) = p.storeys.first().and_then(turn) else { return false };
    p.storeys.iter().skip(1).filter_map(turn).any(|t| {
        let d = (t - t0).rem_euclid(90.0);
        d.min(90.0 - d) > 0.5
    })
}

fn judge(f: &str, s: &ProjectSpec, p: &GProject) -> Need {
    let d = &s.design;
    let roof = |k: RoofKind, name: &str| {
        if s.roof == k {
            Need::Met
        } else {
            Need::Missing(json!({"roof": {"kind": name}}))
        }
    };
    let upper = || {
        if s.floors > 1 {
            Need::Met
        } else {
            Need::Missing(json!({"floors": 2}))
        }
    };
    match f {
        "multi_floor" | "multi_storey" | "stairs" | "stair" => upper(),
        "lift" | "elevator" if s.lift => Need::Met,
        "lift" | "elevator" if s.floors > 1 => Need::Missing(json!({"lift": true})),
        "lift" | "elevator" => Need::Missing(json!({"floors": 2, "lift": true})),
        "pitched_roof" | "gable_roof" => roof(RoofKind::Pitched, "pitched"),
        "flat_roof" => roof(RoofKind::Flat, "flat"),
        "sloped_roof" if s.roof == RoofKind::Pitched => {
            Need::Approx("a pitched roof stands in for the sloped one")
        }
        "sloped_roof" => roof(RoofKind::Pitched, "pitched"),
        "l_shape" => massing(Massing::L, s),
        "u_shape" => massing(Massing::U, s),
        "courtyard" if d.massing == Massing::U => Need::Approx("a U around an open court"),
        "courtyard" => massing(Massing::Courtyard, s),
        "podium" | "tower_podium" => massing(Massing::TowerPodium, s),
        "balcony" | "balconies" => balcony_need(Balconies::Balcony, s, p),
        "loggia" => balcony_need(Balconies::Loggia, s, p),
        "setback" if d.setback > 0.0 => Need::Met,
        "setback" if d.massing.wings() > 0 => {
            Need::Conflict("a setback steps a bar or tower_podium, not wings")
        }
        "setback" if d.cantilever > 0.0 => Need::Conflict("either setback or cantilever, not both"),
        "setback" if s.floors < 2 => Need::Missing(json!({"floors": 3, "design": {"setback": 2.0}})),
        "setback" => Need::Missing(json!({"design": {"setback": 2.0}})),
        "cantilever" if d.cantilever > 0.0 => Need::Met,
        "cantilever" if d.massing.wings() > 0 => {
            Need::Conflict("a cantilever extends a bar or tower_podium, not wings")
        }
        "cantilever" if d.setback > 0.0 => Need::Conflict("either setback or cantilever, not both"),
        "cantilever" if s.floors < 2 => {
            Need::Missing(json!({"floors": 2, "design": {"cantilever": 1.5}}))
        }
        "cantilever" => Need::Missing(json!({"design": {"cantilever": 1.5}})),
        f if asks_curtain_wall(f) => curtain_need(s, p),
        "fins" if d.facade == FacadeSystem::Fins => Need::Met,
        "fins" => Need::Missing(json!({"design": {"facade": "fins"}})),
        "terrace" | "roof_terrace" if d.terrace => Need::Met,
        "terrace" | "roof_terrace" => Need::Missing(json!({"design": {"terrace": true}})),
        "green_roof" if d.terrace => Need::Approx("roof planters stand in for a green roof"),
        "green_roof" => Need::Missing(json!({"design": {"terrace": true}})),
        f if asks_sprinklers(f) && p.fire.heads > 0 => Need::Met,
        f if asks_sprinklers(f) => Need::Missing(json!({"sprinklers": true})),
        "standpipe" | "standpipes" | "wet_riser" | "fire_riser" if !p.fire.standpipes.is_empty() => Need::Met,
        "standpipe" | "standpipes" | "wet_riser" | "fire_riser" => {
            Need::Missing(json!({"rules": {"fire.standpipe_height": 0}}))
        }
        "hvac" | "mep" | "ventilation" if s.services.hvac == Some(false) => {
            Need::Missing(json!({"services": {"hvac": true}}))
        }
        "mep" | "hvac" | "ventilation" if !p.hvac.ducts.is_empty() => Need::Approx(
            "supply and extract ducts with risers in shafts; water and drainage come with \
             services.water, power with services.electrical; sprinklers and standpipes with the fire rules",
        ),
        "basement" | "cellar" if s.basements > 0 => Need::Met,
        // a garage asked on the ground floor is a parking room there, not a basement
        "garage" | "parking"
            if p.storeys.first().is_some_and(|g| g.rooms.iter().any(|r| r.kind == super::RoomKind::Parking)) =>
        {
            Need::Met
        }
        "parking" | "underground_parking" | "basement_parking" | "garage" if s.basements > 0 => {
            Need::Approx("parking bays below ground; the vehicle ramp is not drawn")
        }
        "basement" | "cellar" | "parking" | "underground_parking" | "basement_parking" | "garage"
            if s.floors < 2 =>
        {
            Need::Missing(json!({"floors": 2, "basements": 1}))
        }
        "basement" | "cellar" | "parking" | "underground_parking" | "basement_parking" | "garage" => {
            Need::Missing(json!({"basements": 1}))
        }
        "curved" | "curved_facade" | "arc" if p.shell.is_some() => Need::Met,
        "glulam" | "timber_frame" | "post_and_beam" if d.structure == Structure::TimberFrame => {
            Need::Approx("glulam columns on the grid, CLT floors and roof, the corridor spine in concrete; glulam beams between the columns")
        }
        "glulam" | "timber_frame" | "post_and_beam" => Need::Missing(json!({"design": {"structure": "timber_frame"}})),
        "timber" | "clt" | "mass_timber" | "wood" if d.structure.is_timber() => {
            Need::Approx("CLT floors and roof and timber walls, the corridor spine in concrete")
        }
        "timber" | "clt" | "mass_timber" | "wood" => Need::Missing(json!({"design": {"structure": "timber"}})),
        "frame" | "column_frame" | "skeleton" if d.structure.is_frame() => Need::Met,
        "frame" | "column_frame" | "skeleton" => Need::Missing(json!({"design": {"structure": "frame"}})),
        "masonry" | "brick" if d.structure == Structure::Masonry => Need::Met,
        "masonry" | "brick" => Need::Missing(json!({"design": {"structure": "masonry"}})),
        "curved" | "curved_facade" | "arc" if d.curve > 0.0 || d.curve_north > 0.0 => Need::Met,
        "curved" | "curved_facade" | "arc"
            if d.massing != Massing::Bar || d.setback > 0.0 || d.cantilever > 0.0 =>
        {
            Need::Conflict("a curved facade bows a plain bar, not wings or a stepped block")
        }
        "curved" | "curved_facade" | "arc" => Need::Missing(json!({"design": {"curve": 3.0}})),
        f if asks_shell(f) && p.shell.is_some() => Need::Met,
        f if asks_shell(f) && (s.plate.is_some() || s.design.massing == Massing::Bar) => {
            Need::Missing(json!({"design": {"shell": true}}))
        }
        "twist" | "twisted" | "twisting" | "twisted_tower" | "rotating" if plates_turned(p) => Need::Met,
        "twist" | "twisted" | "twisting" | "twisted_tower" | "rotating"
            if s.plate.as_ref().is_some_and(|pl| pl.twist != 0.0) =>
        {
            Need::Unsupported("the twist is set, but no floor turns visibly: a round plate looks the same turned; use footprint.shape rectangle or square")
        }
        "twist" | "twisted" | "twisting" | "twisted_tower" | "rotating" if s.floors < 2 => {
            Need::Missing(json!({"floors": 3, "design": {"twist": 2.5}}))
        }
        "twist" | "twisted" | "twisting" | "twisted_tower" | "rotating" if s.plate.is_some() => {
            Need::Missing(json!({"design": {"twist": 2.5}}))
        }
        "twist" | "twisted" | "twisting" | "twisted_tower" | "rotating" => {
            Need::Missing(json!({"footprint": {"shape": "rectangle"}, "design": {"twist": 2.5}}))
        }
        "canopy" | "entrance_canopy" if ground_count(p, "Entrance Canopy") > 0 => Need::Met,
        "canopy" | "entrance_canopy" if d.canopy => {
            Need::Unsupported("no entrance door on an outer wall of the ground floor to hang a canopy over")
        }
        "canopy" | "entrance_canopy" => Need::Missing(json!({"design": {"canopy": true}})),
        "paving" | "paved_plaza" | "plaza" if ground_count(p, "Paving Slab") > 0 => Need::Met,
        "paving" | "paved_plaza" | "plaza" => Need::Missing(json!({"design": {"paving": 3.0}})),
        "trees" | "tree" | "planting" | "landscaping" if ground_count(p, "Tree") > 0 => Need::Met,
        "trees" | "tree" | "planting" | "landscaping" => Need::Missing(json!({"design": {"trees": 6}})),
        "central_core" | "core" | "service_core"
            if p.storeys.iter().any(|st| st.rooms.iter().any(|r| r.kind == super::RoomKind::Lift)) =>
        {
            Need::Met
        }
        "central_core" | "core" | "service_core" if s.floors > 1 => Need::Missing(json!({"lift": true})),
        "central_core" | "core" | "service_core" => Need::Missing(json!({"floors": 2, "lift": true})),
        "freeform" => Need::Unsupported(
            "straight walls only: a curved shell comes from create_geometry or run_script \
             (help curved_facade), or name the approximation",
        ),
        "atrium" if d.atrium => {
            Need::Approx("the courtyard roofed over, open through every upper floor; no galleries inside")
        }
        "atrium" if d.massing != Massing::Bar && d.massing != Massing::Courtyard => {
            Need::Conflict("the atrium roofs a courtyard block, not this massing")
        }
        "atrium" if d.setback > 0.0 || d.cantilever > 0.0 => {
            Need::Conflict("the atrium roofs a courtyard block, which takes no setback or cantilever")
        }
        "atrium" => Need::Missing(json!({"design": {"massing": "courtyard", "atrium": true}})),
        f if f == "operating_rooms" || f.starts_with("operating_rooms:") => operating_need(f, s),
        _ => Need::Unsupported(OTHER_TOOLS),
    }
}

/// Operating theatres asked (`operating_rooms` or `operating_rooms:3`) against the spec rooms
/// tagged `operating`.
fn operating_need(f: &str, s: &ProjectSpec) -> Need {
    let asked = f.split_once(':').and_then(|(_, n)| n.parse::<u32>().ok()).unwrap_or(1);
    let tag = super::RoomTags::parse("operating").unwrap_or_default();
    // the preset's model holds the theatres; spec rooms count too, for a programme given by hand
    let from_rooms: u32 = s.rooms.iter().chain(&s.ground_rooms).filter(|r| s.room_tags.of(r.kind, &r.name).meets(tag)).map(|r| r.count).sum();
    let from_model: u32 = s
        .template
        .as_deref()
        .and_then(super::presets::find)
        .and_then(|t| t.model.as_deref())
        .map_or(0, |m| m.spaces.iter().filter(|x| x.tags.meets(tag)).map(|x| x.count_in(Some(&s.rules))).sum());
    let built = from_rooms.max(from_model);
    match built {
        n if n >= asked => Need::Met,
        0 => Need::Unsupported("no operating theatres in this typology: use typology hospital_wing"),
        _ => Need::Unsupported(
            "fewer operating theatres than asked: raise the count of the theatre space in the programme (generate_project program)",
        ),
    }
}

/// What a check found; `repair` is one merge patch for all the missing features.
#[derive(Clone, Debug, PartialEq)]
pub struct BriefCheck {
    pub report: J,
    pub repair: Option<J>,
    /// Nothing the spec could still add is missing.
    pub settled: bool,
    /// The repair as rule changes, each naming the feature it serves.
    pub rules: Vec<RuleFix>,
}

/// Deep merge of patches, the earlier value kept on a clash.
fn fold(into: &mut J, patch: &J) {
    let (Some(a), Some(b)) = (into.as_object_mut(), patch.as_object()) else {
        return;
    };
    for (k, v) in b {
        match a.get_mut(k) {
            Some(x) if x.is_object() && v.is_object() => fold(x, v),
            Some(_) => {}
            None => {
                a.insert(k.clone(), v.clone());
            }
        }
    }
}

/// Rooms of the project by kind, core rooms included.
pub fn rooms_by_kind(p: &GProject) -> BTreeMap<&'static str, usize> {
    let mut out = BTreeMap::new();
    for r in p.blocks().flat_map(|(_, s)| &s.rooms) {
        *out.entry(r.kind.key()).or_insert(0) += 1;
    }
    out
}

/// Net area of every room of the project, m2: all levels (basements included), and the part
/// above ground. Walls stand outside these areas, so the sum is another base than the gross
/// floor area of the plates.
pub fn net_room_area(p: &GProject) -> (f64, f64) {
    let sum = |s: &super::PStorey| s.layout.rooms.iter().map(|r| super::nav::area(&r.polygon)).sum::<f64>();
    let up: f64 = p.storeys.iter().map(sum).sum();
    let down: f64 = p.basements.iter().map(sum).sum();
    (up + down, up)
}

/// The data centre fit-out's feature a brief word asks for.
fn dc_feature(f: &str) -> Option<&'static str> {
    Some(match f {
        "data_hall" | "data_center" | "data_centre" | "server_room" | "white_space" => "data_hall",
        "hot_cold_aisle" | "hot_aisle" | "cold_aisle" | "racks" => "hot_cold_aisle",
        "raised_floor" => "raised_floor",
        "crah" | "crac" | "cooling_units" => "crah",
        "chilled_water" | "chiller" | "chillers" => "chilled_water",
        "ups" | "batteries" | "battery_room" => "ups",
        "generators_outside" | "generators" | "generator" | "genset" | "generator_yard" => "generators_outside",
        "cable_tray" | "cable_trays" => "cable_tray",
        "aisle_containment" | "containment" | "containment_doors" => "aisle_containment",
        "pdu" | "pdus" | "power_distribution" => "pdu",
        _ => return None,
    })
}

const DC_ROOMS: &str = "made by the data centre fit-out once a room is a data hall: tag rooms data_hall,     ups_room, battery_room, cooling_plant (or name them so) and set the dc.* rules";

/// The two area bases of a project, each named: they differ by design and must not be added
/// or subtracted from one another.
fn areas_json(p: &GProject, gfa: f64) -> J {
    let (net, above) = net_room_area(p);
    let r = |x: f64| (x * 10.0).round() / 10.0;
    json!({
        "gross_floor_area_m2": gfa,
        "net_room_area_m2": r(net),
        "net_room_area_above_ground_m2": r(above),
        "note": "gross_floor_area = floor plates above ground, walls inside the area; net_room_area = sum of the room floors on every level incl. basements, walls outside it. Two bases: net rooms can exceed the gross plates when basements are built; quote each with its name",
    })
}

/// Gross floor area above this many times the rooms asked is told to the person.
const OVERSIZE: f64 = 1.4;
/// A door this wide lets a car through, m.
const VEHICLE: f64 = 2.2;

/// What the build does not do of what a home brief asks for, or does without being asked.
fn not_met(s: &ProjectSpec, p: &GProject, gfa: f64, north: Option<f64>) -> Vec<String> {
    use super::RoomKind::{Corridor, Hall, Living, Parking, Stair};
    let mut out = vec![];
    if s.typology != super::Typology::House {
        return out;
    }
    let rooms = || p.storeys.iter().flat_map(|t| t.rooms.iter().zip(&t.layout.rooms));
    let asked: f64 = rooms().filter_map(|(r, _)| r.asked).sum();
    if asked > 0.0 && gfa > asked * OVERSIZE {
        out.push(format!("size: floor plates measure {gfa:.0} m2 with walls, the rooms wished add up to {asked:.0} m2"));
    }
    let extra: Vec<&str> = rooms()
        .filter(|(r, _)| r.asked.is_none() && !matches!(r.kind, Corridor | Hall | Stair))
        .map(|(_, g)| g.name.as_str())
        .collect();
    if !extra.is_empty() {
        out.push(format!("rooms built that the brief did not ask for: {}", extra.join(", ")));
    }
    let Some(ground) = p.storeys.first() else { return out };
    let l = &ground.layout;
    // whether a door or window of the ground floor lies on the outline of the room
    let on = |room: &crate::GRoom, door: bool, width: f64, facing: Option<(f64, f64)>| {
        l.openings.iter().filter(|o| o.door == door && o.width >= width).any(|o| {
            let Some(w) = l.walls.get(o.wall) else { return false };
            let d = (w.b.0 - w.a.0, w.b.1 - w.a.1);
            let t = (o.along + o.width / 2.0) / d.0.hypot(d.1).max(1e-9);
            let m = (w.a.0 + d.0 * t, w.a.1 + d.1 * t);
            let n = room.polygon.len();
            let c = room.polygon.iter().fold((0.0, 0.0), |c, q| (c.0 + q.0 / n as f64, c.1 + q.1 / n as f64));
            // the wall's normal that points out of the room
            let l = d.0.hypot(d.1).max(1e-9);
            let mut out = (d.1 / l, -d.0 / l);
            if (m.0 - c.0) * out.0 + (m.1 - c.1) * out.1 < 0.0 {
                out = (-out.0, -out.1);
            }
            facing.is_none_or(|f| out.0 * f.0 + out.1 * f.1 > 0.7)
                && (0..n).any(|i| {
                    let (a, b) = (room.polygon[i], room.polygon[(i + 1) % n]);
                    let e = (b.0 - a.0, b.1 - a.1);
                    let u = (((m.0 - a.0) * e.0 + (m.1 - a.1) * e.1) / (e.0 * e.0 + e.1 * e.1).max(1e-12)).clamp(0.0, 1.0);
                    (m.0 - a.0 - e.0 * u).hypot(m.1 - a.1 - e.1 * u) < 0.3
                })
        })
    };
    let asks_south = s.features.iter().any(|f| f.contains("south"));
    // survey south in plan axes; ddc-model is no dependency of this crate outside tests
    let south = north.map(|deg| {
        let (sin, cos) = if deg.is_finite() { deg.to_radians().sin_cos() } else { (0.0, 1.0) };
        (sin, -cos)
    });
    if asks_south && south.is_none() {
        out.push("south windows not judged: the project's north is not set".to_string());
    }
    for (r, g) in ground.rooms.iter().zip(&l.rooms) {
        if r.kind == Parking && !on(g, true, VEHICLE, None) {
            out.push(format!("{}: no vehicle door is built", g.name));
        }
        if asks_south && south.is_some() && r.kind == Living && !on(g, false, 0.0, south) {
            out.push(format!("{}: no window faces south", g.name));
        }
    }
    out
}

pub fn check(s: &ProjectSpec, p: &GProject) -> BriefCheck {
    check_with_north(s, p, None)
}

/// [`check`] for a project whose true north is known: degrees counter-clockwise from plan +y.
pub fn check_with_north(s: &ProjectSpec, p: &GProject, north: Option<f64>) -> BriefCheck {
    let (mut met, mut approx, mut missing, mut conflict, mut unsupported) =
        (vec![], vec![], vec![], vec![], vec![]);
    let mut patch = json!({});
    let mut fixes: Vec<RuleFix> = vec![];
    let mut dc: Option<Vec<(&'static str, bool)>> = None;
    for f in &s.features {
        let need = match dc_feature(f) {
            Some(key) => {
                let fs = dc.get_or_insert_with(|| super::dc::features(s, &super::dc::design(s, p)));
                if fs.iter().any(|x| x.0 == key && x.1) {
                    Need::Met
                } else {
                    Need::Unsupported(DC_ROOMS)
                }
            }
            None => judge(f, s, p),
        };
        match need {
            Need::Met => met.push(json!(f)),
            Need::Approx(how) => approx.push(json!({"feature": f, "as": how})),
            Need::Missing(x) => {
                // wings and a step cannot both come in one patch
                let wings = |v: &J| {
                    v["design"]["massing"]
                        .as_str()
                        .is_some_and(|m| ["l", "u", "courtyard"].contains(&m))
                };
                // a curve also takes the plain bar, like a step
                let steps = |v: &J| {
                    ["setback", "cantilever", "curve"].iter().any(|k| !v["design"][*k].is_null())
                };
                let m = |v: &J| v["design"]["massing"].as_str().map(str::to_string);
                let two_massings = m(&x).is_some() && m(&patch).is_some() && m(&x) != m(&patch);
                if two_massings
                    || (wings(&x) && steps(&patch))
                    || (steps(&x) && (wings(&patch) || steps(&patch)))
                {
                    conflict.push(json!({"feature": f, "why": "clashes with another repair in this patch: ask the person which to keep"}));
                    continue;
                }
                fold(&mut patch, &x);
                fixes.extend(fixes_of(&x, f));
                missing.push(json!({"feature": f, "patch": x}));
            }
            Need::Conflict(why) => conflict.push(json!({"feature": f, "why": why})),
            Need::Unsupported(how) => unsupported.push(json!({"feature": f, "how": how})),
        }
    }
    // racks asked that the halls cannot seat are said, not silently cut
    if let Some(asked) = s.rules.value("dc.racks").map(|x| x.round() as usize).filter(|n| *n > 0) {
        let g = super::dc::design(s, p);
        let fit = g.count(super::dc::Kind::Rack);
        if !g.halls.is_empty() && fit < asked {
            let area = super::rules::scoped(&s.rules, || super::dc::hall_area(asked));
            unsupported.push(json!({"feature": "dc.racks", "how": format!(
                "{asked} racks asked, the halls seat {fit}: enlarge the data halls to about {area:.0} m2 in all (dc.hall_m2_rack per rack) with revise_project")}));
        }
    }
    let gfa = p
        .metrics
        .iter()
        .find(|m| m.0 == "gross_floor_area")
        .map_or(0.0, |m| (m.1 * 10.0).round() / 10.0);
    let settled = missing.is_empty();
    let gaps = service_gaps(s, p);
    let next = if !settled {
        "call revise_project with `repair` (or your own patch), then check again; at most 3 rounds".to_string()
    } else if !gaps.is_empty() {
        let mut t = "the brief is met, but services were left out: change the brief by `service_gaps`, in one line each to the person if it stays".to_string();
        if !(unsupported.is_empty() && approx.is_empty() && conflict.is_empty()) {
            t.push_str("; also tell which features are approximated or not built, in one line each");
        }
        t
    } else if unsupported.is_empty() && approx.is_empty() && conflict.is_empty() {
        "the brief is met as far as its features go".to_string()
    } else {
        "tell the person which features are approximated or not built, in one line each".to_string()
    };
    let mut report = json!({
        "typology": {"asked": s.typology_name(), "built_as": s.typology.name()},
        "storeys": {"asked": s.floors, "built": p.storeys.len()},
        "gross_floor_area_m2": gfa,
        "areas": areas_json(p, gfa),
        "rooms_by_kind": rooms_by_kind(p),
        "features": {"met": met, "approximated": approx, "missing": missing,
                     "conflict": conflict, "not_built": unsupported},
        "next": next,
    });
    let (cs, cw) = curtain_counts(p);
    if cw > 0 || s.design.facade == FacadeSystem::Curtain {
        let spandrels = p.storeys.iter().flat_map(|t| &t.curtains).filter(|c| c.spandrel > 0.0).count();
        report["curtain_walls"] = json!({"count": cw, "storeys": cs, "with_spandrel": spandrels});
    }
    if s.design.balconies != Balconies::None {
        let (storeys, n) = balcony_counts(p);
        report["balconies"] = json!({"count": n, "storeys": storeys,
            "as": "components of the Balcony or Loggia family on the outer wall face (category comp)"});
    }
    if !gaps.is_empty() {
        report["service_gaps"] = json!(gaps);
    }
    if !s.notes.is_empty() {
        report["notes"] = json!(s.notes);
    }
    let short = not_met(s, p, gfa, north);
    if !short.is_empty() {
        report["not_met"] = json!(short);
        let next = report["next"].as_str().unwrap_or_default();
        report["next"] = json!(format!("{next}; tell the person every line of not_met, the build does not do it"));
    }
    let repair = (!settled).then_some(patch);
    if let Some(r) = &repair {
        report["repair"] = r.clone();
        report["rule_repair"] = J::Array(fixes.iter().map(RuleFix::to_json).collect());
    }
    BriefCheck {
        report,
        repair,
        settled,
        rules: if settled { vec![] } else { fixes },
    }
}

/// Why a service came out partly or not at all, each with what to change: the build keeps the
/// counts in its metrics, which say nothing to the one who reads only the answer.
pub fn service_gaps(s: &ProjectSpec, p: &GProject) -> Vec<String> {
    let m = |id: &str| p.metrics.iter().filter(|x| x.0 == id).map(|x| x.1).sum::<f64>();
    let mut out = vec![];
    let (main_off, rooms_off) = (m("hvac_unserved"), m("hvac_dedicated_unserved"));
    if main_off + rooms_off > 0.0 {
        const CAUSES: [(&str, &str); 8] = [
            ("hvac_refused_no_service_room", "no technical or storage room wide enough for the shaft: add one to the program or widen the plate"),
            ("hvac_refused_no_corridor", "no corridor to run the ducts along: give the plate a corridor"),
            ("hvac_refused_fixture", "the shaft spot was taken by a fixture"),
            ("hvac_refused_shaft", "the shaft spot met another shaft or slab opening"),
            ("hvac_refused_main", "the shaft spot met a pipe main or duct"),
            ("hvac_refused_outside", "the shaft spot fell outside the plate"),
            ("hvac_refused_roof", "no roof position for the plant: free roof area or drop the roof feature on it"),
            ("hvac_refused_stair_head", "the roof plant spot lay on a stair head: lower fire.stair_head.plant_clear or enlarge the roof"),
        ];
        let why: Vec<String> =
            CAUSES.iter().filter(|c| m(c.0) > 0.0).map(|c| format!("{} ({}x)", c.1, m(c.0) as u32)).collect();
        let why = if why.is_empty() { "no shaft position fitted".to_string() } else { why.join("; ") };
        if main_off > 0.0 {
            out.push(format!("hvac not built: {why}"));
        } else {
            out.push(format!("hvac: the main system is built, {} dedicated room(s) got no system of their own: {why}", rooms_off as u32));
        }
    }
    let dark = m("power_unserved_rooms");
    if dark > 0.0 {
        out.push(format!(
            "power: {} room(s) have no supply, no riser spot or cable path was found: add a technical room near the core or enlarge the plate",
            dark as u32
        ));
    }
    if s.traits.residential && p.metrics.iter().any(|x| x.0 == "appliances") && m("appliances") == 0.0 {
        out.push("appliances: none placed, no dwelling bath or kitchen took one: check the furnish rules of the fit-out or turn services.appliances off".into());
    }
    out.extend(super::fire::exits_missing(s, p));
    let mut dry: Vec<String> = p
        .fire
        .gaps
        .iter()
        .filter_map(|g| p.storeys.get(g.storey)?.rooms.get(g.room).map(|r| format!("{} (floor {})", r.number, g.storey + 1)))
        .collect();
    dry.dedup();
    if !dry.is_empty() {
        let more = if dry.len() > 8 { format!(" and {} more", dry.len() - 8) } else { String::new() };
        out.push(format!(
            "sprinklers: {} room(s) have a spot no head covers: {}{more}",
            dry.len(),
            dry[..dry.len().min(8)].join(", ")
        ));
    }
    out
}

/// One round of the loop: the spec built and what the check said.
#[derive(Clone, Debug, PartialEq)]
pub struct Round {
    pub spec: J,
    pub check: BriefCheck,
}

/// Generate, check against the brief, repair with the check's own patch; stops when settled,
/// when a build fails, or after [`MAX_ROUNDS`]. The model runs the same loop through
/// revise_project; this is the deterministic form the tests and the harness replay.
pub fn verify_loop(
    brief: J,
    build: &mut dyn FnMut(&J) -> Result<(ProjectSpec, GProject), String>,
) -> Result<Vec<Round>, String> {
    let mut rounds: Vec<Round> = Vec::new();
    let mut spec = brief;
    for _ in 0..MAX_ROUNDS {
        let (s, p) = build(&spec)?;
        let c = check(&s, &p);
        let next = c.repair.clone();
        rounds.push(Round {
            spec: spec.clone(),
            check: c,
        });
        match next {
            Some(patch) => super::merge_patch(&mut spec, &patch),
            None => break,
        }
    }
    Ok(rounds)
}
