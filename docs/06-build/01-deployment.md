# 自建服务与恢复

> **对应代码** — [Compose](../../deploy/compose.yaml)、[Dockerfile](../../deploy/Dockerfile)、[反向代理](../../deploy/nginx.conf)、[备份](../../deploy/backup.sh)、[隔离还原](../../deploy/restore.sh)
>
> **维护提示** — 调整服务路由、绑定、镜像版本、授权、数据库迁移或恢复流程时更新
>
> **最后验证** — 2026-12-22（配置与运行入口复核，真实 Casdoor 和部署结果需分别记录）

## 一、准备运行环境

使用 Linux Docker Engine、Compose v2、可由容器访问的专用 PostgreSQL 数据库和两个 Casdoor 应用。控制台和 API 共用服务镜像。网关与 API 共享一条内部鉴权密钥，网关不读取数据库连接串或桌面加密数据密钥。

从仓库根进入 `deploy`。以下文件只初始化一次，已有配置不要覆盖。线下配置放在 `.env` 与 `secrets/`，禁止上传或把展开后的 Compose 配置贴到日志。

```bash
cd deploy
umask 077
cp -n .env.example .env
mkdir -p secrets/gateway
cp -n routes.example.json secrets/gateway/routes.json
```

容器内网关以 `65532:65532` 只读访问 `/run/secrets`。在普通 Linux 主机上可将 `secrets/gateway` 的组设为 `65532`，目录设 `0750`、文件 `0640`。使用 rootless Docker 时按实际 UID 映射配置 ACL。不要将个人私钥放入该目录。部署前阻止其他本地用户读取 `.env`。

依据[配置说明](../03-config/01-self-hosting.md)填写 [.env.example](../../deploy/.env.example) 的本地副本。注意以下边界。

1. `DATABASE_URL` 由容器内应用访问。`127.0.0.1` 在容器中表示容器自身。指向实际可达的 PostgreSQL 主机，使用专有数据库与账号。应用启动时运行迁移，若另配迁移角色，需给运行角色授权访问表与序列。可选项无值时整行保持注释。
2. `TF_PUBLIC_URL` 为独立 HTTPS 来源，不带路径。Web 回调为该来源下的 `/v1/auth/callback`。首次初始化只在本人主体 ID 已配置后临时启用 `TF_ALLOW_BOOTSTRAP=true`。批准首台设备后设回 `false`，执行 `docker compose up -d --no-build server` 使其生效。
3. `TF_GATEWAY_SECRET` 使用新的强随机值，例如 `openssl rand -hex 32` 的本地输出。API 与网关需要相同值。变更后需同时重建对应容器。不要复用 OIDC secret。
4. `routes.json` 默认为 `[]`。这使服务可以启动，同时没有可被网关连接的目标。启用真实 Web SSH 前，确认使用[托管模式](../04-modules/03-sync.md)还是静态路由。托管模式的网关可使用空数组路由文件，API 需单独保管并备份托管密钥。使用静态路由时按[网关设计](../04-modules/04-web-ssh.md)核对专用身份、固定地址与主机指纹。路由和密钥文件仅在网关目录提供，修改后重启网关。私钥和口令均不能出现在镜像、Git、命令行和日志里。

## 二、构建或加载

按需选择一种制品来源。在 `deploy` 目录执行以下操作。从源码构建时 Docker 需要访问镜像及依赖源。

```bash
docker compose config --quiet
docker compose build server gateway
docker compose up -d --no-build --wait
docker compose ps
```

使用 Actions 的 Linux amd64 服务包时，先在解压目录运行 `sha256sum -c SHA256SUMS` 和 `docker load -i TermFerry-services-linux-amd64-<短提交>.tar.gz`，再将附带文本的 `TF_TAG` 填入 `deploy/.env`。回到 `deploy` 运行 `docker compose up -d --no-build --wait`。镜像归档仅含 API 及网关，反向代理镜像和 PostgreSQL 需另备。排障时检查 `docker compose ps` 的健康状态，切勿对外粘贴敏感环境变量。

## 三、访问和网络隔离

宿主机只在回环监听 `TF_HTTP_PORT`，默认为 `9080`。Compose 内部的代理将 `/terminal` 转向网关，拦截 `/internal` 与其子路径，其余请求转发给 API。外层 HTTPS 代理需支持 WebSocket 升级，保留 Origin 与 Cookie，关闭带查询串的回调日志。不要直接反代 API 或为网关开放公网端口。

临时环境可设置 `TF_PUBLIC_URL=http://127.0.0.1:9080`，同步配置 Casdoor 的测试回调，使用 SSH 隧道从本地访问。测试前独立核验主机指纹，结束时按 Ctrl+C 关闭临时隧道并确认本地端口已释放。开发测试不得改变公网防火墙。

```bash
ssh -N -o ExitOnForwardFailure=yes -L 127.0.0.1:9080:127.0.0.1:9080 user@server.example.org
```

在另一个本地终端运行 `curl -fsS http://127.0.0.1:9080/healthz` 检查数据库在线。匿名请求 `/v1/me` 应拒绝访问。测试 Web SSH 需有网关可达的授权测试目标，健康检查不替代联调。

## 四、备份、升级与回退

使用与 PostgreSQL 主版本兼容的客户端工具。通过 `PGHOST`、`PGPORT`、`PGUSER`、`PGDATABASE` 及受保护的 `PGPASSFILE` 指向专用实例，避免把密码放在命令参数中。升级前暂停写入并保留旧的镜像标签、配置及迁移记录。

```bash
bash deploy/backup.sh /secure/backups
```

在仓库根运行。脚本输出自定义格式的 PostgreSQL 快照路径并检查归档目录。备份仍包含设备授权、令牌相关材料和 Web 目标，应加密保存并限制访问。数据库、网关身份、用户离线恢复凭据分开保管。

恢复仅在隔离实例执行。先切换 `PGHOST`、`PGUSER` 等变量指向无生产流量的验证环境，再从仓库根调用 `bash deploy/restore.sh /secure/backups/<文件名>.dump termferry_restore_drill`。脚本要求新库名有 `termferry_restore_` 前缀，已存在时停止。还原不保留原 ACL 或所有权，需重新核对授权。失败时可能留有新建空库，按实际情况处理。

恢复旧快照前核对设备撤销、Web 目标、会话、同步库世代和离线队列。不能确认撤销或历史变更时禁止开放访问，避免恢复旧授权。先验证应用兼容性和完整性，再按维护窗口调整数据库连接。若新模式不兼容旧二进制，不得直接切回旧镜像。`docker compose down` 只停止该部署并移除其容器及默认网络，外部数据库、密钥与配置另行维护。

---

[返回构建专区](00-overview.md) · [文档中心](../README.md)
