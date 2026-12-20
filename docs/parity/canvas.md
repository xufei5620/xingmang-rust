# 无限画布行为等价验收

依据旧版公开客户端 798063824c3382a7dc6574ec89616e591c3941f8。以桌面实际开放的能力为准，涉及模型、费用和云端状态的场景使用模拟服务。视频、时间线、分镜及桌面独立聊天与创作另表验收。

最后一组区分桌面入口限制与其他宿主的条件行为。仅在宿主提供对应能力时验证扩展流程，桌面关闭的功能应保持关闭。

## 窗口与项目中心

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| CNV-001 | 独立画布入口 | electron/canvas-window.test.ts:692 | 从主窗口进入账号素材库，未开画布时直接打开素材页，已有画布时通知原窗口，不能再建一份编辑现场。 | 部分实现 |
| CNV-002 | 最近项目 | electron/canvas-window.test.ts:2316 | 登录后主窗口按最近时间列出本账号未归档项目，封面仅使用合法素材标识，退出登录或中途换号时不返回旧列表。 | 待迁移 |
| CNV-003 | 指定项目直达 | electron/canvas-window.test.ts:2457 | 选择未归档项目后直接进入编辑器，再点同项目只前置窗口，未知或已归档项目不打开。 | 待迁移 |
| CNV-004 | 切换项目 | electron/canvas-window.test.ts:2490 | 从另一项目或项目中心切入时先走关闭确认，拒绝后保留原现场，确认期间切换账号不再打开原请求。 | 部分实现 |
| CNV-005 | 外观联动 | electron/canvas-window.test.ts:3521 | 分别用深色和浅色启动，窗口底色与画布一致，切换主题、对比度、字号或动态效果后同步更新，不传入主窗口皮肤。 | 待迁移 |
| CNV-006 | 隔离失败 | electron/canvas-window.test.ts:734 | 旧版宿主隔离条件不成立时拒绝打开，恢复后再次打开需重新核验。 | 待迁移 |
| CNV-007 | 窗口权限 | electron/canvas-window.test.ts:795 | 使用其他窗口或子框架请求画布操作应被拒绝，画布只允许当前窗口的授权操作。 | 待迁移 |
| CNV-008 | 外链与下载 | electron/canvas-window.test.ts:855 | 页面请求打开外链、弹窗或直接下载时不执行，用户主动通过宿主保存文件仍可用。 | 待迁移 |
| CNV-009 | 系统通知 | electron/canvas-window.test.ts:956 | 连续触发通知时五秒内至多展示一次，去除链接，标题只含链接或平台不支持时不显示。 | 待迁移 |
| CNV-010 | 切换账号 | electron/canvas-window.test.ts:1439 | 在读取或编辑中切换站点或用户，清空旧项目及账号数据，迟到的事件和结果不得显示给新账号。 | 待迁移 |
| CNV-011 | 快速空白项目 | electron/canvas-blank-project.test.ts:30 | 从桌面快捷入口新建两次，按本地时刻命名，同一分钟内两份空项目各有独立目录。 | 待迁移 |
| CNV-012 | 默认与自选目录 | canvas-v2/src/project-default-folder.test.ts:54 | 在项目中心默认建到系统对应的画布目录，选其他位置则弹出目录选择框，不支持默认目录时只保留自选。 | 待迁移 |
| CNV-013 | 新建取消 | electron/canvas-window.test.ts:1008 | 取消选择目录后不登记项目，选定后的项目数据中不返回本机完整目录。 | 待迁移 |
| CNV-014 | 默认目录失败 | electron/canvas-window.test.ts:1116 | 默认目录无法创建时提示改选目录，注册失败只清理本次创建且仍为空的目录。 | 待迁移 |
| CNV-015 | 工作目录独占 | electron/canvas-project-store.test.ts:83 | 用已绑定目录创建第二个项目应失败，已有项目和文件不变。 | 待迁移 |
| CNV-016 | 旧项目兼容 | electron/canvas-project-store.test.ts:92 | 打开未绑定工作目录的旧项目仍能查看内容，不伪造目录，不能直接复制遗失来源的文件。 | 待迁移 |
| CNV-017 | 目录丢失 | electron/canvas-project-store.test.ts:133 | 移走项目目录，列表显示缺失，打开、保存和复制均被阻止。 | 待迁移 |
| CNV-018 | 重新定位 | electron/canvas-project-store.test.ts:145 | 为丢失目录的项目重选含原素材的新目录，重新打开后素材可用，缺素材、已被占用或其他账号的目录不接受。 | 待迁移 |
| CNV-019 | 复制项目 | electron/canvas-project-store.test.ts:197 | 复制项目时选择新的空目录，复制图和本地素材，原项目保持不变，非空目的地不覆盖。 | 待迁移 |
| CNV-020 | 另存为项目 | electron/canvas-project-store.test.ts:214 | 以最新编辑内容另存新项目并复制源素材，跨账号或已归档的源不得使用。 | 部分实现 |
| CNV-021 | 归档与恢复 | electron/canvas-project-store.test.ts:116 | 归档后进入归档列表，延迟自动保存不得复活项目，恢复后可以重新编辑。 | 待迁移 |
| CNV-022 | 项目容量 | electron/canvas-project-store.test.ts:288 | 已有一百个未归档项目时阻止新增和恢复，归档一个后可补位，含归档总数达到五百时停止新增。 | 待迁移 |
| CNV-023 | 标题重命名 | canvas-v2/src/editor/project-rename-transaction.test.ts:7 | 有待写内容时先等保存并写入最新修改，再更名，写入失败、换项目或结果未知时不提前展示新名称。 | 待迁移 |
| CNV-024 | 项目对话框 | canvas-v2/src/components/ProjectCenter.archive-focus.test.ts:159 | 归档框默认聚焦确认，重命名和复制聚焦名称，归档失败可按回车重试，关闭后回到原按钮。 | 待迁移 |
| CNV-025 | 打开时间 | canvas-v2/src/components/ProjectCenter.date.test.ts:9 | 切换系统语言后查看项目中心，上次打开时间仍使用统一中文二十四小时制。 | 待迁移 |
| CNV-026 | 确认删除 | electron/canvas-window.test.ts:1258 | 仅归档项目可删除，取消原生确认不改变记录，未归档项目不得调起删除。 | 待迁移 |
| CNV-027 | 文件去向 | electron/canvas-window.test.ts:1334 | 删除时仅默认目录的直属项目文件夹可移入回收站，自选目录保留，移入失败仍可移除归档记录。 | 待迁移 |

## 工作流兼容、保存与恢复

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| CNV-028 | 旧版工作流 | canvas-v2/src/persistence/workflow-serializer.v2.test.ts:53 | 读入 v1 文件并按 v2 保存，迁移节点结构，去掉仅有远程地址的旧素材，重新打开仍能编辑。 | 部分实现 |
| CNV-029 | 未知节点 | canvas-v2/src/persistence/workflow-serializer.v2.test.ts:125 | 载入含未知类型的旧图，保留禁用占位与位置并断开相关连线，其他节点照常可用。 | 待实机 |
| CNV-030 | 已知禁用节点 | canvas-v2/src/persistence/workflow-serializer.v2.test.ts:161 | 保存含锁定和已知禁用节点的工程，重开后保留状态及合法连线。 | 待实机 |
| CNV-031 | 旧图像端口 | canvas-v2/src/persistence/workflow-serializer.v2.test.ts:222 | 载入单图旧端口的工作流，迁移到对应多图端口，合法上游关系仍可读。 | 待迁移 |
| CNV-032 | 异常连线 | canvas-v2/src/persistence/workflow-serializer.v2.test.ts:280 | 载入含悬空、类型不符、超出容量和闭环的边，重复载入时剔除同一批违规边。 | 待迁移 |
| CNV-033 | 视口与布局 | canvas-v2/src/persistence/workflow-serializer.v2.test.ts:317 | 移动节点、调整分组和缩放后保存，再开恢复坐标、布局及保存时的视口。 | 部分实现 |
| CNV-034 | 来源与模型 | canvas-v2/src/persistence/workflow-serializer.v2.test.ts:341 | 设定项目默认分组、文本和图像模型以及节点单独分组，重开保持设置，畸形分组丢弃且不阻止打开。 | 待迁移 |
| CNV-035 | 可携带字段 | canvas-v2/src/persistence/workflow-serializer.v2.test.ts:381 | 核对保存内容只引用稳定素材标识，清除临时地址、机器路径、凭据和本次生成耗时。 | 待迁移 |
| CNV-036 | 待更新状态 | canvas-v2/src/persistence/editor-roundtrip.test.ts:39 | 修改上游提示词后保存重开，下游仍提示待更新，成功按当前输入重跑后再开不再提示，旧文件允许缺少该标记。 | 待迁移 |
| CNV-037 | 文本结果 | canvas-v2/src/persistence/editor-roundtrip.test.ts:61 | 文本生成后保存，重开同时保留输入提示词及生成正文，不得相互覆盖。 | 部分实现 |
| CNV-038 | 命名原文 | canvas-v2/src/persistence/workflow-label-settings.test.ts:35 | 输入带有路径样式的普通节点名和组名，保存、重开和导入后原文不变，超长或含空字符时拒绝。 | 部分实现 |
| CNV-039 | 便签边界 | canvas-v2/src/persistence/workflow-note.test.ts:64 | 保存空白与含链接的便签原文，非法或超长便签阻止整次保存并保留编辑内容，改正后恢复可保存状态。 | 部分实现 |
| CNV-040 | 自动保存判定 | canvas-v2/src/persistence/canvas-autosave.v2.test.ts:34 | 仅平移、缩放或补齐媒体分组不触发保存，编辑节点或边才触发。 | 部分实现 |
| CNV-041 | 拖动和撤销 | canvas-v2/src/persistence/canvas-autosave-app.test.ts:56 | 拖动中间帧不写盘，松手显示待保存，写盘前撤销到已确认版本不额外写入。 | 部分实现 |
| CNV-042 | 保存先后 | canvas-v2/src/persistence/canvas-autosave-app.test.ts:108 | 连续编辑后撤销，等在途保存确认再判定已保存，旧回复不能清除后续错误。 | 部分实现 |
| CNV-043 | 写入失败 | canvas-v2/src/persistence/canvas-autosave.v2.test.ts:16 | 模拟文件被占用时明确提示留在画布处理，保留未保存状态，错误不展示底层调用前缀。 | 部分实现 |
| CNV-044 | 返回项目中心 | canvas-v2/src/persistence/host-project-close.test.ts:66 | 最后一次保存成功后释放当前项目并返回，保存失败保留原编辑器，释放通知失败不阻断已保存的返回。 | 待迁移 |
| CNV-045 | 未完成表单 | canvas-v2/src/persistence/canvas-close.v2.test.ts:26 | 带未提交的新建或修改表单关闭画布，明确选择放弃才清空，选择返回保留内容。 | 部分实现 |
| CNV-046 | 关闭防重复 | canvas-v2/src/persistence/canvas-close.v2.test.ts:37 | 连点关闭只出现一次决策，保存真正完成才允许关闭，失败后恢复窗口交互。 | 部分实现 |
| CNV-047 | 等待或停止 | canvas-v2/src/persistence/canvas-close.v2.test.ts:69 | 运行中关闭可返回、等待或取消任务，等到任务结束再取最终快照，仅收到取消请求回执时仍不退出。 | 待迁移 |
| CNV-048 | 关闭超时 | electron/canvas-window.test.ts:3188 | 模拟确认超时，应保留窗口，迟到的确认不得影响下次关闭，也不得由其他窗口取消任务。 | 待迁移 |
| CNV-049 | 无响应恢复 | electron/canvas-window.test.ts:2995 | 持续无响应只弹一次处理框，自行恢复则撤框，选择重新加载回到画布首页且不误杀共享进程。 | 待迁移 |
| CNV-050 | 异常退出恢复 | electron/canvas-window.test.ts:3383 | 模拟意外退出后按当前外观重开，连续失败停止循环重试，用户主动打开可再次尝试，退出程序时不重开。 | 部分实现 |
| CNV-051 | 文件入口 | canvas-v2/src/App.tsx:9228 | 分别查看打开工作流与导入项目包，前者明确最大 20 MB 且替换画布，后者最大 96 MB 且先预览。 | 待迁移 |
| CNV-052 | 打开工作流 | canvas-v2/src/App.tsx:8492 | 选择有效文件后替换当前图并恢复视口，取消、解析失败、已切项目或当前修改未安全保存时原图不变。 | 部分实现 |
| CNV-053 | 离线编辑 | canvas-v2/src/App.tsx:8167 | 缺少可用模型来源时导入，提示生成前需要配置来源，仍能编辑和保存。 | 部分实现 |
| CNV-054 | 手动保存 | canvas-v2/src/App.tsx:8174 | 用保存工作流导出 .xingcanvas，选择文件后提示结果，取消对话框不宣告保存成功。 | 待迁移 |
| CNV-055 | 导出范围 | canvas-v2/src/editor/workflow-file-notices.test.ts:17 | 导出含本地图片、音频和视频的工作流，提示图片随包带走，音视频保留引用且文件需另行保管。 | 待迁移 |
| CNV-056 | 图片随包迁移 | electron/canvas-project-package.test.ts:27 | 让多个节点引用同一图片，导出并导入后图片字节可用，节点引用统一改为目标项目的素材编号。 | 部分实现 |
| CNV-057 | 包容量与顺序 | electron/canvas-project-package.test.ts:52 | 用超量、重复、损坏或字节总量超限的素材包导入应拒绝，正常包按原顺序读入。 | 待迁移 |
| CNV-058 | 项目包校验 | electron/canvas-project-package.test.ts:142 | 包中含敏感字段、非允许位置的远程地址或悬空边时不接收，不安装部分工作流。 | 待迁移 |
| CNV-059 | 来源与许可 | canvas-v2/src/persistence/project-package.test.ts:24 | 读取含来源及许可声明的包，保留合法声明，超限或畸形来源信息拒绝。 | 待迁移 |
| CNV-060 | 导入预览 | electron/canvas-window.test.ts:1925 | 先展示项目包内容与素材情况，确认后一次性使用预览识别码，已消费或超过十分钟须重新选择文件。 | 待实机 |
| CNV-061 | 导入回滚 | electron/canvas-window.test.ts:1958 | 模拟部分素材已写入时项目登记失败或切换账号，撤回本次导入素材，原项目不变。 | 待迁移 |
| CNV-062 | 导入为新项目 | electron/canvas-window.test.ts:2120 | 选择新建时按包名在默认目录注册新项目，保留当前项目及其已保存内容，注册失败清理本次新建文件。 | 待迁移 |
| CNV-063 | 缺失素材 | canvas-v2/src/App.tsx:8393 | 按预览确认的处理方式导入，拒绝缺失时阻止导入，允许丢弃时明确告知缺失，取消时保留原画布。 | 部分实现 |
| CNV-064 | 替换当前图 | canvas-v2/src/App.tsx:8418 | 对预览指示为替换的包确认导入，校验和准备成功后才替换当前工作流，失败保留原图。 | 待实机 |
| CNV-065 | 文件关联 | electron/canvas-project-file-launch.test.ts:56 | 冷启动和已启动状态下双击工程文件，同一次打开只消费一次，待处理文件超过十分钟失效。 | 待迁移 |
| CNV-066 | 双击导入 | electron/canvas-window.test.ts:2212 | 双击有效包后作为新项目打开，有编辑现场时沿用保存关闭确认，用户拒绝切换则不导入。 | 待迁移 |
| CNV-067 | 异常文件 | electron/canvas-window.test.ts:2258 | 打开损坏文件、错误类型或非普通独立文件时在切换前拒绝，未登录或中途换号不导入。 | 部分实现 |

