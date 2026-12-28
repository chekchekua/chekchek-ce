import 'package:flutter/widgets.dart';
import 'package:oblik/core/ui/all_good/all_good.dart';

import '../../../harness_core/harness.dart';

/// `AllGood`: the tick and the text of a panel with nothing left to do.
class AllGoodHarness extends Harness {
  AllGoodHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<AllGoodHarness>(
    '«усе гаразд»',
    _isAllGood,
    AllGoodHarness.new,
  );

  static bool _isAllGood(Widget w) => w is AllGood;
}
