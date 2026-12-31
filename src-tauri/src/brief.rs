//! 早报：每天早上 5 点以后，用昨天的卡片写四块：今天该做（能交给 AI）、相关阅读、行业新闻、昨天做成了什么。
//! 两次模型调用同时跑：一次只写「今天该做」，不联网；一次写其余三块，联网搜索。链接逐条打开核实，打不开的不要；推过的网址、网站、话题在代码里再拦一遍。
//! 写到 `brief/日期/brief.json`，配图在旁边。点开、划掉、做完、交出去都记在同一份里，下次写的时候给模型看。
//! 联网搜索要自己的网关（beayy_summary 的 can_search）；没有就不自动写。

use beayy_core::{data_root, default_root};
use chrono::{DateTime, Datelike, Duration, Local, NaiveDate, TimeZone, Timelike, Utc};
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

const MODEL: &str = "gpt-6.2-sol";
/// 这么早就写：早于它还算前一天
const HOUR: u32 = 5;
const UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";
/// 很多人在上面写东西的网站：不受「一周内不重复同一网站」限制
const PLATFORMS: &[&str] = &["github.com", "arxiv.org", "youtube.com", "medium.com", "substack.com", "zhihu.com", "mp.weixin.qq.com", "bilibili.com", "news.ycombinator.com"];

/// 改 brief.json 的都先拿它；写一份要一两分钟，另用 RUNNING 挡重复
static FILE: Mutex<()> = Mutex::new(());
static RUNNING: AtomicBool = AtomicBool::new(false);

fn dir(day: NaiveDate) -> PathBuf {
    data_root().join("brief").join(day.to_string())
}

fn read(day: NaiveDate) -> Option<Value> {
    serde_json::from_str(&fs::read_to_string(dir(day).join("brief.json")).ok()?).ok()
}

fn write(day: NaiveDate, v: &Value) -> Result<(), String> {
    fs::create_dir_all(dir(day)).map_err(|e| e.to_string())?;
    let (tmp, to) = (dir(day).join("brief.json.tmp"), dir(day).join("brief.json"));
    fs::write(&tmp, serde_json::to_string_pretty(v).map_err(|e| e.to_string())?).and_then(|_| fs::rename(tmp, to)).map_err(|e| e.to_string())
}

fn parse(day: &str) -> Result<NaiveDate, String> {
    NaiveDate::parse_from_str(day, "%Y-%m-%d").map_err(|e| e.to_string())
}

fn text<'a>(v: &'a Value, k: &str) -> &'a str {
    v[k].as_str().unwrap_or("").trim()
}

// ---------- 材料 ----------

fn cards_of(day: NaiveDate) -> Vec<Value> {
    crate::data::get_day(day.to_string())["events"].as_array().cloned().unwrap_or_default()
}

/// 写 day 早上那份用哪天的卡片：昨天；昨天没开电脑就往前找，最多一周。day 凌晨 HOUR 点以前的并进来（熬夜算前一天）
fn source(day: NaiveDate) -> Option<(NaiveDate, Vec<Value>)> {
    (1..=7).map(|k| day - Duration::days(k)).find_map(|d| {
        let mut v = cards_of(d);
        if v.is_empty() {
            return None;
        }
        if d + Duration::days(1) == day {
            v.extend(cards_of(day).into_iter().filter(|c| local(&c["start"]).is_some_and(|t| t.hour() < HOUR)));
        }
        Some((d, v))
    })
}

fn local(v: &Value) -> Option<DateTime<Local>> {
    Some(DateTime::parse_from_rfc3339(v.as_str()?).ok()?.with_timezone(&Local))
}

fn card_lines(cards: &[Value], steps: bool) -> String {
    let hm = |v: &Value| local(v).map(|t| t.format("%H:%M").to_string()).unwrap_or_default();
    let join = |v: &Value, key: Option<&str>| v.as_array().into_iter().flatten().filter_map(|x| key.map_or(x, |k| &x[k]).as_str()).collect::<Vec<_>>().join("；");
    cards.iter().enumerate().map(|(i, c)| {
        let mut s = format!("[{i}] {}–{} {}｜{}｜{}\n    {}", hm(&c["start"]), hm(&c["end"]), text(c, "activity"), text(c, "project"), text(c, "title"), text(c, "summary"));
        for (k, v) in [("做成", join(&c["done"], Some("text"))), ("同时", join(&c["also"], None)), ("经过", if steps { join(&c["steps"], Some("text")) } else { String::new() })] {
            if !v.is_empty() {
                s += &format!("\n    {k}：{v}");
            }
        }
        s
    }).collect::<Vec<_>>().join("\n")
}

/// 前几天的日报里做成的和说要接着做的：看得出哪件事拖着、哪件已经完了
fn past_days(before: NaiveDate) -> String {
    (1..=7).filter_map(|k| {
        let d = before - Duration::days(k);
        let md = crate::daily::read_md(&crate::daily::path_of(d))?;
        let part = |t: &str| crate::daily::section_of(&md, t).unwrap_or_default().replace('\n', " ");
        Some(format!("{d}\n  做成：{}\n  接着要做：{}", part("做成了什么"), part("明天")))
    }).collect::<Vec<_>>().join("\n")
}

/// 最近 30 天的早报，新的在前
fn history(day: NaiveDate) -> Vec<(NaiveDate, Value)> {
    (0..=30).map(|k| day - Duration::days(k)).filter_map(|d| Some((d, read(d)?))).collect()
}

