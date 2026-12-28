// Drives the tab of a register of the panel of a document.
import 'package:flutter/widgets.dart';
import 'package:oblik/features/documents/document_form_page/document_panels/register_movements_table/register_movements_table.dart';

import '../../../../../harness_core/harness.dart';

class RegisterMovementsTableHarness extends Harness {
  RegisterMovementsTableHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<RegisterMovementsTableHarness>(
    'рухи регістру',
    _is,
    RegisterMovementsTableHarness.new,
  );

  static bool _is(Widget w) => w is RegisterMovementsTable;

  /// The movements.
  DenseTableHarness get table => first(DenseTableHarness.kind);
}
