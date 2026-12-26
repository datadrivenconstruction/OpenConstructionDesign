// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! The standard library of geometry scripts: vectors and transforms, units, params, catalog
//! profiles, forms, patterns, parts, groups, components, booleans, constraints, measures.
//! Every refusal names the function first (`extrude: ...`) so the error points at the call.

use std::cell::Cell;
use std::f64::consts::PI;

use ddc_geom::member::{catalog, Shape as GShape};
use ddc_ops::{BoolKind, GeoOp, IfcClass, Len, Profile, TerrainPad, TerrainRegion, P2, P3};
use mlua::{AppDataRefMut, FromLua, Function, Lua, Table, Value, Variadic};
use serde_json::Value as J;

use crate::emit::Builder;
use crate::units::{dim_of, param_si, parse_angle, parse_len};
use crate::values::{
    err, num, Comp, FormV, GroupH, LResult, MAng, MLen, Mat, PartH, PathV, Prof, Shape, MAX_EXTENT,
    UP, V3,
};
use crate::Measure;

/// Tolerance of constraints: 1 mm, the node rule.
const TOL: f64 = 0.001;
const ANG_TOL: f64 = 1e-4;

/// Line of the script statement that runs now: the nearest script frame on the stack. The line
/// hook alone is stale inside a call that is nested in a longer statement.
fn script_line(lua: &Lua) -> Option<u32> {
    (0..8).find_map(|lvl| {
        lua.inspect_stack(lvl, |d| {
            let in_script = d.source().short_src.as_deref() == Some("script");
            d.current_line().filter(|_| in_script).map(|l| l as u32)
        })
        .flatten()
    })
}

pub(crate) fn builder(lua: &Lua) -> LResult<AppDataRefMut<'_, Builder>> {
    let line = script_line(lua);
    let mut b = lua
        .app_data_mut::<Builder>()
        .ok_or_else(|| mlua::Error::RuntimeError("internal: no builder".into()))?;
    if let Some(l) = line {
        b.line = l;
    }
    Ok(b)
}

fn ok<T>(r: Result<T, String>) -> LResult<T> {
    r.map_err(mlua::Error::RuntimeError)
}

fn named(f: &str, r: Result<f64, String>) -> LResult<f64> {
    r.map_err(|e| mlua::Error::RuntimeError(format!("{f}: {e}")))
}

fn text_q(f: &str, v: &Value, parse: fn(&str) -> Result<f64, String>) -> LResult<f64> {
    match v {
        Value::String(s) => named(f, parse(&s.to_str()?)),
        Value::Integer(_) | Value::Number(_) => err(format!(
            "{f}: needs text with a unit, like {f}(\"1200 mm\")"
        )),
        other => err(format!(
            "{f}: needs text with a unit, got {}",
            other.type_name()
        )),
    }
}

fn pos(f: &str, what: &str, v: f64) -> LResult<Len> {
    if v.is_finite() && v > 0.0 && v <= MAX_EXTENT {
        Ok(Len::m(v))
    } else if v > MAX_EXTENT {
        err(format!(
            "{f}: {what} is {v} m; at most {MAX_EXTENT} m (check the unit)"
        ))
    } else {
        err(format!(
            "{f}: {what} must be a positive length in metres, got {v}"
        ))
    }
}

