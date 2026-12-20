# 原版验收清单 · 下载、安装与账号关联

基线为 [xingmang-ai-manager 固定提交 79806382](https://github.com/xufei5620/xingmang-ai-manager/tree/798063824c3382a7dc6574ec89616e591c3941f8)。以下为该提交的源码行为，版本号只对该快照有效。此表只记录原版代码要求。Rust 版的实现和验证情况另列，不能凭此表认定已通过。

**原版接入星芒自己的中转站。** 选「当前账号」时，客户端按登录站点和线路填写服务地址、密钥与模型。安装成功、写入配置、实际请求成功是三项独立的验收结果。

## 1. 哪些工具能装，下载源有几个

Windows 和 macOS 首页登记 8 项，其中 7 项可由星芒安装，WorkBuddy 需自行安装。Linux 提供 Claude Code、Codex CLI 和 Grok CLI 这 3 项，向导推荐 Codex CLI。[首页登记](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/src/renderer-v2/registry/tools.ts#L60-L99) · [外部客户端](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/src/renderer-v2/features/tools/external-model.ts#L7-L15) · [Antigravity 平台](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/antigravity-service.ts#L316-L324)

**计数按单个工具在一个平台上的自动安装途径。** 独立下载地址根目录、系统包管理器各算一路。版本清单、校验文件、架构、文件名变体、重定向落点和重试不另计。下表列可用时的尝试顺序，实际可能提前成功或跳过不可用的途径。用户无需手选镜像，账号来源和中转线路另计。

| 工具 | Windows | macOS | Linux |
| --- | --- | --- | --- |
| [Claude Code、Codex CLI](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/catalog.ts#L39-L55) | 各 2 路 npm | 各 2 路 npm | 各 2 路 npm |
| [Grok CLI](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/grok-installer.ts#L436-L450) | 3 路，星芒存储桶 → xAI 两个官方目录 | 2 路 npm | 2 路 npm |
| [Codex 桌面端](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/codex-desktop-service.ts#L3432-L3484) | 3 路，星芒存储桶 → 微软商店（winget）→ OpenAI 离线包 | 2 路，星芒存储桶 → OpenAI 官方包 | 不提供 |
| [Claude Desktop](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/external-client-runtime.ts#L1246-L1289) | 3 路，星芒存储桶 → winget 软件源 → Anthropic 官方 MSIX | 2 路，星芒存储桶 → Anthropic 官方包 | 不提供 |
| [Antigravity CLI](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/antigravity-cli-installer.ts#L29-L47) 和 [Antigravity 桌面端](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/antigravity-desktop-windows.ts#L307-L321) | 各 2 路，星芒存储桶 → Google 官方包 | 各 2 路，星芒存储桶 → Google 官方包 | 不提供 |
| [WorkBuddy](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/external-client-runtime.ts#L995-L1015) | 0 路，自装后检测、关联、打开 | 同 Windows | 不提供 |

[Gemini CLI](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/catalog.ts#L7-L24) 和 [OpenCode](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/external-client-contract.ts#L130-L148) 已下架。保留旧安装和配置，不再显示、安装或跟随账号改写。Gemini 模型和 Antigravity 仍有各自入口。

### 下载顺序和安装校验

- **npm** 涉及 `@anthropic-ai/claude-code`、`@openai/codex` 和非 Windows 的 `@xai-official/grok`。中国大陆或地区未知时先 npmmirror 再 npm 官方，确认在境外时相反。[源顺序](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/npm-registry.ts#L11-L29) · [平台分支](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/platform-capabilities.ts#L107-L116)
- 先向 npm 官方确认版本与 SHA-512，再以官方完整依赖清单核对候选源。官方清单不可读时停止。核对通过后下载到缓存、离线安装并复查版本和安装位置。[版本](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/cli-install-service.ts#L727-L743) · [清单](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/cli-install-service.ts#L1554-L1627) · [离线安装](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/cli-install-service.ts#L1691-L1705) · [复检](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/cli-install-service.ts#L1879-L1901)
- **Windows Grok** 优先用桶中匹配的版本，回退时按 `x.ai`、Google Cloud Storage 顺序查询 stable。先试返回 stable 的目录，再试另一目录，每个目录依次尝试有、无 `.exe` 的文件名。查到 stable 时以它为上限，查不到时仍可下载明确指定或推荐的版本。检查 xAI 签名。[稳定版](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/grok-update.ts#L5-L12) · [文件名](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/grok-installer.ts#L142-L155) · [版本回退](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/grok-installer.ts#L310-L398)
- **Windows 桌面端** 的 Codex 官方清单和包只允许跳回原资源。Claude 官网入口只允许核准的域名及路径，最多跳转 3 次，包需通过 Anthropic 身份和签名检查。Claude 的 winget 路径走软件源，与 Codex 的微软商店路径分开。[Codex](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/codex-desktop-service.ts#L563-L603) · [Claude 跳转](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/claude-desktop-msix-installer.ts#L29-L41) · [签名](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/claude-desktop-msix-installer.ts#L170-L194)
- **macOS 桌面端** 先试星芒存储桶，失败再取各自的官方包，按芯片核对应用身份和签名。该版本的 Codex 桌面端在 Mac 上对应 `ChatGPT.app`。[应用和包](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/macos-desktop-app-installer.ts#L411-L483) · [顺序](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/macos-desktop-app-installer.ts#L1297-L1311)
- **桌面安装包清单**中，Codex 和 Antigravity 会检查上次有效核对时间。超过 24 小时先走其他途径，仍未成功且符合条件时才重试旧清单。桶下载拒绝跳转。[时限](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/desktop-package-bucket.ts#L34-L42) · [重试](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/desktop-package-bucket.ts#L128-L134) · [跳转](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/desktop-package-bucket.ts#L451-L469)

- [Grok CLI 的桶清单](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/grok-bucket.ts#L64-L96)在查询最新版时校验 24 小时有效期，点名的固定版本可以使用上次核对的记录。[Antigravity CLI 的清单](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/antigravity-cli-bucket.ts#L1)超时后不再使用，继续核对官方源。

## 2. 推荐版本和运行环境

默认推荐 [Claude Code 2.1.347](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/cli-verified-versions.ts#L65-L70)、[Codex CLI 0.177.4](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/cli-verified-versions.ts#L92-L96)、[Grok CLI 1.0.112](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/cli-verified-versions.ts#L108-L112)。[版本选择](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/cli-verified-versions.ts#L180-L196)依次看用户指定的版本、是否开启「总是安装最新版」、推荐名单，无推荐才取最新。官方安装器和其他来源的既有 CLI 会标明来源，更新沿用原安装方式。[已有安装](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/src/renderer-v2/features/tools/model.ts#L137-L185)

| 环境 | Windows | macOS | Linux |
| --- | --- | --- | --- |
| [Node.js 和 npm](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/node-runtime.ts#L514-L545) | LTS 安装包有 2 源，境外先试 winget，共最多 3 路 | 2 源，托管 [v24.22.1](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/macos-node-runtime.ts#L50-L62) | 2 源，托管 [v24.22.1](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/linux-node-runtime.ts#L49-L57) |
| [Git](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/git-runtime.ts#L3-L15) | [2.55.0.5](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/git-runtime-install.ts#L19-L31)，[2 源](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/git-runtime-install.ts#L146-L168)，npmmirror 和 Git for Windows 官方发布包 | 通过 Apple 命令行工具系统窗口安装 | 提供 apt 安装指引 |
| [Python](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/python-runtime.ts#L589-L661) | 3.12，2 路，winget → python.org 官方安装包 | 由用户管理 | 由用户管理 |

Node.js 两个包源为 [npmmirror、nodejs.org](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/node-runtime.ts#L214-L225)，与 Git 一样按地区排序。npm 安装所需的 Node.js [最低为 20.0.0](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/versions.ts#L15)，缺失、太旧、版本认不出或 npm 不可用时先准备环境。已装好的官方原生 Claude Code、Codex CLI 可独立运行。Windows Grok 安装无需 Node.js。[准备条件](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/src/renderer-v2/features/tools/runtime-readiness.ts#L37-L87)

所有在用 CLI 都不强制安装 [Python](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/platform-capabilities.ts#L85-L97)。Windows 装好 Claude Code 会接着尝试补装 Git，失败只提示重试，保留 Claude Code 安装成功的结果。[失败处理](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/cli-install-service.ts#L851-L866) · [执行顺序](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/cli-install-service.ts#L1988-L1995)

## 3. 安装前的账号检查

[工具安装与更新](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/ipc/handlers/tools.ts#L73-L84)、[Codex 桌面端](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/ipc/handlers/tools.ts#L145-L150)、[外部客户端](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/ipc/handlers/external-clients.ts#L20-L32)和 [Antigravity](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/ipc/handlers/antigravity.ts#L60-L74) 在主进程检查安装开关和账号。「改用星芒安装」会在卸载旧版前先检查，防止旧版已卸却无法安装新版。[重装保护](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/ipc/handlers/tools.ts#L106-L115)

| 账号判定 | 能否安装 | 能否下载星芒桶中的包 |
| --- | --- | --- |
| 未登录 | 否，提示登录 | 否 |
| 余额大于零，或有可用订阅（包括历史账号） | 是 | 是 |
| 确认余额不足且无可用订阅 | 否，提示充值 | 否 |
| 正在恢复登录、读取失败或读取途中换号，无法确定资格 | 可尝试其他来源 | 否 |

[判定逻辑](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/install-account-gate.ts#L5-L47)先看余额，仅在余额不足且支持订阅时查订阅。启动时最多先等 15 秒恢复会话，余额和订阅各等 10 秒。相同站点、相同账号可复用 5 分钟内的通过结果，换号后不沿用。[超时与复核](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/install-account-gate.ts#L79-L144)

## 4. 账号站点与写入位置

| 登录身份 | 账号后端及站点 | 自动选线顺序 |
| --- | --- | --- |
| 星芒账号 | new-api，`xm.solov.cc`、`xm-direct.solov.cc` | 线路 2 直连 → 线路 1 |
| 历史账号 | sub2api，`api.solov.cc`、`api-direct.solov.cc` | 线路 1 → 线路 2 直连 |

[两个账号站](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/relay-sites.ts#L128-L161)各有「自动、只用线路 1、只用线路 2」三种设置，只在本站选线。[自动优先级](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/relay-sites.ts#L23-L45) · [地址规则](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/relay-sites.ts#L234-L244)。星芒账号的工具可独立于管理工具选线，历史账号跟随应用线路。代码中预留的第三个候选未启用。[工具线路](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/tool-route-controller.ts#L1-L32) · [历史账号](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/relay-sites.ts#L430-L440)

在工具的配置窗口可选「当前账号」「官方账号」「手动填写星芒密钥」，Codex 还可选「DeepSeek 开放平台」。保存时可选模型，已有配置默认合并，高级选项可重置。手填星芒密钥时服务地址仍由站点决定。[来源选项](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/src/renderer-v2/features/tools/ConfigDialog.tsx#L517-L524) · [Codex 专属选项](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/src/renderer-v2/features/tools/ConfigDialog.tsx#L137-L145) · [保存分支](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/src/renderer-v2/features/tools/ConfigDialog.tsx#L438-L461)

下表按「当前账号」列出主要配置，`~` 代表用户主目录。[目录](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/catalog.ts#L182-L189) · [文件](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/config-files-context.ts#L41-L62)

| 工具 | 配置位置 | 核对内容 |
| --- | --- | --- |
| [Claude Code](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/config-files.ts#L3784-L3809) | `~/.claude/settings.json` | `env.ANTHROPIC_BASE_URL` 使用站点根地址，`env.ANTHROPIC_AUTH_TOKEN` 保存密钥，同时写入模型 |
| [Codex CLI 和桌面端](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/src/renderer-v2/features/tools/account-bootstrap.ts#L251-L262) | 默认 `~/.codex/config.toml` 和 `auth.json`，尊重有效的 [CODEX_HOME](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/codex-home.ts#L64-L90) | [TOML](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/config-files.ts#L1696-L1719) 写模型、服务商、`base_url`（站点加 `/v1`）和 Responses 协议，[认证文件](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/config-files.ts#L2320-L2322) 写 `OPENAI_API_KEY`。任一端装好即可关联 |
| [Grok CLI](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/config-files.ts#L3846-L3868) | `~/.grok/config.toml` | 模型表写模型、`api_key`、`base_url`（站点加 `/v1`），[图像接口](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/config-files.ts#L740-L758)也指向中转 |
| [Claude Desktop](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/claude-desktop-paths.ts#L52-L86) | Windows 的本地应用数据或 MSIX 虚拟目录、Mac 的 `~/Library/Application Support` 下的 `Claude-3p` | [配置库](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/claude-desktop-config.ts#L301-L311)含 `configLibrary/_meta.json`、网关配置和 `claude_desktop_config.json`。按 [Claude 地址](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/claude-desktop-config.ts#L106-L126)配置网关、密钥和模型 |
| [WorkBuddy](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/external-tool-config.ts#L12-L32) | 国内版 `~/.workbuddy/models.json`，海外版 `~/.workbuddy-ai/models.json` | 两版都装就各写一份。使用 [Codex 地址](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/external-client-route-service.ts#L641-L652)加 `/chat/completions`。自动关联只追加，发现同名或已有星芒模型就跳过。[写入规则](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/external-tool-config.ts#L210-L231) |
| [Antigravity 两端](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/antigravity-config-file.ts#L35-L41) | 共用 `~/.gemini/config/config.json` | 按本站 [Gemini 网关](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/antigravity-gateway.ts#L116-L148)写 `gateway`、`models`，保留其他设置。使用 Google 官方账号时跳过签发和配置。[安装后处理](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/antigravity-service.ts#L928-L970) |

## 5. 自动关联验收步骤

1. **登录、恢复会话或安装完成后**，核对站点与用户。装到一半退出或换号，跳过本轮关联。安装后只对刚装好的工具安排配置写入，刷新检测结果。[安装后同步](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/src/renderer-v2/features/tools/useToolInstall.tsx#L273-L285)
2. **签发前**先确认能读取现有配置，再复核账号。同步账号密钥后再读配置、线路和安装状态。同步后、扫描后、写入后及回读后都核对账号身份，身份变化即停止。[检查顺序](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/src/renderer-v2/features/tools/account-bootstrap.ts#L506-L601)
3. **选择写入对象**时跳过未安装、检测失败、官方登录、手填密钥、DeepSeek、来源不明或被用户改动的配置。用户点名重写、可确认的旧 Codex 配置修复，以及恢复时的分组、密钥或线路变化单独处理。[选择条件](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/src/renderer-v2/features/tools/account-bootstrap.ts#L341-L462)
4. **写入与复核**时，CLI 先准备临时文件并备份，分批替换，失败则回滚。回滚不完整时提示从备份恢复。回读检查密钥、站点、模型和归属，逐项报告失败。[文件事务](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/config-files-context.ts#L548-L619) · [回读](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/src/renderer-v2/features/tools/account-bootstrap.ts#L487-L497) · [结果](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/src/renderer-v2/features/tools/account-bootstrap.ts#L597-L632)
5. **换线路**时，星芒账号只对能确认归属的配置改地址，保留密钥和模型。旧记录缺失时还要核对当前账号密钥。手填或被改过的配置跳过，已打开的工具可能要重开。[旧记录](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/tool-route-follow-service.ts#L40-L53) · [改写与核对](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/electron/tool-route-follow-service.ts#L113-L211)
6. **外部客户端**须现查已安装、未关联且无检测或配置错误，能确定密钥与模型才自动保存。Claude Desktop 要先退出，WorkBuddy 初次关联可在运行时追加。缺密钥、缺模型或中途换号均跳过。[首次关联](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/src/renderer-v2/features/tools/external-client-auto-connect.ts#L38-L47) · [密钥和模型](https://github.com/xufei5620/xingmang-ai-manager/blob/798063824c3382a7dc6574ec89616e591c3941f8/src/renderer-v2/features/tools/external-client-auto-connect.ts#L90-L120)
