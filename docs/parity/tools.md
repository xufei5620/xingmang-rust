# 本机工具链等价验收

旧版依据取自公开桌面仓库提交 `798063824c3382a7dc6574ec89616e591c3941f8`。路径均相对该仓库根目录。各项按适用平台分别验收，网络、账号和失败场景使用隔离环境与模拟数据。

安装通过需在本机核对程序、版本及实际可用的入口。列出依赖、生成安装计划或收到安装器成功退出码，均不足以判定安装完成。表中状态只记录 Rust 版的迁移进度。

## 工具清单与本机检测

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| TLS-001 | 首页工具清单 | src/renderer-v2/registry/tools.ts#homeToolOrder | 在支持全部工具的电脑上核对 Claude Code、Claude Desktop、Codex CLI、Codex 桌面端、Antigravity 命令行及桌面端、Grok CLI、WorkBuddy，按已安装和可安装分区，各区保持此顺序且无重复。 | 部分实现 |
| TLS-002 | 平台选择 | electron/platform-capabilities.ts#platformCapabilitiesFor | 切换 Windows、macOS、Linux 及处理器架构，核对 Node、Python、各 CLI 和 Codex 桌面端的安装、启动、卸载能力，Linux 不显示桌面端入口。 | 部分实现 |
| TLS-003 | 推荐工具和快捷键 | src/renderer-v2/registry/tools.ts#guideRecommendedToolFor | 无工具时 Windows 和 macOS 推荐 Codex 桌面端，Linux 推荐 Codex CLI。按可见的主工具次序用 Ctrl 或 Command 加数字启动，Linux 隐藏桌面端后不留空号。 | 部分实现 |
| TLS-004 | 首次使用 | src/renderer-v2/features/tools/Home.test.tsx:307 | 新装并已连接的 CLI 未使用过时给出首条命令和可复制的中文建议，新建空目录用建项目示例。安装中或未连接时不显示，关闭后切到下一项。 | 部分实现 |
| TLS-005 | 首次检测 | electron/ipc/handlers/system.ts#registerSystemHandlers | 有上次快照时先填首页，静默启动期不提前启动盘点，缓存结果不发布为本轮完成。真实检测结束后以新结果替换，主动刷新跳过缓存。 | 待迁移 |
| TLS-006 | 缓存下的操作 | src/renderer-v2/features/tools/Home.test.tsx:447 | 登录恢复已完成且密钥无变化时允许从上次快照打开已连接工具。安装、重试、连接等候实测结果，普通重扫期间防止重复操作。 | 待迁移 |
| TLS-007 | 局部读取失败 | src/renderer-v2/features/tools/Home.test.tsx:107 | 让配置读取失败，工具列表与其他分区仍能使用，连接状态显示未知并说明失败原因。单个工具探测失败保留错误和重新检测入口。 | 部分实现 |
| TLS-008 | 并发检测 | electron/system-service.test.ts:6987 | 同时触发多次普通检测只执行一轮，强制重扫另起一轮。安装开始或结束后不复用旧结果，失败后的下次检测能重试。 | 部分实现 |
| TLS-009 | Codex 准备状态 | electron/system-scan-service.ts:1531 | 分别使 Node、npm、桌面端、CLI 探测失败，其余成功结果仍可见。向导将异常标为检测失败，不据此重装。 | 待迁移 |
| TLS-010 | CLI 定位 | electron/tool-installation.test.ts:1452 | 分别准备托管安装、用户 npm、官方原生安装及不在 PATH 的本地命令，识别路径、版本、来源和卸载能力。工具不存在时不虚构已装路径。 | 待迁移 |
| TLS-011 | npm 包定位 | electron/tool-installation.test.ts:955 | Windows 从 npm 入口、用户前缀及包目录定位实际 CLI，不为查根目录运行用户的 npm。包清单超限或入口不符时拒绝作为可执行命令。 | 待迁移 |
| TLS-012 | macOS 原生副本 | electron/tool-installation.test.ts:373 | 对签名、版本清单或目录不符的 Codex 和 Grok 显示无法识别，不执行它们。提供安装星芒副本的入口，不覆盖无法安全还原的既有链接。 | 部分实现 |
| TLS-013 | 地区与来源 | electron/system-scan-service.test.ts:56 | 自动模式复用探测到的地区，首选探测失败时尝试备用来源并限制响应大小。指定镜像策略后按选择排序，手动刷新网络位置重新探测。 | 部分实现 |
| TLS-014 | 离线查新 | electron/system-service.test.ts:956 | 模拟地区探测失败且无地区信息，保留已完成的版本结果，超时项标明此次未检查。已联网时正常等待，未安装工具跳过查新。 | 部分实现 |
| TLS-015 | 单项查新 | electron/ipc/handlers/tools.ts#registerToolHandlers | 分别刷新各 CLI 和 Codex 桌面端，返回当前版、可用版、升级状态和失败原因。查新失败不可显示为已是最新版。 | 部分实现 |
| TLS-016 | 运行状态 | electron/ipc/handlers/config.ts:274 | 重复请求同一工具只检查一次，分别显示运行、未运行、无法判定。查 Codex 时另报桌面端状态，未知工具和超长列表不能触发查询。 | 待迁移 |
| TLS-017 | Gemini CLI 退役 | electron/system-service.test.ts:7566 | 装有旧版 Gemini CLI 时不出现工具卡、安装更新、打开或配置入口，保留程序、密钥和历史备份。兼容快照标为退役且无可用更新。 | 部分实现 |
| TLS-018 | 旧版 Gemini 清理 | electron/system-service.test.ts:7579 | 仅在确认已关闭后撤回旧版星芒写入的集成，保留用户内容。运行中、状态不明或文件损坏时不修改，成功清理后再次启动无重复写入。 | 待迁移 |
| TLS-019 | OpenCode 退役 | electron/external-client-contract.ts#retiredExternalToolIds | 带入旧版 OpenCode 记录，在首页、检查和配置中均无入口。拒绝安装、打开、连接请求，切换线路或更换密钥后原程序和配置仍完好。 | 部分实现 |

