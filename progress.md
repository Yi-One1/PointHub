# 项目进展交接（progress）

> 给新对话看的**当前快照**：只写结论与可验证事实，过程细节见 `CHANGELOG.md`、
> `docs/SPEC.md`、`DECISIONS.md`。最后更新：2026-12-01，当前版本 **v0.21.0**。
> 测试基线（报数必须带命令，判据是「0 failed / 0 skipped」）：
> `cargo test --workspace` **226**（另 2 条 perf 探针 `#[ignore]`）/
> `apps/desktop/src-tauri` **25** / `apps/desktop/ui` `npm test` **224**；
> `tsc --noEmit`、`vite build` 通过。

仓库：<https://github.com/Yi-One1/PointHub>（`main`）
最新发布：<https://github.com/Yi-One1/PointHub/releases/tag/v0.21.0>

**当前状态**

- 0.21.0 已出包（Windows 便携 + 安装版，产物在 `dist/`），`main` 已推送，
  tag `v0.21.0` 指向发布提交。
- 统计页本轮问题清单 **S1 数据口径 / S2 切换器交互 / S3 筛选与文案** 全部验收通过；
  统计页收尾 G1–G3 也已收口。

---

## 一、已完成的事项

### 0.21.0（2026-12-01）

- **补拉聚焦月**（S1）：补拉原来只按本地证据选月份，10 月没有快照就整月跳过，统计页
  永远停在「该时段还没有官方明细」，而明细页能查到。`plan_usage_backfill(.., focus)`
  让用户正在看的那个月跳过证据门槛。
- **补拉期间显示加载态**（S1 返工）：`credit_scope_both` 在规划前回传 `backfill_pending`，
  前端空态先显示「正在加载官方明细…」；补拉结束事件成功、失败、0 条都发，另有 60 秒兜底。
- **本月横轴补齐整月、未来点第四态**（S1）：只绘图到今天，未来日期读数「还没到」；
  覆盖说明与图例同一行，切月不再把图往下挤。
- **切换器交互**（S2）：点图表不抢焦点（`onMouseDown` 阻止默认）；年份弹层内滚动不关闭
  （按 scroll 事件 target 判断 + `overscroll-behavior: contain`）；选项不折行；
  `‹ › ▾` 改为 16px / 10px 内联 SVG（字号会被更高权重的规则覆盖）。
- **筛选与文案**（S3）：平台改为带图标的 `PlatformSelect`（原生 `<option>` 放不了图片），
  两个页面共用；平台框与账号框统一 `min-width: 220px`；月份弹层顶部加年份条
  `‹ 2026 年 ›`；页头小字换成用户视角一句话。
- **G1–G3 收尾**：未来占位点日期断言与单点标签接线断言（`ae26f38`）、两投影合并为一条
  `credit_scope_both`（`b58e7ea`）、存储层尾部反向分块读与久未签到账号修复（`b349ec3`）。

### 0.20.0 统计页重做（未单独发版，随 0.21.0 发布）

- 数据源由「定时采样余额快照」改为**积分明细倒推 + 各账号当前实际积分**；有真快照的
  那天取真值并标记为实测，推算值一律带 ≈（D39）。
- 月度（每天）/ 年度（每月）两张图，作用域三级（全部平台 / 单平台 / 单账号），
  每图三条曲线（积分 / 新增 / 消耗）；缺数据显示破折号，不用「暂无数据」盖过四种成因。
- 年度图纵轴从 0 起、单点实心标注、悬停卡几何统一走 `tipLayout`；坐标轴刻度改 `--muted`
  达到 4.5:1，并新增 `test/contrast.test.mjs`。

### 0.19.0（2026-11-30）

- 自绘标题栏（D38）、连签按本机每日快照严格推算（D37）、总览 KPI 改用明细聚合、
  平台 / 账号排序持久化、界面细节精简。

### 历史里程碑（压缩）

- **核心链路**：`ph-core` / `ph-vault` / `ph-store` / `ph-providers` / `ph-engine` /
  `ph-client` / `ph-update` / `ph-cli`；三平台签到、余额、旅行实机跑通。
- **导入三方式**：浏览器授权、本机导入（仅 Windows、只读）、手动令牌；按平台用户 id
  去重与自动合并（D19 / D21）。
- **桌面端**：托盘、悬浮球、开机自启、通知、三态主题、单实例、自动更新、卸载清理。
- **局域网与安卓**：PC HTTP 服务 + 配对码 + 持久配对；安卓双模式、WorkManager 补签、
  targetSdk 36 绕开 Android 17 本地网络保护。

---

## 二、关键决策

