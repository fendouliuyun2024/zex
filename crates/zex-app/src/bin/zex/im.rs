//! 外部消息渠道（飞书）。
//!
//! 连接、绑定会话、收发消息、审批通知。
//!
//! 从 `zex.rs` 拆出来的（原来 1.7 万行全在一个文件里）。

#![allow(clippy::too_many_arguments)]

use super::*;

impl ChatView {
    /// 技能页：列出已加载的技能，说明怎么新增。
    /// 扩展页：列出已安装的扩展，点开就挂到右侧面板。
    /// 保存飞书配置并（重新）建立连接。
    ///
    /// 保存和连接是一件事而不是两个按钮：用户填完凭证想的就是
    /// "让它能用"，中间多一步"还要再点一下连接"只会让人以为没生效。
    pub(crate) fn connect_im(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let app_id = self.im_app_id.read(cx).value().trim().to_string();
        let app_secret = self.im_app_secret.read(cx).value().trim().to_string();
        // 逗号可能是中文的：用户复制粘贴时很常见，认它一下
        let allowed: Vec<String> = self
            .im_allowed
            .read(cx)
            .value()
            .split([',', '，', '\n', ' '])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();

        if app_id.is_empty() || app_secret.is_empty() {
            self.status = "App ID 和 App Secret 都要填".into();
            cx.notify();
            return;
        }

        let mut cfg = zex_im::feishu::FeishuConfig {
            app_id: app_id.clone(),
            app_secret,
            allowed_users: allowed,
            ..Default::default()
        };
        // 表单里没有绑定这一项，重新保存凭证时别把已有的绑定抹掉
        if let Some(zex_im::ChannelConfig::Feishu(old)) =
            zex_app::config::read_file_config().and_then(|f| f.im_channels.get("feishu").cloned())
        {
            cfg.bindings = old.bindings;
        }

        // 读-改-写：只动这一项，别把用户配的模型、主题一起抹了
        let mut file = zex_app::config::read_file_config().unwrap_or_default();
        file.im_channels
            .insert("feishu".to_string(), zex_im::ChannelConfig::Feishu(cfg));
        if let Err(e) = zex_app::config::save_file_config(&file) {
            self.status = format!("配置保存失败：{e}");
            cx.notify();
            return;
        }

        let cfg = match file.im_channels.get("feishu") {
            Some(zex_im::ChannelConfig::Feishu(c)) => c.clone(),
            _ => {
                self.status = "配置没写进去，请重试".into();
                cx.notify();
                return;
            }
        };
        self.status = format!("飞书连接中（{app_id}）");
        self.start_im(cfg, cx);
    }

    /// 渠道抛上来的事件。
    pub(crate) fn on_im_event(
        &mut self,
        ev: zex_im::ImEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match ev {
            zex_im::ImEvent::Status(st) => {
                self.im_status.insert(st.channel.clone(), st);
            }
            zex_im::ImEvent::Message(msg) => {
                self.dispatch_im_message(*msg, window, cx);
            }
        }
        cx.notify();
    }

