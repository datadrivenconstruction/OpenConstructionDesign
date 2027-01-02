// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What a project parameter carries beside its definition: a formula, a default value, a tooltip.
//!
//! A formula names other project parameters (`Width * Height`, `[Door width] + 50mm`) and is
//! evaluated when a value is read, so it is never out of date and undo needs nothing of its own.
//! The language is the one of components ([`ddc_geom::component::expr`]): dimensions are checked,
//! angles are in radians inside a formula and in degrees in a parameter. A default is the value
//! of every bound row without a value of its own; it is not stored on the rows.

use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::fmt;
use std::sync::Arc;

use ddc_geom::component::expr::{self, q, Code, Cx, Dim, Expr, ExprError, Fail, Q};
use ddc_geom::component::{name, table};
use rusqlite::{params, types::{Value, ValueRef}, Connection, OptionalExtension};

use super::{bad, coerce, exists, from_sql, load_defs, raw_value, type_of, PVal, ParamDef, ParamSpec, ParamType, CATEGORIES, TYPE_OF};
use crate::ops::Inv;
use crate::{Error, Model};

/// `min_reader` of a file that holds a formula, a default or a type an older build cannot read.
pub(crate) const EXT_READER: i64 = 70;

/// Set of the parameters without a group.
pub const DEFAULT_SET: &str = "DDC_Parameters";

/// The chosen set, else the group, else [`DEFAULT_SET`]; a group too long for a set name counts
/// as none.
pub fn set_name(chosen: Option<&str>, group: &str) -> String {
    match (chosen.map(str::trim).filter(|s| !s.is_empty()), group.trim()) {
        (Some(s), _) => s.to_string(),
        (None, g) if g.is_empty() || g.chars().count() > SET_MAX => DEFAULT_SET.to_string(),
        (None, g) => g.to_string(),
    }
}

/// The part of a parameter beside [`ParamSpec`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParamExt {
    /// Reads other parameters; the parameter then holds no values of its own.
    pub formula: Option<String>,
    /// Value of every bound row that has none of its own.
    pub default: Option<PVal>,
    pub tooltip: String,
    /// IFC property set of the group (of the parameter alone without a group); "": named by the
    /// group. Written for the whole group; None on a write leaves it.
    pub pset: Option<String>,
}

/// Why a formula is refused, or gives an element no value.
#[derive(Clone, Debug, PartialEq)]
pub enum FormulaFault {
    Syntax(ExprError),
    /// Text, a material and a reference are not computed.
    NoFormulaType(ParamType),
    /// Size tables belong to families.
    NoTables(String),
    Unknown(String),
    /// Two parameters a formula cannot tell apart (`Door width`, `Door_width`).
    Ambiguous(String, String),
    /// The named parameter holds text.
    NotNumber(String),
    /// A type parameter reads an instance parameter.
    TypeReadsInstance(String),
    /// The names in order; the first one closes the circle.
    Cycle(Vec<String>),
    /// The result has another unit than the parameter.
    Unit { want: Dim, got: Dim },
    Expr(Fail),
    /// The named parameter has no value on this element.
    NoValue(String),
    /// The formula of parameter `by` would break.
    InUse { by: String, why: Box<FormulaFault> },
}

impl fmt::Display for FormulaFault {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        use FormulaFault as F;
        match self {
            F::Syntax(e) => write!(f, "{e}"),
            F::NoFormulaType(t) => write!(f, "a {} parameter has no formula", t.key()),
            F::NoTables(t) => write!(f, "'{t}' reads a size table: only families have them"),
            F::Unknown(n) => write!(f, "there is no parameter '{n}'"),
            F::Ambiguous(a, b) => write!(f, "'{a}' and '{b}' read the same in a formula: rename one of them"),
            F::NotNumber(n) => write!(f, "parameter '{n}' holds text, not a number"),
            F::TypeReadsInstance(n) => {
                write!(f, "'{n}' is a parameter of each element: a type parameter cannot read it")
            }
            F::Cycle(n) => write!(f, "the formula goes in a circle: {}", n.join(" > ")),
            F::Unit { want, got } => write!(f, "the result is a {got}, the parameter needs a {want}"),
            F::Expr(e) => write!(f, "{e}"),
            F::NoValue(n) => write!(f, "parameter '{n}' has no value here"),
            F::InUse { by, why } => write!(f, "the formula of parameter '{by}' would break: {why}"),
        }
    }
}

impl From<FormulaFault> for Error {
    fn from(f: FormulaFault) -> Error {
        bad(f.to_string())
    }
}

/// Dimension a formula of this type gives and a name of it has; None: not a quantity.
fn dim(t: ParamType) -> Option<Dim> {
    Some(match t {
        ParamType::Int | ParamType::Number | ParamType::YesNo => expr::NUMBER,
        ParamType::Length => expr::LENGTH,
        ParamType::Area => expr::AREA,
        ParamType::Volume => expr::VOLUME,
        ParamType::Angle => expr::ANGLE,
        ParamType::Text | ParamType::Material | ParamType::Reference => return None,
    })
}

/// The name as formulas compare it.
fn key(n: &str) -> String {
    name::ident(n).unwrap_or_else(|_| n.trim().to_string())
}

/// Pieces of a formula: text kept as it is, and names.
enum Piece {
    Text(String),
    Name(String),
}

fn pieces(src: &str) -> Vec<Piece> {
    let s: Vec<char> = src.chars().collect();
    let mut out = vec![];
    let mut text = String::new();
    let mut i = 0;
    let word = |mut j: usize| {
        while j < s.len() && name::continues(s[j]) {
            j += 1;
        }
        j
    };
    while i < s.len() {
        let c = s[i];
        let close = if c == '[' { s[i..].iter().position(|c| *c == ']') } else { None };
        if let Some(n) = close {
            out.push(Piece::Text(std::mem::take(&mut text)));
            out.push(Piece::Name(s[i + 1..i + n].iter().collect()));
            i += n + 1;
        } else if name::starts(c) {
            let j = word(i);
            let w: String = s[i..j].iter().collect();
            let call = s[j..].iter().find(|c| !c.is_whitespace()) == Some(&'(');
            if call || name::is_reserved(&w) {
                text += &w;
            } else {
                out.push(Piece::Text(std::mem::take(&mut text)));
                out.push(Piece::Name(w));
            }
            i = j;
        } else {
            // a number takes its unit along: `50mm` names nothing
            let j = if c.is_ascii_digit() || c == '.' { word(i + 1) } else { i + 1 };
            text.extend(&s[i..j]);
            i = j;
        }
    }
    out.push(Piece::Text(text));
    out
}

