# Installed-app smoke test for the Windows NSIS installer (CI and manual use).
# Installs silently per user, checks the FFmpeg sidecars sit next to the app,
# launches it, checks it stays up and creates its database and log without a
# panic or keychain failure, then stops it and uninstalls silently.
param(
    [Parameter(Mandatory = $true)][string]$Installer,
    [int]$WaitSeconds = 15
)
$ErrorActionPreference = 'Stop'

function Fail([string]$Message) {
    Write-Error "SMOKE FAIL: $Message"
    exit 1
}

$appData = Join-Path $env:APPDATA 'app.fanout.desktop'
if (Test-Path $appData) { Remove-Item -Recurse -Force $appData }

Write-Host "Installing $Installer"
$setup = Start-Process -FilePath $Installer -ArgumentList '/S' -Wait -PassThru
if ($setup.ExitCode -ne 0) { Fail "installer exited with $($setup.ExitCode)" }

$candidates = @(
    (Join-Path $env:LOCALAPPDATA 'Fanout'),
    (Join-Path $env:LOCALAPPDATA 'Programs\Fanout')
)
$installDir = $candidates | Where-Object { Test-Path (Join-Path $_ 'uninstall.exe') } | Select-Object -First 1
if (-not $installDir) { Fail "no install folder with uninstall.exe in: $($candidates -join ', ')" }
Write-Host "Installed to $installDir"
Get-ChildItem $installDir | Format-Table Name, Length | Out-String | Write-Host

foreach ($tool in 'ffmpeg.exe', 'ffprobe.exe') {
    if (-not (Test-Path (Join-Path $installDir $tool))) { Fail "$tool is not next to the app" }
}
$exe = Get-ChildItem $installDir -Filter '*.exe' |
    Where-Object { $_.Name -notin @('uninstall.exe', 'ffmpeg.exe', 'ffprobe.exe') } |
    Select-Object -First 1
if (-not $exe) { Fail 'no app executable found' }

$version = & (Join-Path $installDir 'ffprobe.exe') -hide_banner -version | Select-Object -First 1
Write-Host "Bundled: $version"

Write-Host "Launching $($exe.FullName)"
$app = Start-Process -FilePath $exe.FullName -PassThru
Start-Sleep -Seconds $WaitSeconds
if ($app.HasExited) { Fail "app exited early with code $($app.ExitCode)" }

$db = Join-Path $appData 'fanout.db'
if (-not (Test-Path $db)) { Fail "no database at $db" }
$logs = @(Get-ChildItem (Join-Path $appData 'logs') -Filter 'fanout.log*' -ErrorAction SilentlyContinue)
if ($logs.Count -eq 0) { Fail 'no fanout.log written' }
$logText = ($logs | Get-Content -Raw) -join "`n"
if ($logText -match 'panicked') { Fail 'log contains a panic' }
if ($logText -match 'keychain unavailable') { Fail 'Windows Credential Manager was not available to the app' }
Write-Host 'App is running; database and log present; no panic; keychain available.'

Stop-Process -Id $app.Id -Force
Start-Sleep -Seconds 2

$uninstaller = Join-Path $installDir 'uninstall.exe'
Start-Process -FilePath $uninstaller -ArgumentList '/S' -Wait | Out-Null
for ($i = 0; $i -lt 30 -and (Test-Path $exe.FullName); $i++) { Start-Sleep -Seconds 1 }
if (Test-Path $exe.FullName) { Fail 'uninstall left the app executable behind' }

Write-Host 'SMOKE PASS'
