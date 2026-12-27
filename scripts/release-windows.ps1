<#
.SYNOPSIS
    Build a redacted, allowlist-staged Windows release bundle and per-user NSIS installer for Agam.
.DESCRIPTION
    Windows PowerShell 5.1 compatible. Builds agam and agam-cli with --remap-path-prefix
    so local user/cargo/repo paths are not embedded in shipped release binaries.
#>
[CmdletBinding()]
param(
    [string]$Version = "",
    [switch]$SkipBuild,
    [string]$MakensisPath = ""
)

$ErrorActionPreference = "Stop"
$RepoRoot = (Resolve-Path (Join-Path $PSScriptRoot "..")).Path
Push-Location $RepoRoot
try {
    # 1. Resolve version from Cargo.toml if not specified
    if (-not $Version) {
        $cargoToml = Get-Content -Raw (Join-Path $RepoRoot "Cargo.toml")
        if ($cargoToml -match '(?m)^version\s*=\s*"([^"]+)"') {
            $Version = $Matches[1]
        } else {
            throw "Could not determine version from Cargo.toml"
        }
    }

    # 2. Locate makensis.exe
    if (-not $MakensisPath) {
        $candidates = @(
            @(
                (Get-Command makensis -ErrorAction SilentlyContinue | Select-Object -ExpandProperty Source -ErrorAction SilentlyContinue),
                (Join-Path $env:LOCALAPPDATA "Programs\NSIS\makensis.exe"),
                "C:\Program Files (x86)\NSIS\makensis.exe",
                "C:\Program Files\NSIS\makensis.exe"
            ) | Where-Object { $_ -and (Test-Path $_) }
        )
        if ($candidates.Count -eq 0) {
            throw "makensis.exe not found. Install NSIS or pass -MakensisPath."
        }
        $MakensisPath = [string]$candidates[0]
    }
    $nsisVersion = (& $MakensisPath /VERSION).Trim()

    # 3. Git provenance (read-only; ignore untracked local dev/asset dirs so committed HEAD reports clean)
    $gitCommit = (git rev-parse HEAD).Trim()
    $gitShort = (git rev-parse --short HEAD).Trim()
    $dirtyLines = git status --porcelain -uno
    $isDirty = ($null -ne $dirtyLines -and @($dirtyLines).Count -gt 0)

    # 4. Build release binaries with path redaction & optional native tool auto-discovery
    if (-not $SkipBuild) {
        $prevPath = $env:PATH
        $prevLibclang = $env:LIBCLANG_PATH
        $prevCmake = $env:CMAKE
        $prevCFlagsRel = $env:CMAKE_C_FLAGS_RELEASE
        $prevCxxFlagsRel = $env:CMAKE_CXX_FLAGS_RELEASE
        $prevGgmlNative = $env:GGML_NATIVE
        if (-not (Get-Command cmake -ErrorAction SilentlyContinue) -and (Test-Path "C:\Program Files\CMake\bin\cmake.exe")) {
            $env:PATH = "C:\Program Files\CMake\bin;$env:PATH"
            if (-not $env:CMAKE) { $env:CMAKE = "C:\Program Files\CMake\bin\cmake.exe" }
        }
        if (-not $env:LIBCLANG_PATH -and (Test-Path "C:\Program Files\LLVM\bin\libclang.dll")) {
            $env:LIBCLANG_PATH = "C:\Program Files\LLVM\bin"
        }

        $cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE ".cargo" }
        $rustupHome = if ($env:RUSTUP_HOME) { $env:RUSTUP_HOME } else { Join-Path $env:USERPROFILE ".rustup" }
        $remapFlags = @(
            "--remap-path-prefix=$RepoRoot=/agam",
            "--remap-path-prefix=$cargoHome=/cargo",
            "--remap-path-prefix=$rustupHome=/rustup",
            "--remap-path-prefix=$env:USERPROFILE=/user"
        ) -join " "
        $prevRustFlags = $env:RUSTFLAGS
        try {
            $env:RUSTFLAGS = if ($prevRustFlags) { "$prevRustFlags $remapFlags" } else { $remapFlags }
            # Force MSVC /O2 optimization for whisper-rs-sys / ggml-cpu (defaults to /Od otherwise!)
            # and disable host-specific AVX2/FMA codegen for portable x64 distribution.
            if (-not $env:CMAKE_C_FLAGS_RELEASE) { $env:CMAKE_C_FLAGS_RELEASE = "/O2 /Ob2 /DNDEBUG" }
            if (-not $env:CMAKE_CXX_FLAGS_RELEASE) { $env:CMAKE_CXX_FLAGS_RELEASE = "/O2 /Ob2 /DNDEBUG" }
            if (-not $env:GGML_NATIVE) { $env:GGML_NATIVE = "OFF" }

            Write-Host "Building release binaries (version $Version, path-redacted, CMAKE_C_FLAGS_RELEASE='$env:CMAKE_C_FLAGS_RELEASE', GGML_NATIVE=$env:GGML_NATIVE)..."
            cargo build --release --locked -p agam -p agam-cli
            if ($LASTEXITCODE -ne 0) {
                throw "cargo build --release failed with exit code $LASTEXITCODE"
            }

            # Verify ggml-cpu actually compiled with /O2 when CL.command.1.tlog is present.
            $tlog = Get-ChildItem -Path (Join-Path $RepoRoot "target\release\build") -Filter "CL.command.1.tlog" -Recurse -ErrorAction SilentlyContinue |
                Where-Object { $_.FullName -like "*whisper-rs-sys*ggml-cpu*" } |
                Sort-Object LastWriteTime -Descending |
                Select-Object -First 1
            if ($tlog) {
                $tlogText = Get-Content -Raw -Encoding Unicode $tlog.FullName -ErrorAction SilentlyContinue
                if ($tlogText -and ($tlogText -match "/O2")) {
                    Write-Host "Verified ggml-cpu release optimization (/O2) in CL.command.1.tlog"
                } else {
                    Write-Warning "CL.command.1.tlog found at $($tlog.FullName) without /O2 flag — check whisper-rs-sys CMake flags!"
                }
            }
        } finally {
            $env:RUSTFLAGS = $prevRustFlags
            $env:PATH = $prevPath
            $env:LIBCLANG_PATH = $prevLibclang
            $env:CMAKE = $prevCmake
            $env:CMAKE_C_FLAGS_RELEASE = $prevCFlagsRel
            $env:CMAKE_CXX_FLAGS_RELEASE = $prevCxxFlagsRel
            $env:GGML_NATIVE = $prevGgmlNative
        }
    }

    # 5. Allowlist staging
    $stageDir = Join-Path $RepoRoot "target\release-stage\$Version"
    $distDir = Join-Path $RepoRoot "dist\v$Version"
    if (Test-Path $stageDir) { Remove-Item -Recurse -Force $stageDir }
    if (Test-Path $distDir) { Remove-Item -Recurse -Force $distDir }
    New-Item -ItemType Directory -Path $stageDir -Force | Out-Null
    New-Item -ItemType Directory -Path $distDir -Force | Out-Null

    $iconSrc = Join-Path $RepoRoot "assets\icons\agam.ico"
    if (-not (Test-Path $iconSrc)) {
        throw "Missing installer icon: $iconSrc"
    }

    $allowlist = @(
        @{ Src = (Join-Path $RepoRoot "target\release\agam.exe"); Name = "agam.exe" },
        @{ Src = (Join-Path $RepoRoot "target\release\agam-cli.exe"); Name = "agam-cli.exe" },
        @{ Src = $iconSrc; Name = "agam.ico" },
        @{ Src = (Join-Path $RepoRoot "LICENSE-MIT"); Name = "LICENSE-MIT" },
        @{ Src = (Join-Path $RepoRoot "LICENSE-APACHE"); Name = "LICENSE-APACHE" },
        @{ Src = (Join-Path $RepoRoot "OFL.txt"); Name = "OFL.txt" },
        @{ Src = (Join-Path $RepoRoot "THIRD_PARTY_NOTICES.md"); Name = "THIRD_PARTY_NOTICES.md" },
        @{ Src = (Join-Path $RepoRoot "PRIVACY.md"); Name = "PRIVACY.md" }
    )
    foreach ($item in $allowlist) {
        if (-not (Test-Path $item.Src)) {
            throw "Required release input missing: $($item.Src)"
        }
        Copy-Item -Path $item.Src -Destination (Join-Path $stageDir $item.Name) -Force
    }

    # 6. Build NSIS installer
    $versionedSetupName = "Agam-$Version-win64-setup.exe"
    $versionedSetupPath = Join-Path $distDir $versionedSetupName
    $canonicalSetupPath = Join-Path $distDir "Agam-Setup.exe"
    $nsiScript = Join-Path $RepoRoot "packaging\windows\agam.nsi"

    Write-Host "Running NSIS ($nsisVersion) -> $versionedSetupName..."
    & $MakensisPath "/DVERSION=$Version" "/DSTAGE_DIR=$stageDir" "/DOUT_FILE=$versionedSetupPath" $nsiScript
    if ($LASTEXITCODE -ne 0) {
        throw "makensis failed with exit code $LASTEXITCODE"
    }
    Copy-Item -Path $versionedSetupPath -Destination $canonicalSetupPath -Force

    # Copy notices alongside installer
    Copy-Item -Path (Join-Path $RepoRoot "THIRD_PARTY_NOTICES.md") -Destination (Join-Path $distDir "THIRD_PARTY_NOTICES.md") -Force

    # 7. Generate RELEASE_NOTES.md (unsigned label explicit)
    $releaseNotes = @"
