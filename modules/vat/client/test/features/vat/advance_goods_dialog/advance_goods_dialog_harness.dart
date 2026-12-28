// Harness for `AdvanceGoodsDialog`: the amounts of the rows of the invoices for
// payment that partial prepayments pay for.
import 'package:material_ui/material_ui.dart';
import 'package:oblik_vat/features/vat/advance_goods_dialog/advance_goods_dialog.dart';

import '../../../../../../../engine/app/test/harness_core/harness.dart';

class AdvanceGoodsDialogHarness extends Harness {
  AdvanceGoodsDialogHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<AdvanceGoodsDialogHarness>(
    'товари часткових передоплат',
    _isDialog,
    AdvanceGoodsDialogHarness.new,
  );

  static bool _isDialog(Widget w) => w is AdvanceGoodsDialog;

  /// The amount of row [row] of payment [advance] (both from 0).
  FieldHarness amount(int advance, int row) => field('row-$advance-$row');

  /// «Сформувати ПН (Ctrl+Enter)».
  ButtonHarness get generateButton => button(const Key('advance-goods-save'));

  /// «Скасувати».
  ButtonHarness get cancelButton => button(const Key('advance-goods-cancel'));
}

extension AdvanceGoodsDialogs on Harness {
  AdvanceGoodsDialogHarness get advanceGoodsDialog =>
      first(AdvanceGoodsDialogHarness.kind);
}
