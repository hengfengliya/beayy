//! 读写 `<数据根>/profile/metrics/`：每天 YYYY-MM-DD.json，周 YYYY-Www.json，月 YYYY-MM.json，年 YYYY.json。

use crate::day::{compute_day, DayInput, DayMetrics};
use crate::period::{aggregate, day_baseline, Period, PeriodKind, PeriodMetrics};
use crate::type16::Thresholds;
use chrono::{Duration, NaiveDate};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

pub fn dir(root: &Path) -> PathBuf {
    root.join("profile").join("metrics")
}

fn write(p: &Path, v: &impl serde::Serialize) -> Result<(), String> {
    fs::create_dir_all(p.parent().unwrap()).map_err(|e| e.to_string())?;
    let tmp = p.with_extension("json.tmp");
    fs::write(
        &tmp,
        serde_json::to_string_pretty(v).map_err(|e| e.to_string())?,
    )
    .map_err(|e| e.to_string())?;
    fs::rename(&tmp, p).map_err(|e| e.to_string())
}

/// 读已经算好的每天文件
pub fn load_days(root: &Path) -> BTreeMap<NaiveDate, DayMetrics> {
    let mut out = BTreeMap::new();
    for e in fs::read_dir(dir(root)).into_iter().flatten().flatten() {
        let n = e.file_name().to_string_lossy().to_string();
        let Some(d) = n
            .strip_suffix(".json")
            .and_then(|s| NaiveDate::parse_from_str(s, "%Y-%m-%d").ok())
        else {
            continue;
        };
        if let Some(m) = fs::read_to_string(e.path())
            .ok()
            .and_then(|t| serde_json::from_str::<DayMetrics>(&t).ok())
        {
            out.insert(d, m);
        }
    }
    out
}

pub fn read_period(root: &Path, key: &str) -> Option<PeriodMetrics> {
    serde_json::from_str(&fs::read_to_string(dir(root).join(format!("{key}.json"))).ok()?).ok()
}

/// 补算的结果
#[derive(Debug, Default)]
pub struct Rebuilt {
    pub days: usize,
    pub empty: usize,
    pub periods: Vec<String>,
}

/// 把 [from, until] 每一天重算一遍（input 给某天的输入，没有任何记录返回 None），再算基线和所有涉及的周、月、年。
/// 没有记录的天删掉旧文件（不写全是缺的文件）。progress 每天调一次
pub fn rebuild(
    root: &Path,
    from: NaiveDate,
    until: NaiveDate,
    th: &Thresholds,
    mut input: impl FnMut(NaiveDate) -> Option<DayInput>,
    mut progress: impl FnMut(NaiveDate, bool),
) -> Result<Rebuilt, String> {
    let mut all = load_days(root);
    let mut out = Rebuilt::default();
    let mut d = from;
    while d <= until {
        let m = input(d).map(|i| compute_day(&i)).filter(|m| m.any());
        progress(d, m.is_some());
        match m {
            Some(m) => {
                all.insert(d, m);
                out.days += 1;
            }
            None => {
                all.remove(&d);
                let _ = fs::remove_file(dir(root).join(format!("{d}.json")));
                out.empty += 1;
            }
        }
        d += Duration::days(1);
    }
    // 基线要用前后的天，全部算完再写；之后 90 天的基线也会变
    let snapshot = all.clone();
    let touch_to = (until + Duration::days(crate::period::BASE_DAYS))
        .min(snapshot.keys().last().copied().unwrap_or(until));
    for (date, m) in all
        .iter_mut()
        .filter(|(d, _)| **d >= from && **d <= touch_to)
    {
        day_baseline(m, &snapshot);
        write(&dir(root).join(format!("{date}.json")), m)?;
    }
    let last = snapshot.keys().last().copied().unwrap_or(until).max(until);
    let mut keys: BTreeSet<(String, u8)> = BTreeSet::new();
    let mut d = from;
    while d <= last {
        for (i, k) in [PeriodKind::Week, PeriodKind::Month, PeriodKind::Year]
            .into_iter()
            .enumerate()
        {
            keys.insert((Period::of(k, d).key, i as u8));
        }
        d += Duration::days(1);
    }
    for (key, _) in keys {
        let p = Period::parse(&key).unwrap();
        let pm = aggregate(&p, &snapshot, last, th);
        write(&dir(root).join(format!("{key}.json")), &pm)?;
        out.periods.push(key);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rebuild_writes_days_and_periods() {
        let root = std::env::temp_dir().join(format!("beayy-profile-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let from = NaiveDate::from_ymd_opt(2026, 3, 1).unwrap();
        let until = NaiveDate::from_ymd_opt(2026, 3, 10).unwrap();
        // 3 月 4 日没有记录
        let r = rebuild(
            &root,
            from,
            until,
            &Thresholds::default(),
            |d| {
                (d != NaiveDate::from_ymd_opt(2026, 3, 4).unwrap())
                    .then(|| crate::day::tests::sample(&d.format("%Y-%m-%d").to_string()))
            },
            |_, _| {},
        )
        .unwrap();
        assert_eq!((r.days, r.empty), (9, 1));
        assert!(
            r.periods.contains(&"2026-03".to_string())
                && r.periods.contains(&"2026-W10".to_string())
                && r.periods.contains(&"2026".to_string())
        );
        let days = load_days(&root);
        assert_eq!(days.len(), 9);
        let m = read_period(&root, "2026-03").unwrap();
        let c = &m.readings["time.computer_sec"];
        assert_eq!((c.days, c.total, c.value), (9, 10, Some(10800.0)));
        // 样例：每天两个深度块、23:10 就停、入睡都在 23:00、规矩一半守住
        assert_eq!(m.type16.code, "DDSF");
        assert_eq!(m.type16.name.as_deref(), Some("晴窗画师"));
        let _ = fs::remove_dir_all(&root);
    }
}
