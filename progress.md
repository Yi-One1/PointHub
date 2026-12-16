# 项目进展交接（progress）

> 给新对话看的当前快照：只写结论与可验证事实，过程细节见 `CHANGELOG.md` /
> `docs/SPEC.md` / `DECISIONS.md`。
> 最后更新：2026-12-17（更新链路已手动验证），当前版本 **v0.28.1**（已发布）。
> 测试基线：`cargo test --workspace` **293**（另 2 条 perf 探针 `#[ignore]`）/
> `apps/desktop/src-tauri` **69** / `apps/desktop/ui` `npm test` **271**；
> `npm run build` 通过；命名测试 `scripts/tests/artifact-names.tests.ps1` 10 项。

- 仓库：<https://github.com/Yi-One1/PointHub>
- 最新发布：<https://github.com/Yi-One1/PointHub/releases/tag/v0.28.1>

## 当前状态

- **0.28.1 发布流程简化（2026-12-15，已发布）**：PATCH，只改打包、自检与文档。
  Release 直接上传 `dist\` 中文名产物，取消 `dist\release\` ASCII 副本与
  `-LegacySetup` / `-LegacyAlias`（D61）；README 按 GitHub 主流结构重排。
  运行时代码与数据结构未变。
- **0.28.0 打包改名（2026-12-15，已发布）**：本地产物改为
  `积分枢纽PointHub-v<版本>-<架构>-setup.exe` / `…-portable.zip`；便携版从单 exe
  改为 zip（exe + README + LICENSE）；更新器只认 `-<架构>-setup.exe` / `-<架构>.apk`；
  0.28.0 的 Release 额外带一个旧名 `PointHub_v0.28.0_Setup.exe` 兼容旧更新器（仅一次）。
- **预览入口改为 PowerShell（2026-12-13，开发工具）**：`1. 一键启动预览.ps1` 取代 `.bat`；
  中文提示、启动前关闭旧实例、终端实时显示日志、关终端即退软件、软件退出即关终端。
- **0.27.1 已收尾**：修复「设置-更新点更新没反应」——按运行形态分流、下载流式进度、
  预览版不静默覆盖、下载后可「运行安装包」（D59）。只发 Windows 包。
- **一次登录改造 G1–G7 全部完成并验收通过**：五个平台都用应用内登录窗口，导入账号时
  一并拿到官方明细要的令牌与网页会话；登录入口只在「账号导入」。
- **0.27.0 的 G8 / G9 已完成并验收通过**：豆包「客户端签到」打开官方客户端；
  桌面与开始菜单快捷方式改用中文名。
- **千问办公不接入**：已确认官方没有每日积分签到，无代码改动。
- **Android 最新正式 APK 仍是 0.18.1**；0.19.0–0.28.1 只发 Windows。0.28.0 在本机
  试打了 arm64 APK（仅验收，不进 Release）。下次发安卓前先升版本、
  按 `docs/ANDROID.md` 重打并补真机验证。
- 没有其它已知的用户可感知缺陷；下面是「已完成」「关键决策」「未完成的待办」。

## 一、已完成的事项

### 0.28.1（2026-12-15，PATCH）

- **取消 ASCII 发布副本**：GitHub 上传时会过滤资产名里的中文前缀，线上名变成
  `PointHub-v…`；更新器按后缀匹配，下载与升级不受影响。`dist\` 里的文件直接上传。
- **删除一次性兼容逻辑**：`-LegacySetup` / `-LegacyAlias` 移除，0.28.0 的旧名包
  已发过，不再生成。
- **自检改后缀匹配**：`verify-release.ps1 -Remote` 按 `-<架构>-<类型>` 找远端资产。
- **README 重排**：徽章 + 功能 + 下载安装 + 快速开始 + 构建 + 文档 + 许可。
- **测试与产物**：workspace 293 / 桌面端 69 / 前端 271 / 命名 10 全通过；
  Windows 便携 zip + 安装包，不出 APK。运行时代码未改。

### 0.28.0（2026-12-15，MINOR）

- **产物改名**：本地 `积分枢纽PointHub-v<版本>-<架构>-setup.exe` /
  `…-portable.zip`，命名只在 `scripts/lib/artifact-names.ps1` 一处维护，
  架构按构建机推导（x64 / arm64）。旧名 `积分枢纽PointHub_v<版本>.exe` 与
  `_Setup.exe` 不再产出。
- **便携版改 zip**：内含 `pointhub.exe`、`README.txt`（版本与架构已填）、`LICENSE`，
  无外层目录；首次运行仍在同目录生成 `data\`。
- **更新器只认新名**：Windows 取 `-<架构>-setup.exe`，安卓取 `-<架构>.apk`；
  便携 zip 与一次性旧名包都不参与自动更新；旧名安装包不会被静默安装。
- **一次性兼容包**：0.28.0 的 Release 额外上传 `PointHub_v0.28.0_Setup.exe`，
  给 0.28.0 之前出厂、只认 `_Setup.exe` 的更新器；后续版本不再提供。
- **自检与测试**：`verify-release.ps1` 增加 zip 内容、远端资产哈希、旧名兼容包检查；
  新增命名单元测试；workspace 293 / 桌面端 69 / 前端 271 全通过。
- **安卓构建链修复**：`build-android.bat` 改用 `pwsh`（5.1 会继承 PS7 模块路径、
  找不到 `Get-FileHash`）；`unminimize()` 加 `#[cfg(desktop)]`，移动端可编译。

