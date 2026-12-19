// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Modeler data in the group codes of a drawing record: binary chunks, or enciphered text lines.

use std::sync::Arc;

use super::{is_binary, read_once, Body, MAX_DATA};
use crate::dxf::annot::sat_text;
use crate::dxf::{DxfDocument, Entity, Pair};

/// Record types whose shape is modeler data.
pub(crate) fn is_solid(rec: &[Pair]) -> bool {
    rec.first().is_some_and(|p| matches!(p.value.trim(), "3DSOLID" | "REGION" | "BODY"))
}

/// Bytes of one run of 310 chunks, `None` when it is something else (a preview picture) or
/// too large.
fn chunk_bytes<'a>(run: impl Iterator<Item = &'a str>) -> Option<Vec<u8>> {
    let mut out: Vec<u8> = vec![];
    for v in run {
        let v = v.trim().as_bytes();
        if v.len() % 2 != 0 || out.len() + v.len() / 2 > MAX_DATA {
            return None;
        }
        for d in v.chunks_exact(2) {
            let hex = |c: u8| (c as char).to_digit(16).map(|x| x as u8);
            out.push((hex(d[0])? << 4) | hex(d[1])?);
        }
    }
    Some(out)
}

fn binary(rec: &[Pair]) -> Option<Vec<u8>> {
    rec.chunk_by(|a, b| a.code == 310 && b.code == 310)
        .filter(|r| r[0].code == 310 && is_start(&r[0].value))
        .find_map(|r| chunk_bytes(r.iter().map(|p| p.value.as_str())))
}

/// The first chunk opens with the signature of modeler data.
fn is_start(hex: &str) -> bool {
    let head = hex.trim().get(..30).unwrap_or("");
    chunk_bytes(std::iter::once(head)).is_some_and(|b| is_binary(&b))
}

/// Chunks of 310 pairs for `data`.
pub(crate) fn hex_pairs(data: &[u8]) -> Vec<Pair> {
    data.chunks(127)
        .map(|c| Pair::new(310, c.iter().map(|b| format!("{b:02X}")).collect::<String>()))
        .collect()
}

/// The body of a REGION / 3DSOLID / BODY record; `None` when the record holds no data.
pub(crate) fn body(rec: &[Pair]) -> Option<Result<Arc<Body>, String>> {
    Some(data(rec)?.and_then(|d| read_once(&d)))
}

/// The modeler data of a record; `None` when it holds none.
pub(crate) fn data(rec: &[Pair]) -> Option<Result<Vec<u8>, String>> {
    if let Some(b) = binary(rec) {
        return Some(Ok(b));
    }
    match sat_text(rec, MAX_DATA) {
        Some(t) if t.trim().is_empty() => None,
        Some(t) => Some(Ok(t.into_bytes())),
        None => Some(Err("modeler data too large".into())),
    }
}

/// Name for the report when the record is not fully drawn: its type, and why.
pub(crate) fn unread_name(rec: &[Pair]) -> Option<String> {
    let kind = rec.first()?.value.trim();
    match body(rec) {
        Some(Ok(_)) => None,
        Some(Err(why)) => Some(format!("{kind} ({why})")),
        None => Some(kind.to_string()),
    }
}

/// From version 2013 on the data of all solids lies in its own section, by entity handle.
/// Adds it to the records it belongs to.
pub(crate) fn attach(doc: &mut DxfDocument) {
    let mut by: std::collections::HashMap<String, Vec<Pair>> = Default::default();
    for s in doc.other_sections.iter().filter(|s| s.name == "ACDSDATA") {
        for rec in s.pairs.chunk_by(|_, b| b.code != 0).filter(|r| r[0].value.trim() == "ACDSRECORD") {
            let Some(h) = rec.iter().find(|p| p.code == 320) else { continue };
            let run: Vec<Pair> = rec
                .iter()
                .skip_while(|p| !(p.code == 310 && is_start(&p.value)))
                .take_while(|p| p.code == 310)
                .cloned()
                .collect();
            if !run.is_empty() {
                by.insert(h.value.trim().to_uppercase(), run);
            }
        }
    }
    if by.is_empty() {
        return;
    }
    let lists = doc.blocks.iter_mut().map(|b| &mut b.entities).chain(std::iter::once(&mut doc.entities));
    for e in lists.flatten() {
        let Entity::Unknown(r) = e else { continue };
        if !is_solid(r) || r.iter().any(|p| p.code == 310 && is_start(&p.value)) {
            continue;
        }
        let h = r.iter().find(|p| p.code == 5).map(|p| p.value.trim().to_uppercase());
        if let Some(run) = h.and_then(|h| by.remove(&h)) {
            r.extend(run);
        }
    }
}
