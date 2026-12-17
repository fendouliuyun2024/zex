//! Zex GUI 二进制。
//!
//! 视觉按参考设计稿实现：浅色主题、橙色品牌色、左侧会话栏、
//! 文档流消息、独立工具调用卡片、内嵌审批条。
//!
//! 双世界桥接的 UI 侧（ADR-002）：gpui 主线程只做渲染与输入，
//! 内核在独立 tokio 线程里跑，两者用 channel 通信。

// Windows：不要那个黑色控制台窗口。
//
// 没有这一行，rustc 默认把二进制编成 console 子系统 —— 双击 exe 会先弹出
// 一个终端停在后面，用户看到的第一个东西就是个黑框。GUI 程序要的是
// windows 子系统。
//
// 这里不分 debug/release：既然日志已经落到 `~/.zex/logs/zex.log`（见
// `zex_app::log_file`），就不必再靠控制台看输出了。调试要看实时日志：
//
//     tail -f ~/.zex/logs/zex.log        # Linux / macOS
//     Get-Content $HOME\.zex\logs\zex.log -Wait -Tail 50   # PowerShell
#![cfg_attr(windows, windows_subsystem = "windows")]
// 测试代码允许 unwrap/expect：断言失败就该 panic，生产代码里才禁止。
#![cfg_attr(test, allow(clippy::unwrap_used, clippy::expect_used))]

use std::collections::VecDeque;
use std::sync::Arc;

use gpui_kit::assets::IconName;
use gpui_kit::component::Icon;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::hover_card::HoverCard;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::menu::ContextMenuExt as _;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::message_scroller::{MessageScroller, MessageScrollerState};
use gpui_kit::component::text::{TextView, TextViewStyle, markdown};
use gpui_kit::*;

use tokio::sync::mpsc;
use zex_agent::ApprovalBroker;
use zex_app::theme::{self, palette};
use zex_core::{ApprovalId, ApprovalRequest, CoreEvent, RememberScope, UiCommand, Usage};

/// 界面快捷键动作。
///
/// `InterruptTask`：Esc 中断当前任务。
/// `HistoryPrev`/`HistoryNext`：输入框为空时 ↑↓ 回溯指令历史。
mod keys {
    #![allow(missing_docs)]
    gpui_kit::actions!(zex, [InterruptTask, HistorySearch]);
}
use keys::{HistorySearch, InterruptTask};

mod automation;
mod chat_events;
mod chat_input;
mod composer;
mod dashboard;
mod extensions;
mod im;
mod message_view;
mod panel;
mod settings;
mod sidebar;

// ─── 配色 ───
//
// 颜色不在这里定义：从 `zex_app::theme::palette()` 取语义名
// （`rgb(palette().text)`）。换一套配色 = 换一个 `Palette`，渲染代码不动。
const MONO: &str = "JetBrains Mono";

/// 消息正文字号与行高。
///
/// 界面里读得最多的字就是它。行高按 1.65 倍取（14 × 1.65 ≈ 23）：
/// 长段落（模型回复动辄两三屏）靠行距分隔比靠字号堆砌舒服得多。
const MSG_FONT: f32 = 14.0;
const MSG_LINE: f32 = 23.0;
/// 用户自己敲的那句话，比模型回复略大一点，便于回看时定位。
const USER_FONT: f32 = 14.5;

/// 信息流主内容的最大宽度。
///
/// 再宽，长段落一眼扫不完，视线要在两端来回跑。
const CONTENT_MAX_W: f32 = 960.0;

/// 工作台里嵌一个完整应用时的默认高度（逻辑像素）。
///
/// 应用是整屏界面，塞进 140px 的卡片高度里等于什么都看不见；
/// 360 大约是"能用，但还留得下工作台其它内容"的折中。
const APP_PANEL_HEIGHT: u32 = 360;
/// 信息流左侧那一列定位刻度的宽度。
///
/// 输入框要让开这一列，才能和正文左边缘对齐 —— 所以它得是个常量，
/// 不能在两处各写一个数字。
const NAV_RAIL_W: f32 = 34.0;
/// 导航条每条刻度占的高度：6px 行高 + 4px 间距。
const RAIL_ROW_H: f32 = 10.0;
/// 滑动窗口最多显示几条刻度。
const RAIL_MAX: usize = 30;
/// 翻页按钮一次移动几条。
const RAIL_STEP: usize = 10;
/// 信息流每行左右的内边距。
const FEED_PAD_X: f32 = 32.0;

/// 右侧面板默认宽度，以及拖拽的上下限。
const DEFAULT_PANEL_WIDTH: f32 = 420.0;
const MIN_PANEL_WIDTH: f32 = 320.0;
const MAX_PANEL_WIDTH: f32 = 900.0;
/// 组里的一步：一次调用 + 它的结果。
#[derive(Clone)]
struct ToolStep {
    name: String,
    args: String,
    risk: String,
    /// `None` 表示还没出结果（正在跑，或这一轮被中断了）。
    result: Option<ToolOutcome>,
    /// 给人看的参数视图。
    ///
    /// `args` 是给复制和排查用的原始 JSON，但直接摊在卡片上没人读得下去 ——
    /// 写文件的 content 被压成一行空格串，shell 的命令裹在两层引号里。
    /// 这里按工具类型预先算好一份人读的形态。
    preview: Option<ToolPreview>,
    /// `show_image` 的图片源（本地绝对路径或图片 URL）。
    ///
    /// 单独存一份而不是渲染时再解 `args`：这张图要异步加载、
    /// 要能点开，随时从 JSON 里掏容易和参数格式脱节。
    image_src: Option<String>,
}

/// 工具参数的"人话"形态。
#[derive(Clone)]
enum ToolPreview {
    /// 写入新文件：直接看内容。
    Write {
        /// 按扩展名取的高亮语言。
        lang: String,
        body: String,
    },
    /// 覆盖已有文件：看差异比看全文有用得多。
    Diff { lines: Vec<DiffLine> },
    /// 执行命令：命令本身，不需要 JSON 外壳。
    Command {
        text: String,
        /// 模型自述这条命令要做什么。只用于显示。
        about: Option<String>,
    },
}

/// diff 里的一行。
#[derive(Clone)]
struct DiffLine {
    kind: DiffKind,
    text: String,
}

#[derive(PartialEq, Eq, Clone, Copy)]
enum DiffKind {
    /// 未改动，作为上下文保留。
    Same,
    Removed,
    Added,
}

/// 工具执行结果。
#[derive(Clone)]
struct ToolOutcome {
    ok: bool,
    output: String,
}

/// 信息流里一张图的加载状态。
///
/// 三态而不是 `Option`：失败要能说清楚为什么（链接挂了 / 不是图片），
/// 否则用户只看到一个永远转不完的占位。
#[derive(Clone)]
enum ShownImage {
    /// 正在读文件或下载。
    Loading,
    /// 已解码，可以直接画。
    Ready(std::sync::Arc<gpui::Image>),
    /// 加载失败，附带原因。
    Failed(String),
}

/// 全屏看图。
struct ImageViewer {
    /// 图片源（本地绝对路径或 URL），也是缓存里的键。
    source: String,
    /// 缩放倍数。1.0 = 原始大小（但不超过窗口）。
    zoom: f32,
    /// 拖动偏移。(0, 0) = 图片居中。
    ///
    /// 放大之后一张截图往往比视口大好几倍，只能看到中间一块。
    /// 偏移量把"想看的那一块"挪到眼前。
    pan: Point<Pixels>,
    /// 是否正在拖动。按住左键移动时置位。
    dragging: bool,
    /// 按下时的鼠标位置。
    drag_from: Point<Pixels>,
    /// 按下时的偏移量。拖动算的是相对量，不记录起点会越拖越快。
    pan_from: Point<Pixels>,
}

impl ImageViewer {
    /// 缩放上下限。
    ///
    /// 下限卡在 0.1：再小就只剩一个点，用户会以为图没加载出来。
    /// 上限 8 倍够看清截图里的字，再往上像素就糊成方块了。
    const MIN_ZOOM: f32 = 0.1;
    const MAX_ZOOM: f32 = 8.0;

    /// 图片显示区占窗口的比例。
    ///
    /// 渲染和拖动钳制必须用同一组数字，否则拖到边上会先"空转"
    /// 一段距离才停 —— 因为两边算出来的边界不一样。
    const VIEW_W_RATIO: f32 = 0.92;
    const VIEW_H_RATIO: f32 = 0.82;

    fn new(source: String) -> Self {
        Self {
            source,
            zoom: 1.0,
            pan: point(px(0.0), px(0.0)),
            dragging: false,
            drag_from: point(px(0.0), px(0.0)),
            pan_from: point(px(0.0), px(0.0)),
        }
    }

    /// 按倍数缩放，夹在上下限之间。
    fn zoomed(&self, factor: f32) -> f32 {
        (self.zoom * factor).clamp(Self::MIN_ZOOM, Self::MAX_ZOOM)
    }

    /// 图片当前显示的像素尺寸。
    ///
    /// 用**确定值**而不是 `max_*`：只给上限的话，一张 300px 的小图
    /// 在 100%→200% 之间根本不变，看起来就像"缩放没反应"。
    fn img_size(&self) -> (f32, f32) {
        (
            (900.0 * self.zoom).clamp(80.0, 6000.0),
            (650.0 * self.zoom).clamp(60.0, 4000.0),
        )
    }

    /// 把偏移夹住，保证图片边缘不会离开视口边缘。
    ///
    /// 两个方向各自算"多出来的那一半"：图片比视口大多少，就能拖多远。
    /// 图片比视口小时上限是 0，也就拖不动 —— 否则能把图拖出屏幕外，
    /// 用户只会看到一片空白，还以为图没了。
    fn clamp_pan(pan: Point<Pixels>, img: (f32, f32), view: (f32, f32)) -> Point<Pixels> {
        let max_x = ((img.0 - view.0) / 2.0).max(0.0);
        let max_y = ((img.1 - view.1) / 2.0).max(0.0);
        point(
            px(f32::from(pan.x).clamp(-max_x, max_x)),
            px(f32::from(pan.y).clamp(-max_y, max_y)),
        )
    }
}

/// 在**捕获阶段**接管滚轮事件的包装元素。
///
/// 为什么需要它：消息流用的虚拟列表在 capture 阶段就处理滚动并可能
/// 截断事件，普通 `div().on_scroll()` 走的是 bubble —— 等轮到弹窗时，
/// 这次滚轮早被列表吃掉了。捕获阶段是自顶向下派发的，弹窗在最上层，
/// 所以能先拿到，再把事件截住不往下传（弹窗开着时滚轮不该滚动对话）。
type WheelHandler = std::rc::Rc<dyn Fn(&ScrollEvent, &mut Window, &mut App)>;

struct WheelCapture<E> {
    id: ElementId,
    child: E,
    handler: WheelHandler,
}

// `IntoElement` 不在这里写：gpui 有 `impl<T: Element> IntoElement for T`
// 的 blanket 实现，`WheelCapture<E: Element>` 已经自动获得它。
// 早期版本手写过一份，升级到 gpui-kit 0.11 后与之冲突（E0119）。

impl<E: Element> Element for WheelCapture<E> {
    type RequestLayoutState = E::RequestLayoutState;
    type PrepaintState = (E::PrepaintState, Hitbox, Bounds<Pixels>);

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        self.child.request_layout(id, inspector_id, window, cx)
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let child = self
            .child
            .prepaint(id, inspector_id, bounds, layout, window, cx);
        // 兜底：万一布局还是给了个空矩形，就按整窗算。
        // 空 hitbox 永远不会命中，滚轮会静默地穿透到下层 ——
        // 这种失败不报错，只能靠这里挡一道。
        let bounds = if bounds.size.width <= px(0.0) || bounds.size.height <= px(0.0) {
            Bounds {
                origin: point(px(0.0), px(0.0)),
                size: window.viewport_size(),
            }
        } else {
            bounds
        };
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        {
            use std::sync::atomic::{AtomicBool, Ordering};
            static PREPAINTED: AtomicBool = AtomicBool::new(false);
            if !PREPAINTED.swap(true, Ordering::Relaxed) {
                tracing::warn!(?bounds, "wheel-capture: prepaint 首次执行");
            }
        }
        (child, hitbox, bounds)
    }

    fn paint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (child_state, _hitbox, _) = prepaint;
        let handler = self.handler.clone();
        {
            use std::sync::atomic::{AtomicBool, Ordering};
            static PAINTED: AtomicBool = AtomicBool::new(false);
            if !PAINTED.swap(true, Ordering::Relaxed) {
                tracing::warn!("wheel-capture: paint 首次执行（元素在渲染树里）");
            }
        }
        // 只处理这一帧的滚轮。`on_mouse_event` 的监听器每帧重建，
        // 所以弹窗关掉之后就不用再收拾。
        //
        // 不查 hitbox：`window.on_mouse_event` 的监听器是**全局按序派发**的，
        // 压根不看鼠标命中哪个元素（`should_handle_scroll` 是我们自己加的
        // 过滤条件，而它一直没成立过）。弹窗铺满整个窗口，
        // 事件能到这里就等于落在弹窗上，直接接住即可。
        window.on_mouse_event(move |event: &ScrollEvent, phase, window, cx| {
            if phase != DispatchPhase::Capture {
                return;
            }
            tracing::warn!(
                target: "zex::wheel",
                ?bounds,
                delta = ?event.delta,
                "弹窗捕获到滚轮"
            );
            handler(event, window, cx);
            cx.stop_propagation();
        });
        self.child
            .paint(id, inspector_id, bounds, layout, child_state, window, cx);
    }
}

/// 从 `show_image` 的参数里取图片源。
///
/// 其它工具一律返回 `None` —— 只有这个工具的参数里 `source`
/// 是"要展示的图片"，别的工具的同名字段不是。
fn image_src_for(name: &str, args: &serde_json::Value) -> Option<String> {
    if name != "show_image" {
        return None;
    }
    args.get("source")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// 从历史工具结果的文本里把截图路径找回来。
///
/// `browser_screenshot` 的路径不在参数里 —— 那是运行时才生成的，
/// 参数只有 `{"full_page":true}`。所以重开会话后卡片上就没了图，
/// 只剩一句"已保存到某处"。路径本身在输出第一行，按
/// [`zex_tools::browser::SHOT_SAVED_PREFIX`] 这个约定取出来。
fn image_src_from_tool_result(name: Option<&str>, content: &str) -> Option<String> {
    // 限定工具名：别的工具输出里碰巧出现同样的话，不该被当成图。
    // 名字缺失时放行 —— 前缀足够特殊，误判概率可以忽略。
    if !matches!(name, Some("browser_screenshot") | None) {
        return None;
    }
    let rest = content.strip_prefix(zex_tools::browser::SHOT_SAVED_PREFIX)?;
    let path = rest.lines().next()?.trim();
    if path.is_empty() {
        return None;
    }
    Some(path.to_string())
}

/// 从一串消息里收集所有要展示的图片源。
fn collect_image_sources(items: &[MsgItem]) -> Vec<String> {
    let mut out = Vec::new();
    for m in items {
        if let MsgKind::ToolGroup { steps } = &m.kind {
            for step in steps {
                if let Some(src) = &step.image_src {
                    out.push(src.clone());
                }
            }
        }
    }
    out
}

/// 读一张图的字节。
///
/// **阻塞**，必须在独立线程里调用（见 [`View::ensure_image`]）。
fn load_image_bytes(source: &str) -> Result<Vec<u8>, String> {
    if source.starts_with("http://") || source.starts_with("https://") {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("无法创建网络运行时: {e}"))?;
        rt.block_on(async {
            let client = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(30))
                .user_agent("Mozilla/5.0 (compatible; Zex/0.1)")
                .build()
                .map_err(|e| format!("无法创建 HTTP 客户端: {e}"))?;
            let resp = client
                .get(source)
                .send()
                .await
                .map_err(|e| format!("下载失败: {e}"))?;
            let status = resp.status();
            if !status.is_success() {
                return Err(format!("下载失败：HTTP {status}"));
            }
            let bytes = resp
                .bytes()
                .await
                .map_err(|e| format!("读取响应失败: {e}"))?;
            if bytes.len() > MAX_IMAGE_BYTES {
                return Err(format!(
                    "图片 {} MB，超过 {} MB 上限",
                    bytes.len() / 1024 / 1024,
                    MAX_IMAGE_BYTES / 1024 / 1024
                ));
            }
            Ok(bytes.to_vec())
        })
    } else {
        let meta = std::fs::metadata(source).map_err(|e| format!("读不到文件: {e}"))?;
        if meta.len() as usize > MAX_IMAGE_BYTES {
            return Err(format!(
                "文件 {} MB，超过 {} MB 上限",
                meta.len() / 1024 / 1024,
                MAX_IMAGE_BYTES / 1024 / 1024
            ));
        }
        std::fs::read(source).map_err(|e| format!("读取失败: {e}"))
    }
}

/// 把图片模糊成"毛玻璃"用的底图。
///
/// 先缩到一半再模糊：1920×1200 直接做大半径高斯要几百毫秒，缩一半后
/// 快约四倍；显示时 GPUI 会再把小图放大，放大本身就是一层柔化。
///
/// 输出 PNG 而不是 JPEG：模糊后的图几乎没有高频细节，PNG 压缩率很高，
/// 而且不会有 JPEG 的块状伪影 —— 那种伪影在模糊图上特别显眼。
fn blur_image_bytes(bytes: &[u8], radius: f32) -> Result<Vec<u8>, String> {
    let img = image::load_from_memory(bytes).map_err(|e| format!("解码失败: {e}"))?;
    let (w, h) = (img.width(), img.height());
    if w == 0 || h == 0 {
        return Err("图片尺寸为 0".into());
    }
    // 缩一半：省掉四分之三的解码内存，大半径模糊也快得多。但本来就不大的
    // 图缩完再放大回去会糊成色块，那就不缩。
    //
    // 用**短边**判断，宽高分别取 max 会让 200×120 变成 160×160 —— 画面被
    // 拉伸变形，这个坑测试抓到过一次。
    let (tw, th) = if w.min(h) >= 320 {
        (w / 2, h / 2)
    } else {
        (w, h)
    };
    let small = img.resize_exact(tw, th, image::imageops::FilterType::Triangle);
    // radius 是给原图定的，缩过一半就按一半算
    let sigma = (radius / 2.0).max(0.1);
    let blurred = image::imageops::blur(&small, sigma);

    let mut out = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut out);
    blurred
        .write_to(&mut cursor, image::ImageFormat::Png)
        .map_err(|e| format!("编码失败: {e}"))?;
    Ok(out)
}

/// 按文件头判断图片格式。
///
/// 不看扩展名：`show_image` 收到的也可能是下载来的图片，
/// 服务器给的扩展名和真实格式对不上是常事，按魔数判最稳。
fn sniff_image_format(bytes: &[u8]) -> gpui::ImageFormat {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        gpui::ImageFormat::Png
    } else if bytes.starts_with(&[0xFF, 0xD8]) {
        gpui::ImageFormat::Jpeg
    } else if bytes.starts_with(b"GIF8") {
        gpui::ImageFormat::Gif
    } else if bytes.len() > 12 && bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP" {
        gpui::ImageFormat::Webp
    } else if bytes.starts_with(b"BM") {
        gpui::ImageFormat::Bmp
    } else {
        // 兜底按 PNG 试一次：解码失败会显示成裂图，比直接拒绝好 ——
        // 有些格式（比如 apng）魔数和 PNG 一样
        gpui::ImageFormat::Png
    }
}

/// 单张图片的字节上限。
///
/// 20MB：够放下手机拍的图和大多数截图，再大的多半是误传了原始素材，
/// 塞进 GPUI 的纹理里会把显存吃满。
const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;

impl MsgItem {
    /// 这条消息在信息流里的唯一标识，用于记住「哪个工具卡被展开了」。
    ///
    /// 用序号而不是消息下标：下标会随着新消息追加、会话切换而漂移，
    /// 展开状态会莫名其妙跳到别人身上。
    fn key(&self, idx: usize) -> String {
        format!("row-{idx}")
    }
}

/// 消息里的一张图。
///
/// 只记引用和媒体类型，**不扣着原始字节**。早先这里存的是
/// `Arc<gpui::Image>`，而它带着完整的图片字节 —— 一个会话贴二十张截图
/// 就是几百 MB 常驻内存，可那些图大多永远不会被滚到第二次。
/// 现在字节在渲染到它时才从 blob 取，取过的留在 `image_cache` 里周转。
#[derive(Clone, Debug)]
struct MsgImage {
    /// `blob:<sha256>`（新数据）或内联 base64（旧数据）。
    blob_id: String,
    /// 如 `image/png`。
    media_type: String,
}

impl MsgImage {
    /// 纹理缓存的键。
    ///
    /// 对引用本身取摘要：同一张图在多个会话里出现也是同一个键，只解一次。
    fn key(&self) -> u64 {
        image_id(self.blob_id.as_bytes())
    }
}

#[derive(Clone)]
enum MsgKind {
    /// 用户消息。
    User {
        /// 随消息一起提交的图片（只存引用，字节渲染时才取）。
        images: Vec<MsgImage>,
    },
    Assistant,
    /// 连续的一串工具调用。
    ///
    /// 一轮里模型常常连着调好几个工具（读文件、跑命令、再读…），
    /// 每次一张卡会把整屏刷满，真正要读的回复被挤到看不见的地方。
    /// 所以按"连续的调用"聚成一组，默认只占一行。
    ToolGroup {
        steps: Vec<ToolStep>,
    },
    /// 模型的思考过程（provider 支持时才有）。
    ///
    /// 默认折叠成一行：推理往往几百上千字，摊开会把正文顶下去；
    /// 但它解释「模型为什么这么做」，需要时得能翻出来。
    Thinking,
    System,
    /// 子智能体的一步动作。缩进显示在主对话里，
    /// 让用户不切视图也知道后台那些 agent 在干什么。
    SubAgentStep {
        /// 哪个 agent。
        agent: String,
        /// 工具名。
        name: String,
        /// 参数摘要。
        args: String,
    },
}

