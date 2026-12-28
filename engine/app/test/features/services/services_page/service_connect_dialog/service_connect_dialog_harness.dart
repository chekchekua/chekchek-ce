// Drives «Під'єднати сервіс» (`ServiceConnectDialog`): «Назва», «Код», the
// address, the rights; then the key and the secret, shown once.
import 'package:material_ui/material_ui.dart';
import 'package:oblik/features/services/services_page/service_connect_dialog/service_connect_dialog.dart';

import '../../../../harness_core/harness.dart';
import '../../../users/check_list/check_list_harness.dart';
import '../../service_secrets_harness.dart';

class ServiceConnectDialogHarness extends AppDialogHarness with ServiceSecrets {
  ServiceConnectDialogHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<ServiceConnectDialogHarness>(
    'під\'єднання сервісу',
    _isDialog,
    ServiceConnectDialogHarness.new,
  );

  static bool _isDialog(Widget w) => w is ServiceConnectDialog;

  FieldHarness get nameField => field('name');
  FieldHarness get codeField => field('code');
  FieldHarness get urlField => field('url');
  CheckListHarness get roles => first(CheckListHarness.kind);

  /// «Сервіс під'єднано, але адресу … не прийнято».
  NoticeBannerHarness get refusedAddress =>
      byKey(NoticeBannerHarness.kind, const Key('service-address-refused'));

  ButtonHarness get doneButton => button(const Key('service-connect-done'));
}