pub(crate) fn install(lua: &Lua) -> LResult<()> {
    let g = lua.globals();
    let f = |name: &str, func: Function| g.set(name, func);

    f(
        "vec3",
        lua.create_function(|_, (x, y, z): (Option<MLen>, Option<MLen>, Option<MLen>)| {
            let q = |v: Option<MLen>| v.map_or(0.0, |m| m.0);
            let v = V3::new(q(x), q(y), q(z));
            if !v.finite() {
                return err("vec3: components must be finite numbers");
            }
            check_extent("vec3", v)?;
            Ok(v)
        })?,
    )?;
    f("identity", lua.create_function(|_, ()| Ok(Mat::ID))?)?;
    f(
        "translate",
        lua.create_function(|_, v: V3| Ok(Mat::translate(v)))?,
    )?;
    f(
        "rot_x",
        lua.create_function(|_, MAng(a): MAng| Ok(Mat::rot(V3::new(1.0, 0.0, 0.0), a)))?,
    )?;
    f(
        "rot_y",
        lua.create_function(|_, MAng(a): MAng| Ok(Mat::rot(V3::new(0.0, 1.0, 0.0), a)))?,
    )?;
    f(
        "rot_z",
        lua.create_function(|_, MAng(a): MAng| Ok(Mat::rot(UP, a)))?,
    )?;
    f(
        "rot",
        lua.create_function(|_, (k, MAng(a)): (V3, MAng)| match k.unit() {
            Some(u) => Ok(Mat::rot(u, a)),
            None => err("rot: axis is a zero vector"),
        })?,
    )?;

    f(
        "len",
        lua.create_function(|_, v: Value| text_q("len", &v, parse_len))?,
    )?;
    f(
        "angle",
        lua.create_function(|_, v: Value| text_q("angle", &v, parse_angle))?,
    )?;
    f("mm", lua.create_function(|_, v: f64| Ok(v / 1000.0))?)?;
    f("cm", lua.create_function(|_, v: f64| Ok(v / 100.0))?)?;
    f("m", lua.create_function(|_, v: f64| Ok(v))?)?;
    f("deg", lua.create_function(|_, v: f64| Ok(v * PI / 180.0))?)?;

    f("param", lua.create_function(param)?)?;
    g.set("profile", profiles(lua)?)?;

    f("extrude", lua.create_function(extrude)?)?;
    f(
        "chamfer",
        lua.create_function(|_, (form, MLen(size), which): (FormV, MLen, Option<String>)| {
            edged("chamfer", &form, size, false, which)
        })?,
    )?;
    f(
        "fillet",
        lua.create_function(|_, (form, MLen(r), which): (FormV, MLen, Option<String>)| {
            edged("fillet", &form, r, true, which)
        })?,
    )?;
    f(
        "polyline",
        lua.create_function(|_, (pts, closed): (Vec<V3>, Option<bool>)| {
            path_of("polyline", pts, None, closed.unwrap_or(false))
        })?,
    )?;
    f(
        "arc",
        lua.create_function(|_, (c, r, a0, a1): (V3, f64, f64, f64)| arc("arc", c, r, a0, a1))?,
    )?;
    f(
        "sweep",
        lua.create_function(|lua, (p, prof, t): (Value, Prof, Option<Table>)| {
            let path = match &p {
                Value::UserData(u) if u.is::<PathV>() => PathV::from_lua(p, lua)?,
                Value::Table(_) => path_of("sweep", Vec::<V3>::from_lua(p, lua)?, None, false)?,
                _ => return err("sweep: path must be polyline(...), arc(...), curve.*{...} or a list of vec3"),
            };
            let o = crate::blocks::Opts::new("sweep", t, lua)?;
            let twist = o.ang("twist", 0.0)?;
            let scale = o.num("scale", 1.0, 0.01, 100.0)?;
            o.done()?;
            if (twist != 0.0 || scale != 1.0) && path.closed {
                return err("sweep: twist and scale need an open path (a closed loop has no end)");
            }
            Ok(FormV(Shape::Sweep { prof: prof.0, path, twist, scale, place: None }))
        })?,
    )?;
    f(
        "revolve",
        lua.create_function(|_, (prof, c, r, a): (Prof, V3, f64, f64)| {
            let path = arc("revolve", c, r, 0.0, a)?;
            Ok(FormV(Shape::Sweep { prof: prof.0, path, twist: 0.0, scale: 1.0, place: None }))
        })?,
    )?;
    f("revolve_axis", lua.create_function(revolve_axis)?)?;
    f("loft", lua.create_function(loft)?)?;
    f(
        "transform",
        lua.create_function(|_, (s, m): (FormV, Mat)| ok(s.transform(&m)))?,
    )?;
    f(
        "pattern",
        lua.create_function(|lua, (s, n, m): (FormV, i64, Mat)| repeat(lua, &s, n, &m))?,
    )?;
    f(
        "pattern_linear",
        lua.create_function(|lua, (s, n, d): (FormV, i64, V3)| {
            repeat(lua, &s, n, &Mat::translate(d))
        })?,
    )?;
    f(
        "pattern_radial",
        lua.create_function(|lua, (s, n, total, c): (FormV, i64, f64, Option<V3>)| {
            let c = c.unwrap_or(V3::new(0.0, 0.0, 0.0));
            let full = total.abs() >= 2.0 * PI - 1e-9;
            let step = if full || n < 2 {
                total / n.max(1) as f64
            } else {
                total / (n - 1) as f64
            };
            let m = Mat::translate(c)
                .then(&Mat::rot(UP, step))
                .then(&Mat::translate(c.scale(-1.0)));
            repeat(lua, &s, n, &m)
        })?,
    )?;

    f("part", lua.create_function(part)?)?;
    f(
        "member",
        lua.create_function(|lua, args: mlua::MultiValue| match args.front() {
            Some(Value::Table(_)) if args.len() == 1 => {
                let Some(Value::Table(t)) = args.into_iter().next() else { unreachable!() };
                member_of(lua, t)
            }
            _ => member(lua, mlua::FromLuaMulti::from_lua_multi(args, lua)?),
        })?,
    )?;
    f("slab", lua.create_function(slab)?)?;
    f("terrain", lua.create_function(terrain)?)?;
    f("material", lua.create_function(material)?)?;
    f(
        "parts",
        lua.create_function(
            |lua, (name, forms, mat): (String, Vec<FormV>, Option<String>)| {
                forms
                    .iter()
                    .map(|s| make_part(lua, &name, s, mat.clone(), None))
                    .collect::<LResult<Vec<_>>>()
            },
        )?,
    )?;
    f("group", lua.create_function(group)?)?;
    f("define_component", lua.create_function(define_component)?)?;
    f("place", lua.create_function(place)?)?;
    f(
        "boolean",
        lua.create_function(|lua, (kind, a, t): (String, PartH, FormV)| {
            let k = match kind.as_str() {
                "cut" => BoolKind::Cut,
                "union" => BoolKind::Union,
                "intersect" => BoolKind::Intersect,
                other => {
                    return err(format!(
                        "boolean: kind `{other}` is not cut, union or intersect"
                    ))
                }
            };
            ok(builder(lua)?
                .boolean(k, a.idx, &t)
                .map_err(|e| format!("boolean: {e}")))
        })?,
    )?;
    f("constrain", lua.create_function(constrain)?)?;
    f("measure", lua.create_function(measure)?)?;
    f(
        "assert",
        lua.create_function(|_, (c, msg): (Value, Option<String>)| {
            if matches!(c, Value::Nil | Value::Boolean(false)) {
                return err(format!(
                    "assert: {}",
                    msg.unwrap_or_else(|| "assertion failed".into())
                ));
            }
            Ok(c)
        })?,
    )?;
    f("audit", lua.create_function(crate::audit::audit)?)?;
    crate::blocks::install(lua)
}

// ---- params ----

fn to_json(v: &Value) -> LResult<J> {
    Ok(match v {
        Value::Nil => J::Null,
        Value::Boolean(b) => J::Bool(*b),
        Value::Integer(i) => J::from(*i),
        Value::Number(n) => serde_json::Number::from_f64(*n).map_or(J::Null, J::Number),
        Value::String(s) => J::String(s.to_str()?.to_string()),
        other => {
            return err(format!(
                "param: default must be a number, text or flag, got {}",
                other.type_name()
            ))
        }
    })
}

/// `param(name, default[, {min=, max=}])`: the caller's value or the default, in SI.
fn param(lua: &Lua, (name, default, range): (String, Value, Option<Table>)) -> LResult<Value> {
    if name.trim().is_empty() || name.len() > 60 {
        return err("param: name must be 1-60 characters");
    }
    let dj = to_json(&default)?;
    let unit = match &dj {
        J::String(s) => dim_of(s),
        _ => None,
    };
    let given = builder(lua)?.params_in.get(&name).cloned();
    let value: J = match (unit, &dj, given) {
        (Some(u), J::String(s), g) => {
            let def = if u == "m" {
                parse_len(s)
            } else {
                parse_angle(s)
            };
            let v = match g {
                Some(x) => param_si(&x, u).map_err(|e| format!("param `{name}`: {e}")),
                None => def,
            };
            J::from(ok(v)?)
        }
        (None, d, Some(g)) => {
            let same = matches!(
                (d, &g),
                (J::Number(_), J::Number(_))
                    | (J::Bool(_), J::Bool(_))
                    | (J::String(_), J::String(_))
            );
            if !same {
                return err(format!(
                    "param `{name}`: expected a value like {d}, got {g}"
                ));
            }
            if d.is_i64() && !g.is_i64() {
                return err(format!("param `{name}`: expected a whole number, got {g}"));
            }
            g
        }
        // a unit comes only from a text default
        (None, d, None) | (Some(_), d, _) => d.clone(),
    };
    if let Some(r) = &range {
        crate::args::only_keys("param", r, &["min", "max"])?;
    }
    if let (Some(r), Some(x)) = (range, value.as_f64()) {
        let bound = |k: &str| -> LResult<Option<f64>> {
            match r.get::<Value>(k)? {
                Value::Nil => Ok(None),
                Value::String(s) => {
                    let s = s.to_str()?.to_string();
                    let u = unit.unwrap_or("m");
                    ok(if u == "m" {
                        parse_len(&s)
                    } else {
                        parse_angle(&s)
                    })
                    .map(Some)
                }
                v => {
                    if unit.is_some() && num(&v).is_some() {
                        return err(format!(
                            "param `{name}`: the value has a unit, so `{k}` needs one too, \
                             like \"500 mm\" or \"30 deg\""
                        ));
                    }
                    Ok(num(&v))
                }
            }
        };
        if let Some(lo) = bound("min")? {
            if x < lo - 1e-12 {
                return err(format!("param `{name}`: {x} is below the minimum {lo}"));
            }
        }
        if let Some(hi) = bound("max")? {
            if x > hi + 1e-12 {
                return err(format!("param `{name}`: {x} is above the maximum {hi}"));
            }
        }
    }
    let mut b = builder(lua)?;
    if !b.params.iter().any(|p| p.name == name) {
        b.params.push(crate::ParamOut {
            name,
            default: dj,
            unit,
            value: value.clone(),
        });
    }
    drop(b);
    Ok(match value {
        J::Bool(x) => Value::Boolean(x),
        J::String(s) => Value::String(lua.create_string(&s)?),
        J::Number(n) if n.is_i64() => Value::Integer(n.as_i64().unwrap_or(0)),
        J::Number(n) => Value::Number(n.as_f64().unwrap_or(0.0)),
        _ => Value::Nil,
    })
}

