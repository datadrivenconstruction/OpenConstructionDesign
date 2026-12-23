// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The assistant's draft kept on disk with the project, so that an exit, a crash or a stopped
//! turn never loses it: `<stem>.options/ai-draft.ddc` is a copy of the project with the draft as
//! one journal step, so the merge window can take it in later (one undo step, conflicts shown).
//! `ai-draft.json` next to it says what it holds. Discard moves both to `_archive`.

use super::exec;
use super::options_keep::{archive_copy, options_dir};
use super::plan::CompiledPlan;
use serde_json::{json, Value as J};
use std::fs;
use std::path::{Path, PathBuf};
use web_time::{SystemTime, UNIX_EPOCH};

const FILE: &str = "ai-draft.ddc";
const META: &str = "ai-draft.json";
const TMP: &str = "ai-draft.part.ddc";

/// What a kept draft holds, for the card that offers it back.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Meta {
    /// Plan items (ticked) and elements the draft creates, changes or deletes.
    pub items: usize,
    pub elements: usize,
    /// The limit the turn stopped at (`Limits`' name), when the draft is not whole.
    pub stopped: Option<String>,
    /// The person's request the draft answers, cut to a line.
    pub request: String,
    pub saved_ms: u64,
}

impl Meta {
    fn to_json(&self) -> J {
        json!({
            "items": self.items, "elements": self.elements, "stopped": self.stopped,
            "request": self.request, "saved_ms": self.saved_ms,
        })
    }

