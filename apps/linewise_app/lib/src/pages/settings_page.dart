import 'package:flutter/material.dart';

import '../shell/widgets.dart';
import '../theme.dart';

/// 设置页骨架：分组列表占位（可编辑设置随正式版接入）。
class SettingsPage extends StatelessWidget {
  const SettingsPage({super.key});

  @override
  Widget build(BuildContext context) {
    return ListView(
      padding: const EdgeInsets.all(18),
      children: [
        Row(
          children: [
            const Text('设置', style: TextStyle(fontSize: 18, fontWeight: FontWeight.w600)),
            const SizedBox(width: 10),
            const Text('本版仅展示分组与说明，编辑能力随正式版接入',
                style: TextStyle(fontSize: 12, color: ShellColors.fg1)),
          ],
        ),
        const SizedBox(height: 14),
        ConstrainedBox(
          constraints: const BoxConstraints(maxWidth: 720),
          child: Column(
            crossAxisAlignment: CrossAxisAlignment.stretch,
            children: const [
              Panel(
                title: '语音识别',
                child: Column(children: [
                  SettingRow('识别方式', '本机识别（推荐）'),
                  SettingRow('识别密钥', '未配置'),
                ]),
              ),
              SizedBox(height: 12),
              Panel(
                title: '文稿润色',
                child: Column(children: [
                  SettingRow('润色服务', '未配置'),
                  SettingRow('润色密钥', '未配置'),
                  SettingRow('双重校对', '开启（用另一家服务复核改动）'),
                ]),
              ),
              SizedBox(height: 12),
              Panel(
                title: '翻译',
                child: Column(children: [
                  SettingRow('译文语言', '中文'),
                  SettingRow('重复句子自动复用译文', '开启'),
                ]),
              ),
              SizedBox(height: 12),
              Panel(
                title: '播放',
                child: Column(children: [
                  SettingRow('默认倍速', '1.0'),
                  SettingRow('句末自动暂停', '开（精听模式）'),
                  SettingRow('译文显示', '双语'),
                ]),
              ),
              SizedBox(height: 12),
              Panel(
                title: '数据与隐私',
                child: Column(children: [
                  SettingRow('学习记录', '仅存本机'),
                  SettingRow('账号', '无需注册'),
                  SettingRow('导出学习记录', '正式版开放'),
                  SettingRow('清空本地记录', '正式版开放'),
                ]),
              ),
            ],
          ),
        ),
      ],
    );
  }
}
