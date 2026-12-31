//! 本机 MCP 服务：`beayy --mcp`，走标准输入输出（JSON-RPC 2.0，一行一条）。
//! 给 Claude Code、Claude 桌面版这类本机 AI 读你的记录，数据不出这台电脑。只读，不改任何东西。
//! 接入：`claude mcp add beayy -- ~/Applications/Beayy.app/Contents/MacOS/beayy --mcp`

use serde_json::{json, Value};
use std::io::{BufRead, Write};

const VERSION: &str = "2025-06-18";

fn tools() -> Value {
    json!([
        {"name": "list_days", "description": "每天概况，新的在前：date、computer_sec、phone_sec、line（日总结一句话）",
         "inputSchema": {"type": "object", "properties": {"limit": {"type": "integer", "description": "默认 14"}}}},
        {"name": "get_day", "description": "一天的详情：电脑和手机时长、做了哪些事（events：起止、标题、结果、专注或分心）、专注·中性·分心各多久、小时摘要、领域·项目、类型、手机 app、苹果健康、日总结",
         "inputSchema": {"type": "object", "properties": {"date": {"type": "string", "description": "YYYY-MM-DD 本地日期，默认今天"}}}},
        {"name": "search", "description": "在 10 分钟摘要里搜关键词，返回命中的时段",
         "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}, "days": {"type": "integer", "description": "默认 30"}, "limit": {"type": "integer", "description": "默认 20"}}, "required": ["query"]}},
        {"name": "get_rules_and_projects", "description": "规矩，和项目（领域、累计时长）",
         "inputSchema": {"type": "object", "properties": {}}},
        {"name": "get_portrait", "description": "一期画像：一句话、16 型（判不了的轴是 _）、观察（特质、变化、话题；置信度、连续期数）、大五倾向和问卷自评",
         "inputSchema": {"type": "object", "properties": {
            "key": {"type": "string", "description": "YYYY-MM、YYYY-Www 或 YYYY，默认最新一期"},
            "evidence": {"type": "boolean", "description": "观察带证据，默认 false"}}}},
        {"name": "list_portraits", "description": "有画像的期，新的在前：key、kind、from、to、code（16 型）、line",
         "inputSchema": {"type": "object", "properties": {"kind": {"type": "string", "enum": ["week", "month", "year"], "description": "默认全部"}}}}
    ])
}

fn text(v: impl Into<String>) -> Value {
    json!({"content": [{"type": "text", "text": v.into()}]})
}

fn local_date(s: Option<&str>) -> String {
    s.filter(|x| !x.is_empty()).map(String::from).unwrap_or_else(|| chrono::Local::now().format("%Y-%m-%d").to_string())
}

fn call(name: &str, args: &Value) -> Result<Value, String> {
    match name {
        "list_days" => {
            let n = args["limit"].as_u64().unwrap_or(14) as usize;
            let days: Vec<Value> = crate::data::list_days().into_iter().take(n)
                .map(|d| json!({"date": d["date"], "computer_sec": d["active_sec"], "phone_sec": d["phone_sec"], "line": d["line"]})).collect();
            Ok(text(serde_json::to_string_pretty(&days).unwrap()))
        }
        "get_day" => {
            let d = crate::data::get_day(local_date(args["date"].as_str()));
            if d.is_null() {
                return Err("日期格式不对，要 YYYY-MM-DD".into());
            }
            let hours: Vec<Value> = d["hours"].as_array().cloned().unwrap_or_default().into_iter()
                .filter(|h| h["title"] != "不在电脑前").map(|h| json!({"start": h["start"], "title": h["title"], "description": h["description"]})).collect();
            // 和时间线上的卡片一一对应；state 换成一看就懂的词
            let events: Vec<Value> = d["events"].as_array().cloned().unwrap_or_default().into_iter().map(|e| json!({
                "start": e["start"], "end": e["end"], "title": e["title"], "summary": e["summary"], "done": e["done"], "project": e["project"], "activity": e["activity"], "active_sec": e["active_sec"],
                "state": match e["state"].as_str() { Some("focus") => "focus", Some("slip") => "distracted", Some("mid") => "neutral", _ => "leisure" }, "reviewed": e["seen"] == true, "distracted_sec": e["slip_sec"],
            })).collect();
            let out = json!({
                "date": d["date"],
                "computer": {"active_sec": d["live"]["active_sec"], "first": d["live"]["first"], "last": d["live"]["last"], "switches": d["live"]["switches"], "top_apps": d["live"]["apps"]},
                "phone": {"total_sec": d["phone"]["total_sec"], "pickups": d["phone"]["pickups"], "top_apps": d["phone"]["apps"], "groups": d["phone"]["groups"], "blocks": d["phone"]["blocks"]},
                "work": d["work"],
                "review": {"focus_sec": d["review"]["focus_sec"], "neutral_sec": d["review"]["mid_sec"], "distracted_sec": d["review"]["slip_sec"]},
                "events": events,
                "hours": hours,
                "health": if d["health"].is_null() { Value::Null } else { let mut h = d["health"].clone(); h.as_object_mut().map(|o| o.remove("sleep_blocks")); h },
                "daily_summary": d["summary_md"],
            });
            Ok(text(serde_json::to_string_pretty(&out).unwrap()))
        }
        "search" => {
            let q = args["query"].as_str().unwrap_or("").trim().to_lowercase();
            if q.is_empty() {
                return Err("要给关键词".into());
            }
            let days = args["days"].as_i64().unwrap_or(30);
            let limit = args["limit"].as_u64().unwrap_or(20) as usize;
            let since = (chrono::Local::now() - chrono::Duration::days(days)).format("%Y-%m-%d").to_string();
            let mut hits = vec![];
            let mut all: Vec<(String, Vec<Value>)> = crate::data::self_segments_pub().into_iter().filter(|(d, _)| *d >= since).collect();
            all.sort_by(|a, b| b.0.cmp(&a.0));
            'outer: for (_, segs) in all {
                for s in segs.iter().rev() {
                    let hay = format!("{} {} {} {} {}", s["title"], s["description"], s["memory"], s["recording"], s["context"]).to_lowercase();
                    if hay.contains(&q) {
                        hits.push(json!({"start": s["start"], "end": s["end"], "title": s["title"], "description": s["description"], "memory": s["memory"], "context": s["context"]}));
                        if hits.len() >= limit {
                            break 'outer;
                        }
                    }
                }
            }
            Ok(text(if hits.is_empty() { format!("最近 {days} 天的摘要里没有「{q}」") } else { serde_json::to_string_pretty(&hits).unwrap() }))
        }
        "get_portrait" => {
            let key = args["key"].as_str().filter(|k| !k.is_empty()).map(String::from);
            let p = crate::profile::get_portrait(key, None)?;
            let ev = args["evidence"].as_bool().unwrap_or(false);
            let obs: Vec<Value> = p["observations"].as_array().cloned().unwrap_or_default().into_iter().map(|o| {
                let mut x = json!({"dim": o["dim"], "kind": o["kind"], "text": o["text"], "confidence": o["confidence"], "streak": o["streak"], "stable": o["stable"]});
                if ev {
                    x["evidence"] = o["evidence"].clone();
                }
                // 用户标过对不对
                if let Some(v) = o["feedback"]["verdict"].as_str() {
                    x["user_verdict"] = json!(v);
                }
                x
            }).collect();
            let t = &p["type16"];
            let traits: Vec<Value> = p["bigfive"]["behavior"].as_array().cloned().unwrap_or_default().into_iter()
                .map(|b| json!({"trait": b["name"], "lean": b["lean"], "confidence": b["confidence"]})).collect();
            let out = json!({
                "key": p["key"], "kind": p["kind"], "from": p["from"], "to": p["to"], "version": p["version"], "generated_at": p["generated_at"],
                "line": p["line"],
                "type16": {"code": t["code"], "name": t["name"], "axes": t["axes"].as_array().cloned().unwrap_or_default().into_iter()
                    .map(|a| json!({"axis": a["name"], "side": a["side"], "sides": a["sides"]})).collect::<Vec<_>>()},
                "observations": obs,
                "traits": traits,
                "self_report": if p["bigfive"]["self"].is_null() { Value::Null } else { json!({"self": p["bigfive"]["self"], "compare": p["bigfive"]["compare"], "quiz_at": p["bigfive"]["quiz_at"]}) },
            });
            Ok(text(serde_json::to_string_pretty(&out).unwrap()))
        }
        "list_portraits" => {
            let kind = args["kind"].as_str().filter(|k| !k.is_empty());
            let list: Vec<Value> = crate::profile::list_portraits().as_array().cloned().unwrap_or_default().into_iter()
                .filter(|x| kind.map(|k| x["kind"] == k).unwrap_or(true))
                .map(|x| json!({"key": x["key"], "kind": x["kind"], "from": x["from"], "to": x["to"], "code": x["code"], "line": x["line"]})).collect();
            Ok(text(serde_json::to_string_pretty(&list).unwrap()))
        }
        "get_rules_and_projects" => Ok(text(serde_json::to_string_pretty(&json!({"rules": crate::data::get_rules(), "projects": crate::data::list_projects()})).unwrap())),
        _ => Err(format!("没有这个工具：{name}")),
    }
}

