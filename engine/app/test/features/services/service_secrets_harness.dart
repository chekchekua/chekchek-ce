// The part of a dialog that shows the key and the secret of a service once
// (`ServiceSecretsView`).
import 'package:material_ui/material_ui.dart';

import '../../harness_core/harness.dart';

mixin ServiceSecrets on Harness {
  DsReadOnlyFieldHarness get keyField =>
      byKey(DsReadOnlyFieldHarness.kind, const Key('service-key'));

  ButtonHarness get copyKeyButton => button(const Key('service-key-copy'));

  DsReadOnlyFieldHarness get secretField =>
      byKey(DsReadOnlyFieldHarness.kind, const Key('service-secret'));

  ButtonHarness get copySecretButton =>
      button(const Key('service-secret-copy'));

  /// «Адреса програми для сервісу».
  DsReadOnlyFieldHarness get programUrlField =>
      byKey(DsReadOnlyFieldHarness.kind, const Key('service-program-url'));

  /// «Скопіюйте зараз…: вдруге програма цього не покаже».
  NoticeBannerHarness get onceBanner =>
      byKey(NoticeBannerHarness.kind, const Key('service-once'));
}
