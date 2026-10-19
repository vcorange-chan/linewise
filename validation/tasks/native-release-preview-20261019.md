# 下一版与首版共用功能：隔离整合预览

## 独立Windows预览包已构建（未安装）

固定6899074360b62905239049d14ed88c6acec8af90，原54614 actual0：20:16:40–20:33:10 UTC，完整driver16分29.8秒，1130全部tracked与87 literal include摘要不变。pub离线/enforce-lockfile0；analyze0（报告167.3秒）；全部Flutter234通过/0失败/32默认跳过；Windows实际构建477秒；原生worker独立重编、omp-setup release0（1分42秒）、原有所有装箱与Inno门actual0。包构建step721.78秒。正式收条`validation/native-release-preview-windows-20261019-01.json`。

本树target/geek-release已保存ZIP142,781,298字节（SHA1276aa4f08bceda9a92cfa7b68ccbdb94951b5494a0681c612c2c629c48a22a1）、安装器121,024,114字节（SHAec6bf951b4852bb81ef22738eb8088251aa4e76edd4d30f7f5ef7c2afe49cf51）及schema20独立预览README。ZIP另解压到私有target，65文件与Release逐文件SHA完全一致，重跑现有PE/正常及delay imports/Debug CRT检查actual0。额外Windows准备、缓存、成品与解压共2,133,986,104字节，低于4GiB预算。未运行exe、未安装、未合main、未读取用户库；自然模型质量、升级和人工试听仍未证明，也不替代首版2c5。

缓存准备只复制617MiB第三方依赖/archive。原31581 FFI预编译actual0（6分25秒）生成e31b7260…DLL；整包Cargokit把manifest规范化成C:/完整路径，仍重新编译项目，最终入包DLL为ab1e5b4192fa90846c8748f47e7c9898999ab788b423f017afee00bc09a25e91。两轮记录保留，不宣称完全复用FFI。首次sandbox映射U被Access denied挡住、未运行Cargo，随后正常主机执行同安全检查；U专属本树，V/W不改。官方SDK锁未删未绕，未设置FLUTTER_ALREADY_LOCKED，root核实源码并放行后与独立长播放器观察并行；无资源故障。

原生owner的b2a87ff已验证构建仅移入两处最小离线支持：build-geek-release的Offline参数与环境恢复、Cargokit内部pub离线参数；对照差异保留本树其余功能。早先通过PowerShell文本重写生成的patch在git apply --check阶段失败，未应用；现使用逐hunk补丁，保留原失败文件于target。未整文件覆盖。

授权边界：仅此树/分支；U短路径专供本树，不改V/W；不合主线、不安装、不读用户数据库、不跑模型/云、不下载。原计划等90分钟播放器观察退出；后经root直接核实SDK锁在runCommand前已释放，明确允许独立项目并行，遂按新放行启动，未操作锁。先完整Flutter测试/analyze，再以-SkipChecks -Offline -IncludeLocalModels运行既有打包脚本；SkipChecks仅复用已记录验证，所有装箱/PE/default-loader/notice/installer/source守门仍执行。

缓存仅复制已释放Cargo第三方依赖及已校验mpv/ANGLE原始archive，排除linewise/omp-setup项目产物；不复制旧Flutter、CMake缓存或旧本项目DLL。使用独立native CMake目录重新构建worker。额外空间预算上限4GiB，预估2–3GiB。构建输入第三方ORT/CRT/FFmpeg/probe取已验证native包的固定文件，入包前后核摘要；模型权重不装箱。

输出仅本树target/geek-release，包旁须标“schema20独立预览”，不得替代已交付2c5，不能对现有首版用户数据库启动。安装、自然真实模型质量和人工试听均未由本包构建证明。若SDK释放后剩余窗口不足，保存可执行交接，不绕守门赶工。

本树 `C:/Users/1/Documents/OMP/working/native-release-preview` / `codex/native-release-preview`，从已验证媒体范围修复 `b8fffe40f4a87804337311cfa57b754a691ab3b2` 分出。主线、`native-offline-next` 正在构建的冻结树、已验证 `native-media-preservation` 及两端2c5交付包均不改。

## 采用的最小整批

8509到首版2c5之间八条提交中，只有两批生产变更需要接入，其余为历史验收或交接，不为获取一个文件而把整段历史重放。

1. `a62fc151ef6d31bb8b81e1be7e5e2c5083adc696` → `f9bc665`：音频/Prepare媒体完成和同UUID恢复，连同共享API签名、薄Dart配置/提示及控制整批接入。
2. `2c5e7a2e2107ba0d66e9e7f900e141bc794c1b46` → `431f409`：受限清洗、已保存原件解包分类、可选候选拒绝后保原句及相应控制整批接入。

使用 `cherry-pick -x`，未合并主线。a62生产自动合并；2c5只有DEVELOPMENT/PROGRESS插入位置冲突，保留各自实际新增历史段落，不引入未选择父提交的上下文、不用整文件ours/theirs。核心 `acoustic_boundary` 与 `basic_cleanup` 两导出都在。

## 静态衔接

`Prepare` → `prepare_course_with_completion` → `complete_prepared_media` → `complete_audio_media` → `attach_text_media` → 必要时 `attach_pcm`。媒体成功后才写完成收条；合法Um清洗改变静音计划时，重制 clean 保留同PCM/原始词证据绑定的声学播放范围。纯字幕不造媒体，公开 `media.not_prepared`、`media.preparation_failed` 错误保持。

