// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! What the chat sends: the core tools always, a catalog group after `load_tools` or after a
//! call of one of its tools by name, in compact wire form (`data/tool_groups.json`). Requests
//! come in any language, so the model chooses groups; `preselect` (command names of the
//! interface, selection, files) only adds what a request makes clear, to save the step of
//! loading it. MCP and the
//! contracts keep the full catalog (`catalog::schemas`); only the chat request is trimmed. Any catalog tool may still be called
//! by name: groups change what is shown, not what is allowed.

use crate::catalog::{self, ToolSpec};
use crate::convo::{Mode, ToolOutcome};
use crate::provider::ToolSchema;
use crate::registry::ensure_coded;
use crate::self_check::FAMILY_TOOL;
use serde_json::{json, Value as J};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

pub const LOAD_TOOLS: &str = "load_tools";
pub const HELP: &str = "help";
/// Takes back the assistant's own last applied change; offered only where the host runs it.
pub const UNDO_LAST: &str = "undo_last";

const DATA: &str = include_str!("../data/tool_groups.json");

pub struct Group {
    pub name: String,
    pub about: String,
    pub tools: Vec<String>,
    /// Loaded only tool by tool (`load_tools {"tools": [..]}`, or by calling one), never as a
    /// whole: rare tools cost the request nothing until one is wanted.
    pub on_demand: bool,
}

struct Intent {
    groups: Vec<String>,
    /// Single tools of on-demand groups.
    tools: Vec<String>,
    words: Vec<String>,
    /// `words` as [`fold_text`] reads them; empty where folding would make a short Latin word a
    /// prefix of unrelated English ones (`h\u{ed}d` is not `hide`).
    folded: Vec<String>,
    /// Only while the generator tools are off: with them on, generate_project builds these.
    nogen: bool,
    /// Phrases that use one of the words in another sense, folded (`family house`).
    not: Vec<String>,
    /// Interface text keys whose text names the subject, in any interface language.
    labels: Vec<String>,
    /// What the person has selected or attached ([`preselect`]).
    when: Vec<String>,
}

struct Data {
    core: Vec<String>,
    groups: Vec<Group>,
    intents: Vec<Intent>,
    short: BTreeMap<String, String>,
    /// `tool.parameter`: what the chat says of it; `help <tool>` keeps the whole text.
    params: BTreeMap<String, String>,
    /// Parameters whose fields keep name and type; the `params` text says what they mean.
    bare: Vec<String>,
    /// Tools whose limits are said by `help` and by the refusal, not in every request.
    quiet_limits: Vec<String>,
    recipes: BTreeMap<String, String>,
}

fn strings(v: &J) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().filter_map(|x| x.as_str().map(str::to_string)).collect())
        .unwrap_or_default()
}

fn text_map(v: &J) -> BTreeMap<String, String> {
    v.as_object()
        .map(|o| {
            o.iter()
                .filter_map(|(k, x)| Some((k.clone(), x.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

fn data() -> &'static Data {
    static D: OnceLock<Data> = OnceLock::new();
    D.get_or_init(|| {
        let v: J = serde_json::from_str(DATA).expect("data/tool_groups.json is JSON");
        let list = |k: &str| v[k].as_array().cloned().unwrap_or_default();
        Data {
            core: strings(&v["core"]),
            groups: list("groups")
                .iter()
                .map(|g| Group {
                    name: g["name"].as_str().unwrap_or_default().to_string(),
                    about: g["about"].as_str().unwrap_or_default().to_string(),
                    tools: strings(&g["tools"]),
                    on_demand: g["on_demand"].as_bool().unwrap_or(false),
                })
                .collect(),
            intents: list("intents")
                .iter()
                .map(|i| Intent {
                    groups: strings(&i["groups"]),
                    tools: strings(&i["tools"]),
                    not: strings(&i["not"]).iter().map(|w| fold_match(w)).collect(),
                    labels: strings(&i["labels"]),
                    when: strings(&i["when"]),
                    words: strings(&i["words"]).iter().map(|w| w.to_lowercase()).collect(),
                    folded: strings(&i["words"])
                        .iter()
                        .map(|w| {
                            let (lit, f) = (w.to_lowercase(), fold_match(w));
                            if f != lit && f.is_ascii() && f.chars().count() < 7 {
                                String::new()
                            } else {
                                f
                            }
                        })
                        .collect(),
                    nogen: i["nogen"].as_bool().unwrap_or(false),
                })
                .collect(),
            short: text_map(&v["short"]),
            params: text_map(&v["params"]),
            bare: strings(&v["bare"]),
            quiet_limits: strings(&v["quiet_limits"]),
            recipes: text_map(&v["recipes"]),
        }
    })
}

/// The tools that run the project generator. Off by default (setting `ai.generator_tools`):
/// the chat neither offers nor runs them, the code stays.
pub const GENERATOR_TOOLS: [&str; 21] = [
    "generate_project", "revise_project", "list_generators", "describe_generator", "run_generator",
    "generate_options", "list_options", "discard_option", "deliver_project", "generate_block",
    "plan_station", "design_plant", "list_rules", "get_rule", "set_rule", "lock", "unlock", "explain",
    "conflicts", "compare_variants", "regenerate",
];

static GENERATOR_ON: AtomicBool = AtomicBool::new(false);

thread_local! {
    static GENERATOR_LOCAL: Cell<Option<bool>> = const { Cell::new(None) };
}

/// Whether the chat offers the generator tools: this thread's override, else the process setting.
pub fn generator_tools() -> bool {
    GENERATOR_LOCAL.with(Cell::get).unwrap_or_else(|| GENERATOR_ON.load(Ordering::Relaxed))
}

/// The process-wide setting `ai.generator_tools`.
pub fn set_generator_tools(on: bool) {
    GENERATOR_ON.store(on, Ordering::Relaxed);
}

/// Overrides the setting on this thread until dropped (tests, one-off runs).
pub struct GeneratorToolsScope(Option<bool>);

pub fn generator_tools_scope(on: bool) -> GeneratorToolsScope {
    GeneratorToolsScope(GENERATOR_LOCAL.with(|c| c.replace(Some(on))))
}

/// This thread's override, to hand to a thread it starts.
pub fn generator_tools_override() -> Option<bool> {
    GENERATOR_LOCAL.with(Cell::get)
}

/// Takes over the override of the thread that started this one; `None` keeps the process setting.
pub fn inherit_generator_tools(of: Option<bool>) -> GeneratorToolsScope {
    GeneratorToolsScope(GENERATOR_LOCAL.with(|c| c.replace(of)))
}

impl Drop for GeneratorToolsScope {
    fn drop(&mut self) {
        GENERATOR_LOCAL.with(|c| c.set(self.0));
    }
}

/// Core tools a model worked by hand gets through `load_tools` instead of with every request:
/// their schemas would leave a long edit no room under the turn limit.
pub const BUILD_LATE: [&str; 2] = ["generate_project", "revise_project"];

fn late(name: &str) -> bool {
    BUILD_LATE.contains(&name)
}

/// A tool the chat may offer and run under the current setting.
pub fn tool_on(name: &str) -> bool {
    generator_tools() || !GENERATOR_TOOLS.contains(&name)
}

/// What to build with when a note or a call names a tool that is off in this chat.
pub const OFF_INSTEAD: &str = "these tools are off in this chat: build the same parts with author_scene (storeys, rooms, doors, windows, slabs, roofs, frame), run_script with the script blocks the note names (frames, lattices, shells, tiers), create_elements and create_geometry";

/// The tools of `text` that are off under the current setting, each named once.
pub fn off_tools(text: &str) -> Vec<&'static str> {
    if generator_tools() {
        return vec![];
    }
    let edge = |c: Option<char>| c.is_none_or(|c| !(c.is_alphanumeric() || c == '_'));
    GENERATOR_TOOLS
        .iter()
        .copied()
        .filter(|t| t.contains('_'))
        .filter(|t| text.match_indices(t).any(|(i, _)| edge(text[..i].chars().next_back()) && edge(text[i + t.len()..].chars().next())))
        .collect()
}

/// Every group, whatever the setting.
pub fn groups() -> &'static [Group] {
    &data().groups
}

/// The groups the chat offers: those with a tool left under the current setting.
pub fn active_groups() -> Vec<&'static Group> {
    groups().iter().filter(|g| g.tools.iter().any(|t| tool_on(t))).collect()
}

/// The active groups `load_tools` and the request's words can load whole; all of them loaded
/// make the dearest request.
pub fn bulk_groups() -> Vec<&'static Group> {
    active_groups().into_iter().filter(|g| !g.on_demand).collect()
}

/// What a call of `tool` adds to the loaded set: its group, or the tool alone when its group
/// loads tool by tool.
pub fn loads_with(tool: &str) -> Option<&'static str> {
    let g = groups().iter().find(|g| g.tools.iter().any(|t| t == tool))?;
    Some(if g.on_demand { g.tools.iter().find(|t| *t == tool)?.as_str() } else { g.name.as_str() })
}

/// The system prompt: `{gen}` lines only with the generator tools, `{nogen}` lines only without.
pub fn system_text(raw: &str, on: bool) -> String {
    let (keep, drop) = if on { ("{gen}", "{nogen}") } else { ("{nogen}", "{gen}") };
    let mut out = String::with_capacity(raw.len());
    for l in raw.lines() {
        if l.starts_with(drop) {
            continue;
        }
        out.push_str(l.strip_prefix(keep).unwrap_or(l));
        out.push('\n');
    }
    out
}

pub fn core() -> &'static [String] {
    &data().core
}

pub fn recipe(name: &str) -> Option<&'static str> {
    data().recipes.get(name).map(String::as_str)
}

pub fn group_of(tool: &str) -> Option<&'static str> {
    groups()
        .iter()
        .find(|g| g.tools.iter().any(|t| t == tool))
        .map(|g| g.name.as_str())
}

/// Scripts written without spaces between words: CJK, Thai, Lao, Khmer, Myanmar.
pub(crate) fn unspaced(c: char) -> bool {
    matches!(c as u32, 0x2E80.. | 0x0E00..=0x0EFF | 0x1000..=0x109F | 0x1780..=0x17FF)
}

/// A sign or mark that continues the letter before it (Indic vowel signs, Thai tone marks,
/// combining accents, zero-width joiners): never the start of a word.
fn is_mark(c: char) -> bool {
    let u = c as u32;
    matches!(u, 0x300..=0x36F | 0x483..=0x489 | 0x591..=0x5C7 | 0x610..=0x61A | 0x64B..=0x65F | 0x670 | 0x6D6..=0x6ED | 0x200C | 0x200D | 0x3099 | 0x309A | 0xE31 | 0xE34..=0xE3A | 0xE47..=0xE4E)
        || ((0x900..=0xDFF).contains(&u) && !c.is_alphanumeric() && !matches!(u, 0x964 | 0x965 | 0x970))
}

pub(crate) fn at_word_start(text: &str, word: &str) -> bool {
    // a subject word of an unspaced script counts anywhere
    if word.chars().next().is_some_and(unspaced) {
        return text.contains(word);
    }
    text.match_indices(word)
        .any(|(i, _)| text[..i].chars().next_back().is_none_or(|c| !(c.is_alphanumeric() || is_mark(c))))
}

