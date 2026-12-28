// Tests which columns a table of a document shows: a column nothing can be
// said in only takes room, so it is there when a row needs it.
import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/core/json.dart';
import 'package:oblik/core/routes.dart';

import '../../../harness_core/harness.dart';
import '../../../proof/proof_fixtures.dart';
import '../../../support/fake_rpc.dart';
import '../../../support/test_app.dart';

/// Bottles to a warehouse: «Роздрібна ціна» only for a shop (`toShop` is what
/// the program knows of the row), «Розподіл» only for the parts a document
/// came with.
JsonMap _goods({List<JsonMap> after = const []}) => {
  'name': 'goods',
  'label': 'Товари',
  'fields': [
    fieldOf('note', 'Назва', 'STRING'),
    {...fieldOf('toShop', 'Магазин', 'BOOL', readOnly: true), 'hidden': true},
    {
      ...fieldOf('retailPrice', 'Роздрібна ціна', 'PRICE'),
      'visibleWhen': {
        'field': 'toShop',
        'in': ['true'],
      },
    },
    fieldOf('split', 'Розподіл', 'ANALYTICS_SPLIT'),
    ...after,
  ],
};

FakeRpc _rpc(List<JsonMap> rows, {List<JsonMap> after = const []}) {
  final act = tastingAct();
  return proofRpc(
    meta: tastingMeta(
      tables: [
        _goods(after: after),
        marksTable(),
        costsTable(),
      ],
    ),
    act: {
      ...act,
      'tables': {...asJsonMap(act['tables']), 'goods': rows},
    },
  );
}

const _retail = 'Роздрібна ціна';

/// A shop, whose first name is changed and the cursor put on «Роздрібна ціна»
/// while the answer, by which the warehouse is no shop, is still on its way.
Future<({TableSectionGridHarness goods, Future<void> Function() answer})>
_leavingShop(
  WidgetTester tester, {
  List<JsonMap> after = const [],
  Size window = const Size(1280, 700),
}) async {
  final rpc = _rpc([
    {'note': 'Мерло', 'toShop': true},
    {'note': 'Рислінг', 'toShop': true},
  ], after: after);
  final app = await pumpApp(
    tester,
    rpc,
    location: AppRoutes.document(actId),
    window: window,
    store: const {'session.period': '2026-03'},
  );
  await app.documentForm.showTable('goods');
  final goods = app.documentForm.table('goods');
  // A pending recalculation keeps a busy bar running.
  HarnessSettle.framesOnly();
  final come = Completer<void>();
  rpc.on('doc.recalculate', (p) async {
    await come.future;
    final doc = deepCopyMap(asJsonMap(p['doc']));
    for (final row in asJsonList(asJsonMap(doc['tables'])['goods'])) {
      asJsonMap(row)['toShop'] = false;
    }
    return doc;
  });
  await goods.select(0, 'Назва');
  await goods.typeKeys('М');
  await goods.enter();
  await goods.select(1, _retail);
  return (
    goods: goods,
    answer: () async {
      come.complete();
      await goods.settle();
    },
  );
}

void main() {
  for (final (what, rows, columns) in [
    ('a table without rows', <JsonMap>[], ['Назва']),
    (
      'rows no condition holds in',
      [
        {'note': 'Мерло', 'toShop': false},
        {'note': 'Рислінг', 'toShop': false},
      ],
      ['Назва'],
    ),
    (
      'one row of a shop',
      [
        {'note': 'Мерло', 'toShop': false},
        {'note': 'Рислінг', 'toShop': true},
      ],
      ['Назва', 'Роздрібна ціна'],
    ),
    (
      'a row that keeps a value',
      [
        {'note': 'Мерло', 'toShop': false, 'retailPrice': '150.0000'},
      ],
      ['Назва', 'Роздрібна ціна'],
    ),
    (
      'a row with parts',
      [
        {
          'note': 'Мерло',
          'toShop': false,
          'split': {'parts': <JsonMap>[]},
        },
      ],
      ['Назва', 'Розподіл'],
    ),
  ]) {
    testWidgets('$what: ${columns.join(', ')}', (tester) async {
      final app = await pumpApp(
        tester,
        _rpc(rows),
        location: AppRoutes.document(actId),
        window: const Size(1280, 700),
        store: const {'session.period': '2026-03'},
      );
      await app.documentForm.showTable('goods');
      expect(app.documentForm.table('goods').columns, columns);
    });
  }

  final qty = fieldOf('qty', 'Кількість', 'QTY');
  for (final (where, after) in [
    ('the last one', <JsonMap>[]),
    ('one before another', [qty]),
  ]) {
    testWidgets('the column being typed in, $where, stays when the answer '
        'leaves nothing in it, and the number goes there', (tester) async {
      final (:goods, :answer) = await _leavingShop(tester, after: after);
      await goods.typeLikeBrowser('150');

      await answer();
      expect(goods.isEditing, isTrue);
      expect(goods.columns, contains(_retail));
      await goods.enter();

      final row = goods.rowData[1];
      expect('${row['retailPrice']}', startsWith('150'));
      expect(row['qty'], isNull);
      expect(goods.rowData[0]['retailPrice'], isNull);
    });
  }

  testWidgets('so does the field being typed in on the card of a phone', (
    tester,
  ) async {
    final (:goods, :answer) = await _leavingShop(
      tester,
      window: const Size(390, 844),
    );
    expect(goods.showsCards, isTrue);
    await goods.typeLikeBrowser('150');

    await answer();
    expect(goods.isEditing, isTrue);
    expect(goods.editorText, '150');
    await goods.enter();

    expect('${goods.rowData[1]['retailPrice']}', startsWith('150'));
    expect(goods.rowData[0]['retailPrice'], isNull);
  });

  testWidgets('the column under the cursor stays too: a number typed after the '
      'answer goes to no other column; the column goes once the cursor leaves '
      'it', (tester) async {
    final (:goods, :answer) = await _leavingShop(tester, after: [qty]);

    await answer();
    expect(goods.columns[goods.currentCell.$2], _retail);
    await goods.typeKeys('7');
    expect(goods.isEditing, isFalse);
    expect(goods.rowData[1]['qty'], isNull);

    await goods.keys.arrowLeft();
    await goods.settle();
    expect(goods.columns, ['Назва', 'Кількість']);
    expect(goods.columns[goods.currentCell.$2], 'Назва');
  });
}
