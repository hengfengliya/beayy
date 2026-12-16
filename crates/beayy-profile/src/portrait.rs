//! 解读和画像（L3、L4）：给模型的材料、模型回来的观察怎么校验、跨期追踪、画像文件。
//!
//! - 材料：本期指标和基线、上期的对比，每天的几个读数，每天总结里的原话（一句话、做成了什么、偏离、小时标题、规矩对照），
//!   以前的画像和用户的纠正。原始屏幕文字不发。一期控制在约 1.5 万 token。
//! - 校验：每条观察至少 2 条证据；日期、指标得真的有，数对得上；原话得在那天的总结里逐字找到；
//!   有一条证据不合格整条丢掉，记下原因；句子里不许有 MBTI 这类标签。
//! - 跨期：同一条观察（id 相同）连续 3 期成立升为「特质」；用户标「不对」的不再提，除非有那以后的新证据。
//! - 文件：`<数据根>/profile/portrait/<键>/<版本>.json`，键是 YYYY-Www、YYYY-MM、YYYY；重出一版加 1，旧版不覆盖。
//!   纠正在 `profile/feedback.json`，问卷在 `profile/quiz.json`。

use crate::bigfive::{BigFive, Quiz};
use crate::day::DayMetrics;
use crate::period::{Period, PeriodKind, PeriodMetrics};
use crate::registry;
use crate::type16::{Type16, NAMES};
use chrono::NaiveDate;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// 画像文件格式版本
pub const PORTRAIT_V: u32 = 1;
/// 一期材料的上限（估算的 token）
pub const BUDGET: usize = 15_000;
/// 连续几期成立算特质
pub const TRAIT_STREAK: u32 = 3;

pub const DIMS: [&str; 9] = [
    "time", "rhythm", "focus", "phone", "body", "rules", "place", "social", "interest",
];
pub const KINDS: [&str; 4] = ["trait", "change", "contradiction", "topic"];
const QUOTE_SOURCES: [&str; 5] = ["line", "done", "deviation", "hour", "rule"];

// ---------- 数据结构 ----------

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Evidence {
    /// YYYY-MM-DD，或这期的键（这期的汇总读数）
    pub date: String,
    /// metric、line、done、deviation、hour、rule
    pub source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Observation {
    pub id: String,
    pub dim: String,
    /// trait 特点、change 变化、contradiction 矛盾、topic 新话题
    pub kind: String,
    pub text: String,
    pub confidence: f64,
    pub evidence: Vec<Evidence>,
    /// 第一次出现在哪一期
    #[serde(default)]
    pub first_seen: String,
    /// 连续成立了几期（含这期）
    #[serde(default)]
    pub streak: u32,
    /// 连续 3 期成立：特质
    #[serde(default)]
    pub stable: bool,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Dropped {
    pub id: String,
    pub text: String,
    pub reason: String,
    /// 哪一处不合格（日期、指标、原话），给人查
    #[serde(default)]
    pub detail: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Portrait {
    pub v: u32,
    pub kind: Option<PeriodKind>,
    pub key: String,
    pub from: String,
    pub to: String,
    /// 第几版（同一期重出加 1）
    pub version: u32,
    pub generated_at: String,
    /// zh、en
    pub lang: String,
    /// 一句话画像
    pub line: String,
    pub observations: Vec<Observation>,
    /// 校验没过、或用户标过不对的
    pub dropped: Vec<Dropped>,
    pub type16: Type16,
    pub bigfive: BigFive,
    /// 这期材料估算的 token、模型实际用的 {in, out}
    #[serde(default)]
    pub material_tokens: usize,
    #[serde(default)]
    pub usage: Value,
}

/// 用户对一条观察的纠正
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Feedback {
    pub id: String,
    /// 在哪一期的画像上标的
    pub key: String,
    /// right 对、wrong 不对、partial 不完全对
    pub verdict: String,
    #[serde(default)]
    pub note: String,
    /// 当时那条观察的原句
    #[serde(default)]
    pub text: String,
    pub at: String,
}

/// 一天的原话：给模型看的片段，和校验原话用的全文
#[derive(Clone, Debug, Default)]
pub struct DayText {
    pub line: Option<String>,
    pub done: Vec<String>,
    pub deviation: Vec<String>,
    pub hours: Vec<String>,
    /// 规矩对照：（原文, 守住没有）
    pub rules: Vec<(String, Option<bool>)>,
    /// 校验原话用：那天的日总结全文＋小时标题＋一句话
    pub full: String,
}

// ---------- 读数的显示和解析 ----------

fn unit_of(id: &str) -> &'static str {
    if let Some(m) = registry::get(id) {
        return m.unit;
    }
    if id.ends_with("_sec") {
        "sec"
    } else if id.ends_with("_min") {
        "min"
    } else {
        "count"
    }
}

/// 给模型看的读数：秒折成分钟，钟点写 HH:MM（前一天、次日），占比两位小数
pub fn show(id: &str, raw: f64) -> String {
    match unit_of(id) {
        "sec" => format!("{:.0}", raw / 60.0),
        "min" | "steps" | "bpm" => format!("{:.0}", raw),
        "clock" => {
            let m = raw.round() as i64;
            let (pre, m) = if m < 0 {
                ("前一天 ", m + 1440)
            } else if m >= 1440 {
                ("次日 ", m - 1440)
            } else {
                ("", m)
            };
            format!("{pre}{:02}:{:02}", m / 60, m % 60)
        }
        "hour" => format!("{:.0} 点", raw),
        _ => {
            let s = format!("{:.2}", raw);
            s.trim_end_matches('0').trim_end_matches('.').to_string()
        }
    }
}

static CLOCK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(前一天|次日)?\s*(-?\d{1,2})[:：](\d{2})").unwrap());
static NUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-?\d+(\.\d+)?").unwrap());

/// 模型抄回来的读数还原成原始单位
pub fn parse_shown(id: &str, v: &Value) -> Option<f64> {
    let unit = unit_of(id);
    let s = match v {
        Value::Number(n) => n.to_string(),
        Value::String(s) => s.clone(),
        _ => return None,
    };
    if unit == "clock" {
        if let Some(c) = CLOCK.captures(&s) {
            let h: f64 = c[2].parse().ok()?;
            let m: f64 = c[3].parse().ok()?;
            let off = match c.get(1).map(|x| x.as_str()) {
                Some("前一天") => -1440.0,
                Some("次日") => 1440.0,
                _ => 0.0,
            };
            return Some(h * 60.0 + m + off);
        }
        return NUM.find(&s)?.as_str().parse().ok();
    }
    let x: f64 = NUM.find(&s)?.as_str().parse().ok()?;
    Some(match unit {
        "sec" => x * 60.0,
        "ratio" if s.contains('%') => x / 100.0,
        _ => x,
    })
}

/// 抄回来的数和真的对不对得上（按显示的精度）
fn close(id: &str, got: f64, real: f64) -> bool {
    let d = (got - real).abs();
    match unit_of(id) {
        // 钟点：差 1 分钟以内，不管写成前一天、次日还是当天
        "clock" => {
            let m = d.rem_euclid(1440.0);
            m.min(1440.0 - m) <= 1.01
        }
        "sec" => d <= 60.0_f64.max(real.abs() * 0.02),
        "min" | "steps" | "bpm" | "hour" => d <= 1.01_f64.max(real.abs() * 0.02),
        _ => d <= 0.011_f64.max(real.abs() * 0.02),
    }
}

// ---------- 校验 ----------

/// 校验用的上下文
pub struct Check<'a> {
    pub pm: &'a PeriodMetrics,
    pub days: &'a BTreeMap<NaiveDate, DayMetrics>,
    pub texts: &'a BTreeMap<NaiveDate, DayText>,
}

/// 句子里不许出现的标签
static LABELS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bMBTI\b|\b[EI][NS][TF][JP](-[AT])?\b|九型人格|Enneagram|星座|人格类型|personality type")
        .unwrap()
});

