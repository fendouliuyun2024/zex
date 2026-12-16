//! 消息渲染与图片。
//!
//! render_message 与图片的加载/缩放/平移。
//!
//! 从 `zex.rs` 拆出来的（原来 1.7 万行全在一个文件里）。

#![allow(clippy::too_many_arguments)]

use super::*;

impl ChatView {
    /// 取一张图的纹理，必要时从磁盘读并解码。
    ///
    /// 消息里只存引用，字节在这里按需解码 —— 一个会话贴二十张截图，
    /// 过去是二十份字节常驻（其中多数永远滚不到第二次），现在只有
    /// 真的画出来的那几张在内存里周转。
    pub(crate) fn image_for(&self, img: &MsgImage) -> Option<std::sync::Arc<gpui::Image>> {
        let key = img.key();
        {
            let cache = self.image_cache.borrow();
            if let Some((_, hit)) = cache.iter().rev().find(|(k, _)| *k == key) {
                return Some(hit.clone());
            }
        }
        let bytes = image_bytes(&img.blob_id, Some(self.store.blobs()))?;
        let arc = std::sync::Arc::new(gpui::Image {
            id: key,
            format: image_format_of(&img.media_type),
            bytes,
        });
        let mut cache = self.image_cache.borrow_mut();
        cache.push_back((key, arc.clone()));
        while cache.len() > IMAGE_CACHE_ENTRIES {
            cache.pop_front();
        }
        Some(arc)
    }

