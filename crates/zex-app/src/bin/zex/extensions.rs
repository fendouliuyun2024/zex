//! 扩展与权限授予。
//!
//! 扩展面板渲染、能力授权、热重载。
//!
//! 从 `zex.rs` 拆出来的（原来 1.7 万行全在一个文件里）。

#![allow(clippy::too_many_arguments)]

use super::*;

impl ChatView {
    /// 扩展页：脚本画的界面，本体直接占满。
    ///
    /// 挂载失败时不是白屏：错误信息摆在这里，其它面板照常工作 ——
    /// 一个写坏的扩展不该拖垮宿主。
    pub(crate) fn render_extension_body(
        &self,
        e: &ExtensionPanel,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut col = div().flex_1().min_h(px(0.0)).flex().flex_col();
        if let Some(hosts) = &e.net_request {
            col = col.child(self.render_net_request(e, hosts, cx));
        }
        if e.clip_request {
            col = col.child(self.render_clip_request(e, cx));
        }
        col.child(self.render_extension_inner(e, cx))
            .into_any_element()
    }

    /// 网络确认卡片：应用要联网，得由人点一下。
    ///
    /// 为什么要确认：清单是模型写的，它自己写一行 `network.hosts`
    /// 就能决定"我要连哪儿"。要是清单直接生效，等于模型给自己发授权。
    /// 所以清单只算**申请**，点这一下才是授权 —— 而且授权存进配置，
    /// 只放行清单里这几条，之后清单再偷偷加大也过不去。
    pub(crate) fn render_net_request(
        &self,
        e: &ExtensionPanel,
        hosts: &[String],
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let allow_id = e.id.clone();
        let deny_id = e.id.clone();
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_2()
            .px_3()
            .py_3()
            .bg(rgb(palette().bg_tool))
            .border_b_1()
            .border_color(rgb(palette().brand))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette().brand))
                            .child(format!("`{}` 想访问网络", e.id)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette().text_dim))
                            .child("需你确认后才会生效"),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .font_family(MONO)
                    .text_color(rgb(palette().text_muted))
                    .child(hosts.join("、")),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(palette().text_dim))
                    .child("只放行上面这几条；随时可在「设置 → 应用」里撤销。"),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .bg(rgb(palette().ok_soft))
                            .text_xs()
                            .text_color(rgb(palette().ok))
                            .hover(|st| st.bg(rgb(palette().bg_hover)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, w, cx| {
                                    this.grant_network(&allow_id, true, w, cx);
                                }),
                            )
                            .child("允许"),
                    )
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(palette().text_dim))
                            .hover(|st| st.bg(rgb(palette().bg_hover)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, w, cx| {
                                    this.grant_network(&deny_id, false, w, cx);
                                }),
                            )
                            .child("不允许"),
                    ),
            )
            .into_any_element()
    }

    /// 剪贴板确认卡片。
    ///
    /// 为什么单独一张而不是并进网络那张：两件事的风险不是一回事
    /// （网络是往外发，剪贴板是往里看），用户对它们的判断也不一样。
    /// 一张卡片上写两件事，最容易的结果是他只看懂一半就点了。
    pub(crate) fn render_clip_request(
        &self,
        e: &ExtensionPanel,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let allow_id = e.id.clone();
        let deny_id = e.id.clone();
        // 说清楚它到底要哪一半：只申请写的应用不该被当成"能看你剪贴板"
        let what = match (e.clip_read, e.clip_write) {
            (true, true) => "读取并修改你的剪贴板",
            (true, false) => "读取你的剪贴板",
            (false, true) => "往你的剪贴板里写内容",
            (false, false) => "剪贴板",
        };
        div()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap_2()
            .px_3()
            .py_3()
            .bg(rgb(palette().bg_tool))
            .border_b_1()
            .border_color(rgb(palette().brand))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette().brand))
                            .child(format!("`{}` 想{what}", e.id)),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette().text_dim))
                            .child("需你确认后才会生效"),
                    ),
            )
            .child(div().text_xs().text_color(rgb(palette().text_dim)).child(
                "剪贴板里可能有密码、私钥、别处复制来的私事。准许后它随时可读，随时可在侧栏撤销。",
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .bg(rgb(palette().ok_soft))
                            .text_xs()
                            .text_color(rgb(palette().ok))
                            .hover(|st| st.bg(rgb(palette().bg_hover)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, w, cx| {
                                    this.grant_clipboard(&allow_id, true, w, cx);
                                }),
                            )
                            .child("允许"),
                    )
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .text_xs()
                            .text_color(rgb(palette().text_dim))
                            .hover(|st| st.bg(rgb(palette().bg_hover)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, w, cx| {
                                    this.grant_clipboard(&deny_id, false, w, cx);
                                }),
                            )
                            .child("不允许"),
                    ),
            )
            .into_any_element()
    }

    /// 面板主体：脚本 View 或错误信息。
    pub(crate) fn render_extension_inner(
        &self,
        e: &ExtensionPanel,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let _ = cx;
        if let Some(err) = &e.error {
            return div()
                .id(ElementId::Name(format!("ext-err-{}", e.id).into()))
                .flex_1()
                .min_h(px(0.0))
                .overflow_y_scroll()
                .flex()
                .flex_col()
                .gap_2()
                .p_4()
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette().danger))
                        .child(format!("应用 `{}` 未能加载", e.id)),
                )
                .child(
                    div()
                        .font_family(MONO)
                        .text_xs()
                        .text_color(rgb(palette().text_muted))
                        .child(err.clone()),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().text_dim))
                        .child(format!(
                            "目录：{}",
                            zex_extension::extensions_dir().join(&e.id).display()
                        )),
                )
                .into_any_element();
        }

        let Some(view) = &e.view else {
            return div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(palette().text_dim))
                .child("正在加载…")
                .into_any_element();
        };

        // 脚本 View 就是一个普通元素，直接占满面板
        let mut body = div()
            .flex_1()
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .child(div().flex_1().min_h(px(0.0)).child(view.clone()));
        if !e.status.is_empty() {
            body = body.child(
                div()
                    .border_t_1()
                    .border_color(rgb(palette().border_soft))
                    .px_3()
                    .py_1()
                    .text_xs()
                    .text_color(rgb(palette().text_dim))
                    .child(e.status.clone()),
            );
        }
        body.into_any_element()
    }

    /// 用户对这个应用的网络申请表态：允许（= 授权清单里那些主机）或拒绝。
    ///
    /// 三种结果里只有"允许"会写非空列表；拒绝写空列表 —— 这样
    /// 界面就能区分"没问过"和"问过、说不要"，不会每次都追着问。
    ///
    /// `window` 用来在允许之后**原地重挂**：应用的 `init` 里那一通
    /// 网络调用当时是被拒的，不重挂它就得等用户自己关掉再打开。
    pub(crate) fn grant_network(
        &mut self,
        id: &str,
        allow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let declared = self
            .extensions
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.request.network_hosts.clone())
            .unwrap_or_default();
        let list = if allow { declared.clone() } else { Vec::new() };
        self.config.network_grants.insert(id.to_string(), list);
        // 闸门读的就是这张表：点了立刻生效，不用重启
        if let Some(host) = &self.ext_host {
            sync_grants(host, &self.config);
        }
        // 面板上的确认卡片收掉
        if let Some(rp) = &mut self.right_panel {
            if let Some(PanelTab::Extension(p)) =
                rp.tabs.iter_mut().find(|t| t.key() == format!("ext:{id}"))
            {
                p.net_request = None;
            }
        }
        let msg = if allow {
            format!(
                "已允许 `{id}` 访问网络（{}）——只放行清单里这几条，随时可撤销",
                declared.join("、")
            )
        } else {
            format!("已拒绝 `{id}` 的网络申请，它再调用会被拦下（可随时在设置里改）")
        };
        self.persist_config(msg, cx);
        if allow {
            self.remount_extension(id, window, cx);
        }
    }

    /// 剪贴板授权的允许 / 拒绝。
    ///
    /// 与网络那条路一样：写进配置、立刻推给宿主、收掉确认卡片、重挂面板。
    /// 重挂是必须的 —— gpui-shell 的能力集是**建视图那一刻**读走的，
    /// 已挂载的视图里 `navigator.clipboard` 仍然按上一份判。
    pub(crate) fn grant_clipboard(
        &mut self,
        id: &str,
        allow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.config.clipboard_grants.insert(id.to_string(), allow);
        if let Some(host) = &self.ext_host {
            sync_grants(host, &self.config);
        }
        if let Some(rp) = &mut self.right_panel {
            if let Some(PanelTab::Extension(p)) =
                rp.tabs.iter_mut().find(|t| t.key() == format!("ext:{id}"))
            {
                p.clip_request = false;
            }
        }
        let msg = if allow {
            format!("已允许 `{id}` 使用剪贴板 —— 只放行清单申请的那一半，随时可撤销")
        } else {
            format!("已拒绝 `{id}` 的剪贴板申请，它调用时会被拦下（可随时改）")
        };
        self.persist_config(msg, cx);
        self.remount_extension(id, window, cx);
    }

    /// 重新挂载一个已经打开的应用面板（改了授权/脚本之后用）。
    pub(crate) fn remount_extension(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = self.ext_host.clone() else {
            return;
        };
        self.extensions = zex_extension::scan_default();
        let Some(fresh) = self.extensions.iter().find(|e| e.id == id).cloned() else {
            return;
        };
        let mounted = host.mount(&fresh, window, cx);
        self.ext_mtimes
            .insert(fresh.id.clone(), Self::ext_stamp(&fresh));
        if let Some(rp) = &mut self.right_panel {
            if let Some(PanelTab::Extension(p)) =
                rp.tabs.iter_mut().find(|t| t.key() == format!("ext:{id}"))
            {
                match mounted {
                    Ok(v) => {
                        p.view = Some(v);
                        p.error = None;
                        p.status = "就绪 · 已重载".into();
                    }
                    Err(e) => {
                        p.error = Some(e.to_string());
                        p.status = "重载失败".into();
                    }
                }
            }
        }
        cx.notify();
    }

    /// 固定 / 取消固定某个扩展到侧边栏，并写回配置。
    ///
    /// 只存 id：扩展叫什么、装在哪，都以目录扫描为准。
    /// 所以这里不校验 id 是否存在 —— 固定了但没装，侧栏不显示就是了。
    pub(crate) fn toggle_pin(&mut self, id: &str, cx: &mut Context<Self>) {
        let pinned = zex_app::config::toggle_pinned(&mut self.config.pinned_extensions, id);
        let msg = if pinned {
            format!("已把 `{id}` 固定到侧边栏")
        } else {
            format!("已取消固定 `{id}`")
        };
        self.persist_config(msg, cx);
    }

    /// 脚本文件最后一次修改的时间（纳秒）。取不到时返回 0。
    ///
    /// 同时看 `main.js` 和清单：改清单里的 entry 也算改了东西。
    pub(crate) fn ext_stamp(ext: &zex_extension::Extension) -> u128 {
        fn mtime(p: &std::path::Path) -> u128 {
            std::fs::metadata(p)
                .and_then(|m| m.modified())
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        }
        let entry = mtime(&ext.entry_path());
        let manifest = mtime(&ext.dir.join(zex_extension::catalog::MANIFEST));
        entry.max(manifest)
    }

    /// 检查已打开的扩展有没有被改动，变了就重新挂载。
    ///
    /// 轮询而不是监听文件系统：一次开发会话里最多同时开两三个扩展，
    /// 每 1.2 秒读几个 mtime 的成本远低于引入一个 watcher 依赖。
    /// 没有打开的扩展时这个函数什么都不做。
    pub(crate) fn poll_extension_changes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ext_mtimes.is_empty() {
            return;
        }
        let Some(_host) = self.ext_host.clone() else {
            return;
        };
        // 先算出哪些需要重挂，避免在借用 panel 的同时改 self
        let mut reload: Vec<zex_extension::Extension> = Vec::new();
        {
            let Some(rp) = &self.right_panel else {
                return;
            };
            for tab in &rp.tabs {
                let PanelTab::Extension(p) = tab else {
                    continue;
                };
                let Some(ext) = self.extensions.iter().find(|e| e.id == p.id) else {
                    continue;
                };
                let stamp = Self::ext_stamp(ext);
                let seen = self.ext_mtimes.get(&ext.id).copied().unwrap_or(0);
                if stamp != seen {
                    reload.push(ext.clone());
                }
            }
        }
        if reload.is_empty() {
            return;
        }

        let Some(host) = self.ext_host.clone() else {
            return;
        };
        for ext in reload {
            // 重新扫一遍：改动可能连清单也换了（比如换了 entry）
            self.extensions = zex_extension::scan_default();
            let Some(fresh) = self.extensions.iter().find(|e| e.id == ext.id).cloned() else {
                continue;
            };
            let mounted = host.mount(&fresh, window, cx);
            self.ext_mtimes
                .insert(fresh.id.clone(), Self::ext_stamp(&fresh));
            // 清单可能刚改过：还没确认过的网络申请要在重挂后重新摆出来
            let pending = pending_net(&self.config, &fresh);
            if let Some(rp) = &mut self.right_panel {
                if let Some(PanelTab::Extension(p)) = rp
                    .tabs
                    .iter_mut()
                    .find(|t| t.key() == format!("ext:{}", fresh.id))
                {
                    match mounted {
                        Ok(v) => {
                            p.view = Some(v);
                            p.error = None;
                            p.status = "就绪 · 已重载".into();
                            p.net_request = pending;
                            p.clip_request = pending_clipboard(&self.config, &fresh);
                            p.clip_read = fresh.request.clipboard_read;
                            p.clip_write = fresh.request.clipboard_write;
                        }
                        Err(e) => {
                            // 重载失败保留上一版界面：改到一半语法错时，
                            // 屏幕上那块还在，比整块变红好收拾
                            p.error = Some(e.to_string());
                            p.status = "重载失败".into();
                        }
                    }
                }
            }
            self.status = format!("`{}` 已重载", fresh.id);
        }
        cx.notify();
    }

    /// 跑一次扩展自检，把结论交回给等着的工具。
    ///
    /// 为什么要开一个**隐藏窗口**：`ShellRuntime::check` 内部会
    /// `replace_root` 再 `draw` 一帧，而且用完不还原 —— 拿主窗口去调
    /// 会把用户界面换掉。所以给它一个用完就扔的窗口。
    pub(crate) fn run_extension_check(
        &mut self,
        req_id: &str,
        app_id: &str,
        cx: &mut Context<Self>,
    ) {
        let dir = zex_extension::extensions_dir().join(app_id);
        if !dir.is_dir() {
            zex_extension::check::deliver(
                req_id,
                zex_extension::CheckReport::failed(format!(
                    "目录不存在：{}（扩展 id 要和 ~/.zex/extensions 下的目录名一致）",
                    dir.display()
                )),
            );
            return;
        }
        // 校验可能比「打开」先发生（模型写完就想验），所以这里重新扫一遍：
        // 用启动时的快照会找不到刚生成出来的目录
        self.extensions = zex_extension::scan_default();
        let Some(ext) = self.extensions.iter().find(|e| e.id == app_id).cloned() else {
            zex_extension::check::deliver(
                req_id,
                zex_extension::CheckReport::failed(format!(
                    "目录存在但没有解析出扩展 `{app_id}`：检查 gpui-shell.json 是否存在且 id 一致"
                )),
            );
            return;
        };

        // 宿主没建就先建：校验也要有 VM 才能求值脚本
        if self.ext_host.is_none() {
            let bridge = zex_extension::AgentBridge::new(self.cmd_tx.clone());
            match zex_extension::ExtensionHost::new(cx, bridge) {
                Ok(h) => {
                    // 接上 zex 自有数据：卡片要显示任务进度、用量这类内容
                    let h = h.with_data(host_data_provider(self.store.clone()));
                    // 授权表随宿主一起交过去：网络闸门认的就是它
                    sync_grants(&h, &self.config);
                    self.ext_host = Some(std::rc::Rc::new(h));
                }
                Err(e) => {
                    zex_extension::check::deliver(
                        req_id,
                        zex_extension::CheckReport::failed(format!("无法初始化扩展运行时：{e}")),
                    );
                    return;
                }
            }
        }
        let Some(host) = self.ext_host.clone() else {
            zex_extension::check::deliver(
                req_id,
                zex_extension::CheckReport::failed("扩展运行时不可用"),
            );
            return;
        };

        // **不开窗口**。这里曾经建过一个 `show: false` 的临时窗口去物化一帧，
        // 但这条路在 Linux 上走不通，两个原因都实测过：
        //
        // 1. `WindowOptions.show` 在 X11/Wayland 后端根本没被读取 ——
        //    所谓"隐藏窗口"用户看到的就是一个真的空窗口；
        // 2. `window.remove_window()` 只是把窗口从 `cx.windows` 里摘掉，
        //    X 那边的窗口一直留着（`xdotool search --onlyvisible` 数得到），
        //    也就是说它会永久留在屏幕上。
        //
        // 所以校验退回到不依赖窗口的那一半：真求值一遍脚本。模块解析、
        // 导入名、默认导出都在这一步暴露 —— 手写扩展最常错的就是这些。
        // 渲染（元素树、坐标）只能在真的打开面板时才有，那需要用户在场，
        // 不该由一句工具调用偷偷替他开窗。
        let report = match host.validate_script(&ext) {
            Ok(()) => zex_extension::CheckReport::validated(
                "脚本求值通过（模块解析、导入名、默认导出都正常）。\
                 没有渲染，所以看不到元素树 —— 要确认实际画面请让用户点开这个扩展。",
            ),
            Err(e) => zex_extension::CheckReport::failed(e),
        };
        zex_extension::check::deliver(req_id, report);
    }

    pub(crate) fn open_extension(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(ext) = self.extensions.iter().find(|e| e.id == id).cloned() else {
            self.status = format!("没有名为 `{id}` 的应用");
            cx.notify();
            return false;
        };

        let session = ext.session_id();
        let key = format!("ext:{id}");
        if let Some(rp) = &mut self.right_panel {
            if let Some(i) = rp.tabs.iter().position(|t| t.key() == key) {
                rp.active = i;
                cx.notify();
                return true;
            }
        }

        // 会话必须先落库：tasks 表对 sessions 有外键，
        // 没有这一行的话 create_task 会静默失败（`let _ =` 吞掉了）
        let _ = self.store.ensure_session(
            &zex_core::SessionId::from(session.as_str()),
            &format!("应用：{}", ext.name),
            &self.model,
            &self.cwd,
        );

        // 宿主按需建：一个 VM 是十几 MiB 常驻，不该跟着启动走
        if self.ext_host.is_none() {
            let bridge = zex_extension::AgentBridge::new(self.cmd_tx.clone());
            match zex_extension::ExtensionHost::new(cx, bridge) {
                Ok(h) => {
                    // 接上 zex 自有数据：卡片要显示任务进度、用量这类内容
                    let h = h.with_data(host_data_provider(self.store.clone()));
                    // 授权表随宿主一起交过去：网络闸门认的就是它
                    sync_grants(&h, &self.config);
                    self.ext_host = Some(std::rc::Rc::new(h));
                }
                Err(e) => {
                    self.status = format!("无法初始化扩展运行时：{e}");
                    cx.notify();
                    return false;
                }
            }
        }
        let Some(host) = self.ext_host.clone() else {
            return false;
        };

        // 挂载结果：成功就拿到 View，失败就把错误摆进面板
        let (view, error) = match host.mount(&ext, window, cx) {
            Ok(v) => (Some(v), None),
            Err(e) => (None, Some(e.to_string())),
        };
        let status = if error.is_none() {
            "就绪".to_string()
        } else {
            "失败".to_string()
        };

        let placement = Placement::parse(
            self.config
                .ext_placements
                .get(&ext.id)
                .map(String::as_str)
                .unwrap_or("panel"),
        );
        let tab = PanelTab::Extension(ExtensionPanel {
            id: ext.id.clone(),
            name: ext.name.clone(),
            session,
            placement,
            view,
            error,
            streaming: None,
            status,
            net_request: pending_net(&self.config, &ext),
            clip_request: pending_clipboard(&self.config, &ext),
            clip_read: ext.request.clipboard_read,
            clip_write: ext.request.clipboard_write,
        });
        self.ext_mtimes
            .insert(ext.id.clone(), Self::ext_stamp(&ext));
        self.activate_or_push_tab(tab, cx);
        true
    }

    /// 把扩展的流式输出/结束路由到它那个面板，并唤醒等回包的脚本。
    ///
    /// 返回 true 表示这个事件属于某个扩展，已经消费掉。
    pub(crate) fn mirror_to_extension(&mut self, ev: &CoreEvent, cx: &mut Context<Self>) -> bool {
        let (session, is_end) = match ev {
            CoreEvent::TurnStarted { session, .. } => (session, false),
            CoreEvent::Token { session, .. } => (session, false),
            CoreEvent::TurnEnded { session, .. } => (session, true),
            _ => return false,
        };
        let session = session.as_str().to_string();
        // 只接扩展自己的会话：前缀是契约，不认前缀的会话归别处
        if !session.starts_with("ext-") {
            return false;
        }
        let Some(host) = self.ext_host.clone() else {
            return false;
        };
        let Some(rp) = &mut self.right_panel else {
            return false;
        };
        let Some(panel) = rp.tabs.iter_mut().find_map(|t| match t {
            PanelTab::Extension(p) if p.session == session => Some(p),
            _ => None,
        }) else {
            return false;
        };

        match ev {
            CoreEvent::TurnStarted { .. } => {
                panel.status = "运行中".into();
                panel.streaming = Some(String::new());
            }
            CoreEvent::Token { text, .. } => {
                if let Some(buf) = panel.streaming.as_mut() {
                    buf.push_str(text);
                }
            }
            CoreEvent::TurnEnded { reason, .. } => {
                let text = panel.streaming.take().unwrap_or_default();
                panel.status = "就绪".into();
                let reply = match reason {
                    zex_core::event::EndReason::Completed => zex_extension::Reply::ok(text.clone()),
                    other => zex_extension::Reply::err(format!("这一轮没有正常结束：{other:?}")),
                };
                // 唤醒还在 await 的脚本；没人在等就什么也不做
                host.bridge().complete(&session, reply);
                // 同时把结果交给宿主持有并重跑脚本 render：
                // 脚本可能没在 await（比如只是轮询 reply()），
                // 而 render 只在"描述过期"时才重跑，宿主改了状态就得明说一次
                if let Some(view) = panel.view.clone() {
                    host.deliver(&session, &text, &mut view.clone(), cx);
                }
            }
            _ => {}
        }
        // `is_end` 目前只用于可读性：结束的分支已在 match 里处理
        let _ = is_end;
        let _ = cx;
        true
    }

    pub(crate) fn render_settings_extension(&self, cx: &mut Context<Self>) -> AnyElement {
        let dir = zex_extension::extensions_dir();
        let mut col = div()
            .flex()
            .flex_col()
            .gap_3()
            .max_w(px(820.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette().text))
                            .child("应用"),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("ext-rescan")
                            .ghost()
                            .compact()
                            .label("重新扫描")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.extensions = zex_extension::scan_default();
                                this.status = format!("已扫描到 {} 个应用", this.extensions.len());
                                cx.notify();
                            })),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(palette().text_dim))
                    .child(format!("目录：{}", dir.display())),
            )
            .child(div().text_xs().text_color(rgb(palette().text_muted)).child(
                "每个应用是一个子目录，里面放 gpui-shell.json（id / name / entry）、\
                         脚本入口，以及可选的 icon.svg（侧边栏显示的那个图标）。\
                         脚本里用 `import { ask } from \"zex.<id>\"` 调用 agent；\
                         示例见仓库 examples/extensions/demo，文档见 docs/EXTENSIONS.md。",
            ));

        if self.extensions.is_empty() {
            return col
                .child(
                    div()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(palette().border))
                        .bg(rgb(palette().bg_tool))
                        .p_4()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(
                            div()
                                .text_sm()
                                .text_color(rgb(palette().text_muted))
                                .child("还没有任何应用。"),
                        )
                        .child(
                            div()
                                .font_family(MONO)
                                .text_xs()
                                .text_color(rgb(palette().text_dim))
                                .child(format!(
                                    "mkdir -p {}/demo && cd {} && \\\n  echo '{{\"id\":\"demo\",\"name\":\"示例\"}}' > gpui-shell.json && \\\n  touch main.js",
                                    dir.join("demo").display(),
                                    dir.join("demo").display()
                                )),
                        ),
                )
                .into_any_element();
        }

        for ext in &self.extensions {
            let id = ext.id.clone();
            let is_pinned = self.config.pinned_extensions.iter().any(|x| x == &ext.id);
            let open = self
                .right_panel
                .as_ref()
                .is_some_and(|rp| rp.tabs.iter().any(|t| t.key() == format!("ext:{}", ext.id)));
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(palette().border))
                    .bg(rgb(palette().bg_main))
                    .p_4()
                    // 图标放在名字左边、和名字同高对齐；没有就不占位
                    .children(app_icon(ext.icon.as_ref(), 28.0, palette().text_muted))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .min_w(px(0.0))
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
                                            .child(ext.name.clone()),
                                    )
                                    .child(pill(
                                        ext.id.clone(),
                                        palette().bg_hover,
                                        palette().text_muted,
                                    )),
                            )
                            .child(
                                div()
                                    .font_family(MONO)
                                    .text_xs()
                                    .text_color(rgb(palette().text_dim))
                                    .truncate()
                                    .child(ext.dir.display().to_string()),
                            )
                            // 能力申请：模型也能写清单，所以"它想要什么"
                            // 必须摆在用户眼前，而不是埋在 JSON 里
                            .child({
                                let req = &ext.request;
                                // 已生效的那部分先摆出来。存储是**全局**授予的
                                // （宿主只开这一个能力），所以不管清单要不要，
                                // 每个应用都能用 —— 不写清楚，用户会以为
                                // "没申请就等于用不了"。
                                let live = div()
                                    .text_xs()
                                    .text_color(rgb(palette().text_muted))
                                    .child(format!(
                                        "已生效：本地存储（全局共享）+ SQLite（每个应用一份，{}）；网络按清单白名单，需批准",
                                        zex_extension::catalog::state_dir()
                                            .join(zex_extension::store_db::DB_DIR)
                                            .display()
                                    ));
                                if req.is_empty() {
                                    div()
                                        .flex()
                                        .flex_col()
                                        .gap_1()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(palette().text_dim))
                                                .child("未申请任何能力"),
                                        )
                                        .child(live)
                                } else {
                                    let broad = req.broad();
                                    // 网络三态：没问过 / 明确拒绝 / 允许了这几条
                                    let net_state = match self
                                        .config
                                        .network_grants
                                        .get(&ext.id)
                                    {
                                        None => None,
                                        Some(list) if list.is_empty() => Some(Vec::new()),
                                        Some(list) => Some(list.clone()),
                                    };
                                    let mut line = div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .flex_wrap()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(if broad.is_empty() {
                                                    palette().text_muted
                                                } else {
                                                    palette().danger
                                                }))
                                                .child(format!("申请：{}", req.summary())),
                                        );
                                    if !broad.is_empty() {
                                        line = line.child(pill(
                                            format!("宽授权：{}", broad.join("、")),
                                            palette().danger_soft,
                                            palette().danger,
                                        ));
                                    }
                                    line.child(
                                        div()
                                            .text_xs()
                                            .text_color(rgb(match &net_state {
                                                Some(list) if !list.is_empty() => palette().ok,
                                                Some(_) => palette().danger,
                                                None => palette().text_dim,
                                            }))
                                            .child(match &net_state {
                                                Some(list) if !list.is_empty() => format!(
                                                    "· 已允许联网：{}",
                                                    list.join("、")
                                                ),
                                                Some(_) => "· 已拒绝联网".to_string(),
                                                None => "· 联网未确认".to_string(),
                                            }),
                                    )
                                    .child(live)
                                }
                            }),
                    )
                    .child(div().flex_1())
                    // 网络的允许 / 撤销：只有真申请了网络才出现，否则是废按钮
                    .child({
                        let id = ext.id.clone();
                        // 没有网络申请的就不给按钮：批准一个用不到的权限没意义
                        let needs = !ext.request.network_hosts.is_empty();
                        let approved = self
                            .config
                            .network_grants
                            .get(&ext.id)
                            .map(|l| !l.is_empty())
                            .unwrap_or(false);
                        if needs {
                            div()
                                .text_xs()
                                .px_2()
                                .py_1()
                                .rounded(px(5.0))
                                .cursor_pointer()
                                .text_color(rgb(if approved { palette().ok } else { palette().danger }))
                                .hover(|st| st.bg(rgb(palette().bg_hover)))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _: &MouseDownEvent, w, cx| {
                                        this.grant_network(&id, !approved, w, cx);
                                    }),
                                )
                                .child(if approved { "撤销联网" } else { "允许联网" })
                        } else {
                            div()
                        }
                    })
                    // 剪贴板的允许 / 撤销：同样只在真申请了才出现。
                    // 与网络并列而不是合成一个"权限"按钮：用户撤销某一个
                    // 权限时，不该顺手把另一个也关掉。
                    .child({
                        let id = ext.id.clone();
                        let needs = ext.request.clipboard_read || ext.request.clipboard_write;
                        let approved = self
                            .config
                            .clipboard_grants
                            .get(&ext.id)
                            .copied()
                            .unwrap_or(false);
                        if needs {
                            div()
                                .text_xs()
                                .px_2()
                                .py_1()
                                .rounded(px(5.0))
                                .cursor_pointer()
                                .text_color(rgb(if approved { palette().ok } else { palette().danger }))
                                .hover(|st| st.bg(rgb(palette().bg_hover)))
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(move |this, _: &MouseDownEvent, w, cx| {
                                        this.grant_clipboard(&id, !approved, w, cx);
                                    }),
                                )
                                .child(if approved { "撤销剪贴板" } else { "允许剪贴板" })
                        } else {
                            div()
                        }
                    })
                    // 侧边栏占位开关。放按钮左边、用文字链的样式：
                    // 它是个"设置项"，和右边的"打开"不是一类动作
                    .child({
                        let id = ext.id.clone();
                        let pinned = is_pinned;
                        div()
                            .text_xs()
                            .px_2()
                            .py_1()
                            .rounded(px(5.0))
                            .cursor_pointer()
                            .text_color(rgb(if pinned { palette().ok } else { palette().text_dim }))
                            .hover(|st| st.bg(rgb(palette().bg_hover)).text_color(rgb(palette().brand)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, _w, cx| {
                                    this.toggle_pin(&id, cx);
                                }),
                            )
                            .child(if pinned {
                                "✓ 已固定到边栏"
                            } else {
                                "固定到边栏"
                            })
                    })
                    .child(
                        Button::new(ElementId::Name(format!("ext-open-{id}").into()))
                            .primary()
                            .compact()
                            .label(if open { "切过去" } else { "打开" })
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.open_extension(&id, window, cx);
                            })),
                    ),
            );
        }

        col.into_any_element()
    }

    pub(crate) fn render_settings_skill(&self, cx: &mut Context<Self>) -> AnyElement {
        let dir = zex_app::skills_dir();
        let mut col = div()
            .flex()
            .flex_col()
            .gap_3()
            .max_w(px(780.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette().text))
                    .child("技能"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(palette().text_dim))
                    .child(format!("技能目录：{}", dir.display())),
            );

        let skills = self.skills.all();
        if skills.is_empty() {
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(palette().border))
                    .bg(rgb(palette().bg_tool))
                    .p_4()
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(palette().text))
                            .child("还没有技能。"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .line_height(px(20.0))
                            .text_color(rgb(palette().text_muted))
                            .child(
                                "一个技能是一个目录：在技能目录里建 <名字>/skill.md 就会被加载，\
                                 目录名就是技能名，附件放在同一个目录里。格式见下：",
                            ),
                    )
                    .child(
                        TextView::markdown(
                            ElementId::Name("skill-example".into()),
                            as_code_block(
                                "# ~/.zex/skills/rust-refactor/skill.md\n---\ndescription: 重构 Rust 代码时的检查清单\n---\n\n1. 先跑 cargo check 建立基线\n2. 改完再跑一次，确认没有新增错误\n3. cargo fmt",
                                "markdown",
                            ),
                        )
                        .text_size(px(12.5))
                        .line_height(px(19.0))
                        .text_color(rgb(palette().text))
                        .style(md_style_flat(1.0)),
                    ),
            );
        } else {
            for sk in skills {
                let mut card = div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(palette().border))
                    .bg(rgb(palette().bg_main))
                    .p_4()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .font_family(MONO)
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette().text))
                                    .child(sk.name.clone()),
                            )
                            .child(div().flex_1())
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette().text_dim))
                                    .child(format!("{} 字", sk.body.chars().count())),
                            ),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette().text_muted))
                            .child(sk.description.clone()),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette().text_dim))
                            .child(sk.path.display().to_string()),
                    );
                // 正文展开看
                let key = format!("skill-{}", sk.name);
                let open = self.expanded_tools.contains(&key);
                let toggle_key = key.clone();
                card = card.child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().brand))
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _w, cx| {
                                let k = toggle_key.clone();
                                if !this.expanded_tools.remove(&k) {
                                    this.expanded_tools.insert(k);
                                }
                                cx.notify();
                            }),
                        )
                        .child(if open { "收起正文" } else { "查看正文" }),
                );
                if open {
                    card = card.child(
                        div()
                            .mt_2()
                            .text_xs()
                            .line_height(px(20.0))
                            .text_color(rgb(palette().text))
                            .child(sk.body.clone()),
                    );
                }
                col = col.child(card);
            }
        }

        col.into_any_element()
    }
}
