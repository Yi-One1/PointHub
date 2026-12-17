# 项目进展交接（progress）

> 给新对话看的当前快照：只写结论与可验证事实，逐版历史见 `CHANGELOG.md`，需求与验收基线见
> `docs/SPEC.md`，决策理由见 `DECISIONS.md`。
> 最后更新：2026-12-17（v0.29.0 已收尾并发布），当前版本 **v0.29.0**（MINOR）。
> 测试基线：`cargo test --workspace` **300**（另 2 条 perf 探针 `#[ignore]`）/
> 桌面端 **85** / 前端 `npm test` **295** / 命名测试 **10**；
> `tsc --noEmit`、`npm run build` 通过。

- 仓库：<https://github.com/Yi-One1/PointHub>
- 最新发布：<https://github.com/Yi-One1/PointHub/releases/tag/v0.29.0>

## 当前状态

- **v0.29.0（MINOR，2026-12-17，已发布）**：Windows 便携 zip + 安装包；安卓仍只发 0.18.1。
  本轮从 2026-12-17 的 9 项需求出发，经多轮验收修复后落地，核心内容：
  - **悬浮胶囊 B 方案「能量胶囊」**：276×72 横向磨砂玻璃胶囊，金币嫩叶徽章、完整千分位
    数值、玉色环心进度环；展开为 332×398 账户卡片，标题右侧显示待签数/「今日已全部完成
    签到」，关闭按钮 × 居中，底部按钮已删除。窗口固定 **360×512** 永不 resize，收起态
    透明区点击穿透（D66 / D68 / D70）。
  - **悬浮胶囊与托盘动作可配置**：悬浮胶囊单击/双击分为无操作 / 展开收起卡片 / 打开软件
    界面（默认展开收起、打开软件界面，单击延后 260ms 仲裁双击）；托盘左键分为单击/双击
    两项（默认无操作 / 打开软件界面）；关闭窗口行为分为隐藏到托盘 / 退出程序（切退出程序
    有二次确认）；托盘右键菜单精简为一键签到 / 打开软件界面 / 灰显版本号 / 退出（D62 / D68）。
  - **窗口与内存**：关闭窗口隐藏到托盘时销毁主窗口 WebView2；重新打开重建并首帧恢复上次
    页面，重启默认总览（D62 / D67）。
  - **自动刷新拆分**：余额默认开 1 分钟（30 秒 / 1 分钟 / 5 分钟 / 10 分钟），明细默认开
    30 分钟（10 分钟 / 30 分钟 / 1 小时 / 2 小时）；各自开关、后台常驻，关闭时档位显灰
    禁用（D63 / D67）。
  - **界面与观测**：标题栏 20px 品牌图标；统计页曲线图例改胶囊复选按钮（D64 / D67）；
    关键操作写入 `logs/ops.log`，预览终端 `[操作]` 绿色摘要 + `[运行]` 去重日志（D65）。
  - **修复**：Trae 网页明细域名改为 `api.trae.cn`（原 `www` 被网关纯文本 403「路由已封禁」，
    不是限流，D65 / D67）；`show_main` 异步投递修复卡死（D68）；快捷方式迁移只处理目标含
    `pointhub.exe` 的 `PointHub.lnk`（D67）；悬浮胶囊展开闪烁以固定窗口 + 点击穿透根治（D70）。
  - **未做但已记录**：悬浮胶囊 A 嫩芽灵宠 / C 积分小管家 / D 能量星环方案与多造型切换
    约定保存在 `docs/design/ball-skins.md`；`Settings.ball.skin` 字段默认 `capsule`。
- **历史版本**：0.19.0–0.28.1 逐版说明见 `CHANGELOG.md`。0.28.0 改为中文名产物与便携
  zip；0.28.1 简化 Release 上传并取消 ASCII 副本；0.28.0 前安装版需先升 0.28.0 再到最新版。
- **一次登录（0.26.0，已验收）**：五个平台都用应用内登录窗口，登录入口只在「账号导入」；
  Trae / Qoder / 华为同时拿网页会话，豆包直接登录网页拿会话。
- **Android 最新正式 APK 仍是 0.18.1**：0.19.0–0.29.0 只发 Windows；0.28.0 曾本机试打
  arm64 包仅验收、未上传。下次发安卓先升版本，按 `docs/ANDROID.md` 重打并补真机验证。
- 没有其它已知的用户可感知缺陷；下面是关键决策摘要与未完成待办。

## 一、关键决策摘要（详见 DECISIONS.md）

1. **固定悬浮窗 + 点击穿透根治展开闪烁（D70）**：透明 WebView2 窗口只要 resize 就会整窗
   闪一下；`open_ball` 直接按 360×512 建窗，展开/收起绝不 resize，贴边只做
   `SetWindowPos(..., SWP_NOSIZE)` 夹位置；收起态 Rust 16ms 轮询光标 + `set_ignore_cursor_events`
   让胶囊外透明区穿透，按住左键不切穿透避免打断拖动；展开态整窗接收鼠标。