/// 推过什么、他怎么对待的
fn past_items(hist: &[(NaiveDate, Value)], kinds: &[&str]) -> String {
    const SAID: [(&str, &str); 4] = [("opened", "，点开了"), ("dismissed", "，划掉了"), ("done", "，做完了"), ("handed", "，交给 AI 了")];
    let said = |v: &Value| SAID.iter().find(|x| v == x.0).map_or("", |x| x.1);
    let mut out = vec![];
    for (d, b) in hist {
        for k in kinds {
            for x in b[*k].as_array().into_iter().flatten().chain(b["past"][*k].as_array().into_iter().flatten()) {
                let link = if text(x, "url").is_empty() { String::new() } else { format!("（{}，话题 {}）", text(x, "url"), text(x, "slug")) };
                out.push(format!("- {d} {}{link}{}", text(x, "title"), said(&b["marks"][text(x, "id")])));
            }
        }
    }
    if out.is_empty() { "还没有".into() } else { out.into_iter().take(120).collect::<Vec<_>>().join("\n") }
}

// ---------- 最近和 AI 聊的事（Claude Code、Codex 存在本机的记录） ----------

struct Thread {
    app: &'static str,
    id: String,
    title: String,
    folder: String,
    at: DateTime<Utc>,
    file: Option<PathBuf>,
    archived: bool,
}

pub(crate) fn home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").or_else(|_| std::env::var("USERPROFILE")).unwrap_or_default())
}

/// Claude 桌面版记会话的文件夹
pub(crate) fn claude_sessions() -> PathBuf {
    let app = if cfg!(target_os = "windows") { PathBuf::from(std::env::var("APPDATA").unwrap_or_default()) } else { home().join("Library/Application Support") };
    app.join("Claude/claude-code-sessions")
}

/// 用系统默认的程序打开一个网址或链接
pub(crate) fn open_link(url: &str) -> Result<bool, String> {
    #[cfg(target_os = "macos")]
    let r = std::process::Command::new("/usr/bin/open").arg(url).status();
    #[cfg(target_os = "windows")]
    let r = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).status();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let r = std::process::Command::new("xdg-open").arg(url).status();
    r.map(|s| s.success()).map_err(|e| e.to_string())
}

pub(crate) fn files_since(root: &Path, since: DateTime<Utc>, deep: u8, out: &mut Vec<(PathBuf, DateTime<Utc>)>) {
    for e in fs::read_dir(root).into_iter().flatten().flatten() {
        let Ok(m) = e.metadata() else { continue };
        if m.is_dir() {
            if deep > 0 { files_since(&e.path(), since, deep - 1, out); }
        } else if let Ok(t) = m.modified().map(DateTime::<Utc>::from) {
            if t >= since { out.push((e.path(), t)); }
        }
    }
}

/// Codex 会话的名字，按会话 id；改过名的后写的算
pub(crate) fn codex_names() -> std::collections::HashMap<String, String> {
    fs::read_to_string(home().join(".codex/session_index.jsonl")).unwrap_or_default().lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok()).map(|v| (text(&v, "id").to_string(), text(&v, "thread_name").to_string())).collect()
}

fn threads(since: DateTime<Utc>) -> Vec<Thread> {
    let s = |v: &Value, k: &str| text(v, k).to_string();
    let mut out = vec![];
    // Claude 桌面版：每个会话一个 local_*.json，正文在 ~/.claude/projects/*/<cliSessionId>.jsonl
    let mut fs_ = vec![];
    files_since(&claude_sessions(), since, 3, &mut fs_);
    let projects: Vec<PathBuf> = fs::read_dir(home().join(".claude/projects")).into_iter().flatten().flatten().map(|e| e.path()).collect();
    for (p, _) in fs_ {
        let Some(v) = fs::read_to_string(&p).ok().and_then(|t| serde_json::from_str::<Value>(&t).ok()) else { continue };
        let Some(at) = v["lastActivityAt"].as_i64().and_then(|t| Utc.timestamp_millis_opt(t).single()).filter(|t| *t >= since) else { continue };
        let name = format!("{}.jsonl", text(&v, "cliSessionId"));
        out.push(Thread { app: "Claude", id: s(&v, "sessionId"), title: s(&v, "title"), folder: s(&v, "cwd"), at, file: projects.iter().map(|d| d.join(&name)).find(|f| f.exists()), archived: v["isArchived"] == true });
    }
    // Codex：~/.codex/sessions/年/月/日/*.jsonl，第一行是会话信息，名字在 session_index.jsonl
    let names = codex_names();
    let mut fs_ = vec![];
    files_since(&home().join(".codex/sessions"), since, 3, &mut fs_);
    for (p, at) in fs_ {
        let Some(v) = head_tail(&p).into_iter().next().filter(|v| v["type"] == "session_meta") else { continue };
        let m = &v["payload"];
        // 脚本里 codex exec 跑的不是人聊的
        if !m["source"].is_string() || m["source"] == "exec" { continue }
        let id = s(m, "id");
        out.push(Thread { app: "ChatGPT", title: names.get(&id).cloned().unwrap_or_default(), id, folder: s(m, "cwd"), at, file: Some(p), archived: false });
    }
    out.retain(|t| safe_id(&t.id));
    out.sort_by_key(|t| std::cmp::Reverse(t.at));
    let mut seen = HashSet::new();
    out.retain(|t| seen.insert(t.id.clone()));
    out.truncate(30);
    out
}

