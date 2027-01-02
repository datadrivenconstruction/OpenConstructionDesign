// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Gap rules in Properties: two selected elements show their free distance and the rule between
//! them, one element lists the rules it takes part in. After a move or a new size the status line
//! names a rule that is no longer kept.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError};
use std::sync::Arc;

use ddc_geom::mesh_dist::Closest;
use ddc_model::gap_rule::{GapBody, GAP_MAX, GAP_TOL};
use ddc_model::{ElKey, GapKind, GapRule};

use crate::editor::{Editor, OpFn, Sel};
use crate::status::Severity;

/// The gap a new rule starts with where the elements touch, m.
const FIRST: f64 = 0.01;
/// Work (`GapBody::cost`) of one picture, all pairs together; what is left goes to one thread and
/// the numbers follow.
const AT_ONCE: usize = 400_000;
/// Bodies built for one picture.
const BUILT: usize = 16;
/// Bodies kept for one state of the model.
const KEPT: usize = 64;

type Pair = (ElKey, ElKey);

/// Bodies and gaps of one state of the model.
#[derive(Default)]
pub struct Measured {
    at: (u64, u64),
    bodies: HashMap<ElKey, Option<Arc<GapBody>>>,
    /// `None`: waits for the thread.
    gaps: HashMap<Pair, Option<Option<Closest>>>,
    queue: Vec<(Pair, Arc<GapBody>, Arc<GapBody>)>,
    rx: Option<Receiver<(Pair, Option<Closest>)>>,
    /// The thread runs, be it for a state that is gone: there is never a second one.
    busy: Arc<AtomicBool>,
    /// Work and bodies of this picture.
    spent: usize,
    built: usize,
    /// Elements a finished change moved, until all their gaps are known and judged.
    judge: Option<Vec<ElKey>>,
    #[cfg(test)]
    threads: usize,
}

struct Free(Arc<AtomicBool>);

impl Drop for Free {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

impl Measured {
    fn of(ed: &Editor) -> std::cell::RefMut<'_, Measured> {
        let mut m = ed.gaps.borrow_mut();
        let at = ed.cache_key();
        if m.at != at {
            // the receiver goes: the thread ends after the pair it is at
            let (judge, busy) = (m.judge.take(), m.busy.clone());
            *m = Measured { at, judge, busy, spent: m.spent, built: m.built, ..Default::default() };
        }
        m
    }

    /// Takes what the thread has found.
    fn take(&mut self) {
        let Some(rx) = &self.rx else { return };
        loop {
            match rx.try_recv() {
                Ok((p, c)) => _ = self.gaps.insert(p, Some(c)),
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => break,
            }
        }
        self.rx = None;
        // a pair the thread never answered cannot be measured
        let queue = &self.queue;
        for (p, g) in self.gaps.iter_mut().filter(|x| x.1.is_none()) {
            if !queue.iter().any(|q| q.0 == *p) {
                *g = Some(None);
            }
        }
    }

    /// Gives the queue to the thread when it is free. In the browser the work holds the page, so it
    /// takes one pair at a time.
    fn start(&mut self) {
        if self.rx.is_some() || self.queue.is_empty() || self.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        let n = if crate::web_files::in_browser() { 1 } else { self.queue.len() };
        let jobs: Vec<_> = self.queue.drain(..n).collect();
        let free = Free(self.busy.clone());
        let (tx, rx) = std::sync::mpsc::channel();
        self.rx = Some(rx);
        #[cfg(test)]
        {
            self.threads += 1;
        }
        let work = move || {
            let _free = free;
            for (p, x, y) in jobs {
                if tx.send((p, x.gap(&y))).is_err() {
                    break;
                }
            }
        };
        // a thread that did not start drops its sender: `take` tells its pairs
        _ = crate::jobs::spawn_or_later("gap", work, drop);
    }
}

