// 周、月页的图。数据是 get_charts 的一份（算法在 app/src-tauri/src/charts.rs），所有图从这一份里取，合计才对得上。
// 样子参考 Dayflow 的周报（MIT）：占比、每天的时间条、应用方块、流向图、应用关系图、专注热力图、切换与分心。
// 每张图是一个函数：收数据和宽度（px），返回 HTML，没东西就返回空。加一张、撤一张只改 app.js 的 renderPeriod。
// 颜色一律用 data-act（类别色）；提示写在 data-tip 上，由 bindCharts 统一画；点类别只亮这一类。

const CH = {
  /** 各类合计，多的在前，「其他」垫底 */
  sums(c) {
    const by = {};
    for (const d of c.days) for (const [g, m] of Object.entries(d.slots)) for (const s of Object.values(m)) by[g] = (by[g] || 0) + s;
    return Object.entries(by).filter(([, s]) => s >= 60).sort((a, b) => (a[0] === "其他") - (b[0] === "其他") || b[1] - a[1]);
  },
  /** 应用的主要类别 */
  main: (a) => (Object.entries(a.by).sort((x, y) => y[1] - x[1])[0] || ["其他"])[0],
  /** 应用名：只有包名的，用图标那边查到的名字，再不行取最后一节 */
  name: (a) => (/^[\w-]+(\.[\w-]+){2,}$/.test(a.name) ? ((ICONS[a.phone ? 1 : 0][a.bundle_id] || {}).name || a.name.split(".").pop()) : tr(a.name)),
  hm: (k, step) => `${pad2(Math.floor(k * step / 60) % 24)}:${pad2(k * step % 60)}`,
  /** 图里的应用图标，取图标走 loadIcons */
  ico: (a, cls = "") => `<span class="ico${cls}" data-b="${esc(a.bundle_id)}" data-p="${a.phone ? 1 : 0}" title="${esc(CH.name(a))}">${esc((CH.name(a)[0] || "?").toUpperCase())}</span>`,
  pct: (s, all) => (s / all < .01 ? "<1%" : `${Math.round(s / all * 100)}%`),
  /** 一天切成的格子：每格最多的那一类 */
  tops(d) {
    const by = {};
    for (const [g, m] of Object.entries(d.slots)) for (const [k, s] of Object.entries(m)) { const x = by[k] || (by[k] = { all: 0, g, s: 0 }); x.all += s; if (s > x.s) { x.s = s; x.g = g; } }
    return by;
  },
  /** 切换几次：相邻两格的主要类别不同算一次，中间空着的跳过；零碎的格子不算 */
  shifts(d) {
    let last = "", n = 0;
    for (const [, x] of Object.entries(CH.tops(d)).sort((a, b) => a[0] - b[0])) { if (x.all < 180) continue; if (last && last !== x.g) n++; last = x.g; }
    return n;
  },
  /** 所有日子里用到的头尾，取整点 */
  span(c) {
    const ks = c.days.flatMap((d) => Object.entries(CH.tops(d)).filter(([, x]) => x.all >= 180).map(([k]) => +k)), per = 60 / c.slot;
    return ks.length ? [Math.floor(Math.min(...ks) / per) * per, Math.ceil((Math.max(...ks) + 1) / per) * per] : null;
  },
  axis(k0, k1, step, w) {
    const h0 = k0 * step / 60, h1 = k1 * step / 60, gap = [1, 2, 3, 4, 6].find((g) => (h1 - h0) / g * 52 < w) || 6;
    return `<div class="wd-x">${Array.from({ length: h1 - h0 + 1 }, (_, i) => h0 + i).filter((h) => h % gap === 0 && h < h1).map((h) => `<span style="left:${((h - h0) / (h1 - h0) * 100).toFixed(2)}%">${h}:00</span>`).join("")}</div>`;
  },
};