/// 右侧面板正在看哪个子智能体。
///
/// 单独一块而不是切主会话：用户想「看一眼它在干什么」，
/// 不是「离开当前对话」。
struct SubAgentPanel {
    /// agent 标识。
    id: String,
    /// 它占的会话 id。
    session: String,
    /// 职责描述，显示在面板标题下方。
    description: String,
    /// 状态标签。
    status: String,
    /// 已经发生的消息。
    messages: Vec<MsgItem>,
    /// 正在流式输出的文本。
    streaming: Option<String>,
}

/// 右侧面板的一个标签页。
enum PanelTab {
    /// 子智能体执行过程。
    SubAgent(SubAgentPanel),
    /// 文件预览。
    File(FilePreview),
    /// 扩展面板（gpui-shell 脚本画的界面）。
    Extension(ExtensionPanel),
}

/// 应用界面放在哪。
///
/// 只有两种，且是互斥的：同一个 `ScriptView` 只能在一个地方渲染，
/// 同时挂两处会共享状态、各自布局，行为不可预期。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Placement {
    /// 右侧面板（默认）：与应用并排，不打断对话。
    Panel,
    /// 主区域：独占中间那块，画布更大。
    Main,
}

/// 面板当前该渲染哪一页。
///
/// **`active` 优先。** 这里曾经写成"永远取第一个留在面板里的页"，
/// 结果是点标签改了 `active` 却什么也不发生 —— 单开一个应用时
/// `active` 恰好是 0，看起来正常，开第二个才暴露。
///
/// 唯一需要兜底的情况：`active` 指向的应用被挪到了主区域，那个标签
/// 在标签栏里已经不显示了，再拿它渲染就和标签栏对不上。这时退到第一个
/// 还留在面板里的页。
fn resolve_active(tabs: &[PanelTab], active: usize) -> Option<usize> {
    let in_panel = |t: &PanelTab| match t {
        PanelTab::Extension(e) => e.placement == Placement::Panel,
        _ => true,
    };
    match tabs.get(active) {
        Some(t) if in_panel(t) => Some(active),
        _ => tabs.iter().position(in_panel),
    }
}

impl Placement {
    fn as_str(self) -> &'static str {
        match self {
            Self::Panel => "panel",
            Self::Main => "main",
        }
    }

    /// 认不出来的一律当面板：配置是给人手改的，写错词不该让应用消失。
    fn parse(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "main" => Self::Main,
            _ => Self::Panel,
        }
    }
}

/// 一个已挂载的扩展面板。
struct ExtensionPanel {
    /// 扩展 id。
    id: String,
    /// 展示名，用于标签。
    name: String,
    /// 它专用的会话 id（`ext-<id>`）。事件按它归位。
    session: String,
    /// 这块界面渲染在哪。切换只改这个值，`view` 始终待在这里不动 ——
    /// 移动 Entity 会牵出重挂、重跑脚本、会话迁移一连串问题。
    placement: Placement,
    /// 脚本 View。`None` = 还没挂上 / 挂失败。
    view: Option<gpui::Entity<zex_extension::ScriptView>>,
    /// 挂载失败的原因。
    error: Option<String>,
    /// 正在把这个扩展的回复攒起来。
    streaming: Option<String>,
    /// 状态栏文字。
    status: String,
    /// 还没得到确认的网络申请（主机清单）。`Some` = 该弹确认卡片。
    net_request: Option<Vec<String>>,
    /// 还没得到确认的剪贴板申请。`true` = 该弹确认卡片。
    clip_request: bool,
    /// 它申请了剪贴板的哪一半（卡片上的措辞要用）。
    clip_read: bool,
    clip_write: bool,
}

impl PanelTab {
    /// 标签上显示的名字。
    fn title(&self) -> String {
        match self {
            PanelTab::SubAgent(p) => p.id.clone(),
            // 只取文件名：完整路径太长，三个标签一挤就全变成
            // "crates/zex..."。真实路径在内容区顶部还写着一份
            PanelTab::File(f) => f
                .display
                .rsplit('/')
                .next()
                .unwrap_or(f.display.as_str())
                .to_string(),
            PanelTab::Extension(e) => e.name.clone(),
        }
    }

    /// 去重用的键：同一个文件/同一个 agent 只占一个标签。
    fn key(&self) -> String {
        match self {
            PanelTab::SubAgent(p) => format!("agent:{}", p.session),
            PanelTab::File(f) => format!("file:{}", f.path),
            PanelTab::Extension(e) => format!("ext:{}", e.id),
        }
    }
}

/// 文件预览。
struct FilePreview {
    /// 绝对路径：既是标签唯一键，也用于重新读取。
    path: String,
    /// 相对工作目录的显示名（短，适合放标签上）。
    display: String,
    /// 文件内容（超长会截断）。
    content: String,
    /// 语法高亮的语言名，空串表示不着色。
    lang: String,
    /// 截断/读取异常之类的说明。
    note: Option<String>,
}

/// 右侧面板：一组标签页，当前激活其中一页。
struct RightPanel {
    tabs: Vec<PanelTab>,
    active: usize,
}

/// 待发送的附件。
///
/// 图片走 `Part::Image`（provider 会转成 base64 data URL），
/// 其它文件以路径形式进上下文 —— 模型用 fs_read 自己读。
#[derive(Clone)]
struct Attachment {
    /// 绝对路径。粘贴进来的图片没有真实路径，用一个虚拟标识代替 ——
    /// 它只用于去重，不进模型上下文。
    path: std::path::PathBuf,
    /// 显示名（文件名）。
    name: String,
    /// 图片则已读成 base64，否则为 None。
    image_b64: Option<String>,
    /// 图片的 MIME 类型。
    media_type: String,
}

#[derive(Clone)]
struct MsgItem {
    kind: MsgKind,
    text: String,
}

/// 上一轮没跑完时用户又发的一条输入。
///
/// 存下来而不是丢掉：用户看着模型跑，想起一句要补充的，发出去就该算数。
/// 等这一轮 `TurnEnded` 再按顺序发，不打断正在做的事。
struct QueuedPrompt {
    text: String,
    /// 发给内核的图片引用。
    images: Vec<zex_core::message::ImageRef>,
    /// 界面上画缩略图用。
    shown: Vec<MsgImage>,
    /// 是不是已经作为 steering 投给正在跑的那一轮了。
    ///
    /// `true` 的条目在收到 `SteerApplied` 后从队列里划掉；万一没等到回执
    /// （插话赶在轮末到达），它会在 `TurnEnded` 时作为 follow-up 补发一次。
    /// 两种路径只有一个会成功，不会重复。
    steered: bool,
}

/// 一条短暂浮出来的提示。
///
/// 只在**后台会话**跑完时用：用户正盯着看的那个会话，结果就在眼前，
/// 再弹一张卡片只是噪音。
struct Toast {
    /// 用于定时移除和做渲染 key。
    id: u64,
    text: String,
    /// 点它跳过去的会话。
    session: Option<String>,
    kind: ToastKind,
}

/// 提示的语义色彩。
#[derive(Clone, Copy, PartialEq, Eq)]
enum ToastKind {
    /// 任务完成。
    Done,
    /// 出错。
    Error,
}

/// 新建自动任务时能选的节奏类型。
///
/// 第一期只开放这两种。"每周哪几天"在存储层已经支持（`Schedule::Weekly`），
/// 但界面上要一个七选一的多选控件，等这一版跑顺了再加。
#[derive(Clone, Copy, PartialEq, Eq)]
enum AutoKind {
    /// 每 N 小时（整点对齐）。
    Hours,
    /// 每天某个时刻。
    Daily,
}

/// 主区域显示什么。
#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    /// 工作台：离开期间发生了什么。
    Dashboard,
    /// 自动任务：什么时候自动跑什么。
    Automations,
    /// 对话。
    Chat,
}

/// 设置页的分区。
#[derive(Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    /// 人格：用户给助理设定的语气与称呼。
    Persona,
    /// 会话：只对当前会话生效的预设。
    Session,
    /// 外观：明暗与主题。
    Appearance,
    /// 模型与 provider。
    Model,
    /// 技能（预留）。
    Skill,
    /// MCP 服务（预留）。
    Mcp,
    /// 扩展（gpui-shell 脚本面板）。
    Extension,
    /// 聊天平台（飞书等）：在外面也能用这个助理。
    Im,
    /// 版本、路径等信息。
    About,
}

/// 会话列表项。
#[derive(Clone)]
struct SessionItem {
    id: String,
    title: String,
    /// 这个会话上次用的模型（`provider/model`），空=用配置默认。
    model: String,
    /// 这个会话上次的运行模式。
    mode: zex_core::RunMode,
}

/// 主视图。
struct ChatView {
    /// 多行输入。真实任务描述经常是分点的，单行框里滚动查看太难受。
    input: Entity<TextareaState>,
    messages: Vec<MsgItem>,
    streaming: Option<String>,
    /// 哪些会话正在跑任务。
    ///
    /// 侧栏据此打点：内核支持并行执行，用户得能一眼看出别的会话还在干活，
    /// 否则切走之后就跟忘了它们一样。
    running_sessions: std::collections::HashSet<String>,
    /// 后台会话跑完的提示。自动消失，不需要用户处理。
    toasts: Vec<Toast>,
    /// 递增的提示 id。
    next_toast_id: u64,
    /// 这一轮是否还在跑（从提交到 `TurnEnded`）。
    ///
    /// 不能用 `streaming.is_some()` 代替：每次工具调用前 `flush_streaming`
    /// 会把累积的文本落盘并从 `streaming` 里取走，于是**工具执行期间**
    /// 它一直是 `None`。用那个当判据，停止键就在每个工具调用的空档里
    /// 闪一下不见、下一步又冒出来 —— 看起来像任务已经结束了。
    running: bool,
    /// 已经发过取消，等后端把这一轮收尾。
    ///
    /// 单独一个字段是为了让按钮给出反馈：点了停止却什么变化都没有，
    /// 用户只会再点三次（`cancel` 本身是幂等的，但看起来像坏了）。
    cancelling: bool,
    /// 上一轮还在跑时用户又发的话，排队等这一轮结束。
    ///
    /// 以前是直接拒收（`submit` 里 `streaming.is_some()` 就 return），
    /// 用户发出去的话凭空消失，输入框还清空了 —— 最容易让人以为程序坏了。
    queued: VecDeque<QueuedPrompt>,
    /// 任务快照（工作台展示用）。
    tasks: Vec<zex_store::tasks::TaskRecord>,
    /// 当前显示的是工作台还是对话。
    mode: ViewMode,
    /// 重命名会话用的输入框（侧栏内联编辑）。
    rename_input: Entity<InputState>,
    /// 飞书配置：App ID。
    im_app_id: Entity<InputState>,
    /// 飞书配置：App Secret。
    im_app_secret: Entity<InputState>,
    /// 飞书配置：允许操作的用户 open_id，逗号或换行分隔。
    im_allowed: Entity<InputState>,
    /// 正在为哪条会话挑聊天群（打开设置页时定的目标）。
    ///
    /// `None` = 没人在挑，设置页按"当前选中的会话"走。
    im_bind_target: Option<String>,
    /// 聊天窗口列表的搜索框。
    ///
    /// 群多了必须有：一百个群一路滚下去找某一串 `oc_…` 不现实。
    im_chat_filter: Entity<InputState>,
    /// 「新建关联」表单是否展开。
    ///
    /// 展开后是"输入 chat_id + 从会话列表里挑一个" —— 不需要先去侧栏
    /// 选中目标会话，一步到位。
    im_new_bind_open: bool,
    /// 表单里选中的会话。
    im_new_bind_session: Option<String>,
    /// 手动输入要关联的聊天地址（`oc_` 群 / `ou_` 个人）。
    ///
    /// 为什么要手填：地址列表只收录"发过消息的"，而用户常常是先想配好、
    /// 再让人来用 —— 总不能要求对方先发一句废话才能配。
    im_bind_input: Entity<InputState>,
    /// 运行中的 IM 渠道。
    ///
    /// 存 `Arc<dyn ImChannel>` 而不是具体类型：界面只关心
    /// "有几个渠道、通没通"，不关心是哪个平台。
    im_channels: Vec<Arc<dyn zex_im::ImChannel>>,
    /// 各渠道的连接状态，键是渠道名。
    im_status: std::collections::BTreeMap<String, zex_im::ChannelStatus>,
    /// 见过的聊天地址（哪怕还没绑定）：地址 → 给人看的标签。
    ///
    /// 两种地址都算：群的 `chat_id`（`oc_…`）和个人的 `open_id`（`ou_…`）。
    /// 私聊时两者都能定位到同一个人，但用户手上往往只有 open_id ——
    /// 邀请他绑定的时候要把这个 id 报出来。
    ///
    /// 只存在内存里：重启后重新发一条消息就又有了。
    im_seen_chats: std::collections::BTreeMap<String, String>,
    /// IM 会话映射：飞书 chat_id → 本机会话 id。
    ///
    /// 同一个聊天窗口的多轮对话要落在同一个会话里，否则上下文全断，
    /// 用户每句话都要重新自我介绍。
    ///
    /// 值是配置里**用户绑定的**会话；没绑定过的不在这里，
    /// 走 `im-<chat_id>` 的自动派生（见 [`Self::session_for_chat`]）。
    im_sessions: std::collections::BTreeMap<String, String>,
    /// 正在就地重命名的会话 id（`None` 表示没有）。
    ///
    /// 用 id 而不是 bool：菜单可以对任意一行发起重命名，
    /// 而不只是当前会话。
    renaming: Option<String>,
    /// 消息区的虚拟列表状态。
    ///
    /// 之前用手写的 `ScrollHandle` + `overflow_y_scrollbar`，但实测
    /// `bounds` 与 `max_offset` 恒为 0（容器没拿到尺寸），滚动定位
    /// 从未生效过。改用组件库的 `MessageScroller`：它内置
    /// `FollowMode::Tail`，新内容到达时自动贴底，切会话时 `reset`
    /// 即可，且是虚拟列表，几百条消息也不会卡。
    scroller: Entity<MessageScrollerState>,
    /// 图片纹理的周转缓存。
    ///
    /// 消息里只留 `blob:` 引用，真正的字节在这里按需解码并限量保留：
    /// 屏幕上同时看得到的就那几张，没必要把整个会话的图都扣在手里。
    /// 用 `RefCell` 是因为渲染是 `&self`，而填缓存要改内容 ——
    /// GPUI 是单线程的，不存在竞争。
    image_cache: std::cell::RefCell<std::collections::VecDeque<(u64, std::sync::Arc<gpui::Image>)>>,
    running_tool: Option<String>,
    status: String,
    approval: Option<ApprovalRequest>,
    cmd_tx: mpsc::Sender<UiCommand>,
    broker: Arc<ApprovalBroker>,
    sessions: Vec<SessionItem>,
    active_session: String,
    /// 用户点了关闭、但还有任务在跑时，先停下来问一句。
    confirm_close: bool,
    /// 子智能体团队。非空时在对话里显示一块团队面板。
    team: Vec<zex_core::event::SubAgentView>,
    /// 右侧面板：正在看的子智能体。
    right_panel: Option<RightPanel>,
    /// 待发送的附件。
    attachments: Vec<Attachment>,
    /// 上一次输入的长度，用来发现"粘进来一大段"。
    last_input_len: usize,
    /// 正在录音。
    recording: Option<zex_voice::Recording>,
    /// 正在等转写结果。
    transcribing: bool,
    /// 斜杠命令菜单是否展开。
    slash_open: bool,
    /// `@` 引用的候选文件（懒加载，只扫一次）。
    file_index: Option<Vec<String>>,
    /// `@` 菜单是否展开。
    at_open: bool,
    /// Ctrl+R 的历史列表是否展开。
    history_search_open: bool,
    /// 弹出菜单里当前选中第几项。
    menu_cursor: usize,
    /// 本轮用哪个模型（`provider/model`）；None 用配置默认。
    selected_model: Option<String>,
    /// 可选的模型清单，按 provider 分组：一级机构，二级模型。
    models_by_provider: std::collections::BTreeMap<String, Vec<String>>,
    /// 默认模型所属的 provider，用于菜单里的选中标记。
    active_provider: String,
    /// `/`、`@` 菜单的方向键拦截器。
    ///
    /// 必须走 `intercept_keystrokes`：输入框把 up/down 绑成了移动光标，
    /// keybinding 先于 key listener 执行并停掉事件，
    /// `capture_key_down` 在这里根本收不到方向键。
    _key_interceptor: Option<gpui::Subscription>,
    /// 设置页是否打开（None = 没开），以及停在哪个分区。
    settings: Option<SettingsTab>,
    /// `config.json` 的原始内容：设置页要展示、也要能改。
    config: zex_app::FileConfig,
    /// 已加载的技能库。
    skills: std::sync::Arc<zex_skill::SkillRegistry>,
    /// MCP 连接结果（启动后填充）。
    mcp_status: Vec<zex_mcp::ServerStatus>,
    /// provider 编辑表单：外层 Some 表示表单开着，内层 Some(name) 表示改现有的。
    provider_form: Option<Option<String>>,
    /// 等待确认删除的 provider 名。
    provider_pending_delete: Option<String>,
    /// 正在给哪个 provider 添加模型（provider 名）。
    adding_model_for: Option<String>,
    /// models.dev 目录（`None` = 还没加载出来）。
    ///
    /// 用 `Arc` 是因为渲染每帧都要读它，克隆整个目录太贵；
    /// 目录本身几 MB，也只该有一份。
    md_catalog: Option<std::sync::Arc<zex_app::models_dev::Catalog>>,
    /// 是否正在后台拉目录。
    md_loading: bool,
    /// 拉取失败的原因（`None` = 没失败过）。
    md_error: Option<String>,
    /// provider 表单里的目录搜索框。
    md_provider_q: Entity<InputState>,
    /// 添加模型面板里的搜索框。
    md_model_q: Entity<InputState>,
    /// 表单里选中的目录条目（provider id）。保存时据此带出模型清单。
    md_picked: Option<String>,
    /// provider 表单的输入框。
    pf_name: Entity<InputState>,
    pf_kind: Entity<InputState>,
    pf_base_url: Entity<InputState>,
    pf_key_env: Entity<InputState>,
    /// provider 表单的 API Key 明文（保存时写入 ~/.zex/.env）。
    pf_api_key: Entity<InputState>,
    /// API Key 是否明文显示。默认明文，可一键切回掩码。
    pf_key_visible: bool,
    /// 新模型名。
    pf_model: Entity<InputState>,
    /// MCP 服务表单：外层 `Some` 表示表单打开，内层是正在编辑的服务名
    /// （`None` 表示新增）。
    mcp_form: Option<Option<String>>,
    /// MCP 表单的输入框。
    mf_name: Entity<InputState>,
    mf_command: Entity<InputState>,
    mf_args: Entity<InputState>,
    mf_env: Entity<InputState>,
    /// 正在编辑参数的模型：`(provider, model)`。
    editing_params_for: Option<(String, String)>,
    /// 参数表单：温度、最大输出 token。
    pf_temperature: Entity<InputState>,
    pf_max_tokens: Entity<InputState>,
    /// 当前会话的运行模式。
    run_mode: zex_core::RunMode,
    /// 思考强度（每轮随 prompt 下发，不落会话）。
    thinking: zex_llm::ThinkingEffort,
    /// 正在编辑模型名。
    editing_model: bool,
    model_input: Entity<InputState>,
    /// 本会话发过的指令，↑ 回溯用。
    input_history: Vec<String>,
    /// 当前回溯到第几条（None = 正在编辑新内容）。
    history_cursor: Option<usize>,
    /// 开始回溯前的草稿，回溯回来要还原。
    history_draft: String,
    /// 各会话**没发出去**的草稿：会话 id → 文本。
    ///
    /// 输入框是同一个实例（重建 `TextareaState` 会丢焦点、输入法和光标），
    /// 所以切换会话时必须自己把内容搬走。不搬的话，在 A 会话说了一半的话
    /// 会原样出现在 B 的输入框里 —— 接着发出去就串到另一个会话了。
    drafts: std::collections::HashMap<String, String>,
    /// 哪些卡片被**展开**了（默认折叠的那几种：思考过程、技能正文）。
    ///
    /// 和 `collapsed_tools` 是反过来的两套：思考动辄几百上千字、技能正文
    /// 更长，默认摊开会把正文顶出屏幕；工具调用则相反 —— 默认收着等于
    /// 让用户逐条点开才能看见执行了什么。
    expanded_tools: std::collections::HashSet<String>,
    /// 鼠标正停在哪条刻度上（按消息下标记）。
    ///
    /// 用状态字段而不是 `group_hover`：那个是组件库的样式机制，实测改宽度
    /// 不生效（改 `visible` 却可以），只能自己记状态重绘。
    hovered_mark: Option<usize>,
    /// 导航条滑动窗口的手动起始位置（第几条用户输入）。
    ///
    /// `None` = 跟随阅读位置。用户点按钮或用滚轮挪过之后变成 `Some`，
    /// 窗口钉在那里 —— 他要看的是"别处"，不该被滚动位置拽回去。
    /// 等他滚动消息流（阅读位置变了），下一帧渲染时自动清回 `None`。
    rail_manual_start: std::cell::Cell<Option<usize>>,
    /// 上一帧的阅读位置。用来判断"是不是用户滚了消息流"：
    /// 变了就说明刚才那次窗口移动该作废了。
    rail_last_vis: std::cell::Cell<Option<usize>>,
    /// 当前这一帧实际用的窗口起点。滚轮事件要基于它增减 ——
    /// 事件回调里拿不到渲染时的局部变量。
    rail_current_start: std::cell::Cell<usize>,
    /// 哪些卡片被**收起**了（默认展开的那些：工具组本身）。
    ///
    /// 只到组这一层：组内的每一步仍然默认折叠，点开才看命令与输出。
    collapsed_tools: std::collections::HashSet<String>,
    /// 自动任务列表的缓存（进视图时从库里读一次）。
    ///
    /// 不做实时订阅：调度循环改的是 `next_run_at` 和 `last_status`，
    /// 用户在这个页面上停留的时间很短，进页面读一次就够。
    automations: Vec<zex_store::automations::Automation>,
    /// 正在编辑的草稿；`None` 表示不在编辑态。
    automation_draft: Option<zex_store::automations::Automation>,
    /// 右侧消息流里正在看的那个任务。
    ///
    /// 选中的是**任务**而不是会话：用户脑子里记的是"每天早上那个"，
    /// 不是某个 session id。会话由 `automation.session_id` 推导。
    automation_selected: Option<String>,
    /// 选中任务最近一次运行的完整过程（已转成可渲染的条目）。
    automation_msgs: Vec<MsgItem>,
    /// 信息流里展示过的图片，按源串缓存。
    ///
    /// 缓存而不是每帧重读：一张图解码一次就够，重复解码会让滚动掉帧；
    /// 而且远程图片重下一次就是白花流量。
    shown_images: std::collections::HashMap<String, ShownImage>,
    /// 人格名（单行）。进设置页时用已存的值填一遍。
    persona_name: Entity<InputState>,
    /// 人设说明（多行）。用 `Textarea` 而不是 `Input`：一段人设几十个字，
    /// 单行框里要左右滚动才看得全，写着难受。
    persona_instruction: Entity<TextareaState>,
    /// 用户对自己的介绍（多行）。和上面那个是一对：一个说助理是谁，
    /// 一个说用户是谁。
    user_profile_input: Entity<TextareaState>,
    /// 当前会话的预设（多行）。只对这一个会话生效，换会话就换内容。
    session_brief_input: Entity<TextareaState>,
    /// 正在全屏查看的图片。`None` 表示没有弹窗。
    image_viewer: Option<ImageViewer>,
    /// 上次扫图片时的「会话:条数」。避免每帧都遍历整个消息流。
    image_scan_key: String,
    /// 新建表单：名称 / 提示词 / 每天的时刻 / 每几小时。
    auto_name: Entity<InputState>,
    auto_prompt: Entity<InputState>,
    auto_time: Entity<InputState>,
    auto_hours: Entity<InputState>,
    /// 新建表单当前选的节奏类型。
    auto_kind: AutoKind,
    /// 自然语言输入框（「每天早上九点整理下载文件夹」）。
    auto_nl: Entity<InputState>,
    /// 正在解析中（网络往返期间按钮变灰）。
    auto_parsing: bool,
    /// 模型建议的权限。**只是展示用的建议**，生效的是 `auto_scope`。
    auto_suggested: zex_core::scope::AutoScope,
    /// 用户勾选出来的权限（默认全空 = 只读）。
    auto_scope: zex_core::scope::AutoScope,
    /// 手工添加权限时填的路径 / 命令名。
    auto_scope_input: Entity<InputState>,
    /// 侧栏会话列表的滚动状态。
    ///
    /// 只为了一件事：判断"下面还有没有会话"。没有 handle 就拿不到滚动
    /// 偏移量，也就没法在列表底部提示用户继续往下滚。
    session_scroll: gpui::ScrollHandle,
    /// 哪些 provider 的模型列表被展开了（按 provider 名记）。
    ///
    /// 从目录里选一家就带进十几个模型，anthropic 十八个、openrouter 四百多，
    /// 全铺出来会把其它 provider 顶出屏幕。
    models_expanded: std::collections::HashSet<String>,
    /// 已安装的扩展（目录扫描结果）。
    ///
    /// 只在设置页打开时刷新：扫描目录要读文件，没必要每帧做。
    extensions: Vec<zex_extension::Extension>,
    /// 已打开的扩展 → 脚本文件的最后修改时间（纳秒）。
    ///
    /// 用来做热重载：变了就重挂。`runtime.watch` 需要 `ShellRoot`，
    /// 而我们是面板挂载（View 直接塞进标签），用不了它。
    ext_mtimes: std::collections::HashMap<String, u128>,
    /// 扩展宿主（首次打开扩展时才建）。
    ///
    /// 建它就要起一个 QuickJS VM（十几 MiB 内存），所以不跟着启动走 ——
    /// 绝大多数会话用不到扩展。
    ext_host: Option<std::rc::Rc<zex_extension::ExtensionHost>>,
    /// 工作台上已挂载的扩展卡片：扩展 id → 脚本视图。
    ///
    /// 和右侧面板各自持有一份视图实例，不共用：同一个 `ScriptView`
    /// 只能渲染在一处（同时挂两处会共享状态、各自布局，行为不可预期）。
    dashboard_card_views:
        std::collections::HashMap<String, gpui::Entity<zex_extension::ScriptView>>,
    /// 卡片挂载失败的说明：扩展 id → 错误文本。
    ///
    /// 单独存而不是塞进视图：挂载失败根本没有视图可挂错误横幅，
    /// 得在卡片位置显示一段文字，否则用户看到的是一块空白。
    dashboard_card_errors: std::collections::HashMap<String, String>,
    /// 工作台卡片挂载时的脚本戳：扩展 id → `ext_stamp` 的结果。
    ///
    /// 和 `ext_mtimes` 分开两张表：那边记的是"右侧面板打开的"，这边记的是
    /// "工作台挂着的" —— 同一个扩展可以两边都开，重挂时机却不同。
    dashboard_card_stamps: std::collections::HashMap<String, u128>,
    /// 右侧子智能体面板的宽度（像素，可拖拽）。
    subagent_panel_width: f32,
    /// 正在拖面板边框。
    subagent_resizing: bool,
    /// 拖拽起点：按下时的鼠标 x 与当时的宽度。
    subagent_drag_origin: (f32, f32),
    /// 别的会话发来的授权请求。切到那个会话时再摆出来，
    /// 免得后台任务把当前视图顶掉。
    pending_approvals: Vec<(String, ApprovalRequest)>,
    /// 用来刷新待办列表。后台会话跑完时当前视图不动，但要更新任务。
    store: Arc<zex_store::Store>,
    cwd: String,
    model: String,
    usage: Usage,
    /// 上一次标题栏按下的时刻。
    ///
    /// 双击最大化要自己记时间：Windows 上第一击投递的 HTCAPTION
    /// 模态拖动循环会吞掉抬键消息，gpui 的连击计数到不了 2
    /// （实测确认），`ev.click_count == 2` 在那边基本等不到。
    /// 自己隔 500ms（系统双击时限）内再按下即视为双击，跨平台成立。
    titlebar_click_at: Option<std::time::Instant>,
}

