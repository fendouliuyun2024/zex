//! 侧栏与导航。
//!
//! 会话列表、导航轨、标题栏。
//!
//! 从 `zex.rs` 拆出来的（原来 1.7 万行全在一个文件里）。

#![allow(clippy::too_many_arguments)]

use super::*;

impl ChatView {
    /// 打开（或切到）一个扩展面板。
    ///
    /// 第一次调会建宿主、加载脚本；已存在的标签只切过去。
    /// 当前占着主区域的那个应用。
    ///
    /// 同时只可能有一个：位置是互斥的，切进去一个就把上一个收回面板。
    pub(crate) fn main_app(&self) -> Option<&ExtensionPanel> {
        self.right_panel
            .as_ref()?
            .tabs
            .iter()
            .find_map(|t| match t {
                PanelTab::Extension(e) if e.placement == Placement::Main => Some(e),
                _ => None,
            })
    }

    /// 把某个应用放到面板或主区域。
    ///
    /// 只改 `placement` 一个值：`view`（脚本界面）始终待在原来那个
    /// `ExtensionPanel` 里，不重建、不重挂、不重跑脚本。这是这个功能
    /// 能做到"切换是瞬时的"的原因。
    pub(crate) fn set_placement(&mut self, id: &str, placement: Placement, cx: &mut Context<Self>) {
        // 主区域只在对话视图下承载应用（见 render_main_area 的条件）。
        // 用户刚看过工作台/定时任务时 mode 不是 Chat，光改 placement
        // 界面不会有任何变化 —— 看起来就像"点了没反应"。
        if placement == Placement::Main {
            self.mode = ViewMode::Chat;
        }

        // 主区域只能有一个：别的应用先收回面板
        if placement == Placement::Main {
            if let Some(rp) = &mut self.right_panel {
                for tab in rp.tabs.iter_mut() {
                    if let PanelTab::Extension(e) = tab {
                        if e.id != id && e.placement == Placement::Main {
                            e.placement = Placement::Panel;
                        }
                    }
                }
            }
        }

        if let Some(rp) = &mut self.right_panel {
            if let Some(PanelTab::Extension(e)) = rp
                .tabs
                .iter_mut()
                .find(|t| matches!(t, PanelTab::Extension(e) if e.id == id))
            {
                e.placement = placement;
            }
            // 让侧栏的激活页落在还看得见的标签上
            if let Some(first_visible) = rp.tabs.iter().position(|t| match t {
                PanelTab::Extension(e) => e.placement == Placement::Panel,
                _ => true,
            }) {
                if let Some(PanelTab::Extension(e)) = rp.tabs.get(rp.active) {
                    if e.placement == Placement::Main {
                        rp.active = first_visible;
                    }
                }
            }
        }

        // 记进配置：下次打开还放在用户选的位置。
        // 面板是默认值，不必写进去 —— 免得配置里堆一堆 "panel"。
        match placement {
            Placement::Panel => {
                self.config.ext_placements.remove(id);
            }
            Placement::Main => {
                self.config
                    .ext_placements
                    .insert(id.to_string(), placement.as_str().to_string());
            }
        }
        if let Err(e) = zex_app::save_file_config(&self.config) {
            self.status = format!("位置已切换，但没能记住：{e}");
        }
        cx.notify();
    }

