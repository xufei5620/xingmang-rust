# 会话、扩展与手机遥控

以旧版公开客户端的界面和测试为依据，逐项核对用户能做什么、何时受限、失败后能否恢复。所有场景均待迁移和验证，历史入口按旧版的实际去向验收。

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| WRK-001 | 记录入口 | src/renderer-v2/features/tools/Home.tsx:1744 | 从首页最近对话点「全部记录」，进入本机工具的记录页，可查看早于首页列表的对话。 | 部分实现 |
| WRK-002 | 跨工具历史 | electron/provider-sessions.test.ts:580 | 本机同时有 Codex、Claude Code、Grok CLI 和退役的 Gemini 记录时，前三种可在同一列表查看，Gemini 不进入列表及总数。 | 部分实现 |
| WRK-003 | 主对话去重 | electron/provider-sessions.test.ts:644 | 打开含多个子任务的 Claude Code 历史，主对话只列一次，子任务的记录不单列。 | 部分实现 |
| WRK-004 | 历史摘要缺失 | electron/provider-sessions.test.ts:1265 | Grok 的独立摘要读不到而原文仍在时，仍能搜索到对应历史。 | 待迁移 |
| WRK-005 | 历史标题 | electron/provider-sessions.test.ts:1805 | 查看附带文件或编辑器上下文的 Codex 对话，标题优先显示用户请求。仅附文件时显示文件名。 | 部分实现 |
| WRK-006 | 记录摘要 | src/renderer-v2/features/sessions/SessionsPage.tsx:99 | 查看有缺失字段的记录，列表展示工具、项目文件夹和最后活动时间，缺模型时有说明，消息数未知时省略条数，已归档项带标记。 | 部分实现 |
| WRK-007 | 时间线分组 | src/renderer-v2/features/sessions/SessionsPage.test.tsx:47 | 查看跨午夜、近七天和更早的记录，按今天、昨天、近 7 天、更早分段，段内次序不变，缺时间的归入更早。 | 待迁移 |
| WRK-008 | 工具筛选入口 | src/renderer-v2/features/sessions/SessionsPage.tsx:87 | 卸载工具但保留历史后仍可选中它。已安装的工具即使零记录也保留，检测完成后隐藏未安装且无记录的工具。 | 部分实现 |
| WRK-009 | 分工具计数 | src/renderer-v2/features/sessions/SessionsPage.tsx:329 | 切换工具、搜索和翻页后，各按钮仍显示未筛选总数。读不全时隐藏不可靠的计数。 | 部分实现 |
| WRK-010 | 列表翻页 | src/renderer-v2/features/sessions/SessionsPage.tsx:303 | 准备超过 20 条记录，翻页后每页最多 20 条，切换工具或修改搜索词回到第一页。 | 部分实现 |
| WRK-011 | 普通搜索 | src/renderer-v2/features/sessions/SessionsPage.tsx:610 | 分别用标题、文件夹、模型和仅在正文中出现的词搜索，默认前三类可命中，正文独有的词不命中。清空后恢复当前工具列表。 | 部分实现 |
| WRK-012 | 正文搜索范围 | electron/provider-sessions.test.ts:451 | 勾选「同时搜索对话内容」，能找到最近 100 条可用原文中的关键词，缺原文的摘要不占用这 100 个名额。 | 部分实现 |
| WRK-013 | 正文搜索反馈 | src/renderer-v2/features/sessions/SessionsPage.tsx:630 | 连续输入关键词时显示搜索中，最终结果对应最后一个词。无匹配时明确限定在最近的对话中，可清除搜索。 | 部分实现 |
| WRK-014 | 首次使用空态 | src/renderer-v2/features/sessions/SessionsPage.tsx:671 | 无筛选且确认没有记录时，隐藏筛选栏并提供「去打开工具」。筛选后为空仍能改筛选条件。 | 部分实现 |
| WRK-015 | 部分记录不可读 | src/renderer-v2/features/sessions/SessionsPage.tsx:640 | 让一种工具的历史暂不可读，保留其他可读记录和工具筛选，显示未读全提示。全部未读到时不误报空历史，恢复后可重新读取。 | 部分实现 |
| WRK-016 | 返回页面刷新 | src/renderer-v2/features/sessions/SessionsPage.tsx:352 | 在工具中产生新消息后重新进入记录页，列表、计数和已打开的原文更新。窗口回到前台时距上次读取不足 30 秒可复用结果，继续对话后首次返回立即刷新。 | 待迁移 |
| WRK-017 | 行内操作 | src/renderer-v2/features/sessions/SessionsPage.test.tsx:76 | 点击普通单元格或标题可打开详情。点行内图标、按钮或菜单项只执行相应操作，不额外弹出详情。 | 部分实现 |
| WRK-018 | 记录详情与复制 | src/renderer-v2/features/sessions/SessionsPage.tsx:892 | 核对工具、模型、文件夹、消息数、开始和最后活动时间。复制得到工具原生对话编号，剪贴板不可用时提示手动复制。 | 部分实现 |
| WRK-019 | 旧对话编号兼容 | electron/provider-sessions.test.ts:372 | 使用旧编号搜索编号发生变化的 Claude Code 记录，仍能找到它。详情、复制与导出使用可续接的编号。 | 待迁移 |
| WRK-020 | 展开原文 | src/renderer-v2/features/sessions/SessionsPage.tsx:918 | 打开超过两条消息的记录，先显示两条和剩余数量，点「查看全部」展开本次读到的消息。用户与助手分别标为「您」和「AI」，切换记录恢复预览。 | 部分实现 |
| WRK-021 | 摘要与读取失败 | src/renderer-v2/features/sessions/SessionsPage.tsx:901 | 打开仅有摘要的记录，说明本机已无原文并禁用导出。临时读取受阻的记录打开时再试，失败可重试，已读取但无消息时单独说明。 | 部分实现 |
| WRK-022 | 每轮活动 | src/renderer-v2/features/sessions/turn-activity.test.tsx:10 | 查看有命令、文件改动或失败步骤的回复，摘要按实际情况显示次数。展开只显示程序名和文件名，名单截短时注明总数，无名称时不提供空展开项。 | 待迁移 |
| WRK-023 | 长对话提示 | src/renderer-v2/features/sessions/SessionsPage.tsx:958 | 详情达到展示上限时，明确提示只显示部分内容并提供导出指引，避免把展开后的预览当作完整对话。 | 部分实现 |
| WRK-024 | 导出对话 | electron/ipc/handlers/sessions.ts:32 | 从列表或详情导出可读记录，系统保存框建议 Markdown 文件名。取消不产生文件或成功提示，保存后可定位文件。 | 部分实现 |
| WRK-025 | 导出结果 | src/renderer-v2/features/sessions/SessionsPage.tsx:438 | 导出后核对路径和消息条数。源记录不完整时，界面和文件均标明缺失，保存失败时提供更换位置的提示。 | 部分实现 |
| WRK-026 | 导出完整原文 | electron/provider-sessions.test.ts:867 | 对原文完整但预览被截短的长记录执行导出，文件包含全部可读消息，包括预览未显示的部分。 | 部分实现 |
| WRK-027 | 避免错误覆盖 | electron/provider-sessions.test.ts:913 | 把导出目标设为已有的非 Markdown 文件，操作失败并保留原文件内容。 | 部分实现 |
| WRK-028 | 打开项目目录 | electron/ipc/handlers/sessions.ts:45 | 从记录的菜单或详情打开文件夹，系统定位到该条记录的实际目录。未记目录时无入口，目录已不存在时不能打开。 | 待迁移 |
| WRK-029 | 按记录续接 | src/renderer-v2/features/tools/recent-workspaces.ts:239 | 在同一目录为三种工具分别准备新旧多条对话，从记录页选择较早且可续接的一条，打开对应工具并接上所选对话。 | 待迁移 |
| WRK-030 | 无有效编号的旧记录 | electron/provider-sessions.test.ts:406 | 继续缺少有效原生编号的旧记录时，退回该项目目录最近的对话，不把其他目录的对话带入。 | 待迁移 |
| WRK-031 | 续接前检查 | src/renderer-v2/features/sessions/SessionsPage.tsx:450 | 未安装对应工具时禁用续接并提示先安装。前置检查未通过或用户取消时不开终端，不显示成功。目录刚被移走时提示并刷新列表。 | 待迁移 |
| WRK-032 | Codex 归档与恢复 | src/renderer-v2/features/sessions/SessionsPage.tsx:387 | 归档选中记录后，记录页标为已归档且不能直接续接，首页最近对话同步更新。通过列表或详情恢复后，立即搜索也显示最新状态。 | 待迁移 |
| WRK-033 | 只读记录 | electron/provider-sessions.test.ts:1227 | 遇到只支持读取的 Codex 历史格式时，保留可查看的摘要，不提供不可执行的归档、恢复或删除操作。 | 待迁移 |
| WRK-034 | 彻底删除确认 | src/renderer-v2/features/sessions/SessionsPage.tsx:968 | 从可删除记录的菜单或详情发起删除，确认框列明标题、不可恢复及先导出的选择。取消保留记录，确认只删除目标对话，不动其他记录和项目文件。 | 待迁移 |
| WRK-035 | 删除末页记录 | src/renderer-v2/features/sessions/SessionsPage.tsx:312 | 删除末页唯一一条对话后，页码回到仍存在的最后一页，数量与首页最近对话同步更新。 | 待迁移 |
| WRK-036 | 旧扩展入口 | src/renderer-v2/registry/pages.ts:64 | 通过原「精选」「外接工具」「插件」入口进入统一插件页，原「技能」入口直达技能栏，已打开页面时也能正确切换。 | 待迁移 |
| WRK-037 | 分类与键盘操作 | src/renderer-v2/features/extensions/PluginsHub.tsx:1097 | 用方向键或 Home、End 在插件和技能间切换，焦点随分类移动并清空详情和搜索。插件栏可在「推荐」与「自己加的」之间切换。 | 待迁移 |
| WRK-038 | 插件和连接归并 | src/renderer-v2/features/extensions/plugins-hub-model.ts:86 | 多个工具拥有同名连接或同名同市场插件时各合并为一项，详情仍列出所有安装位置。同名但不同市场的插件分别显示。 | 待迁移 |
| WRK-039 | 已安装清单 | src/renderer-v2/features/extensions/PluginsHub.tsx:1130 | 同一项安装在多个位置时只计一项。点已安装项可查看详情，连接失败或需要授权时有标识和说明。 | 待迁移 |
| WRK-040 | 工具筛选与搜索 | src/renderer-v2/features/extensions/plugins-hub-model.ts:203 | 选择目标工具后仅显示支持它的条目。用名称、说明、提供方、连接名或类型词搜索，多词须同时命中且忽略大小写，无结果可清除。 | 待迁移 |
| WRK-041 | 推荐分组 | src/renderer-v2/features/extensions/PluginsHub.tsx:754 | 查看推荐页，常用、写代码和两家官方目录按分组展示。筛选单一工具时隐藏无关官方目录，推荐列表末尾可前往反馈。 | 待迁移 |
| WRK-042 | 官方目录折叠 | src/renderer-v2/features/extensions/PluginsHub.tsx:624 | 官方组超过四项时默认显示四项，点组名可展开或收起。搜索时自动显示全部命中项。 | 待迁移 |
| WRK-043 | 部分扩展不可读 | src/renderer-v2/features/extensions/PluginsHub.tsx:1170 | 一种工具读取失败或只支持部分类型时，仍可查看其他工具的数据，提示受限原因。同类警告合并且可关闭，重新加载后再次核对。 | 待迁移 |
| WRK-044 | 仅安装 Codex 桌面端 | src/renderer-v2/features/extensions/extensions-common.tsx:350 | 本机只有 Codex 桌面端时，仍可查看和管理其连接及技能，并按桌面端标注。Codex 插件和插件市场需安装 CLI。 | 待迁移 |
| WRK-045 | 扩展详情 | src/renderer-v2/features/extensions/PluginsHub.tsx:969 | 点条目核对每个工具的安装状态、适用范围、来源或提供方、运行方式、版本和官方名称。返回列表保留原筛选，条目全部移除后退出失效详情。 | 待迁移 |
| WRK-046 | 安装目标选择 | src/renderer-v2/features/extensions/PluginsHubDialogs.tsx:62 | 打开安装框，已装项勾选且不可重复选择，缺工具、仅特定工具适用及不支持各有说明。未装工具可回首页安装，安装过程中禁用跳转。 | 待迁移 |
| WRK-047 | 追加安装 | src/renderer-v2/features/extensions/PluginsHub.tsx:956 | 从详情中某工具的安装按钮进入时只预选该工具。从总安装按钮进入时预选可添加的工具，没有可选目标时不能提交。 | 待迁移 |
| WRK-048 | 推荐项安装前说明 | src/renderer-v2/features/extensions/extensions-common.tsx:755 | 查看推荐项确认框，核对账号要求、风险及解释、提供方、联网情况、版本和将使用的服务地址或命令，取消后不安装。 | 待迁移 |
| WRK-049 | 版本说明 | src/renderer-v2/features/extensions/extensions-common.tsx:746 | 分别查看固定版本、本地无版本的在线服务和官方市场插件，能区分固定版本、在线提供与市场当前版本，并能识别已复核版本。 | 待迁移 |
| WRK-050 | 推荐项必填目录 | src/renderer-v2/features/extensions/PluginsHubDialogs.tsx:311 | 需指定文件夹时先显示「继续填写」。系统选取后显示所选目录，取消选择不改原值，仍有未填项时说明缺项并阻止安装。 | 待迁移 |
| WRK-051 | 多工具安装中断 | src/renderer-v2/features/extensions/PluginsHubDialogs.tsx:246 | 选中多个目标，让中间一项失败，已成功的工具保持安装，重试只处理剩余目标。全部成功后显示工具名称和生效时机。 | 待迁移 |
| WRK-052 | 更新状态 | src/renderer-v2/features/extensions/extensions-common.tsx:217 | 分别查看来源不明、不支持检查、已最新、检查失败和有新版的扩展，显示各自的中文状态。连接有新版时说明推荐项和自定义项的处理差异。 | 待迁移 |
| WRK-053 | 更新和启停 | src/renderer-v2/features/extensions/PluginsHub.tsx:884 | 有新版且允许更新的安装位置能单独更新。允许启停的项可关闭再开启，列表刷新显示实际状态。只读项不提供修改开关。 | 待迁移 |
| WRK-054 | 合并条目更新 | src/renderer-v2/features/extensions/PluginsHub.tsx:410 | 对提供「更新」菜单的合并条目执行更新，只更新支持该操作的安装位置，完成后刷新列表。 | 待迁移 |
| WRK-055 | 同名多范围操作 | src/renderer-v2/features/extensions/extensions-common.tsx:295 | 同一工具在全局和项目内各装一份时，停用或移除指定范围的一份，另一份保持不变。缺少必要项目目录时不把操作改到全局。 | 待迁移 |
| WRK-056 | 单处移除确认 | src/renderer-v2/features/extensions/PluginsHub.tsx:1435 | 移除单个位置时明确目标及影响。卸载插件提示附带内容一并移除，自定义连接提示再次使用需重填。取消不变更，确认后其他工具的副本保留。 | 待迁移 |
| WRK-057 | 从所有工具移除 | src/renderer-v2/features/extensions/PluginsHub.tsx:475 | 确认后依次移除允许移除的副本。某个工具失败时仍处理其他工具，返回详情并在失败位置显示原因，不误报全部成功。 | 待迁移 |
| WRK-058 | 操作中的确认框 | src/renderer-v2/features/extensions/PluginsHub.test.tsx:82 | 卸载或移除市场已开始时，取消与 Esc 不关闭确认框，避免重复提交。上一个操作未完成时说明为何还不能执行下一项。 | 待迁移 |
| WRK-059 | 官方插件来源缺失 | src/renderer-v2/features/extensions/PluginsHub.tsx:649 | 缺少对应 CLI 时提示前往首页。Claude 官方市场未添加时可手动添加，失败显示原因，成功后出现可用插件。 | 待迁移 |
| WRK-060 | Codex 官方目录 | src/renderer-v2/features/extensions/PluginsHub.tsx:514 | 已安装 Codex CLI 且官方目录缺失时自动尝试下载一次，失败后保留手动重试入口，成功后可浏览 GPT 官方插件。 | 待迁移 |
| WRK-061 | 市场读取降级 | electron/provider-extensions.test.ts:3110 | 一个插件市场不可读时仍展示已安装项及其他市场可用项。市场列表整体不可读时仍能查看已安装项。 | 待迁移 |
| WRK-062 | 工具自带插件 | electron/provider-extensions.test.ts:3231 | Claude Code 只报告自带插件时，用户安装清单不出现这些项，也不能通过管理页卸载或停用它们。 | 待迁移 |
| WRK-063 | 自定义插件目标 | src/renderer-v2/features/extensions/PluginsHub.tsx:1070 | 选择「全部」后点添加插件，先选已安装的命令行工具。已按工具筛选时直接进入对应表单，缺该工具时不能提交。 | 待迁移 |
| WRK-064 | 插件安装范围 | src/renderer-v2/features/extensions/extensions-common.tsx:269 | 向 Claude Code 添加插件时可选全局或当前项目，向 Codex 或 Grok 添加时仅显示全局。空来源无法提交。 | 待迁移 |
| WRK-065 | Grok 插件信任确认 | src/renderer-v2/features/extensions/ExtensionAddDialog.tsx:599 | 添加有效来源的 Grok 插件，先展示来源和自动运行、读写文件的风险。拒绝时回到保留来源的表单，只有明确确认后才安装。 | 待迁移 |
| WRK-066 | 自定义市场入口 | src/renderer-v2/features/extensions/PluginsHub.tsx:1080 | 仅在已装 Codex CLI 且筛选全部或 GPT 时可添加市场。成功后切到 GPT 筛选，在「自己加的」中可查看市场名称和位置。 | 待迁移 |
| WRK-067 | 市场更新与移除 | src/renderer-v2/features/extensions/PluginsHub.tsx:717 | 更新指定市场后列表刷新。移除前展示市场名并说明需重新添加，取消保留，确认后该市场从列表消失。 | 待迁移 |
| WRK-068 | 技能归并与内置项 | src/renderer-v2/features/extensions/plugins-hub-model.ts:162 | 同名本地技能跨工具合并，按名称排列。Codex 自带技能另列，即使同名也不混合，不可删除或复制。 | 待迁移 |
| WRK-069 | 官方技能旧入口 | src/renderer-v2/features/extensions/PluginsHub.tsx:832 | 在技能页点「GPT 官方」，跳到插件推荐页，清除搜索和工具筛选并展开定位到 GPT 官方目录。 | 待迁移 |
| WRK-070 | 技能导入目标 | src/renderer-v2/features/extensions/PluginsHubDialogs.tsx:373 | 从技能空态或添加菜单选文件夹或压缩包导入，默认勾选可导入工具。未安装与不支持分别标明，未选目标时不能提交，可切换全局和当前项目。 | 待迁移 |
| WRK-071 | 文件夹导入 | src/renderer-v2/features/extensions/PluginsHubDialogs.tsx:484 | 手填或通过系统对话框选择技能文件夹，取消选择保留原内容，来源留空有提示。导入完成后在选中的工具和范围内找到该技能。 | 待迁移 |
| WRK-072 | 技能文件夹兼容 | electron/codex-extensions.test.ts:1348 | 导入带中文、空格或括号的文件夹，成功后能识别该技能及其资源。规范化后的名称有冲突时保留原技能并报告重复。 | 待迁移 |
| WRK-073 | 压缩包选择 | electron/ipc/handlers/extensions.ts:35 | 通过系统文件框选择 ZIP，表单只读显示文件名。取消不导入，尚未选择时不能提交，功能不可用时提示改用文件夹。 | 待迁移 |
| WRK-074 | 压缩包技能识别 | electron/skill-archive.test.ts:231 | 选择含嵌套技能的 ZIP，取最浅的技能目录并保留其资源。同层有多个候选或没有技能说明文件时提示错误，不擅自选择。 | 待迁移 |
| WRK-075 | 无效压缩包 | electron/skill-archive.test.ts:295 | 选择损坏、加密、格式不受支持或超出大小限制的文件，显示失败，技能列表不增加半成品，原压缩包保留。 | 待迁移 |
| WRK-076 | 技能导入重试 | src/renderer-v2/features/extensions/PluginsHubDialogs.tsx:405 | 多工具导入中途失败后保留来源和未完成的选择，重试不会重复导入已成功目标。取消或完成后再次打开不沿用上次压缩包。 | 待迁移 |
| WRK-077 | 跨工具复制技能 | src/renderer-v2/features/extensions/plugins-hub-model.ts:151 | 本地来源目录明确时可查看来源并把技能装给其他可用工具。来源无法确定或目标不支持导入时不提供该操作。 | 待迁移 |
| WRK-078 | 历史技能定位 | src/renderer-v2/features/extensions/extensions-common.tsx:146 | 有路径的 Codex 技能按原位置识别，位置变化后不能误操作同名副本。旧记录仅有名字时，只有匹配唯一才可管理。 | 待迁移 |
| WRK-079 | 旧版技能与禁用状态 | electron/codex-extensions.test.ts:1015 | 已有旧目录和现用目录的 Codex 技能均能被发现。此前已停用的技能在重新进入后仍显示停用。 | 待迁移 |
| WRK-080 | 技能移除后重装 | electron/codex-extensions.test.ts:1503 | 移除已停用的可管理 Codex 技能，再次导入时恢复默认启用。内置技能不提供此操作。 | 待迁移 |
| WRK-081 | 共享技能归属 | electron/provider-extensions.test.ts:2909 | Grok 能看到与 Codex 共用的技能时，不从 Grok 一侧移除共享副本。缺可用回收位置时，Claude Code 和 Grok 技能仅供查看。 | 待迁移 |
| WRK-082 | 自定义连接入口 | src/renderer-v2/features/extensions/PluginsHub.tsx:710 | 进入「自己加的」，未添加时可直接打开自定义连接表单。已有条目时可从添加菜单进入，目标默认跟随当前工具筛选。 | 待迁移 |
| WRK-083 | MCP 名称和类型 | src/renderer-v2/features/extensions/extensions-common.tsx:455 | 本地程序缺少启动内容或网络服务地址格式不对时，指出具体问题。名称须为 1 至 40 个英文字母、数字、短横线或下划线，校验失败保留表单。 | 待迁移 |
| WRK-084 | 整段配置识别 | src/renderer-v2/features/extensions/mcp-paste.test.ts:21 | 粘贴包含一项或多项连接的常用 JSON 配置，保留可用名称并自动区分本地程序和网络服务。可识别注释、尾逗号和缺少外层括号的片段。 | 待迁移 |
| WRK-085 | 其他工具的配置 | src/renderer-v2/features/extensions/mcp-paste.test.ts:61 | 分别粘贴单独连接、VS Code、OpenCode 和 Zed 格式的配置，所选连接的名称、类型和字段与原配置一致。 | 待迁移 |
| WRK-086 | TOML 配置 | src/renderer-v2/features/extensions/mcp-paste.test.ts:81 | 粘贴支持的 Codex 或 Grok 配置，正确识别连接和附加字段。遇到不能完整识别的格式，提示检查原文，不猜测补全。 | 待迁移 |
| WRK-087 | 命令与地址识别 | src/renderer-v2/features/extensions/mcp-paste.test.ts:152 | 粘贴三种工具的连接添加语句、单独的启动内容或网络地址，自动填入识别出的类型和字段，缺名称时给出可修改的建议。 | 待迁移 |
| WRK-088 | 多连接与示例文字 | src/renderer-v2/features/extensions/mcp-paste.test.ts:339 | 粘贴多项时可逐条选择，每次只添加一项。提示仍含示例文字的字段，无名候选按位置区分，允许手动修正。 | 待迁移 |
| WRK-089 | 切换粘贴候选 | src/renderer-v2/features/extensions/ExtensionAddDialog.tsx:125 | 从已识别项切到另一项，保留手工起的名字，清除前一项的认证内容。改选不支持项或换成无效内容后，不得误交上一条配置。 | 待迁移 |
| WRK-090 | 旧式连接与错误提示 | src/renderer-v2/features/extensions/mcp-paste.test.ts:208 | 粘贴旧式 SSE、不支持的传输方式、残缺配置或无效附加参数时，指出对应原因，允许换配置或手动输入。 | 待迁移 |
| WRK-091 | 本地程序参数 | src/renderer-v2/features/extensions/mcp-paste.test.ts:256 | 输入含参数的整行启动内容，自动识别程序与参数，将另填的附加参数排在后面。带空格的 Windows 路径保持完整。 | 待迁移 |
| WRK-092 | 附加字段校验 | src/renderer-v2/features/extensions/extensions-common.tsx:577 | 本地连接的附加参数必须是字符串列表，附加设置必须是合法名称对应的字符串。格式错误时用中文指出字段，保留输入。 | 待迁移 |
| WRK-093 | 网络请求头 | src/renderer-v2/features/extensions/extensions-common.test.ts:36 | 分别按逐行和 JSON 对象两种形式填写请求头，去掉值前后空白。缺名称、空值或格式不合法时阻止添加并说明正确格式。 | 待迁移 |
| WRK-094 | MCP 安装范围 | src/renderer-v2/features/extensions/ExtensionAddDialog.tsx:199 | 只选 Claude Code 或 Grok 时可指定当前项目。加入 Codex 后只提供全局范围，界面所示范围与实际保存位置一致。 | 待迁移 |
| WRK-095 | 高级认证限制 | src/renderer-v2/features/extensions/ExtensionAddDialog.tsx:218 | 目标包含 Codex 且类型为网络服务时，显示其高级认证选项。填入专用选项又混选其他工具时提示分开添加，仅装桌面端时隐藏需要 CLI 的选项。 | 待迁移 |
| WRK-096 | 添加前核对同名项 | src/renderer-v2/features/extensions/extensions-common.tsx:639 | 任一目标存在同范围同名连接或列表未读全时，本次添加整体停止并指明工具。Claude Code、Grok 可跨范围同名，Codex 检查所有范围。 | 待迁移 |
| WRK-097 | 自定义连接部分成功 | src/renderer-v2/features/extensions/ExtensionAddDialog.tsx:269 | 把同一连接添加至多个工具，途中失败保留已成功的结果，重试仅补未完成目标。成功时显示目标工具及下次打开生效的提示。 | 待迁移 |
| WRK-098 | 跨工具复制限制 | src/renderer-v2/features/extensions/extensions-common.tsx:669 | 只有用户在 Claude Code 或 Codex 全局添加且可移除的连接可作为复制来源。项目连接、内置连接和仅 Grok 拥有的连接不提供复制。 | 待迁移 |
| WRK-099 | 连接复制结果 | electron/ipc/handlers/extensions.ts:115 | 复制到另一工具前说明相关设置将一同复制。确认后目标全局列表出现同名连接，源连接保持原样，操作结果不回显敏感值。 | 待迁移 |
| WRK-100 | 项目连接保护 | electron/provider-extensions.test.ts:2476 | 查看受信项目中的 Codex 连接时可辨认其项目范围，仅允许移除或启停可管理的用户副本，项目副本保持原样。 | 待迁移 |
| WRK-101 | 缺少运行组件 | src/renderer-v2/features/extensions/extensions-common.tsx:535 | 添加依赖 Python 或 uv 的连接时，缺少组件会先提示风险。可托管且确实缺少 Python 时显示自动安装入口，缺 uv 时显示求助入口，仍可继续添加。 | 待迁移 |
| WRK-102 | 连接检测时机 | src/renderer-v2/features/extensions/PluginsHub.tsx:301 | 首次进入或主动重新加载时，对已有连接的工具分别检测，先显示检测中，再按各自结果更新。再次刷新后旧结果不得覆盖新结果。 | 待迁移 |
| WRK-103 | 连接检测结果 | src/renderer-v2/features/extensions/extensions-common.tsx:486 | 区分连接正常、无法连接和未检测。单项有原因时展示具体原因，缺少单项结果时使用本次整体说明，检测前不冒充已连通。 | 待迁移 |
| WRK-104 | 不支持检测的工具 | electron/provider-extensions.test.ts:1921 | 查看旧版不支持直接检测的 Codex 和 Grok 连接，展示未检测及可用说明，不能仅因已有配置就显示正常。 | 待迁移 |
| WRK-105 | Codex 连接授权 | src/renderer-v2/features/extensions/PluginsHub.tsx:889 | 可编辑的网络连接明确未登录时可发起授权，界面显示等待状态。授权成功后刷新该连接，状态未知或已有令牌时不反复催登录。 | 待迁移 |
| WRK-106 | 取消授权等待 | src/renderer-v2/features/extensions/PluginsHub.tsx:434 | 等待期间取消，收到停止确认后恢复页面操作。取消失败时说明原因并允许再次取消，稍后到达的旧结果不覆盖刷新或重新授权的结果。 | 待迁移 |
| WRK-107 | 退出连接授权 | src/renderer-v2/features/extensions/PluginsHub.tsx:918 | 已通过 OAuth 授权的可编辑 Codex 网络连接可从更多菜单退出授权，完成后刷新该项，其他连接的登录状态不变。 | 待迁移 |
| WRK-108 | 遥控入口 | src/renderer-v2/features/tools/Home.tsx:1161 | 通过侧栏「遥控」或首页 Codex 菜单进入同一页面，能看到飞书、微信和通用设置，明确操作的是本机 Codex 且使用当前账号额度。 | 待迁移 |
| WRK-109 | 全局遥控状态 | src/renderer-v2/features/shell/Shell.tsx:804 | 任一渠道已开启时，其他页面的状态栏也显示「遥控中」。点击可返回遥控页查看或关闭，最后一个渠道关闭后标识消失。 | 待迁移 |
| WRK-110 | 读取与重试 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.tsx:863 | 首次打开先显示正在读取，读取失败时显示原因和重新读取入口。成功后才展示实际开关状态。 | 待迁移 |
| WRK-111 | 状态乱序 | src/renderer-v2/features/settings/codex-remote/remote-view.test.ts:39 | 打开页面时若先收到新的开关状态，较晚返回的旧状态不得使开关、任务进度或配对信息倒退。 | 待迁移 |
| WRK-112 | 默认渠道 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.tsx:417 | 重新进入遥控页时优先展示已开启的渠道，其次是已有登录的渠道，均无时默认飞书。 | 待迁移 |
| WRK-113 | 双渠道切换 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.tsx:433 | 点击或用方向键、Home、End 切换两张渠道卡，只显示所选渠道的专属设置，通用设置共享，切换视图不关闭另一渠道。 | 待迁移 |
| WRK-114 | 准备状态 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.tsx:631 | 登录、工作文件夹、启用与配对的完成标记随实际状态变化，缺文件夹时可跳转选择。切换渠道后登录与配对按各自状态显示。 | 待迁移 |
| WRK-115 | 开启条件 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.tsx:196 | 缺登录或工作文件夹时开关禁用并说明所缺条件，只差文件夹时开关旁可直接选择。具备条件后可单独开启或同时开启两种渠道。 | 待迁移 |
| WRK-116 | 缺少 Codex | electron/codex-remote-service.test.ts:1101 | 在没有安装 Codex 的电脑上尝试开启遥控，显示无法开启的原因，不给出已连接状态。 | 待迁移 |
| WRK-117 | Windows 权限差异 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.test.tsx:338 | 临时以管理员身份运行导致遥控不可用时，显示原因并禁用开启和选目录。账号本身始终有管理员权限时保留开关并突出操作风险。 | 待迁移 |
| WRK-118 | 登录保存能力 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.tsx:60 | 仅能在本次运行保留登录时明确下次需重新填写。无法安全保存时提示遥控不可用，正常持久保存时不显示此警告。 | 待迁移 |
| WRK-119 | 旧设置读取失败 | electron/codex-remote-store.test.ts:211 | 已有遥控设置临时无法读取时，不以空白设置覆盖原值，恢复可读后仍能看到原设置。 | 待迁移 |
| WRK-120 | 渠道状态 | src/renderer-v2/features/settings/codex-remote/remote-view.ts:65 | 分别模拟未开启、连接中、已连接、需重新登录和出错，两张卡独立显示对应状态。恢复连接后旧错误说明消失。 | 待迁移 |
| WRK-121 | 按原因恢复连接 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.test.tsx:300 | 应用在别处占用时可重连，凭据错误时引导重新填写或登录，其他可重连故障同时提供客服入口。关闭和正常连接中不重复提供重连。 | 待迁移 |
| WRK-122 | 重连保留绑定 | electron/codex-remote-service.test.ts:1167 | 已配对渠道发生连接故障后执行重连，绑定用户不丢失，手机不收到误关提示，也不会把已关闭渠道重新打开。 | 待迁移 |
| WRK-123 | 切换渠道后的报错 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.tsx:884 | 在一个渠道操作失败后切换到另一个渠道，离开渠道的专属错误消失，工作文件夹或模型的通用错误仍保留。 | 待迁移 |
| WRK-124 | 飞书登录表单 | src/renderer-v2/features/settings/codex-remote/FeishuRemoteSection.tsx:102 | 应用信息未填全时不能保存，核对期间显示等待。成功后只显示应用标识，重新填写时可取消并保留原登录。 | 待迁移 |
| WRK-125 | 飞书核对失败 | electron/ipc/handlers/codex-remote.ts:60 | 提交无效的飞书应用信息时明确提示核对失败，不显示已保存，也不替换此前有效的登录。 | 待迁移 |
| WRK-126 | 飞书帮助入口 | src/renderer-v2/features/settings/codex-remote/FeishuRemoteSection.tsx:75 | 展开飞书引导，能从页面进入官方管理入口或应用内教程。没有内部导航能力时不出现无效教程按钮。 | 待迁移 |
| WRK-127 | 飞书待配对提示 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.test.tsx:238 | 飞书信息已保存但未配对时仍展示后续引导。配对完成后收起引导，不再展示待配对提示。 | 待迁移 |
| WRK-128 | 飞书会话二维码 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.test.tsx:524 | 未配对且应用标识有效时可见打开机器人会话的二维码。标识无效、无法生成或配对完成后不展示错误或过期的二维码。 | 待迁移 |
| WRK-129 | 微信实验提示 | src/renderer-v2/features/settings/codex-remote/WeixinRemoteSection.test.tsx:83 | 选微信时才展开实验通道的中断风险提示。未登录时可发起扫码，已登录时显示对应机器人标识并可重新扫码，遥控不可用时禁用入口。 | 待迁移 |
| WRK-130 | 微信登录生命周期 | electron/ipc/handlers/codex-remote-weixin.ts:44 | 发起登录后显示获取二维码的等待状态，扫码进度在本次对话框内更新。结束前可取消，成功后页面显示实际登录结果。 | 待迁移 |
| WRK-131 | 微信扫码反馈 | src/renderer-v2/features/settings/codex-remote/WeixinRemoteSection.tsx:21 | 二维码出现时提示有效期为 5 分钟，扫码后转为等待手机确认。暂未返回新图时保留当前二维码，到期换图时只显示最新一张。 | 待迁移 |
| WRK-132 | 二维码过期 | electron/codex-remote-weixin-login.test.ts:255 | 连续模拟二维码失效，一次登录最多显示三张二维码，超过可刷新次数后显示失败并允许重新扫码。 | 待迁移 |
| WRK-133 | 微信数字核对 | src/renderer-v2/features/settings/codex-remote/WeixinRemoteSection.tsx:103 | 要求核对数字时隐藏二维码并显示输入框，空白不能确认。输入错误时提示重输，支持中文输入法的全角数字，提交后清空输入框。 | 待迁移 |
| WRK-134 | 微信等待与短暂断网 | src/renderer-v2/features/settings/codex-remote/WeixinRemoteSection.test.tsx:55 | 等待扫码或手机确认时自动更新，需要输入数字时暂停。提交后短暂断网提示重试，恢复后继续核对，无需重复输入。 | 待迁移 |
| WRK-135 | 微信登录结果 | src/renderer-v2/features/settings/codex-remote/WeixinRemoteSection.tsx:68 | 首次登录未绑定、重新扫码保留原绑定、扫码核对后已绑定三种情况显示不同结果，已有有效绑定时不要求重复配对。 | 待迁移 |
| WRK-136 | 扫码人身份不确定 | electron/codex-remote-weixin-login.test.ts:212 | 没有完成对应二维码的身份核对或无法确认扫码人时，不把未知用户自动设为已绑定，仍显示需要配对。 | 待迁移 |
| WRK-137 | 中止微信登录 | src/renderer-v2/features/settings/codex-remote/WeixinRemoteSection.tsx:140 | 在未完成的扫码窗口点取消，或切换账号、连接方式后，原窗口的晚到结果不覆盖当前页面。已完成的登录不会被误取消。 | 待迁移 |
| WRK-138 | 保存期间取消 | electron/codex-remote-weixin-login.test.ts:386 | 微信登录结果已经开始保存时关闭对话框，再次查看以真实保存结果为准。重复查询或再次扫码不造成重复保存。 | 待迁移 |
| WRK-139 | 微信失败与重试 | src/renderer-v2/features/settings/codex-remote/WeixinRemoteSection.tsx:203 | 二维码请求、登录或保存失败时显示清晰的中文原因，失败窗口能关闭或重新扫码，成功后移除失败提示。 | 待迁移 |
| WRK-140 | 微信登录过期 | electron/codex-remote-weixin.test.ts:233 | 已连接微信登录失效时停止旧连接并提示重新扫码。暂时网络故障可自动恢复，只有超时没有有效响应时不误报已连接。 | 待迁移 |
| WRK-141 | 配对码有效期 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.tsx:208 | 渠道未开启时不能开始配对。开启后可查看六位配对码和 10 分钟有效期，取消或到期后旧码不再有效。 | 待迁移 |
| WRK-142 | 绑定对象限制 | electron/codex-remote-service.test.ts:1577 | 配对仅接受有效的私聊配对消息，支持全角数字。群聊、非绑定用户和渠道开启前的旧消息均不能发起任务。 | 待迁移 |
| WRK-143 | 配对无响应 | electron/codex-remote-service.test.ts:1645 | 配对等待约一分钟，分别模拟未收到消息和仅有群聊，电脑端按渠道给出对应原因，不能将群消息算作配对成功。 | 待迁移 |
| WRK-144 | 配对输错反馈 | src/renderer-v2/features/settings/codex-remote/remote-view.ts:95 | 连续输入错误配对码时电脑端显示错误次数。达到限制后码失效，提示需重新开始配对。 | 待迁移 |
| WRK-145 | 绑定用户展示 | src/renderer-v2/features/settings/codex-remote/remote-view.ts:109 | 完成配对后展示昵称、账号尾号、配对时间及帮助提示。缺昵称时使用尾号辨认，不展示完整用户编号。 | 待迁移 |
| WRK-146 | 更换或解除绑定 | electron/codex-remote-service.test.ts:4567 | 已绑定时可重新配对或选择解绑。解绑前说明影响，取消保留原绑定，成功换人或解除后通知原用户，原用户不能继续控制。 | 待迁移 |
| WRK-147 | 按渠道退出 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.test.tsx:372 | 退出前显示所选渠道及恢复使用所需条件。取消时状态不变，确认后该渠道停止、解除绑定并清除登录，不影响另一渠道。 | 待迁移 |
| WRK-148 | 退出保存失败 | electron/codex-remote-service.test.ts:4727 | 模拟退出时无法删除已保存的登录或无法保存设置，仍停止该渠道并显示无绑定，同时明确报告保存失败，不误报已彻底清除。 | 待迁移 |
| WRK-149 | 遥控工作文件夹 | electron/ipc/handlers/codex-remote.ts:38 | 从系统对话框选择具体项目，首个有效目录成为当前目录，取消选择保持原状。范围过大的目录被拒绝并显示原因。 | 待迁移 |
| WRK-150 | 多目录切换 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.test.tsx:222 | 添加多个目录后标出使用中目录，其余可切换或移除。最多五个，满额时禁用添加并提示先移除，不允许移除当前目录。 | 待迁移 |
| WRK-151 | 手机切换目录 | electron/codex-remote-service.test.ts:3404 | 手机可查看电脑已添加的工作目录并切换。已显示的候选被移除时提示刷新，不误切到同一位置上的另一个目录。 | 待迁移 |
| WRK-152 | 切换目录的上下文 | electron/codex-remote-service.test.ts:3424 | 切换工作目录后在新目录开始新对话，不带入上一目录待发送图片或可重试的请求。任务进行中或目录已失效时拒绝切换并解释。 | 待迁移 |
| WRK-153 | 电脑端选择手机对话 | src/renderer-v2/features/settings/codex-remote/ConversationRow.tsx:43 | 列表首项始终为新对话，近期 Codex 桌面端与 CLI 对话标出标题、目录和时间。当前选中项不在近期列表时仍能辨认。 | 待迁移 |
| WRK-154 | 对话列表各状态 | src/renderer-v2/features/settings/codex-remote/ConversationRow.tsx:59 | 分别模拟读取中、读取失败、版本不支持和没有记录，展示不同说明。读取失败可以在对话框内重试。 | 待迁移 |
| WRK-155 | 确认或放弃切换 | src/renderer-v2/features/settings/codex-remote/ConversationRow.tsx:118 | 取消或确认未变更的选择时不改变当前对话。切换失败在原对话框中提示并允许重选，任务运行时禁止另选对话。 | 待迁移 |
| WRK-156 | 电脑预选历史对话 | electron/codex-remote-service.test.ts:5348 | 即使遥控关闭，电脑仍可选择近期对话。选中后工作文件夹随对话切换，下一条手机消息接续该对话。 | 待迁移 |
| WRK-157 | 历史对话目录 | electron/codex-remote-service.test.ts:5444 | 在电脑端选中尚未加入列表的有效项目对话时，自动加入该目录。已失效或不允许的目录不能使用，原选择保留。 | 待迁移 |
| WRK-158 | 手机可选历史范围 | electron/codex-remote-service.test.ts:5042 | 手机只列出已添加文件夹中的近期可续对话，按新到旧排列。无可续对话或版本不支持时显示原因，不显示其他目录记录。 | 待迁移 |
| WRK-159 | 遥控对话筛选 | electron/codex-remote-service.test.ts:5600 | 查看手机可续的对话，保留用户实际参与的对话和简短标题，排除子任务、临时空对话及无内容记录。 | 待迁移 |
| WRK-160 | 续接权限提醒 | src/renderer-v2/features/settings/codex-remote/ConversationRow.tsx:26 | 选择已有对话前，说明超出遥控范围的权限会调低且回到电脑后仍保留，提示避免电脑和手机同时向该对话发送消息。 | 待迁移 |
| WRK-161 | 账号与旧对话隔离 | electron/codex-remote-service.test.ts:5259 | 切换账号后，手机不接续原账号选中的对话。切回原账号后能继续使用原选择。 | 待迁移 |
| WRK-162 | 已选对话消失 | electron/codex-remote-service.test.ts:5516 | 选中的对话后来被删除，下一条手机消息得到无法继续的说明，不自行另开对话执行。明确选择新对话后才在当前目录重新开始。 | 待迁移 |
| WRK-163 | 遥控权限档位 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.tsx:153 | 默认档允许在工作文件夹内查看、修改及执行命令，联网或修改目录外内容前询问。只读档在写入、有改动的操作及联网前询问，无完全访问选项。 | 待迁移 |
| WRK-164 | 权限变更生效 | electron/codex-remote-service.test.ts:1974 | 已有手机对话切换到只读后，下一条消息按新档位处理。原对话已有权限更高时按手机允许范围收窄。 | 待迁移 |
| WRK-165 | 遥控工具范围 | electron/codex-remote-service.test.ts:822 | 电脑已配置插件、应用或 MCP 连接时，新建手机对话不自动获得这些能力。无法确认外接工具范围时不启动本轮。 | 待迁移 |
| WRK-166 | 手机模型选择 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.test.tsx:147 | 模型默认跟随电脑，可看到当前型号和可选列表。单独选择仅影响手机，改回跟随后与电脑一致。上次单独选过的型号暂时不在列表时仍显示当前选择。 | 待迁移 |
| WRK-167 | 没有额外模型 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.test.tsx:547 | 模型读取完成但无其他选项时，显示只读型号并可前往首页修改，避免出现只有一项的下拉框。 | 待迁移 |
| WRK-168 | 返回后更新模型 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.tsx:790 | 在首页更改电脑模型后返回遥控页，跟随项显示新型号。临时读取失败保留上次可用信息，不清空已选项。 | 待迁移 |
| WRK-169 | 启动时自动连接 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.test.tsx:404 | 自动开启默认关闭，打开前能看到无人值守风险。关闭自动开启后单次手动开启的渠道不会因重启自动恢复。 | 待迁移 |
| WRK-170 | 自动开启的渠道范围 | electron/codex-remote-service.test.ts:1356 | 开启自动连接后重新启动，仅自动连接已配对且准备就绪的渠道，未配对渠道继续关闭。 | 待迁移 |
| WRK-171 | 自动开启失败 | electron/codex-remote-service.test.ts:1412 | 启动时连接失败显示原因，稍后自动再试一次。成功或手动开启后清除失败提示，再次失败保留最新原因，关闭自动开启后取消重试。 | 待迁移 |
| WRK-172 | 无消息自动关闭 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.test.tsx:434 | 默认不自动关闭，可改为 4 小时或 12 小时。开关说明随选择更新，macOS 使用菜单栏提示，其他平台使用托盘提示。 | 待迁移 |
| WRK-173 | 空闲提醒与计时 | electron/codex-remote-service.test.ts:4487 | 距离自动关闭还有 10 分钟时提醒手机，有新消息则维持连接。更改时长后重新计时，选择不自动关闭后取消计时。 | 待迁移 |
| WRK-174 | 防休眠与后台运行 | electron/codex-remote-keep-awake.test.ts:65 | 可接收消息的渠道开启或短暂重连期间防止系统自动休眠，屏幕可自行熄灭。最后一条渠道关闭、停止重试或需重新登录时释放防休眠。 | 待迁移 |
| WRK-175 | 收起窗口与退出 | src/renderer-v2/features/settings/codex-remote/remote-view.ts:51 | 把窗口收到托盘或菜单栏时遥控继续可用，明确提示合盖仍可能休眠。退出客户端会断开，下一次启动行为与自动开启设置一致。 | 待迁移 |
| WRK-176 | 托盘统一开关 | electron/codex-remote-service.test.ts:1300 | 从托盘开启时只启用具备目录、登录和配对的渠道，无可用渠道时解释原因。统一关闭时停止所有已开渠道并通知绑定用户。 | 待迁移 |
| WRK-177 | 手机主动关闭 | electron/codex-remote-service.test.ts:4135 | 通过已绑定用户的私聊关闭遥控，所有已开渠道停止，自动开启也关闭。群消息和未绑定用户不能触发关闭。 | 待迁移 |
| WRK-178 | 退出取消 | electron/codex-remote-service.test.ts:4411 | 正常退出前告知手机连接即将结束，退出流程随后取消时再告知遥控仍开启。没有已开渠道时不发送退出通知。 | 待迁移 |
| WRK-179 | 余额提醒 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.test.tsx:493 | 仅当遥控开启、余额已知且低于 1 美元、没有可用订阅时显示余额及充值入口，仍允许继续使用。渠道全部关闭后不再提示。 | 待迁移 |
| WRK-180 | Codex 启动失败 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.test.tsx:391 | 手机请求因 Codex 未能启动而未执行时，电脑页顶部解释原因并提供首页检查入口。后续启动成功或所有渠道关闭后清除提示。 | 待迁移 |
| WRK-181 | 任务状态与最近请求 | src/renderer-v2/features/settings/codex-remote/remote-view.ts:41 | 至少一个渠道开启时显示 Codex 空闲、处理中或待确认数量。最后一个渠道关闭后隐藏任务状态和最近请求。 | 待迁移 |
| WRK-182 | 最近请求隐私 | src/renderer-v2/features/settings/codex-remote/remote-view.test.ts:134 | 收到手机请求后仅显示时间、处理时长、完成、停止或未完成原因，不显示手机原话。跨日记录带日期，有待确认操作时才显示数量。 | 待迁移 |
| WRK-183 | 电脑端任务控制 | src/renderer-v2/features/settings/codex-remote/CodexRemotePage.tsx:369 | 最近请求可跳转「记录」。任务运行中才可停止本轮，存在待确认操作时才可全部拒绝，操作期间不重复提交。 | 待迁移 |
| WRK-184 | 手机指令识别 | electron/codex-remote-text.test.ts:42 | 通过私聊查看帮助、状态或请求停止，支持带或不带前导斜线的完整指令。普通句子中包含这些词时仍按正常请求处理。 | 待迁移 |
| WRK-185 | 手机状态反馈 | electron/codex-remote-service.test.ts:2367 | 任务运行时查看状态，显示已用时间、当前计划进度、可读取的余额和生效的空闲关闭时间。未知余额及未启用的倒计时不显示。 | 待迁移 |
| WRK-186 | 任务串行与上下文 | electron/codex-remote-service.test.ts:1885 | 连续发送两条请求，首轮运行时不并发开启第二轮。结束后新消息接续同一对话，另一渠道也不能同时占用该对话。 | 待迁移 |
| WRK-187 | 重复投递防重 | electron/codex-remote-service.test.ts:1185 | 同一条已处理消息在重连、关闭后重新开启或客户端重启后再次到达，只执行一次，不产生重复操作。 | 待迁移 |
| WRK-188 | 过期消息与时钟偏差 | electron/codex-remote-service.test.ts:1737 | 早于开启时间的旧消息不执行。因电脑时间明显偏快而拒绝新消息时提示已绑定用户，校正后新消息可正常处理。 | 待迁移 |
| WRK-189 | 图片与文字 | electron/codex-remote-service.test.ts:2946 | 已绑定用户单独发图时保留图片等待下一条请求，同时发送图片和文字时一并处理。未绑定用户的图片不进入任务。 | 待迁移 |
| WRK-190 | 图片数量及清理 | electron/codex-remote-service.test.ts:3104 | 连续发送图片，最多五张等待下一条请求。超限或不可接收时说明原因，开启新对话后待发图片不带入，关闭遥控后不再保留。 | 待迁移 |
| WRK-191 | 图片接收失败 | electron/codex-remote-service.test.ts:2996 | 图文消息中的图片全部不可用时，不把配套文字当成独立任务执行。上一轮仍在运行时说明未接收新任务，停止与确认操作不被图片等待阻塞。 | 待迁移 |
| WRK-192 | 飞书任务进度 | electron/codex-remote-service.test.ts:3551 | 有计划时展示可更新的进度卡。长时间没有计划时仍给进度反馈，结束后卡片标明结果。旧任务卡片不能停止当前任务。 | 待迁移 |
| WRK-193 | 微信任务进度 | electron/codex-remote-service.test.ts:3680 | 不支持卡片的渠道在长任务期间每五分钟提供一次文字进度，正在等待用户确认时暂停常规进度提醒。 | 待迁移 |
| WRK-194 | 飞书操作确认 | electron/codex-remote-feishu.test.ts:414 | 需要本人决定时，飞书显示带同意和拒绝按钮的卡片。处理后卡片标明结果，更新卡片失败时仍用文字反馈。 | 待迁移 |
| WRK-195 | 微信操作确认 | electron/codex-remote-weixin.test.ts:326 | 同一类待确认操作在微信中提供文字说明并能按文字回复处理，不依赖飞书卡片。 | 待迁移 |
| WRK-196 | 多项待确认 | electron/codex-remote-service.test.ts:3798 | 多个请求同时等待时，未指明目标会要求区分，未知编号、旧卡片和其他用户的回复不改变任何当前请求。 | 待迁移 |
| WRK-197 | 确认超时 | electron/codex-remote-service.test.ts:3845 | 待确认请求剩余三分钟时提醒一次，十分钟内未答复自动拒绝，已回答的请求不再提醒。 | 待迁移 |
| WRK-198 | 确认内容完整性 | electron/codex-remote-service.test.ts:3874 | 手机无法完整展示操作内容或写入范围时自动拒绝并说明原因，不允许用户根据被截断的信息同意操作。 | 待迁移 |
| WRK-199 | 电脑端全部拒绝 | electron/codex-remote-service.test.ts:2307 | 在电脑端拒绝所有待确认项后，手机收到每项的处理结果，原任务可继续处理其余工作，不把拒绝误报为任务已停止。 | 待迁移 |
| WRK-200 | 停止本轮 | electron/codex-remote-service.test.ts:2280 | 分别从电脑和手机发起停止，成功后两端状态一致。Codex 拒绝或未确认停止时仍显示运行中，最终结果不会因点过停止而丢失。 | 待迁移 |
| WRK-201 | 任务长时间无进展 | electron/codex-remote-service.test.ts:2193 | 本轮连续一小时无进展时自动停止并通知用户。等待确认期间按确认超时处理，结束后重新计算停滞时间。 | 待迁移 |
| WRK-202 | 任务结果与错误 | electron/codex-remote-service.test.ts:2399 | 任务成功后显示结果、耗时和实际变化的文件。发生可识别的故障时给出易懂原因，不能把失败或进程中止显示为成功。 | 待迁移 |
| WRK-203 | 手机回复隐私 | electron/codex-remote-text.test.ts:133 | 用含示例敏感字段和本机主目录的测试消息检查回复，敏感内容和个人路径不原样回传。长文本分段发送，超限部分有截断提示。 | 待迁移 |
| WRK-204 | 重试上一条请求 | electron/codex-remote-service.test.ts:2426 | 用户明确选择重试时，可辨认将重试的上一条请求。关闭遥控后清除可重试的内容，不在下一次开启时重复执行。 | 待迁移 |
| WRK-205 | 未送达结果补发 | electron/codex-remote-service.test.ts:2487 | 任务已完成但手机未收到时，恢复连接或首次重试优先补发原结果。补发途中再次重试不重复执行，超过一天或关闭遥控后不再补发。 | 待迁移 |
| WRK-206 | 账号或配置切换 | electron/codex-remote-service.test.ts:5679 | 执行中切换账号或 Codex 连接来源，停止原任务并拒绝遗留的待确认项，后续请求不沿用旧账号的工作上下文。 | 待迁移 |
