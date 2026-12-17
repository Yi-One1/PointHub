# PointHub 一键预览启动器
#
# 用当前源码构建并启动最新版（不打包），适合验收：
#   - 启动前关闭所有正在运行的 PointHub，避免单实例抢占旧窗口
#   - 复用 scripts\preview.ps1 的增量构建与数据副本逻辑
#   - 终端实时显示软件日志；关闭终端会同时结束软件
#   - 软件退出后脚本结束，终端窗口自动关闭
#
# 用法：
#   pwsh -NoProfile -File ".\1. 一键启动预览.ps1"
#   pwsh -NoProfile -File ".\1. 一键启动预览.ps1" -Refresh
#
# Windows 默认把 .ps1 关联到记事本，双击不会运行；请右键选择
# “使用 PowerShell 运行”，或在终端里执行上面的命令。

[CmdletBinding()]
param(
    [switch]$Refresh,
    [string]$DataDir,
    [Parameter(ValueFromRemainingArguments = $true)]
    [string[]]$AppArgs
)

$ErrorActionPreference = 'Stop'
$root = $PSScriptRoot
$previewScript = Join-Path $root 'scripts\preview.ps1'
$exe = Join-Path $root 'apps\desktop\src-tauri\target\debug\pointhub.exe'

function Write-Step {
    param([int]$Number, [string]$Text)
    Write-Host ''
    Write-Host "[$Number/4] $Text" -ForegroundColor Cyan
}

function Write-Detail([string]$Text) {
    Write-Host "      $Text" -ForegroundColor DarkGray
}

function Pause-OnError {
    if (-not [Console]::IsInputRedirected) {
        Read-Host '按回车关闭窗口' | Out-Null
    }
}

# 全局规则要求 PowerShell 7；被 5.1 打开时自动换到 pwsh。
if ($PSVersionTable.PSVersion.Major -lt 7) {
    $pwsh = Get-Command pwsh -ErrorAction SilentlyContinue
    if (-not $pwsh) {
        Write-Host '需要 PowerShell 7（pwsh），当前版本太低。请先安装 PowerShell 7。' -ForegroundColor Red
        Pause-OnError
        exit 1
    }
    & $pwsh.Source -NoProfile -File $PSCommandPath @PSBoundParameters
    exit $LASTEXITCODE
}

[Console]::OutputEncoding = [System.Text.UTF8Encoding]::new()
$OutputEncoding = [System.Text.UTF8Encoding]::new()
try { $Host.UI.RawUI.WindowTitle = 'PointHub 预览 - 关闭本窗口将退出软件' } catch {}

