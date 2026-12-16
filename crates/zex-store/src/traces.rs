//! 每步模型调用的 trace。
//!
//! # 它补的是什么
//!
//! `messages` 表存的是**成功落库**的消息，`audit` 表记的是**操作审计**。
//! 中间那一层没人记：这一次请求**发出去的完整内容**（含 system、工具
//! schema、压缩之后的历史）以及**模型原始回复**。
//!
//! 排查「它当时到底看到了什么」全靠这一层。没有它，一个"模型答错了"
//! 的问题只能靠翻日志猜；有了它，可以直接看到那次请求的规模和回复。
//!
//! # 体积
//!
//! 每条记录几 KB（正文 + thinking + 工具调用）。所以有个硬性的行数
//! 上限：超了就从最老的开始删 —— trace 是排查用的旁路数据，
//! 不是需要永久保存的事实。

use rusqlite::params;
use zex_core::{Error, Result};

use crate::Store;

/// 留下的 trace 行数上限。
///
/// 2 万步 × ~2 KB ≈ 40 MB。超了就删最老的：trace 是排查用的
/// 旁路数据，不是事实来源，不该跟着用户数据一起无限长。
pub const MAX_TRACES: usize = 20_000;

/// 一步模型调用的记录。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TraceRecord {
    /// 所属会话。
    pub session_id: String,
    /// 本轮 id。
    pub turn_id: String,
    /// 本轮第几步（从 1 起）。
    pub step: u32,
    /// 这步发生的时间（unix 秒）。
    pub at: i64,
    /// 发出去的消息条数（含 system）。
    pub message_count: usize,
    /// 发出去时的估算 prompt token。
    pub prompt_tokens: u64,
    /// provider 报的输入 token（没报就是 0）。
    pub input_tokens: u64,
    /// provider 报的输出 token。
    pub output_tokens: u64,
    /// 模型的正文回复。
    pub text: String,
    /// 模型的推理过程（provider 支持时才有）。
    pub thinking: String,
    /// 模型要求的工具调用（JSON 数组）。
    pub tool_calls: String,
    /// 这一步耗时（毫秒）。
    pub elapsed_ms: u64,
}

