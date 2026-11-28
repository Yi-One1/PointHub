# 项目进展交接（progress）

> 给新对话看的**当前快照**：只写结论与可验证事实，过程细节见 `CHANGELOG.md`、
> `docs/SPEC.md`、`DECISIONS.md`。最后更新：2026-11-29，当前版本 **v0.16.0**
> （工作区在开发积分明细，尚未发版）。测试基线：workspace 144 / 前端 133。
> 关键提交：0.16.0 收尾 `e8d91e6`；积分明细 `0154606`、`0ebbfd1`、`1f23210`、
> `e98de2c`、`b6fec7d`；本文件为交接快照。

仓库：`https://github.com/Yi-One1/PointHub`（`master`）
最新发布：<https://github.com/Yi-One1/PointHub/releases/tag/v0.15.0>

---

## 已完成的事项

- **核心链路**：Rust 共享核心（`ph-core` / `ph-vault` / `ph-store` / `ph-providers` /
  `ph-engine` / `ph-client` / `ph-update` / `ph-cli`）；三平台签到、余额、旅行均实机跑通。
- **三平台端到端（0.8.0）**：
  - WorkBuddy：活动制签到 + 派猫猫旅行（先领后派）。
  - Trae CN：`Cloud-IDE-JWT` + `X-Device-Id` + `X-User-Region: CN`；领取前先查状态
    （对已领重复 claim 也返回成功）。
  - Qoder CN：`campaigns` + `/claim`，余额为 `usage` 各配额桶 `remaining` 之和。
- **导入三方式**：浏览器授权（三平台，可续期）、本机导入（三平台客户端登录态，
  仅 Windows，只读）、手动令牌兜底；统一按平台用户 id 去重，旧重复记录导入时自动合并（D19）。
- **G1 WorkBuddy 5.6+ 本机导入（已验收）**：优先读客户端共享登录态
  （`%LOCALAPPDATA%\CodeBuddyExtension\Data\Public\auth\workbuddy-desktop.info`），
  支持 `$wbEncrypted` 加密信封；扫描不动客户端，点导入才以 Node 模式无窗口读一次密钥；
  旧 `checkin-rt.json` 兼容。导入面板三平台共用同一套步骤与按钮；
  「凭据存在哪」跳到设置 → 数据与安全并定位数据目录。
- **G2 总览 KPI（已验收）**：五张卡（积分总额 / 今日新增 / 今日消耗 / 本月领取总积分 / 今日已签）；
  新增取签到领取流水、消耗按 昨日余额 + 今日领取 − 今日余额 反推；本月领取只算本月签到到账；
  新增 ruby 红色积分图标，正负号定宽对齐。
- **G3 账号身份与分组（已验收）**：账号默认名取平台昵称（本机导入优先读客户端登录态），
  可就地改名且改过之后重导不覆盖；令牌指纹只在悬停提示里，行内显示「导入来源 · 签到时间」；
  账号页按平台拆成独立卡片，数量放在页面标题右侧。
- **G4 账号页布局细节（已验收）**：平台选择器改等宽换行网格，可容纳后续新增平台；
  删除图标与悬停框同心；授权步骤三步式；主内容区预留滚动条宽度，切换导入方式不再抖动。
- **G5 积分曲线与「统计」页（已验收）**：总览近 7 日三条平滑曲线（单调三次插值，
  不过冲、无采样断线不补 0），总额左轴 / 增减右轴，图例按图独立；左侧一级页面「统计」
  （本月每日可切月 + 本年度 12 个月可切年，年度横轴逐月全标）；平台按钮「近 7 日」；
  字号与图高按 `.trends-page` 作用域放大，不影响总览卡片与弹窗。
- **G6 各平台签到时间（已验收）**：设置页「签到与通知」新增「各平台签到时间」，
  每平台可改基准时刻与浮动窗口（0~30 分钟，0 = 不浮动），改动即改即存；总览平台面板头
  有「签到时间」跳转按钮。账号时间 = 平台基准 + 同平台分段错峰 + 段内按日确定性浮动；
  引擎在启动 / 改设置 / 增删账号 / 跨设备合并后重算。客户端模式下该区只显示说明、不给控件。
- **G6 验收修复**：时间控件的时钟图标改内联 SVG（非整数缩放下不再发糊）；
  账号名下方副标题不再单独用等宽字体，与页面其他小字一致，时间数字仍等宽对齐。
