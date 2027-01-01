; Raylith's Windows setup (Inno Setup 6), which `cargo xtask build` makes on Windows:
;   iscc /DVersion=26.53.30 /DFrom=<the folder with the app> /DTo=<where the setup goes> /DName=<its name> raylith.iss
; For you alone: no administrator, in %LOCALAPPDATA%\Programs\Raylith Editor, with a place
; in the Start menu and an uninstaller. An update is this same setup, run quietly.
;
; An update (native/src/updates.rs) passes two things:
;   /waitfor=<pid>   the Raylith that's closing: its files can't be replaced before it has
;   /relaunch=<exe>  what to open afterwards, whether it worked or not

[Setup]
AppId={{0E5B5B0B-6C0F-4B0E-9C39-7E1D5D1B7A52}
AppName=Raylith Editor
AppVersion={#Version}
AppVerName=Raylith Editor {#Version}
AppPublisher=kaioker
AppPublisherURL=https://github.com/kaioker/raylith
DefaultDirName={autopf}\Raylith Editor
DisableProgramGroupPage=yes
DisableDirPage=auto
PrivilegesRequired=lowest
MinVersion=10.0.17763
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
CloseApplications=yes
RestartApplications=no
SetupIconFile=..\native\resources\icon.ico
UninstallDisplayIcon={app}\raylith.exe
UninstallDisplayName=Raylith Editor
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
OutputDir={#To}
OutputBaseFilename={#Name}

[Tasks]
Name: "desktopicon"; Description: "Put Raylith Editor on the desktop"; Flags: unchecked

[InstallDelete]
; an update brings every helper anew: leave none of the old ones behind
Type: filesandordirs; Name: "{app}\remote"

[Files]
Source: "{#From}\*"; DestDir: "{app}"; Flags: recursesubdirs createallsubdirs ignoreversion

[Icons]
Name: "{autoprograms}\Raylith Editor"; Filename: "{app}\raylith.exe"; Comment: "Coding agents on the machines your code lives on"
Name: "{autodesktop}\Raylith Editor"; Filename: "{app}\raylith.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\raylith.exe"; Description: "Open Raylith Editor"; Flags: nowait postinstall skipifsilent

[Code]
const
  SYNCHRONIZE = $00100000;
  PATIENCE = 30000; { ms }

function OpenProcess(Access: DWORD; Inherit: BOOL; Pid: DWORD): THandle; external 'OpenProcess@kernel32.dll stdcall';
function WaitForSingleObject(Handle: THandle; Time: DWORD): DWORD; external 'WaitForSingleObject@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): BOOL; external 'CloseHandle@kernel32.dll stdcall';

function InitializeSetup: Boolean;
var
  Raylith: THandle;
begin
  Raylith := OpenProcess(SYNCHRONIZE, False, StrToIntDef(ExpandConstant('{param:waitfor|0}'), 0));
  if Raylith <> 0 then begin
    WaitForSingleObject(Raylith, PATIENCE);
    CloseHandle(Raylith);
    Sleep(500); { its raylithd leaves right after it }
  end;
  Result := True;
end;

procedure DeinitializeSetup;
var
  Exe: String;
  Code: Integer;
begin
  Exe := ExpandConstant('{param:relaunch|}');
  if Exe <> '' then
    Exec(Exe, '', '', SW_SHOWNORMAL, ewNoWait, Code);
end;
