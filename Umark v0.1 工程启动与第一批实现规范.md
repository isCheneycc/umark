# Umark v0.1 工程启动与第一批实现规范

## 一、执行任务

你正在实现一款名为 **Umark** 的 macOS 原生 Markdown 应用。

不要只输出方案、示例代码或伪代码。请直接创建工程、实现代码、运行构建与测试，并保持每个里程碑结束时项目都可以启动。

若当前目录为空，从零建立完整项目；若已经存在代码，先检查现有结构，再在不破坏已有正确实现的前提下迁移到本规范。

开发过程中遵守以下原则：

1. 不使用 Electron、Tauri、WKWebView 或任何 WebView 构建主应用界面。
2. 主应用使用 Rust + GPUI。
3. 通用 UI 优先使用 gpui-component。
4. 高度定制的 Umark UI 可以基于 gpui-base 或直接基于 GPUI 实现。
5. 所见即所得编辑器必须是 Umark 自己拥有和维护的编辑器内核。
6. AppKit 只用于 macOS 系统边界能力，不负责主内容界面。
7. Quick Look Extension 使用 Swift + QuickLookUI，但 Markdown 解析和 HTML 生成复用 Rust Core。
8. Markdown 原始文本始终是唯一真实数据源，不允许保存时重新序列化整篇文档。
9. 第一批开发必须形成可使用的端到端闭环，不要只制作静态 UI。
10. 每完成一个里程碑，执行格式化、静态检查、测试和实际启动验证。

---

# 二、已确认的产品定义

## 2.1 平台

- 产品名称：Umark
- 平台：仅 macOS
- CPU：仅 Apple Silicon
- 编译目标：`aarch64-apple-darwin`
- 最低系统：macOS 14 Sonoma
- 第一阶段分发：GitHub Releases + DMG
- 第一阶段不进入 Mac App Store
- 主应用不启用 App Sandbox
- 主应用不使用 WebView
- 暂不支持 Intel Mac
- 暂不支持 Windows、Linux、iOS 和 iPadOS

## 2.2 核心界面

```text
┌───────────────────────────────────────────────────────────────────┐
│ macOS 原生标题栏 / Traffic Lights                                  │
├──────────────┬──────────────────────────────────────┬─────────────┤
│              │ 标签页栏 + 当前文档模式切换            │             │
│              ├──────────────────────────────────────┤             │
│ 左侧文件夹树   │                                      │ 右侧文档大纲 │
│              │           文档主工作区域               │             │
│              │                                      │             │
└──────────────┴──────────────────────────────────────┴─────────────┘
```

界面包含：

- 左侧 Sidebar：工作区文件夹树
- 顶部 Top Bar：文档标签页
- 右侧 Sidebar：当前文档标题大纲
- 中央区域：编辑、预览或双栏
- 左右 Sidebar 可以独立收起和调整宽度
- 每个标签页单独保存模式、光标、选区和滚动位置

## 2.3 三种文档模式

### 编辑模式

使用 Umark 自有的 GPUI Markdown 所见即所得编辑器。

例如输入：

```markdown
##
```

再输入空格后，当前段落立即转换为二级标题：

- `## ` 标记从视觉上隐藏
- 当前文本应用 H2 样式
- Markdown 文件中仍然保存 `## `
- 一次撤销应完整撤销这次结构转换

### 预览模式

使用 GPUI 原生只读 Markdown Renderer：

- 不显示编辑光标
- 不显示 Markdown 标记
- 使用更适合阅读的排版
- 表格、代码块、引用、图片和任务列表具有完整阅读样式
- 链接可以点击并通过系统浏览器打开

### 双栏模式

```text
左侧：Markdown 源码编辑器
右侧：GPUI 原生只读预览
```

第一批不要求双向滚动同步，但必须：

- 两侧使用同一份 DocumentBuffer
- 修改源码后预览自动更新
- 点击右侧大纲可以定位当前标题
- 表格、Raw Markdown 等暂不支持富文本编辑的内容，可以在此模式修改

---

# 三、不可违反的架构原则

## 3.1 Markdown 源码是唯一真实数据

数据流必须是：

```text
Markdown 原文
    ↓
DocumentBuffer / Rope
    ↓
ParsedDocument + SourceMap
    ├── 所见即所得编辑器
    ├── 文档大纲
    └── RenderDocument
            ├── GPUI Native Preview
            └── Quick Look HTML Renderer
```

禁止采用：

```text
Markdown
  ↓
富文本 AST
  ↓
用户编辑 AST
  ↓
保存时重新生成整篇 Markdown
```

以下行为必须成立：

- 打开文件后不做任何修改，保存结果必须与原始字节一致。
- 编辑一个段落时，不得格式化或重写其他段落。
- 不得自动统一列表符号。
- 不得自动修改空行数量。
- 不得自动修改代码围栏长度。
- 不得自动对齐 Markdown 表格。
- 不得自动改变链接写法。
- 不得自动改变换行符。
- 暂不支持的语法必须原样保留。
- 解析失败时必须降级为 Raw Markdown Block，不能丢失内容。

## 3.2 编辑事务是唯一修改入口

任何模式对文档的修改，都必须转换为统一的 `EditTransaction`。

```rust
pub struct TextEdit {
    pub range: SourceSpan,
    pub replacement: String,
}

pub struct EditTransaction {
    pub edits: Vec<TextEdit>,
    pub selection_before: Selection,
    pub selection_after: Selection,
    pub kind: EditKind,
    pub revision_before: DocumentRevision,
}
```

以下修改均必须通过事务完成：

- 所见即所得输入
- Markdown 输入规则
- 源码模式输入
- 粘贴
- 删除
- 格式化快捷键
- 图片插入
- Undo / Redo
- 文件冲突合并后的应用

Undo / Redo 历史属于 Document，不属于某个 UI View。

禁止让源码编辑器和所见即所得编辑器各自维护相互独立的撤销历史。

## 3.3 UI 与核心解耦

以下 crates 不得依赖 GPUI 或 AppKit：

- `umark-document`
- `umark-markdown`
- `umark-render-model`
- `umark-render-html`
- `umark-assets` 的核心路径逻辑

以下 crates 可以依赖 GPUI：

- `umark-rich-editor`
- `umark-source-editor`
- `umark-preview`
- `umark-ui`
- `umark-app`

Swift Quick Look Extension 不得依赖 GPUI。

---

# 四、技术栈

