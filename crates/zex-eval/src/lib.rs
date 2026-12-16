//! eval：把「任务 → 断言」变成能反复跑的用例。
//!
//! # 为什么需要它
//!
//! 单测测的是**代码正确性**（函数输入输出对得上），不是**任务成功率**。
//! 改了系统提示、压缩阈值、工具描述之后，没有任何东西告诉你这是
//! 变好了还是变坏了 —— 只能靠感觉。
//!
//! 一个用例 = 一段用户输入 + 一份模型剧本 + 一组断言。跑的时候用
//! [`mock::MockLlm`] 走**真实的 agent loop**（真实 HTTP、真实 SSE 解析、
//! 真实工具执行），只有"模型说什么"是脚本化的。
//!
//! # 用法
//!
//! ```ignore
//! let case = Case {
//!     name: "fs_write 落到磁盘",
//!     prompt: "写个文件",
//!     replies: vec![
//!         Reply::tool("fs_write", json!({"path": "a.txt", "content": "hi"})),
//!         Reply::Text("写好了".into()),
//!     ],
//!     check: |o| {
//!         let got = std::fs::read_to_string(o.cwd.join("a.txt"));
//!         (got.as_deref() == Ok("hi"))
//!             .then_some(())
//!             .ok_or("文件没写出来".to_string())
//!     },
//! };
//! let outcome = run(&case).await;
//! outcome.assert_ok(&case)?;
//! ```

#![forbid(unsafe_code)]
// eval 是测试基础设施：夹具起不来就该当场炸 —— 把错误吞成「用例通过」
// 比 panic 反而更糟（假绿）。
#![allow(clippy::unwrap_used, clippy::expect_used)]
#![warn(missing_docs)]

pub mod mock;

pub use mock::{MockLlm, Reply};

use tokio::sync::mpsc;
use zex_agent::AgentConfig;
use zex_core::RunMode;
use zex_llm::{ProviderConfig, ProviderKind};
use zex_store::Store;

/// 一个用例。
pub struct Case {
    /// 用例名（报告里显示）。
    pub name: &'static str,
    /// 用户这一轮说的话。
    pub prompt: String,
    /// 模型依次要给出的回答（剧本）。
    pub replies: Vec<Reply>,
    /// 跑完之后怎么判定通过。
    pub check: fn(&Outcome) -> Result<(), String>,
    /// 上下文窗口（token）。`None` 用模型的默认值。
    ///
    /// 调小它可以在几轮之内就逼出压缩 —— 真实窗口是 128k，
    /// 按真实值跑一个压缩用例要先灌十几万 token，那不可能当回归测试。
    pub window: Option<usize>,
    /// 单轮 token 预算。`None` 不限。
    pub max_tokens_per_turn: Option<u64>,
}

/// 便捷构造：只有名字、提示、剧本和断言。
///
/// window 缺省不设（用模型默认）。要测压缩的用例自己填。
impl Case {
    /// 设一个更小的窗口，用来逼出压缩。
    pub fn with_window(mut self, window: usize) -> Self {
        self.window = Some(window);
        self
    }
}

/// 一次工具调用在事件流里留下的痕迹。
#[derive(Debug, Clone)]
pub struct ToolInvocation {
    /// 工具名。
    pub name: String,
    /// 是否成功。
    pub ok: bool,
}

/// 跑完一个用例之后能观察到的东西。
pub struct Outcome {
    /// 临时工作目录 —— 断言里可以看它下面的文件。
    pub cwd: std::path::PathBuf,
    /// 模型最后的文本回复。
    pub final_text: String,
    /// 跑过的工具调用（按顺序）。
    pub tool_calls: Vec<ToolInvocation>,
    /// 发给模型的请求体（按顺序）。看 `requests.len()` 就知道跑了几轮。
    pub requests: Vec<serde_json::Value>,
    /// 本轮如果出错，这里是错误信息。
    pub error: Option<String>,
    /// 这一轮是怎么结束的（`Completed` / `BudgetExhausted` / …）。
    pub end_reason: Option<String>,
    /// 这一轮写了多少条 trace。
    pub trace_count: usize,
    /// 临时目录的生命周期靠它顶着 —— 断言跑完之前不能被删。
    _dir: tempfile::TempDir,
}

