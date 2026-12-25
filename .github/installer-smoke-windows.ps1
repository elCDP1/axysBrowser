# Native Windows installer smoke test for axysBrowser 1.3.1.
#
# Runs on a disposable runner (or a clean local test account): the installer
# writes to HKCU and creates shortcuts, so it must not be pointed at a real
# user profile with an existing axysBrowser installation. It uses a temporary
# directory and isolated XDG profile directories, always checks UserChoice is
# untouched, and uninstalls at the end while verifying user data survives.
#
# Usage:
#   pwsh -NoProfile -File .github/installer-smoke-windows.ps1 [-Setup FILE] [-KeepTemp]
#
# What it proves:
#   1. setup EXE exists, SHA-256 sidecar matches;
#   2. clean silent per-user install without elevation (install log shows
#      Administrative install mode: No and HKEY_CURRENT_USER root);
#   3. installed payload, README/LICENSE/NOTICE, Start Menu + Desktop shortcuts;
#   4. HKCU registration: RegisteredApplications, Capabilities, URL/File
#      associations, ProgIDs and quoted open commands;
#   5. cold launch loads an HTTP page, a second launch forwards another URL to
#      the running instance (and exits), registered open command works;
#   6. profile files survive an upgrade install and UserChoice does not change;
#   7. uninstall removes only AXYS files, shortcuts and HKCU keys, leaving user
#      profile data and unrelated registry values intact.
# The visual wizard pages and the Windows Settings Default Apps page need the
# manual checklist in docs/windows-installer-wizard-checklist.md; a silent
# install does not prove the wizard UI.

param(
    [string]$Setup = '',
    [switch]$KeepTemp
)

$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest

