//! 一天的指标：从外壳给的当天汇总（字段同 get_day，见 src-tauri/COMMANDS.md）算出每天文件里的数。
//! 时长一律用汇总里已经算好的（在电脑前、手机、睡眠……），这里不重算；只在汇总之上做划分（深度块、21 点以后、娱乐类）。

use crate::registry;
use chrono::{DateTime, Duration, FixedOffset, NaiveDate, TimeZone, Timelike, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};

/// 深度块：同一个项目连续至少这么久（分钟）
pub const DEEP_MIN: f64 = 45.0;
/// 在电脑前的两段隔不到这么久（秒）算连着
pub const JOIN_GAP: f64 = 5.0 * 60.0;
/// 看不出项目的一段超过这么久（秒）打断连续（摘要缺了，不知道在做什么）
pub const UNKNOWN_MAX: f64 = 30.0 * 60.0;
/// 不到这么久（秒）的在电脑前区间算碎片
pub const FRAGMENT_SEC: f64 = 15.0 * 60.0;
/// 摘要里一个项目占到这么多才算这段的主项目，否则这段算「混合」
pub const MAIN_SHARE: f64 = 0.5;
/// 晚上：18 点到次日 5 点（深度块的时段轴用）
pub const NIGHT_FROM: u32 = 18;
pub const NIGHT_TO: u32 = 5;
/// 21 点以后算晚（同日总结和今天页的「硬停」）
pub const LATE_FROM: u32 = 21;
/// 对话的人：当天说话至少这么久（秒）才算一个人
pub const PERSON_MIN_SEC: f64 = 5.0 * 60.0;
/// 不到 1 分钟就放下的拿起算短时拿起（同今天页「零碎」）
pub const BRIEF_SEC: f64 = 60.0;

/// 手机娱乐类 app（短视频、视频、直播、小说、信息流、游戏）：bundle id 或包名里含这些（小写）
const ENTERTAINMENT: &[&str] = &[
    "aweme",
    "musically",
    "tiktok",
    "xingin",
    "dragon.read",
    "bili",
    "kuaishou",
    "gifmaker",
    "weibo",
    "youtube",
    "qqlive",
    "youku",
    "iqiyi",
    "netflix",
    "douyu",
    "huya",
    "mgtv",
    "xigua",
    "zhihu",
    "reddit",
    "instagram",
    "twitter",
    "com.atebits",
    "smoba",
    "tmgp",
    "mihoyo",
    "supercell",
    "netease.g",
    "game",
];
/// 沟通类 app（聊天、邮件、会议）：bundle id、包名或 app 名里含这些（小写）
pub const COMM: &[&str] = &[
    "com.tencent.xin",
    "com.tencent.mm",
    "wechat",
    "微信",
    "lark",
    "feishu",
    "飞书",
    "wework",
    "企业微信",
    "dingtalk",
    "钉钉",
    "mobileqq",
    "com.tencent.qq",
    "tencent.qq",
    "com.apple.mobilesms",
    "com.apple.ichat",
    "messages",
    "信息",
    "telegram",
    "whatsapp",
    "slack",
    "discord",
    "com.apple.mobilephone",
    "facetime",
    "zoom",
    "tencent.meeting",
    "腾讯会议",
    "com.apple.mail",
    "mobilemail",
    "outlook",
    "邮件",
    "mail",
];

/// 手机上这个 app 算不算消遣
pub fn is_entertainment(id: &str) -> bool {
    has_any(id, ENTERTAINMENT)
}

pub fn has_any(s: &str, keys: &[&str]) -> bool {
    let s = s.to_lowercase();
    keys.iter().any(|k| s.contains(k))
}

/// 一条规矩这天的对照结果（外壳用今天页的同一套规则算好）：ok＝None 是算不出
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RuleResult {
    pub text: String,
    pub ok: Option<bool>,
}

/// 一天的输入：外壳从今天页、日总结用的同一份汇总里取出来
#[derive(Clone, Debug, Default)]
pub struct DayInput {
    pub date: NaiveDate,
    /// 这天的本地时区（分钟，东八区 480）
    pub offset_min: i32,
    /// 电脑：{active_sec, first, last, switches, active_hours, spans, apps}，没有为 None
    pub computer: Option<Value>,
    /// 当天的时间线分段（get_day 的 segments：10 分钟／小时摘要带 parts）
    pub segments: Vec<Value>,
    /// 时间花在哪（get_day 的 work：domains、tagged_sec）
    pub work: Option<Value>,
    pub phone: Option<Value>,
    pub health: Option<Value>,
    pub places: Option<Value>,
    pub speech: Option<Value>,
    /// 规矩对照；没写规矩为 None
    pub rules: Option<Vec<RuleResult>>,
    /// 日总结的一句话
    pub line: Option<String>,
    /// 每小时摘要的标题（给解读层的原料）
    pub hour_titles: Vec<String>,
    /// 次日 0–5 点在电脑前的区间（算这天最后一次用电脑）
    pub next_dawn: Vec<(DateTime<Utc>, DateTime<Utc>)>,
    /// 次日 0–5 点用手机的会话（get_day 的 phone.sessions 原样；算这天最后一次用设备）
    pub next_dawn_phone: Vec<Value>,
}

/// 每天文件（profile/metrics/YYYY-MM-DD.json）
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DayMetrics {
    pub v: u32,
    pub date: String,
    pub offset_min: i32,
    /// 每个数据源这天有没有
    pub sources: BTreeMap<String, bool>,
    /// 每天的数；null＝缺（断档或这天没有这种数据），不是 0
    pub values: BTreeMap<String, Option<f64>>,
    /// 每天的表：{名字: 数}；没有这种数据时不写
    pub maps: BTreeMap<String, BTreeMap<String, f64>>,
    /// 解读层（兴趣与想法）的原料：一句话、小时摘要标题、项目
    pub material: Value,
    /// 和自己过去 90 天比（每个平均型指标一项），见 period::day_baseline
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub baseline: BTreeMap<String, crate::period::Baseline>,
}

