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
