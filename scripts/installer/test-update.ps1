# Tests what "Update now" does with void-editor.iss, in about a minute:
#
#     .\scripts\installer\test-update.ps1
#
# Unlike test-installer.ps1 it needs no build of the editor and is safe next to
# an installed Void Editor: a small stand-in program is installed under another
# AppGuid, name and folder, without shortcuts and file types (/DTestInstall).
#
# The case that matters most is the one 1.2.0 shipped with: the editor closes,
# nothing is to be seen, the user opens it again while the installer works.
# (That installer gave up, deleted every DLL and said nothing.)

[CmdletBinding()]
param([string]$WorkDir = (Join-Path ([IO.Path]::GetTempPath()) "void-update-test-$PID"))
$ErrorActionPreference = 'Stop'
Set-StrictMode -Version Latest
. (Join-Path $PSScriptRoot 'inno-setup.ps1')
$iscc = Get-InnoSetup (Join-Path $(if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'C:\vt' }) 'tools')
$guid = [guid]::NewGuid().ToString().ToUpperInvariant()
$key = "HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\{$guid}_is1"
$app = Join-Path $WorkDir 'app'
$exe = Join-Path $app 'void-editor.exe'
$starts = Join-Path $WorkDir 'starts.txt'
New-Item -ItemType Directory -Force $WorkDir | Out-Null

$script:failed = 0
function Check([string]$what, [bool]$ok) {
    Write-Host ('{0}  {1}' -f $(if ($ok) { 'ok  ' } else { 'FAIL' }), $what)
    if (-not $ok) { $script:failed++ }
}

