# 设备、同步与会话接口

> **对应代码** — [API 路由](../../apps/server/src/main.rs)、[设备](../../apps/server/src/devices.rs)、[同步](../../apps/server/src/sync.rs)、[网关授权](../../crates/web/src/api.rs)
>
> **维护提示** — 路由、字段、权限、错误和兼容规则变化时更新
> **最后验证** — 2026-12-27（TF-69 主机选项、账号编辑与按需读取备注代码核对）

**CURRENT**。下表使用绝对路由。身份来自服务端验证的会话。所有设备、库与操作 ID 使用 UUID，记录 ID 使用不透明字符串。请求的 JSON 体上限为 1 MiB。

## 一、认证与设备

Web 使用 HttpOnly、SameSite=Lax 的 `tf_session` Cookie，HTTPS 时设置 Secure。写入时传同源 Origin 及由 `GET /v1/me` 取得的 `X-CSRF-Token`。桌面使用 Authorization Bearer。两类凭据不可互换。

| 操作 | 访问条件 | 行为与约束 |
|---|---|---|
| `GET /healthz` | 无 | PostgreSQL 探活 |
| `GET /v1/auth/login`、`GET /v1/auth/callback` | 浏览器 | Casdoor 登录，回调成功后转向根页面 |
| `POST /v1/auth/desktop/start` | 无 | 输入 redirect_uri、challenge，返回 url 和 state |
| `POST /v1/auth/desktop/finish` | 一次性登录 | 输入 state、code、verifier，返回 token、subject |
| `GET /v1/me`、`POST /v1/logout` | 已登录 | 查询 subject、kind、csrf、device_id，或销毁本次会话 |
| `POST /v1/devices` | 桌面 SSO | 绑定本会话。首台仅可在空库显式初始化。重登检查原设备公钥及设备秘密 |
| `GET /v1/devices/me` | 已绑定桌面 | 查询本人设备状态及专属密钥信封 |
| `GET /v1/devices` | 本人 Web 或可信桌面 | 设备 ID、名称、平台、架构、版本、状态、活跃与同步时间（Unix 秒）。`managed_ready` 为真时 `auto_enroll` 表示自动授权设置。`request_active` 表示待批申请有效，`authorized` 表示已获限时重新登录许可。桌面读取可选的 `platform`、`arch`、`version` 和 `last_active`，缺少时省略对应说明或用横线代替时间。列表不含密钥信封 |
| `PATCH /v1/devices/{id}` | 同上 | name 为非空无控制字符文本，最长 192 字节 |
| `POST /v1/devices/managed` | 持有主密钥的可信桌面 | 输入 `envelope`，首次委托记录子密钥。重复提交返回 409 |
| `POST /v1/devices/enrollment` | 已完成委托的本人 Web | 输入布尔值 `auto_enroll`，修改新设备自动授权，成功返回 204 |
| `POST /v1/devices/{id}/authorize` | 已关闭自动授权的托管账户 Web | 输入 `pairing_code` 核对 15 分钟内的待批申请。成功返回 204，允许该设备在随后 15 分钟内重新登录。配对码错误返回 400，状态不符返回 409 |
| `POST /v1/devices/{id}/approve` | 可信桌面 | 输入 public_key、envelope，检查未过期的待批申请与已登记公钥 |
| `POST /v1/devices/{id}/recover` | 当前待批桌面 | 输入 proof、envelope。proof 为恢复材料派生的独立证明，禁止提交明文主密钥 |
| `POST /v1/devices/{id}/revoke` | 本人 Web 或可信桌面 | 立即撤销该设备的桌面会话并移除设备密钥信封 |

设备注册提交 id、name、platform、arch、version、public_key 和 device_secret。公钥和独立设备秘密均为 32 字节，使用 URL 安全 Base64 无填充编码。初始化另需 recovery_hash 和 envelope。成功后返回 vault_id、epoch 和设备状态 pending 或 trusted。已撤销设备不能重新注册。托管授权需要 `managed_v1=true` 和 5 分钟内完成登录的未绑定桌面会话，成功后发放 `delegated_envelope` 并撤销旧待批会话。非托管账户保留可信桌面审批或恢复流程。

## 二、变更协议

以下操作仅允许本库可信桌面。写入成功以数据库事务提交为准。服务端通过库行锁串行化变更与撤销。

