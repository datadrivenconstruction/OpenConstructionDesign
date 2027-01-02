// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Batch printing as a job: assembly runs one sheet per frame (it needs `&Editor`), files and
//! compression run on a worker thread. The queue between them is short, so at most a couple of
//! sheets are held in memory. A failed sheet does not stop the batch; a file appears whole or not at all.

use crate::fault::Said as _;
use ddc_model::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::sync::mpsc::{
    channel, sync_channel, Receiver, Sender, SyncSender, TryRecvError, TrySendError,
};
use web_time::{Duration, Instant};

use ddc_io::pdf::PdfBook;

use super::*;
use crate::drawing::sheets::OnSheets;
use crate::jobs::{Job, Poll};
use crate::project::Origin;
use crate::schedule::linked;

/// Sheets queued for the worker thread.
const QUEUE: usize = 2;
/// How many failure and warning lines the report shows.
const REPORT_LINES: usize = 12;

/// Sheet to print and its files; `pos` is its number in the issue for the "Sheet" field.
pub(super) struct OutItem {
    id: i64,
    pos: usize,
    of: usize,
    /// The paper it is split over at 100 %; `None`: one page.
    tiles: Option<(f64, f64)>,
    ink: ddc_io::pdf::Ink,
    markups: bool,
    label: String,
    pdf: Option<PathBuf>,
    svg: Option<PathBuf>,
}

/// Where the issue is written. Built before writing so that file replacement can be confirmed.
pub(super) struct OutPlan {
    items: Vec<OutItem>,
    /// Shared multi-page PDF.
    single: Option<PathBuf>,
    dir: PathBuf,
    total: usize,
    failures: Vec<String>,
    /// Author and issue date of the project, for the PDF information.
    credit: (String, String),
    /// Bookmarks and links of the shared PDF.
    index: io::SetIndex,
    origin: Origin,
    /// The reference drawings of the project the issue was started for.
    under: OnSheets,
    prepare: Option<Prepare>,
}

/// What a project on disk has its bookmarks and view references read from, off the window's thread.
struct Prepare {
    file: PathBuf,
    ids: Vec<i64>,
    revision: u64,
}

struct Preparing {
    rx: Receiver<Result<(io::SetIndex, io::SheetRefs), String>>,
    ids: Vec<i64>,
    revision: u64,
}

impl Prepare {
    fn start(self) -> Preparing {
        let (tx, rx) = channel();
        let (file, ids) = (self.file, self.ids.clone());
        // a thread that dies or never starts drops the sender: the job then reads for itself
        let _ = crate::jobs::spawn_guarded(
            "sheet-plan",
            move || {
                let read = ddc_model::Model::open_work_snapshot(&file).map_err(|e| e.to_string()).and_then(|m| {
                    let index = io::SetIndex::of(&m, &ids).map_err(|e| e.0)?;
                    Ok((index, io::SheetRefs::load(&m).map_err(|e| e.0)?))
                });
                let _ = tx.send(read);
            },
            |_| {},
        );
        Preparing { rx, ids: self.ids, revision: self.revision }
    }
}

pub(super) fn plan_outputs(ed: &Editor, p: &Print, ids: &[i64], target: &Path) -> OutPlan {
    let one_file = p.pdf && !p.separate;
    let dir = if !one_file || target.is_dir() {
        target.to_path_buf()
    } else {
        target.parent().map(Path::to_path_buf).unwrap_or_default()
    };
    // names that become identical after sanitising ("A/1" and "A_1", a template without {number}) do not overwrite each other
    let mut used = std::collections::HashSet::new();
    let mut items = Vec::with_capacity(ids.len());
    let mut failures = vec![];
    let all = ed.model.sheets().unwrap_or_default();
    let tiles = p.tiles.then_some(p.paper.as_deref()).flatten().and_then(|s| io::paper_size(s, p.landscape).ok());
    for (k, id) in ids.iter().enumerate() {
        let def = match ed.model.sheet(*id) {
            Ok(d) => d,
            Err(e) => {
                failures.push(format!("#{id}: {e}"));
                continue;
            }
        };
        let mut path = |ext: &str| {
            let name = io::file_name(&p.pattern, &def.number, &def.name, ext);
            dir.join(io::unique_name(name, &mut used))
        };
        let (pos, of) = super::print::stamp_index(p.range, &all, ids, k);
        items.push(OutItem {
            id: *id,
            pos,
            of,
            tiles,
            ink: p.ink,
            markups: p.markups,
            label: format!("{} {}", def.number, def.name),
            pdf: (p.pdf && p.separate).then(|| path("pdf")),
            svg: p.svg.then(|| path("svg")),
        });
    }
    let printed: Vec<i64> = items.iter().map(|i| i.id).collect();
    let file = ed.model.sql().path().filter(|f| !f.is_empty() && !crate::web_files::in_browser()).map(PathBuf::from);
    let (index, prepare) = match file {
        Some(file) => (io::SetIndex::default(), Some(Prepare { file, ids: printed, revision: ed.revision })),
        None => {
            let index = io::SetIndex::of(&ed.model, &printed).unwrap_or_else(|e| {
                failures.push(e.0);
                io::SetIndex::default()
            });
            (index, None)
        }
    };
    OutPlan {
        items,
        index,
        prepare,
        single: one_file.then(|| target.to_path_buf()),
        dir,
        total: ids.len(),
        failures,
        credit: ed.model.project_info().map(|i| (i.author, i.issue_date)).unwrap_or_default(),
        origin: Origin::of(ed),
        under: if ed.underlays.version.is_some() { ed.underlays.clone() } else { OnSheets::stored(&ed.model) },
    }
}

impl OutPlan {
    /// Files the issue will replace. The shared PDF is not included: the save dialog already asked about it.
    pub(super) fn existing(&self) -> Vec<PathBuf> {
        self.items
            .iter()
            .flat_map(|i| i.pdf.iter().chain(&i.svg))
            .filter(|p| p.exists())
            .cloned()
            .collect()
    }
}

fn temp_beside(target: &Path) -> PathBuf {
    let name = target
        .file_name()
        .map_or_else(|| "print".into(), |n| n.to_string_lossy());
    target.with_file_name(format!(".{name}.{}.tmp", ddc_model::process_id()))
}

/// Write via a temporary file next to the target: the previous file stays intact on any failure.
#[cfg(test)]
pub(super) fn write_atomic(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = stage(target, bytes)?;
    let renamed = ddc_model::fs::rename(&tmp, target);
    if renamed.is_err() {
        let _ = ddc_model::fs::remove_file(&tmp);
    }
    renamed
}

/// The whole byte buffer goes to a temporary file next to the target; on failure no temporary file is left.
fn stage(target: &Path, bytes: &[u8]) -> std::io::Result<PathBuf> {
    let tmp = temp_beside(target);
    let written = (|| {
        let mut f = File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()
    })();
    match written {
        Ok(()) => Ok(tmp),
        Err(e) => {
            let _ = ddc_model::fs::remove_file(&tmp);
            Err(e)
        }
    }
}

