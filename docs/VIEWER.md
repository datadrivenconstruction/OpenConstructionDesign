# Building on the viewer

`ddc-view` (`crates/view`) is the viewer without the editor: no UI toolkit, no model, no project
database. It hands out scenes that `ddc-render` draws. The editor shares its measuring, section
geometry and box-selection rules; `SceneSource`, `Viewer` and its picking are not yet used by the
editor.

## What it gives

| Need | Where |
|---|---|
| Geometry from any format | `SceneSource`: parts described before loading, priorities, per-part cancel, memory budget, per-part errors, element boxes, exact geometry, properties |
| Meshes already in memory | `MemorySource` |
| One view | `Viewer`: load, fit, pick, select, measure, cut, hide, isolate, colour, picture |
| Camera and navigation | `OrbitCamera`, `Ray`, `Pose`, `Transition`, `nav` |
| Measuring | `measure` (distance, angle, area, volume, radius), `chain` |
| Sections | `Clip`, `section` (box faces, plane at any angle), `caps` |

Coordinates are metres, z up, relative to `SourceInfo::origin`.

## Example

`crates/view/examples/viewer.rs` opens a Wavefront OBJ file, turns the view, selects, measures,
cuts and writes a picture:

    cargo run -p ddc-view --example viewer -- model.obj picture.ppm

Without a graphics card, or to draw with your own renderer, turn the `gpu` feature off
(`default-features = false`): everything except `Viewer::picture` and the example remains.

## What is public, and what we promise

- Public API is what `ddc-view` exports at its root and in its public modules, including the
  `ddc-render` types it re-exports. Everything else, in this crate or any other, may change at
  any time, as may any `#[doc(hidden)]` item.
- Until version 1.0 of the crate API, a release may change it. Every such change is listed in
  `CHANGELOG.md` under "Viewer API", with what to write instead.
- Where it can, a replaced item stays for one minor release, marked `#[deprecated]`.
- `SceneSource` gains new methods only with a default, so existing sources keep building.
- `SourceError` and `Value` may gain variants.
- Dependencies are taken from this repository at a release tag; the crates are not published to a
  registry.

The licence is that of the whole project: AGPL-3.0-only, or the commercial licence described in
`COMMERCIAL.md`.