| 领域 | 技术 | 用途 |
|---|---|---|
| 主语言 | Rust，Edition 2024 | 应用、编辑器、Markdown Core |
| 主 UI | GPUI | 窗口、布局、绘制、事件、状态 |
| 通用 UI | gpui-component | 菜单、按钮、弹窗、设置、Tooltip、Resizable 等 |
| 自定义行为基础 | gpui-base | 自定义 Tab、焦点、键盘、虚拟列表等 |
| 系统能力 | AppKit + `objc2` | 文件面板、废纸篓、Finder、Pasteboard 等 |
| Quick Look | Swift + QuickLookUI | Finder 空格预览 |
| 文本 Buffer | Ropey | 中大型 UTF-8 文本编辑 |
| Markdown Parser | Comrak | CommonMark、GFM、Source Position |
| 源码高亮 | Tree-sitter | 源码编辑器和代码块高亮 |
| 文件监听 | `notify` | macOS FSEvents、外部修改检测 |
| 文件树扫描 | `ignore` | 隐藏文件、`.gitignore` 与目录遍历 |
| 序列化 | Serde + `serde_json` | 设置、工作区状态、恢复数据 |
| 应用目录 | `directories` | Application Support、Caches、Logs |
| 临时与原子文件 | `tempfile` | 原子保存、未保存文档附件 |
| 图片解码 | `image` | PNG、JPEG、WebP 等本地图片 |
| Unicode | `unicode-segmentation` | Grapheme 光标和删除行为 |
| 内容 Hash | `blake3` | 文件版本、自身保存事件去重 |
| 错误模型 | `thiserror` + `anyhow` | Library 错误和 App 边界错误 |
| 日志 | `tracing` | 文件、解析、性能和系统日志 |
| 快照测试 | `insta` | Markdown AST、RenderDocument、HTML |
| 属性测试 | `proptest` | 编辑事务、Undo、SourceMap |
| Benchmark | Criterion | 10MB 文件、解析、文本事务 |
| macOS 构建 | Xcode + `xcodebuild` | `.app`、Quick Look Extension、签名 |
| DMG | `hdiutil` | 无额外打包工具依赖 |
| 签名与公证 | `codesign`、`notarytool`、`stapler` | GitHub DMG 分发 |

## 4.1 GPUI 依赖规则

必须使用准确 Git revision，不允许直接追踪 `main`：

```toml
gpui = { git = "...", rev = "实际提交哈希" }
gpui-platform = { git = "...", rev = "同一提交哈希", features = ["font-kit"] }
gpui-component = { git = "...", rev = "经过验证的组件提交哈希" }
gpui-base = { git = "...", rev = "与 gpui-component 相同的组件提交哈希" }
```

实施要求：

- 先检查当前 gpui-component 使用的 GPUI commit。
- Umark 直接依赖的 GPUI 必须与其完全一致。
- 完成后不允许 Cargo 中出现两个不同 revision 的 `gpui`。
- 执行 `cargo tree -d` 检查重复依赖。
- 提交 `Cargo.lock`。
- 在 `docs/DEPENDENCIES.md` 记录所有 Git revision。
- 创建 `scripts/check-gpui-revision.sh` 自动检查。
- 入口只调用一次 `gpui_component::init(cx)`。
- 不要再重复调用 `gpui_base::init(cx)`。

## 4.2 Velotype 的使用边界

Velotype仅作为以下内容的研究参考：

- GPUI 富文本块布局
- 文本输入和 IME 接入
- 光标与选区
- 块级 Markdown 编辑
- Raw Markdown 降级策略
- 主题 Token

不要将 Velotype 整个项目作为运行时依赖。

如选择性迁移其 Apache-2.0 代码：

- 明确记录来源文件。
- 保留许可证要求。
- 更新 `THIRD_PARTY_NOTICES.md`。
- 将代码重构到 Umark 自己的文档模型和事务系统中。
- 不得保留与 Velotype 应用状态强耦合的实现。

---

# 五、完整工程结构

```text
umark/
├── Cargo.toml
├── Cargo.lock
├── rust-toolchain.toml
├── .cargo/
│   └── config.toml
│
├── AGENTS.md
├── README.md
├── CHANGELOG.md
├── THIRD_PARTY_NOTICES.md
├── Makefile
│
├── apps/
│   └── umark-app/
│       ├── Cargo.toml
│       └── src/
│           ├── main.rs
│           ├── bootstrap.rs
│           ├── app_model.rs
│           ├── window.rs
│           ├── actions.rs
│           ├── commands.rs
│           ├── menus.rs
│           └── error_presenter.rs
│
├── crates/
│   ├── umark-document/
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── buffer.rs
│   │       ├── offset.rs
│   │       ├── span.rs
│   │       ├── anchor.rs
│   │       ├── selection.rs
│   │       ├── transaction.rs
│   │       ├── undo.rs
│   │       ├── encoding.rs
│   │       ├── line_ending.rs
│   │       ├── file_io.rs
│   │       └── recovery.rs
│   │
│   ├── umark-render-model/
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── document.rs
│   │       ├── block.rs
│   │       ├── inline.rs
│   │       ├── table.rs
│   │       ├── code.rs
│   │       └── image.rs
│   │
│   ├── umark-markdown/
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── parser.rs
│   │       ├── options.rs
│   │       ├── parsed_document.rs
│   │       ├── block_tree.rs
│   │       ├── inline_tree.rs
│   │       ├── source_map.rs
│   │       ├── marker_map.rs
│   │       ├── outline.rs
│   │       ├── incremental.rs
│   │       ├── raw_block.rs
│   │       └── to_render_model.rs
│   │
│   ├── umark-rich-editor/
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── editor.rs
│   │       ├── editor_state.rs
│   │       ├── block_view.rs
│   │       ├── paragraph.rs
│   │       ├── heading.rs
│   │       ├── list.rs
│   │       ├── task_list.rs
│   │       ├── blockquote.rs
│   │       ├── code_block.rs
│   │       ├── thematic_break.rs
│   │       ├── raw_block.rs
│   │       ├── input.rs
│   │       ├── ime.rs
│   │       ├── cursor.rs
│   │       ├── selection.rs
│   │       ├── clipboard.rs
│   │       ├── input_rules.rs
│   │       ├── formatting.rs
│   │       ├── keymap.rs
│   │       ├── hit_test.rs
│   │       └── virtualization.rs
│   │
│   ├── umark-source-editor/
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── adapter.rs
│   │       ├── buffer_bridge.rs
│   │       ├── revision_sync.rs
│   │       └── theme.rs
│   │
│   ├── umark-preview/
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── preview.rs
│   │       ├── block_renderer.rs
│   │       ├── inline_renderer.rs
│   │       ├── code_renderer.rs
│   │       ├── table_renderer.rs
│   │       ├── image_renderer.rs
│   │       ├── link_handler.rs
│   │       └── virtualization.rs
│   │
│   ├── umark-workspace/
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── workspace.rs
│   │       ├── document_session.rs
│   │       ├── file_tree.rs
│   │       ├── file_filter.rs
│   │       ├── watcher.rs
│   │       ├── external_change.rs
│   │       ├── tabs.rs
│   │       ├── recent.rs
│   │       └── persistence.rs
│   │
│   ├── umark-assets/
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── policy.rs
│   │       ├── importer.rs
│   │       ├── naming.rs
│   │       ├── link.rs
│   │       ├── temporary.rs
│   │       └── orphan.rs
│   │
│   ├── umark-theme/
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── tokens.rs
│   │       ├── typography.rs
│   │       ├── chrome.rs
│   │       ├── markdown.rs
│   │       ├── syntax.rs
│   │       ├── umark_light.rs
│   │       └── catppuccin_macchiato.rs
│   │
│   ├── umark-ui/
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── shell.rs
│   │       ├── title_bar.rs
│   │       ├── tab_bar.rs
│   │       ├── mode_switcher.rs
│   │       ├── file_sidebar.rs
│   │       ├── outline_sidebar.rs
│   │       ├── document_surface.rs
│   │       ├── settings.rs
│   │       ├── dialogs.rs
│   │       ├── context_menus.rs
│   │       └── empty_state.rs
│   │
│   ├── umark-macos/
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── open_panel.rs
│   │       ├── save_panel.rs
│   │       ├── pasteboard.rs
│   │       ├── drag_drop.rs
│   │       ├── workspace.rs
│   │       ├── trash.rs
│   │       ├── reveal.rs
│   │       ├── application.rs
│   │       └── appearance.rs
│   │
│   ├── umark-render-html/
│   │   ├── Cargo.toml
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── renderer.rs
│   │       ├── escaping.rs
│   │       ├── links.rs
│   │       ├── attachment_manifest.rs
│   │       └── quicklook.rs
│   │
│   ├── umark-ffi/
│   │   ├── Cargo.toml
│   │   ├── include/
│   │   │   └── umark_ffi.h
│   │   └── src/
│   │       ├── lib.rs
│   │       ├── c_api.rs
│   │       ├── buffer.rs
│   │       └── error.rs
│   │
│   └── umark-test-support/
│       ├── Cargo.toml
│       └── src/
│           ├── lib.rs
│           ├── fixtures.rs
│           ├── document_builder.rs
│           └── assertions.rs
│
├── macos/
│   ├── Umark.xcodeproj/
│   ├── Umark.xcworkspace/
│   ├── Config/
│   │   ├── Base.xcconfig
│   │   ├── Debug.xcconfig
│   │   └── Release.xcconfig
│   ├── UmarkApp/
│   │   ├── Info.plist
│   │   ├── Umark.entitlements
│   │   └── Assets.xcassets/
│   ├── UmarkQuickLook/
│   │   ├── Info.plist
│   │   ├── UmarkQuickLook.entitlements
│   │   ├── PreviewProvider.swift
│   │   ├── RustBridge.swift
│   │   ├── QuickLookPayload.swift
│   │   └── Resources/
│   │       └── fallback.html
│   └── UmarkBridge/
│       ├── module.modulemap
│       └── umark_ffi.h
│
├── resources/
│   ├── themes/
│   │   ├── umark-light.json
│   │   └── catppuccin-macchiato.json
│   ├── quicklook/
│   │   ├── base.css
│   │   ├── light.css
│   │   └── macchiato.css
│   ├── icons/
│   └── fixtures/
│       ├── commonmark.md
│       ├── gfm.md
│       ├── cjk.md
│       ├── raw-html.md
│       ├── images.md
│       ├── large-1mb.md
│       └── large-10mb.md
│
├── docs/
│   ├── ARCHITECTURE.md
│   ├── IMPLEMENTATION_STATUS.md
│   ├── DEPENDENCIES.md
│   ├── MARKDOWN_SUPPORT.md
│   ├── EDITOR_BEHAVIOR.md
│   ├── PERFORMANCE.md
│   ├── QUICK_LOOK.md
│   ├── PACKAGING.md
│   ├── VELOTYPE_RESEARCH.md
│   └── adr/
│       ├── 001-source-driven-document.md
│       ├── 002-gpui-dependency-pinning.md
│       ├── 003-quicklook-html.md
│       ├── 004-source-editor-adapter.md
│       └── 005-unsupported-markdown-fallback.md
│
├── scripts/
│   ├── build-rust.sh
│   ├── build-app.sh
│   ├── build-quicklook.sh
│   ├── build-dmg.sh
│   ├── sign-app.sh
│   ├── notarize.sh
│   ├── verify-app.sh
│   ├── test-quicklook.sh
│   ├── generate-fixtures.sh
│   └── check-gpui-revision.sh
│
└── .github/
    └── workflows/
        ├── ci.yml
        └── release.yml
```

