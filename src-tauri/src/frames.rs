//! 画面回放：开着时每分钟截一张主屏幕，存 `frames/日期/时分秒.heic`，留 7 天。
//! 2304 像素宽：默认窗口里点开放大正好一点对一点；HEIC 存这么大，和 1280 宽的 JPEG 差不多占地方。macOS 13 的网页放不了 HEIC，存 1728 宽的 .jpg。
//! 默认关。只在本机，不同步、不给模型看。锁屏、没人动、正在用「只记时长的 app」或无痕窗口时不截；它们开在后面时照截，画面里抠掉（beayy_capture 的 shoot）。
//! 目前只有 Mac 有。

use beayy_core::data_root;
use chrono::{DateTime, Local, NaiveDate, NaiveDateTime, TimeZone, Utc};
use serde_json::{json, Value};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(60);
const KEEP_DAYS: i64 = 7;
/// 最多占这么多，超了从最早的一天删起
const MAX_BYTES: u64 = 1 << 30;
/// 这么多秒没人动就不截
#[cfg(target_os = "macos")]
const IDLE_SEC: f64 = 120.0;

fn dir() -> PathBuf {
    data_root().join("frames")
}
fn switch() -> PathBuf {
    data_root().join("frames.on")
}
fn granted() -> bool {
    #[cfg(target_os = "macos")]
    return beayy_capture::macos::screen_granted();
    #[cfg(not(target_os = "macos"))]
    false
}

#[tauri::command]
pub fn frames_state() -> Value {
    json!({ "supported": cfg!(target_os = "macos"), "on": switch().exists(), "granted": granted(), "bytes": crate::storage::dir_size(&dir()), "keep_days": KEEP_DAYS })
}

