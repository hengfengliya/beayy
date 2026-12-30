// 16 型共用一份 Blender 模型。部件、配色和动作在这里组合，画像数据留在设备上。
import * as THREE from "three";
import { GLTFLoader } from "three/addons/loaders/GLTFLoader.js";
import { MeshoptDecoder } from "three/addons/libs/meshopt_decoder.module.js";
import keeper from "./compact.glb.gz";

const isDark = () => document.documentElement.dataset.theme === "dark" ||
  (!document.documentElement.dataset.theme && matchMedia("(prefers-color-scheme: dark)").matches);

let source;
async function loadKeeper() {
  if (!source) {
    const loader = new GLTFLoader().setMeshoptDecoder(MeshoptDecoder);
    const stream = new Blob([keeper]).stream().pipeThrough(new DecompressionStream("gzip"));
    source = new Response(stream).arrayBuffer()
      .then((data) => loader.parseAsync(data, ""))
      .then(({ scene }) => new Map(scene.children.map((part) => [part.name, part])))
      .catch((err) => { source = null; throw err; });
  }
  return source;
}

// 脚边和底座下的柔影。颜色预先烘在人物上，日月和便笺不往人脸投影。
function shadow(parent, x, y, z, w, h, opacity) {
  const c = document.createElement("canvas");
  c.width = c.height = 96;
  const ctx = c.getContext("2d"), gr = ctx.createRadialGradient(48, 48, 0, 48, 48, 48);
  gr.addColorStop(0, "rgba(59,32,15,1)");
  gr.addColorStop(.5, "rgba(59,32,15,.55)");
  gr.addColorStop(1, "rgba(59,32,15,0)");
  ctx.fillStyle = gr; ctx.fillRect(0, 0, 96, 96);
  const plane = new THREE.Mesh(new THREE.PlaneGeometry(w, h), new THREE.MeshBasicMaterial({
    map: new THREE.CanvasTexture(c), transparent: true, opacity, depthWrite: false,
  }));
  plane.rotation.x = -Math.PI / 2;
  plane.position.set(x, y, z);
  parent.add(plane);
  return () => { plane.material.map.dispose(); plane.material.dispose(); plane.geometry.dispose(); };
}

function assemble(parts, scene, code, mods) {
  const [time, focus, rhythm, rules] = code || "";
  const walking = rules === "F", reading = focus === "D", wide = focus === "W";
  const varied = rhythm === "V";
  const colors = {
    RuntimeCap: time === "D" ? 0xc66a3a : time === "N" ? 0x284963 : 0x626765,
    RuntimeScarf: mods.accent ?? 0x639b7e,
    RuntimeLeather: mods.sporty ? 0xf15a3c : 0xa65634,
    RuntimeSaddle: mods.sporty ? 0xf5eeda : 0x783b28,
    RuntimeCinnamon: mods.sporty ? 0xfde8c9 : 0xc77d46,
  };
  const world = new THREE.Group(), torso = new THREE.Group(), head = new THREE.Group();
  scene.add(world); world.add(torso); torso.add(head);
  // 绕领口俯仰，手、书和上身作为整体呼吸，脚掌始终在台面上。
  head.position.y = 1.235;
  const materials = new Map();
  function add(name, parent = torso) {
    const obj = parts.get(name).clone();
    obj.traverse((node) => {
      if (!node.isMesh) return;
      const m = node.material;
      if (!materials.has(m)) {
        const copy = m.clone();
        if (colors[m.name] !== undefined) copy.color.setHex(colors[m.name]);
        copy.side = THREE.FrontSide;
        materials.set(m, copy);
      }
      node.material = materials.get(m);
      node.castShadow = parent !== scene && name !== "Wide";
      node.receiveShadow = node.castShadow && parent !== head;
    });
    if (parent === head) obj.position.y -= head.position.y;
    parent.add(obj);
    return obj;
  }
  add("Coat"); add("Scarf"); add("ScarfTrim"); add("Head", head); add("Cap", head);
  const eyes = add("Eyes", head), lids = add("Sleep", head);
  add(walking ? "Step" : "Stand", world);
  add(varied ? "Change" : "Steady", world);
  const sky = time === "N" ? add("Moon", scene) : time === "D" ? add("Sun", scene) : null;
  const plane = wide ? add("Wide") : null;
  const notes = wide ? add("Notes", scene) : null;
  if (wide) { add("Lift"); add(mods.phone ? "PhoneR" : "Drop"); }
  else if (mods.phone) add("Phone");
  else if (reading) add("Read");
  else { add("Relax"); add("Drop"); }
  const disposeShadows = [
    shadow(world, 0, varied ? -.215 : -.108, 0, 1.56, 1.48, .26),
    shadow(world, .132, .001, walking ? .15 : .046, .39, .52, .54),
    shadow(world, -.132, .001, walking ? -.114 : .046, .39, .52, walking ? .15 : .54),
  ];
  const pitch = mods.phone ? .32 : reading ? .207 : wide ? .03 : 0;
  const turn = mods.phone ? (wide ? -.12 : .012) : wide ? .46 : .045;
  const tilt = walking ? -.075 : wide ? -.047 : .018;
  function pose(yaw, seconds) {
    const breath = Math.sin(seconds * 1.71);
    world.rotation.y = yaw;
    head.rotation.set(pitch + breath * .012, turn, tilt);
    torso.position.y = .004 * breath;
    if (sky) sky.position.y = .014 * Math.sin(seconds * 1.15);
    if (plane) plane.position.y = .021 * Math.sin(seconds * 1.66);
    if (notes) notes.position.y = .017 * Math.sin(seconds * 1.32);
    lids.visible = !!mods.sleepy || seconds % 5.7 > 5.55;
    eyes.visible = !lids.visible;
  }
  return { pose, dispose() { materials.forEach((m) => m.dispose()); disposeShadows.forEach((f) => f()); } };
}

