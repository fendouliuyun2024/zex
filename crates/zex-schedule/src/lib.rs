//! 定时任务与事件触发（主动性）。
//!
//! 两块：
//!
//! - [`planner`]：自然语言 → 结构化的自动任务计划（纯解析 + 一次模型请求）
//! - [`scheduler`]：30 秒一个 tick，问数据库"谁到点了"，把任务派给内核
//!
//! 这两块原先住在 `zex-app` 里 —— 架构文档说它们该在 `zex-schedule`，
//! 骨架 crate 反而一直空着。现在搬回来了。

#![forbid(unsafe_code)]
// 测试代码允许 unwrap/expect：断言失败就该 panic，生产代码里才禁止。
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]
#![warn(missing_docs)]

pub mod planner;
pub mod scheduler;