/** 占比：环，右边列每一类。点一类，整页的图只亮这一类 */
function chShare(c) {
  const xs = CH.sums(c), all = xs.reduce((n, x) => n + x[1], 0);
  if (!all) return "";
  const w = xs.map((x) => Math.max(.02, x[1] / all)), W = w.reduce((n, x) => n + x, 0);
  let a = 0;
  const arcs = xs.map(([g, s], i) => { const from = a; a += w[i] / W; return `<path data-act="${actNo(g)}" data-tip="${esc(`${tr(g)} · ${spanText(s)}`)}" d="${arc(from, a, xs.length > 1)}"/>`; }).join("");
  return `<div class="wd-share"><div class="rv-ring"><svg viewBox="0 0 180 180" aria-hidden="true">${arcs}</svg><b>${spanText(all).replace(/^(\S+) (.+)$/, "$1<small>$2</small>")}</b></div>
    <div class="wd-cats">${xs.map(([g, s]) => `<button data-only="${actNo(g)}" data-act="${actNo(g)}" aria-pressed="false"><i></i><span>${esc(tr(g))}</span><em>${spanText(s)}</em><b>${CH.pct(s, all)}</b></button>`).join("")}</div></div>`;
}

/** 切换和分心：每天两根柱；月按周合 */
function chShift(c, month) {
  let xs = c.days.map((d) => ({ k: weekday(d.date), a: CH.shifts(d), b: d.slips, date: d.date }));
  if (month) {
    const by = new Map();
    for (const x of xs) { const m = addDays(x.date, -((toDate(x.date).getDay() + 6) % 7)), y = by.get(m) || { k: x.date.slice(5), a: 0, b: null, date: m }; y.a += x.a; if (x.b != null) y.b = (y.b || 0) + x.b; by.set(m, y); }
    xs = [...by.values()];
  }
  const max = Math.max(...xs.flatMap((x) => [x.a, x.b || 0]), 1);
  if (!xs.some((x) => x.a || x.b)) return "";
  const bar = (cls, n) => (n == null ? "" : `<i class="${cls}" style="--f:${(n / max).toFixed(3)}"><u>${n}</u></i>`);
  return `<div class="wd-key"><span><i class="shift"></i>${tr("切换")}</span><span><i class="slip"></i>${tr("分心")}</span></div>
    <div class="wd-bars">${xs.map((x) => `<a href="#/${month ? "week" : "summary"}/${x.date}"><div>${bar("shift", x.a)}${bar("slip", x.b)}</div><span>${esc(x.k)}</span></a>`).join("")}</div>`;
}

