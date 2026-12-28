// Checks a regulated form made for a card too (`perCard`): the notice of hire
// is made for a hire order and for a gig contract. The card of the gig contract
// has the command «XML для ДПС: <форма>», another contract has none, and
// «Регламентована звітність» offers to choose such a card.
import 'dart:async';

import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';
import 'package:oblik/core/routes.dart';

import '../../../../../engine/app/test/core/ui/pickers/pickers_harness.dart';
import '../../../../../engine/app/test/features/regforms/regforms_page/regforms_page_harness.dart';
import '../../../../../engine/app/test/harness_core/harness.dart';
import '../../../../../engine/app/test/support/fake_rpc.dart';
import '../../../../../engine/app/test/support/fixtures.dart';
import '../../../../../engine/app/test/support/test_app.dart';

const _type = 'payroll.gph_contract';
const _gigId = '0192f000-0000-7000-8000-00000000cc01';
const _gphId = '0192f000-0000-7000-8000-00000000cc02';
const _command = 'card-regform-J3001005';

JsonMap _contract(String id, String kind, String name) => {
  'id': id,
  'type': _type,
  'code': '1',
  'name': name,
  'parent': null,
  'isGroup': false,
  'deletionMark': false,
  'version': 1,
  'data': {'kind': kind, 'date': '2026-12-01', 'from': '2027-01-04'},
};

final _gig = _contract(_gigId, 'GIG', 'Гіг-контракт № ГК-26/12');
final _gph = _contract(_gphId, 'GPH', 'Договір ЦПХ № 7');

FakeRpc _rpc() => standardRpc()
  ..onValue('meta.catalogTypes', [
    ...catalogTypes,
    {
      'code': _type,
      'label': 'Договір ЦПД',
      'labelPlural': 'Договори ЦПД і гіг-контракти',
      'quick': ['code', 'name'],
      'hierarchical': false,
      'orgScoped': false,
      'fields': [
        {'name': 'kind', 'label': 'Вид', 'kind': 'STRING'},
        {'name': 'date', 'label': 'Дата договору', 'kind': 'DATE'},
        {'name': 'from', 'label': 'Строк з', 'kind': 'DATE'},
      ],
    },
  ])
  ..on('catalog.get', (p) => p['id'] == _gigId ? _gig : _gph)
  ..on(
    'catalog.list',
    (p) => page([if (p['type'] == _type) _gig else organizations.first]),
  )
  ..on(
    'choice.links.calculate',
    (_) => {'changes': <Object?>[], 'notices': <Object?>[]},
  )
  ..onValue('print.form.list', <Object>[])
  ..onValue('regforms.preview', {
    'form': 'J3001005',
    'title': 'Повідомлення про прийняття',
    'period': '2026-12',
    'periodLabel': 'грудень 2026 р.',
    'state': 'ORIGINAL',
    'ok': true,
    'files': <Object?>[],
    'issues': <Object?>[],
  })
  ..onValue('regforms.form.list', [
    {
      'code': 'J3001005',
      'title': 'Повідомлення про прийняття',
      'module': 'payroll',
      'norm': 'постанова КМУ від 17.06.2015 № 413',
      'periodKinds': ['MONTH'],
      'perDocument': 'hr.hire',
      'perCard': {
        'catalog': _type,
        'field': 'kind',
        'value': 'GIG',
        'label': 'Гіг-контракт',
        'dateField': 'date',
      },
      'states': ['ORIGINAL'],
      'annexes': <Object?>[],
      'linked': <Object?>[],
    },
  ]);

Future<TestApp> _openCard(WidgetTester tester, String id) async {
  final app = await pumpApp(tester, _rpc(), location: AppRoutes.catalog(_type));
  unawaited(app.router.push(AppRoutes.catalogItem(_type, id)));
  await tester.pumpAndSettle();
  return app;
}

void main() {
  testWidgets('a gig contract opens its notice on the month of its date', (
    tester,
  ) async {
    final app = await _openCard(tester, _gigId);
    expect(app.catalogItem.toolbarLabels, contains('XML для ДПС: J3001005'));
    await app.catalogItem.commandButton(_command).tap();
    expect(
      app.location,
      startsWith('/regforms?form=J3001005&period=2026-12&docId=$_gigId'),
    );
  });

  testWidgets('a civil contract has no notice', (tester) async {
    final app = await _openCard(tester, _gphId);
    expect(app.catalogItem.commandButton(_command), isNotShown);
  });

  testWidgets(
    '«Регламентована звітність»: the notice of a chosen gig contract',
    (tester) async {
      final rpc = _rpc();
      final app = await pumpApp(tester, rpc, location: '/regforms');
      final button = app
          .harness(RegformsPageHarness.kind)
          .pickCardButton('J3001005');
      expect(button.label, 'Гіг-контракт…');
      await button.tap();
      expect(rpc.lastParams('catalog.list')['type'], _type);
      await app.screen.catalogPicker.chooseRow(0);
      expect(rpc.lastParams('regforms.preview'), {
        'org': orgId,
        'form': 'J3001005',
        'period': '2026-12',
        'state': 'ORIGINAL',
        'document': _gigId,
      });
    },
  );
}
