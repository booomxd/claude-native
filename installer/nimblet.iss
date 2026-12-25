; Built by .github/workflows/release.yml: ISCC /DVersion=1.2.3 installer\nimblet.iss
#ifndef Version
  #error Pass the version with /DVersion=
#endif

[Setup]
AppId={{6B0B2C0E-5E0B-4C0A-9C64-3B5F2B0F7A11}
AppName=Nimblet
AppVersion={#Version}
AppPublisher=booomxd
AppPublisherURL=https://github.com/booomxd/nimblet
AppSupportURL=https://github.com/booomxd/nimblet/issues
VersionInfoVersion={#Version}
; For this user only, so Windows does not ask for an administrator.
PrivilegesRequired=lowest
DefaultDirName={autopf}\Nimblet
DisableProgramGroupPage=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
SourceDir=..
OutputDir=dist
OutputBaseFilename=nimblet-{#Version}-setup
SetupIconFile=assets\icon.ico
UninstallDisplayIcon={app}\nimblet.exe
WizardStyle=modern
Compression=lzma2
SolidCompression=yes

[Tasks]
Name: desktopicon; Description: "Create a desktop shortcut"; Flags: unchecked

[Files]
Source: "target\release\nimblet.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "LICENSE"; DestDir: "{app}"; Flags: ignoreversion
Source: "dist\THIRD-PARTY.txt"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Nimblet"; Filename: "{app}\nimblet.exe"
Name: "{autodesktop}\Nimblet"; Filename: "{app}\nimblet.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\nimblet.exe"; Description: "Open Nimblet"; Flags: nowait postinstall skipifsilent
