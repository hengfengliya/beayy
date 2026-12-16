// 小人的形体：骨架（关节角度 → 关节位置）、有符号距离场（SDF）、Marching Cubes 出网格。
// 主线程和 figure-worker.js 共用，不碰 three.js。单位：米的感觉，小人约 1.5 高，y 朝上，+z 朝镜头。
import { edgeTable, triTable } from "./vendor/three/mc-tables.js";

// ---------- 小向量和旋转（顺序同 three.js 的 Euler XYZ：R = Rx·Ry·Rz） ----------

const add = (a, b) => [a[0] + b[0], a[1] + b[1], a[2] + b[2]];
const sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
const mul = (a, s) => [a[0] * s, a[1] * s, a[2] * s];
const dot = (a, b) => a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
const clamp = (x, a, b) => (x < a ? a : x > b ? b : x);

function euler([x, y, z]) {
  const a = Math.cos(x), b = Math.sin(x), c = Math.cos(y), d = Math.sin(y), e = Math.cos(z), f = Math.sin(z);
  const ae = a * e, af = a * f, be = b * e, bf = b * f;
  // 行优先 3×3
  return [c * e, -c * f, d, af + be * d, ae - bf * d, -b * c, bf - ae * d, be + af * d, a * c];
}
const mm = (A, B) => [
  A[0] * B[0] + A[1] * B[3] + A[2] * B[6], A[0] * B[1] + A[1] * B[4] + A[2] * B[7], A[0] * B[2] + A[1] * B[5] + A[2] * B[8],
  A[3] * B[0] + A[4] * B[3] + A[5] * B[6], A[3] * B[1] + A[4] * B[4] + A[5] * B[7], A[3] * B[2] + A[4] * B[5] + A[5] * B[8],
  A[6] * B[0] + A[7] * B[3] + A[8] * B[6], A[6] * B[1] + A[7] * B[4] + A[8] * B[7], A[6] * B[2] + A[7] * B[5] + A[8] * B[8],
];
const mv = (M, v) => [M[0] * v[0] + M[1] * v[1] + M[2] * v[2], M[3] * v[0] + M[4] * v[1] + M[5] * v[2], M[6] * v[0] + M[7] * v[1] + M[8] * v[2]];
/** 转置＝逆（旋转矩阵） */
const mtv = (M, v) => [M[0] * v[0] + M[3] * v[1] + M[6] * v[2], M[1] * v[0] + M[4] * v[1] + M[7] * v[2], M[2] * v[0] + M[5] * v[1] + M[8] * v[2]];

// ---------- 姿势 ----------

/** 身体尺寸（头身比约 1:2.5，头大、手脚圆） */
export const DIM = { hipW: 0.085, thigh: 0.27, shin: 0.25, shoulderW: 0.16, shoulderY: 0.33, upper: 0.22, fore: 0.2, neck: 0.44, headUp: 0.22 };
/** 头的三个半径（脸上的眼睛、腮红也按它贴） */
export const HEAD = [0.262, 0.248, 0.252];

const REST = {
  spine: [0, 0, 0], neck: [0, 0, 0], head: [0, 0, 0],
  legs: { L: { hip: [0, 0, 0.02], knee: 0 }, R: { hip: [0, 0, -0.02], knee: 0 } },
  arms: { L: { sh: [0.05, 0, -0.12], el: [-0.15, 0, 0] }, R: { sh: [0.05, 0, 0.12], el: [-0.15, 0, 0] } },
};

/**
 * 型码＋这期的微调 → 关节角度。
 * code：4 位（时段 N/D、专注 D/W、节律 S/V、规矩 K/F，没判的是 _）；
 * mods：{ phone 手机多, sleepy 睡得少, sporty 运动多, accent 点缀色 }
 */
