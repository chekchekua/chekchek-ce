// Drives «Під'єднані сервіси» (`ServicesPage`): the list and its commands.
import 'package:material_ui/material_ui.dart';
import 'package:oblik/features/services/services_page/services_page.dart';

import '../../../harness_core/harness.dart';
import 'service_card_page/service_card_page_harness.dart';
import 'service_connect_dialog/service_connect_dialog_harness.dart';

class ServicesPageHarness extends Harness {
  ServicesPageHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<ServicesPageHarness>(
    'під\'єднані сервіси',
    _isPage,
    ServicesPageHarness.new,
  );

  static bool _isPage(Widget w) => w is ServicesPage;

  PageFrameHarness get page => first(PageFrameHarness.kind);

  ListBuilderHarness get list => first(ListBuilderHarness.kind);

  DenseTableHarness get table => list.table;

  /// The badge «Події» of the service [name].
  StatusBadgeHarness delivery(String name) =>
      table.rowWithText(name).cell('Події').first(StatusBadgeHarness.kind);

  /// Ins: «Під'єднати сервіс» (in the overlay).
  Future<ServiceConnectDialogHarness> connect() async {
    await list.action('create').tap();
    return dialog;
  }

  ServiceConnectDialogHarness get dialog =>
      screen.first(ServiceConnectDialogHarness.kind);

  /// Enter on the row of the service [name]: its card.
  Future<ServiceCardPageHarness> open(String name) async {
    await table.rowWithText(name).select();
    await keys.enter();
    return screen.first(ServiceCardPageHarness.kind);
  }

  /// The question of «Вимкнути (Del)».
  ConfirmDialogHarness get question => screen.confirmDialog;
}
