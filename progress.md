# 项目进展交接（progress）

> 给新对话看的**当前快照**：只写结论与可验证事实，过程细节见 `CHANGELOG.md`、
> `docs/SPEC.md`、`DECISIONS.md`。最后更新：2026-12-02，当前版本 **v0.22.0**。
> 测试基线（报数必须带命令，判据是「0 failed / 0 skipped」）：
> `cargo test --workspace` **251**（另 2 条 perf 探针 `#[ignore]`）/
> `apps/desktop/src-tauri` **25** / `apps/desktop/ui` `npm test` **234**；
> `tsc --noEmit`、`vite build` 通过。

仓库：<https://github.com/Yi-One1/PointHub>（`main`）
最新发布：<https://github.com/Yi-One1/PointHub/releases/tag/v0.22.0>

**当前状态**

- 0.22.0 收尾完成：G1–G4 全部验收，代码、文档、Windows 包与 Release 已就绪。
- 本轮新增「华为云码道」平台，导入方式收敛为「浏览器授权 + 本机导入」两种；
  官方明细走网页登录，网页账号与导入账号按唯一 `userId` 强比对。
- 按本次发布要求只出 Windows 便携版 / 安装版，**不出 APK**；安卓包仍为 0.18.1。

---

## 一、已完成的事项

### 0.22.0（2026-12-02，MINOR）

- **G1**：删除手动令牌导入入口，统一「本机导入」失效提示（`ced7eb5`）。
- **G2**：新增「华为云码道」平台（`9f568de`）；IAM 临时凭据逐请求签名，余额、签到、
  浏览器授权（PKCE + DPoP）与本机导入跑通。签到 POST 401 的根因是 `Content-Type`
  重复导致验签失败，修复后实测 `Claimed +50`（`17ae818`）。
- **G3**：官方明细走网页门户 BFF：使用明细 `GET /portal/promptcenter/v1/ops/credit/admin/usage`，
  获取明细由 `credit/overview` + `credit/campaign/{id}` 组合（`afea910`）。
  未网页登录时 `usage_ready=false`，退回本机签到记录。
- **G3 验收修复**：网页登录后通过 `/portal/rest/me` 读取 `userId` / `name`，与
  `platform_uid` 强比对；旧登录态首次加载明细时自动补全身份，登错号红字提示并可
  「重新登录」（`299bc4d`）。
- **G4**：安卓兼容验证与文档同步（`7707c7d`）。安卓与桌面共用平台列表 / 图标 / 引擎；
  「连接电脑」可看华为余额、请求电脑代签；远程模式不显示积分明细页；本机模式不能
  添加华为账号，导入面板会提示并禁用「浏览器授权」。
- **技能**：新增 `.agents/skills/pointhub-add-vendor/SKILL.md`，Trae / WorkBuddy 用
  薄入口指向同一正文。
- **发布**：Windows 便携版 + NSIS 安装版；Release notes 与 tag 见 GitHub。

### 历史版本

- 0.1.0–0.21.1 的逐版内容见 `CHANGELOG.md`；当前能力基线：四平台签到 / 余额、
  统计页月度与年度曲线、安卓双模式、本机导入与浏览器授权、自动更新。

---

## 二、关键决策

1. **不做云端**：凭据在 PC，签到必须在 PC 执行；手机经局域网使用 PC 账号（D03 / D15）。
2. **不读浏览器 localStorage / Cookie**：只用平台官方授权；本机导入读客户端存储（D16）。
3. **账号只按平台用户 id 去重**（D19）；网页账号与导入账号也按不透明唯一 id 比对，
   不用昵称 / 邮箱 / 手机号。
4. **导入方式只有两种**：浏览器授权、本机导入；手动令牌已删除（D42）。
5. **SemVer 严格判定**：不兼容 = MAJOR，兼容新功能 = MINOR，兼容修复 = PATCH。
   版本单点在 `Cargo.toml [workspace.package] version`，`scripts/sync-version.ps1`
   同步其余三处；`dist/` 视为交付历史，不覆盖、不删除（D09）。
6. **华为云码道**：IAM 临时凭据逐请求签名，签到按活动状态判断，续期优先重读本机
   客户端登录态；官方明细只认网页门户 Cookie（D43）。
7. **安卓端华为只做「连接电脑」能力**：手机不能添加华为账号、不提供网页登录；
   远程模式不显示积分明细页（D44）。
8. **设置项即改即存**；「恢复默认」按差异启用（D28）。
9. **数据目录默认跟随程序**：发行版 `<exe 所在目录>\data`；预览默认用已安装数据副本（D20）。
10. **图标资产不入库**：源文件在 `用户提供的文件/软件图标/`，脚本生成（D22）。
11. **网络 IO 不持引擎锁**（D32）；**一个刷新入口**（D33）；**补发按真实套餐与实际使用量**（D34）。
12. **界面上的数只有两种来源**：实测（平台给过的余额快照）或推算（由明细倒推）；
    实测不标 ≈、推算标 ≈；推算值不得当实测值展示或存储；缺数据显示破折号。