/// 跑 MCP 服务直到标准输入关闭
pub fn serve() {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    for line in stdin.lock().lines() {
        let Ok(line) = line else { break };
        let Ok(req) = serde_json::from_str::<Value>(&line) else { continue };
        let id = req.get("id").cloned();
        let method = req["method"].as_str().unwrap_or("");
        let result: Result<Value, (i64, String)> = match method {
            "initialize" => Ok(json!({
                "protocolVersion": req["params"]["protocolVersion"].as_str().unwrap_or(VERSION),
                "capabilities": {"tools": {}},
                "serverInfo": {"name": "beayy", "version": env!("CARGO_PKG_VERSION")},
                "instructions": "Beayy：用户在电脑和手机上的记录。10 分钟摘要、小时摘要、项目、日总结；周、月、年画像（从记录归纳的行为规律，不是诊断）。时间是 ISO8601 UTC，日期是本地 YYYY-MM-DD。"
            })),
            "tools/list" => Ok(json!({"tools": tools()})),
            "tools/call" => {
                let name = req["params"]["name"].as_str().unwrap_or("");
                match call(name, &req["params"]["arguments"]) {
                    Ok(v) => Ok(v),
                    Err(e) => Ok(json!({"content": [{"type": "text", "text": e}], "isError": true})),
                }
            }
            "ping" => Ok(json!({})),
            _ if id.is_none() => continue, // 通知（如 notifications/initialized）不用回
            _ => Err((-32601, format!("不支持 {method}"))),
        };
        let resp = match result {
            Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
            Err((code, msg)) => json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}}),
        };
        let _ = writeln!(out, "{resp}");
        let _ = out.flush();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_list_portrait_with_optional_evidence() {
        let t = tools();
        let p = t.as_array().unwrap().iter().find(|x| x["name"] == "get_portrait").expect("有 get_portrait");
        assert_eq!(p["inputSchema"]["properties"]["evidence"]["type"], "boolean");
        assert!(p["inputSchema"].get("required").is_none());
    }
}
