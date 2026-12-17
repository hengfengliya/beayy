//! 周、月、年汇总，个人基线，比上期的变化。
//!
//! - 读数：登记表每一行按它的汇总方法（registry::Agg）从这段日子每天的数算出来；缺的天跳过，少于最少天数不出读数。
//! - 基线：和自己过去 90 天比。周月年的读数和「这期开始前 90 天、按 7 天一块算出来的同一个数」的分布比（至少 4 块）；
//!   每天的数和前 90 天每天的分布比（至少 14 天）。历史不够时改用截至这期末的 90 天，标 incl（含这期自己）。
//!   给出 p25、p50、p75、这期落在第几百分位、是不是超出平时的范围（p25 到 p75 之外）。

use crate::day::DayMetrics;
use crate::registry::{Agg, Metric, METRICS};
use chrono::{Datelike, Duration, NaiveDate};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const BASE_DAYS: i64 = 90;
const BLOCK: i64 = 7;
const MIN_BLOCKS: usize = 4;
const MIN_BASE_DAYS: usize = 14;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PeriodKind {
    Week,
    Month,
    Year,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Period {
    pub kind: PeriodKind,
    /// 2026-W50、2026-12、2026
    pub key: String,
    pub start: NaiveDate,
    /// 含这天
    pub end: NaiveDate,
}

impl Period {
    pub fn of(kind: PeriodKind, d: NaiveDate) -> Period {
        match kind {
            PeriodKind::Week => {
                let start = d - Duration::days(d.weekday().num_days_from_monday() as i64);
                let w = start.iso_week();
                Period {
                    kind,
                    key: format!("{}-W{:02}", w.year(), w.week()),
                    start,
                    end: start + Duration::days(6),
                }
            }
            PeriodKind::Month => {
                let start = NaiveDate::from_ymd_opt(d.year(), d.month(), 1).unwrap();
                let next = if d.month() == 12 {
                    NaiveDate::from_ymd_opt(d.year() + 1, 1, 1)
                } else {
                    NaiveDate::from_ymd_opt(d.year(), d.month() + 1, 1)
                }
                .unwrap();
                Period {
                    kind,
                    key: start.format("%Y-%m").to_string(),
                    start,
                    end: next - Duration::days(1),
                }
            }
            PeriodKind::Year => Period {
                kind,
                key: d.year().to_string(),
                start: NaiveDate::from_ymd_opt(d.year(), 1, 1).unwrap(),
                end: NaiveDate::from_ymd_opt(d.year(), 12, 31).unwrap(),
            },
        }
    }

    pub fn prev(&self) -> Period {
        Period::of(self.kind, self.start - Duration::days(1))
    }

    /// 算不算历史：比刚过完的那一期还早（和服务端 syncapi.past_period 同一个口径）
    pub fn is_past(&self, today: NaiveDate) -> bool {
        self.start < Period::of(self.kind, today).prev().start
    }

    /// 认 2026-W50、2026-12、2026
    pub fn parse(s: &str) -> Option<Period> {
        if let Some((y, w)) = s.split_once("-W") {
            let d =
                NaiveDate::from_isoywd_opt(y.parse().ok()?, w.parse().ok()?, chrono::Weekday::Mon)?;
            return Some(Period::of(PeriodKind::Week, d));
        }
        if s.len() == 7 {
            return NaiveDate::parse_from_str(&format!("{s}-01"), "%Y-%m-%d")
                .ok()
                .map(|d| Period::of(PeriodKind::Month, d));
        }
        if s.len() == 4 {
            return Some(Period::of(
                PeriodKind::Year,
                NaiveDate::from_ymd_opt(s.parse().ok()?, 1, 1)?,
            ));
        }
        None
    }
}

/// 和自己过去 90 天比
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Baseline {
    /// 分布里有几个数（周月年是几块 7 天，每天是几天）
    pub n: usize,
    pub p25: f64,
    pub p50: f64,
    pub p75: f64,
    /// 这期落在第几百分位（0–100）
    pub pct: f64,
    /// 超出平时的范围：high（高于 p75）、low（低于 p25），在范围里为 null
    pub outside: Option<String>,
    /// 历史不够，分布里含这期自己
    #[serde(default)]
    pub incl: bool,
}

/// 一个读数
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Reading {
    /// ok：有读数；few：有数据但少于最少天数，不出读数；missing：缺
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub map: Option<BTreeMap<String, f64>>,
    /// 有数据的天数 ÷ 这期已经过去的天数
    pub days: u32,
    pub total: u32,
    pub coverage: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base: Option<Baseline>,
    /// 上期的读数和变化（这期 − 上期）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub prev: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub delta: Option<f64>,
    /// 表的读数（占比）比上期的变化
    #[serde(skip_serializing_if = "Option::is_none")]
    pub map_delta: Option<BTreeMap<String, f64>>,
}

/// 周、月、年文件（profile/metrics/2026-W50.json、2026-12.json、2026.json）
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PeriodMetrics {
    pub v: u32,
    pub kind: PeriodKind,
    pub key: String,
    pub from: String,
    /// 算到哪天（这期没过完时是最后有数的那天）
    pub to: String,
    /// 有任何数据的天数
    pub days_with_data: u32,
    pub readings: BTreeMap<String, Reading>,
    pub type16: crate::type16::Type16,
}

fn round(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn mean(xs: &[f64]) -> Option<f64> {
    (!xs.is_empty()).then(|| xs.iter().sum::<f64>() / xs.len() as f64)
}

fn std(xs: &[f64]) -> Option<f64> {
    if xs.len() < 2 {
        return None;
    }
    let m = mean(xs)?;
    Some((xs.iter().map(|x| (x - m).powi(2)).sum::<f64>() / (xs.len() - 1) as f64).sqrt())
}

/// 线性插值分位数，xs 已排好
fn quantile(xs: &[f64], q: f64) -> f64 {
    let pos = q * (xs.len() - 1) as f64;
    let (lo, hi) = (pos.floor() as usize, pos.ceil() as usize);
    xs[lo] + (xs[hi] - xs[lo]) * (pos - lo as f64)
}

pub(crate) fn baseline_of(mut xs: Vec<f64>, v: f64, incl: bool) -> Baseline {
    xs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let (p25, p50, p75) = (quantile(&xs, 0.25), quantile(&xs, 0.5), quantile(&xs, 0.75));
    let below = xs.iter().filter(|x| **x < v).count() as f64;
    let same = xs.iter().filter(|x| **x == v).count() as f64;
    let outside = if v > p75 {
        Some("high".to_string())
    } else if v < p25 {
        Some("low".to_string())
    } else {
        None
    };
    Baseline {
        n: xs.len(),
        p25: round(p25),
        p50: round(p50),
        p75: round(p75),
        pct: round((below + same / 2.0) / xs.len() as f64 * 100.0),
        outside,
        incl,
    }
}

/// 一段日子（按日历排，没有文件的天是 None）上的一个读数：（数，表，有数据的天数）
pub fn stat(
    m: &Metric,
    days: &[Option<&DayMetrics>],
    seen_before: &BTreeSet<String>,
) -> (Option<f64>, Option<BTreeMap<String, f64>>, u32) {
    let vals = |id: &str| -> Vec<f64> { days.iter().flatten().filter_map(|d| d.get(id)).collect() };
    let maps = |id: &str| -> Vec<&BTreeMap<String, f64>> {
        days.iter()
            .flatten()
            .filter_map(|d| d.maps.get(id))
            .collect()
    };
    let summed = |id: &str| -> BTreeMap<String, f64> {
        let mut out = BTreeMap::new();
        for m in maps(id) {
            for (k, v) in m {
                *out.entry(k.clone()).or_insert(0.0) += v;
            }
        }
        out
    };
    let share = |m: BTreeMap<String, f64>, top: Option<usize>| -> Option<BTreeMap<String, f64>> {
        let total: f64 = m.values().sum();
        if total <= 0.0 {
            return None;
        }
        let mut x: Vec<(String, f64)> = m.into_iter().collect();
        x.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
        if let Some(n) = top {
            x.truncate(n);
        }
        Some(x.into_iter().map(|(k, v)| (k, round(v / total))).collect())
    };
    match m.agg {
        Agg::Mean(id) => {
            let x = vals(id);
            (mean(&x), None, x.len() as u32)
        }
        Agg::Std(id) => {
            let x = vals(id);
            (std(&x), None, x.len() as u32)
        }
        Agg::Max(id) => {
            let x = vals(id);
            (x.iter().cloned().reduce(f64::max), None, x.len() as u32)
        }
        Agg::Ratio(a, b) => {
            let pairs: Vec<(f64, f64)> = days
                .iter()
                .flatten()
                .filter_map(|d| Some((d.get(a)?, d.get(b)?)))
                .collect();
            let (n, s) = pairs
                .iter()
                .fold((0.0, 0.0), |acc, (x, y)| (acc.0 + x, acc.1 + y));
            ((s > 0.0).then(|| n / s), None, pairs.len() as u32)
        }
        Agg::Share(id) => (None, share(summed(id), None), maps(id).len() as u32),
        Agg::TopShare(id, n) => (None, share(summed(id), Some(n)), maps(id).len() as u32),
        Agg::KeyMean(id) => {
            let ms = maps(id);
            let mut acc: BTreeMap<String, (f64, f64)> = BTreeMap::new();
            for m in &ms {
                for (k, v) in m.iter() {
                    let e = acc.entry(k.clone()).or_insert((0.0, 0.0));
                    e.0 += v;
                    e.1 += 1.0;
                }
            }
            let out: BTreeMap<String, f64> = acc
                .into_iter()
                .map(|(k, (s, n))| (k, round(s / n)))
                .collect();
            (None, (!out.is_empty()).then_some(out), ms.len() as u32)
        }
        Agg::ArgMax(id) => {
            let s = summed(id);
            let best = s
                .iter()
                .filter(|(_, v)| **v > 0.0)
                .max_by(|a, b| a.1.partial_cmp(b.1).unwrap())
                .and_then(|(k, _)| k.parse::<f64>().ok());
            (best, None, maps(id).len() as u32)
        }
        Agg::NewKeys(id) => {
            let ms = maps(id);
            let mut new: BTreeMap<String, f64> = BTreeMap::new();
            for m in &ms {
                for (k, v) in m.iter() {
                    if !seen_before.contains(k) {
                        *new.entry(k.clone()).or_insert(0.0) += v;
                    }
                }
            }
            let n = new.len() as f64;
            (
                (!ms.is_empty()).then_some(n),
                (!new.is_empty()).then_some(new),
                ms.len() as u32,
            )
        }
        Agg::Streak(kept) => {
            let (mut best, mut cur, mut n) = (0u32, 0u32, 0u32);
            for d in days {
                let state = d
                    .and_then(|d| Some((d.get("rules.kept")?, d.get("rules.judged")?)))
                    .filter(|(_, j)| *j > 0.0);
                match state {
                    Some((k, j)) => {
                        n += 1;
                        if (k == j) == kept {
                            cur += 1;
                            best = best.max(cur);
                        } else {
                            cur = 0;
                        }
                    }
                    None => cur = 0,
                }
            }
            ((n > 0).then_some(best as f64), None, n)
        }
        Agg::Missing => (None, None, 0),
    }
}

/// 有标量读数、能和自己历史比的汇总方法
fn comparable(m: &Metric) -> bool {
    matches!(
        m.agg,
        Agg::Mean(_) | Agg::Std(_) | Agg::Max(_) | Agg::Ratio(..)
    )
}

fn slice<'a>(
    all: &'a BTreeMap<NaiveDate, DayMetrics>,
    from: NaiveDate,
    to: NaiveDate,
) -> Vec<Option<&'a DayMetrics>> {
    let mut out = vec![];
    let mut d = from;
    while d <= to {
        out.push(all.get(&d));
        d += Duration::days(1);
    }
    out
}

