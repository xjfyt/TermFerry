# 构建与打包

> **对应代码** — [GitHub Actions](../../.github/workflows/ci.yml)、[原生打包](../../packaging/desktop.py)、[Windows 预检](../../packaging/windows.ps1)、[安装向导](../../packaging/windows.iss)、[容器检查](../../packaging/services.sh)
>
> **维护提示** — 更换 Rust、运行器、安装包、镜像、签名或 CI 触发方式时更新
>
> **最后验证** — 2026-12-27（0.5.0 全平台 Release 入口与制品校验）

**CURRENT**。TermFerry 提供无发行签名的[版本下载](https://github.com/xjfyt/TermFerry/releases)。工作流只把制品保存在本次运行下，不会自动发布 Release、上传镜像仓库、登录测试机或获取生产凭据。部署步骤见[自建服务与恢复](01-deployment.md)。

## 一、按任务选择入口

在 [TermFerry CI](https://github.com/xjfyt/TermFerry/actions/workflows/ci.yml) 选择目标提交。主线 push 和手动触发并行执行检查、桌面与移动矩阵及服务作业。同一分支重复触发会取消前一次未完成的运行。PR 只运行检查。候选包应核对同一提交的所有作业结果，单个产物存在不能代替整次通过。

| 作业 | 环境 | 输出或验证 |
|---|---|---|
| Checks and PostgreSQL integration | Ubuntu 24.04、Node 24、PostgreSQL 17 | 文档、控制台测试与构建、Rustfmt、Clippy、workspace 测试、数据库测试及[隔离身份联调](../../scripts/check-stack.mjs) |
| Desktop | `macos-15` · `aarch64-apple-darwin` | .app.zip、DMG、Mach-O arm64 与卷校验 |
| Desktop | `windows-11-arm` · `aarch64-pc-windows-msvc` | ARM64 安装程序和 ZIP，主程序 PE Machine `0xAA64` |
| Desktop | `windows-2025` · `x86_64-pc-windows-msvc` | x64 安装程序和 ZIP，主程序 PE Machine `0x8664` |
| Desktop | `ubuntu-24.04` · `x86_64-unknown-linux-gnu` | tar.gz、amd64 DEB、ELF 架构和动态库检查 |
| Mobile · android arm64 · Release | Ubuntu 24.04、JDK 17、Gradle 8.14.3、NDK r27c | 未签名 APK、16 KiB 对齐和资源比对、Release 单测及 Lint |
| Mobile · ios arm64 · Release | macOS 15、Xcode、`aarch64-apple-ios` | 四组原生测试、未签名真机 .app.zip、架构与资源比对 |
| API and gateway | Ubuntu 24.04 · Linux amd64 | 两个 Docker 镜像合并归档，临时 PostgreSQL、静态首页、健康与访问边界检查 |

移动制品名为 `TermFerry-android-arm64-release-unsigned` 和 `TermFerry-ios-arm64-release-unsigned`，附 `build-info.txt` 和 `SHA256SUMS`。解开外层 ZIP 后，在对应目录运行 `shasum -a 256 -c SHA256SUMS`。

桌面包旁有提交、工具链与架构清单及 SHA-256 校验文件，服务包附镜像标签。制品保留 14 天。下载后先解开 GitHub 外层 ZIP，再在解压目录按目标系统校验。macOS 可用 `shasum -a 256 -c *-SHA256SUMS`，Linux 可用 `sha256sum -c *-SHA256SUMS`，Windows 可用 `Get-FileHash -Algorithm SHA256` 比对。摘要只验证文件一致性。

## 二、本地复现

从仓库根目录执行。Rust 版本由 [rust-toolchain.toml](../../rust-toolchain.toml) 固定，GPUI Kit 1.1.0 需要 Rust 1.100 以上。安装依赖前先读 [GPUI Kit 安装要求](https://gpui-kit.com/docs/installation/)。

```bash
rustup toolchain install 1.100.1 --profile minimal --component rustfmt,clippy
python3 scripts/check-docs.py
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets
cargo test --locked --workspace
cargo build --release --locked -p termferry-desktop
python3 packaging/desktop.py
```

桌面制品默认在 `dist/desktop/`。同一提交再次打包可用 `--out dist/repack` 指定新目录。Windows 把 `python3` 换为 `python`，最后一行改用下文的 Windows 打包命令。CLI 仅支持当前系统构建，必须使用对应的本机 Rust 主机工具链。终端、键盘、旧资料迁移和安装升级仍需[真机验收](../05-maintenance/01-acceptance.md)。

- macOS 需要 Xcode 和 Metal 编译工具。若未安装，按 [GPUI macOS 指南](https://gpui.rs/docs/platforms/macos/) 配置。分发签名与公证暂缓。测试包可能被 Gatekeeper 拦截。
- Windows 要求本机架构的 MSVC、Windows SDK 及资源工具。工作流查找 `fxc.exe` 并通过 `GPUI_FXC_PATH` 指定。即使着色器编译工具本身使用兼容模式，目标 Rust 和最终程序也必须是原生架构。详见 [GPUI Windows 指南](https://gpui.rs/docs/platforms/windows/)。
- Linux 依赖见 [Ubuntu 安装列表](../../packaging/ubuntu.sh)与 [GPUI Linux 指南](https://gpui.rs/docs/platforms/linux/)。DEB 以 Ubuntu 24.04 amd64 为基线，其他发行版先核对动态库、Vulkan、输入法和系统密钥服务。
- 服务端数据库测试只连接具有建库权限的隔离测试实例，指定 `DATABASE_URL` 后运行 `cargo test --locked -p termferry-server -p termferry-web -- --ignored`。禁止使用正式数据库。

[桌面浏览器](../../apps/desktop/src/browser/engine.rs)按平台引入 Wry，不打包 Chromium。macOS 使用系统 WebKit，打包时仅为网页内容配置 HTTP 支持，保留证书检查。测试 HTTP 域名请使用带 Info.plist 的应用包。Network.framework 代理符号弱链接，在 macOS 14 起使用。Windows 内嵌显示需要 WebView2 Runtime，安装包不携带该运行时。Linux 使用系统浏览器，无需安装 WebKitGTK。

### 1、Windows 安装与卸载

使用与系统匹配的 `.setup.exe`，先退出正在运行的 TermFerry。安装向导支持简体中文和英文，默认装在当前用户的 `%LOCALAPPDATA%\Programs\TermFerry`，创建开始菜单快捷方式，可勾选桌面快捷方式。后续版本直接运行安装程序覆盖升级。在 Windows「已安装的应用」中卸载时保留本地资料。也可选择 ZIP，解压后直接运行 `TermFerry.exe`。两种方式共用当前账户的资料，请勿同时启动。

本地与 CI 使用以下命令。ARM64 将 `x64` 换为 `arm64`。`--fetch-inno` 会下载并校验 [Inno Setup 7.1.1](https://github.com/jrsoftware/issrc/releases/tag/is-7_1_1) 的 x86 编译器，在临时目录按[便携模式](https://jrsoftware.org/inno-setup/documentation/topic_technotes.htm)运行（编译工具与参数于 2026-12-23 复核）。离线可将该选项替换为 `--iscc <ISCC.exe 路径>`。若该工具已在 `PATH`，可省略这两个选项。Windows 清理打包临时目录时若文件仍被占用，最多重试 6 次，累计等待 7.8 秒。持续占用仍会导致打包失败。可用 `python packaging/test_desktop.py` 复核重试和异常处理。

```powershell
python packaging/desktop.py --arch x64 --fetch-inno
```

安装程序和 ZIP 包含同一份主程序、图标、许可文件及 VC 运行库。脚本通过 `vswhere` 查找目标架构的 `VC\Redist\MSVC\14.*`，逐一核对主程序与 DLL 的 PE 架构。两种架构均包含 `msvcp140.dll` 和 `vcruntime140.dll`，只有 x64 包包含 `vcruntime140_1.dll`。ARM64 运行库目录可能包含供 x64 使用的同名文件。缺少运行库时在 Visual Studio 安装器中补齐对应架构的 MSVC 组件。运行库只部署到应用目录，发布者须随构建工具升级重新打包。发布前按[微软分发说明](https://learn.microsoft.com/en-us/cpp/windows/redistributing-visual-cpp-files/)核对相应版本的许可和文件范围（部署方式于 2026-12-23 复核）。

Windows 作业在临时运行器上依次静默安装、重装和卸载，用 `dumpbin /dependents` 核对安装目录是否包含主程序直接依赖的 VC 运行库，并检查架构对应的文件集合、主程序摘要、开始菜单快捷方式和无关文件保留情况。正式升级仍需在隔离资料上从上一版本复测，确认原有主机、分组与身份可读。

### 2、Android 和 Apple 移动端

从仓库根执行，使用工作区 Rust 和 Node 24。[移动界面](../../apps/mobile/ui/package.json)单独打包到 `apps/mobile/dist`，两个宿主的应用界面只加载本地资源，SSH 网页使用独立的原生视图。移动 Release 作业只安装移动界面依赖，两个前端分别声明 Vite 类型。修改共享图标时，在未安装控制台依赖的干净目录复核移动界面构建。布局测试与真机交互在本机运行。

```sh
cargo test --locked -p termferry-mobile -p termferry-ssh -p termferry-vault
(cd apps/mobile/ui && npm ci --ignore-scripts && npm test && npm run build)
(cd apps/mobile/ui && npx playwright install chromium && npm run test:mobile)
```

`npm run test:mobile` 一次构建后运行布局、凭据、文件、片段、查找、配置迁移、密钥、跳板、恢复、端口转发、目录操作、批量下载、重连、账号同步、同步恢复、主机目录、账号身份、同步登录、设置、终端触摸、会话标签、服务切换、[工具页切换与网页回收](../../apps/mobile/ui/test/workspace-tools.mjs)、[主机手势](../../apps/mobile/ui/test/host-gesture.mjs)、[批量修改](../../apps/mobile/ui/test/host-batch.mjs)、[批量登录](../../apps/mobile/ui/test/host-connections.mjs)、[动效](../../apps/mobile/ui/test/motion.mjs)、[编辑分栏](../../apps/mobile/ui/test/host-panel.mjs)、[主机设置](../../apps/mobile/ui/test/host-options.mjs)和[登录偏好](../../apps/mobile/ui/test/editor-login.mjs)用例。Chromium 下单独检查手势，涉及原生调用的场景使用模拟桥。通过 `cargo test --locked -p termferry-mobile --test tunnels` 检查本地、远程、SOCKS5 和网页转发。Unix 上的[网页证书测试](../../apps/mobile/core/src/browser/tests.rs)调用 `openssl` 临时创建测试证书。[同步回环](../../apps/mobile/core/tests/sync_roundtrip.rs)使用真实 Rust 客户端和临时 HTTP、SSH 服务，模拟身份提供方与密文日志。完整服务端与 PostgreSQL 验证另用 `scripts/check-stack.mjs`。下列原生单测分别使用 JVM 和 macOS 上的隔离存储替身，系统密钥管理功能仍需在目标设备上验收。

移动包内置[终端色表](../../apps/mobile/ui/src/terminal-palettes.json)。调整[共享预设](../../crates/model/src/presets.rs)后运行 `UPDATE_TERMINAL_PALETTES=1 cargo test --locked -p termferry-mobile --test terminal_palettes` 更新并审查差异。常规测试只比较预设和快照。重新构建移动界面后再分别打包。

[Android 脚本](../../apps/mobile/android/build.sh)支持 macOS 和 Linux 构建主机。准备 JDK 17、Gradle 8.14.3、Android SDK Platform 35、Build Tools 35.0.0、Platform Tools 和 NDK r27c。配置 `JAVA_HOME`、`ANDROID_HOME`，可用 `ANDROID_NDK_HOME` 指定 NDK 目录，`GRADLE` 指定 Gradle 可执行文件。已装好依赖时可以加 `--offline`。安装前确认选择的是测试设备。

```sh
rustup target add aarch64-linux-android
apps/mobile/android/build.sh
gradle -p apps/mobile/android :app:testDebugUnitTest :app:lintDebug
adb install -r -t apps/mobile/android/app/build/outputs/apk/debug/app-debug.apk
adb shell am start -n io.termferry.mobile/.MainActivity
```

上述调试 APK 只含 arm64-v8a 和优化后的 Rust 库，使用本地调试签名，默认关闭调试器。仅在隔离夹具下使用 `TF_WEBVIEW_DEBUG=1` 重新构建开启检查器。此时使用独立包名 `io.termferry.mobile.verification`，启动组件为 `io.termferry.mobile.verification/io.termferry.mobile.MainActivity`，与常规应用的本机资料分开。脚本校验 16 KiB 对齐，发行签名、商店上传、其他 ABI 和旧系统另验。

[Apple 脚本](../../apps/mobile/ios/build.sh)在 Apple Silicon 和完整 Xcode 环境生成本机模拟器包及未签名真机包。两次构建均静态链接 Rust，默认 Debug 配置。先用脚本准备库、图标和界面，再在 [Xcode 工程](../../apps/mobile/ios/TermFerry.xcodeproj/project.pbxproj)中选择设备和签名团队进行真机安装。

```sh
rustup target add aarch64-apple-ios-sim aarch64-apple-ios
apps/mobile/ios/test.sh
apps/mobile/ios/build.sh simulator
apps/mobile/ios/build.sh device
```

制品位于 `apps/mobile/ios/.build/Build/Products/Debug-iphonesimulator/TermFerry.app` 和 `Debug-iphoneos/TermFerry.app`。两个平台脚本均可设置 `TF_SKIP_UI=1` 复用已经验证的界面构建。参见[移动操作](../11-hosts/03-mobile/01-overview.md)和[回归矩阵](../05-maintenance/01-acceptance.md)。

移动端 Release 与调试构建分别输出。版本来自 Cargo 工作区，构建号按主版本乘 1000000、次版本乘 1000 再加修订号计算。0.5.0 对应 5000。准备上述工具链与界面后，在对应的构建主机运行下列命令。

```sh
apps/mobile/android/build.sh --release --skip-ui
gradle -p apps/mobile/android :app:testReleaseUnitTest :app:lintRelease
TF_SKIP_UI=1 apps/mobile/ios/build.sh device --release
```

Android 输出到 `dist/mobile/android/`，由[校验脚本](../../apps/mobile/android/verify-unsigned.sh)检查包名、架构、调试标志、对齐、原生库及未签名状态。iOS 输出到 `dist/mobile/ios/`，Xcode 使用 Release 配置与 Rust 优化静态库，校验真机 SDK、arm64、版本号、未签名状态及 ZIP 完整性。两个移动作业都校验包内界面文件。未签名的 APK 和 .app.zip 用于交付后续签名，不能直接安装或覆盖调试版。CI 不接收发行密钥。

## 三、打包与发布边界

桌面品牌图标使用 [Orbit 矢量源](../../assets/TermFerry.svg)。深蓝底板延伸至画布四边，仅圆角区域透明。macOS 和 Linux 从 [1024 像素 PNG](../../assets/TermFerry.png) 取图，Windows 资源与压缩包使用 [多尺寸 ICO](../../assets/TermFerry.ico)。修改时从同一矢量源导出 PNG 和 ICO。ICO 包含 16、20、24、28、32、36、40、48、60、64、72、80、96、128、256 像素的 32 位图层。检查小尺寸时，确认中央横纵两线没有透明留边，环形开口与圆点仍可辨认。Windows 需重新构建并运行新版应用，核对任务栏、开始菜单与安装向导。

工作流使用 [GitHub 托管运行器](https://docs.github.com/en/actions/reference/runners/github-hosted-runners)和固定提交的外部 Action，默认只有仓库读取权限。源文件与依赖锁随提交保存，运行器与基础镜像标签可能滚动更新。硬件加速、输入法、签名和两周日用观察未由 CI 自动证明。正式分发前需要额外审核发行证书、公证、第三方许可、凭据恢复和实际升级结果。

发布时，维护者从同一提交的成功运行下载桌面与服务制品，按各目录的 SHA256SUMS 校验，核对桌面清单和服务标签中的提交。桌面文件名保留版本、平台和架构，服务归档与标签保留提交前八位以便载入镜像。合并四份桌面清单为 `build-info.json`，按最终文件名生成覆盖其余全部附件的 `SHA256SUMS`。为该提交创建版本草稿，逐项核对附件名称、大小与摘要后公开，复核版本标签与公开附件。构建通过不代表完成各平台真机验收。

---

[文档中心](../README.md)