// ---- profiles ----

pub(crate) fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_uppercase()
}

pub(crate) fn from_catalog(s: &GShape) -> Option<Profile> {
    Some(match *s {
        GShape::Rect { b, h } => Profile::Rect {
            w: Len::m(b),
            h: Len::m(h),
        },
        GShape::Circle { d } => Profile::Circle { r: Len::m(d / 2.0) },
        GShape::I { h, b, tw, tf } => Profile::I {
            h: Len::m(h),
            b: Len::m(b),
            tw: Len::m(tw),
            tf: Len::m(tf),
        },
        GShape::Channel { h, b, tw, tf } => Profile::C {
            h: Len::m(h),
            b: Len::m(b),
            tw: Len::m(tw),
            tf: Len::m(tf),
        },
        GShape::Tee { h, b, tw, tf } => Profile::T {
            h: Len::m(h),
            b: Len::m(b),
            tw: Len::m(tw),
            tf: Len::m(tf),
        },
        GShape::Angle { h, b, t } => Profile::L {
            h: Len::m(h),
            b: Len::m(b),
            t: Len::m(t),
        },
        GShape::Pipe { d, t } => Profile::Ring {
            r_out: Len::m(d / 2.0),
            r_in: Len::m(d / 2.0 - t),
        },
        GShape::Tube { h, b, t } => Profile::Tube {
            w: Len::m(b),
            h: Len::m(h),
            t: Len::m(t),
        },
        _ => return None,
    })
}

fn profiles(lua: &Lua) -> LResult<Table> {
    let t = lua.create_table()?;
    t.set(
        "rect",
        lua.create_function(|_, (MLen(w), MLen(h)): (MLen, MLen)| {
            Ok(Prof(Profile::Rect {
                w: pos("profile.rect", "w", w)?,
                h: pos("profile.rect", "h", h)?,
            }))
        })?,
    )?;
    t.set(
        "circle",
        lua.create_function(|_, MLen(r): MLen| {
            Ok(Prof(Profile::Circle {
                r: pos("profile.circle", "r", r)?,
            }))
        })?,
    )?;
    t.set(
        "ring",
        lua.create_function(|_, (MLen(ro), MLen(ri)): (MLen, MLen)| {
            if !(ri > 0.0 && ri < ro) {
                return err("profile.ring: need 0 < r_in < r_out");
            }
            Ok(Prof(Profile::Ring {
                r_out: pos("profile.ring", "r_out", ro)?,
                r_in: Len::m(ri),
            }))
        })?,
    )?;
    t.set(
        "chs",
        lua.create_function(|_, (MLen(d), MLen(th)): (MLen, MLen)| {
            if !(th > 0.0 && 2.0 * th < d) {
                return err("profile.chs: need 0 < t < d/2");
            }
            Ok(Prof(Profile::Ring {
                r_out: pos("profile.chs", "d", d / 2.0)?,
                r_in: Len::m(d / 2.0 - th),
            }))
        })?,
    )?;
    let tube = |f: &'static str| {
        move |_: &Lua, (MLen(h), MLen(b), MLen(th)): (MLen, MLen, MLen)| {
            if !(th > 0.0 && 2.0 * th < h.min(b)) {
                return err(format!("{f}: need 0 < t < half the smaller side"));
            }
            Ok(Prof(Profile::Tube {
                w: pos(f, "b", b)?,
                h: pos(f, "h", h)?,
                t: Len::m(th),
            }))
        }
    };
    t.set("rhs", lua.create_function(tube("profile.rhs"))?)?;
    let shs = tube("profile.shs");
    t.set(
        "shs",
        lua.create_function(move |l, (MLen(b), MLen(th)): (MLen, MLen)| {
            shs(l, (MLen(b), MLen(b), MLen(th)))
        })?,
    )?;
    for (k, mk) in [("i", 0u8), ("h", 1), ("c", 2), ("t", 3)] {
        let f = format!("profile.{k}");
        t.set(
            k,
            lua.create_function(
                move |_, (MLen(h), MLen(b), MLen(tw), MLen(tf)): (MLen, MLen, MLen, MLen)| {
                    let (h, b, tw, tf) = (
                        pos(&f, "h", h)?,
                        pos(&f, "b", b)?,
                        pos(&f, "tw", tw)?,
                        pos(&f, "tf", tf)?,
                    );
                    if tw.v >= b.v || 2.0 * tf.v >= h.v {
                        return err(format!(
                            "{f}: web must be thinner than b and flanges thinner than h/2"
                        ));
                    }
                    Ok(Prof(match mk {
                        0 => Profile::I { h, b, tw, tf },
                        1 => Profile::H { h, b, tw, tf },
                        2 => Profile::C { h, b, tw, tf },
                        _ => Profile::T { h, b, tw, tf },
                    }))
                },
            )?,
        )?;
    }
    t.set(
        "l",
        lua.create_function(|_, (MLen(h), MLen(b), MLen(th)): (MLen, MLen, MLen)| {
            let f = "profile.l";
            Ok(Prof(Profile::L {
                h: pos(f, "h", h)?,
                b: pos(f, "b", b)?,
                t: pos(f, "t", th)?,
            }))
        })?,
    )?;
    t.set(
        "polygon",
        lua.create_function(|lua, (pts, holes): (Vec<Vec<f64>>, Value)| {
            if pts.len() < 3
                || pts
                    .iter()
                    .any(|p| p.len() != 2 || !p.iter().all(|x| x.is_finite()))
            {
                return err("profile.polygon: need 3 or more points {x, y}");
            }
            if pts.len() > MAX_INPUT_POINTS {
                return err(format!(
                    "profile.polygon: {} points; at most {MAX_INPUT_POINTS}",
                    pts.len()
                ));
            }
            with_holes(lua, pts.iter().map(|p| P2::m(p[0], p[1])).collect(), holes)
        })?,
    )?;
    t.set(
        "named",
        lua.create_function(|_, name: String| {
            let all = catalog();
            match all
                .iter()
                .find(|(n, _)| norm(n) == norm(&name))
                .and_then(|(_, s)| from_catalog(s))
            {
                Some(p) => Ok(Prof(p)),
                None => {
                    let names: Vec<&str> = all.iter().map(|(n, _)| *n).collect();
                    err(format!(
                        "profile.named: `{name}` is not in the catalog ({})",
                        names.join(", ")
                    ))
                }
            }
        })?,
    )?;
    t.set(
        "list",
        lua.create_function(|_, ()| {
            Ok(catalog()
                .into_iter()
                .map(|(n, _)| n.to_string())
                .collect::<Vec<_>>())
        })?,
    )?;
    Ok(t)
}

