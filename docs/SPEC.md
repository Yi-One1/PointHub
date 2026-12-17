# 需求规格与实现台账（SPEC）

> 逐条对应你提的 23 条要求。状态只有三种：**已落地**（能跑、有产物）、
> **部分落地**（核心在，缺外壳/缺验证）、**未开始**（说清卡在哪）。
> 不做「看起来做了」的表述。

版本：v0.28.1 · 2026-12-17

---

## 一、需求对照

| # | 需求 | 状态 | 证据 / 卡点 |
|---|---|---|---|
| 1 | 定时自动领取每日积分 | 已落地 | Windows：外壳常驻循环每 45 秒核对（`spawn_scheduler`）；安卓：WorkManager 每天 00:16 触发后台签到，打开 App 约 12 秒后补签（`android_worker.rs`，D17） |
| 2 | 实时显示各 agent 各账号积分 | 已落地 | 总览按平台分组、账号逐行显示（各平台小计 + 合计 KPI）+ 悬浮球；`Engine::aggregate()` 实时汇总。自动刷新：后台常驻（主界面隐藏或最小化时也运行），余额与明细分开关、分档位：余额默认开启每 1 分钟（30 秒 / 1 分钟 / 5 分钟 / 10 分钟），明细默认开启每 30 分钟（10 分钟 / 30 分钟 / 1 小时 / 2 小时）；手动刷新仍同时刷两者（D18 / D33 / D63） |
| 3 | 同一 agent 多账号 | 已落地 | 账号模型按 id 独立，凭据各自加密，桌面端可加多个 |
| 4 | Windows + Android 双端互通 | 已落地 | 安卓 App 双模式（连接电脑 / 本机）；持久设备配对后可远程查看、远程签到，`/api/sync/pull` 与 `/api/sync/push` 双向同步账号、快照、历史、活动；凭据不跨电脑；每账号唯一执行端（D03 / D15）。安卓端 WorkManager 每天 00:16 自动签到（第 1 条）。Windows 防火墙：安装器自动写入按程序、仅本地子网的放行规则（D25） |
| 5 | 手动单个签到 + 一键全部签到 | 已落地 | 总览每行「签到」/ 顶部「一键全部签到」/ 托盘菜单 / `phctl checkin` |
| 6 | 网页登录 + 本机导入 | 已落地 | **网页登录**：五个平台都在**应用内登录窗口**完成。WorkBuddy 走官方插件授权；Trae CN 走授权页 + 本地回调 + `ExchangeToken`；Qoder CN 走设备码轮询；华为云码道走 PKCE + DPoP + 本地回调——四个 OAuth 平台登录确认后拿到可续期令牌，Trae / Qoder / 华为同时拿到网页会话；豆包工作没有 OAuth 授权页，直接登录网页、拿网页会话（D21 / D44 / D56）。**本机导入**：五个平台均可（只读客户端登录态，验证余额后落库，仅 Windows）；两种方式统一按平台用户 id 去重，旧记录导入时自动合并（D19） |
| 7 | 双端更新功能 | 已落地 | 检查/下载链路已通：启动自动查 GitHub Releases（可关）+ 设置页「检查」（查到新版本后原地变「更新」）+ 总览新版本提示可跳转；Windows **安装版**下载 `PointHub-v<版本>-<架构>-setup.exe` 后静默覆盖安装并自动重启（G7，D08 / D59 / D60），便携 zip 与预览版不会自动覆盖，下载后可用「运行安装包」拉起向导；下载过程有进度条与百分比；安卓应用内下载 `-<架构>.apk` 并调起系统安装器，首次引导「安装未知应用」、返回后自动续装（D26）；来源可切镜像前缀 |
| 8 | 卸载干净无残留 | 已落地 | 安装包 NSIS 钩子调用 `pointhub.exe --purge-data` / `--purge-app`；默认清理账号、令牌、日志、自启、快捷方式、计划任务、WebView2 缓存与 `PointHub*` 防火墙规则，勾选「保留账号数据」则只删程序痕迹；静默卸载无法提权时跳过防火墙规则并在日志留痕；判定标准见 D10 / D25 |
| 9 | Windows 数据目录可自定义 | 已落地 | 发行版默认 `<exe 所在目录>\data`，旧数据首次启动自动迁移并清空 `%LOCALAPPDATA%\PointHub`（D20）；设置页「更换数据目录」→ 复制 + 指针文件 + 重启生效；`ph_store::locate` |
| 10 | 开机自启动 | 已落地 | `tauri-plugin-autostart`，设置项与系统状态双向对齐；**默认开启**，预览版（debug 构建）不写系统项，正式版每次启动幂等重写路径（D50） |
| 11 | 桌面悬浮球显示积分 | 已落地 | 透明置顶窗口：当前造型「能量胶囊」（D66 / D67 / D68 / D70）——276×72 横向磨砂玻璃胶囊（窗口固定 360×512，html/body 透明，金币嫩叶徽章 + 完整千分位数值 + 玉色环心进度环），显示账号/合计与今日完成度/待签数；左键单击 / 双击动作可在设置里分别配置（无操作 / 展开收起卡片 / 打开软件界面，默认单击展开收起、双击打开软件界面；单击生效前等待 260ms，期间再次点击视为双击）；单击展开 / 收起账户卡片（按平台分组含小计、可点行切换；标题右侧只显示「N 个待签」或「今日已全部完成签到」，关闭按钮的 × 清零默认内边距后居中），拖动阈值 5px，Esc / 失焦收起；双击打开主窗口走 `show_main` 异步命令投递回主线程事件循环，避免主窗口销毁后重建卡死；**窗口始终固定 360×512、展开/收起绝不 resize**（透明 WebView2 一 resize 就整窗闪一下的根因），面板 332×398 仅在展开时挂载、外投影直接画在面板上；收起态由 Rust 侧 16ms 光标轮询 + `set_ignore_cursor_events` 让胶囊（右上角 304×100 含投影留白）之外的透明区点击穿透，按住左键不切穿透以免打断拖动；展开时整窗接收鼠标，贴边时只做 `SWP_NOSIZE` 位置夹紧；`ball.skin` 字段为后续多造型切换预留（方案见 `docs/design/ball-skins.md`） |
| 12 | 便携 zip / 安装包两种产物 | 已落地 | 便携 zip 由 `scripts/build-windows.ps1` 默认产出（exe + README + LICENSE）；再加 `-Installer` 出 NSIS 安装包；便携 zip 已存在时用 `-InstallerOnly` 单独补安装包 |
| 13 | Windows 浅色 / 深色 | 已落地 | 三态主题（浅色 / 深色 / 跟随系统），CSS 变量整套切换 |
| 14 | 安卓正常 / 深色 + 跟随系统 | 已落地 | 主题跟随系统；≤760px 走移动端布局：侧栏收成底部标签栏、单列、触控区 ≥40px、`safe-area` 留白。已在 390×844 / 360×640 / 844×390 三档实测无横向溢出 |
| 15 | 签到后系统弹窗提示 | 已落地 | Windows 接 `tauri-plugin-notification`；安卓新增「签到结果」通知渠道，首次进入前台申请 Android 13+ 通知权限，后台任务直接发系统通知 |
| 16 | 包名 `中文名英文名-v版本-架构-类型` + 语义化版本 | 已落地 | 本地 `积分枢纽PointHub-v<版本>-<架构>-setup.exe` / `…-portable.zip` / `…-arm64.apk`，直接上传 Release（中文名可能被 URL 编码，属正常）；架构按构建机推导（D60）；版本号单点来自 `Cargo.toml` 的 `workspace.package.version` |
| 17 | 体积小、占用少 | 已落地 | 便携 zip **3.1 MB**（0.28.1 实测，内含 6.1 MB exe；安装包 2.6 MB）、安卓 release APK **9.3 MB**（0.18.1）；`opt-level=z` + LTO + strip 已启用 |
| 18 | 语言选型（Rust 可行性） | 已落地 | 结论与取舍见 `DECISIONS.md` D02 |
| 19 | 中文名「积分枢纽」/ 英文名 PointHub | 已落地 | 产品名、窗口标题、安装包名、托盘提示均已统一 |
| 20 | WorkBuddy 增加「派猫猫旅行」 | 已落地 | 与签到同模块（非独立分支），按状态机自动「先领后派」 |
| 21 | 开工前必须提问确认 | 已落地 | 三轮共 12 个问题，结论进 `DECISIONS.md` |
| 22 | 参考项目须遵守开源协议 | 已落地 | MIT 的可用；两个无 LICENSE 的**只借鉴接口事实**；见 D11 |
| 23 | 上传到 GitHub 仓库 | 已落地 | `https://github.com/Yi-One1/PointHub`（`main`，默认分支），本地与远端同步 |
| 24 | 统计页重做（不再修 bug，重新制作） | 已落地 | 数据源由「定时采样余额快照」改为**积分明细倒推 + 各账号当前实际积分**（倒推只负责没有快照的日子，有真快照取真值）；月度 / 年度两张图，三级作用域（全部平台 / 单平台 / 单账号），每图三条平滑曲线（积分 / 新增 / 消耗）；悬停四态按数据成因分派，缺数据显示 —；图例为带复选框的胶囊按钮（D64）；D39、契约 `docs/design/stats-redesign.md` |

