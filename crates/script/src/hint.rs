// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Script errors as line, column, message and a hint the assistant can act on.

use crate::{ErrorKind, LimitKind, ScriptError, STD_NAMES};

pub(crate) const PARAMS: &str =
    "pass params as {name: value}; lengths as text with a unit like \"12 m\"";

pub(crate) fn limit(k: LimitKind, allow_many: bool, hard: usize, ops: u64) -> String {
    match k {
        LimitKind::Cpu | LimitKind::Ops if ops >= crate::OPS_HARD => format!(
            "make loops shorter, use pattern() and components, or check for a loop that never ends; {} operations is the highest value the script engine allows",
            crate::OPS_HARD
        ),
        LimitKind::Cpu | LimitKind::Ops => format!(
            "make loops shorter, use pattern() and components, or check for a loop that never ends (no setting or flag ends such a loop); a long script that does end can have a higher operations limit and CPU time with `ddc run ... --max-ops N` on the command line, N up to {}",
            crate::OPS_HARD
        ),
        LimitKind::Memory => "keep fewer values in tables; build parts as you go;              this limit is fixed in the script engine and has no setting or flag"
            .to_string(),
        LimitKind::Elements if allow_many => format!(
            "{hard} elements is the highest value the script engine allows and cannot be raised:              build fewer parts (coarser division)"
        ),
        LimitKind::Elements => format!(
            "build fewer parts (coarser division), or allow many elements to raise the limit to              {hard}: `ddc run ... --allow-many` on the command line, allow_many in the assistant tool"
        ),
    }
}

/// Innermost message and the innermost traceback that names a script line.
fn flatten(e: &mlua::Error) -> (String, String) {
    match e {
        mlua::Error::CallbackError { traceback, cause } => {
            let (m, t) = flatten(cause);
            let t = if line_in(&t).is_some() {
                t
            } else {
                traceback.clone()
            };
            (m, t)
        }
        mlua::Error::WithContext { cause, .. } => flatten(cause),
        mlua::Error::BadArgument { to, pos, cause, .. } => {
            let (m, t) = flatten(cause);
            let to = to.clone().unwrap_or_default();
            (format!("bad argument #{pos} to '{to}': {m}"), t)
        }
        mlua::Error::RuntimeError(m) => (m.clone(), String::new()),
        mlua::Error::SyntaxError { message, .. } => (message.clone(), String::new()),
        other => (other.to_string(), String::new()),
    }
}

fn line_in(s: &str) -> Option<u32> {
    let i = s.find("script:")?;
    let rest = &s[i + 7..];
    let end = rest.find(|c: char| !c.is_ascii_digit())?;
    rest[..end].parse().ok().filter(|_| end > 0)
}

fn clean(m: &str) -> String {
    let m = m.split("\nstack traceback").next().unwrap_or(m);
    let m = match (m.find("script:"), line_in(m)) {
        (Some(i), Some(l)) => m[i + 7 + l.to_string().len()..]
            .trim_start_matches(':')
            .trim(),
        _ => m.trim(),
    };
    let m = m.replace("Lua ", "").replace("runtime error: ", "");
    // conversion messages carry the indentation of their source text
    m.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Argument number and function of "bad argument #2 to 'extrude': ...".
fn bad_arg(m: &str) -> Option<(usize, String)> {
    let r = m.strip_prefix("bad argument #")?;
    let n: usize = r[..r.find(' ')?].parse().ok()?;
    let f = quoted(r)?;
    (!f.is_empty()).then(|| (n, f.to_string()))
}

/// Name of the first native function in a traceback: `[C]: in function 'extrude'`.
fn function_in(tb: &str) -> Option<&str> {
    let i = tb.find("[C]: in function '")? + "[C]: in function '".len();
    let n = tb[i..].find('\'')?;
    Some(&tb[i..i + n]).filter(|f| !f.is_empty())
}

fn quoted(m: &str) -> Option<&str> {
    let a = m.find('\'')?;
    let b = m[a + 1..].find('\'')?;
    Some(&m[a + 1..a + 1 + b])
}

/// 1-based column of the most telling token of the message on that line.
fn column(src: &str, line: u32, msg: &str) -> u32 {
    let text = src
        .lines()
        .nth(line.saturating_sub(1) as usize)
        .unwrap_or("");
    let at = |needle: &str| -> Option<u32> {
        if needle.is_empty() {
            return None;
        }
        text.find(needle)
            .map(|i| text[..i].chars().count() as u32 + 1)
    };
    let op = |ops: &[&str]| ops.iter().filter_map(|o| at(o)).min();
    let by_op = if msg.contains("concatenate") {
        op(&[".."])
    } else if msg.contains("arithmetic") {
        op(&[" + ", " - ", " * ", " / ", " % ", " ^ "]).map(|c| c + 1)
    } else if msg.contains("compare") {
        op(&[" < ", " > ", " <= ", " >= "]).map(|c| c + 1)
    } else {
        None
    };
    if msg.contains("near <eof>") || msg.contains("near '<eof>'") {
        return text.chars().count() as u32 + 1;
    }
    let mut cands: Vec<String> = vec![];
    if let Some(q) = quoted(msg) {
        cands.push(q.to_string());
    }
    if let Some((head, _)) = msg.split_once(':') {
        let f = head.split_whitespace().next().unwrap_or("");
        if !f.is_empty()
            && f.chars()
                .all(|c| c.is_alphanumeric() || c == '_' || c == '.')
        {
            cands.push(format!("{f}("));
            cands.push(f.to_string());
        }
    }
    cands
        .iter()
        .find_map(|c| at(c))
        .or(by_op)
        .unwrap_or_else(|| text.chars().take_while(|c| c.is_whitespace()).count() as u32 + 1)
}

fn distance(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            cur.push(
                (prev[j] + usize::from(ca != *cb))
                    .min(prev[j + 1] + 1)
                    .min(cur[j] + 1),
            );
        }
        prev = cur;
    }
    prev[b.len()]
}