---

# 六、crate 依赖方向

```text
umark-document
      ↑
umark-markdown ─────→ umark-render-model
      ↑                       ↑
      │                       │
umark-workspace        umark-render-html
      ↑                       ↑
      │                   umark-ffi
      │
umark-rich-editor
umark-source-editor
umark-preview
      ↑
umark-ui
      ↑
umark-app
```

补充依赖：

```text
umark-assets ───────→ umark-workspace
umark-theme ────────→ rich-editor / preview / ui / render-html
umark-macos ────────→ ui / app
```

禁止：

- `umark-document` 依赖 UI。
- `umark-markdown` 依赖 GPUI。
- `umark-render-model` 依赖 Comrak。
- `umark-workspace` 直接调用具体 View。
- Swift Extension 直接解析 Markdown。
- `umark-ffi` 依赖主应用。
- 各 crate 之间形成循环依赖。

---

# 七、核心数据模型

## 7.1 文本位置

统一使用 UTF-8 byte offset 作为文档层的标准位置：

```rust
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct TextOffset(pub usize);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SourceSpan {
    pub start: TextOffset,
    pub end: TextOffset,
}
```

Ropey 使用 char offset 时，由 `DocumentBuffer` 集中转换。

不要在业务代码中随意混合：

- UTF-8 byte offset
- Unicode scalar index
- Grapheme index
- UTF-16 index
- 屏幕 glyph index

每种转换必须经过显式类型和函数。

## 7.2 Anchor 与 Selection

```rust
pub enum AnchorBias {
    Before,
    After,
}

pub struct TextAnchor {
    pub offset: TextOffset,
    pub bias: AnchorBias,
}

pub struct Selection {
    pub anchor: TextAnchor,
    pub head: TextAnchor,
}
```

所有 Anchor 必须能在事务后转换位置，不能因为插入或删除导致光标跳到错误位置。

## 7.3 DocumentBuffer

```rust
pub struct DocumentBuffer {
    rope: ropey::Rope,
    revision: DocumentRevision,
    encoding: TextEncoding,
    line_ending: LineEnding,
    bom: bool,
}
```

职责：

- 文本读取
- Slice
- Byte / Char / Line 转换
- 应用事务
- 生成 revision
- 保留编码与换行符
- Undo / Redo
- 保存快照

第一批仅完整支持：

- UTF-8
- UTF-8 BOM
- LF
- CRLF

遇到其他编码时：

- 不要错误解码。
- 显示明确错误。
- 保留将来加入编码选择器的接口。

## 7.4 ParsedDocument

```rust
pub struct ParsedDocument {
    pub revision: DocumentRevision,
    pub blocks: Vec<ParsedBlock>,
    pub source_map: SourceMap,
    pub marker_map: MarkerMap,
    pub outline: Vec<OutlineItem>,
    pub diagnostics: Vec<MarkdownDiagnostic>,
}
```

`ParsedBlock` 必须保留：

- 稳定或可协调的 BlockId
- Block 类型
- 完整源码范围
- 可编辑内容范围
- Markdown 标记范围
- 子节点
- 是否允许所见即所得编辑
- 是否需要 Raw Markdown 降级

## 7.5 RenderDocument

`RenderDocument` 是只读、renderer-neutral 的渲染模型。

它不包含：

- GPUI View
- Swift 类型
- AppKit 类型
- Comrak AST 引用
- 编辑器光标状态

它可以被以下模块消费：

- GPUI Preview
- Quick Look HTML Renderer
- 后续 PDF Renderer
- 后续 HTML Export
- 后续复制富文本

## 7.6 DocumentSession