pub fn has_label(text: &str) -> bool {
    LABELS.is_match(text) || NAMES.iter().flatten().any(|n| text.contains(n))
}

/// 比原话：去掉空白和列表符号
fn norm(s: &str) -> String {
    s.chars()
        .filter(|c| {
            !c.is_whitespace()
                && !matches!(c, '-' | '*' | '>' | '#' | '「' | '」' | '“' | '”' | '"')
        })
        .collect()
}

/// 不合格的原因：reason 是固定的一句（界面能翻），detail 是哪一处（日期、指标、原话）
#[derive(Clone, Debug, PartialEq)]
pub struct Why {
    pub reason: &'static str,
    pub detail: String,
}

fn why(reason: &'static str, detail: String) -> Why {
    Why { reason, detail }
}

fn check_evidence(e: &Evidence, cx: &Check) -> Result<(), Why> {
    let from = NaiveDate::parse_from_str(&cx.pm.from, "%Y-%m-%d").ok();
    let to = NaiveDate::parse_from_str(&cx.pm.to, "%Y-%m-%d").ok();
    let day = NaiveDate::parse_from_str(&e.date, "%Y-%m-%d").ok();
    let period_level = e.date == cx.pm.key;
    if day.is_none() && !period_level {
        return Err(why("日期认不出", e.date.clone()));
    }
    if let Some(d) = day {
        if from.map(|f| d < f).unwrap_or(false) || to.map(|t| d > t).unwrap_or(false) {
            return Err(why("日期不在这期里", e.date.clone()));
        }
    }
    if e.source == "metric" {
        let full = e.metric.clone().unwrap_or_default();
        let (id, tag) = match full.split_once('@') {
            Some((a, b)) => (a.to_string(), Some(b.to_string())),
            None => (full.clone(), None),
        };
        let (id, key) = match id.split_once('[') {
            Some((a, b)) => (a.to_string(), Some(b.trim_end_matches(']').to_string())),
            None => (id, None),
        };
        let real: Option<f64> = if period_level {
            let r = cx
                .pm
                .readings
                .get(&id)
                .ok_or_else(|| why("没有这个指标", full.clone()))?;
            match (tag.as_deref(), &key) {
                (Some("base"), None) => r.base.as_ref().map(|b| b.p50),
                (Some("prev"), None) => r.prev,
                (None, Some(k)) => r.map.as_ref().and_then(|m| m.get(k)).copied(),
                (None, None) => r.value,
                _ => return Err(why("指标写法认不出", full.clone())),
            }
        } else {
            let d = cx
                .days
                .get(&day.unwrap())
                .ok_or_else(|| why("这天没有记录", e.date.clone()))?;
            match &key {
                Some(k) => d.maps.get(&id).and_then(|m| m.get(k)).copied(),
                None => d.get(&id),
            }
        };
        let real = real.ok_or_else(|| why("这个读数没有", format!("{} {full}", e.date)))?;
        let got = e
            .value
            .as_ref()
            .and_then(|v| parse_shown(&id, v))
            .ok_or_else(|| why("读数认不出", full.clone()))?;
        if !close(&id, got, real) {
            return Err(why(
                "数对不上",
                format!(
                    "{} {full}: {} / {}",
                    e.date,
                    e.value.as_ref().map(|v| v.to_string()).unwrap_or_default(),
                    show(&id, real)
                ),
            ));
        }
        return Ok(());
    }
    if !QUOTE_SOURCES.contains(&e.source.as_str()) {
        return Err(why("来源认不出", e.source.clone()));
    }
    let d = day.ok_or_else(|| why("原话要写那天的日期", e.date.clone()))?;
    let t = cx
        .texts
        .get(&d)
        .ok_or_else(|| why("这天没有原话", e.date.clone()))?;
    let q = norm(e.quote.as_deref().unwrap_or(""));
    if q.chars().count() < 4 {
        return Err(why("原话太短", e.quote.clone().unwrap_or_default()));
    }
    let hay = if e.source == "rule" {
        t.rules
            .iter()
            .map(|r| norm(&r.0))
            .collect::<Vec<_>>()
            .join("|")
    } else {
        norm(&t.full)
    };
    if !hay.contains(&q) {
        return Err(why(
            "原话找不到",
            format!("{} {}", e.date, e.quote.as_deref().unwrap_or("")),
        ));
    }
    Ok(())
}