## 运行环境

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| TLS-020 | 运行环境卡 | src/renderer-v2/features/tools/Home.test.tsx:2079 | 检测 Node.js、npm、Python 和 Git，npm 缺失在 Node 行提示。只用桌面端时 Node 标为可选，检测失败不当作未装，已提权的 Windows 不预告重复授权。 | 部分实现 |
| TLS-021 | 依赖准备 | src/renderer-v2/features/tools/runtime-readiness.test.ts:62 | 安装 Claude Code、Codex CLI 或非 Windows 的 Grok 时，缺少 npm、Node 缺失、过旧或版本读不出则先准备环境。原生 Windows Grok 和已装的官方原生 Claude、Codex 启动不强求 Node，各 CLI 不以 Python 为前置。 | 部分实现 |
| TLS-022 | 合并环境安装 | src/renderer-v2/features/tools/runtime-readiness.test.ts:163 | 两个工具同时需要 Node 时共用一次准备任务。失败时两者均提示环境步骤失败，工具尚未开始安装。已可用的运行环境不重复安装。 | 部分实现 |
| TLS-023 | Windows Node 来源 | electron/node-runtime.test.ts:1095 | 海外且允许使用时优先可信的系统 winget，缺失、不可用或复检不通过时改走 MSI。中国大陆和未知地区直接尝试镜像包，并可回退官网。 | 部分实现 |
| TLS-024 | Windows Node 验证 | electron/node-runtime.test.ts:248 | 针对 x64、arm64 选有对应 MSI 的稳定 LTS，核对唯一匹配的 SHA-256 和发布者。提权安装前重新核对安装文件，校验失败或拒绝授权时不执行该包。 | 部分实现 |
| TLS-025 | Windows 安装后复检 | electron/node-runtime.test.ts:407 | 核实受保护位置上的 Node 路径、最低版本与签名。安装器返回成功但工具不可用时不能宣告就绪，安装来源失效时允许改用备用来源。 | 待迁移 |
| TLS-026 | Windows 重启 | src/renderer-v2/features/tools/useToolInstall.tsx:139 | 模拟 MSI 返回 3010，停在环境完成步骤并提供重启选择，暂不安装 CLI。仅 PATH 变化时不要求重启。再次安装时跳过已完成的环境步骤。 | 待迁移 |
| TLS-027 | 重启保护 | electron/runtime-install-service.ts:335 | 非 Windows 或仍有安装、卸载、打开任务时拒绝重启。Windows 空闲时经用户选择才发出延迟重启指令，选择等待时不重启。 | 待迁移 |
| TLS-028 | macOS Node | electron/macos-node-runtime.test.ts:149 | 按架构下载固定版本，在产品目录校验摘要、开发者签名和实际版本。验证失败保留旧副本，用户已有合格 Node 时优先使用，版本过旧时本工具切到托管副本。 | 部分实现 |
| TLS-029 | Linux Node | electron/linux-node-runtime.test.ts:140 | 按 x64 或 arm64 下载并核对包摘要、程序版本，在用户数据目录安装且遵循 XDG_DATA_HOME。缺少可信系统 tar、架构不支持或包不合格时不替换旧版。 | 部分实现 |
| TLS-030 | 托管 Node 升级 | electron/runtime-install-service.ts:242 | macOS 和 Linux 安装 CLI 前只刷新正在使用且低于固定版本的托管 Node。替换失败继续用仍可用的旧版，刷新后重新定位 npm，保留用户另装版本。 | 部分实现 |
| TLS-031 | 企业证书兼容 | electron/system-service.test.ts:3943 | 遇到旧版 Node 无法读取企业证书时，在支持的平台由用户确认更换。换完若仍优先命中旧版须说明原因，复检通过且无需重启后才重试原操作。 | 待迁移 |
| TLS-032 | Windows Python | electron/python-runtime.test.ts:164 | 单独安装 Python 3.12，先用可信 winget，再尝试经签名核验的官网稳定包。拒绝重定向或发布者异常的包，已存在可用版时跳过。 | 部分实现 |
| TLS-033 | macOS 与 Linux Python | src/renderer-v2/features/tools/runtime-install-guide.test.ts:46 | 均说明 Python 可选。macOS 提供手动安装说明和对应教程，Linux 给出本机包管理器步骤，不跳转 macOS 教程或启动 Windows 安装器。 | 待迁移 |
| TLS-034 | Windows Git | electron/git-runtime-install.test.ts:155 | 缺少 Git 时按架构取固定版本并核验摘要，普通用户采用用户级安装。镜像失败可回退官方来源，安装器退出成功仍须复检到版本。 | 部分实现 |
| TLS-035 | macOS 与 Linux Git | electron/macos-git-install.test.ts:146 | macOS 已有 Git 时跳过，缺失时只唤起一次 Apple 命令行工具安装窗口。区分用户取消、协议未接受、超时和复检成功，Linux 不提供这项代装。 | 部分实现 |
| TLS-036 | 合装 Git | electron/system-service.test.ts:3519 | Windows 安装 Claude Code 成功后按需补 Git，补装期间说明无法取消。Git 失败提示后续处理，保留已装好的 Claude Code。主安装失败或取消则跳过 Git。 | 部分实现 |

## 安装、升级与取消

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| TLS-037 | 安装资格 | electron/install-account-gate.test.ts:43 | 未登录、可用余额为零且无有效订阅时分别引导登录、充值，账户恢复中先等结果。有可用订阅或正余额可安装，余额未知时允许常规安装但不使用专用存储桶。 | 部分实现 |
| TLS-038 | 安装权限复核 | electron/ipc/handlers/tools.ts:73 | 分别关闭工具安装开关和撤销安装资格，安装、更新、换装都在改动本机前停止。普通卸载不要求安装资格，打开按独立的启动开关判断。 | 部分实现 |
| TLS-039 | 安装队列 | electron/installation-queue.test.ts:152 | 同时安装多个 CLI 时串行执行，打开同一工具等其安装结束，运行环境安装会暂缓各 CLI 的打开。互不依赖的桌面端与 CLI 可并行，前一项失败后释放队列。 | 部分实现 |
| TLS-040 | 重复操作 | electron/system-service.install-cancel.test.ts:251 | 同一 CLI 同一版本双击只装一次，正在安装时另选版本予以拒绝。排队时显示等待，轮到它再报告当前步骤，结束后允许重试。 | 部分实现 |
| TLS-041 | 安装空间 | electron/system-service.disk-space.test.ts:74 | 安装盘空间不足时在下载前给出磁盘空间提示。换装先检查能否装回，空间不足保留现用版本。单纯卸载无需预留重装空间。 | 部分实现 |
| TLS-042 | 安装版本 | electron/cli-verified-versions.test.ts:188 | 默认选择已验证的推荐版，启用跟随最新版则取上游最新发布，显式指定的精确版本优先。切换设置后重新检查下一次安装目标。 | 部分实现 |
| TLS-043 | 指定版本校验 | electron/ipc/parsers/tools.ts#parseCliInstallVersion | 传入具体合法版本时按该版本处理，拒绝 latest、范围或标签。校验失败不发起下载，不把非法版本默认为最新版。 | 部分实现 |
| TLS-044 | 版本提示 | electron/cli-verified-versions.test.ts:233 | 已装较新版本不把降级标成升级，已知故障版提示原因和推荐版本。跟随最新版时平常不提示回退，但命中故障版本范围仍给出处理入口。 | 部分实现 |
| TLS-045 | 更新前版本 | electron/cli-update-history.test.ts:63 | 完成升级后在 14 天窗口内可退回实际旧版。首次安装、同版重装、已换版、过期或旧版有已知问题时不提供这次回退。 | 部分实现 |
| TLS-046 | 重装和降级确认 | src/renderer-v2/features/tools/useToolInstall.tsx:531 | 从卡片菜单重装同一工具，按当前版本策略选择目标。回到更旧的推荐版或退回上次升级前版本须先确认，取消不动现有程序，完成后保留用户配置。 | 部分实现 |
| TLS-047 | 外部安装来源 | src/renderer-v2/features/tools/Home.test.tsx:591 | 已装其他渠道管理的 CLI 时提示由原渠道更新，不旁装 npm 副本。能卸载的官方安装器版 Claude Code 提供换装入口，普通 npm 副本可正常更新。 | 部分实现 |
| TLS-048 | Claude Code 换装 | src/renderer-v2/features/tools/useToolInstall.tsx:104 | 确认要切换的具体版本后先准备环境，卸载前复查网络与安装资格。取消、断网、需重启时保留原件，若已卸后安装取消或失败则复检并允许重新安装。 | 待迁移 |
| TLS-049 | npm 包身份 | electron/catalog.ts#cliCatalog | 核对 Claude Code、Codex CLI、macOS 和 Linux Grok 分别使用 @anthropic-ai/claude-code、@openai/codex、@xai-official/grok，禁止用退役包或同名非官方包替代。 | 部分实现 |
| TLS-050 | npm 官方清单 | electron/system-service.test.ts:2267 | 安装前核对官方包名、精确版本、SHA-512 和直接依赖锁定值，拒绝重定向或清单不符。官网不可用时停止安装，不能跳过验证直接使用镜像。 | 部分实现 |
| TLS-051 | npm 镜像回退 | electron/system-service.test.ts:2310 | 模拟镜像主机与官网不同但依赖树一致，允许使用。改动任一依赖版本或完整性值即拒绝该来源，所有来源失败时不替换已装工具。 | 部分实现 |
| TLS-052 | 安装目录和脚本 | electron/cli-install-service.ts:1272 | macOS、Linux 使用与 Node 分离的用户托管目录。Windows 普通权限沿用可用的用户全局目录，提权时仅用受保护目录。用户 npm 配置不可改写安装源或脚本策略。 | 部分实现 |
| TLS-053 | 本机程序包完整性 | electron/cli-native-package.test.ts:83 | 对内嵌、提升到上层和别名形式的本机包均可识别。模拟 npm 正常退出却漏装对应平台程序或只留下空目录，拒绝替换原件并尝试可用备源。 | 部分实现 |
| TLS-054 | 下载进度 | electron/system-service.download-stall.test.ts:105 | 卡片显示步骤、来源和等待时间。连续 3 分钟没有进度才判停滞，持续有进度的下载最多等 30 分钟。休眠和无法取到进度不误判为卡住。 | 部分实现 |
| TLS-055 | 换源边界 | electron/system-service.in-place-update.test.ts:316 | 网络异常或新暂存目录短暂占用可重试下一来源。磁盘满、现用目录被占用或拒绝写入时停止换源，保留本机原因并提示处理。 | 部分实现 |
| TLS-056 | 托管安装事务 | electron/system-service.test.ts:2396 | 在暂存目录完成安装、版本和入口校验后再替换。替换后复检失败恢复旧目录，恢复也失败须保留恢复材料并明确提示，清理短暂失败不撤销已验证的新版本。 | 部分实现 |
| TLS-057 | Windows 普通权限更新 | electron/system-service.in-place-update.test.ts:353 | 先在下载副本中核对平台包，未通过则原目录不变。开始写现用目录后拒绝取消，若转到另一来源重新下载则恢复可取消状态。 | 部分实现 |
| TLS-058 | Windows Grok 来源 | electron/grok-installer.test.ts:628 | 优先取符合版本条件的星芒存储桶包，索引失效、版本不符或文件不合格时再试 xAI。指定版本回退仍须核对 xAI 发布者与程序版本，取消后不换源。 | 部分实现 |
| TLS-059 | Windows Grok 恢复 | electron/grok-installer.test.ts:817 | 整体更新 grok、agent 与版本记录，替换至最终复检期间不接受取消。复检失败还原三项，模拟中断后下次安装应恢复未完成的事务。 | 部分实现 |
| TLS-060 | macOS Grok | electron/cli-install-service.ts#inspectVerifiedDarwinGrokPostInstall | 从官方 npm 包安装后核对实际命令、签名、版本和受控副本。修复缺失或指向旧版的 agent 入口，不覆盖无关文件，复检失败恢复原有入口。 | 部分实现 |
| TLS-061 | Linux Grok | electron/system-service.test.ts:3212 | 运行所需安装步骤后将实际程序与已核验的平台包逐字节比对，确认可从终端执行。内容不符则还原命令并报告失败。 | 部分实现 |
| TLS-062 | 取消和进度 | electron/system-service.install-cancel.test.ts:158 | 排队中取消只移除该项，下载中取消停止当前请求且不再换源。环境准备、提交及收尾等不可取消时说明原因，等待实际任务结束再显示最终状态。 | 部分实现 |
| TLS-063 | 安装后关联 | src/renderer-v2/features/tools/useToolInstall.tsx:273 | 安装成功后在同一任务内关联当前账号并复检。期间换账号或退出时不沿用旧账号写入，密钥未写成则只报告程序安装结果。 | 部分实现 |
| TLS-064 | 终检重试 | src/renderer-v2/features/tools/useToolInstall.tsx:265 | 让安装本身成功、首页刷新失败，显示已安装但状态尚未获取。重试只触发重新检测，不能再启动安装器或误报已经还原。 | 待迁移 |
| TLS-065 | 中断残留 | electron/system-service.install-leftovers.test.ts:64 | 模拟上次中断留下的安装临时目录，后续成功安装后在空闲时清理已识别残留。Windows 提权时跳过本轮未验证权限的缓存目录，清理失败不影响安装结果。 | 待迁移 |