    /// 自绘标题栏。
    ///
    /// 系统标题栏已经关掉（Linux 靠 `WindowDecorations::Client`，
    /// macOS 靠 `appears_transparent`），拖动、双击最大化、
    /// 最小化/关闭都得自己实现。
    pub(crate) fn render_titlebar(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let maxed = window.is_maximized();

        // 背景铺满整窗时标题栏要透明，否则图会在标题栏下沿被切开
        let titlebar_transparent = theme::background().is_some_and(|b| b.scope.covers_titlebar());

        let mut bar = div()
            .flex()
            .items_center()
            .flex_none()
            .h(px(38.0))
            .w_full()
            .bg(if titlebar_transparent {
                rgb(palette().bg_sidebar).alpha(0.0)
            } else {
                rgb(palette().bg_sidebar)
            })
            .border_b_1()
            .border_color(rgb(palette().border))
            // 整条都是拖动区：双击最大化，单击跟手拖走
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    // Windows 上必须走 window_ops：gpui 的
                    // start_window_move 在那边是空函数，zoom 不会还原。
                    //
                    // 双击判定见 ChatView::titlebar_click_at 的注释：
                    // click_count 靠不住，自己记时间。
                    let now = std::time::Instant::now();
                    let double = ev.click_count >= 2
                        || this
                            .titlebar_click_at
                            .is_some_and(|t| now.duration_since(t).as_millis() < 500);
                    this.titlebar_click_at = if double { None } else { Some(now) };
                    if double {
                        zex_app::window_ops::toggle_maximize(window);
                    } else {
                        zex_app::window_ops::start_drag(window);
                    }
                    cx.stop_propagation();
                }),
            );

        // macOS 的系统红绿灯还在左上角，给它让出位置
        bar = if cfg!(target_os = "macos") {
            bar.pl(px(78.0))
        } else {
            bar.pl(px(16.0))
        };

        // 品牌跟着标题栏走：窗口最上沿统一是标题栏，
        // 侧栏从那下面才开始
        bar = bar
            // 应用图标（Z 与 X 共用一条对角），和窗口/任务栏那个是同一套几何。
            // 走 `img` 而不是 `svg()`：gpui 的 svg 只取 alpha 当遮罩、单色渲染，
            // 橙 Z 和奶白那条腿会被压成一个颜色 —— 双色 logo 只能走位图。
            .child(gpui::img("zex-titlebar.png").flex_shrink_0().size(px(24.0)))
            .child(div().w(px(8.0)))
            .child(
                div()
                    .text_size(px(15.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette().text))
                    .child("Zex"),
            )
            .child(div().flex_1());

        // macOS 用系统红绿灯，不重复画按钮
        if !cfg!(target_os = "macos") {
            let btn =
                |icon: IconName, danger: bool, action: fn(&mut Window), cx: &mut Context<Self>| {
                    let base = div()
                        .w(px(34.0))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        // 按下就吃掉：否则事件冒到标题栏，点按钮会顺带把窗口拖起来
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|_this, _e: &MouseDownEvent, _w, cx| {
                                cx.stop_propagation();
                            }),
                        )
                        .on_mouse_up(
                            MouseButton::Left,
                            cx.listener(move |_this, _e: &MouseUpEvent, window, _cx| {
                                action(window);
                            }),
                        );
                    // 关闭键 hover 变红，警告意味明确
                    let base = if danger {
                        base.hover(|s| s.bg(rgb(palette().danger)))
                    } else {
                        base.hover(|s| s.bg(rgb(palette().bg_hover)))
                    };
                    base.child(
                        Icon::new(icon)
                            .text_size(px(13.0))
                            .text_color(rgb(palette().text_muted)),
                    )
                };

            bar = bar
                .child(btn(IconName::Minus, false, |w| w.minimize_window(), cx))
                .child(btn(
                    if maxed {
                        IconName::Minimize
                    } else {
                        IconName::Square
                    },
                    false,
                    zex_app::window_ops::toggle_maximize,
                    cx,
                ))
                .child(btn(IconName::Close, true, |w| w.remove_window(), cx));
        }

        bar.into_any_element()
    }

    /// 侧边栏底部的扩展入口：一个固定入口 + 已固定的扩展。
    ///
    /// 为什么放在会话列表下面而不是上面：会话是主线，扩展是工具。
    /// 工具压在底部、只露已固定那几个，才不至于把会话标题挤走。
    ///
    /// 没固定任何扩展时也保留"扩展"这一行 —— 它是这个功能唯一的常驻入口，
    /// 藏起来的话用户永远找不到第二次。
    pub(crate) fn render_sidebar_extensions(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut col = div()
            .id("sidebar-apps-scroll")
            .flex()
            .flex_col()
            .gap_1()
            .px_3()
            .pt_2()
            .pb_2()
            // 上限取可用高度的四成 + 内部滚动：窗口压矮时这一块跟着收，
            // 而不是死守 280px 把上面挤没。正常窗口下内容（入口 + 几个
            // 固定扩展）远不到四成，等于没有上限
            .max_h(relative(0.4))
            .overflow_y_scroll()
            .border_t_1()
            .border_color(rgb(palette().border_soft));

        let collapsed = self.config.apps_collapsed;

        // 入口行：左边箭头折叠/展开，其余部分去扩展设置页。
        //
        // 两个动作挤在一行里，所以箭头必须自己吃掉点击（stop_propagation）：
        // 否则点折叠时会顺手把设置页打开，用户以为点错了
        col = col.child(
            div()
                .w_full()
                .h(px(32.0))
                .rounded(px(8.0))
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .text_sm()
                .text_color(rgb(palette().text_muted))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(palette().bg_hover)))
                .child(
                    div()
                        .flex_none()
                        .w(px(14.0))
                        .flex()
                        .items_center()
                        .child(
                            Icon::new(if collapsed {
                                IconName::ChevronRight
                            } else {
                                IconName::ChevronDown
                            })
                            .text_size(px(12.0))
                            .text_color(rgb(palette().text_dim)),
                        )
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _: &MouseDownEvent, _w, cx| {
                                cx.stop_propagation();
                                this.config.apps_collapsed = !this.config.apps_collapsed;
                                // 立刻落盘：收起来就是想要它一直收着，
                                // 只在内存里记着的话下次启动又撑开了
                                let _ = zex_app::save_file_config(&this.config);
                                cx.notify();
                            }),
                        ),
                )
                .child(
                    Icon::new(IconName::Blocks)
                        .text_size(px(14.0))
                        .text_color(rgb(palette().text_dim)),
                )
                .child("应用")
                .child(div().flex_1())
                // 已固定几个，就在右边标几个：一眼看出还有没有空位
                .child(div().text_xs().text_color(rgb(palette().text_dim)).child(
                    match self.config.pinned_extensions.len() {
                        0 => String::new(),
                        n => format!("{n} 个"),
                    },
                ))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _w, cx| {
                        this.settings = Some(SettingsTab::Extension);
                        cx.notify();
                    }),
                ),
        );

        // 已固定的扩展。配置里有、目录里没了的一律跳过（卸载后残留）
        //
        // 折叠起来就一条都不画：连"应用"这一行都留着，是因为它还是
        // 进设置页的入口 —— 折叠的是列表，不是入口本身
        for ext in self.extensions.iter().filter(|_| !collapsed) {
            if !self.config.pinned_extensions.iter().any(|x| x == &ext.id) {
                continue;
            }
            let id = ext.id.clone();
            let open = self
                .right_panel
                .as_ref()
                .is_some_and(|rp| rp.tabs.iter().any(|t| t.key() == format!("ext:{id}")));
            let mut row = div()
                .w_full()
                .h(px(32.0))
                .rounded(px(8.0))
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .text_sm()
                .cursor_pointer()
                .text_color(rgb(if open {
                    palette().text
                } else {
                    palette().text_muted
                }));
            // 已经开着的那一页给个底色，和会话列表的选中态一致
            if open {
                row = row.bg(rgb(palette().bg_hover));
            }
            col = col.child(
                row.hover(|s| s.bg(rgb(palette().bg_hover)))
                    .child(
                        match app_icon(
                            ext.icon.as_ref(),
                            14.0,
                            if open {
                                palette().brand
                            } else {
                                palette().text_muted
                            },
                        ) {
                            // 有 icon.svg 就画它；没有就退回原作那个小圆点，
                            // 让老应用（和手写的半成品）看起来不像是坏了
                            Some(icon) => icon,
                            None => div()
                                .size(px(6.0))
                                .rounded_full()
                                .flex_none()
                                .bg(rgb(if open {
                                    palette().brand
                                } else {
                                    palette().text_dim
                                }))
                                .into_any_element(),
                        },
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .truncate()
                            .child(ext.name.clone()),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                            // 设置页开着就先收起来，否则面板被盖住、点了像没反应
                            this.settings = None;
                            this.open_extension(&id, window, cx);
                        }),
                    ),
            );
        }

        col.into_any_element()
    }

    /// 会话列表 + 底部「还有更多」的提示。
    ///
    /// 提示只在**确实还有内容没露出来**时出现：滚动偏移量的 y 是负值
    /// （gpui 把滚动范围 clamp 在 `[-max, 0]`），所以"离底部还有距离"
    /// 等价于 `offset.y > -max.y`。没有 max 时（内容没溢出）两者都是 0，
    /// 判断自然不成立，不必单独排除。
    pub(crate) fn render_session_list(
        &self,
        list: gpui::Div,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let offset = self.session_scroll.offset().y;
        let max = self.session_scroll.max_offset().y;
        let has_more = max > px(0.0) && offset > -max + px(2.0);

        let mut wrap = div()
            .relative()
            .flex_1()
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .child(
                div()
                    .id("session-list-scroll")
                    .flex_1()
                    .min_h(px(0.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.session_scroll)
                    .child(list),
            );

        if has_more {
            // 一层从透明渐到侧栏底色的遮罩 + 一个小箭头。
            //
            // 不裁剪的滚动区看起来是"列表到这里就结束了"，用户不会想到
            // 还能往下滚 —— 遮罩把最后一行"切"出一个软边，箭头明说还有。
            // 点它直接滚到底，省得用户一点点蹭。
            // 侧栏透明时遮罩也要半透明：实色渐变会在背景图上糊出一块
            // 与周围不同的色斑，比不做渐隐更显眼
            let solid: gpui::Hsla = rgb(palette().bg_sidebar).into();
            let bg = if theme::background().is_some_and(|b| b.scope.covers_sidebar()) {
                solid.alpha(0.82)
            } else {
                solid
            };
            wrap = wrap.child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .bottom_0()
                    .h(px(40.0))
                    .flex()
                    .items_end()
                    .justify_center()
                    .pb_1()
                    .cursor_pointer()
                    .bg(gpui::linear_gradient(
                        180.0,
                        gpui::linear_color_stop(bg.alpha(0.0), 0.0),
                        gpui::linear_color_stop(bg, 0.9),
                    ))
                    .child(
                        Icon::new(IconName::ChevronDown)
                            .text_size(px(14.0))
                            .text_color(rgb(palette().text_dim)),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _w, cx| {
                            this.session_scroll.scroll_to_bottom();
                            cx.notify();
                        }),
                    ),
            );
        }

        wrap.into_any_element()
    }

    /// 侧栏的毛玻璃层：预先模糊的底图 + 一层雾面。
    ///
    /// GPUI 没有实时 backdrop blur（`blur_radius` 只用于 box-shadow），
    /// 所以这里用的是加载时算好的另一张模糊图，只取铺在侧栏那一条。
    ///
    /// 雾面那层不是多余的：只有模糊图时看着像"一张没对上焦的照片"，
    /// 压一层半透明的侧栏底色之后才像磨砂玻璃。它顺带压住了侧栏和主区域
    /// 之间的色差 —— 两边是同一张图的两段，但缩放比例不同（侧栏 240px 宽
    /// 对整窗），边界处本来会有明显跳变。
    pub(crate) fn render_sidebar_glass(&self) -> Option<AnyElement> {
        if !theme::background().is_some_and(|b| b.scope.covers_sidebar()) {
            return None;
        }
        self.render_glass(palette().bg_sidebar)
    }

    /// 右侧面板的毛玻璃层。`scope` 不是 `all` 时保持实色 ——
    /// 面板上跑的是别人写的应用界面，底下透一张照片会让它显得飘。
    pub(crate) fn render_panel_glass(&self) -> Option<AnyElement> {
        if !theme::background().is_some_and(|b| b.scope.covers_panel()) {
            return None;
        }
        self.render_glass(palette().bg_main)
    }

    /// 毛玻璃层本体：预先模糊的底图 + 一层雾面。
    ///
    /// 侧栏和右侧面板共用同一张模糊图（缓存键一样），区别只在雾面颜色 ——
    /// 各自压自己的容器底色，才不会出现"侧栏那层灰"糊到面板上。
    pub(crate) fn render_glass(&self, fog: u32) -> Option<AnyElement> {
        let spec = theme::background()?;
        if spec.blur <= 0.0 {
            return None;
        }
        let key = format!("{}#blur", spec.image.to_string_lossy());
        let img = match self.shown_images.get(&key) {
            Some(ShownImage::Ready(img)) => img.clone(),
            // 还在算 / 算失败：退回半透明的普通侧栏，不阻塞渲染
            _ => return None,
        };
        Some(
            div()
                .absolute()
                .inset_0()
                .size_full()
                .child(
                    gpui::img(gpui::ImageSource::Image(img))
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(gpui::ObjectFit::Cover),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .size_full()
                        .bg(rgb(fog).alpha(GLASS_FOG)),
                )
                .into_any_element(),
        )
    }

    pub(crate) fn render_sidebar(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut list = div().flex().flex_col().gap_1().px_3();

        for s in &self.sessions {
            let active = s.id == self.active_session;
            let is_renaming = self.renaming.as_deref() == Some(s.id.as_str());

            // 每行一个独立的 group：同名 group 会让 hover 一行点亮全部行
            let group = format!("item-{}", s.id);
            let mut row = div()
                .w_full()
                .h(px(34.0))
                .px_2()
                .flex()
                .items_center()
                .gap_1()
                .rounded(px(6.0))
                .relative()
                .group(group.clone());

            if active {
                // 选中态 = 浅底 + 左侧一条 3px 品牌色。
                // 只靠底色的话，在浅灰侧栏上几乎看不出选中的是哪一行
                row = row.bg(rgb(palette().bg_hover)).child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(7.0))
                        .bottom(px(7.0))
                        .w(px(3.0))
                        .rounded_full()
                        .bg(rgb(palette().brand)),
                );
            }

            if is_renaming {
                // 就地重命名：复用这一行的位置，不弹窗
                row = row
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .child(Input::new(&self.rename_input)),
                    )
                    .child(Button::new("rename-ok").primary().label("✓").on_click(
                        cx.listener(|this, _: &ClickEvent, _w, cx| this.commit_rename(cx)),
                    ));
            } else {
                let color = if active {
                    palette().text
                } else {
                    palette().text_muted
                };

                // 正在跑任务的会话打个点。内核支持并行，切走之后用户
                // 就看不见那边了 —— 没有这个标记，等于把并行任务忘了
                if self.running_sessions.contains(&s.id) {
                    row = row.child(
                        div()
                            .w(px(6.0))
                            .h(px(6.0))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(rgb(palette().brand)),
                    );
                }

                let mut title = div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_sm()
                    .text_color(rgb(color))
                    .child(s.title.clone());

                // 可点 = 不是当前会话，**或者**当前停在工作台/自动任务上。
                // 后一种情况里会话确实"已选中"（侧栏还亮着），但人看的是
                // 别的页面 —— 只按 `active` 判断的话，点它会一点反应也没有。
                if !active || self.mode != ViewMode::Chat {
                    let id = s.id.clone();
                    let tx = self.cmd_tx.clone();
                    let switching = !active;
                    title = title.cursor_pointer().on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _ev, _window, cx| {
                            // 已经是当前会话就别再发切换命令：
                            // 那会把消息重新载入一遍，滚动位置也跟着回到顶部
                            if switching {
                                let _ = tx.try_send(UiCommand::SwitchSession {
                                    session: zex_core::SessionId::from(id.clone()),
                                });
                                this.status = "切换中…".into();
                            }
                            // 设置页开着的话先收起来：用户点会话就是想看对话
                            this.settings = None;
                            this.mode = ViewMode::Chat;
                            cx.notify();
                        }),
                    );
                }

                // 只显示标题，不再显示时间；⋯ 绝对定位在右端，
                // 平时不可见，hover 时才浮出来 —— 不占布局宽度，
                // 标题能用满整行（侧栏只有 240px）。
                let g_menu = group.clone();
                row = row.child(title.pr(px(20.0))).child(
                    div()
                        .absolute()
                        .top_0()
                        .right_0()
                        .bottom_0()
                        .flex()
                        .items_center()
                        .invisible()
                        .group_hover(g_menu, |st| st.visible())
                        .child(self.render_item_menu(&s.id, cx)),
                );
            }

            list = list.child(row);
        }

        // 背景图铺到侧栏时，这里不能再有底色：不透明的一层会把图挡在外面。
        // 边界线保留 —— 侧栏和主区域之间还是需要一条分界，否则两块内容
        // 会糊成一片
        let bg_spec = theme::background();
        let sidebar_transparent = bg_spec.as_ref().is_some_and(|b| b.scope.covers_sidebar());

        div()
            .w(px(240.0))
            .h_full()
            .flex()
            .flex_col()
            // 装了毛玻璃层时要用绝对定位，得有参照
            .relative()
            .bg(if sidebar_transparent {
                // 用一个透明色而不是 `transparent_black()`：后者是 `Hsla`，
                // 和 `rgb()` 的 `Rgba` 拼不成同一个类型
                rgb(palette().bg_sidebar).alpha(0.0)
            } else {
                rgb(palette().bg_sidebar)
            })
            .border_r_1()
            .border_color(rgb(palette().border))
            // 毛玻璃层：绝对定位，不占布局，画在所有内容下面
            .children(self.render_sidebar_glass())
            // 品牌挪到标题栏了，这里直接从"新建会话"开始
            .child(
                div().px_3().pt_2().pb_3().child(
                    div()
                        .w_full()
                        .h(px(38.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(rgb(palette().border))
                        .bg(rgb(palette().bg_main))
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap_2()
                        .text_sm()
                        .text_color(rgb(palette().text))
                        // 「＋ 新建会话」下面补一个回工作台的入口：
                        // 顶栏删掉之后，看进度/进度的首页就没地方进了
                        .child(div().text_base().child("＋"))
                        .child("新建任务")
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _ev, _window, cx| {
                                let tx = this.cmd_tx.clone();
                                this.status = "新建中…".into();
                                this.settings = None;
                                this.mode = ViewMode::Chat;
                                cx.spawn(async move |_this, _cx| {
                                    let _ = tx.send(UiCommand::NewSession).await;
                                })
                                .detach();
                                cx.notify();
                            }),
                        ),
                ),
            )
            // 工作台与自动任务是两块"主区域"，直接放在一级：
            // 它们不是"工作空间"里的子项，加一层小标题只是多一行灰字。
            // 工作台在前 —— 它是首页，进得比配置定时任务勤。
            //
            // 工作台入口：顶栏去掉之后，首页没有别的路可走了。
            // 不留 pb：它和自动任务是同一组入口，贴在一起才像一块；
            // 中间空出一条缝会被读成两个不相干的区域。
            .child(
                div().px_2().child(
                    div()
                        .w_full()
                        .h(px(34.0))
                        .rounded(px(8.0))
                        .flex()
                        .items_center()
                        .gap_2()
                        // 图标落在 12px：与「最近会话」标题、会话行的底色
                        // 起点在同一条竖线上。再往里缩就会显得这两块"凹"进去
                        .px_1()
                        .text_sm()
                        .text_color(rgb(if self.mode == ViewMode::Dashboard {
                            palette().brand
                        } else {
                            palette().text_muted
                        }))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(palette().bg_hover)))
                        .child(
                            Icon::default()
                                .path("icons/layout-dashboard.svg")
                                .text_size(px(14.0)),
                        )
                        .child("工作台")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _ev, _window, cx| {
                                this.mode = ViewMode::Dashboard;
                                this.settings = None;
                                cx.notify();
                            }),
                        ),
                ),
            )
            // 自动任务：侧栏只放入口，不列任务 —— 任务会长，
            // 而一行里也表达不了"下次什么时候跑"
            .child(
                div().px_2().pb_1().child(
                    div()
                        .w_full()
                        .h(px(34.0))
                        .rounded(px(8.0))
                        .flex()
                        .items_center()
                        .gap_2()
                        .px_1()
                        .text_sm()
                        .text_color(rgb(if self.mode == ViewMode::Automations {
                            palette().brand
                        } else {
                            palette().text_muted
                        }))
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(palette().bg_hover)))
                        .child(
                            Icon::new(IconName::Clock3)
                                .text_size(px(14.0))
                                .text_color(rgb(palette().text_dim)),
                        )
                        .child("定时任务")
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _ev, _window, cx| {
                                this.mode = ViewMode::Automations;
                                this.settings = None;
                                this.automation_draft = None;
                                this.reload_automations(cx);
                            }),
                        ),
                ),
            )
            .child(section_label("最近会话"))
            // 会话多到放不下时在这一块内部滚动。
            //
            // 少了 `overflow_y_scroll`，`flex_1` 只是把容器压小，里面的行
            // 照样按自己的高度画出去 —— 直接盖在下面的应用列表上。
            // `min_h(px(0))` 是配套的：不置零的话 flex 项的最小高度是
            // 内容高度，压不下去，等于没压
            .child(self.render_session_list(list, cx))
            // 扩展入口 + 已固定的扩展
            .child(self.render_sidebar_extensions(cx))
            // 底部图标
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .px_4()
                    .py_3()
                    .border_t_1()
                    .border_color(rgb(palette().border_soft))
                    .child(
                        div()
                            .cursor_pointer()
                            .hover(|s| s.text_color(rgb(palette().text)))
                            .text_color(rgb(if self.settings.is_some() {
                                palette().text
                            } else {
                                palette().text_muted
                            }))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _w, cx| {
                                    // 再点一次收起，省得去找返回键
                                    this.settings = match this.settings {
                                        Some(_) => None,
                                        None => Some(SettingsTab::Model),
                                    };
                                    if this.settings == Some(SettingsTab::Model) {
                                        this.ensure_catalog(cx);
                                    }
                                    cx.notify();
                                }),
                            )
                            .child(Icon::new(IconName::Settings).text_size(px(15.0))),
                    )
                    .child(
                        div()
                            .cursor_pointer()
                            .hover(|s| s.text_color(rgb(palette().text)))
                            .text_color(rgb(palette().text_muted))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _w, cx| {
                                    this.settings = Some(SettingsTab::About);
                                    cx.notify();
                                }),
                            )
                            .child(Icon::new(IconName::Info).text_size(px(15.0))),
                    ),
            )
            .into_any_element()
    }

    /// 空会话的引导页。
    ///
    /// 新开一个会话时整片是白的：输入框在底下，但用户不知道这个框能吃多少
    /// 东西 —— 它既能读文件、跑命令，也能把活派给几个智能体并行去做。
    /// 与其让他去猜，不如给四句话，点一下就是一次真实的请求。
    pub(crate) fn render_empty_state(&self, cx: &mut Context<Self>) -> AnyElement {
        // (卡片标题, 点下去真正发出去的那句话)
        const SUGGESTIONS: [(&str, &str); 4] = [
            (
                "分析这个项目",
                "读一遍这个仓库，说说它是做什么的、结构怎么分的、依赖有没有明显问题",
            ),
            (
                "整理日志",
                "把 /tmp 里的日志读一遍，提炼出关键报错和它们各自的原因",
            ),
            (
                "跑测试并修复",
                "跑一遍测试，把失败的用例修到通过，修完告诉我都改了什么",
            ),
            (
                "写点东西",
                "帮我起草一封邮件，语气正式但不生硬，收件人是项目负责人",
            ),
        ];

        let mut grid = div().flex().flex_wrap().gap_2().w_full().max_w(px(620.0));
        for (i, (title, prompt)) in SUGGESTIONS.iter().enumerate() {
            // 两列：620 宽减去中间 8px 的间隔，一张卡正好 306
            let prompt_owned = prompt.to_string();
            let prompt_for_send = prompt_owned.clone();
            grid = grid.child(
                div()
                    .id(ElementId::Name(format!("empty-sug-{i}").into()))
                    .w(px(306.0))
                    .p_3()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(rgb(palette().border_soft))
                    .bg(rgb(palette().bg_main))
                    .flex()
                    .flex_col()
                    .gap_1()
                    .cursor_pointer()
                    .hover(|d| {
                        d.border_color(rgb(palette().border))
                            .bg(rgb(palette().bg_result))
                    })
                    // 悬停/点击都只改边框底色，不加位移：卡片在网格里，
                    // 一移位整行都跟着抖
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette().text))
                            .child(*title),
                    )
                    .child(
                        div()
                            .text_xs()
                            .line_height(px(18.0))
                            .text_color(rgb(palette().text_muted))
                            .child(prompt_owned),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _ev, window, cx| {
                            // 只填不发：直接替用户按下回车太自作主张，
                            // 他多半还想改两个字
                            let text = prompt_for_send.clone();
                            this.input
                                .update(cx, |st, cx| st.set_value(text, window, cx));
                            let handle = this.input.focus_handle(cx);
                            window.focus(&handle, cx);
                            cx.notify();
                        }),
                    ),
            );
        }

        div()
            .flex()
            .flex_col()
            .items_center()
            .gap_5()
            .pb(px(40.0))
            // 上面留白比下面多：视觉重心压在输入框那一侧，
            // 手指（和视线）自然往下走
            .pt(px(64.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .size(px(40.0))
                            .rounded(px(12.0))
                            .bg(rgb(palette().brand))
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_lg()
                            .font_weight(FontWeight::BOLD)
                            // 品牌底上的前景是 `on_brand`，不是"主背景色"。
                            // 浅色主题下两者都是白，看不出差别；深色主题下
                            // bg_main 变黑，这个 Z 就没了
                            .text_color(rgb(palette().on_brand))
                            .child("Z"),
                    )
                    .child(
                        div()
                            .text_size(px(21.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette().text))
                            .child("今天想做点什么？"),
                    )
                    .child(
                        div().text_sm().text_color(rgb(palette().text_muted)).child(
                            "能读文件、跑命令、查资料，也能把活拆开交给几个智能体并行去做。",
                        ),
                    ),
            )
            .child(grid)
            .into_any_element()
    }

    /// 信息流左侧的定位刻度：每一条用户输入对应一道短横。
    ///
    /// 长对话里想翻回"我说过的那句"只能一路滚，虚拟列表又让人看不出还有
    /// 多远。这条刻度把用户输入抽出来当索引，点一下直接跳过去。
    ///
    /// 只在有两条以上用户输入时出现：一条的时候它没有任何导航价值，
    /// 出现在那儿只是白占一列宽度。
    pub(crate) fn render_nav_rail(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let marks: Vec<(usize, String)> = self
            .messages
            .iter()
            .enumerate()
            .filter_map(|(i, m)| match &m.kind {
                MsgKind::User { .. } => {
                    let t = m.text.trim();
                    Some((
                        i,
                        if t.is_empty() {
                            "（图片）".to_string()
                        } else {
                            t.to_string()
                        },
                    ))
                }
                _ => None,
            })
            .collect();

        let mut rail = div()
            // 左边留出间距：紧贴内容区左缘会显得像正文的一部分。
            // 宽度按"最长的条 + 这份间距"给，悬停时才不会被裁
            .w(px(NAV_RAIL_W))
            .pl(px(10.0))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .items_end()
            .pr(px(2.0))
            // 整个「上按钮 + 刻度 + 下按钮」一起垂直居中。
            // 不能让刻度自己 flex_1 撑满：那样按钮会被顶到容器两端，
            // 和中间那截刻度隔着一大片空白，看着像两个不相干的东西
            .justify_center()
            .gap_1()
            .overflow_hidden()
            // 滚轮微调窗口：在刻度上转一下比点按钮细。要拦住冒泡，
            // 否则同一次滚动会同时翻导航条和滚消息流
            .on_scroll(cx.listener(|this, ev: &gpui_kit::ScrollEvent, _w, cx| {
                let dy = match ev.delta {
                    gpui_kit::ScrollDelta::Pixels(p) => f32::from(p.y),
                    gpui_kit::ScrollDelta::Lines(p) => p.y * 40.0,
                };
                let steps = rail_scroll_steps(dy);
                if steps == 0 {
                    return;
                }
                let cur = this.rail_current_start.get() as i64;
                let target = (cur + steps as i64).max(0) as usize;
                this.rail_manual_start.set(Some(target));
                cx.stop_propagation();
                cx.notify();
            }));

        let n = marks.len();
        if n < 2 {
            // 占住宽度，免得只有一条输入时正文左右跳一下
            return rail.into_any_element();
        }

        // 一屏能放多少条：视口高度 × 0.78 大致是消息区（上面有标题栏，
        // 下面有输入框）。再给上下两个翻页按钮各留 22px。
        //
        // 不写死 30：小窗口里 30 条根本放不下，硬塞就会重演"刻度溢出"。
        let avail = (window.viewport_size().height.as_f32() * 0.78).max(240.0);
        let cap = (((avail - 44.0) / RAIL_ROW_H).floor() as usize).clamp(2, RAIL_MAX);
        let w = cap.min(n);

        // 现在读到第几条，用它决定窗口落在哪儿
        let vis = self.scroller.read(cx).logical_scroll_top().item_ix;
        let vis_pos = marks.iter().rposition(|(i, _)| *i <= vis).unwrap_or(0);
        let following = self.scroller.read(cx).is_following_tail();

        // 用户翻过页、而且当前阅读点仍在他的窗口里，就听他的；
        // 一旦读到窗口外面，说明他换地方了，窗口跟过去。
        // 这样"翻回去看几眼"和"继续跟着读"不会互相打架。
        // 阅读位置变了 = 用户滚了消息流，之前手动挪的窗口该作废了。
        // 用 Cell 存是因为 render 拿的是 &self，而这属于渲染期的一次性判定
        let vis_changed = self.rail_last_vis.replace(Some(vis_pos)) != Some(vis_pos);
        if vis_changed {
            self.rail_manual_start.set(None);
        }
        // 夹回合法范围：滚到底之后继续滚会让值一直涨，
        // 往回滚要减很多次才见效
        if let Some(m) = self.rail_manual_start.get() {
            if m > n.saturating_sub(w) {
                self.rail_manual_start.set(Some(n.saturating_sub(w)));
            }
        }
        let start = rail_window_start(n, w, vis_pos, following, self.rail_manual_start.get());
        self.rail_current_start.set(start);

        if start > 0 {
            rail = rail.child(self.render_rail_step(true, start, n, w, cx));
        }

        let mut ticks = div().w_full().flex().flex_col().items_end().gap_1();

        for (idx, text) in marks[start..start + w].iter().cloned() {
            // 气泡里只放开头一段：完整内容看正文去，这里只是"哪一句"的提示
            let preview: String = text.chars().take(160).collect();
            ticks = ticks.child(
                div()
                    .w_full()
                    .h(px(6.0))
                    .flex()
                    .items_center()
                    .justify_end()
                    .child({
                        // group 挂在 HoverCard **外面**：挂在 trigger 上的话，
                        // 鼠标进入的是 HoverCard 那层包装，祖先链上摸不到它，
                        // 短横就不会跟着变长
                        let hovered = self.hovered_mark == Some(idx);
                        div()
                            .w_full()
                            .h(px(10.0))
                            .flex()
                            .items_center()
                            // 左对齐：横条从同一条竖线起头，长短只在右边变化，
                            // 整列看起来才是一把尺子
                            .justify_start()
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, _w, cx| {
                                    this.scroller.update(cx, |state, cx| {
                                        state.scroll_to_item(idx, cx);
                                    });
                                }),
                            )
                            .child(
                                // HoverCard 而不是 tooltip：这个 Div 来自
                                // gpui-base，没有 `InteractiveElement::tooltip`
                                HoverCard::new(("nav-mark", idx))
                                    // 关掉组件自带的外壳：它自带一层背景 + 边框，
                                    // 和下面内容自己的框叠在一起就是双层框。
                                    // 关掉之后这个 div 是唯一的视觉，间距也才落在
                                    // "浮层和刻度之间"而不是内容内缩
                                    .appearance(false)
                                    // 浮层开合就是"指针停在这一条上"的信号：
                                    // 这个 Div 来自 gpui-base，既没有 `on_hover`
                                    // 也没有 `tooltip`，`group_hover` 改尺寸也不
                                    // 生效（改 visible 却可以）—— 只能借它的回调
                                    //
                                    // 默认开合延迟是 600ms/300ms，刻度上完全不能用：
                                    // 指过去像没反应，移开了框还杵在那儿
                                    .open_delay(std::time::Duration::ZERO)
                                    // 关也归零：留过 80ms，实际用起来是"鼠标走了
                                    // 框还赖着"，比边缘擦过时的闪烁更烦人
                                    .close_delay(std::time::Duration::ZERO)
                                    .on_open_change({
                                        let weak = cx.entity().downgrade();
                                        move |open: &bool, _window, cx: &mut gpui_kit::App| {
                                            let open = *open;
                                            weak.update(cx, |this, cx| {
                                                if open {
                                                    this.hovered_mark = Some(idx);
                                                } else if this.hovered_mark == Some(idx) {
                                                    this.hovered_mark = None;
                                                }
                                                cx.notify();
                                            })
                                            .ok();
                                        }
                                    })
                                    .anchor(gpui_kit::Anchor::LeftCenter)
                                    .trigger(
                                        // 感应区是**整行**，短横只是画在里面：
                                        // 10×2 的短横自己可点的话，鼠标偏一点
                                        // 就点空了
                                        div()
                                            // 跟着行宽走：rail 有右内边距，
                                            // 写死 20 会比行还宽
                                            .w_full()
                                            .h(px(10.0))
                                            .flex()
                                            .items_center()
                                            .justify_start()
                                            .child({
                                                // 常态一道细灰线，指到哪条哪条变粗、
                                                // 变橙、变长。长度走动画而不是一帧跳变：
                                                // 十几条灰线里突然支棱出一根，太跳
                                                const SHORT: f32 = 13.0;
                                                const LONG: f32 = 20.0;
                                                // id 带上目标状态：状态一变 id 就变，
                                                // 动画才会从头播一次（否则会卡在末尾）
                                                let id = ElementId::Name(
                                                    format!("nav-bar-{idx}-{hovered}").into(),
                                                );
                                                div()
                                                    .h(px(if hovered { 4.0 } else { 2.0 }))
                                                    .rounded_full()
                                                    .bg(rgb(if hovered {
                                                        palette().brand
                                                    } else {
                                                        0xD5D5D1
                                                    }))
                                                    .with_animation(
                                                        id,
                                                        gpui_kit::Animation::new(
                                                            std::time::Duration::from_millis(160),
                                                        )
                                                        .with_easing(|t: f32| {
                                                            // ease-in-out：起止都慢，中间快
                                                            if t < 0.5 {
                                                                2.0 * t * t
                                                            } else {
                                                                let x = -2.0 * t + 2.0;
                                                                1.0 - x * x / 2.0
                                                            }
                                                        }),
                                                        move |el, t| {
                                                            let (from, to) = if hovered {
                                                                (SHORT, LONG)
                                                            } else {
                                                                (LONG, SHORT)
                                                            };
                                                            el.w(px(from + (to - from) * t))
                                                        },
                                                    )
                                            }),
                                    )
                                    .content({
                                        let preview = preview.clone();
                                        move |_, _, _| {
                                            // 外边距加在这一层：浮层本身离刻度
                                            // 25px，而不是内容在自己框里内缩
                                            div()
                                                .ml(px(25.0))
                                                .max_w(px(260.0))
                                                .rounded(px(8.0))
                                                .bg(rgb(palette().bg_main))
                                                .border_1()
                                                .border_color(rgb(palette().border))
                                                .shadow_lg()
                                                .px_3()
                                                .py_2()
                                                .text_sm()
                                                .text_color(rgb(palette().text))
                                                .child(preview.clone())
                                        }
                                    }),
                            )
                    }),
            );
        }
        rail = rail.child(ticks);

        if start + w < n {
            rail = rail.child(self.render_rail_step(false, start, n, w, cx));
        }

        rail.into_any_element()
    }

    /// 导航条滑动窗口的翻页按钮。
    ///
    /// 上/下各一个，点一次挪 [`RAIL_STEP`] 条。到边界时对应的按钮
    /// 根本不渲染 —— 画一个点不动的灰按钮，不如不占那一行。
    pub(crate) fn render_rail_step(
        &self,
        up: bool,
        start: usize,
        n: usize,
        w: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let target = if up {
            start.saturating_sub(RAIL_STEP)
        } else {
            (start + RAIL_STEP).min(n.saturating_sub(w))
        };
        div()
            .w_full()
            .h(px(20.0))
            .flex()
            .items_center()
            // 左对齐：刻度和按钮都从同一条竖线起头。右对齐会让箭头
            // 比横线往右缩一截，看着像是另一个控件的装饰
            .justify_start()
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, _: &MouseDownEvent, _w, cx| {
                    this.rail_manual_start.set(Some(target));
                    cx.notify();
                }),
            )
            .child(
                Icon::new(if up {
                    IconName::ChevronUp
                } else {
                    IconName::ChevronDown
                })
                // 刻度的视觉宽度是 13px；图标四周有内边距，字号要给它
                // 留出余量，否则实际画出来比横线窄一圈
                .text_size(px(20.0))
                // 尺寸对上之后左边还差一截：svg 图形自带留白，视觉左缘
                // 比容器左缘靠里。挪回来，箭头才和短横同一条竖线起头
                .ml(px(-4.0))
                .text_color(rgb(palette().text_dim)),
            )
            .into_any_element()
    }
}
