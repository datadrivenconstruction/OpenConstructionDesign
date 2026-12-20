// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Help context of the screen: panels and fields tag their rectangle with a help key
//! (`panel.properties`, `field:wall.height`), `?` buttons ask for a topic, and F1 resolves the
//! keys under the pointer or on the keyboard-focused widget. The keys are the `@context` words
//! of the help topics; a key without a topic falls through to the next one.
use egui::{Context, Id, Pos2, Rect, Response};

#[derive(Clone)]
struct Tag {
    rect: Rect,
    key: String,
    /// Widget id of a field: lets keyboard focus find it. Regions have none.
    id: Option<Id>,
}

/// Tags of the pass being drawn and of the one before (a panel tagged late in the frame is still
/// known when F1 is read).
#[derive(Clone, Default)]
struct Tags {
    pass: u64,
    cur: Vec<Tag>,
    prev: Vec<Tag>,
}

fn store() -> Id {
    Id::new("ddc.help_ctx.tags")
}

fn put(ctx: &Context, t: Tag) {
    let now = ctx.cumulative_pass_nr();
    ctx.data_mut(|d| {
        let tags = d.get_temp_mut_or_default::<Tags>(store());
        if tags.pass != now {
            tags.prev = std::mem::take(&mut tags.cur);
            tags.pass = now;
        }
        tags.cur.push(t);
    });
}

/// A region (panel, bar, canvas) whose help is `key`.
pub fn tag(ctx: &Context, rect: Rect, key: &str) {
    if rect.is_positive() {
        put(ctx, Tag { rect, key: key.to_owned(), id: None });
    }
}

/// A field or button whose help is `key`; `resp` is returned for chaining.
pub fn tag_response(resp: Response, key: &str) -> Response {
    put(&resp.ctx, Tag { rect: resp.rect, key: key.to_owned(), id: Some(resp.id) });
    resp
}

fn all(ctx: &Context) -> Vec<Tag> {
    let now = ctx.cumulative_pass_nr();
    let tags = ctx.data(|d| d.get_temp::<Tags>(store())).unwrap_or_default();
    if tags.pass + 1 < now {
        return vec![];
    }
    let mut v = tags.cur;
    v.extend(tags.prev);
    v
}

/// Keys of the tags under `pos`, the smallest rectangle first, each key once.
/// Fields (`widget`) come before regions only when `fields` is true, else the other way round.
fn under(tags: &[Tag], pos: Pos2, fields: bool) -> Vec<String> {
    let mut hit: Vec<&Tag> =
        tags.iter().filter(|t| t.id.is_some() == fields && t.rect.contains(pos)).collect();
    hit.sort_by(|a, b| {
        (a.rect.width() * a.rect.height()).total_cmp(&(b.rect.width() * b.rect.height()))
    });
    let mut out: Vec<String> = vec![];
    for t in hit {
        if !out.contains(&t.key) {
            out.push(t.key.clone());
        }
    }
    out
}

/// Field keys for F1, most specific first: the field under the pointer, then the field with
/// the keyboard focus.
pub fn field_keys(ctx: &Context) -> Vec<String> {
    let tags = all(ctx);
    let mut out = ctx.pointer_hover_pos().map(|p| under(&tags, p, true)).unwrap_or_default();
    if let Some(f) = ctx.memory(|m| m.focused()) {
        for t in tags.iter().filter(|t| t.id == Some(f)) {
            if !out.contains(&t.key) {
                out.push(t.key.clone());
            }
        }
        // a focused widget inside a tagged row (a value field of a property row)
        if let Some(r) = ctx.read_response(f) {
            for t in tags.iter().filter(|t| t.id.is_some() && t.rect.contains(r.rect.center())) {
                if !out.contains(&t.key) {
                    out.push(t.key.clone());
                }
            }
        }
    }
    out
}

/// Region keys for F1 under the pointer, the smallest region first.
pub fn region_keys(ctx: &Context) -> Vec<String> {
    let tags = all(ctx);
    ctx.pointer_hover_pos().map(|p| under(&tags, p, false)).unwrap_or_default()
}

/// Rectangle of the region tagged `key` (tour highlight); the largest one when tagged twice.
pub fn rect_of(ctx: &Context, key: &str) -> Option<Rect> {
    all(ctx)
        .into_iter()
        .filter(|t| t.key == key)
        .map(|t| t.rect)
        .max_by(|a, b| (a.width() * a.height()).total_cmp(&(b.width() * b.height())))
}

fn request_id() -> Id {
    Id::new("ddc.help_ctx.request")
}

/// Ask the app to open the help topic of `key` (a `?` button was pressed).
pub fn request(ctx: &Context, key: &str) {
    ctx.data_mut(|d| d.insert_temp(request_id(), key.to_owned()));
}

/// The key asked for since the last call, once.
pub fn take_request(ctx: &Context) -> Option<String> {
    ctx.data_mut(|d| {
        let k = d.get_temp::<String>(request_id());
        if k.is_some() {
            d.remove::<String>(request_id());
        }
        k
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{pos2, vec2};

    fn run(f: impl FnMut(&Context)) -> Context {
        let ctx = Context::default();
        let mut f = f;
        let _ = ctx.run(egui::RawInput::default(), |c| f(c));
        ctx
    }

    fn r(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect::from_min_size(pos2(x, y), vec2(w, h))
    }

    #[test]
    fn smallest_region_first_and_fields_before_regions() {
        let tags = vec![
            Tag { rect: r(0.0, 0.0, 400.0, 400.0), key: "panel.properties".into(), id: None },
            Tag { rect: r(0.0, 0.0, 200.0, 200.0), key: "panel.inner".into(), id: None },
            Tag { rect: r(10.0, 10.0, 50.0, 20.0), key: "field:height".into(), id: Some(Id::new(1)) },
        ];
        let p = pos2(20.0, 20.0);
        assert_eq!(under(&tags, p, false), ["panel.inner", "panel.properties"]);
        assert_eq!(under(&tags, p, true), ["field:height"]);
        assert!(under(&tags, pos2(500.0, 500.0), false).is_empty());
    }

    #[test]
    fn tags_survive_into_the_next_pass_and_age_out() {
        let ctx = run(|c| tag(c, r(0.0, 0.0, 10.0, 10.0), "panel.browser"));
        assert_eq!(rect_of(&ctx, "panel.browser"), Some(r(0.0, 0.0, 10.0, 10.0)));
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        let _ = ctx.run(egui::RawInput::default(), |_| {});
        assert_eq!(rect_of(&ctx, "panel.browser"), None, "a tag of long ago is gone");
    }

    #[test]
    fn an_empty_rect_is_not_a_region() {
        let ctx = run(|c| tag(c, Rect::NOTHING, "panel.x"));
        assert_eq!(rect_of(&ctx, "panel.x"), None);
    }

    #[test]
    fn a_request_is_taken_once() {
        let ctx = Context::default();
        assert_eq!(take_request(&ctx), None);
        request(&ctx, "panel.properties");
        assert_eq!(take_request(&ctx).as_deref(), Some("panel.properties"));
        assert_eq!(take_request(&ctx), None);
    }
}
