# Builds release mu, then mu-setup with that mu.exe embedded, and copies it to dist\mu-setup-<version>-x64.exe.
# Usage: pwsh tools/build-installer.ps1
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path -Parent $PSScriptRoot)

if (-not $env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR = Join-Path $env:USERPROFILE '.cache\mu-target' }
# Keep the builder's user folder and checkout path out of the shipped exe (panic locations embed
# dependency source paths). Changing RUSTFLAGS rebuilds everything once.
# Encoded form (0x1f-separated) because paths may contain spaces.
$env:CARGO_ENCODED_RUSTFLAGS = "--remap-path-prefix=$($env:USERPROFILE)=~" + [char]0x1f + "--remap-path-prefix=$((Get-Location).Path)=mu"
# Some dependencies bake env!("CARGO_MANIFEST_DIR") into the exe, which the remap above can't touch.
# Reach the cargo folder through a neutral junction so that path has no user name in it.
$cargoHome = if ($env:CARGO_HOME) { $env:CARGO_HOME } else { Join-Path $env:USERPROFILE '.cargo' }
$neutral = Join-Path $env:ProgramData 'mu-build\cargo'
if (-not (Test-Path $neutral)) {
    New-Item -ItemType Directory -Force (Split-Path $neutral) | Out-Null
    New-Item -ItemType Junction -Path $neutral -Target $cargoHome | Out-Null
}
$env:CARGO_HOME = $neutral
# gpui compiles its shaders at launch from this source file, by its path on the builder's PC, when its debug
# checks are on. Such an exe starts slowly here and not at all on any other PC.
function Assert-ShadersEmbedded($exe) {
    if ([Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($exe)).Contains('shaders.hlsl')) { throw "$(Split-Path -Leaf $exe) compiles its shaders at launch instead of carrying them" }
}
$version = (Select-String -Path Cargo.toml -Pattern '^version\s*=\s*"([^"]+)"' | Select-Object -First 1).Matches[0].Groups[1].Value

cargo build --release --locked --bin mu
if ($LASTEXITCODE) { throw 'cargo build (mu) failed' }
$mu = Join-Path $env:CARGO_TARGET_DIR 'release\mu.exe'
if ([Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes($mu)).Contains("\Users\$env:USERNAME")) { throw 'mu.exe still contains the builder''s user folder path' }
Assert-ShadersEmbedded $mu

$env:MU_SETUP_PAYLOAD = $mu
cargo build --release --locked --bin mu-setup
if ($LASTEXITCODE) { throw 'cargo build (mu-setup) failed' }
Remove-Item Env:MU_SETUP_PAYLOAD
$setup = Join-Path $env:CARGO_TARGET_DIR 'release\mu-setup.exe'
Assert-ShadersEmbedded $setup

New-Item -ItemType Directory -Force dist | Out-Null
$out = "dist\mu-setup-$version-x64.exe"
Copy-Item $setup $out -Force
"{0} ({1:N1} MB)" -f $out, ((Get-Item $out).Length / 1MB)

# Portable zip next to the installer.
$name = "mu-v$version-windows-x64"
$stage = Join-Path $env:TEMP $name
Remove-Item $stage -Recurse -Force -ErrorAction SilentlyContinue
New-Item -ItemType Directory $stage | Out-Null
Copy-Item $mu, LICENSE, THIRD_PARTY_NOTICES.md, THIRD_PARTY_LICENSES.txt -Destination $stage
Compress-Archive -Path "$stage\*" -DestinationPath "dist\$name.zip" -Force
Remove-Item $stage -Recurse -Force
Get-ChildItem dist -Include *.exe, *.zip -Recurse | ForEach-Object { "{0}  {1}" -f (Get-FileHash $_.FullName -Algorithm SHA256).Hash.ToLower(), $_.Name }