impl DayMetrics {
    pub fn get(&self, id: &str) -> Option<f64> {
        self.values.get(id).copied().flatten()
    }
    pub fn has_source(&self, s: &str) -> bool {
        self.sources.get(s).copied().unwrap_or(false)
    }
    /// 这天有没有任何数据
    pub fn any(&self) -> bool {
        self.sources.values().any(|x| *x)
    }
}

fn iso(v: &Value) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(v.as_str()?)
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64()
}

struct Ctx {
    tz: FixedOffset,
    start: DateTime<Utc>,
}

impl Ctx {
    fn new(date: NaiveDate, offset_min: i32) -> Ctx {
        let tz =
            FixedOffset::east_opt(offset_min * 60).unwrap_or(FixedOffset::east_opt(0).unwrap());
        let start = tz
            .from_local_datetime(&date.and_hms_opt(0, 0, 0).unwrap())
            .unwrap()
            .with_timezone(&Utc);
        Ctx { tz, start }
    }
    fn at(&self, h: u32) -> DateTime<Utc> {
        self.start + Duration::hours(h as i64)
    }
    fn end(&self) -> DateTime<Utc> {
        self.start + Duration::days(1)
    }
    /// 距当天 0 点的分钟（前一天晚上为负）
    fn clock(&self, t: DateTime<Utc>) -> f64 {
        (t - self.start).num_seconds() as f64 / 60.0
    }
    fn hour(&self, t: DateTime<Utc>) -> u32 {
        t.with_timezone(&self.tz).hour()
    }
    fn is_night(&self, t: DateTime<Utc>) -> bool {
        let h = self.hour(t);
        h >= NIGHT_FROM || h < NIGHT_TO
    }
}

fn overlap(a: DateTime<Utc>, b: DateTime<Utc>, from: DateTime<Utc>, to: DateTime<Utc>) -> f64 {
    (b.min(to) - a.max(from)).num_milliseconds().max(0) as f64 / 1000.0
}

/// 一段时间线分段的主项目
#[derive(Clone, Debug, PartialEq)]
enum Label {
    /// 没有摘要，或摘要里看不出项目：并进前后的块
    Unknown,
    /// 几件事混着，谁都不到一半，或在消遣：打断连续，不算深度块
    Mixed,
    Project(String),
}

const LEISURE: &str = "\u{0}消遣";

fn label_of(seg: &Value) -> Label {
    let parts = match seg["parts"].as_array() {
        Some(p) if !p.is_empty() => p,
        _ => return Label::Unknown,
    };
    let mut by: BTreeMap<String, f64> = BTreeMap::new();
    for x in parts {
        // 消遣（影音、刷信息流、游戏）和为了休闲的不算专注：归成一类，占多数时这段不进深度块
        let leisure = x["domain"] == "休闲"
            || ["影音", "刷信息流", "游戏", "消遣"].contains(&x["activity"].as_str().unwrap_or(""));
        let key = if leisure {
            LEISURE.to_string()
        } else {
            x["project"].as_str().unwrap_or("").to_string()
        };
        *by.entry(key).or_default() += x["share"].as_f64().unwrap_or(0.0);
    }
    let (name, share) = by
        .into_iter()
        .fold((String::new(), 0.0), |a, b| if b.1 > a.1 { b } else { a });
    if share < MAIN_SHARE || name == LEISURE {
        Label::Mixed
    } else if name.is_empty() {
        Label::Unknown
    } else {
        Label::Project(name)
    }
}

/// 一块：同一个项目（或看不出项目）连续在电脑前
#[derive(Clone, Debug)]
pub struct Block {
    pub start: DateTime<Utc>,
    pub end: DateTime<Utc>,
    pub project: Option<String>,
    /// 混合、消遣或长时间看不出项目：不算专注
    pub mixed: bool,
}

impl Block {
    /// 算不算专注的块：有明确的项目，不是混合或消遣
    pub fn counts(&self) -> bool {
        !self.mixed && self.project.is_some()
    }

    pub fn minutes(&self) -> f64 {
        (self.end - self.start).num_seconds() as f64 / 60.0
    }
}

