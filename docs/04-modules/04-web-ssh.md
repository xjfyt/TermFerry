# Web SSH 授权与会话边界

> **对应代码** — [公开接口与内部租约](../../crates/web/src/api.rs)、[数据表](../../crates/web/src/schema.sql)、[网关](../../apps/gateway/src/main.rs)、[出口限制](../../apps/gateway/src/policy.rs)
> **维护提示** — 网页授权、网络出口、凭据托管与审计变化时更新
> **最后验证** — 2026-12-22（源码与协议静态复核，验收以台账为准）

**CURRENT**。网页只连接明确发布且网关可达的目标。部署前阅读[网关配置](../03-config/02-gateway.md)。网关属于受信 SSH 客户端，可接触该身份和终端明文。桌面加密数据密钥不发送给网关。

## 一、两层授权

桌面通过可信设备会话发布目标，控制台可撤销，部署者独立控制网关静态路由。由服务器挂载的登录中间件检查所有者与 Web CSRF，网关侧仅按管理员授权的固定 IP 和身份连接。

| 入口 | 行为 |
|---|---|
| GET /v1/web-targets | 返回本人已发布的 id、label、group、host、port、username、fingerprint、identity。API 附上授权版本 version。仅前述业务字段允许发布，API 可看到对应明文摘要 |
| POST /v1/web-targets | 受信桌面发布或确认新版本。已删除的主机拒绝发布，重新发布使旧版本票据和租约失效 |
| DELETE /v1/web-targets/{id} | 受信桌面或所有者浏览器撤销授权，幂等返回 204。同步收到同 ID 的删除变更时在同一事务撤销 |
| POST /v1/web-targets/{id}/tickets | 仅浏览器会话。控制台提供列表中所见的 version，变化时拒绝连接并返回 409。按主体最多 64 条有效票据与连接，返回一次性票据，30 秒有效 |
| GET /v1/web-events | 本人最近 200 条事件。session_id 是审计关联号，不是登录凭据。at 单位为 Unix 秒 |

静态路由同时核对身份别名、主机、端口、用户名和指纹。连接使用预先绑定的地址，SSH 校验实际服务器公钥。用户不能通过网页指定新目标或文件路径。普通桌面配置变更后，旧发布快照仍有效，必须显式撤销或重新发布。更新网关路由需重启。

## 二、连接与回收

同源 WSS 路径为 `/terminal`。服务只接收可信 Origin、唯一且格式正确的会话 Cookie。首帧须在 5 秒内发送 JSON，含 ticket、cols、rows，网关用会话 Cookie 的摘要与票据向 API 验证绑定。API 按主体、浏览器会话、精确发布版本、期限与未使用标志，在事务中单次兑换票据。

1. 网关 SSH 握手与 PTY 申请限时 15 秒。成功后再次确认授权，返回 ready 文本事件。数据走二进制帧，尺寸变更走 resize JSON。允许宽 2–500 列、高 1–300 行，客户端消息上限 64 KiB。
2. 网关每 2 秒检查会话是否有效。API 超时、授权变更、退出或过期时关闭租约，输入输出阻塞不影响检查。超过 20 秒未续约的租约不可复用。后续签发时回收失联记录。连接断开或用户空闲超时后禁止重放输入。
3. 内部路由 `/internal/web/redeem`、`/internal/web/heartbeat`、`/internal/web/report` 由专用共享密钥保护。浏览器不能直接调用，代理也须阻断。失败事件使用固定原因码，不向页面透出 SSH 调用栈或密钥。

## 三、审计与验证

日志保留不透明目标 ID、结果、时间与会话关联号。票据仅存摘要。禁止录制键入、输出、Cookie、口令和票据。参考 [xterm.js 安全指南](https://xtermjs.org/docs/guides/security/) 和 [OWASP WebSocket 防护](https://cheatsheetseries.owasp.org/cheatsheets/WebSocket_Security_Cheat_Sheet.html)。

普通测试覆盖目标字段、Origin、Cookie 和帧边界。临时 PostgreSQL 的授权测试需要 CREATEDB，执行 `cargo test -p termferry-web -- --ignored`，包含错误浏览器、重复票据和会话中撤销。浏览器到真实测试终端另按 AT-07 验收，禁止把跳过标记为通过。

---

[文档中心](../README.md)
