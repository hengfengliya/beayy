//! 指标登记表：一个指标一行。
//!
//! 每行是一个「读数」（周、月、年汇总里出现的那个数）。它从每天的值（[`crate::day`] 算出来、存在每天文件里的 id）汇总而来，
//! 汇总方法见 [`Agg`]。界面和解读层按这张表认指标：维度、名字、单位、最少天数。

/// 维度（方案第一节的表）
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dim {
    /// 时间投向：时间给了什么
    Time,
    /// 节律：作息稳不稳
    Rhythm,
    /// 专注：注意力怎么用
    Focus,
    /// 手机：冲动和分心
    Phone,
    /// 身体
    Body,
    /// 言行一致：说的和做的差多少
    Integrity,
    /// 地点与探索：生活半径
    Place,
    /// 关系：和人的连接
    Social,
}

impl Dim {
    pub fn key(self) -> &'static str {
        match self {
            Dim::Time => "time",
            Dim::Rhythm => "rhythm",
            Dim::Focus => "focus",
            Dim::Phone => "phone",
            Dim::Body => "body",
            Dim::Integrity => "integrity",
            Dim::Place => "place",
            Dim::Social => "social",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Dim::Time => "时间投向",
            Dim::Rhythm => "节律",
            Dim::Focus => "专注",
            Dim::Phone => "手机",
            Dim::Body => "身体",
            Dim::Integrity => "言行一致",
            Dim::Place => "地点与探索",
            Dim::Social => "关系",
        }
    }
}

