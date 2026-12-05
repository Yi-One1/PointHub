---
name: pointhub-add-vendor
description: 为 PointHub 新增积分平台时使用，覆盖 Vendor/Provider/鉴权/官方明细/网页登录/本机导入/能力与调度/UI 一致性与图标/测试/验收全流程，并强制校验网页账号与导入账号的唯一身份。平台不能代签、明细接口能否直连、入口文案会误导用户时也按本技能处理。
---

# PointHub 新增平台

本文件是技能的唯一正文，维护在 `.agents/skills/pointhub-add-vendor/SKILL.md`。
Trae（`.trae/skills`）与 WorkBuddy（`.workbuddy/skills`）只放薄入口，指向本文件。

本技能只服务本仓库。目标：新增一个平台时少走弯路、不伪造官方数据、不把「同一个号」判断错。

## 适用场景

- 用户要求接入新平台的积分余额、签到或积分明细。
- 现有平台要补「网页登录读取官方明细」或「账号一致性校验」。
- 排查某平台导入后登错号、明细串号、401/403、续期失败。
- 某个平台「和别的不一样」：入口少一个、按钮文案不同、通知一直弹、明细一直是空的。
  这类问题多半不是页面 bug，是能力声明、调度口径或文案设计需要按本技能重排。

## 开始前必须先问清楚

1. 平台展示名、内部 id（kebab-case，例如 `huawei-codedao`）、图标来源（有没有矢量或大尺寸原图）。
2. 支持哪些能力：余额 / 签到 / 官方明细 / 令牌续期 / 本机导入 / 旅行模式。
3. **能不能代签**：签到接口是否可用。不能代签时，签到状态还读不读得到？这决定
   `capabilities.checkin`，也决定它要不要进自动调度（见「能力、调度与通知」）。
4. 官方明细的口径：按条、按天合计、还是只有汇总；时间范围与分页上限。
5. 明细是否只存在于网页端；如果是，网页登录地址是什么。
6. **明细接口要不要签名/风控**：先在网页里抓一次真实请求，再试着删掉 `a_bogus` /
   `msToken` 之类的签名参数，看是否仍 `code=0`。能直连就别在 Rust 里跑官方 JS。
7. 账号唯一 id 从哪里来：本机登录文件、JWT `sub`、网页用户接口，还是平台下发的 `platform_uid`。
8. 是否有多个 id 空间（同一个平台不同接口的 user id 是否一致），必须实测确认。
9. 平台有没有官方 OAuth 授权页。**没有**的话走应用内网页登录 + `web_login_new`，
   不要再给界面加一个只属于它的按钮或说法。
10. 目标版本与发布方式；不要擅自升版本或推送。

不清楚就先问，不要猜接口、猜字段、猜 id。

## 代码地图

| 层 | 文件 | 要做的事 |
| --- | --- | --- |
| 领域模型 | `crates/ph-core/src/model.rs` | `Vendor` 枚举、`ALL`、`parse` 别名、`default_checkin_time`、`has_travel`、`Credential` 新字段 |
| 适配器注册 | `crates/ph-providers/src/lib.rs` | `pub mod <vendor>;`、`provider_for` 分支 |
| 适配器 | `crates/ph-providers/src/<vendor>.rs` | `Provider` 实现、签名/鉴权、明细解析、单测 |
| 本机导入 | `crates/ph-providers/src/local_import.rs` | 定位登录文件、解密、`platform_uid`、过期/切号校验 |
| 身份推断 | `crates/ph-providers/src/identity.rs` | 仅 JWT `sub` / 已有 `platform_uid`，不得按令牌片段猜 |
| 应用内授权 | `apps/desktop/src-tauri/src/auth_window.rs` | 授权页开在应用内窗口；本地回调 / 设备码 / 插件轮询；系统浏览器路径已全部删除 |
| 登录元数据 | `apps/desktop/src-tauri/src/login.rs` | 登录地址、允许的 api host |
| 网页登录 | `apps/desktop/src-tauri/src/web_login.rs` | `config_for`、Cookie 提取、会话校验、网页身份比对；无 OAuth 平台用 `web_login_new` 建号 |
| 调度 | `crates/ph-engine/src/lib.rs` `due_accounts` | 只选「本机执行 + 能代签」的账号；不能代签的平台不进调度 |
| 通知 | `apps/desktop/src-tauri/src/commands.rs` `checkin_notice_wanted`、`android_worker.rs` | 有新领 / 派领猫猫 / 失败才通知，全已签时静默 |
| 前端资源 | `apps/desktop/ui/src/assets.ts`、`assets/vendors/<id>.png` | 图标与显示名；统一 256×256 RGBA PNG |
| 明细入口 | `apps/desktop/ui/src/UsageList.tsx` | `supportsWebLogin`、空态文案、登录按钮 |
| 文档 | `README.md`、`docs/SPEC.md`、`DECISIONS.md`、`progress.md` | 能力表、接口契约、决策、进度与测试基线 |