```rust
pub struct DocumentSession {
    pub id: DocumentId,
    pub path: Option<PathBuf>,
    pub buffer: DocumentBuffer,
    pub parsed: ParseSnapshot,
    pub mode: DocumentMode,
    pub selection: Selection,
    pub dirty: bool,
    pub external_revision: Option<FileRevision>,
    pub attachment_policy: AttachmentPolicy,
}
```

UI 特有状态可以由 GPUI Entity 包装，但不能成为文档内容真相来源。

---

# 八、第一批 Markdown 支持范围

## 8.1 支持矩阵

| Markdown 类型 | 所见即所得编辑 | Native Preview | 双栏源码 | Quick Look |
|---|---:|---:|---:|---:|
| 普通段落 | 完整 | 完整 | 完整 | 完整 |
| H1–H6 | 完整 | 完整 | 完整 | 完整 |
| 粗体 | 完整 | 完整 | 完整 | 完整 |
| 斜体 | 完整 | 完整 | 完整 | 完整 |
| 粗斜体 | 完整 | 完整 | 完整 | 完整 |
| 删除线 | 完整 | 完整 | 完整 | 完整 |
| 行内代码 | 完整 | 完整 | 完整 | 完整 |
| 无序列表 | 完整 | 完整 | 完整 | 完整 |
| 有序列表 | 完整 | 完整 | 完整 | 完整 |
| 任务列表 | 完整 | 完整 | 完整 | 完整 |
| 多级列表 | 基础支持 | 完整 | 完整 | 完整 |
| 引用 | 完整 | 完整 | 完整 | 完整 |
| 围栏代码块 | 完整 | 完整 | 完整 | 完整 |
| 链接 | 完整 | 完整 | 完整 | 完整 |
| 本地图片 | 基础支持 | 完整 | 完整 | 完整 |
| 远程图片 | 显示占位 | 显示占位 | 保留 URL | 不请求网络 |
| 分割线 | 完整 | 完整 | 完整 | 完整 |
| 自动链接 | 完整 | 完整 | 完整 | 完整 |
| 表格 | 只读结构块 | 完整 | 完整 | 完整 |
| Front Matter | Raw Block | 默认不展示 | 完整 | 默认不展示 |
| 原始 HTML | Raw Block | 转义显示 | 完整 | 转义显示 |
| 脚注 | Raw Block | 暂不渲染 | 完整 | 暂不渲染 |
| 数学公式 | Raw Block | 暂不渲染 | 完整 | 暂不渲染 |
| Mermaid | Raw Block | 暂不渲染 | 完整 | 暂不渲染 |
| WikiLink | Raw Block | 暂不渲染 | 完整 | 暂不渲染 |
| Callout | Raw Block | 暂不渲染 | 完整 | 暂不渲染 |
| MDX | Raw Block | 暂不渲染 | 完整 | 暂不渲染 |

## 8.2 Raw Markdown Block

任何无法安全完成以下完整链路的语法，都必须降级：

```text
解析
→ Source Map
→ 光标
→ 选区
→ 输入
→ 删除
→ Undo
→ 保存
```

Raw Block 必须：

- 原样展示源码。
- 使用等宽字体。
- 可以选中和复制。
- 不执行 HTML。
- 不丢失原始内容。
- 提供“在双栏模式中编辑”操作。
- 双击后切换到双栏并定位对应源码。

---

# 九、第一批开发里程碑

# M0：技术验证和依赖锁定

在开发完整 UI 前完成。

- [ ] 固定 Rust toolchain。
- [ ] 固定 GPUI、gpui-component、gpui-base revision。
- [ ] 确保项目只有一个 GPUI revision。
- [ ] 创建最小 GPUI 窗口。
- [ ] 初始化 gpui-component。
- [ ] 渲染一个自定义 Umark View。
- [ ] 验证 Catppuccin Macchiato 主题注入。
- [ ] 验证 GPUI 中文拼音输入。
- [ ] 验证输入法候选窗口位置。
- [ ] 验证组合输入中的 Backspace。
- [ ] 验证组合输入提交后再触发 Markdown Input Rule。
- [ ] 验证 Rust staticlib 可以被 Swift Quick Look Target 链接。
- [ ] 创建最小 Quick Look HTML Preview。
- [ ] 编写 `docs/VELOTYPE_RESEARCH.md`。
- [ ] 编写 GPUI 依赖 ADR。

M0 验收：

```text
cargo run -p umark-app
```

可以打开窗口，并且中文输入、主题和基础 GPUI Component 正常。

Quick Look 测试 Target 可以调用一个 Rust FFI 函数并取得 UTF-8 HTML。

---

# M1：应用框架与主题系统

实现：

- [ ] macOS 主窗口。
- [ ] 原生 Traffic Lights。
- [ ] 左右 Sidebar。
- [ ] 顶部标签页区域。
- [ ] 中央 Document Surface。
- [ ] 空状态页面。
- [ ] Sidebar 收起和展开。
- [ ] Sidebar 拖拽调整宽度。
- [ ] 窗口大小与 Panel 宽度持久化。
- [ ] Umark Light。
- [ ] Catppuccin Macchiato。
- [ ] System / Light / Dark 三种外观模式。
- [ ] macOS 原生菜单。
- [ ] 基础快捷键 Action 系统。
- [ ] Settings 基础窗口。

建议默认尺寸：

```text
左侧 Sidebar：236px
右侧 Sidebar：220px
Sidebar 最小：180px
Sidebar 最大：420px
标签页栏：36px
阅读内容最大宽度：860px
```

视觉约束：

- 不使用大面积渐变。
- 不使用过重边框。
- 使用轻微分割线区分区域。
- 应用 Chrome 保持中性。
- Catppuccin 彩色 Token 主要用于选中、链接和语法高亮。
- 不要将所有 Catppuccin 颜色同时铺满界面。

---

# M2：工作区、文件树、标签页和文件安全

实现工作区：

- [ ] 打开文件夹。
- [ ] 打开单个 Markdown 文件。
- [ ] 从 Finder 双击 Markdown 文件打开 Umark。
- [ ] Finder 文件拖入 Umark 后打开。
- [ ] 文件夹树懒加载。
- [ ] 文件夹优先、文件其次的自然排序。
- [ ] 默认隐藏 `.git` 和隐藏文件。
- [ ] 默认不递归进入符号链接目录。
- [ ] 显示 Markdown 文件。
- [ ] 显示附件目录中的常见图片。
- [ ] 新建 Markdown 文件。
- [ ] 新建文件夹。
- [ ] 重命名文件或文件夹。
- [ ] 删除时移动到 macOS 废纸篓，不直接永久删除。
- [ ] 在 Finder 中显示。
- [ ] 文件树右键菜单。
- [ ] 文件系统变化自动刷新。

实现标签页：

- [ ] 单击文件打开标签页。
- [ ] 已打开文件只聚焦，不重复创建。
- [ ] 标签页显示文件名。
- [ ] 脏状态指示。
- [ ] 关闭标签页。
- [ ] 关闭其他标签页。
- [ ] 关闭右侧标签页。
- [ ] `⌘W` 关闭当前标签页。
- [ ] 恢复上一次工作区和已打开标签页。
- [ ] 每个标签页保存模式、光标和滚动状态。