/// The outline with its openings: `holes` is a list of point lists. An opening that touches,
/// crosses or leaves the outline or another opening is refused.
fn with_holes(_: &Lua, outer: Vec<P2>, holes: Value) -> LResult<Prof> {
    const HOW: &str = "profile.polygon: holes are a list of point lists, e.g. \
        profile.polygon(outer, {{{1, 1}, {2, 1}, {2, 2}}, {{3, 1}, {4, 1}, {4, 2}}})";
    let list = match holes {
        Value::Nil => return Ok(Prof(Profile::Polygon { pts: outer })),
        Value::Table(t) => t,
        _ => return err(HOW),
    };
    let mut holes = vec![];
    let mut points = outer.len();
    for hole in list.clone().sequence_values::<Value>() {
        let n = holes.len() + 1;
        let Value::Table(hole) = hole? else { return err(HOW) };
        let mut ring = vec![];
        for p in hole.sequence_values::<Value>() {
            let Value::Table(p) = p? else { return err(HOW) };
            let xy: Vec<f64> = p.sequence_values::<f64>().collect::<LResult<_>>().map_err(|_| mlua::Error::RuntimeError(HOW.into()))?;
            if xy.len() != 2 || !xy.iter().all(|x| x.is_finite()) {
                return err(format!("profile.polygon: hole {n} needs points {{x, y}}"));
            }
            ring.push(P2::m(xy[0], xy[1]));
        }
        if ring.len() < 3 {
            return err(format!("profile.polygon: hole {n} needs 3 or more points"));
        }
        points += ring.len();
        if points > MAX_INPUT_POINTS || holes.len() >= MAX_HOLES {
            return err(format!("profile.polygon: at most {MAX_HOLES} holes and {MAX_INPUT_POINTS} points"));
        }
        holes.push(ring);
    }
    // a key that is not a number, or a gap, would drop an opening without a word
    if list.pairs::<Value, Value>().count() != holes.len() {
        return err(HOW);
    }
    if holes.is_empty() {
        return Ok(Prof(Profile::Polygon { pts: outer }));
    }
    let flat = |r: &[P2]| r.iter().map(|p| p.to_m()).map(|a| ddc_geom::v2(a[0], a[1])).collect::<Vec<_>>();
    let checked = ddc_geom::profile::Profile::new(
        flat(&outer),
        holes.iter().map(|h| flat(h)).collect(),
        ddc_geom::math::Tol::default(),
    );
    if let Err(e) = checked {
        use ddc_geom::profile::ProfileError as E;
        return err(match e {
            E::HoleOutside { hole } => {
                format!("profile.polygon: hole {} touches, crosses or lies outside the outline", hole + 1)
            }
            e => format!("profile.polygon: {e}"),
        });
    }
    Ok(Prof(Profile::Rings { outer, holes }))
}

// ---- forms ----

/// Member from `a` to `b`; profile y points up unless the member is vertical, then +x is x.
/// The optional fourth argument is a roll angle: a number in radians or text like "30 deg".
fn extrude(_: &Lua, (prof, a, b, roll): (Prof, V3, V3, Option<MAng>)) -> LResult<FormV> {
    check_extent("extrude", a)?;
    check_extent("extrude", b)?;
    let d = b.sub(a);
    let Some(z) = d.unit() else {
        return err("extrude: start and end are the same point");
    };
    let mut x = crate::values::member_x(z);
    if let Some(MAng(r)) = roll {
        let (s, c) = r.sin_cos();
        x = x.scale(c).add(z.cross(x).scale(s));
    }
    Ok(FormV(Shape::Extrude {
        prof: prof.0,
        o: a,
        x,
        z,
        len: d.len(),
    }))
}

/// `chamfer` and `fillet`: the extrusion with its edges treated. `which` speaks in world
/// directions; the form keeps them local, so turning it turns the edges with it.
fn edged(f: &str, form: &FormV, size: f64, round: bool, which: Option<String>) -> LResult<FormV> {
    let Shape::Extrude { prof, o, x, z, len } = &form.0 else {
        return err(match form.0 {
            Shape::Edged { .. } => format!("{f}: the form has its edges treated already; one call takes them all"),
            _ => format!("{f}: works on extrude(...) forms; sweep, loft and revolve are not supported yet"),
        });
    };
    let size = pos(f, "size", size)?;
    let y = z.cross(*x);
    let (mut top, mut bottom, mut sides, mut along) = (false, false, false, None);
    let which = which.unwrap_or_else(|| "all".into());
    match which.as_str() {
        "all" => (top, bottom, sides) = (true, true, true),
        "sides" => sides = true,
        "top" | "bottom" => {
            if z.z.abs() < 1e-6 {
                return err(format!("{f}: a level member has no end facing {which}; use \"along x\", \"along y\" or \"all\""));
            }
            if (z.z > 0.0) == (which == "top") {
                top = true;
            } else {
                bottom = true;
            }
        }
        "along x" | "along y" | "along z" => {
            let k = match which.as_str() {
                "along x" => V3::new(1.0, 0.0, 0.0),
                "along y" => V3::new(0.0, 1.0, 0.0),
                _ => UP,
            };
            let parallel = |v: V3| v.cross(k).len() < 1e-6;
            if parallel(*z) {
                sides = true;
            } else if parallel(*x) || parallel(y) {
                (top, bottom) = (true, true);
                along = Some(if parallel(*x) { ddc_ops::EdgeAxis::X } else { ddc_ops::EdgeAxis::Y });
            } else {
                return err(format!("{f}: no edge of this form runs {which}"));
            }
        }
        other => {
            return err(format!(
                "{f}: unknown edges \"{other}\"; use \"all\", \"top\", \"bottom\", \"sides\", \"along x\", \"along y\" or \"along z\""
            ))
        }
    }
    check_edges(f, prof, *len, size, round, [top, bottom, sides], along)?;
    Ok(FormV(Shape::Edged {
        prof: prof.clone(),
        o: *o,
        x: *x,
        z: *z,
        len: *len,
        edges: ddc_ops::EdgeSpec { size, round, top, bottom, sides, along },
    }))
}

