# 星芒 AI · Rust 原生工作区

星芒 AI 桌面与画布的独立重写项目。客户端、画布、图像处理、工程读写和验收工具使用 Rust，界面由 GPUI 原生绘制。应用无需 Node.js、浏览器或 WebView 即可运行。

**开发预览阶段。** 现有客户端仍是日常使用版本。这里没有正式账号、付费调用、软件下载、系统配置写入、自动更新或发版流程。请保留旧版工程和素材。

## 试一试

1. 运行 `cargo run --locked --release`，先在「山海来信」示例里点选一个节点。在右侧改名和编辑正文，拖动节点右侧的圆点连接另一个节点。对同一对节点再连一次可以断开。
2. 按 `T` 或 `I` 新增文本或图片。图像节点可以导入本地 PNG、JPEG 或静态 WebP，旋转、镜像、撤销，再把全尺寸图片另存到新文件。直接另存保留原始字节，包括可能存在的位置等元数据。旋转和镜像生成不带原始元数据的 PNG。
3. 从左侧的勾选图标打开「检查画布」。可检查整张图，或查看当前节点的上游、后继及其所需依赖。点击提示定位循环、缺图或没有输入的文本节点。此处只做本地检查。
4. 通过「保存」创建 `.xmcanvas` 文件，重新打开验证内容。点击左上角「画布」可选项目文件夹，按最近修改顺序浏览本层的画布、旧项目及备份。只列出用户选择的文件夹，目录不会加入持久化索引。
5. 用「导入」选择 [湖畔示例](examples/lake.json)。先看预览的缺图、节点数和兼容提示，再选择「打开副本」或「取消」。备份和旧文件都只能另存。
6. 点击「工具」选取要使用的软件，查看依赖与准备顺序。Windows 上点击「检测本机」才会检查常见入口和运行环境。检测不执行被检查的程序。「发现入口」只说明找到了文件，版本、签名、配置和可用性仍需单独确认。macOS 和 Linux 目前只提供准备清单。

### 编辑和保存

| 操作 | 快捷键 |
| --- | --- |
| 新建、打开、保存、另存 | Ctrl+N、Ctrl+O、Ctrl+S、Ctrl+Shift+S |
| 导入旧工程 | Ctrl+Shift+I |
| 复制、撤销、重做 | Ctrl+D、Ctrl+Z、Ctrl+Shift+Z |
| 编辑节点名、适配全部、聚焦 | F2、F、0 |
| 选择、平移、显示快捷键 | V、H、/ |
| 切换示例、返回工作画布 | 1 至 4、5 |

macOS 对应操作使用 Command。输入框组合输入期间和模态窗口内会拦截画布命令。

- 工程最多 32 MiB，支持 20,000 个节点、100,000 条连线和最多 64 张不同图片，原图总计不超过 20 MiB。大图会生成缩略图用于预览。接近容量上限时，编辑器会检查新状态能否保存。
- 手动保存已有工程时会比较打开时的内容，检测到外部改动就保留编辑并提示另存。更新会保留上一份 `.xmcanvas.bak` 和管理备份的 `.bak.meta` 文件。另存需要未使用的新文件名。请勿同时从其他程序覆盖同一文件。
- 旧工程导入保留静态图、文字、可识别的主图及连线方向。分组层级、运行参数、多端口、部分候选素材、音视频和时间线等尚未完整迁移，详见[导入范围](crates/legacy-import/README.md)。当前格式不能当作旧工程的无损往返格式。

## 构建与验证

`rust-toolchain.toml` 固定 Rust 1.100.1。Windows 使用 MSVC C++ 生成工具和 Windows SDK，将 x64 的 `fxc.exe` 加入构建进程的 PATH 或设置 `GPUI_FXC_PATH`。macOS 需要 Xcode 和 Metal 工具链。

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets --all-features -- -D warnings
cargo test --locked --workspace --all-features
cargo run --locked -p xingmang-parity
cargo build --locked --release
```

整窗测试需要可用的图形设备和桌面会话。下列命令只启用本项目的窗口测试，分别指定尚不存在的输出目录。默认构建不含这些命令。

```sh
cargo run --locked --release --features ui-tests -- --exercise ui-check
cargo run --locked --release --features ui-tests -- --measure frame-check
```

`--exercise` 使用合成事件、文件和模拟的选择器结果，不接触正式账号。它能验证本程序绘制和编辑的行为，不能代替真实文件对话框、系统输入法和跨平台的人工验收。`--measure` 包含隐藏窗口渲染与像素读回，结果不等于显示器实际呈现的帧率。应用里也可用 `B` 在独立场景中观察帧间隔。

## 代码与迁移

| 目录 | 负责内容 |
| --- | --- |
| [桌面](apps/desktop/src) | GPUI 窗口、原生文件选择、文本输入、保存和整窗测试 |
| [画布模型](crates/canvas-core/src) 和 [绘制](crates/canvas-ui/src) | 视口、节点、连线、撤销重做、版本化文档和可见区域绘制 |
| [流程检查](crates/flow/src) | 运行范围、拓扑顺序、循环与输入检查 |
| [图片](crates/media/src) | 格式和容量校验、方向校正、全尺寸操作和预览 |
| [存储](crates/storage/src) 与 [导入](crates/legacy-import/src) | 文件、备份、冲突处理和旧工程兼容 |
| [工具清单](crates/tool-planner/src) | 按平台选取工具、合并依赖、只读检测入口 |
| [验收工具](tools/parity/src) | 检查旧功能基线、状态和证据 |

[迁移清单](docs/parity/README.md) 分开记录待迁移、部分实现、待实机和已验收。CI 通过仅说明当前测试与清单检查通过。公开仓只提交可公开的源码、文档和合成素材，请勿添加私有工程、服务端资料、个人配置、密钥、日志或真实客户数据。
