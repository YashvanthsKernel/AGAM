<#
.SYNOPSIS
    Repeatable external performance benchmark harness for Agam on Windows.
.DESCRIPTION
    Measures environment metadata, cold/warm launch latency, sustained idle resource
    usage (Hub-open and Tray-only), distribution footprint, and invokes agam-cli bench.
    Never writes personal paths or secrets into output JSON.
.EXAMPLE
    .\scripts\bench-agam.ps1 -OutJson docs\perf\baseline_before.json -IdleSeconds 300
#>
[CmdletBinding()]
param(
    [string]$OutJson = "docs\perf\baseline_before.json",
    [int]$IdleSeconds = 300,
    [int]$SampleIntervalMs = 1000,
    [string]$AgamExe = "target\release\agam.exe",
    [string]$CliExe = "target\release\agam-cli.exe",
    [string]$FixturesDir = "tests\fixtures",
    [switch]$SkipIdle,
    [switch]$SkipLaunch
)

$ErrorActionPreference = "Stop"

# Win32 helpers for accurate visible-window detection and WM_CLOSE
Add-Type -TypeDefinition @"
using System;
using System.Text;
using System.Runtime.InteropServices;

public static class AgamBenchWin32 {
    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

    [DllImport("user32.dll")]
    public static extern bool EnumWindows(EnumWindowsProc lpEnumFunc, IntPtr lParam);

    [DllImport("user32.dll")]
    public static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint lpdwProcessId);

    [DllImport("user32.dll")]
    public static extern bool IsWindowVisible(IntPtr hWnd);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern int GetWindowTextLengthW(IntPtr hWnd);

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern int GetWindowTextW(IntPtr hWnd, StringBuilder lpString, int nMaxCount);

    [DllImport("user32.dll")]
    public static extern bool PostMessageW(IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam);

    public const uint WM_CLOSE = 0x0010;

    public static IntPtr FindVisibleWindowByPidAndTitle(int targetPid, string exactTitle) {
        IntPtr found = IntPtr.Zero;
        EnumWindows((hWnd, lParam) => {
            uint pid;
            GetWindowThreadProcessId(hWnd, out pid);
            if ((int)pid != targetPid) return true;
            if (!IsWindowVisible(hWnd)) return true;
            int len = GetWindowTextLengthW(hWnd);
            if (len <= 0) return true;
            StringBuilder sb = new StringBuilder(len + 1);
            GetWindowTextW(hWnd, sb, sb.Capacity);
            if (sb.ToString() == exactTitle) {
                found = hWnd;
                return false;
            }
            return true;
        }, IntPtr.Zero);
        return found;
    }

    public static bool CloseWindow(IntPtr hWnd) {
        if (hWnd == IntPtr.Zero) return false;
        return PostMessageW(hWnd, WM_CLOSE, IntPtr.Zero, IntPtr.Zero);
    }
}
"@ -Language CSharp

