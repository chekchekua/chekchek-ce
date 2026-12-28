part of 'report_table.dart';

/// The rows of the report, their cells and «Разом».
extension _ReportRows on _ReportTableState {
  /// Lays out [cells] (one per column; the first one is frozen when the table
  /// scrolls horizontally) in a row of [height]. The last [keyCells] cells (the
  /// key columns, [_keyCount]) stay at the right edge of the space while the
  /// rest scrolls.
  Widget _frozenRow({
    required BuildContext context,
    required List<Widget> cells,
    required double firstWidth,
    required double height,
    required bool scrolls,
    Color? background,
    int keyCells = 0,
  }) {
    if (!scrolls || cells.isEmpty) {
      return SizedBox(
        height: height,
        child: Row(children: cells),
      );
    }
    final paper = _paper(context);
    final key = _keyCount > 0 && keyCells > 0 && keyCells < cells.length
        ? keyCells
        : 0;
    final divider = GridStyle.of(context).divider;
    return SizedBox(
      height: height,
      child: Stack(
        clipBehavior: Clip.none,
        children: [
          Row(
            children: [
              SizedBox(width: firstWidth),
              ...cells.skip(1).take(cells.length - 1 - key),
              if (key > 0) SizedBox(width: _keyWidth),
            ],
          ),
          if (key > 0)
            ListenableBuilder(
              listenable: _hScroll,
              builder: (context, child) => Positioned(
                left:
                    (_hScroll.hasClients ? _hScroll.offset : 0) +
                    _viewport -
                    _keyWidth,
                top: 0,
                bottom: 0,
                width: _keyWidth,
                child: child!,
              ),
              child: ColoredBox(
                key: const Key('report-key-cells'),
                color: paper,
                child: DecoratedBox(
                  position: DecorationPosition.foreground,
                  decoration: BoxDecoration(border: Border(left: divider)),
                  child: ColoredBox(
                    color: background ?? Colors.transparent,
                    child: Row(
                      children: cells.skip(cells.length - key).toList(),
                    ),
                  ),
                ),
              ),
            ),
          ListenableBuilder(
            listenable: _hScroll,
            builder: (context, child) => Positioned(
              left: _hScroll.hasClients ? _hScroll.offset : 0,
              top: 0,
              bottom: 0,
              width: firstWidth,
              child: child!,
            ),
            child: ColoredBox(
              key: const Key('report-frozen-cell'),
              color: paper,
              child: DecoratedBox(
                // In front of the row's stripe, so every row shows it.
                position: DecorationPosition.foreground,
                decoration: BoxDecoration(
                  border: Border(right: GridStyle.of(context).divider),
                ),
                child: ColoredBox(
                  color: background ?? Colors.transparent,
                  child: cells.first,
                ),
              ),
            ),
          ),
        ],
      ),
    );
  }

  /// The rows under the header, or the hint of a report without data.
  Widget _rowsView(List<VisibleRow> rows, List<double> widths, bool scrolls) {
    final heights = _heights;
    return rows.isEmpty
        ? const EmptyState(
            message: 'Немає даних за вибраними параметрами',
            dense: true,
          )
        : ListView.builder(
            controller: _vScroll,
            itemExtent: heights == null ? DsGrid.rowHeight : null,
            itemExtentBuilder: heights == null
                ? null
                : (i, _) => i < heights.length ? heights[i] : DsGrid.rowHeight,
            itemCount: rows.length,
            itemBuilder: (context, i) =>
                _rowWidget(context, rows, i, widths, scrolls),
          );
  }

  Widget _rowWidget(
    BuildContext context,
    List<VisibleRow> rows,
    int i,
    List<double> widths,
    bool scrolls,
  ) {
    final grid = GridStyle.of(context);
    final v = rows[i];
    final style = v.row.style;
    final bold = style != ReportRowStyle.normal;
    final bg = switch (style) {
      ReportRowStyle.group => grid.groupRowColor,
      ReportRowStyle.total => grid.totalRowColor,
      ReportRowStyle.normal => grid.rowColor(i),
    };
    final level = rowLevel(v);
    return withSemanticsId(
      '$_gridId/$i',
      Container(
        decoration: grid.rowBackground(
          color: bg,
          columns: _rowEdges(v.row, widths, scrolls),
        ),
        child: _frozenRow(
          context: context,
          cells: [
            for (var c = 0; c < columns.length; c++)
              _cell(
                context,
                v,
                i,
                c,
                widths[c],
                bold,
                level,
                rows.length,
                spill: _spill(v.row, c, widths),
              ),
          ],
          firstWidth: widths.isEmpty ? 0 : widths.first,
          height: _rowHeight(i),
          scrolls: scrolls,
          background: bg,
          keyCells: _keyCount,
        ),
      ),
    );
  }

