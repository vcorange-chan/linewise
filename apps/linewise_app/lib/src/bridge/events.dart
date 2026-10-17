/// 事件通道（三通道之一）：壳侧事件模型与折叠状态。
///
/// 本批 Rust 侧只有回声事件（心跳）；任务阶段事件 `TaskStageChanged`
/// 类名对齐契约事件目录（06 §3.1），但 `demoStages` 的 stage id 与
/// 用户语展示名均为演示占位：canonical id（asr/segment/refill/
/// resegment/rewrite/mute/translate/export）随核心管线接线整体换源
/// （TODO(R2)：stageById 键与 stageName 查表换 canonical id，用户语
/// 展示名下沉为呈现层映射）。
sealed class ShellEvent {
  const ShellEvent();
}

/// 回声心跳：携带全局单调序号。
class EchoHeartbeat extends ShellEvent {
  const EchoHeartbeat(this.seq, this.payload);

  final BigInt seq;
  final String payload;
}

/// 工序阶段变化（契约目录事件名）。
class TaskStageChanged extends ShellEvent {
  const TaskStageChanged({
    required this.stageId,
    required this.status,
    required this.percent,
  });

  final String stageId;
  final StageStatus status;
  final int percent;
}

enum StageStatus { waiting, running, done }

/// 工序定义（演示占位；顺序语义来自 04 §4「工序顺序不可颠倒」）。
class StageDef {
  const StageDef(this.id, this.name, this.note);

  final String id;
  final String name;
  final String note;
}

const List<StageDef> demoStages = [
  StageDef('extract', '提取音频', '从素材中取出声音'),
  StageDef('transcribe', '识别语音', '无字幕时生成带时间点的文稿'),
  StageDef('parse', '解析字幕', '读取自带字幕并按时间排序'),
  StageDef('segment', '逐句切分', '把长文稿切成完整句子'),
  StageDef('rewrite', '文稿润色', '去掉结巴与口头语，只动句内'),
  StageDef('mute', '静音处理', '对应声音同步消音，长度不变'),
  StageDef('translate', '翻译译文', '以润色稿为源生成母语译文'),
  StageDef('store', '保存进度', '结果存入本机，可随时续跑'),
];

/// 演示驱动专用：阶段名查表。
String stageName(String id) =>
    demoStages.firstWhere((s) => s.id == id, orElse: () => StageDef(id, id, '')).name;