export function poseFor(code, mods = {}) {
  const [, fo, , ru] = (code + "____").slice(0, 4).split("");
  const p = JSON.parse(JSON.stringify(REST));
  p.hold = null;
  // 规矩：守＝站得端正；随＝放松地迈一步
  if (ru === "F") {
    p.legs.L = { hip: [-0.36, 0, 0.03], knee: 0.16 };
    p.legs.R = { hip: [0.26, 0, -0.02], knee: 0.42 };
    p.spine = [-0.04, 0.08, 0];
    p.head = [-0.06, 0.12, 0.07];
    p.arms.L = { sh: [0.32, 0, -0.14], el: [-0.25, 0, 0] };
    p.arms.R = { sh: [-0.3, 0, 0.14], el: [-0.35, 0, 0] };
  } else if (ru === "K") {
    p.legs.L = { hip: [0, 0, 0.015], knee: 0 };
    p.legs.R = { hip: [0, 0, -0.015], knee: 0 };
    p.arms.L = { sh: [0.02, 0, -0.08], el: [-0.08, 0, 0] };
    p.arms.R = { sh: [0.02, 0, 0.08], el: [-0.08, 0, 0] };
  } else {
    p.legs.L = { hip: [-0.04, 0, 0.05], knee: 0.05 };
    p.legs.R = { hip: [0.04, 0, -0.01], knee: 0.02 };
    p.spine = [0, 0, -0.025];
    p.head = [0, 0, 0.05];
  }
  // 专注：深＝双手捧着一样东西；广＝一只手扬起去够身边飘着的几件事
  if (fo === "D") {
    p.arms.L = { sh: [-0.55, 0, -0.2], el: [-1.2, 0, 0.1] };
    p.arms.R = { sh: [-0.55, 0, 0.2], el: [-1.2, 0, -0.1] };
    p.head = [0.32, p.head[1] * 0.3, 0];
    p.hold = "book";
  } else if (fo === "W") {
    p.arms.L = { sh: [-0.15, 0, 2.3], el: [0, 0, 0.55] };
    p.head = [-0.14, 0.28, 0.06];
  }
  // 手机多：捧着手机、低头
  if (mods.phone) {
    if (fo === "D" || fo !== "W") {
      p.arms.L = { sh: [-0.42, 0, -0.12], el: [-1.4, 0, -0.42] };
      p.arms.R = { sh: [-0.42, 0, 0.12], el: [-1.4, 0, 0.42] };
    } else {
      p.arms.R = { sh: [-0.45, 0, 0.12], el: [-1.55, 0, -0.3] };
    }
    p.head = [0.5, 0, 0];
    p.hold = fo !== "W" ? "phone2" : "phone1";
  }
  return p;
}

/** 关节角度 → 关节位置（脚底贴地：最低的脚底在 y＝0） */
export function skeleton(pose) {
  const D = DIM;
  const hips = [0, 0.6, 0];
  const Rs = euler(pose.spine);
  const at = (o, R) => add(hips, mv(R, o));
  const legs = {}, arms = {};
  for (const [k, s] of [["L", 1], ["R", -1]]) {
    const lg = pose.legs[k];
    const Rh = mm(euler([0, 0, 0]), euler(lg.hip));
    const hip = add(hips, [D.hipW * s, 0.01, 0]);
    const knee = add(hip, mv(Rh, [0, -D.thigh, 0]));
    const Rk = mm(Rh, euler([lg.knee, 0, 0]));
    const ankle = add(knee, mv(Rk, [0, -D.shin, 0]));
    // 脚掌朝前、贴着地面：只跟小腿的朝向（左右），不跟俯仰
    const toe = add(ankle, [0, -0.035, 0.065]);
    legs[k] = { hip, knee, ankle, toe, R: Rk };
    const am = pose.arms[k];
    const sh = at([D.shoulderW * s, D.shoulderY, 0], Rs);
    const Ra = mm(Rs, euler(am.sh));
    const elbow = add(sh, mv(Ra, [0, -D.upper, 0]));
    const Re = mm(Ra, euler(am.el));
    const wrist = add(elbow, mv(Re, [0, -D.fore, 0]));
    const hand = add(wrist, mv(Re, [0, -0.032, 0]));
    // 连指手套的大拇指：朝身体中线、略朝前
    const thumb = add(wrist, mv(Re, [-s * 0.036, -0.018, 0.022]));
    arms[k] = { sh, elbow, wrist, hand, thumb, R: Re };
  }
  const pelvis = at([0, -0.02, 0], Rs), chest = at([0, 0.27, 0], Rs), neckBase = at([0, D.neck - 0.04, 0], Rs);
  const Rn = mm(Rs, euler(pose.neck || [0, 0, 0]));
  const neckTop = add(neckBase, mv(Rn, [0, 0.07, 0]));
  const Rhd = mm(Rn, euler(pose.head));
  const head = add(neckTop, mv(Rhd, [0, D.headUp - 0.06, 0]));
  const sk = { hips, pelvis, chest, neckBase, neckTop, head, Rs, Rhd, legs, arms };
  // 落地
  const low = Math.min(legs.L.ankle[1], legs.R.ankle[1], legs.L.toe[1], legs.R.toe[1]) - 0.045;
  shift(sk, [0, -low, 0]);
  return sk;
}

