//! 智能体页：某天每个 Claude Code、Codex 会话什么时候在干活、什么时候停下来等你、花了多少。
//! 只读本机的会话记录（~/.claude/projects、~/.codex/sessions），不改、不联网。
//! 记录一天能有几百 MB：只开当天动过的文件，逐行读，时间不在当天的行不解析；大文件先折半找到当天从哪里开始。
//! 今天的结果按文件记在内存里，文件变长了从上次读到的地方接着读；过去的日子算一次存盘（Beayy/daily/agents_日期.json）。

use beayy_core::default_root;
use chrono::{DateTime, Local, NaiveDate, SecondsFormat, TimeZone, Utc};
use regex::Regex;
use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, Mutex};

/// 算法改了就加一，存盘的旧结果作废
const VERSION: u64 = 4;
const SEC: i64 = 1000;
const MIN: i64 = 60 * SEC;
/// 等你最长算这么久，再久是你不在
const WAIT_MAX: i64 = 60 * MIN;
/// 一轮里这么久没动静，是电脑睡了或程序退了，中间不算在干
const QUIET: i64 = 60 * MIN;
/// 相邻不到这么久的并成一段
const JOIN: i64 = MIN;
/// 这么久内有动静算正在干；工具还没返回的放宽到 PENDING（一条命令最长跑 10 分钟）
const LIVE: i64 = 3 * MIN;
const PENDING: i64 = 10 * MIN;
/// 往前多读一点：零点时正在干还是在等，要看前一天的尾巴。往后多读的够看到等你等到几点
const BEFORE: i64 = 2 * WAIT_MAX;
/// 比这大的文件先折半找起点
const BIG: u64 = 8 << 20;
/// 目录、会话信息、派它来的那句在头这么多行里
const HEAD: u32 = 40;
/// 桌面版还没起名时的占位
const UNNAMED: [&str; 2] = ["Local session (from a", "Remote Control session"];

type Span = (i64, i64);

// ---------- 一件事 ----------

#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    /// 你说话，开新的一轮。上一轮没写结束也算结束了：有的会话用一个工具收尾，不写 end_turn
    Human,
    /// 它还在干，你插了一句
    Steer,
    /// 你答了它问的（选项、计划）
    Answer,
    /// 不是你开的新一轮：后台任务完成、别的会话传话、定时
    Start,
    /// 塞进来的提醒，本身不算动静
    Nudge,
    /// 它在动
    Act,
    /// 它在等工具返回
    Call,
    /// 这轮结束，或者停下来问你
    End,
    /// 收尾的检查跑完：还没记结束的就此结束，本身不算动静
    Done,
}

#[derive(Clone, Copy)]
struct Ev {
    t: i64,
    kind: Kind,
    /// 这一行的编号：分叉出来的会话会把原来的整段抄过去，靠它去重。0＝没有
    id: u64,
}

/// 一次请求用的 token
#[derive(Clone, Copy, Default)]
struct Use {
    t: i64,
    model: usize,
    input: u64,
    write: u64,
    write_1h: u64,
    read: u64,
    output: u64,
    fast: bool,
}

impl Use {
    fn total(&self) -> u64 {
        self.input + self.write + self.read + self.output
    }
}

/// 看哪一段：from–to 是当天，lo–hi 是要读的（两头多读一点）
#[derive(Clone)]
struct Window {
    from: i64,
    to: i64,
    lo: i64,
    hi: i64,
    lo_s: String,
    hi_s: String,
}

fn midnight(d: NaiveDate) -> i64 {
    let t = d.and_hms_opt(0, 0, 0).unwrap();
    Local.from_local_datetime(&t).earliest().map(|x| x.timestamp_millis()).unwrap_or_else(|| Utc.from_utc_datetime(&t).timestamp_millis())
}

impl Window {
    fn new(date: NaiveDate) -> Self {
        let (from, to) = (midnight(date), midnight(date.succ_opt().unwrap_or(date)));
        let (lo, hi) = (from - BEFORE, to + WAIT_MAX);
        let s = |t: i64| Utc.timestamp_millis_opt(t).unwrap().format("%Y-%m-%dT%H:%M:%S").to_string();
        Window { from, to, lo, hi, lo_s: s(lo), hi_s: s(hi) }
    }

    /// 时间文本（UTC）在不在要读的范围里：两种记录都是 `2026-01-01T00:00:00.000Z`，直接比字
    fn has(&self, ts: &[u8]) -> bool {
        ts.len() >= 19 && &ts[..19] >= self.lo_s.as_bytes() && &ts[..19] < self.hi_s.as_bytes()
    }
}

// ---------- 一个文件 ----------

#[derive(Default, Clone)]
struct Log {
    codex: bool,
    /// 子智能体：主会话的 id
    parent: Option<String>,
    id: String,
    /// 文件建立的时间：分叉的会话里，先建的是原件
    born: i64,
    cwd: String,
    title: String,
    named: bool,
    /// 别的会话派它来时交代的第一句；没有名字的会话用它
    task: String,
    lines: u32,
    /// 脚本里跑的，不是人聊的
    script: bool,
    /// 真有人在里面说过话
    human: bool,
    evs: Vec<Ev>,
    /// 旧版把子智能体写在同一个文件里
    side: Vec<Ev>,
    asks: Vec<(i64, u64, String)>,
    last: Option<(i64, String)>,
    models: Vec<String>,
    uses: HashMap<u64, Use>,
    /// 还没答的提问
    asking: HashSet<String>,
    // Codex：上一次的累计用量、现在的型号、是不是加急、分叉时抄来的历史还没抄完
    total: Option<Tokens>,
    model: usize,
    fast: bool,
    replay: Option<i64>,
    // 读到哪了
    offset: u64,
    mark: Vec<u8>,
    done: bool,
}

fn hash(s: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish().max(1)
}

fn millis(s: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(s).ok().map(|t| t.timestamp_millis())
}

/// 先截一刀再存：一句话可能是一整篇
fn cut(s: &str) -> String {
    s.chars().take(2000).collect()
}

/// 正文：一句话，或者一串块（字、工具、工具结果）。工具结果动辄几 MB，只看是谁的，不留
#[derive(Default)]
struct Body {
    text: String,
    tools: Vec<(String, String)>,
    results: Vec<String>,
}

#[derive(Deserialize)]
struct Block {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    tool_use_id: Option<String>,
}

impl<'de> Deserialize<'de> for Body {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V;
        impl<'de> Visitor<'de> for V {
            type Value = Body;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("正文")
            }
            fn visit_str<E: de::Error>(self, s: &str) -> Result<Body, E> {
                Ok(Body { text: s.to_string(), ..Default::default() })
            }
            fn visit_unit<E: de::Error>(self) -> Result<Body, E> {
                Ok(Body::default())
            }
            fn visit_map<A: MapAccess<'de>>(self, mut m: A) -> Result<Body, A::Error> {
                while m.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
                Ok(Body::default())
            }
            fn visit_seq<A: SeqAccess<'de>>(self, mut s: A) -> Result<Body, A::Error> {
                let mut b = Body::default();
                while let Some(x) = s.next_element::<Block>()? {
                    if x.kind == "tool_result" {
                        b.results.push(x.tool_use_id.unwrap_or_default());
                    } else if let Some(n) = x.name.filter(|_| x.kind == "tool_use") {
                        b.tools.push((n, x.id.unwrap_or_default()));
                    } else if let Some(t) = x.text {
                        if !b.text.is_empty() {
                            b.text.push('\n');
                        }
                        b.text += &t;
                    }
                }
                Ok(b)
            }
        }
        d.deserialize_any(V)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClaudeLine {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    timestamp: Option<String>,
    #[serde(default)]
    uuid: Option<String>,
    #[serde(default)]
    subtype: Option<String>,
    #[serde(default)]
    is_meta: Option<bool>,
    #[serde(default)]
    is_sidechain: Option<bool>,
    #[serde(default)]
    is_compact_summary: Option<bool>,
    #[serde(default)]
    is_api_error_message: Option<bool>,
    #[serde(default)]
    origin: Option<Origin>,
    #[serde(default)]
    turn_origin: Option<String>,
    #[serde(default)]
    entrypoint: Option<String>,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    message: Option<ClaudeMessage>,
    #[serde(default)]
    attachment: Option<Queued>,
}

#[derive(Deserialize)]
struct Origin {
    #[serde(default)]
    kind: String,
}

