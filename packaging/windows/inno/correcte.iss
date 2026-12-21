[Setup]
AppId={{0498AD60-9D53-4AD4-8E79-CB3160667B6B}
AppName=Correcte
AppVersion={#AppVersion}
AppPublisher=Correcte
ArchitecturesAllowed=x64os
ArchitecturesInstallIn64BitMode=x64os
PrivilegesRequired=lowest
DefaultDirName={localappdata}\Programs\Correcte
DisableDirPage=yes
DisableProgramGroupPage=yes
UsePreviousAppDir=yes
CloseApplications=no
RestartApplications=no
UninstallDisplayIcon={app}\correcte.exe
OutputBaseFilename=Correcte-Setup-{#AppVersion}-x86_64
Compression=lzma2
SolidCompression=yes

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; Flags: unchecked

[Files]
Source: "{#BundleDirectory}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{userprograms}\Correcte"; Filename: "{app}\correcte.exe"; WorkingDir: "{app}"; Check: ShortcutMissing('{userprograms}\Correcte.lnk')
Name: "{userdesktop}\Correcte"; Filename: "{app}\correcte.exe"; WorkingDir: "{app}"; Tasks: desktopicon; Check: ShortcutMissing('{userdesktop}\Correcte.lnk')

[UninstallDelete]
Type: files; Name: "{app}\engine-dlls.pending"
Type: files; Name: "{app}\engine-dlls.pending.tmp"

[Code]
const
  Alphanumeric = 'ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789';
  MoveReplaceExisting = $1;
  MoveWriteThrough = $8;

var
  PreviousEngineDlls: TArrayOfString;
  CleanupFailed: Boolean;

function ShortcutMissing(const FileName: String): Boolean;
begin
  { Keep the shortcut's user-defined keyboard binding across updates. }
  Result := not FileExists(ExpandConstant(FileName));
end;

function CreateFileW(FileName: String; DesiredAccess, ShareMode, Security, Disposition, Flags, Template: LongWord): THandle;
  external 'CreateFileW@kernel32.dll stdcall';
function CloseHandle(Handle: THandle): Boolean;
  external 'CloseHandle@kernel32.dll stdcall';
function FlushFileBuffers(Handle: THandle): Boolean;
  external 'FlushFileBuffers@kernel32.dll stdcall';
function MoveFileExW(const ExistingName, NewName: String; Flags: LongWord): Boolean;
  external 'MoveFileExW@kernel32.dll stdcall';

function ExecutableInUse(const FileName: String): Boolean;
var
  Handle: THandle;
begin
  Result := False;
  if not FileExists(FileName) then
    Exit;
  { An executable mapped by a running process cannot be opened for writing. }
  Handle := CreateFileW(FileName, $40000000, 0, 0, 3, 0, 0);
  Result := Handle = THandle(-1);
  if not Result then
    CloseHandle(Handle);
end;

function IsDllBasename(const Name: String): Boolean;
var
  I: Integer;
begin
  Result := False;
  if (Length(Name) <= 4) or (CompareText(ExtractFileExt(Name), '.dll') <> 0) then
    Exit;
  if Pos(Copy(Name, 1, 1), Alphanumeric) = 0 then
    Exit;
  for I := 2 to Length(Name) do
    if Pos(Copy(Name, I, 1), Alphanumeric + '_-.') = 0 then
      Exit;
  Result := True;
end;

function IsEngineDll(const Name: String): Boolean;
begin
  Result := IsDllBasename(Name) or (CompareText(Name, 'backends/ggml-vulkan.dll') = 0);
end;

function ContainsDll(const Dlls: TArrayOfString; const Name: String): Boolean;
var
  I: Integer;
begin
  Result := True;
  for I := 0 to GetArrayLength(Dlls) - 1 do
    if CompareText(Dlls[I], Name) = 0 then
      Exit;
  Result := False;
end;

function ReadPreviousInventory(const FileName: String): Boolean;
var
  Names: TArrayOfString;
  Name: String;
  I, Count: Integer;
begin
  Result := True;
  if not FileExists(FileName) then
    Exit;
  Result := LoadStringsFromFile(FileName, Names);
  if not Result then
    Exit;
  for I := 0 to GetArrayLength(Names) - 1 do
  begin
    Name := Names[I];
    if IsEngineDll(Name) and not ContainsDll(PreviousEngineDlls, Name) then
    begin
      Count := GetArrayLength(PreviousEngineDlls);
      SetArrayLength(PreviousEngineDlls, Count + 1);
      PreviousEngineDlls[Count] := Name;
    end;
  end;
end;

function SavePendingInventory(const Pending, Temporary: String): Boolean;
var
  Handle: THandle;
  Flushed: Boolean;
begin
  Result := False;
  if FileExists(Temporary) and not DeleteFile(Temporary) then
    Exit;
  if not SaveStringsToFile(Temporary, PreviousEngineDlls, False) then
    Exit;
  Handle := CreateFileW(Temporary, $40000000, 0, 0, 3, 0, 0);
  if Handle = THandle(-1) then
    Exit;
  Flushed := FlushFileBuffers(Handle);
  CloseHandle(Handle);
  if Flushed then
    Result := MoveFileExW(Temporary, Pending, MoveReplaceExisting or MoveWriteThrough);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Pending: String;
begin
  Result := '';
  while ExecutableInUse(ExpandConstant('{app}\correcte.exe')) or
        ExecutableInUse(ExpandConstant('{app}\llama-server.exe')) do
  begin
    Result := 'Close Correcte and its local correction engine before continuing.';
    if WizardSilent then
    begin
      Log(Result);
      Exit;
    end;
    if MsgBox(Result, mbError, MB_RETRYCANCEL) <> IDRETRY then
      Exit;
    Result := '';
  end;
  Pending := ExpandConstant('{app}\engine-dlls.pending');
  SetArrayLength(PreviousEngineDlls, 0);
  if not ReadPreviousInventory(Pending) or
     not ReadPreviousInventory(ExpandConstant('{app}\engine-dlls.txt')) then
    Result := 'Could not read the previous engine DLL inventory.'
  else if GetArrayLength(PreviousEngineDlls) > 0 then
    { Keep the prior DLL ownership record even if Setup stops after copying files. }
    if not SavePendingInventory(Pending, Pending + '.tmp') then
      Result := 'Could not save the pending engine DLL inventory.';
end;

procedure ReportCleanupFailure(const Details: String);
begin
  CleanupFailed := True;
  Log(Details);
  SuppressibleMsgBox(Details + ' Run Setup again after resolving the error.', mbError, MB_OK, IDOK);
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  InstalledEngineDlls: TArrayOfString;
  I: Integer;
  Name, FileName, Pending: String;
begin
  if (CurStep <> ssPostInstall) or (GetArrayLength(PreviousEngineDlls) = 0) then
    Exit;
  if not LoadStringsFromFile(ExpandConstant('{app}\engine-dlls.txt'), InstalledEngineDlls) or
     (GetArrayLength(InstalledEngineDlls) = 0) then
  begin
    ReportCleanupFailure('Could not read the installed engine DLL inventory.');
    Exit;
  end;
  for I := 0 to GetArrayLength(PreviousEngineDlls) - 1 do
  begin
    Name := PreviousEngineDlls[I];
    if IsEngineDll(Name) and not ContainsDll(InstalledEngineDlls, Name) then
    begin
      FileName := ExpandConstant('{app}\') + Name;
      if FileExists(FileName) and not DeleteFile(FileName) then
      begin
        ReportCleanupFailure('Could not remove obsolete engine DLL: ' + FileName);
        Exit;
      end;
    end;
  end;
  Pending := ExpandConstant('{app}\engine-dlls.pending');
  if not DeleteFile(Pending) then
    ReportCleanupFailure('Could not remove the pending engine DLL inventory.');
end;

function GetCustomSetupExitCode: Integer;
begin
  Result := 0;
  if CleanupFailed then
    Result := 20;
end;
