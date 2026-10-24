import 'package:flutter/foundation.dart';

/// 一级页面按左轨排列；原快捷键 1–6 保留，课程使用 7。
enum ShellPageId { import, courses, progress, review, study, recall, settings }

extension ShellPageIdX on ShellPageId {
  /// 页面名（语义词，无技术术语——红线 3）。
  String get label => switch (this) {
    ShellPageId.import => '导入',
    ShellPageId.courses => '课程',
    ShellPageId.progress => '进度',
    ShellPageId.review => '审查',
    ShellPageId.study => '学习',
    ShellPageId.recall => '复习',
    ShellPageId.settings => '设置',
  };

  /// 左轨图标（Unicode 字形，等宽渲染）。
  String get glyph => switch (this) {
    ShellPageId.import => '⤓',
    ShellPageId.courses => '▤',
    ShellPageId.progress => '◔',
    ShellPageId.review => '≡',
    ShellPageId.study => '▶',
    ShellPageId.recall => '↻',
    ShellPageId.settings => '⚙',
  };

  /// 快捷键提示（课程为 7，其余保留原键位）。
  String get hint => switch (this) {
    ShellPageId.import => '1',
    ShellPageId.courses => '7',
    ShellPageId.progress => '2',
    ShellPageId.review => '3',
    ShellPageId.study => '4',
    ShellPageId.recall => '5',
    ShellPageId.settings => '6',
  };
}

/// 路由栈模型——红线 2：栈深 ≤ 2。
///
/// 一级页互为平级（左轨 / 快捷键切换，回到根层）；跨页跳转（如
/// 导入页「打开演示素材」→ 学习页）只入栈一层，任意页面至多一次
/// 返回（Android 返回键 / Esc 同效）即可到达上级或退出。
class ShellNav extends ChangeNotifier {
  ShellPageId _root = ShellPageId.import;
  ShellPageId? _pushed;
  String? _reviewMaterialId;
  String? _reviewSentenceId;
  String? get reviewMaterialId => _reviewMaterialId;
  String? get reviewSentenceId => _reviewSentenceId;

  ShellPageId get root => _root;

  /// 当前展示页：跳转层优先。
  ShellPageId get current => _pushed ?? _root;

  bool get isPushed => _pushed != null;

  /// 1 = 根层一级页；2 = 根层 + 一层跳转。恒 ≤ 2（红线 2）。
  int get depth => _pushed == null ? 1 : 2;

  /// 左轨 / 快捷键 / 命令面板：切换一级页并清空跳转层。
  void selectRoot(ShellPageId page) {
    if (_root == page && _pushed == null && _reviewSentenceId == null) return;
    _reviewMaterialId = null;
    _reviewSentenceId = null;
    _root = page;
    _pushed = null;
    notifyListeners();
  }

  /// 跨页跳转：只允许一层（重复 push 视为换目标，不加深）。
  void push(ShellPageId page) {
    if (_pushed == page && _reviewSentenceId == null) return;
    _reviewMaterialId = null;
    _reviewSentenceId = null;
    _pushed = page;
    notifyListeners();
  }

  /// An explicit learning-page action only. This is a navigation target,
  /// never a review verdict or permission to use a course.
  void openSentenceReview({
    required String materialId,
    required String sentenceId,
  }) {
    _reviewMaterialId = materialId;
    _reviewSentenceId = sentenceId;
    _pushed = ShellPageId.review;
    notifyListeners();
  }

  /// 返回：清空跳转层。根层时无操作（交还系统返回 = 退出）。
  void pop() {
    if (_pushed == null) return;
    _pushed = null;
    _reviewMaterialId = null;
    _reviewSentenceId = null;
    notifyListeners();
  }
}
