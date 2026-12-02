# Verso

轻量级 macOS 原生电子书阅读器，支持 **EPUB、AZW3 / MOBI（无 DRM）、CBZ、FB2 / FBZ / FB2.ZIP**。界面使用 GPUI Kit，书页由嵌入的 WKWebView 和 foliate-js 排版。阅读器及其网页资源一起编译进单个可执行文件，运行时无需依赖源码目录。

Verso **不做书架或文件拷贝管理**——你的电子书留在原本的文件夹里，像使用 macOS 预览或 IINA 一样自然打开阅读；应用仅记录**最近阅读历史**（看过哪本、文件在什么位置、看到了哪里）以及对应的高亮与阅读偏好。

## 开发运行

需要稳定版 Rust、Xcode 与 Metal Toolchain。

```sh
cargo run
```

- 无参数启动：打开「最近阅读」窗口，可点击「打开电子书」（`⌘O`）或直接把电子书拖入窗口开始阅读。
- 直接打开书籍：`cargo run -- /path/to/book.epub`（同样支持 `.azw3`/`.mobi`/`.cbz`/`.fb2`/`.fbz`/`.fb2.zip`）直接弹出阅读窗口，并自动记录历史与进度（支持同时打开多本书窗口）。
- 打包安装后：支持在 Finder 中双击电子书或通过右键「打开方式 → Verso」打开。
- 隔离测试数据：`VERSO_DATA_DIR=/private/tmp/verso-test cargo run` 可使用临时目录，不影响日常阅读记录。

## 功能与数据

- **最近阅读历史**：纯白开放式列表，显示封面、书名、作者、上次阅读章节、灰色进度和最近打开时间；点击继续阅读，也可用方向键选择、回车打开。路径默认隐藏，更多菜单提供路径查看／复制、Finder 定位及移出历史（仅隐藏记录并清理封面缓存，保留进度与高亮，**绝不删除原文件**）。
- **路径 + 内容哈希双匹配**：即使把 `.epub` 移动到别的目录或重命名，再次打开时会自动通过 SHA-256 识别为同一本书，自动更新路径并续上原有 CFI 进度与高亮；若历史中的文件已移动或删除，会给出提示并支持「重新定位」。
- **阅读体验**：支持目录跳转、方向键/空格翻页、点击正文显隐工具栏、选字浮层、多色高亮与删除；阅读位置以 EPUB CFI 保存；字号、字体、行距、页宽、上下边距、字距、段距、单/双页布局与 4 套主题自动保存。
- **统一界面**：原生 50px 阅读工具栏、正文下方 44px 进度操作栏与 28px 进度信息栏、280px 目录／高亮侧栏与 360px Aa 浮层；打开书后默认隐藏上下工具栏，点击正文或将鼠标移至顶部或底部可同时显示工具栏与进度栏，显隐不改变分页区域。主动打开设置会固定显示，避免自动隐藏计时器关闭浮层。全局默认设置保留独立纯白窗口。布局仅提供单页／双页，默认双页；窗口过窄时回退单页，原书样式和用户偏好优先于推荐排版参数。
- **阅读默认与本书设置**：通过「Verso → 阅读默认设置…」（`⌘,`）独立管理阅读默认；阅读窗口中的调整只影响当前书，未修改的项目继续跟随默认。每项可单独恢复跟随；「本书全部跟随默认」清除全部覆盖，「使用原书样式」恢复书籍字体、大小、间距与配色，并保留页面布局。设置按书籍身份保存，移动或重命名后继续保留。
- **字体与排版**：字体、文字大小、行距、段距和字距独立设置，可保留原书多种字体并单独放大文字。文字大小支持按原书比例缩放或统一正文基准大小；标题、小字和上下标保留原书的相对大小，而非统一套用标题倍率。支持 macOS 已安装字体，安装后重新打开设置窗口或阅读窗口即可选用；缺字或字体已卸载时使用系统替代字体。代码保留其字体，公式与 SVG 不参与文字重排；固定版式书籍隐藏重排控件。
- **数据位置**：默认保存在系统配置目录的 `verso/history.db`（及 `covers/` 封面缓存），不拷贝 `.epub` 文件。

## macOS 打包

```sh
make package
# 或直接打包并安装到 /Applications：
make install
```

脚本生成 `dist/Verso-2.0.0-macos.zip`。解压后可把 `Verso.app` 放进“应用程序”目录。脚本使用 ad hoc 签名完成本机验证；公开分发时仍需要开发者证书签名和 Apple 公证。

## 验证

```sh
make check
make test
```

`make test` 同时运行解析器安全回归与补丁更新流程测试，需要 Node.js 24+。
`make verify-foliate` 会从锁定上游版本重新应用补丁，比对依赖源码并运行测试。

对任意本地 EPUB，可用 `VERSO_DATA_DIR=/private/tmp/verso-test cargo run -- /path/to/book.epub --self-test` 执行页内交互自测；终端出现 `self-test-complete` 表示字体切换、原书字号比例及样式恢复、目录跳转、选字工具、高亮创建/改色及删除均已运行。`make test` 另覆盖默认继承、本书独立设置、旧设置迁移及浏览器面板交互；浏览器排版测试默认使用 macOS Chrome，也可通过 `CHROME_BIN` 指定浏览器可执行文件。

## 代码结构

- `src/main.rs`：应用入口、窗口协调、macOS 打开文件事件与菜单快捷键。
- `src/history_view.rs`：最近阅读窗口 UI 与交互。
- `src/reader_window.rs`：多窗口阅读器与 WebView IPC 消息处理。
- `src/server.rs`：loopback 本地资源 HTTP 服务与内嵌 `foliate-js/` 资源。
- `src/settings.rs`：阅读默认、本书覆盖、校验及旧设置迁移。
- `src/reader-settings.mjs`：阅读默认与本书设置共用的面板控件。
- `src/reader-typography.mjs`：原书样式快照、字号比例与独立排版覆盖。
- `src/ui.rs`：GPUI 与 WebView 共用的设计令牌，以及原生按钮、图标按钮样式。
- `src/reader.css`：工具栏、侧栏、设置表单等网页 UI 共用样式。
- `src/reader.html`：WKWebView 中的 foliate-js 阅读交互。
- `src/book.rs`：多格式识别（EPUB / AZW3 / MOBI / CBZ / FB2 / FBZ）与元数据/封面解析调度。
- `src/epub.rs`：EPUB OPF 元数据和封面解析。
- `src/store.rs`：SQLite 阅读历史、进度、高亮与设置（`history.db`）。
- `foliate-js/`：电子书排版代码，随应用编译进可执行文件。通过 `scripts/update-foliate-js.sh [ref]` 重建；默认使用锁定 commit，显式传 ref 才升级。上游版本与补丁校验值记录在 `scripts/foliate-js-lock.json`；[补丁维护流程](patches/foliate-js/README.md)说明新增、更新与删除补丁的方法。
- `scripts/package-macos.sh`：创建 macOS 应用包。