/// Kana with a dakuten that a person's keyboard or a copied text may send as base + U+3099.
pub(crate) fn voiced(c: char) -> Option<char> {
    let u = c as u32;
    let h = if (0x30A1..=0x30F6).contains(&u) { u - 0x60 } else { u };
    let plain = matches!(h, 0x304B | 0x304D | 0x304F | 0x3051 | 0x3053 | 0x3055 | 0x3057 | 0x3059 | 0x305B | 0x305D | 0x305F | 0x3061 | 0x3064 | 0x3066 | 0x3068 | 0x306F | 0x3072 | 0x3075 | 0x3078 | 0x307B);
    plain.then(|| char::from_u32(u + 1)).flatten()
}

/// [`fold_text`] without the Arabic article: `\u{627}\u{644}\u{62a}\u{647}\u{648}\u{64a}\u{629}` (the ventilation) reaches the table word for
/// `\u{62a}\u{647}\u{648}\u{64a}\u{629}`. Tables and requests both pass through it.
pub fn fold_match(s: &str) -> String {
    let f: Vec<char> = fold_text(s).chars().collect();
    let letter = |c: char| matches!(c as u32, 0x621..=0x64A);
    let mut out = String::with_capacity(f.len());
    let mut i = 0;
    while i < f.len() {
        let start = i == 0 || !f[i - 1].is_alphanumeric();
        if start && f[i] == '\u{627}' && f.get(i + 1) == Some(&'\u{644}') && f.get(i + 2).is_some_and(|c| letter(*c)) && f.get(i + 3).is_some_and(|c| letter(*c)) {
            i += 2;
            continue;
        }
        out.push(f[i]);
        i += 1;
    }
    out
}

/// The text as the keyword tables compare it: lower case, accents and Arabic vowel marks
/// removed, hamza/ya/kaf/heh variants of Arabic and Persian merged, Devanagari nukta dropped,
/// full-width Latin as ASCII, bidi and zero-width controls gone. Tables and requests both
/// pass through it, so a spelling with or without the marks reaches the same group.
pub fn fold_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars().flat_map(char::to_lowercase) {
        let u = c as u32;
        if matches!(u, 0xAD | 0x61C | 0x200B..=0x200F | 0x202A..=0x202E | 0x2060 | 0x2066..=0x2069 | 0xFEFF)
            || matches!(u, 0x300..=0x36F | 0x591..=0x5C7 | 0x610..=0x61A | 0x64B..=0x65F | 0x670 | 0x640 | 0x6D6..=0x6ED | 0x93C)
        {
            continue;
        }
        if u == 0x3099 {
            if let Some(v) = out.pop().map(|p| voiced(p).unwrap_or(p)) {
                out.push(v);
            }
            continue;
        }
        let r = match u {
            0x622 | 0x623 | 0x625 | 0x671 => '\u{627}',
            0x649 | 0x6CC | 0x626 => '\u{64A}',
            0x6A9 => '\u{643}',
            0x6C1 | 0x6BE | 0x629 | 0x6D5 => '\u{647}',
            0x958 => '\u{915}',
            0x959 => '\u{916}',
            0x95A => '\u{917}',
            0x95B => '\u{91C}',
            0x95C => '\u{921}',
            0x95D => '\u{922}',
            0x95E => '\u{92B}',
            0x95F => '\u{92F}',
            0x901 => '\u{902}',
            0x3000 => ' ',
            0xFF01..=0xFF5E => char::from_u32(u - 0xFEE0).unwrap_or(c),
            _ => match c {
                'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
                'ç' | 'ć' | 'č' => 'c',
                'è' | 'é' | 'ê' | 'ë' | 'ē' | 'ė' | 'ę' | 'ě' => 'e',
                'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ı' => 'i',
                'ñ' | 'ń' | 'ň' => 'n',
                'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ő' => 'o',
                'ù' | 'ú' | 'û' | 'ü' | 'ū' | 'ů' | 'ű' => 'u',
                'ý' | 'ÿ' => 'y',
                'ś' | 'š' | 'ş' => 's',
                'ž' | 'ź' | 'ż' => 'z',
                'ł' => 'l',
                'đ' | 'ď' => 'd',
                'ř' => 'r',
                'ť' | 'ţ' => 't',
                'ğ' => 'g',
                '\u{451}' => '\u{435}',
                'ß' => {
                    out.push_str("ss");
                    continue;
                }
                _ => c,
            },
        };
        out.push(r);
    }
    out
}

/// A subject word in the text: at the start of a word, and as a whole word when it is a Latin
/// one of up to three letters (`cor` is a colour in Portuguese and starts the English `corner`).
fn names_subject(text: &str, word: &str) -> bool {
    if word.len() > 3 || !word.bytes().all(|b| b.is_ascii_alphabetic()) {
        return at_word_start(text, word);
    }
    text.split(|c: char| !c.is_alphanumeric()).any(|w| w == word)
}

/// The groups and single tools the matching intents bring, as [`chat_schemas`] loads them.
fn brought(hit: impl Fn(&Intent) -> bool) -> BTreeSet<&'static str> {
    let (bulk, active, gen) = (bulk_groups(), active_groups(), generator_tools());
    let mut out = BTreeSet::new();
    for i in data().intents.iter().filter(|i| !(i.nogen && gen)).filter(|i| hit(i)) {
        out.extend(i.groups.iter().map(String::as_str).filter(|g| bulk.iter().any(|a| a.name == *g)));
        let on_demand = |t: &&str| tool_on(t) && active.iter().any(|g| g.on_demand && g.tools.iter().any(|x| x == t));
        out.extend(i.tools.iter().map(String::as_str).filter(on_demand));
    }
    out
}

/// The text without the phrases that mean something else; `None` when it holds none of them.
fn without(text: &str, not: &[String]) -> Option<String> {
    let found = not.iter().any(|n| text.contains(n.as_str()));
    found.then(|| not.iter().fold(text.to_string(), |t, n| t.replace(n.as_str(), " ")))
}

fn words_of(text: &str) -> Vec<&str> {
    text.split(|c: char| !c.is_alphanumeric() && !is_mark(c)).filter(|w| !w.is_empty()).collect()
}

/// Groups, and single on-demand tools, whose subject the request names.
pub fn intent_groups(text: &str) -> BTreeSet<&'static str> {
    let (lit, folded) = (text.to_lowercase(), fold_match(text));
    brought(|i| {
        let hit = |lit: &str, t: &str| {
            i.words.iter().zip(&i.folded).any(|(w, f)| names_subject(lit, w) || (!f.is_empty() && names_subject(t, f)))
        };
        if let Some(t) = without(&folded, &i.not) {
            return hit(&t, &t);
        }
        hit(&lit, &folded)
    })
}

/// Subjects preselected for one request at most: a brief that names more is about none of them.
pub const PRESELECTED: usize = 2;

/// What to offer before the first step. Only strong evidence counts: a command name of the
/// interface (`label` gives the texts of a key in the languages to look in) or a `when` signal.
/// The wider word table of [`intent_groups`] names buildings and verbs too, so it decides nothing.
pub fn preselect(text: &str, label: &dyn Fn(&str) -> Vec<String>, signals: &[&str]) -> BTreeSet<&'static str> {
    let t = fold_match(text);
    let words = words_of(&t);
    let left = std::cell::Cell::new(PRESELECTED);
    let first = |hit: bool| hit && left.get() > 0 && left.replace(left.get() - 1) > 0;
    let signal = |i: &Intent| i.when.iter().any(|w| signals.contains(&w.as_str()));
    let named = |i: &Intent| {
        let any = |t: &str, words: &[&str]| i.labels.iter().flat_map(|k| label(k)).any(|l| names_label(t, words, &l));
        match without(&t, &i.not) {
            Some(rest) => any(&rest, &words_of(&rest)),
            None => any(&t, &words),
        }
    };
    let mut out = brought(|i| first(signal(i)));
    out.extend(brought(|i| first(!signal(i) && named(i))));
    out
}

/// The label as a phrase, or all its longer words in any order and ending.
fn names_label(text: &str, words: &[&str], label: &str) -> bool {
    let l = fold_match(label);
    let l = l.trim_matches(|c: char| !c.is_alphanumeric() && !is_mark(c));
    let letters = l.chars().filter(|c| c.is_alphanumeric()).count();
    if l.chars().any(unspaced) {
        return letters >= 2 && text.contains(l);
    }
    if letters < 4 {
        return letters >= 2 && words.contains(&l);
    }
    if at_word_start(text, l) {
        return true;
    }
    let long: Vec<&str> = l.split(|c: char| !c.is_alphanumeric() && !is_mark(c)).filter(|w| w.chars().count() >= 4).collect();
    let covered: usize = long.iter().map(|w| w.chars().count()).sum();
    !long.is_empty() && covered * 4 >= letters * 3 && long.iter().all(|w| words.iter().any(|x| same_stem(x, w)))
}

/// Two forms of one word: they share at least four letters and 72 % of the longer one.
fn same_stem(a: &str, b: &str) -> bool {
    let shared = a.chars().zip(b.chars()).take_while(|(x, y)| x == y).count();
    shared >= 4 && shared * 100 >= 72 * a.chars().count().max(b.chars().count())
}

/// Said once in the system prompt instead of in every description.
const BOILERPLATE: [&str; 6] = [
    " Draft only: nothing reaches the model before Apply.",
    ", and nothing reaches the model before Apply",
    " A schematic starting point, not a checked design.",
    " The result is a schematic starting point: do not claim it meets any code or is a finished design.",
    " Passing is not proof of code compliance.",
    " Not proof of code compliance.",
];

