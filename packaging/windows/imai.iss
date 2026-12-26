; SPDX-FileCopyrightText: 2026 Varun Marimuthu
; SPDX-License-Identifier: GPL-3.0-or-later
;
; The Windows installer of Imai 2 (Inno Setup 6): the program, ONNX Runtime and every model, so
; nothing is downloaded. Built by .github/workflows/installer.yml, which first puts the folder
; together with tools/make_offline_package.py:
;
;   ISCC /DVersion=2.0.0-beta.1 /DNumeric=2.0.0.0 /DSource=C:\path\Imai /DArt=C:\path\art imai.iss
;
; Imai 2 stands beside Imai 1.x: another AppId, folder and menu entry.

#ifndef Version
  #error "Version is missing: pass /DVersion=…"
#endif

[Setup]
AppId={{3B0B5C1E-6E5B-4B8A-9C55-6C0E2A7D4F21}
AppName=Imai 2
AppVersion={#Version}
AppVerName=Imai {#Version}
AppPublisher=Varun Marimuthu
AppPublisherURL=https://github.com/varunmarimuthu-alt/imai
AppSupportURL=https://github.com/varunmarimuthu-alt/imai/issues
VersionInfoVersion={#Numeric}
VersionInfoDescription=Imai Setup
DefaultDirName={autopf}\Imai 2
DisableProgramGroupPage=yes
; For the user alone, without an administrator, unless they choose otherwise.
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog commandline
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; Windows 10 of May 2019, the first with DirectML.
MinVersion=10.0.18362
OutputDir=out
OutputBaseFilename=Imai-Setup-{#Version}-x64
SetupIconFile=..\..\assets\brand\app-icon\imai.ico
UninstallDisplayIcon={app}\imai.exe
UninstallDisplayName=Imai {#Version}
WizardStyle=modern
WizardImageFile={#Art}\large-164.bmp,{#Art}\large-328.bmp
WizardSmallImageFile={#Art}\small-55.bmp,{#Art}\small-110.bmp
LicenseFile=..\..\LICENSE.txt
Compression=lzma2/normal
SolidCompression=no
; The program is closed before its files are replaced.
CloseApplications=yes
RestartApplications=no
ChangesAssociations=no

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"

[Tasks]
Name: "desktopicon"; Description: "Create a &desktop shortcut"; GroupDescription: "Shortcuts:"
Name: "contextmenu"; Description: "Add ""Cull with Imai 2"" to the right-click menu of folders and cards"; GroupDescription: "File Explorer:"

; A model of an earlier version is not left beside the new ones.
[InstallDelete]
Type: files; Name: "{app}\models\*"

[Files]
; The models hardly get smaller, and unpacking them would only take longer.
Source: "{#Source}\models\*.onnx"; DestDir: "{app}\models"; Flags: ignoreversion nocompression
Source: "{#Source}\models\search\*.onnx"; DestDir: "{app}\models\search"; Flags: ignoreversion nocompression
Source: "{#Source}\models\*.npy"; DestDir: "{app}\models"; Flags: ignoreversion nocompression
Source: "{#Source}\*"; DestDir: "{app}"; Excludes: "*.onnx,*.npy"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\Imai 2"; Filename: "{app}\imai.exe"; Comment: "Cull RAW photos fast"
Name: "{autodesktop}\Imai 2"; Filename: "{app}\imai.exe"; Tasks: desktopicon

[Registry]
Root: HKA; Subkey: "Software\Classes\Directory\shell\Imai2"; ValueType: string; ValueName: ""; ValueData: "Cull with Imai 2"; Tasks: contextmenu; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Directory\shell\Imai2"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\imai.exe"",0"; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\Directory\shell\Imai2\command"; ValueType: string; ValueName: ""; ValueData: """{app}\imai.exe"" ""%1"""; Tasks: contextmenu
; A card is a drive. The dot keeps "E:\" from ending in \", which would be read as a quote.
Root: HKA; Subkey: "Software\Classes\Drive\shell\Imai2"; ValueType: string; ValueName: ""; ValueData: "Cull with Imai 2"; Tasks: contextmenu; Flags: uninsdeletekey
Root: HKA; Subkey: "Software\Classes\Drive\shell\Imai2"; ValueType: string; ValueName: "Icon"; ValueData: """{app}\imai.exe"",0"; Tasks: contextmenu
Root: HKA; Subkey: "Software\Classes\Drive\shell\Imai2\command"; ValueType: string; ValueName: ""; ValueData: """{app}\imai.exe"" ""%1."""; Tasks: contextmenu

[Run]
Filename: "{app}\imai.exe"; Description: "Start Imai now"; Flags: nowait postinstall skipifsilent

; The report of "Check my photos". Settings, marks and logs live elsewhere and are kept.
[UninstallDelete]
Type: files; Name: "{app}\report.txt"
