; Inno Setup 6.3 or newer: a one-click installer for Platoon of Zeroes 2.
;
; From the unpacked Windows zip, whose copy of this file knows the version:
;     iscc poz2.iss
; From the repository:
;     iscc /DAppVersion=0.90.0 /DStageDir=C:\path\to\unpacked\zip packaging\windows\poz2.iss
;
; Installs for the current user, without administrator rights: the game writes
; coh2_path.txt and its updates beside itself. Packs no Company of Heroes 2 file: [Files]
; names every file it takes.

#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef StageDir
  #define StageDir SourcePath
#endif
#define AppName "Platoon of Zeroes 2"
#define AppUrl "https://github.com/platoon-of-zeroes-2/poz2"

[Setup]
; Never change AppId: Windows knows an update by it.
AppId={{6E0B7C52-3C1D-4B7E-9A55-0C2F6B1D8E90}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher=Platoon of Zeroes 2 contributors
AppPublisherURL={#AppUrl}
AppSupportURL={#AppUrl}/issues
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0
LicenseFile={#StageDir}\LICENSE.txt
OutputDir={#StageDir}\..
OutputBaseFilename=poz2-{#AppVersion}-windows-x86_64-setup
Compression=lzma2/max
SolidCompression=yes
WizardStyle=modern
UninstallDisplayIcon={app}\poz2-client.exe

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"

[Files]
Source: "{#StageDir}\poz2-client.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\poz2.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\README-WINDOWS.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\LICENSE.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#StageDir}\OFL-Barlow.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\poz2-client.exe"; Parameters: "--menu"; WorkingDir: "{app}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\poz2-client.exe"; Parameters: "--menu"; WorkingDir: "{app}"; Tasks: desktopicon

[Run]
Filename: "{app}\poz2-client.exe"; Parameters: "--menu"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent
