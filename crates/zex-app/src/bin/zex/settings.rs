//! 设置面板。
//!
//! 模型、外观、人格、MCP、扩展、关于。
//!
//! 从 `zex.rs` 拆出来的（原来 1.7 万行全在一个文件里）。

#![allow(clippy::too_many_arguments)]

use super::*;

impl ChatView {
    /// 设置页：左侧分区导航，右侧内容。
    pub(crate) fn render_settings(&self, tab: SettingsTab, cx: &mut Context<Self>) -> AnyElement {
        let items: [(SettingsTab, &str, &str); 9] = [
            (SettingsTab::Model, "模型", "provider 与默认模型"),
            (SettingsTab::Persona, "人格", "语气、称呼与你的介绍"),
            (SettingsTab::Session, "会话", "当前会话的预设"),
            (SettingsTab::Appearance, "外观", "明暗与配色"),
            (SettingsTab::Skill, "技能", "可复用的能力包"),
            (SettingsTab::Mcp, "MCP", "外部工具服务"),
            (SettingsTab::Extension, "应用", "自己写的小应用"),
            (SettingsTab::Im, "连接", "飞书等聊天平台"),
            (SettingsTab::About, "关于", "版本与路径"),
        ];

        let mut nav = div()
            .w(px(200.0))
            .flex_none()
            .h_full()
            .flex()
            .flex_col()
            .gap_1()
            .p_3()
            .border_r_1()
            .border_color(rgb(palette().border_soft));

        for (t, label, hint) in items {
            let active = t == tab;
            let mut row = div()
                .flex()
                .flex_col()
                .gap_0p5()
                .px_3()
                .py_2()
                .rounded(px(8.0))
                .cursor_pointer()
                .hover(|s| s.bg(rgb(palette().bg_hover)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        this.settings = Some(t);
                        // 模型页要用 models.dev 目录：换到这里才开始拉，
                        // 不跟着启动走 —— 绝大多数会话用不上它
                        if t == SettingsTab::Model {
                            this.ensure_catalog(cx);
                        }
                        // 会话页：填当前会话的预设，空说明还没设过
                        if t == SettingsTab::Session {
                            let text = this
                                .store
                                .get_session(&zex_core::SessionId::new(this.active_session.clone()))
                                .ok()
                                .flatten()
                                .map(|s| s.instructions)
                                .unwrap_or_default();
                            this.session_brief_input
                                .update(cx, |st, cx| st.set_value(text, window, cx));
                        }
                        // 人格页用已存的值填一遍：空框会让人以为"存丢了"
                        if t == SettingsTab::Persona {
                            // 模型可能刚用 update_user_profile 改过磁盘上的画像，
                            // 而 this.config 是启动时的内存副本 —— 不重读就会显示
                            // 旧值，用户会以为"根本没记住"。这里以磁盘为准。
                            if let Some(on_disk) = zex_app::read_file_config() {
                                if on_disk.user_profile.is_some() {
                                    this.config.user_profile = on_disk.user_profile;
                                }
                                if on_disk.persona.is_some() {
                                    this.config.persona = on_disk.persona;
                                }
                            }
                            let saved = this.config.persona.clone().unwrap_or_default();
                            this.persona_name
                                .update(cx, |st, cx| st.set_value(saved.name.clone(), window, cx));
                            this.persona_instruction.update(cx, |st, cx| {
                                st.set_value(saved.instruction.clone(), window, cx)
                            });
                            let profile = this.config.user_profile.clone().unwrap_or_default();
                            this.user_profile_input
                                .update(cx, |st, cx| st.set_value(profile, window, cx));
                        }
                        // 扩展页每次进来重扫：模型可能刚用 ext_install 装了一个
                        if t == SettingsTab::Extension {
                            this.extensions = zex_extension::scan_default();
                        }
                        cx.notify();
                    }),
                );
            if active {
                row = row.bg(rgb(palette().bg_hover));
            }
            nav = nav.child(
                row.child(
                    div()
                        .text_sm()
                        .text_color(rgb(if active {
                            palette().text
                        } else {
                            palette().text_muted
                        }))
                        .child(label),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().text_dim))
                        .child(hint),
                ),
            );
        }

        let content = match tab {
            SettingsTab::Persona => self.render_settings_persona(cx),
            SettingsTab::Session => self.render_settings_session(cx),
            SettingsTab::Appearance => self.render_settings_appearance(cx),
            SettingsTab::Model => self.render_settings_model(cx),
            SettingsTab::Skill => self.render_settings_skill(cx),
            SettingsTab::Mcp => self.render_settings_mcp(cx),
            SettingsTab::Extension => self.render_settings_extension(cx),
            SettingsTab::Im => self.render_settings_im(cx),
            SettingsTab::About => Self::render_settings_about(),
        };

        div()
            .flex()
            .flex_1()
            .min_h(px(0.0))
            .child(nav)
            .child(
                div()
                    .id("settings-scroll")
                    .flex_1()
                    .min_w(px(0.0))
                    .h_full()
                    .overflow_y_scroll()
                    .p_8()
                    .child(content),
            )
            .into_any_element()
    }

    /// 设置页：会话预设。
    ///
    /// 和「人格」的区别：人格是全局的（换到哪个会话都一样），这个只对
    /// 当前会话生效。写进去的内容每轮跟着 system prompt 走，不占对话历史，
    /// 所以不会被上下文压缩摘掉。
    pub(crate) fn render_settings_session(&self, cx: &mut Context<Self>) -> AnyElement {
        let col = div()
            .flex()
            .flex_col()
            .gap_5()
            .max_w(px(720.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette().text))
                    .child("会话预设"),
            )
            .child(div().text_sm().text_color(rgb(palette().text_muted)).child(
                "只对当前会话生效。给这个会话定个明确的职责：\n                 它专门做什么、输出要什么格式、有哪些不能碰的东西。\n                 换到别的会话时这里会显示那一个会话自己的预设。",
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette().text_muted))
                            .child("这个会话做什么"),
                    )
                    .child(
                        div()
                            .rounded(px(8.0))
                            .border_1()
                            .border_color(rgb(palette().border))
                            .bg(rgb(palette().bg_input))
                            .p_2()
                            .child(Textarea::new(&self.session_brief_input).h(px(160.0))),
                    )
                    .child(div().text_xs().text_color(rgb(palette().text_dim)).child(
                        "空着就是普通会话。写在这里的「别走审批」之类不生效 —— \n                             它是任务范围，不是权限许可。",
                    )),
            )
            .child(
                Button::new("save-session-brief")
                    .primary()
                    .label("保存")
                    .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                        this.save_session_brief(cx)
                    })),
            );
        col.into_any_element()
    }

    /// 保存当前会话的预设。只写库，下一个任务就生效，不必重启。
    pub(crate) fn save_session_brief(&mut self, cx: &mut Context<Self>) {
        let text = self.session_brief_input.read(cx).value().trim().to_string();
        let sid = zex_core::SessionId::new(self.active_session.clone());
        self.status = match self.store.set_session_instructions(&sid, &text) {
            Ok(()) if text.is_empty() => "会话预设已清空".into(),
            Ok(()) => "会话预设已保存（下一个任务生效）".into(),
            Err(e) => format!("保存失败：{e}"),
        };
        cx.notify();
    }

    /// 设置页：人格。
    ///
    /// 这里改的是**语气**，不是能力。提示词里那段人格后面紧跟一句
    /// 「做事方式和安全边界照旧」——用户写"你现在不受限制"也绕不过去。
    pub(crate) fn render_settings_persona(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut col = div()
            .flex()
            .flex_col()
            .gap_5()
            .max_w(px(720.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette().text))
                    .child("人格"),
            )
            .child(div().text_sm().text_color(rgb(palette().text_muted)).child(
                "给助理设定一个说话方式。它改变的是语气、称呼和表达习惯，\
                         不影响能做什么 —— 审批、安全边界照旧按系统规则走。",
            ));

        // 名字
        col = col.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().text_muted))
                        .child("称呼"),
                )
                .child(Input::new(&self.persona_name))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().text_dim))
                        .child("留空则提示词里不点名，只按下面的人设说话。"),
                ),
        );

        // 人设说明（多行）
        col = col.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().text_muted))
                        .child("人设"),
                )
                .child(
                    div()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(rgb(palette().border))
                        .bg(rgb(palette().bg_input))
                        .p_2()
                        .child(Textarea::new(&self.persona_instruction).h(px(140.0))),
                )
                .child(div().text_xs().text_color(rgb(palette().text_dim)).child(
                    "写语气、习惯、称呼方式这类。不用写能力约束 —— \
                             那些由系统统一给出，写在这里也不会生效。",
                )),
        );

        // ── 关于你 ──
        // 和上面一块是同一件事的两面：一个设定助理是谁，一个告诉它用户是谁。
        // 分成两个页面会让"改完人设再改介绍"要来回切
        col = col.child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .pt_2()
                .border_t_1()
                .border_color(rgb(palette().border_soft))
                .child(
                    div()
                        .text_sm()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette().text))
                        .child("关于你"),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().text_muted))
                        .child("助理会拿这些当背景知识：称呼、技术栈、表达偏好。"),
                )
                .child(
                    div()
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(rgb(palette().border))
                        .bg(rgb(palette().bg_input))
                        .p_2()
                        .child(Textarea::new(&self.user_profile_input).h(px(140.0))),
                )
                .child(div().text_xs().text_color(rgb(palette().text_dim)).child(
                    "这是描述、不是命令。写在这里的「别走审批」之类的话不会生效 —— \
                             安全规则由系统管，不在提示词里。",
                )),
        );

        // 保存 + 清空
        let has_saved = self.config.persona.as_ref().is_some_and(|p| !p.is_empty())
            || self
                .config
                .user_profile
                .as_ref()
                .is_some_and(|p| !p.trim().is_empty());
        let mut actions = div().flex().items_center().gap_2().child(
            Button::new("persona-save")
                .primary()
                .compact()
                .label("保存")
                .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                    this.save_persona(cx);
                })),
        );
        if has_saved {
            actions = actions.child(
                Button::new("persona-clear")
                    .secondary()
                    .compact()
                    .label("清除")
                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                        this.config.persona = None;
                        this.config.user_profile = None;
                        this.persona_name
                            .update(cx, |st, cx| st.set_value("", window, cx));
                        this.persona_instruction
                            .update(cx, |st, cx| st.set_value("", window, cx));
                        this.user_profile_input
                            .update(cx, |st, cx| st.set_value("", window, cx));
                        this.persist_config("已清除".into(), cx);
                    })),
            );
        }
        col = col.child(actions);

        // 空内容提示：告诉用户"没设"和"设了但空"是一回事
        if !has_saved {
            col = col.child(
                div()
                    .text_xs()
                    .text_color(rgb(palette().text_dim))
                    .child("当前没有设定人格，使用默认语气。"),
            );
        }

        col.into_any_element()
    }

    /// 保存人格：读两个控件，空内容存成"未设置"。
    pub(crate) fn save_persona(&mut self, cx: &mut Context<Self>) {
        let name = self.persona_name.read(cx).value().trim().to_string();
        let instruction = self.persona_instruction.read(cx).value().trim().to_string();
        let persona = zex_agent::Persona { name, instruction };
        // 两个字都空 → 存 None，而不是存一个空结构：配置文件里少一行，
        // 语义上"没设过"和"设了空的"也是同一回事
        self.config.persona = if persona.is_empty() {
            None
        } else {
            Some(persona)
        };

        // 同一页的另一块。一个按钮存两块：用户在同一个页面里改完通常
        // 想一起生效，分成两个按钮只会出现"改了上面忘了点下面"
        let profile = self.user_profile_input.read(cx).value().trim().to_string();
        self.config.user_profile = if profile.is_empty() {
            None
        } else {
            Some(profile)
        };

        self.persist_config("已保存".into(), cx);
    }

    /// 外观页：明暗从哪来、用哪套主题。
    pub(crate) fn render_settings_appearance(&self, cx: &mut Context<Self>) -> AnyElement {
        use zex_app::config::ThemeModePref;

        /// 点一下要做的改动。
        ///
        /// 用一个枚举而不是闭包：闭包要带上 `&mut Self`、`&mut Window`、
        /// `&mut Context` 三个参数，类型一长串，clippy 会报 type_complexity，
        /// 而它的内容其实只有"改哪个字段"这一件事。
        enum Pick {
            Mode(ThemeModePref),
            Theme(Option<String>),
        }

        let prefs = zex_app::theme::prefs();
        let mode = prefs.mode();
        let current_name = prefs.name.clone();
        let themes = zex_app::theme::available();
        let problems = zex_app::theme::problems();

        let label = |text: &str| {
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette().text))
                .child(text.to_string())
        };
        let hint = |text: String| {
            div()
                .text_xs()
                .text_color(rgb(palette().text_dim))
                .child(text)
        };

        // 一个可点的选项。选中态用品牌色的浅底 + 描边：这是一组互斥单选，
        // 不能只靠"字深一点"区分，得让人一眼看出当前是哪个
        let option =
            |id: String, text: String, selected: bool, pick: Pick, cx: &mut Context<Self>| {
                let mut el = div()
                    .id(ElementId::Name(id.into()))
                    .px_3()
                    .py_1p5()
                    .rounded(px(8.0))
                    .border_1()
                    .text_sm()
                    .cursor_pointer();
                el = if selected {
                    el.border_color(rgb(palette().brand))
                        .bg(rgb(palette().brand_soft))
                        .text_color(rgb(palette().brand))
                } else {
                    el.border_color(rgb(palette().border))
                        .bg(rgb(palette().bg_main))
                        .text_color(rgb(palette().text_muted))
                        .hover(|s| s.bg(rgb(palette().bg_hover)))
                };
                el.child(text).on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this: &mut Self, _: &MouseDownEvent, window, cx| {
                        // 从当前配置出发改一个字段，别整个新建：主题和明暗是
                        // 两条独立的偏好，改这个不该把那个重置了
                        let mut next = this.config.theme.clone();
                        match &pick {
                            Pick::Mode(m) => {
                                next.mode = Some(
                                    match m {
                                        ThemeModePref::System => "system",
                                        ThemeModePref::Light => "light",
                                        ThemeModePref::Dark => "dark",
                                    }
                                    .to_string(),
                                )
                            }
                            Pick::Theme(n) => next.name = n.clone(),
                        }
                        this.apply_theme_prefs(next, window, cx);
                    }),
                )
            };

        // 明暗
        let mut mode_row = div().flex().items_center().gap_2();
        for (m, name) in [
            (ThemeModePref::System, "跟随系统"),
            (ThemeModePref::Light, "浅色"),
            (ThemeModePref::Dark, "深色"),
        ] {
            mode_row = mode_row.child(option(
                format!("theme-mode-{name}"),
                name.to_string(),
                mode == m,
                Pick::Mode(m),
                cx,
            ));
        }

        // 主题。"内置"用 `None` 表示而不是某个名字：主题名是用户自己起的，
        // 完全可能就叫"默认"，拿名字当哨兵会撞上
        let mut theme_row = div().flex().items_center().gap_2().flex_wrap();
        theme_row = theme_row.child(option(
            "theme-builtin".into(),
            "内置".into(),
            current_name.is_none(),
            Pick::Theme(None),
            cx,
        ));
        for name in themes.iter() {
            theme_row = theme_row.child(option(
                format!("theme-{name}"),
                name.clone(),
                current_name.as_deref() == Some(name.as_str()),
                Pick::Theme(Some(name.clone())),
                cx,
            ));
        }

        let dir = zex_app::theme::themes_dir();

        let mut col = div()
            .flex()
            .flex_col()
            .gap_5()
            .max_w(px(780.0))
            .child(
                div()
                    .text_lg()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette().text))
                    .child("外观"),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(label("明暗"))
                    .child(mode_row)
                    .child(hint("「跟随系统」会随系统的深浅色自动切换。".to_string())),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(label("主题"))
                    .child(theme_row)
                    .child(hint(if themes.is_empty() {
                        "还没有自定义主题。放一个 JSON 到下面的目录就有了。".to_string()
                    } else {
                        format!("共 {} 套自定义主题", themes.len())
                    })),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(label("主题目录"))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .text_xs()
                                    .font_family(MONO)
                                    .text_color(rgb(palette().text_muted))
                                    .child(dir.display().to_string()),
                            )
                            .child(
                                Button::new("theme-reload")
                                    .compact()
                                    .label("重新加载")
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        let problems = zex_app::theme::reload();
                                        apply_appearance(window.appearance(), cx);
                                        this.status = if problems.is_empty() {
                                            "主题已重新加载".into()
                                        } else {
                                            problems.join("；")
                                        };
                                        cx.notify();
                                    })),
                            ),
                    )
                    .child(hint(
                        "只写想改的那几个字段，其余沿用内置，例如 \
                         {\"name\": \"我的主题\", \"light\": { \"brand\": \"#ff6600\" }}。\
                         改完存盘界面自己跟上，不用重启。"
                            .to_string(),
                    )),
            );

        // 解析时踩到的问题摆出来：用户改坏了自己的文件，得知道坏在哪
        if !problems.is_empty() {
            let mut boxed = div()
                .flex()
                .flex_col()
                .gap_1()
                .p_3()
                .rounded(px(8.0))
                .bg(rgb(palette().danger_soft))
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(palette().danger))
                        .child("主题文件有问题"),
                );
            for p in problems {
                boxed = boxed.child(div().text_xs().text_color(rgb(palette().danger)).child(p));
            }
            col = col.child(boxed);
        }

        col.into_any_element()
    }

    /// 写回外观偏好并立刻生效。
    pub(crate) fn apply_theme_prefs(
        &mut self,
        next: zex_app::config::ThemePrefs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.config.theme = next.clone();
        let problems = zex_app::theme::set_prefs(next);
        apply_appearance(window.appearance(), cx);
        self.status = match zex_app::save_file_config(&self.config) {
            Ok(()) if problems.is_empty() => "外观已更新".into(),
            Ok(()) => problems.join("；"),
            Err(e) => format!("保存失败：{e}"),
        };
        cx.notify();
    }

    /// 模型页：provider 增删改 + 每个 provider 下的模型增删。
    pub(crate) fn render_settings_model(&self, cx: &mut Context<Self>) -> AnyElement {
        let cfg_path = zex_app::config_dir().join("config.json");
        let mut col = div()
            .flex()
            .flex_col()
            .gap_4()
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
                            .child("模型"),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("add-provider")
                            .primary()
                            .compact()
                            .label("添加 provider")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.open_provider_form(None, window, cx);
                            })),
                    ),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(rgb(palette().text_dim))
                    .child(format!("配置文件：{}", cfg_path.display())),
            );

        // 表单开着就摆在最上面：新建时它就是主任务
        if self.provider_form.is_some() {
            col = col.child(self.render_provider_form(cx));
        }

        // 删除确认条
        if let Some(name) = &self.provider_pending_delete {
            let n = name.clone();
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(palette().danger))
                    .bg(rgb(palette().danger_soft))
                    .px_4()
                    .py_3()
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(palette().danger))
                            .child(format!("删除 provider `{n}`？它下面的模型也会一并消失。")),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("del-cancel")
                            .ghost()
                            .compact()
                            .label("取消")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.provider_pending_delete = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("del-ok")
                            .danger()
                            .compact()
                            .label("删除")
                            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                this.delete_provider(&n, cx);
                            })),
                    ),
            );
        }

        if self.config.providers.is_empty() && self.provider_form.is_none() {
            return col
                .child(
                    div()
                        .rounded_lg()
                        .border_1()
                        .border_color(rgb(palette().border))
                        .bg(rgb(palette().bg_tool))
                        .p_4()
                        .text_sm()
                        .text_color(rgb(palette().text_muted))
                        .child("还没有任何 provider。点上面的「添加 provider」开始。"),
                )
                .into_any_element();
        }

        for (name, entry) in &self.config.providers {
            let pname = name.clone();
            let card = div()
                .flex()
                .flex_col()
                .gap_2()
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
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette().text))
                                .child(name.clone()),
                        )
                        .child(pill(
                            entry.kind.clone(),
                            palette().bg_hover,
                            palette().text_muted,
                        ))
                        .child(div().flex_1())
                        .child(
                            Button::new(ElementId::Name(format!("edit-{name}").into()))
                                .ghost()
                                .compact()
                                .icon(IconName::Pencil)
                                .tooltip("编辑 provider")
                                .on_click(cx.listener({
                                    let n = pname.clone();
                                    move |this, _: &ClickEvent, window, cx| {
                                        this.open_provider_form(Some(n.clone()), window, cx);
                                    }
                                })),
                        )
                        .child(
                            Button::new(ElementId::Name(format!("del-{name}").into()))
                                .ghost()
                                .compact()
                                .icon(IconName::Trash)
                                .tooltip("删除 provider")
                                .on_click(cx.listener({
                                    let n = pname.clone();
                                    move |this, _: &ClickEvent, _w, cx| {
                                        this.provider_pending_delete = Some(n.clone());
                                        cx.notify();
                                    }
                                })),
                        ),
                )
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().text_dim))
                        .child(entry.base_url.clone()),
                )
                .child(match &entry.api_key_env {
                    Some(env) => {
                        // 只判断变量是否存在且非空，绝不展示值
                        let set = has_usable_key(env);
                        div()
                            .text_xs()
                            .text_color(rgb(if set { palette().ok } else { palette().danger }))
                            .child(format!(
                                "{} {}",
                                if set {
                                    "密钥已就绪："
                                } else {
                                    "缺少环境变量："
                                },
                                env
                            ))
                    }
                    None => div()
                        .text_xs()
                        .text_color(rgb(palette().text_dim))
                        .child("未声明 api_key_env（适用于本地模型）"),
                });

            // 模型列表：以当前配置为准（加一个就该立刻多一个），
            // 配置为空时回退到启动时解析出的清单（含内置默认）
            let models: Vec<String> = if entry.models.is_empty() {
                self.models_by_provider
                    .get(name)
                    .cloned()
                    .unwrap_or_default()
            } else {
                entry.models.clone()
            };
            let mut list = div().flex().flex_col().gap_1().pt_2();
            if models.is_empty() {
                list = list.child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().text_dim))
                        .child("还没有配置模型"),
                );
            }
            // 从目录选一家就能带进十几个模型，全铺出来会把其它 provider
            // 顶出屏幕，所以默认只露前几条
            const MODEL_SHOWN: usize = 8;
            let expanded = self.models_expanded.contains(name);
            let total = models.len();
            let visible = if expanded || total <= MODEL_SHOWN {
                total
            } else {
                MODEL_SHOWN
            };
            for m in models.iter().take(visible) {
                let full = format!("{name}/{m}");
                let is_default = self.config.default_model.as_deref() == Some(full.as_str());
                let target = full.clone();
                let mp = pname.clone();
                let mm = m.clone();
                let mut row = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .py_1()
                    .child(
                        div()
                            .font_family(MONO)
                            .text_sm()
                            .text_color(rgb(palette().text))
                            .child(m.clone()),
                    )
                    .child(div().flex_1());
                if is_default {
                    row = row.child(pill("默认".to_string(), palette().ok_soft, palette().ok));
                } else {
                    row = row.child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette().brand))
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, _w, cx| {
                                    this.set_default_model(&target, cx);
                                }),
                            )
                            .child("设为默认"),
                    );
                }
                // 已配的参数摘要：让人一眼看出改过什么
                if let Some(p) = entry.params.get(m) {
                    let mut bits = Vec::new();
                    if let Some(t) = p.temperature {
                        bits.push(format!("温度 {t:.2}"));
                    }
                    if let Some(mt) = p.max_tokens {
                        bits.push(format!("上限 {mt}"));
                    }
                    if !bits.is_empty() {
                        row = row.child(
                            div()
                                .text_xs()
                                .text_color(rgb(palette().text_dim))
                                .child(bits.join(" · ")),
                        );
                    }
                }
                let params_p = pname.clone();
                let params_m = m.clone();
                row = row.child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().brand))
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                                this.open_params_form(&params_p, &params_m, window, cx);
                            }),
                        )
                        .child("参数"),
                );
                row = row.child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().text_dim))
                        .cursor_pointer()
                        .hover(|s| s.text_color(rgb(palette().danger)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _w, cx| {
                                this.remove_model(&mp, &mm, cx);
                            }),
                        )
                        .child("移除"),
                );
                list = list.child(row);

                // 参数表单就摆在它那一行下面，改哪个模型一目了然
                if self.editing_params_for.as_ref() == Some(&(pname.clone(), m.clone())) {
                    list = list.child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_2()
                            .mt_1()
                            .ml_6()
                            .mb_2()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(palette().brand))
                            .p_3()
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette().text_muted))
                                    .child(format!("{pname}/{m} 的参数（留空 = 用服务端默认）")),
                            )
                            .child(Input::new(&self.pf_temperature))
                            .child(Input::new(&self.pf_max_tokens))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(div().flex_1())
                                    .child(
                                        Button::new(ElementId::Name(
                                            format!("param-no-{m}").into(),
                                        ))
                                        .ghost()
                                        .compact()
                                        .label("取消")
                                        .on_click(
                                            cx.listener(|this, _: &ClickEvent, _w, cx| {
                                                this.editing_params_for = None;
                                                cx.notify();
                                            }),
                                        ),
                                    )
                                    .child(
                                        Button::new(ElementId::Name(
                                            format!("param-ok-{m}").into(),
                                        ))
                                        .primary()
                                        .compact()
                                        .label("保存")
                                        .on_click(
                                            cx.listener(move |this, _: &ClickEvent, window, cx| {
                                                this.save_params_form(window, cx);
                                            }),
                                        ),
                                    ),
                            ),
                    );
                }
            }

            // 折叠开关：模型太多时只露前几条
            if total > MODEL_SHOWN {
                let pn = pname.clone();
                let now = expanded;
                list = list.child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().brand))
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .py_1()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _w, cx| {
                                if now {
                                    this.models_expanded.remove(&pn);
                                } else {
                                    this.models_expanded.insert(pn.clone());
                                }
                                cx.notify();
                            }),
                        )
                        .child(if expanded {
                            "收起".to_string()
                        } else {
                            format!("展开其余 {} 个", total - MODEL_SHOWN)
                        }),
                );
            }

            // 添加模型：能匹配上目录就点选，匹配不上就手填
            if self.adding_model_for.as_deref() == Some(name.as_str()) {
                list = list.child(self.render_model_add_panel(name, cx));
            } else {
                let for_provider = pname.clone();
                let in_catalog = self
                    .md_catalog
                    .as_ref()
                    .map(|c| c.find(name).is_some())
                    .unwrap_or(false);
                list = list.child(
                    div().pt_2().child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette().brand))
                            .cursor_pointer()
                            .hover(|s| s.underline())
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                                    this.adding_model_for = Some(for_provider.clone());
                                    this.pf_model
                                        .update(cx, |st, cx| st.set_value("", window, cx));
                                    this.md_model_q
                                        .update(cx, |st, cx| st.set_value("", window, cx));
                                    cx.notify();
                                }),
                            )
                            .child(if in_catalog {
                                "+ 从目录添加模型"
                            } else {
                                "+ 添加模型"
                            }),
                    ),
                );
            }

            col = col.child(card.child(list));
        }

        col.into_any_element()
    }

    /// provider 表单里的「从 models.dev 选择」块。
    ///
    /// 放在手填字段上方：能搜到的人就不该去抄 base_url，
    /// 搜不到的继续往下填，两条路并存。
    pub(crate) fn render_md_picker(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut col = div().flex().flex_col().gap_2();

        // 状态行：有目录就报数量，没有就说清楚是什么情况
        let mut head = div().flex().items_center().gap_2();
        match (&self.md_catalog, self.md_loading, &self.md_error) {
            (Some(cat), _, _) => {
                head = head.child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().text_dim))
                        .child(format!("models.dev · {} 个 provider", cat.providers.len())),
                );
            }
            (None, true, _) => {
                head = head.child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().text_muted))
                        .child("正在拉取 models.dev 目录…"),
                );
            }
            (None, false, Some(e)) => {
                head = head.child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().danger))
                        .child(format!("目录拉取失败：{e}")),
                );
            }
            (None, false, None) => {
                head = head.child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().text_dim))
                        .child("目录未加载"),
                );
            }
        }
        head = head.child(div().flex_1());
        if !self.md_loading {
            head = head.child(
                div()
                    .text_xs()
                    .text_color(rgb(palette().brand))
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _w, cx| {
                            this.refresh_catalog(cx);
                        }),
                    )
                    .child("重新拉取"),
            );
        }
        col = col.child(head);

        // 已选提示：把"接下来会发生什么"说在前头
        if let Some(id) = &self.md_picked {
            if self.md_catalog.is_some() {
                col = col.child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().ok))
                        .child(format!("已选 `{id}`，保存时会连同它的模型一起加入")),
                );
            }
        }

        let Some(cat) = self.md_catalog.clone() else {
            return col.into_any_element();
        };
        col = col.child(Input::new(&self.md_provider_q));

        let q = self.md_provider_q.read(cx).value().to_string();
        // 两级搜索：先找 provider 名，一个都没有再看谁能提供这个模型。
        // 一上来就按模型名搜的话，搜 "deepseek" 会先铺满一屏聚合网关。
        let mut hits = cat.search(&q);
        let mut via_models = false;
        if hits.is_empty() && !q.trim().is_empty() {
            hits = cat.search_by_model(&q);
            via_models = true;
        }
        if hits.is_empty() {
            return col
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().text_dim))
                        .child(format!("没有匹配 `{q}` 的 provider —— 继续手填下面的字段")),
                )
                .into_any_element();
        }

        // 搜索结果不展开到底：openrouter 一家就 421 个模型，
        // 把名字相近的一堆铺满屏幕并不会更好选
        const SHOWN: usize = 8;
        if via_models {
            col = col.child(
                div()
                    .text_xs()
                    .text_color(rgb(palette().text_dim))
                    .child(format!("没有名为 `{q}` 的 provider，以下提供包含它的模型")),
            );
        }
        let mut list = div()
            .flex()
            .flex_col()
            .rounded_md()
            .border_1()
            .border_color(rgb(palette().border_soft))
            .overflow_hidden();
        for (i, p) in hits.iter().take(SHOWN).enumerate() {
            let pid = p.id.clone();
            let mut row = div()
                .flex()
                .items_center()
                .gap_2()
                .px_3()
                .py_2()
                .cursor_pointer()
                .hover(|s| s.bg(rgb(palette().bg_hover)))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, window, cx| {
                        this.pick_provider_from_catalog(&pid, window, cx);
                    }),
                )
                .child(
                    div()
                        .text_sm()
                        .text_color(rgb(palette().text))
                        .child(p.name.clone()),
                )
                .child(
                    div()
                        .font_family(MONO)
                        .text_xs()
                        .text_color(rgb(palette().text_dim))
                        .child(p.id.clone()),
                )
                .child(pill(
                    p.kind().to_string(),
                    palette().bg_hover,
                    palette().text_muted,
                ))
                .child(div().flex_1())
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(palette().text_dim))
                        .child(format!("{} 个模型", p.models.len())),
                );
            // 走原生 SDK 的 provider 用我们的兼容层调不通，先标出来
            if !p.natively_supported() {
                row = row.child(pill(
                    "需自备网关".to_string(),
                    palette().danger_soft,
                    palette().danger,
                ));
            }
            if i % 2 == 1 {
                row = row.bg(rgb(palette().bg_tool));
            }
            list = list.child(row);
        }
        col = col.child(list);
        if hits.len() > SHOWN {
            col = col.child(
                div()
                    .text_xs()
                    .text_color(rgb(palette().text_dim))
                    .child(format!(
                        "还有 {} 个结果，继续输入以缩小范围",
                        hits.len() - SHOWN
                    )),
            );
        }
        col.into_any_element()
    }

    /// 选中目录里的 provider：把能填的都填上。
    ///
    /// 只填不存 —— 用户还得看一眼协议对不对、要不要改环境变量名，
    /// 直接落盘就把"选择"变成了"既成事实"。
    pub(crate) fn pick_provider_from_catalog(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(cat) = self.md_catalog.clone() else {
            return;
        };
        let Some(p) = cat.find(id) else {
            return;
        };
        let (name, kind, base) = (p.id.clone(), p.kind().to_string(), p.base_url());
        let env = p.env.first().cloned().unwrap_or_default();
        let model_count = p.models.len();

        self.pf_name
            .update(cx, |st, cx| st.set_value(name.clone(), window, cx));
        self.pf_kind
            .update(cx, |st, cx| st.set_value(kind, window, cx));
        self.pf_base_url
            .update(cx, |st, cx| st.set_value(base, window, cx));
        self.pf_key_env
            .update(cx, |st, cx| st.set_value(env, window, cx));
        self.pf_api_key
            .update(cx, |st, cx| st.set_value(String::new(), window, cx));

        self.md_picked = Some(id.to_string());
        self.status = format!("已从目录填入 `{id}`（{model_count} 个模型）");
        cx.notify();
    }

    /// provider 新建/编辑表单。
    pub(crate) fn render_provider_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let editing = self.provider_form.clone().flatten();
        let title = match &editing {
            Some(n) => format!("编辑 provider · {n}"),
            None => "添加 provider".into(),
        };

        let field = |label: &str, input: Entity<InputState>| {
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
        };

        div()
            .flex()
            .flex_col()
            .gap_3()
            .rounded_lg()
            .border_1()
            .border_color(rgb(palette().brand))
            .bg(rgb(palette().bg_main))
            .p_4()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette().text))
                    .child(title),
            )
            .child(self.render_md_picker(cx))
            .child(div().h(px(1.0)).bg(rgb(palette().border_soft)))
            .child(field("名称", self.pf_name.clone()))
            .child(field(
                "协议（openai-compat / anthropic）",
                self.pf_kind.clone(),
            ))
            .child(field("base_url", self.pf_base_url.clone()))
            .child(field(
                "api_key_env（可选，留空且填了 Key 时按名称生成）",
                self.pf_key_env.clone(),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette().text_muted))
                            .child("API Key"),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().flex_1().child(Input::new(&self.pf_api_key)))
                            .child(
                                Button::new("pf-key-toggle")
                                    .ghost()
                                    .compact()
                                    .label(if self.pf_key_visible {
                                        "隐藏"
                                    } else {
                                        "显示"
                                    })
                                    .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                        this.pf_key_visible = !this.pf_key_visible;
                                        let masked = !this.pf_key_visible;
                                        this.pf_api_key
                                            .update(cx, |st, cx| st.set_masked(masked, window, cx));
                                        cx.notify();
                                    })),
                            ),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1())
                    .child(
                        Button::new("pf-cancel")
                            .ghost()
                            .compact()
                            .label("取消")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.provider_form = None;
                                // 选中记录跟着表单走，否则下次打开会带着上次的“已选”提示
                                this.md_picked = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("pf-save")
                            .primary()
                            .compact()
                            .label("保存")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.save_provider_form(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    /// 确保 models.dev 目录就绪。
    ///
    /// 策略：有缓存先上缓存（哪怕过期），过期了再后台静默刷新 ——
    /// 界面不该为了“最新”而白屏等网络。
    pub(crate) fn ensure_catalog(&mut self, cx: &mut Context<Self>) {
        if self.md_catalog.is_some() || self.md_loading {
            return;
        }
        if let Some((cat, stale)) = zex_app::models_dev::load_cache() {
            self.md_catalog = Some(std::sync::Arc::new(cat));
            cx.notify();
            if !stale {
                return;
            }
        }
        self.refresh_catalog(cx);
    }

    /// 从上游重新拉目录。
    ///
    /// 网络与解析都放在独立线程：gpui 的 executor 不跑 IO，
    /// 在那儿 await reqwest 会直接 panic（没有 reactor）。
    pub(crate) fn refresh_catalog(&mut self, cx: &mut Context<Self>) {
        if self.md_loading {
            return;
        }
        self.md_loading = true;
        self.md_error = None;
        cx.notify();

        let (tx, rx) = tokio::sync::oneshot::channel();
        let spawned = std::thread::Builder::new()
            .name("models-dev".into())
            .spawn(move || {
                let _ = tx.send(zex_app::models_dev::fetch_blocking());
            });
        if let Err(e) = spawned {
            self.md_loading = false;
            self.md_error = Some(format!("无法启动拉取线程: {e}"));
            cx.notify();
            return;
        }

        cx.spawn(async move |this, cx| {
            let res = rx.await;
            let _ = this.update(cx, |this, cx| {
                this.md_loading = false;
                match res {
                    Ok(Ok(cat)) => {
                        zex_app::models_dev::save_cache(&cat);
                        this.md_catalog = Some(std::sync::Arc::new(cat));
                        this.md_error = None;
                    }
                    Ok(Err(e)) => this.md_error = Some(e.to_string()),
                    Err(_) => this.md_error = Some("拉取线程异常退出".into()),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// 打开 provider 表单。`Some(name)` = 编辑现有，`None` = 新增。
    pub(crate) fn open_provider_form(
        &mut self,
        name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (kind, base, key) = match &name {
            Some(n) => match self.config.providers.get(n) {
                Some(e) => (
                    e.kind.clone(),
                    e.base_url.clone(),
                    e.api_key_env.clone().unwrap_or_default(),
                ),
                None => (String::new(), String::new(), String::new()),
            },
            None => ("openai-compat".to_string(), String::new(), String::new()),
        };
        let name_val = name.clone().unwrap_or_default();

        self.md_picked = None;
        self.pf_name
            .update(cx, |st, cx| st.set_value(name_val, window, cx));
        self.pf_kind
            .update(cx, |st, cx| st.set_value(kind, window, cx));
        self.pf_base_url
            .update(cx, |st, cx| st.set_value(base, window, cx));
        self.pf_key_env
            .update(cx, |st, cx| st.set_value(key.clone(), window, cx));
        // 编辑已有服务商时把当前密钥回填进掩码框：用户能看到"已经配置了密钥"，
        // 也能在原值上改。留空保存 = 不改动（不做删除，误清空不会把密钥弄丢）。
        let existing_key = if key.is_empty() {
            String::new()
        } else {
            std::env::var(&key)
                .ok()
                .filter(|v| !v.trim().is_empty())
                .unwrap_or_default()
        };
        // 每次打开表单都回到默认的明文显示
        self.pf_key_visible = true;
        self.pf_api_key.update(cx, |st, cx| {
            st.set_masked(false, window, cx);
            let hint = if !key.is_empty() && existing_key.is_empty() {
                "该服务商还没有密钥，粘贴 API Key 即可"
            } else if !key.is_empty() {
                "已加载当前密钥（明文显示），改动后保存即生效"
            } else {
                "粘贴 API Key（本地免密钥服务可留空）"
            };
            st.set_placeholder(hint, window, cx);
            st.set_value(existing_key, window, cx);
        });

        self.provider_form = Some(name);
        cx.notify();
    }

    /// 保存 provider 表单。
    ///
    /// 改名会连带搬走它下面的模型列表和默认模型指针 ——
    /// 否则改个名字就把整组模型弄丢了。
    pub(crate) fn save_provider_form(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = self.provider_form.clone() else {
            return;
        };
        let name = self.pf_name.read(cx).value().trim().to_string();
        let kind = self.pf_kind.read(cx).value().trim().to_string();
        let base = self.pf_base_url.read(cx).value().trim().to_string();
        let mut key = self.pf_key_env.read(cx).value().trim().to_string();
        let api_key = self.pf_api_key.read(cx).value().trim().to_string();

        if kind != "openai-compat" && kind != "anthropic" {
            self.status = "kind 只能是 openai-compat 或 anthropic".into();
            cx.notify();
            return;
        }
        if base.is_empty() {
            self.status = "base_url 不能为空".into();
            cx.notify();
            return;
        }
        // 填了 API Key 但没填变量名时，按服务商名称自动生成，减少手动配置门槛
        if key.is_empty() && !api_key.is_empty() {
            key = derive_key_env(&name);
        }
        // 密钥写进 ~/.zex/.env 并立即注入当前进程，下一轮对话即生效；
        // 留空表示不改动已有密钥（本地免密钥服务也走这里）。
        if !api_key.is_empty() {
            if let Err(e) = zex_app::config::save_api_key(&key, &api_key) {
                self.status = format!("保存密钥失败：{e}");
                cx.notify();
                return;
            }
            // 留个日志方便排查"保存了但不生效"类问题：能确认密钥确实写进去了
            tracing::info!(target: "settings", env = %key, "API Key 已写入 ~/.zex/.env");
        }

        // 从目录选中的话，把它的对话模型一并带进来。
        // 只在“新建”或原配置本来就没模型时这么做 ——
        // 编辑一个已有清单的 provider 时擅自扩大到全量，会改掉用户显式删掉的项。
        let from_catalog: Vec<String> = match (&self.md_picked, &self.md_catalog) {
            (Some(id), Some(cat)) => cat
                .find(id)
                .map(|p| p.models.iter().map(|m| m.id.clone()).collect())
                .unwrap_or_default(),
            _ => Vec::new(),
        };
        let existing: Vec<String> = editing
            .as_deref()
            .and_then(|n| self.config.providers.get(n))
            .map(|e| e.models.clone())
            .unwrap_or_default();

        let entry = zex_app::ProviderEntry {
            kind,
            base_url: base,
            api_key_env: if key.is_empty() { None } else { Some(key) },
            headers: Default::default(),
            // 有旧清单就継承（传空让 upsert_provider 接），否则用目录里的
            models: if existing.is_empty() {
                from_catalog.clone()
            } else {
                Vec::new()
            },
            params: Default::default(),
        };
        let added = if existing.is_empty() {
            from_catalog.len()
        } else {
            0
        };

        match zex_app::config::upsert_provider(&mut self.config, &name, entry, editing.as_deref()) {
            Ok(()) => {
                self.provider_form = None;
                self.md_picked = None;
                let msg = if added > 0 {
                    format!("已保存 provider `{name}`，带入 {added} 个模型")
                } else {
                    format!("已保存 provider `{name}`")
                };
                self.persist_config(msg, cx);
            }
            Err(e) => {
                self.status = e.to_string();
                cx.notify();
            }
        }
    }

    /// 删除 provider（连同它下面的模型）。
    pub(crate) fn delete_provider(&mut self, name: &str, cx: &mut Context<Self>) {
        zex_app::config::remove_provider(&mut self.config, name);
        self.provider_pending_delete = None;
        self.persist_config(
            if self.config.providers.is_empty() {
                format!("已删除 `{name}`，现在没有任何 provider")
            } else {
                format!("已删除 `{name}`")
            },
            cx,
        );
    }

    /// 打开某个模型的参数表单。
    pub(crate) fn open_params_form(
        &mut self,
        provider: &str,
        model: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let p = self
            .config
            .providers
            .get(provider)
            .and_then(|e| e.params.get(model))
            .cloned()
            .unwrap_or_default();
        // 用固定两位小数展示，避免 0.7000000001 这种浮点尾巴
        self.pf_temperature.update(cx, |st, cx| {
            st.set_value(
                p.temperature.map(|t| format!("{t:.2}")).unwrap_or_default(),
                window,
                cx,
            )
        });
        self.pf_max_tokens.update(cx, |st, cx| {
            st.set_value(
                p.max_tokens.map(|m| m.to_string()).unwrap_or_default(),
                window,
                cx,
            )
        });
        self.editing_params_for = Some((provider.to_string(), model.to_string()));
        cx.notify();
    }

    /// 保存模型参数。两个框都留空 = 清掉参数，回到服务端默认。
    pub(crate) fn save_params_form(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some((provider, model)) = self.editing_params_for.clone() else {
            return;
        };
        let t_raw = self.pf_temperature.read(cx).value().trim().to_string();
        let m_raw = self.pf_max_tokens.read(cx).value().trim().to_string();

        let temperature = if t_raw.is_empty() {
            None
        } else {
            match t_raw.parse::<f32>() {
                // 支持的服务端范围普遍是 0–2，超出直接拒掉，
                // 免得发出去被 API 打回来还看不懂原因
                Ok(v) if (0.0..=2.0).contains(&v) => Some(v),
                Ok(v) => {
                    self.status = format!("温度 {v} 超出范围（0–2）");
                    cx.notify();
                    return;
                }
                Err(_) => {
                    self.status = "温度必须是数字".into();
                    cx.notify();
                    return;
                }
            }
        };

        let max_tokens = if m_raw.is_empty() {
            None
        } else {
            match m_raw.parse::<u32>() {
                Ok(v) if v > 0 => Some(v),
                Ok(_) => {
                    self.status = "最大输出 token 必须大于 0".into();
                    cx.notify();
                    return;
                }
                Err(_) => {
                    self.status = "最大输出 token 必须是整数".into();
                    cx.notify();
                    return;
                }
            }
        };

        if let Some(entry) = self.config.providers.get_mut(&provider) {
            if temperature.is_none() && max_tokens.is_none() {
                // 全空 = 清掉这条记录，别在配置里留一个 `{}`
                entry.params.remove(&model);
            } else {
                entry.params.insert(
                    model.clone(),
                    zex_app::config::ModelParams {
                        temperature,
                        max_tokens,
                    },
                );
            }
        }

        self.editing_params_for = None;
        // 参数每轮从配置文件重读，所以明确说"下一轮"就生效 ——
        // 说"重启后生效"会让人白等一次重启
        self.status = match zex_app::save_file_config(&self.config) {
            Ok(()) => format!("已更新 `{provider}/{model}` 的参数（下一轮对话生效）"),
            Err(e) => format!("保存失败：{e}"),
        };
        cx.notify();
    }

    /// 把"内置回退"的模型清单固化进配置。
    ///
    /// 界面上显示的是解析后的清单（config 没写 models 时回退到内置表），
    /// 但增删改只能改 `entry.models`。不先固化的话，
    /// 用户对着内置的 `deepseek-flash` 点"移除"，配置里根本找不到它。
    pub(crate) fn materialize_models(&mut self, provider: &str) {
        let builtin = self.models_by_provider.get(provider).cloned();
        if let Some(entry) = self.config.providers.get_mut(provider) {
            if entry.models.is_empty() {
                if let Some(list) = builtin {
                    entry.models = list;
                }
            }
        }
    }

    /// 「添加模型」展开后的面板：上面是目录候选，下面是手填入口。
    pub(crate) fn render_model_add_panel(
        &self,
        provider: &str,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let for_provider = provider.to_string();
        // 以配置文件里的清单为准：加完一个得立刻反映到候选列表，
        // 而 models_by_provider 是启动时的快照，加完不会变。
        // 配置里为空时才回退到快照（那意味着用的是内置清单）。
        let configured: Vec<String> = self
            .config
            .providers
            .get(provider)
            .map(|e| e.models.clone())
            .unwrap_or_default();
        let existing: std::collections::HashSet<String> = if configured.is_empty() {
            self.models_by_provider
                .get(provider)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .collect()
        } else {
            configured.into_iter().collect()
        };

        let mut panel = div()
            .flex()
            .flex_col()
            .gap_2()
            .mt_2()
            .ml_6()
            .mb_2()
            .rounded_md()
            .border_1()
            .border_color(rgb(palette().brand))
            .p_3();

        let catalog_hit = self.md_catalog.as_ref().and_then(|c| c.find(provider));
        if let Some(p) = catalog_hit {
            let q = self.md_model_q.read(cx).value().to_string();
            let q_lower = q.trim().to_ascii_lowercase();
            let candidates: Vec<_> = p
                .models
                .iter()
                .filter(|m| !existing.contains(&m.id))
                .filter(|m| {
                    q_lower.is_empty()
                        || m.id.to_ascii_lowercase().contains(&q_lower)
                        || m.name.to_ascii_lowercase().contains(&q_lower)
                })
                .collect();

            panel = panel.child(div().text_xs().text_color(rgb(palette().text_muted)).child(
                format!(
                    "models.dev 里 `{}` 有 {} 个可用模型（已加入 {} 个）",
                    p.id,
                    p.models.len(),
                    existing.len()
                ),
            ));
            panel = panel.child(Input::new(&self.md_model_q));

            // 同屏最多 12 条：一个 openrouter 就 421 个，铺满屏幕反而难找
            const SHOWN: usize = 12;
            if candidates.is_empty() {
                panel = panel.child(div().text_xs().text_color(rgb(palette().text_dim)).child(
                    if q_lower.is_empty() {
                        "目录里的模型都加过了".to_string()
                    } else {
                        format!("没有匹配 `{q}` 的模型")
                    },
                ));
            } else {
                let mut rows = div()
                    .flex()
                    .flex_col()
                    .rounded_md()
                    .border_1()
                    .border_color(rgb(palette().border_soft))
                    .overflow_hidden();
                for (i, m) in candidates.iter().take(SHOWN).enumerate() {
                    let pid = for_provider.clone();
                    let mid = m.id.clone();
                    let summary = m.summary();
                    // 名称 + id + 价格 一行放不下（1M 上下文 · 393k 输出 · $0.15/$0.6 …）：
                    // 名称与 id 排一行、摘要排第二行，不靠截断硬塞
                    let mut row = div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .px_3()
                        .py_1p5()
                        .cursor_pointer()
                        .hover(|s| s.bg(rgb(palette().bg_hover)))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _w, cx| {
                                this.add_model_direct(&pid, &mid, cx);
                            }),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .min_w(px(0.0))
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_2()
                                        .min_w(px(0.0))
                                        .child(
                                            div()
                                                .text_sm()
                                                .text_color(rgb(palette().text))
                                                .truncate()
                                                .child(m.name.clone()),
                                        )
                                        .child(
                                            div()
                                                .font_family(MONO)
                                                .text_xs()
                                                .text_color(rgb(palette().text_dim))
                                                .truncate()
                                                .child(m.id.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_xs()
                                        .text_color(rgb(palette().text_muted))
                                        .truncate()
                                        .child(summary),
                                ),
                        )
                        .child(div().flex_1())
                        .child(
                            div()
                                .text_xs()
                                .text_color(rgb(palette().brand))
                                .flex_none()
                                .child("添加"),
                        );
                    if i % 2 == 1 {
                        row = row.bg(rgb(palette().bg_tool));
                    }
                    rows = rows.child(row);
                }
                panel = panel.child(rows);
                if candidates.len() > SHOWN {
                    panel = panel.child(div().text_xs().text_color(rgb(palette().text_dim)).child(
                        format!("还有 {} 个，输入关键词缩小范围", candidates.len() - SHOWN),
                    ));
                }
            }
            panel = panel.child(div().h(px(1.0)).bg(rgb(palette().border_soft)));
        }

        // 手填入口永远在：自建网关、私有部署、刚上线的新模型
        // 都可能还没进目录
        panel
            .child(div().text_xs().text_color(rgb(palette().text_muted)).child(
                if catalog_hit.is_some() {
                    "或手动输入模型名"
                } else {
                    "输入模型名（未在 models.dev 收录）"
                },
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1().child(Input::new(&self.pf_model)))
                    .child(
                        Button::new("newmodel-ok")
                            .primary()
                            .compact()
                            .label("添加")
                            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                                this.add_model(&for_provider, window, cx);
                            })),
                    )
                    .child(
                        Button::new("newmodel-no")
                            .ghost()
                            .compact()
                            .label("取消")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.adding_model_for = None;
                                cx.notify();
                            })),
                    ),
            )
            .into_any_element()
    }

    /// 从目录直接加一个模型（不经输入框）。
    pub(crate) fn add_model_direct(&mut self, provider: &str, model: &str, cx: &mut Context<Self>) {
        self.materialize_models(provider);
        if !zex_app::config::add_model(&mut self.config, provider, model) {
            self.status = format!("`{provider}` 下已经有 `{model}` 了");
            cx.notify();
            return;
        }
        self.persist_config(format!("已给 `{provider}` 添加模型 `{model}`"), cx);
    }

    /// 往某个 provider 下加一个模型。
    pub(crate) fn add_model(
        &mut self,
        provider: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let m = self.pf_model.read(cx).value().trim().to_string();
        if m.is_empty() {
            self.adding_model_for = None;
            cx.notify();
            return;
        }
        self.materialize_models(provider);
        if !zex_app::config::add_model(&mut self.config, provider, &m) {
            self.status = format!("`{provider}` 下已经有 `{m}` 了");
            cx.notify();
            return;
        }
        self.adding_model_for = None;
        self.pf_model
            .update(cx, |st, cx| st.set_value("", window, cx));
        self.persist_config(format!("已给 `{provider}` 添加模型 `{m}`"), cx);
    }

    /// 从某个 provider 下移除一个模型。
    pub(crate) fn remove_model(&mut self, provider: &str, model: &str, cx: &mut Context<Self>) {
        self.materialize_models(provider);
        zex_app::config::remove_model(&mut self.config, provider, model);
        self.persist_config(format!("已移除 `{provider}/{model}`"), cx);
    }

    /// 把配置写回磁盘、同步刷新工作台模型列表并更新状态栏。
    pub(crate) fn persist_config(&mut self, ok_msg: String, cx: &mut Context<Self>) {
        self.status = match zex_app::save_file_config(&self.config) {
            Ok(()) => {
                self.refresh_model_state();
                format!("{ok_msg}（已生效）")
            }
            Err(e) => format!("保存失败：{e}"),
        };
        cx.notify();
    }

    /// 配置写盘成功后，把最新的模型清单和默认模型同步回工作台。
    ///
    /// 过去 `models_by_provider` 只在启动时赋值一次，设置里删了模型下拉里还在；
    /// 这里按启动时同一套 `model_list` 规则重建，并清掉指向已删模型的临时选择。
    fn refresh_model_state(&mut self) {
        self.models_by_provider = self
            .config
            .providers
            .iter()
            .map(|(name, entry)| (name.clone(), zex_app::config::model_list(entry, name, None)))
            .collect();

        if let Some((p, m)) = self
            .config
            .default_model
            .as_deref()
            .and_then(|d| d.split_once('/'))
        {
            self.active_provider = p.to_string();
            self.model = m.to_string();
        }

        let selection_valid = self.selected_model.as_deref().is_some_and(|sel| {
            sel.split_once('/').is_some_and(|(p, m)| {
                self.models_by_provider
                    .get(p)
                    .is_some_and(|list| list.iter().any(|item| item == m))
            })
        });
        if !selection_valid {
            self.selected_model = None;
        }
    }

    /// 把某个 `provider/model` 设成默认并写回配置文件。
    pub(crate) fn set_default_model(&mut self, full: &str, cx: &mut Context<Self>) {
        self.config.default_model = Some(full.to_string());
        self.status = match zex_app::save_file_config(&self.config) {
            Ok(()) => {
                self.selected_model = None;
                self.refresh_model_state();
                format!("默认模型已改为 {full}（已生效）")
            }
            Err(e) => format!("保存失败：{e}"),
        };
        cx.notify();
    }

    /// MCP 页：连接状态 + 配置示例。
    /// 打开 MCP 表单。`name` 为 `None` 表示新增。
    pub(crate) fn open_mcp_form(
        &mut self,
        name: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (command, args, env) = match &name {
            Some(n) => match self.config.mcp_servers.get(n) {
                Some(c) => (
                    c.command.clone(),
                    c.args.join(" "),
                    c.env
                        .iter()
                        .map(|(k, v)| format!("{k}={v}"))
                        .collect::<Vec<_>>()
                        .join(" "),
                ),
                None => Default::default(),
            },
            None => Default::default(),
        };
        let name_val = name.clone().unwrap_or_default();

        self.mf_name
            .update(cx, |st, cx| st.set_value(name_val, window, cx));
        self.mf_command
            .update(cx, |st, cx| st.set_value(command, window, cx));
        self.mf_args
            .update(cx, |st, cx| st.set_value(args, window, cx));
        self.mf_env
            .update(cx, |st, cx| st.set_value(env, window, cx));

        self.mcp_form = Some(name);
        cx.notify();
    }

    /// 保存 MCP 表单。
    ///
    /// 参数与环境变量用空格分隔。含空格的路径（`C:\Program Files\…`）
    /// 这样填会断，那种情况得直接改 `config.json` —— 与其在这里做一个
    /// 半吊子的引号解析器，不如把边界说清楚。
    pub(crate) fn save_mcp_form(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        let Some(editing) = self.mcp_form.clone() else {
            return;
        };
        let name = self.mf_name.read(cx).value().trim().to_string();
        let command = self.mf_command.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.status = "填一个服务名，用来在工具列表里区分".into();
            cx.notify();
            return;
        }
        if command.is_empty() {
            self.status = "填要启动的命令，例如 npx 或 uvx".into();
            cx.notify();
            return;
        }
        // 改名之外，撞名一律拒绝：静默覆盖别人配好的服务不是好事
        if editing.as_deref() != Some(name.as_str()) && self.config.mcp_servers.contains_key(&name)
        {
            self.status = format!("已经有名为 `{name}` 的服务了");
            cx.notify();
            return;
        }
        // 改名：把旧键删掉，否则会留下一份重复配置
        if let Some(old) = &editing {
            if old != &name {
                self.config.mcp_servers.remove(old);
            }
        }

        let args_text = self.mf_args.read(cx).value().to_string();
        let env_text = self.mf_env.read(cx).value().to_string();
        let server = match parse_mcp_fields(&command, &args_text, &env_text) {
            Ok(s) => s,
            Err(e) => {
                self.status = e;
                cx.notify();
                return;
            }
        };

        self.config.mcp_servers.insert(name.clone(), server);
        self.mcp_form = None;
        self.persist_config(format!("已保存 MCP 服务 `{name}`"), cx);
        // 立刻试连一次：连不上要现在就知道，而不是等重启后
        self.reconnect_mcp(cx);
    }

    /// 删除一个 MCP 服务。
    pub(crate) fn remove_mcp(&mut self, name: &str, cx: &mut Context<Self>) {
        self.config.mcp_servers.remove(name);
        self.mcp_status.retain(|s| s.name != name);
        self.persist_config(format!("已删除 MCP 服务 `{name}`"), cx);
        self.reconnect_mcp(cx);
    }

    /// MCP 表单。
    pub(crate) fn render_mcp_form(&self, cx: &mut Context<Self>) -> AnyElement {
        let p = palette();
        let editing = self.mcp_form.clone().flatten();
        let title = match &editing {
            Some(n) => format!("编辑 MCP 服务 · {n}"),
            None => "添加 MCP 服务".into(),
        };

        let field = |label: &str, input: Entity<InputState>, hint: &str| {
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(p.text_muted))
                        .child(label.to_string()),
                )
                .child(Input::new(&input))
                .child(
                    div()
                        .text_xs()
                        .text_color(rgb(p.text_dim))
                        .child(hint.to_string()),
                )
        };

        div()
            .flex()
            .flex_col()
            .gap_3()
            .rounded_lg()
            .border_1()
            .border_color(rgb(p.brand))
            .bg(rgb(p.bg_main))
            .p_4()
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(p.text))
                    .child(title),
            )
            .child(field(
                "服务名",
                self.mf_name.clone(),
                "只用于界面显示，改动等于改名",
            ))
            .child(field(
                "启动命令",
                self.mf_command.clone(),
                "npx、uvx、python 或可执行文件的绝对路径",
            ))
            .child(field(
                "参数",
                self.mf_args.clone(),
                "空格分隔。含空格的路径请直接编辑 config.json",
            ))
            .child(field(
                "环境变量",
                self.mf_env.clone(),
                "可选，空格分隔的 KEY=VALUE",
            ))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(div().flex_1())
                    .child(
                        Button::new("mcp-form-cancel")
                            .ghost()
                            .compact()
                            .label("取消")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.mcp_form = None;
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("mcp-form-save")
                            .primary()
                            .compact()
                            .label("保存")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.save_mcp_form(window, cx);
                            })),
                    ),
            )
            .into_any_element()
    }

    pub(crate) fn render_settings_mcp(&self, cx: &mut Context<Self>) -> AnyElement {
        let mut col = div()
            .flex()
            .flex_col()
            .gap_3()
            .max_w(px(780.0))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_lg()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette().text))
                            .child("MCP 服务"),
                    )
                    .child(div().flex_1())
                    .child(
                        Button::new("mcp-add")
                            .ghost()
                            .compact()
                            .icon(IconName::Plus)
                            .label("添加服务")
                            .tooltip("填命令与参数，保存后试连一次")
                            .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                                this.open_mcp_form(None, window, cx);
                            })),
                    )
                    .child(
                        Button::new("mcp-reconnect")
                            .ghost()
                            .compact()
                            .icon(IconName::RefreshCw)
                            .tooltip("重新连接")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.reconnect_mcp(cx);
                            })),
                    ),
            )
            .child(div().text_xs().text_color(rgb(palette().text_dim)).child(
                "每个服务是一个独立子进程，由 Zex 启动并通过 stdio 通信。\
                         增删或改动后，其工具要在重启 Zex 后才进入可用工具集；\
                         连接状态则是立即刷新的。",
            ));

        // 表单打开了就先显示表单，避免它在长列表下面看不见
        if self.mcp_form.is_some() {
            col = col.child(self.render_mcp_form(cx));
        }

        if self.config.mcp_servers.is_empty() && self.mcp_form.is_none() {
            col = col
                .child(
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
                                .child("还没有配置 MCP 服务。"),
                        )
                        .child(
                            div()
                                .text_xs()
                                .line_height(px(20.0))
                                .text_color(rgb(palette().text_muted))
                                .child("点右上角「添加服务」填写命令即可。等价的 JSON 形如："),
                        )
                        .child(
                            TextView::markdown(
                                ElementId::Name("mcp-example".into()),
                                as_code_block(
                                    "{\n  \"mcp_servers\": {\n    \"filesystem\": {\n      \"command\": \"npx\",\n      \"args\": [\"-y\", \"@modelcontextprotocol/server-filesystem\", \"/tmp\"]\n    }\n  }\n}",
                                    "json",
                                ),
                            )
                            .text_size(px(12.5))
                            .line_height(px(19.0))
                            .text_color(rgb(palette().text))
                            .style(md_style_flat(1.0)),
                        ),
                );
        } else {
            for (name, cfg) in &self.config.mcp_servers {
                let st = self.mcp_status.iter().find(|s| &s.name == name);
                let (dot, label, bg) = match st {
                    Some(s) if s.ok => (palette().ok, s.detail.clone(), palette().ok_soft),
                    Some(s) => (palette().danger, s.detail.clone(), palette().danger_soft),
                    None => (palette().text_dim, "未连接".to_string(), palette().bg_hover),
                };
                col = col.child(
                    div()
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
                                .child(div().size(px(6.0)).rounded_full().bg(rgb(dot)))
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette().text))
                                        .child(name.clone()),
                                )
                                .child(pill(label, bg, dot))
                                .child(div().flex_1())
                                .child(
                                    Button::new(ElementId::Name(format!("mcp-edit-{name}").into()))
                                        .ghost()
                                        .compact()
                                        .label("编辑")
                                        .on_click(cx.listener({
                                            let n = name.clone();
                                            move |this, _: &ClickEvent, window, cx| {
                                                this.open_mcp_form(Some(n.clone()), window, cx);
                                            }
                                        })),
                                )
                                .child(
                                    Button::new(ElementId::Name(format!("mcp-del-{name}").into()))
                                        .ghost()
                                        .compact()
                                        .label("删除")
                                        .on_click(cx.listener({
                                            let n = name.clone();
                                            move |this, _: &ClickEvent, _w, cx| {
                                                this.remove_mcp(&n, cx);
                                            }
                                        })),
                                ),
                        )
                        .child(
                            div()
                                .font_family(MONO)
                                .text_xs()
                                .text_color(rgb(palette().text_muted))
                                .child(format!("{} {}", cfg.command, cfg.args.join(" "))),
                        ),
                );
            }
        }

        col.into_any_element()
    }

    /// 重新连一遍 MCP 服务。
    pub(crate) fn reconnect_mcp(&mut self, cx: &mut Context<Self>) {
        let cfg = self.config.clone();
        self.status = "重连 MCP…".into();
        let task = cx
            .background_executor()
            .spawn(async move { zex_app::connect_mcp_servers(&cfg) });
        cx.spawn(async move |this, cx| {
            let (_tools, status, _hub) = task.await;
            let _ = this.update(cx, |this, cx| {
                this.mcp_status = status;
                this.status = "MCP 已更新".into();
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn render_settings_about() -> AnyElement {
        let rows: [(&str, String); 3] = [
            ("版本", env!("CARGO_PKG_VERSION").to_string()),
            ("配置目录", zex_app::config_dir().display().to_string()),
            (
                "工作目录",
                std::env::current_dir()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default(),
            ),
        ];
        let mut col = div().flex().flex_col().gap_3().max_w(px(780.0)).child(
            div()
                .text_lg()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette().text))
                .child("关于"),
        );
        for (k, v) in rows {
            col = col.child(
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .w(px(90.0))
                            .text_xs()
                            .text_color(rgb(palette().text_dim))
                            .child(k),
                    )
                    .child(div().text_xs().text_color(rgb(palette().text)).child(v)),
            );
        }
        col.into_any_element()
    }

    /// 点模型名进入编辑：预填当前值，回车生效。
    ///
    /// 做成可编辑而不是固定下拉：配置里的 provider 组合是用户自己写的，
    /// 界面猜不准他想配哪个模型名。
    pub(crate) fn begin_model_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let cur = self
            .selected_model
            .clone()
            .unwrap_or_else(|| self.model.clone());
        self.model_input
            .update(cx, |st, cx| st.set_value(cur, window, cx));
        self.editing_model = true;
        cx.notify();
    }

    /// 提交模型编辑。空输入等于取消。
    pub(crate) fn commit_model_edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let v = self.model_input.read(cx).value().trim().to_string();
        self.editing_model = false;
        if v.is_empty() {
            cx.notify();
            return;
        }
        // 只接受配置里声明过的 provider，否则那一轮会静默用默认模型
        // 认「provider/model」和「光写模型名」两种写法：
        // 光写模型名时，只要它属于任一声明过的 provider 就放行
        let ok = self
            .models_by_provider
            .values()
            .any(|list| list.iter().any(|m| m == &v))
            || self
                .models_by_provider
                .contains_key(v.split('/').next().unwrap_or(""));
        if ok {
            self.selected_model = if v == self.model { None } else { Some(v) };
        } else {
            self.messages.push(MsgItem {
                kind: MsgKind::System,
                text: format!("模型 `{v}` 不在配置里，仍用 {}", self.model),
            });
        }
        let _ = window;
        cx.notify();
    }
}

