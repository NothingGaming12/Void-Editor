; Void Editor's Windows installer (Inno Setup; version pinned in inno-setup.ps1).
;
; Built by scripts\package-windows.ps1 -Installer, which passes:
;   /DAppVersion=<version from Cargo.toml>   the only source of the version
;   /DStageDir=<staging folder of the portable zip>
;   /DOutputDir=<folder>  /DOutputName=<file name without .exe>
;   /DInnoVersion=<the pinned Inno Setup version>
; The file list is the zip's staging folder, so both ship the same files.
;
; Per user, never elevated: it writes only to the install folder, the user's
; Start menu (and desktop unless that task is unticked) and these keys under HKCU\Software:
;   Microsoft\Windows\CurrentVersion\Uninstall\{AppId}_is1
;   Classes\.void, Classes\VoidEditor.Project, Classes\Applications\void-editor.exe
;
; Command line, besides Inno Setup's own (/VERYSILENT, /DIR=, /TASKS=, /LOG=):
;   unins000.exe /VERYSILENT                  keeps settings, caches and models
;   unins000.exe /VERYSILENT /REMOVEDATA=1    removes them too
; void-editor-...-setup.exe /VERYSILENT /SUPPRESSMSGBOXES /UPDATE=1 [/REPORT=1]
;                                             what "Update now" in the editor runs
;     (crates/app/src/update/restart.rs): shows a small "Updating" window (even
;     though the run is silent), gives the editor time to close, installs into
;     the folder it was in, and starts the editor again. If anything fails the
;     old files are put back, the user is told and the old version is started.
;     /REPORT=1: the editor that asked tells the user itself (1.2.0 and 1.2.1
;     don't pass it, and say almost nothing).
;
; Installing over an older version (by hand, winget or "Update now"): the new
; files are unpacked to the temporary folder first, while the old version stays
; whole. Then the old files are moved to {app}\.previous and the new ones copied
; in, which takes well under a second. Moving works while the old editor runs
; (replacing doesn't), so opening it during an update can't break the install
; (1.2.0 and 1.2.1 did: docs/history/batch-1.2.md, "The update that undid itself").
; No .void file is ever deleted, not even autosaves in the data folder.

#ifndef AppVersion
  #error Build this with scripts\package-windows.ps1 -Installer (AppVersion is missing)
#endif
#ifdef InnoVersion
  #if DecodeVer(Ver, 3) != InnoVersion
    #error This is not the pinned Inno Setup version (see inno-setup.ps1)
  #endif
#endif
#ifndef StageDir
  #error StageDir is missing
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif
#ifndef OutputName
  #define OutputName "void-editor-setup"
#endif

; scripts\installer\test-update.ps1 passes /DTestInstall with another AppGuid and
; AppName: no file types and no shortcuts, so a real install is never touched.
#ifndef AppName
  #define AppName "Void Editor"
#endif
#define AppExe "void-editor.exe"
#define AppUrl "https://github.com/NothingGaming12/Void-Editor"
#define ProgId "VoidEditor.Project"
; Windows' version resource is numeric: 1.0.0-rc.1 becomes 1.0.0.
#define NumericVersion Pos("-", AppVersion) > 0 ? Copy(AppVersion, 1, Pos("-", AppVersion) - 1) : AppVersion
; Never change this: it is how a newer installer finds the installed version.
#ifndef AppGuid
  #define AppGuid "CAFEB311-6B70-4ACA-BA6C-92A0FC4E9B10"
#endif
; Held while files are being replaced; an editor started meanwhile looks for it
; and only says so (UPDATE_MUTEX in crates/app/src/update/restart.rs).
#define UpdateMutex "VoidEditorUpdate-" + AppGuid

[Setup]
AppId={{{#AppGuid}}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=NothingGaming12
AppPublisherURL={#AppUrl}
AppSupportURL={#AppUrl}/issues
AppUpdatesURL={#AppUrl}/releases
VersionInfoVersion={#NumericVersion}
VersionInfoDescription={#AppName} Setup
UninstallDisplayName={#AppName}
UninstallDisplayIcon={app}\{#AppExe}
PrivilegesRequired=lowest
DefaultDirName={userpf}\{#AppName}
DisableProgramGroupPage=yes
LicenseFile={#StageDir}\LICENSE.txt
SetupIconFile=..\..\assets\logo\void-editor-windows.ico
WizardStyle=modern dynamic
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
#ifndef TestInstall
ChangesAssociations=yes
#endif
; Setup never closes the editor itself: unsaved work is the user's to save
; (InitializeSetup asks).
CloseApplications=no
OutputDir={#OutputDir}
OutputBaseFilename={#OutputName}
Compression=lzma2/max
SolidCompression=yes

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

; An upgrade drops the previous version's libraries: FFmpeg's DLL names change
; with its version, so old ones would be left behind.
[InstallDelete]
Type: files; Name: "{app}\*.dll"; Check: IsUpgradeInPlace
Type: files; Name: "{app}\licenses\*"; Check: IsUpgradeInPlace

[Files]
Source: "{#StageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs; Check: not IsUnpacked
; Over an older version: the same files, unpacked by PrepareToInstall ("{{app}" is
; a folder of that name, see ExtractTemporaryFiles).
Source: "{tmp}\{{app}\*"; DestDir: "{app}"; Flags: external ignoreversion recursesubdirs createallsubdirs; Check: IsUnpacked

[UninstallDelete]
Type: filesandordirs; Name: "{app}\.previous*"

#ifndef TestInstall
[Icons]
Name: "{userprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"; WorkingDir: "{app}"; Comment: "Video editor"
Name: "{userdesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; WorkingDir: "{app}"; Comment: "Video editor"; Tasks: desktopicon

; Only .void. Its default program is set when nobody else has claimed it, and
; taken back on uninstall only if it is still ours (CurUninstallStepChanged).
[Registry]
Root: HKCU; Subkey: "Software\Classes\.void"; Flags: uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\.void"; ValueType: string; ValueData: "{#ProgId}"; Check: VoidExtensionIsFree
Root: HKCU; Subkey: "Software\Classes\.void\OpenWithProgids"; Flags: uninsdeletekeyifempty
Root: HKCU; Subkey: "Software\Classes\.void\OpenWithProgids"; ValueType: string; ValueName: "{#ProgId}"; ValueData: ""; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\Classes\{#ProgId}"; ValueType: string; ValueData: "Void Editor project"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\{#ProgId}\DefaultIcon"; ValueType: string; ValueData: "{app}\{#AppExe},0"
Root: HKCU; Subkey: "Software\Classes\{#ProgId}\shell\open\command"; ValueType: string; ValueData: """{app}\{#AppExe}"" ""%1"""
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}"; ValueType: string; ValueName: "FriendlyAppName"; ValueData: "{#AppName}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}\SupportedTypes"; ValueType: string; ValueName: ".void"; ValueData: ""
Root: HKCU; Subkey: "Software\Classes\Applications\{#AppExe}\shell\open\command"; ValueType: string; ValueData: """{app}\{#AppExe}"" ""%1"""
#endif

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; WorkingDir: "{app}"; Flags: nowait postinstall skipifsilent
; After "Update now", CurStepChanged starts the editor.

[Code]
const
  UninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{{#AppGuid}}_is1';
  ReparsePoint = $400; { FILE_ATTRIBUTE_REPARSE_POINT: junctions, symbolic links }

var
  RemoveData: Boolean;
  KeptProjects: Integer;
  { Over an older version: the new files are in the temporary folder ... }
  Unpacked: Boolean;
  { ... and the old ones were moved here, until the new version is in place. }
  Previous: String;
  UpdateDone: Boolean;
  { Why it failed, in words for the user, when known. }
  Failure: String;
  UpdateMutex: THandle;
  Progress: TSetupForm;

#include "versions.pas"

{ A running program's file can't be opened for writing. }
function EditorIsRunning(const Dir: String): Boolean;
var
  Exe: String;
begin
  Result := False;
  Exe := AddBackslash(Dir) + '{#AppExe}';
  if FileExists(Exe) then
    try
      TFileStream.Create(Exe, fmOpenReadWrite or fmShareDenyNone).Free;
    except
      Result := True;
    end;
end;

function CreateMutexW(Security: LongWord; Owner: BOOL; Name: String): THandle;
  external 'CreateMutexW@kernel32.dll stdcall setuponly';
function CloseHandle(Handle: THandle): BOOL;
  external 'CloseHandle@kernel32.dll stdcall setuponly';
procedure DisableProcessWindowsGhosting;
  external 'DisableProcessWindowsGhosting@user32.dll stdcall setuponly';

{ Not Inno Setup's CreateMutex: this one must end before the editor starts. }
procedure HoldUpdateMutex;
begin
  if UpdateMutex = 0 then
    UpdateMutex := CreateMutexW(0, False, '{#UpdateMutex}');
end;

procedure ReleaseUpdateMutex;
begin
  if UpdateMutex <> 0 then
    CloseHandle(UpdateMutex);
  UpdateMutex := 0;
end;

{ Started by "Update now" in the editor. }
function IsUpdate: Boolean;
begin
  Result := ExpandConstant('{param:UPDATE|0}') = '1';
end;

{ "Update now" closes the editor and runs silently. Without this window the
  editor just seems to be gone, and people open it again. }
procedure ShowProgress;
var
  Title, Note: TNewStaticText;
  Bar: TNewProgressBar;
begin
  { Unpacking doesn't answer Windows for some seconds: not "Not responding". }
  DisableProcessWindowsGhosting;
  Progress := CreateCustomForm(ScaleX(400), ScaleY(112), False, False);
  Progress.Caption := '{#AppName}';
  Progress.BorderIcons := [];
  Progress.FormStyle := fsStayOnTop;
  Title := TNewStaticText.Create(Progress);
  Title.Parent := Progress;
  Title.Left := ScaleX(16);
  Title.Top := ScaleY(16);
  Title.Font.Style := [fsBold];
  Title.Caption := 'Updating {#AppName} to {#AppVersion}';
  Bar := TNewProgressBar.Create(Progress);
  Bar.Parent := Progress;
  Bar.Left := ScaleX(16);
  Bar.Top := ScaleY(44);
  Bar.Width := Progress.ClientWidth - ScaleX(32);
  Bar.Height := ScaleY(12);
  Bar.Style := npbstMarquee;
  Note := TNewStaticText.Create(Progress);
  Note.Parent := Progress;
  Note.Left := ScaleX(16);
  Note.Top := ScaleY(70);
  Note.Width := Progress.ClientWidth - ScaleX(32);
  Note.Height := ScaleY(32);
  Note.AutoSize := False;
  Note.WordWrap := True;
  Note.Caption := 'This takes a few seconds. {#AppName} opens again by itself, you don''t have to start it.';
  Progress.Show;
  Progress.Refresh;
end;

{ False when the editor in Dir runs and the user (or a silent run) gives up. }
function WaitUntilClosed(const Dir: String): Boolean;
var
  Tries: Integer;
begin
  Result := True;
  if IsUpdate then begin
    { The editor started this and is closing. If one still runs after that (a
      second window, or opened again by the user), go on: see MoveAside. }
    Tries := 0;
    while EditorIsRunning(Dir) and (Tries < 80) do begin
      Sleep(250);
      Tries := Tries + 1;
    end;
    if EditorIsRunning(Dir) then
      Log('{#AppExe} still runs; updating anyway.');
    Exit;
  end;
  while Result and EditorIsRunning(Dir) do begin
    Log('{#AppExe} is running.');
    Result := SuppressibleMsgBox('{#AppName} is running. Save your project and close it, then choose Retry.',
      mbError, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
  end;
end;

{ RenameFile, giving an antivirus program that looks at the file some seconds. }
function MoveFile(const Source, Dest: String): Boolean;
var
  Tries: Integer;
begin
  Result := RenameFile(Source, Dest);
  Tries := 0;
  while not Result and (Tries < 20) do begin
    Sleep(250);
    Result := RenameFile(Source, Dest);
    Tries := Tries + 1;
  end;
end;

{ Moves what Pattern finds in Dir (not its subfolders) to Dest. With Like set,
  only names that exist there too. }
function MoveMatching(const Pattern, Dir, Dest, Like: String): Boolean;
var
  F: TFindRec;
  Names: TStringList;
  I: Integer;
begin
  Result := True;
  Names := TStringList.Create;
  try
    if FindFirst(Dir + '\' + Pattern, F) then
      try
        repeat
          if (F.Name <> '.') and (F.Name <> '..') and
            ((Like = '') or FileExists(Like + '\' + F.Name) or DirExists(Like + '\' + F.Name)) then
            Names.Add(F.Name);
        until not FindNext(F);
      finally
        FindClose(F);
      end;
    for I := 0 to Names.Count - 1 do
      if not MoveFile(Dir + '\' + Names[I], Dest + '\' + Names[I]) then begin
        Log('Could not move ' + Dir + '\' + Names[I]);
        Failure := Names[I] + ' is in use by another program.';
        Result := False;
        Exit;
      end;
  finally
    Names.Free;
  end;
end;

{ Puts the old version's files back where they were, over anything the failed
  install left. Works whether or not an editor runs. }
procedure PutBack(const App: String);
var
  F: TFindRec;
begin
  if Previous = '' then
    Exit;
  if FindFirst(Previous + '\*', F) then
    try
      repeat
        if (F.Name = '.') or (F.Name = '..') then
          Continue;
        if DirExists(App + '\' + F.Name) then
          DelTree(App + '\' + F.Name, True, True, True)
        else
          DeleteFile(App + '\' + F.Name);
      until not FindNext(F);
    finally
      FindClose(F);
    end;
  if MoveMatching('*', Previous, App, '') then begin
    RemoveDir(Previous);
    Log('The old files are back.');
  end else
    Log('Could not put every old file back; the rest is in ' + Previous);
  Previous := '';
end;

{ Moves the old version's files out of the way: those the new version brings
  and the libraries only the old one had. Other files stay. A running program
  can be moved, not replaced. }
function MoveAside(const App: String): Boolean;
var
  New, Dir: String;
  N: Integer;
begin
  New := ExpandConstant('{tmp}') + '\{app}';
  { An older one is left when that editor was still running. }
  Dir := App + '\.previous';
  N := 1;
  while DirExists(Dir) and not DelTree(Dir, True, True, True) do begin
    N := N + 1;
    Dir := App + '\.previous' + IntToStr(N);
  end;
  Result := ForceDirectories(Dir);
  if not Result then begin
    Failure := 'The folder ' + App + ' can''t be written to.';
    Exit;
  end;
  Previous := Dir;
  Result := MoveMatching('*', App, Dir, New) and MoveMatching('*.dll', App, Dir, '');
end;

function IsUnpacked: Boolean;
begin
  Result := Unpacked;
end;

function InitializeSetup: Boolean;
var
  Installed, Dir: String;
begin
  Result := True;
  if IsUpdate then begin
    { First of all: the editor closes once it sees this. }
    HoldUpdateMutex;
    ShowProgress;
  end;
  if not RegQueryStringValue(HKCU, UninstallKey, 'DisplayVersion', Installed) then
    Exit;
  Log('Installed version: ' + Installed + ', this installer: {#AppVersion}');
  if CompareVersions('{#AppVersion}', Installed) < 0 then begin
    Log('Refusing to downgrade.');
    Failure := 'A newer version (' + Installed + ') is already installed.';
    SuppressibleMsgBox('A newer version of {#AppName} (' + Installed + ') is already installed. This installer has version {#AppVersion}.' + #13#10#13#10 +
      'To go back to the older version, uninstall {#AppName} first. Your projects and settings stay.', mbError, MB_OK, IDOK);
    Result := False;
  end else if RegQueryStringValue(HKCU, UninstallKey, 'InstallLocation', Dir) then
    Result := WaitUntilClosed(Dir);
end;

{ Again just before copying: the wizard may have been open for a while. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  App: String;
begin
  Result := '';
  App := ExpandConstant('{app}');
  if not WaitUntilClosed(App) then begin
    Result := '{#AppName} is running. Close it and run this installer again.';
    Exit;
  end;
  if not FileExists(App + '\{#AppExe}') then
    Exit;
  try
    ExtractTemporaryFiles('{app}\*');
  except
    Log(GetExceptionMessage);
    Failure := 'The new version could not be unpacked (is the disk full?).';
    Result := Failure + ' Nothing was changed.';
    Exit;
  end;
  HoldUpdateMutex;
#ifdef TestInstall
  Log('Test pause');
  Sleep(StrToInt(ExpandConstant('{param:TESTPAUSE|0}')));
#endif
  Unpacked := MoveAside(App);
  if not Unpacked then begin
    PutBack(App);
    ReleaseUpdateMutex;
    Result := 'The old version could not be replaced: ' + Failure + ' Nothing was changed.';
  end;
end;

{ An update that failed must never be silent: the editor is closed. }
procedure TellFailure(const What: String);
var
  Text: String;
  Code: Integer;
begin
  Text := What + ' ' + Failure + #13#10#13#10 + 'To update by hand, download the installer and run it while {#AppName} is closed:' + #13#10 +
    '{#AppUrl}/releases/latest' + #13#10#13#10 + 'Details: ' + ExpandConstant('{log}') + #13#10#13#10 +
    'Choose OK to open the download page.';
  if MsgBox(Text, mbError, MB_OKCANCEL) = IDOK then
    ShellExec('open', '{#AppUrl}/releases/latest', '', '', SW_SHOWNORMAL, ewNoWait, Code);
end;

procedure StartEditor(const Dir, Problem: String);
var
  Code: Integer;
begin
  if Exec(Dir + '\{#AppExe}', '', Dir, SW_SHOWNORMAL, ewNoWait, Code) then
    Exit;
  Failure := SysErrorMessage(Code);
  Log('The editor did not start: ' + Failure);
  TellFailure(Problem);
end;

{ The new version is in place. Not left to DeinitializeSetup: after a
  successful install Setup is ending by then, and a message box closes by
  itself at once. }
procedure CurStepChanged(CurStep: TSetupStep);
var
  Tries: Integer;
begin
  if CurStep <> ssPostInstall then
    Exit;
  UpdateDone := True;
  { Let go before the editor starts, or it would think it has to wait. An
    editor that only says "is being updated" ends now: give it a moment. }
  ReleaseUpdateMutex;
  Tries := 0;
  while (Previous <> '') and EditorIsRunning(Previous) and (Tries < 12) do begin
    Sleep(250);
    Tries := Tries + 1;
  end;
  { Not all of it when the old editor still runs: the next install does it. }
  if (Previous <> '') and not DelTree(Previous, True, True, True) then
    Log('The old files are still in use: ' + Previous);
  if not IsUpdate then
    Exit;
  Progress.Hide;
  if (Previous <> '') and EditorIsRunning(Previous) then begin
    { Its unsaved work is the user's: leave it, and don't add a second window. }
    Log('Updated; the old version is still open.');
    MsgBox('{#AppName} was updated to {#AppVersion}, but the old version is still open.' + #13#10#13#10 +
      'Save your project and close it, then open {#AppName} again.', mbInformation, MB_OK);
  end else begin
    Log('Updated: starting the new version.');
    StartEditor(ExpandConstant('{app}'), '{#AppName} was updated to {#AppVersion}, but did not start.');
  end;
end;

{ An install that failed: the old version back, and after "Update now" running. }
procedure DeinitializeSetup;
var
  Dir: String;
begin
  if UpdateDone then
    Exit;
  if Previous <> '' then
    PutBack(ExpandConstant('{app}'));
  ReleaseUpdateMutex;
  if not IsUpdate then
    Exit;
  if Progress <> nil then
    Progress.Hide;
  if Failure = '' then
    Failure := 'The installer stopped before it was done.';
  { The editor looks for this line (crates/app/src/update/journal.rs). }
  Log('Update failed: ' + Failure);
  if ExpandConstant('{param:REPORT|0}') <> '1' then
    TellFailure('{#AppName} could not be updated to {#AppVersion}, your version was kept.');
  if not RegQueryStringValue(HKCU, UninstallKey, 'InstallLocation', Dir) then
    Exit;
  Dir := RemoveBackslashUnlessRoot(Dir);
  if EditorIsRunning(Dir) then
    Exit;
  Log('Starting the old version.');
  StartEditor(Dir, '{#AppName} did not start after the failed update.');
end;

{ ---- Checks used by the sections above ---------------------------------- }

function IsUpgradeInPlace: Boolean;
var
  Dir: String;
begin
  Result := RegQueryStringValue(HKCU, UninstallKey, 'InstallLocation', Dir) and
    (CompareText(RemoveBackslashUnlessRoot(Dir), RemoveBackslashUnlessRoot(ExpandConstant('{app}'))) = 0);
end;

function VoidExtensionIsFree: Boolean;
var
  Current: String;
begin
  Result := not RegQueryStringValue(HKCU, 'Software\Classes\.void', '', Current) or (Current = '') or (Current = '{#ProgId}');
  if not Result then
    Log('.void already opens with ' + Current + ': left alone, "Open with" still lists {#AppName}.');
end;

{ ---- Uninstall ----------------------------------------------------------- }

function InitializeUninstall: Boolean;
begin
  Result := WaitUntilClosed(ExpandConstant('{app}'));
end;

{ Windows remembers programs and file types on its own once they are used.
  Remove what names this program, and only that. (A choice the user made with
  "Open with > Always" is protected by Windows and stays; without the program
  Windows just asks again.) }
procedure ForgetInExplorer;
var
  Key: String;
begin
  Key := 'Software\Microsoft\Windows\CurrentVersion\Explorer\FileExts\.void';
  RegDeleteValue(HKCU, Key + '\OpenWithProgids', '{#ProgId}');
  RegDeleteKeyIfEmpty(HKCU, Key + '\OpenWithProgids');
  RegDeleteKeyIfEmpty(HKCU, Key);
  Key := 'Software\Microsoft\Windows\CurrentVersion\ApplicationAssociationToasts';
  RegDeleteValue(HKCU, Key, '{#ProgId}_.void');
  RegDeleteValue(HKCU, Key, 'Applications\{#AppExe}_.void');
  Key := 'Software\Classes\Local Settings\Software\Microsoft\Windows\Shell\MuiCache';
  RegDeleteValue(HKCU, Key, ExpandConstant('{app}\{#AppExe}.FriendlyAppName'));
  RegDeleteValue(HKCU, Key, ExpandConstant('{app}\{#AppExe}.ApplicationCompany'));
end;

{ The folders of crates/media/src/paths.rs, including its VOID_*_DIR
  overrides (which the installer's tests use). An override must end in
  "void-editor", so a wrong value can't point this at something else. }
function DataFolder(const Variable, Default: String): String;
begin
  Result := RemoveBackslashUnlessRoot(GetEnv(Variable));
  if (Result = '') or (CompareText(ExtractFileName(Result), 'void-editor') <> 0) then
    Result := ExpandConstant(Default);
end;

{ Deletes everything in Dir except .void files and the folders holding them.
  Links are removed, never followed. }
procedure DeleteAllButProjects(const Dir: String);
var
  F: TFindRec;
  Path: String;
begin
  if FindFirst(Dir + '\*', F) then
    try
      repeat
        Path := Dir + '\' + F.Name;
        if (F.Name = '.') or (F.Name = '..') then
          Continue;
        if F.Attributes and FILE_ATTRIBUTE_DIRECTORY = 0 then begin
          if CompareText(ExtractFileExt(F.Name), '.void') = 0 then begin
            KeptProjects := KeptProjects + 1;
            Log('Kept project file ' + Path);
          end else if not DeleteFile(Path) then
            Log('Could not delete ' + Path);
        end else if F.Attributes and ReparsePoint <> 0 then
          RemoveDir(Path)
        else
          DeleteAllButProjects(Path);
      until not FindNext(F);
    finally
      FindClose(F);
    end;
  RemoveDir(Dir); { only succeeds when nothing was kept }
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Config, Data, Local, Cache, Current: String;
begin
  if (CurUninstallStep <> usUninstall) and (CurUninstallStep <> usPostUninstall) then
    Exit;
  Config := DataFolder('VOID_CONFIG_DIR', '{userappdata}\void-editor');
  Data := DataFolder('VOID_DATA_DIR', '{userappdata}\void-editor');
  Local := DataFolder('VOID_DATA_DIR', '{localappdata}\void-editor');
  Cache := DataFolder('VOID_CACHE_DIR', '{localappdata}\void-editor');

  if CurUninstallStep = usUninstall then begin
    if RegQueryStringValue(HKCU, 'Software\Classes\.void', '', Current) and (Current = '{#ProgId}') then
      RegDeleteValue(HKCU, 'Software\Classes\.void', '');
    if UninstallSilent then
      RemoveData := ExpandConstant('{param:REMOVEDATA|0}') = '1'
    else if DirExists(Config) or DirExists(Data) or DirExists(Local) or DirExists(Cache) then
      RemoveData := MsgBox('Also remove your {#AppName} settings, caches and downloaded caption models?' + #13#10#13#10 +
        Config + #13#10 + Local + #13#10#13#10 +
        'Choose No to keep them for a later install. Your projects and autosaves (.void files) are kept either way.',
        mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES;
    Exit;
  end;

#ifndef TestInstall
  ForgetInExplorer;
#endif
  if not RemoveData then begin
    Log('Kept user data: ' + Config + ', ' + Local);
    Exit;
  end;
  Log('Removing user data: ' + Config + ', ' + Data + ', ' + Local + ', ' + Cache);
  DeleteAllButProjects(Config);
  if DirExists(Data) and (CompareText(Data, Config) <> 0) then DeleteAllButProjects(Data);
  if DirExists(Local) and (CompareText(Local, Data) <> 0) then DeleteAllButProjects(Local);
  if DirExists(Cache) and (CompareText(Cache, Local) <> 0) then DeleteAllButProjects(Cache);
  if (KeptProjects > 0) and not UninstallSilent then
    MsgBox('Your settings, caches and models were removed. Autosaved projects were kept in:' + #13#10#13#10 + Local, mbInformation, MB_OK);
end;