| 操作 | 参数 | 返回 |
|---|---|---|
| `POST /v1/vaults/{id}/changes` | operation_id、record_id、base_revision、schema_version、key_version、ciphertext、deleted、epoch | revision |
| `GET /v1/vaults/{id}/changes` | epoch 必填，after 默认为零，until 为固定高水位 | 按 revision 递增的变更页 |
| `GET /v1/vaults/{id}/snapshot` | after、until 和 epoch 均可选 | 截至高水位每记录仅最新一条，含删除标记 |

记录 ID 长度 1 至 128 字节，仅 ASCII 字母、数字、短横线和下划线。ciphertext 最多 786432 字节。创建从基础版本零开始，更新使用该记录上次 revision。幂等键为库、设备和 operation_id。重复相同载荷返回原回执，载荷变化拒绝。删除时在同一事务中撤销对应 Web 目标。当前追加保留记录，尚无自动日志压缩。

[本地偏好](../../crates/model/src/lib.rs)的布尔字段 `confirm_close` 缺省为 `false`。旧资料自动补默认值，沿用设备本地存储，不进入同步接口或网页授权。设备偏好 `desktop.card_order` 首行记录 `manual` 或 `auto`，其余各行按顺序保存分组及主机 ID。缺省沿用原排序，不修改同步记录。

加密记录版本仍为 1。主机数据新增可选字符串 `detected_os`，缺省兼容旧记录，空字符串表示已清除识别结果。非空的 `os_icon` 始终优先。桌面端按[同步规则](../04-modules/03-sync.md)合并指纹和图标，沿用原有 HTTP 接口。

每页最多 32 条，返回 epoch、changes、next、high_water、has_more。下一页传 after=next、until=high_water。应用页面后才推进本地游标。世代变化或游标超过现有版本时重新获取快照，保留未完成的写入。

## 三、浏览器 SSH

公开 Web 目标与加密变更数据独立。仅提交允许连接的目标信息与网关身份别名。不得上传桌面私钥。

| 操作 | 访问条件 | 行为 |
|---|---|---|
| `POST /v1/web-targets` | 可信桌面 | 创建或替换显式发布记录 |
| `GET /v1/web-targets` | 本人 Web 或可信桌面 | 列出可访问主机及其分组、标签、图标、终端外观和配色 |
| `POST /v1/web-appearance` | 托管账户可信桌面 | 提交可选 `terminal`（主题、字体名、9 至 36 号字号、粗体亮色）并合并 `icons` 主机图标映射。成功返回 204 |
| `DELETE /v1/web-targets/{id}` | 同上 | 撤销发布 |
| `POST /v1/web-targets/{id}/tickets` | 浏览器 | 签发一次性短期票据 |
| `GET /v1/web-events` | 本人 Web 或可信桌面 | 最近 200 条连接事件 |
| `WSS /terminal` | 同源浏览器与票据 | 首帧 ticket、cols 和 rows。终端数据走二进制帧，尺寸与退出走 JSON 控制帧 |

## 四、失败语义与回归

401 重新登录，403 拒绝访问或需要设备批准，409 表示冲突，410 重新取快照，429 按退避重试。连接中断和服务异常沿用原 operation_id，禁止自动重放终端输入。代理和提取器可能返回非 JSON 错误，客户端以状态码为先。

服务层测试位于[测试文件](../../apps/server/src/tests.rs)。单元测试支持本地执行，数据库测试只在具备 CREATEDB 的隔离测试实例运行 `cargo test -p termferry-server -- --ignored`。不允许指向真实业务库。

侧栏和命令面板直接进入浏览器。桌面表单事件 `Event::Browser(rule_id)` 只携带本地转发规则 ID 供预填。浏览器发起连接时以 `Placement::Browser` 关联标签、目标和外部打开选项。收藏保存在本机偏好中，不写入转发配置。

桌面浏览器的 `Link::open` 从现有 SSH 会话申请临时本地或动态转发。输入为目的 URL 和是否交给系统浏览器，输出为页面地址与隧道租约。只在桌面端使用，不创建转发记录，不新增网关接口。动态转发通过 `route::permits` 检查每次导航，允许更换域名并保留真实页面地址。固定转发仍按同源映射还原地址。网页状态通过 `PageUpdate` 通知桌面端。

桌面转发规则保留 `host_id`，主机筛选词只在本机编辑时使用。转发状态由桌面 SSH 会话提供，未添加服务端启动接口。

## 五、移动端本地桥接

