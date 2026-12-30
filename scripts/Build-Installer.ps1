param([switch]$Cuda)

$ErrorActionPreference = 'Stop'
$repo = (Resolve-Path (Join-Path $PSScriptRoot '..')).Path
$targetTriple = 'x86_64-pc-windows-msvc'
$rustToolchain = "stable-$targetTriple"
$previousRustToolchain = $env:RUSTUP_TOOLCHAIN

Push-Location -LiteralPath $repo
try {
    $env:RUSTUP_TOOLCHAIN = $rustToolchain
    $workerFeatures = if ($Cuda) { @('--features', 'cuda') } else { @() }
    $desktopFeatures = if ($Cuda) { @('--features', 'cuda') } else { @() }
    npm.cmd ci
    if ($LASTEXITCODE -ne 0) { throw 'Frontend dependencies failed to install.' }
    cargo build --release --locked --target $targetTriple -p alir-runtime --bin alir-worker @workerFeatures
    if ($LASTEXITCODE -ne 0) { throw 'The standalone worker build failed.' }
    New-Item -ItemType Directory -Force -Path 'src-tauri/binaries' | Out-Null
    Copy-Item -LiteralPath "target/$targetTriple/release/alir-worker.exe" -Destination "src-tauri/binaries/alir-worker-$targetTriple.exe"
    npm.cmd run tauri -- build --ci --target $targetTriple --bundles nsis --config src-tauri/tauri.installer.json @desktopFeatures
    if ($LASTEXITCODE -ne 0) { throw 'The ALIR installer build failed.' }
} finally {
    $env:RUSTUP_TOOLCHAIN = $previousRustToolchain
    Pop-Location
}