## 实施顺序

### 1. Vendor 与凭据

- `Vendor` 增加枚举值与 serde 名；同步 `Vendor::ALL`（`settings.rs` 的测试按 `ALL.len()` 断言）。
- `parse` 接受内部 id 与常见别名（例如 `huawei-codedao|codearts|codedao`）。
- 新凭据字段一律 `#[serde(default, skip_serializing_if = "Option::is_none")]`；`Debug` 脱敏。
- 如果鉴权不是 Bearer（例如 AK/SK + security token），增加 `has_auth()` 判断，并替换引擎里所有 `access_token.is_none()`。
- 默认签到时间：按平台刷新窗口设置，补测试。

### 2. Provider 骨架

```rust
#[async_trait]
impl Provider for XxxProvider {
    fn vendor(&self) -> Vendor;
    fn capabilities(&self) -> Capabilities; // checkin/travel/balance/token_refresh/usage/verified
    async fn snapshot(&self, account: &Account, cred: &Credential) -> Result<VendorSnapshot>;
    async fn checkin(&self, account: &Account, cred: &Credential) -> Result<CheckinOutcome>;
    async fn identity(&self, cred: &Credential) -> Result<Option<String>>;
    async fn nickname(&self, cred: &Credential) -> Result<Option<String>>;
    async fn refresh(&self, cred: &mut Credential) -> Result<()>;
    fn usage_ready(&self, cred: &Credential) -> bool;
    fn usage_grants_ready(&self, cred: &Credential) -> bool;
    fn usage_page_size(&self) -> u32;
    async fn usage_page(...) -> Result<UsagePage>;
    async fn usage_grants(...) -> Result<Vec<UsageItem>>;
}
```

- `capabilities.usage` 只有在官方明细真正可用时才为 `true`。
- 没有网页登录态时 `usage_ready=false`，让引擎走本机兜底，不要发注定失败的请求。
- 余额接口返回 401/403 时用 `Error::Auth`，其余用 `Error::Upstream`/`Error::Network`，提示要能指导用户下一步。

### 2.5 能力、调度与通知（不能代签的平台最容易在这里出事）

`capabilities.checkin=false` 不是一个显示开关，它会牵动三处行为，三处都要一起改：

1. **签到**：`checkin_one` 直接返回中性结果（「需在官方客户端完成」），不发请求。
2. **调度**：`due_accounts` 只选「本机执行 + 能代签」的账号。不能代签的账号永远写不了
   `last_checkin_at`，留在调度里每 45 秒被判一次「今天还没签」，纯空转。
3. **通知**：只有当**新领到积分 > 0、派/领猫猫有动作、或有失败**时才发。
   旧逻辑只看「签到完成通知」开关，于是这类账号整天弹「新领 0 个」——
   用户看到的就是右下角一直弹窗。安卓后台任务用同一口径。

判断标准很简单：这条通知如果没有它，用户会漏掉什么？漏不掉就不发。

### 2.6 状态与文案要按能力分派，不按平台名分派

签到按钮、状态文案、悬停提示都走 `capabilities` 判断：

- 能代签：`签到` / `待签到` / `已签到`
- 不能代签但能读到状态：`客户端签到` / `待签到` / `已签到`
- 读不到状态：`未接入`

不要写 `vendor === "xxx"` 的分支。写死平台名意味着下一个同类平台还要再改一遍界面，
而且很容易漏掉分支，出现「有的平台文案对、有的不对」。

### 3. 鉴权与续期

- Bearer：注意 `Content-Type` 只能出现一次；重复会按拼接值验签失败（华为 401 的根因）。
- IAM/HMAC：规范化 URI、查询、头；`host` 参与签名但不重复发送；`body_hash = sha256(body)`。
- 设备头、UA、语言头按网页端实测结果补齐。
- 续期优先级：先重读本机登录态（客户端会自己轮换），失败再走 OAuth refresh；本机读到的 uid 与当前账号不一致时直接报「另一个账号」。
- 任何刷新后都要把新令牌/新 AK 写回凭据仓。