## 视图、导航与编辑

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| CNV-068 | 空画布 | canvas-v2/src/editor/canvas-empty-guide.test.ts:23 | 打开无节点项目，显示开始指引和操作入口，首次添加成功后退场。 | 待实机 |
| CNV-069 | 选择与平移 | canvas-v2/src/App.tsx:9386 | 左键框选覆盖部分即可选中，Shift 叠选，中键、右键、滚动或空格按住拖动平移，双击不额外缩放。 | 部分实现 |
| CNV-070 | 点选与拖动 | canvas-v2/src/App.tsx:9398 | 选中的节点与边浮到前面，点击输入框时不足三像素的抖动不拖走节点。 | 部分实现 |
| CNV-071 | 状态栏 | canvas-v2/src/App.tsx:9641 | 依次选择节点、清空选择、改变缩放和上游内容，核对选中数、节点边数、缩放、待更新数及媒体连接状态。 | 部分实现 |
| CNV-072 | 专注模式 | canvas-v2/src/App.tsx:9189 | 切换专注模式隐藏再恢复侧栏，节点位置和视口中心保持不变。 | 待迁移 |
| CNV-073 | 适配和聚焦 | canvas-v2/src/editor/viewport-restoration-app.test.ts:27 | 分别适配全部、切换总览和聚焦选区，节点操作区不被固定面板遮挡，空选区不可聚焦。 | 部分实现 |
| CNV-074 | 视口恢复 | canvas-v2/src/editor/viewport-restoration-app.test.ts:76 | 打开项目后尚未完成视口恢复时手动平移或缩放，迟到的恢复不得抢回视图。 | 待迁移 |
| CNV-075 | 超大画布 | canvas-v2/src/editor/canvas-viewport.test.ts:26 | 用间距极远的多层分组测试适配，全部可见，读入无效缩放时保留图。 | 待迁移 |
| CNV-076 | 缩放简略显示 | canvas-v2/src/nodes/node-lod.v2.test.ts:13 | 缩小时节点切为摘要，放大恢复完整内容，临界缩放反复微调不闪烁。 | 部分实现 |
| CNV-077 | 小地图标识 | canvas-v2/src/nodes/minimap-node-color.v2.test.ts:17 | 让成功节点先待更新再失败，小地图由成功改为待更新再改为失败，不被旧颜色覆盖。 | 待迁移 |
| CNV-078 | 连线和吸附偏好 | canvas-v2/src/persistence/canvas-view-controls.test.ts:6 | 旧项目默认显示连线并开启吸附，改动只影响当前项目视图，偏好存储失败仍可编辑。 | 待迁移 |
| CNV-079 | 节点库折叠 | canvas-v2/src/persistence/canvas-ui-preferences.v2.test.ts:61 | 重开项目时节点库从收起状态开始，损坏或未知版本的偏好回退到可用状态。 | 待迁移 |
| CNV-080 | 窄窗布局 | canvas-v2/src/editor/narrow-library-app.test.ts:78 | 缩窄窗口并打开侧面板，节点库让出空间，再点节点库标签时收起挤占空间的面板，宽窗允许并存。 | 待迁移 |
| CNV-081 | 导航快捷键 | canvas-v2/src/editor/shortcuts.ts:43 | 单按 A 开关素材库，单按 Z 切换概览，Ctrl 或 Command 加 F 查找，加 K 快速插入。 | 部分实现 |
| CNV-082 | 编辑快捷键 | canvas-v2/src/editor/shortcuts.ts:47 | 用 Ctrl 或 Command 加 A、C、V、D 全选、复制、粘贴、生成副本，加 Z 撤销，加 Shift 和 Z 重做，Delete 或退格删除选中项。 | 待实机 |
| CNV-083 | 文件与运行快捷键 | canvas-v2/src/editor/shortcuts.ts:53 | 用 Ctrl 或 Command 加 S、O、回车、G、Shift 加 G、L 分别保存、打开、运行、分组、解组、布局。 | 部分实现 |
| CNV-084 | 键盘帮助 | canvas-v2/src/editor/shortcut-help.test.ts:6 | 检查帮助同时覆盖 Windows 和 macOS，输入法组合、编辑框和模态对话框内不触发画布命令。 | 部分实现 |
| CNV-085 | 查找排序 | canvas-v2/src/editor/node-search.v2.test.ts:17 | 按名称、提示词和模型查找，名称前缀优先，同一节点只列一次，提示词显示命中片段，空查询不列出全部。 | 部分实现 |
| CNV-086 | 长列表导航 | canvas-v2/src/components/canvas-palette-results.test.ts:53 | 查找和快速插入各构造 124 个匹配项，用翻页、首尾键、回车能到达最后一项，删除后不激活旧结果。 | 部分实现 |
| CNV-087 | 快速添加 | canvas-v2/src/editor/quick-node-placement-app.test.ts:75 | 在空白处双击或从工具栏连续添加节点，空闲落点保持原位，被占用时避让已有图片、嵌套子节点和锁定组。 | 部分实现 |
| CNV-088 | 新节点定位 | canvas-v2/src/editor/node-focus.test.ts:19 | 新增高节点时可见底部操作区，已可见时不移动视图，用户自行导航或删除节点后取消迟到的定位。 | 部分实现 |
| CNV-089 | 右键目标 | canvas-v2/src/editor/context-menu-scope.test.ts:12 | 右键未选节点只操作该节点，在多选内打开菜单则维持当时多选范围。 | 待迁移 |
| CNV-090 | 上下文命令 | canvas-v2/src/editor/context-menu.v2.test.ts:30 | 根据可运行、已锁定、已禁用及是否包含组切换命令，不能执行的节点不提供运行。 | 待迁移 |
| CNV-091 | 菜单焦点 | canvas-v2/src/components/CanvasContextMenu.test.ts:90 | 用方向键只走可见项，Esc 关闭并归还焦点，Tab 与外部点击不抢焦点，禁用项不触发动作。 | 待迁移 |
| CNV-092 | 选区工具栏 | canvas-v2/src/components/selection-toolbar-model.test.ts:21 | 展开两组操作，当前不可用项说明原因，锁定及运行状态与选区一致，窄屏或屏幕底部仍可操作。 | 部分实现 |
| CNV-093 | 资源树 | canvas-v2/src/components/resource-tree-model.test.ts:17 | 浏览嵌套组、折叠、按名称或编号搜索，搜索期间临时展开匹配项的祖先，范围选择不含隐藏子项。 | 部分实现 |
| CNV-094 | 树上编辑 | canvas-v2/src/components/resource-tree-model.test.ts:120 | 从资源树重命名、锁定和成组，每次操作可单步撤销和重做，保留既有组配置。 | 待迁移 |
| CNV-095 | 树菜单目标 | canvas-v2/src/components/ResourceTreeMenu.test.ts:41 | 已在画布选中甲时打开乙的行菜单，命令仅作用于乙，筛选隐藏乙时关闭菜单，焦点在树时不误删甲。 | 待迁移 |
| CNV-096 | 连续修改历史 | canvas-v2/src/store/canvas-reducer.v2.test.ts:39 | 一次拖动或缩放只生成一步撤销，连续输入可合并，停顿或插入移动操作后分开记录。 | 部分实现 |
| CNV-097 | 历史分支 | canvas-v2/src/store/canvas-reducer.v2.test.ts:286 | 撤销后移动视口仍可重做，改内容则舍弃原重做分支，连续独立修改只保留最近五十步。 | 部分实现 |
| CNV-098 | 运行中编辑 | canvas-v2/src/store/canvas-reducer.v2.test.ts:322 | 节点运行中移动或缩放其他节点，结果和进度不回退，撤销结构变化时保留仍有效的结果。 | 待迁移 |

