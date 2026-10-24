import 'package:flutter/material.dart';

import '../shell/nav_model.dart';
import '../workspace/course_library.dart';
import '../workspace/ui.dart';

class CoursesPage extends StatelessWidget {
  const CoursesPage({super.key, required this.nav});
  final ShellNav nav;

  @override
  Widget build(BuildContext context) => WorkspacePage(
    title: '我的课程',
    children: [
      const Text('这里显示已保存的课程与阅读稿，删除制课任务后仍可打开。'),
      const SizedBox(height: 16),
      CourseLibrary(key: const ValueKey('courses-library'), nav: nav),
    ],
  );
}
