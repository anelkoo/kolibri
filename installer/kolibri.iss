; Built by bauen.ps1, which passes Version and Exe.
[Setup]
AppId={{6E0B7E0C-6B0B-4B52-9C0E-5A7C1B0F4D21}
AppName=Kolibri
AppVersion={#Version}
AppVerName=Kolibri {#Version}
AppPublisher=anelkoo
DefaultDirName={autopf}\Kolibri
; Fixed folder: the app starts with admin rights, so nobody else may be able to replace it.
DisableDirPage=yes
DisableProgramGroupPage=yes
PrivilegesRequired=admin
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
MinVersion=10.0.22000
CloseApplications=no
OutputDir=..\dist
OutputBaseFilename=Kolibri-Setup-{#Version}
SetupIconFile=..\assets\kolibri.ico
UninstallDisplayIcon={app}\kolibri.exe
WizardStyle=modern dynamic

[Languages]
Name: "de"; MessagesFile: "compiler:Languages\German.isl"

[Tasks]
Name: "autostart"; Description: "Kolibri bei der Anmeldung im Tray starten"

[InstallDelete]
; Shortcut of the former install.ps1
Type: files; Name: "{userprograms}\Kolibri.lnk"

[Files]
Source: "{#Exe}"; DestDir: "{app}"; Flags: ignoreversion
Source: "autostart.ps1"; DestDir: "{tmp}"; Flags: deleteafterinstall

[Icons]
Name: "{autoprograms}\Kolibri"; Filename: "{app}\kolibri.exe"

[Run]
Filename: "{sys}\WindowsPowerShell\v1.0\powershell.exe"; Parameters: "-NoProfile -ExecutionPolicy Bypass -File ""{tmp}\autostart.ps1"" -Exe ""{app}\kolibri.exe"""; Flags: runhidden; Tasks: autostart; StatusMsg: "Autostart wird eingerichtet..."
Filename: "{sys}\schtasks.exe"; Parameters: "/delete /tn Kolibri /f"; Flags: runhidden; Tasks: not autostart
Filename: "{app}\kolibri.exe"; Description: "Kolibri öffnen"; Flags: postinstall nowait runascurrentuser skipifsilent
Filename: "{app}\kolibri.exe"; Parameters: "--tray"; Flags: nowait runascurrentuser; Check: WizardSilent

[UninstallRun]
Filename: "{sys}\schtasks.exe"; Parameters: "/delete /tn Kolibri /f"; Flags: runhidden; RunOnceId: "Task"
Filename: "{app}\kolibri.exe"; Parameters: "--zuruecksetzen"; Flags: runhidden; RunOnceId: "Reset"

[Code]
{ Lets Kolibri quit by itself, so it hands the fans back. Ends it only if it does not react. }
procedure CloseKolibri;
var
  I, Code: Integer;
begin
  if FindWindowByClassName('KolibriFenster') = 0 then exit;
  PostMessage(FindWindowByClassName('KolibriFenster'), $0111, 51, 0);
  for I := 1 to 40 do begin
    Sleep(200);
    if FindWindowByClassName('KolibriFenster') = 0 then begin
      Sleep(700);
      exit;
    end;
  end;
  Exec(ExpandConstant('{sys}\taskkill.exe'), '/F /IM kolibri.exe', '', SW_HIDE, ewWaitUntilTerminated, Code);
  Sleep(500);
end;

function PrepareToInstall(var NeedsRestart: Boolean): String;
begin
  CloseKolibri;
  Result := '';
end;

procedure CurUninstallStepChanged(Step: TUninstallStep);
begin
  if Step = usUninstall then CloseKolibri;
  if (Step = usPostUninstall) and (SuppressibleMsgBox('Sollen auch deine Einstellungen gelöscht werden (Programmliste, Lüfterkurve, Profil)?', mbConfirmation, MB_YESNO or MB_DEFBUTTON2, IDNO) = IDYES) then
    DelTree(ExpandConstant('{commonappdata}\Kolibri'), True, True, True);
end;
