//! 手机时间线：按类别切成一块一块，类别和电脑上的一样（ACTIVITY_TREE 的一级）。
//! 手机上只知道用了哪个 app、不知道在里面做什么，所以按 app 归类；归不出的算「其他」。

use beayy_profile::day::{has_any, is_entertainment, COMM};
use std::collections::BTreeMap;

/// 隔不到这么久（秒）算同一段
const JOIN_GAP: f64 = 600.0;
/// 一块至少这么长（秒），再短的并进旁边那块（和电脑上 10 分钟一份摘要一样粗细）
const BLOCK_MIN: f64 = 600.0;

/// 包名或 app 名里含这些（小写）就归这一类，先中先算
const GROUPS: &[(&str, &[&str])] = &[
    ("决策", &["anthropic", "openai", "chatgpt", "claude", "gemini", "grok", "deepseek", "moonshot", "kimi", "doubao.chat", "com.larus.nova", "perplexity", "copilot", "anysphere"]),
    ("获取", &["weread", "kindle", "ibooks", "duokan", "safari", "chrome", "firefox", "edge", "quark", "mttbrowser", "baidu.searchbox", "tieba", "linuxdo", "v2ex", "podcast", "news", "wikipedia", "36kr", "huxiu", "github", "dictionary", "translate"]),
    ("消遣", &["neteasemusic", "cloudmusic", "qqmusic", "spotify", "apple.music", "apple.tv", "lolbible", "kiwi", "xu.li.games"]),
    ("创作", &["apple.camera", "mobilenotes", "voicememos", "lemon.lv", "capcut", "videolut", "canva", "figma", "notion", "obsidian", "flomo", "shortcuts"]),
    ("管理", &[
        "bank", "ccb", "hsbc", "bochk", "alipay", "passbook", "wallet", "pay", "plasma", "infini", "cash", "okex", "bitkeep", "finance", "10jqka", "money", "1password", "authenticator", "taobao", "tmall", "fleamarket", "jdmobile", "pinduoduo", "amazon", "samsclub", "meituan", "dianping", "ele.me",
        "cainiao", "sf-express", "autonavi", "maps", "didi", "uber", "12306", "ctrip", "chebada", "preferences", "appstore", "testflight", "calendar", "mobilecal", "reminders", "todo", "clock", "mobiletimer", "calculator", "files", "documentsapp", "netdisk", "health", "bosszhipin", "taou", "fengli.beayy",
        "shadowrocket", "clash", "smart", "hikvision", "ctclient", "supportapp", "uuremote", "weather", "aliyun", "阿里云",
    ]),
];

/// 手机 app 属于哪一类
pub fn phone_group(id: &str, name: &str) -> &'static str {
    let key = format!("{id} {name}");
    if is_entertainment(id) {
        return "消遣";
    }
    // 微信读书的包名、名字里都带「微信」，先认出来
    if !has_any(id, &["weread"]) && has_any(&key, COMM) || has_any(id, &["incallservice", "com.tencent.ww", "telegra.", "chatlyio", "line.me"]) {
        return "沟通";
    }
    GROUPS.iter().find(|(_, xs)| has_any(&key, xs)).map(|(g, _)| *g).unwrap_or("其他")
}

/// 时间线上的一块：起止（可能有几分钟没在用）、真正用的秒数、占得最多的类别、各 app 秒数（多到少）
#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub start: f64,
    pub end: f64,
    pub sec: f64,
    pub group: &'static str,
    pub apps: Vec<(String, f64)>,
}

struct Run {
    a: f64,
    z: f64,
    by: BTreeMap<&'static str, f64>,
    apps: Vec<(String, f64)>,
}

impl Run {
    fn group(&self) -> &'static str {
        self.by.iter().max_by(|x, y| x.1.total_cmp(y.1)).map(|x| *x.0).unwrap_or("其他")
    }
    fn eat(&mut self, o: Run) {
        (self.a, self.z) = (self.a.min(o.a), self.z.max(o.z));
        for (g, s) in o.by {
            *self.by.entry(g).or_default() += s;
        }
        for (b, s) in o.apps {
            match self.apps.iter_mut().find(|x| x.0 == b) {
                Some(x) => x.1 += s,
                None => self.apps.push((b, s)),
            }
        }
    }
}

