// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
use super::*;
use crate::ai::session::pure_exec::PureRun;
use ddc_ai::registry::Caller;

#[test]
fn queued_note_names_the_draft_and_the_wait() {
    let n = queued_note(3);
    assert!(n.contains("#3"));
    assert!(n.contains("pending user Apply"));
}

#[test]
fn an_op_counts_every_kind_of_element() {
    let o = AgentOp {
        item: 1,
        title: "t".into(),
        checked: true,
        conflict: None,
        created: 2,
        changed: 3,
        deleted: 4,
    };
    assert_eq!(o.elements(), 9);
}

#[test]
fn no_items_make_no_rows() {
    assert!(ops_of(&[], &[]).is_empty());
}

#[test]
fn ended_drafts_are_remembered_up_to_the_cap() {
    let mut d = AgentDrafts::default();
    for i in 0..(ENDED_KEPT as u32 + 10) {
        d.end(&format!("mcp:c{i}"), i + 1, "applied");
    }
    assert_eq!(d.ended.len(), ENDED_KEPT);
    assert!(!d.ended.contains_key("mcp:c0"));
}

#[test]
fn a_draft_without_a_number_is_not_remembered() {
    let mut d = AgentDrafts::default();
    d.end("mcp:x", 0, "applied");
    assert!(d.ended.is_empty());
}

const ACTOR: &str = "mcp:t";

fn rig() -> PureRun {
    PureRun::of_editor(&crate::editor::Editor::new_in_memory().unwrap(), "agent-draft")
}

/// One call as `Core::on_mcp` makes it.
fn agent(c: &mut Core, name: &str, args: J) -> J {
    c.drafts.in_mcp = true;
    let out = c.agent_outcome(name, &args, ACTOR, Caller::Agent);
    c.drafts.in_mcp = false;
    assert!(!out.is_error, "{name}: {}", out.text);
    serde_json::from_str(&out.text).expect("a JSON reply")
}

fn wall(c: &mut Core, y: u32) {
    let item = json!({"a": [0, y], "b": [5, y]});
    agent(c, "create_elements", json!({"title": format!("Wall {y}"), "cat": "wall", "items": [item]}));
}

/// Makes every later draw wait for a flush, however slow the machine is.
fn hold_draws(c: &mut Core) {
    c.drafts.last_view = Some(Instant::now() + Duration::from_secs(3600));
}

fn card_of(c: &Core) -> Arc<AgentDraftView> {
    c.drafts.open[ACTOR].view.clone().expect("a draft with records always has a card")
}

/// `cold`: the copy left the draft before the draw, so the replay fails; else the draw itself.
fn an_undrawable_card_stays(cold: bool) {
    let mut run = rig();
    let c = run.core_mut();
    wall(c, 1);
    hold_draws(c);
    wall(c, 2);
    assert_eq!(c.drafts.view_late, [ACTOR]);
    if cold {
        c.cool();
    }
    let base = c.copies.base().to_path_buf();
    let away = base.with_extension("away");
    std::fs::rename(&base, &away).unwrap();
    c.flush_views(true);

    let card = card_of(c);
    let titles: Vec<&str> = card.ops.iter().map(|o| o.title.as_str()).collect();
    assert_eq!(titles, ["Wall 1", "Wall 2"], "every record is named");
    assert!(card.needs_recheck() && card.blocked() && !card.appliable());
    assert!(c.drafts.view_late.is_empty());
    let status = agent(c, mcp_tools::DRAFT_STATUS, json!({}));
    assert_eq!(status["state"], "pending_user", "{status}");
    assert_eq!(status["ops"].as_array().map(Vec::len), Some(2), "{status}");

    std::fs::rename(&away, &base).unwrap();
    c.draft_recheck(ACTOR);
    let again = card_of(c);
    assert!(!again.needs_recheck() && again.rev > card.rev);
    assert!(again.ops.iter().all(|o| o.created == 1), "{:?}", again.ops);
    c.discard_draft(ACTOR, "user");
    assert!(c.drafts.open.is_empty());
}

#[test]
fn a_card_that_cannot_be_drawn_stays_for_recheck_and_discard() {
    an_undrawable_card_stays(false);
}

#[test]
fn a_draft_that_cannot_be_replayed_keeps_a_card_for_recheck_and_discard() {
    an_undrawable_card_stays(true);
}