/// Like `write_atomic`, but a file that cannot be replaced (open in a viewer) does not lose
/// the work: it is written next to it under a free name, and that path is returned.
pub(crate) fn write_or_beside(target: &Path, bytes: &[u8]) -> std::io::Result<Option<PathBuf>> {
    let tmp = stage(target, bytes)?;
    let Err(first) = ddc_model::fs::rename(&tmp, target) else {
        return Ok(None);
    };
    // a directory target is not a busy file: a name next to it does not work around it
    if !target.is_dir() {
        let other = free_name(target);
        if ddc_model::fs::rename(&tmp, &other).is_ok() {
            return Ok(Some(other));
        }
    }
    let _ = ddc_model::fs::remove_file(&tmp);
    Err(first)
}

use crate::io_kind::{io_kind, IoKind};

/// Write-failure text in the UI language; an unknown cause is kept as the system text.
fn io_text(ru: bool, kind: IoKind, raw: &str) -> String {
    let key = match kind {
        IoKind::Locked => "sheets.print.err_locked",
        IoKind::Denied => "sheets.print.err_denied",
        IoKind::Full => "sheets.print.err_full",
        IoKind::Missing | IoKind::Offline => "sheets.print.err_missing",
        IoKind::TooLong | IoKind::Other => return raw.to_string(),
    };
    msg(ru, key, &[])
}

/// Failure of a single file: the language is chosen when the report is shown, not on the worker thread.
fn io_failure(label: &str, e: &std::io::Error) -> Event {
    Event::IoFailed {
        label: label.to_string(),
        kind: io_kind(e),
        raw: e.to_string(),
    }
}

enum Failure {
    Text(String),
    Io {
        label: String,
        kind: IoKind,
        raw: String,
    },
}

impl Failure {
    fn text(&self, ru: bool) -> String {
        match self {
            Failure::Text(t) => t.clone(),
            Failure::Io { label, kind, raw } => format!("{label}: {}", io_text(ru, *kind, raw)),
        }
    }
}

/// Free name next to a file that cannot be replaced (e.g. open in a viewer).
fn free_name(target: &Path) -> PathBuf {
    let stem = target
        .file_stem()
        .map_or_else(String::new, |s| s.to_string_lossy().into_owned());
    let ext = target
        .extension()
        .map_or_else(String::new, |e| format!(".{}", e.to_string_lossy()));
    (1..)
        .map(|k| target.with_file_name(format!("{stem}-{k}{ext}")))
        .find(|p| !p.exists())
        .unwrap_or_else(|| target.to_path_buf())
}

struct Work {
    id: i64,
    label: String,
    drawing: io::SheetDrawing,
    under: Vec<crate::drawing::sheets::Placed>,
    tiles: Option<(f64, f64)>,
    ink: ddc_io::pdf::Ink,
    /// Open markups of the sheet, on their own layer of the page.
    marks: io::MarkupOverlay,
    pdf: Option<PathBuf>,
    svg: Option<PathBuf>,
}

enum ToWorker {
    /// The bookmarks, read after the job started; before the first sheet.
    Index(Box<io::SetIndex>),
    Sheet(Box<Work>),
    Finish,
}

enum Event {
    Sheet { ok: bool },
    File,
    Failed(String),
    IoFailed {
        label: String,
        kind: IoKind,
        raw: String,
    },
    SavedAs(PathBuf),
    Finished { cancelled: bool },
}

/// Shared PDF: written to a temporary file page by page, renamed at the end.
struct Book {
    tmp: PathBuf,
    target: PathBuf,
    pdf: PdfBook<BufWriter<File>>,
    index: io::SetIndex,
}

impl Book {
    fn open(target: PathBuf, credit: &(String, String), index: io::SetIndex) -> Result<Book, String> {
        let tmp = temp_beside(&target);
        let f = File::create(&tmp).map_err(|e| e.to_string())?;
        let title = target.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let pdf = PdfBook::new(BufWriter::new(f)).map_err(|e| e.to_string()).map(|mut b| {
            b.set_info(&title, ddc_io::pdf::PRODUCER);
            b.set_credit(&credit.0, &credit.1);
            b
        });
        match pdf {
            Ok(pdf) => Ok(Book { tmp, target, pdf, index }),
            Err(e) => {
                let _ = ddc_model::fs::remove_file(&tmp);
                Err(e)
            }
        }
    }

    fn discard(self) {
        let Book { tmp, pdf, .. } = self;
        drop(pdf);
        let _ = ddc_model::fs::remove_file(tmp);
    }

    fn finish(self, ev: &Sender<Event>) {
        if self.pdf.page_count() == 0 {
            return self.discard();
        }
        let Book { tmp, target, mut pdf, index } = self;
        index.finish(&mut pdf);
        let closed = pdf.finish().map_err(|e| e.to_string()).and_then(|w| {
            let f = w.into_inner().map_err(|e| e.to_string())?;
            f.sync_all().map_err(|e| e.to_string())
        });
        if let Err(e) = closed {
            let _ = ddc_model::fs::remove_file(&tmp);
            let _ = ev.send(Event::Failed(format!("{}: {e}", target.display(), e = e.in_words())));
            return;
        }
        let Err(first) = ddc_model::fs::rename(&tmp, &target) else {
            let _ = ev.send(Event::File);
            return;
        };
        // the work of the whole issue is not lost because of a file open in a viewer
        let other = free_name(&target);
        if ddc_model::fs::rename(&tmp, &other).is_err() {
            let _ = ddc_model::fs::remove_file(&tmp);
            let _ = ev.send(io_failure(&target.display().to_string(), &first));
            return;
        }
        let _ = ev.send(Event::File);
        let _ = ev.send(Event::SavedAs(other));
    }
}

fn write_sheet(w: &Work, book: &mut Option<Book>, ev: &Sender<Event>) {
    let ok = std::cell::Cell::new(true);
    let fail = |e: String| {
        ok.set(false);
        let _ = ev.send(Event::Failed(format!("{}: {e}", w.label, e = e.in_words())));
    };
    // sheet file: one held by a viewer goes under a free name next to it, a failure goes to the report
    let put = |path: &Path, bytes: &[u8]| match write_or_beside(path, bytes) {
        Ok(moved) => {
            let _ = ev.send(Event::File);
            if let Some(p) = moved {
                let _ = ev.send(Event::SavedAs(p));
            }
        }
        Err(e) => {
            ok.set(false);
            let _ = ev.send(io_failure(&w.label, &e));
        }
    };
    if w.pdf.is_some() || w.svg.is_some() || book.is_some() {
        let mut page = w.drawing.to_pdf_sheet();
        crate::drawing::sheets::add_to(&mut page, &w.under);
        w.marks.add_to(&mut page);
        w.ink.apply(&mut page);
        if let Some(path) = &w.svg {
            let o = ddc_io::svg::Options {
                title: w.label.clone(),
                ..Default::default()
            };
            match ddc_io::svg::write(&page, &o) {
                Ok(s) => put(path, s.as_bytes()),
                Err(e) => fail(e),
            }
        }
        if let Some(path) = &w.pdf {
            let cut = w.tiles.map(|(pw, ph)| ddc_io::pdf::tiles(&page, pw, ph));
            match io::to_pdf(cut.as_deref().unwrap_or(std::slice::from_ref(&page))) {
                Ok(b) => put(path, &b),
                Err(e) => fail(e.0),
            }
        }
        let mut broken = false;
        if let Some(b) = book.as_mut() {
            let added = match w.tiles {
                None => b.index.add_page(&mut b.pdf, w.id, &page, &w.drawing.links),
                Some(size) => b.index.add_tiles(&mut b.pdf, w.id, &page, &w.drawing.links, size),
            };
            if let Err(e) = added {
                fail(e.to_string());
                broken = b.pdf.is_broken();
            }
        }
        if broken {
            if let Some(b) = book.take() {
                b.discard();
            }
        }
    }
    let _ = ev.send(Event::Sheet { ok: ok.get() });
}