- **G7 活动与关于页（已验收）**：「最近活动」超过 4 条时出现「更多」，弹窗展示最多
  48 条流水并在窗内滚动；后端事件上限 12→48（手机远程视图同步）。关于页新增作者
  「毅One」、GitHub 仓库、Issues 反馈入口与 MIT 许可，删除「退出程序」；
  `open_project_link` 只放行仓库与 Issues 两个固定地址。
- **G8 更新内容展示（0.15.0）**：设置 → 更新检测到新版本时，在卡片内显示该版本
  Release 说明；标题 / 列表 / 引用轻量排版，长内容 240px 内滚动，说明为空不占位。
  数据来自 Releases API 的 `body`，无需新增后端请求。
- **0.16.0 签到金额兜底**：平台返回 `Claimed` 但没有积分数字时（Trae CN），
  用签到后快照的 `daily_credit` 补记；平台已回金额不覆盖。
- **0.16.0 最近活动清理**：每条显示平台标签（WorkBuddy / Trae / Qoder）；
  「今天已签」不再写入流水，历史记录在展示层过滤，失败 / 凭据失效仍保留。
- **积分明细（G1 已验收，未发版）**：
  - 入口：总览 / 账号页点击账号打开弹窗；左侧「积分明细」独立页。
  - 数据：WorkBuddy 官方 `get-user-request-usage` 消耗明细（单次最多 30 天）
    + 本机签到获得；后端合并后按时间倒序统一分页，每页严格 10 / 50 / 100 条。
  - 统计：`daily_series` 的「今日消耗」优先用官方日汇总，缺失才退回
    「昨日余额 + 今日领取 − 今日余额」反推。
  - 交互：今天 / 7 天 / 30 天 + 可点击自定义范围（最多 30 天）；表头冻结；
    列表随窗口高度伸缩，10 条大窗口无需滚动、50/100 条内层滚动；
    `‹ 当前页 ›` 翻页，点页码可输入跳转。
  - 官方只提供消耗流水，没有签到/奖励的获得流水；获得行由本机签到补齐并标「本机」。
  - 明细行走独立 Tauri 命令 `usage_detail`，不进 bootstrap；后端有 60 秒会话内行缓存，
    「刷新明细」可强制重取。
  - 提交：`0154606`（主体）、`0ebbfd1` / `1f23210` / `e98de2c` / `b6fec7d`（验收修复）。
- **多账号与调度**：独立凭据 / 排期 / 历史；逐账号签到 + 一键全部签到；
  时间规则见上条 G6，启动补签仍在。
- **签到稳定性（0.13.1）**：执行端指向「已不存在的设备」时启动自动收回本机；
  调度器只调度本机执行账号；失败退避（普通 30 分钟 / 凭据失效到次日）；
  失败通知按账号每天一次；总览「今日签到异常」提示条 + 立即重试。
- **Windows 桌面端**：托盘、悬浮球、开机自启、系统通知、三态主题、单实例（0.11.0）。
- **局域网与安卓**：PC HTTP 服务（47821）+ 6 位配对码 + 持久设备配对；
  安卓双模式（本机 / 连接电脑）；WorkManager 每天 00:16 后台签到、打开 App 补签（0.5~0.6）。
- **自动更新 / 卸载 / 数据目录（0.5.0）**：查 GitHub Releases、比较语义化版本；
  NSIS 卸载默认清账号数据（可勾选保留）；发行版数据目录跟随 exe、旧数据自动迁移（D20）。
- **图标体系（0.10~0.11）**：应用图标全链路、平台 logo、积分单位图标；
  小尺寸只从 256px 母图缩小；桌面图标缓存由 NSIS 钩子 + `SHChangeNotify` 重建。
- **防火墙自动放行（0.12.0）**：安装器写入按程序、仅本地子网的入站规则；
  已存在则跳过（原地升级不弹 UAC）；卸载时提权清除（D25）。
- **安卓应用内安装 + Keystore（0.12.0）**：APK 下到私有目录经 FileProvider 交系统安装器；
  `vault.bin` 改由 AndroidKeyStore 托管，旧 AES 仓首开自动重封（D26 / D27）。
