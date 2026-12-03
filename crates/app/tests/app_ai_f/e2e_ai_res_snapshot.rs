// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The picture tool is offered only while the person allows pictures of the model.

use crate::e2e_ai_common::*;
use ddc_ai::fake::{Script, ScriptedProvider};
use std::sync::atomic::Ordering;

#[test]
fn res_snapshot_tool_follows_the_persons_consent() {
    let mut ed = walls();
    let p = ScriptedProvider::new(vec![vec![Script::Text("ok".into())], vec![Script::Text("ok".into())]]);
    let mut c = cfg(p.clone());
    c.profile.images = true;
    let allow = c.allow_snapshots.clone();
    let mut s = start(&mut ed, c);
    turn(&mut s, &mut ed, "look", ddc_ai::Mode::Propose);
    allow.store(true, Ordering::Relaxed);
    turn(&mut s, &mut ed, "look", ddc_ai::Mode::Propose);
    let offered: Vec<bool> = p.requests().iter().map(|r| r.tools.iter().any(|t| t.name == "view_snapshot")).collect();
    assert_eq!(offered, [false, true]);
    assert!(p.requests()[0].tools.iter().any(|t| t.name == "render_plan"));
}
