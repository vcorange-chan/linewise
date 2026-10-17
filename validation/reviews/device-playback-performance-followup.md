# 剩余设备播放与性能验证

日期：2026-10-18。当前固定检查点仍为41/60；以下区分已存在的证据与待执行场景，不新增数值门槛。

## 已确认的覆盖缺口

1. 旧Windows 06j与Android 05f归档中，各自的raw/clean WAV实际上字节相同。它们能证明选中外接文件，不能据此证明具有实际处理差异的音轨播放。Android 05f（API36 x86_64模拟器）的H264比较视频有实际彩色ADB截图及原AAC未选中/外接raw选中的记录；主MPEG4夹具则在强制mediacodec_embed/mediacodec配置下出现profile不支持、codec无法打开及软件yuv420p无法接入HW uploader，vid=no/黑屏。失败保留，不推广为所有MPEG4均不支持，也不将H264一次成功推广为所有视频通过。
2. 组件测试已覆盖320×700、844×320、1.3倍文字和六页有内容滚动，见`validation/populated-viewport-20261018-01.json`。现有物理设备的截图尺寸不能单独证明逻辑窄视口、真实键盘及关键控件可操作。
3. 现有真实识别与实际播放主要是顺序执行。尚缺ASR仍在active时播放已有带音频课程，以及该期间主动取消后native退出、服务自动退出和内存实际回落的连续证据。
4. 96候选默认界面取消旧Task7时，该任务已在NeedsManual且native已停止。其94份原件保全是真实结果，不能用来替代active取消。新独立坏窗口的服务自动退出同样不能代替用户在推理中取消。见`crates/linewise-media/android/validation/android-failed-projection-default-20261018-02.json`。

原始文件的独立复核见`validation/reviews/device-playback-evidence-audit-20261018-01.json`：Windows两对、Android归档三对raw/clean全部相同；记录源JSON、私有归档和已目视核对的H264截图哈希。未解包或修改原档案。

## 最小后续运行范围

- 优先复用已有诊断入口、隔离资料库和真实产品页面。实际raw/clean差异必须由共享渲染器按现行词证据/护栏产生，并独立核验样本区间、文件哈希及原视频未改；不手工修改clean文件冒充渲染成功。声明词时间的夹具只能证明渲染及路由，不计真实识别语义质量。
- 在物理设备正常backend分别加载已有MPEG4和H264夹具，核对实际视频帧、原视频内置音轨未选中、外接处理轨确实被选中和解码。画面遮罩不能计可见视频通过。人工是否听到尾词/串句仍由醒后的functional_v3试听验收，不新增声音输出测量专项。
- 使用既有同一模型及短自然素材。先有可播放课程，再确认ASR实际active；实际操作播放/暂停/倍率和进度页停止。保留原件前缀，区分停止受理、native退出和前台服务自动退出，不能靠测试finally显式清理当通过。
- 空闲、推理、并行播放、退出后各取少量PSS/RSS及进程身份；报告实际变化、缓存和OS退出/ANR情况。400MB继续只作优化目标，不要求强行回到基线，不为通过反复换模型。Profile诊断结果不能冒充默认Release的内存上限或完整默认流程。
- 窄视口记录实际逻辑尺寸、字体、方向、键盘和按钮操作。若使用物理平板上的逻辑视口限制，如实标明，不能称真手机验收。任何临时系统显示设置都须恢复。

## 执行边界

Android API3桥接Profile诊断尚未通过；修正版Profile已构建但未部署，96 Release已恢复。标准测试包安装触发Play Protect本人安全选择，因此所有设备操作暂停，等用户醒后处理；不代选或绕过保护。见 `../android-api3-bridge-profile-20261018-01.json`。源代码、离线控制及原Windows长任务继续。

新增声明词戳夹具已通过Windows真实共享FFI预检，5 passed/0 skip。独立样本核对确认短/长raw与clean帧数一致、字节不同，静音区为零、fade之外样本一致，原视频未改，见 `../android-media-fixture-host-preflight-20261018-01.json`。这是处理链证据，不能代替手机播放器或真实语义质量；显式Profile入口与host采集仍在准备。

后续并行播放使用的长视频已在主机准备：由既有1秒H264/AAC彩条无重编码循环封装，容器61.008870秒；原两段视频和95秒自然WAV的哈希前后不变。完整命令、输出SHA、实际各轨时长和局限见 `../android-media-fixture-inputs-20261018-01.json`。该输入不是61秒自然录像，也不证明播放器已运行。

不得修改用户资料库、清除App数据、增加生产诊断路由或放宽Release保护。Windows可见GUI/干净机、真实兼容API、至少五段人工试听及完整4h性能仍独立跟踪，不由本记录自动通过。

关联代码：`apps/linewise_app/tool/native_validation.dart`、`tool/android_short_flow.dart`、`tool/windows_short_flow.dart`、`lib/src/workspace/platform.dart`。关联依据：ADR-CODEX-02、ADR-CODEX-05、`Productmanager/docs/09-非功能需求NFR.md`。
