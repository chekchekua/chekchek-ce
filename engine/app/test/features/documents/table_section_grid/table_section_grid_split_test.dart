// The column «Розподіл» of a table part: the parts of a row are entered through
// the API, so an empty column would promise what the screen cannot do.
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';

import '../../../harness_core/harness.dart';
import '../../../support/fake_rpc.dart';
import '../../../support/fixtures.dart';
import '../../../support/test_app.dart';

/// The sales invoice whose goods may be split; [split] is that of the first row.
FakeRpc _rpc({JsonMap? split}) {
  final meta = deepCopyMap(salesInvoiceMeta);
  final goods = asJsonMap(asJsonList(meta['tables']).first);
  goods['fields'] = [
    ...asJsonList(goods['fields']),
    {'name': 'split', 'label': 'Розподіл', 'kind': 'ANALYTICS_SPLIT'},
  ];
  final doc = invoiceJson();
  final rows = asJsonList(asJsonMap(doc['tables'])['goods']);
  if (split != null) asJsonMap(rows.first)['split'] = split;
  return standardRpc()
    ..onValue('meta.documentTypes', [meta, ...documentTypes.skip(1)])
    ..onValue('doc.get', doc);
}

void main() {
  testWidgets('no row is split: there is no column «Розподіл»', (tester) async {
    final app = await pumpApp(
      tester,
      _rpc(),
      location: '/documents/$invoiceId',
    );
    expect(
      app.documentForm.table('goods').columnNames,
      isNot(contains('split')),
    );
  });

  testWidgets('a split row shows the column', (tester) async {
    final app = await pumpApp(
      tester,
      _rpc(split: {'parts': <Object?>[]}),
      location: '/documents/$invoiceId',
    );
    expect(app.documentForm.table('goods').columnNames, contains('split'));
  });
}
