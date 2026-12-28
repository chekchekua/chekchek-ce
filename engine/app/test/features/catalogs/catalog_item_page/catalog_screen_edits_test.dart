// Tests the changes that a module puts into the open card of a catalog item
// through the screen context (`ScreenContextReader.applyEdits`), as if the user
// typed them: the same links of the server, the choice filter of a reference,
// the table parts. All the changes apply or none; the changed fields are marked
// until the save; «Повернути, як було» and Ctrl+Z restore the card; nothing is
// saved.
import 'dart:convert';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/api/ledger_api.dart';
import 'package:oblik/core/json.dart';
import 'package:oblik/core/models/models.dart';
import 'package:oblik/core/routes.dart';
import 'package:oblik/core/screen_edits.dart';
import 'package:oblik/features/catalogs/catalog_item_page/catalog_screen_edits.dart';
import 'package:oblik/shell/screen_context.dart';

import '../../../harness_core/harness.dart';
import '../../../support/choice_fixtures.dart';
import '../../../support/fake_rpc.dart';
import '../../../support/fixtures.dart';
import '../../../support/fixtures_catalog_tables.dart';
import '../../../support/test_app.dart';

/// Sugar is marked for deletion: the picker of the row does not offer it.
Set<String> _notOffered = const {};

FakeRpc _rpc({JsonMap Function()? bom}) => standardRpc()
  ..onValue('meta.catalogTypes', [...catalogTypes, bomType])
  ..onValue('ui.prefs.get', const <String, Object?>{})
  ..on('ui.prefs.set', (_) => null)
  ..onValue('doc.list', page([]))
  // The link of the server: another product clears the quantity basis.
  ..on('choice.links.calculate', (p) {
    final changed = asJsonList(p['changed']);
    return {
      'changes': [
        if (changed.contains('product')) {'path': 'data.qtyBase', 'value': '1'},
      ],
      'notices': [
        if (changed.contains('product'))
          {'field': 'data.qtyBase', 'message': 'Кількість узято з продукту'},
      ],
    };
  })
  ..on(
    'catalog.list',
    (p) => page([
      for (final i in [...items, ...materials])
        if (i['id'] == p['around'] && !_notOffered.contains(i['id'])) i,
    ]),
  )
  ..on('catalog.get', (p) {
    if (p['id'] == bomId) return (bom ?? bomJson)();
    return [
      ...counterparties,
      ...items,
      ...materials,
    ].firstWhere((i) => i['id'] == p['id']);
  });

Future<(TestApp, CatalogItemHarness, FakeRpc)> _open(
  WidgetTester tester, {
  JsonMap Function()? bom,
  Size window = const Size(1600, 1000),
}) async {
  _notOffered = const {};
  final rpc = _rpc(bom: bom);
  final app = await pumpApp(
    tester,
    rpc,
    location: AppRoutes.catalogItem('production.bom', bomId),
    window: window,
  );
  return (app, app.catalogItem, rpc);
}

ScreenContextReader _screen(TestApp app) =>
    app.container.read(screenContextProvider);

ScreenObject _object(TestApp app) => _screen(app).read().object!;

Future<ScreenEditResult> _apply(
  TestApp app,
  List<ScreenEdit> edits, {
  String? stamp,
}) async {
  final result = await _screen(app).applyEdits(
    ScreenEdits(
      target: const ScreenEditTarget(
        kind: 'catalogItem',
        type: 'production.bom',
        id: bomId,
      ),
      stamp: stamp ?? _object(app).stamp!,
      edits: edits,
      by: 'Помічник',
    ),
  );
  await app.tester.pumpAndSettle();
  return result;
}

/// What the card holds, byte for byte, and whether it is changed.
String _state(TestApp app) {
  final o = _object(app);
  return '${jsonEncode(o.body)} unsaved=${o.unsaved}';
}

