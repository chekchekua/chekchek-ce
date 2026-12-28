// Harness of «Реквізити сторін» of a document (`RequisitesDialog`): where the
// requisites come from, the changes and «Оновити реквізити з карток».
import 'package:material_ui/material_ui.dart';
import 'package:oblik/core/ui/ds/ds.dart';

import '../../../../harness_core/harness.dart';

/// The dialog of the requisites a document prints with
/// (`requisites_dialog.dart`).
class RequisitesDialogHarness extends AppDialogHarness {
  RequisitesDialogHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<RequisitesDialogHarness>(
    'реквізити сторін документа',
    _isDialog,
    RequisitesDialogHarness.new,
  );

  static bool _isDialog(Widget w) => w is AppDialog;

  /// Where the requisites of the document come from.
  String get origin =>
      byKey(WidgetHarness.kind, const Key('requisites-origin')).value;

  static const refreshKey = Key('action-refreshRequisites');

  /// «Оновити реквізити з карток» (Ctrl+Enter).
  ButtonHarness get refreshButton => button(refreshKey);

  Future<void> refresh() => refreshButton.tap();
}