/// Refuses at the script line what the kernel would refuse later, for the outlines a script
/// knows by itself; catalogue sections are checked when the model builds them.
fn check_edges(
    f: &str,
    prof: &Profile,
    len: f64,
    size: Len,
    round: bool,
    [top, bottom, sides]: [bool; 3],
    along: Option<ddc_ops::EdgeAxis>,
) -> LResult<()> {
    use ddc_geom::arc::BulgeRing;
    use ddc_geom::gsolid::{mesh, EdgeCut, Form, Frame, Section, VIEW_SAG};
    let ring = |p: &[P2]| BulgeRing::from_polygon(p.iter().map(|p| ddc_geom::v2(p.to_m()[0], p.to_m()[1])).collect());
    let circle = |r: f64| BulgeRing {
        pts: vec![ddc_geom::v2(r, 0.0), ddc_geom::v2(-r, 0.0)],
        bulges: vec![1.0, 1.0],
    };
    let profile = match prof {
        Profile::Rect { w, h } => {
            let (w, h) = (w.to_m() / 2.0, h.to_m() / 2.0);
            Section::polygon([(-w, -h), (w, -h), (w, h), (-w, h)].iter().map(|&(x, y)| ddc_geom::v2(x, y)).collect())
        }
        Profile::Circle { r } => Section { outer: circle(r.to_m()), holes: vec![] },
        Profile::Ring { r_out, r_in } => Section { outer: circle(r_out.to_m()), holes: vec![circle(r_in.to_m())] },
        Profile::Polygon { pts } => Section { outer: ring(pts), holes: vec![] },
        Profile::Rings { outer, holes } => Section { outer: ring(outer), holes: holes.iter().map(|h| ring(h)).collect() },
        _ => return Ok(()),
    };
    let edges = EdgeCut {
        chamfer: !round,
        size: size.to_m(),
        top,
        bottom,
        sides,
        along: along.map(|a| match a {
            ddc_ops::EdgeAxis::X => ddc_geom::component::Axis::X,
            ddc_ops::EdgeAxis::Y => ddc_geom::component::Axis::Y,
        }),
    };
    // thousands of equal stones ask the same question: one mesh answers them
    thread_local!(static FITS: std::cell::RefCell<std::collections::HashSet<String>> = Default::default());
    let form = Form::Edged { profile, start: 0.0, end: len, edges };
    let key = format!("{form:?}");
    if FITS.with(|s| s.borrow().contains(&key)) {
        return Ok(());
    }
    if let Err(e) = mesh(&form, &Frame::default(), VIEW_SAG) {
        return err(format!("{f}: {e}"));
    }
    FITS.with(|s| {
        let mut s = s.borrow_mut();
        if s.len() >= 1000 {
            s.clear();
        }
        s.insert(key);
    });
    Ok(())
}

fn check_extent(f: &str, p: V3) -> LResult<()> {
    if p.x.abs().max(p.y.abs()).max(p.z.abs()) > MAX_EXTENT {
        return err(format!(
            "{f}: a coordinate is beyond {MAX_EXTENT} m (check the unit)"
        ));
    }
    Ok(())
}

fn path_of(f: &str, pts: Vec<V3>, bulges: Option<Vec<f64>>, closed: bool) -> LResult<PathV> {
    if pts.len() < 2 || pts.iter().any(|p| !p.finite()) {
        return err(format!("{f}: need 2 or more finite points"));
    }
    if pts.len() > MAX_INPUT_POINTS {
        return err(format!("{f}: {} points; at most {MAX_INPUT_POINTS}", pts.len()));
    }
    let segs = if closed { pts.len() } else { pts.len() - 1 };
    let bulges = bulges.unwrap_or_else(|| vec![0.0; segs]);
    if bulges.len() != segs {
        return err(format!("{f}: {} bulges for {segs} segments", bulges.len()));
    }
    Ok(PathV {
        pts,
        bulges,
        closed,
    })
}

/// Arc in the horizontal plane through `c`, from angle `a0` to `a1`; a full turn is closed.
fn arc(f: &str, c: V3, r: f64, a0: f64, a1: f64) -> LResult<PathV> {
    if !(r.is_finite() && r > 0.0) {
        return err(format!("{f}: radius must be positive"));
    }
    let at = |a: f64| V3::new(c.x + r * a.cos(), c.y + r * a.sin(), c.z);
    let sweep = a1 - a0;
    if sweep.abs() < 1e-9 {
        return err(format!("{f}: zero angle"));
    }
    if sweep.abs() >= 2.0 * PI - 1e-9 {
        let s = sweep.signum();
        return Ok(PathV {
            pts: vec![at(a0), at(a0 + s * PI)],
            bulges: vec![s, s],
            closed: true,
        });
    }
    Ok(PathV {
        pts: vec![at(a0), at(a1)],
        bulges: vec![(sweep / 4.0).tan()],
        closed: false,
    })
}

/// Solid of revolution: profile points (r, z) with r ≥ 0 the distance from the axis and z the
/// distance along it from `a` towards `b`, turned about the axis by `angle` (default a full turn).
fn revolve_axis(_: &Lua, (prof, a, b, angle): (Prof, V3, V3, Option<MAng>)) -> LResult<FormV> {
    check_extent("revolve_axis", a)?;
    check_extent("revolve_axis", b)?;
    let Some(z) = b.sub(a).unit() else {
        return err("revolve_axis: axis points a and b are the same");
    };
    let angle = angle.map_or(2.0 * PI, |MAng(r)| r);
    if !(angle.abs() > 1e-6 && angle.abs() <= 2.0 * PI + 1e-9) {
        return err("revolve_axis: angle must be in (0, 360] degrees");
    }
    let e = crate::audit::extents(&prof.0);
    if !matches!(prof.0, ddc_ops::Profile::Polygon { .. }) || e[0] < -1e-9 || e[1] <= 1e-9 {
        return err("revolve_axis: profile must be a list of {r, z} points with r >= 0 and some r > 0");
    }
    let angle = if (angle.abs() - 2.0 * PI).abs() < 1e-9 { 2.0 * PI * angle.signum() } else { angle };
    let x = crate::values::member_x(z);
    Ok(FormV(Shape::Revolve { prof: prof.0, a, b, x, angle }))
}

fn loft(lua: &Lua, secs: Vec<Table>) -> LResult<FormV> {
    if secs.len() < 2 {
        return err("loft: need 2 or more sections {profile, at}");
    }
    if secs.len() > MAX_INPUT_POINTS {
        return err(format!("loft: {} sections; at most {MAX_INPUT_POINTS}", secs.len()));
    }
    let mut out = Vec::with_capacity(secs.len());
    for s in secs {
        crate::args::only_keys("loft", &s, &["profile", "at", "1", "2"])?;
        let p: Value = s.get("profile").or_else(|_| s.get(1))?;
        let p = if p.is_nil() { s.get(1)? } else { p };
        let at: Value = s.get("at")?;
        let at = if at.is_nil() { s.get(2)? } else { at };
        out.push((Prof::from_lua(p, lua)?.0, V3::from_lua(at, lua)?));
    }
    Ok(FormV(Shape::Loft { secs: out, place: None }))
}

/// Points all pattern copies of a whole run may hold together (Rust memory, outside the Lua
/// limit).
pub(crate) const MAX_COPY_POINTS: usize = 4_000_000;
/// Openings one polygon may have; each pair of them is checked against each other.
const MAX_HOLES: usize = 2_000;
/// Points one polygon, path or loft may be given.
const MAX_INPUT_POINTS: usize = 100_000;

fn repeat(lua: &Lua, s: &FormV, n: i64, m: &Mat) -> LResult<Vec<FormV>> {
    if !(1..=100_000).contains(&n) {
        return err("pattern: count must be 1..100000");
    }
    let cost = s.weight().saturating_mul(n as usize);
    let mut b = builder(lua)?;
    let total = b.copy_points.saturating_add(cost);
    if total > MAX_COPY_POINTS {
        return err(format!(
            "pattern: {n} copies of a form with {} points need {cost} points, {} already \
             copied in this run; at most {MAX_COPY_POINTS} per run",
            s.weight(),
            b.copy_points
        ));
    }
    b.copy_points = total;
    drop(b);
    let mut out = Vec::with_capacity(n as usize);
    let mut cur = s.clone();
    for _ in 0..n {
        let next = ok(cur.transform(m))?;
        out.push(std::mem::replace(&mut cur, next));
    }
    Ok(out)
}

