# 项目进展交接（progress）

> 给新对话看的**当前快照**：只写结论与可验证事实，过程细节见 `CHANGELOG.md`、
> `docs/SPEC.md`、`DECISIONS.md`。最后更新：2026-12-03，当前版本 **v0.23.0**。
> 测试基线（报数必须带命令，判据是「0 failed / 0 skipped」）：
> `cargo test --workspace` **275**（另 2 条 perf 探针 `#[ignore]`）/
> `apps/desktop/src-tauri` **31** / `apps/desktop/ui` `npm test` **256**；
> `tsc --noEmit`、`vite build` 通过。

仓库：<https://github.com/Yi-One1/PointHub>（`main`）
最新发布：<https://github.com/Yi-One1/PointHub/releases/tag/v0.23.0>

**当前状态**

- 0.23.0 已收尾：两组新功能（G6 / G7）验收通过，代码、文档、Windows 包与 Release 就绪。
- 本轮是 **MINOR**：新增两个设置项 + 三项默认值调整，无接口破坏、老数据无需迁移。
- 按发布要求只出 Windows 便携版 / 安装版，**不出 APK**；安卓包仍是 0.18.1。

---

## 一、已完成的事项

### 0.23.0（2026-12-03，MINOR）

- **G6 启动与关闭新增两项**（`83e15ce`）：
  - 「启动时最小化」：只在**开机自启那一次**生效（判定 `autostart_launch && startup_minimized`，
    靠 `--autostart` 参数区分），手动双击一定出窗口；没开开机自启时开关禁用。
  - 「托盘左键动作」：单击 / 双击二选一，存 `TrayClick` 枚举 + `AtomicBool`，改完即时生效。
  - 主窗口改为 `visible: false`，由 setup 建完托盘后显式 `show`——不用「先显示再 hide」，
    否则必然先闪一帧窗口。
- **G7 三项默认值改为「开 / 开 / 双击」**（`5913de2` + `6974c10`）：
  `Settings::default()` 与 serde 缺字段回落都指向新默认，两处口径一致；
  **已写入 `settings.json` 的值一律保留**（默认只补缺失字段，不改用户的选择）。
- **开机自启写入修正**（随 G7）：抽出 `apply_autostart`，规则见「关键决策」第 7 条。
  修掉本机实测到的错误值 `PointHub = ...\target\debug\pointhub.exe --autostart`。
- **CI 转绿**（`9ac8703` + `b4f0289`）：`.gitattributes` 钉死 `* text=auto eol=lf`
  （原来只有 `.bat`/`.ps1`/`.sh`，GitHub runner 用 `core.autocrlf=true` 检出把源码转成 CRLF，
  三条写死 `\n` 的前端断言于是必红）；action 升到 v7 消除 Node 20 弃用告警，并加
  `permissions: contents: read`。
- **发布自检**（`1cc11f8`）：`verify-release.ps1` 按 UTF-8 读 `gh` 输出，中文资产 label 不再炸 JSON。

### 0.22.1（2026-12-02，PATCH）

- **G1 华为云码道三处缺陷**（`cb94da1`）：续期不再被本机登录态绑死（读不到或读到别的账号
  时回退自己的 OAuth）；签到状态查不到 = 采样失败（不再降级成 note 仍返回 `Ok`）；
  门户返回登录页 / 缺分页结构判为登录态失效，不再当成「官方 0 条」缓存。
- **G2 账号页副标题**（`87cff14`）：改为「来源 · 状态 · 更新时间」，状态复用 `statusOf()`；
  调度时间与指纹移到悬停；删掉本机导入面板的密钥说明小字。
- **G3 启动不阻塞**（`7bdb05e` + `e5d5af3`）：`bootstrap` 只读本地数据立即返回，官方明细后台补，
  补完推事件；单飞闸门 + 「有活才通知」防空转；首帧用上一屏缓存，不再闪加载页。
- **G4 WorkBuddy 授权页**（`c00cf28` → 返工 `987f880`）：平台下发的是插件网关地址
  （301 → 302 落到 codebuddy.cn），改为直接构造 `https://www.workbuddy.cn/login/?<原查询串>`。
- **G5 网页登录态说明**（`2040f68` → 返工 `ecb054c`）：记 `web_login_at`，明细页常驻
  「网页登录于 … · 最近读取 …」；超 24 小时没成功读取才转「可能已过期」。
- **本机导入提示**（`c3caf55`）：5 条「改用手动令牌」改为指向「浏览器授权」。

### 0.22.0（2026-12-02，MINOR）

- 新增「华为云码道」：IAM 临时凭据逐请求签名，余额 / 签到 / 浏览器授权（PKCE + DPoP）/
  本机导入跑通；官方明细走网页门户 BFF。
