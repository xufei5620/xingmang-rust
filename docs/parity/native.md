# 原生程序验证记录

2026-12-20 在 [b3de142](https://github.com/xufei5620/xingmang-rust/tree/b3de142983197bf9ca5a58e69d1564207fcbeb2f) 手动运行[五种系统和处理器组合](https://github.com/xufei5620/xingmang-rust/actions/runs/50660761186)。每组使用临时工具目录与两份测试配置，下载该平台的官方包，按受信清单验证后安装、复检和复用程序。每款工具分别向本机的星芒账号和历史账号模拟服务发送固定问题，最后移除临时安装，核对两套配置仍在。

| 运行器日志 | 安装与复检 | 模拟问答 | 移除后保留配置 | 桌面应用版本查询 |
| --- | ---: | ---: | ---: | ---: |
| [Ubuntu x64](https://github.com/xufei5620/xingmang-rust/actions/runs/50660761186/job/156322774247) | 3/3 | 6/6 | 3/3 | 无 |
| [Ubuntu ARM64](https://github.com/xufei5620/xingmang-rust/actions/runs/50660761186/job/156322774551) | 3/3 | 6/6 | 3/3 | 无 |
| [macOS Apple 芯片](https://github.com/xufei5620/xingmang-rust/actions/runs/50660761186/job/156322774617) | 4/4 | 8/8 | 4/4 | 3/3 |
| [Windows x64](https://github.com/xufei5620/xingmang-rust/actions/runs/50660761186/job/156322774639) | 4/4 | 8/8 | 4/4 | 2/2 |
| [macOS Intel](https://github.com/xufei5620/xingmang-rust/actions/runs/50660761186/job/156322774737) | 4/4 | 8/8 | 4/4 | 3/3 |

- 五种环境均运行 Claude Code 2.1.347、Codex CLI 0.177.4 和 Grok CLI 1.0.112。Windows 与两种 Mac 还运行 Antigravity CLI 1.6.1。
- 上一轮[问答记录](https://github.com/xufei5620/xingmang-rust/actions/runs/50657824543)有 5 次 Grok 测试失败。在 Linux 隔离环境中延迟最后一条并发响应可复现客户端提前断开。测试现在逐条核对请求协议、示例密钥与型号，Grok 即便放弃一条并发响应，也必须有完整回答、匹配的程序输出和成功退出。其他协议或写入错误仍然失败。
- 另行查询了 Windows 的 Codex 和 Antigravity 桌面端，以及两个 Mac 平台的 Codex、Claude Desktop、Antigravity 桌面端。Claude 的 Windows 官方入口是直接下载，没有独立的版本清单。

这里只记录该提交的一次运行。未验证真实账号登录、计费或生产中转，也未据此确认系统级安装、桌面应用部署、交互式终端或完整的旧版功能。复现命令见[独立试装](../../README.md#独立试装)。

## 2026-12-20 桌面安装包首次验证

[首次运行](https://github.com/xufei5620/xingmang-rust/actions/runs/50664041280)使用临时目录和厂商公开下载地址，逐一验证后删除安装包。应用没有运行或安装。

| 系统 | Antigravity | Claude Desktop | Codex |
| --- | --- | --- | --- |
| [Windows x64](https://github.com/xufei5620/xingmang-rust/actions/runs/50664041280/job/156333040896) | 2.42.0 通过 | 19.39161.4.0 通过 | 包版本或身份检查未通过 |
| [macOS Apple 芯片](https://github.com/xufei5620/xingmang-rust/actions/runs/50664041280/job/156333040577) | 2.42.0 通过 | 19.39161.4 通过 | 解包时停止 |
| [macOS Intel](https://github.com/xufei5620/xingmang-rust/actions/runs/50664041280/job/156333040987) | 未开始 | 未开始 | 下载 Rust 工具链时域名解析失败 |

本地 Windows 复验读到的 Codex MSIX 版本为 `26.1215.2850.0`，同一轮[厂商清单](https://persistent.oaistatic.com/codex-app-prod/windows-store-update.json)要求至少 `26.1215.5372.0`。该文件的身份及 Windows 签名验证通过，版本未达到要求，保持拒绝。该清单和安装包会随时间改变。

Apple 芯片安装包中除框架之外，还有指向包内的资源别名和 Node 工具链接。现已单独识别 Codex 的这些路径，写入前在压缩包目录中解析指向，解包后仍需验证应用身份、版本、架构、签名和系统评估。

## 2026-12-20 桌面端复验

[第二次独立运行](https://github.com/xufei5620/xingmang-rust/actions/runs/50666696024)先检查干净系统的三个应用，再从厂商官网下载。三个系统都未检出预装应用，仅验证了未装的情况。9 份安装包有 6 份通过，整次运行按失败记录。

| 平台 | Antigravity | Claude Desktop | Codex |
| --- | --- | --- | --- |
| [Windows x64](https://github.com/xufei5620/xingmang-rust/actions/runs/50666696024/job/156341355196) | 2.42.0 通过 | 19.39161.4.0 通过 | 实际版本 26.1215.2850.0，清单要求 26.1215.5372.0 |
| [macOS Apple 芯片](https://github.com/xufei5620/xingmang-rust/actions/runs/50666696024/job/156341355546) | 2.42.0 通过 | 19.39161.4 通过 | 解包时停止 |
| [macOS Intel](https://github.com/xufei5620/xingmang-rust/actions/runs/50666696024/job/156341355579) | 2.42.0 通过 | 19.39161.4 通过 | 解包时停止 |

对照 Apple 芯片版本 ZIP 的中央目录和数据条目，Spot.app 内有 OpenAIXPlat 和 Sentry 框架，Skydive.app 内有 LiveKitWebRTC 框架。三者的 Current、Resources 和框架同名入口都是包内链接。本次将这些具体位置和目录关系加入检查，仍拒绝指向缺失文件或跨出包的链接。平台签名检查保持不变。

## 2026-12-20 Mac 单项复测

[仅验证 Codex 的运行](https://github.com/xufei5620/xingmang-rust/actions/runs/50667963073)在相同的临时目录规则下通过解包、应用身份、版本、架构和系统签名检查。

| 平台 | 版本 | 字节数 | 验证耗时 |
| --- | --- | ---: | ---: |
| [macOS Apple 芯片](https://github.com/xufei5620/xingmang-rust/actions/runs/50667963073/job/156345271553) | 26.1215.41732 | 746238987 | 20 秒 |
| [macOS Intel](https://github.com/xufei5620/xingmang-rust/actions/runs/50667963073/job/156345271332) | 26.1215.41732 | 763561401 | 33 秒 |

本次没有重跑 Windows 或另外两款应用。桌面安装包没有部署。Windows Codex 仍以前一次版本检查失败为准。
