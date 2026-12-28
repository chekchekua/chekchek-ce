// Tests the columns whose condition reads a field of the row («Роздрібна ціна» of
// a receipt into a shop at sale prices): a column that applies to no row is not
// shown, and a column that applies to one row is shown for the whole table. The
// last tests go over every such column of the document types of the build.
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';

import '../../../harness_core/harness.dart';
import '../../../support/fake_rpc.dart';
import '../../../support/fixtures.dart';
import '../../../support/screen_fixtures.dart';
import '../../../support/test_app.dart';

/// The sales invoice whose goods have a mark and, for a marked row only, its
/// reason, placed before the quantity.
FakeRpc _rpc(List<JsonMap> rows) {
  final meta = deepCopyMap(salesInvoiceMeta);
  final goods = asJsonMap(asJsonList(meta['tables']).first);
  final fields = asJsonList(goods['fields']);
  goods['fields'] = [
    fields.first,
    {
      'name': 'reason',
      'label': 'Причина',
      'kind': 'STRING',
      'visibleWhen': {
        'field': 'marked',
        'in': ['true'],
      },
    },
    ...fields.skip(1),
    {'name': 'marked', 'label': 'Позначено', 'kind': 'BOOL'},
  ];
  final doc = invoiceJson();
  final tables = asJsonMap(doc['tables']);
  final row = asJsonMap(asJsonList(tables['goods']).first);
  tables['goods'] = [
    for (final own in rows) {...row, ...own},
  ];
  return standardRpc()
    ..onValue('meta.documentTypes', [meta, ...documentTypes.skip(1)])
    ..onValue('doc.get', doc);
}

Future<TableSectionGridHarness> _goods(WidgetTester tester, FakeRpc rpc) async {
  final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
  return app.documentForm.table('goods');
}

/// A column of the build that depends on a field of its row.
typedef _Conditional = ({
  int type,
  String table,
  String column,
  String field,
  String value,
});

List<_Conditional> _conditionalColumns() => [
  for (final (i, type) in dumpedDocumentTypes.indexed)
    for (final table in asJsonList(asJsonMap(type)['tables']).map(asJsonMap))
      for (final f in asJsonList(table['fields']).map(asJsonMap))
        if (f['visibleWhen']
            case {'field': final String field, 'in': [final String value, ...]}
            when f['hidden'] != true && _has(table, field))
          (
            type: i,
            table: '${table['name']}',
            column: '${f['name']}',
            field: field,
            value: value,
          ),
];

bool _has(JsonMap table, String field) =>
    asJsonList(table['fields']).map(asJsonMap).any((f) => f['name'] == field);

void main() {
  testWidgets('a column that applies to no row is not shown', (tester) async {
    final goods = await _goods(
      tester,
      _rpc([
        {'marked': false},
        {'marked': false},
      ]),
    );
    expect(goods.columnNames, isNot(contains('reason')));
  });

  testWidgets('a column that applies to one row is shown', (tester) async {
    final goods = await _goods(
      tester,
      _rpc([
        {'marked': false},
        {'marked': true, 'reason': 'Зразок'},
      ]),
    );
    expect(goods.columnNames, contains('reason'));
    expect(goods.cell(0, 'Причина').text, isEmpty);
    expect(goods.cell(1, 'Причина').text, 'Зразок');
  });

  testWidgets(
    'a value kept in a row that its column does not apply to takes no '
    'width',
    (tester) async {
      double width(TableSectionGridHarness goods) =>
          goods.columnRooms().singleWhere((c) => c.column == 'reason').width;

      final blank = width(
        await _goods(
          tester,
          _rpc([
            {'marked': false},
            {'marked': true},
          ]),
        ),
      );
      final kept = width(
        await _goods(
          tester,
          _rpc([
            {'marked': false, 'reason': 'Довга причина, якої рядок не показує'},
            {'marked': true},
          ]),
        ),
      );
      expect(kept, blank);
    },
  );

  testWidgets(
    'an empty table shows a column whose condition the user decides',
    (tester) async {
      final goods = await _goods(tester, _rpc([]));
      expect(goods.columnNames, contains('reason'));
    },
  );

  testWidgets('the cursor stays on its column when another one appears', (
    tester,
  ) async {
    final goods = await _goods(
      tester,
      _rpc([
        {'marked': false},
      ]),
    );
    await goods.select(0, 'Позначено');
    await goods.keys.space();
    expect(goods.columnNames, contains('reason'));
    expect(goods.currentColumn, 'Позначено');
  });

  for (final c in _conditionalColumns()) {
    final type = asJsonMap(dumpedDocumentTypes[c.type]);
    for (final applies in [false, true]) {
      testWidgets('${type['code']}: ${c.table}.${c.column} is '
          '${applies ? 'shown' : 'hidden'} by ${c.field}', (tester) async {
        final doc = sampleDocument(type, id: sampleDocumentId(c.type));
        final shown = {
          ...doc,
          'tables': {
            ...asJsonMap(doc['tables']),
            c.table: [
              {c.field: applies ? c.value : 'OTHER_VALUE'},
            ],
          },
        };
        final app = await pumpApp(
          tester,
          screenRpc()..onValue('doc.get', shown),
          location: '/documents/${doc['id']}',
        );
        await app.documentForm.showTable(c.table);
        final columns = app.documentForm.table(c.table).columnNames;
        expect(columns.contains(c.column), applies);
      });
    }
  }
}
