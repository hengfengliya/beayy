// 16 型卡上的小人：一整块陶土捏出来的样子。形体是有符号距离场（figure-sdf.js），Marching Cubes 出网格，在 Worker 里算。
// 按型码换道具和姿势：时段 夜＝弯月和星、昼＝太阳；专注 深＝捧着一样东西、广＝身边飘着几件事；
// 节律 稳＝一整块底座、变＝错开叠的几层；规矩 守＝站得端正、随＝放松地迈一步。没判的那一位用中间的样子。
// 这期的微调（mods）：手机多＝捧手机低头，睡得少＝半闭眼，运动多＝换运动鞋，投入最多的项目＝围巾的颜色。
// three.js r171（MIT，见 THIRD_PARTY_NOTICES.md），放在 vendor/three。
import * as THREE from "./vendor/three/three.module.min.js";
import { RoundedBoxGeometry } from "./vendor/three/RoundedBoxGeometry.js";
import { RoomEnvironment } from "./vendor/three/RoomEnvironment.js";
import { buildMeshes, skeleton, poseFor, HEAD } from "./figure-sdf.js";

const GOLD = 0xe9cf8e, GOLD_GLOW = 0x6b5420;
const mat = (c, o = {}) => new THREE.MeshPhysicalMaterial({ color: c, roughness: 0.85, metalness: 0, sheen: 0.35, sheenRoughness: 0.75, sheenColor: 0xffffff, ...o });
function mesh(geo, m, cast = true) { const x = new THREE.Mesh(geo, m); x.castShadow = cast; x.receiveShadow = true; return x; }
const isDark = () => document.documentElement.dataset.theme === "dark" || (!document.documentElement.dataset.theme && matchMedia("(prefers-color-scheme: dark)").matches);

// ---------- 网格：Worker 算，Worker 起不来就在主线程算 ----------

let worker = null, seq = 0;
const waiting = new Map(), local = new Map();
function meshes(code, mods, step) {
  const key = JSON.stringify([code, mods, step]);
  if (local.has(key)) return Promise.resolve(local.get(key));
  const done = (r) => { local.set(key, r); if (local.size > 24) local.delete(local.keys().next().value); return r; };
  try {
    if (!worker) {
      worker = new Worker(new URL("./figure-worker.js", import.meta.url), { type: "module" });
      worker.onmessage = ({ data }) => { const w = waiting.get(data.id); if (w) { waiting.delete(data.id); w(data); } };
      worker.onerror = () => { worker = null; for (const [, w] of waiting) w(null); waiting.clear(); };
    }
    const id = ++seq;
    worker.postMessage({ id, code, mods, step });
    return new Promise((ok) => waiting.set(id, ok)).then((r) => done(r || buildMeshes(code, mods, step)));
  } catch (e) {
    return Promise.resolve(done(buildMeshes(code, mods, step)));
  }
}

function geometry({ pos, nor, col, idx }) {
  const g = new THREE.BufferGeometry();
  g.setAttribute("position", new THREE.BufferAttribute(pos, 3));
  g.setAttribute("normal", new THREE.BufferAttribute(nor, 3));
  g.setAttribute("color", new THREE.BufferAttribute(col, 3));
  g.setIndex(new THREE.BufferAttribute(idx, 1));
  g.computeBoundingBox();
  return g;
}

// ---------- 底座和道具 ----------

/** 圆角的圆盘（车床转出来，边是圆的，像捏的） */
function disc(r, h, b, m) {
  const pts = [new THREE.Vector2(0, -h / 2)];
  for (let i = 0; i <= 8; i++) { const a = -Math.PI / 2 + (i / 8) * Math.PI / 2; pts.push(new THREE.Vector2(r - b + Math.cos(a) * b, -h / 2 + b + Math.sin(a) * b)); }
  for (let i = 0; i <= 8; i++) { const a = (i / 8) * Math.PI / 2; pts.push(new THREE.Vector2(r - b + Math.cos(a) * b, h / 2 - b + Math.sin(a) * b)); }
  pts.push(new THREE.Vector2(0, h / 2));
  return mesh(new THREE.LatheGeometry(pts, 72), m);
}

