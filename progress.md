# 项目进展交接（progress）

> 给新对话看的**当前快照**：只写结论与可验证事实，过程细节见 `CHANGELOG.md`、
> `docs/SPEC.md`、`DECISIONS.md`。最后更新：2026-11-30，当前版本 **v0.19.0**。
> 测试基线：Rust workspace **200** / 桌面端 **25** / 前端 **167** 全绿
> （前端含 3 项图标检查，需 Python 3 + Pillow）。

仓库：`https://github.com/Yi-One1/PointHub`（`main`）
最新发布：<https://github.com/Yi-One1/PointHub/releases/tag/v0.19.0>

---

## 已完成的事项

### 0.19.0（2026-11-30）

- **自绘标题栏**（D38）：主窗口 `decorations: false`，前端 `TitleBar` 承担拖动与
  最小化 / 最大化 / 关闭，颜色随主题变化；启动加载页同款；手机端隐藏；
  标题右侧显示 `v{版本}`。验收修复：图标 14px、`.app` 改 `flex:1` 修左下角裁切、
  设置页让出 38px、「还原」改成错位双方框。
- **连签按本机严格推算**（D37）：引擎按本机每日快照判断是否已签，三平台统一口径，
  不再使用平台 `streak_days`（WorkBuddy 那个字段是活动累计天数，会偏大）。
- **总览 KPI 改用明细聚合**（`Engine::flow_totals`）：今日新增 / 今日消耗 / 本月领取
  官方明细优先，官方缺失的账号回退本机签到；消耗只认官方、不伪造；
  同步载荷带同一口径，手机端一致。
- **平台与账号排序**：`Settings.platform_order` / `account_order`，本地与远程两条
  视图构建路径统一排序；Pointer Events 手柄拖拽；非法项、重复项自动收敛。
- **界面细节**：总览账号小字只留签到时间与连签；明细页先选平台再选账号；
  自定义日期禁止键盘 / 粘贴改写，只能点日历；启动加载页亮色主题只显示一个图标。

### 0.18.1 / 0.18.0（2026-11-29）

- 0.18.1：统计页切历史月份时「积分总额」不再整条消失（曲线起点取「首次变化」与
  「首个有余额位置」的较早者）。
- 0.18.0：WorkBuddy 签到成功后自动派猫猫（D36）；统计页刷新入口；
  Trae 授权用平台昵称作默认名；历史月份总额反推；「今日已签」优先；
  移除能量盲盒（D35）。

### 历史里程碑（压缩）

- **核心链路**：`ph-core` / `ph-vault` / `ph-store` / `ph-providers` / `ph-engine` /
  `ph-client` / `ph-update` / `ph-cli`；三平台签到、余额、旅行实机跑通。
- **导入三方式**：浏览器授权（三平台、可续期）、本机导入（仅 Windows、只读）、
  手动令牌；统一按平台用户 id 去重（D19 / D21）。
- **界面能力**：总览 KPI、账号分组与改名、统计页（近 7 日 / 本月 / 年度）、
  签到时间错峰、最近活动 48 条、关于页、更新内容展示、积分明细与缓存。
- **桌面端**：托盘、悬浮球、开机自启、通知、三态主题、单实例。
- **局域网与安卓**：PC HTTP 服务 + 配对码 + 持久配对；安卓双模式、WorkManager 补签。
- **0.16.0–0.17.0**：签到金额兜底、活动平台标签；明细 / 补拉锁外执行与并发翻页、
  刷新入口统一（D33）、WorkBuddy 套餐按真实额度与实际使用量补发（D34）。

---

## 关键决策

1. **不做云端**：凭据在 PC，签到必须在 PC 执行；手机经局域网使用 PC 账号（D03 / D15）。
2. **不读浏览器 localStorage / Cookie**：只用平台官方授权；本机导入读客户端存储（D16）。
3. **账号只按平台用户 id 去重**（D19）。
4. **SemVer 严格判定**：不兼容 = MAJOR，兼容新功能 = MINOR，兼容修复 = PATCH。
   版本单点在 `Cargo.toml [workspace.package] version`，`scripts/sync-version.ps1`
   同步其余三处；`dist/` 视为交付历史，不覆盖、不删除（D09）。
5. **设置项即改即存**；「恢复默认」按差异启用（D28）。
6. **数据目录默认跟随程序**：发行版 `<exe 所在目录>\data`；预览默认用已安装数据副本（D20）。
7. **图标资产不入库**：源文件在 `用户提供的文件/软件图标/`，脚本生成（D22）。
8. **网络 IO 不持引擎锁**（D32）：明细 / 补拉先短锁取任务，锁外请求，再短锁写回。
9. **一个刷新入口**（D33）：余额与明细共用「刷新」；自动刷新同时覆盖两者。
10. **补发按真实套餐与实际使用量**（D34）。
11. **不做能量盲盒**（D35）。
12. **签到成功自动派猫猫**（D36）：失败不回滚签到。
13. **连签只认本机证据**（D37）：某天没运行 / 没采样就中断，不猜平台字段。
14. **自绘标题栏**（D38）：关闭系统边框，代价是失去 Win11 贴靠布局菜单。
15. **分组交付节奏（用户定）**：改代码 + 有效测试 → 测试通过 → 一次提交 →
    给验收步骤 → 用户回「没问题」→ 更新文档 → 下一组；全部完成后全量测试并升版本。
