; Unsigned per-user installer. Build: ISCC /DAppVersion=1.7.1 /DSourceDir=<dir with ddc-app.exe, ddc.exe, docs> /DOutDir=<out> ddc.iss
#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#ifndef SourceDir
  #define SourceDir "."
#endif
#ifndef OutDir
  #define OutDir "."
#endif

[Setup]
AppId={{6F1D2B7A-3C4E-4B8A-9D52-0DC0F5E1A7C3}
AppName=OpenConstructionDesign
AppVersion={#AppVersion}
AppPublisher=DataDrivenConstruction
AppPublisherURL=https://github.com/datadrivenconstruction/OpenConstructionDesign
DefaultDirName={autopf}\OpenConstructionDesign
DefaultGroupName=OpenConstructionDesign
DisableProgramGroupPage=yes
; per-user by default (no admin); the dialog lets the user choose all-users
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog commandline
OutputDir={#OutDir}
OutputBaseFilename=OpenConstructionDesign-{#AppVersion}-windows-x64-setup
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
Compression=lzma2
SolidCompression=yes
UninstallDisplayName=OpenConstructionDesign
UninstallDisplayIcon={app}\ddc-app.exe
ChangesAssociations=yes
WizardStyle=modern

[Tasks]
Name: desktopicon; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"
Name: assoc; Description: "Open .ddc project files with OpenConstructionDesign"; GroupDescription: "File associations:"

[Files]
Source: "{#SourceDir}\ddc-app.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\ddc.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#SourceDir}\dxcompiler.dll"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#SourceDir}\LICENSE"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#SourceDir}\NOTICE"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#SourceDir}\AGENTS.md"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#SourceDir}\README.md"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#SourceDir}\THIRD_PARTY_LICENSES.txt"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist
Source: "{#SourceDir}\DATA_LICENSES.md"; DestDir: "{app}"; Flags: ignoreversion skipifsourcedoesntexist

[Icons]
Name: "{autoprograms}\OpenConstructionDesign"; Filename: "{app}\ddc-app.exe"
Name: "{autoprograms}\Uninstall OpenConstructionDesign"; Filename: "{uninstallexe}"
Name: "{userdesktop}\OpenConstructionDesign"; Filename: "{app}\ddc-app.exe"; Tasks: desktopicon; Check: not IsAdminInstallMode
Name: "{commondesktop}\OpenConstructionDesign"; Filename: "{app}\ddc-app.exe"; Tasks: desktopicon; Check: IsAdminInstallMode

[Registry]
Root: HKA; Subkey: "Software\Classes\.ddc"; ValueType: string; ValueData: "OpenConstructionDesign.Project"; Flags: uninsdeletevalue uninsdeletekeyifempty; Tasks: assoc
Root: HKA; Subkey: "Software\Classes\OpenConstructionDesign.Project"; ValueType: string; ValueData: "OpenConstructionDesign project"; Flags: uninsdeletekey; Tasks: assoc
Root: HKA; Subkey: "Software\Classes\OpenConstructionDesign.Project\DefaultIcon"; ValueType: string; ValueData: "{app}\ddc-app.exe,0"; Tasks: assoc
Root: HKA; Subkey: "Software\Classes\OpenConstructionDesign.Project\shell\open\command"; ValueType: string; ValueData: """{app}\ddc-app.exe"" ""%1"""; Tasks: assoc

[Run]
Filename: "{app}\ddc-app.exe"; Description: "{cm:LaunchProgram,OpenConstructionDesign}"; Flags: nowait postinstall skipifsilent