void main() {
  testWidgets('a field, the name and a new row go into the same card as if '
      'typed: marked, named by the server, not saved', (tester) async {
    final (app, card, rpc) = await _open(tester);
    expect(card.isDirty, isFalse);
    expect(_object(app).editable, isTrue);
    final result = await _apply(app, [
      const ScreenEdit.set('data.qtyBase', '10.000'),
      const ScreenEdit.set('name', 'Хліб білий, партія'),
      ScreenEdit.addRow('materials', {'item': sugarId, 'qty': '0.050'}),
    ]);
    expect(result.code, ScreenEditCode.applied, reason: '$result');
    expect(result.applied, [
      'qtyBase',
      'name',
      'materials[1].item',
      'materials[1].qty',
    ]);
    expect(card.name.text, 'Хліб білий, партія');
    expect(card.markedFields(['name', 'code', 'qtyBase', 'product']), [
      'name',
      'qtyBase',
    ]);
    final grid = card.tables.grid;
    expect(grid.rowCount, 2);
    expect(grid.cell(1, 'Матеріал').text, 'Цукор');
    expect((await grid.marksOf(1, 'Норма')).assisted, isTrue);
    expect((await grid.marksOf(0, 'Норма')).assisted, isFalse);
    expect(card.assistedNote.message, 'Помічник заповнив 4 поля');
    expect(card.isDirty, isTrue);
    expect(rpc.count('catalog.save'), 0);
    expect(rpc.lastParams('choice.links.calculate')['changed'], [
      'qtyBase',
      'name',
      'materials[1].item',
      'materials[1].qty',
    ]);
  });

  testWidgets('a filled reference is replaced, and the link of the server '
      'changes the field that depends on it', (tester) async {
    final (app, card, rpc) = await _open(tester);
    final result = await _apply(app, [
      const ScreenEdit.set('product', itemTableId),
    ]);
    expect(result.code, ScreenEditCode.applied, reason: '$result');
    expect(card.field('product').text, 'Стіл письмовий');
    expect(card.markedFields(['product', 'qtyBase']), ['product', 'qtyBase']);
    expect(asJsonMap(_object(app).body!['data'])['qtyBase'], '1');
    expect(rpc.lastParams('choice.links.calculate')['previous'], {
      'product': breadId,
    });
  });

  testWidgets('a removed row; «Повернути, як було» and Ctrl+Z bring the card '
      'back byte for byte', (tester) async {
    final (app, card, _) = await _open(tester);
    final before = _state(app);
    final stamp = _object(app).stamp;
    final edits = [
      const ScreenEdit.set('qtyBase', '5'),
      ScreenEdit.removeRow('materials', 0),
    ];
    final result = await _apply(app, edits);
    expect(result.message, 'Помічник заповнив 1 поле й прибрав 1 рядок');
    expect(card.tables.grid.rowCount, 0);
    await card.assistedNote.undo();
    await tester.pumpAndSettle();
    expect(_state(app), before);
    expect(_object(app).stamp, stamp);
    expect(card.isDirty, isFalse);
    expect(card.assistedNote.exists, isFalse);
    expect(card.markedFields(['qtyBase']), isEmpty);

    await _apply(app, edits);
    await card.tables.grid.focus();
    await card.keys.ctrl(LogicalKeyboardKey.keyZ);
    await tester.pumpAndSettle();
    expect(_state(app), before);
  });

  testWidgets('every wrong change is listed and nothing changes: an unknown '
      'field, a row that is not there, a value of the wrong shape, a hidden '
      'table part field', (tester) async {
    final (app, card, rpc) = await _open(tester);
    final before = _state(app);
    final result = await _apply(app, [
      const ScreenEdit.set('discount', '5'),
      const ScreenEdit.set('materials[7].qty', '1'),
      ScreenEdit.removeRow('goods', 0),
      const ScreenEdit.set('product', {'id': breadId}),
      const ScreenEdit.set('qtyBase', '3'),
    ]);
    expect(
      [for (final r in result.refusals) r.code],
      [
        ScreenEditCode.unknownPath,
        ScreenEditCode.unknownPath,
        ScreenEditCode.unknownPath,
        ScreenEditCode.invalidValue,
      ],
    );
    expect(_state(app), before);
    expect(card.assistedNote.exists, isFalse);
    expect(rpc.count('choice.links.calculate'), 0);
  });

  testWidgets('an item that the picker of the field does not offer is '
      'refused, and so is the whole set', (tester) async {
    final (app, _, _) = await _open(tester);
    _notOffered = {sugarId};
    final before = _state(app);
    final result = await _apply(app, [
      const ScreenEdit.set('qtyBase', '3'),
      const ScreenEdit.set('materials[0].item', sugarId),
    ]);
    expect(result.code, ScreenEditCode.referenceFiltered);
    expect(result.refusals.single.path, 'materials[0].item');
    expect(_state(app), before);
  });

  testWidgets('the card changed by the person after it was read, a value '
      'still being typed: nothing is written over it', (tester) async {
    final (app, card, _) = await _open(tester);
    final read = _object(app).stamp;
    await card.field('qtyBase').enterText('2');
    final result = await _apply(app, [
      const ScreenEdit.set('qtyBase', '9'),
    ], stamp: read);
    expect(result.code, ScreenEditCode.changed);
    expect(asJsonMap(_object(app).body!['data'])['qtyBase'], isNot('9'));
  });

  testWidgets('a card open for viewing only, an item marked for deletion: '
      'refused whole with the reason', (tester) async {
    final (app, _, _) = await _open(
      tester,
      bom: () => {
        ...bomJson(),
        'fieldStates': {
          '': {'readOnly': true, 'hint': 'Немає права змінювати специфікації'},
        },
      },
    );
    final result = await _apply(app, [const ScreenEdit.set('qtyBase', '9')]);
    expect(result.code, ScreenEditCode.notEditable);
    expect(result.message, contains('Немає права змінювати специфікації'));
    // A module knows it before it tries, in the same words.
    expect(_object(app).editable, isFalse);
    expect(_object(app).notEditable, result.message);
  });

  testWidgets('a phone: the same card shows the strip and the marks, and '
      'the row is added', (tester) async {
    final (app, card, _) = await _open(tester, window: WindowSize.phone);
    final result = await _apply(app, [
      const ScreenEdit.set('qtyBase', '10.000'),
      ScreenEdit.addRow('materials', {'item': sugarId, 'qty': '0.050'}),
    ]);
    expect(result.code, ScreenEditCode.applied, reason: '$result');
    expect(card.assistedNote.message, 'Помічник заповнив 3 поля');
    expect(card.markedFields(['qtyBase']), ['qtyBase']);
    expect(
      asJsonList(asJsonMap(_object(app).body!['data'])['materials']).length,
      2,
    );
  });

  group('a new contract opened from the field of a sale, which takes the kinds '
      '«З покупцем» and «Інший»', () {
    final item = CatalogItem.fromJson({
      'name': '',
      'data': {'org': orgId, 'kind': 'SALE'},
      'fieldStates': {
        'kind': {
          'options': ['SALE', 'OTHER'],
        },
      },
    });

    /// The links know the organization, not the field: they offer every kind.
    Future<CatalogEditsAnswer> take(ScreenEdit edit) => catalogItemWithEdits(
      LedgerApi(
        FakeRpc()..onValue('choice.links.calculate', {
          'changes': <Object?>[],
          'notices': <Object?>[],
          'fieldStates': {
            'kind': {
              'options': ['SALE', 'PURCHASE', 'OTHER'],
            },
          },
        }),
      ),
      CatalogTypeMeta.fromJson(contractType),
      item,
      ScreenEdits(
        target: const ScreenEditTarget(kind: 'catalogItem', type: 'contract'),
        stamp: '',
        edits: [edit],
        by: 'Помічник',
      ),
      choiceOf: (item, field) => (
        form: 'catalog:contract',
        field: field,
        table: null,
        org: orgId,
        date: '2026-03-31',
        values: item.data,
        row: null,
      ),
      opened: item.fieldStates,
    );

    test('takes a kind of the field and keeps the narrowed list', () async {
      final (:edited, :refused) = await take(
        const ScreenEdit.set('kind', 'OTHER'),
      );
      expect(refused, isNull);
      expect(edited!.item.data['kind'], 'OTHER');
      expect(edited.item.fieldStates.stateOf('kind').options, [
        'SALE',
        'OTHER',
      ]);
    });

    test('refuses the kind the field does not offer', () async {
      final (:edited, :refused) = await take(
        const ScreenEdit.set('kind', 'PURCHASE'),
      );
      expect(edited, isNull);
      expect(refused!.refusals.single.path, 'kind');
      expect(
        refused.refusals.single.message,
        'Значення «З постачальником» поле «Вид» у цій картці не пропонує',
      );
    });
  });
}
