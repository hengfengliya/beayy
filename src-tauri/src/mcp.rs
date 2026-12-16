//! 本机 MCP 服务：`beayy --mcp`，走标准输入输出（JSON-RPC 2.0，一行一条）。
//! 给 Claude Code、Claude 桌面版这类本机 AI 读你的记录，数据不出这台电脑。只读，不改任何东西。
//! 接入：`claude mcp add beayy -- ~/Applications/Beayy.app/Contents/MacOS/beayy --mcp`

use serde_json::{json, Value};
use std::io::{BufRead, Write};

const VERSION: &str = "2025-06-18";

fn tools() -> Value {
    json!([
        {"name": "list_days", "description": "最近每天的概况：日期、在电脑前秒数、手机秒数、日总结里的一句话。新的在前。",
         "inputSchema": {"type": "object", "properties": {"limit": {"type": "integer", "description": "最多几天，默认 14"}}}},
        {"name": "get_day", "description": "某一天的详情：电脑和手机时长、按小时在做什么（小时摘要）、时间花在哪（领域·项目、类型两级）、手机用得最多的 app、苹果健康（睡眠、步数、锻炼、心率、心情）、日总结全文。",
         "inputSchema": {"type": "object", "properties": {"date": {"type": "string", "description": "YYYY-MM-DD，本地日期；不填是今天"}}}},
        {"name": "search", "description": "在 10 分钟摘要里搜关键词（标题、描述、经过、涉及的线索），返回命中的时段和内容。适合回答「上周什么时候做过 X」「X 推进到哪了」。",
         "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}, "days": {"type": "integer", "description": "往前搜几天，默认 30"}, "limit": {"type": "integer", "description": "最多返回几条，默认 20"}}, "required": ["query"]}},
        {"name": "get_rules_and_projects", "description": "用户自己定的规矩，以及出现过的项目（所属领域、累计时长）。",
         "inputSchema": {"type": "object", "properties": {}}},
        {"name": "get_portrait", "description": "用户某一期的画像（程序算指标、模型写、自审过）：一句话画像、16 型（型码、型名，判不了的轴是 _）、观察（特质、变化、话题，每条带置信度和连续出现几期）、大五人格倾向（行为推断，有问卷时带自评对照），以及有哪些期可以看。观察默认不带证据，要核对时传 evidence=true。",
         "inputSchema": {"type": "object", "properties": {
            "key": {"type": "string", "description": "哪一期：YYYY-MM（月）、YYYY-Www（周）或 YYYY（年）；不填是最新一期"},
            "evidence": {"type": "boolean", "description": "观察带上证据（哪天、哪个数据源、哪个指标、值），默认 false"}}}}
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
            let out = json!({
                "date": d["date"],
                "computer": {"active_sec": d["live"]["active_sec"], "first": d["live"]["first"], "last": d["live"]["last"], "switches": d["live"]["switches"], "top_apps": d["live"]["apps"]},
                "phone": {"total_sec": d["phone"]["total_sec"], "pickups": d["phone"]["pickups"], "top_apps": d["phone"]["apps"]},
                "work": d["work"],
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
                "periods": crate::profile::list_portraits().as_array().cloned().unwrap_or_default().into_iter()
                    .map(|x| json!({"key": x["key"], "line": x["line"]})).collect::<Vec<_>>(),
            });
            Ok(text(serde_json::to_string_pretty(&out).unwrap()))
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
                "instructions": "Beayy 记录了用户在电脑和手机上的一天：每 10 分钟的摘要、每小时的摘要、时间花在哪些领域和项目、日总结；还按周、月、年出画像（get_portrait）：一句话、16 型、观察、大五倾向，都是从记录里归纳的行为规律，不是诊断。时间都是 ISO8601（UTC）或本地日期 YYYY-MM-DD。"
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