/// Writes the composed sheets: on a thread of its own, in the browser between two frames.
struct Writer {
    ev: Sender<Event>,
    cancel: Arc<AtomicBool>,
    book: Option<Book>,
}

impl Writer {
    fn open(ev: Sender<Event>, cancel: Arc<AtomicBool>, single: Option<PathBuf>, credit: &(String, String), index: io::SetIndex) -> Self {
        let mut book = None;
        if let Some(target) = single {
            let shown = target.display().to_string();
            match Book::open(target, credit, index) {
                Ok(b) => book = Some(b),
                Err(e) => drop(ev.send(Event::Failed(format!("{shown}: {e}", e = e.in_words())))),
            }
        }
        Self { ev, cancel, book }
    }

    /// Does one message (`None`: the sender is gone). True once nothing more is to come.
    fn take(&mut self, m: Option<ToWorker>) -> bool {
        let cancelled = match m {
            Some(_) if self.cancel.load(Ordering::Relaxed) => true,
            Some(ToWorker::Index(index)) => {
                if let Some(b) = self.book.as_mut() {
                    b.index = *index;
                }
                return false;
            }
            Some(ToWorker::Sheet(w)) => {
                write_sheet(&w, &mut self.book, &self.ev);
                return false;
            }
            Some(ToWorker::Finish) => false,
            None => true,
        };
        if let Some(b) = self.book.take() {
            if cancelled {
                b.discard();
            } else {
                b.finish(&self.ev);
            }
        }
        let _ = self.ev.send(Event::Finished { cancelled });
        true
    }
}

fn worker(
    rx: Receiver<ToWorker>,
    ev: Sender<Event>,
    cancel: Arc<AtomicBool>,
    single: Option<PathBuf>,
    credit: (String, String),
    index: io::SetIndex,
) {
    let mut w = Writer::open(ev, cancel, single, &credit, index);
    while !w.take(rx.recv().ok()) {}
}

/// Issue result; the text is built in the UI language.
pub(super) struct Outcome {
    pub(super) files: usize,
    pub(super) cancelled: bool,
    sheets: usize,
    replaced: usize,
    failures: Vec<Failure>,
    warnings: Vec<String>,
    unfilled: Vec<String>,
    blank: Vec<String>,
    /// Files held by a viewer: written under a different name.
    saved_as: Vec<PathBuf>,
    dir: PathBuf,
}

fn lines(out: &mut String, title: String, items: &[String]) {
    if items.is_empty() {
        return;
    }
    out.push('\n');
    out.push_str(&title);
    for l in items.iter().take(REPORT_LINES) {
        out.push('\n');
        out.push_str(l);
    }
    if items.len() > REPORT_LINES {
        out.push_str("\n…");
    }
}

impl Outcome {
    /// Files written under another name because the target was held open.
    pub(super) fn saved_as(&self) -> &[PathBuf] {
        &self.saved_as
    }

    pub(super) fn failure_texts(&self, ru: bool) -> Vec<String> {
        self.failures.iter().map(|f| f.text(ru)).collect()
    }

    pub(super) fn warnings(&self) -> &[String] {
        &self.warnings
    }

    pub(super) fn unfilled(&self) -> &[String] {
        &self.unfilled
    }

    pub(super) fn blank(&self) -> &[String] {
        &self.blank
    }

    pub(super) fn clean(&self) -> bool {
        self.failures.is_empty() && self.warnings.is_empty() && self.saved_as.is_empty()
    }

    /// First line of the report.
    pub(super) fn headline(&self, ru: bool) -> String {
        let (n, files, dir) = (
            self.sheets.to_string(),
            self.files.to_string(),
            self.dir.display().to_string(),
        );
        let mut s = msg(
            ru,
            "sheets.print.done",
            &[("n", &n), ("files", &files), ("dir", &dir)],
        );
        if self.replaced > 0 && !self.cancelled {
            let k = self.replaced.to_string();
            s += &msg(ru, "sheets.print.replaced", &[("n", &k)]);
        }
        if self.cancelled {
            s += &msg(ru, "sheets.print.cancelled", &[]);
        }
        s
    }

    pub(super) fn report(&self, ru: bool) -> String {
        let mut s = self.headline(ru);
        let count = |key: &str, n: usize| msg(ru, key, &[("n", &n.to_string())]);
        for p in self.saved_as.iter().take(REPORT_LINES) {
            let shown = p.display().to_string();
            s.push('\n');
            s += &msg(ru, "sheets.print.saved_as", &[("path", &shown)]);
        }
        let failures = self.failure_texts(ru);
        lines(
            &mut s,
            count("sheets.print.failed", failures.len()),
            &failures,
        );
        lines(
            &mut s,
            count("sheets.print.warnings", self.warnings.len()),
            &self.warnings,
        );
        lines(&mut s, count("sheets.print.unfilled", self.unfilled.len()), &self.unfilled);
        s
    }
}

pub(super) struct PrintJob {
    items: Vec<OutItem>,
    next: usize,
    total: usize,
    paper: Option<String>,
    landscape: bool,
    pending: Option<ToWorker>,
    tx: Option<SyncSender<ToWorker>>,
    rx: Receiver<Event>,
    /// Browser: no threads, `step` writes the waiting sheets itself.
    here: Option<(Writer, Receiver<ToWorker>)>,
    cancel: Arc<AtomicBool>,
    /// The query covers all sheets: one per issue while the model does not change.
    refs: Option<(u64, io::SheetRefs)>,
    finish_sent: bool,
    finished: bool,
    /// Sheets processed.
    done: usize,
    current: String,
    out: Outcome,
    /// Sheets of the whole issue, also while a worker holds `items`.
    count: usize,
    origin: Origin,
    under: OnSheets,
    preparing: Option<Preparing>,
    /// The linked models of the schedules are read; until then [`linked::turn`] of the last look.
    linked: bool,
    looked: Option<u64>,
    /// The project file: a copy on a worker finds the linked models by it.
    file: Option<PathBuf>,
    /// Another project is open: the rest of the job runs on a worker, on a copy of its own one.
    away: Option<Away>,
}

#[cfg_attr(target_arch = "wasm32", allow(dead_code))]
struct Away {
    job: Job<PrintJob>,
    /// Sheets processed and the line to show.
    seen: Arc<Mutex<(usize, String)>>,
}

