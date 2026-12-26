# 本地构建、试用与隔离联调

> **对应代码** — [工作区](../../Cargo.toml)、[桌面入口](../../apps/desktop/src/main.rs)、[测试身份服务](../../scripts/check-stack.mjs)
>
> **维护提示** — 工具版本、启动参数、测试配置或验证命令变化时更新
>
> **最后验证** — 2026-12-26（移动端验证入口）

## 一、准备环境

从仓库根运行。使用 rustup 提供的 Rust 1.100.1 和原生工具链。macOS 需要完整 Xcode 与 Metal 编译工具，Windows 需要对应架构的 MSVC、Windows SDK 与 fxc，Ubuntu 依赖见 [Linux 准备脚本](../../packaging/ubuntu.sh)。Web 控制台使用 Node 24 和 npm。桌面不需要 Node。[移动端](../11-hosts/03-mobile/01-overview.md)使用 Node 24 编译随应用打包的界面，按[移动构建](../06-build/00-overview.md)选择 Android 或 Apple 工具链。

```sh
cargo run --locked -p termferry-desktop
```

桌面端使用本地持久存储。需要隔离联调时，请将 `TERMFERRY_HOME` 指向专用目录。此目录独立保存数据库。解锁文件保存在操作系统本地应用数据目录下的 `TermFerry Device Keys`，按资料标识分开。首次连接测试服务器时，先通过受信渠道核对指纹。用完后断开会话、停止转发，关闭窗口。默认本地数据和凭据清理边界见[同步说明](../04-modules/03-sync.md)。

## 二、服务端与控制台

正常自建建议使用[部署说明](../06-build/01-deployment.md)。本地调试时从工作区根构建浏览器资源，API 从磁盘读取静态文件。先按[身份配置](../03-config/01-self-hosting.md)与[网关配置](../03-config/02-gateway.md)设置环境，再分别启动两个进程。

```sh
(cd apps/console && npm ci --ignore-scripts && npm run build)
cargo build --locked -p termferry-server -p termferry-gateway
```

在两个独立进程中分别运行 `target/debug/termferry-server` 与 `target/debug/termferry-gateway`。浏览器访问同源代理入口。仅将 `/terminal` 代理到网关，禁止对外暴露内部授权接口。没有网关专用身份时使用空路由列表。

## 三、集中验证

单元测试无需外部 SSH 账号。使用新建的测试目录及独立主机样本，禁止使用日常数据库跑集成测试。

```sh
python3 scripts/check-docs.py
cargo fmt --all -- --check
cargo test --locked --workspace
(cd apps/console && npm test && npm run build)
```

准备一次性 PostgreSQL 实例，创建独立空库，其名称以 `termferry_test_` 开头。测试用户在该隔离实例内需要建库权限。将 `DATABASE_URL` 指向测试实例，`TF_TEST_DATABASE_URL` 使用 `postgres://`、回环主机与空库名。每次集成运行选择新库。

```sh
cargo test --locked -p termferry-server -p termferry-web -- --ignored
cargo build --locked -p termferry-server
node scripts/check-stack.mjs
```

该脚本只在回环创建一次性 OIDC 签发者，并启动真实 API。测试通过标准 PKCE 和签名登录，验证三台内存客户端的设备审批、加密、冲突、删除、恢复、撤销，以及 Web 登录、CSRF、一次性票据与注销。此测试不会访问真实 Casdoor，不会启动生产网关，也不会替代浏览器终端、真实输入法和真实安装包验收。结束后销毁专用测试实例及其临时存储。