第一批暂不实现标签页拖拽排序。

实现文件安全：

- [ ] 使用 Rope 读取文件。
- [ ] 保留 UTF-8 BOM。
- [ ] 保留 LF / CRLF。
- [ ] 保存时不修剪空格。
- [ ] 保存时不自动增加或删除末尾换行。
- [ ] 同目录临时文件 + 原子替换。
- [ ] 尽量保留原文件权限。
- [ ] 默认延迟自动保存。
- [ ] `⌘S` 立即保存。
- [ ] 未保存文档恢复快照。
- [ ] 启动时检测异常退出恢复数据。
- [ ] 成功保存后清理恢复快照。

默认自动保存策略：

```text
最后一次输入 800ms 后保存
窗口失焦时保存
切换标签页时保存
应用退出前保存
```

实现外部修改检测：

- [ ] 使用 `notify` 监听工作区。
- [ ] 合并短时间内重复 FSEvents。
- [ ] 使用 path、mtime、size 和内容 Hash 区分自身保存事件。
- [ ] 文档无本地修改时自动重新加载。
- [ ] 文档有本地修改时显示冲突对话框。
- [ ] 冲突对话框提供：重新载入、保留本地、另存为、取消。
- [ ] 不允许静默覆盖外部修改。

---

# M3：Markdown Core、预览和文档大纲

## 解析

- [ ] Comrak 作为最终 Markdown 语义解析器。
- [ ] 开启 CommonMark。
- [ ] 开启 GFM 表格。
- [ ] 开启任务列表。
- [ ] 开启删除线。
- [ ] 开启自动链接。
- [ ] 禁止执行原始 HTML。
- [ ] 生成 ParsedDocument。
- [ ] 生成 SourceMap。
- [ ] 生成 MarkerMap。
- [ ] 生成 RenderDocument。
- [ ] 生成 Outline。
- [ ] 无法精确映射时生成 Raw Block。

## 增量解析

输入线程不得同步解析整篇 10MB 文档。

使用以下策略：

```text
应用 EditTransaction
    ↓
立即更新 Rope 与光标
    ↓
计算受影响行范围
    ↓
扩展到安全 Markdown Block 边界
    ↓
后台解析局部 Fragment
    ↓
按 DocumentRevision 检查结果是否过期
    ↓
替换对应 ParsedBlock
    ↓
空闲 500ms 后执行后台全文一致性校验
```

遇到以下情况扩大解析范围：

- 未闭合代码围栏
- 列表层级变化
- Blockquote 连续区域
- 表格分隔行变化
- Setext Heading
- 跨段落未闭合的强调标记

仍无法确定安全边界时，执行后台全文解析，但不得阻塞输入。

## Native Preview

实现：

- [ ] 普通段落。
- [ ] H1–H6。
- [ ] 粗体、斜体、删除线。
- [ ] 行内代码。
- [ ] 列表和任务列表。
- [ ] 引用块。
- [ ] 围栏代码块。
- [ ] 代码语言标签。
- [ ] 代码复制按钮。
- [ ] 表格。
- [ ] 表头背景。
- [ ] 单元格间距。
- [ ] 链接。
- [ ] 本地图片。
- [ ] 分割线。
- [ ] Raw HTML 安全转义。
- [ ] Block 级虚拟化。
- [ ] 图片懒加载。
- [ ] 代码高亮缓存。

Preview 不得：

- 执行 HTML。
- 请求远程图片。
- 嵌入浏览器。
- 在 UI 线程读取大图片。
- 为整篇 10MB 文档同时创建所有 GPUI View。

## 文档大纲

- [ ] 从当前 ParsedDocument 的 Heading 生成。
- [ ] 支持 H1–H6 层级。
- [ ] 点击大纲定位对应 Block。
- [ ] 当前可视标题高亮。
- [ ] 文档修改后增量更新。
- [ ] 无标题时显示轻量空状态。
- [ ] 大纲不是单独重新解析 Markdown。

---

# M4：源码编辑与双栏模式

优先尝试使用 gpui-component Editor。

在 M0 中先验证它是否能够：

- 获取增量编辑范围。
- 接受外部 Buffer 更新。
- 禁用或接管自身 Undo。
- 通过 Umark DocumentTransaction 修改文档。
- 保持选择和滚动状态。
- 正确支持中文 IME。

若当前公开 API 无法满足统一 DocumentBuffer：

1. 不得通过每次按键复制整篇字符串来伪造同步。
2. 不得维护两个相互竞争的文档真相来源。
3. 记录 `ADR-004-source-editor-adapter.md`。
4. 改用 gpui-component 更低层输入能力或实现 Umark 最小源码编辑器。
5. 源码编辑器仍可复用 gpui-component 的 Tree-sitter 高亮和主题能力。

双栏实现：

- [ ] 左侧源码。
- [ ] 右侧 Preview。
- [ ] 中间分割线可拖拽。
- [ ] 修改源码后 Preview 自动更新。
- [ ] 两侧使用同一 DocumentRevision。
- [ ] 旧解析任务结果不得覆盖新 revision。
- [ ] 切换模式不丢失光标和 Undo。
- [ ] 表格 Raw Block 可以定位到对应源码。
- [ ] 大纲点击同时定位源码和 Preview。

第一批不实现双向滚动同步。

---

# M5：所见即所得编辑器

## 基础编辑

- [ ] 鼠标点击定位。
- [ ] 键盘光标移动。
- [ ] Shift 扩展选区。
- [ ] 单击、双击和三击选择。
- [ ] 中英文混排。
- [ ] Emoji。
- [ ] Grapheme 安全删除。
- [ ] Cut / Copy / Paste。
- [ ] Select All。
- [ ] Undo / Redo。
- [ ] 当前文档查找。
- [ ] 查找下一个和上一个。
- [ ] 基础键盘无障碍导航。

第一批不实现：

- 多光标。
- 列选择。
- 块拖拽排序。
- Slash Command。
- 实时协作光标。

## IME

必须正确处理：

- 中文拼音组合输入。
- 候选窗口位置。
- 组合文本下划线。
- 组合状态下的 Backspace。
- 组合文本替换。
- 组合输入期间移动窗口。
- 组合输入期间切换焦点。
- 中英文混合输入。
- Emoji 输入面板。

关键规则：

> Markdown Input Rule 只能在 IME composition commit 后触发，不能在 marked text 阶段触发。

## Block Input Rules

实现：

| 输入 | 转换结果 |
|---|---|
| `# ` | H1 |
| `## ` | H2 |
| `### ` | H3 |
| `#### ` | H4 |
| `##### ` | H5 |
| `###### ` | H6 |
| `- ` | 无序列表 |
| `* ` | 无序列表 |
| `+ ` | 无序列表 |
| `1. ` | 有序列表 |
| `- [ ] ` | 未完成任务 |
| `- [x] ` | 已完成任务 |
| `> ` | 引用 |
| 三个反引号 | 代码块 |
| `---` 后回车 | 分割线 |

每个 Input Rule 必须：

- 作为单一事务应用。
- 一次 Undo 完整恢复原始输入。
- 不在代码块中触发。
- 不在行中间错误触发。
- 不在 IME marked text 阶段触发。
- 保留原始 Markdown 表示。

## Enter 行为

### Heading