/// The body gaps of the element are measured from.
pub fn body(ed: &Editor, k: &ElKey) -> Option<Arc<GapBody>> {
    let mut m = Measured::of(ed);
    if !m.bodies.contains_key(k) {
        if m.bodies.len() >= KEPT {
            m.bodies.clear();
        }
        let b = ed.model.gap_mesh(k).ok().flatten().map(|x| Arc::new(GapBody::new(x)));
        m.bodies.insert(k.clone(), b);
        m.built += 1;
    }
    m.bodies.get(k).cloned().flatten()
}

/// The gap of a pair now, `Some(None)` when it cannot be measured; `None` while it waits for the
/// thread or for the next picture.
pub fn gap(ed: &Editor, a: &ElKey, b: &ElKey) -> Option<Option<Closest>> {
    let pair = if a <= b { (a.clone(), b.clone()) } else { (b.clone(), a.clone()) };
    {
        let mut m = Measured::of(ed);
        m.take();
        if let Some(g) = m.gaps.get(&pair) {
            return *g;
        }
        let new = [&pair.0, &pair.1].iter().filter(|k| !m.bodies.contains_key(**k)).count();
        if m.built > 0 && m.built + new > BUILT {
            return None;
        }
    }
    let bodies = body(ed, &pair.0).zip(body(ed, &pair.1));
    let mut m = Measured::of(ed);
    let now = match bodies {
        None => Some(None),
        Some((x, y)) => {
            let sum = m.spent.saturating_add(x.cost(&y));
            if sum <= AT_ONCE {
                m.spent = sum;
                Some(x.gap(&y))
            } else {
                m.queue.push((pair.clone(), x, y));
                None
            }
        }
    };
    m.gaps.insert(pair, now);
    now
}

/// Once per picture, whatever panels are open: a new allowance, the thread, and the sentence of a
/// [`report`] whose gaps are known by now. True while something waits.
pub fn tick(ed: &mut Editor) -> bool {
    {
        let mut m = Measured::of(ed);
        (m.spent, m.built) = (0, 0);
        m.take();
    }
    let keys = ed.gaps.borrow_mut().judge.take();
    if let Some(keys) = keys {
        match broken(ed, &keys) {
            Some(Some(t)) => ed.say(Severity::Warning, t),
            Some(None) => {}
            None => ed.gaps.borrow_mut().judge = Some(keys),
        }
    }
    let mut m = Measured::of(ed);
    m.start();
    m.judge.is_some() || m.rx.is_some() || !m.queue.is_empty()
}

/// The selected elements whose gap can be measured, each once.
fn keys_of(ed: &Editor, sel: &[Sel]) -> Vec<ElKey> {
    let mut v: Vec<ElKey> = vec![];
    for k in sel.iter().filter_map(|s| crate::clip_tools::sel_item(*s)) {
        if !v.contains(&k) && ed.model.gap_can(&k) {
            v.push(k);
        }
    }
    v
}

pub fn name(k: &ElKey) -> String {
    format!("{} {}", crate::tr(&format!("elem.{}.one", k.0), &[]), k.1)
}

pub fn len(ed: &Editor, v: f64) -> String {
    let u = ed.tool.units;
    let n = crate::units::format_length(v, u);
    match u {
        crate::units::Units::Metric => format!("{n} {}", crate::units::unit_label(u)),
        crate::units::Units::Imperial => n,
    }
}

/// A rule as one short text in every language: `≥ 400 mm`.
pub fn rule_text(ed: &Editor, kind: GapKind, value: f64) -> String {
    let sign = match kind {
        GapKind::Min => '≥',
        GapKind::Max => '≤',
        GapKind::Exact => '=',
    };
    format!("{sign} {}", len(ed, value))
}

fn rules_of(ed: &Editor, keys: &[ElKey]) -> Vec<GapRule> {
    let keys: HashSet<&ElKey> = keys.iter().collect();
    let all = ed.model.gap_rules().unwrap_or_default();
    all.into_iter().filter(|r| keys.contains(&r.a) || keys.contains(&r.b)).collect()
}

/// The first rule of `keys` that is not kept, in words, and how many more there are; `None`
/// while one of them is still measured.
pub fn broken(ed: &Editor, keys: &[ElKey]) -> Option<Option<String>> {
    let rules = rules_of(ed, keys);
    let gaps: Vec<_> = rules.iter().map(|r| gap(ed, &r.a, &r.b)).collect();
    let gaps = gaps.into_iter().collect::<Option<Vec<_>>>()?;
    Some(sentence(ed, &rules, &gaps))
}