/// 常见系统目录的第一段。
///
/// `/tmp`、`/home` 这种"只有一个词"的输入也可能是路径，不能因为不像
/// `/new` 那样带参数就当成命令吃掉。
const SYSTEM_ROOT_SEGMENTS: &[&str] = &[
    "home",
    "users",
    "tmp",
    "temp",
    "var",
    "etc",
    "usr",
    "opt",
    "root",
    "dev",
    "srv",
    "mnt",
    "media",
    "proc",
    "sys",
    "boot",
    "private",
    "system",
    "volumes",
    "bin",
    "sbin",
    "lib",
    "lib64",
    "run",
    "snap",
    "workspace",
    "project",
    "projects",
];

/// 图片纹理缓存最多留几张。
///
/// 屏幕高度就那么点，缩略图 120px 高，一屏最多看十来张；留 24 张
/// 够来回滚动时不必反复读盘，又不至于把整个会话的截图扣在内存里。
const IMAGE_CACHE_ENTRIES: usize = 24;

impl Render for ChatView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // 历史回放里的图片没有事件可挂钩子，渲染前补一次
        self.sync_images(cx);
        // 主题换了背景图的话，在这一帧把它读进来
        self.sync_theme_bg(cx);
        // 背景层挂在哪一层由 `scope` 决定：
        // - `main`：挂在主区域内部，侧栏保持自己的底色
        // - `sidebar`：挂到侧栏和主区域的共同容器 `body` 上，侧栏底色转透明
        // 挂在 `root` 上会让背景跑到标题栏下面去 —— root 是竖排（标题栏 + 内容）
        let bg_scope = theme::background().map(|b| b.scope);
        let bg_in_body = bg_scope.is_some_and(|s| s.covers_sidebar());
        // 铺满整窗（含标题栏）时，这一层要挂到 `root` 上 —— 挂在 body 上
        // 就只能在标题栏下面打转，图会在标题栏下沿断掉
        let bg_in_window = bg_scope.is_some_and(|s| s.covers_titlebar());
        let mut theme_bg = self.render_theme_bg();

        // ─── 消息流 ───
        // 交给组件库的虚拟列表：它用 FollowMode::Tail 贴住最新内容，
        // 用户往上翻时不会被强行拽回，翻回底部后自动恢复跟随。
        let weak = cx.entity().downgrade();
        let feed = MessageScroller::new("feed", self.scroller.clone(), move |ix, window, cx| {
            weak.update(cx, |view, cx| view.render_row(ix, window, cx))
                .unwrap_or_else(|_| div().into_any_element())
        })
        // 组件内部每行自带 `pb_8`（32px），加上外层的上下 padding，
        // 两条消息之间能空出近 50px —— 一屏没几轮就滑完了。
        // 这里覆盖掉，压到 6px；真正的视觉分组靠气泡和卡片自身的外形
        .with_row_style(gpui_kit::StyleRefinement::default().pb(px(6.0)))
        // 关掉组件自带的"跳到最新"浮标，下面自己画一个。
        //
        // 原因只有一个：那个浮标的 tooltip 是硬编码英文 "Jump to latest"，
        // 而且没有关掉的入口（`with_jump_button_label` 只能换字，
        // 换不掉那层气泡）。按钮本身有用，要留。
        .jump_button(false)
        .flex_1()
        .min_h(px(0.0))
        // 底色交给外层的 `main`：这里再铺一层不透明的，
        // 主题背景图就被整个盖住了
        .bg(gpui::transparent_black());

        // 左侧定位刻度 + 消息流。
        //
        // 整块**居中**而不是贴着侧栏：贴边时刻度看起来像侧栏的一部分，
        // 而且悬停预览往外一溢出就盖住会话列表。居中之后左边有留白，
        // 预览往哪边展开都不挡东西。
        //
        // `CONTENT_MAX_W` 是正文的阅读上限：再宽，长段落一眼扫不完，
        // 视线要在两端来回跑
        // 空会话不给一片白：换成引导页。虚拟列表本身留着不动，
        // 一旦有消息立刻回到原来的结构
        let feed_row = if self.messages.is_empty() && self.streaming.is_none() {
            div()
                .flex_1()
                .min_h(px(0.0))
                .flex()
                .items_center()
                .justify_center()
                .child(self.render_empty_state(cx))
        } else {
            div()
                .flex_1()
                .min_h(px(0.0))
                .flex()
                .justify_center()
                .child({
                    let mut wrap = div()
                        .w_full()
                        .max_w(px(CONTENT_MAX_W))
                        .flex()
                        // 浮标要绝对定位到消息流底部中央，得有个定位参照
                        .relative()
                        .child(self.render_nav_rail(window, cx))
                        .child(feed);

                    // 只有"没贴在底部"时才浮出来 —— 一直在的话，
                    // 它压着最后一行正文，反而碍事
                    if !self.scroller.read(cx).is_following_tail() {
                        wrap = wrap.child(
                            div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom(px(18.0))
                                .flex()
                                .justify_center()
                                .child(
                                    Button::new("jump-to-latest")
                                        .secondary()
                                        .icon(IconName::ArrowDown)
                                        .rounded_full()
                                        .border_1()
                                        .border_color(rgb(palette().border))
                                        .bg(rgb(palette().bg_main))
                                        // 不加 tooltip：在中文界面里挂一句英文注释
                                        // 比不解释更糟
                                        .on_click(cx.listener(|this, _: &ClickEvent, _w, cx| {
                                            let scroller = this.scroller.clone();
                                            scroller.update(cx, |st, cx| st.scroll_to_end(cx));
                                        })),
                                ),
                        );
                    }
                    wrap
                })
        };

        // ─── 底部区域 ───
        //
        // 横向边界和信息流完全一致：左边缘让开那一列刻度、再让开行内
        // 留白，右边留同样的空白。之前它铺满了整个可用宽度，比上面
        // 的正文宽出一大截，看着像两个不相干的界面上下叠着
        let mut bottom = div()
            .w_full()
            .max_w(px(CONTENT_MAX_W))
            .flex()
            .flex_col()
            .gap_3()
            .pl(px(NAV_RAIL_W + FEED_PAD_X))
            .pr(px(FEED_PAD_X))
            .pb_5()
            .mx_auto();

        if self.approval.is_some() {
            bottom = bottom.child(self.render_approval(cx));
        }
        bottom = bottom.child(self.render_composer(window, cx));

        let mut root = div()
            .size_full()
            .relative()
            // 拖文件进来：图片进上下文，其它按路径引用
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _window, cx| {
                this.add_attachments(paths.paths(), cx);
            }))
            .key_context(if self.menu_is_open() {
                // 菜单优先：上下键在候选里走
                "Zex ZexMenu"
            } else if self.input.read(cx).value().trim().is_empty() {
                "Zex ZexEmpty"
            } else {
                "Zex"
            })
            .on_action(cx.listener(|this, _: &InterruptTask, _window, cx| {
                // 看图弹窗在最上层，Esc 先关它 —— 和关对话框一个直觉
                if this.image_viewer.is_some() {
                    this.image_viewer = None;
                    cx.notify();
                    return;
                }
                // 菜单开着时 Esc 先关菜单，不打断任务
                if this.menu_is_open() {
                    this.slash_open = false;
                    this.at_open = false;
                    this.history_search_open = false;
                    cx.notify();
                    return;
                }
                // 设置页优先级高于"打断任务"：用户是在浏览，不是想取消干活
                if this.settings.is_some() {
                    this.settings = None;
                    cx.notify();
                    return;
                }
                if this.streaming.is_some() {
                    this.cancel(cx);
                } else if this.right_panel.is_some() {
                    this.right_panel = None;
                    cx.notify();
                }
            }))
            .on_action(cx.listener(|this, _: &HistorySearch, _window, cx| {
                this.history_search_open = !this.history_search_open;
                cx.notify();
            }))
            // 面板拖拽的移动与松手挂在整窗根容器上：
            // 手柄只有 5px 宽，鼠标一快就滑出去了，听手柄自己的
            // on_mouse_move 会在中途断掉。
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, window, cx| {
                // 看图拖动挂在整窗上：图片区只占窗口八成，鼠标一快就
                // 拖到区外，挂图片自己的 on_mouse_move 会在中途断掉
                if this.drag_image_pan(e.position, window.viewport_size()) {
                    cx.notify();
                    return;
                }
                if !this.subagent_resizing {
                    return;
                }
                let (origin_x, origin_w) = this.subagent_drag_origin;
                let delta = f32::from(e.position.x) - origin_x;
                // 手柄在左边缘：鼠标往左拖，面板变宽
                let w = (origin_w - delta).clamp(MIN_PANEL_WIDTH, MAX_PANEL_WIDTH);
                if (w - this.subagent_panel_width).abs() > 0.5 {
                    this.subagent_panel_width = w;
                    cx.notify();
                }
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _e: &MouseUpEvent, _w, cx| {
                    let mut dirty = false;
                    // 松手可能发生在图片区外，这里兜一道，
                    // 否则 dragging 会一直挂着，光标停在"抓取"状态
                    if let Some(v) = this.image_viewer.as_mut() {
                        if v.dragging {
                            v.dragging = false;
                            dirty = true;
                        }
                    }
                    if this.subagent_resizing {
                        this.subagent_resizing = false;
                        dirty = true;
                    }
                    if dirty {
                        cx.notify();
                    }
                }),
            )
            .flex()
            .flex_col()
            .bg(rgb(palette().bg_main))
            .text_color(rgb(palette().text));

        // 铺满整窗时，背景图插在标题栏**之前** —— 子元素的绘制顺序就是
        // 插入顺序，放在后面会盖住所有内容
        if bg_in_window {
            if let Some(bg) = theme_bg.take() {
                root = root.child(bg);
            }
        }
        root = root.child(self.render_titlebar(window, cx)).child({
            let mut main = div()
                .flex_1()
                .min_w(px(0.0))
                .h_full()
                .flex()
                .flex_col()
                // 背景图是绝对定位的，得有个定位参照
                .relative();
            // 背景层挂在 `body` 上时，这里不能再铺底色 —— 不透明的
            // 一层会把背景图整个盖住
            if !bg_in_body {
                // 兜底底色：没配背景图、或图还没加载完时看到的就是它
                main = main.bg(rgb(palette().bg_main));
                // 插在最前面 = 画在最底层，消息流和输入框都压在它上面
                if let Some(bg) = theme_bg.take() {
                    main = main.child(bg);
                }
            }
            if let Some(tab) = self.settings {
                // 设置页盖住主区：它是个"离开对话"的动作，
                // 和消息流并排没意义
                main = main.child(self.render_settings(tab, cx));
            } else {
                // 放到主区域的应用只在对话上下文里占位：
                // 用户点「工作台」是要看工作台，不该被应用挡住
                let main_app = if self.mode == ViewMode::Chat {
                    self.main_app()
                } else {
                    None
                };
                if let Some(app) = main_app {
                    main = main.child(self.render_main_app(app, cx));
                } else {
                    main = main.child(match self.mode {
                        ViewMode::Dashboard => self.render_dashboard(window, cx),
                        ViewMode::Automations => self.render_automations(cx),
                        ViewMode::Chat => {
                            // 团队入口已经收进编辑器，底部不再挂卡片：
                            // 它挡在消息流和输入框之间，长对话时很碍事
                            feed_row.into_any_element()
                        }
                    });
                }
                // 工作台模式下不需要输入框：还没决定要干什么。
                // 主区域被应用占着时同理 —— 输入框在应用下面露一条，
                // 点了也发不出去（对话区不在视野里）
                if self.mode == ViewMode::Chat && self.main_app().is_none() {
                    // 套一层横向居中：`main` 是竖向 flex，直接放一个
                    // 带 max_w 的子元素会被拉成整宽再被裁掉，
                    // 和上面 `feed_row` 的居中方式对不齐
                    main = main.child(div().w_full().flex().justify_center().child(bottom));
                }
            }
            let mut body = div().flex_1().min_h(px(0.0)).flex().relative();
            // window 模式下背景图在 root 上，这里必须保持透明 ——
            // 铺一层底色就把上面那张图整个盖住了
            if bg_in_body && !bg_in_window {
                // 侧栏和主区域共用同一张图：各画一遍会在边界处错位
                body = body.bg(rgb(palette().bg_main));
                if let Some(bg) = theme_bg.take() {
                    body = body.child(bg);
                }
            }
            let mut body = body.child(self.render_sidebar(cx)).child(main);
            // 面板是横排里的第三列。挂在 root 上会跑到标题栏下面去 ——
            // root 现在是竖排（标题栏 + 内容），面板会被当成第二行
            if self.right_panel.is_some() {
                body = body.child(self.render_right_panel(cx));
            }
            body.into_any_element()
        });

        // 关窗确认：压在整界面之上，挡住所有交互
        if self.confirm_close {
            root = root.child(self.render_close_confirm(cx));
        }
        // 看图弹窗压在正文之上、提示之下：
        // 图要看全，但"已保存"这类提示不能被它盖住
        if self.image_viewer.is_some() {
            root = root.child(self.render_image_viewer(window, cx));
        }
        // 提示浮在最上层，但不挡交互（只占右下角一小块）
        root = root.child(self.render_toasts(cx));
        root
    }
}

/// 侧栏毛玻璃的雾面厚度。
///
/// 0.55 是"图还看得出是图、但已经明显磨砂"的位置：再低就只剩一张糊照片，
/// 再高就和纯色侧栏没区别了。
const GLASS_FOG: f32 = 0.55;

/// 计算导航条滑动窗口的起点。
///
/// 三条规则的优先级是有讲究的：
///
/// 1. 用户翻过页、而且当前阅读点仍在他的窗口里 → 听他的，别把他拽回来；
/// 2. 读在末尾（跟着最新消息走）→ 窗口贴最后 `w` 条；
/// 3. 其余情况 → 让当前阅读点落在窗口中间，上下都留余量。
///
/// 抽成纯函数是为了能测：这几种情况在界面上很难手工复现（要制造
/// 94 条消息再滚到特定位置），而算错了用户会直接看到导航跳错地方。
fn rail_window_start(
    n: usize,
    w: usize,
    vis_pos: usize,
    following: bool,
    manual: Option<usize>,
) -> usize {
    if n == 0 || w == 0 {
        return 0;
    }
    let max = n.saturating_sub(w);
    match manual {
        // 手动位置（按钮/滚轮挪过的）优先。
        // 什么时候该作废由调用方判断 —— 它知道阅读位置有没有被人动过，
        // 这里拿不到那个信息
        Some(m) => m.min(max),
        None if following => max,
        None => vis_pos.saturating_sub(w / 2).min(max),
    }
}

/// 把一次滚轮的纵向位移换算成"翻几条刻度"。
///
/// 返回正数表示往下翻（看更新的消息），负数往上，0 表示这次事件太小、
/// 忽略掉 —— 高精度触控板会发出大量 1~2px 的碎事件，每个都翻一条会飞。
fn rail_scroll_steps(delta_y: f32) -> i32 {
    if !delta_y.is_finite() || delta_y.abs() < 8.0 {
        return 0;
    }
    // 40px 一条：比按钮的 10 条细，适合微调
    let step = (delta_y.abs() / 40.0).ceil() as i32;
    if delta_y > 0.0 { step } else { -step }
}

