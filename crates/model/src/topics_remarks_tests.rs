// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Remarks (issues): every write is one undo step; assignee, due date and status; filter and sort.

use super::topics::{due_day, normalize_due};
use super::*;
use rusqlite::params;

fn topic(title: &str, status: &str, assignee: &str, due: &str) -> Topic {
    let mut t = Topic::new(title);
    t.status = status.to_string();
    t.assignee = assignee.to_string();
    t.bcf.due = due.to_string();
    t
}

fn one(m: &Model, id: i64) -> Topic {
    m.topic_get(id).unwrap()
}

#[test]
fn undo_takes_back_an_added_remark_and_an_edit() {
    let mut m = Model::open(":memory:").unwrap();
    let steps = m.journal_len().unwrap();
    let id = m.topic_add(&topic("Door", "open", "", "")).unwrap();
    assert_eq!(m.journal_len().unwrap(), steps + 1, "one step for an add");
    let before = one(&m, id);
    let e = TopicEdit {
        status: Some("in_progress".into()),
        assignee: Some("Ann".into()),
        due: Some("2026-12-31".into()),
        ..TopicEdit::default()
    };
    m.topic_edit(id, &e).unwrap();
    assert_eq!(m.journal_len().unwrap(), steps + 2, "one step for an edit of three fields");
    let now = one(&m, id);
    assert_eq!((now.status.as_str(), now.assignee.as_str()), ("in_progress", "Ann"));
    assert_eq!(now.bcf.due, "2026-12-31T00:00:00Z");
    m.undo().unwrap();
    let back = one(&m, id);
    assert_eq!(
        (back.status, back.assignee, back.bcf.due, back.modified),
        (before.status, before.assignee, before.bcf.due, before.modified)
    );
    m.undo().unwrap();
    assert!(!m.topic_exists(id), "the add is taken back");
    assert_eq!(m.topic_count().unwrap(), 0);
}

#[test]
fn undo_of_a_delete_brings_back_comments_elements_and_documents() {
    let mut m = Model::open(":memory:").unwrap();
    let mut t = topic("Pipe", "open", "Bo", "2026-01-05T09:00:00Z");
    t.elements = vec![TopicElem::external("3cUkl32yn9qRSPvBJVyWYp")];
    t.bcf.labels = vec!["mep".into()];
    t.bcf.docs = vec![TopicDoc {
        guid: "d1".into(),
        file: Some(TopicDocFile { guid: "f1".into(), name: "a.txt".into(), data: vec![1, 2, 3] }),
        ..TopicDoc::default()
    }];
    let id = m.topic_add(&t).unwrap();
    m.topic_comment_add(id, "Cy", "see this").unwrap();
    let was = one(&m, id);
    m.topic_delete(id).unwrap();
    assert!(!m.topic_exists(id));
    m.undo().unwrap();
    let back = one(&m, id);
    assert_eq!(back.guid, was.guid);
    assert_eq!(back.comments, was.comments);
    assert_eq!(back.elements, was.elements);
    assert_eq!(back.bcf, was.bcf, "labels, due and the document bytes");
}

#[test]
fn undo_of_a_comment_leaves_the_rest() {
    let mut m = Model::open(":memory:").unwrap();
    let id = m.topic_add(&topic("Wall", "open", "", "")).unwrap();
    m.topic_comment_add(id, "A", "one").unwrap();
    let was = one(&m, id);
    m.topic_comment_add(id, "B", "two").unwrap();
    m.undo().unwrap();
    assert_eq!(one(&m, id), was);
}

#[test]
fn editing_the_due_date_keeps_the_other_exchange_fields() {
    let m = Model::open(":memory:").unwrap();
    let mut t = topic("Slab", "open", "", "");
    t.bcf.labels = vec!["a".into()];
    t.bcf.stage = "design".into();
    t.bcf.docs = vec![TopicDoc {
        guid: "d1".into(),
        file: Some(TopicDocFile { guid: "f1".into(), name: "a.txt".into(), data: vec![9; 10] }),
        ..TopicDoc::default()
    }];
    let id = m.topic_add(&t).unwrap();
    m.topic_edit(id, &TopicEdit { due: Some("2027-02-03".into()), ..TopicEdit::default() }).unwrap();
    let b = one(&m, id).bcf;
    assert_eq!((b.labels, b.stage, b.due), (vec!["a".to_string()], "design".to_string(), "2027-02-03T00:00:00Z".to_string()));
    assert_eq!(b.docs[0].file.as_ref().unwrap().data, vec![9; 10]);
    m.topic_edit(id, &TopicEdit { due: Some(String::new()), ..TopicEdit::default() }).unwrap();
    assert_eq!(one(&m, id).bcf.due, "", "an empty date clears it");
}

#[test]
fn a_bad_due_date_is_refused_and_writes_nothing() {
    let m = Model::open(":memory:").unwrap();
    let id = m.topic_add(&topic("Wall", "open", "", "")).unwrap();
    let n = m.sql().query_row("SELECT count(*) FROM op", [], |r| r.get::<_, i64>(0)).unwrap();
    for bad in ["tomorrow", "2026-13-01", "2026-02-30", "31.12.2026", "2026-1-5"] {
        let e = TopicEdit { due: Some(bad.into()), ..TopicEdit::default() };
        assert!(m.topic_edit(id, &e).is_err(), "{bad}");
    }
    let after = m.sql().query_row("SELECT count(*) FROM op", [], |r| r.get::<_, i64>(0)).unwrap();
    assert_eq!(n, after);
    assert_eq!(one(&m, id).bcf.due, "");
}