    fn from_json(v: &J) -> Option<Meta> {
        Some(Meta {
            items: v["items"].as_u64()? as usize,
            elements: v["elements"].as_u64().unwrap_or(0) as usize,
            stopped: v["stopped"].as_str().map(str::to_string),
            request: v["request"].as_str().unwrap_or_default().to_string(),
            saved_ms: v["saved_ms"].as_u64().unwrap_or(0),
        })
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// The kept draft file of `project`.
pub fn file_of(project: &Path) -> PathBuf {
    options_dir(project).join(FILE)
}

fn meta_of(project: &Path) -> PathBuf {
    options_dir(project).join(META)
}

/// The draft kept for `project`, if there is a whole one (file and description).
pub fn find(project: &Path) -> Option<(PathBuf, Meta)> {
    let file = file_of(project);
    if !file.is_file() {
        return None;
    }
    let text = fs::read_to_string(meta_of(project)).ok()?;
    let meta = Meta::from_json(&serde_json::from_str(&text).ok()?)?;
    Some((file, meta))
}

/// Copies the project as it is now (`base`, already written by the caller with
/// `Model::snapshot_to` at the plan's base) into the kept file with `plan` on it as one journal
/// step. Runs off the UI thread; the file appears whole or not at all.
pub fn write(
    project: &Path,
    base: &Path,
    plan: &CompiledPlan,
    meta: &Meta,
) -> Result<PathBuf, String> {
    let dir = options_dir(project);
    fs::create_dir_all(&dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let tmp = dir.join(TMP);
    let _ = fs::remove_file(&tmp);
    fs::copy(base, &tmp).map_err(|e| format!("cannot copy the project: {e}"))?;
    let res = (|| {
        let mut ed = crate::editor::Editor::new_in_memory().map_err(|e| e.to_string())?;
        ed.replace_model(
            ddc_model::Model::open(&tmp.to_string_lossy()).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        // the copy has its own change counter: the steps are pinned to it, not to the live one
        let here = CompiledPlan {
            base_head: ed.model.change_head(),
            steps: plan.steps.clone(),
        };
        exec::apply(&mut ed, &here).map_err(|e| e.to_string())?;
        Ok::<(), String>(())
    })();
    if let Err(e) = res {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    let file = dir.join(FILE);
    let _ = fs::remove_file(&file);
    fs::rename(&tmp, &file).map_err(|e| format!("cannot keep the draft: {e}"))?;
    fs::write(meta_of(project), meta.to_json().to_string())
        .map_err(|e| format!("cannot keep the draft: {e}"))?;
    Ok(file)
}

/// The drafts of sessions of `project` that ended without closing (a crash, an abort on a
/// failed allocation, a killed process): the newest becomes the kept draft, offered back like
/// any other; an older kept one and the rest go to `_archive`. Reads whole copies, so it runs
/// off the UI thread. `true` when a draft was given back.
pub fn rescue(project: &Path) -> Result<bool, String> {
    let into = options_dir(project);
    let found = ddc_model::rescue_drafts(&ddc_model::temp_dir(), project, &into);
    // files an earlier call wrote but could not finish with are offered again, not left behind
    let mut got = ddc_model::rescued_leftovers(&into);
    got.retain(|g| !found.iter().any(|f| f.file == g.file));
    got.extend(found);
    let Some(last) = got.pop() else {
        return Ok(false);
    };
    for older in &got {
        archive_copy(&older.file)?;
        ddc_model::forget_rescued(&older.file);
    }
    // a draft kept after the crashed copy was last written is the newer one: it stays
    if find(project).is_some_and(|(_, kept)| kept.saved_ms >= last.modified_ms) {
        archive_copy(&last.file)?;
        ddc_model::forget_rescued(&last.file);
        return Ok(false);
    }
    archive_copy(&file_of(project))?;
    archive_copy(&meta_of(project))?;
    let file = file_of(project);
    fs::rename(&last.file, &file).map_err(|e| format!("cannot keep the draft: {e}"))?;
    ddc_model::forget_rescued(&last.file);
    // the plan's items lived in the lost session: the changed elements stand for them
    let meta = Meta {
        items: last.elements,
        elements: last.elements,
        stopped: None,
        request: String::new(),
        saved_ms: now_ms(),
    };
    fs::write(meta_of(project), meta.to_json().to_string())
        .map_err(|e| format!("cannot keep the draft: {e}"))?;
    Ok(true)
}

/// The draft was applied: nothing is left to keep.
pub fn drop_applied(project: &Path) {
    let _ = fs::remove_file(file_of(project));
    let _ = fs::remove_file(meta_of(project));
}

/// The person discarded the kept draft: it goes to `_archive`, never removed.
pub fn discard(project: &Path) -> Result<Option<PathBuf>, String> {
    let moved = archive_copy(&file_of(project))?;
    archive_copy(&meta_of(project))?;
    Ok(moved)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai::exec::ModelStep;
    use crate::editor::Editor;
    use ddc_model::WallSpec;
    use std::sync::Arc;

    fn spec(ed: &Editor, x: f64) -> WallSpec {
        WallSpec {
            a: (x, 0.0),
            b: (x + 4.0, 0.0),
            level: ed.level,
            base_offset: 0.0,
            height: 3.0,
            wall_type: ed.types[0].id,
            offset0: None,
        }
    }

    fn walls(m: &ddc_model::Model) -> i64 {
        m.sql()
            .query_row("SELECT count(*) FROM wall", [], |r| r.get(0))
            .unwrap()
    }

    /// A project on disk with one wall, and a draft of two more walls.
    fn project(tag: &str) -> (PathBuf, PathBuf, CompiledPlan) {
        let dir = std::env::temp_dir().join(format!("ddc-keep-{}-{tag}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let mut live = Editor::new_in_memory().unwrap();
        let first = [spec(&live, 0.0)];
        live.model.add_walls(&first).unwrap();
        live.reload().unwrap();
        let file = dir.join("house.ddc");
        live.model.snapshot_to(&file).unwrap();
        let plan = CompiledPlan {
            base_head: live.model.change_head(),
            steps: Arc::new(vec![ModelStep::Walls {
                specs: vec![spec(&live, 5.0), spec(&live, 10.0)],
                expect: vec![],
            }]),
        };
        (dir, file, plan)
    }

    #[test]
    fn a_draft_survives_as_a_file_with_its_steps_and_the_project_is_untouched() {
        let (dir, file, mut plan) = project("keep");
        // the steps as the worker fills them on its own copy: the ids they create are known
        let work = dir.join("work.ddc");
        fs::copy(&file, &work).unwrap();
        let mut scratch = ddc_model::Model::open(&work.to_string_lossy()).unwrap();
        let mut steps = (*plan.steps).clone();
        for s in &mut steps {
            exec::fill(&mut scratch, s).unwrap();
        }
        drop(scratch);
        plan.steps = Arc::new(steps);
        let base = dir.join("base.ddc");
        fs::copy(&file, &base).unwrap();
        let meta = Meta {
            items: 1,
            elements: 2,
            stopped: Some("tool_calls".into()),
            request: "two walls".into(),
            saved_ms: 7,
        };
        let kept = write(&file, &base, &plan, &meta).unwrap();
        assert_eq!(kept, file_of(&file));
        let copy = ddc_model::Model::open(&kept.to_string_lossy()).unwrap();
        assert_eq!(walls(&copy), 3, "the draft's walls are in the kept copy");
        assert!(
            copy.op_top().unwrap() > 0,
            "the draft is a journal step the merge can take in"
        );
        let proj = ddc_model::Model::open(&file.to_string_lossy()).unwrap();
        assert_eq!(walls(&proj), 1, "the project itself is not changed");
        drop((copy, proj));
        assert_eq!(
            find(&file),
            Some((kept.clone(), meta)),
            "reopened, the draft and its description are found"
        );
        let moved = discard(&file).unwrap().expect("the copy is archived");
        assert!(
            moved.is_file() && !kept.exists() && find(&file).is_none(),
            "discard archives, never deletes"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    /// A turn that aborts (16 GiB allocation, #65) never reaches `write`: its work copy is all
    /// that is left. The next open of the project offers it back as the kept draft.
    #[test]
    fn the_work_copy_of_a_crashed_turn_comes_back_as_the_kept_draft() {
        let (dir, file, _) = project("crash");
        let old = Meta {
            items: 1,
            elements: 1,
            stopped: None,
            request: "older".into(),
            saved_ms: 1,
        };
        fs::create_dir_all(options_dir(&file)).unwrap();
        fs::copy(&file, file_of(&file)).unwrap();
        fs::write(meta_of(&file), old.to_json().to_string()).unwrap();
        // the folder a crashed session leaves: copies, its project noted, the lock free
        let copies =
            ddc_model::temp_dir().join(format!("ddc-ai-{}-keeptest-crash", std::process::id()));
        let _ = fs::remove_dir_all(&copies);
        fs::create_dir_all(&copies).unwrap();
        drop(rusqlite::Connection::open(copies.join("lock.db")).unwrap());
        fs::copy(&file, copies.join("base.db")).unwrap();
        fs::copy(&file, copies.join("work.db")).unwrap();
        fs::write(copies.join("source.txt"), file.to_string_lossy().as_bytes()).unwrap();
        let mut work = ddc_model::Model::open(&copies.join("work.db").to_string_lossy()).unwrap();
        let ed = Editor::new_in_memory().unwrap();
        work.add_walls(&[spec(&ed, 20.0), spec(&ed, 30.0)]).unwrap();
        drop(work);

        assert_eq!(rescue(&file), Ok(true));
        let (kept, meta) = find(&file).expect("the crashed turn's draft is offered");
        assert_eq!(meta.elements, 2, "two walls: {meta:?}");
        assert_eq!(meta.stopped, None);
        let copy = ddc_model::Model::open(&kept.to_string_lossy()).expect("it opens as a project");
        assert_eq!(walls(&copy), 3, "the project's wall and the turn's two");
        drop(copy);
        let archived = fs::read_dir(crate::ai::options_keep::archive_dir(&options_dir(&file)))
            .unwrap()
            .count();
        assert!(
            archived >= 2,
            "the older kept draft and its description are archived, not lost"
        );
        assert!(
            !copies.exists(),
            "the crashed session's folder is gone once given back"
        );
        assert_eq!(rescue(&file), Ok(false), "given back once");
        let _ = fs::remove_dir_all(&dir);
    }

    /// An older crashed copy never takes the place of a draft kept after it.
    #[test]
    fn an_older_crashed_copy_never_replaces_a_newer_kept_draft() {
        let (dir, file, _) = project("newer");
        let newer = Meta {
            items: 3,
            elements: 3,
            stopped: None,
            request: "newer".into(),
            saved_ms: now_ms() + 60_000,
        };
        fs::create_dir_all(options_dir(&file)).unwrap();
        fs::copy(&file, file_of(&file)).unwrap();
        fs::write(meta_of(&file), newer.to_json().to_string()).unwrap();
        let copies =
            ddc_model::temp_dir().join(format!("ddc-ai-{}-keeptest-newer", std::process::id()));
        let _ = fs::remove_dir_all(&copies);
        fs::create_dir_all(&copies).unwrap();
        drop(rusqlite::Connection::open(copies.join("lock.db")).unwrap());
        fs::copy(&file, copies.join("base.db")).unwrap();
        fs::copy(&file, copies.join("work.db")).unwrap();
        fs::write(copies.join("source.txt"), file.to_string_lossy().as_bytes()).unwrap();
        let mut work = ddc_model::Model::open(&copies.join("work.db").to_string_lossy()).unwrap();
        let ed = Editor::new_in_memory().unwrap();
        work.add_walls(&[spec(&ed, 20.0)]).unwrap();
        drop(work);

        assert_eq!(rescue(&file), Ok(false), "nothing newer to offer");
        let (_, meta) = find(&file).expect("the kept draft stays");
        assert_eq!(meta, newer, "the newer kept draft is untouched");
        assert!(!copies.exists(), "the crashed folder is consumed");
        let archived = fs::read_dir(crate::ai::options_keep::archive_dir(&options_dir(&file)))
            .unwrap()
            .count();
        assert_eq!(
            archived, 1,
            "the older crashed copy is what goes to _archive"
        );
        assert_eq!(rescue(&file), Ok(false));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn no_kept_draft_is_none_and_an_applied_one_is_gone() {
        let (dir, file, _) = project("none");
        assert!(find(&file).is_none());
        fs::create_dir_all(options_dir(&file)).unwrap();
        fs::write(file_of(&file), b"x").unwrap();
        assert!(
            find(&file).is_none(),
            "a file without its description is not offered"
        );
        fs::write(
            meta_of(&file),
            Meta {
                items: 2,
                ..Meta::default()
            }
            .to_json()
            .to_string(),
        )
        .unwrap();
        assert_eq!(find(&file).map(|f| f.1.items), Some(2));
        drop_applied(&file);
        assert!(find(&file).is_none());
        let _ = fs::remove_dir_all(&dir);
    }

    /// A rescued file whose hand-over failed halfway is offered on the next open, not left behind.
    #[test]
    fn a_rescued_file_left_by_a_failed_hand_over_is_offered_again() {
        let (dir, file, _) = project("leftover");
        fs::create_dir_all(options_dir(&file)).unwrap();
        let left = options_dir(&file).join(format!("{}x.ddc", ddc_model::RESCUED_PREFIX));
        fs::copy(&file, &left).unwrap();
        fs::write(
            options_dir(&file).join(format!("{}x.ddc.n", ddc_model::RESCUED_PREFIX)),
            "4",
        )
        .unwrap();
        assert_eq!(rescue(&file), Ok(true));
        let (kept, meta) = find(&file).expect("offered");
        assert!(kept.is_file() && !left.exists(), "taken over");
        assert_eq!(meta.elements, 4, "{meta:?}");
        assert!(!options_dir(&file)
            .join(format!("{}x.ddc.n", ddc_model::RESCUED_PREFIX))
            .exists());
        let _ = fs::remove_dir_all(&dir);
    }
}
