//! 10 分钟摘要调度：每个整 10 分过后 1 分钟跑一次 beayy-summary（摘要间隔调长后，间隔没结束的分段它先不写）。
//! 已写过的分段自动跳过，重复跑没有副作用；另用锁文件防止并跑版和正式版同时跑。日志追加到 Beayy/logs/summarizer.log。
//! 摘要读写的都是正式数据目录（测试版也一样）；按事切的卡片写各自的数据根（测试版写影子目录，不动正式数据）。

use beayy_core::{data_root, default_root, fields, EventLog};
use chrono::{Local, Timelike, Utc};
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

fn lock_path() -> PathBuf {
    default_root().join("summarizer.lock")
}

/// 锁文件里记的进程还在不在（进程被杀时锁文件会留下，10-16 因此停过 20 分钟）
fn holder_alive(p: &std::path::Path) -> bool {
    let Some(pid) = fs::read_to_string(p).ok().and_then(|t| t.trim().parse::<u32>().ok()) else { return true };
    #[cfg(unix)]
    return std::process::Command::new("/bin/kill").args(["-0", &pid.to_string()]).stderr(std::process::Stdio::null()).status().map(|s| s.success()).unwrap_or(true);
    #[cfg(not(unix))]
    return pid > 0;
}

/// 拿锁：文件不存在就建；存在但持锁进程已不在、或超过 15 分钟（上次异常退出），抢过来
fn try_lock() -> bool {
    let p = lock_path();
    if let Ok(meta) = fs::metadata(&p) {
        let old = meta.modified().ok().and_then(|m| SystemTime::now().duration_since(m).ok()).map(|a| a > Duration::from_secs(900)).unwrap_or(true);
        let stale = old || !holder_alive(&p);
        if !stale {
            return false;
        }
        let _ = fs::remove_file(&p);
    }
    OpenOptions::new().write(true).create_new(true).open(&p).map(|mut f| writeln!(f, "{}", std::process::id())).is_ok()
}

pub fn run_once(log: &EventLog) {
    if !try_lock() {
        return;
    }
    let logs = default_root().join("logs");
    let _ = fs::create_dir_all(&logs);
    let mut out = OpenOptions::new().create(true).append(true).open(logs.join("summarizer.log")).ok();
    let start = Instant::now();
    let sm = beayy_summary::Summarizer::new(default_root());
    let mut logline = |line: String| {
        if let Some(f) = out.as_mut() {
            let _ = writeln!(f, "{line}");
        }
    };
    let written = sm.run(&[], &mut logline);
    // 一小时结束、里面的 10 分钟摘要都齐了，就合成小时摘要
    sm.update_aliases(&mut logline);
    sm.rollups(&mut logline);
    log.write("summary.run", fields! {"exit" => 0, "written" => written, "seconds" => start.elapsed().as_secs(), "impl" => "rust"}, None);
    let _ = fs::remove_file(lock_path());
}

/// 切卡片能花多少：（往回补几天、一轮最多问几次模型、摘要攒多少分钟切一次）。
/// 官方模型按月有额度的：额度先留给摘要（没有摘要就什么都没有，没切卡片时间线还能用摘要顶），只切今天、半天一次，用过一半就不切了
fn events_plan(official: bool, services: &serde_json::Value) -> Option<(i64, usize, i64)> {
    let (used, quota) = (services["llm"]["used"].as_f64().unwrap_or(0.0), services["llm"]["quota"].as_f64().unwrap_or(0.0));
    if !official || quota == 0.0 {
        return Some((7, 4, beayy_summary::EVENTS_WAIT_MIN));
    }
    (quota > 0.0 && used < quota / 2.0).then_some((0, 1, 240))
}

/// 把最近几天的摘要按事切成卡片（今天的先切），没切完的下一轮接着切
pub fn events_round() {
    static BUSY: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let Ok(_g) = BUSY.try_lock() else { return };
    let root = data_root();
    let _ = fs::create_dir_all(root.join("logs"));
    let mut out = OpenOptions::new().create(true).append(true).open(root.join("logs").join("events.log")).ok();
    let sm = beayy_summary::Summarizer::new(default_root());
    let services = if sm.official() { tauri::async_runtime::block_on(crate::data::llm_status()) } else { serde_json::Value::Null };
    if !services["error"].is_null() {
        return;
    }
    let Some((days, mut left, wait)) = events_plan(sm.official(), &services) else { return };
    let today = Local::now().date_naive();
    for k in 0..=days {
        if left == 0 {
            break;
        }
        left -= sm.events_update(&root, today - chrono::Duration::days(k), left, wait, |l| {
            if let Some(f) = out.as_mut() {
                let _ = writeln!(f, "{} {l}", Local::now().format("%m-%d %H:%M"));
            }
        });
    }
}

/// 每个整 10 分过后 1 分钟（:01、:11……）跑一次
pub fn start(log: Arc<EventLog>, paused: Arc<std::sync::atomic::AtomicBool>) {
    std::thread::spawn(move || loop {
        let now = Utc::now();
        let wait = (60 * (10 - (now.minute() + 9) % 10)) as i64 - now.second() as i64;
        std::thread::sleep(Duration::from_secs(wait.max(30) as u64));
        if !paused.load(std::sync::atomic::Ordering::Relaxed) {
            run_once(&log);
            events_round();
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn cards_leave_the_monthly_quota_to_summaries() {
        let s = |used: i64, quota: i64| json!({"plan": "official", "llm": {"used": used, "quota": quota}});
        let full = Some((7, 4, beayy_summary::EVENTS_WAIT_MIN));
        assert_eq!(events_plan(false, &json!(null)), full, "自己的网关");
        assert_eq!(events_plan(true, &s(900_000, 0)), full, "不限额的账号");
        assert_eq!(events_plan(true, &s(1_000, 50_000)), Some((0, 1, 240)));
        assert_eq!(events_plan(true, &s(25_000, 50_000)), None, "用过一半，留给摘要");
        assert_eq!(events_plan(true, &s(0, -1)), None, "没开通");
    }
}