    /// 渲染一条消息。
    ///
    /// `scale` 让子智能体面板（420px 窄栏）用略小一号的字，
    /// 否则同样的行宽在窄栏里显得拥挤。
    pub(crate) fn render_message(
        &self,
        m: &MsgItem,
        idx: usize,
        scale: f32,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        match &m.kind {
            MsgKind::User { images } => {
                // 气泡 + 右对齐：把"谁在说话"交给位置表达。
                // 以前靠每行顶上的 USER / ZEX 标签区分，信息流里全是
                // 重复的抬头，读起来像日志而不像对话。
                let mut col = div().flex().flex_col().gap_2();

                // 图片排在文字上方：发图时那句话通常只是配文
                if !images.is_empty() {
                    let mut row = div().flex().flex_wrap().gap_2();
                    for (i, img) in images.iter().enumerate() {
                        // 解不开（文件被删了、旧数据坏了）就跳过这一格：
                        // 一张坏图不该让整条消息渲染不出来
                        let Some(source) = self.image_for(img) else {
                            continue;
                        };
                        row = row.child(
                            // 固定高度、限制最大宽度：原图尺寸各异，
                            // 按原始大小排会让信息流参差不齐
                            gpui::img(gpui::ImageSource::Image(source))
                                .id(ElementId::Name(format!("user-img-{idx}-{i}").into()))
                                .h(px(120.0))
                                .max_w(px(240.0))
                                .rounded(px(8.0))
                                .border_1()
                                .border_color(rgb(palette().border)),
                        );
                    }
                    col = col.child(row);
                }

                // 只贴图不打字时 text 是空的，别留一段空白
                if !m.text.trim().is_empty() {
                    col = col.child(
                        // 用 TextView 而不是裸 div：gpui 里只有 TextView 的文字
                        // 能用鼠标选中，div 里的字符串选不了
                        TextView::markdown(
                            ElementId::Name(format!("md-user-{idx}").into()),
                            m.text.clone(),
                        )
                        .text_size(px(USER_FONT * scale))
                        .line_height(px(MSG_LINE * scale))
                        .text_color(rgb(palette().text))
                        .style(md_style(scale)),
                    );
                }
                div()
                    .w_full()
                    .flex()
                    .justify_end()
                    // 一条提问和上一轮的回复之间多留一点：一段对话
                    // 以用户发话为界，间距要把这个界画出来。
                    // 行内默认只有 6px（见 render 里的 with_row_style）
                    .pt(px(18.0))
                    .child(
                        div()
                            .max_w(px(560.0))
                            // 两侧全圆、右下角收一点：做出"从用户那边发出来"
                            // 的方向感，又不至于像个方框
                            .rounded(px(18.0))
                            .rounded_br(px(6.0))
                            // 中性灰底，不用品牌色：一句用户提问不值得占用
                            // 全站最重的那个颜色。品牌蓝留给发送按钮和
                            // 侧栏选中条，那里才需要"看这里"
                            .bg(rgb(palette().bg_tool))
                            .px_4()
                            .py_3()
                            .child(col.context_menu(copy_context_menu(m.text.clone()))),
                    )
                    .into_any_element()
            }

            MsgKind::Assistant => {
                // 只有工具调用、没有说话内容的轮次会留下空 assistant 消息，
                // 渲染出来就是个光秃秃的 "ZEX" 标签，白占一行
                if m.text.trim().is_empty() {
                    return div().into_any_element();
                }
                let text = m.text.clone();
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    // 模型回复是 markdown：代码块、列表、粗体都要按语义渲染，
                    // 而不是把 ** 和 - 原样吐给用户
                    .child(
                        TextView::markdown(
                            ElementId::Name(format!("md-ai-{idx}").into()),
                            m.text.clone(),
                        )
                        .text_size(px(MSG_FONT * scale))
                        .line_height(px(MSG_LINE * scale))
                        // 标题默认按 14px 基准放大，h2 能到 24px——
                        // 在消息流里比正文抢眼太多。压到这个比例后，
                        // 层级还在，但不再喧宾夺主。
                        .style(md_style(scale))
                        .into_any_element(),
                    )
                    .context_menu(copy_context_menu(m.text.clone()))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            // 靠右收尾：文字按钮占一整块太抢眼，
                            // 一个图标悬在段落末尾就够
                            .justify_end()
                            .child(
                                Button::new(ElementId::Name(format!("copy-{idx}").into()))
                                    .ghost()
                                    .compact()
                                    .icon(IconName::Copy)
                                    .tooltip("复制原文")
                                    .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                        // 复制原文而非渲染结果：贴到别处还能保留 markdown
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            text.clone(),
                                        ));
                                        this.status = "已复制".into();
                                        cx.notify();
                                    })),
                            ),
                    )
                    .into_any_element()
            }

            MsgKind::ToolGroup { steps } => {
                // 默认整组收起，只占一行：一轮里连着七八次调用时，
                // 一条一卡会把真正要读的回复顶出屏幕
                // key 带会话前缀：否则切到另一个会话时，
                // 同一行号上的工具组会继承这边的展开状态
                let key = format!("{}/{}", self.active_session, m.key(idx));
                // 默认展开：工具调用是"它到底做了什么"的证据，
                // 收着等于让用户逐条点开
                let expanded = !self.collapsed_tools.contains(&key);
                let step_prefix = key.clone();

                let total = steps.len();
                let done = steps.iter().filter(|s| s.result.is_some()).count();
                let failed = steps
                    .iter()
                    .filter(|s| matches!(&s.result, Some(r) if !r.ok))
                    .count();

                let (dot_bg, dot_fg) = if failed > 0 {
                    (palette().danger_soft, palette().danger)
                } else if done == total {
                    (palette().ok_soft, palette().ok)
                } else {
                    (palette().brand_soft, palette().brand)
                };

                let head = div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(palette().bg_hover)))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _w, cx| {
                            let key = key.clone();
                            if !this.collapsed_tools.remove(&key) {
                                this.collapsed_tools.insert(key);
                            }
                            cx.notify();
                        }),
                    )
                    .child(
                        div().text_color(rgb(palette().text_dim)).child(
                            Icon::new(if expanded {
                                IconName::ChevronDown
                            } else {
                                IconName::ChevronRight
                            })
                            .text_size(px(12.0)),
                        ),
                    )
                    .child(
                        Icon::default()
                            .path("icons/wrench.svg")
                            .text_size(px(13.0))
                            .text_color(rgb(palette().text_muted)),
                    )
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette().text))
                            .child(if total == 1 {
                                "1 个工具调用".to_string()
                            } else {
                                format!("{total} 个工具调用")
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            // 失败要当场看得见：圆点够小，光靠颜色不够醒目；
                            // 而且在"进行中"的时候失败就已经发生了，
                            // 等整组跑完再标红，用户已经错过时机
                            .text_color(if failed > 0 {
                                rgb(palette().danger)
                            } else {
                                rgb(palette().text_muted)
                            })
                            .child(if done < total {
                                format!("进行中 {done}/{total}")
                            } else if failed > 0 {
                                format!("{failed} 个失败")
                            } else {
                                "全部完成".to_string()
                            }),
                    )
                    .child(div().flex_1())
                    .child(
                        div()
                            .size(px(16.0))
                            .rounded_full()
                            .bg(rgb(dot_bg))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(if done < total {
                                div()
                                    .size(px(6.0))
                                    .rounded_full()
                                    .bg(rgb(dot_fg))
                                    .into_any_element()
                            } else {
                                Icon::new(if failed > 0 {
                                    IconName::Close
                                } else {
                                    IconName::Check
                                })
                                .text_size(px(10.0))
                                .text_color(rgb(dot_fg))
                                .into_any_element()
                            }),
                    );

                let mut card = div()
                    .flex()
                    .flex_col()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(rgb(palette().border_soft))
                    // 底色要比主背景深一档：之前用 `bg_result`（近白）配
                    // 极淡边框，卡片在白底上根本"浮"不起来，看起来像
                    // 正文里一段普通的缩进
                    .bg(rgb(palette().bg_tool))
                    .overflow_hidden()
                    .child(head);

                if expanded {
                    // 组内每一步仍是独立小卡片，各自折叠 ——
                    // 一个组里常有七八次调用，全铺开等于没分组
                    // 组内每一步之间也收紧：展开一组七八条时，
                    // 每条各留一份大空隙，一屏就装不下三步
                    let mut body = div().flex().flex_col().gap_1().px_2().pb_2();
                    for (i, step) in steps.iter().enumerate() {
                        let step_key = format!("{step_prefix}-step-{i}");
                        // 组是展开的，但每一步仍收着：一组常有七八条调用，
                        // 每条都摊开（命令 + 输出）会立刻把对话顶出屏幕。
                        // 组展开解决"看不见有哪几步"，这一步解决"看不见细节"
                        let step_open = self.expanded_tools.contains(&step_key);

                        let (s_dot_bg, s_dot_fg) = match &step.result {
                            None => (palette().brand_soft, palette().brand),
                            Some(r) if r.ok => (palette().ok_soft, palette().ok),
                            Some(_) => (palette().danger_soft, palette().danger),
                        };

                        let mut head = div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(palette().bg_hover)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener({
                                    let step_key = step_key.clone();
                                    move |this, _: &MouseDownEvent, _w, cx| {
                                        let k = step_key.clone();
                                        if !this.expanded_tools.remove(&k) {
                                            this.expanded_tools.insert(k);
                                        }
                                        cx.notify();
                                    }
                                }),
                            )
                            .child(
                                div().text_color(rgb(palette().text_dim)).child(
                                    Icon::new(if step_open {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .text_size(px(12.0)),
                                ),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .text_size(px(12.5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette().text))
                                    .child(if step.name.is_empty() {
                                        "工具".to_string()
                                    } else {
                                        tool_display_name(&step.name).to_string()
                                    }),
                            );

                        if !step.risk.is_empty() {
                            let (bg, fg) = match step.risk.as_str() {
                                "高危" => (palette().danger_soft, palette().danger),
                                "有影响" => (palette().brand_soft, palette().brand),
                                _ => (palette().bg_hover, palette().text_muted),
                            };
                            head = head.child(pill(step.risk.clone(), bg, fg));
                        }

                        // 参数里带 path 的（读写文件的工具）给一个可点的文件名：
                        // 点开就在右侧面板里预览，不用去终端翻
                        if let Some(full) = path_from_args(&step.args) {
                            let short =
                                full.rsplit('/').next().unwrap_or(full.as_str()).to_string();
                            head = head.child(
                                div()
                                    .flex_none()
                                    .text_xs()
                                    .text_color(rgb(palette().text_muted))
                                    .cursor_pointer()
                                    .hover(|s| s.text_color(rgb(palette().brand)))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(move |this, _: &MouseDownEvent, _w, cx| {
                                            // 别让点击冒到分组头上把整组展开/收起
                                            cx.stop_propagation();
                                            this.open_file_tab(&full, cx);
                                        }),
                                    )
                                    .child(short),
                            );
                        }

                        // 模型自述这一条调用要做什么。
                        //
                        // 摊在标题行上而不是只藏在展开区：一张卡片摊开之前
                        // 就该能看懂"这一步在干什么"，否则用户还得逐个点开。
                        // 占满剩余宽度、单行截断，挤不下就省略。
                        if let Some(about) = step_about(step) {
                            head = head.child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_xs()
                                    .text_color(rgb(palette().text_muted))
                                    .child(about.to_string()),
                            );
                        }

                        head = head.child(
                            div()
                                .size(px(16.0))
                                .flex_none()
                                .rounded_full()
                                .bg(rgb(s_dot_bg))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(match &step.result {
                                    None => div()
                                        .size(px(6.0))
                                        .rounded_full()
                                        .bg(rgb(s_dot_fg))
                                        .into_any_element(),
                                    Some(r) => Icon::new(if r.ok {
                                        IconName::Check
                                    } else {
                                        IconName::Close
                                    })
                                    .text_size(px(10.0))
                                    .text_color(rgb(s_dot_fg))
                                    .into_any_element(),
                                }),
                        );

                        // 有自述时它已经吃掉了剩余宽度，把状态点推到最右；
                        // 没有自述才需要空占位撑一下
                        if step_about(step).is_none() {
                            head = head.child(div().flex_1());
                        }

                        let mut step_card = div()
                            .flex()
                            .flex_col()
                            .rounded_md()
                            .border_1()
                            .border_color(rgb(palette().border_soft))
                            .bg(rgb(palette().bg_main))
                            .overflow_hidden()
                            .child(head);

                        if step_open {
                            let mut sb = div().flex().flex_col().gap_1().px_2().pb_2();
                            if let Some(preview) = &step.preview {
                                sb = sb.child(render_preview(preview, idx, i));
                            } else if !step.args.trim().is_empty() {
                                // 参数本来就短的（读文件、搜内容）保持原样：
                                // 它们真正的信息在结果里，参数只是个坐标
                                sb = sb.child(
                                    TextView::markdown(
                                        ElementId::Name(format!("md-call-{idx}-{i}").into()),
                                        as_code_block(&step.args, "json"),
                                    )
                                    .text_size(px(12.5))
                                    .line_height(px(19.0))
                                    .text_color(rgb(palette().text))
                                    .style(md_style_flat(1.0)),
                                );
                            }
                            if let Some(r) = &step.result {
                                if !r.output.trim().is_empty() {
                                    sb = sb.child(
                                        TextView::markdown(
                                            ElementId::Name(format!("md-out-{idx}-{i}").into()),
                                            as_code_block(
                                                &truncate_for_display(&r.output, 2000),
                                                lang_from_args(&step.args),
                                            ),
                                        )
                                        .text_size(px(12.5))
                                        .line_height(px(19.0))
                                        .text_color(rgb(palette().text_muted))
                                        .style(md_style_flat(1.0)),
                                    );
                                }
                            }
                            step_card = step_card.child(sb);
                        }

                        // 图片挂在卡片底部、折叠状态之外：
                        // 一张图就是这一步的结果，收起来等于没展示
                        if let Some(src) = &step.image_src {
                            step_card = step_card.child(self.render_inline_image(src, idx, i, cx));
                        }

                        body = body.child(step_card.context_menu(copy_context_menu(format!(
                                "{}({}) → {}",
                                step.name,
                                step.args,
                                step.result
                                    .as_ref()
                                    .map(|r| r.output.as_str())
                                    .unwrap_or("（未完成）")
                            ))));
                    }
                    card = card.child(body);
                }

                let copy_text = steps
                    .iter()
                    .map(|s| {
                        format!(
                            "{}({}) → {}",
                            s.name,
                            s.args,
                            s.result
                                .as_ref()
                                .map(|r| r.output.as_str())
                                .unwrap_or("（未完成）")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n\n");
                card.context_menu(copy_context_menu(copy_text))
                    .into_any_element()
            }

            MsgKind::SubAgentStep { agent, name, args } => {
                // 缩进 + 竖线：视觉上明确属于「后台那几个」，不抢主线注意力
                div()
                    .ml_10()
                    .pl_3()
                    .border_l_2()
                    .border_color(rgb(palette().border))
                    .py_1()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette().text_muted))
                            .child(format!("⟡ {agent}")),
                    )
                    .child(
                        div()
                            .text_xs()
                            .font_family(MONO)
                            .text_color(rgb(palette().text_dim))
                            .child(name.clone()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_xs()
                            .text_color(rgb(palette().text_dim))
                            .overflow_hidden()
                            .child(args.clone()),
                    )
                    .into_any_element()
            }

            MsgKind::Thinking => {
                // 展开状态和工具卡片共用一套 key（会话+行号），
                // 否则切到别的会话会继承这边的开合状态
                let key = format!("{}/thinking-{idx}", self.active_session);
                let expanded = self.expanded_tools.contains(&key);
                let chars = m.text.chars().count();

                let mut card = div()
                    .w_full()
                    .rounded_lg()
                    .border_1()
                    .border_color(rgb(palette().border_soft))
                    .bg(rgb(palette().bg_tool))
                    .overflow_hidden()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .px_3()
                            .py_2()
                            .cursor_pointer()
                            .hover(|s| s.bg(rgb(palette().bg_hover)))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener({
                                    let key = key.clone();
                                    move |this, _: &MouseDownEvent, _w, cx| {
                                        let k = key.clone();
                                        if !this.expanded_tools.remove(&k) {
                                            this.expanded_tools.insert(k);
                                        }
                                        cx.notify();
                                    }
                                }),
                            )
                            .child(
                                div().text_color(rgb(palette().text_dim)).child(
                                    Icon::new(if expanded {
                                        IconName::ChevronDown
                                    } else {
                                        IconName::ChevronRight
                                    })
                                    .text_size(px(12.0)),
                                ),
                            )
                            .child(
                                Icon::new(IconName::Brain)
                                    .text_size(px(12.0))
                                    .text_color(rgb(palette().text_dim)),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette().text_muted))
                                    .child("思考过程"),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(rgb(palette().text_dim))
                                    .child(format!("· {chars} 字")),
                            )
                            .child(div().flex_1()),
                    );

                if expanded {
                    card = card.child(
                        div().px_3().pb_3().child(
                            TextView::markdown(
                                ElementId::Name(format!("md-think-{idx}").into()),
                                m.text.clone(),
                            )
                            .text_size(px(12.5))
                            .line_height(px(19.0))
                            .text_color(rgb(palette().text_muted))
                            .style(md_style_flat(1.0)),
                        ),
                    );
                }

                card.into_any_element()
            }

            MsgKind::System => {
                // 系统消息有两种长度：一行能说完的（"✓ 任务完成 · 共 3 步"）
                // 和说不完的（出错的那一大段原因）。后者塞进胶囊里会被排成
                // 一整行、然后两头各裁掉一截 —— 正好把"出错了"和后面的
                // 处理建议裁没，只剩中间一段谁也看不懂的原文。
                if zex_app::system_banner_is_long(&m.text) {
                    let danger = m.text.starts_with('✗');
                    let muted = if danger {
                        palette().danger
                    } else {
                        palette().text_muted
                    };
                    div()
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .w_full()
                                .min_w(px(0.0))
                                .px_3()
                                .py_2()
                                .rounded_lg()
                                .border_1()
                                .border_color(rgb(if danger {
                                    palette().danger_soft
                                } else {
                                    palette().border_soft
                                }))
                                .bg(rgb(if danger {
                                    palette().danger_soft
                                } else {
                                    palette().bg_tool
                                }))
                                .child(
                                    // 用 markdown 而不是裸文本：系统消息里
                                    // 常带反引号和路径，顺手渲染成码字更好读
                                    TextView::markdown(
                                        ElementId::Name(format!("md-sys-{idx}").into()),
                                        m.text.clone(),
                                    )
                                    .text_size(px(12.0))
                                    .line_height(px(18.0))
                                    .text_color(rgb(muted))
                                    .style(md_style_flat(scale)),
                                ),
                        )
                        .into_any_element()
                } else {
                    div()
                        .w_full()
                        .flex()
                        .justify_center()
                        .child(
                            div()
                                .px_3()
                                .py_1()
                                .rounded_full()
                                .bg(rgb(palette().bg_tool))
                                .text_xs()
                                .text_color(rgb(palette().text_dim))
                                .child(m.text.clone()),
                        )
                        .into_any_element()
                }
            }
        }
    }

    /// 工具卡片里的图片：加载中 / 失败 / 加载好三种形态。
    ///
    /// 加载好的图能点开全屏看 —— 缩略图只有 220px 高，
    /// 截图里的字根本看不清，点开是唯一的读取路径。
    pub(crate) fn render_inline_image(
        &self,
        source: &str,
        idx: usize,
        i: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let state = self.shown_images.get(source);
        match state {
            Some(ShownImage::Ready(img)) => {
                let src = source.to_string();
                div()
                    .px_2()
                    .pb_2()
                    .child(
                        gpui::img(gpui::ImageSource::Image(img.clone()))
                            .id(ElementId::Name(format!("inline-img-{idx}-{i}").into()))
                            .max_h(px(220.0))
                            .max_w(px(360.0))
                            .rounded(px(6.0))
                            .border_1()
                            .border_color(rgb(palette().border))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _: &ClickEvent, _w, cx| {
                                this.image_viewer = Some(ImageViewer::new(src.clone()));
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .px_3()
                            .pb_2()
                            .text_xs()
                            .text_color(rgb(palette().text_dim))
                            .child("点击查看大图"),
                    )
                    .into_any_element()
            }
            Some(ShownImage::Failed(e)) => div()
                .px_3()
                .pb_2()
                .text_xs()
                .text_color(rgb(palette().danger))
                .child(format!("图片加载失败：{e}"))
                .into_any_element(),
            // 加载中或还没排到：都是"等一下就有"，不必区分
            Some(ShownImage::Loading) | None => div()
                .px_3()
                .pb_2()
                .text_xs()
                .text_color(rgb(palette().text_dim))
                .child("图片加载中…")
                .into_any_element(),
        }
    }

    /// 全屏看图弹窗。
    ///
    /// 盖住整个窗口而不是右侧面板：看图就是要大，
    /// 挤在面板里和缩略图没区别。
    pub(crate) fn render_image_viewer(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(viewer) = &self.image_viewer else {
            return div().into_any_element();
        };
        let src = viewer.source.clone();
        let zoom = viewer.zoom;

        // 视口尺寸：图片的可视窗口，也是拖动边界的分母。
        let vp = window.viewport_size();
        let view_w = f32::from(vp.width) * ImageViewer::VIEW_W_RATIO;
        let view_h = f32::from(vp.height) * ImageViewer::VIEW_H_RATIO;

        let body = match self.shown_images.get(&src) {
            Some(ShownImage::Ready(img)) => {
                let (w, h) = viewer.img_size();
                // 渲染用钳制后的值：即使 state 里存着一个超界的偏移
                // （比如刚缩小过），也不会把图甩出可视区
                let pan = ImageViewer::clamp_pan(viewer.pan, (w, h), (view_w, view_h));
                gpui::img(gpui::ImageSource::Image(img.clone()))
                    .id(ElementId::Name("viewer-img".into()))
                    .w(px(w))
                    .h(px(h))
                    .object_fit(gpui::ObjectFit::Contain)
                    .rounded(px(4.0))
                    // relative + left/top 只挪视觉位置，不改布局：
                    // 图片仍以视口中心为锚点，拖动就是平移这个偏移
                    .relative()
                    .left(pan.x)
                    .top(pan.y)
                    .into_any_element()
            }
            Some(ShownImage::Failed(e)) => div()
                .text_sm()
                .text_color(rgb(palette().danger))
                .child(format!("图片加载失败：{e}"))
                .into_any_element(),
            _ => div()
                .text_sm()
                .text_color(rgb(palette().text_muted))
                .child("图片加载中…")
                .into_any_element(),
        };

        // 滚轮缩放。
        //
        // 走捕获阶段（见 `WheelCapture`）：消息流的虚拟列表在 bubble 之前
        // 就会处理滚动，普通 on_scroll 收不到。
        let on_scroll: WheelHandler =
            std::rc::Rc::new(cx.listener(|this, e: &ScrollEvent, _w, cx| {
                if this.zoom_by_wheel(e) {
                    cx.notify();
                }
            }));

        // 注意这里**没有** absolute：定位由外层容器负责。
        // absolute 的子元素不撑开父级，被它包住的元素拿到的 bounds 是 0，
        // hitbox 就成了空矩形 —— 监听器永远等不到事件，
        // 滚轮直接穿到下层的信息流上。
        let content = div()
            .size_full()
            // 兜底：万一捕获阶段的监听没接上，冒泡这一层还能让滚轮起效。
            // 正常路径下 capture 已经 stop，这里不会重复触发。
            .on_scroll(cx.listener(|this, e: &ScrollEvent, _w, cx| {
                tracing::warn!(target: "zex::wheel", delta = ?e.delta, "弹窗冒泡到滚轮");
                if this.zoom_by_wheel(e) {
                    cx.notify();
                }
            }))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            // 背景单独一层，**只有点它才关闭**。
            // 以前关闭挂在整层 overlay 上，点工具栏的按钮也会冒泡上来 ——
            // 想放大反而把弹窗关了。
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .size_full()
                    .bg(rgb(palette().overlay).opacity(0.82))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _w, cx| {
                            this.image_viewer = None;
                            cx.notify();
                        }),
                    ),
            )
            .child({
                let dragging = viewer.dragging;
                div()
                    // 固定尺寸 + 裁剪：放大后的图只露出中间一块，
                    // 拖到哪块露哪块。用 max_* 的话容器会跟着图一起长，
                    // 超出屏幕的部分直接被窗口切掉，拖也拖不到。
                    .w(px(view_w))
                    .h(px(view_h))
                    .overflow_hidden()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor(if dragging {
                        CursorStyle::ClosedHand
                    } else {
                        CursorStyle::OpenHand
                    })
                    // 图片和工具栏都是背景的兄弟层，但鼠标按下会沿命中栈
                    // 一路派发下去。在这里截住，"看图"和"操作按钮"都不会
                    // 被当成"点了空白"。
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, e: &MouseDownEvent, _w, cx| {
                            if let Some(v) = this.image_viewer.as_mut() {
                                v.dragging = true;
                                v.drag_from = e.position;
                                v.pan_from = v.pan;
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }),
                    )
                    .on_mouse_up(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseUpEvent, _w, cx| {
                            if let Some(v) = this.image_viewer.as_mut() {
                                if v.dragging {
                                    v.dragging = false;
                                    cx.notify();
                                }
                            }
                        }),
                    )
                    .child(body)
            })
            .child(
                // 工具栏：缩放比例 + 三档操作 + 关闭
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .py_2()
                    .rounded_full()
                    .bg(rgb(palette().bg_main).opacity(0.94))
                    .border_1()
                    .border_color(rgb(palette().border))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|_: &mut Self, _: &MouseDownEvent, _w, cx| {
                            cx.stop_propagation();
                        }),
                    )
                    .child(
                        Button::new("viewer-zoom-out")
                            .compact()
                            .label("－")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                if let Some(v) = this.image_viewer.as_mut() {
                                    v.zoom = v.zoomed(0.85);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        div()
                            .w(px(56.0))
                            .text_center()
                            .text_xs()
                            .text_color(rgb(palette().text_muted))
                            .child(format!("{:.0}%", zoom * 100.0)),
                    )
                    .child(
                        Button::new("viewer-zoom-in")
                            .compact()
                            .label("＋")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                if let Some(v) = this.image_viewer.as_mut() {
                                    v.zoom = v.zoomed(1.18);
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("viewer-reset")
                            .compact()
                            .label("还原")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                if let Some(v) = this.image_viewer.as_mut() {
                                    v.zoom = 1.0;
                                    // 只回缩放不回位置，图还停在刚才拖到的角落，
                                    // 用户会以为"还原"没生效
                                    v.pan = point(px(0.0), px(0.0));
                                }
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("viewer-close")
                            .ghost()
                            .compact()
                            .label("关闭")
                            .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                this.image_viewer = None;
                                cx.notify();
                            })),
                    ),
            );

        div()
            .absolute()
            .inset_0()
            .size_full()
            .child(WheelCapture {
                id: ElementId::Name("viewer-wheel-capture".into()),
                child: content,
                handler: on_scroll,
            })
            .into_any_element()
    }

    /// 确保某张图已经加载（或正在加载）。重复调用无副作用。
    ///
    /// 为什么开线程而不是在 `cx.spawn` 里直接读：gpui 的 executor
    /// 不是 tokio，在那儿 await reqwest 会 panic（连 reactor 都没有）。
    /// 读文件和下载都放进独立线程，结果用 oneshot 送回来。
    pub(crate) fn ensure_image(&mut self, source: &str, cx: &mut Context<Self>) {
        self.ensure_image_variant(source, source, 0.0, cx);
    }

    /// 加载一张图，可顺带做模糊。
    ///
    /// `key` 是缓存键，`source` 是真正要读的路径/URL —— 两者分开是为了让
    /// 同一张原图能缓存两个版本（清晰版 key 就是路径，模糊版加 `#blur` 后缀）。
    /// 混用一个键的话，先加载哪个就一直是哪个。
    pub(crate) fn ensure_image_variant(
        &mut self,
        key: &str,
        source: &str,
        blur: f32,
        cx: &mut Context<Self>,
    ) {
        if self.shown_images.contains_key(key) {
            return;
        }
        self.shown_images
            .insert(key.to_string(), ShownImage::Loading);

        let key_owned = key.to_string();
        let thread_src = source.to_string();
        let (tx, rx) = tokio::sync::oneshot::channel();
        let spawned = std::thread::Builder::new()
            .name("zex-image".into())
            .spawn(move || {
                // 解出 (字节, 是否模糊过)：模糊过的必然是 PNG，
                // 不能再按文件头去猜
                let out = load_image_bytes(&thread_src).and_then(|bytes| {
                    if blur > 0.0 {
                        blur_image_bytes(&bytes, blur).map(|b| (b, true))
                    } else {
                        Ok((bytes, false))
                    }
                });
                let _ = tx.send(out);
            });
        if let Err(e) = spawned {
            self.shown_images.insert(
                key_owned,
                ShownImage::Failed(format!("无法启动加载线程: {e}")),
            );
            return;
        }

        cx.spawn(async move |this, cx| {
            let res = rx.await;
            let _ = this.update(cx, |this, cx| {
                let state = match res {
                    Ok(Ok((bytes, blurred))) => {
                        let format = if blurred {
                            gpui::ImageFormat::Png
                        } else {
                            sniff_image_format(&bytes)
                        };
                        let id = image_id(&bytes);
                        // 提前算好 id：同一张图重复展示时 gpui 能复用纹理
                        ShownImage::Ready(std::sync::Arc::new(gpui::Image { id, format, bytes }))
                    }
                    Ok(Err(e)) => ShownImage::Failed(e),
                    Err(_) => ShownImage::Failed("加载线程异常退出".into()),
                };
                this.shown_images.insert(key_owned.clone(), state);
                cx.notify();
            });
        })
        .detach();
    }

    /// 扫一遍消息，把还没加载的图挂上去。
    ///
    /// 历史回放时工具调用是从库里读出来的，没有"事件"可挂钩子，
    /// 所以在渲染前扫一次。只在消息条数变化时扫 —— 图片源在
    /// 工具调用那一刻就定了，不会中途变。
    pub(crate) fn sync_images(&mut self, cx: &mut Context<Self>) {
        // 用「会话 + 条数」当扫描标记：只比条数的话，切到另一个
        // 条数恰好相同的会话就会漏扫，那边的图永远停在加载中。
        let key = format!("{}:{}", self.active_session, self.messages.len());
        if self.image_scan_key == key {
            return;
        }
        self.image_scan_key = key;

        let mut need: Vec<String> = Vec::new();
        for src in collect_image_sources(&self.messages)
            .into_iter()
            .chain(collect_image_sources(&self.automation_msgs))
        {
            if !self.shown_images.contains_key(&src) {
                need.push(src);
            }
        }
        for src in need {
            self.ensure_image(&src, cx);
        }
    }

    /// 主题里配了背景图就把它load进来。
    ///
    /// 复用消息图片那套缓存（`shown_images`）：key 就是图片的绝对路径，
    /// 用户消息里恰好贴了同一张图时能共用一次解码。`ensure_image` 自带
    /// "已在表里就跳过"，所以每帧调用是便宜的，加载中/失败也不会反复重试。
    pub(crate) fn sync_theme_bg(&mut self, cx: &mut Context<Self>) {
        let Some(spec) = theme::background() else {
            return;
        };
        let key = spec.image.to_string_lossy().to_string();
        self.ensure_image(&key, cx);
        // 毛玻璃底图：一次完整的 解码 → 缩放 → 模糊 → 编码，比读原图贵得多，
        // 所以只在真要用（配了 blur 且模糊铺到侧栏）时才做
        if spec.blur > 0.0 && (spec.scope.covers_sidebar() || spec.scope.covers_panel()) {
            let blur_key = format!("{key}#blur");
            self.ensure_image_variant(&blur_key, &key, spec.blur, cx);
        }
    }

    /// 主区域背景图那一层。没配、还没加载完、加载失败都返回 `None`，
    /// 界面退回纯色 —— 一张图缺失不该让整个背景空掉。
    pub(crate) fn render_theme_bg(&self) -> Option<AnyElement> {
        let spec = theme::background()?;
        let key = spec.image.to_string_lossy().to_string();
        let img = match self.shown_images.get(&key) {
            Some(ShownImage::Ready(img)) => img.clone(),
            _ => return None,
        };
        let fit = match spec.fit {
            theme::BgFit::Cover => gpui::ObjectFit::Cover,
            theme::BgFit::Contain => gpui::ObjectFit::Contain,
        };
        Some(
            gpui::img(gpui::ImageSource::Image(img))
                .absolute()
                .inset_0()
                .size_full()
                .object_fit(fit)
                // 半透明压在主区域底色之上：正文是直接画在底色上的，
                // 图不降透明度会把字压得看不清
                .opacity(spec.opacity)
                .into_any_element(),
        )
    }

    /// 按滚轮方向缩放弹窗里的图。返回是否真的变了。
    ///
    /// 捕获路径和冒泡路径共用这一份，免得两边方向相反。
    pub(crate) fn zoom_by_wheel(&mut self, e: &ScrollEvent) -> bool {
        let Some(v) = self.image_viewer.as_mut() else {
            return false;
        };
        // 不同后端的单位不一样：精确滚动给像素，经典滚轮给行。
        // 只认一种的话，在另一半设备上就是"滚了没反应"。
        let dy = match e.delta {
            gpui::ScrollDelta::Pixels(p) => f32::from(p.y),
            gpui::ScrollDelta::Lines(l) => l.y * 40.0,
        };
        if dy == 0.0 {
            return false;
        }
        // 向上滚放大（dy 为正是向下滚）
        let factor = if dy > 0.0 { 0.92 } else { 1.08 };
        let before = v.zoom;
        v.zoom = v.zoomed(factor);
        (v.zoom - before).abs() > f32::EPSILON
    }

    /// 拖动看图：按住左键把放大的图片挪一挪。
    ///
    /// 返回是否真的变了（没变就不必重绘 —— 鼠标每动一像素都重绘
    /// 整窗，不设这道门槛拖起来会发涩）。
    pub(crate) fn drag_image_pan(&mut self, pos: Point<Pixels>, viewport: Size<Pixels>) -> bool {
        let view = (
            f32::from(viewport.width) * ImageViewer::VIEW_W_RATIO,
            f32::from(viewport.height) * ImageViewer::VIEW_H_RATIO,
        );
        let Some(v) = self.image_viewer.as_mut() else {
            return false;
        };
        if !v.dragging {
            return false;
        }
        let dx = f32::from(pos.x) - f32::from(v.drag_from.x);
        let dy = f32::from(pos.y) - f32::from(v.drag_from.y);
        if dx.abs() < 0.5 && dy.abs() < 0.5 {
            return false;
        }
        // 基准是按下那一刻的偏移，不是上一帧的 —— 否则误差会累积，
        // 拖到边上被钳住之后，鼠标回退一半图才肯动
        let target = point(
            px(f32::from(v.pan_from.x) + dx),
            px(f32::from(v.pan_from.y) + dy),
        );
        let next = ImageViewer::clamp_pan(target, v.img_size(), view);
        if f32::from(next.x) == f32::from(v.pan.x) && f32::from(next.y) == f32::from(v.pan.y) {
            return false;
        }
        v.pan = next;
        true
    }
}