fn safe_id(id: &str) -> bool {
    id.len() >= 8 && id.len() <= 80 && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// 一份 jsonl 的头尾：大的只读头 256KB、尾 512KB
fn head_tail(p: &Path) -> Vec<Value> {
    use std::io::{Read, Seek, SeekFrom};
    const HEAD: u64 = 256 << 10;
    const TAIL: u64 = 512 << 10;
    let Ok(mut f) = fs::File::open(p) else { return vec![] };
    let len = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut b = vec![];
    if len <= HEAD + TAIL {
        let _ = f.read_to_end(&mut b);
    } else {
        let _ = (&mut f).take(HEAD).read_to_end(&mut b);
        b.push(b'\n');
        let _ = f.seek(SeekFrom::Start(len - TAIL)).and_then(|_| f.read_to_end(&mut b));
    }
    String::from_utf8_lossy(&b).lines().filter_map(|l| serde_json::from_str(l).ok()).collect()
}

/// 一行里人或 AI 说的话；工具输出、系统塞的内容不算
fn said(v: &Value) -> Option<(bool, String)> {
    let m = match v["type"].as_str()? {
        "user" | "assistant" if v["isMeta"] != true => &v["message"],
        "response_item" if v["payload"]["type"] == "message" => &v["payload"],
        _ => return None,
    };
    let me = match m["role"].as_str()? { "user" => true, "assistant" => false, _ => return None };
    let t = match &m["content"] {
        Value::String(s) => s.clone(),
        Value::Array(a) => a.iter().filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join(" "),
        _ => return None,
    };
    let t = t.trim();
    (!t.is_empty() && !t.starts_with('<') && !t.starts_with("# AGENTS.md") && !t.starts_with("This session is being continued")).then(|| (me, short(&scrub(t), 300)))
}

pub(crate) fn short(s: &str, n: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() > n { s.chars().take(n).collect::<String>() + "…" } else { s }
}

/// 像密钥、口令的长串遮掉
pub(crate) fn scrub(s: &str) -> String {
    let re = Regex::new(r"(?i)\b(?:sk|ghp|gho|xox[a-z]|akia|ops)[-_][\w-]{8,}|[A-Za-z0-9_+/=-]{32,}|((?:password|passwd|token|secret|密码|口令|验证码)\s*[:：=]\s*)\S+").unwrap();
    re.replace_all(s, "$1***").into_owned()
}

fn thread_lines(ts: &[Thread]) -> String {
    if ts.is_empty() {
        return "没有".into();
    }
    ts.iter().map(|t| {
        let all: Vec<(bool, String)> = t.file.as_deref().map(head_tail).unwrap_or_default().iter().filter_map(said).collect();
        let pick: Vec<&(bool, String)> = if all.len() <= 6 { all.iter().collect() } else { all[..2].iter().chain(&all[all.len() - 4..]).collect() };
        let talk: String = pick.iter().map(|(me, s)| format!("\n    {}：{s}", if *me { "他" } else { "AI" })).collect();
        format!("- {} {}「{}」最后 {}{}，文件夹 {}{talk}", t.app, t.id, t.title, t.at.with_timezone(&Local).format("%m-%d %H:%M"), if t.archived { "，已归档" } else { "" }, t.folder)
    }).collect::<Vec<_>>().join("\n")
}

// ---------- 提示词 ----------

const STYLE: &str = "写法：全部用中文，说「你」。标题一句话把事说全，有动词；下面一句说为什么现在值得。用他自己的叫法（项目、人名、工具），不解释他知道的。句子完整、平实、用常用词。不夸、不说教、不用感叹号。只写材料里有的事，人名、数字、日期都不编。";

const DOCKET: &str = "你在替用户排今天的事：假设他今天休假，你接手他的工作，做什么、先后怎么排由你定，结果由你负责。
材料来自一个记录他电脑活动的 app：昨天的卡片（带经过）、前几天的日报、最近三天他和 AI 聊的事、以前排过的事和他的反应。像读同事的交接那样读：他想做成什么，哪件在半路，哪件在等他，他漏了什么。
先核对再排：前几天日报或 AI 会话里看得出已经做完、已经有别的会话在做的，不要排；会话标了「已归档」多半已经了结。最多 5 件，按对他最要紧的排，不够就少排，一件都不值得就给空数组。每一件都要有材料撑着。他划掉过的那类少排。游戏、消遣不排。

每件的字段：
- title：要做的动作，一句话说全
- detail：一两句，直接说事实：卡在哪、为什么是今天；不重复标题，也不提「早报、清单、会话、卡片」这些出处
- due：材料里写明了日期才填 yyyy-MM-dd，否则空字符串
- prompt：直接能发给 AI 的完整指令，用他的口吻写给一个能干的同事：要产出什么、需要知道的事实（人名、数字、限制）、做到什么样算完。不知道的写明让 AI 先去查，不要编。不要求它对外发消息、付款或删东西
- agent：AI 不用他就能做（调研、起草、写代码、分析）填 true；要他拍板、要他本人去谈或操作填 false
- thread：真正在做这件事的那个会话，照抄材料里的会话 id，接着聊能省去从头交代；只是列清单、排待办、顺带提到它的会话不算；没有就空字符串
- folder：另起会话时在哪个文件夹做最合适，照抄材料里的文件夹；拿不准就空字符串
- card：最能说明它的那张卡片的序号，没有填 -1
- why：依据哪张卡片、哪个会话，一句话，不给他看";

const READING: &str = "你在给用户写今天早报里的阅读和回顾，像一个看着他过完昨天的朋友，替他找几样他会高兴收到的东西。待办另有人写，不要提建议。
每一条先问：转给他这个链接，他会高兴，还是耸耸肩？耸肩就不要。一条平庸的就会让他以后都不看，宁可空着。先要有意思，再要有用，而且必须是真的。
不要：发给谁都行的泛泛之谈；凑数的盘点和搜索引擎垃圾文；把他昨天做的事复述一遍；要绕一圈才说得清跟他有什么关系的。优先一手来源、长文、论文、复盘、演讲和有锋芒的批评。中文和英文都行，看哪篇好。

搜索词只写公开的概念、产品和公司名；他的人名、客户、内部项目、账号、数字都不能进搜索词。
做法：从昨天的卡片里挑 2–4 条他真花了时间的线索（生活里的也算），同时搜；把候选打开读过，确认网址能开、内容真是你说的那样、看清发布日期，再写。网址照抄打开的那页，不要凭记忆写；选能直接读到全文的网页；只有摘要的论文页、要下载才能看的不给。各字段是纯文字，不要夹带引用标记或链接。
不重复：下面列出的网址不再推；14 天内推过的话题不再推，除非昨天真出了新事；7 天内推过的网站避开；同一份里每条的话题和网站都不同；他昨天已经打开过的页面不推。

reading（2–4 条，昨天事少就少给）：
- title：文章原标题
- source：网站或作者
- url
- hook：30 字以内，让他想点开，但必须诚实：先写谁（什么来头），再写他做了什么、说了什么；没有名人就用最有劲的数字或结论开头。不复述标题，不概括全文
- reason：一句「你昨天……」，把它和他昨天做的、问的、看的连起来，不概括文章
- minutes：大约读几分钟
- slug：话题，2–4 个小写英文词用连字符连起来
- image：页面上的配图网址，没看到就空字符串

news（0–2 条）：他那一行、他用的工具、他的对手，最近 48 小时出的真新闻（大事放宽到 7 天）；没有就空。字段 title（中文一句话）、source、url、published（yyyy-MM-dd）、slug、image。和 reading 不重复。

completed（1–4 条，没有就空）：昨天真做成的事，只用卡片里的，不用搜。同一件事合成一条，不写「你」，动词开头，20 字上下（「把 Red Pocket 手机卡激活了」）。看了、聊了、玩了不算。字段 title、project（没有就空字符串）、card（最能说明它的卡片序号）。";

fn schema(props: Value) -> Value {
    fn obj(props: Value) -> Value {
        let keys: Vec<String> = props.as_object().map(|m| m.keys().cloned().collect()).unwrap_or_default();
        json!({"type": "object", "properties": props, "required": keys, "additionalProperties": false})
    }
    let mut out = serde_json::Map::new();
    for (k, fields) in props.as_object().into_iter().flatten() {
        let item: serde_json::Map<String, Value> = fields.as_object().into_iter().flatten().map(|(f, t)| (f.clone(), json!({"type": t}))).collect();
        out.insert(k.clone(), json!({"type": "array", "items": obj(Value::Object(item))}));
    }
    obj(Value::Object(out))
}

// ---------- 链接 ----------

fn host(url: &str) -> Option<String> {
    let h = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"))?.split(['/', '?', '#']).next()?.to_lowercase();
    // 只认公网域名：带账号、端口、纯数字地址、本机名的都不去打开
    let tld = h.rsplit('.').next()?;
    if !h.contains('.') || h.contains(['@', ':', '[']) || tld.is_empty() || tld.chars().all(|c| c.is_ascii_digit()) || ["local", "internal", "lan", "localhost"].contains(&tld) {
        return None;
    }
    Some(h.strip_prefix("www.").unwrap_or(&h).to_string())
}

/// 同一篇只有一个写法：去掉 www、末尾的 /、跟踪参数
fn canon(url: &str) -> String {
    let Some(h) = host(url) else { return url.to_string() };
    let rest = url.splitn(4, '/').nth(3).unwrap_or("").split('#').next().unwrap_or("");
    let (path, q) = rest.split_once('?').unwrap_or((rest, ""));
    let mut q: Vec<&str> = q.split('&').filter(|p| { let k = p.split('=').next().unwrap_or(""); !k.is_empty() && !k.starts_with("utm_") && !["ref", "fbclid", "gclid", "source", "si"].contains(&k) }).collect();
    q.sort();
    format!("{h}/{}{}", path.trim_end_matches('/'), if q.is_empty() { String::new() } else { format!("?{}", q.join("&")) })
}

fn agent() -> ureq::Agent {
    beayy_sync::http_agent(ureq::Agent::config_builder()
        .tls_config(beayy_core::tls!())
        .timeout_global(Some(std::time::Duration::from_secs(15)))
        .http_status_as_error(false)
        .build())
}

/// 打开一页：（状态码，网页开头）。连不上是 0
fn open(url: &str) -> (u16, String) {
    match agent().get(url).header("User-Agent", UA).header("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8").call() {
        Ok(mut r) => (r.status().as_u16(), {
            use std::io::Read;
            let mut b = vec![];
            let _ = r.body_mut().as_reader().take(1 << 20).read_to_end(&mut b);
            String::from_utf8_lossy(&b).into_owned()
        }),
        Err(_) => (0, String::new()),
    }
}

/// 网页自己选的配图（og:image）
fn cover(html: &str) -> Option<String> {
    let tag = Regex::new(r#"(?is)<meta\s[^>]*(?:og:image|twitter:image)(?::(?:secure_)?url|:src)?["'][^>]*>"#).unwrap();
    let val = Regex::new(r#"(?is)content\s*=\s*["']([^"']+)["']"#).unwrap();
    let found = tag.find_iter(html).filter_map(|m| val.captures(m.as_str())).map(|c| c[1].replace("&amp;", "&")).find(|u| host(u).is_some());
    found
}

/// 存一张配图，缩到 900 点；太小的（图标）、不是图的不要
fn save_image(url: &str, to: &Path) -> Option<()> {
    use std::io::Read;
    host(url)?;
    let mut r = agent().get(url).header("User-Agent", UA).call().ok()?;
    if !r.status().is_success() || !r.headers().get("content-type")?.to_str().ok()?.starts_with("image/") {
        return None;
    }
    let mut b = vec![];
    r.body_mut().as_reader().take(8 << 20).read_to_end(&mut b).ok()?;
    if b.len() < 4096 {
        return None;
    }
    fs::write(to, &b).ok()?;
    #[cfg(target_os = "macos")]
    if !std::process::Command::new("/usr/bin/sips").args(["-Z", "900", "-s", "format", "jpeg"]).arg(to).arg("--out").arg(to).output().map(|o| o.status.success()).unwrap_or(false) {
        let _ = fs::remove_file(to);
        return None;
    }
    Some(())
}

/// 联网时模型爱在句尾夹引用「([a.com](https://…))」：去掉；标题末尾的句号也去掉
fn plain(x: &Value) -> Value {
    let cite = Regex::new(r"\s*[（(]?\[[^\]]*\]\(https?://[^)]*\)[)）]?").unwrap();
    let mut x = x.clone();
    for k in ["title", "hook", "reason", "source"] {
        if let Some(s) = x[k].as_str() {
            let s = cite.replace_all(s, "").trim().to_string();
            x[k] = json!(if k == "reason" { s.as_str() } else { s.trim_end_matches('。') });
        }
    }
    x
}

/// 推过的：网址 30 天、话题 14 天、网站 7 天
struct Seen {
    urls: HashSet<String>,
    slugs: HashSet<String>,
    hosts: HashSet<String>,
}

impl Seen {
    fn new(day: NaiveDate, hist: &[(NaiveDate, Value)]) -> Self {
        let mut s = Seen { urls: HashSet::new(), slugs: HashSet::new(), hosts: HashSet::new() };
        for (d, b) in hist {
            let age = (day - *d).num_days();
            for x in ["reading", "news"].iter().flat_map(|k| [&b[*k], &b["past"][*k]]).filter_map(Value::as_array).flatten() {
                s.urls.insert(canon(text(x, "url")));
                // 当天重写的：只挡同一篇，话题和网站不挡，不然昨天那几条线索就都用不了了
                if age > 0 && age <= 14 { s.slugs.insert(text(x, "slug").to_string()); }
                if age > 0 && age <= 7 { s.hosts.extend(host(text(x, "url"))); }
            }
        }
        s
    }

    /// 没推过就记下，返回 true
    fn take(&mut self, url: &str, slug: &str) -> bool {
        let Some(h) = host(url) else { return false };
        let many = PLATFORMS.iter().any(|p| h == *p || h.ends_with(&format!(".{p}")));
        if self.urls.contains(&canon(url)) || self.slugs.contains(slug) || (!many && self.hosts.contains(&h)) {
            return false;
        }
        self.urls.insert(canon(url));
        self.slugs.insert(slug.to_string());
        self.hosts.insert(h);
        true
    }
}

/// 逐条核实：重复的、打不开的去掉；有配图的存下来
fn check_links(items: &Value, max: usize, day: NaiveDate, seen: &mut Seen, opened: &HashSet<String>) -> Vec<Value> {
    let fresh: Vec<&Value> = items.as_array().into_iter().flatten().filter(|x| !text(x, "title").is_empty() && seen.take(text(x, "url"), text(x, "slug"))).collect();
    let out: Vec<Option<Value>> = std::thread::scope(|s| {
        let jobs: Vec<_> = fresh.into_iter().map(|x| s.spawn(move || {
            let url = text(x, "url");
            let (code, html) = open(url);
            // 有的网站拦程序（403、429）：模型刚打开过的算数
            if !(200..300).contains(&code) && !([0, 401, 403, 429, 503].contains(&code) && opened.contains(&canon(url))) {
                return None;
            }
            let mut x = plain(x);
            let name = format!("{:x}.jpg", canon(url).bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01b3)));
            let pic = cover(&html).into_iter().chain(Some(text(&x, "image").to_string())).any(|u| save_image(&u, &dir(day).join(&name)).is_some());
            x["image"] = json!(if pic { name.as_str() } else { "" });
            Some(x)
        })).collect();
        jobs.into_iter().map(|j| j.join().ok().flatten()).collect()
    });
    out.into_iter().flatten().take(max).collect()
}

// ---------- 写一份 ----------

/// 那张卡中间的一张画面，抄到早报旁边
fn card_shot(card: &Value, name: &str, day: NaiveDate) -> bool {
    let (Some(a), Some(z)) = (local(&card["start"]), local(&card["end"])) else { return false };
    let xs = crate::frames::get_frames(a.date_naive().to_string(), a.to_rfc3339(), z.to_rfc3339()).unwrap_or_default();
    xs.get(xs.len() / 2).is_some_and(|x| fs::copy(data_root().join("frames").join(a.date_naive().to_string()).join(text(x, "name")), dir(day).join(name)).is_ok())
}

pub fn generate(day: NaiveDate) -> Result<Value, String> {
    if RUNNING.swap(true, Ordering::SeqCst) {
        return Err("正在写".into());
    }
    let r = compose(day);
    RUNNING.store(false, Ordering::SeqCst);
    r
}

fn compose(day: NaiveDate) -> Result<Value, String> {
    let sm = beayy_summary::Summarizer::new(default_root());
    if !sm.can_search() {
        return Err("早报要联网搜索：到设置 → AI → 模型 里填自己的接口地址和密钥".into());
    }
    let (from, cards) = source(day).ok_or("最近一周没有记录")?;
    fs::create_dir_all(dir(day)).map_err(|e| e.to_string())?;
    let hist = history(day);
    let ts = threads(Utc::now() - Duration::days(3));
    let wd = |d: NaiveDate| format!("{d} 周{}", ["一", "二", "三", "四", "五", "六", "日"][d.weekday().num_days_from_monday() as usize]);
    let head = format!("今天是 {}。材料里说的「昨天」是 {}。\n\n", wd(day), wd(from));
    let docket_in = format!("{head}昨天的卡片：\n{}\n\n前几天的日报：\n{}\n\n最近三天和 AI 聊的：\n{}\n\n以前排过的：\n{}\n", card_lines(&cards, true), past_days(from), thread_lines(&ts), past_items(&hist, &["docket"]));
    let reading_in = format!("{head}昨天的卡片：\n{}\n\n推过的和他的反应：\n{}\n", card_lines(&cards, false), past_items(&hist, &["reading", "news"]));
    let docket_schema = schema(json!({"items": {"title": "string", "detail": "string", "due": "string", "prompt": "string", "agent": "boolean", "thread": "string", "folder": "string", "card": "integer", "why": "string"}}));
    let reading_schema = schema(json!({
        "reading": {"title": "string", "source": "string", "url": "string", "hook": "string", "reason": "string", "minutes": "integer", "slug": "string", "image": "string"},
        "news": {"title": "string", "source": "string", "url": "string", "published": "string", "slug": "string", "image": "string"},
        "completed": {"title": "string", "project": "string", "card": "integer"}}));
    let (docket, reading) = std::thread::scope(|s| {
        let a = s.spawn(|| sm.research("brief", MODEL, &format!("{DOCKET}\n\n{STYLE}"), &docket_in, &docket_schema, false));
        let b = sm.research("brief", MODEL, &format!("{READING}\n\n{STYLE}"), &reading_in, &reading_schema, true);
        (a.join().unwrap_or_else(|_| Err("早报没写成".into())), b)
    });
    // 一半成了就先给一半；两半都没成才算失败
    let error = docket.as_ref().err().or(reading.as_ref().err()).cloned();
    if docket.is_err() && reading.is_err() {
        return Err(error.unwrap_or_default());
    }
    let card_at = |x: &Value| x["card"].as_u64().and_then(|i| cards.get(i as usize));
    let docket: Vec<Value> = docket.map(|(v, _)| v).unwrap_or_default()["items"].as_array().into_iter().flatten().filter(|x| !text(x, "title").is_empty()).take(5).map(|x| {
        let t = ts.iter().find(|t| t.id == text(x, "thread"));
        json!({"title": text(x, "title"), "detail": text(x, "detail"), "due": parse(text(x, "due")).map(|d| d.to_string()).unwrap_or_default(), "prompt": text(x, "prompt"), "agent": x["agent"] == true, "why": text(x, "why"),
            "thread": t.map(|t| json!({"app": t.app, "id": t.id, "title": t.title})),
            "folder": ts.iter().map(|t| t.folder.as_str()).find(|f| !f.is_empty() && *f == text(x, "folder")).unwrap_or(""),
            "apps": card_at(x).map(|c| c["apps"].clone()).unwrap_or(json!([]))})
    }).collect();
    let (mut r, opened) = reading.unwrap_or_default();
    let opened: HashSet<String> = opened.iter().map(|u| canon(u)).collect();
    let mut seen = Seen::new(day, &hist);
    let reads = check_links(&r["reading"], 4, day, &mut seen, &opened);
    let news = check_links(&r["news"], 2, day, &mut seen, &opened);
    let completed: Vec<Value> = r["completed"].as_array_mut().map(std::mem::take).unwrap_or_default().into_iter().filter(|x| !text(x, "title").is_empty()).take(4).enumerate().map(|(i, x)| {
        let x = plain(&x);
        let c = card_at(&x);
        let name = format!("card-{i}.jpg");
        let pic = c.is_some_and(|c| card_shot(c, &name, day));
        json!({"title": text(&x, "title"), "project": text(&x, "project"), "activity": c.map(|c| text(c, "activity")).unwrap_or(""), "start": c.map(|c| c["start"].clone()), "apps": c.map(|c| c["apps"].clone()).unwrap_or(json!([])), "image": if pic { name.as_str() } else { "" }})
    }).collect();

    let at = Utc::now().timestamp();
    let mut out = json!({"day": day.to_string(), "source_day": from.to_string(), "at": Utc::now().to_rfc3339(), "error": error, "marks": {}, "prompts": {}, "shown": false});
    for (k, xs) in [("docket", docket), ("reading", reads), ("news", news), ("completed", completed)] {
        out[k] = xs.into_iter().enumerate().map(|(i, mut x)| { x["id"] = json!(format!("{k}-{at}-{i}")); x }).collect();
    }
    let _g = FILE.lock().unwrap_or_else(|e| e.into_inner());
    // 当天重写：上一版的条目和反应留在 past，免得再推一遍
    if let Some(old) = read(day) {
        for k in ["docket", "reading", "news"] {
            out["past"][k] = old["past"][k].as_array().into_iter().flatten().chain(old[k].as_array().into_iter().flatten()).cloned().collect();
        }
        out["marks"] = old["marks"].clone();
        out["shown"] = json!(true);
    }
    write(day, &out)?;
    Ok(out)
}

// ---------- 页面用的命令 ----------

/// 某天的早报；没有返回 {busy, ready}：busy＝正在写，ready＝能写
#[tauri::command(async)]
pub fn get_brief(date: String) -> Result<Value, String> {
    let mut v = read(parse(&date)?).unwrap_or_else(|| json!({"ready": beayy_summary::Summarizer::new(default_root()).can_search()}));
    v["busy"] = json!(RUNNING.load(Ordering::SeqCst));
    if let Some(m) = v.as_object_mut() { m.remove("past"); }
    Ok(v)
}

#[tauri::command]
pub async fn generate_brief(date: String) -> Result<Value, String> {
    let d = parse(&date)?;
    tauri::async_runtime::spawn_blocking(move || generate(d)).await.map_err(|e| e.to_string())?
}

#[tauri::command(async)]
pub fn brief_image(date: String, name: String) -> Result<String, String> {
    if !name.ends_with(".jpg") || !name[..name.len() - 4].chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
        return Err("没有这张".into());
    }
    let b = fs::read(dir(parse(&date)?).join(name)).map_err(|e| e.to_string())?;
    let kind = if b.starts_with(b"\x89PNG") { "png" } else if b.starts_with(b"RIFF") { "webp" } else { "jpeg" };
    Ok(format!("data:image/{kind};base64,{}", crate::icons::base64(&b)))
}