function plinth(world, kind, night) {
  const m = mat(night ? 0xd6cdbf : kind === "" ? 0xe4ded5 : 0xd9cfc1, { sheen: 0.2 }), g = new THREE.Group();
  let top = 0;
  if (kind === "V") {
    [[0.5, 0.075, 0, 0], [0.42, 0.07, 0.05, 0.03], [0.34, 0.07, -0.04, -0.03]].forEach(([r, h, x, z]) => {
      const d = disc(r, h, 0.03, m); d.position.set(x, top + h / 2, z); g.add(d); top += h;
    });
  } else { const d = disc(0.48, 0.1, 0.035, m); d.position.y = 0.05; g.add(d); top = 0.1; }
  g.position.y = -top; world.add(g);
  return top;
}

/** 脚下的接触阴影：一块柔和的暗斑 */
function contact(world) {
  const c = document.createElement("canvas"); c.width = c.height = 128;
  const x = c.getContext("2d"), gr = x.createRadialGradient(64, 64, 0, 64, 64, 64);
  gr.addColorStop(0, "rgba(40,30,20,0.42)"); gr.addColorStop(0.55, "rgba(40,30,20,0.12)"); gr.addColorStop(1, "rgba(40,30,20,0)");
  x.fillStyle = gr; x.fillRect(0, 0, 128, 128);
  const p = new THREE.Mesh(new THREE.PlaneGeometry(0.6, 0.42), new THREE.MeshBasicMaterial({ map: new THREE.CanvasTexture(c), transparent: true, depthWrite: false }));
  p.rotation.x = -Math.PI / 2; p.position.set(0, 0.002, 0.02); world.add(p);
}

function crescent(m) {
  const s = new THREE.Shape(), R = 1, dx = 0.45, r = 0.85;
  const a0 = Math.atan2(0.8459, 0.5333), b0 = Math.atan2(0.8459, 0.5333 - dx);
  for (let i = 0; i <= 48; i++) { const t = a0 + (2 * Math.PI - 2 * a0) * i / 48; const x = R * Math.cos(t), y = R * Math.sin(t); i ? s.lineTo(x, y) : s.moveTo(x, y); }
  for (let i = 0; i <= 48; i++) { const t = (2 * Math.PI - b0) - (2 * Math.PI - 2 * b0) * i / 48; s.lineTo(dx + r * Math.cos(t), r * Math.sin(t)); }
  const g = new THREE.ExtrudeGeometry(s, { depth: 0.12, bevelEnabled: true, bevelThickness: 0.08, bevelSize: 0.07, bevelSegments: 8, curveSegments: 48 });
  g.center(); return mesh(g, m, false);
}

function sky(world, t, floaters) {
  if (t === "N") {
    const glow = { emissive: GOLD_GLOW, emissiveIntensity: 0.3 };
    const c = crescent(mat(GOLD, { roughness: 0.55, ...glow }));
    c.scale.setScalar(0.2); c.position.set(-0.55, 1.62, -0.4); c.rotation.set(0, 0.3, -0.35); world.add(c); floaters.push(c);
    const sm = mat(GOLD, glow);
    [[-0.12, 1.84, -0.55, 0.034], [-0.85, 1.26, -0.35, 0.026], [0.45, 1.64, -0.5, 0.022]].forEach(([x, y, z, s]) => {
      const st = mesh(new THREE.OctahedronGeometry(s, 0), sm, false); st.position.set(x, y, z); st.rotation.set(0.4, 0.6, 0); world.add(st); floaters.push(st);
    });
  } else if (t === "D") {
    const m = mat(0xf2a65a, { roughness: 0.5, emissive: 0xb5531b, emissiveIntensity: 0.35 });
    const g = new THREE.Group(); g.position.set(-0.6, 1.57, -0.5); world.add(g); floaters.push(g);
    g.add(mesh(new THREE.SphereGeometry(0.16, 48, 32), m, false));
    for (let i = 0; i < 10; i++) {
      const a = i / 10 * Math.PI * 2, ray = mesh(new THREE.CapsuleGeometry(0.014, 0.05, 6, 10), m, false);
      ray.position.set(Math.cos(a) * 0.25, Math.sin(a) * 0.25, 0); ray.rotation.z = a - Math.PI / 2; g.add(ray);
    }
  }
}