fn nearest(name: &str) -> Option<&'static str> {
    STD_NAMES
        .iter()
        .map(|n| (distance(name, n), *n))
        .filter(|(d, n)| *d <= 2.max(n.len() / 3))
        .min()
        .map(|x| x.1)
}

/// What the variable in "(local 'x')", "(global 'x')", "(field 'x')" is, in plain words.
fn subject(msg: &str) -> String {
    for (k, w) in [("local", "variable"), ("global", "name"), ("upvalue", "variable"), ("field", "field"), ("method", "method")] {
        if let Some(i) = msg.find(&format!("({k} '")) {
            let rest = &msg[i + k.len() + 3..];
            if let Some(e) = rest.find('\'') {
                return format!("the {w} `{}`", &rest[..e]);
            }
        }
    }
    "a value in this line".into()
}

/// The standard interpreter messages that name no cause, said as a cause.
fn lua_plain(msg: &str) -> Option<String> {
    let who = subject(msg);
    let nil = msg.contains("a nil value");
    let kind_of = |s: &str| {
        let a = msg.find(s)? + s.len();
        msg[a..].split_whitespace().next().map(str::to_string)
    };
    Some(if msg.contains("attempt to perform arithmetic on") || msg.contains("attempt to concatenate") {
        let op = if msg.contains("concatenate") { "joined with .." } else { "used in a calculation" };
        if nil {
            format!("{who} is nil, it was never given a value: check its spelling and that it is assigned before it is {op}")
        } else {
            let t = kind_of(" a ").unwrap_or_default();
            format!("{who} is a {t} and cannot be {op}: use a number (or tostring() for text)")
        }
    } else if msg.contains("attempt to index") {
        let t = kind_of("index a ").unwrap_or_else(|| "nil".into());
        format!("{who} is a {t}, so it has no fields: check that it was assigned a table or a form before use")
    } else if msg.contains("attempt to compare") {
        "a number was compared with text or nil with < or >: both sides must be numbers".into()
    } else if msg.contains("attempt to call") {
        let t = kind_of("call a ").unwrap_or_default();
        format!("{who} is a {t}, not a function: a name was reused, or a function name is misspelled")
    } else if msg.contains("'for' initial value") || msg.contains("'for' limit") || msg.contains("'for' step") {
        "the numbers of a for loop must be numbers, not text or nil: check the variables in `for i = a, b`".into()
    } else if msg.contains("stack overflow") {
        "a function calls itself without end: add a case that stops the recursion".into()
    } else {
        return None;
    })
}

