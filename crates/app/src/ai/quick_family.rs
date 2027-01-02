// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The quick family in the session: the chat tool `family_quick` and the button. The request and
//! the repair live in `ddc_ai::family_quick`; here the project checks the text and takes the draft.

use super::fmt::{self, Out};
use super::fam_tools::{grey_parts_by, project_def};
use super::session::{Core, Done, FromWorker};
use ddc_ai::family_draft::{draft, Drafted, Refusal};
use ddc_ai::family_quick::{self as fq, Ask, Link, Ran, Why};
use ddc_ai::registry::{CmdError, ErrorCode};
use ddc_ai::{CallCx, CancelToken, Conversation, ConvoEvent, Mode, Profile, Provider, ToolHost, TurnEnd};
use ddc_model::Model;
use serde_json::{json, Value as J};
use std::sync::Arc;

pub const AGENT_NOTE: &str = "family_quick spends the person's model key: write the text and call family_draft";

/// Checked drafts kept for `load_family` with `draft`.
const KEPT: usize = 32;

/// The connections the quick family may use.
pub struct Links {
    pub own: Link,
    pub cheap: Option<Link>,
}

impl Links {
    pub fn new(provider: Arc<dyn Provider>, profile: Profile) -> Self {
        Links { own: Link { provider, profile }, cheap: None }
    }

    fn used(&self) -> Link {
        self.cheap.as_ref().unwrap_or(&self.own).clone()
    }
}

/// The checked drafts of the conversation, oldest first, and the names of those let go.
#[derive(Debug, Default)]
pub struct Drafts {
    kept: Vec<(String, String)>,
    gone: std::collections::BTreeSet<String>,
    /// Open in the family editor when the turn began and not loaded.
    open: std::collections::BTreeSet<String>,
    /// Those of `kept` whose text is the person's own.
    person: std::collections::BTreeSet<String>,
    /// Drafts the person gave another name in the family editor, and that name.
    renamed: std::collections::BTreeMap<String, String>,
}

impl Drafts {
    fn forget_oldest(&mut self) {
        let old = self.kept.remove(0).0;
        self.open.remove(&old);
        self.person.remove(&old);
        self.gone.insert(old);
    }

    /// Takes a text from the family editor. The order stays: it is no newer draft.
    fn adopt(&mut self, id: &str, text: String) {
        self.gone.remove(id);
        self.renamed.remove(id);
        if let Some(k) = self.kept.iter_mut().find(|k| k.0 == id) {
            k.1 = text;
            return;
        }
        if self.kept.len() >= KEPT {
            self.forget_oldest();
        }
        self.kept.insert(0, (id.to_string(), text));
    }
}

/// A family text as the family editor holds it.
fn plain(text: &str) -> String {
    ddc_geom::component::doc::FamDoc::new(text).text().to_string()
}

/// Whether the project's text `def` is what loading `text` writes.
pub(crate) fn same_family(def: &str, text: &str) -> bool {
    let def = plain(def);
    def == plain(text) || def == plain(&super::tools_write::as_loaded(text))
}

/// A family text open in the family editor and not loaded, as the person left it.
#[derive(Clone, Debug, PartialEq)]
pub struct OpenText {
    pub id: String,
    pub text: String,
    /// The text the tab was opened with.
    pub made: String,
    /// The name it had before the person changed it in the text.
    pub was: Option<String>,
}

/// The sizes of the family's first type in the person's units, to read beside "it is ready".
fn sizes_shown(text: &str, units: crate::units::Units) -> String {
    use ddc_geom::component::{Family, Kind, Value};
    let Ok(f) = Family::parse(text) else { return String::new() };
    let set = f.types.first().map(|t| t.values.clone()).unwrap_or_default();
    let of = |p: &ddc_geom::component::Param| {
        let v = set.iter().find(|v| v.0 == p.name).map_or(&p.default, |v| &v.1);
        match (p.kind, v) {
            (Kind::Length, Value::Num(x)) => Some(format!("{} {}", f.label(&p.name), crate::units::display_length(*x, units))),
            _ => None,
        }
    };
    super::fam_find::numbers(&f).into_iter().filter_map(of).take(SIZES).collect::<Vec<_>>().join(", ")
}

/// Sizes said of a made family at most.
const SIZES: usize = 8;

/// How a draft that is no longer kept is read again.
const REREAD: &str = "these drafts are no longer kept: if one was loaded into the project, read it with family_read name; otherwise write its text again with family_draft";