# Job 对象：终端进程消失时，系统连同子进程一起结束。
if (-not ('PointHubJob' -as [type])) {
    Add-Type -TypeDefinition @'
using System;
using System.ComponentModel;
using System.Runtime.InteropServices;

public static class PointHubJob
{
    [StructLayout(LayoutKind.Sequential)]
    private struct JOBOBJECT_BASIC_LIMIT_INFORMATION
    {
        public long PerProcessUserTimeLimit;
        public long PerJobUserTimeLimit;
        public uint LimitFlags;
        public UIntPtr MinimumWorkingSetSize;
        public UIntPtr MaximumWorkingSetSize;
        public uint ActiveProcessLimit;
        public UIntPtr Affinity;
        public uint PriorityClass;
        public uint SchedulingClass;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct IO_COUNTERS
    {
        public ulong ReadOperationCount;
        public ulong WriteOperationCount;
        public ulong OtherOperationCount;
        public ulong ReadTransferCount;
        public ulong WriteTransferCount;
        public ulong OtherTransferCount;
    }

    [StructLayout(LayoutKind.Sequential)]
    private struct JOBOBJECT_EXTENDED_LIMIT_INFORMATION
    {
        public JOBOBJECT_BASIC_LIMIT_INFORMATION BasicLimitInformation;
        public IO_COUNTERS IoInfo;
        public UIntPtr ProcessMemoryLimit;
        public UIntPtr JobMemoryLimit;
        public UIntPtr PeakProcessMemoryUsed;
        public UIntPtr PeakJobMemoryUsed;
    }

    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    private static extern IntPtr CreateJobObject(IntPtr attributes, string name);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool SetInformationJobObject(IntPtr job, int infoClass, IntPtr info, uint infoLength);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool AssignProcessToJobObject(IntPtr job, IntPtr process);

    [DllImport("kernel32.dll", SetLastError = true)]
    private static extern bool CloseHandle(IntPtr handle);

    private const int JobObjectExtendedLimitInformation = 9;
    private const uint JobObjectLimitKillOnJobClose = 0x2000;

    public static IntPtr Create()
    {
        IntPtr job = CreateJobObject(IntPtr.Zero, null);
        if (job == IntPtr.Zero) throw new Win32Exception(Marshal.GetLastWin32Error());

        var info = new JOBOBJECT_EXTENDED_LIMIT_INFORMATION();
        info.BasicLimitInformation.LimitFlags = JobObjectLimitKillOnJobClose;

        int size = Marshal.SizeOf(typeof(JOBOBJECT_EXTENDED_LIMIT_INFORMATION));
        IntPtr buffer = Marshal.AllocHGlobal(size);
        try
        {
            Marshal.StructureToPtr(info, buffer, false);
            if (!SetInformationJobObject(job, JobObjectExtendedLimitInformation, buffer, (uint)size))
                throw new Win32Exception(Marshal.GetLastWin32Error());
        }
        catch
        {
            CloseHandle(job);
            throw;
        }
        finally
        {
            Marshal.FreeHGlobal(buffer);
        }
        return job;
    }

    public static void Assign(IntPtr job, IntPtr process)
    {
        if (!AssignProcessToJobObject(job, process))
            throw new Win32Exception(Marshal.GetLastWin32Error());
    }

    public static void Close(IntPtr job)
    {
        if (job != IntPtr.Zero) CloseHandle(job);
    }
}
'@
}

function Get-LogOffset {
    param([string]$Path)
    try {
        $fs = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
        try {
            $length = $fs.Length
            if ($length -eq 0) { return [long]0 }
            $buffer = [byte[]]::new($length)
            $read = $fs.Read($buffer, 0, $length)
            for ($i = $read - 1; $i -ge 0; $i--) {
                if ($buffer[$i] -eq 10) { return [long]($i + 1) }
            }
            return [long]0
        }
        finally { $fs.Dispose() }
    } catch {
        return [long]0
    }
}

function Read-LogChunk {
    param([string]$Path, [ref]$Offset)
    try {
        $fs = [System.IO.File]::Open($Path, [System.IO.FileMode]::Open, [System.IO.FileAccess]::Read, [System.IO.FileShare]::ReadWrite)
        try {
            $start = [long]$Offset.Value
            if ($fs.Length -lt $start) { $start = 0 }
            if ($fs.Length -le $start) { $Offset.Value = $start; return @() }
            $fs.Seek($start, [System.IO.SeekOrigin]::Begin) | Out-Null
            $stream = [System.IO.MemoryStream]::new()
            try {
                $fs.CopyTo($stream)
                $buffer = $stream.ToArray()
            }
            finally { $stream.Dispose() }
            $last = -1
            for ($i = $buffer.Length - 1; $i -ge 0; $i--) {
                if ($buffer[$i] -eq 10) { $last = $i; break }
            }
            if ($last -lt 0) { $Offset.Value = $start; return @() }
            $text = [System.Text.Encoding]::UTF8.GetString($buffer, 0, $last + 1)
            $Offset.Value = $start + $last + 1
            if ($start -eq 0 -and $text.Length -gt 0 -and $text[0] -eq [char]0xFEFF) {
                $text = $text.Substring(1)
            }
            return @($text -split "`r?`n" | Where-Object { $_ -ne '' })
        }
        finally { $fs.Dispose() }
    } catch {
        return $null
    }
}

$job = [IntPtr]::Zero
$proc = $null
$prepareOutput = $null

try {
    Write-Host '============================================' -ForegroundColor DarkCyan
    Write-Host ' 积分枢纽 PointHub · 一键预览（当前源码）' -ForegroundColor Cyan
    Write-Host '============================================' -ForegroundColor DarkCyan

    # 1. 关闭已有实例
    Write-Step 1 '检查并关闭正在运行的 PointHub'
    $running = @(Get-Process -Name pointhub -ErrorAction SilentlyContinue)
    if ($running.Count -eq 0) {
        Write-Detail '没有正在运行的实例。'
    } else {
        foreach ($item in $running) {
            $path = try { $item.Path } catch { '' }
            if ($path) { Write-Detail "关闭 PID $($item.Id)：$path" }
            else { Write-Detail "关闭 PID $($item.Id)" }
            try { Stop-Process -Id $item.Id -Force -ErrorAction Stop }
            catch { Write-Host "      无法关闭 PID $($item.Id)：$($_.Exception.Message)" -ForegroundColor Yellow }
        }
        Start-Sleep -Milliseconds 500
        $left = @(Get-Process -Name pointhub -ErrorAction SilentlyContinue)
        if ($left.Count -gt 0) { throw "仍有 $($left.Count) 个 PointHub 进程未能关闭。" }
        Write-Detail '已全部关闭。'
    }

    # 2. 构建最新版
    Write-Step 2 '准备最新版（不打包）'
    Write-Detail '没改动的部分会跳过；首次或代码有改动时，编译可能需要 20–30 秒。'
    $LASTEXITCODE = 0
    $prepareOutput = & $previewScript -CloneData -NoRun -Refresh:$Refresh -DataDir $DataDir *>&1
    if ($LASTEXITCODE -ne 0) {
        throw "准备脚本失败（退出码 $LASTEXITCODE）"
    }
    if (-not (Test-Path $exe)) { throw "没有找到调试版程序：$exe" }
    Write-Detail '构建完成。'

    $dataDir = $env:POINTHUB_DEFAULT_DATA_DIR
    if (-not $dataDir -or -not (Test-Path $dataDir)) { throw '预览数据目录没有准备好。' }
    $logDir = Join-Path $dataDir 'logs'

    # 启动前记住已有日志的末尾位置，之后只显示本次启动新增的行。
    $offsets = @{}
    if (Test-Path $logDir) {
        Get-ChildItem -LiteralPath $logDir -Filter '*.log' -File -ErrorAction SilentlyContinue | ForEach-Object {
            $offsets[$_.FullName] = Get-LogOffset $_.FullName
        }
    }

    # 3. 启动
    Write-Step 3 '启动最新版软件'
    $job = [PointHubJob]::Create()
    $startArgs = @{
        FilePath = $exe
        WorkingDirectory = (Split-Path -Parent $exe)
        NoNewWindow = $true
        PassThru = $true
    }
    if ($AppArgs.Count -gt 0) { $startArgs.ArgumentList = $AppArgs }
    $proc = Start-Process @startArgs
    [PointHubJob]::Assign($job, $proc.Handle)
    Start-Sleep -Milliseconds 800
    if ($proc.HasExited) { throw "软件启动后立即退出（退出码 $($proc.ExitCode)）。" }

    # 4. 监视
    Write-Step 4 '软件已启动，进入实时监视'
    Write-Detail "PID：$($proc.Id)"
    Write-Detail "程序：$exe"
    Write-Detail "数据：$dataDir"
    Write-Detail "日志：$logDir"
    Write-Host '      关闭本窗口会同时退出软件；在软件里退出，本窗口会自动关闭。' -ForegroundColor Yellow
    Write-Host '      下面只显示本次启动后的新日志。' -ForegroundColor DarkGray
    Write-Host '      标签：[操作] 你在软件里的操作 · [登录] 登录/导入 · [运行] 后台详细日志 · [局域网] 手机端访问' -ForegroundColor DarkGray
    Write-Host ''

    $startedAt = Get-Date
    $lastBeat = Get-Date
    $recentLines = @{}
    while (-not $proc.HasExited) {
        if (Test-Path $logDir) {
            Get-ChildItem -LiteralPath $logDir -Filter '*.log' -File -ErrorAction SilentlyContinue | ForEach-Object {
                $path = $_.FullName
                $offset = [long]$offsets[$path]
                $lines = Read-LogChunk -Path $path -Offset ([ref]$offset)
                if ($null -eq $lines) { return }
                $offsets[$path] = $offset
                if ($lines.Count -le 0) { return }
                $name = $_.Name
                $isOps = $name -eq 'ops.log'
                $tag = switch -Regex ($name) {
                    '^ops\.log$' { '操作' }
                    '^lan\.log$' { '局域网' }
                    '^login\.log$' { '登录' }
                    '^\d{4}-\d{2}-\d{2}\.log$' { '运行' }
                    default { [System.IO.Path]::GetFileNameWithoutExtension($name) }
                }
                $baseColor = switch -Regex ($name) {
                    '^ops\.log$' { 'Green' }
                    '^lan\.log$' { 'DarkGray' }
                    '^login\.log$' { 'DarkYellow' }
                    '^\d{4}-\d{2}-\d{2}\.log$' { 'DarkGray' }
                    default { 'Gray' }
                }
                foreach ($line in $lines) {
                    if (-not $line) { continue }
                    $now = Get-Date
                    if (-not $isOps) {
                        # 同一文件里 3 秒内重复的同一行（批量失败/重复跳过）只显示一次，减少刷屏。
                        $key = "$path`n$line"
                        $seenAt = $recentLines[$key]
                        if ($seenAt -and (($now - $seenAt).TotalSeconds -lt 3)) { continue }
                        $recentLines[$key] = $now
                        if ($recentLines.Count -gt 300) { $recentLines.Clear() }
                    }
                    $color = $baseColor
                    if ($isOps -and $line -match '失败|错误|异常') { $color = 'Yellow' }
                    Write-Host "[$tag] $line" -ForegroundColor $color
                }
            }
        }

        if (((Get-Date) - $lastBeat).TotalSeconds -ge 60) {
            $span = (Get-Date) - $startedAt
            Write-Host ("[状态] {0:HH:mm:ss} 运行中，已运行 {1:hh\:mm\:ss}（PID {2}）" -f (Get-Date), $span, $proc.Id) -ForegroundColor DarkCyan
            $lastBeat = Get-Date
        }
        Start-Sleep -Milliseconds 800
    }

    $code = $proc.ExitCode
    Write-Host ''
    if ($code -eq 0) {
        Write-Host '[退出] 软件已退出，终端窗口将关闭。' -ForegroundColor Yellow
    } else {
        Write-Host "[退出] 软件已退出（退出码 $code），终端窗口将关闭。" -ForegroundColor Yellow
    }
    Start-Sleep -Seconds 2
}
catch {
    Write-Host ''
    Write-Host "启动失败：$($_.Exception.Message)" -ForegroundColor Red
    if ($prepareOutput) {
        Write-Host '构建输出：' -ForegroundColor DarkGray
        $prepareOutput | ForEach-Object { Write-Host "  $_" -ForegroundColor DarkGray }
    }
    if ($proc -and -not $proc.HasExited) {
        try { Stop-Process -Id $proc.Id -Force -ErrorAction SilentlyContinue } catch {}
    }
    Pause-OnError
    exit 1
}
finally {
    if ($job -ne [IntPtr]::Zero) {
        [PointHubJob]::Close($job)
        $job = [IntPtr]::Zero
    }
}
