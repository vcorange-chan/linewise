# 新建制课与继续原任务的课程身份

2026-10-29，0915真实导入暴露：原父任务已被删除，课程仍保留5/6批和762句；新任务算出同一课程ID后被旧游标拒绝，界面仅显示processing_requires_review，未发送ASR请求。

## 本轮规则

- 新建语义音频制课任务冻结course_instance_recipe=request_scoped_v1。最终课程处理身份在原语义/对齐/批次/预算身份外再绑定当前任务UUID；明确新建的任务得到独立课程。
- 同一UUID重试复用原冻结字段及课程实例，不产生第二份课程。历史字段缺失保持原字节、原课程ID，不把旧任务偷偷升级。
- 课程实例隔离与原件内容缓存分开。ASR供应商身份、请求参数、已保存原件和未知请求不自动重发规则均不变；共享输入不会因为新课程实例被伪造或改写。
- 旧课程、译文及学习记录不因新制课被覆盖。删除任务仍保留课程；删除课程仍通过现有共享删除命令清理个人课程数据。
- 旧协议若命中未完成的他人父任务，保留明确course_batch.original_task_required诊断；新协议从第一批建立自己的游标，不接管旧父任务。

## 共用边界

纯身份规则在core::semantic_audio_identity；Bootstrap受理时冻结选择，云/本地分批共用同一身份函数；Storage父任务授权调用同一core函数。Windows、Android、正常GUI及命令入口复用，不增加第二队列、不修改原件协议或第三方适配器。

## 验证口径

核心：新UUID不同实例、同UUID同实例、None历史兼容及无效UUID拒绝。SQLite：未完成1/2批课程的旧任务取消并删除后，保留旧课程；新实例可发布且重放不重复。公共队列：当前20分钟批次的90分钟受控输入，5/5发布、同UUID重放不调用模型、新UUID独立课程、ASR原件内容复用。

首次真实阻断证据在D:/Projects/Linewise-artifacts/validation/0915-full-course-20261029/initial-failure.json及existing-course-cursor.json。完整真实0915验收另记，不从上述受控测试推断。
