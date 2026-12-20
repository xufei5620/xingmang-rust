# 桌面与应用维护

以旧版公开仓库提交 `798063824c3382a7dc6574ec89616e591c3941f8` 的当前界面和宿主行为为准。每行描述 Rust 版应通过的验收场景。旧入口保留跳转，已下线功能只验收隐藏、数据兼容和必要的恢复行为。冻结的旧版回滚界面不作为新增入口。

在隔离的测试目录中使用模拟账号、网络、更新包和系统操作。涉及付费、清除数据或重启的场景以模拟服务和可还原的测试设备验收，不接触生产环境。来源行号指向上述提交，状态不代表已在目标平台运行。

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| DSK-001 | 发行包与站点 | electron/package-site.test.ts:6 | 分别启动两站安装包。登录入口和下载页只对应所属站点，未标记或标记损坏时使用星芒站。 | 待迁移 |
| DSK-002 | 单实例与唤起 | electron/main.ts:960 | 连续从桌面启动两次，只留下一个实例并唤起原窗口。重复的开机自启请求不会把窗口抢到前台。 | 待迁移 |
| DSK-003 | 系统文件关联 | electron/main.ts:970 | 在应用未启动和已启动时双击画布项目。Windows、Linux 接收启动参数，macOS 接收打开文件事件。就绪后转给画布，已有实例不重复开主窗口。 | 待迁移 |
| DSK-004 | 外部链接入口 | electron/external-deep-links.test.ts:20 | 冷启动收到的有效链接能等到窗口就绪。系统重复投递只处理一次，过期请求不再执行。 | 待迁移 |
| DSK-005 | 邀请与支付返回 | src/renderer-v2/features/app/useDeepLinks.ts:47 | 未登录时邀请进入注册，已登录时只提示并可复制邀请码。支付返回只定位订单并查询结果，坏链接提示错误。 | 待迁移 |
| DSK-006 | 启动页与恢复 | src/renderer-v2/features/app/useAppBoot.ts:21 | 延迟设置、平台、会话和更新状态读取，期间展示启动页。启动失败可重试，期间发生的账号变更优先于晚到的旧快照。 | 待迁移 |
| DSK-007 | 未登录欢迎页 | src/renderer-v2/features/app/useAppBoot.ts:53 | 预置已有工具配置再以未登录状态启动，仍显示欢迎页并原样保留工具配置。可自行登录或查看使用步骤。 | 待迁移 |
| DSK-008 | 欢迎页能力 | src/renderer-v2/features/auth/Welcome.tsx:91 | 验证登录、注册、步骤、协议、隐私和外观入口。历史站包不提供新注册，低配设备停止昂贵动画。 | 待迁移 |
| DSK-009 | 协议阅读 | src/renderer-v2/features/auth/LegalDocument.tsx:24 | 从欢迎页或设置打开协议和隐私政策，显示排版内容，空内容有说明，读取失败可重试，返回后原界面可继续操作。 | 待迁移 |
| DSK-010 | 启动提醒 | src/renderer-v2/features/app/startup-notice.test.ts:89 | 重复收到同一检查的结果只保留最新一张。不同检查分开展示，非紧急提示等引导结束后再出现，无异常不报错。 | 待迁移 |
| DSK-011 | 主导航顺序 | src/renderer-v2/registry/shell.ts:16 | 主栏依次进入首页、创作、记录、遥控、插件，再进入教程、检查、反馈与客服。当前项高亮，页面标题和个人中心分页随之变化。 | 部分实现 |
| DSK-012 | 固定入口 | src/renderer-v2/features/shell/Shell.test.tsx:164 | 缩短窗口并滚动菜单，设置、账号卡和有权限时的充值入口仍可见。无应用内充值权限时隐藏充值入口。 | 待迁移 |
| DSK-013 | 侧栏折叠与窄窗 | src/renderer-v2/features/shell/Shell.tsx:319 | 宽窗收起侧栏后重开保留偏好。窄窗默认图标栏，展开浮层后切页、点外侧或按 Esc 收起，不改宽窗偏好。 | 部分实现 |
| DSK-014 | 历史入口兼容 | src/renderer-v2/features/app/useAppNavigation.ts:119 | 从旧导航请求打开安装卸载、备份、更新、精选、外接工具、技能，分别落到首页、设置对应卡片或插件对应栏目。侧栏不重复列旧页。 | 部分实现 |
| DSK-015 | 创作入口兼容 | src/renderer-v2/features/app/useAppNavigation.ts:125 | 从教程进入视频剪辑时转到创作的视频项目，从全局搜索打开作品库时定位到作品列表。直接打开画布仍唤起独立窗口。 | 部分实现 |
| DSK-016 | 受限入口 | src/renderer-v2/features/app/useAppNavigation.ts:128 | 未登录进入需账号的页面时引导登录，恢复登录中提示稍候。恢复暂时失败时保留登录态并自动重试。 | 待迁移 |
| DSK-017 | 多次定位 | src/renderer-v2/features/app/useAppNavigation.ts:100 | 连续两次从其他位置跳转到同一设置行、教程章、个人中心分页或日志页，两次均到达指定内容，已在检查页时开始检查会重查。 | 待迁移 |
| DSK-018 | 后退历史 | src/renderer-v2/features/app/useAppNavigation.ts:23 | 跨页后按 Windows 或 Linux 的 Alt+左箭头、macOS 的 ⌘[ 返回。跳过不可访问页，同页刷新不叠加记录，个人中心返回文案指向实际来源。 | 部分实现 |
| DSK-019 | 焦点与读屏 | src/renderer-v2/features/shell/Shell.tsx:546 | 键盘可跳到正文，切页播报新页名并将焦点移入正文。打开的弹窗或已聚焦的正文输入框不会被抢焦点。 | 部分实现 |
| DSK-020 | 滚动位置 | src/renderer-v2/features/shell/Shell.tsx:592 | 长页面滚动后切走再返回，内容加载完能恢复原位置。用户已滚动或按搜索定位到指定行时停止恢复旧位置。 | 部分实现 |
| DSK-021 | 侧栏账号摘要 | src/renderer-v2/features/shell/Shell.test.tsx:98 | 分别模拟登录恢复、余额读取失败、余额为零和余额不足。展示占位、可重试的未知金额、真实零值和低余额提醒，历史账号有来源标记。 | 待迁移 |
| DSK-022 | 状态栏与角标 | src/renderer-v2/features/shell/Shell.tsx:790 | 核对检查结果、Node.js、当前账号、余额、已装数量和应用版本。点对应入口到检查、账号、充值、首页或版本卡，遥控开启时才显示遥控状态。 | 待迁移 |
| DSK-023 | 网络位置 | src/renderer-v2/features/shell/network.test.ts:44 | 状态栏只显示国家或未知，悬停可查看有效公网地址。点击刷新，旧扫描晚返回也不会覆盖新结果。 | 待迁移 |
| DSK-024 | 离线提示 | src/renderer-v2/features/shell/online-status.test.ts:12 | 模拟系统断网、连续本机连接失败、代理要求认证和网络门户拦截，显示对应恢复建议。单次业务错误不误报断网，断网时保留最近余额信息。 | 待迁移 |
| DSK-025 | 后台工作入口 | src/renderer-v2/features/shell/Shell.test.tsx:408 | 开始可后台运行的任务后切换页面，侧栏出现可返回任务页的状态提示。回到任务页或任务结束时隐藏。 | 待迁移 |
| DSK-026 | 命令面板唤起 | src/renderer-v2/features/shell/Shell.tsx:525 | 点击顶栏搜索或按 Ctrl+K、⌘K 打开面板。正文按斜杠聚焦页内搜索，编辑文字、选菜单、输入法组字或弹窗占用快捷键时不抢焦点。 | 部分实现 |
| DSK-027 | 命令模式与排序 | src/renderer-v2/features/shell/Shell.tsx:160 | 空查询优先展示常用操作和最近访问页。输入半角或全角大于号仅列操作与工具，斜杠仅列页面，切换筛选保留查询词。 | 部分实现 |
| DSK-028 | 命令匹配 | src/renderer-v2/features/shell/command-search.test.ts:206 | 用旧页名、常用说法和多个关键词搜索。所有词都匹配，教程标题命中优先并限制条数，当前账号或平台不可用的项目不出现。 | 部分实现 |
| DSK-029 | 命令执行 | src/renderer-v2/features/shell/Shell.tsx:462 | 从面板启动检查、切主题、打开帮助，或按工具状态选择安装、配置、打开。选择结果后面板关闭，同一目标的重名结果不重复展示。 | 部分实现 |
| DSK-030 | 命令键盘操作 | src/renderer-v2/features/shell/Shell.tsx:825 | 用上下键循环选择，Home、End 到首尾，回车执行所选项，Esc 关闭。长列表随选择滚动，选中项始终可见。 | 部分实现 |
| DSK-031 | 教程搜索延迟 | src/renderer-v2/features/shell/Shell.tsx:421 | 延迟加载教程正文，其他命令仍可选。回车等待中的首次教程查询只在原查询有效时跳转，换词或关闭取消跳转。无结果时可带词去教程搜索。 | 待迁移 |
| DSK-032 | 全局快捷键 | src/renderer-v2/features/settings/SettingsPage.tsx:107 | 打开快捷键说明，核对设置、按编号打开工具、缩放、全屏和关弹窗操作。编号上限随平台实际工具变化，macOS 显示本机组合键。 | 待迁移 |
| DSK-033 | 公告与帮助 | src/renderer-v2/features/shell/Shell.tsx:782 | 登录后顶栏铃铛可打开公告并表示未读状态，退出后隐藏公告。帮助入口仍可进入客服操作。 | 待迁移 |
| DSK-034 | 公告未读记录 | src/renderer-v2/features/shell/newapi-announcements.test.ts:29 | 切换账号后已读和已经通知的状态互不混用。旧列表首次迁入不把过期消息全报为新消息，坏记录不影响阅读。 | 待迁移 |
| DSK-035 | 公告展示与失败 | src/renderer-v2/features/shell/Announcement.test.tsx:94 | 分别打开富文本、Markdown 和损坏公告。正常内容可读，未许可链接、外部图片和越界样式不生效，读取失败可重试且不把原始错误展示给用户。 | 待迁移 |
| DSK-036 | 活动提醒 | src/renderer-v2/features/shell/promo-announcements.test.ts:129 | 模拟有截止日期的新活动、今天不再提醒和跨日重启。按北京时间判断有效期，已确认或过期活动不再提醒，后台同一活动每天至多提醒一次。 | 待迁移 |
| DSK-037 | 活动与充值 | src/renderer-v2/features/shell/Announcement.test.tsx:172 | 有优惠档位时展示各档并标出优惠最大的一档，点击带入对应金额。无充值权限仍可阅读活动，不提供可执行的充值操作。 | 待迁移 |
| DSK-038 | 首次与后续窗口布局 | electron/window-preferences.test.ts:24 | 在小屏和大屏首次启动，窗口适配工作区且标题栏可操作。调整位置、大小和最大化状态后重启，恢复用户布局，包括负坐标副屏。 | 待迁移 |
| DSK-039 | 显示器变更 | electron/window-preferences.test.ts:137 | 运行时拔掉副屏或提高系统缩放，失联窗口移回可见屏幕，过大窗口缩到可操作范围。仍能拖动的跨屏布局不被强制居中。 | 待迁移 |
| DSK-040 | 原生标题栏 | electron/window-presentation.test.ts:30 | 在三平台切换外观和缩放。macOS 原生窗口按钮对齐顶栏，Windows 窗口控制区颜色高度跟随，Linux 图标能正常显示。 | 待迁移 |
| DSK-041 | macOS 菜单 | electron/window-presentation.test.ts:119 | 应用、编辑、显示和窗口菜单使用中文。⌘W 关闭当前窗口，设置和检查更新带回主窗口，缩放命令仅修改聚焦的主界面。 | 待迁移 |
| DSK-042 | 启动时显示 | electron/login-launch.test.ts:50 | 手动启动显示主窗口。开机启动只有在能从托盘或菜单栏找回时才隐藏，首次显示或等待期结束后再启动延后的检测、更新任务。 | 待迁移 |
| DSK-043 | 关闭选择 | electron/window-lifecycle.test.ts:50 | 默认询问隐藏、退出或取消。仅勾选记住并作出有效选择才保存，下次按已选行为执行。连点关闭只弹一次，保存失败仍执行本次选择。 | 待迁移 |
| DSK-044 | 托盘缺失 | electron/application-tray.test.ts:291 | 注入托盘创建失败、空图标、菜单更新失败或图标消失，仍可访问主窗口。临近隐藏时失去托盘也不能让窗口消失。 | 待迁移 |
| DSK-045 | Linux 无托盘桌面 | electron/linux-tray-host.test.ts:35 | 模拟桌面无状态图标宿主或无会话总线，报告无托盘，设置中不可选择隐藏，关闭时能退出且不会留不可见窗口。 | 待迁移 |
| DSK-046 | 隐藏与继续工作 | electron/window-lifecycle.test.ts:37 | 安装过程中缩到托盘，任务继续且独立画布保持打开。窗口状态保存卡住时仍能在限定时间内完成隐藏。 | 待迁移 |
| DSK-047 | 首次隐藏提示 | electron/main.ts:3533 | 首次缩到托盘时告知如何找回，Windows 可在系统提示未成功时使用托盘气泡。成功提示后下次不再重复。 | 待迁移 |
| DSK-048 | 托盘操作 | electron/application-tray.ts:321 | 打开托盘菜单，检查打开主窗口、启动已安装工具、充值、版本更新、设置和退出。无工具时显示不可点的空状态，禁用工具不能启动。 | 待迁移 |
| DSK-049 | 托盘快照 | electron/application-tray.test.ts:526 | 余额未知和零分别显示。余额读取超过十五分钟后标出时效，订阅存在才显示，菜单和悬停提示随最新数据及时间刷新。 | 待迁移 |
| DSK-050 | 托盘图标与点击 | electron/application-tray.ts:501 | Windows、Linux 单击图标显示主窗口，macOS 单击打开菜单。双击可唤起主窗口，退出后旧菜单操作不再生效。 | 待迁移 |
| DSK-051 | 托盘外观 | electron/application-tray.test.ts:394 | Windows 切换任务栏明暗色后图标保持可辨，缺少对应资源可回退。macOS 使用菜单栏模板图标，Linux 不套用 Windows 图标。 | 待迁移 |
| DSK-052 | 托盘遥控与防休眠 | electron/application-tray.test.ts:671 | 开启遥控后托盘可关闭，配置齐全但未开启时可开启。防休眠原因有变化时同步更新，切换失败不提前显示成功。 | 待迁移 |
| DSK-053 | 阻止自动睡眠 | electron/install-keep-awake.test.ts:69 | 下载应用更新和安装工具重叠时保持唤醒，全部完成、取消、失败或达到上限后释放。系统拒绝防休眠不阻塞安装。 | 待迁移 |
| DSK-054 | 后台节省内存 | electron/renderer-release.test.ts:40 | 长期隐藏且确认空闲后才释放界面资源。最小化、工作未结束、状态未知或有未复制的反馈草稿时保留现场。 | 待迁移 |
| DSK-055 | 后台恢复 | electron/renderer-release.test.ts:120 | 释放后从托盘唤起，待界面就绪再投递积压的导航和提醒，每项只处理一次。恢复失败可再次唤起重试，旧失败不会中断新恢复。 | 待迁移 |
| DSK-056 | 退出确认 | electron/quit-blocking-tasks.test.ts:345 | 安装与流式回复同时进行时请求退出，先确认安装，再按当时仍在进行的回复确认。选择等待即取消退出，普通工具启动不触发安装警告。 | 待迁移 |
| DSK-057 | 画布退出顺序 | electron/window-lifecycle-canvas.test.ts:34 | 有未保存画布时退出应用，先让画布保存或取消。取消后主窗口保持原位，单纯隐藏主窗口不触发画布退出。 | 待迁移 |
| DSK-058 | 系统关机 | electron/window-lifecycle.test.ts:654 | 在退出询问或待安装更新期间模拟 Windows 会话结束和 macOS 关机，不再弹确认或启动安装器。必须完成的清理有等待上限。 | 待迁移 |
| DSK-059 | 卡死与恢复 | electron/window-responsiveness.test.ts:43 | 模拟界面无响应，同一窗口一次仅一条提示。恢复后自动撤下，用户选择重载才执行，已关闭窗口不再操作。 | 待迁移 |
| DSK-060 | 界面崩溃 | electron/renderer-crash-recovery.test.ts:38 | 一分钟内首次崩溃自动恢复原页，第二次不再回到故障页，第三次先询问。拒绝重载后再次主动打开窗口仍可恢复。 | 待迁移 |
| DSK-061 | 进程异常退出 | electron/unexpected-exit.test.ts:71 | 允许自动恢复时首次异常退出会重开，十分钟内再次异常不循环重启。下次显示脱敏摘要，原来在托盘的实例保持隐藏。 | 待迁移 |
| DSK-062 | 启动异常 | electron/startup-failure.test.ts:36 | 模拟磁盘已满、文件被占用及安装不完整，显示对应中文建议。可复制排障信息，原始用户名、个人路径和密钥不外露。 | 待迁移 |
| DSK-063 | 外链与窗口隔离 | electron/main.ts:523 | 从主窗口尝试任意新窗口、非应用页面导航或近似白名单外链时被拒绝。允许的外链交给系统，不能在主窗口加载外部站点。 | 待迁移 |
| DSK-064 | 系统设置权限 | electron/platform/ipc.test.ts:35 | 从非主窗口、子页面或无效调用上下文请求修改系统设置，或传入未知选项，均拒绝且设置不变。日志不包含入参原文。 | 待迁移 |
| DSK-065 | Linux 启动身份 | electron/linux-launch-guard.test.ts:5 | 普通用户启动正常。以 root 或代其他账号启动时拒绝并给出中文说明，不能以其他用户身份改写个人配置。 | 待迁移 |
| DSK-066 | Linux 输入法 | electron/linux-ime.test.ts:14 | 在 Wayland 和 X11 中输入中文，可组字和提交。显式指定的输入方式保留，切换输入法不误触全局快捷键。 | 待迁移 |
| DSK-067 | Linux 密钥存储 | electron/linux-password-store.test.ts:11 | 在使用 Secret Service 和 KWallet 的桌面分别验证系统密钥服务选择。遵守显式选择，不因桌面识别失败任意切换存储方式。 | 待迁移 |
| DSK-068 | Linux 画布隔离 | electron/linux-renderer-sandbox.test.ts:42 | 模拟隔离检查通过、被禁用和无法确认三种状态。仅在隔离有效时允许运行需要隔离的画布，失败有中文说明并可重新检查。 | 待迁移 |
| DSK-069 | macOS 启动身份 | electron/macos-launch-guard.test.ts:6 | 普通账号正常打开，root 启动被拒绝并说明应使用日常登录账号，不修改工具或个人配置。 | 待迁移 |
| DSK-070 | 系统凭据服务不可用 | electron/safe-storage-backend.test.ts:26 | 仅提供不可用或无保护存储时拒绝持久化敏感信息。Linux 允许仅本次登录，Windows 和 macOS 按原持久化要求提示失败。 | 待迁移 |
| DSK-071 | 命令行工作防休眠 | electron/cli-keep-awake.test.ts:32 | 多工具同时执行时合并防休眠请求，等待权限答复仍保持，最后一项结束或超过上限后释放。允许屏幕关闭，Codex 自行管理时不额外占用。 | 待迁移 |
| DSK-072 | 后台余额与公告 | electron/released-renderer-watch.test.ts:62 | 界面资源已释放时托盘仍能刷新余额。发现新公告只唤醒一次，退出账号后不再按原账号发提醒，读取失败后后续轮次可恢复。 | 待迁移 |
| DSK-073 | 工具更新聚合提醒 | src/renderer-v2/features/app/useActivityNotices.ts:20 | 启动扫描与外部客户端检测完成后，将可在应用内更新的工具合并提醒。旧缓存不触发通知，同一目标版本跨启动不重复。 | 待迁移 |
| DSK-074 | 页面加载失败 | src/renderer-v2/features/app/FailureBoundary.tsx:27 | 模拟局部页面渲染失败，可在原处重试且其他页面仍能使用。需要重新加载界面时告知未保存内容可能丢失，已保存数据保留。 | 待迁移 |
| DSK-075 | 操作失败处理 | src/renderer-v2/features/app/OperationErrorDialog.tsx:43 | 模拟可重试错误、未知错误和无法确定目录的安装失败，只提供可执行的重试、复制路径、修复或客服操作。客服信息包含脱敏后的最近一次错误。 | 待迁移 |
| DSK-076 | 站点数据目录 | electron/realm-data-roots.test.ts:11 | 用相同数字账号分别访问两站，星芒站兼容已有路径，历史站使用独立目录。拒绝无效站点或账号标识，跨站切换不混读个人资料。 | 待迁移 |
| DSK-077 | 设置分组与搜索 | src/renderer-v2/registry/business.ts:105 | 依次查看八个设置分组。搜索设置可定位具体行，无匹配有空状态，隐藏的设置不出现在搜索中。 | 待迁移 |
| DSK-078 | 保存与重新聚焦 | src/renderer-v2/features/settings/SettingsPage.test.ts:77 | 快速修改多个设置后切换窗口再返回。保存中的值不会被早先读取结果覆盖，成功后短暂显示已保存，失败不显示成功。 | 待迁移 |
| DSK-079 | 老设置升级 | electron/app-settings.test.ts:55 | 分别提供无记录、旧版启动扫描字段、旧线路和陌生选项。首次启动有默认值，旧偏好迁入对应项，单个未知值不使整份设置失效。 | 待迁移 |
| DSK-080 | 设置写入保护 | electron/app-settings.test.ts:213 | 窗口移动与外观变更并发保存时两项都保留。主文件损坏时读取最近有效备份，写入受阻不破坏已有有效数据。 | 待迁移 |
| DSK-081 | 系统偏好兼容 | electron/platform/settings-store.test.ts:43 | 较早版本缺少的分项按默认值补齐。遇到损坏、错误类型或未来格式的系统偏好文件时保留原件，其他可用设置仍能操作。 | 待迁移 |
| DSK-082 | 主题同步 | electron/platform/system-service.test.ts:105 | 在浅色、深色、跟随系统之间切换并重启。跟随模式响应系统变化，手动模式保持选择，偏好写入被拒时不虚报已生效。 | 待迁移 |
| DSK-083 | 首帧与标题栏 | electron/ipc/handlers/window.ts:18 | 深色偏好下冷启动，首帧和标题栏与正文一致。切换后的首帧缓存写入失败时保留本次已生效外观并留下日志。 | 待迁移 |
| DSK-084 | 缩放档位 | src/renderer-v2/features/app/ui-scale-shortcut.test.ts:9 | 按 Ctrl 或 ⌘ 配合加减号切至 90%、100%、110%，边界不再变化。按 0 恢复自动缩放，输入法组字和 Alt 组合不触发。 | 待迁移 |
| DSK-085 | 自动缩放 | electron/platform/zoom.test.ts:28 | 连续缩窄、放大窗体并改变显示器缩放。自动值限定在 90% 至 125%，手动倍率叠加后至少 85%，避免重复乘系统缩放。 | 待迁移 |
| DSK-086 | 系统大字与对比度 | src/renderer-v2/features/settings/SettingsPage.tsx:839 | Windows 系统文字已放大时首次启动适配大字，手动选择能保留。系统高对比度开启时仍记住个人开关，恢复默认外观重置文字、缩放和动画，保留显卡设置。 | 待迁移 |
| DSK-087 | 减少动画与透明度 | src/renderer-v2/features/app/useAppearance.test.ts:82 | 切换系统减少透明度与应用减少动画，界面随之简化。连续切换主题不残留卡住的过渡效果，旧监听在窗口关闭后失效。 | 待迁移 |
| DSK-088 | 显示兼容模式 | electron/display-compat.test.ts:38 | 模拟十分钟内两次图形进程异常，下次启动临时进入兼容显示并可选择保留或恢复。正常退出不累计，用户明确选择后重新计数。 | 待迁移 |
| DSK-089 | 显卡加速生效 | src/renderer-v2/features/settings/SettingsPage.tsx:1005 | 切换显卡加速后标明重开生效，可选立即重开或稍后。取消时窗口和正在处理的工作不丢失。 | 待迁移 |
| DSK-090 | Windows 自启迁移 | electron/platform/system-service.test.ts:178 | 较早自启项可被识别并迁入后台启动模式。任务管理器已禁用的项保持禁用，系统拒绝登记时给出真实状态和处理提示。 | 待迁移 |
| DSK-091 | macOS 自启授权 | electron/platform/system-service.test.ts:242 | 在安装版设置自启，分开呈现已请求、已启用和待系统批准。未打包版本不修改系统登录项，提示采用菜单栏用语。 | 待迁移 |
| DSK-092 | Linux 自启 | electron/linux-autostart.test.ts:100 | 开关自启后检查桌面启动项创建、读取和移除。桌面禁用后再次打开开关能修复，遇到符号链接不跟随写入。 | 待迁移 |
| DSK-093 | 启动检查和关闭偏好 | src/renderer-v2/features/settings/SettingsPage.tsx:1081 | 修改启动环境检查开关，下一次启动按偏好执行。可在每次询问、托盘或菜单栏、直接退出之间调整，未支持托盘的系统说明限制。 | 待迁移 |
| DSK-094 | 项目文件夹 | electron/ipc/handlers/settings.ts:10 | 用系统选择器更换可信项目目录，后续打开按最近选择时间决定位置。选择系统目录或存放密钥的目录即使临时打开也不记成默认值。 | 待迁移 |
| DSK-095 | 全局工具偏好 | src/renderer-v2/features/settings/SettingsPage.tsx:1144 | 分别设置 Claude 写入范围、提交署名、全局长期嘱咐和是否总装最新命令行工具。重开核对偏好，写入范围有终端命令例外说明。 | 待迁移 |
| DSK-096 | 线路选择 | electron/app-settings.ts:98 | 同一包仅显示对应站点的线路，自动、只用线路 1、只用线路 2 可分别保存。保留各站旧选择，显示当前生效线路时不把新偏好当作本次连接结果。 | 待迁移 |
| DSK-097 | 线路重开提示 | src/renderer-v2/features/app/RelayRouteSettings.tsx:68 | 切线保存后可稍后生效或确认重开。登录中额外提示未完成输入会丢失，取消重开后当前窗口可继续使用。 | 待迁移 |
| DSK-098 | 工具重开提醒 | electron/app-settings.ts:114 | 发生自动换线且有工具需重开时默认提示。关闭提醒后只在首页工具卡标记需重开，重新开启后恢复通知。 | 待迁移 |
| DSK-099 | 下载源与网络入口 | src/renderer-v2/features/settings/SettingsPage.tsx:1237 | 依次保存自动、国内镜像、官方源。查看连接路径、网络检查和安全证书时能查看状态或跳到检查对应行，不改变账号服务线路。 | 待迁移 |
| DSK-100 | 只读代理状态 | electron/platform/system-service.test.ts:321 | 模拟直连、代理和无法判断的状态，只报告应用连接路径。窗口和账号服务走不同路径时分别说明，查看操作不改系统代理。 | 待迁移 |
| DSK-101 | 通知总开关 | src/renderer-v2/features/settings/SettingsPage.tsx:1297 | 关闭桌面通知后停用测试按钮和各分类，保留各自偏好。重新开启后恢复原分类选择，系统不支持时禁用并说明。 | 待迁移 |
| DSK-102 | 通知分项 | electron/platform/contract.ts:34 | 分别关闭安装、余额、任务、工具更新、公告、花费、终端故障和终端完成或等待提示，每次仅对应类别静默。旧版本没有的开关默认开启。 | 待迁移 |
| DSK-103 | 测试通知 | electron/platform/system-service.test.ts:387 | 可重复发出测试通知，反馈仅称已交给系统。Windows、macOS 可直达系统通知设置，Linux 不展示该跳转。被系统拒绝时提示失败。 | 待迁移 |
| DSK-104 | 通知防重与失败重试 | electron/platform/notifications.test.ts:73 | 同一事件重复到达只显示一次，原生通知失败后允许重试。未知工具仅显示通用名称，外部文案不能控制系统通知内容。 | 待迁移 |
| DSK-105 | 通知点击目标 | electron/platform/notifications.ts:137 | 点击通知先唤起主窗口。余额到充值、花费到用量、安装和工具更新到首页、普通公告到公告、创作完成到创作、异步任务到任务列表。 | 待迁移 |
| DSK-106 | 终端提醒 | electron/platform/notifications.test.ts:488 | 模拟工具等待输入、完成、计费异常和其他异常。按分类开关提醒，计费问题可去充值，其他错误去检查，普通轮次提醒仅唤起窗口。 | 待迁移 |
| DSK-107 | 应用更新通知 | electron/desktop-notifications.test.ts:97 | 同版本下载完成替代发现新版本的提醒，迟到的旧事件不能倒退。点击定位版本卡，关闭通知清理已有提醒，安装前必要提示独立处理。 | 待迁移 |
| DSK-108 | 隐私首次告知 | src/renderer-v2/features/app/startup-notice.test.ts:260 | 首次登录后依次展示错误报告及匿名使用统计说明，各自可关闭。已告知或已停用的项目不再打扰，引导期间不叠加。 | 待迁移 |
| DSK-109 | 错误报告 | electron/crash-report.test.ts:197 | 通过本地模拟接收器检查仅有脱敏异常、必要版本和系统信息，无账号、路径、密钥或对话。关闭、开发、本地包及 CI 环境不发送。 | 待迁移 |
| DSK-110 | 错误报告限流 | electron/crash-reporter.test.ts:58 | 同一崩溃循环不上报多次。关闭后丢弃排队请求，遇限流、重定向或超时停止相应发送，主流程可继续。 | 待迁移 |
| DSK-111 | 匿名使用统计 | electron/usage-stats.test.ts:148 | 用模拟时钟和接收器核对按 UTC 日汇总，正式包默认开启，手动关闭后停止。只带限定类别和计数，不含账号标识、密钥、设备标识和对话。 | 待迁移 |
| DSK-112 | 新手引导选项 | src/renderer-v2/features/auth/StartGuide.test.tsx:683 | 首次进入时 Windows、macOS 推荐 Codex 桌面端，Linux 推荐 Codex CLI。可按用途选工具或创作，无视频权限时不显示做图做视频选项。 | 部分实现 |
| DSK-113 | 引导断点 | src/renderer-v2/features/auth/guide-progress.test.ts:17 | 中途退出后按账号恢复工具和步骤，登录往返十分钟内回到原准备或连接步骤。损坏、不兼容或已退役路线记录不影响重新选择。 | 待迁移 |
| DSK-114 | 准备工具 | src/renderer-v2/features/auth/StartGuide.test.tsx:244 | 缺运行环境时按平台能力提供一键准备或手动说明。已安装但环境不满足时仍可修复，安装返回后以实际检测结果决定是否就绪。 | 部分实现 |
| DSK-115 | 引导前置条件 | src/renderer-v2/features/auth/StartGuide.test.tsx:372 | 需账号的安装和更新遇到未登录或无可用额度时，先引导登录或充值。登录后返回准备步骤，已可用的外部账号不被误判为当前账号欠费。 | 待迁移 |
| DSK-116 | 引导连接确认 | src/renderer-v2/features/auth/StartGuide.test.tsx:784 | 只有工具已就绪且确认使用当前账号配置时才跳过连接。官方登录待完成、第三方配置、手填密钥和设置冲突分别展示实际状态。 | 待迁移 |
| DSK-117 | 引导失败恢复 | src/renderer-v2/features/auth/StartGuide.test.tsx:499 | 模拟权限拒绝、网络失败和配置不可写，显示失败步骤及可行的重试、替换环境或找客服操作。复制排障内容含工具和步骤，敏感字段遮蔽。 | 待迁移 |
| DSK-118 | 首次打开工具 | src/renderer-v2/features/auth/StartGuide.test.tsx:39 | 就绪后可复制第一条任务提示、返回上一步、打开工具或回首页。仅适用的命令行工具提供目录选择，取消打开保留当前步骤，不把打开视为任务已完成。 | 待迁移 |
| DSK-119 | 直接创作引导 | src/renderer-v2/features/auth/StartGuide.test.tsx:730 | 选择聊天或可用的视频创作路线，登录后进入创作对应位置，无须先安装工具或填写密钥。 | 待迁移 |
| DSK-120 | 首页导览 | src/renderer-v2/registry/shell.ts:21 | 依次指向全局搜索、第一张工具卡和账号入口。工具卡暂不可见时指向首页，快捷键随操作系统切换，导览只在首页显示。 | 待迁移 |
| DSK-121 | 重播引导与导览 | src/renderer-v2/features/shell/tour-state.test.ts:24 | 关闭或完成导览后不重复自动播放。不同账号分别记录，设置中可重开新手引导或重播导览，无法保存偏好时不阻断使用。 | 待迁移 |
| DSK-122 | 教程目录与阅读 | src/renderer-v2/features/tutorial/TutorialPage.tsx:147 | 按分类进入章节，查看步骤和预计时间，按步骤跳转，用上篇下篇在当前列表浏览。返回目录后焦点回到原卡片。 | 部分实现 |
| DSK-123 | 教程搜索与复制 | src/renderer-v2/features/tutorial/TutorialPage.tsx:192 | 搜索正文或补充说明，自动展开匹配项并定位高亮。复制任务示例成功有反馈，剪贴板失败可手动选取，未解决可联系支持。 | 待迁移 |
| DSK-124 | 阅读进度 | src/renderer-v2/features/tutorial/tutorial-progress.test.ts:20 | 读到中间退出，继续时定位首个未读步骤，读完可重看。向上滚不倒扣进度，损坏记录忽略，写入失败保留本次进度。 | 待迁移 |
| DSK-125 | 教程平台差异 | src/renderer-v2/registry/tutorials.test.ts:269 | Linux 教程移除不适用的桌面端和 Mac 专章，改用可执行的安装与更新说明。历史站包的登录示例使用历史账号，不引导注册。 | 待迁移 |
| DSK-126 | 教程实操入口 | src/renderer-v2/registry/tutorials.test.ts:39 | 逐一点击教程中的操作，进入对应账号分页、备份行、隐私组、版本卡、遥控页和工具卡，不落入已拆除的安装卸载页。 | 待迁移 |
| DSK-127 | 客服身份 | src/renderer-v2/features/app/useSupportContact.ts:26 | 打开帮助和反馈页，客服二维码、浏览器入口和可复制身份信息一致。未登录采用安装包所属站点，切换账号后不再沿用上个账号的二维码。 | 待迁移 |
| DSK-128 | 反馈草稿 | src/renderer-v2/features/feedback/FeedbackPage.tsx:191 | 填写问题、可选联系方式，再切换到日志或缩到托盘，返回仍保留未复制文字。描述为空时阻止复制并指出需补充内容。 | 待迁移 |
| DSK-129 | 复制反馈 | src/renderer-v2/features/feedback/FeedbackPage.tsx:276 | 选择反馈类型并决定是否附报告，点击后复制内容并打开客服入口，由用户粘贴发送。报告生成失败仍复制留言并说明缺失，运行日志不会自动上传。 | 待迁移 |
| DSK-130 | 反馈内容保护 | electron/feedback-message.test.ts:5 | 切换三种反馈类型，核对描述、联系方式和报告的组合。空联系方式和未勾选的报告不附带，描述中误粘的密钥被遮蔽。 | 待迁移 |
| DSK-131 | 反馈预览与导出 | electron/ipc/handlers/runtime-logs.ts:48 | 预览后复制或另存文本，校对内容。超过三十分钟或预览被替换后重新生成，明确提示报告已更新，取消保存不产生导出文件。 | 待迁移 |
| DSK-132 | 反馈报告内容 | electron/runtime-log.test.ts:490 | 报告含运行环境、工具和配置摘要、最近自检、非调试日志。一个摘要超时不拖垮其他部分，超长时裁掉最旧日志并标明保留量。 | 待迁移 |
| DSK-133 | 反馈环境摘要 | electron/feedback-environment.test.ts:240 | 区分系统和内置运行环境、平台架构、线路及证书结果。未检测、检测失败和未安装能区分，不输出公网 IP、个人路径或密钥。 | 待迁移 |
| DSK-134 | 自检时效 | electron/feedback-self-check.test.ts:43 | 未检查时报告明确说明并提示先去检查。已检查时记录时间和逐项结论，超过一天标为旧结果，损坏的单条连接记录不阻断报告。 | 待迁移 |
| DSK-135 | 错误跳转与常见问题 | src/renderer-v2/features/feedback/FeedbackPage.tsx:201 | 从安装错误查看日志时，刷新并预选安装与更新来源，清除冲突筛选。常见问题可转检查、教程、插件或允许访问的订单页。 | 待迁移 |
| DSK-136 | 日志筛选 | src/renderer-v2/features/feedback/FeedbackPage.tsx:434 | 按关键词、来源、级别和本次启动筛选，刷新后可展开详情、复制单条、每次追加一百条。筛选无结果、尚无日志和读取失败分别有提示。 | 待迁移 |
| DSK-137 | 本次启动错误数 | src/renderer-v2/features/feedback/FeedbackPage.tsx:157 | 预置历史错误并在本次产生新错误，页签角标只计本次进程的错误，旧记录仍可通过取消本次筛选查看。 | 待迁移 |
| DSK-138 | 本地日志与轮转 | electron/runtime-log.test.ts:293 | 并发记录、超过容量并重开后，日志按新到旧读取。旧文件和新事件都遮蔽密钥、邮箱和个人目录，调试噪声不挤掉报告中的有效事件。 | 待迁移 |
| DSK-139 | 日志写入失败 | electron/runtime-log.test.ts:707 | 模拟文件被硬链接或不可写，拒绝不安全追加，页面仍能查看本次记录并说明写入失败。启动阶段记录恢复后仅接收一次。 | 待迁移 |
| DSK-140 | 打开与清除日志 | src/renderer-v2/features/feedback/FeedbackPage.tsx:713 | 可打开日志目录。清除前提示不可恢复，取消不变，确认只删运行日志并显示已清空，账号、配置、对话仍在，新事件可继续记录。 | 待迁移 |
| DSK-141 | 定位本次导出 | electron/ipc/handlers/runtime-logs.ts:131 | 保存检查、反馈或迁移文件后可定位本次导出的文件。请求定位未导出的任意路径或上次启动导出的文件会被拒绝。 | 待迁移 |
| DSK-142 | 首页检测缓存 | electron/system-snapshot-cache.test.ts:67 | 以旧版扫描快照启动，先展示可复用的安装事实，再用新结果更新。丢弃跨版本的旧推荐结论，缓存不保存账号、公网 IP 或原始命令输出。 | 待迁移 |
| DSK-143 | 检查过程 | src/renderer-v2/features/health/HealthPage.tsx:966 | 首次检查展示进度，完成后可重新检查和导出。全部通过显示正常，有问题时显示数量并能跳到问题位置，更新检查结果后角标同步。 | 待迁移 |
| DSK-144 | 问题分类 | src/renderer-v2/features/app/diagnostic-group.test.ts:37 | 按需要处理、可选、正常分组。未安装的可选工具及其缺失配置不报故障，已安装工具的缺失或半写配置列为待处理。 | 待迁移 |
| DSK-145 | 检查超时隔离 | electron/diagnostics.test.ts:2377 | 让单个检查超时，其余检查仍完成。未装任何命令行工具时缺 Node.js 或 npm 只提醒，有相关工具时标为需处理，Git 缺失说明影响。 | 待迁移 |
| DSK-146 | 系统适配检查 | electron/diagnostics.test.ts:135 | 模拟 Windows ARM、不同芯片的 Mac、Linux 发行版及未知系统。只检查适用的 PowerShell 或终端，Linux 无可用终端时给出修复建议。 | 待迁移 |
| DSK-147 | 权限诊断 | electron/diagnostics.test.ts:2564 | Windows 普通用户不能提权时说明如何请管理员安装，显式以管理员启动时建议正常启动。macOS 不探测 Windows 授权。 | 待迁移 |
| DSK-148 | 工具配置覆盖 | electron/diagnostics-override-checks.ts:739 | 以模拟值覆盖工具地址、项目配置、Codex 附加设置或 Claude 确认策略。指出真正冲突的来源，正常同站线路不误报，不展示变量值。 | 待迁移 |
| DSK-149 | 环境变量清理 | electron/diagnostic-fixes.test.ts:123 | Windows 只对可清理的已知用户变量提供确认操作，保留配置根目录、系统变量和合法同站地址。部分失败后复查并说明剩余项，其他平台不执行。 | 待迁移 |
| DSK-150 | 遗留设置移开 | electron/diagnostic-fixes.test.ts:42 | 确认修复后将冲突的 Codex 附加文件或旧版留下的个人目录指令另存到旁边，再检查。保留已有副本和检查后被用户修改的指令。 | 待迁移 |
| DSK-151 | 网络连通性 | electron/diagnostics.test.ts:711 | 按所属账号站点模拟正常状态数据、网关错误、重定向、认证网页和超时。只把正确服务响应判为可用，并能区分拦截和连接超时。 | 待迁移 |
| DSK-152 | 线路诊断 | electron/diagnostics.test.ts:1083 | 自动模式首选线路故障后验证备用线路并说明切换原因和时间。固定线路不擅自切换，管理工具线路和写入工具的线路分开展示。 | 待迁移 |
| DSK-153 | DNS 异常 | electron/diagnostics-dns-check.test.ts:101 | 模拟两条线路均解析错误、仅固定线路错误和无法核实的回答。分别给出系统更改步骤、线路设置建议和中性提示，不把代理代管地址直接判错。 | 待迁移 |
| DSK-154 | 离线恢复 | src/renderer-v2/features/shell/OfflineBanner.tsx:7 | 断网时顶部优先显示唯一断网条，代理异常可开系统设置，需认证时可开认证页。点击重试或联网恢复后收起，原公告可再次显示。 | 待迁移 |
| DSK-155 | 故障代理与直连 | electron/proxy-bypass.test.ts:88 | 代理不可达时仅在直连获得有效结果后切换应用连接，直连也失败则保留系统代理。代理恢复后可切回，不能改写操作系统的代理配置。 | 待迁移 |
| DSK-156 | 代理软件冲突 | electron/diagnostics-network-checks.ts:668 | 模拟全局接管、系统代理和 Claude 自带代理三种配置，分别说明影响。仅提示潜在冲突，不自动修改第三方软件配置。 | 待迁移 |
| DSK-157 | 失效代理变量 | electron/stale-proxy-environment.test.ts:226 | Windows 确认清除时只移除当前用户指向已关闭本地端口的代理项。远程地址、在用端口和系统项保留，处理后复查并说明残留。 | 待迁移 |
| DSK-158 | 证书信任 | electron/diagnostics-network-checks.ts:615 | 用模拟证书分别测试默认信任和系统信任，提示环境太旧、提权限制或不受信。无可测环境时跳过，超时可重试，不把超时当成证书故障。 | 待迁移 |
| DSK-159 | 磁盘与目录 | electron/diagnostics.test.ts:3258 | 分别模拟多盘空间不足、仅剩少量空间、无法读取。按最紧张的盘提示风险与盘符，无法读取不等于已满。 | 待迁移 |
| DSK-160 | 文件夹搬迁 | electron/diagnostics.test.ts:2743 | 模拟个人目录迁到其他本地盘。普通身份可识别允许的迁移，提权下拒绝不可信联接并提示正常重开，报告仅显示必要盘符。 | 待迁移 |
| DSK-161 | 文档与作品保存 | electron/diagnostics.test.ts:3318 | 模拟文档目录只读、被云盘接管或作品保存位置不可写，说明替代目录与原作品位置。打开目录仅限应用确定的项目或作品位置。 | 待迁移 |
| DSK-162 | 处理检查项 | src/renderer-v2/features/health/HealthPage.tsx:766 | 展开单项中文详情，根据检查结论提供可执行的修复、安装、更新、教程、设置或打开目录操作。取消修改保持原状，成功后刷新结论。 | 待迁移 |
| DSK-163 | 工具连接自检 | src/renderer-v2/features/health/HealthPage.test.tsx:37 | 手动测试已安装的命令行工具及外部客户端，缺配置单独标明。一家失败不吞掉其他结果，切账号或重新检测后丢弃迟到的旧结果。 | 待迁移 |
| DSK-164 | 重新写入配置 | src/renderer-v2/features/health/HealthPage.tsx:604 | 在支持的工具行选择按当前账号重新写入，成功后备份可见且自动重测。写入失败保留上一次检测结果并提示原因，外部客户端不显示此动作。 | 待迁移 |
| DSK-165 | 计费验证单独确认 | electron/ipc/handlers/diagnostics.ts:59 | 普通自检不触发付费验证。用模拟请求验证仅在明确勾选消耗额度且账号仍匹配时可发起，未确认或切号后拒绝。 | 待迁移 |
| DSK-166 | 检查转客服 | src/renderer-v2/features/health/HealthPage.tsx:224 | 选择带着结果找客服，反馈草稿只收录待处理项、失败或未完成的连接，不把可选未安装项和从未配置的连接当故障。 | 待迁移 |
| DSK-167 | 检查报告导出 | electron/diagnostics.test.ts:2904 | 检查完成后导出文本，包含每个检查项和结论。密钥、代理凭据、查询串及个人路径脱敏，邮箱部分遮蔽，取消保存不生成文件。 | 待迁移 |
| DSK-168 | 备份入口与范围 | src/renderer-v2/features/settings/BackupCard.tsx:129 | 立即备份可单选仍支持的工具。全部工具只备份已装的命令行工具，未装时禁用。中途失败仍能看见已完成项，单装 Codex 桌面端也能单备其配置。 | 待迁移 |
| DSK-169 | 备份列表 | src/renderer-v2/features/settings/BackupCard.tsx:200 | 按工具筛选和展开早期备份，核对时间、大小和手动、改配置前、恢复前的原因。离开重返或清理旧备份后刷新数量。 | 待迁移 |
| DSK-170 | 预览与归属 | src/renderer-v2/features/settings/BackupCard.tsx:291 | 预览展示完整性、文件大小、原本不存在的文件以及密钥归属，不泄露明文。恢复非当前账号的配置前有警告，旧清单未记录归属时明确说明。 | 待迁移 |
| DSK-171 | 损坏备份 | src/renderer-v2/features/settings/BackupCard.tsx:250 | 文件损坏或清单读不出时仍能看到可删除的失败项。已知工具归入该工具，未知归入全部，不允许预览或恢复，删除须确认。 | 待迁移 |
| DSK-172 | 旧版备份兼容 | electron/backups.test.ts:154 | 默认目录可以恢复旧格式 Codex 备份，自定义根目录拒绝错位恢复。新格式按对应工具根目录恢复，其他工具不受 Codex 目录变化影响。 | 待迁移 |
| DSK-173 | 恢复与回滚 | electron/backups.test.ts:416 | 确认恢复前自动备份当前配置。恢复成功时原快照中不存在的目标移除，多文件写入中途失败则回滚已写项，回滚未完成时保留恢复前的副本。 | 待迁移 |
| DSK-174 | 恢复并发保护 | electron/backups.test.ts:441 | 在恢复过程中修改备份内容或在目标位置创建新文件，检测后停止，不覆盖外部变更。备份达到保留上限时仍能恢复选中的最旧项。 | 待迁移 |
| DSK-175 | 备份安全与占用 | electron/backups.test.ts:726 | 模拟越界路径、目录联接、超长清单和损坏内容，拒绝恢复且当前配置不变。暂时被占用时有限重试，持续失败后保留原文件。 | 待迁移 |
| DSK-176 | 恢复后同步 | electron/ipc/handlers/backups.ts:37 | 恢复成功后同步配置来源和官方账号标记。辅助登记失败记入日志，已完成的恢复不能被报告为未写入。 | 待迁移 |
| DSK-177 | 恢复后自检 | src/renderer-v2/features/settings/BackupCard.tsx:79 | 恢复后首页重读配置，备份卡自动测试对应连接并提供处理入口。连续恢复两次只展示最后一次结果，提示重开工具。 | 待迁移 |
| DSK-178 | 换机导出范围 | electron/data-transfer.ts:13 | 带走可迁移设置、当前账号对话和视频分镜。导出文件不含登录状态、已保存账号、密码、密钥、工具配置、工作目录、窗口位置或本机专属授权。 | 待迁移 |
| DSK-179 | 未登录与附带作品 | src/renderer-v2/features/settings/SettingsPage.tsx:1375 | 未登录仅导出设置，登录后可带聊天、常用语和视频。作品可选时先显示数量和大小，取消不生成文件，完成后可打开所在位置。 | 待迁移 |
| DSK-180 | 导出文件结构 | electron/data-transfer-works.test.ts:133 | 不带作品时保存单个 JSON，带作品时另建目录并在相邻目录保存作品、项目和清单。空间不足时不开始，失败清理本次半成品，不覆盖已有目录。 | 待迁移 |
| DSK-181 | 导出数据隔离 | electron/data-transfer-works.test.ts:217 | 混合多个账号、回收站和同一作品的多个副本，只带当前账号应导出的去重作品及对应名称和标签，不带回收站内容。 | 待迁移 |
| DSK-182 | 导入格式检查 | electron/data-transfer.test.ts:52 | 用旧版、带字节序标记、损坏、超过 64 MB、更新格式或被占用的文件导入。兼容缺省字段，坏内容整份拒收，较新版本提示升级，占用提示重试。 | 待迁移 |
| DSK-183 | 导入前置条件 | src/renderer-v2/features/settings/SettingsPage.tsx:704 | 聊天正在回复或出图时阻止导入。选文件或等待确认时切换账号，旧请求不能继续合并到新账号。无可用媒体时对话中显示说明。 | 待迁移 |
| DSK-184 | 设置冲突 | electron/data-transfer.test.ts:234 | 本机未改过的可迁移设置直接采用文件值，改过的先询问。保留本机选项时不覆盖冲突项，导入后重启主题仍正确。 | 待迁移 |
| DSK-185 | 隐私和长期嘱咐迁移 | electron/data-transfer.test.ts:261 | 文件要重新开启本机已关闭的统计时必须先询问，旧文件缺此项不改变偏好。长期嘱咐不同时先确认，部分工具未写入时指出可重新保存的位置。 | 待迁移 |
| DSK-186 | 导入结果与重试 | src/renderer-v2/features/settings/SettingsPage.tsx:582 | 先处理对话、常用语与视频，再应用设置，最后导入作品。分别报告新增、更新、跳过和未完成部分。后续失败不撤销已成功部分，可重试。 | 待迁移 |
| DSK-187 | 导入文件范围 | electron/ipc/handlers/data-transfer.ts:57 | 作品仅从最近一次选定文件旁的固定目录导入。本次文件选择授权单次有效，重选、注销或等待十分钟后作废，不接受任意外部路径。 | 待迁移 |
| DSK-188 | 作品合并 | electron/data-transfer-works.test.ts:314 | 同一批数据重复导入不新增副本，不覆盖本机已有作品及其名称和标签。校验类型和尺寸，拒绝硬链接，元数据失败时单独说明。 | 待迁移 |
| DSK-189 | 画布项目搬迁 | electron/data-transfer-canvas.test.ts:126 | 换机后检查项目节点、连线、时间线、目录、归档状态与素材关系。作品和项目合计空间不足时不复制，项目登记失败回收本次文件。 | 待迁移 |
| DSK-190 | 缺失的项目与作品 | src/renderer-v2/features/settings/SettingsPage.tsx:672 | 项目目录缺失或清单损坏时仍可导入完整作品，分项说明缺失数。作品不足或损坏时不留下宣称完整可用的空项目。 | 待迁移 |
| DSK-191 | 本地占用统计 | src/renderer-v2/features/settings/StorageCard.tsx:23 | 进入备份迁移后逐项展示作品、缩略图、聊天、日志、配置备份、安装下载文件。各项独立结算，全部返回后仅合计已知值，未知不算零。 | 待迁移 |
| DSK-192 | 存储统计范围 | electron/storage-usage-service.test.ts:89 | 跨两个站点统计作品和画布项目，重叠目录及同一文件只算一次。项目目录不可读仍统计可读的作品目录，错误日志不带原始路径。 | 待迁移 |
| DSK-193 | 清理范围 | src/renderer-v2/features/settings/StorageCard.tsx:100 | 作品只可打开目录，聊天与日志只显示大小。仅可清理缩略图、旧备份和下载缓存，空缓存或工具安装中禁用对应清理操作。 | 待迁移 |
| DSK-194 | 清理旧备份 | src/renderer-v2/features/settings/StorageCard.tsx:238 | 有多于十份可见备份时先说明要删几份，确认后保留最近十份并刷新备份列表和大小。少于或等于十份时不允许清理。 | 待迁移 |
| DSK-195 | 缓存清理结果 | electron/storage-usage.test.ts:101 | 清理两站可再生缩略图或安装下载缓存，报告实际释放空间和被占用项。保留未知文件、硬链接和原始作品，清理失败可再次尝试。 | 待迁移 |
| DSK-196 | 版本卡与手动检查 | src/renderer-v2/features/settings/VersionCard.tsx:128 | 核对当前版本、上次检查时间、可用目标和阶段。手动检查有明确结果，较长的更新说明可滚动且操作按钮可用，不具备更新能力时指向所属站下载页。 | 待迁移 |
| DSK-197 | 更新说明 | src/renderer-v2/features/app/release-notes.test.ts:53 | 存在待装版本时优先显示其对应变更段。没有待装版本时显示本机版本说明。无列表或无说明时仍有可理解的状态。 | 待迁移 |
| DSK-198 | 更新开关 | src/renderer-v2/features/settings/SettingsPage.tsx:1484 | 启动检查和自动下载可独立控制。支持自动更新的安装版默认自动下载，关闭后仍能手动检查和下载，不支持的安装方式隐藏自动下载开关。 | 待迁移 |
| DSK-199 | 开发与本地包 | electron/updater.test.ts:104 | 未打包程序和明确标记的本地包不运行正式自更新。显式开启开发测试时仅模拟检查与下载，不能从测试路径执行安装。 | 待迁移 |
| DSK-200 | 启动检查超时 | electron/updater.test.ts:190 | 更新检查超过启动等待时间时仍能进入应用。迟到的可用结果依照当前开关决定下载，不能沿用旧开关或重复启动下载。 | 待迁移 |
| DSK-201 | 更新入口一致性 | src/renderer-v2/features/settings/UpdateInstallDialog.tsx:31 | 已下载时从版本卡、气泡、状态栏或侧栏均可直接发起同一安装确认。选择稍后不重启，不能误报已提交。 | 待迁移 |
| DSK-202 | 更新气泡 | src/renderer-v2/registry/business.ts:180 | 停在版本卡时不重复弹相同下载、失败或已就绪气泡。离开后按状态提示，主动忽略的气泡一天内不重复干扰。 | 待迁移 |
| DSK-203 | 托盘版本状态 | electron/application-tray.test.ts:100 | 模拟发现、下载、就绪、失败和回退，托盘文案及点击行为同步。只在已可安装时执行安装，其他阶段先打开版本卡。 | 待迁移 |
| DSK-204 | 按站点选择更新源 | electron/update-feed-route.test.ts:26 | 默认站仅在符合条件时使用固定镜像。历史站保留独立更新目录，自定义构建通道和非默认配置不被改写，拒绝伪装来源。 | 待迁移 |
| DSK-205 | 换源重试 | electron/updater.test.ts:1629 | 模拟允许换源的连接或网关错误，切回安装包指定源重新检查再下载。新源已无可用目标时停止，不能沿用旧包地址或无限换源。 | 待迁移 |
| DSK-206 | 代理重试 | electron/updater.test.ts:516 | 模拟代理连接确实失败，更新请求可用独立直连重试。成功或失败后恢复该连接原设置，不因普通错误文字包含代理字样就切换。 | 待迁移 |
| DSK-207 | 下载进度 | src/renderer-v2/registry/business.ts:256 | 在版本卡和必须更新界面核对已下载量、总量、速度与预计剩余时间。开头缺速度或总量时隐藏无法确定的值，不伪造百分比。 | 待迁移 |
| DSK-208 | 下载卡住与重试 | electron/updater.test.ts:3427 | 模拟传输中断和长时间无数据，能终止等待并重试完整包。重试仍停滞时显示下载超时，已作废的旧下载不能覆盖新结果。 | 待迁移 |
| DSK-209 | 后台重试上限 | electron/updater.test.ts:5289 | 可恢复的后台下载错误按渐增间隔有限重试。关闭自动更新、用户已下载、校验失败或退出时，停止不再适用的重试。 | 待迁移 |
| DSK-210 | 磁盘空间不足 | src/renderer-v2/features/settings/VersionCard.tsx:174 | 模拟空间不足，保留可用版本并暂停自动下载，说明缺口、平台清理方法及仍要下载选项。空间读取失败时不虚报不足。 | 待迁移 |
| DSK-211 | 可安装版本保留 | electron/updater.test.ts:5078 | 已下载后定时检查无新包、断网或新包空间不足时，原有效包仍可安装。已开始安装或倒计时期间不替换当前包，被撤回的包不再可装。 | 待迁移 |
| DSK-212 | 维护公告 | src/renderer-v2/features/app/MaintenanceNotice.tsx:12 | 模拟服务维护和恢复，说明无需重新登录或改设置。关闭同一公告后不反复弹，内容更新可再次展示，到期后移除。 | 待迁移 |
| DSK-213 | 已知问题 | src/renderer-v2/features/app/KnownIssueNotice.tsx:31 | 同一页面命中多条已知问题时，当前页专属条目优先且同时只展示一条。按钮可查看更新或联系客服，换文案后可重显。 | 待迁移 |
| DSK-214 | 按版本限制功能 | electron/service-status.test.ts:481 | 模拟只对指定系统、安装包与版本生效的功能和支付方式开关。只处理名单内的项目，其他安装包不受影响，读取失败保留上次有效状态。 | 待迁移 |
| DSK-215 | 发布状态可信性 | electron/updater.test.ts:2261 | 模拟过期、签名不符、损坏或超时的更新状态。同一次运行中不以坏数据撤销既有撤回名单或最低版本，较旧状态不能覆盖较新记录。 | 待迁移 |
| DSK-216 | 撤回与分批发布记录 | electron/updater.test.ts:2076 | 重启前已收到撤回和分批发布条件，重启后首次读取失败仍按已记住的条件处理。未重新确认的最低版本不能跨启动沿用并误锁应用。 | 待迁移 |
| DSK-217 | 分批发布 | electron/updater.test.ts:1898 | 不在发布批次的设备自动检查暂不提供该版，手动检查可获得正常版本。低于最低版本的设备可跳过批次限制，任何路径都不提供已撤回目标。 | 待迁移 |
| DSK-218 | 发布方回退 | electron/updater.test.ts:1956 | 只有当前版本被发布方撤回时才能回退到指定可用旧版，普通低版本不接受。切换更新源后继续执行同一限制，不能回退到最低版本以下。 | 待迁移 |
| DSK-219 | 撤回待装包 | electron/updater.test.ts:2294 | 在发现版本后和下载完成后分别下发模拟撤回，立即收回对应安装入口。安装前重新检查状态，当前版本被撤回时展示建议回退而非新版本。 | 待迁移 |
| DSK-220 | 必须更新界面 | src/renderer-v2/features/app/RequiredUpdateGate.tsx:26 | 低于有效最低版本时阻止继续操作，Esc 和空白处不能关闭。立即更新可连续检查、下载和安装，保留客服入口，失败可重试或打开下载页。 | 待迁移 |
| DSK-221 | 强制更新例外 | electron/updater.test.ts:4721 | 无法安装更新的环境不得永久锁住。Linux 仅在有满足最低版本的适用安装包时拦截。已进入更新流程时短暂状态超时不解除有效限制。 | 待迁移 |
| DSK-222 | 必须更新时空间不足 | src/renderer-v2/features/app/RequiredUpdateGate.tsx:129 | 在必须更新界面模拟空间不足，显示清理办法、重新检查空间和仍要下载。再次测量仍不足时明确反馈，不空转或退出界面。 | 待迁移 |
| DSK-223 | 完整性校验 | electron/updater.test.ts:2401 | 用本地模拟清单和包核对实际文件对应摘要。缺少对应项、文件路径、摘要或内容变化时禁装并回到重新下载，不以文件名代替校验。 | 待迁移 |
| DSK-224 | 发布签名与站点绑定 | electron/update-package-signature.test.ts:62 | Windows 和 Linux 校验签名归属、站点、版本与文件，拒绝跨站复制、缺失或无效签名。macOS 按原生更新机制校验，不跳过安装方验证。 | 待迁移 |
| DSK-225 | 受限更新通道 | electron/updater.test.ts:2325 | 对未开放自动下载的通道，启动检查停在发现版本，用户明确操作才下载和安装。发布方已开放的通道再按本机偏好处理。 | 待迁移 |
| DSK-226 | 安装失败分步恢复 | src/renderer-v2/features/app/update-retry.test.ts:25 | 分别模拟检查、下载、安装失败，重试从相应阶段开始。校验未通过重新获取包。Mac 签名拒绝或 Windows 安装脚本被阻止时改给所属站下载页。 | 待迁移 |
| DSK-227 | 自动安装时机 | electron/auto-update-install.test.ts:67 | 启用自动更新且符合平台条件时，启动只尝试上次已下载版本，当次新下载不直接中断工作。退出时按偏好安装或询问，关机期间留待下次。 | 待迁移 |
| DSK-228 | 安装前复查 | electron/auto-update-install.test.ts:139 | 预告期间启动工具安装、创作、视频合成、画布任务、付款或关闭自动更新，实际安装前再次判断并推迟。未执行的尝试不能误记为失败。 | 待迁移 |
| DSK-229 | 安装询问与延后 | electron/update-install-prompt.test.ts:271 | 等输入暂停再询问，默认操作为安全的稍后选项。相同版本不反复询问，选择安装时目标版本若已变化则不能安装另一个版本。 | 待迁移 |
| DSK-230 | 更新重启保护 | electron/quit-blocking-tasks.test.ts:211 | 手动安装时先询问正在安装或排队的工具，再核实其他未完成任务。选择继续原任务后不重启，已验证的更新仍可稍后安装。 | 待迁移 |
| DSK-231 | 防止重启循环 | electron/auto-update-install.test.ts:382 | 同版本启动及退出的自动安装尝试分别受限。失败后下次启动给出可重试原因，不反复弹授权。成功安装后清理对应记录，损坏记录不触发额外安装。 | 待迁移 |
| DSK-232 | Windows 更新授权 | electron/auto-update-install.ts:26 | 普通非管理员账户不在启动或退出时自动安装，提示需要管理员密码。可授权的账户看到确认说明，进程已提权时不重复承诺系统弹窗。 | 待迁移 |
| DSK-233 | Windows 安装交接 | electron/updater.test.ts:5697 | 启动安装器前及提权交接时复核已验证的包。包被替换则回下载，取消授权保留可重试包，交接失败保持应用可用，过期回调不触发退出。 | 待迁移 |
| DSK-234 | macOS 芯片匹配 | electron/updater.test.ts:2731 | 在 Intel Mac 模拟包含多个架构的目录，只选择兼容安装包。只有 ARM 包时不得误装，支持 ARM 的机器仍可获取适用版本。 | 待迁移 |
| DSK-235 | macOS 空闲安装 | electron/update-install-prompt.test.ts:212 | 仅在允许自动更新、程序和目录可写、无须交互授权且用户空闲时尝试。窗口重新打开、遥控忙、视频生成或无法确认工作状态时等待。 | 待迁移 |
| DSK-236 | macOS 更新后恢复 | electron/auto-update-install.test.ts:279 | 后台安装后自动拉起仍保持后台，用户稍后主动启动则正常显示。交互安装前说明可能的钥匙串提示，安装器超时可重新操作。 | 待迁移 |
| DSK-237 | Linux 安装范围 | electron/linux-deb-update.test.ts:61 | 仅打包的 deb 安装允许应用内更新。验证过的普通安装包由可信系统安装程序接收，其他安装方式给出下载说明，不承诺自动安装或重启。 | 待迁移 |
| DSK-238 | Linux 安装交接 | electron/updater.test.ts:4781 | 用户确认后再打开系统安装窗口或适用的终端流程，说明需登录密码及安装后手动重开。打开失败保持应用运行且可重试，包变化或消失则重新下载。 | 待迁移 |
| DSK-239 | 更新成功回执 | src/renderer-v2/features/app/startup-notice.test.ts:107 | 更新后首次启动显示已安装版本和首批变更，可确认并查看其余说明。无说明仍能确认更新，普通启动不重复出现。 | 待迁移 |
| DSK-240 | Windows 与 Linux 卸载入口 | src/renderer-v2/features/app/AppUninstall.tsx:15 | 设置中分别指向 Windows 应用管理和 Linux 系统软件管理器，说明默认保留工具及配置，不提供误导性的应用内直接卸载按钮。 | 待迁移 |
| DSK-241 | Windows 卸载清理 | electron/uninstall-cleanup.test.ts:392 | 模拟卸载时默认保留登录和聊天记录。明确选择清除才处理对应记录，授权管理员与桌面用户不同时不动另一用户数据，提权清理不跟随联接。 | 待迁移 |
| DSK-242 | 卸载隔离与恢复 | electron/uninstall-cleanup.test.ts:87 | 分别模拟自启移除失败和旧代理恢复失败，另一步仍可执行。某一步无响应时不会无限阻塞卸载，未使用过旧代理的设备不改代理。 | 待迁移 |
| DSK-243 | macOS 卸载 | electron/macos-uninstall.test.ts:65 | 从安装版请求卸载，先清理通知钩子、自启和相关网络状态，再将应用移到废纸篓。安装任务运行时拒绝卸载，镜像运行或移除失败时保持可用并提示处理方式。 | 待迁移 |
| DSK-244 | macOS 卸载可选项 | src/renderer-v2/features/app/AppUninstall.tsx:22 | 分别勾选清除登录与聊天、删除星芒安装的命令行工具。删除工具先尝试备份，只处理受管的 Claude Code 和 Codex CLI，保留用户自装工具及 Grok。 | 待迁移 |
| DSK-245 | 卸载残留重试 | electron/uninstall-leftovers.test.ts:151 | 模拟删除时被占用，稍后可重试。记录位置的文件已被替换、改动或不再可信时不删除，不触碰同目录其他文件。 | 待迁移 |
| DSK-246 | 网络加速下线 | electron/platform-capabilities.ts:81 | Windows、macOS、Linux 都隐藏网络加速页面、设置、托盘、兑换和通知选项。访问旧入口不建立连接，打开桌面工具也不自动连接。 | 待迁移 |
| DSK-247 | 旧代理恢复 | electron/bootstrap/acceleration.ts:3 | 无历史恢复记录时启动不读取或等待加速组件。有受支持的旧异常退出恢复记录时仅恢复原系统代理，不重启加速功能。 | 待迁移 |
| DSK-248 | Gemini 退役 | electron/catalog.ts:12 | 导入含旧工具标识的测试数据，首页、引导、搜索、教程、常规检查和批量配置不再提供 Gemini CLI。已安装程序和原有配置保留。 | 待迁移 |
| DSK-249 | Gemini 历史备份 | electron/backups.test.ts:259 | 升级后旧 Gemini 备份仍保存在磁盘，默认列表、筛选和批量备份排除它，直接请求恢复也拒绝。 | 待迁移 |
| DSK-250 | 历史设置只读兼容 | electron/app-settings.ts:88 | 读取带旧站点字段的设置，不恢复独立站点选择器，也不据此改变已登录账号的站点。历史站安装包及其账号入口继续可用。 | 待迁移 |
