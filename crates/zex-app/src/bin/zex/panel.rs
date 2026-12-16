//! 右侧面板。
//!
//! 子智能体 / 文件 / 预览。
//!
//! 从 `zex.rs` 拆出来的（原来 1.7 万行全在一个文件里）。

#![allow(clippy::too_many_arguments)]

use super::*;

impl ChatView {
    /// 团队面板：主对话里直接看到子智能体在干什么。
    ///
    /// 放在对话下方而不是侧栏，是因为它属于「这一轮正在发生的事」；
    /// 侧栏留给会话，两者是不同的层级。
    /// 右侧面板：子智能体的完整过程。
    ///
    /// 独立于主对话：用户想「看一眼它在干什么」，不是「离开当前对话」。
    /// 右侧面板：标签栏 + 当前页。
    pub(crate) fn render_right_panel(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(rp) = &self.right_panel else {
            return div().into_any_element();
        };
        if rp.tabs.is_empty() {
            return div().into_any_element();
        }
        // 标签栏高亮和内容区必须用同一个判断，否则会出现"显示的是 B、
        // 高亮的却是 A"这种对不上的状态
        let shown = resolve_active(&rp.tabs, rp.active);

        // ─── 标签栏 ───
        let mut tabbar = div()
            .flex()
            .items_center()
            .gap_1()
            .px_2()
            .h(px(36.0))
            .flex_none()
            .border_b_1()
            .border_color(rgb(palette().border_soft))
            .overflow_hidden();

        // 右键菜单里的动作要回到 ChatView，闭包拿不到 `self`，用弱引用
        let weak = cx.entity().downgrade();

        for (i, tab) in rp.tabs.iter().enumerate() {
            // 已经放到主区域的应用不占侧栏标签位：它此刻在中间那块渲染，
            // 再在这里留一个标签会出现"点开一个已经在看的页面"
            if let PanelTab::Extension(e) = tab {
                if e.placement == Placement::Main {
                    continue;
                }
            }
            let is_active = shown == Some(i);
            let (dot, dot_bg) = match tab {
                PanelTab::SubAgent(p) => match p.status.as_str() {
                    "执行中" => (palette().brand, palette().brand_soft),
                    "已完成" => (palette().ok, palette().ok_soft),
                    "失败" => (palette().danger, palette().danger_soft),
                    _ => (palette().text_dim, palette().bg_hover),
                },
                PanelTab::File(_) => (palette().text_dim, palette().bg_hover),
                // 按前缀判断：状态后面可能带补充说明（"就绪 · 已重载"）
                PanelTab::Extension(e) if e.status.starts_with("运行中") => {
                    (palette().brand, palette().brand_soft)
                }
                PanelTab::Extension(e) if e.status.starts_with("失败") => {
                    (palette().danger, palette().danger_soft)
                }
                PanelTab::Extension(e) if e.status.starts_with("就绪") => {
                    (palette().ok, palette().ok_soft)
                }
                PanelTab::Extension(_) => (palette().text_dim, palette().bg_hover),
            };

            let chip = div()
                .flex()
                .items_center()
                .gap_1p5()
                .px_2()
                .h(px(26.0))
                .rounded(px(6.0))
                .cursor_pointer()
                .min_w(px(0.0))
                // 激活页常亮，其余 hover 才亮
                .bg(rgb(if is_active {
                    palette().bg_hover
                } else {
                    palette().bg_main
                }))
                .hover(|s| s.bg(rgb(palette().bg_hover)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _w, cx| {
                        if let Some(p) = &mut this.right_panel {
                            p.active = i;
                        }
                        cx.notify();
                    }),
                )
                // 每页的状态点：红色=失败，橙色=跑着，绿色=完成
                .child(div().size(px(6.0)).rounded_full().flex_none().bg(rgb(dot)))
                .child(
                    div()
                        .max_w(px(170.0))
                        .truncate()
                        .text_xs()
                        .text_color(rgb(if is_active {
                            palette().text
                        } else {
                            palette().text_muted
                        }))
                        .child(tab.title()),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_center()
                        .size(px(16.0))
                        .rounded(px(4.0))
                        .flex_none()
                        .hover(|s| s.bg(rgb(dot_bg)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _w, cx| {
                                // 别让关闭的按下冒到 chip 上切成这一页
                                cx.stop_propagation();
                                this.close_panel_tab(i, cx);
                            }),
                        )
                        .child(
                            Icon::new(IconName::Close)
                                .text_size(px(10.0))
                                .text_color(rgb(palette().text_dim)),
                        ),
                );

            // 应用页给一个「在主区域打开」的右键入口。
            // 不做成标签上的常驻按钮：标签本来就窄，多一个图标会把名字挤没
            let chip: AnyElement = if let PanelTab::Extension(e) = tab {
                let ext_id = e.id.clone();
                let weak = weak.clone();
                // 必须先给稳定 id：`context_menu` 在元素没有 id 时拿
                // **调用点的源码行号**当 ElementId，而这段在循环里 ——
                // 所有标签会共用一个 id，菜单状态互相覆盖，右键就没反应了。
                chip.id(ElementId::Name(format!("ext-chip-{}", e.id).into()))
                    .context_menu(move |menu, _w, _cx| {
                        let ext_id = ext_id.clone();
                        let weak = weak.clone();
                        menu.item(
                            PopupMenuItem::new("在主区域打开").on_click(move |_, _w, cx| {
                                let Some(this) = weak.upgrade() else {
                                    tracing::warn!("切到主区域失败：对话视图已释放");
                                    return;
                                };
                                let id = ext_id.clone();
                                this.update(cx, |this, cx| {
                                    this.set_placement(&id, Placement::Main, cx);
                                });
                            }),
                        )
                    })
                    .into_any_element()
            } else {
                chip.into_any_element()
            };

            tabbar = tabbar.child(chip);
        }
        tabbar = tabbar.child(div().flex_1());

        // ─── 当前页内容 ───
        let Some(active) = shown else {
            return div().into_any_element();
        };
        let body = match &rp.tabs[active] {
            PanelTab::SubAgent(p) => self.render_agent_body(p, cx),
            PanelTab::File(f) => self.render_file_body(f),
            PanelTab::Extension(e) => self.render_extension_body(e, cx),
        };

        // 左边缘的拖拽手柄：5px 宽，够点中又不占地方。
        // 真正的位置计算在根容器的 on_mouse_move 里 ——
        // 只在手柄上听 move 的话，鼠标一滑出手柄就丢事件。
        let handle = div()
            .id("subagent-resize")
            .w(px(5.0))
            .h_full()
            .flex_none()
            .cursor_col_resize()
            // 常态和面板同色（看着就是一条边），
            // 悬停才亮出来 —— 否则一条 5px 的色带天天杵在那儿太吵
            .hover(|s| s.bg(rgb(palette().brand_border)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, e: &MouseDownEvent, _w, cx| {
                    this.subagent_resizing = true;
                    this.subagent_drag_origin =
                        (f32::from(e.position.x), this.subagent_panel_width);
                    cx.notify();
                }),
            );

        div()
            .w(px(self.subagent_panel_width))
            .flex_none()
            .h_full()
            .flex()
            .flex_row()
            // 毛玻璃层是绝对定位的，得有个定位参照
            .relative()
            // 面板底色一律透明：靠左边框划界就够了。
            // 窗口本身是 Transparent（见 WindowOptions），这一层要是铺了
            // 不透明色，底下什么都透不出来 —— 之前那种"发黑"就是这么来的。
            // 只有面板里的内容（标签栏、应用自己画的方块）才带底色。
            .bg(rgb(palette().bg_main).alpha(0.0))
            .border_l_1()
            .border_color(rgb(palette().border))
            .children(self.render_panel_glass())
            .child(handle)
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(tabbar)
                    .child(body),
            )
            .into_any_element()
    }

    /// 子智能体页：职责说明 + 消息流。
    pub(crate) fn render_agent_body(
        &self,
        panel: &SubAgentPanel,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut body = div()
            // id 带上会话：每个标签各自记住滚动位置。
            // 共用一个 id 的话，切标签时滚动量会互相覆盖，
            // 表现就是"切回来内容又从头开始了"
            .id(ElementId::Name(
                format!("agent-scroll-{}", panel.session).into(),
            ))
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_3()
            .p_4();

        for (i, m) in panel.messages.iter().enumerate() {
            // 窄栏用 0.93 倍：字号小一点，行宽才不至于挤
            body = body.child(self.render_message(m, i + 10_000, 0.93, cx));
        }
        // 流式中的文本：单独一块
        if let Some(buf) = &panel.streaming {
            if !buf.trim().is_empty() {
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(role_label("THINKING"))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .line_height(px(21.0))
                                .text_color(rgb(palette().text_muted))
                                .child(buf.clone()),
                        ),
                );
            }
        }

        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(0.0))
            .child(
                div()
                    .px_4()
                    .py_2()
                    .text_xs()
                    .text_color(rgb(palette().text_muted))
                    .child(panel.description.clone()),
            )
            .child(body)
            .into_any_element()
    }

    /// 主区域里渲染一个应用：顶部一条工具条 + 脚本界面。
    ///
    /// 顶部条是必须的：应用占了整块中间区域之后，用户需要一个明确的
    /// 出口回到对话，而不是去猜侧栏哪个按钮能把它收走。
    pub(crate) fn render_main_app(&self, e: &ExtensionPanel, cx: &mut Context<Self>) -> AnyElement {
        let p = palette();
        let id = e.id.clone();
        let name = e.name.clone();

        let mut col = div().flex().flex_col().size_full().min_h(px(0.0));

        col = col.child(
            div()
                .flex()
                .items_center()
                .gap_2()
                .px_4()
                .h(px(40.0))
                .flex_none()
                .border_b_1()
                .border_color(rgb(p.border_soft))
                .child(
                    Icon::new(IconName::ArrowLeft)
                        .text_size(px(14.0))
                        .text_color(rgb(p.text_muted)),
                )
                .child(
                    Button::new("ext-main-back")
                        .ghost()
                        .compact()
                        .label("返回对话")
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |this, _: &ClickEvent, _w, cx| {
                                this.set_placement(&id, Placement::Panel, cx);
                                this.mode = ViewMode::Chat;
                                cx.notify();
                            }
                        })),
                )
                .child(div().w(px(1.0)).h(px(16.0)).bg(rgb(p.border_soft)))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(p.text))
                        .child(name),
                )
                .child(div().flex_1())
                .child(
                    Button::new("ext-main-to-panel")
                        .ghost()
                        .compact()
                        .label("收回到右侧面板")
                        .on_click(cx.listener({
                            let id = id.clone();
                            move |this, _: &ClickEvent, _w, cx| {
                                this.set_placement(&id, Placement::Panel, cx);
                            }
                        })),
                ),
        );

        let body = match &e.view {
            Some(view) => div()
                .flex_1()
                .min_h(px(0.0))
                .child(view.clone())
                .into_any_element(),
            None => div()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .text_xs()
                .text_color(rgb(p.text_dim))
                .child(e.error.clone().unwrap_or_else(|| "正在加载…".into()))
                .into_any_element(),
        };
        col.child(body).into_any_element()
    }

    /// 文件页：路径 + 内容（超长已截断）。
    pub(crate) fn render_file_body(&self, f: &FilePreview) -> AnyElement {
        let mut body = div()
            // 同上：按文件路径区分滚动状态
            .id(ElementId::Name(format!("file-scroll-{}", f.path).into()))
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(palette().text_muted))
                    .child(f.path.clone()),
            );

        if let Some(note) = &f.note {
            body = body.child(
                div()
                    .text_xs()
                    .text_color(rgb(palette().danger))
                    .child(note.clone()),
            );
        }

        if !f.content.trim().is_empty() {
            body = body.child(
                TextView::markdown(
                    ElementId::Name(format!("file-{}", f.path).into()),
                    as_code_block(&f.content, &f.lang),
                )
                .text_size(px(12.5))
                .line_height(px(19.0))
                .text_color(rgb(palette().text))
                .style(md_style_flat(1.0)),
            );
        }

        body.into_any_element()
    }

    /// 单行会话的操作菜单（重命名 / 清空 / 删除）。
    pub(crate) fn render_item_menu(&self, sid: &str, cx: &mut Context<Self>) -> AnyElement {
        let view = cx.entity().downgrade();
        let tx = self.cmd_tx.clone();
        let sid_owned = sid.to_string();
        // 这条会话当前关联的是谁：只用来在菜单上显示一行状态，
        // 不把整个群列表铺进菜单
        let bound_title = self
            .chat_for_session(&zex_core::SessionId::from(sid))
            .and_then(|addr| {
                self.im_chats()
                    .into_iter()
                    .find(|(c, _, _)| *c == addr)
                    .map(|(_, title, _)| title)
            });

        // 直接用 Button 的 dropdown_menu：DropdownButton 会额外渲染一个
        // 带箭头的半按钮，在 240px 的侧栏里占掉两倍宽度。
        Button::new(ElementId::Name(format!("menu-{sid_owned}").into()))
            .ghost()
            .label("⋯")
            .dropdown_menu_with_anchor(Anchor::BottomLeft, {
                let sid = sid_owned.clone();
                let view = view.clone();
                let tx = tx.clone();
                let bound_title = bound_title.clone();
                move |menu, _window, _cx| {
                    let (sid_rename, view_rename) = (sid.clone(), view.clone());
                    let (sid_clear, tx_clear) = (sid.clone(), tx.clone());
                    let (sid_del, tx_del) = (sid.clone(), tx.clone());

                    let mut menu = menu
                        .item(PopupMenuItem::new("重命名").on_click(move |_, window, cx| {
                            let sid = sid_rename.clone();
                            view_rename
                                .update(cx, |this, cx| {
                                    // 预填当前标题，改起来省事
                                    let current = this
                                        .sessions
                                        .iter()
                                        .find(|s| s.id == sid)
                                        .map(|s| s.title.clone())
                                        .unwrap_or_default();
                                    this.rename_input
                                        .update(cx, |st, cx| st.set_value(current, window, cx));
                                    this.renaming = Some(sid.clone());
                                    cx.notify();
                                })
                                .ok();
                        }))
                        .separator()
                        .item(PopupMenuItem::new("清空会话").on_click(move |_, _w, _cx| {
                            let _ = tx_clear.try_send(UiCommand::ClearSession {
                                session: zex_core::SessionId::from(sid_clear.clone()),
                            });
                        }))
                        .item(PopupMenuItem::new("删除会话").on_click(move |_, _w, _cx| {
                            let _ = tx_del.try_send(UiCommand::DeleteSession {
                                session: zex_core::SessionId::from(sid_del.clone()),
                            });
                        }));

                    // 关联聊天群：**固定一项**，不把群列进来。
                    //
                    // 之前是把每个群铺成一条菜单项 —— 三个群还行，
                    // 一百个群这菜单就没法看了，而且项目数量是随数据涨的，
                    // 菜单该是固定的。选择放到设置页（有搜索和滚动）。
                    menu = menu.separator();
                    let (sess, v) = (sid.clone(), view.clone());
                    let label = match bound_title.as_deref() {
                        Some(t) => format!("已关联：{t}"),
                        None => "关联聊天群…".to_string(),
                    };
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, _w, cx| {
                        let sess = sess.clone();
                        let _ = v.update(cx, |this, cx| {
                            this.open_im_binding_for(&sess, cx);
                        });
                    }));
                    menu
                }
            })
            .into_any_element()
    }
}
