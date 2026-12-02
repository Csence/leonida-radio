# Builds dist\RadioPlayer.exe: one file with the player, the server, the extraction, numpy and Pillow.
# People who use the exe need nothing else installed. Building it needs Node.js and Python 3.12+.
#
#   powershell -ExecutionPolicy Bypass -File build.ps1 [-Python python] [-SkipPlayer]
#
#   -Python      the Python to build with (default: python on PATH)
#   -SkipPlayer  reuse build\web instead of rebuilding the Angular player
#
# The build tools (PyInstaller, numpy, Pillow) go into build\venv, which only the build uses.
param([string]$Python = 'python', [switch]$SkipPlayer)
$ErrorActionPreference = 'Stop'
$root = Split-Path -Parent $MyInvocation.MyCommand.Path
$build = Join-Path $root 'build'
$web = Join-Path $build 'web'
$venv = Join-Path $build 'venv'
$py = Join-Path $venv 'Scripts\python.exe'

function Step($text) { Write-Host "`n== $text" -ForegroundColor Cyan }

# 1. The player (Angular) -> build\web
if (-not $SkipPlayer) {
  Step 'Building the player'
  if (-not (Get-Command npm -ErrorAction SilentlyContinue)) { throw 'Node.js is needed to build the player: https://nodejs.org/' }
  $player = Join-Path $root 'player'
  if (-not (Test-Path (Join-Path $player 'node_modules'))) {
    npm --prefix $player ci
    if ($LASTEXITCODE -ne 0) { throw 'npm ci failed' }
  }
  npm --prefix $player run build
  if ($LASTEXITCODE -ne 0) { throw 'Player build failed' }
}
if (-not (Test-Path (Join-Path $web 'index.html'))) { throw "The player isn't built: $web\index.html is missing" }

# 2. Build tools
if (-not (Test-Path $py)) {
  Step "Creating the build environment with $Python"
  & $Python -m venv $venv
  if ($LASTEXITCODE -ne 0) { throw "Could not create $venv" }
}
Step 'Installing the build tools'
& $py -m pip install --disable-pip-version-check -q -r (Join-Path $root 'requirements.txt')
if ($LASTEXITCODE -ne 0) { throw 'pip install failed' }

# 3. The exe
Step 'Building RadioPlayer.exe'
$server = Join-Path $root 'server'
$extract = Join-Path $server 'extract'
$content = Join-Path $root 'content'
$hidden = Get-ChildItem $extract -Filter *.py | ForEach-Object { '--hidden-import'; $_.BaseName }
& $py -m PyInstaller --noconfirm --clean --onefile --console --name RadioPlayer `
  --distpath (Join-Path $root 'dist') --workpath (Join-Path $build 'pyinstaller') --specpath $build `
  --paths $server --paths $extract @hidden `
  --add-data "$web;web" --add-data "$content;content" `
  --add-data "$(Join-Path $root 'LICENSE');." --add-data "$(Join-Path $root 'THIRD_PARTY_NOTICES.md');." `
  --exclude-module tkinter --log-level WARN `
  (Join-Path $server 'main.py')
if ($LASTEXITCODE -ne 0) { throw 'PyInstaller failed' }

$exe = Join-Path $root 'dist\RadioPlayer.exe'
Step ("Done: $exe ({0:N1} MB)" -f ((Get-Item $exe).Length / 1MB))
