// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Hostile arguments against the whole command registry: no network, no model. A bad call
//! comes back as a coded error; it never panics and never reaches the host.

use ddc_ai::registry::{self, Caller, ErrorCode};
use ddc_ai::{catalog::Tier, CallCx, CancelToken, Mode, ToolHost, ToolOutcome};
use serde_json::{json, Map, Value as J};

/// Counts what reaches it; a hostile call must add nothing.
#[derive(Default)]
struct Host(Vec<String>);

impl ToolHost for Host {
    fn call(&mut self, name: &str, _args: &J, _cx: &CallCx<'_>) -> ToolOutcome {
        self.0.push(name.to_string());
        ToolOutcome::ok("{\"untrusted\":\"data\"}")
    }
}

fn hostile_values() -> Vec<J> {
    let long = "x".repeat(300_000);
    let mut v = vec![
        json!(null),
        json!(f64::NAN),
        json!(f64::INFINITY),
        json!(f64::NEG_INFINITY),
        json!(-1),
        json!(-1.5),
        json!(0),
        json!(1e308),
        json!(-1e308),
        json!(i64::MAX),
        json!(i64::MIN),
        json!(u64::MAX),
        json!(""),
        json!(" "),
        json!("\u{0}\u{202e}\n"),
        json!(long),
        json!(true),
        json!([]),
        json!({}),
        json!([[], [[]], {}]),
        json!({"a": {"b": {"c": 1}}}),
        json!("1,5"),
        json!("NaN"),
    ];
    v.push(J::Array(vec![json!(1); 20_000]));
    v
}

fn args_of(key: &str, value: J) -> J {
    let mut m = Map::new();
    m.insert(key.to_string(), value);
    J::Object(m)
}

#[test]
fn hostile_arguments_never_panic_or_reach_the_host() {
    let values = hostile_values();
    let cancel = CancelToken::new();
    let cx = CallCx {
        mode: Mode::Propose,
        cancel: &cancel,
        actor: "test",
        lang: "en",
    };
    let mut host = Host::default();
    let mut rejected = 0usize;
    for c in registry::commands() {
        let id = c.id();
        let props: Vec<String> = c.input_schema()["properties"]
            .as_object()
            .map(|p| p.keys().cloned().collect())
            .unwrap_or_default();
        let mut cases: Vec<J> = values.clone();
        // the whole argument object hostile, and a hostile value in each named field
        for v in &values {
            for p in &props {
                cases.push(args_of(p, v.clone()));
            }
            cases.push(args_of("zzz_extra_key", v.clone()));
        }
        for a in cases {
            let verdict = std::panic::catch_unwind(|| c.validate(&a));
            let verdict = verdict.unwrap_or_else(|_| panic!("{id}: validate panicked"));
            if let Err(e) = verdict {
                rejected += 1;
                assert_eq!(e.code, ErrorCode::InvalidArgs, "{id}: {e:?}");
                assert!(!e.message.is_empty(), "{id}");
                // the message is bounded text, not an echo of the hostile value
                assert!(e.message.len() < 4_000, "{id}: {} bytes", e.message.len());
            }
            // through the gate and the one call path, as every caller meets it
            for caller in [Caller::Chat, Caller::Agent, Caller::Cli] {
                let r = std::panic::catch_unwind(|| {
                    registry::gate_as(id, &a, caller, Tier::T1Propose, true).map(|_| ())
                });
                let r = r.unwrap_or_else(|_| panic!("{id}: the gate panicked"));
                if let Err(e) = r {
                    assert!(!e.message.is_empty(), "{id}");
                }
            }
        }
        // an unknown key is refused and the host never hears of it
        let before = host.0.len();
        let out = registry::call_as(
            &mut host,
            id,
            &json!({"zzz_extra_key": 1}),
            &cx,
            true,
            Caller::Agent,
        );
        assert!(out.is_error, "{id}: {}", out.text);
        assert_eq!(
            host.0.len(),
            before,
            "{id}: a refused call reached the host"
        );
    }
    assert!(
        rejected > 1000,
        "the sweep hardly rejected anything: {rejected}"
    );
}

#[test]
fn a_misspelt_key_names_the_nearest_valid_one() {
    let mut checked = 0;
    for c in registry::commands() {
        let schema = c.input_schema();
        let Some(props) = schema["properties"].as_object() else {
            continue;
        };
        let Some(name) = props.keys().find(|k| k.len() >= 5) else {
            continue;
        };
        // drop one letter in the middle
        let mut typo = name.clone();
        typo.remove(2);
        if props.contains_key(&typo) {
            continue;
        }
        let e = c.validate(&args_of(&typo, json!(1))).expect_err(c.id());
        assert!(
            e.message.contains(&format!("did you mean {name}")),
            "{}: {}",
            c.id(),
            e.message
        );
        checked += 1;
    }
    assert!(checked > 20, "{checked}");
}

/// Draft 7 allowed `items` as an array of schemas; 2020-12 does not (it is `prefixItems`).
fn no_tuple_items(v: &J, at: &str, bad: &mut Vec<String>) {
    match v {
        J::Object(m) => {
            if let Some(i) = m.get("items") {
                if i.is_array() {
                    bad.push(format!("{at}/items"));
                }
            }
            for (k, x) in m {
                no_tuple_items(x, &format!("{at}/{k}"), bad);
            }
        }
        J::Array(a) => a
            .iter()
            .enumerate()
            .for_each(|(i, x)| no_tuple_items(x, &format!("{at}/{i}"), bad)),
        _ => {}
    }
}

#[test]
fn schemas_use_only_2020_12_items() {
    let mut bad = Vec::new();
    for c in registry::commands() {
        no_tuple_items(&c.input_schema(), c.id(), &mut bad);
        no_tuple_items(&c.result_schema(), c.id(), &mut bad);
    }
    assert!(bad.is_empty(), "array-form items (draft 7): {bad:?}");
}
