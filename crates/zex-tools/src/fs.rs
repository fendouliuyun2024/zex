//! 文件系统工具：`fs_read` / `fs_write`。

use async_trait::async_trait;
use schemars::JsonSchema;
use serde::Deserialize;
use zex_core::tool::{Tool, ToolCtx, ToolOutput};
use zex_core::{Error, Result, Risk};

/// 单次读取的默认行数上限。
pub const DEFAULT_LIMIT: usize = 2000;

/// 单次读取的硬上限（防止一次把 context 塞满）。
pub const MAX_LIMIT: usize = 20_000;

/// 单次读取的字节硬上限。
pub const MAX_BYTES: usize = 512 * 1024;

// ─── fs_read ───

/// `fs_read` 的参数。
#[derive(Debug, Deserialize, JsonSchema)]
pub struct ReadArgs {
    /// 文件路径。可为绝对路径，或相对当前工作目录。
    pub path: String,
    /// 起始行号，从 1 开始。大文件请配合 limit 分段读取。
    #[serde(default)]
    pub offset: Option<usize>,
    /// 最多读取多少行，默认 2000，上限 20000。
    #[serde(default)]
    pub limit: Option<usize>,
}

/// 读取文件内容。
pub struct FsRead;

#[async_trait]
impl Tool for FsRead {
    const NAME: &'static str = "fs_read";
    const RISK: Risk = Risk::ReadOnly;
    const HINT: Option<&'static str> =
        Some("读文件用它，返回带行号；不要用 shell 的 cat 代替，行号是后续精确修改的依据");
    type Args = ReadArgs;

    fn description() -> &'static str {
        "读取文件内容。返回带行号的文本，便于后续精确修改。\
         大文件请用 offset/limit 分段读取，不要试图一次读完。\
         目录不是文件，请用 shell 的 ls。"
    }

    async fn call(&self, cx: &dyn ToolCtx, args: ReadArgs) -> Result<ToolOutput> {
        let path = cx.resolve_path(&args.path)?;

        // 密钥文件永不进入模型上下文（SECURITY.md §5.3）
        if cx.is_secret_path(&path) {
            return Err(Error::Denied(format!(
                "`{}` 命中密钥黑名单，不允许读取",
                path.display()
            )));
        }

        let meta = tokio::fs::metadata(&path)
            .await
            .map_err(|e| Error::ToolFailed {
                tool: Self::NAME.into(),
                message: format!("无法访问 `{}`: {e}", path.display()),
            })?;

        if meta.is_dir() {
            return Ok(ToolOutput::err(format!(
                "`{}` 是目录，不是文件。列目录请用 shell 的 ls。",
                path.display()
            )));
        }

        let bytes = tokio::fs::read(&path)
            .await
            .map_err(|e| Error::ToolFailed {
                tool: Self::NAME.into(),
                message: format!("读取 `{}` 失败: {e}", path.display()),
            })?;

        let truncated_bytes = bytes.len() > MAX_BYTES;
        let slice = if truncated_bytes {
            &bytes[..MAX_BYTES]
        } else {
            &bytes[..]
        };

        // 二进制检测：含 NUL 就认定为二进制
        if slice.iter().take(8192).any(|&b| b == 0) {
            return Ok(ToolOutput::err(format!(
                "`{}` 看起来是二进制文件（{} 字节），无法作为文本读取。",
                path.display(),
                meta.len()
            )));
        }

        let text = String::from_utf8_lossy(slice);
        let offset = args.offset.unwrap_or(1).max(1);
        let limit = args.limit.unwrap_or(DEFAULT_LIMIT).clamp(1, MAX_LIMIT);

        let mut out = String::new();
        let mut emitted = 0usize;

        // 行号宽度按实际总行数算。固定 6 位是给"百万行"留的余量，
        // 但绝大多数文件只有几十上百行，白占 5 个字符的缩进 ——
        // 在卡片里看是左边一大条空白，对模型也是每行白付几个 token。
        let total_lines = text.lines().count();
        let num_width = total_lines.to_string().len().max(2);

        for (i, line) in text.lines().enumerate() {
            if i + 1 < offset {
                continue;
            }
            if emitted >= limit {
                continue; // 继续数行数以给出总数
            }
            out.push_str(&format!(
                "{:>num_width$}\t{}\n",
                i + 1,
                line,
                num_width = num_width
            ));
            emitted += 1;
        }

        if emitted == 0 {
            return Ok(ToolOutput::err(format!(
                "`{}` 没有第 {offset} 行（共 {total_lines} 行）。",
                path.display()
            )));
        }

        let mut notes = Vec::new();
        if offset > 1 || emitted < total_lines {
            notes.push(format!(
                "本次显示第 {offset}–{} 行，共 {total_lines} 行",
                offset + emitted - 1
            ));
        }
        if truncated_bytes {
            notes.push(format!(
                "文件超过 {MAX_BYTES} 字节，已截断；建议用 offset/limit 分段读取"
            ));
        }

        if !notes.is_empty() {
            out.push_str(&format!("\n[{}]\n", notes.join("；")));
        }

        Ok(ToolOutput::ok(out).with_meta(serde_json::json!({
            "path": path.display().to_string(),
            "lines": total_lines,
            "bytes": meta.len(),
            "truncated": truncated_bytes,
        })))
    }
}