## 分组、布局、剪贴板与连线

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| CNV-099 | 成组与解组 | canvas-v2/src/editor/grouping.v2.test.ts:12 | 选择至少两个同级节点成组再解组，保持世界坐标和连线不变，跨级或不足两个时拒绝。 | 待实机 |
| CNV-100 | 嵌套分组 | canvas-v2/src/editor/grouping.v2.test.ts:29 | 组内再次成组仍保持位置，包含父子循环、缺失父组或超深层级的请求不得写入。 | 待实机 |
| CNV-101 | 组标题与边界 | canvas-v2/src/editor/grouping-layout.test.ts:28 | 嵌套成组时为标题留空间并逐级扩展祖先，其他子节点位置不变，祖先锁定导致无法扩展时不改任何节点。 | 部分实现 |
| CNV-102 | 整理组内内容 | canvas-v2/src/editor/organize-groups.test.ts:49 | 选中组后从内向外按实际高度整理，扩张时避让邻居，无选区时整理全部组，锁定节点冲突则整体拒绝。 | 待迁移 |
| CNV-103 | 跨组对齐 | canvas-v2/src/editor/selection-layout.test.ts:43 | 选择根节点与组内节点，分别向左右、上下及两个轴的中心对齐，按真实尺寸定位，未选节点不变。 | 部分实现 |
| CNV-104 | 等距分布 | canvas-v2/src/editor/selection-layout.test.ts:72 | 选择三个以上不同大小节点，按横向和纵向分布使间距一致，锁定节点及锁定祖先固定，一步撤销恢复全部几何。 | 部分实现 |
| CNV-105 | 自动布局 | canvas-v2/src/editor/auto-layout.v2.test.ts:14 | 对有分支的图重复整理，依赖从左到右且结果稳定，其他父级和锁定节点不移动。 | 部分实现 |
| CNV-106 | 横纵排列 | canvas-v2/src/editor/group-selection-regression.test.ts:57 | 分别执行水平排列、垂直排列和智能布局，含锁定子项的组不被整体移走。 | 部分实现 |
| CNV-107 | 对齐辅助线 | canvas-v2/src/editor/snap-guides.v2.test.ts:27 | 拖近多个节点时两轴分别吸附最近边缘或中心，辅助线只跨对应节点，远离阈值或关闭吸附后自由定位。 | 待实机 |
| CNV-108 | 吸附落点 | canvas-v2/src/editor/drag-snap.v2.test.ts:29 | 松手后保存的坐标与最后吸附位置一致，同时拖多节点时相对间距不被单点吸附破坏。 | 待实机 |
| CNV-109 | 拖动复制 | canvas-v2/src/editor/alt-drag.v2.test.ts:36 | Alt 拖动复制选区和内部边，Shift 加 Alt 拖动还保留外部输入，两者都不复制外部输出。 | 待实机 |
| CNV-110 | 复制组 | canvas-v2/src/editor/alt-drag.v2.test.ts:52 | 复制组时递归复制后代并重映射父级，只复制局部子节点时留在原组。 | 待迁移 |
| CNV-111 | 选区复制 | canvas-v2/src/editor/clipboard.v2.test.ts:22 | 粘贴后节点和边均有新编号，仅保留内部连线，只偏移顶层节点，源选区与原相对位置不变。 | 部分实现 |
| CNV-112 | 粘贴校验 | canvas-v2/src/editor/clipboard.test.ts:14 | 对缺父级、非法端口、重复边、超限内容和未知可执行节点整批拒绝，不插入残缺节点。 | 部分实现 |
| CNV-113 | 复制结果 | canvas-v2/src/editor/clipboard.test.ts:33 | 副本保留可用素材、已选结果和候选顺序，剥离运行中的尝试、远程任务标识和凭据。 | 部分实现 |
| CNV-114 | 跨项目粘贴 | canvas-v2/src/App.tsx:6255 | 同一桌面工作区复制的选区可在切换项目后用系统粘贴事件还原，无法核对的外来私有素材或固定来源整批拒绝并提示创建副本。 | 部分实现 |
| CNV-115 | 文本剪贴板 | canvas-v2/src/editor/clipboard-transport.test.ts:30 | 在输入框、有文本选择或模态框时仅处理普通文本，桌面不显示主动读剪贴板的菜单项。 | 部分实现 |
| CNV-116 | 缺失上游 | canvas-v2/src/editor/copied-inputs.test.ts:21 | 只复制中间节点和下游，保留历史结果并标记待更新，复制完整依赖链则保留有效状态。 | 待迁移 |
| CNV-117 | 端口类型 | canvas-v2/src/ports.v2.test.ts:46 | 从输出端连接同类型输入应成功，未声明端口或类型不匹配时拒绝，旧文本及图像别名仍能连接。 | 待迁移 |
| CNV-118 | 多输入端口 | canvas-v2/src/ports.v2.test.ts:57 | 图像编辑允许多图引用，已有输入仍能反向接入，视频和音频不得连入图像编辑。 | 待迁移 |
| CNV-119 | 拖线新建 | canvas-v2/src/ports.v2.test.ts:144 | 从端口拖到空白处只提供兼容节点，选择后在落点创建且自动接上正确端口。 | 待迁移 |
| CNV-120 | 端口布局 | canvas-v2/src/nodes/port-geometry.v2.test.ts:24 | 左右端口分别排列，媒体预览及已出图的生成节点输出端口对齐预览中心，连线随尺寸更新。 | 部分实现 |
| CNV-121 | 连线呈现 | canvas-v2/src/edges/workflow-edge-model.v2.test.ts:38 | 连线按输出类型着色并呈曲线，选中任一端点有高亮，隐藏连线不修改图结构。 | 部分实现 |
| CNV-122 | 近端吸附 | canvas-v2/src/App.tsx:6589 | 隐藏连线后开始拖线即恢复显示，在端口重新布局时松手，八十像素以内优先匹配最近合法端口。 | 待迁移 |
| CNV-123 | 更换连接端点 | canvas-v2/src/store/canvas-reducer.v2.test.ts:76 | 把已有边改接到合法节点，一步撤销恢复，失效节点不能成为新端点。 | 待迁移 |
| CNV-124 | 线上插入 | canvas-v2/src/store/canvas-reducer.v2.test.ts:188 | 由连线上的操作插入节点，旧边变为经新节点的两段连线，一步撤销还原。 | 待迁移 |
| CNV-125 | 拖入连线 | canvas-v2/src/store/canvas-reducer.v2.test.ts:95 | 拖已有兼容节点到最近连线使其串入，不允许伪造未穿过该节点的连接，一步撤销还原。 | 待迁移 |
| CNV-126 | 落线排除 | canvas-v2/src/editor/edge-drop.v2.test.ts:31 | 拖动节点靠近自己的连线或超出容差时不插入，多条可选时只突出最近的有效线段。 | 待迁移 |
| CNV-127 | 划断连线 | canvas-v2/src/editor/cut-gesture.v2.test.ts:39 | 沿折线划过多条边，只删除命中项，同一条边多次经过只处理一次，未命中项保留。 | 待迁移 |
| CNV-128 | 中止划线 | canvas-v2/src/editor/cut-stroke.test.ts:82 | 按住 Ctrl 只点不拖不得切断，丢失焦点、取消指针或切换项目后清空预览且不误删。 | 待迁移 |
| CNV-129 | 删除后续接 | canvas-v2/src/editor/bridge-edges.v2.test.ts:9 | 只删除链中节点时为同类型上下游补线，不重复已有边，不连接两端也要删除的节点。 | 待迁移 |
| CNV-130 | 主动删线 | canvas-v2/src/App.tsx:8562 | 同时选择中间节点和边再删除，不自动补回用户主动删除的连线。 | 待迁移 |

## 节点、模型来源与画布生成

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| CNV-131 | 新旧节点 | canvas-v2/src/domain/node-registry.v2.test.ts:15 | 在节点库新建图像节点，旧版 image-edit 可以读入但不单列为插入项，旧文本和图像别名仍可解析。 | 待迁移 |
| CNV-132 | 默认参数 | canvas-v2/src/domain/node-registry.v2.test.ts:23 | 创建两个同类节点，修改其中一个不影响另一个，便签、组和未知占位不提供独立执行操作。 | 待迁移 |
| CNV-133 | 节点编辑栏 | canvas-v2/src/nodes/WorkflowNodes.test.ts:238 | 选中生成节点后展开、收起参数栏，仅显示当前类型与模型支持的参数，更换自定义名称后控件仍可用。 | 待迁移 |
| CNV-134 | 参数摘要 | canvas-v2/src/nodes/WorkflowNodes.test.ts:361 | 生成前显示预计请求尺寸，成功后显示素材实际尺寸，重跑失败展示错误并保留原结果。 | 待迁移 |
| CNV-135 | 检查器 | canvas-v2/src/components/canvas-inspector-model.v2.test.ts:18 | 选择节点核对输入输出类型、单多值及连接数，切换选区只更新当前对象，缺少提示词时给出空状态。 | 待迁移 |
| CNV-136 | 节点操作 | canvas-v2/src/nodes/node-run-toolbar.test.ts:25 | 被动输入与组不显示运行操作，单选可运行节点显示范围命令，禁用、运行中和模型不可用时给出原因。 | 待迁移 |
| CNV-137 | 路由首个可用 | canvas-v2/src/runtime/router-strategy.test.ts:32 | 按已保存的连线顺序，选择第一段非空文本以及各类媒体的首个可用输入，缺少的类型不伪造值。 | 待迁移 |
| CNV-138 | 路由全部输入 | canvas-v2/src/runtime/router-strategy.test.ts:40 | 选择全部传递后保留原始次序、空位和重复媒体，单条下游连接能收到多张图片。 | 待迁移 |
| CNV-139 | 旧路由兼容 | canvas-v2/src/runtime/router-strategy-app.test.ts:15 | 不带策略的旧路由沿用原行为，明确选择保留全部的旧配置继续传全量，未知版本阻止运行。 | 待迁移 |
| CNV-140 | 候选画廊 | electron/canvas-node-executors.test.ts:586 | 接入多种媒体时按优先类型聚合同类输入，保持连线顺序，在画廊选择结果再交给下游。 | 待迁移 |
| CNV-141 | 最终输出 | canvas-v2/src/nodes/WorkflowNodes.test.ts:162 | 将文本和图像同时接入输出节点，显示两种结果且文本可复用，不提供虚假的文本输入框。 | 待迁移 |
| CNV-142 | 画布余额 | canvas-v2/src/components/AccountBalanceChip.test.ts:19 | 登录后工具栏显示账号类型、脱敏名称和余额，读不到时显示占位，退出后隐藏，运行结束刷新。 | 待迁移 |
| CNV-143 | 刷新分组 | canvas-v2/src/library/group-catalog.v2.test.ts:13 | 同时展开、聚焦和点击来源选择器合并重复读取，刷新分组倍率不自动切换或准备密钥，失败保留旧列表且可重试。 | 待迁移 |
| CNV-144 | 双站默认分组 | canvas-v2/src/library/media-groups.v2.test.ts:70 | 分别打开星芒和历史账号项目，按站点实际可用分组初始化，历史站不自动填入视频分组，已保存的有效选择优先。 | 待迁移 |
| CNV-145 | 旧分组名称 | canvas-v2/src/library/media-groups.v2.test.ts:113 | 旧名和新名同时存在时保留旧名，旧名消失且新分组可明确识别时迁移默认配置。 | 待迁移 |
| CNV-146 | 独立准备 | canvas-v2/src/library/media-preparation.test.ts:34 | 来源异步准备时先就绪的文本和图片可用，其他来源失败不清空已就绪模型，也不妨碍本地编辑。 | 待迁移 |
| CNV-147 | 模型下架 | canvas-v2/src/library/media-preparation.test.ts:295 | 已存模型下架时保留原值并在运行前提示处理，切换项目或来源后丢弃旧请求结果。 | 待迁移 |
| CNV-148 | 节点固定来源 | canvas-v2/src/runtime/node-source-routing.test.ts:42 | 保存节点单独指定的来源，重开及确认运行时仍用该来源，取消固定后恢复项目继承。 | 待迁移 |
| CNV-149 | 来源失效 | canvas-v2/src/runtime/node-source-routing.test.ts:59 | 固定分组丢失、准备中、失败或用途不符时阻止生成，即使默认组有同名模型也不替换。 | 待迁移 |
| CNV-150 | 图像预设顺序 | canvas-v2/src/models.gpt-image-25.test.ts:23 | 账号含对应三款预设时按 Flare、GPT Image 2、Sunburst 顺序显示，已有项目保留原模型。 | 待迁移 |
| CNV-151 | 型号分类 | canvas-v2/src/models.image-families.test.ts:97 | 账号提供带或不带系列前缀的 Nano Banana 图像模型时进入图像选择器，文本选择器排除已知媒体型号。 | 待迁移 |
| CNV-152 | 模型能力 | canvas-v2/src/models.image-families.test.ts:137 | Gemini 系列按支持比例配置，可用参考图编辑，不显示不支持的质量或蒙版选项，厂商自行定尺寸的型号不承诺具体像素。 | 待迁移 |
| CNV-153 | 清晰度切换 | canvas-v2/src/runtime/image-resolution-selection.test.ts:15 | 选择受像素上限约束的方图时禁用不兼容的 4K 但保留旧选项，切回可用宽屏后恢复选择。 | 待迁移 |
| CNV-154 | 图像请求尺寸 | canvas-v2/src/runtime/image-request-parameters.test.ts:58 | 输入超范围、非允许步长或非法宽高的 GPT Image 尺寸时在提交前拒绝，合法预设才发送。 | 待迁移 |
| CNV-155 | 按型号传参 | canvas-v2/src/runtime/image-request-parameters.test.ts:79 | 使用由厂商定尺寸的即梦或 Grok 型号，不发送旧尺寸或质量，切换回原型号时不损坏草稿。 | 待迁移 |
| CNV-156 | 生成隔离 | electron/canvas-window.test.ts:2602 | 在画布内切换分组、生成和编辑图片，模拟服务确认由宿主按当前账户执行，画布响应和工程均不含明文密钥。 | 待迁移 |
| CNV-157 | 文生图与修图 | electron/canvas-node-executors.test.ts:105 | 未连参考图时执行文生图，接入有效参考图后改走编辑，旧编辑节点缺少本地图或型号不支持时在付费前失败。 | 待迁移 |
| CNV-158 | 参考图角色 | electron/canvas-reference-order.test.ts:115 | 调整图像角色和顺序后按角色排图并在提示词前标明角色，断开的槽位、未分配的图或重复绑定阻止发送。 | 待迁移 |
| CNV-159 | 参考图计数 | canvas-v2/src/runtime/generation-image-inputs.test.ts:25 | 同一素材多次接入或同时接入宫格整批和当前切片时合并重复引用，已知超量在预检阻止，未知批次在运行时复核。 | 待迁移 |
| CNV-160 | 文字生成 | electron/canvas-node-executors.test.ts:642 | 连接多个上游文本和图片，按顺序与本节点提示词合成一条用户消息，存下模型回复并可继续向下游传递。 | 待迁移 |
| CNV-161 | 文字输入与结果 | electron/canvas-node-executors.test.ts:772 | 纯空白且无上游文本、模型不支持配图、输出超长或被截断时提示失败，不用半份结果覆盖旧正文。 | 待迁移 |
| CNV-162 | 文字模型读图 | canvas-v2/src/runtime/text-image-input.test.ts:5 | 已审核的确切型号可接入最多四图，未知或近似别名仅保留纯文字使用，第五张在提交前阻止。 | 待迁移 |
| CNV-163 | 配图校验 | electron/canvas-text-image-input.test.ts:60 | 缺图、非图片、单图或总量超限时不发请求，同图在不同槽位重复使用时按实际发送次数计算总量。 | 待迁移 |
| CNV-164 | 桌面能力边界 | electron/canvas-kernel-capabilities.test.ts:28 | 默认桌面不提供文字联网搜索、音频生成、云端和 Agent 执行，旧图携带不支持的运行选项时提示不兼容，不能默默照常收费。 | 待迁移 |

