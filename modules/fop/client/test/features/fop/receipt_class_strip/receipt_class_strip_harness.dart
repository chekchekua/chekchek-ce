// Harness of the strip «чи є ці кошти доходом» over a money document of a payer
// of the single tax (`ReceiptClassStrip`, an addition of `fop` to the document
// form) and of its dialog «Класифікація для книги обліку доходів».
import 'package:material_ui/material_ui.dart';
import 'package:oblik_fop/features/fop/receipt_class_strip/receipt_class_strip.dart';

import '../../../../../../../engine/app/test/harness_core/harness.dart';

class ReceiptClassStripHarness extends Harness {
  ReceiptClassStripHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<ReceiptClassStripHarness>(
    'смуга класифікації надходження',
    _isStrip,
    ReceiptClassStripHarness.new,
  );

  static bool _isStrip(Widget w) => w is ReceiptClassStrip;

  /// The banner itself: shown only when there is something to say.
  NoticeBannerHarness get banner =>
      byKey(NoticeBannerHarness.kind, const Key('receipt-class-strip'));

  /// «Класифікувати»: the dialog is on the screen.
  Future<FormDialogHarness> classify() async {
    await byKey(ButtonHarness.kind, const Key('receipt-class-set')).tap();
    return _dialog;
  }

  FormDialogHarness get _dialog =>
      screen.byKey(FormDialogHarness.kind, const Key('receipt-class-dialog'));
}

extension DocumentFormReceiptClass on DocumentFormHarness {
  /// The strip over the header.
  ReceiptClassStripHarness get receiptClass =>
      first(ReceiptClassStripHarness.kind);

  /// «⋮» → «Класифікувати для книги доходів»: the dialog is on the screen.
  Future<FormDialogHarness> classifyFromMenu() async {
    await moreAction(const Key('receiptClass'));
    return receiptClass._dialog;
  }
}