---

## 二、数据模型

```
Account            账号元数据（不含令牌）
├─ id              不可变 uuid
├─ vendor          workbuddy | trae-cn | qoder-cn | huawei-codedao | doubao-work
├─ label           用户起的别名
├─ hint            脱敏标识（前 6 后 4）
├─ schedule        { hour, minute, jitter_minutes }
└─ last_error      最近一次失败原因（人话）

Credential         凭据（只在加密仓里）
├─ refresh_token   长效令牌
├─ access_token    短期令牌
├─ expires_at      access_token 过期时间
├─ platform_uid    平台用户 id（导入去重用，D19）
├─ device_id       Trae 必需（X-Device-Id）
├─ machine_id      授权时的设备标识
├─ device_key      Trae 续期用的设备私钥 PEM（D21）
├─ refresh_token_id Qoder 续期需要的令牌 id
├─ access_key      华为云码道 IAM 临时凭据（AK）
├─ secret_key      华为云码道 IAM 临时凭据（SK）
├─ security_token  华为云码道安全令牌（X-Security-Token）
├─ login_context   华为云码道续期用的 PKCE + DPoP 密钥对
├─ cookie          网页会话形态
├─ domain          WorkBuddy 鉴权域名 / Qoder 自定义端点
└─ user_agent      会话绑定的 UA（需原样回放时用）

VendorSnapshot     一次采样
├─ balance / checked_in_today / streak_days / daily_credit
├─ today_gain      与「今天之前最后一条」的余额差
├─ travel          { state, location, arrive_at, reward_credit, daily_limit_reached }
└─ note            平台原话或异常说明
```