### 0.27.1（2026-12-06，PATCH）

- **修「点了更新没反应」**：检查更新返回运行形态（预览 / 安装 / 便携），设置页据此
  说明后续动作，不再下载完只留一行灰字。
- **下载可见**：安装包改为流式下载并推送 `ph://update-progress`，界面显示进度条、
  百分比与已下载 / 总大小；开始、完成、失败都有提示。
- **安全出口**：预览版永远不静默覆盖正式安装；新增「运行已下载安装包」命令，
  只允许启动 updates 目录内的 `.exe`。

### 0.27.0（2026-12-06，MINOR）

- **快捷方式中文名（G9）**：桌面与开始菜单显示「积分枢纽PointHub」，内部
  `productName` 保持 `PointHub`，安装目录、卸载项与无感更新路径不变（D58）。
- **豆包客户端签到（G8）**：总览按钮可点击，打开本机官方客户端，由用户点「立即签到」；
  未安装只提示，不发签到请求（D53 / D57）。
- 文档、版本、发布收口。

### 0.26.0（2026-12-06，MINOR）

- **一次登录**：五个平台都在应用内登录窗口完成；四个 OAuth 平台拿可续期令牌，
  Trae / Qoder / 华为同时拿网页会话；豆包直接登录网页拿会话。
- **登录入口统一到「账号导入」**；明细区不再二次登录。
- **重复导入同一账号先询问**：用新登录信息更新，还是保留原来的；未回答按保留旧凭据。
- **保留策略**：豆包每次从干净窗口开始（方便换号）；其它四个平台保留最近登录态。
- **Windows 安装版无感更新**：点「更新」后自动下载 `_Setup.exe`、静默覆盖并重新打开；
  便携版与未知安装目录退回手动替换（G7 / D08）。

### 0.25.0（2026-12-05，MINOR）

- 豆包工作接入官方额度明细（逐笔消耗 + 额度包发放，纯 HTTP 可读）。
- 通知只在有动作时发；不能代签的平台退出自动调度。
- 五个平台图标统一 256×256；导入入口文案统一为「网页登录 / 登录并添加账号」。

### 更早

- 0.22.0–0.24.0：华为云码道接入、续期修正、网页会话保活；0.19–0.21：安卓与启动优化。
- 逐版说明见 `CHANGELOG.md`；需求逐条对照见 `docs/SPEC.md`。

## 二、关键决策（摘要，详见 DECISIONS）

1. **更新按运行形态分流**（D59）：预览版只下载不静默安装；安装版静默覆盖 + 自动重开；
   便携版手动替换。下载流式推送进度，运行安装包白名单限定 updates 目录。
   更新器只认 `PointHub-v<版本>-<架构>-setup.exe` / `-<架构>.apk`（D60）。
2. **一次登录 = 应用内窗口，不退回系统浏览器**（D56）：四个 OAuth 平台拿令牌，豆包直接
   登录网页拿会话；导入时一次完成，明细区不再二次登录。