[Android JNI](../../apps/mobile/android/app/src/main/java/io/termferry/mobile/Bridge.java) 与 [Apple C ABI](../../apps/mobile/ios/Bridge.swift) 只向内置页面提供 JSON 请求。[移动核心](../../apps/mobile/core/src/bridge.rs)复用 SSH 模块，没有新增 HTTP 路由。成功返回 `ok=true`，失败返回 `ok=false` 和分类字段 `error`。C 调用方对每个 `tf_request` 返回值调用一次 `tf_free`。

| 操作 | 约定 |
|---|---|
| `load`、`save` | 原生层处理。UTF-8 的 `value` 上限 1 MiB，首次读取为空。版本 1 的字段为 `hosts`、`pins`、`snippets`、`resume`、`font` 和 `language`。可选的 `accountView=true` 表示重开时检查账号库，不得把账号记录写入该文件。可选的 `hostView` 仅保存本机视图 `list` 和排序 `sort`（`asc`、`desc` 或 `recent`）。旧资料缺少片段或恢复列表时按空数组读取。每个片段含 `id`、`name` 与最多 4096 个 UTF-16 单元的单行 `command` |
| `vaultInfo`、`vaultSave`、`vaultDelete` | 原生凭据索引用 `slot`，值为主机 ID 的 32 个小写十六进制字符。查询仅返回 `kind` 为 `password`、`key` 或空。确认登录成功且勾选保存后才提交目标、指纹和认证字段。删除可重复执行 |
| `connectSaved` | 提交 `slot`、会话 ID、行列和目标，不提交认证字段。原生核对 `host`、`port`、`username` 和 `fingerprint`，在本机补全 `connect`，Rust 在认证前核验服务端密钥 |
| `identityList`、`identityCreate`、`identityDelete` | 使用独立的 `keyId`，格式与 `slot` 相同。创建时提交 `name` 与可选的 `privateKey`、`passphrase`，省略私钥时生成 Ed25519。列表 `identities` 只返回标识、名称、`publicKey` 和 `fingerprint` |
| `connectIdentity` | 提交 `keyId`、会话 ID、行列、目标及已核对的指纹。原生层取出密钥并补全 `connect`，不修改按主机保存的凭据 |
| `selectionHaptic` | 仅原生层处理内置页面的 `{"op":"selectionHaptic"}`。多余字段返回 `error="invalid"`。`ok=true` 仅表示已接受请求，设备可能没有触觉反馈 |
| `probe` | 每次使用新字符串 `id`，发送 `host` 和 `port`。在 `poll` 收到 `fingerprint` 或 `closed` 后终止本次探测 |
| `connect` | 独立 `id`，目标、`username`、核对后的 `fingerprint`、`cols`、`rows` 和当次 `password` 或 `privateKey` 与可选 `passphrase`。也可单独提交 `interactive=true` 进行键盘交互认证。仅在 `ready` 后传输终端输入 |
| `answer` | `challenge` 事件含会话 ID、单次随机标识 `challenge`、`name`、`instructions` 与 `prompts[{text,echo}]`。回复携带同一 ID、标识及等长 `answers` 数组。过期回答无效，关闭会话取消认证 |
| `forward`、`unforward` | 传会话 `id` 和 32 个小写十六进制字符的规则标识 `rule`。启动另传监听端口 `localPort`、可选 `kind`，固定目标另带 `host`、`port`。在 `poll` 收取 `forwarded`、`unforwarded` 或 `forwardError` |
| `browse`、`closeBrowser` | 仅原生层处理。传同一临时转发的 `id` 与 `rule`，打开另传已分配的监听端口 `port`、路径 `path` 和语言标记 `zh`，拒绝旧字段 `https`。关闭网页后由原生层通知内置页面回收转发 |
| `input`、`resize` | 关联会话 ID。输入 `data` 为标准 Base64，解码后每次最多 8192 字节。调整只保留最新行列数 |
| `list`、`preview` | 每次另带 `token`，目录起点默认为 `.`，也可使用本机主机的远端绝对路径。响应 `directory`、`preview` 或 `fileError`。同一会话同时处理一个浏览请求，15 秒超时，忽略过期结果 |
| `manage` | 会话 ID、`token`、绝对 `path`、`kind` 和 `action`。新建用 `mkdir` 与 `dir`。同目录 `rename` 另带单一名称 `name`。非递归 `remove` 仅允许普通文件或空目录。结果为 `managed` 或 `fileError` |
| `pickUpload`、`exportDownload`、`discardFile` | 原生层以 32 个小写十六进制字符的 `token` 关联唯一的暂存文件。上传选择和下载另存通过 `termferryFileResult({token,ok,name?,size?,error?})` 异步应答。导出要带 `name`，仅在下载完成后允许。释放时按标识清理 |
| `upload`、`download`、`cancel` | 传入会话 `id`、`token`，前两者另带远端绝对路径 `path`。宿主拒绝页面提供的 `local`，自行传入私有文件路径。上限 128 MiB。Rust 回报 `progress`、`transferred` 的 `bytes`、`total` 或 `fileError.reason`。取消以最终事件为准 |
| `poll`、`close`、`reset` | `events` 按会话 ID 分发，`output.data` 保留原始字节的 Base64。终止时 `closed.reason` 区分正常结束、认证、密钥变化和网络等。关闭单页取消对应任务，页面重载和销毁清理 SSH 任务。账号任务使用独立的 `sync` 操作取消 |