### 4. 官方明细

- 先确认接口是「逐条」还是「按天合计」，返回字段写到 `docs/SPEC.md`。
- `page` 基数是 0 还是 1 必须实测；UI 引擎从 1 开始传，适配器内部自行换算。
- 时间字段带不带时区必须确认：不带时区按本地时间解析，`Z` 结尾按 UTC；回显保持用户看到的墙上时间。
- 消耗记负数、获得记正数；`id` 要稳定且跨账号不冲突（建议带平台前缀或业务 id）。
- 获得明细若需要先拿活动分组再取发放记录，按组翻页，最后按时间范围过滤。
- 明细能力增加后同步 `usage=true`、`usage_grants_ready`、页大小，并更新前端空态
  （登录入口统一在「账号导入」，不在明细区）。

#### 怎么把「官方明细」挖出来（顺序别反）

1. **先用已有凭据探，不要先让用户退出客户端**。项目里若已存该平台的 Cookie，
   写一个临时 `#[ignore]` 探针（`PH_DATA_DIR=<数据目录>` 驱动）直接打接口，
   比让用户重登一次快得多。用完删探针。
2. **看网页真正发的那条请求，不要自己猜 query**。无头 Chrome + CDP 打开明细页，
   监听 `Network.requestWillBeSent`，把 URL 原样记下来（基础参数缺一个就可能 4xx）。
3. **逐项删参数，确认哪些是必需的**。先删 `a_bogus` / `msToken` / `web_tab_id` 再试：
   仍 `code=0` 说明只是风控签名、纯 HTTP 可读，Rust 侧直接实现；仍失败说明必须带签名，
   那就得评估是否值得为它跑官方 JS。结论写进 `docs/SPEC.md`。
4. **同一个接口用 `category` 分额度来源时，要逐类试**。没有数值的那一类（文案是「免费」
   之类）必须跳过，否则明细里会塞满 0 元假行。
5. **消耗与发放分两个方法**（`usage_page` 只给消耗、`usage_grants` 给发放），由引擎合并。
   在 `usage_page` 里顺手把发放也返回，会导致同一条记录加两遍。
6. **翻页会并发打上游**：引擎对同一区间会并发请求多页，适配器里加短 TTL（60 秒）
   内存缓存，否则一次翻页把上游打三遍。
7. **只给到期时间时，别伪造发放时刻**：按官方有效期反推，并在行说明里写「按到期日推算」。
8. **「明细能直连」不等于「签到能直连」**：两者风控等级不同，实测结论要分开写，
   不要因为明细不需要签名就推断签到也能绕。

### 5. 网页登录与账号一致性

这是新增平台最容易漏的一步，必须做全：

1. `web_login.rs::config_for` 增加登录地址、`domain_marker`、显示名。
2. Cookie 提取后先做会话校验（页面能打开 / 用户接口 200），未真正登录时继续轮询。
3. 调用平台网页身份接口拿 `name` + 唯一 `uid`（例如 Trae `GetUserInfo.UserID`、Qoder `/api/v1/me`、华为 `/portal/rest/me.userId`）。
4. `engine.set_web_cookie(account_id, cookie, web_name, web_uid, csrf)` 保存；返回值用于提示「一致 / 不一致」。
5. 旧数据回填：`web_uid` 为空时，在明细加载路径补一次身份并写回凭据仓（参考 `need_web_identity`）。
6. 引擎的身份提示 gate 要包含新 Vendor（`web_identity_note` 的三处调用点）。
7. 不一致时明细页显示红字并提供「重新登录」；不要静默使用另一个账号的数据。

**平台没有官方 OAuth 授权页时**（例如豆包工作）：

- 不要为它新增一个只属于自己的按钮或导入方式。用 `web_login_new`：窗口、轮询、
  身份校验与 `web_login` 共用同一段代码，只在落库时分叉（`create_web_account`，
  按 `platform_uid` 去重）。重复登录同一个号会先问用户：更新登录信息，还是保留原来的。