/// 一段日子里每天的值怎么汇成一个读数。参数是每天文件里的 id
#[derive(Clone, Copy, Debug)]
pub enum Agg {
    /// 有值的那些天取平均（缺的天跳过）
    Mean(&'static str),
    /// 有值的那些天的样本标准差
    Std(&'static str),
    /// 有值的那些天取最大
    Max(&'static str),
    /// 分子之和 ÷ 分母之和（两个都有值的天才算；分母合计为 0 不出读数）
    Ratio(&'static str, &'static str),
    /// 每天的 {名字: 秒} 加总，换成占比
    Share(&'static str),
    /// 同 Share，只留最多的 n 个
    TopShare(&'static str, usize),
    /// 每天的 {名字: 0 或 1}：每个名字取平均（规矩逐条的守住率）
    KeyMean(&'static str),
    /// 每天的 {时: 分钟} 加总，取最多的那个小时
    ArgMax(&'static str),
    /// 每天的 {名字: 秒}：这段日子里第一次出现的名字有几个（和这段之前的全部历史比）
    NewKeys(&'static str),
    /// 规矩全部守住（true）或有没守住（false）的最长连续天数；断档的一天打断连续
    Streak(bool),
    /// 现在没有这类数据，读数一律是「缺」
    Missing,
}

/// 登记表的一行
#[derive(Clone, Copy, Debug)]
pub struct Metric {
    pub id: &'static str,
    pub dim: Dim,
    pub name: &'static str,
    /// 怎么算（给人看的一句话）
    pub how: &'static str,
    /// 需要的数据源：computer（电脑）、summary（10 分钟摘要的项目标签）、phone、health、rules（规矩）、places（停留点）、speech（录音转写）、direction（方向里写的重点）
    pub sources: &'static [&'static str],
    /// 少于这么多天有数据，不出读数
    pub min_days: u32,
    /// 单位：sec 秒、min 分钟、clock 距当天 0 点的分钟（负数＝前一天晚上）、count 次数、ratio 0–1、per_hour 每小时次数、hour 钟点、steps 步、bpm 次/分、valence -1–1、days 天
    pub unit: &'static str,
    pub agg: Agg,
}

const fn m(
    id: &'static str,
    dim: Dim,
    name: &'static str,
    how: &'static str,
    sources: &'static [&'static str],
    min_days: u32,
    unit: &'static str,
    agg: Agg,
) -> Metric {
    Metric {
        id,
        dim,
        name,
        how,
        sources,
        min_days,
        unit,
        agg,
    }
}

use Agg::*;
use Dim::*;

const C: &[&str] = &["computer"];
const CS: &[&str] = &["computer", "summary"];
const S: &[&str] = &["summary"];
const P: &[&str] = &["phone"];
const CP: &[&str] = &["computer", "phone"];
const H: &[&str] = &["health"];
const R: &[&str] = &["rules"];
const PL: &[&str] = &["places"];
const SP: &[&str] = &["speech"];

pub const METRICS: &[Metric] = &[
    // 时间投向
    m(
        "time.computer_sec",
        Time,
        "在电脑前",
        "每天在电脑前的秒数（今天页的同一个数）",
        C,
        3,
        "sec",
        Mean("time.computer_sec"),
    ),
    m(
        "time.tagged_ratio",
        Time,
        "有项目标签的占比",
        "摘要标了类型和项目的秒数 ÷ 在电脑前的秒数",
        CS,
        3,
        "ratio",
        Ratio("time.tagged_sec", "time.computer_sec"),
    ),
    m(
        "time.domains",
        Time,
        "领域占比",
        "摘要 parts 按领域累计的秒数，换成占比",
        S,
        3,
        "ratio",
        Share("time.domains"),
    ),
    m(
        "time.projects",
        Time,
        "投入最多的 3 个项目",
        "摘要 parts 按项目累计的秒数，取前 3，占全部有项目标签的时间",
        S,
        3,
        "ratio",
        TopShare("time.projects", 3),
    ),
    m(
        "time.focus_gap",
        Time,
        "重点和实际投入的差",
        "「方向」里写的重点 vs 实际项目占比。方向还没有「重点」这一项，先记缺",
        &["direction"],
        3,
        "ratio",
        Missing,
    ),
    // 节律
    m(
        "rhythm.sleep_onset",
        Rhythm,
        "入睡时刻",
        "健康睡眠（前一天 18 点到当天 18 点）的开始，距当天 0 点的分钟",
        H,
        3,
        "clock",
        Mean("rhythm.sleep_onset"),
    ),
    m(
        "rhythm.sleep_onset_sd",
        Rhythm,
        "入睡的早晚差",
        "入睡时刻的标准差",
        H,
        5,
        "min",
        Std("rhythm.sleep_onset"),
    ),
    m(
        "rhythm.wake",
        Rhythm,
        "起床时刻",
        "健康睡眠的结束，距当天 0 点的分钟",
        H,
        3,
        "clock",
        Mean("rhythm.wake"),
    ),
    m(
        "rhythm.wake_sd",
        Rhythm,
        "起床时刻的波动",
        "起床时刻的标准差",
        H,
        5,
        "min",
        Std("rhythm.wake"),
    ),
    m(
        "rhythm.first_computer",
        Rhythm,
        "第一次用电脑",
        "5 点以后第一段在电脑前的开始",
        C,
        3,
        "clock",
        Mean("rhythm.first_computer"),
    ),
    m(
        "rhythm.last_computer",
        Rhythm,
        "最后一次用电脑",
        "最后一段在电脑前的结束（次日 5 点前接着用的算这天）",
        C,
        3,
        "clock",
        Mean("rhythm.last_computer"),
    ),
    m(
        "rhythm.last_use",
        Rhythm,
        "最后用电脑手机",
        "电脑或手机最后一次用的结束（手机不到 1 分钟的拿起不算；次日 5 点前接着用的算这天）",
        CP,
        3,
        "clock",
        Mean("rhythm.last_use"),
    ),
    m(
        "rhythm.last_use_sd",
        Rhythm,
        "最后用电脑手机的早晚差",
        "最后用电脑手机的标准差",
        CP,
        5,
        "min",
        Std("rhythm.last_use"),
    ),
    m(
        "rhythm.past_midnight_share",
        Rhythm,
        "过了 0 点才停的天",
        "最后用电脑手机过了 0 点的天数占比",
        CP,
        5,
        "ratio",
        Mean("rhythm.past_midnight"),
    ),
    m(
        "rhythm.late_sec",
        Rhythm,
        "21 点以后的使用",
        "当天 21:00–24:00 电脑和手机的秒数",
        CP,
        3,
        "sec",
        Mean("rhythm.late_sec"),
    ),
    m(
        "rhythm.dawn_sec",
        Rhythm,
        "凌晨的使用",
        "当天 0:00–5:00 电脑和手机的秒数",
        CP,
        3,
        "sec",
        Mean("rhythm.dawn_sec"),
    ),
    // 专注
    m(
        "focus.deep_blocks",
        Focus,
        "整段专注",
        "同一个项目连续 45 分钟以上的段数（在电脑前的区间隔不到 5 分钟算连着，项目看摘要）",
        CS,
        3,
        "count",
        Mean("focus.deep_blocks"),
    ),
    m(
        "focus.deep_min",
        Focus,
        "整段专注总时长",
        "整段专注的分钟合计",
        CS,
        3,
        "min",
        Mean("focus.deep_min"),
    ),
    m(
        "focus.longest_block_min",
        Focus,
        "最长一段专注",
        "当天同一个项目连续最久的分钟",
        CS,
        3,
        "min",
        Mean("focus.longest_block_min"),
    ),
    m(
        "focus.longest_block_max",
        Focus,
        "最长连续块（这期最长）",
        "这期里最长的一块",
        CS,
        1,
        "min",
        Max("focus.longest_block_min"),
    ),
    m(
        "focus.deep_night_share",
        Focus,
        "整段专注在晚上的占比",
        "18:00–5:00 的整段专注分钟 ÷ 整段专注分钟",
        CS,
        3,
        "ratio",
        Ratio("focus.deep_night_min", "focus.deep_min"),
    ),
    m(
        "focus.switches_per_hour",
        Focus,
        "每小时切换次数",
        "切换 app 次数 ÷ 在电脑前的小时数",
        C,
        3,
        "per_hour",
        Ratio("focus.switches", "focus.active_hours"),
    ),
    m(
        "focus.fragment_ratio",
        Focus,
        "碎片时间占比",
        "不到 15 分钟的在电脑前区间的秒数 ÷ 在电脑前的秒数",
        C,
        3,
        "ratio",
        Ratio("focus.fragment_sec", "time.computer_sec"),
    ),
    m(
        "focus.peak_hour",
        Focus,
        "效率最高的时段",
        "整段专注分钟最多的那个小时",
        CS,
        3,
        "hour",
        ArgMax("focus.deep_hours"),
    ),
    // 手机
    m(
        "phone.total_sec",
        Phone,
        "手机时长",
        "每天手机前台的秒数（今天页的同一个数）",
        P,
        3,
        "sec",
        Mean("phone.total_sec"),
    ),
    m(
        "phone.pickups",
        Phone,
        "拿起次数",
        "前后两段前台隔 60 秒以上算新的一次（今天页的同一个数）",
        P,
        3,
        "count",
        Mean("phone.pickups"),
    ),
    m(
        "phone.entertainment_sec",
        Phone,
        "娱乐类时长",
        "短视频、视频、小说、信息流、游戏类 app 的秒数",
        P,
        3,
        "sec",
        Mean("phone.entertainment_sec"),
    ),
    m(
        "phone.night_pickups",
        Phone,
        "夜间拿起",
        "21:00 以后和 5:00 以前开始的拿起次数",
        P,
        3,
        "count",
        Mean("phone.night_pickups"),
    ),
    m(
        "phone.brief_pickups",
        Phone,
        "短时拿起",
        "不到 1 分钟就放下的拿起次数",
        P,
        3,
        "count",
        Mean("phone.brief_pickups"),
    ),
    // 身体
    m(
        "body.sleep_sec",
        Body,
        "睡眠时长",
        "前一晚睡着的秒数（健康）",
        H,
        3,
        "sec",
        Mean("body.sleep_sec"),
    ),
    m(
        "body.steps",
        Body,
        "步数",
        "当天步数",
        H,
        3,
        "steps",
        Mean("body.steps"),
    ),
    m(
        "body.exercise_min",
        Body,
        "锻炼分钟",
        "当天锻炼分钟（健康）",
        H,
        3,
        "min",
        Mean("body.exercise_min"),
    ),
    m(
        "body.resting_hr",
        Body,
        "静息心率",
        "当天最后一次静息心率",
        H,
        3,
        "bpm",
        Mean("body.resting_hr"),
    ),
    m(
        "body.mood",
        Body,
        "心情",
        "当天心情记录的平均（-1 很差到 1 很好）",
        H,
        3,
        "valence",
        Mean("body.mood"),
    ),
    // 言行一致
    m(
        "rules.kept_ratio",
        Integrity,
        "守住的规矩",
        "守住的条数 ÷ 算得出的条数",
        R,
        3,
        "ratio",
        Ratio("rules.kept", "rules.judged"),
    ),
    m(
        "rules.by_rule",
        Integrity,
        "逐条守住率",
        "每条规矩守住的天数 ÷ 算得出的天数",
        R,
        3,
        "ratio",
        KeyMean("rules.by_rule"),
    ),
    m(
        "rules.streak_kept",
        Integrity,
        "连续守住",
        "规矩全部守住的最长连续天数",
        R,
        1,
        "days",
        Streak(true),
    ),
    m(
        "rules.streak_broken",
        Integrity,
        "连续破戒",
        "有规矩没守住的最长连续天数",
        R,
        1,
        "days",
        Streak(false),
    ),
    // 地点与探索
    m(
        "place.count",
        Place,
        "去的地方",
        "每天去过几个不同的地方",
        PL,
        3,
        "count",
        Mean("place.count"),
    ),
    m(
        "place.home_share",
        Place,
        "在家",
        "标成「家」的停留秒数 ÷ 有停留记录的秒数",
        PL,
        3,
        "ratio",
        Ratio("place.home_sec", "place.total_sec"),
    ),
    m(
        "place.work_share",
        Place,
        "在工作的地方",
        "标成「工作」的停留秒数 ÷ 有停留记录的秒数",
        PL,
        3,
        "ratio",
        Ratio("place.work_sec", "place.total_sec"),
    ),
    m(
        "place.out_share",
        Place,
        "在外面",
        "其余停留秒数 ÷ 有停留记录的秒数",
        PL,
        3,
        "ratio",
        Ratio("place.out_sec", "place.total_sec"),
    ),
    m(
        "place.new",
        Place,
        "新去的地方",
        "这期第一次出现的地方（起过名的按名字，没起名的按约 200 米的格子）",
        PL,
        3,
        "count",
        NewKeys("place.keys"),
    ),
    m(
        "place.top",
        Place,
        "常去地点",
        "停留秒数最多的 3 个地方",
        PL,
        3,
        "ratio",
        TopShare("place.keys", 3),
    ),
    // 关系
    m(
        "social.talk_sec",
        Social,
        "说话时长",
        "录音转写里所有人说话的秒数",
        SP,
        3,
        "sec",
        Mean("social.talk_sec"),
    ),
    m(
        "social.self_talk_sec",
        Social,
        "自己说话",
        "转写里认出是本人说的秒数",
        SP,
        3,
        "sec",
        Mean("social.self_talk_sec"),
    ),
    m(
        "social.people",
        Social,
        "对话的人数",
        "转写里除本人、未辨以外，当天说话 5 分钟以上的说话人个数（转写按段分人，同一个人会被拆开，这是近似）",
        SP,
        3,
        "count",
        Mean("social.people"),
    ),
    m(
        "social.conversations",
        Social,
        "对话段数",
        "两句之间空 3 分钟以上算另一段",
        SP,
        3,
        "count",
        Mean("social.conversations"),
    ),
    m(
        "social.comm_app_sec",
        Social,
        "沟通类 app",
        "电脑和手机上聊天、邮件、会议类 app 的秒数",
        CP,
        3,
        "sec",
        Mean("social.comm_app_sec"),
    ),
];

pub fn get(id: &str) -> Option<&'static Metric> {
    METRICS.iter().find(|m| m.id == id)
}

/// 每天文件里的数值 id（每天都写，没有就是 null＝缺），按登记表引用到的顺序
pub fn day_ids() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = vec![];
    let mut add = |id: &'static str| {
        if !out.contains(&id) {
            out.push(id);
        }
    };
    for m in METRICS {
        match m.agg {
            Mean(a) | Std(a) | Max(a) => add(a),
            Ratio(a, b) => {
                add(a);
                add(b);
            }
            _ => {}
        }
    }
    for id in ["rules.kept", "rules.judged"] {
        add(id);
    }
    out
}

/// 每天文件里的表（{名字: 数}）id
pub fn day_map_ids() -> Vec<&'static str> {
    let mut out: Vec<&'static str> = vec![];
    for m in METRICS {
        if let Share(a) | TopShare(a, _) | KeyMean(a) | ArgMax(a) | NewKeys(a) = m.agg {
            if !out.contains(&a) {
                out.push(a);
            }
        }
    }
    out
}

/// 兴趣与想法、性格倾向是解读型：指标层不出读数，只给原料（每天文件的 material），交给解读层（L3）
pub const INTERPRETED: &[(&str, &str)] = &[
    (
        "interest",
        "兴趣与想法：本月新出现、消失、反复提起的主题，模型从摘要里归纳",
    ),
    (
        "personality",
        "性格倾向：大五人格的倾向，从以上全部读数推，并和自评问卷对照",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_unique_and_all_dims_covered() {
        let mut ids: Vec<&str> = METRICS.iter().map(|m| m.id).collect();
        ids.sort();
        let n = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), n, "指标 id 重复");
        for d in [Time, Rhythm, Focus, Phone, Body, Integrity, Place, Social] {
            assert!(
                METRICS.iter().any(|m| m.dim == d),
                "维度 {} 没有指标",
                d.name()
            );
        }
        assert!(METRICS
            .iter()
            .all(|m| !m.sources.is_empty() && !m.how.is_empty()));
    }
}