fn parse(src: &str) -> Result<Expr, ExprError> {
    let mut plain = String::new();
    for p in pieces(src) {
        match p {
            Piece::Text(t) => plain += &t,
            Piece::Name(n) => plain += &key(&n),
        }
    }
    expr::parse(&plain)
}

/// `src` with the parameter `old` called `new`; None: it does not name `old`. `exact`: another
/// parameter reads like `old`, only the name as written counts.
fn renamed(src: &str, old: &str, new: &str, exact: bool) -> Option<String> {
    let (was, new) = (key(old), new.trim());
    let write = if name::is_ident(new) && !name::is_reserved(new) {
        new.to_string()
    } else if new.contains(['[', ']']) {
        key(new)
    } else {
        format!("[{new}]")
    };
    let mut hit = false;
    let mut out = String::new();
    for p in pieces(src) {
        match p {
            Piece::Text(t) => out += &t,
            Piece::Name(n) if key(&n) == was && (!exact || n.trim() == old.trim()) => {
                hit = true;
                out += &write;
            }
            Piece::Name(n) if name::is_ident(&n) => out += &n,
            Piece::Name(n) => out += &format!("[{n}]"),
        }
    }
    hit.then_some(out)
}

/// The function name of a size table read anywhere in `e`.
fn table_call(e: &Expr) -> Option<String> {
    match e {
        Expr::Num(_) | Expr::Var(_) => None,
        Expr::Neg(x) | Expr::Not(x) => table_call(x),
        Expr::Bin(_, a, b) => table_call(a).or_else(|| table_call(b)),
        Expr::Call(f, _) if table::Mode::of(f).is_some() => Some(f.clone()),
        Expr::Call(_, a) => a.iter().find_map(table_call),
        Expr::Lookup(l) => Some(l.head().0.to_string()),
    }
}

struct Entry {
    def: ParamDef,
    formula: Option<(String, Result<Expr, ExprError>)>,
    default: Option<PVal>,
    /// Category -> value that goes before the default.
    cats: Vec<(String, PVal)>,
}

impl Entry {
    /// Value of a row without its own: the one of its category, else the default.
    fn fallback(&self, at: &At) -> Option<PVal> {
        let of = |c: &str| self.cats.iter().find(|x| x.0 == c).map(|x| x.1.clone());
        let v = match at.cat {
            Some(c) => of(c),
            // a type table may serve several categories: only what they agree on
            None => {
                let s = &self.def.spec;
                let mut vs = TYPE_OF
                    .iter()
                    .filter(|t| t.1 == at.kind && s.categories.iter().any(|c| c == t.0))
                    .map(|t| of(t.0));
                let first = vs.next().flatten();
                first.filter(|f| vs.all(|v| v.as_ref() == Some(f)))
            }
        };
        v.or_else(|| self.default.clone())
    }
}

/// Every parameter with its formula, by name.
pub(crate) struct Book {
    all: Vec<Entry>,
    by: HashMap<String, Vec<usize>>,
}

/// The row a value is asked for.
struct At<'a> {
    kind: &'a str,
    id: i64,
    /// None: `kind` is a type table itself.
    ty: Option<Option<(&'static str, i64)>>,
    cat: Option<&'static str>,
}

type Got = Result<Option<PVal>, FormulaFault>;

/// Stored values by parameter, table and row.
type Stored = HashMap<i64, HashMap<String, HashMap<i64, Value>>>;

/// Where a formula takes the stored values from.
struct Own<'a> {
    db: &'a Connection,
    /// Values read beforehand; a parameter not in it is asked row by row.
    read: Stored,
}

impl<'a> Own<'a> {
    fn live(db: &'a Connection) -> Self {
        Own { db, read: HashMap::new() }
    }

    fn get(&self, t: ParamType, param: i64, kind: &str, id: i64) -> Result<Option<PVal>, Error> {
        match self.read.get(&param) {
            Some(m) => Ok(m.get(kind).and_then(|r| r.get(&id)).and_then(|v| from_sql(t, v.clone()))),
            None => raw_value(self.db, t, param, kind, id),
        }
    }
}

/// The formulas for a loop that changes no definition, read when the first row asks.
#[derive(Default)]
pub(crate) struct Pass(OnceCell<Arc<Book>>);

impl Pass {
    pub(crate) fn book(&self, db: &Connection) -> Result<Arc<Book>, Error> {
        if let Some(b) = self.0.get() {
            return Ok(b.clone());
        }
        let b = Book::shared(db)?;
        Ok(self.0.get_or_init(|| b).clone())
    }
}

/// Everything [`Book::load`] reads.
const SOURCE: [&str; 2] = [
    "SELECT id, name, ptype, per_type, unit, grp, guid, formula, dflt FROM pparam ORDER BY grp, name",
    "SELECT param, category, dflt FROM pparam_cat ORDER BY rowid",
];

type Rows = Vec<Vec<Value>>;

/// A book and the rows it was made of.
struct Kept {
    rows: [Rows; 2],
    book: Arc<Book>,
}

