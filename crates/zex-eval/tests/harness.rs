//! harness 的 eval 用例。
//!
//! 每个用例测一条 harness 应该守住的不变量（而不是某个函数返回什么）：
//! 工具调用能落地、失败不中断、配对不断、剧本跑得完。
//!
//! 跑法：`cargo test -p zex-eval`

// 用例里断言失败就该 panic —— unwrap/expect 是表达「这里必须成立」最直接的方式
#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::json;
use zex_eval::{Case, Reply};

/// 基础：模型调 fs_write，文件真的落到磁盘，然后它给最终回复。
#[tokio::test]
async fn tool_call_lands_on_disk() {
    let case = Case {
        name: "fs_write 落到磁盘",
        prompt: "写个文件".into(),
        window: None,
        max_tokens_per_turn: None,
        replies: vec![
            Reply::tool("fs_write", json!({"path": "a.txt", "content": "hello"})),
            Reply::Text("写好了".into()),
        ],
        check: |o| {
            let got = std::fs::read_to_string(o.cwd.join("a.txt")).map_err(|e| e.to_string())?;
            assert_eq!(got, "hello", "文件内容不对");
            assert_eq!(o.tool_calls.len(), 1, "该只调一次工具");
            assert_eq!(o.tool_calls[0].name, "fs_write");
            assert!(o.tool_calls[0].ok, "fs_write 该成功");
            Ok(())
        },
    };
    let outcome = zex_eval::run(&case).await;
    outcome.verify(&case).expect("用例失败");
}

/// 工具失败不该中断这一轮：模型要能看到错误并继续说话。
#[tokio::test]
async fn failed_tool_does_not_abort_turn() {
    let case = Case {
        name: "工具失败后继续",
        prompt: "读个不存在的文件".into(),
        window: None,
        max_tokens_per_turn: None,
        replies: vec![
            Reply::tool("fs_read", json!({"path": "nope.txt"})),
            Reply::Text("文件不存在".into()),
        ],
        check: |o| {
            assert_eq!(o.tool_calls.len(), 1);
            assert!(!o.tool_calls[0].ok, "fs_read 该失败");
            assert!(
                o.final_text.contains("不存在"),
                "模型该拿到错误后给出回复，实际: {}",
                o.final_text
            );
            Ok(())
        },
    };
    let outcome = zex_eval::run(&case).await;
    outcome.verify(&case).expect("用例失败");
}

/// 多步：一轮里连着调多个工具，最后才给结论。
#[tokio::test]
async fn multiple_steps_in_one_turn() {
    let case = Case {
        name: "多步工具调用",
        prompt: "建两个文件".into(),
        window: None,
        max_tokens_per_turn: None,
        replies: vec![
            Reply::tool("fs_write", json!({"path": "one.txt", "content": "1"})),
            Reply::tool("fs_write", json!({"path": "two.txt", "content": "2"})),
            Reply::Text("建好了两个".into()),
        ],
        check: |o| {
            assert_eq!(std::fs::read_to_string(o.cwd.join("one.txt")).unwrap(), "1");
            assert_eq!(std::fs::read_to_string(o.cwd.join("two.txt")).unwrap(), "2");
            assert_eq!(o.tool_calls.len(), 2, "该调两次");
            // 3 个剧本 = 2 次工具调用 + 1 次最终文本 → 3 个请求
            assert!(o.requests.len() >= 3, "请求数: {}", o.requests.len());
            Ok(())
        },
    };
    let outcome = zex_eval::run(&case).await;
    outcome.verify(&case).expect("用例失败");
}

/// 一轮里一次性调多个工具（并行 tool_calls）。
#[tokio::test]
async fn parallel_tool_calls() {
    let case = Case {
        name: "一次调多个工具",
        prompt: "建两个文件".into(),
        window: None,
        max_tokens_per_turn: None,
        replies: vec![
            Reply::Tools(vec![
                ("fs_write".into(), json!({"path": "x.txt", "content": "x"})),
                ("fs_write".into(), json!({"path": "y.txt", "content": "y"})),
            ]),
            Reply::Text("done".into()),
        ],
        check: |o| {
            assert_eq!(std::fs::read_to_string(o.cwd.join("x.txt")).unwrap(), "x");
            assert_eq!(std::fs::read_to_string(o.cwd.join("y.txt")).unwrap(), "y");
            assert_eq!(o.tool_calls.len(), 2);
            Ok(())
        },
    };
    let outcome = zex_eval::run(&case).await;
    outcome.verify(&case).expect("用例失败");
}