/** 每天的时间：一天一行，一格一刻钟，涂这一刻钟里最多的那类；连着的同一类合成一条。点一条去时间线那一刻 */
function chDays(c, w, month) {
  const sp = CH.span(c);
  if (!sp) return "";
  const [k0, k1] = sp, n = k1 - k0, xs = month ? c.days.filter((d) => Object.keys(d.slots).length) : c.days;
  const rows = xs.map((d) => {
    const tops = CH.tops(d), runs = [];
    for (let k = k0; k < k1; k++) {
      const x = tops[k]; if (!x || x.all < 180) continue;
      const l = runs[runs.length - 1];
      if (l && l.g === x.g && l.z === k) { l.z = k + 1; l.s += x.s; } else runs.push({ g: x.g, a: k, z: k + 1, s: x.s });
    }
    const sum = Object.values(tops).reduce((s, x) => s + x.all, 0);
    return `<a class="wd-k${d.date === localDay() ? " now" : ""}" href="#/summary/${d.date}">${month ? esc(short(d.date)) : `${esc(weekday(d.date))}<em>${d.date.slice(5)}</em>`}</a>
      <div class="wd-row">${runs.map((r) => `<button tabindex="-1" data-act="${actNo(r.g)}" data-day="${d.date}" data-h="${r.a * c.slot / 60}" data-g="${r.g}" style="left:${((r.a - k0) / n * 100).toFixed(2)}%;width:${((r.z - r.a) / n * 100).toFixed(2)}%" data-tip="${esc(`${CH.hm(r.a, c.slot)}–${CH.hm(r.z, c.slot)} · ${tr(r.g)} ${spanText(r.s)}`)}"></button>`).join("")}</div>
      <b>${sum ? spanText(sum) : ""}</b>`;
  }).join("");
  const days = c.days.filter((d) => Object.keys(d.slots).length), shifts = days.reduce((s, d) => s + CH.shifts(d), 0);
  const focus = days.reduce((s, d) => s + Object.values(d.focus).reduce((a, b) => a + b, 0), 0);
  const long = days.filter((d) => d.longest).sort((a, b) => b.longest.sec - a.longest.sec)[0];
  const f = (k, v, tip = "") => (v ? `<span${tip ? ` title="${esc(tip)}"` : ""}>${k}<b>${v}</b></span>` : "");
  const facts = [f(tr("平均每天切换"), days.length && tr("{n} 次", { n: Math.round(shifts / days.length) })), f(tr("专注"), focus >= 60 && spanText(focus)),
    long ? f(tr("最长一段"), `${spanText(long.longest.sec)} · ${esc(month ? short(long.date) : weekday(long.date))} ${esc(long.longest.title)}`) : ""].join("");
  return `<div class="wd-days${month ? " dense" : ""}">${rows}<span></span>${CH.axis(k0, k1, c.slot, w - 180)}<span></span></div>${facts ? `<div class="rp-facts">${facts}</div>` : ""}`;
}

/** 专注热力图：绿是在做事，越深越专注；橙是分心；浅灰是消遣 */
function chHeat(c, w, month) {
  const sp = CH.span(c);
  if (!sp || !c.days.some((d) => Object.keys(d.focus).length || Object.keys(d.slip).length)) return "";
  const [k0, k1] = sp, full = c.slot * 60, days = month ? c.days.filter((d) => Object.keys(d.slots).length) : c.days;
  const rows = days.map((d) => {
    const cells = [];
    for (let k = k0; k < k1; k++) {
      let work = 0, fun = 0;
      for (const [g, m] of Object.entries(d.slots)) { if (g === "消遣") fun += m[k] || 0; else if (g !== "其他") work += m[k] || 0; }
      const deep = d.focus[k] || 0, slip = d.slip[k] || 0, at = `${CH.hm(k, c.slot)}`;
      const [cls, v, t] = slip >= 60 ? ["slip", .35 + .65 * Math.min(1, slip / (full * .6)), `${tr("分心")} ${spanText(slip)}`]
        : deep >= 180 ? ["deep", .55 + .45 * Math.min(1, deep / (full * .8)), `${tr("专注")} ${spanText(deep)}`]
        : work >= 180 && work >= fun ? ["deep", .12 + .26 * Math.min(1, work / full), `${tr("做事")} ${spanText(work)}`]
        : fun >= 180 ? ["fun", 1, `${tr("消遣")} ${spanText(fun)}`] : [];
      cells.push(cls ? `<i class="${cls}" style="--v:${v.toFixed(2)}" data-tip="${esc(`${at} · ${t}`)}"></i>` : "<i></i>");
    }
    return `<a class="wd-k${d.date === localDay() ? " now" : ""}" href="#/summary/${d.date}">${month ? esc(short(d.date)) : `${esc(weekday(d.date))}<em>${d.date.slice(5)}</em>`}</a><div class="wh-row" style="--n:${k1 - k0}">${cells.join("")}</div>`;
  }).join("");
  return `<div class="wh-key"><span>${tr("专注")}</span><i></i><span>${tr("分心")}</span><u></u><span>${tr("消遣")}</span></div><div class="wh${month ? " dense" : ""}">${rows}<span></span>${CH.axis(k0, k1, c.slot, w - 100)}</div>`;
}

