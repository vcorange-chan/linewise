# 客户端分批课程自动延伸（2026-10-24）

## 契约与实现

消费共享队列已经保存的 `job.material_id` 以及 `stage_progress` 中 `stage=publish, unit=batches, completed>0` 的发布计数。后台必须在原子追加成功后更新该计数，且首批把metadata材料ID投影到JobView；计数不是客户端推断的完成事实。

每个材料的发布标记由原请求编号与已发布批数构成。只有标记变化才读取课程列表；相同发布标记下的250ms轮询、ASR计数和任务revision变化不重新读列表。多个发布同时可合并读取。只在当前正打开的同一课程标记变化时读取课程详情；后台新课程不会自动切换用户当前课。

追加时仅替换 `course` 投影，保留原 `playback` 对象、当前stable句号、播放/暂停、位置、generation、score、StudyPage输入框状态。不调用OpenCourse、Snapshot、Seek、设备Apply，不把刷新当新业务请求。

旧响应通过课程对象身份、删除/改名epoch、列表读取顺序和最新发布标记隔离，避免覆盖换课、审查、删除或更新的发布。用户操作busy期间延后读取；同一标记未成功读取会在之后观察中继续。读取失败保留成功发布和已有课程，提示刷新问题并短暂退避，不重新调用模型。

## 验证

```text
flutter test --no-pub test/incremental_course_refresh_test.dart test/processing_queue_test.dart test/course_deletion_test.dart test/workspace_close_test.dart --reporter expanded
flutter test --no-pub test/incremental_course_refresh_test.dart --reporter expanded
dart analyze --fatal-infos lib/src/workspace/controller.dart test/incremental_course_refresh_test.dart
```

首轮组合99项通过（当时新增9项+既有90项）；随后补同课审查/普通旧列表竞争2项，新文件11项全部通过。唯一相关用例共101项，定向静态检查无问题。覆盖：真实输入框文字保留、原生播放零命令、首批背景课入列表但不切课、无变化不重读、换课/删除/同课修改隔离、后续发布合并、busy延后、读取失败退避与提示。

测试使用共享DTO形状的受控本地数据，没有调用厂商接口。此记录证明客户端投影接线，不代表后台分批调度、接缝质量、真实全链或新安装包已验收。后台无发布标记时保持旧行为。