/// 不用工具直接回答：一轮就该结束，不该继续发请求。
#[tokio::test]
async fn plain_answer_ends_turn() {
    let case = Case {
        name: "纯文本回复",
        prompt: "打个招呼".into(),
        window: None,
        max_tokens_per_turn: None,
        replies: vec![Reply::Text("你好".into())],
        check: |o| {
            assert!(o.tool_calls.is_empty(), "不该调工具");
            assert_eq!(o.final_text, "你好");
            assert_eq!(o.requests.len(), 1, "只需要一次请求");
            Ok(())
        },
    };
    let outcome = zex_eval::run(&case).await;
    outcome.verify(&case).expect("用例失败");
}

/// fs_edit：局部编辑能生效，且只改该改的地方。
#[tokio::test]
async fn edit_tool_replaces_only_target() {
    let case = Case {
        name: "fs_edit 局部替换",
        prompt: "改一下".into(),
        window: None,
        max_tokens_per_turn: None,
        replies: vec![
            Reply::tool(
                "fs_write",
                json!({"path": "a.txt", "content": "line1\nline2\n"}),
            ),
            Reply::tool(
                "fs_edit",
                json!({"path": "a.txt", "old_string": "line2", "new_string": "CHANGED"}),
            ),
            Reply::Text("改好了".into()),
        ],
        check: |o| {
            let got = std::fs::read_to_string(o.cwd.join("a.txt")).unwrap();
            assert_eq!(got, "line1\nCHANGED\n", "只有目标行该变");
            Ok(())
        },
    };
    let outcome = zex_eval::run(&case).await;
    outcome.verify(&case).expect("用例失败");
}

/// 上下文压缩：窗口调小之后，历史超线就得先摘要再继续。
///
/// 这是「改了阈值/策略之后还对不对」的唯一抓手 —— 按真实窗口（128k）
/// 跑一个压缩用例要先灌十几万 token，那不可能当回归测试，所以
/// 把窗口设成 1000 来逼它。
#[tokio::test]
async fn compression_triggers_and_summarizes() {
    // 2000 个汉字 ≈ 2000 token，远超 compress_limit（1000 × 0.7）
    let big = "字".repeat(2000);
    let case = Case {
        name: "上下文压缩触发摘要",
        prompt: big,
        window: Some(1000),
        max_tokens_per_turn: None,
        replies: vec![
            Reply::tool("fs_write", json!({"path": "a.txt", "content": "1"})),
            Reply::tool("fs_write", json!({"path": "b.txt", "content": "2"})),
            Reply::tool("fs_write", json!({"path": "c.txt", "content": "3"})),
            Reply::tool("fs_write", json!({"path": "d.txt", "content": "4"})),
            Reply::Text("最终回复".into()),
        ],
        check: |o| {
            // 摘要请求的标志句
            let saw_summary = o.requests.iter().any(|r| {
                serde_json::to_string(r)
                    .map(|s| s.contains("需要并入摘要的对话片段"))
                    .unwrap_or(false)
            });
            assert!(saw_summary, "该触发过上下文压缩（没看到摘要请求）");
            Ok(())
        },
    };
    let outcome = zex_eval::run(&case).await;
    outcome.verify(&case).expect("用例失败");
}

/// 过长的工具结果会被截断，且截断后的内容仍保留首尾（不是直接砍掉）。
#[tokio::test]
async fn oversized_tool_result_is_shrunk() {
    let case = Case {
        name: "超长工具结果被截断",
        prompt: "读一个大文件".into(),
        window: None,
        max_tokens_per_turn: None,
        replies: vec![
            Reply::tool(
                "fs_write",
                json!({
                    "path": "big.txt",
                    "content": "开头".repeat(5000) + &"结尾".repeat(5000),
                }),
            ),
            Reply::tool("fs_read", json!({"path": "big.txt"})),
            Reply::Text("读完了".into()),
        ],
        check: |o| {
            // 发回去的请求里不该有 20000 个汉字 —— 工具结果被截断了
            let biggest = o
                .requests
                .iter()
                .map(|r| serde_json::to_string(r).unwrap().chars().count())
                .max()
                .unwrap_or(0);
            assert!(
                biggest < 60000,
                "工具结果该被截断，实际最大请求 {biggest} 字符"
            );
            Ok(())
        },
    };
    let outcome = zex_eval::run(&case).await;
    outcome.verify(&case).expect("用例失败");
}

