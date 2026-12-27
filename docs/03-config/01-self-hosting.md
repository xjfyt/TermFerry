# 自建环境与身份配置

> **对应代码** — [服务入口](../../apps/server/src/main.rs)、[配置读取](../../apps/server/src/config.rs)、[登录处理](../../apps/server/src/auth.rs)、[迁移](../../apps/server/migrations/0001_core.sql)、[部署文件](../../deploy/compose.yaml)
>
> **维护提示** — 身份、数据库、网络、密钥或恢复方式变化时更新
> **最后验证** — 2026-12-27（复核默认地址与移动服务切换，正式 Casdoor 实例仍需联调）

**CURRENT**。TermFerry 面向个人自建环境。服务端使用 PostgreSQL 和两个 Casdoor 应用。网络连通、OIDC 协议、设备授权、加密数据解密需要分别验证。

[手机和平板](../11-hosts/03-mobile/01-overview.md)可独立直连 SSH 或经单层跳板连接。移动端和桌面端从[共享配置](../../crates/vault/src/lib.rs)读取 `DEFAULT_SYNC_SERVER`。首次登录会预填地址，已有设备优先使用本机保存的地址。请在「设置 → 账号与同步」核对服务和桌面端一致。自建服务使用完整 HTTPS 公开地址，可含路径，不能含登录信息、查询参数或片段。只有本机回环允许 HTTP。移动端[更换服务](../../apps/mobile/core/src/sync/servers.rs)会切换到独立资料库，每个服务地址仅绑定一个账号。

移动端沿用桌面 OIDC 公共客户端。允许回调到设备自身的 `http://127.0.0.1:<端口>/callback`，默认动态分配，要求固定回调地址时在登录页填已登记的 1024 至 65535 端口。不要把服务器密钥或 OIDC 客户端秘密配置到设备。授权设备可使用桌面已上传的身份和账号中的直连主机指纹。本机单独保存的凭据和设备密钥无法通过账号恢复。手动迁移的 SSH 配置不包含密钥、口令和信任信息。

## 一、环境变量

请通过进程或容器的密钥管理配置值。不要把真实端点、登录信息和密钥提交到仓库。

| 参数 | 要求与默认值 |
|---|---|
| `DATABASE_URL` | 必填。运行角色的 PostgreSQL 连接串。跨主机请启用 TLS 和证书验证 |
| `TF_MIGRATION_DATABASE_URL` | 可选。启动时运行 SQLx 和 Web 表迁移，默认使用运行连接。独立角色时需预先设置表与序列的默认授权 |
| `TF_PUBLIC_URL` | 必填。外部规范 HTTPS Origin，无子路径或非必要的默认端口。HTTP 仅允许本机回环联调 |
| `TF_OIDC_ISSUER` | 必填。必须与发现文档和 ID Token 的 issuer 一致，包括路径和末尾斜线 |
| `TF_OIDC_DISCOVERY_URL` | 可选，默认在 issuer 后加 `/.well-known/openid-configuration` |
| `TF_OIDC_SUBJECT` | 必填。允许的本人 Web 应用 `sub`，不使用邮箱、用户昵称或登录页输入值代替 |
| `TF_OIDC_DESKTOP_SUBJECT` | 可选。默认与 Web 主体相同。两个应用签发的 `sub` 不同时，在部署前独立验证同一人并显式设置 |
| `TF_WEB_CLIENT_ID`、`TF_WEB_CLIENT_SECRET` | 必填。Web 机密应用，提供 Token 端点的表单方式客户端认证 |
| `TF_DESKTOP_CLIENT_ID` | 必填。桌面公开应用，允许带 PKCE S256 的授权码流程，不向桌面发送客户端 secret |
| `TF_MANAGED_KEY` | 可选。仅 API 持有的独立托管密钥，启用后允许登录即同步与全量网页授权。请先阅读[托管模式](../04-modules/03-sync.md) |
| `TF_ALLOW_BOOTSTRAP` | 默认 false。仅初始化空库时临时设为 true，可信首台设备完成注册后立即恢复 false |
| `TF_BIND` | 开发默认 `127.0.0.1:8080`。容器仅在内部网络监听，外部通过反向代理 |
| `TF_CONSOLE_DIR` | 默认 `apps/console/dist`，相对于运行目录。必须只含编译出的公开静态资源 |
| `TF_GATEWAY_SECRET` | 启用 Web SSH 时配置与网关相同的高熵密钥，至少 32 个随机字节编码为可打印文本。缺失时票据服务拒绝使用 |