const v3 = (a) => new THREE.Vector3(a[0], a[1], a[2]);

/** 手里拿的：书、手机（两手或一手） */
function held(fig, sk, kind) {
  if (!kind) return;
  const hl = v3(sk.arms.L.hand), hr = v3(sk.arms.R.hand), mid = hl.clone().add(hr).multiplyScalar(0.5);
  const g = new THREE.Group(); fig.add(g);
  if (kind === "book") {
    const ink = mat(0x3f5a7a, { roughness: 0.6 }), paper = mat(0xfbf8f1, { sheen: 0 });
    g.position.copy(mid).add(new THREE.Vector3(0, 0.045, 0.03)); g.rotation.x = -0.55;
    for (const s of [1, -1]) {
      const cover = mesh(new RoundedBoxGeometry(0.2, 0.014, 0.26, 2, 0.006), ink); cover.position.set(0.1 * s, 0, 0); cover.rotation.z = 0.24 * s; g.add(cover);
      const pages = mesh(new RoundedBoxGeometry(0.185, 0.02, 0.24, 2, 0.006), paper); pages.position.set(0.095 * s, 0.015, 0); pages.rotation.z = 0.24 * s; g.add(pages);
    }
  } else {
    g.position.copy(kind === "phone2" ? mid : hr).add(new THREE.Vector3(0, 0.05, 0.03)); g.rotation.x = -0.75;
    g.add(mesh(new RoundedBoxGeometry(0.085, 0.012, 0.16, 3, 0.006), mat(0x2b2a29, { roughness: 0.4, sheen: 0 })));
    const scr = mesh(new RoundedBoxGeometry(0.074, 0.004, 0.145, 2, 0.002), new THREE.MeshStandardMaterial({ color: 0x9fc0d8, emissive: 0x5a8db5, emissiveIntensity: 0.5, roughness: 0.3 }), false);
    scr.position.y = 0.007; g.add(scr);
  }
}

/** 专注广：身边飘着几件在推的事 */
function cards(world, floaters) {
  const cols = [0x7fa48f, 0xd98b6a, 0x8aa3c7, 0xe6c56f];
  [[0.66, 1.34, 0.05, 0.1], [0.42, 1.72, -0.25, 0.08], [-0.72, 0.98, 0.12, 0.085], [0.82, 0.86, -0.2, 0.07]].forEach(([x, y, z, s], i) => {
    const c = mesh(new RoundedBoxGeometry(s * 1.3, s, s * 0.34, 4, s * 0.14), mat(cols[i], { roughness: 0.6 }), false);
    c.position.set(x, y, z); c.rotation.set(0.3 * i, 0.5 + 0.4 * i, 0.25 - 0.2 * i); world.add(c); floaters.push(c);
  });
}