#[test]
fn fifty_writes_inside_the_gap_draw_one_card() {
    let mut run = rig();
    let c = run.core_mut();
    wall(c, 1);
    let first = c.drafts.rev;
    hold_draws(c);
    for y in 2..=50 {
        wall(c, y);
        c.draw_due_views();
    }
    assert_eq!(c.drafts.rev, first, "no write draws the card before its time");
    c.flush_views(true);
    assert_eq!(c.drafts.rev, first + 1);
    assert_eq!(card_of(c).ops.len(), 50);
}

/// Variant `n` is `n + 1` walls.
struct Rows;

impl ddc_gen::Generator for Rows {
    fn id(&self) -> &'static str {
        "test.rows"
    }
    fn params(&self) -> &'static [ddc_gen::ParamDef] {
        &[]
    }
    fn build(&self, _: &J, seed: u64) -> Result<ddc_gen::GenOut, ddc_gen::GenError> {
        let walls = (0..seed)
            .map(|i| ddc_gen::GWall::line((0.0, i as f64 * 3.0), (5.0, i as f64 * 3.0), ddc_gen::WallRole::Exterior))
            .collect();
        Ok(ddc_gen::GenOut::Layout(ddc_gen::GLayout { walls, ..Default::default() }))
    }
}

static ROWS: Rows = Rows;

#[test]
fn a_commit_with_a_variant_answers_with_that_variants_receipt() {
    let mut run = rig();
    let c = run.core_mut();
    c.gens.push(&ROWS);
    let begun = agent(c, mcp_tools::CHANGESET_BEGIN, json!({}));
    let handle = begun[mcp_tools::HANDLE_ARG].clone();
    let args = json!({"id": "test.rows", "params": {}, "variants": 3, "changeset": handle});
    agent(c, "run_generator", args);
    let walls = |r: &J| {
        let list = r["created"].as_array().expect("created");
        list.iter().filter(|e| e.as_str().is_some_and(|e| e.starts_with("wall:"))).count()
    };
    hold_draws(c);
    let done = agent(c, mcp_tools::CHANGESET_COMMIT, json!({"changeset": handle, "variant": 2}));
    assert_eq!(walls(&done["receipt"]), 3, "{done}");
    assert_eq!(card_of(c).plan.variant, 2);
}

#[test]
fn a_family_text_is_not_refused_for_a_name_the_same_draft_queued() {
    let mut run = rig();
    let c = run.core_mut();
    let def = json!({"name": "AiBench", "category": "generic", "host": "none",
        "params": [{"name": "Width", "type": "length", "scope": "type", "unit": "mm",
                    "default": 1200, "min": 400, "max": 3000}],
        "forms": [{"name": "Top", "extrude": {"rect": ["0", "0", "Width", "400mm"]},
                   "z": ["400mm", "450mm"]}],
        "tests": [{"Width": 800}]});
    agent(c, "define_family", json!({"title": "Bench", "family": def}));
    assert!(c.hot_of(ACTOR), "the copy still holds the queued family");
    let text = "family AiBench
category furniture
param Width length type 1200mm
type \"B\" Width=1200mm
extrude Top rect(0, 0, Width, 400mm) z(0, 40mm)
";
    let reply = agent(c, "family_draft", json!({ "text": text }));
    assert_eq!(reply["status"], "pending_user", "{reply}");
    assert_eq!(card_of(c).ops.len(), 1, "the queued family stays in the draft");
}

#[test]
fn a_slow_card_is_left_out_for_four_times_what_it_cost() {
    let mut run = rig();
    let c = run.core_mut();
    wall(c, 1);
    let ago = |ms| Instant::now().checked_sub(Duration::from_millis(ms));
    c.drafts.view_cost = Duration::from_millis(250);
    c.drafts.last_view = ago(150);
    wall(c, 2);
    assert_eq!(c.drafts.view_late, [ACTOR], "150 ms is inside the gap of a 250 ms card");
    c.drafts.view_cost = Duration::ZERO;
    c.drafts.last_view = ago(300);
    wall(c, 3);
    assert!(c.drafts.view_late.is_empty(), "a cheap card keeps the 100 ms gap");
    assert_eq!(card_of(c).ops.len(), 3);
}