## 二、登录与配对

按 [Casdoor OIDC 发现](https://casdoor.org/docs/how-to-connect/oidc-client/) 和 [OAuth / PKCE](https://casdoor.org/docs/how-to-connect/oauth/) 配置授权码流程，启用 openid 与 profile。两个应用均需支持同一 issuer 的发现文档与 JWKS。服务不跟随身份端点的重定向。

1. Web 应用回调登记为 `TF_PUBLIC_URL` 拼接 `/v1/auth/callback`。浏览器访问 `/v1/auth/login`。校验 state、浏览器绑定、PKCE、nonce、签名、签发者、受众、签发时间、有效期与主体。支持 RS256、RS384、RS512、ES256。认证状态五分钟内有效，只能使用一次。
2. 桌面应用回调登记为 `http://127.0.0.1:<port>/callback`。客户端默认动态分配端口。若实例必须精确登记，设置桌面环境变量 `TERMFERRY_CALLBACK_PORT` 为已登记的空闲非特权端口，不放宽为任意 URL。
3. 桌面与 Web 分别登录。两套身份只通过配置显式归入同一个账户。改变 issuer 或 Web 主体会改变账户命名空间。迁移身份服务前应完成恢复演练。
4. 首台设备注册后立即保存离线恢复材料。后续设备在可信桌面核对配对码并批准，或使用本地恢复材料。请求自注册起十五分钟有效，过期后重新登录刷新申请。撤销后设备 ID 不可重用。请同时更换可能泄漏的目标服务器凭据。
5. Web 会话八小时有效，桌面会话三十天有效，到期重新登录。注销只使当前 TermFerry 会话失效，Casdoor 的全局登录状态由身份服务管理。Web 登录不会取得桌面加密数据密钥。

## 三、运行与代理

在仓库根目录启动，使用已完成的工作区依赖锁和前端资源。PostgreSQL 需要独立数据库，迁移角色须能建表。生产环境隔离迁移账号和 API 运行权限。

```bash
npm ci --prefix apps/console
npm run build --prefix apps/console
cargo run --locked -p termferry-server
```

服务启动时执行迁移。探活 `GET /healthz` 同时验证 PostgreSQL 可查询，不保证身份服务或 SSH 目标可达。数据库与 OIDC 端点需从服务容器可达，容器内回环地址不代表宿主机。

代理对公网只发布已配置的规范 Origin。将 `/terminal` 升级为同源 WebSocket 转给网关，外部禁止访问 `/internal/`。保留原始 Origin、Cookie 和授权头。限制认证入口请求速率、连接数、请求体大小与超时。访问日志不得记录回调查询串、Cookie、令牌或文件内容。控制台资源同源加载，退出登录后关闭相关会话。

## 四、备份与恢复边界

按[维护要求](../05-maintenance/01-acceptance.md)完成演练。恢复数据库前暂停 API 和网关，核对设备撤销清单，删除还原出来的旧会话、OIDC 尝试和 Web 票据，停用无法核实的 Web 授权。为受影响的库设置新随机世代 UUID 并重新认证。桌面将拉取一致快照，保留本地待提交变更。

本版设备撤销会阻断后续服务访问，但不会自动轮换个人加密数据主密钥，不能收回离线数据。旧备份和恢复材料应分开放置。请勿在完成密钥评审和恢复演练前导入生产凭据。

---

[文档中心](../README.md)