fn hint_for(kind: ErrorKind, msg: &str) -> String {
    if kind == ErrorKind::Syntax {
        return "every if/for/while/function needs its `end`; `then` after if, `do` after \
                for/while; strings in quotes; comments start with --"
            .into();
    }
    if kind == ErrorKind::Assert {
        return "an assert of the script failed: fix the geometry or the params".into();
    }
    if msg.contains("attempt to call a nil value") {
        let name = quoted(msg).unwrap_or("");
        return match nearest(name) {
            Some(n) => format!("`{name}` is not a function; did you mean `{n}`?"),
            None => format!(
                "`{name}` is not a function; available: {}",
                STD_NAMES.join(", ")
            ),
        };
    }
    if let Some(h) = lua_plain(msg) {
        return h;
    }
    if msg.contains("unit") {
        return "lengths are numbers in metres or text with a unit: len(\"1200 mm\")".into();
    }
    if msg.starts_with("member:") && msg.contains("shorter than 5 mm") {
        return "a member runs between two nodes: check from and to; a shim or washer is part(name, form, material)".into();
    }
    if msg.contains("shorter than 5 mm") {
        return "a thin part (gasket, circlip) says what it is made of: part(name, form, material)".into();
    }
    if msg.starts_with("constrain") {
        return "move the part ends onto the node, or fix the value of the constraint".into();
    }
    if msg.contains("bad argument") && msg.contains("expected") {
        // the message already lists the accepted forms: do not say it twice
        return match bad_arg(msg) {
            Some((n, f)) => format!("argument {n} of `{f}` has the wrong kind of value: use one of the forms listed"),
            None => "an argument has the wrong kind of value: use one of the forms listed".into(),
        };
    }
    if msg.contains("bad argument") || msg.contains("error converting") {
        return "check the arguments: points are vec3(x, y, z), lengths numbers in metres, \
                profiles from profile.*, forms from extrude/sweep/revolve/loft"
            .into();
    }
    String::new()
}

pub(crate) fn map_error(e: &mlua::Error, src: &str, last_line: u32) -> ScriptError {
    let (raw, tb) = flatten(e);
    let line = line_in(&raw)
        .or_else(|| line_in(&tb))
        .unwrap_or(last_line)
        .max(1);
    let mut message = clean(&raw);
    if message.contains("to ''") {
        if let Some(f) = function_in(&tb).or_else(|| function_in(&raw)) {
            message = message.replacen("to ''", &format!("to '{f}'"), 1);
        }
    }
    let kind = if matches!(e, mlua::Error::SyntaxError { .. }) {
        ErrorKind::Syntax
    } else if message.starts_with("assert:") {
        ErrorKind::Assert
    } else if message.starts_with("param") {
        ErrorKind::Param
    } else {
        ErrorKind::Runtime
    };
    let col = column(src, line, &message);
    let hint = hint_for(kind, &message);
    ScriptError {
        kind,
        line,
        col,
        message,
        hint,
        log: vec![],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_name_and_columns() {
        assert_eq!(nearest("extrud"), Some("extrude"));
        assert_eq!(nearest("zzzzzzzz"), None);
        let src = "local a = 1\n  local f = extrude(p, a)\n";
        assert_eq!(column(src, 2, "bad argument #1 to 'extrude': x"), 13);
        assert_eq!(line_in("script:12: oops"), Some(12));
        assert_eq!(clean("script:12: oops\nstack traceback:\n..."), "oops");
    }
}

/// Globals present before the standard library is installed.
pub(crate) fn global_names(lua: &mlua::Lua) -> std::collections::HashSet<String> {
    lua.globals()
        .pairs::<String, mlua::Value>()
        .filter_map(|p| p.ok().map(|(k, _)| k))
        .collect()
}

/// A callback that is called from Rust has no name for the interpreter, so a refused argument
/// reads "bad argument #1 to ''". Wrap each function the library adds and put its name in.
pub(crate) fn name_functions(lua: &mlua::Lua, known: &std::collections::HashSet<String>) -> mlua::Result<()> {
    use mlua::Value;
    let g = lua.globals();
    let all: Vec<(String, Value)> = g.pairs::<String, Value>().filter_map(Result::ok).collect();
    for (k, v) in all {
        if known.contains(&k) {
            continue;
        }
        match v {
            Value::Function(f) => g.raw_set(k.as_str(), named_fn(lua, f, k.clone())?)?,
            Value::Table(t) => {
                let items: Vec<(String, Value)> = t.pairs::<String, Value>().filter_map(Result::ok).collect();
                for (n, item) in items {
                    if let Value::Function(f) = item {
                        t.raw_set(n.as_str(), named_fn(lua, f, format!("{k}.{n}"))?)?;
                    }
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn named_fn(lua: &mlua::Lua, f: mlua::Function, name: String) -> mlua::Result<mlua::Function> {
    lua.create_function(move |_, args: mlua::MultiValue| {
        crate::args::check(&name, &args)?;
        f.call::<mlua::MultiValue>(args).map_err(|e| with_name(e, &name))
    })
}

fn with_name(e: mlua::Error, name: &str) -> mlua::Error {
    use mlua::Error as E;
    match e {
        E::CallbackError { traceback, cause } => E::CallbackError {
            traceback,
            cause: std::sync::Arc::new(with_name((*cause).clone(), name)),
        },
        E::BadArgument { to, pos, name: arg, cause } if to.as_deref().unwrap_or("").is_empty() => {
            E::BadArgument { to: Some(name.to_string()), pos, name: arg, cause }
        }
        other => other,
    }
}
