// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The connection points of an MEP device as the element API lists them. The connect and
//! disconnect tools and the assistant's `elem_set` of a device's `ports` make the same model
//! calls (`mep_attach`, `mep_detach`), as one undo step.

use super::bad;
use ddc_model::{Error, Model};
use serde_json::{json, Value as J};

pub(super) const PORTS: &str = "[{\"port\": name, \"system\": system id | \"nearest\" | \"open\"},...]: a row connects the \
     point to that system or to the nearest network that fits (a feeder is drawn as the connect tool draws it), or \
     disconnects it (open); points left out stay as they are";

/// The system a connection point of component `id` is linked to.
fn linked(m: &Model, id: i64, name: &str) -> Result<Option<i64>, Error> {
    Ok(m.mep_port_links(None)?.into_iter().find(|l| l.comp == id && l.connector == name).and_then(|l| l.system))
}

pub(super) fn get(m: &Model, id: i64) -> Result<String, Error> {
    let ports = m.component_ports(Some(id))?;
    if ports.is_empty() {
        return bad("this component has no connection points");
    }
    let mut rows = vec![];
    for p in ports {
        rows.push(json!({"port": p.name, "system": linked(m, id, &p.name)?}));
    }
    Ok(J::Array(rows).to_string())
}

enum Want {
    Open,
    Nearest,
    System(i64),
}

enum Act {
    Attach(String, Option<i64>),
    Detach(String),
}

fn parse(t: &str, names: &[String]) -> Result<Vec<(String, Want)>, Error> {
    let v: J = serde_json::from_str(t.trim()).map_err(|_| Error::Invalid(format!("not a list: {PORTS}")))?;
    let list = v.as_array().ok_or_else(|| Error::Invalid(PORTS.into()))?;
    let mut out: Vec<(String, Want)> = vec![];
    for (i, r) in list.iter().enumerate() {
        let what = |why: &str| Error::Invalid(format!("row {}: {why}: {PORTS}", i + 1));
        let o = r.as_object().ok_or_else(|| what("not an object"))?;
        let name = o.get("port").and_then(J::as_str).ok_or_else(|| what("no port"))?.trim().to_string();
        if !names.contains(&name) {
            return Err(what(&format!("no connection point '{name}', it has {}", names.join(", "))));
        }
        if out.iter().any(|x| x.0 == name) {
            return Err(what(&format!("'{name}' is listed twice")));
        }
        let want = match o.get("system") {
            None | Some(J::Null) => Want::Open,
            Some(J::Number(n)) => Want::System(n.as_i64().ok_or_else(|| what("system is a whole number"))?),
            Some(J::String(s)) => match s.trim().to_lowercase().as_str() {
                "open" => Want::Open,
                "nearest" => Want::Nearest,
                n => {
                    let n = n.strip_prefix("system").map(|r| r.trim_start_matches([' ', ':'])).unwrap_or(n);
                    Want::System(n.trim().parse().map_err(|_| what("system is an id, nearest or open"))?)
                }
            },
            Some(_) => return Err(what("system is an id, nearest or open")),
        };
        out.push((name, want));
    }
    Ok(out)
}

pub(super) fn set(m: &mut Model, id: i64, t: &str) -> Result<(), Error> {
    let names: Vec<String> = m.component_ports(Some(id))?.into_iter().map(|p| p.name).collect();
    if names.is_empty() {
        return bad("this component has no connection points");
    }
    let mut acts = vec![];
    for (name, want) in parse(t, &names)? {
        let now = linked(m, id, &name)?;
        match (want, now) {
            (Want::Open, None) | (Want::Nearest, Some(_)) => {}
            (Want::Open, Some(_)) => acts.push(Act::Detach(name)),
            (Want::Nearest, None) => acts.push(Act::Attach(name, None)),
            (Want::System(s), Some(n)) if s == n => {}
            (Want::System(_), Some(n)) => {
                return bad(format!("'{name}' meets system {n} already: set it open first"));
            }
            (Want::System(s), None) => acts.push(Act::Attach(name, Some(s))),
        }
    }
    if acts.is_empty() {
        return Ok(());
    }
    let run = |m: &mut Model| -> Result<(), Error> {
        for a in acts {
            match a {
                Act::Attach(name, system) => m.mep_attach(id, &name, system).map(|_| ())?,
                Act::Detach(name) => m.mep_detach(id, &name)?,
            }
        }
        Ok(())
    };
    if m.sql().is_autocommit() {
        m.atomic("comp_ports", run)
    } else {
        run(m)
    }
}
