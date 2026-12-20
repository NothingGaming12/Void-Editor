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

#define AppName "Void Editor"
#define AppExe "void-editor.exe"
#define AppUrl "https://github.com/NothingGaming12/Void-Editor"
#define ProgId "VoidEditor.Project"
; Windows' version resource is numeric: 1.0.0-rc.1 becomes 1.0.0.
#define NumericVersion Pos("-", AppVersion) > 0 ? Copy(AppVersion, 1, Pos("-", AppVersion) - 1) : AppVersion
; Never change this: it is how a newer installer finds the installed version.
#define AppGuid "CAFEB311-6B70-4ACA-BA6C-92A0FC4E9B10"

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
ChangesAssociations=yes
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
Source: "{#StageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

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

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; WorkingDir: "{app}"; Flags: nowait postinstall skipifsilent

[Code]
const
  UninstallKey = 'Software\Microsoft\Windows\CurrentVersion\Uninstall\{{#AppGuid}}_is1';
  ReparsePoint = $400; { FILE_ATTRIBUTE_REPARSE_POINT: junctions, symbolic links }

var
  RemoveData: Boolean;
  KeptProjects: Integer;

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

{ False when the editor in Dir runs and the user (or a silent run) gives up. }
function WaitUntilClosed(const Dir: String): Boolean;
begin
  Result := True;
  while Result and EditorIsRunning(Dir) do begin
    Log('{#AppExe} is running.');
    Result := SuppressibleMsgBox('{#AppName} is running. Save your project and close it, then choose Retry.',
      mbError, MB_RETRYCANCEL, IDCANCEL) = IDRETRY;
  end;
end;

function InitializeSetup: Boolean;
var
  Installed, Dir: String;
begin
  Result := True;
  if not RegQueryStringValue(HKCU, UninstallKey, 'DisplayVersion', Installed) then
    Exit;
  Log('Installed version: ' + Installed + ', this installer: {#AppVersion}');
  if CompareVersions('{#AppVersion}', Installed) < 0 then begin
    Log('Refusing to downgrade.');
    SuppressibleMsgBox('A newer version of {#AppName} (' + Installed + ') is already installed. This installer has version {#AppVersion}.' + #13#10#13#10 +
      'To go back to the older version, uninstall {#AppName} first. Your projects and settings stay.', mbError, MB_OK, IDOK);
    Result := False;
  end else if RegQueryStringValue(HKCU, UninstallKey, 'InstallLocation', Dir) then
    Result := WaitUntilClosed(Dir);
end;

{ Again just before copying: the wizard may have been open for a while. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if not WaitUntilClosed(ExpandConstant('{app}')) then
    Result := '{#AppName} is running. Close it and run this installer again.';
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

  ForgetInExplorer;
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
