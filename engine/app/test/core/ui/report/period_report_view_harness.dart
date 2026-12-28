import 'package:flutter/widgets.dart';
import 'package:oblik/core/ui/report/period_report_view.dart';

import '../../../harness_core/harness.dart';

/// `PeriodReportView`: a report of the working period inside a page of a
/// module, with the link to the same report in the viewer.
class PeriodReportViewHarness extends Harness {
  PeriodReportViewHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<PeriodReportViewHarness>(
    'звіт періоду',
    _isView,
    PeriodReportViewHarness.new,
  );

  static bool _isView(Widget w) => w is PeriodReportView;

  String get _code => widgetAs<PeriodReportView>().reportKey.code;

  /// «Відкрити у звітах (параметри, PDF)».
  ButtonHarness get openInReportsButton => button(Key('open-report-$_code'));
}