静态比较结果：首版的 audio_import/preparation/executor/app-lib、file_commands/processing_queue/speech、basic_cleanup八个生产路径与2c5完全相同；新增身份绑定的 execution/alignment/native_alignment/storage四路径与b8fffe4完全相同。媒体工厂与播放代码逐段保留双方功能，未为无冲突丢掉completion回调。

## 唯一新增整合控制（尚未运行）

`tests/native_alignment.rs::integrated_prepare_cleanup_media_failure_and_cold_resume_preserve_saved_native_acoustics` 复用原生stage夹具和真实SQLite/PCM：

- 原生TXT导入保存Align原件和声明式声学输出，单次Align，书签位于0–100ms声学余量。
- 现有Prepare真实派发声明式rewrite/独立verify/translate响应，合法Um删除改变clean。
- 在媒体尾部注入owned raw读取失败，文本/原件已保存而无成功收条；修复自有测试文件、冷开后同UUID继续。
- 不再分组/Align/rewrite/verify/translate，原始Material/原件/stage记录不变、clean实际改变、范围/身份及50ms书签仍可恢复；无模型文件时也只修媒体尾段。

这不是实际云/模型/试听。生产功能不新增请求或运行协议；测试只增加原生夹具支持的另一句有据Um文本。

## 当前状态和后续窗口

本批收口：仅测试类型别名修正后的0ff32ee、原47189实际0，native_alignment 8通过/0失败/0忽略（14.74秒），完整workspace/allfeatures/alltargets严格Clippy actual0（47.55秒），1129输入SHA同。正式`validation/native-release-preview-20261019-04.json`。与9c源码的803全量分别陈列，不合称最新一次全量同源全绿。当前未合并/安装/运行模型，两个旧失败的证据均保留；重型窗口已释放。

完整workspace实际通过，严格检查仅测试helper待修：固定9c953d5、原59209，workspace actual0（676.76秒），按107个Cargo父目标最后summary计803通过/0失败/18忽略；strict actual101（57.89秒），仅`native_alignment.rs:445`的返回tuple被type_complexity拒绝。1128全tracked输入SHA相同。正式`validation/native-release-preview-20261019-03.json`。最小修复只给测试返回类型起别名，不加allow、不改生产；后续只定向该测试与全workspace strict，不重复803全量，两个源码快照明确分开。

最新仅新增整合控制通过：固定a5cd5ac、原64975实际0，1通过/0失败/0忽略、1127输入SHA不变，总命令9.165秒（编译6.86秒、测试0.53秒）。保存Align原件→合法5词Um清洗/独立verify→媒体失败→冷开同UUID只补媒体、clean改变且范围/50ms书签保留均已在声明式控制中实际断言。正式`validation/native-release-preview-20261019-02.json`。按协调在该步停止，未自动跑完整workspace/strict；模型窗口归原生owner，之后再排全量。

第一次整合控制已实际运行，固定743eb32、原43535：Cargo101/wrapper1，0通过/1夹具失败/0忽略，1126全tracked输入不变，workspace/strict未启动。自有SQLite只读确认 fallback 为“修改超出允许范围”：原夹具3词删1词=33.3%，正确触发既有>20%规则锁，尚未调用独立verify。现仅将测试改用首版已有5词“Um we can hear this.”（1/5恰20%），词戳/句包络同步真实夹具范围；不放宽生产guard和clean变化/请求不增断言。正式失败收条 `validation/native-release-preview-20261019-01.json`，旧日志/原件保留。修正后待新窗口验证，不称通过。

前置attempt01只因Git默认中文路径转义导致快照不完整，并有开发脚本布尔写法错误；原25550 wrapper0不构成准备通过，未启动Cargo。attempt02改用`git ls-files -z`原始UTF8/NUL读取，已覆盖1126文件、264Rust/Cargo/SQL与87literal include；不修改Git全局/仓库配置。这里的Python仅用于只读开发夹具SQLite诊断，不进入用户运行链。

**源码准备时的历史状态：** 两批源码预览、逐段文档冲突处理、rustfmt、diff --check、生产路径静态比较完成；当时尚未编译/测试。当前首次整合控制实际失败如上，Clippy/完整workspace/Flutter/新包/安装/人工试听仍未做。之前b8fffe4的4＋7控制与strict只属于其原源版本，不冒充本整合版通过。

产品现有规则没有变化：3词短句删去一个Um仍因超过20%而保留原句，这不是本批已修复的问题，也不宣称所有真实Um均被过滤。下一次夹具只是选择原规则允许的5词样本来覆盖合法清洗后的媒体完成路径。

下一步等独立Windows打包owner释放重型窗口后，另行固定本树source SHA、独立target、offline/单job，仅跑上述新增整合控制及受影响audio_media_completion/native_alignment、对应strict；不跑真实模型、不重做每家供应商或完整SDK。此前Windows原生Align-only fixture修正07377eb可在需要跑相应native合同前独立继承，当前不为test-only改动提前构建。

schema20升级/回退边界仍按下一版决策记录，不能把本预览安装到现用schema19库或修改user_version绕保护；当前没有额外产品裁定，也没有把延期项勾成完成。
