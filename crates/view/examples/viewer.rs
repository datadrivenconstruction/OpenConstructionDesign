// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! Opens a Wavefront OBJ file, turns the view, selects, measures and cuts, without the editor.
//! `cargo run -p ddc-view --example viewer -- model.obj picture.ppm` (both arguments optional).

use std::error::Error;

use ddc_view::glam::Vec3;
use ddc_view::{
    Budget, Cancel, HalfSpace, MemorySource, Property, SceneMesh, SceneSource, Value, Viewer,
};

/// A 4 x 3 x 2 m block, faces wound outwards.
const BLOCK: &str = "o block
v 0 0 0\nv 4 0 0\nv 4 3 0\nv 0 3 0\nv 0 0 2\nv 4 0 2\nv 4 3 2\nv 0 3 2
f 1 4 3 2\nf 5 6 7 8\nf 1 2 6 5\nf 2 3 7 6\nf 3 4 8 7\nf 4 1 5 8";

/// One element per `o` or `g` of the file, z up.
fn read_obj(text: &str) -> (Vec<SceneMesh>, Vec<String>) {
    let mut points: Vec<[f32; 3]> = vec![];
    let (mut meshes, mut names) = (Vec::<SceneMesh>::new(), Vec::<String>::new());
    let mut name = String::from("object");
    let mut fresh = true;
    for line in text.lines() {
        let mut words = line.split_whitespace();
        match words.next() {
            Some("v") => {
                let mut c = words.map(|w| w.parse().unwrap_or(0.0));
                points.push(std::array::from_fn(|_| c.next().unwrap_or(0.0)));
            }
            Some("o" | "g") => {
                name = words.collect::<Vec<_>>().join(" ");
                fresh = true;
            }
            Some("f") => {
                if fresh {
                    meshes.push(SceneMesh {
                        element: names.len() as u32,
                        ..SceneMesh::default()
                    });
                    names.push(name.clone());
                    fresh = false;
                }
                // "7/1/2" is vertex 7; negative numbers count from the end
                let face: Vec<[f32; 3]> = words
                    .filter_map(|w| w.split('/').next()?.parse::<i64>().ok())
                    .filter_map(|i| {
                        let i = if i < 0 {
                            points.len() as i64 + i
                        } else {
                            i - 1
                        };
                        points.get(usize::try_from(i).ok()?).copied()
                    })
                    .collect();
                let Some(m) = meshes.last_mut() else { continue };
                let first = m.positions.len() as u32;
                m.positions.extend(&face);
                m.triangles
                    .extend((2..face.len() as u32).map(|k| [first, first + k - 1, first + k]));
            }
            _ => {}
        }
    }
    (meshes, names)
}

fn run(text: &str, picture: Option<&str>) -> Result<Viewer, Box<dyn Error>> {
    let (meshes, names) = read_obj(text);
    let mut source = MemorySource::new(meshes);
    for (element, name) in names.iter().enumerate() {
        let name = Property {
            group: "OBJ".into(),
            name: "name".into(),
            value: Value::Text(name.clone()),
        };
        source.set_properties(element as u32, vec![name]);
    }

    let cancel = Cancel::new();
    let (mut view, failed) =
        Viewer::open(&source, &Budget::new(1 << 30), &cancel, &mut |n, of| {
            println!("loading: {n} of {of} parts")
        })?;
    for (part, why) in failed {
        eprintln!("part {}: {why}", part.0);
    }

    let size = (800, 600);
    view.fit(4.0 / 3.0);
    view.camera.orbit(120.0, -40.0);

    view.select_at(400.0, 300.0, size, false, false);
    for &element in &view.selection {
        println!(
            "selected {element}: {:?}",
            source.properties(element, &cancel)?
        );
    }
    view.measure_at(400.0, 300.0, size);
    view.measure_at(430.0, 300.0, size);
    println!("measured {:.3} m", view.measure.total(None));

    // cut away the half towards +x
    let middle = source.info()?.bounds;
    view.cut.plane = HalfSpace::through((middle.min + middle.max) * 0.5, Vec3::X);
    println!("{} section fills", view.caps().len());

    if let Some(path) = picture {
        let image = view.picture(size)?;
        let mut ppm = format!("P6 {} {} 255\n", image.w, image.h).into_bytes();
        ppm.extend(image.rgba.chunks(4).flat_map(|p| &p[..3]));
        std::fs::write(path, ppm)?;
        println!("picture written to {path}");
    }
    Ok(view)
}

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let text = match args.first() {
        Some(path) => std::fs::read_to_string(path)?,
        None => BLOCK.into(),
    };
    run(&text, args.get(1).map(String::as_str))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_block_is_selected_measured_cut_hidden_and_shown() {
        let mut view = run(BLOCK, None).expect("runs");
        assert_eq!(view.selection, vec![0]);
        assert_eq!(view.measure.pts.len(), 2);
        assert!(view.measure.total(None) > 0.01);
        let fills = view.caps();
        assert_eq!(fills.len(), 1);
        assert!(fills[0].positions.iter().all(|p| (p[0] - 2.0).abs() < 1e-3));
        // nothing is picked in the part cut away
        let hit = view.pick(400.0, 300.0, (800, 600));
        assert!(hit.is_none_or(|h| h.point.x <= 2.001));
        view.color(&[0], Some([200, 0, 0]));
        assert_eq!(
            view.scene().meshes[0].tag,
            ddc_view::tag_rgb([200, 0, 0], false)
        );
        view.hide(&[0]);
        assert!(view.scene().meshes.is_empty() && view.selection.is_empty());
        assert!(view.pick(400.0, 300.0, (800, 600)).is_none());
        view.show_all();
        assert_eq!(view.scene().meshes.len(), 1);
    }
}