/** 两只眼睛和一点腮红，跟着头转；睡得少就半闭 */
function face(fig, sk, sleepy) {
  const head = new THREE.Group(), R = sk.Rhd;
  const m4 = new THREE.Matrix4().set(R[0], R[1], R[2], 0, R[3], R[4], R[5], 0, R[6], R[7], R[8], 0, 0, 0, 0, 1);
  head.quaternion.setFromRotationMatrix(m4); head.position.copy(v3(sk.head)); fig.add(head);
  const eyeM = new THREE.MeshStandardMaterial({ color: 0x2a2623, roughness: 0.35 });
  const blush = new THREE.MeshBasicMaterial({ color: 0xf0a59a, transparent: true, opacity: 0.42, depthWrite: false });
  const onFace = (x, y, out) => { const p = new THREE.Vector3(x, y, 0); p.z = HEAD[2] * Math.sqrt(Math.max(0, 1 - (x / HEAD[0]) ** 2 - (y / HEAD[1]) ** 2)) + out; return p; };
  for (const s of [1, -1]) {
    const p = onFace(0.08 * s, sleepy ? -0.02 : -0.012, -0.006);
    const e = new THREE.Mesh(new THREE.SphereGeometry(0.021, 20, 14), eyeM);
    // 睡得少：眼睛眯成一道
    e.position.copy(p); e.lookAt(p.clone().multiplyScalar(2)); e.scale.set(sleepy ? 1.35 : 1, sleepy ? 0.32 : 1.2, 0.55); head.add(e);
    const q = onFace(0.132 * s, -0.075, 0.003);
    const b = new THREE.Mesh(new THREE.CircleGeometry(0.03, 24), blush);
    b.position.copy(q); b.lookAt(q.clone().multiplyScalar(2)); b.scale.set(1.2, 0.75, 1); head.add(b);
  }
}

// ---------- 场景 ----------

/**
 * 画到 canvas 上。返回 { stop, snapshot(w, h), ready }；WebGL 不可用时抛错（由调用处换成静态图）。
 * opts.still：只画一帧（截图、分享用）
 */
