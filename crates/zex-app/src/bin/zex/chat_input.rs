//! 输入与提交。
//!
//! 输入框、斜杠命令菜单、附件、提交/插话/取消。
//!
//! 从 `main.rs` 拆出来的。

#![allow(clippy::too_many_arguments)]

use super::*;

impl ChatView {
    /// 十三个参数是"界面初始化要交进去的全部状态"。
    ///
    /// 抽 builder 得在 gpui 的 `Context` 生命周期里多绕一步（`new` 里立刻
    /// 就要 `cx.spawn`），而调用点只有一处 —— 收益只有这条 lint 本身。
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn new(
        cmd_tx: mpsc::Sender<UiCommand>,
        broker: Arc<ApprovalBroker>,
        sessions: Vec<SessionItem>,
        active_session: String,
        cwd: String,
        model: String,
        models_by_provider: std::collections::BTreeMap<String, Vec<String>>,
        active_provider: String,
        history: Vec<MsgItem>,
        tasks: Vec<zex_store::tasks::TaskRecord>,
        store: Arc<zex_store::Store>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let input = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder("请输入您的指令，或选择一个快捷操作…")
        });
        // 在 active_session 被移进结构体之前先把历史捞出来
        let restored_history = load_input_history(&store, &active_session);
        // provider 表单的几个框：常驻，打开表单时填值
        let pf_name =
            cx.new(|cx| InputState::new(window, cx).placeholder("provider 名，如 deepseek"));
        let pf_kind =
            cx.new(|cx| InputState::new(window, cx).placeholder("openai-compat 或 anthropic"));
        let pf_base_url =
            cx.new(|cx| InputState::new(window, cx).placeholder("https://api.example.com/v1"));
        let pf_key_env =
            cx.new(|cx| InputState::new(window, cx).placeholder("环境变量名，如 DEEPSEEK_API_KEY"));
        let pf_api_key = cx
            .new(|cx| InputState::new(window, cx).placeholder("粘贴 API Key（写入 ~/.zex/.env）"));
        let pf_key_visible = true;
        let pf_model = cx.new(|cx| InputState::new(window, cx).placeholder("模型名，如 gpt-4o"));
        // MCP 表单：常驻，打开时填值
        let mf_name = cx.new(|cx| InputState::new(window, cx).placeholder("服务名，如 filesystem"));
        let mf_command =
            cx.new(|cx| InputState::new(window, cx).placeholder("npx / uvx / 绝对路径"));
        let mf_args = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("空格分隔，如 -y @modelcontextprotocol/server-filesystem /tmp")
        });
        let mf_env =
            cx.new(|cx| InputState::new(window, cx).placeholder("可选，空格分隔的 KEY=VALUE"));
        let md_provider_q = cx
            .new(|cx| InputState::new(window, cx).placeholder("搜索 provider，如 deepseek / kimi"));
        let md_model_q =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索模型，如 flash / haiku"));
        let pf_temperature =
            cx.new(|cx| InputState::new(window, cx).placeholder("温度 0–2，留空用服务端默认"));
        let pf_max_tokens =
            cx.new(|cx| InputState::new(window, cx).placeholder("最大输出 token，留空用 8192"));
        let persona_name = cx
            .new(|cx| InputState::new(window, cx).placeholder("称呼，如「小助」。留空则不提名字"));
        let persona_instruction = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder("说话语气、习惯、口头禅。例如：温和耐心，先给结论再解释，偶尔用比喻。")
        });
        let user_profile_input = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder(
                "关于你：职业、常用技术栈、希望怎么称呼你、不喜欢的表达。\n                 例如：后端工程师，主要写 Rust 和 Go，叫我老王就行，别用「您」。",
            )
        });

        let session_brief_input = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder(
                "这个会话专门做什么、有哪些固定约束。\n                 例如：只做代码审查，逐条列出问题并标出文件行号；不要直接改文件。",
            )
        });
        let rename_input = cx.new(|cx| InputState::new(window, cx).placeholder("会话标题"));
        // IM 渠道的框：常驻，进设置页时用已存的值填一遍
        let im_app_id = cx.new(|cx| InputState::new(window, cx).placeholder("cli_ 开头的 App ID"));
        let im_app_secret =
            cx.new(|cx| InputState::new(window, cx).placeholder("App Secret（会明文存进配置）"));
        let im_allowed = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("ou_xxx, ou_yyy（逗号或换行分隔，留空=谁都不许）")
        });
        let im_bind_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("oc_…（群）或 ou_…（个人）"));
        let im_chat_filter =
            cx.new(|cx| InputState::new(window, cx).placeholder("搜索群名或 chat_id"));
        // 自动任务表单的框：常驻，打开表单时填值
        let auto_name = cx.new(|cx| InputState::new(window, cx).placeholder("给它起个名字"));
        let auto_prompt = cx.new(|cx| {
            InputState::new(window, cx).placeholder("要它做什么（这句话会原样发给模型）")
        });
        let auto_time = cx.new(|cx| InputState::new(window, cx).placeholder("09:00"));
        let auto_hours = cx.new(|cx| InputState::new(window, cx).placeholder("2"));
        let auto_scope_input =
            cx.new(|cx| InputState::new(window, cx).placeholder("~/Downloads/**  或  mv"));
        let auto_nl = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder("说一下你想让它什么时候做什么，比如：每天早上九点整理下载文件夹")
        });
        let model_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder("provider/model，例如 deepseek/deepseek-flash")
        });

        // Enter 发送，Shift+Enter 换行。输入框自己无法区分这两者的语义，
        // 由外层决定"按下回车意味着提交"。
        cx.subscribe_in(
            &input,
            window,
            |this, _input, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { shift, .. } = ev {
                    if !shift {
                        this.submit(window, cx);
                    }
                }
                // 焦点变化要重绘，否则高亮边框不跟手
                if matches!(ev, InputEvent::Focus | InputEvent::Blur) {
                    cx.notify();
                }
                // 以 / 开头就亮出命令菜单
                if let InputEvent::Change = ev {
                    let v = this.input.read(cx).value();
                    // 一次增加几百字基本只可能是粘贴 —— 提一句，
                    // 免得用户以为界面卡了
                    let len = v.chars().count();
                    if len > this.last_input_len + 500 {
                        this.status = format!("已插入 {} 字", len - this.last_input_len);
                    }
                    this.last_input_len = len;
                    let v = v.trim_start();
                    this.slash_open = Self::looks_like_command(v) && !v.contains(' ');
                    // 候选集变了，游标回到第一项
                    this.menu_cursor = 0;
                    // @ 提到最后一个 @ 之后的词
                    let at = v.rfind('@').map(|i| &v[i + 1..]);
                    this.at_open = at.map(|t| !t.contains(' ')).unwrap_or(false);
                    if this.at_open {
                        this.ensure_file_index();
                    }
                }
            },
        )
        .detach();

        // 模型输入框：回车确认，Esc 取消
        cx.subscribe_in(
            &model_input,
            window,
            |this, _input, ev: &InputEvent, window, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.commit_model_edit(window, cx);
                }
            },
        )
        .detach();

        // 目录搜索框：输入即重绘列表。
        // gpui 里 InputState 的变化不会自动让父视图重绘，
        // 不订阅的话筛选条件是变了、列表还是老的。
        for q in [&md_provider_q, &md_model_q] {
            cx.subscribe_in(q, window, |_this, _input, ev: &InputEvent, _window, cx| {
                if matches!(ev, InputEvent::Change) {
                    cx.notify();
                }
            })
            .detach();
        }

        // 重命名输入框里按回车等于点"确定"
        cx.subscribe_in(
            &rename_input,
            window,
            |this, _input, ev: &InputEvent, _window, cx| {
                if let InputEvent::PressEnter { .. } = ev {
                    this.commit_rename(cx);
                }
            },
        )
        .detach();

        // 调试用：启动后自动发一条，方便在没有人手的情况下验证流式、
        // 停止按钮、错误提示这些只在"跑起来"时才出现的界面。
        if let Ok(prompt) = std::env::var("ZEX_DEBUG_PROMPT") {
            if !prompt.trim().is_empty() {
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(1200))
                        .await;
                    this.update_in(cx, |this, window, cx| {
                        this.input
                            .update(cx, |st, cx| st.set_value(prompt, window, cx));
                        this.submit(window, cx);
                    })
                    .ok();
                })
                .detach();
            }
        }

        // 扩展热重载：每 1.2 秒看一次已打开扩展的脚本有没有变。
        // 工作台卡片走同一条心跳 —— 它们不在右侧标签里，`ext_mtimes`
        // 那张表管不到，单独比一遍 mtime 才知道该不该重挂。
        // 没有打开的扩展、布局里没有卡片时这个循环几乎不花时间。
        cx.spawn_in(window, async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1200))
                    .await;
                let alive = this
                    .update_in(cx, |this, window, cx| {
                        this.poll_extension_changes(window, cx);
                        this.poll_dashboard_cards(cx);
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();

        // 主题热加载：改了 ~/.zex/themes/ 里的文件，界面当场跟着变。
        //
        // 只比"指纹"（文件名 + mtime + 大小），不每次全量解析：用户存盘
        // 的那一刻指纹就变了，而空闲时这个循环只做几次 stat。
        cx.spawn_in(window, async move |this, cx| {
            let mut last = zex_app::theme::signature();
            loop {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1500))
                    .await;
                let now = zex_app::theme::signature();
                if now == last {
                    continue;
                }
                last = now;
                let problems = zex_app::theme::reload();
                let alive = this
                    .update_in(cx, |this, window, cx| {
                        apply_appearance(window.appearance(), cx);
                        // 解析出的问题摆到状态栏：用户改坏了自己的主题，
                        // 只写进日志等于没告诉他
                        if !problems.is_empty() {
                            this.status = problems.join("；");
                        }
                        cx.notify();
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();

        // 测试钩子：ZEX_AUTO_EXTENSION=<id> 启动后直接把那个扩展挂进右侧面板。
        //
        // 扩展开、关、加载失败这几条路都得有人跑一遍。靠截图点鼠标验证
        // 在无头环境里会卡在"点不到"上，所以给它一个确定性的入口。
        if let Ok(id) = std::env::var("ZEX_AUTO_EXTENSION") {
            if !id.trim().is_empty() {
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(800))
                        .await;
                    this.update_in(cx, |this, window, cx| {
                        this.settings = None;
                        this.open_extension(&id, window, cx);
                    })
                    .ok();
                })
                .detach();
            }
        }

        // 测试钩子：ZEX_AUTO_GRANT=<id> 启动后替用户点一下「允许」。
        //
        // 这个环境里 XTest 被挡着，合成鼠标点击拉不动指针 —— 但"点允许
        // 之后应用能不能立刻联网"是这次改动的核心，必须有人跑过。所以走
        // 和按钮**同一个函数**，验证的仍是配置写入 + 网关刷新 + 原地重挂。
        if let Ok(id) = std::env::var("ZEX_AUTO_GRANT") {
            if !id.trim().is_empty() {
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(1600))
                        .await;
                    this.update_in(cx, |this, window, cx| {
                        this.grant_network(&id, true, window, cx);
                    })
                    .ok();
                })
                .detach();
            }
        }

        // 测试钩子：ZEX_AUTO_GRANT_CLIP=<id> 启动后替用户点一下「允许剪贴板」。
        //
        // 和网络那个钩子同一个理由：合成点击在这个环境里拉不动指针，
        // 而"点了允许之后脚本立刻能读"正是这条能力的关键路径。
        // 走的是按钮调用的同一个函数，所以验证的仍是配置写入 + 授权表刷新 + 重挂。
        if let Ok(id) = std::env::var("ZEX_AUTO_GRANT_CLIP") {
            if !id.trim().is_empty() {
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(1600))
                        .await;
                    this.update_in(cx, |this, window, cx| {
                        this.grant_clipboard(&id, true, window, cx);
                    })
                    .ok();
                })
                .detach();
            }
        }

        // 测试钩子：ZEX_AUTO_CHECK=<id> 启动后静默跑一次扩展校验，
        // 把结论打到 stderr。
        //
        // 用途是验证「校验不弹窗」这条：`WindowOptions.show` 在 Linux 后端
        // 没有实现，"我自己没看见窗口"不能算证据，得有确定的入口 + 数窗口数。
        if let Ok(spec) = std::env::var("ZEX_AUTO_CHECK") {
            let app_id = spec.trim().to_string();
            if !app_id.is_empty() {
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(900))
                        .await;
                    this.update_in(cx, move |this, _window, cx| {
                        let (id, _) = zex_extension::check::request(&app_id);
                        let mut rx = zex_extension::check::register(&id);
                        this.run_extension_check(&id, &app_id, cx);
                        match rx.try_recv() {
                            Ok(r) => eprintln!(
                                "ZEX_AUTO_CHECK 结果：ok={} error={:?} note={:?} tree={:?}",
                                r.is_ok(),
                                r.error,
                                r.note,
                                r.tree.map(|t| t.chars().take(200).collect::<String>())
                            ),
                            Err(e) => eprintln!("ZEX_AUTO_CHECK 没有回音：{e}"),
                        }
                    })
                    .ok();
                })
                .detach();
            }
        }

        let scroller = cx.new(|cx| MessageScrollerState::new(history.len(), cx));

        // 打开就先看工作台：用户想知道「我不在的时候发生了什么」
        let mode = ViewMode::Dashboard;

        // 跟着恢复的会话走：硬编码成 Confirm 的话，
        // 用户上次设在"完全访问"的会话一重启就显示成"变更前确认"
        let initial_mode = sessions
            .iter()
            .find(|s| s.id == active_session)
            .map(|s| s.mode)
            .unwrap_or_default();

        let mut view = ChatView {
            input,
            tasks,
            mode,
            messages: history,
            streaming: None,
            running: false,
            running_sessions: std::collections::HashSet::new(),
            toasts: Vec::new(),
            next_toast_id: 0,
            cancelling: false,
            queued: VecDeque::new(),
            scroller,
            image_cache: std::cell::RefCell::new(std::collections::VecDeque::new()),
            rename_input,
            im_app_id,
            im_app_secret,
            im_allowed,
            im_bind_input,
            im_bind_target: None,
            im_new_bind_open: false,
            im_new_bind_session: None,
            im_chat_filter,
            im_channels: Vec::new(),
            im_status: std::collections::BTreeMap::new(),
            im_sessions: std::collections::BTreeMap::new(),
            im_seen_chats: std::collections::BTreeMap::new(),
            renaming: None,
            running_tool: None,
            status: "Ready".into(),
            approval: None,
            cmd_tx,
            broker,
            sessions,
            active_session,
            confirm_close: false,
            team: Vec::new(),
            right_panel: None,
            attachments: Vec::new(),
            last_input_len: 0,
            recording: None,
            transcribing: false,
            slash_open: false,
            file_index: None,
            at_open: false,
            history_search_open: false,
            menu_cursor: 0,
            selected_model: None,
            models_by_provider,
            active_provider,
            _key_interceptor: None,
            settings: None,
            config: zex_app::read_file_config().unwrap_or_default(),
            skills: zex_app::load_skills(),
            mcp_status: Vec::new(),
            provider_form: None,
            provider_pending_delete: None,
            adding_model_for: None,
            md_catalog: None,
            md_loading: false,
            md_error: None,
            md_provider_q,
            md_model_q,
            md_picked: None,
            pf_name,
            pf_kind,
            pf_base_url,
            pf_key_env,
            pf_api_key,
            pf_key_visible,
            pf_model,
            mcp_form: None,
            mf_name,
            mf_command,
            mf_args,
            mf_env,
            editing_params_for: None,
            pf_temperature,
            pf_max_tokens,
            run_mode: initial_mode,
            thinking: zex_llm::ThinkingEffort::Off,
            editing_model: false,
            model_input,
            input_history: restored_history,
            history_cursor: None,
            history_draft: String::new(),
            drafts: std::collections::HashMap::new(),
            expanded_tools: std::collections::HashSet::new(),
            collapsed_tools: std::collections::HashSet::new(),
            hovered_mark: None,
            rail_manual_start: std::cell::Cell::new(None),
            rail_last_vis: std::cell::Cell::new(None),
            rail_current_start: std::cell::Cell::new(0),
            automations: Vec::new(),
            automation_draft: None,
            automation_selected: None,
            automation_msgs: Vec::new(),
            shown_images: std::collections::HashMap::new(),
            persona_name,
            persona_instruction,
            user_profile_input,
            session_brief_input,
            image_viewer: None,
            image_scan_key: String::new(),
            auto_name,
            auto_prompt,
            auto_time,
            auto_hours,
            auto_kind: AutoKind::Daily,
            auto_nl,
            auto_parsing: false,
            auto_suggested: zex_core::scope::AutoScope::default(),
            auto_scope: zex_core::scope::AutoScope::default(),
            auto_scope_input,
            session_scroll: gpui::ScrollHandle::new(),
            models_expanded: std::collections::HashSet::new(),
            extensions: zex_extension::scan_default(),
            ext_mtimes: std::collections::HashMap::new(),
            ext_host: None,
            dashboard_card_views: std::collections::HashMap::new(),
            dashboard_card_errors: std::collections::HashMap::new(),
            dashboard_card_stamps: std::collections::HashMap::new(),
            subagent_panel_width: DEFAULT_PANEL_WIDTH,
            subagent_resizing: false,
            subagent_drag_origin: (0.0, 0.0),
            pending_approvals: Vec::new(),
            store,
            cwd,
            model,
            usage: Usage::default(),
            titlebar_click_at: None,
        };

        // 启动后连 MCP 服务：连接要 spawn 子进程并等握手，异步做，
        // 不阻塞窗口显示。连上后把状态填进设置页。
        {
            let cfg = view.config.clone();
            // 连接会 spawn 子进程并等握手，放到后台线程：
            // 服务端启动慢的话不该让窗口卡住
            let task = cx
                .background_executor()
                .spawn(async move { zex_app::connect_mcp_servers(&cfg) });
            cx.spawn(async move |this, cx| {
                let (_tools, status, _hub) = task.await;
                if status.is_empty() {
                    return;
                }
                let _ = this.update(cx, |this, cx| {
                    this.mcp_status = status;
                    cx.notify();
                });
            })
            .detach();
        }

        // 测试钩子：ZEX_AUTO_SETTINGS=model|skill|mcp|about 直接打开设置页
        if let Ok(tab) = std::env::var("ZEX_AUTO_SETTINGS") {
            view.settings = Some(match tab.as_str() {
                "skill" => SettingsTab::Skill,
                "mcp" => SettingsTab::Mcp,
                "extension" | "ext" => SettingsTab::Extension,
                "about" => SettingsTab::About,
                _ => SettingsTab::Model,
            });
            view.ensure_catalog(cx);
        }

        // 方向键：菜单导航与历史回溯
        //
        // 只能在 keystroke interceptor 里做。输入框把 up/down 绑成了
        // 「移动光标」，这一层跑在 keybinding 之前，能先一步把键吃掉；
        // 放在 capture_key_down 里收不到 —— 事件已被 keybinding
        // 标记消费，listener 阶段直接跳过了。
        let weak = cx.entity().downgrade();
        view._key_interceptor = Some(cx.intercept_keystrokes(move |event, window, cx| {
            let key = event.keystroke.key.as_str();

            // Enter：菜单开着时由这里确认选中项。
            // 输入框是多行 Textarea，它收到 Enter 会先往值里插一个换行，
            // 再发 PressEnter —— 等 submit 拿到时值已变成 "@/\n"，
            // 过滤条件带着换行符，候选直接变空。
            if key == "enter" {
                let mut picked = false;
                let _ = weak.update(cx, |this, cx| {
                    if this.menu_is_open() {
                        let cursor = this.menu_cursor;
                        this.menu_pick(cursor, &mut *window, cx);
                        picked = true;
                    }
                });
                if picked {
                    cx.stop_propagation();
                }
                return;
            }

            if key != "up" && key != "down" {
                return;
            }
            let is_up = key == "up";
            let handled = weak
                .update(cx, |this, cx| {
                    // 菜单优先：↑↓ 在候选里走，不动输入框光标
                    if this.menu_is_open() {
                        let n = this.menu_items(cx).len();
                        if is_up {
                            this.menu_cursor = this.menu_cursor.saturating_sub(1);
                        } else if this.menu_cursor + 1 < n {
                            this.menu_cursor += 1;
                        }
                        cx.notify();
                        return true;
                    }
                    // 空输入时回溯历史；有内容就把 ↑↓ 让给输入框
                    if is_up && this.input.read(cx).value().trim().is_empty() {
                        this.recall_history(true, &mut *window, cx);
                        return true;
                    }
                    false
                })
                .unwrap_or(false);
            if handled {
                cx.stop_propagation();
            }
        }));

        // 打开就能打字：否则用户要先点一下输入框，
        // 而这是整个应用唯一的入口
        window.focus(&view.input.focus_handle(cx), cx);
        view
    }

    /// 就地重命名：把输入框里的标题发给内核。
    pub(crate) fn commit_rename(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.renaming.take() else {
            return;
        };
        let title = self.rename_input.read(cx).value().trim().to_string();
        if !title.is_empty()
            && self
                .cmd_tx
                .try_send(UiCommand::RenameSession {
                    session: zex_core::SessionId::from(session),
                    title,
                })
                .is_ok()
        {
            // 发出去了，等 SessionTitled 事件回来更新侧栏
        }
        cx.notify();
    }

    /// 让虚拟列表的行数与当前实际内容对齐。
    ///
    /// 只在内容真的变化时动它，避免每帧 reset 把用户滚到一半的位置顶掉。
    pub(crate) fn sync_scroller(&mut self, cx: &mut Context<Self>) {
        let target = self.messages.len() + usize::from(self.streaming.is_some());
        let current = self.scroller.read(cx).item_count();
        if target == current {
            return;
        }
        if target > current {
            self.scroller.update(cx, |s, cx| {
                s.append(target - current, cx);
            });
        } else {
            self.scroller.update(cx, |s, cx| {
                s.reset(target, cx);
            });
        }
    }

    /// 弹出的菜单是否打开。
    pub(crate) fn menu_is_open(&self) -> bool {
        self.slash_open || self.at_open || self.history_search_open
    }

    /// 渲染弹出菜单。
    ///
    /// 键盘（↑↓ + Enter）和鼠标（点击）走同一份候选与同一个游标，
    /// 不会出现"看到 A、执行 B"。
    pub(crate) fn render_menu(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let items = self.menu_items(cx);
        if items.is_empty() {
            return None;
        }
        let hint = if self.slash_open {
            "命令"
        } else if self.at_open {
            "引用文件"
        } else {
            "历史指令"
        };

        let mut menu = div()
            .rounded(px(10.0))
            .border_1()
            .border_color(rgb(palette().border))
            .bg(rgb(palette().bg_main))
            .p_1()
            .flex()
            .flex_col()
            .child(
                div()
                    .px_2()
                    .py_1()
                    .text_xs()
                    .text_color(rgb(palette().text_dim))
                    .child(format!("{hint}  ↑↓ 选择 · Enter 确认 · Esc 取消")),
            );

        for (i, item) in items.iter().enumerate() {
            let picked = i == self.menu_cursor;
            let label = if self.slash_open {
                SLASH_COMMANDS
                    .iter()
                    .find(|(n, _)| n == item)
                    .map(|(n, d)| format!("{n}  —  {d}"))
                    .unwrap_or_else(|| item.clone())
            } else {
                item.clone()
            };
            let idx = i;
            let mut row = div()
                .flex()
                .items_center()
                .gap_2()
                .px_2()
                .py_1()
                .rounded(px(6.0));
            if picked {
                row = row.bg(rgb(palette().bg_hover));
            }
            menu = menu.child(
                row.child(div().text_xs().child(if self.slash_open {
                    "›"
                } else if self.at_open {
                    "📄"
                } else {
                    "↺"
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_xs()
                        .text_color(if picked {
                            rgb(palette().text)
                        } else {
                            rgb(palette().text_muted)
                        })
                        .overflow_hidden()
                        .child(label),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _, window, cx| {
                        this.menu_pick(idx, window, cx);
                    }),
                ),
            );
        }
        Some(menu.into_any_element())
    }

    /// 选中菜单里第 `i` 项。
    ///
    /// `/` 只做补全，不执行 —— 命令多带参数（`/model deepseek/…`），
    /// 选中就发出去的话用户没有补参数的余地。`@` 是插入引用，同样不改内容。
    pub(crate) fn menu_pick(&mut self, i: usize, window: &mut Window, cx: &mut Context<Self>) {
        let items = self.menu_items(cx);
        let Some(item) = items.get(i).cloned() else {
            return;
        };
        if self.slash_open {
            self.complete_slash(&item, window, cx);
        } else if self.at_open {
            self.insert_at_reference(&item, window, cx);
        } else if self.history_search_open {
            self.input
                .update(cx, |st, cx| st.set_value(item, window, cx));
            self.history_search_open = false;
            cx.notify();
        }
    }

    /// 把选中的命令补全进输入框，光标停在末尾，等用户自己回车执行。
    pub(crate) fn complete_slash(
        &mut self,
        cmd: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 带一个尾随空格：多数命令后面要跟参数，直接接着打字即可
        let text = format!("{cmd} ");
        let end = text.len();
        self.input.update(cx, |st, cx| {
            st.set_value(text, window, cx);
            // set_value 内部会 reset_selection（多行输入回到 0），
            // 不显式挪的话下一个字会插到命令前面
            st.set_selected_range(end..end, cx);
        });
        self.menu_cursor = 0;
        self.slash_open = false;
        cx.notify();
    }

    /// 当前菜单的候选。
    ///
    /// 渲染和键盘导航共用这一份：两边各算一次的话，筛选条件一改就会
    /// 出现「看到的是 A、回车执行的是 B」。
    pub(crate) fn menu_items(&self, cx: &Context<Self>) -> Vec<String> {
        if self.slash_open {
            let typed = self.input.read(cx).value().trim_start().to_string();
            SLASH_COMMANDS
                .iter()
                .filter(|(name, _)| name.starts_with(&typed))
                .map(|(name, _)| (*name).to_string())
                .collect()
        } else if self.at_open {
            let typed = self.input.read(cx).value().to_string();
            // trim：多行输入框可能在尾部留下换行
            let q = typed
                .rfind('@')
                .map(|i| typed[i + 1..].trim().to_lowercase())
                .unwrap_or_default();
            let mut hits: Vec<String> = self
                .file_index
                .as_ref()
                .map(|all| {
                    all.iter()
                        .filter(|f| f.to_lowercase().contains(&q))
                        .take(8)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            hits.sort_by_key(|f| f.len());
            hits
        } else if self.history_search_open {
            self.input_history.iter().rev().take(8).cloned().collect()
        } else {
            Vec::new()
        }
    }

    /// 扫一遍工作目录，给 `@` 引用用。
    ///
    /// 只在第一次用到时扫，跳过大目录 —— 用户等不了几百毫秒的索引。
    pub(crate) fn ensure_file_index(&mut self) {
        if self.file_index.is_some() {
            return;
        }
        const SKIP: &[&str] = &[
            ".git",
            "target",
            "node_modules",
            "dist",
            "build",
            ".venv",
            "__pycache__",
            ".next",
            ".cache",
            "vendor",
        ];
        const MAX: usize = 4000;
        let mut out = Vec::new();
        let root = std::path::PathBuf::from(&self.cwd);
        let mut stack = vec![(root.clone(), 0usize)];
        while let Some((dir, depth)) = stack.pop() {
            if depth > 4 || out.len() >= MAX {
                continue;
            }
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().to_string();
                if name.starts_with('.') || SKIP.contains(&name.as_str()) {
                    continue;
                }
                let path = entry.path();
                if let Ok(ft) = entry.file_type() {
                    if ft.is_dir() {
                        stack.push((path, depth + 1));
                    } else if let Ok(rel) = path.strip_prefix(&root) {
                        out.push(rel.display().to_string());
                    }
                }
            }
        }
        out.sort();
        self.file_index = Some(out);
    }

    /// 把 `@片段` 换成 `@完整路径`。
    pub(crate) fn insert_at_reference(
        &mut self,
        path: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let v = self.input.read(cx).value().trim_end().to_string();
        let new = match v.rfind('@') {
            Some(i) => format!("{}@{} ", &v[..i], path),
            None => format!("{v}@{path} "),
        };
        let end = new.len();
        self.input.update(cx, |st, cx| {
            st.set_value(new, window, cx);
            st.set_selected_range(end..end, cx);
        });
        self.at_open = false;
        cx.notify();
    }

    /// 执行一条斜杠命令。
    ///
    /// 返回 true 表示这次输入被当作命令消费掉了，不该发给模型。
    /// 这行输入是不是一条斜杠命令。
    ///
    /// 只看第一个词：命令名是 `/new`、`/model` 这种单词，而
    /// `/home/adam/Workspace/x` 是绝对路径。少了这条判断，任何以路径开头
    /// 描述任务的提示词都会被当成"未知命令"吞掉 —— 用户看到的就是
    /// "打了字、按了发送、什么都没发生"。
    pub(crate) fn looks_like_command(text: &str) -> bool {
        let text = text.trim_start();
        let Some(rest) = text.strip_prefix('/') else {
            return false;
        };
        let first = rest.split_whitespace().next().unwrap_or("");
        // 命令名里不该再有分隔符；有就是路径
        if first.contains('/') {
            return false;
        }
        // 单个词也可能是一条路径：`/tmp 下建个文件`、`/home 看一下`。
        // 拿常见系统目录的头一段兜一下 —— 这些不可能是命令名。
        !SYSTEM_ROOT_SEGMENTS
            .iter()
            .any(|seg| seg.eq_ignore_ascii_case(first))
    }

    pub(crate) fn run_slash(
        &mut self,
        cmd: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let cmd = cmd.trim();
        let (name, rest) = match cmd.split_once(' ') {
            Some((n, r)) => (n, r.trim()),
            None => (cmd, ""),
        };
        match name {
            "/new" => {
                let tx = self.cmd_tx.clone();
                cx.spawn(async move |_this, _cx| {
                    let _ = tx.send(UiCommand::NewSession).await;
                })
                .detach();
            }
            "/clear" => {
                let tx = self.cmd_tx.clone();
                let session = self.active_session.clone();
                cx.spawn(async move |_this, _cx| {
                    let _ = tx
                        .send(UiCommand::ClearSession {
                            session: zex_core::SessionId::from(session),
                        })
                        .await;
                })
                .detach();
                self.messages.clear();
            }
            "/model" => {
                if rest.is_empty() {
                    self.begin_model_edit(window, cx);
                } else {
                    self.model_input
                        .update(cx, |st, cx| st.set_value(rest, window, cx));
                    self.commit_model_edit(window, cx);
                }
            }
            "/help" | "/?" => {
                self.messages.push(MsgItem {
                    kind: MsgKind::System,
                    text: "/new 新会话　/clear 清空当前会话　/model [名称] 切换模型　\
                           /task <内容> 排队到当前任务之后　/help 帮助"
                        .into(),
                });
            }
            _ => {
                self.messages.push(MsgItem {
                    kind: MsgKind::System,
                    text: format!("没有 `{name}` 这个命令。试试 /help"),
                });
            }
        }
        self.input.update(cx, |st, cx| st.set_value("", window, cx));
        self.slash_open = false;
        cx.notify();
        true
    }

    /// 点麦克风：开始录音，再点停止并转写。
    pub(crate) fn toggle_recording(&mut self, cx: &mut Context<Self>) {
        if self.transcribing {
            return;
        }
        if self.recording.is_some() {
            let Some(rec) = self.recording.take() else {
                return;
            };
            let secs = rec.elapsed().as_secs();
            if secs == 0 {
                self.messages.push(MsgItem {
                    kind: MsgKind::System,
                    text: "录得太短了，按住多说一会儿".into(),
                });
                cx.notify();
                return;
            }
            self.status = "识别中…".into();
            self.transcribing = true;
            let tx = self.cmd_tx.clone();
            // 停止录音要等后台线程收尾，别卡住界面
            cx.spawn(async move |this, cx| {
                let wav = rec.stop();
                let _ = this.update(cx, |this, cx| match wav {
                    Ok(bytes) => {
                        let _ = tx.try_send(UiCommand::Transcribe { audio: bytes });
                    }
                    Err(e) => {
                        this.transcribing = false;
                        this.status = "Ready".into();
                        this.messages.push(MsgItem {
                            kind: MsgKind::System,
                            text: format!("录音失败：{e}"),
                        });
                        cx.notify();
                    }
                });
            })
            .detach();
            cx.notify();
            return;
        }

        match zex_voice::Recording::start() {
            Ok(rec) => {
                self.recording = Some(rec);
                self.status = "录音中…（再点一次结束）".into();
                // 每秒刷新时长；超过 110 秒自动停 —— ASR 上限 120 秒，
                // 撞上限会直接 400，不如提前收尾
                cx.spawn(async move |this, cx| {
                    loop {
                        cx.background_executor()
                            .timer(std::time::Duration::from_secs(1))
                            .await;
                        let Some(secs) = this
                            .update(cx, |this, cx| {
                                let s = this.recording.as_ref().map(|r| r.elapsed().as_secs());
                                if let Some(s) = s {
                                    this.status = format!("录音中 {s}s（再点一次结束）");
                                    if s >= 110 {
                                        this.toggle_recording(cx);
                                    }
                                    cx.notify();
                                }
                                s
                            })
                            .ok()
                            .flatten()
                        else {
                            break;
                        };
                        if secs == 0 || secs >= 110 {
                            break;
                        }
                    }
                })
                .detach();
            }
            Err(e) => {
                self.messages.push(MsgItem {
                    kind: MsgKind::System,
                    text: format!("无法开始录音：{e}"),
                });
            }
        }
        cx.notify();
    }

    /// 把拖进来的文件收成附件。
    ///
    /// 图片读成 base64（模型能直接看），其它类型只记路径 ——
    /// 让模型按需用 fs_read 读，比一股脑塞进上下文省 token。
    pub(crate) fn add_attachments(&mut self, paths: &[std::path::PathBuf], cx: &mut Context<Self>) {
        for p in paths {
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| p.display().to_string());

            let ext = p
                .extension()
                .map(|e| e.to_string_lossy().to_lowercase())
                .unwrap_or_default();
            let media_type = match ext.as_str() {
                "png" => "image/png",
                "jpg" | "jpeg" => "image/jpeg",
                "gif" => "image/gif",
                "webp" => "image/webp",
                _ => "",
            };

            let image_b64 = if media_type.is_empty() {
                None
            } else {
                match std::fs::read(p) {
                    // 空文件编出来是空串，当成图片发出去 provider 会 400，
                    // 所以这里就退回"按文件处理"
                    Ok(bytes) if !bytes.is_empty() => Some(base64_encode(&bytes)),
                    Ok(_) => {
                        tracing::warn!(path = %p.display(), "图片是空文件，改按附件处理");
                        None
                    }
                    Err(e) => {
                        tracing::warn!(path = %p.display(), error = %e, "读图片失败");
                        None
                    }
                }
            };

            // 同一个文件别重复加
            if self.attachments.iter().any(|a| a.path == *p) {
                continue;
            }
            self.attachments.push(Attachment {
                path: p.clone(),
                name,
                image_b64,
                media_type: media_type.to_string(),
            });
        }
        cx.notify();
    }

    /// 处理一份粘贴内容：图片/文件收成附件，纯文本交给输入框。
    ///
    /// 返回 true 表示已消费（不要再插文本）。
    ///
    /// 键盘 Ctrl+V 和右键菜单的 Paste 都汇集到这里 —— 组件库的
    /// `on_paste` 钩子对两条路径一致，分开处理只会漏掉其中一条。
    pub(crate) fn take_paste(
        &mut self,
        item: &gpui::ClipboardItem,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut took = false;
        let mut pasted_paths: Vec<std::path::PathBuf> = Vec::new();

        for entry in &item.entries {
            match entry {
                gpui::ClipboardEntry::Image(img) => {
                    if self.push_pasted_image(&img.bytes, img.format) {
                        took = true;
                    }
                }
                gpui::ClipboardEntry::ExternalPaths(paths) => {
                    // 文件管理器里复制文件 → 粘贴，直接当附件收下
                    pasted_paths.extend(paths.paths().iter().cloned());
                    took = true;
                }
                gpui::ClipboardEntry::String(_) => {
                    // 文本留给输入框，不在这里抢
                }
            }
        }

        if !pasted_paths.is_empty() {
            self.add_attachments(&pasted_paths, cx);
        }
        if took {
            cx.notify();
        }
        took
    }

    /// 把一段图片字节收成附件。返回 false 表示同内容的已经在了。
    pub(crate) fn push_pasted_image(&mut self, bytes: &[u8], format: gpui::ImageFormat) -> bool {
        let (ext, media) = match format {
            gpui::ImageFormat::Png => ("png", "image/png"),
            gpui::ImageFormat::Jpeg => ("jpg", "image/jpeg"),
            gpui::ImageFormat::Webp => ("webp", "image/webp"),
            gpui::ImageFormat::Gif => ("gif", "image/gif"),
            gpui::ImageFormat::Bmp => ("bmp", "image/bmp"),
            // SVG 走不了多模态通道（模型看的是位图），明确跳过而不是塞进去
            _ => return false,
        };

        // 剪贴板偶尔给空字节（图片读取失败但格式已识别）。
        // 收进来会变成一张"空图片"，发出去就是 400
        if bytes.is_empty() {
            tracing::warn!("粘贴的图片内容为空，已忽略");
            return false;
        }

        let b64 = base64_encode(bytes);
        // 同一张图连点两次粘贴很常见，按内容去重
        if self
            .attachments
            .iter()
            .any(|a| a.image_b64.as_deref() == Some(b64.as_str()))
        {
            return false;
        }

        // 序号取当前图片数，只是为了给个能看的名字
        let n = self
            .attachments
            .iter()
            .filter(|a| a.image_b64.is_some())
            .count()
            + 1;
        let name = format!("粘贴的图片 {n}.{ext}");
        self.attachments.push(Attachment {
            // 虚拟路径：仅用于去重，不会出现在 prompt 里
            path: std::path::PathBuf::from(format!("paste://{n}.{ext}")),
            name,
            image_b64: Some(b64),
            media_type: media.to_string(),
        });
        true
    }

    /// ↑↓ 在历史里走。
    ///
    /// 只在输入框为空时触发（见根元素的 `ZexEmpty` context），
    /// 所以不会抢掉多行编辑里的光标上下移动。
    pub(crate) fn recall_history(
        &mut self,
        prev: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.input_history.is_empty() {
            return;
        }

        if prev {
            let next = match self.history_cursor {
                None => {
                    // 第一次回溯：先记住正在打的内容，回来时还原
                    self.history_draft = self.input.read(cx).value().to_string();
                    self.input_history.len() - 1
                }
                Some(0) => 0, // 已经在最旧的一条
                Some(i) => i - 1,
            };
            self.history_cursor = Some(next);
            let text = self.input_history[next].clone();
            self.input
                .update(cx, |st, cx| st.set_value(text, window, cx));
        } else {
            match self.history_cursor {
                None => return,
                Some(i) if i + 1 < self.input_history.len() => {
                    self.history_cursor = Some(i + 1);
                    let text = self.input_history[i + 1].clone();
                    self.input
                        .update(cx, |st, cx| st.set_value(text, window, cx));
                }
                Some(_) => {
                    // 走到最新一条之后再按 ↓ 就回到草稿
                    self.history_cursor = None;
                    let draft = std::mem::take(&mut self.history_draft);
                    self.input
                        .update(cx, |st, cx| st.set_value(draft, window, cx));
                }
            }
        }
        cx.notify();
    }

    /// 输入框高度：跟着内容长，三行起步、六行封顶。
    ///
    /// 起步三行是刻意的：一句话的指令一行就够，但真正有价值的需求
    /// 往往要分点写，给足初始空间比让用户先看见一条缝强。
    pub(crate) fn composer_height(&self, cx: &Context<Self>) -> f32 {
        const LINE: f32 = 22.0;
        const MIN_LINES: usize = 3;
        const MAX_LINES: usize = 6;
        let text = self.input.read(cx).value();
        // 显式换行 + 视觉折行都算；按 60 字估一行，粗一点够用
        let explicit = text.split('\n').count();
        let wrapped = text.chars().count() / 60 + 1;
        let lines = explicit.max(wrapped).clamp(MIN_LINES, MAX_LINES);
        LINE * lines as f32 + 8.0
    }

    pub(crate) fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // 菜单开着的话，回车是"确认选中项"而不是发送
        if self.menu_is_open() {
            let cursor = self.menu_cursor;
            self.menu_pick(cursor, window, cx);
            return;
        }

        let mut text = self.input.read(cx).value().trim().to_string();
        // 只有"真的没内容"才拦。上一轮还在跑不是拒收的理由 —— 见 `queued`。
        if text.is_empty() && self.attachments.is_empty() {
            return;
        }

        // `/task` 是个修饰符而不是独立命令：它把后面的话标成"排队等这一轮
        // 结束"，而不是插话。所以要在命令分发之前摘掉前缀，剩下的当正文发。
        let mut queued_only = false;
        if let Some(rest) = text.strip_prefix("/task") {
            if rest.is_empty() || rest.starts_with(char::is_whitespace) {
                let rest = rest.trim().to_string();
                if rest.is_empty() {
                    self.messages.push(MsgItem {
                        kind: MsgKind::System,
                        text: "用法：/task <要做的事>　—— 任务执行中用它排队，等这一轮结束再开始"
                            .into(),
                    });
                    self.input.update(cx, |st, cx| st.set_value("", window, cx));
                    cx.notify();
                    return;
                }
                text = rest;
                queued_only = true;
            }
        }

        // 斜杠命令不发给模型。判据见 `looks_like_command`：
        // 以绝对路径开头的提示词（`/home/u/x 在这个目录下…`）是正文，不是命令。
        if !queued_only && Self::looks_like_command(&text) {
            self.run_slash(&text, window, cx);
            return;
        }

        // 图片走多模态通道，其它文件只在正文里留个路径让模型自己读
        let mut images = Vec::new();
        for a in &self.attachments {
            match &a.image_b64 {
                // 空 base64 不是能发的图片，静默跳过（历史数据里也可能有）
                Some(b64) if !b64.trim().is_empty() => {
                    // 落盘存成 `blob:<sha256>`，消息里只留这一行引用。
                    // 直接存 base64 的话，一张 14 MB 的截图会把数据库和
                    // 内存一起撑大（实测库被堆到 128 MB）。
                    // 落盘失败就退回内联：宁可库大一点，不能把用户的图弄丢。
                    let blob_id = match base64_decode(b64) {
                        Some(bytes) => match self.store.blobs().put(&bytes) {
                            Ok(id) => id,
                            Err(e) => {
                                tracing::warn!(error = %e, name = %a.name, "图片落盘失败，退回内联存储");
                                b64.clone()
                            }
                        },
                        None => {
                            tracing::warn!(name = %a.name, "图片 base64 解不开，按原样存");
                            b64.clone()
                        }
                    };
                    images.push(zex_core::message::ImageRef {
                        media_type: a.media_type.clone(),
                        blob_id,
                    });
                }
                Some(_) => {
                    tracing::warn!(name = %a.name, "图片附件内容为空，不发给模型");
                }
                None => {
                    text.push_str(&format!("\n\n[附带文件] {}", a.path.display()));
                }
            }
        }
        if text.trim().is_empty() {
            text = "请查看附件。".to_string();
        }

        // 记历史：重复的相邻指令不重复记
        if self.input_history.last() != Some(&text) {
            self.input_history.push(text.clone());
        }
        self.history_cursor = None;
        self.history_draft.clear();

        // 图片进信息流：用户要看到自己发了什么，
        // 而不是只剩一句"请查看附件"。必须在 clear 之前取。
        // 缩略图只记引用：字节等消息真正画出来时再取（见 `image_for`）。
        // 这里原本会把每张图都 base64 解码一遍再包成 `gpui::Image`，
        // 而它的 `bytes` 会跟着消息一路活在内存里。
        let shown_images: Vec<MsgImage> = images
            .iter()
            .map(|r| MsgImage {
                blob_id: r.blob_id.clone(),
                media_type: r.media_type.clone(),
            })
            .collect();
        self.attachments.clear();

        self.input
            .update(cx, |state, cx| state.set_value("", window, cx));
        // 发出去了就不再是草稿：留着的话切走再切回来会"复活"刚发的内容
        self.drafts.remove(&self.active_session);
        // 派了活就要看到它跑：从工作台自动进入对话视图
        self.mode = ViewMode::Chat;

        if self.running {
            if queued_only {
                // follow-up：等这一轮跑完再开始。不打断正在做的事。
                //
                // **不在这里 push 气泡**：那条回答还在流式输出、还没落到
                // messages 里，现在插进去就排在自己要回应的回答前面了。
                // 轮到它时再画。
                self.queued.push_back(QueuedPrompt {
                    text,
                    images,
                    shown: shown_images,
                    steered: false,
                });
                self.status = format!("排队中 · {} 条，本轮结束后发送", self.queued.len());
                cx.notify();
                return;
            }

            // steering：直接投给正在跑的那一轮，下一个 step 开头生效。
            //
            // 气泡**立即**画出来 —— 插话和排队不一样，它是"现在就说"，
            // 用户该马上看到自己说了什么。位置在信息流末尾（当前回答
            // 还在流式中），读下来正是"我说了一句，然后它继续"。
            self.messages.push(MsgItem {
                kind: MsgKind::User {
                    images: shown_images,
                },
                text: text.clone(),
            });
            // 同时也进队列：万一这一轮已经走到最后一步，插话等不到下一个
            // step 了，`TurnEnded` 会把它当 follow-up 补发。收到
            // `SteerApplied` 就从队列里划掉，两条路径不会同时生效。
            self.queued.push_back(QueuedPrompt {
                text: text.clone(),
                images: images.clone(),
                shown: Vec::new(),
                steered: true,
            });
            self.dispatch_steer(text, images, cx);
            self.sync_scroller(cx);
            cx.notify();
            return;
        }

        self.messages.push(MsgItem {
            kind: MsgKind::User {
                images: shown_images,
            },
            text: text.clone(),
        });
        self.streaming = Some(String::new());
        self.running = true;
        self.status = "思考中…".into();
        self.dispatch_prompt(text, images, cx);
        self.sync_scroller(cx);
        cx.notify();
    }

    /// 把一句话投给正在跑的那一轮（steering）。
    ///
    /// 走的是收件箱，不开新轮：agent 下一个 step 开头就会并进上下文。
    pub(crate) fn dispatch_steer(
        &mut self,
        text: String,
        images: Vec<zex_core::message::ImageRef>,
        cx: &mut Context<Self>,
    ) {
        let tx = self.cmd_tx.clone();
        let session = self.active_session.clone();
        cx.spawn(async move |_this, _cx| {
            let _ = tx
                .send(UiCommand::Steer {
                    session: zex_core::SessionId::from(session),
                    text,
                    attachments: images,
                })
                .await;
        })
        .detach();
    }

    /// 把一条输入交给内核。
    ///
    /// 只负责发送，不碰界面状态。`submit` 和「排队消息自动接着发」都走这里 ——
    /// 气泡由各自调用方画，因为排队的那些要等到轮到自己才出现在信息流里。
    pub(crate) fn dispatch_prompt(
        &mut self,
        text: String,
        images: Vec<zex_core::message::ImageRef>,
        cx: &mut Context<Self>,
    ) {
        // 先同步到绑定的群：手机上能看到电脑端在问什么
        self.echo_to_im(
            &zex_core::SessionId::from(self.active_session.as_str()),
            &text,
        );
        let tx = self.cmd_tx.clone();
        let session = self.active_session.clone();
        let selected_model = self.selected_model.clone();
        let run_mode = self.run_mode;
        let thinking = self.thinking;
        cx.spawn(async move |_this, _cx| {
            let _ = tx
                .send(UiCommand::UserPrompt {
                    session: zex_core::SessionId::from(session),
                    text,
                    attachments: images,
                    model: selected_model,
                    mode: Some(run_mode),
                    thinking: Some(thinking),
                    // 用户自己发的话没有预设权限范围：该问就问
                    scope: None,
                    automation: None,
                })
                .await;
        })
        .detach();
    }

    pub(crate) fn cancel(&mut self, cx: &mut Context<Self>) {
        if self.cancelling {
            // 已经点过了，后端正在收尾。再发一遍没有意义
            return;
        }
        self.cancelling = true;
        // 用户按停止就是"到此为止"。排队里的话不再替他发出去 ——
        // 按了停止之后程序又自己跑起来，比不让发更让人意外
        let dropped = self.queued.len();
        self.queued.clear();
        if dropped > 0 {
            // 说在信息流里而不是 `status`：后者目前没有任何地方渲染
            self.messages.push(MsgItem {
                kind: MsgKind::System,
                text: format!("已停止；{dropped} 条排队消息未发送"),
            });
        }
        let tx = self.cmd_tx.clone();
        let session = self.active_session.clone();
        self.status = "正在停止…".into();
        cx.spawn(async move |_this, _cx| {
            let _ = tx
                .send(UiCommand::Cancel {
                    session: zex_core::SessionId::from(session),
                })
                .await;
        })
        .detach();
        cx.notify();
    }
}
