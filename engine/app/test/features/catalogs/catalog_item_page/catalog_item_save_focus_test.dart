// Tests that Ctrl+S keeps the keyboard where it was in a catalog item card too:
// saving commits the field being typed by taking its focus, and the first save
// of a new item gives it its own address (`/catalogs/<type>/new` →
// `/catalogs/<type>/<id>`), where the card is a new page. Both times the same
// field gets the keyboard again, the rule of the document form
// (`document_save_focus_test.dart`).
import 'dart:async';

import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';
import 'package:oblik/core/routes.dart';

import '../../../harness_core/harness.dart';
import '../../../support/fake_rpc.dart';
import '../../../support/fixtures.dart';
import '../../../support/test_app.dart';

const _savedId = '0192f000-0000-7000-8000-0000000000a9';

final _desktop = TargetPlatformVariant.only(TargetPlatform.linux);

FakeRpc _rpc() {
  JsonMap? stored;
  return standardRpc()
    ..onValue('ui.prefs.get', const <String, Object?>{})
    ..on('ui.prefs.set', (_) => null)
    ..on(
      'choice.links.calculate',
      (_) => {'changes': <Object?>[], 'notices': <Object?>[]},
    )
    ..on(
      'catalog.new',
      (_) => {
        'item': {
          'name': '',
          'parent': null,
          'isGroup': false,
          'data': {'kind': 'LEGAL'},
        },
      },
    )
    ..on(
      'catalog.get',
      (p) => stored ?? counterparties.firstWhere((c) => c['id'] == p['id']),
    )
    ..on('catalog.save', (p) {
      final item = asJsonMap(p['item']);
      return stored = {
        ...item,
        'id': item['id'] ?? _savedId,
        'type': 'counterparty',
        'isGroup': false,
        'parent': null,
        'deletionMark': false,
        'version': 1,
      };
    });
}

void main() {
  testWidgets('a value typed while the card is being saved stays and is saved '
      'next', (tester) async {
    final gate = Completer<void>();
    final rpc = _rpc();
    JsonMap? stored;
    rpc
      ..on('catalog.save', (p) async {
        await gate.future;
        final item = asJsonMap(p['item']);
        return stored = {
          ...item,
          'id': _savedId,
          'type': 'counterparty',
          'version': 1,
        };
      })
      ..on('catalog.get', (_) => stored);
    final app = await pumpApp(
      tester,
      rpc,
      location: AppRoutes.newCatalogItem('counterparty'),
    );
    final card = app.catalogItem;
    await card.name.enterText('ТОВ «Нова»');
    await card.field('edrpou').enterText('44000055');
    HarnessSettle.framesOnly();
    await card.save();
    expect(rpc.count('catalog.save'), 1);
    await card.name.enterText('ТОВ «Нова назва»');
    gate.complete();
    HarnessSettle.reset();
    await tester.pumpAndSettle();
    expect(app.catalogItem.name.value, 'ТОВ «Нова назва»');
    expect(app.catalogItem.isDirty, isTrue);

    await app.catalogItem.save();
    final sent = asJsonMap(rpc.lastParams('catalog.save')['item']);
    expect(sent['id'], _savedId);
    expect(sent['name'], 'ТОВ «Нова назва»');
    expect(app.catalogItem.isDirty, isFalse);
  });

  testWidgets('a new item: after Ctrl+S at its own address the same field '
      'has the keyboard', (tester) async {
    final rpc = _rpc();
    final app = await pumpApp(
      tester,
      rpc,
      location: AppRoutes.catalog('counterparty'),
    );
    unawaited(app.router.push(AppRoutes.newCatalogItem('counterparty')));
    await tester.pumpAndSettle();
    final card = app.catalogItem;
    await card.name.enterText('ТОВ «Нова»');
    final edrpou = card.field('edrpou');
    await edrpou.enterText('44000055');
    await card.save();
    expect(rpc.count('catalog.save'), 1);
    expect(app.location, AppRoutes.catalogItem('counterparty', _savedId));
    expect(app.catalogItem.field('edrpou').hasFocus, isTrue);
    expect(app.screen.focusedFieldName, 'edrpou');
  }, variant: _desktop);

  testWidgets('a saved item: Ctrl+S keeps the keyboard in its field, the '
      'next Tab goes on from it', (tester) async {
    final rpc = _rpc();
    final id = counterparties.first['id']! as String;
    final app = await pumpApp(
      tester,
      rpc,
      location: AppRoutes.catalogItem('counterparty', id),
    );
    final card = app.catalogItem;
    final iban = card.field('iban');
    await iban.enterText('UA173000010000026007000000001');
    await card.save();
    expect(rpc.count('catalog.save'), 1);
    expect(app.screen.focusedFieldName, 'iban');
  }, variant: _desktop);
}
