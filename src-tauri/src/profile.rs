//! 画像的指标层：把今天页、日总结用的同一份每天汇总（data::get_day）交给 beayy-profile 算指标，
//! 写到 <数据根>/profile/metrics/。规矩对照用日总结的同一套规则（daily::check）。
//! 画像（解读和画像，L3、L4）：generate 出一期，catch_up 挂在日总结的补写里定时出，get_portrait 等给界面。
//! 调试：beayy --portrait <YYYY-Www｜YYYY-MM｜YYYY> 手动重出一期；beayy --profile-rebuild [起始日] 把历史全部补算；beayy --profile-dump <YYYY-MM-DD｜YYYY-MM｜YYYY-Www｜YYYY> 打印一天或一期。

use beayy_profile as bp;
use chrono::{DateTime, Local, Utc, NaiveDate, Offset, TimeZone, Timelike};
use serde_json::{json, Value};
use bp::portrait::{self as pt, DayText, Portrait};
use std::collections::BTreeMap;

fn offset_min(date: NaiveDate) -> i32 {
    Local.from_local_datetime(&date.and_hms_opt(12, 0, 0).unwrap()).single().map(|t| t.offset().fix().local_minus_utc() / 60).unwrap_or(0)
}

/// 某天的输入：和日总结取材料的方法一样（get_day，电脑缺了用自采事件实时算）。没有任何记录返回 None
pub fn day_input(date: NaiveDate) -> Option<bp::DayInput> {
    let mut day = crate::data::get_day_opt(date.format("%Y-%m-%d").to_string(), false);
    if day.is_null() {
        return None;
    }
    if day["live"].is_null() {
        day["live"] = crate::data::live_computer(date).unwrap_or(Value::Null);
    }
    // 只有外部数据包、没有自采事件的日子：用数据包里的电脑读数
    let computer = Some(day["live"].clone()).filter(|v| !v.is_null()).or_else(|| Some(day["pack"]["computer"].clone()).filter(|c| c["active_sec"].is_number()));
    let rules: Vec<bp::RuleResult> = crate::data::get_rules()
        .as_array()
        .cloned()
        .unwrap_or_default()
        .iter()
        .filter(|r| r["enabled"] != false)
        .map(|r| {
            let text = r["text"].as_str().unwrap_or("").to_string();
            let (_, ok) = crate::daily::check(&text, date, &day);
            bp::RuleResult { text, ok }
        })
        .collect();
    let opt = |v: &Value| Some(v.clone()).filter(|v| !v.is_null());
    let hour_titles = day["hours"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|h| h["title"] != "不在电脑前" && h["title"].as_str().map(|t| !t.is_empty()).unwrap_or(false))
        .map(|h| {
            let t = h["start"].as_str().and_then(|s| DateTime::parse_from_rfc3339(s).ok()).map(|t| t.with_timezone(&Local).hour()).unwrap_or(0);
            format!("{t:02}:00 {}", h["title"].as_str().unwrap_or(""))
        })
        .collect();
    Some(bp::DayInput {
        date,
        offset_min: offset_min(date),
        computer,
        segments: day["segments"].as_array().cloned().unwrap_or_default(),
        work: opt(&day["work"]),
        // 手机有记录以前的日子是缺数据，不是用了 0 分钟
        phone: opt(&day["phone"]).filter(|_| crate::data::phone_first_day().is_some_and(|d| date >= d)),
        health: opt(&day["health"]),
        places: opt(&day["places"]),
        speech: opt(&day["speech"]),
        rules: (!rules.is_empty()).then_some(rules),
        line: day["summary_md"].as_str().and_then(|m| crate::daily::section_of(m, "今天的一句话")),
        hour_titles,
        next_dawn: next_dawn(date),
        next_dawn_phone: next_dawn_phone(date),
    })
}

/// 次日 0–5 点在电脑前的区间
fn next_dawn(date: NaiveDate) -> Vec<(DateTime<Utc>, DateTime<Utc>)> {
    let next = date + chrono::Duration::days(1);
    if next > Local::now().date_naive() {
        return vec![];
    }
    let iso = |v: &Value| v.as_str().and_then(|s| DateTime::parse_from_rfc3339(s).ok()).map(|t| t.with_timezone(&Utc));
    crate::data::live_computer(next).map(|c| c["spans"].as_array().into_iter().flatten().filter_map(|x| Some((iso(&x[0])?, iso(&x[1])?))).collect()).unwrap_or_default()
}

