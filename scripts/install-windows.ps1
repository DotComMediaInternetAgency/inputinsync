param(
    [string]$Installer = ""
)

$ErrorActionPreference = "Stop"
$processes = Get-Process -Name "inputinsync" -ErrorAction SilentlyContinue
if ($processes) {
    $processes | Stop-Process -Force
    foreach ($process in $processes) {
        Wait-Process -Id $process.Id -Timeout 10 -ErrorAction SilentlyContinue
    }
}

if (-not $Installer) {
    $newest = Get-ChildItem "target\release\bundle\nsis\*-setup.exe" | Sort-Object LastWriteTime | Select-Object -Last 1
    if (-not $newest) { throw "No installer found under target\release\bundle\nsis." }
    $Installer = $newest.FullName
}
$installerPath = (Resolve-Path -LiteralPath $Installer).Path
$oldUninstaller = Join-Path $env:LOCALAPPDATA "InputInSync\uninstall.exe"
if (Test-Path -LiteralPath $oldUninstaller) {
    $uninstall = Start-Process -FilePath $oldUninstaller -ArgumentList "/S" -Wait -PassThru
    if ($uninstall.ExitCode -ne 0) {
        throw "Existing per-user InputInSync uninstall failed with exit code $($uninstall.ExitCode)."
    }
}

$install = Start-Process -FilePath $installerPath -ArgumentList "/S" -Wait -PassThru
if ($install.ExitCode -ne 0) {
    throw "InputInSync installer failed with exit code $($install.ExitCode)."
}

$installedExe = Join-Path $env:ProgramFiles "InputInSync\inputinsync.exe"
if (-not (Test-Path -LiteralPath $installedExe)) {
    throw "InputInSync was not found at $installedExe after installation."
}
Start-Process -FilePath $installedExe