impl Core {
    pub fn keep_draft(&mut self, id: &str, text: &str) {
        let d = &mut self.fam_drafts;
        d.gone.remove(id);
        d.person.remove(id);
        d.renamed.remove(id);
        d.kept.retain(|k| k.0 != id);
        d.kept.push((id.to_string(), text.to_string()));
        while d.kept.len() > KEPT {
            d.forget_oldest();
        }
    }

    /// The texts open in the family editor before a turn: one the person changed takes the place
    /// of the assistant's, so the next request builds on it.
    pub(super) fn take_open_texts(&mut self, mut open: Vec<OpenText>) {
        self.fam_drafts.open.clear();
        for o in &open {
            let Some(was) = o.was.as_ref().filter(|w| **w != o.id) else { continue };
            // a project family of the old name is still there: the tab holds another one now
            if project_def(&self.ed.model, was).is_none() {
                let d = &mut self.fam_drafts;
                d.kept.retain(|k| k.0 != *was);
                d.person.remove(was);
                d.renamed.insert(was.clone(), o.id.clone());
            }
        }
        // of two tabs of one family the text the person changed comes last and stands
        open.sort_by_key(|o| plain(&o.text) != plain(&o.made));
        for o in open {
            let now = plain(&o.text);
            if project_def(&self.ed.model, &o.id).is_some_and(|p| same_family(&p, &now)) {
                continue;
            }
            let as_made = plain(&o.made) == now;
            let d = &mut self.fam_drafts;
            let stands = match d.kept.iter().find(|k| k.0 == o.id) {
                // the tab may hold an earlier draft the person never touched
                Some(k) => plain(&k.1) == now || (as_made && !d.person.contains(&o.id)),
                None => false,
            };
            if !stands {
                d.adopt(&o.id, now);
                if as_made {
                    d.person.remove(&o.id);
                } else {
                    d.person.insert(o.id.clone());
                }
            }
            self.fam_drafts.open.insert(o.id);
        }
    }

    /// The text of a draft that is open in the family editor and not loaded. An agent outside the
    /// chat reads the project: what is open is told before a turn of the chat only.
    pub(super) fn unloaded_text(&self, id: &str) -> Option<String> {
        (!self.fam_from_agent && self.fam_drafts.open.contains(id)).then(|| self.kept_draft(id)).flatten()
    }

    /// The text a change of family `id` starts from.
    pub(super) fn current_text(&self, id: &str) -> Option<String> {
        self.unloaded_text(id).or_else(|| project_def(&self.ed.model, id)).or_else(|| self.kept_draft(id))
    }

    /// Whether the kept text of `id` is the person's own, which no check has passed yet.
    pub(super) fn draft_unchecked(&self, id: &str) -> bool {
        self.fam_drafts.person.contains(id)
    }

    /// The plan loads this family: from here on its text is the one in the project.
    pub(super) fn draft_loaded(&mut self, id: Option<&str>, def: &str) {
        if let Some(id) = id {
            self.fam_drafts.open.remove(id);
        }
        if let Ok(f) = ddc_geom::component::Family::parse(def) {
            self.fam_drafts.open.remove(&f.name);
        }
    }

    /// For the turn's note: the families open in the editor and not loaded; empty without one.
    pub(super) fn open_note(&self) -> String {
        let open = &self.fam_drafts.open;
        if open.is_empty() {
            return String::new();
        }
        let names: Vec<String> = open.iter().map(|n| fmt::text(n)).collect();
        let renamed: Vec<String> = self
            .fam_drafts
            .renamed
            .iter()
            .filter(|(_, to)| open.contains(*to))
            .map(|(was, to)| format!("{} is {} now", fmt::text(was), fmt::text(to)))
            .collect();
        let renamed = match renamed.is_empty() {
            true => String::new(),
            false => format!(" families_renamed_by_person={}", json!(renamed)),
        };
        format!(
            "{renamed} families_open_not_loaded={}: their text in the family editor stands, the project does not have it yet and the person may have changed it; before you change one read it with family_read, and send only the lines asked for (family_draft with base_family and patch)",
            json!(names)
        )
    }

