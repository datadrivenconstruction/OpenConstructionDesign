// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Editor side of the ERP link: `ddc gen` (brief to model) and `ddc publish` (model to revision).
//! Nothing here runs unless a command asks for it; the editor does not depend on it.
//! `erp` + `panel`: the windowed editor's linked session and "Publish to ERP".
//! `gen` and `foundation` build without the `link` feature (the browser build generates too).

#[cfg(feature = "link")]
pub mod ask;
#[cfg(all(test, feature = "link"))]
pub(crate) mod ask_tests;
#[cfg(feature = "link")]
pub mod diff;
#[cfg(feature = "link")]
pub mod erp;
#[cfg(feature = "link")]
pub mod erp_status;
pub mod foundation;
pub mod gen;
#[cfg(feature = "link")]
pub mod last;
pub mod pick;
pub mod touch;
pub mod glb;
pub mod parts;
#[cfg(feature = "link")]
pub mod package;
#[cfg(feature = "link")]
pub mod panel;
#[cfg(feature = "link")]
pub mod publish;
#[cfg(feature = "link")]
pub mod queue;
pub mod qa;
#[cfg(all(test, feature = "link"))]
mod qty_kinds_tests;