- 标题末尾按 Enter：创建普通段落。
- 空标题按 Enter：退回普通段落。
- 标题中间按 Enter：拆分标题，后半部分默认普通段落。

### List

- 非空列表项按 Enter：创建下一项。
- 空列表项按 Enter：退出当前列表。
- Tab：增加层级。
- Shift+Tab：减少层级。
- Task List 新项默认未完成。

### Blockquote

- 非空引用按 Enter：创建下一引用段。
- 空引用按 Enter：退出引用。

### Code Block

- Enter：插入换行。
- Tab：插入配置数量的空格。
- 不触发普通 Markdown Input Rule。

## Backspace 行为

- Heading 开头按 Backspace：转为普通段落。
- 空列表项开头按 Backspace：退出列表。
- 嵌套列表项开头按 Backspace：减少缩进。
- Blockquote 开头按 Backspace：退出引用。
- 段落开头按 Backspace：与上一个兼容 Block 合并。
- 不允许因为删除 Marker 导致 SourceMap 损坏。

## 行内格式

实现：

- `⌘B`：粗体
- `⌘I`：斜体
- `⌘K`：链接
- 删除线 Action
- 行内代码 Action

必须支持：

- 对选中文字添加格式。
- 再次执行移除格式。
- 光标无选择时设置后续输入格式。
- 格式范围相交时正确拆分 Marker。
- Undo 恢复为单一用户动作。

第一批可以始终隐藏行内 Markdown Marker，不要求在光标进入时显示 `**`、`_` 等源码标记。

## Table 和不支持语法

表格在所见即所得模式中：

- 使用只读表格样式渲染。
- Hover 时显示“在双栏模式编辑”。
- 双击后切换双栏并定位源码。
- 不实现单元格内富文本光标。
- 不实现添加、删除和拖拽行列。

---

# M6：附件和本地图片

## 默认策略

```text
处理方式：复制
附件目录：./assets/${document_stem}
链接方式：相对路径
命名方式：保留原文件名，冲突时增加序号
```

示例：

```text
docs/
├── product-design.md
└── assets/
    └── product-design/
        ├── flow.png
        └── flow-2.png
```

Markdown：

```markdown
![flow](./assets/product-design/flow.png)
```

## 第一批实现

- [ ] 从 Finder 拖入本地图片。
- [ ] 从剪贴板粘贴图片。
- [ ] 从剪贴板粘贴图片文件。
- [ ] 复制到附件目录。
- [ ] 自动处理文件名冲突。
- [ ] 生成相对 Markdown Link。
- [ ] 从文件名生成默认 alt。
- [ ] 插入图片事务可以 Undo。
- [ ] 删除 Markdown 引用时不自动删除真实文件。
- [ ] Preview 异步加载图片。
- [ ] Quick Look 显示本地图片。
- [ ] 设置中允许修改附件策略。

配置模型：

```rust
pub struct AttachmentPolicy {
    pub mode: AttachmentMode,
    pub directory_template: String,
    pub link_style: LinkStyle,
    pub name_strategy: NameStrategy,
}
```

支持配置值：

```text
AttachmentMode:
- Copy
- Move
- Reference

LinkStyle:
- Relative
- Absolute

NameStrategy:
- OriginalWithSuffix
- Timestamp
- ContentHash
```

第一批 UI 至少允许设置：

- Copy / Reference
- 附件目录模板
- Relative / Absolute

## 未保存文档

未保存文档粘贴图片时：

1. 将图片保存到 Umark 临时附件目录。
2. 插入临时内部引用。
3. 第一次保存 Markdown 时迁移到最终附件目录。
4. 使用单一事务更新 Markdown Link。
5. 迁移失败时保留临时文件并显示错误。

## 安全要求

- 规范化目标路径。
- 防止目录穿越。
- 不覆盖现有文件。
- 不自动删除附件。
- 不自动下载远程图片。
- 不通过 Quick Look 请求网络资源。

---

# M7：Finder Quick Look

## 架构

```text
Finder
  ↓
UmarkQuickLook.appex
  ↓
Swift QLPreviewProvider
  ↓
C ABI
  ↓
umark-ffi
  ↓
umark-markdown
  ↓
RenderDocument
  ↓
umark-render-html
  ↓
HTML + Attachment Manifest
  ↓
QLPreviewReply
```

## Rust FFI

`umark-ffi` 使用：

```toml
[lib]
crate-type = ["staticlib"]
```

使用 pointer + length，不要使用只能处理无 NUL 字符串的简单 C String API。

至少提供：

```c
int32_t umark_render_quicklook(
    const uint8_t *markdown_ptr,
    size_t markdown_len,
    const uint8_t *document_path_ptr,
    size_t document_path_len,
    UmarkBuffer *out_payload,
    UmarkBuffer *out_error
);

void umark_buffer_free(UmarkBuffer buffer);

uint32_t umark_ffi_version(void);
```

FFI 要求：

- 所有结构使用 `#[repr(C)]`。
- Rust panic 不得跨越 FFI。
- 使用 `catch_unwind`。
- Swift 必须调用对应 free 函数。
- 错误返回状态码和 UTF-8 错误信息。
- 对空指针和非法长度进行检查。
- 加入 Rust 和 Swift 两侧测试。

## QuickLookPayload

Rust 返回 JSON Payload：

```json
{
  "html": "<!doctype html>...",
  "title": "Document",
  "attachments": [
    {
      "content_id": "image-1",
      "path": "/absolute/path/to/image.png",
      "mime_type": "image/png"
    }
  ]
}
```

Swift：

1. 解码 JSON。
2. 创建 HTML Preview Reply。
3. 读取允许访问的本地图片。
4. 创建 Quick Look Attachment。
5. 在 HTML 中使用 `cid:image-1`。
6. 图片失败时显示占位，不让整个预览失败。

## Quick Look 样式

必须实现：

- 跟随浅色和深色外观。
- 正文最大宽度。
- 适合中文阅读的行高。
- 标题层级。
- 表头背景色。
- 单元格 Padding。
- 轻量表格分割线。
- 代码块背景。
- 代码语言标签。
- 行内代码。
- 引用左侧强调线。
- 任务列表。
- 图片最大宽度和圆角。
- 长链接换行。
- 长代码横向滚动或安全换行。
- 原始 HTML 转义。
- 错误状态页面。

Quick Look 不得：

- 执行原始 HTML。
- 执行 JavaScript。
- 请求网络。
- 加载远程字体。
- 使用 CDN。
- 将用户文件内容写入日志。
- 因单张损坏图片导致整个 Extension 崩溃。

## 文件类型

优先使用系统 Markdown UTType。

主 App 和 Extension 的 `Info.plist` 必须：

- 声明 Markdown 文档类型。
- 声明 `.md`、`.markdown` 等系统映射。
- Quick Look 仅注册 Markdown 类型。
- 不得注册宽泛的 `public.text` 并接管所有文本文件。

## Quick Look 验证

创建脚本完成：

```bash
qlmanage -r
qlmanage -p resources/fixtures/gfm.md
```

并检查：

- Extension 已注册。
- Finder 选中文件按空格可预览。
- App 不运行时仍可预览。
- 代码块、表格、图片正常。
- 暗色与浅色正常。
- 10MB 文件不会导致 Extension 崩溃。