impl PrintJob {
    pub(super) fn start(plan: OutPlan, paper: Option<String>, landscape: bool) -> PrintJob {
        let replaced = plan.existing().len();
        let OutPlan {
            items,
            single,
            dir,
            total,
            failures,
            credit,
            index,
            origin,
            under,
            prepare,
        } = plan;
        let (tx, work) = sync_channel(QUEUE);
        let (ev, rx) = channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let flag = cancel.clone();
        let ev_panic = ev.clone();
        let mut here = None;
        // writes the PDF files only; the model is not touched
        let spawned = if crate::web_files::in_browser() {
            here = Some((Writer::open(ev, flag, single, &credit, index), work));
            Ok(())
        } else {
            crate::jobs::spawn_guarded(
                "sheet-print",
                move || worker(work, ev, flag, single, credit, index),
                move |msg| {
                    let _ = ev_panic.send(Event::Failed(msg));
                    let _ = ev_panic.send(Event::Finished { cancelled: true });
                },
            )
            .map(drop)
        };
        let mut out = Outcome {
            files: 0,
            cancelled: false,
            sheets: 0,
            replaced,
            failures: failures.into_iter().map(Failure::Text).collect(),
            warnings: vec![],
            unfilled: vec![],
            blank: vec![],
            saved_as: vec![],
            dir,
        };
        let finished = match spawned {
            Ok(_) => false,
            Err(e) => {
                out.failures.push(Failure::Text(e.to_string()));
                true
            }
        };
        PrintJob {
            count: items.len(),
            origin,
            under,
            preparing: prepare.map(Prepare::start),
            linked: false,
            looked: None,
            file: None,
            away: None,
            items,
            next: 0,
            total,
            paper,
            landscape,
            pending: None,
            tx: Some(tx),
            rx,
            here,
            cancel,
            refs: None,
            finish_sent: false,
            finished,
            done: 0,
            current: String::new(),
            out,
        }
    }

    /// (processed, total, sheet in progress).
    pub(super) fn progress(&self) -> (usize, usize, &str) {
        (self.done, self.count, &self.current)
    }

