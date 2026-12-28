// Checks the card of a connected service: the state in words, the trial
// message, the delivery begun again, the name, the address with and without a
// new secret, the rights, a new key and a new secret after a question, what the
// service declared, a service that is off and one that is not there.
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/routes.dart';
import 'package:oblik/core/ui/ds/ds.dart';

import '../../../../harness_core/harness.dart';
import '../../../../support/fake_rpc.dart';
import '../../../../support/fixtures_auth.dart';
import '../../../../support/test_app.dart';
import '../../services_fixtures.dart';
import 'service_card_page_harness.dart';

Future<(TestApp, ServiceCardPageHarness)> _card(
  WidgetTester tester,
  FakeRpc rpc, {
  String code = 'crm',
}) async {
  final app = await pumpApp(
    tester,
    rpc,
    location: AppRoutes.connectedService(code),
  );
  return (app, app.harness(ServiceCardPageHarness.kind));
}

void main() {
  testWidgets('a service that gets its events: the state, the key and the '
      'rights, what it declared', (tester) async {
    final (_, card) = await _card(tester, servicesRpc([crm()]));
    expect(card.page.title, 'Наша CRM');
    expect(card.page.subtitle, 'Код: crm');
    expect(card.state.label, 'Доходять');
    expect(card.delivery.valueById('url'), crmUrl);
    expect(card.access.valueById('roles'), 'Лише перегляд');
    expect(card.access.valueById('key'), startsWith('…ab12, видано'));
    expect(card.action('deliverAgain'), isNotShown);
    expect(card.declared.rowCount, 2);
    expect(card.declared.cellById(0, 'label'), 'Етап угоди');
    expect(card.declared.cellById(0, 'key'), 'ext.crm.stage');
    expect(card.declared.cellById(1, 'what'), 'Кнопка');
  });

  testWidgets('a stopped delivery: why, what to do, «Спробувати знову»', (
    tester,
  ) async {
    final rpc = servicesRpc([stoppedSite])
      ..onValue('webhook.delivery.run', {'service': stoppedSite});
    final (app, card) = await _card(tester, rpc, code: 'site');
    expect(card.state.tone, StatusTone.error);
    expect(card.explanation, contains('спроби зупинено'));
    expect(card.explanation, contains('90 днів'));
    expect(card.delivery.valueById('waiting'), '7');
    expect(card.delivery.valueById('error'), 'сервіс відповів 500');
    expect(card.declaredNone, isShown);
    await card.action('deliverAgain').tap();
    expect(rpc.lastParams('webhook.delivery.run'), {'service': 'site'});
    expect(app.screen, showsText('Події надійдуть сервісу за кілька секунд'));
  });

  testWidgets('«Історія змін»: everything of the service, as a user and as a '
      'service', (tester) async {
    final rpc = servicesRpc([crm()])
      ..onValue('audit.operation.list', {'items': const <Object?>[]});
    final (_, card) = await _card(tester, rpc);
    await card.action('history').tap();
    final asked = rpc.lastParams('audit.operation.list');
    expect(asked['entityId'], crmUserId);
    expect(asked, isNot(contains('entity')));
  });

  testWidgets('a trial message ends on the card in the words of the server', (
    tester,
  ) async {
    var accepted = true;
    final rpc = servicesRpc([crm()])
      ..on(
        'webhook.check',
        (_) => {
          'accepted': accepted,
          'message': accepted
              ? 'Сервіс прийняв повідомлення'
              : 'Сервіс не прийняв повідомлення: сервіс відповів 401',
        },
      );
    final (_, card) = await _card(tester, rpc);
    await card.action('check').tap();
    expect(rpc.lastParams('webhook.check'), {'service': 'crm'});
    expect(card.checked.tone, StatusTone.success);
    expect(card.checked.message, 'Сервіс прийняв повідомлення');
    accepted = false;
    await card.action('check').tap();
    expect(card.checked.tone, StatusTone.error);
    expect(card.checked.message, contains('401'));
  });

  testWidgets('F2 changes the name', (tester) async {
    final rpc = servicesRpc([crm()])
      ..onValue('user.update', userJson(crmUserId, 'CRM', kind: 'SERVICE'));
    final (_, card) = await _card(tester, rpc);
    await card.keys.edit();
    await card.form.field('name').enterText('CRM');
    await card.form.keys.submit();
    expect(rpc.lastParams('user.update'), {
      'id': crmUserId,
      'version': 3,
      'name': 'CRM',
    });
  });

  testWidgets('another address keeps the secret; an address that is not https '
      'does not reach the server; the address is removed by its button', (
    tester,
  ) async {
    final rpc = servicesRpc([crm()])
      ..onValue('webhook.set', {'service': crm()})
      ..onValue('webhook.secret.create', {
        'service': crm(),
        'secret': crmSecret,
      });
    final (_, card) = await _card(tester, rpc);
    expect(card.action('address').label, 'Змінити адресу…');
    await card.action('address').tap();
    final url = card.form.field('url');
    expect(url.text, crmUrl);
    await url.enterText('http://crm.example.ua');
    await card.form.keys.submit();
    expect(rpc.count('webhook.set'), 0);
    expect(url.errorText, 'Адреса має починатися з https://');
    await url.enterText('https://new.example.ua');
    await card.form.keys.submit();
    expect(rpc.lastParams('webhook.set'), {
      'service': 'crm',
      'url': 'https://new.example.ua',
    });
    expect(card.secretDialog, isNotShown);
    // The secret stayed: another one is advised if the program is another.
    expect(card.moved.message, contains('замініть секрет'));
    await card.action('newSecret').tap();
    await card.question.confirmButton.tap();
    await card.secretDialog.doneButton.tap();
    expect(card.moved, isNotShown);

    await card.action('address').tap();
    await card.removeAddressButton.tap();
    expect(rpc.lastParams('webhook.set'), {'service': 'crm'});
    expect(card.moved, isNotShown);
  });

  testWidgets('the first address brings the secret, shown once', (
    tester,
  ) async {
    final rpc = servicesRpc([
      serviceJson('crm', 'Наша CRM', userId: crmUserId, state: 'PULL'),
    ])..onValue('webhook.set', {'service': crm(), 'secret': crmSecret});
    final (_, card) = await _card(tester, rpc);
    expect(card.action('check').isEnabled, isFalse);
    await card.action('address').tap();
    await card.form.field('url').enterText(crmUrl);
    await card.form.keys.submit();
    expect(card.secretDialog.secretField.text, crmSecret);
  });

  testWidgets('a new key and a new secret: a question first, then shown once', (
    tester,
  ) async {
    final rpc = servicesRpc([crm()])
      ..onValue('ext.serviceToken.create', {'service': crm(), 'token': crmKey})
      ..onValue('webhook.secret.create', {
        'service': crm(),
        'secret': crmSecret,
      });
    final (_, card) = await _card(tester, rpc);
    await card.action('newKey').tap();
    expect(card.question.message, contains('одразу перестане діяти'));
    await card.question.cancel();
    expect(rpc.count('ext.serviceToken.create'), 0);

    await card.action('newKey').tap();
    await card.question.confirmButton.tap();
    expect(rpc.lastParams('ext.serviceToken.create'), {'service': 'crm'});
    expect(card.secretDialog.keyField.text, crmKey);
    await card.secretDialog.doneButton.tap();

    await card.action('newSecret').tap();
    await card.question.confirmButton.tap();
    expect(rpc.lastParams('webhook.secret.create'), {'service': 'crm'});
    expect(card.secretDialog.secretField.text, crmSecret);
  });

  testWidgets('a service that is off: Del switches it on, no trial message', (
    tester,
  ) async {
    final (_, card) = await _card(tester, servicesRpc([crm(disabled: true)]));
    expect(card.state.label, 'Вимкнено');
    expect(card.explanation, contains('лишилися там'));
    expect(card.action('markDeletion').label, startsWith('Увімкнути'));
    expect(card.action('check').isEnabled, isFalse);
  });

  testWidgets('a service that is not there', (tester) async {
    final (_, card) = await _card(tester, servicesRpc([crm()]), code: 'other');
    expect(card.missing.message, 'Такого сервісу в цій базі немає');
  });
}