## 卸载和终端命令

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| TLS-066 | 卸载确认 | src/renderer-v2/features/tools/useToolInstall.tsx:486 | 仅对支持的已装工具提供自动卸载。确认后删除程序并保留配置和历史，取消不操作。卸载已完成但刷新失败时提示重新检测，不让用户重复卸载。 | 部分实现 |
| TLS-067 | npm 卸载权限 | electron/tool-installation.ts#cliUninstallCapability | 托管 npm 或普通用户自己的 npm 安装可按来源卸载。提权窗口遇到用户级包时转交普通权限窗口并提示随后复检，不在高权限下执行用户脚本，也不提前显示卸载完成。 | 待迁移 |
| TLS-068 | 多份安装 | electron/cli-uninstall-service.ts:469 | 准备同名多份安装，每轮删除后重新定位并按来源复核，若最后仍有副本则报告剩余位置。未装时返回未安装，不删除共享 npm 根目录或邻近工具。 | 待迁移 |
| TLS-069 | 原生 Claude Code | electron/claude-native-uninstall.test.ts:213 | 对 Windows 可执行文件及 macOS、Linux 标准版本链接只移除确认属于本工具的命令和版本文件。保留用户配置及无关文件，占用导致的残留列出再清理。 | 待迁移 |
| TLS-070 | 原生 Codex CLI | electron/tool-installation.ts:256 | 已核验的 macOS 独立安装提示手动移至废纸篓，不能一键删掉整个 Codex 主目录。无法确认布局时不编造卸载命令。 | 待迁移 |
| TLS-071 | 原生 Grok | electron/cli-uninstall-service.ts:317 | Windows 按实际用户目录或托管目录核对 grok 和 agent，macOS、Linux 按已验证链接与版本目录操作。检测到异常目标停止删除，保留设置并说明后续手动处理。 | 待迁移 |
| TLS-072 | 卸载残留 | electron/uninstall-leftovers.test.ts:120 | 点击清理后仅处理这次卸载记录过且复核身份未变的文件，保留同名替换文件、共享文件、重新安装正在使用的程序。删除失败时保留可重试清单。 | 部分实现 |
| TLS-073 | Windows 终端可用性 | electron/windows-cli-shell-access.test.ts:387 | 普通用户安装后确保命令目录可用，仅在对应 cmd 入口存在时清理已识别的 npm PowerShell 包装脚本。保留手写脚本、系统 PATH 和执行策略，提权时不触碰用户可写目录。 | 待迁移 |
| TLS-074 | macOS 与 Linux 命令 | electron/windows-cli-shell-access.test.ts:543 | macOS 核对托管工具所需的登录终端配置，不覆盖不支持的 shell。Linux 安装和卸载后同步命令入口，最后一个托管工具移除后撤回自身添加的初始化行。 | 待迁移 |
| TLS-075 | 系统卸载指引 | src/renderer-v2/features/tools/UninstallGuide.tsx#buildUninstallGuide | Windows 的 Claude Desktop、WorkBuddy 提供系统卸载步骤。macOS 还包括 Codex 桌面端，按实际应用名称和系统或个人应用程序目录提示退出、移除、再检测。Linux 不给这些入口。 | 部分实现 |