/** 方块图的排法（squarify）：xs 是 [{v, …}]，多的在前；返回每块的 x、y、w、h */
function chPack(xs, x, y, w, h) {
  const all = xs.reduce((n, i) => n + i.v, 0), out = [];
  let list = xs.map((i) => ({ ...i, s: i.v / all * w * h }));
  while (list.length) {
    const side = Math.min(w, h), worst = (r) => { const s = r.reduce((n, i) => n + i.s, 0); return Math.max(...r.map((i) => Math.max(side * side * i.s / (s * s), s * s / (side * side * i.s)))); };
    let row = [list[0]], k = 1;
    while (k < list.length && worst([...row, list[k]]) <= worst(row)) row.push(list[k++]);
    const s = row.reduce((n, i) => n + i.s, 0), t = s / side;
    let p = 0;
    for (const i of row) { const l = i.s / t; out.push(w >= h ? { ...i, x, y: y + p, w: t, h: l } : { ...i, x: x + p, y, w: l, h: t }); p += l; }
    if (w >= h) { x += t; w -= t; } else { y += t; h -= t; }
    list = list.slice(row.length);
  }
  return out;
}

/** 各类里用得最多的应用：大块是类别，里面是应用，写和上一段比多了少了多少 */
function chTree(c, prev, w) {
  const H = w < 560 ? 620 : 440, G = 5, sums = CH.sums(c).filter(([g]) => g !== "其他"), all = sums.reduce((n, x) => n + x[1], 0);
  if (!all) return "";
  const was = new Map(((prev && prev.apps) || []).map((a) => [a.name, a.by])), old = was.size > 0;
  // 太小的类别撑到能写下字
  const boxes = chPack(sums.map(([g, s]) => ({ g, s0: s, v: Math.max(s, all * .035) })).sort((a, b) => b.v - a.v), 0, 0, w + G, H);
  const cell = (a, g, b) => {
    const s = a.by[g], d = old ? s - ((was.get(a.name) || {})[g] || 0) : 0, small = b.w < 64 || b.h < 62, mid = b.h < 84 || b.w < 92;
    const delta = !old || Math.abs(d) < 300 ? "" : `<em>${d > 0 ? "+" : "−"}${spanText(Math.abs(d))}</em>`;
    return `<div class="wt-app${small ? " s" : mid ? " m" : ""}" style="left:${b.x.toFixed(1)}px;top:${b.y.toFixed(1)}px;width:${b.w.toFixed(1)}px;height:${b.h.toFixed(1)}px" data-tip="${esc(`${CH.name(a)} · ${tr(g)} ${spanText(s)}${delta ? ` · ${d > 0 ? "+" : "−"}${spanText(Math.abs(d))}` : ""}`)}">${b.w < 26 || b.h < 26 ? "" : CH.ico(a)}${small ? "" : `<b>${esc(CH.name(a))}</b><span>${spanText(s)}${b.w < 138 ? "" : delta}</span>`}</div>`;
  };
  return `<div class="wt" style="height:${H}px">${boxes.map((b) => {
    const iw = b.w - G * 3, ih = b.h - G * 2 - 26, xs = c.apps.filter((a) => (a.by[b.g] || 0) >= 60).sort((x, y) => y.by[b.g] - x.by[b.g]);
    // 放不下的小应用不画：每块至少 32 像素见方
    let n = Math.min(xs.length, 8), inner = [];
    const total = xs.reduce((s, a) => s + a.by[b.g], 0);
    for (; n > 0; n--) { inner = chPack(xs.slice(0, n).map((a) => ({ a, v: a.by[b.g] })), 0, 0, iw, ih); if (inner.every((i) => i.w >= 32 && i.h >= 32) || n === 1) break; }
    return `<section data-act="${actNo(b.g)}" style="left:${b.x.toFixed(1)}px;top:${b.y.toFixed(1)}px;width:${(b.w - G).toFixed(1)}px;height:${(b.h - G).toFixed(1)}px"><h3><span>${esc(tr(b.g))}</span>${b.w > 118 ? `<b>${spanText(b.s0)}</b>` : ""}</h3><div>${total ? inner.map((i) => cell(i.a, b.g, { x: i.x, y: i.y, w: i.w - 3, h: i.h - 3 })).join("") : ""}</div></section>`;
  }).join("")}</div>`;
}

