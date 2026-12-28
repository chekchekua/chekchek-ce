import 'package:flutter/widgets.dart';
import 'package:oblik/core/ui/assisted_note/assisted_note.dart';

import '../../../harness_core/harness.dart';

/// Drives `AssistedNote`, the strip over a form that a module filled: its text
/// and «Повернути, як було».
class AssistedNoteHarness extends Harness {
  AssistedNoteHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<AssistedNoteHarness>(
    'смужка заповненого модулем',
    _isNote,
    AssistedNoteHarness.new,
  );

  static bool _isNote(Widget w) => w is AssistedNote;

  /// «Помічник заповнив 2 поля».
  String get message => first(NoticeBannerHarness.kind).message;

  /// «Повернути, як було (Ctrl+Z)».
  ButtonHarness get undoButton =>
      byKey(ButtonHarness.kind, AssistedNote.undoButtonKey);

  Future<void> undo() => undoButton.tap();
}