## 项目与打开工具

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| TLS-076 | 启动前核对 | src/renderer-v2/features/tools/useToolLaunch.ts:118 | 从首页、托盘和快捷键打开前检查探测结果、安装和配置。尚未安装或检测失败给出相应原因，未连接引导配置，损坏文件优先给修复入口。 | 待迁移 |
| TLS-077 | 等待账号同步 | src/renderer-v2/features/tools/useToolLaunch.ts:91 | 点击正在更换密钥的工具后仅该工具等待，关联成功重读配置并自动打开，失败或超过三分钟提示重试。期间切换账号则旧请求失效。 | 待迁移 |
| TLS-078 | 工作目录选择 | electron/ipc/handlers/launch.ts:219 | 用户可选择目录或新建项目。首次自动创建失败则解释并弹出选择器，先前已创建但没打开成功时重用该目录。关闭选择器不启动。 | 部分实现 |
| TLS-079 | 新建目录回退 | electron/documents-fallback.test.ts:211 | 优先在文档目录新建项目。创建或试写因权限受阻时改在用户目录创建并告知位置，清掉本次生成的空目录。磁盘满时保留原错误，不悄悄换盘。 | 部分实现 |
| TLS-080 | 记住目录 | src/renderer-v2/features/tools/useToolLaunch.ts:321 | 首页、托盘和数字快捷键使用相同的已选项目，可另选或新建。旧目录已删除时提示后回到选择器，macOS 访问受限时提示授权，不误报目录消失。 | 待迁移 |
| TLS-081 | 敏感目录 | electron/workspace-guard.test.ts:204 | 选主目录、盘根、桌面、系统目录或工具配置目录时先说明影响，可新建、更换或继续。系统及工具配置目录每次确认且不记住，普通项目不重复询问。 | 部分实现 |
| TLS-082 | 启动目录防护 | electron/provider-launch-service.ts:460 | 确认继续在敏感目录打开时，不自动添加目录信任或生成项目说明。普通目录若带有 Claude 项目设置或无法确定其内容，则保留 Claude 自己的信任提示。 | 部分实现 |
| TLS-083 | 项目说明 | electron/provider-launch-service.ts:504 | 普通项目无 CLAUDE.md、AGENTS.md、GEMINI.md 且未生成过时，写入一次中文 AGENTS.md。用户已删或自带说明时不覆盖，生成失败仍可打开。 | 部分实现 |
| TLS-084 | 目录可写性 | electron/ipc/handlers/launch.ts:361 | Windows 在受保护目录试写遭拒时提供另选、新建或继续，取消后不报已打开。只读磁盘仍可打开并提示只读，探测超时不冒充权限错误。 | 部分实现 |
| TLS-085 | 非 Windows 只读项目 | electron/provider-launch-service.ts:702 | macOS、Linux 的普通项目不可写时仍打开工具并在首页提示，试写后不遗留文件。敏感目录已提示过时不额外探写。 | 待迁移 |
| TLS-086 | 工作区配置覆盖 | electron/workspace-config-overrides.test.ts:227 | 分别载入 Claude 项目或管理员设置、Codex 项目设置，提示可能覆盖当前账号的项及对应处理方式。仅记录字段名，不暴露字段值，不改项目设置。 | 部分实现 |
| TLS-087 | 启动去重 | electron/system-service.test.ts:4278 | 相同工具、目录和模式连点只开一次，目录或模式变化不并为同一次。等待选择目录或排队时换账号，旧请求不得打开工具。 | 部分实现 |
| TLS-088 | Windows 终端 | electron/provider-launch-service.ts:579 | 在含空格和特殊字符的目录打开已识别命令，目录按原值传递。提权时只使用可信命令与净化环境，终端保留彩色输出，未自定 Python 编码时使用 UTF-8。 | 部分实现 |
| TLS-089 | macOS 终端 | electron/system-service.test.ts:4316 | 在 Terminal 中打开已核验的绝对命令和所选目录，JavaScript 工具可借助托管 Node，保留用户终端自己的 PATH。终端打开但命令未启动时报告实际失败。 | 待迁移 |
| TLS-090 | Linux 终端 | electron/linux-terminal.test.ts:450 | 尝试桌面对应终端及系统备用终端，以一次性启动文件确实执行为成功条件。无法启动可换下一个，已派发但迟迟未执行时避免重复开窗并回收文件。 | 待迁移 |
| TLS-091 | Claude 启动环境 | electron/system-service.test.ts:6909 | 使用星芒配置时排除继承的 Claude 密钥、目录和模型覆盖，切回官方账号时保留用户自己的设置。内部日志隐藏主目录和密钥。 | 部分实现 |
| TLS-092 | Codex CLI 启动参数 | electron/tool-installation.test.ts:1420 | 对支持关闭后台服务的版本使用相应参数，旧版保持兼容，不向不支持的命令添加新参数。 | 部分实现 |
| TLS-093 | 使用时防休眠 | electron/cli-keep-awake.test.ts:32 | Claude Code 和 Grok 正在执行或等待权限时阻止自动休眠，允许屏幕熄灭。最后一项结束、超时或退出时释放，Codex 按自身机制运行。 | 待迁移 |

## 配置入口与账号切换

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| TLS-094 | 配置来源 | src/renderer-v2/features/tools/ConfigDialog.tsx:520 | 打开各 CLI 配置，可选择当前账号、对应工具官方账号和手动密钥。两张 Codex 卡共用配置且另有 DeepSeek 来源。没有改动时点完成仅关闭窗口。 | 部分实现 |
| TLS-095 | 密钥选择 | src/renderer-v2/features/tools/key-selection.test.ts:18 | 当前账号可保留同站的现有密钥、自动准备或选择其他可用密钥。分页读全后按名称和分组去重，显示掩码和分组，失效选择需重选，刷新不全给出提示。 | 部分实现 |
| TLS-096 | 自动配置 | src/renderer-v2/features/tools/ConfigDialog.tsx:390 | 选自动准备并点检测及保存，写入后用实际配置列出模型。若落盘成功但取模型失败，明确区分两步结果，避免重复写入。 | 部分实现 |
| TLS-097 | 手填密钥 | electron/ipc/handlers/config.ts:77 | 粘贴带空白或零宽字符的密钥后规范化再检测，拒绝掩码及无有效内容的异常输入。仅明确留空且存在可复用的同站密钥时允许沿用。 | 部分实现 |
| TLS-098 | 手动模型校验 | src/renderer-v2/features/tools/ConfigDialog.tsx:364 | 用手填密钥检测出模型后才能选可用项，改动密钥使旧结果失效。模型不在新列表或只剩不可用分组时阻止写入并引导更换。 | 部分实现 |
| TLS-099 | 摘要和主动读取 | electron/config-files.merge.test.ts:1490 | 首页、检测及备份预览不返回明文密钥或官方登录令牌。仅在配置页主动点读取当前密钥时针对选定工具取值，预览模式不读取本机秘密。 | 部分实现 |
| TLS-100 | 配置目录 | electron/config-directory.test.ts:21 | 高级面板展示实际路径、未创建标记并支持复制和打开目录。仅 Codex 跟随有效的 CODEX_HOME，缺失不自动创建，文件冒充目录或链接重定向时拒绝打开。 | 部分实现 |
| TLS-101 | 配置来源归属 | electron/tool-config-ownership.test.ts:115 | 同站同工具且密钥确属当前账号才标记匹配。手动来源跨重启保留，即使密钥属于当前账号也不自动接管。账号变更或外部编辑后重新判断。 | 部分实现 |
| TLS-102 | 外部修改 | src/renderer-v2/features/tools/Home.test.tsx:1230 | 外部修改密钥、切到别站或被 CC Switch 接管时分别提示，提供改回当前账号或保留现状的适用操作。保留后按手动配置处理，主动切换来源后清除此选择。 | 部分实现 |
| TLS-103 | 配置冲突 | electron/config-files.conflict.test.ts:56 | Claude 已启用冲突的云服务、Codex 旧配置选择器妨碍启动或 Grok 自定义列表排除当前模型时说明冲突并给出处理入口，不静默覆盖。 | 部分实现 |
| TLS-104 | 一键切换 | electron/ipc/handlers/config.ts:164 | 改用当前账号先核对登录，切回官方允许不登录星芒。相同工具同方向连点只切换一次，反方向同时点击须等本次结束，失败后可重试。 | 部分实现 |
| TLS-105 | 切换前备份 | electron/account-source-switch.test.ts:37 | 先创建可恢复备份，再切到当前账号并自检。优先沿用当前站点可用模型或上次切走前的选择，备份失败时不改配置或偏好。 | 部分实现 |
| TLS-106 | 切换回滚 | electron/account-source-switch.ts#judgeSwitchCheck | 在切换后分别模拟未配置、配置、凭据、分组、模型和协议错误，恢复原文件及原有来源偏好。回滚本身失败时提示去备份页面恢复。 | 待迁移 |
| TLS-107 | 切换未验证 | electron/account-source-switch.test.ts:66 | 遇网络故障、服务维护、限流或额度不足时保留已写配置并分别说明状态。429 不误报余额用完，服务不可用与分组无可用通道分开判断。 | 待迁移 |
| TLS-108 | 切回官方 | electron/account-source-switch.test.ts:136 | 切回各工具官方来源时不向中转发自检。存在登录、未登录和无法判断分别提示，切换中途失败恢复备份，仅在确有需要时提醒重开相应工具。 | 部分实现 |
| TLS-109 | 手动保存提示 | src/renderer-v2/features/tools/useToolAccountActions.ts:198 | 通过配置框保存时报告文件写入结果，不将保存标为连接自检通过。刷新失败仍说明配置已保存并只建议重新检测。 | 部分实现 |
| TLS-110 | 运行中实例 | electron/account-source-switch.test.ts:191 | 切换后按实际运行状态提示重开，Codex CLI 和桌面端分别列出。均关闭则不提示，运行状态无法读取时使用条件式提醒。 | 待迁移 |
| TLS-111 | 官方额度 | electron/official-account-usage.test.ts:63 | Codex 使用 ChatGPT 登录时，两张卡可查看套餐和额度，并手动刷新。按实际窗口长度显示剩余百分比、重置时间及额外窗口，缺值不猜测、不展示原始凭据。 | 待迁移 |
| TLS-112 | 模型切换 | src/renderer-v2/features/tools/model-filter.test.ts:48 | 从任一 Codex 卡切换模型服务，默认项排在当前密钥实测可用的其他厂商模型之前，排除不兼容项。仅有 GPT 或空列表时给出权限说明，不虚构候选。 | 部分实现 |
| TLS-113 | 启动前模型检查 | electron/tool-model-check.test.ts:31 | 仅对当前账号配置检查模型，同一配置每天最多查一次，换账号、密钥或模型后立即重查。列表超时或为空仍可打开，旧账号的迟到结果不得改配置。 | 部分实现 |
| TLS-114 | 模型失效及更新 | electron/tool-model-check.test.ts:266 | 启动时仅对明确退役且账号已不提供的模型先备份再替换，Claude 优先同系列。普通缺失模型在打开前询问，用户自选模型不因默认版更新自动更换。 | 部分实现 |
| TLS-115 | 菜单同步 | electron/config-files-picker-refresh.test.ts:56 | 可用模型改变后只更新星芒管理的 Claude 菜单及 Codex 模型目录。保留自定义菜单、路径、注释与手选默认值，文件并发变化时回滚本次目录写入。 | 待迁移 |

