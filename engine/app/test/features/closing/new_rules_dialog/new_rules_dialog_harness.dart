// Harness of «Нові правила програми» (`NewRulesDialog`): what is switched on,
// the month it starts from, the warning about a later month.
import 'package:material_ui/material_ui.dart';
import 'package:oblik/features/closing/new_rules_dialog/new_rules_dialog.dart';

import '../../../harness_core/harness.dart';

class NewRulesDialogHarness extends AppDialogHarness {
  NewRulesDialogHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<NewRulesDialogHarness>(
    'нові правила програми',
    _isDialog,
    NewRulesDialogHarness.new,
  );

  static bool _isDialog(Widget w) => w is NewRulesDialog;

  /// What the accountant confirms, with the names of the reports.
  WidgetHarness get explanation =>
      byKey(WidgetHarness.kind, const Key('new-rules-text'));

  /// «З місяця».
  DsDropdownHarness get from =>
      byKey(DsDropdownHarness.kind, const Key('new-rules-from'));

  /// The warning that one report would be counted in two ways.
  NoticeBannerHarness get split =>
      byKey(NoticeBannerHarness.kind, const Key('new-rules-split'));

  ButtonHarness get confirmButton => button(const Key('new-rules-confirm'));

  @override
  Future<void> confirm() => confirmButton.tap();
}
