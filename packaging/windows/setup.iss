; FreeRealmsRevival-Setup-x64.exe: a friendly wizard around FreeRealmsRevival-x64.msi (Inno Setup 6.7).
; It installs nothing itself. The package inside does, so both files give the same install and the
; same single uninstall entry. Built by build.ps1, which passes Version, Msi, ProductCode and Out.
#define Name "Free Realms Revival"

[Setup]
AppId=FreeRealmsRevivalSetup
AppName={#Name}
AppVersion={#Version}
AppVerName={#Name} {#Version}
AppPublisher=Free Realms Revival (unofficial fan project)
AppPublisherURL=https://github.com/Thomasc33/free-realms-revival
VersionInfoVersion={#Version}
VersionInfoDescription={#Name} Setup (unofficial fan project)
VersionInfoProductName={#Name}
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
MinVersion=10.0
CreateAppDir=no
Uninstallable=no
DisableWelcomePage=no
DisableProgramGroupPage=yes
LicenseFile=..\..\LICENSE
InfoBeforeFile=notice.txt
SetupIconFile=..\icon\icon.ico
WizardStyle=modern
WizardImageFile=art\setup-side.png
WizardSmallImageFile=art\setup-corner.png
OutputDir={#Out}
OutputBaseFilename=FreeRealmsRevival-Setup-x64
; The package inside is already compressed.
Compression=none

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"

[Messages]
WelcomeLabel1=Welcome to {#Name}
WelcomeLabel2=An unofficial fan project that brings Free Realms back.%n%nThis installs the launcher, version {#Version}, for your Windows account. No administrator password is needed.%n%nNot affiliated with Daybreak Game Company or Sony.
WizardInfoBefore=Before you install
InfoBeforeLabel=An unofficial fan project. Please read this first.
FinishedLabelNoIcons={#Name} is in your Start menu. The first time you press Play, the launcher downloads the game.%n%nTo remove it later: Settings, Apps, {#Name}. Your saves are kept.
FinishedLabel={#Name} is in your Start menu. The first time you press Play, the launcher downloads the game.%n%nTo remove it later: Settings, Apps, {#Name}. Your saves are kept.

[Tasks]
Name: "desktop"; Description: "Put a shortcut on the desktop"

[Files]
Source: "{#Msi}"; DestName: "FreeRealmsRevival-x64.msi"; Flags: dontcopy

[Run]
Filename: "{localappdata}\Programs\{#Name}\osfr-launcher.exe"; WorkingDir: "{localappdata}\Programs\{#Name}"; Description: "Start {#Name} now"; Flags: postinstall nowait skipifsilent

[Code]
function MsiQueryProductState(Product: String): Integer;
  external 'MsiQueryProductStateW@msi.dll stdcall';

{ Windows refuses write access to the file of a running program. }
function LauncherRunning(): Boolean;
var
  Exe: String;
begin
  Exe := ExpandConstant('{localappdata}\Programs\{#Name}\osfr-launcher.exe');
  Result := False;
  if FileExists(Exe) then
    try
      TFileStream.Create(Exe, fmOpenReadWrite or fmShareDenyNone).Free;
    except
      Result := True;
    end;
end;

{ A text returned here stops Setup and is shown to the player. }
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Args, Log: String;
  Code: Integer;
begin
  Result := '';
  while LauncherRunning() do
    if SuppressibleMsgBox('The launcher is running. Close it (and the game), then choose Retry.',
        mbError, MB_RETRYCANCEL, IDCANCEL) = IDCANCEL then
    begin
      Result := 'The launcher is still running. Close it, then run Setup again.';
      Exit;
    end;

  ExtractTemporaryFile('FreeRealmsRevival-x64.msi');
  Log := ExpandConstant('{%TEMP}\FreeRealmsRevival-Setup.log');
  Args := '/i "' + ExpandConstant('{tmp}\FreeRealmsRevival-x64.msi') + '" /qn /norestart /l*v "' + Log + '"';
  { 5 = this very package is already installed: put its files back. }
  if MsiQueryProductState('{#ProductCode}') = 5 then
    Args := Args + ' REINSTALL=Launcher';
  if WizardIsTaskSelected('desktop') then
    Args := Args + ' ADDLOCAL=Launcher,DesktopShortcut'
  else
    Args := Args + ' ADDLOCAL=Launcher REMOVE=DesktopShortcut';

  if not Exec(ExpandConstant('{sys}\msiexec.exe'), Args, '', SW_HIDE, ewWaitUntilTerminated, Code) then
    Result := 'Windows Installer did not start: ' + SysErrorMessage(Code)
  else if Code = 3010 then
    NeedsRestart := False { the old launcher file goes at the next restart; nothing to wait for }
  else if Code = 1638 then
    Result := 'Another version is already installed. Uninstall it in Settings, Apps first. Your saves are kept.'
  else if Code <> 0 then
    Result := 'Windows Installer stopped with code ' + IntToStr(Code) + ': ' + SysErrorMessage(Code) + #13#10#13#10 +
      'If a newer version is installed, you do not need this one. Details: ' + Log;
end;
