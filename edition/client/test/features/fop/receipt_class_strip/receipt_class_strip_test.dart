// «Класифікувати» of a money document of a payer with an income book (the
// single tax, an entrepreneur on the general system): the strip over the form
// and the entry of «⋮» (`fop.receiptClass.get`, `fop.receipt.classify`).
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';

import '../../../../../../engine/app/test/harness_core/harness.dart';
import '../../../../../../engine/app/test/support/fake_rpc.dart';
import '../../../../../../engine/app/test/support/fixtures.dart';
import '../../../../../../engine/app/test/support/test_app.dart';
import '../../../../../../modules/fop/client/test/features/fop/receipt_class_strip/receipt_class_strip_harness.dart';

const _receipt = <String, Object?>{
  'code': 'cash.bank_receipt',
  'label': 'Надходження на банківський рахунок',
  'labelPlural': 'Надходження на банківський рахунок',
  'module': 'cash',
  'fields': [
    {'name': 'amount', 'label': 'Сума', 'kind': 'AMOUNT'},
  ],
  'tables': <Object?>[],
  'related': [
    {
      'kind': 'REGISTER',
      'label': 'Природа руху коштів',
      'code': 'money_nature',
    },
  ],
  'postable': true,
};

const _kinds = [
  {'value': 'AUTO', 'label': 'За операцією документа'},
  {'value': 'SALE', 'label': 'Дохід від продажу'},
  {'value': 'OTHER', 'label': 'Інший дохід'},
  {'value': 'NONE', 'label': 'Не дохід', 'hint': 'Позика, власні кошти'},
];

FakeRpc _rpc({
  String kind = 'FOP',
  String taxSystem = 'SINGLE_3',
  required JsonMap classified,
}) {
  final rpc = standardRpc();
  final catalogs = rpc.handlerOf('catalog.list')!;
  return rpc
    ..on('catalog.list', (p) async {
      if (p['type'] != 'organization') return catalogs(p);
      return page([
        {
          'id': orgId,
          'code': '0001',
          'name': 'ФОП Тестенко Т. Т.',
          'isGroup': false,
          'deletionMark': false,
          'data': {
            'edrpou': '2680821211',
            'kind': kind,
            'taxSystem': taxSystem,
            'vatPayer': false,
          },
        },
      ]);
    })
    ..onValue('meta.documentTypes', [salesInvoiceMeta, _receipt])
    ..onValue('doc.get', {
      ...invoiceJson(status: 'POSTED'),
      'type': 'cash.bank_receipt',
      'header': {'amount': '12300.00'},
      'tables': <String, Object?>{},
    })
    ..onValue('fop.receiptClass.get', classified)
    ..onValue('fop.receipt.classify', {'docId': invoiceId, 'kind': 'NONE'});
}

void main() {
  testWidgets('money of an unknown nature: the strip says the month will not '
      'close, «Класифікувати» sends the choice', (tester) async {
    final rpc = _rpc(
      classified: {
        'applies': true,
        'kind': 'AUTO',
        'manual': false,
        'kinds': _kinds,
        'label': 'потребує класифікації',
        'needsDecision': true,
      },
    );
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final strip = app.documentForm.receiptClass;
    expect(strip.banner, showsTextContaining('місяць не закриється'));

    final dialog = await strip.classify();
    await dialog.form.field('kind').choose('Не дохід');
    await dialog.form.field('comment').enterText('Помилковий платіж');
    await dialog.submit();
    expect(rpc.lastParams('fop.receipt.classify'), {
      'id': invoiceId,
      'kind': 'NONE',
      'comment': 'Помилковий платіж',
    });
  });

  testWidgets('a document that classifies itself has no strip, the entry of '
      '«⋮» changes it', (tester) async {
    final rpc = _rpc(
      classified: {
        'applies': true,
        'kind': 'AUTO',
        'manual': false,
        'kinds': _kinds,
        'label': 'Дохід від продажу',
        'needsDecision': false,
      },
    );
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    expect(app.documentForm.receiptClass.banner, isNotShown);

    final dialog = await app.documentForm.classifyFromMenu();
    await dialog.form.field('kind').choose('Інший дохід');
    await dialog.submit();
    expect(rpc.lastParams('fop.receipt.classify')['kind'], 'OTHER');
  });

  testWidgets('an entrepreneur on the general system classifies too: the '
      'month closes no other way', (tester) async {
    final rpc = _rpc(
      taxSystem: 'GENERAL',
      classified: {
        'applies': true,
        'kind': 'AUTO',
        'manual': false,
        'kinds': _kinds,
        'label': 'потребує класифікації',
        'needsDecision': true,
      },
    );
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final strip = app.documentForm.receiptClass;
    expect(strip.banner, showsTextContaining('Невідомо, чи є ці кошти'));

    final dialog = await strip.classify();
    await dialog.form.field('kind').choose('Інший дохід');
    await dialog.submit();
    expect(rpc.lastParams('fop.receipt.classify')['kind'], 'OTHER');
  });

  testWidgets('a legal entity on the general system is not asked', (
    tester,
  ) async {
    final rpc = _rpc(kind: 'LEGAL', taxSystem: 'GENERAL', classified: const {});
    await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    expect(rpc.calls.any((c) => c.method == 'fop.receiptClass.get'), isFalse);
  });
}
