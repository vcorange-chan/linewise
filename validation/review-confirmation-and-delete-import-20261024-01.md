# 审查确认与删除后新课按钮复核（2026-10-24）

## 审查确认

用户要求审查页有明确的“确认审查并进入课程”动作，查看文稿和译文后进入课程列表，后续仍可重新审查修改。

已加显式按钮与“确认后仍可返回修改”说明；逐句视图把译文与原文放在一起并标明“译文”。确认只表达用户本次导航选择，不分配请求UUID、不调用模型、不写成已通过声学或独立模型核对、不清除红色复查原因，也不加编辑锁。无可选译文的课程仍可确认原文后继续使用。

当前共享模型只有句级Restore/UseClean/AdoptUngrounded选择，没有整课“已看过当前文稿+译文版本”状态。本批按主代理确认的最小范围不增加持久审核字段；若将来需要重启后的已审/未审标志，应由共享Rust保存材料与文稿/译文版本绑定，不在Dart另建业务状态。

## 删除后新课程按钮

检查CourseLibrary后，删除按钮只随ready/busy/closing/enabled变化，没有“删过一次即隐藏”的字段。新增真实WorkspaceController+本地Outbox的控件回归：删除旧课→importSubtitle新课→openCourse新课→再次删除。结果新课删除按钮存在且onPressed非空、两轮操作busy均回false、第二次删除使用新的UUID且正常清空新课。

**当前源码未复现用户所述删除后按钮消失/失效。** 因此没有为未确认原因修改生产删除规则。若正式客户端仍复现，需结合那个窗口的busy/closing状态、实际页面和版本定位。

测试驱动最初把控制器的初始完成Future绑定到widget FakeAsync，真实IO阶段等待无法推进；将实际IO及控制器初始化放入tester.runAsync后完整通过。这是测试等待问题，不作为产品缺陷修复证据。

## 验证

```text
flutter test --no-pub test/review_confirmation_test.dart test/review_risk_flags_test.dart test/translation_failure_notice_test.dart test/course_delete_import_cycle_test.dart test/course_deletion_test.dart test/populated_viewport_test.dart --reporter expanded
dart analyze --fatal-infos lib/src/pages/review_page.dart test/review_confirmation_test.dart test/course_delete_import_cycle_test.dart
```

29项通过（新增4项+既有25项），定向静态检查无问题；包含320px/844px已填充布局。未执行厂商API、未更新安装包，不据此声称正式客户端的删除问题已复现并解决。