// ─── 渲染辅助 ───

/// 子智能体的动作该不该回流进 `active` 这个会话。
///
/// 两个条件都要满足：
/// - 它的会话不是 `active` 自己（否则那是主对话，本来就该显示）；
/// - 它是由 `active` 派出去的（`parent_session` 对得上）。
///
/// 少了后半条，别的会话派出的子智能体会把自己的执行过程写进
/// 用户正在看的会话里 —— 两条会话的内容串在一起，用户看到的是
/// 「我没让它干这个」。
fn mirrors_into_active(agent_session: &str, agent_parent: &str, active: &str) -> bool {
    agent_session != active && agent_parent == active
}

/// 切换会话时搬运输入框草稿，返回进入新会话后输入框应有的内容。
///
/// 输入框是**同一个实例**（重建 `TextareaState` 会丢焦点、输入法和光标），
/// 所以切换会话时必须自己把内容搬走。不搬的话，在 A 会话说了一半的话会
/// 原样出现在 B 的输入框里 —— 接着发出去就串到另一个会话了。
///
/// 空内容不存草稿：留一条空字符串在表里，等于把"这个会话有过草稿"这件事
/// 记住，可它什么也没有。
fn carry_draft(
    drafts: &mut std::collections::HashMap<String, String>,
    leaving: &str,
    arriving: &str,
    typed: &str,
) -> String {
    if typed.trim().is_empty() {
        drafts.remove(leaving);
    } else {
        drafts.insert(leaving.to_string(), typed.to_string());
    }
    drafts.get(arriving).cloned().unwrap_or_default()
}

/// 把表单里的文本解析成计划。返回 `None` 表示输入不合法。
fn schedule_from_form(
    kind: AutoKind,
    time: &str,
    hours: &str,
) -> Option<zex_store::automations::Schedule> {
    use zex_store::automations::Schedule;
    match kind {
        AutoKind::Daily => {
            let (h, m) = time.trim().split_once(':')?;
            let hour: u8 = h.trim().parse().ok()?;
            let minute: u8 = m.trim().parse().ok()?;
            if hour > 23 || minute > 59 {
                return None;
            }
            Some(Schedule::Daily { hour, minute })
        }
        AutoKind::Hours => {
            let n: u32 = hours.trim().parse().ok()?;
            if !(1..=24).contains(&n) {
                return None;
            }
            Some(Schedule::EveryHours { hours: n })
        }
    }
}

/// unix 秒 → 「03-10 09:00」。本地时区。
fn fmt_ts(ts: i64) -> String {
    chrono::DateTime::from_timestamp(ts, 0)
        .map(|d| {
            d.with_timezone(&chrono::Local)
                .format("%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|| "—".into())
}

/// 表单里的小标签。
fn label_text(text: &str) -> AnyElement {
    div()
        .text_xs()
        .text_color(rgb(palette().text_muted))
        .child(text.to_string())
        .into_any_element()
}

/// 侧栏的分区标题（目前只有"最近会话"）。
///
/// 11px / 600 / 灰，不参与 hover：它的作用是分段，不是可点的东西。
fn section_label(text: &str) -> impl IntoElement {
    div()
        .px_3()
        .pt_3()
        .pb_1()
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(palette().text_dim))
        .child(text.to_string())
}

/// 一块小标签。
///
/// 主信息流已经不用它了（"谁在说话"改由气泡和位置表达），只有子智能体
/// 面板还在用 —— 那里面同时有主对话和子 agent 的输出，需要一层区分。
fn role_label(text: &str) -> impl IntoElement {
    div()
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(palette().brand))
        .child(text.to_string())
}

fn pill(label: String, bg: u32, fg: u32) -> impl IntoElement {
    div()
        .px_2()
        .py(px(2.0))
        .rounded_full()
        .bg(rgb(bg))
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(fg))
        .child(label)
}

/// 从配置里取"每个应用被授权访问哪些主机"，交给扩展宿主做网络闸门。
fn grants_of(
    config: &zex_app::config::FileConfig,
) -> std::collections::BTreeMap<String, Vec<String>> {
    config.network_grants.clone()
}

/// 剪贴板授权表。
fn clip_grants_of(
    config: &zex_app::config::FileConfig,
) -> std::collections::BTreeMap<String, bool> {
    config.clipboard_grants.clone()
}

/// 两张授权表一起递给宿主。
///
/// 单开一个函数是因为之前踩过：三处 `set_grants` 各写一遍，加第二张表时
/// 漏一处就是"点了允许却还是读不到"。授权只有"全都传过去"这一种正确姿势。
/// 给扩展卡片用的宿主数据源。
///
/// 只读、结构化、不含消息正文：标题和统计足够做卡片，而正文里可能
/// 有用户粘贴的密钥。真正的出口是网络能力，那道闸另有授权。
fn host_data_provider(store: std::sync::Arc<zex_store::Store>) -> zex_extension::HostDataFn {
    std::sync::Arc::new(move |key: &str| match key {
        "tasks" => {
            let list = store
                .list_tasks_by_status(zex_store::tasks::TaskStatus::all_statuses(), 50)
                .ok()?;
            Some(serde_json::json!(
                list.iter()
                    .map(|t| {
                        // 标题为空时退回 prompt 开头：卡片上总得显示点什么
                        let title = if t.title.trim().is_empty() {
                            let p: String = t.prompt.chars().take(40).collect();
                            p
                        } else {
                            t.title.clone()
                        };
                        serde_json::json!({
                            "id": t.id,
                            "title": title,
                            "status": format!("{:?}", t.status),
                            "createdAt": t.created_at,
                            "endedAt": t.ended_at,
                        })
                    })
                    .collect::<Vec<_>>()
            ))
        }
        "sessions" => {
            let list = store.list_visible_sessions(30).ok()?;
            Some(serde_json::json!(
                list.iter()
                    .map(|s| serde_json::json!({
                        "id": s.id.as_str(),
                        "title": s.title,
                        "updatedAt": s.updated_at,
                    }))
                    .collect::<Vec<_>>()
            ))
        }
        "usage" => {
            // 今天零点（本地时区）：按用户感知的"今天"算，不是 UTC
            let start = chrono::Local::now()
                .date_naive()
                .and_hms_opt(0, 0, 0)
                .and_then(|dt| dt.and_local_timezone(chrono::Local).single())
                .map(|dt| dt.timestamp())
                .unwrap_or(0);
            let (messages, tokens) = store.usage_since(start).ok()?;
            Some(serde_json::json!({
                "messages": messages,
                "tokens": tokens,
            }))
        }
        _ => None,
    })
}

fn sync_grants(host: &zex_extension::ExtensionHost, config: &zex_app::config::FileConfig) {
    host.set_grants(grants_of(config));
    host.set_clipboard_grants(clip_grants_of(config));
}

/// 要不要弹剪贴板确认？
///
/// 与网络不同，这里没有"清单长大了要重问"的分支：权限是一个布尔值，
/// 不是一张会增删的名单。问过就记住了，拒绝也算记住。
fn pending_clipboard(config: &zex_app::config::FileConfig, ext: &zex_extension::Extension) -> bool {
    let wants = ext.request.clipboard_read || ext.request.clipboard_write;
    wants && !config.clipboard_grants.contains_key(&ext.id)
}

/// 加载这个应用时要不要弹网络确认？
///
/// 三种情况要问：
/// - 没问过（配置里没这个应用）；
/// - 清单后来**新增**了主机（模型可能自己加了一条）——这时老授权只覆盖
///   旧的那几条，新的一条该由人来定；
/// - 用户已经明确拒绝过（空列表）的**不**再问：问过一次"不要"就是不要。
fn pending_net(
    config: &zex_app::config::FileConfig,
    ext: &zex_extension::Extension,
) -> Option<Vec<String>> {
    let declared = &ext.request.network_hosts;
    if declared.is_empty() {
        return None;
    }
    let Some(granted) = config.network_grants.get(&ext.id) else {
        return Some(declared.clone());
    };
    if granted.is_empty() {
        // 明确拒绝过：别追着问
        return None;
    }
    let covered = declared.iter().all(|want| {
        granted
            .iter()
            .any(|have| have.trim().eq_ignore_ascii_case(want.trim()))
    });
    if covered {
        None
    } else {
        // 清单里出现了没被授权过的主机：重新问一次
        Some(declared.clone())
    }
}

/// 一轮为什么停下来 —— 给用户看的一句话。
///
/// 每种结局都要回答两件事：**做完了没有**、**我该做什么**。
/// 复杂任务可能跑好几个小时，没有一句明确的落款，用户没法判断
/// "是完成了还是又停在那儿了"。
fn end_reason_text(reason: &zex_core::EndReason, steps: u32, elapsed_ms: u64) -> String {
    let took = zex_agent::human_elapsed(std::time::Duration::from_millis(elapsed_ms));
    let scale = format!("共 {steps} 步，用时 {took}");
    match reason {
        zex_core::EndReason::Completed => format!("✓ 任务完成 · {scale}"),
        zex_core::EndReason::Cancelled => format!("■ 已按你的要求停下 · {scale}"),
        zex_core::EndReason::MaxSteps { limit } => format!(
            "⏸ 连续跑了 {limit} 步（已达配置上限）后停下 · {scale}。\
             回复「继续」可以接着做；要彻底不设上限，把配置里的 \
             `max_steps` 设为 0"
        ),
        zex_core::EndReason::BudgetExhausted => {
            format!("⏸ 上下文预算用尽，已停下 · {scale}。建议新开一个会话，或先让它总结当前进度")
        }
        zex_core::EndReason::Failed { message } => {
            format!("✗ 出错了：{message} · {scale}")
        }
    }
}

/// 窗口/任务栏图标。
///
/// 图标是一条折成 Z 的丝带（青蓝紫渐变，透明底），素材在 `assets/icon/`。
/// 这里嵌 256px 的 PNG：任务栏最大也就显示到 128，再大只是白占内存。
///
/// 16/24/32px 那三档同为新版缩放：任务栏取的就是这几档，两套图标
/// 并存会让窗口和任务栏显示不同的标志。
///
/// 解不出来就返回 `None` —— 少个图标不该让应用起不来。
fn window_icon() -> Option<std::sync::Arc<image::RgbaImage>> {
    const PNG: &[u8] = include_bytes!("../../../../../assets/icon/zex-256.png");
    image::load_from_memory(PNG)
        .ok()
        .map(|img| std::sync::Arc::new(img.to_rgba8()))
}

/// 一个应用的图标：`icon.svg` 有就按主题色画出来，没有返回 `None`。
///
/// 为什么是 `Option`：回退方案在两个调用点不一样 —— 侧边栏退成一个小圆点
/// （保持原来的视觉节奏），设置页干脆不占位（那里有名字和路径，图标只是点缀）。
/// 所以"没有图标"这件事交给调用方决定，不在这里编一个通用占位。
///
/// SVG 是**单色**渲染的：resvg 只取 alpha 遮罩，颜色由 `text_color` 决定。
/// 所以图标里写什么 `fill` 都不作数，形状和 `fill-opacity` 才作数。
fn app_icon(icon: Option<&Arc<[u8]>>, size: f32, color: u32) -> Option<AnyElement> {
    let bytes = icon?;
    Some(
        svg()
            .data(bytes)
            .flex_shrink_0()
            .size(px(size))
            .text_color(rgb(color))
            .into_any_element(),
    )
}

/// 往当前组里追加一步调用，没有组就新开一个。
fn push_tool_step(items: &mut Vec<MsgItem>, step: ToolStep) {
    if let Some(MsgItem {
        kind: MsgKind::ToolGroup { steps },
        ..
    }) = items.last_mut()
    {
        steps.push(step);
        return;
    }
    items.push(MsgItem {
        kind: MsgKind::ToolGroup { steps: vec![step] },
        text: String::new(),
    });
}

/// 把一条工具结果回填到组里最后一个尚未配对的步骤。
///
/// 返回 `false` 表示这是一条**孤立结果**（调用记录丢了，比如老数据），
/// 由调用方决定怎么摆。
/// 从步骤里取模型的自述（目前只有 `shell` 会填）。
fn step_about(step: &ToolStep) -> Option<&str> {
    match &step.preview {
        Some(ToolPreview::Command { about: Some(d), .. }) => Some(d.as_str()),
        _ => None,
    }
}

/// 取模型自述的那句话（目前只有 `shell` 有这个字段）。
///
/// 纯显示用。**不要拿它参与任何安全判定** —— 它和 `command` 可能对不上，
/// 而用户信任的是后者。
fn model_says(args: &serde_json::Value) -> Option<String> {
    args.get("description")
        .and_then(|v| v.as_str())
        .map(|d| d.trim().to_string())
        .filter(|d| !d.is_empty())
}

/// 把参数的"人话"形态画出来。
fn render_preview(p: &ToolPreview, idx: usize, i: usize) -> AnyElement {
    match p {
        ToolPreview::Command { text, about } => div()
            .flex()
            .flex_col()
            .gap_1()
            .child(match about {
                // 有自述就用它当标题：比"在终端执行"多一层信息，
                // 而且用户扫一眼就知道这条命令是为了什么
                Some(d) => div()
                    .text_xs()
                    .text_color(rgb(palette().text_muted))
                    .child(format!("在终端执行 · {d}"))
                    .into_any_element(),
                None => div()
                    .text_xs()
                    .text_color(rgb(palette().text_muted))
                    .child("在终端执行")
                    .into_any_element(),
            })
            .child(
                TextView::markdown(
                    ElementId::Name(format!("md-cmd-{idx}-{i}").into()),
                    as_code_block(text, "bash"),
                )
                .text_size(px(12.5))
                .line_height(px(19.0))
                .text_color(rgb(palette().text))
                .style(md_style_flat(1.0)),
            )
            .into_any_element(),

        ToolPreview::Write { lang, body, .. } => TextView::markdown(
            ElementId::Name(format!("md-write-{idx}-{i}").into()),
            as_code_block(body, lang),
        )
        .text_size(px(12.5))
        .line_height(px(19.0))
        .text_color(rgb(palette().text))
        .style(md_style_flat(1.0))
        .into_any_element(),

        ToolPreview::Diff { lines } => {
            let mut col = div()
                .flex()
                .flex_col()
                .rounded(px(6.0))
                .border_1()
                .border_color(rgb(palette().border_soft))
                .bg(rgb(palette().bg_tool))
                .px_2()
                .py_1()
                .font_family(MONO)
                .text_size(px(12.0));
            for line in lines {
                let (sign, fg, bg) = match line.kind {
                    DiffKind::Same => ("  ", palette().text_muted, None),
                    DiffKind::Removed => ("- ", palette().danger, Some(palette().danger_soft)),
                    DiffKind::Added => ("+ ", palette().ok, Some(palette().ok_soft)),
                };
                let mut row = div().flex().gap_1().child(
                    div()
                        .flex_none()
                        .text_color(rgb(fg))
                        .child(sign.to_string()),
                );
                // 空行也得占一行高，否则 diff 里少一行会看不出来
                let body = if line.text.is_empty() {
                    " ".to_string()
                } else {
                    line.text.clone()
                };
                row = row.child(div().text_color(rgb(fg)).child(body));
                if let Some(b) = bg {
                    row = row.bg(rgb(b));
                }
                col = col.child(row);
            }
            col.into_any_element()
        }
    }
}

fn merge_tool_result(
    items: &mut [MsgItem],
    ok: bool,
    output: String,
    image: Option<String>,
) -> bool {
    for item in items.iter_mut().rev() {
        if let MsgKind::ToolGroup { steps } = &mut item.kind {
            // 从后往前找第一个没结果的步骤
            for step in steps.iter_mut().rev() {
                if step.result.is_none() {
                    step.result = Some(ToolOutcome { ok, output });
                    // 图挂在产生它的那次调用上，而不是另起一张卡：
                    // 用户看到的应该是"这一步跑完给了一张图"
                    step.image_src = image;
                    return true;
                }
            }
            // 这一组都配完了，继续往前找上一组
            continue;
        }
        // 遇到非工具消息就停：结果不该跨过对话内容去认领调用
        return false;
    }
    false
}

/// 把纯文本包成 markdown 代码块。
///
/// 用四个反引号而不是三个：工具输出里常有 ``` （diff、markdown 文件），
/// 三个反引号会被提前闭合，后面的内容全变成正文。
fn as_code_block(text: &str, lang: &str) -> String {
    // 语言名决定高亮器用哪套规则；空串表示不做高亮
    format!("````{lang}\n{text}\n````")
}

/// 工具卡片里代码块的样式：无边框、和主信息流同色。
///
/// 工具输出不是"代码片段"，套上卡片式的底和边只会让人以为
/// 那是另一层可以点开的东西 —— 它就该是连成一片的正文。
fn md_style_flat(scale: f32) -> TextViewStyle {
    // 白底托在灰卡上，再用一道浅边勾出范围：
    // 纯靠底色差分层在浅色主题下几乎看不出来
    let s = StyleRefinement {
        background: Some(rgb(palette().bg_main).into()),
        border_widths: EdgesRefinement {
            top: Some(AbsoluteLength::from(px(1.))),
            right: Some(AbsoluteLength::from(px(1.))),
            bottom: Some(AbsoluteLength::from(px(1.))),
            left: Some(AbsoluteLength::from(px(1.))),
        },
        border_color: Some(rgb(palette().border_soft).into()),
        ..Default::default()
    };
    md_style(scale).code_block(s)
}

/// 代码块高亮用的主题。
///
/// 必须是**另一个 Arc**：组件库里拿 `Arc::ptr_eq` 和默认主题比对，
/// 相同就认为"调用方没设置"，直接不挂高亮器。所以这里克隆一份
/// 内容相同但地址不同的实例，且只建一次 —— 每帧新建会让代码块
/// 每帧重新解析。
/// 按窗口的系统外观切换配色。
///
/// 系统改了明暗（或者用户手动选了一套）之后，要同时做三件事：
/// 换全局 `Palette`（我们自己的 UI 读它）、换组件库的 `Theme`
/// （`Button` / `Input` 那些读它）、通知所有窗口重绘。
/// 少做一件就会出现"主窗口变深色了，按钮还是白的"。
fn apply_appearance(appearance: gpui::WindowAppearance, cx: &mut gpui::App) {
    let dark = matches!(
        appearance,
        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark
    );
    // 明暗到底是不是跟着系统，由 `theme::apply` 里那一次判断决定
    // （用户可能显式钉死了浅色或深色，这时候系统换了也不该动）
    let chosen = zex_app::theme::apply(dark);
    let dark = chosen.is_dark;
    gpui_kit::component::Theme::change(
        if dark {
            gpui_kit::component::ThemeMode::Dark
        } else {
            gpui_kit::component::ThemeMode::Light
        },
        None,
        cx,
    );
    // 组件库的弹出层（右键菜单、下拉、tooltip）读的是它自己那套主题：
    // 纯白底、深色描边、偏方的角，摆在这套柔和配色旁边像两个产品。
    // `popover` 只在弹出层出现，单独覆盖这几个色就够，
    // 按钮和输入框的观感保持不动。
    //
    // 必须放在 `change` 之后：change 会重新加载整套配色，先改会被盖掉。
    gpui_kit::component::Theme::update(cx, |theme| {
        let p = palette();
        theme.colors.popover = Hsla::from(rgb(p.bg_main));
        theme.colors.popover_foreground = Hsla::from(rgb(p.text));
        theme.colors.border = Hsla::from(rgb(p.border_soft));
        theme.colors.accent = Hsla::from(rgb(p.bg_hover));
        // 菜单自己的圆角是 `radius.min(8px)`，取 8 就能吃到和其他卡片一致的那一档
        theme.radius = px(8.0);
    });
    cx.refresh_windows();
}

fn hl_theme() -> std::sync::Arc<gpui_kit::component::highlighter::HighlightTheme> {
    use gpui_kit::component::highlighter::HighlightTheme;
    // 深浅两套各缓存一份，而不是共用一个 OnceLock：共用的话切到深色主题时
    // 还在用浅色语法配色，浅底深字的颜色画在深底上会糊成一片。
    static LIGHT: std::sync::OnceLock<std::sync::Arc<HighlightTheme>> = std::sync::OnceLock::new();
    static DARK: std::sync::OnceLock<std::sync::Arc<HighlightTheme>> = std::sync::OnceLock::new();
    if palette().is_dark {
        DARK.get_or_init(|| std::sync::Arc::new((*HighlightTheme::default_dark()).clone()))
            .clone()
    } else {
        LIGHT
            .get_or_init(|| std::sync::Arc::new((*HighlightTheme::default_light()).clone()))
            .clone()
    }
}

/// 从工具参数里猜语言，用于高亮结果块。
///
/// 只做后缀映射：猜错比猜对更容易误导（把 shell 输出标成 bash 会让
/// 大段文字被当成注释染色），所以认不出来就不标。
fn lang_from_args(args: &str) -> &'static str {
    const MAP: &[(&str, &str)] = &[
        (".rs", "rust"),
        (".toml", "toml"),
        (".json", "json"),
        (".py", "python"),
        (".js", "javascript"),
        (".ts", "typescript"),
        (".tsx", "tsx"),
        (".go", "go"),
        (".md", "markdown"),
        (".yml", "yaml"),
        (".yaml", "yaml"),
        (".sh", "bash"),
        (".html", "html"),
        (".css", "css"),
    ];
    MAP.iter()
        .find(|(ext, _)| args.contains(ext))
        .map(|(_, lang)| *lang)
        .unwrap_or("")
}

