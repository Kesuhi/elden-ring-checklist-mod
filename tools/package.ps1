# Builds the mod and puts everything a player needs into dist\boss_route and a zip next to it.
$ErrorActionPreference = 'Stop'
$root = Split-Path $PSScriptRoot
$cargo = Join-Path $env:USERPROFILE '.cargo\bin\cargo.exe'
# Panic messages contain source paths. These options keep the builder's user name out of the DLL.
# The variable replaces the flags in .cargo\config.toml, so the first one is repeated here.
$env:CARGO_ENCODED_RUSTFLAGS = @(
    '-Ctarget-feature=+crt-static'
    "--remap-path-prefix=$env:USERPROFILE\.cargo=cargo"
    "--remap-path-prefix=$root=boss_route"
) -join [char]0x1f
& $cargo build --release --locked --manifest-path "$root\Cargo.toml"
if ($LASTEXITCODE) { throw 'build failed' }

$version = (Select-String -Path "$root\Cargo.toml" -Pattern '^version = "(.+)"').Matches[0].Groups[1].Value
$out = "$root\dist\boss_route"
New-Item -ItemType Directory -Force $out | Out-Null
$files = 'target\release\boss_route.dll', 'package\boss_route.me3', 'package\boss_route.toml',
    'README.md', 'LICENSE', 'THIRD_PARTY_LICENSES.txt'
Copy-Item ($files | ForEach-Object { "$root\$_" }) $out
$packed = $files | ForEach-Object { "$out\$(Split-Path $_ -Leaf)" }
$zip = "$root\dist\boss_route-$version.zip"
Compress-Archive $packed $zip -Force
Get-Item ($packed + $zip) | Select-Object Name, Length
