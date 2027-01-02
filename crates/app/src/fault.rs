// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A failure as a person reads it: what happened and what to do, in their language; the words of
//! the engine follow in brackets.
use ddc_model::Error;

pub(crate) fn with_detail(key: &str, detail: &dyn std::fmt::Display) -> String {
    format!("{} ({detail})", crate::tr(key, &[]))
}

/// The engine writes its messages in lower-case English. A text that starts otherwise was
/// written for a person by the caller and is shown as it is.
fn for_a_person(s: &str) -> bool {
    s.chars().next().is_some_and(|c| c.is_uppercase() || !c.is_ascii())
}

/// The sentence for a refusal of the engine a person meets in daily work.
fn everyday(s: &str) -> Option<&'static str> {
    Some(match s {
        s if s.contains("element is pinned") => "clip.pinned",
        s if s.starts_with("group members cannot be rotated or mirrored alone") => "clip.lone_member",
        s if s.starts_with("group members cannot be scaled") => "clip.group_scale",
        s if s.starts_with("join: no intersecting") => "clip.join_none",
        s if s.ends_with("selected elements are not joined") => "click.join.none",
        _ => return None,
    })
}

pub(crate) fn model(e: &Error) -> String {
    let ru = crate::ui_is_ru();
    match e {
        Error::Field(f) => {
            let args = f.args();
            let args: Vec<(&str, &str)> = args.iter().map(|(k, v)| (*k, v.as_str())).collect();
            crate::tr(f.key(), &args)
        }
        Error::Sheet(_) => crate::sheet_view::err_text(ru, e),
        Error::Stage(_) => crate::editor::stage::stage_text(ru, e),
        Error::Conflict(_) => crate::tr("modify_ops.con.refused", &[("why", &crate::constraints_ui::conflict_why(e))]),
        Error::Invalid(k) if k.contains('.') && !k.contains(' ') && crate::tr(k, &[]) != *k => crate::tr(k, &[]),
        Error::Invalid(s) if s.contains(" of spline wall ") => crate::tr("spline.wt.select_all", &[]),
        Error::Invalid(s) if for_a_person(s) => s.clone(),
        Error::Invalid(s) => match everyday(s) {
            Some(key) => crate::tr(key, &[]),
            None => with_detail("fault.refused", s),
        },
        // the app raises some of these itself, already in the person's language
        Error::Geom(m) | Error::Degenerate(m) if for_a_person(m) => m.clone(),
        Error::Geom(m) | Error::Degenerate(m) => with_detail("fault.shape", m),
        Error::Unsupported(m) => with_detail("fault.unsupported", m),
        Error::Modify(m) => with_detail("fault.modify", m),
        Error::Referenced { .. } => with_detail("fault.used", e),
        Error::OpeningOutsideHost { .. } => with_detail("fault.opening", e),
        Error::NewerVersion { .. } => with_detail("fault.newer", e),
        Error::Db(_) => with_detail("fault.db", e),
        Error::Json(_) | Error::Corrupt(_) => with_detail("fault.damaged", e),
        Error::Io(x) => io(x),
        Error::NothingToUndo => crate::tr("fault.undo", &[]),
        Error::Cancelled => crate::tr("fault.cancelled", &[]),
        Error::SharedType { .. } | Error::SharedParam { .. } => with_detail("fault.shared", e),
        Error::DrivenPart { .. } => with_detail("fault.formula", e),
    }
}

pub(crate) fn io(e: &std::io::Error) -> String {
    with_detail("fault.io", e)
}

pub(crate) fn family(e: &ddc_geom::component::FamilyError) -> String {
    with_detail("fault.family", e)
}

pub(crate) fn table(e: &ddc_geom::component::catalog::CatalogError) -> String {
    with_detail("fault.table", e)
}

/// The text with the refusal of the memory guard in it, if any, said in the person's language.
pub(crate) fn memory(s: &str) -> Option<String> {
    let (at, figures) = ddc_io::mem_guard::find_reason(s)?;
    let said = match figures {
        Some((need, free)) => crate::tr(
            "job.memory.need",
            &[("need", &need.to_string()), ("free", &free.to_string())],
        ),
        None => crate::tr("job.memory.stopped", &[]),
    };
    Some(format!("{}{said}{}", &s[..at.start], &s[at.end..]))
}