function shift(o, d) {
  for (const k of Object.keys(o)) {
    const v = o[k];
    if (k === "R" || k === "Rs" || k === "Rhd") continue;
    if (Array.isArray(v) && v.length === 3 && typeof v[0] === "number") o[k] = add(v, d);
    else if (v && typeof v === "object" && !Array.isArray(v)) shift(v, d);
  }
}

// ---------- 距离场 ----------

/** 圆锥两头是球（iq 的 round cone） */
function roundCone(p, a, b, r1, r2) {
  const ba = sub(b, a), l2 = dot(ba, ba), rr = r1 - r2, a2 = l2 - rr * rr, il2 = 1 / l2;
  const pa = sub(p, a), y = dot(pa, ba), z = y - l2;
  const xv = sub(mul(pa, l2), mul(ba, y)), x2 = dot(xv, xv), y2 = y * y * l2, z2 = z * z * l2;
  const k = Math.sign(rr) * rr * rr * x2;
  if (Math.sign(z) * a2 * z2 > k) return Math.sqrt(x2 + z2) * il2 - r2;
  if (Math.sign(y) * a2 * y2 < k) return Math.sqrt(x2 + y2) * il2 - r1;
  return (Math.sqrt(x2 * a2 * il2) + y * rr) * il2 - r1;
}
/** 椭球（近似距离，够用来融合） */
function ellipsoid(q, r) {
  const k0 = Math.hypot(q[0] / r[0], q[1] / r[1], q[2] / r[2]);
  const k1 = Math.hypot(q[0] / (r[0] * r[0]), q[1] / (r[1] * r[1]), q[2] / (r[2] * r[2]));
  return k1 > 1e-9 ? (k0 * (k0 - 1)) / k1 : -Math.min(r[0], r[1], r[2]);
}
function torus(q, R, r) { const x = Math.hypot(q[0], q[2]) - R; return Math.hypot(x, q[1]) - r; }
/** 圆滑并集 */
function smin(a, b, k) { const h = clamp(0.5 + (0.5 * (b - a)) / k, 0, 1); return b + (a - b) * h - k * h * (1 - h); }

/**
 * 把骨架拼成几块：身体（一整块陶土）、鞋、围巾、头发。
 * 每块是 (p) => 距离；颜色按离哪块最近来上。
 */