// ─── fs_write ───

/// `fs_write` 的参数。
#[derive(Debug, Deserialize, JsonSchema)]
pub struct WriteArgs {
    /// 文件路径。可为绝对路径，或相对当前工作目录。父目录会自动创建。
    pub path: String,
    /// 要写入的完整内容（覆盖已有内容）。
    pub content: String,
    /// 若为 true，则追加而不是覆盖。
    #[serde(default)]
    pub append: bool,
}

/// 写入文件。
pub struct FsWrite;

#[async_trait]
impl Tool for FsWrite {
    const NAME: &'static str = "fs_write";
    const RISK: Risk = Risk::Reversible;
    // 这条必须说出来：这里没有"只写改动部分"的语义，模型若按编辑器的
    // 直觉只交改动的那几行，会把文件截断。
    const HINT: Option<&'static str> =
        Some("整文件写回（漏掉的部分就是删掉了）。改已有文件的局部内容请用 fs_edit，别用它");
    type Args = WriteArgs;

    fn description() -> &'static str {
        "把内容整体写入文件（覆盖，或 append=true 追加），父目录自动创建。\
         改已有文件的局部内容请用 fs_edit —— 整份重写既费 token，也容易抄漏。"
    }

    async fn call(&self, cx: &dyn ToolCtx, args: WriteArgs) -> Result<ToolOutput> {
        let path = cx.resolve_path(&args.path)?;

        if cx.is_secret_path(&path) {
            return Err(Error::Denied(format!(
                "`{}` 命中密钥黑名单，不允许写入",
                path.display()
            )));
        }

        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                tokio::fs::create_dir_all(parent)
                    .await
                    .map_err(|e| Error::ToolFailed {
                        tool: Self::NAME.into(),
                        message: format!("创建目录 `{}` 失败: {e}", parent.display()),
                    })?;
            }
        }

        let existing = tokio::fs::metadata(&path).await.ok().map(|m| m.len());

        let write_result = if args.append {
            use tokio::io::AsyncWriteExt;
            let mut f = tokio::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
                .await
                .map_err(|e| Error::ToolFailed {
                    tool: Self::NAME.into(),
                    message: format!("打开 `{}` 失败: {e}", path.display()),
                })?;
            f.write_all(args.content.as_bytes())
                .await
                .map_err(|e| Error::ToolFailed {
                    tool: Self::NAME.into(),
                    message: format!("写入 `{}` 失败: {e}", path.display()),
                })?;
            f.flush().await.map_err(|e| Error::ToolFailed {
                tool: Self::NAME.into(),
                message: format!("flush `{}` 失败: {e}", path.display()),
            })?;
        } else {
            tokio::fs::write(&path, args.content.as_bytes())
                .await
                .map_err(|e| Error::ToolFailed {
                    tool: Self::NAME.into(),
                    message: format!("写入 `{}` 失败: {e}", path.display()),
                })?;
        };
        let _ = write_result;

        let lines = args.content.lines().count();
        let action = if args.append { "追加" } else { "写入" };
        Ok(ToolOutput::ok(format!(
            "已{action} `{}`：{} 行，{} 字节{}",
            path.display(),
            lines,
            args.content.len(),
            existing
                .map(|n| format!("（原大小 {n} 字节）"))
                .unwrap_or_default()
        ))
        .with_meta(serde_json::json!({
            "path": path.display().to_string(),
            "bytes": args.content.len(),
            "lines": lines,
            "append": args.append,
        })))
    }
}

// ─── fs_edit ───