/** 流向图：总时间 → 类别 → 应用；窄屏不画总时间那一根 */
function chFlow(c, w) {
  const sums = CH.sums(c), all = sums.reduce((n, x) => n + x[1], 0);
  if (!all) return "";
  const slim = w < 560, H = slim ? 520 : 460, B = 7, gap = 12, padR = slim ? 104 : 190, cats = sums.map(([g, s]) => ({ g, s }));
  const N = slim ? 8 : 10, tops = c.apps.slice(0, N), rest = {};
  for (const a of c.apps.slice(N)) for (const [g, s] of Object.entries(a.by)) rest[g] = (rest[g] || 0) + s;
  // 应用一栏：没列名的和零碎的合成「其他应用」，两边才一样高
  for (const x of cats) { const seen = tops.reduce((n, a) => n + (a.by[x.g] || 0), 0) + (rest[x.g] || 0); rest[x.g] = Math.max(0, (rest[x.g] || 0) + x.s - seen); }
  const other = Object.values(rest).reduce((a, b) => a + b, 0);
  const apps = tops.map((a) => ({ a, by: a.by, s: cats.reduce((n, x) => n + (a.by[x.g] || 0), 0) })).filter((x) => x.s > 0);
  if (other >= 60) apps.push({ a: null, by: rest, s: other });
  const lay = (xs) => { const min = 5, k = (H - gap * (xs.length - 1) - xs.length * min) / xs.reduce((n, x) => n + x.s, 0); let y = 0; for (const x of xs) { x.y = y; x.h = min + x.s * k; y += x.h + gap; } };
  lay(cats); lay(apps);
  const xR = w - padR, xM = slim ? 0 : Math.round(xR * .5), links = [];
  const band = (x0, y0, h0, x1, y1, h1) => { const m = (x0 + x1) / 2; return `M${x0} ${y0.toFixed(1)}C${m} ${y0.toFixed(1)} ${m} ${y1.toFixed(1)} ${x1} ${y1.toFixed(1)}V${(y1 + h1).toFixed(1)}C${m} ${(y1 + h1).toFixed(1)} ${m} ${(y0 + h0).toFixed(1)} ${x0} ${(y0 + h0).toFixed(1)}Z`; };
  const th = H * .62, ty = (H - th) / 2;
  if (!slim) { let y = ty; for (const x of cats) { const h = th * x.s / all; links.push(`<path data-act="${actNo(x.g)}" class="in" d="${band(B, y, h, xM, x.y, x.h)}"/>`); y += h; } }
  for (const x of cats) x.o = 0;
  const flows = [];
  for (const p of apps) { p.o = 0; for (const x of cats) { const s = p.by[x.g] || 0; if (s < 30) continue; flows.push({ x, p, s }); } }
  // 左边按应用的先后出，右边按类别的先后进，线才少交叉
  for (const f of flows) { f.h0 = f.x.h * f.s / f.x.s; f.y0 = f.x.y + f.x.o; f.x.o += f.h0; }
  for (const f of flows) { f.h1 = f.p.h * f.s / f.p.s; f.y1 = f.p.y + f.p.o; f.p.o += f.h1; }
  for (const f of flows) links.push(`<path data-act="${actNo(f.x.g)}" data-app="${apps.indexOf(f.p)}" d="${band(xM + B, f.y0, f.h0, xR, f.y1, f.h1)}" data-tip="${esc(`${tr(f.x.g)} → ${f.p.a ? CH.name(f.p.a) : tr("其他应用")} · ${spanText(f.s)}`)}"/>`);
  const bars = (slim ? "" : `<rect class="all" x="0" y="${ty}" width="${B}" height="${th}" rx="2"/>`) + cats.map((x) => `<rect data-act="${actNo(x.g)}" x="${xM}" y="${x.y.toFixed(1)}" width="${B}" height="${x.h.toFixed(1)}" rx="2"/>`).join("")
    + apps.map((p) => `<rect data-act="${p.a ? actNo(CH.main(p.a)) : 7}" x="${xR}" y="${p.y.toFixed(1)}" width="${B}" height="${p.h.toFixed(1)}" rx="2"/>`).join("");
  // 右边一行字比色块高：不够高的往下错开写，写到底了再往上让
  let low = -99;
  const row = slim ? 30 : 34, right = apps.map((p) => { const y = Math.max(low + row, p.y + p.h / 2 - row / 2); low = y; return y; });
  for (let i = right.length - 1, cap = H - row; i >= 0; i--) { right[i] = Math.min(right[i], cap); cap = right[i] - row; }
  let mid = -99;
  const label = cats.map((x) => { const y = Math.max(mid + 32, x.y + x.h / 2 - 16); mid = y; return y; });
  for (let i = label.length - 1, cap = H - 32; i >= 0; i--) { label[i] = Math.min(label[i], cap); cap = label[i] - 32; }
  return `<div class="wf${slim ? " slim" : ""}" style="height:${H}px"><svg width="${w}" height="${H}" aria-hidden="true">${links.join("")}${bars}</svg>
    ${slim ? "" : `<p style="left:${B + 10}px;top:${H / 2 - 18}px">${tr("一共")}<em>${spanText(all)}</em></p>`}
    ${cats.map((x, i) => `<p data-act="${actNo(x.g)}" style="left:${xM + B + 10}px;top:${label[i].toFixed(1)}px">${esc(tr(x.g))}<em>${spanText(x.s)} · ${CH.pct(x.s, all)}</em></p>`).join("")}
    ${apps.map((p, i) => `<p class="app" data-app="${i}" style="left:${xR + B + 10}px;top:${right[i].toFixed(1)}px;width:${padR - B - 10}px">${p.a ? CH.ico(p.a) : `<span class="ico">…</span>`}<span><b>${esc(p.a ? CH.name(p.a) : tr("其他应用"))}</b><em>${spanText(p.s)}</em></span></p>`).join("")}</div>`;
}

