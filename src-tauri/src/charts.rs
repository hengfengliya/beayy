//! 周、月页的图（占比、每天的时间条、应用方块、流向图、应用关系图、专注热力图、切换与分心）用的一份数据。
//! 所有图从这一份里取，几张图的合计才对得上。时间＝电脑前台窗口＋手机前台，类别按 10 分钟摘要分。

use super::*;

/// 时间条、热力图一格多少分钟
const SLOT: i64 = 15;
/// 两个应用之间空档不到这么久（秒）算「从这个换到那个」
const HOP_GAP: f64 = 120.0;
/// 停留不到这么久（秒）的窗口只是路过，不算换过去
const HOP_MIN: f64 = 5.0;
/// 应用关系图最多几个应用
const NODES: usize = 14;

/// 一段前台：起、止（秒）、名字、包名、是不是手机
struct Use {
    a: f64,
    z: f64,
    name: String,
    id: String,
    phone: bool,
}

#[derive(Default)]
struct App {
    id: String,
    phone: bool,
    sec: f64,
    by: BTreeMap<String, f64>,
}

/// 同一个应用有几个进程、名字带一串副标题的，合成一个好认的名字
fn label(name: &str, id: &str) -> String {
    let key = format!("{id} {name}").to_lowercase();
    if key.contains("league") {
        return "英雄联盟".into();
    }
    if key.contains("wegame") {
        return "WeGame".into();
    }
    name.split(" - ").next().unwrap_or(name).trim().to_string()
}

/// 某天电脑的前台窗口（起、止、名字、包名），连着的同一个应用合成一段。
/// 系统的壳算给前一个应用：Windows 上全屏玩游戏时，前台常被记成搜索框（SearchHost），不接上会少掉几小时。
/// 扫原始记录慢，过去的日子算一次存盘（Beayy/daily/windows_日期.json，同 live_computer 的规矩）
fn windows_of(date: NaiveDate) -> Vec<(f64, f64, String, String)> {
    let cache = default_root().join("daily").join(format!("windows_{date}.json"));
    let today = Local::now().date_naive();
    let past = date < today;
    type Saved = (Vec<(String, String)>, Vec<(f64, f64, usize)>);
    if past {
        if let Some((apps, rows)) = fs::read(&cache).ok().and_then(|t| serde_json::from_slice::<Saved>(&t).ok()) {
            return rows.into_iter().filter_map(|(a, z, i)| apps.get(i).map(|x| (a, z, x.0.clone(), x.1.clone()))).collect();
        }
    }
    let (s, e) = day_bounds(date);
    let act = beayy_summary::Summarizer::new(default_root()).activity(s.with_timezone(&Utc), e.with_timezone(&Utc));
    let sec = |t: &DateTime<Utc>| (t.timestamp_millis() / 100) as f64 / 10.0;
    let out = fold(act.windows.iter().map(|(a, b, n, id)| (sec(a), sec(b), n.clone(), id.clone())));
    // 空的可能是别的电脑还没同步到，一周以后才当真
    if past && (!out.is_empty() || date < today - Duration::days(7)) {
        let mut apps: Vec<(String, String)> = vec![];
        let rows: Vec<(f64, f64, usize)> = out.iter().map(|(a, z, n, id)| {
            let i = apps.iter().position(|x| x.0 == *n && x.1 == *id).unwrap_or_else(|| { apps.push((n.clone(), id.clone())); apps.len() - 1 });
            (*a, *z, i)
        }).collect();
        let _ = fs::create_dir_all(cache.parent().unwrap());
        let _ = fs::write(&cache, serde_json::to_vec(&(apps, rows)).unwrap_or_default());
    }
    out
}

fn fold(windows: impl Iterator<Item = (f64, f64, String, String)>) -> Vec<(f64, f64, String, String)> {
    let mut out: Vec<(f64, f64, String, String)> = vec![];
    for (a, z, name, id) in windows {
        let shell = beayy_summary::is_shell(&id) || beayy_summary::is_shell(&name);
        let name = label(&name, &id);
        match out.last_mut() {
            Some(l) if a - l.1 < 1.0 && (shell || l.2 == name) => l.1 = l.1.max(z),
            // 接不上前一段的：离开过再回来，还是算给刚才那个
            Some(l) if shell => { let (n, i) = (l.2.clone(), l.3.clone()); out.push((a, z, n, i)) }
            None if shell => {}
            _ => out.push((a, z, name, id)),
        }
    }
    out
}