function Protect-Text([string]$Value) {
    if ([string]::IsNullOrEmpty($Value)) { return $Value }
    $out = $Value
    if ($env:USERPROFILE) {
        $out = $out.Replace($env:USERPROFILE, "<USERPROFILE>")
        $out = $out.Replace($env:USERPROFILE.Replace("\", "/"), "<USERPROFILE>")
    }
    if ($env:USERNAME) {
        $out = $out -replace [regex]::Escape($env:USERNAME), "<USER>"
    }
    return $out
}

function Get-RepoRoot {
    return (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
}

function Get-Percentile([double[]]$Values, [double]$Pct) {
    if (-not $Values -or $Values.Count -eq 0) { return $null }
    $sorted = $Values | Sort-Object
    $idx = [int][Math]::Ceiling(($Pct / 100.0) * $sorted.Count) - 1
    if ($idx -lt 0) { $idx = 0 }
    if ($idx -ge $sorted.Count) { $idx = $sorted.Count - 1 }
    return [Math]::Round([double]$sorted[$idx], 3)
}

function Get-SeriesStats([double[]]$Values) {
    if (-not $Values -or $Values.Count -eq 0) {
        return $null
    }
    $sum = 0.0
    $min = [double]$Values[0]
    $max = [double]$Values[0]
    foreach ($v in $Values) {
        $sum += $v
        if ($v -lt $min) { $min = $v }
        if ($v -gt $max) { $max = $v }
    }
    $first = [double]$Values[0]
    $last = [double]$Values[$Values.Count - 1]
    return [ordered]@{
        samples = $Values.Count
        mean    = [Math]::Round($sum / $Values.Count, 3)
        min     = [Math]::Round($min, 3)
        p95     = (Get-Percentile $Values 95)
        max     = [Math]::Round($max, 3)
        start   = [Math]::Round($first, 3)
        end     = [Math]::Round($last, 3)
        delta   = [Math]::Round($last - $first, 3)
    }
}

function Get-GpuSnapshot {
    $nvidiaSmi = Get-Command "nvidia-smi" -ErrorAction SilentlyContinue
    if (-not $nvidiaSmi) { return $null }
    try {
        $raw = & $nvidiaSmi.Source --query-gpu=name,driver_version,utilization.gpu,memory.used,memory.total --format=csv,noheader,nounits 2>$null
        if ($LASTEXITCODE -ne 0 -or -not $raw) { return $null }
        $first = ($raw | Select-Object -First 1).Split(",") | ForEach-Object { $_.Trim() }
        if ($first.Count -lt 5) { return $null }
        return [ordered]@{
            name        = $first[0]
            driver      = $first[1]
            util_pct    = [double]$first[2]
            mem_used_mb = [double]$first[3]
            mem_total_mb = [double]$first[4]
        }
    } catch {
        return $null
    }
}

function Get-EnvironmentHeader([string]$RepoRoot) {
    $os = Get-CimInstance Win32_OperatingSystem
    $cpu = Get-CimInstance Win32_Processor | Select-Object -First 1
    $cs = Get-CimInstance Win32_ComputerSystem
    $gpu = Get-GpuSnapshot

    $powerScheme = $null
    try {
        $powerScheme = ((powercfg /getactivescheme) | Out-String).Trim()
    } catch { $powerScheme = "unavailable" }

    $gitCommit = ((git -C $RepoRoot rev-parse HEAD) | Out-String).Trim()
    $gitDirtyRaw = ((git -C $RepoRoot status --porcelain) | Out-String).Trim()
    $gitDirty = -not [string]::IsNullOrEmpty($gitDirtyRaw)

    $rustcVer = "unavailable"
    $cargoVer = "unavailable"
    try { $rustcVer = ((rustc --version) | Out-String).Trim() } catch {}
    try { $cargoVer = ((cargo --version) | Out-String).Trim() } catch {}

    return [ordered]@{
        timestamp_utc     = (Get-Date).ToUniversalTime().ToString("o")
        git_commit        = $gitCommit
        git_dirty         = $gitDirty
        os_caption        = $os.Caption
        os_version        = $os.Version
        os_build          = $os.BuildNumber
        os_arch           = $os.OSArchitecture
        cpu_name          = ($cpu.Name).Trim()
        cpu_cores         = [int]$cpu.NumberOfCores
        cpu_logical       = [int]$cpu.NumberOfLogicalProcessors
        cpu_max_mhz       = [int]$cpu.MaxClockSpeed
        ram_total_gib     = [Math]::Round($cs.TotalPhysicalMemory / 1GB, 2)
        gpu               = if ($gpu) { [ordered]@{ name = $gpu.name; driver = $gpu.driver; mem_total_mb = $gpu.mem_total_mb } } else { $null }
        power_scheme      = (Protect-Text $powerScheme)
        rustc_version     = $rustcVer
        cargo_version     = $cargoVer
        user_profile_note = "Redacted as <USERPROFILE>"
    }
}

function Stop-AgamCleanly([System.Diagnostics.Process]$Proc) {
    if ($null -eq $Proc) { return }
    try {
        if (-not $Proc.HasExited) {
            $hubHwnd = [AgamBenchWin32]::FindVisibleWindowByPidAndTitle($Proc.Id, "Agam")
            if ($hubHwnd -ne [IntPtr]::Zero) {
                [void][AgamBenchWin32]::CloseWindow($hubHwnd)
                if ($Proc.WaitForExit(3000)) { return }
            }
            Stop-Process -Id $Proc.Id -Force -ErrorAction SilentlyContinue
            [void]$Proc.WaitForExit(3000)
        }
    } catch {}
}

function Measure-SingleLaunch([string]$ExePath, [string[]]$LaunchArgs, [int]$LogicalCores) {
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $proc = Start-Process -FilePath $ExePath -ArgumentList $LaunchArgs -PassThru
    $hubVisibleMs = $null
    $overlayVisibleMs = $null
    $readyMs = $null
    $prevCpu = 0.0
    $prevWall = 0.0
    $calmCount = 0

    try {
        $timeoutMs = 20000
        while ($sw.ElapsedMilliseconds -lt $timeoutMs) {
            Start-Sleep -Milliseconds 50
            $proc.Refresh()
            if ($proc.HasExited) {
                throw "agam.exe exited prematurely during launch (code $($proc.ExitCode))"
            }
            $nowMs = [double]$sw.ElapsedMilliseconds
            if ($null -eq $hubVisibleMs) {
                $hwnd = [AgamBenchWin32]::FindVisibleWindowByPidAndTitle($proc.Id, "Agam")
                if ($hwnd -ne [IntPtr]::Zero) {
                    $hubVisibleMs = [Math]::Round($nowMs, 1)
                }
            }
            if ($null -eq $overlayVisibleMs) {
                $ohwnd = [AgamBenchWin32]::FindVisibleWindowByPidAndTitle($proc.Id, "Agam Overlay")
                if ($ohwnd -ne [IntPtr]::Zero) {
                    $overlayVisibleMs = [Math]::Round($nowMs, 1)
                }
            }
            if ($null -ne $hubVisibleMs -and $null -eq $readyMs) {
                $curCpu = $proc.TotalProcessorTime.TotalSeconds
                $dt = ($nowMs - $prevWall) / 1000.0
                if ($dt -ge 0.2) {
                    $cpuPct = (($curCpu - $prevCpu) / $dt / [Math]::Max(1, $LogicalCores)) * 100.0
                    $prevCpu = $curCpu
                    $prevWall = $nowMs
                    if ($cpuPct -lt 2.0) {
                        $calmCount++
                        if ($calmCount -ge 2) {
                            $readyMs = [Math]::Round($nowMs, 1)
                            break
                        }
                    } else {
                        $calmCount = 0
                    }
                }
            } else {
                $prevCpu = $proc.TotalProcessorTime.TotalSeconds
                $prevWall = $nowMs
            }
        }
        $proc.Refresh()
        return [ordered]@{
            time_to_visible_hub_ms     = $hubVisibleMs
            time_to_visible_overlay_ms = $overlayVisibleMs
            time_to_ready_ms           = $readyMs
            startup_private_mib        = [Math]::Round($proc.PrivateMemorySize64 / 1MB, 2)
            startup_working_set_mib    = [Math]::Round($proc.WorkingSet64 / 1MB, 2)
            startup_handles            = [int]$proc.HandleCount
            startup_threads            = [int]$proc.Threads.Count
        }
    } finally {
        Stop-AgamCleanly $proc
    }
}

function Get-DiskWriteBytes([int]$ProcessId) {
    try {
        $wmi = Get-CimInstance Win32_Process -Filter "ProcessId = $ProcessId" -ErrorAction SilentlyContinue
        if ($wmi) { return [double]$wmi.WriteTransferCount }
    } catch {}
    return $null
}

function Sample-IdleProcess([System.Diagnostics.Process]$Proc, [int]$DurationSeconds, [int]$IntervalMs, [int]$LogicalCores, [string]$ModeLabel) {
    $cpuPctTotal = New-Object 'System.Collections.Generic.List[double]'
    $cpuPctCore = New-Object 'System.Collections.Generic.List[double]'
    $privMib = New-Object 'System.Collections.Generic.List[double]'
    $wsMib = New-Object 'System.Collections.Generic.List[double]'
    $handles = New-Object 'System.Collections.Generic.List[double]'
    $threads = New-Object 'System.Collections.Generic.List[double]'
    $writeBytes = New-Object 'System.Collections.Generic.List[double]'
    $gpuUtil = New-Object 'System.Collections.Generic.List[double]'
    $gpuMem = New-Object 'System.Collections.Generic.List[double]'

    # Short settle period before sampling
    Start-Sleep -Seconds 2
    $proc.Refresh()
    if ($proc.HasExited) {
        return [ordered]@{ mode = $ModeLabel; status = "exited_before_sampling"; exit_code = $proc.ExitCode }
    }

    $startCpu = $proc.TotalProcessorTime.TotalSeconds
    $prevCpu = $startCpu
    $startWrite = Get-DiskWriteBytes $proc.Id
    if ($null -ne $startWrite) { $writeBytes.Add($startWrite) }
    $hasGpu = ($null -ne (Get-GpuSnapshot))
    $exitedEarly = $false
    $nextSlowSampleSec = 0.0

    # Wall-clock bounded loop so `-IdleSeconds 300` takes ~300s (not 800s+!).
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    $prevSec = 0.0
    $tick = 0
    while ($sw.Elapsed.TotalSeconds -lt $DurationSeconds) {
        $tick++
        $targetSec = [Math]::Min([double]$DurationSeconds, $tick * ($IntervalMs / 1000.0))
        $sleepMs = [int](($targetSec - $sw.Elapsed.TotalSeconds) * 1000.0)
        if ($sleepMs -gt 10) {
            Start-Sleep -Milliseconds $sleepMs
        }
        $proc.Refresh()
        if ($proc.HasExited) {
            $exitedEarly = $true
            break
        }
        $nowSec = $sw.Elapsed.TotalSeconds
        $curCpu = $proc.TotalProcessorTime.TotalSeconds
        $dt = $nowSec - $prevSec
        if ($dt -gt 0.05) {
            $singleCore = (($curCpu - $prevCpu) / $dt) * 100.0
            $totalPct = $singleCore / [Math]::Max(1, $LogicalCores)
            $cpuPctCore.Add([Math]::Round($singleCore, 3))
            $cpuPctTotal.Add([Math]::Round($totalPct, 3))
        }
        $prevCpu = $curCpu
        $prevSec = $nowSec

        $privMib.Add([Math]::Round($proc.PrivateMemorySize64 / 1MB, 3))
        $wsMib.Add([Math]::Round($proc.WorkingSet64 / 1MB, 3))
        $handles.Add([double]$proc.HandleCount)
        $threads.Add([double]$proc.Threads.Count)

        # Sample expensive external probes (CIM disk bytes & nvidia-smi) every 10s
        if ($nowSec -ge $nextSlowSampleSec) {
            $nextSlowSampleSec = $nowSec + 10.0
            $wb = Get-DiskWriteBytes $proc.Id
            if ($null -ne $wb) { $writeBytes.Add($wb) }
            if ($hasGpu) {
                $gs = Get-GpuSnapshot
                if ($gs) {
                    $gpuUtil.Add([double]$gs.util_pct)
                    $gpuMem.Add([double]$gs.mem_used_mb)
                }
            }
        }
    }

    $endSec = $sw.Elapsed.TotalSeconds
    $endCpu = $startCpu
    $endWrite = Get-DiskWriteBytes $proc.Id
    if (-not $exitedEarly) {
        $proc.Refresh()
        $endCpu = $proc.TotalProcessorTime.TotalSeconds
        if ($null -ne $endWrite) { $writeBytes.Add($endWrite) }
    }
    $avgSingleCorePct = if ($endSec -gt 0.05) { [Math]::Round((($endCpu - $startCpu) / $endSec) * 100.0, 3) } else { $null }

    return [ordered]@{
        mode                    = $ModeLabel
        status                  = if ($exitedEarly) { "exited_early" } else { "ok" }
        duration_s_actual       = [Math]::Round($endSec, 2)
        cpu_seconds_delta       = [Math]::Round($endCpu - $startCpu, 4)
        cpu_pct_single_core_avg = $avgSingleCorePct
        cpu_pct_total_avg       = if ($null -ne $avgSingleCorePct) { [Math]::Round($avgSingleCorePct / [Math]::Max(1, $LogicalCores), 3) } else { $null }
        cpu_pct_total           = (Get-SeriesStats $cpuPctTotal.ToArray())
        cpu_pct_single_core     = (Get-SeriesStats $cpuPctCore.ToArray())
        private_mib             = (Get-SeriesStats $privMib.ToArray())
        working_set_mib         = (Get-SeriesStats $wsMib.ToArray())
        handles                 = (Get-SeriesStats $handles.ToArray())
        threads                 = (Get-SeriesStats $threads.ToArray())
        disk_write_bytes        = (Get-SeriesStats $writeBytes.ToArray())
        gpu_util_pct            = (Get-SeriesStats $gpuUtil.ToArray())
        gpu_mem_used_mb         = (Get-SeriesStats $gpuMem.ToArray())
    }
}

function Get-DistributionFootprint([string]$RepoRoot, [string]$AgamPath, [string]$CliPath) {
    $agamBytes = if (Test-Path $AgamPath) { (Get-Item $AgamPath).Length } else { $null }
    $cliBytes = if (Test-Path $CliPath) { (Get-Item $CliPath).Length } else { $null }

    $installerInfo = $null
    $installerCandidates = @()
    foreach ($dir in @("dist", "target\bundle", "packaging\out")) {
        $full = Join-Path $RepoRoot $dir
        if (Test-Path $full) {
            $installerCandidates += Get-ChildItem $full -File -Include "*.exe", "*.msi" -Recurse -ErrorAction SilentlyContinue
        }
    }
    if ($installerCandidates.Count -gt 0) {
        $inst = $installerCandidates | Sort-Object LastWriteTime -Descending | Select-Object -First 1
        $installerInfo = [ordered]@{
            file  = $inst.Name
            bytes = $inst.Length
            mib   = [Math]::Round($inst.Length / 1MB, 2)
        }
    }

    # Parse catalog.toml model sizes separately (not bundled in binary)
    $catalogPath = Join-Path $RepoRoot "crates\agam-models\src\catalog.toml"
    $models = @()
    if (Test-Path $catalogPath) {
        $curId = $null; $curBytes = $null; $curKind = $null; $curVerified = $null
        foreach ($line in (Get-Content $catalogPath)) {
            if ($line -match '^\[\[models\]\]') {
                if ($curId) {
                    $models += [ordered]@{ id = $curId; kind = $curKind; size_bytes = $curBytes; size_mib = [Math]::Round($curBytes / 1MB, 2); sha256_verified = $curVerified }
                }
                $curId = $null; $curBytes = 0; $curKind = $null; $curVerified = $false
            } elseif ($line -match '^id\s*=\s*"([^"]+)"') { $curId = $Matches[1] }
            elseif ($line -match '^kind\s*=\s*"([^"]+)"') { $curKind = $Matches[1] }
            elseif ($line -match '^size_bytes\s*=\s*(\d+)') { $curBytes = [int64]$Matches[1] }
            elseif ($line -match '^sha256_verified\s*=\s*(true|false)') { $curVerified = ($Matches[1] -eq "true") }
        }
        if ($curId) {
            $models += [ordered]@{ id = $curId; kind = $curKind; size_bytes = $curBytes; size_mib = [Math]::Round($curBytes / 1MB, 2); sha256_verified = $curVerified }
        }
    }

    $binTotal = 0
    if ($agamBytes) { $binTotal += $agamBytes }
    if ($cliBytes) { $binTotal += $cliBytes }

    return [ordered]@{
        agam_exe_bytes     = $agamBytes
        agam_exe_mib       = if ($agamBytes) { [Math]::Round($agamBytes / 1MB, 2) } else { $null }
        agam_cli_exe_bytes = $cliBytes
        agam_cli_exe_mib   = if ($cliBytes) { [Math]::Round($cliBytes / 1MB, 2) } else { $null }
        binaries_total_mib = [Math]::Round($binTotal / 1MB, 2)
        installer          = $installerInfo
        optional_models    = $models
    }
}

# --- Main ---
$repoRoot = Get-RepoRoot
$agamFull = if ([System.IO.Path]::IsPathRooted($AgamExe)) { $AgamExe } else { Join-Path $repoRoot $AgamExe }
$cliFull = if ([System.IO.Path]::IsPathRooted($CliExe)) { $CliExe } else { Join-Path $repoRoot $CliExe }
$fixturesFull = if ([System.IO.Path]::IsPathRooted($FixturesDir)) { $FixturesDir } else { Join-Path $repoRoot $FixturesDir }
$outFull = if ([System.IO.Path]::IsPathRooted($OutJson)) { $OutJson } else { Join-Path $repoRoot $OutJson }

Write-Host "[bench] Collecting environment metadata..."
$envHeader = Get-EnvironmentHeader $repoRoot

Write-Host "[bench] Collecting distribution footprint..."
$footprint = Get-DistributionFootprint $repoRoot $agamFull $cliFull

function Measure-HeadlessSmoke([string]$ExePath, [int]$Reps = 20) {
    if (-not (Test-Path $ExePath)) { return $null }
    $times = New-Object 'System.Collections.Generic.List[double]'
    for ($i = 0; $i -lt $Reps; $i++) {
        $sw = [System.Diagnostics.Stopwatch]::StartNew()
        $null = & $ExePath --headless-smoke 2>&1
        $code = $LASTEXITCODE
        $sw.Stop()
        if ($code -ne 0) {
            return [ordered]@{ status = "failed"; exit_code = $code; rep = ($i + 1) }
        }
        $times.Add([Math]::Round($sw.Elapsed.TotalMilliseconds, 2))
    }
    $arr = $times.ToArray()
    $warm = if ($arr.Count -gt 1) { $arr[1..($arr.Count - 1)] } else { $arr }
    $warmSum = 0.0; foreach ($w in $warm) { $warmSum += $w }
    return [ordered]@{
        status       = "ok"
        reps         = $Reps
        cold_ms      = $arr[0]
        warm_mean_ms = [Math]::Round($warmSum / $warm.Count, 2)
        all_stats_ms = (Get-SeriesStats $arr)
        raw_ms       = $arr
    }
}

$smokeResult = $null
if (-not $SkipLaunch -and (Test-Path $agamFull)) {
    Write-Host "[bench] Measuring 20-rep --headless-smoke..."
    $smokeResult = Measure-HeadlessSmoke $agamFull 20
}

$launchResult = $null
if (-not $SkipLaunch -and (Test-Path $agamFull)) {
    Write-Host "[bench] Measuring cold launch..."
    $cold = Measure-SingleLaunch $agamFull @("--open-hub") $envHeader.cpu_logical
    Start-Sleep -Seconds 2
    Write-Host "[bench] Measuring warm launch..."
    $warm = Measure-SingleLaunch $agamFull @("--open-hub") $envHeader.cpu_logical
    $launchResult = [ordered]@{ cold = $cold; warm = $warm }
}

$idleResults = $null
if (-not $SkipIdle -and (Test-Path $agamFull)) {
    Write-Host "[bench] Sampling Hub-open idle for ${IdleSeconds}s..."
    $hubProc = Start-Process -FilePath $agamFull -ArgumentList @("--open-hub") -PassThru
    $hubIdle = $null
    try {
        $hubIdle = Sample-IdleProcess $hubProc $IdleSeconds $SampleIntervalMs $envHeader.cpu_logical "hub_open"
    } finally {
        Stop-AgamCleanly $hubProc
    }

    Start-Sleep -Seconds 2
    Write-Host "[bench] Sampling Tray-only idle for ${IdleSeconds}s..."
    $supportsTrayOnlyFlag = $false
    try {
        $helpOut = (& $agamFull --help 2>&1 | Out-String)
        if ($helpOut -match '--tray-only') { $supportsTrayOnlyFlag = $true }
    } catch {}
    $trayArgs = if ($supportsTrayOnlyFlag) { @("--tray-only") } else { @("--open-hub") }
    $trayProc = Start-Process -FilePath $agamFull -ArgumentList $trayArgs -PassThru
    $trayIdle = $null
    try {
        if (-not $supportsTrayOnlyFlag) {
            # Current binary lacks --tray-only; try closing Hub window via WM_CLOSE
            $waitSw = [System.Diagnostics.Stopwatch]::StartNew()
            while ($waitSw.ElapsedMilliseconds -lt 8000) {
                Start-Sleep -Milliseconds 100
                $h = [AgamBenchWin32]::FindVisibleWindowByPidAndTitle($trayProc.Id, "Agam")
                if ($h -ne [IntPtr]::Zero) {
                    [void][AgamBenchWin32]::CloseWindow($h)
                    break
                }
            }
        }
        $trayIdle = Sample-IdleProcess $trayProc $IdleSeconds $SampleIntervalMs $envHeader.cpu_logical "tray_only"
        $trayIdle["launch_mode"] = if ($supportsTrayOnlyFlag) { "flag:--tray-only" } else { "wm_close_hub_fallback" }
    } finally {
        Stop-AgamCleanly $trayProc
    }

    $idleResults = [ordered]@{
        requested_idle_seconds = $IdleSeconds
        sample_interval_ms     = $SampleIntervalMs
        hub_open               = $hubIdle
        tray_only              = $trayIdle
    }
}

$cliBench = $null
if (Test-Path $cliFull) {
    Write-Host "[bench] Running agam-cli bench..."
    $prevErr = $ErrorActionPreference
    $ErrorActionPreference = "Continue"
    $rawJson = & $cliFull bench --fixtures $fixturesFull --json 2>$null
    $jsonExit = $LASTEXITCODE
    if ($jsonExit -eq 0 -and $rawJson) {
        try {
            $parsed = ($rawJson | Out-String) | ConvertFrom-Json
            $cliBench = [ordered]@{ format = "json"; exit_code = 0; data = $parsed }
        } catch {
            $cliBench = [ordered]@{ format = "text"; exit_code = $jsonExit; raw_output = (Protect-Text ($rawJson | Out-String)) }
        }
    } else {
        # Fallback for Phase 1 baseline CLI without --json flag
        $rawText = & $cliFull bench --fixtures $fixturesFull 2>&1
        $textExit = $LASTEXITCODE
        $cliBench = [ordered]@{ format = "text"; exit_code = $textExit; raw_output = (Protect-Text ($rawText | Out-String)) }
    }
    $ErrorActionPreference = $prevErr
} else {
    $cliBench = [ordered]@{ format = "unavailable"; reason = "agam-cli binary not found" }
}

$report = [ordered]@{
    schema_version = 1
    environment    = $envHeader
    footprint      = $footprint
    headless_smoke = $smokeResult
    launch         = $launchResult
    idle           = $idleResults
    cli_bench      = $cliBench
}

$outDir = Split-Path -Parent $outFull
if ($outDir -and -not (Test-Path $outDir)) {
    New-Item -ItemType Directory -Path $outDir -Force | Out-Null
}
$jsonStr = $report | ConvertTo-Json -Depth 10
$jsonStr = Protect-Text $jsonStr
[System.IO.File]::WriteAllText($outFull, $jsonStr, [System.Text.UTF8Encoding]::new($false))
Write-Host "[bench] Wrote report to $(Protect-Text $outFull)"
