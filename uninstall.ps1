# Uninstalls Taskfold (stops daemon, removes Start with Windows entry, Start Menu shortcut, and executable).
# Pass -PurgeData to also delete saved folders, icons, and shortcuts in %LOCALAPPDATA%\Taskfold.
param(
    [switch]$PurgeData
)

$ErrorActionPreference = "Stop"

Write-Host "Stopping running Taskfold instance (if any)..." -ForegroundColor Cyan
Stop-Process -Name taskfold -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 300

# Remove Start with Windows registry entry if present
$runKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Run"
if (Get-ItemProperty -Path $runKey -Name "Taskfold" -ErrorAction SilentlyContinue) {
    Remove-ItemProperty -Path $runKey -Name "Taskfold" -ErrorAction SilentlyContinue
    Write-Host "Removed 'Start with Windows' registry entry." -ForegroundColor Green
}

# Remove Start Menu shortcut if present
$smLnk = Join-Path (Join-Path $env:APPDATA "Microsoft\Windows\Start Menu\Programs") "Taskfold.lnk"
if (Test-Path $smLnk) {
    Remove-Item $smLnk -Force
    Write-Host "Removed Start Menu shortcut: $smLnk" -ForegroundColor Green
}

$installDir = Join-Path $env:LOCALAPPDATA "Taskfold"
$exePath = Join-Path $installDir "taskfold.exe"

if ($PurgeData) {
    if (Test-Path $installDir) {
        Remove-Item $installDir -Recurse -Force
        Write-Host "Removed Taskfold directory and all saved data: $installDir" -ForegroundColor Green
    }
} else {
    if (Test-Path $exePath) {
        Remove-Item $exePath -Force
        Write-Host "Removed executable: $exePath" -ForegroundColor Green
    }
    if (Test-Path $installDir) {
        Write-Host "Saved config/data kept in $installDir (run '.\uninstall.ps1 -PurgeData' to remove it too)." -ForegroundColor Yellow
    }
}

Write-Host "Taskfold uninstalled." -ForegroundColor Green