/// 记一下他怎么对待一条：mark＝opened、dismissed、done、handed，空＝撤回；prompt＝改过的指令。id 空＝整份看过了
#[tauri::command(async)]
pub fn mark_brief(date: String, id: String, mark: Option<String>, prompt: Option<String>) -> Result<(), String> {
    let d = parse(&date)?;
    let _g = FILE.lock().unwrap_or_else(|e| e.into_inner());
    let mut v = read(d).ok_or("没有这份早报")?;
    if id.is_empty() {
        v["shown"] = json!(true);
    }
    if let Some(m) = mark.filter(|_| !id.is_empty()) {
        if !["", "opened", "dismissed", "done", "handed"].contains(&m.as_str()) {
            return Err("没有这种标记".into());
        }
        v["marks"][&id] = if m.is_empty() { Value::Null } else { json!(m) };
    }
    if let Some(p) = prompt {
        v["prompts"][&id] = json!(p);
    }
    write(d, &v)
}

/// 用浏览器打开一条阅读或新闻，记下点开过
#[tauri::command(async)]
pub fn brief_open(date: String, id: String) -> Result<(), String> {
    let v = read(parse(&date)?).ok_or("没有这份早报")?;
    let url = ["reading", "news"].iter().filter_map(|k| v[*k].as_array()).flatten().find(|x| x["id"] == id.as_str()).map(|x| text(x, "url").to_string()).filter(|u| host(u).is_some()).ok_or("没有这条")?;
    open_link(&url)?;
    mark_brief(date, id, Some("opened".into()), None)
}

