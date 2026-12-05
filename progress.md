# 项目进展交接（progress）

> 给新对话看的当前快照：只写结论与可验证事实，过程细节见 `CHANGELOG.md` /
> `docs/SPEC.md` / `DECISIONS.md`。
> 最后更新：2026-12-06，当前版本 **v0.26.0**（已收尾）。
> 测试基线：`cargo test --workspace` **297**（另 2 条 perf 探针 `#[ignore]`）/
> `apps/desktop/src-tauri` **61** / `apps/desktop/ui` `npm test` **268**；
> `tsc --noEmit`、`vite build` 通过。

- 仓库：<https://github.com/Yi-One1/PointHub>
- 最新发布：<https://github.com/Yi-One1/PointHub/releases/tag/v0.26.0>

## 当前状态

- **一次登录改造 G1–G7 全部完成并验收通过**：五个平台都用应用内登录窗口，导入账号时
  一并拿到官方明细要的令牌与网页会话；登录入口只在「账号导入」。
- **0.26.0 已收尾**：Windows 便携包 + 安装包已出；安装版支持无感更新；Android 本版不出包。
- **Android 最新正式 APK 仍是 0.18.1**；0.19.0–0.26.0 只发 Windows。下次发安卓前先升版本、
  按 `docs/ANDROID.md` 重打并补真机验证。
- 没有已知的用户可感知缺陷；下面是「已完成」「关键决策」「未完成的待办」。

### 本轮进行中（0.26.0 之后，未发版）

- **G8 已完成、待用户验收**：总览页豆包工作的「客户端签到」按钮可点击，点击后打开
  本机官方客户端（找不到时打开官网）；命令 `open_client_checkin`，模块
  `apps/desktop/src-tauri/src/client_app.rs`。CHANGELOG 已记入「未发布」，见 D57。
- **G9 待开始**：桌面与开始菜单快捷方式改名为「积分枢纽PointHub」，并迁移已有的
  `PointHub.lnk`；内部产品名保持 `PointHub` 不变，避免破坏安装目录与无感更新。

## 一、已完成的事项

### 0.26.0（2026-12-06，MINOR）

- **一次登录**：五个平台（Trae / Qoder / 华为云码道 / WorkBuddy / 豆包工作）都在
  应用内登录窗口完成；四个 OAuth 平台登录确认后拿到可续期令牌，Trae / Qoder / 华为
  同时拿到网页会话；豆包直接登录网页拿会话。导入账号时一次完成，明细区不再二次登录。
- **登录入口统一到「账号导入」**；积分明细与账号行不再放登录按钮或登录提示。
- **重复导入同一账号先询问**：用新登录信息更新，还是保留原来的；未回答按保留旧凭据。
- **保留策略**：豆包每次从干净窗口开始（方便换号）；其它四个平台保留最近登录态。
- 豆包网页登录建号后补写「网页登录」来源；登录成功后立刻采样余额，不用手动刷新。
- 豆包网页登录直连账号登录页（`accounts.doubao.com`），不用先停在对话页点右上角「登录」。
- **Windows 安装版无感更新**：点「更新」后自动下载 `_Setup.exe`、静默覆盖安装并自动
  重新打开；便携版与未知安装目录退回手动替换（G7 / D08）。
- 文档、版本、发布收口：README / SPEC / DECISIONS / CHANGELOG / progress 同步。

### 0.25.0（2026-12-05，MINOR）

- 豆包工作接入官方额度明细（逐笔消耗 + 额度包发放，纯 HTTP 可读）。
- 通知只在有动作时发；不能代签的平台退出自动调度。
- 五个平台图标统一 256×256；导入入口文案统一为「网页登录 / 登录并添加账号」。

### 更早

- 0.22.0–0.24.0：华为云码道接入、续期修正、网页会话保活；0.19–0.21：安卓与启动优化。
- 逐版说明见 `CHANGELOG.md`；需求逐条对照见 `docs/SPEC.md`。

