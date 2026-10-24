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
Source: "{#PayloadDir}\*"; DestDir: "{app}"; Excludes: "\omp-setup.exe,\omp-runtime.json,\tools,\tools\*"; Flags: ignoreversion recursesubdirs createallsubdirs

[Icons]
Name: "{group}\{#ProductName}"; Filename: "{app}\{#AppExecutable}"; WorkingDir: "{app}"; IconFilename: "{app}\{#AppExecutable}"; IconIndex: 0
Name: "{group}\卸载 {#ProductName}"; Filename: "{uninstallexe}"; IconFilename: "{app}\{#AppExecutable}"; IconIndex: 0

[Code]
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
  except
    Result := '无法准备安装文件：' + GetExceptionMessage;
  end;
end;
