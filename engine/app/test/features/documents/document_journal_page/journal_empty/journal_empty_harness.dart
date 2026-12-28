// Drives the empty state of the document journal (`JournalEmpty`): its message
// and «Показати їх».
import 'package:material_ui/material_ui.dart';
import 'package:oblik/features/documents/document_journal_page/journal_empty/journal_empty.dart';

import '../../../../harness_core/harness.dart';

class JournalEmptyHarness extends Harness {
  JournalEmptyHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<JournalEmptyHarness>(
    'порожній журнал',
    _isEmpty,
    JournalEmptyHarness.new,
  );

  static bool _isEmpty(Widget w) => w is JournalEmpty;

  /// «Показати їх».
  ButtonHarness get show => button(const Key('journal-empty-show'));
}
