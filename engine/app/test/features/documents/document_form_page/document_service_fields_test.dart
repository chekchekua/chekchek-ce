// The fields and the buttons an external service adds to a document
// (`ext.list`): the generic form shows them by the metadata, among its own.
import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';
import 'package:oblik/core/models/models.dart';
import 'package:oblik/core/rpc/rpc_exception.dart';

import '../../../harness_core/harness.dart';
import '../../../support/fake_rpc.dart';
import '../../../support/fixtures.dart';
import '../../../support/test_app.dart';
import 'based_on_harness.dart';

const _deal = 'ext.crm.dealId';
const _stage = 'ext.crm.stage';
const _note = 'ext.crm.note';
const _button = 'service-crm-refresh';

/// The answer of `ext.list`: the service CRM with two fields of the header, one
/// of the rows of the goods, a button; and a declaration for another document.
JsonMap _added({bool active = true}) => {
  'items': [
    {
      'service': 'crm',
      'serviceName': 'CRM',
      'active': active,
      'targetKind': 'DOCUMENT',
      'target': 'trade.sales_invoice',
      'version': 1,
      'fields': [
        {
          'code': 'dealId',
          'label': 'Номер угоди',
          'kind': {'type': 'STRING'},
        },
        {
          'code': 'stage',
          'label': 'Етап угоди',
          'kind': {
            'type': 'ENUM',
            'values': [
              {'code': 'NEW', 'label': 'Нова'},
              {'code': 'WON', 'label': 'Виграно'},
            ],
          },
        },
        {
          'code': 'note',
          'label': 'Нотатка CRM',
          'table': 'goods',
          'kind': {'type': 'STRING'},
        },
      ],
      'actions': [
        {'code': 'refresh', 'label': 'Оновити з CRM'},
      ],
    },
    {
      'service': 'crm',
      'serviceName': 'CRM',
      'active': active,
      'targetKind': 'DOCUMENT',
      'target': 'bank.payment',
      'version': 1,
      'fields': [
        {
          'code': 'other',
          'label': 'Чуже поле',
          'kind': {'type': 'STRING'},
        },
      ],
      'actions': <Object?>[],
    },
  ],
};

/// The invoice with a value of the service in the header.
JsonMap _invoice() {
  final doc = invoiceJson();
  return {
    ...doc,
    'header': {...asJsonMap(doc['header']), _deal: '17'},
  };
}

FakeRpc _rpc({bool active = true, JsonMap answer = const {}}) => standardRpc()
  ..onValue('doc.get', _invoice())
  ..onValue('ext.list', _added(active: active))
  ..on('doc.recalculate', (p) => asJsonMap(p['doc']))
  ..onValue('webhook.action.run', answer);

