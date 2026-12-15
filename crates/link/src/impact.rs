// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc-impact/1` (contract `schemas/impact.schema.json`): what a revision does to the estimate in
//! the ERP. The editor only shows it; prices and positions stay in the ERP.

use serde::Deserialize;

use crate::LinkError;

/// Elements of the model a position gains or loses with the revision, by element key.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct ImpactElements {
    pub added: Vec<String>,
    pub removed: Vec<String>,
}

/// One estimate position the revision touches. Numbers are decimals as the ERP wrote them.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ImpactRow {
    pub label: String,
    pub cost_group: String,
    pub unit: String,
    #[serde(default)]
    pub ordinal: Option<String>,
    pub new_position: bool,
    pub current_quantity: String,
    pub new_quantity: String,
    pub quantity_delta: String,
    pub unit_rate: String,
    pub cost_delta: String,
    pub flags: Vec<String>,
    pub elements: ImpactElements,
}

impl ImpactRow {
    /// The ERP has no price for this position yet.
    pub fn unpriced(&self) -> bool {
        self.flags.iter().any(|f| f == "unpriced" || f == "rate_missing" || f == "no_match")
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ImpactTotals {
    pub current: String,
    pub after: String,
    pub delta: String,
    pub unpriced_positions: u32,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Impact {
    pub schema: String,
    pub revision_id: String,
    /// False: the project has no estimate yet; then there are no rows and no totals.
    pub estimate: bool,
    pub rows: Vec<ImpactRow>,
    #[serde(default)]
    pub totals: Option<ImpactTotals>,
}

impl Impact {
    pub(crate) fn check(self, revision_id: &str) -> Result<Self, LinkError> {
        if self.schema != "ddc-impact/1" {
            let s: String = self.schema.chars().take(40).collect();
            return Err(LinkError::Protocol(format!("impact schema '{s}'")));
        }
        if self.revision_id != revision_id {
            return Err(LinkError::Protocol("the impact is for another revision".into()));
        }
        if self.estimate && self.totals.is_none() {
            return Err(LinkError::Protocol("the impact has an estimate but no totals".into()));
        }
        Ok(self)
    }
}
