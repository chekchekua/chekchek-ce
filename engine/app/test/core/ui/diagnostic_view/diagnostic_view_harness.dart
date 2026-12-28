import 'package:flutter/widgets.dart';
import 'package:oblik/core/ui/diagnostic_view/diagnostic_view.dart';

import '../../../harness_core/harness.dart';

/// `DiagnosticList`: the diagnostics, errors first, or the text of an empty
/// list.
class DiagnosticListHarness extends Harness {
  DiagnosticListHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<DiagnosticListHarness>(
    'список діагностик',
    _isList,
    DiagnosticListHarness.new,
  );

  static bool _isList(Widget w) => w is DiagnosticList;

  /// The tiles in the order shown.
  List<DiagnosticTileHarness> get tiles => all(DiagnosticTileHarness.kind);
}

/// `DiagnosticTile`: a message, its cause and fix, a link, the table of the
/// breakdown.
class DiagnosticTileHarness extends Harness {
  DiagnosticTileHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<DiagnosticTileHarness>(
    'діагностика',
    _isTile,
    DiagnosticTileHarness.new,
  );

  static bool _isTile(Widget w) => w is DiagnosticTile;

  /// «Відкрити документ» / «Відкрити звіт» of the diagnostic.
  ButtonHarness get link => first(ButtonHarness.kind);

  Future<void> openLink() => link.tap();

  /// «Показати кожного» of a diagnostic said once for several.
  Future<void> showEach() => link.tap();

  /// The breakdown of the diagnostic's number: the explanation table
  /// `grid:explanation.<code>`.
  DsTraceTableHarness get table => first(DsTraceTableHarness.kind);
}