/// 一条观察合不合格；不合格返回原因
pub fn check(o: &Observation, cx: &Check) -> Result<(), Why> {
    if o.text.trim().is_empty() {
        return Err(why("没有陈述", String::new()));
    }
    if has_label(&o.text) {
        return Err(why("用了人格类型标签", String::new()));
    }
    if !DIMS.contains(&o.dim.as_str()) {
        return Err(why("维度认不出", o.dim.clone()));
    }
    if !KINDS.contains(&o.kind.as_str()) {
        return Err(why("类型认不出", o.kind.clone()));
    }
    let distinct: BTreeSet<String> = o
        .evidence
        .iter()
        .map(|e| {
            format!(
                "{}|{}|{}|{}",
                e.date,
                e.source,
                e.metric.as_deref().unwrap_or(""),
                norm(e.quote.as_deref().unwrap_or(""))
            )
        })
        .collect();
    if distinct.len() < 2 {
        return Err(why("证据不到 2 条", distinct.len().to_string()));
    }
    for e in &o.evidence {
        check_evidence(e, cx)?;
    }
    Ok(())
}

// ---------- 模型的回答 ----------

static ID_OK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z0-9]+(-[a-z0-9]+)*$").unwrap());

/// 模型回来的 JSON → 一句话和观察（id 理顺、去重，置信度夹在 0–1）
pub fn parse_answer(j: &Map<String, Value>) -> (String, Vec<Observation>) {
    let line = j
        .get("line")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out = vec![];
    for (i, x) in j
        .get("observations")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        if !x.is_object() {
            continue;
        }
        let Ok(mut o) = serde_json::from_value::<Observation>(fix_obs(x)) else {
            continue;
        };
        o.id = o.id.trim().to_lowercase().replace(['_', ' '], "-");
        if !ID_OK.is_match(&o.id) {
            o.id = format!("{}-{}", o.dim, i + 1);
        }
        let base = o.id.clone();
        let mut k = 2;
        while seen.contains(&o.id) {
            o.id = format!("{base}-{k}");
            k += 1;
        }
        seen.insert(o.id.clone());
        o.confidence = if o.confidence.is_finite() {
            o.confidence.clamp(0.0, 1.0)
        } else {
            0.5
        };
        o.text = o.text.trim().to_string();
        out.push(o);
    }
    (line, out)
}

/// 模型偶尔少写字段：补成能读的样子
fn fix_obs(x: &Value) -> Value {
    let mut x = x.clone();
    for k in ["id", "dim", "kind", "text"] {
        if !x[k].is_string() {
            x[k] = json!("");
        }
    }
    if !x["confidence"].is_number() {
        x["confidence"] = json!(0.5);
    }
    if !x["evidence"].is_array() {
        x["evidence"] = json!([]);
    }
    if let Some(es) = x["evidence"].as_array_mut() {
        es.retain(|e| e.is_object());
        for e in es {
            for k in ["date", "source"] {
                if !e[k].is_string() {
                    e[k] = json!(e[k].as_i64().map(|n| n.to_string()).unwrap_or_default());
                }
            }
        }
    }
    x
}

// ---------- 跨期追踪、纠正 ----------

/// 最近一次纠正（同一条观察以后标的为准）
pub fn latest_feedback(all: &[Feedback]) -> BTreeMap<String, Feedback> {
    let mut m: BTreeMap<String, Feedback> = BTreeMap::new();
    for f in all {
        if m.get(&f.id).map(|x| x.at <= f.at).unwrap_or(true) {
            m.insert(f.id.clone(), f.clone());
        }
    }
    m
}

/// 置信度的上限：证据 2 条 0.6、3 条 0.75、更多 0.9；这期有记录的天不到一半再打八折
pub fn confidence_cap(evidence: usize, pm: &PeriodMetrics) -> f64 {
    let cap = match evidence {
        0..=2 => 0.6,
        3 => 0.75,
        _ => 0.9,
    };
    let span = NaiveDate::parse_from_str(&pm.from, "%Y-%m-%d")
        .ok()
        .zip(NaiveDate::parse_from_str(&pm.to, "%Y-%m-%d").ok())
        .map(|(a, b)| (b - a).num_days() + 1)
        .unwrap_or(1)
        .max(1);
    if (pm.days_with_data as f64) < span as f64 / 2.0 {
        cap * 0.8
    } else {
        cap
    }
}

/// 校验、对上一期续上连续期数、去掉标过「不对」又没新证据的。返回留下的和丢掉的
pub fn settle(
    obs: Vec<Observation>,
    cx: &Check,
    prev: Option<&Portrait>,
    feedback: &[Feedback],
) -> (Vec<Observation>, Vec<Dropped>) {
    let fb = latest_feedback(feedback);
    let mut keep = vec![];
    let mut dropped = vec![];
    for mut o in obs {
        if let Err(w) = check(&o, cx) {
            dropped.push(Dropped {
                id: o.id,
                text: o.text,
                reason: w.reason.into(),
                detail: w.detail,
            });
            continue;
        }
        if let Some(f) = fb.get(&o.id).filter(|f| f.verdict == "wrong") {
            // 新证据：标的那一期结束以后的日子
            let after = Period::parse(&f.key).map(|p| p.end);
            let fresh = o.evidence.iter().any(|e| {
                NaiveDate::parse_from_str(&e.date, "%Y-%m-%d")
                    .ok()
                    .zip(after)
                    .map(|(d, a)| d > a)
                    .unwrap_or(false)
            });
            if !fresh {
                dropped.push(Dropped {
                    id: o.id,
                    text: o.text,
                    reason: "用户标过不对，这期没有新证据".into(),
                    detail: f.key.clone(),
                });
                continue;
            }
        }
        match prev.and_then(|p| p.observations.iter().find(|x| x.id == o.id)) {
            Some(p) => {
                o.streak = p.streak.max(1) + 1;
                o.first_seen = if p.first_seen.is_empty() {
                    prev.unwrap().key.clone()
                } else {
                    p.first_seen.clone()
                };
            }
            None => {
                o.streak = 1;
                o.first_seen = cx.pm.key.clone();
            }
        }
        o.stable = o.streak >= TRAIT_STREAK;
        o.confidence =
            (o.confidence.min(confidence_cap(o.evidence.len(), cx.pm)) * 100.0).round() / 100.0;
        keep.push(o);
    }
    (keep, dropped)
}

