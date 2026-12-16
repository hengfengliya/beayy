//! 「我」页要的数：每个维度一张卡（核心读数、近 12 期、平时范围、这期每天的值），数据源各有几天。
//! 只搬已经算好的数，不另算口径；文字由界面按单位拼（界面要翻译）。

use crate::day::DayMetrics;
use crate::period::PeriodMetrics;
use crate::registry::{self, Agg};
use crate::type16::Type16;
use chrono::NaiveDate;
use serde_json::{json, Value};
use std::collections::BTreeMap;

/// 维度卡：维度和候选读数，第一个有读数的当核心；都没有就用第一个说缺什么
pub const CARDS: [(&str, &[&str]); 8] = [
    ("time", &["time.computer_sec"]),
    ("rhythm", &["rhythm.sleep_onset", "rhythm.last_use"]),
    ("focus", &["focus.deep_blocks"]),
    ("phone", &["phone.pickups", "phone.total_sec"]),
    ("body", &["body.sleep_sec", "body.steps"]),
    ("integrity", &["rules.kept_ratio"]),
    ("place", &["place.out_share", "place.count"]),
    ("social", &["social.talk_sec", "social.comm_app_sec"]),
];

/// 卡上要看的近几期
pub const SERIES: usize = 12;

/// 有记录的数据源
pub const SOURCES: [&str; 6] = ["computer", "summary", "phone", "health", "places", "speech"];

/// 一天的这个读数（平均、最大型取当天的值，比值型取当天的比；波动、表这类一天没有单值的不给）
pub fn day_value(id: &str, d: &DayMetrics) -> Option<f64> {
    match registry::get(id)?.agg {
        Agg::Mean(x) | Agg::Max(x) => d.get(x),
        Agg::Ratio(a, b) => {
            let (n, s) = (d.get(a)?, d.get(b)?);
            (s > 0.0).then(|| n / s)
        }
        _ => None,
    }
}

fn r3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// 维度卡。history 是这期之前的几期（旧的在前，没有文件的期为 None），days 是这期的每天
pub fn cards(
    pm: &PeriodMetrics,
    history: &[(String, Option<PeriodMetrics>)],
    days: &BTreeMap<NaiveDate, DayMetrics>,
) -> Vec<Value> {
    CARDS
        .iter()
        .map(|(dim, ids)| {
            let id = ids
                .iter()
                .find(|id| pm.readings.get(**id).map(|r| r.status == "ok" && r.value.is_some()).unwrap_or(false))
                .unwrap_or(&ids[0]);
            let m = registry::get(id).expect("登记表里有");
            let r = pm.readings.get(*id).cloned().unwrap_or_default();
            let mut series: Vec<Value> = history
                .iter()
                .map(|(k, p)| {
                    let v = p
                        .as_ref()
                        .and_then(|p| p.readings.get(*id))
                        .filter(|r| r.status == "ok")
                        .and_then(|r| r.value);
                    json!({"key": k, "value": v.map(r3)})
                })
                .collect();
            series.push(json!({"key": pm.key, "value": r.value.filter(|_| r.status == "ok").map(r3)}));
            let daily: Vec<Value> = days
                .iter()
                .map(|(d, x)| json!({"date": d.to_string(), "value": day_value(id, x).map(r3)}))
                .collect();
            json!({
                "dim": dim,
                "name": m.dim.name(),
                "metric": id,
                "metric_name": m.name,
                "unit": m.unit,
                "sources": m.sources,
                "min_days": m.min_days,
                "reading": r,
                // 表型的读数（项目占比）给卡上的一句
                "top": pm.readings.get("time.projects").filter(|_| *dim == "time").and_then(|x| x.map.clone()),
                "series": series,
                "daily": daily,
            })
        })
        .collect()
}

/// 每个数据源有几天
pub fn source_days<'a>(days: impl Iterator<Item = &'a DayMetrics>) -> BTreeMap<String, u32> {
    let mut out: BTreeMap<String, u32> = SOURCES.iter().map(|s| (s.to_string(), 0)).collect();
    for d in days {
        for s in SOURCES {
            if d.has_source(s) {
                *out.get_mut(s).unwrap() += 1;
            }
        }
    }
    out
}

/// 小人这期的微调：手机多、睡得少、运动多（都是和自己平时比，落在平时 25–75% 之外才算），投入最多的项目
pub fn figure_mods(pm: &PeriodMetrics) -> Value {
    let out = |id: &str, side: &str| {
        pm.readings
            .get(id)
            .filter(|r| r.status == "ok")
            .and_then(|r| r.base.as_ref())
            .map(|b| !b.incl && b.n >= 3 && b.outside.as_deref() == Some(side))
            .unwrap_or(false)
    };
    let top = pm
        .readings
        .get("time.projects")
        .and_then(|r| r.map.as_ref())
        .and_then(|m| {
            m.iter()
                .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
                .map(|x| x.0.clone())
        });
    json!({
        "phone": out("phone.total_sec", "high") || out("phone.pickups", "high"),
        "sleepy": out("body.sleep_sec", "low"),
        "sporty": out("body.steps", "high") || out("body.exercise_min", "high"),
        "project": top,
    })
}

