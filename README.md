# 积分枢纽 PointHub

[![CI](https://github.com/Yi-One1/PointHub/actions/workflows/test.yml/badge.svg)](https://github.com/Yi-One1/PointHub/actions/workflows/test.yml)
[![Release](https://img.shields.io/github/v/release/Yi-One1/PointHub?display_name=tag)](https://github.com/Yi-One1/PointHub/releases/latest)
[![License](https://img.shields.io/github/license/Yi-One1/PointHub)](LICENSE)
![Platform](https://img.shields.io/badge/platform-Windows%20%7C%20Android-4a7c59)

多平台 AI Agent 账号的**每日积分自动签到**、**积分看板**与**双端互通**工具。
Windows 桌面端 + Android 手机端，数据只在本机。

> **仅用于管理你本人合法持有的账号。** 本项目调用的是各平台的非公开接口，
> 可能违反平台服务条款、可能因平台改版失效、可能导致账号异常。
> 使用前请自行判断，风险自担。本项目与任何平台官方无隶属或合作关系。

## 功能

| 能力 | WorkBuddy | Trae CN | Qoder CN | 华为云码道 | 豆包工作 |
|---|---|---|---|---|---|
| 每日自动签到 | 已实机验证 | 已实机验证 | 已实机验证 | 已实机验证 | 不支持代签：打开官方客户端手动签 |
| 积分余额 | 已实机验证 | 已实机验证 | 已实机验证 | 已实机验证 | 已实机验证 |
| 长效令牌自动续期 | 已实机验证 | 已实机验证 | 已实机验证 | 已实机验证 | 网页会话，过期重登 |
| 派猫猫旅行 | 签到后自动执行 | — | — | — | — |
| 积分明细 | 官方消耗 + 发放 | 官方消耗 + 发放 | 官方消耗 + 网页登录明细 | 官方消耗 + 发放 | 官方逐笔消耗 + 发放（近 30 天） |
| 多账号 | 支持 | 支持 | 支持 | 支持 | 支持 |

- **总览**：五张 KPI、按平台分组、近 7 日曲线、最近活动；连签按本机记录严格推算。
- **统计**：月度 / 年度两张图，作用域可按平台、账号切换；缺官方明细的日子明确标注；
  图例是带复选框的胶囊按钮，点一下即可显示 / 隐藏对应曲线。
- **双端**：Windows 与 Android 一套界面；手机可选「本机模式」或「连接电脑」做遥控器，
  凭据不跨设备。
- **自动化**：调度器常驻，按平台基准时刻 + 浮动窗口执行；失败退避，通知只在有动作时发。
- **操作记录**：关键操作写入 `logs/ops.log`；预览终端用绿色 `[操作]` 显示摘要、暗灰 `[运行]`
  显示详细日志并抑制重复刷屏。
- **托盘**：关闭窗口默认隐藏到托盘（可选退出程序并二次确认）、开机静默启动、
  左键单击与双击动作各自可配（无操作 / 打开软件界面）；右键菜单含一键签到、打开软件界面、
  版本号（灰显）与退出。
- **悬浮胶囊**：默认造型为「能量胶囊」——横向磨砂玻璃胶囊显示账号/合计与主数值，右侧圆环
  显示今日签到进度和待签数；左键单击默认展开 / 收起账户卡片（可选无操作 / 打开软件界面），
  左键双击默认打开软件界面（可选无操作 / 展开 / 收起卡片），拖动移动；窗口固定尺寸、
  展开不缩放不闪屏，收起时胶囊外的透明区域点击穿透；展开卡片不再复用
  主窗口关闭时的同步建窗路径，主窗口被销毁后也能稳定重新打开。
  设置里增加 `ball.skin` 字段备用，嫩芽灵宠 / 积分小管家 / 能量星环三套方案与切换约定见
  [`docs/design/ball-skins.md`](docs/design/ball-skins.md)。

<details>
<summary>各平台明细与登录态说明</summary>

积分明细优先用官方数据；官方没有获得的流水时，用本机签到记录补齐并标「本机」。

- **WorkBuddy**：官方消耗 + 积分包发放（活动 / 礼包 / 额外赠送），补查已过期历史包；
  套餐额度按体验版 500 / 标准版 2000 / 高级版 4000 / Buddy One VIP 20000 适配。
- **Trae CN / 华为云码道**：官方明细需要网页登录态，在「账号导入」里登录一次即可同时
  保存令牌与网页会话。Trae 的官方消耗、积分包发放按天合并；华为读取「使用明细」的逐条
  消耗与「获取明细」的活动发放。
- **Qoder CN**：每日 100 Credits 走活动模型，每天 10:00 刷新；以接口返回为准，没有活动
  时显示「无签到活动」并暂停自动尝试，不报错、不计入失败。
- **豆包工作**：消耗来自官方额度消耗明细，发放来自额度包；接口只给到期时间，
  发放日按 30 天有效期反推，明细行会标注。官方只保留最近 30 天。

网页登录态不是永久的：华为门户实测 5–16 小时，程序每 20 分钟轻量访问一次尽量续住；
Trae 网页会话也会过期，程序运行期间由明细自动刷新（默认每 30 分钟）带着续期。
Trae 网页明细请求 `api.trae.cn`，Cookie 也只取发给该域名的项（`api.trae.cn` 或 `trae.cn`
父域）。此前误发到 `www.trae.cn` 时被该域名网关以纯文本 403「路由已封禁」拦截，并非请求
过于频繁；真失效时到「账号导入」重新登录即可，不用删账号。

</details>

## 下载与安装

到 [Releases](https://github.com/Yi-One1/PointHub/releases/latest) 下载最新版。

| 文件 | 用途 |
|---|---|
| `积分枢纽PointHub-v<版本>-x64-setup.exe` | 安装版，支持应用内无感更新（推荐） |
| `积分枢纽PointHub-v<版本>-x64-portable.zip` | 便携版，解压即用，更新需手动替换 |

- 系统要求：Windows 10/11（自带 WebView2），x64。
- 便携 zip 内是 `pointhub.exe`、`README.txt`、`LICENSE`，没有外层文件夹；
  `data/` 由程序首次运行在 exe 同目录生成。
- `dist/` 里的文件名带中文前缀；上传到 Release 时 GitHub 会过滤资产名里的非 ASCII
  字符，线上名变成 `PointHub-v<版本>-x64-setup.exe` / `…-portable.zip`。本地文件不变，
  更新器按 `-<架构>-setup.exe` 后缀匹配，不影响下载与升级。
- 安卓包不随每次发布提供：最新正式包仍是
  [v0.18.1](https://github.com/Yi-One1/PointHub/releases/tag/v0.18.1)；0.19.0 起（含当前
  0.30.0）只发 Windows 包，不出安卓包。

## 快速开始

1. **添加账号**：账号页点「登录并添加账号」，在应用内登录窗口完成授权；
   或 Windows 上点「本机导入」，读取本机已登录客户端的登录态（只读，不改客户端文件）。
2. **签到**：总览页「一键签到」，或在设置里配置各平台签到时间，交给调度器自动跑。
3. **看数据**：总览看余额与今日状态，积分明细页看逐笔流水，统计页看月/年趋势。
4. **手机接入**（可选）：设置 → 手机访问，打开局域网访问，记下地址与 6 位配对码；
   手机与电脑同一 Wi-Fi，在 App 的「设置 → 连接方式」里填地址和配对码。
   不想装 App 时，手机浏览器打开地址、输配对码也能用。
5. **更新**：检查到新版本后，标题栏左侧（软件名右侧）出现「新版本 vX.Y.Z」胶囊与「更新」按钮：
   点胶囊直达 设置 → 更新 查看按 Markdown 排版好的更新内容，点「更新」直接下载安装，
   安装版会静默覆盖并自动重开；设置 → 更新 里的按钮同样可用。

<details>
<summary>启动、托盘与更新规则</summary>

启动与关闭（默认）：开机自启动开、启动时最小化开（仅开机自启那一次）、
左键单击托盘图标「无操作」、左键双击托盘图标「打开软件界面」、关闭窗口时「隐藏到托盘」
（隐藏时销毁主窗口 WebView2 释放内存，再次打开直接恢复到上次页面，不先闪总览；重启软件默认打开总览）。
关闭窗口时也可改为「退出程序」（切换时有二次确认）。托盘右键菜单：
一键签到 / 打开软件界面 / 版本号（灰显）/ 退出。

更新按运行形态分流：

- 安装版：下载完成后静默覆盖安装并自动重新打开；
- 预览版 / 便携版：不自动覆盖，下载后点「运行安装包」走安装向导；便携 zip 需手动替换；
- 安卓：应用内下载 APK 并调起系统安装器；
- 检查到新版本时标题栏左侧（软件名右侧）显示版本胶囊（打开 设置 → 更新）与「更新」按钮（直接下载，
  显示进度）；更新内容按 Markdown 预览样式渲染；
- 下载使用独立超时、自动走系统代理，断线 / 429 / 5xx 保留断点并最多重试 3 次；
- 更新器只认 `-<架构>-setup.exe`（安卓为 `-<架构>.apk`）；便携 zip 与旧名包不参与自动更新；
- 下载有进度条、百分比与总大小；更新源可配镜像。

0.28.0 曾额外提供一个旧名 `PointHub_v0.28.0_Setup.exe` 给更早版本的更新器，仅此一次；
0.28.0 之前的安装版需先升到 0.28.0，再升到最新版（当前为 0.30.0）。

</details>

<details>
<summary>自动刷新规则</summary>

自动刷新在后台常驻运行，主界面隐藏、最小化或关闭到托盘时都不停：

- 积分余额自动刷新：默认开启，每 1 分钟一次；可关闭，开启时可选 30 秒 / 1 分钟 / 5 分钟 / 10 分钟；
- 积分明细自动刷新：默认开启，每 30 分钟一次；可关闭，开启时可选 10 分钟 / 30 分钟 / 1 小时 / 2 小时；
- 关闭某项自动刷新时，对应档位仍显示但置灰不可编辑；手动点「刷新」仍同时刷新余额与明细。

</details>

<details>
<summary>手机连不上电脑？</summary>

1. 手机与电脑在同一 Wi-Fi（访客网络、不同网段都不行）；
2. 地址要带端口，形如 `192.168.1.5:47821`；
3. 配对码 5 分钟一换、用一次就作废，过期回电脑看新码；
4. 防火墙：安装版安装时已放行本地子网；便携版首次运行选「专用网络」允许；
5. Android 17 的本地网络保护：本项目构建时把 `targetSdk` 固定为 36，装官方产物直接可用，
   自行出包别改回 37。

</details>

## 从源码构建

需要：**Rust 1.80+**、**Node 18+**、Windows 10/11。跑前端图标测试另需
**Python 3 + Pillow**（`pip install pillow`）。

### 一键预览（不打包）

```powershell
pwsh -NoProfile -File ".\1. 一键启动预览.ps1"
```

用当前源码启动，默认复用已安装版本的数据副本（`dist\preview-clone\data`）；
`-Refresh` 重新克隆。终端实时显示日志：**关终端即退软件，软件退出终端也关闭**。
没改动的部分跳过编译，什么都没改时秒开。终端里 `[操作]` 绿色摘要显示你在软件里的动作
（启动/退出、窗口与托盘、悬浮胶囊、手动刷新/签到、登录导入、账号与设置变更）；
`[运行]` 暗灰显示后台详细日志，3 秒内重复的同一行只显示一次，失败摘要用黄色标出。

### 打包

```powershell
# 便携 zip + 安装包
pwsh -NoProfile -File scripts/build-windows.ps1 -Installer
```

产物在 `dist/`：`积分枢纽PointHub-v<版本>-x64-setup.exe` 与 `…-portable.zip`。
版本号只在 `Cargo.toml` 的 `[workspace.package] version` 维护，脚本会同步其余四处；
`dist/` 视为已交付历史，同版本重打要显式加 `-Replace`（旧包移到 `dist\_superseded\`）。
旧版本包统一归档在 `dist/历史版本/`。

打包后自检：

```powershell
pwsh -NoProfile -File scripts/verify-release.ps1           # 版本、产物、zip 内容、新鲜度
pwsh -NoProfile -File scripts/verify-release.ps1 -Remote   # 再比对 GitHub Release 资产哈希
```

### 测试

```powershell
cargo test --workspace                          # 307 项（另 2 条 perf 探针 ignored）
cargo test --manifest-path apps/desktop/src-tauri/Cargo.toml   # 88 项
cd apps/desktop/ui; npm test                    # 301 项
pwsh -NoProfile -File scripts/tests/artifact-names.tests.ps1   # 命名 10 项
```

### Android

打包链路与五个 Windows 专属坑见 [`docs/ANDROID.md`](docs/ANDROID.md)：

```bat
scripts\build-android.bat release --target aarch64
```

产物复制为 `dist\积分枢纽PointHub-v<版本>-arm64.apk`。构建脚本用 PowerShell 7
（`pwsh`），需要设置 `ANDROID_HOME` 与 `JAVA_HOME`。

## 项目结构

```
PointHub/
├── crates/                  Rust 共享核心（Windows 与 Android 共用）
│   ├── ph-core/             领域模型：平台、账号、凭据、快照、调度
│   ├── ph-vault/            凭据加密仓（Windows DPAPI / 安卓 Keystore）
│   ├── ph-store/            数据仓：账号、设置、历史（原子写入）
│   ├── ph-providers/        平台适配：workbuddy / trae / qoder / codearts / doubao
│   ├── ph-engine/           编排：取凭据→刷新→签到→回写→记账
│   ├── ph-client/           手机端客户端：连接电脑、远程签到、远程快照
│   ├── ph-update/           查 Releases、比较版本、下载安装包
│   └── ph-cli/              phctl 命令行内核
├── apps/desktop/
│   ├── src-tauri/           Tauri 2 外壳：托盘、悬浮球、开机自启、通知
│   └── ui/                  React + TypeScript 界面（双端复用）
├── docs/                    SPEC / 架构 / 构建 / 安卓 / ADR
├── packaging/               便携 zip 里的说明模板
├── scripts/                 构建与打包脚本（lib/artifact-names.ps1 是命名唯一来源）
├── progress.md              当前进展交接（新对话先看）
├── CHANGELOG.md             逐版变更
├── DECISIONS.md             决策台账
└── CONTEXT.md               术语表
```

## 文档

| 文档 | 内容 |
|---|---|
| [`progress.md`](progress.md) | 当前状态、已完成、待办与接手说明 |
| [`CHANGELOG.md`](CHANGELOG.md) | 逐版变更记录 |
| [`docs/SPEC.md`](docs/SPEC.md) | 需求逐条对照与验收状态 |
| [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md) | 架构与数据流 |
| [`docs/BUILD-WINDOWS.md`](docs/BUILD-WINDOWS.md) | Windows 打包与发布细节 |
| [`docs/ANDROID.md`](docs/ANDROID.md) | 安卓构建的五个坑与出包流程 |
| [`DECISIONS.md`](DECISIONS.md) | 重大取舍（ADR） |
| [`CONTEXT.md`](CONTEXT.md) | 术语表 |

## 命令行

界面出问题时，先用 `phctl` 把「是不是软件的错」分清楚：

```bash
phctl doctor          # 环境自检 + 平台能力矩阵
phctl account list
phctl status          # 积分与今日签到状态
phctl checkin         # 一键全部签到
phctl plan            # 每个账号下次执行时间
```

`phctl` 默认用自己 exe 同目录的 `data`；要和桌面端共用账号，让两者在同一目录，
或传 `--data-dir "<安装目录>\data"`。

## 数据与安全

| 项目 | 位置 / 做法 |
|---|---|
| 数据目录 | `<程序所在目录>\data`，可在设置里改 |
| 令牌 | 只存在 `vault.bin`，Windows 用 DPAPI、安卓用 AndroidKeyStore 加密 |
| 账号元数据 | `accounts.json`（不含令牌） |
| 积分历史 | `history.jsonl`（追加写） |
| 日志 | `logs/YYYY-MM-DD.log`（后台详细运行日志，不含令牌明文）、`logs/ops.log`（关键操作摘要）、`logs/login.log`（登录/导入诊断） |

程序不会把凭据发到平台官方域名以外的地方。

## 参与贡献

- 问题与建议：[Issues](https://github.com/Yi-One1/PointHub/issues)
- 欢迎 PR；改动前先跑一遍测试（见上文「测试」），提交信息写清动机。
- 提 issue 请附版本号、系统版本与复现步骤；日志在 `logs/` 目录，先检查是否含账号信息。

## 许可证

[MIT](LICENSE)。参考过的公开项目与协议边界写在 `DECISIONS.md` 的 D11：
其中两个仓库没有 LICENSE，因此只借鉴接口事实、未复制代码。
