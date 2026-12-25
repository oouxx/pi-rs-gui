#ifndef AppVersion
#define AppVersion "0.0.0"
#endif
#ifndef SourceExe
#define SourceExe "target\\release\\pi-rs-gui.exe"
#endif
#ifndef SourceIcon
#define SourceIcon "icons\\icon.ico"
#endif
#ifndef OutputDir
#define OutputDir "dist"
#endif
#ifndef ArchSuffix
#define ArchSuffix "x64"
#endif
#ifndef ArchAllowed
#define ArchAllowed "x64compatible"
#endif
#ifndef ArchInstall
#define ArchInstall "x64compatible"
#endif

[Setup]
AppId={{3F4A0D8E-7C62-4D5B-9A11-2F4E9C1B6A70}
AppName=pi-rs-gui
AppVersion={#AppVersion}
AppVerName=pi-rs-gui {#AppVersion}
AppPublisher=oouxx
DefaultDirName={localappdata}\Programs\pi-rs-gui
DefaultGroupName=pi-rs-gui
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
OutputDir={#OutputDir}
OutputBaseFilename=pi-rs-gui_{#AppVersion}_{#ArchSuffix}-setup
SetupIconFile={#SourceIcon}
UninstallDisplayIcon={app}\pi-rs-gui.exe
Compression=lzma
SolidCompression=yes
WizardStyle=modern
CloseApplications=yes
RestartApplications=no
ArchitecturesAllowed={#ArchAllowed}
ArchitecturesInstallIn64BitMode={#ArchInstall}

[Tasks]
Name: "desktopicon"; Description: "Create a desktop shortcut"; GroupDescription: "Additional icons:"; Flags: unchecked

[Files]
Source: "{#SourceExe}"; DestDir: "{app}"; DestName: "pi-rs-gui.exe"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\pi-rs-gui"; Filename: "{app}\pi-rs-gui.exe"
Name: "{autodesktop}\pi-rs-gui"; Filename: "{app}\pi-rs-gui.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\pi-rs-gui.exe"; Description: "Launch pi-rs-gui"; Flags: nowait
