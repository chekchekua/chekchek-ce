// Checks «Під'єднані сервіси»: what the list shows of each service, the empty
// list, the card by Enter, switching off with the consequences told, and the
// window sizes.
import 'package:flutter/widgets.dart' show Size;
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/routes.dart';
import 'package:oblik/core/rpc/change_poller.dart';
import 'package:oblik/core/ui/ds/ds.dart';

import '../../../harness_core/harness.dart';
import '../../../support/fixtures_auth.dart';
import '../../../support/test_app.dart';
import '../services_fixtures.dart';
import 'services_page_harness.dart';

void main() {
  testWidgets('the list: on or off, the rights, the address, how the events '
      'get there and how many wait', (tester) async {
    final app = await pumpApp(
      tester,
      servicesRpc([
        crm(),
        serviceJson('script', 'Скрипт', state: 'OFF', disabled: true),
        stoppedSite,
      ]),
      location: AppRoutes.connectedServices,
    );
    final page = app.harness(ServicesPageHarness.kind);
    expect(page.page.title, 'Під\'єднані сервіси');
    expect(page.table.columnTexts('Назва'), ['Наша CRM', 'Скрипт', 'Сайт']);
    expect(page.table.columnTexts('Стан'), [
      'увімкнено',
      'вимкнено',
      'увімкнено',
    ]);
    expect(page.table.columnTexts('Права').first, 'Лише перегляд');
    expect(page.table.columnTexts('Адреса для повідомлень').first, crmUrl);
    expect(page.delivery('Наша CRM').label, 'Доходять');
    expect(page.delivery('Наша CRM').tone, StatusTone.success);
    expect(page.delivery('Сайт').label, 'Зупинено');
    expect(page.delivery('Сайт').tone, StatusTone.error);
    expect(page.table.rowWithText('Сайт').cell('Чекає подій').text, '7');
  });

  testWidgets('an empty list says what it is and how to begin', (tester) async {
    final app = await pumpApp(
      tester,
      servicesRpc([]),
      location: AppRoutes.connectedServices,
    );
    expect(app.screen, showsTextContaining('Тут будуть ваші CRM, сайт'));
    expect(app.screen, showsTextContaining('Під\'єднайте першу (Ins)'));
  });

  testWidgets('Enter opens the card, Esc returns to the row', (tester) async {
    final app = await pumpApp(
      tester,
      servicesRpc([crm(), stoppedSite]),
      location: AppRoutes.connectedServices,
    );
    final page = app.harness(ServicesPageHarness.kind);
    final card = await page.open('Сайт');
    expect(card.page.title, 'Сайт');
    await card.keys.escape();
    expect(card, isNotShown);
    expect(page.table.hasFocus, isTrue);
  });

  testWidgets('Del switches a service off after telling what it means, and on '
      'again at once', (tester) async {
    var off = false;
    final rpc = servicesRpc([])
      ..on(
        'ext.service.list',
        (_) => {
          'items': [crm(disabled: off)],
          'keepDays': 90,
        },
      )
      ..on('user.disable', (_) {
        off = true;
        return userJson(crmUserId, 'Наша CRM', kind: 'SERVICE', disabled: true);
      })
      ..on('user.enable', (_) {
        off = false;
        return userJson(crmUserId, 'Наша CRM', kind: 'SERVICE');
      });
    final app = await pumpApp(
      tester,
      rpc,
      location: AppRoutes.connectedServices,
    );
    final page = app.harness(ServicesPageHarness.kind);
    await page.table.rowWithText('Наша CRM').select();
    await page.keys.deleteRow();
    expect(page.question.message, contains('ключ не діятиме'));
    expect(page.question.message, contains('лишаться й будуть видні'));
    expect(page.question.message, contains('понад 90 днів'));
    await page.question.confirmButton.tap();
    expect(rpc.lastParams('user.disable'), {'id': crmUserId});
    expect(page.table.columnTexts('Стан'), ['вимкнено']);

    await page.keys.deleteRow();
    expect(rpc.lastParams('user.enable'), {'id': crmUserId});
    expect(page.table.columnTexts('Стан'), ['увімкнено']);
  });

  testWidgets('while the list is shown, the state of the delivery is read '
      'again', (tester) async {
    var state = 'RETRYING';
    final rpc = servicesRpc([])
      ..on(
        'ext.service.list',
        (_) => {
          'items': [crm(state: state)],
          'keepDays': 90,
        },
      );
    final app = await pumpApp(
      tester,
      rpc,
      location: AppRoutes.connectedServices,
    );
    final page = app.harness(ServicesPageHarness.kind);
    expect(page.delivery('Наша CRM').label, 'Чекає повтору');
    state = 'SENDING';
    await tester.pump(ChangePoller.activeInterval);
    await tester.pumpAndSettle();
    expect(page.delivery('Наша CRM').label, 'Доходять');
  });

  testWidgets('the list and the card fill the window at every size', (
    tester,
  ) async {
    final app = await pumpApp(
      tester,
      servicesRpc([crm(), stoppedSite]),
      location: AppRoutes.connectedServices,
    );
    for (final location in [
      AppRoutes.connectedServices,
      AppRoutes.connectedService('site'),
    ]) {
      app.router.go(location);
      await tester.pumpAndSettle();
      for (final size in const [
        Size(1280, 700),
        Size(1440, 900),
        Size(1920, 1080),
        Size(2560, 1440),
        WindowSize.phone,
        WindowSize.phoneLandscape,
        WindowSize.tablet,
      ]) {
        tester.view.physicalSize = size;
        await tester.pumpAndSettle();
        expect(tester.takeException(), isNull, reason: '$location $size');
      }
    }
  });
}
