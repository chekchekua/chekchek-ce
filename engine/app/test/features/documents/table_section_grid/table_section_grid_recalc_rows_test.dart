// Tests the cursor of a tabular section when the answer to a recalculation adds
// or removes rows above it, as the payroll does with a top-up to the minimum
// wage: what the accountant types next, or is typing already, belongs to the row
// she stands on, not to the row that now has its number.
import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';

import '../../../harness_core/harness.dart';
import '../../../support/fixtures.dart';
import '../../../support/test_app.dart';

const _qty = 'Кількість';

JsonMap _row(String id, String name, String qty, String price) => {
  'item': id,
  r'item$': name,
  'qty': qty,
  'price': price,
};

final _chair = _row(itemChairId, 'Стілець офісний', '2.000', '600.0000');
final _desk = _row(itemTableId, 'Стіл письмовий', '3.000', '100.0000');
final _cabinet = _row(
  '0192f000-0000-7000-8000-0000000000c3',
  'Шафа',
  '4.000',
  '50.0000',
);

/// The row the recalculation derives from the one above it.
final _derived = _row(itemChairId, 'Стілець офісний', '1.000', '5.0000');

/// The form with [rows] in «Товари». The first quantity is changed and the
/// cursor is on that of row [cursor], while the answer, which makes [change] of
/// the rows, is still on its way.
Future<({TestApp app, TableSectionGridHarness goods, _Answer answer})> _waiting(
  WidgetTester tester, {
  required List<JsonMap> rows,
  required int cursor,
  required List<Object?> Function(List<Object?> rows) change,
}) async {
  final rpc = standardRpc()
    ..on('doc.get', (p) {
      final doc = invoiceJson();
      asJsonMap(doc['tables'])['goods'] = [
        for (final r in rows) deepCopyMap(r),
      ];
      return doc;
    });
  final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
  final goods = app.documentForm.table('goods');
  // A pending recalculation keeps a busy bar running.
  HarnessSettle.framesOnly();
  final answer = _Answer(goods);
  rpc.on('doc.recalculate', (p) async {
    await answer._come.future;
    final doc = deepCopyMap(asJsonMap(p['doc']));
    final tables = asJsonMap(doc['tables']);
    if (!answer._given) tables['goods'] = change(asJsonList(tables['goods']));
    answer._given = true;
    return recalcInvoice({...doc, 'tables': tables});
  });
  await goods.select(0, _qty);
  await goods.typeKeys('5');
  await goods.enter();
  await goods.select(cursor, _qty);
  return (app: app, goods: goods, answer: answer);
}

class _Answer {
  _Answer(this._goods);

  final TableSectionGridHarness _goods;
  final _come = Completer<void>();

  /// The rows change in the first answer only; the later ones find them so.
  bool _given = false;

  Future<void> arrives() async {
    _come.complete();
    await _goods.settle();
  }
}

/// Adds the derived row below the first one.
List<Object?> _adds(List<Object?> rows) => [
  rows.first,
  deepCopyMap(_derived),
  ...rows.skip(1),
];

/// Removes the second row, which is no longer due.
List<Object?> _removes(List<Object?> rows) => [rows.first, ...rows.skip(2)];

/// The rows as «item × quantity».
List<String> _quantities(TableSectionGridHarness goods) => [
  for (final r in goods.rowData) '${r[r'item$']} × ${r['qty']}',
];

