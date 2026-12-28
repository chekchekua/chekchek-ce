// Drives «Дт/Кт» of the panel of a document: the entries, their explanation,
// their total and the menu of an entry.
import 'package:flutter/widgets.dart';
import 'package:oblik/features/documents/document_form_page/document_panels/gl_entries_table/gl_entries_table.dart';

import '../../../../../harness_core/harness.dart';

class GlEntriesTableHarness extends Harness {
  GlEntriesTableHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<GlEntriesTableHarness>(
    'проводки документа',
    _is,
    GlEntriesTableHarness.new,
  );

  static bool _is(Widget w) => w is GlEntriesTable;

  /// The entries (`panel-gl-table`).
  DenseTableHarness get table =>
      byKey(DenseTableHarness.kind, const Key('panel-gl-table'));

  /// «?» of the current entry: its amount has an explanation
  /// (`action:explain-entry`).
  ExplainButtonHarness get explainButton =>
      byKey(ExplainButtonHarness.kind, const Key('gl-explain'));

  /// «Разом: …» under the entries.
  String get total =>
      byKey(GridFooterHarness.kind, const Key('panel-gl-total')).text;

  /// The menu of an entry (Enter on it): card, analysis, trial balance.
  DrillMenuDialogHarness get drillMenu => screen.drillMenu;
}