## 运行范围、费用与任务恢复

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| CNV-165 | 全部与待更新 | canvas-v2/src/App.tsx:6659 | 运行全部覆盖所有可运行节点，只运行改过的则包含待更新节点及其必需依赖，空图或没有改动时对应选项不可用。 | 部分实现 |
| CNV-166 | 选区与单节点 | canvas-v2/src/App.tsx:6661 | 运行选区补上所需上游，运行到此只执行到目标，从此向后包含目标和后继及必要依赖，后两项要求恰好一个可运行目标。 | 部分实现 |
| CNV-167 | 确认期间改图 | canvas-v2/src/App.tsx:6708 | 打开预检后修改节点，再确认时重新计算并要求复核，不能沿用旧的付费确认。 | 待迁移 |
| CNV-168 | 运行前保存 | canvas-v2/src/App.tsx:6731 | 项目写入失败或保存期间失去执行权限时不启动，成功后运行关联当前图和项目并打开运行记录。 | 待迁移 |
| CNV-169 | 定位阻塞项 | canvas-v2/src/components/RunPreflight.test.ts:43 | 预检显示本地拼图、平铺参数错误或缺素材时能定位具体节点，模型分组问题另给配置入口，点击定位不执行。 | 部分实现 |
| CNV-170 | 跳过链 | canvas-v2/src/runtime/run-preflight.v2.test.ts:67 | 禁用上游时其后继显示跳过，无关可运行分支继续，跳过链不要求准备付费模型。 | 部分实现 |
| CNV-171 | 已有结果提示 | canvas-v2/src/runtime/run-preflight-kept-result.test.ts:42 | 预检保留最大请求数并单列可能复用的结果，已编辑、被阻止或明确要求重做的目标不计为可复用。 | 待迁移 |
| CNV-172 | 预估费用 | canvas-v2/src/runtime/run-quote.test.ts:40 | 使用模拟价格、分组倍率和最大请求数核算，排除缓存、跳过、阻塞与本地操作，价格未知时列出无法估价的项。 | 待迁移 |
| CNV-173 | 估价状态 | canvas-v2/src/runtime/run-quote.test.ts:65 | 读取时提示等待，无法定价不显示为免费，极小非零费用仍可识别为估算。 | 待迁移 |
| CNV-174 | 价格来源 | electron/canvas-price-snapshot.test.ts:43 | 仅使用可用的按次价格，忽略按量、表达式和异常定价，刷新失败可保留上次有效值，换账号丢弃旧价格。 | 待迁移 |
| CNV-175 | 频率与并发 | electron/canvas-generation-admission.test.ts:5 | 同一画布连续提交达到并发或时间窗口限额后拒绝超额请求，其他窗口独立计数，失败后释放容量。 | 待迁移 |
| CNV-176 | 并行运行 | electron/canvas-run-service.test.ts:489 | 同时运行不交叠的同级生成节点可以并行，重复提交碰到已锁目标不得重复执行。 | 待迁移 |
| CNV-177 | 持久化门槛 | electron/canvas-run-service.test.ts:543 | 模拟初始运行记录无法写入、版本过期或请求数超限，均不得发出付费请求。 | 待迁移 |
| CNV-178 | 请求预算 | electron/canvas-run-engine.test.ts:73 | 并行多张出图与其他生成任务同时运行时逐次扣减允许请求数，达到上限不再发出新请求。 | 待迁移 |
| CNV-179 | 依赖顺序 | electron/canvas-run-engine.test.ts:233 | 在菱形依赖图中先运行共同上游，分支可并行，汇合的文本按连线顺序拼接，不随完成顺序变化。 | 待迁移 |
| CNV-180 | 分支失败 | electron/canvas-run-engine.test.ts:358 | 使一条上游分支失败，该链后继跳过，独立分支成功保留，整体结果可区分部分成功。 | 待迁移 |
| CNV-181 | 无效图 | electron/canvas-run-engine.test.ts:396 | 执行图含循环、缺节点或范围内不支持的类型时在执行前拒绝，范围外不支持的节点不阻止合法范围。 | 待迁移 |
| CNV-182 | 任务取消 | electron/canvas-run-engine.test.ts:452 | 开始后取消，已发任务只收到一次取消，未发任务不再启动，迟到的普通结果不把取消覆盖为成功。 | 待迁移 |
| CNV-183 | 事件顺序 | canvas-v2/src/runtime/run-events.v2.test.ts:42 | 同阶段不同进度分别展示，重复、过期、未知事件和其他工程版本的终态不得覆盖当前进度。 | 待迁移 |
| CNV-184 | 运行记录 | canvas-v2/src/components/RunInspector.labels.test.ts:32 | 查看时间线和节点记录，优先显示自定义名称，再用节点类型和编号兜底，时间格式不随系统语言变化。 | 待迁移 |
| CNV-185 | 记录容量 | electron/canvas-run-store.test.ts:82 | 按账号隔离并按最新优先展示，达到容量时先淘汰旧记录和旧缓存，单条超限不得覆盖已有历史。 | 待迁移 |
| CNV-186 | 重启恢复 | electron/canvas-run-store.test.ts:168 | 模拟执行中退出再启动，非终态记录恢复为已中断，不自动重放付费请求。 | 待迁移 |
| CNV-187 | 损坏记录 | electron/canvas-run-store.test.ts:329 | 遇到损坏历史先备份再以空历史继续，临时文件占用或无法备份时保留原文件。 | 待迁移 |
| CNV-188 | 结果来源 | electron/canvas-run-store.test.ts:452 | 通过缓存再次使用产物，素材仍能追溯原始生成记录，素材已不存在或归属变化时失效。 | 待迁移 |
| CNV-189 | 已有结果复用 | electron/canvas-run-engine.test.ts:823 | 复制项目后按相同输入运行，优先复用仍可验证的展示结果，输入改变或明确运行到目标节点时才重新生成对应结果。 | 待迁移 |
| CNV-190 | 无法核对候选 | electron/canvas-run-engine.test.ts:896 | 用户切回旧候选后历史已淘汰时停止并提示，不能擅自把最新候选传给下游。 | 待迁移 |
| CNV-191 | 切换结果 | canvas-v2/src/runtime/run-projection.v2.test.ts:145 | 从最近或更早的批次选取候选，更新当前结果并只标记受影响的下游待更新，重复选择同一项不引起变动。 | 待迁移 |
| CNV-192 | 重跑失败 | canvas-v2/src/runtime/run-projection.v2.test.ts:215 | 再次运行失败仍显示之前的成功产物，保留失败记录，终态清除临时运行进度。 | 待迁移 |
| CNV-193 | 张数配置 | canvas-v2/src/runtime/image-candidate-count.test.ts:26 | 图像节点设为一至四张，保存、重开和撤销保持张数，旧文件缺省一张，零、五及非整数不得保存或执行。 | 待迁移 |
| CNV-194 | 多图出图 | electron/canvas-run-engine.test.ts:1060 | 选择四张时发出四次独立单图请求，按槽位顺序收集，完成先后不影响顺序，每张单独记录费用依据。 | 待迁移 |
| CNV-195 | 补齐失败候选 | electron/canvas-run-engine.test.ts:1128 | 四张中一张失败时保留三张，普通重跑只补缺项，提高数量只补新增项，明确重新生成则重做目标全批。 | 待迁移 |
| CNV-196 | 指定候选 | electron/canvas-run-engine.test.ts:1206 | 选用批次中间一张后，单图下游收到所选图片，历史重新投影不得恢复为第一张。 | 待迁移 |
| CNV-197 | 批次一致性 | canvas-v2/src/runtime/image-candidate-batch.test.ts:44 | 合并部分候选时不混入其他批次，修改目标张数后迟到的旧选择不能应用。 | 待迁移 |
| CNV-198 | 实扣依据 | electron/canvas-run-charges.test.ts:50 | 仅实际发出的请求参与费用核对，本地任务及发送前失败不产生费用记录，按返回编号匹配账单。 | 待迁移 |
| CNV-199 | 延后核账 | electron/canvas-run-charges.test.ts:105 | 模拟账单延迟后重查，已匹配项显示金额，未确认成功项、缺编号或账单读取失败时提示待核对。 | 待迁移 |
| CNV-200 | 费用展示 | canvas-v2/src/components/run-charge-display.test.ts:46 | 运行结束后收到核账结果，运行总览和每个节点单独显示实扣，节点详情同步显示对应消耗。 | 待迁移 |
| CNV-201 | 补下载 | electron/canvas-run-service.test.ts:904 | 生成已付费但下载失败时，用原运行和节点重新下载并补回记录，模拟服务确认未重新提交生成，其他项目不得取用。 | 待迁移 |
| CNV-202 | 补下载状态 | canvas-v2/src/runtime/download-recovery-app.test.ts:113 | 重复点击只下载一次，可重试错误保留按钮，链接过期撤下，批次中已经补回的图片不丢失。 | 待迁移 |
| CNV-203 | 迟到的补图 | canvas-v2/src/runtime/download-recovery-app.test.ts:166 | 下载期间输入变化只保留为候选，节点已重跑或项目已切换时不覆盖当前结果。 | 待迁移 |
| CNV-204 | 已停止任务补图 | canvas-v2/src/runtime/download-recovery-app.test.ts:261 | 任务停止后宿主确认已有成图但未下载，符合条件的原节点显示重新下载及原因，不自动恢复运行。 | 待迁移 |

## 独立素材库与项目素材

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| CNV-205 | 独立图片库 | canvas-v2/src/components/account-asset-library.test.ts:50 | 在项目中心打开账号素材库，只列出可显示且未回收的图片，按最新优先分页，搜索后总量缩小自动回到有效页。 | 待迁移 |
| CNV-206 | 独立只读预览 | canvas-v2/src/components/account-asset-library.test.ts:98 | 打开一张图、保存至本机再返回，不提供重命名、删除或添加到画布，空库、搜索无结果和读取失败可区分。 | 待迁移 |
| CNV-207 | 正在编辑时唤起 | canvas-v2/src/components/account-asset-library.test.ts:143 | 编辑项目时再从主窗口请求独立素材库，保留当前画布并提示如何进入，返回项目中心后可重新打开。 | 待迁移 |
| CNV-208 | 账号与站点隔离 | electron/canvas-project-asset-manager.test.ts:47 | 两个站点使用相同数字用户号，素材目录、查询、预览和写入结果互不串用。 | 待迁移 |
| CNV-209 | 账号聚合 | electron/canvas-project-asset-manager.test.ts:448 | 账号库同时展示全局及各未归档项目目录中的作品，复制产生的同一素材仅列一次，不可访问的目录不拖垮整页。 | 待迁移 |
| CNV-210 | 项目归属 | electron/canvas-project-asset-manager.test.ts:308 | 分别在两个项目中导入和生成媒体，文件保存到各自项目目录，原全局素材不被替换。 | 待迁移 |
| CNV-211 | 副本可用 | electron/canvas-project-asset-manager.test.ts:109 | 原项目素材消失时能找到仍有效的项目副本，唯一副本已失效时不冒充可用素材。 | 待迁移 |
| CNV-212 | 停止后的产物 | electron/canvas-project-asset-manager.test.ts:204 | 付费后停止仍拿到的图片归入实际发起账号并带停止标识，仍保留已有标签。 | 待迁移 |
| CNV-213 | 主窗口送入项目 | electron/canvas-project-media-intake.test.ts:100 | 把账号下的图片、音频或视频送入指定未归档项目，原件保留，重复送入不增加重复行，回收过的副本恢复。 | 待迁移 |
| CNV-214 | 入库前核对 | electron/canvas-project-media-intake.test.ts:219 | 类型不符、内容损坏、文件缺失、非本账号或目标项目不可用时不更改项目，提示不暴露本机路径。 | 待迁移 |
| CNV-215 | 素材新建项目 | electron/canvas-project-media-intake.test.ts:281 | 从媒体选择新项目后在默认目录创建并放入素材，登记失败撤回本次新增目录和文件。 | 待迁移 |
| CNV-216 | 单图新建项目 | electron/canvas-project-image-intake.test.ts:193 | 从一张账号图片创建项目，库内可找到该图，取消或失败不损坏源图。 | 待迁移 |
| CNV-217 | 文件和绘制内容 | electron/canvas-preload.test.ts:155 | 拖入本机文件走系统文件来源，编辑器生成的图片按内容导入，无路径的非图文件不接受。 | 待迁移 |
| CNV-218 | 图片字节导入 | electron/canvas-byte-upload.test.ts:33 | 对无路径图片按文件头确认 PNG、JPEG 或 WebP，任一边超过 8192 像素或内容为空时拒绝。 | 待迁移 |
| CNV-219 | 导入频率 | electron/canvas-byte-upload.test.ts:61 | 单窗口最多同时保存两张，一分钟累计超过二十次或 100 MB 时拒绝超额保存。 | 待迁移 |
| CNV-220 | 连续导入 | canvas-v2/src/editor/asset-placement-app.test.ts:111 | 连续选择五份素材并反向完成导入，每个新节点避开已有内容，显示尺寸补齐不额外产生撤销记录。 | 待迁移 |
| CNV-221 | 指定落点 | canvas-v2/src/editor/asset-placement-app.test.ts:158 | 明确拖放时即使目标已有内容仍尊重落点，不自动抢走视口，旧项目的迟到导入不作用到新项目。 | 待迁移 |
| CNV-222 | 替换输入 | canvas-v2/src/library/bind-media-asset.test.ts:117 | 将同类媒体绑定到已有输入节点，更新尺寸等元数据，只标记当前后继待更新，上传期间的其他编辑保留。 | 待迁移 |
| CNV-223 | 绑定中断 | canvas-v2/src/library/bind-media-asset.test.ts:93 | 选择取消、目标已删除或被改为另一类型时不复活旧节点，失败不增加历史记录。 | 待迁移 |
| CNV-224 | 分类与排序 | electron/canvas-contract.ts:389 | 在项目素材库切换全部、收藏、最近和回收站，按媒体类型、来源、标签及关键词筛选，再按时间、使用时间或名称排列。 | 待迁移 |
| CNV-225 | 查找相似 | electron/canvas-contract.ts:399 | 从详情按完整提示词、同一次运行或同一节点筛选，先筛完整集合后分页，清除各筛选条件可恢复原列表。 | 待迁移 |
| CNV-226 | 列表时序 | canvas-v2/src/library/asset-library-app.test.ts:33 | 连续切换筛选，旧请求最后到达时不覆盖新页、加载状态或错误，写入结束按最新查询刷新。 | 待迁移 |
| CNV-227 | 空状态 | canvas-v2/src/components/asset-empty-state.v2.test.ts:7 | 空库引导导入，搜索无结果可清除查询，收藏、最近、相似筛选与回收站分别说明原因及可执行操作。 | 待迁移 |
| CNV-228 | 网格密度 | canvas-v2/src/persistence/asset-density.v2.test.ts:22 | 在三档缩略图密度间切换，重开后保留，存储禁用或版本不符时回到可用默认值。 | 待迁移 |
| CNV-229 | 网格导航 | canvas-v2/src/components/asset-grid-keyboard.v2.test.ts:5 | 方向键按行列移动，首尾键定位页端，边界不循环，重新进入网格只保留一个键盘焦点。 | 待迁移 |
| CNV-230 | 选择素材 | canvas-v2/src/components/asset-selection.v2.test.ts:59 | 单击、切换多选、Shift 范围、全选本页及 Esc 清选，锚点离开本页后重新选择不延用失效锚点。 | 待迁移 |
| CNV-231 | 批量上限 | canvas-v2/src/components/asset-batch-selection.test.ts:21 | 按显示顺序去重选择五十项可操作，五十一项或含不可用资源时明确拒绝，不截断后继续。 | 待迁移 |
| CNV-232 | 批量上画布 | canvas-v2/src/editor/asset-batch-nodes.test.ts:17 | 将多选素材拖入或添加到画布，按显示次序创建对应媒体输入并一步撤销，失效、重复或回收项使整批取消。 | 待迁移 |
| CNV-233 | 最近使用 | canvas-v2/src/components/asset-card-markup.v2.test.ts:121 | 拖起素材后取消不改变最近使用记录，成功落到画布才记录。 | 待迁移 |
| CNV-234 | 详情与来源 | canvas-v2/src/components/asset-detail-state.test.ts:10 | 查看完整提示词、素材来源和运行关联，保留刚确认的名称或收藏状态，切到另一条后迟到详情不覆盖。 | 待迁移 |
| CNV-235 | 媒体缩略图 | canvas-v2/src/components/MediaPreview.v2.test.ts:54 | 缩略图失败回退原图，原图也失败则显示占位，不循环请求，外部地址或类型不符的媒体不显示。 | 待迁移 |
| CNV-236 | 音频预览 | canvas-v2/src/components/MediaPreview.v2.test.ts:79 | 对导入音频展示归一化波形及有效时间，长音频采样有界，缺失时长不编造。 | 待迁移 |
| CNV-237 | 大图预览 | canvas-v2/src/components/media-lightbox-model.test.ts:5 | 横竖图均适配窗口，小图不强制放大，手动缩放可回退，预览键盘焦点不逃出弹窗。 | 待迁移 |
| CNV-238 | 逻辑改名 | canvas-v2/src/App.tsx:3083 | 修改素材显示名后列表与详情同步，不移动物理文件，切换项目后旧响应不修改新列表。 | 待迁移 |
| CNV-239 | 标签与收藏 | canvas-v2/src/App.tsx:3097 | 收藏再取消，编辑后重新打开确认结果，桌面最多十二个标签、每个三十二字符，忽略大小写后重复的标签不接受。 | 待迁移 |
| CNV-240 | 回收与还原 | canvas-v2/src/library/asset-library-app.test.ts:218 | 在桌面批量回收再还原，逐项处理，成功项刷新，失败项显示原因并可继续处理。 | 待迁移 |
| CNV-241 | 删除引用检查 | electron/canvas-window.test.ts:1537 | 检查素材在当前工作流、已保存项目和运行候选里的引用，精确匹配素材编号，提示词中的同样文字不算引用。 | 待迁移 |
| CNV-242 | 彻底删除 | electron/canvas-window.test.ts:1588 | 当前画布无引用但已保存项目仍引用时阻止清除，解除引用并复核后才能执行永久删除。 | 待迁移 |
| CNV-243 | 重开候选画廊 | canvas-v2/src/library/focused-gallery-assets-app.test.ts:71 | 打开项目时恢复不在首页的当前画廊素材，不借用旧运行结果，回收或标识不符的详情不能替换引用。 | 待迁移 |
| CNV-244 | 素材扩展入口 | canvas-v2/src/host-entry-points.ts:57 | 桌面缺少相应宿主方法时隐藏整包下载、溯源跳转、跨运行收集和图片标注，保留单项宿主保存及批量上画布。 | 待迁移 |