/// `used`：前台区间（起、止、包名），按起点排好。先断开隔得久的，再在每段里把同类的连起来，太短的并进旁边
pub fn phone_blocks(used: &[(f64, f64, String)], group: impl Fn(&str) -> &'static str) -> Vec<Block> {
    let mut parts: Vec<Vec<Run>> = vec![];
    let mut last = f64::MIN;
    for (a, z, b) in used {
        let g = group(b);
        let run = Run { a: *a, z: *z, by: BTreeMap::from([(g, z - a)]), apps: vec![(b.clone(), z - a)] };
        if a - last > JOIN_GAP {
            parts.push(vec![]);
        }
        last = last.max(*z);
        parts.last_mut().unwrap().push(run);
    }
    let mut out = vec![];
    for mut p in parts {
        loop {
            // 挨着的同类先连上
            let mut i = 1;
            while i < p.len() {
                if p[i].group() == p[i - 1].group() {
                    let r = p.remove(i);
                    p[i - 1].eat(r);
                } else {
                    i += 1;
                }
            }
            // 最短的一块还不够长：并进两边里短的那块，类别按合起来谁多
            let Some(k) = (0..p.len()).min_by(|x, y| (p[*x].z - p[*x].a).total_cmp(&(p[*y].z - p[*y].a))) else { break };
            if p.len() == 1 || p[k].z - p[k].a >= BLOCK_MIN {
                break;
            }
            let len = |i: usize| p[i].z - p[i].a;
            let to = if k == 0 { 1 } else if k + 1 == p.len() || len(k - 1) <= len(k + 1) { k - 1 } else { k + 1 };
            let r = p.remove(k);
            p[if to > k { to - 1 } else { to }].eat(r);
        }
        out.extend(p.into_iter().map(|mut r| {
            r.apps.sort_by(|x, y| y.1.total_cmp(&x.1));
            Block { start: r.a, end: r.z, sec: r.by.values().sum(), group: r.group(), apps: r.apps }
        }));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn apps_fall_into_the_same_groups_as_the_computer() {
        for (id, name, g) in [
            ("com.ss.iphone.ugc.Aweme", "抖音", "消遣"), ("com.tencent.xin", "微信", "沟通"), ("com.google.Gmail", "Gmail", "沟通"), ("com.anthropic.claude", "Claude", "决策"),
            ("com.tencent.weread", "微信读书", "获取"), ("com.apple.camera", "相机", "创作"), ("com.alipay.iphoneclient", "支付宝", "管理"), ("com.example.zzz", "Zzz", "其他"),
        ] {
            assert_eq!(phone_group(id, name), g, "{name}");
        }
    }

    #[test]
    fn a_long_stretch_splits_by_group_and_glances_join_their_neighbour() {
        let m = 60.0;
        let u = |a: f64, z: f64, b: &str| (a * m, z * m, b.to_string());
        let g = |b: &str| match b { "douyin" => "消遣", "claude" => "决策", _ => "沟通" };
        // 20 分钟抖音，中间回了 1 分钟微信；接着 15 分钟 Claude；一小时后又看 2 分钟微信
        let b = phone_blocks(&[u(0.0, 10.0, "douyin"), u(10.0, 11.0, "weixin"), u(11.0, 20.0, "douyin"), u(20.0, 35.0, "claude"), u(95.0, 97.0, "weixin")], g);
        assert_eq!(b.iter().map(|x| (x.group, x.start / m, x.end / m, x.sec / m)).collect::<Vec<_>>(), [("消遣", 0.0, 20.0, 20.0), ("决策", 20.0, 35.0, 15.0), ("沟通", 95.0, 97.0, 2.0)]);
        assert_eq!(b[0].apps, [("douyin".to_string(), 19.0 * m), ("weixin".to_string(), m)]);
    }
}