fn sentence(ed: &Editor, rules: &[GapRule], gaps: &[Option<Closest>]) -> Option<String> {
    let mut bad = rules.iter().zip(gaps).filter_map(|(r, g)| g.map(|g| (r, g.dist))).filter(|(r, g)| !r.kind.holds(*g, r.value));
    let (r, gap) = bad.next()?;
    let mut t = crate::tr(
        "gap_rule.broken",
        &[("a", &name(&r.a)), ("b", &name(&r.b)), ("gap", &len(ed, gap)), ("rule", &rule_text(ed, r.kind, r.value))],
    );
    let more = bad.count();
    if more > 0 {
        t.push_str(&format!(" (+{more})"));
    }
    Some(t)
}

/// Says in the status line which rule a finished change of `keys` broke.
pub fn report(ed: &mut Editor, keys: &[ElKey]) {
    ed.gaps.borrow_mut().judge = Some(keys.to_vec());
    tick(ed);
}

fn run(ed: &mut Editor, f: impl Fn(&mut ddc_model::Model) -> Result<(), ddc_model::Error> + Send + Sync + 'static) {
    if let Err(e) = ed.run_op(OpFn(Arc::new(f))) {
        ed.say(Severity::Error, crate::phase_ui::err_text(&e, crate::ui_is_ru()));
    }
}

/// The rule of a pair as the person changed it: `None` takes it away.
pub fn set(ed: &mut Editor, a: &ElKey, b: &ElKey, want: Option<(GapKind, f64)>) {
    let (a, b) = (a.clone(), b.clone());
    run(ed, move |m| match want {
        Some((kind, value)) => m.set_gap_rule(&a, &b, kind, value).map(|_| ()),
        None => match m.gap_rule_between(&a, &b)? {
            Some(r) => m.delete_gap_rule(r.id),
            None => Ok(()),
        },
    });
}

/// What Properties shows of the selection, read once per change of the model.
#[derive(Clone, Default)]
struct Seen {
    /// The one or two elements it is about.
    keys: Vec<ElKey>,
    /// A thread still measures: read again with the next picture.
    waits: bool,
    /// The free distance of a pair.
    gap: Option<f64>,
    /// The rule of a pair, or all rules of one element, with the gaps now.
    rules: Vec<(GapRule, Option<f64>)>,
}

fn read(ed: &Editor) -> Seen {
    let keys = keys_of(ed, &ed.selection);
    match keys.as_slice() {
        [a, b] => {
            let found = gap(ed, a, b);
            let (waits, gap) = (found.is_none(), found.flatten().map(|c| c.dist));
            let rule = ed.model.gap_rule_between(a, b).ok().flatten();
            Seen { waits, gap, rules: rule.map(|r| (r, gap)).into_iter().collect(), keys }
        }
        [a] if ed.selection.len() == 1 => {
            let rules = ed.model.gap_rules_of(a).unwrap_or_default();
            let gaps: Vec<_> = rules.iter().map(|r| gap(ed, &r.a, &r.b)).collect();
            let waits = gaps.iter().any(Option::is_none);
            let gaps = gaps.into_iter().map(|g| g.flatten().map(|c| c.dist));
            Seen { waits, gap: None, rules: rules.into_iter().zip(gaps).collect(), keys }
        }
        _ => Seen::default(),
    }
}

/// How long a picture may stand before a running measure is asked again.
pub const ASK: std::time::Duration = std::time::Duration::from_millis(100);

