//! 本地 mock 模型端点：把「模型这一轮说什么」脚本化。
//!
//! 走的是**真实链路** —— reqwest 发 HTTP、zex-llm 解析 SSE、agent 跑
//! 完整的工具循环。只有"模型说了什么"是预设的。
//!
//! 这样测到的是 harness 自己的行为（工具调用、配对修复、压缩、中断），
//! 而不是某个桩函数。真实模型是随机的、要花钱的、跑一次十几秒 ——
//! 当不了回归测试的底座。
//!
//! 用的是 OpenAI 兼容格式（`/v1/chat/completions` + SSE），因为
//! 这也是本地模型（Ollama / vLLM）走的那条路。

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

/// 模型这一轮该做什么。
#[derive(Debug, Clone)]
pub enum Reply {
    /// 说一句话，本轮结束。
    Text(String),
    /// 调一个工具。
    Tool {
        /// 工具名。
        name: String,
        /// 工具参数。
        args: Value,
    },
    /// 一轮里连着调多个工具。
    Tools(Vec<(String, Value)>),
    /// 服务端返回 500（测错误恢复）。
    Fail(String),
}

impl Reply {
    /// 便捷构造：调一个工具。
    pub fn tool(name: &str, args: Value) -> Self {
        Reply::Tool {
            name: name.to_string(),
            args,
        }
    }
}

/// 一个跑在 127.0.0.1 上的 mock 模型端点。
pub struct MockLlm {
    /// 填进 `ProviderConfig.base_url` 的地址。
    pub base_url: String,
    /// 收到的请求体（按到达顺序）。断言可以从中看出压缩有没有发生。
    pub requests: Arc<Mutex<Vec<Value>>>,
    /// 还没用掉的剧本。
    queue: Arc<Mutex<VecDeque<Reply>>>,
}

impl MockLlm {
    /// 起一个端点，`replies` 是依次要给出的回答。
    ///
    /// 剧本用完之后一律回「（剧本用完了）」—— 出现这句话通常说明
    /// 用例里的对话比预期多了一轮，是个值得注意的信号。
    pub async fn start(replies: Vec<Reply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("绑定 mock 端口");
        let addr = listener.local_addr().expect("取端口");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let queue = Arc::new(Mutex::new(VecDeque::from(replies)));

        let reqs = requests.clone();
        let q = queue.clone();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let reqs = reqs.clone();
                let q = q.clone();
                // 每个连接单独一条任务：流式响应不能阻塞下一个请求
                tokio::spawn(async move {
                    handle(&mut sock, reqs, q).await;
                });
            }
        });

        Self {
            base_url: format!("http://{addr}/v1"),
            requests,
            queue,
        }
    }

    /// 已经收到的请求数。
    pub fn request_count(&self) -> usize {
        self.requests.lock().expect("锁").len()
    }

    /// 还剩几条没用到。
    pub fn remaining(&self) -> usize {
        self.queue.lock().expect("锁").len()
    }
}

/// 处理一个连接：读请求 → 记录 → 按剧本回 SSE。
async fn handle(
    sock: &mut tokio::net::TcpStream,
    requests: Arc<Mutex<Vec<Value>>>,
    queue: Arc<Mutex<VecDeque<Reply>>>,
) {
    let Some(body) = read_request(sock).await else {
        return;
    };
    let req: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
    requests.lock().expect("锁").push(req);

    let reply = queue
        .lock()
        .expect("锁")
        .pop_front()
        .unwrap_or_else(|| Reply::Text("（剧本用完了）".into()));

    match reply {
        Reply::Fail(msg) => {
            let body = json!({"error": {"message": msg, "type": "server_error"}}).to_string();
            let resp = format!(
                "HTTP/1.1 500 Internal Server Error\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
        other => {
            let sse = render_sse(&other);
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n";
            let _ = sock.write_all(head.as_bytes()).await;
            let _ = sock.write_all(sse.as_bytes()).await;
        }
    }
    let _ = sock.shutdown().await;
}

/// 读一个 HTTP 请求，返回 body。
async fn read_request(sock: &mut tokio::net::TcpStream) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let head_end;
    loop {
        let n = sock.read(&mut chunk).await.ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find(&buf, b"\r\n\r\n") {
            head_end = pos + 4;
            break;
        }
        if buf.len() > 8 * 1024 * 1024 {
            return None;
        }
    }

    let head = String::from_utf8_lossy(&buf[..head_end]).to_lowercase();
    let len: usize = head
        .lines()
        .find_map(|l| l.strip_prefix("content-length:"))
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(0);

    while buf.len() < head_end + len {
        let n = sock.read(&mut chunk).await.ok()?;
        if n == 0 {
            break;
        }
        buf.extend_from_slice(&chunk[..n]);
    }
    Some(buf[head_end..(head_end + len).min(buf.len())].to_vec())
}

/// 把一条剧本渲染成 OpenAI 兼容的 SSE 文本。
fn render_sse(reply: &Reply) -> String {
    let mut out = String::new();
    let mut push = |v: Value| {
        out.push_str(&format!("data: {v}\n\n"));
    };

    let base = json!({
        "id": "chatcmpl-mock",
        "object": "chat.completion.chunk",
        "created": 1,
        "model": "mock",
    });
    let mk = |delta: Value, finish: Value| {
        let mut v = base.clone();
        v["choices"] = json!([{"index": 0, "delta": delta, "finish_reason": finish}]);
        v
    };
    let usage = json!({"prompt_tokens": 100, "completion_tokens": 10, "total_tokens": 110});

    match reply {
        Reply::Text(t) => {
            push(mk(json!({"role": "assistant", "content": t}), Value::Null));
            let mut last = mk(json!({}), json!("stop"));
            last["usage"] = usage;
            push(last);
        }
        Reply::Tool { name, args } => {
            let calls = vec![(name.clone(), args.clone())];
            push_tool_deltas(&calls, &mk, &mut push);
            let mut last = mk(json!({}), json!("tool_calls"));
            last["usage"] = usage;
            push(last);
        }
        Reply::Tools(calls) => {
            push_tool_deltas(calls, &mk, &mut push);
            let mut last = mk(json!({}), json!("tool_calls"));
            last["usage"] = usage;
            push(last);
        }
        Reply::Fail(_) => unreachable!("Fail 走 HTTP 500，不渲染 SSE"),
    }

    out.push_str("data: [DONE]\n\n");
    out
}

/// 把一组工具调用渲染成 `tool_calls` 增量。
fn push_tool_deltas(
    calls: &[(String, Value)],
    mk: &impl Fn(Value, Value) -> Value,
    push: &mut impl FnMut(Value),
) {
    for (i, (name, args)) in calls.iter().enumerate() {
        let delta = json!({
            "role": "assistant",
            "tool_calls": [{
                "index": i,
                "id": format!("call_{i}"),
                "type": "function",
                "function": {
                    "name": name,
                    "arguments": args.to_string(),
                }
            }]
        });
        push(mk(delta, Value::Null));
    }
}

/// 在字节串里找子串。
fn find(hay: &[u8], needle: &[u8]) -> Option<usize> {
    hay.windows(needle.len()).position(|w| w == needle)
}
