import 'package:flutter/widgets.dart';
import 'package:oblik/core/ui/recent_documents/recent_documents.dart';

import '../../../harness_core/harness.dart';

/// `RecentDocumentsTable`: the latest documents of some types.
class RecentDocumentsTableHarness extends Harness {
  RecentDocumentsTableHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<RecentDocumentsTableHarness>(
    'останні документи',
    _isTable,
    RecentDocumentsTableHarness.new,
  );

  static bool _isTable(Widget w) => w is RecentDocumentsTable;

  /// The table of the documents.
  DenseTableHarness get table => first(DenseTableHarness.kind);

  /// Opens the document at [position] with a double click.
  Future<void> open(int position) => table.row(position).open();
}