/// [from, to] 从 to 往回按 7 天一块算同一个读数，块里有数据的天数够 min(最少天数, 4) 才算
fn blocks_of(
    m: &Metric,
    all: &BTreeMap<NaiveDate, DayMetrics>,
    from: NaiveDate,
    to: NaiveDate,
) -> Vec<f64> {
    let need = m.min_days.clamp(1, 4);
    let mut out = vec![];
    let mut hi = to;
    while hi >= from {
        let lo = (hi - Duration::days(BLOCK - 1)).max(from);
        let (v, _, n) = stat(m, &slice(all, lo, hi), &BTreeSet::new());
        if let Some(v) = v.filter(|_| n >= need) {
            out.push(v);
        }
        hi = lo - Duration::days(1);
    }
    out
}

fn period_baseline(
    m: &Metric,
    all: &BTreeMap<NaiveDate, DayMetrics>,
    p: &Period,
    to: NaiveDate,
    v: f64,
) -> Option<Baseline> {
    let before = blocks_of(
        m,
        all,
        p.start - Duration::days(BASE_DAYS),
        p.start - Duration::days(1),
    );
    if before.len() >= MIN_BLOCKS {
        return Some(baseline_of(before, v, false));
    }
    let incl = blocks_of(m, all, to - Duration::days(BASE_DAYS - 1), to);
    (incl.len() >= MIN_BLOCKS).then(|| baseline_of(incl, v, true))
}

