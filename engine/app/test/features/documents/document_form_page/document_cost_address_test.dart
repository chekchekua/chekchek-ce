// Tests a cost address in the header of a document: the form reads the chart of
// accounts for it, so next to the account stands its item of expenses. Without
// the chart the item the server chose is neither seen nor changed.
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';

import '../../../harness_core/harness.dart';
import '../../../support/fixtures.dart';
import '../../../support/test_app.dart';

const _item = '0192f000-0000-7000-8000-0000000000c1';

final _meta = <String, Object?>{
  ...salesInvoiceMeta,
  'fields': [
    ...asJsonList(salesInvoiceMeta['fields']),
    {
      'name': 'expense',
      'label': 'Рахунок витрат',
      'kind': 'COST_ADDRESS',
      'parts': [
        {'name': 'account', 'label': 'Рахунок витрат', 'kind': 'ACCOUNT'},
        {
          'name': 'analytics.expense_item',
          'label': 'Стаття витрат',
          'kind': 'REF',
          'refType': 'expense_item',
        },
        {
          'name': 'analytics.division',
          'label': 'Підрозділ',
          'kind': 'REF',
          'refType': 'division',
        },
      ],
    },
  ],
};

JsonMap _doc() {
  final d = invoiceJson();
  return {
    ...d,
    'header': {
      ...asJsonMap(d['header']),
      'expense': {
        'account': '92',
        'analytics': {'expense_item': _item},
      },
      r'expense.analytics.expense_item$': 'Матеріальні витрати',
    },
  };
}

void main() {
  testWidgets('the header shows the item of expenses of the account, and no '
      'part the account does not keep', (tester) async {
    final rpc = standardRpc()
      ..onValue('meta.documentTypes', [_meta])
      ..onValue('doc.get', _doc())
      ..onValue('doc.movements.get', movementsJson)
      ..onValue('meta.accounts', [
        {
          'code': '92',
          'name': 'Адміністративні витрати',
          'kind': 'A',
          'subconto': ['expense_item'],
        },
      ]);
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final form = app.documentForm;
    expect(form.field('expense.account'), isShown);
    final item = form.field('expense.analytics.expense_item');
    expect(item, isShown);
    expect(item.text, 'Матеріальні витрати');
    expect(form.field('expense.analytics.division'), isNot(isShown));
  });
}