# Answers Inno Setup's message box (Cancel, or OK when there is no Cancel) and returns its text.
# With a dark theme Inno Setup draws the box itself (TTaskDialogForm), otherwise it is Windows' own
# (#32770, as on the CI runner). "BOX" stands for both in what Windows() returns.
Add-Type -Namespace VoidTest -Name Win -MemberDefinition @'
[DllImport("user32.dll")] static extern bool EnumWindows(P p, IntPtr l);
[DllImport("user32.dll")] static extern bool EnumChildWindows(IntPtr h, P p, IntPtr l);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowTextW(IntPtr h, System.Text.StringBuilder s, int n);
[DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassNameW(IntPtr h, System.Text.StringBuilder s, int n);
[DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
[DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
[DllImport("user32.dll")] static extern bool PostMessageW(IntPtr h, uint m, IntPtr w, IntPtr l);
[DllImport("user32.dll")] static extern int GetDlgCtrlID(IntPtr h);
delegate bool P(IntPtr h, IntPtr l);
static string Get(IntPtr h, bool cls) { var s = new System.Text.StringBuilder(4096); if (cls) GetClassNameW(h, s, 4096); else GetWindowTextW(h, s, 4096); return s.ToString(); }
/// The visible windows of a process: "class|title|texts of its children".
public static string[] Windows(uint[] pids, bool closeBoxes) {
    var all = new System.Collections.Generic.List<string>();
    EnumWindows((h, l) => {
        uint p; GetWindowThreadProcessId(h, out p);
        if (Array.IndexOf(pids, p) < 0 || !IsWindowVisible(h)) return true;
        var cls = Get(h, true);
        bool own = cls == "TTaskDialogForm", box = own || cls == "#32770";
        var t = (box ? "BOX" : cls) + "|" + Get(h, false);
        IntPtr ok = IntPtr.Zero, cancel = IntPtr.Zero;
        EnumChildWindows(h, (c, m) => {
            var s = Get(c, false); t += "|" + s;
            if (s == "OK") ok = c; else if (s == "Cancel") cancel = c;
            return true;
        }, IntPtr.Zero);
        all.Add(t);
        var button = cancel != IntPtr.Zero ? cancel : ok;
        if (closeBoxes && box && button != IntPtr.Zero) {
            if (own) PostMessageW(button, 0xF5 /* BM_CLICK */, IntPtr.Zero, IntPtr.Zero);
            // BM_CLICK can be ignored by a dialog that isn't the active window.
            else PostMessageW(h, 0x111 /* WM_COMMAND */, (IntPtr)GetDlgCtrlID(button), button);
        }
        return true;
    }, IntPtr.Zero);
    return all.ToArray();
}
'@

# --- The stand-in editor -----------------------------------------------------
# It notes each start (which version, and whether an update was under way),
# loads the DLL next to it as the real one does, and stays for `stay` seconds.
@'
use std::io::Write;
extern "system" {
    fn LoadLibraryW(name: *const u16) -> isize;
    fn CloseHandle(handle: isize) -> i32;
    fn OpenMutexW(access: u32, inherit: i32, name: *const u16) -> isize;
}
fn main() {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let exe = std::env::current_exe().unwrap();
    let dir = exe.parent().unwrap();
    let dll = unsafe { LoadLibraryW(wide(dir.join("avtest.dll").to_str().unwrap()).as_ptr()) } != 0;
    let updating = unsafe {
        let h = OpenMutexW(0x0010_0000, 0, wide(&std::env::var("VOID_TEST_MUTEX").unwrap()).as_ptr());
        h != 0 && CloseHandle(h) != 0
    };
    let version = std::fs::read_to_string(dir.join("version.txt")).unwrap_or_default();
    let mut f = std::fs::OpenOptions::new().append(true).create(true).open(std::env::var("VOID_TEST_STARTS").unwrap()).unwrap();
    writeln!(f, "{} dll={dll} updating={updating}", version.trim()).unwrap();
    drop(f);
    // As the real one: says that an update runs, and ends with it.
    while std::env::args().nth(1).as_deref() == Some("wait") && unsafe {
        let h = OpenMutexW(0x0010_0000, 0, wide(&std::env::var("VOID_TEST_MUTEX").unwrap()).as_ptr());
        h != 0 && CloseHandle(h) != 0
    } {
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let stay = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    std::thread::sleep(std::time::Duration::from_secs(stay));
}
'@ | Set-Content (Join-Path $WorkDir 'editor.rs')
& rustc --edition 2021 -C panic=abort -o (Join-Path $WorkDir 'editor.exe') (Join-Path $WorkDir 'editor.rs')
if ($LASTEXITCODE -ne 0) { throw 'rustc failed' }

function New-Setup([string]$version, [string[]]$only) {
    $stage = Join-Path $WorkDir "stage-$version"
    New-Item -ItemType Directory -Force (Join-Path $stage 'licenses') | Out-Null
    Copy-Item (Join-Path $WorkDir 'editor.exe') (Join-Path $stage 'void-editor.exe')
    # Different bytes in every version, still a valid program.
    [IO.File]::AppendAllText((Join-Path $stage 'void-editor.exe'), $version)
    foreach ($d in @('avtest.dll') + $only) { Copy-Item (Join-Path $env:SystemRoot 'System32\version.dll') (Join-Path $stage $d) }
    foreach ($f in 'version.txt', 'LICENSE.txt', "licenses\$version.txt") { $version | Set-Content (Join-Path $stage $f) }
    & $iscc /Q "/DAppVersion=$version" "/DStageDir=$stage" "/DOutputDir=$WorkDir" "/DOutputName=setup-$version" /DTestInstall `
        "/DAppGuid=$guid" '/DAppName=Void Update Test' (Join-Path $PSScriptRoot 'void-editor.iss') | Out-Host
    if ($LASTEXITCODE -ne 0) { throw 'Inno Setup failed' }
}

function Get-Files { (Get-ChildItem $app -Recurse -File -Force | Where-Object Name -NotLike 'unins*' | Sort-Object FullName | ForEach-Object { "$($_.FullName.Substring($app.Length)) $((Get-FileHash $_).Hash)" }) -join "`n" }
function Get-Stage([string]$version) { $s = Join-Path $WorkDir "stage-$version"; (Get-ChildItem $s -Recurse -File | Sort-Object FullName | ForEach-Object { "$($_.FullName.Substring($s.Length)) $((Get-FileHash $_).Hash)" }) -join "`n" }
function Get-Version { (Get-ItemProperty -LiteralPath $key).DisplayVersion }
function Get-Starts { if (Test-Path $starts) { @(Get-Content $starts) } else { @() } }
function Start-Editor([string]$How = '60') { Start-Process $exe -ArgumentList $How -WindowStyle Hidden -PassThru }

# What the editor runs. $During is called once the installer is past waiting
# for the editor to close (it then stays there for a second: /TESTPAUSE).
function Invoke-Update([string]$version, [scriptblock]$During = {}, [string[]]$More = @()) {
    if (Test-Path $starts) { Remove-Item $starts }
    $log = Join-Path $WorkDir "update-$version-$([DateTime]::Now.Ticks).log"
    $p = Start-Process (Join-Path $WorkDir "setup-$version.exe") -PassThru -ArgumentList (@('/VERYSILENT', '/SUPPRESSMSGBOXES',
            '/NORESTART', '/UPDATE=1', '/TESTPAUSE=1000', "/LOG=`"$log`"") + $More)
    $seen = @(); $did = $false
    $until = (Get-Date).AddSeconds(60)
    while (-not $p.HasExited -and (Get-Date) -lt $until) {
        $pids = @(Get-Process -ErrorAction SilentlyContinue | Where-Object ProcessName -Like "setup-$version*" | ForEach-Object { [uint32]$_.Id })
        # A box is answered the second time it is seen: its text is there by then.
        if ($pids) { $seen += [VoidTest.Win]::Windows($pids, [bool]($seen -match '^BOX')) }
        if (-not $did -and (Test-Path $log) -and (Select-String -Path $log -Pattern 'Test pause' -Quiet)) { $did = $true; & $During }
        Start-Sleep -Milliseconds 50
    }
    if (-not $p.HasExited) { $p.Kill(); Check "update to $version ends" $false }
    Start-Sleep -Milliseconds 700
    [pscustomobject]@{ Code = $p.ExitCode; Windows = @($seen | Select-Object -Unique); Log = Get-Content $log -Raw }
}

$env:VOID_TEST_STARTS = $starts
$env:VOID_TEST_MUTEX = "VoidEditorUpdate-$guid"
$old = $null; $lock = $null
try {
    New-Setup '1.0.0' @('avold-1.dll')
    New-Setup '2.0.0' @('avnew-2.dll')
    New-Setup '3.0.0' @('avnew-3.dll')
    New-Setup '4.0.0' @('avnew-4.dll')
    $p = Start-Process (Join-Path $WorkDir 'setup-1.0.0.exe') -PassThru -Wait -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', "/DIR=`"$app`""
    Check 'install 1.0.0' ($p.ExitCode -eq 0 -and (Get-Files) -eq (Get-Stage '1.0.0') -and (Get-Version) -eq '1.0.0')
    'mine' | Set-Content (Join-Path $app 'my notes.txt')
    $one = Get-Files

    # --- It fails: the old version is whole, runs, and the user knows --------
    $lock = [IO.File]::Open((Join-Path $app 'avtest.dll'), 'Open', 'Read', 'Read')
    $r = Invoke-Update '2.0.0'
    $lock.Dispose(); $lock = $null
    Check "a file held by another program: refused (exit $($r.Code)), every old file is there" ($r.Code -ne 0 -and (Get-Files) -eq $one -and (Get-Version) -eq '1.0.0')
    Check '  the user is told, with the download address' (($r.Windows -join "`n") -match '(?s)BOX.*could not be updated.*avtest\.dll is in use.*releases/latest')
    Check '  the log says why, where the editor looks' ($r.Log -match 'Update failed: avtest\.dll is in use')
    Check '  the old version is started, once' ((Get-Starts) -join ';' -eq '1.0.0 dll=True updating=False')

    # Later: the files were already swapped. And the old editor was opened again, so its files are in use.
    $lock = [IO.File]::Open((Join-Path $app 'unins000.exe'), 'Open', 'Read', 'Read')
    $r = Invoke-Update '2.0.0' { $script:old = Start-Editor } @('/REPORT=1')
    $lock.Dispose(); $lock = $null
    Check "the installer stops halfway, with the old editor open (exit $($r.Code)): every old file is back" ($r.Code -ne 0 -and (Get-Files) -eq $one -and (Get-Version) -eq '1.0.0')
    Check '  /REPORT=1: left to the editor' (-not ($r.Windows -cmatch '^BOX') -and $r.Log -match 'Update failed: ')
    Check '  no second editor' (@(Get-Starts).Count -eq 1)
    $old.Kill(); $old.WaitForExit()

    # --- The user opens the editor again during the update -------------------
    $r = Invoke-Update '2.0.0' { $script:old = Start-Editor }
    Remove-Item (Join-Path $app 'my notes.txt')
    $now = (Get-Files) -split "`n" | Where-Object { $_ -notlike '\.previous*' }
    Check "opened again during the update (exit $($r.Code)): 2.0.0 is installed" ($r.Code -eq 0 -and ($now -join "`n") -eq (Get-Stage '2.0.0') -and (Get-Version) -eq '2.0.0')
    Check '  the old editor was not closed' (-not $old.HasExited)
    Check '  a window said what is going on' (@($r.Windows -match 'Updating Void Update Test to 2\.0\.0').Count -gt 0)
    Check '  the user is told to close the old one' (@($r.Windows -match 'old version is still open').Count -gt 0)
    Check '  it could see that an update runs' ((Get-Starts) -join ';' -eq '1.0.0 dll=True updating=True')
    $old.Kill(); $old.WaitForExit()

    # An editor that knows about updates says so and gets out of the way.
    $r = Invoke-Update '3.0.0' { $script:old = Start-Editor 'wait' }
    Check "opened again, but it only waits (exit $($r.Code)): 3.0.0 is installed and started" ($r.Code -eq 0 -and (Get-Files) -eq (Get-Stage '3.0.0') -and (Get-Starts) -join ';' -eq '2.0.0 dll=True updating=True;3.0.0 dll=True updating=False')
    Check '  no message' (-not ($r.Windows -cmatch '^BOX'))

    # --- The usual case --------------------------------------------------------
    $r = Invoke-Update '4.0.0'
    Check "update to 4.0.0 (exit $($r.Code)): its files and no others" ($r.Code -eq 0 -and (Get-Files) -eq (Get-Stage '4.0.0') -and (Get-Version) -eq '4.0.0')
    Check '  the new version is started, once, and doesn''t wait' ((Get-Starts) -join ';' -eq '4.0.0 dll=True updating=False')
    Check '  no message' (-not ($r.Windows -cmatch '^BOX'))

    $r = Invoke-Update '2.0.0'
    Check "an older version is refused (exit $($r.Code)) and 4.0.0 started" ($r.Code -ne 0 -and (Get-Files) -eq (Get-Stage '4.0.0') -and (Get-Starts) -join ';' -eq '4.0.0 dll=True updating=False')

    $p = Start-Process (Join-Path $app 'unins000.exe') -PassThru -Wait -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES'
    for ($i = 0; $i -lt 20 -and (Test-Path $app); $i++) { Start-Sleep -Milliseconds 250 }
    Check 'uninstall leaves nothing' (-not (Test-Path $app) -and -not (Test-Path -LiteralPath $key))
} finally {
    if ($lock) { $lock.Dispose() }
    if ($old -and -not $old.HasExited) { $old.Kill(); $old.WaitForExit() }
    if (Test-Path -LiteralPath $key) { Remove-Item -LiteralPath $key -Recurse }
    if ($script:failed) { Write-Host "The logs are in $WorkDir" } else { Start-Sleep 1; Remove-Item $WorkDir -Recurse -Force -ErrorAction SilentlyContinue }
}
if ($script:failed) { throw "$script:failed checks failed" }
Write-Host 'All checks passed.'
