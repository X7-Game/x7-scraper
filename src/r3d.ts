// SPDX-License-Identifier: GPL-3.0-or-later
// The frontend's 3D (x7-frontend r3d.c, from tools/models/render.py) on
// WebGL2 at 320x240: the same camera fit and projection, per-triangle flat
// shading with the key and fill lights, the picture centre-cropped to the
// mesh aspect and sampled nearest, every pixel rounded to RGB565.

import type { Mesh } from "./models";

export interface Cam {
  cyw: number;
  syw: number;
  cp: number;
  sp: number;
  c: [number, number, number];
  dist: number;
  f: number;
  s: number;
  pcx: number;
  pcy: number;
}

const DEG = Math.PI / 180;

function proj(cam: Cam, x: number, y: number, z: number): [number, number] {
  x -= cam.c[0];
  y -= cam.c[1];
  z -= cam.c[2];
  const x1 = x * cam.cyw - z * cam.syw;
  let z1 = x * cam.syw + z * cam.cyw;
  const y1 = y * cam.cp - z1 * cam.sp;
  z1 = y * cam.sp + z1 * cam.cp;
  const d = cam.dist - z1;
  return [(cam.f * x1) / d, (cam.f * y1) / d];
}

/** r3d_fit(): yaw/pitch in degrees, the box in lo px */
export function fit(yaw: number, pitch: number, pts: Float32Array, boxW: number, boxH: number): Cam {
  const lo = [Infinity, Infinity, Infinity];
  const hi = [-Infinity, -Infinity, -Infinity];
  const n = pts.length / 3;
  for (let i = 0; i < n; i++)
    for (let k = 0; k < 3; k++) {
      lo[k] = Math.min(lo[k], pts[i * 3 + k]);
      hi[k] = Math.max(hi[k], pts[i * 3 + k]);
    }
  const c: [number, number, number] = n ? [(lo[0] + hi[0]) / 2, (lo[1] + hi[1]) / 2, (lo[2] + hi[2]) / 2] : [0, 0, 0];
  let rad = Math.hypot(hi[0] - lo[0], hi[1] - lo[1], hi[2] - lo[2]) * 0.5;
  if (!n || rad < 1e-3) rad = 1e-3;
  const fov = 30 * DEG;
  const cam: Cam = {
    cyw: Math.cos(yaw * DEG),
    syw: Math.sin(yaw * DEG),
    cp: Math.cos(pitch * DEG),
    sp: Math.sin(pitch * DEG),
    c,
    dist: (rad / Math.sin(fov / 2)) * 1.05,
    f: 1 / Math.tan(fov / 2),
    s: 1,
    pcx: 0,
    pcy: 0,
  };
  let x0 = 0, x1 = 0, y0 = 0, y1 = 0;
  for (let i = 0; i < n; i++) {
    const [px, py] = proj(cam, pts[i * 3], pts[i * 3 + 1], pts[i * 3 + 2]);
    if (i === 0 || px < x0) x0 = px;
    if (i === 0 || px > x1) x1 = px;
    if (i === 0 || py < y0) y0 = py;
    if (i === 0 || py > y1) y1 = py;
  }
  const sxr = Math.max(x1 - x0, 1e-3);
  const syr = Math.max(y1 - y0, 1e-3);
  cam.s = Math.min(boxW / sxr, boxH / syr);
  cam.pcx = (x1 + x0) / 2;
  cam.pcy = (y1 + y0) / 2;
  return cam;
}

/** scene.py _rot: about X, then Y, then Z, degrees */
function rot3(p: number[], r: [number, number, number]): number[] {
  let [x, y, z] = p;
  let a = r[0] * DEG, c = Math.cos(a), s = Math.sin(a), t: number;
  t = y; y = t * c - z * s; z = t * s + z * c;
  a = r[1] * DEG; c = Math.cos(a); s = Math.sin(a);
  t = x; x = t * c + z * s; z = -t * s + z * c;
  a = r[2] * DEG; c = Math.cos(a); s = Math.sin(a);
  t = x; x = t * c - y * s; y = t * s + y * c;
  return [x, y, z];
}

/**
 * r3d_crop_rect(): the part of a tw x th picture that a picture area of this
 * aspect (width over height) shows, as fractions of the picture: u0, u1, v0,
 * v1, centred and never stretched. A picture wider than the area loses its
 * sides, a taller one its top and bottom. No area shape or no picture size:
 * all of it.
 */
