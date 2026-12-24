param([switch]$Test, [switch]$Package)
$ErrorActionPreference = 'Stop'
Set-Location -LiteralPath $PSScriptRoot

$cargoVersion = (Select-String -Path 'Cargo.toml' -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches.Groups[1].Value
if (-not $cargoVersion) {
    throw 'Unable to read package version from Cargo.toml.'
}

if ($Test) {
    $oldConfig = $env:STATBAR_CONFIG_DIR
    $oldPreviews = $env:STATBAR_POPUP_DUMP_DIR
    $scratch = Join-Path ([IO.Path]::GetTempPath()) ('statbar-test-' + [guid]::NewGuid())
    New-Item -ItemType Directory -Path $scratch | Out-Null
    try {
        $env:STATBAR_CONFIG_DIR = $scratch
        $env:STATBAR_POPUP_DUMP_DIR = $scratch
        cargo test --locked -- --include-ignored
        if ($LASTEXITCODE) { throw 'Rust tests failed.' }
    } finally {
        $env:STATBAR_CONFIG_DIR = $oldConfig
        $env:STATBAR_POPUP_DUMP_DIR = $oldPreviews
        Remove-Item -LiteralPath $scratch -Recurse -Force
    }
}

$running = @(Get-Process -Name 'statbar*' -ErrorAction SilentlyContinue | ForEach-Object { $_.Path })
$target = Join-Path $PSScriptRoot 'target'
if ($Package -or $running -contains (Join-Path $target 'release\statbar.exe')) {
    # Packaging is independent of the executable used for local development.
    $target = Join-Path $target 'package-build'
}
$release = Join-Path $target 'release\statbar.exe'
$exe = Join-Path $PSScriptRoot 'dist\StatBar.exe'
$zip = Join-Path $PSScriptRoot "dist\StatBar_${cargoVersion}_x64-portable.zip"
if ($running -contains $exe -or $running -contains $release) {
    throw 'The output executable is running. Exit that instance before building.'
}
cargo build --release --locked --target-dir $target
if ($LASTEXITCODE) { throw 'Release build failed.' }

New-Item -ItemType Directory -Force -Path dist | Out-Null
$expected = (Get-FileHash -LiteralPath $release).Hash
# Refresh an existing archive even for an EXE-only rebuild, so it never silently goes stale.
if ($Package -or (Test-Path -LiteralPath $zip)) {
    Add-Type -AssemblyName System.IO.Compression.FileSystem
    $stage = Join-Path $target ('package-' + [guid]::NewGuid())
    New-Item -ItemType Directory -Path $stage | Out-Null
    try {
        $stagedExe = Join-Path $stage 'StatBar.exe'
        $stagedZip = Join-Path $stage 'StatBar.zip'
        Copy-Item -LiteralPath $release -Destination $stagedExe
        $bundleFiles = @($stagedExe, 'README.md', 'LICENSE')
        if (Test-Path -LiteralPath 'README_EN.md') {
            $bundleFiles += 'README_EN.md'
        }
        Compress-Archive -LiteralPath $bundleFiles -DestinationPath $stagedZip
        $archive = [IO.Compression.ZipFile]::OpenRead($stagedZip)
        try {
            $stream = $archive.GetEntry('StatBar.exe').Open()
            try { $packed = (Get-FileHash -InputStream $stream).Hash } finally { $stream.Dispose() }
        } finally { $archive.Dispose() }
        if ($packed -ne $expected) { throw 'Packaged executable does not match the release build.' }
        Copy-Item -LiteralPath README.md -Destination dist\README.md -Force
        Copy-Item -LiteralPath $stagedExe -Destination $exe -Force
        Move-Item -LiteralPath $stagedZip -Destination $zip -Force
        Write-Host "Packaged $zip"
    } finally {
        Remove-Item -LiteralPath $stage -Recurse -Force
    }
} else {
    Copy-Item -LiteralPath $release -Destination $exe -Force
}
if ((Get-FileHash -LiteralPath $exe).Hash -ne $expected) { throw 'Distribution executable mismatch.' }
Write-Host "Built $exe from $release (SHA-256 $expected)"
