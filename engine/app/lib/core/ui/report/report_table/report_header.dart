part of 'report_table.dart';

/// The header: the labels, their groups and the frozen first column.
extension _ReportHeader on _ReportTableState {
  /// The label of column [c]; [rule] draws the theme's vertical rule along its
  /// left edge (`GridStyle.cellForeground`).
  Widget _labelCell(
    ReportColumn c,
    double width,
    double height, {
    bool rule = true,
  }) {
    final sort = _sort;
    final active = sort?.keyOf(c.key);
    final numeric = c.type.isNumeric;
    // A label spanning both tiers of a grouped header has room for three
    // lines («Обороти за кредитом разом» in «Головна книга»).
    final maxLines = height > _labelHeight ? 3 : _labelLines;
    final align = numeric ? TextAlign.right : TextAlign.left;
    final style = GridStyle.of(context).headerText(sorted: active != null);
    Widget content = active == null
        ? Text(
            c.label,
            maxLines: maxLines,
            overflow: TextOverflow.ellipsis,
            textAlign: align,
            style: style,
          )
        : _SortedLabel(
            label: c.label,
            ascending: active.ascending,
            rank: sort!.rankOf(c.key),
            arrowKey: Key('report-sort-arrow-${c.key}'),
            numeric: numeric,
            maxLines: maxLines,
            style: style,
          );
    content = Container(
      width: width,
      height: height,
      padding: DsGrid.headerPadding,
      alignment: numeric ? Alignment.centerRight : Alignment.centerLeft,
      foregroundDecoration: GridStyle.of(context).cellForeground(rule: rule),
      child: content,
    );
    // The column's hint (its full name, the norm) and how it sorts, but not the
    // label itself: a tooltip never repeats what is visible.
    final tip = [
      ?c.hint,
      if (_canSort)
        'Сортувати за «${c.label}» (клацання — ↑/↓'
            '${AppCommands.byInput(context, keys: ', Shift+клацання — наступним ключем, Ctrl+F6 — меню', touch: '')})',
    ].join('\n');
    // The table's tooltips are for the mouse: in the semantics tree a header
    // announces its name and a cell its value, so a script reads «281», not
    // «Розшифрувати\n281», at the cell's address.
    if (tip.isNotEmpty) {
      content = Tooltip(
        message: tip,
        excludeFromSemantics: true,
        child: content,
      );
    }
    // `grid:<id>/header/<column key>`: what the column is called
    return withSemanticsId(
      '$_gridId/header/${c.key}',
      _canSort
          ? InkWell(
              key: Key('report-header-${c.key}'),
              // Behaves like every table header: the hand cursor and no fill
              // under the mouse (DsHover).
              overlayColor: DsHover.none,
              // The keyboard stays in the table after a click, so Ctrl+A and
              // Ctrl+C keep working. With semantics on, a browser delivers a
              // click as the node's «tap» and drops its pointer events, so
              // `tableHeaderKeyboard` never hears it and the tap itself gives
              // the table focus. The header also has no separate focus for the
              // browser to put there (the keyboard sorts with Ctrl+F6).
              canRequestFocus: false,
              // Shift+click: the next key (GridSort has the rules)
              onTap: () {
                _focus.requestFocus();
                _setSort(
                  HardwareKeyboard.instance.isShiftPressed
                      ? GridSort.cycleAdded(widget.sort, c.key)
                      : GridSort.cycle(widget.sort, c.key),
                );
              },
              child: content,
            )
          : KeyedSubtree(key: Key('report-header-${c.key}'), child: content),
    );
  }

  /// The name of a group of columns over their labels.
  Widget _groupCell(ColumnSpan span, List<double> widths) {
    final grid = GridStyle.of(context);
    final divider = grid.divider;
    final w = [
      for (var i = span.start; i < span.start + span.count; i++) widths[i],
    ];
    return Container(
      key: Key('report-group-${span.start}'),
      decoration: BoxDecoration(
        border: Border(left: divider, right: divider),
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        children: [
          Container(
            width: w.fold<double>(0, (a, b) => a + b) - 2,
            height: _ReportTableState._groupHeight,
            padding: DsGrid.cellPadding,
            alignment: Alignment.center,
            decoration: BoxDecoration(border: Border(bottom: divider)),
            // The whole name of the group only when it is cut.
            child: OverflowText(span.group!, style: grid.headerText()),
          ),
          Row(
            mainAxisSize: MainAxisSize.min,
            children: [
              for (var k = 0; k < span.count; k++)
                _labelCell(
                  columns[span.start + k],
                  // The borders of the group take 2 px.
                  w[k] - (k == 0 ? 1 : 0) - (k == span.count - 1 ? 1 : 0),
                  _labelHeight,
                  rule: k > 0,
                ),
            ],
          ),
        ],
      ),
    );
  }

  Widget _header(
    BuildContext context,
    List<double> widths,
    List<ColumnSpan> spans,
    bool scrolls,
  ) {
    final grid = GridStyle.of(context);
    final divider = grid.divider;
    final twoTier = spans.isNotEmpty;
    final height = twoTier
        ? _labelHeight + _ReportTableState._groupHeight
        : _labelHeight;
    // A frozen first column needs a separate cell; a group that starts at the
    // first column scrolls with the rest.
    final freeze = scrolls && (!twoTier || spans.first.group == null);
    // The theme's vertical rule at a label's left edge: not at the first
    // column, not right of a frozen one or of a group (they have their own line
    // there), and not at the first label of a group.
    bool ruled(int column, {bool afterGroup = false}) =>
        column > 0 && !(freeze && column == 1) && !afterGroup;
    final cells = <Widget>[];
    if (!twoTier) {
      for (var i = 0; i < columns.length; i++) {
        cells.add(_labelCell(columns[i], widths[i], height, rule: ruled(i)));
      }
    } else {
      for (var s = 0; s < spans.length; s++) {
        final span = spans[s];
        if (span.group == null) {
          cells.add(
            _labelCell(
              columns[span.start],
              widths[span.start],
              height,
              rule: ruled(
                span.start,
                afterGroup: s > 0 && spans[s - 1].group != null,
              ),
            ),
          );
          continue;
        }
        cells.add(_groupCell(span, widths));
      }
    }
    // The line under the header is painted over its last pixel, as in the
    // other grids: the header is exactly as high as its tiers.
    return Container(
      color: grid.headerColor,
      foregroundDecoration: BoxDecoration(border: Border(bottom: divider)),
      child: _frozenRow(
        context: context,
        cells: cells,
        firstWidth: widths.isEmpty ? 0 : widths.first,
        height: height,
        scrolls: freeze,
        background: grid.headerColor,
        // The key columns are one cell of the header: the last group, or the
        // last label.
        keyCells: twoTier ? 1 : _keyCount,
      ),
    );
  }
}
