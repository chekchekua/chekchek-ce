import 'package:material_ui/material_ui.dart';
import 'package:oblik/core/ui/ds/ds.dart';

import '../../../../../harness_core/harness.dart';

/// `FoldedNotices`: the notices over the content of a screen.
class FoldedNoticesHarness extends Harness {
  FoldedNoticesHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<FoldedNoticesHarness>(
    'згорнуті повідомлення',
    _isFolded,
    FoldedNoticesHarness.new,
  );

  static bool _isFolded(Widget w) => w is FoldedNotices;

  List<String> get messages => first(ServerNoticesHarness.kind).messages;

  /// «Ще N» / «Згорнути».
  ButtonHarness get more =>
      button(Key('${widgetAs<FoldedNotices>().noticesKey}-more'));
}