/// 次日的手机会话（只用 5 点前的，由 beayy-profile 筛）
fn next_dawn_phone(date: NaiveDate) -> Vec<Value> {
    let next = date + chrono::Duration::days(1);
    if next > Local::now().date_naive() {
        return vec![];
    }
    crate::data::phone_of(next).and_then(|p| p["sessions"].as_array().cloned()).unwrap_or_default()
}

/// 最早有记录的那天：今天页列出来的日子、苹果健康、手机屏幕使用时间里最早的（装 Beayy 以前的也算）
fn first_day() -> Option<NaiveDate> {
    let listed = crate::data::list_days().iter().filter_map(|d| NaiveDate::parse_from_str(d["date"].as_str()?, "%Y-%m-%d").ok()).min();
    [listed, crate::health::first_day(), crate::data::phone_first_day()].into_iter().flatten().min()
}

/// 补算 [from, 今天]（from 默认最早有记录的那天）
pub fn rebuild(from: Option<NaiveDate>) -> Result<bp::store::Rebuilt, String> {
    let today = Local::now().date_naive();
    let from = from.or_else(first_day).ok_or("没有记录")?;
    let t0 = std::time::Instant::now();
    bp::store::rebuild(&beayy_core::data_root(), from, today, &bp::Thresholds::default(), day_input, |d, ok| {
        eprintln!("{d} {}", if ok { "✓" } else { "（没有记录）" });
    })
    .inspect(|r| eprintln!("算了 {} 天（{} 天没有记录），{} 期，{:.1} 秒", r.days, r.empty, r.periods.len(), t0.elapsed().as_secs_f64()))
}

/// 打印一天（按现在的数据重算，基线用已存的每天文件）或一期（用已存的每天文件重算）
pub fn dump(key: &str) -> Value {
    let root = beayy_core::data_root();
    let mut all = bp::store::load_days(&root);
    if let Ok(d) = NaiveDate::parse_from_str(key, "%Y-%m-%d") {
        let Some(inp) = day_input(d) else { return json!({ "error": "这一天没有记录" }) };
        let mut m = bp::compute_day(&inp);
        all.insert(d, m.clone());
        bp::period::day_baseline(&mut m, &all);
        return serde_json::to_value(m).unwrap_or_default();
    }
    match bp::Period::parse(key) {
        Some(p) => serde_json::to_value(bp::aggregate(&p, &all, Local::now().date_naive(), &bp::Thresholds::default())).unwrap_or_default(),
        None => json!({ "error": "认不出：要 YYYY-MM-DD、YYYY-MM、YYYY-Www 或 YYYY" }),
    }
}

// ---------- 解读和画像（L3、L4） ----------

/// 一天的原话：日总结的一句话、做成了什么、偏离，小时标题，规矩对照；全文留着校验原话
fn day_text(date: NaiveDate, m: &bp::DayMetrics) -> DayText {
    let md = crate::data::daily_md(&format!("日总结_{}.md", date.format("%Y%m%d"))).unwrap_or_default();
    let sec = |t: &str| crate::daily::section_of(&md, t);
    let hours: Vec<String> = m.material["hours"].as_array().into_iter().flatten().filter_map(|h| h.as_str().map(String::from)).collect();
    let line = sec("今天的一句话").or_else(|| m.material["line"].as_str().map(String::from)).filter(|l| !l.is_empty());
    let rules = m.maps.get("rules.by_rule").map(|r| r.iter().map(|(k, v)| (k.clone(), Some(*v >= 1.0))).collect()).unwrap_or_default();
    let full = format!("{md}\n{}\n{}", hours.join("\n"), line.clone().unwrap_or_default());
    DayText {
        line,
        done: sec("做成了什么").map(|s| pt::bullets(&s)).unwrap_or_default(),
        deviation: sec("偏离").map(|s| pt::bullets(&s)).unwrap_or_default(),
        hours,
        rules,
        full,
    }
}

/// 从 since 起记下的「画像」用量合计 {in, out, calls}
/// 画像的用量（portrait、portrait_backfill 都算）
fn usage_since(since: DateTime<Utc>) -> Value {
    let (mut i, mut o, mut n) = (0, 0, 0);
    let p = beayy_core::default_root().join("logs").join("llm_usage.jsonl");
    for line in std::fs::read_to_string(p).unwrap_or_default().lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let at = v["at"].as_str().and_then(|t| DateTime::parse_from_rfc3339(t).ok()).map(|t| t.with_timezone(&Utc));
        if v["kind"].as_str().map(|k| k.starts_with("portrait")).unwrap_or(false) && at.map(|t| t >= since).unwrap_or(false) {
            i += v["in"].as_i64().unwrap_or(0);
            o += v["out"].as_i64().unwrap_or(0);
            n += 1;
        }
    }
    json!({"in": i, "out": o, "calls": n})
}

