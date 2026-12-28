// «Реквізити сторін» of a document (`RequisitesDialog`): the strip over the
// form after a card has changed, the dialog with the old and the new values,
// and «Оновити реквізити з карток».
import 'package:flutter/foundation.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';

import '../../../../harness_core/harness.dart';
import '../../../../support/fake_rpc.dart';
import '../../../../support/fixtures.dart';
import '../../../../support/test_app.dart';
import 'requisites_dialog_harness.dart';

const _change = {
  'card': '0192f000-0000-7000-8000-0000000000c1',
  'catalog': 'counterparty',
  'cardName': 'ТОВ «Альфа Груп»',
  'field': 'name',
  'label': 'Найменування',
  'printed': 'ТОВ «Альфа»',
  'current': 'ТОВ «Альфа Груп»',
};

JsonMap _invoice({bool changed = true}) => {
  ...invoiceJson(status: 'POSTED'),
  if (changed) 'changedRequisites': [_change],
};

FakeRpc _rpc() => standardRpc()
  ..onValue('doc.get', _invoice())
  ..onValue('doc.requisites.get', {
    'takenAt': '2026-03-10T08:00:00.000Z',
    'changes': [_change],
    'filled': <Object?>[],
    'madeLater': [
      {
        'card': '0192f000-0000-7000-8000-0000000000c1',
        'catalog': 'counterparty',
        'cardName': 'ТОВ «Альфа Груп»',
        'madeOn': '2026-04-15',
      },
    ],
    'history': <Object?>[],
  })
  ..onValue('doc.requisites.refresh', _invoice(changed: false));

void main() {
  testWidgets('a changed card: the strip names it, the dialog shows both '
      'values, the refresh keeps the document and removes the strip', (
    tester,
  ) async {
    final rpc = _rpc();
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    expect(
      app.screen,
      showsTextContaining('в картці «ТОВ «Альфа Груп»» змінено «Найменування»'),
    );

    final menu = await app.documentForm.openMore();
    await menu.choose(const Key('doc-requisites'));
    final dialog = app.screen.first(RequisitesDialogHarness.kind);
    expect(rpc.lastParams('doc.requisites.get'), {'id': invoiceId});
    expect(dialog.origin, contains('друкується з ними'));
    expect(dialog, showsText('ТОВ «Альфа»'));
    expect(dialog, showsTextContaining('записано 15.04.2026'));

    await dialog.refresh();
    expect(rpc.lastParams('doc.requisites.refresh'), {'id': invoiceId});
    expect(app.screen.has(RequisitesDialogHarness.kind), isFalse);
    expect(
      app.screen.snack.message,
      'Документ друкується з реквізитами з карток на зараз',
    );
  });

  testWidgets('a submitted document keeps its requisites: the dialog shows the '
      'difference and offers no refresh', (tester) async {
    final rpc = _rpc()
      ..onValue('doc.requisites.get', {
        'fixed': true,
        'changes': [_change],
        'filled': <Object?>[],
        'madeLater': <Object?>[],
        'history': <Object?>[],
      });
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final menu = await app.documentForm.openMore();
    await menu.choose(const Key('doc-requisites'));
    final dialog = app.screen.first(RequisitesDialogHarness.kind);
    expect(dialog.origin, contains('з якими його подано'));
    expect(dialog, showsText('ТОВ «Альфа»'));
    expect(dialog, isNot(showsText('Оновити реквізити з карток')));
  });

  testWidgets('the cards are the same: there is nothing to refresh', (
    tester,
  ) async {
    final rpc = _rpc()
      ..onValue('doc.get', _invoice(changed: false))
      ..onValue('doc.requisites.get', {
        'takenAt': '2026-03-10T08:00:00.000Z',
        'changes': <Object?>[],
        'filled': <Object?>[],
        'madeLater': <Object?>[],
        'history': <Object?>[],
      });
    final app = await pumpApp(tester, rpc, location: '/documents/$invoiceId');
    final menu = await app.documentForm.openMore();
    await menu.choose(const Key('doc-requisites'));
    final dialog = app.screen.first(RequisitesDialogHarness.kind);
    expect(dialog.origin, contains('У картках вони такі самі'));
    expect(dialog, isNot(showsText('Оновити реквізити з карток')));
  });
}