export function shapes(sk, mods = {}) {
  const L = sk.legs, A = sk.arms, hd = sk.head;
  const torsoA = sk.pelvis, torsoB = sk.chest;
  const Rs = sk.Rs, Rh = sk.Rhd;
  const limbs = [];
  for (const k of ["L", "R"]) {
    limbs.push([L[k].hip, L[k].knee, 0.082, 0.07], [L[k].knee, L[k].ankle, 0.07, 0.058]);
    limbs.push([A[k].sh, A[k].elbow, 0.056, 0.05], [A[k].elbow, A[k].wrist, 0.05, 0.045]);
  }
  const hands = [A.L.hand, A.R.hand];
  const body = (p) => {
    // 躯干：前后扁一点的圆锥（在躯干自己的坐标里压 z）
    const q = mtv(Rs, sub(p, sk.hips));
    const qs = add(sk.hips, mv(Rs, [q[0], q[1], q[2] / 0.8]));
    let d = roundCone(qs, torsoA, torsoB, 0.155, 0.15) * 0.82;
    d = smin(d, roundCone(p, sk.neckBase, sk.neckTop, 0.06, 0.055), 0.05);
    const h = mtv(Rh, sub(p, hd));
    d = smin(d, ellipsoid(h, HEAD), 0.04);
    for (const [a, b, r1, r2] of limbs) d = smin(d, roundCone(p, a, b, r1, r2), 0.045);
    // 手：连指手套——一团手掌加一个大拇指，陶土玩具那样不分手指
    for (const k of ["L", "R"]) {
      const q = mtv(A[k].R, sub(p, A[k].hand));
      let m = ellipsoid(q, [0.05, 0.062, 0.04]);
      m = smin(m, ellipsoid(sub(p, A[k].thumb), [0.021, 0.028, 0.021]), 0.014);
      d = smin(d, m, 0.03);
    }
    return d;
  };
  // 运动鞋：更大更高，整只上亮色、深色厚鞋底，缩小了也一眼看得出；不运动的也有一道浅灰鞋底，免得脚和白底座糊成一片
  const shoe = mods.sporty ? [0.088, 0.064, 0.13] : [0.072, 0.046, 0.108];
  const footC = ["L", "R"].map((k) => add(L[k].toe, [0, mods.sporty ? 0.012 : 0, -0.012]));
  // 鞋底：离哪只脚近，就看是不是在那只鞋的下面一截（走路抬起的那只也有鞋底）
  const sole = (p) => {
    const c = Math.abs(p[0] - footC[0][0]) + Math.abs(p[2] - footC[0][2]) < Math.abs(p[0] - footC[1][0]) + Math.abs(p[2] - footC[1][2]) ? footC[0] : footC[1];
    // 不运动的脚下半截埋在底座里：鞋底线抬到底座面上面一点才看得见
    return p[1] < c[1] + shoe[1] * (mods.sporty ? -0.05 : 0.2);
  };
  const feet = (p) => {
    let d = 1e9;
    for (const k of ["L", "R"]) {
      const c = footC[k === "L" ? 0 : 1];
      d = Math.min(d, ellipsoid(sub(p, c), shoe));
    }
    return d;
  };
  const scarf = (p) => {
    const q = mtv(Rs, sub(p, sk.neckBase));
    return torus([q[0], q[1] + 0.012, q[2] / 0.88], 0.098, 0.042);
  };
  const nHair = [0, 0.8, -0.6];
  const hair = (p) => {
    const q = mtv(Rh, sub(p, hd));
    let d = ellipsoid(sub(q, [0, 0.018, -0.014]), [HEAD[0] + 0.02, HEAD[1] + 0.022, HEAD[2] + 0.028]);
    d = Math.max(d, -(dot(q, nHair) + 0.035));
    // 刘海：斜着搭在额头一侧
    const f = sub(q, [0.055, 0.145, 0.18]), c = Math.cos(0.35), s = Math.sin(0.35);
    d = smin(d, ellipsoid([c * f[0] - s * f[1], s * f[0] + c * f[1], f[2]], [0.13, 0.055, 0.075]), 0.035);
    return d;
  };
  const all = (p) => smin(Math.min(body(p), scarf(p)), feet(p), 0.025);
  // 包围盒：关节 ± 粗细
  const pts = [hd, sk.pelvis, sk.chest, ...hands];
  for (const k of ["L", "R"]) pts.push(L[k].hip, L[k].knee, L[k].ankle, L[k].toe, A[k].sh, A[k].elbow, A[k].wrist);
  const lo = [1e9, 1e9, 1e9], hi = [-1e9, -1e9, -1e9];
  for (const v of pts) for (let i = 0; i < 3; i++) { lo[i] = Math.min(lo[i], v[i]); hi[i] = Math.max(hi[i], v[i]); }
  for (let i = 0; i < 3; i++) { lo[i] -= 0.3; hi[i] += 0.3; }
  return { all, body, feet, sole, scarf, hair, box: [lo, hi], headBox: [sub(hd, [0.32, 0.32, 0.32]), add(hd, [0.32, 0.32, 0.32])] };
}

// ---------- Marching Cubes ----------