    pub(super) fn is_cancelling(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// The issue is cancelled; the worker thread removes the temporary file and reports completion.
    pub(super) fn cancel(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.pending = None;
        self.tx = None;
        if let Some(a) = &self.away {
            a.job.cancel();
        }
    }

    pub(super) fn into_outcome(self) -> Outcome {
        self.out
    }

    fn write_here(&mut self) {
        let Some((w, rx)) = self.here.as_mut() else { return };
        let m = match rx.try_recv() {
            Err(TryRecvError::Empty) => return,
            m => m.ok(),
        };
        if w.take(m) {
            self.here = None;
        }
    }

    fn drain(&mut self) {
        loop {
            match self.rx.try_recv() {
                Ok(Event::Sheet { ok }) => {
                    self.done += 1;
                    self.out.sheets += usize::from(ok);
                }
                Ok(Event::File) => self.out.files += 1,
                Ok(Event::Failed(e)) => self.out.failures.push(Failure::Text(e)),
                Ok(Event::IoFailed { label, kind, raw }) => {
                    self.out.failures.push(Failure::Io { label, kind, raw });
                }
                Ok(Event::SavedAs(p)) => self.out.saved_as.push(p),
                Ok(Event::Finished { cancelled }) => {
                    self.out.cancelled = cancelled;
                    self.finished = true;
                }
                Err(TryRecvError::Empty) => return,
                Err(TryRecvError::Disconnected) => {
                    if !self.finished {
                        self.out.failures.push(Failure::Text(crate::jobs::internal_error()));
                        self.finished = true;
                    }
                    return;
                }
            }
        }
    }

    /// The queue is free: the deferred message was sent or there is none.
    fn flush_pending(&mut self) -> bool {
        let (Some(m), Some(tx)) = (self.pending.take(), &self.tx) else {
            return true;
        };
        match tx.try_send(m) {
            Ok(()) => true,
            Err(TrySendError::Full(m)) => {
                self.pending = Some(m);
                false
            }
            // the thread has finished: `drain` will report the cause
            Err(TrySendError::Disconnected(_)) => false,
        }
    }

    /// No sheet is composed before every linked model its schedules list is read.
    fn links_read(&mut self, ed: &Editor) -> bool {
        if self.linked {
            return true;
        }
        let now = linked::turn();
        if let Some(line) = linked::view_line(crate::ui_is_ru()) {
            self.current = line;
        }
        if self.looked == Some(now) {
            return false;
        }
        if self.looked.is_none() {
            linked::again();
        }
        let ids: Vec<i64> = self.items[self.next..].iter().map(|i| i.id).collect();
        match crate::schedule::views::links_ready(ed, &ids) {
            linked::Ready::Yes => self.linked = true,
            linked::Ready::Reading => {}
            // the person stopped the reading this print waits for
            linked::Ready::Stopped => self.cancel(),
        }
        self.looked = Some(now);
        self.linked
    }

    fn compose_next(&mut self, ed: &Editor) {
        let item = &self.items[self.next];
        self.next += 1;
        self.current.clone_from(&item.label);
        if self.refs.as_ref().is_none_or(|r| r.0 != ed.revision) {
            self.refs = io::SheetRefs::load(&ed.model)
                .ok()
                .map(|r| (ed.revision, r));
        }
        let refs = self.refs.as_ref().map(|r| &r.1);
        // a tiled sheet is composed at its own size
        let paper = self.paper.as_deref().filter(|_| item.tiles.is_none()).map(|s| (s, self.landscape));
        let index = Some((item.pos, item.of));
        let lang = crate::doc_lang::doc_lang(&ed.model);
        let composed = with_ctx_in(ed, lang, index, paper, refs, |ctx| {
            io::print_composed(&ed.model, item.id, ctx)
        });
        match composed {
            Ok(c) => {
                let warned = c.warnings.iter().map(|w| format!("{}: {w}", item.label));
                self.out.warnings.extend(warned);
                self.out.unfilled.extend(c.unfilled.iter().map(|w| format!("{}: {w}", item.label)));
                self.out.blank.extend(c.unfilled.iter().take(c.blank).map(|w| format!("{}: {w}", item.label)));
                let win = io::pictures::windows(&ed.model, item.id, &c);
                let heavy = self.under.warnings(&win).map(|w| format!("{}: {w}", item.label));
                self.out.warnings.extend(heavy);
                let page = (c.drawing.width, c.drawing.height);
                let marks = io::sheet_size(&ed.model, item.id)
                    .and_then(|s| match item.markups {
                        true => io::markup_overlay(&ed.model, item.id, s, page, super::lu(ed.tool.units)),
                        false => Ok(Default::default()),
                    })
                    .unwrap_or_else(|e| {
                        self.out.warnings.push(format!("{}: {}", item.label, e.0));
                        io::MarkupOverlay::default()
                    });
                self.pending = Some(ToWorker::Sheet(Box::new(Work {
                    id: item.id,
                    label: item.label.clone(),
                    tiles: item.tiles,
                    ink: item.ink,
                    under: crate::drawing::sheets::place(&win, &self.under.list),
                    drawing: c.drawing,
                    marks,
                    pdf: item.pdf.clone(),
                    svg: item.svg.clone(),
                })));
            }
            // the composing stopped because the issue is cancelled: nothing failed
            Err(_) if self.cancel.load(Ordering::Relaxed) => {}
            Err(e) => {
                self.out.failures.push(Failure::Text(format!("{}: {}", item.label, e.0)));
                self.done += 1;
            }
        }
    }

    /// Takes what the plan's worker has read; false while it is still reading.
    fn plan_ready(&mut self, ed: &Editor) -> bool {
        let Some(p) = &self.preparing else { return true };
        let read = match p.rx.try_recv() {
            Err(TryRecvError::Empty) => {
                self.current = msg(crate::ui_is_ru(), "job.stage.open", &[]);
                return false;
            }
            got => got.ok().and_then(Result::ok),
        };
        let Some(p) = self.preparing.take() else { return true };
        let index = match read {
            Some((index, refs)) => {
                self.refs = Some((p.revision, refs));
                Some(index)
            }
            None => io::SetIndex::of(&ed.model, &p.ids)
                .map_err(|e| self.out.failures.push(Failure::Text(e.0)))
                .ok(),
        };
        self.pending = index.map(|i| ToWorker::Index(Box::new(i)));
        true
    }

    /// One step per frame: at least one sheet if the queue is free, then more until `budget` runs out.
    /// Returns true when the issue is finished.
    pub(super) fn step(&mut self, ed: &Editor, budget: Duration) -> bool {
        if let Some(a) = &mut self.away {
            let end = a.job.poll_finished();
            if let Ok(s) = a.seen.lock() {
                self.done = s.0;
                self.current.clone_from(&s.1);
            }
            match end {
                Poll::Running => return false,
                Poll::Done(job) => *self = job,
                Poll::Cancelled => self.out.cancelled = true,
                Poll::Failed(e) => self.out.failures.push(Failure::Text(e)),
            }
            self.away = None;
            self.finished = true;
            return true;
        }
        let composing = !self.finished && !self.is_cancelling() && self.next < self.items.len();
        let open = self.origin.open_in(ed);
        if open && self.file.is_none() {
            self.file = ed.project.path().map(Path::to_path_buf);
        }
        if composing && !(open && ed.tool.units == self.origin.look.units) {
            #[cfg(not(target_arch = "wasm32"))]
            {
                use crate::export_job::Kept;
                let src = match self.origin.work.take() {
                    Some(w) => Some(Kept::Work(w)),
                    None if open => Kept::in_memory(&ed.model).ok(),
                    None => None,
                };
                if let Some(src) = src {
                    self.go_away(src);
                    return false;
                }
            }
            if !open {
                // a project in memory is gone for good: never sheets of another one
                self.cancel();
            }
        }
        let _look = self.origin.look.enter();
        self.advance(ed, budget)
    }

    /// Loading a project can take long, so the rest of the job leaves the window's thread.
    #[cfg(not(target_arch = "wasm32"))]
    fn go_away(&mut self, src: crate::export_job::Kept) {
        let label = msg(crate::ui_is_ru(), "job.stage.open", &[]);
        let seen = Arc::new(Mutex::new((self.done, label.clone())));
        let stub = PrintJob {
            items: vec![],
            next: 0,
            total: self.total,
            paper: None,
            landscape: self.landscape,
            pending: None,
            tx: None,
            rx: channel().1,
            cancel: self.cancel.clone(),
            refs: None,
            finish_sent: true,
            finished: false,
            done: self.done,
            current: label,
            out: Outcome {
                files: 0,
                cancelled: false,
                sheets: 0,
                replaced: self.out.replaced,
                failures: vec![],
                warnings: vec![],
                unfilled: vec![],
                blank: vec![],
                saved_as: vec![],
                dir: self.out.dir.clone(),
            },
            count: self.count,
            origin: Origin {
                work: None,
                ..self.origin
            },
            under: OnSheets::default(),
            preparing: None,
            linked: false,
            looked: None,
            file: None,
            away: None,
            here: None,
        };
        let mut job = std::mem::replace(self, stub);
        job.refs = None;
        let shown = seen.clone();
        let run = Job::spawn("shv.print_sheets", move |c| {
            let look = job.origin.look;
            let r = crate::export_job::on_copy(src, look.units, c, |ed| {
                let _look = look.enter();
                let _home = linked::home_of(job.file.as_deref());
                while !job.turn(ed) {
                    if let Ok(mut s) = shown.lock() {
                        *s = (job.done, job.current.clone());
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            });
            if let Err(e) = r {
                let stopped = job.is_cancelling();
                job.cancel();
                while !job.finished {
                    job.drain();
                    std::thread::sleep(Duration::from_millis(1));
                }
                if !stopped {
                    job.out.cancelled = false;
                    job.out.failures.push(Failure::Text(e));
                }
            }
            Ok(job)
        });
        self.away = Some(Away { job: run, seen });
    }

    /// One sheet on the worker. A cancel there reaches only the shared flag: closing the queue
    /// wakes the file writer, which else waits for the next sheet for good.
    #[cfg(not(target_arch = "wasm32"))]
    fn turn(&mut self, ed: &Editor) -> bool {
        if self.is_cancelling() {
            self.cancel();
        }
        self.advance(ed, Duration::ZERO)
    }

    fn advance(&mut self, ed: &Editor, budget: Duration) -> bool {
        self.write_here();
        self.drain();
        if self.finished || self.is_cancelling() {
            return self.finished;
        }
        if !self.plan_ready(ed) {
            return false;
        }
        let t0 = Instant::now();
        let mut composed = false;
        while self.flush_pending() {
            if self.next >= self.items.len() {
                if self.finish_sent {
                    break;
                }
                self.finish_sent = true;
                self.pending = Some(ToWorker::Finish);
                continue;
            }
            if composed && t0.elapsed() >= budget {
                break;
            }
            if !self.links_read(ed) {
                break;
            }
            self.compose_next(ed);
            composed = true;
        }
        self.drain();
        self.finished
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("ddc_print_{tag}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn only_temp_free(dir: &Path) {
        for e in std::fs::read_dir(dir).unwrap() {
            let name = e.unwrap().file_name().to_string_lossy().into_owned();
            assert!(!name.ends_with(".tmp"), "{name}");
        }
    }

    fn two_sheets() -> (Editor, i64, i64) {
        let mut ed = Editor::new_in_memory().unwrap();
        let a = ed.model.add_sheet(&SheetDef::new("A-101", "a")).unwrap();
        let b = ed.model.add_sheet(&SheetDef::new("A-102", "b")).unwrap();
        (ed, a, b)
    }

    #[test]
    fn non_ascii_folder_and_file_names_are_written_and_replaced() {
        // Cyrillic, CJK and a diacritic in both the folder and the file name
        let dir = temp("\u{43f}\u{43b}\u{430}\u{43d}_\u{5E73}\u{9762}\u{56FE}_caf\u{e9}");
        let f = dir.join("\u{41f}\u{43b}\u{430}\u{43d} \u{65E5}\u{672C}\u{8A9E} \u{141}\u{f3}d\u{17a}.pdf");
        write_atomic(&f, b"one").unwrap();
        write_atomic(&f, b"two").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"two");
        let kept = write_or_beside(&f, b"three").unwrap();
        assert!(kept.is_none(), "{kept:?}");
        assert_eq!(std::fs::read(&f).unwrap(), b"three");
        assert!(f.exists() && std::fs::read_dir(&dir).unwrap().count() == 1);
        only_temp_free(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn atomic_write_keeps_the_old_file_on_failure() {
        let dir = temp("atomic");
        let f = dir.join("x.pdf");
        write_atomic(&f, b"one").unwrap();
        write_atomic(&f, b"two").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"two");
        // the target is occupied by a directory: renaming fails, no temporary file is left
        let d = dir.join("busy.pdf");
        std::fs::create_dir_all(&d).unwrap();
        assert!(write_atomic(&d, b"x").is_err());
        only_temp_free(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plan_lists_the_files_it_would_replace() {
        let (ed, a, b) = two_sheets();
        let dir = temp("plan");
        let mut p = Print::new(None);
        p.separate = true;
        let plan = plan_outputs(&ed, &p, &[a, b], &dir);
        assert!(plan.existing().is_empty());
        std::fs::write(dir.join("A-102 - b.pdf"), b"old").unwrap();
        let plan = plan_outputs(&ed, &p, &[a, b], &dir);
        assert_eq!(plan.existing(), vec![dir.join("A-102 - b.pdf")]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// One frame after another until the job ends.
    fn frames(job: &mut PrintJob, ed: &Editor) {
        let end = Instant::now() + Duration::from_secs(60);
        while !job.step(ed, Duration::from_millis(20)) {
            assert!(Instant::now() < end, "the print does not end");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn print_of(ed: &Editor, sheet: i64, to: &Path) -> PrintJob {
        let p = Print::new(None);
        PrintJob::start(plan_outputs(ed, &p, &[sheet], to), None, false)
    }

    #[test]
    fn a_print_waits_for_the_linked_models_of_its_schedules() {
        use crate::schedule::linked::tests as links;
        let mut s = links::site("print");
        let sheet = s.sheet();
        let to = s.dir.join("set.pdf");
        links::hold();
        let mut job = print_of(&s.ed, sheet, &to);
        for _ in 0..5 {
            assert!(!job.step(&s.ed, Duration::from_millis(20)));
        }
        assert_eq!((job.next, to.exists()), (0, false), "nothing is composed before the rows are there");
        assert!(job.progress().2.contains("Annex"), "{}", job.progress().2);
        links::go();
        frames(&mut job, &s.ed);
        let o = job.into_outcome();
        assert!(to.exists() && !o.cancelled && o.sheets == 1);
        let tables = sheet_tables(&s.ed, &[sheet], crate::doc_lang::doc_lang(&s.ed.model));
        assert_eq!(tables.values().next().unwrap().rows.len(), 9, "8 walls and the total");
    }

    #[test]
    fn stopping_the_reading_a_print_waits_for_prints_nothing() {
        use crate::schedule::linked::tests as links;
        let mut s = links::site("print-stop");
        let sheet = s.sheet();
        let to = s.dir.join("set.pdf");
        links::hold();
        let mut job = print_of(&s.ed, sheet, &to);
        assert!(!job.step(&s.ed, Duration::from_millis(20)));
        linked::stop();
        frames(&mut job, &s.ed);
        assert!(job.into_outcome().cancelled && !to.exists());
    }

    #[test]
    fn svg_files_alone_are_not_a_pdf() {
        let (ed, a, _) = two_sheets();
        let dir = temp("svg-only");
        let run = |pdf: bool, target: &Path| {
            let mut p = Print::new(None);
            p.pdf = pdf;
            p.svg = true;
            let plan = plan_outputs(&ed, &p, &[a], target);
            let mut job = PrintJob::start(plan, p.paper.clone(), p.landscape);
            while !job.step(&ed, Duration::from_millis(20)) {
                std::thread::sleep(Duration::from_millis(1));
            }
            let o = job.into_outcome();
            assert!(o.files > 0 && !o.cancelled);
            super::super::print::wrote_pdf(&p, &o)
        };
        assert!(!run(false, &dir), "SVG files were counted as a PDF");
        assert!(run(true, &dir.join("set.pdf")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A plan with a picture as its reference drawing on each of `sheets`; only in the list yet.
    fn with_picture(ed: &mut Editor, sheets: &[i64]) -> crate::drawing::Drawings {
        let lv = ed.model.add_level("P", 0.0).unwrap();
        for sheet in sheets {
            let view = ddc_model::ViewportDef {
                sheet: *sheet,
                view: ddc_model::ViewRef::Plan { level: lv, cut: 1.2 },
                scale: 100.0,
                center: (200.0, 150.0),
                crop: Some([0.0, 0.0, 8.0, 6.0]),
                title: String::new(),
            };
            ed.model.add_viewport(&view).unwrap();
        }
        let mut file = vec![];
        let mut e = png::Encoder::new(&mut file, 2, 2);
        e.set_color(png::ColorType::Rgba);
        e.set_depth(png::BitDepth::Eight);
        let mut to = e.write_header().unwrap();
        to.write_image_data(&[200; 16]).unwrap();
        to.finish().unwrap();
        let mut u = ddc_io::drawing_model::Underlay::default();
        u.images.push(ddc_io::drawing_model::UImage {
            layer: "0".into(),
            corners: [(1.0, 1.0), (3.0, 1.0), (3.0, 2.0), (1.0, 2.0)],
            uv: [(0.0, 0.0), (1.0, 1.0)],
            path: "a.png".into(),
            data: std::sync::Arc::new(file),
        });
        let mut ds = crate::drawing::Drawings::default();
        ds.add_underlay(u, 1.0, "plan", None, lv, crate::drawing::Origin::AsIs, ddc_geom::v2(0.0, 0.0));
        ds
    }

    /// A picture of a reference drawing is decoded and written by the worker, in PDF and SVG.
    #[test]
    fn pictures_of_a_drawing_are_printed() {
        let (mut ed, a, _) = two_sheets();
        let mut ds = with_picture(&mut ed, &[a]);
        let dir = temp("pictures");
        let mut p = Print::new(None);
        p.svg = true;
        let mut images = |on: bool, name: &str| {
            ds.list[0].on_sheets = on;
            ed.underlays = ds.on_sheets(0);
            print_to(&ed, true, &p, &[a], &dir.join(name)).unwrap();
            let pdf = std::fs::read(dir.join(name)).unwrap();
            let svg = std::fs::read_to_string(dir.join("A-101 - a.svg")).unwrap();
            let n = b"/Subtype /Image";
            (pdf.windows(n.len()).filter(|w| w == n).count() > 0, svg.contains("<image"))
        };
        assert_eq!(images(false, "none.pdf"), (false, false));
        assert_eq!(images(true, "one.pdf"), (true, true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Units switched or another project opened after the first sheet: the others keep the
    /// reference drawings of the print's own project, unsaved ones too.
    #[test]
    fn a_print_that_moves_to_a_worker_keeps_its_drawings() {
        for other in [false, true] {
            let mut ed = Editor::start_project().unwrap();
            let ids: Vec<i64> =
                ["A-101", "A-102", "A-103"].iter().map(|n| ed.model.add_sheet(&SheetDef::new(n, "s")).unwrap()).collect();
            ed.underlays = with_picture(&mut ed, &ids).on_sheets(0);
            let dir = temp(if other { "keeps_project" } else { "keeps_units" });
            let mut p = Print::new(None);
            p.separate = true;
            p.svg = true;
            let mut job = PrintJob::start(plan_outputs(&ed, &p, &ids, &dir), None, true);
            // the plan of a project with a file is read off this thread first
            let end = Instant::now() + Duration::from_secs(120);
            while job.next == 0 {
                assert!(!job.step(&ed, Duration::ZERO) && Instant::now() < end, "no first sheet");
                std::thread::sleep(Duration::from_millis(1));
            }
            assert_eq!(job.next, 1);
            if other {
                ed.new_project().unwrap();
                ed.underlays = Default::default();
            } else {
                ed.set_units(crate::units::Units::Imperial);
            }
            assert!(!job.step(&ed, Duration::ZERO) && job.away.is_some(), "the rest goes to the worker");
            let end = Instant::now() + Duration::from_secs(120);
            while !job.step(&ed, Duration::ZERO) {
                assert!(Instant::now() < end, "the print did not end");
                std::thread::sleep(Duration::from_millis(1));
            }
            let o = job.into_outcome();
            assert!(o.failures.is_empty() && !o.cancelled && o.files == 6, "{other}: {} files", o.files);
            for n in ["A-101", "A-102", "A-103"] {
                let pdf = std::fs::read(dir.join(format!("{n} - s.pdf"))).unwrap();
                let svg = std::fs::read_to_string(dir.join(format!("{n} - s.svg"))).unwrap();
                let image = b"/Subtype /Image";
                assert!(pdf.windows(image.len()).any(|w| w == image) && svg.contains("<image"), "{n} {other}");
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    /// Without a window the drawings come from the project itself.
    #[test]
    fn a_print_without_a_window_takes_the_stored_drawings() {
        let (mut ed, a, _) = two_sheets();
        let mut ds = with_picture(&mut ed, &[a]);
        ds.persist(&mut ed.model).unwrap();
        let dir = temp("stored");
        let mut p = Print::new(None);
        p.svg = true;
        print_to(&ed, true, &p, &[a], &dir.join("one.pdf")).unwrap();
        assert!(std::fs::read_to_string(dir.join("A-101 - a.svg")).unwrap().contains("<image"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_tiled_print_writes_every_page_at_full_size() {
        let (mut ed, a, _) = two_sheets();
        let mut d = ed.model.sheet(a).unwrap();
        (d.paper, d.landscape) = ("A1".into(), true);
        ed.model.update_sheet(a, &d).unwrap();
        let dir = temp("tiled");
        let mut p = Print::new(None);
        (p.paper, p.tiles) = (Some("A3".into()), true);
        print_to(&ed, false, &p, &[a], &dir.join("set.pdf")).unwrap();
        let bytes = std::fs::read(dir.join("set.pdf")).unwrap();
        assert_eq!(ddc_io::pdf::import::PdfFile::parse(&bytes).unwrap().page_count(), 9);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_reprinted_sheet_keeps_its_number_and_a_set_numbers_its_own() {
        let (mut ed, _, b) = two_sheets();
        let c = ed.model.add_sheet(&SheetDef::new("A-103", "c")).unwrap();
        let set = ed.model.add_sheet_set("S", &[c, b]).unwrap();
        let dir = temp("index");
        let numbers = |p: &Print, ids: &[i64]| -> Vec<(usize, usize)> {
            plan_outputs(&ed, p, ids, &dir).items.iter().map(|i| (i.pos, i.of)).collect()
        };
        let mut p = Print::new(Some(c));
        assert_eq!(numbers(&p, &[c]), [(3, 3)], "the current sheet");
        p.range = 2;
        assert_eq!(numbers(&p, &[b, c]), [(2, 3), (3, 3)], "ticked sheets");
        p.range = 3;
        p.set = Some(set);
        assert_eq!(numbers(&p, &[c, b]), [(1, 2), (2, 2)], "a set");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn svg_per_sheet_with_or_without_the_pdf() {
        let (ed, a, b) = two_sheets();
        let dir = temp("svg");
        let mut p = Print::new(None);
        p.pdf = false;
        p.svg = true;
        let report = print_to(&ed, true, &p, &[a, b], &dir).unwrap();
        assert!(report.contains(&crate::app2_fx::fx("print_files_2")), "{report}");
        for n in ["A-101 - a.svg", "A-102 - b.svg"] {
            let t = std::fs::read_to_string(dir.join(n)).unwrap();
            assert!(t.starts_with("<?xml") && t.contains("<svg") && t.trim_end().ends_with("</svg>"), "{n}");
        }
        assert!(!dir.join("A-101 - a.pdf").exists());
        // with the set's PDF: the SVGs land beside it and count as replaced files
        p.pdf = true;
        let one = dir.join("set.pdf");
        let plan = plan_outputs(&ed, &p, &[a, b], &one);
        assert_eq!(plan.existing().len(), 2);
        let report = print_to(&ed, true, &p, &[a, b], &one).unwrap();
        assert!(one.is_file(), "{report}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_failed_sheet_does_not_stop_the_set_and_is_reported() {
        let (ed, a, b) = two_sheets();
        let dir = temp("partial");
        let mut p = Print::new(None);
        p.separate = true;
        let report = print_to(&ed, true, &p, &[a, 999_999, b], &dir).unwrap();
        assert!(report.contains(&crate::app2_fx::fx("print_files_2")), "{report}");
        assert!(report.contains("999999"), "{report}");
        assert!(dir.join("A-101 - a.pdf").is_file());
        assert!(dir.join("A-102 - b.pdf").is_file());

        // write failure of one sheet: the target is a directory, the other sheets are still issued
        std::fs::remove_file(dir.join("A-101 - a.pdf")).unwrap();
        std::fs::create_dir_all(dir.join("A-101 - a.pdf")).unwrap();
        let report = print_to(&ed, true, &p, &[a, b], &dir).unwrap();
        assert!(report.contains("A-101 a"), "{report}");
        assert!(report.contains(&crate::app2_fx::fx("print_files_1")), "{report}");
        only_temp_free(&dir);

        // shared PDF: without the failed sheet, but with the rest
        p.separate = false;
        let one = dir.join("set.pdf");
        print_to(&ed, true, &p, &[a, 999_999, b], &one).unwrap();
        let bytes = std::fs::read(&one).unwrap();
        let pdf = ddc_io::pdf::import::PdfFile::parse(&bytes).unwrap();
        assert_eq!(pdf.page_count(), 2);
        only_temp_free(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn nothing_written_is_an_error_with_the_reason() {
        let (ed, _, _) = two_sheets();
        let dir = temp("none");
        let p = Print::new(None);
        let e = print_to(&ed, true, &p, &[999_999], &dir.join("x.pdf")).unwrap_err();
        assert!(e.contains("999999"), "{e}");
        assert!(!dir.join("x.pdf").exists());
        only_temp_free(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Without threads the sheets are written between frames and the PDF is a download.
    #[test]
    fn the_page_prints_a_pdf_download() {
        crate::web_files::play(true);
        crate::web_files::downloaded();
        let (ed, a, b) = two_sheets();
        let target = crate::file_pick::Dlg::new().add_filter("PDF", &["pdf"]).set_file_name("set").save_file().unwrap();
        let plan = plan_outputs(&ed, &Print::new(None), &[a, b], &target);
        let mut job = PrintJob::start(plan, None, true);
        let mut frames = 0;
        while !job.step(&ed, Duration::ZERO) {
            frames += 1;
            assert!(frames < 50, "the print never ended");
        }
        let o = job.into_outcome();
        assert_eq!((o.files, o.cancelled, o.clean()), (1, false, true), "{}", o.report(false));
        let mut app = crate::shell::EditorApp::new(ed, None, "test".into());
        crate::file_pick::frame(&mut app, &egui::Context::default());
        let got = crate::web_files::downloaded();
        crate::web_files::play(false);
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].0, "set.pdf");
        assert!(got[0].1.starts_with(b"%PDF") && got[0].1.len() > 500);
    }

    #[test]
    fn cancel_leaves_no_partial_pdf() {
        let (ed, a, b) = two_sheets();
        let dir = temp("cancel");
        let target = dir.join("set.pdf");
        let p = Print::new(None);
        let plan = plan_outputs(&ed, &p, &[a, b], &target);
        let mut job = PrintJob::start(plan, None, true);
        job.cancel();
        assert!(job.is_cancelling());
        while !job.step(&ed, Duration::ZERO) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let o = job.into_outcome();
        assert!(o.cancelled);
        assert_eq!(o.files, 0);
        assert!(!target.exists());
        only_temp_free(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A sheet stopped by Cancel is no failure of the print and is not counted as done.
    #[test]
    fn a_cancelled_sheet_is_not_reported_as_failed() {
        use ddc_geom::cancel::{scope, Token};
        let (ed, a, b) = two_sheets();
        let dir = temp("cancel-compose");
        let plan = plan_outputs(&ed, &Print::new(None), &[a, b], &dir.join("set.pdf"));
        let mut job = PrintJob::start(plan, None, true);
        let tok = Token::new();
        tok.cancel();
        // a stop that is not the job's own is still a failure of that sheet
        scope(&tok, || job.compose_next(&ed));
        assert_eq!((job.out.failures.len(), job.done), (1, 1));
        job.cancel();
        scope(&tok, || job.compose_next(&ed));
        assert_eq!((job.out.failures.len(), job.done), (1, 1));
        drop(job);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn locked_sheet_pdf_saved_as_free_name() {
        use std::os::windows::fs::OpenOptionsExt;
        let (ed, a, b) = two_sheets();
        let dir = temp("locked");
        let mut p = Print::new(None);
        p.separate = true;
        let locked = dir.join("A-101 - a.pdf");
        std::fs::write(&locked, b"old").unwrap();
        // opened without delete/replace sharing, as in a viewer
        let held = std::fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(&locked)
            .unwrap();
        let plan = plan_outputs(&ed, &p, &[a, b], &dir);
        let mut job = PrintJob::start(plan, None, true);
        while !job.step(&ed, Duration::ZERO) {
            std::thread::sleep(Duration::from_millis(1));
        }
        let o = job.into_outcome();
        assert_eq!(o.files, 2);
        assert!(o.failures.is_empty());
        assert_eq!(o.saved_as, vec![dir.join("A-101 - a-1.pdf")]);
        assert!(dir.join("A-101 - a-1.pdf").is_file());
        assert_eq!(std::fs::read(&locked).unwrap(), b"old");
        let report = o.report(false);
        assert!(report.contains("A-101 - a-1.pdf"), "{report}");
        only_temp_free(&dir);
        drop(held);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sheet_failure_text_is_localized_ru_en() {
        let mut cases = vec![
            (
                std::io::Error::from(std::io::ErrorKind::PermissionDenied),
                IoKind::Denied,
            ),
            (
                std::io::Error::from(std::io::ErrorKind::NotFound),
                IoKind::Missing,
            ),
        ];
        #[cfg(windows)]
        cases.extend([
            (std::io::Error::from_raw_os_error(32), IoKind::Locked),
            (std::io::Error::from_raw_os_error(33), IoKind::Locked),
            (std::io::Error::from_raw_os_error(112), IoKind::Full),
        ]);
        #[cfg(unix)]
        cases.push((std::io::Error::from_raw_os_error(28), IoKind::Full));
        for (e, kind) in cases {
            assert_eq!(io_kind(&e), kind);
            let raw = e.to_string();
            let (ru, en) = (io_text(true, kind, &raw), io_text(false, kind, &raw));
            assert_ne!(ru, en);
            for t in [&ru, &en] {
                assert!(!t.contains("os error") && !t.starts_with("sheets."), "{t}");
            }
        }
        // an unknown cause is kept as the system text
        assert_eq!(io_text(false, IoKind::Other, "raw"), "raw");
        let f = Failure::Io {
            label: "A-1 x".into(),
            kind: IoKind::Locked,
            raw: "os error 32".into(),
        };
        assert!(f.text(false).starts_with("A-1 x: "));
    }

    #[test]
    fn cancel_leaves_no_tmp_files() {
        let (ed, a, b) = two_sheets();
        let dir = temp("cancel_tmp");
        let mut p = Print::new(None);
        p.separate = true;
        let plan = plan_outputs(&ed, &p, &[a, b], &dir);
        let mut job = PrintJob::start(plan, None, true);
        job.step(&ed, Duration::ZERO);
        job.cancel();
        while !job.step(&ed, Duration::ZERO) {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(job.into_outcome().cancelled);
        only_temp_free(&dir);
        // a rename failure on the fallback path also leaves no temporary files
        let busy = dir.join("busy.pdf");
        std::fs::create_dir_all(&busy).unwrap();
        assert!(write_or_beside(&busy, b"x").is_err());
        only_temp_free(&dir);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The window cancels a print on the worker between two sheets, while the file writer has
    /// nothing to write: the print still ends and leaves no file.
    #[test]
    fn a_cancel_between_sheets_ends_a_print_on_the_worker() {
        let (ed, a, b) = two_sheets();
        let dir = temp("cancel_away");
        let plan = plan_outputs(&ed, &Print::new(None), &[a, b], &dir.join("set.pdf"));
        let mut job = PrintJob::start(plan, None, true);
        let end = Instant::now() + Duration::from_secs(60);
        assert!(!job.turn(&ed));
        while job.done == 0 {
            assert!(Instant::now() < end, "the first sheet was not written");
            job.drain();
            std::thread::sleep(Duration::from_millis(1));
        }
        // all the window's side can do once the job has moved
        job.cancel.store(true, Ordering::Relaxed);
        while !job.turn(&ed) {
            assert!(Instant::now() < end, "the cancelled print did not end");
            std::thread::sleep(Duration::from_millis(1));
        }
        assert!(job.into_outcome().cancelled);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn progress_counts_every_sheet() {
        let (ed, a, b) = two_sheets();
        let dir = temp("progress");
        let mut p = Print::new(None);
        p.separate = true;
        let plan = plan_outputs(&ed, &p, &[a, b], &dir);
        let mut job = PrintJob::start(plan, None, true);
        // one step with a zero budget assembles one sheet, not the whole batch
        job.step(&ed, Duration::ZERO);
        assert_eq!(job.next, 1);
        while !job.step(&ed, Duration::ZERO) {
            std::thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(job.progress().0, job.progress().1);
        let o = job.into_outcome();
        assert!(o.clean() && !o.cancelled);
        assert_eq!(o.files, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn catalog_has_the_strings_sheets_print_on_paper() {
        for k in [
            "as_indicated",
            "revisions",
            "rev_mark",
            "rev_date",
            "rev_desc",
            "rev_by",
            "no_data",
            "continued",
            "rows_hidden",
            "warn_hidden",
            "warn_clipped",
            "warn_heavy",
            "warn_simpler",
            "warn_revisions",
            "sheet_list",
            "col_sheet",
            "col_name",
            "col_rev",
            "col_date",
            "lines",
            "line",
            "weight",
            "l_cut",
            "l_outline",
            "l_thin",
            "l_hatch",
            "l_dim",
            "materials",
            "material",
            "wall_types",
            "type",
            "thickness",
            "layers",
        ] {
            let key = format!("sheets.paper.{k}");
            assert_ne!(msg(true, &key, &[]), key);
            assert_ne!(msg(false, &key, &[]), key);
        }
    }
}