impl Kept {
    fn holds(&self, db: &Connection) -> Result<bool, Error> {
        for (sql, was) in SOURCE.iter().zip(&self.rows) {
            let mut st = db.prepare_cached(sql)?;
            let mut rows = st.query([])?;
            let mut was = was.iter();
            while let Some(r) = rows.next()? {
                let Some(w) = was.next() else { return Ok(false) };
                for (c, v) in w.iter().enumerate() {
                    if r.get_ref(c)? != ValueRef::from(v) {
                        return Ok(false);
                    }
                }
            }
            if was.next().is_some() {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

fn source_rows(db: &Connection, sql: &str) -> Result<Rows, Error> {
    let mut st = db.prepare_cached(sql)?;
    let n = st.column_count();
    let rows = st.query_map([], |r| (0..n).map(|c| r.get(c)).collect::<Result<Vec<Value>, _>>())?;
    Ok(rows.collect::<Result<_, _>>()?)
}

thread_local! {
    static LAST: RefCell<Option<Kept>> = const { RefCell::new(None) };
}

/// The formulas of a model until its next write, or the commit of another connection.
#[derive(Default)]
pub(crate) struct Formulas(RefCell<Option<(u64, i64, Arc<Book>)>>);

impl Model {
    pub(super) fn book(&self) -> Result<Arc<Book>, Error> {
        // a rollback does not turn `total_changes` back, so nothing is kept inside a transaction
        if !self.db.is_autocommit() {
            return Book::shared(&self.db);
        }
        let others: i64 = self.db.prepare_cached(crate::read_cache::OTHERS)?.query_row([], |r| r.get(0))?;
        let now = self.db.total_changes();
        if let Some((w, o, b)) = &*self.formulas.0.borrow() {
            if (*w, *o) == (now, others) {
                return Ok(b.clone());
            }
        }
        let b = Book::shared(&self.db)?;
        *self.formulas.0.borrow_mut() = Some((now, others, b.clone()));
        Ok(b)
    }
}

impl Book {
    /// [`Book::load`], or the last book of this thread while the rows it was made of are the same.
    pub(crate) fn shared(db: &Connection) -> Result<Arc<Book>, Error> {
        let last = LAST.with(|l| l.borrow().as_ref().map(|k| Ok::<_, Error>(k.holds(db)?.then(|| k.book.clone()))).transpose())?;
        if let Some(b) = last.flatten() {
            return Ok(b);
        }
        let rows = [source_rows(db, SOURCE[0])?, source_rows(db, SOURCE[1])?];
        let kept = Kept { rows, book: Arc::new(Self::load(db)?) };
        let book = kept.book.clone();
        // another connection may have written between the two reads
        if kept.holds(db)? {
            LAST.with(|l| *l.borrow_mut() = Some(kept));
        }
        Ok(book)
    }

    /// Stored values of parameter `i` and of all its formula reads, one query for each; `only`:
    /// the rows wanted, as (table, JSON array of ids).
    fn stored(&self, db: &Connection, i: usize, only: Option<&[(&str, String)]>) -> Result<Stored, Error> {
        let (mut out, mut todo) = (Stored::new(), vec![i]);
        while let Some(j) = todo.pop() {
            let e = &self.all[j];
            if out.contains_key(&e.def.id) {
                continue;
            }
            let mut of: HashMap<String, HashMap<i64, Value>> = HashMap::new();
            let mut take = |rows: &mut rusqlite::Rows| -> Result<(), Error> {
                while let Some(r) = rows.next()? {
                    of.entry(r.get(0)?).or_default().insert(r.get(1)?, r.get(2)?);
                }
                Ok(())
            };
            match only {
                None => take(&mut db.prepare_cached("SELECT kind, ref, value FROM pparam_val WHERE param=?1")?.query([e.def.id])?)?,
                Some(only) => {
                    let mut st = db.prepare_cached(
                        "SELECT kind, ref, value FROM pparam_val WHERE param=?1 AND kind=?2 AND ref IN (SELECT value FROM json_each(?3))",
                    )?;
                    for (kind, ids) in only {
                        take(&mut st.query(params![e.def.id, kind, ids])?)?;
                    }
                }
            }
            out.insert(e.def.id, of);
            if let Some((_, Ok(x))) = &e.formula {
                todo.extend(Self::names(x).iter().filter_map(|n| self.find(n).ok()));
            }
        }
        Ok(out)
    }

    fn load(db: &Connection) -> Result<Book, Error> {
        let mut ext: HashMap<i64, (Option<String>, Value)> = HashMap::new();
        {
            let mut st = db.prepare_cached(
                "SELECT id, formula, dflt FROM pparam WHERE formula IS NOT NULL OR dflt IS NOT NULL",
            )?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, (r.get(1)?, r.get(2)?))))?;
            for r in rows {
                let (id, x) = r?;
                ext.insert(id, x);
            }
        }
        let mut cats: HashMap<i64, Vec<(String, PVal)>> = HashMap::new();
        {
            let mut st = db.prepare_cached("SELECT param, category, dflt FROM pparam_cat WHERE dflt IS NOT NULL")?;
            let rows = st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?)))?;
            for r in rows {
                let (p, c, v) = r?;
                cats.entry(p).or_default().push((c, PVal::Text(v)));
            }
        }
        let mut book = Book { all: vec![], by: HashMap::new() };
        for def in load_defs(db)? {
            let (formula, dflt) = ext.remove(&def.id).unwrap_or((None, Value::Null));
            let i = book.push(def, formula, dflt);
            book.all[i].cats = cats.remove(&book.all[i].def.id).unwrap_or_default();
        }
        Ok(book)
    }

    fn push(&mut self, def: ParamDef, formula: Option<String>, dflt: Value) -> usize {
        let i = self.all.len();
        self.by.entry(key(&def.spec.name)).or_default().push(i);
        let default = from_sql(def.spec.ptype, dflt);
        let formula = formula.map(|f| {
            let e = parse(&f);
            (f, e)
        });
        self.all.push(Entry { def, formula, default, cats: vec![] });
        i
    }

    fn at(&self, id: i64) -> Option<usize> {
        self.all.iter().position(|e| e.def.id == id)
    }

    /// The parameter a name of a formula stands for.
    fn find(&self, n: &str) -> Result<usize, FormulaFault> {
        match self.by.get(n).map_or(&[][..], Vec::as_slice) {
            [] => Err(FormulaFault::Unknown(n.to_string())),
            [j] => Ok(*j),
            [a, b, ..] => {
                let name = |i: &usize| self.all[*i].def.spec.name.clone();
                Err(FormulaFault::Ambiguous(name(a), name(b)))
            }
        }
    }

    /// The names a formula reads, once each.
    fn names(e: &Expr) -> Vec<String> {
        let mut v = vec![];
        e.vars(&mut v);
        v.sort();
        v.dedup();
        v
    }

    /// Everything that can be told of a formula without an element.
    fn check(&self, i: usize) -> Result<(), FormulaFault> {
        let me = &self.all[i];
        let Some((_, parsed)) = &me.formula else {
            return Ok(());
        };
        let t = me.def.spec.ptype;
        let want = dim(t).ok_or(FormulaFault::NoFormulaType(t))?;
        let e = parsed.as_ref().map_err(|e| FormulaFault::Syntax(e.clone()))?;
        if let Some(f) = table_call(e) {
            return Err(FormulaFault::NoTables(f));
        }
        let names = Self::names(e);
        let mut dims = HashMap::new();
        for n in &names {
            let j = self.find(n)?;
            let s = &self.all[j].def.spec;
            let d = dim(s.ptype).ok_or_else(|| FormulaFault::NotNumber(s.name.clone()))?;
            if me.def.spec.per_type && !s.per_type {
                return Err(FormulaFault::TypeReadsInstance(s.name.clone()));
            }
            dims.insert(n.clone(), d);
        }
        if let Some(c) = self.circle(i) {
            return Err(FormulaFault::Cycle(c));
        }
        let env = |n: &str| Ok(q(1.234_567, dims[n]));
        let got = e
            .eval_with(&Cx { env: &env, lenient: false, dry: true })
            .map_err(FormulaFault::Expr)?;
        // a bare 0 has every unit; a difference that happens to be 0 has its own
        if got.d == want || (names.is_empty() && expr::zero_fits(got, want)) {
            Ok(())
        } else {
            Err(FormulaFault::Unit { want, got: got.d })
        }
    }

    /// The names from parameter `i` back to itself, if its formula leads there.
    fn circle(&self, i: usize) -> Option<Vec<String>> {
        fn go(b: &Book, at: usize, goal: usize, seen: &mut [bool], path: &mut Vec<usize>) -> bool {
            path.push(at);
            if let Some((_, Ok(e))) = &b.all[at].formula {
                for n in Book::names(e) {
                    let Ok(j) = b.find(&n) else { continue };
                    if j == goal {
                        return true;
                    }
                    if !std::mem::replace(&mut seen[j], true) && go(b, j, goal, seen, path) {
                        return true;
                    }
                }
            }
            path.pop();
            false
        }
        let mut path = vec![];
        let mut seen = vec![false; self.all.len()];
        if !go(self, i, i, &mut seen, &mut path) {
            return None;
        }
        path.push(i);
        Some(path.into_iter().map(|j| self.all[j].def.spec.name.clone()).collect())
    }

    /// Value of parameter `i` on a row: its formula, its own value, or the default.
    fn value(&self, own: &Own, i: usize, at: &At, done: &mut HashMap<usize, Got>) -> Result<Got, Error> {
        if let Some(g) = done.get(&i) {
            return Ok(g.clone());
        }
        // a circle a merge brought in ends here instead of never
        done.insert(i, Err(FormulaFault::Cycle(vec![self.all[i].def.spec.name.clone()])));
        let got = self.fresh(own, i, at, done)?;
        done.insert(i, got.clone());
        Ok(got)
    }

    fn fresh(&self, own: &Own, i: usize, at: &At, done: &mut HashMap<usize, Got>) -> Result<Got, Error> {
        let me = &self.all[i];
        let s = &me.def.spec;
        let slot = match (s.per_type, at.ty) {
            (true, Some(t)) => t,
            (false, None) => return Ok(Ok(None)),
            _ => None,
        };
        if s.per_type && at.ty.is_some() && slot.is_none() {
            return Ok(Ok(None));
        }
        let (kind, id) = slot.unwrap_or((at.kind, at.id));
        let bound = match at.cat {
            Some(c) => s.categories.iter().any(|x| x == c),
            None => TYPE_OF.iter().any(|t| t.1 == at.kind && s.categories.iter().any(|x| x == t.0)),
        };
        let Some((_, parsed)) = &me.formula else {
            let v = own.get(s.ptype, me.def.id, kind, id)?;
            return Ok(Ok(v.or_else(|| me.fallback(at).filter(|_| bound))));
        };
        if !bound {
            return Ok(Ok(None));
        }
        let e = match parsed {
            Ok(e) => e,
            Err(e) => return Ok(Err(FormulaFault::Syntax(e.clone()))),
        };
        let mut vals: HashMap<String, Result<Q, FormulaFault>> = HashMap::new();
        for n in Self::names(e) {
            let v = match self.find(&n) {
                Err(f) => Err(f),
                Ok(j) => {
                    let o = &self.all[j].def.spec;
                    match self.value(own, j, at, done)? {
                        Err(f) => Err(f),
                        Ok(None) => Err(FormulaFault::NoValue(o.name.clone())),
                        Ok(Some(v)) => match (v.as_f64(), dim(o.ptype)) {
                            (Some(x), Some(d)) if d == expr::ANGLE => Ok(q(x.to_radians(), d)),
                            (Some(x), Some(d)) => Ok(q(x, d)),
                            _ => Err(FormulaFault::NotNumber(o.name.clone())),
                        },
                    }
                }
            };
            vals.insert(n, v);
        }
        Ok(compute(e, s.ptype, &vals))
    }
}

