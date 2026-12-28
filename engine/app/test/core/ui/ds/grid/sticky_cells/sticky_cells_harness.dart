// Drives `GridStickyCells`: a row of a grid wider than its space, with the cells
// held in view.
import 'package:material_ui/material_ui.dart';
import 'package:oblik/core/ui/ds/ds.dart';

import '../../../../../harness_core/harness.dart';

class GridStickyCellsHarness extends Harness {
  GridStickyCellsHarness(super.tester, super.root, super.description);

  static const kind = HarnessKind<GridStickyCellsHarness>(
    'рядок із закріпленими клітинками',
    _isRow,
    GridStickyCellsHarness.new,
  );

  static bool _isRow(Widget w) => w is GridStickyCells;

  /// Where the cell of column [c] is in the window.
  Rect cell(int c) {
    final widget = widgetAs<GridStickyCells>().cells[c];
    for (final e in descendantsOf(element)) {
      if (!identical(e.widget, widget)) continue;
      final box = e.findRenderObject()! as RenderBox;
      return box.localToGlobal(Offset.zero) & box.size;
    }
    throw HarnessFailure('$description: немає клітинки $c.');
  }
}