/// 在电脑前的区间（隔不到 JOIN_GAP 的并起来）
fn joined_spans(computer: &Value) -> Vec<(DateTime<Utc>, DateTime<Utc>)> {
    let mut spans: Vec<(DateTime<Utc>, DateTime<Utc>)> = computer["spans"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| Some((iso(&x[0])?, iso(&x[1])?)))
        .filter(|(a, b)| b > a)
        .collect();
    spans.sort();
    let mut out: Vec<(DateTime<Utc>, DateTime<Utc>)> = vec![];
    for (a, b) in spans {
        match out.last_mut() {
            Some(l) if (a - l.1).num_seconds() as f64 <= JOIN_GAP => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// 把在电脑前的区间按摘要的主项目切成块。某时刻的项目取覆盖它的最短一份摘要（10 分钟的比小时的细）；
/// 看不出项目的部分并进当前块，混合的部分自成一块（不算深度块）
pub fn blocks(computer: &Value, segments: &[Value]) -> Vec<Block> {
    let segs: Vec<(DateTime<Utc>, DateTime<Utc>, Label)> = segments
        .iter()
        .filter(|s| s["kind"] != "idle" && s["kind"] != "6h" && s["source"] != "raw")
        .filter_map(|s| Some((iso(&s["start"])?, iso(&s["end"])?, label_of(s))))
        .filter(|(a, b, _)| b > a)
        .collect();
    let label_at = |t: DateTime<Utc>| -> Label {
        segs.iter()
            .filter(|(a, b, _)| *a <= t && t < *b)
            .min_by_key(|(a, b, _)| *b - *a)
            .map(|x| x.2.clone())
            .unwrap_or(Label::Unknown)
    };
    let mut out = vec![];
    for (a, b) in joined_spans(computer) {
        // 区间内摘要的边界
        let mut cuts: BTreeSet<DateTime<Utc>> = BTreeSet::from([a, b]);
        for (s, e, _) in &segs {
            for t in [*s, *e] {
                if t > a && t < b {
                    cuts.insert(t);
                }
            }
        }
        let cuts: Vec<DateTime<Utc>> = cuts.into_iter().collect();
        let mut cur: Option<Block> = None;
        for w in cuts.windows(2) {
            let (p, q) = (w[0], w[1]);
            match label_at(p) {
                // 看不出项目的一小段并进当前块；超过 UNKNOWN_MAX 的（多半是摘要缺了）打断，自成不算数的一块
                Label::Unknown if (q - p).num_seconds() as f64 > UNKNOWN_MAX => {
                    if let Some(c) = cur.take() {
                        out.push(c);
                    }
                    out.push(Block {
                        start: p,
                        end: q,
                        project: None,
                        mixed: true,
                    });
                }
                Label::Unknown => match cur.as_mut() {
                    Some(c) if !c.mixed => c.end = q,
                    _ => {
                        if let Some(c) = cur.take() {
                            out.push(c);
                        }
                        cur = Some(Block {
                            start: p,
                            end: q,
                            project: None,
                            mixed: false,
                        });
                    }
                },
                Label::Mixed => match cur.as_mut() {
                    Some(c) if c.mixed => c.end = q,
                    _ => {
                        if let Some(c) = cur.take() {
                            out.push(c);
                        }
                        cur = Some(Block {
                            start: p,
                            end: q,
                            project: None,
                            mixed: true,
                        });
                    }
                },
                Label::Project(name) => match cur.as_mut() {
                    Some(c)
                        if !c.mixed
                            && (c.project.is_none() || c.project.as_deref() == Some(&name)) =>
                    {
                        c.end = q;
                        c.project = Some(name);
                    }
                    _ => {
                        if let Some(c) = cur.take() {
                            out.push(c);
                        }
                        cur = Some(Block {
                            start: p,
                            end: q,
                            project: Some(name),
                            mixed: false,
                        });
                    }
                },
            }
        }
        out.extend(cur);
    }
    out
}

/// 算一天的指标。没有任何数据源时也返回（全是缺），由调用方决定写不写
pub fn compute_day(inp: &DayInput) -> DayMetrics {
    let cx = Ctx::new(inp.date, inp.offset_min);
    let mut v: BTreeMap<String, Option<f64>> = registry::day_ids()
        .into_iter()
        .map(|k| (k.to_string(), None))
        .collect();
    let mut maps: BTreeMap<String, BTreeMap<String, f64>> = BTreeMap::new();
    let set = |v: &mut BTreeMap<String, Option<f64>>, k: &str, x: Option<f64>| {
        v.insert(k.to_string(), x.filter(|x| x.is_finite()));
    };

    let computer = inp
        .computer
        .as_ref()
        .filter(|c| c["active_sec"].as_f64().is_some());
    let segments_tagged = inp.segments.iter().any(|s| {
        s["parts"]
            .as_array()
            .map(|p| !p.is_empty())
            .unwrap_or(false)
    });
    let phone = inp
        .phone
        .as_ref()
        .filter(|p| p["total_sec"].as_f64().is_some());
    let health = inp.health.as_ref();
    let sleep = health
        .map(|h| &h["sleep"])
        .filter(|s| s["asleep_sec"].as_f64().is_some() || iso(&s["start"]).is_some());
    let places = inp
        .places
        .as_ref()
        .and_then(|p| p["visits"].as_array())
        .filter(|v| !v.is_empty());
    let speech = inp.speech.as_ref().filter(|s| {
        s["conversations"]
            .as_array()
            .map(|c| !c.is_empty())
            .unwrap_or(false)
            || s["recorded_sec"].as_f64().unwrap_or(0.0) > 0.0
    });
    let rules = inp.rules.as_ref().filter(|r| !r.is_empty());

    let mut sources = BTreeMap::new();
    sources.insert("computer".to_string(), computer.is_some());
    sources.insert("summary".to_string(), computer.is_some() && segments_tagged);
    sources.insert("phone".to_string(), phone.is_some());
    sources.insert("health".to_string(), health.is_some());
    sources.insert("rules".to_string(), rules.is_some());
    sources.insert("places".to_string(), places.is_some());
    sources.insert("speech".to_string(), speech.is_some());
    sources.insert("direction".to_string(), false);

    // ---------- 电脑 ----------
    if let Some(c) = computer {
        let active = num(&c["active_sec"]).unwrap_or(0.0);
        set(&mut v, "time.computer_sec", Some(active));
        let spans: Vec<(DateTime<Utc>, DateTime<Utc>)> = c["spans"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|x| Some((iso(&x[0])?, iso(&x[1])?)))
            .collect();
        // 老的数据包没有 spans，只有 first、last（本地 HH:MM）
        let hhmm = |k: &str| {
            c[k].as_str()
                .and_then(|x| chrono::NaiveTime::parse_from_str(x, "%H:%M").ok())
                .map(|t| (t.hour() * 60 + t.minute()) as f64)
        };
        // 一天按 5 点分界：第一次＝5 点以后最早的开始（熬到凌晨的不算这天起来），
        // 最后一次＝这天的最后结束，次日 5 点前还接着用的算到次日（分钟数超过 1440）
        let morning = spans
            .iter()
            .map(|x| x.0)
            .filter(|t| *t >= cx.at(NIGHT_TO))
            .min()
            .or_else(|| spans.iter().map(|x| x.0).min());
        let next = cx.end() + Duration::hours(NIGHT_TO as i64);
        let last = spans
            .iter()
            .map(|x| x.1)
            .chain(
                inp.next_dawn
                    .iter()
                    .filter(|(a, _)| *a < next)
                    .map(|(_, b)| (*b).min(next)),
            )
            .max();
        set(
            &mut v,
            "rhythm.first_computer",
            morning.map(|t| cx.clock(t)).or_else(|| hhmm("first")),
        );
        set(
            &mut v,
            "rhythm.last_computer",
            last.map(|t| cx.clock(t)).or_else(|| hhmm("last")),
        );
        set(&mut v, "focus.switches", num(&c["switches"]));
        set(&mut v, "focus.active_hours", Some(active / 3600.0));
        let frag: f64 = joined_spans(c)
            .iter()
            .map(|(a, b)| (*b - *a).num_seconds() as f64)
            .filter(|s| *s < FRAGMENT_SEC)
            .sum();
        set(
            &mut v,
            "focus.fragment_sec",
            (!spans.is_empty()).then_some(frag),
        );
        if segments_tagged {
            let tagged = inp
                .work
                .as_ref()
                .and_then(|w| num(&w["tagged_sec"]))
                .unwrap_or(0.0);
            set(&mut v, "time.tagged_sec", Some(tagged.min(active)));
            // 没有 spans（老的数据包）分不出块：专注的块读数记缺
            let bl = if spans.is_empty() {
                None
            } else {
                Some(blocks(c, &inp.segments))
            };
            if let Some(bl) = bl {
                let eligible: Vec<&Block> = bl.iter().filter(|b| b.counts()).collect();
                let deep: Vec<&&Block> = eligible
                    .iter()
                    .filter(|b| b.minutes() >= DEEP_MIN)
                    .collect();
                set(&mut v, "focus.deep_blocks", Some(deep.len() as f64));
                set(
                    &mut v,
                    "focus.deep_min",
                    Some(deep.iter().map(|b| b.minutes()).sum()),
                );
                set(
                    &mut v,
                    "focus.longest_block_min",
                    Some(eligible.iter().map(|b| b.minutes()).fold(0.0, f64::max)),
                );
                // 深度块按小时摊开
                let mut hours: BTreeMap<String, f64> = BTreeMap::new();
                let mut night = 0.0;
                for b in &deep {
                    let mut t = b.start;
                    while t < b.end {
                        let next = (t + Duration::minutes(1)).min(b.end);
                        let mins = (next - t).num_seconds() as f64 / 60.0;
                        *hours.entry(format!("{:02}", cx.hour(t))).or_default() += mins;
                        if cx.is_night(t) {
                            night += mins;
                        }
                        t = next;
                    }
                }
                set(&mut v, "focus.deep_night_min", Some(night));
                maps.insert(
                    "focus.deep_hours".into(),
                    hours
                        .into_iter()
                        .map(|(k, x)| (k, (x * 10.0).round() / 10.0))
                        .collect(),
                );
            }
            // 领域、项目（work 已按别名归并）
            if let Some(w) = &inp.work {
                let mut doms = BTreeMap::new();
                let mut projs = BTreeMap::new();
                for d in w["domains"].as_array().into_iter().flatten() {
                    let dn = d["name"].as_str().unwrap_or("").to_string();
                    doms.insert(dn, num(&d["sec"]).unwrap_or(0.0));
                    for p in d["children"].as_array().into_iter().flatten() {
                        let pn = p["name"].as_str().unwrap_or("");
                        if pn != "未归项目" && !pn.is_empty() {
                            *projs.entry(pn.to_string()).or_insert(0.0) +=
                                num(&p["sec"]).unwrap_or(0.0);
                        }
                    }
                }
                maps.insert("time.domains".into(), doms);
                maps.insert("time.projects".into(), projs);
            }
        }
    }

    // ---------- 21 点以后、凌晨（电脑＋手机） ----------
    if computer.is_some() || phone.is_some() {
        let mut late = 0.0;
        let mut dawn = 0.0;
        if let Some(c) = computer {
            let spans = c["spans"].as_array().cloned().unwrap_or_default();
            for x in &spans {
                if let (Some(a), Some(b)) = (iso(&x[0]), iso(&x[1])) {
                    late += overlap(a, b, cx.at(LATE_FROM), cx.end());
                    dawn += overlap(a, b, cx.start, cx.at(NIGHT_TO));
                }
            }
            if spans.is_empty() {
                // 老的数据包：按每小时的秒数
                let h = |k: u32| c["active_hours"][format!("{k:02}")].as_f64().unwrap_or(0.0);
                late += (LATE_FROM..24).map(h).sum::<f64>();
                dawn += (0..NIGHT_TO).map(h).sum::<f64>();
            }
        }
        if let Some(p) = phone {
            // 手机的会话里每个 app 的秒数按会话的起止均摊（同规矩对照）
            for s in p["sessions"].as_array().into_iter().flatten() {
                if let (Some(a), Some(b)) = (iso(&s["start"]), iso(&s["end"])) {
                    let span = ((b - a).num_seconds().max(1)) as f64;
                    let sec = num(&s["sec"]).unwrap_or(0.0);
                    late += overlap(a, b, cx.at(LATE_FROM), cx.end()) / span * sec;
                    dawn += overlap(a, b, cx.start, cx.at(NIGHT_TO)) / span * sec;
                }
            }
        }
        set(&mut v, "rhythm.late_sec", Some(late.round()));
        set(&mut v, "rhythm.dawn_sec", Some(dawn.round()));
    }

    // ---------- 手机 ----------
    if let Some(p) = phone {
        set(&mut v, "phone.total_sec", num(&p["total_sec"]));
        set(&mut v, "phone.pickups", num(&p["pickups"]));
        let mut ent = 0.0;
        let (mut night, mut brief) = (0.0, 0.0);
        let sessions = p["sessions"].as_array().cloned().unwrap_or_default();
        for s in &sessions {
            for a in s["apps"].as_array().into_iter().flatten() {
                if is_entertainment(a["bundle_id"].as_str().unwrap_or("")) {
                    ent += num(&a["sec"]).unwrap_or(0.0);
                }
            }
            let count = num(&s["count"]).unwrap_or(1.0);
            if let Some(a) = iso(&s["start"]) {
                let h = cx.hour(a);
                if h >= LATE_FROM || h < NIGHT_TO {
                    night += count;
                }
            }
            if s["kind"] == "brief" {
                brief += count;
            } else if num(&s["sec"]).unwrap_or(0.0) < BRIEF_SEC {
                brief += 1.0;
            }
        }
        if sessions.is_empty() {
            // 老的汇总没有会话：娱乐类按 app 合计算，夜间、短时拿起算不出
            for a in p["apps"].as_array().into_iter().flatten() {
                if is_entertainment(a["bundle_id"].as_str().unwrap_or("")) {
                    ent += num(&a["sec"]).unwrap_or(0.0);
                }
            }
        } else {
            set(&mut v, "phone.night_pickups", Some(night));
            set(&mut v, "phone.brief_pickups", Some(brief));
        }
        set(&mut v, "phone.entertainment_sec", Some(ent));
    }

    // ---------- 沟通类 app（电脑＋手机） ----------
    if computer.is_some() || phone.is_some() {
        let mut comm = 0.0;
        if let Some(c) = computer {
            for a in c["apps"].as_array().into_iter().flatten() {
                let key = format!(
                    "{} {}",
                    a["name"].as_str().unwrap_or(""),
                    a["bundle_id"].as_str().unwrap_or("")
                );
                if has_any(&key, COMM) {
                    comm += num(&a["sec"]).unwrap_or(0.0);
                }
            }
        }
        if let Some(p) = phone {
            let sessions = p["sessions"].as_array().cloned().unwrap_or_default();
            let apps: Vec<Value> = if sessions.is_empty() {
                p["apps"].as_array().cloned().unwrap_or_default()
            } else {
                sessions
                    .iter()
                    .flat_map(|s| s["apps"].as_array().cloned().unwrap_or_default())
                    .collect()
            };
            for a in apps {
                let key = format!(
                    "{} {}",
                    a["name"].as_str().unwrap_or(""),
                    a["bundle_id"].as_str().unwrap_or("")
                );
                if has_any(&key, COMM) {
                    comm += num(&a["sec"]).unwrap_or(0.0);
                }
            }
        }
        set(&mut v, "social.comm_app_sec", Some(comm.round()));
    }

    // ---------- 最后一次用设备（电脑或手机） ----------
    // 手机只算正经用了的会话（不到 1 分钟的拿起，比如半夜看一眼时间，不算没睡）；
    // 当天 5 点以前的会话归前一天，次日 5 点前的归这天（分钟数超过 1440）
    {
        let next = cx.end() + Duration::hours(NIGHT_TO as i64);
        let real = |s: &&Value| s["kind"] != "brief" && num(&s["sec"]).unwrap_or(0.0) >= BRIEF_SEC;
        let phone_last = phone
            .and_then(|p| p["sessions"].as_array())
            .into_iter()
            .flatten()
            .filter(real)
            .filter_map(|s| Some((iso(&s["start"])?, iso(&s["end"])?)))
            .filter(|(a, _)| *a >= cx.at(NIGHT_TO))
            .chain(
                inp.next_dawn_phone
                    .iter()
                    .filter(real)
                    .filter_map(|s| Some((iso(&s["start"])?, iso(&s["end"])?)))
                    .filter(|(a, _)| *a < next),
            )
            .map(|(_, b)| cx.clock(b.min(next)))
            .fold(None, |m: Option<f64>, x| Some(m.map_or(x, |m| m.max(x))));
        let comp_last = v.get("rhythm.last_computer").copied().flatten();
        let last = match (comp_last, phone_last) {
            (Some(a), Some(b)) => Some(a.max(b)),
            (a, b) => a.or(b),
        };
        set(&mut v, "rhythm.last_use", last);
        set(
            &mut v,
            "rhythm.past_midnight",
            last.map(|x| if x > 1440.0 { 1.0 } else { 0.0 }),
        );
    }

    // ---------- 身体、节律（健康） ----------
    if let Some(h) = health {
        if let Some(s) = sleep {
            set(&mut v, "body.sleep_sec", num(&s["asleep_sec"]));
            set(
                &mut v,
                "rhythm.sleep_onset",
                iso(&s["start"]).map(|t| cx.clock(t)),
            );
            set(&mut v, "rhythm.wake", iso(&s["end"]).map(|t| cx.clock(t)));
        }
        set(&mut v, "body.steps", num(&h["activity"]["steps"]));
        set(
            &mut v,
            "body.exercise_min",
            num(&h["activity"]["exercise_min"]),
        );
        set(&mut v, "body.resting_hr", num(&h["heart"]["resting"]));
        let moods: Vec<f64> = h["moods"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| num(&m["valence"]))
            .collect();
        set(
            &mut v,
            "body.mood",
            (!moods.is_empty()).then(|| moods.iter().sum::<f64>() / moods.len() as f64),
        );
    }

    // ---------- 规矩 ----------
    if let Some(rs) = rules {
        let judged: Vec<&RuleResult> = rs.iter().filter(|r| r.ok.is_some()).collect();
        if !judged.is_empty() {
            set(&mut v, "rules.judged", Some(judged.len() as f64));
            set(
                &mut v,
                "rules.kept",
                Some(judged.iter().filter(|r| r.ok == Some(true)).count() as f64),
            );
            maps.insert(
                "rules.by_rule".into(),
                judged
                    .iter()
                    .map(|r| (r.text.clone(), if r.ok == Some(true) { 1.0 } else { 0.0 }))
                    .collect(),
            );
        }
    }

    // ---------- 地点 ----------
    if let Some(visits) = places {
        let mut keys: BTreeMap<String, f64> = BTreeMap::new();
        let (mut home, mut work, mut out) = (0.0, 0.0, 0.0);
        for x in visits {
            let Some(a) = iso(&x["start"]) else { continue };
            // 还没离开的算到这天结束（汇总里 end 为 null）
            let b = iso(&x["end"]).unwrap_or(cx.end());
            let sec = overlap(a, b, cx.start, cx.end());
            if sec <= 0.0 {
                continue;
            }
            match x["type"].as_str() {
                Some("home") => home += sec,
                Some("work") => work += sec,
                _ => out += sec,
            }
            *keys.entry(place_key(x)).or_default() += sec;
        }
        if !keys.is_empty() {
            set(&mut v, "place.count", Some(keys.len() as f64));
            set(&mut v, "place.home_sec", Some(home.round()));
            set(&mut v, "place.work_sec", Some(work.round()));
            set(&mut v, "place.out_sec", Some(out.round()));
            set(&mut v, "place.total_sec", Some((home + work + out).round()));
            maps.insert(
                "place.keys".into(),
                keys.into_iter().map(|(k, s)| (k, s.round())).collect(),
            );
        }
    }

    // ---------- 关系（录音转写） ----------
    if let Some(s) = speech {
        set(&mut v, "social.talk_sec", num(&s["talk_sec"]));
        set(&mut v, "social.self_talk_sec", num(&s["self_sec"]));
        let people = s["speakers_sec"]
            .as_object()
            .map(|m| {
                // 转写的「他人N」是按段分的，同一个人会拆成好几个；只数当天说了 5 分钟以上的
                m.iter()
                    .filter(|(k, x)| {
                        *k != "未辨"
                            && Some(k.as_str()) != s["self"].as_str()
                            && x.as_f64().unwrap_or(0.0) >= PERSON_MIN_SEC
                    })
                    .count()
            })
            .unwrap_or(0);
        set(&mut v, "social.people", Some(people as f64));
        set(
            &mut v,
            "social.conversations",
            Some(s["conversations"].as_array().map(|c| c.len()).unwrap_or(0) as f64),
        );
    }

    let material = json!({
        "line": inp.line,
        "hours": inp.hour_titles,
        "projects": maps.get("time.projects").map(|m| {
            let mut x: Vec<(&String, &f64)> = m.iter().collect();
            x.sort_by(|a, b| b.1.partial_cmp(a.1).unwrap());
            x.into_iter().take(5).map(|(k, _)| k.clone()).collect::<Vec<_>>()
        }).unwrap_or_default(),
    });
    DayMetrics {
        v: crate::VERSION,
        date: inp.date.format("%Y-%m-%d").to_string(),
        offset_min: inp.offset_min,
        sources,
        values: v,
        maps,
        material,
        baseline: BTreeMap::new(),
    }
}

/// 地点的名字：起过名的用名字，没起名的用约 200 米的格子（经纬度按 0.002 度取整）
fn place_key(x: &Value) -> String {
    if let Some(l) = x["label"].as_str().filter(|s| !s.is_empty()) {
        return l.to_string();
    }
    let g = |f: f64| ((f / 0.002).round() * 0.002 * 1000.0).round() / 1000.0;
    match (x["lat"].as_f64(), x["lon"].as_f64()) {
        (Some(a), Some(b)) => format!("@{:.3},{:.3}", g(a), g(b)),
        _ => x["name"].as_str().unwrap_or("?").to_string(),
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// 测试用：东八区某天 h:m 的 ISO（UTC）
    pub fn t(date: &str, h: i64, m: i64) -> String {
        let d = NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap();
        let s = Utc.from_utc_datetime(&d.and_hms_opt(0, 0, 0).unwrap()) - Duration::hours(8)
            + Duration::minutes(h * 60 + m);
        s.format("%Y-%m-%dT%H:%M:%SZ").to_string()
    }

    fn seg(date: &str, h: i64, m: i64, mins: i64, project: &str, share: f64) -> Value {
        json!({"start": t(date, h, m), "end": t(date, h, m + mins), "kind": format!("{mins}min"), "source": "beayy",
            "parts": [{"activity": "编码", "domain": "工作", "project": project, "share": share}, {"activity": "阅读", "domain": "成长", "project": "", "share": 1.0 - share}]})
    }

    pub fn sample(date: &str) -> DayInput {
        let d = NaiveDate::parse_from_str(date, "%Y-%m-%d").unwrap();
        // 09:00–10:10 一段（虚构项目「示例应用」），10:12–10:30 接着（隔 2 分钟算连着），20:00–21:30 一段写小说，23:00–23:10 碎片
        let spans = json!([
            [t(date, 9, 0), t(date, 10, 10)],
            [t(date, 10, 12), t(date, 10, 30)],
            [t(date, 20, 0), t(date, 21, 30)],
            [t(date, 23, 0), t(date, 23, 10)]
        ]);
        let mut segs = vec![];
        for k in 0..9 {
            segs.push(seg(date, 9, k * 10, 10, "示例应用", 0.9));
        }
        for k in 0..9 {
            segs.push(seg(date, 20, k * 10, 10, "写小说", 0.8));
        }
        DayInput {
            date: d,
            offset_min: 480,
            computer: Some(
                json!({"active_sec": 3.0 * 3600.0, "switches": 60, "spans": spans,
                "apps": [{"name": "飞书", "bundle_id": "com.electron.lark", "sec": 600}, {"name": "编辑器", "bundle_id": "com.example.editor", "sec": 9000}]}),
            ),
            segments: segs,
            work: Some(
                json!({"tagged_sec": 9000, "domains": [{"name": "工作", "sec": 5000, "children": [{"name": "示例应用", "sec": 5000}]}, {"name": "成长", "sec": 4000, "children": [{"name": "写小说", "sec": 3500}, {"name": "未归项目", "sec": 500}]}]}),
            ),
            phone: Some(json!({"total_sec": 7200, "pickups": 40, "sessions": [
                {"start": t(date, 8, 0), "end": t(date, 8, 30), "sec": 1800, "kind": "session", "count": 1, "apps": [{"bundle_id": "com.ss.iphone.ugc.Aweme", "name": "短视频", "sec": 1800}]},
                {"start": t(date, 12, 0), "end": t(date, 12, 20), "sec": 30, "kind": "brief", "count": 3, "apps": [{"bundle_id": "com.tencent.xin", "name": "微信", "sec": 30}]},
                {"start": t(date, 22, 0), "end": t(date, 22, 40), "sec": 2400, "kind": "session", "count": 1, "apps": [{"bundle_id": "com.example.reader", "name": "阅读器", "sec": 2400}]},
                {"start": t(date, 1, 0), "end": t(date, 1, 1), "sec": 20, "kind": "session", "count": 1, "apps": [{"bundle_id": "com.tencent.xin", "name": "微信", "sec": 20}]}
            ]})),
            health: Some(
                json!({"sleep": {"start": t(date, -1, 0), "end": t(date, 7, 0), "asleep_sec": 7.5 * 3600.0}, "activity": {"steps": 6000, "exercise_min": 20}, "heart": {"resting": 60}, "moods": [{"valence": 0.5}, {"valence": 0.1}]}),
            ),
            places: Some(json!({"visits": [
                {"start": t(date, -10, 0), "end": t(date, 8, 30), "label": "家", "type": "home", "lat": 30.0, "lon": 120.0},
                {"start": t(date, 9, 0), "end": t(date, 18, 0), "label": "公司", "type": "work", "lat": 30.1, "lon": 120.1},
                {"start": t(date, 18, 30), "end": t(date, 19, 30), "label": null, "type": null, "lat": 30.2001, "lon": 120.2001},
                {"start": t(date, 20, 0), "end": null, "label": "家", "type": "home", "lat": 30.0, "lon": 120.0}
            ]})),
            speech: None,
            rules: Some(vec![
                RuleResult {
                    text: "21:00 以后不用电脑".into(),
                    ok: Some(false),
                },
                RuleResult {
                    text: "手机每天不超过 3 小时".into(),
                    ok: Some(true),
                },
                RuleResult {
                    text: "看不懂的规矩".into(),
                    ok: None,
                },
            ]),
            line: Some("示例的一句话".into()),
            hour_titles: vec!["09:00 写示例应用".into()],
            next_dawn: vec![],
            next_dawn_phone: vec![],
        }
    }

    #[test]
    fn day_metrics_from_sample() {
        let m = compute_day(&sample("2026-03-02"));
        let g = |k: &str| m.get(k);
        assert_eq!(g("time.computer_sec"), Some(10800.0));
        assert_eq!(g("rhythm.first_computer"), Some(540.0));
        assert_eq!(g("rhythm.last_computer"), Some(23.0 * 60.0 + 10.0));
        // 手机 1:00 那次不到 1 分钟、又在 5 点前：不算；最后一次用设备＝电脑的 23:10
        assert_eq!(g("rhythm.last_use"), Some(23.0 * 60.0 + 10.0));
        assert_eq!(g("rhythm.past_midnight"), Some(0.0));
        // 09:00–10:30 连成一块（中间隔 2 分钟），项目一样 → 90 分钟深度块；20:00–21:30 写小说 90 分钟；23:00 的碎片 10 分钟没有摘要
        assert_eq!(g("focus.deep_blocks"), Some(2.0));
        assert_eq!(g("focus.deep_min"), Some(180.0));
        assert_eq!(g("focus.longest_block_min"), Some(90.0));
        assert_eq!(g("focus.deep_night_min"), Some(90.0));
        assert_eq!(g("focus.fragment_sec"), Some(600.0));
        assert_eq!(m.maps["focus.deep_hours"]["20"], 60.0);
        // 21 点以后：电脑 21:00–21:30 和 23:00–23:10 共 40 分钟，手机 22:00–22:40 共 40 分钟
        assert_eq!(g("rhythm.late_sec"), Some(4800.0));
        assert_eq!(g("rhythm.dawn_sec"), Some(20.0));
        assert_eq!(g("phone.entertainment_sec"), Some(1800.0));
        assert_eq!(g("phone.night_pickups"), Some(2.0));
        assert_eq!(g("phone.brief_pickups"), Some(4.0));
        assert_eq!(g("social.comm_app_sec"), Some(650.0));
        assert_eq!(g("rhythm.sleep_onset"), Some(-60.0));
        assert_eq!(g("rhythm.wake"), Some(420.0));
        assert!((g("body.mood").unwrap() - 0.3).abs() < 1e-9);
        assert_eq!(g("rules.judged"), Some(2.0));
        assert_eq!(g("rules.kept"), Some(1.0));
        assert_eq!(g("place.count"), Some(3.0));
        // 家：0–8:30 和 20:00–24:00
        assert_eq!(g("place.home_sec"), Some(12.5 * 3600.0));
        assert!(m.maps["place.keys"].contains_key("@30.200,120.200"));
        assert_eq!(m.maps["time.projects"].get("未归项目"), None);
        // 没有录音：关系的转写读数是缺，不是 0
        assert_eq!(m.values["social.talk_sec"], None);
        assert!(!m.has_source("speech"));
    }

    #[test]
    fn missing_sources_are_null_not_zero() {
        let inp = DayInput {
            date: NaiveDate::from_ymd_opt(2026, 3, 2).unwrap(),
            offset_min: 480,
            ..Default::default()
        };
        let m = compute_day(&inp);
        assert!(!m.any());
        assert!(m.values.values().all(|x| x.is_none()));
        assert!(m.values.contains_key("phone.total_sec"));
    }

    #[test]
    fn mixed_and_other_project_break_blocks() {
        let date = "2026-03-03";
        let computer = json!({"active_sec": 7200, "spans": [[t(date, 9, 0), t(date, 11, 0)]]});
        let mut segs = vec![];
        for k in 0..4 {
            segs.push(seg(date, 9, k * 10, 10, "甲", 1.0));
        }
        segs.push(json!({"start": t(date, 9, 40), "end": t(date, 9, 50), "kind": "10min", "source": "beayy", "parts": [{"project": "甲", "share": 0.4}, {"project": "乙", "share": 0.3}, {"project": "丙", "share": 0.3}]})); // 混合
        for k in 5..12 {
            segs.push(seg(date, 9, k * 10, 10, "乙", 1.0));
        }
        let b = blocks(&computer, &segs);
        let mins: Vec<(Option<String>, bool, f64)> = b
            .iter()
            .map(|x| (x.project.clone(), x.mixed, x.minutes()))
            .collect();
        assert_eq!(
            mins,
            vec![
                (Some("甲".into()), false, 40.0),
                (None, true, 10.0),
                (Some("乙".into()), false, 70.0)
            ]
        );
    }

    #[test]
    fn hourly_summary_and_finer_summary() {
        // 小时摘要说是「甲」，其中 10:20–10:30 有一份 10 分钟摘要说是「乙」：以细的为准
        let date = "2026-03-04";
        let computer = json!({"active_sec": 3600, "spans": [[t(date, 10, 0), t(date, 11, 0)]]});
        let segs = vec![
            seg(date, 10, 0, 60, "甲", 1.0),
            seg(date, 10, 20, 10, "乙", 1.0),
        ];
        let b = blocks(&computer, &segs);
        assert_eq!(b.len(), 3);
        assert_eq!(b[1].project.as_deref(), Some("乙"));
    }

    #[test]
    fn leisure_is_not_deep_and_late_night_counts_to_the_day() {
        let date = "2026-03-05";
        let mut inp = sample(date);
        // 20:00–21:30 改成打游戏
        for sg in inp.segments.iter_mut().skip(9) {
            sg["parts"] =
                json!([{"activity": "游戏", "domain": "休闲", "project": "某游戏", "share": 1.0}]);
        }
        // 次日 0:00–1:30 还在电脑前
        inp.next_dawn = vec![(
            iso(&json!(t(date, 24, 0))).unwrap(),
            iso(&json!(t(date, 25, 30))).unwrap(),
        )];
        // 次日 2:00–2:20 还在刷手机，2:30 看了一眼时间
        inp.next_dawn_phone = vec![
            json!({"start": t(date, 26, 0), "end": t(date, 26, 20), "sec": 1200, "kind": "session"}),
            json!({"start": t(date, 26, 30), "end": t(date, 26, 30), "sec": 10, "kind": "brief"}),
        ];
        let m = compute_day(&inp);
        assert_eq!(m.get("rhythm.last_use"), Some(26.0 * 60.0 + 20.0));
        assert_eq!(m.get("rhythm.past_midnight"), Some(1.0));
        assert_eq!(m.get("focus.deep_blocks"), Some(1.0));
        assert_eq!(m.get("focus.deep_night_min"), Some(0.0));
        assert_eq!(m.get("rhythm.last_computer"), Some(25.0 * 60.0 + 30.0));
        assert_eq!(m.get("rhythm.first_computer"), Some(540.0));
    }

    #[test]
    fn long_unknown_stretch_breaks_and_does_not_count() {
        let date = "2026-03-06";
        // 08:00–12:00 一直在电脑前，只有 11:00–12:00 有摘要（项目「甲」）
        let computer =
            json!({"active_sec": 4.0 * 3600.0, "spans": [[t(date, 8, 0), t(date, 12, 0)]]});
        let b = blocks(&computer, &[seg(date, 11, 0, 60, "甲", 1.0)]);
        let counted: Vec<f64> = b
            .iter()
            .filter(|x| x.counts())
            .map(|x| x.minutes())
            .collect();
        assert_eq!(counted, vec![60.0]);
    }
}