3. **登录入口只在「账号导入」**（D55）；重复导入同一账号先询问，未回答按保留旧凭据（D54）。
4. **豆包每次干净窗口，其它平台保留登录态**（D54）：豆包汇报废窗口方便换号。
5. **两套凭据**：OAuth 令牌可续期；网页 Cookie 会过期，各平台按自己的方式续期 / 保活。
6. **平台身份只认唯一 id**：昵称只做展示，不参与账号合并（D30 / D29）。
7. **通知只在有动作时发**；不能代签的平台不进自动调度（D52）。
8. **豆包不代签**：「客户端签到」= 打开官方客户端，未安装只提示（D53 / D57）。
9. **快捷方式中文名、内部产品名不变**（D58）：避免安装目录与无感更新路径漂移。
10. **明细缓存优先**（5 分钟软过期），一个刷新入口同时刷余额与明细（D31 / D33）。
11. **网络 IO 不持引擎锁**（D32）；连签按本机每日快照严格推算（D37）。
12. **双端形态**：Windows Tauri + Android APK，一套 React UI；局域网直连、不同步凭据
    （D01 / D02 / D03 / D15）。
13. **更新来源**：查 GitHub Releases；不接 `tauri-plugin-updater`（D08）。
14. **本机导入只读客户端登录态**，不破坏客户端；平台不能代签时不硬凑（D19 等）。
15. **数据目录跟随安装目录**（D20）；卸载默认删账号数据，可勾选保留（D25）。
16. **图标两套**：完整底板用于桌面 / 安装包，透明标记用于侧栏 / 托盘（D22）。
17. **版本**：SemVer 2.0.0；不兼容 MAJOR、向下兼容新功能 MINOR、修 bug PATCH。
    发版前先跑全量测试与 `verify-release.ps1`。
18. **产物命名**（D60 / D61）：中文名 `…-v<版本>-<架构>-setup.exe` / `-portable.zip` /
    `-arm64.apk`，直接上传 Release；命名只在 `scripts/lib/artifact-names.ps1` 维护。

## 三、未完成的待办

- [x] **验证完整更新链路（0.28.1 发布后第一件事）**：2026-12-17 用户已手动验证通过。
      在已安装 0.28.0 的机器上检查更新，确认能拿到
      `积分枢纽PointHub-v0.28.1-x64-setup.exe`、看到进度条、静默覆盖并自动重开。
      0.28.0 之前的版本不会在 0.28.1 里找到 `_Setup.exe`，需先装 0.28.0 的 Release，
      再升 0.28.1；这一步只有跨版本才能真实验证。
- [ ] **Android 0.19.0–0.28.1 未出包**：最新正式 APK 仍是 0.18.1；下次发安卓先升版本、
      按 `docs/ANDROID.md` 重打、补真机验证。
- [ ] **真机 / 双机验证欠账**：安卓真机安装与连续多日签到、断网补签、跨设备
      `sync_merge`、局域网端到端；目前多数只有单测或模拟验证。
- [ ] **托盘单击 / 开机静默的实机验证**：只做了单测与接线断言，真实点击托盘、真实重启
      后的开机自启仍需手动验一次。
- [ ] **华为会话保活未跑满 24h**：要观察 `logs/*.log` 里「网页登录态已失效」的间隔；
      若仍失效，下一步是隐藏 WebView 复用会话静默重登（成本高一个量级）。
- [ ] **华为签到凭据只有 1 天有效期**：需要定期换新；该平台长期价值存疑，若削减平台
      它是第一候选（删除时要处理旧 `accounts.json` 里的 `huawei-codedao`）。
- [ ] **华为「获取明细」bonus 分页**：需要 `cftk` CSRF 头，当前网页登录态没有该 Cookie；
      活动发放已覆盖签到 / 新人福利等主要来源。
- [ ] **豆包明细只有最近 30 天**：官方页只留 30 天，界面最大范围与之一致；更长需求只能
      靠本地缓存逐日累积。
- [ ] **豆包发放时间是推算值**：接口只给 `end_time`，按「到期 − 30 天」反推；官方以后给
      发放时刻时应改为直接用官方值。
- [ ] **WorkBuddy 历史套餐期按全额近似**：上游只返回最近一期 remain / used（D34）。
- [ ] **`snapshot_all` 仍在锁内**：手动刷新与手机代刷仍在持有引擎锁时 `await` 全量网络
      采样（启动路径已不持锁，D47）；仍感卡顿时再拆。
