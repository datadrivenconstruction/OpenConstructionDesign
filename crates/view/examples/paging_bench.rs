// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
//! A generated model held whole against the same model paged, on one camera path:
//! `cargo run --release -p ddc-view --example paging_bench -- [million triangles] [budget MB]`.

use std::sync::Arc;

use ddc_render::synth::{path_bench, PathCost};
use ddc_view::glam::Vec3;
use ddc_view::*;

/// Bodies along a block's side, triangles of a body (a column of 50 sides).
const SIDE: u32 = 20;
const SIDES: u32 = 50;
const BLOCK_M: f32 = 64.0;
const FRAMES: u32 = 120;

/// Blocks of columns: per block a part of element boxes and, standing on it, the exact part.
struct Columns {
    blocks: u32,
}

impl Columns {
    fn new(millions: f64) -> Self {
        let per_block = (SIDE * SIDE * SIDES * 4) as f64;
        Self {
            blocks: (millions * 1e6 / per_block).ceil().max(1.0) as u32,
        }
    }

    fn corner(&self, b: u32) -> Vec3 {
        let row = (self.blocks as f32).sqrt().ceil() as u32;
        Vec3::new((b % row) as f32 * BLOCK_M, (b / row) as f32 * BLOCK_M, 0.0)
    }

    fn info_of(&self, id: u32) -> PartInfo {
        let (boxes, b) = (id < self.blocks, id % self.blocks);
        let min = self.corner(b);
        let bounds = Aabb {
            min,
            max: min + Vec3::new(BLOCK_M, BLOCK_M, 4.0),
        };
        let n = u64::from(SIDE * SIDE);
        let (triangles, vertices) = if boxes {
            (n * 12, n * 8)
        } else {
            (n * u64::from(SIDES * 4), n * u64::from(SIDES * 2 + 2))
        };
        PartInfo {
            id: PartId(id),
            bounds,
            elements: SIDE * SIDE,
            triangles,
            vertices,
            bytes: (triangles + vertices) * 12,
            stamp: 1,
            error: if boxes { 1.0 } else { 0.0 },
            overview: boxes,
            stand_in: (!boxes).then(|| PartId(b)),
            ..PartInfo::default()
        }
    }

    fn meshes(&self, id: u32) -> Vec<Arc<SceneMesh>> {
        let (boxes, b) = (id < self.blocks, id % self.blocks);
        let sides = if boxes { 4 } else { SIDES };
        let at = self.corner(b);
        (0..SIDE * SIDE)
            .map(|i| {
                let c = at
                    + Vec3::new(
                        (i % SIDE) as f32 * 3.0 + 1.0,
                        (i / SIDE) as f32 * 3.0 + 1.0,
                        0.0,
                    );
                Arc::new(column(c, sides, b * SIDE * SIDE + i + 1))
            })
            .collect()
    }
}

/// Heights differ by element, so that no two bodies of a block are equal.
fn column(c: Vec3, sides: u32, element: u32) -> SceneMesh {
    let h = 2.0 + (element % 997) as f32 * 0.002;
    let mut positions = vec![[c.x, c.y, 0.0], [c.x, c.y, h]];
    let mut triangles = vec![];
    for k in 0..sides {
        let a = k as f32 / sides as f32 * std::f32::consts::TAU;
        let (s, co) = a.sin_cos();
        positions.push([c.x + co * 0.4, c.y + s * 0.4, 0.0]);
        positions.push([c.x + co * 0.4, c.y + s * 0.4, h]);
        let (i, j) = (2 + 2 * k, 2 + 2 * ((k + 1) % sides));
        triangles.extend([
            [i, j, j + 1],
            [i, j + 1, i + 1],
            [0, j, i],
            [1, i + 1, j + 1],
        ]);
    }
    SceneMesh {
        element,
        tag: 0,
        positions,
        triangles,
    }
}

impl SceneSource for Columns {
    fn info(&self) -> Result<SourceInfo, SourceError> {
        let mut all = Aabb::EMPTY;
        (0..self.blocks).for_each(|b| all.union(&self.info_of(b).bounds));
        Ok(SourceInfo {
            origin: [0.0; 3],
            bounds: all,
            elements: u64::from(self.blocks * SIDE * SIDE),
        })
    }

    fn parts(&self) -> Result<Vec<PartInfo>, SourceError> {
        Ok((0..2 * self.blocks).map(|i| self.info_of(i)).collect())
    }