/// 开、关；开的时候没有权限就弹系统授权。关了不删已有的
#[tauri::command]
pub fn set_frames(on: bool) -> Result<(), String> {
    if on {
        fs::create_dir_all(data_root()).map_err(|e| e.to_string())?;
        fs::write(switch(), "").map_err(|e| e.to_string())?;
        if !granted() {
            beayy_capture::open_permission("screen_recording");
        }
    } else if switch().exists() {
        fs::remove_file(switch()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[tauri::command]
pub fn clear_frames() -> Result<(), String> {
    if dir().exists() { fs::remove_dir_all(dir()).map_err(|e| e.to_string()) } else { Ok(()) }
}

fn at_of(day: &str, name: &str) -> Option<DateTime<Utc>> {
    let t = NaiveDateTime::parse_from_str(&format!("{day} {}", name.strip_suffix(".heic").or_else(|| name.strip_suffix(".jpg"))?), "%Y-%m-%d %H%M%S").ok()?;
    Some(Local.from_local_datetime(&t).earliest()?.with_timezone(&Utc))
}

fn list(root: &Path, day: &str, a: DateTime<Utc>, z: DateTime<Utc>) -> Vec<Value> {
    let mut xs: Vec<(DateTime<Utc>, String)> = fs::read_dir(root.join(day)).map(|r| r.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string())
        .filter_map(|n| Some((at_of(day, &n)?, n))).filter(|(t, _)| *t >= a && *t < z).collect()).unwrap_or_default();
    xs.sort();
    xs.into_iter().map(|(t, n)| json!({"at": t.to_rfc3339(), "name": n})).collect()
}

/// 一张卡这段时间里截到的画面 [{at, name}]
#[tauri::command]
pub fn get_frames(date: String, start: String, end: String) -> Result<Vec<Value>, String> {
    let d = NaiveDate::parse_from_str(&date, "%Y-%m-%d").map_err(|e| e.to_string())?;
    let t = |s: &str| DateTime::parse_from_rfc3339(s).map(|t| t.with_timezone(&Utc)).map_err(|e| e.to_string());
    Ok(list(&dir(), &d.to_string(), t(&start)?, t(&end)?))
}

#[tauri::command]
pub async fn get_frame(date: String, name: String) -> Result<String, String> {
    let d = NaiveDate::parse_from_str(&date, "%Y-%m-%d").map_err(|e| e.to_string())?.to_string();
    at_of(&d, &name).ok_or("没有这张")?;
    let kind = if name.ends_with(".heic") { "heic" } else { "jpeg" };
    let b = fs::read(dir().join(d).join(name)).map_err(|e| e.to_string())?;
    Ok(format!("data:image/{kind};base64,{}", crate::icons::base64(&b)))
}

/// 「删除最近记录」一起删
pub fn delete_from(from: DateTime<Utc>) {
    for day in days(&dir()) {
        for x in list(&dir(), &day, from, Utc::now() + chrono::Duration::days(1)) {
            let _ = fs::remove_file(dir().join(&day).join(x["name"].as_str().unwrap_or("-")));
        }
    }
}

/// 有画面的日子，早的在前。只认 YYYY-MM-DD 的文件夹
fn days(root: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(root).map(|r| r.filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().to_string())
        .filter(|n| NaiveDate::parse_from_str(n, "%Y-%m-%d").is_ok()).collect()).unwrap_or_default();
    v.sort();
    v
}

/// 删过期的和超量的；今天的不删
fn prune(root: &Path, today: NaiveDate, max: u64) {
    let first = (today - chrono::Duration::days(KEEP_DAYS - 1)).to_string();
    let mut total = crate::storage::dir_size(root);
    for d in days(root) {
        if d >= today.to_string() || (d >= first && total <= max) {
            continue;
        }
        let p = root.join(&d);
        total = total.saturating_sub(crate::storage::dir_size(&p));
        let _ = fs::remove_dir_all(p);
    }
}

#[cfg(target_os = "macos")]
fn shoot() -> Result<bool, String> {
    let now = Local::now();
    let d = dir().join(now.format("%Y-%m-%d").to_string());
    fs::create_dir_all(&d).map_err(|e| e.to_string())?;
    let (width, ext) = if beayy_capture::macos::shows_heic() { (2304, "heic") } else { (1728, "jpg") };
    beayy_capture::macos::shoot(IDLE_SEC, width, &d.join(format!("{}.{ext}", now.format("%H%M%S"))))
}

pub fn start(paused: Arc<AtomicBool>) {
    #[cfg(target_os = "macos")]
    std::thread::spawn(move || {
        let mut n = 0u32;
        loop {
            std::thread::sleep(EVERY);
            if n % 60 == 0 {
                prune(&dir(), Local::now().date_naive(), MAX_BYTES);
            }
            n += 1;
            if switch().exists() && !paused.load(Ordering::Relaxed) && granted() {
                if let Err(e) = shoot() {
                    eprintln!("画面回放：{e}");
                }
            }
        }
    });
    #[cfg(not(target_os = "macos"))]
    let _ = paused;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_week_and_only_touches_day_folders() {
        let root = std::env::temp_dir().join(format!("beayy-frames-{}", std::process::id()));
        for d in ["2026-03-01", "2026-03-04", "2026-03-09", "2026-03-10", "别的"] {
            fs::create_dir_all(root.join(d)).unwrap();
            fs::write(root.join(d).join("090000.jpg"), [0u8; 10]).unwrap();
        }
        let today = NaiveDate::from_ymd_opt(2026, 3, 10).unwrap();
        prune(&root, today, 1000);
        assert_eq!(days(&root), ["2026-03-04", "2026-03-09", "2026-03-10"]);
        prune(&root, today, 25);
        assert_eq!(days(&root), ["2026-03-10"], "超量从最早的删，今天的留着");
        assert!(root.join("别的/090000.jpg").exists());
        let a = at_of("2026-03-10", "090000.jpg").unwrap();
        assert_eq!(list(&root, "2026-03-10", a, a + chrono::Duration::minutes(1)).len(), 1);
        assert_eq!(at_of("2026-03-10", "090000.heic"), Some(a), "旧的 jpg、新的 heic 都认");
        assert!(at_of("2026-03-10", "../x.jpg").is_none());
        let _ = fs::remove_dir_all(&root);
    }
}
