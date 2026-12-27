# TermFerry

> **维护提示** — 更新入口、平台、分发方式或验证状态时同步本页
> **最后验证** — 2026-12-27（0.5.0 跨平台 Release 构建入口，实际验证范围见台账）

<img src="assets/TermFerry.png" alt="TermFerry" width="104">

TermFerry 是一款基于 Rust 的 SSH 与 SFTP 客户端，支持桌面、手机和平板。主机配置可以保存在本机，也能通过自建服务在多台电脑间同步。没有安装客户端时，可以用浏览器访问事先授权的主机。

Native SSH and SFTP with self-hosted sync, device approval and browser SSH. Built with Rust, GPUI and GPUI Kit. The desktop runs independently of the server. Use the [build instructions](docs/02-getting-started/02-run.md) or [GitHub Actions](https://github.com/xjfyt/TermFerry/actions/workflows/ci.yml) for unsigned desktop and mobile Release builds.

**[下载最新版 TermFerry](https://github.com/xjfyt/TermFerry/releases/latest) · MIT**。桌面包未做发行签名或公证。首轮只使用测试主机和独立凭据。还没有经过独立安全评审、四平台真机验收或长期数据恢复验证。发布状态见[迭代台账](docs/08-progress/04-iteration-ledger.md)。

## 一、先在本机试用

Windows 开发构建提供当前用户[安装程序与 ZIP](docs/06-build/00-overview.md)。使用源码时，完成 [Rust 与平台工具准备](docs/02-getting-started/02-run.md)后，在仓库根目录启动。新资料默认使用设备解锁文件，升级旧资料时可能需要一次系统授权。

```sh
cargo run --locked -p termferry-desktop
```

本机资料自动解锁。请分开保管数据库与设备解锁文件，详见[本机资料与同步](docs/04-modules/03-sync.md)。支持中文、英语、主机与分组、身份、标签和分屏、本地终端、文件传输、命令片段、SSH Config 导入及转发。

在「连接管理 → [浏览器](docs/11-hosts/01-desktop/01-overview.md)」选择 SSH 主机，输入 `8080` 即可预览该主机上的服务，无需额外开放公网端口。macOS 14 及以上和装有 WebView2 的 Windows 还可通过该主机访问内网与公网网站。旧版 macOS 和 Linux 仅支持固定转发。

在「连接管理 → 仪表盘」逐台、按组或按搜索结果批量开启 Linux 资源监控。竖版主机卡片展示 CPU、内存、磁盘、网络和可用的 GPU。可在详情中查看进程。

SFTP 左右栏均可选择本地目录或远端主机，支持两台主机间复制、拖入与拖出文件、调整栏宽。首次连接在文件页直接核对指纹。各平台的拖放差异见[文件传输](docs/04-modules/05-files.md)。见[桌面操作](docs/11-hosts/01-desktop/01-overview.md)。

支持主窗口内的[设置页](docs/11-hosts/01-desktop/02-settings.md)、系统图标识别、单层跳板机和主机专属主题。默认深色，终端采用 Homebrew 和 [Adobe Source Code Pro](https://github.com/adobe-fonts/source-code-pro) 20 号字体。字体按 [SIL OFL](assets/LICENSE-SourceCodePro) 分发。已保存的外观可在「外观与语言」恢复默认。

### 1、手机和平板

[Android、iPhone 和 iPad 开发预览](docs/11-hosts/03-mobile/01-overview.md)复用 Rust SSH 核心。主机页沿用桌面分组与系统图标，支持卡片、列表、全局搜索和标签筛选。点主机名称连接，点图标或长按卡片进入选择。新建或编辑主机时，平板右侧显示编辑区，手机和窄窗使用全屏表单。可选分组、标签、系统图标、登录身份、跳板和终端配色。选择一台可编辑，选择多台可批量连接、打开 SFTP、移动分组、复制地址、导出配置或删除。「连接管理」、SFTP 和带服务器图标的终端标签在顶部，手机可左右滑动切换。终端默认使用桌面的 Homebrew 配色，支持主机专属主题、触摸辅助键、单层跳板、交互认证、本地与远程端口转发、动态 SOCKS5、经 SSH 访问同源网页、命令片段、SFTP 文件管理、双向传输和批量下载。

在「设置 → 账号与同步」核对或修改与桌面端相同的默认服务地址。通过系统浏览器登录并取得授权后，可同步主机、分组、单行片段、身份和直连主机指纹。点按已有可信指纹和可用关联身份的直连主机即可登录。单选后可通过「更多操作 → 选择登录方式」更换身份。已有本机主机和片段需手动选择后复制到账号。设备上生成或导入的密钥保留在本机。见[本地构建](docs/06-build/00-overview.md)。[构建工作流](https://github.com/xjfyt/TermFerry/actions/workflows/ci.yml)生成 Android arm64 未签名 APK 与 iOS arm64 未签名应用归档。两者需要后续签名才能安装，均未上架商店。

## 二、从另一台电脑连接

[自建服务](docs/06-build/01-deployment.md)使用 PostgreSQL、Casdoor、Rust API 与独立网关。仅使用桌面直连时无需部署。服务端可选托管模式。启用后，受信桌面会自动向该服务委托记录解密能力，新设备登录后默认能取得已同步的主机和凭据。可在网页「登录设备」改为逐台批准。未启用时，在已信任的设备上核对新电脑配对码并批准。请独立保存恢复码。

- 桌面端接入[加密同步](docs/04-modules/03-sync.md)，本地路径、会话进程和实时终端内容不会迁移。
- [浏览器 SSH](docs/04-modules/04-web-ssh.md)在托管模式下默认列出全部同步主机，可以单独关闭。非托管模式需要单独发布目标并配置网关身份。网关能够接触会话明文。不要把个人默认私钥复制到网关。
- 请勿将真实地址、密钥、环境配置、终端历史、恢复码或未脱敏截图上传到公开仓库。

## 三、项目入口

[文档中心](docs/README.md) · [实施计划](docs/09-archive/plans/2026-12-22-first-release.md) · [构建矩阵](docs/06-build/00-overview.md) · [验收清单](docs/05-maintenance/01-acceptance.md) · [MIT 许可证](LICENSE)