- **设置页改造（0.13.0）**：独立全屏设置页、7 类固定分类、按关键词搜索；
  左栏「设置」改左下角齿轮；改动即改即存；分区恢复默认按差异启用；
  数据目录默认跟随程序（预览用 `dist\data` 且与正式版记录隔离，搬迁后清理旧目录）；
  镜像默认 `https://ghfast.top/`；查到新版本「检查」原地变「更新」；
  总览右侧提示新版本并可跳到更新分区。

---

## 关键决策

1. **不做云端**：凭据在 PC，签到必须在 PC 执行；手机经局域网使用 PC 账号（D03 / D15）。
2. **不读浏览器 localStorage / Cookie**：只用平台官方授权；本机导入读的是客户端存储（D16）。
3. **账号只按平台用户 id 去重**：不按别名、不按令牌片段（D19）。
4. **浏览器授权 = 每账号独立设备密钥**：换设备必须重新授权（D21）。
5. **SemVer 严格判定**：修用户可见故障 = PATCH；新增能力 = MINOR。
   版本单点在 `Cargo.toml [workspace.package] version`，`scripts/sync-version.ps1`
   同步其余三处；`dist/` 视为交付历史，不覆盖、不删除（D09）。
6. **设置项即改即存**：没有全局保存按钮；「恢复默认」按内容比较，与默认值一致时不可点。
7. **数据目录默认跟随程序**：发行版 `<exe 所在目录>\data`；一键预览用 `dist\data`，
   两种位置记录相互隔离（D20）。
8. **图标资产不入库**：源文件在 `用户提供的文件/软件图标/`，`scripts/gen-app-icons.py`
   生成 `src-tauri/icons/`；Android mipmap 构建前重写（D22）。
9. **两套图标素材**：完整底板用于桌面 / 任务栏 / 安装包 / launcher；透明标记用于
   侧栏 / 启动页 / 托盘 / favicon；小尺寸只缩小不放大。
10. **安卓构建补丁全部留在 `scripts/`**：`gen/` 不入库，每次构建幂等重打，
    细节见 `docs/ANDROID.md`。
11. **分组交付节奏（用户定）**：每组「改代码 + 加有效测试 → 测试通过 → 一次提交 →
    给验收步骤 / 清单 / 进度 → 用户回『没问题』→ 更新 README/CHANGELOG/progress → 下一组」。
    全部完成后跑全量测试并验收，最后统一升版本。
12. **单兵 / 团队按任务情况选（用户定）**：开工前先说明改动面与验证方式再决定，不事后解释；
    跨多 crate / 新命令 / 新组件且需独立回归 → 团队（实现 + QA 只读复核）；
    单文件或机械可复现的验证 → 单兵。G5、G6 走团队，G1–G4 单兵。
13. **G5 命名**：左侧一级页面叫「统计」（装的是按月/按年的汇总，不是预测），
    总览平台面板按钮叫「近 7 日」（直接说明弹窗内容），两处刻意不同名。
14. **G6 时间模型（已验收）**：平台基准 + 窗口按同平台账号数切成左闭右开的段，
    段内按「账号 id + 日期」确定性浮动（同一天恒定）。单账号时整段窗口都归它；
    末段保留右端点以铺满窗口；窗口 < 账号数 + 1 时界面告警"部分账号会落在同一分钟"。
    不开放单账号改时间；客户端模式不摆无效控件。规则已同步到 `DECISIONS.md` D06。

详见 `DECISIONS.md` D01–D29。

---

## 未完成的待办

- [ ] **G2 软件内网页登录 + Trae 官方明细**：Tauri `WebviewWindow::cookies()`
      登录并保存 Cookie（加密进 vault），接 Trae 网页明细接口。
- [ ] **G3 Qoder 官方明细**：网页 Cookie + CSRF，接 Credits histories。
- [ ] **G4 收尾**：全量测试、文档、语义化版本升级（预计 MINOR）、Windows / Android 构建与发布。
- [ ] **Windows 静默自替换**：需接 Tauri updater 签名链，暂不做（D08）；
      目前仍由安装向导确认。

---

## 其它需记录的内容

### 当前 Git 与改动范围

- G8 提交 = `3ca7f3c`（更新内容展示）；测试修复 `3967cf6`（午夜边界）。
- 积分明细（G1）= `0154606`，验收修复 `0ebbfd1`、`1f23210`、`e98de2c`、`b6fec7d`。
- 版本仍为 **0.16.0**，G4 收尾时再按语义化版本升级（新增功能，预计 MINOR）。
- v0.14.0 收尾 `8314dd8`；0.15.0 收尾 `878082e`；0.16.0 修复提交
  `d81a0f2`（金额兜底）、`c42fa6f`（活动清理），收尾 `e8d91e6`。
