// SPDX-License-Identifier: GPL-3.0-or-later
// The X7 Game 3D models (models/, copied from X7 Game's assets/models):
// OBJ + MTL in centimetres, Y up, front +Z, flat RGB565 colours, and the
// material "image" for the game's picture (with UVs and an
// "# image_aspect" line).

const RAW = import.meta.glob("../models/**/*.{obj,mtl,json}", {
  query: "?raw",
  import: "default",
  eager: true,
}) as Record<string, string>;

export interface Mesh {
  ntris: number;
  /** per triangle corner: position (3), colour 0..1 (3), uv (2), image flag (1) */
  pos: Float32Array;
  col: Float32Array;
  uv: Float32Array;
  img: Float32Array;
  /** the distinct vertices, for the camera fits */
  verts: Float32Array;
  bmin: [number, number, number];
  bmax: [number, number, number];
  aspect: number;
  /** the picture area's colour when there is no picture (0..1) */
  fallback: [number, number, number];
  gpu?: unknown;
}

export interface SystemModel {
  id: string;
  view: [number, number];
  console: Mesh;
  media: Mesh;
}

function hexColour(name: string): [number, number, number] | null {
  const m = /^c_([0-9a-fA-F]{6})$/.exec(name);
  if (!m) return null;
  const v = parseInt(m[1], 16);
  return [((v >> 16) & 255) / 255, ((v >> 8) & 255) / 255, (v & 255) / 255];
}

function parseMtl(text: string): Map<string, [number, number, number]> {
  const out = new Map<string, [number, number, number]>();
  let cur = "";
  for (const line of text.split(/\r?\n/)) {
    const t = line.trim().split(/\s+/);
    if (t[0] === "newmtl") cur = t[1];
    else if (t[0] === "Kd" && cur) out.set(cur, [Number(t[1]), Number(t[2]), Number(t[3])]);
  }
  return out;
}

function parseObj(obj: string, mtl: string): Mesh {
  const mats = parseMtl(mtl);
  const v: number[] = [];
  const vt: number[] = [];
  const pos: number[] = [];
  const col: number[] = [];
  const uv: number[] = [];
  const img: number[] = [];
  let aspect = 1;
  let colour: [number, number, number] = [0.5, 0.5, 0.5];
  let isImage = false;
  for (const line of obj.split(/\r?\n/)) {
    if (line.startsWith("# image_aspect ")) {
      const a = Number(line.split(/\s+/)[2]);
      if (a > 0) aspect = a;
      continue;
    }
    const t = line.trim().split(/\s+/);
    switch (t[0]) {
      case "v":
        v.push(Number(t[1]), Number(t[2]), Number(t[3]));
        break;
      case "vt":
        vt.push(Number(t[1]), Number(t[2]));
        break;
      case "usemtl":
        isImage = t[1] === "image";
        colour = hexColour(t[1]) ?? mats.get(t[1]) ?? [0.5, 0.5, 0.5];
        break;
      case "f": {
        const corners = t.slice(1).map((c) => {
          const [a, b] = c.split("/");
          return [Number(a) - 1, b ? Number(b) - 1 : -1];
        });
        for (let k = 1; k + 1 < corners.length; k++) {
          for (const [vi, ti] of [corners[0], corners[k], corners[k + 1]]) {
            pos.push(v[vi * 3], v[vi * 3 + 1], v[vi * 3 + 2]);
            col.push(...colour);
            if (ti >= 0) uv.push(vt[ti * 2], vt[ti * 2 + 1]);
            else uv.push(0, 0);
            img.push(isImage ? 1 : 0);
          }
        }
        break;
      }
    }
  }
  const bmin: [number, number, number] = [Infinity, Infinity, Infinity];
  const bmax: [number, number, number] = [-Infinity, -Infinity, -Infinity];
  for (let i = 0; i < v.length; i += 3)
    for (let k = 0; k < 3; k++) {
      bmin[k] = Math.min(bmin[k], v[i + k]);
      bmax[k] = Math.max(bmax[k], v[i + k]);
    }
  return {
    ntris: pos.length / 9,
    pos: new Float32Array(pos),
    col: new Float32Array(col),
    uv: new Float32Array(uv),
    img: new Float32Array(img),
    verts: new Float32Array(v),
    bmin,
    bmax,
    aspect,
    fallback: mats.get("image") ?? [0.6, 0.6, 0.6],
  };
}

function file(path: string): string {
  const key = `../models/${path}`;
  const t = RAW[key];
  if (t === undefined) throw new Error(`model file missing: ${path}`);
  return t;
}

function mesh(dir: string, id: string): Mesh {
  return parseObj(file(`${dir}/${id}.obj`), file(`${dir}/${id}.mtl`));
}

const cache = new Map<string, SystemModel>();

/** the system's models: console and media, loaded on first use */
export function systemModel(id: string): SystemModel | null {
  const hit = cache.get(id);
  if (hit) return hit;
  try {
    const sys = JSON.parse(file(`systems/${id}.json`));
    const name = (p: string) => p.replace(/^.*\//, "").replace(/\.obj$/, "");
    const m: SystemModel = {
      id,
      view: sys.view ?? [30, 25],
      console: mesh("consoles", name(sys.console ?? `${id}.obj`)),
      media: mesh("media", name(sys.media ?? `${id}.obj`)),
    };
    cache.set(id, m);
    return m;
  } catch (e) {
    console.error(e);
    return null;
  }
}
