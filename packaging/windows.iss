; Build with packaging/desktop.py from the verified ZIP payload.
[Setup]
AppId=io.github.xjfyt.TermFerry
AppName=TermFerry
AppVersion={#AppVersion}
AppPublisher=TermFerry
AppPublisherURL=https://github.com/xjfyt/TermFerry
VersionInfoVersion={#FileVersion}
ArchitecturesAllowed={#TargetArch}
ArchitecturesInstallIn64BitMode={#TargetArch}
MinVersion=10.0
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\TermFerry
DisableProgramGroupPage=yes
WizardStyle=modern dynamic
SetupIconFile={#Payload}\TermFerry.ico
UninstallDisplayIcon={app}\TermFerry.exe
Compression=lzma2
SolidCompression=yes
RestartApplications=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "zh"; MessagesFile: "compiler:Languages\ChineseSimplified.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#Payload}\*"; DestDir: "{app}"; Flags: replacesameversion

[Icons]
Name: "{userprograms}\TermFerry"; Filename: "{app}\TermFerry.exe"
Name: "{userdesktop}\TermFerry"; Filename: "{app}\TermFerry.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\TermFerry.exe"; Description: "{cm:LaunchProgram,TermFerry}"; Flags: nowait postinstall skipifsilent