## 提示词、文本和预设

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| CNV-245 | 创作库 | canvas-v2/src/components/NodeLibrary.tsx:154 | 分别搜索节点、模板和提示词并清空查询，切换到素材速取可添加最近素材或打开完整素材库。 | 待迁移 |
| CNV-246 | 上游提及 | canvas-v2/src/components/PromptEditor.v2.test.ts:9 | 在光标处输入独立 @ 触发已连接引用，选择只替换当前查询，普通文本内的符号不弹出菜单。 | 待迁移 |
| CNV-247 | 拖入引用 | canvas-v2/src/components/PromptEditor.v2.test.ts:59 | 拖动媒体引用到文本中间，按落点插入并留出间隔，退格或删除按整段引用处理，连线保持不变。 | 待迁移 |
| CNV-248 | 引用来源 | canvas-v2/src/components/upstream-references.v2.test.ts:30 | 只显示直接连入的素材及已采用结果，切换预览不替换实际引用，重命名或重新接线后刷新标签。 | 待迁移 |
| CNV-249 | 批量引用 | canvas-v2/src/components/upstream-references.test.ts:89 | 同时接入当前切片和整组切片、全部传递的路由时分别展示各槽位，保存稳定编号与次序。 | 待迁移 |
| CNV-250 | 预设快捷插入 | canvas-v2/src/components/prompt-shortcuts.test.ts:14 | 在开头或空格后键入井号按名称与标签查找，选择后在查询处插入可编辑全文，过期选区或超长正文不作部分插入。 | 待迁移 |
| CNV-251 | 官方提示词 | canvas-v2/src/library/prompt-references.test.ts:15 | 以短标签显示官方条目，保存真实正文和版本，重复引用各自独立，展开后正文可编辑。 | 待迁移 |
| CNV-252 | 标签编辑 | canvas-v2/src/library/prompt-references.test.ts:56 | 局部选择标签再复制、剪切或替换时按完整标签处理，撤销能还原，粘贴外部标记仅作为普通文本。 | 待迁移 |
| CNV-253 | 提交正文 | canvas-v2/src/persistence/prompt-references-roundtrip.test.ts:69 | 运行时传递展开后的完整文字，不带内部预设编号，重新打开时无法验证的引用仍保留可读正文。 | 待迁移 |
| CNV-254 | 长提示词 | canvas-v2/src/components/prompt-editor-scroll.test.ts:27 | 长文可滚到最后一行，调整节点宽度后文本与标签的位置仍同步，不无限撑高节点。 | 待迁移 |
| CNV-255 | 弹层定位 | canvas-v2/src/components/prompt-menu-position.test.ts:16 | 在 1280×720 且缩放 118% 时打开提示菜单，靠边时改向或内部滚动，编辑表单和错误仍可访问。 | 待迁移 |
| CNV-256 | 内置预设 | canvas-v2/src/library/prompt-presets.v2.test.ts:15 | 按名称、描述和标签搜索，拖动预设到画布生成可编辑提示词，不改变原目录。 | 待迁移 |
| CNV-257 | 个人预设 | electron/canvas-prompt-preset-store.test.ts:23 | 新建、修改和删除含中文的预设，重开保留已确认结果，另一账号不可见，损坏记录不覆盖原文件。 | 待迁移 |
| CNV-258 | 预设上限 | electron/canvas-prompt-preset-store.test.ts:54 | 使用一百六十字符名称可创建、修改并重开，超过上限或空白正文时不能保存。 | 待迁移 |
| CNV-259 | 预设分组 | canvas-v2/src/components/NodeLibrary.tsx:178 | 桌面未开预设分组时不展示分组说明编辑器，仍可编辑名称和正文。 | 待迁移 |
| CNV-260 | 删除预设 | canvas-v2/src/components/NodeLibrary.tsx:194 | 确认删除后刷新目录，先前已插入的正文保持，取消或删除未确认时不误报成功。 | 待迁移 |
| CNV-261 | 预设并发 | canvas-v2/src/library/prompt-catalog.test.ts:24 | 旧目录请求最后返回时不覆盖新增、修改或已删除的预设，读取失败保留原列表，换账号立即清空。 | 待迁移 |
| CNV-262 | 摄影配置 | canvas-v2/src/editor/photography-prompt.ts:25 | 分别套用电商棚拍、自然生活、电影画面、建筑空间，修改相机、焦距、光圈、快门、感光、角度、灯光、材质和焦点后应用。 | 待迁移 |
| CNV-263 | 摄影正文 | canvas-v2/src/editor/photography-prompt.test.ts:6 | 再次应用只更新自己的摄影段，移除后保留其他文字，手工改写的歧义段或长度超限时不覆盖原文。 | 待迁移 |
| CNV-264 | 独立文字编辑 | canvas-v2/src/text-tools/CanvasTextEditor.events.test.ts:57 | 输入草稿后明确保存才更新节点，放弃前确认，失败时保留编辑器和草稿，双击保存只提交一次。 | 待迁移 |
| CNV-265 | 输入法与粘贴 | canvas-v2/src/text-tools/CanvasTextEditor.events.test.ts:81 | 输入法选词期间不触发关闭或保存，粘贴只取纯文本，超限整次拒绝且之前编辑仍可撤销。 | 待迁移 |
| CNV-266 | 文字排版 | canvas-v2/src/text-tools/text-editor-state.test.ts:5 | 对中文和表情选区切换行内格式、标题和代码块，保持字符边界与选区，撤销重做不传递到画布。 | 待迁移 |
| CNV-267 | 安全预览 | canvas-v2/src/text-tools/safe-markdown.test.ts:9 | 渲染标题、列表、引用和代码块，原始 HTML 作为文字，不请求外部图片，过长时只限制预览并说明。 | 待迁移 |
| CNV-268 | 链接处理 | canvas-v2/src/text-tools/safe-markdown.test.ts:52 | 桌面预览显示链接实际主机，点击复制地址并提示成功或失败，不支持的地址维持普通文字。 | 待迁移 |
| CNV-269 | 结果放置 | canvas-v2/src/editor/text-session-app.test.ts:101 | 将生成结果置为独立可编辑文本节点，完整保留空格与 Unicode，不自动连边或运行，可一步撤销。 | 待迁移 |
| CNV-270 | 修改输入 | canvas-v2/src/editor/text-session-app.test.ts:137 | 编辑提示后保存仅生成一条历史记录，旧结果保留，未改时不写历史。 | 待迁移 |
| CNV-271 | 运行中阅读 | canvas-v2/src/editor/text-session-app.test.ts:161 | 运行中可查看和复制先前结果，但不能改写、放置或存成预设，切换项目后旧编辑器不得再写入。 | 待迁移 |
| CNV-272 | 桌面文本导出 | canvas-v2/src/text-tools/CanvasTextEditor.events.test.ts:127 | 未开放页面下载时不提供 TXT 下载，超出预设上限时仍能读取、复制或放置全文，不截断保存。 | 待迁移 |
| CNV-273 | 文本长度 | canvas-v2/src/editor/output-text-nodes.test.ts:70 | 用三万二千字符结果和十万字符输入分别生成独立快照，越界或含空字符时拒绝，不吞掉尾部正文。 | 部分实现 |