fn quote(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// 会话的链接；编号不像样的不给
pub(crate) fn thread_link(app: &str, id: &str) -> Option<String> {
    safe_id(id).then(|| if app == "Claude" { format!("claude://code/continue?session={}", quote(id)) } else { format!("codex://threads/{id}") })
}

/// 打开哪里：接着聊的回到那个会话，新的开一个 ChatGPT 会话。ChatGPT 的链接能带上指令；Claude 的不能，靠剪贴板
fn handoff_link(item: &Value, prompt: &str) -> (&'static str, String) {
    let id = text(&item["thread"], "id");
    match (text(&item["thread"], "app"), thread_link(text(&item["thread"], "app"), id)) {
        ("Claude", Some(u)) => ("Claude", u),
        ("ChatGPT", Some(u)) => ("ChatGPT", format!("{u}?prompt={}", quote(prompt))),
        _ => {
            let f = text(item, "folder");
            ("ChatGPT", format!("codex://threads/new?prompt={}{}", quote(prompt), if f.is_empty() { String::new() } else { format!("&path={}", quote(f)) }))
        }
    }
}

/// 把一件事交给 AI：打开对应的会话，指令同时放进剪贴板；不替他按发送
#[tauri::command(async)]
pub fn brief_handoff(date: String, id: String) -> Result<Value, String> {
    let d = parse(&date)?;
    let v = read(d).ok_or("没有这份早报")?;
    let item = v["docket"].as_array().into_iter().flatten().find(|x| x["id"] == id.as_str()).ok_or("没有这件事")?;
    let prompt = v["prompts"][&id].as_str().unwrap_or(text(item, "prompt"));
    let (app, link) = handoff_link(item, prompt);
    #[cfg(target_os = "macos")]
    {
        use std::io::Write;
        let mut c = std::process::Command::new("/usr/bin/pbcopy").env("LC_CTYPE", "UTF-8").stdin(std::process::Stdio::piped()).spawn().map_err(|e| e.to_string())?;
        c.stdin.take().ok_or("剪贴板用不了")?.write_all(prompt.as_bytes()).map_err(|e| e.to_string())?;
        let _ = c.wait();
    }
    // 别的系统上，指令由网页先放进剪贴板
    if !open_link(&link).unwrap_or(false) {
        return Err(format!("打不开 {app}，指令已复制"));
    }
    mark_brief(date, id, Some("handed".into()), None)?;
    Ok(json!({"app": app}))
}

/// 每天早上 HOUR 点以后写一份；没写成隔 30 分钟再试，一天最多 4 次
pub fn start(paused: Arc<AtomicBool>) {
    std::thread::spawn(move || {
        let (mut on, mut tries, mut next) = (NaiveDate::MIN, 0, Utc::now() + Duration::minutes(3));
        loop {
            std::thread::sleep(std::time::Duration::from_secs(60));
            let now = Local::now();
            let day = now.date_naive();
            if day != on {
                (on, tries) = (day, 0);
            }
            if now.hour() < HOUR || tries >= 4 || Utc::now() < next || paused.load(Ordering::Relaxed) || read(day).is_some() || !beayy_summary::Summarizer::new(default_root()).can_search() {
                continue;
            }
            tries += 1;
            next = Utc::now() + Duration::minutes(30);
            if let Err(e) = generate(day) {
                eprintln!("早报：{e}");
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_judged_by_what_they_point_to() {
        assert_eq!(canon("https://www.a.com/x/?utm_source=q&id=2#top"), canon("http://a.com/x?id=2"));
        for bad in ["https://127.0.0.1/x", "https://localhost/x", "https://u@a.com/x", "https://a.com:8080/", "file:///etc/passwd", "https://nas.local/"] {
            assert!(host(bad).is_none(), "{bad}");
        }
        assert_eq!(cover(r#"<meta content="https://i.a.com/1.png?a=1&amp;b=2" property="og:image">"#).as_deref(), Some("https://i.a.com/1.png?a=1&b=2"));
    }

    #[test]
    fn citations_are_stripped() {
        let x = plain(&json!({"title": "停了测试。 ([axios.com](https://www.axios.com/a))", "reason": "你昨天看了。"}));
        assert_eq!((text(&x, "title"), text(&x, "reason")), ("停了测试", "你昨天看了。"));
    }

    #[test]
    fn nothing_is_recommended_twice() {
        let day = NaiveDate::from_ymd_opt(2026, 3, 20).unwrap();
        let b = |url: &str, slug: &str| json!({"reading": [{"url": url, "slug": slug}]});
        let hist = [(day, b("https://z.com/today", "today")), (day - Duration::days(3), b("https://a.com/1", "one")), (day - Duration::days(10), b("https://b.com/1", "two")), (day - Duration::days(20), b("https://c.com/1", "three"))];
        let mut s = Seen::new(day, &hist);
        assert!(!s.take("https://a.com/9", "new"), "同一网站 7 天");
        assert!(!s.take("https://d.com/9", "two"), "同一话题 14 天");
        assert!(!s.take("https://www.c.com/1/", "new"), "同一篇 30 天");
        assert!(!s.take("https://z.com/today", "new"), "当天上一版的那篇");
        assert!(s.take("https://z.com/other", "today"));
        assert!(s.take("https://b.com/2", "four") && !s.take("https://b.com/3", "five"), "同一份里网站不重复");
        assert!(s.take("https://github.com/a/b", "six") && s.take("https://github.com/c/d", "seven"));
    }

    #[test]
    fn handoff_goes_back_to_its_thread() {
        assert_eq!(handoff_link(&json!({"thread": null}), "写 a&b").1, "codex://threads/new?prompt=%E5%86%99%20a%26b");
        assert_eq!(handoff_link(&json!({"thread": {"app": "Claude", "id": "local_12345678"}}), "x").1, "claude://code/continue?session=local_12345678");
        assert_eq!(handoff_link(&json!({"thread": {"app": "Claude", "id": "a/../b?c=1"}}), "x").0, "ChatGPT");
    }

    #[test]
    fn secrets_and_tool_output_stay_out() {
        assert_eq!(scrub("用 sk-abcdefgh12345 登录，密码：hunter2"), "用 *** 登录，密码：***");
        assert!(said(&json!({"type": "user", "message": {"role": "user", "content": [{"type": "tool_result", "content": "x"}]}})).is_none());
        assert_eq!(said(&json!({"type": "response_item", "payload": {"type": "message", "role": "user", "content": [{"text": "改一下"}]}})), Some((true, "改一下".into())));
    }
}
