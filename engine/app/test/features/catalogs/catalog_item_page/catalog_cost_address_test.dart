// Tests a cost address on a card: the form reads the chart of accounts, so
// next to the account stand the analytics that account keeps (the item of
// expenses, the division), and they follow a change of the account. Without
// them the depreciation of every workshop goes to one division.
import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';
import 'package:oblik/core/routes.dart';
import 'package:oblik/core/rpc/rpc_exception.dart';

import '../../../harness_core/harness.dart';
import '../../../support/fake_rpc.dart';
import '../../../support/fixtures.dart';
import '../../../support/test_app.dart';

const _depreciation = '0192f000-0000-7000-8000-0000000000c1';
const _materials = '0192f000-0000-7000-8000-0000000000c2';
const _workshop = '0192f000-0000-7000-8000-0000000000d1';

const _item = 'expense.analytics.expense_item';
const _division = 'expense.analytics.division';

final _desktop = TargetPlatformVariant.only(TargetPlatform.linux);

const _address = <String, Object?>{
  'name': 'expense',
  'label': 'Рахунок витрат на амортизацію',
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
};

const _accounts = <JsonMap>[
  {
    'code': '91',
    'name': 'Загальновиробничі витрати',
    'kind': 'A',
    'subconto': ['expense_item', 'division'],
  },
  {
    'code': '92',
    'name': 'Адміністративні витрати',
    'kind': 'A',
    'subconto': ['expense_item'],
  },
];

const _names = {
  _depreciation: 'Амортизація',
  _materials: 'Матеріали',
  _workshop: 'Розкрійний цех',
};

JsonMap _named(String id) => {
  'id': id,
  'code': '',
  'name': _names[id],
  'isGroup': false,
  'data': <String, Object?>{},
};

/// The card with the cost address [expense]; [links] answers its links.
FakeRpc _rpc(JsonMap expense, {Object? Function(JsonMap params)? links}) {
  final card = {
    ...counterparties.first,
    'data': {...asJsonMap(counterparties.first['data']), 'expense': expense},
  };
  final rpc = standardRpc();
  final list = rpc.handlerOf('catalog.list')!;
  return rpc
    ..onValue('meta.catalogTypes', [
      for (final t in catalogTypes)
        if (t['code'] == 'counterparty')
          {
            ...t,
            'fields': [...asJsonList(t['fields']), _address],
          }
        else
          t,
    ])
    ..onValue('ui.prefs.get', const <String, Object?>{})
    ..on('ui.prefs.set', (_) => null)
    ..on('meta.accounts', (p) {
      final search = '${p['search'] ?? ''}';
      return [
        for (final a in _accounts)
          if ('${a['code']}'.startsWith(search)) a,
      ];
    })
    ..on('analytics.field.list', (p) => {...p, 'fields': <JsonMap>[]})
    ..on(
      'choice.links.calculate',
      links ?? (_) => {'changes': <Object?>[], 'notices': <Object?>[]},
    )
    ..on(
      'catalog.get',
      (p) => _names.containsKey(p['id']) ? _named('${p['id']}') : card,
    )
    ..on(
      'catalog.list',
      (p) => p['type'] == 'division' ? page([_named(_workshop)]) : list(p),
    )
    ..on('catalog.save', (p) => asJsonMap(p['item']));
}

Future<CatalogItemHarness> _open(WidgetTester tester, FakeRpc rpc) async {
  final app = await pumpApp(
    tester,
    rpc,
    location: AppRoutes.catalog('counterparty'),
  );
  unawaited(app.router.push(AppRoutes.catalogItem('counterparty', alphaId)));
  await tester.pumpAndSettle();
  return app.catalogItem;
}

Future<void> _type(FieldHarness field, String text) async {
  await field.focus();
  await field.keys.typeText(text);
  await field.awaitRefSuggest();
  await field.keys.enter();
}

Object? _savedAddress(FakeRpc rpc) => asJsonMap(
  asJsonMap(rpc.lastParams('catalog.save')['item'])['data'],
)['expense'];

void main() {
  testWidgets('the analytics of the account stand next to it, with the names '
      'of their values', (tester) async {
    final card = await _open(
      tester,
      _rpc({
        'account': '91',
        'analytics': {'expense_item': _depreciation, 'division': _workshop},
      }),
    );
    expect(card.field(_item).label, 'Стаття витрат');
    expect(card.field(_item).text, 'Амортизація');
    expect(card.field(_division).text, 'Розкрійний цех');
  }, variant: _desktop);

  testWidgets('92 keeps no division; after 91 is chosen the division appears, '
      'and the card is saved with it', (tester) async {
    final rpc = _rpc({
      'account': '92',
      'analytics': {'expense_item': _depreciation},
    });
    final card = await _open(tester, rpc);
    expect(card.field(_item).text, 'Амортизація');
    expect(card.field(_division).exists, isFalse);

    await _type(card.field('expense.account'), '91');
    await _type(card.field(_division), 'Розк');
    await card.save();
    expect(_savedAddress(rpc), {
      'account': '91',
      'analytics': {'expense_item': _depreciation, 'division': _workshop},
    });
  }, variant: _desktop);

  testWidgets('an account without the division drops its value', (
    tester,
  ) async {
    final rpc = _rpc({
      'account': '91',
      'analytics': {'expense_item': _depreciation, 'division': _workshop},
    });
    final card = await _open(tester, rpc);
    await _type(card.field('expense.account'), '92');
    expect(card.field(_division).exists, isFalse);
    await card.save();
    expect(_savedAddress(rpc), {
      'account': '92',
      'analytics': {'expense_item': _depreciation},
    });
  }, variant: _desktop);

  testWidgets('the item the server derives for the new account replaces the '
      'one of the old', (tester) async {
    final rpc = _rpc(
      {
        'account': '92',
        'analytics': {'expense_item': _depreciation},
      },
      links: (p) => {
        'changes': [
          {
            'path': 'expense',
            'value': {
              'account': '91',
              'analytics': {'expense_item': _materials},
            },
          },
        ],
        'notices': <Object?>[],
      },
    );
    final card = await _open(tester, rpc);
    await _type(card.field('expense.account'), '91');
    expect(rpc.lastParams('choice.links.calculate')['changed'], ['expense']);
    expect(card.field(_item).text, 'Матеріали');
  }, variant: _desktop);

  testWidgets('an error of the server about the division is under its field', (
    tester,
  ) async {
    const message = 'Підрозділ не належить організації';
    final rpc =
        _rpc({
          'account': '91',
          'analytics': {'division': _workshop},
        })..on(
          'catalog.save',
          (_) => throw const RpcException(
            code: 1001,
            message: 'Перевірте поля',
            data: {
              'messages': [
                {'field': 'data.$_division', 'message': message},
              ],
            },
          ),
        );
    final card = await _open(tester, rpc);
    await card.name.commitText('Верстат');
    await card.save();
    expect(card.field(_division).errorText, message);
    expect(card.field(_division).hasFocus, isTrue);
  }, variant: _desktop);
}
