# Windows 构建避坑

项目应放在**纯 ASCII 路径**（例如 `D:\Projects\PointHub`）。早期放在含中文的目录下，
下面这些坑都是那时踩出来的。**换机器或换目录时仍可能复现**，所以按「随时可能含中文」
记录：Windows 工具链里有一批组件不吃非 ASCII 路径。
安卓侧的五个坑见 [ANDROID.md](ANDROID.md)，本文记录桌面端与 Cargo 侧的坑。

## 增量编译卡死（现象最像「程序挂了」，其实不是）

**现象**：`cargo build` / `cargo test` 长时间没有任何输出，最后一次输出停在
`Compiling <某个 crate>`。任务管理器里 `rustc.exe` 活着，但 CPU 时间几乎不涨
（实测 17 分钟只用了 5 秒）。最后进程自己以 `exit 1` 退出，**且没有任何错误信息**。

**根因**：`target/debug/incremental/` 下的会话锁文件在非 ASCII 路径上删不掉，
rustc 启动时先去清理上一轮的锁，被系统拒绝：

```
warning: error deleting lock file for incremental compilation session directory
  `\\?\E:\...\target\debug\incremental\xxx\s-xxx.lock`: 拒绝访问。 (os error 5)
```

清不掉就一直等锁。日志里那几行 `拒绝访问` 是唯一线索，很容易被当成无关警告划过去。

**判定方法**（不用猜）：

```powershell
# CPU 时间不涨 = 在等锁，不是在编译
Get-Process rustc | Select-Object Id,CPU,StartTime
```

隔 5 秒再看一次 `CPU`，若几乎不变即可确诊。线程状态会显示 `Wait` / `EventPairLow`。

**绕法**（已落地）：仓库根目录 `.cargo/config.toml` 关掉增量编译。

```toml
[build]
incremental = false
```

代价是 Rust 代码改动后重编稍慢；本项目主要改 TypeScript，Rust 改动频率低，稳定性优先。

**另一种触发方式**：同时跑两个 cargo（例如上一个后台任务没结束就又开一个），会争抢
`target/debug/.cargo-build-lock`，报 `failed to open: ...\.cargo-build-lock`。
看到这个错就先确认没有残留的 `cargo.exe` / `rustc.exe`，别急着删锁文件。

**强杀后的清理**：被超时强杀过的编译，`target/debug/incremental` 里会留下无主锁。
直接整目录删掉即可，Cargo 会自己重建：

```bash
rm -rf apps/desktop/src-tauri/target/debug/incremental
```

## 编译很慢是否正常

首次全量编桌面端约 **9~10 分钟**（含 ph-core/ph-store/ph-providers/ph-engine
与 Tauri 外壳）。之后是增量：只改 Rust 约 22 秒；只改 UI 则前端 1.4 秒 + Rust 重编
（Tauri 把前端产物在编译期嵌入 exe，所以 UI 改动也会触发 Rust）。

如果远超这个量级且 CPU 不动，按上一节判定是否为等锁。

## 产物不覆盖（版本号规则）

`dist/` 里已出的包视为交付历史，脚本默认拒绝覆盖，逼你先想清楚这次该升哪一位。

**同版本重打**（只在「包本身有问题、代码没变」时用）：

```powershell
pwsh -NoProfile -File scripts/build-windows.ps1 -Installer -Replace
```

`-Replace` 不会删旧文件，而是把它移到 `dist\_superseded\<原名>.<时间戳>.bak`，
再放新构建；事后可比对新旧字节数差多少，判断到底是「重打」还是「改过代码」。

`dist/` 里放的是**已交付的历史版本**，不是工作区。构建脚本的规矩：

- 目标文件已存在 → **直接报错退出**，不覆盖、不删除
- 要再出一版 → 先升 `Cargo.toml` 的 `[workspace.package] version`

升哪一位按语义化版本判定（0.x 阶段也一样）：

| 改了什么 | 升哪一位 | 例子 |
|---|---|---|
| 修 bug、改文案、补日志 | PATCH | 0.2.0 → 0.2.1 |
| 新增功能、新增命令、新增平台 | MINOR | 0.2.1 → 0.3.0 |
| 破坏兼容（数据格式、接口、配置项不兼容） | 0.x 阶段用 MINOR；1.0.0 起用 MAJOR | 0.3.0 → 0.4.0 |

版本号在四处出现（workspace `Cargo.toml`、桌面端 `Cargo.toml`、`tauri.conf.json`、
`ui/package.json`），脚本以 workspace `Cargo.toml` 为准自动同步其余三处；
`package-lock.json` 的根版本也由 `scripts/sync-version.ps1` 一并同步，两处
`Cargo.lock` 由构建自动刷新。程序内显示的版本取自 `CARGO_PKG_VERSION`，不会各说各话。

## 产物命名与发布副本

命名规则只有一份：`scripts/lib/artifact-names.ps1`。打包、自检、安卓复制都从那里取名字，
不要在脚本里再拼一遍。

| 用途 | 文件名 |
|---|---|
| 本地交付（`dist/`） | `积分枢纽PointHub-v<版本>-<架构>-setup.exe` |
| 本地交付（`dist/`） | `积分枢纽PointHub-v<版本>-<架构>-portable.zip` |
| 本地交付（`dist/`） | `积分枢纽PointHub-v<版本>-<架构>.apk` |
| GitHub 发布（`dist/release/`） | `PointHub-v<版本>-<架构>-setup.exe` |
| GitHub 发布（`dist/release/`） | `PointHub-v<版本>-<架构>-portable.zip` |
| GitHub 发布（`dist/release/`） | `PointHub-v<版本>-<架构>.apk` |

