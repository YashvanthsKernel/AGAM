<#
.SYNOPSIS
    Drives the release agam.exe through every screen and saves "after" screenshots.
.DESCRIPTION
    Names follow the auditor's baseline convention so visual_diff.ps1 can pair them:
      <screen>[-WxH]@<scale>[-dark].png
    Always runs against a temp copy of a seed data dir (never the user's real config/store),
    and kills the test agam.exe when finished.
    NOTE: SLINT_SCALE_FACTOR only *simulates* DPI inside Slint; Windows itself stays at the
    real system scale (see `capture.ps1 -Action dpi`).
.EXAMPLE
    .\tests\ui\capture_matrix.ps1 -SeedDir <seed> -OutDir docs\redesign\screenshots\after -Suite pages -Scale 1.0
#>
[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$SeedDir,
    [string]$OutDir = "D:\AGAM-redesign\docs\redesign\screenshots\after",
    [string]$Exe = "D:\agam-target\release\agam.exe",
    [ValidateSet("pages", "sizes", "onboarding", "overlay")][string]$Suite = "pages",
    [double]$Scale = 1.0,
    [ValidateSet("light", "dark", "both")][string]$Theme = "both",
    [int]$BaseW = 1000,
    [int]$BaseH = 700
)

$ErrorActionPreference = "Stop"
. (Join-Path $PSScriptRoot "capture.ps1")
New-Item -ItemType Directory -Force $OutDir | Out-Null

$sTag = $Scale.ToString("0.0#", [System.Globalization.CultureInfo]::InvariantCulture)

function Stop-AllAgam {
    Get-Process -Name "agam" -ErrorAction SilentlyContinue | Where-Object { $_.Path -like "D:\agam-target\*" } | Stop-Process -Force -ErrorAction SilentlyContinue
    Start-Sleep -Milliseconds 500
}

function New-RunDir {
    param([bool]$Dark, [hashtable]$Extra = @{}, [bool]$OnboardingDone = $true)
    $run = Join-Path $env:TEMP ("agam-qa-run-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
    Copy-Item $SeedDir $run -Recurse -Force
    $cfg = Join-Path $run "config\config.toml"
    $lines = Get-Content $cfg | Where-Object { $_ -notmatch '^(onboarding_completed|dark_mode|onboarding_step|onboarding_skipped)\s*=' }
    $head = @("dark_mode = $($Dark.ToString().ToLower())", "onboarding_completed = $($OnboardingDone.ToString().ToLower())")
    foreach ($k in $Extra.Keys) { $head += "$k = $($Extra[$k])" }
    Set-Content $cfg -Value ($head + $lines) -Encoding UTF8
    return $run
}

function Start-AgamRun {
    param([string]$RunDir)
    Stop-AllAgam
    $env:SLINT_SCALE_FACTOR = $Scale.ToString("0.0#", [System.Globalization.CultureInfo]::InvariantCulture)
    $proc = Start-Process -FilePath $Exe -ArgumentList @("--data-dir", $RunDir, "--config", (Join-Path $RunDir "config\config.toml"), "--open-hub") -PassThru
    Remove-Item Env:SLINT_SCALE_FACTOR -ErrorAction SilentlyContinue
    $hub = Find-AgamWindow -WindowTitle "Agam" -TargetPid $proc.Id -TimeoutMs 15000
    if (-not $hub) { throw "Hub window did not appear (pid $($proc.Id))" }
    Start-Sleep -Milliseconds 1200
    return [pscustomobject]@{ Proc = $proc; Hwnd = $hub.Hwnd }
}

function Go-Tab {
    param([IntPtr]$Hwnd, [int]$Index)   # 0..6 => Ctrl+1..7
    Focus-AgamWindow -Hwnd $Hwnd
    [System.Windows.Forms.SendKeys]::SendWait("^" + ($Index + 1))
    Start-Sleep -Milliseconds 550
}

function Click-ByExactName {
    param([IntPtr]$Hwnd, [string]$Name, [switch]$LeftMost)
    $els = Get-UiaElements -Hwnd $Hwnd -MaxNodes 500 | Where-Object { $_.Name -eq $Name -and $_.CenterX -gt 0 }
    $m = if ($LeftMost) { $els | Sort-Object CenterX | Select-Object -First 1 } else { $els | Select-Object -First 1 }
    if (-not $m) { return $false }
    Focus-AgamWindow -Hwnd $Hwnd
    [AgamUiWin32]::LeftClick($m.CenterX, $m.CenterY)
    Start-Sleep -Milliseconds 450
    return $true
}

function Shot {
    param([IntPtr]$Hwnd, [string]$Name, [string]$SizeTag = "", [bool]$Dark = $false)
    $suffix = if ($Dark) { "-dark" } else { "" }
    $size = if ($SizeTag) { "-$SizeTag" } else { "" }
    $file = Join-Path $OutDir "$Name$size@$sTag$suffix.png"
    $r = Save-WindowScreenshot -Hwnd $Hwnd -OutFile $file
    Write-Host ("  {0} ({1}x{2}, {3})" -f (Split-Path -Leaf $file), $r.Width, $r.Height, $r.Method)
}

$SettingsSubs = [ordered]@{
    "settings-general"   = "General"
    "settings-dictation" = "Dictation & Shortcut"
    "settings-mic"       = "Microphone"
    "models"             = "Models"
    "settings-appearance"= "Appearance"
    "settings-privacy"   = "Privacy"
    "settings-about"     = "About"
}

$themes = switch ($Theme) { "light" { @($false) } "dark" { @($true) } default { @($false, $true) } }

foreach ($dark in $themes) {
    Write-Host "== Suite=$Suite scale=$sTag dark=$dark =="
    switch ($Suite) {
        "pages" {
            $run = New-RunDir -Dark $dark
            $ctx = Start-AgamRun -RunDir $run
            try {
                $hw = $ctx.Hwnd
                [void](Set-WindowSize -Hwnd $hw -W $BaseW -H $BaseH)
                Start-Sleep -Milliseconds 600
                $tabs = @(@("home", 0), @("dictionary", 1), @("snippets", 2), @("notes", 3), @("meetings", 4))
                foreach ($t in $tabs) { Go-Tab -Hwnd $hw -Index $t[1]; Shot -Hwnd $hw -Name $t[0] -Dark $dark }
                # Home row hover (UI-033 regression check)
                if (-not $dark) {
                    Go-Tab -Hwnd $hw -Index 0
                    $hRow = Get-UiaElements -Hwnd $hw -MaxNodes 500 | Where-Object { $_.Name -like "*sidebar spacing*" -or $_.Name -like "*Code.exe*" } | Select-Object -First 1
                    if ($hRow) {
                        [void][AgamUiWin32]::SetCursorPos($hRow.CenterX, $hRow.CenterY)
                        Start-Sleep -Milliseconds 350
                        Shot -Hwnd $hw -Name "home-row-hover" -Dark $dark
                        [void][AgamUiWin32]::SetCursorPos(10, 10)
                    }
                }
                # Meetings detail
                Go-Tab -Hwnd $hw -Index 4
                $els = Get-UiaElements -Hwnd $hw -MaxNodes 500
                $row = $els | Where-Object { $_.Name -like "*Agam v1.4*" } | Select-Object -First 1
                if ($row) {
                    Focus-AgamWindow -Hwnd $hw
                    [AgamUiWin32]::LeftClick($row.CenterX, $row.CenterY)
                    Start-Sleep -Milliseconds 700
                    Shot -Hwnd $hw -Name "meetings-detail" -Dark $dark
                } else { Write-Host "  (meeting row not found via UIA)" }
                # Settings sub pages
                Go-Tab -Hwnd $hw -Index 5
                foreach ($k in $SettingsSubs.Keys) {
                    $ok = Click-ByExactName -Hwnd $hw -Name $SettingsSubs[$k] -LeftMost
                    if (-not $ok) { Write-Host "  (sub-nav '$($SettingsSubs[$k])' not found)" }
                    Shot -Hwnd $hw -Name $k -Dark $dark
                }
            } finally { Stop-AllAgam; Remove-Item $run -Recurse -Force -ErrorAction SilentlyContinue }
        }
        "sizes" {
            $sizes = @(@(820, 560), @(1366, 768), @(1536, 864), @(1920, 1080))
            $run = New-RunDir -Dark $dark
            $ctx = Start-AgamRun -RunDir $run
            try {
                $hw = $ctx.Hwnd
                foreach ($s in $sizes) {
                    $tag = "$($s[0])x$($s[1])"
                    [void](Set-WindowSize -Hwnd $hw -W $s[0] -H $s[1])
                    Start-Sleep -Milliseconds 700
                    foreach ($t in @(@("home", 0), @("dictionary", 1), @("notes", 3), @("meetings", 4))) {
                        Go-Tab -Hwnd $hw -Index $t[1]; Shot -Hwnd $hw -Name $t[0] -SizeTag $tag -Dark $dark
                    }
                    Go-Tab -Hwnd $hw -Index 4
                    $row = Get-UiaElements -Hwnd $hw -MaxNodes 500 | Where-Object { $_.Name -like "*Agam v1.4*" } | Select-Object -First 1
                    if ($row) { Focus-AgamWindow -Hwnd $hw; [AgamUiWin32]::LeftClick($row.CenterX, $row.CenterY); Start-Sleep -Milliseconds 700; Shot -Hwnd $hw -Name "meetings-detail" -SizeTag $tag -Dark $dark }
                    Go-Tab -Hwnd $hw -Index 5
                    [void](Click-ByExactName -Hwnd $hw -Name "Models" -LeftMost)
                    Shot -Hwnd $hw -Name "models" -SizeTag $tag -Dark $dark
                    [void](Click-ByExactName -Hwnd $hw -Name "General" -LeftMost)
                    Shot -Hwnd $hw -Name "settings-general" -SizeTag $tag -Dark $dark
                }
                # Maximized
                [void][AgamUiWin32]::ShowWindow($hw, [AgamUiWin32]::SW_MAXIMIZE)
                Start-Sleep -Milliseconds 800
                foreach ($t in @(@("home", 0), @("dictionary", 1), @("meetings", 4))) {
                    Go-Tab -Hwnd $hw -Index $t[1]; Shot -Hwnd $hw -Name $t[0] -SizeTag "maximized" -Dark $dark
                }
            } finally { Stop-AllAgam; Remove-Item $run -Recurse -Force -ErrorAction SilentlyContinue }
        }
        "onboarding" {
            foreach ($step in 1..7) {
                $run = Join-Path $env:TEMP ("agam-qa-ob-" + [guid]::NewGuid().ToString("N").Substring(0, 8))
                New-Item -ItemType Directory -Force (Join-Path $run "config"), (Join-Path $run "data") | Out-Null
                $cfg = Join-Path $run "config\config.toml"
                Set-Content $cfg -Value ("dark_mode = $($dark.ToString().ToLower())`nonboarding_completed = false`nonboarding_step = $step`n") -Encoding UTF8
                $ctx = Start-AgamRun -RunDir $run
                try {
                    $hw = $ctx.Hwnd
                    [void](Set-WindowSize -Hwnd $hw -W $BaseW -H $BaseH)
                    Start-Sleep -Milliseconds 700
                    Shot -Hwnd $hw -Name "onboarding-step$step" -Dark $dark
                    [void](Set-WindowSize -Hwnd $hw -W 820 -H 560)
                    Start-Sleep -Milliseconds 700
                    Shot -Hwnd $hw -Name "onboarding-step$step" -SizeTag "820x560" -Dark $dark
                } finally { Stop-AllAgam; Remove-Item $run -Recurse -Force -ErrorAction SilentlyContinue }
            }
        }
        "overlay" {
            Write-Host "overlay suite is driven interactively (see TEST_RESULTS.md)"
        }
    }
}
Stop-AllAgam
