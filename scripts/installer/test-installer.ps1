# Tests the Windows installer for real, in the current user's profile:
#
#     .\scripts\installer\test-installer.ps1 -Project some.void [-Clip some.mp4] [-OutDir dist]
#
# Needs the output of package-windows.ps1 -Installer (the setup program and the
# staging folder next to it). It installs into a throwaway folder, plays a
# clip, opens a project through the shell's open verb, upgrades, tries to
# downgrade, and uninstalls with and without the data option. It refuses to
# start when Void Editor is installed, so it never replaces a real install.
#
# The editor's settings, caches and models are redirected (VOID_*_DIR), so the
# real ones are never read or written; a snapshot of them, of the HKCU keys
# an installer could touch and of the Start menu and desktop, taken before and
# after, shows that nothing is left behind. Everything else is under -WorkDir,
# which is deleted at the end (the logs stay in <WorkDir>-logs).
#
# test-update.ps1 tests "Update now" further (failures, the editor opened again
# meanwhile); it needs no build and may run next to an installed Void Editor.
#
# Run it from an ordinary terminal. From inside a packaged (MSIX) program,
# Windows gives HKCU and AppData writes a private copy.

[CmdletBinding()]
param(
    [Parameter(Mandatory)][string]$Project,
    [string]$Clip,
    [string]$OutDir = 'dist',
    [string]$WorkDir = 'C:\vt\void-installer-test'
)
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
$repo = Split-Path -Parent (Split-Path -Parent $PSScriptRoot)
$version = (Select-String -Path (Join-Path $repo 'Cargo.toml') -Pattern '^version\s*=\s*"([^"]+)"' |
    Select-Object -First 1).Matches[0].Groups[1].Value
$name = "void-editor-$version-windows-x64"
if (-not [IO.Path]::IsPathRooted($OutDir)) { $OutDir = Join-Path $repo $OutDir }
$stage = Join-Path $OutDir $name
$setup = Join-Path $OutDir "$name-setup.exe"
$Project = (Resolve-Path $Project).Path
if ($Clip) { $Clip = (Resolve-Path $Clip).Path }
foreach ($p in $stage, $setup) { if (-not (Test-Path $p)) { throw "$p is missing: run package-windows.ps1 -Installer" } }

$guid = (Select-String -Path (Join-Path $PSScriptRoot 'void-editor.iss') -Pattern '#define AppGuid "([^"]+)"').Matches[0].Groups[1].Value
$uninstallKey = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{$guid}_is1"
$classes = 'HKCU:\Software\Classes'
$startLnk = Join-Path ([Environment]::GetFolderPath('Programs')) 'Void Editor.lnk'
$deskLnk = Join-Path ([Environment]::GetFolderPath('DesktopDirectory')) 'Void Editor.lnk'
foreach ($p in $uninstallKey, "$classes\.void", "$classes\VoidEditor.Project", $startLnk, $deskLnk) {
    if (Test-Path -LiteralPath $p) { throw "$p exists: Void Editor looks installed, not testing over it" }
}
$logs = "$WorkDir-logs"
foreach ($d in $WorkDir, $logs) { if (Test-Path $d) { throw "$d exists: remove it first" } }
New-Item -ItemType Directory $WorkDir, $logs | Out-Null

$script:failed = 0
function Check([string]$what, [bool]$ok) {
    $line = '{0}  {1}' -f $(if ($ok) { 'ok  ' } else { 'FAIL' }), $what
    if (-not $ok) { $script:failed++ }
    Write-Host $line
    Add-Content (Join-Path $logs 'results.txt') $line
}