export function cropRect(area: number, tw: number, th: number): [number, number, number, number] {
  if (!(area > 0) || tw <= 0 || th <= 0) return [0, 1, 0, 1];
  const ta = tw / th;
  if (area > ta) {
    const keep = ta / area;
    const v0 = (1 - keep) / 2;
    return [0, 1, v0, v0 + keep];
  }
  const keep = area / ta;
  const u0 = (1 - keep) / 2;
  return [u0, u0 + keep, 0, 1];
}

export interface Tex {
  tex: WebGLTexture;
  w: number;
  h: number;
}

export interface Item {
  mesh: Mesh;
  cam: Cam;
  x: number;
  y: number;
  scale: number;
  tilt: [number, number, number];
  tex: Tex | null;
}

const VS = `#version 300 es
in vec3 aPos;
in vec3 aCol;
in vec2 aUV;
in float aImg;
uniform mat3 uRot;
uniform vec3 uOff;
uniform vec4 uCamRot;
uniform vec3 uCamC;
uniform vec2 uDistF;
uniform vec3 uItem;
uniform vec2 uPc;
// the console's screen inside the picture: its left and top, and half the
// picture's size (all in console pixels)
uniform vec4 uScreen;
out vec3 vWorld;
out vec3 vCol;
out vec2 vUV;
out float vImg;
void main() {
  vec3 p = uRot * aPos + uOff;
  vWorld = p;
  vCol = aCol;
  vUV = aUV;
  vImg = aImg;
  vec3 q = p - uCamC;
  float x1 = q.x * uCamRot.x - q.z * uCamRot.y;
  float z1 = q.x * uCamRot.y + q.z * uCamRot.x;
  float y1 = q.y * uCamRot.z - z1 * uCamRot.w;
  z1 = q.y * uCamRot.w + z1 * uCamRot.z;
  float d = uDistF.x - z1;
  float px = uDistF.y * x1 / d;
  float py = uDistF.y * y1 / d;
  float sx = uItem.x + uItem.z * (px - uPc.x);
  float sy = uItem.y - uItem.z * (py - uPc.y);
  vec2 ndc = vec2((sx + uScreen.x) / uScreen.z - 1.0, 1.0 - (sy + uScreen.y) / uScreen.w);
  float zn = clamp(d / 4000.0, 0.0, 1.0) * 2.0 - 1.0;
  gl_Position = vec4(ndc * d, zn * d, d);
}`;

const FS = `#version 300 es
precision highp float;
in vec3 vWorld;
in vec3 vCol;
in vec2 vUV;
in float vImg;
uniform sampler2D uTex;
uniform int uHasTex;
uniform vec2 uTexSize;
uniform vec4 uCrop;
uniform vec3 uFallback;
uniform vec3 uEye;
out vec4 outColour;
const vec3 L = normalize(vec3(-0.45, 0.80, 0.55));
const vec3 F = normalize(vec3(0.6, 0.2, -0.4));
vec3 pack565(vec3 c8) {
  vec3 q = floor((c8 * vec3(31.0, 63.0, 31.0) + 127.0) / 255.0);
  return vec3(q.r * 8.0 + floor(q.r / 4.0), q.g * 4.0 + floor(q.g / 16.0), q.b * 8.0 + floor(q.b / 4.0)) / 255.0;
}
void main() {
  vec3 n = normalize(cross(dFdx(vWorld), dFdy(vWorld)));
  if (dot(n, uEye - vWorld) < 0.0) n = -n;
  float k = 0.42 + 0.58 * max(dot(n, L), 0.0) + 0.18 * max(dot(n, F), 0.0);
  vec3 base = vCol;
  if (vImg > 0.5) {
    if (uHasTex == 1) {
      float uu = uCrop.x + vUV.x * (uCrop.y - uCrop.x);
      float vv = uCrop.z + vUV.y * (uCrop.w - uCrop.z);
      int tx = int(clamp(floor(uu * uTexSize.x), 0.0, uTexSize.x - 1.0));
      int ty = int(clamp(floor((1.0 - vv) * uTexSize.y), 0.0, uTexSize.y - 1.0));
      base = texelFetch(uTex, ivec2(tx, ty), 0).rgb;
    } else {
      base = uFallback;
    }
  }
  vec3 c8 = min(floor(floor(base * 255.0 + 0.5) * k + 0.5), vec3(255.0));
  outColour = vec4(pack565(c8), 1.0);
}`;

interface Gpu {
  vao: WebGLVertexArrayObject;
  count: number;
  /** the context it was made in (R3D.context) */
  context: number;
}

