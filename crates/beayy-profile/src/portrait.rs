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
use chrono::{Datelike, NaiveDate};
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

/// 画像的维度对应指标登记表里的哪个维度
fn reg_dim(dim: &str) -> &str {
    if dim == "rules" {
        "integrity"
    } else {
        dim
    }
}

/// 这个维度这期有没有数据：登记表里这个维度至少一个读数算出来了（兴趣与想法看有没有原话）
pub fn dim_has_data(dim: &str, pm: &PeriodMetrics, texts: &BTreeMap<NaiveDate, DayText>) -> bool {
    if dim == "interest" {
        return texts.values().any(|t| {
            t.line.is_some()
                || !t.done.is_empty()
                || !t.hours.is_empty()
                || !t.full.trim().is_empty()
        });
    }
    let d = reg_dim(dim);
    registry::METRICS
        .iter()
        .filter(|m| m.dim.key() == d)
        .any(|m| {
            pm.readings
                .get(m.id)
                .map(|r| {
                    r.status == "ok"
                        && (r.value.is_some()
                            || r.map.as_ref().map(|x| !x.is_empty()).unwrap_or(false))
                })
                .unwrap_or(false)
        })
}

/// 只有苹果健康的数据：没有电脑、手机的读数
pub fn health_only(pm: &PeriodMetrics) -> bool {
    let has = |d| dim_has_data(d, pm, &BTreeMap::new());
    has("body") && !has("time") && !has("focus") && !has("phone")
}

/// 句子提到的星期几：「周三」「星期三」算周三，「周末」算周末
static WEEKDAY_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:周|星期|礼拜)([一二三四五六日天末])").unwrap());

