# Linewise 极客版配置教程

> 当前已发布版本保留 v1.0.1；本轮 v1.0.2 是独立候选，尚未替换Release。Windows安装/便携包与Android APK统一品牌图标。历史安装示例中的文件名以所选Release附件为准。

语音识别（ASR，把声音转成文字）与文字处理分别配置，可以选择不同服务。

## 先选路线

| 路线 | 识别 | 文字处理 | 当前范围 |
| --- | --- | --- | --- |
| 推荐云配置 | 豆包录音文件极速、ElevenLabs 或 OpenAI | 云文字服务 | 主要使用路线；听写语音输入另选实时模型 |
| 英文原文原声 | Windows GPU Whisper | 本地英文划句规则 | 可配置模型使用；纯离线不翻译，不要求用户安装Python |
| 本地识别与文字服务 | Windows GPU Whisper | Ollama或云API | 语音和文字独立配置；组合质量/性能依所选模型和设备，未逐一完成全部实课验收 |
| 云识别与本地文字 | 云ASR | Ollama | 使用兼容文字服务地址配置；本机完整组合仍需实际素材反馈 |

自然TXT原生句级/粗块路线已有真实样本试听证据；逐词时间未核定的能力保持关闭。GPU实证限已测硬件，不能据此保证所有GPU或模型组合。

v1.0.2候选的Android也可导入可选英文CTC `.onnx`：它用于文字与声音对齐，和识别用Whisper `.bin`分开。设置只收集配置，新的V5任务冻结模型与策略，Android原生执行共用Rust对齐和最多三轮锚点备用；无模型或仍失败时保留粗块，不阻挡课程。SM-X520的6.6秒原生组件已实际运行，22词起止与Windows样本一致；这不代表Android所有长课、设备及人工试听已通过。

## 1. 安装

