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
    use ddc_model::{Form, LayerSpec, MassSpec, WallSpec};
    let mut ed = crate::editor::Editor::new_in_memory().unwrap();
    let m = &mut ed.model;
    let level = m.add_level("Cut", 0.0).unwrap();
    let wall_type = m.add_wall_type("Cut", &[LayerSpec { material: "concrete".into(), thickness: 0.3 }]).unwrap();
    let w = m
        .add_wall(&WallSpec { a: (0.0, 3.0), b: (10.0, 3.0), level, base_offset: 0.0, height: 3.0, wall_type, offset0: None })
        .unwrap();
    let form = Form::Cuboid { lo: (2.0, 2.0, -1.0), hi: (3.0, 4.0, 2.0) };
    let h = m.add_mass(&MassSpec { level, name: "Hole".into(), void: true, inplace: false, form }).unwrap();
    m.join_geometry(("mass", h), ("wall", w)).unwrap();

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