/// 消息里 markdown 的统一样式：标题压层级、代码块不夺目。
fn md_style(scale: f32) -> TextViewStyle {
    let mut st = TextViewStyle::default()
        .heading_font_size(move |level, _base| {
            let size = match level {
                1 => 19.0,
                2 => 17.0,
                3 => 15.5,
                _ => 14.5,
            };
            px(size * scale)
        })
        // 工具输出常整段包在代码块里：去掉默认的重底色，
        // 让它读起来还是"一段输出"，不是"一块代码"
        .code_block(StyleRefinement {
            background: Some(gpui_kit::Hsla::transparent_black().into()),
            ..Default::default()
        });
    // 不设这个的话代码块永远是纯色文本：组件库拿 Arc 指针判断
    // 「调用方有没有换过主题」，指针相同就当没设置
    st.highlight_theme = hl_theme();
    st
}

/// 一条消息的右键菜单。
///
/// 目前的动作只有「复制整条」：跨元素拖选（消息正文 + 工具输出）
/// 在 gpui 里还做不到，先给一个能一次拿走全文的出口。
fn copy_context_menu(
    text: String,
) -> impl Fn(
    gpui_kit::component::menu::PopupMenu,
    &mut Window,
    &mut Context<gpui_kit::component::menu::PopupMenu>,
) -> gpui_kit::component::menu::PopupMenu
+ 'static {
    move |menu, _w, _cx| {
        let t = text.clone();
        menu.item(PopupMenuItem::new("复制").on_click(move |_, _w, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(t.clone()));
        }))
    }
}

/// 工作台网格的间距（px）。
const DASHBOARD_GAP: f32 = 16.0;

/// 把卡片声明的高度折成整数行 —— 卡片高度统一成 `行数 × row_height`。
///
/// 早先每张卡按自己声明的像素高画（150 / 170 / 200 混着来），而网格一行
/// 只有一个行高：矮卡底下留一大片空白，高卡又把整行顶上去，整体看着就是
/// 没排过版。折成整数行之后每张卡都落在同一条基准线上。
fn rows_for(height: u32, row_h: f32) -> u16 {
    let h = height as f32;
    (((h + DASHBOARD_GAP) / (row_h + DASHBOARD_GAP)).ceil() as u16).max(1)
}

/// 一行格子实际占的像素高。
fn card_height(rows: u16, row_h: f32) -> f32 {
    f32::from(rows) * row_h + f32::from(rows.saturating_sub(1)) * DASHBOARD_GAP
}

#[cfg(test)]
mod rail_window_tests {
    use super::rail_window_start;

    /// 读在末尾：窗口贴最后 w 条，上按钮该出现。
    #[test]
    fn tail_shows_last_window() {
        // 94 条消息、一屏 30 条、正处在末尾
        assert_eq!(rail_window_start(94, 30, 93, true, None), 64);
    }

    /// 读在开头：窗口回到 0，上按钮消失、下按钮出现。
    #[test]
    fn top_shows_first_window() {
        assert_eq!(rail_window_start(94, 30, 0, false, None), 0);
    }

    /// 读在中间：当前条落在窗口中央，上下都有余量。
    #[test]
    fn middle_centers_current_item() {
        // 第 50 条居中 → 起点 35，覆盖 35..65
        assert_eq!(rail_window_start(94, 30, 50, false, None), 35);
    }

    /// 用户手动翻过页、而且他还在那一带看 → 尊重他的位置。
    #[test]
    fn manual_position_is_kept_while_visible() {
        assert_eq!(rail_window_start(94, 30, 35, false, Some(30)), 30);
    }

    /// 手动位置一旦给了就优先，哪怕阅读点已经不在窗口里。
    ///
    /// "什么时候作废"由调用方判断（阅读位置有没有变），不在这里猜 ——
    /// 这个函数只看得见当前帧，分不清"用户滚了消息流"和"滚轮刚挪过窗口"。
    #[test]
    fn manual_position_always_wins() {
        assert_eq!(rail_window_start(94, 30, 5, false, Some(30)), 30);
        assert_eq!(rail_window_start(94, 30, 93, true, Some(0)), 0);
    }

    /// 滚轮位移换算：太小的忽略，40px 一条。
    #[test]
    fn scroll_steps_are_pixel_based() {
        // 触控板碎事件：1~7px 一律忽略，否则会飞
        for tiny in [0.0, 1.0, 3.5, 7.9, -1.0] {
            assert_eq!(super::rail_scroll_steps(tiny), 0, "{tiny}px 应忽略");
        }
        assert_eq!(super::rail_scroll_steps(8.0), 1);
        assert_eq!(super::rail_scroll_steps(40.0), 1);
        assert_eq!(super::rail_scroll_steps(41.0), 2);
        assert_eq!(super::rail_scroll_steps(-40.0), -1);
        assert_eq!(super::rail_scroll_steps(-90.0), -3);
        assert_eq!(super::rail_scroll_steps(f32::NAN), 0);
        assert_eq!(super::rail_scroll_steps(f32::INFINITY), 0);
    }

    /// 手动位置超过最大起点（比如屏幕变高、一屏能放更多条）时夹回合法范围。
    ///
    /// 这里 vis 落在 [80, 110) 里，才会走"尊重手动位置"那条分支；
    /// 不落在里面就没得夹，会直接跟读。
    #[test]
    fn manual_position_is_clamped() {
        assert_eq!(rail_window_start(94, 30, 85, false, Some(80)), 64);
    }

    /// 消息不够一屏时窗口起点恒为 0，不出现负值。
    #[test]
    fn short_history_never_goes_negative() {
        assert_eq!(rail_window_start(10, 30, 9, true, None), 0);
        assert_eq!(rail_window_start(0, 30, 0, true, None), 0);
        assert_eq!(rail_window_start(5, 0, 0, true, None), 0);
    }
}

/// 斜杠命令表。菜单渲染和键盘导航都用它。
const SLASH_COMMANDS: &[(&str, &str)] = &[
    ("/new", "新会话"),
    ("/clear", "清空当前会话"),
    ("/model", "切换模型，可跟模型名"),
    ("/task", "排队：等当前任务结束后再做，后跟内容"),
    ("/help", "命令说明"),
];

/// 粗略估算 token 数。
///
/// 不引 tiktoken 那种大依赖：这里只需要让用户知道"这一大段贴进去
/// 大概什么量级"。CJK 按 1 字 1 token，拉丁按 4 字符 1 token，
/// 误差 ±20% 不影响判断。
fn estimate_tokens(text: &str) -> usize {
    let mut cjk = 0usize;
    let mut ascii = 0usize;
    for c in text.chars() {
        if c.is_ascii() {
            ascii += 1;
        } else {
            cjk += 1;
        }
    }
    cjk + ascii.div_ceil(4)
}

/// 标准 base64 编码（带 = 填充）。
///
/// 只为了把图片塞进 data URL，不需要 URL-safe 变体。
/// base64 解码（只处理我们自己编码出来的：标准字母表、无换行）。
fn base64_decode(s: &str) -> Option<Vec<u8>> {
    fn val(c: u8) -> Option<u32> {
        Some(match c {
            b'A'..=b'Z' => (c - b'A') as u32,
            b'a'..=b'z' => (c - b'a') as u32 + 26,
            b'0'..=b'9' => (c - b'0') as u32 + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        })
    }
    let s = s.trim().trim_end_matches('=');
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 4 * 3);
    for chunk in bytes.chunks(4) {
        let mut n = 0u32;
        for (i, &c) in chunk.iter().enumerate() {
            n |= val(c)? << (18 - 6 * i);
        }
        out.push((n >> 16) as u8);
        if chunk.len() > 2 {
            out.push((n >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(n as u8);
        }
    }
    Some(out)
}

/// 按 MIME 类型定图片格式。认不出来按 PNG 处理。
fn image_format_of(media_type: &str) -> gpui::ImageFormat {
    match media_type {
        "image/jpeg" | "image/jpg" => gpui::ImageFormat::Jpeg,
        "image/gif" => gpui::ImageFormat::Gif,
        "image/webp" => gpui::ImageFormat::Webp,
        "image/bmp" => gpui::ImageFormat::Bmp,
        _ => gpui::ImageFormat::Png,
    }
}

/// 给图片算稳定 id，供 GPUI 做渲染缓存。
///
/// 同一张图必须给同一个 id、不同图必须不同 —— 用内容哈希天然满足。
fn image_id(bytes: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut h);
    h.finish()
}

