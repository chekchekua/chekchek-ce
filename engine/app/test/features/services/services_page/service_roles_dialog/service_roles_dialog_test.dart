// Checks the rights of a service: the first box has the keyboard, the chosen
// role is explained in words, the save sends the roles, and a refusal of the
// server stands by the boxes.
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/routes.dart';
import 'package:oblik/core/rpc/rpc_client.dart';

import '../../../../harness_core/harness.dart';
import '../../../../support/fake_rpc.dart';
import '../../../../support/test_app.dart';
import '../../services_fixtures.dart';
import '../service_card_page/service_card_page_harness.dart';
import 'service_roles_dialog_harness.dart';

Future<ServiceRolesDialogHarness> _open(
  WidgetTester tester,
  FakeRpc rpc,
) async {
  final app = await pumpApp(
    tester,
    rpc,
    location: AppRoutes.connectedService('crm'),
  );
  final card = app.harness(ServiceCardPageHarness.kind);
  await card.action('roles').tap();
  return card.rolesDialog;
}

void main() {
  testWidgets(
    'the roles of the service, explained, changed from the keyboard',
    (tester) async {
      final rpc = servicesRpc([crm()]);
      final dialog = await _open(tester, rpc);
      expect(dialog.title, 'Права сервісу «Наша CRM»');
      expect(dialog.roles.checked, ['Лише перегляд']);
      expect(
        dialog.explanation('viewer').text,
        'Лише перегляд: Бачить усе, нічого не змінює',
      );
      await dialog.keys.space();
      expect(dialog.explanation('administrator'), isShown);
      await dialog.keys.submit();
      expect(rpc.lastParams('access.userRoles.set'), {
        'user': crmUserId,
        'roles': ['administrator', 'viewer'],
      });
    },
  );

  testWidgets('a refusal of the server stands by the boxes', (tester) async {
    const refusal = 'Виберіть права сервісу';
    final rpc = servicesRpc([crm()])
      ..onError(
        'access.userRoles.set',
        const RpcException(
          code: RpcErrorCode.validation,
          message: refusal,
          data: {
            'messages': [
              {'field': 'roles', 'message': refusal},
            ],
          },
        ),
      );
    final dialog = await _open(tester, rpc);
    await dialog.roles.box('viewer').toggle();
    await dialog.keys.submit();
    expect(dialog.roles.error, refusal);
  });
}
