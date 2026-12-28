// Tests «Перевірка обліку»: the check starts with the dialog and shows its
// parts, «Скасувати» stops it on the server, the result lists the violations
// before the findings with their advice and the document to open, and books in
// order say so.
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';
import 'package:oblik/features/closing/closing_api.dart';
import 'package:oblik/features/closing/integrity_check_dialog/integrity_check_dialog.dart';

import '../../../harness_core/harness.dart';
import '../../../support/dialog_host.dart';
import '../../../support/fake_jobs.dart';
import '../../../support/fake_rpc.dart';
import 'integrity_check_dialog_harness.dart';

const _org = '00000000-0000-4000-8000-0000000000aa';

const JsonMap _found = {
  'ok': false,
  'violations': [
    {
      'code': 'engine.trial_balance_balanced',
      'label': 'Оборотно-сальдова відомість збалансована',
      'norm': 'Закон № 996-XIV ст. 9',
      'message': 'Обороти за березень 2026: Дт 100,00, Кт 90,00',
      'details': <String, Object?>{},
    },
  ],
  'findings': [
    {
      'rule': 'engine.wrong_side_balance',
      'label': 'Сальдо «не з того боку»',
      'outcome': 'WARN',
      'gate': 'CLOSE',
      'message': 'Рахунок 361, ТОВ «Тест»: кредит 50,00',
      'fix': 'Перевірте оплату',
      'document': 'd1',
      'details': <String, Object?>{},
      'recorded': false,
    },
  ],
};

/// Opens the dialog over the check of the fake server.
Future<IntegrityCheckDialogHarness> _open(
  WidgetTester tester,
  FakeRpc rpc,
) async {
  final api = ClosingApi(rpc);
  await openDialog<void>(
    tester,
    (c) => showIntegrityCheckDialog(
      c,
      run: (control) => api.integrityCheck(_org, control: control),
    ),
    rpc: rpc,
  );
  return ScreenHarness(tester).integrityCheckDialog;
}

void main() {
  testWidgets('the check runs for the organization and lists what it found, '
      'the violations first', (tester) async {
    final rpc = FakeRpc();
    final job = FakeJob(rpc, 'integrity.start', total: 2, result: _found);
    final dialog = await _open(tester, rpc);
    await tester.pumpAndSettle(const Duration(seconds: 1));

    expect(job.started, {'org': _org});
    expect(dialog.progress.exists, isFalse);
    expect(
      dialog.summary.text,
      contains('Порушень — 1, попереджень і підказок — 1'),
    );
    final tiles = dialog.found.tiles;
    expect(tiles, hasLength(2));
    expect(tiles[0].text, contains('Дт 100,00, Кт 90,00'));
    expect(tiles[0].text, contains('Оборотно-сальдова відомість'));
    expect(tiles[1].text, contains('кредит 50,00'));
    expect(tiles[1].text, contains('Перевірте оплату'));
    expect(tiles[1].link.label, 'Відкрити документ');
  });

  testWidgets('books in order say so, and the check can run again', (
    tester,
  ) async {
    final rpc = FakeRpc();
    var runs = 0;
    rpc.on('integrity.start', (_) {
      runs++;
      return doneJob('integrity.start', {'ok': true, 'violations': <Object>[]});
    });
    final dialog = await _open(tester, rpc);

    expect(dialog.none.text, contains('Порушень і попереджень немає'));
    await dialog.again();
    await tester.pumpAndSettle();
    expect(runs, 2);
    expect(dialog.none.exists, isTrue);
  });

  testWidgets('«Скасувати» stops the check on the server', (tester) async {
    final rpc = FakeRpc();
    final job = FakeJob(rpc, 'integrity.start', total: 1000, result: _found);
    final api = ClosingApi(rpc);
    await openDialog<void>(
      tester,
      (c) => showIntegrityCheckDialog(
        c,
        run: (control) => api.integrityCheck(_org, control: control),
      ),
      rpc: rpc,
    );
    final dialog = ScreenHarness(tester).integrityCheckDialog;
    await dialog.progress.cancel();
    await tester.pumpAndSettle(const Duration(seconds: 1));

    expect(job.state, 'CANCELLED');
    expect(dialog.stopped.text, contains('Перевірку скасовано'));
  });
}