**约定**：拿不到的数值一律 `null`，不写 0。`null` 与 `0` 在界面上是两种文案。
`streak_days` 是平台原值，仅留档；总览的「连签」由引擎按本机每日快照严格推算，
不使用该字段（见 `DECISIONS.md` D37）。

---

## 三、平台接口契约（五平台均已实机验证）

### WorkBuddy

| 动作 | 方法 / 路径 | 鉴权 |
|---|---|---|
| 换取接口令牌 | `POST https://copilot.tencent.com/v2/plugin/auth/token/refresh` | 头 `X-Refresh-Token` + `X-Auth-Refresh-Source: plugin` + `X-Domain` |
| 签到状态 | `POST https://<domain>/v2/billing/meter/checkin-activity-status` | `Bearer` |
| 领取签到 | `POST https://<domain>/v2/billing/meter/daily-checkin` | `Bearer` |
| 旅行状态 | `GET https://www.workbuddy.cn/activity/growth/buddy/travel/status` | `Bearer` |
| 领取旅行奖励 | `POST .../travel/claim` | `Bearer` |
| 派出 | `POST .../travel/depart` `{"location_id":1..4}` | `Bearer` |

三条不能踩的坑：

1. **签到域名不许硬编码**，以凭据里的 `domain` 为准（`copilot.tencent.com` 会 404）；
2. **旅行的域名与签到不同，且路径不带 `/v2`**；
3. **余额要从汇总接口取**：`checkin-activity-status` 的 `total_credits` 是本季活动累计得分，不是余额；
   余额取 `POST /billing/meter/get-user-resource-summary` 的 `data.TotalCredits`（字符串小数）。

签发令牌会**轮换**：每次刷新都返回新的长效令牌，必须回写，否则下次用不了。

### Trae CN

| 动作 | 方法 / 路径 | 鉴权 |
|---|---|---|
| 签到状态 | `POST https://api.trae.cn/trae/api/v2/ug/checkin_credits/status` | `Authorization: Cloud-IDE-JWT <token>` + `X-Device-Id` + `X-User-Region: CN` |
| 领取签到 | `POST .../checkin_credits/claim` | 同上 |
| 余额 | `POST /trae/api/v2/pay/ide_user_ent_usage` → `total_balance` | 同上 |
| 网页登录 | `https://www.trae.cn/authorization` + 本地回调 | PKCE |
| 换令牌 / 续期 | `POST /trae/api/v3/oauth/ExchangeToken` | 续期需 ECDSA P-256 设备签名（D21） |

坑：必须带真机 `X-Device-Id`，不一致返回业务码 9074；`X-User-Region: CN`
不能省。Trae 对「今天已领」重复 claim 仍返回成功，所以**先查 status 再 claim**。
身份：本机令牌的 JWT 没有 `sub`，用户 id 在 `data.id`。
网页明细：`POST https://www.trae.cn/trae/api/v1/pay/query_user_usage_group_by_session`，
只带 Cookie（不带 Authorization），只取 `www.trae.cn` / `trae.cn` 且 Path 覆盖接口的
Cookie，同名按主机专属优先去重（D65）。401 与 JSON 403 判登录失效；网关纯文本 403
「路由已封禁」是临时限流，按上游错误重试，不报凭据失效。

### Qoder CN

