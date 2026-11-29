# Builds the CoMochi installers for x64 and arm64 into dist\.
#
#   powershell -File installer\build.ps1            both
#   powershell -File installer\build.ps1 -Arch x64  one
#
# Needs: Rust with the x86_64-pc-windows-msvc and aarch64-pc-windows-msvc
# targets, the Visual Studio C++ tools for both, and Inno Setup 6.
# Respects CARGO_TARGET_DIR.
param(
    [ValidateSet("x64", "arm64", "both")]
    [string]$Arch = "both"
)
$ErrorActionPreference = "Stop"
$root = Split-Path -Parent $PSScriptRoot
$cargo = Join-Path $env:USERPROFILE ".cargo\bin\cargo.exe"
if (-not (Test-Path $cargo)) { $cargo = "cargo" }
$iscc = @(
    "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe",
    "$env:ProgramFiles\Inno Setup 6\ISCC.exe",
    "$env:LOCALAPPDATA\Programs\Inno Setup 6\ISCC.exe"
) | Where-Object { Test-Path $_ } | Select-Object -First 1
if (-not $iscc) { throw "Inno Setup 6 (ISCC.exe) not found" }

# The version is the workspace's.
$version = (Select-String -Path (Join-Path $root "Cargo.toml") -Pattern '^version = "([^"]+)"').Matches[0].Groups[1].Value
$targetDir = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { Join-Path $root "target" }
$triples = @{ x64 = "x86_64-pc-windows-msvc"; arm64 = "aarch64-pc-windows-msvc" }
$wanted = if ($Arch -eq "both") { @("x64", "arm64") } else { @($Arch) }

Push-Location $root
try {
    foreach ($a in $wanted) {
        $triple = $triples[$a]
        Write-Host "== CoMochi $version for $a ($triple)"
        & $cargo build --release --locked --workspace --target $triple
        if ($LASTEXITCODE) { throw "cargo build failed for $a" }
        $bin = Join-Path $targetDir "$triple\release"
        & $iscc /Qp "/DAppVersion=$version" "/DArch=$a" "/DBinDir=$bin" (Join-Path $PSScriptRoot "comochi.iss")
        if ($LASTEXITCODE) { throw "Inno Setup failed for $a" }
    }
} finally {
    Pop-Location
}
Get-ChildItem (Join-Path $root "dist") -Filter "CoMochi-Setup-$version-*.exe" |
    ForEach-Object { "{0}  {1:N1} MB  {2}" -f $_.Name, ($_.Length / 1MB), (Get-FileHash $_.FullName).Hash }
