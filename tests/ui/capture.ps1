<#
.SYNOPSIS
    Reliable screenshot capture and UI Automation helper for Agam desktop windows on Windows.
.DESCRIPTION
    Provides reusable functions and CLI actions to capture Agam Hub and Overlay windows
    via PrintWindow (PW_RENDERFULLCONTENT) with CopyFromScreen fallback, resize/maximize windows,
    inspect the AccessKit/UI Automation tree, and drive navigation/controls by accessible name
    or keyboard shortcuts.
.EXAMPLE
    # Dot-source for interactive scripting:
    . .\tests\ui\capture.ps1
    $hwnd = Find-AgamWindow -Title "Agam"
    Save-WindowScreenshot -Hwnd $hwnd -OutPath "docs\redesign\screenshots\before\home@1.0.png"

    # Or invoke directly:
    .\tests\ui\capture.ps1 -Action capture -Title "Agam" -OutPath "out.png"
    .\tests\ui\capture.ps1 -Action dump-uia -Title "Agam"
    .\tests\ui\capture.ps1 -Action dpi
#>
[CmdletBinding()]
param(
    [ValidateSet("none", "dpi", "list-windows", "capture", "dump-uia", "resize", "maximize", "restore")]
    [string]$Action = "none",
    [string]$Title = "Agam",
    [int]$ProcessId = 0,
    [string]$OutPath = "",
    [int]$Width = 0,
    [int]$Height = 0,
    [switch]$UseScreenCopy
)

Add-Type -AssemblyName System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type -AssemblyName UIAutomationClient
Add-Type -AssemblyName UIAutomationTypes

