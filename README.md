# TermFerry

> **维护提示** — 产品范围、可用平台或交付状态变化时更新
> **最后验证** — 2026-12-22（规划与来源复核，未运行产品）

**规划阶段 · 暂无可执行程序或安装包**

TermFerry 是面向多台电脑的原生 SSH 与 SFTP 客户端项目。目标是在一台电脑保存主机，换一台电脑登录后继续使用相同的分组和身份。没有安装客户端时，可以在自建控制台连接事先授权的主机。

Native SSH and SFTP for multiple computers, with self-hosted sync and browser SSH. Planning only. No builds are available yet.

## 一、首版目标

日常连接由桌面端直接建立，配置服务停机时，已解锁的本地保险库仍可使用。

- Rust、GPUI 和 GPUI Kit，优先验证 macOS ARM64 和原生 Windows ARM64，同时覆盖 Windows x64、Linux x64。
- 主机、分组、标签、分屏、密钥、文件传输和转发，首发简体中文与英语。所有语言统一使用 **TermFerry**。
- 自建 PostgreSQL、Casdoor 单点登录、端到端加密的桌面同步与设备授权。
- 浏览器内直接打开 SSH。Web 网关仅连接明确授权的目标，使用单独的凭据。

## 二、从哪里开始

按顺序阅读[实施计划](docs/09-archive/plans/2026-12-22-first-release.md)、[首轮验证清单](docs/02-getting-started/01-first-iteration.md)、[构建与打包](docs/06-build/00-overview.md)及[进展台账](docs/08-progress/04-iteration-ledger.md)。当前只提交文档，GitHub Actions 属于下一阶段。

请勿通过公开议题、日志、测试数据或截图提交真实主机信息、账号、私钥及访问令牌。

---

[文档中心](docs/README.md)
