; The installer (D39, D40). Build from the repository's root, after
; `cargo build --release -p wyndow`:
;
;   ISCC.exe /DVersion=0.1.0 packaging\installer\wyndow.iss
;
; It writes dist\wyndow-<version>-x64-setup.exe.

#ifndef Version
  #error Pass the version: /DVersion=x.y.z
#endif

; Never change: upgrades and winget find the installed copy by it.
#define Id "{D8FEF3F2-CF85-4A34-A179-29005F50F511}"
#define Root "..\.."
; VersionInfoVersion takes only numbers: "1.0.0-rc.1" is 1.0.0 there.
#define NumericVersion Pos("-", Version) > 0 ? Copy(Version, 1, Pos("-", Version) - 1) : Version

[Setup]
; A leading brace is written twice.
AppId={{#Id}
AppName=Wyndow
AppVersion={#Version}
AppVerName=Wyndow {#Version}
AppPublisher=fmgoliveira
AppPublisherURL=https://github.com/fmgoliveira/wyndow
AppSupportURL=https://github.com/fmgoliveira/wyndow/issues
AppUpdatesURL=https://github.com/fmgoliveira/wyndow/releases
VersionInfoVersion={#NumericVersion}
LicenseFile={#Root}\LICENSE
SetupIconFile={#Root}\crates\wyndow\assets\wyndow.ico
UninstallDisplayIcon={app}\wyndow.exe
OutputDir={#Root}\dist
OutputBaseFilename=wyndow-{#Version}-x64-setup
PrivilegesRequired=lowest
DefaultDirName={autopf}\Wyndow
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22631
WizardStyle=modern
Compression=lzma2
SolidCompression=yes
ChangesEnvironment=yes
; The Restart Manager could kill Wyndow, which would leave windows hidden.
; StopWyndow asks it to exit instead.
CloseApplications=no

[Tasks]
Name: addtopath; Description: "Add wyndow to PATH, for the command line"

[Files]
Source: "{#Root}\target\release\wyndow.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Root}\docs\examples\config.yaml"; DestDir: "{app}"; DestName: "config.example.yaml"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Wyndow"; Filename: "{app}\wyndow.exe"

[Registry]
Root: HKCU; Subkey: "Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{olddata};{app}"; Tasks: addtopath; Check: NotOnPath

[Run]
; After an upgrade, silent or not, put back the Wyndow that was stopped.
Filename: "{app}\wyndow.exe"; Flags: nowait; Check: WasStopped
; Off by default: starting it tiles every open window.
Filename: "{app}\wyndow.exe"; Description: "Start Wyndow"; Flags: nowait postinstall skipifsilent unchecked; Check: not WasStopped

[Code]
const
  Mutex = 'Local\wyndow';
  RunKey = 'Software\Microsoft\Windows\CurrentVersion\Run';
  Busy = 'Wyndow is still running. Exit it from its tray icon, then try again.';

var
  Stopped: Boolean;

function WasStopped: Boolean;
begin
  Result := Stopped;
end;

{ Asks the running instance to exit, which puts every window back, and waits
  up to five seconds. True once none is running. }
function StopWyndow: Boolean;
var
  Code, Tries: Integer;
begin
  if CheckForMutexes(Mutex) then
  begin
    Exec(ExpandConstant('{app}\wyndow.exe'), 'command wm-exit', '', SW_HIDE,
      ewWaitUntilTerminated, Code);
    Tries := 0;
    while CheckForMutexes(Mutex) and (Tries < 50) do
    begin
      Sleep(100);
      Tries := Tries + 1;
    end;
  end;
  Result := not CheckForMutexes(Mutex);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  { A copy that runs from somewhere else does not hold the installed file. }
  if FileExists(ExpandConstant('{app}\wyndow.exe')) and CheckForMutexes(Mutex) then
  begin
    if StopWyndow then
      Stopped := True
    else
      Result := Busy;
  end;
end;

function PathValue: String;
begin
  if not RegQueryStringValue(HKCU, 'Environment', 'Path', Result) then
    Result := '';
end;

function NotOnPath: Boolean;
begin
  Result := Pos(';' + Uppercase(ExpandConstant('{app}')) + ';',
    ';' + Uppercase(PathValue) + ';') = 0;
end;

procedure RemoveFromPath;
var
  Value, Entry: String;
  At: Integer;
begin
  Value := ';' + PathValue + ';';
  Entry := ';' + ExpandConstant('{app}') + ';';
  At := Pos(Uppercase(Entry), Uppercase(Value));
  if At = 0 then
    Exit;
  Delete(Value, At, Length(Entry) - 1);
  { Drop the two separators added above. }
  Delete(Value, 1, 1);
  Delete(Value, Length(Value), 1);
  RegWriteExpandStringValue(HKCU, 'Environment', 'Path', Value);
end;

function InitializeUninstall: Boolean;
begin
  Result := StopWyndow;
  if not Result then
    SuppressibleMsgBox(Busy, mbError, MB_OK, IDOK);
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
var
  Command: String;
begin
  if Step <> usPostUninstall then
    Exit;
  RemoveFromPath;
  { Start with Windows, only if it names this copy. }
  if RegQueryStringValue(HKCU, RunKey, 'Wyndow', Command) then
    if CompareText(Command, '"' + ExpandConstant('{app}\wyndow.exe') + '"') = 0 then
      RegDeleteValue(HKCU, RunKey, 'Wyndow');
end;