/// A description without the plan prefix and the notes the system prompt states once.
pub fn compact(text: &str) -> String {
    let mut t = text.strip_prefix("Plan: ").unwrap_or(text).to_string();
    for b in BOILERPLATE {
        t = t.replace(b, "");
    }
    let mut c = t.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// Empty `required` lists and `additionalProperties: false` go (the catalog validates every
/// call, so the wire need not repeat it per object), and the top-level title and why lose the
/// description the system prompt gives once.
fn lean(v: &mut J, top: bool) {
    let Some(o) = v.as_object_mut() else {
        return;
    };
    if o.get("required").and_then(J::as_array).is_some_and(|a| a.is_empty()) {
        o.remove("required");
    }
    if o.get("additionalProperties") == Some(&J::Bool(false)) {
        o.remove("additionalProperties");
    }
    // sizes are validated by the catalog and stated in the tool text; an enum implies its type
    for k in ["maxLength", "maxItems", "minItems"] {
        o.remove(k);
    }
    if o.contains_key("enum") && o.get("type").and_then(J::as_str) == Some("string") {
        o.remove("type");
    }
    if let Some(p) = o.get_mut("properties").and_then(J::as_object_mut) {
        for (k, x) in p.iter_mut() {
            if top && (k == "title" || k == "why") {
                if let Some(xo) = x.as_object_mut() {
                    xo.remove("description");
                }
            }
            lean(x, false);
        }
    }
    if let Some(x) = o.get_mut("items") {
        lean(x, false);
    }
    if let Some(a) = o.get_mut("oneOf").and_then(J::as_array_mut) {
        for x in a {
            lean(x, false);
        }
    }
}

/// One tool as the chat sends it.
pub fn wire(s: &ToolSpec) -> ToolSchema {
    let mut input = (s.input)().to_json();
    lean(&mut input, true);
    if let Some(p) = input.get_mut("properties").and_then(J::as_object_mut) {
        for (k, x) in p.iter_mut().filter_map(|(k, x)| Some((k, x.as_object_mut()?))) {
            let at = format!("{}.{k}", s.name);
            if let Some(t) = data().params.get(&at) {
                x.insert("description".into(), J::String(t.clone()));
            }
            if data().bare.contains(&at) {
                for f in x.get_mut("properties").and_then(J::as_object_mut).into_iter().flat_map(|o| o.values_mut()) {
                    if let Some(o) = f.as_object_mut() {
                        o.remove("description");
                    }
                }
            }
        }
    }
    let text = data().short.get(s.name).cloned().unwrap_or_else(|| compact(s.summary));
    let description = if data().quiet_limits.iter().any(|t| t == s.name) {
        text
    } else {
        crate::limits::with_limits(s.name, &text)
    };
    ToolSchema {
        name: s.name.to_string(),
        description,
        input_schema: input,
    }
}

fn load_tools_schema(mode: Mode, images: bool) -> ToolSchema {
    // a group none of whose tools the mode allows (a read question has no use for the build
    // groups) is not offered
    let usable = |g: &&Group| {
        catalog::catalog()
            .iter()
            .any(|s| g.tools.iter().any(|t| t == s.name) && catalog::allowed(s, mode, images) && tool_on(s.name))
    };
    let groups: Vec<&Group> = bulk_groups().into_iter().filter(usable).collect();
    let names: Vec<&str> = groups.iter().map(|g| g.name.as_str()).collect();
    let about: Vec<String> = groups
        .iter()
        .map(|g| format!("{} ({})", g.name, g.about))
        .collect();
    // by name: the model loads the one it needs in a single step
    let can = |t: &&str| catalog::find(t).is_some_and(|s| catalog::allowed(s, mode, images) && tool_on(s.name));
    let rare: Vec<String> = active_groups()
        .into_iter()
        .filter(|g| g.on_demand)
        .filter(usable)
        .map(|g| format!("{}: {}", g.name, g.tools.iter().map(String::as_str).filter(can).collect::<Vec<_>>().join(", ")))
        .collect();
    let rare = if rare.is_empty() {
        String::new()
    } else {
        format!(" Rarer tools, loaded by name under tools: {}.", rare.join("; "))
    };
    ToolSchema {
        name: LOAD_TOOLS.to_string(),
        description: format!(
            "Add tool groups for the rest of the chat; their tools come with the next step. \
             Choose by the task, in any language: {}.{rare}",
            about.join("; ")
        ),
        input_schema: json!({
            "type": "object",
            "properties": {"groups": {"type": "array", "items": {"type": "string", "enum": names}},
                           "tools": {"type": "array", "items": {"type": "string"}, "description": "single tools by name"}},
            "additionalProperties": false
        }),
    }
}

/// One thing `help` can explain: a design note, a worked script, a script block, a generator
/// or a typology. Script recipes and blocks come from the script crate and generators from the
/// generator registry, so the list cannot drift from what the product can build.
pub struct Topic {
    pub name: String,
    pub kind: &'static str,
    pub summary: String,
}

fn short(text: &str) -> String {
    let first = text.split(['.', '\n']).next().unwrap_or(text).trim();
    first.chars().take(110).collect()
}

/// Every topic, by kind: notes, recipes, blocks, generators, typologies.
pub fn topics() -> &'static [Topic] {
    static T: OnceLock<Vec<Topic>> = OnceLock::new();
    T.get_or_init(|| {
        let mut out = Vec::new();
        for (n, t) in &data().recipes {
            out.push(Topic { name: n.clone(), kind: "note", summary: short(t) });
        }
        for (n, sc) in ddc_script::recipes::RECIPES {
            let summary = ddc_script::recipes::summary(sc).to_string();
            out.push(Topic { name: n.to_string(), kind: "recipe", summary });
        }
        for l in ddc_script::recipes::BLOCKS.lines().map(str::trim_start) {
            let name = l.split(['{', '|', ',']).next().unwrap_or("").trim();
            if !name.is_empty() && !name.contains(' ') {
                out.push(Topic { name: name.to_string(), kind: "block", summary: short(&l[name.len()..]) });
            }
        }
        for g in ddc_gen::registry() {
            out.push(Topic { name: g.id().to_string(), kind: "generator", summary: short(g.summary()) });
        }
        for t in ddc_gen::project::Typology::NAMES {
            let summary = "a generate_project typology".to_string();
            out.push(Topic { name: t.to_string(), kind: "typology", summary });
        }
        out
    })
}

/// Generator and typology topics belong to the generator tools.
fn shown(t: &&Topic) -> bool {
    generator_tools() || !matches!(t.kind, "generator" | "typology")
}

fn names_of(kind: &str) -> String {
    let v: Vec<&str> = topics().iter().filter(shown).filter(|t| t.kind == kind).map(|t| t.name.as_str()).collect();
    v.join(", ")
}

/// A read question cannot run a script, so its `help` does not list the topics; `all` does.
fn help_for(mode: Mode) -> ToolSchema {
    let mut h = help_schema();
    if mode == Mode::ReadOnly {
        h.description =
            "Full description and input of any tool. A topic \"all\" lists every topic with its summary.".to_string();
    }
    h
}

fn help_schema() -> ToolSchema {
    ToolSchema {
        name: HELP.to_string(),
        description: format!(
            "Full description and input of any tool, or how to build something. Topics (ask in any language, the names are English): notes: {}; worked scripts for run_script: {}; script blocks: {}{}. A topic \"all\" lists them with summaries.",
            names_of("note"),
            names_of("recipe"),
            names_of("block"),
            if generator_tools() { format!("; generators: {}", names_of("generator")) } else { String::new() },
        ),
        input_schema: json!({
            "type": "object",
            "properties": {"topic": {"type": "string", "maxLength": 64}},
            "required": ["topic"],
            "additionalProperties": false
        }),
    }
}

/// The topic a free-form request means: lower case, the `run_script` prefix and separators
/// dropped (`run_script space_frame`, `Space Frame` and `space-frame` all name one block).
fn normal(topic: &str) -> String {
    let t = topic.trim().to_lowercase();
    let t = t.strip_prefix("run_script").map_or(t.as_str(), str::trim);
    t.replace([' ', '-'], "_")
}

fn index_text() -> String {
    topics()
        .iter()
        .filter(shown)
        .map(|t| format!("{} [{}]: {}", t.name, t.kind, t.summary))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Topics whose name or summary shares a word of at least four letters with the request.
fn close_to(topic: &str) -> Vec<&'static Topic> {
    let words: Vec<String> = topic
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 4)
        .map(str::to_string)
        .collect();
    topics()
        .iter()
        .filter(shown)
        .filter(|t| {
            let hay = format!("{} {}", t.name, t.summary).to_lowercase();
            words.iter().any(|w| hay.contains(w.as_str()))
        })
        .collect()
}

fn topic_answer(t: &str) -> Option<ToolOutcome> {
    if t == FAMILY_TOOL {
        let mut out = json!({"topic": t, "kind": "note"});
        add_family_help(&mut out);
        return Some(ToolOutcome::ok(out.to_string()));
    }
    if let Some(r) = recipe(t) {
        let mut out = json!({"recipe": t, "kind": "note", "text": r});
        let off = off_tools(r);
        if !off.is_empty() {
            out["off"] = json!(off);
            out["instead"] = json!(OFF_INSTEAD);
        }
        return Some(ToolOutcome::ok(out.to_string()));
    }
    if let Some(sc) = ddc_script::recipes::recipe(t) {
        let out = json!({
            "recipe": t, "kind": "script recipe", "summary": ddc_script::recipes::summary(sc),
            "params": ddc_script::recipes::params_of(sc), "script": sc,
            "next": "run_script with this script, changing the params or options as asked"
        });
        return Some(ToolOutcome::ok(out.to_string()));
    }
    if let Some(g) = ddc_gen::registry().iter().find(|g| generator_tools() && g.id() == t) {
        let params: Vec<J> = g
            .params()
            .iter()
            .map(|p| json!({"name": p.name, "min": p.min, "max": p.max, "default": p.default, "help": p.help}))
            .collect();
        let out = json!({"generator": t, "kind": "generator", "summary": g.summary(),
                         "variants": g.variants(), "params": params});
        return Some(ToolOutcome::ok(out.to_string()));
    }
    let blocks = ddc_script::recipes::block_lines(t);
    if !blocks.is_empty() {
        let with: Vec<&str> = ddc_script::recipes::RECIPES
            .iter()
            .filter(|(_, sc)| sc.contains(&format!("{t}{{")) || sc.contains(&format!("{t}.")))
            .map(|(n, _)| *n)
            .collect();
        let out = json!({"block": t, "kind": "script block", "options": blocks,
                         "worked_scripts": with,
                         "note": "a block is called inside run_script as name{options}; script_recipes lists them all"});
        return Some(ToolOutcome::ok(out.to_string()));
    }
    if generator_tools() && ddc_gen::project::Typology::NAMES.contains(&t) {
        let out = json!({"typology": t, "kind": "typology",
                         "next": "generate_project with spec.typology; norms_programme gives its room programme"});
        return Some(ToolOutcome::ok(out.to_string()));
    }
    None
}

/// A tool group asked for by name: its tools, one line each, and how to load it.
fn group_answer(t: &str, mode: Mode, images: bool) -> Option<ToolOutcome> {
    let g = active_groups().into_iter().find(|g| g.name == t)?;
    let tools: Vec<String> = g
        .tools
        .iter()
        .filter_map(|n| catalog::find(n))
        .filter(|s| catalog::allowed(s, mode, images) && tool_on(s.name))
        .map(|s| format!("{}: {}", s.name, short(s.summary)))
        .collect();
    let next = if g.on_demand {
        "load_tools {\"tools\": [\"<tool>\"]} to call one; help <tool> for its fields".to_string()
    } else {
        format!("load_tools {{\"groups\": [\"{}\"]}} to call them; help <tool> for its fields", g.name)
    };
    let out = json!({"group": g.name, "about": g.about, "tools": tools, "next": next});
    Some(ToolOutcome::ok(out.to_string()))
}

/// [`chat_schemas_in`] with everything loaded at once: groups in file order, then single tools.
pub fn chat_schemas(mode: Mode, images: bool, loaded: &BTreeSet<String>) -> Vec<ToolSchema> {
    let mut order = Vec::new();
    load_order(&mut order, loaded);
    chat_schemas_in(mode, images, &order)
}

/// Appends what `loaded` holds beyond `order`: groups in file order, then tools in catalog order.
pub fn load_order(order: &mut Vec<String>, loaded: &BTreeSet<String>) {
    order.retain(|o| loaded.contains(o));
    let names = groups().iter().map(|g| g.name.as_str()).chain(catalog::catalog().iter().map(|s| s.name));
    for n in names.filter(|n| loaded.contains(*n)) {
        if !order.iter().any(|o| o == n) {
            order.push(n.to_string());
        }
    }
}

/// The tools of a chat request: the core and the two meta tools first, then each loaded group
/// or tool in the order it was loaded. What is loaded mid-chat only appends, so everything sent
/// before it stays a cached prefix.
pub fn chat_schemas_in(mode: Mode, images: bool, order: &[String]) -> Vec<ToolSchema> {
    chat_schemas_late(mode, images, order, false)
}