fn base64_encode(bytes: &[u8]) -> String {
    const T: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

/// 把 JSON 参数压成一行短摘要。
fn compact_args(v: &serde_json::Value) -> String {
    let s = v.to_string().replace('\n', " ");
    if s.chars().count() > 200 {
        format!("{}…", s.chars().take(200).collect::<String>())
    } else {
        s
    }
}

/// 写文件预览最多显示多少字符。
///
/// 卡片是"扫一眼"的地方，不是编辑器。真要读全文点文件名，
/// 右侧面板里就是完整内容。
const MAX_WRITE_PREVIEW: usize = 4000;

/// 差异最多显示多少行。再多就不如直接看全文了。
const MAX_DIFF_LINES: usize = 160;

/// diff 里保留多少行未改动的上下文。
const DIFF_CONTEXT: usize = 3;

/// 把工具参数翻译成人能读的形态。
///
/// 只处理"原始 JSON 特别难读"的两个工具：写文件（content 是整段文本）
/// 和 shell（命令行裹在 JSON 里）。其余工具参数本来就短，保持原样。
fn preview_for(name: &str, args: &serde_json::Value) -> Option<ToolPreview> {
    preview_impl(name, args, true)
}

/// 从历史记录里还原的调用。
///
/// 不读文件算 diff：历史是**当时**发生的事，而现在磁盘上的内容可能已经
/// 被后续几步改过了 —— 拿现在的内容去对比，diff 出来的是假的。
fn preview_for_history(name: &str, args: &serde_json::Value) -> Option<ToolPreview> {
    preview_impl(name, args, false)
}

fn preview_impl(name: &str, args: &serde_json::Value, allow_diff: bool) -> Option<ToolPreview> {
    match name {
        "shell" => {
            let cmd = args.get("command").and_then(|v| v.as_str())?.trim();
            if cmd.is_empty() {
                return None;
            }
            // 自述是模型写的，可能和命令说的不是一回事 —— 只拿来显示。
            // 安全判定在 `risk_for` 和策略层，那边只看 `command`
            let about = args
                .get("description")
                .and_then(|v| v.as_str())
                .map(|d| d.trim().to_string())
                .filter(|d| !d.is_empty());
            Some(ToolPreview::Command {
                text: cmd.to_string(),
                about,
            })
        }
        "fs_write" => {
            let path = args.get("path")?.as_str()?;
            let content = args.get("content")?.as_str()?;
            let append = args
                .get("append")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let lang = lang_from_path(path);

            // 追加没有"旧内容被删掉"这回事，看新增部分就够了
            if allow_diff && !append {
                if let Some(old) = read_for_diff(path) {
                    if old != content {
                        let lines = line_diff(&old, content);
                        let changed = lines.iter().filter(|l| l.kind != DiffKind::Same).count();
                        // 改了大半文件时 diff 反而更难读，退回全文
                        if changed > 0 && changed <= MAX_DIFF_LINES {
                            return Some(ToolPreview::Diff { lines });
                        }
                    }
                }
            }

            let mut body: String = content.chars().take(MAX_WRITE_PREVIEW).collect();
            let truncated = content.chars().count() > MAX_WRITE_PREVIEW;
            if truncated {
                body.push_str("\n…（已截断，点文件名看全文）");
            }
            Some(ToolPreview::Write { lang, body })
        }
        _ => None,
    }
}

/// 读旧文件用来算 diff。
///
/// 超过 512 KiB 直接放弃：模型一次整体重写这么大的文件本来就少见，
/// 而在 UI 线程上读一个几十兆的文件会卡住一帧。
fn read_for_diff(path: &str) -> Option<String> {
    const MAX: u64 = 512 * 1024;
    let p = std::path::Path::new(path);
    let p = if p.is_absolute() {
        p.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(p)
    };
    let meta = std::fs::metadata(&p).ok()?;
    if !meta.is_file() || meta.len() > MAX {
        return None;
    }
    let s = std::fs::read_to_string(&p).ok()?;
    if s.len() as u64 > MAX {
        return None;
    }
    Some(s)
}

/// 逐行对比，只保留差异附近的上下文。
///
/// 用公共前缀/后缀裁剪而不是完整 LCS：模型改文件基本是"大面积相同、
/// 中间动几行"，裁剪之后剩下的就是真改动。完整 LCS 在这个场景下
/// 算得慢、收益也不大。
fn line_diff(old: &str, new: &str) -> Vec<DiffLine> {
    let o: Vec<&str> = old.lines().collect();
    let n: Vec<&str> = new.lines().collect();

    let mut pre = 0;
    while pre < o.len() && pre < n.len() && o[pre] == n[pre] {
        pre += 1;
    }
    let mut suf = 0;
    while suf < o.len().saturating_sub(pre)
        && suf < n.len().saturating_sub(pre)
        && o[o.len() - 1 - suf] == n[n.len() - 1 - suf]
    {
        suf += 1;
    }

    let mut out = Vec::new();
    let ctx = pre.saturating_sub(DIFF_CONTEXT);
    for l in &o[ctx..pre] {
        out.push(DiffLine {
            kind: DiffKind::Same,
            text: (*l).to_string(),
        });
    }
    for l in &o[pre..o.len() - suf] {
        out.push(DiffLine {
            kind: DiffKind::Removed,
            text: (*l).to_string(),
        });
    }
    for l in &n[pre..n.len() - suf] {
        out.push(DiffLine {
            kind: DiffKind::Added,
            text: (*l).to_string(),
        });
    }
    // 结尾也留几行上下文，否则看不出这段改动落在哪儿
    let suf_ctx = suf.min(DIFF_CONTEXT);
    for l in &n[n.len() - suf_ctx..] {
        out.push(DiffLine {
            kind: DiffKind::Same,
            text: (*l).to_string(),
        });
    }
    out
}

/// 截断过长的工具输出。
///
/// 保留开头和结尾 —— 结尾通常有错误信息，全砍掉反而最有用的一段没了。
fn truncate_for_display(s: &str, limit: usize) -> String {
    let n = s.chars().count();
    if n <= limit {
        return s.to_string();
    }
    let head: String = s.chars().take(limit * 2 / 3).collect();
    let tail: String = s.chars().skip(n - limit / 3).collect();
    format!("{head}\n\n… 省略 {} 字符 …\n\n{tail}", n - limit)
}

/// 工具名 → 界面显示名。未知工具原样返回。
fn tool_display_name(name: &str) -> &str {
    match name {
        "fs_read" => "读取文件",
        "fs_write" => "写入文件",
        "fs_edit" => "编辑文件",
        "fs_list" => "列出目录",
        "fs_grep" => "搜索内容",
        "shell" => "执行命令",
        "web_fetch" => "抓取网页",
        "web_search" => "搜索网页",
        "show_image" => "展示图片",
        "control_panel" => "控制面板",
        "echo" => "回声",
        "spawn_agent" => "创建子智能体",
        "send_message" => "发送消息",
        "wait_for_agents" => "等待子智能体",
        "team_status" => "查看团队",
        "terminate_agent" => "终止子智能体",
        "todo_write" => "更新待办",
        "ask_user" => "询问用户",
        other => other,
    }
}

/// 读一个文件给右侧面板预览。
///
/// 大文件截断：面板是"扫一眼"的地方，不是编辑器，
/// 把几十兆的日志整个塞进 TextView 只会把界面卡住。
fn load_file_preview(abs: &str, cwd: &str) -> FilePreview {
    const MAX_BYTES: usize = 256 * 1024;
    let prefix = format!("{}/", cwd.trim_end_matches('/'));
    let display = abs.strip_prefix(&prefix).unwrap_or(abs).to_string();
    let lang = lang_from_path(abs);
    let path = std::path::Path::new(abs);

    let mut note = None;
    let content = match std::fs::read(path) {
        Err(e) => {
            note = Some(format!("无法打开：{e}"));
            String::new()
        }
        Ok(bytes) => {
            let truncated = bytes.len() > MAX_BYTES;
            let slice = &bytes[..bytes.len().min(MAX_BYTES)];
            let text = String::from_utf8_lossy(slice).to_string();
            if truncated {
                note = Some(format!(
                    "文件较大（{} KB），只显示前 {} KB",
                    bytes.len() / 1024,
                    MAX_BYTES / 1024
                ));
            } else if text.trim().is_empty() {
                note = Some("（空文件）".to_string());
            }
            text
        }
    };

    FilePreview {
        path: abs.to_string(),
        display,
        content,
        lang,
        note,
    }
}

/// 按扩展名猜代码块的高亮语言，猜不出就返回空串（不着色）。
fn lang_from_path(path: &str) -> String {
    let ext = std::path::Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_lowercase();
    match ext.as_str() {
        "rs" => "rust",
        "ts" | "tsx" => "typescript",
        "js" | "jsx" => "javascript",
        "go" => "go",
        "py" => "python",
        "toml" => "toml",
        "json" => "json",
        "yaml" | "yml" => "yaml",
        "md" => "markdown",
        "sh" | "bash" => "bash",
        "html" => "html",
        "css" => "css",
        "sql" => "sql",
        "ex" | "exs" => "elixir",
        "rb" => "ruby",
        "php" => "php",
        "xml" => "xml",
        "c" | "h" => "c",
        "cpp" | "cc" | "hpp" => "cpp",
        "java" => "java",
        _ => "",
    }
    .to_string()
}

/// 从工具参数里取文件路径。
///
/// README 里所有文件类工具（fs_read / fs_write / fs_edit）都用 `path`，
/// 取不到就返回 None —— 调用方据此决定要不要显示"打开文件"的入口。
fn path_from_args(args: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(args).ok()?;
    v.get("path")
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
}

/// 按平台选择 UI 字体。
fn apply_platform_font(cx: &mut App) {
    let candidate = std::env::var("ZEX_UI_FONT").ok().unwrap_or_else(|| {
        if cfg!(target_os = "linux") {
            "Noto Sans CJK SC".to_string()
        } else if cfg!(target_os = "macos") {
            "PingFang SC".to_string()
        } else {
            "Microsoft YaHei".to_string()
        }
    });
    let theme = cx.global_mut::<gpui_kit::component::Theme>();
    theme.font_family = candidate.into();
    // 组件默认 16px，对桌面端偏大：按钮、输入框、列表全都跟着涨。
    // 降到 15px，各处 text_sm/base 按比例落回正常观感。
    // 等宽保持 13px：代码块本来就靠小字号挤进窄栏，再降会糊。
    theme.font_size = px(15.0);
}

/// 把持久化的 Message 映射成展示项。
///
/// 带工具调用的 assistant 消息不单独展示 —— 它的内容由随后的
/// ToolResult 承载，重复展示会让历史看起来很吵。
/// 一组消息里最后一条有正文的模型回复。
///
/// 一轮里可能有好几条 assistant（中间夹着工具调用），
/// 只有最后那条带文字的是"给用户看的答案"。
/// 审批通知的正文。
///
/// 抽成纯函数是为了能测：这段话里必须同时有"要干什么"和"去哪批"，
/// 少一样用户就只能在群里干等。
fn approval_notice(req: &ApprovalRequest) -> String {
    format!(
        "⏸ 需要确认\n\n工具：{}\n风险：{}\n原因：{}\n参数：{}\n\n\
         请在电脑上批准。手机上不提供批准确认 —— 这类操作只能在机器前面确认。",
        req.tool,
        req.risk.label(),
        req.summary,
        compact_args(&req.arguments),
    )
}

/// 一个会话只能连一个聊天地址：多余的扔掉。
///
/// 配置是给人手改的，写出"两个群绑同一个会话"很正常。不收敛的话，
/// 两个群的消息会同时灌进同一段对话 —— 读起来像有人在自言自语，
/// 而且两边都在等回复。
///
/// 保留字典序最小的那个：`BTreeMap` 本身有序，结果可复现，
/// 不会每次启动挑的都不一样。
fn dedupe_bindings(
    bindings: &std::collections::BTreeMap<String, String>,
) -> (std::collections::BTreeMap<String, String>, Vec<String>) {
    let mut out = std::collections::BTreeMap::new();
    let mut dropped = Vec::new();
    for (addr, session) in bindings {
        if out.values().any(|s| s == session) {
            dropped.push(addr.clone());
            continue;
        }
        out.insert(addr.clone(), session.clone());
    }
    (out, dropped)
}

/// 一条消息该进哪个会话。
///
/// 先按**会话**（`chat_id`）找，再按**人**（`open_id`）找。
///
/// 两级而不是一级，是因为两种绑定各有各的用处：
///
/// - 绑 `chat_id`（`oc_…`）：整个群进一个会话，群里谁说话都算；
/// - 绑 `open_id`（`ou_…`）：这个人不管在哪个群、还是私聊，
///   都进同一个会话。
///
/// 私聊场景必须支持后者 —— 单聊的 `chat_id` 用户根本拿不到，
/// 他手上只有自己的 `open_id`（设置页白名单里那个）。
///
/// 会话优先：同一段对话如果既按群又按人配了，群更具体。
fn resolve_im_session(
    bindings: &std::collections::BTreeMap<String, String>,
    chat_id: &str,
    user_id: &str,
) -> Option<String> {
    bindings
        .get(chat_id)
        .or_else(|| bindings.get(user_id))
        .cloned()
}

/// 会话 → 聊天窗口。`None` 表示这个会话没关联任何群。
///
/// 只查绑定表：群和会话是手工配对的关系，没有"隐式归属"这回事。
fn chat_for_session(
    bindings: &std::collections::BTreeMap<String, String>,
    session: &str,
) -> Option<String> {
    bindings
        .iter()
        .find(|(_, sid)| sid.as_str() == session)
        .map(|(chat, _)| chat.clone())
}

fn last_assistant_text(rows: &[zex_store::msg::StoredMessage]) -> Option<String> {
    rows.iter().rev().find_map(|r| match &r.message {
        zex_core::Message::Assistant { .. } => {
            let t = r.message.text();
            (!t.trim().is_empty()).then_some(t)
        }
        _ => None,
    })
}

/// 取图片的原始字节。
///
/// 新数据存的是 `blob:<sha256>` 引用，得去磁盘读；旧数据是内联 base64，
/// 当年就直接存在 `blob_id` 里。两种都认，旧图才不会变成空白。
fn image_bytes(blob_id: &str, blobs: Option<&zex_store::blob::BlobStore>) -> Option<Vec<u8>> {
    if zex_store::blob::BlobStore::is_ref(blob_id) {
        let store = blobs?;
        return store.get(blob_id).ok().flatten();
    }
    base64_decode(blob_id)
}

fn history_to_items(msgs: &[zex_core::Message]) -> Vec<MsgItem> {
    use zex_core::Message;
    let mut out = Vec::new();
    for m in msgs {
        match m {
            Message::User { content } => {
                // 历史里的图片也要回放：只留文字的话，
                // 回看时完全不知道自己当时发了什么图
                // 只记引用，不解码：回看历史时把每张图都解一遍，
                // 既慢又白占内存 —— 真正要看的永远只是屏幕上那几张
                let images: Vec<MsgImage> = content
                    .iter()
                    .filter_map(|p| match p {
                        zex_core::Part::Image(img) => Some(MsgImage {
                            blob_id: img.blob_id.clone(),
                            media_type: img.media_type.clone(),
                        }),
                        _ => None,
                    })
                    .collect();
                out.push(MsgItem {
                    kind: MsgKind::User { images },
                    text: m.text(),
                });
            }
            Message::Assistant {
                content,
                tool_calls,
                ..
            } => {
                // 思考过程也要还原。它已经存在历史里（Part::Thinking），
                // 只是 m.text() 只拼 Text 片段 —— 不回放的话，
                // 重开会话就只剩结论，看不出当时是怎么想的
                let think: String = content
                    .iter()
                    .filter_map(|p| match p {
                        zex_core::Part::Thinking { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("");
                if !think.trim().is_empty() {
                    out.push(MsgItem {
                        kind: MsgKind::Thinking,
                        text: think,
                    });
                }
                let t = m.text();
                if !t.trim().is_empty() {
                    out.push(MsgItem {
                        kind: MsgKind::Assistant,
                        text: t,
                    });
                }
                // 历史里的工具调用也要还原成卡片，否则回看会话时
                // 只剩一堆结果、看不出中间发生了什么
                for call in tool_calls {
                    push_tool_step(
                        &mut out,
                        ToolStep {
                            name: call.name.clone(),
                            args: compact_args(&call.arguments),
                            // 历史里没存风险等级，留空即不画胶囊
                            risk: String::new(),
                            result: None,
                            preview: preview_for_history(&call.name, &call.arguments),
                            image_src: image_src_for(&call.name, &call.arguments),
                        },
                    );
                }
            }
            Message::Tool {
                content,
                is_error,
                name,
                ..
            } => {
                // 结果的归属靠"前面那条还没配对的调用"，不靠工具名 ——
                // 同一轮里连着调两个 shell 时名字是重复的
                //
                // 图优先取 `meta`（新数据，工具执行时就写进去了）。
                // 老数据没有 meta，退回去解析输出第一行 —— 那段文案
                // 约定是过渡期的桥，等旧会话都翻篇了可以删掉。
                let image = m
                    .image_source()
                    .map(str::to_string)
                    .or_else(|| image_src_from_tool_result(name.as_deref(), content));
                if !merge_tool_result(&mut out, !*is_error, content.clone(), image.clone()) {
                    push_tool_step(
                        &mut out,
                        ToolStep {
                            name: String::new(),
                            args: String::new(),
                            risk: String::new(),
                            result: Some(ToolOutcome {
                                ok: !*is_error,
                                output: content.clone(),
                            }),
                            preview: None,
                            image_src: image,
                        },
                    );
                }
            }
            Message::System { .. } => {}
        }
    }
    out
}

/// 从数据库读出最近的会话，供侧栏展示。
/// 把内核送来的会话摘要转成侧栏项（含相对时间）。
fn summaries_to_items(list: &[zex_core::event::SessionSummary]) -> Vec<SessionItem> {
    list.iter()
        .map(|s| {
            let title = if s.title.trim().is_empty() {
                let raw = s.id.as_str();
                let tail = if raw.len() > 6 {
                    &raw[raw.len() - 6..]
                } else {
                    raw
                };
                format!("会话 {tail}")
            } else {
                s.title.clone()
            };
            SessionItem {
                id: s.id.clone(),
                title,
                model: s.model.clone(),
                mode: s.mode,
            }
        })
        .collect()
}

/// 把时间戳转成紧凑的相对时间（工作台用）。
fn relative_time(ts: i64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let d = (now - ts).max(0);
    if d < 60 {
        "刚刚".to_string()
    } else if d < 3600 {
        format!("{} 分钟前", d / 60)
    } else if d < 86_400 {
        format!("{} 小时前", d / 3600)
    } else {
        format!("{} 天前", d / 86_400)
    }
}

/// 读工作台需要的任务快照：在跑的 + 最近结束的。
fn load_tasks(store: &zex_store::Store) -> Vec<zex_store::tasks::TaskRecord> {
    use zex_store::tasks::TaskStatus;
    let mut all = Vec::new();
    for group in [
        vec![TaskStatus::Running, TaskStatus::Queued],
        vec![
            TaskStatus::Completed,
            TaskStatus::Failed,
            TaskStatus::Cancelled,
        ],
    ] {
        if let Ok(mut list) = store.list_tasks_by_status(&group, 20) {
            all.append(&mut list);
        }
    }
    all
}

/// 读某个会话的历史，转成可渲染的条目。
///
/// 和主对话用的是同一套 `history_to_items`，保证子智能体的面板里
/// 工具卡片、结果卡片长得和主对话一致。
/// 从库里捞本会话发过的指令，给 ↑ 回溯用。
///
/// 只留在内存里的话，重启就没了 —— 而"上周我让它干过什么"
/// 恰恰是最想翻回来重跑的东西。
fn load_input_history(store: &zex_store::Store, session: &str) -> Vec<String> {
    let sid = zex_core::SessionId::from(session);
    let stored = store.load_messages(&sid).unwrap_or_default();
    stored
        .into_iter()
        .filter_map(|s| match s.message {
            zex_core::Message::User { content } => {
                let text: String = content
                    .iter()
                    .filter_map(|p| match p {
                        zex_core::message::Part::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect::<Vec<_>>()
                    .join("");
                let t = text.trim().to_string();
                if t.is_empty() { None } else { Some(t) }
            }
            _ => None,
        })
        .collect()
}

fn load_session_items(store: &zex_store::Store, session: &str) -> Vec<MsgItem> {
    let sid = zex_core::SessionId::from(session);
    let stored = store.load_messages(&sid).unwrap_or_default();
    let msgs: Vec<zex_core::Message> = stored.into_iter().map(|s| s.message).collect();
    history_to_items(&msgs)
}

/// 运行模式对应的图标。
///
/// 引用 `AllAssets` 里的完整 Lucide 目录：`IconName` 枚举只覆盖组件默认的
/// 106 个，手掌/盾牌这些不在其中，但资源文件在，直接给路径即可。
fn mode_icon_path(mode: zex_core::RunMode) -> &'static str {
    match mode {
        zex_core::RunMode::Confirm => "icons/hand.svg",
        zex_core::RunMode::AutoEdit => "icons/shield-check.svg",
        zex_core::RunMode::Plan => "icons/clipboard-list.svg",
        zex_core::RunMode::FullAccess => "icons/shield-alert.svg",
    }
}

fn load_sessions(store: &zex_store::Store) -> Vec<SessionItem> {
    store
        .list_visible_sessions(20)
        .unwrap_or_default()
        .into_iter()
        .map(|s| {
            let title = if s.title.trim().is_empty() {
                // session id 形如 ses_<uuidv7>，前缀是时间戳所以彼此相同；
                // 取尾部 6 位才能区分
                let raw = s.id.as_str();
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
                id: s.id.as_str().to_string(),
                title,
                model: s.model,
                mode: s.mode,
            }
        })
        .collect()
}

/// 应用目录之外，界面上的图片只有两个来源：
///
/// - `gpui-kit` 内置的 Lucide 图标库（`icons/*.svg`）；
/// - 剪贴板缩略图（`clip-thumbs/*`），落在 `~/.zex/state/clip-thumbs`。
///
/// 为什么要自己写一个：`gpui_kit::assets::AllAssets` 是一个编译进二进制的
/// 静态目录，`image()` 能画的只有里面那些图标。而剪贴板图片是运行期才出现的
/// 文件，必须先有一个能从磁盘读的资产源，脚本里的
/// `image("clip-thumbs/xxx.png")` 才有东西可取。
///
/// 前缀映射是这一个 AssetSource 的全部职责，所以校验只做一件必要的事：
/// 名字里不许出现路径分隔或 `..`，免得脚本借它读到缩略图目录以外的文件。
struct ZexAssets;

impl AssetSource for ZexAssets {
    fn load(&self, path: &str) -> gpui_kit::Result<Option<std::borrow::Cow<'static, [u8]>>> {
        // 标题栏的小图标。内嵌而不是读磁盘：它每帧都要画，走文件系统
        // 既慢又会在安装目录被挪走后突然消失。
        if path == "zex-titlebar.png" {
            return Ok(Some(std::borrow::Cow::Borrowed(include_bytes!(
                "../../../../../assets/icon/zex-titlebar.png"
            ))));
        }
        if let Some(name) = path.strip_prefix("clip-thumbs/") {
            let plain = !name.is_empty()
                && !name.contains('/')
                && !name.contains('\\')
                && !name.contains("..")
                && !name.starts_with('.');
            if plain {
                let file = zex_extension::clip_image::dir().join(name);
                match std::fs::read(&file) {
                    Ok(bytes) => return Ok(Some(std::borrow::Cow::Owned(bytes))),
                    // 文件不在就是"没有这个资产"，交给下面的内置库再试一次：
                    // 返回 Err 会让整帧渲染失败，而一张缩略图被清理掉
                    // 不该有这个后果。
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => {
                        tracing::warn!(path = %file.display(), error = %e, "读取剪贴板缩略图失败");
                    }
                }
            }
        }
        gpui_kit::assets::AllAssets.load(path)
    }

    fn list(&self, path: &str) -> gpui_kit::Result<Vec<gpui_kit::SharedString>> {
        gpui_kit::assets::AllAssets.list(path)
    }
}

// 分配器换成 mimalloc。
//
// 默认的 glibc malloc 按线程绑 arena（上限 8×核数），每个 arena 记住自己的
// 分配峰值，且很少把空闲页还回系统。这个进程有 70 多个线程，跑上一天 arena
// 会攒到二十几个、各占几十 MB —— 实测 1.23 GB RSS 里 1.07 GB 是这么来的，
// 而同一时刻真正在用的数据只有一两百 MB。
//
// mimalloc 按线程本地堆分配并**主动归还**空闲页，对这种「多线程 + 大块分配」
// 的负载（解码一张 14 MB 的图片就是一次）尤其有效。
#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    // 两层：一层给人看的终端输出（受 RUST_LOG 控制），
    // 一层给模型看的扩展日志缓冲（不受 RUST_LOG 控制）。
    //
    // 顺序很关键：捕获层装在过滤器**前面**。脚本的 console.log 是 info 级，
    // 默认 `warn` 的过滤器会把它挡掉；而"点按钮没反应"往往正是靠这几行
    // 才查得出来。缓冲自己有上限（200 条）和 target 白名单，不会失控。
    {
        use tracing_subscriber::Layer as _;
        use tracing_subscriber::layer::SubscriberExt as _;
        use tracing_subscriber::util::SubscriberInitExt as _;

        // 默认只记 warn，但 IM 渠道单独提到 info：连上了、断了、在重连
        // 这几件事是用户排查"机器人为什么不理我"的唯一线索，而它们
        // 本来就不是警告级别 —— 淹在 warn 里等于没有。
        // 用 RUST_LOG 仍可整体覆盖。
        let filter = tracing_subscriber::EnvFilter::try_from_default_env()
            .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("warn,zex_im=info"));

        // 文件那一层：GUI 经常没有终端可看（Windows 上根本没有控制台），
        // 出问题时这是唯一能事后回看的地方。初始化失败就只用终端那层 ——
        // 磁盘满、目录只读都发生过，日志写不了不该让应用起不来。
        let log_path = zex_app::log_file::init();

        tracing_subscriber::registry()
            .with(zex_app::ext_logs::CaptureLayer)
            .with(tracing_subscriber::fmt::layer().with_filter(filter.clone()))
            .with(
                tracing_subscriber::fmt::layer()
                    .with_writer(zex_app::log_file::writer())
                    // 文件里不要颜色转义：那是给终端的，混进去只让人搜不动
                    .with_ansi(false)
                    .with_filter(filter),
            )
            .init();

        // 崩溃也要留下痕迹：Windows 上没有控制台，panic 信息会直接消失。
        // 保留默认 hook —— 有终端的时候（开发、CLI）照旧看得到。
        let default_hook = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            tracing::error!("panic: {info}");
            default_hook(info);
        }));

        if let Some(path) = log_path {
            tracing::debug!(path = %path.display(), "日志同时写入文件");
        }
    }

    // 密钥从 `~/.zex/.env` 读进环境变量。必须在 `startup_state` 之前：
    // 向导写进去的密钥要靠这一步才会生效，否则用户填完仍然连不上。
    zex_app::config::load_env_file();

    // 配置不齐不再直接退出 —— GUI 进程在 Windows 上没有控制台，
    // 那行 `eprintln!` 谁也看不到，用户看到的是双击后什么都没发生。
    // 现在分派给向导：能就地配好，配完直接进主界面，不必重启。
    let startup = zex_app::config::startup_state();

    gpui_kit::application()
        .with_assets(ZexAssets)
        .run(move |cx| {
            gpui_kit::init(cx);
            match startup {
                zex_app::config::Startup::Ready(cfg) => launch(*cfg, cx),
                zex_app::config::Startup::NeedsSetup(reason) => {
                    tracing::warn!(target: "zex::setup", "首次运行需要配置: {}", reason.summary());
                    zex_app::setup::open_window(reason, cx, Box::new(launch));
                }
            }
        });
}

/// 用一份可用的配置把主界面跑起来。
///
/// 单独成函数是为了能被向导调用第二次：用户在向导里填完并保存后，
/// 不需要重启进程，直接在这里构造内核、开主窗口。
fn launch(cfg: zex_app::config::ResolvedConfig, cx: &mut gpui::App) {
    let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));

    // MCP 工具必须在 agent 构造前连好：工具集是构造时定下的，
    // 之后再挂就得重建 agent（会丢当前会话状态）。
    let mcp_file = zex_app::read_file_config().unwrap_or_default();
    let (mcp_tools, mcp_status, _mcp_hub) = zex_app::connect_mcp_servers(&mcp_file);
    if !mcp_status.is_empty() {
        let ok = mcp_status.iter().filter(|s| s.ok).count();
        tracing::info!(total = mcp_status.len(), ok, "MCP 服务已连接");
    }

    let agent = match zex_app::build_agent_resuming_with(&cfg, cwd.clone(), mcp_tools) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("无法初始化内核: {e}");
            std::process::exit(1);
        }
    };

    let broker = agent.approvals();
    let active_session = agent.session_id().as_str().to_string();
    let sessions = load_sessions(agent.store());
    let model = cfg.model.clone();
    let provider_name = cfg.provider_name.clone();
    // 模型菜单：每个 provider 配当前模型名的后缀。配置里没写模型清单，
    // 用「provider/当前模型」的组合列出最务实 —— 切 provider 时
    // 模型名不变，用户可以在 config.json 里改。
    let models_by_provider = cfg.models.clone();
    let cwd_str = cwd.display().to_string();
    let store = Arc::new(agent.store().clone());
    let history = history_to_items(agent.history());

    // 把历史消息里内联的 base64 图片搬到 blobs/ 下，payload 只留引用。
    //
    // 放后台跑：要读几十兆 base64、写几十兆文件，还会 VACUUM 整个库，
    // 卡在启动路径上窗口要白屏好几秒。搬完库会小一大截，内存里也不再
    // 因为回看历史而把整会话的图解一遍。
    {
        let store = store.clone();
        std::thread::spawn(move || {
            let bak = zex_app::db_path().with_extension("bak-images");
            // 动的是历史数据，先留一份能退回去的快照。已有快照就不再占地方。
            if !bak.exists() {
                match store.snapshot_to(&bak) {
                    Ok(()) => tracing::info!(path = %bak.display(), "已备份数据库"),
                    Err(e) => {
                        tracing::warn!(error = %e, "备份失败，跳过图片外置");
                        return;
                    }
                }
            }
            match store.externalize_inline_images() {
                // 0 表示没有内联图片可搬（第二次启动以后都是这样）
                Ok(0) => {}
                Ok(n) => {
                    tracing::info!(count = n, "已把内联图片搬到 blobs/");
                    if let Err(e) = store.vacuum() {
                        tracing::warn!(error = %e, "整理数据库失败（不影响使用）");
                    }
                }
                Err(e) => tracing::warn!(error = %e, "图片外置失败"),
            }
        });
    }
    let tasks = load_tasks(agent.store());
    let handles = zex_app::spawn_core(agent, cfg.all_providers.clone(), cfg.provider_name.clone());
    let cmd_tx = handles.cmd_tx.clone();
    let mut event_rx = handles.event_rx;
    // 先按配置把主题状态装好：之后窗口建出来按系统外观定明暗时，
    // 才知道用户要的是哪一套、明暗跟着谁走
    let prefs = zex_app::read_file_config().unwrap_or_default().theme;
    for problem in zex_app::theme::init(prefs) {
        tracing::warn!(target: "zex::theme", "{problem}");
    }

    // 组件库主题先按浅色装上，真正的明暗在窗口建出来之后
    // 按系统外观定（见 open_window 里的 apply_appearance）：
    // 这里拿不到窗口，也就拿不到系统外观
    gpui_kit::component::Theme::change(gpui_kit::component::ThemeMode::Light, None, cx);
    apply_platform_font(cx);

    let options = WindowOptions {
        // X11 从 `icon` 读窗口图标；Wayland 不看它，改由 compositor
        // 按 `app_id` 去 .desktop 里找 `Icon=zex`（见 assets/linux）。
        // 两条路都铺好，任务栏在两个会话类型下才都有图标。
        icon: window_icon(),
        app_id: Some("zex".into()),
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(80.0), px(60.0)),
            size(px(1280.0), px(820.0)),
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some("Zex".into()),
            // 系统标题栏让位给自绘的那一条：
            // macOS/Windows 靠 appears_transparent，Linux 靠 window_decorations
            appears_transparent: true,
            traffic_light_position: Some(point(px(14.0), px(12.0))),
        }),
        window_decorations: Some(WindowDecorations::Client),
        // 窗口自身底色透明。Opaque（默认值）会让合成器先铺一层不透明底，
        // 于是主题里那些半透明的面板、背景图透出来的就是它，看着发黑。
        // 透明之后由我们自己的 div 决定画什么。
        window_background: WindowBackgroundAppearance::Transparent,
        ..Default::default()
    };
    let (handle, view) = match gpui_kit::open_window(options, cx, |window, cx| {
        // niri/sway 这类平铺器会忽略 WindowOptions 里的初始尺寸，
        // 这里再显式要一次；被忽略也无害（浮动窗口自行决定）。
        window.resize(size(px(1280.0), px(820.0)));

        // Esc 中断当前任务。用户等长任务时手在键盘上，
        // 去够鼠标点 ■ 那一下很别扭。
        cx.bind_keys([
            KeyBinding::new("escape", InterruptTask, Some("Zex")),
            KeyBinding::new("ctrl-r", HistorySearch, Some("Zex")),
        ]);

        let tx = cmd_tx.clone();
        let broker = broker.clone();
        let sessions = sessions.clone();
        let active = active_session.clone();
        let cwd = cwd_str.clone();
        let model = model.clone();
        let history = history.clone();
        let tasks = tasks.clone();
        let store_for_view = store.clone();
        let view = cx.new(|cx| {
            ChatView::new(
                tx,
                broker,
                sessions,
                active,
                cwd,
                model,
                models_by_provider,
                provider_name.clone(),
                history,
                tasks,
                store_for_view,
                window,
                cx,
            )
        });

        // 跟随系统明暗：系统切了主题，界面立刻跟着变。
        // 先按当前外观定一次，再挂监听 —— 否则启动瞬间会是
        // 浅色（`Palette` 的默认值），闪一下才变深
        apply_appearance(window.appearance(), cx);
        // 配置里已经配好的 IM 渠道，启动就接上
        view.update(cx, |this, cx| this.boot_im(window, cx));
        {
            let weak = view.downgrade();
            // detach：订阅活到窗口本身销毁为止。不 detach 的话
            // 返回值一 drop 就退订了，回调永远不会被调用
            window
                .observe_window_appearance(move |window, cx| {
                    apply_appearance(window.appearance(), cx);
                    let _ = weak.update(cx, |_, cx| cx.notify());
                })
                .detach();
        }

        // 关窗拦截：还有任务在跑就停下来问一句，而不是直接掐掉。
        // 不做托盘 —— Linux 的托盘在 Wayland 下不可靠，而且用户
        // 需要的是"明确知道我在后台跑着"，不是一个看不见的图标。
        {
            let weak = view.downgrade();
            let store = store.clone();
            window.on_window_should_close(cx, move |_window, cx| {
                let busy = store.has_running_work().unwrap_or(false);
                if !busy {
                    return true;
                }
                let _ = weak.update(cx, |this, cx| {
                    this.confirm_close = true;
                    cx.notify();
                });
                // 先不关：等用户在确认层里做决定
                false
            });
        }

        // 测试钩子：ZEX_AUTO_VOICE=<秒数> 自动录一段并转写。
        // Wayland 下既没法模拟点击、也没法对着麦克风说话，
        // 这是唯一能自动跑通录音→ASR 全链路的方式。
        if let Ok(secs) = std::env::var("ZEX_AUTO_VOICE") {
            if let Ok(secs) = secs.parse::<u64>() {
                let weak = view.downgrade();
                cx.spawn(async move |cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(2))
                        .await;
                    let _ = weak.update(cx, |this, cx| {
                        this.toggle_recording(cx);
                        eprintln!("[voice] 开始录音 {secs}s");
                    });
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(secs))
                        .await;
                    let _ = weak.update(cx, |this, cx| {
                        eprintln!("[voice] 停止录音");
                        this.toggle_recording(cx);
                    });
                })
                .detach();
            }
        }

        // 测试钩子：ZEX_AUTO_PANEL=1 时，等团队出现后自动打开
        // 第一个子智能体的右侧面板 —— Wayland 下没法模拟点击。
        if std::env::var("ZEX_AUTO_PANEL").is_ok() {
            let weak = view.downgrade();
            cx.spawn(async move |cx| {
                for _ in 0..40 {
                    cx.background_executor()
                        .timer(std::time::Duration::from_secs(2))
                        .await;
                    let done = weak
                        .update(cx, |this, cx| {
                            if let Some(a) = this.team.first().cloned() {
                                this.open_subagent_panel(&a.id, cx);
                                return true;
                            }
                            // team 只在有事件推过来时才有内容；
                            // 冷启动查看历史时退一步查库，别干等
                            let id = this
                                .store
                                .list_sub_agents()
                                .ok()
                                .and_then(|l| l.first().map(|r| r.id.clone()));
                            match id {
                                Some(id) => {
                                    this.open_subagent_panel(&id, cx);
                                    true
                                }
                                None => false,
                            }
                        })
                        .unwrap_or(true);
                    if done {
                        break;
                    }
                }
            })
            .detach();
        }

        // 测试钩子：ZEX_AUTO_FILE=<路径> 时自动在右侧面板开一个文件页，
        // 用于无人值守验证文件预览的渲染。
        if let Ok(path) = std::env::var("ZEX_AUTO_FILE") {
            let weak = view.downgrade();
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(900))
                    .await;
                let _ = weak.update(cx, |this, cx| {
                    // 分号分隔可以一次开多个，用来验证标签栏
                    for p in path.split(';').filter(|p| !p.is_empty()) {
                        this.open_file_tab(p, cx);
                    }
                });
            })
            .detach();
        }

        // 测试钩子：ZEX_AUTO_SWITCH=<mode>:<毫秒> —— 延迟切一次运行模式，
        // 走的是下拉菜单**同一条**路径（含"把挂着的审批按新模式结掉"）。
        //
        // 为什么需要它：这个 bug 的形态是"任务跑一半时切模式不生效"，
        // 而 Wayland 下没法注入鼠标去点下拉。不给一个确定性入口，
        // 这条路径就只能靠人肉点，回归了也发现不了。
        if let Ok(spec) = std::env::var("ZEX_AUTO_SWITCH") {
            let (mode_txt, delay) = match spec.split_once(':') {
                Some((m, d)) => (m.to_string(), d.parse::<u64>().unwrap_or(8000)),
                None => (spec.clone(), 8000),
            };
            let mode = match mode_txt.as_str() {
                "auto_edit" => zex_core::RunMode::AutoEdit,
                "plan" => zex_core::RunMode::Plan,
                "full_access" => zex_core::RunMode::FullAccess,
                _ => zex_core::RunMode::Confirm,
            };
            let weak = view.downgrade();
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(delay))
                    .await;
                let _ = weak.update(cx, |this, cx| {
                    this.run_mode = mode;
                    let sid = zex_core::SessionId::from(this.active_session.clone());
                    let _ = this.store.set_session_mode(&sid, mode);
                    this.push_mode_to_kernel(mode, cx);
                    cx.notify();
                    eprintln!("ZEX_AUTO_SWITCH 已切到 {}", mode.label());
                });
            })
            .detach();
        }

        // 测试钩子：ZEX_AUTO_VIEW=chat 启动后进对话视图。
        //
        // 自动任务那条路不走 `submit()`，所以视图会停在「工作台」——
        // 想截「任务完成」那句话就必须能进对话视图，否则永远截到
        // 工作台的待办列表，看起来像是提示没生效。
        if std::env::var("ZEX_AUTO_VIEW").as_deref() == Ok("chat") {
            let weak = view.downgrade();
            cx.spawn(async move |cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(700))
                    .await;
                let _ = weak.update(cx, |this, cx| {
                    this.mode = ViewMode::Chat;
                    cx.notify();
                });
            })
            .detach();
        }

        // 测试钩子：设了 ZEX_AUTO_PROMPT 就自动提交一条任务。
        // 只用于无人值守地跑通 GUI 全链路（Wayland 下没法模拟输入）。
        if let Ok(prompt) = std::env::var("ZEX_AUTO_PROMPT") {
            if !prompt.trim().is_empty() {
                let tx = view.read_with(cx, |v, _| v.cmd_tx.clone());
                let session = view.read_with(cx, |v, _| v.active_session.clone());
                {
                    // 同步投递即可：内核那边是独立线程
                    let mode = std::env::var("ZEX_AUTO_MODE")
                        .ok()
                        .map(|m| match m.as_str() {
                            "auto_edit" => zex_core::RunMode::AutoEdit,
                            "plan" => zex_core::RunMode::Plan,
                            "full_access" => zex_core::RunMode::FullAccess,
                            _ => zex_core::RunMode::Confirm,
                        });
                    let _ = tx.try_send(UiCommand::UserPrompt {
                        session: zex_core::SessionId::from(session),
                        text: prompt,
                        attachments: vec![],
                        model: None,
                        mode,
                        thinking: None,
                        scope: None,
                        automation: None,
                    });
                }
            }
        }

        view
    }) {
        Ok(v) => v,
        Err(e) => {
            eprintln!("无法创建窗口: {e}");
            return;
        }
    };
    let _ = handle;

    let weak = view.downgrade();
    cx.spawn(async move |cx| {
        while let Some(ev) = event_rx.recv().await {
            let alive = weak
                .update_in(cx, |this, window, cx| this.handle_event(ev, window, cx))
                .is_ok();
            if !alive {
                break;
            }
        }
    })
    .detach();
}

