<#
.SYNOPSIS
    Pixel-level visual diff between before/ and after/ UI screenshots for Agam v1.4.
.DESCRIPTION
    Compares matching PNG filenames in BeforeDir vs AfterDir using System.Drawing.Bitmap
    (LockBits for fast scanning). Outputs diff highlight PNGs (magenta overlay on changed
    pixels, dark dimmed unchanged pixels) and prints + optionally writes a JSON summary
    with exact % changed pixels and dimension deltas.
.EXAMPLE
    .\tests\ui\visual_diff.ps1
    .\tests\ui\visual_diff.ps1 -BeforeDir docs\redesign\screenshots\before -AfterDir docs\redesign\screenshots\after -DiffDir docs\redesign\screenshots\diff -Threshold 12 -OutJson docs\redesign\screenshots\diff\summary.json
#>
[CmdletBinding()]
param(
    [string]$BeforeDir = "docs\redesign\screenshots\before",
    [string]$AfterDir  = "docs\redesign\screenshots\after",
    [string]$DiffDir   = "docs\redesign\screenshots\diff",
    [int]$Threshold    = 12,
    [string]$Filter    = "*.png",
    [string]$OutJson   = ""
)

$ErrorActionPreference = "Stop"
Add-Type -AssemblyName System.Drawing

