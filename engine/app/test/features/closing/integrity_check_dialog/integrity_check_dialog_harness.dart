// Harness of «Перевірка обліку» (`IntegrityCheckDialog`): the progress of the
// check, what it found, «Перевірити ще раз».
import 'package:material_ui/material_ui.dart';
import 'package:oblik/features/closing/integrity_check_dialog/integrity_check_dialog.dart';

import '../../../core/ui/diagnostic_view/diagnostic_view_harness.dart';
import '../../../core/ui/job_progress/job_progress_harness.dart';
import '../../../harness_core/harness.dart';

class IntegrityCheckDialogHarness extends AppDialogHarness {
  IntegrityCheckDialogHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<IntegrityCheckDialogHarness>(
    'перевірка обліку',
    _isDialog,
    IntegrityCheckDialogHarness.new,
  );

  static bool _isDialog(Widget w) => w is IntegrityCheckDialog;

  /// «Частина 3 з 12» with «Скасувати».
  JobProgressViewHarness get progress => first(JobProgressViewHarness.kind);

  /// «Порушень — 1, попереджень і підказок — 2».
  NoticeBannerHarness get summary =>
      byKey(NoticeBannerHarness.kind, const Key('integrity-check-summary'));

  /// «Порушень і попереджень немає».
  NoticeBannerHarness get none =>
      byKey(NoticeBannerHarness.kind, const Key('integrity-check-none'));

  /// Why there is no result: an error or a cancellation.
  NoticeBannerHarness get stopped =>
      byKey(NoticeBannerHarness.kind, const Key('integrity-check-stopped'));

  /// What the check found, errors first.
  DiagnosticListHarness get found => first(DiagnosticListHarness.kind);

  ButtonHarness get againButton => button(const Key('integrity-check-again'));

  Future<void> again() => againButton.tap();
}

/// «Перевірка обліку» on the screen.
extension IntegrityCheck on Harness {
  IntegrityCheckDialogHarness get integrityCheckDialog =>
      first(IntegrityCheckDialogHarness.kind);
}