- 建号成功后先抓一次余额快照，再 `emit("ph://changed")`，主界面立刻能看到账号与积分。
- **入口位置必须和既有平台一致**：「网页登录」只在「账号导入」区域（`ImportPanel`），
  明细区与账号行都不放登录按钮或登录提示；导入页仍然是「网页登录 / 本机导入」两项。
- 界面文案不能承诺平台给不了的东西。举个已经踩过的坑：入口原来叫「浏览器授权」，
  但这类平台点了打开的是应用内窗口，名字和行为不符，用户第一反应是「是不是坏了」。
  统一叫「网页登录」，把「窗口开在哪」写进步骤说明——这是事实差异，写清楚比藏起来好。

**身份判断规范：**

- 只使用平台服务端下发的不透明唯一 id（`userId` / `user_id` / JWT `sub`）。
- 禁止用昵称、邮箱、手机号、头像判断；这些只能用于提示文案。
- 不同接口的 id 空间必须实测确认是同一个值；确认不了就不要声称「一致」。
- 拿不到 `platform_uid` 或 `web_uid` 时跳过比对，不猜、不合并、不误报。
- 企业/多租户下同一自然人可能有多个账号 id，这是不同账号，按不一致处理。

### 6. 本机导入

- 定位登录文件（`%APPDATA%` 等），记录格式与解密方式。
- Windows DPAPI：`Local State` 的 `os_crypt.encrypted_key` → `v10` + AES-256-GCM。
- 校验过期时间；过期且无 refresh token 直接拒绝。
- 保存稳定的 `platform_uid`，用于导入去重和「客户端已切号」检测。
- 解密失败要返回可行动的错误，不要把原始密钥/令牌写日志。

浏览器内核类客户端的三个具体坑（Electron / CEF 都适用）：

- **Cookie 库是 SQLite，且被客户端独占写锁**：客户端运行时读不到，甚至复制都会失败。
  正确做法是提示用户「先在托盘退出客户端再导入」，而不是强行复制或杀掉进程。
  读库用系统自带的 `winsqlite3.dll` 动态加载（见 `crates/ph-providers/src/cookie_db.rs`），
  为这一件事引入 `rusqlite` 不值得。
- **Chromium M129+ 的 `encrypted_value` 多了一段前缀**：DPAPI 解密后前 32 字节是
  `host_key` 的 SHA-256 摘要，必须剥掉再当 Cookie 值用；不剥会得到一个看起来像
  「登录态无效」的假象。
- **会话字段形态各异**：有的平台把 uid 和 sid 用 `%` 拼在一个值里（如 `x-tt-multi-sids`），
  要先拆开再按平台要求的键名组装 Cookie，不要整串塞进去。

不要在用户的客户端上做侵入式调试：强杀进程、带 `--remote-debugging-port` 重启，
可能让客户端白屏/卡死（豆包工作实测发生过两次）。需要网页上下文时，用独立的
无头 Chrome + 已导出的 Cookie，别去动用户正在用的那个客户端。

### 7. UI

- `assets.ts` 增加图标导入与显示名；图标放 `assets/vendors/<id>.png`。
- **图标规格统一 256×256 RGBA PNG**，和既有平台一致。源图必须是矢量或大尺寸原图：
  拿 128 的旧图放大会更糊，不会多出任何细节。测试按「正方形、RGBA、256×256」硬校验。
- 透明底 + 深色图形的 logo，在深色主题下会整块看不见。渲染时补一层白色圆角底
  （Qoder 就是这么处理的），别指望主题自己去适配。
- `UsageList.tsx` 的 `supportsWebLogin` 增加新 vendor。
- 明细为空、未登录、登错号、只能按天合计，这四种状态都要有明确文案。
- **不要给新平台加专属分支**：专属按钮、专属文案、专属入口位置，都会在界面上留下
  「这个平台好像坏了」的痕迹。位置、按钮名、步骤说明与既有平台保持一致；
  真正的平台差异只写进步骤/说明里（例如「在浏览器里打开」还是「在应用内窗口打开」）。
- 不要新增无需求的设置项或开关。

### 8. 测试

至少覆盖：

- 签名/规范化（HMAC 已知向量、查询排序、重复 `Content-Type`）。
- 时间解析（带时区 / 不带时区）。
- 明细字段映射（消耗、获得、id、标题、详情）。
- 身份解析（网页用户接口返回的 uid）。
- 本机导入（正常、过期、非本会话数据、切号）。
- 能力与默认时间。
- **调度过滤**：不能代签的账号不要出现在 `due_accounts` 里（构造一个 `checkin=false`
  的 provider，断言选不中它）。