/// A failure with no kind of its own.
pub(crate) fn other(e: &dyn std::fmt::Display) -> String {
    with_detail("fault.other", e)
}

/// `e.in_words()` for a failure of any kind, the way to put it on screen. A plain text that the
/// app wrote is shown as it is; one that came up from the engine is wrapped like the rest.
pub(crate) trait Said {
    fn in_words(&self) -> String;
}

impl<E: std::fmt::Display + 'static> Said for E {
    fn in_words(&self) -> String {
        let any = self as &dyn std::any::Any;
        // these write themselves in the person's language already
        if any.is::<crate::query::QErr>()
            || any.is::<crate::opening_tool::PlaceError>()
            || any.is::<Box<crate::opening_tool::PlaceError>>()
            || any.is::<crate::units::InputError>()
        {
            return self.to_string();
        }
        if let Some(e) = any.downcast_ref::<Error>() {
            model(e)
        } else if let Some(e) = any.downcast_ref::<std::io::Error>() {
            io(e)
        } else if let Some(e) = any.downcast_ref::<ddc_geom::component::FamilyError>() {
            family(e)
        } else if let Some(e) = any.downcast_ref::<ddc_geom::component::catalog::CatalogError>() {
            table(e)
        } else if let Some(s) = any.downcast_ref::<String>() {
            s.as_str().in_words()
        } else {
            other(self)
        }
    }
}

