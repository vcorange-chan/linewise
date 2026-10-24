# 审查页句级复查列表（2026-10-24）

## 用户需求

课程已保存但部分片段保留原版或尚需核对时，审查页用红色单列复查项目，显示课程内第几句和原因，允许直接查看对应原文并定位试听。局部增强失败不阻断其他句子的学习。

## 实现边界

- 只呈现 Rust 课程投影已有的 `fallback_reason` 与 `has_ungrounded`；不根据“16个片段”等课程总数、缺译文、置信度或文本猜测风险句。
- 编号使用当前课程原有句序（从1起），定位使用稳定 `sentence_id`；筛选后不重新从1编号。
- 独立红色复查列表包含原因；点击打开原文、学习文稿及已有译文。“去本句试听”仅调用既有 Rust Select 命令并进入学习页，用户随后主动播放；不新增音频范围算法，不自动调用模型或检查服务。
- 无音频时间轴的阅读稿仍可查看原文和原因，试听按钮禁用。已打开旧弹层时换课，不向新课发送旧句定位。
- 原完整逐句审查列表保留，并补充第N句标识及红色原因。查看或定位不会消除诊断、自动采纳修改或改写课程。

## 验证

命令：在 `apps/linewise_app` 执行：

```text
flutter test --no-pub test/review_risk_flags_test.dart test/translation_failure_notice_test.dart test/populated_viewport_test.dart --reporter expanded
dart analyze --fatal-infos lib/src/pages/review_page.dart lib/src/workspace/review_flags.dart test/review_risk_flags_test.dart test/translation_failure_notice_test.dart
```

结果：9项通过（新增6项、既有翻译失败提示1项、既有已填充小屏布局2项）；定向静态检查无问题。新增覆盖红色和真实句号、只读详情、正确句定位、无逐句证据不造条目、阅读稿禁用试听、换课后的旧弹层隔离，以及320px/1.4倍字号/长原因滚动。

首轮测试曾发现弹层在点击时才捕获课程身份，会把旧句定位送入后来打开的课程；现已在页面构建时捕获身份并通过定向回归。未运行厂商API，未改变已发布包；完整安装包和实机验收由整合批次继续。