// ---- parts, groups, components ----

fn make_part(lua: &Lua, name: &str, s: &FormV, mat: Option<String>, ifc: Option<IfcClass>) -> LResult<PartH> {
    let idx = ok(builder(lua)?
        .part(name, s, mat, ifc)
        .map_err(|e| format!("part: {e}")))?;
    let (a, b) = s.ends();
    Ok(PartH {
        idx,
        a,
        b,
        len: s.length(),
    })
}

/// `part(name, form[, material])` or `part(form[, material])`.
fn part(lua: &Lua, args: Variadic<Value>) -> LResult<PartH> {
    let mut it = args.into_iter();
    let first = it.next().unwrap_or(Value::Nil);
    let (name, form) = match first {
        Value::String(s) => (s.to_str()?.to_string(), it.next().unwrap_or(Value::Nil)),
        other => ("part".to_string(), other),
    };
    let form = FormV::from_lua(form, lua)
        .map_err(|_| mlua::Error::RuntimeError("part: second argument must be a form".into()))?;
    let po = crate::geo_build::part_opts(lua, it.next().unwrap_or(Value::Nil))?;
    let idx = ok(builder(lua)?
        .part_in(&name, &form, po.material, po.ifc, po.level)
        .map_err(|e| format!("part: {e}")))?;
    let (a, b) = form.ends();
    Ok(PartH { idx, a, b, len: form.length() })
}

/// `member(name, a, b, section[, role])`: a straight beam or brace row of a catalogue section
/// ("CHS 168.3x8"); role is "beam" or "brace" (default).
fn member(
    lua: &Lua,
    (name, a, b, section, role): (String, V3, V3, String, Option<String>),
) -> LResult<PartH> {
    let role = match role.as_deref() {
        None | Some("brace") => ddc_ops::MemberRole::Brace,
        Some("beam") => ddc_ops::MemberRole::Beam,
        Some(r) => return err(format!("member: role `{r}` is beam or brace")),
    };
    let idx = ok(builder(lua)?
        .member(&name, a, b, &section, role, 0.1)
        .map_err(|e| format!("member: {e}")))?;
    Ok(PartH { idx, a, b, len: b.sub(a).len() })
}

/// `member{from, to, profile, role, material, name, roll}`: one straight member of any
/// section from `from` to `to`; the role gives its IFC class (column, beam, brace, chord...).
fn member_of(lua: &Lua, t: Table) -> LResult<PartH> {
    let o = crate::blocks::Opts::new("member", Some(t), lua)?;
    let (Some(a), Some(b)) = (o.opt_point("from")?, o.opt_point("to")?) else {
        return err("member: needs from and to, e.g. member{from = vec3(0, 0, 0), to = vec3(0, 0, 4), profile = \"HEA 200\", role = \"column\"}");
    };
    let prof = o.prof("profile", "CHS 168.3x8")?;
    let role = o.text("role", "member")?;
    let mat = o.mat("material", "S355")?;
    let name = o.text("name", &role)?;
    let roll = o.ang("roll", 0.0)?;
    o.done()?;
    let Some(form) = crate::blocks::member_form(&prof, a, b, roll) else {
        return err("member: from and to are the same point");
    };
    // its material has a default, so the thin-sheet floor of a part is not for a member
    if !(b.sub(a).len() >= crate::emit::MIN_PART) {
        return err(format!("member: `{name}` is shorter than 5 mm"));
    }
    let ifc = crate::blocks::ifc_of(crate::blocks::PartKind::Member, &role);
    let idx = ok(builder(lua)?
        .part(&name, &form, Some(mat), ifc)
        .map_err(|e| format!("member: {e}")))?;
    Ok(PartH { idx, a, b, len: b.sub(a).len() })
}

/// `material{name, roughness, metallic, opacity, ior}`: surface values of the material of
/// that name (0..1, ior 1..3); a value left out keeps the library class value.
fn material(lua: &Lua, t: Option<Table>) -> LResult<()> {
    let o = crate::blocks::Opts::new("material", t, lua)?;
    let name = o.text("name", "")?;
    if name.trim().is_empty() {
        return err("material: needs a name, e.g. material{name = \"Brushed steel\", roughness = 0.3, metallic = 1}");
    }
    let mut v = [None; 4];
    for (i, (k, lo, hi)) in [("roughness", 0.0, 1.0), ("metallic", 0.0, 1.0), ("opacity", 0.0, 1.0), ("ior", 1.0, 3.0)]
        .into_iter()
        .enumerate()
    {
        if !matches!(o.value(k)?, Value::Nil) {
            v[i] = Some(o.num(k, 0.0, lo, hi)?);
        }
    }
    o.done()?;
    ok(builder(lua)?.material_surface(&name, v).map_err(|e| format!("material: {e}")))
}

/// `slab{outline, z, thickness, holes, role, material, name}`: a flat slab, outline in plan,
/// top at `z`.
fn slab(lua: &Lua, t: Option<Table>) -> LResult<PartH> {
    let o = crate::blocks::Opts::new("slab", t, lua)?;
    let Some(outline) = o.points("outline")? else {
        return err("slab: needs an outline, e.g. slab{outline = {{0, 0}, {6, 0}, {6, 4}, {0, 4}}, z = 3, thickness = \"200 mm\"}");
    };
    let z = o.len("z", 0.0)?;
    let th = o.len_in("thickness", 0.2, 0.01, 5.0)?;
    let mut holes = vec![];
    if let Some(ht) = o.table("holes")? {
        for h in ht.sequence_values::<Table>() {
            let ring = h?
                .sequence_values::<Value>()
                .map(|p| crate::blocks::point("slab", "holes", p?))
                .collect::<LResult<Vec<V3>>>()?;
            holes.push(ring);
        }
    }
    let role = o.text("role", "slab")?;
    let mat = o.mat("material", "concrete")?;
    let name = o.text("name", &role)?;
    o.done()?;
    let form = crate::blocks::slab_form("slab", &outline, &holes, z, th)?;
    let ifc = crate::blocks::ifc_of(crate::blocks::PartKind::Slab, &role);
    let idx = ok(builder(lua)?
        .part(&name, &form, Some(mat), ifc)
        .map_err(|e| format!("slab: {e}")))?;
    let c = outline.iter().fold(V3::new(0.0, 0.0, 0.0), |s, p| s.add(*p)).scale(1.0 / outline.len() as f64);
    let (a, b) = (V3::new(c.x, c.y, z - th), V3::new(c.x, c.y, z));
    Ok(PartH { idx, a, b, len: th })
}

const TERRAIN_USE: &str = "terrain: needs points with heights, e.g. terrain{points = {{0, 0, -3}, {40, 0, -3}, {40, 30, 2}, {0, 30, 2}}}";

fn xyz(p: V3) -> P3 {
    P3::m(p.x, p.y, p.z)
}