const CORNER = [[0, 0, 0], [1, 0, 0], [1, 1, 0], [0, 1, 0], [0, 0, 1], [1, 0, 1], [1, 1, 1], [0, 1, 1]];
const EDGE = [[0, 1], [1, 2], [2, 3], [3, 0], [4, 5], [5, 6], [6, 7], [7, 4], [0, 4], [1, 5], [2, 6], [3, 7]];

/**
 * 在包围盒里按 step 取样，抽出 d＝0 的面。返回 { pos: Float32Array, idx: Uint32Array }（顶点共用）。
 * 先粗后细：粗格子离表面远的整块跳过，只在表面附近细算。
 */
export function march(f, [lo, hi], step) {
  const nx = Math.ceil((hi[0] - lo[0]) / step) + 1, ny = Math.ceil((hi[1] - lo[1]) / step) + 1, nz = Math.ceil((hi[2] - lo[2]) / step) + 1;
  const N = nx * ny * nz, field = new Float32Array(N);
  const id = (i, j, k) => i + nx * (j + ny * k);
  // 粗：每 B 格取一个点；|d| 大于这块对角线的一半就整块填同号的值
  const B = 4, cs = step * B, half = cs * 0.9;
  for (let k0 = 0; k0 < nz; k0 += B) for (let j0 = 0; j0 < ny; j0 += B) for (let i0 = 0; i0 < nx; i0 += B) {
    const ci = Math.min(i0 + B / 2, nx - 1), cj = Math.min(j0 + B / 2, ny - 1), ck = Math.min(k0 + B / 2, nz - 1);
    const dc = f([lo[0] + ci * step, lo[1] + cj * step, lo[2] + ck * step]);
    const far = Math.abs(dc) > half;
    for (let k = k0; k < Math.min(k0 + B + 1, nz); k++) for (let j = j0; j < Math.min(j0 + B + 1, ny); j++) for (let i = i0; i < Math.min(i0 + B + 1, nx); i++) {
      const n = id(i, j, k);
      if (far) { if (field[n] === 0) field[n] = dc; }
      else field[n] = f([lo[0] + i * step, lo[1] + j * step, lo[2] + k * step]);
    }
  }
  // 边上的顶点共用：每条边一个编号（3 个方向各一张表）
  const edgeVert = [new Int32Array(N).fill(-1), new Int32Array(N).fill(-1), new Int32Array(N).fill(-1)];
  const pos = [], idx = [];
  const vert = (i, j, k, e) => {
    const [a, b] = EDGE[e], ca = CORNER[a], cb = CORNER[b];
    const ia = i + ca[0], ja = j + ca[1], ka = k + ca[2], ib = i + cb[0], jb = j + cb[1], kb = k + cb[2];
    const axis = ca[0] !== cb[0] ? 0 : ca[1] !== cb[1] ? 1 : 2;
    const base = id(Math.min(ia, ib), Math.min(ja, jb), Math.min(ka, kb));
    const cache = edgeVert[axis];
    if (cache[base] >= 0) return cache[base];
    const va = field[id(ia, ja, ka)], vb = field[id(ib, jb, kb)];
    const t = va / (va - vb);
    const v = pos.length / 3;
    pos.push(lo[0] + (ia + (ib - ia) * t) * step, lo[1] + (ja + (jb - ja) * t) * step, lo[2] + (ka + (kb - ka) * t) * step);
    cache[base] = v;
    return v;
  };
  const vs = new Int32Array(12);
  for (let k = 0; k < nz - 1; k++) for (let j = 0; j < ny - 1; j++) for (let i = 0; i < nx - 1; i++) {
    let ci = 0;
    for (let c = 0; c < 8; c++) if (field[id(i + CORNER[c][0], j + CORNER[c][1], k + CORNER[c][2])] < 0) ci |= 1 << c;
    const bits = edgeTable[ci];
    if (!bits) continue;
    for (let e = 0; e < 12; e++) if (bits & (1 << e)) vs[e] = vert(i, j, k, e);
    for (let t = ci * 16; triTable[t] !== -1; t += 3) idx.push(vs[triTable[t]], vs[triTable[t + 2]], vs[triTable[t + 1]]);
  }
  return { pos: new Float32Array(pos), idx: new Uint32Array(idx) };
}