可选的[本机终端偏好](../../apps/mobile/ui/src/terminal-options.ts)存于 `terminalPrefs`。配色 `theme` 可取 `default`（桌面默认 Homebrew）、`desk-<id>`（[其他桌面预设](../../apps/mobile/ui/src/terminal-palettes.json)）或移动配色 `ocean`、`black`、`dusk`、`paper`。未知值回退到默认。光标 `cursor` 取 `block`、`bar`、`underline`，`blink` 为布尔值，回滚行数 `scrollback` 取 1000、3000、5000 或 10000。辅助栏优先键组 `toolbar` 取 `standard`、`shell`、`navigation` 或 `function`。缺省值依次为 `default`、`block`、`true`、3000、`standard`。不写入账号的 `save.data`。

[主机](../../apps/mobile/ui/src/model.ts)保留布尔字段 `favorite` 以兼容旧资料。新建时写 `false`，编辑时保留原值，不参与筛选和排序。主机可带 `jumpId`，引用已保存的直连主机。跳板目标的信任键使用 `via/<jumpId>/<endpoint>`，直连键保持原格式。恢复列表 `resume` 最多 8 个已保存的主机 ID，仅用于显示重新登录入口。

本机版本 1 的主机增加可选 `options`，旧资料缺省时沿用原行为。允许 `osIcon`、`theme`、`tags`、`note`、`backspace` 和以下三个设备专用字段。图标和主题用桌面原始标识，退格键可选 `bs` 或 `del`。空选项在保存时省略。[复制到账号](../../apps/mobile/ui/src/sync-plan.ts)只带基本连接资料、分组和必要跳板，不传 `options`。账号的 `save.data.hosts` 也不接受该对象。

| 本机字段 | 约束与行为 |
|---|---|
| `auth` | `password`、`interactive` 或 `key`，缺省自动选择。仅预选登录方式，不触发认证 |
| `keyId` | 仅用于 `auth="key"`，32 个小写十六进制字符。保存设备密钥引用，密码、私钥和口令不进入主机资料 |
| `sftpPath` | 首次列目录用的远端绝对路径，最多 4096 个 UTF-8 字节。新会话的目标、用户名和跳板须与本机记录匹配。同一会话此后复用最近成功返回的目录 |

[主机选择](../../apps/mobile/ui/src/host-selection.ts)在有效长按时请求一次触觉反馈。点图标和按键选择不发送请求。原生层仅在前台内置页可见、未被浏览器等界面遮挡时尝试反馈。[Android](../../apps/mobile/android/app/src/main/java/io/termferry/mobile/MainActivity.java)要求当前触摸仍有效，同一次按压的系统和页面 `LONG_PRESS` 反馈合并。iOS 核对内置主框架与活动窗口，使用 `UISelectionFeedbackGenerator`。该操作不进入 Rust，不传主机标识，不接受时长、强度等参数。反馈失败不影响选择。

[批量编辑](../../apps/mobile/ui/src/host-batch.ts)仅处理当前范围内可编辑的主机。同步刷新后按标识核对已选主机的名称、连接目标、用户名、跳板、分组、身份引用和受信指纹。记录消失或上述信息变化时清空选择并提示重选。移动、创建副本和删除在提交时复核资料库、当前资料及账号版本，[本机资料](../../apps/mobile/ui/src/store.ts)通过 `save` 写入，账号资料通过 `sync` 提交 `action="save"` 和 `generation`。

