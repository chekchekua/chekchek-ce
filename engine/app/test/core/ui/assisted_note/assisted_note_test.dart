// Tests `AssistedNote`, the strip over a form that a module filled: it says
// what was put and undoes it by its button and by Ctrl+Z outside a text field
// with typing of its own.
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/core/api/assisted_edits.dart';
import 'package:oblik/core/theme/app_theme.dart';
import 'package:oblik/core/ui/assisted_note/assisted_note.dart';

import '../../../harness_core/harness.dart';

Future<ScreenHarness> _pump(WidgetTester tester, VoidCallback undo) async {
  await tester.pumpWidget(
    MaterialApp(
      theme: AppTheme.of(),
      home: Scaffold(
        body: Focus(
          canRequestFocus: false,
          onKeyEvent: (_, event) => undoAssistedOnKey(event, undo),
          child: Column(
            children: [
              AssistedNote(
                text: assistedText('Помічник', 2, removed: 1),
                onUndo: undo,
              ),
              const Focus(autofocus: true, child: SizedBox(height: 20)),
              const TextField(key: Key('question')),
            ],
          ),
        ),
      ),
    ),
  );
  await tester.pumpAndSettle();
  return ScreenHarness(tester);
}

void main() {
  testWidgets('the text and the button', (tester) async {
    var undone = 0;
    final screen = await _pump(tester, () => undone++);
    final note = screen.first(AssistedNoteHarness.kind);
    expect(note.message, 'Помічник заповнив 2 поля й прибрав 1 рядок');
    await note.undo();
    expect(undone, 1);
  });

  testWidgets('Ctrl+Z undoes, Ctrl+Shift+Z does not', (tester) async {
    var undone = 0;
    final screen = await _pump(tester, () => undone++);
    await screen.keys.ctrlShift(LogicalKeyboardKey.keyZ);
    expect(undone, 0);
    await screen.keys.ctrl(LogicalKeyboardKey.keyZ);
    expect(undone, 1);
  });

  testWidgets('a text field that is not of the form keeps its own Ctrl+Z', (
    tester,
  ) async {
    var undone = 0;
    final screen = await _pump(tester, () => undone++);
    final question = screen.byKey(TextFieldHarness.kind, const Key('question'));
    await question.enterText('щось');
    await screen.keys.ctrl(LogicalKeyboardKey.keyZ);
    expect(undone, 0);
  });

  test('the words of what was put', () {
    expect(assistedText('Помічник', 1), 'Помічник заповнив 1 поле');
    expect(assistedText('Помічник', 0, removed: 2), 'Помічник прибрав 2 рядки');
    expect(assistedText(null, 5), 'Заповнено 5 полів');
    expect(assistedText(null, 0, removed: 1), 'Прибрано 1 рядок');
    expect(
      assistedText(null, 1, removed: 1),
      'Заповнено 1 поле, прибрано 1 рядок',
    );
  });

  test('the paths after a removed row: those below move up, its own go', () {
    expect(
      marksAfterRemovals(
        {'goods[0].qty', 'goods[2].qty', 'goods[3].qty'},
        [(table: 'goods', row: 2), (table: 'goods', row: 0)],
      ),
      {'goods[1].qty'},
    );
  });
}