  /// Where the theme paints the vertical rules of [row]: between its columns,
  /// except under a text that spills over the empty cells right of it
  /// ([_spill]) and right of a frozen first column, which has its own line.
  List<double> _rowEdges(ReportRow row, List<double> widths, bool scrolls) {
    final out = <double>[];
    var x = 0.0;
    // The x up to which a spilled text runs.
    var covered = 0.0;
    for (var c = 0; c < widths.length; c++) {
      if (c > 0 && x >= covered && !(scrolls && c == 1)) out.add(x);
      final spill = _spill(row, c, widths);
      if (spill > 0) covered = x + widths[c] + spill;
      x += widths[c];
    }
    return out;
  }

  /// The room a text cell may spill into: the widths of the empty cells to its
  /// right (no value, no drill-down), so that the label of a balance or totals
  /// row («Сальдо на початок», «Обороти за період») is shown whole, as in BAS,
  /// instead of being cut to «Сальдо на поч…». The first (frozen) column never
  /// spills.
  double _spill(ReportRow row, int c, List<double> widths) {
    final col = columns[c];
    if (c == 0 || col.type.isNumeric) return 0;
    final value = row.cells[col.key];
    if (value == null || value.toString().isEmpty) return 0;
    var extra = 0.0;
    for (var k = c + 1; k < columns.length; k++) {
      final next = row.cells[columns[k].key];
      if ((next != null && next.toString().isNotEmpty) ||
          row.drill.containsKey(columns[k].key)) {
        break;
      }
      extra += widths[k];
    }
    return extra;
  }

  /// The cell of column [c] in visible row [r]: the node
  /// `grid:<id>/<r>/<column key>`, which announces the value shown.
  Widget _cell(
    BuildContext context,
    VisibleRow v,
    int r,
    int c,
    double width,
    bool bold,
    int level,
    int rowCount, {
    double spill = 0,
  }) => Semantics(
    identifier: '$_gridId/$r/${columns[c].key}',
    container: true,
    // The cell under the cursor announces it.
    selected: _focus.hasFocus && r == _row && c == _col ? true : null,
    child: _rangeCell(
      v.row,
      r,
      c,
      rowCount,
      _cellBody(context, v, r, c, width, bold, level, rowCount, spill: spill),
    ),
  );

  Widget _cellBody(
    BuildContext context,
    VisibleRow v,
    int r,
    int c,
    double width,
    bool bold,
    int level,
    int rowCount, {
    double spill = 0,
  }) {
    final grid = GridStyle.of(context);
    final scheme = grid.scheme;
    final col = columns[c];
    // Only the main cell of a row is drawn as a link; the cells that lead where
    // it leads click alike, with the hand cursor.
    final marked = v.row.marksDrill(col.key);
    final selected = _focus.hasFocus && r == _row && c == _col;
    final numeric = col.type.isNumeric;
    final value = _text(col, v.row.cells[col.key]);
    final format = v.row.styleOf(col.key);
    final look = format == null ? null : gridLookOf(format);
    final lookStyle = look == null ? null : grid.lookText(look);
    final text = Text(
      value,
      maxLines: _linesOf(c),
      overflow: TextOverflow.ellipsis,
      textAlign: numeric ? TextAlign.right : TextAlign.left,
      style: grid
          .cellText(numeric: numeric, emphasis: bold)
          .merge(lookStyle)
          .copyWith(
            color: marked && lookStyle?.color == null ? scheme.primary : null,
            decoration: marked ? TextDecoration.underline : null,
            decorationColor: scheme.primary.withValues(alpha: 0.4),
          ),
    );
    final lookBg = look == null ? null : grid.lookBackground(look);
    Widget content = text;
    if (spill > 0) {
      // The text is laid out wider than the cell and painted over the empty
      // cells to the right (they paint nothing but a selection border).
      content = OverflowBox(
        alignment: Alignment.centerLeft,
        minWidth: 0,
        maxWidth: math.max(0, width - 2 * DsGrid.cellPaddingX) + spill,
        child: text,
      );
    }
    if (c == 0 && _tree) {
      content = _treeCell(v, level, text);
    }
    // The tooltip sits inside the cell's tap handler, not around it: tooltips
    // are for the mouse (the table's `TooltipVisibility`), and showing or
    // hiding a `Tooltip` changes the tree below it. The first press after a
    // switch of the mode (a slow click after a finger, a long touch after the
    // mouse) changes the mode at the hand-over (300 ms), so a gesture under the
    // tooltip would be rebuilt there and lose its press. The finger's long
    // press is handled by [_rangeCell], above. A tooltip shows the full value
    // of a cut cell, and nothing else: a cell that opens something signals it
    // with the hand cursor (and its menu: «Розшифрувати», «Відкрити документ»),
    // not with a tooltip on every number the mouse rests on (as little as
    // possible under the mouse). The room for the text is the cell less its
    // padding (and, in the first column of a tree, its indent and its toggle),
    // plus what it may spill into.
    final room = _textRoom(v, c, width, spill);
    final tooltip = numeric || !_cut(context, text, room) ? null : value;
    Widget body = Container(
      width: width,
      height: _rowHeight(r),
      padding: DsGrid.cellPadding,
      alignment: numeric ? Alignment.centerRight : Alignment.centerLeft,
      decoration: selected
          ? BoxDecoration(
              color: grid.selectionColor(focused: true),
              border: grid.cellBorder(cursor: true),
            )
          : (lookBg == null ? null : BoxDecoration(color: lookBg)),
      child: content,
    );
    if (tooltip != null) {
      body = Tooltip(
        message: tooltip,
        excludeFromSemantics: true,
        // On hover only: a finger held on the cell is its menu, even the first
        // one after the mouse, before the tooltips go (as the rows of a list).
        triggerMode: TooltipTriggerMode.manual,
        child: body,
      );
    }
    return _cellPress(v, r, c, rowCount, body);
  }