pub fn props(ui: &mut egui::Ui, ed: &mut Editor) {
    if ed.selection.is_empty() || ed.selection.len() > 2 {
        return;
    }
    let (rk, ck) = ((ed.cache_key(), ed.selection.clone()), egui::Id::new("ddc.props.gap"));
    let seen = match ui.data(|d| d.get_temp::<(((u64, u64), Vec<Sel>), Seen)>(ck)).filter(|c| c.0 == rk && !c.1.waits) {
        Some(c) => c.1,
        None => {
            let v = read(ed);
            ui.data_mut(|d| d.insert_temp(ck, (rk, v.clone())));
            v
        }
    };
    if seen.waits {
        ui.ctx().request_repaint_after(ASK);
    }
    match seen.keys.as_slice() {
        [a, b] => pair(ui, ed, a, b, &seen),
        [a] => list(ui, ed, a, &seen),
        _ => {}
    }
}

fn pair(ui: &mut egui::Ui, ed: &mut Editor, a: &ElKey, b: &ElKey, seen: &Seen) {
    let Some(mut rows_ui) = crate::ui_kit::section(ui, &crate::tr("gap_rule.title", &[])) else { return };
    let ui = rows_ui.ui();
    let rule = seen.rules.first().map(|r| &r.0);
    let words = ["gap_rule.none", "gap_rule.min", "gap_rule.exact", "gap_rule.max"].map(|k| crate::tr(k, &[]));
    let items: Vec<&str> = words.iter().map(String::as_str).collect();
    let was = rule.and_then(|r| GapKind::ALL.iter().position(|k| *k == r.kind)).map_or(0, |i| i + 1);
    let mut at = was;
    let mut value = rule.map(|r| r.value);
    let mut typed = false;
    let u = ed.tool.units;
    let now = match seen.gap {
        Some(g) => len(ed, g),
        None if seen.waits => "…".into(),
        None => crate::tr("gap_rule.unmeasured", &[]),
    };
    crate::ui_kit::props(ui, "sel.gap", |ui| {
        crate::ui_kit::kv(ui, &crate::tr("gap_rule.now", &[]), now);
        crate::ui_kit::kv_dropdown(ui, &crate::tr("gap_rule.rule", &[]), "sel.gap.kind", &mut at, &items);
        if let Some(v) = &mut value {
            let salt = egui::Id::new(("props.gap", a, b));
            let k = crate::tr("gap_rule.value", &[]);
            let unit = crate::units::unit_label(u);
            typed = crate::ui_kit::kv_field(ui, salt, &k, v, crate::ui_kit::NumKind::Len(u), GAP_TOL, GAP_MAX, unit);
        }
    });
    if at != was || (typed && at > 0) {
        let want = at.checked_sub(1).and_then(|i| GapKind::ALL.get(i)).map(|k| {
            // a new rule starts from the gap that is there: the person changes the number, not the parts
            (*k, value.unwrap_or_else(|| seen.gap.filter(|g| *g >= FIRST).unwrap_or(FIRST)))
        });
        set(ed, a, b, want);
    }
}