16. **单兵 / 团队按任务情况选（用户定）**：跨多 crate / 新命令 / 新组件 → 团队；
    单文件或机械验证 → 单兵。

详见 `DECISIONS.md` D01–D38。

---

## 未完成的待办

- [ ] **Windows 静默自替换**：需接 Tauri updater 签名链，暂不做（D08）；仍由安装向导确认。
- [ ] **`snapshot_all` 仍在锁内**：手动刷新余额采样仍持锁；若后续仍感卡顿可再拆。
- [ ] **历史套餐期无 remain 数据时按全额近似**：接口只返回最近一期剩余 / 已用。
- [ ] **真机与双机验证欠账**：安卓包真机安装与运行、跨设备 `sync_merge` 双机实测、
      局域网端到端（均只有单测或模拟验证）。
- [ ] **0.19.0 未重打安卓包**：界面改动与桌面共用，下次出安卓包时一并带上。

> 已收口：**Qoder CN 官方明细**——令牌侧读 `credits-heatmap` 每日消耗合计，
> 网页登录后读按对话流水与官方发放，无网页登录态时获得由本机签到补齐。

---

## 路径与命令

| 项 | 值 |
|---|---|
| Windows 正式包 | `dist/积分枢纽PointHub_v0.19.0.exe`（便携）+ `_Setup.exe`（安装版）；历史版本均在 `dist/`。Release 另用同内容 ASCII 副本 `PointHub_v0.19.0.exe`（只为避开 URL 编码） |
| 数据目录 | 发行版 `<exe 所在目录>\data`；预览默认复制已安装数据到 `dist\preview-clone\data`（D20） |
| 用户真机安装 | `D:\APP\积分枢纽PointHub\PointHub`，数据在 `D:\...\PointHub\data`——**不要动** |
| 局域网地址 | `http://<PC 内网 IP>:47821`，配对码见设置页 |
| 预览启动 | 双击 `1. 一键启动预览.bat`（默认已安装数据副本；`-Refresh` 重克隆） |
| Windows 打包 | `scripts\build-windows.ps1`；`-Installer` 同时出安装包 |
| 版本同步 | `powershell -File scripts\sync-version.ps1` |
| 前端测试 | `cd apps\desktop\ui; npm test`（167 项） |
| Rust 测试 | `cargo test --workspace`（200 项） |
| 桌面端测试 | `cargo test -p pointhub --manifest-path apps\desktop\src-tauri\Cargo.toml`（25 项） |
| 前端构建 | `cd apps\desktop\ui; npm run build` |
| 单实例验证 | `powershell -File scripts\test-single-instance.ps1` |
| 发布自检 | `powershell -File scripts\verify-release.ps1`（加 `-Remote` 比对 Release 资产哈希） |
| 排障 | `phctl doctor` / `phctl status --data-dir <目录>`；日志在 `logs/` |

---

## 验证过的证据

- 2026-11-30 复跑：`cargo test --workspace` **200 项**、桌面端 **25 项**、
  前端 **167/167**；`tsc --noEmit` 与 `vite build` 通过。
- 0.19.0 产物：`dist/积分枢纽PointHub_v0.19.0.exe` 6,034,432 字节（便携，
  sha256 `637df45b…d128e2`）、`_Setup.exe` 2,508,619 字节（安装版，
  sha256 `b0555dff…0267`），FileVersion 均为 0.19.0；
  `verify-release.ps1` 全部 PASS（版本四处一致、产物晚于源码）。
- 0.19.0 新测试：标题栏按钮与版本号渲染、连签按本机快照累计（断签归零 / 今天未签
  从昨天算）、KPI 官方优先与签到兜底、平台 / 账号排序收敛、明细页平台账号联动、
  日期框禁用键盘输入、加载页单图标。
- 真实账号：Trae 网页 `GetUserInfo.UserID` 与导入账号 `platform_uid` 一致；
  WorkBuddy 网页「套餐与积分」与软件数据一致。
- **未验证**：局域网端到端、跨设备 `sync_merge` 实测、安卓包真机安装与运行。
- **环境依赖**：前端 3 条图标断言会调 `scripts/gen-app-icons.py`，需要 Python 3 + Pillow；
  缺 Pillow 时这 3 条失败，不是代码回归。

---

## 隐私与仓库卫生

- 仓库只跟踪源码与文档（154 个文件）；无 exe / apk / 数据文件 / 日志。
- `dist/`、`target/`、`src-tauri/gen/`、`node_modules/`、`.trae/`、`.workbuddy/`、
  `用户提供的文件/`、`GitHub上的参考项目/`、`scripts/dev/`、`debug.log`、
  `device.json`、`logs/` 均已忽略。
- 用户真实账号数据只在本机 `data/`，永远不会被提交。
- 用户长期约束：**截图 / 录屏前先询问并取得限时同意**；安装任何应用前先询问，
  由用户决定安装路径。

---

## 接手时的第一件事

1. 先看「未完成的待办」；没有新需求时保持现状。
2. 改代码前跑 `phctl doctor` 与 `cargo test --workspace` 确认环境；按 SemVer 判定版本。
3. 改完界面用 `1. 一键启动预览.bat` 看效果（默认跑的是已安装数据的副本）。
