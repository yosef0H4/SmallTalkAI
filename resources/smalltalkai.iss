#ifndef SmallTalkAIVersion
  #error "Pass /DSmallTalkAIVersion from Cargo.toml through the distribution builder"
#endif
[Setup]
AppId={{E0408A3D-8B8B-42ED-B9E2-65D5C1F4282C}
AppName=SmallTalkAI
AppVersion={#SmallTalkAIVersion}
AppPublisher=SmallTalkAI
DefaultDirName={localappdata}\Programs\SmallTalkAI
DefaultGroupName=SmallTalkAI
DisableProgramGroupPage=yes
DisableDirPage=no
UsePreviousAppDir=no
UsePreviousGroup=no
OutputDir=dist
OutputBaseFilename=smalltalkai-setup
#ifdef Quick
Compression=zip/1
SolidCompression=no
#else
Compression=lzma2
SolidCompression=yes
#endif
WizardStyle=modern
PrivilegesRequired=lowest
UninstallDisplayName=SmallTalkAI
UninstallDisplayIcon={app}\runtime\icons\smalltalkai.ico
SetupIconFile=smalltalkai-portable\runtime\icons\smalltalkai.ico
LicenseFile=smalltalkai-portable\LICENSE

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional shortcuts:"; Flags: unchecked
Name: "startup"; Description: "Launch SmallTalkAI when I sign in"; GroupDescription: "Startup options:"; Flags: unchecked

[Files]
Source: "smalltalkai-portable\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\SmallTalkAI"; Filename: "{app}\SmallTalkAI.exe"; WorkingDir: "{app}"; IconFilename: "{app}\runtime\icons\smalltalkai.ico"
Name: "{autodesktop}\SmallTalkAI"; Filename: "{app}\SmallTalkAI.exe"; WorkingDir: "{app}"; IconFilename: "{app}\runtime\icons\smalltalkai.ico"; Tasks: desktopicon
Name: "{userstartup}\SmallTalkAI"; Filename: "{app}\SmallTalkAI.exe"; Parameters: "--background"; WorkingDir: "{app}"; IconFilename: "{app}\runtime\icons\smalltalkai.ico"; Tasks: startup; BeforeInstall: SaveStartupPreference

[Run]
; Windows checks a program it has never seen the first time it starts, which can
; take half a minute. Starting each one here keeps that wait out of the first
; dictation or reading after an update.
Filename: "{app}\runtime\smalltalkai-capture.exe"; Parameters: "--help"; WorkingDir: "{app}\runtime"; Flags: runhidden nowait
Filename: "{app}\runtime\smalltalkai-ctl.exe"; Parameters: "--help"; WorkingDir: "{app}\runtime"; Flags: runhidden nowait
Filename: "{app}\runtime\smalltalkai-settings.exe"; Parameters: "--help"; WorkingDir: "{app}\runtime"; Flags: runhidden nowait
Filename: "{app}\runtime\smalltalkai-infer.exe"; Parameters: "--help"; WorkingDir: "{app}\runtime"; Flags: runhidden nowait
Filename: "{app}\runtime\smalltalkai-reader.exe"; Parameters: "--help"; WorkingDir: "{app}\runtime"; Flags: runhidden nowait
Filename: "{app}\runtime\smalltalkai-readerctl.exe"; Parameters: "--help"; WorkingDir: "{app}\runtime"; Flags: runhidden nowait
Filename: "{app}\runtime\smalltalkai-tts.exe"; Parameters: "--help"; WorkingDir: "{app}\runtime"; Flags: runhidden nowait
Filename: "{app}\runtime\smalltalkai-ocr.exe"; Parameters: "--help"; WorkingDir: "{app}\runtime"; Flags: runhidden nowait
Filename: "{app}\SmallTalkAI.exe"; WorkingDir: "{app}"; Description: "Launch SmallTalkAI"; Flags: postinstall nowait skipifsilent

[Code]
// Only the switch in Settings needs this, so a mistake here does not stop the installation.
procedure SaveStartupPreference;
var
  ResultCode: Integer;
begin
  if not Exec(ExpandConstant('{app}\runtime\smalltalkai-ctl.exe'),
      'settings set "{\"changes\":{\"general.start_at_login\":true}}"', ExpandConstant('{app}\runtime'),
      SW_HIDE, ewWaitUntilTerminated, ResultCode) then
    Log('Could not start the SmallTalkAI configuration tool: ' + SysErrorMessage(ResultCode))
  else if ResultCode <> 0 then
    Log('Could not save Start at login (exit code ' + IntToStr(ResultCode) + ').');
end;
