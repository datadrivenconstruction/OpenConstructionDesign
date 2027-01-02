// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The family tools' one contract, shared by the chat, the agent surface and tests: a family
//! definition text is data. It is checked by the geom pipeline (`component::validate`), its
//! nested families are resolved against the project, and only a text that passes becomes a
//! draft for the family editor. The model and its journal are not touched here.

use crate::catalog::{MAX_FAMILY_NAME, MAX_FAMILY_TEXT};
use crate::refusal;
use ddc_model::refusal::{Refusal as Typed, RefusalCode};
use ddc_geom::component::validate::{Report, Severity};
use ddc_geom::component::ddcf;
use serde_json::{json, Value as J};

/// A refusal with a stable kind (`draft_invalid`, `text_too_large`, `name_taken`,
/// `unknown_family`) riding on one of the existing error codes.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// The text failed the pipeline: the report says where and why.
    DraftInvalid(J),
    TextTooLarge { bytes: usize },
    NameTaken(String),
    UnknownFamily(String),
}

impl Refusal {
    pub fn kind(&self) -> &'static str {
        match self {
            Refusal::DraftInvalid(_) => "draft_invalid",
            Refusal::TextTooLarge { .. } => "text_too_large",
            Refusal::NameTaken(_) => "name_taken",
            Refusal::UnknownFamily(_) => "unknown_family",
        }
    }

    pub fn code(&self) -> RefusalCode {
        match self {
            Refusal::DraftInvalid(_) => RefusalCode::DraftInvalid,
            Refusal::TextTooLarge { .. } => RefusalCode::TextTooLarge,
            Refusal::NameTaken(_) => RefusalCode::NameTaken,
            Refusal::UnknownFamily(_) => RefusalCode::UnknownFamily,
        }
    }

    /// The typed refusal the registry and the UI read: code, its text key, arguments, and the
    /// report (a `draft_invalid`) or the words of the failure as detail.
    pub fn typed(&self) -> Typed {
        let r = refusal::of(self.code());
        match self {
            Refusal::DraftInvalid(rep) => r.detail(rep.to_string()),
            Refusal::TextTooLarge { bytes } => r
                .arg("n", bytes.to_string())
                .arg("max", MAX_FAMILY_TEXT.to_string())
                .detail(format!("{bytes} bytes, at most {MAX_FAMILY_TEXT}")),
            Refusal::NameTaken(n) => r
                .arg("name", n.clone())
                .detail(format!("a project family named '{n}' exists; set base_family to edit it")),
            Refusal::UnknownFamily(n) => r
                .arg("name", n.clone())
                .detail(format!("no project family '{n}'")),
        }
    }

    /// The handler's failure text: the wire form of the typed refusal.
    pub fn wire(&self) -> String {
        refusal::wire(&self.typed())
    }
}

pub fn report_json(r: &Report) -> J {
    let findings: Vec<J> = r
        .findings
        .iter()
        .map(|f| {
            json!({
                "code": f.code,
                "severity": if f.severity == Severity::Error { "error" } else { "warn" },
                "lines": f.lines,
                "msg": f.msg,
                "hint": f.hint,
            })
        })
        .collect();
    json!({
        "ok": r.ok,
        "findings": findings,
        "stats": {
            "lines": r.stats.lines, "bodies": r.stats.bodies, "types": r.stats.types,
            "params": r.stats.params, "stage": r.stats.stage, "ms": r.stats.ms,
        },
    })
}

/// The report of `text`; a text the parser refuses also carries `at`: the `line:col` of the
/// offending token from `ddcf::check`, so a repair loop knows where to edit.
fn report_at(text: &str, r: &Report) -> J {
    let mut j = report_json(r);
    if !r.ok {
        if let Err(e) = ddcf::check(text) {
            j["at"] = json!({ "line": e.line, "col": e.col, "msg": e.msg });
        }
    }
    j
}

