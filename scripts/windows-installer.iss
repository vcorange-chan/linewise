; Thin shared shell. omp-setup owns all dependency detection and installation.
; Requires Inno Setup 6.3+; compile with build-windows-installer.ps1.
#ifndef PayloadDir
  #error PayloadDir is required
#endif
#ifndef OutputDir
  #error OutputDir is required
#endif
#ifndef ProductFlavor
  #error ProductFlavor is required
#endif
#ifndef ProductName
  #error ProductName is required
#endif
#ifndef ProductVersion
  #error ProductVersion is required
#endif
#ifndef OutputBase
  #error OutputBase is required
#endif
#ifndef AppExecutable
  #error AppExecutable is required
#endif
#ifndef AppIcon
  #error AppIcon is required
#endif

[Setup]
AppId=OMP.{#ProductFlavor}
AppName={#ProductName}
AppVersion={#ProductVersion}
VersionInfoVersion={#ProductVersion}
DefaultDirName={localappdata}\Programs\OMP-{#ProductFlavor}
DisableDirPage=no
UsePreviousAppDir=yes
UsePreviousTasks=yes
DefaultGroupName={#ProductName}
DisableProgramGroupPage=yes
PrivilegesRequired=lowest
ArchitecturesAllowed=x64compatible
ArchitecturesInstallIn64BitMode=x64compatible
OutputDir={#OutputDir}
OutputBaseFilename={#OutputBase}
Compression=lzma2/fast
SolidCompression=yes
WizardStyle=modern
SetupIconFile={#AppIcon}
SetupLogging=yes
CloseApplications=no
RestartApplications=no
Uninstallable=yes
UninstallDisplayIcon={app}\{#AppExecutable}

[Files]
; Keep prerequisites first: extracting them must not decompress the entire App.
Source: "{#PayloadDir}\omp-setup.exe"; Flags: dontcopy
Source: "{#PayloadDir}\tools\ffmpeg.exe"; DestDir: "{tmp}\tools"; Flags: dontcopy
Source: "{#PayloadDir}\tools\ffprobe.exe"; DestDir: "{tmp}\tools"; Flags: dontcopy
; The helper owns tools/ and the runtime manifest. Never replace its selection
; with a manifest or tools copied from the build machine.
Source: "{#PayloadDir}\*"; DestDir: "{app}"; Excludes: "\omp-setup.exe,\omp-runtime.json,\omp-models.json,\models,\models\*,\tools,\tools\*"; Flags: ignoreversion recursesubdirs createallsubdirs

[Tasks]
Name: "localmodels"; Description: "准备本地模型（优先复用；缺失时联网下载最多约 440 MB，可取消）"

[Icons]
Name: "{group}\{#ProductName}"; Filename: "{app}\{#AppExecutable}"; WorkingDir: "{app}"; IconFilename: "{app}\{#AppExecutable}"; IconIndex: 0
Name: "{group}\卸载 {#ProductName}"; Filename: "{uninstallexe}"; IconFilename: "{app}\{#AppExecutable}"; IconIndex: 0

[Code]
var
  ModelProgress: TOutputProgressWizardPage;
  ModelCancelFile: String;
  ModelCancelButton: TNewButton;

procedure CancelModelPreparation(Sender: TObject);
begin
  SaveStringToFile(ModelCancelFile, 'cancel', False);
  ModelCancelButton.Enabled := False;
end;

procedure InitializeWizard;
begin
  ModelProgress := CreateOutputProgressPage('准备本地模型',
    '可取消模型准备；应用安装和云制课仍可继续。');
  ModelCancelButton := TNewButton.Create(WizardForm);
  ModelCancelButton.Parent := ModelProgress.Surface;
  ModelCancelButton.Caption := '取消模型准备';
  ModelCancelButton.Left := 0;
  ModelCancelButton.Top := ScaleY(110);
  ModelCancelButton.Width := ScaleX(140);
  ModelCancelButton.OnClick := @CancelModelPreparation;
end;

// Keep the helper protocol compatible with the installed Inno Pascal runtime.
// Include the trailing empty error field in successful progress messages.
function ModelProgressFields(const S: String): TArrayOfString;
var
  Start, Index, Count: Integer;
begin
  SetArrayLength(Result, 0);
  Start := 1;
  for Index := 1 to Length(S) do
  begin
    if S[Index] = '|' then
    begin
      Count := GetArrayLength(Result);
      SetArrayLength(Result, Count + 1);
      Result[Count] := Copy(S, Start, Index - Start);
      Start := Index + 1;
    end;
  end;
  Count := GetArrayLength(Result);
  SetArrayLength(Result, Count + 1);
  Result[Count] := Copy(S, Start, Length(S) - Start + 1);
end;
procedure ModelDownloadLog(const S: String; const Error, FirstLine: Boolean);
var
  Fields: TArrayOfString;
  StateText: String;
begin
  Log(S);
  ModelProgress.SetProgress(ModelProgress.ProgressBar.Position, ModelProgress.ProgressBar.Max);
  if Pos('MODEL_PROGRESS|', S) = 1 then
  begin
    Fields := ModelProgressFields(S);
    if GetArrayLength(Fields) >= 6 then
    begin
      StateText := Fields[4];
      if StateText = 'discovering' then StateText := '查找兼容的本机文件';
      if StateText = 'downloading' then StateText := '下载中';
      if StateText = 'verifying' then StateText := '检查完整性与兼容格式';
      if StateText = 'ready' then StateText := '已就绪';
      if StateText = 'missing' then StateText := '尚未准备';
      if StateText = 'unavailable' then StateText := '需要导入兼容模型，分发地址尚未提供';
      if StateText = 'failed' then StateText := '准备失败，可在设置中继续';
      if StateText = 'cancelled' then StateText := '已取消';
      ModelProgress.SetText(Fields[3], StateText);
      ModelProgress.SetProgress(StrToIntDef(Fields[1], 0), StrToIntDef(Fields[2], 1));
    end;
  end;
end;
function PrepareToInstall(var NeedsRestart: Boolean): String;
var
  Helper, PayloadRoot, Arguments: String;
  ResultCode: Integer;
begin
  Result := '';
  try
    ExtractTemporaryFile('omp-setup.exe');
    ExtractTemporaryFiles('{tmp}\tools\*');
    PayloadRoot := ExpandConstant('{tmp}');
    Helper := PayloadRoot + '\omp-setup.exe';
    Arguments := '--install-root ' + AddQuotes(ExpandConstant('{app}')) +
      ' --payload-root ' + AddQuotes(PayloadRoot);
    if not Exec(Helper, Arguments, PayloadRoot, SW_HIDE,
        ewWaitUntilTerminated, ResultCode) then
    begin
      Log(Format('omp-setup could not start: %d', [ResultCode]));
      Result := '无法启动运行环境准备程序：' + SysErrorMessage(ResultCode);
    end
    else if ResultCode <> 0 then
    begin
      Log(Format('omp-setup exited: %d', [ResultCode]));
      Result := Format('运行环境准备未完成（退出码 %d）。安装已停止，请查看安装日志后重试。', [ResultCode]);
    end;
    if (Result = '') and WizardIsTaskSelected('localmodels') then
    begin
      ModelCancelFile := PayloadRoot + '\cancel-local-models';
      DeleteFile(ModelCancelFile);
      Arguments := '--install-root ' + AddQuotes(ExpandConstant('{app}')) +
        ' --models-only --download-models --model-root ' + AddQuotes(ExpandConstant('{app}\models')) +
        ' --cancel-file ' + AddQuotes(ModelCancelFile);
      ModelCancelButton.Enabled := True;
      ModelProgress.Show;
      try
        try
          if not ExecAndLogOutput(Helper, Arguments, PayloadRoot, SW_SHOWNORMAL,
              ewWaitUntilTerminated, ResultCode, @ModelDownloadLog) then
            Log('Local model preparation could not start; basic installation continues.');
        except
          Log('Local model preparation interrupted; basic installation continues: ' + GetExceptionMessage);
        end;
      finally
        ModelProgress.Hide;
      end;
    end;
  except
    Result := '无法准备安装文件：' + GetExceptionMessage;
  end;
end;