删除主机时一并清理对应的 `resume` 和以已删主机为跳板的本机信任记录。本机资料先逐项执行 `vaultDelete`，再保存资料文件。两者无法共用事务，保存失败时主机仍在，部分登录凭据可能需要重新输入。

[批量连接和 SFTP](../../apps/mobile/ui/src/host-connections.ts)由页面顺序调度既有[会话](../../apps/mobile/ui/src/sessions.ts)接口。启动前核算 8 个标签的容量，计入需要新开的跳板。逐台复核目标、跳板、关联身份及指纹，沿用单台的认证和信任流程。取消、失败、资料失效、离开当前会话或切到后台后停止发起后续登录，保留已建立的会话。无需新增批量桥接操作或 HTTP 路由。

`probe`、`connect`、`connectSaved` 和 `connectIdentity` 可带 `via`，其值为在线直连会话的 ID。显式空值、未知会话和嵌套跳板均拒绝。认证总时限 120 秒，每轮最多 32 个问题，回答单条不超过 16 KiB、合计不超过 64 KiB。

[原生密钥入口](../../apps/mobile/core/src/identity.rs)仅供 JNI 和 Swift 调用。C 调用方对 `tf_identity` 的结果也须调用一次 `tf_free`。生成与导入结果含私钥，禁止转发给页面。可复用密钥与主机登录资料分区保存。[登录页](../../apps/mobile/ui/src/credentials.ts)仅在本机记录、端点、用户名、跳板和已保存指纹匹配时预选设备密钥，用户仍须确认连接。改换登录目标或密钥不可用时须重新选择。

[传输](../../apps/mobile/core/src/transfer.rs)使用单独的 SSH 通道，按 32 KiB 分块。进度通知至多每秒 10 次，单次响应超时 15 秒，流式阶段最长 30 分钟。上传仅使用标准 SFTP v3 无覆盖重命名，不使用覆盖扩展。

### 1、端口转发与浏览器

[转发任务](../../apps/mobile/core/src/tunnels.rs)按会话独立管理。每次启动使用新的 `rule`。同一会话最多 8 条，含等待启动、正在停止和浏览器临时规则。`localPort` 在三种模式中都指监听端口，取 0 时由监听端自动分配。

| `kind` | 监听位置 | 目标字段 |
|---|---|---|
| `local` 或省略 | 设备 `127.0.0.1` | `host`、`port` 由 SSH 服务器连接 |
| `remote` | 请求 SSH 服务器监听 `127.0.0.1`，实际范围受服务端策略影响 | `host`、`port` 由设备连接 |
| `dynamic` | 设备 `127.0.0.1`，无认证 SOCKS5 | 省略 `host` 和 `port`，由 SOCKS5 客户端通过 `CONNECT` 指定 |

固定目标端口取 1 至 65535。`forward` 返回成功表示请求已入队，待收到带 `id`、`rule` 的 `forwarded` 后才使用事件中的实际监听端口 `port`。停止以 `unforwarded` 为准。`forwardError.reason` 可为重复规则 `exists`、超额 `limit`、本机监听失败 `bind`、远程分配失败 `remote` 或远程停止未获确认 `stop`。遇到 `stop` 应提示断开 SSH 并核实服务器监听状态。

[网页入口](../../apps/mobile/ui/src/remote-browser.ts)使用 `localPort=0` 且省略 `kind` 的 `forward` 单独申请网页转发，传布尔值 `browserHttps` 选择远端 HTTP 或 HTTPS。手动规则显式传 `kind`。[Android](../../apps/mobile/android/app/src/main/java/io/termferry/mobile/BrowserBridge.java) 和 [iOS](../../apps/mobile/ios/BrowserRoute.swift) 只接受已观察到匹配 `forwarded` 的 `browse`。`id` 与 `rule` 均为 32 个小写十六进制字符，`port` 须为该规则的实际监听端口。`path` 用单个斜线开头，可含查询与片段，禁止反斜线和控制字符。调用方传 URL 编码后的路径，最长 8192 个 ASCII 字符。