/// 提到了星期几，程序算的规律里却没有
fn unbacked_weekday(text: &str, pats: &[String]) -> bool {
    WEEKDAY_WORD.captures_iter(text).any(|c| {
        let w = format!("周{}", c[1].replace('天', "日"));
        let weekend = matches!(&c[1], "六" | "日" | "天");
        !pats.iter().any(|p| p.starts_with(&w) || (weekend && p.starts_with("周末")))
    })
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
    if !dim_has_data(&o.dim, cx.pm, cx.texts) {
        return Err(why("这个维度这期没有数据", o.dim.clone()));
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
    // 月、年里拿读数说星期几，或只有健康数据的期：要有程序算出的规律撑着。周画像说的是某一天，不拦
    let only_body = health_only(cx.pm);
    let long = cx.pm.kind != crate::period::PeriodKind::Week;
    let pats = (only_body || long).then(|| weekday_patterns(cx.days));
    for mut o in obs {
        let by_metric = o.evidence.iter().all(|e| e.source == "metric");
        if (only_body || by_metric) && pats.as_ref().is_some_and(|p| unbacked_weekday(&o.text, p)) {
            dropped.push(Dropped {
                id: o.id,
                text: o.text,
                reason: "星期几差得不明显".into(),
                detail: String::new(),
            });
            continue;
        }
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
    // 只拿这期的汇总读数和基线、上期比的观察，只留置信度最高的一条
    let pure = |o: &Observation| {
        o.evidence
            .iter()
            .all(|e| e.source == "metric" && e.date == cx.pm.key)
    };
    let mut best: Vec<(f64, String)> = keep
        .iter()
        .filter(|o| pure(o))
        .map(|o| (o.confidence, o.id.clone()))
        .collect();
    best.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    // 只有健康数据时，说的就是作息和活动量的整体变化，多留两条
    best.truncate(if health_only(cx.pm) { 3 } else { 1 });
    let (keep, extra): (Vec<Observation>, Vec<Observation>) = keep
        .into_iter()
        .partition(|o| !pure(o) || best.iter().any(|b| b.1 == o.id));
    for o in extra {
        dropped.push(Dropped {
            id: o.id,
            text: o.text,
            reason: "只和基线、上期比的观察留够了".into(),
            detail: String::new(),
        });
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

/// 只有健康数据时放在材料最前面：写什么、不写什么，和往前几期的读数。past 从早到晚，不含这期
pub fn health_note(pm: &PeriodMetrics, past: &[PeriodMetrics]) -> String {
    if !health_only(pm) {
        return String::new();
    }
    const IDS: [&str; 6] = [
        "rhythm.sleep_onset",
        "rhythm.wake",
        "rhythm.sleep_onset_sd",
        "body.sleep_sec",
        "body.steps",
        "body.resting_hr",
    ];
    let mut s = String::from(
        "# 这期只有苹果健康的数据（这一节优先于说明里的条数要求）\n\n写 2–4 条观察就够，不写 topic。只写三样：作息（几点睡、几点起、睡多久）、活动量（一天大概走多少）、长期的变化（和上期、平时、往前几期比是在变早、变晚、变多、变少，还是一直没变）。不写星期几，除非「星期几的规律」一节列了。睡眠偏短可能是没戴表，别当成睡得少来说。一句话画像的第一句写这个人的作息或活动量的整体样子，第二句写最大的长期变化；没什么变化就写「和前几个月一样」这类实话。\n",
    );
    let ok = |p: &PeriodMetrics, id: &str| p.readings.get(id).filter(|r| r.status == "ok").and_then(|r| r.value);
    if !past.is_empty() {
        s += "\n往前几期的读数（看走向用；证据只能引这期、@prev、@base）：\n期";
        for id in IDS {
            s += &format!("｜{}", registry::get(id).map(|m| m.name).unwrap_or(id));
        }
        s += "\n";
        for p in past.iter().chain([pm]) {
            s += &p.key;
            for id in IDS {
                s += "｜";
                s += &ok(p, id).map(|v| show(id, v)).unwrap_or_else(|| "—".into());
            }
            s += "\n";
        }
    }
    s + "\n"
}

pub fn material_head(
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
    let empty: Vec<&str> = DIMS
        .iter()
        .copied()
        .filter(|d| *d != "interest" && !dim_has_data(d, pm, &BTreeMap::new()))
        .collect();
    if !empty.is_empty() {
        s += &format!("\n\n没有数据的维度（不要写）：{}", empty.join("、"));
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
        s += &format!(
            "{}（{}）",
            d.format("%Y-%m-%d"),
            WD[d.weekday().num_days_from_monday() as usize]
        );
        for c in DAY_COLS {
            s += "｜";
            s += &m.get(c).map(|v| show(c, v)).unwrap_or_else(|| "—".into());
        }
        s += "\n";
    }
    let pats = weekday_patterns(days);
    s += "\n## 星期几的规律（程序算好的候选）\n\n";
    if pats.is_empty() {
        s += "这期没有差得明显的星期几规律，不要写星期几的观察。\n";
    } else {
        s += "程序把周末和工作日、每个星期几和其余日子比过，下面是差得明显、而且大多数天都同向的。值得说的挑出来写成观察，证据引那几天的每天读数；不值得说的不写；这里没有的星期几规律不要自己写。\n\n";
        for p in pats {
            s += &format!("- {p}\n");
        }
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

/// 星期几的规律算到哪些列、差多少才算明显（原始单位）
const WEEKDAY_COLS: [(&str, f64); 9] = [
    ("time.computer_sec", 3600.0),
    ("focus.deep_blocks", 1.0),
    ("focus.longest_block_min", 20.0),
    ("rhythm.last_use", 45.0),
    ("phone.total_sec", 1800.0),
    ("phone.pickups", 15.0),
    ("phone.night_pickups", 3.0),
    ("body.sleep_sec", 5400.0),
    ("body.steps", 4000.0),
];
const WD: [&str; 7] = ["周一", "周二", "周三", "周四", "周五", "周六", "周日"];

fn mean(xs: &[f64]) -> f64 {
    xs.iter().sum::<f64>() / xs.len() as f64
}

fn median(xs: &[f64]) -> f64 {
    let mut v = xs.to_vec();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let n = v.len();
    if n % 2 == 1 {
        v[n / 2]
    } else {
        (v[n / 2 - 1] + v[n / 2]) / 2.0
    }
}

/// 一组日子和其余日子比：差得明显、而且这组大多数天都在同一边，才算。返回（分数, 一行说明）
fn compare_group(
    id: &str,
    min_gap: f64,
    name: &str,
    other: &str,
    a: &[f64],
    b: &[f64],
) -> Option<(f64, String)> {
    if a.len() < 2 || b.len() < 2 {
        return None;
    }
    let (ma, mb) = (mean(a), mean(b));
    let gap = ma - mb;
    let clock = unit_of(id) == "clock";
    if gap.abs() < min_gap || (!clock && gap.abs() < 0.25 * ma.abs().max(mb.abs())) {
        return None;
    }
    let mid = median(b);
    let same = a
        .iter()
        .filter(|x| if gap > 0.0 { **x > mid } else { **x < mid })
        .count();
    // 睡眠、步数每天起伏大，星期几之间碰巧差一点很常见：至少 3 天、差四成、天天同向才算
    let body = id.starts_with("body.");
    if body && (a.len() < 3 || same < a.len() || gap.abs() < 0.4 * ma.abs().max(mb.abs())) {
        return None;
    }
    // 只有三天时要三天都同向，多了允许三分之一例外
    if (a.len() == 3 && same < 3) || (same as f64) < a.len() as f64 * 2.0 / 3.0 {
        return None;
    }
    const SIDE: [&str; 4] = ["晚于", "早于", "高于", "低于"];
    let side = SIDE[usize::from(!clock) * 2 + usize::from(gap <= 0.0)];
    let label = registry::get(id).map(|m| m.name).unwrap_or(id);
    let w = unit_word(id);
    let w = if w.is_empty() { String::new() } else { format!("（{w}）") };
    let line = format!(
        "{name}｜{id} {label}{w}：{name}平均 {}（{} 天），{other} {}（{} 天）；{name} {} 天里 {same} 天{side}{other}的一般水平",
        show(id, ma),
        a.len(),
        show(id, mb),
        b.len(),
        a.len()
    );
    Some((gap.abs() / min_gap, line))
}

/// 星期几的规律：程序先比工作日和周末、每个星期几和其余日子，差得明显的当候选给模型挑
pub fn weekday_patterns(days: &BTreeMap<NaiveDate, DayMetrics>) -> Vec<String> {
    let mut found: Vec<(f64, String)> = vec![];
    for (id, min_gap) in WEEKDAY_COLS {
        let vals: Vec<(usize, f64)> = days
            .iter()
            .filter_map(|(d, m)| {
                m.get(id)
                    .filter(|v| v.is_finite())
                    .map(|v| (d.weekday().num_days_from_monday() as usize, v))
            })
            .collect();
        let split = |f: &dyn Fn(usize) -> bool| -> (Vec<f64>, Vec<f64>) {
            let (a, b): (Vec<&(usize, f64)>, Vec<&(usize, f64)>) =
                vals.iter().partition(|x| f(x.0));
            (a.iter().map(|x| x.1).collect(), b.iter().map(|x| x.1).collect())
        };
        let (we, wd) = split(&|w| w >= 5);
        if let Some(x) = compare_group(id, min_gap, "周末", "工作日", &we, &wd) {
            found.push(x);
        }
        for (i, n) in WD.iter().enumerate() {
            let (a, b) = split(&|w| w == i);
            // 两个周六碰巧一样算不上规律
            if a.len() < 3 {
                continue;
            }
            if let Some(x) = compare_group(id, min_gap, n, "其余日子", &a, &b) {
                found.push(x);
            }
        }
    }
    found.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    found.into_iter().take(8).map(|x| x.1).collect()
}

// ---------- 自审：出完观察再问一次，例子撑不撑得住 ----------

/// 自审的材料：这期的读数和每天的表，加上一句话画像和留下的观察
pub fn review_material(head: &str, line: &str, obs: &[Observation]) -> String {
    let mut s = head
        .split("\n## 每天的原话")
        .next()
        .unwrap_or(head)
        .to_string();
    s += &format!("\n\n# 要审的画像\n\n一句话画像：{line}\n\n观察（证据下标从 0 数）：\n");
    for o in obs {
        let ev: Vec<Value> = o
            .evidence
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let mut v = serde_json::to_value(e).unwrap_or(Value::Null);
                v["i"] = json!(i);
                v
            })
            .collect();
        s += &format!(
            "- [{}] {}｜{}：{}\n  证据：{}\n",
            o.id,
            o.dim,
            o.kind,
            o.text,
            Value::Array(ev)
        );
    }
    s
}

/// 照自审的结论改：改写的换句子、去掉撑不住的证据；判掉的、证据剩不到两条的放进丢掉的。返回（新的一句话, 留下的, 丢掉的）
pub fn apply_review(
    j: &Map<String, Value>,
    line: &str,
    obs: Vec<Observation>,
    pm: &PeriodMetrics,
) -> (String, Vec<Observation>, Vec<Dropped>) {
    let mut by: BTreeMap<String, &Value> = BTreeMap::new();
    for r in j.get("reviews").and_then(Value::as_array).into_iter().flatten() {
        if let Some(id) = r["id"].as_str() {
            by.insert(id.to_string(), r);
        }
    }
    let new_line = j
        .get("line")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|x| !x.is_empty() && !has_label(x))
        .unwrap_or(line)
        .to_string();
    let mut keep = vec![];
    let mut dropped = vec![];
    for mut o in obs {
        let Some(r) = by.get(&o.id) else {
            keep.push(o);
            continue;
        };
        let why = r["why"].as_str().unwrap_or("").to_string();
        match r["verdict"].as_str().unwrap_or("keep") {
            "drop" => {
                dropped.push(Dropped {
                    id: o.id,
                    text: o.text,
                    reason: "自审：例子撑不住这句话".into(),
                    detail: why,
                });
                continue;
            }
            "rewrite" => {
                if let Some(t) = r["text"].as_str().map(str::trim).filter(|t| !t.is_empty()) {
                    o.text = t.to_string();
                }
                let out: BTreeSet<usize> = r["drop_evidence"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|x| x.as_u64().map(|n| n as usize))
                    .collect();
                o.evidence = o
                    .evidence
                    .into_iter()
                    .enumerate()
                    .filter(|(i, _)| !out.contains(i))
                    .map(|x| x.1)
                    .collect();
                if o.evidence.len() < 2 {
                    dropped.push(Dropped {
                        id: o.id,
                        text: o.text,
                        reason: "自审后证据不到两条".into(),
                        detail: why,
                    });
                    continue;
                }
                o.confidence = (o.confidence.min(confidence_cap(o.evidence.len(), pm)) * 100.0)
                    .round()
                    / 100.0;
            }
            _ => {}
        }
        keep.push(o);
    }
    (new_line, keep, dropped)
}

/// 一句话画像的写法：出观察和自审两处共用
macro_rules! line_guide {
    () => {
        "

一句话画像的写法：两句，各 20 字以内。第一句是身份「一个……的人」：从观察里挑最能认出这个人的一个行为，写成具体的场景（什么时候、在哪、做什么），让人想截图发给朋友；第二句写这期最大的一个变化。不是读数汇总，最多带一个数，时长写成小时；不用统计腔（部分、较、更容易、出现、均值、基线、程序）；不带类型标签，不用贬义词。只有睡眠、步数时，写作息、活动量和长期的变化；不拿星期几做文章，除非差异大到一眼能看出来；也不写「记步数的人」这种只说明有数据的话。下面是虚构的人，只学写法，不要照抄：
- 好：「一个白天开会、夜里才开始写自己代码的人。这周夜里写得更久，周末也没停。」
  坏：「你本周电脑 7.2 小时，整段专注 2.3 段，入睡 00:40，比上周晚。」（读数汇总，看不到人）
- 好：「一个用走路换心情的人：走满一万步的那天，晚上就不怎么拿手机。这个月走路的天数翻了一倍。」
  坏：「一个会在部分工作日出现深度工作块、周末专注较少的人。」（统计腔，没有画面）
- 好：「一个把周六上午留给咖啡馆和小说的人。这个月四个周六去了三个。」
  坏：「夜猫子型人格，这个月熬夜严重，需要调整作息。」（类型标签、贬义、说教）"
    };
}

/// 自审的说明
pub const REVIEW_PROMPT: &str = concat!("你在审一份个人画像。材料是这期的读数和每天的表，后面是一句话画像和观察，每条观察带着证据。逐条问三件事：
1. 举的例子（证据）是否真能支撑这句话？证据只是沾边、或者数对不上，就是撑不住。
2. 材料里有没有反例：同样的条件下结果相反的日子？反例和正例差不多多，这句话就不成立。
3. 句子干不干净：有没有日期范围（像「14 到 16 日」）、只在一两天发生却说成规律、把相关说成因果、数字和证据对不上、统计腔（中位数、基线、均值、程序）、时长写成几百分钟（要写成小时）、一句堆三个以上的数。

每条给一个结论：
- keep：证据撑得住，没有明显反例，句子干净。
- rewrite：意思成立，但说过头或句子不干净。改写 text：只能收窄，不能加材料里没有的事；不写日期范围，用「有 3 个晚上」「周末」这种说法。撑不住的证据用 drop_evidence 给出下标去掉。
- drop：撑不住，或反例一样多。

最后重写一句话画像 line：只用你留下（keep 或 rewrite）的观察，照下面的写法写。

只输出 JSON：{\"line\": \"…\", \"reviews\": [{\"id\": \"…\", \"verdict\": \"keep\", \"text\": \"改写后的句子（rewrite 才写）\", \"drop_evidence\": [], \"why\": \"一句话理由\"}]}", line_guide!());

/// 给模型的说明
pub const PROMPT: &str = concat!("你是用户的画像分析师。下面是用户一段时间（一周、一个月或一年）的记录：指标和个人基线、上期的对比，每天的几个读数（带星期几），每天总结里的原话，以前的画像和用户的纠正，大五的行为倾向和自评。请找出这段时间里关于这个人最值得说的 5–8 条观察，再写一句话画像。

什么是好的观察：用户自己未必意识到的规律。优先找这几种：两样记录一起变（比如电脑时间长的日子，手机反而停得早）；星期几的模式（只从材料里程序算好的候选挑）；某件事之后会怎样（比如熬到 3 点以后的第二天第一次用电脑晚两小时）；说的和做的对不上。只把一个指标和基线比一下的，最多写 1 条，挑变化最大的。宁可少而准，不要凑数。

语气：像一个了解他、欣赏他的人在描述他，只描述行为，不做道德评判。不用带褒贬的词（折腾、沉迷、浪费、拖延、自律、偷懒、挤占、被……占据之类），用中性的动词和数字说事。不说教，不给建议。

要求：
- 每条观察只说一件事，一句话，具体，带数或事实；对用户用「你」。读起来像一个懂你的朋友随口说的，不像报表：一句里最多两个数；超过 60 分钟的时长写成小时（「7.7 小时」「快 8 小时」），不写「461 分钟」；不罗列「四个周二都……四个周六都……」，说成「周二」「每个周末」；不用「设备」「时段」「读数」这类词，说「电脑」「手机」「那段时间」。不提「程序」「候选」「基线」「均值」「中位数」这些材料里的词，说「平时」「平均」。
- 证据要能直接支撑这句话，不放沾边的。
- 不用任何人格类型标签（MBTI、四个字母的类型、九型人格、星座之类），也不要用 16 型的名字。
- 类型 kind：trait（这期稳定的特点）、change（和基线或上期比的变化）、contradiction（矛盾：说的和做的、想的和做的、自评和记录不一致）、topic（新出现、消失或反复提起的兴趣和想法）。至少一条 topic：从原话里归纳这期在想什么、对什么感兴趣。
- 维度 dim 从这些里选：time 时间、rhythm 节律、focus 专注、phone 手机、body 身体、rules 言行一致（只说用户自己写的规矩守没守住）、place 地点、social 社交、interest 兴趣与想法。材料里标了「没有数据」的维度一条都不要写，写了会被删掉。
- 每条至少 2 条证据，证据只能用材料里有的：
  - 指标：{\"date\": 日期或这期的键, \"source\": \"metric\", \"metric\": 指标 id, \"value\": 照材料抄的读数}。这期的汇总读数，date 写这期的键；基线中位在 metric 后面加 \"@base\"，上期加 \"@prev\"；表的读数写成 \"time.projects[项目名]\"。每天的读数，date 写那天的日期（YYYY-MM-DD）。
  - 原话：{\"date\": 日期, \"source\": \"line\"（一句话）｜\"done\"（做成了什么）｜\"deviation\"（偏离）｜\"hour\"（小时标题）｜\"rule\"（规矩）, \"quote\": 从那天的原话里逐字抄的一段，不改字、不翻译，至少 4 个字}。
- 证据对不上（日期没有、数不对、原话找不到）的观察会被整条删掉，宁少勿错。
- 置信度 confidence：0–1，证据越多、越一致越高（程序还会按证据条数和这期的记录天数封顶）。
- id：英文小写和连字符，形如 rhythm-late-phone。以前画像里说过、这期还成立的同一件事，沿用原来的 id；用户标过「不对」的，除非这期有新证据，别再提。
- 一句话画像 line：照下面「一句话画像的写法」写。

只输出 JSON：{\"line\": \"…\", \"observations\": [{\"id\": \"…\", \"dim\": \"…\", \"kind\": \"…\", \"text\": \"…\", \"confidence\": 0.7, \"evidence\": [ … ]}]}", line_guide!());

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
            text: "你常常过了 0 点才最后用电脑手机。".into(),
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
    fn dims_without_data_are_dropped() {
        let (pm, days, texts) = fixture();
        let cx = Check {
            pm: &pm,
            days: &days,
            texts: &texts,
        };
        let e = vec![
            ev("2026-03-02", "rule", None, None, Some("21:00 以后不用电脑")),
            ev("2026-03-02", "line", None, None, Some("夜里还在刷视频")),
        ];
        // 规矩、身体这期没有读数：证据再真也不出
        for dim in ["rules", "body", "place"] {
            let mut o = obs("x", e.clone());
            o.dim = dim.into();
            let w = check(&o, &cx).unwrap_err();
            assert_eq!((w.reason, w.detail.as_str()), ("这个维度这期没有数据", dim));
        }
        // 兴趣与想法看原话；节律有读数
        for dim in ["interest", "rhythm"] {
            let mut o = obs("x", e.clone());
            o.dim = dim.into();
            assert_eq!(check(&o, &cx), Ok(()));
        }
        // 材料里写明哪些维度没有数据
        let (text, _) = material(&pm, &days, &texts, &[], &[], &BigFive::default());
        assert!(text.contains("没有数据的维度（不要写）：focus、phone、body、rules、place、social"));
        assert!(text.contains("2026-03-02（周一）"));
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
            "rhythm.last_use｜最后用电脑手机｜时刻｜次日 01:00｜次日 00:00，偏高｜23:30"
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

    /// 虚构的 4 周：周末深夜才停、深度块只在周六；工作日照常
    #[test]
    fn weekday_patterns_find_weekend_and_saturday() {
        let mut days = BTreeMap::new();
        let start = NaiveDate::from_ymd_opt(2026, 3, 2).unwrap(); // 周一
        for k in 0..28 {
            let d = start + chrono::Duration::days(k);
            let wd = d.weekday().num_days_from_monday();
            let mut m = day(&d.to_string(), if wd >= 5 { 1530.0 } else { 1395.0 + (k % 3) as f64 * 10.0 }, 20000.0);
            m.values.insert("focus.deep_blocks".into(), Some(if wd == 5 { 3.0 } else { 0.0 }));
            days.insert(d, m);
        }
        let p = weekday_patterns(&days);
        assert!(p.iter().any(|x| x.starts_with("周末｜rhythm.last_use") && x.contains("8 天里 8 天晚于工作日的一般水平")), "{p:?}");
        assert!(p.iter().any(|x| x.starts_with("周六｜focus.deep_blocks")), "{p:?}");
        // 电脑时长每天一样：不算规律
        assert!(!p.iter().any(|x| x.contains("time.computer_sec")), "{p:?}");
        // 只有两个周六：不算规律
        let two: BTreeMap<_, _> = days.clone().into_iter().take(14).collect();
        assert!(!weekday_patterns(&two).iter().any(|x| x.starts_with("周六")));
        // 只有一周：每个星期几只有一天，不比
        let week: BTreeMap<_, _> = days.into_iter().take(7).collect();
        assert!(!weekday_patterns(&week).iter().any(|x| x.starts_with("周六")));
    }

    /// 步数、睡眠：星期几差一点不算，天天差一大截才算
    #[test]
    fn weekday_patterns_need_a_big_gap_for_body() {
        let start = NaiveDate::from_ymd_opt(2026, 3, 2).unwrap(); // 周一
        let month = |wed: f64| -> BTreeMap<NaiveDate, DayMetrics> {
            (0..28)
                .map(|k| {
                    let d = start + chrono::Duration::days(k);
                    let mut m = day(&d.to_string(), 1395.0, 20000.0);
                    let steps = if d.weekday().num_days_from_monday() == 2 { wed } else { 5000.0 + (k % 3) as f64 * 200.0 };
                    m.values.insert("body.steps".into(), Some(steps));
                    (d, m)
                })
                .collect()
        };
        let has = |p: Vec<String>| p.iter().any(|x| x.starts_with("周三｜body.steps"));
        assert!(!has(weekday_patterns(&month(7600.0))));
        assert!(has(weekday_patterns(&month(14000.0))));
    }

    #[test]
    fn unbacked_weekday_words_are_caught() {
        let pats = vec!["周六｜body.steps …".to_string()];
        assert!(unbacked_weekday("你周三走得比其他日子多", &pats));
        assert!(unbacked_weekday("周末睡得久", &pats));
        assert!(!unbacked_weekday("周六常走两万步", &pats));
        assert!(!unbacked_weekday("这月入睡比上月早一小时，四周都这样", &pats));
    }

    /// 虚构：只有睡眠和步数，材料里带往前几期；有电脑数据就不加这一节
    #[test]
    fn health_note_only_without_computer_and_phone() {
        let r = |v: f64| crate::period::Reading { status: "ok".into(), value: Some(v), ..Default::default() };
        let mut a = pm();
        a.readings = [("body.steps".to_string(), r(5200.0))].into();
        let mut b = a.clone();
        b.key = "2026-02".into();
        let s = health_note(&a, &[b]);
        assert!(s.contains("只有苹果健康") && s.contains("2026-02｜"), "{s}");
        a.readings.insert("time.computer_sec".into(), r(3600.0));
        assert_eq!(health_note(&a, &[]), "");
    }

    #[test]
    fn review_rewrites_drops_and_trims_evidence() {
        let pm = pm();
        let ev = |d: &str| Evidence { date: d.into(), source: "metric".into(), metric: Some("rhythm.last_use".into()), value: Some(json!("01:00")), quote: None };
        let o = |id: &str, n: usize| Observation {
            id: id.into(), dim: "rhythm".into(), kind: "trait".into(), text: "原句".into(), confidence: 0.9,
            evidence: (0..n).map(|i| ev(&format!("2026-03-0{}", i + 1))).collect(), ..Default::default()
        };
        let j = json!({
            "line": "一个夜里才开始写东西的人。这个月更晚了。",
            "reviews": [
                {"id": "a", "verdict": "rewrite", "text": "有 3 个晚上过了 1 点才停", "drop_evidence": [0], "why": "第一条是白天"},
                {"id": "b", "verdict": "drop", "why": "反例一样多"},
                {"id": "c", "verdict": "rewrite", "drop_evidence": [0, 1], "why": "都撑不住"}
            ]
        });
        let (line, keep, gone) = apply_review(j.as_object().unwrap(), "旧的", vec![o("a", 3), o("b", 2), o("c", 2), o("d", 2)], &pm);
        assert_eq!(line, "一个夜里才开始写东西的人。这个月更晚了。");
        assert_eq!(keep.iter().map(|x| x.id.as_str()).collect::<Vec<_>>(), ["a", "d"]);
        assert_eq!(keep[0].text, "有 3 个晚上过了 1 点才停");
        assert_eq!(keep[0].evidence.len(), 2);
        assert_eq!(keep[0].evidence[0].date, "2026-03-02");
        assert!(keep[0].confidence <= 0.6);
        assert_eq!(gone.iter().map(|x| x.reason.as_str()).collect::<Vec<_>>(), ["自审：例子撑不住这句话", "自审后证据不到两条"]);
        // 自审回来的一句话带类型标签：用原来的
        let j = json!({"line": "INTJ 型的人", "reviews": []});
        assert_eq!(apply_review(j.as_object().unwrap(), "旧的", vec![], &pm).0, "旧的");
    }

}