impl Store {
    /// 记一步。
    ///
    /// 顺手做容量控制：超过 [`MAX_TRACES`] 就从最老的开始删。
    /// 用 `id <= max - CAP` 而不是 `NOT IN (SELECT ... LIMIT)` ——
    /// 主键上的范围删，代价与要删的行数成正比，不随表大小涨。
    pub fn append_trace(&self, rec: &TraceRecord) -> Result<()> {
        self.with_conn(|c| {
            c.execute(
                "INSERT INTO traces
                   (session_id, turn_id, step, at, message_count, prompt_tokens,
                    input_tokens, output_tokens, text, thinking, tool_calls, elapsed_ms)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    rec.session_id,
                    rec.turn_id,
                    rec.step as i64,
                    rec.at,
                    rec.message_count as i64,
                    rec.prompt_tokens as i64,
                    rec.input_tokens as i64,
                    rec.output_tokens as i64,
                    rec.text,
                    rec.thinking,
                    rec.tool_calls,
                    rec.elapsed_ms as i64,
                ],
            )
            .map_err(|e| Error::Store(format!("写 trace 失败: {e}")))?;

            let max_id: i64 = c
                .query_row("SELECT COALESCE(MAX(id), 0) FROM traces", [], |r| r.get(0))
                .map_err(|e| Error::Store(format!("读 trace 行号失败: {e}")))?;
            if max_id as usize > MAX_TRACES {
                c.execute(
                    "DELETE FROM traces WHERE id <= ?1",
                    params![max_id - MAX_TRACES as i64],
                )
                .map_err(|e| Error::Store(format!("清理 trace 失败: {e}")))?;
            }
            Ok(())
        })
    }

    /// trace 总条数。
    pub fn count_traces(&self) -> Result<usize> {
        self.with_conn(|c| {
            c.query_row("SELECT COUNT(*) FROM traces", [], |r| r.get::<_, i64>(0))
                .map(|n| n as usize)
                .map_err(|e| Error::Store(format!("数 trace 失败: {e}")))
        })
    }

    /// 读某个会话的全部 trace（按时间顺序）。
    pub fn load_traces(&self, session_id: &str) -> Result<Vec<TraceRecord>> {
        self.with_conn(|c| {
            let mut stmt = c
                .prepare(
                    "SELECT session_id, turn_id, step, at, message_count, prompt_tokens,
                            input_tokens, output_tokens, text, thinking, tool_calls, elapsed_ms
                     FROM traces WHERE session_id = ?1 ORDER BY id",
                )
                .map_err(|e| Error::Store(format!("查 trace 失败: {e}")))?;
            let rows = stmt
                .query_map(params![session_id], |r| {
                    Ok(TraceRecord {
                        session_id: r.get(0)?,
                        turn_id: r.get(1)?,
                        step: r.get::<_, i64>(2)? as u32,
                        at: r.get(3)?,
                        message_count: r.get::<_, i64>(4)? as usize,
                        prompt_tokens: r.get::<_, i64>(5)? as u64,
                        input_tokens: r.get::<_, i64>(6)? as u64,
                        output_tokens: r.get::<_, i64>(7)? as u64,
                        text: r.get(8)?,
                        thinking: r.get(9)?,
                        tool_calls: r.get(10)?,
                        elapsed_ms: r.get::<_, i64>(11)? as u64,
                    })
                })
                .map_err(|e| Error::Store(format!("读 trace 失败: {e}")))?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
                .map_err(|e| Error::Store(format!("读 trace 失败: {e}")))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(step: u32) -> TraceRecord {
        TraceRecord {
            session_id: "ses_1".into(),
            turn_id: "turn_1".into(),
            step,
            at: 1_700_000_000,
            message_count: 3,
            prompt_tokens: 100,
            input_tokens: 90,
            output_tokens: 10,
            text: format!("回复 {step}"),
            thinking: String::new(),
            tool_calls: "[]".into(),
            elapsed_ms: 42,
        }
    }

    /// 写了能读回来。
    #[test]
    fn round_trips_a_record() {
        let s = Store::in_memory().unwrap();
        s.append_trace(&rec(1)).unwrap();
        let got = s.load_traces("ses_1").unwrap();
        assert_eq!(got.len(), 1);
        assert_eq!(got[0], rec(1));
    }

    /// 按会话隔离，按 id 顺序返回。
    #[test]
    fn filters_by_session_and_keeps_order() {
        let s = Store::in_memory().unwrap();
        s.append_trace(&rec(1)).unwrap();
        s.append_trace(&rec(2)).unwrap();
        let mut other = rec(1);
        other.session_id = "ses_2".into();
        s.append_trace(&other).unwrap();

        let got = s.load_traces("ses_1").unwrap();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].step, 1);
        assert_eq!(got[1].step, 2, "该按写入顺序");
        assert_eq!(s.load_traces("ses_2").unwrap().len(), 1);
    }

    /// 超过上限时删最老的，别无限长。
    #[test]
    fn caps_the_table_size() {
        let s = Store::in_memory().unwrap();
        // 只灌到上限再多一点：直接 MAX_TRACES+5 次会慢，但 in-memory 还好
        // （每次一条 INSERT + 一次 DELETE 查询）
        for i in 0..(MAX_TRACES as u32 + 5) {
            s.append_trace(&rec(i)).unwrap();
        }
        let n: i64 = s
            .with_conn(|c| {
                c.query_row("SELECT COUNT(*) FROM traces", [], |r| r.get(0))
                    .map_err(|e| Error::Store(format!("数行失败: {e}")))
            })
            .unwrap();
        assert!(n as usize <= MAX_TRACES, "超过上限了: {n}");
        // 保留的是最新的
        let got = s.load_traces("ses_1").unwrap();
        assert_eq!(
            got.last().map(|r| r.step),
            Some(MAX_TRACES as u32 + 4),
            "该留下最新的"
        );
    }
}