---

# M8：10MB 性能、打包和发布准备

## 性能规则

不得在 GPUI 主线程执行：

- 磁盘读取。
- 磁盘写入。
- Markdown 全文解析。
- 大图片解码。
- 文件夹递归扫描。
- 内容 Hash 计算。
- Quick Look HTML 生成。

使用 GPUI 自带的后台执行器和任务系统。除非必要，不引入 Tokio Runtime。

每个后台结果都必须携带 DocumentRevision：

```text
任务开始 revision = 12
任务完成时当前 revision = 15
结果直接丢弃
```

同一文档：

- 最多保留一个当前解析任务。
- 新 revision 可以取消或废弃旧任务。
- 不允许旧 ParseSnapshot 覆盖新文档。

## 虚拟化

必须使用：

- 文件树虚拟化。
- Preview Block 虚拟化。
- 所见即所得 Block 虚拟化。
- 图片懒加载。
- 代码高亮懒处理。
- 不可见 Block 只保留轻量布局缓存。

特殊降级：

- 单个超长段落：使用分段布局或 Raw Block。
- 单个巨大代码块：内部行虚拟化或简化渲染。
- 数万行表格：切换为简化表格预览。
- 无法安全富文本布局：自动进入 Raw Block，不崩溃。

## 性能基线

以 Apple M1、16GB 内存作为最低测试基线。

目标而非伪造的硬编码结果：

- 普通文档输入到绘制 P95 小于 16ms。
- 10MB 文档输入到绘制 P95 小于 33ms。
- 10MB 文件首次出现可操作内容不超过约 3 秒。
- 首次加载后不得出现持续性 UI 卡死。
- 单次后台全文解析不得阻塞用户输入。
- 每次按键不得复制整篇 10MB 字符串。
- 不得同时长期保留多份完整 Markdown String。

若暂时无法达到目标：

- 在 `docs/PERFORMANCE.md` 记录实际数据。
- 保留可运行实现。
- 明确瓶颈。
- 不允许删除测试或伪造 Benchmark。

## DMG

Xcode 工程负责：

- 构建 Rust arm64 主二进制。
- 将二进制复制到 `Umark.app/Contents/MacOS/Umark`。
- 构建和嵌入 `UmarkQuickLook.appex`。
- 复制主题、CSS、图标等资源。
- 设置 Deployment Target。
- 设置 Document Types。
- 设置 Bundle Identifier。
- 正确签名嵌套 Extension。

开发构建：

```bash
make app
```

DMG：

```bash
make dmg
```

DMG 内容：

```text
Umark.app
Applications -> /Applications
```

使用 `hdiutil` 创建，不依赖额外 GUI 打包器。

## 签名和公证

脚本需要支持：

```text
Developer ID Application 签名
Hardened Runtime
notarytool 提交
stapler 添加票据
spctl 验证
codesign 验证
```

没有开发者证书时：

- 仍然生成 unsigned development DMG。
- 明确标记为 Development。
- 不伪造已签名状态。
- 将所需环境变量记录在 `docs/PACKAGING.md`。

## GitHub Actions

`ci.yml`：

- Rust format
- Clippy
- Unit tests
- Integration tests
- GPUI revision 检查
- License 检查
- arm64 构建验证

`release.yml`：

- Tag 触发
- 构建 Release App
- 签名
- 公证
- 生成 DMG
- 验证
- 上传 GitHub Release

第一批暂不接入 Sparkle 自动更新。

---

# 十、macOS 菜单与快捷键

## File

| 功能 | 快捷键 |
|---|---|
| New Document | `⌘N` |
| Open File | `⌘O` |
| Open Folder | `⌘⇧O` |
| Save | `⌘S` |
| Save As | `⌘⇧S` |
| Close Tab | `⌘W` |

## Edit

| 功能 | 快捷键 |
|---|---|
| Undo | `⌘Z` |
| Redo | `⌘⇧Z` |
| Cut | `⌘X` |
| Copy | `⌘C` |
| Paste | `⌘V` |
| Select All | `⌘A` |
| Find | `⌘F` |
| Find Next | `⌘G` |
| Find Previous | `⌘⇧G` |
| Bold | `⌘B` |
| Italic | `⌘I` |
| Link | `⌘K` |

## View

| 功能 | 建议快捷键 |
|---|---|
| Edit Mode | `⌘1` |
| Preview Mode | `⌘2` |
| Split Mode | `⌘3` |
| Toggle File Sidebar | `⌘⇧L` |
| Toggle Outline | `⌘⇧R` |

## App

| 功能 | 快捷键 |
|---|---|
| Settings | `⌘,` |
| Quit | `⌘Q` |

所有快捷键必须映射为 GPUI Action，不要在 View 中直接硬编码 Key 字符串。

---

# 十一、应用状态目录

使用标准 macOS 路径：

```text
~/Library/Application Support/Umark/settings.json
~/Library/Application Support/Umark/state.json
~/Library/Application Support/Umark/Recovery/
~/Library/Application Support/Umark/TemporaryAttachments/
~/Library/Caches/Umark/
~/Library/Logs/Umark/umark.log
```

第一批不使用 SQLite。

设置文件至少包含：

```json
{
  "themeMode": "system",
  "autosave": {
    "enabled": true,
    "delayMs": 800
  },
  "attachments": {
    "mode": "copy",
    "directoryTemplate": "./assets/${document_stem}",
    "linkStyle": "relative",
    "nameStrategy": "original-with-suffix"
  },
  "workspace": {
    "showHiddenFiles": false,
    "respectGitignore": true
  }
}
```

设置读取失败时：

- 备份损坏文件。
- 使用默认设置。
- 记录日志。
- 不阻止应用启动。

---

# 十二、安全与隐私要求

第一批 Umark 不应主动发起网络请求。

要求：

- 不执行 Markdown 中的 HTML。
- 不执行 JavaScript。
- 不远程加载图片。
- 不加载远程字体。
- 外部链接仅允许安全 Scheme。
- 默认允许：`https`、`http`、`mailto`。
- 其他 Scheme 显示确认。
- 本地路径必须规范化。
- 删除操作进入废纸篓。
- Quick Look 将输入文件视为不可信内容。
- FFI 输入必须进行长度和空指针检查。
- 不在日志中记录完整文档内容。
- 不收集遥测。
- 不集成 Analytics。
- 不集成崩溃上传服务。

---

# 十三、第一批明确不做的功能

以下内容不要在第一批中实现，也不要因此扩大架构复杂度：

## 平台与分发

- Intel Mac
- Windows
- Linux
- iOS
- iPadOS
- Mac App Store
- App Sandbox
- iCloud
- CloudKit
- 自动更新
- 账号系统

## Markdown 扩展

- 原始 HTML 渲染
- Mermaid
- 数学公式
- PlantUML
- WikiLink
- Callout
- 脚注完整编辑
- 引用文献
- MDX
- 嵌入式组件
- 插件系统

## 编辑器

- 完整表格所见即所得编辑
- 多光标
- 列选择
- 块拖拽
- Slash Command
- AI 写作
- 拼写检查
- 自动纠错
- 语法检查
- 实时协作
- CRDT
- 评论与批注
- 版本历史

## 工作区