## 工具专属配置

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| TLS-116 | Claude Code 合并 | electron/config-files.merge.test.ts:47 | 保存 settings.json 后地址、密钥、模型和必要的拒绝项生效，重复保存不叠加。用户设定的语言、保留期、权限、状态行和无关设置保留。 | 部分实现 |
| TLS-117 | Claude 官方凭据 | electron/system-service.test.ts:590 | 切到中转前移存 Claude Console 官方密钥，移存失败即停止。后续写入失败时恢复原密钥，切回官方时还原，恢复失败明确告知。 | 待迁移 |
| TLS-118 | Claude 官方设置 | electron/config-files.official-switch.test.ts:91 | 由官方或其他中转切入当前账号再切回，恢复原有模型和其他来源配置，仅撤回星芒加入的字段和菜单，不把星芒凭据带到官方。 | 部分实现 |
| TLS-119 | Claude 命令确认 | electron/official-credential-service.test.ts:270 | 切回官方后若仍有跳过确认设置，询问是否恢复逐条确认。选择保留不改配置，选择恢复先备份再改，已回答不反复询问，写入失败下次可重试。 | 待迁移 |
| TLS-120 | Claude 写入边界与署名 | electron/config-save-service.test.ts:547 | 两个开关独立生效。当前账号下先备份再局部修改，其他来源仅记住偏好供下次使用。备份失败不改配置或开关，保留用户自定字段。 | 待迁移 |
| TLS-121 | 编辑器登录提示 | electron/config-save-service.test.ts:274 | 向已使用过的 VS Code 和 Cursor 补入 Claude Code 登录页设置，预览模式不写。用户主动删除后再次保存或启动不强行补回。 | 待迁移 |
| TLS-122 | Codex 合并 | electron/config-files.merge.test.ts:895 | 在实际 Codex 根目录成组保存 config.toml 和 auth.json，保留已有自定义提供方标识和无关设置，补齐连接字段。两张 Codex 卡重新读取同一份结果。 | 部分实现 |
| TLS-123 | Codex 流式传输 | electron/config-files.merge.test.ts:1026 | 在 GPT 和其他厂商模型间切换，星芒管理的 WebSocket 开关随模型切换，其他模型用普通流式传输。切换线路不擅自改变传输选项。 | 部分实现 |
| TLS-124 | Codex 官方登录 | electron/config-files.official-codex.test.ts:180 | 在 ChatGPT 和当前账号间往返，分别恢复保存过的登录和配置。中转期间只用相应密钥，官方期间去掉中转覆盖，缺少快照时回到干净的官方默认配置。 | 部分实现 |
| TLS-125 | Codex 来源兼容 | electron/config-files.official-codex.test.ts:447 | 切回官方后按需给原中转表名保留兼容映射，用户自建同名表、注释和其他提供方不被覆盖。重新切入中转时不写官方别名。 | 部分实现 |
| TLS-126 | Codex 旧配置修复 | electron/tool-config-ownership.test.ts:962 | 识别写进内置保留名而被忽略的中转配置，两张卡均提示修复。自动修复仅限可证明属于当前账号的配置，密钥不同则禁止自动接管。 | 待迁移 |
| TLS-127 | Codex 默认设置 | electron/config-files.merge.test.ts:568 | 新建当前账号配置时应用防睡眠、后台服务、沙箱和更新检查默认值，保留已明确选择的自定义值，已不受推荐版本支持的旧设置仅撤回自身写入部分。 | 部分实现 |
| TLS-128 | Codex 权限迁移 | electron/config-files.template.test.ts:173 | 仅对可识别为旧模板写入的特定权限组合执行一次完整访问迁移。用户已收窄或迁移后重新选择的值不再覆盖，官方及其他来源配置不扩权。 | 待迁移 |
| TLS-129 | Codex 模型目录 | electron/config-files.template.test.ts:813 | 生成目录文件后才写引用，模型清单无变化不重写。用户另指定目录时保留，缺失或不可读时只撤回自身引用，切到官方后不残留星芒目录引用。 | 待迁移 |
| TLS-130 | DeepSeek 来源 | electron/deepseek-platform.ts#deepSeekCodexModels | 仅 Codex 提供 DeepSeek 开放平台，可打开固定的密钥创建页面。可选 deepseek-flash 和 deepseek-v4-pro，默认前者，明确费用由 DeepSeek 结算。 | 部分实现 |
| TLS-131 | DeepSeek 验证 | electron/config-save-service.test.ts:186 | 单独验证不写盘，正式保存重新验证。仅原配置已是 DeepSeek 时留空可复用，密钥失效、余额不足或服务不可达分别提示且不改原配置。 | 部分实现 |
| TLS-132 | DeepSeek 配置往返 | electron/config-files.deepseek.test.ts:53 | 保存后通过 Responses 接入并使用独立模型目录。在 DeepSeek、当前账号、ChatGPT 间往返恢复各自的推理强度、模型与登录，已有用户自定义提供方不被清除。 | 部分实现 |
| TLS-133 | Grok 模型及路由 | electron/config-files.merge.test.ts:807 | 更新当前默认模型表和对话标题、图像等相关入口，保留其他 TOML 设置。补齐缺省视频工具选项，允许用户已有的选项继续生效。 | 部分实现 |
| TLS-134 | Grok 官方模式 | electron/config-files.official-switch.test.ts:1135 | 切回 Grok 官方登录时撤回指向相应中转线路及旧别名的表，保留无关设置。再次切到当前账号恢复可用模型，检测官方登录仅用非敏感状态。 | 部分实现 |
| TLS-135 | 终端提醒和状态行 | electron/config-files.merge.test.ts:200 | 在具备条件的环境安装工具提醒和 Claude 状态行，保留用户已有钩子和 Codex 通知命令。切回官方只撤回自身项目，缺少必要运行环境不阻止保存主配置。 | 待迁移 |
| TLS-136 | 提醒修复 | electron/system-service.test.ts:4467 | 程序迁移或 Grok 使用的终端改变后识别失效提醒，自动修复仅针对当前账号自己的配置。手动修复先备份再检查，缺少 Node 的 Windows Grok 仍能使用，补齐后可启用提醒。 | 待迁移 |
| TLS-137 | 长期嘱咐 | electron/standing-instructions.test.ts:36 | 向Claude Code、Codex CLI 和 Grok CLI 保存同一段长期说明，重复保存只改标记区，清空恢复原文。Codex 优先已有 AGENTS.override.md，逐工具报告写入失败，全部失败保留上次偏好。 | 部分实现 |
| TLS-138 | 中文回复偏好 | electron/config-files.template.test.ts:613 | 新建或补齐当前账号的 Codex、Grok 配置时按需放置中文回复说明。存在用户说明则不覆盖，主动删除后不重复生成，切回官方保留原有说明。 | 部分实现 |