/// 16 型的每项判据补上单位（界面按单位显示值和门槛）
pub fn type16_view(t: &Type16) -> Value {
    let mut v = serde_json::to_value(t).unwrap_or_default();
    for a in v["axes"].as_array_mut().into_iter().flatten() {
        for x in a["tests"].as_array_mut().into_iter().flatten() {
            let unit = x["metric"].as_str().and_then(registry::get).map(|m| m.unit).unwrap_or("");
            let name = x["metric"].as_str().and_then(registry::get).map(|m| m.name).unwrap_or("");
            x["unit"] = json!(unit);
            x["name"] = json!(name);
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::day::tests::sample;
    use crate::period::{aggregate, Period, PeriodKind};
    use crate::{compute_day, Thresholds};

    #[test]
    fn cards_pick_core_and_fill_series() {
        let mut all = BTreeMap::new();
        for d in 1..=14 {
            let date = format!("2030-03-{d:02}");
            let m = compute_day(&sample(&date));
            all.insert(NaiveDate::parse_from_str(&date, "%Y-%m-%d").unwrap(), m);
        }
        let today = NaiveDate::from_ymd_opt(2030, 3, 15).unwrap();
        let th = Thresholds::default();
        let p = Period::of(PeriodKind::Week, NaiveDate::from_ymd_opt(2030, 3, 13).unwrap());
        let prev = p.prev();
        let pm = aggregate(&p, &all, today, &th);
        let pp = aggregate(&prev, &all, today, &th);
        let days: BTreeMap<_, _> = all.range(p.start..=p.end).map(|(d, m)| (*d, m.clone())).collect();
        let cs = cards(&pm, &[("2030-W09".into(), None), (prev.key.clone(), Some(pp))], &days);
        assert_eq!(cs.len(), 8);
        let focus = cs.iter().find(|c| c["dim"] == "focus").unwrap();
        assert_eq!(focus["metric"], "focus.deep_blocks");
        assert_eq!(focus["series"].as_array().unwrap().len(), 3);
        assert!(focus["series"][0]["value"].is_null());
        assert_eq!(focus["series"][2]["key"], json!(pm.key));
        assert_eq!(focus["daily"].as_array().unwrap().len(), days.len());
        // 有读数的取第一个有的候选；都没有的说第一个候选缺
        for (c, (_, ids)) in cs.iter().zip(CARDS.iter()) {
            if c["reading"]["status"] != "ok" {
                assert_eq!(c["metric"], ids[0]);
            } else {
                assert!(ids.contains(&c["metric"].as_str().unwrap()));
            }
        }
        let social = cs.iter().find(|c| c["dim"] == "social").unwrap();
        assert_eq!(social["metric"], "social.comm_app_sec", "样例没有录音，退到沟通类 app");
        let n = source_days(days.values());
        assert_eq!(n["computer"], days.len() as u32);
        let t = type16_view(&pm.type16);
        assert!(t["axes"][0]["tests"][0]["unit"].is_string());
    }

    #[test]
    fn figure_mods_follow_own_baseline() {
        use crate::period::{Baseline, Reading};
        let base = |outside: Option<&str>| Baseline { n: 6, p25: 1.0, p50: 2.0, p75: 3.0, pct: 50.0, outside: outside.map(Into::into), incl: false };
        let mut pm = PeriodMetrics {
            v: 1,
            kind: crate::period::PeriodKind::Month,
            key: "2030-03".into(),
            from: "2030-03-01".into(),
            to: "2030-03-31".into(),
            days_with_data: 20,
            readings: BTreeMap::new(),
            type16: Type16::default(),
        };
        let mut put = |id: &str, outside: Option<&str>| {
            pm.readings.insert(id.into(), Reading { status: "ok".into(), value: Some(1.0), base: Some(base(outside)), ..Default::default() });
        };
        put("phone.pickups", Some("high"));
        put("body.sleep_sec", Some("low"));
        put("body.steps", None);
        pm.readings.insert("time.projects".into(), Reading { status: "ok".into(), map: Some([("示例甲".to_string(), 0.2), ("示例乙".to_string(), 0.5)].into_iter().collect()), ..Default::default() });
        let m = figure_mods(&pm);
        assert_eq!(m, json!({"phone": true, "sleepy": true, "sporty": false, "project": "示例乙"}));
        // 基线不到 3 期：不算
        pm.readings.get_mut("phone.pickups").unwrap().base.as_mut().unwrap().n = 2;
        assert_eq!(figure_mods(&pm)["phone"], false);
    }

}
