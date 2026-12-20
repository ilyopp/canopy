#define AppName "Canopy"
#define AppVersion "1.2.0"
#define ModelFile "Qwen3-1.7B-Q4_K_M.gguf"
#define ModelUrl "https://huggingface.co/unsloth/Qwen3-1.7B-GGUF/resolve/main/Qwen3-1.7B-Q4_K_M.gguf"
#define ModelSha "b139949c5bd74937ad8ed8c8cf3d9ffb1e99c866c823204dc42c0d91fa181897"

[Setup]
AppId={{A3C1F7E2-5B9D-4C8E-8F2A-6D4B1E9C7A35}
AppName={#AppName}
AppVersion={#AppVersion}
AppPublisher=Canopy
DefaultDirName={autopf}\{#AppName}
DefaultGroupName={#AppName}
PrivilegesRequired=lowest
PrivilegesRequiredOverridesAllowed=dialog
OutputDir=..
OutputBaseFilename=Canopy-Setup-{#AppVersion}
SetupIconFile=..\assets\icon.ico
UninstallDisplayIcon={app}\Canopy.exe
WizardStyle=modern
Compression=lzma2/max
SolidCompression=yes
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
ShowLanguageDialog=yes
LanguageDetectionMethod=none

[Languages]
Name: "en"; MessagesFile: "compiler:Default.isl"
Name: "fr"; MessagesFile: "compiler:Languages\French.isl"

[CustomMessages]
en.ModelTitle=Downloading the AI model
en.ModelDesc=Qwen3 1.7B (1.1 GB), one time only.
en.ModelFailed=The AI model could not be downloaded (%1).%n%nContinue anyway? Canopy will download it the first time you run the AI review.
fr.ModelTitle=Téléchargement du modèle IA
fr.ModelDesc=Qwen3 1.7B (1,1 Go), une seule fois.
fr.ModelFailed=Le modèle IA n'a pas pu être téléchargé (%1).%n%nContinuer quand même ? Canopy le téléchargera au premier lancement de l'analyse IA.
en.AutoUpdate=Automatically check for updates when Canopy starts
fr.AutoUpdate=Rechercher automatiquement les mises à jour au démarrage de Canopy
en.UpdatesGroup=Updates:
fr.UpdatesGroup=Mises à jour :

[Tasks]
Name: "autoupdate"; Description: "{cm:AutoUpdate}"; GroupDescription: "{cm:UpdatesGroup}"

[Files]
Source: "..\target\release\canopy.exe"; DestDir: "{app}"; DestName: "Canopy.exe"; Flags: ignoreversion
Source: "..\models\tokenizer.json"; DestDir: "{app}\models"; Flags: ignoreversion
Source: "{tmp}\{#ModelFile}"; DestDir: "{app}\models"; Flags: external ignoreversion skipifsourcedoesntexist

[Icons]
Name: "{group}\{#AppName}"; Filename: "{app}\Canopy.exe"
Name: "{group}\{cm:UninstallProgram,{#AppName}}"; Filename: "{uninstallexe}"
Name: "{autodesktop}\{#AppName}"; Filename: "{app}\Canopy.exe"

[Run]
Filename: "{app}\Canopy.exe"; Description: "{cm:LaunchProgram,{#AppName}}"; Flags: nowait postinstall skipifsilent
Filename: "{app}\Canopy.exe"; Flags: nowait skipifnotsilent

[Code]
var
  DownloadPage: TDownloadWizardPage;

procedure InitializeWizard;
begin
  DownloadPage := CreateDownloadPage(CustomMessage('ModelTitle'), CustomMessage('ModelDesc'), nil);
  DownloadPage.ShowBaseNameInsteadOfUrl := True;
end;

function ModelPresent: Boolean;
begin
  Result := FileExists(ExpandConstant('{app}\models\{#ModelFile}'));
end;

function NextButtonClick(CurPageID: Integer): Boolean;
begin
  Result := True;
  if (CurPageID <> wpReady) or ModelPresent then
    Exit;
  DownloadPage.Clear;
  DownloadPage.Add('{#ModelUrl}', '{#ModelFile}', '{#ModelSha}');
  DownloadPage.Show;
  try
    try
      DownloadPage.Download;
    except
      if DownloadPage.AbortedByUser then
        Result := False
      else
        Result := SuppressibleMsgBox(FmtMessage(CustomMessage('ModelFailed'), [GetExceptionMessage]),
          mbConfirmation, MB_YESNO, IDYES) = IDYES;
    end;
  finally
    DownloadPage.Hide;
  end;
end;

procedure CurStepChanged(CurStep: TSetupStep);
var
  Dir: String;
begin
  if (CurStep = ssPostInstall) and not WizardSilent then begin
    Dir := ExpandConstant('{userappdata}\Canopy');
    ForceDirectories(Dir);
    SaveStringToFile(Dir + '\lang.txt', ActiveLanguage, False);
    if WizardIsTaskSelected('autoupdate') then
      SaveStringToFile(Dir + '\updates.txt', 'auto', False)
    else
      SaveStringToFile(Dir + '\updates.txt', 'manual', False);
  end;
end;