if (-not ("AgamVisualDiff" -as [type])) {
    $drawRefs = @("System.Drawing")
    if ($PSVersionTable.PSVersion.Major -ge 6) {
        $drawRefs = @("System.Drawing.Common", "System.Drawing.Primitives", "System.Runtime.InteropServices")
        if ([AppDomain]::CurrentDomain.GetAssemblies() | Where-Object { $_.GetName().Name -eq "System.Private.Windows.GdiPlus" }) {
            $drawRefs += "System.Private.Windows.GdiPlus"
        }
        try {
            Add-Type -AssemblyName System.Private.Windows.Core -ErrorAction SilentlyContinue
            $core = [AppDomain]::CurrentDomain.GetAssemblies() | Where-Object { $_.GetName().Name -eq "System.Private.Windows.Core" }
            if ($core) { $drawRefs += "System.Private.Windows.Core" }
            $gdi = [AppDomain]::CurrentDomain.GetAssemblies() | Where-Object { $_.GetName().Name -eq "System.Private.Windows.GdiPlus" }
            if ($gdi -and ($drawRefs -notcontains "System.Private.Windows.GdiPlus")) { $drawRefs += "System.Private.Windows.GdiPlus" }
        } catch {}
    }
    Add-Type -ReferencedAssemblies $drawRefs -TypeDefinition @"
using System;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;

public class AgamDiffResult {
    public int BeforeWidth { get; set; }
    public int BeforeHeight { get; set; }
    public int AfterWidth { get; set; }
    public int AfterHeight { get; set; }
    public int ComparedWidth { get; set; }
    public int ComparedHeight { get; set; }
    public long TotalPixels { get; set; }
    public long ChangedPixels { get; set; }
    public double ChangedPercent { get; set; }
    public double MeanAbsDelta { get; set; }
    public bool SizeMismatch { get; set; }
}

public static class AgamVisualDiff {
    public static AgamDiffResult Compare(string beforePath, string afterPath, string diffPath, int threshold) {
        using (var bmpA = new Bitmap(beforePath))
        using (var bmpB = new Bitmap(afterPath)) {
            int cw = Math.Max(bmpA.Width, bmpB.Width);
            int ch = Math.Max(bmpA.Height, bmpB.Height);
            int mw = Math.Min(bmpA.Width, bmpB.Width);
            int mh = Math.Min(bmpA.Height, bmpB.Height);
            long changed = 0;
            double sumDelta = 0.0;
            long total = (long)cw * (long)ch;

            using (var normA = new Bitmap(cw, ch, PixelFormat.Format32bppArgb))
            using (var normB = new Bitmap(cw, ch, PixelFormat.Format32bppArgb))
            using (var diffBmp = new Bitmap(cw, ch, PixelFormat.Format32bppArgb)) {
                using (var gA = Graphics.FromImage(normA)) { gA.Clear(Color.Transparent); gA.DrawImage(bmpA, 0, 0, bmpA.Width, bmpA.Height); }
                using (var gB = Graphics.FromImage(normB)) { gB.Clear(Color.Transparent); gB.DrawImage(bmpB, 0, 0, bmpB.Width, bmpB.Height); }

                var rect = new Rectangle(0, 0, cw, ch);
                var dataA = normA.LockBits(rect, ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
                var dataB = normB.LockBits(rect, ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
                var dataD = diffBmp.LockBits(rect, ImageLockMode.WriteOnly, PixelFormat.Format32bppArgb);

                try {
                    int bytes = Math.Abs(dataA.Stride) * ch;
                    byte[] bufA = new byte[bytes];
                    byte[] bufB = new byte[bytes];
                    byte[] bufD = new byte[bytes];

                    Marshal.Copy(dataA.Scan0, bufA, 0, bytes);
                    Marshal.Copy(dataB.Scan0, bufB, 0, bytes);

                    int stride = dataA.Stride;
                    for (int y = 0; y < ch; y++) {
                        int rowOffset = y * stride;
                        for (int x = 0; x < cw; x++) {
                            int i = rowOffset + x * 4;
                            byte bA = bufA[i], gA = bufA[i + 1], rA = bufA[i + 2], aA = bufA[i + 3];
                            byte bB = bufB[i], gB = bufB[i + 1], rB = bufB[i + 2], aB = bufB[i + 3];

                            bool outOfOverlap = (x >= mw || y >= mh);
                            int dr = Math.Abs(rA - rB);
                            int dg = Math.Abs(gA - gB);
                            int db = Math.Abs(bA - bB);
                            int da = Math.Abs(aA - aB);
                            int maxD = Math.Max(Math.Max(dr, dg), Math.Max(db, da));
                            sumDelta += (dr + dg + db + da) / 4.0;

                            if (outOfOverlap) {
                                changed++;
                                // Amber highlight for size-mismatch overflow area
                                bufD[i] = 0; bufD[i + 1] = 180; bufD[i + 2] = 255; bufD[i + 3] = 255;
                            } else if (maxD > threshold) {
                                changed++;
                                // Magenta highlight scaled slightly by delta intensity
                                byte intensity = (byte)Math.Min(255, 160 + (maxD * 95) / 255);
                                bufD[i] = intensity; bufD[i + 1] = 40; bufD[i + 2] = intensity; bufD[i + 3] = 255;
                            } else {
                                // Dimmed grayscale reference of After frame
                                byte lum = (byte)((rB * 299 + gB * 587 + bB * 114) / 1000);
                                byte dim = (byte)(210 + (lum / 6));
                                bufD[i] = dim; bufD[i + 1] = dim; bufD[i + 2] = dim; bufD[i + 3] = 255;
                            }
                        }
                    }

                    Marshal.Copy(bufD, 0, dataD.Scan0, bytes);
                } finally {
                    normA.UnlockBits(dataA);
                    normB.UnlockBits(dataB);
                    diffBmp.UnlockBits(dataD);
                }

                diffBmp.Save(diffPath, ImageFormat.Png);
            }

            return new AgamDiffResult {
                BeforeWidth = bmpA.Width,
                BeforeHeight = bmpA.Height,
                AfterWidth = bmpB.Width,
                AfterHeight = bmpB.Height,
                ComparedWidth = cw,
                ComparedHeight = ch,
                TotalPixels = total,
                ChangedPixels = changed,
                ChangedPercent = total > 0 ? Math.Round((double)changed * 100.0 / (double)total, 2) : 0.0,
                MeanAbsDelta = total > 0 ? Math.Round(sumDelta / (double)total, 2) : 0.0,
                SizeMismatch = (bmpA.Width != bmpB.Width || bmpA.Height != bmpB.Height)
            };
        }
    }
}
"@
}

if (-not (Test-Path $BeforeDir)) { throw "BeforeDir not found: $BeforeDir" }
if (-not (Test-Path $AfterDir))  { throw "AfterDir not found: $AfterDir" }
if (-not (Test-Path $DiffDir))   { New-Item -ItemType Directory -Path $DiffDir -Force | Out-Null }

$beforeFiles = Get-ChildItem -Path $BeforeDir -Filter $Filter -File | Sort-Object Name
$afterFiles  = Get-ChildItem -Path $AfterDir  -Filter $Filter -File | Sort-Object Name

$afterMap = @{}
foreach ($f in $afterFiles) { $afterMap[$f.Name] = $f.FullName }

$beforeMap = @{}
foreach ($f in $beforeFiles) { $beforeMap[$f.Name] = $f.FullName }

$results = @()
$onlyBefore = @()
$onlyAfter = @()

foreach ($bf in $beforeFiles) {
    if (-not $afterMap.ContainsKey($bf.Name)) {
        $onlyBefore += $bf.Name
        continue
    }
    $afPath = $afterMap[$bf.Name]
    $diffPath = Join-Path $DiffDir $bf.Name
    $res = [AgamVisualDiff]::Compare($bf.FullName, $afPath, $diffPath, $Threshold)
    $results += [pscustomobject]@{
        File           = $bf.Name
        BeforeSize     = "$($res.BeforeWidth)x$($res.BeforeHeight)"
        AfterSize      = "$($res.AfterWidth)x$($res.AfterHeight)"
        SizeMismatch   = $res.SizeMismatch
        ChangedPixels  = $res.ChangedPixels
        TotalPixels    = $res.TotalPixels
        ChangedPercent = $res.ChangedPercent
        MeanAbsDelta   = $res.MeanAbsDelta
        DiffImage      = $diffPath
    }
}

foreach ($af in $afterFiles) {
    if (-not $beforeMap.ContainsKey($af.Name)) {
        $onlyAfter += $af.Name
    }
}

Write-Host "`n=== Agam Visual Diff Summary (threshold=$Threshold) ==="
if ($results.Count -gt 0) {
    $results | Format-Table -Property File, BeforeSize, AfterSize, SizeMismatch, ChangedPercent, MeanAbsDelta -AutoSize
    $avgChanged = [math]::Round(($results | Measure-Object -Property ChangedPercent -Average).Average, 2)
    Write-Host "Compared: $($results.Count) pairs | Avg changed: $avgChanged%"
} else {
    Write-Host "No matching PNG filenames found between '$BeforeDir' and '$AfterDir'."
}

if ($onlyBefore.Count -gt 0) {
    Write-Host "Only in before ($($onlyBefore.Count)): $($onlyBefore -join ', ')"
}
if ($onlyAfter.Count -gt 0) {
    Write-Host "Only in after ($($onlyAfter.Count)): $($onlyAfter -join ', ')"
}

if ($OutJson) {
    $outParent = Split-Path -Parent $OutJson
    if ($outParent -and -not (Test-Path $outParent)) {
        New-Item -ItemType Directory -Path $outParent -Force | Out-Null
    }
    $payload = [pscustomobject]@{
        GeneratedAt = (Get-Date).ToString("o")
        BeforeDir   = (Resolve-Path $BeforeDir).Path
        AfterDir    = (Resolve-Path $AfterDir).Path
        DiffDir     = (Resolve-Path $DiffDir).Path
        Threshold   = $Threshold
        Compared    = $results
        OnlyBefore  = $onlyBefore
        OnlyAfter   = $onlyAfter
    }
    $payload | ConvertTo-Json -Depth 5 | Set-Content -Path $OutJson -Encoding UTF8
    Write-Host "Wrote diff JSON to $OutJson"
}