$root = Split-Path -Parent $PSScriptRoot
$version = ((Select-String -Path (Join-Path $root 'Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"').Matches[0].Groups[1].Value)
if (-not $Setup) {
    $Setup = Join-Path $root "target\dist\axysbrowser-$version-x86_64-windows-setup.exe"
}
if (-not (Test-Path $Setup)) {
    throw "Setup EXE not found: $Setup (run .github/package-windows.sh first)"
}
$Setup = (Resolve-Path $Setup).Path

$shaSidecar = "$Setup.sha256"
if (Test-Path $shaSidecar) {
    $line = (Get-Content $shaSidecar -TotalCount 1).Trim()
    $expected = ($line -split '\s+')[0].ToLowerInvariant()
    $actual = (Get-FileHash -Algorithm SHA256 -Path $Setup).Hash.ToLowerInvariant()
    if ($expected -ne $actual) {
        throw "Setup EXE SHA-256 mismatch: sidecar $expected, file $actual"
    }
    Write-Output "SHA-256 OK: $actual"
} else {
    throw "Missing SHA-256 sidecar: $shaSidecar"
}

# Refuse to touch a machine that already has axysBrowser registered: a clean
# install test cannot be meaningful if prior keys exist.
$existingPaths = @(
    'HKCU:\Software\axysBrowser',
    'HKCU:\Software\Classes\axysBrowserURL',
    'HKCU:\Software\Classes\axysBrowserHTML'
)
foreach ($p in $existingPaths) {
    if (Test-Path $p) {
        throw "Preexisting $p found; run the installer smoke only on a clean disposable user/runner"
    }
}
$ra = Get-ItemProperty -Path 'HKCU:\Software\RegisteredApplications' -ErrorAction SilentlyContinue
if ($null -ne $ra -and $ra.PSObject.Properties.Name -contains 'axysBrowser') {
    throw 'Preexisting HKCU:\Software\RegisteredApplications\axysBrowser found; use a clean disposable user/runner'
}

foreach ($tool in @('python')) {
    if (-not (Get-Command $tool -ErrorAction SilentlyContinue)) {
        throw "$tool is required for the local HTTP server used by this smoke test"
    }
}

function Get-UserChoice([string]$kind) {
    $path = if ($kind -like '.*') {
        "HKCU:\Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\$kind\UserChoice"
    } else {
        "HKCU:\Software\Microsoft\Windows\Shell\Associations\UrlAssociations\$kind\UserChoice"
    }
    $item = Get-ItemProperty -Path $path -ErrorAction SilentlyContinue
    if ($null -eq $item) { return '' }
    return [string]$item.ProgId
}

function Get-RegValue([string]$path, [string]$name) {
    $item = Get-ItemProperty -Path $path -ErrorAction SilentlyContinue
    if ($null -eq $item) { return $null }
    if ($name -eq '') {
        return [string]$item.'(default)'
    }
    if ($item.PSObject.Properties.Name -notcontains $name) { return $null }
    return [string]$item.$name
}

function Assert-RegValue([string]$path, [string]$name, [string]$expected) {
    $actual = Get-RegValue $path $name
    if ($actual -ne $expected) {
        throw "Registry mismatch at $path [$name]: expected '$expected', got '$actual'"
    }
}

function Assert-PathExists([string]$path) {
    if (-not (Test-Path -LiteralPath $path)) {
        throw "Expected path missing: $path"
    }
}

function Assert-PathMissing([string]$path) {
    if (Test-Path -LiteralPath $path) {
        throw "Expected path to be removed: $path"
    }
}

function Stop-ProcTree([int]$ProcessId) {
    if ($ProcessId -le 0) { return }
    $proc = Get-Process -Id $ProcessId -ErrorAction SilentlyContinue
    if ($null -eq $proc) { return }
    try { & taskkill.exe /PID $ProcessId /T /F *> $null } catch {}
    Start-Sleep -Milliseconds 500
}

function Wait-LogLine([string]$logPath, [string]$pattern, [int]$timeoutSeconds) {
    $deadline = (Get-Date).AddSeconds($timeoutSeconds)
    while ((Get-Date) -lt $deadline) {
        if ((Test-Path $logPath) -and (Select-String -Path $logPath -Pattern $pattern -Quiet -ErrorAction SilentlyContinue)) {
            return $true
        }
        Start-Sleep -Milliseconds 250
    }
    return $false
}

function Get-AppProcesses([string]$exePath) {
    $full = [System.IO.Path]::GetFullPath($exePath)
    return @(Get-Process -Name 'axysbrowser' -ErrorAction SilentlyContinue | Where-Object {
        try { $_.Path -and ([System.IO.Path]::GetFullPath($_.Path) -ieq $full) } catch { $false }
    })
}

$tempRoot = Join-Path $env:TEMP ("axys installer smoke " + [guid]::NewGuid().ToString('N'))
$appDir = Join-Path $tempRoot 'app'
$webDir = Join-Path $tempRoot 'web'
$profileRoot = Join-Path $tempRoot 'profile'
$configXdg = Join-Path $profileRoot 'config'
$dataXdg = Join-Path $profileRoot 'data'
$cacheXdg = Join-Path $profileRoot 'cache'
$stateXdg = Join-Path $profileRoot 'state'
$serverScript = Join-Path $root '.github\smoke-server.py'
$serverLog = Join-Path $tempRoot 'server.log'
$serverPort = Join-Path $tempRoot 'server.port'
$serverProc = $null
$browserProc = $null
$uninstalled = $false
$cleanup = $true

try {
    New-Item -ItemType Directory -Force -Path $tempRoot, $webDir, $configXdg, $dataXdg, $cacheXdg, $stateXdg | Out-Null

    $userChoiceBefore = @{
        http = Get-UserChoice 'http'
        https = Get-UserChoice 'https'
        '.html' = Get-UserChoice '.html'
    }
    Write-Output "UserChoice before: $($userChoiceBefore | Out-String -Width 200)".Trim()

    # Start a local HTTP server once; every phase reuses it.
    $serverProc = Start-Process -FilePath 'python' -ArgumentList @("`"$serverScript`"", "`"$webDir`"", "`"$serverPort`"") `
        -PassThru -WindowStyle Hidden -RedirectStandardError $serverLog -RedirectStandardOutput (Join-Path $tempRoot 'server.out')
    $port = ''
    $deadline = (Get-Date).AddSeconds(15)
    while ((Get-Date) -lt $deadline) {
        if (Test-Path $serverPort) {
            $port = (Get-Content $serverPort -Raw).Trim()
            if ($port) { break }
        }
        Start-Sleep -Milliseconds 100
    }
    if (-not $port) { throw 'Local smoke HTTP server failed to publish its port' }
    $base = "http://127.0.0.1:$port"

    foreach ($name in @('cold', 'hot', 'http', 'https')) {
        $html = "<!doctype html><meta charset=`"utf-8`"><title>axys $name</title><p>axys installer smoke $name</p><script>fetch(`"/__${name}_loaded`").catch(() => {});</script>"
        Set-Content -Path (Join-Path $webDir "$name.html") -Value $html -Encoding ASCII
    }

    # TASKS includes both shortcuts so their paths and uninstall cleanup are
    # exercised; the Start Menu folder is the default wizard group.
    $tasks = 'startmenuicon,desktopicon'
    $installLog = Join-Path $tempRoot 'install.log'
    Write-Output "Installing axysBrowser $version into $appDir"
    $install = Start-Process -FilePath $Setup -PassThru -Wait -ArgumentList @(
        '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/SP-',
        "/DIR=`"$appDir`"", "/TASKS=$tasks", "/LOG=`"$installLog`""
    )
    if ($install.ExitCode -ne 0) { throw "Installer exited with code $($install.ExitCode); see $installLog" }

    $logText = Get-Content $installLog -Raw
    if ($logText -notmatch '(?m)^.*Administrative install mode: No\s*$') {
        throw 'Install log does not show Administrative install mode: No (no UAC/elevation expected)'
    }
    if ($logText -notmatch '(?m)^.*Install mode root key: HKEY_CURRENT_USER\s*$') {
        throw 'Install log does not show HKEY_CURRENT_USER as the install mode root key'
    }
    if ($logText -match 'HKEY_LOCAL_MACHINE') {
        throw 'Install log mentions HKEY_LOCAL_MACHINE; installer must write only HKCU'
    }

    $required = @(
        'axysbrowser.exe', 'gdbus.exe', 'libEGL.dll', 'libGLESv2.dll',
        'lib\gdk-pixbuf-2.0\2.10.0\loaders\pixbufloader_svg.dll',
        'share\glib-2.0\schemas\gschemas.compiled',
        'share\icons\Adwaita\index.theme',
        'README.md', 'README.txt', 'LICENSE', 'NOTICE', 'run-axysbrowser.bat'
    )
    foreach ($rel in $required) { Assert-PathExists (Join-Path $appDir $rel) }

    $startMenuDir = Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs'
    $startMenuShortcut = Join-Path $startMenuDir 'axysBrowser.lnk'
    $desktopShortcut = Join-Path ([Environment]::GetFolderPath('Desktop')) 'axysBrowser.lnk'
    Assert-PathExists $startMenuShortcut
    Assert-PathExists $desktopShortcut

    # Shortcut targets must point at the installed executable.
    $wshell = New-Object -ComObject WScript.Shell
    foreach ($shortcut in @($startMenuShortcut, $desktopShortcut)) {
        $lnk = $wshell.CreateShortcut($shortcut)
        $target = [System.IO.Path]::GetFullPath($lnk.TargetPath)
        $expectedExe = [System.IO.Path]::GetFullPath((Join-Path $appDir 'axysbrowser.exe'))
        if ($target -ine $expectedExe) {
            throw "Shortcut $shortcut targets $target, expected $expectedExe"
        }
    }

    Assert-RegValue 'HKCU:\Software\RegisteredApplications' 'axysBrowser' 'Software\axysBrowser\Capabilities'
    Assert-RegValue 'HKCU:\Software\axysBrowser' 'InstallDir' $appDir
    Assert-RegValue 'HKCU:\Software\axysBrowser' 'Version' $version
    Assert-RegValue 'HKCU:\Software\axysBrowser\Capabilities' 'ApplicationName' 'axysBrowser'
    $desc = Get-RegValue 'HKCU:\Software\axysBrowser\Capabilities' 'ApplicationDescription'
    if ([string]::IsNullOrWhiteSpace($desc)) { throw 'Capabilities ApplicationDescription is empty' }
    Assert-RegValue 'HKCU:\Software\axysBrowser\Capabilities' 'ApplicationIcon' "$appDir\axysbrowser.exe,0"
    Assert-RegValue 'HKCU:\Software\axysBrowser\Capabilities\URLAssociations' 'http' 'axysBrowserURL'
    Assert-RegValue 'HKCU:\Software\axysBrowser\Capabilities\URLAssociations' 'https' 'axysBrowserURL'
    foreach ($ext in @('.htm', '.html', '.xhtml', '.xht')) {
        Assert-RegValue 'HKCU:\Software\axysBrowser\Capabilities\FileAssociations' $ext 'axysBrowserHTML'
    }

    $command = "`"$appDir\axysbrowser.exe`" `"%1`""
    Assert-RegValue 'HKCU:\Software\Classes\axysBrowserURL' '' 'axysBrowser URL'
    Assert-RegValue 'HKCU:\Software\Classes\axysBrowserURL' 'URL Protocol' ''
    Assert-RegValue 'HKCU:\Software\Classes\axysBrowserURL\DefaultIcon' '' "$appDir\axysbrowser.exe,0"
    Assert-RegValue 'HKCU:\Software\Classes\axysBrowserURL\shell\open\command' '' $command
    Assert-RegValue 'HKCU:\Software\Classes\axysBrowserHTML' '' 'axysBrowser HTML Document'
    Assert-RegValue 'HKCU:\Software\Classes\axysBrowserHTML\DefaultIcon' '' "$appDir\axysbrowser.exe,0"
    Assert-RegValue 'HKCU:\Software\Classes\axysBrowserHTML\shell\open\command' '' $command
    Write-Output 'Install payload, shortcuts and HKCU browser registration OK'

    # Prepare isolated profile data that must survive upgrade and uninstall.
    $profileConfigDir = Join-Path $configXdg 'axysbrowser'
    $profileDataDir = Join-Path $dataXdg 'axysbrowser'
    $profileCacheDir = Join-Path $cacheXdg 'axysbrowser'
    foreach ($d in @($profileConfigDir, $profileDataDir, $profileCacheDir)) {
        New-Item -ItemType Directory -Force -Path $d | Out-Null
    }
    # Markers represent existing user profile files (settings, bookmarks and
    # website data) plus the real history file written by the browser below.
    $markers = @(
        (Join-Path $profileConfigDir 'settings.toml.keep'),
        (Join-Path $profileConfigDir 'bookmarks.toml.keep'),
        (Join-Path $profileDataDir 'webdata.keep'),
        (Join-Path $profileCacheDir 'cache.keep')
    )
    foreach ($m in $markers) { Set-Content -Path $m -Value 'keep' -Encoding ASCII }

    # Environment for the browser process: same layout the launcher exposes.
    $env:PATH = "$appDir;$env:PATH"
    $env:GDK_PIXBUF_MODULEDIR = Join-Path $appDir 'lib\gdk-pixbuf-2.0\2.10.0\loaders'
    $env:XDG_CONFIG_HOME = $configXdg
    $env:XDG_DATA_HOME = $dataXdg
    $env:XDG_CACHE_HOME = $cacheXdg
    $env:XDG_STATE_HOME = $stateXdg
    $env:WEBKIT_DISABLE_SANDBOX_THIS_IS_DANGEROUS = '1'

    # Cold launch through the installed executable.
    $browserExe = Join-Path $appDir 'axysbrowser.exe'
    $browserProc = Start-Process -FilePath $browserExe -ArgumentList @("$base/cold.html") -PassThru -WorkingDirectory $appDir
    if (-not (Wait-LogLine $serverLog '__cold_loaded' 90)) {
        throw "Cold launch did not load $base/cold.html (server log: $(Get-Content $serverLog -Raw -ErrorAction SilentlyContinue))"
    }
    Write-Output 'Cold URL launch loaded the page'

    # Second launch must forward its URL to the running instance and exit.
    $second = Start-Process -FilePath $browserExe -ArgumentList @("$base/hot.html") -PassThru -WorkingDirectory $appDir
    if (-not (Wait-LogLine $serverLog '__hot_loaded' 60)) {
        throw 'Second launch did not forward its URL to the running instance'
    }
    $second.WaitForExit(15000) | Out-Null
    if (-not $second.HasExited) {
        Stop-ProcTree $second.Id
        throw 'Second launch stayed alive instead of forwarding to the running instance'
    }
    $running = @(Get-AppProcesses $browserExe)
    if ($running.Count -ne 1) {
        throw "Expected exactly one running axysbrowser instance after URL forwarding, found $($running.Count)"
    }
    Write-Output 'Warm URL forwarding kept one running instance'

    # The registered shell open command (with quoted path containing spaces)
    # must also deliver a URL to the installed browser.
    $progIdCmd = Get-RegValue 'HKCU:\Software\Classes\axysBrowserURL\shell\open\command' ''
    $quotedUrl = "`"$base/http.html`""
    $cmdLine = $progIdCmd.Replace('%1', $quotedUrl)
    $cmd = Start-Process -FilePath $env:ComSpec -ArgumentList @('/d', '/s', '/c', "`"$cmdLine`"") -PassThru -Wait -WindowStyle Hidden
    if ($cmd.ExitCode -ne 0) { throw "Registered open command failed with code $($cmd.ExitCode)" }
    if (-not (Wait-LogLine $serverLog '__http_loaded' 60)) {
        throw 'Registered open command did not load its HTTP URL'
    }
    Write-Output 'Registered HTTP open command delivered its URL'

    # Close the running instance gracefully so history/settings can flush.
    $running = @(Get-AppProcesses $browserExe)
    foreach ($p in $running) {
        try { [void]$p.CloseMainWindow() } catch {}
    }
    $deadline = (Get-Date).AddSeconds(10)
    while ((Get-Date) -lt $deadline) {
        if (@(Get-AppProcesses $browserExe).Count -eq 0) { break }
        Start-Sleep -Milliseconds 250
    }
    foreach ($p in @(Get-AppProcesses $browserExe)) { Stop-ProcTree $p.Id }
    Start-Sleep -Milliseconds 500
    # History is written on a normal exit.
    Assert-PathExists (Join-Path $profileConfigDir 'history.toml')
    Write-Output 'Profile files written in the isolated XDG profile'

    # Upgrade install over the existing installation.
    Write-Output 'Running upgrade install'
    $upgradeLog = Join-Path $tempRoot 'upgrade.log'
    $upgrade = Start-Process -FilePath $Setup -PassThru -Wait -ArgumentList @(
        '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/SP-',
        "/DIR=`"$appDir`"", "/TASKS=$tasks", "/LOG=`"$upgradeLog`""
    )
    if ($upgrade.ExitCode -ne 0) { throw "Upgrade installer exited with code $($upgrade.ExitCode); see $upgradeLog" }
    Assert-PathExists (Join-Path $appDir 'axysbrowser.exe')
    Assert-RegValue 'HKCU:\Software\RegisteredApplications' 'axysBrowser' 'Software\axysBrowser\Capabilities'
    foreach ($m in $markers) { Assert-PathExists $m }
    Assert-PathExists (Join-Path $profileConfigDir 'history.toml')
    $userChoiceAfterUpgrade = @{
        http = Get-UserChoice 'http'
        https = Get-UserChoice 'https'
        '.html' = Get-UserChoice '.html'
    }
    foreach ($k in $userChoiceBefore.Keys) {
        if ($userChoiceAfterUpgrade[$k] -ne $userChoiceBefore[$k]) {
            throw "UserChoice for $k changed during upgrade: '$($userChoiceBefore[$k])' -> '$($userChoiceAfterUpgrade[$k])'"
        }
    }
    Write-Output 'Upgrade preserved user data and did not change UserChoice'

    # Uninstall and verify only AXYS files/keys were removed.
    $unins = Join-Path $appDir 'unins000.exe'
    Assert-PathExists $unins
    $uninstall = Start-Process -FilePath $unins -PassThru -Wait -ArgumentList @('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART')
    if ($uninstall.ExitCode -ne 0) { throw "Uninstaller exited with code $($uninstall.ExitCode)" }
    $uninstalled = $true
    # Inno's uninstaller can leave the now-empty install directory briefly
    # (or when another handle closes); wait for the payload to disappear.
    $deadline = (Get-Date).AddSeconds(15)
    while ((Get-Date) -lt $deadline) {
        if (-not (Test-Path -LiteralPath $appDir)) { break }
        $left = @(Get-ChildItem -LiteralPath $appDir -Force -ErrorAction SilentlyContinue)
        if ($left.Count -eq 0) { break }
        Start-Sleep -Milliseconds 250
    }
    if (Test-Path -LiteralPath $appDir) {
        $left = @(Get-ChildItem -LiteralPath $appDir -Force -ErrorAction SilentlyContinue)
        if ($left.Count -eq 0) {
            Remove-Item -LiteralPath $appDir -Force
        } else {
            throw "Installed files remain after uninstall: $($left.FullName -join ', ')"
        }
    }
    Assert-PathMissing $appDir
    Assert-PathMissing $startMenuShortcut
    Assert-PathMissing $desktopShortcut
    foreach ($p in $existingPaths) { Assert-PathMissing $p }
    $raAfter = Get-ItemProperty -Path 'HKCU:\Software\RegisteredApplications' -ErrorAction SilentlyContinue
    if ($null -ne $raAfter -and $raAfter.PSObject.Properties.Name -contains 'axysBrowser') {
        throw 'RegisteredApplications axysBrowser was not removed by uninstall'
    }
    foreach ($m in $markers) { Assert-PathExists $m }
    Assert-PathExists (Join-Path $profileConfigDir 'history.toml')
    $userChoiceAfterUninstall = @{
        http = Get-UserChoice 'http'
        https = Get-UserChoice 'https'
        '.html' = Get-UserChoice '.html'
    }
    foreach ($k in $userChoiceBefore.Keys) {
        if ($userChoiceAfterUninstall[$k] -ne $userChoiceBefore[$k]) {
            throw "UserChoice for $k changed during uninstall: '$($userChoiceBefore[$k])' -> '$($userChoiceAfterUninstall[$k])'"
        }
    }
    Write-Output 'Uninstall removed only AXYS files, shortcuts and HKCU registration; profile data survived'
    Write-Output 'INSTALLER SMOKE OK'
}
catch {
    $cleanup = $false
    Write-Error "INSTALLER SMOKE FAILED: $($_.Exception.Message)" -ErrorAction Continue
    Write-Output "TEMP=$tempRoot"
    if (Test-Path (Join-Path $tempRoot 'install.log')) {
        Write-Output '--- install.log tail ---'
        Get-Content (Join-Path $tempRoot 'install.log') -Tail 20
    }
    if (Test-Path $serverLog) {
        Write-Output '--- server.log tail ---'
        Get-Content $serverLog -Tail 20
    }
    exit 1
}
finally {
    foreach ($p in @(Get-Process -Name 'axysbrowser' -ErrorAction SilentlyContinue)) {
        try {
            if ($p.Path -and ([System.IO.Path]::GetFullPath($p.Path).StartsWith([System.IO.Path]::GetFullPath($tempRoot), [System.StringComparison]::OrdinalIgnoreCase))) {
                Stop-ProcTree $p.Id
            }
        } catch {}
    }
    if ($serverProc -and -not $serverProc.HasExited) { Stop-ProcTree $serverProc.Id }
    if ($cleanup -and -not $KeepTemp) {
        Remove-Item -Recurse -Force -Path $tempRoot -ErrorAction SilentlyContinue
    } else {
        Write-Output "Kept temp directory: $tempRoot"
    }
}