#[derive(Deserialize)]
struct ClaudeMessage {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    stop_reason: Option<String>,
    #[serde(default)]
    usage: Option<ClaudeUsage>,
    #[serde(default)]
    content: Body,
}

#[derive(Deserialize)]
struct ClaudeUsage {
    #[serde(default)]
    input_tokens: Option<u64>,
    #[serde(default)]
    output_tokens: Option<u64>,
    #[serde(default)]
    cache_creation_input_tokens: Option<u64>,
    #[serde(default)]
    cache_read_input_tokens: Option<u64>,
    #[serde(default)]
    cache_creation: Option<CacheWrite>,
    #[serde(default)]
    speed: Option<String>,
}

#[derive(Deserialize)]
struct CacheWrite {
    #[serde(default)]
    ephemeral_1h_input_tokens: Option<u64>,
}

/// 它干活时你插的话，排队等它看到才进来
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Queued {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    hook_event: Option<String>,
    #[serde(default)]
    command_mode: Option<String>,
    #[serde(default)]
    is_meta: Option<bool>,
    #[serde(default)]
    origin: Option<Origin>,
    #[serde(default)]
    prompt: Body,
}

#[derive(Deserialize)]
struct CodexLine {
    timestamp: String,
    #[serde(rename = "type")]
    kind: String,
    payload: CodexPayload,
}

#[derive(Deserialize)]
struct CodexPayload {
    #[serde(default, rename = "type")]
    kind: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    parent_thread_id: Option<String>,
    #[serde(default)]
    forked_from_id: Option<String>,
    #[serde(default)]
    originator: Option<String>,
    #[serde(default)]
    source: Option<Value>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    call_id: Option<String>,
    #[serde(default)]
    message: Option<Body>,
    #[serde(default)]
    content: Option<Body>,
    #[serde(default)]
    item: Option<CodexItem>,
    #[serde(default)]
    info: Option<CodexInfo>,
    #[serde(default)]
    thread_settings: Option<CodexSettings>,
}

#[derive(Deserialize)]
struct CodexItem {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    content: Option<Body>,
}

#[derive(Deserialize)]
struct CodexSettings {
    #[serde(default)]
    service_tier: Option<String>,
}

#[derive(Deserialize)]
struct CodexInfo {
    #[serde(default)]
    total_token_usage: Option<Tokens>,
    #[serde(default)]
    last_token_usage: Option<Tokens>,
}

#[derive(Deserialize, Clone, Copy, PartialEq, Default)]
#[serde(default)]
struct Tokens {
    input_tokens: u64,
    cached_input_tokens: u64,
    cache_write_input_tokens: u64,
    output_tokens: u64,
}

impl Tokens {
    fn minus(self, o: Tokens) -> Tokens {
        Tokens {
            input_tokens: self.input_tokens.saturating_sub(o.input_tokens),
            cached_input_tokens: self.cached_input_tokens.saturating_sub(o.cached_input_tokens),
            cache_write_input_tokens: self.cache_write_input_tokens.saturating_sub(o.cache_write_input_tokens),
            output_tokens: self.output_tokens.saturating_sub(o.output_tokens),
        }
    }
}

