// `GridSticky` and `GridStickyCells`: the columns of a grid wider than its space
// that stay in view while the rest scrolls sideways.
import 'package:flutter_test/flutter_test.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/core/ui/ds/ds.dart';

import '../../gallery_harness.dart';
import 'sticky_cells_harness.dart';

/// «№» 40, a name 100, four columns of 100, a sum 100, a note 100.
const _widths = [40.0, 100.0, 100.0, 100.0, 100.0, 100.0, 100.0, 100.0];
const _lefts = [0.0, 40.0, 140.0, 240.0, 340.0, 440.0, 540.0, 640.0];

GridSticky _of(Set<int> wanted, double view) => GridSticky.within(
  lefts: _lefts,
  widths: _widths,
  wanted: wanted,
  view: view,
);

void main() {
  test('a column stays at its place while it is in view, and stops at the edge '
      'it would leave by', () {
    final s = _of({0, 1, 6}, 400);
    // The start: the name is at its place, the sum at the right edge.
    expect(s.leftOf(1, 0), 40);
    expect(s.leftOf(6, 0), 300);
    // The end (740 − 400): the sum has reached its place, the name holds left.
    expect(s.leftOf(0, 340), 340);
    expect(s.leftOf(1, 340), 380);
    expect(s.leftOf(6, 340), 540);
    // The others scroll.
    expect(s.leftOf(3, 340), 240);
  });

  test('a grid that fits moves nothing', () {
    final s = _of({0, 1, 6}, 800);
    for (var c = 0; c < _lefts.length; c++) {
      expect(s.leftOf(c, 0), _lefts[c]);
    }
  });

  test('columns that would take the space of the rest do not stick', () {
    expect(_of({0, 1, 6}, 400).columns, {0, 1, 6}); // 240 of 400
    expect(_of({0, 1, 6}, 390).columns, isEmpty); // 240 of 390
  });

  test('a column is brought into view between the ones that stay', () {
    final s = _of({0, 1, 6}, 400);
    expect(s.offsetShowing(2, 0), 0); // 140–240 of the free 140–300
    expect(s.offsetShowing(3, 0), 40); // 340 at the left edge of the sum
    expect(s.offsetShowing(2, 340), 0); // under the name: back to its right
    expect(s.offsetShowing(6, 120), 120); // always in view
  });

  testWidgets('the cells of a row: the name and the sum stay, the rest passes '
      'under them', (tester) async {
    final scroll = ScrollController();
    addTearDown(scroll.dispose);
    final screen = await pumpComponent(
      tester,
      Align(
        alignment: Alignment.topLeft,
        child: SizedBox(
          width: 400,
          child: SingleChildScrollView(
            controller: scroll,
            scrollDirection: Axis.horizontal,
            child: SizedBox(
              width: 740,
              child: GridStickyCells(
                sticky: _of({0, 1, 6}, 400),
                held: const {0, 1, 6},
                scroll: scroll,
                height: 28,
                color: Colors.white,
                cells: [
                  for (final (i, w) in _widths.indexed)
                    SizedBox(
                      width: w,
                      child: Center(child: Text('$i')),
                    ),
                ],
              ),
            ),
          ),
        ),
      ),
    );
    final row = screen.first(GridStickyCellsHarness.kind);
    final origin = row.cell(0).left;
    double at(int c) => row.cell(c).left - origin;
    expect(at(1), 40);
    expect(at(6), 300);
    expect(at(3), 240);
    // Held or not, a cell is as high as the row: the labels of a header of two
    // lines stand on one level.
    for (var c = 0; c < _widths.length; c++) {
      expect(row.cell(c).center.dy, row.cell(0).center.dy);
    }
    scroll.jumpTo(340);
    await tester.pump();
    expect(at(1), 40);
    expect(at(6), 200);
    expect(at(3), closeTo(-100, 0.5));
  });
}
