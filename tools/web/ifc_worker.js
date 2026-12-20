// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// IFC bytes → `.ddc` bytes off the page thread (share.js `ifcToDdc`); the page stops it with terminate().
import init, { IfcJob } from "./ddc_web_editor.js";

onmessage = async ({ data }) => {
  try {
    await init();
    const job = new IfcJob(data.bytes);
    const summary = JSON.parse(job.summary());
    postMessage({ phase: "building", summary });
    const ddc = job.build();
    job.free();
    postMessage({ phase: "done", ddc, summary }, [ddc.buffer]);
  } catch (e) {
    postMessage({ phase: "error", message: String(e?.message || e) });
  }
};