/// The IFC export of an agent answers with what the file lacks.
#[test]
fn an_ifc_export_names_what_the_file_lacks() {
    use ddc_model::{Form, LayerSpec, MassSpec};
    let mut ed = crate::editor::Editor::new_in_memory().unwrap();
    let m = &mut ed.model;
    let level = m.add_level("Cut", 0.0).unwrap();
    let slab_type = m.add_slab_type("Cut", &[LayerSpec { material: "concrete".into(), thickness: 0.2 }]).unwrap();
    let ring = vec![(0.0, 0.0), (10.0, 0.0), (10.0, 6.0), (0.0, 6.0)];
    // a cut of a wall goes to the file as an opening; a cut of a roof is the one the file still lacks
    let kind = ddc_model::RoofKind::Footprint { ring, slopes: vec![Some(30.0), None, Some(30.0), None], mansard: None };
    let r = m.add_roof(&ddc_model::RoofSpec { level, slab_type, offset: 3.0, overhang: 0.3, fascia: 0.0, kind }).unwrap();
    let form = Form::Cuboid { lo: (2.0, 2.0, -1.0), hi: (3.0, 4.0, 9.0) };
    let h = m.add_mass(&MassSpec { level, name: "Hole".into(), void: true, inplace: false, form }).unwrap();
    m.join_geometry(("mass", h), ("roof", r)).unwrap();

    let dir = std::env::temp_dir().join(format!("ddc-agent-ifc-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let mut run = PureRun::of_editor(&ed, "agent-ifc");
    let c = run.core_mut();
    std::fs::write(dir.join("p.ddc"), "").unwrap();
    c.live_file = Some(dir.join("p.ddc"));
    let out = agent(c, mcp_tools::EXPORT_IFC, json!({"file": "p.ifc"}));
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(out["status"], "exported", "{out}");
    let named = out["warnings"].as_array().is_some_and(|w| w.iter().any(|x| x.to_string().contains("the cut by a joined element")));
    assert!(named, "{out}");
}

#[test]
fn a_file_that_was_not_written_is_an_error_to_the_agent() {
    let dir = std::env::temp_dir().join(format!("ddc-agent-refused-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("p.exports")).unwrap();
    std::fs::write(dir.join("p.exports").join("there.ifc"), b"kept").unwrap();
    let mut run = rig();
    let c = run.core_mut();
    let call = |c: &mut Core, name: &str, args: J| c.agent_outcome(name, &args, ACTOR, Caller::Agent);
    let mut said = vec![
        call(c, mcp_tools::SAVE_PROJECT, json!({})),
        call(c, mcp_tools::EXPORT_IFC, json!({"file": "a.ifc"})),
        call(c, mcp_tools::EXPORT_ENERGY, json!({"file": "a.idf"})),
    ];
    std::fs::write(dir.join("p.ddc"), "").unwrap();
    c.live_file = Some(dir.join("p.ddc"));
    said.push(call(c, mcp_tools::EXPORT_IFC, json!({"file": "there.ifc"})));
    said.push(call(c, mcp_tools::EXPORT_IFC, json!({"file": "../out.ifc"})));
    for out in &said {
        assert!(out.is_error, "{}", out.text);
        let v: J = serde_json::from_str(&out.text).expect("a JSON reply");
        assert_eq!((v["status"].as_str(), v["code"].as_str()), (Some("refused"), Some("not_allowed")), "{v}");
    }
    wall(c, 0);
    let page = agent(c, mcp_tools::JOURNAL_READ, json!({"limit": 1}));
    assert!(page["total_after"].as_i64() >= Some(0), "{page}");
    let _ = std::fs::remove_dir_all(&dir);
}


#[test]
fn a_written_length_is_answered_with_its_unit_in_both_unit_systems() {
    use crate::units::Units;
    for (units, read, warned) in [(Units::Metric, "0.005 m, was 3 m", true), (Units::Imperial, "0.127 m, was 3 m", false)] {
        let mut run = rig();
        let c = run.core_mut();
        c.ed.tool.units = units;
        wall(c, 0);
        agent(c, "add_param", json!({"title": "P", "name": "Clear", "ptype": "length", "cats": ["wall"]}));
        // a write is answered as the queued draft; the tool's own reply is its "result"
        let set = |c: &mut Core, set: J| -> J {
            let queued = agent(c, "update_elements", json!({"title": "S", "target": {"refs": ["wall:1"]}, "set": set}));
            serde_json::from_str(queued["result"].as_str().unwrap_or_default()).expect("the tool's reply")
        };
        let out = set(c, json!({"height": "5"}));
        assert_eq!(out["lengths"]["height"], read, "{out}");
        assert_eq!(out["warnings"].is_array(), warned, "{out}");
        // a project parameter: a bare number is metres in both, and a unit is read
        for (value, metres) in [(json!(2), "2 m"), (json!("3"), "3 m, was 2 m"), (json!("250 mm"), "0.25 m, was 3 m")] {
            let out = set(c, json!({"Clear": value}));
            assert_eq!(out["lengths"]["Clear"], metres, "{out}");
        }
    }
}

#[test]
fn a_call_its_client_cancelled_leaves_the_draft_as_it_was() {
    let mut run = rig();
    let c = run.core_mut();
    wall(c, 1);
    let (tx, rx) = std::sync::mpsc::channel();
    let args = json!({"title": "Wall 3", "cat": "wall", "items": [{"a": [0, 3], "b": [5, 3]}]});
    let call = ddc_ai::mcp::McpCall::new("t", "create_elements", args, tx);
    call.gate.cancel.cancel();
    c.on_mcp(call, false, 0);
    let out = rx.recv().unwrap();
    assert!(out.is_error && out.text.contains("cancelled"), "{}", out.text);
    assert_eq!(c.drafts.open[ACTOR].plan.items.len(), 1);
    // the note is put on by the path a client's call takes, which `agent` goes past
    let (tx, rx) = std::sync::mpsc::channel();
    c.on_mcp(ddc_ai::mcp::McpCall::new("t", "draft_status", json!({}), tx), false, 0);
    let status: J = serde_json::from_str(&rx.recv().unwrap().text).unwrap();
    assert!(status["cancelled_call"].as_str().is_some_and(|s| s.starts_with("create_elements")), "{status}");
}

#[test]
fn a_cancelled_call_that_removes_items_puts_them_back() {
    let mut run = rig();
    let c = run.core_mut();
    wall(c, 1);
    wall(c, 2);
    let (tx, rx) = std::sync::mpsc::channel();
    let call = ddc_ai::mcp::McpCall::new("t", "discard_draft", json!({}), tx);
    call.gate.cancel.cancel();
    c.on_mcp(call, false, 0);
    assert!(rx.recv().unwrap().text.contains("cancelled"));
    assert_eq!(c.drafts.open[ACTOR].plan.items.len(), 2);
}

/// A call over connection `id`, which opened after every other one that has ended.
fn over(c: &mut Core, id: u64, open: &[u64], name: &str, args: J) -> ToolOutcome {
    over_beside(c, id, open, &[], name, args)
}

/// A call as it comes from client `t` over connection `id` while `open` are connected and
/// `beside` were when it opened.
fn over_beside(c: &mut Core, id: u64, open: &[u64], beside: &[u64], name: &str, args: J) -> ToolOutcome {
    let (tx, rx) = std::sync::mpsc::channel();
    let mut call = ddc_ai::mcp::McpCall::new("t", name, args, tx);
    call.conn = Some(ddc_ai::mcp::Conn { id, open: open.to_vec(), beside: beside.to_vec() });
    c.on_mcp(call, false, 0);
    rx.recv().unwrap()
}

fn wall_over(c: &mut Core, id: u64, open: &[u64], y: u32) {
    let item = json!({"a": [0, y], "b": [5, y]});
    let out = over(c, id, open, "create_elements", json!({"title": format!("Wall {y}"), "cat": "wall", "items": [item]}));
    assert!(!out.is_error, "{}", out.text);
}

fn status_over(c: &mut Core, id: u64, open: &[u64], args: J) -> J {
    let out = over(c, id, open, "draft_status", args);
    assert!(!out.is_error, "{}", out.text);
    serde_json::from_str(&out.text).unwrap()
}

#[test]
fn two_connections_of_one_name_have_a_draft_each() {
    let mut run = rig();
    let c = run.core_mut();
    let both = [1, 2];
    wall_over(c, 1, &both, 1);
    assert!(!over(c, 2, &both, "changeset_begin", json!({})).is_error);
    wall_over(c, 1, &both, 2);
    let st = status_over(c, 2, &both, json!({}));
    assert!(st["draft"].is_null() && st["other_drafts"][0]["connection"] == "at work", "{st}");
    let handle = st["changeset"].clone();
    assert!(!over(c, 2, &both, "changeset_abort", json!({"changeset": handle})).is_error);
    wall_over(c, 2, &both, 3);
    assert!(!over(c, 2, &both, "discard_draft", json!({})).is_error);
    let st = status_over(c, 1, &both, json!({}));
    assert_eq!((st["ops_total"].as_u64(), st["ops"].as_array().map(Vec::len)), (Some(2), Some(2)), "{st}");
    assert_eq!(c.drafts.open.keys().collect::<Vec<_>>(), [ACTOR]);
}

#[test]
fn a_client_that_comes_back_finds_the_one_draft_it_left() {
    let mut run = rig();
    let c = run.core_mut();
    wall_over(c, 1, &[1], 1);
    let st = status_over(c, 2, &[2], json!({}));
    assert_eq!((st["draft"].as_u64(), st["ops_total"].as_u64()), (Some(1), Some(1)), "{st}");
    wall_over(c, 2, &[2], 2);
    assert_eq!(c.drafts.open[ACTOR].plan.items.len(), 2);
}

#[test]
fn a_connection_opened_beside_another_takes_its_draft_only_by_number() {
    let mut run = rig();
    let c = run.core_mut();
    wall_over(c, 1, &[1], 1);
    // 2 opened while 1 was at work, and calls for the first time after 1 ended
    let mut ask = |args: J| {
        let out = over_beside(c, 2, &[2], &[1], "draft_status", args);
        assert!(!out.is_error, "{}", out.text);
        serde_json::from_str::<J>(&out.text).unwrap()
    };
    let st = ask(json!({}));
    assert!(st["draft"].is_null() && st["other_drafts"][0]["connection"] == "ended", "{st}");
    let st = ask(json!({"resume": 1}));
    assert_eq!((st["draft"].as_u64(), st["ops_total"].as_u64()), (Some(1), Some(1)), "{st}");
}

#[test]
fn several_left_drafts_are_named_and_taken_by_number() {
    let mut run = rig();
    let c = run.core_mut();
    wall_over(c, 1, &[1, 2], 1);
    wall_over(c, 2, &[1, 2], 2);
    let st = status_over(c, 3, &[3], json!({}));
    assert!(st["draft"].is_null(), "no guess: {st}");
    let numbers: Vec<u64> = st["other_drafts"].as_array().unwrap().iter().filter_map(|l| l["draft"].as_u64()).collect();
    assert_eq!(numbers, [1, 2], "{st}");
    over(c, 3, &[3], "discard_draft", json!({}));
    assert_eq!(c.drafts.open.len(), 2, "a client drops only its own draft");
    assert!(over(c, 3, &[3], "draft_status", json!({"resume": 99})).is_error);
    let st = status_over(c, 3, &[3], json!({"resume": 2}));
    assert_eq!(st["draft"], 2, "{st}");
    assert_eq!(st["other_drafts"].as_array().map(Vec::len), Some(1), "{st}");
    let out = over(c, 3, &[3], "draft_status", json!({"resume": 1}));
    assert!(out.is_error && out.text.contains("discard_draft"), "{}", out.text);
}

#[test]
fn a_silent_connection_keeps_its_draft_until_it_is_taken_by_number() {
    let mut run = rig();
    let c = run.core_mut();
    let both = [1, 2];
    wall_over(c, 1, &both, 1);
    let out = over(c, 2, &both, "draft_status", json!({"resume": 1}));
    assert!(out.is_error && out.text.contains("at work"), "{}", out.text);
    c.drafts.silent = Some(Duration::ZERO);
    let st = status_over(c, 2, &both, json!({}));
    assert!(st["draft"].is_null() && st["other_drafts"][0]["connection"] == "silent", "{st}");
    assert_eq!(status_over(c, 2, &both, json!({"resume": 1}))["draft"], 1);
    let st = status_over(c, 1, &both, json!({}));
    assert_eq!(st["last"], json!({"draft": 1, "state": "taken_over"}), "{st}");
}

#[test]
fn a_long_list_of_operations_is_cut_with_its_count() {
    let op = |item: u32| AgentOp {
        item,
        title: "t".into(),
        checked: true,
        conflict: (item == 7).then(|| "gone".to_string()),
        created: 1,
        changed: 0,
        deleted: 0,
    };
    let ops: Vec<AgentOp> = (1..=OPS_SHOWN as u32 + 30).map(op).collect();
    let (shown, left) = ops_shown(&ops);
    assert_eq!((shown.len(), shown[0]["item"].as_u64()), (OPS_SHOWN, Some(31)), "the newest stay");
    assert_eq!(left, Some(json!({"older": 30, "items_with_conflict": [7]})));
    assert_eq!(ops_shown(&ops[..OPS_SHOWN]).1, None);
}

#[test]
fn a_borrowed_name_inside_a_group_is_taken_and_said() {
    let mut run = rig();
    let c = run.core_mut();
    let begun = agent(c, mcp_tools::CHANGESET_BEGIN, json!({}));
    let handle = begun[mcp_tools::HANDLE_ARG].clone();
    let item = json!({"a": [0, 0], "b": [5, 0]});
    let args = json!({"title": "Wall", "category": "wall", "items": [item], "changeset": handle});
    let out = agent(c, "create_elements", args);
    assert!(out.to_string().contains("`category` read as `cat`"), "{out}");
}
