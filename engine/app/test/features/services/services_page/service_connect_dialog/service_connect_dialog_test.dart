// Checks «Під'єднати сервіс»: the code suggested from the name until it is
// typed, «Лише перегляд» by default, the key and the secret shown once, and a
// service whose address the server refused.
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/json.dart';
import 'package:oblik/core/routes.dart';
import 'package:oblik/core/rpc/rpc_client.dart';
import 'package:oblik/features/services/service_code.dart';

import '../../../../harness_core/harness.dart';
import '../../../../support/fake_rpc.dart';
import '../../../../support/test_app.dart';
import '../../services_fixtures.dart';
import '../service_card_page/service_card_page_harness.dart';
import '../services_page_harness.dart';
import 'service_connect_dialog_harness.dart';

Future<(TestApp, ServiceConnectDialogHarness)> _open(
  WidgetTester tester,
  FakeRpc rpc,
) async {
  final app = await pumpApp(tester, rpc, location: AppRoutes.connectedServices);
  final page = app.harness(ServicesPageHarness.kind);
  return (app, await page.connect());
}

FakeRpc _rpc(List<JsonMap> services) => servicesRpc(services)
  ..on('ext.service.create', (_) {
    services.add(crm());
    return {'service': crm(), 'token': crmKey};
  })
  ..on('webhook.set', (_) => {'service': crm(), 'secret': crmSecret});

void main() {
  test('the code suggested for a name', () {
    expect(suggestServiceCode('Наша CRM', const []), 'nasha_crm');
    expect(
      suggestServiceCode('Інтернет-магазин', const []),
      'internet_mahazyn',
    );
    expect(suggestServiceCode('1С обмін', const []), 's_obmin');
    expect(suggestServiceCode('CRM', const ['crm']), 'crm_2');
    expect(suggestServiceCode('CRM', const ['crm', 'crm_2']), 'crm_3');
    expect(suggestServiceCode('', const []), '');
    expect(suggestServiceCode('5', const []), '');
    final long = suggestServiceCode('щ' * 40, ['shch' * 8]);
    expect(long.length, lessThanOrEqualTo(32));
    expect(long, endsWith('_2'));
  });

  testWidgets('connects from the keyboard with «Лише перегляд» and shows the '
      'key and the secret once', (tester) async {
    final rpc = _rpc([]);
    final (app, dialog) = await _open(tester, rpc);
    expect(dialog.nameField.hasFocus, isTrue);
    await dialog.nameField.enterText('Наша CRM');
    expect(dialog.codeField.text, 'nasha_crm');
    await dialog.codeField.enterText('crm');
    // The typed code no longer follows the name.
    await dialog.nameField.enterText('CRM відділу продажу');
    expect(dialog.codeField.text, 'crm');
    expect(dialog.roles.checked, ['Лише перегляд']);
    await dialog.urlField.enterText(crmUrl);
    await dialog.keys.submit();

    expect(rpc.lastParams('ext.service.create'), {
      'code': 'crm',
      'name': 'CRM відділу продажу',
      'roles': ['viewer'],
    });
    expect(rpc.lastParams('webhook.set'), {'service': 'crm', 'url': crmUrl});
    expect(dialog.title, 'Сервіс «CRM відділу продажу» під\'єднано');
    expect(dialog.keyField.text, crmKey);
    expect(dialog.secretField.text, crmSecret);
    expect(dialog.programUrlField.text, 'http://127.0.0.1:17380/rpc');
    expect(dialog.onceBanner, isShown);
    await dialog.doneButton.tap();
    // Then the card of the new service.
    expect(app.harness(ServiceCardPageHarness.kind).page.title, 'Наша CRM');
  });

  testWidgets('without an address there is no secret', (tester) async {
    final rpc = _rpc([]);
    final (_, dialog) = await _open(tester, rpc);
    await dialog.nameField.enterText('CRM');
    await dialog.keys.submit();
    expect(rpc.count('webhook.set'), 0);
    expect(dialog.keyField.text, crmKey);
    expect(dialog.secretField, isNotShown);
  });

  testWidgets('what is wrong is told before the server is asked', (
    tester,
  ) async {
    final rpc = _rpc([]);
    final (_, dialog) = await _open(tester, rpc);
    await dialog.urlField.enterText('http://192.168.1.5/hook');
    await dialog.roles.box('viewer').toggle();
    await dialog.keys.submit();
    expect(dialog.nameField.errorText, contains('Назва'));
    expect(dialog.urlField.errorText, 'Адреса має починатися з https://');
    expect(dialog.roles.error, contains('Виберіть права сервісу'));
    expect(rpc.count('ext.service.create'), 0);
  });

  testWidgets('an address the server refused: the service is connected, the '
      'key is shown with the reason', (tester) async {
    const reason = 'Адреса веде в локальну мережу';
    final rpc = _rpc([])
      ..onError(
        'webhook.set',
        const RpcException(
          code: RpcErrorCode.validation,
          message: reason,
          data: {
            'messages': [
              {'field': 'url', 'message': reason},
            ],
          },
        ),
      );
    final (_, dialog) = await _open(tester, rpc);
    await dialog.nameField.enterText('CRM');
    await dialog.urlField.enterText('https://router.local');
    await dialog.keys.submit();
    expect(dialog.refusedAddress.details, [reason]);
    expect(dialog.keyField.text, crmKey);
    expect(dialog.secretField, isNotShown);
  });
}