fn list(ui: &mut egui::Ui, ed: &Editor, k: &ElKey, seen: &Seen) {
    let rows = &seen.rules;
    if rows.is_empty() {
        return;
    }
    let Some(mut rows_ui) = crate::ui_kit::section(ui, &crate::tr("gap_rule.title", &[])) else { return };
    let ui = rows_ui.ui();
    crate::ui_kit::props(ui, "sel.gaps", |ui| {
        for (r, gap) in rows {
            let Some(other) = r.other(k) else { continue };
            let rule = rule_text(ed, r.kind, r.value);
            let text = match gap {
                Some(g) if r.kind.holds(*g, r.value) => rule,
                Some(g) => format!("{} ({rule})", len(ed, *g)),
                None if seen.waits => format!("… ({rule})"),
                None => format!("{} ({rule})", crate::tr("gap_rule.unmeasured", &[])),
            };
            crate::ui_kit::kv(ui, &name(other), text);
        }
    });
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A box whose faces are cut into `n` x `n` squares, 12 n² triangles.
    pub(crate) fn fine(at: [f64; 3], size: f64, n: u32) -> ddc_geom::mesh::Mesh {
        let mut m = ddc_geom::mesh::Mesh { positions: vec![], triangles: vec![], face_of: vec![] };
        for (axis, side) in (0..3).flat_map(|a| [(a, 0.0), (a, 1.0)]) {
            let base = m.positions.len() as u32;
            for (i, j) in (0..=n).flat_map(|i| (0..=n).map(move |j| (i, j))) {
                let mut p = [side; 3];
                p[(axis + 1) % 3] = f64::from(i) / f64::from(n);
                p[(axis + 2) % 3] = f64::from(j) / f64::from(n);
                m.positions.push(ddc_geom::math::v3(at[0] + p[0] * size, at[1] + p[1] * size, at[2] + p[2] * size));
            }
            for (i, j) in (0..n).flat_map(|i| (0..n).map(move |j| (i, j))) {
                let q = |i: u32, j: u32| base + i * (n + 1) + j;
                let (a, b, c, d) = (q(i, j), q(i + 1, j), q(i + 1, j + 1), q(i, j + 1));
                let two = if side > 0.0 { [[a, b, c], [a, c, d]] } else { [[a, c, b], [a, d, c]] };
                m.triangles.extend(two);
            }
        }
        m
    }

    /// Puts bodies in place of what the model would build.
    pub(crate) fn put(ed: &Editor, k: &ElKey, m: ddc_geom::mesh::Mesh) {
        Measured::of(ed).bodies.insert(k.clone(), Some(Arc::new(GapBody::new(m))));
    }

    #[test]
    fn a_big_pair_is_measured_beside_the_window_and_judged_when_known() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (l, t) = (ed.level, ed.types[0].id);
        let mut wall = |y: f64| {
            let s = ddc_model::WallSpec { a: (0.0, y), b: (4.0, y), level: l, base_offset: 0.0, height: 2.5, wall_type: t, offset0: None };
            ("wall".to_string(), ed.model.add_wall(&s).unwrap())
        };
        let (a, b) = (wall(0.0), wall(9.0));
        ed.model.set_gap_rule(&a, &b, GapKind::Max, 1.0).unwrap();
        ed.reload().unwrap();
        put(&ed, &a, fine([0.0; 3], 1.0, 12));
        put(&ed, &b, fine([4.0, 0.0, 0.0], 1.0, 12));
        ed.status = None;
        report(&mut ed, std::slice::from_ref(&a));
        assert!(ed.status.is_none() && gap(&ed, &b, &a).is_none(), "1728 x 1728 triangles are not for the window");
        let t0 = web_time::Instant::now();
        while tick(&mut ed) {
            assert!(t0.elapsed().as_secs() < 60, "the measure never ended");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let c = gap(&ed, &a, &b).unwrap().unwrap();
        assert!((c.dist - 3.0).abs() < 1e-9, "{c:?}");
        assert!(ed.status.clone().unwrap_or_default().contains(&name(&a)), "{:?}", ed.status);
    }

    fn draw(ed: &mut Editor) -> Vec<String> {
        let ctx = ddc_ui::theme::headless_ctx();
        let mut out = vec![];
        for _ in 0..2 {
            let o = ctx.run(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| {
                    ui.set_max_width(320.0);
                    props(ui, ed);
                });
            });
            out = o.shapes.iter().filter_map(|s| match &s.shape {
                egui::Shape::Text(t) => Some(t.galley.text().to_string()),
                _ => None,
            }).collect();
        }
        out
    }

    /// An editor with 31 walls, their bodies fine meshes, and 30 broken rules from the first to the others.
    fn many_rules() -> (Editor, Vec<ElKey>) {
        let mut ed = Editor::new_in_memory().unwrap();
        let (l, t) = (ed.level, ed.types[0].id);
        let mut wall = |y: f64| {
            let s = ddc_model::WallSpec { a: (0.0, y), b: (4.0, y), level: l, base_offset: 0.0, height: 2.5, wall_type: t, offset0: None };
            ("wall".to_string(), ed.model.add_wall(&s).unwrap())
        };
        let all: Vec<ElKey> = (0..31).map(|k| wall(3.0 * f64::from(k))).collect();
        for k in &all[1..] {
            ed.model.set_gap_rule(&all[0], k, GapKind::Max, 1.0).unwrap();
        }
        ed.reload().unwrap();
        for (i, k) in all.iter().enumerate() {
            put(&ed, k, fine([4.0 * i as f64, 0.0, 0.0], 1.0, 4));
        }
        ed.status = None;
        (ed, all)
    }

    #[test]
    fn a_page_measures_one_waiting_pair_between_two_frames() {
        crate::web_files::play(true);
        let (mut ed, all) = many_rules();
        report(&mut ed, &all[..1]);
        let known = |ed: &Editor| ed.gaps.borrow().gaps.values().filter(|g| g.is_some()).count();
        let mut before = known(&ed);
        assert!(before < 29, "{before}: nothing left to wait for");
        while before < 30 {
            // the work waits two frames before it runs
            for _ in 0..3 {
                crate::jobs::run_later();
            }
            tick(&mut ed);
            assert_eq!(known(&ed), before + 1);
            before += 1;
        }
        crate::web_files::play(false);
        assert!(!tick(&mut ed), "nothing waits any more");
        assert!(ed.status.clone().unwrap_or_default().contains("(+29)"), "{:?}", ed.status);
    }

    #[test]
    fn many_rules_of_one_move_share_one_allowance_and_one_thread() {
        let (mut ed, all) = many_rules();
        report(&mut ed, &all[..1]);
        {
            let m = ed.gaps.borrow();
            let known = m.gaps.values().filter(|g| g.is_some()).count();
            assert!(m.spent <= AT_ONCE && (1..30).contains(&known) && m.gaps.len() == 30, "{} {known}", m.spent);
            assert_eq!(m.threads, 1);
        }
        assert!(ed.status.is_none(), "not before all are known");
        let t0 = web_time::Instant::now();
        while tick(&mut ed) {
            assert!(t0.elapsed().as_secs() < 60, "the measure never ended");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(ed.gaps.borrow().threads, 1);
        assert!(ed.status.clone().unwrap_or_default().contains("(+29)"), "{:?}", ed.status);
        // bodies the model builds are spread over pictures as well
        ed.gaps = Default::default();
        report(&mut ed, &all[..1]);
        assert!(ed.gaps.borrow().built <= BUILT, "{}", ed.gaps.borrow().built);
        while tick(&mut ed) {
            assert!(ed.gaps.borrow().built <= BUILT && t0.elapsed().as_secs() < 60);
        }
        assert_eq!(ed.gaps.borrow().gaps.len(), 30);
    }

    #[test]
    fn two_elements_show_their_gap_and_one_its_rules() {
        let mut ed = Editor::new_in_memory().unwrap();
        let (l, t) = (ed.level, ed.types[0].id);
        let mut wall = |y: f64| {
            let s = ddc_model::WallSpec { a: (0.0, y), b: (4.0, y), level: l, base_offset: 0.0, height: 2.5, wall_type: t, offset0: None };
            ed.model.add_wall(&s).unwrap()
        };
        let (a, b, c) = (wall(0.0), wall(3.0), wall(9.0));
        ed.reload().unwrap();
        let title = crate::tr("gap_rule.title", &[]).to_uppercase();
        ed.selection = vec![Sel::Wall(a), Sel::Wall(b), Sel::Wall(c)];
        assert!(!draw(&mut ed).contains(&title), "a rule is between two");
        ed.selection = vec![Sel::Wall(a)];
        assert!(!draw(&mut ed).contains(&title), "no rule, no section");
        ed.selection = vec![Sel::Wall(a), Sel::Wall(b)];
        let gap = read(&ed).gap.unwrap();
        assert!(gap > 2.0 && gap < 3.0, "between the faces, not the axes: {gap}");
        let shown = draw(&mut ed);
        assert!(shown.contains(&title) && shown.contains(&crate::tr("gap_rule.none", &[])), "{shown:?}");
        set(&mut ed, &("wall".into(), a), &("wall".into(), b), Some((GapKind::Min, 2.9)));
        let shown = draw(&mut ed);
        assert!(shown.contains(&crate::tr("gap_rule.min", &[])), "read again after the change: {shown:?}");
        ed.selection = vec![Sel::Wall(b)];
        let shown = draw(&mut ed);
        assert!(shown.contains(&name(&("wall".into(), a))), "{shown:?}");
    }
}