/// 把 MCP 表单里的文本解析成服务配置。
///
/// 参数与环境变量都用空格分隔。做成自由函数是为了能测：
/// `KEY=VALUE` 的边界（缺等号、空键、空值）很容易写错，
/// 而它在 UI 里，不抽出来就只能靠手点。
fn parse_mcp_fields(
    command: &str,
    args: &str,
    env: &str,
) -> std::result::Result<zex_mcp::ServerConfig, String> {
    let command = command.trim().to_string();
    if command.is_empty() {
        return Err("填要启动的命令，例如 npx 或 uvx".into());
    }

    let args: Vec<String> = args.split_whitespace().map(str::to_string).collect();

    let mut map = std::collections::HashMap::new();
    for kv in env.split_whitespace() {
        match kv.split_once('=') {
            Some((k, v)) if !k.is_empty() => {
                map.insert(k.to_string(), v.to_string());
            }
            _ => return Err(format!("环境变量要写成 KEY=VALUE，`{kv}` 不是")),
        }
    }

    Ok(zex_mcp::ServerConfig {
        command,
        args,
        env: map,
    })
}

#[cfg(test)]
mod subagent_routing {
    use super::mirrors_into_active;

    /// 本会话派出的子智能体：动作回流到本会话，用户不用点进去也知道它在干什么。
    #[test]
    fn own_subagent_mirrors() {
        assert!(mirrors_into_active("sub-1", "main", "main"));
    }

    /// 别的会话派出的子智能体：不能进当前会话。
    ///
    /// 回归测试：早先只比对 `agent_session != active`，于是任何后台会话的
    /// 子智能体都把执行过程写进了用户正在看的那个会话，看起来像串台。
    #[test]
    fn foreign_subagent_does_not_mirror() {
        assert!(!mirrors_into_active("sub-2", "other", "main"));
    }

    /// 主对话自己：它不是子智能体，本来就走正常流式显示，不该重复回流。
    #[test]
    fn main_session_never_mirrors() {
        assert!(!mirrors_into_active("main", "main", "main"));
    }

    /// 挂在别的会话下、但会话 id 恰好等于 active 的畸形数据也不能回流。
    #[test]
    fn self_parented_subagent_does_not_mirror() {
        assert!(!mirrors_into_active("main", "main", "main"));
        assert!(!mirrors_into_active("x", "main", "x"));
    }
}

#[cfg(test)]
mod dashboard_rows {
    use super::{DASHBOARD_GAP, card_height, rows_for};

    /// 声明高度折成整数行：不足一行算一行，超出的向上取整。
    ///
    /// 这是工作台整齐的唯一保障 —— 卡片要是按各自声明的像素高画，
    /// 同一行立刻高矮不齐（150 的挨着 380 的，矮的底下空一大片）。
    #[test]
    fn folds_to_whole_rows() {
        let row_h = 200.0;
        assert_eq!(rows_for(150, row_h), 1, "150 高只占一行");
        assert_eq!(rows_for(200, row_h), 1, "正好一行");
        assert_eq!(rows_for(200, row_h), 1, "正好装满一行还是 1 行");
        assert_eq!(rows_for(201, row_h), 2, "超出一点就要第二行");
        assert_eq!(rows_for(380, row_h), 2, "380 要两行才装得下");
        assert_eq!(rows_for(400, row_h), 2);
        assert_eq!(rows_for(0, row_h), 1, "没声明也得占一行");
    }

    /// 行数换算成像素时要把行间距算进去，否则跨行卡片会和邻行错开半个 gap。
    #[test]
    fn height_includes_gaps() {
        let row_h = 200.0;
        assert_eq!(card_height(1, row_h), 200.0);
        assert_eq!(card_height(2, row_h), 2.0 * row_h + DASHBOARD_GAP);
        assert_eq!(card_height(3, row_h), 3.0 * row_h + 2.0 * DASHBOARD_GAP);
    }

    /// 跨行卡片的实际高度应该正好等于它跨越的那几行加起来。
    ///
    /// 差一个 gap 的后果是这张卡比相邻行高出一截，网格又开始歪。
    #[test]
    fn two_rows_match_two_single_rows() {
        let row_h = 200.0;
        let one = card_height(1, row_h);
        let two = card_height(2, row_h);
        assert_eq!(two, one * 2.0 + DASHBOARD_GAP);
    }
}

#[cfg(test)]
mod drafts {
    use super::carry_draft;
    use std::collections::HashMap;

    /// 在 A 打了一半就切走：内容要留在 A 名下，不能跟过去。
    ///
    /// 回归测试：输入框是同一个 `TextareaState` 实例，早先切换会话时
    /// 没人搬内容，于是 A 的草稿原样出现在 B 的输入框里 —— 接着发出去
    /// 就串到另一个会话了。
    #[test]
    fn leaving_session_keeps_its_draft() {
        let mut drafts = HashMap::new();
        let shown = carry_draft(&mut drafts, "ses_a", "ses_b", "在 A 打了一半的话");
        assert_eq!(shown, "", "B 的输入框应当是空的");
        assert_eq!(
            drafts.get("ses_a").map(String::as_str),
            Some("在 A 打了一半的话")
        );
    }

    /// 切回自己的会话，草稿要还原。
    #[test]
    fn returning_restores_draft() {
        let mut drafts = HashMap::new();
        carry_draft(&mut drafts, "ses_a", "ses_b", "A 的草稿");
        let shown = carry_draft(&mut drafts, "ses_b", "ses_a", "");
        assert_eq!(shown, "A 的草稿");
    }

    /// 两个会话各留各的，互不覆盖。
    #[test]
    fn drafts_are_per_session() {
        let mut drafts = HashMap::new();
        carry_draft(&mut drafts, "ses_a", "ses_b", "A 的");
        carry_draft(&mut drafts, "ses_b", "ses_c", "B 的");
        assert_eq!(drafts.get("ses_a").map(String::as_str), Some("A 的"));
        assert_eq!(drafts.get("ses_b").map(String::as_str), Some("B 的"));
    }

    /// 空输入不占位：留个空字符串等于记住"这个会话有过草稿"，可它什么都没有。
    #[test]
    fn blank_input_is_not_stored() {
        let mut drafts = HashMap::new();
        carry_draft(&mut drafts, "ses_a", "ses_b", "有内容");
        carry_draft(&mut drafts, "ses_a", "ses_b", "   ");
        assert!(!drafts.contains_key("ses_a"), "清空后不该留着空草稿");
    }

    /// 发出去之后草稿要清掉，否则切走再切回来会"复活"已发送的内容。
    #[test]
    fn sent_message_does_not_come_back() {
        let mut drafts = HashMap::new();
        carry_draft(&mut drafts, "ses_a", "ses_b", "马上要发的话");
        // 发送路径会 remove
        drafts.remove("ses_a");
        let shown = carry_draft(&mut drafts, "ses_b", "ses_a", "");
        assert_eq!(shown, "", "已发送的内容不该再出现");
    }
}

#[cfg(test)]
mod placement {
    use super::Placement;

    #[test]
    fn parse_recognizes_main_and_falls_back_to_panel() {
        assert_eq!(Placement::parse("main"), Placement::Main);
        assert_eq!(Placement::parse("MAIN"), Placement::Main);
        assert_eq!(Placement::parse(" main "), Placement::Main);
        // 配置是给人手改的。写错一个词不该让应用消失，
        // 退回默认位置（面板）比拒绝启动合理
        assert_eq!(Placement::parse("panel"), Placement::Panel);
        assert_eq!(Placement::parse(""), Placement::Panel);
        assert_eq!(Placement::parse("主区域"), Placement::Panel);
        assert_eq!(Placement::parse("Main!"), Placement::Panel);
    }

    #[test]
    fn as_str_round_trips() {
        for p in [Placement::Panel, Placement::Main] {
            assert_eq!(Placement::parse(p.as_str()), p, "{} 往返失败", p.as_str());
        }
    }
}

#[cfg(test)]
mod mcp_form {

    #[test]
    fn mcp_fields_parse_args_and_env() {
        let s = super::parse_mcp_fields(
            "npx",
            "-y @modelcontextprotocol/server-filesystem /tmp",
            "API_KEY=abc DEBUG=1",
        )
        .unwrap();
        assert_eq!(s.command, "npx");
        assert_eq!(
            s.args,
            vec![
                "-y".to_string(),
                "@modelcontextprotocol/server-filesystem".to_string(),
                "/tmp".to_string()
            ]
        );
        assert_eq!(s.env.get("API_KEY").map(String::as_str), Some("abc"));
        assert_eq!(s.env.get("DEBUG").map(String::as_str), Some("1"));
    }

    #[test]
    fn mcp_fields_allow_empty_args_and_env() {
        let s = super::parse_mcp_fields("uvx", "", "  ").unwrap();
        assert!(s.args.is_empty());
        assert!(s.env.is_empty());
    }

    #[test]
    fn mcp_fields_reject_bad_env() {
        // 少了等号、或者键为空，都该明确报错而不是塞个奇怪的变量进去
        for bad in ["NOEQUALS", "=onlyvalue", "OK=1 BROKEN"] {
            let e = super::parse_mcp_fields("npx", "", bad).unwrap_err();
            assert!(e.contains("KEY=VALUE"), "错误信息没说清格式: {e}");
        }
    }

    #[test]
    fn mcp_fields_reject_empty_command() {
        let e = super::parse_mcp_fields("   ", "", "").unwrap_err();
        assert!(e.contains("命令"), "错误信息没说缺什么: {e}");
    }

    #[test]
    fn mcp_fields_value_may_contain_equals() {
        // base64 之类以 = 结尾的值很常见，只能按第一个 = 切
        let s = super::parse_mcp_fields("npx", "", "TOKEN=abc==").unwrap();
        assert_eq!(s.env.get("TOKEN").map(String::as_str), Some("abc=="));
    }
}

#[cfg(test)]
mod slash_rules {
    use super::ChatView;

    #[test]
    fn a_path_is_not_a_command() {
        // 回归：用户以绝对路径开头描述任务时，提示词被当成"未知命令"
        // 吞掉，界面上什么都不会发生。
        assert!(!ChatView::looks_like_command(
            "/home/adam/Workspace/BeiTanXian 在这个目录下创建一个电商应用"
        ));
        assert!(!ChatView::looks_like_command(
            "/etc/nginx/nginx.conf 改一下"
        ));
        assert!(!ChatView::looks_like_command("/tmp"));
    }

    #[test]
    fn real_commands_are_still_commands() {
        for cmd in ["/new", "/clear", "/model", "/help", "/?", "/model deepseek"] {
            assert!(ChatView::looks_like_command(cmd), "`{cmd}` 应该当命令");
        }
        // 打错命令名的仍然要走到"没有这个命令"的提示
        assert!(ChatView::looks_like_command("/modle"));
        // 参数里带斜杠不影响：切模型时模型名常带 `provider/model`
        assert!(ChatView::looks_like_command(
            "/model deepseek/deepseek-flash"
        ));
    }

    #[test]
    fn plain_text_is_not_a_command() {
        assert!(!ChatView::looks_like_command("帮我改个 bug"));
        assert!(!ChatView::looks_like_command(""));
        assert!(!ChatView::looks_like_command("   /home/u/x"));
    }
}

#[cfg(test)]
mod tool_preview {
    // 精确导入而不是 `super::*`：bin crate 顶上有一堆通配导入，
    // 全引进来会让 `#[test]` 的宏展开递归到爆栈
    use super::{
        DIFF_CONTEXT, DiffKind, MAX_WRITE_PREVIEW, ToolPreview, line_diff, model_says, preview_for,
    };

    #[test]
    fn shell_shows_the_command_not_the_json() {
        // 回归：以前把 `{"command":"ls -la"}` 原样摊在卡片上，
        // 还被 compact_args 压成一行
        let args = serde_json::json!({"command": "ls -la"});
        let Some(ToolPreview::Command { text, .. }) = preview_for("shell", &args) else {
            panic!("shell 该给出命令预览");
        };
        assert_eq!(text, "ls -la");
    }

    #[test]
    fn shell_description_rides_along_but_is_optional() {
        let with = serde_json::json!({
            "command": "go build ./...",
            "description": "编译后端，检查有没有类型错误"
        });
        let Some(ToolPreview::Command { text, about }) = preview_for("shell", &with) else {
            panic!("shell 该给出命令预览");
        };
        assert_eq!(text, "go build ./...");
        assert_eq!(about.as_deref(), Some("编译后端，检查有没有类型错误"));

        // 老模型不填这个字段，界面要照常工作
        let without = serde_json::json!({"command": "ls"});
        let Some(ToolPreview::Command { about, .. }) = preview_for("shell", &without) else {
            panic!("没自述也该有预览");
        };
        assert!(about.is_none());
    }

    #[test]
    fn blank_description_is_treated_as_absent() {
        // 模型偶尔给个空串或纯空格，别在界面上留一行空标题
        let args = serde_json::json!({"command": "ls", "description": "   "});
        assert!(model_says(&args).is_none());
    }

    #[test]
    fn write_to_new_file_shows_content() {
        let args = serde_json::json!({
            "path": "/tmp/zex-preview-does-not-exist.rs",
            "content": "fn main() {}\n"
        });
        let Some(ToolPreview::Write { lang, body }) = preview_for("fs_write", &args) else {
            panic!("新文件该按全文展示");
        };
        assert_eq!(lang, "rust");
        assert!(body.contains("fn main"), "实际: {body}");
    }

    #[test]
    fn long_content_is_truncated() {
        let big = "x".repeat(MAX_WRITE_PREVIEW + 500);
        let args = serde_json::json!({"path": "/tmp/zex-big.txt", "content": big});
        let Some(ToolPreview::Write { body, .. }) = preview_for("fs_write", &args) else {
            panic!("该按全文展示");
        };
        assert!(body.chars().count() <= MAX_WRITE_PREVIEW + 40);
        assert!(body.contains("已截断"), "截断要有提示");
    }

    #[test]
    fn other_tools_have_no_preview() {
        // 读文件、搜内容的参数本来就短，原样显示 JSON 更省事
        assert!(preview_for("fs_read", &serde_json::json!({"path": "a"})).is_none());
        assert!(preview_for("grep", &serde_json::json!({"pattern": "x"})).is_none());
    }

    #[test]
    fn diff_keeps_only_changed_lines_plus_context() {
        let lines = line_diff("a\nb\nc\nd\ne\nf\ng", "a\nb\nc\nD\ne\nf\ng");

        let removed: Vec<_> = lines
            .iter()
            .filter(|l| l.kind == DiffKind::Removed)
            .map(|l| l.text.as_str())
            .collect();
        let added: Vec<_> = lines
            .iter()
            .filter(|l| l.kind == DiffKind::Added)
            .map(|l| l.text.as_str())
            .collect();
        assert_eq!(removed, vec!["d"], "只该标出真正改掉的那行");
        assert_eq!(added, vec!["D"]);

        // 上下文不要整篇搬过来
        let same = lines.iter().filter(|l| l.kind == DiffKind::Same).count();
        assert!(same <= DIFF_CONTEXT * 2, "上下文行太多：{same}");
    }

    #[test]
    fn identical_content_has_no_diff() {
        let lines = line_diff("a\nb", "a\nb");
        assert!(
            lines.iter().all(|l| l.kind == DiffKind::Same),
            "内容没变就不该有 - / + 行"
        );
    }