/** 同一套镜头用于型卡、分享图和无 WebGL 的备图。 */
export function mount(canvas, code, mods = {}, opts = {}) {
  const night = !opts.light && isDark();
  const r = new THREE.WebGLRenderer({ canvas, antialias: true, alpha: true, preserveDrawingBuffer: !!opts.still });
  const scene = new THREE.Scene();
  const cam = new THREE.OrthographicCamera(-1, 1, 1, -1, .1, 20);
  const center = code?.[2] === "V" ? .807 : .859;
  cam.position.set(0, center + 1.06, 7); cam.lookAt(0, center, 0);
  r.setPixelRatio(opts.still ? 1 : Math.min(window.devicePixelRatio || 1, 2));
  r.toneMapping = THREE.ACESFilmicToneMapping; r.toneMappingExposure = 1.07;
  r.shadowMap.enabled = true; r.shadowMap.type = THREE.PCFSoftShadowMap;
  const key = new THREE.DirectionalLight(0xffefd9, 1.85);
  key.position.set(-3, 5, 3.8); key.castShadow = true;
  key.shadow.mapSize.set(1024, 1024); key.shadow.bias = -.0003; key.shadow.normalBias = .007;
  Object.assign(key.shadow.camera, { left: -1.55, right: 1.55, top: 2.2, bottom: -.74, near: 3, far: 10 });
  const fill = new THREE.DirectionalLight(0xe5efff, .91); fill.position.set(2, 1, 3);
  const rim = new THREE.DirectionalLight(0xffead2, 1.98); rim.position.set(2.6, 3.6, -3.8);
  scene.add(key, fill, rim, new THREE.HemisphereLight(0xfffafa, 0xffdcc3, night ? 1.62 : 1.45));

  const reduced = opts.still || matchMedia("(prefers-reduced-motion: reduce)").matches;
  const front = code?.[1] === "W" && !mods.phone ? -.335 : -.258;
  let yaw = front, speed = 0, lastX = 0, dragging = false, visible = true, stopped = false;
  let figure, frame = 0, last = 0, elapsed = 0, idleAt = 0;
  function draw(angle = yaw, time = elapsed) {
    if (!figure || stopped) return;
    figure.pose(angle, time); r.render(scene, cam);
  }
  function resize() {
    const w = canvas.clientWidth || canvas.width, h = canvas.clientHeight || canvas.height;
    if (!w || !h) return;
    const aspect = w / h, half = Math.max(code?.[2] === "V" ? 1.184 : 1.135, .942 / aspect);
    Object.assign(cam, { left: -half * aspect, right: half * aspect, top: half, bottom: -half });
    cam.updateProjectionMatrix();
    r.setSize(w, h, false); draw();
  }
  function tick(now) {
    frame = 0;
    if (!canvas.isConnected) return stop();
    if (!visible || stopped) return;
    const dt = Math.min((now - last) / 1000, .06);
    if (dt >= 1 / 32) {
      last = now; elapsed += dt;
      if (!dragging) {
        speed *= Math.exp(-4.9 * dt);
        yaw += speed * dt;
        // 松手后先停在用户选的角度，再缓慢回正。闲置时只轻摆，不把背面留给刚打开页面的人。
        if (now > idleAt) {
          const delta = front + .18 * Math.sin(elapsed * .59) - yaw;
          yaw += Math.atan2(Math.sin(delta), Math.cos(delta)) * (1 - Math.exp(-1.68 * dt));
        }
      }
      draw();
    }
    frame = requestAnimationFrame(tick);
  }
  function resume() {
    if (figure && !reduced && !stopped && visible && !frame) frame = requestAnimationFrame(tick);
  }
  const io = opts.still ? null : new IntersectionObserver(([entry]) => {
    visible = entry.isIntersecting; resume();
  });
  const ro = opts.still ? null : new ResizeObserver(resize);
  const down = (e) => {
    dragging = true; lastX = e.clientX; speed = 0;
    canvas.setPointerCapture(e.pointerId); canvas.style.cursor = "grabbing";
  };
  const move = (e) => {
    if (!dragging) return;
    const diff = (e.clientX - lastX) * .014;
    yaw += diff; speed = Math.max(-3, Math.min(3, diff * 30)); lastX = e.clientX;
    if (reduced) draw();
  };
  const up = () => {
    dragging = false; idleAt = performance.now() + 2700; canvas.style.cursor = "grab";
  };
  const events = { pointerdown: down, pointermove: move, pointerup: up, pointercancel: up };
  if (!opts.still) {
    canvas.style.touchAction = "pan-y"; canvas.style.cursor = "grab";
    Object.entries(events).forEach(([name, cb]) => canvas.addEventListener(name, cb));
    io.observe(canvas); ro.observe(canvas);
  }
  resize();
  const ready = loadKeeper().then((model) => {
    if (stopped) return;
    figure = assemble(model, scene, code, mods);
    draw(); resume();
  }).catch((err) => { stop(); throw err; });

  function stop() {
    if (stopped) return;
    stopped = true; cancelAnimationFrame(frame); io?.disconnect(); ro?.disconnect();
    Object.entries(events).forEach(([name, cb]) => canvas.removeEventListener(name, cb));
    figure?.dispose(); key.shadow.dispose(); r.dispose(); r.forceContextLoss();
  }
  async function snapshot(w, h) {
    await ready;
    draw(front, 0);
    const out = document.createElement("canvas"); out.width = w; out.height = h;
    out.getContext("2d").drawImage(canvas, 0, 0, w, h);
    if (!opts.still) draw();
    return out;
  }
  return { stop, snapshot, ready };
}