## 配置写入、备份与恢复

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| TLS-139 | 读取缓存 | electron/system-service-config-read-cache.test.ts:56 | 短时间反复打开未变配置减少重复读盘。外部编辑、新增登录文件、本机保存、来源记录变化、切账号或站点后立刻刷新，不用旧值覆盖新状态。 | 待迁移 |
| TLS-140 | 并发保存 | electron/tool-config-ownership.test.ts:270 | 查询模型过程中切账号、换站、替换本地文件或改变模型，旧请求停止提交。手动写入和后台同步串行，登记来源失败时保留原文件和原来源。 | 部分实现 |
| TLS-141 | 配置路径核对 | electron/config-files-context.test.ts:87 | 遇硬链接、越界目录、超限文件时拒绝更新。Windows 文件只读与 macOS、Linux 配置归 root 的权限错误分别说明，原文件保持完整。 | 部分实现 |
| TLS-142 | 多文件原子恢复 | electron/config-files.merge.test.ts:1112 | 在自定义 Codex 根目录模拟后续文件提交失败，恢复已换入的配置、登录和快照。短暂锁定有限重试，再次写入前复核身份，不覆盖并发替换的新文件。 | 部分实现 |
| TLS-143 | 损坏文件修复 | src/renderer-v2/features/tools/useToolAccountActions.ts:118 | 配置损坏时普通合并拒绝写入，立即修复先备份再按原登录来源处理。Codex 仅 auth.json 损坏时保留可读的 TOML、连接与信任，修复期间两张卡共用忙态。 | 待迁移 |
| TLS-144 | 损坏密钥归属 | electron/config-save-service.test.ts:665 | 需重建不可解析文件且想沿用密钥时，用当前账号的来源记录或本机已签发记录核对。其他账号或归属不明时不得把原密钥发去验证。 | 待迁移 |
| TLS-145 | 重置确认 | src/renderer-v2/features/tools/ConfigDialog.tsx:644 | 高级面板重置须二次确认，取消后保留原设置。确认后先备份再按选定来源重建，备份失败不写，保留历史记录和可恢复的登录资料。 | 待迁移 |
| TLS-146 | 备份管理 | electron/backups.test.ts:238 | 为在用 CLI 手动创建、列出、检查及删除备份。摘要和预览脱敏，区分当前账号、其他来源、无密钥及未标记的旧备份，损坏条目可识别但不允许还原。 | 待迁移 |
| TLS-147 | 自定义根目录备份 | electron/backups.test.ts:94 | 在非默认 CODEX_HOME 做 v2 备份再恢复，文件回到正确根目录。旧 v1 Codex 备份只在默认根恢复，Claude、Grok 不受其影响，旧 Gemini 备份保留在盘上但不恢复。 | 待迁移 |
| TLS-148 | 恢复前快照 | electron/backups.test.ts:416 | 恢复前备份现状并验证清单、内容和路径，恢复时还原原本缺失的文件状态。中途失败回退已提交项，保留并发替换的新文件，回退也失败时保留恢复副本。 | 部分实现 |
| TLS-149 | 恢复来源同步 | electron/ipc/handlers/backups.ts#registerBackupHandlers | 恢复后同步密钥归属和官方登录标记，Claude 官方密钥随来源还原。期间切账号不沿用旧归属，落盘成功后来源登记失败只告警，不误报恢复失败。 | 待迁移 |
| TLS-150 | 启动补齐 | electron/tool-config-ownership.test.ts:723 | 旧模板仅补当前账号配置的缺省项，先备份，不改用户选项。工具可能运行时延后，退出后重试。备份失败不提前标完成，换账号后不继续旧任务。 | 待迁移 |
| TLS-151 | 迁移旧上下文设置 | electron/codex-config-migration.test.ts:40 | 按实际 Codex 根目录一次性迁移旧的上下文限制，活动文件和来源快照同步，保留其余设置。任一替换失败恢复原件并允许下次重试，用户后加的限制不反复移除。 | 待迁移 |
| TLS-152 | 线路跟随 | electron/system-service.route-follow.test.ts:178 | 自动线路尚未确定时保留当前地址，确定后更新符合条件的工具，保留密钥和模型。识别旧直连地址，换账号或配置被外部修改时终止过期迁移。 | 部分实现 |

## Codex 桌面端

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| TLS-153 | Windows 安装识别 | electron/codex-desktop-service.test.ts:955 | 合并当前用户的应用包、开始菜单和进程结果，版本查询失败不抹去独立安装证据。探测不完整时标为未知，其他用户装过不阻止本用户首次安装。 | 部分实现 |
| TLS-154 | 稳定版与测试版 | electron/codex-desktop.test.ts:36 | 稳定版和测试版共存时优先选稳定版，更新稳定版不关闭测试版。只装测试版时允许识别，桌面包附带的 codex.exe 不计作独立 CLI。 | 部分实现 |
| TLS-155 | Windows 版本检测 | electron/codex-desktop-service.test.ts:459 | 独立查询官方和国内包，展示可比较的较新版本与各自错误。仅官方领先时不把国内版本标成可安装，版本未变化时按实提示并视情况引导去商店。 | 部分实现 |
| TLS-156 | Windows 安装来源 | electron/codex-desktop-service.ts:3389 | 先尝试可用的新鲜存储桶包，其次微软商店，再试 OpenAI 离线包。明确没有商店就跳过，仅因索引过期被跳过的存储桶可在最后重试，不以旧包降级。 | 部分实现 |
| TLS-157 | 包身份与续传 | electron/codex-desktop-service.test.ts:702 | 中断下载后从同一资源续传并显示累计进度。官网重定向离开原资源、返回网页、存储桶内容与索引不符时拒绝安装并清理本次临时文件。 | 部分实现 |
| TLS-158 | Windows 包验证 | electron/codex-desktop.test.ts:329 | 核对 MSIX 包族、发布者、签名、处理器架构和版本下限。任一不符拒绝交给系统，安装器结束后以当前用户实际的安装版本为准。 | 部分实现 |
| TLS-159 | Windows 安装授权 | electron/codex-desktop-appx.test.ts:98 | 普通安装成功不申请额外权限，仅命中特定授权错误时使用一次系统授权。拒绝、换用户或安装文件变化时停止，不重复提权。 | 待迁移 |
| TLS-160 | 安装进度与取消 | electron/codex-desktop-install-cancel.test.ts:59 | 排队及下载阶段取消后停止且不换源，区分用户取消和网络超时。关闭程序并交给系统安装后不假报已取消，显示阶段、等待时间或实际百分比。 | 部分实现 |
| TLS-161 | 进程关闭范围 | electron/codex-desktop.test.ts:462 | 更新、重开、重置、卸载仅处理当前用户和会话中的目标包，先请求正常退出，超时只处理仍符合身份的原进程。跳过后来出现或身份变化的进程。 | 待迁移 |
| TLS-162 | 打开或重开 | src/renderer-v2/features/tools/codex-desktop-open.test.ts:5 | Windows 已运行时询问切到现有窗口还是重启，未运行直接启动。macOS 已打开时仅前置窗口，不提供不受支持的自动重启。 | 待迁移 |
| TLS-163 | 启动结果 | electron/codex-desktop-service.test.ts:288 | Windows 显示等待窗口的耗时，超时、网络验证失败、系统拒绝、已知故障版本采用不同指引。窗口出现后切换中文的等待单独显示，不再误报程序没打开。 | 待迁移 |
| TLS-164 | 重置应用 | electron/codex-desktop-service.ts:3632 | 仅 Windows 可重置已确认的目标应用包，先处理其占用进程。缺失时引导安装，无法确认或系统重置失败时提示转到系统设置，不能当作配置重置。 | 待迁移 |
| TLS-165 | Windows 卸载 | electron/codex-desktop-service.ts:3577 | 确认后卸载当前用户对应包并复检，确认不存在才报成功。复检失败、仍有原包或结果不明确时提示处理，不影响 CLI 和独立配置。 | 待迁移 |
| TLS-166 | macOS 安装检查 | electron/codex-desktop-service.test.ts:2201 | 支持 Intel 和 Apple 芯片，Rosetta 下按实际芯片选包。首次识别不完整时复检，已核验的安装保持不动。未知架构提供教程，Linux 不安装、不打开。 | 部分实现 |
| TLS-167 | macOS 应用辨认 | electron/macos-desktop-app-installer.test.ts:1097 | 按系统版本和架构选兼容的官方发布，识别 ChatGPT.app 形式的 Codex。遇旧聊天程序或无关同名应用不替换，系统过旧时给出升级要求。 | 部分实现 |
| TLS-168 | macOS 独立打开 | electron/system-service.test.ts:5057 | 没有 Node、npm 和 CLI 也能打开已验证的桌面端。使用选定 CODEX_HOME，项目目录消失时仍可不带目录启动，系统交接失败不能报已运行。 | 待迁移 |
| TLS-169 | macOS 更新入口 | src/renderer-v2/features/tools/Home.tsx:1171 | 已安装时有新版显示目标版本，无新版时显示检查更新并强制重扫。不能用无效果的重新安装代替版本检查。 | 待迁移 |
| TLS-170 | 桌面语言 | electron/system-service.locale.test.ts:182 | 选择中文或跟随系统后立即保存并复查。未运行及 macOS 显示待下次打开生效，Windows 运行中按流程重开。损坏的配置保持不变，不丢失自定义项和凭据。 | 待迁移 |
| TLS-171 | 中文生效判断 | electron/system-service.locale.test.ts:226 | Windows 未选过且安装正常、具有中文资源时默认中文。明确跟随系统、功能停用或资源不支持时不开启中文补丁，显式选择后运行时切换失败应报告且可重试。 | 待迁移 |
| TLS-172 | 目录权限 | electron/system-service.locale.test.ts:361 | 配置页展开时读取语言和当前工作目录权限，允许核对并信任选定目录。改变信任后 Windows 已运行实例重开，macOS 保存等待生效，不改其他目录。 | 待迁移 |
| TLS-173 | 旧版权限选择器 | electron/codex-desktop-state.test.ts:20 | 识别旧版异常状态，原子修正需要迁移的权限选择字段，保留已明确设置的选项与其他数据。没有文件或已迁移时不重复改动。 | 待迁移 |