// ---------- 材料 ----------

/// 估 token：汉字一个算一个，其余三个字符算一个
pub fn est_tokens(s: &str) -> usize {
    let (mut cjk, mut other) = (0usize, 0usize);
    for c in s.chars() {
        if (c as u32) >= 0x2E80 {
            cjk += 1;
        } else {
            other += 1;
        }
    }
    cjk + other.div_ceil(3)
}

/// 每天的读数表的列
const DAY_COLS: [&str; 10] = [
    "time.computer_sec",
    "focus.deep_blocks",
    "focus.longest_block_min",
    "rhythm.last_use",
    "phone.total_sec",
    "phone.pickups",
    "phone.night_pickups",
    "body.sleep_sec",
    "body.steps",
    "rules.kept",
];

fn unit_word(id: &str) -> &'static str {
    match unit_of(id) {
        "sec" | "min" => "分钟",
        "clock" => "时刻",
        "ratio" => "占比",
        "steps" => "步",
        _ => "",
    }
}

fn kind_word(k: PeriodKind) -> &'static str {
    match k {
        PeriodKind::Week => "周",
        PeriodKind::Month => "月",
        PeriodKind::Year => "年",
    }
}

/// 材料：给模型的用户消息；返回（正文, 估算的 token）。超了预算先砍小时标题，再砍做成了什么
pub fn material(
    pm: &PeriodMetrics,
    days: &BTreeMap<NaiveDate, DayMetrics>,
    texts: &BTreeMap<NaiveDate, DayText>,
    prev: &[&Portrait],
    feedback: &[Feedback],
    bigfive: &BigFive,
) -> (String, usize) {
    let head = material_head(pm, days, prev, feedback, bigfive);
    // （每天最多几条小时标题, 每天最多几条做成了什么）
    let mut text = String::new();
    for (hours, done) in [
        (usize::MAX, usize::MAX),
        (8, 4),
        (4, 3),
        (2, 2),
        (0, 2),
        (0, 1),
        (0, 0),
    ] {
        text = format!("{head}{}", material_days(texts, hours, done));
        if est_tokens(&text) <= BUDGET {
            break;
        }
    }
    let n = est_tokens(&text);
    (text, n)
}

fn material_head(
    pm: &PeriodMetrics,
    days: &BTreeMap<NaiveDate, DayMetrics>,
    prev: &[&Portrait],
    feedback: &[Feedback],
    bigfive: &BigFive,
) -> String {
    let mut s = format!(
        "# 这一期：{}（{}，{} 到 {}，有记录 {} 天）\n\n",
        pm.key,
        kind_word(pm.kind),
        pm.from,
        pm.to,
        pm.days_with_data
    );
    s += "## 指标\n\n这期的汇总读数（证据的 date 写这期的键）。每行：指标 id｜名字｜单位｜本期｜个人基线中位（落在平时 25–75% 之外的标偏高、偏低）｜上期。没写的是缺数据，不要猜。\n\n";
    for m in registry::METRICS {
        let Some(r) = pm.readings.get(m.id) else {
            continue;
        };
        if r.status != "ok" {
            continue;
        }
        let now = match (&r.value, &r.map) {
            (Some(v), _) => show(m.id, *v),
            (None, Some(map)) => {
                let mut xs: Vec<(&String, &f64)> = map.iter().collect();
                xs.sort_by(|a, b| b.1.partial_cmp(a.1).unwrap_or(std::cmp::Ordering::Equal));
                xs.iter()
                    .take(6)
                    .map(|(k, v)| format!("{k} {}", show("x.ratio", **v)))
                    .collect::<Vec<_>>()
                    .join("、")
            }
            _ => continue,
        };
        let base = r
            .base
            .as_ref()
            .filter(|_| r.value.is_some())
            .map(|b| {
                let tag = match b.outside.as_deref() {
                    Some("high") => "，偏高",
                    Some("low") => "，偏低",
                    _ => "",
                };
                format!("{}{tag}", show(m.id, b.p50))
            })
            .unwrap_or_else(|| "—".into());
        let prev = r.prev.map(|p| show(m.id, p)).unwrap_or_else(|| "—".into());
        s += &format!(
            "{}｜{}｜{}｜{}｜{}｜{}\n",
            m.id,
            m.name,
            unit_word(m.id),
            now,
            base,
            prev
        );
    }
    let t = &pm.type16;
    s += &format!("\n16 型（只供参考，句子里别用型名）：{}", t.code);
    for a in &t.axes {
        s += &format!(
            "；{} {}",
            a.name,
            a.side
                .as_ref()
                .and_then(|x| a.sides.iter().find(|y| &y.0 == x))
                .map(|y| y.1.clone())
                .unwrap_or_else(|| "不判".into())
        );
    }
    s += "\n\n## 每天的读数\n\n证据的 date 写那天的日期。列：日期";
    for c in DAY_COLS {
        let w = unit_word(c);
        s += &format!(
            "｜{c}{}",
            if w.is_empty() {
                String::new()
            } else {
                format!("（{w}）")
            }
        );
    }
    s += "\n";
    for (d, m) in days {
        s += &d.format("%Y-%m-%d").to_string();
        for c in DAY_COLS {
            s += "｜";
            s += &m.get(c).map(|v| show(c, v)).unwrap_or_else(|| "—".into());
        }
        s += "\n";
    }
    if !prev.is_empty() {
        s += "\n## 以前的画像\n\n同一件事这期还成立就沿用 id。\n\n";
        for p in prev {
            s += &format!("{}：{}\n", p.key, p.line);
            for o in &p.observations {
                s += &format!(
                    "- [{}] {}｜{}（已连续 {} 期）\n",
                    o.id,
                    o.dim,
                    o.text,
                    o.streak.max(1)
                );
            }
        }
    }
    let fb = latest_feedback(feedback);
    let fb: Vec<&Feedback> = fb.values().filter(|f| f.verdict != "right").collect();
    if !fb.is_empty() {
        s += "\n## 用户的纠正\n\n标「不对」的别再提，除非这期有新证据；「不完全对」的照用户说的改。\n\n";
        for f in fb {
            let v = if f.verdict == "wrong" {
                "不对"
            } else {
                "不完全对"
            };
            s += &format!("- [{}]（{}）{v}：{}", f.id, f.key, f.text);
            if !f.note.is_empty() {
                s += &format!("——用户说：{}", f.note);
            }
            s += "\n";
        }
    }
    s += "\n## 大五\n\n行为倾向（从指标推，置信度低）：";
    let lv = |x: &str| match x {
        "high" => "偏高",
        "low" => "偏低",
        _ => "中间",
    };
    s += &bigfive
        .behavior
        .iter()
        .map(|l| {
            format!(
                "{} {}",
                l.name,
                l.lean.as_deref().map(lv).unwrap_or("看不出")
            )
        })
        .collect::<Vec<_>>()
        .join("、");
    match &bigfive.self_scores {
        Some(sc) => {
            s += "\n自评问卷：";
            s += &crate::bigfive::TRAITS
                .iter()
                .filter_map(|(k, n)| {
                    sc.get(*k)
                        .map(|t| format!("{n} {}（{:.0}/100）", lv(&t.level), t.score))
                })
                .collect::<Vec<_>>()
                .join("、");
            s += "\n自评和记录不一致的维度，可以写成矛盾。";
        }
        None => s += "\n自评问卷：没做。",
    }
    s += "\n\n## 每天的原话\n\n原话证据只能从这里逐字抄。\n";
    s
}

