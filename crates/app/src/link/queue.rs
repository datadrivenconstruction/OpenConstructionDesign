// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Offline queue: a revision package built while the ERP could not be reached waits in the work
//! folder (`queue/`) with the parent it was built on, and goes first at the next send. A queued
//! package whose parent is no longer the chain tip is a version conflict: it is kept, never sent
//! over a newer revision, and the person builds again from the current state.

use std::path::{Path, PathBuf};

use ddc_link::{Client, LinkError, RevisionView};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Queued {
    pub revision_id: String,
    /// Revision the package was built on; `None` for the first one.
    pub parent: Option<String>,
    /// Seconds since 1970, the order of sending.
    pub queued_at: i64,
}

/// What happened to the queue at a send.
#[derive(Debug)]
pub enum Drained {
    /// Every queued package was sent, in order (possibly none).
    Clear(Vec<RevisionView>),
    /// Still no connection: these were sent before it broke, the rest waits.
    Offline(Vec<RevisionView>, String),
    /// The ERP moved on since the package was built (another revision came first).
    Conflict(Vec<RevisionView>, Queued),
    Failed(Vec<RevisionView>, LinkError),
}

fn dir(work: &Path) -> PathBuf {
    work.join("queue")
}

/// Moves a built package into the queue. Fails only on the file system.
pub fn enqueue(work: &Path, package: &Path, q: &Queued) -> std::io::Result<PathBuf> {
    let d = dir(work);
    std::fs::create_dir_all(&d)?;
    let to = d.join(format!("{}.ddcrev", q.revision_id));
    if std::fs::rename(package, &to).is_err() {
        std::fs::copy(package, &to)?;
        let _ = std::fs::remove_file(package);
    }
    let meta = serde_json::to_vec_pretty(q).map_err(std::io::Error::other)?;
    std::fs::write(d.join(format!("{}.json", q.revision_id)), meta)?;
    Ok(to)
}

/// Queued packages, oldest first; an entry without its package is left out.
pub fn list(work: &Path) -> Vec<Queued> {
    let Ok(rd) = std::fs::read_dir(dir(work)) else { return vec![] };
    let mut out: Vec<Queued> = rd
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "json"))
        .filter_map(|p| serde_json::from_slice::<Queued>(&std::fs::read(&p).ok()?).ok())
        .filter(|q| dir(work).join(format!("{}.ddcrev", q.revision_id)).is_file())
        .collect();
    out.sort_by(|a, b| (a.queued_at, &a.revision_id).cmp(&(b.queued_at, &b.revision_id)));
    out
}

fn forget(work: &Path, q: &Queued) {
    let _ = std::fs::remove_file(dir(work).join(format!("{}.json", q.revision_id)));
}

/// Sends the queue in order. A sent package moves to `revs/` (the parent of the next diff).
pub fn drain(client: &Client, project_id: &str, work: &Path) -> Drained {
    let mut sent = vec![];
    for q in list(work) {
        let tip = match client.chain_tip(project_id) {
            Ok(t) => t.map(|t| t.revision_id),
            Err(LinkError::Network(m)) => return Drained::Offline(sent, m),
            Err(e) => return Drained::Failed(sent, e),
        };
        if tip != q.parent {
            return Drained::Conflict(sent, q);
        }
        let pkg = dir(work).join(format!("{}.ddcrev", q.revision_id));
        match client.upload(project_id, &pkg) {
            Ok(v) => {
                let revs = work.join("revs");
                let _ = std::fs::create_dir_all(&revs);
                let _ = std::fs::rename(&pkg, revs.join(format!("{}.ddcrev", v.revision_id)));
                forget(work, &q);
                sent.push(v);
            }
            Err(LinkError::Network(m)) => return Drained::Offline(sent, m),
            Err(LinkError::ParentMoved { .. }) => return Drained::Conflict(sent, q),
            Err(e) => return Drained::Failed(sent, e),
        }
    }
    Drained::Clear(sent)
}

/// Drops a conflicting package from the queue; the file stays in `queue/` for a manual hand-over.
pub fn set_aside(work: &Path, q: &Queued) {
    forget(work, q);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("ddc_queue_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn queued_packages_list_in_order_and_need_their_file() {
        let w = tmp("order");
        for (i, at) in [(1, 30), (2, 10), (3, 20)] {
            let p = w.join(format!("p{i}.ddcrev"));
            std::fs::write(&p, b"pkg").unwrap();
            enqueue(&w, &p, &Queued { revision_id: format!("r{i}"), parent: None, queued_at: at }).unwrap();
            assert!(!p.exists(), "the package moves into the queue");
        }
        std::fs::remove_file(w.join("queue/r3.ddcrev")).unwrap();
        let ids: Vec<String> = list(&w).into_iter().map(|q| q.revision_id).collect();
        assert_eq!(ids, ["r2", "r1"]);
        assert!(list(&tmp("none")).is_empty());
    }

    fn linked(erp: &ddc_link::mock::MockErp, w: &Path) -> ddc_link::Linked {
        let f = w.join("p.ddclink");
        std::fs::write(&f, erp.link_file("new", None)).unwrap();
        ddc_link::connect(&f, &ddc_link::MemoryTokens::new(), &ddc_link::ClientInfo::editor("0.0.1-test")).unwrap().0
    }

    fn put(w: &Path, pid: &str, rid: &str, parent: Option<&str>, at: i64) {
        let p = w.join(format!("{rid}.tmp"));
        std::fs::write(&p, ddc_link::mock::package(pid, rid, parent, &[])).unwrap();
        enqueue(w, &p, &Queued { revision_id: rid.into(), parent: parent.map(String::from), queued_at: at }).unwrap();
    }

    #[test]
    fn the_queue_goes_in_order_and_stops_at_a_version_conflict() {
        let erp = ddc_link::mock::MockErp::start();
        let w = tmp("drain");
        let l = linked(&erp, &w);
        let (c, p) = (&l.client, l.project_id.as_str());
        c.take_lock(p).unwrap();
        let (r1, r2) = (ddc_link::mock::uuid(1), ddc_link::mock::uuid(2));
        put(&w, p, &r1, None, 1);
        put(&w, p, &r2, Some(&r1), 2);
        match drain(c, p, &w) {
            Drained::Clear(v) => assert_eq!(v.iter().map(|x| x.revision_id.clone()).collect::<Vec<_>>(), [r1.clone(), r2.clone()]),
            other => panic!("{other:?}"),
        }
        assert!(list(&w).is_empty());
        assert!(w.join("revs").join(format!("{r2}.ddcrev")).is_file(), "a sent package is the next parent");
        // built offline on r1, but r2 is the tip now: kept, never sent over the newer revision
        let r3 = ddc_link::mock::uuid(3);
        put(&w, p, &r3, Some(&r1), 3);
        match drain(c, p, &w) {
            Drained::Conflict(sent, q) => assert!(sent.is_empty() && q.revision_id == r3),
            other => panic!("{other:?}"),
        }
        assert_eq!(erp.state().revisions.len(), 2);
    }
}