export function mount(canvas, code, mods = {}, opts = {}) {
  const night = !opts.light && isDark();
  const r = new THREE.WebGLRenderer({ canvas, antialias: true, alpha: true, preserveDrawingBuffer: !!opts.still });
  const w = canvas.clientWidth || canvas.width, h = canvas.clientHeight || canvas.height;
  r.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2)); r.setSize(w, h, false);
  r.toneMapping = THREE.ACESFilmicToneMapping; r.toneMappingExposure = night ? 1.02 : 0.94; r.outputColorSpace = THREE.SRGBColorSpace;
  r.shadowMap.enabled = true; r.shadowMap.type = THREE.PCFSoftShadowMap;
  const sc = new THREE.Scene();
  const pm = new THREE.PMREMGenerator(r);
  sc.environment = pm.fromScene(new RoomEnvironment(), 0.04).texture; sc.environmentIntensity = 0.5;
  pm.dispose();
  const key = new THREE.DirectionalLight(0xfff1e0, 1.8); key.position.set(-1.4, 4.2, 3.0); key.castShadow = true;
  key.shadow.mapSize.set(1024, 1024); key.shadow.radius = 7; key.shadow.bias = -0.0004; key.shadow.normalBias = 0.01;
  Object.assign(key.shadow.camera, { left: -1.2, right: 1.2, top: 2.1, bottom: -0.5, near: 0.5, far: 9 });
  sc.add(key);
  const rim = new THREE.DirectionalLight(0xdfe8ff, 0.7); rim.position.set(2.4, 2.2, -2.4); sc.add(rim);
  const cam = new THREE.PerspectiveCamera(opts.fov || 26, w / h, 0.1, 50); cam.position.set(1.55, 1.22, 4.9); cam.lookAt(0, 0.74, 0);

  const [t, fo, rh] = (code + "____").slice(0, 4).split("").map((x) => (x === "_" ? "" : x));
  const world = new THREE.Group(); sc.add(world);
  const floaters = [];
  const top = plinth(world, rh, night);
  const ground = mesh(new THREE.PlaneGeometry(12, 12), new THREE.ShadowMaterial({ opacity: night ? 0.2 : 0.08 }), false);
  ground.rotation.x = -Math.PI / 2; ground.position.y = -top - 0.001; sc.add(ground);
  contact(world);
  sky(world, t, floaters);
  if (fo === "W") cards(world, floaters);
  for (const f of floaters) f.userData.y = f.position.y;
  const fig = new THREE.Group(); world.add(fig);
  const pose = poseFor(code, mods), sk = skeleton(pose);
  face(fig, sk, mods.sleepy);
  held(fig, sk, pose.hold);
  const clayM = mat(0xffffff, { vertexColors: true }), hairM = mat(0xffffff, { vertexColors: true, roughness: 0.72, sheen: 0.25 });
  const bodyMesh = mesh(new THREE.BufferGeometry(), clayM), hairMesh = mesh(new THREE.BufferGeometry(), hairM);
  fig.add(bodyMesh, hairMesh);
  let yaw = -0.18, vel = 0, dragging = false, lastX = 0, idleAt = 0, stopped = false;
  world.rotation.y = yaw;
  const draw = () => r.render(sc, cam);
  let lift = null;
  const setMeshes = (m) => {
    if (stopped || !m) return;
    bodyMesh.geometry.dispose(); hairMesh.geometry.dispose();
    bodyMesh.geometry = geometry(m.body); hairMesh.geometry = geometry(m.hair);
    // 脚底贴着底座（粗细两版用同一个高度，换的时候不跳）
    if (lift == null) lift = -bodyMesh.geometry.boundingBox.min.y - 0.004;
    fig.position.y = lift;
    draw();
  };
  // 先出一版粗的（几十毫秒），细的算好再换
  setMeshes(buildMeshes(code, mods, 0.03));
  const ready = meshes(code, mods, 0.012).then(setMeshes);

  const still = opts.still || matchMedia("(prefers-reduced-motion: reduce)").matches;
  let raf = 0, on = true;
  const t0 = performance.now();
  const io = opts.still ? null : new IntersectionObserver(([e]) => { on = e.isIntersecting; });
  if (io) io.observe(canvas);
  // 拖动转身；松手带一点惯性，停 2 秒后接着慢慢自转
  const down = (e) => { dragging = true; lastX = e.clientX; vel = 0; canvas.setPointerCapture(e.pointerId); canvas.style.cursor = "grabbing"; };
  const move = (e) => { if (!dragging) return; const dx = e.clientX - lastX; lastX = e.clientX; yaw += dx * 0.012; vel = dx * 0.012; if (still) { world.rotation.y = yaw; draw(); } };
  const up = () => { if (!dragging) return; dragging = false; idleAt = performance.now(); canvas.style.cursor = "grab"; };
  if (!opts.still) {
    canvas.style.touchAction = "pan-y"; canvas.style.cursor = "grab";
    canvas.addEventListener("pointerdown", down); canvas.addEventListener("pointermove", move);
    canvas.addEventListener("pointerup", up); canvas.addEventListener("pointercancel", up);
  }
  const loop = (now) => {
    if (!canvas.isConnected) return stop();
    if (on) {
      if (!dragging) { vel *= 0.94; yaw += Math.abs(vel) > 0.0005 ? vel : now - idleAt > 2000 ? 0.0035 : 0; }
      world.rotation.y = yaw;
      // 呼吸：3.6 秒一次；飘着的东西上下浮
      const s = (now - t0) / 1000, b = Math.sin(s * Math.PI * 2 / 3.6);
      fig.scale.set(1 - 0.004 * b, 1 + 0.008 * b, 1 - 0.004 * b);
      floaters.forEach((f, i) => { f.position.y = f.userData.y + Math.sin(s * 1.1 + i * 1.7) * 0.02; });
      draw();
    }
    raf = requestAnimationFrame(loop);
  };
  function stop() {
    stopped = true; cancelAnimationFrame(raf); if (io) io.disconnect();
    canvas.removeEventListener("pointerdown", down); canvas.removeEventListener("pointermove", move);
    canvas.removeEventListener("pointerup", up); canvas.removeEventListener("pointercancel", up);
    r.dispose();
  }
  if (!still) raf = requestAnimationFrame(loop);
  /** 按给定尺寸画一张（分享图用），画完恢复 */
  async function snapshot(sw, shh) {
    await ready;
    const keep = world.rotation.y; world.rotation.y = -0.18; fig.scale.set(1, 1, 1);
    for (const f of floaters) f.position.y = f.userData.y;
    draw();
    const out = document.createElement("canvas"); out.width = sw; out.height = shh;
    out.getContext("2d").drawImage(r.domElement, 0, 0, sw, shh);
    world.rotation.y = keep; draw();
    return out;
  }
  return { stop, snapshot, ready };
}
