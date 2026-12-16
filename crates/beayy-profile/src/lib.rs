//! Beayy 画像的指标层（L2，方案见 报告/方案_20261216_画像.md 第一、二、六节）。
//!
//! - 输入：外壳算好的每天汇总（今天页、日总结用的同一份：电脑、10 分钟摘要、手机、健康、停留点、对话、规矩对照），
//!   由 [`DayInput`] 带进来；本 crate 不读原始事件、不重算时长，也不调模型。
//! - 输出：`<数据根>/profile/metrics/` 下每天一份 `YYYY-MM-DD.json`，每周 `YYYY-Www.json`、每月 `YYYY-MM.json`、每年 `YYYY.json`。
//! - 规矩：断档记「缺」（null），不记 0；每个读数带覆盖率；不够最少天数不出读数。
//!
//! 解读和画像（L3、L4）在 [`portrait`]：材料、校验、跨期追踪、画像文件；本 crate 不调模型，由外壳调。大五在 [`bigfive`]。
//!
//! 指标登记在 [`registry::METRICS`]，一个指标一行；加指标只加一行和它在 [`day`] 里的算法。

pub mod bigfive;
pub mod day;
pub mod period;
pub mod portrait;
pub mod registry;
pub mod store;
pub mod type16;
pub mod view;

pub use day::{compute_day, DayInput, DayMetrics, RuleResult};
pub use period::{aggregate, Period, PeriodKind, PeriodMetrics};
pub use type16::{judge, Thresholds, Type16};

/// 文件格式版本：算法改了要整体重算时加 1
pub const VERSION: u32 = 1;