fn compute(e: &Expr, t: ParamType, vals: &HashMap<String, Result<Q, FormulaFault>>) -> Got {
    let want = dim(t).ok_or(FormulaFault::NoFormulaType(t))?;
    let hit = RefCell::new(None);
    let env = |n: &str| match vals.get(n) {
        Some(Ok(v)) => Ok(*v),
        Some(Err(f)) => {
            *hit.borrow_mut() = Some(f.clone());
            Err(Fail::env(f.to_string()))
        }
        None => Err(Fail::new(Code::UnknownName(n.into()), format!("unknown name '{n}'"))),
    };
    let r = match e.eval_with(&Cx { env: &env, lenient: false, dry: false }) {
        Ok(r) => r,
        Err(f) => return Err(hit.take().unwrap_or(FormulaFault::Expr(f))),
    };
    if r.d != want && !expr::zero_fits(r, want) {
        return Err(FormulaFault::Unit { want, got: r.d });
    }
    if !r.v.is_finite() || (t == ParamType::Int && r.v.abs() > 9.0e15) {
        return Err(FormulaFault::Expr(Fail::new(Code::NotFinite, "the result is not a number")));
    }
    Ok(Some(match t {
        ParamType::Int => PVal::Int(r.v.round() as i64),
        ParamType::YesNo => PVal::Bool(r.v != 0.0),
        ParamType::Angle => PVal::Num(r.v.to_degrees()),
        _ => PVal::Num(r.v),
    }))
}