export class R3D {
  gl: WebGL2RenderingContext;
  prog!: WebGLProgram;
  /** a new graphics driver, a computer that slept: the context goes, and a new one comes */
  private lost = false;
  private context = 0;
  /** the textures of before are gone */
  onRestored = () => {};
  u: Record<string, WebGLUniformLocation | null> = {};
  /** the picture's size and where the console's 320x240 screen sits in it */
  w = 320;
  h = 240;
  ox = 0;
  oy = 0;
  /** the picture at that size, before end() enlarges it into the canvas */
  private low!: { fb: WebGLFramebuffer; colour: WebGLRenderbuffer; depth: WebGLRenderbuffer; w: number; h: number };

  constructor(private canvas: HTMLCanvasElement) {
    const gl = canvas.getContext("webgl2", {
      antialias: false,
      depth: false, // the picture before it is enlarged has its own
      premultipliedAlpha: false,
      preserveDrawingBuffer: false,
    });
    if (!gl) throw new Error("WebGL2 is not available");
    this.gl = gl;
    this.init();
    canvas.addEventListener("webglcontextlost", (e) => {
      e.preventDefault(); // else it never comes back
      this.lost = true;
    });
    canvas.addEventListener("webglcontextrestored", () => {
      this.context++;
      this.init();
      this.lost = false;
      this.onRestored();
    });
  }