fn portrait_log(line: &str) {
    use std::io::Write;
    let logs = beayy_core::default_root().join("logs");
    let _ = std::fs::create_dir_all(&logs);
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(logs.join("portrait.log")) {
        let _ = writeln!(f, "{} {line}", Local::now().format("%Y-%m-%d %H:%M"));
    }
}

/// 一期的材料和校验要用的东西
struct Prepared {
    p: bp::Period,
    pm: bp::PeriodMetrics,
    days: BTreeMap<NaiveDate, bp::DayMetrics>,
    texts: BTreeMap<NaiveDate, DayText>,
    prev: Vec<Portrait>,
    feedback: Vec<pt::Feedback>,
    bigfive: bp::bigfive::BigFive,
    /// 只有健康数据时加在材料最前面的一节，别的时候是空的
    note: String,
    user: String,
    tokens: usize,
}

/// 先把这期的指标重算到最新，再拼材料
fn prepare(key: &str) -> Result<Prepared, String> {
    let p = bp::Period::parse(key).ok_or("认不出：要 YYYY-MM、YYYY-Www 或 YYYY")?;
    let today = Local::now().date_naive();
    if p.start > today {
        return Err("这一期还没开始".into());
    }
    let root = beayy_core::data_root();
    let th = bp::Thresholds::default();
    bp::store::rebuild(&root, p.start, p.end.min(today), &th, day_input, |_, _| {})?;
    let pm = bp::store::read_period(&root, &p.key).ok_or("这一期没有记录")?;
    if pm.days_with_data == 0 {
        return Err("这一期没有记录".into());
    }
    let all = bp::store::load_days(&root);
    let days: BTreeMap<NaiveDate, bp::DayMetrics> = all.range(p.start..=p.end).map(|(d, m)| (*d, m.clone())).collect();
    let texts: BTreeMap<NaiveDate, DayText> = days.iter().map(|(d, m)| (*d, day_text(*d, m))).collect();
    // 前两期的画像：给模型看；紧挨着的上一期用来续连续期数
    let p1 = p.prev();
    let prev: Vec<Portrait> = [p1.key.clone(), p1.prev().key].iter().filter_map(|k| pt::load(&root, k, None)).collect();
    let feedback = pt::load_feedback(&root);
    let quiz = pt::load_quiz(&root);
    let bigfive = bp::bigfive::view(&pm.readings, quiz.as_ref());
    let refs: Vec<&Portrait> = prev.iter().collect();
    let (text, n) = pt::material(&pm, &days, &texts, &refs, &feedback, &bigfive);
    let mut past: Vec<bp::PeriodMetrics> = std::iter::successors(Some(p.prev()), |x| Some(x.prev()))
        .take(6)
        .filter_map(|x| bp::store::read_period(&root, &x.key))
        .collect();
    past.reverse();
    let note = pt::health_note(&pm, &past);
    let (user, tokens) = (format!("{note}{text}"), n + pt::est_tokens(&note));
    Ok(Prepared { p, pm, days, texts, prev, feedback, bigfive, note, user, tokens })
}