void main() {
  for (final (what, rows, cursor, change, after) in [
    ('adds a row above', [_chair, _desk, _cabinet], 1, _adds, 2),
    (
      'removes a row above',
      [_chair, _derived, _desk, _cabinet],
      2,
      _removes,
      1,
    ),
  ]) {
    testWidgets('the answer $what: the cursor stays on its row, and the next '
        'amount goes there', (tester) async {
      final (app: _, :goods, :answer) = await _waiting(
        tester,
        rows: rows,
        cursor: cursor,
        change: change,
      );

      await answer.arrives();
      expect(goods.currentCell.$1, after);
      await goods.typeKeys('7');
      await goods.enter();

      final typed = _quantities(goods);
      expect(typed[after], 'Стіл письмовий × 7.000');
      expect(typed.last, 'Шафа × 4.000');
      expect(typed.where((r) => r.endsWith('× 7.000')), hasLength(1));
    });

    testWidgets('the answer $what while a cell is typed: the whole number goes '
        'to its row', (tester) async {
      final (app: _, :goods, :answer) = await _waiting(
        tester,
        rows: rows,
        cursor: cursor,
        change: change,
      );
      await goods.typeKeys('7');

      await answer.arrives();
      expect(goods.isEditing, isTrue);
      expect(goods.currentCell.$1, after);
      await goods.typeLikeBrowser('5');
      await goods.enter();

      final typed = _quantities(goods);
      expect(typed[after], 'Стіл письмовий × 75.000');
      expect(typed.where((r) => r.endsWith('× 75.000')), hasLength(1));
    });
  }

  testWidgets('the answer adds a row above while the picker of a cell is open: '
      'the choice goes to its row', (tester) async {
    final (:app, :goods, :answer) = await _waiting(
      tester,
      rows: [_chair, _cabinet, _desk],
      cursor: 1,
      change: _adds,
    );
    await goods.select(1, 'Номенклатура');
    await goods.openPicker();

    await answer.arrives();
    await app.screen.picker.chooseText('Стілець офісний');

    expect(_quantities(goods), [
      'Стілець офісний × 5.000',
      'Стілець офісний × 1.000',
      'Стілець офісний × 4.000',
      'Стіл письмовий × 3.000',
    ]);
  });

  testWidgets('the answer removes the row under the cursor: typing goes to no '
      'other row until one is chosen', (tester) async {
    final (:app, :goods, :answer) = await _waiting(
      tester,
      rows: [_chair, _derived, _desk, _cabinet],
      cursor: 1,
      change: _removes,
    );

    await answer.arrives();
    expect(
      app.screen.snack.message,
      'Рядка, на якому стояв курсор, у таблиці вже немає. Виберіть рядок, щоб '
      'вводити далі.',
    );
    final before = _quantities(goods);
    await goods.typeKeys('9');
    await goods.deleteRow();
    expect(goods.isEditing, isFalse);
    expect(_quantities(goods), before);

    await goods.keys.arrowDown();
    await goods.typeKeys('9');
    await goods.enter();
    expect(_quantities(goods)[1], 'Стіл письмовий × 9.000');
  });

  testWidgets(
    'the answer removes a blank row under the cursor: nothing to tell, '
    'and typing waits for a row',
    (tester) async {
      final (:app, :goods, :answer) = await _waiting(
        tester,
        rows: [_chair, const {}, _desk],
        cursor: 1,
        change: _removes,
      );

      await answer.arrives();
      expect(app.screen.snack, isNotShown);
      await goods.typeKeys('9');
      expect(goods.isEditing, isFalse);
      expect(app.screen.snack.message, contains('Виберіть рядок'));
    },
  );

  testWidgets('the answer removes the row of the cell being typed: the number '
      'is not written elsewhere, and the user is told', (tester) async {
    final (:app, :goods, :answer) = await _waiting(
      tester,
      rows: [_chair, _derived, _desk, _cabinet],
      cursor: 1,
      change: _removes,
    );
    await goods.typeLikeBrowser('98');

    await answer.arrives();
    expect(goods.isEditing, isFalse);
    expect(
      app.screen.snack.message,
      'Рядка, на якому стояв курсор, у таблиці вже немає, введене «98» не '
      'записано. Виберіть рядок, щоб вводити далі.',
    );
    await goods.enter();
    expect(_quantities(goods), [
      'Стілець офісний × 5.000',
      'Стіл письмовий × 3.000',
      'Шафа × 4.000',
    ]);
  });
}
