// Drives the line of an employee's card about the terms in force
// (`EmployeeTermsNote`).
import 'package:material_ui/material_ui.dart';
import 'package:oblik_payroll/features/hr/employee_terms_note/employee_terms_note.dart';

import '../../../../../../../engine/app/test/harness_core/harness.dart';

class EmployeeTermsNoteHarness extends Harness {
  EmployeeTermsNoteHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<EmployeeTermsNoteHarness>(
    'умови працівника в картці',
    _isNote,
    EmployeeTermsNoteHarness.new,
  );

  static bool _isNote(Widget w) => w is EmployeeTermsNote;

  /// The card shows the line.
  bool get isNoteShown => has(NoticeBannerHarness.kind);

  @override
  String get text => first(NoticeBannerHarness.kind).message;
}