/// 电脑应用自己说得清的类别：游戏、影音、聊天。说不清的（浏览器、AI、编辑器）看当时在做什么
fn sure_group(id: &str, name: &str) -> Option<&'static str> {
    let key = format!("{id} {name}").to_lowercase();
    if ["league", "wegame", "steam", "英雄联盟"].iter().any(|k| key.contains(k)) {
        return Some("消遣");
    }
    Some(beayy_summary::phone_group(id, name)).filter(|g| ["消遣", "沟通"].contains(g))
}

/// 把一段摘要里各应用的秒数分到这段的几个类别：说得清的应用先占自己那类的份额，剩下的按余下的份额分
fn split(apps: &[(usize, Option<&'static str>, f64)], parts: &[(String, f64)]) -> Vec<(usize, String, f64)> {
    let total: f64 = apps.iter().map(|x| x.2).sum();
    let all: f64 = parts.iter().map(|x| x.1).sum();
    if total <= 0.0 || all <= 0.0 {
        return vec![];
    }
    let mut left: Vec<(String, f64)> = parts.iter().map(|(g, s)| (g.clone(), s / all * total)).collect();
    let mut out = vec![];
    let mut rest: Vec<(usize, f64)> = vec![];
    for (i, sure, sec) in apps {
        let mut sec = *sec;
        if let Some(p) = sure.and_then(|g| left.iter_mut().find(|p| p.0 == g)) {
            let take = sec.min(p.1);
            p.1 -= take;
            sec -= take;
            out.push((*i, p.0.clone(), take));
        }
        rest.push((*i, sec));
    }
    let room: f64 = left.iter().map(|x| x.1).sum();
    for (i, sec) in rest {
        for (g, r) in &left {
            if room > 0.0 {
                out.push((i, g.clone(), sec * r / room));
            }
        }
    }
    out.retain(|x| x.2 > 0.0);
    out
}

/// 一段日子的图。返回 {days: [{date, slots: {类别: {格: 秒}}, focus/slip: {格: 秒}, slips（那天没有卡片是 null）, longest}],
/// apps: [{name, bundle_id, phone, sec, by: {类别: 秒}}], links: [{a, b, n}]}；格＝当天第几个 15 分钟，a、b 是 apps 里的第几个
#[cfg_attr(not(beayy_mobile), tauri::command(async))]
pub fn get_charts(from: String, to: String) -> Result<Value, String> {
    let day = |s: &str| NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|e| e.to_string());
    let (mut d, z) = (day(&from)?, day(&to)?.min(Local::now().date_naive()));
    let (ev, names) = (phone_events(), app_names());
    let mut mine = self_segments();
    let sm = beayy_summary::Summarizer::new(default_root());
    let mut apps: BTreeMap<String, App> = BTreeMap::new();
    let mut hops: HashMap<(String, String), usize> = HashMap::new();
    let mut days = vec![];
    while d <= z {
        let ds = d.format("%Y-%m-%d").to_string();
        let t0 = day_bounds(d).0.timestamp() as f64;
        let slot = |t: f64| ((t - t0) / (SLOT * 60) as f64).floor() as i64;
        let mut slots: BTreeMap<String, BTreeMap<i64, f64>> = BTreeMap::new();
        // 一段时间按格子切开，各格按长短分到秒数
        let spread = |m: &mut BTreeMap<i64, f64>, a: f64, z: f64, sec: f64| {
            let mut t = a;
            while t < z {
                let next = (t0 + ((slot(t) + 1) * SLOT * 60) as f64).min(z);
                *m.entry(slot(t)).or_default() += sec * (next - t) / (z - a);
                t = next;
            }
        };
        // 用过的每一段，电脑和手机按先后排
        let mut uses: Vec<Use> = windows_of(d).into_iter().map(|(a, z, name, id)| Use { a, z, name, id, phone: false }).collect();
        uses.extend(phone_spans(ev.as_slice(), d).into_iter().filter(|x| x.2 != LOCK_ID).map(|(a, z, id)| Use { a, z, name: label(names.get(&id).unwrap_or(&id), &id), id, phone: true }));
        uses.sort_by(|a, b| a.a.total_cmp(&b.a));

        // 类别：电脑看这 10 分钟的摘要，手机和没有摘要的时段看应用本身
        let mut events = sm.events_of(&beayy_core::data_root(), d);
        let sessions = phone_day(ev.as_slice(), d, &names).and_then(|p| p["sessions"].as_array().cloned()).unwrap_or_default();
        beayy_summary::review(&mut events, &sessions);
        let at = |v: &Value| v.as_str().and_then(|s| DateTime::parse_from_rfc3339(s).ok()).map(|t| t.timestamp() as f64);
        // 手改过类型的卡，它那段时间跟着改
        let moved: Vec<(f64, f64, &str, &str)> = events.iter().filter_map(|c| Some((at(&c["start"])?, at(&c["end"])?, beayy_summary::activity_group(c["was"]["activity"].as_str()?), beayy_summary::activity_group(c["activity"].as_str()?)))).collect();
        let segs: Vec<(f64, f64, Vec<(String, f64)>)> = mine.remove(&ds).unwrap_or_default().iter().filter_map(|s| {
            let (a, z) = (at(&s["start"])?, at(&s["end"])?);
            let mid = (a + z) / 2.0;
            let mut parts: BTreeMap<String, f64> = BTreeMap::new();
            for p in s["parts"].as_array()? {
                let g = beayy_summary::activity_group(p["activity"].as_str().unwrap_or("其他"));
                let g = moved.iter().find(|m| m.0 <= mid && mid < m.1 && m.2 == g).map(|m| m.3).unwrap_or(g);
                *parts.entry(g.to_string()).or_default() += p["share"].as_f64().unwrap_or(0.0);
            }
            (!parts.is_empty()).then(|| (a, z, parts.into_iter().collect()))
        }).collect();
        let mut add = |u: &Use, g: &str, a: f64, z: f64, sec: f64| {
            let x = apps.entry(u.name.clone()).or_default();
            if x.id.is_empty() || x.phone && !u.phone {
                (x.id, x.phone) = (u.id.clone(), u.phone);
            }
            x.sec += sec;
            *x.by.entry(g.to_string()).or_default() += sec;
            spread(slots.entry(g.to_string()).or_default(), a, z, sec);
        };
        let mut inside: Vec<Vec<(usize, f64, f64)>> = vec![vec![]; segs.len()];
        for (i, u) in uses.iter().enumerate() {
            if u.phone {
                add(u, beayy_summary::phone_group(&u.id, &u.name), u.a, u.z, u.z - u.a);
                continue;
            }
            // 窗口按摘要切开；落在哪份摘要外面的，按应用本身分
            let mut t = u.a;
            while t < u.z {
                let hit = segs.iter().position(|s| s.0 <= t && t < s.1);
                let end = match hit {
                    Some(k) => segs[k].1.min(u.z),
                    None => segs.iter().map(|s| s.0).filter(|a| *a > t).fold(u.z, f64::min),
                };
                match hit {
                    Some(k) => inside[k].push((i, t, end)),
                    None => add(u, sure_group(&u.id, &u.name).unwrap_or_else(|| beayy_summary::phone_group(&u.id, &u.name)), t, end, end - t),
                }
                t = end;
            }
        }
        for (k, xs) in inside.iter().enumerate() {
            let list: Vec<(usize, Option<&'static str>, f64)> = xs.iter().enumerate().map(|(n, (i, a, z))| (n, sure_group(&uses[*i].id, &uses[*i].name), z - a)).collect();
            for (n, g, sec) in split(&list, &segs[k].2) {
                let (i, a, z) = xs[n];
                add(&uses[i], &g, a, z, sec);
            }
        }
        // 从哪个应用换到哪个：来回不分方向
        let mut last: Option<&Use> = None;
        for u in uses.iter().filter(|u| u.z - u.a >= HOP_MIN) {
            if let Some(l) = last.filter(|l| l.name != u.name && u.a - l.z <= HOP_GAP) {
                let k = if l.name < u.name { (l.name.clone(), u.name.clone()) } else { (u.name.clone(), l.name.clone()) };
                *hops.entry(k).or_default() += 1;
            }
            last = Some(u);
        }

        // 专注、分心：和今日回顾同一个判法。分心落在真刷手机的那几分钟，手标的算整张卡
        let (mut focus, mut slip): (BTreeMap<i64, f64>, BTreeMap<i64, f64>) = Default::default();
        let mut slips = 0;
        let mut longest = json!(null);
        for c in &events {
            let (Some(a), Some(z)) = (at(&c["start"]), at(&c["end"])) else { continue };
            let (sec, off) = (c["active_sec"].as_f64().unwrap_or(z - a), c["slip_sec"].as_f64().unwrap_or(0.0));
            if c["state"] == "focus" {
                spread(&mut focus, a, z, sec);
                if longest["sec"].as_f64().unwrap_or(0.0) < sec {
                    longest = json!({"sec": sec.round() as i64, "title": c["title"], "start": c["start"]});
                }
            }
            if off > 0.0 {
                slips += 1;
                let fun: Vec<(f64, f64)> = uses.iter().filter(|u| u.phone && u.z > a && u.a < z && beayy_summary::phone_group(&u.id, &u.name) == "消遣").map(|u| (u.a.max(a), u.z.min(z))).collect();
                let all: f64 = fun.iter().map(|x| x.1 - x.0).sum();
                if c["mark"] == "slip" || all <= 0.0 {
                    spread(&mut slip, a, z, off);
                } else {
                    for (x, y) in fun {
                        spread(&mut slip, x, y, off * (y - x) / all);
                    }
                }
            }
        }
        let whole = |m: BTreeMap<i64, f64>| m.into_iter().map(|(k, v)| (k.to_string(), json!(v.round() as i64))).filter(|x| x.1 != 0).collect::<Map<_, _>>();
        days.push(json!({
            "date": ds, "slips": if events.is_empty() { Value::Null } else { json!(slips) }, "longest": longest, "focus": whole(focus), "slip": whole(slip),
            "slots": slots.into_iter().map(|(g, m)| (g, Value::Object(whole(m)))).collect::<Map<_, _>>(),
        }));
        d += Duration::days(1);
    }
    let mut list: Vec<(String, App)> = apps.into_iter().filter(|x| x.1.sec >= 60.0).collect();
    list.sort_by(|a, b| b.1.sec.total_cmp(&a.1.sec));
    let top: HashMap<&str, usize> = list.iter().take(NODES).enumerate().map(|(i, x)| (x.0.as_str(), i)).collect();
    let mut links: Vec<(usize, usize, usize)> = hops.iter().filter_map(|((a, b), n)| Some((*top.get(a.as_str())?, *top.get(b.as_str())?, *n))).collect();
    links.sort_by(|a, b| b.2.cmp(&a.2).then(a.cmp(b)));
    Ok(json!({
        "from": from, "to": z.format("%Y-%m-%d").to_string(), "slot": SLOT, "days": days,
        "apps": list.iter().map(|(n, x)| json!({"name": n, "bundle_id": x.id, "phone": x.phone, "sec": x.sec.round() as i64, "by": x.by.iter().filter(|y| *y.1 >= 30.0).map(|(g, s)| (g.clone(), json!(s.round() as i64))).collect::<Map<_, _>>()})).collect::<Vec<_>>(),
        "links": links.iter().map(|(a, b, n)| json!({"a": a, "b": b, "n": n})).collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shell_windows_go_to_the_app_before() {
        let w = |a: f64, z: f64, n: &str, id: &str| (a, z, n.to_string(), id.to_string());
        let out = fold(vec![w(0.0, 10.0, "League of Legends (TM) Client", "LoL.exe"), w(10.0, 600.0, "Windows", "SearchHost.exe"), w(600.0, 700.0, "League of Legends", "LeagueClientUx.exe"), w(700.0, 800.0, "微信", "wx")].into_iter());
        assert_eq!(out.iter().map(|x| (x.0, x.1, x.2.as_str())).collect::<Vec<_>>(), vec![(0.0, 700.0, "英雄联盟"), (700.0, 800.0, "微信")]);
    }

    #[test]
    fn game_takes_leisure_first_and_totals_hold() {
        // 半小时游戏＋半小时浏览器，摘要说一半消遣一半沟通：游戏全归消遣，浏览器归沟通
        let parts = vec![("消遣".to_string(), 0.5), ("沟通".to_string(), 0.5)];
        let out = split(&[(0, Some("消遣"), 1800.0), (1, None, 1800.0)], &parts);
        let get = |i: usize, g: &str| out.iter().filter(|x| x.0 == i && x.1 == g).map(|x| x.2).sum::<f64>();
        assert_eq!((get(0, "消遣"), get(0, "沟通"), get(1, "沟通")), (1800.0, 0.0, 1800.0));
        // 游戏比消遣的份额多：多出来的跟着余下的分，合计不变
        let out = split(&[(0, Some("消遣"), 3000.0), (1, None, 600.0)], &parts);
        assert!((out.iter().map(|x| x.2).sum::<f64>() - 3600.0).abs() < 0.01);
    }
}