每次打开都创建独立网页视图，不注入应用桥。请求限于该转发的同源地址。原生层只连接已批准的 `http://127.0.0.1` 端口。[Rust 网页转发](../../apps/mobile/core/src/browser.rs)在 SSH 上向指定目标发送 HTTP 请求，保留原目标 `Host`，HTTPS 通过 rustls 和 WebPKI 根证书核验原域名或 IP。仅处理 HTTP/1.1，每条网页转发最多 16 个并发请求，单次请求限时 60 秒。禁止跨源重定向、CONNECT 和协议升级。[Android](../../apps/mobile/android/app/src/main/java/io/termferry/mobile/BrowserRoute.java) 使用每次随机的 `.invalid` 域名，仅将同源 GET 和 HEAD 映射到回环端口，逐跳核验重定向，不支持 POST 或 WebSocket。[iOS](../../apps/mobile/ios/Browser.swift) 使用非持久化网页存储、内容规则和导航检查。

用户关闭网页时，原生层通知内置页面 `window.termferryBrowserClosed({id,rule,error?})`。打开失败可返回错误或回调 `error="browser"`。页面按 `id`、`rule` 核对后请求 `unforward`。主动调用 `closeBrowser` 只关闭匹配的视图，单独停止转发仍应用 `unforward`。会话结束或桥重置时清理关联视图和监听。

### 2、账号桥接

[账号操作](../../apps/mobile/core/src/sync.rs)使用 `op=sync` 和下表的 `action`。原生桥在请求外层补充私有 SQLite 路径、32 字节本机解锁密钥的标准 Base64 与页面请求 `request`，专用 JNI 或 `tf_sync` 接收，C 返回值使用 `tf_free` 释放。仅原生层处理 `openUrl` 和 `recoveryCode`，页面不得自行指定外层参数。普通 SSH 不依赖账号库。

| action | 字段与结果 |
|---|---|
| `status`、`cancel` | 网络操作先返回 `busy=true`，页面轮询至完成。登录链接只交给当前状态轮询一次。取消请求释放监听，不撤回已提交的服务器操作 |
| `switchServer` | 传 `server`。仅退出登录后允许，规范化地址后选择对应的独立账号库。保留旧库，返回新库状态。地址无效返回 `invalid`，已登录返回 `account`，资料库无法打开返回 `storage` |
| `login`、`logout`、`run` | 登录传 `server`、`name` 与可选回调 `port`，0 表示系统分配。退出清令牌，保留账号绑定。手动同步复用增量协议 |
| `devices`、`approve`、`revoke` | 查询设备摘要。批准传 `id` 和完整 `pairing`，重新查询待批设备核对后才发放授权。撤销传其他设备的 `id` |
| `recovery`、`recover` | 前者传 `language`，仅主密钥设备原生二次确认后展示恢复码。后者传用户输入的 `code` 完成恢复和同步 |
| `save` | 传最近读取的 `generation` 和完整移动 `data`，可带单台主机的 `hostEdit` 和 `binding`，在同一事务保存差异和设备偏好。`binding` 含 `hostId` 和 `identityId`，为直连主机关联可用身份或用 `identityId=null` 解除关联。修改连接目标时会解除原身份与启动片段关联 |
| `hostDetails` | 传 `generation` 和 `hostId`，仅读取当前已授权资料库中可编辑、无冲突的主机。成功返回 `{"ok":true,"note":"…"}`，超出移动端表示范围时返回 `{"ok":true,"note":"","noteLocked":true}`。不返回完整状态或其他主机备注 |
| `trust`、`forgetPin` | 传 `generation`、规范化的 `host`、`port`、完整 SHA256 `fingerprint`。保存直连账号指纹或删除精确匹配的记录。拒绝覆盖不一致的值或修改冲突项。普通 `save.data.pins` 只保留设备信任，不能新增直连指纹 |
| `acceptRemote` | 传 `generation` 和冲突记录 `id`，单条采用服务器版本。有效指纹的冲突摘要包含端点和完整指纹 |
| `connect` | 传 `hostId`、会话 `id`、`host`、`port`、`username`、`fingerprint`、`cols`、`rows`。省略 `identityId` 时查已关联身份和有效用户名。显式选择一次性身份时传 `identityId` 和必填的 `generation`，拒绝空标识。Rust 校验授权、已保存直连主机、身份及无冲突的已存指纹，禁止 `via` 和页面提供凭据 |

常规状态响应含 `loggedIn`、`approved`、`managed`、`delegated`、`generation` 和可选故障分类 `fault`。仅已授权时返回[可编辑资料](../../apps/mobile/core/src/sync/projection.rs)及 `identities` 按主机标识列出的认证类型、`skipped`、`pending`、`lastSync`、`conflicts` 与可选的 `review`。不会将完整桌面记录、已保存密码、私钥或登录令牌交给页面。参见[账号回环](../../apps/mobile/core/tests/sync_roundtrip.rs)。

