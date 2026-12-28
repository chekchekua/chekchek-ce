import 'dart:math' as math;

import 'package:material_ui/material_ui.dart';

import '../grid_style.dart';

/// Which columns of a grid wider than its space stay in view while the rest
/// scrolls sideways: the words a row is known by (the individual, the
/// counterparty) and its main amount («Сума» of a payroll). A column keeps its
/// place while that place is in view and stops at the edge when it would leave,
/// so nothing moves in a grid that fits.
@immutable
class GridSticky {
  const GridSticky({
    required this.lefts,
    required this.widths,
    required this.columns,
    required this.view,
  });

  /// The columns [wanted] of a grid laid out as [lefts] and [widths] in a
  /// space [view] wide; none when together they take more than [maxShare] of
  /// it, because the rest would have no room to scroll in.
  factory GridSticky.within({
    required List<double> lefts,
    required List<double> widths,
    required Set<int> wanted,
    required double view,
  }) {
    final taken = wanted.fold<double>(0, (s, c) => s + widths[c]);
    return GridSticky(
      lefts: lefts,
      widths: widths,
      columns: taken <= view * maxShare ? wanted : const {},
      view: view,
    );
  }

  /// The largest share of the space that the sticky columns may take.
  static const maxShare = 0.6;

  static const none = GridSticky(lefts: [], widths: [], columns: {}, view: 0);

  /// The left edges and the widths of all the columns of the grid.
  final List<double> lefts;
  final List<double> widths;

  /// The indices of the sticky columns.
  final Set<int> columns;

  /// The width of the visible part of the grid.
  final double view;

  /// The width that the sticky columns before [c] cover at the left edge.
  double coverBefore(int c) => _cover((s) => s < c);

  /// The width that the sticky columns after [c] cover at the right edge.
  double coverAfter(int c) => _cover((s) => s > c);

  double _cover(bool Function(int column) counts) =>
      columns.where(counts).fold<double>(0, (sum, s) => sum + widths[s]);

  /// The left edge of column [c] in a grid scrolled by [offset].
  double leftOf(int c, double offset) {
    if (!columns.contains(c)) return lefts[c];
    final least = offset + coverBefore(c);
    final most = offset + view - coverAfter(c) - widths[c];
    return math.max(least, math.min(lefts[c], math.max(least, most)));
  }

  /// The offset at which column [c] is whole between the sticky ones, nearest
  /// to [offset]. A sticky column is always in view.
  double offsetShowing(int c, double offset) {
    if (columns.contains(c)) return offset;
    final before = coverBefore(c);
    final after = coverAfter(c);
    final left = lefts[c];
    final right = left + widths[c];
    if (left < offset + before || widths[c] > view - before - after) {
      return left - before;
    }
    return right > offset + view - after ? right + after - view : offset;
  }
}

/// The cells of a row of a grid, those of the sticky columns ([GridSticky])
/// held in view over the others as [scroll] moves. The tree below is the same
/// whether the grid scrolls or fits, so an open cell editor lives through a
/// change of the window.
class GridStickyCells extends StatelessWidget {
  const GridStickyCells({
    super.key,
    required this.sticky,
    required this.held,
    required this.scroll,
    required this.height,
    required this.color,
    required this.cells,
  });

  final GridSticky sticky;

  /// The columns drawn over the others, whether or not they stick now.
  final Set<int> held;
  final ScrollController scroll;
  final double height;

  /// What covers the cells that pass under a held one; painted only then.
  final Color color;

  /// One cell per column, as wide as the column.
  final List<Widget> cells;

  @override
  Widget build(BuildContext context) {
    final divider = GridStyle.of(context).divider;
    return SizedBox(
      height: height,
      child: Stack(
        // The row is as high as the grid gives it, so a label of one line stands
        // in the middle of a header of two, held or not.
        fit: StackFit.passthrough,
        clipBehavior: Clip.none,
        children: [
          Row(
            children: [
              for (final (c, cell) in cells.indexed)
                held.contains(c) ? SizedBox(width: sticky.widths[c]) : cell,
            ],
          ),
          for (final c in held)
            ListenableBuilder(
              listenable: scroll,
              builder: (context, child) {
                final offset = scroll.hasClients ? scroll.offset : 0.0;
                final left = sticky.leftOf(c, offset);
                final moved = left - sticky.lefts[c];
                return Positioned(
                  left: left,
                  top: 0,
                  bottom: 0,
                  width: sticky.widths[c],
                  child: DecoratedBox(
                    decoration: BoxDecoration(
                      color: moved.abs() < 0.5 ? null : color,
                    ),
                    child: DecoratedBox(
                      position: DecorationPosition.foreground,
                      decoration: BoxDecoration(
                        border: Border(
                          left: moved < -0.5 ? divider : BorderSide.none,
                          right: moved > 0.5 ? divider : BorderSide.none,
                        ),
                      ),
                      child: child,
                    ),
                  ),
                );
              },
              child: cells[c],
            ),
        ],
      ),
    );
  }
}
