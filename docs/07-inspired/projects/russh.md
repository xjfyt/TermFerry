# russh 会话与传输借鉴

> **维护提示** — SSH 栈、通道管理和测试策略变化时更新
> **最后验证** — 2026-12-22（规划与来源复核，未运行产品）

## 一、适用版本

选型参考 [russh](https://docs.rs/russh/0.66.2/russh/client/struct.Handle.html) 0.66.2、[russh-sftp](https://docs.rs/russh-sftp/4.0.0/russh_sftp/client/struct.SftpSession.html) 4.0.0、[alacritty_terminal](https://docs.rs/alacritty_terminal/0.26.0/alacritty_terminal/) 0.26.0。旧版 SSH 0.61 系列配合 SFTP 2 的通道策略可以借鉴，调用签名、默认算法和错误行为要重新验证。

## 二、改造与验证

每个视图先订阅再开 PTY，字节流与控制事件分开。独立 SFTP 通道使用分块读写，终端退出和文件取消均显式回收。改进点为有界背压、重连代次、指纹首次确认和临时文件提交。Web 的 xterm.js 生命周期不能代替桌面原生渲染与 IME 测试。参见[会话设计](../../04-modules/02-terminal.md)。

---

[文档中心](../../README.md)