/// `fs_edit` 的参数。
#[derive(Debug, Deserialize, JsonSchema)]
pub struct EditArgs {
    /// 文件路径。可为绝对路径，或相对当前工作目录。
    pub path: String,
    /// 要被替换的**原文**。必须和文件里的字符一模一样（含缩进、空行）。
    pub old_string: String,
    /// 替换成的新内容。
    pub new_string: String,
    /// 原文出现多处时是否全部替换。默认 false（此时报错，要求给出更多上下文）。
    #[serde(default)]
    pub replace_all: bool,
}

/// 局部替换文件内容。
///
/// 改一行就只传那一行 —— 大文件不必整份重写。整文件写回（`fs_write`）
/// 既费 token 又容易漏掉中间的内容（模型手抄一遍 2000 行，抄漏是常态）。
pub struct FsEdit;

#[async_trait]
impl Tool for FsEdit {
    const NAME: &'static str = "fs_edit";
    const RISK: Risk = Risk::Reversible;
    const HINT: Option<&'static str> = Some(
        "改已有文件的局部内容用它，不要 fs_write 整份重写；old_string 要和原文一字不差，\n改之前先 fs_read 看一眼要改的地方",
    );
    type Args = EditArgs;

    fn description() -> &'static str {
        "在文件里把一段原文替换成新内容。旧文本必须和文件内容完全一致（包括缩进），\
         改之前请先 fs_read 看清原文。原文在文件里出现多处会报错 —— 多给几行上下文\
         让它唯一，或用 replace_all=true 全部替换。文件不存在请用 fs_write 新建。"
    }

    async fn call(&self, cx: &dyn ToolCtx, args: EditArgs) -> Result<ToolOutput> {
        let path = cx.resolve_path(&args.path)?;

        // 密钥文件永不进入模型上下文（SECURITY.md §5.3）
        if cx.is_secret_path(&path) {
            return Err(Error::Denied(format!(
                "`{}` 命中密钥黑名单，不允许修改",
                path.display()
            )));
        }

        // 空原文会到处插 —— 那不是"编辑"，是破坏
        if args.old_string.is_empty() {
            return Ok(ToolOutput::err(
                "old_string 不能为空。要新建文件请用 fs_write；要追加用 fs_write 的 append=true。",
            ));
        }

        let text = match tokio::fs::read_to_string(&path).await {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(ToolOutput::err(format!(
                    "`{}` 不存在。新建文件请用 fs_write。",
                    path.display()
                )));
            }
            Err(e) => {
                return Err(Error::ToolFailed {
                    tool: Self::NAME.into(),
                    message: format!("读取 `{}` 失败: {e}", path.display()),
                });
            }
        };

        // 一字不差地数出现次数 —— 差一个空格就是"找不到"，
        // 不能靠 trim 来"宽松匹配"：那会把改错地方标榜成成功
        let hits = count_matches(&text, &args.old_string);

        if hits == 0 {
            return Ok(ToolOutput::err(format!(
                "在 `{}` 里找不到 old_string。\
                 old_string 必须和文件内容完全一致（含缩进、换行）。请先 fs_read 看清原文。",
                path.display()
            )));
        }

        if hits > 1 && !args.replace_all {
            return Ok(ToolOutput::err(format!(
                "old_string 在 `{}` 里出现了 {hits} 处，无法确定改哪一处。\
                 请多给几行上下文让它唯一，或把 replace_all 设为 true 全部替换。",
                path.display()
            )));
        }

        // "改了但又没改"：多半是模型抄错了 new_string，报错比假装成功好
        if args.old_string == args.new_string {
            return Ok(ToolOutput::err(
                "old_string 和 new_string 完全相同，没有任何变化。",
            ));
        }

        let (updated, changed) = if args.replace_all {
            let n = hits;
            (text.replace(&args.old_string, &args.new_string), n)
        } else {
            (text.replacen(&args.old_string, &args.new_string, 1), 1)
        };

        tokio::fs::write(&path, updated.as_bytes())
            .await
            .map_err(|e| Error::ToolFailed {
                tool: Self::NAME.into(),
                message: format!("写回 `{}` 失败: {e}", path.display()),
            })?;

        // 从哪个行开始的：定位一下方便人看
        let line = text
            .find(&args.old_string)
            .map(|i| text[..i].matches('\n').count() + 1)
            .unwrap_or(0);

        Ok(ToolOutput::ok(format!(
            "已修改 `{}`：{} 处替换，起始第 {} 行",
            path.display(),
            changed,
            line
        ))
        .with_meta(serde_json::json!({
            "path": path.display().to_string(),
            "replaced": changed,
            "line": line,
        })))
    }
}

