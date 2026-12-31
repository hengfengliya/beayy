//! 事件卡：把一天的摘要按「事」切成卡片，一张卡是连着做的一件事，不按整点切。时间线、日总结都读它。
//!
//! 输入：各台电脑的摘要（summaries/、devices/<电脑>/summaries/）＋代码从原始事件里算的「每 5 分钟停在哪些窗口、发出去什么」
//! （摘要一份可能管一小时，里面没有时刻，起止要靠这个定）。
//! 输出：`<out>/events/YYYY-MM-DD.json` {v, sources, cards}。cards 按时间排、互不重叠；时长、app 由代码算，模型只切段和写字。
//!
//! 新摘要攒够一小时（或那天过完）才问一次模型；离新摘要 45 分钟以内的旧卡一起重切，跨小时的同一件事才合得上。

use super::*;
use chrono::{NaiveDate, TimeZone};

const VERSION: i64 = 1;
/// 一次最多切多长
const BATCH_HOURS: i64 = 4;
/// 往回看多久：结束在这以内的旧卡重切
const LOOKBACK_MIN: i64 = 45;
/// 摘要攒多久切一次
pub const WAIT_MIN: i64 = 60;
/// 一小时最多列几条发出去的话
const SENT_PER_HOUR: usize = 25;

const EVENTS_PROMPT: &str = "你在替用户把电脑记录整理成时间线。材料是一段时间里的分段摘要（一份管 10 分钟到 1 小时）、代码算的「每 5 分钟停在哪些窗口」、用户发出去的话。
请按「事」切成卡片：一张卡是连着做的一件事，从着手到停下或换事为止。全部用中文，对用户用「你」，不写「用户」。
怎么切：
- 看目的，不看窗口。为同一个目的查资料、问 AI、回消息、试用，都是同一件事；目的换了才换卡。
- 不按整点切。跨小时的同一件事合成一张，起止时刻照窗口记录和发送时刻定。
- 一张卡一般 15 分钟到 2 小时。不满 10 分钟的零碎并进挨着的卡，写进 also；只有前后都没有别的事才单独成卡。
- 几件事来回切换时，花时间最多的那件是主线，标题、概括、步骤只写主线，其余每件在 also 里写一句。
- 中间离开 30 分钟以上的，断成两张。
- 卡片按时间排，互不重叠，盖住材料里每一段有活动的时间；离开电脑的时间不要盖。
标题怎么写：
- 自己先问一句：下周再看到这个标题，知道自己做了什么吗？不知道就重写。
- 8–20 个字，动词开头，写清对哪个东西做了什么。只写一件事，不用「与」「和」「及」「、」把两件事连起来。
- 照实写到哪一步：没成的写「尝试……」「……没成」，不写「完成」「修好」。
- 不用空词当结尾：整理、处理、推进、跟进、沟通、设置。
- ✗「账号与工作台整理」 ✓「把旧邮箱绑定的账号迁到新邮箱」
- ✗「需求沟通与页面优化」 ✓「改报名页，去掉手机验证码」
- ✗「查看资料」 ✓「比较三家打印机的墨盒价格」
只写材料里有的事，不编造；看不到的不写，也不写「材料未显示」。密码、验证码、密钥、卡号一律不写。
只返回一个 JSON 对象，不要代码块：{\"cards\": [ … ]}，每张卡的字段：
  start、end: 起止时刻，\"HH:MM\"，在材料的时段以内
  title: 标题
  summary: 一两句，做了什么、到哪一步了，不重复标题
  done: 0–3 个对象，这段时间里做成的事，主线和顺手做的都算，每个 {\"at\": \"HH:MM\", \"text\": 一句话}。做成＝原来没有、不通、没定的，现在有了、通了、定了、交出去了，而且材料里看得到（页面显示成功、收到回执、试过能用、AI 回报已做好）。先问一句：晚上跟人说今天做成了什么，会提它吗？不会提的小动作不算：打开或启动软件、登录、填昵称、改语言、存密码、下单后收到确认、归档一条讨论。这一整批卡片里同一件事只写一条，写最后的结果，放在做成的那张卡上，前面的卡不写。只是着手、提了要求、问了、看了、聊了、查清了原因、记了草稿、报错、被拒，都不算；拿不准就不写，一件没有就空数组。text 8–22 个字，写哪样东西现在怎样，不写页面显示什么：✗「页面进入欢迎页」 ✓「新手机卡激活了」；✗「收到申诉回执邮件」 ✓「账号申诉已提交」
  steps: 2–6 个对象，主线的经过，每个 {\"at\": \"HH:MM\", \"text\": 一句话}
  also: 0–4 条字符串，同时顺手做的别的事
  project: 主线属于哪个项目或产品，优先沿用「已有的项目名」里的写法，看不出写空字符串
  activity: 主线的类型，只能填一个：编码、写作、设计、数据分析、方案讨论、评审验收、即时消息、邮件、会议通话、检索、阅读、规划、事务、配置维护、影音、刷信息流、游戏、其他。看人在做什么，不看做的是什么题材：做游戏、改游戏是编码或设计，玩游戏才是游戏；剪视频是设计，看视频才是影音。「其他」只在哪个都不沾时用
";

/// 一份摘要：文件名、哪台电脑、起止、头部、经过
struct Src {
    file: String,
    device: String,
    start: DateTime<Utc>,
    end: DateTime<Utc>,
    fm: Map<String, Value>,
    body: String,
}

fn iso(t: DateTime<Utc>) -> String {
    t.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

fn at(v: &Value) -> DateTime<Utc> {
    v.as_str().and_then(|s| DateTime::parse_from_rfc3339(s).ok()).map(|t| t.with_timezone(&Utc)).unwrap_or_default()
}

fn hhmm(t: DateTime<Utc>) -> String {
    t.with_timezone(&Local).format("%H:%M").to_string()
}

/// 本地某天的起止
fn bounds(date: NaiveDate) -> (DateTime<Utc>, DateTime<Utc>) {
    let f = |d: NaiveDate| Local.from_local_datetime(&d.and_hms_opt(0, 0, 0).unwrap()).earliest().map(|t| t.with_timezone(&Utc)).unwrap_or_default();
    (f(date), f(date + Duration::days(1)))
}

/// 模型给的「HH:MM」→ 时刻；24:00 是第二天零点
fn clock(date: NaiveDate, v: &Value) -> Option<DateTime<Utc>> {
    let (h, m) = v.as_str()?.trim().split_once(':')?;
    let (h, m): (i64, i64) = (h.parse().ok()?, m.get(..2)?.parse().ok()?);
    ((0..=24).contains(&h) && (0..60).contains(&m)).then(|| bounds(date).0 + Duration::minutes(h * 60 + m))
}

fn text(v: &Value) -> String {
    v.as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 标题犯了哪条
fn title_fault(t: &str) -> Option<&'static str> {
    let first = t.chars().next().unwrap_or(' ');
    let joined = ["与", "及", "、", "和", "并"].iter().any(|w| t.char_indices().any(|(i, _)| i > 0 && t[i..].starts_with(w)));
    // 「和张三讨论……」「把 A 和 B 合并」是一件事
    if joined && !['和', '与', '跟', '把', '给'].contains(&first) {
        return Some("像是把两件事连在一起，只留主线，另一件放进 also（确实是一件事就换个不用连词的说法）");
    }
    if ["整理", "处理", "推进", "跟进", "沟通", "设置", "查看", "相关事务"].iter().any(|w| t.ends_with(w)) {
        return Some("结尾是空词，写清对什么做了什么");
    }
    if t.contains("用户") {
        return Some("不写「用户」");
    }
    (clen(t) > 26).then_some("太长，压到 20 字以内")
}

/// 模型给的卡片里要它改的地方
fn faults(cards: &[Value]) -> Vec<String> {
    cards.iter().filter_map(|c| title_fault(&text(&c["title"])).map(|f| format!("「{}」：{f}", text(&c["title"])))).collect()
}

/// 模型给的卡片理顺：时刻夹进 [a, z)，按时间排，重叠的后一张让前一张，不满 3 分钟的丢掉
fn tidy(raw: &[Value], date: NaiveDate, a: DateTime<Utc>, z: DateTime<Utc>) -> Vec<Value> {
    // 模型常把当天结束写成 00:00，那是 24:00，不是一天的开头
    let (d0, d1) = bounds(date);
    let end = |v: &Value| clock(date, v).map(|t| if t == d0 { d1 } else { t });
    let mut xs: Vec<(DateTime<Utc>, DateTime<Utc>, &Value)> = raw
        .iter()
        .filter(|c| !text(&c["title"]).is_empty())
        .filter_map(|c| Some((clock(date, &c["start"])?.max(a), end(&c["end"])?.min(z), c)))
        .collect();
    xs.sort_by_key(|x| (x.0, x.1));
    let mut out: Vec<Value> = vec![];
    let mut last = a;
    for (s, e, c) in xs {
        let s = s.max(last);
        if e - s < Duration::minutes(3) {
            continue;
        }
        last = e;
        let list = |k: &str| -> Vec<String> { c[k].as_array().map(|v| v.iter().map(text).filter(|x| !x.is_empty()).collect()).unwrap_or_default() };
        let timed = |k: &str| -> Vec<Value> { c[k].as_array().map(|v| v.iter().filter(|x| !text(&x["text"]).is_empty())
            .map(|x| json!({"at": clock(date, &x["at"]).map(|t| iso(t.clamp(s, e))), "text": text(&x["text"])})).collect()).unwrap_or_default() };
        out.push(json!({
            "start": iso(s), "end": iso(e), "title": text(&c["title"]), "summary": text(&c["summary"]), "done": timed("done").into_iter().map(|mut x| { x["text"] = json!(text(&x["text"]).trim_end_matches('。')); x }).collect::<Vec<_>>(),
            "steps": timed("steps"), "also": list("also"), "project": text(&c["project"]), "activity": canon_activity(c["activity"].as_str().unwrap_or("")),
        }));
    }
    out
}

/// 标题一样、中间隔了不到 30 分钟的合成一张（打游戏这种，模型爱按段拆）
fn join_same(cards: Vec<Value>) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    for c in cards {
        match out.last_mut() {
            Some(l) if l["title"] == c["title"] && at(&c["start"]) - at(&l["end"]) < Duration::minutes(30) => {
                l["end"] = c["end"].clone();
                for k in ["steps", "also", "done"] {
                    let more = c[k].as_array().cloned().unwrap_or_default();
                    if let Some(v) = l[k].as_array_mut() {
                        for x in more {
                            if !v.contains(&x) {
                                v.push(x);
                            }
                        }
                    }
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// 类型对一遍：10 分钟摘要已经按完整的说明打过标签。卡片填了「其他」，或填成某种消遣而标签里它占不到一成（做游戏被当成影音），就换成占得最多的那个；别的不动，卡片看得到整件事，比标签准
fn retype(cards: &mut [Value], src: &[&Src]) -> usize {
    let mut n = 0;
    for c in cards {
        let (s, e) = (at(&c["start"]), at(&c["end"]));
        let mut sum: Vec<(String, f64)> = vec![];
        for x in src {
            let (len, over) = ((x.end - x.start).num_seconds(), (x.end.min(e) - x.start.max(s)).num_seconds());
            if len <= 0 || over <= 0 {
                continue;
            }
            let sec = x.fm.get("active_sec").and_then(Value::as_f64).unwrap_or(0.0) * over as f64 / len as f64;
            for p in x.fm.get("parts").and_then(Value::as_array).into_iter().flatten() {
                let (a, v) = (text(&p["activity"]), sec * p["share"].as_f64().unwrap_or(0.0));
                if !crate::is_activity(&a) || a == "其他" {
                    continue;
                }
                match sum.iter_mut().find(|y| y.0 == a) {
                    Some(y) => y.1 += v,
                    None => sum.push((a, v)),
                }
            }
        }
        let all: f64 = sum.iter().map(|x| x.1).sum();
        let now = text(&c["activity"]);
        let has = sum.iter().find(|x| x.0 == now).map(|x| x.1).unwrap_or(0.0);
        let Some(top) = sum.iter().max_by(|x, y| x.1.total_cmp(&y.1)) else { continue };
        if all >= 60.0 && (now == "其他" || crate::activity_group(&now) == "消遣" && has < all * 0.1) {
            c["activity"] = json!(top.0);
            n += 1;
        }
    }
    n
}

/// 空着的时段：[a, z) 里没被卡片盖住的
fn gaps(cards: &[Value], a: DateTime<Utc>, z: DateTime<Utc>) -> Vec<(DateTime<Utc>, DateTime<Utc>)> {
    let (mut out, mut t) = (vec![], a);
    for c in cards {
        let (s, e) = (at(&c["start"]), at(&c["end"]));
        if e <= a || s >= z {
            continue;
        }
        if s > t {
            out.push((t, s));
        }
        t = t.max(e);
    }
    if t < z {
        out.push((t, z));
    }
    out
}

/// 一份摘要在这次要切的 [a, z) 里没被盖住的部分。摘要伸到外面的那截归旧卡管，不能再补一张，不然同一段时间有两张卡
fn holes(cards: &[Value], (s, e): (DateTime<Utc>, DateTime<Utc>), a: DateTime<Utc>, z: DateTime<Utc>) -> Vec<(DateTime<Utc>, DateTime<Utc>)> {
    gaps(cards, s.max(a), e.min(z))
}

impl Summarizer {
    /// 这一天各台电脑有活动的摘要，按时间排
    fn day_sources(&self, date: NaiveDate) -> Vec<Src> {
        static REC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?ms)^## Recording summary\n+(.+?)(?:\n## |\z)").unwrap());
        let (a, z) = bounds(date);
        let me = beayy_core::local_device();
        let mut dirs = vec![(self.out_dir(), me.clone())];
        for d in read_dir_sorted(&self.devices()) {
            let n = d.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
            if n != me && is_computer(&n) {
                dirs.push((d.join("summaries"), n));
            }
        }
        let mut out = vec![];
        for (dir, device) in dirs {
            for p in read_dir_sorted(&dir) {
                let f = p.file_name().map(|x| x.to_string_lossy().into_owned()).unwrap_or_default();
                let (Some(mins), Ok(start)) = (summary_minutes(&f), NaiveDateTime::parse_from_str(f.get(..19).unwrap_or(""), "%Y-%m-%dT%H-%M-%S")) else { continue };
                let start = start.and_utc();
                if start < a || start >= z {
                    continue;
                }
                let md = fs::read_to_string(&p).unwrap_or_default();
                let fm = front(&md);
                if fm.get("title").and_then(Value::as_str) == Some(IDLE_TITLE) {
                    continue;
                }
                let body = REC.captures(&md).map(|c| c[1].trim().to_string()).unwrap_or_default();
                out.push(Src { file: format!("{device}/{f}"), device: device.clone(), start, end: (start + Duration::minutes(mins)).min(z), fm, body });
            }
        }
        out.sort_by(|x, y| (x.start, &x.file).cmp(&(y.start, &y.file)));
        out
    }

    /// 每 5 分钟停得最久的几个窗口（连着一样的合成一行）和发出去的话
    fn trail(&self, a: DateTime<Utc>, z: DateTime<Utc>, names: &[String]) -> (Vec<String>, Vec<String>) {
        let mut ev: Vec<Ev> = names.iter().filter(|n| seg_start(n) < z && seg_start(n) + Duration::minutes(10) > a).flat_map(|n| self.load(n)).filter(|e| ts(e) >= a && ts(e) < z).collect();
        ev.sort_by_key(ts);
        let spans = self.compute(a, z, names).spans;
        let points: Vec<(DateTime<Utc>, String)> = ev.iter()
            .filter(|e| POINT_TYPES.contains(&ty(e)) && !s(e, "app_name").is_empty() && s(e, "bundle_id") != "com.apple.loginwindow")
            .map(|e| {
                let (app, win) = (s(e, "app_name"), s(e, "window_title").trim());
                (ts(e), if win.is_empty() || win == app { app.to_string() } else { format!("{app}｜{}", cut(win, 40)) })
            })
            .collect();
        let n = ((z - a).num_minutes() as usize).div_ceil(5);
        let mut bins: Vec<Vec<(String, i64)>> = vec![vec![]; n];
        for (i, (t, k)) in points.iter().enumerate() {
            let end = points.get(i + 1).map(|p| p.0).filter(|x| (*x - *t).num_seconds() <= MAX_GAP).unwrap_or(*t + Duration::seconds(60)).min(z);
            for (sa, sz) in &spans {
                let (mut x, y) = ((*t).max(*sa), end.min(*sz));
                while x < y {
                    let b = ((x - a).num_seconds() / 300) as usize;
                    let stop = (a + Duration::seconds((b as i64 + 1) * 300)).min(y);
                    let sec = (stop - x).num_milliseconds();
                    match bins[b.min(n - 1)].iter_mut().find(|q| q.0 == *k) {
                        Some(q) => q.1 += sec,
                        None => bins[b.min(n - 1)].push((k.clone(), sec)),
                    }
                    x = stop;
                }
            }
        }
        let mut rows: Vec<(usize, usize, String)> = vec![];
        for (i, b) in bins.iter_mut().enumerate() {
            b.sort_by(|x, y| y.1.cmp(&x.1));
            let top: Vec<String> = b.iter().filter(|x| x.1 >= 20_000).take(3).map(|x| x.0.clone()).collect();
            let line = if top.is_empty() { "离开".to_string() } else { top.join("；") };
            match rows.last_mut() {
                Some(r) if r.2 == line && r.1 == i => r.1 = i + 1,
                _ => rows.push((i, i + 1, line)),
            }
        }
        let t = |i: usize| hhmm(a + Duration::minutes(i as i64 * 5));
        let windows = rows.into_iter().map(|(x, y, l)| format!("{}–{} {l}", t(x), t(y))).collect();
        let mut sent = vec![];
        let (mut hour, mut k, mut last) = (String::new(), 0, String::new());
        for e in ev.iter().filter(|e| ty(e) == "keyboard.submit" && !actor(e).starts_with("代理")) {
            let x = text_of(e).split_whitespace().collect::<Vec<_>>().join(" ");
            let h = hhmm(ts(e))[..2].to_string();
            if h != hour {
                (hour, k) = (h, 0);
            }
            if x.is_empty() || x == last || k >= SENT_PER_HOUR {
                continue;
            }
            k += 1;
            sent.push(format!("{} @{}：{}", hhmm(ts(e)), cut(s(e, "window_title"), 24), cut(&x, 60)));
            last = x;
        }
        (windows, sent)
    }

    fn events_material(&self, date: NaiveDate, a: DateTime<Utc>, z: DateTime<Utc>, src: &[&Src], names: &[String], known: &[String]) -> String {
        let many = src.iter().map(|x| &x.device).collect::<HashSet<_>>().len() > 1;
        let g = |x: &Src, k: &str| x.fm.get(k).and_then(Value::as_str).unwrap_or("").to_string();
        let mut u = format!("日期：{date}，时段 {}–{}\n", hhmm(a), if hhmm(z) == "00:00" { "24:00".into() } else { hhmm(z) });
        if !known.is_empty() {
            u += &format!("已有的项目名：{}\n", known.join("、"));
        }
        u += "\n分段摘要：\n";
        for x in src {
            let dev = if many { format!("（{}）", if x.device.starts_with("win-") { "Windows" } else { "Mac" }) } else { String::new() };
            u += &format!("== {}–{}{dev} {}\n{}\n{}\n", hhmm(x.start), hhmm(x.end), g(x, "title"), g(x, "description"), x.body.lines().filter(|l| !l.trim().is_empty()).collect::<Vec<_>>().join("\n"));
        }
        let (w, sent) = self.trail(a, z, names);
        u += &format!("\n每 5 分钟停在哪些窗口：\n{}\n", w.join("\n"));
        if !sent.is_empty() {
            u += &format!("\n用户发出去的话：\n{}\n", sent.join("\n"));
        }
        u
    }

    /// 切 [a, z) 这一段。标题犯规的让模型改一次；有活动却没盖住的，补一张用摘要标题的
    fn events_ask(&self, date: NaiveDate, a: DateTime<Utc>, z: DateTime<Utc>, src: &[&Src], names: &[String], known: &[String]) -> Result<Vec<Value>, String> {
        let user = self.events_material(date, a, z, src, names, known);
        let (j, _) = self.chat("hourly", EVENTS_PROMPT, &user)?;
        let mut raw = j.get("cards").and_then(Value::as_array).cloned().unwrap_or_default();
        if tidy(&raw, date, a, z).is_empty() {
            return Err("模型没给出卡片".into());
        }
        let bad = faults(&raw);
        if !bad.is_empty() && self.out_lang() != "en" {
            let ask = format!("{user}\n上一次你切成了这样：\n{}\n\n这几个标题要改：\n{}\n照原来的格式把全部卡片重新交一遍，别的不动。\n", json!({"cards": raw}), bad.join("\n"));
            if let Ok((j, _)) = self.chat("hourly", EVENTS_PROMPT, &ask) {
                let again = j.get("cards").and_then(Value::as_array).cloned().unwrap_or_default();
                if !tidy(&again, date, a, z).is_empty() && faults(&again).len() < bad.len() {
                    raw = again;
                }
            }
        }
        let mut cards = join_same(tidy(&raw, date, a, z));
        for x in src {
            let act = self.compute(x.start, x.end, names).spans;
            for (s, e) in holes(&cards, (x.start, x.end), a, z) {
                let sec: i64 = act.iter().map(|(p, q)| ((*q).min(e) - (*p).max(s)).num_seconds().max(0)).sum();
                if sec < 180 {
                    continue;
                }
                // 漏得不长的归给挨着的卡；漏了一大段的补一张
                if e - s <= Duration::minutes(15) {
                    if let Some(c) = cards.iter_mut().rev().find(|c| at(&c["end"]) == s) {
                        c["end"] = json!(iso(e));
                        continue;
                    }
                    if let Some(c) = cards.iter_mut().find(|c| at(&c["start"]) == e) {
                        c["start"] = json!(iso(s));
                        continue;
                    }
                }
                let g = |k: &str| x.fm.get(k).and_then(Value::as_str).unwrap_or("").replace("用户", "你");
                cards.push(json!({"start": iso(s), "end": iso(e), "title": g("title"), "summary": g("description"), "done": [], "steps": [], "also": [], "project": "", "activity": "其他"}));
                cards.sort_by_key(|c| at(&c["start"]));
            }
        }
        retype(&mut cards, src);
        // 时长、app 由代码算
        for c in &mut cards {
            let act = self.compute(at(&c["start"]), at(&c["end"]), names);
            let mut apps: Vec<(String, i64)> = vec![];
            for (p, q, _, b) in &act.windows {
                match apps.iter_mut().find(|x| x.0 == *b) {
                    Some(x) => x.1 += (*q - *p).num_seconds(),
                    None => apps.push((b.clone(), (*q - *p).num_seconds())),
                }
            }
            apps.sort_by(|x, y| y.1.cmp(&x.1));
            c["active_sec"] = json!(act.spans.iter().map(|(p, q)| (*q - *p).num_seconds()).sum::<i64>());
            c["apps"] = json!(apps.into_iter().filter(|x| x.1 >= 30 && !x.0.is_empty()).map(|x| x.0).take(8).collect::<Vec<_>>());
        }
        Ok(cards)
    }

    /// 调试用：不问模型，按摘要的标签把已切好的卡片类型对一遍，返回改了几张
    pub fn events_retype(&self, out: &Path, date: NaiveDate) -> usize {
        let path = Self::events_path(out, date);
        let Some(mut st) = fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { return 0 };
        let src = self.day_sources(date);
        let n = st["cards"].as_array_mut().map(|v| retype(v, &src.iter().collect::<Vec<_>>())).unwrap_or(0);
        if n > 0 {
            let _ = fs::write(&path, serde_json::to_vec_pretty(&st).unwrap_or_default());
        }
        n
    }

    fn events_path(out: &Path, date: NaiveDate) -> PathBuf {
        out.join("events").join(format!("{date}.json"))
    }

    /// 这一天切好的卡片（没有就是空的）
    pub fn events_of(&self, out: &Path, date: NaiveDate) -> Vec<Value> {
        let v: Value = fs::read_to_string(Self::events_path(out, date)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        let al = self.aliases();
        let edits = edits_of(out, date);
        v["cards"].as_array().cloned().unwrap_or_default().into_iter().map(|mut c| {
            if let Some(p) = c["project"].as_str().and_then(|p| al.get(p)) {
                c["project"] = json!(p);
            }
            // 以前切的卡只有一句 result
            if !c["done"].is_array() {
                let r = text(&c["result"]);
                c["done"] = if r.is_empty() { json!([]) } else { json!([{"at": c["end"], "text": r}]) };
            }
            c.as_object_mut().map(|o| o.remove("result"));
            apply_edit(&mut c, &edits);
            c
        }).collect()
    }

    /// 手改一张卡的标题、类型（空＝不改这一项；都空＝还原），seen＝本人过目了，自动判的也算认可。另存一份，重切卡片时不丢：按时间认，盖住改动正中那一刻的卡就是它
    pub fn edit_event(&self, out: &Path, date: NaiveDate, start: &str, end: &str, title: &str, activity: &str, mark: &str, seen: bool) -> Result<(), String> {
        let (s, e) = (at(&json!(start)), at(&json!(end)));
        if e <= s {
            return Err("时间不对".into());
        }
        if !activity.is_empty() && !crate::is_activity(activity) {
            return Err(format!("没有「{activity}」这个类型"));
        }
        if !["", "focus", "slip", "none"].contains(&mark) {
            return Err(format!("没有「{mark}」这个标记"));
        }
        let mut xs = edits_of(out, date);
        let mid = s + (e - s) / 2;
        xs.retain(|x| !(at(&x["start"]) <= mid && mid < at(&x["end"])));
        let title: String = title.trim().chars().take(60).collect();
        if !title.is_empty() || !activity.is_empty() || !mark.is_empty() || seen {
            xs.push(json!({"start": start, "end": end, "title": title, "activity": activity, "mark": mark, "seen": seen}));
        }
        let path = edits_path(out, date);
        fs::create_dir_all(path.parent().unwrap_or(out)).map_err(|e| e.to_string())?;
        fs::write(path, serde_json::to_vec_pretty(&xs).unwrap_or_default()).map_err(|e| e.to_string())
    }

    /// 把这一天还没切的摘要切成卡片，存到 `out`/events/。最多问 `calls` 次模型（一次 4 小时），返回问了几次
    pub fn events_update(&self, out: &Path, date: NaiveDate, calls: usize, wait: i64, mut log: impl FnMut(String)) -> usize {
        let path = Self::events_path(out, date);
        let mut st: Value = fs::read_to_string(&path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or(Value::Null);
        if st["v"] != VERSION {
            st = json!({"v": VERSION, "sources": [], "cards": []});
        }
        let src = self.day_sources(date);
        let over = bounds(date).1 + Duration::minutes(15) < Utc::now();
        let (names, known) = (self.segment_names(), self.known_projects());
        let mut n = 0;
        while n < calls {
            let done: HashSet<&str> = st["sources"].as_array().map(|v| v.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
            let todo: Vec<&Src> = src.iter().filter(|x| !done.contains(x.file.as_str())).collect();
            let Some(first) = todo.first() else { break };
            if !over && first.start + Duration::minutes(wait) > Utc::now() {
                break;
            }
            let until = first.start + Duration::hours(BATCH_HOURS);
            let batch: Vec<&Src> = todo.iter().copied().filter(|x| x.start < until).collect();
            let old = st["cards"].as_array().cloned().unwrap_or_default();
            let mut a = first.start;
            let mut z = batch.iter().map(|x| x.end).max().unwrap_or(until);
            // 挨着的、压在上面的旧卡一起重切
            for c in &old {
                let (s, e) = (at(&c["start"]), at(&c["end"]));
                if e > first.start - Duration::minutes(LOOKBACK_MIN) && s < z {
                    a = a.min(s);
                    z = z.max(e);
                }
            }
            let inside: Vec<&Src> = src.iter().filter(|x| x.start < z && x.end > a).collect();
            n += 1;
            match self.events_ask(date, a, z, &inside, &names, &known) {
                Ok(new) => {
                    let mut cards: Vec<Value> = old.into_iter().filter(|c| at(&c["end"]) <= a || at(&c["start"]) >= z).collect();
                    log(format!("{date} {}–{} 切成 {} 张：{}", hhmm(a), hhmm(z), new.len(), new.iter().map(|c| text(&c["title"])).collect::<Vec<_>>().join(" / ")));
                    cards.extend(new);
                    cards.sort_by_key(|c| at(&c["start"]));
                    let mut files: Vec<String> = done.iter().map(|x| x.to_string()).collect();
                    files.extend(batch.iter().map(|x| x.file.clone()));
                    files.sort();
                    st = json!({"v": VERSION, "sources": files, "cards": cards});
                    let _ = fs::create_dir_all(out.join("events"));
                    if let Err(e) = fs::write(&path, serde_json::to_vec_pretty(&st).unwrap_or_default()) {
                        log(format!("{date} 事件卡写文件失败 {e}"));
                        break;
                    }
                }
                Err(e) => {
                    log(format!("{date} 事件卡：{e}"));
                    break;
                }
            }
        }
        n
    }
}

fn edits_path(out: &Path, date: NaiveDate) -> PathBuf {
    out.join("event_edits").join(format!("{date}.json"))
}

fn edits_of(out: &Path, date: NaiveDate) -> Vec<Value> {
    fs::read_to_string(edits_path(out, date)).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// 套上手改的标题、类型，原来的放进 `was`
fn apply_edit(c: &mut Value, edits: &[Value]) {
    let (s, e) = (at(&c["start"]), at(&c["end"]));
    let Some(x) = edits.iter().find(|x| {
        let (a, z) = (at(&x["start"]), at(&x["end"]));
        let mid = a + (z - a) / 2;
        s <= mid && mid < e
    }) else { return };
    if !text(&x["mark"]).is_empty() {
        c["mark"] = x["mark"].clone();
    }
    if x["seen"] == true {
        c["seen"] = json!(true);
    }
    if text(&x["title"]).is_empty() && text(&x["activity"]).is_empty() {
        return;
    }
    c["was"] = json!({"title": c["title"], "activity": c["activity"]});
    for k in ["title", "activity"] {
        if !text(&x[k]).is_empty() {
            c[k] = x[k].clone();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 3, 2).unwrap()
    }

    #[test]
    fn titles() {
        for bad in ["账号与工作台整理", "查看资料、回消息", "推进报名页改版跟进", "帮用户改报名页", "订单处理"] {
            assert!(title_fault(bad).is_some(), "{bad}");
        }
        for ok in ["改报名页，去掉手机验证码", "和张三定下周的排期", "把旧邮箱和新邮箱合并", "比较三家打印机的墨盒价格"] {
            assert_eq!(title_fault(ok), None, "{ok}");
        }
    }

    #[test]
    fn cards_never_overlap() {
        let (a, _) = bounds(day());
        let t = |h: i64| a + Duration::hours(h);
        let raw = [
            json!({"start": "10:30", "end": "12:30", "title": "乙", "activity": "写代码"}),
            json!({"start": "08:00", "end": "10:40", "title": "甲", "steps": [{"at": "07:00", "text": "早了"}, {"at": "x", "text": "没时刻"}]}),
            json!({"start": "10:41", "end": "10:42", "title": "太短"}),
            json!({"start": "11:00", "end": "11:30", "title": ""}),
            json!({"start": "坏的", "end": "11:30", "title": "丙"}),
        ];
        let c = tidy(&raw, day(), t(9), t(12));
        assert_eq!(c.iter().map(|x| text(&x["title"])).collect::<Vec<_>>(), ["甲", "乙"]);
        assert_eq!((at(&c[0]["start"]), at(&c[0]["end"])), (t(9), t(10) + Duration::minutes(40)));
        assert_eq!((at(&c[1]["start"]), at(&c[1]["end"])), (t(10) + Duration::minutes(40), t(12)));
        assert_eq!(at(&c[0]["steps"][0]["at"]), t(9), "步骤的时刻夹进这张卡");
        assert!(c[0]["steps"][1]["at"].is_null());
        assert_eq!(c[1]["activity"], "编码");
    }

    #[test]
    fn same_title_joins() {
        let (a, _) = bounds(day());
        let c = |h: i64, m: i64, z: i64, t: &str| json!({"start": iso(a + Duration::hours(h) + Duration::minutes(m)), "end": iso(a + Duration::hours(z)), "title": t, "done": [{"at": iso(a + Duration::hours(z)), "text": "领到奖励"}], "steps": [], "also": ["看公告"]});
        let r = join_same(vec![c(1, 0, 2, "打排位赛"), c(2, 10, 3, "打排位赛"), c(3, 40, 4, "打排位赛"), c(4, 0, 5, "写周报")]);
        assert_eq!(r.len(), 3, "隔 40 分钟的不合");
        assert_eq!(at(&r[0]["end"]), a + Duration::hours(3));
        assert_eq!(r[0]["also"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn midnight_and_gaps() {
        let (a, z) = bounds(day());
        assert_eq!(clock(day(), &json!("24:00")), Some(z));
        assert_eq!(clock(day(), &json!("25:00")), None);
        let cards = [json!({"start": iso(a + Duration::hours(1)), "end": iso(a + Duration::hours(2))})];
        assert_eq!(gaps(&cards, a, a + Duration::hours(3)), vec![(a, a + Duration::hours(1)), (a + Duration::hours(2), a + Duration::hours(3))]);
        assert!(gaps(&cards, a + Duration::hours(1), a + Duration::hours(2)).is_empty());
        // 一小时的摘要从 0:30 到 1:30，这次只切 1:00 以后：前半小时是旧卡的，不算空
        let half = Duration::minutes(30);
        assert!(holes(&cards, (a + half, a + half * 3), a + Duration::hours(1), z).is_empty());
    }

    #[test]
    fn edits_survive_recut() {
        let (a, _) = bounds(day());
        let c = |h: i64, z: i64| json!({"start": iso(a + Duration::hours(h)), "end": iso(a + Duration::hours(z)), "title": "原题", "activity": "事务"});
        let edits = [json!({"start": iso(a + Duration::hours(2)), "end": iso(a + Duration::hours(4)), "title": "", "activity": "编码"})];
        let mut x = c(1, 5);
        apply_edit(&mut x, &edits);
        assert_eq!((text(&x["title"]).as_str(), text(&x["activity"]).as_str()), ("原题", "编码"), "重切后起止变了也认得");
        assert_eq!(x["was"]["activity"], "事务");
        let mut m = c(1, 5);
        apply_edit(&mut m, &[json!({"start": edits[0]["start"], "end": edits[0]["end"], "title": "", "activity": "", "mark": "slip"})]);
        assert_eq!(m["mark"], "slip");
        assert!(m["was"].is_null(), "只标了分心，标题类型没动过");
        let mut y = c(4, 6);
        apply_edit(&mut y, &edits);
        assert!(y["was"].is_null());
    }

    #[test]
    fn edit_saves_and_restores() {
        let root = std::env::temp_dir().join(format!("beayy-edit-{}", std::process::id()));
        let (a, _) = bounds(day());
        let (s, e) = (iso(a + Duration::hours(1)), iso(a + Duration::hours(2)));
        fs::create_dir_all(root.join("events")).unwrap();
        fs::write(crate::Summarizer::events_path(&root, day()), json!({"v": VERSION, "sources": [], "cards": [{"start": s, "end": e, "title": "原题", "activity": "事务"}]}).to_string()).unwrap();
        let sm = crate::Summarizer::new(root.clone());
        sm.edit_event(&root, day(), &s, &e, "新题", "编码", "slip", false).unwrap();
        let c = &sm.events_of(&root, day())[0];
        assert_eq!((&c["title"], &c["activity"], &c["mark"], &c["was"]["title"]), (&json!("新题"), &json!("编码"), &json!("slip"), &json!("原题")));
        assert!(sm.edit_event(&root, day(), &s, &e, "", "没有这种", "", false).is_err());
        sm.edit_event(&root, day(), &s, &e, "", "", "", true).unwrap();
        let c = &sm.events_of(&root, day())[0];
        assert!(c["seen"] == true && c["mark"].is_null() && c["was"].is_null(), "只是过目，不算手改");
        sm.edit_event(&root, day(), &s, &e, "", "", "", false).unwrap();
        let c = &sm.events_of(&root, day())[0];
        assert_eq!(c["title"], "原题");
        assert!(c["was"].is_null() && c["mark"].is_null() && c["seen"].is_null());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn type_follows_segment_tags() {
        let (a, _) = bounds(day());
        let seg = |m: i64, parts: Value| Src {
            file: String::new(), device: String::new(), start: a + Duration::minutes(m), end: a + Duration::minutes(m + 10), body: String::new(),
            fm: json!({"active_sec": 600, "parts": parts}).as_object().cloned().unwrap(),
        };
        let src = [
            seg(0, json!([{"activity": "编码", "share": 0.7}, {"activity": "方案讨论", "share": 0.3}])),
            seg(10, json!([{"activity": "游戏", "share": 1.0}])),
            seg(20, json!([{"activity": "其他", "share": 1.0}])),
        ];
        let card = |m: i64, act: &str| json!({"start": iso(a + Duration::minutes(m)), "end": iso(a + Duration::minutes(m + 10)), "activity": act});
        let mut cs = vec![card(0, "影音"), card(0, "配置维护"), card(10, "其他"), card(20, "其他")];
        assert_eq!(retype(&mut cs, &src.iter().collect::<Vec<_>>()), 2);
        let got: Vec<String> = cs.iter().map(|c| text(&c["activity"])).collect();
        assert_eq!(got, ["编码", "配置维护", "游戏", "其他"], "消遣没依据的换掉，别的类型照旧，没标签的不动");
    }

    #[test]
    fn end_at_midnight_is_day_end() {
        let (_, z) = bounds(day());
        let c = tidy(&[json!({"start": "22:15", "end": "00:00", "title": "游玩《英雄联盟》"})], day(), z - Duration::hours(3), z);
        assert_eq!(c.len(), 1);
        assert_eq!((at(&c[0]["start"]), at(&c[0]["end"])), (z - Duration::minutes(105), z));
    }
}