| 动作 | 方法 / 路径 | 鉴权 |
|---|---|---|
| 活动列表 | `GET https://qoder.com.cn/sash/api/v1/me/campaigns` | `Bearer` |
| 领取 | `POST .../campaigns/{campaignId}/claim` | `Bearer` |
| 余额 | `GET /sash/api/v2/me/usage`（各配额桶 `remaining` 之和） | `Bearer` |
| 网页登录 | `https://qoder.com.cn/device/selectAccounts?challenge=&challenge_method=S256&machine_id=&nonce=` | PKCE |
| 轮询令牌 | `GET https://openapi.qoder.com.cn/api/v1/deviceToken/poll?nonce=&verifier=&challenge_method=S256` | — |
| 续期 | `POST /api/v1/deviceToken/refresh` | `Bearer` |
| 身份 | `GET /api/v1/userinfo` | `Bearer` |

坑：签到是**活动制**，活动列表为空按「无签到活动」处理（`checkin_available=false`），
不重试不告警；不在窗口内则为「待签到」，同样不报错、不计入失败。
令牌不透明，身份只能问 userinfo。续期需要保存返回的 `refresh_token_id`。

### 华为云码道

| 动作 | 方法 / 路径 | 鉴权 |
|---|---|---|
| 福利 / 签到活动 | `GET https://snap-access.cn-north-4.myhuaweicloud.com/v1/ops/delivery?channel=DESKTOP` | `SDK-HMAC-SHA256`（AK/SK + `X-Security-Token`） |
| 领取签到 | `POST .../v1/ops/claim` `{campaignId, idempotentKey, channel}` | 同上 |
| 确认领取 | `POST .../v1/ops/confirm` `{userBenefitId}` | 同上 |
| 余额 | `GET .../snap-manager/v1/package/overview` → `all_credit_package.package_credit_remain` | 同上 |
| 身份 | `GET https://sts.cn-north-4.myhuaweicloud.com/v5/caller-identity` | 同上 |
| 网页登录 | `https://codearts.huaweicloud.com/portal/authorize` + 本地回调 | PKCE + DPoP |
| 换令牌 / 续期 | `POST https://sts.cn-north-4.myhuaweicloud.com/v1/oauth2/tokens` | `DPoP`（ES256 JWT，私钥在登录态里） |
| 网页身份 | `GET https://codearts.huaweicloud.com/portal/rest/me` | 网页 Cookie |
| 使用明细 | `GET https://codearts.huaweicloud.com/portal/promptcenter/v1/ops/credit/admin/usage?startDate=&endDate=&type=msg&page=&size=` | 网页 Cookie |
| 获取明细（活动分组） | `GET .../portal/promptcenter/v1/ops/credit/overview` | 网页 Cookie |
| 获取明细（发放记录） | `GET .../portal/promptcenter/v1/ops/credit/campaign/{campaignId}?pageNum=&pageSize=` | 网页 Cookie |

坑：凭据不是 Bearer，而是 IAM 临时凭据，必须逐请求签名；签名时 `host` 参与
规范化头但不重复发送。签到是**活动制**，`type == "USER_LOGIN"` 的那条就是
「每日签到领 50 积分」，按 `claimable` + `status` 判断，不按日期猜。

官方明细只存在于网页门户 BFF（`/portal/promptcenter/...`），IAM 签名访问这些
路径会 404。门户接口只认 Cookie，因此必须先在软件内完成一次网页登录：
`usage_ready` 才为 true，否则引擎退回本机签到记录。使用明细的 `page` 从 0 开始，
`lastTime` 是不带时区的本地时间（按本机时区解析）；消耗取 `creditCost`（正数，
转成负数入账）。获取明细先 `overview` 拿活动分组（`claimCount > 0` 才有发放），
再逐组取 `benefits`（`claimedAt` 为 UTC），按时间范围过滤后作为 `grant` 行。
门户 `/rest/me` 的 `userId` 与导入时保存的 `platform_uid`（以及 STS
`caller-identity` 的 `principal_id`）是同一套 id：网页登录成功时立即比对，
旧版本保存的登录态也会在首次加载明细时补全并比对；不一致时后端标记
`identity_mismatch`，界面不再据此提示登录，需要换号时到「账号导入」重新登录。

三条失败语义（D45，2026-12-02 修）：

1. **门户返回 HTML 登录页（200）或缺分页结构 → 登录态失效**，不能当成「官方 0 条」；
   后端标记失效；界面不在明细区放登录入口，需要时到「账号导入」重新登录。
2. **网关 400 + 非 JSON → 凭据失效**（IAM 过期只回 XML），触发「续期后重试一次」。
3. **签到状态查不到 = 采样失败**（快照返回错误、总览显示「签到失败」）；余额查不到
   只是缺值，留 `null` 并附说明。

续期优先重读本机客户端登录态，但**读到「客户端登录的是另一个账号」时必须回退到
该账号自己的 `refresh_token` + DPoP**，否则网页登录导入的账号会被永久卡死。

### 豆包工作（doubao-work）