void main() {
  testWidgets('the header and the rows show the fields of the service with '
      'their values, and an edit is saved under the key of the service', (
    tester,
  ) async {
    final rpc = _rpc()..on('doc.save', (p) => asJsonMap(p['doc']));
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final form = app.documentForm;

    expect(form.field(_deal).value, '17');
    expect(form.field(_stage), isShown);
    expect(app.screen, showsText('Нотатка CRM', times: null));
    expect(app.screen, hidesText('Чуже поле'));

    await form.field(_deal).commitText('18');
    await form.save();

    final sent = asJsonMap(rpc.lastParams('doc.save')['doc']);
    expect(asJsonMap(sent['header'])[_deal], '18');
  });

  testWidgets('a service that is off: its values are read only, its button is '
      'not offered', (tester) async {
    final app = await pumpApp(
      tester,
      _rpc(active: false),
      location: '/documents/$invoiceId',
    );
    final form = app.documentForm;
    expect(form.field(_deal).value, '17');
    expect(form.field(_deal).isReadOnly, isTrue);
    expect(form.toolbarLabels, isNot(contains('Оновити з CRM')));
  });

  testWidgets('a server without the services and a failed list open the '
      'form without the fields', (tester) async {
    final rpc = standardRpc()
      ..onValue('doc.get', _invoice())
      ..onError(
        'ext.list',
        const RpcException(code: -32603, message: 'Внутрішня помилка'),
      );
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    expect(app.documentForm, isShown);
    expect(app.screen, hidesText('Номер угоди'));
  });

  testWidgets('the button sends the document as it is on the form; the values '
      'come into the form, nothing is saved', (tester) async {
    final rpc = _rpc(
      answer: {
        'message': 'Угода 17: дані оновлено',
        'patch': {
          'header': {_stage: 'WON'},
        },
      },
    );
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final form = app.documentForm;

    await form.command(_button).tap();

    final sent = rpc.lastParams('webhook.action.run');
    expect(sent['service'], 'crm');
    expect(sent['action'], 'refresh');
    expect(asJsonMap(asJsonMap(sent['doc'])['header'])[_deal], '17');
    expect(rpc.lastParams('doc.recalculate')['changed'], [_stage]);
    final now = asJsonMap(rpc.lastParams('doc.recalculate')['doc']);
    expect(asJsonMap(now['header'])[_stage], 'WON');
    expect(asJsonMap(now['header'])[_deal], '17');
    expect(form.isDirty, isTrue);
    expect(rpc.count('doc.save'), 0);
    expect(app.screen, showsText('Угода 17: дані оновлено'));
  });

  testWidgets('a row added while the service answers stays, and the message '
      'says whose rows were not taken', (tester) async {
    final answer = Completer<Object?>();
    final rpc = _rpc()
      ..on('doc.recalculate', (p) => recalcInvoice(asJsonMap(p['doc'])))
      ..on('webhook.action.run', (_) => answer.future);
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final form = app.documentForm;

    // The button turns while it waits, so the screen does not settle.
    HarnessSettle.framesOnly();
    await form.command(_button).tap();
    await form.addRowButton.tap();
    await form.table('goods').typeInto(1, 'qty', '5');
    await form.table('goods').enter();
    expect(form.table('goods').rowCount, 2);
    answer.complete({
      'patch': {
        'header': {_stage: 'WON'},
        'tables': {
          'goods': [
            {'item': itemChairId, 'qty': '2.000', 'price': '540.0000'},
          ],
        },
      },
    });
    HarnessSettle.reset();
    await tester.pumpAndSettle();

    expect(form.table('goods').rowCount, 2);
    final now = asJsonMap(rpc.lastParams('doc.recalculate')['doc']);
    final goods = asJsonList(asJsonMap(now['tables'])['goods']);
    expect(asJsonMap(goods.first)['price'], '600.0000');
    expect(asJsonMap(goods.last)['qty'], startsWith('5'));
    // What nobody touched meanwhile is taken.
    expect(asJsonMap(now['header'])[_stage], 'WON');
    expect(
      app.screen,
      showsTextContaining('Поки сервіс відповідав, ви змінили: «Товари»'),
    );
  });

  testWidgets('a type with fields of a service is still the basis of other '
      'documents: «На підставі ▾» and Alt+B', (tester) async {
    final rpc = _rpc()
      ..onValue('doc.basedOnOption.list', [
        {
          'type': 'cash.bank_receipt',
          'label': 'Надходження на банківський рахунок',
          'available': true,
          'needsPost': false,
        },
      ]);
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final form = app.documentForm;
    expect(form.field(_deal), isShown);

    expect(form.hasBasedOnButton, isTrue);
    final menu = await form.openBasedOnByKey();
    expect(menu.option('cash.bank_receipt'), isShown);
  });

  testWidgets('a service that does not answer leaves the form as it was and '
      'says why', (tester) async {
    const why = 'Сервіс «CRM»: сервіс не відповів вчасно. Документ не змінено';
    final rpc = _rpc()
      ..onError(
        'webhook.action.run',
        const RpcException(code: 1006, message: why),
      );
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final form = app.documentForm;

    await form.command(_button).tap();

    expect(app.screen, showsTextContaining('не відповів вчасно'));
    expect(form.isDirty, isFalse);
    expect(form.field(_deal).value, '17');
  });

  test('the fields come after those of the type; without a declaration the '
      'type stays the same object', () {
    final definitions = [
      for (final j in asJsonList(_added()['items']))
        ExtDefinition.fromJson(asJsonMap(j)),
    ];
    final own = salesInvoiceType;
    final type = definitions.extendDocument(own);
    expect([for (final f in type.fields) f.name].reversed.take(2), [
      _stage,
      _deal,
    ]);
    expect(type.table('goods')!.fields.last.name, _note);
    expect(type.table('goods')!.fields.last.hint, 'Поле сервісу «CRM»');
    expect(type.printForms, own.printForms);
    expect(own.isBasis, isTrue);
    expect(type.isBasis, isTrue);
    expect(const <ExtDefinition>[].extendDocument(own), same(own));
  });
}
