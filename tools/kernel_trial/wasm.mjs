// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// node wasm.mjs FILE FIRST END: the same lines as the native runner, from the browser build.
import { readFileSync, writeSync } from "node:fs";

const module = new WebAssembly.Module(readFileSync(process.argv[2]));
const foreign = WebAssembly.Module.imports(module);
if (foreign.length) throw new Error("unexpected imports: " + JSON.stringify(foreign));
let x = new WebAssembly.Instance(module).exports;
const n = x.case_count();
if (process.argv.length < 4) {
  console.log(n);
} else {
  const end = Math.min(n, Number(process.argv[4] ?? n));
  for (let i = Number(process.argv[3]); i < end; i++) {
    writeSync(1, `> ${i}\n`);
    const t = performance.now();
    let line;
    try {
      const len = x.case_run(i);
      line = Buffer.from(x.memory.buffer, x.line_ptr(), len).toString("utf8");
    } catch (e) {
      line = JSON.stringify({ i, out: "PANIC", why: String(e).slice(0, 200) });
      x = new WebAssembly.Instance(module).exports;
    }
    writeSync(1, line.replace(/}$/, `,"all_ms":${Math.round(performance.now() - t)}}`) + "\n");
  }
}
