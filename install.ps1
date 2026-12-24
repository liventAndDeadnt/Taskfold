# Builds Taskfold in release mode and installs it to %LOCALAPPDATA%\Taskfold with a Start Menu shortcut.
$ErrorActionPreference = "Stop"

Write-Host "Building Taskfold (release)..." -ForegroundColor Cyan
cargo build --release
if ($LASTEXITCODE -ne 0) { exit $LASTEXITCODE }

Write-Host "Stopping running Taskfold instance (if any)..." -ForegroundColor Cyan
Stop-Process -Name taskfold -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 300

$installDir = Join-Path $env:LOCALAPPDATA "Taskfold"
New-Item -ItemType Directory -Force -Path $installDir | Out-Null
$dst = Join-Path $installDir "taskfold.exe"
Copy-Item "target\release\taskfold.exe" $dst -Force

$smDir = Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs"
$lnkPath = Join-Path $smDir "Taskfold.lnk"
$ws = New-Object -ComObject WScript.Shell
$sc = $ws.CreateShortcut($lnkPath)
$sc.TargetPath = $dst
$sc.WorkingDirectory = $installDir
$sc.IconLocation = "$dst,0"
$sc.Description = "Taskfold - Native Windows 11 taskbar app folder launcher"
$sc.Save()

Write-Host "Installed to $dst and updated Start Menu shortcut." -ForegroundColor Green
Start-Process -FilePath $dst -ArgumentList "--daemon"
Write-Host "Taskfold daemon started in System Tray." -ForegroundColor Green
