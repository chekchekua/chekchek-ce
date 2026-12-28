// The values of an enum field that depend on another field of the card
// (`EnumValue.when`): «Податкова група» of a fixed asset offers the groups of
// the chosen «Рахунок обліку». A new card opens with the account 104; after 125
// is chosen, the list must offer the groups of intangible assets, or the card
// cannot be saved.
import 'dart:async';
import 'dart:convert';
import 'dart:io';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';
import 'package:oblik/core/routes.dart';

import '../../../harness_core/harness.dart';
import '../../../support/fake_rpc.dart';
import '../../../support/fixtures.dart';
import '../../../support/test_app.dart';

final _desktop = TargetPlatformVariant.only(TargetPlatform.linux);

/// The card of a fixed asset as the server describes it (the snapshot of
/// `meta.catalogTypes`), with the two fields of the rule.
JsonMap _assetType() {
  final types = jsonDecode(
    File('test/support/meta/catalog_types.json').readAsStringSync(),
  );
  final type = asJsonMap(
    (types as List).firstWhere((t) => asJsonMap(t)['code'] == 'fixed_asset'),
  );
  return {
    'code': 'fixed_asset',
    'label': type['label'],
    'labelPlural': type['labelPlural'],
    'fields': [
      for (final f in type['fields']! as List)
        if (const {'account', 'taxGroup'}.contains(asJsonMap(f)['name'])) f,
    ],
  };
}

/// The options the server gives for the account 104.
const _groupsOf104 = ['2', '3.1', '3.2', '3.3', '4', '4.1', '5', '6', '9'];

const _accounts = [
  {'code': '104', 'name': 'Машини та обладнання', 'kind': 'A'},
  {
    'code': '125',
    'name': 'Авторське право та суміжні з ним права',
    'kind': 'A',
  },
];

FakeRpc _rpc({
  JsonMap data = const {},
  Object? Function(JsonMap params)? links,
}) => standardRpc()
  ..onValue('meta.catalogTypes', [...catalogTypes, _assetType()])
  ..onValue('ui.prefs.get', const <String, Object?>{})
  ..on('ui.prefs.set', (_) => null)
  ..on(
    'catalog.new',
    (_) => {
      'item': {
        'name': '',
        'parent': null,
        'isGroup': false,
        'data': {
          'account': '104',
          r'account$': 'Машини та обладнання',
          ...data,
        },
      },
      'fieldStates': {
        'taxGroup': {'options': _groupsOf104},
      },
    },
  )
  ..on(
    'choice.links.calculate',
    links ?? (_) => {'changes': <Object?>[], 'notices': <Object?>[]},
  )
  ..on('meta.accounts', (p) {
    final search = (p['search'] ?? '').toString();
    return [
      for (final a in _accounts)
        if (a['code']!.startsWith(search) || a['name']!.contains(search)) a,
    ];
  });

Future<TestApp> _openNew(WidgetTester tester, FakeRpc rpc) async {
  final app = await pumpApp(
    tester,
    rpc,
    location: AppRoutes.catalog('fixed_asset'),
  );
  unawaited(app.router.push(AppRoutes.newCatalogItem('fixed_asset')));
  await tester.pumpAndSettle();
  return app;
}

Future<void> _choose125(CatalogItemHarness card) async {
  final account = card.field('account');
  await account.focus();
  await account.keys.typeText('125');
  await account.awaitRefSuggest();
  await account.keys.enter();
  expect(account.value, '125');
}

void main() {
  testWidgets('the list follows the field its values depend on, before any '
      'answer of the server', (tester) async {
    final card = (await _openNew(tester, _rpc())).catalogItem;
    final group = card.field('taxGroup');
    expect(group.dropdown.options, contains('Група 4 — машини та обладнання'));
    expect(group.dropdown.options, hasLength(_groupsOf104.length));

    await _choose125(card);
    expect(group.dropdown.options, hasLength(6));
    expect(group.dropdown.options, everyElement(startsWith('НМА група')));
  }, variant: _desktop);

  testWidgets('a chosen value that no longer fits is cleared by the links of '
      'the server, which say why', (tester) async {
    const notice = 'Поле «Податкова група» очищено: не відповідає рахунку';
    final app = await _openNew(
      tester,
      _rpc(
        data: const {'taxGroup': '4'},
        links: (_) => {
          'changes': [
            {'path': 'taxGroup', 'value': null},
          ],
          'notices': [
            {'field': 'taxGroup', 'message': notice},
          ],
        },
      ),
    );
    final card = app.catalogItem;
    final group = card.field('taxGroup');
    expect(group.dropdown.value, 'Група 4 — машини та обладнання');

    await _choose125(card);
    expect(group.value, isNull);
    expect(group.dropdown.options, everyElement(startsWith('НМА група')));
    expect(app.screen, showsTextContaining(notice));
  }, variant: _desktop);
}