## macOS 桌面应用安装与更新

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| TLS-174 | 安装包来源 | electron/macos-desktop-app-installer.test.ts:1611 | 对 Codex、Claude Desktop、Antigravity 按实际芯片取星芒存储桶中的对应包，校验不通过转官方。索引超过一天优先厂商，厂商不可达才考虑仍符合条件的旧索引。 | 部分实现 |
| TLS-175 | 应用完整性 | electron/macos-desktop-app-installer.test.ts:330 | 确认安装包中的应用标识、开发者签名和系统安全核验均通过，目录结构异常、版本不兼容时停止。系统应用程序目录不可写时在用户目录安装，不提升权限。 | 部分实现 |
| TLS-176 | 跨卷安装 | electron/macos-desktop-app-installer.test.ts:464 | 跨磁盘安装时先复制到隐藏临时位置再改名，复制失败清理本次残缺副本。已有或复制期间出现的同名应用不被覆盖。 | 待迁移 |
| TLS-177 | 更新前检查 | electron/macos-desktop-app-update.test.ts:100 | Codex 和 Claude Desktop 仅在新版本更高且当前应用在可替换位置时给出更新。发现运行中须经用户确认才请求关闭，其他用户进程或无法正常退出时停止。 | 部分实现 |
| TLS-178 | 原位更新 | electron/macos-desktop-app-installer.test.ts:651 | 退出后复核现有版本，若应用已自行更新则停止覆盖。换入前允许取消，开始替换后不再取消。失败时放回旧版，回退失败在下次尝试优先恢复。 | 部分实现 |
| TLS-179 | 更新后重开 | src/renderer-v2/features/tools/useDesktopAppUpdate.ts:34 | 更新完成或失败后复检，只重开本次由星芒关闭的应用。系统拒绝管理应用时提供设置入口，保留失败原因供查看，不把原来关闭的应用主动打开。 | 部分实现 |

## 外部客户端、Claude Desktop 与 WorkBuddy

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| TLS-180 | 外部客户端盘点 | src/renderer-v2/features/tools/external-model.test.ts:18 | Windows、macOS 分别展示两个在用外部客户端的安装、版本、运行、连接和来源，区分程序检测失败与配置读取失败。第三方已配好可以打开，不标成当前账号，Linux 不列卡。 | 部分实现 |
| TLS-181 | 缓存与刷新 | electron/external-client-runtime.test.ts:394 | 普通扫描短期复用成功结果，主动重扫必须获得点击后的新结果。安装或打开后作废相关缓存，不能以未完成的旧扫描覆盖新状态，检测不确定不缓存成未安装。 | 部分实现 |
| TLS-182 | Windows 身份验证 | electron/external-client-runtime.test.ts:240 | 只读核对注册信息、当前用户应用包和可信发布者，不启动程序来探测。单个卸载记录不可读不影响其他已核验客户端，签名或路径异常时不给可用状态。 | 部分实现 |
| TLS-183 | macOS 身份验证 | electron/external-client-runtime.test.ts:1812 | 核对系统及个人应用程序目录中的受支持应用，按应用标识、发布者及系统验证判断。打开前重新验证目标，拒绝异常签名和 root 启动。 | 部分实现 |
| TLS-184 | 外部客户端打开 | electron/external-client-runtime.test.ts:1015 | 同一客户端重复打开只交接一次，与自身安装互相等待先到的操作，不被其他工具安装阻塞。Windows 通过系统外壳打开，macOS 交给已验证的应用。 | 待迁移 |
| TLS-185 | 外部连接选项 | electron/ipc/handlers/config.ts:102 | 允许选择当前账号密钥、借用已配置工具的有效同站密钥或手动填写。保存前复核来源、模型及账号未改变，拒绝掩码密钥和退役工具。 | 待迁移 |
| TLS-186 | 初次自动关联 | src/renderer-v2/features/tools/useToolInstall.tsx:337 | 首次安装或登录同步结束后，对满足条件且从未连接的客户端尝试自动配置。跳过无可用密钥、无适用模型或账号已变的请求，失败保留确认连接入口。 | 部分实现 |
| TLS-187 | 连接复检 | electron/external-client-service.test.ts:185 | 保存后从实际客户端文件重新读取并核对本次选择的模型，未安装、未配置、官方模式或凭据归属不明时不携带保存的密钥请求。写入与自检失败分别说明。 | 部分实现 |
| TLS-188 | 外部客户端线路跟随 | electron/external-client-service.route-follow.test.ts:105 | 只改可确认由当前账号管理的连接地址。运行中延后并显示待切换，退出后复核再同步。期间客户端另存或用户修改时不覆盖，保留其他协议和模型。 | 待迁移 |
| TLS-189 | 借用密钥更换 | electron/external-client-service.key-follow.test.ts:161 | 来源工具完成换钥后才同步借用方，手填或来自别的工具的密钥保持不变。新密钥不支持对应模型时不替换该项，出现运行中的客户端按其写入规则处理。 | 待迁移 |
| TLS-190 | Windows Claude Desktop 安装 | electron/external-client-runtime.test.ts:1457 | 按支持架构优先核验存储桶包，条件不满足时尝试系统安装组件，缺少组件或失败后可回退 Claude 官网。复检已装或无法确认时不盲目再装，成功以实际检测为准。 | 部分实现 |
| TLS-191 | Claude Desktop 包检查 | electron/claude-desktop-msix-installer.test.ts:203 | Windows 核对官方跳转、MSIX 包族、Anthropic 签名、架构与下载内容，拒绝不匹配包。排队或下载可取消，交给 Windows 后说明不可取消。 | 部分实现 |
| TLS-192 | macOS Claude Desktop 安装 | electron/macos-desktop-app-installer.test.ts:982 | 根据系统版本和真实芯片选取兼容安装包，核对官方包大小、摘要及应用身份。存储桶提供 PKG 时先核对安装包签名，只取经验证的 Claude 应用。 | 部分实现 |
| TLS-193 | Claude Desktop 组件 | electron/claude-desktop-code-seed.test.ts:408 | 按桌面应用指定的版本与架构补齐其需要的 Claude Code 程序，复用完整副本。缺失官方摘要、空间不足或程序已运行时跳过，辅助组件失败不阻塞打开客户端。 | 待迁移 |
| TLS-194 | Cowork 工作区 | electron/claude-desktop-workspace-seed.test.ts:149 | 有可用清单、已确认额度和足够空间时仅补缺少的工作区缓存，核对大小和摘要，不覆盖已解包的工作区。无可用清单或受限时不下载。 | 待迁移 |
| TLS-195 | Cowork 虚拟机程序 | electron/claude-desktop-vm-code-seed.test.ts:154 | 对需要的虚拟机组件按对应架构核对官方校验值，镜像不符可回退官方。程序架构不符、无固定版本或空间不足时不放置文件。 | 待迁移 |
| TLS-196 | Claude Desktop 策略 | electron/claude-desktop-policy.test.ts:19 | 在 Windows 和 macOS 检测机构托管的推理配置。存在强制策略、策略不明或无法可靠读取时停止接管，独立应用行为偏好不误判成推理限制。 | 部分实现 |
| TLS-197 | Claude Desktop 配置 | electron/claude-desktop-config.test.ts:95 | 创建并激活独立的星芒配置，保留用户现有配置、元数据和开发者设置。再次保存复用原配置，提交前策略变化或文件并发修改则停止，提交中断恢复整组文件。 | 部分实现 |
| TLS-198 | Claude Desktop 模型 | electron/external-client-service.test.ts:710 | 仅列可用于该客户端的 Claude 模型，用户选择排第一，其他模型通过启动检查后才加入。额外模型检查失败保留首选项，换账号立即停止旧操作。 | 部分实现 |
| TLS-199 | Claude Desktop 模型同步 | electron/external-client-service.test.ts:788 | 新增可用模型时提示重新保存，客户端已关闭时才从受管菜单移除退役模型，不能把菜单清空。运行中仅提示待同步，保留官方及用户配置。 | 待迁移 |
| TLS-200 | Claude Desktop 官方登录 | electron/claude-desktop-config.test.ts:1070 | 切回 Claude 账号只改变登录方式并保留星芒配置，再切回当前账号时复用原配置并应用现线路。原密钥已失效或配置缺失则打开连接窗口重新保存。 | 待迁移 |
| TLS-201 | Claude Desktop 外部接管 | electron/claude-desktop-config.test.ts:1199 | 当前使用 CC Switch 配置时提示一键恢复或保留。恢复重新指向自己的有效配置且不删除他人配置，已归当前账号或用户选择保留后不反复提示。 | 待迁移 |
| TLS-202 | WorkBuddy 自行安装 | src/renderer-v2/features/tools/Home.tsx:1330 | 未安装时说明需自行安装，仅提供重新检测，无代装或下载按钮。安装后回到窗口可单独检测并自动关联，安装动作不被误记为由星芒完成。 | 部分实现 |
| TLS-203 | WorkBuddy 两种版本 | electron/external-client-runtime.test.ts:850 | 识别国内版及海外 WorkBuddy AI，包括双版本、非系统盘或用户应用程序目录。核对各自的程序及发布者，显示实际安装版本和运行状态。 | 待迁移 |
| TLS-204 | WorkBuddy 自动连接 | src/renderer-v2/features/tools/external-client-auto-connect.test.ts:83 | 账号密钥同步完成后每账号每次识别的安装仅尝试一次。已启动或只含用户自建模型也可追加，用户已删除本账号配置时不反复补回，无可靠选项时留给手动连接。 | 待迁移 |
| TLS-205 | WorkBuddy 写入 | electron/external-tool-config.test.ts:471 | 分别备份并写入已装版本对应的 models.json，保留用户模型、顺序、能力和可见列表。双版本均已关联才报全部连接，不迁移无关的 CodeBuddy 配置。 | 部分实现 |
| TLS-206 | WorkBuddy 协议 | electron/external-tool-config.test.ts:195 | 使用完整 Chat Completions 地址，按模型标识合并或追加条目。拒绝不支持的 Responses 选项，目标文件异常或提交前已变化时保留原件。 | 部分实现 |