fn material_days(texts: &BTreeMap<NaiveDate, DayText>, hours: usize, done: usize) -> String {
    let mut s = String::new();
    for (d, t) in texts {
        let mut lines = vec![];
        if let Some(l) = &t.line {
            lines.push(format!("一句话：{l}"));
        }
        if done > 0 && !t.done.is_empty() {
            lines.push(format!(
                "做成了什么：{}",
                t.done
                    .iter()
                    .take(done)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("；")
            ));
        }
        if !t.deviation.is_empty() {
            lines.push(format!("偏离：{}", t.deviation.join("；")));
        }
        if hours > 0 && !t.hours.is_empty() {
            lines.push(format!(
                "小时：{}",
                t.hours
                    .iter()
                    .take(hours)
                    .cloned()
                    .collect::<Vec<_>>()
                    .join("；")
            ));
        }
        if !t.rules.is_empty() {
            lines.push(format!(
                "规矩：{}",
                t.rules
                    .iter()
                    .map(|(r, ok)| format!(
                        "「{r}」{}",
                        match ok {
                            Some(true) => "守住",
                            Some(false) => "没守住",
                            None => "判不了",
                        }
                    ))
                    .collect::<Vec<_>>()
                    .join("；")
            ));
        }
        if lines.is_empty() {
            continue;
        }
        s += &format!("\n### {}\n{}\n", d.format("%Y-%m-%d"), lines.join("\n"));
    }
    s
}

/// 给模型的说明
pub const PROMPT: &str = "你是用户的画像分析师。下面是用户一段时间（一周、一个月或一年）的记录：指标和个人基线、上期的对比，每天的几个读数，每天总结里的原话，以前的画像和用户的纠正，大五的行为倾向和自评。请找出这段时间里关于这个人最值得说的 5–10 条观察，再写一句话画像。

什么是好的观察：把几样记录放在一起，看出一个他自己未必意识到的模式（比如哪几天一起出现了什么、说的和做的哪里对不上、什么在悄悄变）。只把一个指标和基线比一下的，最多写 2 条，挑变化最大的。宁可少而准，不要凑数。

