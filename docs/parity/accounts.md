# 账号、密钥、计费与线路验收表

依据公开客户端 798063824c3382a7dc6574ec89616e591c3941f8 的两套安装包及旧版兼容逻辑。验收使用隔离配置、模拟账号、模拟交易与可控时钟，不访问生产服务。所有场景均为迁移目标，尚未在 Rust 客户端验收。

| 编号 | 功能 | 旧版依据 | 验收场景 | 状态 |
| --- | --- | --- | --- | --- |
| ACC-001 | 安装包对应的账号入口 | src/renderer-v2/features/auth/package-accounts.ts#packageAccountCopy | 分别打开两套安装包的欢迎页，星芒版提供星芒登录、注册与视频剪辑，历史版仅提供历史登录，直接请求注册也回到登录页，双方均无跨站引导。 | 部分实现 |
| ACC-002 | 安装包强制隔离 | electron/realm-account-service.test.ts:1572 | 在任一包中放入另一站的旧账号记录并尝试恢复、登录和切换。应保留该记录、拒绝跨站请求，另一站收不到密码。 | 部分实现 |
| ACC-003 | 无包标识的兼容服务 | electron/realm-account-service.test.ts:1636 | 仅在未限定包类型的旧版兼容环境中分别登录两站，两个账号可独立保存和恢复，同邮箱同用户编号也不能混用。 | 部分实现 |
| ACC-004 | 旧站点标识迁移 | electron/relay-sites.test.ts:70 | 分别加载旧标识 sub2api、空值和显式 solov-api，前两者按星芒站解析，只有显式历史标识进入历史站。 | 部分实现 |
| ACC-005 | 旧版登录来源记忆 | electron/realm-account-login-hints.test.ts:36 | 在兼容环境中先后用邮箱和用户名登录，邮箱按规范匹配，用户名保留大小写。再次登录失败不改变上次成功绑定，也不转投另一站。 | 部分实现 |
| ACC-006 | 账号客服入口 | electron/relay-sites.test.ts:51 | 未登录时分别从两套包打开客服入口，再以模拟已登录账号打开。目标应匹配当前包或已登录账号的企业微信客服，不受残留账号资料干扰。 | 待迁移 |
| ACC-007 | 账号输入校验 | src/renderer-v2/features/auth/AuthFlow.tsx:241 | 星芒版用用户名或邮箱登录，历史版仅用注册邮箱。空账号、空密码或历史版填昵称均就地提示，不发登录请求。 | 部分实现 |
| ACC-008 | 中文输入法邮箱 | src/renderer-v2/features/auth/state.ts#normalizeLoginAccount | 用带全角＠、中文句号和首尾空格的有效邮箱登录，转换为半角邮箱。普通用户名仅去首尾空格，保留内部标点。 | 部分实现 |
| ACC-009 | 协议确认 | src/renderer-v2/features/auth/AuthFlow.tsx:248 | 填对登录资料但不勾协议时提交，先显示确认框。取消后保留输入且未登录，选择同意后仅提交一次。 | 待实机 |
| ACC-010 | 协议和隐私政策 | src/renderer-v2/features/auth/LegalDocument.tsx#LegalDocument | 分别打开两份文档，返回后保留表单。模拟空文档、读取失败和受限链接，应分别显示空态、重读入口和链接提示，文档图片仅显示替代文字。 | 部分实现 |
| ACC-011 | 登录状态复核 | src/renderer-v2/features/auth/AuthFlow.tsx:286 | 模拟登录成功后实际会话已退出或切到另一站同编号账号，停在预填登录框并提示再次登录。仅会话与结果一致时进入客户端并应用记住密码选项。 | 部分实现 |
| ACC-012 | 登录错误处理 | src/renderer-v2/features/auth/state.ts#authFailure | 分别模拟密码错误、账号受限、请求过频、离线和连接超时，展示相应中文提示。限流提示等待一分钟，网络错误提供重试，错误信息不回显密码。 | 部分实现 |
| ACC-013 | 本地存储异常 | src/renderer-v2/features/auth/state.ts:264 | 分别模拟本机已存满 16 个账号、磁盘已满和 macOS 钥匙串拒绝，提示移除旧记录、清理空间或重新打开并授权，不能自动删除已有账号。 | 部分实现 |
| ACC-014 | 记住与取消记住密码 | src/renderer-v2/features/auth/AuthFlow.tsx:289 | 勾选后成功登录，重开登录框只回填本站资料。取消勾选并成功登录后清除本站记录，保存失败只提示记住密码失败，登录仍有效。 | 部分实现 |
| ACC-015 | 本机密码保护 | electron/account-credential-store.test.ts:90 | 关闭系统加密能力或载入其他系统用户保存的记录，表单不回填，磁盘无明文密码。恢复加密能力后原有有效记录仍可用。 | 待迁移 |
| ACC-016 | 仅本次运行登录 | electron/realm-account-service.test.ts:1535 | 在无密钥环的 Linux 临时会话模式登录并切换两个账号，应提示仅本次有效并隐藏记住密码，退出程序后重开为未登录。 | 部分实现 |
| ACC-017 | 验证器二次登录 | electron/realm-account-service.test.ts:192 | 已登录甲时登录需要两步验证的星芒账号乙，验证完成前甲仍可识别且乙未被记住。验证成功才切换到乙，验证流程凭据仅存在内存。 | 部分实现 |
| ACC-018 | 验证码与备用码 | src/renderer-v2/features/auth/state.ts#parseTwoFactorCode | 输入全角数字、空格和短横线混排的六位数字，应正常识别。长度错误或含字母的验证器代码不可提交，切换备用码后允许非空文本并保留内部字符。 | 待实机 |
| ACC-019 | 二次验证到期 | electron/realm-account-service.test.ts:257 | 令待验证流程超过五分钟、服务端返回过期或发起另一轮密码登录，再提交旧验证码均需重新输入密码，不能激活旧账号。 | 待实机 |
| ACC-020 | 历史账号二次验证 | src/renderer-v2/features/auth/AuthFlow.tsx:254 | 模拟历史站要求双重验证，客户端引导至对应官网，不显示星芒站验证器表单，也不向星芒站发送验证码。 | 部分实现 |
| ACC-021 | 注册能力与安全验证 | src/renderer-v2/features/auth/AuthFlow.tsx:388 | 未取得注册状态、关闭注册或关闭密码注册时无法提交。开启人机验证时给出官网注册入口，完成后可回客户端登录。 | 部分实现 |
| ACC-022 | 注册状态重试 | src/renderer-v2/features/auth/AuthFlow.tsx:171 | 模拟读取注册开关超时，约两秒后自动再读一次，仍失败可手动重读。离线时等待联网，明确不可重试的错误不循环请求。 | 部分实现 |
| ACC-023 | 注册用户名跟随邮箱 | src/renderer-v2/features/auth/AuthFlow.tsx:353 | 填邮箱后用户名取邮箱前缀，最多 20 个字符。手改用户名后再改邮箱不得覆盖，清空用户名后恢复跟随。 | 待实机 |
| ACC-024 | 邮箱拼写提醒 | src/renderer-v2/features/auth/AuthFlow.tsx:372 | 输入可识别的常见邮箱域名拼写错误，离开输入框或首次发送时给出修正建议。可接受建议，也能再次点击坚持用原地址。 | 部分实现 |
| ACC-025 | 注册字段与邀请码 | src/renderer-v2/features/auth/state.ts#validateRegistration | 分别输入无效邮箱、空用户名、超过 20 位的用户名及不足 8 位或超过 20 位的密码，显示对应字段错误。邀请码可空，可粘贴裸码或含 aff 的邀请链接，缺码链接或超过 32 位的码被拒绝。 | 部分实现 |
| ACC-026 | 注册验证码开关 | src/renderer-v2/features/auth/AuthFlow.tsx:392 | 关闭邮箱验证后允许无验证码注册，开启时区分还未点获取和已发送但漏填。成功发送后才启动倒计时，发信失败可按原因重试。 | 部分实现 |
| ACC-027 | 邮件验证码输入 | src/renderer-v2/features/auth/AuthFlow.test.tsx:135 | 粘贴含数字、字母、全角字符或分隔符的验证码及整段邮件文字，六个输入位正确提取代码。填满后修改中间一位不得挤掉末位。 | 部分实现 |
| ACC-028 | 发送冷却 | src/renderer-v2/features/auth/useCooldown.ts#useCooldown | 发送注册验证码或重置邮件成功后，相应按钮显示 60 秒倒计时，提前重复点击不发信。切出窗口再返回按实际截止时间恢复。 | 部分实现 |
| ACC-029 | 注册冲突与协议 | src/renderer-v2/features/auth/AuthFlow.tsx:401 | 字段已正确但未勾协议时先确认再注册。模拟用户名占用，聚焦用户名改填。邮箱被占用时提供带入邮箱登录或找回密码的入口。 | 部分实现 |
| ACC-030 | 注册成功后登录 | src/renderer-v2/features/auth/AuthFlow.tsx:412 | 创建账号成功后用所填用户名自动登录并核实当前会话。登录失败应告知账号已创建并回到登录页，不重复注册或误报已登录。 | 待实机 |
| ACC-031 | 找回密码的站点限制 | src/renderer-v2/features/auth/AuthFlow.tsx:595 | 在星芒版从登录页进入找回密码，带入有效邮箱并按步骤发信。历史版仅引导到历史账号官网，不能调用星芒站重置接口。 | 部分实现 |
| ACC-032 | 重置邮件解析 | src/renderer-v2/features/auth/state.ts#parseRecoveryCode | 粘贴裸重置码或本站带唯一有效码的重置链接应可继续。异站链接、非网页协议、缺码、重复参数及含空白的码均拒绝。 | 部分实现 |
| ACC-033 | 设置新密码并登录 | src/renderer-v2/features/auth/AuthFlow.tsx:486 | 用有效重置码取得临时密码，填写两次相同的 8 至 20 位新密码。先以临时密码登录，若需两步验证则完成后再改密，核实会话后才提示成功。 | 部分实现 |
| ACC-034 | 临时密码和复制失败 | src/renderer-v2/features/auth/AuthFlow.tsx:521 | 选择暂不设置新密码，可显示、隐藏、复制临时密码并用它登录。拒绝剪贴板访问时自动选中文本并提示手动复制，登录后提醒及时改密。 | 待迁移 |
| ACC-035 | 重置后改密失败 | src/renderer-v2/features/auth/AuthFlow.tsx:301 | 模拟改密被明确拒绝和回执丢失。前者按会话状态提供临时密码登录或继续，后者说明结果未知并预填新密码供尝试，不把临时密码记作已确认新密码。 | 待迁移 |
| ACC-036 | 重置后清理旧密码 | electron/ipc/handlers/account.ts:293 | 用绑定邮箱完成密码重置，清除可证明属于该账号的旧记忆。其他账号、另一站及无法确定归属的记录不变。 | 待迁移 |
| ACC-037 | 启动恢复等待 | electron/account-startup-gate.test.ts:50 | 让恢复请求挂起超过启动等待时间，界面可继续并显示正在恢复的账号。已知离线时立即放行，恢复失败也不会卡在启动页。 | 待迁移 |
| ACC-038 | 恢复超时和凭据失效 | electron/realm-account-service.test.ts:529 | 模拟启动恢复超时且仍有时间预算，重读最新记录并快速再试一次。暂时网络错误保留账号并待重试，服务明确判定登录失效才移除无效会话。 | 待迁移 |
| ACC-039 | 后台恢复节奏 | electron/account-restore-retry.test.ts:27 | 用可控时钟持续模拟恢复失败，按 30 秒、2 分钟、随后每 5 分钟重试。恢复成功、主动登录退出或程序退出后不再重复。 | 待迁移 |
| ACC-040 | 星芒会话刷新 | electron/new-api-client.sessions.test.ts:366 | 同一会话并行读请求同时需要续期，只发一次刷新。换号或同账号重新登录后，旧请求的刷新结果不得覆盖新会话或令其退出。 | 待迁移 |
| ACC-041 | 历史会话刷新 | electron/sub2api-relay-backend.test.ts:746 | 模拟历史账号并发鉴权失效，合并刷新并先保存轮换结果再重试读取。临时失败保留登录，用户身份不匹配或明确失效则停止使用原会话。 | 待迁移 |
| ACC-042 | 旧账号档案迁移 | electron/realm-account-service.test.ts:1071 | 加载旧版已保存账号和更新的活动会话，首次成功迁移后仅恢复一次。模拟写入失败应保留原资料且不写成功标记，下次仍可迁移。 | 待迁移 |
| ACC-043 | 损坏或高版本档案 | electron/realm-account-service.test.ts:927 | 启动、切号和退出时遇到不可读档案均保留原文件。仅在无活动账号且用户显式登录时可备份恢复，备份失败或档案版本更新时拒绝覆盖。 | 待迁移 |
| ACC-044 | 切换账号前的保护 | src/renderer-v2/SavedAccounts.tsx:137 | 在聊天出图时点击切换、添加或重新登录，先说明中断及可能计费。取消不进入切换，选择继续才开始，等待期间出图完成也不自动跳过确认。 | 待迁移 |
| ACC-045 | 切号前等待在途操作 | electron/realm-account-service.test.ts:282 | 让旧账号业务长时间未结束并同时尝试两次切号，拒绝并发切换和新增冲突操作。等待超时不启动候选登录，原账号保持有效。 | 待迁移 |
| ACC-046 | 目标账号已过期 | electron/realm-account-service.test.ts:1234 | 切到已过期或身份不符的保存账号时保留原账号，明确提示目标失效。重新登录历史账号时若仅存昵称，留空邮箱供回填或输入。 | 待迁移 |
| ACC-047 | 已保存账号切换 | src/renderer-v2/SavedAccounts.tsx#defaultSyncSelection | 打开切号面板，默认仅勾选符合条件的账号密钥工具。手填来源须明确勾选，官方登录、不可用工具和退役工具不参与，取消所有勾选仅切号。 | 待迁移 |
| ACC-048 | 逐项同步工具 | src/renderer-v2/account-switch-sync.test.ts:369 | 切号成功后重新读取工具安装、来源和模型，只写仍符合条件且用户选中的项目。只有桌面版 Codex 时也只写一份共用配置，切号失败不写工具。 | 待迁移 |
| ACC-049 | 部分同步失败 | src/renderer-v2/account-switch-sync.test.ts:408 | 选择多个工具并模拟首个写入失败，继续其余项目，保留已切换账号和各项结果。中途再切账号即停止剩余写入，先前失败仍可查看。 | 待迁移 |
| ACC-050 | 切号后的重启提示 | src/renderer-v2/account-switch-sync.test.ts:545 | 只对本轮成功写入且仍打开的工具提示重启。全部已关闭时不提示，全部被跳过时保留结果窗口，用户不确认不得自动重启。 | 待迁移 |
| ACC-051 | 外部客户端跟随切号 | electron/external-client-service.account-follow.test.ts:70 | 切号时勾选 Claude Code，使用其密钥的 Claude Desktop 应仅换密钥，运行中等退出后补写。未勾选、手填或使用其他密钥的客户端保持原样。 | 待迁移 |
| ACC-052 | 删除本机账号 | electron/realm-account-service.test.ts:1458 | 移除非当前账号后仅终止被移除账号的已存会话，服务端无响应仍完成本机移除。当前账号不能直接移除，未实际移除时不终止任何会话。 | 待迁移 |
| ACC-053 | 同一账号重新登录 | electron/realm-account-service.test.ts:1354 | 同账号重新登录成功后结束被替换的旧会话。新登录无法持久化时撤销新会话并保留原账号，单纯在多个账号间切换不注销其他账号。 | 待迁移 |
| ACC-054 | 退出登录 | electron/realm-account-service.test.ts:1277 | 主动退出后重启不再恢复该会话。远端注销失败仍应本机退出，本机退出无法保存时不发远端注销请求。 | 部分实现 |
| ACC-055 | 退出时清理业务 | electron/ipc/handlers/account.ts:145 | 登录后启动模拟聊天、图片、视频和支付，再退出。旧请求停止，支付窗口及监测关闭，旧账号画图技能凭据清理，迟到结果不得显示给下个账号。 | 待迁移 |
| ACC-056 | 个人中心导航 | src/renderer-v2/registry/business.ts#resolveAccountLanding | 依次打开账号概览、充值订阅、用量账单、密钥管理、账号安全和邀请返利。旧看板入口落到用量，订单、设备等定位到对应区块，未知入口回到概览。 | 部分实现 |
| ACC-057 | 个人中心会话和刷新 | src/renderer-v2/pages-account.tsx:422 | 让个人中心先读到未登录，再让外壳收到同账号登录成功事件。页面应自动恢复。重读资料失败时保留当前账号上次结果并提示，换号后不得沿用。 | 部分实现 |
| ACC-058 | 编辑资料 | src/renderer-v2/features/account/AccountProfileDialog.tsx#AccountProfileDialog | 修改显示名称并保存，去掉首尾空格后刷新页面，最多输入 20 个字。仅空格、未改动或无编辑权限时不能保存，用户名和邮箱只读。 | 待迁移 |
| ACC-059 | 本地头像 | src/renderer-v2/features/account/AccountProfileDialog.tsx:75 | 选择不超过 2 MB 的 JPG、PNG 或 WebP，裁剪后仅本机生效。超限文件拒绝，取消裁剪不改变原头像。 | 待迁移 |
| ACC-060 | 头像隔离 | src/renderer-v2/local-avatar.test.ts:20 | 两站分别以同编号账号保存头像，切换后互不串用。保存空间不足保留原头像，损坏或非规定尺寸的记录不得作为头像显示。 | 待迁移 |
| ACC-061 | 修改密码校验 | src/renderer-v2/features/account/account-center.ts#validatePasswordChange | 分别测试星芒账号 8 至 20 位和历史账号 6 至 256 位边界，原密码为空、新密码超限或两次输入不一致时阻止提交。 | 待迁移 |
| ACC-062 | 星芒账号改密 | electron/new-api-client.test.ts:3447 | 模拟服务要求先验证原密码，再用验证结果提交新密码。原密码错误时不提交新密码，成功后本机续期并提示其他设备需重登。 | 待迁移 |
| ACC-063 | 改密与请求并发 | electron/new-api-client.sessions.test.ts:472 | 改密前已有读取时先等待结束，期间新增读取等待改密结果。成功后使用新会话，失败后恢复正常读取，换号不接受迟到的旧结果。 | 待迁移 |
| ACC-064 | 历史账号改密 | src/renderer-v2/features/account/AccountSecurity.tsx#runAccountPasswordChange | 修改成功后回到未登录状态并提示使用新密码登录。退出广播提前或延迟到达均只提示一次，不继续查询已退出账号资料。 | 待迁移 |
| ACC-065 | 改密回执丢失 | electron/ipc/handlers/account.ts:310 | 模拟提交后断线，明确提示新密码可能生效、请勿重复修改，并清除可核实的该账号旧记忆。明确成功只更新本人已保存的密码，明确拒绝保留原记忆。 | 待迁移 |
| ACC-066 | 清除已存密码 | src/renderer-v2/features/account/AccountSecurity.tsx:299 | 在账号安全页执行清除已存密码，重新打开本站登录框不再自动填入。仅本次运行的登录应说明限制，不影响其他账号来源。 | 待迁移 |
| ACC-067 | 设备列表与下线 | src/renderer-v2/features/account/AccountSecurity.tsx#Devices | 星芒账号列出设备类型、近期活动和地址，当前设备有标记。确认后可单独下线其他设备或一键下线其余设备，取消不操作，返回空列表时提供重新加载。 | 待迁移 |
| ACC-068 | 历史版设备限制 | src/renderer-v2/features/account/AccountSecurity.tsx:311 | 登录历史账号后查看安全页，可修改密码。登录设备区域说明当前账号暂不支持设备管理，不出现下线按钮，也不发送设备查询。 | 待迁移 |
| ACC-069 | 星芒公告与时间线 | electron/new-api-timeline.test.ts:103 | 模拟同时存在系统公告和多条时间线，合并显示，时间线按新到旧最多展示 20 条。禁用时间线后仅保留系统公告，临时离线时保留已读到的时间线。 | 待迁移 |
| ACC-070 | 星芒公告已读记录 | electron/announcement-read-store.test.ts:20 | 两账号分别阅读不同公告并重启，同账号保留已读，另一账号不受影响。并发合并不丢条目，每账号只保留最近 200 个不同标记。 | 待迁移 |
| ACC-071 | 历史站公告回执 | electron/sub2api-relay-backend.test.ts:189 | 登录历史账号后打开单条未读公告，只确认当前列表中所选条目。发送失败保留未读以便重试，登出、换号或新版公告到达后丢弃旧回执。 | 待迁移 |
| ACC-072 | 公告图片 | electron/announcement-image.test.ts:101 | 加载本站有效图片时无账号凭据，同图并发读取共享结果。异站、重定向、网页、超限或损坏文件不展示，失败后下次打开可重新加载。 | 待迁移 |
| ACC-073 | 余额换算 | electron/new-api-client.test.ts:1594 | 变更星芒站的额度换算单位后刷新，按实时额度除以单位显示金额。缺失金额或换算单位时不得伪造余额为零。 | 部分实现 |
| ACC-074 | 历史站美元余额 | electron/sub2api-relay-backend.test.ts:724 | 给历史账号设置带小数的原生美元余额，个人中心与首页应显示同一数值，不能套用星芒站额度单位再次换算。 | 部分实现 |
| ACC-075 | 共享余额刷新 | src/renderer-v2/features/app/balance-store.test.ts:49 | 多处同时显示余额仅共用一次查询。前台聚焦时每分钟刷新，隐藏或失焦时每十分钟，返回窗口及时刷新，手动刷新可绕过五秒复用期。 | 待迁移 |
| ACC-076 | 余额变更通知 | src/renderer-v2/features/app/balance-store.test.ts:137 | 在余额查询期间模拟支付完成，应补读一次。连续生成完成在两秒内合并刷新，忽略其他账号的活动，隐藏期间的刷新在返回时补做。 | 待迁移 |
| ACC-077 | 余额异常和换号 | src/renderer-v2/features/app/balance-store.test.ts:115 | 模拟读取失败，保留上次金额和更新时间并提示，恢复后清除错误。切号或退出立即清理旧余额，旧请求晚到不回填。 | 部分实现 |
| ACC-078 | 可用天数估算 | src/renderer-v2/features/app/balance-runway.test.ts:12 | 用已知七日花费、余额和有效订阅核对估算天数。只用订阅时排除钱包，考虑有效期和周期重置，未读取订阅或不限量时不误报低余额。 | 部分实现 |
| ACC-079 | 低余额提示 | src/renderer-v2/features/app/balance-runway.test.ts:63 | 有用量记录时预计不足七天给低余额提示，无记录时按 5 美元阈值判断。可用订阅未读完前保持中性，确认余额与可用订阅均耗尽后明确提示。 | 部分实现 |
| ACC-080 | 订阅概览 | src/renderer-v2/features/account/account-center.test.ts:105 | 输入多份有效和过期订阅，显示有效期结束最晚的方案、用量与临期提示。历史站按最紧张的额度周期展示，钱包优先级变化不隐藏已有订阅。 | 部分实现 |
| ACC-081 | 订阅缓存 | src/renderer-v2/features/app/subscription-cache.test.ts:53 | 购买成功立即重读，购买前的迟到结果不覆盖新状态。首次读取失败显示未读并退避重试，后续失败保留上一次成功数据，换号后重新读取。 | 待迁移 |
| ACC-082 | 邀请分享 | src/renderer-v2/pages-account.tsx#buildAccountInviteLink | 复制邀请码和邀请链接，分别得到原始码及本站注册页带编码后的 aff 参数的完整地址。无可用邀请码时禁用相应复制操作。 | 待迁移 |
| ACC-083 | 邀请返利明细 | src/renderer-v2/pages-account.tsx:1710 | 核对已邀请人数、可转金额和累计返利，只有后台给出有效比例时显示百分比。历史站返回受邀名单时显示邀请记录，星芒站不凭空生成名单。 | 待迁移 |
| ACC-084 | 返利转入余额 | src/renderer-v2/features/account/account-center.test.ts:349 | 星芒账号可填写部分金额并换算成整数额度，确认标题与提交金额一致。历史账号仅全额转入并保留小数，超额、无可转余额或取消时不转账。 | 待迁移 |
| ACC-085 | 返利转入后刷新 | src/renderer-v2/pages-account.tsx:1719 | 完成部分转入后重新打开弹窗，默认金额更新为当前剩余返利。转完显示已全部转入，从未取得返利显示暂无返利。 | 待迁移 |
| ACC-086 | 密钥分页与检索 | electron/account-key-quota.test.ts:315 | 准备超过一页的密钥并搜索仅在末页出现的名称，结果按匹配项分页，改词回第一页。列表无限重复时明确报错，不能显示已搜完或不存在。 | 待迁移 |
| ACC-087 | 密钥列表脱敏 | electron/new-api-client.test.ts:2730 | 让服务端在列表中误带完整密钥，普通查询和显示只保留掩码、名称、分组、状态、已用及剩余额度、创建和到期信息，日志不出现明文。 | 待迁移 |
| ACC-088 | 工具在用标记 | electron/ipc/handlers/account-keys.ts:205 | 准备应用签发且配置仍匹配的密钥，应标注在用工具。手动换掉配置中的密钥、缓存读取失败或工具已退役时不再标注，列表仍可打开。 | 待迁移 |
| ACC-089 | 单把显示与复制 | src/renderer-v2/pages-account.tsx:916 | 依次展开两把密钥，同一时刻只显示一把明文。搜索、翻页或刷新后收起，点击复制只复制当前所选密钥，读取失败不误报成功。 | 待迁移 |
| ACC-090 | 敏感剪贴板 | electron/sensitive-clipboard.test.ts:47 | 复制密钥或临时密码后等待 60 秒，仍为该值时清除，程序退出时也尝试清除。期间复制其他内容不得误删，重新复制密钥按新时间计时。 | 待迁移 |
| ACC-091 | 密钥分组加载 | src/renderer-v2/pages-account.tsx:931 | 打开分组控件并触发鼠标和焦点事件，只发一次读取。刷新后保留仍可用的选择，分组消失须重新选择，读取失败提供重试并阻止保存。 | 待迁移 |
| ACC-092 | 创建密钥 | src/renderer-v2/pages-account.tsx:990 | 新建时默认限额 10 美元，输入名称、选择分组并创建。提交成功更新列表，弹窗显示已创建及配置指引，服务端拒绝的分组不得保存。 | 待迁移 |
| ACC-093 | 名称长度和中文输入 | src/renderer-v2/features/account/account-center.test.ts:160 | 在星芒版粘贴超长中文和表情名称，按 50 个 UTF-8 字节保留完整字符。中间插入时保留后文和光标，中文输入法选字完成后再限制长度。 | 待迁移 |
| ACC-094 | 密钥有效期 | src/renderer-v2/features/account/account-center.ts#keyExpiredTime | 分别选永不过期、30 天、90 天和自定日期，核对按秒保存的期限。自定空值、无效时间或不晚于当前时间时拒绝，编辑保留原期限时不得改写。 | 待迁移 |
| ACC-095 | 双站密钥限额 | electron/account-key-quota.test.ts:37 | 两站分别设置同一正数金额，星芒版换算成后台额度，历史版保留美元小数。零、负值和无效数不能成为限额，明确取消限制才切换为不限额。 | 待迁移 |
| ACC-096 | 编辑密钥不覆盖并发修改 | src/renderer-v2/features/account/account-center.test.ts:209 | 打开编辑后模拟另一端改变限额和分组，本次只改名称，保存前重取最新记录并保留未编辑字段。用户明确改为无限制时才解除上限。 | 待迁移 |
| ACC-097 | 按工具设置限额 | src/renderer-v2/features/account/ToolKeyLimits.tsx:149 | 给一项已配置工具调整额度并刷新，密钥列表同步更新且保留名称、分组和期限。输入未完成的数字不得被解释为清空限额，无密钥工具不可保存。 | 待迁移 |
| ACC-098 | 托管密钥识别 | electron/account-key-quota.test.ts:112 | 准备同名手工密钥、旧固定名和新用户名加分组名的工具密钥，优先选配置中实际使用的一把。无明确使用标记时按托管规则识别，退役工具不列出。 | 部分实现 |
| ACC-099 | 密钥启用 | src/renderer-v2/features/account/account-center.ts#keyCanEnable | 星芒账号的停用、过期和额度耗尽密钥显示启用入口，正常密钥和历史账号不显示。仅切换状态时不改密钥、分组或名称。 | 待迁移 |
| ACC-100 | 启用前复核 | electron/new-api-client.test.ts:3281 | 尝试启用已过期或限额为零的密钥，先提示调整对应字段并停止提交。调整后可启用，已启用时不重复发请求，关键字段缺失时拒绝操作。 | 待迁移 |
| ACC-101 | 配置到工具 | src/renderer-v2/features/account/account-center.test.ts:305 | 打开配置到工具列表，已使用该密钥或确认未安装的项禁选，官方登录有提醒。检测失败不误判未安装，只有 Codex 桌面端也能选，退役工具不出现。 | 待迁移 |
| ACC-102 | 模型复核与备份 | electron/ipc/handlers/account-keys.ts:292 | 选定工具和模型再保存时重新核对可用模型，重置模式先备份。模拟模型下架、密钥撤销或切号发生在查询或备份途中，不得写入配置。 | 部分实现 |
| ACC-103 | 撤销确认 | src/renderer-v2/pages-account.tsx:1528 | 撤销前标明正在使用的工具并要求确认。取消保持不变，确认后至撤销及换新完成前禁用取消、关闭和 Esc，不能重复提交。 | 待迁移 |
| ACC-104 | 撤销前保存限制 | electron/ipc/handlers/account-keys.ts:234 | 撤销一把有剩余额度和期限的托管密钥，先持久保存限制。写入失败则不撤销。撤销回执丢失后查询密钥列表，只有确认旧密钥仍在才清除换新记录。 | 待迁移 |
| ACC-105 | 换新继承限制 | electron/account-key-quota.test.ts:248 | 模拟撤销成功后在换新前重启，重新签发时继承剩余额度和到期时间。已用尽的限额不变成无限，过期密钥停止自动换新并等待明确确认。 | 待迁移 |
| ACC-106 | 换新失败恢复 | src/renderer-v2/pages-account.tsx:903 | 分别模拟换新失败、手填来源被跳过、旧密钥已过期，应提供重新更换、前往配置或确认更换。仅打开配置再取消不能清除警告，保存并回读成功才清除。 | 待迁移 |
| ACC-107 | 供其他软件使用 | src/renderer-v2/features/account/other-apps.ts#otherAppAddresses | 分别用两站账号查看可复制地址，按本站线路 1 提供根地址、带版本的地址和完整对话接口。复制失败允许手动选择，说明模型依赖所用密钥分组。 | 待迁移 |
| ACC-108 | 登录后自动配置 | src/renderer-v2/features/tools/account-bootstrap.test.ts:195 | 登录后先同步托管密钥，再为已安装且缺配置的活动工具分别写入并回读。保留手填、官方、其他平台和已被用户改动的配置，未安装及退役工具不自动写入。 | 部分实现 |
| ACC-109 | 恢复登录后的配置 | src/renderer-v2/features/tools/account-bootstrap.test.ts:640 | 恢复同一账号时已验证配置不重复写。分组变化时只更新受影响工具，程序拥有但无法被 Codex 识别的配置按既定规则修复，独立平台配置保留。 | 待迁移 |
| ACC-110 | 密钥缓存隔离 | electron/account-cli-provisioner.test.ts:67 | 同一账号重复同步只补缺失分组密钥。损坏缓存可重建，跨账号和跨站不复用，单个工具失败保留其他成功项，普通状态结果不含明文。 | 部分实现 |
| ACC-111 | 签发与复用 | electron/new-api-client.test.ts:4074 | 准备同分组的聊天、工具、手工及受模型或地址限制的密钥，只复用符合对应用途的记录。无合格记录时创建并查回新密钥，无法查得可用值时明确失败。 | 部分实现 |
| ACC-112 | 模型选择与部分失败 | electron/account-cli-provisioner.test.ts:415 | 优先采用已发布的交互模型默认值，读取失败时使用随包表。仅有审查模型或无可用模型的工具不写配置，一项失败继续其他工具。 | 部分实现 |
| ACC-113 | 禁用与耗尽保护 | electron/sub2api-relay-backend.test.ts:910 | 模拟同名同组新密钥被停用、到期或限额耗尽，自动配置应说明原因并停止，不得复用更旧的无限密钥或另签无限密钥。 | 部分实现 |
| ACC-114 | 星芒站旧名限额 | electron/new-api-client.test.ts:3816 | 同一工具同时存在旧固定名称和新用户名分组名称，旧名记录已用尽限额时不得因存在新名称密钥而解除限制，聊天密钥另行识别。 | 部分实现 |
| ACC-115 | 分组变更 | electron/account-cli-provisioner.test.ts:1914 | 模拟后台移除旧分组，先为工具换到可用组并保留限制。新配置写入成功后才可清理符合条件的旧托管密钥，手工密钥、仍可用分组及历史站密钥不自动删除。 | 部分实现 |
| ACC-116 | 历史订阅分组 | electron/account-cli-provisioner.test.ts:1319 | 开通指定工具订阅，只把匹配工具迁到订阅分组，到期后回到可用普通分组。分组读取失败保留可用缓存，星芒账号不按此流程切换。 | 部分实现 |
| ACC-117 | 分组变化时保留限额 | electron/account-cli-provisioner.test.ts:1422 | 订阅生效或到期触发换组，继承旧密钥剩余额度及期限。限额已用尽、已过期或原记录暂时无法读取时不签发无限制替代品。 | 部分实现 |
| ACC-118 | 退役工具兼容 | electron/account-cli-provisioner.antigravity.test.ts:104 | 旧配置中有 Gemini CLI 的缓存时，常规同步不安装或改写该 CLI。单独使用 Antigravity 时可复用对应分组的有效缓存，换组失败保留可用密钥。 | 待迁移 |
| ACC-119 | 手选密钥的线路变化 | src/renderer-v2/features/tools/account-bootstrap.test.ts:1232 | 给工具手选另一把账号密钥及模型，仅线路发生变化时保留两者。只有明确要求重新写入或托管分组确已改变时才按相应流程更换。 | 部分实现 |
| ACC-120 | 现有密钥归属 | electron/account-key-options.test.ts:96 | 模拟多条互相矛盾的匹配记录，不猜测密钥归属。远端分组已变时按最新资料展示，切号或同号重登后丢弃先前识别结果。 | 部分实现 |
| ACC-121 | 工具用量汇总 | src/renderer-v2/features/account/tool-usage.test.tsx:44 | 用多把工具密钥产生不同用量，核对分项金额、占比和花费最多的工具。未开通的工具不计作零消耗，换算单位缺失时显示暂不可用。 | 待迁移 |
| ACC-122 | 看板时间范围 | src/renderer-v2/features/account/usage.test.ts:51 | 在星芒版切换 24 小时、7 天、30 天。依次按本地整点起算并每四小时合并、按当地日历日分柱、从今天倒推按周分柱，相邻区间边界不重复计费。 | 待实机 |
| ACC-123 | 看板合计与图表 | src/renderer-v2/features/account/usage.test.ts:104 | 构造跨时间段同名模型，合并调用次数、Token 数和费用，列出花费最高的五个模型及占比。24 小时范围不重复显示日均，极小金额不被舍为零。 | 待实机 |
| ACC-124 | 看板账号归属 | electron/ipc/handlers/account-usage.ts:20 | 刷新近七日图表期间切到另一账号，过时查询不能发给新账号或写入旧账号缓存。切回后不得显示另一人的花费。 | 部分实现 |
| ACC-125 | 历史站看板 | electron/sub2api-relay-backend.test.ts:125 | 查看历史站用量看板，显示累计汇总并区分缺失值与真实零值，不显示分时趋势、生成任务或按模型价目，异常响应不得解释成无消费。 | 待实机 |
| ACC-126 | 调用明细分页 | src/renderer-v2/features/account/AccountUsage.tsx:598 | 查询超过一页的调用记录，切换每页 10、20、50 或 100 条。更改统计时间、模型或失败筛选后从第一页读取，空结果提示区分无调用和无匹配。 | 部分实现 |
| ACC-127 | 星芒调用筛选 | src/renderer-v2/registry/business.ts:383 | 组合起止时间、模型及密钥名称筛选，再展开分组、日志类型、请求编号和上游请求编号。应用后只取匹配记录，重置恢复当前统计区间。 | 部分实现 |
| ACC-128 | 历史站调用筛选 | src/renderer-v2/features/account/usage.ts:227 | 设置首尾日期、模型、密钥与分组编号、余额或订阅计费来源。编号只接受正整数，列表和统计使用相同条件并包含结束日，不显示星芒站专用筛选。 | 部分实现 |
| ACC-129 | 跨日默认范围 | src/renderer-v2/features/account/AccountUsage.tsx:593 | 历史站在午夜前打开，再于次日刷新，默认最近七个日历日随本机日期更新。用户手选的日期保持不变，重置筛选后恢复滚动范围。 | 部分实现 |
| ACC-130 | 调用状态和费用 | src/renderer-v2/features/account/usage.test.ts:171 | 分别打开失败已收费、失败未收费及正常消费记录，状态与金额应可区分。无可用价格时不显示为免费，极小金额仍可辨认。 | 部分实现 |
| ACC-131 | 调用详情与客服查询 | src/renderer-v2/features/account/UsageDetails.tsx:31 | 打开调用详情，核对模型、请求编号、耗时和失败原因，点击复制得到该记录编号。缺少编号时显示未提供且不可复制，有流式异常时展示详情。 | 部分实现 |
| ACC-132 | 计费明细与分档 | src/renderer-v2/features/account/UsageDetails.tsx:80 | 分别提供按次、按 Token 和分档计费记录，核对输入输出费用、命中档位及实际合计。无单价时以总费用为准，不能凭零单价推断按次计费。 | 部分实现 |
| ACC-133 | 历史图像费用 | electron/sub2api-relay-backend.test.ts:456 | 模拟带有文本与图像 Token 和费用的历史记录，分别保留原始分项且合计只计一次。缺少图像费用时不自行推算，不显示后台管理字段。 | 部分实现 |
| ACC-134 | 生成任务查询 | src/renderer-v2/features/account/AccountUsage.tsx:806 | 以起止时间、平台、任务编号、状态和动作组合查询，切换分页后打开详情。未知状态显示待确认，有结果链接可复制，查询失败提供重新加载。 | 待迁移 |
| ACC-135 | 任务完成通知 | src/renderer-v2/features/account/AccountUsage.tsx:783 | 首次读取已完成任务不重复通知，记录从处理中变为成功时仅通知一次。切换账号后同号任务不得沿用上个账号的状态。 | 待迁移 |
| ACC-136 | 分组价格表 | electron/account-price-list.test.ts:10 | 在星芒版打开价格表并筛选可用分组，核对每百万 Token 的输入输出价格和分组倍率。按次计费显示次价，阶梯计费显示说明，无法定价和不可用分组不出现错误数字。 | 待迁移 |
| ACC-137 | 价格表按需读取 | src/renderer-v2/features/account/AccountUsage.tsx:961 | 先看调用明细，首次进入价格表才请求价目，再切回不反复读取。模拟失败时提示稍后重试，仍可浏览调用记录。 | 待迁移 |
| ACC-138 | 充值和订阅独立加载 | src/renderer-v2/features/account/AccountRecharge.tsx:241 | 让订阅查询失败但充值信息成功，充值仍可用。页面切回或窗口回前台后更新档位和活动，一分钟内反复切换不重复询价。 | 待迁移 |
| ACC-139 | 可用支付渠道 | src/renderer-v2/features/account/recharge.ts#topupPaymentMethods | 余额充值只显示可下单的易支付渠道。购买订阅时按开关和套餐绑定信息列出易支付、Stripe、Creem 或 Waffo-Pancake，缺少必要绑定的渠道不显示。 | 待迁移 |
| ACC-140 | 临时关闭支付方式 | electron/payment-methods-off.test.ts:14 | 模拟状态配置隐藏某渠道，忽略大小写从列表移除，已打开的旧表单也不能继续该渠道下单。状态配置读取失败时保留原可用渠道。 | 待迁移 |
| ACC-141 | 充值金额校验 | src/renderer-v2/features/account/AccountRecharge.tsx:428 | 选择快捷档位再输入自定义金额，以自定义为准，清空后恢复档位。没有可用金额、金额非整数或低于渠道最低金额时说明原因并禁止充值，切换渠道重新校验。 | 待迁移 |
| ACC-142 | 双站充值报价 | src/renderer-v2/features/account/topup-tier.test.ts:52 | 星芒站按到账美元档位和优惠显示实付与赠送。历史站按实付人民币乘到账倍率计算美元，倍率为一不显示赠送，报价失败时不虚构应付金额。 | 待迁移 |
| ACC-143 | 临近优惠档位 | src/renderer-v2/features/account/recharge.ts#nextTopupBonusIncentive | 选低于下一优惠档位的金额，核对还需补多少及相应赠送。没有更高有效优惠时隐藏提示，不将赠送重复算入本金。 | 待迁移 |
| ACC-144 | 付款前复核 | src/renderer-v2/features/account/AccountRecharge.test.tsx:44 | 点击充值重新获取报价，金额、汇率和赠送一致且此前已展示时直接打开支付。报价变化或先前未知时先确认，取消不创建订单。 | 待迁移 |
| ACC-145 | 过时的报价 | src/renderer-v2/features/account/AccountRecharge.tsx:305 | 等待报价时切换金额、档位或渠道，先前响应晚到不得覆盖当前报价或按旧金额下单，活动已撤下时也不再承诺旧赠送。 | 待迁移 |
| ACC-146 | 兑换充值码 | src/renderer-v2/features/account/recharge.ts#redeemSuccessText | 分别兑换余额、订阅和并发额度，按类型提示并刷新相关数据。余额兑换仅在金额和单位有效时显示到账数，失败不改变既有状态。 | 待迁移 |
| ACC-147 | 套餐和续费信息 | src/renderer-v2/features/account/recharge.test.ts:138 | 核对价格币种、有效期、额度、用量、到期与重置时间。仅日重置套餐标明每日恢复，续费定位匹配的有效订阅，不能将历史站分组编号当套餐编号。 | 待迁移 |
| ACC-148 | 扣费顺序 | src/renderer-v2/features/account/recharge.ts#billingPreferenceNote | 星芒账号依次保存订阅优先、余额优先、只用订阅、只用余额，重读后选项及耗尽说明一致。已选择仅用订阅时即使订阅过期仍可改回。 | 待迁移 |
| ACC-149 | 历史站订阅限制 | electron/sub2api-relay-backend.ts:40 | 登录历史账号可查看订阅并在线购买，不显示修改扣费顺序、余额购买或充值差额入口。发起不支持的操作时不发送写请求。 | 待迁移 |
| ACC-150 | 订阅余额购买 | src/renderer-v2/features/account/AccountRecharge.tsx:609 | 用允许余额支付的星芒套餐下单，购买成功刷新余额及订阅。仅美元定价能直接比较差额，不同币种不猜汇率，套餐禁用余额时撤去选项。 | 待迁移 |
| ACC-151 | 补齐套餐差额 | src/renderer-v2/features/account/recharge.ts#shortfallTopupAmount | 选择允许余额购买且余额不足的美元套餐，点击去充值差额。按差额向上取整且满足充值最低额，避免重复下单，充值后仍需确认购买。 | 待迁移 |
| ACC-152 | 套餐变更复核 | src/renderer-v2/features/account/AccountRecharge.tsx:575 | 打开购买或续费框后模拟调价、变更内容或下架。付款前同步最新方案并暂停提交，变更后需重新确认，下架后禁付，续费标题保留。 | 待迁移 |
| ACC-153 | 历史订阅下单 | electron/sub2api-relay-backend.test.ts:560 | 购买历史站套餐时按指定方案创建订单，不发送余额充值金额。支持平台只返回二维码，确认订阅后再按订阅分组同步涉及的工具。 | 待迁移 |
| ACC-154 | 支付窗口类型 | electron/ipc/handlers/account-billing.ts#registerAccountBillingHandlers | 分别模拟返回表单、支付网址和二维码，验证订单信息后在独立窗口打开。拒绝未知类型、非法订单号和异常到期时间，下单期间切号不打开原订单。 | 待迁移 |
| ACC-155 | 支付窗口隔离 | electron/payment-window.test.ts:536 | 检查模拟收银页不能访问客户端能力、设备、下载或弹窗，跨域导航及唤起本地支付应用被阻止。仅从官方支付宝网关启程时允许对应收银域名。 | 待迁移 |
| ACC-156 | 收银页加载 | electron/payment-window.test.ts:946 | 模拟主文档已显示但子资源迟迟未完成，订单应开始确认。主文档始终未加载时关闭并报告超时，错误不能泄露支付地址或参数。 | 待迁移 |
| ACC-157 | 二维码金额与到期 | electron/payment-window.test.ts:350 | 核对二维码支付金额、币种与本地截止时间，跨日显示日期，无截止时间则省略。倒计时占位文字不能令窗口提前关闭。 | 待迁移 |
| ACC-158 | 到账判断 | electron/payment-status-reader.test.ts:30 | 对同时存在相似订单号的情况优先精确查询，回退搜索也要全号相等。历史站不以旧订单列表猜测到账，其他账号的订单及旧会话回执一律忽略。 | 待迁移 |
| ACC-159 | 支付结果可信来源 | electron/payment-window.test.ts:756 | 让收银页显示成功但账号服务仍待付款，客户端不得报到账。只在后台确认本单已结算后展示成功并刷新余额或订阅，网络错误及未知状态可重试，轮询不重叠。 | 待迁移 |
| ACC-160 | 关闭后继续确认 | electron/payment-window.test.ts:1174 | 主动关闭或十分钟窗口时限到达后，仍在后台最多确认十五分钟。期间到账应展示实际结果，到时仍无结论显示未确认，不能按失败或已付处理。 | 待迁移 |
| ACC-161 | 替换订单与切号 | electron/payment-window.test.ts:1260 | 在支付期间切号，若最终仍为原账号则沿用原截止时间继续确认。已换到新账号、退出或开启新订单时停止旧单监测，迟到结果不得串单。 | 待迁移 |
| ACC-162 | 订单搜索与回跳 | src/renderer-v2/features/account/AccountRecharge.tsx:1308 | 在我的订单中输入带空格的订单号，停输 300 毫秒后按去掉首尾空格的结果查询，清空或付款回跳立即查询。支付窗口打开与关闭、到账或超时均刷新对应订单。 | 待迁移 |
| ACC-163 | 订单内容 | src/renderer-v2/features/account/recharge.test.ts:321 | 展示充值单和订阅单，核对订单号、支付渠道、状态、金额和币种。订阅不显示为零元充值，未支付和仍开着支付窗口的订单有不同提示。 | 待迁移 |
| ACC-164 | 开票中心入口 | electron/invoice-portal-window.test.ts:239 | 分别从两套包的订单区打开开票中心，对应本站独立登录窗口，不自动传递客户端密码。重复点击聚焦已打开窗口，未知站点或加载失败时提示且不落到其他站。 | 待迁移 |
| ACC-165 | 开票登录隔离 | electron/invoice-portal-window.test.ts:408 | 用不同账号依次打开开票中心，切号或退出即关闭旧窗口并清除上个账号的开票登录。外部网页不得跳到其他站点或调用客户端功能。 | 待迁移 |
| ACC-166 | 发票保存 | electron/invoice-portal-window.test.ts:430 | 仅接受开票页给出的合规 PDF、PNG 或 JPEG 发票，按实际类型确定扩展名，经保存对话框原子写入。取消不生成文件，异常或过大的下载拒绝并提示。 | 待迁移 |
| ACC-167 | 站点数据兼容 | electron/realm-data-roots.test.ts:11 | 读取同一用户编号在两个站点的历史数据，星芒站沿用原目录，历史站使用独立目录。非法站点或账号编号拒绝访问，不把数据合并到默认账号。 | 待迁移 |
| ACC-168 | 切换工具的账号来源 | electron/account-source-switch.test.ts:37 | 从官方登录切到账号密钥时先备份，写入后验证。备份失败零写入，明确配置不可用时恢复原配置和原偏好，恢复失败提供备份页入口。 | 待迁移 |
| ACC-169 | 来源验证异常 | electron/account-source-switch.test.ts:74 | 分别模拟验证时服务临时不可用、余额耗尽、限流和分组无渠道。前三者区分原因并保留已写配置，确认分组无渠道才回滚，不把限流误报为余额不足。 | 待迁移 |
| ACC-170 | 恢复官方登录 | electron/account-source-switch.test.ts:136 | 从账号密钥切回官方登录不发中转请求。本机无登录记录时提示如何登录，探测失败时保留未知状态，操作中途失败恢复备份。 | 待迁移 |
| ACC-171 | 连接线路设置 | src/renderer-v2/features/app/RelayRouteSettings.tsx#RelayRouteSettings | 从登录页或设置页打开连接线路，仅展示本包账号的自动、只用线路 1、只用线路 2。保存中禁用重复操作，登录页返回后保留已填表单。 | 待迁移 |
| ACC-172 | 线路重启生效 | src/renderer-v2/features/app/RelayRouteSettings.tsx#RelayRouteRestartNotice | 更改偏好后显示待重开，当前连接仍沿用启动时选择。点现在重开先提示保存工作，取消可稍后处理，重启确认新偏好生效后移除提示。 | 部分实现 |
| ACC-173 | 旧线路偏好兼容 | electron/relay-sites.test.ts:363 | 缺少偏好默认自动，旧版保存的 primary 和 direct 分别保留为只用线路 1 和只用线路 2。历史别名可识别旧地址，不作为自动切换候选。 | 部分实现 |
| ACC-174 | 固定线路 | electron/relay-route-controller.test.ts:168 | 固定任选一条线路并模拟多次连接失败，该站不参与自动探测或自动切换，显示为用户指定。专属接口的既定分流不改变保存的选择。 | 部分实现 |
| ACC-175 | 自动线路初始值 | electron/relay-route-controller.test.ts:145 | 两站均无可用历史结论时，星芒先用线路 2，历史站先尝试线路 1。历史站未确认可用线路之前，工具配置保持原地址。 | 部分实现 |
| ACC-176 | 星芒首次连接 | electron/relay-route-controller.test.ts:397 | 新环境首次探测，线路 2 失败且线路 1 可用时立即改用线路 1。两线都在优先等待期内可用时选线路 2，均失败则保留现状并稍后重试。 | 部分实现 |
| ACC-177 | 历史站首选与旧结论 | electron/relay-route-controller.test.ts:217 | 载入旧版历史站因早期偏好保存的线路 2 记录时重新优先线路 1。若旧记录明确来自线路 1 故障，保留线路 2；星芒站的记录不受影响。 | 部分实现 |
| ACC-178 | 日常故障切换 | electron/relay-route-controller.test.ts:367 | 已确认首选线路后，常规探测连续三次失败且备用可用才更换，中间成功一次重新计数。两线均失败不切换，单次业务拒绝不触发切线。 | 部分实现 |
| ACC-179 | 恢复首选线路 | electron/relay-route-controller.test.ts:556 | 备用仍正常时每两分钟检查首选线路，持续十分钟均成功才恢复。中途失败重新计时，备用已故障且首选可用时不等待十分钟。 | 部分实现 |
| ACC-180 | 网络变化与手动复查 | electron/relay-route-controller.test.ts:1069 | 模拟唤醒或连续换网，等待网络稳定后合并复查两线。手动重新检查也复查两线，当前线路复测确认失效且另一线可用时切换。 | 部分实现 |
| ACC-181 | 请求中断触发复查 | electron/relay-route-controller.test.ts:695 | 五分钟内首选线路三次无响应或响应中断，即使健康探测正常也检查备用线路。备用不可用不切换，主动取消和普通业务错误不累计。 | 部分实现 |
| ACC-182 | 只检查在用站点 | electron/relay-route-controller.test.ts:1305 | 仅启用当前安装包所需站点，启动、手动复查和网络恢复都不探测闲置站点。兼容模式后续首次启用其他站点才为它启动检测。 | 部分实现 |
| ACC-183 | 线路探测有效性 | electron/relay-route-controller.test.ts:1648 | 模拟返回成功 JSON、网页、重定向和错误响应，只有合规成功响应算可达。探测不带登录凭据，不跟随跳转，非 HTTPS 地址直接拒绝。 | 部分实现 |
| ACC-184 | 线路结论持久化 | electron/relay-route-controller.test.ts:1559 | 换线后重启恢复已确认线路和最近变化原因。损坏或陌生字段不被当作有效结论，旧格式仍可读，慢写入不得覆盖较新的判断。 | 部分实现 |
| ACC-185 | 读请求备用线路 | electron/relay-line-fetch.test.ts:166 | 自动模式下模拟连接失败、网关页或异常拦截页，符合条件的读取只在同站另一线重试一次。业务服务器明确拒绝时不换线，最终记录实际承载请求的线路。 | 部分实现 |
| ACC-186 | 慢读和中途断流 | electron/relay-line-fetch.test.ts:489 | 读取迟迟无响应时备用线先给有效结果可结束原请求。备用线只返回网页时保留对原线的等待，已经开始传输后中断不自动重放。 | 部分实现 |
| ACC-187 | 写请求防重复 | electron/relay-line-fetch.test.ts:215 | 模拟充值、改密、创建密钥和发送邮件。仅确知未送达时允许换线重发，已可能生效、流式请求或已返回部分内容均不能自动重放，发邮件即使用读取形式也按写操作处理。 | 部分实现 |
| ACC-188 | 线路专属接口 | electron/relay-line-fetch.test.ts:858 | 在自动或固定线路 2 下读取价格表，直接走线路 1。其他被线路 2 明确拦下的接口按站点与路径记忆半小时，到时再尝试，不扩大到其他路径。 | 部分实现 |
| ACC-189 | 工具与应用线路分离 | electron/system-service-tool-route.test.ts:521 | 模拟星芒账号的工具线路改变且客户端线路未变，设置应分别显示两条实际线路，工具只迁到工具线路。历史账号仍跟随应用线路。 | 部分实现 |
| ACC-190 | 工具首次探测 | electron/tool-route-controller.test.ts:232 | 新安装时工具首选线路 2 首次失败且线路 1 可达，即可退到线路 1。已有结论时按三次失败判定，缓慢但持续传输的探测不算断线。 | 待迁移 |
| ACC-191 | 工具线路恢复等待 | electron/tool-route-controller.test.ts:504 | 近七日故障次数依次为零或一次、两次、三次、四次以上时，恢复等待期依次为零、一小时、六小时和二十四小时。重启保留剩余时间，常规恢复需每两分钟连续六次通过。 | 待迁移 |
| ACC-192 | 服务切换期 | electron/tool-route-controller.test.ts:395 | 模拟服务状态提示正在切换，首个故障起等待五分钟。期间恢复则不迁移，仍失败时只切到可用备用线，两线都不可用时提示故障而非一直显示切换中。 | 待迁移 |
| ACC-193 | 工具线路状态提示 | electron/tool-route-status.test.ts:22 | 两条工具线路都不可用时区分客户端本身能否连接，恢复后清除故障提示，迟到的探测不能重新显示故障。异常指向提示须标明实际受影响线路。 | 待迁移 |
| ACC-194 | 星芒版超大对话 | electron/tool-route-controller.test.ts:626 | 在自动线路 1 上模拟 Codex 对话超过线路承载限制，线路 2 探测成功即可迁移，不计入普通故障次数。固定线路或目标不可用则不改，线路 2 后续失效仍可回退。 | 待迁移 |
| ACC-195 | 历史版超大对话 | electron/relay-route-controller.test.ts:1412 | 在历史站触发超大对话后，线路 2 可用时保留一天，重启延续剩余时间。期满恢复常规检查，保留期内线路 2 故障也可回线路 1 并清除保留状态。 | 待迁移 |
| ACC-196 | 超大对话重启提示 | electron/system-service-tool-route.test.ts:477 | 仅当 Codex 配置已切到线路 2 时单独提示重启 Codex，即使当日已提示过。仍在线路 1、官方登录或由其他程序维护时不发重启提示。 | 待迁移 |
| ACC-197 | 线路跟随前核对归属 | electron/system-service-tool-route.test.ts:363 | 模拟无来源记录的旧工具配置，只有能核实本站账号签发的该工具密钥时才允许跟随。手填、未知归属、官方登录、不同站点及退役工具配置不修改。 | 待迁移 |
| ACC-198 | 线路改写范围 | electron/tool-route-rewrite.test.ts:10 | 对带注释、空行、重复地址和特殊引号的 TOML、JSON 及环境文件切线，只改目标字段，保留其他值、顺序和换行。解析失败或目标不明确时不写。 | 待迁移 |
| ACC-199 | 首次跟随备份 | electron/system-service-tool-route.test.ts:130 | 连续触发多次自动换线，首次改写前保留完整原始备份，后续换线不覆盖原备份。服务指示走旧版合并方式时不重复执行局部改写。 | 待迁移 |
| ACC-200 | 线路回读和冲突 | electron/system-service-tool-route.test.ts:164 | 跟随后一分钟复查配置，外部第一次改回可再跟随一次，二十四小时内第二次改回后停止争抢并标识由其他程序管理。 | 待迁移 |
| ACC-201 | 线路写入重试 | electron/system-service-tool-route.test.ts:201 | 模拟临时写入失败，每五分钟重试，连续十二次失败后停止。切号后不把原工具的失败记录或重启提示带到新账号。 | 待迁移 |
| ACC-202 | 运行中工具提示 | electron/system-service-tool-route.test.ts:220 | 故障切线并成功写入后，对仍在运行的工具按每工具每天一次提示重启。已关闭、用户主动选择或已关闭提示时不重复弹框，不能自动中止正在进行的任务。 | 待迁移 |
| ACC-203 | 历史站配置跟随 | electron/system-service-tool-route.test.ts:611 | 历史站故障切线后按整轮合并写入，完成后汇总本轮受影响且仍在运行的工具，只提示一次。轮次结束前换号则丢弃旧轮次结果。 | 待迁移 |