    /// 建连并订阅事件。
    ///
    /// 和"保存配置"分开：启动时也要走这条路（那时没人点按钮）。
    pub(crate) fn start_im(&mut self, cfg: zex_im::feishu::FeishuConfig, cx: &mut Context<Self>) {
        let channel = match zex_im::build(&zex_im::ChannelConfig::Feishu(cfg)) {
            Ok(c) => c,
            Err(e) => {
                self.status = format!("无法启动连接：{e}");
                cx.notify();
                return;
            }
        };

        let (tx, mut rx) = mpsc::channel(64);
        // 同步启动：渠道自己管 tokio 运行时。这里绝不能套 cx.spawn ——
        // gpui 的 executor 里没有 tokio reactor，建网络客户端会直接 panic
        channel.clone().start(tx);

        self.im_channels = vec![channel];
        self.im_status.clear();

        // 渠道事件（连接状态、收到的消息）回主线程
        let weak = cx.entity().downgrade();
        cx.spawn(async move |_this, cx| {
            while let Some(ev) = rx.recv().await {
                let alive = weak
                    .update_in(cx, |this, window, cx| this.on_im_event(ev, window, cx))
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
        .detach();

        cx.notify();
    }

    /// 启动时接上已配置的渠道。
    ///
    /// 用户配好了就希望它一直在，不该每次开程序都跑去设置页点一下。
    pub(crate) fn boot_im(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(file) = zex_app::config::read_file_config() else {
            return;
        };
        let Some(zex_im::ChannelConfig::Feishu(cfg)) = file.im_channels.get("feishu") else {
            return;
        };
        if cfg.app_id.trim().is_empty() || cfg.app_secret.trim().is_empty() {
            return;
        }

        // 表单里也填上：用户进设置页看到的是现在的配置，
        // 而不是两个空框让他重输一遍（还会以为没保存）
        tracing::info!(
            app_id = %cfg.app_id,
            allowed = cfg.allowed_users.len(),
            "启动时接上已配置的 IM 渠道"
        );
        // 绑定关系载入内存：双向同步全靠它。改配置后要重启或点
        // 「重新连接」才会重读 —— 和凭证同一个生命周期。
        //
        // 手改配置可能写出"一个会话连两个群"，那种情况下两个群的消息
        // 会灌进同一段对话，看起来像有人在自言自语。这里收敛成一条
        let (bindings, dropped) = dedupe_bindings(&cfg.bindings);
        if !dropped.is_empty() {
            tracing::warn!(
                dropped = ?dropped,
                "配置里一个会话连了多个群，多余的关联已忽略"
            );
        }
        self.im_sessions = bindings;

        self.im_app_id
            .update(cx, |st, cx| st.set_value(cfg.app_id.clone(), window, cx));
        self.im_app_secret.update(cx, |st, cx| {
            st.set_value(cfg.app_secret.clone(), window, cx)
        });
        self.im_allowed.update(cx, |st, cx| {
            st.set_value(cfg.allowed_users.join(", "), window, cx)
        });

        self.start_im(cfg.clone(), cx);
    }

    /// 这个会话对应哪个聊天窗口（逻辑在 [`chat_for_session`]）。
    pub(crate) fn chat_for_session(&self, session: &zex_core::SessionId) -> Option<String> {
        chat_for_session(&self.im_sessions, session.as_str())
    }

    /// IM 会话用哪个模型。
    ///
    /// 跟界面上的选择走：用户在设置里挑的默认模型就是他希望干活的那个。
    /// 取不到就留空，内核会用配置默认值。
    pub(crate) fn im_model(&self) -> String {
        self.selected_model.clone().unwrap_or_default()
    }

    /// 把一条 IM 消息变成一次对内核算的提问。
    pub(crate) fn dispatch_im_message(
        &mut self,
        msg: zex_im::InboundMessage,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // 先记下来：设置页要知道"这个地址存在，但还没关联"。
        //
        // 群聊记 chat_id（能让整个群进一个会话）；私聊记 open_id ——
        // 单聊的 chat_id 用户根本看不到，他手上只有自己的 open_id。
        let addr = if msg.is_group {
            msg.chat_id.clone()
        } else {
            msg.user_id.clone()
        };
        let label = if msg.is_group {
            msg.chat_name.clone().unwrap_or_else(|| "群聊".into())
        } else {
            format!(
                "私聊 · {}",
                msg.user_id.chars().take(12).collect::<String>()
            )
        };
        self.im_seen_chats.insert(addr, label);

        // 没有绑定就**不执行**。
        //
        // 以前这里会自动派生一个 `im-<chat_id>` 会话，结果是每来一个
        // 新群，侧栏就多一条 —— 用户明说过不要这种隐式创建：
        // 群和会话是"手工配对"的关系，配了才通，没配就提示去配。
        let Some(session_id) = self.resolve_im_session(&msg) else {
            self.hint_unbound_chat(&msg);
            cx.notify();
            return;
        };

        // 必须先落库：`tasks` 表对 `sessions` 有外键，没有这一行的话
        // 任务建不出来，而且失败是**静默的** —— 用户只会看到界面
        // 一直"执行中"，工作台里什么都没有
        // 标题优先用群名：`飞书 · Manjaro管家` 比 `飞书 · 8e8fe2` 好认，
        // 用户一看就知道是哪个聊天。查不到才退回 chat_id 尾号 ——
        // 尾号只求列表里能区分，完整 id 在设置页能看到
        let label = match msg.chat_name.clone() {
            Some(name) => name,
            None => {
                let tail = msg.chat_id.rsplit('_').next().unwrap_or(&msg.chat_id);
                if tail.len() > 6 {
                    tail[tail.len() - 6..].to_string()
                } else {
                    tail.to_string()
                }
            }
        };
        let sid = zex_core::SessionId::from(session_id.as_str());

        // 用户正看着这个会话时，气泡要立刻出现。
        //
        // 不加的话现象很怪：手机上说了句话，PC 上什么都没有，
        // 几秒后模型回答突然冒出来 —— 像是"凭空在回答问题"。
        // 不在看的时候不加：那条消息在库里，切过去自然能看到，
        // 没必要打断用户正在读的东西。
        if self.is_active(&sid) {
            self.messages.push(MsgItem {
                kind: MsgKind::User { images: Vec::new() },
                text: msg.text.clone(),
            });
            self.streaming = Some(String::new());
            self.status = format!("{} 发来一句话", msg.kind.label());
            self.sync_scroller(cx);
        }

        // 只有**自动派生**的会话才按群名改标题。
        //
        // 绑定的会话是用户自己的（可能叫"电信工会"，几百条消息），
        // 把它改名成「飞书 · 某某群」是越权 —— 用户会发现自己起的名字
        // 没了，侧栏还会出现两条同名项。
        if session_id == format!("im-{}", msg.chat_id) {
            let title = format!("{} · {}", msg.kind.label(), label);
            let _ = self
                .store
                .ensure_session(&sid, &title, &self.im_model(), &self.cwd);
            // `ensure_session` 是 INSERT OR IGNORE，已存在的行标题不会变。
            // 第一次可能没查到群名（权限没开），后来查到了得补上
            if let Ok(Some(cur)) = self.store.get_session(&sid) {
                if cur.title != title {
                    let _ = self.store.rename_session(&sid, &title);
                }
            }
        } else {
            // 绑定的会话：只保证 `tasks` 外键那行在，标题一个字都不碰
            let _ = self
                .store
                .ensure_session(&sid, "", &self.im_model(), &self.cwd);
        }
        // 侧栏列表是缓存的：不重读的话，新出现的聊天窗口
        // 要等下一次切会话才能看见
        self.reload_session_list();

        self.dispatch_prompt_to(
            session_id,
            msg.text,
            msg.channel.clone(),
            msg.chat_id.clone(),
            cx,
        );
    }

    /// 往指定会话发一句提问（IM 用）。
    ///
    /// 和 [`Self::dispatch_prompt`] 的区别：那个发的是"当前会话"，
    /// 这个由调用方指定 —— IM 的会话不一定在界面上被选中。
    pub(crate) fn dispatch_prompt_to(
        &mut self,
        session: String,
        text: String,
        _channel: String,
        _chat_id: String,
        cx: &mut Context<Self>,
    ) {
        let tx = self.cmd_tx.clone();
        let model = self.selected_model.clone();
        let mode = self.run_mode;
        let thinking = self.thinking;
        // 这一轮跑在后台：界面上不切过去，否则用户正在看的对话
        // 会被一条手机发来的消息顶掉
        self.running_sessions.insert(session.clone());
        self.tasks = load_tasks(&self.store);
        cx.spawn(async move |_this, _cx| {
            let _ = tx
                .send(UiCommand::UserPrompt {
                    session: zex_core::SessionId::from(session),
                    text,
                    attachments: Vec::new(),
                    model,
                    mode: Some(mode),
                    thinking: Some(thinking),
                    // IM 来的指令没有预设范围：该问还是问，
                    // 只是那会儿没人在电脑前（见 reply_to_im 的说明）
                    scope: None,
                    automation: None,
                })
                .await;
        })
        .detach();
    }

    /// 把这一轮的结果发回 IM 渠道。
    ///
    /// 只在 IM 发起的那一轮结束时调用。界面上选中的会话和它没关系 ——
    /// 手机发来的任务在后台跑，用户可能正在看别的对话。
    pub(crate) fn reply_to_im(&mut self, session: &zex_core::SessionId) {
        // 这个会话绑了群、或者是 im- 派生的，都算"要同步到手机"
        let Some(chat_id) = self.chat_for_session(session) else {
            return;
        };
        let Some(channel) = self.im_channels.first().cloned() else {
            return;
        };

        // 从库里读：IM 会话不一定是界面上选中的那个，
        // `self.messages` 里可能压根没有它
        let Ok(rows) = self.store.load_messages(session) else {
            return;
        };
        let Some(text) = last_assistant_text(&rows) else {
            return;
        };

        // 同样不放进 gpui executor：内部会 spawn 到渠道自己的运行时，
        // 失败通过 ImEvent::Status 报回界面
        channel.send_text(chat_id, text);
    }

    /// 从库里重读侧栏会话列表。
    ///
    /// 平时靠内核的 `SessionSwitched` 刷新，但 IM 消息不切会话 ——
    /// 它只是往某个会话里塞了一条。不主动刷一下，侧栏就一直看不见
    /// 那个新出现的聊天。
    pub(crate) fn reload_session_list(&mut self) {
        let Ok(list) = self.store.list_visible_sessions(200) else {
            return;
        };
        self.sessions = list
            .into_iter()
            .map(|s| {
                let raw = s.id.as_str();
                let title = if s.title.trim().is_empty() {
                    let tail = if raw.len() > 6 {
                        &raw[raw.len() - 6..]
                    } else {
                        raw
                    };
                    format!("会话 {tail}")
                } else {
                    s.title
                };
                SessionItem {
                    id: raw.to_string(),
                    title,
                    model: s.model,
                    mode: s.mode,
                }
            })
            .collect();
    }

    /// 列出所有跟你打过交道的聊天窗口。
    ///
    /// 两个来源合并：配置里绑定过的（`im_sessions`），和自动派生出来的
    /// （数据库里 `im-%` 那些）。绑过的会话 id 不带前缀，所以不能只靠
    /// 查库。
    pub(crate) fn im_chats(&self) -> Vec<(String, String, Option<String>)> {
        let mut out: Vec<(String, String, Option<String>)> = Vec::new();

        for (chat, sid) in &self.im_sessions {
            let title = self
                .store
                .get_session(&zex_core::SessionId::from(sid.as_str()))
                .ok()
                .flatten()
                .map(|s| s.title)
                .unwrap_or_else(|| sid.clone());
            out.push((chat.clone(), title, Some(sid.clone())));
        }

        // 发过消息但还没绑定的地址：没有它，用户在设置页根本看不到
        // 该配哪个 —— 机器人不吭声，而列表里空空如也
        for (addr, label) in &self.im_seen_chats {
            if out.iter().any(|(c, _, _)| c == addr) {
                continue;
            }
            out.push((addr.clone(), format!("{label}（还没关联会话）"), None));
        }
        out
    }

    /// 把某个聊天窗口绑到当前选中的会话（或解绑）。
    ///
    /// 绑了之后两边就是同一段对话：飞书里说的话进这个会话，
    /// 这个会话在 PC 上说的话也发到那个群。
    pub(crate) fn toggle_chat_binding(&mut self, chat_id: &str, cx: &mut Context<Self>) {
        let sid = self.im_bind_session();
        self.bind_session_to_chat(chat_id, &sid, cx);
    }

    /// 这次操作要绑到哪条会话。
    ///
    /// 从会话菜单进来的话是"那一行"，否则是侧栏当前选中的那个 ——
    /// 用同一个函数取，避免两条路径各认一个会话。
    pub(crate) fn im_bind_session(&self) -> String {
        self.im_bind_target
            .clone()
            .unwrap_or_else(|| self.active_session.clone())
    }

    /// 会话 id → 标题（给界面显示用）。
    pub(crate) fn session_title(&self, id: &str) -> String {
        self.sessions
            .iter()
            .find(|s| s.id == id)
            .map(|s| s.title.clone())
            .unwrap_or_else(|| id.to_string())
    }

    /// 把某条会话绑到某个聊天窗口；已经绑在它上面就解开。
    ///
    /// 两个入口都走这里：设置页那个按钮（用当前会话）和会话右键菜单
    /// （用那一行的会话）。分成两份实现的话，两边的合并/解绑逻辑
    /// 迟早会漂移。
    pub(crate) fn bind_session_to_chat(
        &mut self,
        chat_id: &str,
        session_id: &str,
        cx: &mut Context<Self>,
    ) {
        let mut file = zex_app::config::read_file_config().unwrap_or_default();
        let Some(zex_im::ChannelConfig::Feishu(cfg)) = file.im_channels.get_mut("feishu") else {
            self.status = "先填凭证并连接，再关联聊天群".into();
            cx.notify();
            return;
        };

        // 点自己 = 解绑；点别的群 = 改绑（一个群只连一个会话）
        let already_here = cfg
            .bindings
            .get(chat_id)
            .is_some_and(|bound| bound == session_id);

        if already_here {
            cfg.bindings.remove(chat_id);
            self.im_sessions.remove(chat_id);
            self.status = format!("已解除关联（{chat_id}）");
        } else {
            cfg.bindings
                .insert(chat_id.to_string(), session_id.to_string());
            self.im_sessions
                .insert(chat_id.to_string(), session_id.to_string());

            // 这条会话绑了别的群时，先把旧的解开：一个会话也只连一个群。
            // 不清理的话，两个群的消息会同时灌进同一个会话
            let stale: Vec<String> = cfg
                .bindings
                .iter()
                .filter(|(c, sid)| *c != chat_id && sid.as_str() == session_id)
                .map(|(c, _)| c.clone())
                .collect();
            for old in stale {
                cfg.bindings.remove(&old);
                self.im_sessions.remove(&old);
            }

            // 绑定前飞书的消息落在 `im-<chat_id>` 里，那些历史不该
            // 留在侧栏上冒充另一个群 —— 并进来，然后把空壳删掉
            let mut msg = format!("已关联到会话「{session_id}」");
            let derived = format!("im-{chat_id}");
            if derived != session_id {
                let from = zex_core::SessionId::from(derived.as_str());
                if self.store.get_session(&from).ok().flatten().is_some() {
                    let to = zex_core::SessionId::from(session_id);
                    match self.store.merge_session(&from, &to) {
                        Ok(n) => msg = format!("已关联到会话「{session_id}」，并入 {n} 条历史消息"),
                        Err(e) => msg = format!("关联成功，但历史合并失败：{e}"),
                    }
                    self.reload_session_list();
                }
            }
            self.status = msg;
        }

        if let Err(e) = zex_app::config::save_file_config(&file) {
            self.status = format!("关联保存失败：{e}");
        }
        cx.notify();
    }

    /// 审批请求来了，往绑定的聊天窗口报一声。
    ///
    /// **只通知，不给按钮。** 手机可能丢、可能被旁人看见、锁屏通知还会
    /// 把命令内容显示在屏幕上 —— 审批的信任模型是"坐在电脑前的这个人"，
    /// 手机上点一下不等价。这条在 ADR-011 里定死了。
    ///
    /// 不加这条通知的话，现象是：手机上发了指令，然后什么也不回。
    /// 300 秒后收到一句"被拒绝" —— 而用户从头到尾不知道它在等什么。
    pub(crate) fn notify_im_approval(&self, session: &zex_core::SessionId, req: &ApprovalRequest) {
        let Some(chat_id) = self.chat_for_session(session) else {
            return;
        };
        let Some(channel) = self.im_channels.first().cloned() else {
            return;
        };
        channel.send_text(chat_id, approval_notice(req));
    }

    /// 审批有结果了，也报一声。否则群里只看到"需要确认"，
    /// 永远不知道后来怎么样了。
    pub(crate) fn notify_im_approval_result(&self, tool: &str, approved: bool, session: &str) {
        let Some(chat_id) = self.chat_for_session(&zex_core::SessionId::from(session)) else {
            return;
        };
        let Some(channel) = self.im_channels.first().cloned() else {
            return;
        };
        let text = if approved {
            format!("✅ 已在电脑上批准：{tool}")
        } else {
            format!("❌ 已在电脑上拒绝：{tool}")
        };
        channel.send_text(chat_id, text);
    }

    /// 「新建关联」表单：填 chat_id + 从会话列表里挑一个 + 确定。
    ///
    /// 为什么要有这个表单：绑定是"群 → 会话"的配对，两边都得选。
    /// 只给一个按钮（绑到当前选中）的话，用户要来回切侧栏，
    /// 而 100 个群配起来就是 100 次切换。
    pub(crate) fn render_new_bind_form(&self, cx: &mut Context<Self>) -> AnyElement {
        // 已经关联出去的会话不再列：一个会话只连一个聊天地址
        let taken: Vec<&str> = self.im_sessions.values().map(String::as_str).collect();
        let free: Vec<&SessionItem> = self
            .sessions
            .iter()
            .filter(|s| !taken.contains(&s.id.as_str()))
            .collect();

        let mut form = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_3()
            .rounded(px(8.0))
            .border_1()
            .border_color(rgb(palette().border))
            .bg(rgb(palette().bg_main))
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(palette().text_muted))
                    .child("聊天地址（oc_ 群 / ou_ 个人）"),
            )
            .child(Input::new(&self.im_bind_input))
            .child(div().text_xs().text_color(rgb(palette().text_muted)).child(
                if free.is_empty() {
                    "所有会话都已关联了聊天".to_string()
                } else {
                    format!("选一个会话（{} 个空闲）", free.len())
                },
            ));

        // 会话列表：可滚，最多十行高。会话数量同样是随数据涨的，
        // 得给它一个上限而不是让它把整页顶开
        let mut list = div()
            .id("im-free-sessions")
            .flex()
            .flex_col()
            .gap_0p5()
            .max_h(px(220.0))
            .overflow_y_scroll();
        for s in &free {
            let picked = self.im_new_bind_session.as_deref() == Some(s.id.as_str());
            let sid = s.id.clone();
            let mut row = div()
                .w_full()
                .px_2()
                .py_1()
                .rounded(px(6.0))
                .flex()
                .items_center()
                .gap_2()
                .cursor_pointer()
                .hover(|d| d.bg(rgb(palette().bg_hover)));
            if picked {
                row = row.bg(rgb(palette().brand_soft));
            }
            list = list.child(
                row.child(
                    div()
                        .text_xs()
                        .text_color(rgb(if picked {
                            palette().brand
                        } else {
                            palette().text_dim
                        }))
                        .child(if picked { "●" } else { "○" }),
                )
                .child(
                    div()
                        .flex_1()
                        .truncate()
                        .text_xs()
                        .text_color(rgb(palette().text))
                        .child(s.title.clone()),
                )
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _w, cx| {
                        this.im_new_bind_session = Some(sid.clone());
                        cx.notify();
                    }),
                ),
            );
        }
        form = form.child(list);