  /// The first cell of a row of a tree: its indent, its toggle and [text].
  Widget _treeCell(VisibleRow v, int level, Widget text) {
    final collapsed = widget.collapsed.contains(v.path);
    return Row(
      children: [
        SizedBox(width: level * DsGrid.treeIndent),
        if (v.row.hasChildren)
          InkWell(
            key: Key('toggle-${v.path}'),
            // Like a header: the tap gives the table focus and the button
            // gets no separate focus; the keyboard folds by ← →.
            canRequestFocus: false,
            onTap: () {
              _focus.requestFocus();
              widget.onToggle(v.path);
            },
            child: Icon(
              collapsed
                  ? Icons.add_box_outlined
                  : Icons.indeterminate_check_box_outlined,
              size: DsGrid.treeToggleSize,
            ),
          )
        else
          const SizedBox(width: DsGrid.treeToggleSize),
        const SizedBox(width: DsSpace.xs),
        Expanded(child: text),
      ],
    );
  }

  /// [body] of the cell that a click selects (and opens what it leads to) and
  /// the right button opens the menu of.
  Widget _cellPress(VisibleRow v, int r, int c, int rowCount, Widget body) {
    final col = columns[c];
    final drill = v.row.drill[col.key];
    final cell = GestureDetector(
      key: Key('cell-${v.path}-${col.key}'),
      behavior: HitTestBehavior.opaque,
      onTap: () {
        if (_takeShiftPress()) return; // Shift+click: the range
        _focus.requestFocus();
        _select(r, c, rowCount);
        if (drill != null) widget.onDrill(drill);
      },
      // At the press of the right button; a Ctrl+click of a Mac opens it and
      // does not drill.
      child: MenuClick(
        behavior: HitTestBehavior.opaque,
        onMenu: widget.onCellMenu == null
            ? null
            : (_) {
                _focus.requestFocus();
                _select(r, c, rowCount);
                _openMenu(v.row, c);
              },
        child: body,
      ),
    );
    if (drill == null) return cell;
    return MouseRegion(cursor: SystemMouseCursors.click, child: cell);
  }

  Widget _totals(BuildContext context, List<double> widths, bool scrolls) {
    final grid = GridStyle.of(context);
    // `grid:<id>/totals`, its cells `grid:<id>/totals/<column key>`.
    return withSemanticsId(
      '$_gridId/totals',
      GridFooter.cells(
        key: const Key('report-totals'),
        child: _frozenRow(
          context: context,
          firstWidth: widths.isEmpty ? 0 : widths.first,
          height: DsGrid.footerHeight,
          scrolls: scrolls,
          background: grid.headerColor,
          keyCells: _keyCount,
          cells: [
            for (var i = 0; i < columns.length; i++)
              withSemanticsId(
                '$_gridId/totals/${columns[i].key}',
                Container(
                  width: widths[i],
                  alignment: columns[i].type.isNumeric
                      ? Alignment.centerRight
                      : Alignment.centerLeft,
                  padding: DsGrid.cellPadding,
                  // The theme's vertical rule, as in the rows.
                  foregroundDecoration: grid.cellForeground(
                    rule: i > 0 && !(scrolls && i == 1),
                  ),
                  child: Text(
                    i == 0 && widget.result.totals[columns[i].key] == null
                        ? 'Разом'
                        : _text(
                            columns[i],
                            widget.result.totals[columns[i].key],
                          ),
                    maxLines: 1,
                    overflow: TextOverflow.ellipsis,
                    textAlign: columns[i].type.isNumeric
                        ? TextAlign.right
                        : TextAlign.left,
                  ),
                ),
              ),
          ],
        ),
      ),
    );
  }
}

/// Whether [text] laid out [width] wide is cut (more lines than it may
/// have).
bool _cut(BuildContext context, Text text, double width) {
  final value = text.data ?? '';
  if (value.isEmpty || width <= 0) return false;
  final painter = TextPainter(
    text: TextSpan(
      text: value,
      style: DefaultTextStyle.of(context).style.merge(text.style),
    ),
    maxLines: text.maxLines,
    textDirection: Directionality.of(context),
    textScaler: MediaQuery.textScalerOf(context),
  )..layout(maxWidth: width);
  final cut = painter.didExceedMaxLines;
  painter.dispose();
  return cut;
}