/// A bend that does not fit is only warned of where a family already stands; a definition the
/// assistant writes is refused until its radius fits.
fn bend_refused(report: &mut J) -> bool {
    let mut any = false;
    for f in report["findings"].as_array_mut().into_iter().flatten() {
        if f["msg"].as_str().is_some_and(|m| m.contains(ddc_geom::component::BEND_UNFIT)) {
            f["severity"] = json!("error");
            f["hint"] = json!("Give round(r) no more than the largest radius named, round(r, whole) if the note offers it, or longer legs.");
            any = true;
        }
    }
    if any {
        report["ok"] = json!(false);
    }
    any
}

fn too_large(text: &str) -> Result<(), Refusal> {
    if text.len() > MAX_FAMILY_TEXT {
        return Err(Refusal::TextTooLarge { bytes: text.len() });
    }
    Ok(())
}

/// `family_validate`: the report of a text, nothing kept.
pub fn check(text: &str) -> Result<J, Refusal> {
    too_large(text)?;
    let text = &ddc_geom::component::parts::embed(text);
    let mut report = report_at(text, &crate::family_check::report(text));
    bend_refused(&mut report);
    Ok(report)
}

/// Precise mode: every dimension value needs a `source`; the missing ones become error
/// findings of `report` (true when any is missing).
fn precise_refuses(text: &str, report: &mut J) -> bool {
    let Ok(f) = ddcf::check(text) else {
        return false;
    };
    let missing = f.unsourced_dimensions();
    if missing.is_empty() {
        return false;
    }
    let line_of = |p: &str| {
        text.lines()
            .position(|l| {
                let mut w = l.split_whitespace();
                w.next() == Some("param") && w.next() == Some(p)
            })
            .map_or(vec![], |i| vec![i + 1])
    };
    let found: Vec<J> = missing
        .iter()
        .map(|p| {
            json!({
                "code": "missing_source",
                "severity": "error",
                "lines": line_of(p),
                "msg": format!("precise mode: dimension '{p}' has no source"),
                "hint": format!("add: source {p} url=\"<link>\" page=<n> quote=\"<text>\" conf=<0..1>"),
            })
        })
        .collect();
    report["ok"] = json!(false);
    if let Some(a) = report["findings"].as_array_mut() {
        a.extend(found);
    }
    true
}

/// An accepted draft.
#[derive(Clone, Debug, PartialEq)]
pub struct Drafted {
    /// The draft's name, which is also its id: the editor keeps drafts by name.
    pub name: String,
    /// The text as the editor takes it: project families it nests are embedded as `begin … end`.
    pub text: String,
    pub base_family: Option<String>,
    /// The report of an accepted draft (`ok`; warnings may remain).
    pub report: J,
}

/// The text `draft` checks. Nests name project families or blocks of this text; the project's
/// are embedded, once each.
pub fn embedded(text: &str, project: &dyn Fn(&str) -> Option<String>) -> Result<String, Refusal> {
    let mut text = text.to_string();
    let mut seen: Vec<String> = vec![];
    while let Err(e) = ddcf::check(&text) {
        let Some(fam) = e
            .msg
            .split_once("no nested family '")
            .and_then(|(_, r)| r.split_once('\''))
            .map(|(f, _)| f.to_string())
        else {
            break;
        };
        if seen.contains(&fam) {
            break;
        }
        let part = || ddc_geom::component::parts::source(&fam).map(str::to_string);
        let Some(def) = project(&fam).or_else(part) else {
            return Err(Refusal::UnknownFamily(fam));
        };
        text = format!("{}\nbegin\n{}\nend\n", text.trim_end(), def.trim());
        too_large(&text)?;
        seen.push(fam);
    }
    Ok(text)
}

/// Whether the only errors are missing header lines; they are turned into warnings then.
fn header_only(report: &mut J) -> bool {
    let Some(list) = report["findings"].as_array_mut() else { return false };
    if list.iter().any(|f| f["severity"] == "error" && f["code"] != "missing_meta") {
        return false;
    }
    let mut any = false;
    for f in list.iter_mut().filter(|f| f["severity"] == "error") {
        f["severity"] = json!("warn");
        any = true;
    }
    if any {
        report["ok"] = json!(true);
    }
    any
}