# Every key and value below the HKCU keys an installer could touch, and every
# file in the places it could write, as sorted text lines.
function Get-Snapshot {
    $lines = [System.Collections.Generic.List[string]]::new()
    $walk = {
        param($key)
        $lines.Add("[$($key.Name)]")
        foreach ($v in $key.GetValueNames()) {
            $data = $key.GetValue($v, $null, 'DoNotExpandEnvironmentNames')
            if ($data -is [byte[]]) { $data = [Convert]::ToHexString($data) }
            $lines.Add("[$($key.Name)] $v=$($data -join '|')")
        }
        foreach ($s in $key.GetSubKeyNames()) {
            try { $sub = $key.OpenSubKey($s) } catch { continue }
            if ($sub) { & $walk $sub; $sub.Dispose() }
        }
    }
    foreach ($k in 'Software\Classes', 'Software\RegisteredApplications', 'Software\Microsoft\Windows\CurrentVersion\Uninstall',
        'Software\Microsoft\Windows\CurrentVersion\App Paths', 'Software\Microsoft\Windows\CurrentVersion\Run',
        'Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts', 'Software\Microsoft\Windows\CurrentVersion\ApplicationAssociationToasts',
        'Environment') {
        $key = [Microsoft.Win32.Registry]::CurrentUser.OpenSubKey($k)
        if ($key) { & $walk $key; $key.Dispose() }
    }
    $dirs = @([Environment]::GetFolderPath('StartMenu'), "$env:LOCALAPPDATA\void-editor", "$env:APPDATA\void-editor")
    foreach ($d in $dirs) {
        if (Test-Path $d) { Get-ChildItem $d -Recurse -Force | ForEach-Object { $lines.Add("$($_.FullName)$(if ($_ -is [IO.FileInfo]) { " $($_.Length) $($_.LastWriteTimeUtc.Ticks)" })") } }
    }
    foreach ($d in [Environment]::GetFolderPath('DesktopDirectory'), "$env:LOCALAPPDATA\Programs", $env:LOCALAPPDATA, $env:APPDATA) {
        if (Test-Path $d) { Get-ChildItem $d -Force | ForEach-Object { $lines.Add($_.FullName) } }
    }
    return ($lines | Sort-Object -Unique)
}

