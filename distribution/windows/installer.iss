#ifndef AppVersion
  #error AppVersion must be defined
#endif
#ifndef AppArch
  #error AppArch must be defined
#endif
#ifndef AppExe
  #error AppExe must be defined
#endif
#ifndef CliExe
  #error CliExe must be defined
#endif
#ifndef CliShim
  #error CliShim must be defined
#endif

#if AppArch == "arm64"
  #define ArchId "arm64"
#elif AppArch == "x64"
  #define ArchId "x64compatible"
#else
  #error AppArch must be x64 or arm64
#endif

[Setup]
AppId={{7F1AB7E8-8D35-46E8-B390-B204F25F8CAC}}
AppName=Ochetos
AppVersion={#AppVersion}
AppPublisher=UE-DND
UninstallDisplayName=Ochetos
DefaultDirName={autopf}\Ochetos
DefaultGroupName=Ochetos
UninstallDisplayIcon={app}\ochetos-app.exe
ArchitecturesAllowed={#ArchId}
ArchitecturesInstallIn64BitMode={#ArchId}
PrivilegesRequired=admin
ChangesEnvironment=yes
CloseApplications=yes
RestartApplications=yes
SetupIconFile=..\..\assets\icons\ochetos.ico
OutputDir={#OutputDir}
OutputBaseFilename=Ochetos-{#AppVersion}-windows-{#AppArch}-setup
Compression=lzma2
SolidCompression=yes
WizardStyle=modern
VersionInfoProductName=Ochetos
VersionInfoProductVersion={#AppVersion}
VersionInfoCompany=UE-DND
VersionInfoDescription=Ochetos STM32 Firmware Build, Flash, and Serial Workbench

[Languages]
Name: "english"; MessagesFile: "compiler:Default.isl"
; Bundled from https://github.com/jrsoftware/issrc/blob/is-6_7_1/Files/Languages/Unofficial/ChineseSimplified.isl
Name: "chinesesimp"; MessagesFile: "ChineseSimplified.isl"

[CustomMessages]
english.AddToPath=Add ochetos to PATH (requires restarting your terminal)
chinesesimp.AddToPath=将 ochetos 添加到 PATH（需重启终端生效）
english.InstallSkill=Install the Ochetos Agent Skill for the current user
chinesesimp.InstallSkill=为当前用户安装 Ochetos Agent Skill

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked
Name: "addtopath"; Description: "{cm:AddToPath}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: checkablealone
Name: "addtopath\skill"; Description: "{cm:InstallSkill}"; Flags: unchecked

[Files]
Source: "{#AppExe}"; DestDir: "{app}"; DestName: "ochetos-app.exe"; Flags: ignoreversion
Source: "{#CliExe}"; DestDir: "{app}\bin"; DestName: "ochetos.exe"; Flags: ignoreversion
Source: "{#CliShim}"; DestDir: "{app}\bin"; DestName: "ochetos"; Flags: ignoreversion

[Registry]
; PrivilegesRequired=admin writes HKLM so standard users who elevate via UAC still receive PATH.
Root: HKLM; Subkey: "SYSTEM\CurrentControlSet\Control\Session Manager\Environment"; ValueType: expandsz; ValueName: "Path"; ValueData: "{code:AddToPath|{app}\bin}"; Tasks: addtopath; Check: not RelaunchAfterUpdate and NeedsAddToPath(ExpandConstant('{app}\bin'))

[Icons]
Name: "{autoprograms}\Ochetos"; Filename: "{app}\ochetos-app.exe"
Name: "{autodesktop}\Ochetos"; Filename: "{app}\ochetos-app.exe"; Tasks: desktopicon

[Run]
; In-app updates preserve live PATH and Skill choices, even when Setup remembers older tasks.
Filename: "{app}\bin\ochetos.exe"; Parameters: "skill install --force"; Tasks: addtopath\skill; Check: not RelaunchAfterUpdate; Flags: runhidden runasoriginaluser waituntilterminated
Filename: "{app}\ochetos-app.exe"; Description: "{cm:LaunchProgram,Ochetos}"; Flags: postinstall nowait skipifsilent runasoriginaluser
; Only the in-app update opts into a silent relaunch.
Filename: "{app}\ochetos-app.exe"; Flags: nowait runasoriginaluser skipifnotsilent; Check: RelaunchAfterUpdate

[UninstallDelete]
; Also clean up a shortcut left by a previous install without a matching log entry.
Type: files; Name: "{autodesktop}\Ochetos.lnk"

[Code]
const
  ReparsePoint = $400;
  EnvKey = 'SYSTEM\CurrentControlSet\Control\Session Manager\Environment';

var
  CleanInteractiveProfile: Boolean;

function GetFileAttributes(Path: String): Cardinal;
  external 'GetFileAttributesW@kernel32.dll stdcall uninstallonly';

procedure SplitPathEntries(var Dest: TArrayOfString; Text: String);
var
  Idx, Sep: Integer;
begin
  Idx := 0;
  SetArrayLength(Dest, 0);
  while Length(Text) > 0 do
  begin
    Sep := Pos(';', Text);
    SetArrayLength(Dest, Idx + 1);
    if Sep > 0 then
    begin
      Dest[Idx] := Copy(Text, 1, Sep - 1);
      Text := Copy(Text, Sep + 1, Length(Text));
    end
    else
    begin
      Dest[Idx] := Text;
      Text := '';
    end;
    Idx := Idx + 1;
  end;
end;

function NormalizeDir(Path: String): String;
begin
  Result := Trim(Path);
  while (Length(Result) > 3) and (Result[Length(Result)] = '\') do
    Delete(Result, Length(Result), 1);
end;

function NeedsAddToPath(TargetDir: String): Boolean;
var
  OrigPath, NormalizedTarget: String;
  Parts: TArrayOfString;
  I: Integer;
begin
  if not RegQueryStringValue(HKLM, EnvKey, 'Path', OrigPath) then
  begin
    Result := True;
    Exit;
  end;
  NormalizedTarget := NormalizeDir(TargetDir);
  SplitPathEntries(Parts, OrigPath);
  for I := 0 to GetArrayLength(Parts) - 1 do
  begin
    if CompareText(NormalizeDir(Parts[I]), NormalizedTarget) = 0 then
    begin
      Result := False;
      Exit;
    end;
  end;
  Result := True;
end;

function AddToPath(TargetDir: String): String;
var
  OrigPath: String;
begin
  if not RegQueryStringValue(HKLM, EnvKey, 'Path', OrigPath) or (Length(Trim(OrigPath)) = 0) then
    Result := TargetDir
  else if OrigPath[Length(OrigPath)] = ';' then
    Result := OrigPath + TargetDir
  else
    Result := OrigPath + ';' + TargetDir;
end;

procedure RemoveFromSystemPath(TargetDir: String);
var
  OrigPath, NewPath, Entry, NormalizedTarget: String;
  Parts: TArrayOfString;
  I: Integer;
  Removed: Boolean;
begin
  if not RegQueryStringValue(HKLM, EnvKey, 'Path', OrigPath) then
    Exit;
  NormalizedTarget := NormalizeDir(TargetDir);
  SplitPathEntries(Parts, OrigPath);
  NewPath := '';
  Removed := False;
  for I := 0 to GetArrayLength(Parts) - 1 do
  begin
    Entry := NormalizeDir(Parts[I]);
    if (Length(Entry) > 0) and (CompareText(Entry, NormalizedTarget) = 0) then
    begin
      Removed := True;
    end
    else
    begin
      if Length(NewPath) > 0 then
        NewPath := NewPath + ';';
      NewPath := NewPath + Parts[I];
    end;
  end;
  if Removed then
    RegWriteExpandStringValue(HKLM, EnvKey, 'Path', NewPath);
end;

function RelaunchAfterUpdate: Boolean;
begin
  Result := ExpandConstant('{param:OCHETOSRELAUNCH|0}') = '1';
end;

function HasReparsePoint(Path: String): Boolean;
begin
  Result := (GetFileAttributes(Path) and ReparsePoint) <> 0;
end;

procedure RemoveManagedSkill;
var
  ProfileDir, AgentsDir, SkillsDir, SkillDir, RefsDir: String;
begin
  ProfileDir := GetEnv('USERPROFILE');
  if Length(ProfileDir) = 0 then
    Exit;
  AgentsDir := ProfileDir + '\.agents';
  SkillsDir := AgentsDir + '\skills';
  SkillDir := SkillsDir + '\ochetos';
  RefsDir := SkillDir + '\references';
  if not DirExists(SkillDir) then
    Exit;
  if HasReparsePoint(AgentsDir) or HasReparsePoint(SkillsDir) or
     HasReparsePoint(SkillDir) or (DirExists(RefsDir) and HasReparsePoint(RefsDir)) then
  begin
    Log('Skipping redirected Agent Skill directory: ' + SkillDir);
    Exit;
  end;
  if FileExists(SkillDir + '\SKILL.md') then
    DeleteFile(SkillDir + '\SKILL.md');
  if FileExists(RefsDir + '\cli-contract.md') then
    DeleteFile(RefsDir + '\cli-contract.md');
  if DirExists(RefsDir) then
    RemoveDir(RefsDir);
  RemoveDir(SkillDir);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  DataDir, Toolchains: String;
  ExitCode: Integer;
begin
  if CurUninstallStep = usUninstall then
  begin
    { Run before file removal. Never use the elevated account as a fallback. }
    CleanInteractiveProfile := Exec(ExpandConstant('{app}\ochetos-app.exe'),
      '--check-interactive-profile', '', SW_HIDE, ewWaitUntilTerminated, ExitCode)
      and (ExitCode = 0);
    Exit;
  end;
  if CurUninstallStep <> usPostUninstall then
    Exit;

  RemoveFromSystemPath(ExpandConstant('{app}\bin'));
  if not CleanInteractiveProfile then
  begin
    Log('Skipping user cleanup because the interactive profile could not be verified.');
    Exit;
  end;
  RemoveManagedSkill;

  { Resolve the uninstalling account's profile at uninstall time. }
  DataDir := ExpandConstant('{localappdata}\Ochetos');
  Toolchains := DataDir + '\Toolchains';
  if DirExists(Toolchains) then
  begin
    if HasReparsePoint(DataDir) or HasReparsePoint(Toolchains) then
      Log('Skipping redirected toolchain directory: ' + Toolchains)
    else if not DelTree(Toolchains, True, True, True) then
      Log('Failed to remove toolchain directory: ' + Toolchains);
  end;
end;
