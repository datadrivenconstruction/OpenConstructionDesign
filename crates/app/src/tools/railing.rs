// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Railing (RL): path sketch (Enter) or "Pick host": click a stair, a ramp or a floor edge.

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

/// How far from a floor edge a click still picks it, m.
const EDGE_REACH: f64 = 0.3;

pub fn pick(ed: &Editor, a: &Active, p: V2) -> Result<Rec, String> {
    let (level, height) = (a.level, a.opts.height);
    let host = match ed.tool.layer.stair_at(p) {
        Some(stair) => RailingHost::Stair { stair, side: 0 },
        None => ed
            .model
            .railing_host_at(level, (p.x, p.y), EDGE_REACH)
            .map_err(|e| e.to_string())?
            .map(RailingHost::Edge)
            .ok_or_else(|| a.t("tool.err.no_host"))?,
    };
    Ok(Rec::new("railing", move |m| {
        let mut tpl = m.country_railing(level, host.clone());
        tpl.height = height;
        match &host {
            RailingHost::Stair { stair, .. } => {
                m.add_side_railings("stair", *stair, &tpl)?;
            }
            RailingHost::Edge(h) if h.span.is_none() => {
                m.add_side_railings(h.kind, h.id, &tpl)?;
            }
            _ => {
                m.add_railing(&tpl)?;
            }
        }
        Ok(1)
    }))
}
