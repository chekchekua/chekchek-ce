part of 'report_table.dart';

/// The chosen range of cells and what is copied from it.
extension _ReportCopying on _ReportTableState {
  bool _takeShiftPress() {
    final was = _shiftPress;
    _shiftPress = false;
    return was;
  }

  TablePos get _cursor => (row: _row, col: _col);

  /// Ctrl+C (Ctrl+Shift+C sets [headers]): copies the range, or the cell under
  /// the cursor, as TSV; with every row selected (Ctrl+A), the «Разом» line is
  /// included too.
  Future<void> _copySelection({bool headers = false}) async {
    final range = _range.rangeOr(_cursor, _visible.length, columns.length);
    if (range == null) return;
    final whole =
        range.rowCount == _visible.length &&
        range.columnCount == columns.length;
    await copyReportRows(
      context,
      widget.result,
      _visible,
      rows: range.rows,
      columns: range.columns,
      headers: headers,
      totals: whole,
      wholeRows: range.columnCount == columns.length,
    );
  }

  /// The copy entries of the cell menu for visible row [r].
  TableCopyActions _copyActions(int r) => TableCopyActions(
    copy: () => unawaited(_copySelection()),
    copyWithHeaders: () => unawaited(_copySelection(headers: true)),
    copyRow: () => unawaited(
      copyReportRows(
        context,
        widget.result,
        _visible,
        rows: [r],
        columns: [for (var c = 0; c < columns.length; c++) c],
        wholeRows: true,
      ),
    ),
    copyTable: () =>
        unawaited(copyReportTable(context, widget.result, _visible)),
  );

  /// Handles the table's Ctrl+C, Ctrl+Shift+C, Ctrl+A and Shift+arrows; a move
  /// without Shift drops the range. `null` lets the key pass on.
  KeyEventResult? _selectionKey(KeyEvent event, List<VisibleRow> rows) {
    final command = TableKeys.commandOf(event, context: context);
    if (command != null && _focus.hasPrimaryFocus) {
      switch (command) {
        case TableKeyCommand.copy:
          unawaited(_copySelection());
        case TableKeyCommand.copyWithHeaders:
          unawaited(_copySelection(headers: true));
        case TableKeyCommand.selectAll:
          _update(() => _range.all(rows.length));
      }
      return KeyEventResult.handled;
    }
    if (TableKeys.isExtend(event) && columns.isNotEmpty) {
      final at = _range.value?.extent ?? _cursor;
      final last = rows.length - 1;
      final to = switch (event.logicalKey) {
        LogicalKeyboardKey.arrowDown => (row: at.row + 1, col: at.col),
        LogicalKeyboardKey.arrowUp => (row: at.row - 1, col: at.col),
        LogicalKeyboardKey.arrowLeft => (row: at.row, col: at.col - 1),
        LogicalKeyboardKey.arrowRight => (row: at.row, col: at.col + 1),
        LogicalKeyboardKey.home => (row: 0, col: at.col),
        LogicalKeyboardKey.end => (row: last, col: at.col),
        LogicalKeyboardKey.pageDown => (row: at.row + 20, col: at.col),
        _ => (row: at.row - 20, col: at.col),
      };
      final cell = (
        row: to.row.clamp(0, last),
        col: to.col.clamp(0, columns.length - 1),
      );
      _update(() => _range.extend(_cursor, cell));
      _reveal(cell.row);
      return KeyEventResult.handled;
    }
    if (TableKeys.isMove(event) && _range.clear()) _update(() {});
    return null;
  }

  /// Wraps the cell [child] of visible row [r] ([row]), column [c], with the
  /// range fill; the mouse press that starts a drag (the cell becomes current
  /// immediately) or, with Shift, extends the range to it; the drag over it;
  /// the copy menu on the right button unless the page has its own menu; and
  /// the cell menu on a long press of a finger (the page's or the copy menu).
  ///
  /// The long press is handled here, above the cell's tooltip: the tooltips are
  /// for the mouse (the table's `TooltipVisibility`), and showing or hiding a
  /// `Tooltip` changes the tree under it. The first long touch after the mouse
  /// switches the layout to touch mode at the hand-over (300 ms), before the
  /// long press (500 ms), so a recognizer under the tooltip would be rebuilt
  /// there and lose the finger.
  Widget _rangeCell(ReportRow row, int r, int c, int rowCount, Widget child) {
    Widget cell = Listener(
      behavior: HitTestBehavior.translucent,
      onPointerDown: (event) {
        if (!TableKeys.isMousePress(event)) return;
        _focus.requestFocus();
        if (TableKeys.shift) {
          _shiftPress = true;
          _update(() => _range.extend(_cursor, (row: r, col: c)));
          return;
        }
        _shiftPress = false;
        _range.startDrag((row: r, col: c));
        _select(r, c, rowCount);
      },
      onPointerUp: (_) => _range.endDrag(),
      onPointerCancel: (_) => _range.endDrag(),
      child: TableRangeMark(
        selected: _range.contains(r, c, columns.length),
        focused: _focus.hasFocus,
        onDragOver: () {
          if (_range.dragTo((row: r, col: c))) _update(() {});
        },
        child: child,
      ),
    );
    if (widget.onCellMenu == null) {
      void menu(Offset position) {
        _focus.requestFocus();
        if (!_range.contains(r, c, columns.length)) {
          _range.clear();
          _select(r, c, rowCount);
        }
        unawaited(
          showEntryMenu(
            context,
            position: position,
            entries: tableCopyEntries(context, _copyActions(r)),
          ),
        );
      }

      // The tap comes from the cell below; this menu adds no separate «tap» to
      // the semantics tree.
      cell = MenuClick(
        onMenu: menu,
        // A finger opens the same menu by a long press, including the first one
        // after mouse use; a long-held mouse still drills down like a click.
        child: FingerLongPress(
          onLongPressStart: (d) => menu(d.globalPosition),
          child: cell,
        ),
      );
      return cell;
    }
    // A finger opens the page's menu by a long press, as the right button does;
    // a long-held mouse still drills down like a click.
    return FingerLongPress(
      onLongPressStart: (_) {
        _focus.requestFocus();
        _select(r, c, rowCount);
        _openMenu(row, c);
      },
      child: cell,
    );
  }
}
