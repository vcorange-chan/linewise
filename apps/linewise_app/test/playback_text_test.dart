import 'package:flutter/material.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:linewise_app/src/workspace/ui.dart';

void main() {
  const sentence = <String, dynamic>{
    'sentence_id': 'repeated-words',
    'raw_text': 'uh go go 🙂 home.',
    'clean_text': 'go go 🙂 home.',
  };

  testWidgets(
    'selected track keeps Unicode and only the selected repeated word active',
    (tester) async {
      await tester.pumpWidget(
        const MaterialApp(
          home: Scaffold(
            body: SentenceText(
              sentence: sentence,
              displayText: 'go go 🙂 home.',
              playbackSpans: [
                {'text': 'go', 'active': false},
                {'text': ' ', 'active': false},
                {'text': 'go', 'active': true},
                {'text': ' 🙂 ', 'active': false},
                {'text': 'home', 'active': false},
                {'text': '.', 'active': false},
              ],
            ),
          ),
        ),
      );
      final selected = tester.widget<SelectableText>(
        find.byType(SelectableText),
      );
      final text = selected.textSpan!;
      expect(text.toPlainText(), 'go go 🙂 home.');
      final children = text.children!.cast<TextSpan>();
      expect(children[0].style?.backgroundColor, isNull);
      expect(children[2].style?.backgroundColor, isNotNull);
      expect(
        children.where((part) => part.style?.backgroundColor != null),
        hasLength(1),
      );
      expect(tester.takeException(), isNull);
    },
  );

  testWidgets(
    'old courses and reading drafts without word evidence remain readable',
    (tester) async {
      await tester.pumpWidget(
        const MaterialApp(
          home: Scaffold(
            body: SentenceText(
              sentence: sentence,
              displayText: 'uh go go 🙂 home.',
              playbackSpans: [],
            ),
          ),
        ),
      );
      final selected = tester.widget<SelectableText>(
        find.byType(SelectableText),
      );
      expect(selected.data, 'uh go go 🙂 home.');
      expect(tester.takeException(), isNull);
    },
  );
}