    fn load(
        &self,
        wants: &[Want],
        budget: &Budget,
        sink: &mut dyn FnMut(PartId, Result<Part, SourceError>),
    ) {
        for w in wants {
            let info = self.info_of(w.part.0);
            let part = if w.cancel.is_cancelled() {
                Err(SourceError::Cancelled)
            } else {
                match budget.try_hold(info.bytes) {
                    Some(held) => Ok(Part {
                        stamp: 1,
                        meshes: self.meshes(w.part.0),
                        held,
                        ..Part::default()
                    }),
                    None => Err(SourceError::OverBudget {
                        need: info.bytes,
                        free: budget.limit() - budget.used(),
                    }),
                }
            };
            sink(w.part, part);
        }
    }

    fn parts_of(&self, element: ElementId) -> Result<Vec<PartId>, SourceError> {
        Ok(vec![PartId(
            self.blocks + (element.max(1) - 1) / (SIDE * SIDE),
        )])
    }
}

fn whole(source: &Columns, frames: u32) -> Result<(PathCost, u64), String> {
    let (mut given, mut bytes) = (false, 0);
    let cost = path_bench((1920, 1080), frames, |_, _, _| {
        (!std::mem::replace(&mut given, true)).then(|| {
            let parts = source.blocks..2 * source.blocks;
            bytes = parts.clone().map(|i| source.info_of(i).bytes).sum();
            Scene::shared(parts.flat_map(|i| source.meshes(i)).collect())
        })
    })?;
    Ok((cost, bytes))
}

fn paged(source: Arc<Columns>, budget: u64, frames: u32) -> Result<(PathCost, u64), String> {
    let mut pager = Pager::new(source.parts().map_err(|e| e.to_string())?, budget);
    let loader = Loader::new(source, budget);
    let (mut first, mut peak) = (true, 0);
    let cost = path_bench((1920, 1080), frames, |view_proj, eye, size_px| {
        let view = PagingView {
            view_proj,
            eye,
            size_px,
            tolerance_px: 2.0,
            hidden: None,
        };
        loader.pump(&mut pager);
        let plan = pager.plan(&view, &[]);
        loader.ask(plan.wants);
        // the first picture is the overview: the one thing worth waiting for
        let mut changed = plan.changed;
        while first && pager.drawn().next().is_none() {
            std::thread::sleep(std::time::Duration::from_millis(1));
            if loader.pump(&mut pager) > 0 {
                let p = pager.plan(&view, &[]);
                loader.ask(p.wants);
                changed |= p.changed;
            }
        }
        peak = peak.max(pager.resident_bytes());
        (std::mem::replace(&mut first, false) || changed).then(|| pager.scene())
    })?;
    Ok((cost, peak))
}

fn line(name: &str, millions: f64, r: &(PathCost, u64)) -> String {
    let (c, ram) = r;
    format!(
        "{name} {millions} M: ram {} MB, gpu {} MB, draws {}, triangles {}, cpu {:.1} ms, frame {:.1} ms, first picture {:.0} ms",
        ram >> 20,
        c.gpu_bytes >> 20,
        c.draws,
        c.triangles,
        c.cpu_p50_ms,
        c.frame_p50_ms,
        c.first_picture_ms
    )
}

fn run(millions: f64, budget: u64, frames: u32) -> Result<[(PathCost, u64); 2], String> {
    let source = Arc::new(Columns::new(millions));
    let after = paged(source.clone(), budget, frames)?;
    println!("{}", line("paged", millions, &after));
    let before = whole(&source, frames)?;
    println!("{}", line("whole", millions, &before));
    Ok([before, after])
}

fn main() {
    let mut args = std::env::args().skip(1);
    let millions = args.next().and_then(|a| a.parse().ok()).unwrap_or(1.0);
    let budget = args
        .next()
        .and_then(|a| a.parse::<u64>().ok())
        .unwrap_or(1024)
        << 20;
    if let Err(e) = run(millions, budget, FRAMES) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_paged_model_takes_less_than_a_whole_one() {
        // no adapter: nothing to measure
        let Ok([whole, paged]) = run(1.0, 24 << 20, 8) else {
            return;
        };
        assert!(whole.0.triangles > 0 && paged.0.triangles > 0);
        assert!(paged.1 < whole.1, "{} B against {} B", paged.1, whole.1);
    }
}
