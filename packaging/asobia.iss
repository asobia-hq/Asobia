; Inno Setup 6. The release workflow supplies the checked bundle and version.
; Use the engine version. The ISCC launcher can have a zero file version.
; Inno Setup 6.3 introduced the x64compatible architecture name.
#if (Ver < 0x06030000) || (Ver >= 0x07000000)
  #error Expected Inno Setup 6.3 or later in the 6.x series
#endif

[Setup]
AppId=Asobia.Desktop
AppName=Asobia {#ReleaseName}
AppVerName=Asobia {#ReleaseName} {#AppVersion}
AppVersion={#AppVersion}
AppPublisher=Asobia
VersionInfoVersion={#AppVersion}.0
DefaultDirName={localappdata}\Programs\Asobia
UsePreviousAppDir=no
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
WizardStyle=modern
SetupIconFile=..\assets\logo\asobia.ico
UninstallDisplayIcon={app}\asobia-ui.exe
OutputBaseFilename=Asobia-{#AppVersion}-win64-Setup
Compression=lzma2
SolidCompression=yes
SetupMutex=Asobia.Desktop.Setup
CloseApplications=no
RestartApplications=no

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "ru"; MessagesFile: "compiler:Languages\Russian.isl"

[CustomMessages]
en.UnsafeFolder=I can't use this folder safely. Check that the Asobia program folder is empty or contains an existing installation, with no links.
ru.UnsafeFolder=Я не могу безопасно использовать эту папку. Проверь, что папка программы Asobia пуста или содержит установленную Asobia и в ней нет ссылок.
en.InUse=Close Asobia and wait for downloads to finish, then try again.
ru.InUse=Дождись завершения загрузок, закрой Asobia и попробуй снова.
en.RuntimeMissing=Asobia needs Microsoft Visual C++ v14 Redistributable (x64), version 14.44.35211.0 or later. Install or repair it using the Microsoft installer at this address.
ru.RuntimeMissing=Для Asobia нужен пакет Microsoft Visual C++ v14 Redistributable (x64) версии 14.44.35211.0 или новее. Установи или восстанови его через установщик Microsoft по этой ссылке.
en.OpenRuntime=Open the Microsoft download link in your browser?
ru.OpenRuntime=Открыть ссылку на скачивание с сайта Microsoft в браузере?
en.RuntimeRetry=After installing Visual C++, choose Retry to check again. If Windows needs to restart, close Setup and run it again after restarting.
ru.RuntimeRetry=После установки Visual C++ нажми "Повторить" для новой проверки. Если нужна перезагрузка, закрой мастер и запусти его снова после перезагрузки.
en.BrowserFailed=I couldn't open the browser. Open this address manually.
ru.BrowserFailed=Не удалось открыть браузер. Открой эту ссылку вручную.

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:AdditionalIcons}"; Flags: unchecked

[Files]
Source: "{#BundleDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs

[Icons]
Name: "{userprograms}\Asobia"; Filename: "{app}\asobia-ui.exe"; WorkingDir: "{app}"; Check: ShortcutFree('{userprograms}')
Name: "{userdesktop}\Asobia"; Filename: "{app}\asobia-ui.exe"; WorkingDir: "{app}"; Tasks: desktopicon; Check: ShortcutFree('{userdesktop}')

[Code]
const
  FileNotFound = 2;
  PathNotFound = 3;
  RuntimeUrl = 'https://aka.ms/vc14/vc_redist.x64.exe';

function AttributesOf(Name: String): Integer;
  external 'GetFileAttributesW@kernel32.dll stdcall';
// Inno Setup 6 runs the installer as a 32-bit process even in 64-bit install mode.
function OpenForWrite(Name: String; Access, Share, Security, Disposition, Flags, Template: LongWord): Integer;
  external 'CreateFileW@kernel32.dll stdcall';
function ReleaseFile(Handle: Integer): Boolean;
  external 'CloseHandle@kernel32.dll stdcall';

function ShortcutFree(Folder: String): Boolean;
begin
  Result := not FileOrDirExists(ExpandConstant(Folder) + '\Asobia.lnk');
end;

function PlainOrMissing(const Path: String): Boolean;
var
  Attr, Err: Integer;
begin
  Attr := AttributesOf(Path);
  if Attr = -1 then begin
    Err := DllGetLastError;
    Result := (Err = FileNotFound) or (Err = PathNotFound);
  end else
    Result := ((Attr and FILE_ATTRIBUTE_REPARSE_POINT) = 0) and
              ((Attr and FILE_ATTRIBUTE_DIRECTORY) <> 0);
end;

// Never follow junctions inside a previous installation. A first install
// must start with an empty folder, even when /DIR or /LOADINF is supplied.
function SafeTree(const Path: String; Owned: Boolean; Depth: Integer): Boolean;
var
  Entry: TFindRec;
begin
  Result := False;
  if Depth > 32 then Exit;
  if not FindFirst(Path + '\*', Entry) then Exit;
  try
    repeat
      if (Entry.Name <> '.') and (Entry.Name <> '..') then begin
        if (not Owned) or ((Entry.Attributes and FILE_ATTRIBUTE_REPARSE_POINT) <> 0) then Exit;
        if (Entry.Attributes and FILE_ATTRIBUTE_DIRECTORY) <> 0 then
          if not SafeTree(Path + '\' + Entry.Name, True, Depth + 1) then Exit;
      end;
    until not FindNext(Entry);
    Result := True;
  finally
    FindClose(Entry);
  end;
end;

// OPEN_EXISTING with write access detects mapped executables without changing them.
function Available(const Path: String): Boolean;
var
  Handle: Integer;
begin
  Result := True;
  if not FileExists(Path) then Exit;
  Handle := OpenForWrite(Path, $40000000, 7, 0, 3, 0, 0);
  Result := Handle <> -1;
  if Result then ReleaseFile(Handle);
end;

function CheckFolder(const Path: String; Owned: Boolean): String;
var
  Programs: String;
begin
  Result := CustomMessage('UnsafeFolder');
  Programs := ExpandConstant('{localappdata}\Programs');
  if CompareText(Path, Programs + '\Asobia') <> 0 then Exit;
  if not PlainOrMissing(Programs) or not PlainOrMissing(Path) then Exit;
  if DirExists(Path) then begin
    if not SafeTree(Path, Owned, 0) then Exit;
    Result := CustomMessage('InUse');
    if not Available(Path + '\asobia-ui.exe') or
       not Available(Path + '\asobia-daemon.exe') or
       not Available(Path + '\asobia-signin.exe') or
       not Available(Path + '\asobia-plugin-steam.exe') or
       not Available(Path + '\asobia-plugin-epic.exe') or
       not Available(Path + '\asobia.exe') then Exit;
  end;
  Result := '';
end;

// Inno Setup 6 runs as a 32-bit process. In 64-bit install mode GetPackedVersion
// disables WOW64 redirection around the read, so {sys} selects native System32.
function RuntimeFileReady(const Name: String): Boolean;
var
  Version: Int64;
begin
  Result := False;
  if not Is64BitInstallMode then Exit;
  Result := GetPackedVersion(ExpandConstant('{sys}\') + Name, Version);
  if Result then
    Result := ComparePackedVersion(Version, PackVersionComponents(14, 44, 35211, 0)) >= 0;
  if not Result then Log('Missing or outdated x64 runtime file: ' + Name);
end;

function RuntimeReady: Boolean;
begin
  Result := RuntimeFileReady('vcruntime140.dll') and
            RuntimeFileReady('vcruntime140_1.dll') and
            RuntimeFileReady('msvcp140.dll') and
            RuntimeFileReady('msvcp140_1.dll') and
            RuntimeFileReady('msvcp140_2.dll') and
            RuntimeFileReady('concrt140.dll');
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  ErrorCode: Integer;
  Opened: Boolean;
begin
  // Repeat the destination and file lock checks after any manual install.
  repeat
    Result := CheckFolder(WizardDirValue,
      CompareText(GetPreviousData('InstallRoot', ''), WizardDirValue) = 0);
    if Result <> '' then Exit;
    if RuntimeReady then Exit;

    Result := CustomMessage('RuntimeMissing') + #13#10 + RuntimeUrl;
    if WizardSilent then Exit;
    if MsgBox(Result + #13#10#13#10 + CustomMessage('OpenRuntime'),
        mbConfirmation, MB_YESNO or MB_DEFBUTTON2) <> IDYES then Exit;
    try
      Opened := ShellExecAsOriginalUser('open', RuntimeUrl, '', '',
        SW_SHOWNORMAL, ewNoWait, ErrorCode);
    except
      Opened := False;
    end;
    if not Opened then
      MsgBox(CustomMessage('BrowserFailed') + #13#10 + RuntimeUrl, mbError, MB_OK);
  until MsgBox(CustomMessage('RuntimeRetry'), mbInformation, MB_RETRYCANCEL) <> IDRETRY;
end;

procedure RegisterPreviousData(PreviousDataKey: Integer);
begin
  SetPreviousData(PreviousDataKey, 'InstallRoot', WizardDirValue);
end;

function InitializeUninstall: Boolean;
var
  Problem: String;
begin
  Problem := CheckFolder(ExpandConstant('{app}'), True);
  Result := Problem = '';
  if not Result then SuppressibleMsgBox(Problem, mbError, MB_OK, IDOK);
end;