impl Said for str {
    fn in_words(&self) -> String {
        if let Some(said) = memory(self) {
            return said;
        }
        // only the engine starts with a small latin letter; a number or a quote is the app's
        if self.starts_with(|c: char| c.is_ascii_lowercase()) {
            other(&self)
        } else {
            self.to_string()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_says_what_to_do_and_keeps_the_detail_behind() {
        for e in [
            Error::Invalid("thickness must be positive".into()),
            Error::Geom("zero length".into()),
            Error::Corrupt("bad row".into()),
            Error::Unsupported("mirror: level".into()),
        ] {
            let (raw, said) = (e.to_string(), crate::said(&e));
            assert_ne!(said, raw);
            assert!(!said.starts_with("fault."), "{said}");
            assert!(said.ends_with(')') && said.chars().next().is_some_and(char::is_uppercase), "{said}");
        }
        let beam = crate::tr("rbdrag.beam", &[]);
        assert_eq!(crate::said(&Error::Degenerate(beam.clone())), beam);
        let own = "Pick the rooms first".to_string();
        assert_eq!(crate::said(&Error::Invalid(own.clone())), own);
    }

    /// One piece alone neither moves nor splits: both refusals say what to select.
    #[test]
    fn a_piece_of_a_spline_wall_is_refused_in_words() {
        let mut m = ddc_model::Model::open(":memory:").unwrap();
        let l = m.add_level("L1", 0.0).unwrap();
        let t = m.add_wall_type("W", &[ddc_model::LayerSpec { material: "Brick".into(), thickness: 0.2 }]).unwrap();
        let pts = [(0.0, 0.0), (4.0, 1.0), (8.0, -1.0), (12.0, 0.0)];
        let s = m.add_spline_wall(&ddc_model::SplineWallSpec::through(l, t, &pts, 3.0).unwrap()).unwrap();
        let pieces = m.spline_wall_pieces(s).unwrap();
        assert!(pieces.len() > 1);
        let want = crate::tr("spline.wt.select_all", &[]);
        assert_ne!(want, "spline.wt.select_all");
        let moved = m.move_elements(&[ddc_model::Target::Wall(pieces[0])], (1.0, 0.0)).unwrap_err();
        assert_eq!(crate::constraints_ui::report(&moved), want);
        assert_eq!(m.split_wall(pieces[0], 0.5).unwrap_err().in_words(), want);
    }

    #[test]
    fn a_refusal_for_lack_of_memory_is_said_in_every_language() {
        use ddc_io::{job::Progress, mem_guard::reason};
        use ddc_ui::i18n::Lang;
        let (big, low) = (Progress::default(), Progress::default());
        big.refuse_memory(700, 300);
        low.run_out_of_memory();
        let big = format!("C:/plan.dxf: {}", reason(&big).unwrap());
        let low = reason(&low).unwrap();
        for l in Lang::ALL {
            crate::with_test_locale(*l, || {
                let need = crate::tr("job.memory.need", &[("need", "700"), ("free", "300")]);
                let need = format!("C:/plan.dxf: {need}");
                assert_eq!((big.in_words(), crate::ui_err::humanize(&big, false)), (need.clone(), need));
                let stopped = crate::tr("job.memory.stopped", &[]);
                assert_eq!((low.in_words(), crate::ui_err::humanize(&low, false)), (stopped.clone(), stopped));
            });
        }
    }

    #[test]
    fn a_drawing_that_does_not_fit_into_memory_is_refused_in_the_persons_language() {
        let p = std::env::temp_dir().join(format!("ddc-w10-mem-{}.dxf", std::process::id()));
        std::fs::write(&p, "0\nEOF\n").unwrap();
        // 2^30 MB must stay free, which no machine has
        let said = crate::with_test_locale(ddc_ui::i18n::Lang::De, || {
            ddc_io::mem_guard::with_floor(1 << 50, || crate::drawing::read_drawing(&p)).unwrap_err()
        });
        let _ = std::fs::remove_file(&p);
        assert!(said.starts_with("Import nicht gestartet"), "{said}");
    }

    #[test]
    fn any_failure_is_said_in_words() {
        let io = std::io::Error::other("disk full");
        assert_eq!(io.in_words(), super::io(&io));
        let own = "Pick the rooms first".to_string();
        assert_eq!(own.in_words(), own);
        let raw = "no such table".to_string();
        assert_eq!(raw.in_words(), super::other(&raw));
        let said = Error::Invalid("thickness must be positive".into()).in_words();
        assert_eq!((&said.in_words(), (&Error::NothingToUndo).in_words()), (&said, crate::tr("fault.undo", &[])));
    }

    #[test]
    fn a_text_already_in_the_persons_language_is_not_wrapped() {
        use crate::opening_tool::PlaceError;
        let query = crate::query::QErr { key: "query.err.filter_not_saved", args: vec![] };
        assert_eq!(query.in_words(), query.to_string());
        let place = Box::new(PlaceError::NoWall);
        assert_eq!((place.in_words(), PlaceError::NoWall.in_words()), (place.to_string(), place.to_string()));
        for own in ["12 rooms were skipped", "\"A-101\" is taken"] {
            assert_eq!(own.in_words(), own);
        }
    }

    /// Lines that put a raw text somewhere a person does not read it, each with the reason.
    const ALLOWED: [(&str, &str, &str); 12] = [
        ("phase_ui.rs", "crate::xl_text::tr(&e.to_string(), crate::flag_lang(ru))", "looked up by its English text and translated there"),
        ("ai/merge_tool.rs", "e => e.to_string(),", "answer to the model that asked for the tool"),
        ("ai/project_tools.rs", "ErrorCode::InvalidArgs | ErrorCode::NotFound | ErrorCode::Limit => e.to_string(),", "answer to the model that asked for the tool"),
        ("ai/tools_write.rs", "e => e.to_string(),", "answer to the model that asked for the tool"),
        ("ai/eval/recorded.rs", r#"m.note = format!("facts: {e}");"#, "report of the model evaluation, read by developers"),
        ("ai/eval/run.rs", r#"UiEvent::Failed(e) => failed = Some(format!("{e}")),"#, "report of the model evaluation"),
        ("ai/headless.rs", "UiEvent::Failed(e) => *failed_at.borrow_mut() = Some(e.to_string()),", "printed by the command line run"),
        ("ai/mcp_bridge.rs", "_ => e.to_string(),", "answer to the program that called the tool"),
        ("ai/session/mcp_info.rs", r#"Err(NotWritten::Failed(e)) => ToolOutcome::error(format!("export failed: {e}")),"#, "answer to the model that asked for the tool"),
        ("ai/version_tools.rs", "let r = versions::set_note(&p, &v.path, &note).map_err(|e| e.to_string())?;", "answer to the model that asked for the tool"),
        ("link/erp.rs", r#"Fail::QueueRefused(e) => write!(f, "the queued revision was refused: {e}"),"#, "Display of the type; the panel says it through the catalog"),
        ("shell/xlsx_job.rs", r#"Outcome::Failed(e) => assert!(e.contains("close it in a spreadsheet app"), "{e}"),"#, "assert of a test"),
    ];

    /// Where a text reaches a person: the status line, toasts, windows.
    const SINKS: &[&str] = &[
        "status = ",
        "status(",
        ".say(",
        "toasts.push",
        ".msg = ",
        ".error = ",
        "err = Some",
        "why = Some",
        "let msg = e",
        "note = ",
        "message = ",
        "Failed(",
        "failed(",
        "Refused(",
        "Note::Error(",
        ".label(",
        "_note(",
        r#".t(""#,
        ".tf(",
        r#"("e", "#,
        r#"("error", "#,
        r#"("err", "#,
        r#"("why", "#,
        r#"("msg", "#,
        concat!("=> e", ".to_string()"),
        concat!("=> err", ".to_string()"),
        concat!("{ e", ".to_string() }"),
        concat!("{", "e}. {kept}"),
        concat!(r#"replace("{"#, r#"e}""#),
    ];
    /// Catalog calls, matched only where no longer word ends in them.
    const WORDS: [&str; 3] = ["tr(", "tr_lang(", "t(\""];
    const NAMES: [&str; 5] = ["e", "err", "er", "error", "u"];

    fn word(line: &str, needle: &str, dot_is_part: bool) -> bool {
        line.match_indices(needle).any(|(i, _)| {
            let before = line[..i].chars().next_back();
            !before.is_some_and(|c| c.is_alphanumeric() || c == '_' || (dot_is_part && c == '.'))
        })
    }

    fn shows_raw(line: &str) -> bool {
        let t = line.trim_start();
        if t.starts_with("//") || t.starts_with("assert") {
            return false;
        }
        if ["eprintln!", "log.line(", "panic!"].iter().any(|k| line.contains(k)) {
            return false;
        }
        if !SINKS.iter().any(|s| line.contains(s)) && !WORDS.iter().any(|w| word(line, w, false)) {
            return false;
        }
        if line.contains(concat!(r#"replace("{e}""#, ", &e)")) {
            return true;
        }
        let mut line = line.replace(r#"replace("{e}""#, "");
        // a text that is only tested is not shown
        for test in ["contains(", "starts_with(", "ends_with("] {
            line = line.replace(&format!(".to_string().{test}"), "(");
        }
        NAMES.iter().any(|v| {
            word(&line, &format!("{v}.to_string()"), true)
                || (line.contains(&format!("{{{v}}}"))
                    && !line.contains(&format!("{v} = {v}.in_words()"))
                    && !line.contains(&format!("{v} = {v}.as_str().in_words()")))
        })
    }

    /// An error put on screen goes through `fault`, never as the engine wrote it.
    #[test]
    fn no_error_is_shown_as_the_engine_wrote_it() {
        let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"));
        let mut dirs = vec![root.join("src"), root.join("../ui/src")];
        let (mut bad, mut used) = (Vec::new(), [false; ALLOWED.len()]);
        while let Some(dir) = dirs.pop() {
            for entry in std::fs::read_dir(dir).expect("source folder").flatten() {
                let path = entry.path();
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
                let Ok(text) = std::fs::read_to_string(&path) else { continue };
                let name = path.to_string_lossy().replace('\\', "/");
                // the list above quotes the lines it allows
                let quoted = |l: &str| l.trim_start().starts_with("(\"") && ALLOWED.iter().any(|a| l.contains(a.1));
                for (n, line) in text.lines().enumerate().filter(|(_, l)| shows_raw(l) && !quoted(l)) {
                    let known = ALLOWED.iter().position(|(f, l, _)| name.ends_with(f) && line.trim() == *l);
                    match known {
                        Some(k) => used[k] = true,
                        None => bad.push(format!("{name}:{}", n + 1)),
                    }
                }
            }
        }
        assert!(bad.is_empty(), "say it with e.in_words() (crate::fault::Said):\n{}", bad.join("\n"));
        let stale: Vec<_> = ALLOWED.iter().zip(used).filter(|(_, u)| !u).map(|(a, _)| a.0).collect();
        assert!(stale.is_empty(), "no longer needed in ALLOWED: {stale:?}");
    }
}
