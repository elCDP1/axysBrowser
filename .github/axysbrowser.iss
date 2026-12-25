; axysBrowser Windows installer (Inno Setup 7.1.1).
;
; Compiled by .github/package-windows.sh from the same verified staging
; directory that becomes the portable ZIP: one payload list, no second DLL
; checklist. The installer registers axysBrowser as a *candidate* under the
; documented Default Programs model (HKCU\Software\RegisteredApplications +
; Capabilities + application-specific ProgIDs). It never writes UserChoice and
; never tries to make itself the default silently: Windows keeps that choice
; in Settings > Default apps.
;
; Per-user only: PrivilegesRequired=lowest, no HKLM writes, default location
; %LOCALAPPDATA%\Programs\axysBrowser. The standard Inno wizard pages are kept:
; Welcome, License Agreement, Destination, Start Menu folder, Tasks, Ready,
; Installing and Completed (with optional launch of axysBrowser).

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef StageDir
  #define StageDir "stage"
#endif
#ifndef OutputDir
  #define OutputDir "."
#endif
#ifndef OutputName
  #define OutputName "axysbrowser-windows-x64-setup"
#endif
#ifndef LicenseFile
  #define LicenseFile "..\LICENSE"
#endif

[Setup]
AppId={{8F7D0C1E-3A4B-4F6E-9C2D-5B7A9E1F4C3A}
AppName=axysBrowser
AppVersion={#AppVersion}
AppVerName=axysBrowser {#AppVersion}
AppPublisher=CDP
AppPublisherURL=https://github.com/elCDP1/axysBrowser
AppSupportURL=https://github.com/elCDP1/axysBrowser
AppUpdatesURL=https://github.com/elCDP1/axysBrowser
AppComments=Lightweight, privacy-focused web browser (GTK4 + Servo).
VersionInfoDescription=axysBrowser {#AppVersion} Setup
VersionInfoProductName=axysBrowser
VersionInfoProductVersion={#AppVersion}
DefaultDirName={localappdata}\Programs\axysBrowser
DefaultGroupName=axysBrowser
DisableProgramGroupPage=yes
DisableWelcomePage=no
DisableDirPage=no
AllowNoIcons=yes
PrivilegesRequired=lowest
ChangesAssociations=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
LicenseFile={#LicenseFile}
OutputDir={#OutputDir}
OutputBaseFilename={#OutputName}
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
ShowLanguageDialog=auto
UninstallDisplayIcon={app}\axysbrowser.exe
UninstallDisplayName=axysBrowser {#AppVersion}
CloseApplications=yes
RestartApplications=no
UsePreviousAppDir=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
Name: "spanish"; MessagesFile: "compiler:Languages\Spanish.isl"

[CustomMessages]
english.TaskStartMenu=Create a Start Menu shortcut
english.TaskDesktopIcon=Create a Desktop shortcut
english.LaunchProgram=Launch axysBrowser
english.OpenDefaultApps=Open Windows Default Apps settings to choose axysBrowser as your default browser
spanish.TaskStartMenu=Crear un acceso directo en el menu Inicio
spanish.TaskDesktopIcon=Crear un acceso directo en el escritorio
spanish.LaunchProgram=Iniciar axysBrowser
spanish.OpenDefaultApps=Abrir la configuracion de aplicaciones predeterminadas de Windows para elegir axysBrowser como navegador predeterminado

[Tasks]
Name: "startmenuicon"; Description: "{cm:TaskStartMenu}"; GroupDescription: "{cm:AdditionalIcons}"
Name: "desktopicon"; Description: "{cm:TaskDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#StageDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{userprograms}\axysBrowser"; Filename: "{app}\axysbrowser.exe"; WorkingDir: "{app}"; IconFilename: "{app}\axysbrowser.exe"; Tasks: startmenuicon
Name: "{userdesktop}\axysBrowser"; Filename: "{app}\axysbrowser.exe"; WorkingDir: "{app}"; IconFilename: "{app}\axysbrowser.exe"; Tasks: desktopicon

[Registry]
; Application identity and Default Programs candidate registration (per-user).
Root: HKCU; Subkey: "Software\axysBrowser"; ValueType: string; ValueName: "InstallDir"; ValueData: "{app}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\axysBrowser"; ValueType: string; ValueName: "Version"; ValueData: "{#AppVersion}"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\RegisteredApplications"; ValueType: string; ValueName: "axysBrowser"; ValueData: "Software\axysBrowser\Capabilities"; Flags: uninsdeletevalue
Root: HKCU; Subkey: "Software\axysBrowser\Capabilities"; ValueType: string; ValueName: "ApplicationName"; ValueData: "axysBrowser"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\axysBrowser\Capabilities"; ValueType: string; ValueName: "ApplicationDescription"; ValueData: "Lightweight, privacy-focused web browser"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\axysBrowser\Capabilities"; ValueType: string; ValueName: "ApplicationIcon"; ValueData: "{app}\axysbrowser.exe,0"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\axysBrowser\Capabilities\URLAssociations"; ValueType: string; ValueName: "http"; ValueData: "axysBrowserURL"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\axysBrowser\Capabilities\URLAssociations"; ValueType: string; ValueName: "https"; ValueData: "axysBrowserURL"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\axysBrowser\Capabilities\FileAssociations"; ValueType: string; ValueName: ".htm"; ValueData: "axysBrowserHTML"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\axysBrowser\Capabilities\FileAssociations"; ValueType: string; ValueName: ".html"; ValueData: "axysBrowserHTML"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\axysBrowser\Capabilities\FileAssociations"; ValueType: string; ValueName: ".xhtml"; ValueData: "axysBrowserHTML"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\axysBrowser\Capabilities\FileAssociations"; ValueType: string; ValueName: ".xht"; ValueData: "axysBrowserHTML"; Flags: uninsdeletekey
; Application-specific ProgIDs. The command quotes the installed executable
; and passes the URL or file name as %1.
Root: HKCU; Subkey: "Software\Classes\axysBrowserURL"; ValueType: string; ValueName: ""; ValueData: "axysBrowser URL"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\axysBrowserURL"; ValueType: string; ValueName: "URL Protocol"; ValueData: ""; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\axysBrowserURL\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\axysbrowser.exe,0"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\axysBrowserURL\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\axysbrowser.exe"" ""%1"""; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\axysBrowserHTML"; ValueType: string; ValueName: ""; ValueData: "axysBrowser HTML Document"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\axysBrowserHTML\DefaultIcon"; ValueType: string; ValueName: ""; ValueData: "{app}\axysbrowser.exe,0"; Flags: uninsdeletekey
Root: HKCU; Subkey: "Software\Classes\axysBrowserHTML\shell\open\command"; ValueType: string; ValueName: ""; ValueData: """{app}\axysbrowser.exe"" ""%1"""; Flags: uninsdeletekey

[Run]
Filename: "{app}\axysbrowser.exe"; Description: "{cm:LaunchProgram,axysBrowser}"; Flags: nowait postinstall skipifsilent
; Windows 11 understands the app-specific Default Apps URI. Older Windows
; versions ignore the registeredAppUser parameter, so they get the generic
; Default Apps page where axysBrowser is listed as a browser candidate.
Filename: "ms-settings:defaultapps?registeredAppUser=axysBrowser"; Description: "{cm:OpenDefaultApps}"; Flags: shellexec postinstall nowait skipifsilent unchecked; Check: IsWindows11OrNewer
Filename: "ms-settings:defaultapps"; Description: "{cm:OpenDefaultApps}"; Flags: shellexec postinstall nowait skipifsilent unchecked; Check: IsWindows10OrOlder

[Code]
procedure SHChangeNotify(wEventId: Integer; uFlags: Cardinal; dwItem1, dwItem2: Integer); external 'SHChangeNotify@shell32.dll stdcall';

function IsWindows11OrNewer(): Boolean;
var
  Version: TWindowsVersion;
begin
  { Read the running OS build only; the installer writes exclusively to HKCU. }
  GetWindowsVersionEx(Version);
  Result := (Version.Major > 10) or ((Version.Major = 10) and (Version.Build >= 22000));
end;

function IsWindows10OrOlder(): Boolean;
begin
  Result := not IsWindows11OrNewer();
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then
    SHChangeNotify($08000000, $0000, 0, 0);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    SHChangeNotify($08000000, $0000, 0, 0);
end;
