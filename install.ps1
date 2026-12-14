# Installs the latest codeto3d release for Windows (PowerShell 5.1 or newer):
#   irm https://raw.githubusercontent.com/mooumari/codeto3d/master/install.ps1 | iex
# Puts codeto3d.exe in $env:CODETO3D_DIR (default: %LOCALAPPDATA%\codeto3d\bin)
# and adds that folder to your user PATH. $env:CODETO3D_VERSION picks a release
# (default: the newest).
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue' # the progress bar makes downloads very slow
[Net.ServicePointManager]::SecurityProtocol = [Net.ServicePointManager]::SecurityProtocol -bor [Net.SecurityProtocolType]::Tls12

$repo = 'mooumari/codeto3d'
$dir = if ($env:CODETO3D_DIR) { $env:CODETO3D_DIR } else { Join-Path $env:LOCALAPPDATA 'codeto3d\bin' }

# Only an x64 build is made; Windows on ARM runs it too (emulated).
$arch = $env:PROCESSOR_ARCHITECTURE
if ($env:PROCESSOR_ARCHITEW6432) { $arch = $env:PROCESSOR_ARCHITEW6432 }
if ($arch -ne 'AMD64' -and $arch -ne 'ARM64') {
  throw "codeto3d: no ready build for $arch (64-bit Windows only)"
}
$target = 'x86_64-pc-windows-msvc'

# The newest release, pre-releases included (0.x releases are marked as previews),
# from the releases feed (the GitHub API limits requests without a login), or the
# one in $env:CODETO3D_VERSION (for example v0.1.2).
$tag = $env:CODETO3D_VERSION
if (-not $tag) {
  $feed = (Invoke-WebRequest -UseBasicParsing "https://github.com/$repo/releases.atom").Content
  if ($feed -is [byte[]]) { $feed = [Text.Encoding]::UTF8.GetString($feed) } # PowerShell 5.1 on xml
  $m = [regex]::Match($feed, 'releases/tag/([^"<]+)')
  if ($m.Success) { $tag = $m.Groups[1].Value }
}
if (-not $tag) { throw 'codeto3d: could not find a release' }

$name = "codeto3d-$tag-$target"
$tmp = Join-Path ([IO.Path]::GetTempPath()) ("codeto3d-" + [Guid]::NewGuid())
New-Item -ItemType Directory -Path $tmp | Out-Null
try {
  Write-Host "downloading $name"
  $zip = Join-Path $tmp "$name.zip"
  Invoke-WebRequest -UseBasicParsing "https://github.com/$repo/releases/download/$tag/$name.zip" -OutFile $zip
  Expand-Archive -Path $zip -DestinationPath $tmp -Force
  New-Item -ItemType Directory -Path $dir -Force | Out-Null
  Copy-Item -Path (Join-Path $tmp "$name\codeto3d.exe") -Destination (Join-Path $dir 'codeto3d.exe') -Force
} finally {
  Remove-Item -Recurse -Force $tmp -ErrorAction SilentlyContinue
}
Write-Host "installed $(Join-Path $dir 'codeto3d.exe') ($tag)"

# On the user PATH for new terminals, and in this one now.
$userPath = [Environment]::GetEnvironmentVariable('Path', 'User')
$parts = @($userPath -split ';' | Where-Object { $_ })
if ($parts -notcontains $dir) {
  [Environment]::SetEnvironmentVariable('Path', (($parts + $dir) -join ';'), 'User')
  Write-Host "added $dir to your user PATH (new terminals see it)"
}
if (@($env:Path -split ';') -notcontains $dir) { $env:Path = "$env:Path;$dir" }
