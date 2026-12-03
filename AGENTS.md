# Verso 项目说明

仓库是文档驱动的 macOS 原生电子书阅读器（类似预览 / IINA），支持 EPUB、AZW3 / MOBI（及 AZW / PRC，无 DRM）、CBZ 与 FB2 / FBZ / FB2.ZIP：不做书架/书库文件管理，直接打开磁盘原路径的电子书阅读，仅记录最近阅读历史（文件路径、阅读进度、章节与高亮）。

`cargo run` 启动 GPUI Kit 最近阅读窗口；传入电子书路径或从 Finder 打开时直接弹出 WKWebView 阅读窗口，书页由 `foliate-js/` 渲染。正式入口在 `src/main.rs`。

## 结构

- `src/main.rs`：应用入口、`AppState` 窗口协调、macOS 打开文件钩子（`on_open_urls`/`on_reopen`）与菜单快捷键。
- `src/history_view.rs`：最近阅读窗口（`HistoryView`）UI 与交互。
- `src/reader_window.rs`：多窗口阅读器（`ReaderWindow`）与 WebView IPC 消息处理（含 `foliate-js` 元数据/封面回传）。
- `src/server.rs`：loopback 本地资源 HTTP 服务与内嵌 `foliate-js/` 资源。
- `src/settings.rs`：阅读默认与本书覆盖设置（`ReadingPreferences`）、校验及旧版设置迁移。
- `src/reader-controls.mjs`：阅读工具栏显隐与沉浸状态；打开设置时固定显示，自动隐藏回调必须检查当前交互状态。
- `src/reader-settings.mjs`：独立阅读默认窗口与本书阅读面板共用的设置控件。
- `src/reader-typography.mjs`：原书样式快照、相对字号缩放与独立排版覆盖。
- `src/reader.html`：目录、翻页、选字、高亮与阅读设置的网页端交互。
- `src/ui.rs`：原生与 WebView 共用设计令牌，以及原生按钮组件；通过 `/ui-tokens.css` 输出网页变量。
- `src/reader.css`：阅读器网页界面与设置共用样式；书籍正文的排版处理仍在 `reader-typography.mjs`。
- `src/book.rs`：多格式识别（EPUB / MOBI / AZW3 / CBZ / FB2 / FBZ）与元数据/封面解析调度。
- `src/epub.rs`：EPUB OPF 标题、作者与封面解析，实际排版由 `foliate-js` 负责。
- `src/store.rs`：精简 SQLite 历史库（`history.db`），按内容 SHA-256 与规范路径双匹配；移出历史仅隐藏并清封面缓存，绝不删除磁盘原文件。
- `foliate-js/`：vendored 电子书排版引擎，随应用编译进可执行文件。不得直接维护未记录的修改；使用 `patches/foliate-js/series` 管理独立补丁，流程见 `patches/foliate-js/README.md`。`scripts/update-foliate-js.sh [ref]` 在临时目录应用补丁并通过测试后替换依赖；不传 ref 使用锁定 commit。版本与补丁/源码校验值记录在 `scripts/foliate-js-lock.json`，`scripts/verify-foliate-js.sh` 可从上游重建并检查漂移。
- `scripts/package-macos.sh`：构建并打包 macOS `.app` 压缩包（含 `packaging/macos/Info.plist` 中的电子书文档关联）。

## 开发与验证

- `cargo test` 运行元数据解析、历史存储（含文件移动哈希匹配）、URL 解码与资源嵌入测试。
- `cargo check` 检查构建。
- `make test-security` 离线运行 JS 解析器与补丁更新流程回归测试（需要 Node.js 24+）；`make test` 同时运行这些测试与 Rust 测试。
- 使用 `VERSO_DATA_DIR=/private/tmp/verso-test` 指向临时目录进行运行验收，避免触碰日常阅读历史。
- `VERSO_DATA_DIR=/private/tmp/verso-test cargo run -- /path/to/book.epub --self-test` 可运行页内目录/选字/高亮自测。
- `scripts/package-macos.sh` 创建可脱离源码目录运行的应用包。
