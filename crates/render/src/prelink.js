// SPDX-License-Identifier: AGPL-3.0-only
// SPDX-FileCopyrightText: 2026 Artem Boiko / DataDrivenConstruction.io and OpenConstructionDesign Contributors
// Shader programs linked while the page goes on. wgpu asks for the link status right after the link, and on
// Direct3D that answer takes seconds. The first pass (`start`) only starts the links and answers for them; when
// `left` is 0, the second pass (`reuse`) hands out the linked programs instead of new ones.
const P = globalThis.WebGL2RenderingContext?.prototype;
const runs = [];
const own = {};

function patch(methods) {
  for (const k in methods) {
    own[k] = P[k];
    P[k] = methods[k];
  }
}

export function start() {
  if (!P) return;
  const list = [], text = new WeakMap(), of = new Map();
  runs.push(list);
  patch({
    createProgram() {
      const program = own.createProgram.call(this);
      if (program) {
        const one = { gl: this, program, src: [] };
        list.push(one);
        of.set(program, one);
      }
      return program;
    },
    shaderSource(shader, src) {
      text.set(shader, src);
      own.shaderSource.call(this, shader, src);
    },
    attachShader(program, shader) {
      of.get(program)?.src.push(text.get(shader));
      own.attachShader.call(this, program, shader);
    },
    deleteProgram(program) {
      if (!of.has(program)) own.deleteProgram.call(this, program);
    },
    getShaderParameter: () => true,
    getShaderInfoLog: () => "",
    getProgramParameter: () => true,
    getProgramInfoLog: () => "",
    getUniformBlockIndex: () => 0,
    uniformBlockBinding() {},
    getUniformLocation: () => null,
    uniform1i() {},
    useProgram() {},
  });
}

export function reuse(run) {
  if (!P) return;
  const saved = runs[run] ?? [], of = new Map(), text = new WeakMap();
  patch({
    createProgram() {
      const one = saved.shift();
      const program = one && one.gl === this ? one.program : own.createProgram.call(this);
      of.set(program, { src: one?.src ?? [], shaders: [] });
      return program;
    },
    shaderSource(shader, src) {
      text.set(shader, src);
    },
    compileShader() {},
    getShaderParameter: () => true,
    getShaderInfoLog: () => "",
    attachShader(program, shader) {
      of.get(program).shaders.push(shader);
    },
    linkProgram(program) {
      const { src, shaders } = of.get(program);
      if (src.length === shaders.length && shaders.every((s, i) => text.get(s) === src[i])) return;
      for (const s of this.getAttachedShaders(program) ?? []) this.detachShader(program, s);
      for (const s of shaders) {
        own.shaderSource.call(this, s, text.get(s));
        own.compileShader.call(this, s);
        own.attachShader.call(this, program, s);
      }
      own.linkProgram.call(this, program);
    },
  });
}

/** Ends a pass; the number of the last run. */
export function stop() {
  for (const k in own) {
    P[k] = own[k];
    delete own[k];
  }
  return runs.length - 1;
}

/** Drops what the second pass did not take. */
export function forget(run) {
  for (const { gl, program } of runs[run] ?? []) gl.deleteProgram(program);
  runs[run] = [];
}

/** Programs of the run that are not linked yet. */
export function left(run) {
  return (runs[run] ?? []).filter(({ gl, program }) => {
    const ext = gl.getExtension("KHR_parallel_shader_compile");
    return ext && !gl.isContextLost() && gl.getProgramParameter(program, ext.COMPLETION_STATUS_KHR) === false;
  }).length;
}

export function size(run) {
  return runs[run]?.length ?? 0;
}
