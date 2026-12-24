# SPDX-License-Identifier: AGPL-3.0-or-later
"""Makes a measured bundle tell its render queue and its "Building 3D" line to the page: ab_patch.py ROOT"""
import pathlib
import re
import sys

EXTERN = """
#[cfg(target_arch = "wasm32")]
#[wasm_bindgen::prelude::wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = window, js_name = %s)]
    fn %s(%s);
}
"""


def patch(path, after, call, extern):
    text = path.read_text(encoding="utf-8")
    text, n = re.subn(after, lambda m: f'{m[0]}\n    #[cfg(target_arch = "wasm32")]\n    {call}', text, count=1)
    assert n == 1, f"{path}: no place for the probe"
    path.write_text(text + EXTERN % extern, encoding="utf-8", newline="\n")


root = pathlib.Path(sys.argv[1])
patch(root / "crates/render/src/perf.rs", r"pub fn publish\(s: FrameStats\) \{", "ab_queue(s.pending as u32);",
      ("__ddcq", "ab_queue", "pending: u32"))
viewport = root / "crates/app/src/viewport.rs"
if "fn paint_queue(" in viewport.read_text(encoding="utf-8"):
    # `total` is what the line is drawn from: under 20 nothing is painted
    patch(viewport, r"\*peak\n    \}\);", "ab_line(pending as u32, total as u32);", ("__ddcl", "ab_line", "pending: u32, total: u32"))
