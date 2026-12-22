param([ValidateSet('arm64','x64')] [string] $Architecture)

$ErrorActionPreference = 'Stop'
$kits = Join-Path ${env:ProgramFiles(x86)} 'Windows Kits\10\bin'
$vswhere = Join-Path ${env:ProgramFiles(x86)} 'Microsoft Visual Studio\Installer\vswhere.exe'
$vs = & $vswhere -latest -products '*' -property installationPath
if (!$vs) { throw 'No Visual Studio found' }

$toolsets = Join-Path $vs 'VC\Tools\MSVC'
$targetTools = Get-ChildItem $toolsets -Directory | Sort-Object Name -Descending |
    ForEach-Object { Join-Path $_.FullName "lib\$Architecture\libcmt.lib" } |
    Where-Object { Test-Path $_ } | Select-Object -First 1
if (!$targetTools) { throw "Missing MSVC $Architecture libraries" }
Write-Host "MSVC target: $targetTools"

# fxc may be available only in the x64 SDK host tools on ARM64 Windows.
# The shader compiler's CPU does not control the Rust binary target.
function Find-SdkTool([string] $Tool) {
    foreach ($sdk in (Get-ChildItem $kits -Directory | Sort-Object Name -Descending)) {
        foreach ($cpu in @($Architecture, 'x64', 'x86')) {
            $file = Join-Path $sdk.FullName "$cpu\$Tool"
            if (Test-Path $file) { return $file }
        }
    }
    throw "Missing Windows SDK $Tool"
}

$fxc = Find-SdkTool 'fxc.exe'
$rc = Find-SdkTool 'rc.exe'
Write-Host "Shader compiler: $fxc"
Write-Host "Resource compiler: $rc"
"GPUI_FXC_PATH=$fxc" >> $env:GITHUB_ENV
(Split-Path $rc) >> $env:GITHUB_PATH

if (-not (Get-Command rustup -ErrorAction SilentlyContinue)) {
    $installer = Join-Path $env:RUNNER_TEMP 'rustup-init.exe'
    $url = "https://static.rust-lang.org/rustup/dist/$env:NATIVE_TARGET/rustup-init.exe"
    Invoke-WebRequest -Uri $url -OutFile $installer
    $checksum = (Invoke-RestMethod "$url.sha256").Split(' ')[0].Trim()
    if ((Get-FileHash $installer -Algorithm SHA256).Hash -ne $checksum) { throw 'rustup checksum mismatch' }
    & $installer -y --default-host $env:NATIVE_TARGET --default-toolchain none --profile minimal --no-modify-path
    if ($LASTEXITCODE -ne 0) { throw 'rustup installation failed' }
    (Join-Path $HOME '.cargo\bin') >> $env:GITHUB_PATH
}
