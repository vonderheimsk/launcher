$ErrorActionPreference = 'Stop'
$metadata = cargo metadata --locked --no-deps --format-version 1 | ConvertFrom-Json
if ($LASTEXITCODE) { exit $LASTEXITCODE }
$version = ($metadata.packages | Where-Object name -eq launcher).version
if (!$version) { throw "Missing launcher version" }

$source = 'target/release/launcher.exe'
$dir = New-Item -ItemType Directory -Path (Join-Path $env:RUNNER_TEMP "package-windows-$([guid]::NewGuid())")
$licenses = 'LICENSE', 'crates/launcher/fonts/Inter-LICENSE.txt', 'crates/launcher/fonts/Geist-LICENSE.txt'
Copy-Item -LiteralPath (@($source) + $licenses) -Destination $dir.FullName
$hash = (Get-FileHash -Algorithm SHA256 $source).Hash
if ((Get-FileHash "$dir/launcher.exe").Hash -ne $hash) { throw "Executable hash mismatch" }
@{
    version = $version
    commit = $env:GITHUB_SHA
    target = 'x86_64-pc-windows-msvc'
    sha256 = $hash
} | ConvertTo-Json | Set-Content "$dir/build-info.json" -Encoding utf8
"path=$($dir.FullName)" >> $env:GITHUB_OUTPUT
"name=launcher-$version-windows-x64-$($env:GITHUB_SHA.Substring(0, 8))" >> $env:GITHUB_OUTPUT
"launcher.exe SHA-256: $hash" >> $env:GITHUB_STEP_SUMMARY