- **通知口径**：什么都没发生时不发；有新领 / 旅行动作 / 失败时发；开关关闭时不发。
- **解析纯函数**：把明细解析抽成 `parse_timeline` / `parse_packs` 这类纯函数单独测
  （「免费」不算消耗、`1,000` 带逗号可解析、没有时间的行不能静默丢）。

前端也要有一条**防回退**断言，而不只是「渲染出来了」：

- 界面里不应再出现旧说法（例如旧按钮名），按钮文案不按平台分叉（正则 `doesNotMatch`）。
  这种反向断言很便宜，却能挡住「下次重构又把平台特判加回来」。

真实账号验证：

- 先探测接口（临时 `#[ignore]` 测试或示例），确认状态码与字段。
- 验证完删除所有临时探测代码、调试日志和打印。
- 不要把真实令牌、Cookie、AK/SK 写进代码或文档。

## 收尾检查表

- [ ] `cargo test --workspace` 全绿，记录 passed / ignored 数。
- [ ] `apps/desktop/src-tauri` 测试全绿。
- [ ] `apps/desktop/ui`：`npm test`、`tsc --noEmit`、`vite build` 全绿。
- [ ] 能力声明与实际行为一致：`checkin=false` 的平台**没有**出现在自动调度里，
      通知不会因为它空转而刷屏。
- [ ] 界面上找不到这个平台的专属分支：入口位置、按钮名、步骤说明与既有平台同一套。
- [ ] 平台图标是 256×256 RGBA PNG，源图不是放大来的。
- [ ] `README.md` 能力表（含新平台那一列）与路线图已更新。
- [ ] `docs/SPEC.md` 增加接口契约（**写明哪些参数可省、哪些是风控必需**）与验收状态。
- [ ] `CONTEXT.md` 的平台清单与术语同步（导入方式叫「网页登录」，不是「浏览器授权」）。
- [ ] `DECISIONS.md` 记录鉴权/明细/身份的取舍与根因。
- [ ] `progress.md` 更新本轮状态、提交号、测试基线。
- [ ] 临时探测代码、导出的 Cookie 文件、数据副本都已清理。
- [ ] 本地 commit；未经用户同意不推送、不升版本。
- [ ] 给用户分步骤验收说明，等「没问题」再进入下一组。

## 常见坑

- POST 同时由签名头和请求体设置 `Content-Type` → 网关 401。
- 网页 axios 有隐藏 baseURL（如 `/portal`），直接请求根路径会 404。
- 明细 `page` 从 0 开始，引擎从 1 开始。
- 时间字段不带时区时按本地时间解析，按 UTC 处理会整体偏移 8 小时。
- 网页登录保存了 Cookie 但没保存 `web_uid` → 登错号不提示。
- 旧账号没有 `web_uid` 时忘记回填 → 只有重新登录才能发现不一致。
- 拿昵称做账号比对 → 改名/同名账号直接误判。
- 登录成功后没清明细缓存 → 仍显示上一个账号/降级数据。
- **把「签到接口被风控」当成「用户没登录」** → 反复提示重登，用户重登十次也没用。
  风控是平台行为，不是凭据问题，界面要直说「需在官方客户端完成」。
- **能签到就默认能自动签**：把不能代签的平台留在调度里，每 45 秒空转一轮，
  还顺手弹一条「新领 0 个」。能力为 false 时必须同时退出调度。
- **以为明细接口「带 Cookie 就能打」**：基础 query（`aid` / `device_platform` 之类）
  少一个就 4xx，看起来像签名问题，实际是参数不全。先用网页真实请求的 URL 兜底。
- **只试了 `category` 的一个值**就下结论 → 漏掉真正的消耗分类，明细只有发放没有消耗。
- **把「明细不需要签名」推广到签到** → 两者风控等级不同，签到该被挡还是会被挡。
- **用 `vendor === "xxx"` 给界面开小灶** → 下次同类平台要再改一遍，且容易漏分支。
- **入口名字承诺了行为却做不到**（叫「浏览器授权」但开的是应用内窗口）→ 用户以为坏了。
- **网页登录建号后忘了 `emit("ph://changed")`** → 账号建了，界面要手动刷新才看得到。
- **拿小尺寸图标放大会更糊** → 统一 256，源图必须是矢量或大尺寸原图。
