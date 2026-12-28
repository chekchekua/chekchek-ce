// Drives a record of the terms of a cost object (`CostObjectTermDialog`): what
// it sets, the date and the value.
import 'package:material_ui/material_ui.dart';
import 'package:oblik/features/catalogs/cost_object_term_dialog/cost_object_term_dialog.dart';

import '../../../harness_core/harness.dart';

class CostObjectTermDialogHarness extends AppDialogHarness {
  CostObjectTermDialogHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<CostObjectTermDialogHarness>(
    "умова об'єкта витрат",
    _isDialog,
    CostObjectTermDialogHarness.new,
  );

  static bool _isDialog(Widget w) => w is CostObjectTermDialog;

  /// The form of the record.
  FormBuilderHarness get form => first(FormBuilderHarness.kind);

  /// Whether the dialog has the field [name].
  bool hasField(String name) =>
      form.fields.any((f) => f.name == name && f.exists);
}