$script:step = 0
function Run-Setup([string]$exe, [string]$label, [string[]]$more = @()) {
    $script:step++
    $log = Join-Path $logs ('{0:00}-{1}.log' -f $script:step, $label)
    $p = Start-Process -FilePath $exe -PassThru -Wait -ArgumentList (@('/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', "/LOG=`"$log`"") + $more)
    return $p.ExitCode
}
$app = Join-Path $WorkDir 'Void Editor'
$exe = Join-Path $app 'void-editor.exe'
$uninstaller = Join-Path $app 'unins000.exe'
function Get-Version { (Get-ItemProperty -LiteralPath $uninstallKey).DisplayVersion }
function Test-Gone([string]$when) {
    Check "$when`: the install folder is gone" (-not (Test-Path $app))
    foreach ($p in $uninstallKey, "$classes\.void", "$classes\VoidEditor.Project", "$classes\Applications\void-editor.exe", $startLnk, $deskLnk) {
        Check "$when`: $(Split-Path -Leaf $p) is gone" (-not (Test-Path -LiteralPath $p))
    }
}

$saved = @{}
foreach ($v in 'Path', 'VOID_CONFIG_DIR', 'VOID_DATA_DIR', 'VOID_CACHE_DIR', 'FFMPEG_DIR', 'RUBBERBAND_DIR') { $saved[$v] = [Environment]::GetEnvironmentVariable($v) }
$data = @{ CONFIG = "$WorkDir\roaming\void-editor"; DATA = "$WorkDir\local\void-editor"; CACHE = "$WorkDir\cache\void-editor" }
$editor = $null
try {
    Write-Host 'Taking the first snapshot'
    $before = Get-Snapshot
    $before | Set-Content (Join-Path $logs 'before.txt')

    # The same files as a much newer version, to upgrade to.
    . (Join-Path $PSScriptRoot 'inno-setup.ps1')
    $iscc = Get-InnoSetup (Join-Path $(if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'C:\vt' }) 'tools')
    $newer = '999.0.0-rc.2'
    Write-Host "Building a $newer installer"
    & $iscc /Q "/DAppVersion=$newer" "/DStageDir=$stage" "/DOutputDir=$WorkDir" '/DOutputName=newer' (Join-Path $PSScriptRoot 'void-editor.iss') | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Inno Setup failed' }

    # The version comparison, in a setup program that installs nothing: its
    # exit code is 1 (refused to initialise) when the table below is wrong.
    @"
[Setup]
AppName=t
AppVersion=1
CreateAppDir=no
Uninstallable=no
PrivilegesRequired=lowest
[Code]
#include "$PSScriptRoot\versions.pas"
function Older(A, B: String): Boolean;
begin
  Result := (CompareVersions(A, B) < 0) and (CompareVersions(B, A) > 0);
  if not Result then Log('WRONG: ' + A + ' < ' + B);
end;
function InitializeSetup: Boolean;
begin
  Result := Older('0.1.0', '999.0.0-rc.2') and Older('0.9.0', '0.10.0') and Older('1.0.0-rc', '1.0.0') and
    Older('1.0.0-alpha', '1.0.0-rc') and Older('1.0.0-rc', '1.0.0-rc.1') and Older('1.0.0-rc.9', '1.0.0-rc.10') and
    Older('1.0.0-1', '1.0.0-rc') and Older('1.0.0', '1.0.1-rc.1') and
    (CompareVersions('1.2.3', '1.2.3') = 0) and (CompareVersions('1.2.3+a', '1.2.3+b') = 0) and (CompareVersions('1.0.0-rc.1', '1.0.0-rc.1') = 0);
end;
"@ | Set-Content (Join-Path $WorkDir 'versions.iss')
    & $iscc /Q "/DOutputDir=$WorkDir" "/O$WorkDir" '/Fversions' (Join-Path $WorkDir 'versions.iss')
    if ($LASTEXITCODE -ne 0) { throw 'Inno Setup failed' }
    Check 'version comparison' ((Run-Setup (Join-Path $WorkDir 'versions.exe') 'versions') -eq 0)

    foreach ($k in $data.Keys) {
        New-Item -ItemType Directory -Force $data[$k] | Out-Null
        Set-Item "env:VOID_${k}_DIR" $data[$k]
    }
    # No welcome tour, no update check (no network during the test).
    "onboarding_done = true`nupdate_check = false`nkeymap_choice_stored = true" | Set-Content (Join-Path $data.CONFIG 'settings.toml')
    $env:Path = (($env:Path -split ';') | Where-Object { $_ -and $_ -notmatch 'vcpkg|ffmpeg' -and
            -not (Get-ChildItem $_ -File -ErrorAction SilentlyContinue | Where-Object Name -Match '^(ffmpeg|ffprobe)\.|^(avcodec|rubberband).*\.dll$') }) -join ';'
    $env:FFMPEG_DIR = $null; $env:RUBBERBAND_DIR = $null
    Check 'PATH has no ffmpeg' (-not (Get-Command ffmpeg -ErrorAction SilentlyContinue))

    # --- Install ---------------------------------------------------------------
    # No /TASKS: the default tasks, which include the desktop shortcut.
    Check 'install: exit code 0' ((Run-Setup $setup 'install' @("/DIR=`"$app`"")) -eq 0)
    $want = Get-ChildItem $stage -Recurse -File
    $bad = @($want | Where-Object {
            $to = Join-Path $app $_.FullName.Substring($stage.Length + 1)
            -not (Test-Path $to) -or (Get-FileHash $to).Hash -ne (Get-FileHash $_.FullName).Hash })
    Check "install: all $($want.Count) files of the zip are there, identical" ($bad.Count -eq 0)
    $extra = @(Get-ChildItem $app -Recurse -File | Where-Object { -not (Test-Path (Join-Path $stage $_.FullName.Substring($app.Length + 1))) } | ForEach-Object Name)
    Check "install: the only other files are the uninstaller's ($($extra -join ', '))" (-not ($extra | Where-Object { $_ -notmatch '^unins000\.(exe|dat|msg)$' }))
    foreach ($l in $startLnk, $deskLnk) {
        $target = if (Test-Path $l) { (New-Object -ComObject WScript.Shell).CreateShortcut($l).TargetPath } else { '' }
        Check "install: shortcut $l" ($target -eq $exe)
    }
    $u = Get-ItemProperty -LiteralPath $uninstallKey
    $u | Select-Object DisplayName, DisplayVersion, Publisher, DisplayIcon, InstallLocation, UninstallString, EstimatedSize | Out-String | Set-Content (Join-Path $logs 'apps-and-features.txt')
    Check 'install: Apps & features entry (name, version, publisher, icon)' ($u.DisplayName -eq 'Void Editor' -and $u.DisplayVersion -eq $version -and $u.Publisher -and $u.DisplayIcon -eq $exe)
    Check 'install: .void belongs to VoidEditor.Project' ((Get-Item "$classes\.void").GetValue('') -eq 'VoidEditor.Project')
    Check 'install: open command' ((Get-Item "$classes\VoidEditor.Project\shell\open\command").GetValue('') -eq "`"$exe`" `"%1`"")
    Check 'install: Open with entry' ((Get-Item "$classes\.void\OpenWithProgids").GetValueNames() -contains 'VoidEditor.Project')

    # --- Run -------------------------------------------------------------------
    if (-not $Clip) {
        $Clip = Join-Path $WorkDir 'clip.mp4'
        & (Join-Path $app 'ffmpeg.exe') -v error -y -f lavfi -i testsrc2=s=1280x720:r=60 -f lavfi -i sine=f=440 -t 8 -c:v libx264 -pix_fmt yuv420p -c:a aac $Clip
    }
    $out = Join-Path $logs 'play.txt'
    $p = Start-Process $exe -ArgumentList "`"$Clip`"", '--bench-play', '5', '--bench-start', '0' -WorkingDirectory $WorkDir -PassThru -Wait -RedirectStandardOutput $out -RedirectStandardError "$out.err"
    Check 'run: the installed editor plays a clip' ($p.ExitCode -eq 0 -and (Get-Content $out -Raw) -match 'LATE|late')

    # ShellExecute, as a double click does; .VOID because Explorer passes names as they are.
    foreach ($f in 'My project.void', 'UPPER CASE.VOID') {
        $file = Join-Path $WorkDir $f
        Copy-Item $Project $file
        $recent = Join-Path $data.DATA 'recent.txt'
        if (Test-Path $recent) { Remove-Item $recent }
        Start-Process -FilePath $file
        $until = (Get-Date).AddSeconds(30)
        do { Start-Sleep -Milliseconds 500; $opened = (Test-Path $recent) -and ((Get-Content $recent -Raw) -like "*$f*") } until ($opened -or (Get-Date) -gt $until)
        $editor = Get-Process void-editor -ErrorAction SilentlyContinue | Where-Object Path -EQ $exe | Select-Object -First 1
        Check "open: '$f' starts the installed editor with the project ($(if ($editor) { $editor.MainWindowTitle }))" ($opened -and $null -ne $editor)
        if ($f -like '*.VOID' -and $f -clike '*.VOID') { break }
        if ($editor) { $null = $editor.CloseMainWindow(); if (-not $editor.WaitForExit(10000)) { $editor.Kill() } }
    }
    $code = Run-Setup $uninstaller 'uninstall-while-running'
    Check "uninstall refuses while the editor runs (exit $code)" ($code -ne 0 -and (Test-Path $exe) -and (Test-Path -LiteralPath $uninstallKey))

    # --- Upgrade, downgrade ------------------------------------------------------
    'old' | Set-Content (Join-Path $app 'avcodec-old.dll')
    $code = Run-Setup (Join-Path $WorkDir 'newer.exe') 'upgrade-while-running'
    Check "upgrade refuses while the editor runs (exit $code), nothing replaced" ($code -ne 0 -and (Get-Version) -eq $version -and (Test-Path (Join-Path $app 'avcodec-old.dll')))
    Check 'the editor is still open' (-not $editor.HasExited)
    $null = $editor.CloseMainWindow(); if (-not $editor.WaitForExit(10000)) { $editor.Kill() }; $editor = $null
    Check 'upgrade: exit code 0' ((Run-Setup (Join-Path $WorkDir 'newer.exe') 'upgrade') -eq 0)
    Check "upgrade: same folder, version $newer" ((Get-Version) -eq $newer -and (Get-ItemProperty -LiteralPath $uninstallKey).InstallLocation.TrimEnd('\') -eq $app)
    Check 'upgrade: one uninstaller, the old version''s DLL is gone' (-not (Test-Path (Join-Path $app 'unins001.exe')) -and -not (Test-Path (Join-Path $app 'avcodec-old.dll')))
    Check 'upgrade: DLLs are back' (@(Get-ChildItem $app -Filter *.dll).Count -eq @(Get-ChildItem $stage -Filter *.dll).Count)
    $code = Run-Setup $setup 'downgrade'
    Check "downgrade: refused (exit $code), still $newer" ($code -ne 0 -and (Get-Version) -eq $newer)

    # --- "Update now" ----------------------------------------------------------
    # The setup program the editor starts: it waits for the editor to close,
    # installs over it, and starts it again.
    $newest = '999.0.0'
    & $iscc /Q "/DAppVersion=$newest" "/DStageDir=$stage" "/DOutputDir=$WorkDir" '/DOutputName=newest' (Join-Path $PSScriptRoot 'void-editor.iss') | Out-Null
    if ($LASTEXITCODE -ne 0) { throw 'Inno Setup failed' }
    $running = { Get-Process void-editor -ErrorAction SilentlyContinue | Where-Object Path -EQ $exe | Select-Object -First 1 }
    $stop = { $e = & $running; if ($e) { $null = $e.CloseMainWindow(); if (-not $e.WaitForExit(10000)) { $e.Kill(); $e.WaitForExit() } } }
    $editor = Start-Process $exe -WorkingDirectory $WorkDir -PassThru
    Start-Sleep 5
    $script:step++
    $p = Start-Process (Join-Path $WorkDir 'newest.exe') -PassThru -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART', '/UPDATE=1', "/LOG=`"$(Join-Path $logs ('{0:00}-update-now.log' -f $script:step))`""
    Start-Sleep 3
    Check 'update now: waits while the editor is open' (-not $p.HasExited -and (Get-Version) -eq $newer)
    & $stop; $editor = $null
    Check 'update now: exit code 0' ($p.WaitForExit(120000) -and $p.ExitCode -eq 0)
    Check "update now: same folder, version $newest (what winget reads)" ((Get-Version) -eq $newest -and (Get-ItemProperty -LiteralPath $uninstallKey).InstallLocation.TrimEnd('\') -eq $app)
    Start-Sleep 5
    Check 'update now: the editor was started again' ($null -ne (& $running))
    & $stop
    # A refused one (older): the installed version stays and is started again.
    $code = Run-Setup (Join-Path $WorkDir 'newer.exe') 'update-now-refused' @('/UPDATE=1', '/REPORT=1')
    Start-Sleep 5
    Check "update now, refused (exit $code): still $newest, started again" ($code -ne 0 -and (Get-Version) -eq $newest -and $null -ne (& $running))
    & $stop

    # --- Uninstall, keeping data ---------------------------------------------------
    $keep = Join-Path $data.CACHE 'models\ggml-test.bin'
    New-Item -ItemType Directory -Force (Split-Path $keep) | Out-Null
    'model' | Set-Content $keep
    Check 'uninstall: exit code 0' ((Run-Setup $uninstaller 'uninstall-keep') -eq 0)
    Test-Gone 'uninstall'
    Check 'uninstall: settings and models are kept' ((Test-Path $keep) -and (Test-Path (Join-Path $data.CONFIG 'settings.toml')))
    Check 'uninstall: the projects are kept' ((Test-Path (Join-Path $WorkDir 'My project.void')) -and (Test-Path (Join-Path $WorkDir 'UPPER CASE.VOID')))

    # --- Uninstall, removing data; .void owned by another program --------------------
    New-Item "$classes\.void" -Value 'Other.Program' | Out-Null
    $null = Run-Setup $setup 'install-again' @("/DIR=`"$app`"", '/MERGETASKS="!desktopicon"')
    Check 'foreign .void: another program''s default is left alone' ((Get-Item "$classes\.void").GetValue('') -eq 'Other.Program')
    Check 'install again: no desktop shortcut when unticked' (-not (Test-Path $deskLnk))
    $autosave = Join-Path $data.DATA 'autosave\session-1-1.void'
    New-Item -ItemType Directory -Force (Split-Path $autosave), "$WorkDir\outside" | Out-Null
    Copy-Item $Project $autosave
    'mine' | Set-Content "$WorkDir\outside\mine.txt"
    New-Item -ItemType Junction (Join-Path $data.CACHE 'linked') -Target "$WorkDir\outside" | Out-Null
    Check 'uninstall with data: exit code 0' ((Run-Setup $uninstaller 'uninstall-remove-data' @('/REMOVEDATA=1')) -eq 0)
    Check 'foreign .void: still there after uninstall' ((Get-Item "$classes\.void").GetValue('') -eq 'Other.Program')
    Remove-Item "$classes\.void" -Recurse
    Test-Gone 'uninstall with data'
    Check 'uninstall with data: settings, caches and models are gone' (-not (Test-Path $data.CONFIG) -and -not (Test-Path $data.CACHE))
    Check 'uninstall with data: only the autosaved project is left' (@(Get-ChildItem $data.DATA -Recurse -File).FullName -eq $autosave)
    Check 'uninstall with data: a linked folder''s content is untouched' (Test-Path "$WorkDir\outside\mine.txt")
} finally {
    if ($editor -and -not $editor.HasExited) { $editor.Kill() }
    if (Test-Path $uninstaller) { $null = Run-Setup $uninstaller 'cleanup' }
    if ((Test-Path "$classes\.void") -and (Get-Item "$classes\.void").GetValue('') -eq 'Other.Program') { Remove-Item "$classes\.void" -Recurse }
    foreach ($v in $saved.Keys) { [Environment]::SetEnvironmentVariable($v, $saved[$v]) }
    Start-Sleep 2
    Remove-Item -Recurse -Force $WorkDir -ErrorAction SilentlyContinue
}

$after = Get-Snapshot
$after | Set-Content (Join-Path $logs 'after.txt')
$diff = @(Compare-Object $before $after | ForEach-Object { "$($_.SideIndicator) $($_.InputObject)" })
$diff | Set-Content (Join-Path $logs 'diff.txt')
Check 'the work folder is gone' (-not (Test-Path $WorkDir))
Check 'snapshot: nothing that names Void Editor was added, changed or removed' (-not ($diff | Where-Object { $_ -match 'void' }))
Write-Host "Snapshot lines: $($before.Count) before, $($after.Count) after, $($diff.Count) different"
$diff | Select-Object -First 40 | ForEach-Object { Write-Host "  $_" }
Write-Host "Logs: $logs"
if ($script:failed) { throw "$script:failed checks failed" }
Write-Host 'All checks passed.'