13. **总览状态语义**（D41）：业务码优先于 `enable`，`1001` 是凭据失效；没有签到活动
    时显示「无签到活动」并暂停自动签到；状态收敛为 8 种。
14. **分组交付节奏**（用户定）：改代码 + 有效测试 → 测试通过 → 提交 → 给验收步骤 →
    用户回「没问题」→ 更新文档 → 下一组；全部完成后全量测试并升版本。
15. **截图 / 录屏前先询问并取得限时同意**；安装任何应用前先询问，由用户决定安装路径。

详见 `DECISIONS.md` D01–D44。

---

## 三、未完成的待办

- [ ] **安卓 0.22.0 未出包**：按本次发布要求只发 Windows；G4 已用 0.21.1 代码完成
  release 构建验证（约 9.1 MB），验证包不作为正式产物。下次发安卓前先升版本并重打。
- [ ] **真机与双机验证欠账**：安卓真机安装与运行、跨设备 `sync_merge` 双机实测、
  局域网端到端（目前只有单测或模拟验证）。
- [ ] **Windows 静默自替换**：需接 Tauri updater 签名链，暂不做（D08）；仍由安装向导确认。
- [ ] **`snapshot_all` 仍在锁内**：手动刷新余额采样仍持锁；后续若仍感卡顿可再拆。
- [ ] **WorkBuddy 历史套餐期无 remain 数据时按全额近似**：接口只返回最近一期剩余 / 已用。
- [ ] **华为获取明细的 bonus 分页**：需要 `cftk` CSRF 头，当前网页登录态没有该 Cookie；
  活动发放已覆盖签到 / 新人福利等主要来源。

无其他已知缺陷；新需求按 `docs/SPEC.md` 逐条对照。

---

## 四、路径与命令

| 项 | 值 |
|---|---|
| Windows 正式包 | `dist/积分枢纽PointHub_v0.22.0.exe`（便携）+ `_Setup.exe`（安装版）；Release 资产用 ASCII 名 `PointHub_v0.22.0.exe` / `PointHub_v0.22.0_Setup.exe` |
| 数据目录 | 发行版 `<exe 所在目录>\data`；预览默认复制已安装数据到 `dist\preview-clone\data`（D20） |
| 用户真机安装 | `D:\APP\积分枢纽PointHub\PointHub`，数据在 `D:\...\PointHub\data`——**不要动** |
| 局域网地址 | `http://<PC 内网 IP>:47821`，配对码见设置页 |
| 预览启动 | 双击 `1. 一键启动预览.bat`（默认已安装数据副本；`-Refresh` 重克隆） |
| Windows 打包 | `scripts\build-windows.ps1 -Installer`；`-SkipTests` 可跳过重复测试 |
| 版本同步 | `powershell -File scripts\sync-version.ps1` |
| 前端测试 | `cd apps\desktop\ui; npm test`（234 项） |
| Rust 测试 | `cargo test --workspace`（251 项，另 2 条 perf 探针需 `--ignored`） |
| 桌面端测试 | `cd apps\desktop\src-tauri; cargo test`（25 项） |
| 前端构建 | `cd apps\desktop\ui; npm run build` |
| 发布自检 | `powershell -File scripts\verify-release.ps1`（加 `-Remote` 比对 Release 资产哈希） |
| 排障 | `phctl doctor` / `phctl status --data-dir <目录>`；日志在 `logs/` |

---

## 五、隐私与仓库卫生

- 仓库只跟踪源码、文档与项目内技能；无 exe / apk / 数据文件 / 日志 / 凭据。
- `dist/`、`target/`、`src-tauri/gen/`、`node_modules/`、`.trae/`、`.workbuddy/`、
  `用户提供的文件/`、`GitHub上的参考项目/`、`scripts/dev/`、`debug.log`、`device.json`、
  `logs/` 均已忽略。
- 用户真实账号数据只在本机 `data/`，永远不会被提交；真机截图同理不入库。

---

## 六、接手时的第一件事

1. 先看「未完成的待办」；没有新需求时保持现状。
2. 改代码前跑 `phctl doctor` 与 `cargo test --workspace` 确认环境；按 SemVer 判定版本。
3. 改完界面用 `1. 一键启动预览.bat` 看效果；数据相关缺陷要同时验预览与安装版。
4. **要动统计页，先读 `docs/design/stats-redesign.md`**——它写明了哪些函数、哪些说法不能改。
5. 要新增平台，按 `.agents/skills/pointhub-add-vendor/SKILL.md` 的检查表执行。
