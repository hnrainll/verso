# foliate-js 补丁维护

`foliate-js/` 的内容必须等于 **固定上游 commit 中的文件 + `series` 列出的补丁**。
不直接在该目录长期维护改动；每项差异都应能从补丁重建。
本次迁移保留现有解析行为，没有将 ZIP 加载器迁移到新的适配层。

## 文件与职责

- `series`：补丁应用顺序；每行一个文件名，允许空行及 `#` 注释。重复、缺失、未列入的 `.patch` 都会报错。
- `0001-bound-zip-decompression.patch`：ZIP 条目数、声明大小及实际流式解压输出限制。
- `0002-mobi-parser-bounds.patch`：截断索引、变长整数、HUFF 编码/递归、PalmDOC 输出限制。
- `0003-disable-unbundled-pdf.patch`：在 `view.js` 中直接对 PDF 抛出明确错误，无需拉取上游 `pdf.js` 或打包 pdfjs。
- `../../scripts/foliate-js-files.txt`：纳入应用的上游文件清单；补丁只能修改清单内的文件。
- `../../scripts/foliate-js-lock.json`：上游完整 commit、补丁顺序及 SHA-256、清单和补丁结果中每个文件的 SHA-256。
- `../../scripts/foliate-js-upstream.txt`：从 lock 生成的简要版本说明，不单独手动维护。
- `../../tests/security/`：解析器正常/恶意输入及更新失败路径的回归测试。

每份补丁的头部说明原因、最初的上游基线、对应测试与删除条件。头部的
`Upstream-base` 表示补丁来源；当前应用的版本以 lock 中的 commit 为准。

## 日常验证

需要 Git、Node.js 24+ 和项目原有的 Rust/macOS 构建环境，无 npm 依赖。

```sh
# 离线运行 JS 安全回归与更新流程测试
make test-security

# 再运行 Rust 单元测试
make test

# 下载锁定上游版本，重新应用补丁，比对文件，然后运行全部上述测试
scripts/verify-foliate-js.sh
```

`verify` 不替换依赖、不改 lock；发现目录内文件内容、文件集合、补丁或清单
校验值有变化都会失败。它还会重建源码，避免仅手动改动输出文件的校验值掩盖漂移。

可以使用包含锁定 commit 的本地 Git 镜像，避免访问 GitHub：

```sh
FOLIATE_JS_REPO=/path/to/local/foliate-js scripts/verify-foliate-js.sh
```

该变量只覆盖下载来源，不改变 lock 中记录的上游地址。没有提供镜像时，验证与更新都需要网络。

## 更新上游

```sh
# 不传 ref：重建当前锁定版本，不会自动跟随 main
scripts/update-foliate-js.sh

# 显式升级；分支/tag 会解析为完整 commit 并锁定
scripts/update-foliate-js.sh <commit-or-tag-or-branch>
# 或 make update-foliate REF=<commit-or-tag-or-branch>
```

更新按以下顺序执行：

1. 检查当前依赖与旧 lock 一致，拒绝覆盖未记录的直接修改。
2. 在临时目录获取上游，按文件清单提取源文件。
3. 通过 `git apply --summary` 拒绝 rename/copy 补丁，通过 `--numstat -z` 校验修改路径，再执行 `git apply --check --whitespace=error` 并应用；失败明确输出补丁名和 Git 错误。不会静默跳过或留下部分应用结果。
4. 运行 Node.js 更新流程与解析器安全回归测试，然后将当前 `src/`、Cargo 配置和候选依赖复制到临时项目运行 `cargo test --locked`。Rust 测试嵌入的是候选资源。
5. 再次检查依赖、lock 和补丁未在验证期间变化，才替换正式目录及两份版本记录。

下载、补丁或测试失败时，正式依赖和版本记录保持原状。安装过程中遇到可捕获的
异常会恢复旧目录及版本记录；目录与多个元数据文件的替换不构成抵御断电/强杀的文件系统事务。
同一工作目录的更新/验证命令通过 `target/foliate-js-update.lock` 互斥：锁是包含
`PID:随机令牌` 的符号链接，创建时原子发布完整所有者信息，释放时核对令牌。
正常结束或可捕获的 CLI 错误都会释放锁。进程被强杀后可能留下失效锁；
脚本不会自动回收失效、空白或无法识别的锁，以免并发回收误删新持有者的锁。
遇到这种错误，先确认该工作目录没有更新/验证进程运行，再清理错误消息中指出的锁：

```sh
readlink target/foliate-js-update.lock
# 确认所有者进程已退出，且没有其他更新/验证任务后：
unlink target/foliate-js-update.lock
```

锁的符号链接目标是所有权信息，并不指向实际文件；不应使用跟随链接的文件存在性检查。
旧版普通文件锁也需要确认无任务运行后手动清理。Rust 编译缓存写入 `target/`。

更新结束后审查并一起提交：`foliate-js/`、补丁及 `series`、文件清单、lock、版本说明和对应测试。

## 新增或修改补丁

1. 保持正式 `foliate-js/` 与 lock 一致；在仓库外准备完整的上游 Git 工作副本，切到 lock 中的 commit。
2. 按 `series` 顺序应用现有补丁，再在工作副本中实现改动。例如新增补丁时：

   ```sh
   git -C /tmp/foliate-work checkout --detach <locked-commit>
   # 将现有补丁逐一 git apply；随后 git add/commit，形成已有补丁的基线
   # 编辑工作副本，实现新改动
   git -C /tmp/foliate-work diff --binary > patches/foliate-js/0004-description.patch
   ```

   已有补丁修改需在其前序补丁应用后重新生成差异，避免把后续补丁混入同一文件。
   工作副本应专门用于此任务，应用前确认没有无关修改。
3. 为补丁添加 `Subject`、`Reason`、`Upstream-base`、`Regression-tests` 和 `Removal` 说明；新增文件名写入 `series`，补充能够验证行为的测试。
4. 在 Verso 根目录执行 `scripts/update-foliate-js.sh`，按当前锁定版本重新应用补丁并生成 lock。更新允许经过审查的补丁变化，仍拒绝覆盖正式依赖中的直接修改。
5. 再运行 `scripts/verify-foliate-js.sh`，确认能从零重建。

不要手动修改 lock 中的输出校验值来通过检查。新增上游文件时，显式修改文件清单；
删除补丁也必须显式编辑 `series` 并删除 `.patch` 文件。

## 上游已修复或补丁冲突

上游修复导致补丁无法再应用时，更新仍会失败。审查上游实现，确认等效保护，
再从 `series` 移除补丁并删除补丁文件，保留回归测试，重新执行更新与验证。
不能使用“应用失败就当上游已修复”的处理方式。

JS 测试为私有函数提供测试入口，ZIP 流式预算测试使用较小预算以避免分配数百 MB。
MOBI 测试在可终止的 Worker 中执行，死循环会使测试失败。测试覆盖解析行为，
不代替 WKWebView 中的排版、目录、选字及高亮验收；升级后仍应执行项目页内自测。
锁回归测试启动独立 Node.js 进程争抢同一把锁；rename/copy 测试由真实 Git 工作副本
生成补丁并调用 `git apply`，不手工假设 Git 的输出格式。
