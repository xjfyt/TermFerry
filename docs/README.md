# TermFerry 文档中心

> **维护提示** — 新增主题、调整路径或计划状态时更新
> **最后验证** — 2026-12-27（桌面与移动端 Release 构建入口）

## 一、按任务阅读

[下载最新版 TermFerry](https://github.com/xjfyt/TermFerry/releases/latest)。桌面包未做发行签名。[跨平台构建](06-build/00-overview.md)同时提供 Android 和 iOS 的未签名 Release 制品。`CURRENT` 表示当前需求或首选计划有效，`DRAFT` 表示方案待验证。实际进度以台账为准。

| 分区 | 入口 | 使用场景 |
|---|---|---|
| 00 | [文档规范](00-doc-rules.md) | 命名、状态、校验和提交 |
| 01 | [项目范围](01-overview/01-introduction.md) | 产品目标与非目标 |
| 02 | [首轮验证](02-getting-started/01-first-iteration.md) | 前十个工作日、阻塞与取证 |
| 03 | [自建配置](03-config/01-self-hosting.md) | Casdoor、PostgreSQL、网关与密钥 |
| 04 | [模块职责](04-modules/01-overview.md) | 桌面会话、同步、Web SSH |
| 05 | [验收与恢复](05-maintenance/01-acceptance.md) · [真机测试清单](05-maintenance/02-desktop-checklist.md) | 故障演练、性能与放行 |
| 06 | [构建专区](06-build/00-overview.md) | GitHub Actions 与安装包 |
| 07 | [借鉴记录](07-inspired/00-overview.md) | 技术来源、落点及局限 |
| 08 | [迭代台账](08-progress/04-iteration-ledger.md) | 任务编号、依赖与状态 |
| 09 | [设计与计划](09-archive/00-overview.md) | 日期快照和实施顺序 |
| 10 | [接口草案](10-developer-api/00-overview.md) | 同步协议、设备与会话 |
| 11 | [宿主需求](11-hosts/00-overview.md) | 桌面、浏览器和[手机与平板](11-hosts/03-mobile/01-overview.md)的操作验收 |

## 二、当前建议路线

0.3.0 的仪表盘、主机配置、会话工具、文件传输和分屏操作见[桌面操作](11-hosts/01-desktop/01-overview.md)。先按[本地构建与验证](02-getting-started/02-run.md)启动桌面端，按[设置说明](11-hosts/01-desktop/02-settings.md)配置设备。自建参考[部署说明](06-build/01-deployment.md)及[网关配置](03-config/02-gateway.md)。开发时参考[实施计划](09-archive/plans/2026-12-22-first-release.md)，再按任务编号进入模块页。开始实现后，已验证行为随代码落入所属模块，历史快照不反向覆盖当前合同。
