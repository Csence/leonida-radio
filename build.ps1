# Builds dist\RadioPlayer.exe: one file with the player, the server and the two Rust parts, the extraction
# (radio_extract.exe) and the runtime audio layer (radio_runtime.dll). People who use the exe need nothing
# else installed.
# Building it needs Node.js, Python 3.12+ and Rust (cargo, https://rustup.rs/).
#
#   powershell -ExecutionPolicy Bypass -File build.ps1 [-Python python] [-SkipPlayer]
#
#   -Python      the Python to build with (default: python on PATH)
#   -SkipPlayer  reuse build\web instead of rebuilding the Angular player
#
# The build tool (PyInstaller) goes into build\venv, which only the build uses.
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

# 2. The Rust parts -> runtime\target\release\radio_runtime.dll and radio_extract.exe
Step 'Building the extraction and the runtime audio layer'
if (-not (Get-Command cargo -ErrorAction SilentlyContinue)) { throw 'Rust is needed to build the extraction: https://rustup.rs/' }
$runtime = Join-Path $root 'runtime'
cargo build --release --manifest-path (Join-Path $runtime 'Cargo.toml')
if ($LASTEXITCODE -ne 0) { throw 'cargo build failed' }
$dll = Join-Path $runtime 'target\release\radio_runtime.dll'
if (-not (Test-Path $dll)) { throw "The runtime audio layer wasn't built: $dll is missing" }
$extractor = Join-Path $runtime 'target\release\radio_extract.exe'
if (-not (Test-Path $extractor)) { throw "The extraction wasn't built: $extractor is missing" }

# 3. Build tools
if (-not (Test-Path $py)) {
  Step "Creating the build environment with $Python"
  & $Python -m venv $venv
  if ($LASTEXITCODE -ne 0) { throw "Could not create $venv" }
}
Step 'Installing the build tools'
& $py -m pip install --disable-pip-version-check -q -r (Join-Path $root 'requirements.txt')
if ($LASTEXITCODE -ne 0) { throw 'pip install failed' }

# 4. The exe
Step 'Building RadioPlayer.exe'
$server = Join-Path $root 'server'
$content = Join-Path $root 'content'
& $py -m PyInstaller --noconfirm --clean --onefile --console --name RadioPlayer `
  --distpath (Join-Path $root 'dist') --workpath (Join-Path $build 'pyinstaller') --specpath $build `
  --paths $server `
  --add-data "$web;web" --add-data "$content;content" `
  --add-binary "$dll;." --add-binary "$extractor;." `
  --add-data "$(Join-Path $root 'LICENSE');." --add-data "$(Join-Path $root 'THIRD_PARTY_NOTICES.md');." `
  --exclude-module tkinter --log-level WARN `
  (Join-Path $server 'main.py')
if ($LASTEXITCODE -ne 0) { throw 'PyInstaller failed' }

$exe = Join-Path $root 'dist\RadioPlayer.exe'
Step ("Done: $exe ({0:N1} MB)" -f ((Get-Item $exe).Length / 1MB))
