param(
    [string]$Installer = ""
)

$ErrorActionPreference = "Stop"
if (-not $Installer) {
    $newest = Get-ChildItem "target\release\bundle\nsis\*-setup.exe" | Sort-Object LastWriteTime | Select-Object -Last 1
    if (-not $newest) { throw "No installer found under target\release\bundle\nsis." }
    $Installer = $newest.FullName
}
$installerPath = (Resolve-Path -LiteralPath $Installer).Path
function Get-App { Get-Process -Name "inputinsync" -ErrorAction SilentlyContinue }
function Wait-AppExit { Get-App | Wait-Process -Timeout 10 -ErrorAction SilentlyContinue }

# Stop a running app first, so that its files can be replaced.
if (Get-App) {
    Get-App | Stop-Process -Force -ErrorAction SilentlyContinue
    Wait-AppExit
    if (Get-App) {
        # It runs as administrator, which takes elevation to stop.
        Start-Process -FilePath "taskkill.exe" -ArgumentList "/F", "/IM", "inputinsync.exe" -Verb RunAs -Wait
        Wait-AppExit
    }
    if (Get-App) { throw "InputInSync is still running. Quit it and run this again." }
}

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