[服务地址](../../apps/mobile/core/src/sync/servers.rs)分为共享默认值 `defaultServer` 和已绑定或主动选择的 `server`。未选择时后者为空。页面初次登录预填前者。读取主机备注、保存、修改信任、处理冲突或认证时提交的 `generation` 过期会返回 `stale`。内置页面在关联身份登录时也带上版本。

以下只读字段仅在已授权时返回，不可填入 `save.data`。

- [身份列表](../../apps/mobile/core/src/sync/projection/identities.rs) `identityList` 中每项含 `id`、`label`、`username`、`kind`、`available`、`hostIds`，可带 `reason`、`publicKey`、`fingerprint`。类型为 `password`、`key`、`keyFile` 或 `interactive`。与设备密钥的独立 `op=identityList` 分开处理。有效用户名以主机为先，留空则使用关联身份用户名。两者均空时先向用户询问。
- [账号信任](../../apps/mobile/core/src/sync/projection/trust.rs) `knownHosts` 含 `host`、`port`、`fingerprint` 和 `conflict`。`accountPins` 按端点列出可用的无冲突指纹，`pinConflicts` 列出被阻止的端点。端点格式为 `host:port`，IPv6 带方括号。
- `groups[{id,label}]`、`skippedHosts` 和 `skippedSnippets`。`readOnlyHosts` 与 `skippedHosts` 一一对应，含安全显示名 `label`、`reason` 和可选的 `groupId`、`host`、`port`。总主机数等于 `data.hosts` 和 `readOnlyHosts` 两个数组的长度之和。只读摘要不含记录标识、用户名、凭据或路径。
- 按主机标识索引的 `hostMeta` 可含 `groupId`、`identityId`、`tags`、`tagsLocked`、`hasNote`、`osIcon`、`manualIcon`、`theme` 和 `backspace`。`osIcon` 为实际显示图标，`manualIcon` 只表示手动指定值。主题只返回有效桌面预设标识，旧值 `Homebrew` 规范为 `homebrew`。没有主机主题时沿用本机终端偏好。常规响应仅用 `hasNote=true` 提示存在备注，正文由[编辑器](../../apps/mobile/ui/src/host-editor.ts)单独请求。

[单台主机修改](../../apps/mobile/core/src/sync/projection/edit.rs)通过 `save.hostEdit` 提交。`hostId` 必须对应本次 `data.hosts` 中的一台主机。与 `binding` 同时提交时两者必须指向同一台。可选字段只传改动值，不接受 `null` 或未知字段。省略整个对象时沿用原有保存规则。

| 可选字段 | [校验](../../apps/mobile/core/src/sync/projection/input.rs)与[写入](../../apps/mobile/core/src/sync/projection/write.rs) |
|---|---|
| `groupId` | 选择现有组时，标识与 `data.hosts` 中对应的 `group` 名称须匹配，可区分同名组。移出分组时两者均为空字符串。省略标识时沿用原先按名称处理分组的规则 |
| `osIcon`、`theme` | 使用桌面预设原始标识。空字符串分别恢复自动图标和跟随终端设置。未改图标时不回写识别结果 |
| `backspace` | `bs`、`del` 或空字符串，分别发送 `0x08`、`0x7f` 或恢复默认行为 |
| `tags` | 最多 64 个非空标签，每项最多 96 个 UTF-16 单元。空数组清除标签。`tagsLocked=true` 表示无法完整显示原有标签，禁止回写 |
| `note` | 最多 4096 个 UTF-16 单元，允许换行和制表符。空字符串清除备注。原值无法完整表示时禁止写入。读取失败或 `noteLocked=true` 时页面省略此字段 |

`deviceFault` 单独报告设备管理异常。`fault` 区分连接中断 `network`、超时 `networkTimeout`、安全连接 `tls`、限流 `serverBusy`、服务错误 `serverError`、响应异常 `serverResponse`、记录异常 `records` 与并发重试 `concurrent`。成功同步会清除上次同步故障。

最多同时存在 8 个探测或会话。UI 只对当前连接回放显示数据，无自动重发。回归入口见 [C ABI 回环测试](../../apps/mobile/core/tests/loopback.rs)和[布局测试](../../apps/mobile/ui/test/layout.mjs)。

---

[文档中心](../README.md)
