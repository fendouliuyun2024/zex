//! 工作台：卡片网格与任务列表。
//!
//! render_dashboard 及其卡片。
//!
//! 从 `zex.rs` 拆出来的（原来 1.7 万行全在一个文件里）。

#![allow(clippy::too_many_arguments)]

use super::*;

impl ChatView {
    /// 把内置卡片包成「能在自己格子里滚」的一格。
    ///
    /// 网格高度是按整数行锁死的，任务一多就会顶出格子 ——
    /// 不给滚动就是内容被切掉、还滚不动。
    pub(crate) fn scroll_in_cell(id: &'static str, el: AnyElement) -> AnyElement {
        div()
            // 滚动要有 id 才能记住位置：gpui 的 overflow 方法挂在
            // `Stateful<Div>` 上，不带 id 的元素根本没有这些方法
            .id(id)
            .w_full()
            .h_full()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .child(el)
            .into_any_element()
    }

    pub(crate) fn render_dashboard(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use zex_store::tasks::TaskStatus;

        // 先把扩展卡片的视图对齐到当前布局，再渲染。
        // 放在最前面而不是每张卡片里现挂：挂载会动 schema 和脚本状态，
        // 夹在渲染循环里容易踩到借用和重入
        self.sync_dashboard_cards(window, cx);

        let running: Vec<_> = self
            .tasks
            .iter()
            .filter(|t| matches!(t.status, TaskStatus::Running | TaskStatus::Queued))
            .collect();
        let failed: Vec<_> = self
            .tasks
            .iter()
            .filter(|t| t.status == TaskStatus::Failed)
            .collect();
        // 先收全，截断交给卡片自己的 limit：不同布局对"几条"的要求不一样
        let finished: Vec<_> = self
            .tasks
            .iter()
            .filter(|t| matches!(t.status, TaskStatus::Completed | TaskStatus::Cancelled))
            .collect();

        let mut col = div().flex().flex_col().gap_6().px_10().py_8().w_full();

        // ─── 标题 ───
        let headline = if running.is_empty() && failed.is_empty() && finished.is_empty() {
            "还没有任务。给它派点活试试。".to_string()
        } else {
            let mut parts = Vec::new();
            if !running.is_empty() {
                parts.push(format!("{} 个在跑", running.len()));
            }
            if !finished.is_empty() {
                parts.push(format!("{} 个已完成", finished.len()));
            }
            if !failed.is_empty() {
                parts.push(format!("{} 个需要处理", failed.len()));
            }
            parts.join(" · ")
        };

        col = col.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_2xl()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(palette().text))
                        .child("工作台"),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(palette().text_muted))
                        .child(headline),
                ),
        );

        // ─── 按布局渲染成网格 ───
        //
        // 6 列网格：卡片用 width 指定占几列（1..=6），从左到右铺，满了换行。
        //
        // 用 gpui 原生的 `grid()` 而不是 flex + 百分比宽度：网格是 taffy 的
        // CSS Grid 实现，列宽、行高、间距都由引擎算，卡片不用自己算宽度，
        // 也不会出现"6 个 1/6 加 5 个 gap 超出 100%"那类问题。
        let layout = self.config.dashboard.normalized();
        let all_empty = running.is_empty() && failed.is_empty() && finished.is_empty();
        let row_h = layout
            .row_height
            .unwrap_or(zex_app::config::DEFAULT_ROW_HEIGHT) as f32;

        let mut grid = div()
            .grid()
            .grid_cols(zex_app::config::GRID_COLUMNS as u16)
            .gap(px(16.0))
            .w_full();

        for slot in layout.visible() {
            let card: Option<AnyElement> = match slot.id.as_str() {
                "composer" => {
                    // 打开工作台的第一件事通常是派活，而不是先翻旧任务
                    Some(self.render_composer(window, cx))
                }
                "failed" if !failed.is_empty() => Some(Self::scroll_in_cell(
                    "dash-failed-scroll",
                    self.render_task_section("需要处理", failed.clone(), cx),
                )),
                "running" if !running.is_empty() => Some(Self::scroll_in_cell(
                    "dash-running-scroll",
                    self.render_task_section("正在执行", running.clone(), cx),
                )),
                "done" if !finished.is_empty() => {
                    // 默认 8 条：再多就把工作台撑得全是历史记录
                    let n = slot.limit.unwrap_or(8);
                    let shown: Vec<_> = finished.iter().take(n).copied().collect();
                    Some(Self::scroll_in_cell(
                        "dash-done-scroll",
                        self.render_task_section("最近完成", shown, cx),
                    ))
                }
                "tips" if all_empty => Some(Self::scroll_in_cell(
                    "dash-tips-scroll",
                    self.render_empty_tips(),
                )),
                other if other.starts_with("ext:") || other.starts_with("app:") => {
                    let is_app = other.starts_with("app:");
                    let ext_id = other.split_once(':').map(|(_, id)| id).unwrap_or(other);
                    Some(self.render_ext_card(ext_id, is_app))
                }
                _ => None,
            };
            let Some(card) = card else { continue };

            // 占几行：扩展卡片按它自己声明的高度折算，内置卡片固定一行。
            //
            // 高度锁死成行数的整数倍，是这个布局唯一硬性约束 —— 放开它，
            // 每张卡又按各自内容长高，网格立刻回到"高矮不齐 + 底部留白"。
            // 内容装不下由卡片自己内部滚动解决（见 render_ext_card）。
            let rows = match slot.id.as_str() {
                id if id.starts_with("ext:") || id.starts_with("app:") => {
                    let is_app = id.starts_with("app:");
                    let ext_id = id.split_once(':').map(|(_, v)| v).unwrap_or(id);
                    rows_for(self.ext_card_height(ext_id, is_app), row_h)
                }
                _ => 1,
            };

            grid = grid.child(
                div()
                    .col_span(slot.columns() as u16)
                    .row_span(rows)
                    .h(px(card_height(rows, row_h)))
                    .w_full()
                    .overflow_hidden()
                    .child(card),
            );
        }

        col = col.child(grid);

        // 工作台会越堆越长（任务卡片 + 一堆扩展卡片），必须能滚。
        //
        // `min_h(0)` 不能省：flex 子项默认 `min-height: auto`，
        // 内容会把容器撑高而不是内部滚动 —— 表现就是"页面底部被切掉、
        // 滚不动"，正是没有它的症状。
        div()
            .id("dashboard-scroll")
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .child(col)
            .into_any_element()
    }

    /// 让工作台上的扩展卡片视图与布局一致。
    ///
    /// 三件事：卸掉不在布局里的、重挂脚本改过的、挂上还缺的。
    ///
    /// **保存即生效**：`dashboard_card_stamps` 记着每张卡挂载时的
    /// （entry.js, gpui-shell.json）修改时间，和磁盘对不上就重挂。
    /// 不这么做的话，改完卡片脚本只能重启 —— 侧栏面板有
    /// `poll_extension_changes` 轮询，工作台这条路上没有。
    ///
    /// 代价是重挂会丢脚本内部状态（输入框内容、滚动位置）。这是可接受的：
    /// 保存那一刻脚本本来就在改，保住半截状态没什么意义。
    pub(crate) fn sync_dashboard_cards(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let layout = self.config.dashboard.normalized();
        // `ext:` 是扩展卡片，`app:` 是整个扩展应用 —— 挂载方式相同，
        // 区别只在渲染时的默认尺寸
        let wanted: Vec<String> = layout
            .visible()
            .filter_map(|s| {
                s.id.strip_prefix("ext:")
                    .or_else(|| s.id.strip_prefix("app:"))
                    .map(str::to_string)
            })
            .collect();

        // 不再显示的卸掉：留着白占脚本堆和 VM 引用
        self.dashboard_card_views
            .retain(|id, _| wanted.contains(id));
        self.dashboard_card_errors
            .retain(|id, _| wanted.contains(id));
        self.dashboard_card_stamps
            .retain(|id, _| wanted.contains(id));

        if wanted.is_empty() {
            return;
        }

        // 脚本改过的先卸掉，下面按"缺的"重新挂 —— 走的是同一条路，
        // 不必再写一份重挂逻辑
        for id in &wanted {
            let Some(ext) = self.extensions.iter().find(|e| &e.id == id) else {
                continue;
            };
            let stamp = Self::ext_stamp(ext);
            let seen = self.dashboard_card_stamps.get(id).copied();
            if seen.is_some_and(|s| s != stamp) {
                tracing::info!(id, "工作台卡片脚本已改动，重新挂载");
                self.dashboard_card_views.remove(id);
                self.dashboard_card_errors.remove(id);
            }
        }

        // 宿主按需建：一个 QuickJS VM 十几 MiB 常驻，布局里没有扩展卡片
        // 就完全不该付这份成本（上面已经提前 return 了）
        if self.ext_host.is_none() {
            let bridge = zex_extension::AgentBridge::new(self.cmd_tx.clone());
            match zex_extension::ExtensionHost::new(cx, bridge) {
                Ok(h) => {
                    // 接上 zex 自有数据：卡片要显示任务进度、用量这类内容
                    let h = h.with_data(host_data_provider(self.store.clone()));
                    sync_grants(&h, &self.config);
                    self.ext_host = Some(std::rc::Rc::new(h));
                }
                Err(e) => {
                    // 运行时起不来是个全局问题，所有扩展卡片都受影响
                    for id in &wanted {
                        self.dashboard_card_errors
                            .insert(id.clone(), format!("扩展运行时无法初始化：{e}"));
                    }
                    return;
                }
            }
        }

        // 挂载会改 `self.extensions`、动脚本状态：先把要挂的清单和
        // 重新扫描后的结果都对一遍，再一个个挂
        self.extensions = zex_extension::scan_default();
        tracing::debug!(待挂 = ?wanted, "工作台扩展卡片同步");
        for id in &wanted {
            if self.dashboard_card_views.contains_key(id) {
                continue;
            }
            let Some(ext) = self.extensions.iter().find(|e| &e.id == id).cloned() else {
                tracing::warn!(id, 已装 = ?self.extensions.iter().map(|e| &e.id).collect::<Vec<_>>(), "找不到扩展");
                self.dashboard_card_errors
                    .insert(id.clone(), format!("扩展「{id}」没有安装"));
                continue;
            };
            let Some(host) = self.ext_host.clone() else {
                self.dashboard_card_errors
                    .insert(id.clone(), "扩展运行时还没初始化".to_string());
                continue;
            };
            let stamp = Self::ext_stamp(&ext);
            match host.mount(&ext, window, cx) {
                Ok(v) => {
                    tracing::info!(id, "工作台卡片已挂载");
                    self.dashboard_card_views.insert(id.clone(), v);
                    self.dashboard_card_errors.remove(id);
                    self.dashboard_card_stamps.insert(id.clone(), stamp);
                }
                Err(e) => {
                    tracing::warn!(id, error = %e, "工作台卡片挂载失败");
                    // 挂失败也记下 stamp：否则每次渲染都会重试一遍，
                    // 一个写坏的脚本能把界面拖成幻灯片。改完文件再来一次
                    self.dashboard_card_stamps.insert(id.clone(), stamp);
                    // 单个卡片挂不上不能影响其它卡片，更不能让工作台起不来
                    self.dashboard_card_errors.insert(id.clone(), e.to_string());
                }
            }
        }
    }

    /// 一张扩展卡片：标题栏 + 定高内容区。
    /// 扩展卡片声明的像素高（没声明就用默认值）。
    ///
    /// 这只是作者的"希望值"，真正画多高由网格折成整数行决定 ——
    /// 见 [`rows_for`]。
    pub(crate) fn ext_card_height(&self, ext_id: &str, is_app: bool) -> u32 {
        let fallback = if is_app {
            APP_PANEL_HEIGHT
        } else {
            zex_extension::catalog::DEFAULT_CARD_HEIGHT
        };
        self.extensions
            .iter()
            .find(|e| e.id == ext_id)
            .and_then(|e| e.card.as_ref())
            .and_then(|d| d.height)
            .unwrap_or(fallback)
    }

    pub(crate) fn render_ext_card(&self, ext_id: &str, _is_app: bool) -> AnyElement {
        let decl = self
            .extensions
            .iter()
            .find(|e| e.id == ext_id)
            .and_then(|e| e.card.clone());
        let title = decl
            .as_ref()
            .map(|d| d.title.clone())
            // 应用没有 `dashboard.json`，标题用扩展的显示名而不是 id
            .or_else(|| {
                self.extensions
                    .iter()
                    .find(|e| e.id == ext_id)
                    .map(|e| e.name.clone())
            })
            .unwrap_or_else(|| ext_id.to_string());
        // 没有声明（老卡片）时照旧显示标题栏
        let show_header = decl.as_ref().map(|d| d.header).unwrap_or(true);

        // 内容：视图 → 错误占位 → 未挂载占位
        let body: AnyElement = if let Some(err) = self.dashboard_card_errors.get(ext_id) {
            div()
                .flex_1()
                .flex()
                .flex_col()
                .gap_1()
                .justify_center()
                .px_3()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().text_muted))
                        .child("这张卡片没能加载"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().text_dim))
                        .child(err.clone()),
                )
                .into_any_element()
        } else if let Some(view) = self.dashboard_card_views.get(ext_id) {
            div()
                .flex_1()
                .min_h(px(0.0))
                .child(view.clone())
                .into_any_element()
        } else {
            div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(palette().text_dim))
                .child("正在加载…")
                .into_any_element()
        };

        let mut card = div()
            .w_full()
            .flex()
            .flex_col()
            .rounded_lg()
            .border_1()
            .border_color(rgb(palette().border_soft))
            .bg(rgb(palette().bg_tool))
            // 焦点在脚本应用内部，外层拿不到 focus 状态；用悬停描边
            // 告诉用户"这块可以点进去操作"
            .hover(|style| style.border_color(rgb(palette().text_muted)))
            .overflow_hidden();

        // 纯内容卡片：标题栏整个不画，body 直接贴着外框
        if show_header {
            card = card.child(
                div()
                    .px_3()
                    .py_2()
                    .text_xs()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette().text_muted))
                    .child(title),
            );
        }
        // 高度由外层网格按整数行给定，这里只管撑满；装不下就在卡片内部滚。
        //
        // 早先按 `dashboard.json` 里的声明高度硬画，卡片之间高矮不齐，
        // 这是工作台看着凌乱的主因之一。现在高度由网格统一，内容多了
        // 滚动 —— 硬裁会把按钮切掉，应用（is_app）尤其不能裁。
        card.h_full()
            .child(
                div()
                    .id(format!("dash-card-{ext_id}"))
                    .w_full()
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .child(body),
            )
            .into_any_element()
    }

    /// 空工作台的引导块。
    ///
    /// 只有一条任务都没有时才出现：有任务时它就是废话，
    /// 还会把真正要看的东西往下挤。
    pub(crate) fn render_empty_tips(&self) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_5()
            .rounded_lg()
            .bg(rgb(palette().bg_tool))
            .border_1()
            .border_color(rgb(palette().border_soft))
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(palette().text_muted))
                    .child("你可以让它读文件、跑命令、查资料。比如："),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(palette().text))
                    .child("「分析一下这个项目的依赖」「把 /tmp 里的日志整理成要点」"),
            )
            .into_any_element()
    }

    /// 一组任务卡片。
    pub(crate) fn render_task_section(
        &self,
        title: &str,
        tasks: Vec<&zex_store::tasks::TaskRecord>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut section = div().flex().flex_col().gap_2().child(
            div()
                .text_xs()
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette().text_muted))
                .child(title.to_uppercase()),
        );
        for t in tasks {
            section = section.child(self.render_task_card(t, cx));
        }
        section.into_any_element()
    }

    /// 单条任务卡片：点一下跳到它所在的会话。
    /// 关窗确认层。
    ///
    /// 用户按了关闭但后台还有任务 —— 直接退会把活儿掐了，
    /// 所以停下来问一句，把"会中断什么"说清楚。
    pub(crate) fn render_close_confirm(&self, cx: &mut Context<Self>) -> AnyElement {
        let running = self.team.iter().filter(|a| a.status == "执行中").count();

        div()
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            // 遮罩用固定的 overlay 而不是正文色：正文在深色主题下是浅的，
            // 拿它压暗会变成"把底下打亮"，意思正好反了
            .bg(rgb(palette().overlay).opacity(0.35))
            .child(
                div()
                    .w(px(400.0))
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(palette().border))
                    .bg(rgb(palette().bg_main))
                    .p_5()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette().text))
                            .child("还有任务在跑"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(palette().text_muted))
                            .child(if running > 0 {
                                format!("{running} 个子智能体正在执行。现在关闭会中断它们，已完成的进度会保留。")
                            } else {
                                "有任务正在执行。现在关闭会中断它，已完成的进度会保留。".to_string()
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .child(
                                Button::new("cancel-close")
                                    .ghost()
                                    .label("继续运行")
                                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                        this.confirm_close = false;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("confirm-close")
                                    .label("仍然关闭")
                                    .on_click(cx.listener(|_this, _: &ClickEvent, _w, cx| {
                                        cx.quit();
                                    })),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// 工作台卡片脚本改了就重画一次工作台。
    ///
    /// 只比戳、不动视图：真正重挂发生在下一帧的 `sync_dashboard_cards` 里。
    /// 分两处是因为这里拿不到 `Window` 和便宜的生命周期 —— 而重挂要。
    ///
    /// 之所以需要这个轮询：工作台不是右侧标签，`poll_extension_changes`
    /// 遍历的是 `right_panel.tabs`，碰不到挂在工作台上的那些卡片。
    pub(crate) fn poll_dashboard_cards(&mut self, cx: &mut Context<Self>) {
        if self.dashboard_card_stamps.is_empty() {
            return;
        }
        let mut dirty = false;
        for (id, seen) in self.dashboard_card_stamps.clone() {
            let Some(ext) = self.extensions.iter().find(|e| e.id == id) else {
                // 扩展被删了：让 sync 那一趟去报"没安装"
                dirty = true;
                continue;
            };
            if Self::ext_stamp(ext) != seen {
                dirty = true;
                break;
            }
        }
        if dirty {
            cx.notify();
        }
    }

    pub(crate) fn render_task_card(
        &self,
        t: &zex_store::tasks::TaskRecord,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        use zex_store::tasks::TaskStatus;

        let (dot, dot_bg) = match t.status {
            TaskStatus::Running => (palette().brand, palette().brand_soft),
            TaskStatus::Queued => (palette().text_muted, palette().bg_hover),
            TaskStatus::Completed => (palette().ok, palette().ok_soft),
            TaskStatus::Failed => (palette().danger, palette().danger_soft),
            TaskStatus::Cancelled => (palette().text_dim, palette().bg_hover),
        };

        // 标题优先用任务自带的，没有就截 prompt 首行
        let label = if !t.title.trim().is_empty() {
            t.title.clone()
        } else {
            let first = t.prompt.lines().next().unwrap_or("").trim();
            let s: String = first.chars().take(40).collect();
            if s.is_empty() {
                "（空输入）".into()
            } else {
                s
            }
        };

        let detail = match t.status {
            TaskStatus::Failed => t.error.clone().unwrap_or_default(),
            _ => t.summary.clone().unwrap_or_default(),
        };
        let detail: String = detail.chars().take(80).collect();

        let when = relative_time(t.ended_at.unwrap_or(t.created_at));

        let sid = t.session_id.clone();
        let tx = self.cmd_tx.clone();

        let mut card = div()
            .flex()
            .flex_col()
            .gap_1()
            .p_4()
            .rounded_lg()
            .bg(rgb(palette().bg_tool))
            .border_1()
            .border_color(rgb(palette().border_soft))
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _ev, _window, cx| {
                    // 跳到那条任务所属的会话
                    // 设置页是"盖在主区之上"的，不关掉的话切过去也看不见对话
                    this.mode = ViewMode::Chat;
                    this.settings = None;
                    let _ = tx.try_send(UiCommand::SwitchSession {
                        session: zex_core::SessionId::from(sid.clone()),
                    });
                    cx.notify();
                }),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().size(px(6.0)).rounded_full().bg(rgb(dot)))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .truncate()
                            .text_sm()
                            .text_color(rgb(palette().text))
                            .child(label),
                    )
                    .child(
                        div()
                            .flex_none()
                            .px_2()
                            .py(px(1.0))
                            .rounded_full()
                            .bg(rgb(dot_bg))
                            .text_xs()
                            .text_color(rgb(dot))
                            .child(match t.status {
                                TaskStatus::Running => "运行中",
                                TaskStatus::Queued => "排队",
                                TaskStatus::Completed => "完成",
                                TaskStatus::Failed => "失败",
                                TaskStatus::Cancelled => "已取消",
                            }),
                    )
                    .child(
                        div()
                            .flex_none()
                            .text_xs()
                            .text_color(rgb(palette().text_dim))
                            .child(when),
                    ),
            );

        if !detail.trim().is_empty() {
            card = card.child(
                div()
                    .pl(px(14.0))
                    .text_xs()
                    .text_color(rgb(palette().text_muted))
                    .child(detail),
            );
        }
        card.into_any_element()
    }
}
