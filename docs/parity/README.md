# 功能迁移与验收

公开基线来自桌面客户端的 [79806382](https://github.com/xufei5620/xingmang-ai-manager/tree/798063824c3382a7dc6574ec89616e591c3941f8)。按可观察行为建立场景，覆盖常规操作、取消、失败、恢复和平台差异。此清单仍可补充，条目数量不代表完成百分比。

| 模块 | 范围 | 初始条目 |
| --- | --- | ---: |
| [账号](accounts.md) | 注册、登录、会话、密钥、计费、订阅、线路 | 203 |
| [工具](tools.md) | 运行环境、安装、打开、配置、卸载和外部客户端 | 225 |
| [桌面](desktop.md) | 生命周期、平台差异、设置、诊断、更新 | 250 |
| [工作区](workspace.md) | 历史记录、技能、连接器、消息与远程协作 | 206 |
| [创作](creation.md) | 对话、图像、音视频、故事板、时间线 | 284 |
| [画布](canvas.md) | 项目、工作流、素材、图像与节点操作 | 440 |

[下载、安装与账号关联](sources.md)列出冻结版本在各系统的下载顺序、依赖、资格、站点、工具配置位置和关联验收步骤。

## 如何核对

- `cargo run --quiet --locked -p xingmang-parity` 检查公开清单。前四列的基线指纹可以发现误删、重排和未经复核的改写。新增条目在各表末尾追加，已有编号不得复用。
- `cargo run --quiet --locked -p xingmang-parity -- --source <旧版检出目录>` 另核对源文件及行号或符号。先确认参考目录处于上述提交。工具只核对位置是否存在，不执行旧程序。
- 独立版还有一份仓库外的本机附表。在本地追加 `--supplement <附表目录>` 一并检查。附表保持独立，路径、内容和证据都不进入公开仓或公开 CI。
- 完整交接检查需在本机同时使用 `--source <旧版检出目录> --supplement <附表目录> --require-complete`。缺少附表或任何项目尚未验收时返回非零。此命令用于决定能否切换客户端，仓库没有自动发版步骤。

## 状态与证据

| 状态 | 判定 |
| --- | --- |
| 待迁移 | 尚未具备足以验证该场景的实现 |
| 部分实现 | 已有相关 Rust 逻辑，仍缺部分交互、边界或平台支持 |
| 待实机 | 主要逻辑已有验证，保留待人工确认的端到端场景 |
| 已验收 | 对应平台的实现、回归与实机证据均已复核 |

先用合成输入和离线替身复验。涉及系统改动、支付、账号、真实下载及跨设备状态的场景应在授权的隔离环境完成。不要让自动化测试指向正式服务。

每项「已验收」都要有同表目录下的 `evidence/<编号>.md`。每个字段独占一行，包含 `- 用例 <编号>`、`- 实现 <路径和符号>`、`- 验证 <命令、输入与操作>`、`- 平台 <系统及架构>`、`- 结果 通过`。另记具体观察、版本及异常分支。工具检查结构，维护者复核事实。不能依据编译成功或按钮出现就标为已验收。

## 本阶段可复验的工作

| 场景 | 现有证据 | 仍需验证或迁移 |
| --- | --- | --- |
| DSK-011、013 至 015、018 至 020、026 至 030、112、114、122 | [工作台与导航](../../apps/desktop/src/desk.rs)、[搜索与历史](../../apps/desktop/src/desk/nav.rs)、[原生窗口检查](../../apps/desktop/src/desk/checks.rs) | 完整导航栏目、偏好持久化、身份和权限联动、教程进度、跨平台键盘 |
| ART-001、CNV-001、004 | [工作台入口](../../apps/desktop/src/desk/home.rs)、[原生窗口注册](../../apps/desktop/src/windows.rs)、[未保存确认](../../apps/desktop/src/studio/files.rs) | 跨进程单实例、账号项目、素材库及视频入口 |
| WRK-001 至 003、005、006、008 至 015、017、018、020、021、023 | [备份和检索](../../crates/records/src)、[工具记录页](../../apps/desktop/src/desk/history.rs) | 自动发现、归档、日期分组、对话编号、摘要重试和实际工具续接 |
| WRK-024 至 027 | [导出格式与来源核对](../../crates/records/src/export.rs)、[原生保存流程](../../apps/desktop/src/desk/history/export.rs)、[防覆盖测试](../../crates/storage/tests/markdown.rs) | 系统保存框、实际长对话样本、文件定位、跨平台兼容 |
| TLS-003、021、022、037 至 040、043、054 至 057、062 | [依赖与顺序](../../apps/desktop/src/desk/home.rs)、[调度与事务测试](../../crates/install-core/tests) | 真实账号资格、系统级写入与跨平台中断验收 |
| TLS-041、042、046、049 至 053、058、059、066、072、210 | [下载顺序与平台差异](sources.md)、[独立安装和验证](../../crates/distribution/src)、[试装与版本切换](../../crates/distribution/examples)、[窗口测试](../../apps/desktop/src/desk/tools/proof.rs) | [五个环境验证推荐版的独立安装、模拟问答和移除](native.md)。Windows x64 另验证本地包、官网和镜像。系统 PATH、账号授权下载实测及卸载残留清理仍缺 |
| TLS-012、060、061 | [macOS 和 Linux 的平台包清单](../../crates/distribution/src/spec/unix.rs)、[原生程序试装](../../tools/cli-trial/src/native.rs) | [五个原生运行器](https://github.com/xufei5620/xingmang-rust/actions/runs/50657824543)的 18 组程序均通过安装、复检、重复安装和移除。首轮模拟问答 31/36 通过，Grok 额外请求中断已在 Linux 复现。旧命令和别名恢复待验 |
| TLS-079、083、084 | [项目选择与启动](../../apps/desktop/src/desk/tools/launch.rs)、[新建目录与试写](../../crates/storage/src/project_write.rs)、[项目说明](../../crates/cli-config/src/project_note.rs) | 已接入 Windows 启动路径。临时目录测试与原生窗口覆盖目录身份、显式试写、权限回退、只写一次、保留已有说明和取消。真实账号、系统选目录与交互式终端待验 |
| TLS-013、023、024、028 至 030、032、034 至 036 | [Node 来源与复用](../../crates/distribution/src/node_sources.rs)、[临时运行环境](../../crates/distribution/src/runtime_zip.rs)、[托管 npm](../../crates/distribution/src/npm_host.rs)、[Git 与 Python](../../crates/distribution/src/prerequisites.rs) | 真实执行限于 Windows x64 的临时 Node 和 npm。其余仅有来源、验证和步骤逻辑，尚无系统安装与跨平台复检 |
| TLS-044、045、047 | [推荐版本](../../crates/install-core/src/version_history.rs)、[升级记录](../../crates/distribution/src/slots/revert.rs)、[回退确认](../../apps/desktop/src/desk/tools/revert.rs) | Windows x64 独立安装区可核对历史、取消和退回更新前的三个 CLI 版本。其他系统的多版本包、旧安装识别和完整更新提示仍缺 |
| TLS-155、156、157、190、191、213 | [桌面安装来源与包身份](../../crates/distribution/src/desktop_sources.rs)、[厂商版本查询](../../crates/desktop-install/src/preview.rs) | Windows 已从官方清单获得 Codex 与 Antigravity 版本。Claude 的 Windows 官网直接提供安装包，版本按钮不可用。尚未在真实用户环境调用系统安装器 |
| TLS-158、160、183、212、214 | [官方包校验](../../crates/desktop-install/src/official.rs)、[Windows 签名和清单](../../crates/distribution/src/publisher/desktop.rs)、[Mac 解包](../../crates/desktop-install/src/mac_zip.rs) | 在独立的临时目录按平台和架构取包，下载可取消。Windows 核对签名、MSIX 身份或 Google 摘要，Mac 检查应用标识、代码签名和系统评估。验证结束清理临时文件，未部署应用 |
| TLS-153、154、180 至 182 | [定点检测](../../crates/desktop-install/src/inventory.rs)、[安装包界面](../../apps/desktop/src/desk/tools/package_check.rs) | 只在点击后读取所选桌面工具的本机状态。区分 Windows 当前用户 MSIX 注册、Google 已签名或无内嵌签名的副本、Mac 系统和用户目录应用。切换工具时旧结果失效。尚缺开始菜单和进程合并、完整 WorkBuddy 探测、持久快照及部署后的实机验证 |
| TLS-186、187 | [Windows 安装流程](../../crates/desktop-install/src/desktop_windows.rs)、[安装后关联](../../crates/cli-config/src/post_install.rs) | 模拟系统部署后重新识别程序，检查账号和已有配置，保留手动选择。实际安装、真实账号写入及客户端读取需要单独验收 |
| TLS-166、167、174、175、177 至 179、192 | [Mac 安装、替换与关联](../../crates/desktop-install/src/desktop_macos.rs)、[应用检查](../../crates/desktop-install/src/mac_bundle.rs) | 在临时目录用模拟宿主验证更新、取消、还原、账号变化及回读。真实安装包的解包、原子替换、重开和配置待实机验收 |
| TLS-063、095、096、101、152、220，ACC-098、102、108、110 至 117 | [安装资格与两站签发](../../crates/account-service/src/provision.rs)、[分组与限额](../../crates/cli-config/src/managed.rs)、[关联与回读](../../crates/cli-config/src/auto_apply.rs)、[真实 CLI 对本机模拟服务](../../tools/cli-trial/src) | 双站使用合成账号与应答，未连接生产站点。归属与线路跟随仅在本次登录内，跨重启、旧版接管和真实额度仍待验 |
| TLS-078、081、082、086 至 088、091、092、113 | [项目检查](../../crates/cli-config/src/project.rs)、[关联身份](../../crates/cli-config/src/auto_apply/launch.rs)、[终端目录](../../crates/storage/src/profile_tx/terminal.rs)、[命令行参数与启动](../../crates/distribution/src/launch.rs)、[本机试运行](../../apps/desktop/src/desk/tools/launch.rs) | 试运行验证了示例账号的固定问答。联网构建的 Windows 交互入口待实机验收。当前仅本次登录关联的工具，每次打开都复核型号，异常时暂不启动。并发窗口、目录记忆、离线降级和其他平台仍有差异 |
| TLS-196 至 198 | [Claude Desktop 配置](../../crates/cli-config/src/claude_desktop.rs)、[文件事务](../../crates/storage/src/profile_tx.rs) | 仅验证隔离的配置、模型筛选和模拟策略，系统策略检测、软件启动与读取仍待验证 |
| TLS-094、097、099、100、102、103、105、109、112、114、116、122、123、127、133、140 至 142、148 | [CLI 预览配置](../../crates/cli-config/src)、[配置文件事务](../../crates/storage/src/profile_tx.rs)、[工作台](../../apps/desktop/src/desk/tools.rs) | 手动及本次登录的账号来源，单次备份与失败回退。真实账号与模型校验、旧版来源归属、多文件掉电恢复与实际启动待验证 |
| TLS-098、104，ACC-119、120 | [账号可用项](../../crates/account-service/src/provision/picker.rs)、[选定密钥与原配置确认](../../crates/cli-config/src/auto_apply/selection.rs)、[选项窗口](../../apps/desktop/src/desk/tools/picker.rs) | 仅本次登录的关联。未验收真实分组变化、线路切换和跨重启归属 |
| TLS-108、118、124、125、134 | [原来源恢复](../../crates/cli-config/src/official.rs)、[Codex 兼容映射](../../crates/cli-config/src/official_codex.rs)、[Claude 与 Grok](../../crates/cli-config/src/official_profiles.rs)、[恢复事务](../../crates/storage/src/profile_tx/recovery.rs) | 只覆盖预览区的来源快照与一次撤销。未读取系统凭据库或验证官方登录、旧版安装及运行中的实例 |
| TLS-130 至 132 | [DeepSeek 来源](../../crates/cli-config/src/deepseek.rs)、[独立验证和保存前复验](../../crates/account-service/src/deepseek.rs)、[原生窗口](../../apps/desktop/src/desk/tools/view.rs) | 离线测试覆盖验证、余额和不可达分支。未请求真实平台、未接独立模型目录 |
| TLS-137、138 | [段落合并](../../crates/cli-config/src/standing.rs)、[逐工具保存与首次语言偏好](../../crates/cli-config/src/instructions.rs)、[确认界面](../../apps/desktop/src/desk/tools/instructions.rs) | 已测临时文件和原生窗口。真实用户目录、非默认 Codex 根、平台权限和长期使用仍需验证 |
| TLS-202、205 至 208、215 至 217 | [客户端配置](../../crates/cli-config/src)、[版本关联](../../apps/desktop/src/desk/tools/view.rs) | WorkBuddy 分版、Antigravity 共享预览配置。自动关联、官方登录切换及真实客户端读取待验收 |
| ACC-001 至 005、007 至 014、016 至 033 | [身份与表单回归](../../crates/account-core/tests)、[网络边界和回复](../../crates/account-service/src)、[协议显示](../../apps/desktop/src/desk/account/document.rs)、[原生交互](../../apps/desktop/src/desk/account/probe.rs) | 真实服务端与输入法、找回密码界面、记住密码、加密存储、多账号切换和平台差异 |
| ACC-073、074、077 至 080、122 至 133 | [分段与金额](../../crates/billing-core/src)、[会话归属与查询](../../crates/account-service/src/reports/tests.rs)、[窗口操作](../../apps/desktop/src/desk/account/billing/probe.rs) | 真实站点口径、跨设备与跨日状态、首页主动刷新、系统剪贴板、按工具汇总与收费服务验收 |
| ACC-054、056、057、074、077 | [会话复核与登出](../../crates/account-service/src/tests.rs)、[资料和注销流程](../../apps/desktop/src/desk/account/jobs.rs) | 资料页真实数据、完整个人中心、首页联动、余额刷新、持久会话和退出后的环境清理 |
| ACC-172 至 189 | [线路决策与请求回归](../../crates/route-policy/tests)、[两站预览](../../apps/desktop/src/ui/tools.rs) | 网络层、持久化、重启生效、独立工具线路及真实切换 |
| TLS-001、002、007、008、017、019 至 022 | [工具目录与检测测试](../../crates/tool-planner/src)、[整窗工具视图](../../apps/desktop/src/probe.rs) | 安装与启动、签名、版本、真实环境判定及各平台实测 |
| CNV-020、033、037 至 039、041 至 043、045、046 | [工程事务](../../apps/desktop/src/project.rs)、[版本恢复](../../apps/desktop/src/project/tests.rs)、[文档边界与图片测试](../../crates/canvas-core/tests)、[文件保护](../../crates/storage/tests) | 账号切换、旧工程完整往返、项目目录与跨应用文件竞争 |
| CNV-040 至 043、045、046、050 | [调度与未确认输入](../../apps/desktop/src/studio/recovery.rs)、[双进程文件测试](../../crates/storage/tests/recovery.rs)、[窗口关停复验](../../apps/desktop/src/desk/checks/drafts.rs) | 当前保护本机工作画布的恢复副本。账号隔离项目自动提交、自动重开、任务收尾、断电与设备上的输入法仍待验证 |
| CNV-028 至 030、052、053、056、060、063、064、067、068 | [旧版导入测试](../../crates/legacy-import/src/tests.rs)、[打开与保存流程](../../apps/desktop/src/studio/files.rs) | 完整工作流、真实工程及系统选择器，尤其是导入取消和恢复 |
| CNV-069 至 071、073、076、081 至 088、096、097、120、121、273 | [编辑控制器](../../apps/desktop/src/studio.rs)、[整窗回归](../../apps/desktop/src/probe.rs) | 输入法和跨平台键盘、模型检索、连续插入、完整端口规则及历史一致性 |
| CNV-093、099 至 101 | [资源树](../../apps/desktop/src/ui/outline.rs)、[结构模型](../../crates/canvas-core/src/groups.rs)、[分组测试](../../crates/canvas-core/tests/groups.rs)、[嵌套示例](../../examples/groups.json) | 真实旧工程、输入法和不同平台的焦点行为。原分组框样式尚未保留 |
| CNV-092、103 至 109、111 至 115 | [批量编辑](../../crates/canvas-core/src/batch.rs)、[排列与吸附](../../crates/canvas-core/src/batch/layout.rs)、[节点避让](../../crates/canvas-core/src/placement.rs)、[框选与组合键](../../apps/desktop/src/studio/selection.rs)、[整窗回归](../../apps/desktop/src/probe.rs) | 递归整理组内内容、候选结果、系统剪贴板与真实跨项目操作 |
| CNV-165、166、169、170 | [流程范围检查](../../crates/flow/tests/inspection.rs) | 模型、费用、执行、结果、待更新节点与并行调度 |
| CNV-313、322 至 326 | [图片像素和方向测试](../../crates/media/src/tests/editing.rs)、[原图另存](../../apps/desktop/src/studio/photo.rs)、[裁剪与切片](../../crates/media/src/edit.rs)、[选区](../../apps/desktop/src/studio/crop.rs) | 实机手势、批量传递、音视频、多图、蒙版及参数持久化 |

正式切换前还需对照真实旧项目复验，先备份再用副本导入，确认可恢复原版本、旧账号和原始工程。任何已知会丢数据的差异都应保留为未完成。