## 二、关键决策（摘要，详见 DECISIONS）

1. **一次登录 = 应用内窗口，不退回系统浏览器**（D56）：四个 OAuth 平台拿令牌，豆包直接
   登录网页拿会话；导入时一次完成，明细区不再二次登录。
2. **登录入口只在「账号导入」**（D55）；重复导入同一账号先询问，未回答按保留旧凭据（D54）。
3. **豆包每次干净窗口，其它平台保留登录态**（D54）：豆包汇报废窗口方便换号。
4. **两套凭据**：OAuth 令牌可续期；网页 Cookie 会过期，各平台按自己的方式续期 / 保活。
5. **平台身份只认唯一 id**：昵称只做展示，不参与账号合并（D30 / D29）。
6. **通知只在有动作时发**；不能代签的平台不进自动调度（D52）。
7. **明细缓存优先**（5 分钟软过期），一个刷新入口同时刷余额与明细（D31 / D33）。
8. **网络 IO 不持引擎锁**（D32）；连签按本机每日快照严格推算（D37）。
9. **双端形态**：Windows Tauri + Android APK，一套 React UI；局域网直连、不同步凭据
   （D01 / D02 / D03 / D15）。
10. **更新**：查 GitHub Releases；安装版 NSIS 静默覆盖 + 自动重启；便携版手动替换；
    不接 `tauri-plugin-updater`（D08）。
11. **本机导入只读客户端登录态**，不破坏客户端；平台不能代签时不硬凑（D19 等）。
12. **数据目录跟随安装目录**（D20）；卸载默认删账号数据，可勾选保留（D25）。
13. **图标两套**：完整底板用于桌面 / 安装包，透明标记用于侧栏 / 托盘（D22）。
14. **版本**：SemVer 2.0.0；不兼容 MAJOR、向下兼容新功能 MINOR、修 bug PATCH。
    发版前先跑全量测试与 `verify-release.ps1`。

## 三、未完成的待办

- [ ] **Android 0.19.0–0.26.0 未出包**：最新正式 APK 仍是 0.18.1；下次发安卓先升版本、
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
| Windows 正式包 | `dist/积分枢纽PointHub_v0.26.0.exe`（便携）+ `_Setup.exe`（安装） |
| Release 资产 | ASCII 名副本 `PointHub_v0.26.0.exe` / `_Setup.exe`（与中文名逐字节相同） |
| 数据目录 | 发行版 `<exe 所在目录>\data`；预览默认复制已安装数据到 `dist\preview-clone\data`（D20） |
| 网页登录数据 | `data/web-login/<vendor>/`（每个平台独立） |
| 局域网地址 | `http://<PC 内网 IP>:47821`，配对码见设置页 |
| 预览启动 | 双击 `1. 一键启动预览.bat`（默认已安装数据副本；`-Refresh` 重克隆） |
| Windows 打包 | `pwsh -File scripts/build-windows.ps1 -Installer`；`-SkipTests` 跳过重复测试 |
| 版本同步 | `pwsh -File scripts/sync-version.ps1` |
| 前端测试 | `cd apps\desktop\ui; npm test`（268 项） |
| Rust 测试 | `cargo test --workspace`（297 项，另 2 条 perf 探针需 `--ignored`） |
| 桌面端测试 | `cd apps\desktop\src-tauri; cargo test`（61 项） |
| 前端构建 | `cd apps\desktop\ui; npm run build` |
| 发布自检 | `pwsh -File scripts/verify-release.ps1`（加 `-Remote` 比对 Release 资产哈希） |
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
2. 改代码前跑一遍全量测试，确认基线（290 / 54 / 266）。
3. 改完按组验收：代码 + 测试 → 文档 → 本地 commit → 用户验收 → 下一组。
4. 发版前按 SemVer 判定并写进提交信息；打包后先 `verify-release.ps1` 再上传。