| 动作 | 方法 / 路径 | 鉴权 |
|---|---|---|
| 查询额度与签到状态 | `POST /alice/ug/campaign/v3/detail/`，body `campaign_group_code` | Cookie（网页会话） |
| 额度汇总（包级） | `POST /alice/commerce/sale/subscription/quota/summary/` | Cookie |
| 额度包明细（发放） | `POST /alice/commerce/sale/subscription/quota_balance/detail/` | Cookie |
| 逐笔消耗 | `POST /alice/commerce/usage/timeline/`，body `{"page_size":20,"category":7}` | Cookie |
| 领取签到 | —（无可用接口） | — |

要点：

- 逐笔消耗取 `entries[].usage.quota_source.display_text`（`category=7` 活动赠送额度）。
  `category=3` 免费额度同一列写「免费」、没有数值，必须跳过，否则明细全是 0 元假行。
- 消耗接口**不校验 `a_bogus` / `msToken`**：实测删掉签名参数仍 `code=0`，纯 HTTP 可读（D53）。
  query 只需 `aid` / `device_platform` / `samantha_web` / `web_platform` 这组基础参数。
- 发放接口只给 `end_time`，发放日按「到期 − 30 天」反推，行内标注「按到期日推算」。
- 领取接口被风控挡（业务码 710010702），只能客户端手动签；`capabilities.checkin=false`，
  因此不进入自动调度（D52）。总览页的「客户端签到」按钮改为打开本机官方客户端；
  未检测到安装时只提示先安装，不打开官网（D57）。
- 网页登录直接打开账号登录页 `https://accounts.doubao.com/?next=%2Fchat%2F`：
  登录后会话 Cookie 仍落在 `doubao.com`，与上面的接口同域。直接开对话页时，
  未登录用户还要自己点右上角「登录」，所以入口不再用对话页。
- 官方只保留最近 30 天，界面最大范围与之一致。

---

## 四、错误分类（决定要不要重试）

| 类型 | 触发 | 是否重试 | 界面文案 |
|---|---|---|---|
| `AuthFailed` | 401/403、令牌过期、设备指纹不一致 | 否，需重新导入 | 「凭据失效，请重新导入」 |
| `NotEligible` | 账号不参与活动（Qoder 免费号） | 否，不告警 | 「当前账号不参与该活动」 |
| `AlreadyDone` | 今天已领（幂等） | 不适用 | 「今天已签」 |
| `Failed` | 5xx、429、未知业务码 | 是 | 带平台原话 |
| `Network` | 超时、连不上 | 是 | 「网络不通」 |

`NotEligible` 与 `Failed` 必须分开：前者重试一万次也没用，后者重试一次可能就好了。
混在一起会出现「明明正常却天天报红」。

---

## 五、双端互通（已实现）

**拓扑**：PC 服务端 + 手机客户端，局域网内直连，不经第三方。

安卓 App 有两种模式：

- **本机模式**：账号导入、签到、历史都在手机上；
- **连接电脑**：配对电脑后拉取电脑的账号与积分、请求电脑代签；
  凭据始终留在电脑，不跨设备（D15）。

华为云码道在安卓端只走「连接电脑」：手机可看余额、请求电脑代签；远程模式不显示
「积分明细」页，官方明细在电脑端查看。手机本机模式没有 Windows 客户端登录态、
没有手动令牌入口，也不支持网页登录，因此不能添加华为云码道账号（D44）。

```
手机                      PC
 │  GET  /api/ping         │  探测 + 版本
 │  POST /api/pair         │  提交 6 位配对码 → 换 session token
 │  GET  /api/state        │  账号 + 最新快照 + 汇总
 │  POST /api/checkin      │  { ids?: [] } → 结果列表
 │  GET  /api/sync/pull    │  账号元数据 + 快照 + 历史 + 活动（不含凭据）
 │  POST /api/sync/push    │  手机侧变更上行合并
```

**实现要点**：PC 侧 `apps/desktop/src-tauri/src/lan.rs` + `assets/lan.html`
（浏览器入口，编译期嵌入）；手机侧 `crates/ph-client` 与 `commands.rs` 的 remote 分支。

**配对持久化**：配对成功后 PC 发持久设备令牌，手机存本地，重启后自动重连；
配对码仍是 6 位、5 分钟有效、用一次即换新。手机浏览器入口保留，不装 App 也能用。

**安全要求与实际做法**：

| 要求 | 做法 |
|---|---|
| 只对内网开放 | 绑 `0.0.0.0`（多网卡），但每个连接先验来源 IP 是否私有网段，公网直接断开 |
| 配对码 | 6 位数字、5 分钟有效、**用一次即换新码** |
| session token | 32 字节随机 hex，只存 PC 内存（重启需重新配对），最多保留 16 台 |
| 只读模式 | `sync.allow_remote_checkin=false` 时 `/api/checkin` 返回 403 |
| 防重放 | **未做 HMAC**：token 仅在内网、仅 HTTP，且来源已被内网限制卡死；真要更强应该整体上 TLS，而不是加一层 HMAC |

