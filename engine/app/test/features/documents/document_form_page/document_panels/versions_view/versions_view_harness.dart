// Drives «Версії» of the panel of a document and a version opened read-only.
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/features/documents/document_form_page/document_panels/versions_view/versions_view.dart';

import '../../../../../harness_core/harness.dart';
import '../../../../history/version_history_table_harness.dart';

class VersionsViewHarness extends Harness {
  VersionsViewHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<VersionsViewHarness>(
    'версії документа',
    _isView,
    VersionsViewHarness.new,
  );

  static bool _isView(Widget w) => w is VersionsView;

  VersionHistoryTableHarness get table =>
      first(VersionHistoryTableHarness.kind);
}

class VersionSnapshotDialogHarness extends AppDialogHarness {
  VersionSnapshotDialogHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<VersionSnapshotDialogHarness>(
    'версія документа',
    _isSnapshot,
    VersionSnapshotDialogHarness.new,
  );

  static bool _isSnapshot(Widget w) => w is VersionSnapshotDialog;

  /// «Що змінилося».
  Future<void> showDiff() =>
      byKey(WidgetHarness.kind, const Key('snapshot-tab-diff')).tap();
}
