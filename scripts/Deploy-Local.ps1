param(
    [string]$Destination = (Join-Path $PSScriptRoot '../../ALIR-App-0.3.0'),
    [switch]$Build
)

$ErrorActionPreference = 'Stop'
$repository = (Resolve-Path -LiteralPath (Join-Path $PSScriptRoot '..')).Path

Push-Location -LiteralPath $repository
try {
    if ($Build) {
        npm.cmd run build
        if ($LASTEXITCODE -ne 0) { throw 'The frontend build failed.' }
        cargo build --locked --profile inference -p alir-runtime --bin alir-worker
        if ($LASTEXITCODE -ne 0) { throw 'The optimized worker build failed.' }
        cargo build --locked -p alir-desktop
        if ($LASTEXITCODE -ne 0) { throw 'The desktop build failed.' }
    }

    $desktop = Get-Item -LiteralPath 'target/debug/alir-desktop.exe'
    $worker = Get-Item -LiteralPath 'target/inference/alir-worker.exe'
    $destinationPath = [IO.Path]::GetFullPath($Destination, $repository)
    New-Item -ItemType Directory -Path $destinationPath -Force | Out-Null
    $desktopName = 'ALIR-0.3.0.exe'
    Copy-Item -LiteralPath $desktop.FullName -Destination (Join-Path $destinationPath $desktopName)
    Copy-Item -LiteralPath $worker.FullName -Destination (Join-Path $destinationPath $worker.Name)
    $webviewLoader = Join-Path $desktop.DirectoryName 'WebView2Loader.dll'
    if (Test-Path -LiteralPath $webviewLoader -PathType Leaf) {
        Copy-Item -LiteralPath $webviewLoader -Destination (Join-Path $destinationPath 'WebView2Loader.dll')
    }
    Get-Item -LiteralPath (Join-Path $destinationPath $desktopName), (Join-Path $destinationPath $worker.Name)
} finally {
    Pop-Location
}