**实测**（curl + 无头浏览器模拟手机）：错误码 400、无 token 401、配对拿 token、
`/api/state` 返回余额与今日进度、`/api/checkin` 对已签账号幂等返回 `alreadydone`。

**为什么不做云端**：凭据在 PC，签到必须在 PC 执行；上云等于把账号钥匙交给第三方，
而需求根本用不到跨网。

---

## 六、验收状态（截至 v0.28.1）

- [x] 当前基线：`cargo test --workspace` 293 项（另 2 条 perf 探针 `#[ignore]`）、
      桌面端 69 项、前端 271 项全绿；命名测试 10 项；`tsc --noEmit` 与 `vite build`
      通过（2026-12-15 复跑确认）
- [x] 前端 `tsc --noEmit` 零错误，`vite build` 成功
- [x] 桌面端启动、数据目录可创建、CLI 全链路闭环
- [x] WorkBuddy 真实账号端到端：签到、余额、旅行均跑通
- [x] Trae CN 真实账号端到端：状态 / 领取 / 余额均跑通（领取前预检，避免重复「成功」）
- [x] Qoder CN 真实账号端到端：活动查询 / 领取 / 余额均跑通（免费号实测可领）
- [x] 本机导入：WorkBuddy / Trae CN / Qoder CN / 华为云码道 / 豆包工作 五平台登录态解密与验证导入
- [x] 豆包工作真实账号：额度与签到状态读取、网页登录建号（按 uid 去重）实测通过（2026-12-05）；
      官方明细 14 笔消耗合计 208.97、5 个额度包合计 1000，与余额 793 相互印证；
      签到本身被官方风控挡（710010702），只能客户端手动签，不做代签
- [x] 华为云码道真实账号：IAM 签名请求、余额、每日签到状态、身份（`caller-identity`）
      与领取（+50 积分）均实测通过；续期优先重读本机登录态（2026-12-02）
- [x] 华为云码道官方明细：网页登录后读取「使用明细」（按消息翻页）与「获取明细」
      （活动分组 + 发放记录），真实账号实测返回 1 条消耗 / 2 条发放（2026-12-02）
- [x] 安卓 G4 兼容验证：`scripts\build-android.bat release --target aarch64` 成功，
      `versionName 0.21.1 / versionCode 21001 / targetSdk 36`，约 9.1 MB；华为图标与
      平台资源已打包；连接电脑可看余额 / 代签，手机本机模式不提供华为新增入口，
      远程模式不显示明细页（D44）。当前无安卓设备连接，真机安装与运行待补
- [x] 发布版体积：最新 Windows 便携包 6.1 MB（安装包 2.6 MB）；最近 Android 包约 9.3 MB
- [x] 安卓出包，并在模拟器上验证安装与启动
- [x] Redmi K80 Pro / Android 17 真机验证（targetSdk 36 后可连局域网）
- [x] 安卓 App 配对电脑、远程查看与远程签到真机跑通
- [x] 自动更新：v0.5.0 已发布 Release，能读到最新版本；检查 / 下载 / 镜像源配置均已落地；
      Windows 安装版已改为静默覆盖并自动重启（G7）
- [x] 卸载清理：NSIS 钩子 + 默认删除 / 勾选保留，隔离目录验证通过
- [x] 数据目录跟随安装目录：旧数据迁移、清空旧位置、删除/保留清理均验证
- [x] 安卓后台签到：WorkManager 任务注册成功，APK 内 JNI 符号与 4 个 Kotlin 类校验通过；真机按验收步骤确认
- [x] 积分与明细自动刷新：3 个单元测试覆盖关闭 / 间隔边界 / 自定义间隔；刷新同时覆盖余额与明细；全量测试与前端构建通过
- [x] Trae CN / Qoder CN 网页登录：授权页打开、回调 / 轮询、换令牌与续期均跑通（D21）
- [x] 同一账号跨导入方式去重：用真实数据副本验证「本机 + 网页」两条 → 导入后合并为一条
- [x] 图标体系：应用图标（exe / 任务栏 / 托盘 / 侧栏 / 启动页 / favicon / Android）、
      平台 logo、积分单位图标全部落地；前端 20 项资产测试与 `gen-app-icons.py --check` 通过
- [x] 图标清晰度与对齐：桌面/任务栏图标从 256px 母图缩小；积分图标基线对齐，
      视觉中心与数字一致（含手机页）
- [x] 单实例：重复启动只保留一个进程，第二次唤起并置前已有窗口（含托盘最小化），
      `scripts/test-single-instance.ps1` 实测第二个进程 0.2 秒退出
- [x] 安卓包重打到 0.11.0：versionName 0.11.0 / versionCode 11000 / targetSdk 36 /
      arm64-v8a / 8.3 MB，`apksigner verify` 通过
