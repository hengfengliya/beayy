//! 16 型（方案第六节）：4 条轴都从记录算，不用问卷。哪条轴没有数据，那一位就不判（型码里写 _）。
//!
//! | 轴 | 两边 | 怎么判（初稿门槛） |
//! |---|---|---|
//! | 时段 | 夜 N / 昼 D | 一半以上的天最后一次用电脑或手机过了 0 点，算夜（至少 5 天有数） |
//! | 专注 | 深 D / 广 W | 平均每天深度块 ≥ 1.5 个算深 |
//! | 节律 | 稳 S / 变 V | 入睡时刻的标准差 ≤ 45 分钟算稳；睡眠不够 5 晚时，改看最后一次用设备的标准差 ≤ 60 分钟 |
//! | 规矩 | 守 K / 随 F | 规矩守住率 ≥ 70% 算守；没写规矩不判 |

use crate::period::Reading;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 门槛：初稿，等有了足够多的用户再校准
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Thresholds {
    pub night_share: f64,
    pub deep_per_day: f64,
    pub onset_sd_min: f64,
    pub last_use_sd_min: f64,
    pub kept_ratio: f64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Thresholds {
            night_share: 0.5,
            deep_per_day: 1.5,
            onset_sd_min: 45.0,
            last_use_sd_min: 60.0,
            kept_ratio: 0.7,
        }
    }
}