- 全局搜索
- 全局替换
- Git 状态
- Git 提交
- 文件标签
- 知识图谱
- Backlinks
- 多工作区聚合
- 远程文件系统
- SFTP
- WebDAV

## 导出

- PDF 导出
- HTML 导出
- 图片导出
- 打印
- 复制为富文本
- 复制为 HTML

## UI

- 用户自定义主题编辑器
- 在线主题市场
- 可拖拽 Dock Panel
- 标签页拖拽排序
- 双栏双向滚动同步
- Mini Map
- 多窗口工作区

架构应为这些功能保留合理边界，但不要提前实现。

---

# 十四、测试要求

## Unit Test

覆盖：

- Rope 编辑。
- Byte / Char / Line 转换。
- Anchor 事务转换。
- Selection。
- Undo / Redo。
- 输入规则。
- 换行符保留。
- BOM 保留。
- 原子保存。
- 附件命名。
- 相对路径。
- HTML escaping。
- Link Scheme 过滤。

## Golden Test

为以下内容维护快照：

- ParsedDocument。
- SourceMap。
- MarkerMap。
- Outline。
- RenderDocument。
- Quick Look HTML。
- Attachment Manifest。

## Property Test

至少验证：

- 任意合法事务后 Rope 仍为合法 UTF-8。
- Undo 后恢复原文。
- Redo 后恢复编辑结果。
- Anchor 不越界。
- SourceSpan 不反转。
- 多次不重叠 Edit 应用顺序正确。
- 打开并无修改保存后字节完全一致。

## GPUI Test

覆盖：

- `## ` 转 H2。
- 一次 Undo 恢复 `## `。
- 中文 IME 提交后转换。
- IME marked text 阶段不转换。
- Enter 退出 Heading。
- 空列表 Enter 退出列表。
- Backspace 退出 Block。
- Tab / Shift+Tab 调整列表层级。
- 模式切换不丢失 DocumentRevision。
- Outline 定位。

## Integration Test

覆盖：

- 打开文件。
- 修改。
- 保存。
- 重新打开。
- 外部修改。
- 保存冲突。
- 粘贴图片。
- 未保存文档附件迁移。
- 标签页恢复。
- 工作区恢复。

## Quick Look Test

覆盖：

- 普通 Markdown。
- GFM 表格。
- 代码块。
- 本地图片。
- Raw HTML。
- 损坏图片。
- 中文。
- Emoji。
- 10MB 文件。
- 无法读取附件。
- FFI 错误。

## Benchmark

至少包含：

```text
parse_1mb
parse_10mb
incremental_heading_edit
incremental_list_edit
transaction_insert_middle_10mb
undo_redo_10mb
outline_10mb
render_model_10mb
quicklook_html_10mb
```

---

# 十五、代码质量规则

1. Library crate 使用 `thiserror`。
2. App 边界允许使用 `anyhow`。
3. Production path 避免 `unwrap()` 和 `expect()`。
4. Unsafe 仅允许存在于：
   - FFI
   - 必要的 AppKit Bridge
5. 每个 Unsafe Block 必须有安全注释。
6. 不允许在 UI Render 中执行磁盘 IO。
7. 不允许每次 Render 重建完整 RenderDocument。
8. 不允许每次输入 clone 整篇 Markdown。
9. 不允许 View 直接保存文件。
10. 不允许 View 直接修改 Rope。
11. 所有文档修改经过 Transaction。
12. 所有异步结果检查 Revision。
13. 所有文件路径使用 `Path` / `PathBuf`。
14. 不使用字符串拼接构造文件路径。
15. 重要状态使用显式类型，不使用裸 `usize` 混合多种 Offset。
16. 公开 API 提供必要 Rustdoc。
17. 非显然算法写明原因，不只描述代码表面行为。
18. `cargo fmt` 必须通过。
19. `cargo clippy -- -D warnings` 必须通过。
20. `cargo test --workspace` 必须通过。

---

# 十六、实现顺序

严格按以下顺序执行，不要同时铺开所有功能：

1. M0：依赖、IME、FFI 技术验证。
2. DocumentBuffer、Transaction、Undo。
3. Markdown Parser、SourceMap、RenderDocument。
4. App Shell 和主题。
5. 工作区、文件树、标签页。
6. Native Preview 和 Outline。
7. Source Editor 与双栏。
8. WYSIWYG Paragraph 和 Heading。
9. List、Quote、Code Block。
10. Inline Formatting。
11. Raw Block 和 Table 降级。
12. 附件。
13. Quick Look。
14. 外部修改和恢复。
15. 10MB 性能。
16. DMG、签名和发布脚本。

每个步骤都必须保持主分支代码可编译、可启动。

---

# 十七、Codex 工作记录要求

创建 `docs/IMPLEMENTATION_STATUS.md`，使用以下格式：

```markdown
# Umark Implementation Status

## Current Milestone

M0

## Completed

- [x] Rust workspace
- [x] GPUI window

## In Progress

- [ ] Chinese IME spike

## Blocked

None

## Decisions

- GPUI revision:
- gpui-component revision:
- Rust toolchain:
- Xcode version:

## Validation

- cargo fmt:
- cargo clippy:
- cargo test:
- cargo run:
- xcodebuild:
- Quick Look:
```

每完成一个里程碑，更新：

- 已完成内容。
- 实际运行命令。
- 测试结果。
- 已知限制。
- 性能数据。
- 新增 ADR。
- 下一里程碑。

不要把未完成的能力写成已完成。

---

# 十八、第一批 Definition of Done

只有满足以下条件，才算第一批完成：

- [ ] Umark 可以构建为 Apple Silicon `.app`。
- [ ] 可以生成 Development DMG。
- [ ] 可以打开工作区文件夹。
- [ ] 左侧显示文件夹树。
- [ ] 顶部显示多文档标签页。
- [ ] 右侧显示当前文档大纲。
- [ ] 支持编辑、预览、双栏三种模式。
- [ ] 输入 `## ` 可以转换为 H2。
- [ ] Input Rule 可以一次 Undo。
- [ ] 中文拼音输入正常。
- [ ] 支持 Paragraph、Heading、List、Task List、Quote、Code Block。
- [ ] 支持 Bold、Italic、Strikethrough、Inline Code 和 Link。
- [ ] 表格在 Preview 和 Quick Look 中正确渲染。
- [ ] 表格在 WYSIWYG 中安全降级。
- [ ] Raw HTML 不执行。
- [ ] 不支持语法不会丢失。
- [ ] 保存不会无关地改写 Markdown。
- [ ] 自动保存和恢复正常。
- [ ] 外部文件修改可以检测。
- [ ] 本地图片可以复制到附件目录。
- [ ] Finder 空格可以预览 Markdown。
- [ ] Quick Look 有表头、代码块和暗色样式。
- [ ] 主应用不包含 WebView。
- [ ] 可以打开和编辑 10MB Markdown。
- [ ] 旧解析任务不会覆盖新内容。
- [ ] 没有重复 GPUI revision。
- [ ] Format、Clippy 和 Tests 全部通过。
- [ ] 架构、依赖、Quick Look 和性能文档完整。

最终交付必须包含真实可运行代码、构建脚本、测试、文档和当前已知限制，不能只提交 UI 效果或架构空壳。
