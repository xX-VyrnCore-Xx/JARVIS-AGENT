; JARVIS for Windows - Inno Setup installer (free, https://jrsoftware.org/isinfo.php).
; Built by build-installer.ps1, which publishes the self-contained app, generates the icon and wizard images and passes:
;   /DAppVersion=x.y.z  /DSourceDir=<publish folder>  /DAssetsDir=<icon + wizard images>  /DOutputDir=<folder>  /DOutputName=<file>
#ifndef AppVersion
  #define AppVersion "0.0.0"
#endif
#define AppName "JARVIS"
#define AppExe "Jarvis.App.exe"
#define AppMutexName "JarvisAppSingleInstance"

[Setup]
; Fixed identity: the same GUID makes an upgrade replace the previous install instead of installing next to it.
AppId={{6F3B8A52-4D1E-4C7A-9B0E-2A5C7D9E1F34}
AppName={#AppName}
AppVersion={#AppVersion}
AppVerName={#AppName} {#AppVersion}
AppPublisher=JARVIS
VersionInfoVersion={#AppVersion}
DefaultDirName={autopf}\JARVIS
DefaultGroupName=JARVIS
UninstallDisplayName={#AppName}
UninstallDisplayIcon={app}\{#AppExe}
SetupIconFile={#AssetsDir}\jarvis.ico
WizardImageFile={#AssetsDir}\wizard-side.bmp
WizardSmallImageFile={#AssetsDir}\wizard-small.bmp
WizardStyle=modern
OutputDir={#OutputDir}
OutputBaseFilename={#OutputName}
Compression=lzma2/max
SolidCompression=yes
; Per-user by default (no administrator rights, data and app under the user's profile); the wizard offers "for all users".
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
; The client needs Windows 11 (TLS 1.3 in SChannel): refuse older Windows instead of installing something that cannot connect.
MinVersion=10.0.22000
DisableProgramGroupPage=yes
DisableReadyPage=no
; Upgrade and uninstall: ask the running app to quit (see [Code]); Restart Manager is the second line of defence.
AppMutex={#AppMutexName}
CloseApplications=yes
RestartApplications=no
UsePreviousTasks=yes
SetupLogging=yes

[Languages]
Name: "italian"; MessagesFile: "compiler:Languages\Italian.isl"
Name: "english"; MessagesFile: "compiler:Default.isl"

[CustomMessages]
italian.TaskStartup=Avvia JARVIS all'accesso a Windows (resta nell'area di notifica)
italian.TaskGroup=Opzioni aggiuntive:
italian.PurgeData=Eliminare anche i dati locali di JARVIS (identità del dispositivo, cache delle conversazioni)?%n%nSe li elimini, questo computer dovrà essere associato di nuovo al Core.
italian.StopFailed=JARVIS è ancora in esecuzione e non si chiude. Chiudilo dall'icona nell'area di notifica (Esci da JARVIS) e riprova.
english.TaskStartup=Start JARVIS when I sign in to Windows (stays in the notification area)
english.TaskGroup=Additional options:
english.PurgeData=Also delete JARVIS' local data (device identity, conversation cache)?%n%nIf you delete it, this computer must be paired with the Core again.
english.StopFailed=JARVIS is still running and does not close. Quit it from the notification-area icon (Quit JARVIS) and try again.

[Tasks]
Name: "desktopicon"; Description: "{cm:CreateDesktopIcon}"; GroupDescription: "{cm:TaskGroup}"; Flags: unchecked
Name: "startup"; Description: "{cm:TaskStartup}"; GroupDescription: "{cm:TaskGroup}"; Flags: unchecked

[Files]
Source: "{#SourceDir}\*"; DestDir: "{app}"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{autoprograms}\JARVIS"; Filename: "{app}\{#AppExe}"
Name: "{autodesktop}\JARVIS"; Filename: "{app}\{#AppExe}"; Tasks: desktopicon

[Registry]
; Start with Windows, hidden in the notification area. Removed by the uninstaller (and by unticking the task on upgrade).
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueType: string; ValueName: "JARVIS"; ValueData: """{app}\{#AppExe}"" --background"; Tasks: startup; Flags: uninsdeletevalue
Root: HKA; Subkey: "Software\Microsoft\Windows\CurrentVersion\Run"; ValueName: "JARVIS"; Flags: deletevalue; Tasks: not startup

[Run]
Filename: "{app}\{#AppExe}"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent

[Code]
function IsAppRunning(): Boolean;
var
  code: Integer;
begin
  // `find` returns 0 when the image name is in the task list.
  Result := Exec(ExpandConstant('{sys}\cmd.exe'),
    '/C tasklist /FI "IMAGENAME eq {#AppExe}" /NH | find /I "{#AppExe}" >nul', '', SW_HIDE, ewWaitUntilTerminated, code)
    and (code = 0);
end;

procedure WaitForExit(seconds: Integer);
var
  i: Integer;
begin
  for i := 1 to seconds * 4 do
  begin
    if not IsAppRunning() then
      exit;
    Sleep(250);
  end;
end;

// Ends the resident app (it lives in the notification area, so closing its window does not end it).
// 1) politely: a second launch with --quit makes the resident instance shut down cleanly;
// 2) forcibly: taskkill of the whole process tree if it is still there after a few seconds.
function StopApp(installDir: String): Boolean;
var
  code: Integer;
begin
  if IsAppRunning() then
  begin
    if FileExists(installDir + '\{#AppExe}') then
      Exec(installDir + '\{#AppExe}', '--quit', '', SW_HIDE, ewNoWait, code);
    WaitForExit(8);
  end;
  if IsAppRunning() then
  begin
    Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /T /IM {#AppExe}', '', SW_HIDE, ewWaitUntilTerminated, code);
    WaitForExit(8);
  end;
  // The Core's private database outlives the app on purpose (pg_ctl detaches it): stop it before files are replaced.
  if FileExists(installDir + '\core\jarvis-core.exe') then
    Exec(installDir + '\core\jarvis-core.exe',
      'pg-stop --pg-bin "' + installDir + '\postgres\bin" --data-dir "' + ExpandConstant('{localappdata}') + '\Jarvis\pgdata"',
      '', SW_HIDE, ewWaitUntilTerminated, code);
  Result := not IsAppRunning();
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  Result := '';
  if not StopApp(ExpandConstant('{app}')) then
    Result := CustomMessage('StopFailed');
end;

function InitializeUninstall(): Boolean;
begin
  Result := StopApp(ExpandConstant('{app}'));
  if not Result then
    MsgBox(CustomMessage('StopFailed'), mbError, MB_OK);
end;

procedure CurUninstallStepChanged(CurUninstallStep: TUninstallStep);
var
  dataDir: String;
begin
  if CurUninstallStep = usPostUninstall then
  begin
    dataDir := ExpandConstant('{localappdata}\Jarvis');
    if DirExists(dataDir) then
    begin
      // Default is to keep the data; /PURGE=1 on a silent uninstall removes it.
      if (ExpandConstant('{param:PURGE|0}') = '1') or
         ((not UninstallSilent) and (MsgBox(CustomMessage('PurgeData'), mbConfirmation, MB_YESNO or MB_DEFBUTTON2) = IDYES)) then
        DelTree(dataDir, True, True, True);
    end;
  end;
end;