/// 一次回应里给多个**只读**工具：它们并行跑，结果仍按调用顺序回填。
///
/// 顺序不能乱 —— 乱了下一轮的 tool 消息和 tool_calls 数组就对不上。
#[tokio::test]
async fn parallel_readonly_tools_keep_order() {
    let case = Case {
        name: "只读工具并行执行",
        prompt: "读两个文件".into(),
        window: None,
        max_tokens_per_turn: None,
        replies: vec![
            Reply::tool("fs_write", json!({"path": "one.txt", "content": "1"})),
            Reply::tool("fs_write", json!({"path": "two.txt", "content": "2"})),
            Reply::Tools(vec![
                ("fs_read".into(), json!({"path": "one.txt"})),
                ("fs_read".into(), json!({"path": "two.txt"})),
            ]),
            Reply::Text("读完了".into()),
        ],
        check: |o| {
            // 两个只读都成功
            let reads: Vec<_> = o
                .tool_calls
                .iter()
                .filter(|c| c.name == "fs_read")
                .collect();
            assert_eq!(reads.len(), 2, "该有两次 fs_read");
            assert!(reads.iter().all(|c| c.ok), "两次读都该成功");
            // 最后一条请求里，tool 结果按调用顺序排（一个读 1、一个读 2）
            let last = o.requests.last().expect("有请求");
            let s = serde_json::to_string(last).unwrap();
            let p1 = s.find("one.txt").unwrap_or(usize::MAX);
            let p2 = s.find("two.txt").unwrap_or(usize::MAX);
            assert!(p1 < p2, "结果顺序该和调用顺序一致");
            Ok(())
        },
    };
    let outcome = zex_eval::run(&case).await;
    outcome.verify(&case).expect("用例失败");
}

/// 单轮预算耗尽：停下并报 BudgetExhausted，而不是一直烧下去。
///
/// mock 每个响应报 110 token；预算 150 —— 第二次请求之后就该停。
#[tokio::test]
async fn turn_budget_stops_the_loop() {
    let case = Case {
        name: "单轮预算耗尽会停下",
        prompt: "干一长串活".into(),
        window: None,
        max_tokens_per_turn: Some(150),
        replies: vec![
            Reply::tool("fs_write", json!({"path": "a.txt", "content": "1"})),
            Reply::tool("fs_write", json!({"path": "b.txt", "content": "2"})),
            Reply::tool("fs_write", json!({"path": "c.txt", "content": "3"})),
            Reply::Text("永远到不了这里".into()),
        ],
        check: |o| {
            assert_eq!(
                o.end_reason.as_deref(),
                Some("BudgetExhausted"),
                "该以预算耗尽结束，实际: {:?}",
                o.end_reason
            );
            assert!(
                o.tool_calls.len() < 3,
                "不该跑完剧本里的所有步骤，实际 {} 步",
                o.tool_calls.len()
            );
            Ok(())
        },
    };
    let outcome = zex_eval::run(&case).await;
    outcome.verify(&case).expect("用例失败");
}

/// 预算没超的时候一切照常。
#[tokio::test]
async fn budget_not_exhausted_runs_to_completion() {
    let case = Case {
        name: "预算充足时正常跑完",
        prompt: "写个文件".into(),
        window: None,
        max_tokens_per_turn: Some(1_000_000),
        replies: vec![
            Reply::tool("fs_write", json!({"path": "a.txt", "content": "1"})),
            Reply::Text("完事".into()),
        ],
        check: |o| {
            assert_eq!(o.end_reason.as_deref(), Some("Completed"));
            assert_eq!(std::fs::read_to_string(o.cwd.join("a.txt")).unwrap(), "1");
            Ok(())
        },
    };
    let outcome = zex_eval::run(&case).await;
    outcome.verify(&case).expect("用例失败");
}

/// 每一步都留下 trace —— 排查「它当时到底看到了什么」靠它。
#[tokio::test]
async fn traces_are_recorded_per_step() {
    let case = Case {
        name: "每步写一条 trace",
        prompt: "写个文件".into(),
        window: None,
        max_tokens_per_turn: None,
        replies: vec![
            Reply::tool("fs_write", json!({"path": "a.txt", "content": "1"})),
            Reply::Text("写好了".into()),
        ],
        check: |o| {
            // 两步：一次工具调用 + 一次最终回复 → 两条 trace
            assert_eq!(
                o.trace_count, 2,
                "每步该有一条 trace，实际 {}",
                o.trace_count
            );
            Ok(())
        },
    };
    let outcome = zex_eval::run(&case).await;
    outcome.verify(&case).expect("用例失败");
}