/** 应用关系图：圆越大用得越久，线越粗来回换得越多。位置按「换得多的靠近」算出来，同样的数据每次一样 */
function chGraph(c, w) {
  const apps = c.apps.slice(0, w < 420 ? 10 : 13), links = c.links.filter((l) => l.a < apps.length && l.b < apps.length && l.n >= 3);
  // 每个应用留住最粗的一根，再补到 20 根
  const keep = new Set(apps.map((_, i) => links.find((l) => l.a === i || l.b === i)).filter(Boolean));
  for (const l of links) { if (keep.size >= 20) break; keep.add(l); }
  const es = [...keep].sort((a, b) => a.n - b.n), on = apps.map((a, i) => ({ a, i })).filter((x) => es.some((l) => l.a === x.i || l.b === x.i));
  if (on.length < 3) return "";
  const H = Math.round(Math.min(460, Math.max(340, w * .88))), top = Math.max(...on.map((x) => x.a.sec)), hub = Math.max(...es.map((l) => l.n));
  const R = Math.min(1, w / 460);
  const deg = (i) => es.reduce((s, l) => s + (l.a === i || l.b === i ? l.n : 0), 0);
  on.sort((p, q) => deg(q.i) - deg(p.i)).forEach((x, k) => { x.r = (17 + 23 * Math.sqrt(x.a.sec / top)) * R; const t = k * 2.4, d = k ? .22 + .26 * (k / on.length) : 0; x.x = w / 2 + Math.cos(t) * d * w; x.y = H / 2 + Math.sin(t) * d * H; });
  const at = new Map(on.map((x) => [x.i, x]));
  for (let step = 0; step < 420; step++) {
    const cool = 1 - step / 420;
    for (const p of on) { p.fx = (w / 2 - p.x) * .012; p.fy = (H / 2 - p.y) * .016; }
    for (let i = 0; i < on.length; i++) for (let j = i + 1; j < on.length; j++) {
      const p = on[i], q = on[j], dx = p.x - q.x || .1, dy = p.y - q.y || .1, d = Math.hypot(dx, dy), f = 9000 * R * R / (d * d) + Math.max(0, p.r + q.r + 26 - d) * .35;
      p.fx += dx / d * f; p.fy += dy / d * f; q.fx -= dx / d * f; q.fy -= dy / d * f;
    }
    for (const l of es) { const p = at.get(l.a), q = at.get(l.b), dx = q.x - p.x, dy = q.y - p.y, d = Math.hypot(dx, dy) || 1, f = (d - (p.r + q.r + 58 * R)) * .02 * (.35 + .65 * Math.sqrt(l.n / hub)); p.fx += dx / d * f; p.fy += dy / d * f; q.fx -= dx / d * f; q.fy -= dy / d * f; }
    for (const p of on) { p.x = Math.min(w - p.r - 6, Math.max(p.r + 6, p.x + Math.max(-14, Math.min(14, p.fx)) * cool)); p.y = Math.min(H - p.r - 22, Math.max(p.r + 6, p.y + Math.max(-14, Math.min(14, p.fy)) * cool)); }
  }
  // 拉开铺满整块，再把碰到一起的推开
  const fit = (k, r, lo, hi) => { const a = Math.min(...on.map((x) => x[k])), z = Math.max(...on.map((x) => x[k])); for (const x of on) x[k] = lo + r + (x[k] - a) / (z - a || 1) * (hi - lo - 2 * r); };
  fit("x", 30 * R + 6, 0, w); fit("y", 30 * R + 6, 0, H - 16);
  for (let step = 0; step < 80; step++) for (let i = 0; i < on.length; i++) for (let j = i + 1; j < on.length; j++) {
    const p = on[i], q = on[j], dx = p.x - q.x, dy = p.y - q.y, d = Math.hypot(dx, dy) || 1, over = p.r + q.r + 24 - d;
    if (over > 0) for (const [o, s] of [[p, 1], [q, -1]]) { o.x = Math.min(w - o.r - 4, Math.max(o.r + 4, o.x + s * dx / d * over / 2)); o.y = Math.min(H - o.r - 18, Math.max(o.r + 4, o.y + s * dy / d * over / 2)); }
  }
  const col = (x) => `var(--act-${actNo(CH.main(x.a))})`;
  const defs = [], lines = es.map((l, k) => {
    const p = at.get(l.a), q = at.get(l.b), dx = q.x - p.x, dy = q.y - p.y, d = Math.hypot(dx, dy), bend = (k % 2 ? 1 : -1) * Math.min(26, d * .13);
    const mx = (p.x + q.x) / 2 - dy / d * bend, my = (p.y + q.y) / 2 + dx / d * bend, edge = (o) => { const ex = mx - o.x, ey = my - o.y, e = Math.hypot(ex, ey) || 1; return [(o.x + ex / e * o.r).toFixed(1), (o.y + ey / e * o.r).toFixed(1)]; };
    const [x0, y0] = edge(p), [x1, y1] = edge(q);
    defs.push(`<linearGradient id="wg${k}" gradientUnits="userSpaceOnUse" x1="${x0}" y1="${y0}" x2="${x1}" y2="${y1}"><stop style="stop-color:${col(p)}"/><stop offset="1" style="stop-color:${col(q)}"/></linearGradient>`);
    const tip = esc(`${CH.name(p.a)} ⇄ ${CH.name(q.a)} · ${tr("{n} 次", { n: l.n })}`), path = `M${x0} ${y0}Q${mx.toFixed(1)} ${my.toFixed(1)} ${x1} ${y1}`;
    return `<g data-ends="${p.i} ${q.i}" data-tip="${tip}"><path class="hit" d="${path}"/><path stroke="url(#wg${k})" stroke-width="${(1 + 3.4 * Math.sqrt(l.n / hub)).toFixed(1)}" d="${path}"/><circle cx="${x0}" cy="${y0}" r="2.6" style="stroke:${col(p)}"/><circle cx="${x1}" cy="${y1}" r="2.6" style="stroke:${col(q)}"/></g>`;
  }).join("");
  return `<div class="wn" style="height:${H}px"><svg width="${w}" height="${H}" aria-hidden="true"><defs>${defs.join("")}</defs>${lines}</svg>${on.map((x) => `<div class="wn-app" data-node="${x.i}" data-act="${actNo(CH.main(x.a))}" style="left:${x.x.toFixed(1)}px;top:${x.y.toFixed(1)}px;--r:${x.r.toFixed(1)}px" data-tip="${esc(`${CH.name(x.a)} · ${spanText(x.a.sec)}`)}">${CH.ico(x.a)}<span>${esc(CH.name(x.a))}</span></div>`).join("")}</div>`;
}

