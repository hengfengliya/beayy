//! 大五：两条路，最后对照。
//!
//! - 自评：Mini-IPIP 的 20 题（Donnellan 等 2006；题目出自 IPIP 题库，公有领域）。中文是我们自己翻的，
//!   英文界面用原文（译文表里中文题目对应的就是原文）。每题 1–5 分，反向题 6 − 分，每个维度 4 题取平均。
//! - 行为倾向：从指标映射，参考用手机行为预测人格的研究（Stachl 等 2020，PNAS；Wang 等 2018，StudentLife）。
//!   这些研究里相关本来就弱，锚点是我们拍的，所以只写「倾向」，置信度一律低；宜人性行为上几乎看不出，不判。
//! - 对照：自评的高低和记录的倾向放一起，写清哪些一致、哪些不一致。

use crate::period::Reading;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// 五个维度：键、名字
pub const TRAITS: [(&str, &str); 5] = [
    ("O", "开放性"),
    ("C", "尽责性"),
    ("E", "外向性"),
    ("A", "宜人性"),
    ("N", "神经质"),
];

pub struct Item {
    pub zh: &'static str,
    pub en: &'static str,
    pub trait_key: &'static str,
    /// 反向计分
    pub reverse: bool,
}

const fn it(zh: &'static str, en: &'static str, trait_key: &'static str, reverse: bool) -> Item {
    Item {
        zh,
        en,
        trait_key,
        reverse,
    }
}

/// Mini-IPIP 20 题，顺序照原量表
pub const ITEMS: [Item; 20] = [
    it(
        "我是聚会上的活跃人物。",
        "Am the life of the party.",
        "E",
        false,
    ),
    it(
        "我能体会别人的感受。",
        "Sympathize with others' feelings.",
        "A",
        false,
    ),
    it(
        "该做的杂事我马上就做完。",
        "Get chores done right away.",
        "C",
        false,
    ),
    it(
        "我的情绪常常大起大落。",
        "Have frequent mood swings.",
        "N",
        false,
    ),
    it(
        "我的想象力很丰富。",
        "Have a vivid imagination.",
        "O",
        false,
    ),
    it("我话不多。", "Don't talk a lot.", "E", true),
    it(
        "我对别人的难处不感兴趣。",
        "Am not interested in other people's problems.",
        "A",
        true,
    ),
    it(
        "我常常忘了把东西放回原处。",
        "Often forget to put things back in their proper place.",
        "C",
        true,
    ),
    it(
        "我大多数时候都很放松。",
        "Am relaxed most of the time.",
        "N",
        true,
    ),
    it(
        "我对抽象的想法不感兴趣。",
        "Am not interested in abstract ideas.",
        "O",
        true,
    ),
    it(
        "聚会上我会跟很多不同的人聊天。",
        "Talk to a lot of different people at parties.",
        "E",
        false,
    ),
    it(
        "我能感受到别人的情绪。",
        "Feel others' emotions.",
        "A",
        false,
    ),
    it("我喜欢井井有条。", "Like order.", "C", false),
    it("我很容易心烦。", "Get upset easily.", "N", false),
    it(
        "我很难理解抽象的想法。",
        "Have difficulty understanding abstract ideas.",
        "O",
        true,
    ),
    it(
        "我总待在不显眼的地方。",
        "Keep in the background.",
        "E",
        true,
    ),
    it(
        "我对别人其实没什么兴趣。",
        "Am not really interested in others.",
        "A",
        true,
    ),
    it(
        "我常把事情弄得一团糟。",
        "Make a mess of things.",
        "C",
        true,
    ),
    it("我很少情绪低落。", "Seldom feel blue.", "N", true),
    it(
        "我的想象力不太好。",
        "Do not have a good imagination.",
        "O",
        true,
    ),
];

/// 五级选项：1–5
pub const SCALE: [(&str, &str); 5] = [
    ("完全不符合", "Very inaccurate"),
    ("不太符合", "Moderately inaccurate"),
    ("说不准", "Neither accurate nor inaccurate"),
    ("比较符合", "Moderately accurate"),
    ("完全符合", "Very accurate"),
];

/// 高、中、低
fn level(x: f64, hi: f64, lo: f64) -> String {
    if x >= hi {
        "high"
    } else if x <= lo {
        "low"
    } else {
        "mid"
    }
    .into()
}

fn r3(x: f64) -> f64 {
    (x * 1000.0).round() / 1000.0
}