    /// `family_draft` arguments with the text a patch edits, when this request has none yet: the
    /// named family, else the only one open and not loaded. A draft that is no project family is
    /// no `base_family`.
    pub(super) fn patch_base(&self, a: &J, has_text: bool) -> Result<J, String> {
        let mut a = a.clone();
        let named = a["base_family"].as_str().map(str::to_string);
        if let Some(why) = named.as_ref().and_then(|n| self.renamed(n)) {
            return Err(CmdError::wire(ErrorCode::NotFound, why));
        }
        if !a["patch"].is_null() && a["text"].is_null() && !has_text {
            let open = &self.fam_drafts.open;
            // an agent outside the chat never edits a draft it did not name
            let guess = named.is_none() && !self.fam_from_agent;
            if guess && open.len() > 1 {
                let names: Vec<String> = open.iter().map(|n| fmt::text(n)).collect();
                return Err(CmdError::wire(
                    ErrorCode::InvalidArgs,
                    format!("more than one family is open and not loaded: {}; name the one to change in base_family", names.join(", ")),
                ));
            }
            let id = named.or_else(|| open.iter().next().filter(|_| guess).cloned());
            if let Some((id, text)) = id.and_then(|id| self.current_text(&id).map(|t| (id, t))) {
                a["text"] = json!(text);
                a["base_family"] = json!(id);
            }
        }
        let only_draft = |b: &str| project_def(&self.ed.model, b).is_none() && self.kept_draft(b).is_some();
        if a["base_family"].as_str().is_some_and(only_draft) {
            if let Some(o) = a.as_object_mut() {
                o.remove("base_family");
            }
        }
        Ok(a)
    }

    /// Why nothing has the name `id` any more, when the person gave that draft another one.
    fn renamed(&self, id: &str) -> Option<String> {
        let to = self.fam_drafts.renamed.get(id).filter(|_| self.current_text(id).is_none())?;
        Some(format!("draft {} is {} now: the person renamed it in the family editor", fmt::text(id), fmt::text(to)))
    }

    pub fn kept_draft(&self, id: &str) -> Option<String> {
        self.fam_drafts.kept.iter().find(|k| k.0 == id).map(|k| k.1.clone())
    }

    /// For a reply to the agent: which drafts were let go; `None` while all are kept.
    pub(super) fn forgotten_drafts(&self) -> Option<J> {
        let gone = &self.fam_drafts.gone;
        (!gone.is_empty()).then(|| json!({ "names": gone, "note": REREAD }))
    }

    /// Why `id` cannot be read, when it was a draft that was let go.
    pub(super) fn forgotten(&self, id: &str) -> Option<String> {
        let gone = || self.fam_drafts.gone.contains(id).then(|| format!("draft {}: {REREAD}", fmt::text(id)));
        self.renamed(id).or_else(gone)
    }
}

fn check(m: &Model, text: &str, base: Option<&str>) -> Result<Drafted, Refusal> {
    let look = |n: &str| Ok(m.material_look(n).map_err(|e| e.to_string())?.is_some());
    check_by(text, base, &|n| project_def(m, n), &look)
}

/// The check of a draft, and every visible body must show a look. `known` gives the text of a
/// project family, `look` says whether a material has a look.
pub(crate) fn check_by(
    text: &str,
    base: Option<&str>,
    known: &dyn Fn(&str) -> Option<String>,
    look: &dyn Fn(&str) -> Result<bool, String>,
) -> Result<Drafted, Refusal> {
    let mut args = json!({ "text": text });
    if let Some(b) = base {
        args["base_family"] = json!(b);
    }
    let d = draft(&args, known)?;
    let grey = grey_parts_by(&d.text, look).unwrap_or_default();
    if grey.is_empty() {
        return Ok(d);
    }
    let findings: Vec<J> = grey
        .iter()
        .map(|(part, mat)| {
            let lines: Vec<usize> = text
                .lines()
                .enumerate()
                .filter(|(_, l)| l.split_whitespace().nth(1) == Some(part.as_str()))
                .map(|(i, _)| i + 1)
                .collect();
            json!({
                "code": "no_look", "severity": "error", "lines": lines,
                "msg": format!("body {part}: material \"{mat}\" has no look"),
                "hint": "use mat(...) with a listed material",
            })
        })
        .collect();
    Err(Refusal::DraftInvalid(json!({ "ok": false, "findings": findings })))
}

/// Names of the project materials that have a look.
pub(crate) fn looked_materials(m: &Model) -> Vec<String> {
    let all = m.materials().unwrap_or_default().into_iter().map(|x| x.spec.name);
    all.filter(|n| matches!(m.material_look(n), Ok(Some(_)))).collect()
}

fn ask(c: &Core, brief: &str, base: Option<&str>, target: Vec<String>) -> Ask {
    let m = &c.ed.model;
    let base = base.and_then(|b| c.current_text(b));
    Ask { brief: brief.to_string(), materials: looked_materials(m), target, base, like: None }
}

fn run(c: &Core, a: &Ask, base: Option<&str>, cancel: &CancelToken, ev: &mut dyn FnMut(ConvoEvent)) -> Ran {
    let link = c.quick.used();
    fq::run(&link, a, &|t| check(&c.ed.model, t, base), cancel, ev)
}