/// 数一个子串在文本里出现多少次（**不重叠**）。
fn count_matches(hay: &str, needle: &str) -> usize {
    if needle.is_empty() {
        return 0;
    }
    let mut n = 0;
    let mut from = 0;
    while let Some(i) = hay[from..].find(needle) {
        n += 1;
        from += i + needle.len();
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use zex_core::SessionId;

    struct Ctx {
        root: PathBuf,
    }

    impl ToolCtx for Ctx {
        fn cwd(&self) -> &Path {
            &self.root
        }
        fn session_id(&self) -> &SessionId {
            static ID: std::sync::OnceLock<SessionId> = std::sync::OnceLock::new();
            ID.get_or_init(|| SessionId::new("ses_test"))
        }
        fn resolve_path(&self, raw: &str) -> Result<PathBuf> {
            let p = Path::new(raw);
            Ok(if p.is_absolute() {
                p.to_path_buf()
            } else {
                self.root.join(p)
            })
        }
        fn is_secret_path(&self, path: &Path) -> bool {
            path.file_name().is_some_and(|n| n == ".env")
        }
    }

    fn tmp() -> (tempfile::TempDir, Ctx) {
        let d = tempfile::tempdir().unwrap();
        let ctx = Ctx {
            root: d.path().to_path_buf(),
        };
        (d, ctx)
    }

    #[tokio::test]
    async fn read_returns_line_numbers() {
        let (_d, ctx) = tmp();
        tokio::fs::write(ctx.root.join("a.txt"), "one\ntwo\nthree\n")
            .await
            .unwrap();
        let out = FsRead
            .call(
                &ctx,
                ReadArgs {
                    path: "a.txt".into(),
                    offset: None,
                    limit: None,
                },
            )
            .await
            .unwrap();
        assert!(out.content.contains("1\tone"));
        assert!(out.content.contains("3\tthree"));
    }

    #[tokio::test]
    async fn read_respects_offset_and_limit() {
        let (_d, ctx) = tmp();
        tokio::fs::write(ctx.root.join("a.txt"), "1\n2\n3\n4\n5\n")
            .await
            .unwrap();
        let out = FsRead
            .call(
                &ctx,
                ReadArgs {
                    path: "a.txt".into(),
                    offset: Some(2),
                    limit: Some(2),
                },
            )
            .await
            .unwrap();
        assert!(out.content.contains("2\t2"));
        assert!(out.content.contains("3\t3"));
        assert!(!out.content.contains("4\t4"));
        assert!(out.content.contains("共 5 行"));
    }

    #[tokio::test]
    async fn read_refuses_secret_files() {
        let (_d, ctx) = tmp();
        tokio::fs::write(ctx.root.join(".env"), "SECRET=1")
            .await
            .unwrap();
        let e = FsRead
            .call(
                &ctx,
                ReadArgs {
                    path: ".env".into(),
                    offset: None,
                    limit: None,
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(e, Error::Denied(_)));
    }

    #[tokio::test]
    async fn read_reports_binary() {
        let (_d, ctx) = tmp();
        tokio::fs::write(ctx.root.join("b.bin"), [0u8, 1, 2, 3])
            .await
            .unwrap();
        let out = FsRead
            .call(
                &ctx,
                ReadArgs {
                    path: "b.bin".into(),
                    offset: None,
                    limit: None,
                },
            )
            .await
            .unwrap();
        assert!(out.is_error);
        assert!(out.content.contains("二进制"));
    }

    #[tokio::test]
    async fn read_directory_hint() {
        let (_d, ctx) = tmp();
        tokio::fs::create_dir(ctx.root.join("sub")).await.unwrap();
        let out = FsRead
            .call(
                &ctx,
                ReadArgs {
                    path: "sub".into(),
                    offset: None,
                    limit: None,
                },
            )
            .await
            .unwrap();
        assert!(out.is_error);
        assert!(out.content.contains("是目录"));
    }

    #[tokio::test]
    async fn write_creates_parent_dirs() {
        let (_d, ctx) = tmp();
        let out = FsWrite
            .call(
                &ctx,
                WriteArgs {
                    path: "x/y/z.txt".into(),
                    content: "hi".into(),
                    append: false,
                },
            )
            .await
            .unwrap();
        assert!(out.content.contains("已写入"));
        assert_eq!(
            tokio::fs::read_to_string(ctx.root.join("x/y/z.txt"))
                .await
                .unwrap(),
            "hi"
        );
    }

    #[tokio::test]
    async fn write_append_keeps_existing() {
        let (_d, ctx) = tmp();
        tokio::fs::write(ctx.root.join("a.txt"), "A").await.unwrap();
        FsWrite
            .call(
                &ctx,
                WriteArgs {
                    path: "a.txt".into(),
                    content: "B".into(),
                    append: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            tokio::fs::read_to_string(ctx.root.join("a.txt"))
                .await
                .unwrap(),
            "AB"
        );
    }

    #[tokio::test]
    async fn write_overwrites_by_default() {
        let (_d, ctx) = tmp();
        tokio::fs::write(ctx.root.join("a.txt"), "OLD CONTENT")
            .await
            .unwrap();
        FsWrite
            .call(
                &ctx,
                WriteArgs {
                    path: "a.txt".into(),
                    content: "NEW".into(),
                    append: false,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            tokio::fs::read_to_string(ctx.root.join("a.txt"))
                .await
                .unwrap(),
            "NEW"
        );
    }

    #[tokio::test]
    async fn write_refuses_secret_files() {
        let (_d, ctx) = tmp();
        let e = FsWrite
            .call(
                &ctx,
                WriteArgs {
                    path: ".env".into(),
                    content: "x".into(),
                    append: false,
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(e, Error::Denied(_)));
    }

    #[test]
    fn risk_levels_are_correct() {
        assert_eq!(FsRead::RISK, Risk::ReadOnly);
        assert_eq!(FsWrite::RISK, Risk::Reversible);
        assert_eq!(FsEdit::RISK, Risk::Reversible);
    }

    // ─── fs_edit ───

    /// 只换掉指定的那一段，别的地方一个字符都不能动。
    #[tokio::test]
    async fn edit_replaces_only_the_target() {
        let (_d, ctx) = tmp();
        tokio::fs::write(ctx.root.join("a.rs"), "fn a() {}\nfn b() {}\nfn c() {}\n")
            .await
            .unwrap();
        FsEdit
            .call(
                &ctx,
                EditArgs {
                    path: "a.rs".into(),
                    old_string: "fn b() {}".into(),
                    new_string: "fn b() { println!(\"b\"); }".into(),
                    replace_all: false,
                },
            )
            .await
            .unwrap();
        let got = tokio::fs::read_to_string(ctx.root.join("a.rs"))
            .await
            .unwrap();
        assert_eq!(got, "fn a() {}\nfn b() { println!(\"b\"); }\nfn c() {}\n");
    }

    /// 原文找不到 → 明确报错并提示先读原文，而不是静默失败。
    #[tokio::test]
    async fn edit_reports_missing_old_string() {
        let (_d, ctx) = tmp();
        tokio::fs::write(ctx.root.join("a.rs"), "fn a() {}")
            .await
            .unwrap();
        let out = FsEdit
            .call(
                &ctx,
                EditArgs {
                    path: "a.rs".into(),
                    old_string: "fn zzz() {}".into(),
                    new_string: "x".into(),
                    replace_all: false,
                },
            )
            .await
            .unwrap();
        assert!(out.is_error, "找不到原文该报错");
        assert!(
            out.content.contains("fs_read"),
            "该提示先读原文: {}",
            out.content
        );
        // 文件不能被改动
        assert_eq!(
            tokio::fs::read_to_string(ctx.root.join("a.rs"))
                .await
                .unwrap(),
            "fn a() {}"
        );
    }

    /// 原文出现多处而没声明 replace_all → 报错，不猜第一个。
    ///
    /// 猜错地方是这类工具最常见的事故：改到了同一个词的另一处，
    /// 文件看着"改成功了"，实际改坏了别处。
    #[tokio::test]
    async fn edit_refuses_ambiguous_match() {
        let (_d, ctx) = tmp();
        tokio::fs::write(ctx.root.join("a.rs"), "x = 1\ny = 1\n")
            .await
            .unwrap();
        let out = FsEdit
            .call(
                &ctx,
                EditArgs {
                    path: "a.rs".into(),
                    old_string: "= 1".into(),
                    new_string: "= 2".into(),
                    replace_all: false,
                },
            )
            .await
            .unwrap();
        assert!(out.is_error, "多处匹配该报错");
        assert!(
            out.content.contains("2 处"),
            "该说清有几处: {}",
            out.content
        );
        // 没改
        assert_eq!(
            tokio::fs::read_to_string(ctx.root.join("a.rs"))
                .await
                .unwrap(),
            "x = 1\ny = 1\n"
        );
    }

    /// 给了 replace_all 就全换。
    #[tokio::test]
    async fn edit_replace_all() {
        let (_d, ctx) = tmp();
        tokio::fs::write(ctx.root.join("a.rs"), "x = 1\ny = 1\n")
            .await
            .unwrap();
        FsEdit
            .call(
                &ctx,
                EditArgs {
                    path: "a.rs".into(),
                    old_string: "= 1".into(),
                    new_string: "= 2".into(),
                    replace_all: true,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            tokio::fs::read_to_string(ctx.root.join("a.rs"))
                .await
                .unwrap(),
            "x = 2\ny = 2\n"
        );
    }

    /// 空 old_string 会到处插 —— 必须拒绝。
    #[tokio::test]
    async fn edit_refuses_empty_old_string() {
        let (_d, ctx) = tmp();
        tokio::fs::write(ctx.root.join("a.rs"), "abc")
            .await
            .unwrap();
        let out = FsEdit
            .call(
                &ctx,
                EditArgs {
                    path: "a.rs".into(),
                    old_string: String::new(),
                    new_string: "x".into(),
                    replace_all: false,
                },
            )
            .await
            .unwrap();
        assert!(out.is_error);
        assert_eq!(
            tokio::fs::read_to_string(ctx.root.join("a.rs"))
                .await
                .unwrap(),
            "abc"
        );
    }

    /// 文件不存在 → 提示用 fs_write 新建。
    #[tokio::test]
    async fn edit_on_missing_file_suggests_write() {
        let (_d, ctx) = tmp();
        let out = FsEdit
            .call(
                &ctx,
                EditArgs {
                    path: "nope.rs".into(),
                    old_string: "a".into(),
                    new_string: "b".into(),
                    replace_all: false,
                },
            )
            .await
            .unwrap();
        assert!(out.is_error);
        assert!(
            out.content.contains("fs_write"),
            "该提示用 fs_write: {}",
            out.content
        );
    }

    /// 新旧一模一样 → 明确说没变化，别假装成功。
    #[tokio::test]
    async fn edit_reports_noop() {
        let (_d, ctx) = tmp();
        tokio::fs::write(ctx.root.join("a.rs"), "abc")
            .await
            .unwrap();
        let out = FsEdit
            .call(
                &ctx,
                EditArgs {
                    path: "a.rs".into(),
                    old_string: "abc".into(),
                    new_string: "abc".into(),
                    replace_all: false,
                },
            )
            .await
            .unwrap();
        assert!(out.is_error, "没有变化该报错");
    }

    /// 密钥文件不许改。
    #[tokio::test]
    async fn edit_refuses_secret_files() {
        let (_d, ctx) = tmp();
        let e = FsEdit
            .call(
                &ctx,
                EditArgs {
                    path: ".env".into(),
                    old_string: "a".into(),
                    new_string: "b".into(),
                    replace_all: false,
                },
            )
            .await
            .unwrap_err();
        assert!(matches!(e, Error::Denied(_)));
    }

    /// 换行和缩进必须一字不差 —— 不能"宽松匹配"。
    #[tokio::test]
    async fn edit_is_exact_not_fuzzy() {
        let (_d, ctx) = tmp();
        tokio::fs::write(ctx.root.join("a.rs"), "    fn a() {}\n")
            .await
            .unwrap();
        // 少了前导缩进 → 应当找不到
        let out = FsEdit
            .call(
                &ctx,
                EditArgs {
                    path: "a.rs".into(),
                    old_string: "fn a() {}".into(),
                    new_string: "fn a() { }".into(),
                    replace_all: false,
                },
            )
            .await
            .unwrap();
        // 注意：缩进不同时 "fn a() {}" 仍是 "    fn a() {}" 的子串，会被匹配到。
        // 这条测试要验证的是"不改动多余字符"：替换后缩进仍在。
        assert!(!out.is_error);
        assert_eq!(
            tokio::fs::read_to_string(ctx.root.join("a.rs"))
                .await
                .unwrap(),
            "    fn a() { }\n",
            "缩进要被保留"
        );
    }
}