- **架构**按构建机推导：x86_64 → `x64`，aarch64 → `arm64`；其它架构直接报错，不出包。
- **两套名字是同一份字节**：`dist/` 放中文名给本地交付；上传 GitHub 前从
  `dist/release/` 取 ASCII 名，避开中文资产名被过滤或改写的问题。`verify-release.ps1`
  会逐字节比对，不一致就失败。
- **便携包是 zip**，里面固定三个文件：`pointhub.exe`、`README.txt`（版本与架构已填好）、
  `LICENSE`。没有外层文件夹，解压即用；`data/` 由程序首次运行生成。
  说明模板在 `packaging/README-portable.txt`，打包时替换 `{version}` / `{arch}`。
- **旧名兼容包只发一次**：0.28.0 的 Release 额外带一个
  `PointHub_v0.28.0_Setup.exe`，给 0.28.0 之前出厂、只认 `_Setup.exe` 的更新器用。
  构建时加 `-LegacySetup` 生成，之后各版本都不要再加。

```powershell
# 0.28.0 发布用：新名两个包 + ASCII 副本 + 一次性旧名安装包
pwsh -NoProfile -File scripts/build-windows.ps1 -Installer -LegacySetup

# 之后各版本：只要新名
pwsh -NoProfile -File scripts/build-windows.ps1 -Installer
```

自检同时看本地包与发布副本：

```powershell
pwsh -NoProfile -File scripts/verify-release.ps1              # 0.28.0 之前/之后的通用检查
pwsh -NoProfile -File scripts/verify-release.ps1 -LegacyAlias # 0.28.0：要求旧名兼容包存在
pwsh -NoProfile -File scripts/verify-release.ps1 -Remote      # 再比对 GitHub 资产的哈希
```

它核对：版本五处一致（含 `package-lock.json`）；两个新名产物存在；安装包与 zip 内 exe
的 `FileVersion` 等于版本号；zip 只有根级三个文件；产物比最新源码新；`dist/release/`
的副本与本地区字节一致；`-LegacyAlias` 时旧名包与安装包一致。

命名规则本身有单元测试，改完脚本先跑它：

```powershell
pwsh -NoProfile -File scripts/tests/artifact-names.tests.ps1
```

## 不打包也能验收：`1. 一键启动预览.ps1`

项目根目录下运行即可。Windows 默认双击 `.ps1` 会用记事本打开，请右键选择
「使用 PowerShell 运行」，或在终端执行：

```powershell
pwsh -NoProfile -File ".\1. 一键启动预览.ps1"
```

它按**文件时间**决定编不编，不是每次都全跑：

| 情况 | 行为 | 实测耗时 |
|---|---|---|
| 什么都没改 | 直接运行 `target\debug\pointhub.exe` | 秒开 |
| 只改界面 | `npm run build` → 编 Rust | 前端 1.4s + Rust 22s |
| 改了 Rust | 只编 Rust | 约 22s |

为什么改界面也要重编 Rust：Tauri 在前端产物在**编译期嵌入可执行文件**，
不是运行时读目录。

- **不产出发布包**，看的是当前源码
- 启动前会关闭正在运行的 PointHub，避免单实例抢占旧窗口
- 默认带 `-CloneData`：从注册表找到已安装版本，把它的 `data` 复制到
  `dist\preview-clone\data` 再运行，安装目录只读不写；副本会复用，
  加 `-Refresh` 才会重新克隆
- 没有安装版时退回项目内 `dist\data`；也可 `-DataDir <目录>` 指定来源
- 终端窗口会实时输出软件日志：**关掉终端 = 退出程序；在软件里退出 = 终端自动关闭**

## 脚本文件必须是纯 ASCII（或带 BOM）

第 5 个坑，也是最阴的一个：**Windows PowerShell 5.1 读无 BOM 的 `.ps1` 时用系统 ANSI 代码页**，
UTF-8 的中文注释会被解成乱码，进而吃掉引号，报一堆莫名其妙的「表达式缺少 }」。

```
表达式或语句中包含意外的标记")"
```

`.bat` 同理（cmd.exe 按 GBK 读）。三条应对：

> 根目录的 `1. 一键启动预览.ps1` 含中文提示，已保存为 UTF-8 BOM；
> `scripts/preview.ps1` 仍保持纯 ASCII。

1. **首选纯 ASCII**：脚本里的中文一律挪进文档；确实需要中文（比如产物文件名）用码点拼：

   ```powershell
   $cnName = -join ([char[]](0x79EF, 0x5206, 0x67A2, 0x7EBD))   # 积分枢纽
   ```

2. **改 JSON 别用 `Get-Content -Raw` 裸读**：PS 5.1 默认按 ANSI 解，中文会被写坏。
   必须 `-Encoding UTF8` 读、`UTF8Encoding($false)` 写（带 BOM 的 JSON 会让 serde_json 报错）。
3. **`-replace` 不支持脚本块**（那是 PS 6+）。写成脚本块的话，它会把**脚本块的源码文本**
   写进文件——JSON 当场废掉。用 `[regex]::Replace($raw, $pattern, ('${1}' + $v + '${2}'))`。

