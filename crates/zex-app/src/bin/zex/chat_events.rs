//! 事件流与审批。
//!
//! handle_event、流式输出收尾、审批应答、toast。
//!
//! 从 `main.rs` 拆出来的。

#![allow(clippy::too_many_arguments)]

use super::*;

impl ChatView {
    /// 渲染虚拟列表的第 `ix` 行。
    ///
    /// `messages.len()` 那一行留给流式中的回复 —— 这样"正在输出"和
    /// "已落定的消息"共用同一套跟随逻辑，不必单独处理滚动。
    pub(crate) fn render_row(
        &self,
        ix: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let inner = if ix < self.messages.len() {
            self.render_message(&self.messages[ix], ix, 1.0, cx)
        } else {
            self.render_streaming(cx)
        };
        // 左右留出呼吸：不加这层，正文会直接贴到侧栏和窗口右边框上。
        // 上下只留 2px —— 行间距已经由 `with_row_style` 统一管着，
        // 这里再加一份就是双份空隙
        div()
            .px(px(FEED_PAD_X))
            .py(px(2.0))
            .child(inner)
            .into_any_element()
    }

    /// 正在流式输出的那条回复。
    pub(crate) fn render_streaming(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(text) = self.streaming.as_ref() else {
            return div().into_any_element();
        };

        if text.is_empty() {
            // 请求已发出但还没吐字：界面上必须有东西，
            // 否则用户看到的是一个静默的空白，会以为卡死
            return div()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_lg()
                                .text_color(rgb(palette().text_dim))
                                .child("思考中"),
                        )
                        // 静态圆点一眼就被当成装饰；让它呼吸起来，
                        // 才看得出"这东西还活着"
                        .child(
                            div()
                                .size(px(6.0))
                                .rounded_full()
                                .bg(rgb(palette().brand))
                                .with_animation(
                                    "thinking-dot",
                                    gpui_kit::Animation::new(std::time::Duration::from_millis(
                                        1200,
                                    ))
                                    .repeat()
                                    .with_max_fps(30.0)
                                    .with_easing(|t: f32| (t * std::f32::consts::PI).sin()),
                                    |el, t| el.opacity(0.25 + 0.75 * t),
                                ),
                        ),
                )
                .into_any_element();
        }

        let content = markdown(text.clone()).into_any_element();
        let _ = cx;
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(content)
            // 正文末尾一个跳动的小方块：文字正在一个词一个词地长出来，
            // 没有这个标记，用户分不清"它还在写"和"它写完了在等我"
            .child(
                div()
                    .w(px(7.0))
                    .h(px(15.0))
                    .rounded(px(2.0))
                    .bg(rgb(palette().brand))
                    .with_animation(
                        "stream-caret",
                        gpui_kit::Animation::new(std::time::Duration::from_millis(900))
                            .repeat()
                            // 硬切换而不是渐变：光标就是该跳，渐隐渐显
                            // 看着像在喘气，反而分散注意力
                            .with_easing(|t: f32| if t < 0.5 { 1.0 } else { 0.0 })
                            .with_max_fps(10.0),
                        |el, t| el.opacity(0.1 + 0.9 * t),
                    ),
            )
            .into_any_element()
    }

    /// 打开右侧面板，看某个子智能体在干什么。
    ///
    /// 从库里读一份快照 —— 切会话那套会丢掉当前对话，而用户这里
    /// 只是想「瞄一眼」。
    /// 当前会话派生的子智能体。
    ///
    /// 团队是**按会话**的：registry 里存着所有会话派出去的 agent，
    /// 但界面上只该看到自己这边的 —— 否则切到别的对话，
    /// 门口还杵着一队不相干的人在报进度。
    pub(crate) fn visible_team(&self) -> Vec<&zex_core::event::SubAgentView> {
        self.team
            .iter()
            .filter(|a| a.parent_session == self.active_session)
            .collect()
    }

    pub(crate) fn open_subagent_panel(&mut self, id: &str, cx: &mut Context<Self>) {
        let info = self.team.iter().find(|a| a.id == id).cloned();
        let (session, description, status, id) = match info {
            Some(a) => (a.session, a.description, a.status, a.id),
            None => {
                // 团队快照里没有（可能被 try_send 丢了），查库
                match self
                    .store
                    .list_sub_agents()
                    .ok()
                    .and_then(|list| list.into_iter().find(|r| r.id == id))
                {
                    Some(r) => (r.session_id, r.description, format!("{:?}", r.status), r.id),
                    None => return,
                }
            }
        };

        let messages = load_session_items(&self.store, &session);
        let tab = PanelTab::SubAgent(SubAgentPanel {
            id,
            session,
            description,
            status,
            messages,
            streaming: None,
        });
        self.activate_or_push_tab(tab, cx);
    }

    /// 把标签放进来：已有同键的就切过去，没有才新建一页。
    pub(crate) fn activate_or_push_tab(&mut self, tab: PanelTab, cx: &mut Context<Self>) {
        let key = tab.key();
        let panel = self.right_panel.get_or_insert_with(|| RightPanel {
            tabs: Vec::new(),
            active: 0,
        });
        match panel.tabs.iter().position(|t| t.key() == key) {
            Some(i) => panel.active = i,
            None => {
                panel.tabs.push(tab);
                panel.active = panel.tabs.len() - 1;
            }
        }
        cx.notify();
    }

    /// 在右侧面板打开一个文件。
    ///
    /// 已经开着就切过去，不重复开标签 —— 反复点同一个文件
    /// 会攒出一排一模一样的页。
    pub(crate) fn open_file_tab(&mut self, path: &str, cx: &mut Context<Self>) {
        let abs = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("{}/{}", self.cwd.trim_end_matches('/'), path)
        };
        let tab = PanelTab::File(load_file_preview(&abs, &self.cwd));
        self.activate_or_push_tab(tab, cx);
    }

    /// 关掉第 `i` 个标签；全关完就把面板收起来。
    pub(crate) fn close_panel_tab(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(panel) = &mut self.right_panel else {
            return;
        };
        if i >= panel.tabs.len() {
            return;
        }
        panel.tabs.remove(i);
        if panel.tabs.is_empty() {
            self.right_panel = None;
        } else if panel.active >= panel.tabs.len() {
            panel.active = panel.tabs.len() - 1;
        } else if panel.active > i {
            panel.active -= 1;
        }
        cx.notify();
    }

    /// 从队列里挑一个审批摆出来。
    ///
    /// 优先当前会话 —— 用户正看着这个，替他串行处理最符合直觉。
    /// 别的会话的请求会一直排着，直到切过去。
    pub(crate) fn show_next_approval(&mut self, cx: &mut Context<Self>) {
        if self.approval.is_some() {
            return;
        }
        let pos = self
            .pending_approvals
            .iter()
            .position(|(s, _)| *s == self.active_session);
        if let Some(pos) = pos {
            let (_, req) = self.pending_approvals.remove(pos);
            self.flush_streaming(cx);
            self.status = "等待确认".into();
            self.approval = Some(req);
        } else if !self.pending_approvals.is_empty() {
            self.status = format!("其它会话有 {} 个待确认", self.pending_approvals.len());
        }
        cx.notify();
    }

    /// 把运行模式推给内核，并处理"正挂着的那条审批"。
    ///
    /// 只改界面状态是不够的：模式是**按轮**取快照的，任务跑一半时切到
    /// 完全访问，那一轮手里还是老模式，于是继续弹确认。用户看到的就是
    /// "我都切完全访问了，怎么还问我"。所以这里多走两步：
    ///
    /// 1. 发 `SetMode` 给内核，改掉那一轮共享的那个句柄 —— 下一句命令起效；
    /// 2. 已经弹出来的那条，按新模式重新判一次，能放行就直接放行，
    ///    不然用户还得为"切模式之前问的那一句"再点一次。
    ///
    /// 第 2 步**绝不碰不可逆操作**：L3 永远逐次确认，这是底线，
    /// 切什么模式都不豁免。
    pub(crate) fn push_mode_to_kernel(&mut self, mode: zex_core::RunMode, cx: &mut Context<Self>) {
        let session = zex_core::SessionId::from(self.active_session.clone());
        let _ = self.cmd_tx.try_send(UiCommand::SetMode { session, mode });

        // 判据不在这里手写：问策略层"这个模式会不会放行这一档风险"，
        // 免得矩阵抄两份、抄漏一格就退化成"切了还问"
        let Some(req) = self.approval.as_ref() else {
            return;
        };
        if zex_policy::auto_allows(mode, req.risk) {
            // 复用正常审批路径：一样的落库、一样的"处理下一个"
            self.respond(true, false, cx);
        }
    }

    pub(crate) fn respond(&mut self, approve: bool, remember: bool, cx: &mut Context<Self>) {
        let Some(req) = self.approval.take() else {
            return;
        };
        let broker = self.broker.clone();
        let id: ApprovalId = req.id.clone();
        let grantable = req.grantable;

        self.status = if approve {
            "执行中…".into()
        } else {
            "已拒绝".into()
        };
        self.notify_im_approval_result(&req.tool, approve, &self.active_session);
        // 处理完一个就摆出下一个，别让排队的一直等着
        self.show_next_approval(cx);

        cx.spawn(async move |_this, _cx| {
            if approve {
                let scope = if remember && grantable {
                    Some(RememberScope::Pattern {
                        pattern: None,
                        days: None,
                    })
                } else {
                    None
                };
                let _ = broker
                    .resolve(
                        &id,
                        zex_agent::ApprovalDecision::Approve { remember: scope },
                    )
                    .await;
            } else {
                let _ = broker
                    .resolve(
                        &id,
                        zex_agent::ApprovalDecision::Reject {
                            reason: "用户在界面上拒绝".into(),
                        },
                    )
                    .await;
            }
        })
        .detach();

        cx.notify();
    }

    /// 这个事件是否属于当前正在看的会话。
    ///
    /// 并行执行时内核会同时产出多个会话的事件；不属于当前会话的
    /// 一律不往视图里放，否则两个任务的内容会串在一起。
    pub(crate) fn is_active(&self, session: &zex_core::SessionId) -> bool {
        session.as_str() == self.active_session
    }

    /// 后台会话跑完：浮一条提示 + 弹系统通知。
    ///
    /// 只在用户**没看着**那个会话时叫：正盯着的那个，结果就在眼前。
    /// 取消不提示 —— 那是用户自己按的，不需要再被告知一遍。
    pub(crate) fn announce_finished(
        &mut self,
        session: &zex_core::SessionId,
        reason: &zex_core::EndReason,
        cx: &mut Context<Self>,
    ) {
        let (what, kind) = match reason {
            zex_core::EndReason::Completed => ("任务完成", ToastKind::Done),
            zex_core::EndReason::MaxSteps { .. } => ("步数已达上限，先停下了", ToastKind::Done),
            zex_core::EndReason::BudgetExhausted => ("上下文预算用尽，先停下了", ToastKind::Done),
            zex_core::EndReason::Failed { .. } => ("执行出错", ToastKind::Error),
            // 用户自己按的停止，不用再通知一遍
            zex_core::EndReason::Cancelled => return,
        };

        let title = self
            .sessions
            .iter()
            .find(|s| s.id == session.as_str())
            .map(|s| s.title.trim().to_string())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| "会话".into());

        let text = format!("{title} · {what}");
        self.push_toast(text.clone(), Some(session.to_string()), kind, cx);

        // 系统通知放在独立线程：`show()` 是阻塞的（Linux 走 DBus 往返），
        // 在 UI 线程上调会把窗口卡一下
        std::thread::spawn(move || {
            let _ = notify_rust::Notification::new()
                .appname("Zex")
                .summary("Zex")
                .body(&text)
                .timeout(notify_rust::Timeout::Milliseconds(6000))
                .show();
        });
    }

    /// 浮一条提示，几秒后自己消失。
    pub(crate) fn push_toast(
        &mut self,
        text: String,
        session: Option<String>,
        kind: ToastKind,
        cx: &mut Context<Self>,
    ) {
        let id = self.next_toast_id;
        self.next_toast_id += 1;
        self.toasts.push(Toast {
            id,
            text,
            session,
            kind,
        });
        cx.notify();

        // 同时浮超过三张就是刷屏了，老的先走
        while self.toasts.len() > 3 {
            self.toasts.remove(0);
        }

        cx.spawn(async move |this, cx| {
            // gpui 的执行器不是 tokio runtime，`tokio::time::sleep` 在这里
            // 会因为没有 reactor 直接 panic —— 用它自己的定时器
            cx.background_executor()
                .timer(std::time::Duration::from_secs(5))
                .await;
            this.update(cx, |this, cx| {
                this.toasts.retain(|t| t.id != id);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 把事件镜像到右侧面板。
    ///
    /// 返回 true 表示这个事件属于面板正在看的那个子智能体，已经消费掉，
    /// 不该再走主对话的逻辑。
    pub(crate) fn mirror_to_panel(&mut self, ev: &CoreEvent) -> bool {
        let Some(rp) = &mut self.right_panel else {
            return false;
        };
        let session = match ev {
            CoreEvent::TurnStarted { session, .. }
            | CoreEvent::Token { session, .. }
            | CoreEvent::Thinking { session, .. }
            | CoreEvent::ToolCallBegin { session, .. }
            | CoreEvent::ToolCallEnd { session, .. }
            | CoreEvent::TurnEnded { session, .. }
            | CoreEvent::ContextCompacted { session, .. } => session,
            _ => return false,
        };
        // 面板可能是文件标签在前、agent 在后，按 session 找那个 agent 页
        let Some(panel) = rp.tabs.iter_mut().find_map(|t| match t {
            PanelTab::SubAgent(p) if p.session == session.as_str() => Some(p),
            _ => None,
        }) else {
            return false;
        };

        match ev {
            CoreEvent::TurnStarted { .. } => {
                panel.streaming.get_or_insert_with(String::new);
                panel.status = "执行中".into();
            }
            CoreEvent::Token { text, .. } => {
                panel
                    .streaming
                    .get_or_insert_with(String::new)
                    .push_str(text);
            }
            CoreEvent::ToolCallBegin {
                name,
                arguments,
                risk,
                ..
            } => {
                // 先把攒着的文本落成一条消息，保持顺序
                if let Some(buf) = panel.streaming.take() {
                    if !buf.trim().is_empty() {
                        panel.messages.push(MsgItem {
                            kind: MsgKind::Assistant,
                            text: buf,
                        });
                    }
                }
                push_tool_step(
                    &mut panel.messages,
                    ToolStep {
                        name: name.clone(),
                        args: compact_args(arguments),
                        risk: risk.label().to_string(),
                        result: None,
                        preview: None,
                        image_src: None,
                    },
                );
            }
            CoreEvent::ToolCallEnd {
                ok, brief, image, ..
            } => {
                // 并进前面那条调用；配不上就单独摆一条
                if !merge_tool_result(&mut panel.messages, *ok, brief.clone(), image.clone()) {
                    push_tool_step(
                        &mut panel.messages,
                        ToolStep {
                            name: String::new(),
                            args: String::new(),
                            risk: String::new(),
                            result: Some(ToolOutcome {
                                ok: *ok,
                                output: brief.clone(),
                            }),
                            preview: None,
                            image_src: None,
                        },
                    );
                }
            }
            CoreEvent::TurnEnded { reason, .. } => {
                if let Some(buf) = panel.streaming.take() {
                    if !buf.trim().is_empty() {
                        panel.messages.push(MsgItem {
                            kind: MsgKind::Assistant,
                            text: buf,
                        });
                    }
                }
                panel.status = if matches!(reason, zex_core::EndReason::Completed) {
                    "已完成".into()
                } else {
                    "已结束".into()
                };
            }
            _ => {}
        }
        true
    }

    pub(crate) fn handle_event(
        &mut self,
        ev: CoreEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 扩展自检请求：工具那边在等回音，必须由 UI 线程画一帧才答得出来
        // 工作台布局被模型改过：以磁盘为准重读一次。
        // 不直接信任内存里的那份 —— 工具写的是文件，两边会分叉
        if matches!(&ev, CoreEvent::DashboardChanged) {
            if let Some(cfg) = zex_app::read_file_config() {
                self.config.dashboard = cfg.dashboard;
            }
            cx.notify();
            return;
        }
        if let CoreEvent::ExtensionCheck { id, app_id } = &ev {
            let (id, app_id) = (id.clone(), app_id.clone());
            self.run_extension_check(&id, &app_id, cx);
            return;
        }
        // 扩展的会话先认领：它的事件不该进主对话，也不该进子智能体面板
        if self.mirror_to_extension(&ev, cx) {
            cx.notify();
            return;
        }
        // 面板正在看的那个子智能体，它的事件直接喂给面板
        if self.mirror_to_panel(&ev) {
            cx.notify();
            return;
        }
        match ev {
            // 上面已经提前处理并 return，这里只是让 match 穷尽
            CoreEvent::ExtensionCheck { .. } => {}
            CoreEvent::DashboardChanged => {}
            CoreEvent::Transcribed { text, error } => {
                self.transcribing = false;
                match (text, error) {
                    (Some(t), _) => {
                        // 接到已有内容后面，别把用户打的字冲掉
                        let cur = self.input.read(cx).value().to_string();
                        let joined = if cur.trim().is_empty() {
                            t
                        } else {
                            format!("{cur} {t}")
                        };
                        // set_value 要 window，handle_event 这里拿不到，
                        // 走 update_in 借一帧
                        cx.spawn(async move |this, cx| {
                            this.update_in(cx, |this, window, cx| {
                                this.input
                                    .update(cx, |st, cx| st.set_value(joined, window, cx));
                                cx.notify();
                            })
                            .ok();
                        })
                        .detach();
                        self.status = "Ready".into();
                    }
                    (None, Some(e)) => {
                        self.messages.push(MsgItem {
                            kind: MsgKind::System,
                            text: format!("语音识别失败：{e}"),
                        });
                        self.status = "Ready".into();
                    }
                    _ => {}
                }
                cx.notify();
            }
            CoreEvent::PanelControl { open, agent } => {
                if open {
                    // 指定了就看那个；没指定就挑一个能看的 ——
                    // 优先正在跑的，其次最近的
                    let target = agent.or_else(|| {
                        let team = self.visible_team();
                        team.iter()
                            .find(|a| a.status == "执行中")
                            .or_else(|| team.first())
                            .map(|a| a.id.clone())
                    });
                    match target {
                        Some(id) => self.open_subagent_panel(&id, cx),
                        None => {
                            // 没子智能体可看：说清楚，而不是开了个空面板
                            self.messages.push(MsgItem {
                                kind: MsgKind::System,
                                text: "当前会话没有子智能体，右侧面板没有内容可显示".into(),
                            });
                            cx.notify();
                        }
                    }
                } else if self.right_panel.is_some() {
                    self.right_panel = None;
                    cx.notify();
                }
            }
            CoreEvent::TeamUpdated { agents } => {
                // 面板里开着的 agent 状态要跟着团队一起变，
                // 否则会出现「面板说已完成、团队说执行中」这种自相矛盾。
                if let Some(rp) = &mut self.right_panel {
                    for tab in &mut rp.tabs {
                        if let PanelTab::SubAgent(panel) = tab {
                            if let Some(a) = agents.iter().find(|a| a.id == panel.id) {
                                panel.status = a.status.clone();
                                panel.description = a.description.clone();
                            }
                        }
                    }
                }
                self.team = agents;
                self.tasks = load_tasks(&self.store);
                cx.notify();
            }
            CoreEvent::TurnStarted { session, turn: _ } => {
                // 先记下来，跟是不是当前会话无关 —— 侧栏要显示所有在跑的
                self.running_sessions.insert(session.to_string());
                if !self.is_active(&session) {
                    self.status = "其它会话在后台执行".into();
                    return;
                }
                self.streaming.get_or_insert_with(String::new);
                self.running = true;
                self.status = "思考中…".into();
            }
            CoreEvent::Token {
                session,
                turn: _,
                text,
            } => {
                if self.is_active(&session) {
                    self.streaming
                        .get_or_insert_with(String::new)
                        .push_str(&text);
                    self.sync_scroller(cx);
                }
            }
            CoreEvent::ToolCallBegin {
                session,
                name,
                arguments,
                risk,
                ..
            } => {
                if !self.is_active(&session) {
                    // 是我的子智能体吗？是的话把动作回流到主对话，
                    // 用户不用点进去也知道后台在干什么。
                    let owner = self
                        .team
                        .iter()
                        .find(|a| {
                            mirrors_into_active(&a.session, &a.parent_session, &self.active_session)
                        })
                        .map(|a| a.id.clone())
                        // 兜底：TeamUpdated 走的是 try_send，主对话流式输出
                        // 时通道可能被 token 挤满，团队事件就丢了。查一次库
                        // 比让子智能体的动作凭空消失强。
                        .or_else(|| {
                            self.store
                                .list_sub_agents()
                                .ok()?
                                .into_iter()
                                .find(|r| {
                                    mirrors_into_active(
                                        &r.session_id,
                                        &r.parent_session,
                                        &self.active_session,
                                    )
                                })
                                .map(|r| r.id)
                        });
                    if let Some(agent) = owner {
                        self.messages.push(MsgItem {
                            kind: MsgKind::SubAgentStep {
                                agent,
                                name: name.clone(),
                                args: compact_args(&arguments),
                            },
                            text: String::new(),
                        });
                        self.sync_scroller(cx);
                    }
                    // 其它会话的工具调用不上台面，但它确实在跑
                    self.status = format!("其它会话执行 {name}");
                } else {
                    self.flush_streaming(cx);
                    self.running_tool = Some(name.clone());
                    self.status = format!("执行 {name}");
                    push_tool_step(
                        &mut self.messages,
                        ToolStep {
                            name: name.clone(),
                            args: compact_args(&arguments),
                            risk: risk.label().to_string(),
                            result: None,
                            preview: preview_for(&name, &arguments),
                            image_src: image_src_for(&name, &arguments),
                        },
                    );
                    // 图片工具：调用一开始就去读/下载，用户不用等结果回来才看见
                    if let Some(src) = image_src_for(&name, &arguments) {
                        self.ensure_image(&src, cx);
                    }
                    self.sync_scroller(cx);
                }
            }
            CoreEvent::ToolCallEnd {
                session,
                ok,
                brief,
                image,
                ..
            } => {
                if !self.is_active(&session) {
                    return;
                }
                self.running_tool = None;
                self.status = "Ready".into();
                // 并进前面那条调用，而不是再追加一张卡
                if !merge_tool_result(&mut self.messages, ok, brief.clone(), image.clone()) {
                    push_tool_step(
                        &mut self.messages,
                        ToolStep {
                            name: String::new(),
                            args: String::new(),
                            risk: String::new(),
                            result: Some(ToolOutcome { ok, output: brief }),
                            preview: None,
                            image_src: image.clone(),
                        },
                    );
                }
                // 工具产出的图（截图、图表）在结果回来时才知道路径，
                // 调用那一刻只能对 show_image 这类预知参数的工具提前加载
                if let Some(src) = image {
                    self.ensure_image(&src, cx);
                }
                self.sync_scroller(cx);
            }
            CoreEvent::ApprovalRequired { session, req } => {
                // 先通知手机：电脑前的人可能不在，而这是唯一的出口
                self.notify_im_approval(&session, &req);
                let key = session.to_string();
                // 同一时刻只摆一个授权给用户看，其余排队。
                // 之前是直接覆盖：三个子智能体同时要授权时，前面两个
                // 会被静默挤掉，等它们超时失败，用户还不知道发生过。
                if self.approval.is_none() && key == self.active_session {
                    self.flush_streaming(cx);
                    self.status = "等待确认".into();
                    self.approval = Some(req);
                } else {
                    self.pending_approvals.push((key, req));
                    let n = self.pending_approvals.len();
                    self.status = if self.approval.is_some() {
                        format!("等待确认（还有 {n} 个排队）")
                    } else {
                        "其它会话有待确认的请求".into()
                    };
                }
            }
            CoreEvent::ContextCompacted {
                session,
                before_tokens,
                after_tokens,
                strategy,
                ..
            } => {
                if !self.is_active(&session) {
                    return;
                }
                self.messages.push(MsgItem {
                    kind: MsgKind::System,
                    text: format!(
                        "上下文已压缩（{strategy}）：{before_tokens} → {after_tokens} tokens"
                    ),
                });
            }
            CoreEvent::TurnEnded {
                session,
                reason,
                usage,
                steps,
                elapsed_ms,
                turn: _,
            } => {
                self.running_sessions.remove(session.as_str());
                // IM 发起的会话几乎总是"后台"的：用户正在电脑前看别的
                // 东西，话是从手机上说的。结果得回给手机
                if self.is_im_session(&session) {
                    self.reply_to_im(&session);
                }
                if !self.is_active(&session) {
                    // 后台会话跑完只是刷新待办，不动当前视图 ——
                    // 但用户可能已经切走了，得让他知道那边好了
                    self.tasks = load_tasks(&self.store);
                    self.announce_finished(&session, &reason, cx);
                    return;
                }
                self.flush_streaming(cx);
                // 取消/失败路径不会有 flush 收尾，这里兜住，避免输入框锁死
                self.streaming = None;
                self.running = false;
                self.cancelling = false;
                self.running_tool = None;
                self.usage.add(usage);
                self.status = "Ready".into();
                // 一轮跑完，工作台的待办列表得跟着变 —— 否则用户
                // 不切换视图就永远看到旧的"执行中"。
                self.tasks = load_tasks(&self.store);
                // 结束一定要说清楚。以前只在非 Completed 时提示，且打的是
                // `{reason:?}` 调试串 —— 用户既看不懂"MaxSteps"，
                // 也不知道完成了没有（复杂任务跑几小时，没有落款就只能猜）。
                self.messages.push(MsgItem {
                    kind: MsgKind::System,
                    text: end_reason_text(&reason, steps, elapsed_ms),
                });
                // 跑的时候用户又发的话，现在接着说。
                //
                // 必须排在结束语**之后**：信息流读下来是
                // 「回答 → 这轮完了 → 你的下一句」，把用户的话挤到结束语前面，
                // 看起来就像上一轮还没结束就收到了新的。
                if let Some(next) = self.queued.pop_front() {
                    // steering 的条目早就画过气泡了（插话当场就该看见），
                    // 补发时只发请求，不再画一遍
                    if !next.steered {
                        self.messages.push(MsgItem {
                            kind: MsgKind::User { images: next.shown },
                            text: next.text.clone(),
                        });
                    }
                    self.streaming = Some(String::new());
                    self.running = true;
                    self.status = "思考中…".into();
                    self.dispatch_prompt(next.text, next.images, cx);
                }
                // 必须同步条目数：对话流是 `MessageScroller`，它的条目数在
                // 初始化时就定了，`messages.push` 不会让它知道多了一条。
                // 少了这一行，结束提示会**永远渲染不出来** —— 这正是
                // "从来没告诉我任务完成了"的根因。
                self.sync_scroller(cx);
            }
            CoreEvent::SteerApplied { session, texts } => {
                if !self.is_active(&session) {
                    return;
                }
                // 已经并进上下文了 —— 从待办里划掉，别让 `TurnEnded`
                // 再把它当 follow-up 发一遍
                for t in texts {
                    if let Some(pos) = self.queued.iter().position(|q| q.steered && q.text == t) {
                        self.queued.remove(pos);
                    }
                }
                cx.notify();
            }
            CoreEvent::Warning { message } => {
                self.messages.push(MsgItem {
                    kind: MsgKind::System,
                    text: message,
                });
            }
            CoreEvent::AutomationPlanned { args } => {
                self.auto_parsing = false;
                match args {
                    Ok(value) => match zex_schedule::planner::parse_args(&value) {
                        Ok(plan) => self.apply_plan(plan, window, cx),
                        Err(e) => self.status = format!("解析结果不完整：{e}"),
                    },
                    Err(e) => self.status = format!("解析失败：{e}"),
                }
                cx.notify();
            }
            CoreEvent::SessionTitled { session, title } => {
                // 侧栏和当前标题一起更新：这个事件既可能来自自动起名，
                // 也可能来自用户手动重命名
                if let Some(item) = self.sessions.iter_mut().find(|s| s.id == session) {
                    item.title = title.clone();
                }
                self.status = "Ready".into();
            }
            CoreEvent::SessionSwitched {
                session,
                history,
                sessions,
            } => {
                // 走之前先把没发出去的内容扣下来，挂在**旧会话**名下；
                // 走之后把输入框换成目标会话自己的草稿。输入框是共用实例，
                // 不搬的话它会跟着切到新会话 —— 在 A 打了一半的话出现在
                // B 里，接着发出去就是串台。
                let typed = self.input.read(cx).value().to_string();
                let draft = carry_draft(&mut self.drafts, &self.active_session, &session, &typed);
                self.input
                    .update(cx, |st, cx| st.set_value(draft, window, cx));
                // 整体替换而不是追加：切换会话是"换一个世界"，
                // 旧消息一条都不该留下。
                self.messages = history_to_items(&history);
                self.active_session = session.clone();
                self.sessions = summaries_to_items(&sessions);
                // 模型和模式是会话自己的属性：切过去就该是它原来的样子，
                // 而不是把上一个会话的选择带过来
                if let Some(item) = self.sessions.iter().find(|s| s.id == *session) {
                    self.selected_model = if item.model.is_empty() {
                        None
                    } else if item.model.contains('/') {
                        Some(item.model.clone())
                    } else {
                        // 老数据只存了裸模型名，用默认 provider 补全
                        Some(format!("{}/{}", self.active_provider, item.model))
                    };
                    self.run_mode = item.mode;
                }
                // 每个会话有自己的指令史，切过去要换一份
                self.input_history = load_input_history(&self.store, &session);
                self.history_cursor = None;
                self.history_draft.clear();
                // 这个会话之前在后台等过授权？现在摆出来。
                self.show_next_approval(cx);
                // 切了会话就是要聊，从工作台进对话
                self.mode = ViewMode::Chat;
                self.streaming = None;
                // 切到的是一个正在后台跑的会话？那就得让停止键出现 ——
                // 否则用户看着它在跑，却停不下来
                self.running = self.running_sessions.contains(&session);
                self.cancelling = false;
                self.running_tool = None;
                // 排队里的话是发给上一个会话的，不能带到这儿来发 ——
                // 但也不能装没发生过，说一声
                let dropped = self.queued.len();
                self.queued.clear();
                if dropped > 0 {
                    self.messages.push(MsgItem {
                        kind: MsgKind::System,
                        text: format!("上一个会话还有 {dropped} 条排队消息未发送"),
                    });
                }
                self.status = "Ready".into();
                self.sync_scroller(cx);
            }
            CoreEvent::Fatal { message } => {
                self.flush_streaming(cx);
                // 必须清掉流式标记：submit() 用它判断"是否正在跑"，
                // 不清就会永久锁死输入框，出错后一句话都发不出去
                self.streaming = None;
                self.running = false;
                self.cancelling = false;
                self.running_tool = None;
                // 出错之后自动发下一条只会再撞一次同样的墙
                self.queued.clear();
                self.status = "出错".into();
                self.messages.push(MsgItem {
                    kind: MsgKind::System,
                    text: format!("错误：{message}"),
                });
            }
            CoreEvent::Thinking { session, text, .. } => {
                if !self.is_active(&session) {
                    return;
                }
                // 同一次思考逐 token 追加到末尾那条上；
                // 中间隔着工具调用时另起一条，保留先后顺序
                match self.messages.last_mut() {
                    Some(m) if matches!(m.kind, MsgKind::Thinking) => m.text.push_str(&text),
                    _ => self.messages.push(MsgItem {
                        kind: MsgKind::Thinking,
                        text,
                    }),
                }
                self.status = "思考中…".into();
                self.sync_scroller(cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn flush_streaming(&mut self, cx: &mut Context<Self>) {
        if let Some(text) = self.streaming.take() {
            if !text.trim().is_empty() {
                self.messages.push(MsgItem {
                    kind: MsgKind::Assistant,
                    text,
                });
            }
        }
        self.sync_scroller(cx);
    }
}