- tag `v0.16.0` 指向 `e8d91e6`，已推送 `master` 与 tag，Release 三资产上传完成。
- 网络备注：`github.com` 偶发解析到不可达 IP（如 20.6.7.17）；可临时用
  `140.82.112.4` 做本地 CONNECT 代理推送，`api.github.com` 通常仍可用。

### 2026-11-29 本机数据补录

- 原因：11/27 三个账号、11/28 WorkBuddy / Trae 的签到只记了「今天已签」，没有 +100。
- 处理：停程序 → 备份到 `%TEMP%\pointhub-data-backup-20261129-000610` → 只改
  `events.jsonl` 5 行（`delta=100`、文案「已领取（补录）」）→ 校验 → 重启。
- 校验：15 行 JSON 全通过；11/27 正积分签到 3 条、11/28 3 条；Qoder 11/28 未重复；
  `history.jsonl` / `accounts.json` 哈希未变。
- **同日第二次补录**：今天 00:14 Trae 的领取事件 `delta` 空 → 100、文案「（补录）」；
  备份 `%TEMP%\pointhub-data-backup-20261129-003059`；校验今天正积分签到 2 条、合计 200。
- 遗留：`D:\APP\积分枢纽PointHub\PointHub\data-backup-20261129-000555` 是首次被拦截时
  创建的空目录，需用户手动删除（工具无权访问该路径）。

### G6 复核记录与已知小瑕疵（避免新对话重复排查）

- 团队：工程师实现；QA 独立三轮只读复核，结论 PASS with nits。
- 三轮中修掉的真实缺陷：①同秒批量导入用 uuid 兜底导致顺序随机；②`hhmm_from_text`
  无行为测试；③段端点双方都能取到 + FNV 低位相关，4 账号 / 5 分钟窗口 83.6% 的天数撞同一分钟；
  ④UI 告警阈值 `>` 少算一格（`账号数 == 窗口 + 1` 时不告警）。均已修并有测试兜底。
- 未修的可延后项（不影响功能正确性）：预览显示「今天落点」而过了点后调度取「明日落点」；
  脏时分输入 `%24/%60` 静默归一；增删账号各写两次 `accounts.json`。

### 路径与命令

| 项 | 值 |
|---|---|
| Windows 正式包 | 0.16.0：`dist/积分枢纽PointHub_v0.16.0.exe`（5.5 MB）与 `_Setup.exe`（2.3 MB）；历史版本均在 `dist/` |
| Android 正式包 | 0.16.0：`dist/积分枢纽PointHub_v0.16.0.apk`（8.6 MB，arm64-v8a，versionCode 16000，debug 签名） |
| 数据目录 | 发行版 `<exe 所在目录>\data`；预览 `dist\data`；旧版首次启动自动迁移（D20） |
| 用户真机安装 | `D:\APP\积分枢纽PointHub\PointHub`，数据在 `D:\...\PointHub\data`——**不要动** |
| 局域网地址 | `http://<PC 内网 IP>:47821`，配对码见设置页 |
| 预览启动 | 双击 `1. 一键启动预览.bat`（按文件时间增量编译，无改动秒开） |
| Windows 打包 | `scripts\build-windows.ps1`；`-Installer` 同时出安装包；`-InstallerOnly` 只补安装包 |
| Android 打包 | `scripts\build-android.bat release --target aarch64`（构建缓存 `E:\Cache\Android_Build`） |
| 图标生成/校验 | `python scripts/gen-app-icons.py [--check]` |
| 前端测试 | `cd apps\desktop\ui`；PowerShell 下用 `$env:PATH = "D:\APP\Python 3.14.6;$env:PATH"; $f = Get-ChildItem test\*.test.mjs \| % FullName; node --test $f`（**119 项**；需 Python 带 Pillow。Git Bash 下用 `PATH="/d/APP/Python 3.14.6:$PATH" node --test test/*.test.mjs`） |
| Rust 测试 | `cargo test --workspace`（**136 项**）；桌面端 20 项：`cargo test -p pointhub --manifest-path apps\desktop\src-tauri\Cargo.toml` |
| 前端构建 | `cd apps\desktop\ui; npm run build`（内含 `tsc --noEmit`） |
| 防火墙手动修复 | `netsh advfirewall firewall add rule name="PointHub LAN" dir=in action=allow program="<exe 完整路径>" profile=domain,private,public remoteip=localsubnet`（需管理员） |
| 单实例验证 | `powershell -File scripts\test-single-instance.ps1`（需先 `cargo build` 出 debug exe） |
| 排障 | `phctl doctor` / `phctl status --data-dir <目录>`；日志在 `logs/` |