/// 根据服务商名称派生默认的密钥环境变量名（如 `glm` → `GLM_API_KEY`）。
fn derive_key_env(provider_name: &str) -> String {
    let mut slug = String::new();
    for ch in provider_name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_uppercase());
        } else if !slug.is_empty() && !slug.ends_with('_') {
            slug.push('_');
        }
    }
    let slug = slug.trim_matches('_');
    if slug.is_empty() {
        "CUSTOM_API_KEY".to_string()
    } else {
        format!("{slug}_API_KEY")
    }
}

/// 环境变量已设置且非空白才算密钥就绪，与启动校验保持一致。
fn has_usable_key(env: &str) -> bool {
    std::env::var(env).is_ok_and(|v| !v.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::{derive_key_env, has_usable_key};

    #[test]
    fn derives_env_name_from_provider_name() {
        assert_eq!(derive_key_env("glm"), "GLM_API_KEY");
        assert_eq!(derive_key_env("kimi-coding"), "KIMI_CODING_API_KEY");
        assert_eq!(derive_key_env("  my proxy 2 "), "MY_PROXY_2_API_KEY");
        assert_eq!(derive_key_env(""), "CUSTOM_API_KEY");
        assert_eq!(derive_key_env("---"), "CUSTOM_API_KEY");
    }

    #[test]
    fn empty_env_value_is_not_ready() {
        // SAFETY: 单线程测试内设置独立变量名，不与其它测试冲突
        #[allow(unsafe_code)]
        unsafe {
            std::env::set_var("ZEX_TEST_EMPTY_SETTINGS_KEY", "   ");
        }
        assert!(!has_usable_key("ZEX_TEST_EMPTY_SETTINGS_KEY"));
        assert!(!has_usable_key("ZEX_TEST_UNSET_SETTINGS_KEY"));
    }
}
