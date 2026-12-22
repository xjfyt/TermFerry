# GitHub Actions 构建与打包计划

> **维护提示** — 工具链、runner、签名、架构或发布渠道变化时更新
> **最后验证** — 2026-12-22（规划与来源复核，未运行产品）

> **对应代码** — 当前无清单、工作流、安装包或制品。以下任务在开始开发后落地。

**CURRENT · 构建目标**。本地负责反馈快的专项测试，官方候选包由 GitHub Actions 从同一提交构建。不能仅凭依赖解析或 debug 检查标记某平台可用。

## 一、平台矩阵

候选锁定 Rust 1.100.1，GPUI Kit 1.1.0，默认 GPUI 0.3.0。按 [Kit 安装要求](https://gpui-kit.com/docs/installation/) 核对 Rust 1.100 以上。以 [GitHub 标准运行器表](https://docs.github.com/en/actions/reference/runners/github-hosted-runners) 为准，记录实际镜像版本与编译器主机。

| runner | 目标 | 发布工具预检 | 首轮制品 → 正式候选 |
|---|---|---|---|
| `macos-15` | `aarch64-apple-darwin` | 完整 Xcode、Metal、metallib、SDK、bundle 图标与元数据 | .app.zip → 已签名公证 DMG |
| `windows-11-arm` | `aarch64-pc-windows-msvc` | 原生 Rust、ARM64 MSVC 库、SDK、fxc、rc | ARM64 ZIP → ARM64 MSIX |
| `windows-2025` | `x86_64-pc-windows-msvc` | x64 工具链与独立缓存，同样校验 SDK | x64 ZIP → x64 MSIX |
| `ubuntu-24.04` | `x86_64-unknown-linux-gnu` | X11、Wayland、Fontconfig、xkbcommon、Vulkan、字体 | tar.gz → .deb |
| `ubuntu-24.04` | Linux amd64 服务 | 锁定前端环境、资源与 PostgreSQL 临时服务 | 控制台随 API 打包，API 和网关分别生成 OCI 镜像 |

Windows 必跑 release 链接。[GPUI Windows 指南](https://gpui.rs/docs/platforms/windows/)说明默认调试构建跳过 fxc。记录 SDK 搜索结果，必要时指定 `GPUI_FXC_PATH`，资源编译使用可验证的工具和图标路径。ARM64 缺失工具时可试 `windows-11-vs2026-arm` 并记录新镜像，不能换成 x64 后标成已验证。核对 [macOS](https://gpui.rs/docs/platforms/macos/) 与 [Linux](https://gpui.rs/docs/platforms/linux/) 依赖。Linux 最低兼容版本由实际包测试决定。

## 二、作业图与权限

三组工作流具备不同的触发与凭据边界。第一阶段只实现检查与无签名打包。

1. **检查**。PR 和主线跑文档、格式、Clippy、单元测试、语言键集合、协议样本、数据库迁移和隔离 SSH 夹具。外部 PR 只读、无部署凭据。文档变更可只运行文档检查。严禁从公开 CI 登录私人测试机。
2. **候选包**。主线有实现变更或手动触发时先确认检查成功，再运行四个独立 release 作业和服务作业。缓存键含目标、工具链、profile 与锁文件。并行任务保留各自失败证据。按同一 SHA 汇总，缺任一要求的目标均不得晋级。
3. **发布**。受保护版本标签与批准环境才可获取签名及上传权限。核验标签、来源提交、版本与依赖锁。复用已审核的不可变产物，验签后生成 SHA-256、制品清单、来源证明和依赖清单。先创建草稿，完成安装回归再发布。镜像以 digest 固定，路径遵循 OCI 小写规则。
4. 工作流默认 `contents: read`，只对发布作业按需授予写入。外部 Action 固定完整提交。不在带凭据的事件中执行不受信任代码。日志屏蔽敏感内容。参考 [Actions 安全指南](https://docs.github.com/en/actions/security-for-github-actions/security-guides/security-hardening-for-github-actions)。

## 三、解包才算构建验证

文件名含 TermFerry、版本、系统、架构和提交短号。每端对最终包解包，核对可执行架构、资源、语言文件、动态依赖、版本、启动和退出。原始目录能运行不代表归档正确。

- macOS 校验 Mach-O arm64、最低系统版本、bundle 及 entitlements。Developer ID、Hardened Runtime、签名、[公证](https://developer.apple.com/documentation/security/notarizing-macos-software-before-distribution/)与 stapling 完成后再验证下载启动。
- Windows 核对 PE Machine ARM64 `0xAA64` 与 x64 `0x8664`，同包 DLL 逐一验证。用 [MakeAppx](https://learn.microsoft.com/en-us/windows/msix/package/create-app-package-with-makeappx-tool) 分架构打包，验证清单、升级、卸载和回环回调。用 [SignTool](https://learn.microsoft.com/en-us/windows/win32/seccrypto/signtool) 签名、时间戳和验签。未配置证书仅保留测试包。
- Linux 在干净系统装包，核对 ELF、动态库、桌面入口、中文字体和密钥服务。Wayland/X11 分开测试。服务端在临时网络启动，验证迁移、健康、静态资源、WSS 和进程关闭，镜像不内置实例配置。
- 托管 CI 无法证明真实 IME、GPU 和多屏体验。发布前用相同制品做真机回归，保留结果、版本和脱敏证据。签名失败或回归失败保留上一可用版本，不上传正式包。

---

[文档中心](../README.md)
