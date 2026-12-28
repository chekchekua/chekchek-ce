import 'package:flutter/widgets.dart';
import 'package:oblik/core/ui/document_status.dart';
import 'package:oblik/core/ui/ds/ds.dart';

import '../../harness_core/harness.dart';

/// Drives `DocStatusBadge`, the status of a document, however it looks (a badge
/// or a pill, depending on the theme).
class DocStatusBadgeHarness extends Harness {
  DocStatusBadgeHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<DocStatusBadgeHarness>(
    'стан документа',
    _isStatus,
    DocStatusBadgeHarness.new,
  );

  static bool _isStatus(Widget w) => w is DocStatusBadge;

  StatusLook get _look {
    final w = widgetAs<DocStatusBadge>();
    return docStatusLook(w.status, deletionMark: w.deletionMark);
  }

  /// «Проведено», «Чернетка», «Позначено на вилучення».
  String get label => _look.label;

  StatusTone get tone => _look.tone;

  /// Whether it is drawn as a filled pill («chek chek»).
  bool get isPill => exists && has(StatusPillHarness.kind);
}