从 [Linewise版本页](https://github.com/vcorange-chan/linewise/releases) 选择对应版本。以下为安装包类型，实际文件名以附件为准：

- Windows安装版：`Linewise-v1.0.0-windows-x64-setup.exe`。
- Windows便携版：`Linewise-v1.0.0-windows-x64-portable.zip`，必须完整解压。
- Android：`Linewise-v1.0.0-android-universal.apk`，支持arm64-v8a/x86_64；本机GPU教程仅适用于Windows。

Windows包附带原生Whisper worker、所需运行库及FFmpeg/FFprobe；安装器可复用已发现的可用工具。模型权重需用户配置。普通云用户无需Whisper、Python、PyTorch或开发工具。历史内部目录/清单名称仍可能含OMP，不要手工改动已有资料路径。

### 自选安装位置与卸载

v1.0.0安装器已包含目录选择、开始菜单卸载入口及统一品牌图标。实际卸载会移除程序文件，默认保留学习资料；本次发布没有替用户执行卸载。

**选择程序位置：** 运行新版安装包，在“选择安装位置（Select Destination Location）”页点击“浏览（Browse）”，选择自己的程序目录后继续。首次安装默认仍为 `%LOCALAPPDATA%\Programs\OMP-geek`；升级默认沿用原安装位置，也会显示目录页供修改。程序安装位置与学习资料位置分开，改程序目录不会自动搬迁学习资料。

**Windows 安装版卸载：** 先正常退出 Linewise，然后任选入口，打开正常卸载向导并按提示完成：

- 开始菜单 → 对应的 Linewise 分组 →“卸载 Linewise 极客版”（商业版显示对应产品名）。
- Windows 设置 → 应用 → 已安装的应用，找到 Linewise 后选择“卸载”；历史版按其原显示名称查找。

卸载默认保留课程、学习记录及用户模型等应用资料，不新增清库或递归删除。卸载器移除其记录的程序文件和快捷方式；运行环境助手另外准备的工具、运行清单，以及复用的系统 FFmpeg/FFprobe 不属于本次新增清理范围，程序目录可能因此有残留。用户自行安装的 Ollama 及其模型也不会随 Linewise 卸载。

**便携 ZIP：** 正常退出后，手动移除当初解压的程序文件；没有安装版的卸载登记。单独保存的课程、录音、模型和工作区不要当作程序文件移除。

**Android：** 长按 Linewise 图标，或从系统“设置 → 应用”进入卸载。应用私有资料按 Android 系统卸载规则处理，不套用 Windows 默认保留资料的承诺。

### 查找安装目录

以下 PowerShell 只查询安装信息，不读取凭据：

```powershell
Get-ItemProperty 'HKCU:\Software\Microsoft\Windows\CurrentVersion\Uninstall\*' -ErrorAction SilentlyContinue |
  Where-Object { $_.DisplayName -match 'Linewise|OMP' } |
  Select-Object DisplayName, DisplayVersion, InstallLocation

Get-Process -Name linewise_app -ErrorAction SilentlyContinue |
  Select-Object Id, Path
```

便携版可能没有卸载登记，用主程序所在目录。输入自己实际的安装或完整解压目录：

```powershell
$linewiseInstall = Read-Host '输入 Linewise 实际安装或解压目录'
@('linewise_app.exe', 'linewise-whisper-worker.exe',
  'tools\ffmpeg.exe', 'tools\ffprobe.exe', 'omp-runtime.json') |
  ForEach-Object {
    $file = Join-Path $linewiseInstall $_
    [pscustomobject]@{ File = $file; Exists = Test-Path -LiteralPath $file }
  }

$runtimeFile = Join-Path $linewiseInstall 'omp-runtime.json'
if (Test-Path -LiteralPath $runtimeFile) {
  Get-Content -LiteralPath $runtimeFile -Raw |
    ConvertFrom-Json |
    Select-Object ffmpeg_path, ffprobe_path
}
```

工具可能在清单列出的复用路径，因此 `tools` 下没有文件不一定表示缺依赖。缺程序时取正式完整安装包，不只复制一个 EXE，也不靠安装 Python 补 worker。

## 2. 设置页要填什么

设置分为三个区域：

1. **文字服务**：服务商、服务地址、模型 ID、凭据，以及四个文字用途。
2. **语音服务**：“文件制课识别”负责导入音视频；“听写答题语音输入”单独选择，不能互相替代。
3. **本地模型与运行组件**：导入 Whisper 权重及可选英文对齐模型；程序由安装包提供，权重另行准备。

文字服务按这个顺序填写：

1. **选服务商**：服务地址会自动填写，通常无需修改；Claude 也从预设选择。自定义兼容服务才需要自己填写完整接口地址。
2. **填 API 密钥**：只在 App 内输入该服务商、对应站点和 API 产品的 Key。
3. **选模型 ID**：点“获取模型列表”，选择自己可用的 ID；也可直接手填账号已开通的模型 ID 或方舟接入点 ID。输入框不限于列表，不推荐照抄旧型号。没有列表时，按页面控制台地址或第 7 节入口查看已开通的 ID 再复制。
4. **选用途并保存**：先把一个模型分配给“整理句子”“翻译”，点击“保存服务与模型设置”。

切换到另一服务商会清空原模型 ID，并在页面提示重新选择，避免把上一家的型号带过去；对应密钥也请重新核对。切换到“自定义兼容服务”会保留现有输入供编辑。

看到保存成功，再看逐项服务检查结果。**失败或尚未验证的状态与原因显示红色，设置仍已保存；不影响其他已通过服务。** 这不把未验证项当作可用，使用前按页面/任务日志中的错误码和原因处理。启动和打开设置不会自动下载或加载模型。本批引导、红色状态及 Claude 预设属于新版源码接线，旧 78c 包不会自动出现，仍需后续打包与相应账号实际验证。

### 自定义服务地址填写完整 URL

选择已有预设时，App 自动填写对应服务地址；Ollama 等没有预设的服务选“自定义兼容服务”，按下表填写完整地址。文字调用使用 Chat Completions 并要求结构化 JSON，不能只填网站首页或 SDK 示例里的 base URL：

| 服务 | 完整 chat/completions 地址 |
| --- | --- |
| OpenAI | `https://api.openai.com/v1/chat/completions` |
| Claude（官方兼容接口） | `https://api.anthropic.com/v1/chat/completions` |
| DeepSeek | `https://api.deepseek.com/chat/completions` |
| 火山方舟 | `https://ark.cn-beijing.volces.com/api/v3/chat/completions` |
| GLM 国内标准 API | `https://open.bigmodel.cn/api/paas/v4/chat/completions` |
| Kimi 中国站 | `https://api.moonshot.cn/v1/chat/completions` |
| Kimi 国际站 | `https://api.moonshot.ai/v1/chat/completions` |
| Mistral | `https://api.mistral.ai/v1/chat/completions` |
| Upstage Solar | `https://api.upstage.ai/v1/chat/completions` |
| Ollama 本机 | `http://localhost:11434/v1/chat/completions` |

云地址与当前 App 预设核对。模型 ID 填自己账号可用的实际 ID 或方舟接入点 ID；模型列表不等于该型号已通过 JSON 业务检查。远程服务使用 HTTPS，本机 Ollama 可用 localhost/127.0.0.1 的 HTTP。

Claude 用户在新版中选“Claude”即可自动填写官方兼容地址，再填 Key、获取列表选择模型 ID，无需自己拼接口路径。使用对应工作区的 API Key；需要额外 workspace-id 的其他 Key 类型，当前页面没有该配置项，不承诺适用。原生 `/v1/messages` 不填进此框，当前未接原生 Messages。新版显式保存 Claude 预设时采用 `request_options: {"dialect":"prompt_json"}`：不发送 `response_format`，由同一份 JSON 提示词与返回校验处理。官方 [OpenAI SDK 兼容说明](https://platform.claude.com/docs/en/cli-sdks-libraries/libraries/openai-sdk) 虽将此字段列为忽略，实际服务会先校验类型，本次 `json_object` 已被 HTTP 400 拒绝；不能把所有兼容服务当作相同参数协议。旧配置需在修复版再次保存，旧任务身份及已保存响应不悄悄升级。其它兼容网关也可在共享配置中显式使用 `prompt_json`，不根据模型名称推断。列出模型不等于 JSON 制课能力已通过；以“保存并检查”及实际短课结果为准，本轮未代用户调用 Claude。

### 四个文字用途

| 用途 | 作用 | 初次怎样选 |
| --- | --- | --- |
| 整理句子 | 把识别或文稿碎片整理成完整句子 | 选择一个能按要求输出 JSON 的文字模型 |
| 文稿整理 | 可选受限清洗 | 可先留“未配置”，保留原句 |
| 独立核对 | 对清洗候选做独立核对 | 不做清洗可留空；要用时选择与文稿整理不同的实际模型 |
| 翻译 | 生成目标语言译文 | 需要译文时可与整理句子共用模型 |

最简单只用一个文字模型，分配给“整理句子”“翻译”；另两项留空，可选清洗无法完成时保原句原声。需要清洗再准备第二个实际模型；仅重命名同一个服务不能构成独立核对。

真实密钥只在 **App 凭据框**填写，由系统安全存储保存；不要发到聊天、放进命令或提交到仓库。后文 `ollama` 是本地占位值，不是云密钥。

## 3. 云 ASR + 云文字：先制作第一课

1. 使用下方官方控制台，取得自己的语音 API 凭据和文字 API 凭据。
2. 在“文字服务”添加服务，先选服务商自动填服务地址，再填密钥；获取列表选模型 ID 或手填已开通的 ID，先分配“整理句子”“翻译”。
3. 在“语音服务”添加服务，为“文件制课识别”选文件型号。“语音服务地址”可留空，使用该服务的默认地址。
4. 点击保存并看检查结果；正常关闭后重新打开设置，确认配置保留。
5. “导入”中选语言和一份短音视频，核对素材后点“确认并开始制课”；从“进度”查看原任务，完成后打开课程。

独立分支新版源码的任务列表以名称定位。未手动命名时采用所选文件的原始名称；重复时依次使用 `Lecture1.mp4`、`Lecture2.mp4`。手动命名会保留；重试或重启不会重新分配名称。课程改名不再覆盖已经命名的任务。此改动尚未进入前文固定安装包。

| 文件识别服务 | 当前 App 型号 | 注意 |
| --- | --- | --- |
| OpenAI | Whisper 1 / `whisper-1` | 不要把聊天模型 ID 填在语音型号 |
| ElevenLabs | Scribe v2 / `scribe_v2` 或 Scribe v1 | 文件型号与 Scribe v2 Realtime 分开 |
| 豆包语音 | 豆包流式语音识别模型 2.0 / `bigmodel` | 当前以 `bigmodel_async` WebSocket 处理本地文件，不是录音文件极速版 HTTP |

语音与文字服务可以来自不同供应商。豆包语音与火山方舟文字是两项服务，凭据和权限按各自控制台及 App 字段填写；聊天网站登录密码不能替代 API 凭据。

## 4. GPU Whisper + 本地规则：英文原文原声

不使用文字模型、不翻译、不调用云清洗。需明确带 GPU 能力的 Windows 版本；本轮实证来自 RTX 4060 Laptop，不能外推所有 NVIDIA、AMD、Intel GPU。GPU 不可用时不会静默切到 CPU。

### 程序与权重分开

- 程序：随包 `linewise-whisper-worker.exe`，采用 Linewise 自有会话协议。
- 权重：另行下载并导入的 GGML `.bin`，例如 `ggml-base-q5_1.bin`。
- 普通 `whisper-cli.exe`、`pip install openai-whisper` 或旧 `.pt` 文件不能代替此 worker。

找到随包 worker 后，可手动检查 GPU；该命令只初始化后端，不加载权重：

```powershell
$worker = Join-Path $linewiseInstall 'linewise-whisper-worker.exe'
if (Test-Path -LiteralPath $worker) {
  & $worker --probe-gpu
  $LASTEXITCODE
}
```

正常应报告 CUDA 后端可用并退出 0。缺 DLL、设备不可用或不认识参数时，查看错误并核对完整 GPU 包。

### 检查并下载权重

```powershell
$modelPath = Join-Path $env:USERPROFILE 'Downloads\ggml-base-q5_1.bin'
Test-Path -LiteralPath $modelPath
if (Test-Path -LiteralPath $modelPath) {
  Get-Item -LiteralPath $modelPath | Select-Object FullName, Length
}
```

缺少时，从 [whisper.cpp 官方模型说明](https://github.com/ggml-org/whisper.cpp/tree/master/models) 或 [维护者 GGML 仓库](https://huggingface.co/ggerganov/whisper.cpp/tree/main) 下载。以下是供你手动执行的同型号示例，已有文件不会覆盖：

```powershell
if (-not (Test-Path -LiteralPath $modelPath)) {
  Invoke-WebRequest -Uri 'https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-base-q5_1.bin' -OutFile $modelPath
}
Get-FileHash -LiteralPath $modelPath -Algorithm SHA256
```

该型号有本轮短样本使用记录；文件存在或哈希可读不表示模型加载与素材质量都通过。

1. 设置 →“本地模型与运行组件”，给“本地语音识别模型（GGML .bin）”点击导入并选择文件。
2. 新版“文件制课识别”选“本地 GPU Whisper”，勾选“确认使用 Windows GPU Whisper”，文字处理选“原文原声”，保存后用英文短音频开始。固定0e候选的旧文案为“本地 GPU 英文离线／确认使用 GPU 英文离线制课”。
3. 可靠 Whisper 句界可直接使用；需要句内切点时才使用所选英文对齐模型。任意 `.onnx` 不能替代 Linewise 兼容配方。
4. 缺模型或证据不足会在原任务保留原因。GPU Whisper／旧严格对齐路线仍可能因低词证据失败，逐词 0.5 门槛不改；下文显式选择的 TXT V2 使用句级证据规则，不能据此认定逐词时间可靠。

模型导入复制到应用私有版本路径，不需手填目录或覆盖旧权重。Ollama 文字模型的 GGUF 不能填进 Whisper 模型项。

### 英文 TXT＋对应音频：本地句级对齐（V2）

以下说明当前整合分支源码的 Windows 英文路线。正常候选 a7d2c85f 已发布 Windows ZIP／安装器与 Android APK；V2 仍限定 Windows 英文。固定 0e998200 及历史 e80 包状态不变，不能用这些旧包验收 V2。

1. 设置 →“本地模型与运行组件”，在“英文文稿对齐模型（OMP ONNX）”导入 Linewise 兼容的 CTC ONNX 模型；可在“句子音频边界模型（Silero ONNX，可选）”导入兼容 Silero 模型，保存设置。任意 `.onnx` 不能替代兼容配方；本路线不需要 Whisper 模型、文字 API 或 Ollama。
2. 导入页选择“英语”，先选音频或视频，再选与其对应的英文 TXT。在“TXT 文稿处理方式”显式选择“本地英文句级对齐（V2）”，确认开始制课。默认“使用已配置的文字服务”和“本地英文划句，不翻译”是另两条路线，不会自动切换成 V2。
3. V2 保留全文原文和原声，不翻译、不做文字或声音清洗。句首尾根据 CTC、可用声音证据及邻句位置确定，不固定向两端添加 200ms，也不因个别词低分而阻断整稿。邻句之间无法可靠分开的，合并保留为可播放粗块，不强行制造句间切点。
4. 完整阅读稿始终保留，待对齐部分仍可阅读；没有音频、缺少可用对齐模型或定位不可用时，保存阅读稿并说明原因，不编造时间。没有句末标点的尾段也保留并标记待复核。逐词时间未经核定时，不提供逐词高亮或声音清洗，句级可播放也不代表每个词已对齐。
5. 只需阅读稿时，可在“仅导入字幕或文稿”选择 TXT 和本地处理方式；这个入口不使用上方音视频。两个入口独立保存选择，提交后的原任务不会因后来更换文字服务而改走 API。旧阅读稿不会被新选择静默覆盖，需后续显式重制能力。

真实约 25 秒课堂样本已完成 CTC＋VAD 模型运行：5 个原句得到 4 个播放单元，其中 1 个粗块覆盖无法可靠分开的相邻两句；316 字原文完整保留。另一进程冷重开读取已保存结果，未重新推理。模型证据见[真实模型与冷重开收条](../validation/natural-txt-v2-runtime-20261024-01.json)。随后实际 Windows GUI 已通过四个单元的原生播放/句末暂停、第2句模式往返与冷重开自动检查，见[GUI自动验证收条](../validation/natural-txt-v2-gui-runtime-20261024-01.json)；随后用户已逐项完成四单元人工试听，确认句首尾完整、不串句、不自行重播，最后两句合并粗块的整段也完整；见[人工试听收条](../validation/natural-txt-human-listening-20261024-01.json)。按 ADR-CODEX-14，本期以句级／粗块播放验收，精确逐词时间及逐词高亮留到后续版本；此次签收不提升词级可靠性。

#### V1：本地划句与候选试听／确认

“本地英文划句，不翻译”仍保留为 V1 路线：本地规则划句，有对应音频和兼容英文对齐模型时沿原生 CTC 流程尝试定位；无音频、无可用模型或已知对齐失败时保留全文为阅读稿并说明原因。它不需要文字 API，也不调用 Ollama。本路线此前通过的共享业务、队列恢复、导入界面与命令行重开检查，不等于真实模型、真实播放器或安装包验收。见[入口批次收条](../validation/offline-english-txt-entry-20261023-01.json)。

可用的完整对齐报告会保留。在“进度”的原生文稿任务卡点击“查看对齐候选”，可查看候选原文、原音频时间范围、低分词数量和句界疑点。只有主动点击才读本机原件，不请求服务，也不重做识别或对齐；旧任务缺少完整报告时明确说明，不自动补推。

候选窗可点“试听原声”，先暂停原课并只播放候选范围。换句复用同一试听播放器，退出窗口或切到后台会停止试听，不自动恢复原课。亲自听完后，勾选“我已试听本句原声”，对允许确认的候选点“完整且不串句”，有问题则点“有问题”。保存决定可在重开后查看，保存失败可点“原请求重试保存”，不会重跑对齐；保存确认本身只记录句界意见，内部低分词不会变成可靠逐词时间。

至少有一句已保存为接受后，可另点“生成并打开已确认句子课程（已接受数/总句数）”。只接受部分句子时生成节选课程，其余内容仍保留在原阅读稿；生成成功后打开课程，原文原声保留，不添加可靠逐词时间、清洗或翻译。生成失败可点“原请求重试生成并打开”，原阅读稿和已保存确认保留。确认和生成使用当前任务绑定的候选报告，V1 与 V2 报告及其确认不得交叉套用。

此前候选试听传输和确认保存的 V1 历史受控检查，见[试听确认批次收条](../validation/sentence-timing-audition-confirmation-20261023-01.json)。当前整合分支已新增上述显式生成入口；共享发布、冷重开重放及界面生成／持久重试已完成受控检查，见[已确认句子课程发布收条](../validation/confirmed-course-publication-20261024-01.json)和[界面生成与重试收条](../validation/alignment-course-publication-gui-20261024-01.json)。这些检查不包含真人试听、实际 MediaKit 播放、新模型质量或新安装包验收，也不能代替 V2 真实样本的 GUI 验收。固定 0e998200 不包含这些入口。原报告的“已采纳／已试听”标志保持原值，人工决定单独记录。

## 5. Whisper + Ollama：本地文字处理

**待新接线、整包与真实课程验收。** 固定 0e27205e 的 GPU 确认项走原文原声规则路线，添加 Ollama 不会自动切换。下一版拟增加“本地识别后的文字处理”：

- “原文原声（本地规则划句，不翻译）”。
- “使用文字服务（本地 Ollama 或在线 API）”。

这些选项尚待整合验证；旧版看不到它们时，不要把保存文字服务当成已启用混搭。

### 检查 Ollama 是否已装、已有何种模型

以下供用户手动检查，不下载模型：

```powershell
Get-Command ollama -ErrorAction SilentlyContinue
$ollamaExe = (Get-Command ollama -ErrorAction SilentlyContinue).Source
if (-not $ollamaExe) {
  $candidate = Join-Path $env:LOCALAPPDATA 'Programs\Ollama\ollama.exe'
  if (Test-Path -LiteralPath $candidate) { $ollamaExe = $candidate }
}
if ($ollamaExe) {
  & $ollamaExe --version
  & $ollamaExe list
  & $ollamaExe ps
}
```

`--version` 看程序，`list` 看已安装模型，`ps` 看已加载模型；`ps` 为空不代表没下载模型。连接失败先启动 Ollama 应用。没有程序则使用 [Ollama 官方 Windows 下载](https://ollama.com/download/windows)，安装后重新开 PowerShell。参见官方 [Windows 说明](https://docs.ollama.com/windows)、[CLI](https://docs.ollama.com/cli)。

本次开发机已留证的标签是 `deepseek-r1:8b`；其本机元数据为 Qwen3、8.2B、Q4_K_M，权重 5,225,373,760 字节，约 5.23GB。这只描述该开发机已有文件，不是用户默认安装，也不能仅凭标签推断官方模型组成。

如缺合适模型，从 [官方模型库](https://ollama.com/library) 选择。下面仅为用户手动下载、试运行的示例，本教程整理过程没有执行：

```powershell
ollama pull qwen3:8b
ollama run qwen3:8b
```

已有模型就用 `list` 的准确标签，不必为照抄示例重下。程序已装不代表模型已装；模型能聊天也不代表能满足 Linewise 的 JSON 业务契约。

### 填入 Linewise

| 字段 | 填写 |
| --- | --- |
| 服务地址 | `http://localhost:11434/v1/chat/completions` |
| 模型 ID | `ollama list` 的准确标签，例如该开发机已有的 `deepseek-r1:8b` |
| 凭据 | 本地默认 Ollama 可填 `ollama` 占位；当前 App 不接受空凭据 |
| 整理句子、翻译 | 可共用这个本地文字服务 |
| 文稿整理、独立核对 | 单模型先留空；做清洗时另配不同实际模型 |

这是官方 [OpenAI 兼容接口](https://docs.ollama.com/api/openai-compatibility)，不要填 `/api/generate`、`/api/chat` 或仅主机地址。localhost 指运行 Linewise 的本机；手机的 localhost 不会连接到电脑。

新版搭配就绪后，识别仍选 Whisper，文字处理选“使用文字服务”，再由四个用途指定 Ollama。保存检查和实际任务会报告模型名、连接或 JSON 错误，服务启动本身不算课程验收。

## 6. 另外两种混搭

**Whisper + 云文字**：按第 4 节准备 worker 与 GGML，按第 3 节配云文字；新版中选择“使用文字服务”。识别留在本机，整理/翻译的文稿交给云文字服务。新 GPU 文字搭配仍待实际模型、整包验证；旧固定候选不会因填写云文字就自动调用。

**云 ASR + Ollama**：按第 3 节选云文件识别，按第 5 节配置本机 Ollama，并把“整理句子”“翻译”指向它。音频交给所选云 ASR，后续文字连接本机 Ollama；这不是全离线。配置已有基础，仍需实际短课验证该组合。

## 7. 官方控制台与资料

下表核对日期为 2026-10-22。控制台通常要登录；入口核对不等于账号权限或真实调用验证。

| 服务 | 官方控制台/密钥入口 | 官方资料与当前限制 |
| --- | --- | --- |
| ASR：豆包语音 | [控制台](https://console.volcengine.com/speech) | [流式识别 WebSocket](https://docs.volcengine.com/docs/DoubaoVoice/bidirectional-streaming-automatic-speech-recognition-websocket?lang=zh)，对应当前流式 2.0 |
| ASR：ElevenLabs | [API Keys](https://elevenlabs.io/app/api/api-keys) | [Speech to Text](https://elevenlabs.io/docs/eleven-api/guides/cookbooks/speech-to-text)，文件/实时型号分开 |
| ASR：OpenAI | [API Keys](https://platform.openai.com/api-keys) | [文件转写](https://developers.openai.com/api/reference/resources/audio/subresources/transcriptions/methods/create)，当前预设 whisper-1 |
| 文字：OpenAI | [API Keys](https://platform.openai.com/api-keys) | [Chat Completions](https://developers.openai.com/api/reference/resources/chat/subresources/completions/methods/create) |
| 文字：Claude | [Claude Console](https://platform.claude.com/) | 新版预设自动填官方兼容地址并可获取模型；[兼容层](https://platform.claude.com/docs/en/cli-sdks-libraries/libraries/openai-sdk) 忽略 response_format，仍须检查 JSON 业务能力，未接原生 Messages |
| 文字：火山方舟 | [控制台](https://console.volcengine.com/ark) | [Chat API](https://docs.volcengine.com/docs/ark/chat-api?lang=zh&redirect=1)，填可用模型或自己的 ep-* |
| 文字：DeepSeek | [API Keys](https://platform.deepseek.com/api_keys) | [首次调用](https://api-docs.deepseek.com/) |
| 文字：GLM | [标准 API Key](https://bigmodel.cn/usercenter/proj-mgmt/apikeys) | [快速开始](https://docs.bigmodel.cn/cn/guide/start/quick-start)，标准 API 与 Coding 等产品 Key 不混用 |
| 文字：Kimi 中国站 | [API Keys](https://platform.kimi.com/console/api-keys) | [快速开始](https://platform.kimi.com/docs/get-api-key)，当前 API 预设 api.moonshot.cn |
| 文字：Kimi 国际站 | [API Keys](https://platform.kimi.ai/console/api-keys) | [快速开始](https://platform.kimi.ai/docs/overview)，对应站点 Key 与 api.moonshot.ai |
| 文字：Mistral | [Console](https://console.mistral.ai/) | [创建 API Key](https://docs.mistral.ai/getting-started/quickstarts/studio/activate-and-generate-api-key) |
| 文字：Upstage Solar | [API Keys](https://console.upstage.ai/api-keys?api=chat) | [Chat API](https://console.upstage.ai/api/chat)，参考型号不保证账号权限 |

包括 Claude 在内，所列预设都没有“所有账号、型号、混搭均通过”的承诺。普通聊天网页不是 API 地址。

## 8. 失败时看哪里

| 现象 | 检查 |
| --- | --- |
| 文字服务连不上 | 完整地址、站点、服务是否启动；Ollama 本机是否运行 |
| 密钥/权限错误 | App 内凭据是否属于对应服务、站点及 API 产品 |
| 模型列表能看、任务失败 | 实际模型 ID、JSON 能力及该工序错误原因 |
| 找不到 Whisper | 包是否明确带 GPU 能力、是否完整解压；不用普通 whisper-cli 替代 |
| GPU 检查失败 | worker/相邻 DLL、驱动、设备可用性；不静默切 CPU |
| 要求 CTC 或词证据不足 | 对齐模型兼容性、文件存在及任务质量原因；不改门槛 |
| 改配置后旧任务仍失败 | 旧任务绑定受理时配置，先看原任务允许的恢复操作 |

从“进度”读取原任务工序、错误码和原因。取消后等实际停止，再使用任务允许的操作；已存识别原件供恢复，结果未知的请求不会自动重发。

### 核对范围

本页只查公开官方入口、命令说明、协议和当前源码；未登录控制台、未代用户发真实识别/文字请求。Release 页本轮未完成下载核验，资产新名依据本次发布记录；Upstage 控制台抓取受限，火山部分资料为动态页，入口与官方索引及当前预设交叉核对，未冒称登录验证。

客户端依据：[设置页](../apps/linewise_app/lib/src/pages/settings_page.dart)、[文字目录](../crates/linewise-providers/src/catalog.rs)、[文字 HTTP](../crates/linewise-providers/src/http.rs)、[文件识别目录](../crates/linewise-providers/src/cloud_asr.rs)、[Windows 随包准备](../scripts/prepare-windows-native.ps1)。交付和验收状态见 [开发记录](../DEVELOPMENT.md)。