/// 一次作答（profile/quiz.json 存最近一次和以前的）
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Quiz {
    /// 20 个答案，顺序同 ITEMS，1–5，没答为 null
    pub answers: Vec<Option<u8>>,
    pub at: String,
    pub scores: BTreeMap<String, TraitScore>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct TraitScore {
    /// 1–5 的平均分
    pub mean: f64,
    /// 0–100
    pub score: f64,
    /// high（≥ 3.5）、mid、low（≤ 2.5）
    pub level: String,
}

/// 计分：一个维度的 4 题都答了才算
pub fn score(answers: &[Option<u8>]) -> Result<BTreeMap<String, TraitScore>, String> {
    if answers.len() != ITEMS.len() {
        return Err("答案要 20 个".into());
    }
    if answers.iter().flatten().any(|a| !(1..=5).contains(a)) {
        return Err("每题 1–5 分".into());
    }
    let mut out = BTreeMap::new();
    for (k, _) in TRAITS {
        let xs: Vec<Option<f64>> = ITEMS
            .iter()
            .zip(answers)
            .filter(|(i, _)| i.trait_key == k)
            .map(|(i, a)| a.map(|a| if i.reverse { 6.0 - a as f64 } else { a as f64 }))
            .collect();
        if xs.iter().all(|x| x.is_some()) {
            let mean = xs.iter().flatten().sum::<f64>() / xs.len() as f64;
            out.insert(
                k.to_string(),
                TraitScore {
                    mean: r3(mean),
                    score: r3((mean - 1.0) / 4.0 * 100.0),
                    level: level(mean, 3.5, 2.5),
                },
            );
        }
    }
    Ok(out)
}

/// 一条行为线索：读数在 [lo, hi] 之间线性映射到 −1…1（lo 那头 −1），出了范围按端点算
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Signal {
    pub metric: String,
    pub value: f64,
    pub score: f64,
}

/// 一个维度的行为倾向
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Lean {
    #[serde(rename = "trait")]
    pub trait_key: String,
    pub name: String,
    /// high、mid、low；线索不到 2 条为 null（看不出）
    pub lean: Option<String>,
    pub score: Option<f64>,
    /// 一律 low
    pub confidence: String,
    pub signals: Vec<Signal>,
}

/// 线索：（维度, 指标, 读数在 −1 那头, 读数在 +1 那头）
const CUES: &[(&str, &str, f64, f64)] = &[
    // 尽责性：作息规律、少熬夜、能长时间做一件事、守规矩
    ("C", "rhythm.last_use_sd", 150.0, 30.0),
    ("C", "rhythm.past_midnight_share", 0.8, 0.1),
    ("C", "focus.deep_blocks", 0.3, 2.0),
    ("C", "focus.fragment_ratio", 0.5, 0.15),
    ("C", "rules.kept_ratio", 0.4, 0.9),
    // 外向性：沟通、见人、出门
    ("E", "social.comm_app_sec", 900.0, 7200.0),
    ("E", "social.people", 0.5, 5.0),
    ("E", "social.talk_sec", 600.0, 5400.0),
    ("E", "place.count", 1.0, 4.0),
    // 开放性：时间花在的领域多、项目分散（time.domains 用占比 ≥ 5% 的领域个数）
    ("O", "time.domains", 2.0, 5.0),
    ("O", "time.projects", 0.95, 0.5),
    // 神经质：夜里拿手机、反复拿起看一眼、凌晨还在用、心情低
    ("N", "phone.night_pickups", 1.0, 10.0),
    ("N", "phone.brief_pickups", 5.0, 40.0),
    ("N", "rhythm.dawn_sec", 0.0, 3600.0),
    ("N", "body.mood", 0.5, -0.3),
];

fn cue_value(rs: &BTreeMap<String, Reading>, id: &str) -> Option<f64> {
    let r = rs.get(id)?;
    match id {
        // 占比 ≥ 5% 的领域个数
        "time.domains" => r
            .map
            .as_ref()
            .map(|m| m.values().filter(|x| **x >= 0.05).count() as f64)
            .filter(|n| *n > 0.0),
        // 前 3 个项目合计的占比
        "time.projects" => r
            .map
            .as_ref()
            .map(|m| m.values().sum::<f64>())
            .filter(|s| *s > 0.0),
        _ => r.value,
    }
}

/// 按一期的读数估行为倾向
pub fn behavior(rs: &BTreeMap<String, Reading>) -> Vec<Lean> {
    TRAITS
        .iter()
        .map(|(k, name)| {
            let signals: Vec<Signal> = CUES
                .iter()
                .filter(|c| c.0 == *k)
                .filter_map(|(_, id, lo, hi)| {
                    let v = cue_value(rs, id)?;
                    let s = ((v - lo) / (hi - lo) * 2.0 - 1.0).clamp(-1.0, 1.0);
                    Some(Signal {
                        metric: id.to_string(),
                        value: r3(v),
                        score: r3(s),
                    })
                })
                .collect();
            let score = (signals.len() >= 2)
                .then(|| r3(signals.iter().map(|s| s.score).sum::<f64>() / signals.len() as f64));
            Lean {
                trait_key: k.to_string(),
                name: name.to_string(),
                lean: score.map(|s| level(s, 0.25, -0.25)),
                score,
                confidence: "low".into(),
                signals,
            }
        })
        .collect()
}

/// 「你以为的你，和记录里的你」的一行
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Compare {
    #[serde(rename = "trait")]
    pub trait_key: String,
    pub name: String,
    /// 自评：high、mid、low；没做问卷为 null
    pub self_level: Option<String>,
    /// 记录：high、mid、low；看不出为 null
    pub record_lean: Option<String>,
    /// 一致 true、不一致 false；有一边没有为 null
    pub agree: Option<bool>,
}

pub fn compare(self_scores: Option<&BTreeMap<String, TraitScore>>, leans: &[Lean]) -> Vec<Compare> {
    TRAITS
        .iter()
        .map(|(k, name)| {
            let s = self_scores.and_then(|m| m.get(*k)).map(|x| x.level.clone());
            let r = leans
                .iter()
                .find(|l| l.trait_key == *k)
                .and_then(|l| l.lean.clone());
            Compare {
                trait_key: k.to_string(),
                name: name.to_string(),
                agree: match (&s, &r) {
                    (Some(a), Some(b)) => Some(a == b),
                    _ => None,
                },
                self_level: s,
                record_lean: r,
            }
        })
        .collect()
}

/// 画像里放的大五一段
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct BigFive {
    pub behavior: Vec<Lean>,
    /// 最近一次自评；没做为 null
    #[serde(rename = "self")]
    pub self_scores: Option<BTreeMap<String, TraitScore>>,
    pub quiz_at: Option<String>,
    pub compare: Vec<Compare>,
}

pub fn view(rs: &BTreeMap<String, Reading>, quiz: Option<&Quiz>) -> BigFive {
    let behavior = behavior(rs);
    let self_scores = quiz.map(|q| q.scores.clone()).filter(|s| !s.is_empty());
    BigFive {
        compare: compare(self_scores.as_ref(), &behavior),
        behavior,
        self_scores,
        quiz_at: quiz.map(|q| q.at.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiz_scoring_with_reverse_items() {
        // 全选 5：正向题 5 分、反向题 1 分。开放性 1 正 3 反 → 2，其余 2 正 2 反 → 3
        let s = score(&[Some(5); 20]).unwrap();
        assert_eq!(s.len(), 5);
        assert_eq!(
            (s["O"].mean, s["O"].level.as_str(), s["O"].score),
            (2.0, "low", 25.0)
        );
        assert!(s
            .iter()
            .filter(|(k, _)| *k != "O")
            .all(|(_, t)| t.mean == 3.0 && t.level == "mid" && t.score == 50.0));
        // 外向：1、11 正向答 5，6、16 反向答 1 → 全 5 分；其余都 3
        let mut a = vec![Some(3); 20];
        for i in [0, 10] {
            a[i] = Some(5);
        }
        for i in [5, 15] {
            a[i] = Some(1);
        }
        let s = score(&a).unwrap();
        assert_eq!(s["E"].mean, 5.0);
        assert_eq!(s["E"].level, "high");
        assert_eq!(s["E"].score, 100.0);
        assert_eq!(s["C"].level, "mid");
        // 尽责性少答一题：这一维不算
        a[2] = None;
        assert!(!score(&a).unwrap().contains_key("C"));
        assert!(score(&[Some(6); 20]).is_err());
        assert!(score(&[Some(3); 19]).is_err());
        // 每个维度正好 4 题
        for (k, _) in TRAITS {
            assert_eq!(ITEMS.iter().filter(|i| i.trait_key == k).count(), 4);
        }
    }

    fn rd(v: f64) -> Reading {
        Reading {
            status: "ok".into(),
            value: Some(v),
            ..Default::default()
        }
    }

    #[test]
    fn behavior_lean_and_compare() {
        let rs: BTreeMap<String, Reading> = [
            ("rhythm.last_use_sd", 150.0),
            ("rhythm.past_midnight_share", 0.9),
            ("focus.deep_blocks", 1.15),
            ("phone.night_pickups", 10.0),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), rd(v)))
        .collect();
        let l = behavior(&rs);
        let c = l.iter().find(|x| x.trait_key == "C").unwrap();
        // −1、−1、0 → −0.667
        assert_eq!(c.score, Some(-0.667));
        assert_eq!(c.lean.as_deref(), Some("low"));
        // 神经质只有 1 条线索：看不出
        let n = l.iter().find(|x| x.trait_key == "N").unwrap();
        assert_eq!((n.lean.clone(), n.signals.len()), (None, 1));
        let q = Quiz {
            answers: vec![Some(5); 20],
            at: "2026-03-01".into(),
            scores: [(
                "C".to_string(),
                TraitScore {
                    mean: 4.0,
                    score: 75.0,
                    level: "high".into(),
                },
            )]
            .into_iter()
            .collect(),
        };
        let v = view(&rs, Some(&q));
        let cc = v.compare.iter().find(|x| x.trait_key == "C").unwrap();
        assert_eq!(
            (
                cc.self_level.as_deref(),
                cc.record_lean.as_deref(),
                cc.agree
            ),
            (Some("high"), Some("low"), Some(false))
        );
        assert_eq!(
            v.compare.iter().find(|x| x.trait_key == "N").unwrap().agree,
            None
        );
    }
}