要求：
- 每条观察只说一件事，一句话，具体，带数或事实；对用户用「你」。不评判好坏，不说教，不给建议。
- 证据要能直接支撑这句话，不放沾边的。
- 不用任何人格类型标签（MBTI、四个字母的类型、九型人格、星座之类），也不要用 16 型的名字。
- 类型 kind：trait（这期稳定的特点）、change（和基线或上期比的变化）、contradiction（矛盾：说的和做的、想的和做的、自评和记录不一致）、topic（新出现、消失或反复提起的兴趣和想法）。至少一条 topic：从原话里归纳这期在想什么、对什么感兴趣。
- 维度 dim 从这些里选：time 时间、rhythm 节律、focus 专注、phone 手机、body 身体、rules 言行一致、place 地点、social 社交、interest 兴趣与想法。
- 每条至少 2 条证据，证据只能用材料里有的：
  - 指标：{\"date\": 日期或这期的键, \"source\": \"metric\", \"metric\": 指标 id, \"value\": 照材料抄的读数}。这期的汇总读数，date 写这期的键；基线中位在 metric 后面加 \"@base\"，上期加 \"@prev\"；表的读数写成 \"time.projects[项目名]\"。每天的读数，date 写那天的日期。
  - 原话：{\"date\": 日期, \"source\": \"line\"（一句话）｜\"done\"（做成了什么）｜\"deviation\"（偏离）｜\"hour\"（小时标题）｜\"rule\"（规矩）, \"quote\": 从那天的原话里逐字抄的一段，不改字、不翻译，至少 4 个字}。
- 证据对不上（日期没有、数不对、原话找不到）的观察会被整条删掉，宁少勿错。
- 置信度 confidence：0–1，证据越多、越一致越高（程序还会按证据条数和这期的记录天数封顶）。
- id：英文小写和连字符，形如 rhythm-late-phone。以前画像里说过、这期还成立的同一件事，沿用原来的 id；用户标过「不对」的，除非这期有新证据，别再提。
- 一句话画像 line：30 字以内，像一个了解你的朋友说的，不带类型标签。

只输出 JSON：{\"line\": \"…\", \"observations\": [{\"id\": \"…\", \"dim\": \"…\", \"kind\": \"…\", \"text\": \"…\", \"confidence\": 0.7, \"evidence\": [ … ]}]}";

/// 英文输出时加在说明后面
pub const EN_PROMPT: &str = "输出语言：英文（这一条优先于上面的要求）。line 和 text 用英文写，对用户用 you；quote 照原文逐字抄（原文是中文就抄中文），id、dim、kind、source、metric 照原样。";

// ---------- 文件 ----------

pub fn dir(root: &Path) -> PathBuf {
    root.join("profile").join("portrait")
}

fn write(p: &Path, v: &impl Serialize) -> Result<(), String> {
    fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("json.tmp");
    fs::write(
        &tmp,
        serde_json::to_string_pretty(v).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    fs::rename(&tmp, p).map_err(|e| e.to_string())
}

/// 一期已有的版本号，从小到大
pub fn versions(root: &Path, key: &str) -> Vec<u32> {
    let mut v: Vec<u32> = fs::read_dir(dir(root).join(key))
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            e.file_name()
                .to_string_lossy()
                .strip_suffix(".json")?
                .parse()
                .ok()
        })
        .collect();
    v.sort();
    v
}

/// 存一版：版本号接着往下排，旧版不动。返回版本号
pub fn save(root: &Path, p: &mut Portrait) -> Result<u32, String> {
    let n = versions(root, &p.key).last().copied().unwrap_or(0) + 1;
    p.version = n;
    write(&dir(root).join(&p.key).join(format!("{n}.json")), p)?;
    Ok(n)
}

/// 读一期的某一版（不给版本读最新的）
pub fn load(root: &Path, key: &str, version: Option<u32>) -> Option<Portrait> {
    let n = version.or_else(|| versions(root, key).last().copied())?;
    serde_json::from_str(&fs::read_to_string(dir(root).join(key).join(format!("{n}.json"))).ok()?)
        .ok()
}

/// 有画像的期：键、种类、版本，新的在前
pub fn list(root: &Path) -> Vec<Value> {
    let mut out: Vec<(NaiveDate, Value)> = vec![];
    for e in fs::read_dir(dir(root)).into_iter().flatten().flatten() {
        let key = e.file_name().to_string_lossy().to_string();
        let Some(p) = Period::parse(&key) else {
            continue;
        };
        let vs = versions(root, &key);
        let Some(latest) = load(root, &key, None) else {
            continue;
        };
        out.push((
            p.end,
            json!({"key": key, "kind": p.kind, "from": p.start.to_string(), "to": p.end.to_string(),
                "versions": vs, "line": latest.line, "generated_at": latest.generated_at,
                "observations": latest.observations.len(), "code": latest.type16.code}),
        ));
    }
    // 同一天结束的（年底、月底、周日）：年在前，然后月、周
    out.sort_by(|a, b| b.0.cmp(&a.0).then(rank(&b.1).cmp(&rank(&a.1))));
    out.into_iter().map(|x| x.1).collect()
}

fn rank(v: &Value) -> u8 {
    match v["kind"].as_str() {
        Some("year") => 2,
        Some("month") => 1,
        _ => 0,
    }
}

fn feedback_path(root: &Path) -> PathBuf {
    root.join("profile").join("feedback.json")
}

pub fn load_feedback(root: &Path) -> Vec<Feedback> {
    fs::read_to_string(feedback_path(root))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_default()
}

/// 记一条纠正（追加，不改以前的）
pub fn add_feedback(root: &Path, f: Feedback) -> Result<(), String> {
    if !["right", "wrong", "partial"].contains(&f.verdict.as_str()) {
        return Err("纠正只能是对、不对、不完全对".into());
    }
    let mut all = load_feedback(root);
    all.push(f);
    write(&feedback_path(root), &all)
}

fn quiz_path(root: &Path) -> PathBuf {
    root.join("profile").join("quiz.json")
}

/// 问卷：{"latest": Quiz, "history": [Quiz]}
pub fn load_quiz(root: &Path) -> Option<Quiz> {
    let v: Value = serde_json::from_str(&fs::read_to_string(quiz_path(root)).ok()?).ok()?;
    serde_json::from_value(v["latest"].clone()).ok()
}

pub fn save_quiz(root: &Path, q: &Quiz) -> Result<(), String> {
    let mut v: Value = fs::read_to_string(quiz_path(root))
        .ok()
        .and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or_else(|| json!({"history": []}));
    if !v["history"].is_array() {
        v["history"] = json!([]);
    }
    if !v["latest"].is_null() {
        let old = v["latest"].clone();
        v["history"].as_array_mut().unwrap().push(old);
    }
    v["latest"] = serde_json::to_value(q).map_err(|e| e.to_string())?;
    write(&quiz_path(root), &v)
}

/// 日总结里一节的列表项（去掉「- 」）
pub fn bullets(section: &str) -> Vec<String> {
    section
        .lines()
        .map(|l| l.trim().trim_start_matches(['-', '*']).trim().to_string())
        .filter(|l| !l.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::period::{Baseline, Reading};

    fn pm() -> PeriodMetrics {
        let mut readings = BTreeMap::new();
        readings.insert(
            "rhythm.last_use".to_string(),
            Reading {
                status: "ok".into(),
                value: Some(1500.0),
                base: Some(Baseline {
                    n: 8,
                    p25: 1380.0,
                    p50: 1440.0,
                    p75: 1470.0,
                    pct: 90.0,
                    outside: Some("high".into()),
                    incl: false,
                }),
                prev: Some(1410.0),
                ..Default::default()
            },
        );
        readings.insert(
            "time.projects".to_string(),
            Reading {
                status: "ok".into(),
                map: Some([("示例应用".to_string(), 0.42)].into_iter().collect()),
                ..Default::default()
            },
        );
        PeriodMetrics {
            v: 1,
            kind: PeriodKind::Month,
            key: "2026-03".into(),
            from: "2026-03-01".into(),
            to: "2026-03-31".into(),
            days_with_data: 2,
            readings,
            type16: Type16::default(),
        }
    }

    fn day(date: &str, last_use: f64, computer: f64) -> DayMetrics {
        let mut m = DayMetrics {
            date: date.into(),
            ..Default::default()
        };
        m.values.insert("rhythm.last_use".into(), Some(last_use));
        m.values.insert("time.computer_sec".into(), Some(computer));
        m.values.insert("body.sleep_sec".into(), None);
        m
    }

    fn fixture() -> (
        PeriodMetrics,
        BTreeMap<NaiveDate, DayMetrics>,
        BTreeMap<NaiveDate, DayText>,
    ) {
        let d1 = NaiveDate::from_ymd_opt(2026, 3, 2).unwrap();
        let d2 = NaiveDate::from_ymd_opt(2026, 3, 3).unwrap();
        let days = [
            (d1, day("2026-03-02", 1530.0, 7200.0)),
            (d2, day("2026-03-03", -30.0, 3600.0)),
        ]
        .into_iter()
        .collect();
        let texts = [
            (
                d1,
                DayText {
                    line: Some("写了一天示例应用，夜里还在刷视频。".into()),
                    rules: vec![("21:00 以后不用电脑".into(), Some(false))],
                    full: "## 今天的一句话\n\n写了一天示例应用，夜里还在刷视频。\n\n## 偏离\n\n- 刷信息流约 43 分钟\n".into(),
                    ..Default::default()
                },
            ),
            (d2, DayText { full: "## 做成了什么\n\n- 读完一本讲园艺的书\n".into(), ..Default::default() }),
        ]
        .into_iter()
        .collect();
        (pm(), days, texts)
    }

    fn ev(
        date: &str,
        source: &str,
        metric: Option<&str>,
        value: Option<Value>,
        quote: Option<&str>,
    ) -> Evidence {
        Evidence {
            date: date.into(),
            source: source.into(),
            metric: metric.map(Into::into),
            value,
            quote: quote.map(Into::into),
        }
    }

    fn obs(id: &str, evidence: Vec<Evidence>) -> Observation {
        Observation {
            id: id.into(),
            dim: "rhythm".into(),
            kind: "trait".into(),
            text: "你常常过了 0 点才放下设备。".into(),
            confidence: 0.8,
            evidence,
            ..Default::default()
        }
    }

    #[test]
    fn shown_values_round_trip() {
        assert_eq!(show("rhythm.last_use", 1530.0), "次日 01:30");
        assert_eq!(show("rhythm.sleep_onset", -30.0), "前一天 23:30");
        assert_eq!(
            parse_shown("rhythm.last_use", &json!("次日 01:30")),
            Some(1530.0)
        );
        assert_eq!(show("time.computer_sec", 7200.0), "120");
        assert_eq!(
            parse_shown("time.computer_sec", &json!("120 分钟")),
            Some(7200.0)
        );
        assert_eq!(
            parse_shown("rhythm.past_midnight_share", &json!("62%")),
            Some(0.62)
        );
        // 钟点写成当天的 01:30 也认（差整 24 小时）
        assert!(close("rhythm.last_use", 90.0, 1530.0));
    }

    #[test]
    fn validator_accepts_real_and_rejects_fakes() {
        let (pm, days, texts) = fixture();
        let cx = Check {
            pm: &pm,
            days: &days,
            texts: &texts,
        };
        let good = obs(
            "rhythm-late",
            vec![
                ev(
                    "2026-03",
                    "metric",
                    Some("rhythm.last_use"),
                    Some(json!("次日 01:00")),
                    None,
                ),
                ev(
                    "2026-03",
                    "metric",
                    Some("rhythm.last_use@base"),
                    Some(json!("次日 00:00")),
                    None,
                ),
                ev(
                    "2026-03-02",
                    "metric",
                    Some("rhythm.last_use"),
                    Some(json!("次日 01:30")),
                    None,
                ),
                ev("2026-03-02", "line", None, None, Some("夜里还在刷视频")),
                ev(
                    "2026-03-02",
                    "deviation",
                    None,
                    None,
                    Some("刷信息流约 43 分钟"),
                ),
                ev("2026-03-02", "rule", None, None, Some("21:00 以后不用电脑")),
                ev(
                    "2026-03",
                    "metric",
                    Some("time.projects[示例应用]"),
                    Some(json!(0.42)),
                    None,
                ),
            ],
        );
        assert_eq!(check(&good, &cx), Ok(()));

        let one = |e: Evidence| {
            let mut o = good.clone();
            o.evidence = vec![good.evidence[0].clone(), e];
            check(&o, &cx)
        };
        // 伪造的日期：这期外、没有记录的一天
        assert!(
            one(ev(
                "2026-04-02",
                "metric",
                Some("rhythm.last_use"),
                Some(json!("次日 01:30")),
                None
            ))
            .unwrap_err()
            .reason
                == "日期不在这期里"
        );
        assert!(
            one(ev(
                "2026-03-09",
                "metric",
                Some("rhythm.last_use"),
                Some(json!("次日 01:30")),
                None
            ))
            .unwrap_err()
            .reason
                == "这天没有记录"
        );
        // 伪造的指标、对不上的数、缺的数
        assert!(
            one(ev(
                "2026-03",
                "metric",
                Some("mind.happiness"),
                Some(json!(1)),
                None
            ))
            .unwrap_err()
            .reason
                == "没有这个指标"
        );
        assert!(
            one(ev(
                "2026-03-02",
                "metric",
                Some("time.computer_sec"),
                Some(json!("300 分钟")),
                None
            ))
            .unwrap_err()
            .reason
                == "数对不上"
        );
        assert!(
            one(ev(
                "2026-03-02",
                "metric",
                Some("body.sleep_sec"),
                Some(json!("420")),
                None
            ))
            .unwrap_err()
            .reason
                == "这个读数没有"
        );
        // 原话对不上：改了字、别的日子的、太短
        assert!(
            one(ev(
                "2026-03-02",
                "line",
                None,
                None,
                Some("夜里还在刷短视频")
            ))
            .unwrap_err()
            .reason
                == "原话找不到"
        );
        assert!(
            one(ev("2026-03-03", "line", None, None, Some("夜里还在刷视频")))
                .unwrap_err()
                .reason
                == "原话找不到"
        );
        assert!(one(ev("2026-03-02", "line", None, None, Some("夜里"))).is_err());
        // 证据不够：只有一条、两条一模一样
        let mut o = good.clone();
        o.evidence.truncate(1);
        assert_eq!(check(&o, &cx).unwrap_err().reason, "证据不到 2 条");
        o.evidence.push(o.evidence[0].clone());
        assert_eq!(check(&o, &cx).unwrap_err().reason, "证据不到 2 条");
        // 标签
        let mut o = good.clone();
        o.text = "你是典型的 INTP。".into();
        assert_eq!(check(&o, &cx).unwrap_err().reason, "用了人格类型标签");
        o.text = "你像个守夜匠人。".into();
        assert!(check(&o, &cx).is_err());
    }

    #[test]
    fn tracking_streak_and_feedback() {
        let (pm, days, texts) = fixture();
        let cx = Check {
            pm: &pm,
            days: &days,
            texts: &texts,
        };
        let e = vec![
            ev(
                "2026-03-02",
                "metric",
                Some("rhythm.last_use"),
                Some(json!("次日 01:30")),
                None,
            ),
            ev("2026-03-02", "line", None, None, Some("夜里还在刷视频")),
        ];
        let mut prev = Portrait {
            key: "2026-02".into(),
            ..Default::default()
        };
        prev.observations = vec![Observation {
            id: "rhythm-late".into(),
            streak: 2,
            first_seen: "2026-01".into(),
            ..Default::default()
        }];
        let (keep, dropped) = settle(
            vec![obs("rhythm-late", e.clone()), obs("rhythm-new", e.clone())],
            &cx,
            Some(&prev),
            &[],
        );
        assert!(dropped.is_empty());
        assert_eq!(
            (keep[0].streak, keep[0].stable, keep[0].first_seen.as_str()),
            (3, true, "2026-01")
        );
        assert_eq!(
            (keep[1].streak, keep[1].stable, keep[1].first_seen.as_str()),
            (1, false, "2026-03")
        );

        // 2 月标过不对：3 月的证据是标了以后的新证据，照出；同一期（3 月）标的就不再出
        let fb = |key: &str, verdict: &str, at: &str| Feedback {
            id: "rhythm-late".into(),
            key: key.into(),
            verdict: verdict.into(),
            at: at.into(),
            ..Default::default()
        };
        let (keep, _) = settle(
            vec![obs("rhythm-late", e.clone())],
            &cx,
            None,
            &[fb("2026-02", "wrong", "2026-03-01T00:00:00Z")],
        );
        assert_eq!(keep.len(), 1);
        let (keep, dropped) = settle(
            vec![obs("rhythm-late", e.clone())],
            &cx,
            None,
            &[fb("2026-03", "wrong", "2026-04-01T00:00:00Z")],
        );
        assert!(keep.is_empty());
        assert_eq!(dropped[0].reason, "用户标过不对，这期没有新证据");
        // 后来又改标「对」：以最后一次为准
        let (keep, _) = settle(
            vec![obs("rhythm-late", e)],
            &cx,
            None,
            &[
                fb("2026-03", "wrong", "2026-04-01T00:00:00Z"),
                fb("2026-03", "right", "2026-04-02T00:00:00Z"),
            ],
        );
        assert_eq!(keep.len(), 1);
    }

    #[test]
    fn parse_answer_fixes_ids() {
        let j = json!({"line": " 一句 ", "observations": [
            {"id": "Rhythm_Late", "dim": "rhythm", "kind": "trait", "text": "a", "confidence": 3, "evidence": []},
            {"id": "rhythm-late", "dim": "rhythm", "kind": "trait", "text": "b", "evidence": []},
            {"id": "坏的", "dim": "focus", "kind": "change", "text": "c", "evidence": []},
            "不是对象"
        ]});
        let (line, obs) = parse_answer(j.as_object().unwrap());
        assert_eq!(line, "一句");
        let ids: Vec<&str> = obs.iter().map(|o| o.id.as_str()).collect();
        assert_eq!(ids, vec!["rhythm-late", "rhythm-late-2", "focus-3"]);
        assert_eq!(obs[0].confidence, 1.0);
    }

    #[test]
    fn material_stays_in_budget_and_files_keep_versions() {
        let (pm, days, _) = fixture();
        // 很长的一期：每天很多小时标题
        let texts: BTreeMap<NaiveDate, DayText> = (0..31)
            .map(|k| {
                let d = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap() + chrono::Duration::days(k);
                (
                    d,
                    DayText {
                        line: Some("示例的一句话".repeat(3)),
                        hours: (0..24)
                            .map(|h| format!("{h:02}:00 {}", "写示例应用的某个模块".repeat(4)))
                            .collect(),
                        ..Default::default()
                    },
                )
            })
            .collect();
        let (text, n) = material(&pm, &days, &texts, &[], &[], &BigFive::default());
        assert!(n <= BUDGET, "{n}");
        assert!(text.contains(
            "rhythm.last_use｜最后一次用设备｜时刻｜次日 01:00｜次日 00:00，偏高｜23:30"
        ));

        let root = std::env::temp_dir().join(format!("beayy-portrait-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let mut p = Portrait {
            key: "2026-03".into(),
            line: "第一版".into(),
            ..Default::default()
        };
        assert_eq!(save(&root, &mut p).unwrap(), 1);
        p.line = "第二版".into();
        assert_eq!(save(&root, &mut p).unwrap(), 2);
        assert_eq!(load(&root, "2026-03", Some(1)).unwrap().line, "第一版");
        assert_eq!(load(&root, "2026-03", None).unwrap().line, "第二版");
        assert_eq!(list(&root)[0]["versions"], json!([1, 2]));
        add_feedback(
            &root,
            Feedback {
                id: "x".into(),
                key: "2026-03".into(),
                verdict: "wrong".into(),
                at: "t".into(),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(add_feedback(
            &root,
            Feedback {
                verdict: "maybe".into(),
                ..Default::default()
            }
        )
        .is_err());
        assert_eq!(load_feedback(&root).len(), 1);
        let q = Quiz {
            answers: vec![Some(3); 20],
            at: "a".into(),
            ..Default::default()
        };
        save_quiz(&root, &q).unwrap();
        save_quiz(
            &root,
            &Quiz {
                at: "b".into(),
                ..q
            },
        )
        .unwrap();
        assert_eq!(load_quiz(&root).unwrap().at, "b");
        let _ = fs::remove_dir_all(&root);
    }
}
