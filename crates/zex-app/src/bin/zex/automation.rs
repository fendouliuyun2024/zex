//! 定时任务：自然语言 → 计划 → 调度。
//!
//! 解析用户的一句话、表单渲染、立即运行。
//!
//! 从 `zex.rs` 拆出来的（原来 1.7 万行全在一个文件里）。

#![allow(clippy::too_many_arguments)]

use super::*;

impl ChatView {
    /// 工作台：离开期间发生了什么。
    /// 自动任务页：列表 + 新建。
    pub(crate) fn render_automations(&self, cx: &mut Context<Self>) -> AnyElement {
        let enabled = self.automations.iter().filter(|a| a.enabled).count();
        let next = self
            .automations
            .iter()
            .filter(|a| a.enabled)
            .map(|a| a.next_run_at)
            .min();

        let mut col = div().flex().flex_col().gap_3().w_full().p_4().child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .text_size(px(21.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette().text))
                                .child("定时任务"),
                        )
                        .child(div().text_sm().text_color(rgb(palette().text_muted)).child(
                            if self.automations.is_empty() {
                                "让它在你不在的时候自己干活。".to_string()
                            } else {
                                let mut hint = format!("{enabled} 个启用");
                                if let Some(ts) = next {
                                    hint.push_str(&format!(" · 下次运行 {}", fmt_ts(ts)));
                                }
                                hint
                            },
                        )),
                )
                .child(div().flex_1())
                .child(
                    Button::new("automation-new")
                        .primary()
                        .label("＋ 新建")
                        .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.begin_automation_draft(window, cx);
                        })),
                ),
        );

        // 列表
        if self.automations.is_empty() {
            col = col.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .p_5()
                    .rounded(px(12.0))
                    .border_1()
                    .border_color(rgb(palette().border_soft))
                    .bg(rgb(palette().bg_tool))
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(palette().text_muted))
                            .child("还没有定时任务。"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette().text_dim))
                            .child("建一个之后，到点它自己会跑，你回来在「工作台」就能看到结果。"),
                    ),
            );
        } else {
            for a in self.automations.clone() {
                col = col.child(self.render_automation_card(a, cx));
            }
        }

        // 左：任务列表。宽度固定——任务名很短，给它一大片空地没有意义，
        // 而右侧的消息流需要尽可能宽。
        let left = div()
            .id("automations-scroll")
            .flex()
            .flex_col()
            .flex_shrink_0()
            .w(px(360.0))
            .h_full()
            .overflow_y_scroll()
            .border_r_1()
            .border_color(rgb(palette().border_soft))
            .child(col);

        div()
            .flex()
            .flex_row()
            .flex_1()
            .min_h(px(0.0))
            .w_full()
            .child(left)
            .child(self.render_automation_stream(cx))
            .into_any_element()
    }

    /// 右栏：选中任务最近一次运行的消息流。
    ///
    /// 自动任务的会话不进侧栏（那边是"我在跟它聊"的地方），
    /// 它们的过程只有这里能看——所以这一栏不是装饰，是唯一的出口。
    /// 新建 / 编辑表单。
    ///
    /// 它放在右栏：输入框、权限清单、计划预览都在这里，
    /// 塞进 340px 的左栏会被挤成一列碎字。
    pub(crate) fn render_automation_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let Some(draft) = &self.automation_draft else {
            return div().into_any_element();
        };
        let kind = self.auto_kind;
        let kind_btn = |k: AutoKind, label: &str, cx: &mut Context<Self>| {
            let mut b = Button::new(ElementId::Name(format!("auto-kind-{label}").into()))
                .compact()
                .label(label);
            b = if kind == k { b.primary() } else { b };
            b.on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                this.auto_kind = k;
                cx.notify();
            }))
        };

        let mut form =
            div()
                .flex()
                .flex_col()
                .gap_3()
                .p_5()
                .rounded(px(12.0))
                .border_1()
                .border_color(rgb(palette().border))
                .bg(rgb(palette().bg_tool))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette().text))
                        .child(
                            if self
                                .automation_draft
                                .as_ref()
                                .is_some_and(|d| !d.id.is_empty())
                            {
                                "编辑定时任务"
                            } else {
                                "新建定时任务"
                            },
                        ),
                )
                // 自然语言：说一句，下面自动填好。填完仍然可以手动改 ——
                // 模型的理解不一定对，用户要能纠正而不是重来
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(label_text("用一句话说清楚"))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(div().flex_1().child(Input::new(&self.auto_nl)))
                                .child({
                                    let mut b =
                                        Button::new("auto-parse").label(if self.auto_parsing {
                                            "解析中…"
                                        } else {
                                            "解析"
                                        });
                                    if !self.auto_parsing {
                                        b = b.primary();
                                    }
                                    b.on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.parse_automation_nl(window, cx);
                                    }))
                                }),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(palette().text_dim))
                                .child("解析会调用一次模型；解析完下面每一项都还能改。"),
                        ),
                )
                .child(div().h(px(1.0)).w_full().bg(rgb(palette().border_soft)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(label_text("名字"))
                        .child(Input::new(&self.auto_name)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(label_text("要它做什么"))
                        .child(Input::new(&self.auto_prompt)),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(label_text("什么时候"))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(kind_btn(AutoKind::Daily, "每天", cx))
                                .child(kind_btn(AutoKind::Hours, "每隔几小时", cx))
                                .child(if kind == AutoKind::Daily {
                                    div()
                                        .w(px(110.0))
                                        .child(Input::new(&self.auto_time))
                                        .into_any_element()
                                } else {
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div().w(px(70.0)).child(Input::new(&self.auto_hours)),
                                        )
                                        .child(
                                            div()
                                                .text_sm()
                                                .text_color(rgb(palette().text_muted))
                                                .child("小时（整点）"),
                                        )
                                        .into_any_element()
                                }),
                        )
                        .child(div().text_xs().text_color(rgb(palette().text_dim)).child(
                            match kind {
                                AutoKind::Daily => "24 小时制，例如 09:00".to_string(),
                                AutoKind::Hours => {
                                    "按整点对齐：填 2 就是 0、2、4…22 点".to_string()
                                }
                            },
                        )),
                )
                .child(self.render_scope_picker(cx))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(div().flex_1())
                        .child(Button::new("automation-cancel").label("取消").on_click(
                            cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.automation_draft = None;
                                cx.notify();
                            }),
                        ))
                        .child(
                            Button::new("automation-save")
                                .primary()
                                .label("保存")
                                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                    this.save_automation(window, cx);
                                })),
                        ),
                );

        // 计划预览：让用户在保存前就看到"下一次什么时候跑"
        if let Some(s) = schedule_from_form(
            kind,
            self.auto_time.read(cx).value().as_ref(),
            self.auto_hours.read(cx).value().as_ref(),
        ) {
            if let Some(next) = s.next_fire(chrono::Local::now()) {
                form = form.child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().brand))
                        .child(format!(
                            "{} · 下一次 {}",
                            s.describe(),
                            next.format("%m-%d %H:%M")
                        )),
                );
            }
        }

        let _ = draft;
        form.into_any_element()
    }

    pub(crate) fn render_automation_stream(&self, cx: &mut Context<Self>) -> AnyElement {
        // 表单盖住右栏：正在填的时候，右边的"看记录"是次要的
        if self.automation_draft.is_some() {
            return div()
                .id("automation-form-scroll")
                .flex_1()
                .min_h(px(0.0))
                .min_w(px(0.0))
                .overflow_y_scroll()
                .child(
                    div()
                        .w_full()
                        .max_w(px(720.0))
                        .p_6()
                        .child(self.render_automation_form(cx)),
                )
                .into_any_element();
        }

        let mut body = div().flex().flex_col().gap_4().w_full().p_6();

        let Some(id) = self.automation_selected.clone() else {
            return div()
                .flex_1()
                .min_h(px(0.0))
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap_2()
                .px_8()
                .child(div().text_sm().text_color(rgb(palette().text_muted)).child(
                    if self.automations.is_empty() {
                        "建一个任务，它到点自己会跑。"
                    } else {
                        "左边选一个任务，看它每次跑的时候说了什么。"
                    },
                ))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().text_dim))
                        .child("运行过程的会话不会混进左边的会话列表。"),
                )
                .into_any_element();
        };

        let task = self.automations.iter().find(|a| a.id == id).cloned();
        let Some(task) = task else {
            return div().flex_1().into_any_element();
        };

        body = body.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .text_size(px(16.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette().text))
                                .child(task.name.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(palette().text_dim))
                                .child(task.schedule.describe()),
                        ),
                )
                .child(div().text_xs().text_color(rgb(palette().text_muted)).child(
                    match (&task.last_status, task.last_run_at) {
                        (Some(st), Some(ts)) => format!("上次运行 {} · {st}", fmt_ts(ts)),
                        (Some(st), None) => st.clone(),
                        _ => "还没跑过".to_string(),
                    },
                )),
        );

        if self.automation_msgs.is_empty() {
            body = body.child(
                div()
                    .p_4()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(rgb(palette().border_soft))
                    .bg(rgb(palette().bg_tool))
                    .text_sm()
                    .text_color(rgb(palette().text_muted))
                    .child(if task.session_id.is_some() {
                        "这次运行没有留下消息。"
                    } else {
                        "这个任务还没跑过。到点之后，它做了什么会出现在这里。"
                    }),
            );
        } else {
            // 索引错开主对话和子智能体卡片：折叠状态按索引当 key，
            // 撞上了就会出现"点开这个，那个也开了"。
            for (i, m) in self.automation_msgs.iter().enumerate() {
                body = body.child(self.render_message(m, i + 20_000, 1.0, cx));
            }
        }

        div()
            .id("automation-stream")
            .flex_1()
            .min_h(px(0.0))
            .min_w(px(0.0))
            .overflow_y_scroll()
            .child(body)
            .into_any_element()
    }

    /// 一张自动任务卡片。
    pub(crate) fn render_automation_card(
        &self,
        a: zex_store::automations::Automation,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let id = a.id.clone();
        let id_for_toggle = id.clone();
        let id_for_edit = id.clone();
        let id_for_run = id.clone();
        let id_for_delete = id.clone();
        let enabled = a.enabled;

        let status = match a.last_status.as_deref() {
            Some("ok") => ("上次成功", palette().ok),
            Some("failed") => ("上次失败", palette().danger),
            Some("skipped") => ("上次跳过（还在跑）", palette().text_dim),
            Some("dispatched") => ("已派发", palette().brand),
            _ => ("还没跑过", palette().text_dim),
        };
        // 选中的那张用品牌色描边：右侧是它，得能一眼对上是哪张。
        let selected = self.automation_selected.as_deref() == Some(a.id.as_str());
        let id_for_view = id.clone();

        div()
            .flex()
            .flex_col()
            .gap_2()
            .p_4()
            .rounded(px(12.0))
            .border_1()
            .border_color(rgb(if selected {
                palette().brand
            } else {
                palette().border_soft
            }))
            .bg(rgb(palette().bg_tool))
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(180.0))
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(if enabled {
                                        palette().text
                                    } else {
                                        palette().text_muted
                                    }))
                                    .child(a.name.clone()),
                            )
                            .child(div().text_xs().text_color(rgb(palette().text_muted)).child(
                                format!(
                                    "{} · 下次 {}",
                                    a.schedule.describe(),
                                    fmt_ts(a.next_run_at)
                                ),
                            )),
                    )
                    .child(div().text_xs().text_color(rgb(status.1)).child(status.0))
                    .child(
                        Button::new(ElementId::Name(format!("auto-view-{id}").into()))
                            .compact()
                            .label("记录")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                this.select_automation(id_for_view.clone(), cx);
                            })),
                    )
                    .child(
                        Button::new(ElementId::Name(format!("auto-run-{id}").into()))
                            .compact()
                            .label("立即运行")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                let Some(a) = this
                                    .automations
                                    .iter()
                                    .find(|a| a.id == id_for_run)
                                    .cloned()
                                else {
                                    return;
                                };
                                this.run_automation_now(a, cx);
                            })),
                    )
                    .child(
                        Button::new(ElementId::Name(format!("auto-edit-{id}").into()))
                            .compact()
                            .label("编辑")
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                let Some(a) = this
                                    .automations
                                    .iter()
                                    .find(|a| a.id == id_for_edit)
                                    .cloned()
                                else {
                                    return;
                                };
                                this.edit_automation(a, window, cx);
                            })),
                    )
                    .child(
                        Button::new(ElementId::Name(format!("auto-toggle-{id}").into()))
                            .compact()
                            .label(if enabled { "停用" } else { "启用" })
                            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                let next = !this
                                    .automations
                                    .iter()
                                    .find(|a| a.id == id_for_toggle)
                                    .map(|a| a.enabled)
                                    .unwrap_or(false);
                                let _ = this.store.set_automation_enabled(&id_for_toggle, next);
                                this.reload_automations(cx);
                            })),
                    )
                    .child(
                        Button::new(ElementId::Name(format!("auto-del-{id}").into()))
                            .ghost()
                            .compact()
                            .label("删除")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                let _ = this.store.delete_automation(&id_for_delete);
                                this.reload_automations(cx);
                                this.status = "已删除定时任务".into();
                            })),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(palette().text_dim))
                    .truncate()
                    .child(a.prompt.clone()),
            )
            .into_any_element()
    }

    /// 权限勾选区。
    ///
    /// **默认一项都不勾**，并且明说"不勾 = 只能看"。用户在没想清楚时
    /// 会保持默认，这个默认必须是安全的那一侧。
    ///
    /// 勾选项只来自模型的建议 —— 让用户在这里手写路径需要另一个输入框，
    /// 而"照着建议打勾"已经能覆盖绝大多数场景。
    pub(crate) fn render_scope_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let suggested = self.auto_suggested.clone();
        let picked = self.auto_scope.clone();

        /// 勾一下要改哪一项。
        ///
        /// 用枚举而不是闭包：闭包要带 `&mut Self` 和 `&mut Context`，
        /// 类型长到触发 clippy 的 type_complexity，而它的内容其实只有
        /// "改哪一项"这一件事。
        enum Pick {
            Write(String),
            Shell(String),
            Network,
        }

        // 一个可点的勾选项
        let checkbox =
            |id: String, text: String, hint: Option<String>, checked: bool, pick: Pick| {
                let mut row = div()
                    .id(ElementId::Name(id.into()))
                    .flex()
                    .items_center()
                    .gap_2()
                    .cursor_pointer()
                    .child(
                        div()
                            .size(px(16.0))
                            .rounded(px(4.0))
                            .border_1()
                            .border_color(rgb(if checked {
                                palette().brand
                            } else {
                                palette().border
                            }))
                            .bg(rgb(if checked {
                                palette().brand
                            } else {
                                palette().bg_main
                            }))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(if checked {
                                Icon::new(IconName::Check)
                                    .text_size(px(11.0))
                                    .text_color(rgb(palette().on_brand))
                                    .into_any_element()
                            } else {
                                div().into_any_element()
                            }),
                    )
                    .child(div().text_sm().text_color(rgb(palette().text)).child(text));
                if let Some(h) = hint {
                    row = row.child(div().text_xs().text_color(rgb(palette().text_dim)).child(h));
                }
                row.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _w, cx| {
                        match &pick {
                            Pick::Write(p) => {
                                if let Some(pos) = this.auto_scope.write.iter().position(|x| x == p)
                                {
                                    this.auto_scope.write.remove(pos);
                                } else {
                                    this.auto_scope.write.push(p.clone());
                                }
                            }
                            Pick::Shell(p) => {
                                if let Some(pos) = this.auto_scope.shell.iter().position(|x| x == p)
                                {
                                    this.auto_scope.shell.remove(pos);
                                } else {
                                    this.auto_scope.shell.push(p.clone());
                                }
                            }
                            Pick::Network => {
                                this.auto_scope.network = !this.auto_scope.network;
                            }
                        }
                        cx.notify();
                    }),
                )
            };

        let mut col = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(label_text("允许它做什么"));

        // 已勾选的项排在最前面，用户一眼看到"现在给了什么"
        for (i, path) in picked.write.iter().enumerate() {
            col = col.child(checkbox(
                format!("scope-write-on-{i}"),
                format!("写 {path}"),
                None,
                true,
                Pick::Write(path.clone()),
            ));
        }
        for (i, prog) in picked.shell.iter().enumerate() {
            col = col.child(checkbox(
                format!("scope-shell-on-{i}"),
                format!("运行 {prog}"),
                None,
                true,
                Pick::Shell(prog.clone()),
            ));
        }
        if picked.network {
            col = col.child(checkbox(
                "scope-network-on".into(),
                "访问网络".into(),
                None,
                true,
                Pick::Network,
            ));
        }

        // 模型建议但还没勾的
        for (i, path) in suggested
            .write
            .iter()
            .filter(|p| !picked.write.contains(p))
            .enumerate()
        {
            col = col.child(checkbox(
                format!("scope-write-sug-{i}"),
                format!("写 {path}"),
                Some("模型建议".into()),
                false,
                Pick::Write(path.clone()),
            ));
        }
        for (i, prog) in suggested
            .shell
            .iter()
            .filter(|p| !picked.shell.contains(p))
            .enumerate()
        {
            col = col.child(checkbox(
                format!("scope-shell-sug-{i}"),
                format!("运行 {prog}"),
                Some("模型建议".into()),
                false,
                Pick::Shell(prog.clone()),
            ));
        }
        if suggested.network && !picked.network {
            col = col.child(checkbox(
                "scope-network-sug".into(),
                "访问网络".into(),
                Some("模型建议".into()),
                false,
                Pick::Network,
            ));
        }

        // 手工添加：不用自然语言解析也能给权限。
        //
        // 之前这里只在"模型建议了点什么"时才出现，手填的任务永远加不上
        // 权限 —— 等于这条路只对解析出来的任务开放
        let add =
            |label: &'static str, id: &'static str, as_write: bool, cx: &mut Context<Self>| {
                Button::new(id).compact().label(label).on_click(cx.listener(
                    move |this, _: &ClickEvent, window, cx| {
                        let raw = this.auto_scope_input.read(cx).value().trim().to_string();
                        if raw.is_empty() {
                            return;
                        }
                        if as_write {
                            if !this.auto_scope.write.contains(&raw) {
                                this.auto_scope.write.push(raw);
                            }
                        } else if !this.auto_scope.shell.contains(&raw) {
                            this.auto_scope.shell.push(raw);
                        }
                        this.auto_scope_input
                            .update(cx, |st, cx| st.set_value("", window, cx));
                        cx.notify();
                    },
                ))
            };

        col = col
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.auto_scope_input)))
                    .child(add("＋ 允许写这个路径", "scope-add-write", true, cx))
                    .child(add("＋ 允许运行这个命令", "scope-add-shell", false, cx)),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(palette().text_dim))
                    .child("路径支持 glob（~/Downloads/**）；命令只填程序名，不带参数。"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(if self.auto_scope.is_empty() {
                        rgb(palette().text_muted)
                    } else {
                        rgb(palette().brand)
                    })
                    .child(if self.auto_scope.is_empty() {
                        "一项都没勾 = 只能看，不能改。"
                    } else {
                        "只在这个范围内放行，超出的照旧拒绝。"
                    }),
            );

        col.into_any_element()
    }

    /// 把自然语言丢给模型解析，然后填进表单。
    ///
    /// 请求走内核（它有自己的 tokio 运行时），结果经事件通道绕回来 ——
    /// UI 的 executor 不是 tokio，在这里直接 `reqwest` 会 panic。
    pub(crate) fn parse_automation_nl(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let input = self.auto_nl.read(cx).value().trim().to_string();
        if input.is_empty() {
            self.status = "先说一下你想让它做什么".into();
            cx.notify();
            return;
        }
        self.auto_parsing = true;
        cx.notify();

        let tx = self.cmd_tx.clone();
        cx.spawn(async move |_this, _cx| {
            let _ = tx.send(UiCommand::ParseAutomation { input }).await;
        })
        .detach();
    }

    /// 把解析出来的计划填进表单。
    ///
    /// 权限**一律从零开始**：模型建议只是显示，勾选状态必须由用户建立。
    /// 这条不是体验选择 —— 让模型给自己发授权，等于自动任务的安全模型
    /// 从根上就不成立。
    pub(crate) fn apply_plan(
        &mut self,
        plan: zex_schedule::planner::Plan,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.auto_name
            .update(cx, |st, cx| st.set_value(plan.name, window, cx));
        self.auto_prompt
            .update(cx, |st, cx| st.set_value(plan.prompt, window, cx));
        match &plan.schedule {
            zex_store::automations::Schedule::Daily { hour, minute } => {
                self.auto_kind = AutoKind::Daily;
                self.auto_time.update(cx, |st, cx| {
                    st.set_value(format!("{hour:02}:{minute:02}"), window, cx)
                });
            }
            zex_store::automations::Schedule::EveryHours { hours } => {
                self.auto_kind = AutoKind::Hours;
                self.auto_hours
                    .update(cx, |st, cx| st.set_value(hours.to_string(), window, cx));
            }
            // 每周哪几天界面上还没做，退化成每天同一时刻
            zex_store::automations::Schedule::Weekly { hour, minute, .. } => {
                self.auto_kind = AutoKind::Daily;
                self.auto_time.update(cx, |st, cx| {
                    st.set_value(format!("{hour:02}:{minute:02}"), window, cx)
                });
            }
        }
        self.auto_suggested = plan.suggested_scope;
        self.auto_scope = zex_core::scope::AutoScope::default();
        self.status = "解析完成。下面几项确认一下再保存。".into();
        cx.notify();
    }

    /// 立刻跑一次，不等下一个点。
    ///
    /// **不推进 `next_run_at`**：用户点的是"现在跑一下"，不是"跳过这次"。
    /// 原定计划该什么时候跑还什么时候跑。
    pub(crate) fn run_automation_now(
        &mut self,
        a: zex_store::automations::Automation,
        cx: &mut Context<Self>,
    ) {
        let Some(session) = a.session_id.clone() else {
            self.status = "这个任务没有绑定会话，跑不了".into();
            cx.notify();
            return;
        };
        // 和调度循环同一条规则：上一次还没跑完就不叠上去。
        // 手动点也一样 —— 跑的是同一件事，堆起来只会得到重复执行
        match self.store.session_has_pending(&session) {
            Ok(true) => {
                self.status = "上一次还在跑，等它结束".into();
                cx.notify();
                return;
            }
            Ok(false) => {}
            Err(e) => {
                self.status = format!("检查会话状态失败：{e}");
                cx.notify();
                return;
            }
        }

        let Some(cmd) = zex_schedule::scheduler::command_for(&a) else {
            self.status = "这个任务缺少必要信息，跑不了".into();
            cx.notify();
            return;
        };
        // try_send 而不是 send：UI 线程不能为了一条命令去 await
        if self.cmd_tx.try_send(cmd).is_err() {
            self.status = "内核正忙，稍后再试".into();
            cx.notify();
            return;
        }

        // 记一笔"跑过了"，但 next_run_at 原样传回去 —— 计划不变
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let _ = self
            .store
            .finish_automation(&a.id, "manual", now, a.next_run_at);
        self.status = format!("已开始执行「{}」，去工作台看进度", a.name);
        self.reload_automations(cx);
    }

    /// 打开编辑：把已有任务填进表单。
    ///
    /// 和新建的区别只有一处 —— `draft.id` 非空，保存时走 update 而不是
    /// insert。其余字段都从任务本身来，用户看到的就是它现在的样子。
    pub(crate) fn edit_automation(
        &mut self,
        a: zex_store::automations::Automation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use zex_store::automations::Schedule;

        self.auto_name
            .update(cx, |st, cx| st.set_value(a.name.clone(), window, cx));
        self.auto_prompt
            .update(cx, |st, cx| st.set_value(a.prompt.clone(), window, cx));
        match &a.schedule {
            Schedule::Daily { hour, minute } => {
                self.auto_kind = AutoKind::Daily;
                self.auto_time.update(cx, |st, cx| {
                    st.set_value(format!("{hour:02}:{minute:02}"), window, cx)
                });
            }
            Schedule::EveryHours { hours } => {
                self.auto_kind = AutoKind::Hours;
                self.auto_hours
                    .update(cx, |st, cx| st.set_value(hours.to_string(), window, cx));
            }
            Schedule::Weekly { hour, minute, .. } => {
                // 界面上还没有"每周哪几天"，只能退化成每天同一时刻。
                // 保存时会被改成 Daily —— 这一点在状态栏里说明
                self.auto_kind = AutoKind::Daily;
                self.auto_time.update(cx, |st, cx| {
                    st.set_value(format!("{hour:02}:{minute:02}"), window, cx)
                });
                self.status = "界面还不支持「每周」：保存后会变成每天同一时刻".into();
            }
        }

        // 已有的范围回填成勾选状态；建议保持原样（它记录的是当初模型说
        // 什么，不该被编辑动作覆盖）
        self.auto_scope = a
            .scope
            .as_deref()
            .map(zex_core::scope::AutoScope::from_json)
            .unwrap_or_default();
        self.auto_suggested = a
            .suggested_scope
            .as_deref()
            .map(zex_core::scope::AutoScope::from_json)
            .unwrap_or_default();

        // 自然语言框清空：那是一次性的输入方式，编辑时留着只会让人
        // 以为"再点一次解析"能接着改
        self.auto_nl
            .update(cx, |st, cx| st.set_value("", window, cx));
        self.auto_scope_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        self.auto_parsing = false;
        self.automation_draft = Some(a);
        cx.notify();
    }

    /// 从库里重读自动任务列表。
    pub(crate) fn reload_automations(&mut self, cx: &mut Context<Self>) {
        match self.store.list_automations() {
            Ok(list) => self.automations = list,
            Err(e) => self.status = format!("读取定时任务失败：{e}"),
        }
        // 列表变了，右侧可能还挂着一个已经删掉的任务；顺带把它的消息重读一遍，
        // 这样刚跑完一次回来就能看到新的过程。
        let still_there = self
            .automation_selected
            .as_ref()
            .map(|id| self.automations.iter().any(|a| &a.id == id))
            .unwrap_or(false);
        if still_there {
            self.reload_automation_msgs(cx);
        } else {
            // 刚进页面、或者选中的那个被删了：默认落到第一个任务上。
            // 右栏空着只是一句提示，等于要用户多按一次才看到东西。
            self.automation_selected = self.automations.first().map(|a| a.id.clone());
            self.reload_automation_msgs(cx);
        }
        cx.notify();
    }

    /// 选中一个任务，把它最近一次运行的会话读出来。
    pub(crate) fn select_automation(&mut self, id: String, cx: &mut Context<Self>) {
        self.automation_selected = Some(id);
        self.reload_automation_msgs(cx);
    }

    /// 重读选中任务的运行记录。
    pub(crate) fn reload_automation_msgs(&mut self, cx: &mut Context<Self>) {
        self.automation_msgs.clear();
        let Some(id) = self.automation_selected.clone() else {
            cx.notify();
            return;
        };
        let session_id = self
            .automations
            .iter()
            .find(|a| a.id == id)
            .and_then(|a| a.session_id.clone());
        let Some(sid) = session_id else {
            cx.notify();
            return;
        };
        match self.store.load_messages(&zex_core::SessionId::new(sid)) {
            Ok(rows) => {
                let raw: Vec<zex_core::Message> = rows.into_iter().map(|m| m.message).collect();
                self.automation_msgs = history_to_items(&raw);
            }
            Err(e) => self.status = format!("读取运行记录失败：{e}"),
        }
        // 自动任务页的消息流走的是 automation_msgs，和主对话不是同一个列表
        for src in collect_image_sources(&self.automation_msgs) {
            self.ensure_image(&src, cx);
        }
        cx.notify();
    }

    /// 打开新建表单，清空上一次的输入。
    pub(crate) fn begin_automation_draft(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use zex_store::automations::{Automation, OnMissed, Profile, Schedule};
        for input in [&self.auto_name, &self.auto_prompt, &self.auto_time] {
            input.update(cx, |st, cx| st.set_value("", window, cx));
        }
        self.auto_hours
            .update(cx, |st, cx| st.set_value("2", window, cx));
        self.auto_time
            .update(cx, |st, cx| st.set_value("09:00", window, cx));
        // 草稿只用来标记"表单开着"，真正的字段在输入框里
        self.auto_suggested = zex_core::scope::AutoScope::default();
        self.auto_scope = zex_core::scope::AutoScope::default();
        self.auto_parsing = false;
        self.auto_nl
            .update(cx, |st, cx| st.set_value("", window, cx));
        self.auto_scope_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        self.automation_draft = Some(Automation {
            id: String::new(),
            name: String::new(),
            raw_input: None,
            schedule: Schedule::Daily { hour: 9, minute: 0 },
            prompt: String::new(),
            session_id: None,
            model: None,
            profile: Profile::ReadOnly,
            scope: None,
            suggested_scope: None,
            on_missed: OnMissed::Skip,
            enabled: true,
            last_run_at: None,
            next_run_at: 0,
            last_status: None,
            created_at: 0,
        });
        cx.notify();
    }

    /// 保存新建的自动任务。
    pub(crate) fn save_automation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use zex_store::automations::{Automation, OnMissed, Profile};

        let name = self.auto_name.read(cx).value().trim().to_string();
        let prompt = self.auto_prompt.read(cx).value().trim().to_string();
        if name.is_empty() || prompt.is_empty() {
            self.status = "名字和任务内容都要填".into();
            cx.notify();
            return;
        }
        let Some(schedule) = schedule_from_form(
            self.auto_kind,
            self.auto_time.read(cx).value().as_ref(),
            self.auto_hours.read(cx).value().as_ref(),
        ) else {
            self.status = match self.auto_kind {
                AutoKind::Daily => "时刻写得不对，要 HH:MM（例如 09:00）".to_string(),
                AutoKind::Hours => "间隔要填 1 到 24 之间的整数".to_string(),
            };
            cx.notify();
            return;
        };
        let Some(next_at) = schedule.next_fire(chrono::Local::now()) else {
            self.status = "这个计划算不出下一次运行时间，换一个".into();
            cx.notify();
            return;
        };

        // 编辑已有任务：保留它的会话、创建时间和历史。
        //
        // 不复用下面那段"新建会话"的逻辑 —— 换个名字就换一个会话，
        // 用户之前那几十次执行记录就全散在旧会话里找不着了。
        let editing_id = self
            .automation_draft
            .as_ref()
            .map(|d| d.id.clone())
            .filter(|id| !id.is_empty());

        if let Some(id) = editing_id {
            let Some(mut a) = self.automations.iter().find(|x| x.id == id).cloned() else {
                self.status = "这个定时任务已经不在了".into();
                cx.notify();
                return;
            };
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0);
            a.name = name;
            a.prompt = prompt;
            a.schedule = schedule;
            // 节奏可能变了，下次时间必须按新节奏重算 —— 沿用旧的会让
            // 用户改完"每天 9 点"却等到明天才生效
            a.next_run_at = next_at.timestamp();
            a.profile = if self.auto_scope.is_empty() {
                Profile::ReadOnly
            } else {
                Profile::Scoped
            };
            a.scope = if self.auto_scope.is_empty() {
                None
            } else {
                Some(self.auto_scope.to_json())
            };
            // 建议只在有解析结果时更新；纯手改的编辑不该把原来的建议抹掉
            if !self.auto_suggested.is_empty() {
                a.suggested_scope = Some(self.auto_suggested.to_json());
            }
            let _ = now;

            return match self.store.update_automation(&a) {
                Ok(()) => {
                    self.status = "定时任务已更新".into();
                    self.automation_draft = None;
                    self.auto_suggested = zex_core::scope::AutoScope::default();
                    self.auto_scope = zex_core::scope::AutoScope::default();
                    self.reload_automations(cx);
                }
                Err(e) => {
                    self.status = format!("保存失败：{e}");
                    cx.notify();
                }
            };
        }

        // 每个自动任务配一个专属会话：历史连续，用户能翻回去看它每次干了什么。
        // 不复用当前会话 —— 那会把用户正在聊的东西和自动执行的流水混在一起
        let session = match self.store.create_session(&name, &self.model, &self.cwd) {
            Ok(s) => s,
            Err(e) => {
                self.status = format!("建会话失败：{e}");
                cx.notify();
                return;
            }
        };

        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let a = Automation {
            id: format!("auto-{}", now),
            name,
            raw_input: None,
            schedule,
            prompt,
            session_id: Some(session.id.as_str().to_string()),
            model: None,
            // 用户一项都没勾就是只读 —— 这个判断只有一处，别在派发时再猜
            profile: if self.auto_scope.is_empty() {
                Profile::ReadOnly
            } else {
                Profile::Scoped
            },
            scope: if self.auto_scope.is_empty() {
                None
            } else {
                Some(self.auto_scope.to_json())
            },
            suggested_scope: if self.auto_suggested.is_empty() {
                None
            } else {
                Some(self.auto_suggested.to_json())
            },
            on_missed: OnMissed::Skip,
            enabled: true,
            last_run_at: None,
            next_run_at: next_at.timestamp(),
            last_status: None,
            created_at: now,
        };

        match self.store.create_automation(&a) {
            Ok(()) => {
                self.status = "定时任务已创建".into();
                self.automation_draft = None;
                self.auto_suggested = zex_core::scope::AutoScope::default();
                self.auto_scope = zex_core::scope::AutoScope::default();
                // 让用户直接看到列表
                let _ = window;
                self.reload_automations(cx);
            }
            Err(e) => {
                self.status = format!("保存失败：{e}");
                cx.notify();
            }
        }
    }
}