- 导入方式收敛为「浏览器授权 + 本机导入」，删除手动令牌入口（D42）。
- 网页账号与导入账号按唯一 `userId` 强比对，登错号红字提示并可「重新登录」。
- 安卓兼容：连接电脑可看华为余额、请求代签；远程模式不显示明细页（D44）。

### 历史版本

- 0.1.0–0.21.1 的逐版内容见 `CHANGELOG.md`；能力基线：四平台签到 / 余额、统计页月度与
  年度曲线、安卓双模式、本机导入与浏览器授权、自动更新。

---

## 二、关键决策

1. **不做云端**：凭据在 PC，签到必须在 PC 执行；手机经局域网使用 PC 账号（D03 / D15）。
2. **不读浏览器 localStorage / Cookie**：只用平台官方授权；本机导入读客户端存储（D16）。
3. **账号只按平台用户 id 去重**（D19）；网页账号与导入账号也按不透明唯一 id 比对。
4. **导入方式只有两种**：浏览器授权、本机导入；手动令牌已删除（D42）。
5. **SemVer 严格判定**：不兼容 = MAJOR，兼容新功能 = MINOR，兼容修复 = PATCH。
   版本单点在 `Cargo.toml [workspace.package] version`，`scripts/sync-version.ps1`
   同步其余三处；`dist/` 视为交付历史，不覆盖、不删除（D09）。
6. **华为云码道**：IAM 临时凭据逐请求签名；续期优先重读本机登录态，**读不到或读到别的
   账号时回退自己的 OAuth 续期**（D45）；官方明细只认网页门户 Cookie。
7. **开机自启的写入规则**（D50）：① 预览版（debug 构建）**只许关不许开**——把
   `target\debug\pointhub.exe` 写进 Run 键会把正式入口顶掉；② 要开就**无条件重写**
   （`enable()` 幂等），否则指向旧路径的自启项永远修不回来；③ `try_lock` 拿不到设置就
   跳过这一轮，不能当成「用户关了」去删。
8. **启动时不弹窗口只在开机自启那一次**（D50）：手动双击一定会出窗口，否则用户以为程序没启动。
   `tauri.conf.json` 里 `visible: false`，由 setup 建完托盘后显式 `show`。
9. **失败不能被降级成「空」**：签到状态查不到即采样失败；门户登录页 vs 真的没记录必须分清
   （D45）。网页登录时间只报事实、不猜到期时刻（D49）。
10. **启动不等网络**：本地数据先上屏，官方明细后台补，补完用事件让界面重拉（D47）；
    补拉有单飞闸门，且只有真写入才通知，否则会「补 → 通知 → bootstrap → 再补」空转。
11. **安卓端华为只做「连接电脑」能力**：手机不能添加华为账号、不提供网页登录；
    远程模式不显示积分明细页（D44）。
12. **界面上的数只有两种来源**：实测（平台给过的余额快照）或推算（由明细倒推）；
    实测不标 ≈、推算标 ≈；推算值不得当实测值展示或存储；缺数据显示破折号。
13. **总览状态语义**（D41）：业务码优先于 `enable`，`1001` 是凭据失效；没有签到活动
    时显示「无签到活动」并暂停自动签到；状态收敛为 8 种，账号页复用同一口径（D46）。
14. **设置项即改即存**；「恢复默认」按差异启用（D28）。
15. **数据目录默认跟随程序**：发行版 `<exe 所在目录>\data`；预览默认用已安装数据副本（D20）。
16. **图标资产不入库**：源文件在 `用户提供的文件/软件图标/`，脚本生成（D22）。
17. **网络 IO 不持引擎锁**（D32）；**一个刷新入口**（D33）；**补发按真实套餐与实际使用量**（D34）。
18. **仓库换行符钉死 LF**：`.gitattributes` 的 `* text=auto eol=lf` 是 CI 能绿的前提；
    `.bat`（cmd.exe 不认 LF）与 `.ps1` 在其后覆盖为 CRLF。
19. **分组交付节奏**（用户定）：改代码 + 有效测试 → 测试通过 → 提交 → 给验收步骤 →
    用户回「没问题」→ 更新文档 → 下一组；全部完成后全量测试并升版本。
20. **截图 / 录屏前先询问并取得限时同意**；安装任何应用前先询问，由用户决定安装路径。

详见 `DECISIONS.md` D01–D50。

---

## 三、未完成的待办

- [ ] **安卓 0.22.x / 0.23.0 未出包**：0.19.0 起都只发 Windows，最新正式 APK 仍是 0.18.1。
  下次发安卓前先升版本、按 `docs/ANDROID.md` 重打并做真机验证。
- [ ] **真机与双机验证欠账**：安卓真机安装与运行、跨设备 `sync_merge` 双机实测、
  局域网端到端（目前只有单测或模拟验证）。
- [ ] **托盘单击 / 开机静默的实机验证**：0.23.0 只做了单测与接线断言，真实点击托盘、
  真实重启后的开机自启仍需手动验一次（步骤见该组验收记录）。
