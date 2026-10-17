/// 演示数据（mock）：本批壳骨架的静态展示源，正式数据由查询通道下发。
///
/// 语料取自极客原型 v0-fable 的演示讲座（熵 · 五分钟节选）；
/// clean 为原型演示中润色后的展示稿（此处为预置字符串，非壳内计算）。
class DemoSentence {
  const DemoSentence({
    required this.start,
    required this.end,
    required this.raw,
    required this.clean,
    required this.zh,
    this.changed = false,
    this.suggest = false,
  });

  final double start;
  final double end;

  /// 原始版：音频事实，逐字保留。
  final String raw;

  /// 润色稿：去掉结巴/口头语后的学习稿。
  final String clean;

  final String zh;

  /// 润色稿相对原始版有删改。
  final bool changed;

  /// 含待确认的建议修改（默认未应用）。
  final bool suggest;
}

const String demoMaterialName = '演示讲座 · 熵（节选）';
const double demoDuration = 67.4;

const List<DemoSentence> demoSentences = [
  DemoSentence(
    start: 0.8,
    end: 4.2,
    raw: "Okay, so, um, today we're going to talk about entropy.",
    clean: "Okay, so, today we're going to talk about entropy.",
    zh: '好，那么，今天我们来聊聊熵。',
    changed: true,
  ),
  DemoSentence(
    start: 4.5,
    end: 9.1,
    raw: "I- I- I think the the most common misconception is that entropy means disorder.",
    clean: "I think the most common misconception is that entropy means disorder.",
    zh: '我认为最常见的误解是：熵意味着无序。',
    changed: true,
  ),
  DemoSentence(
    start: 9.4,
    end: 13.0,
    raw: "But that's, you know, not quite right.",
    clean: "But that's, not quite right.",
    zh: '但这其实不太对。',
    changed: true,
  ),
  DemoSentence(
    start: 13.2,
    end: 18.6,
    raw: 'Entropy is about the number of macrostates, I mean microstates, '
        'that correspond to a given macrostate.',
    clean: 'Entropy is about the number of microstates, '
        'that correspond to a given macrostate.',
    zh: '熵关乎的是与某个宏观态对应的微观态数量。',
    changed: true,
  ),
  DemoSentence(
    start: 18.9,
    end: 23.4,
    raw: 'So if you have, uh, a box with, uh, a thousand particles,',
    clean: 'So if you have, a box with, a thousand particles,',
    zh: '那么如果你有一个装着一千个粒子的盒子，',
    changed: true,
  ),
  DemoSentence(
    start: 23.6,
    end: 28.0,
    raw: 'their are way more ways to spread them out than to pile them in one corner.',
    clean: 'there are way more ways to spread them out than to pile them in one corner.',
    zh: '把它们分散开的方式远多于把它们堆在一个角落。',
    changed: true,
  ),
  DemoSentence(
    start: 28.2,
    end: 32.5,
    raw: "[music] And that's the second law in a nutshell.",
    clean: "And that's the second law in a nutshell.",
    zh: '简而言之，这就是热力学第二定律。',
    changed: true,
  ),
  DemoSentence(
    start: 32.8,
    end: 38.1,
    raw: 'Boltzmann wrote this down in 1877: S equals k log W.',
    clean: 'Boltzmann wrote this down in 1877: S equals k log W.',
    zh: '玻尔兹曼在 1877 年写下了它：S = k log W。',
  ),
  DemoSentence(
    start: 38.4,
    end: 43.0,
    raw: 'The constant k is about 1.38 times ten to the minus 23 joules per kelvin.',
    clean: 'The constant k is about 1.38 times ten to the minus 23 joules per kelvin.',
    zh: '常数 k 约为 1.38×10⁻²³ 焦耳每开尔文。',
  ),
  DemoSentence(
    start: 43.2,
    end: 47.9,
    raw: 'Now, the hotter the system, the more entropy it loses when you add heat.',
    clean: 'Now, the hotter the system, the more entropy it loses when you add heat.',
    zh: '那么，系统越热，加热时它获得的熵就越多。',
    suggest: true,
  ),
  DemoSentence(
    start: 48.1,
    end: 52.6,
    raw: 'Which is kinda why, like, hot things cool down and cold things, uh, warm up.',
    clean: 'Which is kinda why, hot things cool down and cold things, warm up.',
    zh: '这差不多就是热的东西会变凉、凉的东西会变热的原因。',
    changed: true,
  ),
  DemoSentence(
    start: 52.9,
    end: 58.2,
    raw: "Alright so basically what I'm trying to say here is that "
        "entropy it's not about disorder it's about counting.",
    clean: "Alright so basically what I'm trying to say here is that "
        "entropy it's not about disorder it's about counting.",
    zh: '好吧，我基本上想说的是：熵不是关于无序，而是关于计数。',
  ),
  DemoSentence(
    start: 58.5,
    end: 63.0,
    raw: "We'll pick this up next time, so don't forget to read chapter four.",
    clean: "We'll pick this up next time, so don't forget to read chapter four.",
    zh: '我们下次接着讲，所以别忘了读第四章。',
  ),
  DemoSentence(
    start: 63.3,
    end: 66.9,
    raw: 'Thanks, everyone, see you Thursday.',
    clean: 'Thanks, everyone, see you Thursday.',
    zh: '谢谢大家，周四见。',
  ),
];

/// 复习页演示统计。
const int demoDueCount = 3;
const int demoWrongCount = 2;
const int demoMasteredCount = 9;
const int demoDictationCount = 14;

/// 错题本演示行（句序号 + 错词展示）。
const List<(int, String)> demoWrongWords = [
  (1, 'um'),
  (5, 'uh'),
  (6, 'their'),
];

/// 秒 → `mm:ss.d` 展示。
String fmtSec(double t) {
  final m = t ~/ 60;
  final s = t - m * 60;
  return '${m.toString().padLeft(2, '0')}:${s.toStringAsFixed(1).padLeft(4, '0')}';
}
