# 模块职责与依赖方向

> **维护提示** — 新增进程、共享模型或运行依赖时更新
> **最后验证** — 2026-12-27（移动分栏编辑、主机设置与同步边界）

> **对应代码** — [工作区清单](../../Cargo.toml)。

**CURRENT**。单一 Git 仓库和 Cargo Workspace，桌面、API 与网关分别构建和升级。控制台资源随 API 镜像分发。

## 一、宿主只装配需要的组件

先按依赖方向确定边界。没有独立行为和验证需求的模块不提前拆成空 crate。

| 位置 | 责任 | 不允许的依赖 |
|---|---|---|
| `apps/desktop` | GPUI 窗口、主题、语言、操作分发、后台任务入口 | 直接查询云数据库 |
| [移动核心](../../apps/mobile/core/src/bridge.rs) | 处理 SSH、跳板、交互认证、PTY、SFTP、转发、原生密钥操作、[账号同步](../../apps/mobile/core/src/sync.rs)和[按服务选择资料库](../../apps/mobile/core/src/sync/servers.rs) | GPUI、浏览器、桌面本地文件 |
| [移动界面](../../apps/mobile/ui/src/main.ts)、[Android](../../apps/mobile/android/build.sh)、[iOS](../../apps/mobile/ios/build.sh) | [主机目录](../../apps/mobile/ui/src/hosts.ts)、[分栏编辑](../../apps/mobile/ui/src/host-editor.ts)、[登录偏好](../../apps/mobile/ui/src/editor-login.ts)、[手势](../../apps/mobile/ui/src/host-gesture.ts)、[主机选择](../../apps/mobile/ui/src/host-selection.ts)、[批量修改](../../apps/mobile/ui/src/host-batch.ts)、[批量连接](../../apps/mobile/ui/src/host-connections.ts)、[动效](../../apps/mobile/ui/src/motion.ts)、[SSH 工具选择](../../apps/mobile/ui/src/tool-directory.ts)、[独立网页视图](../../apps/mobile/ui/src/remote-browser.ts)、[常驻标签](../../apps/mobile/ui/src/session-tabs.ts)、[终端配色](../../apps/mobile/ui/src/terminal-options.ts)、[共享图标](../../apps/console/src/artwork.ts)、[密钥与身份](../../apps/mobile/ui/src/identities.ts)、[设置](../../apps/mobile/ui/src/settings.ts)、离线包资源、原生窗口、键盘、私有资料、系统凭据、文件选择器与会话桥接 | 在应用桥内执行远端脚本、桌面主密钥和 Web 网关身份 |
| `apps/server` | Axum、设备、同步事务、Web 路由、授权决策 | GPUI、桌面密钥 |
| `apps/gateway` | 受控 SSH 出口、WebSocket、会话回收 | 直接遍历加密数据 |
| `apps/console` | 本地打包的 TypeScript、xterm.js | 桌面运行时、远端第三方脚本 |
| [共享实体](../../crates/model/src/lib.rs)、[同步事务](../../apps/server/src/sync.rs) | 版本化数据与变更协议 | 宿主句柄、UI 依赖 |
| `crates/ssh` | 认证、指纹、通道、传输和转发 | 默认信任策略、具体存储 |
| [终端](../../crates/terminal/src/lib.rs) | 终端网格、PTY、剪贴板 | 服务端连接池 |
| [加密数据](../../crates/vault/src/lib.rs)、[认证](../../apps/server/src/auth.rs) | 密文封装、设备授权、OIDC 校验 | 传输桌面主密钥或本机解锁文件的接口 |

## 二、按数据路径验收

桌面端持有本地凭据并直连。非托管服务只接触密文及必要元数据，Web 登录使用单独发布的目标和网关身份。托管服务能解密同步记录，将会话所需凭据单独封装交给网关。三者分别做故障演练。

- [SSH、终端与文件传输](02-terminal.md)
- [加密同步与恢复](03-sync.md)
- [浏览器 SSH](04-web-ssh.md)
- [移动端](../11-hosts/03-mobile/01-overview.md)通过本地桥接调用 `termferry-ssh`。目录与[文件传输](../../apps/mobile/core/src/transfer.rs)通过 `Session::sftp_stream` 在现有连接上单独开通道。原生层管理私有暂存文件路径和已保存的凭据。界面使用请求标识，不接收已保存的凭据明文或文件传输载荷。桌面调用方式保持不变。移动独立密钥通过原生专用接口生成或导入，设备保管私钥，页面仅可查询公开资料。手动传递直连配置时使用[桌面导出](../../apps/desktop/src/hosts/config.rs)与[移动解析](../../apps/mobile/ui/src/ssh-config.ts)都支持的 SSH 配置字段。
- [双栏传输](05-files.md)
- [主机与身份编辑](06-editing.md)
- [服务接口](../10-developer-api/00-overview.md)

---

[文档中心](../README.md)