/// The report of a text a draft may have, or the refusal: what [`draft`] asks of the text itself.
pub fn passes(text: &str) -> Result<J, Refusal> {
    let rep = crate::family_check::report(text);
    let mut report = report_at(text, &rep);
    // header lines are told, not demanded: saving without them is allowed, placing asks no more
    let header_only = header_only(&mut report);
    if bend_refused(&mut report) || !(rep.ok || header_only) {
        return Err(Refusal::DraftInvalid(report));
    }
    Ok(report)
}

/// `family_draft`. `project` gives the definition text of a project family by name.
pub fn draft(args: &J, project: &dyn Fn(&str) -> Option<String>) -> Result<Drafted, Refusal> {
    let text = args["text"].as_str().unwrap_or_default();
    too_large(text)?;
    let base = args["base_family"].as_str().map(str::to_string);
    if let Some(b) = &base {
        if project(b).is_none() {
            return Err(Refusal::UnknownFamily(b.clone()));
        }
    }
    let text = embedded(text, project)?;
    let mut report = passes(&text)?;
    if args["precise"].as_bool() == Some(true) && precise_refuses(&text, &mut report) {
        return Err(Refusal::DraftInvalid(report));
    }
    let own = ddcf::check(&text).map(|f| f.name).unwrap_or_default();
    let name: String = args["name"]
        .as_str()
        .map(str::to_string)
        .unwrap_or(own)
        .chars()
        .take(MAX_FAMILY_NAME)
        .collect();
    if name.trim().is_empty() {
        return Err(Refusal::DraftInvalid(report));
    }
    if project(&name).is_some() && base.as_deref() != Some(name.as_str()) {
        return Err(Refusal::NameTaken(name));
    }
    Ok(Drafted {
        name,
        text,
        base_family: base,
        report,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    pub const DESK: &str = "family Desk\ncategory furniture\nparam Width length type 1200mm\nparam Depth length type 600mm\nparam Height length type 740mm\nref Left x = -Width / 2\nref Right x = Width / 2\nref Front y = -Depth / 2\nref Back y = Depth / 2\nextrude Board rect(Left, Front, Right, Back) z(Height - 40mm, Height)\n";

    fn none(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn valid_text_becomes_a_draft() {
        let d = draft(&json!({ "text": DESK }), &none).unwrap();
        assert_eq!((d.name.as_str(), d.report["ok"].clone()), ("Desk", json!(true)));
        assert_eq!(d.text, DESK);
    }

    #[test]
    fn precise_mode_refuses_unsourced_dimensions() {
        assert!(draft(&json!({ "text": DESK, "precise": false }), &none).is_ok());
        let Err(Refusal::DraftInvalid(r)) = draft(&json!({ "text": DESK, "precise": true }), &none)
        else {
            panic!("precise draft without sources must be refused");
        };
        assert_eq!(r["ok"], false);
        let codes: Vec<&str> = r["findings"].as_array().unwrap().iter()
            .filter(|f| f["code"] == "missing_source").filter_map(|f| f["msg"].as_str()).collect();
        assert_eq!(codes.len(), 3, "{r}");
        assert!(codes[0].contains("Width"));
        let src = |p: &str| format!("source {p} url=\"https://ex.com/desk.pdf\" page=2 quote=\"{p}\" conf=0.9
");
        let cited = format!("{DESK}{}{}{}", src("Width"), src("Depth"), src("Height"));
        let d = draft(&json!({ "text": cited, "precise": true }), &none).unwrap();
        assert_eq!(ddcf::check(&d.text).unwrap().sources.len(), 3);
    }

    #[test]
    fn invalid_draft_returns_report() {
        let bad = DESK.replace("Back)", "Nowhere)");
        let r = draft(&json!({ "text": bad }), &none).unwrap_err();
        let Refusal::DraftInvalid(rep) = &r else { panic!("{r:?}") };
        assert_eq!(rep["ok"], json!(false));
        assert_eq!(rep["findings"][0]["code"], json!("unknown_ref"));
        assert_eq!(rep["findings"][0]["lines"], json!([10]));
        let w = r.wire();
        let back = refusal::from_wire(&w, &|_| None).expect("the wire text reads back");
        assert_eq!(back.code, RefusalCode::DraftInvalid);
        let report: J = serde_json::from_str(back.detail.as_deref().unwrap()).unwrap();
        assert_eq!(report["findings"][0]["lines"], json!([10]), "the report rides as the detail");
        assert_eq!(crate::registry::CmdError::from_text(&w).code, crate::registry::ErrorCode::InvalidArgs);
    }

    #[test]
    fn invalid_draft_report_has_line_and_col() {
        let bad = DESK.replace("category furniture", "category furnitur");
        let r = draft(&json!({ "text": bad }), &none).unwrap_err();
        let Refusal::DraftInvalid(rep) = &r else { panic!("{r:?}") };
        assert_eq!((rep["at"]["line"].clone(), rep["at"]["col"].clone()), (json!(2), json!(10)), "{rep}");
        assert!(rep["at"]["msg"].as_str().unwrap().contains("furnitur"), "{rep}");
        let v = check(&bad).unwrap();
        assert_eq!(v["at"], rep["at"], "family_validate carries the same position");
        assert!(check(DESK).unwrap().get("at").is_none());
    }

    #[test]
    fn oversize_text_rejected() {
        let big = format!("{DESK}{}", "# x\n".repeat(MAX_FAMILY_TEXT / 4 + 1));
        let r = draft(&json!({ "text": big }), &none).unwrap_err();
        assert_eq!(r.kind(), "text_too_large");
        assert_eq!(r.code(), RefusalCode::TextTooLarge);
        assert_eq!(r.typed().arg_of("max"), Some(MAX_FAMILY_TEXT.to_string().as_str()));
        assert_eq!(check(&big).unwrap_err().kind(), "text_too_large");
    }

    #[test]
    fn nest_unknown_family_rejected() {
        let t = format!("{DESK}nest Lamp Light at(0, 0, Height)\n");
        let r = draft(&json!({ "text": t }), &none).unwrap_err();
        assert_eq!(r, Refusal::UnknownFamily("Light".into()));
        assert_eq!(r.code(), RefusalCode::UnknownFamily);
        assert_eq!(r.typed().arg_of("name"), Some("Light"));
    }

    #[test]
    fn project_family_is_embedded_when_nested() {
        let light =
            "family Light\nparam R length type 50mm\nextrude Bulb circle(0, 0, R) z(0, 100mm)\n";
        let project = |n: &str| (n == "Light").then(|| light.to_string());
        let t = format!("{DESK}nest Lamp Light at(0, 0, Height)\n");
        let d = draft(&json!({ "text": t }), &project).unwrap();
        assert!(d.text.contains("\nbegin\nfamily Light"), "{}", d.text);
        assert_eq!(d.report["ok"], json!(true));
    }

    #[test]
    fn name_taken_and_unknown_base() {
        let project = |n: &str| (n == "Desk").then(|| DESK.to_string());
        let r = draft(&json!({ "text": DESK }), &project).unwrap_err();
        assert_eq!(r, Refusal::NameTaken("Desk".into()));
        let ok = draft(&json!({ "text": DESK, "base_family": "Desk" }), &project).unwrap();
        assert_eq!(ok.base_family.as_deref(), Some("Desk"));
        let r = draft(&json!({ "text": DESK, "base_family": "Ghost" }), &project).unwrap_err();
        assert_eq!(r, Refusal::UnknownFamily("Ghost".into()));
    }
}
