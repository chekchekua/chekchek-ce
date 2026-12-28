// Tests the table parts few items of a type fill
// (`CatalogExtension.foldedWhenEmpty`): an empty one is its tab only, so the
// fields keep the height; Ins, → and «Додати рядок» open it, and an item with
// rows shows them at once.
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/core/json.dart';
import 'package:oblik/core/modules/client_module.dart';
import 'package:oblik/core/routes.dart';
import 'package:oblik/core/ui/form_grid/form_body.dart';
import 'package:oblik/features/catalogs/catalog_extensions.dart';
import 'package:oblik/features/catalogs/catalog_item_page/catalog_tables.dart';
import 'package:oblik/features/catalogs/catalog_slots.dart';

import '../../../core/ui/form_grid/form_grid_harness.dart';
import '../../../harness_core/harness.dart';
import '../../../support/fixtures.dart';
import '../../../support/test_app.dart';

const _kitId = '0192f000-0000-7000-8000-0000000000e1';

final _kitType = <String, Object?>{
  'code': 'tasting.kit',
  'label': 'Набір',
  'labelPlural': 'Набори',
  'fields': [
    for (var i = 1; i <= 12; i++)
      {'name': 'note$i', 'label': 'Примітка $i', 'kind': 'STRING'},
  ],
  'tables': [
    {
      'name': 'parts',
      'label': 'Склад',
      'fields': [
        {'name': 'part', 'label': 'Складова', 'kind': 'STRING'},
      ],
    },
  ],
};

JsonMap _kit(List<String> parts) => {
  'id': _kitId,
  'type': 'tasting.kit',
  'code': 'Н-1',
  'name': 'Ранок',
  'isGroup': false,
  'parent': null,
  'deletionMark': false,
  'version': 1,
  'data': {
    'parts': [
      for (final p in parts) {'part': p},
    ],
  },
};

final _module = ClientModule(
  'test_kits',
  label: 'Набори',
  contributes: [
    catalogCard.on(
      'tasting.kit',
      const CatalogExtension(foldedWhenEmpty: {'parts'}),
    ),
  ],
);

Future<TestApp> _open(
  WidgetTester tester,
  List<String> parts, {
  bool folds = true,
  Size window = const Size(1280, 700),
}) => pumpApp(
  tester,
  standardRpc()
    ..onValue('meta.catalogTypes', [...catalogTypes, _kitType])
    ..onValue('ui.prefs.get', const <String, Object?>{})
    ..on('ui.prefs.set', (_) => null)
    ..on(
      'choice.links.calculate',
      (_) => {'changes': <Object?>[], 'notices': <Object?>[]},
    )
    ..on('catalog.get', (_) => _kit(parts)),
  location: AppRoutes.catalogItem('tasting.kit', _kitId),
  modules: [if (folds) _module],
  window: window,
);

void main() {
  testWidgets('an empty table part is its tab only, at the height of the '
      'strip; «Додати рядок» opens it with a row', (tester) async {
    final app = await _open(tester, const []);
    final tables = app.catalogItem.tables;
    expect(tables.tab('parts').text, 'Склад (0)');
    expect(tables.isFolded, isTrue);
    expect(tables.tabs.selectedIndex, isNull);
    expect(tables.removeRowButton, isNotShown);
    await tables.addRowButton.tap();
    expect(tables.isFolded, isFalse);
    expect(tables.grid.rowCount, 1);
    expect(tables.tab('parts').text, 'Склад (1)');
    // The last row removed: the table the user works in stays.
    await tables.grid.deleteRow();
    expect(tables.grid.rowCount, 0);
    expect(tables.isFolded, isFalse);
  });

  testWidgets('the keyboard: → on the strip opens the table empty, Ins opens '
      'it with a row to type in', (tester) async {
    var tables = (await _open(tester, const [])).catalogItem.tables;
    await tables.tabs.focus();
    await tables.keys.insertRow();
    expect(tables.grid.rowCount, 1);
    expect(tables.grid.currentCell, (0, 0));
    await tables.grid.typeCell('Кава');
    expect(tables.grid.cell(0, 'Складова').text, 'Кава');

    tables = (await _open(tester, const [])).catalogItem.tables;
    await tables.tabs.focus();
    await tables.keys.arrowRight();
    expect(tables.isFolded, isFalse);
    expect(tables.grid.rowCount, 0);
  });

  testWidgets('an item with rows, and a type that folds nothing, show the '
      'grid at once', (tester) async {
    final filled = (await _open(tester, const ['Кава'])).catalogItem.tables;
    expect(filled.isFolded, isFalse);
    expect(filled.grid.cell(0, 'Складова').text, 'Кава');
    final plain = (await _open(
      tester,
      const [],
      folds: false,
    )).catalogItem.tables;
    expect(plain.isFolded, isFalse);
    expect(plain.grid.rowCount, 0);
  });

  testWidgets('a phone: the folded table part takes the height of its strip '
      'in the scroll of the card', (tester) async {
    final app = await _open(tester, const [], window: WindowSize.phone);
    final body = app.catalogItem.first(FormBodyHarness.kind);
    expect(
      body.boxOf(FormBody.restKey).height,
      CatalogTablesPanel.foldedHeight,
    );
  });
}
