# 第三课 V8 完成与播放器长路径故障

日期：2026-10-27。B11已固定 `6f9044a / 1.0.2+11`；本记录在打包与实机验证后单独提交，不属于安装包源码SHA。

## 业务完成与速度边界

R4/resume04保留原请求 `01a17800-ddaa-7e43-af24-1e0edb8f2b16` 和课程 `4e11f7e3df51ae39b86978ea74622c1c609d5c7e099d2ffc0357204318d291d2`，在兼容源码 `34ed81c629800654952b1af8fab9c3047681b054` 上继续原任务。最终 `completed`、`headless_exit_code=0`，持久发布 **9/9批、2126条正文、2126条译文**，cursor到源尾。

`final-readonly-acceptance.json`记录2071条evidenced、**55个降级粗块、83个诊断标记**；句索引覆盖2126，缺失/越界/多重归属均0。raw和clean均为323663180字节、161831568帧/16000Hz，文件摘要和媒体contract一致。降级和诊断按原规则保留，不冒充听感完全合格。

17份ASR原件及dispatch intent不变，全部既存raw/intent和既存三份Kimi响应不变；首批publication与原processing command保留，没有新UUID、替换设置或重新提交整课。

R4恢复进程为2026-10-26 14:05:48.820→14:35:58.690 UTC，墙钟 **30分09.870秒**。这是复用17份ASR、三份Kimi及首批157句发布的续作，没有新增ASR HTTP，不能称为从零上传/识别/处理/发布的全链速度。R3初次28分21.901秒后在第二批发布处进入needs_manual；中间诊断、修复和构建间隔另计。并发调用耗时之和不能充当墙钟。兼容运行界面的8/8是已定位的generation恢复计数偏移，业务完成以持久9/9 receipt/cursor为准。

## 仅进入项目记录的教训

**生成处理音轨与存储发布校验必须读取同一个持久策略和规则版本。** 生成侧采用合法的新静音/词时间规则，而存储侧仍按旧规则重算，会使合法处理音轨在发布时被拒绝。应在共享边界对齐校验，保留旧请求、原件与首批课程，不能用换UUID或重发ASR掩盖问题。

初次日志只有通用 `processing_requires_review`，没有内部guard错误码；不补造旧日志细节。这条教训仅记项目文档，不新增全局错题本。

## B10安装/启动证据与真实播放器故障

B10固定 `43f7615c2f6dcbea7f45e8e497b14015bf64aa7c / 1.0.2+10`。Windows安装退出0、四组件摘要匹配、六项default/legacy用户DB/settings/vault保留；普通入口启动已有记录。Android versionCode10、已装base APK摘要匹配、firstInstallTime保留，MainActivity显示“已就绪”，导入→课程→导入正常，同PID现有日志未见crash/ANR。

实际Windows GUI打开第三课时，**272字符clean.wav不能加载**。该文件已通过存在性、摘要及媒体contract检查，因此不能把播放器故障写成ASR或课程生成失败。B10自动启动脚本的ready等待超时记录保留，也不能改写为通过。

同一已安装 `libmpv-2.dll`（mpv v0.36.0-403-g652a1dd907，SHA256 `d5f0694b08c124e785d858d00082f3e3b158dd9138bfc48c0382bf1eb443a5fc`）的视频加外接处理音轨实测：

| 路径形式 | audio_add返回码 | external_track_ready |
| --- | ---: | --- |
| 普通Windows长路径 | -12 | false |
| file URI | -12 | false |
| `\\?\`扩展原生路径 | 0 | true |

独立音频loadfile中，普通路径/file URI虽然命令返回0，`main_loaded`仍为false；扩展路径为true。命令被接受不能替代实际加载成功。

最小Dart播放器传输修补已提交为 `c57ceeb`，不改Rust、ASR或课程数据；56项定向、1项真实MediaKitDevice测试通过，analyze为0问题。`fixed-media-kit-device.json`摘录：请求718540→728540ms，外接扩展路径，`aid=2`；显式play时time-pos前进到719.000000，再次pause=yes，end=728.54。该测试使用真实同DLL，但scope为私有传输、无GUI/DB/API/model，且采用null音频输出，不能代签扬声器听感或最终安装包验收。

## B11安装后验证与剩余边界

B11两端标准构建均exit0：Android187.572秒，Windows275.675秒。Windows保资料覆盖安装、四组件摘要同包、六份DB/settings/vault安装前后不变；Android同签名保资料升级code11，firstInstallTime保留，回拉base APK摘要同包。安装结果与可见UI验证分别保存，不回改pending_startup原安装收条。Windows实际窗口加载272字符处理音轨，无媒体错误；连续播放11:58前进，12:10暂停后切逐句保位置和第8句，直接播放自然停12:12；正常关窗PID退出，再冷开仍可读取2126句/译文、加载视频、逐句自然停。冷开位置12:12映射到边界后的第9句，未声称选中序号始终不变。平板同PID已就绪，导入→课程→导入通过，日志未见crash/ANR；不将其外推为本轮Android课程播放。B10包与失败证据保留。人工听感仍待用户确认。

## 私有证据索引

- R4：`D:/Projects/Linewise-artifacts/validation/course3-v8-eleven-kimi-deepseek-20261026-resume-04/` 下 `resume-result.json`、`final-readonly-acceptance.json`、`timing-report.md`。
- B10：`D:/Projects/Linewise-artifacts/working/linewise-v1.0.2-rc.6-20261026-10/` 下两端install结果、`windows-normal-launch.json`、原样保留的`windows-validation-launch-result.json`、`android-ui-validation-result.json`。
- 播放器：B10下 `mpv-long-path-probe-01/result.json`、`mpv-long-path-probe-01/fixed-media-kit-device.json`。本文只摘关键字段，不复制完整长日志。
- B11：两端build/install结果、windows-ui-validation-result.json、android-ui-validation-result.json及固定来源/检查收条均在 D:/Projects/Linewise-artifacts/working/linewise-v1.0.2-rc.7-20261027-11。