- [ ] **Windows 静默自替换**：需接 Tauri updater 签名链，暂不做（D08）；仍由安装向导确认。
- [ ] **`snapshot_all` 仍在锁内**：手动刷新（`commands.rs`）与手机代刷（`lan.rs`）仍在持有
  引擎锁时 `await` 全量网络采样；启动路径已不持锁（D47）。仍感卡顿时再拆。
- [ ] **WorkBuddy 历史套餐期按全额近似**：上游只返回最近一期 remain / used（D34）。
- [ ] **华为「获取明细」bonus 分页**：需要 `cftk` CSRF 头，当前网页登录态没有该 Cookie；
  活动发放已覆盖签到 / 新人福利等主要来源。
- [ ] **统计页第二档性能（已观测，暂不立项）**：6 账号 × 每天 4 次刷新实测 **58.8 ms**，
  已越过 50 ms 拦截线、未到 150 ms 立项线；`docs/design/stats-redesign.md` 的判据仍是
  「任一命令 > 150 ms 或切月掉帧」。
- [ ] **本机注册表残留一条旧值**：`HKCU\...\Run` 的 `PointHub` 仍指向
  `target\debug\pointhub.exe`（0.23.0 之前预览版写坏的）。装上 0.23.0 正式版并启动一次
  会被幂等重写纠正；想立刻清掉就删该值。

本机用户报的问题本轮已全部修完并验收；没有其它已知缺陷。

---

## 四、路径与命令

| 项 | 值 |
|---|---|
| Windows 正式包 | `dist/积分枢纽PointHub_v0.23.0.exe`（便携）+ `_Setup.exe`（安装版）；Release 资产用 ASCII 名 `PointHub_v0.23.0.exe` / `PointHub_v0.23.0_Setup.exe`（同字节） |
| 数据目录 | 发行版 `<exe 所在目录>\data`；预览默认复制已安装数据到 `dist\preview-clone\data`（D20） |
| 用户真机安装 | `D:\APP\积分枢纽PointHub\PointHub`，数据在 `D:\...\PointHub\data`——**不要动** |
| 局域网地址 | `http://<PC 内网 IP>:47821`，配对码见设置页 |
| 预览启动 | 双击 `1. 一键启动预览.bat`（默认已安装数据副本；`-Refresh` 重克隆，用来验新默认值） |
| Windows 打包 | `scripts\build-windows.ps1 -Installer`；`-SkipTests` 可跳过重复测试 |
| 版本同步 | `powershell -File scripts\sync-version.ps1` |
| 前端测试 | `cd apps\desktop\ui; npm test`（256 项） |
| Rust 测试 | `cargo test --workspace`（275 项，另 2 条 perf 探针需 `--ignored`） |
| 桌面端测试 | `cd apps\desktop\src-tauri; cargo test`（31 项） |
| 前端构建 | `cd apps\desktop\ui; npm run build` |
| 发布自检 | `powershell -File scripts\verify-release.ps1`（加 `-Remote` 比对 Release 资产哈希） |
| CI | `.github/workflows/test.yml`：`Rust workspace` + `前端测试与构建`，推送 `main` 即跑 |
| 排障 | `phctl doctor` / `phctl status --data-dir <目录>`；日志在 `logs/` |

---

## 五、隐私与仓库卫生

- 仓库只跟踪源码、文档与项目内技能；无 exe / apk / 数据文件 / 日志 / 凭据。
- `dist/`、`target/`、`src-tauri/gen/`、`node_modules/`、`.trae/`、`.workbuddy/`、
  `用户提供的文件/`、`GitHub上的参考项目/`、`scripts/dev/`、`debug.log`、`device.json`、
  `logs/` 均已忽略。
- 用户真实账号数据只在本机 `data/`，永远不会被提交；真机截图同理不入库。
- 每次发布前体检：`git status` 干净、`git ls-files` 无 `vault.bin` / `data/` / `.log` /
  `.exe` / `.apk`、无令牌明文特征。

---

## 六、接手时的第一件事

1. 先看「未完成的待办」；没有新需求时保持现状。
2. 改代码前跑 `phctl doctor` 与 `cargo test --workspace` 确认环境；按 SemVer 判定版本。
3. 改完界面用 `1. 一键启动预览.bat` 看效果；数据相关缺陷要同时验预览与安装版。
   **预览是 debug 构建**：不写系统开机自启项，别把「开关显示开但注册表没变」当 bug。
4. **要动统计页，先读 `docs/design/stats-redesign.md`**——它写明了哪些函数、哪些说法不能改。
5. 要新增平台，按 `.agents/skills/pointhub-add-vendor/SKILL.md` 的检查表执行。
6. 写文件时注意换行符：本机 python/编辑器默认写 CRLF 会破坏 CI，必要时按
   `.gitattributes` 重新规范为 LF（`git ls-files --eol` 可自查）。
