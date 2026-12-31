//! 一天回顾：每张事件卡是专注、中性还是分心，各多久。页面和 MCP 读的是同一份，规则只写在这里。

use crate::activity_group;
use beayy_profile::day::is_entertainment;
use chrono::{DateTime, Utc};
use serde_json::{json, Value};

/// 做事不到这么久（秒）不判专注、分心。摘要 10 分钟一格，一格做满实际记到 545 秒上下，所以线划在 9 分钟
const WORK_MIN: i64 = 540;
/// 做事时刷手机满这么久（秒）＝分心
const SLIP_MIN: f64 = 180.0;
/// 专注：至少这么久（秒），这段时间七成在电脑前，碰手机不到 2 分钟
const FOCUS_MIN: i64 = 1500;
const FOCUS_SHARE: f64 = 0.7;
const FOCUS_PHONE_MAX: f64 = 120.0;
/// 系统自带的壳，不算「在用的 app」
const SHELLS: &[&str] = &["apple.dock", "loginwindow", "notificationcenter", "controlcenter", "spotlight", "systemuiserver", "windowmanager", "p0deje", ".helper", "securityagent", "uiagent", "photospicker", "authenticationservices", "searchhost", "startmenu", "shellhost", "explorer.exe", "ace-helper"];

/// 系统自带的壳（程序坞、锁屏、通知中心……）：算时间、画图时跳过
pub fn is_shell(bundle: &str) -> bool {
    let b = bundle.to_lowercase();
    SHELLS.iter().any(|s| b.contains(s))
}

fn at(v: &Value) -> Option<i64> {
    v.as_str().and_then(|s| s.parse::<DateTime<Utc>>().ok()).map(|t| t.timestamp())
}

