import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';

import '../../../harness_core/harness.dart';
import '../../../support/fake_rpc.dart';
import '../../../support/fixtures.dart';
import '../../../support/test_app.dart';

/// The sort chosen in the demo journal must not sort the journal of a newly
/// created database. The layout preferences (`sort.*`, `journal.filter.*`,
/// `split.*`, …) belong to the open database; after another one is opened, the
/// client forgets those of the previous one and takes the new one's own.

/// `ui.prefs.get` returns [prefs], the values of the database that is open now.
FakeRpc _rpc(JsonMap Function() prefs) => standardRpc()
  ..on('ui.prefs.get', (_) => {'values': prefs()})
  ..onValue('ui.prefs.set', {'ok': true})
  ..onValue('doc.list', {
    'items': [
      {
        'id': invoiceId,
        'type': 'trade.sales_invoice',
        'typeLabel': 'Реалізація товарів і послуг',
        'number': 'РН-000012',
        'date': '2026-03-15',
        'status': 'POSTED',
        'deletionMark': false,
        'total': '1440.00',
        'comment': '',
      },
    ],
    'total': 1,
  });

void main() {
  testWidgets('a sort of one base does not sort the journal of a new base', (
    tester,
  ) async {
    var prefs = <String, Object?>{};
    final rpc = _rpc(() => prefs);
    final app = await pumpApp(tester, rpc, location: '/documents');
    await app.journal.table.sortBy('Сума');
    expect(rpc.lastParams('doc.list')['orderBy'], 'TOTAL');
    expect(app.store.getString('ui.pref.sort.journal.all'), isNotNull);

    // A new database is created and opened, with no preferences yet.
    prefs = {};
    app.feed.newGeneration();
    await app.screen.settle();
    expect(app.location, '/');
    expect(app.store.getString('ui.pref.sort.journal.all'), isNull);

    app.router.go('/documents');
    await app.screen.settle();
    expect(rpc.lastParams('doc.list').containsKey('orderBy'), isFalse);
  });

  testWidgets('the base opened next restores its own sort', (tester) async {
    var prefs = <String, Object?>{};
    final rpc = _rpc(() => prefs);
    final app = await pumpApp(tester, rpc, location: '/documents');
    await app.journal.table.sortBy('Сума');

    prefs = {
      'sort.journal.all': {'key': 'number', 'asc': true},
    };
    app.feed.newGeneration();
    await app.screen.settle();
    app.router.go('/documents');
    await app.screen.settle();
    expect(rpc.lastParams('doc.list')['orderBy'], 'NUMBER');
    expect(rpc.lastParams('doc.list')['ascending'], true);
  });
}
