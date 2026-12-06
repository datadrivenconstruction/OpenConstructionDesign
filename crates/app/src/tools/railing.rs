// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Railing (RL): path sketch (Enter) or "Pick host" — click a stair.

use super::{Active, Rec};
use crate::editor::Editor;
use ddc_geom::V2;
use ddc_model::RailingHost;

pub fn rec(a: &Active, pts: &[V2]) -> Result<Rec, String> {
    let path: Vec<_> = pts.iter().map(|p| (p.x, p.y, 0.0)).collect();
    let (level, height) = (a.level, a.opts.height);
    Ok(Rec::new("railing", move |m| {
        // the country's infill gap, as the AI's railing; the height is the tool's own field
        let mut s = m.country_railing(level, RailingHost::Path(path.clone()));
        s.height = height;
        m.add_railing(&s)?;
        Ok(1)
    }))
}

pub fn pick(ed: &Editor, a: &Active, p: V2) -> Result<Rec, String> {
    let stair = ed
        .tool
        .layer
        .stair_at(p)
        .ok_or_else(|| a.t("tool.err.no_host"))?;
    let (level, height) = (a.level, a.opts.height);
    Ok(Rec::new("railing", move |m| {
        let mut tpl = m.country_railing(level, RailingHost::Stair { stair, side: 0 });
        tpl.height = height;
        m.add_stair_railings(stair, &tpl)?;
        Ok(1)
    }))
}