/// A list of plan points `{{x, y}, ...}`.
fn plan_of(o: &crate::blocks::Opts, k: &'static str) -> LResult<Vec<P2>> {
    Ok(o.points(k)?.unwrap_or_default().iter().map(|p| P2::m(p.x, p.y)).collect())
}

/// Most breaklines, regions or pads of one terrain.
const MAX_TERRAIN_LISTS: usize = 1_000;

/// Counts `n` more points of a terrain against [`MAX_INPUT_POINTS`], all its lists together.
fn take(total: &mut usize, n: usize) -> LResult<()> {
    *total += n;
    if *total > MAX_INPUT_POINTS {
        return err(format!("terrain: at most {MAX_INPUT_POINTS} points in all its lists together"));
    }
    Ok(())
}

fn few(k: &str, n: usize) -> LResult<()> {
    if n >= MAX_TERRAIN_LISTS {
        return err(format!("terrain: at most {MAX_TERRAIN_LISTS} {k}"));
    }
    Ok(())
}

/// `terrain{points, breaklines, outline, regions, pads, thickness, material, name}`: the ground
/// (hill, shore, pit, sea bed) as the topography element, with contours, sections, cut and fill.
fn terrain(lua: &Lua, t: Option<Table>) -> LResult<()> {
    let o = crate::blocks::Opts::new("terrain", t, lua)?;
    let name = o.text("name", "Terrain")?;
    let material = o.mat("material", "earth")?;
    let thickness = o.len_in("thickness", 1.0, 0.01, 1000.0)?;
    let Some(points) = o.points("points")? else {
        return err(TERRAIN_USE);
    };
    let points: Vec<P3> = points.into_iter().map(xyz).collect();
    let mut total = 0;
    take(&mut total, points.len())?;
    let mut breaklines = vec![];
    if let Some(bt) = o.table("breaklines")? {
        for line in bt.sequence_values::<Table>() {
            few("breaklines", breaklines.len())?;
            let mut out = vec![];
            // counted as read: one list repeated many times costs Lua nothing
            for p in line?.sequence_values::<Value>() {
                take(&mut total, 1)?;
                out.push(xyz(crate::blocks::point("terrain", "breaklines", p?)?));
            }
            breaklines.push(out);
        }
    }
    let boundary = plan_of(&o, "outline")?;
    take(&mut total, boundary.len())?;
    let mut regions = vec![];
    if let Some(rt) = o.table("regions")? {
        for r in rt.sequence_values::<Table>() {
            few("regions", regions.len())?;
            let r = crate::blocks::Opts::new("terrain region", Some(r?), lua)?;
            let outline = plan_of(&r, "outline")?;
            take(&mut total, outline.len())?;
            regions.push(TerrainRegion {
                name: r.text("name", "Area")?,
                material: r.mat("material", "grass")?,
                outline,
            });
            r.done()?;
        }
    }
    let mut pads = vec![];
    if let Some(pt) = o.table("pads")? {
        for p in pt.sequence_values::<Table>() {
            few("pads", pads.len())?;
            let p = crate::blocks::Opts::new("terrain pad", Some(p?), lua)?;
            let outline = plan_of(&p, "outline")?;
            take(&mut total, outline.len())?;
            pads.push(TerrainPad {
                name: p.text("name", "Pad")?,
                elevation: Len::m(p.len("z", 0.0)?),
                slope: p.num("slope", 1.5, 0.0, 100.0)?,
                thickness: Len::m(p.len_in("thickness", 0.0, 0.0, 100.0)?),
                material: p.mat("material", "gravel")?,
                outline,
            });
            p.done()?;
        }
    }
    o.done()?;
    let title = name.clone();
    ok(builder(lua)?
        .terrain(&title, move |slot| GeoOp::Terrain {
            slot,
            name,
            material: Some(material),
            thickness: Len::m(thickness),
            points,
            breaklines,
            boundary,
            regions,
            pads,
        })
        .map_err(|e| format!("terrain: {e}")))
}

/// Deepest list of lists `group` follows; a list that holds itself would never end.
const MAX_NEST: usize = 32;

fn collect(lua: &Lua, v: Value, out: &mut Vec<usize>, depth: usize) -> LResult<()> {
    if depth > MAX_NEST {
        return err("group: lists are nested too deeply; does a list contain itself?");
    }
    match &v {
        Value::UserData(u) if u.is::<PartH>() => out.push(u.borrow::<PartH>()?.idx),
        Value::UserData(u) if u.is::<GroupH>() => out.extend(u.borrow::<GroupH>()?.parts.iter()),
        Value::Table(t) => {
            for x in t.sequence_values::<Value>() {
                collect(lua, x?, out, depth + 1)?;
            }
        }
        other => {
            return err(format!(
                "group: children must be parts or groups, got {}",
                other.type_name()
            ))
        }
    }
    Ok(())
}

/// `group(name, children)`: a list of parts and groups, or a function whose parts it takes.
fn group(lua: &Lua, (name, kids): (String, Value)) -> LResult<GroupH> {
    let mut parts = vec![];
    if let Value::Function(f) = &kids {
        // one borrow per statement: a second guard alive beside the first panics
        let from = builder(lua)?.parts.len();
        let made = builder(lua)?.bim.len();
        f.call::<()>(())?;
        parts.extend(from..builder(lua)?.parts.len());
        for e in &mut builder(lua)?.bim[made..] {
            e.path.insert(0, name.clone());
        }
    } else {
        collect(lua, kids, &mut parts, 0)?;
    }
    parts.sort_unstable();
    parts.dedup();
    ok(builder(lua)?
        .group(&name, &parts)
        .map_err(|e| format!("group: {e}")))?;
    Ok(GroupH { name, parts })
}

fn define_component(lua: &Lua, (name, def): (String, Value)) -> LResult<Comp> {
    let def = match def {
        Value::Function(f) => f.call::<Value>(())?,
        v => v,
    };
    let Value::Table(t) = def else {
        return err("define_component: give a list of forms or {name, form} pairs");
    };
    let mut forms = vec![];
    for (i, x) in t.sequence_values::<Value>().enumerate() {
        let x = x?;
        let item = match &x {
            Value::UserData(u) if u.is::<FormV>() => {
                (format!("f{}", i + 1), FormV::from_lua(x, lua)?, None, None)
            }
            Value::Table(p) => {
                crate::args::only_keys(
                    "define_component",
                    p,
                    &["name", "form", "material", "ifc", "class", "predefined", "type"],
                )?;
                let n: Option<String> = p.get("name")?;
                let fv: Value = p.get("form")?;
                let mat: Option<String> = p.get("material")?;
                (
                    n.unwrap_or_else(|| format!("f{}", i + 1)),
                    FormV::from_lua(fv, lua)?,
                    mat,
                    crate::geo_build::item_ifc(p, i + 1)?,
                )
            }
            other => {
                return err(format!(
                    "define_component: item {} is a {}",
                    i + 1,
                    other.type_name()
                ))
            }
        };
        forms.push(item);
    }
    if forms.is_empty() {
        return err("define_component: no forms");
    }
    Ok(Comp { name, forms })
}

