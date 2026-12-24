// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! How many arguments each script function takes. Lua drops extra ones without a word, so a
//! mistyped call would build something else than was asked: every library function refuses them.

use mlua::{FromLuaMulti, IntoLuaMulti, Lua, MultiValue, Table, UserDataMethods, Value};

/// Functions of the library that take one options table.
const BLOCKS: &str = "tower arch vault helix_stair helix_ramp fins pagoda surface_grid shell geodesic \
hypar_umbrella membrane perforated_panel freeform lattice_between lattice_volume lattice_girder plate \
bolt rivet bridge stadium_roof space_frame end_plate_connection fin_plate_connection gusset_connection terrain";

/// The most arguments `name` takes (`table.function` for members); none for a name not listed.
pub(crate) fn most(name: &str) -> Option<usize> {
    Some(match name {
        "identity" | "profile.list" | "model.levels" => 0,
        "translate" | "rot_x" | "rot_y" | "rot_z" | "len" | "angle" | "mm" | "cm" | "m" | "deg" | "slab"
        | "material" | "loft" | "audit" | "wall" | "door" | "window" | "room" | "roof" | "place_family" | "pipe"
        | "profile.circle" | "profile.named" | "curve.circle" | "curve.ellipse" | "curve.helix" | "curve.nurbs"
        | "surf.hypar" | "surf.bilinear" | "surf.dome" | "surf.vault" | "surf.loft" | "surf.ruled"
        | "surf.revolve" | "surf.wave" | "model.elements" => 1,
        "rot" | "polyline" | "transform" | "group" | "define_component" | "measure" | "assert"
        | "profile.rect" | "profile.ring" | "profile.chs" | "profile.shs" | "profile.polygon" | "curve.spline"
        | "curve.bezier" | "curve.offset" | "curve.line" | "curve.polyline" | "pattern_grid" => 2,
        "vec3" | "param" | "sweep" | "pattern" | "pattern_linear" | "part" | "parts" | "boolean" | "profile.rhs"
        | "profile.l" | "surf.sample" | "chamfer" | "fillet" => 3,
        "extrude" | "arc" | "revolve" | "revolve_axis" | "pattern_radial" | "place" | "constrain"
        | "profile.i" | "profile.h" | "profile.c" | "profile.t" | "curve.arc3" | "pattern_curve" => 4,
        "member" | "curve.fn" | "pattern_surface" => 5,
        _ if BLOCKS.split_whitespace().any(|b| b == name) => 1,
        _ => return None,
    })
}

/// Refuses a call with arguments the function does not take; trailing `nil`s are not arguments.
pub(crate) fn check(name: &str, args: &MultiValue) -> mlua::Result<()> {
    let Some(mut most) = most(name) else { return Ok(()) };
    // `part(form, material)` has no name in front
    if name == "part" && !matches!(args.front(), Some(Value::String(_))) {
        most = 2;
    }
    check_count(name, most, args)
}

/// The count rule of [`check`] for a method or call that names its own maximum.
pub(crate) fn check_count(name: &str, most: usize, args: &MultiValue) -> mlua::Result<()> {
    let given = args.iter().enumerate().filter(|(_, v)| !v.is_nil()).map(|(i, _)| i + 1).last().unwrap_or(0);
    if given > most {
        let s = if most == 1 { "" } else { "s" };
        return Err(mlua::Error::RuntimeError(format!(
            "{name}: takes at most {most} argument{s}, got {given}; the extra ones would have no effect"
        )));
    }
    Ok(())
}

/// `add_method` that refuses arguments the method does not take.
pub(crate) fn method<T, M, A, R>(
    m: &mut M,
    name: &'static str,
    most: usize,
    f: impl Fn(&Lua, &T, A) -> mlua::Result<R> + mlua::MaybeSend + 'static,
) where
    T: 'static,
    M: UserDataMethods<T>,
    A: FromLuaMulti,
    R: IntoLuaMulti,
{
    m.add_method(name, move |lua, this, args: MultiValue| {
        check_count(name, most, &args)?;
        f(lua, this, A::from_lua_multi(args, lua)?)
    });
}

/// Refuses a key of an option table that `f` does not read.
pub(crate) fn only_keys(f: &str, t: &Table, known: &[&str]) -> mlua::Result<()> {
    let mut bad = vec![];
    for pair in t.clone().pairs::<Value, Value>() {
        match pair?.0 {
            Value::String(k) if known.contains(&&*k.to_str()?) => {}
            Value::Integer(i) if known.contains(&i.to_string().as_str()) => {}
            Value::String(k) => bad.push(k.to_str()?.to_string()),
            Value::Integer(i) => bad.push(format!("[{i}]")),
            other => bad.push(other.type_name().to_string()),
        }
    }
    if bad.is_empty() {
        return Ok(());
    }
    bad.sort();
    let names: Vec<&str> = known.iter().filter(|k| k.parse::<i64>().is_err()).copied().collect();
    Err(mlua::Error::RuntimeError(format!("{f}: unknown key `{}`; keys are {}", bad.join("`, `"), names.join(", "))))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every function the library installs has its count here.
    #[test]
    fn every_library_function_has_an_argument_count() {
        let lua = mlua::Lua::new();
        lua.set_app_data(crate::emit::Builder::default());
        let known = crate::hint::global_names(&lua);
        crate::stdlib::install(&lua).unwrap();
        crate::model_api::install(&lua, None).unwrap();
        let mut missing = vec![];
        for (k, v) in lua.globals().pairs::<String, Value>().filter_map(Result::ok) {
            if known.contains(&k) {
                continue;
            }
            match v {
                Value::Function(_) if most(&k).is_none() => missing.push(k),
                Value::Table(t) => {
                    for (n, item) in t.pairs::<String, Value>().filter_map(Result::ok) {
                        let full = format!("{k}.{n}");
                        if item.is_function() && most(&full).is_none() {
                            missing.push(full);
                        }
                    }
                }
                _ => {}
            }
        }
        assert!(missing.is_empty(), "no argument count: {missing:?}");
    }
}