/// [`chat_schemas_in`], with [`BUILD_LATE`] left out of the core until loaded when `by_hand`.
pub fn chat_schemas_late(mode: Mode, images: bool, order: &[String], by_hand: bool) -> Vec<ToolSchema> {
    let ok = |s: &&ToolSpec| catalog::allowed(s, mode, images) && tool_on(s.name);
    let mut out: Vec<ToolSchema> = catalog::catalog()
        .iter()
        .filter(ok)
        .filter(|s| core().iter().any(|t| t == s.name) && !(by_hand && late(s.name)))
        .map(wire)
        .collect();
    let mut load = load_tools_schema(mode, images);
    let held: Vec<&str> = catalog::catalog().iter().filter(ok).map(|s| s.name).filter(|n| by_hand && late(n)).collect();
    if !held.is_empty() {
        load.description.push_str(&format!(" To generate or change a whole building, load under tools: {}.", held.join(", ")));
    }
    out.push(load);
    out.push(help_for(mode));
    let active = active_groups();
    for n in order {
        let of_g = active.iter().find(|g| g.name == *n);
        let wanted = |s: &&ToolSpec| match of_g {
            Some(g) => g.tools.iter().any(|t| t == s.name),
            None => s.name == n.as_str() && (group_of(s.name).is_some() || late(s.name)),
        };
        for s in catalog::catalog().iter().filter(ok).filter(wanted) {
            if !out.iter().any(|t| t.name == s.name) {
                out.push(wire(s));
            }
        }
    }
    share_repeats(&mut out);
    out
}

/// A sub-schema of at least this many characters that an earlier tool of the request already
/// carries is sent once; `help <tool>` still returns every schema whole.
const SHARE_MIN: usize = 150;

/// Replaces each large sub-schema that repeats one of an earlier tool (the `target` selector of
/// twenty tools, the `spec` of generate_project and deliver_project) by a pointer to it. Only
/// earlier tools are pointed to, so a group loaded later never changes what came before.
fn share_repeats(tools: &mut [ToolSchema]) {
    fn walk(n: &mut J, path: &str, seen: &mut BTreeMap<String, String>, frozen: bool) {
        let Some(o) = n.as_object() else {
            return;
        };
        let sized = o.contains_key("properties") || o.contains_key("items") || o.contains_key("oneOf");
        if sized {
            let key = n.to_string();
            if key.len() >= SHARE_MIN {
                if let Some(first) = seen.get(&key).filter(|_| !frozen) {
                    let mut r = serde_json::Map::new();
                    if let Some(t) = n.get("type") {
                        r.insert("type".into(), t.clone());
                    }
                    r.insert("description".into(), J::String(format!("Same as {first}")));
                    *n = J::Object(r);
                    return;
                }
                // a kept copy stays whole: what is inside it is never replaced
                seen.entry(key).or_insert_with(|| path.to_string());
                return walk_inner(n, path, seen, true);
            }
        }
        walk_inner(n, path, seen, frozen)
    }
    fn walk_inner(n: &mut J, path: &str, seen: &mut BTreeMap<String, String>, frozen: bool) {
        if let Some(p) = n.get_mut("properties").and_then(J::as_object_mut) {
            for (k, x) in p.iter_mut() {
                walk(x, &format!("{path}.{k}"), seen, frozen);
            }
        }
        if let Some(x) = n.get_mut("items") {
            walk(x, &format!("{path}[]"), seen, frozen);
        }
        if let Some(a) = n.get_mut("oneOf").and_then(J::as_array_mut) {
            for (i, x) in a.iter_mut().enumerate() {
                walk(x, &format!("{path}#{i}"), seen, frozen);
            }
        }
    }
    let mut seen = BTreeMap::new();
    for t in tools.iter_mut().filter(|t| !is_meta(&t.name)) {
        let name = t.name.clone();
        // the top object of a tool is never replaced; its fields are
        if let Some(p) = t.input_schema.get_mut("properties").and_then(J::as_object_mut) {
            for (k, x) in p.iter_mut() {
                walk(x, &format!("{name}.{k}"), &mut seen, false);
            }
        }
    }
}

/// The schema of `undo_last`; not part of the catalog, so agents outside never see it.
pub fn undo_schema() -> ToolSchema {
    ToolSchema {
        name: UNDO_LAST.to_string(),
        description: "Take back the last applied change of the model, only when the assistant made it. \
                      The program does it at the end of the run and lists what came back."
            .to_string(),
        input_schema: json!({"type": "object", "properties": {}, "additionalProperties": false}),
    }
}

pub fn is_meta(name: &str) -> bool {
    name == LOAD_TOOLS || name == HELP
}

fn err(text: impl Into<String>) -> ToolOutcome {
    ensure_coded(ToolOutcome::error(text))
}

/// Why a group name is refused: the group a tool name belongs to, else the nearest group names
/// (a word of the name that is a group, or a spelling near one), then every valid group.
fn unknown_group(name: &str, known: &[&str]) -> String {
    let shown: String = name.chars().take(40).collect();
    if let Some(g) = catalog::find(name).and_then(|s| group_of(s.name)).filter(|g| known.contains(g)) {
        return format!("'{shown}' is a tool, not a group; it is in group '{g}': load_tools {{\"groups\": [\"{g}\"]}} or {{\"tools\": [\"{shown}\"]}}; groups: {}", known.join(", "));
    }
    let lower = name.to_lowercase();
    let stem = |w: &str| w.trim_end_matches('s').to_string();
    let words: Vec<String> = lower.split(|c: char| !c.is_alphanumeric()).filter(|w| w.len() > 2).map(stem).collect();
    let mut near: Vec<&str> = known.iter().copied().filter(|k| words.contains(&stem(&k.to_lowercase()))).collect();
    if let Some(n) = crate::schema::closest_name(&lower, known) {
        if !near.contains(&n) {
            near.push(n);
        }
    }
    // a word of the name that a tool of a group is named after (list_sheets -> render_sheet),
    // the longest word first
    let mut by_word: Vec<(usize, &str)> = Vec::new();
    for g in bulk_groups().into_iter().filter(|g| known.contains(&g.name.as_str())) {
        let score: usize = words
            .iter()
            .filter(|w| w.len() > 3 && g.tools.iter().any(|t| t.split('_').any(|p| stem(p) == **w)))
            .map(|w| w.len())
            .max()
            .unwrap_or(0);
        if score > 0 && !near.contains(&g.name.as_str()) {
            by_word.push((score, g.name.as_str()));
        }
    }
    by_word.sort_by(|a, b| b.0.cmp(&a.0));
    near.extend(by_word.into_iter().map(|(_, n)| n));
    near.truncate(3);
    if near.is_empty() {
        format!("unknown group '{shown}'; groups: {}", known.join(", "))
    } else {
        format!("unknown group '{shown}'; did you mean {}? groups: {}", near.join(" or "), known.join(", "))
    }
}

/// The group of the family tools. The grammar of [`FAMILY_TOOL`] comes with it, so that no turn
/// goes to `help`: in the reply of `load_tools`, or in the context note when it is preloaded.
pub const FAMILY_GROUP: &str = "families";

/// The parts and the grammar as text for the context note.
pub fn family_grammar() -> String {
    format!("{FAMILY_TOOL} is loaded, its grammar is here (no help needed). Parts:\n{}\n{FAMILY_COMPOSE_HELP}", ddc_model::family_parts::index().join("\n"))
}

/// Whether a message still carries the whole grammar: a shortened one has lost its end.
pub fn holds_family_grammar(text: &str) -> bool {
    const END: &str = "give the parameters the size asked as their defaults.";
    text.contains(END)
}

/// Whether a reply carries the whole family text reference, our own text: it is not shortened.
pub fn holds_family_reference(text: &str) -> bool {
    text.contains(&J::from(crate::family_repair::DSL_REFERENCE).to_string())
}

/// Runs `load_tools` or `help`; they read the catalog and change only what the chat shows.
pub fn meta_call(name: &str, args: Option<&J>, mode: Mode, images: bool, loaded: &mut BTreeSet<String>) -> ToolOutcome {
    let known = loaded.contains(FAMILY_GROUP) || loaded.contains(FAMILY_TOOL);
    meta_call_in(name, args, mode, images, loaded, known)
}

/// [`meta_call`] in a chat; `grammar_known`: its messages hold the grammar, `load_tools` leaves it out.
pub fn meta_call_in(
    name: &str,
    args: Option<&J>,
    mode: Mode,
    images: bool,
    loaded: &mut BTreeSet<String>,
    grammar_known: bool,
) -> ToolOutcome {
    let Some(a) = args else {
        return err("the arguments are not valid JSON");
    };
    if name == LOAD_TOOLS {
        let active = bulk_groups();
        let known: Vec<&str> = active.iter().map(|g| g.name.as_str()).collect();
        let singles: Vec<&str> = a["tools"].as_array().into_iter().flatten().filter_map(J::as_str).collect();
        let none = Vec::new();
        let list = match a["groups"].as_array() {
            Some(l) => l,
            None if !singles.is_empty() => &none,
            None => return err(format!("groups: expected a list of {}", known.join(", "))),
        };
        let (mut added, mut tools) = (Vec::new(), Vec::new());
        let mut offered = Vec::new();
        for t in singles {
            let ok = |s: &&ToolSpec| catalog::allowed(s, mode, images) && tool_on(s.name);
            // a tool every chat already has needs no loading
            if let Some(s) = catalog::find(t).filter(ok).filter(|s| group_of(s.name).is_none() && !late(s.name)) {
                offered.push(s.name);
                continue;
            }
            let usable = catalog::find(t).filter(ok);
            let Some(s) = usable else {
                let names: Vec<&str> = catalog::catalog().iter().filter(ok).filter(|s| group_of(s.name).is_some()).map(|s| s.name).collect();
                let near = crate::schema::closest_name(t, &names).map(|n| format!("did you mean {n}? ")).unwrap_or_default();
                return err(format!("no tool '{t}' to load; {near}groups: {}", known.join(", ")));
            };
            if loaded.insert(s.name.to_string()) {
                added.push(s.name);
            }
            tools.push(s.name);
            // one brings the other: a drafted building is repaired by revise_project
            if late(s.name) {
                for o in BUILD_LATE.iter().filter(|o| **o != s.name) {
                    if loaded.insert(o.to_string()) {
                        added.push(o);
                        tools.push(o);
                    }
                }
            }
        }
        for g in list {
            let Some(grp) = g.as_str().and_then(|n| active.iter().copied().find(|x| x.name == n)) else {
                if let Some(od) = active_groups().into_iter().find(|x| x.on_demand && Some(x.name.as_str()) == g.as_str()) {
                    let names: Vec<&str> = od.tools.iter().map(String::as_str).filter(|t| tool_on(t)).collect();
                    return err(format!("{} loads tool by tool: tools: [{}]", od.name, names.join(", ")));
                }
                return err(unknown_group(&g.as_str().unwrap_or_default().to_string(), &known));
            };
            if loaded.insert(grp.name.clone()) {
                added.push(grp.name.as_str());
            }
            let usable = |t: &&String| catalog::find(t).is_some_and(|s| catalog::allowed(s, mode, images) && tool_on(s.name));
            tools.extend(grp.tools.iter().filter(usable).map(String::as_str));
        }
        let mut out = json!({"loaded": added, "tools": tools, "note": "callable from the next step"});
        if !offered.is_empty() {
            out["offered_already"] = json!(offered);
        }
        if !grammar_known && out["tools"].as_array().is_some_and(|t| t.iter().any(|n| n == FAMILY_TOOL)) {
            add_family_help(&mut out);
        }
        return ToolOutcome::ok(out.to_string());
    }
    let Some(topic) = a["topic"].as_str() else {
        return err("topic: expected a tool name or a recipe name");
    };
    let t = normal(topic);
    if matches!(t.as_str(), "all" | "list" | "topics" | "recipes" | "generators" | "blocks") {
        return ToolOutcome::ok(json!({"topics": index_text()}).to_string());
    }
    if let Some(r) = topic_answer(&t) {
        return r;
    }
    let tool = catalog::find(topic.trim()).or_else(|| catalog::find(&t));
    if let (None, Some(r)) = (tool, group_answer(&t, mode, images)) {
        return r;
    }
    match tool {
        Some(s) => {
            let mut out = json!({"tool": s.name, "group": group_of(s.name).unwrap_or("core"),
                   "description": crate::limits::with_limits(s.name, s.summary), "input": (s.input)().to_json()});
            if s.name == FAMILY_TOOL {
                add_family_help(&mut out);
            }
            ToolOutcome::ok(out.to_string())
        }
        None => {
            let near: Vec<String> = close_to(topic)
                .iter()
                .take(8)
                .map(|x| format!("{} [{}]: {}", x.name, x.kind, x.summary))
                .collect();
            // the list of topics is the answer: only the asked word is cut
            let text = format!(
                "no tool or topic '{}'. Closest: {}. All topics:\n{}",
                crate::registry::cut(topic, 200),
                if near.is_empty() { "none".to_string() } else { near.join("; ") },
                index_text()
            );
            ToolOutcome::error(crate::registry::CmdError::from_text(&text).wire_text())
        }
    }
}

