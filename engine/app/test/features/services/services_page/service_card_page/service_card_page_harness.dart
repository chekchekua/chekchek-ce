// Drives the card of a connected service (`ServiceCardPage`): «Події» with the
// state and its explanation, «Доступ», what the service declared, and the
// dialogs of its commands.
import 'package:material_ui/material_ui.dart';
import 'package:oblik/features/services/services_page/service_card_page/service_card_page.dart';

import '../../../../harness_core/harness.dart';
import '../service_roles_dialog/service_roles_dialog_harness.dart';
import '../service_secret_dialog/service_secret_dialog_harness.dart';

class ServiceCardPageHarness extends Harness {
  ServiceCardPageHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<ServiceCardPageHarness>(
    'картка сервісу',
    _isCard,
    ServiceCardPageHarness.new,
  );

  static bool _isCard(Widget w) => w is ServiceCardPage;

  PageFrameHarness get page => first(PageFrameHarness.kind);

  /// «Такого сервісу в цій базі немає».
  EmptyStateHarness get missing =>
      byKey(EmptyStateHarness.kind, const Key('service-card-missing'));

  /// A button of the card by the id of its action.
  ButtonHarness action(String id) => button(Key('action-$id'));

  StatusBadgeHarness get state =>
      byKey(StatusBadgeHarness.kind, const Key('service-delivery-state'));

  /// What the state means and what to do.
  String get explanation =>
      byKey(WidgetHarness.kind, const Key('service-delivery-text')).text;

  KeyValueListHarness get delivery => byKey(
    TitledCardHarness.kind,
    const Key('service-delivery'),
  ).first(KeyValueListHarness.kind);

  KeyValueListHarness get access => byKey(
    TitledCardHarness.kind,
    const Key('service-access'),
  ).first(KeyValueListHarness.kind);

  /// How the trial message ended.
  NoticeBannerHarness get checked =>
      byKey(NoticeBannerHarness.kind, const Key('service-check'));

  /// The advice to replace the secret after another address.
  NoticeBannerHarness get moved =>
      byKey(NoticeBannerHarness.kind, const Key('service-moved'));

  /// The fields and the buttons of the service.
  SimpleTableHarness get declared => first(SimpleTableHarness.kind);

  /// «Нічого: своїх полів…».
  WidgetHarness get declaredNone =>
      byKey(WidgetHarness.kind, const Key('service-declared-none'));

  /// «Назва сервісу» and «Адреса сервісу» (in the overlay).
  FormDialogHarness get form => screen.first(FormDialogHarness.kind);

  /// «Прибрати адресу» of the dialog of the address.
  ButtonHarness get removeAddressButton =>
      screen.button(const Key('service-address-remove'));

  ServiceRolesDialogHarness get rolesDialog =>
      screen.first(ServiceRolesDialogHarness.kind);

  ServiceSecretDialogHarness get secretDialog =>
      screen.first(ServiceSecretDialogHarness.kind);

  /// The question before a key or a secret is replaced.
  ConfirmDialogHarness get question => screen.confirmDialog;
}