/// `place(component, at[, rot][, role])`: rot is an angle about the vertical or a transform; a
/// string in its place (or after it) is the role: the placed group also becomes one component
/// row of that name (`place(blade, v(0, 0, 80), "blade")`), so counts read it as a blade.
fn place(lua: &Lua, (c, at, rot, role): (Comp, V3, Option<Value>, Option<String>)) -> LResult<GroupH> {
    let (rot, role) = match rot {
        Some(Value::String(s)) => (None, Some(s.to_str()?.to_string())),
        other => (other, role),
    };
    let r = match rot {
        None | Some(Value::Nil) => Mat::ID,
        Some(v) => match num(&v) {
            Some(a) => Mat::rot(UP, a),
            None => Mat::from_lua(v, lua)?,
        },
    };
    let m = Mat::translate(at).then(&r);
    let mut parts = vec![];
    for (n, s, mat, ifc) in &c.forms {
        let s = ok(s.transform(&m).map_err(|e| format!("place: {e}")))?;
        parts.push(make_part(lua, n, &s, mat.clone(), ifc.clone())?.idx);
    }
    if let Some(role) = role {
        ok(builder(lua)?.tag(&parts, &role, at).map_err(|e| format!("place: {e}")))?;
    }
    ok(builder(lua)?
        .group(&c.name, &parts)
        .map_err(|e| format!("place: {e}")))?;
    Ok(GroupH {
        name: c.name,
        parts,
    })
}

// ---- checks ----

fn ends_of(lua: &Lua, v: Value) -> LResult<Vec<V3>> {
    Ok(match &v {
        Value::UserData(u) if u.is::<V3>() => vec![V3::from_lua(v, lua)?],
        Value::UserData(u) if u.is::<PartH>() => {
            let p = u.borrow::<PartH>()?;
            vec![p.a, p.b]
        }
        Value::UserData(u) if u.is::<FormV>() => {
            let (a, b) = u.borrow::<FormV>()?.ends();
            vec![a, b]
        }
        other => {
            return err(format!(
                "expected a point, part or form, got {}",
                other.type_name()
            ))
        }
    })
}

fn axis_of(lua: &Lua, v: Value) -> LResult<V3> {
    let e = ends_of(lua, v)?;
    let d = if e.len() == 1 { e[0] } else { e[1].sub(e[0]) };
    d.unit()
        .ok_or_else(|| mlua::Error::RuntimeError("constrain: zero-length axis".into()))
}

fn min_gap(a: &[V3], b: &[V3]) -> f64 {
    a.iter()
        .flat_map(|p| b.iter().map(move |q| p.sub(*q).len()))
        .fold(f64::INFINITY, f64::min)
}

/// Checked now, from the script's own exact geometry; a broken one stops the run here.
fn constrain(lua: &Lua, (kind, a, b, v): (String, Value, Value, Option<f64>)) -> LResult<()> {
    let held = match kind.as_str() {
        "coincident" => {
            let g = min_gap(&ends_of(lua, a)?, &ends_of(lua, b)?);
            (g <= TOL)
                .then_some(())
                .ok_or(format!("ends are {:.1} mm apart (1 mm allowed)", g * 1e3))
        }
        "distance" => {
            let want = v.ok_or_else(|| {
                mlua::Error::RuntimeError("constrain: distance needs a value".into())
            })?;
            let g = min_gap(&ends_of(lua, a)?, &ends_of(lua, b)?);
            ((g - want).abs() <= TOL).then_some(()).ok_or(format!(
                "distance is {:.1} mm, wanted {:.1} mm",
                g * 1e3,
                want * 1e3
            ))
        }
        "parallel" | "perpendicular" => {
            let c = axis_of(lua, a)?.dot(axis_of(lua, b)?).abs();
            let good = if kind == "parallel" {
                (1.0 - c) <= ANG_TOL
            } else {
                c <= ANG_TOL
            };
            good.then_some(())
                .ok_or(format!("axes are not {kind} (cos {c:.6})"))
        }
        other => {
            return err(format!(
                "constrain: kind `{other}` is not coincident, distance, parallel or perpendicular"
            ))
        }
    };
    ok(held.map_err(|e| format!("constrain {kind}: {e}")))?;
    builder(lua)?.constraints += 1;
    Ok(())
}

/// `measure(a, b)`: distance of points; `measure(x)`: length of a part, form or path.
fn measure(lua: &Lua, (a, b): (Value, Option<Value>)) -> LResult<f64> {
    let v = match b {
        Some(b) if !b.is_nil() => min_gap(&ends_of(lua, a)?, &ends_of(lua, b)?),
        _ => match &a {
            Value::UserData(u) if u.is::<PartH>() => u.borrow::<PartH>()?.len,
            Value::UserData(u) if u.is::<FormV>() => u.borrow::<FormV>()?.length(),
            Value::UserData(u) if u.is::<PathV>() => u.borrow::<PathV>()?.length(),
            Value::UserData(u) if u.is::<V3>() => u.borrow::<V3>()?.len(),
            other => return err(format!("measure: cannot measure a {}", other.type_name())),
        },
    };
    let mut bl = builder(lua)?;
    // the caller's own line: the hook's last line may predate a one-line chunk
    let line = lua
        .inspect_stack(1, |d| d.current_line())
        .flatten()
        .map_or(bl.line, |l| l as u32);
    bl.measures.push(Measure {
        line,
        value: v,
        unit: "m",
    });
    Ok(v)
}

/// Deterministic `pairs`: numbers ascending, then text in byte order.
pub(crate) fn sorted_pairs(lua: &Lua, t: Table) -> LResult<(Function, Table, Value)> {
    let mut keys: Vec<Value> = vec![];
    for kv in t.pairs::<Value, Value>() {
        keys.push(kv?.0);
    }
    let rank = |v: &Value| -> LResult<(u8, f64, Vec<u8>)> {
        Ok(match v {
            Value::Integer(i) => (0, *i as f64, vec![]),
            Value::Number(n) => (0, *n, vec![]),
            Value::String(s) => (1, 0.0, s.as_bytes().to_vec()),
            Value::Boolean(b) => (2, f64::from(u8::from(*b)), vec![]),
            other => {
                return err(format!(
                    "pairs: keys of type {} have no stable order",
                    other.type_name()
                ))
            }
        })
    };
    let mut ranked = keys
        .into_iter()
        .map(|k| Ok((rank(&k)?, k)))
        .collect::<LResult<Vec<_>>>()?;
    ranked.sort_by(|a, b| {
        a.0 .0
            .cmp(&b.0 .0)
            .then(a.0 .1.total_cmp(&b.0 .1))
            .then(a.0 .2.cmp(&b.0 .2))
    });
    let keys: Vec<Value> = ranked.into_iter().map(|x| x.1).collect();
    let at = Cell::new(0usize);
    let next = lua.create_function(move |_, (t, _): (Table, Value)| {
        let i = at.get();
        at.set(i + 1);
        match keys.get(i) {
            Some(k) => Ok((k.clone(), t.raw_get::<Value>(k.clone())?)),
            None => Ok((Value::Nil, Value::Nil)),
        }
    })?;
    Ok((next, t, Value::Nil))
}
