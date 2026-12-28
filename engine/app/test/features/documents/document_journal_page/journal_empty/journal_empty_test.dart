// The empty journal: a month without documents must not look like a base
// without them.
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';

import '../../../../harness_core/harness.dart';
import '../../../../support/fake_rpc.dart';
import '../../../../support/fixtures.dart';
import '../../../../support/test_app.dart';
import 'journal_empty_harness.dart';

const _journal = '/documents?type=trade.sales_invoice';

/// March 2026 (the working period) has no documents; January has two, May one.
FakeRpc _rpc({bool any = true}) => standardRpc()
  ..on('doc.list', (p) {
    final from = p['from'] as String? ?? '0000-00-00';
    final to = p['to'] as String? ?? '9999-99-99';
    final found = [
      if (any)
        for (final (id, date) in const [
          ('0192f000-0000-7000-8000-0000000000e1', '2026-01-12'),
          ('0192f000-0000-7000-8000-0000000000e2', '2026-01-20'),
          ('0192f000-0000-7000-8000-0000000000e3', '2026-05-06'),
        ])
          if (date.compareTo(from) >= 0 && date.compareTo(to) <= 0)
            {...invoiceJson(), 'id': id, 'date': date},
    ];
    final rows = p['ascending'] == true ? found : found.reversed.toList();
    return {
      'items': rows.take(p['limit'] as int? ?? 100).toList(),
      'total': found.length,
    };
  })
  ..onValue('ui.prefs.set', {'values': <String, Object?>{}});

void main() {
  testWidgets('names the documents of the other dates, and «Показати їх» '
      'widens the dates for this visit', (tester) async {
    final rpc = _rpc();
    final app = await pumpApp(tester, rpc, location: _journal);
    final empty = app.journal.first(JournalEmptyHarness.kind);
    expect(empty, showsTextContaining('01.03.2026–31.03.2026 немає'));
    expect(
      empty,
      showsTextContaining(
        'раніше — 2 (з 12.01.2026), пізніше — 1 (до 06.05.2026)',
      ),
    );
    await empty.show.tap();
    expect(app.journal.table.rowCount, 3);
    expect(app.journal.from.text, '12.01.2026');
    expect(app.journal.to.text, '06.05.2026');
    // One-off: the saved filter of the kind stays as it was.
    expect(rpc.paramsOf('ui.prefs.set').toString(), isNot(contains('custom')));
  });

  testWidgets('the button is reached from the keyboard', (tester) async {
    final app = await pumpApp(tester, _rpc(), location: _journal);
    final empty = app.journal.first(JournalEmptyHarness.kind);
    for (var i = 0; i < 40 && !empty.show.hasFocus; i++) {
      await app.screen.keys.send(LogicalKeyboardKey.tab);
    }
    expect(empty.show.hasFocus, isTrue);
    await app.screen.keys.enter();
    expect(app.journal.table.rowCount, 3);
  });

  testWidgets('without documents on any date there is nothing to show', (
    tester,
  ) async {
    final app = await pumpApp(tester, _rpc(any: false), location: _journal);
    final empty = app.journal.first(JournalEmptyHarness.kind);
    expect(empty, showsTextContaining('немає'));
    expect(empty.show, isNotShown);
  });
}
