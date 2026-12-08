; Inno Setup 6 script for Imai.  Build the app first (pyinstaller), then:
;   "C:\Program Files (x86)\Inno Setup 6\ISCC.exe" packaging\installer.iss
#define AppName      "Imai"
#define AppVersion   "1.0.0"
#define AppPublisher "Varun Marimuthu"
#define AppExe       "Imai.exe"

[Setup]
AppId={{6C1E3A52-9B7D-4F38-A1E4-2D7B9C0F5E81}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher={#AppPublisher}
AppCopyright=(c) {#AppPublisher}
VersionInfoVersion={#AppVersion}
VersionInfoDescription={#AppName} Setup
DefaultDirName={autopf}\{#AppName}
DisableDirPage=no
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
; lets you choose "install for me only" (no admin) or "for all users"
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
OutputDir=..\dist\installer
OutputBaseFilename=Imai-Setup-{#AppVersion}-x64
SetupIconFile=..\assets\icons\imai.ico
UninstallDisplayIcon={app}\{#AppExe}
UninstallDisplayName={#AppName} {#AppVersion}
WizardStyle=modern
WizardImageFile=..\assets\branding\wizard-164.bmp,..\assets\branding\wizard-328.bmp
WizardSmallImageFile=..\assets\branding\wizard-small-55.bmp,..\assets\branding\wizard-small-110.bmp
LicenseFile=..\LICENSE.txt
Compression=lzma2/max
SolidCompression=yes
CloseApplications=yes

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Shortcuts:"
Name: "contextmenu"; Description: "Add ""Cull with Imai"" to the right-click menu of folders"; GroupDescription: "Explorer integration:"

[Files]
Source: "..\dist\Imai\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs
Source: "..\LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\NOTICE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; DestName: "README.txt"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\{#AppName}"; Filename: "{app}\{#AppExe}"; Comment: "Cull RAW photos fast"
Name: "{autoprograms}\{#AppName} - Uninstall"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Registry]
; right-click a folder -> Cull with Imai
Root: HKA; Subkey: "Software\Classes\Directory\shell\Imai"; ValueType: string; ValueName: ""; ValueData: "Cull with Imai"; Tasks: contextmenu; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Directory\shell\Imai"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\{#AppExe}"",0"; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\Imai\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%1"""; Tasks: contextmenu
; right-click inside an open folder's background
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\Imai"; ValueType: string; ValueName: ""; ValueData: "Cull this folder with Imai"; Tasks: contextmenu; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\Imai"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\{#AppExe}"",0"; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\Directory\Background\shell\Imai\command"; ValueType: string; ValueName: ""; ValueData: """{app}\{#AppExe}"" ""%V"""; Tasks: contextmenu
; settings written by the app itself (removed on uninstall)
Root: HKCU; Subkey: "Software\Imai"; Flags: uninsdeletekeyifempty dontcreatekey

[Run]
Filename: "{app}\{#AppExe}"; Description: "Launch {#AppName} now"; Flags: nowait postinstall skipifsilent