2. **悬浮胶囊动作与展开卡片（D66 / D68）**：`BallSettings.single_click` / `double_click`
   （none / toggle / open，默认 toggle / open），单击 260ms 仲裁双击；`show_main` 用异步命令
   投递到主线程事件循环，禁止在 WebView2 回调里同步重建主窗口；展开卡片删底部按钮。
3. **窗口销毁与恢复（D62 / D67）**：关闭到托盘销毁主窗口 WebView2 释放占用；重建时把上次
   页面编码进 URL（`page` / `settings`），前端首帧同步恢复；重启默认总览。
4. **托盘与关闭窗口行为（D62）**：托盘单击/双击独立分段设置（默认无操作 / 打开软件界面），
   关闭窗口分段设置（默认隐藏到托盘，切退出程序二次确认），右键菜单四项且版本号灰显；
   旧 `tray_click` 自动迁移。
5. **自动刷新拆分（D63）**：余额与明细各自开关与间隔，后台常驻（主界面不可见也运行），
   默认 1 分钟 / 30 分钟；旧 `auto_refresh_minutes=0` 迁移为两项都关；手动刷新仍两者一起刷。
6. **Trae 网页明细（D65 / D67）**：官方明细请求 `api.trae.cn`，Cookie 只取 `api.trae.cn` /
   `trae.cn` 父域并去重；网关 403 纯文本按上游错误处理而非登录失效，403 文案不断言限流；
   登录探针不因非 Auth 错误拒绝保存新 Cookie。
7. **操作日志（D65）**：`logs/ops.log` 只记摘要，不含令牌/密码；预览脚本突出 `[操作]` 并
   对非操作 `[运行]` 日志 3 秒内同文件同内容去重。
8. **快捷方式迁移（D67）**：只处理目标含 `pointhub.exe` 的 `PointHub.lnk`，保留用户自命名
   的脚本快捷方式（如 `PointHub`）。
9. **统计页图例（D64）**：改为带边框胶囊按钮 + 复选框标记，只改统计页，总览与平台弹窗复用
   的 TrendLegend 不动。
10. **版本与产物**：SemVer 2.0.0；发版前跑全量测试与 `verify-release.ps1`。产物直接使用
    `dist/` 中文名，命名规则集中在 `scripts/lib/artifact-names.ps1`；0.28.0 之前安装版先升
    0.28.0 再升最新版。
11. **更新按运行形态分流（D59）**：预览版只下载不静默安装；安装版静默覆盖 + 自动重开；
    便携版手动替换；下载流式推送进度，运行安装包白名单限定 updates 目录。
12. **既有核心约定**：一次登录＝应用内窗口不退回系统浏览器（D56）；登录入口只在「账号
    导入」（D55）；重复导入先询问（D54）；平台身份只认唯一 id（D30）；通知只在有动作时
    发（D52）；豆包不代签（D53 / D57）；快捷方式中文名、内部产品名不变（D58）；明细缓存
    优先（D31 / D33）；网络 IO 不持引擎锁（D32）；数据目录跟随安装目录（D20）；仓库保持
    MIT 协议，参考开源项目只借思路不抄 GPL/AGPL/MPL 代码。

## 二、未完成的待办

- [ ] **验证 0.28.1 → 0.29.0 安装版更新链路**：发布后由用户在已安装 0.28.1 的机器上手动
      点更新，确认拿到 `积分枢纽PointHub-v0.29.0-x64-setup.exe`、进度条、静默覆盖并重开。
- [ ] **Android 0.19.0–0.29.0 未出包**：最新正式 APK 仍是 0.18.1；下次发安卓先升版本、
      按 `docs/ANDROID.md` 重打、补真机验证。
- [ ] **悬浮胶囊其它造型**：A 嫩芽灵宠 / C 积分小管家 / D 能量星环暂不做，方案与切换约定
      见 `docs/design/ball-skins.md`，以后需要时再接 `Settings.ball.skin`。
- [ ] **真机 / 双机验证欠账**：安卓真机安装与连续多日签到、断网补签、跨设备 `sync_merge`、
      局域网端到端；目前多数只有单测或模拟验证。
- [ ] **托盘与开机静默实机验证**：托盘单击/双击、关闭窗口行为、真实重启后的开机自启仍需
      每轮发版前手动抽验（本轮 0.29.0 验收已覆盖托盘与胶囊主要路径）。
- [ ] **华为会话保活未跑满 24h**：观察 `logs/*.log` 里「网页登录态已失效」的间隔；若仍失效，
      下一步是隐藏 WebView 复用会话静默重登（成本高一个量级）。
- [ ] **华为签到凭据只有 1 天有效期**：需要定期换新；该平台长期价值存疑，若削减平台它是
      第一候选（删除时要处理旧 `accounts.json` 里的 `huawei-codedao`）。
- [ ] **华为「获取明细」bonus 分页**：需要 `cftk` CSRF 头，当前网页登录态没有该 Cookie；
      活动发放已覆盖签到 / 新人福利等主要来源。
- [ ] **豆包明细只有最近 30 天**：官方页只留 30 天，界面最大范围与之一致；更长需求只能靠
      本地缓存逐日累积。