## 行业模板、电商与建筑空间

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| CNV-274 | 模板总表 | canvas-v2/src/templates/templates.v2.test.ts:29 | 内置二十四个独立编号的模板与桌面注册表逐一相符，前三项为快速文生图、参考图改图、产品图生成短视频，不内嵌示例媒体。 | 待迁移 |
| CNV-275 | 重复实例化 | canvas-v2/src/templates/templates.v2.test.ts:49 | 同一模板插入两次，节点和边编号全部重建，后一次避开原图，编辑副本不改变模板且不自动运行。 | 待迁移 |
| CNV-276 | 模板草稿 | canvas-v2/src/templates/templates.v2.test.ts:98 | 缺必填输入时允许作为草稿打开，正式创建前核验变量、端口、节点可用性与布局，非法路径、凭据和任意地址不能充当素材。 | 待迁移 |
| CNV-277 | 目录检索 | canvas-v2/src/templates/template-catalog.v2.test.ts:26 | 按行业切换，并用名称、交付物或标签检索，创建前显示兼容性和各类请求数。 | 待迁移 |
| CNV-278 | 模板尺寸冲突 | canvas-v2/src/templates/template-catalog.test.ts:16 | 将建筑模板原始 4 比 3 尺寸与不兼容的 4K 档搭配，创建前提示并保留明确选择，不能偷偷换模型或降档。 | 待迁移 |
| CNV-279 | 模板选图 | canvas-v2/src/components/template-asset-picker-model.test.ts:21 | 模板变量独立搜索整个图片库，可翻页、上传或更换本地图片，当前画布的筛选不限制选图，翻页不丢已选项。 | 待迁移 |
| CNV-280 | 选图失败 | canvas-v2/src/components/template-asset-picker-model.test.ts:104 | 切换变量、模板或关闭后，迟到的选择和上传结果不能绑定，超时或读取失败显示重试，不能当空库。 | 待迁移 |
| CNV-281 | 防重复插入 | canvas-v2/src/components/template-submission-model.test.ts:16 | 连点确认只生成一份，失败后保留所有配置和原因，关闭后迟到的回执不能解锁另一次提交。 | 待迁移 |
| CNV-282 | 快速文生图 | canvas-v2/src/templates/builtin-templates.ts:7 | 从文字要求建立生成、候选画廊和最终输出的完整连线，插入时不发请求。 | 待迁移 |
| CNV-283 | 参考图改图 | canvas-v2/src/templates/builtin-templates.ts:38 | 从一张已登记图片和文本建立编辑分支，图像与提示词进入各自端口，再汇入候选画廊及输出。 | 待迁移 |
| CNV-284 | 角色设定卡 | canvas-v2/src/templates/catalog/industry-templates.ts:209 | 选择角色设定模板，建立四张多视图候选的生成配置，保留横向画幅及可编辑要求。 | 待迁移 |
| CNV-285 | 漫画素材 | canvas-v2/src/templates/catalog/industry-templates.ts:213 | 六格条漫按同一角色引用建立六个分支各四份候选，线稿上色使用单一线稿建立四份候选，不自动拼版。 | 待迁移 |
| CNV-286 | 教育素材 | canvas-v2/src/templates/catalog/industry-templates.ts:215 | 十二页绘本生成十二组双候选配置，课件插图四组各两张，检查总请求数分别为二十四和八。 | 待迁移 |
| CNV-287 | 商品素材 | canvas-v2/src/templates/catalog/industry-templates.ts:217 | 白底图配置一组四张方图，场景图配置三组各两张，主图规格分别配置方、竖、横各两张。 | 待迁移 |
| CNV-288 | 建筑空间模板 | canvas-v2/src/templates/catalog/industry-templates.ts:220 | 毛坯房模板创建六种风格各两张，体块草模与旧改立面各四张，保留用途提示和原图绑定。 | 待迁移 |
| CNV-289 | 社交封面 | canvas-v2/src/templates/catalog/industry-templates.ts:223 | 选择封面模板生成四张 3 比 4 的底图配置，提示文字排版范围。 | 待迁移 |
| CNV-290 | 游戏美术 | canvas-v2/src/templates/catalog/industry-templates.ts:225 | 图标套系以图标为参考配置四张方图，立绘差分以角色定稿配置四张竖图，明确交付限制。 | 待迁移 |
| CNV-291 | 场景入口 | canvas-v2/src/App.tsx:9248 | 在桌面场景模板开启时可进入电商、室内与室外任务，禁用场景能力后隐藏对应入口，运行中不可新建室内外任务。 | 待迁移 |
| CNV-292 | 电商任务类型 | canvas-v2/src/commerce/commerce-task.ts:36 | 分别建立材质优化 A、材质优化 B、风格转绘、参考风格迁移及商品多角度，重开保留各自类型与独有参数。 | 待迁移 |
| CNV-293 | 保持项 | canvas-v2/src/commerce/commerce-task.ts:42 | 自由选择形状、颜色、标识和构图，允许全部取消，多角度默认不锁构图，重复或未知保持项拒绝。 | 待迁移 |
| CNV-294 | 材质强度 | canvas-v2/src/components/CommerceTaskDialog.tsx:142 | 滑杆和数值输入同步，范围零至一，强度体现在可查看的文字指令中，不发送不支持的原生重绘参数。 | 待迁移 |
| CNV-295 | 材质优化尺寸 | canvas-v2/src/components/CommerceTaskDialog.tsx:143 | B 按原图实际宽高与一至二倍倍率派生唯一目标尺寸，512 方图选两倍应为 1024 方图，原图尺寸缺失时提示。 | 待迁移 |
| CNV-296 | 严格尺寸 | electron/canvas-scene-tasks.test.ts:298 | 模拟型号无法精确输出材质优化 B 所需尺寸，应在付费前拒绝，不能擅自缩放请求。 | 待迁移 |
| CNV-297 | 蒙版入口 | canvas-v2/src/commerce/commerce-workflow.test.ts:61 | 材质优化 A 生成可用蒙版的编辑节点，其他电商类型不自动附加蒙版。 | 待迁移 |
| CNV-298 | 多视角商品 | canvas-v2/src/commerce/commerce-workflow.test.ts:42 | 选择正、背、左、右、四分之三和俯视六个角度，每支四张，自动分析只建一个可见的共享分析节点。 | 待迁移 |
| CNV-299 | 风格转绘 | canvas-v2/src/commerce/commerce-task.ts:23 | 遍历棚拍、电影、水彩、水墨、油画、素描、平面、黏土、剪纸、复古和像素预设，确认指令和保存选择对应。 | 待迁移 |
| CNV-300 | 风格参考与分析 | canvas-v2/src/commerce/image-task-preflight.test.ts:31 | 原图和参考图按角色绑定，选自动分析时独立计入文字请求，缺少角色或删除原图不能退化为文生图。 | 待迁移 |
| CNV-301 | 电商改图 | canvas-v2/src/commerce/commerce-edit-application.test.ts:66 | 只为替换原图的视角新建独立分析，保留其他视角、共享输入和补充要求，锁定或输入已变化时整次拒绝。 | 待迁移 |
| CNV-302 | 室内一键渲染 | canvas-v2/src/interior/interior-workflow.test.ts:12 | 选一张原图、配置一至四张候选，创建一条可编辑图像任务和画廊，无隐藏分析、无自动生成，未选模型可留待配置。 | 待迁移 |
| CNV-303 | 室内氛围 | canvas-v2/src/components/InteriorTaskDialog.tsx:120 | 切换摆件、人物、封闭空间、灯光，结合天气、时段、窗外景观和滤镜核对指令，关闭选项不生成删除原物的要求。 | 待迁移 |
| CNV-304 | 室内补充要求 | canvas-v2/src/components/InteriorTaskDialog.tsx:122 | 配置补充文字并核对完整预览，保存到节点继续编辑，确认取消才放弃草稿。 | 待迁移 |
| CNV-305 | 室内参数调整 | canvas-v2/src/interior/interior-edit-application.test.ts:60 | 修改参数保留旧候选及采用结果，换图仅为当前任务建立独立输入，原连接和兄弟任务不变。 | 待迁移 |
| CNV-306 | 室内原图定位 | canvas-v2/src/interior/interior-edit-application.test.ts:154 | 选择宫格中的指定切片，修改后仍绑定同一位置，越界、缺失、状态变化或多出未分配输入时拒绝提交。 | 待迁移 |
| CNV-307 | 室外创作 | canvas-v2/src/exterior/exterior-task.ts:16 | 分别创建室外一键渲染、室外重绘、景观改造、建筑立面改造、室外风格迁移、门头改造，重开保留各自配置。 | 待迁移 |
| CNV-308 | 室外环境 | canvas-v2/src/exterior/exterior-task.ts:18 | 组合人物、动态模糊、灯光、色温、天气、时段、环境和远景，预览仅包含已选要求，普通生图不附加场景指令。 | 待迁移 |
| CNV-309 | 色调参考 | canvas-v2/src/components/ExteriorTaskDialog.tsx:169 | 关闭色调参考时允许单原图重绘，开启后必须有独立第二张图片，缺少时阻止提交。 | 待迁移 |
| CNV-310 | 室外创作要求 | canvas-v2/src/components/ExteriorTaskDialog.tsx:171 | 关闭自动提示时必须填写要求，开启后可查看独立分析节点指令，切换来源后继续保留表单并重新核对模型。 | 待迁移 |
| CNV-311 | 室外共享分析 | canvas-v2/src/exterior/exterior-edit-application.test.ts:25 | 修改共享分析时分出当前任务副本，独占分析可就地更新，关闭自动提示只断开此任务依赖，历史结果仍可见。 | 待迁移 |
| CNV-312 | 场景图片一致性 | electron/canvas-scene-tasks.test.ts:415 | 同一张图换两个编号仍判重复，自动分析实际读取的图片与生成任务不一致时先阻止请求，不产生费用。 | 待迁移 |

## 本地图像处理、蒙版与结果复用

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| CNV-313 | 文件选择器 | canvas-v2/src/components/AssetTray.tsx:487 | 选择 PNG、JPEG、WebP、MP4、MP3 或 WAV 可进入对应导入流程，入口标示单个素材最多 32 MB，取消不得新增节点。 | 部分实现 |
| CNV-314 | 提示词复用 | canvas-v2/src/components/AssetTray.tsx:840 | 从素材详情复制提示词或素材编号，核对剪贴板与详情完全一致，写入失败给出可手动复制的提示。 | 待迁移 |
| CNV-315 | 多图创建工具 | canvas-v2/src/editor/batch-image-related.test.ts:15 | 从不同组多选图片，按画布实际位置稳定排序，混入非图片或重复节点时拒绝，原选择保留。 | 待迁移 |
| CNV-316 | 批量接线 | canvas-v2/src/editor/batch-image-related.test.ts:69 | 将多图接入平铺池、支持的拼图或二至四图对比，一次生成目标和有序连线，不自动运行，可一步撤销。 | 待迁移 |
| CNV-317 | 关联节点 | canvas-v2/src/editor/related-nodes.test.ts:9 | 从宫格节点创建关联节点，区分当前切片和全部切片，单图输入不会收到整批选项。 | 待迁移 |
| CNV-318 | 本地预检 | canvas-v2/src/runtime/run-preflight.test.ts:198 | 仅裁剪、拼图、宫格、平铺或图层时不要求模型且无付费请求，连接付费上游则明确计入该部分。 | 待迁移 |
| CNV-319 | 图片数量 | canvas-v2/src/runtime/run-preflight.test.ts:210 | 展开批次后核对实际输入数量，图层可使用二十个有序位图输入，第二十一个或隐藏层失效引用必须阻止。 | 待迁移 |
| CNV-320 | 处理结果校验 | electron/canvas-run-preparations.test.ts:158 | 仅本次任务正在等待的图像处理可接收一至十六份 PNG，核对数量、尺寸及顺序，只入库一次，错误回执不套用。 | 待迁移 |
| CNV-321 | 工具参数 | canvas-v2/src/image-tools/image-tool-persistence.test.ts:125 | 保存再打开裁剪、拼图、宫格切分和平铺，保留配方与顺序，出现不匹配工具或未知参数时拒绝保存或导入。 | 待迁移 |
| CNV-322 | 裁剪框 | canvas-v2/src/image-tools/crop-editor-state.test.ts:9 | 按原图像素锁定自定义比例，拖动或缩放不越界，接近中心和边缘时吸附，无效比例保留原框。 | 部分实现 |
| CNV-323 | 裁剪输出 | canvas-v2/src/image-tools/crop-editor-state.test.ts:48 | 锁定输出比例后编辑宽或高、同步裁剪尺寸、旋转九十度，尺寸按新方向交换，反复取整不改变锁定比例。 | 部分实现 |
| CNV-324 | 旋转与翻转 | canvas-v2/src/image-tools/geometry.test.ts:63 | 对带四角标记的样图执行裁剪、旋转、水平及垂直翻转，核对输出像素方向和设定尺寸。 | 部分实现 |
| CNV-325 | 宫格切片 | canvas-v2/src/image-tools/geometry.test.ts:46 | 把奇数宽高图片按行切分，余数分摊后边缘像素不丢失，边距导致单格不足一像素时拒绝。 | 待实机 |
| CNV-326 | 切片输出 | electron/canvas-run-engine.test.ts:1747 | 单图连接只传当前切片，批量连接依序传全部，切换切片后下游采用新选择。 | 部分实现 |
| CNV-327 | 切片持久化 | canvas-v2/src/image-tools/image-tool-persistence.test.ts:195 | 保存重开或删除宫格后撤销，恢复各片顺序与选择，未准备好的槽位不被后来的图片占用。 | 待迁移 |
| CNV-328 | 拼接尺寸 | canvas-v2/src/image-tools/collage-layout.test.ts:12 | 横拼、竖拼按原始长宽比及间隔、边距计算输出并限制最大尺寸，固定画布下适应和铺满不拉伸原图。 | 待迁移 |
| CNV-329 | 主图拼版 | canvas-v2/src/image-tools/collage-layout.test.ts:41 | 两张或三张图片切换主图在左和主图在上，每张占独立区域，样式中的水印只绘制一次。 | 待迁移 |
| CNV-330 | 拼图模板 | canvas-v2/src/image-tools/collage-templates.test.ts:106 | 展示六个编号布局，输入数量不兼容时禁用，切换布局保留样式，预览与实际成图每格位置一致。 | 待迁移 |
| CNV-331 | 拼图顺序 | canvas-v2/src/image-tools/collage-input-sorter.test.ts:27 | 用拖动和键盘调整顺序后检查预览及导出，取消、待就绪或来源失效时不改顺序。 | 待迁移 |
| CNV-332 | 平铺选材 | canvas-v2/src/image-tools/tile-input.test.ts:18 | 默认用第一条稳定输入，切换到指定批次槽位后始终跟随该绑定，断开时提示缺失，不自动借另一张图。 | 待迁移 |
| CNV-333 | 平铺运行 | canvas-v2/src/runtime/tile-run-input.test.ts:25 | 按选区运行只准备所选贴图必需的上游，未选的付费分支不发送，明确运行全部时另行计入。 | 待迁移 |
| CNV-334 | 交替镜像 | canvas-v2/src/image-tools/geometry.test.ts:96 | 用非对称图平铺，逐列水平镜像、逐行垂直镜像，首行首列方向和预览一致。 | 待迁移 |
| CNV-335 | 平铺查看 | canvas-v2/src/image-tools/tile-controls.test.ts:51 | 处理参数锁定仍能全屏查看，切换来源后关闭旧参数编辑，不把旧草稿写到新图。 | 待迁移 |
| CNV-336 | 对比模式 | canvas-v2/src/image-tools/compare-preview.test.ts:52 | 滑动、并排、四格、透明叠加及点按切换在卡片和大图一致，透明处可辨识，零透明度也能保留。 | 待迁移 |
| CNV-337 | 并排第三图 | canvas-v2/src/image-tools/compare-preview.test.ts:104 | 可显式增加第三槽，禁用再恢复后仍保留原选择，等待或断线的图显示空位，不挪用后面的图。 | 待迁移 |
| CNV-338 | 对比偏好 | canvas-v2/src/image-tools/viewer-settings.test.ts:46 | 透明度和滑块位置互不覆盖，切换显示后重新打开仍保持各自取值，重新接线不替换已断开的图。 | 待迁移 |
| CNV-339 | 全景浏览 | canvas-v2/src/image-tools/panorama-view-state.test.ts:20 | 拖动跨越三百六十度接缝时视角连续，俯仰和缩放有界，取消手势恢复原视角，一次拖动只记一次修改。 | 待迁移 |
| CNV-340 | 全景恢复 | canvas-v2/src/image-tools/panorama-preview.test.ts:152 | 非等距柱状源给出提示，显示上下文丢失后可恢复，换图不套用旧加载结果，桌面禁止页面下载时不提供视图下载。 | 待迁移 |
| CNV-341 | 查看节点传递 | electron/canvas-node-executors.test.ts:1210 | 对比和全景节点向下游传递原图，不把查看器截图替代原素材，不新增付费生成。 | 待迁移 |
| CNV-342 | 从候选局部编辑 | canvas-v2/src/image-tools/image-mask-app.test.ts:51 | 选中第二个图像候选创建带蒙版的编辑节点，只连接这一张，原候选不变，二次调整蒙版不另建节点。 | 待迁移 |
| CNV-343 | 蒙版有效性 | canvas-v2/src/image-tools/image-mask-workflow.test.ts:81 | 蒙版只绑定一张已确认原图，擦空、来源改变、整批输入、无绑定或不支持蒙版的型号均在收费前阻止，不退化为整图生成。 | 待迁移 |
| CNV-344 | 蒙版请求 | electron/canvas-node-executors.test.ts:169 | 以单一已绑定原图和同尺寸蒙版 PNG 发起模拟编辑，尺寸不符时不调用付费服务。 | 待迁移 |
| CNV-345 | 蒙版图片 | canvas-v2/src/image-tools/image-mask-png.test.ts:40 | 输出按原有像素尺寸，保留区为黑色、绘制区为白色、整体不透明，空蒙版或取消编码不产生新图。 | 待迁移 |
| CNV-346 | 蒙版另存 | canvas-v2/src/image-tools/mask-asset-app.test.ts:178 | 有图片字节导入能力时可将蒙版存成独立图片节点，不运行模型，一步撤销和重做不重复上传。 | 待迁移 |
| CNV-347 | 关联保存 | canvas-v2/src/image-tools/mask-asset-app.test.ts:83 | 选择关联保存时生成带原图输入的节点，替换模式只改选中候选并标记下游，只有输入时不允许替换结果。 | 待迁移 |
| CNV-348 | 保存结果不明 | canvas-v2/src/image-tools/mask-asset-app.test.ts:212 | 上传无确定结果时保留草稿且不再自动上传，确认成功但加入文档失败可复用原回执。 | 待迁移 |
| CNV-349 | 快照放置 | canvas-v2/src/editor/output-image-app.test.ts:124 | 对已有处理结果校验可读取性后放为独立图片，不触发运行，当前切片或全部切片分别支持一次撤销。 | 待迁移 |
| CNV-350 | 处理并放置 | canvas-v2/src/editor/output-image-app.test.ts:147 | 需要先处理时先显示预检与付费上游，确认后成功才放置，读取失败、上游改变或项目变化时不放置，撤销重做不重跑。 | 待迁移 |

