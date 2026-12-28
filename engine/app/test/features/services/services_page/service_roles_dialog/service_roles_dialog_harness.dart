// Drives «Права сервісу «…»» (`ServiceRolesDialog`).
import 'package:material_ui/material_ui.dart';
import 'package:oblik/features/services/services_page/service_roles_dialog/service_roles_dialog.dart';

import '../../../../harness_core/harness.dart';
import '../../../users/check_list/check_list_harness.dart';

class ServiceRolesDialogHarness extends AppDialogHarness {
  ServiceRolesDialogHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<ServiceRolesDialogHarness>(
    'права сервісу',
    _isDialog,
    ServiceRolesDialogHarness.new,
  );

  static bool _isDialog(Widget w) => w is ServiceRolesDialog;

  CheckListHarness get roles => first(CheckListHarness.kind);

  /// What the chosen role [code] allows.
  WidgetHarness explanation(String code) =>
      byKey(WidgetHarness.kind, Key('service-role-$code'));
}
