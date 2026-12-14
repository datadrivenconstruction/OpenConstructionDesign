//! throwaway: generator scenes + render every .ddc in DDC_SHOT_IN to PNGs in DDC_SHOT_OUT
mod e2e_ai_common;
mod e2e_common;
use ddc_app::editor::Editor;
use e2e_ai_common::*;
use serde_json::json;
use std::path::Path;

fn gen(name: &str, dir: &Path, t: serde_json::Value) {
    let mut ed = Editor::new_in_memory().unwrap();
    ed.reload().unwrap();
    let (mut s, p) = run(&mut ed, vec![t]);
    let r = tool_results(&p);
    assert!(r.iter().all(|x| !x.1), "{name}: {r:?}");
    apply_and_check(&mut s, &mut ed);
    ed.save_project_as(&dir.join(format!("{name}.ddc"))).unwrap();
}

#[test]
#[ignore]
fn shots() {
    let inp = std::env::var("DDC_SHOT_IN").unwrap();
    let out = std::env::var("DDC_SHOT_OUT").unwrap();
    let (inp, out) = (Path::new(&inp), Path::new(&out));
    std::fs::create_dir_all(out).unwrap();
    if std::env::var("DDC_SHOT_GEN").is_ok() {
        let g = inp.join("gen");
        std::fs::create_dir_all(&g).unwrap();
        gen("gen_house", &g, tool("generate_project", json!({"spec": {"typology": "house", "floors": 2, "lang": "en", "name": "House"}})));
        gen("gen_hall", &g, tool("run_generator", json!({"id": "steel_frame", "params": {"kind": "portal_frame", "span": 24, "height": 8, "bays": 6, "spacing": 6}, "variants": 1})));
    }
    let rs = ddc_app::gfx::candidates(None, false)
        .into_iter()
        .find_map(|p| ddc_app::shot::render_state(p).ok())
        .expect("no adapter");
    let mut files = vec![];
    for d in [inp.to_path_buf(), inp.join("gen")] {
        if let Ok(rd) = std::fs::read_dir(&d) {
            for e in rd.flatten() {
                let p = e.path();
                let n = p.file_name().unwrap().to_string_lossy().to_string();
                if n.ends_with(".ddc") && !n.contains("_base") && !n.contains(".prev") {
                    files.push(p);
                }
            }
        }
    }
    for f in files {
        let stem = f.file_stem().unwrap().to_string_lossy().to_string();
        let copy = std::env::temp_dir().join(format!("shot_{stem}.ddc"));
        std::fs::copy(&f, &copy).unwrap();
        let mut ed = Editor::new_in_memory().unwrap();
        ed.reload().unwrap();
        ed.open_project(&copy).unwrap();
        let png = out.join(format!("{stem}.png"));
        let argv: Vec<String> = ["ddc-app", "--file", "m.ddc", "--screenshot", png.to_str().unwrap(), "--view", "all"]
            .iter().map(|s| s.to_string()).collect();
        let fa = ddc_app::headless_file::parse(&argv).unwrap().unwrap();
        let n: i64 = ddc_app::headless_file::counts(&ed.model).iter().map(|c| c.1).sum();
        let loaded = ddc_app::headless_file::Loaded { ed, drawings: ddc_app::drawing::Drawings::new() };
        match ddc_app::report_shot::render(loaded, &fa, &rs, "shots".into()) {
            Ok(v) => {
                eprintln!("OK {stem} {}", v["png"]);
                let meta: serde_json::Value = std::fs::read_to_string(inp.join("meta.json")).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(json!({}));
                let sj = out.join("shots.json");
                let mut rows: Vec<serde_json::Value> = std::fs::read_to_string(&sj).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
                for p in v["png"].as_array().unwrap() {
                    let pth = Path::new(p.as_str().unwrap());
                    let name = pth.file_name().unwrap().to_string_lossy().to_string();
                    rows.retain(|r| r["file"] != json!(name));
                    let mut row = meta[&stem].clone();
                    if !row.is_object() { row = json!({}); }
                    row["file"] = json!(name);
                    row["elements_count"] = json!(n);
                    rows.push(row);
                }
                std::fs::write(&sj, serde_json::to_string_pretty(&rows).unwrap()).unwrap();
            }
            Err(e) => eprintln!("FAIL {stem} {e}"),
        }
    }
}