impl Outcome {
    /// 按用例的 `check` 判定，失败返回可读的原因。
    pub fn verify(&self, case: &Case) -> Result<(), String> {
        if let Some(e) = &self.error {
            return Err(format!("这一轮出错了：{e}"));
        }
        (case.check)(self)
    }
}

/// 跑一个用例。
///
/// 每次都在独立的临时目录 + 独立的内存数据库里跑 —— 用例之间
/// 互不影响，也不碰 `~/.zex` 里用户的真实数据。
pub async fn run(case: &Case) -> Outcome {
    let dir = tempfile::tempdir().expect("建临时目录");
    let cwd = dir.path().to_path_buf();
    let mock = MockLlm::start(case.replies.clone()).await;

    let provider = ProviderConfig {
        kind: ProviderKind::OpenAiCompat,
        base_url: mock.base_url.clone(),
        api_key_env: None,
        headers: Default::default(),
    };

    let mut cfg = AgentConfig::new(provider, "mock-model", cwd.clone());
    // L0/L1/L2 直接放行：否则每步都要审批，用例压根跑不下去。
    // L3（不可逆）仍然会问 —— 用例不该调这种工具。
    cfg.mode = RunMode::FullAccess;
    if let Some(w) = case.window {
        cfg.budget.window = w;
    }
    cfg.max_tokens_per_turn = case.max_tokens_per_turn;

    let store = Store::open(cwd.join("zex.db")).expect("建库");
    // 留一份句柄：跑完之后要查 trace 写了没有
    let probe = store.clone();
    let mut agent = match zex_agent::Agent::new(cfg, zex_tools::default_tools(), store) {
        Ok(a) => a,
        Err(e) => {
            return Outcome {
                cwd,
                final_text: String::new(),
                tool_calls: Vec::new(),
                requests: Vec::new(),
                error: Some(format!("建 agent 失败: {e}")),
                end_reason: None,
                trace_count: 0,
                _dir: dir,
            };
        }
    };

    // 通过事件流收集工具调用（断言要看"调了什么、成没成功"）
    let (tx, mut rx) = mpsc::channel(256);
    let collected = tokio::spawn(async move {
        // ToolCallEnd 只带 call_id，工具名在 ToolCallBegin 里 —— 按 id 配对。
        let mut names: std::collections::HashMap<String, String> = std::collections::HashMap::new();
        let mut out = Vec::new();
        let mut end_reason = None;
        while let Some(ev) = rx.recv().await {
            match ev {
                zex_core::CoreEvent::ToolCallBegin { call_id, name, .. } => {
                    names.insert(call_id.as_str().to_string(), name);
                }
                zex_core::CoreEvent::ToolCallEnd { call_id, ok, .. } => {
                    let name = names
                        .remove(call_id.as_str())
                        .unwrap_or_else(|| "(未知)".to_string());
                    out.push(ToolInvocation { name, ok });
                }
                zex_core::CoreEvent::TurnEnded { reason, .. } => {
                    end_reason = Some(format!("{reason:?}"));
                }
                _ => {}
            }
        }
        (out, end_reason)
    });

    let turned = agent.run_turn(case.prompt.clone(), Some(&tx)).await;
    drop(tx);
    let (tool_calls, end_reason) = collected.await.unwrap_or_default();

    let (final_text, error) = match turned {
        Ok(t) => (t, None),
        Err(e) => (String::new(), Some(e.to_string())),
    };

    let requests = mock.requests.lock().expect("锁").clone();
    Outcome {
        cwd,
        final_text,
        tool_calls,
        requests,
        error,
        end_reason,
        trace_count: probe.count_traces().unwrap_or(0),
        _dir: dir,
    }
}

/// 跑一组用例，把每个的结果打出来，返回失败的个数。
///
/// 一次跑完所有用例（而不是第一个失败就 return）—— 修一个改动
/// 常常同时影响好几个用例，看全貌才知道是不是整体退化。
pub async fn run_all(cases: &[Case]) -> usize {
    let mut failed = 0;
    for case in cases {
        let outcome = run(case).await;
        match outcome.verify(case) {
            Ok(()) => println!("  ✓ {}", case.name),
            Err(reason) => {
                failed += 1;
                println!("  ✗ {} —— {reason}", case.name);
            }
        }
    }
    println!(
        "\n{} 个用例，{} 通过，{} 失败",
        cases.len(),
        cases.len() - failed,
        failed
    );
    failed
}