fn add_family_help(out: &mut J) {
    out["parts"] = json!(ddc_model::family_parts::index());
    out["compose"] = json!(FAMILY_COMPOSE_HELP);
}

/// How `define_family` composes a family in one call; sent when the tool is loaded and by `help`.
pub const FAMILY_COMPOSE_HELP: &str = "One call per family. `parts`: [{use, name, at: [x, y, z], axis: x|y|z|-x|-y|-z, mat, pattern, ...arguments}] from the list above instead of writing each solid; arguments are formulas of your parameters; s runs along axis from at, u v span the section ((x, y) for z, (y, z) for x, (x, z) for y). Declare the 2 to 4 main sizes as length params (Width x, Depth y, Height z, or Diameter, Length, Thickness where the object is named so) and write the outer coordinates as formulas of them: only a named size can be dragged and retyped. `sizes`: {params: [names], rows: {type name: [one value per param]}} makes every type at once. `unit`: \"mm\" reads bare numbers. Slips in units, type names, letter case, defaults and connector directions are repaired and named in `repaired`; every other problem comes back at once with its path and a fix. A family already saved in the project is replaced only with `replace`: true inside family. Where things stand: x right, y deep, z up; the floor is z = 0; host wall: the wall face is y = 0, the room and the whole body are y >= 0, z counts from the foot of the wall; a door or window: the wall axis is y = 0 and z = 0 is the lower edge of the opening (the parameter Sill lifts opening and product together, so no z reads it), its Opening void passes through and takes nothing from the product unless it names parts; it is the hole in the wall, round or arched as drawn, in place of the rectangle of Width, Height and Sill. Any other family cuts its wall, floor or roof with a void that says cuts [\"host\"]: through it or a niche, the product side is y >= 0 of a wall. A ceiling and a leaning wall are not cut; host ceiling: the soffit is z = 0, the body hangs at z <= 0. Planes: dir z takes an outline in (x, y), dir x in (y, z), dir y in (x, z); `turn`, `polar` and revolve `axis` centres (c1, c2) are read in the same plane. Angles grow from the first to the second axis of that plane: about z from +x to +y, about x from +y to +z, about y from +x to +z; a minus sign turns the other way. A `poly`, a sweep `path` and a poly or loop symbol take arcs and curves between their points: {\"arc\": [angle, c1, c2]} from the last point round the centre (in a path also [angle, c1, c2, x|y|z, rise]: a helix), {\"via\": [mx, my, x, y]} an arc through a point, {\"smooth\": [[x, y], ...]} a curve, {\"corner\": [x, y, r]} one rounded corner, {\"each\": [\"i\", \"N\", [x, y], ...]} points repeated for i = 0 to N - 1 (steps, teeth, waves as one outline). ngon [cx, cy, across flats, n] is a regular polygon. letters [\"Floor {i + 1}\", cx, cy, height of a capital, most width] is an outline of an extrude: raised text, or engraved as a void; {} holds a text parameter or a formula, (cx, cy) is the middle, it reads from the side of the second z value. A void takes `cuts`: the names of the parts or groups it cuts and may then reach past them ([\"Door\"], [\"all\"], in a hosted family also [\"host\", \"Frame\"]); without it it cuts every part. A sweep takes a list of outlines along its path, of any kinds (a frame to a ring: an open duct transition), `at` [0, 0.3, 1] their places, `scale` [1, 0.4] or a number for the end, `twist` the turn over the whole path, `upright` true keeps the outline plumb on a slope (stair strings); a loft joins outlines of any kinds too. A thread, screw, worm or coil is a sweep whose outline (r, h), r from the axis, turns with `helix`: pitch over `z` [from, to] (turns are length / pitch) in place of a path: {\"name\": \"Shank\", \"sweep\": {\"poly\": [[\"Root\", 0], [\"D / 2\", \"0.44 * P\"], [\"D / 2\", \"0.56 * P\"], [\"Root\", \"P\"]]}, \"helix\": \"P\", \"z\": [0, \"L\"], \"core\": \"Root\"}. `core`: radius of the full rod in one body with its ridges, no separate cylinder; without it the outline alone turns (a spring). `starts` 2, `left` true, `taper` (diameter lost per length), `runout` [first, last] lengths, `dir`, `axis`. An inner thread is the same form with void true and `clear`: play. Make described threads this way with parameters for diameter, pitch and length; coarse and medium draw a thread as a plain rod by themselves (a flight much taller than its core stays), so to see it set the view to fine (set_view_props, view 3d, detail fine); hundreds of turns are drawn plain there too, with the volume and area of the thread, and `shown` in the reply says so. `shell` [wall, floor] hollows an extrude or loft, floor 0 opens both ends (tube, sleeve, cover). A revolve outline is (r, h), r from the axis and h along it, it starts on the first axis and `turn` moves the start. A sweep outline is (left, up) seen along the path. `turn` is done first, then `pattern`, one line of clauses done in order, copies multiply: array, grid, polar, along(n, x0, y0, z0, x1, y1, z1, ...) spreads n copies of a part drawn at the origin over a path (arc(angle, c1, c2, z, rise) between its points too), ends included, each upright with its x along the path (balusters, lamps, bollards), turn(angle, c1, c2[, x|y]), move(dx, dy, dz), mirror(x|y|z, at) keeps the part and adds its image, flip(x|y|z, at) leaves the image only, each(i, N) makes copies 0 to N - 1 and every formula of the part may read i (a size, choose(i, 20mm, 35mm, 50mm), turn(i * Step, 0, 0) move(0, 0, i * Rise) for a spiral), when(mod(i, 2) == 0) skips copies. Forms, symbols and nests take a pattern; a symbol draws any outline a form has. `groups`: [{name, parts: [names of forms, parts, nests, connectors, symbols or groups], pattern, visible}] places them as one: a leaf turns with its handle, one half is mirrored, a spout turns with its connector. polar over less than a full turn puts its last copy at the end of the sweep. The reply holds `facts`: sizes of every part and type in mm, the side it stands on and `check`, findings with their cause; correct them and send the family again before you place it. `expect`, inside the family and no part of it: what the request measures, checked after the build; the answer lists every miss to mend: {size: [x, y, z] mm overall, parts: {word: {count, each: [the 3 sides of one copy, mm], material, side: +x|-x|+y|-y|+z|-z}}, touch: [[word, word]], drives: [{set: {Param: value}, size, parts}], rules: [\"wall all >= 1mm\", \"gap A B >= 0.1mm\", \"apart all\", \"W - 2 * T >= 300mm\"] (must always hold; kept in the family)}; in set a length is mm, an angle degrees, a switch true/false, a nested type \"Family:Type\"; absent: true in parts says the part is gone. A part matches when its name holds the word, so name each part with the noun the request uses for it. A part that lies within another on purpose names it, inside: Body: it is drawn and counted, and not reported as hidden. Write every number the request gives into expect; it is checked at the default values (or {type: name}), so give the parameters the size asked as their defaults.";

/// The `n` dearest tools of a list, dearest first, with what each costs.
pub fn biggest(tools: &[ToolSchema], n: usize) -> Vec<(&str, u64)> {
    let mut v: Vec<(&str, u64)> = tools.iter().map(|t| (t.name.as_str(), tokens_est(std::slice::from_ref(t)))).collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(b.0)));
    v.truncate(n);
    v
}

/// The label keys the intents read, so that the host can be tested to have them.
pub fn label_keys() -> Vec<(&'static str, Vec<&'static str>)> {
    let brings = |i: &'static Intent| i.groups.iter().chain(&i.tools).map(String::as_str).collect::<Vec<_>>();
    data().intents.iter().flat_map(|i| i.labels.iter().map(move |k| (k.as_str(), brings(i)))).collect()
}