/// Columns of [`ParamExt`] and the claim of files that use them: nullable, added by presence.
pub(crate) fn migrate(db: &Connection) -> Result<(), Error> {
    for (c, ty) in [("formula", "TEXT"), ("dflt", ""), ("tip", "TEXT"), ("pset", "TEXT")] {
        let n: i64 = db.query_row(
            "SELECT count(*) FROM pragma_table_info('pparam') WHERE name=?1",
            [c],
            |r| r.get(0),
        )?;
        if n == 0 {
            db.execute_batch(&format!("ALTER TABLE pparam ADD COLUMN {c} {ty}"))?;
        }
    }
    if !crate::schema::has_col(db, "pparam_cat", "dflt")? {
        db.execute_batch("ALTER TABLE pparam_cat ADD COLUMN dflt TEXT")?;
    }
    let when = format!("WHEN {}", used("NEW."));
    db.execute_batch(&format!(
        "CREATE TRIGGER IF NOT EXISTS pparam_ext_new AFTER INSERT ON pparam {when} BEGIN {CLAIM}; END;
         CREATE TRIGGER IF NOT EXISTS pparam_ext_set AFTER UPDATE ON pparam {when} BEGIN {CLAIM}; END;
         CREATE TRIGGER IF NOT EXISTS pparam_cat_ext_new AFTER INSERT ON pparam_cat WHEN NEW.dflt IS NOT NULL BEGIN {CLAIM}; END;
         CREATE TRIGGER IF NOT EXISTS pparam_cat_ext_set AFTER UPDATE ON pparam_cat WHEN NEW.dflt IS NOT NULL BEGIN {CLAIM}; END;"
    ))?;
    Ok(())
}

const CLAIM: &str = "UPDATE meta SET value=70 WHERE key='min_reader' AND CAST(value AS INTEGER)<70";

fn used(row: &str) -> String {
    format!("({row}formula IS NOT NULL OR {row}dflt IS NOT NULL OR {row}ptype IN ('angle','material','reference'))")
}

/// Puts [`EXT_READER`] back after a migration has written the plain claim.
pub(crate) fn claim(db: &Connection) -> Result<(), Error> {
    debug_assert!(CLAIM.contains(&EXT_READER.to_string()));
    db.execute(&format!("{CLAIM} AND (EXISTS(SELECT 1 FROM pparam WHERE {}) OR EXISTS(SELECT 1 FROM pparam_cat WHERE dflt IS NOT NULL))", used("")), [])?;
    Ok(())
}

/// Category values of `id`, for an edit that writes the categories anew.
pub(super) fn cat_values(db: &Connection, id: i64) -> Result<Vec<(String, String)>, Error> {
    let mut st = db.prepare_cached("SELECT category, dflt FROM pparam_cat WHERE param=?1 AND dflt IS NOT NULL")?;
    let rows = st.query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

/// True: values of `id` do not all stand in `pparam_val`.
pub(super) fn has(db: &Connection, id: i64) -> Result<bool, Error> {
    Ok(db
        .prepare_cached(
            "SELECT 1 FROM pparam WHERE id=?1 AND (formula IS NOT NULL OR dflt IS NOT NULL \
             OR EXISTS(SELECT 1 FROM pparam_cat WHERE param=?1 AND dflt IS NOT NULL))",
        )?
        .exists([id])?)
}

pub(crate) fn has_formula(db: &Connection, id: i64) -> Result<bool, Error> {
    Ok(db
        .prepare_cached("SELECT 1 FROM pparam WHERE id=?1 AND formula IS NOT NULL")?
        .exists([id])?)
}

fn row_at<'a>(db: &Connection, kind: &'a str, id: i64) -> Result<At<'a>, Error> {
    if TYPE_OF.iter().any(|t| t.1 == kind) {
        return Ok(At { kind, id, ty: None, cat: None });
    }
    Ok(At { kind, id, ty: Some(type_of(db, kind, id)?), cat: super::category_of(db, kind, id)? })
}

/// [`row_at`] of the rows `ids` (a JSON array) of a table, or of all, in one query.
fn rows_at<'a>(db: &Connection, kind: &'a str, ids: Option<&str>) -> Result<Vec<At<'a>>, Error> {
    let on_type = TYPE_OF.iter().any(|t| t.1 == kind);
    let ty = TYPE_OF.iter().find(|t| t.0 == kind).filter(|_| !on_type);
    let opening = kind == "opening";
    let cat = CATEGORIES.iter().find(|c| c.1 == kind).map(|c| c.0).filter(|_| !on_type);
    let col = if opening { "kind" } else { ty.map_or("NULL", |t| t.2) };
    let only = ids.map_or("", |_| " WHERE id IN (SELECT value FROM json_each(?1))");
    let mut st = db.prepare_cached(&format!("SELECT id, {col} FROM {kind}{only}"))?;
    let mut rows = st.query(rusqlite::params_from_iter(ids))?;
    let mut out = vec![];
    while let Some(r) = rows.next()? {
        let of = match ty {
            Some(t) => Some((t.1, r.get(1)?)),
            None => None,
        };
        let cat = match opening {
            true => match r.get::<_, String>(1)?.as_str() {
                "door" => Some("door"),
                "window" => Some("window"),
                _ => None,
            },
            false => cat,
        };
        out.push(At { kind, id: r.get(0)?, ty: (!on_type).then_some(of), cat });
    }
    Ok(out)
}