/** 法线：距离场的梯度（中心差分），比面法线平滑 */
function normals(f, pos) {
  const n = new Float32Array(pos.length), e = 0.0015;
  for (let v = 0; v < pos.length; v += 3) {
    const x = pos[v], y = pos[v + 1], z = pos[v + 2];
    const gx = f([x + e, y, z]) - f([x - e, y, z]), gy = f([x, y + e, z]) - f([x, y - e, z]), gz = f([x, y, z + e]) - f([x, y, z - e]);
    const l = Math.hypot(gx, gy, gz) || 1;
    n[v] = gx / l; n[v + 1] = gy / l; n[v + 2] = gz / l;
  }
  return n;
}

/** 环境光遮蔽：沿法线往外走几步，离别的面越近越暗（iq 的做法） */
function occlusion(f, pos, nor) {
  const ao = new Float32Array(pos.length / 3);
  for (let v = 0, w = 0; v < pos.length; v += 3, w++) {
    let occ = 0, sca = 1;
    for (let i = 1; i <= 5; i++) {
      const h = 0.012 * i + 0.004 * i * i;
      const d = f([pos[v] + nor[v] * h, pos[v + 1] + nor[v + 1] * h, pos[v + 2] + nor[v + 2] * h]);
      occ += (h - d) * sca; sca *= 0.82;
    }
    ao[w] = clamp(1 - 2.6 * occ, 0, 1);
  }
  return ao;
}

const hex = (c) => [((c >> 16) & 255) / 255, ((c >> 8) & 255) / 255, (c & 255) / 255].map((x) => (x <= 0.04045 ? x / 12.92 : Math.pow((x + 0.055) / 1.055, 2.4)));

/** 上色：离哪块近用哪块的颜色，再乘遮蔽 */
function paint(pos, ao, parts) {
  const col = new Float32Array(pos.length);
  for (let v = 0, w = 0; v < pos.length; v += 3, w++) {
    const p = [pos[v], pos[v + 1], pos[v + 2]];
    let best = 0, bd = 1e9;
    for (let i = 0; i < parts.length; i++) { const d = parts[i].f(p); if (d < bd) { bd = d; best = i; } }
    const pc = parts[best];
    let c = pc.color;
    if (pc.sole && pc.sole(p)) c = pc.soleColor;
    const a = 0.42 + 0.58 * ao[w];
    col[v] = c[0] * a; col[v + 1] = c[1] * a; col[v + 2] = c[2] * a;
  }
  return col;
}

export const COLORS = { clay: 0xe8dfd2, hairN: 0x2f3442, hairD: 0x7a4b2c, hair_: 0x4a443e, shoe: 0xe0694a, sole: 0x4a4540, soleClay: 0x857a6e, accent: 0x7fa48f };

/** 一套网格：身体（含鞋、围巾）和头发两块。step 越小越细 */
export function buildMeshes(code, mods = {}, step = 0.012) {
  const pose = poseFor(code, mods);
  const sk = skeleton(pose);
  const S = shapes(sk, mods);
  const t = (code + "_")[0];
  const hairC = hex(t === "N" ? COLORS.hairN : t === "D" ? COLORS.hairD : COLORS.hair_);
  const occ = (p) => Math.min(S.all(p), S.hair(p));
  const b = march(S.all, S.box, step);
  const bn = normals(S.all, b.pos);
  const bc = paint(b.pos, occlusion(occ, b.pos, bn), [
    { f: S.body, color: hex(COLORS.clay) },
    { f: S.feet, color: hex(mods.sporty ? COLORS.shoe : COLORS.clay), sole: S.sole, soleColor: hex(mods.sporty ? COLORS.sole : COLORS.soleClay) },
    { f: S.scarf, color: hex(mods.accent || COLORS.accent) },
  ]);
  const h = march(S.hair, S.headBox, step * 0.8);
  const hn = normals(S.hair, h.pos);
  const hc = paint(h.pos, occlusion(occ, h.pos, hn), [{ f: S.hair, color: hairC }]);
  return { body: { pos: b.pos, nor: bn, col: bc, idx: b.idx }, hair: { pos: h.pos, nor: hn, col: hc, idx: h.idx }, sk };
}