/// Estimated tokens of a tool list, four characters a token as the harness counts them.
pub fn tokens_est(tools: &[ToolSchema]) -> u64 {
    tools
        .iter()
        .map(|t| ((t.name.len() + t.description.len() + t.input_schema.to_string().len()) / 4) as u64)
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lattice_frame_note_names_a_real_generator_and_its_params() {
        let r = recipe("lattice_frame").unwrap();
        let g = ddc_gen::registry().iter().find(|g| g.id() == "steel_frame").expect("steel_frame generator");
        assert!(r.contains("run_generator") && r.contains("connect_members"), "{r}");
        for p in ["kind", "pattern", "tower_height", "base_width", "platform_1", "platform_2", "platform_3", "detail"] {
            assert!(r.contains(&format!("\"{p}\"")), "recipe lacks {p}");
            assert!(g.params().iter().any(|d| d.name == p), "steel_frame has no param {p}");
        }
        for t in ["run_generator", "connect_members"] {
            assert!(catalog::find(t).is_some(), "no tool {t}");
        }
        assert!(r.contains("lattice_tower_300") && r.find("run_generator") < r.find("run_script"), "{r}");
    }

    /// A request for a tower "at excellent detail" in one line: the recipe must say which detail
    /// that is and that the same call joins the nodes, and the system prompt must send a tower to the recipe.
    #[test]
    fn a_detailed_tower_brief_finds_detail_3_and_the_joints() {
        let r = recipe("lattice_frame").unwrap();
        assert!(r.contains("detail 3 when the brief asks for high, fine, excellent or full detail"), "{r}");
        assert!(r.contains("a detailed tower is a single run_generator call: do not call connect_members after it"), "{r}");
        assert!(r.contains("\"joints\": \"all\""), "{r}");
        let g = ddc_gen::registry().iter().find(|g| g.id() == "steel_frame").expect("steel_frame generator");
        assert!(g.params().iter().any(|d| d.name == "joints"), "steel_frame has no joints param");
        let sys = include_str!("../data/system.md");
        assert!(sys.contains("An open steel lattice on legs") && sys.contains("`help` lattice_frame"));
        // the prompt teaches primitives: no object is routed to a template
        for gone in ["300 m kind", "nearest recipe", "landmark"] {
            assert!(!sys.contains(gone), "system prompt still says {gone}");
        }
    }

    /// A hard-case brief in any of five languages preloads the group its recipe needs, the
    /// recipe (or tool) exists, and the system prompt names it for that subject.
    /// A Russian prompt from the test data file (a string, or a list of strings).
    fn ru_all(key: &str) -> Vec<String> {
        let m: serde_json::Value = serde_json::from_str(include_str!("../tests/data/ru_prompts.json")).unwrap();
        match m[key].as_array() {
            Some(a) => a.iter().map(|x| x.as_str().unwrap().to_string()).collect(),
            None => vec![m[key].as_str().unwrap_or_else(|| panic!("no ru prompt {key}")).to_string()],
        }
    }

    fn ru(key: &str) -> String {
        ru_all(key).remove(0)
    }

    fn routes(briefs: [&str; 5], group: &str, target: &str, cue: &str) {
        for b in briefs {
            assert!(intent_groups(b).contains(group), "{b}: no {group}");
        }
        let known = recipe(target).is_some() || ddc_script::recipes::recipe(target).is_some() || catalog::find(target).is_some();
        assert!(known, "no recipe or tool {target}");
        let sys = include_str!("../data/system.md");
        assert!(sys.contains(cue) && sys.contains(target), "system prompt lacks {cue} -> {target}");
    }

    #[test]
    fn h04_stadium_brief_finds_its_recipe() {
        routes(
            [
                "A 40,000-seat football stadium with a cantilevered roof ring",
                "Ein Fußballstadion für 40 000 Zuschauer mit Kragdach",
                "Un estadio de fútbol de 40 000 asientos con cubierta en voladizo",
                ru("stadium").as_str(),
                "一座四万座的足球体育场，悬挑钢桁架屋顶",
            ],
            "scripts",
            "cantilever_ring",
            "cantilever trusses round an opening",
        );
    }

    #[test]
    fn h08_metro_station_brief_finds_its_recipe() {
        let _on = generator_tools_scope(true);
        routes(
            [
                "Underground metro station 18 m below ground",
                "Eine U-Bahn-Station 18 m unter der Erde",
                "Una estación de metro subterránea a 18 m",
                ru("metro").as_str(),
                "地下18米的地铁车站",
            ],
            "station",
            "plan_station",
            "an underground box of levels",
        );
    }

    #[test]
    fn h10_arch_bridge_brief_finds_its_recipe() {
        routes(
            [
                "Pedestrian bridge over a river, 90 m steel arch with hangers",
                "Eine Fußgängerbrücke mit 90 m Stahlbogen",
                "Un puente peatonal con arco de acero de 90 m",
                ru("bridge").as_str(),
                "跨河人行拱桥，主跨90米",
            ],
            "scripts",
            "arch_span",
            "a deck hung from tied arches",
        );
    }

    #[test]
    fn res_help_of_a_group_lists_its_tools() {
        let mut loaded = BTreeSet::new();
        let mut ask = |topic: &str, mode| meta_call(HELP, Some(&json!({"topic": topic})), mode, true, &mut loaded);
        for topic in ["steel", " Steel "] {
            let r = ask(topic, Mode::Propose);
            assert!(!r.is_error && r.text.contains("connect_members") && r.text.contains("load_tools"), "{}", r.text);
        }
        // a chat that may only read is not told of the tools it cannot call
        assert!(!ask("steel", Mode::ReadOnly).text.contains("connect_members"));
        assert!(ask("zzqx", Mode::Propose).is_error);
        // every group answers, unless a tool, note or recipe has that name
        for g in active_groups() {
            assert!(!ask(&g.name, Mode::Propose).is_error, "{}", g.name);
        }
        assert!(ask("connect_members", Mode::Propose).text.contains("\"input\""));
        assert!(loaded.is_empty(), "help loads nothing");
    }

    #[test]
    fn h11_lattice_tower_joints_brief_finds_its_recipe() {
        routes(
            [
                "A riveted wrought-iron lattice tower 300 m tall with bolted joints",
                "Ein genieteter Gitterturm aus Stahl, 300 m hoch",
                "Una torre de celosía de acero de 300 m",
                ru("tower").as_str(),
                "一座300米高的钢结构格构铁塔",
            ],
            "steel",
            "lattice_frame",
            "An open steel lattice on legs",
        );
    }

    #[test]
    fn h14_tower_platform_brief_finds_its_recipe() {
        let r = recipe("lattice_frame").unwrap();
        assert!(r.contains("One more platform on a built tower") && r.contains("never rerun the generator"), "{r}");
        routes(
            [
                "Add one more viewing platform at 200 m on the lattice tower",
                "Eine weitere Plattform auf 200 m am Gitterturm",
                "Otra plataforma a 200 m en la torre de celosía",
                ru("tower_platform").as_str(),
                "在格构铁塔200米处再加一个观景平台",
            ],
            "scripts",
            "lattice_frame",
            "An open steel lattice on legs",
        );
    }

    #[test]
    fn h16_hangar_brief_finds_its_recipe() {
        routes(
            [
                "Aircraft maintenance hangar 100 by 80 m, space frame roof",
                "Ein Flugzeughangar 100 x 80 m mit Raumfachwerk",
                "Un hangar de aviones de 100 por 80 m con malla espacial",
                ru("hangar").as_str(),
                "100×80米飞机维修机库，网架屋顶",
            ],
            "scripts",
            "long_span_roof",
            "plane trusses over a clear span",
        );
    }

    /// A transmission pylon asked for in any of the three languages finds the power_line service.
    #[test]
    fn the_tower_recipe_names_the_power_line_pylon_in_every_language() {
        let r = recipe("lattice_frame").unwrap();
        for w in [ru("pylon").as_str(), "power pylon", "Strommast", "\"service\": \"power_line\""] {
            assert!(r.contains(w), "recipe lacks {w}");
        }
        let g = ddc_gen::registry().iter().find(|g| g.id() == "steel_frame").expect("steel_frame generator");
        assert!(g.params().iter().any(|d| d.name == "service"), "steel_frame has no service param");
    }

    #[test]
    fn every_catalog_tool_is_core_or_in_exactly_one_group() {
        let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
        for t in core().iter().chain(groups().iter().flat_map(|g| &g.tools)) {
            *seen.entry(t.as_str()).or_insert(0) += 1;
        }
        for s in catalog::catalog() {
            assert_eq!(seen.remove(s.name), Some(1), "{}", s.name);
        }
        assert!(seen.is_empty(), "not in the catalog: {seen:?}");
        for k in data().short.keys() {
            assert!(catalog::find(k).is_some(), "short for unknown {k}");
        }
        assert!(groups().len() >= 8 && data().recipes.len() >= 6);
    }

    #[test]
    fn the_chat_sends_far_less_than_the_catalog_and_keeps_the_core() {
        let _on = generator_tools_scope(true);
        let full = catalog::schemas(Mode::Propose, true);
        let before = tokens_est(&full);
        let core = chat_schemas(Mode::Propose, true, &BTreeSet::new());
        let after = tokens_est(&core);
        let all: BTreeSet<String> = groups().iter().map(|g| g.name.clone()).collect();
        let every = chat_schemas(Mode::Propose, true, &all);
        let everything = tokens_est(&every);
        let gp = core.iter().find(|t| t.name == "generate_project").map(|t| tokens_est(std::slice::from_ref(t)));
        eprintln!(
            "tool schemas: catalog {} tools ~{before} tokens; chat core {} tools ~{after}; \
             all groups {} tools ~{everything}; generate_project ~{gp:?}",
            full.len(),
            core.len(),
            every.len()
        );
        let mut per: Vec<(u64, &str)> =
            core.iter().map(|t| (tokens_est(std::slice::from_ref(t)), t.name.as_str())).collect();
        per.sort_by(|a, b| b.cmp(a));
        eprintln!("core by size: {per:?}");
        // Estimated 7759 after the schema trims (was 9814), limit with 2 % room; target 8000,
        // only lower.
        assert!(after <= 7_920, "core {after} tokens");
        assert!(everything < before, "{everything} >= {before}");
        assert_eq!(every.len(), full.len() + 2);
        // a loaded group only appends: the cached prefix of the core stays byte for byte
        let names = |v: &[ToolSchema]| v.iter().map(|t| t.name.clone()).collect::<Vec<_>>();
        let data: BTreeSet<String> = ["data".to_string()].into();
        let with = chat_schemas(Mode::Propose, true, &data);
        assert_eq!(names(&with[..core.len()]), names(&core));
        assert!(with.len() > core.len());
        for t in ["generate_project", "revise_project", "create_geometry", "query_elements"] {
            assert!(core.iter().any(|x| x.name == t), "{t}");
        }
        assert!(core.iter().all(|t| t.name != "move_elements" && t.name != "deliver_project"));
        let ro = chat_schemas(Mode::ReadOnly, true, &all);
        assert!(ro.iter().all(|t| t.name != "generate_project"));
    }

    #[test]
    fn the_chat_wire_does_not_repeat_closed_objects() {
        let all: BTreeSet<String> = groups().iter().map(|g| g.name.clone()).collect();
        let _on = generator_tools_scope(true);
        for t in chat_schemas(Mode::Propose, true, &all) {
            if t.name == LOAD_TOOLS || t.name == HELP {
                continue;
            }
            let text = t.input_schema.to_string();
            for k in ["additionalProperties", "maxLength", "maxItems", "minItems"] {
                assert!(!text.contains(k), "{} {k}", t.name);
            }
        }
        // the catalog itself still closes every object and validates the call
        let spec = catalog::find("create_elements").unwrap();
        let e = catalog::validate(spec, &json!({"bogus": 1})).unwrap_err();
        assert!(e.contains("unknown field bogus"), "{e}");
    }

    /// What the chat description of a tool leaves out is still in `help <tool>`.
    #[test]
    fn the_long_tool_texts_moved_out_of_the_chat_are_in_help() {
        let mut loaded = BTreeSet::new();
        let mut ask = |t: &str| meta_call(HELP, Some(&json!({"topic": t})), Mode::Propose, true, &mut loaded).text;
        let gp = ask("generate_project");
        for hint in [
            "guest rooms, reception, restaurant",
            "tower_podium",
            "Setback and cantilever step a bar",
            "Data centre: tag rooms data_hall",
            "help equipment_fitout",
        ] {
            assert!(gp.contains(hint), "generate_project: {hint}");
        }
        let cg = ask("create_geometry");
        for hint in ["{by: network", "planarize: rounds", "{shape: hypar", "kind: roof|slab", "keep_tool"] {
            assert!(cg.contains(hint), "create_geometry: {hint}");
        }
        for (tool, pointer) in [("generate_project", "help generate_project"), ("create_geometry", "help create_geometry")] {
            let w = wire(catalog::find(tool).unwrap()).description;
            assert!(w.contains(pointer), "{tool}: {w}");
            assert!(w.len() < catalog::find(tool).unwrap().summary.len() / 2, "{tool} still long");
        }
    }

    /// A shortened parameter exists, is shorter than the catalog's text, and a bare one keeps every
    /// field with its type and names it; `help <tool>` gives the whole schema and the limits.
    #[test]
    fn the_shortened_parameters_lose_no_field_and_help_has_them_whole() {
        let d = data();
        for k in &d.bare {
            assert!(d.params.contains_key(k), "{k} is bare without a text");
        }
        for (at, text) in &d.params {
            let (tool, field) = at.split_once('.').unwrap();
            let s = catalog::find(tool).unwrap_or_else(|| panic!("no tool {tool}"));
            let full = (s.input)().to_json();
            let x = &full["properties"][field];
            assert!(x.is_object(), "no parameter {at}");
            assert!(text.len() < x.to_string().len(), "{at} is not shorter");
            if d.bare.contains(at) {
                let chat = wire(s).input_schema;
                let sent = &chat["properties"][field]["properties"];
                let words: BTreeSet<&str> = text.split(|c: char| !c.is_alphanumeric() && c != '_').collect();
                for (f, whole) in x["properties"].as_object().unwrap() {
                    assert!(words.contains(f.as_str()), "{at} does not name {f}");
                    for k in ["type", "enum", "oneOf"] {
                        let lost = whole.get(k).is_some() && sent[f].get(k).is_none() && !(k == "type" && sent[f].get("enum").is_some());
                        assert!(!lost, "{at}.{f} lost its {k}");
                    }
                }
            }
        }
        for tool in &d.quiet_limits {
            let s = catalog::find(tool).unwrap_or_else(|| panic!("no tool {tool}"));
            let limits = crate::limits::describe(tool);
            assert!(!limits.is_empty() && !wire(s).description.contains(limits.trim()), "{tool}");
            let r = meta_call(HELP, Some(&json!({"topic": tool})), Mode::Propose, true, &mut BTreeSet::new());
            assert!(r.text.contains(limits.trim()), "help {tool}: {}", r.text);
        }
    }

    /// What the chat copy of a core tool or schema field no longer says is in `help`.
    #[test]
    fn the_texts_trimmed_from_the_core_schemas_are_in_help() {
        let mut loaded = BTreeSet::new();
        let mut ask = |t: &str| meta_call(HELP, Some(&json!({"topic": t})), Mode::Propose, true, &mut loaded).text;
        let notes = ask("field_notes");
        for hint in [
            "not a position in this list",
            "from create_level too, before Apply",
            "a longer one may be cut off",
            "a minus needs a unit or %",
            "named in `skipped`",
            "x east, z up",
            "shape: chs",
            "draws no terrain",
            "toposolid",
            "washing machine, dishwasher, cooker",
            "Ventilation is automatic",
            "exactly one of filter text",
            "a bare level=3 is the third level by elevation",
            "brief_check says which were built",
            "lock it after the draft",
            "norms_programme gives one",
            "ends vertical",
            "roof.vault_*",
            "passenger traffic",
            "building height rule",
            "a list such as rooms is replaced whole",
            "and the ones they cleared",
            "in_frame",
            "pixel cap",
            "the IFC storeys follow the sum of the heights below",
        ] {
            assert!(notes.contains(hint), "field_notes: {hint}");
        }
        for (tool, phrase) in [
            ("revise_project", "gets a new item that changes, adds and deletes only what differs"),
            ("norms_programme", "allowed kinds"),
            ("view_snapshot", "taken offscreen"),
            ("render_plan", "Capped in pixels"),
            ("run_checks", "it is not proof of code compliance"),
            ("render_3d", "(not the screen)"),
            ("mark_checkpoint", "as it stands now"),
            ("replan_items", "off the plan"),
            ("get_reference", "in measured numbers"),
            ("list_materials", "is flagged on the plan"),
        ] {
            let full = ask(tool);
            assert!(full.contains(phrase), "{tool}: {phrase}");
            let s = catalog::find(tool).unwrap();
            // both carry the tool's limits; the chat text is the shorter one
            let long = crate::limits::with_limits(tool, s.summary);
            assert!(wire(s).description.len() < long.len(), "{tool} chat text is not shorter");
        }
        for tool in ["create_geometry", "create_elements", "update_elements", "generate_project"] {
            let w = wire(catalog::find(tool).unwrap());
            assert!(w.input_schema.to_string().contains("help field_notes"), "{tool}: no pointer to field_notes");
        }
        let data = group_of("clash");
        assert_eq!((data, group_of("norms_programme")), (Some("data"), Some("norms")));
        assert!(intent_groups("find the clashes between the beams").contains("data"));
    }

    /// Notes trimmed from the design schema stay reachable through help.
    #[test]
    fn the_design_notes_moved_out_of_the_schema_are_in_help() {
        let t = recipe("design_fields").expect("design_fields note");
        for hint in [
            "footprint only",
            "negative grows",
            "core stays put",
            "wings round corner halls",
            "first storey (ground 0)",
            "planters on flat and podium roofs",
            "roofed courtyard, floor on the ground slab",
            "plain bar only",
            "outline must be seen whole from one inner point",
            "bearing walls",
            "columns on every grid crossing",
            "concrete corridor spine",
            "default concrete",
            "default true",
            "default 3",
        ] {
            assert!(t.contains(hint), "{hint}");
        }
        assert!(topics().iter().any(|x| x.name == "design_fields"));
    }

    #[test]
    fn wire_text_drops_the_plan_prefix_and_the_repeated_notes() {
        let s = catalog::find("create_geometry").unwrap();
        let w = wire(s);
        assert!(w.description.starts_with("Create real geometry"), "{}", w.description);
        assert!(!w.description.contains("Draft only"));
        assert!(w.input_schema.to_string().contains("\"title\""));
        let m = wire(catalog::find("move_elements").unwrap()).input_schema;
        assert!(m["properties"]["title"].get("description").is_none(), "{m}");
        assert!(m["properties"]["target"].get("description").is_some(), "{m}");
        assert!(!m.to_string().contains("\"required\":[]"), "{m}");
        assert!(wire(catalog::find("run_script").unwrap()).description.contains("help run_script"));
    }

    #[test]
    fn a_building_request_loads_the_scene_group() {
        for text in [
            "Build a two-storey house with three bedrooms and a garage",
            "A four storey office building with a core and open floors",
            "Ein Einfamilienhaus mit zwei Geschossen und Satteldach",
            "Une maison de deux étages avec garage",
            "Una casa de dos plantas con garaje",
            ru("house").as_str(),
            "\u{4E24}\u{5C42}\u{7684}\u{4F4F}\u{5B85}\u{FF0C}\u{4E09}\u{4E2A}\u{5367}\u{5BA4}",
        ] {
            assert!(intent_groups(text).contains("scene"), "{text}: no scene");
        }
        assert!(!intent_groups("Move the door one metre to the left").contains("scene"));
    }

    #[test]
    fn subjects_load_their_groups_at_word_starts() {
        let _on = generator_tools_scope(true);
        let g = intent_groups("Route the supply DUCT to every fan coil");
        assert!(g.contains("mep"), "{g:?}");
        assert!(intent_groups("Remove the old note").is_empty());
        assert!(intent_groups(&ru("ducts")).contains("mep"));
        // the words are data in any script; an unspaced script matches inside a word
        assert!(intent_groups("\u{5730}\u{4E0B}\u{9244}\u{306E}\u{99C5}\u{3092}\u{8A2D}\u{8A08}").contains("station"), "ja");
        assert!(intent_groups("\u{0645}\u{062D}\u{0637}\u{0629} \u{0645}\u{062A}\u{0631}\u{0648}").contains("station"), "ar");
        // one prompt per language family: common trade words load their group
        for (lang, text, group) in [
            ("de", "Verlege den Luftkanal und die Heizung im Keller", "mep"),
            ("fr", "Trace la gaine de ventilation et la plomberie", "mep"),
            ("es", "Dibuja la tubería de la calefacción y las tomas de corriente", "mep"),
            ("pt", "Passe o duto de ar condicionado e a tubulação", "mep"),
            ("tr", "Havalandırma kanalı ve ısıtma borusu ekle", "mep"),
            ("ja", "ダクトと配管をルーティングして", "mep"),
            ("zh", "布置风管和给排水管道", "mep"),
            ("ko", "덕트와 배관을 연결해줘", "mep"),
            ("ar", "أضف مجاري الهواء وأنابيب التدفئة", "mep"),
            ("hi", "डक्ट और पाइप जोड़ो", "mep"),
            ("de", "Erstelle den Bahnsteig der U-Bahnhof", "station"),
            ("es", "Diseña un andén de estación subterránea", "station"),
            ("ko", "지하철 승강장을 설계해줘", "station"),
            ("fr", "Dessine la chaufferie et la station de pompage", "plant"),
            ("tr", "Kazan dairesi ve pompa istasyonu tasarla", "plant"),
            ("pt", "Gere as pranchas do projeto executivo", "drawings"),
            ("zh", "导出施工图纸", "drawings"),
            ("hi", "सब दीवारों का रंग बदलो और हाइलाइट करो", "view"),
            ("ja", "壁を移動して回転", "modify"),
            ("de", "Stahlbau mit Schweißnähten", "steel"),
        ] {
            assert!(intent_groups(text).contains(group), "{lang}: {text}");
        }
        assert!(intent_groups("A 5-storey apartment section with a lift").is_empty());
        // furnishing and ceiling terminals reach place_fixtures, which lives in the mep group
        for text in [
            "Furnish a kitchen along the north wall of the house: a sink, a fridge and a cooker.",
            "Furnish the offices on level 2",
            "Put a meeting table for 8 in room 2.03",
            "Add diffusers and ceiling lights to this floor",
            "Möbliere das Büro",
        ] {
            assert!(intent_groups(text).contains("mep"), "{text}");
        }
        let s = intent_groups("Steel lattice tower with bolted connections");
        assert!(s.contains("steel") && s.contains("scripts"), "{s:?}");
    }

    /// The any-geometry briefs (scenarios G01-G30, four languages and Chinese) load `scripts`,
    /// where run_script and its blocks live; ordinary building briefs do not.
    #[test]
    fn freeform_briefs_load_the_script_group_in_four_languages() {
        let briefs = [
            "Build a spiral staircase between two floors, outer radius 1.5 m",
            "Baue eine Wendeltreppe zwischen zwei Geschossen",
            "Construye una escalera de caracol entre dos plantas",
            "Build a ribbed hemispherical dome, 24 m diameter",
            "Baue eine Rippenkuppel als Halbkugel mit 24 m Durchmesser",
            "Construye una cúpula nervada hemisférica",
            "Design a free-form timber gridshell canopy",
            "Entwirf ein Seilnetz-Dach über einem Platz",
            "Diseña una cubierta de red de cables sobre una plaza",
            "A hypar (hyperbolic paraboloid) concrete shell roof",
            "Mache einen verdrehten Büroturm mit 40 Geschossen",
            "Eine Halle mit Kreuzrippengewölben, sechs Joche",
            "Un puente de carretera de acero con arco superior",
            "Modelliere einen Esszimmerstuhl mit vier verjüngten Beinen",
            "Mache eine Stehlampe mit gebogenem Arm",
            "做一个落地灯：圆形底座直径30厘米",
            "建造一座五层塔：每层都有出挑很远的向上翘起的屋檐",
            "Una escultura creada barriendo un perfil triangular redondeado",
            "Ein Hanggrundstück mit Betonstützmauern bis 2.5 m",
            "Un puente de tuberías de acero de 60 m de longitud",
            "A parametric vertical-fin facade, fins 600 mm apart",
            "A tree-like canopy, one trunk branching recursively in 4 generations",
            "Ein Stamm verzweigt sich rekursiv in 4 Generationen",
            "设计一座艺术博物馆，外壳是流线型的双向曲面，像波浪一样，外墙和屋顶都没有直线",
            "A football stadium bowl: pitch 105 x 68 m",
            "Eine Fußballstadion-Schüssel mit Dachring",
            "Un anfiteatro semicircular al aire libre",
            "A geodesic sphere of 30 m diameter, frequency 4",
            "Una esfera geodésica de 30 m de diámetro",
            "A pavilion shaped as a Mobius band",
            "Ein Pavillon in Form eines Möbiusbandes",
            "Un aerogenerador con tres palas de 50 m",
            "Ein Riesenrad mit 50 m Durchmesser",
            "Ein Hochspannungsmast 45 m hoch",
            "A six-level car park with a double helical ramp",
            "Parkhaus mit doppelter Wendelrampe",
            "An organic blob-shaped art museum, double-curved envelope",
            "A parabolic dish antenna 18 m across as a steel gridshell",
            "Eine Parabolantenne mit 18 m Durchmesser als Stahl-Gitterschale",
            "Una antena parabólica de 18 m de diámetro como malla de acero",
        ];
        for b in briefs {
            assert!(intent_groups(b).contains("scripts"), "{b}");
        }
        for b in ru_all("scripts") {
            assert!(intent_groups(&b).contains("scripts"), "{b}");
        }
        assert!(!intent_groups("A 5-storey apartment building with two lifts").contains("scripts"));
        assert!(!intent_groups(&ru("apartment9")).contains("scripts"));
    }

    #[test]
    fn a_stadium_roof_ring_on_masts_loads_the_generators_in_every_language() {
        for b in [
            "A bowl with tribunes and a roof ring on masts",
            ru("stadium_ring").as_str(),
            "Ein Stadion mit Dachring auf Masten",
            "Un estadio con anillo de cubierta sobre mástiles",
        ] {
            assert!(intent_groups(b).contains("scripts"), "{b}");
        }
        assert!(groups().iter().any(|g| g.name == "scripts" && g.tools.iter().any(|t| t == "run_generator")));
        let r = meta_call(HELP, Some(&json!({"topic": "raked_tiers"})), Mode::Propose, true, &mut BTreeSet::new());
        assert!(!r.is_error && r.text.contains("stadium_ring"), "{}", r.text);
    }

    #[test]
    fn load_tools_by_name_answers_a_core_tool_and_names_a_near_one() {
        // UQ rename_upper: tools [update_elements] and [update_level] were refused
        let mut loaded = BTreeSet::new();
        let r = meta_call(LOAD_TOOLS, Some(&json!({"tools": ["update_elements"]})), Mode::Propose, true, &mut loaded);
        assert!(!r.is_error && r.text.contains("offered_already"), "{}", r.text);
        let r = meta_call(LOAD_TOOLS, Some(&json!({"tools": ["edit_levl"]})), Mode::Propose, true, &mut loaded);
        assert!(r.is_error && r.text.contains("did you mean edit_level"), "{}", r.text);
    }

    #[test]
    fn an_unknown_group_names_the_nearest_groups_or_the_owning_group() {
        let mut loaded = BTreeSet::new();
        let ask = |g: &str, loaded: &mut BTreeSet<String>| meta_call(LOAD_TOOLS, Some(&json!({"groups": [g]})), Mode::Propose, true, loaded);
        let known: Vec<String> = bulk_groups().iter().map(|g| g.name.clone()).collect();
        let r = ask("list_sheets", &mut loaded);
        assert!(r.is_error && r.text.split("groups: ").next().unwrap().contains("did you mean") && r.text.split("groups: ").next().unwrap().contains("drawings"), "{}", r.text);
        let r = ask("meps", &mut loaded);
        assert!(r.is_error && r.text.split("groups: ").next().unwrap().contains("did you mean mep"), "{}", r.text);
        let owned = known.iter().find_map(|g| bulk_groups().into_iter().find(|x| &x.name == g).and_then(|x| x.tools.first().cloned()).map(|t| (g.clone(), t)));
        let (g, t) = owned.expect("a group with a tool");
        let r = ask(&t, &mut loaded);
        assert!(r.is_error && r.text.contains(&format!("in group '{g}'")), "{}", r.text);
        let r = ask("zzzzzz", &mut loaded);
        assert!(r.is_error && r.text.contains("groups: ") && !r.text.contains("did you mean"), "{}", r.text);
        assert!(loaded.is_empty());
    }

    #[test]
    fn load_tools_and_help_answer_from_the_catalog() {
        let mut loaded = BTreeSet::new();
        let a = json!({"groups": ["mep", "steel"]});
        let r = meta_call(LOAD_TOOLS, Some(&a), Mode::Propose, true, &mut loaded);
        assert!(!r.is_error, "{}", r.text);
        assert!(r.text.contains("route_mep") && r.text.contains("connect_members"), "{}", r.text);
        assert!(loaded.contains("mep") && loaded.contains("steel"));
        let r = meta_call(LOAD_TOOLS, Some(&json!({"groups": ["pipes"]})), Mode::Propose, true, &mut loaded);
        assert!(r.is_error && r.text.contains("known"), "{}", r.text);
        let r = meta_call(HELP, Some(&json!({"topic": "run_script"})), Mode::Propose, true, &mut loaded);
        assert!(r.text.contains("pattern_radial") && r.text.contains("scripts"), "{}", r.text);
        let r = meta_call(HELP, Some(&json!({"topic": "atrium"})), Mode::Propose, true, &mut loaded);
        assert!(!r.is_error && r.text.contains("void"), "{}", r.text);
        let r = meta_call(HELP, None, Mode::Propose, true, &mut loaded);
        assert!(r.is_error);
    }

    #[test]
    fn help_finds_every_script_recipe_block_and_generator_in_any_wording() {
        let _on = generator_tools_scope(true);
        let mut loaded = BTreeSet::new();
        let mut ask = |t: &str| meta_call(HELP, Some(&json!({"topic": t})), Mode::Propose, true, &mut loaded);
        for (topic, kind) in [("long_span_roof", "truss_hall"), ("arch_span", "arch_bridge"), ("cantilever_ring", "cantilever_ring")] {
            let r = ask(topic);
            assert!(!r.is_error && r.text.contains(kind), "{topic}: {}", r.text);
        }
        for (name, _) in ddc_script::recipes::RECIPES {
            let r = ask(name);
            assert!(!r.is_error && r.text.contains("\"script\""), "{name}: {}", r.text);
        }
        let hall = ask("long_span_roof").text;
        for w in ["outfit", "roof", "sliding door", "crane runway", "rooms"] {
            assert!(hall.contains(w), "the hangar recipe names the {w}");
        }
        let bridge = ask("arch_span").text;
        assert!(bridge.contains("deck_freq_hz"), "the bridge recipe names the vibration metrics");
        let r = ask("arches_and_vaults");
        assert!(r.text.contains("param(\\\"length\\\""), "params are listed: {}", r.text);
        for b in ["tower", "arch", "bridge", "space_frame", "run_script space_frame", "Space Frame", "surf.dome"] {
            let r = ask(b);
            assert!(!r.is_error && r.text.contains("script block"), "{b}: {}", r.text);
        }
        for g in ddc_gen::registry() {
            let r = ask(g.id());
            assert!(!r.is_error && r.text.contains("\"generator\""), "{}: {}", g.id(), r.text);
        }
        assert!(!ask("run_script").is_error);
        // a miss lists everything with summaries and names the near ones
        let miss = ask("qwerty flange");
        assert!(miss.is_error && miss.text.contains("tiered_frame") && miss.text.contains("arches_and_vaults"), "{}", miss.text);
        let all = ask("all");
        assert!(!all.is_error && all.text.contains("long_span_grid") && all.text.contains("typical_floor"), "{}", all.text);
        // topics are techniques: no help topic is a named object
        for gone in ["lattice_tower", "stadium_ring", "stadium_bowl", "metro_station", "pagoda_tiers", "tied_arch_bridge", "ferris_wheel"] {
            assert!(!all.text.contains(&format!("{gone} [")), "{gone} is still a topic");
        }
    }

    #[test]
    fn the_help_tool_names_what_the_script_crate_and_the_registry_hold() {
        let _on = generator_tools_scope(true);
        let d = help_schema().description;
        for (name, _) in ddc_script::recipes::RECIPES {
            assert!(d.contains(name), "{name} missing from the help description");
        }
        for g in ddc_gen::registry() {
            assert!(d.contains(g.id()), "{}", g.id());
        }
        for b in ["tower", "space_frame", "bridge", "arch"] {
            assert!(d.contains(b), "{b}");
        }
    }

    #[test]
    fn a_note_naming_tools_that_are_off_says_so_and_what_to_build_with() {
        let ask = || {
            let r = meta_call(HELP, Some(&json!({"topic": "lattice_frame"})), Mode::Propose, true, &mut BTreeSet::new());
            assert!(!r.is_error, "{}", r.text);
            serde_json::from_str::<J>(&r.text).unwrap()
        };
        let off = generator_tools_scope(false);
        let v = ask();
        assert!(v["off"].as_array().is_some_and(|a| a.iter().any(|x| x == "run_generator")), "{v}");
        let instead = v["instead"].as_str().unwrap_or_default();
        for t in ["author_scene", "run_script", "create_elements"] {
            assert!(instead.contains(t) && catalog::find(t).is_some_and(|s| tool_on(s.name)), "{t}: {v}");
        }
        drop(off);
        let _on = generator_tools_scope(true);
        let v = ask();
        assert!(v.get("off").is_none() && v.get("instead").is_none(), "{v}");
    }

    #[test]
    fn without_generators_the_prompt_builds_storeys_with_author_scene() {
        let sys = system_text(include_str!("../data/system.md"), false);
        let line = sys.lines().find(|l| l.contains("`author_scene`")).expect("the prompt never names author_scene");
        assert_eq!(group_of("author_scene"), Some("scene"));
        assert!(line.contains("`load_tools` scene"), "{line}");
        for t in ["author_scene", "create_elements", "copy_elements"] {
            assert!(catalog::find(t).is_some_and(|s| tool_on(s.name)), "{t}");
        }
    }

    #[test]
    fn building_requests_load_the_scene_group_while_generators_are_off() {
        let _off = generator_tools_scope(false);
        for (lang, text) in [
            ("en", "Build a two-storey house with three bedrooms"),
            ("en", "A 5-storey office building with a core"),
            ("de", "Entwirf ein Einfamilienhaus mit zwei Geschossen"),
            ("es", "Diseña una vivienda de dos plantas"),
            ("fr", "Dessine une maison sur deux étages"),
            ("pt", "Projete um sobrado de dois pavimentos"),
            ("ar", "صمم منزلا من طابقين"),
            ("ja", "2階建ての住宅を設計して"),
            ("zh", "设计一栋两层住宅"),
            ("ko", "2층짜리 주택을 설계해줘"),
            ("tr", "İki katlı bir müstakil ev tasarla"),
            ("hi", "दो मंजिला मकान बनाओ"),
        ] {
            assert!(intent_groups(text).contains("scene"), "{lang}: {text}");
        }
        assert!(intent_groups(&ru("apartment9")).contains("scene"), "ru");
        for text in ["Route the supply duct to every fan coil", "Remove the old note", "Find the clashes between the beams"] {
            assert!(!intent_groups(text).contains("scene"), "{text}");
        }
        let _on = generator_tools_scope(true);
        assert!(!intent_groups("Build a two-storey house").contains("scene"), "generate_project builds it then");
    }

    #[test]
    fn the_default_catalog_has_no_generator_tool_and_no_word_of_it() {
        assert!(!generator_tools());
        let all: BTreeSet<String> = active_groups().iter().map(|g| g.name.clone()).collect();
        let sent = chat_schemas(Mode::Propose, true, &all);
        for t in &sent {
            assert!(!GENERATOR_TOOLS.contains(&t.name.as_str()), "{}", t.name);
        }
        for g in ["block", "station", "plant", "delivery", "gen"] {
            assert!(active_groups().iter().all(|x| x.name != g), "{g}");
            assert!(!intent_groups("lock the grid rule and explain, deliver ifc").contains(g), "{g}");
        }
        let load = meta_call(LOAD_TOOLS, Some(&json!({"groups": ["gen"]})), Mode::Propose, true, &mut BTreeSet::new());
        assert!(load.is_error);
        let sys = system_text(include_str!("../data/system.md"), false);
        assert!(!sys.contains("generator") && !sys.contains("generate_project") && !sys.contains("{gen}"));
        let on = system_text(include_str!("../data/system.md"), true);
        assert!(on.contains("## Building briefs") && !on.contains("{nogen}"));
        let _on = generator_tools_scope(true);
        assert!(chat_schemas(Mode::Propose, true, &BTreeSet::new()).iter().any(|t| t.name == "generate_project"));
    }
}