## 图层工作区与像素处理

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| CNV-351 | 起始图层 | canvas-v2/src/image-tools/layer-editor-state.test.ts:9 | 旧配方按输入顺序展开成图层，明确空白画布不重新填入上游图片，删除最后一层仍为空白。 | 待迁移 |
| CNV-352 | 新建与复制 | canvas-v2/src/image-tools/layer-editor-state.test.ts:70 | 可新建空白绘画、图片、文字和形状图层，复制出的内容和参数独立，达到二十层后不再新增。 | 待迁移 |
| CNV-353 | 单层锁定 | canvas-v2/src/image-tools/layer-editor-state.test.ts:81 | 锁定后不能移动或修改内容，仍可显隐、重命名及解锁，隐藏层不参与最终合成。 | 待迁移 |
| CNV-354 | 应用与取消 | canvas-v2/src/image-tools/layer-editor-noop-apply.test.ts:36 | 只选中图层、未修改或撤销回初始内容时退出不标记待更新，真正改变透明度、输出或背景后应用才更新节点。 | 待迁移 |
| CNV-355 | 工作区缩放 | canvas-v2/src/image-tools/layer-editor-viewport.test.ts:10 | 适配完整图片留出边距，百分之百按输出像素显示，滚轮以指针为锚，改变窗口尺寸后保持焦点并可平移回来。 | 待迁移 |
| CNV-356 | 手形工具 | canvas-v2/src/image-tools/LayerEditorViewport.tsx:115 | 切到 H 手形或按空格、中键临时平移，松开恢复绘制工具，不留下笔触。 | 待迁移 |
| CNV-357 | 图层变换 | canvas-v2/src/image-tools/LayerEditor.tsx:1377 | 旋转、缩放、平移、调透明度并分别翻转图层，核对正常、正片叠底、滤色、叠加四种混合结果。 | 待迁移 |
| CNV-358 | 图层多选 | canvas-v2/src/image-tools/layer-editor-multiselect.test.ts:25 | 切换多选和 Shift 范围选择时主选项及顺序稳定，批量改显隐或锁只记一步，包含锁定项的移动和删除整批拒绝。 | 待迁移 |
| CNV-359 | 图层编组 | canvas-v2/src/image-tools/layer-editor-groups.test.ts:20 | 同级连续图层成组时内容、次序和混合不变，折叠展开及重开保留层级，跨父级或不连续选择不得部分成组。 | 待迁移 |
| CNV-360 | 编组继承 | canvas-v2/src/image-tools/layer-editor-groups.test.ts:50 | 隐藏或锁定父组时子层受影响，恢复父组后保留子层自身状态，解组时保留有效显隐和锁定状态。 | 待迁移 |
| CNV-361 | 整组移动 | canvas-v2/src/image-tools/layer-editor-groups.test.ts:79 | 同组成员使用同一受限位移，拖动一次撤销一步，添加、复制或删除子层不破坏其他组。 | 待迁移 |
| CNV-362 | 编组深度 | canvas-v2/src/image-tools/layer-group-model.test.ts:44 | 建立四级嵌套允许，第五级拒绝，不清除已有结构。 | 待迁移 |
| CNV-363 | 图层树排序 | canvas-v2/src/image-tools/layer-editor-placement.test.ts:19 | 选中图层或子树拖到目标之前、之后或内部，只有选中项被移动，禁止拖入自身后代或跨越受保护位置。 | 待迁移 |
| CNV-364 | 文档裁剪 | canvas-v2/src/image-tools/layer-document-crop.test.ts:41 | 八向手柄保持对边稳定，裁剪取整且不可为空，多次裁剪保留隐藏、锁定和画面外图层的物理坐标与内容。 | 待迁移 |
| CNV-365 | 裁后绘画 | canvas-v2/src/image-tools/layer-document-crop.test.ts:80 | 对裁剪平移后的图层继续画笔和蒙版操作，输出与未裁前同一物理位置吻合。 | 待迁移 |
| CNV-366 | 临时选区 | canvas-v2/src/image-tools/layer-selection-history.test.ts:27 | 完成选区可撤销，不更改已有蒙版，保存重开只保留已经应用的效果，不复原临时选区或编辑器内历史。 | 待迁移 |
| CNV-367 | 选框工具 | canvas-v2/src/image-tools/LayerEditor.tsx:1329 | 分别使用矩形、椭圆、魔棒、色彩范围和快速选择，在旋转翻转图层上核对范围与指针位置一致。 | 待迁移 |
| CNV-368 | 魔棒与色域 | canvas-v2/src/image-tools/layer-raster-selection.test.ts:51 | 用两块分离同色区域测试，连续取样仅命中四邻接连通块，全局按容差选择同色，内部空洞及透明边界保留。 | 待迁移 |
| CNV-369 | 本地抠图 | canvas-v2/src/image-tools/layer-grabcut-selection.test.ts:33 | 框选前景，用前景和背景笔连续修正，透明孔洞和边缘背景保持，缺少前景或超预算时保留原图与选区。 | 待迁移 |
| CNV-370 | 快速选择修正 | canvas-v2/src/image-tools/layer-quick-selection-actions.test.ts:55 | 固定同一来源像素执行多次修正，每笔独立撤销，换图、改选择、关闭或取消时丢弃迟到结果。 | 待迁移 |
| CNV-371 | 画笔与橡皮 | canvas-v2/src/image-tools/layer-paint-state.test.ts:131 | 在可见未锁定层绘制和擦除，保留落笔末端，一笔只记一次撤销，取消不破坏已有重做分支。 | 待迁移 |
| CNV-372 | 选区蒙版 | canvas-v2/src/image-tools/layer-paint-state.test.ts:182 | 将选区转为蒙版，移除及撤销后原图、笔触和内容均可恢复，独立于橡皮操作。 | 待迁移 |
| CNV-373 | 选区边界 | canvas-v2/src/image-tools/layer-paint-state.test.ts:241 | 扩展、收缩、反选并羽化后填充或描边，按输出像素计算，每次确认保留当时的选区和羽化参数。 | 待迁移 |
| CNV-374 | 油漆桶 | canvas-v2/src/image-tools/layer-pixel-actions.test.ts:84 | 对活动选区内连通颜色填充，只改命中区域并可一步撤销，色彩范围预览须明确确认才替换选区。 | 待迁移 |
| CNV-375 | 渐变 | canvas-v2/src/image-tools/layer-vector-actions.test.ts:58 | 拖出渐变时只预览，松手记录一次，零长度、取消或锁定层不改图，旋转和翻转后方向正确。 | 待迁移 |
| CNV-376 | 钢笔路径 | canvas-v2/src/image-tools/LayerEditor.tsx:1338 | 单击设锚点、拖动设曲线柄，至少三点后可回车或双击闭合成独立层，退格去末点，Esc 放弃，当前选区可作可移除蒙版。 | 待迁移 |
| CNV-377 | 形状样式 | canvas-v2/src/image-tools/LayerEditor.tsx:1381 | 编辑形状和路径的填充、透明色、描边及宽度，重新打开后保持，锁定时不得修改。 | 待迁移 |
| CNV-378 | 多语言排版 | canvas-v2/src/image-tools/layer-text-layout.test.ts:20 | 输入中英文混排、空格与空行，改变字重和排版模式再保存，文字原文及排版不丢失。 | 待迁移 |
| CNV-379 | 文字变形 | canvas-v2/src/image-tools/layer-text-controls.test.ts:33 | 逐一选择十三种文字变形并调节正负弯曲，换样式保持已选弯度，零弯曲不改变形态，连续拖动一步撤销。 | 待迁移 |
| CNV-380 | 本机字体 | canvas-v2/src/image-tools/local-text-fonts.test.ts:15 | 明确请求后才列出本地字体，权限拒绝或已存字体缺失时显示不可用并可重试，不自动换字体或保存字体文件。 | 待迁移 |
| CNV-381 | 局部滤镜 | canvas-v2/src/image-tools/layer-filter-raster.test.ts:45 | 用模糊笔和锐化笔分别处理透明边界附近选区，硬边柔化或软边增强，不引入隐藏底色，零强度不改像素。 | 待迁移 |
| CNV-382 | 模糊与锐化 | canvas-v2/src/image-tools/layer-whole-filter.ts:15 | 分别调节高斯模糊、方框模糊、中值、基础锐化、USM 和智能锐化，检查半径、阈值或高光阴影衰减按所选工具生效。 | 待迁移 |
| CNV-383 | 纹理与轮廓 | canvas-v2/src/image-tools/layer-whole-filter.ts:18 | 在相同样图应用马赛克、添加杂色、浮雕和查找边缘，重复应用同一份原始配方应得到同一像素结果。 | 待迁移 |
| CNV-384 | 形变滤镜 | canvas-v2/src/image-tools/layer-whole-filter.ts:25 | 对网格样图应用旋转扭曲、收缩挤压、球面化及波浪，核对局部半径和位移方向，边界采样不引入黑边。 | 待迁移 |
| CNV-385 | 光学滤镜 | canvas-v2/src/image-tools/layer-whole-filter.ts:29 | 光圈模糊保持椭圆中心清晰，移轴保留清晰水平带，镜头校正能分别调节径向畸变和暗角。 | 待迁移 |
| CNV-386 | 滤镜提交 | canvas-v2/src/image-tools/layer-whole-filter-ui.test.ts:89 | 修改参数后旧预览失效，当前完整预览就绪才允许应用一次，失败可继续编辑，取消不写历史。 | 待迁移 |
| CNV-387 | 液化 | canvas-v2/src/image-tools/layer-liquify-raster.test.ts:41 | 依次使用推移、膨胀、收缩及顺逆时针旋转，按笔触顺序处理原始像素，零强度无变化，边缘透明不串色。 | 待迁移 |
| CNV-388 | 液化草稿 | canvas-v2/src/image-tools/layer-liquify-ui.test.ts:34 | 多笔草稿一次应用可整体撤销，取消不记历史，替换来源或锁定后旧操作不能提交。 | 待迁移 |
| CNV-389 | 基础调色 | canvas-v2/src/image-tools/layer-color-grade-raster.test.ts:176 | 对照样图依次调曝光、对比度、高光阴影、黑白场、色温、色调、饱和度、分色 HSL 和总曲线、通道曲线，透明度保持。 | 待迁移 |
| CNV-390 | 颗粒与暗角 | canvas-v2/src/image-tools/layer-color-grade-raster.test.ts:214 | 平移图层后效果仍跟随图层，重复渲染相同配方得到一致结果，分块边界无接缝。 | 待迁移 |
| CNV-391 | 色彩校准 | canvas-v2/src/image-tools/layer-color-calibration-raster.test.ts:63 | 调整三原色色相和饱和度时中性灰保持，单独设置阴影色调只影响对应范围。 | 待迁移 |
| CNV-392 | 质感调整 | canvas-v2/src/image-tools/layer-color-presence-raster.test.ts:25 | 分别调纹理、清晰度和去朦胧，细纹与大范围对比可区别，负向可增加雾感，关闭后原像素不变。 | 待迁移 |
| CNV-393 | 降噪与锐化 | canvas-v2/src/image-tools/layer-color-detail-raster.test.ts:24 | 在高反差样图测试明度和色彩降噪，边缘不过度混合，锐化蒙版抑制平坦区纹理，透明区域不受污染。 | 待迁移 |
| CNV-394 | 分区开关 | canvas-v2/src/image-tools/layer-color-grade-editor-state.test.ts:35 | 独立暂时关闭、恢复及重设某一调色区，未重设部分及暂时关闭的参数原样保留。 | 待迁移 |
| CNV-395 | LUT | canvas-v2/src/image-tools/layer-color-lut-controls.test.ts:13 | 选内置调色表并调强度，设为零或关闭仍保留选择，显式清除后恢复无调色表状态。 | 待迁移 |
| CNV-396 | 外部调色表 | canvas-v2/src/image-tools/LayerColorGradeEditor.tsx:256 | 桌面没有导入方法时选择外部 LUT 给出不支持提示，资源缺失不能忽略色表继续生成，仍允许重试读取。 | 待迁移 |
| CNV-397 | 调色预设 | canvas-v2/src/image-tools/LayerColorGradeEditor.tsx:265 | 载入最多 768 KiB 的完整 JSON 或 64 KiB 的 XMP，超限拒绝，桌面禁用页面下载时不展示保存到本机和导出 XMP。 | 待迁移 |
| CNV-398 | XMP | canvas-v2/src/image-tools/layer-color-grade-xmp-events.test.ts:63 | 差异核对 导入后先展示可映射差异，取消不改草稿，确认后一次应用，读取期间再次编辑或关闭不套用旧差异。 | 待迁移 |
| CNV-399 | XMP | canvas-v2/src/image-tools/layer-color-grade-xmp.test.ts:63 | 参数 载入含亮度、二十四项 HSL、四条曲线和分离色调的预设，保留缺省的旧值和当前 LUT，对不支持项明确提示。 | 待迁移 |
| CNV-400 | 大图预览 | canvas-v2/src/image-tools/layer-preview-actions.test.ts:41 | 更新中保留上一幅完整图，新图绘制完整才替换，取消或切换图层后不展示旧预览，不将异常视为完成。 | 待迁移 |
| CNV-401 | PSD | canvas-v2/src/image-tools/LayerEditor.tsx:153 | 与合并限制 默认桌面缺少 PSD 导入方法，不显示导入且不能保存合并图，缺少导出方法时导出按钮不可用，普通图层仍可应用。 | 待迁移 |