#[test]
fn a_failed_group_rolls_back_and_a_good_group_is_one_step() {
    let mut m = Model::open(":memory:").unwrap();
    let steps = m.journal_len().unwrap();
    let r: Result<(), Error> = m.topic_group("remark_test", "x", |m| {
        m.topic_add(&Topic::new("a"))?;
        m.topic_add(&Topic::new("b"))?;
        Err(Error::Invalid("stop".into()))
    });
    assert!(r.is_err());
    assert_eq!((m.topic_count().unwrap(), m.journal_len().unwrap()), (0, steps));
    m.topic_group("remark_test", "x", |m| {
        let a = m.topic_add(&Topic::new("a"))?;
        m.topic_add(&Topic::new("b"))?;
        m.topic_edit(a, &TopicEdit { status: Some("resolved".into()), ..TopicEdit::default() })
    })
    .unwrap();
    assert_eq!(m.journal_len().unwrap(), steps + 1);
    m.undo().unwrap();
    assert_eq!(m.topic_count().unwrap(), 0, "the group goes back whole");
}

#[test]
fn due_dates_read_as_days() {
    assert_eq!(due_day("1970-01-01"), Some(0));
    assert_eq!(due_day("2000-03-01"), Some(11_017));
    assert_eq!(due_day("2024-02-29T10:00:00+01:00"), due_day("2024-02-29"));
    assert_eq!(due_day("2023-02-29"), None);
    assert_eq!(due_day("soon"), None);
    assert_eq!(due_day(""), None);
    assert_eq!(normalize_due(" 2026-12-31 ").unwrap(), "2026-12-31T00:00:00Z");
    assert_eq!(normalize_due("2026-12-31T17:30:00+02:00").unwrap(), "2026-12-31T17:30:00+02:00");
}

fn list_fixture(m: &Model) -> Vec<i64> {
    let mut ids = vec![];
    for (title, status, who, due, prio) in [
        ("Zeta", "open", "bob", "2026-03-10", "low"),
        ("alpha", "in_progress", "Ann", "2026-01-02", "critical"),
        ("Mid", "resolved", "ann", "2026-01-01", "high"),
        ("None", "open", "", "", "normal"),
        ("Late closed", "closed", "Cy", "2025-12-01", "normal"),
    ] {
        let mut t = topic(title, status, who, due);
        t.priority = prio.into();
        ids.push(m.topic_add(&t).unwrap());
        // distinct change times: the default order is newest first
        m.sql().execute("UPDATE issue SET modified=?2 WHERE id=?1", params![ids[ids.len() - 1], 1000 + ids.len() as i64]).unwrap();
    }
    ids
}

fn titles(m: &Model, q: &TopicQuery) -> Vec<String> {
    m.topic_find(q).unwrap().into_iter().map(|r| r.title).collect()
}

#[test]
fn the_list_sorts_by_each_field() {
    let m = Model::open(":memory:").unwrap();
    list_fixture(&m);
    let by = |sort| titles(&m, &TopicQuery { sort, ..TopicQuery::default() });
    assert_eq!(by(TopicSort::Modified), ["Late closed", "None", "Mid", "alpha", "Zeta"]);
    assert_eq!(by(TopicSort::Due), ["Late closed", "Mid", "alpha", "Zeta", "None"], "no due date last");
    assert_eq!(by(TopicSort::Status), ["None", "Zeta", "alpha", "Mid", "Late closed"]);
    assert_eq!(by(TopicSort::Priority), ["alpha", "Mid", "Late closed", "None", "Zeta"]);
    assert_eq!(by(TopicSort::Assignee), ["Mid", "alpha", "Zeta", "Late closed", "None"], "ann, ann, bob, cy, nobody");
    assert_eq!(by(TopicSort::Title), ["alpha", "Late closed", "Mid", "None", "Zeta"]);
}

#[test]
fn the_list_filters_by_status_assignee_and_overdue() {
    let m = Model::open(":memory:").unwrap();
    list_fixture(&m);
    let today = due_day("2026-02-01").unwrap();
    let q = |status: Option<&str>, assignee: Option<&str>, overdue: bool| TopicQuery {
        status: status.map(str::to_string),
        assignee: assignee.map(str::to_string),
        overdue_on: overdue.then_some(today),
        sort: TopicSort::Due,
    };
    assert_eq!(titles(&m, &q(Some("open"), None, false)), ["Zeta", "None"]);
    assert_eq!(titles(&m, &q(None, Some("ANN"), false)), ["Mid", "alpha"], "without case");
    assert_eq!(titles(&m, &q(None, Some(""), false)), ["None"], "empty is the unassigned");
    // past due and not finished: a resolved or closed remark is never late
    assert_eq!(titles(&m, &q(None, None, true)), ["alpha"]);
    assert_eq!(titles(&m, &q(Some("resolved"), None, true)), Vec::<String>::new());
    let who: Vec<String> = m.topic_assignees().unwrap().iter().map(|a| a.to_lowercase()).collect();
    assert_eq!(who, ["ann", "bob", "cy"], "one entry for Ann and ann");
    assert_eq!(m.topic_count().unwrap(), 5);
}

#[test]
fn a_status_reads_back_as_the_row_says_overdue_or_not() {
    let m = Model::open(":memory:").unwrap();
    let id = m.topic_add(&topic("Late", "open", "", "2026-01-01")).unwrap();
    let today = due_day("2026-01-02").unwrap();
    let row = |m: &Model| m.topic_list(None).unwrap().remove(0);
    assert!(row(&m).overdue(today));
    assert!(!row(&m).overdue(today - 1), "the due day itself is not late");
    m.topic_edit(id, &TopicEdit { status: Some("resolved".into()), ..TopicEdit::default() }).unwrap();
    assert!(!row(&m).overdue(today));
}
