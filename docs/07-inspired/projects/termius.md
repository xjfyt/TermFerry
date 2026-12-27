# Termius 交互借鉴

> **维护提示** — 对照版本或验收偏差变化时更新
> **最后验证** — 2026-12-27（Android 平板主机编辑区与选项切换）

## 一、观察与取舍

2026-12-22 对照 Termius 10.4.1 macOS 客户端及账户页。沿用高频操作位置、统一搜索、主机侧栏、工作区焦点与 SFTP 双栏，账户设备列表单独保留。授权目标由自建后台打开 Web SSH。参考[公开功能表](https://www.termius.com/pricing)区分个人功能与商业功能。

2026-12-26 在 Android 平板横屏查看导航区域，主机、密钥、片段与设置使用左侧窄栏。对照 [Termius Android](https://termius.com/free-ssh-client-for-android) 与 [iPhone 公开功能](https://termius.com/free-ssh-client-for-iphone)的多会话及辅助键。当时的 TermFerry 移动版使用主机、会话、片段、密钥与设置五项导航。按主机记住的凭据和可复用密钥分别管理。

同日复核 [Android 窗口分级](https://developer.android.com/develop/adaptive-apps/guides/use-window-size-classes)、[WebView 窗口边距](https://developer.android.com/develop/ui/views/layout/webapps/understand-window-insets)和 [Apple 键盘布局](https://developer.apple.com/videos/play/wwdc2023/10281/)。这些资料用于布局与键盘处理，具体断点和验收见[移动端](../../11-hosts/03-mobile/01-overview.md)。

2026-12-27 在 Android 平板复核主机卡片。长按整张卡片或点图标后，图标原位显示勾选，搜索区域显示数量。单选可编辑和创建副本，点第二张卡片后保留批量连接、SFTP、全选、移动和删除等入口。仅查看操作与取消。TermFerry 将四项高频操作放入选择工具栏，移动仅限当前资料库的分组。展开范围与同步保护见[移动端](../../11-hosts/03-mobile/01-overview.md)。

同日在 Android 平板上复核主机编辑。右侧约 405 个逻辑像素显示编辑区，左边主机目录随之缩窄。分组、标签、跳板路径与配色在同一列内逐级切换。资料归属与保存入口保持可见，普通资料和 SSH 选项分段展示。TermFerry 在同一列完成这些选择，窄窗改用独占表单。设备密钥、同步身份、主机指纹和终端配色沿用本项目的凭据和会话流程。未引入参考应用的资源。

## 二、验证边界

仅观察可见操作及快捷键设置。没有读取私有数据库、导出品牌资源或取得可再发布的产品素材。自动化回归与演示采用虚构数据，保留独立命名和原生平台行为。参见[桌面基线](../../11-hosts/01-desktop/01-overview.md)。

---

[文档中心](../../README.md)
