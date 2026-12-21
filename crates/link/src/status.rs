// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! `ddc-element-status/1` (contract `schemas/element-status.schema.json`): work status, dates and
//! cost of model elements as the ERP knows them. The editor only shows them (3D colours, element
//! card, 4D playback); schedules and prices are kept and changed in the ERP alone.

use std::collections::HashMap;

use serde::Deserialize;

use crate::LinkError;

pub const STATUS_SCHEMA: &str = "ddc-element-status/1";

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum WorkStatus {
    NotStarted,
    InProgress,
    Done,
    OnHold,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct Activity {
    pub id: String,
    pub name: String,
}

/// One element. Dates are `YYYY-MM-DD`, cost and progress decimal strings.
#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct ElementStatus {
    pub key: String,
    pub status: WorkStatus,
    #[serde(default)]
    pub progress: Option<String>,
    #[serde(default)]
    pub planned_start: Option<String>,
    #[serde(default)]
    pub planned_finish: Option<String>,
    #[serde(default)]
    pub actual_start: Option<String>,
    #[serde(default)]
    pub actual_finish: Option<String>,
    #[serde(default)]
    pub cost: Option<String>,
    #[serde(default)]
    pub activities: Vec<Activity>,
    #[serde(default)]
    pub url: Option<String>,
}

/// State of an element on a day in the 4D view.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BuildState {
    Future,
    UnderConstruction,
    Built,
    /// No dates in the ERP: the view shows the element as it is.
    Unknown,
}

impl ElementStatus {
    /// Cost as a number for colour scales; the text stays the value shown.
    pub fn cost_value(&self) -> Option<f64> {
        self.cost.as_deref()?.parse::<f64>().ok().filter(|x| x.is_finite()) // num-lint: decimal string of the ERP reply, invariant dot form
    }

    /// State on `day` (`YYYY-MM-DD`; ISO dates compare as text). Actual dates win over planned
    /// ones, so playback shows the plan where work has not been reported yet.
    pub fn state_on(&self, day: &str) -> BuildState {
        let start = self.actual_start.as_deref().or(self.planned_start.as_deref());
        let finish = self.actual_finish.as_deref().or(self.planned_finish.as_deref());
        match (start, finish) {
            (_, Some(f)) if f <= day => BuildState::Built,
            (Some(s), _) if s <= day => BuildState::UnderConstruction,
            (None, None) if self.status == WorkStatus::Done => BuildState::Built,
            (None, None) => BuildState::Unknown,
            _ => BuildState::Future,
        }
    }

    /// Full URL to open the element in the ERP web app, or `None` when the ERP gave no path or
    /// a path that would leave the ERP (scheme, host, `//`, `..`, `\`, control characters).
    pub fn open_url(&self, erp_base: &str) -> Option<String> {
        let p = self.url.as_deref()?;
        let safe = p.starts_with('/')
            && !p.starts_with("//")
            && !p.contains("..")
            && !p.contains('\\')
            && !p.contains("://")
            && !p.chars().any(|c| c.is_control() || c.is_whitespace());
        safe.then(|| format!("{}{p}", erp_base.trim_end_matches('/')))
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct StatusPage {
    pub schema: String,
    pub project_id: String,
    pub as_of: String,
    pub currency: String,
    #[serde(default)]
    pub schedule_start: Option<String>,
    pub items: Vec<ElementStatus>,
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
}

impl StatusPage {
    pub(crate) fn check(self, project_id: &str, offset: usize) -> Result<Self, LinkError> {
        if self.schema != STATUS_SCHEMA {
            let s: String = self.schema.chars().take(40).collect();
            return Err(LinkError::Protocol(format!("element status schema '{s}'")));
        }
        if self.project_id != project_id {
            return Err(LinkError::Protocol("the element status is for another project".into()));
        }
        if self.offset != offset || self.items.len() > self.limit.max(1) {
            return Err(LinkError::Protocol("the element status page does not match the request".into()));
        }
        Ok(self)
    }
}

/// All pages joined: one entry per element key (a key the ERP repeats keeps its last entry).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StatusBook {
    pub as_of: String,
    pub currency: String,
    pub schedule_start: Option<String>,
    pub by_key: HashMap<String, ElementStatus>,
}

impl StatusBook {
    pub fn get(&self, key: &str) -> Option<&ElementStatus> {
        self.by_key.get(key)
    }

    /// Lowest and highest cost, for the cost colour scale; `None` without any cost.
    pub fn cost_range(&self) -> Option<(f64, f64)> {
        self.by_key.values().filter_map(ElementStatus::cost_value).fold(None, |acc, c| match acc {
            None => Some((c, c)),
            Some((lo, hi)) => Some((lo.min(c), hi.max(c))),
        })
    }

    /// Earliest and latest date of the book, the range of the 4D slider.
    pub fn date_range(&self) -> Option<(String, String)> {
        let mut dates = self.by_key.values().flat_map(|e| {
            [&e.planned_start, &e.planned_finish, &e.actual_start, &e.actual_finish].into_iter().flatten().cloned()
        });
        let first = dates.next()?;
        Some(dates.fold((first.clone(), first), |(lo, hi), d| (lo.min(d.clone()), hi.max(d))))
    }
}
