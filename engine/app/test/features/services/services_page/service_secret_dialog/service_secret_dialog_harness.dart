// Drives the dialog that shows a new key or secret of a service once
// (`ServiceSecretDialog`).
import 'package:material_ui/material_ui.dart';
import 'package:oblik/features/services/services_page/service_secret_dialog/service_secret_dialog.dart';

import '../../../../harness_core/harness.dart';
import '../../service_secrets_harness.dart';

class ServiceSecretDialogHarness extends AppDialogHarness with ServiceSecrets {
  ServiceSecretDialogHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<ServiceSecretDialogHarness>(
    'новий ключ чи секрет сервісу',
    _isDialog,
    ServiceSecretDialogHarness.new,
  );

  static bool _isDialog(Widget w) => w is ServiceSecretDialog;

  ButtonHarness get doneButton => button(const Key('service-secret-done'));
}