/** 提示、点类别只亮一类、关系图悬停只亮它的线、点时间条去时间线 */
function bindCharts(root) {
  let tip = document.getElementById("ch-tip");
  if (!tip) { tip = document.createElement("div"); tip.id = "ch-tip"; tip.hidden = true; document.body.append(tip); }
  tip.hidden = true;
  root.onpointermove = (e) => {
    const b = e.target.closest("[data-tip]");
    if (!b || !root.contains(b) || b.classList.contains("tc-tool")) { tip.hidden = true; return; }
    if (tip.textContent !== b.dataset.tip) tip.textContent = b.dataset.tip;
    tip.hidden = false;
    const w = tip.offsetWidth;
    tip.style.left = `${Math.min(innerWidth - w - 8, Math.max(8, e.clientX - w / 2))}px`; tip.style.top = `${e.clientY < 60 ? e.clientY + 20 : e.clientY - 38}px`;
  };
  root.onpointerleave = () => { tip.hidden = true; };
  root.querySelectorAll("[data-only]").forEach((b) => (b.onclick = () => {
    const off = root.dataset.only === b.dataset.only;
    if (off) delete root.dataset.only; else root.dataset.only = b.dataset.only;
    root.querySelectorAll("[data-only]").forEach((x) => x.setAttribute("aria-pressed", !off && x === b));
  }));
  root.querySelectorAll(".wd-row button").forEach((b) => (b.onclick = () => { TL.jump = +b.dataset.h; TL.jumpAct = b.dataset.g; TL.mode = "day"; location.hash = b.dataset.day === localDay() ? "#/today" : `#/today/${b.dataset.day}`; }));
  const lit = (box, pick) => { box.classList.toggle("lit", !!pick); box.querySelectorAll(".hit-on").forEach((x) => x.classList.remove("hit-on")); if (pick) pick().forEach((x) => x.classList.add("hit-on")); };
  root.querySelectorAll(".wn-app").forEach((n) => {
    const box = n.closest(".wn");
    n.onpointerenter = () => lit(box, () => { const gs = [...box.querySelectorAll("[data-ends]")].filter((g) => g.dataset.ends.split(" ").includes(n.dataset.node)), ids = new Set(gs.flatMap((g) => g.dataset.ends.split(" "))); return [n, ...gs, ...[...box.querySelectorAll(".wn-app")].filter((x) => ids.has(x.dataset.node))]; });
    n.onpointerleave = () => lit(box, null);
  });
  root.querySelectorAll(".wf .app").forEach((n) => { const box = n.closest(".wf"); n.onpointerenter = () => lit(box, () => [...box.querySelectorAll(`path[data-app="${n.dataset.app}"]`)]); n.onpointerleave = () => lit(box, null); });
}