/// 从一句「用户消息」里取出人说的话。信封（频道唤醒）里只认人发的那条；整句都是系统塞的返回 None
fn plain(text: &str) -> Option<String> {
    static MESSAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<message\b([^>]*)>(.*?)</message>").unwrap());
    static BLOCKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<system-reminder>.*?</system-reminder>|<system-note>.*?</system-note>|<ide_[a-z_]+>.*?</ide_[a-z_]+>|<command-message>.*?</command-message>|<attachment\b.*?</attachment>").unwrap());
    static TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"</?[A-Za-z][\w-]*(?:\s[^<>]*)?/?>"#).unwrap());
    let mut t = text.trim();
    let inner: String;
    if t.contains("<wake") && t.contains("<message") {
        let said: Vec<&str> = MESSAGE.captures_iter(t).filter(|c| c[1].contains(r#"trigger="true""#) && c[1].contains(r#"from="human""#)).map(|c| c.get(2).unwrap().as_str()).collect();
        if said.is_empty() {
            return None;
        }
        inner = said.join("\n");
        t = &inner;
    } else if ["<local-command-", "<bash-stdout", "<bash-stderr", "<task-notification", "<relay", "<scheduled-task", "<project_claude_message", "<environment_context", "<user_instructions", "<heartbeat"].iter().any(|p| t.starts_with(p))
        || ["This session is being continued", "Caveat: The messages below", "# AGENTS.md instructions"].iter().any(|p| t.starts_with(p))
    {
        return None;
    }
    // Codex 桌面版把附件列在前面，话在这行后面
    if let Some((_, x)) = t.split_once("## My request for Codex:") {
        t = x;
    }
    let t = BLOCKS.replace_all(t, " ");
    let t = TAG.replace_all(&t, " ");
    let t = t.trim();
    // 只发了图也是说话
    (!t.is_empty() || !text.trim_start().starts_with("<system-reminder")).then(|| cut(t))
}

/// 找 `"key":"值"` 的值
fn field(line: &[u8], re: &regex::bytes::Regex) -> Option<String> {
    let v = re.captures(line)?.get(1)?.as_bytes();
    serde_json::from_str(&format!("\"{}\"", std::str::from_utf8(v).ok()?)).ok()
}

static CWD: LazyLock<regex::bytes::Regex> = LazyLock::new(|| regex::bytes::Regex::new(r#""cwd":"((?:[^"\\]|\\.)*)""#).unwrap());
static TITLE: LazyLock<regex::bytes::Regex> = LazyLock::new(|| regex::bytes::Regex::new(r#""(?:ai|custom)Title":"((?:[^"\\]|\\.)*)""#).unwrap());
static NOTE: LazyLock<regex::bytes::Regex> = LazyLock::new(|| regex::bytes::Regex::new(r#"<relay\b[^>]*>(?:[^"\\]|\\.)*?<note>((?:[^"\\]|\\.){0,400})"#).unwrap());
static STAMP: LazyLock<regex::bytes::Regex> = LazyLock::new(|| regex::bytes::Regex::new(r#""timestamp":""#).unwrap());

impl Log {
    fn model_of(&mut self, name: &str) -> usize {
        self.models.iter().position(|m| m == name).unwrap_or_else(|| {
            self.models.push(name.to_string());
            self.models.len() - 1
        })
    }

    fn push(&mut self, t: i64, kind: Kind, id: u64) {
        self.evs.push(Ev { t, kind, id });
    }

    fn say(&mut self, t: i64, id: u64, text: String, kind: Kind) {
        self.push(t, kind, id);
        if self.parent.is_none() {
            self.asks.push((t, id, text));
        }
    }

    fn spoke(&mut self, t: i64, text: &str, w: &Window) {
        if t >= w.from && t < w.to && !text.trim().is_empty() && self.last.as_ref().map_or(true, |l| l.0 <= t) {
            self.last = Some((t, cut(text)));
        }
    }

    fn line(&mut self, line: &[u8], w: &Window) {
        if self.codex {
            self.codex_line(line, w);
        } else {
            self.claude_line(line, w);
        }
    }

    fn claude_line(&mut self, line: &[u8], w: &Window) {
        // 会话名没有时间，反复写，后写的算；自己起的名压过它起的
        if line.len() < 4096 && (line.starts_with(br#"{"type":"ai-title""#) || line.starts_with(br#"{"type":"custom-title""#)) {
            let own = line.starts_with(br#"{"type":"custom"#);
            if let Some(t) = field(line, &TITLE).filter(|t| !t.is_empty() && !UNNAMED.iter().any(|u| t.starts_with(u)) && (own || !self.named)) {
                (self.title, self.named) = (t, own);
            }
            return;
        }
        if self.cwd.is_empty() {
            self.cwd = field(line, &CWD).unwrap_or_default();
        }
        // 派它来的那句在最前面
        self.lines += 1;
        if self.task.is_empty() && self.lines < HEAD {
            self.task = field(line, &NOTE).and_then(|n| Some(n.trim().lines().next()?.trim_start_matches("任务：").to_string())).unwrap_or_default();
        }
        if !STAMP.find_iter(line).any(|m| w.has(&line[m.end()..])) {
            return;
        }
        let Ok(l) = serde_json::from_slice::<ClaudeLine>(line) else { return };
        let Some(t) = l.timestamp.as_deref().and_then(millis) else { return };
        // 过了要读的范围：记录按时间往后写，再往后不用读了（留 10 分钟的余地，几条元数据会错开几秒）
        if t < w.lo || t >= w.hi {
            return;
        }
        if l.entrypoint.as_deref().is_some_and(|e| e.starts_with("sdk")) || l.turn_origin.as_deref() == Some("sdk") {
            self.script = true;
        }
        // 旧版的子智能体是项目目录下单独的 agent-*.jsonl，主会话写在行里
        if self.parent.as_deref() == Some("") {
            self.parent = l.session_id.clone();
        }
        let id = l.uuid.as_deref().map_or(0, hash);
        let side = l.is_sidechain == Some(true) && self.parent.is_none();
        let main = if side { Some(std::mem::take(&mut self.evs)) } else { None };
        let asks = self.asks.len();
        self.claude_event(l, t, id, side, w);
        if let Some(main) = main {
            let new = std::mem::replace(&mut self.evs, main);
            self.side.extend(new);
            // 那是它在派活，不是你说的
            self.asks.truncate(asks);
        }
    }

    fn claude_event(&mut self, l: ClaudeLine, t: i64, id: u64, side: bool, w: &Window) {
        match l.kind.as_str() {
            "assistant" => {
                let Some(m) = l.message else { return };
                if let (Some(u), Some(mid), Some(model)) = (m.usage, m.id, m.model.filter(|m| m != "<synthetic>")) {
                    let model = self.model_of(&model);
                    let write = u.cache_creation_input_tokens.unwrap_or(0);
                    let x = Use {
                        t,
                        model,
                        input: u.input_tokens.unwrap_or(0),
                        write,
                        write_1h: u.cache_creation.and_then(|c| c.ephemeral_1h_input_tokens).unwrap_or(0).min(write),
                        read: u.cache_read_input_tokens.unwrap_or(0),
                        output: u.output_tokens.unwrap_or(0),
                        fast: u.speed.as_deref() == Some("fast"),
                    };
                    // 一次请求按块写成几行，每行都带用量：同一个 id 只算最大的那行
                    let e = self.uses.entry(hash(&mid)).or_insert(x);
                    if x.total() > e.total() {
                        *e = x;
                    }
                }
                if !side && self.parent.is_none() {
                    self.spoke(t, &m.content.text, w);
                }
                let ask: Vec<String> = m.content.tools.iter().filter(|x| x.0 == "AskUserQuestion" || x.0 == "ExitPlanMode").map(|x| x.1.clone()).collect();
                let kind = if !ask.is_empty() || l.is_api_error_message == Some(true) {
                    Kind::End
                } else {
                    match m.stop_reason.as_deref() {
                        Some("tool_use" | "pause_turn") => if m.content.tools.is_empty() { Kind::Act } else { Kind::Call },
                        Some(_) => Kind::End,
                        None if !m.content.tools.is_empty() => Kind::Call,
                        None => Kind::Act,
                    }
                };
                self.asking.extend(ask);
                self.push(t, kind, id);
            }
            "user" => {
                let Some(m) = l.message else { return };
                // 压缩上下文时写的摘要
                if l.is_compact_summary == Some(true) {
                    return;
                }
                if !m.content.results.is_empty() {
                    let answer = m.content.results.iter().any(|r| self.asking.remove(r));
                    return self.push(t, if answer { Kind::Answer } else { Kind::Act }, id);
                }
                if m.content.text.starts_with("[Request interrupted") {
                    return self.push(t, Kind::End, id);
                }
                let by = l.origin.map(|o| o.kind).or(l.turn_origin);
                self.heard(t, id, &m.content.text, by.as_deref(), l.is_meta == Some(true), false);
            }
            "attachment" => {
                let Some(q) = l.attachment else { return };
                // 收尾的检查跑完了，这轮就结束了
                if q.kind.starts_with("hook_") && q.hook_event.as_deref() == Some("Stop") {
                    return self.push(t, Kind::Done, id);
                }
                if q.kind != "queued_command" {
                    return;
                }
                let by = q.origin.map(|o| o.kind);
                if by.is_none() && q.command_mode.as_deref() != Some("prompt") {
                    return;
                }
                self.heard(t, id, &q.prompt.text, by.as_deref(), q.is_meta == Some(true), true);
            }
            "system" if l.subtype.as_deref() == Some("turn_duration") => self.push(t, Kind::End, id),
            _ => {}
        }
    }

    /// 送进来的一句话：是人说的，还是系统、别的会话塞的
    fn heard(&mut self, t: i64, id: u64, text: &str, by: Option<&str>, meta: bool, queued: bool) {
        // 命令的回显不会让它动起来
        if text.starts_with("<local-command-") || text.starts_with("<bash-std") {
            return;
        }
        let said = if meta || by.is_some_and(|b| b != "human") { None } else { plain(text) };
        match said {
            Some(s) => {
                self.human |= by == Some("human");
                self.say(t, id, s, if queued { Kind::Steer } else { Kind::Human })
            }
            None => self.push(t, if meta || queued { Kind::Nudge } else { Kind::Start }, id),
        }
    }

    fn codex_line(&mut self, line: &[u8], w: &Window) {
        // 一行开头就是 {"timestamp":"…","type":"…"，看头 200 个字节就知道是什么
        let head = &line[..line.len().min(240)];
        let is = |k: &str| memfind(head, format!("\"{k}\"").as_bytes());
        let meta = is("session_meta");
        let Some(ts) = head.strip_prefix(br#"{"timestamp":""#) else { return };
        if !meta && !w.has(ts) {
            return;
        }
        // 工具输出又大又多，只要时间
        if !meta && self.replay.is_none() && (is("custom_tool_call_output") || is("function_call_output") && self.asking.is_empty()) {
            if let Some(t) = ts.iter().position(|b| *b == b'"').and_then(|n| std::str::from_utf8(&ts[..n]).ok()).and_then(millis) {
                self.push(t, Kind::Act, 0);
            }
            return;
        }
        let Ok(l) = serde_json::from_slice::<CodexLine>(line) else { return };
        let (Some(t), p) = (millis(&l.timestamp), l.payload) else { return };
        if l.kind == "session_meta" {
            // 分叉的文件里还抄着原会话的那一条，只认第一条
            if self.id.is_empty() {
                self.id = p.id.unwrap_or_default();
                self.cwd = p.cwd.unwrap_or_default();
                self.script = p.originator.as_deref() == Some("codex_exec") || p.source.as_ref().is_some_and(|s| s == "exec");
                let up = p.source.as_ref().and_then(|s| s["subagent"]["thread_spawn"]["parent_thread_id"].as_str().map(str::to_string)).or(p.parent_thread_id);
                if up.is_some() || p.source.as_ref().is_some_and(Value::is_object) {
                    self.parent = p.session_id.filter(|s| *s != self.id).or(up).or(Some(String::new()));
                }
                if self.parent.is_some() || p.forked_from_id.is_some() {
                    self.replay = Some(t);
                }
            }
            return;
        }
        // 分叉时把原会话的历史在一瞬间重写一遍，隔开一秒以上才是自己的
        if let Some(r) = self.replay {
            if t - r <= SEC {
                self.replay = Some(t);
                if let Some(m) = p.model.filter(|_| l.kind == "turn_context") {
                    self.model = self.model_of(&m) + 1;
                }
                return;
            }
            self.replay = None;
        }
        let sub = p.kind.as_deref().unwrap_or("");
        match (l.kind.as_str(), sub) {
            ("turn_context" | "token_usage_record", _) => {
                if let Some(m) = p.model {
                    self.model = self.model_of(&m) + 1;
                }
            }
            ("event_msg", "thread_settings_applied") => {
                if let Some(s) = p.thread_settings.and_then(|s| s.service_tier) {
                    self.fast = s == "priority" || s == "fast";
                }
            }
            ("event_msg", "task_started") => self.push(t, Kind::Start, 0),
            ("event_msg", "task_complete" | "turn_aborted") => self.push(t, Kind::End, 0),
            ("event_msg", "token_count") => {
                let Some(i) = p.info else { return };
                let u = match (i.total_token_usage, i.last_token_usage) {
                    // 累计没变是重复写的
                    (Some(a), _) if self.total == Some(a) => return,
                    (_, Some(l)) => l,
                    (Some(a), None) => a.minus(self.total.unwrap_or_default()),
                    _ => return,
                };
                self.total = i.total_token_usage.or(self.total);
                let (read, write) = (u.cached_input_tokens.min(u.input_tokens), u.cache_write_input_tokens);
                let x = Use { t, model: self.model, input: (u.input_tokens - read).saturating_sub(write), write, write_1h: 0, read, output: u.output_tokens, fast: self.fast };
                if x.total() > 0 {
                    self.uses.insert(self.uses.len() as u64, x);
                }
            }
            // 新版写成 item_completed，旧版是 user_message；两样都写的只算一次
            ("event_msg", "user_message" | "item_completed") => {
                let body = match p.item {
                    Some(i) if i.kind == "UserMessage" => i.content,
                    Some(_) => return self.push(t, Kind::Act, 0),
                    None => p.message,
                };
                let Some(s) = body.and_then(|b| plain(&b.text)) else { return };
                if !self.asks.last().is_some_and(|a| t - a.0 < 2 * SEC && a.2 == s) {
                    self.human = true;
                    self.say(t, 0, s, Kind::Steer);
                }
            }
            ("event_msg", "agent_message") => self.push(t, Kind::Act, 0),
            ("response_item", "message") => {
                if p.role.as_deref() == Some("assistant") {
                    if self.parent.is_none() {
                        self.spoke(t, &p.content.map(|c| c.text).unwrap_or_default(), w);
                    }
                    self.push(t, Kind::Act, 0);
                }
            }
            ("response_item", "function_call" | "custom_tool_call" | "local_shell_call") => {
                if p.name.as_deref() == Some("request_user_input") {
                    self.asking.insert(p.call_id.unwrap_or_default());
                    self.push(t, Kind::End, 0);
                } else {
                    self.push(t, Kind::Call, 0);
                }
            }
            ("response_item", "function_call_output") => {
                let answer = p.call_id.is_some_and(|c| self.asking.remove(&c));
                self.push(t, if answer { Kind::Answer } else { Kind::Act }, 0);
            }
            ("response_item", "reasoning" | "web_search_call" | "agent_message") => self.push(t, Kind::Act, 0),
            _ => {}
        }
    }

    /// 接着上次读到的地方往后读；文件换过就从头来
    fn read(&mut self, path: &Path, w: &Window, past: bool) -> std::io::Result<()> {
        let mut f = fs::File::open(path)?;
        let len = f.metadata()?.len();
        if self.offset > 0 {
            let mut b = vec![0; self.mark.len()];
            f.seek(SeekFrom::Start(self.offset - b.len() as u64))?;
            if len < self.offset || f.read_exact(&mut b).is_err() || b != self.mark {
                *self = Log { codex: self.codex, parent: self.parent.clone().filter(|_| !self.codex), id: if self.codex { String::new() } else { self.id.clone() }, born: self.born, ..Default::default() };
            }
        }
        if self.offset == 0 && len > BIG {
            // 头上有目录和会话信息；当天的从折半找到的地方读起
            let from = first_after(&mut f, len, w, self.codex)?;
            if from > 0 {
                f.seek(SeekFrom::Start(0))?;
                let mut r = BufReader::new((&mut f).take(from.min(1 << 20)));
                let mut b = vec![];
                while self.lines < HEAD && (!self.codex || self.id.is_empty()) && r.read_until(b'\n', &mut b)? > 0 {
                    self.line(&b, w);
                    b.clear();
                }
                self.offset = from;
                // 抄来的历史在最前面，已经跳过了
                self.replay = None;
            }
        }
        f.seek(SeekFrom::Start(self.offset))?;
        let mut r = BufReader::with_capacity(1 << 20, f);
        let mut b = vec![];
        loop {
            b.clear();
            let n = r.read_until(b'\n', &mut b)?;
            // 最后半行还在写，下次再读
            if n == 0 || b.last() != Some(&b'\n') {
                break;
            }
            self.offset += n as u64;
            self.line(&b, w);
            self.mark.clear();
            self.mark.extend_from_slice(&b[b.len().saturating_sub(64)..]);
            // 过去的日子：到第二天 1 点以后就不用再读
            if past && b.len() < 1 << 16 && time_of(&b, self.codex).is_some_and(|t| t > w.hi + 10 * MIN) {
                break;
            }
        }
        Ok(())
    }
}

fn memfind(hay: &[u8], needle: &[u8]) -> bool {
    hay.windows(needle.len()).any(|w| w == needle)
}

/// 一行自己的时间
fn time_of(line: &[u8], codex: bool) -> Option<i64> {
    #[derive(Deserialize)]
    struct T {
        timestamp: Option<String>,
    }
    if codex {
        let s = line.strip_prefix(br#"{"timestamp":""#)?;
        return millis(std::str::from_utf8(&s[..s.iter().position(|b| *b == b'"')?]).ok()?);
    }
    STAMP.find(line)?;
    millis(&serde_json::from_slice::<T>(line).ok()?.timestamp?)
}

/// 折半找：这个位置以前的都早于要读的范围
fn first_after(f: &mut fs::File, len: u64, w: &Window, codex: bool) -> std::io::Result<u64> {
    let (mut lo, mut hi) = (0u64, len);
    while hi - lo > BIG / 4 {
        let mid = lo + (hi - lo) / 2;
        f.seek(SeekFrom::Start(mid))?;
        let mut r = BufReader::with_capacity(1 << 16, &mut *f);
        let mut b = vec![];
        let mut at = mid + r.read_until(b'\n', &mut b)? as u64;
        let mut seen = None;
        while at < hi {
            b.clear();
            let n = r.read_until(b'\n', &mut b)? as u64;
            if n == 0 {
                break;
            }
            if let Some(t) = time_of(&b, codex) {
                seen = Some(t);
                break;
            }
            at += n;
        }
        match seen {
            Some(t) if t < w.lo => lo = at,
            _ => hi = mid,
        }
    }
    Ok(lo)
}

// ---------- 算时间 ----------

#[derive(Default)]
struct Turns {
    work: Vec<Span>,
    wait: Vec<Span>,
    live: &'static str,
}

/// 一个会话的几件事 → 在干的、等你的、现在什么状态。now 只有看今天才给
fn turns(evs: &[Ev], now: Option<i64>) -> Turns {
    let mut out = Turns::default();
    let mut open: Option<Span> = None;
    let mut waiting: Option<i64> = None;
    let mut nudge: Option<i64> = None;
    let mut last = Kind::End;
    for e in evs {
        let t = e.t;
        // 很久没动静：上一段到它最后一次动静为止
        if let Some(o) = open.filter(|o| t - o.1 > QUIET) {
            out.work.push(o);
            open = None;
            if last != Kind::Call {
                waiting = Some(o.1);
            }
        }
        match e.kind {
            Kind::Human | Kind::Steer | Kind::Answer => {
                if let Some(o) = open.as_mut() {
                    if e.kind != Kind::Human {
                        o.1 = t;
                        continue;
                    }
                    waiting = Some(o.1);
                    out.work.push(*o);
                }
                if let Some(a) = waiting.take() {
                    out.wait.push((a, t.min(a + WAIT_MAX)));
                }
                (open, nudge, last) = (Some((t, t)), None, Kind::Human);
            }
            Kind::Start => {
                if let Some(o) = open.take() {
                    out.work.push(o);
                    waiting = Some(o.1);
                }
                nudge = Some(t);
            }
            Kind::Nudge => {
                if open.is_none() {
                    nudge = Some(t);
                }
            }
            Kind::Done => {
                if let Some(o) = open.take() {
                    out.work.push(o);
                    (waiting, last) = (Some(o.1), Kind::End);
                }
            }
            k => {
                // 没人说话它自己又动了：刚才不是在等你
                let o = open.get_or_insert_with(|| {
                    let a = nudge.filter(|n| t - n < 5 * MIN).unwrap_or(t);
                    (a, a)
                });
                o.1 = t;
                (waiting, nudge, last) = (None, None, k);
                if k == Kind::End {
                    out.work.push(*o);
                    (open, waiting) = (None, Some(t));
                }
            }
        }
    }
    if let Some(mut o) = open {
        if let Some(now) = now {
            if now - o.1 < if last == Kind::Call { PENDING } else { LIVE } {
                out.live = "working";
                o.1 = now.max(o.1);
            } else if last != Kind::Call {
                // 工具都返回了还没下文：停了
                waiting = Some(o.1);
            }
        }
        out.work.push(o);
    }
    // 没等到你回的，只有现在还在等才算
    if let (Some(a), Some(now)) = (waiting, now) {
        if out.live.is_empty() && now - a < WAIT_MAX {
            out.live = "waiting";
            out.wait.push((a, now.max(a)));
        }
    }
    out
}

/// 排好、相邻不到 gap 的并起来
fn join(mut v: Vec<Span>, gap: i64) -> Vec<Span> {
    v.sort();
    let mut out: Vec<Span> = vec![];
    for (a, z) in v {
        match out.last_mut() {
            Some(l) if a - l.1 < gap || a <= l.1 => l.1 = l.1.max(z),
            _ => out.push((a, z)),
        }
    }
    out
}

/// 裁到一段里，空的不要
fn clip(v: Vec<Span>, a: i64, z: i64) -> Vec<Span> {
    v.into_iter().map(|x| (x.0.max(a), x.1.min(z))).filter(|x| x.1 > x.0).collect()
}

/// a 里去掉 b（b 已排好）
fn minus(a: Vec<Span>, b: &[Span]) -> Vec<Span> {
    let mut out = vec![];
    for (mut s, e) in a {
        for x in b {
            if x.1 <= s || x.0 >= e {
                continue;
            }
            if x.0 > s {
                out.push((s, x.0));
            }
            s = s.max(x.1);
        }
        if s < e {
            out.push((s, e));
        }
    }
    out
}

fn total(v: &[Span]) -> i64 {
    v.iter().map(|x| x.1 - x.0).sum::<i64>() / SEC
}

/// 同时最多几个、从几点起
fn peak(threads: &[Vec<Span>]) -> (usize, Option<i64>) {
    let mut edge: Vec<(i64, i32)> = threads.iter().flatten().flat_map(|s| [(s.0, 1), (s.1, -1)]).collect();
    edge.sort();
    let (mut n, mut best) = (0, (0, None));
    for (t, d) in edge {
        n += d;
        if n > best.0 {
            best = (n, Some(t));
        }
    }
    (best.0 as usize, best.1)
}

// ---------- 价钱 ----------

#[derive(Deserialize, Clone, Copy, Default)]
#[serde(default)]
struct Rate {
    n: u64,
    i: f64,
    o: f64,
    cw: Option<f64>,
    cw1h: Option<f64>,
    cr: Option<f64>,
}

#[derive(Deserialize)]
struct Price {
    #[serde(flatten)]
    base: Rate,
    above: Option<Rate>,
    fast: Option<f64>,
}

/// 按 API 公开价估的美元；认不出型号 None
fn cost(model: &str, u: &Use) -> Option<f64> {
    static PRICES: LazyLock<HashMap<String, Price>> = LazyLock::new(|| {
        let v: HashMap<String, Value> = serde_json::from_str(include_str!("agents_prices.json")).unwrap_or_default();
        v.into_iter().filter_map(|(k, v)| Some((k, serde_json::from_value(v).ok()?))).collect()
    });
    static DATED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:-\d{8}|-\d{4}-\d{2}-\d{2}|\[1m\])$").unwrap());
    let p = PRICES.get(model).or_else(|| PRICES.get(DATED.replace(model, "").as_ref()))?;
    let r = p.above.as_ref().filter(|a| u.input + u.write + u.read > a.n).unwrap_or(&p.base);
    let write = r.cw.unwrap_or(r.i);
    let usd = u.input as f64 * r.i + (u.write - u.write_1h) as f64 * write + u.write_1h as f64 * r.cw1h.unwrap_or(write) + u.read as f64 * r.cr.unwrap_or(r.i) + u.output as f64 * r.o;
    Some(usd / 1e6 * if u.fast { p.fast.unwrap_or(1.0) } else { 1.0 })
}

// ---------- 会话 ----------

/// Claude 桌面版登记的会话：名字、在哪个文件夹开的
#[derive(Deserialize, Clone, Default)]
#[serde(rename_all = "camelCase", default)]
struct Desk {
    cli_session_id: String,
    /// 桌面版自己的编号（local_…），打开会话用
    session_id: Option<String>,
    title: Option<String>,
    cwd: Option<String>,
    origin_cwd: Option<String>,
}

/// 项目名：文件夹的最后一节。工作树归回原项目，临时目录不算
fn project(dirs: &[&str]) -> String {
    for d in dirs {
        let mut d = d.replace('\\', "/");
        // Codex 的工作树：~/.codex/worktrees/编号/项目
        if let Some((_, x)) = d.split_once("/.codex/worktrees/") {
            if let Some(name) = x.split('/').nth(1).filter(|n| !n.is_empty()) {
                return name.to_string();
            }
        }
        for mark in ["/.claude/worktrees/", "/.cache/wt/", "/.worktrees/", "/worktrees/"] {
            if let Some(n) = d.find(mark) {
                d.truncate(n);
            }
        }
        if ["/private/tmp", "/tmp", "/private/var/folders", "/var/folders"].iter().any(|t| d.starts_with(t)) || d.contains("/Documents/Codex/20") || d.contains("/AppData/Local/Temp") {
            continue;
        }
        let name = d.trim_end_matches('/').rsplit('/').next().unwrap_or("");
        let name = name.split("-wt-").next().unwrap_or(name);
        if !name.is_empty() {
            return name.to_string();
        }
    }
    String::new()
}

/// 当天动过的记录：（文件、是不是 Codex、主会话 id——只有子智能体有）。过去的日子去掉那天以后才建的
fn logs(w: &Window, past: bool) -> Vec<(PathBuf, bool, Option<String>, i64)> {
    fn walk(dir: &Path, deep: u8, out: &mut Vec<PathBuf>) {
        for e in fs::read_dir(dir).into_iter().flatten().flatten() {
            let (Ok(t), p) = (e.file_type(), e.path()) else { continue };
            if t.is_dir() {
                if deep > 0 && e.file_name() != "tool-results" && e.file_name() != "memory" {
                    walk(&p, deep - 1, out);
                }
            } else if p.extension().is_some_and(|x| x == "jsonl") {
                out.push(p);
            }
        }
    }
    let ms = |t: std::io::Result<std::time::SystemTime>| t.ok().map(|t| DateTime::<Utc>::from(t).timestamp_millis());
    let home = crate::brief::home();
    let mut out = vec![];
    for (root, codex) in [(".claude/projects", false), (".codex/sessions", true), (".codex/archived_sessions", true)] {
        let mut files = vec![];
        walk(&home.join(root), 6, &mut files);
        for p in files {
            let Ok(m) = fs::metadata(&p) else { continue };
            let Some(changed) = ms(m.modified()).filter(|t| *t >= w.from) else { continue };
            // 拷来的文件建立时间比修改时间晚，不作数
            let born = ms(m.created()).filter(|b| *b <= changed).unwrap_or(0);
            if past && born >= w.hi {
                continue;
            }
            let name = p.file_stem().unwrap_or_default().to_string_lossy().to_string();
            let mut parent = None;
            if !codex {
                let parts: Vec<_> = p.components().map(|c| c.as_os_str().to_string_lossy()).collect();
                if let Some(i) = parts.iter().rposition(|c| c == "subagents") {
                    if !name.starts_with("agent-") {
                        continue;
                    }
                    parent = Some(parts[i - 1].to_string());
                } else if name.starts_with("agent-") {
                    parent = Some(String::new());
                }
            }
            out.push((p, codex, parent, born));
        }
    }
    out
}

/// 今天的：每个文件读到哪、读出了什么
static TODAY: Mutex<Option<(NaiveDate, HashMap<PathBuf, (u64, i64, Log)>)>> = Mutex::new(None);

/// 把当天的记录都读出来，几个文件同时读，大的先
fn read_all(date: NaiveDate, w: &Window, past: bool) -> Vec<Log> {
    let files = logs(w, past);
    let mut guard = TODAY.lock().unwrap_or_else(|e| e.into_inner());
    let mut old = match guard.take() {
        Some((d, m)) if d == date && !past => m,
        other => {
            // 看过去的日子不冲掉今天的
            if past {
                *guard = other;
            }
            HashMap::new()
        }
    };
    let mut jobs: Vec<(PathBuf, u64, i64, Mutex<Option<Log>>, bool)> = files.into_iter().filter_map(|(p, codex, parent, born)| {
        let m = fs::metadata(&p).ok()?;
        let (size, at) = (m.len(), DateTime::<Utc>::from(m.modified().ok()?).timestamp_millis());
        let (log, same) = match old.remove(&p) {
            Some((s, a, l)) => (l, s == size && a == at),
            None => (Log { codex, parent, born, id: if codex { String::new() } else { p.file_stem()?.to_string_lossy().to_string() }, ..Default::default() }, false),
        };
        Some((p, size, at, Mutex::new(Some(log)), same))
    }).collect();
    jobs.sort_by_key(|j| std::cmp::Reverse(j.1));
    let next = AtomicUsize::new(0);
    let n = std::thread::available_parallelism().map_or(4, |n| n.get()).min(8);
    std::thread::scope(|s| {
        for _ in 0..n {
            s.spawn(|| while let Some(j) = jobs.get(next.fetch_add(1, Ordering::Relaxed)) {
                if j.4 {
                    continue;
                }
                let mut slot = j.3.lock().unwrap();
                if let Some(l) = slot.as_mut() {
                    l.done = l.read(&j.0, w, past).is_ok();
                }
            });
        }
    });
    let all: Vec<(PathBuf, u64, i64, Log)> = jobs.into_iter().filter_map(|j| Some((j.0, j.1, j.2, j.3.into_inner().ok()??))).collect();
    let out = all.iter().map(|x| x.3.clone()).collect();
    if !past {
        *guard = Some((date, all.into_iter().map(|(p, s, a, l)| (p, (s, a, l))).collect()));
    }
    out
}

/// 桌面版的会话登记，按命令行会话 id。只看当天以后动过的
fn desks(since: i64) -> HashMap<String, Desk> {
    let mut files = vec![];
    crate::brief::files_since(&crate::brief::claude_sessions(), Utc.timestamp_millis_opt(since).unwrap(), 3, &mut files);
    files.sort_by_key(|f| f.1);
    files.into_iter().filter_map(|(p, _)| serde_json::from_slice::<Desk>(&fs::read(p).ok()?).ok()).map(|d| (d.cli_session_id.clone(), d)).collect()
}

/// 一个会话：接着聊换了文件的合成一条，子智能体挂在下面
#[derive(Default)]
struct Thread {
    id: String,
    /// 在 Claude、ChatGPT 里打开它用的编号；命令行里开的没有
    go: String,
    codex: bool,
    title: String,
    dirs: Vec<String>,
    evs: Vec<Ev>,
    subs: Vec<Vec<Ev>>,
    asks: Vec<(i64, String)>,
    last: Option<(i64, String)>,
    uses: Vec<(bool, String, Use)>,
}

/// 文件 → 会话：去掉分叉抄来的、脚本跑的，子智能体归到主会话
fn threads(mut logs: Vec<Log>, desks: &HashMap<String, Desk>, names: &HashMap<String, String>) -> Vec<Thread> {
    logs.sort_by(|a, b| a.born.cmp(&b.born).then(a.id.cmp(&b.id)));
    // 同一行在几个文件里：算最早的那个文件的
    let mut owner: HashMap<u64, usize> = HashMap::new();
    let mut copied: HashMap<String, String> = HashMap::new();
    for i in 0..logs.len() {
        let mut from = None;
        let mut gone = HashSet::new();
        logs[i].evs.retain(|e| {
            let first = if e.id == 0 { i } else { *owner.entry(e.id).or_insert(i) };
            if first != i {
                from = Some(first);
                gone.insert(e.id);
            }
            first == i
        });
        logs[i].asks.retain(|a| !gone.contains(&a.1));
        if let Some(f) = from.filter(|f| logs[*f].parent.is_none() && logs[i].parent.is_none()) {
            copied.insert(logs[f].id.clone(), logs[i].id.clone());
        }
    }
    // 原件不在桌面版的登记里、抄它的在：是同一个会话换了文件，接到新的上
    let home_of = |id: &str| {
        let mut at = id.to_string();
        for _ in 0..20 {
            match copied.get(&at) {
                Some(n) if !desks.contains_key(&at) => at = n.clone(),
                _ => break,
            }
        }
        if desks.contains_key(&at) { at } else { id.to_string() }
    };
    let mut out: Vec<Thread> = vec![];
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut spent: HashSet<u64> = HashSet::new();
    // 哪些主会话是脚本：它们的子智能体也不要
    let script = |l: &Log| if l.codex { l.script } else { !desks.contains_key(&home_of(&l.id)) && !l.human && l.script };
    let scripts: HashSet<String> = logs.iter().filter(|l| l.parent.is_none() && script(l)).map(|l| l.id.clone()).collect();
    for l in logs {
        let main = l.parent.clone().unwrap_or_else(|| l.id.clone());
        if main.is_empty() || scripts.contains(&main) || l.codex && l.script {
            continue;
        }
        let id = if l.codex { main } else { home_of(&main) };
        let i = *index.entry(id.clone()).or_insert_with(|| {
            let d = desks.get(&id);
            out.push(Thread {
                codex: l.codex,
                go: if l.codex { id.clone() } else { d.and_then(|d| d.session_id.clone()).unwrap_or_default() },
                title: d.and_then(|d| d.title.clone()).filter(|t| !UNNAMED.iter().any(|u| t.starts_with(u))).or_else(|| names.get(&id).cloned()).unwrap_or_default(),
                dirs: d.into_iter().flat_map(|d| [d.origin_cwd.clone(), d.cwd.clone()]).flatten().collect(),
                id,
                ..Default::default()
            });
            out.len() - 1
        });
        let t = &mut out[i];
        if !l.cwd.is_empty() {
            t.dirs.push(l.cwd);
        }
        for (k, u) in l.uses {
            // Claude 的请求编号全局唯一，抄来的不重算
            if l.codex || spent.insert(k) {
                // Codex 的型号存成序号加一；零点以前写的型号没读到，用后面第一个
                let m = if l.codex { u.model.saturating_sub(1) } else { u.model };
                t.uses.push((l.parent.is_none(), l.models.get(m).cloned().unwrap_or_default(), u));
            }
        }
        if !l.side.is_empty() {
            t.subs.push(l.side);
        }
        if l.parent.is_some() {
            t.subs.push(l.evs);
            continue;
        }
        if t.title.is_empty() {
            t.title = if l.title.is_empty() { crate::brief::short(&crate::brief::scrub(&l.task), 60) } else { l.title };
        }
        t.evs.extend(l.evs);
        t.asks.extend(l.asks.into_iter().map(|a| (a.0, a.2)));
        if l.last.as_ref().map(|x| x.0) > t.last.as_ref().map(|x| x.0) {
            t.last = l.last;
        }
    }
    for t in &mut out {
        t.evs.sort_by_key(|e| e.t);
        t.subs.iter_mut().for_each(|s| s.sort_by_key(|e| e.t));
        t.asks.sort_by_key(|a| a.0);
    }
    out
}

fn iso(t: i64) -> String {
    Local.timestamp_millis_opt(t).unwrap().to_rfc3339_opts(SecondsFormat::Secs, false)
}

fn cents(x: f64) -> f64 {
    (x * 10000.0).round() / 10000.0
}

/// 会话 → 给网页的那份
fn report(date: NaiveDate, w: &Window, now: Option<i64>, threads: Vec<Thread>) -> Value {
    let show = |s: &str, n: usize| crate::brief::short(&crate::brief::scrub(s), n);
    let spans = |v: &[Span]| v.iter().map(|x| json!([iso(x.0), iso(x.1)])).collect::<Vec<_>>();
    let inside = |t: i64| t >= w.from && t < w.to;
    let mut rows = vec![];
    let (mut works, mut waits) = (vec![], vec![]);
    let mut apps: Vec<(&str, i64, f64)> = vec![];
    let mut projects: Vec<(String, i64)> = vec![];
    let (mut tokens, mut money) = (0, 0.0);
    for t in threads {
        let mut me = turns(&t.evs, now);
        let mut work = me.work;
        let (mut subs, mut sub_sec) = (0, 0);
        for s in &t.subs {
            let x = turns(s, now);
            if x.live == "working" {
                me.live = "working";
            }
            let x = clip(join(x.work, JOIN), w.from, w.to);
            if s.iter().any(|e| inside(e.t)) {
                subs += 1;
            }
            sub_sec += total(&x);
            work.extend(x);
        }
        let work = clip(join(work, JOIN), w.from, w.to);
        let sec = total(&work);
        if sec < 60 {
            continue;
        }
        // 主会话停了、派出去的还在干：不算等你
        let wait = minus(clip(join(me.wait, 0), w.from, w.to), &work);
        let asks: Vec<&(i64, String)> = t.asks.iter().filter(|a| inside(a.0)).collect();
        let seen: Vec<i64> = t.evs.iter().filter(|e| !matches!(e.kind, Kind::Nudge | Kind::Start | Kind::Done) && inside(e.t)).map(|e| e.t).collect();
        let start = work[0].0.min(seen.first().copied().unwrap_or(i64::MAX));
        let end = work[work.len() - 1].1.max(seen.last().copied().unwrap_or(0));
        let mut usd: Option<f64> = None;
        let mut used = 0;
        let mut model: Option<(i64, &str)> = None;
        for (main, m, u) in t.uses.iter().filter(|u| inside(u.2.t)) {
            used += u.total();
            if let Some(c) = cost(m, u) {
                usd = Some(usd.unwrap_or(0.0) + c);
            }
            if *main && !m.is_empty() && model.map_or(true, |x| x.0 <= u.t) {
                model = Some((u.t, m));
            }
        }
        let first = asks.iter().map(|a| show(&a.1, 60)).find(|s| !s.is_empty()).unwrap_or_default();
        let app = if t.codex { "codex" } else { "claude" };
        let name = project(&t.dirs.iter().map(String::as_str).collect::<Vec<_>>());
        match apps.iter_mut().find(|a| a.0 == app) {
            Some(a) => (a.1, a.2) = (a.1 + sec, a.2 + usd.unwrap_or(0.0)),
            None => apps.push((app, sec, usd.unwrap_or(0.0))),
        }
        match projects.iter_mut().find(|p| p.0 == name) {
            Some(p) => p.1 += sec,
            None => projects.push((name.clone(), sec)),
        }
        tokens += used;
        money += usd.unwrap_or(0.0);
        rows.push((start, json!({
            "id": t.id, "go": t.go, "app": app, "title": if t.title.is_empty() { first } else { t.title }, "project": name,
            "start": iso(start), "end": iso(end), "work": spans(&work), "wait": spans(&wait), "sec": sec, "wait_sec": total(&wait),
            "asks": asks.len(), "ask": asks.iter().rev().map(|a| show(&a.1, 160)).find(|s| !s.is_empty()).unwrap_or_default(),
            "last": t.last.map(|l| show(&l.1, 160)).unwrap_or_default(), "state": me.live, "subs": subs, "sub_sec": sub_sec,
            "model": model.map_or("", |m| m.1), "tokens": used, "cost": usd.map(cents),
        })));
        works.push(work);
        waits.extend(wait);
    }
    rows.sort_by_key(|r| r.0);
    apps.sort_by_key(|a| std::cmp::Reverse(a.1));
    projects.sort_by_key(|p| std::cmp::Reverse(p.1));
    let (n, at) = peak(&works);
    json!({
        "date": date.to_string(), "now": now.map(iso), "ready": true,
        "threads": rows.into_iter().map(|r| r.1).collect::<Vec<_>>(),
        "apps": apps.iter().map(|a| json!({"app": a.0, "sec": a.1, "cost": cents(a.2)})).collect::<Vec<_>>(),
        "projects": projects.iter().map(|p| json!({"name": p.0, "sec": p.1})).collect::<Vec<_>>(),
        "sec": works.iter().map(|w| total(w)).sum::<i64>(), "wall_sec": total(&join(works.concat(), 0)), "wait_sec": total(&join(waits, 0)),
        "peak": {"n": n, "at": at.map(iso)}, "tokens": tokens, "cost": cents(money),
    })
}

/// 某天的智能体：每个会话在干、在等的时段，和合计。threads 只留干了 1 分钟以上的，早的在前
#[tauri::command(async)]
pub fn get_agents(date: String) -> Result<Value, String> {
    let date = NaiveDate::parse_from_str(&date, "%Y-%m-%d").map_err(|e| e.to_string())?;
    let ready = has_logs();
    let (w, now) = (Window::new(date), Utc::now().timestamp_millis());
    if !ready || w.from > now {
        let mut v = report(date, &w, None, vec![]);
        v["ready"] = json!(ready);
        return Ok(v);
    }
    let today = now < w.to;
    let cache = default_root().join("daily").join(format!("agents_{date}.json"));
    if !today {
        if let Some(mut v) = fs::read(&cache).ok().and_then(|t| serde_json::from_slice::<Value>(&t).ok()).filter(|v| v["v"] == VERSION) {
            v.as_object_mut().map(|m| m.remove("v"));
            return Ok(v);
        }
    }
    let logs = read_all(date, &w, !today);
    let whole = logs.iter().all(|l| l.done);
    let v = report(date, &w, today.then_some(now), threads(logs, &desks(w.from), &crate::brief::codex_names()));
    // 零点后一小时内，昨晚的等待还没定
    if now >= w.hi && whole {
        let mut keep = v.clone();
        keep["v"] = json!(VERSION);
        let _ = fs::create_dir_all(cache.parent().unwrap());
        let _ = fs::write(&cache, serde_json::to_vec(&keep).unwrap_or_default());
    }
    Ok(v)
}

/// 这台电脑上用没用过 Claude Code、Codex；没用过的侧栏不放「智能体」
pub fn has_logs() -> bool {
    let home = crate::brief::home();
    home.join(".claude/projects").is_dir() || home.join(".codex/sessions").is_dir()
}

/// 打开一个会话：Claude 桌面版或 ChatGPT 里的那一个
#[tauri::command(async)]
pub fn open_agent(app: String, go: String) -> Result<(), String> {
    let link = crate::brief::thread_link(if app == "codex" { "ChatGPT" } else { "Claude" }, &go).ok_or("没有这个会话")?;
    crate::brief::open_link(&link)?.then_some(()).ok_or_else(|| "打不开这个会话".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DAY: &str = "2026-01-02";

    fn window() -> Window {
        Window::new(NaiveDate::parse_from_str(DAY, "%Y-%m-%d").unwrap())
    }

    /// 当天本地几点几分 → 记录里写的 UTC 时间；分钟可以是负的（前一天）
    fn at(min: i64) -> String {
        Utc.timestamp_millis_opt(window().from + min * MIN).unwrap().format("%Y-%m-%dT%H:%M:%S.000Z").to_string()
    }

    fn user(min: i64, text: &str) -> String {
        json!({"type": "user", "uuid": format!("u{min}"), "timestamp": at(min), "cwd": "/x/甲/.claude/worktrees/a", "origin": {"kind": "human"}, "message": {"role": "user", "content": text}}).to_string()
    }

    fn result(min: i64, id: &str) -> String {
        json!({"type": "user", "uuid": format!("r{min}"), "timestamp": at(min), "message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": id, "content": "好"}]}}).to_string()
    }

    fn agent(min: i64, msg: &str, stop: &str, block: Value) -> String {
        json!({"type": "assistant", "uuid": format!("a{min}{msg}{block}"), "timestamp": at(min), "message": {"id": msg, "model": "claude-opus-5-5", "stop_reason": stop, "content": [block],
            "usage": {"input_tokens": 1_000_000, "output_tokens": 0, "cache_creation_input_tokens": 1_000_000, "cache_read_input_tokens": 1_000_000, "cache_creation": {"ephemeral_1h_input_tokens": 1_000_000}}}}).to_string()
    }

    fn call(min: i64, name: &str) -> String {
        agent(min, &format!("m{min}"), "tool_use", json!({"type": "tool_use", "id": "t1", "name": name, "input": {}}))
    }

    fn end(min: i64) -> String {
        agent(min, &format!("m{min}"), "end_turn", json!({"type": "text", "text": "好了"}))
    }

    fn log(id: &str, parent: Option<&str>, codex: bool, lines: &[String]) -> Log {
        let mut l = Log { id: if codex { String::new() } else { id.into() }, parent: parent.map(str::to_string), codex, ..Default::default() };
        for x in lines {
            l.line(x.as_bytes(), &window());
        }
        l
    }

    fn day(logs: Vec<Log>, now: Option<i64>) -> Value {
        let w = window();
        report(NaiveDate::parse_from_str(DAY, "%Y-%m-%d").unwrap(), &w, now.map(|m| w.from + m * MIN), threads(logs, &HashMap::new(), &HashMap::new()))
    }

    /// 分钟数，好对
    fn mins(v: &Value) -> Vec<(i64, i64)> {
        let m = |x: &Value| (millis(x.as_str().unwrap()).unwrap() - window().from) / MIN;
        v.as_array().unwrap().iter().map(|s| (m(&s[0]), m(&s[1]))).collect()
    }

    #[test]
    fn tool_results_and_system_lines_are_not_you() {
        let task = json!({"type": "user", "uuid": "n", "timestamp": at(16), "origin": {"kind": "task-notification"}, "message": {"role": "user", "content": "<task-notification>完了</task-notification>"}}).to_string();
        let meta = json!({"type": "user", "uuid": "k", "timestamp": at(12), "isMeta": true, "message": {"role": "user", "content": "提醒"}}).to_string();
        let v = day(vec![log("s", None, false, &[user(0, "开始"), call(1, "Bash"), result(9, "t1"), end(10), meta, task, end(18), user(30, "再改改"), end(32)])], None);
        let t = &v["threads"][0];
        assert_eq!((t["asks"].as_i64(), t["ask"].as_str(), t["project"].as_str()), (Some(2), Some("再改改"), Some("甲")));
        // 10 到 16 分它自己又动了，不算等你
        assert_eq!((mins(&t["work"]), mins(&t["wait"])), (vec![(0, 10), (16, 18), (30, 32)], vec![(18, 30)]));
    }

    #[test]
    fn envelope_keeps_only_the_words() {
        let t = "<system-reminder>规矩</system-reminder>\n<wake reason=\"mention\"><project><thread><message from=\"claude\">之前</message><message trigger=\"true\" from=\"human\" id=\"1\">改成 <b>蓝</b> 的</message></thread></project><system-note>说明</system-note></wake>";
        assert_eq!(plain(t).unwrap().split_whitespace().collect::<Vec<_>>(), ["改成", "蓝", "的"]);
        assert!(plain("<wake reason=\"timer\"><message trigger=\"true\" from=\"claude\">x</message></wake>").is_none());
        assert!(plain("This session is being continued from a previous conversation").is_none());
    }

    #[test]
    fn wait_is_capped_and_questions_count() {
        let v = day(vec![log("s", None, false, &[user(0, "开始"), end(2), user(200, "继续"), call(203, "AskUserQuestion"), result(213, "t1"), end(215)])], None);
        let t = &v["threads"][0];
        assert_eq!((mins(&t["wait"]), t["asks"].as_i64()), (vec![(2, 62), (203, 213)], Some(2)));
        // 别的工具等多久都算在干
        let v = day(vec![log("s", None, false, &[user(0, "开始"), call(1, "Bash"), result(31, "t1"), end(32)])], None);
        assert_eq!((v["sec"].as_i64(), v["wait_sec"].as_i64()), (Some(32 * 60), Some(0)));
    }

    #[test]
    fn turn_that_stops_on_a_tool_still_waits() {
        // 没写 end_turn，下一句是新的一轮：等的那段从最后一次动静算起
        let v = day(vec![log("s", None, false, &[user(0, "开始"), call(3, "reply"), result(4, "t1"), user(20, "好"), end(22)])], None);
        assert_eq!((mins(&v["threads"][0]["work"]), mins(&v["threads"][0]["wait"])), (vec![(0, 4), (20, 22)], vec![(4, 20)]));
    }

    #[test]
    fn midnight_clips_turn() {
        let v = day(vec![log("s", None, false, &[user(-20, "昨晚"), call(-5, "Bash"), result(6, "t1"), end(8), user(24 * 60 - 3, "今晚"), end(24 * 60 + 10)])], None);
        let t = &v["threads"][0];
        assert_eq!((mins(&t["work"]), t["asks"].as_i64()), (vec![(0, 8), (24 * 60 - 3, 24 * 60)], Some(1)));
    }

    #[test]
    fn subagent_folds_into_parent() {
        let sub = [user(4, "去查"), end(14)];
        let v = day(vec![log("s", None, false, &[user(0, "开始"), end(5), user(20, "好"), end(22)]), log("agent-1", Some("s"), false, &sub)], None);
        assert_eq!(v["threads"].as_array().unwrap().len(), 1);
        let t = &v["threads"][0];
        assert_eq!((t["subs"].as_i64(), t["sub_sec"].as_i64(), t["asks"].as_i64()), (Some(1), Some(600), Some(2)));
        assert_eq!((mins(&t["work"]), mins(&t["wait"])), (vec![(0, 14), (20, 22)], vec![(14, 20)]));
        // 旧版写在同一个文件里
        let side = sub.map(|l| l.replacen('{', r#"{"isSidechain":true,"#, 1).replace("\"u4\"", "\"x4\""));
        let mut lines = vec![user(0, "开始"), end(5)];
        lines.extend(side);
        let v = day(vec![log("s", None, false, &lines)], None);
        assert_eq!((v["threads"][0]["subs"].as_i64(), v["threads"][0]["asks"].as_i64()), (Some(1), Some(1)));
    }

    #[test]
    fn usage_counts_once() {
        let text = |s: &str| json!({"type": "text", "text": s});
        let a = [user(0, "开始"), agent(1, "m", "end_turn", text("一")), agent(2, "m", "end_turn", text("二"))];
        // 分叉的会话把前面整段抄了过去
        let mut b = a.to_vec();
        b.extend([user(5, "换个做法"), end(8)]);
        let v = day(vec![Log { born: 1, ..log("a", None, false, &a) }, Log { born: 2, ..log("b", None, false, &b) }], None);
        let tokens: Vec<i64> = v["threads"].as_array().unwrap().iter().map(|t| t["tokens"].as_i64().unwrap()).collect();
        assert_eq!(tokens, vec![3_000_000, 3_000_000]);
        // 输入 4、写缓存（1 小时）8、读缓存 0.2
        assert_eq!(v["threads"][0]["cost"], json!(12.2));
        assert_eq!(mins(&v["threads"][1]["work"]), vec![(5, 8)]);
        assert_eq!(cost("没见过的", &Use::default()), None);
    }

    #[test]
    fn live_state() {
        let lines = [user(0, "开始"), call(5, "Bash")];
        let state = |now: i64, l: &[String]| day(vec![log("s", None, false, l)], Some(now))["threads"][0]["state"].as_str().unwrap().to_string();
        assert_eq!((state(6, &lines), state(30, &lines)), ("working".into(), "".into()));
        let lines = [user(0, "开始"), end(5)];
        assert_eq!((state(20, &lines), state(90, &lines)), ("waiting".into(), "".into()));
    }

    #[test]
    fn codex_turns_and_tokens() {
        let l = |min: i64, kind: &str, p: Value| format!(r#"{{"timestamp":"{}","type":"{kind}","payload":{p}}}"#, at(min));
        let meta = |src: Value| l(0, "session_meta", json!({"id": "c1", "cwd": "/x/乙", "originator": "Codex Desktop", "source": src}));
        let count = |min: i64, n: u64, all: u64| l(min, "event_msg", json!({"type": "token_count", "info": {"total_token_usage": {"input_tokens": all, "output_tokens": 0}, "last_token_usage": {"input_tokens": n, "cached_input_tokens": n / 2, "output_tokens": 0}}}));
        let said = |min: i64, s: &str| l(min, "event_msg", json!({"type": "item_completed", "item": {"type": "UserMessage", "content": [{"type": "text", "text": s}]}}));
        let ev = |min: i64, k: &str| l(min, "event_msg", json!({"type": k}));
        let lines = [meta(json!("vscode")), ev(1, "task_started"), l(1, "turn_context", json!({"model": "gpt-6.2-sol"})), said(1, "看看"), count(3, 100, 100), count(3, 100, 100), ev(4, "task_complete"),
            ev(10, "task_started"), said(10, "再来"), count(12, 50, 150), ev(13, "task_complete")];
        let v = day(vec![log("", None, true, &lines)], None);
        let t = &v["threads"][0];
        assert_eq!((t["tokens"].as_i64(), t["model"].as_str(), t["asks"].as_i64(), t["project"].as_str()), (Some(150), Some("gpt-6.2-sol"), Some(2), Some("乙")));
        assert_eq!((mins(&t["work"]), mins(&t["wait"])), (vec![(1, 4), (10, 13)], vec![(4, 10)]));
        // codex exec 跑的不算
        assert_eq!(day(vec![log("", None, true, &[&[meta(json!("exec"))], &lines[1..]].concat())], None)["threads"], json!([]));
    }

    #[test]
    fn peak_and_minus() {
        assert_eq!(peak(&[vec![(0, 10), (20, 30)], vec![(5, 10)], vec![(10, 12)]]), (2, Some(5)));
        assert_eq!(minus(vec![(0, 100)], &[(10, 20), (90, 120)]), vec![(0, 10), (20, 90)]);
        assert_eq!(project(&["/private/tmp/a", "/Users/x/work/repo/.cache/wt/fix"]), "repo");
    }
}