/// Value of parameter `param` on an instance or type row, computed or by default.
pub(super) fn value(db: &Connection, param: i64, kind: &str, id: i64) -> Result<Got, Error> {
    value_in(&*Book::shared(db)?, db, param, kind, id)
}

pub(super) fn value_in(book: &Book, db: &Connection, param: i64, kind: &str, id: i64) -> Result<Got, Error> {
    let Some(i) = book.at(param) else {
        return Ok(Ok(None));
    };
    book.value(&Own::live(db), i, &row_at(db, kind, id)?, &mut HashMap::new())
}

/// [`super::value_of`] for the rows `ids` of an instance table; a row without a value is left out.
pub(crate) fn values_of(book: &Book, db: &Connection, param: i64, kind: &str, ids: &[i64]) -> Result<HashMap<i64, PVal>, Error> {
    let Some(i) = book.at(param) else {
        return Ok(HashMap::new());
    };
    let json = |ids: &[i64]| serde_json::json!(ids).to_string();
    let ats = rows_at(db, kind, Some(&json(ids)))?;
    let mut types: std::collections::BTreeMap<&str, Vec<i64>> = Default::default();
    for (t, id) in ats.iter().filter_map(|a| a.ty.flatten()) {
        types.entry(t).or_default().push(id);
    }
    let mut refs = vec![(kind, json(ids))];
    for (t, mut ids) in types {
        ids.sort_unstable();
        ids.dedup();
        refs.push((t, json(&ids)));
    }
    let own = Own { db, read: book.stored(db, i, Some(&refs))? };
    let mut out = HashMap::new();
    for at in &ats {
        if let Ok(Some(v)) = book.value(&own, i, at, &mut HashMap::new())? {
            out.insert(at.id, v);
        }
    }
    Ok(out)
}

/// (table, id) -> value of every bound row, type rows for a type parameter.
pub(super) fn values(db: &Connection, param: i64) -> Result<HashMap<(String, i64), PVal>, Error> {
    let book = Book::shared(db)?;
    let mut out = HashMap::new();
    let Some(i) = book.at(param) else {
        return Ok(out);
    };
    let own = Own { db, read: book.stored(db, i, None)? };
    let s = &book.all[i].def.spec;
    let mut tables: Vec<&str> = if s.per_type {
        TYPE_OF.iter().filter(|t| s.categories.iter().any(|c| c == t.0)).map(|t| t.1).collect()
    } else {
        CATEGORIES.iter().filter(|c| s.categories.iter().any(|x| x == c.0)).map(|c| c.1).collect()
    };
    tables.sort_unstable();
    tables.dedup();
    for t in tables {
        for at in rows_at(db, t, None)? {
            if let Ok(Some(v)) = book.value(&own, i, &at, &mut HashMap::new())? {
                out.insert((t.to_string(), at.id), v);
            }
        }
    }
    Ok(out)
}

/// What stands for `pparam_val` in a query over the values of `param`: the table itself, or the
/// computed and default values as rows with the same columns. The integer `ref` and the LIMIT let
/// a join index the rows; without either it reads all of them again for every element.
pub(crate) fn val_table(db: &Connection, param: i64) -> Result<String, Error> {
    if !has(db, param)? {
        return Ok("pparam_val".into());
    }
    let mut rows: Vec<_> = values(db, param)?.into_iter().collect();
    rows.sort_by(|a, b| a.0.cmp(&b.0));
    let rows: Vec<serde_json::Value> = rows
        .into_iter()
        .map(|((k, id), v)| match v {
            PVal::Text(s) => serde_json::json!([k, id, s]),
            PVal::Int(n) => serde_json::json!([k, id, n]),
            PVal::Num(x) => serde_json::json!([k, id, x]),
            PVal::Bool(b) => serde_json::json!([k, id, i64::from(b)]),
        })
        .collect();
    let json = serde_json::Value::Array(rows).to_string().replace('\'', "''");
    Ok(format!(
        "(SELECT {param} param, json_extract(j.value,'$[0]') kind, CAST(json_extract(j.value,'$[1]') AS INTEGER) ref, \
         json_extract(j.value,'$[2]') value FROM json_each('{json}') j LIMIT -1)"
    ))
}

/// The same value up to the digits a text file keeps.
pub(super) fn same(a: &PVal, b: &PVal) -> bool {
    match (a, b) {
        (PVal::Text(x), PVal::Text(y)) => x == y,
        (PVal::Text(_), _) | (_, PVal::Text(_)) => false,
        _ => match (a.as_f64(), b.as_f64()) {
            (Some(x), Some(y)) => (x - y).abs() <= 1e-6 * x.abs().max(1.0),
            _ => false,
        },
    }
}

/// `v` written on a row changes nothing (`Some(true)`) or is refused (`Some(false)`) because of
/// a formula or default; None: it is stored like any value. `own`: the row has a value.
pub(super) fn settled(
    db: &Connection,
    d: &ParamDef,
    (kind, id): (&str, i64),
    own: bool,
    v: Option<&PVal>,
    pass: &Pass,
) -> Result<Option<bool>, Error> {
    let formula = has_formula(db, d.id)?;
    if !formula && (own || !has(db, d.id)?) {
        return Ok(None);
    }
    let Some(v) = v else {
        return Ok(Some(true));
    };
    let v = from_sql(d.spec.ptype, coerce(d.spec.ptype, v)?);
    let now = value_in(&*pass.book(db)?, db, d.id, kind, id)?.unwrap_or(None);
    let equal = match (&now, &v) {
        (Some(a), Some(b)) => same(a, b),
        (a, b) => a == b,
    };
    Ok(match (equal, formula) {
        (true, _) => Some(true),
        (false, true) => Some(false),
        (false, false) => None,
    })
}