- [ ] **统计页第二档性能（已观测，暂不立项）**：6 账号 × 每天 4 次刷新实测 58.8 ms，
      已越过 50 ms 拦截线、未到 150 ms 立项线；判据仍是「任一命令 > 150 ms 或切月掉帧」。
- [ ] **本机注册表可能残留旧值**：`HKCU\...\Run` 的 `PointHub` 若仍指向
      `target\debug\pointhub.exe`（0.23.0 之前预览版写坏的），装上正式版并启动一次会被
      幂等重写纠正；想立刻清掉就删该值。

本机用户报的问题已全部修完并验收；没有其它已知缺陷。

## 四、路径与命令

| 项 | 值 |
|---|---|
| Windows 正式包 | `dist/积分枢纽PointHub-v<版本>-x64-setup.exe`（安装）+ `…-portable.zip`（便携） |
| Release 资产 | 直接上传 `dist/` 中文名文件；GitHub 过滤中文前缀后线上名为 `PointHub-v…`。0.28.0 当时另发过 ASCII 名与 `PointHub_v0.28.0_Setup.exe`（历史） |
| 命名规则 | `scripts/lib/artifact-names.ps1`（打包、自检、安卓复制共用） |
| 数据目录 | 发行版 `<exe 所在目录>\data`；预览默认复制已安装数据到 `dist\preview-clone\data`（D20） |
| 网页登录数据 | `data/web-login/<vendor>/`（每个平台独立） |
| 局域网地址 | `http://<PC 内网 IP>:47821`，配对码见设置页 |
| 预览启动 | 运行 `1. 一键启动预览.ps1`（默认已安装数据副本；`-Refresh` 重克隆；关终端即退软件） |
| Windows 打包 | `pwsh -File scripts/build-windows.ps1 -Installer`；`-SkipTests` 跳过重复测试 |
| 安卓打包 | `scripts\build-android.bat release --target aarch64`（需 `ANDROID_HOME` / `JAVA_HOME`；脚本用 pwsh） |
| 版本同步 | `pwsh -File scripts/sync-version.ps1`（含 package-lock.json） |
| 前端测试 | `cd apps\desktop\ui; npm test`（271 项） |
| Rust 测试 | `cargo test --workspace`（293 项，另 2 条 perf 探针需 `--ignored`） |
| 桌面端测试 | `cd apps\desktop\src-tauri; cargo test`（69 项） |
| 命名测试 | `pwsh -File scripts/tests/artifact-names.tests.ps1`（10 项） |
| 前端构建 | `cd apps\desktop\ui; npm run build` |
| 发布自检 | `pwsh -File scripts/verify-release.ps1`；`-Remote` 按后缀匹配 Release 资产并比哈希 |
| CI | `.github/workflows/test.yml`：workspace + 桌面端 + 前端 + build，推送 `main` 即跑 |
| 排障 | `phctl doctor` / `phctl status --data-dir <目录>`；日志在 `logs/` |
| 推送 | `git push origin main`；若 HTTPS 代理拦截，用 SSH：`git push git@github.com:Yi-One1/PointHub.git main` |

## 五、隐私与仓库卫生

- 仓库只跟踪源码、文档与项目内技能；无 exe / apk / 数据文件 / 日志 / 凭据。
- `AGENTS.md` 是本机规则文件，**不入库**；`dist/`、`target/`、`src-tauri/gen/`、
  `node_modules/`、`.trae/`、`.workbuddy/`、`用户提供的文件/`、`GitHub上的参考项目/`、
  `scripts/dev/`、`debug.log`、`device.json`、`logs/` 均已忽略。
- 用户真实账号数据只在本机 `data/`，永远不会被提交；截图同理不入库。
- 文档里不写本机绝对路径、账号昵称、Cookie、令牌与私钥；测试夹具只用假值。
- 每次发布前体检：`git status` 干净、`git ls-files` 无 `vault.bin` / `data/` / `.log` /
  `.png` 等运行产物；`git diff --check` 无空白错误。

## 六、接手时的第一件事

1. 先看本文件的「当前状态」与「未完成的待办」。
2. 改代码前跑一遍全量测试，确认基线（293 / 69 / 271）。
3. 改完按组验收：代码 + 测试 → 文档 → 本地 commit → 用户验收 → 下一组。
4. 发版前按 SemVer 判定并写进提交信息；打包后先 `verify-release.ps1` 再上传。