/// 一条轴上的一项判据
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Test {
    /// 读数 id
    pub metric: String,
    pub value: Option<f64>,
    pub threshold: f64,
    /// 离门槛多远：值 − 门槛（正数＝在 first 那一边；节律的波动是门槛 − 值）
    pub margin: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Axis {
    /// time、focus、rhythm、rules
    pub key: String,
    pub name: String,
    /// 两边：（字母, 名字），第一个是门槛以上那一边
    pub sides: [(String, String); 2],
    /// 判到哪一边（字母）；不判为 null
    pub side: Option<String>,
    pub tests: Vec<Test>,
    /// 判不了的原因：few_days、no_focus_data、no_rules、few_rule_days
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Type16 {
    /// 如 NDS_：时段、专注、节律、规矩各一位，没判的是 _
    pub code: String,
    /// 四位都判了才有
    pub name: Option<String>,
    /// 有一两位没判时，可能是哪几个型
    pub candidates: Vec<String>,
    pub axes: Vec<Axis>,
}

/// 名字初稿：[夜, 昼] × [深稳守, 深稳随, 深变守, 深变随, 广稳守, 广稳随, 广变守, 广变随]
pub const NAMES: [[&str; 8]; 2] = [
    [
        "守夜匠人",
        "深夜诗人",
        "夜航船长",
        "月下狂想家",
        "夜灯管家",
        "夜市漫游者",
        "夜班调度",
        "夜行旅人",
    ],
    [
        "清晨建筑师",
        "晴窗画师",
        "破晓攀登者",
        "白日梦想家",
        "日光管家",
        "午后园丁",
        "日间指挥官",
        "晨光游侠",
    ],
];

/// 四位都定了的名字：每位 0＝第一边（夜、深、稳、守），1＝第二边
pub fn name_of(bits: [usize; 4]) -> &'static str {
    NAMES[bits[0]][bits[1] * 4 + bits[2] * 2 + bits[3]]
}

fn r(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

fn val(rs: &BTreeMap<String, Reading>, id: &str) -> Option<f64> {
    rs.get(id).and_then(|x| x.value)
}

fn test(metric: &str, value: Option<f64>, threshold: f64, flip: bool) -> Test {
    Test {
        metric: metric.into(),
        value,
        threshold,
        margin: value.map(|v| r(if flip { threshold - v } else { v - threshold })),
    }
}

fn axis(key: &str, name: &str, a: (&str, &str), b: (&str, &str)) -> Axis {
    Axis {
        key: key.into(),
        name: name.into(),
        sides: [(a.0.into(), a.1.into()), (b.0.into(), b.1.into())],
        ..Default::default()
    }
}

/// 按一期的读数判型
pub fn judge(rs: &BTreeMap<String, Reading>, th: &Thresholds) -> Type16 {
    let mut axes = vec![];

    // 时段：最后一次用设备过了 0 点的天占一半以上算夜
    let mut a = axis("time", "时段", ("N", "夜里"), ("D", "白天"));
    let share = val(rs, "rhythm.past_midnight_share");
    a.tests.push(test(
        "rhythm.past_midnight_share",
        share,
        th.night_share,
        false,
    ));
    match share {
        Some(s) => a.side = Some(if s >= th.night_share { "N" } else { "D" }.into()),
        None => a.why = Some("few_days".into()),
    }
    axes.push(a);

    // 专注
    let mut a = axis("focus", "专注", ("D", "专一"), ("W", "多线"));
    let per_day = val(rs, "focus.deep_blocks");
    a.tests
        .push(test("focus.deep_blocks", per_day, th.deep_per_day, false));
    match per_day {
        Some(p) => a.side = Some(if p >= th.deep_per_day { "D" } else { "W" }.into()),
        None => a.why = Some("no_focus_data".into()),
    }
    axes.push(a);

    // 节律：入睡时刻够 5 晚看它，不够看最后一次用设备
    let mut a = axis("rhythm", "节律", ("S", "规律"), ("V", "多变"));
    let sd = val(rs, "rhythm.sleep_onset_sd");
    let last_sd = val(rs, "rhythm.last_use_sd");
    if let Some(s) = sd {
        a.tests
            .push(test("rhythm.sleep_onset_sd", sd, th.onset_sd_min, true));
        a.side = Some(if s <= th.onset_sd_min { "S" } else { "V" }.into());
    } else {
        a.tests.push(test(
            "rhythm.last_use_sd",
            last_sd,
            th.last_use_sd_min,
            true,
        ));
        match last_sd {
            Some(s) => a.side = Some(if s <= th.last_use_sd_min { "S" } else { "V" }.into()),
            None => a.why = Some("few_days".into()),
        }
    }
    axes.push(a);

    // 规矩
    let mut a = axis("rules", "规矩", ("K", "守规矩"), ("F", "随性"));
    let kept = val(rs, "rules.kept_ratio");
    a.tests
        .push(test("rules.kept_ratio", kept, th.kept_ratio, false));
    match kept {
        Some(k) => a.side = Some(if k >= th.kept_ratio { "K" } else { "F" }.into()),
        None => {
            a.why = Some(
                if rs
                    .get("rules.kept_ratio")
                    .map(|x| x.days > 0)
                    .unwrap_or(false)
                {
                    "few_rule_days".into()
                } else {
                    "no_rules".into()
                },
            )
        }
    }
    axes.push(a);

    let bits: Vec<Option<usize>> = axes
        .iter()
        .map(|a| {
            a.side
                .as_ref()
                .map(|s| if *s == a.sides[0].0 { 0 } else { 1 })
        })
        .collect();
    let code: String = axes
        .iter()
        .map(|a| a.side.clone().unwrap_or_else(|| "_".into()))
        .collect();
    let mut candidates = vec![];
    if bits.iter().filter(|b| b.is_none()).count() <= 2 {
        for k in 0..16usize {
            let combo = [k >> 3 & 1, k >> 2 & 1, k >> 1 & 1, k & 1];
            if bits
                .iter()
                .zip(combo)
                .all(|(b, c)| b.map(|b| b == c).unwrap_or(true))
            {
                candidates.push(name_of(combo).to_string());
            }
        }
    }
    let name = bits
        .iter()
        .all(|b| b.is_some())
        .then(|| candidates[0].clone());
    if name.is_some() {
        candidates.clear();
    }
    Type16 {
        code,
        name,
        candidates,
        axes,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rd(v: Option<f64>, days: u32) -> Reading {
        Reading {
            status: if v.is_some() { "ok" } else { "missing" }.into(),
            value: v,
            days,
            total: 30,
            ..Default::default()
        }
    }

    fn rs(pairs: &[(&str, Option<f64>)]) -> BTreeMap<String, Reading> {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), rd(*v, 20)))
            .collect()
    }

    #[test]
    fn all_four_axes() {
        let t = judge(
            &rs(&[
                ("rhythm.past_midnight_share", Some(0.62)),
                ("focus.deep_blocks", Some(1.6)),
                ("rhythm.sleep_onset_sd", Some(30.0)),
                ("rules.kept_ratio", Some(0.8)),
            ]),
            &Thresholds::default(),
        );
        assert_eq!(t.code, "NDSK");
        assert_eq!(t.name.as_deref(), Some("守夜匠人"));
        assert!(t.candidates.is_empty());
        assert_eq!(t.axes[0].tests[0].margin, Some(0.12));
        assert_eq!(t.axes[2].tests[0].margin, Some(15.0));
        let t = judge(
            &rs(&[
                ("rhythm.past_midnight_share", Some(0.2)),
                ("focus.deep_blocks", Some(1.4)),
                ("rhythm.sleep_onset_sd", Some(80.0)),
                ("rhythm.last_use_sd", Some(10.0)),
                ("rules.kept_ratio", Some(0.3)),
            ]),
            &Thresholds::default(),
        );
        assert_eq!(
            (t.code.as_str(), t.name.as_deref()),
            ("DWVF", Some("晨光游侠"))
        );
    }

    #[test]
    fn missing_axis_left_open() {
        // 没写规矩：最后一位不判，给两个候选
        let t = judge(
            &rs(&[
                ("rhythm.past_midnight_share", Some(0.7)),
                ("focus.deep_blocks", Some(2.0)),
                ("rhythm.sleep_onset_sd", Some(100.0)),
            ]),
            &Thresholds::default(),
        );
        assert_eq!(t.code, "NDV_");
        assert_eq!(t.name, None);
        assert_eq!(t.candidates, vec!["夜航船长", "月下狂想家"]);
        assert_eq!(t.axes[3].why.as_deref(), Some("no_rules"));
        // 没有睡眠：节律改看最后一次用设备；用设备不够 5 天：时段不判
        let t = judge(
            &rs(&[
                ("focus.deep_blocks", Some(0.4)),
                ("rhythm.last_use_sd", Some(75.0)),
            ]),
            &Thresholds::default(),
        );
        assert_eq!(t.code, "_WV_");
        assert_eq!(t.axes[2].tests[0].metric, "rhythm.last_use_sd");
        assert_eq!(t.axes[2].tests[0].margin, Some(-15.0));
        assert_eq!(
            t.axes[0].why.as_deref(),
            Some("few_days")
        );
    }

    #[test]
    fn names_cover_sixteen() {
        let mut all: Vec<&str> = (0..16usize)
            .map(|k| name_of([k >> 3 & 1, k >> 2 & 1, k >> 1 & 1, k & 1]))
            .collect();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), 16);
    }
}
