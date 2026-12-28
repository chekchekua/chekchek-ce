// Tests «Нові правила програми»: the earliest open month of the report is
// offered, a later one can be chosen with a warning, and the dialog returns
// the month.
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/format/period.dart';
import 'package:oblik/features/closing/closing_models.dart';
import 'package:oblik/features/closing/new_rules_dialog/new_rules_dialog.dart';

import '../../../harness_core/harness.dart';
import '../../../support/dialog_host.dart';
import '../../../support/fake_rpc.dart';
import 'new_rules_dialog_harness.dart';

final _held = HeldMonth(
  text: 'Звіт вивантажено, а поданим не позначено',
  from: Period(2026, 7),
  through: Period(2026, 9),
  reports: const ['«Декларація з податку на прибуток» (три квартали 2026)'],
);

void main() {
  testWidgets('the earliest open month of the report is offered', (
    tester,
  ) async {
    final answer = await openDialog<Period>(
      tester,
      (c) => showNewRulesDialog(c, held: _held),
      rpc: FakeRpc(),
    );
    final dialog = ScreenHarness(tester).first(NewRulesDialogHarness.kind);

    expect(
      dialog.explanation.text,
      contains('Декларація з податку на прибуток'),
    );
    expect(dialog.from.value, 'Липень 2026');
    expect(dialog.from.options, [
      'Липень 2026',
      'Серпень 2026',
      'Вересень 2026',
    ]);
    expect(dialog.split, isNotShown);

    await dialog.confirm();
    expect(answer.value, Period(2026, 7));
  });

  testWidgets('a later month leaves one report counted in two ways: the '
      'dialog says so', (tester) async {
    final answer = await openDialog<Period>(
      tester,
      (c) => showNewRulesDialog(c, held: _held),
      rpc: FakeRpc(),
    );
    final dialog = ScreenHarness(tester).first(NewRulesDialogHarness.kind);

    await dialog.from.choose('Вересень 2026');

    expect(dialog.split.text, contains('Місяці до Вересень 2026'));
    await dialog.confirm();
    expect(answer.value, Period(2026, 9));
  });
}