/// What a formula or default gives a row without a value of its own, as it would be stored.
pub(crate) fn derived(db: &Connection, param: i64, kind: &str, id: i64) -> Result<Option<Value>, Error> {
    if !has(db, param)? {
        return Ok(None);
    }
    let t = super::def_by_id(db, param)?.spec.ptype;
    value(db, param, kind, id)?.unwrap_or(None).map(|v| coerce(t, &v)).transpose()
}

/// [`settled`] for the import writers: `v` in a slot (parameter, table, id) without a stored value.
pub(crate) fn settled_sql(db: &Connection, slot: &(i64, String, i64), v: &Value) -> Result<Option<bool>, Error> {
    if !has(db, slot.0)? {
        return Ok(None);
    }
    let d = super::def_by_id(db, slot.0)?;
    let v = from_sql(d.spec.ptype, v.clone());
    settled(db, &d, (slot.1.as_str(), slot.2), false, v.as_ref(), &Pass::default())
}

/// Checks the formulas that name `names`, and the one of `me`.
fn check_after(db: &Connection, me: Option<i64>, names: &[&str]) -> Result<(), Error> {
    let book = Book::load(db)?;
    let names: Vec<String> = names.iter().map(|n| key(n)).collect();
    if let Some(i) = me.and_then(|id| book.at(id)) {
        book.check(i)?;
    }
    for (i, e) in book.all.iter().enumerate() {
        let Some((_, Ok(x))) = &e.formula else { continue };
        if Some(e.def.id) != me && Book::names(x).iter().any(|n| names.contains(n)) {
            book.check(i)
                .map_err(|why| FormulaFault::InUse { by: e.def.spec.name.clone(), why: Box::new(why) })?;
        }
    }
    Ok(())
}