/// The chat tool: the draft goes to the family editor as with `family_draft`.
pub fn family_quick(c: &mut Core, a: &J, cx: &CallCx<'_>) -> Result<Done, String> {
    if cx.actor != ddc_ai::convo::ACTOR_CHAT {
        return Err(CmdError::wire(ErrorCode::NotAllowed, AGENT_NOTE));
    }
    let brief = a["brief"].as_str().ok_or("brief must be text")?;
    let base = a["base_family"].as_str();
    if let Some(b) = base.filter(|b| c.current_text(b).is_none()) {
        return Err(match c.renamed(b) {
            Some(why) => CmdError::wire(ErrorCode::NotFound, why),
            None => Refusal::UnknownFamily(b.to_string()).wire(),
        });
    }
    let target = a["target"].as_array().into_iter().flatten().filter_map(|t| t.as_str().map(str::to_string)).collect();
    let ask = ask(c, brief, base, target);
    // a draft that was never loaded is changed under its own name
    let base = base.filter(|b| project_def(&c.ed.model, b).is_some());
    let ran = run(c, &ask, base, cx.cancel, &mut |e| match e {
        ConvoEvent::Sent(s) => c.send(FromWorker::Sent(s)),
        ConvoEvent::Progress { tokens } => c.send(FromWorker::Progress { tokens }),
        _ => {}
    });
    let requests = ran.steps.len();
    c.side.extend(ran.steps);
    let d = ran.end.map_err(|w| {
        let code = if w == Why::Cancelled { ErrorCode::Cancelled } else { ErrorCode::Failed };
        CmdError::wire(
            code,
            format!("the quick family did not work: {}. Say so, then write it with family_reference and family_draft.", w.words()),
        )
    })?;
    c.keep_draft(&d.name, &d.text);
    // an earlier text of this name in the same request is not the draft any more
    c.fam_repair.state(cx.actor, web_time::Instant::now()).passed(&d.text);
    c.send(FromWorker::FamilyDraft {
        name: d.name.clone(),
        text: d.text.clone(),
        base_family: d.base_family.clone(),
        repair: (requests.saturating_sub(1) as u32, 0),
        queued: false,
    });
    let mut o = Out::new(c.max_chars);
    if let Some(f) = c.forgotten_drafts() {
        o.put("forgotten_drafts", &f);
    }
    o.put("draft_id", &json!(d.name))
        .put("status", &json!("draft"))
        .put("in_project", &json!(false))
        .put("report", &d.report)
        .put("sizes", &super::fam_tools::sizes_told(&d.text))
        .put("requests", &json!(requests));
    Ok(o.finish().into())
}

/// The button: one request, then the draft is planned as `load_family` plans it. `None`: it did
/// not work, the person was told why, and the normal turn follows with these requests counted.
pub fn turn(c: &mut Core, conv: &mut Conversation, text: &str, ev: &mut dyn FnMut(ConvoEvent)) -> Option<TurnEnd> {
    let cat = ddc_ui::Catalog::new(ddc_ui::i18n::current());
    let cancel = conv.cancel_token();
    let target = c.selection_keys().iter().map(|k| format!("{}:{}", k.table(), k.id)).collect();
    let ask = ask(c, text, None, target);
    let ran = run(c, &ask, None, &cancel, ev);
    let planned = ran.end.and_then(|d| {
        c.keep_draft(&d.name, &d.text);
        let cx = CallCx { mode: Mode::Propose, cancel: &cancel, actor: ddc_ai::convo::ACTOR_CHAT, lang: c.lang };
        let args = json!({ "title": d.name, "why": fmt::clip(text.trim(), 200), "draft": d.name });
        let out = ToolHost::call(c, "load_family", &args, &cx);
        if out.is_error {
            return Err(if cancel.is_cancelled() { Why::Cancelled } else { Why::Invalid(json!(out.text)) });
        }
        Ok((d.name, sizes_shown(&d.text, c.view.units)))
    });
    match planned {
        Ok((name, sizes)) => {
            let mut reply = cat.tf("ai.quick.done", &[("name", &name)]);
            if !sizes.is_empty() {
                reply.push_str(&format!("\n\n{sizes}"));
            }
            Some(conv.answer_aside(text.to_string(), ran.steps, &reply, ev))
        }
        Err(why) => {
            if why != Why::Cancelled {
                ev(ConvoEvent::Text(cat.tf("ai.quick.fallback", &[("why", &cat.t(why.key()))]) + "\n\n"));
            }
            conv.queue_side(ran.steps);
            None
        }
    }
}