1. **不做云端**：凭据在 PC，签到必须在 PC 执行；手机经局域网使用 PC 账号（D03 / D15）。
2. **不读浏览器 localStorage / Cookie**：只用平台官方授权；本机导入读客户端存储（D16）。
3. **账号只按平台用户 id 去重**（D19）。
4. **SemVer 严格判定**：不兼容 = MAJOR，兼容新功能 = MINOR，兼容修复 = PATCH。
   版本单点在 `Cargo.toml [workspace.package] version`，`scripts/sync-version.ps1`
   同步其余三处；`dist/` 视为交付历史，不覆盖、不删除（D09）。
5. **设置项即改即存**；「恢复默认」按差异启用（D28）。
6. **数据目录默认跟随程序**：发行版 `<exe 所在目录>\data`；预览默认用已安装数据副本（D20）。
7. **图标资产不入库**：源文件在 `用户提供的文件/软件图标/`，脚本生成（D22）。
8. **网络 IO 不持引擎锁**（D32）；**一个刷新入口**（D33）；**补发按真实套餐与实际使用量**（D34）。
9. **界面上的数只有两种来源**：实测（平台给过的余额快照）或推算（由明细倒推）。
   实测不标 ≈、推算标 ≈；推算值不得当实测值展示或存储；缺数据显示破折号。
10. **统计页口径**（D39）：明细倒推 + 当前实际积分；四态文案按数据成因分派；
    **补拉只看用户正在看的月份**，不受本地证据门槛限制。
11. **断言盖两层**：函数对函数 + 组件接线；证据**看内容不看时间戳**（mtime 是拷贝时间）。
12. **分组交付节奏**（用户定）：改代码 + 有效测试 → 测试通过 → 提交 → 给验收步骤 →
    用户回「没问题」→ 更新文档 → 下一组；全部完成后全量测试并升版本。
13. **截图 / 录屏前先询问并取得限时同意**；安装任何应用前先询问，由用户决定安装路径。

详见 `DECISIONS.md` D01–D40。

---

## 三、未完成的待办

- [ ] **Windows 静默自替换**：需接 Tauri updater 签名链，暂不做（D08）；仍由安装向导确认。
- [ ] **`snapshot_all` 仍在锁内**：手动刷新余额采样仍持锁；若后续仍感卡顿可再拆。
- [ ] **历史套餐期无 remain 数据时按全额近似**：接口只返回最近一期剩余 / 已用。
- [ ] **安卓 0.21.0 未出包**：本次只发 Windows；下次按 `docs/ANDROID.md` 补 APK。
- [ ] **真机与双机验证欠账**：安卓包真机安装与运行、跨设备 `sync_merge` 双机实测、
      局域网端到端（均只有单测或模拟验证）。

无其他已知缺陷；新需求按 `docs/SPEC.md` 逐条对照。

---

## 四、路径与命令

| 项 | 值 |
|---|---|
| Windows 正式包 | `dist/积分枢纽PointHub_v0.21.0.exe`（便携）+ `_Setup.exe`（安装版）；Release 另存同内容 ASCII 副本 `PointHub_v0.21.0.exe`（只为避开 URL 编码） |
| 数据目录 | 发行版 `<exe 所在目录>\data`；预览默认复制已安装数据到 `dist\preview-clone\data`（D20） |
| 用户真机安装 | `D:\APP\积分枢纽PointHub\PointHub`，数据在 `D:\...\PointHub\data`——**不要动** |
| 局域网地址 | `http://<PC 内网 IP>:47821`，配对码见设置页 |
| 预览启动 | 双击 `1. 一键启动预览.bat`（默认已安装数据副本；`-Refresh` 重克隆） |
| Windows 打包 | `scripts\build-windows.ps1`；`-Installer` 同时出安装包 |
| 版本同步 | `powershell -File scripts\sync-version.ps1` |
| 前端测试 | `cd apps\desktop\ui; npm test`（224 项） |
| Rust 测试 | `cargo test --workspace`（226 项，另 2 条 perf 探针需 `--ignored`） |
| 桌面端测试 | `cd apps\desktop\src-tauri; cargo test`（25 项） |
| 前端构建 | `cd apps\desktop\ui; npm run build` |
| 发布自检 | `powershell -File scripts\verify-release.ps1`（加 `-Remote` 比对 Release 资产哈希） |
| 排障 | `phctl doctor` / `phctl status --data-dir <目录>`；日志在 `logs/` |

---

## 五、隐私与仓库卫生

- 仓库只跟踪源码与文档（**163 个文件**）；无 exe / apk / 数据文件 / 日志 / 凭据。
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