/// 给每张卡写上 state（focus / mid / slip，消遣和零碎为空）、auto（不看手标时的 state）、slip_sec；返回三份各多少秒。
/// 手标（mark）为准；手标分心算整张卡，自动判的分心只算刷手机那几分钟
pub fn review(events: &mut [Value], sessions: &[Value]) -> Value {
    // 每次拿起手机：起止、真在用的占几成（隔几分钟瞄一眼会连成一段，不能按起止算）、娱乐类 app 占几成
    let phone: Vec<(i64, i64, f64, f64)> = sessions
        .iter()
        .filter_map(|s| {
            let sec = |fun: bool| s["apps"].as_array().into_iter().flatten().filter(|a| !fun || is_entertainment(a["bundle_id"].as_str().unwrap_or(""))).filter_map(|a| a["sec"].as_f64()).sum::<f64>();
            let all = sec(false);
            let (a, z) = (at(&s["start"])?, at(&s["end"])?);
            Some((a, z, (s["sec"].as_f64().unwrap_or(all) / (z - a).max(1) as f64).min(1.0), if all > 0.0 { sec(true) / all } else { return None }))
        })
        .collect();
    let mut sum = [0i64; 3];
    for c in events.iter_mut() {
        let (Some(a), Some(z)) = (at(&c["start"]), at(&c["end"])) else { continue };
        let sec = c["active_sec"].as_i64().unwrap_or(z - a);
        let group = activity_group(c["activity"].as_str().unwrap_or(""));
        let top = c["apps"].as_array().into_iter().flatten().filter_map(|b| b.as_str()).map(str::to_lowercase).find(|b| !is_shell(b)).unwrap_or_default();
        let scrap = group == "其他" && sec < 240 && c["was"].is_null() && c["done"].as_array().is_none_or(|v| v.is_empty());
        let task = group != "消遣" && !scrap && !["league", "wegame", "steam"].iter().any(|g| top.contains(g));
        let (mut on_phone, mut fun) = (0.0, 0.0);
        for (s, e, used, share) in &phone {
            let cut = (z.min(*e) - a.max(*s)).max(0) as f64 * used;
            on_phone += cut;
            fun += cut * share;
        }
        let auto = if !task || sec < WORK_MIN {
            ""
        } else if fun >= SLIP_MIN {
            "slip"
        } else if sec >= FOCUS_MIN && sec as f64 >= (z - a) as f64 * FOCUS_SHARE && on_phone < FOCUS_PHONE_MAX {
            "focus"
        } else {
            ""
        };
        let mark = c["mark"].as_str().unwrap_or("");
        let rest = if task { "mid" } else { "" };
        let pick = |m: &str| if m.is_empty() || m == "none" { rest.to_string() } else { m.to_string() };
        let (auto, state) = (pick(auto), if mark.is_empty() { pick(auto) } else { pick(mark) });
        let slip = if state != "slip" { 0 } else if mark == "slip" { sec } else { (fun.round() as i64).min(sec) };
        match state.as_str() {
            "focus" => sum[0] += sec,
            "mid" | "slip" => sum[1] += sec - slip,
            _ => {}
        }
        sum[2] += slip;
        c["state"] = json!(state);
        c["auto"] = json!(auto);
        c["slip_sec"] = json!(slip);
    }
    json!({"focus_sec": sum[0], "mid_sec": sum[1], "slip_sec": sum[2]})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card(from: &str, to: &str, sec: i64, activity: &str, mark: &str) -> Value {
        json!({"start": format!("2026-12-30T{from}:00Z"), "end": format!("2026-12-30T{to}:00Z"), "active_sec": sec, "activity": activity, "apps": ["com.apple.dock", "com.google.Chrome"], "mark": mark})
    }
    fn phone(from: &str, to: &str, app: &str, sec: i64) -> Value {
        json!({"start": format!("2026-12-30T{from}:00Z"), "end": format!("2026-12-30T{to}:00Z"), "sec": sec, "apps": [{"bundle_id": app, "sec": sec}]})
    }

    #[test]
    fn work_splits_into_three_and_leisure_stays_out() {
        let mut ev = vec![
            card("01:00", "01:30", 1800, "编码", ""),   // 一口气半小时，只瞄了两眼手机
            card("02:00", "02:20", 1200, "检索", ""),   // 刷了 5 分钟抖音
            card("03:00", "03:20", 1200, "规划", ""),   // 回微信不算分心
            card("04:00", "05:00", 3600, "游戏", ""),   // 消遣
        ];
        let s = [phone("02:05", "02:10", "com.ss.iphone.ugc.Aweme", 300), phone("03:05", "03:10", "com.tencent.xin", 300), phone("01:05", "01:20", "com.tencent.xin", 18)];
        assert_eq!(review(&mut ev, &s), json!({"focus_sec": 1800, "mid_sec": 900 + 1200, "slip_sec": 300}));
        assert_eq!(ev.iter().map(|c| c["state"].as_str().unwrap()).collect::<Vec<_>>(), ["focus", "slip", "mid", ""]);
    }

    #[test]
    fn one_full_slot_counts_as_work() {
        let mut ev = vec![card("01:00", "01:10", 545, "方案讨论", ""), card("02:00", "02:10", 408, "方案讨论", "")];
        let s = [phone("01:02", "01:07", "com.ss.iphone.ugc.Aweme", 300), phone("02:02", "02:07", "com.ss.iphone.ugc.Aweme", 300)];
        review(&mut ev, &s);
        assert_eq!((&ev[0]["auto"], &ev[1]["auto"]), (&json!("slip"), &json!("mid")));
    }

    #[test]
    fn a_manual_mark_wins_and_keeps_the_automatic_answer() {
        let mut ev = vec![card("01:00", "01:30", 1800, "编码", "slip"), card("02:00", "02:30", 1800, "编码", "none")];
        assert_eq!(review(&mut ev, &[]), json!({"focus_sec": 0, "mid_sec": 1800, "slip_sec": 1800}));
        assert_eq!((&ev[0]["auto"], &ev[1]["state"]), (&json!("focus"), &json!("mid")));
    }
}