- [x] 防火墙：安装时按程序自动放行（仅本地子网）；安装包实测写入
      `PointHub LAN`，手机访问通过，原地升级不弹 UAC
- [x] 安卓应用内安装：验收专用包真机走通检查 → 下载 → 授权 → 系统安装器覆盖安装
- [x] 安卓凭据仓 Keystore：旧 AES 仓覆盖安装自动迁移，重启后仍可签到；
      系统密钥丢失时不阻塞启动（单元测试覆盖，真机未模拟系统恢复）
- [x] 安卓应用内安装更新：真机走通 检查 → 下载 → 授权「安装未知应用」→ 系统安装器
      覆盖安装 → 数据保留；release APK 含安装权限、FileProvider 与安装器类
- [x] 0.12.0–0.16.0：正式包、设置页改造、签到修复、最近活动弹窗、更新内容卡片、
      签到金额兜底等；逐版内容与测试基线见 `CHANGELOG.md`。

- [x] 0.17.0：明细/补拉锁外执行与并发翻页；统计只补有数据月份、事件按平台/区间过滤；
      年度图中间月桥接；刷新与自动刷新统一为余额 + 明细；WorkBuddy 套餐按真实额度与
      实际使用量补发；workspace 181 / 前端 143 通过

- [x] 0.18.0–0.21.1：逐版内容、产物与测试基线见 `CHANGELOG.md`；当时能力基线为四平台、
      统计页月度 / 年度曲线、安卓双模式、本机导入与网页登录、自动更新。

- [x] 0.22.0：华为云码道接入（签到 / 余额 / 官方明细）、网页账号与导入账号强校验、
      安卓「连接电脑」兼容边界、接入新平台技能；Windows 便携 + 安装包，不出 APK。

- [x] 0.22.1（PATCH）：华为云码道续期不再被本机登录态绑死、签到查不到即采样失败、
      网页登录态失效不再冒充「没有记录」；启动不等网络且首帧不闪加载页；账号页副标题
      改为状态；WorkBuddy 授权页改走 `workbuddy.cn`；明细页常驻显示网页登录时间。
      workspace 270 / 桌面端 28 / 前端 252；Windows 便携 + 安装包，不出 APK。

- [x] 0.23.0（MINOR）：新增「启动时最小化」（仅开机自启那一次）与「托盘左键动作」
      （单击 / 双击）；三项启动设置默认改为「开 / 开 / 双击」；修正开机自启写入
      （预览版只许关不许开、正式版幂等重写路径、锁竞争时不误删）。CI 首次全绿。
      workspace 275 / 桌面端 31 / 前端 256；Windows 便携 + 安装包，不出 APK。

- [x] 0.24.0（MINOR）：华为门户 **200 + 空响应体**判为登录态失效（不再冒充「无法识别」），
      明细页据此显示「重新登录」；新增网页会话保活（每 20 分钟轻量访问一次门户，
      失效只在日志记一次）；明细读取失败补进当日日志。
      workspace 279 / 桌面端 35 / 前端 256；Windows 便携 + 安装包，不出 APK。

- [x] 0.25.0（MINOR）：豆包工作接入官方额度明细（逐笔消耗 + 额度包发放，纯 HTTP 可读）；
      通知只在有动作时发，不能代签的平台退出自动调度；五个平台图标统一 256×256；
      导入入口文案统一为「网页登录 / 登录并添加账号」。
      workspace 289 / 桌面端 40 / 前端 258；Windows 便携 + 安装包，不出 APK。

- [x] 0.26.0（MINOR）：一次登录改造完成——五个平台都在应用内登录窗口完成，导入即拿
      令牌与网页会话；登录入口统一到「账号导入」；重复导入先询问；豆包直连账号登录页。
      Windows 安装版无感更新（静默覆盖 + 自动重启）。
      workspace 290 / 桌面端 54 / 前端 266；Windows 便携 + 安装包，不出 APK。

- [x] 0.27.0（MINOR）：桌面与开始菜单快捷方式改用中文名「积分枢纽PointHub」，内部
      `productName` 不变；豆包工作的「客户端签到」按钮改为打开本机官方客户端（未安装
      只提示，不发签到请求）；连接电脑模式只提示到电脑上操作。
      workspace 290 / 桌面端 65 / 前端 269；Windows 便携 + 安装包，不出 APK。

- [x] 0.27.1（PATCH）：更新页按运行形态分流并补齐可见反馈——检查更新返回预览 / 安装 /
      便携形态，预览版不静默覆盖；安装包流式下载并推送进度事件；设置页显示进度条、
      百分比与开始 / 完成 / 失败提示；新增「运行安装包」白名单命令（D59）。
      workspace 291 / 桌面端 68 / 前端 271；Windows 便携 + 安装包，不出 APK。

