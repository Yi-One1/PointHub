---
name: pointhub-add-vendor
description: 为 PointHub 新增积分平台时使用，覆盖 Vendor/Provider/鉴权/官方明细/网页登录/本机导入/UI/测试/验收全流程，并强制校验网页账号与导入账号的唯一身份。
---

# PointHub 新增平台

本文件是技能的唯一正文，维护在 `.agents/skills/pointhub-add-vendor/SKILL.md`。
Trae（`.trae/skills`）与 WorkBuddy（`.workbuddy/skills`）只放薄入口，指向本文件。

本技能只服务本仓库。目标：新增一个平台时少走弯路、不伪造官方数据、不把「同一个号」判断错。

## 适用场景

- 用户要求接入新平台的积分余额、签到或积分明细。
- 现有平台要补「网页登录读取官方明细」或「账号一致性校验」。
- 排查某平台导入后登错号、明细串号、401/403、续期失败。

## 开始前必须先问清楚

1. 平台展示名、内部 id（kebab-case，例如 `huawei-codedao`）、图标来源。
2. 是否支持：余额 / 签到 / 官方明细 / 令牌续期 / 本机导入 / 旅行模式。
3. 官方明细的口径：按条、按天合计、还是只有汇总；时间范围与分页上限。
4. 明细是否只存在于网页端；如果是，网页登录地址是什么。
5. 账号唯一 id 从哪里来：本机登录文件、JWT `sub`、网页用户接口，还是平台下发的 `platform_uid`。
6. 是否有多个 id 空间（同一个平台不同接口的 user id 是否一致），必须实测确认。
7. 目标版本与发布方式；不要擅自升版本或推送。

不清楚就先问，不要猜接口、猜字段、猜 id。

## 代码地图

| 层 | 文件 | 要做的事 |
| --- | --- | --- |
| 领域模型 | `crates/ph-core/src/model.rs` | `Vendor` 枚举、`ALL`、`parse` 别名、`default_checkin_time`、`has_travel`、`Credential` 新字段 |
| 适配器注册 | `crates/ph-providers/src/lib.rs` | `pub mod <vendor>;`、`provider_for` 分支 |
| 适配器 | `crates/ph-providers/src/<vendor>.rs` | `Provider` 实现、签名/鉴权、明细解析、单测 |
| 本机导入 | `crates/ph-providers/src/local_import.rs` | 定位登录文件、解密、`platform_uid`、过期/切号校验 |
| 身份推断 | `crates/ph-providers/src/identity.rs` | 仅 JWT `sub` / 已有 `platform_uid`，不得按令牌片段猜 |
| 浏览器授权 | `apps/desktop/src-tauri/src/browser_login.rs` | PKCE / DPoP / 本地回调（如平台支持） |
| 登录元数据 | `apps/desktop/src-tauri/src/login.rs` | 登录地址、允许的 api host |
| 网页登录 | `apps/desktop/src-tauri/src/web_login.rs` | `config_for`、Cookie 提取、会话校验、网页身份比对 |
| 前端资源 | `apps/desktop/ui/src/assets.ts`、`assets/vendors/<id>.svg` | 图标与显示名 |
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
- 明细能力增加后同步 `usage=true`、`usage_grants_ready`、页大小，并更新前端空态与登录入口。

### 5. 网页登录与账号一致性

这是新增平台最容易漏的一步，必须做全：

1. `web_login.rs::config_for` 增加登录地址、`domain_marker`、显示名。
2. Cookie 提取后先做会话校验（页面能打开 / 用户接口 200），未真正登录时继续轮询。
3. 调用平台网页身份接口拿 `name` + 唯一 `uid`（例如 Trae `GetUserInfo.UserID`、Qoder `/api/v1/me`、华为 `/portal/rest/me.userId`）。
4. `engine.set_web_cookie(account_id, cookie, web_name, web_uid, csrf)` 保存；返回值用于提示「一致 / 不一致」。
5. 旧数据回填：`web_uid` 为空时，在明细加载路径补一次身份并写回凭据仓（参考 `need_web_identity`）。
6. 引擎的身份提示 gate 要包含新 Vendor（`web_identity_note` 的三处调用点）。
7. 不一致时明细页显示红字并提供「重新登录」；不要静默使用另一个账号的数据。

身份判断规范：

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

### 7. UI

- `assets.ts` 增加图标导入与显示名；图标放 `assets/vendors/<id>.svg`。
- `UsageList.tsx` 的 `supportsWebLogin` 增加新 vendor。
- 明细为空、未登录、登错号、只能按天合计，这四种状态都要有明确文案。
- 不要新增无需求的设置项或开关。

### 8. 测试

至少覆盖：

- 签名/规范化（HMAC 已知向量、查询排序、重复 `Content-Type`）。
- 时间解析（带时区 / 不带时区）。
- 明细字段映射（消耗、获得、id、标题、详情）。
- 身份解析（网页用户接口返回的 uid）。
- 本机导入（正常、过期、非本会话数据、切号）。
- 能力与默认时间。

真实账号验证：

- 先探测接口（临时 `#[ignore]` 测试或示例），确认状态码与字段。
- 验证完删除所有临时探测代码、调试日志和打印。
- 不要把真实令牌、Cookie、AK/SK 写进代码或文档。

## 收尾检查表

- [ ] `cargo test --workspace` 全绿，记录 passed / ignored 数。
- [ ] `apps/desktop/src-tauri` 测试全绿。
- [ ] `apps/desktop/ui`：`npm test`、`tsc --noEmit`、`vite build` 全绿。
- [ ] `README.md` 能力表与路线图已更新。
- [ ] `docs/SPEC.md` 增加接口契约与验收状态。
- [ ] `DECISIONS.md` 记录鉴权/明细/身份的取舍与根因。
- [ ] `progress.md` 更新本轮状态、提交号、测试基线。
- [ ] 临时探测代码与无关格式化改动已清理。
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
