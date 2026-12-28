// The fields an external service adds to the card of a catalog (`ext.list`).
import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';
import 'package:oblik/core/routes.dart';

import '../../../harness_core/harness.dart';
import '../../../support/fake_rpc.dart';
import '../../../support/fixtures.dart';
import '../../../support/test_app.dart';

const _manager = 'ext.crm.manager';

FakeRpc _rpc() => standardRpc()
  ..onValue('ui.prefs.get', const <String, Object?>{})
  ..on('ui.prefs.set', (_) => null)
  ..on(
    'choice.links.calculate',
    (_) => {'changes': <Object?>[], 'notices': <Object?>[]},
  )
  ..onValue('print.form.list', <Object>[])
  ..on('catalog.get', (p) {
    final item = counterparties.firstWhere((c) => c['id'] == p['id']);
    return {
      ...item,
      'data': {...asJsonMap(item['data']), _manager: 'Ірина'},
    };
  })
  ..on('catalog.save', (p) => asJsonMap(p['item']))
  ..onValue('ext.list', {
    'items': [
      {
        'service': 'crm',
        'serviceName': 'CRM',
        'active': true,
        'targetKind': 'CATALOG',
        'target': 'counterparty',
        'version': 1,
        'fields': [
          {
            'code': 'manager',
            'label': 'Менеджер CRM',
            'kind': {'type': 'STRING'},
          },
        ],
        'actions': <Object?>[],
      },
    ],
  });

void main() {
  testWidgets('the card shows the field of the service and saves its value '
      'under the key of the service', (tester) async {
    final rpc = _rpc();
    final app = await pumpApp(
      tester,
      rpc,
      location: AppRoutes.catalog('counterparty'),
    );
    unawaited(app.router.push(AppRoutes.catalogItem('counterparty', alphaId)));
    await tester.pumpAndSettle();
    final card = app.catalogItem;
    expect(card.field(_manager).value, 'Ірина');

    await card.field(_manager).commitText('Олег');
    await card.save();

    final sent = asJsonMap(rpc.lastParams('catalog.save')['item']);
    expect(asJsonMap(sent['data'])[_manager], 'Олег');
  });

  testWidgets('a copy of the card (F9) has no values of the services: they '
      'describe the original', (tester) async {
    final rpc = _rpc();
    final app = await pumpApp(
      tester,
      rpc,
      location: AppRoutes.newCatalogItem('counterparty', copyOf: alphaId),
    );
    final card = app.catalogItem;
    expect(card.field(_manager).value, isNull);
    await card.field('name').commitText('ТОВ «Копія»');
    await card.save();

    final sent = asJsonMap(rpc.lastParams('catalog.save')['item']);
    final data = asJsonMap(sent['data']);
    expect(data.keys.where((k) => k.startsWith('ext.')), isEmpty);
    // The rest of the card is copied.
    expect(data['edrpou'], isNotNull);
  });
}
