// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The assistant's tools called from a `--ui-shot` script, so that a picture shows what a call
//! builds and what it gives the assistant to look at. No model is asked.
use super::attach::{self, AttachData};
use super::session::pure_exec::PureRun;
use crate::editor::Editor;
use ddc_model::{SrcKind, ValueSrc};
use std::path::Path;
use std::sync::Arc;

#[derive(Default)]
pub(crate) struct Calls {
    files: Vec<Arc<AttachData>>,
    pictures: Vec<ddc_ai::ImageData>,
}

impl Calls {
    pub(crate) fn attach(&mut self, p: &Path) -> Result<(), String> {
        let bytes = std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?;
        let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("file");
        let id = self.files.len() as u32 + 1;
        self.files.push(Arc::new(attach::from_bytes(name, bytes, id)?));
        Ok(())
    }

    /// `NAME {JSON}`: the call, then what the card's Apply would do.
    pub(crate) fn call(&mut self, ed: &mut Editor, line: &str) -> Result<(), String> {
        let (name, args) = line.split_once(' ').ok_or("ai-tool NAME {JSON}")?;
        let args = serde_json::from_str(args).map_err(|e| format!("{name}: {e}"))?;
        let mut run = PureRun::of_editor(ed, "shot");
        run.core_mut().attachments = self.files.clone();
        run.core_mut().images = true;
        run.core_mut().allow_snapshots.store(true, std::sync::atomic::Ordering::Relaxed);
        let o = run.call(name, &args);
        println!("{name}: {}", o.text);
        if o.is_error {
            return Err(format!("{name}: {}", o.text));
        }
        self.pictures = o.images;
        if !run.compiled().steps.is_empty() {
            run.apply(ed, &ValueSrc::new(SrcKind::Ai, 0)).map_err(|e| format!("{name}: {e:?}"))?;
        }
        super::headless::store_placed(ed, &run.placed())?;
        super::headless::store_drafted(ed, &run.compiled().steps)
    }

    pub(crate) fn save_picture(&self, n: &str, to: &Path) -> Result<(), String> {
        let n: usize = if n.is_empty() { 1 } else { n.parse().map_err(|_| "shot FILE ai [N]")? };
        let picture = n.checked_sub(1).and_then(|k| self.pictures.get(k));
        let picture = picture.ok_or_else(|| format!("the last call returned {} pictures", self.pictures.len()))?;
        std::fs::write(to, picture.bytes.as_slice()).map_err(|e| format!("{}: {e}", to.display()))
    }
}
