// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Make family: the selected instances and bodies become one family, and the selection becomes
//! one instance of it at the same place (`Model::family_capture`), in one undo step.

use std::sync::{Arc, Mutex};

use ddc_geom::component::Category;
use ddc_model::Model;

use crate::editor::{OpFn, Sel};
use crate::shell::EditorApp;

pub(crate) fn t(key: &str) -> String {
    crate::tr(key, &[])
}

pub(crate) fn refs(v: &[(String, i64)]) -> Vec<(&str, i64)> {
    v.iter().map(|x| (x.0.as_str(), x.1)).collect()
}

/// The shared category of the selected instances, else generic.
pub(crate) fn category_of(m: &Model, items: &[(&str, i64)]) -> Category {
    let mut cats = items.iter().filter(|x| x.0 == "comp").map(|x| {
        m.sql()
            .query_row(
                "SELECT f.category FROM comp c JOIN comp_type t ON t.id=c.ctype \
                 JOIN comp_family f ON f.id=t.family WHERE c.id=?1",
                [x.1],
                |r| r.get::<_, String>(0),
            )
            .ok()
            .and_then(|c| Category::parse(&c))
    });
    let first = cats.next().flatten();
    if cats.all(|c| c == first) {
        first.unwrap_or(Category::Generic)
    } else {
        Category::Generic
    }
}

/// Default name of a family of `items`: that of the imported body, else "Family N".
pub(crate) fn name_for(m: &Model, items: &[(&str, i64)]) -> String {
    m.family_name_for(items).ok().flatten().unwrap_or_else(|| free_name(m))
}

/// Default name "Family N" (localized), free in the model.
pub(crate) fn free_name(m: &Model) -> String {
    let have = m.families().unwrap_or_default();
    let base = t("fam_make.default_name");
    (1..)
        .map(|n| format!("{base} {n}"))
        .find(|n| !have.iter().any(|f| f.1 == *n))
        .unwrap_or(base)
}

fn make(a: &mut EditorApp) {
    let list = crate::clip_tools::items(a);
    if list.is_empty() {
        a.ed.status = Some(t("fam_make.nothing_selected"));
        return;
    }
    let name = name_for(&a.ed.model, &refs(&list));
    let cat = category_of(&a.ed.model, &refs(&list));
    let out = Arc::new(Mutex::new(None));
    let o = out.clone();
    let r = a.ed.run_op(OpFn(Arc::new(move |m: &mut Model| {
        let v = m.family_capture(&name, cat, &refs(&list))?;
        if let Ok(mut g) = o.lock() {
            *g = Some(v);
        }
        Ok(())
    })));
    match r {
        Ok(()) => {
            if let Some((_, inst)) = out.lock().ok().and_then(|g| *g) {
                a.ed.selection = vec![Sel::Comp(inst)];
                a.view.e3.sel.clear();
                a.ed.revision += 1;
            }
            a.ed.status = Some(t("fam_make.made"));
        }
        Err(e) => crate::constraints_ui::show(&mut a.ed, &e),
    }
}

pub fn register(app: &mut EditorApp) {
    app.register_command("mod.family_make", make);
}