/// 每天文件的基线：平均型的指标，和前 90 天每天的值比
pub fn day_baseline(d: &mut DayMetrics, all: &BTreeMap<NaiveDate, DayMetrics>) {
    let Ok(date) = NaiveDate::parse_from_str(&d.date, "%Y-%m-%d") else {
        return;
    };
    d.baseline.clear();
    for m in METRICS {
        let Agg::Mean(id) = m.agg else { continue };
        let Some(v) = d.get(id) else { continue };
        let window = |from: NaiveDate, to: NaiveDate| -> Vec<f64> {
            slice(all, from, to)
                .into_iter()
                .flatten()
                .filter_map(|x| x.get(id))
                .collect()
        };
        let before = window(date - Duration::days(BASE_DAYS), date - Duration::days(1));
        let b = if before.len() >= MIN_BASE_DAYS {
            Some(baseline_of(before, v, false))
        } else {
            let mut incl = window(
                date - Duration::days(BASE_DAYS - 1),
                date - Duration::days(1),
            );
            incl.push(v);
            (incl.len() >= MIN_BASE_DAYS).then(|| baseline_of(incl, v, true))
        };
        if let Some(b) = b {
            d.baseline.insert(id.to_string(), b);
        }
    }
}

fn readings(
    p: &Period,
    all: &BTreeMap<NaiveDate, DayMetrics>,
    until: NaiveDate,
    with_base: bool,
) -> (BTreeMap<String, Reading>, u32, NaiveDate) {
    let to = p.end.min(until);
    let days = if to >= p.start {
        slice(all, p.start, to)
    } else {
        vec![]
    };
    let total = days.len() as u32;
    let mut out = BTreeMap::new();
    for m in METRICS {
        // 新出现的名字：和这期之前全部历史里同一张表比
        let seen: BTreeSet<String> = match m.agg {
            Agg::NewKeys(id) => all
                .range(..p.start)
                .filter_map(|(_, d)| d.maps.get(id))
                .flat_map(|m| m.keys().cloned())
                .collect(),
            _ => BTreeSet::new(),
        };
        let (v, map, n) = stat(m, &days, &seen);
        let status = if matches!(m.agg, Agg::Missing) || n == 0 {
            "missing"
        } else if n < m.min_days {
            "few"
        } else {
            "ok"
        };
        let ok = status == "ok";
        let value = v.filter(|_| ok).map(round);
        let base = match (with_base && comparable(m), value) {
            (true, Some(x)) => period_baseline(m, all, p, to, x),
            _ => None,
        };
        out.insert(
            m.id.to_string(),
            Reading {
                status: status.into(),
                value,
                map: map.filter(|_| ok),
                days: n,
                total,
                coverage: if total > 0 {
                    round(n as f64 / total as f64)
                } else {
                    0.0
                },
                base,
                ..Default::default()
            },
        );
    }
    let with_data = days.iter().flatten().filter(|d| d.any()).count() as u32;
    (out, with_data, to)
}

