// Harness of «Ціна й дохід» in the card of a cost object
// (`CostObjectTermsPanel`): the records with their dates and «Новий запис».
import 'package:material_ui/material_ui.dart';
import 'package:oblik/features/catalogs/cost_object_terms_panel/cost_object_terms_panel.dart';

import '../../../harness_core/harness.dart';

class CostObjectTermsPanelHarness extends Harness {
  CostObjectTermsPanelHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<CostObjectTermsPanelHarness>(
    "ціна й дохід об'єкта витрат",
    _isPanel,
    CostObjectTermsPanelHarness.new,
  );

  static bool _isPanel(Widget w) => w is CostObjectTermsPanel;

  /// The records, oldest first.
  DenseTableHarness get records =>
      byKey(DenseTableHarness.kind, const Key('cost-object-terms'));

  /// «Новий запис (Ins)».
  ButtonHarness get newButton =>
      first(ActionButtonsHarness.kind).action('create');
}