/// 调试：打印一期给模型的材料（不调模型）
pub fn material_of(key: &str) -> Result<String, String> {
    let x = prepare(key)?;
    Ok(format!("{}

（约 {} token）", x.user, x.tokens))
}

/// 出一期的画像：拼材料、问模型、校验、存一版新的。重写历史期算补历史，不占每月上限
pub fn generate(key: &str) -> Result<Portrait, String> {
    let past = bp::Period::parse(key).is_some_and(|p| p.is_past(Local::now().date_naive()));
    generate_as(key, if past { "portrait_backfill" } else { "portrait" })
}

/// kind：portrait（按时出、手动出）或 portrait_backfill（补历史，单独记账）
fn generate_as(key: &str, kind: &str) -> Result<Portrait, String> {
    let Prepared { p, pm, days, texts, prev, feedback, bigfive, note, user, tokens } = prepare(key)?;
    let root = beayy_core::data_root();
    let p1 = p.prev();
    let sm = beayy_summary::Summarizer::new(beayy_core::default_root()).for_period(&p.key);
    let lang = sm.out_lang().to_string();
    let system = if lang == "en" { format!("{}\n{}", pt::PROMPT, pt::EN_PROMPT) } else { pt::PROMPT.to_string() };
    let t0 = Utc::now();
    let answer = sm.ask_as(kind, &system, &user);
    let answer = answer.inspect_err(|e| portrait_log(&format!("{key}：{e}")))?;
    let (line, obs) = pt::parse_answer(&answer);
    let cx = pt::Check { pm: &pm, days: &days, texts: &texts };
    let direct = prev.iter().find(|x| x.key == p1.key);
    let (observations, mut dropped) = pt::settle(obs, &cx, direct, &feedback);
    // 自审：再问一次，例子撑不撑得住、有没有反例；没答上来就照原样
    let refs: Vec<&Portrait> = prev.iter().collect();
    let head = format!("{note}{}", pt::material_head(&pm, &days, &refs, &feedback, &bigfive));
    let mut review_system = pt::REVIEW_PROMPT.to_string();
    if lang == "en" {
        review_system += "\n输出语言：英文。line 和 text 用英文写，对用户用 you。";
    }
    let t1 = Utc::now();
    let reviewed = sm.ask_as(kind, &review_system, &pt::review_material(&head, &line, &observations));
    let review_usage = usage_since(t1);
    let (line, observations) = match reviewed {
        Ok(j) => {
            let (l, keep, gone) = pt::apply_review(&j, &line, observations, &pm);
            dropped.extend(gone);
            (l, keep)
        }
        Err(e) => {
            portrait_log(&format!("{key} 自审没做成：{e}"));
            (line, observations)
        }
    };
    for d in &dropped {
        portrait_log(&format!("{key} 丢掉 [{}] {}：{}（{}）", d.id, d.text, d.reason, d.detail));
    }
    let mut out = Portrait {
        v: pt::PORTRAIT_V,
        kind: Some(p.kind),
        key: p.key.clone(),
        from: pm.from.clone(),
        to: pm.to.clone(),
        version: 0,
        generated_at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
        lang,
        line: if pt::has_label(&line) { String::new() } else { line },
        observations,
        dropped,
        type16: pm.type16.clone(),
        bigfive,
        material_tokens: tokens,
        usage: {
            let mut u = usage_since(t0);
            u["review"] = review_usage;
            u
        },
    };
    let v = pt::save(&root, &mut out)?;
    portrait_log(&format!(
        "{key} 第 {v} 版：留下 {} 条，丢掉 {} 条，材料约 {tokens} token，实际 {}",
        out.observations.len(),
        out.dropped.len(),
        out.usage
    ));
    Ok(out)
}

// ---------- 定时：挂在日总结的补写里 ----------

fn state_path() -> std::path::PathBuf {
    pt::dir(&beayy_core::data_root()).join("state.json")
}

/// 该不该出：有记录、没出过或上次出的时候这期还没过完（现在过完了）、上次失败的到了重试时间
fn due(p: &bp::Period, days: &BTreeMap<NaiveDate, bp::DayMetrics>, st: &Value, today: NaiveDate) -> bool {
    if days.range(p.start..=p.end).next().is_none() {
        return false;
    }
    if st[&p.key]["retry_at"].as_i64().map(|t| t > Utc::now().timestamp()).unwrap_or(false) {
        return false;
    }
    match pt::load(&beayy_core::data_root(), &p.key, None) {
        None => true,
        Some(x) => p.end < today && NaiveDate::parse_from_str(&x.to, "%Y-%m-%d").map(|t| t < p.end).unwrap_or(true),
    }
}

/// 一期至少要几天有数据才出画像
fn min_days(k: bp::PeriodKind) -> usize {
    match k {
        bp::PeriodKind::Week => 4,
        bp::PeriodKind::Month => 7,
        bp::PeriodKind::Year => 30,
    }
}

/// 自动补多远：近 12 个月（苹果健康可能有好几年，全补会把一次性额度花在最老的几年上）；更早的期在「我」页点「生成」
const BACKFILL_MONTHS: u32 = 12;
/// 指标算多远（近 12 期的折线和「平时」要用到更早的）
const HISTORY_DAYS: i64 = 730;

/// 补历史要出的期，从旧到新：近 12 个月里有数据的每个月、碰到的每一年（今年也算），最近 8 个过完的周；已经有画像的不算
fn backfill_todo(days: &BTreeMap<NaiveDate, bp::DayMetrics>, st: &Value, today: NaiveDate) -> Vec<bp::Period> {
    let Some(first) = days.keys().next().copied() else { return vec![] };
    let first = first.max(today.checked_sub_months(chrono::Months::new(BACKFILL_MONTHS)).unwrap_or(today));
    let root = beayy_core::data_root();
    let mut ps = vec![];
    let mut m = bp::Period::of(bp::PeriodKind::Month, first);
    while m.end < today {
        ps.push(m.clone());
        m = bp::Period::of(bp::PeriodKind::Month, m.end + chrono::Duration::days(1));
    }
    let mut y = bp::Period::of(bp::PeriodKind::Year, first);
    while y.start <= today {
        ps.push(y.clone());
        y = bp::Period::of(bp::PeriodKind::Year, y.end + chrono::Duration::days(1));
    }
    let mut w = bp::Period::of(bp::PeriodKind::Week, today).prev();
    for _ in 0..8 {
        ps.push(w.clone());
        w = w.prev();
    }
    let rank = |k: bp::PeriodKind| match k {
        bp::PeriodKind::Week => 0,
        bp::PeriodKind::Month => 1,
        bp::PeriodKind::Year => 2,
    };
    ps.retain(|p| {
        days.range(p.start..=p.end).count() >= min_days(p.kind)
            && pt::load(&root, &p.key, None).is_none()
            && !st[&p.key]["retry_at"].as_i64().map(|t| t > Utc::now().timestamp()).unwrap_or(false)
    });
    ps.sort_by(|a, b| a.end.min(today).cmp(&b.end.min(today)).then(rank(a.kind).cmp(&rank(b.kind))));
    ps
}

fn read_state() -> Value {
    std::fs::read_to_string(state_path()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_else(|| json!({}))
}

fn write_state(st: &Value) {
    if let Some(dir) = state_path().parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::write(state_path(), serde_json::to_vec_pretty(st).unwrap_or_default());
}

/// 出一期，结果记进 state（失败的按次数退避：1、2、4、6 小时）
fn run_one(p: &bp::Period, kind: &str, st: &mut Value) -> Result<Portrait, String> {
    let r = generate_as(&p.key, kind);
    match &r {
        Ok(_) => {
            st[&p.key] = json!({"at": Utc::now().timestamp()});
            write_me_bundles();
        }
        Err(e) => {
            let fails = st[&p.key]["fails"].as_i64().unwrap_or(0) + 1;
            let wait = (3600 * (1i64 << (fails - 1).min(3))).min(6 * 3600);
            st[&p.key] = json!({"error": e, "fails": fails, "retry_at": Utc::now().timestamp() + wait});
        }
    }
    write_state(st);
    r
}

/// 指标的算法变了就加 1，让老数据重算一遍。2：手机有记录以前的日子算缺数据，不算 0
const HISTORY_V: u64 = 2;

/// 从 first（YYYY-MM-DD）起的指标算过了没有。两年的窗口每天往后挪，已经算得更早就不用再算
fn history_ready(st: &Value, first: &str) -> bool {
    st["_history_v"].as_u64() == Some(HISTORY_V) && st["_history_from"].as_str().is_some_and(|from| from <= first)
}

/// 指标从最早有记录的那天算起（装 Beayy 以前的健康、手机记录也算）；多出更早的记录、或算法变了才重算
fn ensure_history(st: &mut Value) {
    let Some(first) = first_day() else { return };
    let first = first.max(Local::now().date_naive() - chrono::Duration::days(HISTORY_DAYS));
    let key = first.to_string();
    if history_ready(st, &key) {
        return;
    }
    match rebuild(Some(first)) {
        Ok(_) => {
            st["_history_from"] = json!(key);
            st["_history_v"] = json!(HISTORY_V);
            write_state(st);
        }
        Err(e) => portrait_log(&format!("补算指标没做成：{e}")),
    }
}

/// 补出画像（日总结、周总结、月总结都补完以后才轮到它）：有 7 天数据（装以前的也算，最远算到两年前）就出第一份周画像；之后每周一出上周的，
/// 每月 1 日出上月的，1 月 1 日出去年的。按时的都出过了，再补历史（一轮最多 2 期）。返回这轮试着出了几份
pub fn catch_up(today: NaiveDate) -> usize {
    let root = beayy_core::data_root();
    let mut st = read_state();
    ensure_history(&mut st);
    let days = bp::store::load_days(&root);
    let yesterday = today - chrono::Duration::days(1);
    if days.range(..=yesterday).count() < 7 {
        return 0;
    }
    let last_week = bp::Period::of(bp::PeriodKind::Week, today - chrono::Duration::days(7));
    let mut todo = vec![];
    // 上周过完以后数据才满 7 天的：先出这周到昨天的（第一份），下周一再出完整的
    if days.range(..=last_week.end).count() >= 7 {
        todo.push(last_week);
    } else if pt::list(&root).iter().all(|x| x["kind"] != "week") {
        todo.push(bp::Period::of(bp::PeriodKind::Week, yesterday));
    }
    todo.push(bp::Period::of(bp::PeriodKind::Month, bp::Period::of(bp::PeriodKind::Month, today).start - chrono::Duration::days(1)));
    todo.push(bp::Period::of(bp::PeriodKind::Year, bp::Period::of(bp::PeriodKind::Year, today).start - chrono::Duration::days(1)));
    if let Some(p) = todo.into_iter().find(|p| due(p, &days, &st, today)) {
        let _ = run_one(&p, "portrait", &mut st);
        return 1;
    }
    let mut n = 0;
    for p in backfill_todo(&days, &st, today).into_iter().take(2) {
        n += 1;
        if run_one(&p, "portrait_backfill", &mut st).is_err() {
            break; // 额度用完、模型出错：这轮先停，下轮再试
        }
    }
    n
}

/// 命令行 --profile-backfill：先把指标算到最早那天，再从旧到新补完所有该有的画像；打印每期和用了多少 token
pub fn backfill_all() {
    let root = beayy_core::data_root();
    let today = Local::now().date_naive();
    let mut st = read_state();
    st["_history_from"] = Value::Null;
    ensure_history(&mut st);
    let days = bp::store::load_days(&root);
    let todo = backfill_todo(&days, &st, today);
    println!("最早 {}，{} 天有数据，要补 {} 期", days.keys().next().map(|d| d.to_string()).unwrap_or_default(), days.len(), todo.len());
    let (t0, mut ok, mut fail) = (std::time::Instant::now(), 0, 0);
    let mut total = 0i64;
    for p in todo {
        match run_one(&p, "portrait_backfill", &mut st) {
            Ok(x) => {
                let n = ["in", "out"].iter().map(|k| x.usage[k].as_i64().unwrap_or(0)).sum::<i64>();
                total += n;
                ok += 1;
                println!("{} ✓ {} token　{}", p.key, n, x.line);
            }
            Err(e) => {
                fail += 1;
                println!("{} ✗ {e}", p.key);
            }
        }
    }
    println!("补了 {ok} 期，失败 {fail} 期，共 {total} token，{:.0} 秒", t0.elapsed().as_secs_f64());
}

// ---------- 给界面的命令 ----------

/// 一期的画像（不给键给最新的一期，不给版本给最新的一版）
/// 一期的画像加上每条观察最近一次的纠正
fn portrait_value(root: &std::path::Path, key: &str, version: Option<u32>) -> Option<Value> {
    let p = pt::load(root, key, version)?;
    let mut v = serde_json::to_value(&p).ok()?;
    let fb = pt::latest_feedback(&pt::load_feedback(root));
    for o in v["observations"].as_array_mut().into_iter().flatten() {
        if let Some(f) = o["id"].as_str().and_then(|id| fb.get(id)) {
            o["feedback"] = json!({"verdict": f.verdict, "note": f.note, "key": f.key, "at": f.at});
        }
    }
    Some(v)
}

#[tauri::command(async)]
pub fn get_portrait(key: Option<String>, version: Option<u32>) -> Result<Value, String> {
    let root = beayy_core::data_root();
    let key = key.filter(|k| !k.is_empty()).or_else(|| pt::list(&root).first().and_then(|x| x["key"].as_str().map(String::from))).ok_or("还没有画像")?;
    portrait_value(&root, &key, version).ok_or_else(|| "这一期还没有画像".into())
}

/// 「我」页一次要的全部：有几天数据、有画像的期、这期的画像、维度卡（近 12 期）、16 型、大五对照。
/// key 不给：kind（week、month、year）里最新的一期；kind 也不给：最新的一期
#[tauri::command(async)]
pub fn get_me(key: Option<String>, kind: Option<String>) -> Result<Value, String> {
    let root = beayy_core::data_root();
    let all = bp::store::load_days(&root);
    let today = Local::now().date_naive();
    let yesterday = today - chrono::Duration::days(1);
    let periods = pt::list(&root);
    let open = open_periods(&all, &periods, today);
    let status = json!({
        "days": all.range(..=yesterday).count(),
        "need": 7,
        "sources": bp::view::source_days(all.values()),
        "rules": all.values().any(|d| d.has_source("rules")),
        "quiz": pt::load_quiz(&root).is_some(),
    });
    // 不给期：这种期里最新的画像；这种期还没有画像，就最新的一期有数据的
    let of_kind = |x: &&Value| kind.as_deref().map(|k| x["kind"] == k).unwrap_or(true);
    let key = key.filter(|k| !k.is_empty()).or_else(|| {
        periods.iter().find(of_kind).or_else(|| open.iter().rev().find(of_kind)).and_then(|x| x["key"].as_str().map(String::from))
    });
    let Some(key) = key else { return Ok(json!({"status": status, "periods": periods, "open": open, "key": null})) };
    let p = bp::Period::parse(&key).ok_or("认不出：要 YYYY-MM、YYYY-Www 或 YYYY")?;
    let portrait = portrait_value(&root, &key, None);
    let Some(pm) = bp::store::read_period(&root, &key) else {
        return Ok(json!({"status": status, "periods": periods, "open": open, "key": key, "portrait": portrait}));
    };
    let mut history = vec![];
    let mut q = p.prev();
    for _ in 1..bp::view::SERIES {
        history.push((q.key.clone(), bp::store::read_period(&root, &q.key)));
        q = q.prev();
    }
    history.reverse();
    let days: BTreeMap<NaiveDate, bp::DayMetrics> = all.range(p.start..=p.end).map(|(d, m)| (*d, m.clone())).collect();
    let feedback = pt::load_feedback(&root);
    let fixes = pt::latest_feedback(&feedback).values().filter(|f| f.key == key && f.verdict != "right").count();
    let quiz = pt::load_quiz(&root);
    Ok(json!({
        "status": status,
        "periods": periods,
        "open": open,
        "key": key,
        "period": {"kind": p.kind, "from": p.start.to_string(), "to": p.end.to_string(), "upto": pm.to, "partial": p.end >= today,
            "days": pm.days_with_data, "sources": bp::view::source_days(days.values())},
        "portrait": portrait,
        "fixes": fixes,
        "cards": bp::view::cards(&pm, &history, &days),
        "type16": bp::view::type16_view(&pm.type16),
        "figure": bp::view::figure_mods(&pm),
        "bigfive": bp::bigfive::view(&pm.readings, quiz.as_ref()),
        // 证据里引用的指标：名字和单位
        "metrics": bp::registry::METRICS.iter().map(|m| (m.id.to_string(), json!({"name": m.name, "unit": m.unit}))).collect::<serde_json::Map<String, Value>>(),
    }))
}

/// 有数据、还没有画像的期（周、月、年，从最早有数据的那期到这一期）：[{key, kind, from, to}]
fn open_periods(days: &BTreeMap<NaiveDate, bp::DayMetrics>, have: &[Value], today: NaiveDate) -> Vec<Value> {
    let Some(first) = days.keys().next().copied() else { return vec![] };
    let mut out = vec![];
    for kind in [bp::PeriodKind::Week, bp::PeriodKind::Month, bp::PeriodKind::Year] {
        let mut p = bp::Period::of(kind, first);
        while p.start <= today {
            if days.range(p.start..=p.end.min(today)).count() >= min_days(kind) && !have.iter().any(|x| x["key"] == p.key.as_str()) {
                out.push(json!({"key": p.key, "kind": kind, "from": p.start.to_string(), "to": p.end.to_string()}));
            }
            p = bp::Period::of(kind, p.end + chrono::Duration::days(1));
        }
    }
    out
}

/// 有画像的期，新的在前：[{key, kind, from, to, versions, line, generated_at, observations, code}]
#[tauri::command]
pub fn list_portraits() -> Value {
    json!(pt::list(&beayy_core::data_root()))
}

/// 对一条观察的纠正：verdict 是 right（对）、wrong（不对）、partial（不完全对），note 一句话
#[tauri::command]
pub fn save_feedback(key: String, id: String, verdict: String, note: Option<String>) -> Result<(), String> {
    let root = beayy_core::data_root();
    // 读数（metric:指标 id）也能纠正：原句记指标名
    let text = match id.strip_prefix("metric:") {
        Some(m) => bp::registry::get(m).map(|x| x.name.to_string()).ok_or("这期画像里没有这条观察")?,
        None => pt::load(&root, &key, None).and_then(|p| p.observations.into_iter().find(|o| o.id == id)).map(|o| o.text).ok_or("这期画像里没有这条观察")?,
    };
    if !["right", "wrong", "partial"].contains(&verdict.as_str()) {
        return Err("纠正只能是对、不完全对或不对".into());
    }
    pt::add_feedback(
        &root,
        pt::Feedback { id, key, verdict, note: note.unwrap_or_default().trim().to_string(), text, at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true) },
    )?;
    std::thread::spawn(write_me_bundles);
    Ok(())
}

/// 手机看「我」页用：手机不算画像，电脑把每期「我」页要的整份（同 get_me）存成 <数据根>/me/<期>.json，
/// 随同步传给手机（块名 me.<期>.json）。内容没变不重写，免得每轮重传；没有画像了的期删掉
pub fn write_me_bundles() {
    static BUSY: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let Ok(_g) = BUSY.try_lock() else { return };
    let root = beayy_core::data_root();
    let dir = root.join("me");
    if std::fs::create_dir_all(&dir).is_err() {
        return;
    }
    let keys: Vec<String> = pt::list(&root).iter().filter_map(|x| x["key"].as_str().map(String::from)).collect();
    for key in &keys {
        let Ok(v) = get_me(Some(key.clone()), None) else { continue };
        let text = serde_json::to_string(&v).unwrap_or_default();
        let f = dir.join(format!("{key}.json"));
        if std::fs::read_to_string(&f).ok().as_deref() != Some(text.as_str()) {
            let _ = std::fs::write(&f, text);
        }
    }
    for e in std::fs::read_dir(&dir).map(|r| r.flatten().collect::<Vec<_>>()).unwrap_or_default() {
        let n = e.file_name().to_string_lossy().to_string();
        if n.strip_suffix(".json").map(|k| !keys.iter().any(|x| x == k)).unwrap_or(false) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// 大五自评问卷：{items: [{n, text, trait}], scale: [{value, text}], latest}。text 是中文，界面用 tr() 翻（英文就是原题）
#[tauri::command]
pub fn get_quiz() -> Value {
    let items: Vec<Value> = bp::bigfive::ITEMS.iter().enumerate().map(|(i, it)| json!({"n": i + 1, "text": it.zh, "trait": it.trait_key})).collect();
    let scale: Vec<Value> = bp::bigfive::SCALE.iter().enumerate().map(|(i, s)| json!({"value": i + 1, "text": s.0})).collect();
    let traits: Vec<Value> = bp::bigfive::TRAITS.iter().map(|(k, n)| json!({"key": k, "name": n})).collect();
    json!({"items": items, "scale": scale, "traits": traits, "latest": pt::load_quiz(&beayy_core::data_root())})
}

/// 存一次作答（20 个，1–5，没答的 null），返回各维度得分。下一份画像起对照用它
#[tauri::command]
pub fn save_quiz(answers: Vec<Option<u8>>) -> Result<Value, String> {
    let scores = bp::bigfive::score(&answers)?;
    let q = bp::bigfive::Quiz { answers, at: Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true), scores };
    pt::save_quiz(&beayy_core::data_root(), &q)?;
    std::thread::spawn(write_me_bundles);
    serde_json::to_value(q).map_err(|e| e.to_string())
}

/// 手动重出一期的画像（存成新的一版，旧版留着）
#[tauri::command(async)]
pub fn regenerate_portrait(key: String) -> Result<Value, String> {
    generate(&key)?;
    write_me_bundles();
    get_portrait(Some(key), None)
}

/// 16 型卡的分享图：存进下载文件夹，在访达里选中它。返回存下的路径
#[tauri::command(async)]
pub fn save_share_image(name: String, png: String) -> Result<String, String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(png.trim_start_matches("data:image/png;base64,"))
        .map_err(|e| e.to_string())?;
    let home = std::env::var("HOME").map_err(|_| "找不到下载文件夹")?;
    let dir = std::path::Path::new(&home).join("Downloads");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let safe: String = name.chars().map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    let mut path = dir.join(format!("{safe}.png"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{safe}-{n}.png"));
        n += 1;
    }
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    let _ = std::process::Command::new("open").arg("-R").arg(&path).spawn();
    Ok(path.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_is_not_rebuilt_as_the_window_moves() {
        let st = json!({"_history_from": "2024-03-01", "_history_v": HISTORY_V});
        assert!(history_ready(&st, "2024-03-01"));
        assert!(history_ready(&st, "2024-03-02")); // 窗口往后挪一天
        assert!(!history_ready(&st, "2023-12-01")); // 多出更早的记录
        assert!(!history_ready(&json!({"_history_from": "2024-03-01"}), "2024-03-02")); // 旧算法
        assert!(!history_ready(&json!({}), "2024-03-01"));
    }
}