## 项目空间、协作及宿主条件

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| CNV-402 | 桌面空间 | canvas-v2/src/App.tsx:952 | 默认桌面只展示本地项目和当前账号数据，即使提供云端界面组件也不应出现云端空间、协作或工坊入口。 | 待迁移 |
| CNV-403 | 协作启动条件 | canvas-v2/src/App.tsx:7104 | 仅云端项目在可用、已授权且有协作接口时启用，桌面本地项目不轮询、加入或写入协作记录。 | 待迁移 |
| CNV-404 | 扩展面板 | canvas-v2/src/slots.test.ts:75 | 缺失对应宿主面板时，创意工坊和画布 Agent 的打开入口一并隐藏，个人提示词和内置模板仍可用。 | 待迁移 |
| CNV-405 | 历史与包导出开关 | canvas-v2/src/host-entry-points.test.ts:86 | 桌面未提供版本列表、预览、恢复及核对全套方法时无版本历史，缺少打包方法时不展示网页便携包导出，基础工作流导出保留。 | 待迁移 |
| CNV-406 | 本地列表 | canvas-v2/src/project-pagination.test.ts:82 | 本地项目中心按最近、已归档展示，保留目录操作，不出现依赖云端分页接口的翻页控件。 | 待迁移 |
| CNV-407 | 只读空间 | canvas-v2/src/components/project-readonly-ui.test.ts:10 | 在支持权限分级的宿主以只读者打开，仍能定位、选择及复制，分组、锁定和编辑不可用。 | 待迁移 |
| CNV-408 | 只读防误改 | canvas-v2/src/store/document-access.test.ts:10 | 切为只读后即使调用先前打开的操作也不能替换文档、修改图或撤销，选择和尺寸测量仍可用。 | 待迁移 |
| CNV-409 | 分级执行 | canvas-v2/src/App.tsx:1089 | 宿主只授予编辑而未授予运行或恢复时，允许修改内容，不允许执行或恢复，协作忙碌时不启动生成。 | 待迁移 |
| CNV-410 | 云端项目分页 | canvas-v2/src/project-pagination.test.ts:24 | 仅有分页宿主时按全库检索和排序，归档最后一项后回到有效页，过时回复不移动当前查询位置。 | 待迁移 |
| CNV-411 | 云端新建回执 | canvas-v2/src/templates/blank-project-app.test.ts:45 | 仅有云端创建能力时，创建结果不明先核对原操作，找回后只打开原项目，不拿后来改的名称再次创建。 | 待迁移 |
| CNV-412 | 云端本地草稿 | canvas-v2/src/persistence/browser-draft.test.ts:87 | 仅在启用草稿保护时，同时有四份写入来源后再建需明确选择释放哪份，确认前版本已变不删除新草稿。 | 待迁移 |
| CNV-413 | 条件版本预览 | canvas-v2/src/editor/project-history-preview.test.ts:21 | 支持版本历史时按历史坐标和分组偏移展示图，保持真实节点及连线总数，预览不改当前工作流。 | 待迁移 |
| CNV-414 | 条件版本恢复 | canvas-v2/src/editor/project-history-restore.test.ts:114 | 仅有恢复权限时先保存并核实当前版本，再恢复所选历史，若期间项目、账号或版本改变不替换当前图。 | 待迁移 |
| CNV-415 | 恢复结果不明 | canvas-v2/src/editor/project-history-restore.test.ts:122 | 具备恢复接口时遇到回复丢失应暂停自动保存，先只读核对，仅确认未发生后才允许显式重试同一次操作。 | 待迁移 |
| CNV-416 | 条件协作加入 | canvas-v2/src/editor/project-collaboration-controller.test.ts:150 | 共享空间的参与者等所有者初始化，轮询不自动加入，明确加入前刷新版本，快照变化时提示重新核对。 | 待迁移 |
| CNV-417 | 共享选择 | canvas-v2/src/editor/project-collaboration-controller.test.ts:89 | 本地新增节点确认后才广播选择，若他人先删除该节点，取消过时选择提示且仍可编辑。 | 待迁移 |
| CNV-418 | 同步修改 | canvas-v2/src/lib/project-collaboration-document.test.ts:13 | 两人分别改位置和内容时保留双方修改，同字段基线冲突时拒绝覆盖，连线顺序整体保留，视口各自独立。 | 待迁移 |
| CNV-419 | 接收他人修改 | canvas-v2/src/store/remote-document-projection.test.ts:39 | 更新共享节点时保留本地选区、缩放和测量信息，清除可能还原为旧全图的历史，不自动保存或执行。 | 待迁移 |
| CNV-420 | 协作撤销 | canvas-v2/src/editor/project-collaboration-app.test.ts:115 | 实时协作时撤销和重做仅针对当前操作者，不允许全图历史回滚，切回个人项目后沿用普通保存。 | 待迁移 |
| CNV-421 | 协作切换 | canvas-v2/src/editor/project-collaboration-app.test.ts:81 | 离开共享项目先确认已提交的协作修改，结果未知时不得改用整份工作流覆盖，迟到确认不影响新项目。 | 待迁移 |
| CNV-422 | 授权被撤 | canvas-v2/src/editor/project-collaboration-app.test.ts:60 | 锁定已失权项目，停止旧协作状态更新，即使留有撤销或重做记录也不能再修改或运行。 | 待迁移 |
| CNV-423 | 并发编辑缓冲 | canvas-v2/src/editor/project-collaboration-controller.test.ts:393 | 共享编辑提交后继续修改，先接收服务器确认再按新版本提交下一组差异，不丢掉在途期间的新增和删改。 | 待迁移 |
| CNV-424 | 协作冲突处理 | canvas-v2/src/editor/project-collaboration-controller.test.ts:517 | 确认提交前被拒的操作允许人工核对、留档并采用服务器版本，超时未知的操作不得自动丢弃。 | 待迁移 |
| CNV-425 | 协作断线恢复 | canvas-v2/src/persistence/project-collaboration-journal.test.ts:40 | 发送前先保存原操作，重开时只读取核对，写入未确认、记录损坏或已有另一未决操作时不覆盖也不重发。 | 待迁移 |
| CNV-426 | 条件素材分类 | canvas-v2/src/components/asset-category-ui-events.test.ts:92 | 仅有分类管理接口时可新增、更名和按顺序移动，确认删分类后保留全部在用及回收素材，取消不提交。 | 待迁移 |
| CNV-427 | 条件官方素材 | canvas-v2/src/components/official-asset-browser.test.ts:45 | 开放官方素材时按目录顺序取得本人副本再使用，部分失败只记录已确认副本，不插入残缺选区或重复领取。 | 待迁移 |
| CNV-428 | 条件跨运行收集 | canvas-v2/src/components/run-result-collection.test.ts:28 | 具备完整运行记录读取能力时，跨运行按用户顺序去重且保留首个来源，回收或失效项使整批提交停止。 | 待迁移 |
| CNV-429 | 条件选区打包 | canvas-v2/src/components/resource-tree-model.test.ts:58 | 宿主开放选区导出时仅包含所选组、后代和内部边，单独导出子项使用绝对坐标，遗漏上游的结果标记待更新。 | 待迁移 |
| CNV-430 | 条件图片标注 | canvas-v2/src/image-tools/annotation-app.test.ts:93 | 具备标注渲染能力时，可把标注结果另存为独立图片或只替换当前采用的候选，保留其他输入和候选且能一步撤销。 | 待迁移 |
| CNV-431 | 条件导入分层图 | canvas-v2/src/image-tools/layer-psd-apply.test.ts:35 | 宿主提供 PSD 导入时先预览图层位置与透明度，确认后一次添加图层、素材节点、组和有序连线，可整体撤销。 | 待迁移 |
| CNV-432 | 条件导出分层图 | canvas-v2/src/image-tools/LayerEditor.tsx:1389 | 宿主提供 PSD 导出时可取消导出，成功文件保留编组，文字、形状、路径及滤镜按层栅格化，不自动改写节点。 | 待迁移 |
| CNV-433 | 条件合并图层 | canvas-v2/src/image-tools/layer-editor-complex-merge.test.ts:51 | 宿主支持保存合并位图时确认预览和落位，再只替换所选层且一次撤销，期间选择、顺序或源图变化则拒绝。 | 待迁移 |
| CNV-434 | 条件工坊插入 | canvas-v2/src/editor/workshop-setup-app.test.ts:126 | 具备私人创作库时插入节点或组保留可验证的固定来源和参数，可一步撤销，准备清单只核对缺项不自动生成。 | 待迁移 |
| CNV-435 | 条件来源映射 | canvas-v2/src/editor/workshop-model-mapping-app.test.ts:120 | 仅在工坊面板开放时按所选范围预览并应用新来源，保留参数、候选及其他节点，数据变化须重新核对。 | 待迁移 |
| CNV-436 | 条件工坊流转 | canvas-v2/src/lib/workshop-operation-recovery.test.ts:47 | 开放发布、撤回、社区获取、分享或撤销时，记录原操作后提交，回复丢失先核对，明确未发生才允许重试原输入。 | 待迁移 |
| CNV-437 | 条件画布助手 | canvas-v2/src/components/canvas-agent-context.test.ts:12 | 仅在宿主支持时从当前采用且未过期的结果中明确选择图片，不自动添加其他候选，超过四图或四十个节点整批拒绝。 | 待迁移 |
| CNV-438 | 条件提案应用 | canvas-v2/src/lib/canvas-agent-patch.test.ts:96 | 支持助手时审阅提案，确认后一次修改可撤销，重复提案拒绝，保留已有结果并标记受影响的下游。 | 待迁移 |
| CNV-439 | 条件提案执行 | canvas-v2/src/editor/agent-execution-app.test.ts:112 | 有执行权限和宿主支持时仅预检提案指定目标，取消不启动，改图需重新核对，保存中权限变化不得发送。 | 待迁移 |
| CNV-440 | 桌面助手限制 | electron/canvas-request-parser.test.ts:860 | 普通画布运行可提交，不提供 Agent 执行的桌面宿主收到附带助手执行来源的请求时应明确拒绝。 | 待迁移 |
