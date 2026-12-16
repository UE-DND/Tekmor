#ifndef AppVersion
  #error AppVersion must be defined
#endif
#ifndef AppArch
  #error AppArch must be defined
#endif
#ifndef AppExe
  #error AppExe must be defined
#endif

#if AppArch == "arm64"
  #define ArchId "arm64"
#elif AppArch == "x64"
  #define ArchId "x64compatible"
#else
  #error AppArch must be x64 or arm64
#endif

[Setup]
AppId={{E652E25E-A004-4995-BD83-0CB75643124B}
AppName=Tekmor
AppVersion={#AppVersion}
AppPublisher=UE-DND
UninstallDisplayName=Tekmor
DefaultDirName={autopf}\Tekmor
DefaultGroupName=Tekmor
UninstallDisplayIcon={app}\tekmor-app.exe
ArchitecturesAllowed={#ArchId}
ArchitecturesInstallIn64BitMode={#ArchId}
PrivilegesRequired=admin
CloseApplications=yes
RestartApplications=yes
SetupIconFile=..\..\assets\icons\tekmor.ico
OutputDir={#OutputDir}
OutputBaseFilename=Tekmor-{#AppVersion}-windows-{#AppArch}-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
VersionInfoProductName=Tekmor
VersionInfoProductVersion={#AppVersion}
VersionInfoCompany=UE-DND
VersionInfoDescription=Tekmor STM32 Firmware Build, Flash, and Serial Workbench

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
; Bundled from https://github.com/jrsoftware/issrc/blob/is-6_7_1/Files/Languages/Unofficial/ChineseSimplified.isl
Name: "chinesesimp"; MessagesFile: "ChineseSimplified.isl"

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#AppExe}"; DestDir: "{app}"; DestName: "tekmor-app.exe"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Tekmor"; Filename: "{app}\tekmor-app.exe"
Name: "{autodesktop}\Tekmor"; Filename: "{app}\tekmor-app.exe"; Tasks: desktopicon

[Run]
Filename: "{app}\tekmor-app.exe"; Description: "{cm:LaunchProgram,Tekmor}"; Flags: postinstall nowait skipifsilent runasoriginaluser
; Only the in-app update opts into a silent relaunch.
Filename: "{app}\tekmor-app.exe"; Flags: nowait runasoriginaluser skipifnotsilent; Check: RelaunchAfterUpdate

[UninstallDelete]
; Also clean up a shortcut left by a previous install without a matching log entry.
Type: files; Name: "{autodesktop}\Tekmor.lnk"

[Code]
const
  ReparsePoint = $400;

function GetFileAttributes(Path: String): Cardinal;
  external 'GetFileAttributesW@kernel32.dll stdcall uninstallonly';

function RelaunchAfterUpdate: Boolean;
begin
  Result := ExpandConstant('{param:TEKMORRELAUNCH|0}') = '1';
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir, Toolchains: String;
begin
  if CurUninstallStep <> usPostUninstall then
    Exit;

  { Resolve the uninstalling account's profile at uninstall time. }
  DataDir := ExpandConstant('{localappdata}\Tekmor');
  Toolchains := DataDir + '\Toolchains';
  if DirExists(Toolchains) then
  begin
    if ((GetFileAttributes(DataDir) or GetFileAttributes(Toolchains)) and
        ReparsePoint) <> 0 then
      Log('Skipping redirected toolchain directory: ' + Toolchains)
    else if not DelTree(Toolchains, True, True, True) then
      Log('Failed to remove toolchain directory: ' + Toolchains);
  end;
end;
