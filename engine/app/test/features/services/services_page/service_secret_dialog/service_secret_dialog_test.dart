// Checks the dialog of a new key: it warns that the key is shown once, Enter
// copies it, no screenshot of a bug report is allowed while it is open.
import 'package:flutter/services.dart';
import 'package:flutter_test/flutter_test.dart';
import 'package:oblik/core/providers.dart';
import 'package:oblik/core/routes.dart';

import '../../../../harness_core/harness.dart';
import '../../../../support/test_app.dart';
import '../../services_fixtures.dart';
import '../service_card_page/service_card_page_harness.dart';
import 'service_secret_dialog_harness.dart';

void main() {
  testWidgets('shown once, copied by Enter, hidden from bug reports', (
    tester,
  ) async {
    String? copied;
    tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
      SystemChannels.platform,
      (call) async {
        if (call.method == 'Clipboard.setData') {
          copied = (call.arguments as Map)['text'] as String?;
        }
        return null;
      },
    );
    addTearDown(
      () => tester.binding.defaultBinaryMessenger.setMockMethodCallHandler(
        SystemChannels.platform,
        null,
      ),
    );
    final app = await pumpApp(
      tester,
      servicesRpc([crm()])..onValue('ext.serviceToken.create', {
        'service': crm(),
        'token': crmKey,
      }),
      location: AppRoutes.connectedService('crm'),
    );
    final card = app.harness(ServiceCardPageHarness.kind);
    await card.action('newKey').tap();
    await card.question.confirmButton.tap();
    final dialog = app.harness(ServiceSecretDialogHarness.kind);
    final diagnostics = app.container.read(clientDiagnosticsProvider);
    expect(dialog.title, 'Новий ключ сервісу «Наша CRM»');
    expect(dialog.onceBanner.message, contains('вдруге програма цього не'));
    expect(diagnostics.secretShown, isTrue);
    await dialog.keys.enter();
    expect(copied, crmKey);
    expect(app.screen, showsText('Ключ скопійовано'));
    await dialog.keys.submit();
    expect(card.secretDialog, isNotShown);
    expect(diagnostics.secretShown, isFalse);
  });
}