- [x] 0.28.0（MINOR）：产物改名并写进架构（D60）——本地
      `积分枢纽PointHub-v<版本>-<架构>-setup.exe` / `…-portable.zip`，发布副本 ASCII 名
      集中在 `dist\release\`；便携版改 zip（exe + README + LICENSE）；更新器只认
      `-<架构>-setup.exe` / `-<架构>.apk`；0.28.0 的 Release 额外带旧名
      `PointHub_v0.28.0_Setup.exe` 兼容旧更新器（仅一次）。
      workspace 293 / 桌面端 69 / 前端 271 / 命名 12；Windows 便携 zip + 安装包，不出 APK。

- [x] 0.28.1（PATCH）：发布流程简化，不改运行时代码。Release 直接上传 `dist\` 的中文名
      资产，取消 `dist\release\` ASCII 副本与 `-LegacySetup` / `-LegacyAlias`；自检按
      `-<架构>-<类型>` 后缀匹配远端资产；README 按 GitHub 主流结构重排。
      workspace 293 / 桌面端 69 / 前端 271 / 命名 10；Windows 便携 zip + 安装包，不出 APK。

- [x] 2026-12-17 四次验收修复（D70）：悬浮胶囊展开闪烁根治——窗口固定 360×512 永不
      resize；收起态由 16ms 光标轮询 + `set_ignore_cursor_events` 让胶囊外透明区点击穿透，
      按住左键不切穿透，展开态整窗接收鼠标；贴边只做 `SWP_NOSIZE` 位置夹紧；面板投影
      直接画在面板上，删除 `windowExpanded` / 延时投影 / `ball_frame` 缩放逻辑。
      workspace 300（另 2 ignored）/ 桌面端 85 / 前端 295 / 命名 10。
- [x] 2026-12-17 三次验收修复（D69）：悬浮胶囊展开改用单次 Windows 原生 `SetWindowPos`
      原子提交位置与尺寸，面板外投影等窗口放大后再显示；关闭按钮清零默认内边距并让 ×
      居中。workspace 300（另 2 ignored）/ 桌面端 85 / 前端 294 / 命名 10。
      （其中展开闪烁方案已被 D70 取代。）
- [x] 2026-12-17 验收修复（D67）：重建主窗口用 URL 参数首帧恢复上次页面不闪总览；快捷方式
      迁移只处理目标含 `pointhub.exe` 的 `.lnk`，同名用户快捷方式保留；标题栏改用 20px
      `BRAND_ICON`；自动刷新档位关闭时置灰禁用不隐藏；Trae 网页明细改走 `api.trae.cn`
      并同步 Cookie 过滤；悬浮胶囊透明底、尺寸 304×100 / 360×512、磨砂玻璃 + 金币嫩叶
      徽章 + 玉色环心并修复展开面板横向溢出。
- [x] 2026-12-17 未发版（本轮 9 项改动，分组提交）：组 1 窗口与托盘（关闭到托盘销毁
      WebView2、托盘左键拆两项、右键菜单精简、关闭窗口时分段确认，D62）；组 2 自动刷新
      拆分（余额默认 1 分钟、明细默认 30 分钟，各自开关与档位，后台常驻，D63）；组 3
      界面小改（标题栏软件名左侧加品牌图标、统计页图例改胶囊复选按钮，D64）；组 4
      Trae 网页登录态（网关 403 与登录失效分离、Cookie 按 api 域名去重、文案更新，D65 / D67）；
      组 5 悬浮球重做为能量胶囊并预留 `ball.skin` 多造型切换（D66，A/C/D 方案见
      `docs/design/ball-skins.md`）。workspace 299（另 2 ignored）/ 桌面端 79 / 前端 283 / 命名 10；9 项改动与 6 个验收问题全部修复，待复验。

---

## 七、下一步（按优先级）

0.28.x 只改打包与更新器识别规则，没有新增业务功能。下面还剩两项：

1. **WorkBuddy 历史套餐期精确补发**：接口只返回最近一期剩余 / 已用，历史期按全额近似；
   接口能力允许时再接入。
2. 安卓 0.19.0–0.28.1 按发布要求不出包（只发 Windows，最新正式 APK 仍是 0.18.1）；
   下次发安卓时先升版本再按 `docs/ANDROID.md` 重打（`--target aarch64`），并补真机验证。
   维护前先看 `progress.md` 与 `DECISIONS.md`。

> 完整更新链路（0.28.0 → 0.28.1）已于 2026-12-17 由用户手动验证通过。
> 0.28.0 之前的版本只认 `_Setup.exe`，需先装 0.28.0 的 Release，再升 0.28.1。

> Qoder CN 官方明细已收口（原列为待办）：令牌即可读 `credits-heatmap` 每日消耗合计；
> 网页登录后经 Cookie + CSRF 读按对话流水与官方发放；无网页登录态时获得记录由本机签到补齐。