    #[test]
    fn empty_lines_keep_their_place() {
        // 空行也要占位，否则 diff 里少一行会看不出来
        let lines = line_diff("a\n\nb", "a\nX\nb");
        assert!(
            lines
                .iter()
                .any(|l| l.kind == DiffKind::Removed && l.text.is_empty()),
            "被删掉的空行要出现"
        );
    }
}

#[cfg(test)]
mod image_display {
    use super::{ImageViewer, image_src_for, sniff_image_format};
    use gpui_kit::{point, px};

    #[test]
    fn only_show_image_yields_a_source() {
        let args = serde_json::json!({"source": "/tmp/a.png"});
        assert_eq!(
            image_src_for("show_image", &args).as_deref(),
            Some("/tmp/a.png")
        );
        // 别的工具即使参数里有 source 也不该被当成图片
        assert!(image_src_for("web_fetch", &args).is_none());
        assert!(image_src_for("shell", &args).is_none());
    }

    #[test]
    fn shot_path_comes_back_from_history() {
        use super::image_src_from_tool_result;
        // 真实的输出形态：第一行是路径，后面还有提示
        let out = "截图已保存并显示在对话里：/home/adam/.zex/shots/shot-1.png\n\
                   用户能直接看到，不用再描述画面内容。";
        assert_eq!(
            image_src_from_tool_result(Some("browser_screenshot"), out).as_deref(),
            Some("/home/adam/.zex/shots/shot-1.png")
        );
    }

    #[test]
    fn truncated_shot_still_yields_its_path() {
        use super::image_src_from_tool_result;
        // 截断说明是第二段，不能把路径那行挤掉
        let out = "截图已保存并显示在对话里：/tmp/a.png\n\n\
                   注意：页面总高 33657px，只截了前 8000px。";
        assert_eq!(
            image_src_from_tool_result(Some("browser_screenshot"), out).as_deref(),
            Some("/tmp/a.png")
        );
    }

    #[test]
    fn other_tools_do_not_grow_images() {
        use super::image_src_from_tool_result;
        let out = "截图已保存并显示在对话里：/tmp/a.png";
        // 名字对不上就不认：别的工具输出里出现同样的话不该被当成图
        assert!(image_src_from_tool_result(Some("shell"), out).is_none());
        // 没有前缀的普通输出
        assert!(image_src_from_tool_result(Some("browser_screenshot"), "ok").is_none());
        // 前缀后是空的
        assert!(
            image_src_from_tool_result(Some("browser_screenshot"), "截图已保存并显示在对话里：")
                .is_none()
        );
    }

    #[test]
    fn replaying_history_keeps_the_screenshot() {
        use super::history_to_items;
        // 一条调用 + 一条结果，走和真实加载一样的路径
        let msgs = vec![
            zex_core::Message::Assistant {
                content: vec![zex_core::Part::Text {
                    text: "截好了".into(),
                }],
                tool_calls: vec![zex_core::ToolCall {
                    id: zex_core::ToolCallId::new("c1"),
                    name: "browser_screenshot".into(),
                    arguments: serde_json::json!({"full_page": true}),
                }],
            },
            zex_core::Message::Tool {
                call_id: zex_core::ToolCallId::new("c1"),
                name: Some("browser_screenshot".into()),
                content: format!(
                    "{}~/.zex/shots/shot-9.png\n用户能直接看到。",
                    zex_tools::browser::SHOT_SAVED_PREFIX
                ),
                is_error: false,
                meta: None,
            },
        ];
        let items = history_to_items(&msgs);
        let src: Vec<String> = items
            .iter()
            .flat_map(|m| match &m.kind {
                super::MsgKind::ToolGroup { steps } => steps
                    .iter()
                    .filter_map(|s| s.image_src.clone())
                    .collect::<Vec<_>>(),
                _ => Vec::new(),
            })
            .collect();
        assert_eq!(src, vec!["~/.zex/shots/shot-9.png".to_string()]);
    }

    #[test]
    fn replay_prefers_meta_over_the_old_text_bridge() {
        use super::history_to_items;
        // 新数据：meta 里带路径，正文里那句提示已经在文案上动了手脚 ——
        // 只要 meta 在，就按 meta 来
        let msgs = vec![
            zex_core::Message::Assistant {
                content: vec![zex_core::Part::Text { text: "好".into() }],
                tool_calls: vec![zex_core::ToolCall {
                    id: zex_core::ToolCallId::new("c1"),
                    name: "browser_screenshot".into(),
                    arguments: serde_json::json!({"full_page": true}),
                }],
            },
            zex_core::Message::Tool {
                call_id: zex_core::ToolCallId::new("c1"),
                name: Some("browser_screenshot".into()),
                content: "截图已保存".into(),
                is_error: false,
                meta: Some(serde_json::json!({
                    "kind": "image",
                    "source": "/home/u/.zex/shots/shot-3.png"
                })),
            },
        ];
        let items = history_to_items(&msgs);
        let src: Vec<String> = items
            .iter()
            .flat_map(|m| match &m.kind {
                super::MsgKind::ToolGroup { steps } => {
                    steps.iter().filter_map(|s| s.image_src.clone()).collect()
                }
                _ => Vec::new(),
            })
            .collect();
        assert_eq!(src, vec!["/home/u/.zex/shots/shot-3.png".to_string()]);
    }

    #[test]
    fn one_session_takes_one_address() {
        use super::dedupe_bindings;
        let mut b = std::collections::BTreeMap::new();
        b.insert("oc_a".into(), "ses_1".into());
        b.insert("oc_b".into(), "ses_1".into()); // 冲突：都指向 ses_1
        b.insert("oc_c".into(), "ses_2".into());

        let (out, dropped) = dedupe_bindings(&b);
        assert_eq!(out.len(), 2, "一个会话只留一个地址");
        assert_eq!(dropped, vec!["oc_b".to_string()], "多余的记下来");
        // 保留字典序最小的，结果可复现
        assert_eq!(out.get("oc_a").map(String::as_str), Some("ses_1"));
        assert_eq!(out.get("oc_c").map(String::as_str), Some("ses_2"));
    }

    #[test]
    fn dedupe_keeps_clean_configs_untouched() {
        use super::dedupe_bindings;
        let mut b = std::collections::BTreeMap::new();
        b.insert("oc_a".into(), "ses_1".into());
        b.insert("ou_me".into(), "ses_2".into());
        let (out, dropped) = dedupe_bindings(&b);
        assert_eq!(out, b);
        assert!(dropped.is_empty());
    }

    #[test]
    fn chat_id_binding_wins_over_open_id() {
        use super::resolve_im_session;
        let mut b = std::collections::BTreeMap::new();
        b.insert("oc_group1".into(), "ses_group".into());
        b.insert("ou_me".into(), "ses_me".into());

        // 群里说话：群绑了就用群（整个群进一个会话）
        assert_eq!(
            resolve_im_session(&b, "oc_group1", "ou_someone").as_deref(),
            Some("ses_group")
        );
        // 私聊：没有 chat 绑定，退到人
        assert_eq!(
            resolve_im_session(&b, "oc_private_x", "ou_me").as_deref(),
            Some("ses_me")
        );
        // 都对不上：没有隐式归属
        assert_eq!(resolve_im_session(&b, "oc_other", "ou_stranger"), None);
    }

    #[test]
    fn open_id_alone_is_enough() {
        // 用户手上只有自己的 open_id（白名单里那个），
        // 单聊的 chat_id 他根本看不到 —— 这种绑定必须能用
        use super::resolve_im_session;
        let mut b = std::collections::BTreeMap::new();
        b.insert("ou_e64050b69f05685bb8a301d2445146f1".into(), "ses_a".into());
        assert_eq!(
            resolve_im_session(&b, "oc_whatever", "ou_e64050b69f05685bb8a301d2445146f1").as_deref(),
            Some("ses_a")
        );
    }

    #[test]
    fn two_sessions_two_addresses() {
        // A 会话绑人、B 会话绑群，互不干扰
        use super::{chat_for_session, resolve_im_session};
        let mut b = std::collections::BTreeMap::new();
        b.insert("ou_me".into(), "ses_a".into());
        b.insert("oc_group".into(), "ses_b".into());

        assert_eq!(
            resolve_im_session(&b, "oc_dm", "ou_me").as_deref(),
            Some("ses_a")
        );
        assert_eq!(
            resolve_im_session(&b, "oc_group", "ou_other").as_deref(),
            Some("ses_b")
        );
        // 反向也对得上
        assert_eq!(chat_for_session(&b, "ses_a").as_deref(), Some("ou_me"));
        assert_eq!(chat_for_session(&b, "ses_b").as_deref(), Some("oc_group"));
    }

    #[test]
    fn only_bound_chats_map_to_a_session() {
        use super::chat_for_session;
        let mut b = std::collections::BTreeMap::new();
        b.insert("oc_abc".to_string(), "ses_42".to_string());

        // 绑定的会话反查得到群
        assert_eq!(chat_for_session(&b, "ses_42").as_deref(), Some("oc_abc"));
        // 没绑定的会话不是 IM 会话，PC 上聊的不该发到手机
        assert_eq!(chat_for_session(&b, "ses_other"), None);
        // 旧的 `im-` 前缀不再被当成 IM 会话：
        // 群和会话是手工配对的，没有隐式归属
        assert_eq!(chat_for_session(&b, "im-oc_xyz"), None);
    }

    #[test]
    fn mapping_is_one_chat_to_one_session() {
        use super::chat_for_session;
        // 图上的形状：三个群各连一个会话
        let mut b = std::collections::BTreeMap::new();
        b.insert("oc_1".into(), "ses_a".into());
        b.insert("oc_2".into(), "ses_b".into());
        b.insert("oc_3".into(), "ses_c".into());

        assert_eq!(chat_for_session(&b, "ses_a").as_deref(), Some("oc_1"));
        assert_eq!(chat_for_session(&b, "ses_b").as_deref(), Some("oc_2"));
        assert_eq!(chat_for_session(&b, "ses_c").as_deref(), Some("oc_3"));
        // 没配对的会话不属于任何群
        assert_eq!(chat_for_session(&b, "ses_d"), None);
    }

    #[test]
    fn approval_notice_says_what_and_where() {
        use super::approval_notice;
        let req = zex_core::event::ApprovalRequest {
            id: zex_core::ApprovalId::generate(),
            turn: zex_core::TurnId::generate(),
            tool: "shell".into(),
            risk: zex_core::Risk::Destructive,
            arguments: serde_json::json!({"command": "rm -rf /tmp/build"}),
            summary: "会删除目录".into(),
            grantable: false,
            tainted: false,
        };
        let text = approval_notice(&req);
        // 四件事缺一不可：哪个工具、多危险、为什么、要干嘛
        assert!(text.contains("shell"), "要写清工具：{text}");
        assert!(text.contains("会删除目录"), "要写清原因：{text}");
        assert!(text.contains("rm -rf"), "要把命令本身露出来：{text}");
        assert!(text.contains("电脑上"), "要指明去哪批：{text}");
        assert!(!text.contains("批准</"), "这版不该有按钮占位");
    }

    #[test]
    fn blank_source_is_ignored() {
        let args = serde_json::json!({"source": "   "});
        assert!(image_src_for("show_image", &args).is_none());
        // 参数缺字段、或者不是字符串，都不能 panic
        assert!(image_src_for("show_image", &serde_json::json!({})).is_none());
        assert!(image_src_for("show_image", &serde_json::json!({"source": 42})).is_none());
    }

    #[test]
    fn sniffs_format_from_magic_bytes() {
        use gpui_kit::ImageFormat;
        assert_eq!(
            sniff_image_format(&[0x89, b'P', b'N', b'G', 0x0D]),
            ImageFormat::Png
        );
        assert_eq!(sniff_image_format(&[0xFF, 0xD8, 0xFF]), ImageFormat::Jpeg);
        assert_eq!(sniff_image_format(b"GIF89a"), ImageFormat::Gif);
        assert_eq!(
            sniff_image_format(b"RIFF\x00\x00\x00\x00WEBPVP8"),
            ImageFormat::Webp
        );
        assert_eq!(sniff_image_format(b"BM\x00\x00"), ImageFormat::Bmp);
    }

    #[test]
    fn pan_is_clamped_to_image_edges() {
        use super::ImageViewer;
        // 图片 1800x1300 放在 1000x800 的视口里：横向能拖 (1800-1000)/2=400，
        // 纵向 (1300-800)/2=250
        let p = ImageViewer::clamp_pan(
            point(px(9999.0), px(-9999.0)),
            (1800.0, 1300.0),
            (1000.0, 800.0),
        );
        assert!(
            (f32::from(p.x) - 400.0).abs() < 0.5,
            "横向钳到 400，实际 {}",
            f32::from(p.x)
        );
        assert!(
            (f32::from(p.y) + 250.0).abs() < 0.5,
            "纵向钳到 -250，实际 {}",
            f32::from(p.y)
        );
    }

    #[test]
    fn small_image_cannot_be_dragged_away() {
        use super::ImageViewer;
        // 图片比视口小：拖不动。否则能把图拖出屏幕，只剩一片空白，
        // 用户会以为图没了
        let p = ImageViewer::clamp_pan(
            point(px(500.0), super::px(500.0)),
            (300.0, 200.0),
            (1000.0, 800.0),
        );
        assert_eq!(f32::from(p.x), 0.0);
        assert_eq!(f32::from(p.y), 0.0);
    }

    #[test]
    fn zooming_enlarges_the_image_so_pan_gets_room() {
        use super::ImageViewer;
        // 100% 时 900x650；放大到 2 倍应该翻倍，
        // 否则"放大"只是把同一张图重新描一遍
        let mut v = ImageViewer::new("x".into());
        let (w1, h1) = v.img_size();
        v.zoom = 2.0;
        let (w2, h2) = v.img_size();
        assert!((w2 - w1 * 2.0).abs() < 1.0, "{w1} → {w2}");
        assert!((h2 - h1 * 2.0).abs() < 1.0, "{h1} → {h2}");
        // 放大后才有拖动空间
        let roomy =
            ImageViewer::clamp_pan(point(px(300.0), super::px(0.0)), (w2, h2), (1000.0, 800.0));
        assert!((f32::from(roomy.x) - 300.0).abs() < 1.0);
    }

    #[test]
    fn unknown_bytes_fall_back_to_png() {
        // 扩展名和真实格式对不上时不该直接报错：先按 PNG 试，
        // 解不出来显示裂图，比"无法显示"更接近用户预期
        assert_eq!(
            sniff_image_format(b"totally not an image"),
            gpui_kit::ImageFormat::Png
        );
    }

    #[test]
    fn loads_local_file_bytes() {
        use super::load_image_bytes;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("shot.png");
        // 真 PNG 文件头足够让嗅探认出格式
        let png: [u8; 12] = [0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];
        std::fs::write(&path, png).unwrap();

        let bytes = load_image_bytes(&path.to_string_lossy()).unwrap();
        assert_eq!(bytes.len(), png.len());
        assert_eq!(sniff_image_format(&bytes), gpui_kit::ImageFormat::Png);
    }

    #[test]
    fn missing_file_says_so() {
        use super::load_image_bytes;
        let e = load_image_bytes("/nope/does-not-exist.png").unwrap_err();
        assert!(e.contains("读不到文件"), "错误信息要能看懂，实际是：{e}");
    }

    /// 真机抓一张网络图。默认不跑（要联网），需要时：
    /// `cargo test -p zex-app downloads_remote -- --ignored`
    #[test]
    #[ignore]
    fn downloads_remote_image() {
        use super::load_image_bytes;
        let bytes = load_image_bytes("https://www.rust-lang.org/static/images/rust-logo-blk.svg")
            .expect("下载失败");
        assert!(!bytes.is_empty());
    }

    #[test]
    fn zoom_is_clamped() {
        let v = ImageViewer::new("x".into());
        assert!((v.zoomed(2.0) - 2.0).abs() < f32::EPSILON);
        // 连按放大到离谱也不该超过上限
        assert!((v.zoomed(1000.0) - ImageViewer::MAX_ZOOM).abs() < f32::EPSILON);
        // 缩到看不见同样不行
        assert!((v.zoomed(0.0001) - ImageViewer::MIN_ZOOM).abs() < f32::EPSILON);
    }

    #[test]
    fn zoom_accumulates_from_current_value() {
        let mut v = ImageViewer::new("x".into());
        v.zoom = v.zoomed(1.18);
        v.zoom = v.zoomed(1.18);
        assert!((v.zoom - 1.18 * 1.18).abs() < 0.001);
    }
}

#[cfg(test)]
mod panel_active {
    // 精确导入：`super::*` 会把 bin 顶上那堆通配导入全带进来，
    // `#[test]` 的宏展开会递归到爆栈（同 tool_preview 的注释）
    use super::{ExtensionPanel, PanelTab, Placement, resolve_active};

    fn ext(id: &str, placement: Placement) -> PanelTab {
        PanelTab::Extension(ExtensionPanel {
            id: id.into(),
            name: id.into(),
            session: format!("ext-{id}"),
            placement,
            view: None,
            error: None,
            streaming: None,
            status: String::new(),
            net_request: None,
            clip_request: false,
            clip_read: false,
            clip_write: false,
        })
    }

    /// 回归：开了多个应用之后点标签没反应。
    ///
    /// 根因是渲染时直接取"第一个留在面板里的页"，把 `active` 完全忽略了。
    /// 单开一个应用时 `active` 恰好是 0，看起来正常，所以才漏到了线上。
    #[test]
    fn clicking_a_tab_actually_switches() {
        let tabs = vec![ext("a", Placement::Panel), ext("b", Placement::Panel)];
        assert_eq!(resolve_active(&tabs, 0), Some(0));
        assert_eq!(resolve_active(&tabs, 1), Some(1));
    }

    /// 三个的时候也不能只会显示第一个。
    #[test]
    fn any_tab_can_become_active() {
        let tabs = vec![
            ext("a", Placement::Panel),
            ext("b", Placement::Panel),
            ext("c", Placement::Panel),
        ];
        for i in 0..3 {
            assert_eq!(
                resolve_active(&tabs, i),
                Some(i),
                "第 {i} 个标签应该能被选中"
            );
        }
    }

    /// `active` 指向被挪到主区域的应用时，退回第一个还在面板里的。
    /// 那个应用的标签已经从标签栏消失了，再拿它渲染就和标签栏对不上。
    #[test]
    fn active_pointing_at_main_falls_back() {
        let tabs = vec![
            ext("a", Placement::Main),
            ext("b", Placement::Panel),
            ext("c", Placement::Panel),
        ];
        assert_eq!(resolve_active(&tabs, 0), Some(1));
        assert_eq!(resolve_active(&tabs, 2), Some(2));
    }

    /// 全都在主区域：面板没有可渲染的页。
    #[test]
    fn no_panel_tabs_means_nothing_to_render() {
        let tabs = vec![ext("a", Placement::Main)];
        assert_eq!(resolve_active(&tabs, 0), None);
        assert_eq!(resolve_active(&[], 0), None);
    }

    /// `active` 越界（关标签后没及时校正）不该 panic，退到第一个可见页。
    #[test]
    fn out_of_range_active_does_not_panic() {
        let tabs = vec![ext("a", Placement::Panel)];
        assert_eq!(resolve_active(&tabs, 9), Some(0));
    }
}

#[cfg(test)]
mod glass {
    // 精确导入：`super::*` 会让 `#[test]` 的宏展开递归爆栈
    use super::blur_image_bytes;
    use image::{ImageFormat, Rgba, RgbaImage};

    fn png_of(w: u32, h: u32, px: impl Fn(u32, u32) -> Rgba<u8>) -> Vec<u8> {
        let mut img = RgbaImage::new(w, h);
        for y in 0..h {
            for x in 0..w {
                img.put_pixel(x, y, px(x, y));
            }
        }
        let mut out = Vec::new();
        img.write_to(&mut std::io::Cursor::new(&mut out), ImageFormat::Png)
            .expect("编码测试图");
        out
    }

    /// 模糊后：尺寸减半（少占内存、显示时放大又是一层柔化）、
    /// 仍然是合法 PNG（不能交给 gpui 一个它认不出的格式）。
    #[test]
    fn blur_halves_size_and_stays_png() {
        let src = png_of(800, 480, |_, _| Rgba([10, 20, 30, 255]));
        let out = blur_image_bytes(&src, 12.0).expect("应该能模糊");

        assert_eq!(&out[..4], &[0x89, b'P', b'N', b'G'], "输出必须是 PNG");
        let back = image::load_from_memory(&out).expect("输出要能解回来");
        assert_eq!((back.width(), back.height()), (400, 240));
    }

    /// 真正验一遍"糊了"：左黑右白的分界线在原图里是突变，
    /// 模糊之后必须出现过渡像素。只验尺寸的话，一个没做任何处理的
    /// 缩放也能通过，等于没测。
    #[test]
    fn blur_actually_smooths_an_edge() {
        let src = png_of(800, 480, |x, _| {
            if x < 400 {
                Rgba([0, 0, 0, 255])
            } else {
                Rgba([255, 255, 255, 255])
            }
        });
        let out = blur_image_bytes(&src, 16.0).expect("应该能模糊");
        let back = image::load_from_memory(&out).expect("解回来").to_rgba8();

        // 输出 400x240，分界线在 x≈200。取那一竖排，应该是过渡色
        let mid = back.get_pixel(200, 120)[0];
        assert!(mid > 5 && mid < 250, "分界线处应该是过渡色，实际 {mid}");
        let left = back.get_pixel(8, 120)[0];
        let right = back.get_pixel(392, 120)[0];
        assert!(left < 60, "左半边应该还是暗的，实际 {left}");
        assert!(right > 195, "右半边应该还是亮的，实际 {right}");
    }

    /// 坏数据要报错，不能 panic：用户把 .txt 改名成 .jpg 是常事。
    #[test]
    fn garbage_input_is_an_error_not_a_panic() {
        assert!(blur_image_bytes(b"definitely not an image", 8.0).is_err());
    }
}
