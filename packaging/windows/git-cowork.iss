; Inno Setup 6 script for the Windows installer. Not called directly:
; scripts/package-windows.ps1 stages the files and passes
;   iscc /DAppVersion=0.1.0 /DSourceDir=... /DOutputDir=... /DOutputName=... git-cowork.iss
;
; The installed tree is the one of the Linux packages (scripts/package.sh),
; which is where `git cowork open` looks for the app (crates/cli/src/open.rs):
;   {app}\bin\git-cowork.exe              the command line tool, on PATH, so `git cowork` works
;   {app}\lib\git-cowork\git-cowork.exe   the app (Start menu)
;
; Not signed: SmartScreen warns once ("More info" > "Run anyway").

#define AppName "git-cowork"
#define AppPublisher "crljn.labs"
#define AppUrl "https://github.com/crljnlabs/git-cowork-linux"
#define AppExe "{app}\lib\git-cowork\git-cowork.exe"

[Setup]
AppId={{DA3F121A-CEE3-47C1-A232-F911D19A933B}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppPublisherURL={#AppUrl}
AppSupportURL={#AppUrl}/issues
DefaultDirName={autopf}\{#AppName}
DisableProgramGroupPage=yes
OutputDir={#OutputDir}
OutputBaseFilename={#OutputName}
; SourcePath is this script's folder, wherever iscc was started.
SetupIconFile={#SourcePath}\git-cowork.ico
UninstallDisplayIcon={app}\git-cowork.ico
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
; Per user, in %LOCALAPPDATA%\Programs: no administrator needed.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; The PATH task below: running programs learn of it without a sign-out.
ChangesEnvironment=yes
; A running git-cowork is asked to close before its files are replaced.
CloseApplications=yes

[Tasks]
Name: "path"; Description: "Add the git cowork command to PATH"; GroupDescription: "Command line:"
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Shortcuts:"; Flags: unchecked

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "{#SourcePath}\git-cowork.ico"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{#AppExe}"; IconFilename: "{app}\git-cowork.ico"
Name: "{autodesktop}\{#AppName}"; Filename: "{#AppExe}"; IconFilename: "{app}\git-cowork.ico"; Tasks: desktopicon

[Run]
Filename: "{#AppExe}"; Description: "Start {#AppName}"; Flags: nowait postinstall skipifsilent

[Code]
// {app}\bin on the PATH of this user (or of the machine, when installed for
// all users), once; taken off again on uninstall.

function PathRoot: Integer;
begin
  if IsAdminInstallMode then
    Result := HKEY_LOCAL_MACHINE
  else
    Result := HKEY_CURRENT_USER;
end;

function PathKey: string;
begin
  if IsAdminInstallMode then
    Result := 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment'
  else
    Result := 'Environment';
end;

function BinDir: string;
begin
  Result := ExpandConstant('{app}\bin');
end;

// Where ";Dir;" is in ";Paths;", case-insensitive; 0 when it isn't.
function FindDir(Paths, Dir: string): Integer;
begin
  Result := Pos(';' + Uppercase(Dir) + ';', ';' + Uppercase(Paths) + ';');
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Paths: string;
begin
  if (CurStep = ssPostInstall) and WizardIsTaskSelected('path') then
  begin
    if not RegQueryStringValue(PathRoot, PathKey, 'Path', Paths) then
      Paths := '';
    if FindDir(Paths, BinDir) = 0 then
    begin
      if (Paths <> '') and (Copy(Paths, Length(Paths), 1) <> ';') then
        Paths := Paths + ';';
      RegWriteExpandStringValue(PathRoot, PathKey, 'Path', Paths + BinDir);
    end;
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  Paths: string;
  P: Integer;
begin
  if (CurUninstallStep = usPostUninstall) and RegQueryStringValue(PathRoot, PathKey, 'Path', Paths) then
  begin
    P := FindDir(Paths, BinDir);
    if P > 0 then
    begin
      // In ";Paths;" drop ";Dir", then the outer semicolons.
      Paths := ';' + Paths + ';';
      Delete(Paths, P, Length(BinDir) + 1);
      Paths := Copy(Paths, 2, Length(Paths) - 2);
      RegWriteExpandStringValue(PathRoot, PathKey, 'Path', Paths);
    end;
  end;
end;
