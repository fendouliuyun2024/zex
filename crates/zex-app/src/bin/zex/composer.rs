//! 输入区与审批。
//!
//! 输入框、toast、审批条。
//!
//! 从 `zex.rs` 拆出来的（原来 1.7 万行全在一个文件里）。

#![allow(clippy::too_many_arguments)]

use super::*;

impl ChatView {
    pub(crate) fn render_composer(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        // 附件条：有东西才占位
        let mut attach_row = div().flex().items_center().gap_2().flex_wrap();
        for (i, a) in self.attachments.iter().enumerate() {
            let is_img = a.image_b64.is_some();
            attach_row = attach_row.child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_2()
                    .py_1()
                    .rounded(px(8.0))
                    .border_1()
                    .border_color(rgb(palette().border))
                    .bg(rgb(palette().bg_tool))
                    .child(div().text_xs().child(if is_img { "🖼" } else { "📄" }))
                    .child(div().text_xs().text_color(rgb(palette().text_muted)).child(
                        if a.name.chars().count() > 24 {
                            let n: String = a.name.chars().take(24).collect();
                            format!("{n}…")
                        } else {
                            a.name.clone()
                        },
                    ))
                    .child(
                        Button::new(SharedString::from(format!("drop-attach-{i}")))
                            .ghost()
                            .icon(Icon::new(IconName::Close))
                            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                this.attachments.remove(i);
                                cx.notify();
                            })),
                    ),
            );
        }

        // 聚焦时边框变品牌色：输入框是主交互面，得让人一眼看出
        // 现在敲的字会去哪儿
        let focused = self
            .input
            .read(cx)
            .focus_handle(cx)
            .contains_focused(window, cx);
        let border = if focused {
            palette().brand
        } else {
            palette().border
        };

        // 聚焦时在边框外面再加一圈淡蓝光晕。
        //
        // 只把边框换成品牌色，在浅色界面里几乎看不出来：1px 的颜色变化
        // 太轻，用户还是会误以为焦点在别处。光晕是从元素边界往外扩散的，
        // 眼睛对"一整圈渲染"比对一个像素线的色差敏感得多。
        let focus_glow = focused.then(|| {
            vec![
                gpui::BoxShadow::new(px(0.0), px(0.0), rgb(palette().brand).into())
                    .blur_radius(px(8.0))
                    .spread_radius(px(2.0)),
            ]
        });

        let mut composer = div().flex().flex_col().gap_2();

        // 弹出菜单（命令 / 文件 / 历史共用一个渲染）
        if let Some(menu) = self.render_menu(cx) {
            composer = composer.child(menu);
        }

        if !self.attachments.is_empty() {
            composer = composer.child(attach_row);
        }
        // 语音和提交按钮放进输入框内部右下角：它们属于"这条消息"
        // 的一部分，摆在外面会让人以为和输入内容无关。
        let voice_btn = {
            let (icon, danger) = match (&self.recording, self.transcribing) {
                (Some(_), _) => (IconName::Square, true),
                (None, true) => (IconName::LoaderCircle, false),
                _ => (IconName::Mic, false),
            };
            let btn = Button::new("voice")
                .icon(Icon::new(icon))
                .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                    this.toggle_recording(cx);
                }));
            if danger {
                btn.danger().into_any_element()
            } else {
                btn.into_any_element()
            }
        };
        // 发送键始终是发送键。以前执行中会把它换成停止键 —— 想补充一句话
        // 就没地方按了，而"停下来"和"继续说话"本来就是两件事。
        let send_btn = Button::new("send")
            .primary()
            .icon(Icon::new(IconName::ArrowUp))
            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| this.submit(window, cx)))
            .into_any_element();
        // 停止是独立的入口，整个任务生命周期内都在 —— 用 `running` 而不是
        // `streaming`：后者在工具调用期间是空的（见字段注释），按钮会闪
        let stop_btn = self.running.then(|| {
            // 用图标而不是 "■" / "…" 字符：方块字符在各家字体里大小、
            // 基线都不一样，同一行里和旁边的图标按钮对不齐
            let icon = if self.cancelling {
                IconName::LoaderCircle
            } else {
                IconName::Square
            };
            Button::new("stop")
                .danger()
                .icon(Icon::new(icon))
                .tooltip(if self.cancelling {
                    "正在停止…"
                } else {
                    "停止任务"
                })
                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| this.cancel(cx)))
                .into_any_element()
        });
        // 排队条数写在按钮旁边：用户得知道刚才那句话去哪了。
        //
        // steering 的条目不算：它已经投给正在跑的那一轮，气泡也当场画了，
        // 显示成"排队"会让人以为还没发出去（它只是在等回执划掉）
        let waiting = self.queued.iter().filter(|q| !q.steered).count();
        let queued_badge = (waiting > 0).then(|| {
            div()
                .text_xs()
                .text_color(rgb(palette().text_dim))
                .child(format!("排队 {waiting}"))
                .into_any_element()
        });
        // 模型切换放在输入框内部左下角：它和"这条消息"一起生效，
        // 摆到框外会被当成全局设置。
        let model_picker = if self.editing_model {
            div()
                .w(px(180.0))
                .rounded(px(6.0))
                .border_1()
                .border_color(rgb(palette().brand))
                .px_2()
                .py_1()
                .child(Input::new(&self.model_input))
                .into_any_element()
        } else {
            // selected_model 是 `provider/model`；按钮上只留模型名，
            // provider 在菜单里当分组标题
            let cur_full = self
                .selected_model
                .clone()
                .unwrap_or_else(|| format!("{}/{}", self.active_provider, self.model));
            let cur_label = cur_full.split('/').nth(1).unwrap_or(&cur_full).to_string();
            let groups: Vec<(String, Vec<String>)> = self
                .models_by_provider
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let view = cx.entity().downgrade();

            Button::new("switch-model")
                .ghost()
                .label(cur_label)
                .dropdown_caret(true)
                .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, window, cx| {
                    let mut menu = menu;
                    // 一级：provider；二级：这个 provider 下的模型
                    for (provider, models) in groups.iter() {
                        let provider_name = provider.clone();
                        let models = models.clone();
                        let view = view.clone();
                        let cur_full = cur_full.clone();
                        menu = menu.submenu(
                            provider_name.clone(),
                            window,
                            cx,
                            move |submenu, _w, _c| {
                                let mut submenu = submenu;
                                for m in models.iter() {
                                    let full = format!("{provider_name}/{m}");
                                    let selected = full == cur_full;
                                    let view = view.clone();
                                    submenu = submenu.item(
                                        PopupMenuItem::new(m.clone()).checked(selected).on_click(
                                            move |_, _w, cx| {
                                                let full = full.clone();
                                                view.update(cx, |this, cx| {
                                                    this.selected_model = Some(full.clone());
                                                    // 落到会话上：切走再切回来还是这个模型
                                                    let sid = zex_core::SessionId::from(
                                                        this.active_session.clone(),
                                                    );
                                                    let _ =
                                                        this.store.set_session_model(&sid, &full);
                                                    if let Some(item) = this
                                                        .sessions
                                                        .iter_mut()
                                                        .find(|s| s.id == this.active_session)
                                                    {
                                                        item.model = full.clone();
                                                    }
                                                    cx.notify();
                                                })
                                                .ok();
                                            },
                                        ),
                                    );
                                }
                                submenu
                            },
                        );
                    }
                    // 这里原有一个「手动输入模型名…」，去掉了：
                    // 菜单是用来选配置里已经有的东西的，塞一个"自己打字"
                    // 的入口进去，等于把下拉变成了输入框的开关。
                    // 真要手填还有 `/model <名称>`（见 handle_slash）。
                    menu
                })
                .into_any_element()
        };

        // 运行模式：决定这一轮工具调用的放行尺度。
        // 放在模型旁边，因为两者都是"这条消息怎么跑"的开关。
        // 思考强度：和模式并排。它同样是"这一轮怎么干"的选择，
        // 而不是模型本身的属性
        let thinking_picker = {
            let cur = self.thinking;
            let view = cx.entity().downgrade();
            Button::new("thinking-effort")
                .ghost()
                .icon(IconName::Brain)
                .label(cur.label())
                .dropdown_caret(true)
                .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _window, _cx| {
                    let mut menu = menu.min_w(px(220.0));
                    for t in zex_core::ThinkingEffort::all() {
                        let view = view.clone();
                        let selected = t == cur;
                        menu = menu.item(
                            PopupMenuItem::element(move |_w, _c| {
                                let mut row = div().flex().items_start().gap_3().w_full().child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.0))
                                        .child(div().text_sm().child(t.label()))
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(rgb(palette().text_dim))
                                                .child(t.description()),
                                        ),
                                );
                                if selected {
                                    row = row.child(
                                        Icon::new(IconName::Check)
                                            .text_size(px(14.0))
                                            .text_color(rgb(palette().text_muted)),
                                    );
                                }
                                row
                            })
                            .on_click(move |_, _w, cx| {
                                view.update(cx, |this, cx| {
                                    this.thinking = t;
                                    cx.notify();
                                })
                                .ok();
                            }),
                        );
                    }
                    menu
                })
        };

        let mode_picker = {
            let cur = self.run_mode;
            let view = cx.entity().downgrade();
            Button::new("run-mode")
                .ghost()
                .icon(Icon::default().path(mode_icon_path(cur)))
                .label(cur.label())
                .dropdown_caret(true)
                .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _window, _cx| {
                    // 每项两行：名字 + 一句话。光看名字，
                    // 「自动编辑」和「完全访问」差在哪没人猜得出来。
                    let mut menu = menu.min_w(px(240.0));
                    for m in zex_core::RunMode::all() {
                        let view = view.clone();
                        let selected = m == cur;
                        menu = menu.item(
                            PopupMenuItem::element(move |_w, _c| {
                                let mut row = div()
                                    .flex()
                                    .items_start()
                                    .gap_3()
                                    .w_full()
                                    .child(
                                        Icon::default()
                                            .path(mode_icon_path(m))
                                            .text_size(px(18.0))
                                            .text_color(rgb(palette().text_muted)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .flex()
                                            .flex_col()
                                            .gap(px(2.0))
                                            .child(div().text_sm().child(m.label()))
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(palette().text_dim))
                                                    .child(m.description()),
                                            ),
                                    );
                                if selected {
                                    row = row.child(
                                        Icon::new(IconName::Check)
                                            .text_size(px(14.0))
                                            .text_color(rgb(palette().text_muted)),
                                    );
                                }
                                row
                            })
                            .on_click(move |_, _w, cx| {
                                view.update(cx, |this, cx| {
                                    this.run_mode = m;
                                    let sid =
                                        zex_core::SessionId::from(this.active_session.clone());
                                    let _ = this.store.set_session_mode(&sid, m);
                                    if let Some(item) = this
                                        .sessions
                                        .iter_mut()
                                        .find(|s| s.id == this.active_session)
                                    {
                                        item.mode = m;
                                    }
                                    this.push_mode_to_kernel(m, cx);
                                    cx.notify();
                                })
                                .ok();
                            }),
                        );
                    }
                    menu
                })
                .into_any_element()
        };

        // 团队入口：只在当前会话真的派过子智能体时出现。
        // 它是「查看」而不是「设置」，所以和模型/模式同一行摆着，
        // 但不带下拉箭头 —— 点开是名单，不是一个可选项。
        let team_entry = {
            let members: Vec<(String, String, String)> = self
                .visible_team()
                .iter()
                .map(|a| (a.id.clone(), a.status.clone(), a.description.clone()))
                .collect();
            if members.is_empty() {
                None
            } else {
                let running = members.iter().filter(|(_, s, _)| s == "执行中").count();
                let label = if running > 0 {
                    format!("团队 {} · {} 进行中", members.len(), running)
                } else {
                    format!("团队 {}", members.len())
                };
                let view = cx.entity().downgrade();
                Some(
                    Button::new("team-menu")
                        .ghost()
                        .icon(Icon::default().path("icons/users.svg"))
                        .label(label)
                        .dropdown_menu_with_anchor(Anchor::BottomLeft, move |menu, _w, _cx| {
                            let mut menu = menu.min_w(px(260.0));
                            for (id, status, desc) in members.iter() {
                                let view = view.clone();
                                let open_id = id.clone();
                                let (id, status, desc) = (id.clone(), status.clone(), desc.clone());
                                menu = menu.item(
                                    PopupMenuItem::element(move |_w, _c| {
                                        let (dot, dot_bg) = match status.as_str() {
                                            "执行中" => (palette().brand, palette().brand_soft),
                                            "已完成" => (palette().ok, palette().ok_soft),
                                            "失败" => (palette().danger, palette().danger_soft),
                                            _ => (palette().text_dim, palette().bg_hover),
                                        };
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap_2()
                                            .w_full()
                                            .child(div().size(px(6.0)).rounded_full().bg(rgb(dot)))
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .child(id.clone()),
                                            )
                                            .child(
                                                div()
                                                    .px_1p5()
                                                    .rounded_sm()
                                                    .bg(rgb(dot_bg))
                                                    .text_color(rgb(dot))
                                                    .text_xs()
                                                    .child(status.clone()),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w(px(0.0))
                                                    .text_xs()
                                                    .text_color(rgb(palette().text_muted))
                                                    .child(desc.clone()),
                                            )
                                    })
                                    .on_click(
                                        move |_, _w, cx| {
                                            let id = open_id.clone();
                                            view.update(cx, |this, cx| {
                                                this.open_subagent_panel(&id, cx)
                                            })
                                            .ok();
                                        },
                                    ),
                                );
                            }
                            menu
                        })
                        .into_any_element(),
                )
            }
        };

        // 选文件/图片：拖拽之外的第二条入口。
        // 拖拽对触控板和远程桌面都不友好，没有按钮等于没有这个功能。
        let attach_btn = Button::new("pick-attachments")
            .ghost()
            .icon(Icon::default().path("icons/paperclip.svg"))
            .tooltip("添加附件")
            .on_click(cx.listener(|_this, _: &ClickEvent, _w, cx| {
                let rx = cx.prompt_for_paths(gpui_kit::PathPromptOptions {
                    files: true,
                    directories: false,
                    multiple: true,
                    prompt: Some("选择要添加的文件".into()),
                });
                cx.spawn(async move |this, cx| {
                    match rx.await {
                        Ok(Ok(Some(paths))) => {
                            this.update(cx, |this, cx| this.add_attachments(&paths, cx))
                                .ok();
                        }
                        // 用户取消：什么都不做
                        Ok(Ok(None)) => {}
                        // Linux 上没有 xdg-desktop-portal 就会走到这里，
                        // 静默失败的话用户只会觉得「按钮是坏的」
                        Ok(Err(e)) => {
                            this.update(cx, |this, cx| {
                                this.status = format!("打开文件选择器失败：{e}");
                                cx.notify();
                            })
                            .ok();
                        }
                        Err(_) => {}
                    }
                })
                .detach();
            }))
            .into_any_element();

        let mut shell = div()
            .relative()
            .rounded(px(14.0))
            .border_1()
            .border_color(rgb(border))
            .bg(rgb(palette().bg_input));
        // 光晕带一点透明度：纯色外扩会像一块蓝色玻璃罩，压过框里的字
        if let Some(mut glow) = focus_glow {
            for s in glow.iter_mut() {
                s.color = s.color.alpha(0.18);
            }
            shell = shell.shadow(glow);
        }

        composer
            .child(
                shell
                    // 底部给按钮留出空间，文字不会钻到按钮底下
                    .pb(px(44.0))
                    .child(
                        div().px_4().pt_3().child(
                            Textarea::new(&self.input)
                                .appearance(false)
                                .bordered(false)
                                // 图片/文件粘贴统一走这里：键盘 Ctrl+V 与
                                // 右键菜单的 Paste 是两条路径，只有这个钩子
                                // 能同时覆盖（输入框自己只认文本）
                                .on_paste({
                                    let weak = cx.entity().downgrade();
                                    move |item, _window, cx| {
                                        weak.update(cx, |this, cx| this.take_paste(item, cx))
                                            .unwrap_or(false)
                                    }
                                })
                                .h(px(self.composer_height(cx))),
                        ),
                    )
                    // 按钮浮在右下角：它们属于这条消息的一部分，
                    // 摆在框外会让人以为是独立控件
                    .child(
                        div()
                            .absolute()
                            .right(px(10.0))
                            .bottom(px(8.0))
                            .flex()
                            .items_center()
                            .gap_2()
                            .children(team_entry)
                            .children(queued_badge)
                            .child(model_picker)
                            .child(voice_btn)
                            .children(stop_btn)
                            .child(send_btn),
                    )
                    // 左下角：模型切换。和右下角的发送键同处框内，
                    // 用户一眼能看出"模型 + 内容"是同一条消息的属性
                    .child(
                        div()
                            .absolute()
                            .left(px(10.0))
                            .bottom(px(8.0))
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(attach_btn)
                            .child(mode_picker)
                            .child(thinking_picker),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette().text_dim))
                            .child("Enter 发送 · Shift+Enter 换行 · @ 引文件 · / 命令"),
                    )
                    .child({
                        // 输入预估 + 已消耗，两件事分开显示
                        let typed = estimate_tokens(&self.input.read(cx).value());
                        let used = self.usage.input_tokens + self.usage.output_tokens;
                        let mut label = String::new();
                        if typed > 0 {
                            label.push_str(&format!("输入约 {typed} · "));
                        }
                        label.push_str(&format!(
                            "已用 {}",
                            if used >= 1000 {
                                format!("{:.1}k", used as f64 / 1000.0)
                            } else {
                                format!("{used}")
                            }
                        ));
                        div()
                            .text_xs()
                            .text_color(if typed > 2000 {
                                rgb(palette().danger)
                            } else {
                                rgb(palette().text_dim)
                            })
                            .child(label)
                    }),
            )
            .into_any_element()
    }

    /// 浮在右下角的完成提示。
    pub(crate) fn render_toasts(&self, cx: &mut Context<Self>) -> AnyElement {
        if self.toasts.is_empty() {
            return div().into_any_element();
        }
        // 贴右上角：右下角是输入框和发送键的地盘，浮在那儿会挡住要点的东西
        let mut col = div()
            .absolute()
            .right(px(20.0))
            .top(px(56.0))
            .flex()
            .flex_col()
            .items_end()
            .gap_2()
            .max_w(px(320.0));
        for t in &self.toasts {
            let accent = match t.kind {
                ToastKind::Done => palette().ok,
                ToastKind::Error => palette().danger,
            };
            let mut card = div()
                .px_3()
                .py_2()
                .rounded(px(8.0))
                .border_1()
                .border_color(rgb(accent))
                .bg(rgb(palette().bg_main))
                .shadow_lg()
                .text_sm()
                .text_color(rgb(palette().text))
                .child(t.text.clone());
            if let Some(sid) = &t.session {
                let sid = sid.clone();
                let id = t.id;
                card = card.cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _ev, _w, cx| {
                        let tx = this.cmd_tx.clone();
                        let _ = tx.try_send(UiCommand::SwitchSession {
                            session: zex_core::SessionId::from(sid.clone()),
                        });
                        this.settings = None;
                        this.mode = ViewMode::Chat;
                        // 点过就走，别让它继续挡着
                        this.toasts.retain(|t| t.id != id);
                        cx.notify();
                    }),
                );
            }
            col = col.child(card);
        }
        col.into_any_element()
    }

    pub(crate) fn render_approval(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(req) = &self.approval else {
            return div().into_any_element();
        };

        let mut actions = div().flex().items_center().gap_2();
        actions =
            actions.child(Button::new("approve").primary().label("批准").on_click(
                cx.listener(|this, _: &ClickEvent, _w, cx| this.respond(true, false, cx)),
            ));
        actions =
            actions.child(Button::new("reject").label("拒绝").on_click(
                cx.listener(|this, _: &ClickEvent, _w, cx| this.respond(false, false, cx)),
            ));
        if req.grantable {
            actions = actions.child(Button::new("always").label("批准并记住此类").on_click(
                cx.listener(|this, _: &ClickEvent, _w, cx| this.respond(true, true, cx)),
            ));
        }
        // 后面还压着几个？写出来，免得用户以为处理完就没事了
        let queued = self.pending_approvals.len();
        let actions = if queued == 0 {
            actions
        } else {
            actions.child(
                div()
                    .text_xs()
                    .text_color(rgb(palette().text_muted))
                    .child(format!("还有 {queued} 个排队")),
            )
        };

        div()
            .flex()
            .flex_col()
            .gap_3()
            .p_4()
            .rounded_lg()
            .bg(rgb(palette().brand_soft))
            .border_1()
            .border_color(rgb(palette().brand_border))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().text_lg().text_color(rgb(palette().brand)).child("⚠"))
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette().text))
                                    .child("需要确认"),
                            )
                            .child(pill(
                                format!("{} {}", req.risk.label(), "").trim().to_string(),
                                palette().brand_soft,
                                palette().brand,
                            )),
                    )
                    .child(actions),
            )
            .child(
                div()
                    .text_sm()
                    .text_color(rgb(palette().text_muted))
                    .child(req.summary.clone()),
            )
            // 模型自述这条命令要干什么。
            //
            // 标签必须写清楚是"模型说的"：它可能和下面的命令对不上，
            // 让用户以为这是系统的判断就危险了。判断依据永远是命令本身。
            .children(model_says(&req.arguments).map(|d| {
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette().text_dim))
                            .child("模型说它要做什么"),
                    )
                    .child(div().text_sm().text_color(rgb(palette().text)).child(d))
            }))
            .child(match preview_for(&req.tool, &req.arguments) {
                // shell 的命令直接给命令本身：审批时用户要看的是它，
                // 不是 `{"command":"…","description":"…"}` 这一坨
                Some(ToolPreview::Command { text, .. }) => div()
                    .p_3()
                    .rounded(px(8.0))
                    .bg(rgb(palette().bg_tool))
                    .text_sm()
                    .font_family(MONO)
                    .text_color(rgb(palette().text))
                    .child(text)
                    .into_any_element(),
                _ => div()
                    .p_3()
                    .rounded(px(8.0))
                    .bg(rgb(palette().bg_tool))
                    .text_sm()
                    .font_family(MONO)
                    .text_color(rgb(palette().text))
                    .child(compact_args(&req.arguments))
                    .into_any_element(),
            })
            .into_any_element()
    }
}
