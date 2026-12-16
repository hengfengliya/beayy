// 在后台算小人的网格（Marching Cubes 要几百毫秒，不卡界面）。同一个型码＋微调＋精度只算一次
import { buildMeshes } from "./figure-sdf.js";

const cache = new Map();
self.onmessage = ({ data: { id, code, mods, step } }) => {
  const key = JSON.stringify([code, mods, step]);
  let r = cache.get(key);
  if (!r) {
    const m = buildMeshes(code, mods, step);
    r = { body: m.body, hair: m.hair };
    cache.set(key, r);
    if (cache.size > 24) cache.delete(cache.keys().next().value);
  }
  self.postMessage({ id, ...r });
};