        let ready = self.im_new_bind_session.is_some()
            && !self.im_bind_input.read(cx).value().trim().is_empty();
        let mut confirm = Button::new("im-new-confirm").compact().label("确定");
        if ready {
            confirm = confirm.primary();
        }
        form.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().flex_1())
                .child(
                    Button::new("im-new-cancel")
                        .ghost()
                        .compact()
                        .label("取消")
                        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                            this.im_new_bind_open = false;
                            this.im_new_bind_session = None;
                            cx.notify();
                        })),
                )
                .child(
                    confirm.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.confirm_new_bind(window, cx)
                    })),
                ),
        )
        .into_any_element()
    }

    /// 确定「新建关联」。
    pub(crate) fn confirm_new_bind(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let addr = self.im_bind_input.read(cx).value().trim().to_string();
        let Some(session) = self.im_new_bind_session.clone() else {
            self.status = "先选一个会话".into();
            cx.notify();
            return;
        };
        if addr.is_empty() {
            self.status = "填一个 chat_id（oc_…）或 open_id（ou_…）".into();
            cx.notify();
            return;
        }
        if !addr.starts_with("oc_") && !addr.starts_with("ou_") {
            self.status = "地址要以 oc_（群/会话）或 ou_（个人）开头".into();
            cx.notify();
            return;
        }

        self.bind_session_to_chat(&addr, &session, cx);
        self.im_new_bind_open = false;
        self.im_new_bind_session = None;
        self.im_bind_input
            .update(cx, |st, cx| st.set_value("", window, cx));
    }

    /// 打开设置页，并且把"要绑哪条会话"定下来。
    ///
    /// 菜单里只有这一项入口 —— 群列表放在设置页是因为那边能滚动、
    /// 能搜索，而菜单项数量会随数据涨，那是菜单不该有的性质。
    pub(crate) fn open_im_binding_for(&mut self, session: &str, cx: &mut Context<Self>) {
        self.im_bind_target = Some(session.to_string());
        self.settings = Some(SettingsTab::Im);
        self.mode = ViewMode::Chat;
        cx.notify();
    }

    /// 这条消息该进哪个会话。
    ///
    /// 两级：先按**会话**（`chat_id`）找，再按**人**（`open_id`）找。
    ///
    /// 为什么允许绑到个人：私聊场景里用户手上只有自己的 open_id
    /// （设置页的白名单里就是这个），根本拿不到单聊的 chat_id。
    /// 群聊绑 chat_id 更合理 —— 整个群进一个会话；绑到人则意味着
    /// "这个人在哪儿说话都进同一个会话"。
    pub(crate) fn resolve_im_session(&self, msg: &zex_im::InboundMessage) -> Option<String> {
        resolve_im_session(&self.im_sessions, &msg.chat_id, &msg.user_id)
    }

    /// 有人在一个"还没关联会话"的群里说话了：告诉他怎么关联。
    ///
    /// 必须回一句，否则用户看到的现象就是"机器人不理我" ——
    /// 而真正的原因是他还没在设置里做过配对。
    pub(crate) fn hint_unbound_chat(&self, msg: &zex_im::InboundMessage) {
        let Some(channel) = self.im_channels.first().cloned() else {
            return;
        };
        let name = msg.chat_name.as_deref().unwrap_or("这个聊天");
        // 群聊给 chat_id，私聊给 open_id：私聊的 chat_id 用户看不到，
        // 报一个他没法对照的 id 等于没报
        let addr = if msg.is_group {
            msg.chat_id.as_str()
        } else {
            msg.user_id.as_str()
        };
        let text = format!(
            "「{name}」还没有关联到任何 Zex 会话，所以我没有执行。\n\n\
             到电脑上：设置 → 连接 → 聊天窗口，或者在那条会话的「⋯」菜单里\
             选「关联到」，把它填进去：\n\
             {addr}\n\n\
             绑好之后在这里说话就会进那个会话，电脑上也能看到。"
        );
        channel.send_text(msg.chat_id.clone(), text);
        tracing::info!(chat_id = %msg.chat_id, "收到未关联会话的群消息，已回复绑定指引");
    }

    /// 把 PC 上说的话同步到绑定的聊天窗口。
    ///
    /// 不加这一步，手机上只看到模型的回答，看不出在回答什么 ——
    /// 双向同步的意义就是两端看到同一段对话。
    ///
    /// 只从 [`Self::dispatch_prompt`] 调用，**不从 IM 那条路径调**：
    /// 飞书来的消息再回显一次，群里就会出现两条一样的。
    pub(crate) fn echo_to_im(&self, session: &zex_core::SessionId, text: &str) {
        let Some(chat_id) = self.chat_for_session(session) else {
            return;
        };
        let Some(channel) = self.im_channels.first().cloned() else {
            return;
        };
        // 标出来源：群里可能不止一个人，"这句话是从电脑上说的"
        // 是个有用的信息
        channel.send_text(chat_id, format!("🖥️ {text}"));
    }

    /// 这个会话是不是要同步到 IM。
    pub(crate) fn is_im_session(&self, session: &zex_core::SessionId) -> bool {
        self.chat_for_session(session).is_some()
    }

    /// 设置页：聊天平台。
    ///
    /// 目前只有飞书一个渠道，但版面按「渠道列表」组织而不是写死一屏 ——
    /// 接第二个平台时这里是加一个区块，不是重排整页。
    pub(crate) fn render_settings_im(&self, cx: &mut Context<Self>) -> AnyElement {
        let field = |label: &str, hint: &str, input: Entity<InputState>| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().text_muted))
                        .child(label.to_string()),
                )
                .child(Input::new(&input))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().text_dim))
                        .child(hint.to_string()),
                )
        };

        // 状态行：连上了显示绿的，没连上显示原因。
        // 渠道报错时这里往往是唯一能看到原因的地方 —— 长连接的
        // 失败不会弹窗，用户只会觉得"机器人不理我"
        let status_row = match self.im_status.values().next() {
            Some(st) if st.online => div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().size(px(8.0)).rounded_full().bg(rgb(palette().ok)))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().text_muted))
                        .child(format!("已连接（{} · {}）", st.channel, st.detail)),
                )
                .into_any_element(),
            Some(st) => div()
                .flex()
                .items_center()
                .gap_2()
                .child(div().size(px(8.0)).rounded_full().bg(rgb(palette().danger)))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().danger))
                        .child(st.detail.clone()),
                )
                .into_any_element(),
            None => div()
                .text_xs()
                .text_color(rgb(palette().text_dim))
                .child(if self.im_channels.is_empty() {
                    "未连接"
                } else {
                    "正在连接…"
                })
                .into_any_element(),
        };

        div()
            .flex()
            .flex_col()
            .gap_4()
            .p_6()
            .max_w(px(680.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette().text))
                            .child("连接"),
                    )
                    .child(div().text_xs().text_color(rgb(palette().text_muted)).child(
                        "把这些渠道接上之后，在外面用手机就能让它干活、看进度。\
                                 桌面关掉时连接会断——助理跑在这台电脑上。",
                    )),
            )
            // 从会话菜单点"关联聊天群…"进来时，明确告诉他在给谁配
            .child(match &self.im_bind_target {
                Some(t) => div()
                    .px_3()
                    .py_2()
                    .rounded(px(8.0))
                    .bg(rgb(palette().brand_soft))
                    .border_1()
                    .border_color(rgb(palette().brand_border))
                    .text_xs()
                    .text_color(rgb(palette().text))
                    .child(format!(
                        "正在为「{}」关联聊天群 —— 在下面点「关联到这个会话」",
                        self.session_title(t)
                    ))
                    .into_any_element(),
                None => div().into_any_element(),
            })
            // ─── 飞书 ───
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_4()
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(rgb(palette().border))
                    .bg(rgb(palette().bg_tool))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette().text))
                                    .child("飞书"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette().text_dim))
                                    .child("长连接，不需要公网地址"),
                            ),
                    )
                    .child(div().text_xs().text_color(rgb(palette().text_muted)).child(
                        "在飞书开放平台建一个企业自建应用，\n\
                                 拿到凭证填在下面；再在「事件与回调」里选\n\
                                 「使用长连接接收事件」，订阅「接收消息」。",
                    ))
                    .child(field(
                        "App ID",
                        "应用凭证页面里 `cli_` 开头那一串",
                        self.im_app_id.clone(),
                    ))
                    .child(field(
                        "App Secret",
                        "会明文存进 ~/.zex/config.json —— 这台电脑上其他程序读得到",
                        self.im_app_secret.clone(),
                    ))
                    .child(field(
                        "允许的用户",
                        "只认这里列出的 open_id。留空等于谁都不许用；\
                         新用户发消息时机器人会把他的 open_id 回给他，抄过来加进去",
                        self.im_allowed.clone(),
                    ))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(status_row)
                            .child(div().flex_1())
                            .child(
                                Button::new("im-save")
                                    .primary()
                                    .compact()
                                    .label(if self.im_channels.is_empty() {
                                        "保存并连接"
                                    } else {
                                        "重新连接"
                                    })
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.connect_im(window, cx);
                                    })),
                            ),
                    ),
            )
            .child({
                // 每个聊天窗口一行：现在绑到哪个会话、要不要绑
                let chats = self.im_chats();
                let mut card = div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_4()
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(rgb(palette().border))
                    .bg(rgb(palette().bg_tool))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette().text))
                                    .child("聊天窗口"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette().text_dim))
                                    .child(format!("{} 个", chats.len())),
                            ),
                    )
                    .child(div().text_xs().text_color(rgb(palette().text_muted)).child(
                        "关联之后两边就是同一段对话：飞书里说的进这个会话，\
                         这个会话在电脑上说的也发到那个群。没关联的群各自独立。",
                    ))
                    .child(Input::new(&self.im_chat_filter));

                if chats.is_empty() {
                    card = card.child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette().text_muted))
                            .child("还没有。在飞书里给机器人发一句话就会出现。"),
                    );
                }

                for (chat_id, title, bound) in chats {
                    let is_bound = bound.is_some();
                    let label = if is_bound {
                        "解绑"
                    } else {
                        "关联到这个会话"
                    };
                    let head = if is_bound {
                        title.clone()
                    } else {
                        format!("{title}（独立会话）")
                    };
                    card = card.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .py_2()
                            .border_t_1()
                            .border_color(rgb(palette().border_soft))
                            .child(div().text_xs().text_color(rgb(palette().text)).child(head))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette().text_dim))
                                    .child(format!("chat_id: {chat_id}")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        Button::new(ElementId::Name(
                                            format!("im-bind-{chat_id}").into(),
                                        ))
                                        .compact()
                                        .label(label)
                                        .on_click(
                                            cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                                this.toggle_chat_binding(&chat_id, cx);
                                            }),
                                        ),
                                    )
                                    .child(
                                        div().text_xs().text_color(rgb(palette().text_dim)).child(
                                            {
                                                let target =
                                                    self.session_title(&self.im_bind_session());
                                                if is_bound {
                                                    format!("已关联到「{target}」")
                                                } else {
                                                    format!("将关联到「{target}」")
                                                }
                                            },
                                        ),
                                    ),
                            ),
                    );
                }

                // 手动填地址：列表只收录"发过消息的"，而用户常常想
                // 先把群配好再让人来用
                card = card.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .pt_3()
                        .border_t_1()
                        .border_color(rgb(palette().border_soft))
                        .child(if self.im_new_bind_open {
                            self.render_new_bind_form(cx)
                        } else {
                            Button::new("im-new-bind")
                                .compact()
                                .label("＋ 新建关联")
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.im_new_bind_open = true;
                                    this.im_new_bind_session = None;
                                    this.im_bind_input
                                        .update(cx, |st, cx| st.set_value("", window, cx));
                                    cx.notify();
                                }))
                                .into_any_element()
                        }),
                );

                card
            })
            .into_any_element()
    }
}