  /** what a new context needs: the shaders and the settings */
  private init() {
    const gl = this.gl;
    const sh = (type: number, src: string) => {
      const s = gl.createShader(type)!;
      gl.shaderSource(s, src);
      gl.compileShader(s);
      if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) throw new Error(gl.getShaderInfoLog(s) ?? "shader");
      return s;
    };
    const p = gl.createProgram()!;
    gl.attachShader(p, sh(gl.VERTEX_SHADER, VS));
    gl.attachShader(p, sh(gl.FRAGMENT_SHADER, FS));
    gl.bindAttribLocation(p, 0, "aPos");
    gl.bindAttribLocation(p, 1, "aCol");
    gl.bindAttribLocation(p, 2, "aUV");
    gl.bindAttribLocation(p, 3, "aImg");
    gl.linkProgram(p);
    if (!gl.getProgramParameter(p, gl.LINK_STATUS)) throw new Error(gl.getProgramInfoLog(p) ?? "link");
    this.prog = p;
    for (const n of ["uRot", "uOff", "uCamRot", "uCamC", "uDistF", "uItem", "uPc", "uScreen", "uTex", "uHasTex", "uTexSize", "uCrop", "uFallback", "uEye"])
      this.u[n] = gl.getUniformLocation(p, n);
    gl.enable(gl.DEPTH_TEST);
    gl.depthFunc(gl.LEQUAL);
    gl.enable(gl.CULL_FACE);
    gl.frontFace(gl.CCW);
    gl.cullFace(gl.BACK);
    gl.pixelStorei(gl.UNPACK_ALIGNMENT, 2);
    this.low = { fb: gl.createFramebuffer()!, colour: gl.createRenderbuffer()!, depth: gl.createRenderbuffer()!, w: 0, h: 0 };
  }

  private upload(m: Mesh): Gpu {
    const old = m.gpu as Gpu | undefined;
    if (old?.context === this.context) return old;
    const gl = this.gl;
    const vao = gl.createVertexArray()!;
    gl.bindVertexArray(vao);
    const buf = (data: Float32Array, loc: number, size: number) => {
      const b = gl.createBuffer();
      gl.bindBuffer(gl.ARRAY_BUFFER, b);
      gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
      gl.enableVertexAttribArray(loc);
      gl.vertexAttribPointer(loc, size, gl.FLOAT, false, 0, 0);
    };
    buf(m.pos, 0, 3);
    buf(m.col, 1, 3);
    buf(m.uv, 2, 2);
    buf(m.img, 3, 1);
    gl.bindVertexArray(null);
    const g = { vao, count: m.ntris * 3, context: this.context };
    m.gpu = g;
    return g;
  }

  /** an RGB565 picture (row 0 = top) as a texture */
  texture(w: number, h: number, px: Uint16Array): Tex {
    const gl = this.gl;
    const tex = gl.createTexture()!;
    gl.bindTexture(gl.TEXTURE_2D, tex);
    gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGB565, w, h, 0, gl.RGB, gl.UNSIGNED_SHORT_5_6_5, px);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
    gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
    return { tex, w, h };
  }

  freeTexture(t: Tex) {
    this.gl.deleteTexture(t.tex);
  }

  /**
   * A picture wider or taller than the console's screen: ox, oy console
   * pixels around it on each side, so what lies past its edges shows. The
   * canvas has k x k pixels for each of the console's, all the same size;
   * the browser only makes it a little smaller, and smooth, where that is
   * not what the screen has (Windows at 125 %).
   */
  resize(ox: number, oy: number, k: number) {
    this.ox = ox;
    this.oy = oy;
    this.w = 320 + 2 * ox;
    this.h = 240 + 2 * oy;
    if (this.canvas.width !== this.w * k) this.canvas.width = this.w * k;
    if (this.canvas.height !== this.h * k) this.canvas.height = this.h * k;
  }

  /** what is drawn from now on goes into the picture at the console's size */
  private bindLow() {
    const gl = this.gl;
    const low = this.low;
    gl.bindFramebuffer(gl.FRAMEBUFFER, low.fb);
    if (low.w === this.w && low.h === this.h) return;
    low.w = this.w;
    low.h = this.h;
    const part = (b: WebGLRenderbuffer, format: number, at: number) => {
      gl.bindRenderbuffer(gl.RENDERBUFFER, b);
      gl.renderbufferStorage(gl.RENDERBUFFER, format, low.w, low.h);
      gl.framebufferRenderbuffer(gl.FRAMEBUFFER, at, gl.RENDERBUFFER, b);
    };
    part(low.colour, gl.RGBA8, gl.COLOR_ATTACHMENT0);
    part(low.depth, gl.DEPTH_COMPONENT24, gl.DEPTH_ATTACHMENT);
  }

  /** the picture into the canvas */
  end() {
    const gl = this.gl;
    gl.bindFramebuffer(gl.DRAW_FRAMEBUFFER, null);
    gl.blitFramebuffer(0, 0, this.w, this.h, 0, 0, gl.drawingBufferWidth, gl.drawingBufferHeight, gl.COLOR_BUFFER_BIT, gl.NEAREST);
  }

  begin() {
    if (this.lost) return;
    const gl = this.gl;
    this.bindLow();
    gl.viewport(0, 0, this.w, this.h);
    gl.clearColor(1, 1, 1, 1);
    gl.clearDepth(1);
    gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
    gl.useProgram(this.prog);
    gl.uniform4f(this.u.uScreen, this.ox, this.oy, this.w / 2, this.h / 2);
  }

  draw(it: Item) {
    if (this.lost) return;
    const gl = this.gl;
    const m = it.mesh;
    const cam = it.cam;
    const g = this.upload(m);
    // the tilt about the bottom centre of the mesh box ("it rocks like a
    // boat"): p' = R (p - c) + c
    const cx = (m.bmin[0] + m.bmax[0]) / 2, cy = m.bmin[1], cz = (m.bmin[2] + m.bmax[2]) / 2;
    const e0 = rot3([1, 0, 0], it.tilt), e1 = rot3([0, 1, 0], it.tilt), e2 = rot3([0, 0, 1], it.tilt);
    const rc = rot3([cx, cy, cz], it.tilt);
    gl.uniformMatrix3fv(this.u.uRot, false, [...e0, ...e1, ...e2]);
    gl.uniform3f(this.u.uOff, cx - rc[0], cy - rc[1], cz - rc[2]);
    gl.uniform4f(this.u.uCamRot, cam.cyw, cam.syw, cam.cp, cam.sp);
    gl.uniform3f(this.u.uCamC, cam.c[0], cam.c[1], cam.c[2]);
    gl.uniform2f(this.u.uDistF, cam.dist, cam.f);
    gl.uniform3f(this.u.uItem, it.x, it.y, cam.s * it.scale);
    gl.uniform2f(this.u.uPc, cam.pcx, cam.pcy);
    // the eye in world space: the camera sits at (0, 0, dist) after the
    // yaw and pitch
    const z1 = cam.dist * cam.cp;
    gl.uniform3f(this.u.uEye, cam.c[0] + z1 * cam.syw, cam.c[1] + cam.dist * cam.sp, cam.c[2] + z1 * cam.cyw);
    gl.uniform3f(this.u.uFallback, m.fallback[0], m.fallback[1], m.fallback[2]);
    if (it.tex) {
      // the frontend's crop, so the preview matches the console
      const [u0, u1, v0, v1] = cropRect(m.aspect, it.tex.w, it.tex.h);
      gl.uniform4f(this.u.uCrop, u0, u1, v0, v1);
      gl.uniform2f(this.u.uTexSize, it.tex.w, it.tex.h);
      gl.uniform1i(this.u.uHasTex, 1);
      gl.activeTexture(gl.TEXTURE0);
      gl.bindTexture(gl.TEXTURE_2D, it.tex.tex);
      gl.uniform1i(this.u.uTex, 0);
    } else {
      gl.uniform1i(this.u.uHasTex, 0);
    }
    gl.bindVertexArray(g.vao);
    gl.drawArrays(gl.TRIANGLES, 0, g.count);
    gl.bindVertexArray(null);
  }
}