/// After a definition is edited: formulas follow a new name and must still hold.
pub(super) fn after_edit(db: &Connection, id: i64, old: &ParamSpec, new: &ParamSpec) -> Result<Inv, Error> {
    let mut inv = Inv::default();
    if old.ptype != new.ptype {
        db.execute("UPDATE pparam SET dflt=NULL WHERE id=?1", [id])?;
    }
    if key(&old.name) != key(&new.name) {
        let twin = load_defs(db)?.iter().any(|d| d.id != id && key(&d.spec.name) == key(&old.name));
        let rows: Vec<(i64, String)> = db
            .prepare_cached("SELECT id, formula FROM pparam WHERE formula IS NOT NULL AND id<>?1")?
            .query_map([id], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        for (pid, f) in rows {
            if let Some(f) = renamed(&f, &old.name, &new.name, twin) {
                inv = Inv::default().restore(db, "pparam", "id", pid)?.then(inv);
                db.execute("UPDATE pparam SET formula=?2 WHERE id=?1", params![pid, f])?;
            }
        }
    }
    check_after(db, Some(id), &[&old.name, &new.name])?;
    Ok(inv)
}

pub(super) fn after_delete(db: &Connection, name: &str) -> Result<(), Error> {
    check_after(db, None, &[name])
}

fn read(db: &Connection, d: &ParamDef) -> Result<ParamExt, Error> {
    let (formula, dflt, tip, pset): (Option<String>, Value, Option<String>, Option<String>) = db
        .prepare_cached("SELECT formula, dflt, tip, pset FROM pparam WHERE id=?1")?
        .query_row([d.id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
    Ok(ParamExt { formula, default: from_sql(d.spec.ptype, dflt), tooltip: tip.unwrap_or_default(), pset })
}

/// Set the parameters of `group` go to, other than `id`; None: not chosen.
fn group_set(db: &Connection, group: &str, id: i64) -> Result<Option<String>, Error> {
    Ok(db
        .prepare_cached("SELECT pset FROM pparam WHERE trim(grp)=?1 AND trim(grp)<>'' AND id<>?2 AND pset IS NOT NULL LIMIT 1")?
        .query_row(params![group.trim(), id], |r| r.get(0))
        .optional()?)
}

/// A parameter that joins a group goes where the group goes.
pub(super) fn join_group(db: &Connection, id: i64, group: &str) -> Result<(), Error> {
    db.execute("UPDATE pparam SET pset=?2 WHERE id=?1", params![id, group_set(db, group, id)?])?;
    Ok(())
}

/// Longest name of a property set (IfcLabel).
const SET_MAX: usize = 255;

/// Why `set` cannot be chosen; the sets this program writes for itself do not come back as values.
fn check_set(set: &str) -> Result<(), Error> {
    if set.chars().count() > SET_MAX || set.contains(['\t', '\n', '\r']) {
        return Err(bad(format!("a property set name is one line of at most {SET_MAX} characters")));
    }
    let own = set.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("ddc_"));
    if own && set != DEFAULT_SET {
        return Err(bad(format!("the property set {set} is written by the program itself")));
    }
    Ok(())
}

/// Chooses the set of `d` and of every parameter of its group.
fn write_set(db: &Connection, d: &ParamDef, set: &str) -> Result<Inv, Error> {
    let set = Some(set.trim()).filter(|s| !s.is_empty());
    if let Some(s) = set {
        check_set(s)?;
    }
    let ids: Vec<i64> = db
        .prepare_cached("SELECT id FROM pparam WHERE (id=?1 OR (trim(grp)=?2 AND ?2<>'')) AND pset IS NOT ?3 ORDER BY id")?
        .query_map(params![d.id, d.spec.group.trim(), set], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    let mut inv = Inv::default();
    for id in ids {
        inv = inv.restore(db, "pparam", "id", id)?;
        db.execute("UPDATE pparam SET pset=?2 WHERE id=?1", params![id, set])?;
    }
    Ok(inv)
}

/// Writes the extra part of `id`. A formula takes the values the parameter held (undo returns them).
pub(super) fn write(db: &Connection, id: i64, x: &ParamExt) -> Result<Inv, Error> {
    let d = super::def_by_id(db, id)?;
    let formula = x.formula.as_deref().map(str::trim).filter(|f| !f.is_empty());
    let default = match &x.default {
        Some(v) if formula.is_none() => match coerce(d.spec.ptype, v)? {
            Value::Text(t) if t.trim().is_empty() => Value::Null,
            v => v,
        },
        Some(_) => {
            return Err(bad(format!("parameter '{}': a formula leaves no place for a default value", d.spec.name)))
        }
        None => Value::Null,
    };
    if let (ParamType::Material, Value::Text(t)) = (d.spec.ptype, &default) {
        known_material(db, t)?;
    }
    let tip = Some(x.tooltip.trim()).filter(|t| !t.is_empty());
    if tip.is_some_and(|t| t.chars().count() > 1000) {
        return Err(bad("a tooltip has at most 1000 characters".into()));
    }
    let mut inv = Inv::default().restore(db, "pparam", "id", id)?;
    db.execute(
        "UPDATE pparam SET formula=?2, dflt=?3, tip=?4 WHERE id=?1",
        params![id, formula, default, tip],
    )?;
    if formula.is_some() {
        inv = inv.restore(db, "pparam_val", "param", id)?;
        db.execute("DELETE FROM pparam_val WHERE param=?1", [id])?;
    }
    check_after(db, Some(id), &[&d.spec.name])?;
    match &x.pset {
        Some(set) => Ok(write_set(db, &d, set)?.then(inv)),
        None => Ok(inv),
    }
}

/// A material parameter names a material of the model.
pub(super) fn known_material(db: &Connection, name: &str) -> Result<(), Error> {
    if name.is_empty() || crate::materials::known(db, name)? {
        return Ok(());
    }
    Err(bad(format!("there is no material '{name}' in this model")))
}

impl Model {
    /// Name of the IFC property set the values of `d` are written to.
    pub fn param_set_name(&self, d: &ParamDef) -> Result<String, Error> {
        Ok(set_name(read(&self.db, d)?.pset.as_deref(), &d.spec.group))
    }

    /// Set chosen for a group, before a parameter of it is saved; None: not chosen.
    pub fn group_set(&self, group: &str) -> Result<Option<String>, Error> {
        group_set(&self.db, group, 0)
    }

    pub fn param_ext(&self, id: i64) -> Result<ParamExt, Error> {
        read(&self.db, &super::def_by_id(&self.db, id)?)
    }

    /// Creates (`id` None) or edits a parameter together with its formula, default and tooltip:
    /// one operation, one undo step.
    pub fn save_param(&mut self, id: Option<i64>, s: &ParamSpec, x: &ParamExt) -> Result<i64, Error> {
        super::check_spec(s)?;
        let op = if id.is_some() { "pparam_edit" } else { "pparam_add" };
        self.op(op, |db| {
            let (id, inv) = match id {
                Some(id) => {
                    // the old formula may not fit the new definition; the new one is checked below
                    let clear = Inv::default().restore(db, "pparam", "id", id)?;
                    db.execute("UPDATE pparam SET formula=NULL, dflt=NULL WHERE id=?1", [id])?;
                    (id, super::edit_def(db, id, s)?.then(clear))
                }
                None => super::insert_def(db, s, Inv::default())?,
            };
            let inv = write(db, id, x)?.then(inv);
            Ok((id, id, inv))
        })
    }

    /// Would `src` do as the formula of `spec` (`id`: the parameter being edited)? Writes nothing.
    pub fn formula_check(&self, id: Option<i64>, spec: &ParamSpec, src: &str) -> Result<Result<(), FormulaFault>, Error> {
        let mut book = Book::load(&self.db)?;
        if let Some(i) = id.and_then(|id| book.at(id)) {
            let was = key(&book.all[i].def.spec.name);
            if let Some(v) = book.by.get_mut(&was) {
                v.retain(|j| *j != i);
            }
            book.all[i].formula = None;
        }
        let def = ParamDef { id: id.unwrap_or(0), spec: spec.clone() };
        let i = book.push(def, Some(src.trim().to_string()), Value::Null);
        Ok(book.check(i))
    }

    /// Names of the parameters whose formula reads parameter `id`.
    pub fn formula_users(&self, id: i64) -> Result<Vec<String>, Error> {
        let book = Book::load(&self.db)?;
        let Some(i) = book.at(id) else {
            return Ok(vec![]);
        };
        let me = key(&book.all[i].def.spec.name);
        Ok(book
            .all
            .iter()
            .filter(|e| e.def.id != id)
            .filter(|e| matches!(&e.formula, Some((_, Ok(x))) if Book::names(x).contains(&me)))
            .map(|e| e.def.spec.name.clone())
            .collect())
    }

    /// [`Model::param_value_of`] for many rows (table, id): definitions are read once.
    pub fn param_values_on(&self, d: &ParamDef, rows: &[(&str, i64)]) -> Result<Vec<Option<PVal>>, Error> {
        if !has(&self.db, d.id)? {
            return rows.iter().map(|&(k, id)| self.param_value_of(d, k, id)).collect();
        }
        let book = self.book()?;
        let own = Own::live(&self.db);
        let Some(i) = book.at(d.id) else {
            return Ok(vec![None; rows.len()]);
        };
        rows.iter()
            .map(|&(k, id)| Ok(book.value(&own, i, &row_at(&self.db, k, id)?, &mut HashMap::new())?.unwrap_or(None)))
            .collect()
    }

    /// Why a formula gives this row no value; None: it has one, or no formula is involved.
    pub fn param_fault(&self, param: i64, kind: &str, id: i64) -> Result<Option<FormulaFault>, Error> {
        if !has_formula(&self.db, param)? {
            return Ok(None);
        }
        Ok(value_in(&*self.book()?, &self.db, param, kind, id)?.err())
    }

    /// True: a value is written on this row itself, not computed and not a default.
    pub fn param_is_own(&self, param: i64, kind: &str, id: i64) -> Result<bool, Error> {
        Ok(self
            .db
            .prepare_cached("SELECT 1 FROM pparam_val WHERE param=?1 AND kind=?2 AND ref=?3 AND value IS NOT NULL")?
            .exists(params![param, kind, id])?
            && exists(&self.db, kind, id)?)
    }
}