if (-not ("AgamUiWin32" -as [type])) {
    Add-Type -TypeDefinition @"
using System;
using System.Collections.Generic;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class AgamUiWin32 {
    public delegate bool EnumWindowsProc(IntPtr hWnd, IntPtr lParam);

    [StructLayout(LayoutKind.Sequential)]
    public struct RECT {
        public int Left;
        public int Top;
        public int Right;
        public int Bottom;
    }

    [StructLayout(LayoutKind.Sequential)]
    public struct POINT {
        public int X;
        public int Y;
    }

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

    [DllImport("user32.dll", CharSet = CharSet.Unicode)]
    public static extern int GetClassNameW(IntPtr hWnd, StringBuilder lpClassName, int nMaxCount);

    [DllImport("user32.dll")]
    public static extern bool GetWindowRect(IntPtr hWnd, out RECT lpRect);

    [DllImport("user32.dll")]
    public static extern bool GetClientRect(IntPtr hWnd, out RECT lpRect);

    [DllImport("user32.dll")]
    public static extern bool PrintWindow(IntPtr hWnd, IntPtr hdcBlt, uint nFlags);

    [DllImport("user32.dll")]
    public static extern bool SetForegroundWindow(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern bool ShowWindow(IntPtr hWnd, int nCmdShow);

    [DllImport("user32.dll")]
    public static extern bool SetWindowPos(IntPtr hWnd, IntPtr hWndInsertAfter, int X, int Y, int cx, int cy, uint uFlags);

    [DllImport("user32.dll")]
    public static extern bool MoveWindow(IntPtr hWnd, int X, int Y, int nWidth, int nHeight, bool bRepaint);

    [DllImport("user32.dll")]
    public static extern bool PostMessageW(IntPtr hWnd, uint Msg, IntPtr wParam, IntPtr lParam);

    [DllImport("user32.dll")]
    public static extern bool SetCursorPos(int X, int Y);

    [DllImport("user32.dll")]
    public static extern void mouse_event(uint dwFlags, int dx, int dy, uint dwData, UIntPtr dwExtraInfo);

    [DllImport("user32.dll")]
    public static extern bool SetProcessDPIAware();

    [DllImport("user32.dll")]
    public static extern IntPtr GetDC(IntPtr hWnd);

    [DllImport("user32.dll")]
    public static extern int ReleaseDC(IntPtr hWnd, IntPtr hDC);

    [DllImport("gdi32.dll")]
    public static extern int GetDeviceCaps(IntPtr hdc, int nIndex);

    [DllImport("user32.dll")]
    public static extern uint GetDpiForSystem();

    [DllImport("user32.dll")]
    public static extern uint GetDpiForWindow(IntPtr hWnd);

    [DllImport("shcore.dll")]
    public static extern int GetDpiForMonitor(IntPtr hmonitor, int dpiType, out uint dpiX, out uint dpiY);

    [DllImport("user32.dll")]
    public static extern IntPtr MonitorFromPoint(POINT pt, uint dwFlags);

    [DllImport("dwmapi.dll")]
    public static extern int DwmGetWindowAttribute(IntPtr hwnd, int dwAttribute, out RECT pvAttribute, int cbAttribute);

    public const uint PW_RENDERFULLCONTENT = 0x00000002;
    public const int DWMWA_EXTENDED_FRAME_BOUNDS = 9;
    public const int SW_RESTORE = 9;
    public const int SW_MAXIMIZE = 3;
    public const int SW_SHOW = 5;
    public const uint SWP_NOZORDER = 0x0004;
    public const uint SWP_NOMOVE = 0x0002;
    public const uint SWP_NOACTIVATE = 0x0010;
    public const uint WM_CLOSE = 0x0010;
    public const uint MOUSEEVENTF_LEFTDOWN = 0x0002;
    public const uint MOUSEEVENTF_LEFTUP = 0x0004;

    public class WindowInfo {
        public IntPtr Hwnd { get; set; }
        public uint Pid { get; set; }
        public string Title { get; set; }
        public string ClassName { get; set; }
        public bool Visible { get; set; }
        public int Left { get; set; }
        public int Top { get; set; }
        public int Width { get; set; }
        public int Height { get; set; }
    }

    public static List<WindowInfo> ListWindowsForPid(uint targetPid) {
        var result = new List<WindowInfo>();
        EnumWindows((hWnd, lParam) => {
            uint pid;
            GetWindowThreadProcessId(hWnd, out pid);
            if (targetPid != 0 && pid != targetPid) return true;
            int len = GetWindowTextLengthW(hWnd);
            var sb = new StringBuilder(Math.Max(1, len + 1));
            if (len > 0) GetWindowTextW(hWnd, sb, sb.Capacity);
            var csb = new StringBuilder(256);
            GetClassNameW(hWnd, csb, csb.Capacity);
            RECT r;
            GetWindowRect(hWnd, out r);
            result.Add(new WindowInfo {
                Hwnd = hWnd,
                Pid = pid,
                Title = sb.ToString(),
                ClassName = csb.ToString(),
                Visible = IsWindowVisible(hWnd),
                Left = r.Left,
                Top = r.Top,
                Width = r.Right - r.Left,
                Height = r.Bottom - r.Top
            });
            return true;
        }, IntPtr.Zero);
        return result;
    }

    public static void LeftClick(int x, int y) {
        SetCursorPos(x, y);
        Thread.Sleep(40);
        mouse_event(MOUSEEVENTF_LEFTDOWN, x, y, 0, UIntPtr.Zero);
        Thread.Sleep(40);
        mouse_event(MOUSEEVENTF_LEFTUP, x, y, 0, UIntPtr.Zero);
    }
}
"@
}

[void][AgamUiWin32]::SetProcessDPIAware()

function Get-RealDisplayDpi {
    $hdc = [AgamUiWin32]::GetDC([IntPtr]::Zero)
    $logX = [AgamUiWin32]::GetDeviceCaps($hdc, 88)
    $logY = [AgamUiWin32]::GetDeviceCaps($hdc, 90)
    [void][AgamUiWin32]::ReleaseDC([IntPtr]::Zero, $hdc)

    $pt = New-Object AgamUiWin32+POINT
    $pt.X = 0; $pt.Y = 0
    $hmon = [AgamUiWin32]::MonitorFromPoint($pt, 1)
    [uint32]$mx = 0; [uint32]$my = 0
    [void][AgamUiWin32]::GetDpiForMonitor($hmon, 0, [ref]$mx, [ref]$my)

    $sysDpi = [AgamUiWin32]::GetDpiForSystem()
    $applied = (Get-ItemProperty -Path 'HKCU:\Control Panel\Desktop\WindowMetrics' -Name AppliedDPI -ErrorAction SilentlyContinue).AppliedDPI
    $logPixels = (Get-ItemProperty -Path 'HKCU:\Control Panel\Desktop' -Name LogPixels -ErrorAction SilentlyContinue).LogPixels

    [pscustomobject]@{
        SystemDpi        = $sysDpi
        ScalePercent     = [math]::Round($sysDpi / 96.0 * 100.0, 1)
        MonitorDpiX      = $mx
        MonitorDpiY      = $my
        LogPixelsCapX    = $logX
        LogPixelsCapY    = $logY
        RegistryApplied  = $applied
        RegistryLogPixel = $logPixels
        PrimaryBounds    = [System.Windows.Forms.Screen]::PrimaryScreen.Bounds
        PrimaryWorkArea  = [System.Windows.Forms.Screen]::PrimaryScreen.WorkingArea
        Screens          = @([System.Windows.Forms.Screen]::AllScreens | ForEach-Object {
            "$($_.DeviceName) Primary=$($_.Primary) Bounds=$($_.Bounds.Width)x$($_.Bounds.Height)@($($_.Bounds.X),$($_.Bounds.Y)) Work=$($_.WorkingArea.Width)x$($_.WorkingArea.Height)@($($_.WorkingArea.X),$($_.WorkingArea.Y))"
        })
    }
}

function Find-AgamWindows {
    param([int]$TargetPid = 0)
    $pids = @()
    if ($TargetPid -gt 0) {
        $pids = @([uint32]$TargetPid)
    } else {
        $pids = @(Get-Process -Name "agam" -ErrorAction SilentlyContinue | ForEach-Object { [uint32]$_.Id })
    }
    $out = @()
    foreach ($p in $pids) {
        $out += [AgamUiWin32]::ListWindowsForPid($p)
    }
    return $out
}

function Find-AgamWindow {
    param(
        [string]$WindowTitle = "Agam",
        [int]$TargetPid = 0,
        [int]$TimeoutMs = 5000
    )
    $sw = [System.Diagnostics.Stopwatch]::StartNew()
    while ($sw.ElapsedMilliseconds -lt $TimeoutMs) {
        $wins = Find-AgamWindows -TargetPid $TargetPid
        $match = $wins | Where-Object { $_.Visible -and $_.Title -eq $WindowTitle -and $_.Width -gt 0 -and $_.Height -gt 0 } | Select-Object -First 1
        if ($match) { return $match }
        Start-Sleep -Milliseconds 100
    }
    return $null
}

function Test-BitmapMostlyUniform {
    param([Parameter(Mandatory)][System.Drawing.Bitmap]$Bitmap)
    $stepX = [Math]::Max(1, [int]($Bitmap.Width / 24))
    $stepY = [Math]::Max(1, [int]($Bitmap.Height / 24))
    $first = $Bitmap.GetPixel([int]($Bitmap.Width / 2), [int]($Bitmap.Height / 2))
    $diff = 0
    $total = 0
    for ($y = 0; $y -lt $Bitmap.Height; $y += $stepY) {
        for ($x = 0; $x -lt $Bitmap.Width; $x += $stepX) {
            $c = $Bitmap.GetPixel($x, $y)
            $total++
            $d = [Math]::Abs([int]$c.R - [int]$first.R) + [Math]::Abs([int]$c.G - [int]$first.G) + [Math]::Abs([int]$c.B - [int]$first.B)
            if ($d -gt 12) {
                $diff++
                if ($diff -gt 8) { return $false }
            }
        }
    }
    return ($total -gt 0 -and $diff -le 8)
}

function Save-WindowScreenshot {
    param(
        [Parameter(Mandatory)][IntPtr]$Hwnd,
        [Parameter(Mandatory)][string]$OutFile,
        [switch]$ScreenCopyOnly,
        [switch]$AllowUniform
    )
    $dir = Split-Path -Parent $OutFile
    if ($dir -and -not (Test-Path $dir)) {
        New-Item -ItemType Directory -Path $dir -Force | Out-Null
    }

    $rect = New-Object AgamUiWin32+RECT
    [void][AgamUiWin32]::GetWindowRect($Hwnd, [ref]$rect)
    $w = $rect.Right - $rect.Left
    $h = $rect.Bottom - $rect.Top
    if ($w -le 0 -or $h -le 0) {
        throw "Invalid window bounds ${w}x${h} for hwnd $Hwnd"
    }

    $method = "PrintWindow"
    $bmp = New-Object System.Drawing.Bitmap($w, $h, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $ok = $false

    if (-not $ScreenCopyOnly) {
        $gfx = [System.Drawing.Graphics]::FromImage($bmp)
        $hdc = $gfx.GetHdc()
        try {
            $ok = [AgamUiWin32]::PrintWindow($Hwnd, $hdc, [AgamUiWin32]::PW_RENDERFULLCONTENT)
        } finally {
            $gfx.ReleaseHdc($hdc)
            $gfx.Dispose()
        }
        if (-not $ok -or ((-not $AllowUniform) -and (Test-BitmapMostlyUniform -Bitmap $bmp))) {
            $ok = $false
        }
    }

    if (-not $ok) {
        $method = "CopyFromScreen"
        $bmp.Dispose()
        $dwmRect = New-Object AgamUiWin32+RECT
        $hr = [AgamUiWin32]::DwmGetWindowAttribute($Hwnd, [AgamUiWin32]::DWMWA_EXTENDED_FRAME_BOUNDS, [ref]$dwmRect, [System.Runtime.InteropServices.Marshal]::SizeOf([type][AgamUiWin32+RECT]))
        $sx = $rect.Left; $sy = $rect.Top; $sw = $w; $sh = $h
        if ($hr -eq 0 -and ($dwmRect.Right - $dwmRect.Left) -gt 0 -and ($dwmRect.Bottom - $dwmRect.Top) -gt 0) {
            $sx = $dwmRect.Left; $sy = $dwmRect.Top
            $sw = $dwmRect.Right - $dwmRect.Left
            $sh = $dwmRect.Bottom - $dwmRect.Top
        }
        $bmp = New-Object System.Drawing.Bitmap($sw, $sh, [System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
        $gfx = [System.Drawing.Graphics]::FromImage($bmp)
        try {
            $gfx.CopyFromScreen($sx, $sy, 0, 0, (New-Object System.Drawing.Size($sw, $sh)), [System.Drawing.CopyPixelOperation]::SourceCopy)
        } finally {
            $gfx.Dispose()
        }
    }

    $bmp.Save($OutFile, [System.Drawing.Imaging.ImageFormat]::Png)
    $finalW = $bmp.Width; $finalH = $bmp.Height
    $bmp.Dispose()
    return [pscustomobject]@{
        OutFile = $OutFile
        Width   = $finalW
        Height  = $finalH
        Method  = $method
        Rect    = "$($rect.Left),$($rect.Top) $($w)x$($h)"
    }
}

function Set-WindowSize {
    param(
        [Parameter(Mandatory)][IntPtr]$Hwnd,
        [Parameter(Mandatory)][int]$W,
        [Parameter(Mandatory)][int]$H,
        [int]$X = 40,
        [int]$Y = 60
    )
    [void][AgamUiWin32]::ShowWindow($Hwnd, [AgamUiWin32]::SW_RESTORE)
    Start-Sleep -Milliseconds 120
    [void][AgamUiWin32]::MoveWindow($Hwnd, $X, $Y, $W, $H, $true)
    Start-Sleep -Milliseconds 250
    $rect = New-Object AgamUiWin32+RECT
    [void][AgamUiWin32]::GetWindowRect($Hwnd, [ref]$rect)
    return [pscustomobject]@{ Width = ($rect.Right - $rect.Left); Height = ($rect.Bottom - $rect.Top); Left = $rect.Left; Top = $rect.Top }
}

function Focus-AgamWindow {
    param([Parameter(Mandatory)][IntPtr]$Hwnd)
    [void][AgamUiWin32]::ShowWindow($Hwnd, [AgamUiWin32]::SW_SHOW)
    [void][AgamUiWin32]::SetForegroundWindow($Hwnd)
    Start-Sleep -Milliseconds 180
}

function Get-UiaElements {
    param([Parameter(Mandatory)][IntPtr]$Hwnd, [int]$MaxNodes = 250)
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($Hwnd)
    if (-not $root) { return @() }
    $all = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, [System.Windows.Automation.Condition]::TrueCondition)
    $items = @()
    $limit = [Math]::Min($all.Count, $MaxNodes)
    for ($i = 0; $i -lt $limit; $i++) {
        $el = $all[$i]
        $cur = $el.Current
        $r = $cur.BoundingRectangle
        $items += [pscustomobject]@{
            Index       = $i
            ControlType = $cur.ControlType.ProgrammaticName
            Name        = $cur.Name
            Enabled     = $cur.IsEnabled
            Offscreen   = $cur.IsOffscreen
            Bounds      = if ($r.IsEmpty) { "" } else { "$([int]$r.Left),$([int]$r.Top) $([int]$r.Width)x$([int]$r.Height)" }
            CenterX     = if ($r.IsEmpty) { 0 } else { [int]($r.Left + $r.Width / 2) }
            CenterY     = if ($r.IsEmpty) { 0 } else { [int]($r.Top + $r.Height / 2) }
            Focusable   = $cur.IsKeyboardFocusable
            HasFocus    = $cur.HasKeyboardFocus
        }
    }
    return $items
}

function Click-UiaByName {
    param(
        [Parameter(Mandatory)][IntPtr]$Hwnd,
        [Parameter(Mandatory)][string]$Name,
        [int]$Occurrence = 0
    )
    $root = [System.Windows.Automation.AutomationElement]::FromHandle($Hwnd)
    $cond = New-Object System.Windows.Automation.PropertyCondition([System.Windows.Automation.AutomationElement]::NameProperty, $Name)
    $matches = $root.FindAll([System.Windows.Automation.TreeScope]::Descendants, $cond)
    if ($matches.Count -le $Occurrence) {
        throw "UIA element named '$Name' (occurrence $Occurrence) not found (count=$($matches.Count))"
    }
    $el = $matches[$Occurrence]
    $invObj = $null
    if ($el.TryGetCurrentPattern([System.Windows.Automation.InvokePattern]::Pattern, [ref]$invObj)) {
        $invObj.Invoke()
        Start-Sleep -Milliseconds 180
        return "invoked"
    }
    $r = $el.Current.BoundingRectangle
    if ($r.IsEmpty) {
        throw "UIA element '$Name' has empty bounds and no InvokePattern"
    }
    Focus-AgamWindow -Hwnd $Hwnd
    [AgamUiWin32]::LeftClick([int]($r.Left + $r.Width / 2), [int]($r.Top + $r.Height / 2))
    Start-Sleep -Milliseconds 180
    return "clicked@$([int]($r.Left + $r.Width / 2)),$([int]($r.Top + $r.Height / 2))"
}

function Click-WindowRelative {
    param(
        [Parameter(Mandatory)][IntPtr]$Hwnd,
        [Parameter(Mandatory)][int]$RelX,
        [Parameter(Mandatory)][int]$RelY
    )
    $rect = New-Object AgamUiWin32+RECT
    [void][AgamUiWin32]::GetWindowRect($Hwnd, [ref]$rect)
    Focus-AgamWindow -Hwnd $Hwnd
    [AgamUiWin32]::LeftClick($rect.Left + $RelX, $rect.Top + $RelY)
    Start-Sleep -Milliseconds 200
}

function Send-AgamKeys {
    param(
        [Parameter(Mandatory)][IntPtr]$Hwnd,
        [Parameter(Mandatory)][string]$Keys
    )
    Focus-AgamWindow -Hwnd $Hwnd
    [System.Windows.Forms.SendKeys]::SendWait($Keys)
    Start-Sleep -Milliseconds 220
}

# CLI dispatch
switch ($Action) {
    "dpi" {
        Get-RealDisplayDpi | Format-List
    }
    "list-windows" {
        Find-AgamWindows -TargetPid $ProcessId | Format-Table -AutoSize
    }
    "capture" {
        $win = Find-AgamWindow -WindowTitle $Title -TargetPid $ProcessId
        if (-not $win) { throw "Window '$Title' not found" }
        if (-not $OutPath) { throw "-OutPath required for capture" }
        Save-WindowScreenshot -Hwnd $win.Hwnd -OutFile $OutPath -ScreenCopyOnly:$UseScreenCopy | Format-List
    }
    "dump-uia" {
        $win = Find-AgamWindow -WindowTitle $Title -TargetPid $ProcessId
        if (-not $win) { throw "Window '$Title' not found" }
        Get-UiaElements -Hwnd $win.Hwnd | Format-Table -AutoSize
    }
    "resize" {
        $win = Find-AgamWindow -WindowTitle $Title -TargetPid $ProcessId
        if (-not $win) { throw "Window '$Title' not found" }
        Set-WindowSize -Hwnd $win.Hwnd -W $Width -H $Height | Format-List
    }
    "maximize" {
        $win = Find-AgamWindow -WindowTitle $Title -TargetPid $ProcessId
        if (-not $win) { throw "Window '$Title' not found" }
        [void][AgamUiWin32]::ShowWindow($win.Hwnd, [AgamUiWin32]::SW_MAXIMIZE)
        Start-Sleep -Milliseconds 250
    }
    "restore" {
        $win = Find-AgamWindow -WindowTitle $Title -TargetPid $ProcessId
        if (-not $win) { throw "Window '$Title' not found" }
        [void][AgamUiWin32]::ShowWindow($win.Hwnd, [AgamUiWin32]::SW_RESTORE)
        Start-Sleep -Milliseconds 250
    }
}