/// 算一期：读数、基线、比上期、16 型。until＝算到哪天（通常是今天）
pub fn aggregate(
    p: &Period,
    all: &BTreeMap<NaiveDate, DayMetrics>,
    until: NaiveDate,
    th: &crate::type16::Thresholds,
) -> PeriodMetrics {
    let (mut cur, with_data, to) = readings(p, all, until, true);
    let (prev, _, _) = readings(&p.prev(), all, until, false);
    for (id, r) in cur.iter_mut() {
        let Some(q) = prev.get(id) else { continue };
        r.prev = q.value;
        r.delta = match (r.value, q.value) {
            (Some(a), Some(b)) => Some(round(a - b)),
            _ => None,
        };
        if let (Some(a), Some(b)) = (&r.map, &q.map) {
            r.map_delta = Some(
                a.iter()
                    .map(|(k, v)| (k.clone(), round(v - b.get(k).copied().unwrap_or(0.0))))
                    .collect(),
            );
        }
    }
    let type16 = crate::type16::judge(&cur, th);
    PeriodMetrics {
        v: crate::VERSION,
        kind: p.kind,
        key: p.key.clone(),
        from: p.start.format("%Y-%m-%d").to_string(),
        to: to.format("%Y-%m-%d").to_string(),
        days_with_data: with_data,
        readings: cur,
        type16,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry;

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    #[test]
    fn past_means_older_than_the_last_finished_period() {
        let today = d("2026-12-17");
        for (key, past) in [("2026-12", false), ("2026-11", false), ("2026-09", true), ("2025", false), ("2024", true), ("2026-W51", false), ("2026-W50", false), ("2026-W49", true)] {
            assert_eq!(Period::parse(key).unwrap().is_past(today), past, "{key}");
        }
        assert!(!Period::parse("2026-W53").unwrap().is_past(d("2027-01-04")));
    }

    /// 手写的一天：只给几个数
    fn day(date: NaiveDate, vals: &[(&str, f64)]) -> DayMetrics {
        let mut m = DayMetrics {
            v: 1,
            date: date.format("%Y-%m-%d").to_string(),
            offset_min: 480,
            ..Default::default()
        };
        for id in registry::day_ids() {
            m.values.insert(id.into(), None);
        }
        for (k, v) in vals {
            m.values.insert(k.to_string(), Some(*v));
        }
        m.sources.insert("computer".into(), true);
        m
    }

    #[test]
    fn period_keys() {
        let p = Period::of(PeriodKind::Week, d("2026-12-16"));
        assert_eq!(
            (p.key.as_str(), p.start, p.end),
            ("2026-W51", d("2026-12-14"), d("2026-12-20"))
        );
        assert_eq!(Period::parse("2026-W51"), Some(p.clone()));
        assert_eq!(p.prev().key, "2026-W50");
        let mo = Period::parse("2026-02").unwrap();
        assert_eq!(mo.end, d("2026-02-28"));
        assert_eq!(mo.prev().key, "2026-01");
        assert_eq!(Period::parse("2027").unwrap().prev().key, "2026");
        // 跨年的周：2026-12-31 是 2026-W53
        assert_eq!(
            Period::of(PeriodKind::Week, d("2027-01-01")).key,
            "2026-W53"
        );
    }

    #[test]
    fn missing_days_are_skipped_and_coverage_reported() {
        let mut all = BTreeMap::new();
        // 3 月 1–10 日，只有 1、2、5 三天有电脑（另外几天缺），手机只有 1 天
        for (k, x) in [(1, 3600.0), (2, 7200.0), (5, 10800.0)] {
            let dt = d(&format!("2026-03-{k:02}"));
            all.insert(dt, day(dt, &[("time.computer_sec", x)]));
        }
        all.get_mut(&d("2026-03-01"))
            .unwrap()
            .values
            .insert("phone.total_sec".into(), Some(100.0));
        let p = Period::of(PeriodKind::Month, d("2026-03-01"));
        let pm = aggregate(&p, &all, d("2026-03-10"), &Default::default());
        let r = &pm.readings["time.computer_sec"];
        assert_eq!(
            (r.status.as_str(), r.value, r.days, r.total),
            ("ok", Some(7200.0), 3, 10)
        );
        assert_eq!(r.coverage, 0.3);
        let ph = &pm.readings["phone.total_sec"];
        assert_eq!((ph.status.as_str(), ph.value), ("few", None));
        assert_eq!(pm.readings["social.talk_sec"].status, "missing");
        assert_eq!(pm.readings["time.focus_gap"].status, "missing");
        assert_eq!(pm.to, "2026-03-10");
        assert_eq!(pm.days_with_data, 3);
    }

    #[test]
    fn ratio_std_streak_and_new_places() {
        let mut all = BTreeMap::new();
        let kept = [true, true, false, true, true, true, false, false];
        for (i, k) in kept.iter().enumerate() {
            let dt = d("2026-04-01") + Duration::days(i as i64);
            let mut m = day(
                dt,
                &[
                    ("rules.judged", 2.0),
                    ("rules.kept", if *k { 2.0 } else { 1.0 }),
                    ("rhythm.sleep_onset", [0.0, 60.0][i % 2]),
                ],
            );
            m.maps.insert(
                "place.keys".into(),
                BTreeMap::from([("家".to_string(), 1000.0), (format!("@{i}"), 10.0)]),
            );
            all.insert(dt, m);
        }
        // 3 月去过 @0
        let mut march = day(d("2026-03-20"), &[]);
        march.maps.insert(
            "place.keys".into(),
            BTreeMap::from([("@0".to_string(), 10.0)]),
        );
        all.insert(d("2026-03-20"), march);
        let pm = aggregate(
            &Period::parse("2026-04").unwrap(),
            &all,
            d("2026-04-30"),
            &Default::default(),
        );
        let r = |k: &str| pm.readings[k].value;
        assert_eq!(r("rules.kept_ratio"), Some(round(13.0 / 16.0)));
        assert_eq!(r("rules.streak_kept"), Some(3.0));
        assert_eq!(r("rules.streak_broken"), Some(2.0));
        // 0、60 交替 8 天：样本标准差
        assert_eq!(
            r("rhythm.sleep_onset_sd"),
            Some(round((8.0 * 900.0 / 7.0f64).sqrt()))
        );
        // 家、@1…@7 是新的，@0 三月去过
        assert_eq!(r("place.new"), Some(8.0));
        let top = pm.readings["place.top"].map.clone().unwrap();
        assert_eq!(top.len(), 3);
        assert!(top["家"] > 0.9);
    }

    #[test]
    fn baseline_percentile_and_outside() {
        let mut all = BTreeMap::new();
        // 1–3 月每天 2 小时电脑，4 月每天 6 小时
        let mut dt = d("2026-01-01");
        while dt <= d("2026-04-30") {
            let x = if dt.month() == 4 {
                6.0 * 3600.0
            } else {
                2.0 * 3600.0 + (dt.ordinal() % 5) as f64 * 600.0
            };
            all.insert(dt, day(dt, &[("time.computer_sec", x)]));
            dt += Duration::days(1);
        }
        let pm = aggregate(
            &Period::parse("2026-04").unwrap(),
            &all,
            d("2026-04-30"),
            &Default::default(),
        );
        let r = &pm.readings["time.computer_sec"];
        let b = r.base.as_ref().unwrap();
        assert!(!b.incl);
        assert_eq!(b.n, 13);
        assert_eq!(b.outside.as_deref(), Some("high"));
        assert_eq!(b.pct, 100.0);
        assert!(r.delta.unwrap() > 3.0 * 3600.0);
        // 每天的基线
        let mut one = all[&d("2026-03-15")].clone();
        day_baseline(&mut one, &all);
        let b = &one.baseline["time.computer_sec"];
        assert_eq!(b.n, 73);
        assert!(b.outside.is_none() || b.p25 <= b.p75);
        // 最早几天历史不够：不给基线
        let mut first = all[&d("2026-01-03")].clone();
        day_baseline(&mut first, &all);
        assert!(first.baseline.is_empty());
    }
}