# Agam v$Version for Windows (Unsigned)

> **Signing status:** **Unsigned.** Windows SmartScreen may show a warning until an Authenticode certificate is provisioned.

## Highlights
- Per-user installer targeting `%LOCALAPPDATA%\Programs\Agam` (no administrator elevation required).
- Upgrades preserve existing configuration (`%APPDATA%\agam`), SQLite history, dictionary, notes, meetings, and downloaded models (`%LOCALAPPDATA%\agam`).
- Built from commit ``$gitShort`` (dirty: ``$isDirty``) with local source path redaction (`--remap-path-prefix`).

## System Requirements
- Windows 10/11 (x86_64)
- Microphone input device for dictation
- Optional local models are downloaded on demand from the Hub or `agam-cli models pull` (not bundled in the installer).

## Verification
Verify downloads against `SHA256SUMS.txt` using PowerShell:
````powershell
Get-FileHash .\Agam-$Version-win64-setup.exe -Algorithm SHA256
````
"@
    Set-Content -Path (Join-Path $distDir "RELEASE_NOTES.md") -Value $releaseNotes -Encoding UTF8

    # 8. SHA256SUMS.txt & release-manifest.json
    $sumTargets = @($canonicalSetupPath, $versionedSetupPath, (Join-Path $distDir "THIRD_PARTY_NOTICES.md"))
    $sumLines = New-Object System.Collections.Generic.List[string]
    $manifestFiles = New-Object System.Collections.Generic.List[hashtable]

    foreach ($t in $sumTargets) {
        $fi = Get-Item $t
        $hash = (Get-FileHash -Path $t -Algorithm SHA256).Hash.ToLowerInvariant()
        $sumLines.Add("$hash  $($fi.Name)")
        $manifestFiles.Add([ordered]@{
            name = $fi.Name
            size_bytes = $fi.Length
            sha256 = $hash
        })
    }
    Set-Content -Path (Join-Path $distDir "SHA256SUMS.txt") -Value ($sumLines -join "`n") -Encoding ASCII

    $manifest = [ordered]@{
        product = "Agam"
        version = $Version
        platform = "win64"
        installer_type = "nsis-per-user"
        signed = $false
        git_commit = $gitCommit
        git_dirty = $isDirty
        nsis_version = $nsisVersion
        built_at_utc = [DateTime]::UtcNow.ToString("o")
        binaries = @(
            [ordered]@{
                name = "agam.exe"
                size_bytes = (Get-Item (Join-Path $stageDir "agam.exe")).Length
                sha256 = (Get-FileHash -Path (Join-Path $stageDir "agam.exe") -Algorithm SHA256).Hash.ToLowerInvariant()
            },
            [ordered]@{
                name = "agam-cli.exe"
                size_bytes = (Get-Item (Join-Path $stageDir "agam-cli.exe")).Length
                sha256 = (Get-FileHash -Path (Join-Path $stageDir "agam-cli.exe") -Algorithm SHA256).Hash.ToLowerInvariant()
            }
        )
        artifacts = $manifestFiles
    }
    $manifest | ConvertTo-Json -Depth 5 | Set-Content -Path (Join-Path $distDir "release-manifest.json") -Encoding UTF8

    Write-Host "Release bundle ready: $distDir"
} finally {
    Pop-Location
}