### 验证过的证据

- 当前基线：`cargo test --workspace` **138 项全绿**；桌面端 **20 项**；前端 **119/119**；
  `tsc --noEmit` 与 `vite build` 通过。
- 0.16.0 新增：签到金额兜底、平台标签、已签噪音过滤；引擎 36 项、前端 119 项。
- G5：QA 用 29,839 组随机样本验证曲线零越界；5 组变异（all 分支失效 / 去 `labelAll` /
  加回按钮 / 放大写成全局 / 菜单改回「趋势」）均能变红。
- G6：QA 独立仿真 1000 天 × n=2..5 × 窗口 5/30 碰撞率 0%；`cell_bounds` 192 组性质扫描通过；
  4 账号 × 30 天「同平台账号不撞分钟」行为级用例通过；变异（jitter 回退为闭区间）能变红。
- 0.13.1 修复用真实数据副本实测：三个账号 `executor` 从幽灵 id 收回本机、
  日志有记录、`phctl status` 恢复「已签」；预览版总览异常提示条出现并在补签后自动消失。
- 0.13.1 产物：Windows exe FileVersion 0.13.1（5.4 MB / 安装包 2.2 MB）；安卓包沿用 0.13.0。
- 0.14.0 产物：exe FileVersion 0.14.0（5.5 MB / 安装包 2.3 MB / APK 8.6 MB）；
  APK 核验 `versionCode=14000`、`arm64-v8a`、`Android Debug` 签名。
- 0.15.0 产物：exe FileVersion 0.15.0（5.5 MB / 安装包 2.3 MB / APK 8.6 MB）；
  APK 核验 `versionCode=15000`、`arm64-v8a`、`Android Debug` 签名。
- 0.16.0 产物：exe FileVersion 0.16.0（5.5 MB / 安装包 2.3 MB / APK 8.6 MB）；
  APK 核验 `versionCode=16000`、`arm64-v8a`、`Android Debug` 签名。
- 0.13.0 产物：Windows exe FileVersion 0.13.0（5.4 MB / 安装包 2.2 MB）；
  APK `versionName=0.13.0`、`versionCode=13000`、targetSdk 36、仅 arm64-v8a、8.5 MB，
  `apksigner verify` 通过（debug 证书）。
- 安卓：应用内安装、Keystore 旧仓迁移均真机走通；Redmi K80 Pro / Android 17 可连局域网。
- 防火墙：安装包实测写入 `PointHub LAN`（程序级 / `RemoteAddress=LocalSubnet`）；
  二次安装不弹 UAC，UAC 显示应用自身。
- 单实例：第二个进程 0.2 秒退出，首个窗口被唤起。
- 真实账号：Trae 余额约 1478、Qoder 余额 909；重复签到不重复领取。
- **未验证**：G6 真机 / 局域网端到端、真实上游签到是否按新时刻触发、
  跨设备 `sync_merge` 实测。

### 隐私与仓库卫生

- 仓库 **147** 个跟踪文件，最大为 `Cargo.lock`（约 150 KB）；无 exe / apk / 数据文件。
- `dist/`、`target/`、`gen/`、`node_modules/`、`.trae/`、`用户提供的文件/`、
  `GitHub上的参考项目/` 均不入库；运行产物 `debug.log` / `device.json` / `logs/` 已忽略。
- 用户真实账号数据只在本机 `data/`，永远不会被提交。
- 用户长期约束：安装任何应用前先询问；任何截图（窗口 / 区域 / 全屏 / 录屏）前先询问并取得明确同意，
  同意需限定有效时长；不擅自扩大范围。

### 接手时的第一件事

1. 当前功能已全部完成并发布；先看「未完成的待办」，没有新需求时保持现状即可。
2. 改代码前跑 `phctl doctor` 与 `cargo test --workspace` 确认环境；按 SemVer 判定版本。