- [ ] **豆包发放时间是推算值**：接口只给 `end_time`，按「到期 − 30 天」反推；官方以后给
      发放时刻时应改为直接用官方值。
- [ ] **WorkBuddy 历史套餐期按全额近似**：上游只返回最近一期 remain / used（D34）。
- [ ] **`snapshot_all` 仍在锁内**：手动刷新与手机代刷仍在持有引擎锁时 `await` 全量网络
      采样（启动路径已不持锁，D47）；仍感卡顿时再拆。
- [ ] **统计页第二档性能（已观测，暂不立项）**：6 账号 × 每天 4 次刷新实测 58.8 ms，
      已越过 50 ms 拦截线、未到 150 ms 立项线；判据仍是「任一命令 > 150 ms 或切月掉帧」。
- [ ] **本机注册表可能残留旧值**：`HKCU\...\Run` 的 `PointHub` 若仍指向
      `target\debug\pointhub.exe`（0.23.0 之前预览版写坏的），装上正式版并启动一次会被幂等
      重写纠正；想立刻清掉就删该值。

## 三、路径与命令

| 项 | 值 |
|---|---|
| Windows 正式包 | `dist/积分枢纽PointHub-v<版本>-x64-setup.exe`（安装）+ `…-portable.zip`（便携） |
| 历史版本包 | `dist/历史版本/`（全部保留，不删除） |
| Release 资产 | 直接上传 `dist/` 中文名文件；GitHub 过滤中文前缀后线上名为 `PointHub-v…` |
| 命名规则 | `scripts/lib/artifact-names.ps1`（打包、自检、安卓复制共用） |
| 数据目录 | 发行版 `<exe 所在目录>\data`；预览默认复制已安装数据到 `dist\preview-clone\data`（D20） |
| 操作日志 | `<数据目录>\logs\ops.log`（关键操作摘要） |
| 网页登录数据 | `data/web-login/<vendor>/`（每个平台独立） |
| 局域网地址 | `http://<PC 内网 IP>:47821`，配对码见设置页 |
| 预览启动 | 运行 `1. 一键启动预览.ps1`（默认已安装数据副本；`-Refresh` 重克隆；关终端即退软件） |
| Windows 打包 | `pwsh -File scripts/build-windows.ps1 -Installer`；`-SkipTests` 跳过重复测试 |
| 安卓打包 | `scripts\build-android.bat release --target aarch64`（需 `ANDROID_HOME` / `JAVA_HOME`；脚本用 pwsh） |
| 版本同步 | `pwsh -File scripts/sync-version.ps1`（含 package-lock.json） |
| 前端测试 | `cd apps\desktop\ui; npm test`（295 项） |
| Rust 测试 | `cargo test --workspace`（300 项，另 2 条 perf 探针需 `--ignored`） |
| 桌面端测试 | `cd apps\desktop\src-tauri; cargo test`（85 项） |
| 命名测试 | `pwsh -File scripts/tests/artifact-names.tests.ps1`（10 项） |
| 前端构建 | `cd apps\desktop\ui; npm run build` |
| 发布自检 | `pwsh -File scripts/verify-release.ps1`；`-Remote` 按后缀匹配 Release 资产并比哈希 |
| CI | `.github/workflows/test.yml`：Rust workspace + 前端测试与构建（不含桌面端/安卓）；推送 `main` 即跑 |
| 排障 | `phctl doctor` / `phctl status --data-dir <目录>`；日志在 `logs/` |
| 推送 | `git push origin main`；若 HTTPS 代理拦截，用 SSH：`git push git@github.com:Yi-One1/PointHub.git main` |

## 四、隐私与仓库卫生

- 仓库只跟踪源码、文档、设计图与项目内技能；无 exe / apk / 数据文件 / 日志 / 凭据。
- `AGENTS.md` 是本机规则文件，**不入库**；`dist/`、`target/`、`src-tauri/gen/`、
  `node_modules/`、`.trae/`、`.workbuddy/`、`用户提供的文件/`、`GitHub上的参考项目/`、
  `scripts/dev/`、`debug.log`、`device.json`、`logs/` 均已忽略。
- 用户真实账号数据只在本机 `data/`，永远不会被提交；截图同理不入库。
- 文档里不写本机绝对路径、账号昵称、Cookie、令牌与私钥；测试夹具只用假值。
- 每次发布前体检：`git status` 干净、`git ls-files` 无 `vault.bin` / `data/` / `.log` /
  `.png` 等运行产物；`git diff --check` 无空白错误；`.cargo/config.toml` 等配置文件无本机路径。

## 五、接手时的第一件事

1. 先看本文件的「当前状态」与「未完成的待办」。
2. 改代码前跑一遍全量测试，确认基线（300 / 85 / 295 / 10）。
3. 改完按组验收：代码 + 测试 → 文档 → 本地 commit → 用户验收 → 下一组。
4. 发版前按 SemVer 判定并写进提交信息；打包后先 `verify-release.ps1` 再上传。