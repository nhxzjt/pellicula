; Windows installer, built with Inno Setup 6:
;
;   ISCC /DVersion=0.5.0 /DPrograms=C:\path\to\target\release installer\pellicula.iss
;
; Installs for the current user only, so it needs no administrator rights,
; and puts the folder on that user's PATH. Uninstalling undoes both.

#ifndef Version
  #error Give the version with /DVersion=...
#endif
#ifndef Programs
  #error Give the folder of the built programs with /DPrograms=...
#endif

[Setup]
AppId={{F0E42ABD-0C36-4592-B6A2-4BF2F9495A44}
AppName=Pellicula
AppVersion={#Version}
AppPublisher=nhxzjt
AppPublisherURL=https://github.com/nhxzjt/pellicula
DefaultDirName={autopf}\Pellicula
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; curl and tar, which tools.ps1 uses, came with version 1809.
MinVersion=10.0.17763
ChangesEnvironment=yes
UninstallDisplayIcon={app}\pellicula-gui.exe
WizardStyle=modern
Compression=lzma2
SolidCompression=yes

[Tasks]
Name: "tools"; Description: "Download FFmpeg, yt-dlp and Deno if this computer lacks them (up to 190 MB)"

[Messages]
FinishedLabel=Pellicula is installed.%n%nIn a terminal: open a new window and type pellicula.%nAs an app: start Pellicula from the Start menu, or type pellicula -i.
FinishedLabelNoIcons=Pellicula is installed.%n%nOpen a new terminal window and type pellicula, or pellicula -i for the app.

[Files]
Source: "{#Programs}\pellicula.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "{#Programs}\pellicula-gui.exe"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\README.md"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE-MIT"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\LICENSE-APACHE"; DestDir: "{app}"; Flags: ignoreversion
Source: "..\crates\pellicula-gui\assets\LICENSE-LeagueSpartan.txt"; DestDir: "{app}"; Flags: ignoreversion
Source: "tools.ps1"; DestDir: "{app}"; Flags: ignoreversion

[Icons]
Name: "{autoprograms}\Pellicula"; Filename: "{app}\pellicula-gui.exe"

; What tools.ps1 may have put there.
[UninstallDelete]
Type: files; Name: "{app}\ffmpeg.exe"
Type: files; Name: "{app}\ffprobe.exe"
Type: files; Name: "{app}\yt-dlp.exe"
Type: files; Name: "{app}\deno.exe"

[Code]
function SameFolder(A, B: string): Boolean;
begin
  Result := CompareText(RemoveBackslashUnlessRoot(Trim(A)), RemoveBackslashUnlessRoot(Trim(B))) = 0;
end;

{ List without Folder. The other entries keep their order and spelling. }
function Without(List, Folder: string): string;
var
  Stop: Integer;
  Item: string;
begin
  Result := '';
  while List <> '' do begin
    Stop := Pos(';', List);
    if Stop = 0 then
      Stop := Length(List) + 1;
    Item := Copy(List, 1, Stop - 1);
    Delete(List, 1, Stop);
    if not SameFolder(Item, Folder) then
      Result := Result + Item + ';';
  end;
  if Result <> '' then
    Delete(Result, Length(Result), 1);
end;

{ Put Folder at the end of the user's PATH, or take it out. }
procedure ChangePath(Folder: string; Wanted: Boolean);
var
  Old, New: string;
begin
  Old := '';
  if RegValueExists(HKEY_CURRENT_USER, 'Environment', 'Path') then
    if not RegQueryStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', Old) then begin
      { Never replace a value that could not be read. }
      Log('PATH cannot be read and is left as it is');
      Exit;
    end;
  New := Without(Old, Folder);
  if Wanted then begin
    if New <> '' then
      New := New + ';';
    New := New + Folder;
  end;
  if New <> Old then
    if not RegWriteExpandStringValue(HKEY_CURRENT_USER, 'Environment', 'Path', New) then
      Log('PATH cannot be written');
end;

procedure GetTools(Folder: string);
var
  Code: Integer;
  Done: Boolean;
begin
  WizardForm.StatusLabel.Caption := 'Downloading FFmpeg, yt-dlp and Deno...';
  Done := Exec(ExpandConstant('{sys}\WindowsPowerShell\v1.0\powershell.exe'),
    '-NoProfile -ExecutionPolicy Bypass -File "' + Folder + '\tools.ps1" -Into "' + Folder + '"',
    '', SW_SHOWNORMAL, ewWaitUntilTerminated, Code);
  if not Done or (Code <> 0) then
    SuppressibleMsgBox('FFmpeg, yt-dlp or Deno could not be downloaded. Check the connection and ' +
      'run this installer again.', mbError, MB_OK, IDOK);
end;

procedure CurStepChanged(CurStep: TSetupStep);
begin
  if CurStep = ssPostInstall then begin
    ChangePath(ExpandConstant('{app}'), True);
    if WizardIsTaskSelected('tools') then
      GetTools(ExpandConstant('{app}'));
  end;
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
begin
  if CurUninstallStep = usPostUninstall then
    ChangePath(ExpandConstant('{app}'), False);
end;