## Antigravity 命令行与桌面端

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| TLS-207 | 平台和入口 | electron/antigravity-service.test.ts:248 | 仅在检测确认支持的 Windows 和 macOS x64、arm64 上分别展示 agy 命令行和桌面应用，Linux 或未知芯片不出现卡片，不触发下载。 | 部分实现 |
| TLS-208 | 独立操作与共享状态 | src/renderer-v2/features/tools/Home.tsx:1419 | 两张卡分别显示程序是否安装，未装可安装、已装可打开，进度只落在被点的卡上。共享当前账号或 Google 官方选择，切换时两张卡都防重复，不提供未实现的升级或卸载按钮。 | 部分实现 |
| TLS-209 | 安装与打开条件 | electron/ipc/handlers/antigravity.ts#registerAntigravityHandlers | 分别核对命令行和桌面端的安装、启动开关。安装检查资格，改用当前账号先确认登录，切回 Google 官方不要求星芒登录，未知目标或来源拒绝处理。 | 待迁移 |
| TLS-210 | Windows 命令行 | electron/antigravity-cli-installer.test.ts:259 | 核对 Google 清单、架构、摘要和签名后把 agy.exe 安装在用户目录并尝试加入用户 PATH。存储桶不符改用官方，PATH 写入失败保留已装程序，提权会话不写入用户目录。 | 部分实现 |
| TLS-211 | macOS 命令行 | electron/antigravity-cli-installer.test.ts:464 | 按芯片解开官方归档，核对布局、程序架构和 Google 签名。存储桶不合格时可尝试官方，异常归档或错误架构不能替换原有命令，保持用户链接和目录不动。 | 待迁移 |
| TLS-212 | Windows 桌面端 | electron/antigravity-desktop-windows.test.ts:203 | 使用当前用户安装器并核对 Google 签名和内容未变。支持 ARM，提权会话在下载前停止。安装器退出后复查预期位置的程序，缺失则报未安装完成。 | 部分实现 |
| TLS-213 | 桌面端来源 | electron/antigravity-desktop-windows.test.ts:391 | 优先新鲜且匹配的存储桶包，不符合时向 Google 获取。过期索引先试官方，不可达方可回退旧索引。下载取消后不换源，不打断已经执行的系统安装器。 | 部分实现 |
| TLS-214 | macOS 桌面端 | electron/macos-desktop-app-installer.test.ts:1416 | Intel 和 Apple 芯片按真实架构选 Google 发布，拒绝错误芯片、版本、大小或开发者身份。系统和用户应用程序目录中的已安装副本均可识别。 | 部分实现 |
| TLS-215 | 安装和配置分开 | electron/antigravity-service.test.ts:499 | 程序落地后再获取当前账号设置，取密钥或写入失败仍显示已安装并说明关联失败。程序未装成、关闭应用或期间换账号时不替旧账号写设置。 | 部分实现 |
| TLS-216 | 配置范围 | electron/antigravity-config-file.test.ts:144 | 命令行和桌面端同读用户目录下的 .gemini/config/config.json。只合并 gateway 和 models，保留其他字段及顺序，重复保存无变化时不写，损坏或重定向的文件不覆盖。 | 部分实现 |
| TLS-217 | 原有网关恢复 | electron/antigravity-service.test.ts:1324 | 接管前备份用户自己的网关和模型区块，保存备份失败即停止。切回官方时恢复原区块，用户已另配则不覆盖，恢复失败保留备份和先前选择供重试。 | 部分实现 |
| TLS-218 | 旧版设置迁移 | electron/antigravity-service.test.ts:1727 | 识别旧版 Windows 用户环境或 macOS gateway.sh 中星芒写入的配置，按需转入共享文件并撤回旧值。已有用户网关不覆盖，旧值未清除时不能宣告切回官方成功。 | 待迁移 |
| TLS-219 | 切回 Google | electron/antigravity-service.test.ts:1897 | 切回官方后两张卡同步，打开前撤回自身设置并排除继承的星芒网关，保留用户自建网关。官方模式安装不签发新密钥，也不后台跟随账号或线路。 | 部分实现 |
| TLS-220 | 当前账号与线路 | electron/antigravity-service.test.ts:1548 | 当前账号模式仅对可识别的受管网关跟随变化。换账号后更新对应密钥，同一账号换已确定的线路只改地址。期间切账号或切回官方时放弃过期写入。 | 部分实现 |
| TLS-221 | 命令行工作目录 | src/renderer-v2/features/tools/antigravity.test.ts:102 | 启动 agy 复用已选目录或另选，原目录已消失则重新选择。敏感目录需确认，取消选取或期间换账号时不启动、不写配置。 | 待迁移 |
| TLS-222 | 命令行启动 | electron/antigravity-service.test.ts:1398 | 打开前确认 agy 存在且通过签名检查。Windows 在目标目录打开 PowerShell，macOS 由程序读取共享文件，启动文件不包含密钥。签名异常不得配置或启动。 | 待迁移 |
| TLS-223 | 桌面端启动 | electron/antigravity-service.test.ts:636 | Windows 缺少应用时先提示安装，已运行且仍用本次设置时前置窗口。运行中设置已改变则提示先关闭，即使重复点击也不能误报新设置已生效。 | 待迁移 |
| TLS-224 | macOS 应用启动 | electron/antigravity-service.test.ts:840 | 核对 Google 应用包及其内部主程序，验证不通过不写配置也不启动。仅前置由本工具启动且配置一致的运行实例，其他实例提示关闭后重开。 | 待迁移 |
| TLS-225 | 桌面端中文 | electron/antigravity-service.test.ts:902 | 对本次启动的桌面进程应用中文，已运行窗口不重复启动处理。词表或本机资源不可用时仍按原语言打开，无法确认目标进程时不改其他程序，退出后释放相关资源。 | 待迁移 |
