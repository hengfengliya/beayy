// 智能体页：一天 24 小时是一张唱片，每个会话占一圈里的一段弧。数据是 get_agents 的一份（app/src-tauri/src/agents.rs）。
// 先答「现在谁在等你」，再看这一天，最后是每个会话。弧、标签环、清单里同一个项目同一种颜色。
// 指针就是钟：h（0–24）是唯一的进度，弧亮到哪、盘面转到哪、标签上的钟都从它算；弧和钟点不转，转的是盘面的光和灰。
//
// 唱片的样子参考 Dayflow 的 agent playback：盘面的打光（两瓣沿纹路抹开的高光、压纹、曲目间隔、空白圈、盘沿）照它 scene.ts 的
// 着色器改写成 JS，唱片参数取自 vinylvariants.ts，Codex 的图形取自 openai-mark.svg。没有引入 three.js。
//   Dayflow — MIT License, Copyright (c) 2026 Dayflow（许可全文见 app/THIRD_PARTY_NOTICES.md）

const AG = {
  /** 项目名：文件夹前面的编号（「12 Alpha」）不念出来 */
  pj: (s) => String(s || "").replace(/^\d{2}(\.\d+)? +(?=\S)/, ""),
  /** 它说的话：去掉 Markdown 记号，只留字 */
  plain: (s) => String(s || "").replace(/!?\[([^\]]*)\]\([^)]*\)?/g, "$1").replace(/\*\*|__|`+|^#+ |(\s)#+ /g, "$1").trim(),
  /** 项目的颜色：在黑盘和浅底上都分得开；橙红留给「等你」，不进这里 */
  hues: ["#46c28e", "#5b9df7", "#f2b544", "#ef86b6", "#a08bf5", "#3cc3cf", "#b3cf52"], rest: "#a7b0ab",
  /** 名字 → 第几种颜色，记在本机，隔天还是同一种；今天撞了的换一种空着的，超过 7 个的归灰 */
  paint(names) {
    let mem = {};
    try { mem = JSON.parse(localStorage.getItem("ag-hues") || "{}"); } catch (e) {}
    const used = new Set(), out = new Map(), later = [];
    for (const n of names) { const i = mem[n]; if (Number.isInteger(i) && i < AG.hues.length && !used.has(i)) { used.add(i); out.set(n, AG.hues[i]); } else later.push(n); }
    for (const n of later) { const i = AG.hues.findIndex((_, k) => !used.has(k)); if (i < 0) { out.set(n, AG.rest); continue; } used.add(i); mem[n] = i; out.set(n, AG.hues[i]); }
    try { localStorage.setItem("ag-hues", JSON.stringify(mem)); } catch (e) {}
    return out;
  },
  knot: "M1107.3 299.1c-197.999 0-373.9 127.3-435.2 315.3L650 743.5v427.9c0 21.4 11 40.4 29.4 51.4l344.5 198.515V833.3h.1v-27.9L1372.7 604c33.715-19.52 70.44-32.857 108.47-39.828L1447.6 450.3C1361 353.5 1237.1 298.5 1107.3 299.1zm0 117.5-.6.6c79.699 0 156.3 27.5 217.6 78.4-2.5 1.2-7.4 4.3-11 6.1L952.8 709.3c-18.4 10.4-29.4 30-29.4 51.4V1248l-155.1-89.4V755.8c-.1-187.099 151.601-338.9 339-339.2z",
  burst: Array.from({ length: 10 }, (_, i) => { const a = i * Math.PI / 5 + .16, r = [1, .84, .96, .88, .92][i % 5]; return `M0 0L${(Math.sin(a) * r).toFixed(3)} ${(-Math.cos(a) * r).toFixed(3)}`; }).join(""),
  /** 应用的记号：Claude 是放射，Codex 是结。c＝垫在下面的项目色 */
  mark(app, c = "") {
    const g = app === "codex" ? `<g transform="translate(-1.02 -1.02) scale(.000848)" fill="currentColor">${[0, 60, 120, 180, 240, 300].map((r) => `<path transform="rotate(${r} 1203 1203)" d="${AG.knot}"/>`).join("")}</g>` : `<path d="${AG.burst}" fill="none" stroke="currentColor" stroke-width=".25" stroke-linecap="round"/>`;
    return `<svg class="ag-mk${c ? " on" : ""}" viewBox="-1.1 -1.1 2.2 2.2"${c ? ` style="--c:${c}"` : ""} aria-hidden="true">${g}</svg>`;
  },
  appName: (a) => (a === "codex" ? "Codex" : "Claude"),
  clock: (h) => { const m = Math.floor(Math.min(24, Math.max(0, h)) * 60 + 1e-6); return `${Math.floor(m / 60)}:${pad2(m % 60)}`; },
  ease: { out: (x) => 1 - (1 - x) ** 3, io: (x) => (1 - Math.cos(Math.PI * x)) / 2, lin: (x) => x },
};

/** 一天的会话算成盘面上的东西：钟点、第几圈、颜色；圈按总时长排，长的在外 */
function agModel(d) {
  const at = (iso) => { const t = new Date(iso), k = localDay(t); return k < d.date ? 0 : k > d.date ? 24 : t.getHours() + t.getMinutes() / 60 + t.getSeconds() / 3600; };
  const spans = (xs, join) => { const out = []; for (const x of xs || []) { const a = at(x[0]), b = Math.max(at(x[1]), a + .004), z = out[out.length - 1]; if (z && a - z[1] < join) z[1] = Math.max(z[1], b); else out.push([a, b]); } return out; };
  const hue = AG.paint((d.projects || []).map((p) => p.name)), now = d.now ? at(d.now) : null;
  const all = d.threads.map((t) => {
    const work = spans(t.work, .02), wait = spans(t.wait, 0), a = at(t.start), b = Math.max(at(t.end), ...work.map((x) => x[1]), ...wait.map((x) => x[1]), a + .01);
    return { id: t.id, t, a, b, work, wait, c: hue.get(t.project) || AG.rest, lane: 0 };
  });
  const lanes = [];
  for (const x of [...all].sort((p, q) => p.a - q.a)) { let l = lanes.find((y) => y.end + .2 < x.a); if (!l) lanes.push(l = { end: 0, sum: 0, xs: [] }); l.end = x.b; l.sum += x.b - x.a; l.xs.push(x); }
  lanes.sort((p, q) => q.sum - p.sum).forEach((l, i) => l.xs.forEach((x) => (x.lane = i)));
  // 盘沿的刻度：5 分钟一根，那时几个在干就多长
  const busy = Array.from({ length: 288 }, (_, i) => { const p = i / 12, q = p + 1 / 12; return all.filter((x) => x.work.some((w) => w[0] < q && w[1] > p)).length; });
  return { d, all, by: new Map(all.map((x) => [x.id, x])), hue, now, end: now == null ? 24 : now, lanes: lanes.length, busy, peakAt: d.peak && d.peak.at ? at(d.peak.at) : null, total: Math.max(1, d.sec) };
}
const agBusyAt = (x, k, h) => x[k].some((w) => w[0] <= h && h < w[1]);
const agDone = (x, h) => x.work.reduce((n, w) => n + Math.max(0, Math.min(w[1], h) - w[0]), 0);

/** 盘面：一次画好，之后不重算。半径换成 Dayflow 的单位（盘沿 488），光按角度、纹路按半径各查一张表 */
function agVinyl(cv, R, dpr, G) {
  const px = Math.round(R * 2 * dpr), c = px / 2, u = 488 / c, ctx = cv.getContext("2d");
  cv.width = cv.height = px;
  const img = ctx.createImageData(px, px), D = img.data, ss = (a, b, x) => { const t = Math.min(1, Math.max(0, (x - a) / (b - a))); return t * t * (3 - 2 * t); };
  const NA = 4096, spec = new Float32Array(NA + 1), NR = Math.ceil(c * 4) + 8, base = new Float32Array(NR), lit = new Float32Array(NR), cut = new Float32Array(NR), lip = new Float32Array(NR);
  for (let i = 0; i <= NA; i++) { const a = i / NA * Math.PI * 2, k = Math.abs(Math.cos(a - .66)), k2 = Math.abs(Math.cos(a - 2.02)); spec[i] = k ** 8 + k * k * .24 + k2 ** 14 * .42; }
  const r0 = G.rIn / R * 488, r1 = 458, label = G.rLabel / R * 488, step = G.step / R * 488, top = G.rOut / R * 488;
  for (let i = 0; i < NR; i++) {
    const r = i / 4 * u, band = ss(r0 - 14, r0 - 8, r) * (1 - ss(r1, r1 + 6, r)), pitch = 2.9 * (1 + .11 * Math.sin(r * .0115)), relief = Math.cos((r / pitch % 1) * Math.PI * 2) * (1 - ss(pitch * .3, pitch * .72, u));
    const prof = ss(r0 - 70, r0 + 80, r) * (1 - .4 * ss(r1 - 90, r1 + 10, r)), gap = ss(.74, .98, Math.sin(r * .0431) * .6 + Math.sin(r * .0177 + 2.1) * .4) * band;
    const li = (top - r) / step, near = Math.abs(li - Math.round(li)) * step, on = li > -.5 && li < G.count - .5 ? 1 - ss(step * .3 - 1.2, step * .3 + 1.2, near) : 0;
    const dead = ss(label - 2, label + 12, r) * (1 - ss(r0 - 18, r0 - 8, r));
    base[i] = .022 + band * .022 + on * .058;
    lit[i] = prof * (.25 + band * relief * .22 + gap * .3) * band + dead * .3;
    cut[i] = Math.max(0, -relief) * band * prof * .3;
    lip[i] = r < 466 ? 0 : ss(466, 474, r) * (1 - ss(478, 483, r)) * .34 + ss(480, 483, r) * (1 - ss(485, 488, r)) * .95;
    if (Math.abs(r - label) < 14) base[i] *= 1 - Math.exp(-Math.abs(r - label) / 4) * .6;
  }
  const dust = new Float32Array(4096); let sd = 11; for (let i = 0; i < 4096; i++) dust[i] = .9 + .2 * ((sd = sd * 16807 % 2147483647) / 2147483647);
  for (let y = 0, p = 0; y < px; y++) for (let x = 0; x < px; x++, p += 4) {
    const dx = x + .5 - c, dy = y + .5 - c, r = Math.sqrt(dx * dx + dy * dy);
    if (r > c) continue;
    let a = Math.atan2(dx, -dy); if (a < 0) a += Math.PI * 2;
    const i = Math.round(r * 4), s = spec[a / (Math.PI * 2) * NA | 0], n = Math.imul(r * u * 2.1 | 0, 374761393) ^ Math.imul(a * 340 | 0, 668265263), l = Math.min(1, s * lit[i] * dust[(n ^ n >>> 13) & 4095]);
    let v = base[i] + (.77 - base[i]) * l; v *= 1 - cut[i] * s; v += (.8 - v) * lip[i] * Math.min(1, .1 + s);
    D[p] = v * 243; D[p + 1] = v * 255; D[p + 2] = v * 250; D[p + 3] = 255 * Math.min(1, c - r);
  }
  ctx.putImageData(img, 0, 0);
}

/** 跟着指针转的那层：几道细长的反光和灰点，静止时几乎看不见 */
function agDust(cv, R, dpr, G) {
  const px = Math.round(R * 2 * dpr), ctx = cv.getContext("2d"); let sd = 5; const rnd = () => (sd = sd * 16807 % 2147483647) / 2147483647;
  cv.width = cv.height = px; ctx.scale(dpr, dpr); ctx.translate(R, R); ctx.lineCap = "round";
  for (let i = 0; i < 90; i++) { const r = G.rLabel * 1.1 + rnd() * (R * .93 - G.rLabel * 1.1), a = rnd() * 7, l = .03 + rnd() * rnd() * .5; ctx.strokeStyle = `rgba(225,238,232,${(.03 + rnd() * .1).toFixed(3)})`; ctx.lineWidth = .5 + rnd() * .6; ctx.beginPath(); ctx.arc(0, 0, r, a, a + l); ctx.stroke(); }
}

/** 唱片：画、放、拖、指哪亮哪。on.focus(ids, one) 告诉清单谁亮着，on.active(ids) 告诉它这一刻谁在干 */
function agDisc(stage, on) {
  const $ = (s) => stage.querySelector(s), cv = $(".ag-arcs"), ctx = cv.getContext("2d"), lit = document.createElement("canvas"), calm = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const TAU = Math.PI * 2, clamp = (x, a, b) => Math.min(b, Math.max(a, x)), mix = (a, b, k) => a + (b - a) * k;
  const st = { h: 0, m: 0, f: 0, intro: 1 };   // 指针、是不是在看某一刻、有没有亮着谁、开场
  let M = null, G = null, W = 0, H = 0, dpr = 1, raf = 0, last = 0, v = 0, playing = false, drag = null, focus = new Set(), pin = null, tw = new Map(), ink = {}, sayAt = "", acts = "";
  const knot = new Path2D(), burst = new Path2D(AG.burst);
  for (let i = 0; i < 6; i++) knot.addPath(new Path2D(AG.knot), new DOMMatrix().translate(1203, 1203).rotate(i * 60).translate(-1203, -1203));

  const ang = (h) => h / 24 * TAU - Math.PI / 2, rad = (x) => G.rOut - x.lane * G.step, pt = (h, r) => [Math.cos(ang(h)) * r, Math.sin(ang(h)) * r];
  const colors = () => { const s = getComputedStyle(stage); ink = { a: s.getPropertyValue("--ink-4").trim() || "#999", b: s.getPropertyValue("--brand").trim() || "#4f7f69" }; };

  function mark(c, x, h) {
    const [px, py] = pt(h, rad(x)), r = G.mk;
    c.save(); c.translate(px, py);
    c.fillStyle = "#0b0e0d"; c.beginPath(); c.arc(0, 0, r + 1.5, 0, TAU); c.fill();
    c.fillStyle = x.c; c.beginPath(); c.arc(0, 0, r, 0, TAU); c.fill();
    c.fillStyle = c.strokeStyle = "#10201a";
    if (x.t.app === "codex") { const k = r * .7 / 1203; c.scale(k, k); c.translate(-1203, -1203); c.fill(knot); }
    else { c.scale(r * .66, r * .66); c.lineWidth = .27; c.lineCap = "round"; c.setLineDash([]); c.stroke(burst); }
    c.restore();
  }
  /** 一个会话画到 to 为止。实的是在干，点的是停着等你，中间搁下的只留一根细线 */
  function thread(c, x, to, glow) {
    const r = rad(x), w = G.w, A = c.globalAlpha;
    // 同一种笔的几段一次描完：分开描，交叠的地方会亮出一串珠子
    const line = (xs, lw, al, skip = 0) => { c.lineWidth = lw; c.globalAlpha = A * al; c.beginPath(); for (let [a, b] of xs) { a += skip; b = Math.min(b, to); if (b <= a) continue; c.moveTo(Math.cos(ang(a)) * r, Math.sin(ang(a)) * r); c.arc(0, 0, r, ang(a), ang(b)); } c.stroke(); };
    c.strokeStyle = x.c; c.setLineDash([]); c.lineCap = "round";
    line([[x.a, x.b]], 1, .22);
    if (glow) { line(x.work, w * 3.2, .09 * glow); line(x.work, w * 2, .16 * glow); }
    c.setLineDash([.01, w * .78]); line(x.wait, w * .36, .85, w * .5 / r / TAU * 24);
    c.setLineDash([]); line(x.work, w, 1);
    c.globalAlpha = A; mark(c, x, Math.min(x.b, to));
  }
  /** 全亮的那张先画好，播放时每帧只裁一刀贴上去 */
  function bake() {
    lit.width = cv.width; lit.height = cv.height;
    const c = lit.getContext("2d"); c.setTransform(dpr, 0, 0, dpr, W / 2 * dpr, H / 2 * dpr);
    for (const x of M.all) thread(c, x, 99, .8);
  }
  const wedge = (a, b, r, fn) => { if (b - a < 1e-4) return; ctx.save(); ctx.beginPath(); ctx.moveTo(0, 0); ctx.arc(0, 0, r, ang(a), ang(b)); ctx.closePath(); ctx.clip(); fn(); ctx.restore(); };
  const stamp = (al) => { ctx.globalAlpha = al; ctx.drawImage(lit, -W / 2, -H / 2, W, H); ctx.globalAlpha = 1; };

  function draw() {
    ctx.setTransform(dpr, 0, 0, dpr, 0, 0); ctx.clearRect(0, 0, W, H); ctx.translate(W / 2, H / 2);
    const { h, m, f, intro } = st, grow = AG.ease.out(clamp(intro * 1.4, 0, 1));
    // 刻度：指针走到哪，那几根跳一下
    ctx.lineCap = "butt";
    for (const pass of [0, 1]) {
      ctx.strokeStyle = pass ? ink.b : ink.a; ctx.lineWidth = 1.5; ctx.beginPath();
      for (let i = 0; i < 288; i++) {
        const n = M.busy[i], q = (i + .5) / 12; if (!!n !== !!pass) continue;
        const hop = m && Math.abs(q - h) < .7 ? (1 - (Math.abs(q - h) / .7) ** 2) ** 2 * m * (n ? 6 : 2) : 0, len = ((i % 12 ? 3 : 6) + n / G.most * G.fr * .72) * grow + hop, a = ang(q), r = G.R + 6, x = Math.cos(a), y = Math.sin(a);
        ctx.moveTo(x * r, y * r); ctx.lineTo(x * (r + len), y * (r + len));
      }
      ctx.globalAlpha = pass ? .85 : .55; ctx.stroke();
    }
    ctx.globalAlpha = 1;
    // 今天还没到的钟点压暗
    if (M.now != null && M.now < 23.9) { ctx.fillStyle = "rgba(6,9,8,.5)"; ctx.beginPath(); ctx.arc(0, 0, G.R * .955, ang(M.now), ang(24)); ctx.arc(0, 0, G.rLabel * 1.02, ang(24), ang(M.now), true); ctx.fill(); }
    const dim = mix(1, .16, f), R = G.R + 2;
    if (intro < 1) {
      const n = Math.max(1, M.all.length - 1);
      M.all.forEach((x, i) => { const p = AG.ease.out(clamp((intro - i / n * .4) / .58, 0, 1)); if (p > 0) thread(ctx, x, mix(x.a, x.b, p) + .002, .8 * p); });
    } else if (m < .002) stamp(dim);
    else {
      wedge(0, h, R, () => stamp(dim * mix(1, .74, m))); wedge(h, 24, R, () => stamp(dim * mix(1, .17, m)));
      for (const x of M.all) if (x.a <= h && h < x.b) { ctx.globalAlpha = m * dim; thread(ctx, x, h, 1.25); ctx.globalAlpha = 1; }
    }
    if (f > .002) for (const id of focus) { const x = M.by.get(id); if (x) { ctx.globalAlpha = f; thread(ctx, x, 99, 1.6); ctx.globalAlpha = 1; } }
    const deg = `rotate(${(h * 15).toFixed(3)}deg)`;
    $(".ag-arm").style.transform = $(".ag-head").style.transform = deg;
    $(".ag-spin").style.transform = `rotate(${(h * 78 + (1 - AG.ease.out(intro)) * -150).toFixed(2)}deg)`;
    $(".ag-trail").style.opacity = clamp(v / .5, 0, 1).toFixed(3);
    ring(m, h); tell(h, m);
  }

  /** 标签：外圈是各项目，随着指针攒起来；里圈是 Claude 和 Codex */
  let segs = [];
  function ring(m, h) {
    const T = M.total, gap = .012; let a = 0;
    for (const s of segs) {
      const full = s.sec / T, k = m < .002 ? full : mix(full, Math.min(full, s.xs.reduce((n, x) => n + agDone(x, h), 0) * 3600 / T), m), L = 86.5 * TAU, g = k > gap * 1.5 && segs.length > 1 ? gap : 0;
      s.el.style.strokeDasharray = `${Math.max(0, k - g) * L} ${L}`; s.el.style.strokeDashoffset = `${-(a + g / 2) * L}`; a += k;
    }
  }
  /** 标签上的钟和这一刻的人数，分钟变了才改字 */
  function tell(h, m) {
    const key = m > .01 ? AG.clock(h) : "";
    if (key === sayAt) return; sayAt = key;
    const w = M.all.filter((x) => agBusyAt(x, "work", h)), q = M.all.filter((x) => agBusyAt(x, "wait", h));
    if (key) { $(".ag-clk").textContent = key; $(".ag-n1").textContent = w.length ? tr("{n} 个在干", { n: w.length }) : ""; $(".ag-n2").textContent = q.length ? tr("{n} 个等你", { n: q.length }) : ""; stage.setAttribute("aria-valuetext", key); }
    stage.setAttribute("aria-valuenow", Math.round(h * 60));
    const ids = key ? w.map((x) => x.id) : [], s = ids.join();
    if (s !== acts) { acts = s; on.active(ids); }
  }

  // ---------- 走 ----------
  const to = (k, val, ms, ease = "out", done) => { if (calm) ms = Math.min(ms, 1); tw.set(k, { a: st[k], b: val, t: 0, ms, e: AG.ease[ease], done }); wake(); };
  const wake = () => { if (!raf) { last = performance.now(); raf = requestAnimationFrame(frame); } };
  function frame(t) {
    raf = 0; if (!document.body.contains(stage)) return on.gone();
    const dt = clamp(t - last, 0, 50); last = t; const was = st.h;
    for (const [k, x] of [...tw]) { x.t += dt; const p = x.ms ? Math.min(1, x.t / x.ms) : 1; st[k] = mix(x.a, x.b, x.e(p)); if (p >= 1) { tw.delete(k); x.done && x.done(); } }
    if (playing && !tw.has("h")) {
      // 有人干活时慢慢走，没人的钟点快进；快慢是渐变的，到头前减速
      const hot = M.all.some((x) => x.a < st.h + .35 && x.b > st.h), want = Math.min(hot ? G.pace : 7, (M.end - st.h) * 3.2 + .06);
      speed += (want - speed) * (1 - Math.exp(-dt / 200)); st.h = Math.min(M.end, st.h + speed * dt / 1000);
      if (st.h >= M.end - .004) { st.h = M.end; stop(); to("m", 0, 600, "io"); timed(false); }
    }
    if (drag && drag.on) st.h += (drag.to - st.h) * (1 - Math.exp(-dt / 40));
    const now = dt ? Math.abs(st.h - was) / dt * 1000 : 0; v += (now - v) * (1 - Math.exp(-dt / 120));
    draw();
    if (tw.size || playing || drag && drag.on || v > .01) raf = requestAnimationFrame(frame); else { v = 0; $(".ag-trail").style.opacity = 0; }
  }
  let speed = 0;
  const icon = () => { const b = $(".ag-play"), s = playing ? tr("暂停") : tr("播放这一天"); b.innerHTML = playing ? MI.pause : MI.play; b.setAttribute("aria-label", s); stage.classList.toggle("playing", playing); };
  const timed = (x) => stage.classList.toggle("timed", x);
  const stop = () => { playing = false; speed = 0; icon(); };
  function play() {
    if (playing) { stop(); wake(); return; }
    clear(); timed(true); playing = true; speed = 0; icon();
    if (st.m > .5 && st.h < M.end - .05) return wake();
    // 从头放：指针顺着走到 24 点，那里就是 0 点，不倒退也不跳
    const go = () => { st.h = 0; to("m", 1, 500, "io"); };
    if (st.h > 23.99) go(); else { timed(false); to("h", 24, 300 + (24 - st.h) * 65, "io", () => { timed(true); go(); }); }
  }
  /** 回到全天：指针顺着走到头 */
  const rest = () => { stop(); if (st.m < .01 && !tw.has("m")) return; timed(false); to("m", 0, 500, "io"); to("h", M.end, 250 + (M.end - st.h) * 40, "io"); };
  const seek = (h) => { stop(); clear(); timed(true); to("m", 1, 300); to("h", clamp(h, 0, M.end), 300 + Math.abs(h - st.h) * 60, "io"); };

  // ---------- 指和点 ----------
  function hit(e) {
    const b = stage.getBoundingClientRect(), x = e.clientX - b.left - W / 2, y = e.clientY - b.top - H / 2, r = Math.hypot(x, y), h = ((Math.atan2(x, -y) / TAU + 1) % 1) * 24;
    let best = null, bd = 1e9;
    for (const q of M.all) { const pad = 7 / r / TAU * 24, d = Math.abs(rad(q) - r), away = Math.max(0, q.a - h, h - q.b); if (d < Math.max(6, G.step * .55) && away < pad && d + away * 40 < bd) { bd = d + away * 40; best = q; } }
    return { r, h, x: best };
  }
  function show(ids, one) {
    const s = new Set(ids); if (s.size === focus.size && [...s].every((x) => focus.has(x))) return;
    if (s.size) { focus = s; to("f", 1, 140); } else to("f", 0, 180, "out", () => { focus = new Set(); });
    stage.classList.toggle("focus", !!s.size); on.focus(s); card(one && s.size === 1 ? M.by.get([...s][0]) : null);
    if (!s.size) focus = new Set(focus);
  }
  const clear = () => { pin = null; show([]); };
  const point = (id) => { if (!playing && !(drag && drag.on)) show(id ? [id] : pin ? [pin] : [], true); };
  const press = (id) => { if (playing) rest(); pin = pin === id ? null : id; show(pin ? [pin] : [], true); };

  /** 说明卡：放在最不挡这条弧的地方 */
  function card(x) {
    const el = $(".ag-card"); if (!x) { el.hidden = true; return; }
    const t = x.t, say = (k, s) => (s ? `<div><dt>${esc(k)}</dt><dd>${esc(s)}</dd></div>` : "");
    el.innerHTML = `<b>${esc(t.title)}</b><p><i style="--c:${x.c}"></i>${esc(AG.pj(t.project))}<span>${hm(t.start)}–${hm(t.end)}</span><span>${spanText(t.sec)}</span></p><dl>${say(tr("你"), t.ask)}${say(AG.appName(t.app), AG.plain(t.last))}</dl>`;
    el.hidden = false;
    const w = el.offsetWidth, hh = el.offsetHeight, pts = []; for (let i = 0; i <= 24; i++) pts.push(pt(mix(x.a, x.b, i / 24), rad(x)));
    let best = null, bs = 1e9; const mid = pt(x.b, rad(x));
    for (let i = 0; i < 16; i++) for (const k of [16, 60, 120, 190]) {
      const a = i / 16 * TAU, cx = clamp(mid[0] + Math.cos(a) * (w / 2 + k), -W / 2 + w / 2, W / 2 - w / 2), cy = clamp(mid[1] + Math.sin(a) * (hh / 2 + k), -H / 2 + hh / 2, H / 2 - hh / 2);
      const over = pts.filter(([p, q]) => Math.abs(p - cx) < w / 2 + 10 && Math.abs(q - cy) < hh / 2 + 10).length, s = over * 60 + Math.hypot(cx - mid[0], cy - mid[1]) + (Math.hypot(Math.max(0, Math.abs(cx) - w / 2), Math.max(0, Math.abs(cy) - hh / 2)) < G.rLabel + 6 ? 400 : 0);
      if (s < bs) { bs = s; best = [cx, cy]; }
    }
    el.style.left = `${(W / 2 + best[0] - w / 2).toFixed(1)}px`; el.style.top = `${(H / 2 + best[1] - hh / 2).toFixed(1)}px`;
  }

  stage.onpointerdown = (e) => {
    if (e.button || !M.all.length || e.target.closest("button, .ag-card")) return;
    const p = hit(e); if (p.r > G.R + G.fr + 8 || p.r < G.rLabel) return;
    drag = { x: e.clientX, y: e.clientY, on: false, at: p, to: st.h }; stage.setPointerCapture(e.pointerId);
  };
  stage.onpointermove = (e) => {
    if (drag) {
      if (!drag.on && Math.hypot(e.clientX - drag.x, e.clientY - drag.y) > 4) { drag.on = true; drag.to = Math.min(drag.at.h, M.end); stop(); clear(); tw.delete("h"); timed(true); to("m", 1, 250); stage.classList.add("drag"); }
      if (drag.on) { const { h } = hit(e); if (h <= M.end && Math.abs(h - drag.to) < 7) drag.to = h; else if (Math.min(h - M.end, 24 - h) >= 0 || Math.abs(h - drag.to) >= 7) drag.to = drag.to > M.end / 2 ? M.end : 0; wake(); }
      return;
    }
    if (playing || e.target.closest(".ag-card, button")) return;
    const seg = e.target.closest("[data-pj]"); if (seg) { const s = segs[+seg.dataset.pj]; stage.style.cursor = ""; return show(s.xs.map((x) => x.id)); }
    const p = hit(e); stage.style.cursor = p.x ? "pointer" : p.r < G.R + G.fr && p.r > G.rLabel && M.all.length ? "grab" : ""; point(p.x && p.x.id);
  };
  const up = (e) => {
    const g = drag; drag = null; stage.classList.remove("drag"); if (!g) return;
    if (g.on) { if (e.type === "pointerup" && st.h > M.end - .06) rest(); wake(); }
    else if (e.type === "pointerup") g.at.x ? press(g.at.x.id) : pin ? clear() : rest();
  };
  stage.onpointerup = stage.onpointercancel = up;
  stage.onpointerleave = () => { if (!drag) point(null); };
  stage.onkeydown = (e) => {
    if (!M.all.length) return;
    if (e.key === "Escape") { clear(); rest(); }
    else if (e.key === " " && e.target === stage) { e.preventDefault(); play(); }
    else if (/^Arrow/.test(e.key) && e.target === stage) { e.preventDefault(); const k = /Right|Up/.test(e.key) ? .25 : -.25; stop(); clear(); timed(true); to("m", 1, 200); to("h", clamp((tw.has("h") ? tw.get("h").b : st.h) + k, 0, M.end), 160); }
  };
  $(".ag-play").onclick = play;

  // ---------- 摆 ----------
  function layout() {
    W = stage.clientWidth; H = stage.clientHeight; dpr = Math.min(3, devicePixelRatio || 1);
    const fr = 20, R = Math.max(120, Math.floor(Math.min((W - 2 * (fr + 44)) / 2, (H - 2 * (fr + 28)) / 2))), count = Math.max(5, M.lanes), room = R * .375, step = Math.min(R * .064, room / count);
    G = { R, fr, count, step, rOut: R * .932 - step * .5 + R * .012, rLabel: R * .315, w: Math.max(2, Math.min(R * .031, step * .56)), mk: clamp(step * .48, 3.6, 9), most: Math.max(3, ...M.busy) };
    G.rIn = G.rOut - (count - 1) * step - step * .5;
    // 有人干活的钟点一共走 18 秒左右
    G.pace = clamp(M.busy.filter(Boolean).length / 12 / 18, .35, 1.1);
    cv.width = Math.round(W * dpr); cv.height = Math.round(H * dpr);
    stage.style.setProperty("--R", `${R}px`);
    agVinyl($(".ag-vinyl"), R, dpr, G); agDust($(".ag-dust"), R, dpr, G);
    const lab = (h) => { const a = ang(h), r = R + fr + 20; return `<span style="left:${(W / 2 + Math.cos(a) * (r + 6)).toFixed(1)}px;top:${(H / 2 + Math.sin(a) * r).toFixed(1)}px">${h}:00</span>`; };
    $(".ag-hrs").innerHTML = Array.from({ length: 12 }, (_, i) => lab(i * 2)).join("");
    // 停在这一刻的几个：等你的一圈橙，在干的一圈本色
    $(".ag-live").innerHTML = M.all.filter((x) => x.t.state).map((x) => { const [a, b] = pt(x.b, rad(x)); return `<i class="${x.t.state === "waiting" ? "wait" : ""}" style="left:${(W / 2 + a).toFixed(1)}px;top:${(H / 2 + b).toFixed(1)}px;--r:${G.mk.toFixed(1)}px${x.t.state === "waiting" ? "" : `;--c:${x.c}`}"></i>`; }).join("");
    label(); colors(); bake();
  }
  function label() {
    const d = M.d, ps = (d.projects || []).filter((p) => p.sec > 0), known = ps.filter((p) => M.hue.get(p.name) !== AG.rest), other = ps.filter((p) => !known.includes(p)), c = 86.5;
    const list = known.map((p) => ({ name: p.name, sec: p.sec, c: M.hue.get(p.name), xs: M.all.filter((x) => x.t.project === p.name) }));
    if (other.length) list.push({ name: other.length > 1 ? tr("其他") : other[0].name, sec: other.reduce((n, p) => n + p.sec, 0), c: AG.rest, xs: M.all.filter((x) => other.some((p) => p.name === x.t.project)) });
    const arcOf = (r, a, b, cls, attr = "") => `<circle r="${r}" class="${cls}" transform="rotate(-90)" stroke-dasharray="${Math.max(0, b - a) * TAU * r} ${TAU * r}" stroke-dashoffset="${-a * TAU * r}" ${attr}/>`;
    const apps = [...(d.apps || [])].filter((a) => a.sec > 0).sort((p, q) => (p.app === "codex") - (q.app === "codex")), sum = apps.reduce((n, a) => n + a.sec, 0) || 1; let k = 0;
    const inner = apps.map((a) => { const g = apps.length > 1 ? .008 : 0, s = arcOf(77.5, k + g, k + a.sec / sum - g, `ap ${a.app}`); k += a.sec / sum; return s; }).join("");
    // 项目名用细线引到标签外的空白圈里，放不下的不写
    const S = 100 / G.rLabel, far = (G.rIn - 8) * S, font = 11.5 * S, side = { l: [], r: [] }; k = 0;
    for (const p of list) { const a = (k + p.sec / 2 / M.total) * TAU; k += p.sec / M.total; if (p.sec / M.total > .025) side[Math.sin(a) >= 0 ? "r" : "l"].push({ p, a, y: -Math.cos(a) * 122 }); }
    const wide = (s) => [...s].reduce((n, ch) => n + (/[\u2e80-\uffff]/.test(ch) ? 1 : .56), 0) * font;
    const lead = Object.entries(side).map(([sd, xs]) => {
      const s = sd === "r" ? 1 : -1, lh = font * 1.55; xs.sort((p, q) => p.y - q.y);
      for (let i = 1; i < xs.length; i++) xs[i].y = Math.max(xs[i].y, xs[i - 1].y + lh);
      const low = far * .8; for (let i = xs.length - 1, lim = low; i >= 0; i--, lim -= lh) xs[i].y = Math.min(xs[i].y, xs[i + 1] ? xs[i + 1].y - lh : lim);
      return xs.map(({ p, a, y }) => {
        const x0 = Math.sin(a) * 95, y0 = -Math.cos(a) * 95, near = Math.max(0, Math.abs(y) - font * .6), x1 = Math.max(Math.sqrt(Math.max(0, 106 ** 2 - near * near)), Math.abs(Math.sin(a) * 110), 10), space = Math.sqrt(Math.max(0, far * far - y * y)) - x1 - 10;
        let t = AG.pj(p.name); if (space < font * 2.2) return ""; if (wide(t) > space) { while (t && wide(t) > space - font * .8) t = t.slice(0, -1); t += "…"; }
        return `<path d="M${x0.toFixed(1)} ${y0.toFixed(1)}L${(s * x1).toFixed(1)} ${y.toFixed(1)}h${s * 6}"/><text x="${(s * (x1 + 9)).toFixed(1)}" y="${(y + font * .35).toFixed(1)}" text-anchor="${s > 0 ? "start" : "end"}" font-size="${font.toFixed(2)}" data-pj="${list.indexOf(p)}">${esc(t)}</text>`;
      }).join("");
    }).join("");
    $(".ag-label").innerHTML = `<g class="lead">${lead}</g><circle r="100" class="paper"/><circle r="97.6" class="edge"/><circle r="86.5" class="rail"/><g class="pj">${list.map((p, i) => `<circle r="${c}" transform="rotate(-90)" stroke="${p.c}" data-pj="${i}" data-tip="${esc(`${AG.pj(p.name)} · ${spanText(p.sec)}`)}"/>`).join("")}</g>${inner}
      <g class="ag-tot" data-tip="${esc(apps.map((a) => `${AG.appName(a.app)} ${spanText(a.sec)}`).join(" · "))}"><text y="-37" class="n">${M.all.length}<tspan class="u" dx="2">${tr("个会话")}</tspan></text>${apps.map((a, i) => `<g transform="translate(0 ${apps.length > 1 ? 42 + i * 17 : 48})"><g class="mk ${a.app}" transform="translate(-27 -3.6) scale(5)">${AG.mark(a.app).replace(/<svg[^>]*>|<\/svg>/g, "")}</g><text x="-17" class="s">${Math.round(a.sec / sum * 100)}%</text></g>`).join("")}</g>
      <g class="ag-now"><text y="-36" class="n ag-clk"></text><text y="43" class="s ag-n1"></text><text y="59" class="s w ag-n2"></text></g>`;
    segs = list.map((p, i) => ({ ...p, el: $(`.pj [data-pj="${i}"]`) }));
    sayAt = "?";
  }

  return {
    set(d, fresh) {
      const was = M && M.end; M = agModel(d); focus = new Set([...focus].filter((x) => M.by.has(x))); if (pin && !M.by.has(pin)) clear();
      stage.classList.toggle("none", !M.all.length); stage.setAttribute("aria-valuemax", Math.round(M.end * 60));
      if (!W || fresh) { st.h = M.end; layout(); icon(); if (M.all.length && !calm) { st.intro = 0; st.h = 0; to("intro", 1, 1500, "lin"); to("h", M.end, 1400, "io"); } draw(); }
      else { if (st.m < .01 && !tw.has("h") && was !== M.end) to("h", M.end, 400); layout(); wake(); }
    },
    size() { if (M && (stage.clientWidth !== W || stage.clientHeight !== H)) { layout(); draw(); if (pin) card(M.by.get(pin)); } },
    theme() { colors(); wake(); }, point, press, seek, busy: () => playing || !!drag || st.m > .01 || !!pin,
    off() { cancelAnimationFrame(raf); raf = 0; playing = false; tw.clear(); },
    get model() { return M; }, st,
  };
}

/** 一行一个会话：等你的多一行它最后说的话，看得出它要什么 */
function agRow(x, now) {
  const t = x.t, wait = t.state === "waiting", since = wait && now != null ? Math.max(60, (now - (x.work.length ? x.work[x.work.length - 1][1] : x.b)) * 3600) : 0;
  return `<div class="ag-item${wait ? " due" : ""}"><button class="ag-row${t.state ? ` ${t.state}` : ""}" data-id="${esc(t.id)}">${AG.mark(t.app, x.c)}<span class="t">${esc(t.title)}</span><em>${wait ? tr("等了 {t}", { t: spanText(since) }) : spanText(t.sec)}</em>
    ${t.state && t.last ? `<span class="q">${esc(AG.plain(t.last))}</span>` : ""}<span class="p">${esc(AG.pj(t.project))}<i>${hm(t.start)}–${hm(t.end)}</i></span></button>${t.go ? `<button class="mx-iconbtn ag-go" data-app="${t.app}" data-go-to="${esc(t.go)}" aria-label="${tr("打开会话")}" title="${tr("打开会话")}">${lu('<path d="M7 7h10v10"/><path d="M7 17 17 7"/>')}</button>` : ""}</div>`;
}

async function renderAgents(arg) {
  if (AG.off) AG.off();
  const tk = RT.seq, today = localDay(), date = /^\d{4}-\d{2}-\d{2}$/.test(arg || "") && arg <= today ? arg : today, isToday = date === today, next = addDays(date, 1);
  const get = async () => { const d = (await call("get_agents", { date })) || {}; return { ready: true, projects: [], apps: [], sec: 0, ...d, date: d.date || date, threads: d.threads || [] }; };
  let d = await get();
  if (stale(tk)) return;
  $app.innerHTML = `${tlHead({ date, title: `${longDay(date)} ${weekday(date)}`, prev: addDays(date, -1), next: next > today ? null : next, tips: [tr("前一天"), tr("后一天")], back: isToday ? "" : tr("回到今天") })}
  <div class="ag" id="ag">
    <section class="ag-stage" tabindex="0" role="slider" aria-label="${tr("一天的时间")}" aria-valuemin="0" aria-valuemax="1440" aria-valuenow="0">
      <div class="ag-disc"><canvas class="ag-vinyl"></canvas><div class="ag-spin"><canvas class="ag-dust"></canvas></div><div class="ag-arm"><i class="ag-trail"></i><i class="ag-line"></i></div></div>
      <canvas class="ag-arcs" aria-hidden="true"></canvas><div class="ag-live" aria-hidden="true"></div>
      <div class="ag-disc top"><div class="ag-head"><i></i></div><svg class="ag-label" viewBox="-100 -100 200 200" aria-hidden="true"></svg><button class="ag-play"></button></div>
      <div class="ag-hrs" aria-hidden="true"></div><div class="ag-figs"></div><div class="ag-card" hidden></div>
    </section>
    <section class="rp-card ag-now-card"></section>
    <section class="rp-card ag-list"></section>
  </div>`;
  $app.classList.add("wide");
  bindPick(document.getElementById("day-pick"));
  $app.querySelectorAll("[data-day]").forEach((b) => (b.onclick = () => { location.hash = `#/agents/${b.dataset.day}`; }));

  const root = document.getElementById("ag"), nowBox = root.querySelector(".ag-now-card"), listBox = root.querySelector(".ag-list"), rows = () => root.querySelectorAll(".ag-row");
  const seeRow = (el) => { const b = el && el.closest(".ag-rows"); if (!b) return; const y = el.parentElement.offsetTop; if (y < b.scrollTop || y + el.offsetHeight > b.scrollTop + b.clientHeight) b.scrollTo({ top: y - b.clientHeight / 3, behavior: "smooth" }); };
  let from = "", timer = 0;
  const disc = agDisc(root.querySelector(".ag-stage"), {
    focus(ids) { let one = null; rows().forEach((r) => { const x = ids.has(r.dataset.id); r.classList.toggle("on", x); if (x) one = r; }); if (from !== "list" && ids.size === 1) seeRow(one); },
    active(ids) { const s = new Set(ids), was = root.querySelectorAll(".ag-row.live").length; let one = null; rows().forEach((r) => { const x = s.has(r.dataset.id); if (x && !r.classList.contains("live")) one = r; r.classList.toggle("live", x); }); if (one && (was || ids.length)) seeRow(one); },
    gone: () => off(),
  });
  const text = () => {
    const M = disc.model, now = M.now, wait = M.all.filter((x) => x.t.state === "waiting").sort((p, q) => p.t.end.localeCompare(q.t.end)), work = M.all.filter((x) => x.t.state === "working"), rest = M.all.filter((x) => !x.t.state || !isToday).sort((p, q) => q.b - p.b);
    const live = isToday && !!M.all.length;
    root.classList.toggle("solo", !live);
    nowBox.hidden = !live;
    if (live) nowBox.innerHTML = `<h2>${wait.length ? tr("{n} 个在等你", { n: `<b>${wait.length}</b>` }) : tr("没有在等你的")}</h2>${wait.length ? `<div class="ag-rows">${wait.map((x) => agRow(x, now)).join("")}</div>` : ""}${work.length ? `<h3>${tr("{n} 个在干", { n: work.length })}</h3><div class="ag-rows">${work.map((x) => agRow({ ...x, t: { ...x.t, last: "" } }, now)).join("")}</div>` : ""}`;
    listBox.hidden = live && !rest.length;
    listBox.innerHTML = rest.length ? `<h3>${rest.length === M.all.length ? tr("{n} 个会话", { n: rest.length }) : tr("其他 {n} 个", { n: rest.length })}</h3><div class="ag-rows">${rest.map((x) => agRow(x, now)).join("")}</div>` : `<p class="ag-none">${!d.ready ? tr("这台电脑上没找到 Claude Code 或 Codex 的记录") : isToday ? tr("今天还没有会话") : tr("这天没有会话")}</p>`;
    const fig = (cls, k, val, tip, go) => { const [, n, u] = String(val).match(/^(\S+)\s*(.*)$/); return `<${go ? 'button data-go="1"' : "div"} class="${cls}" data-tip="${esc(tip)}"><b>${n}<small>${esc(u)}</small></b><span>${k}</span></${go ? "button" : "div"}>`; };
    root.querySelector(".ag-figs").innerHTML = !M.all.length ? "" : [
      fig("a", `<i></i>${tr("在干")}`, spanText(d.wall_sec), tr("至少有一个在干的时间；各会话加起来 {t}", { t: spanText(d.sec) })),
      d.peak && d.peak.n > 1 ? fig("b", tr("同时最多"), tr("{n} 个", { n: d.peak.n }), hm(d.peak.at), true) : "",
      d.wait_sec >= 60 ? fig("c", `<i class="w"></i>${tr("等你")}`, spanText(d.wait_sec), tr("至少有一个停着等你的时间")) : "",
      d.cost ? fig("d", tr("折合 API 价"), `$${d.cost < 10 ? d.cost.toFixed(2) : Math.round(d.cost)}`, tr("按 API 公开价估算")) : ""].join("");
    const go = root.querySelector("[data-go]"); if (go) go.onclick = () => disc.seek(M.peakAt + .01);
    root.querySelectorAll("[data-go-to]").forEach((b) => (b.onclick = () => call("open_agent", { app: b.dataset.app, go: b.dataset.goTo }).catch((e) => alert(trMsg(String(e))))));
    rows().forEach((r) => {
      const id = r.dataset.id, on = (x) => () => { from = "list"; disc.point(x); from = ""; };
      r.onpointerenter = r.onfocus = on(id); r.onpointerleave = r.onblur = on(null); r.onclick = () => { from = "list"; disc.press(id); from = ""; };
    });
  };
  const fit = () => root.classList.toggle("slim", root.clientWidth < 860);
  fit(); disc.set(d, false); text(); disc.size(); bindCharts(root);

  // 今天的每分钟再取一次；离开这页，下面这些都停
  const poll = async () => {
    clearTimeout(timer); if (!document.body.contains(root)) return off();
    if (!document.hidden && !disc.busy()) { const got = await get().catch(() => null); if (!document.body.contains(root)) return off(); if (got && !disc.busy() && JSON.stringify(got) !== JSON.stringify(d)) { d = got; disc.set(d); text(); } }
    timer = setTimeout(poll, 60000);
  };
  const seen = () => { if (!document.body.contains(root)) off(); else if (!document.hidden && isToday) poll(); };
  const ro = new ResizeObserver(() => { if (!document.body.contains(root)) return off(); fit(); disc.size(); });
  const dark = matchMedia("(prefers-color-scheme: dark)"), mo = new MutationObserver(() => disc.theme());
  const off = AG.off = () => { AG.off = null; clearTimeout(timer); disc.off(); ro.disconnect(); mo.disconnect(); dark.removeEventListener("change", disc.theme); document.removeEventListener("visibilitychange", seen); };
  ro.observe(root); mo.observe(document.documentElement, { attributes: true, attributeFilter: ["data-theme"] }); dark.addEventListener("change", disc.theme); document.addEventListener("visibilitychange", seen);
  if (isToday) timer = setTimeout(poll, 60000);
}
