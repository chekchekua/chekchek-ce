part of 'table_section_grid.dart';

/// The chosen range of cells and what is copied from it.
extension _GridCopying on TableSectionGridState {
  /// Tells the range selection which rows are drawn now; over different rows
  /// (one moved, added or deleted, the table filled anew) it is dropped
  /// ([TableSelectionModel.draw]). A row is the same while it keeps its
  /// position and its non-numeric values: the server recalculates its numbers
  /// after every edit, and that must not take the range away from the user.
  void _drawRange() {
    final rows = this.rows;
    final ids = _ids;
    final words = [
      for (final f in fields)
        if (!f.kind.isNumeric) f.name,
    ];
    _range.draw(
      rowCount: rows.length,
      columns: [for (final f in fields) f.name],
      rowAt: (r) => (ids[r], rows[r]),
      same: (a, b) => switch ((a, b)) {
        ((final int i, final DocRow x), (final int j, final DocRow y)) =>
          i == j &&
              (identical(x, y) || words.every((w) => '${x[w]}' == '${y[w]}')),
        _ => false,
      },
    );
  }

  TablePos get _cursor => (row: _row, col: _col);

  /// The text of the cell of row [r], column [c] for a spreadsheet: as the
  /// table shows it, with numbers without thousands separators, and a check box
  /// as «Так» or nothing.
  String _copyText(int r, int c) {
    if (r < 0 || r >= rows.length || c < 0 || c >= fields.length) return '';
    final row = rows[r];
    final f = _fieldAt(r, c);
    if (!_visibleInRow(fields[c], r, row)) return '';
    if (f.kind == FieldKind.bool_) return row[f.name] == true ? 'Так' : '';
    return copyCellText(
      displayFieldValue(f, row),
      kind: f.kind.isNumeric ? CopyKind.number : CopyKind.text,
    );
  }

  /// Every column of a row.
  List<int> get _allColumns => [for (var c = 0; c < fields.length; c++) c];

  Future<void> _copy(
    List<int> rows,
    List<int> columns, {
    bool headers = false,
    bool wholeRows = false,
  }) => copyTableText(
    context,
    tableTsv(
      rows: rows,
      columns: columns,
      cell: _copyText,
      // Uses the column name without the « *» of a required column, which is a
      // mark of the form, not part of the data header.
      header: headers ? (c) => fields[c].label : null,
    ),
    rows: rows.length,
    columns: columns.length,
    wholeRows: wholeRows,
  );

  /// Handles Ctrl+C, Ctrl+Shift+C, Ctrl+A and Shift+arrows in the grid (when no
  /// edit is under way); a move without Shift drops the range. Returns `null`
  /// if the key passes on.
  KeyEventResult? _selectionKey(FocusNode node, KeyEvent event) {
    final command = TableKeys.commandOf(event, context: context);
    if (command != null && node.hasPrimaryFocus) {
      if (rows.isEmpty) return KeyEventResult.ignored;
      switch (command) {
        case TableKeyCommand.copy:
          unawaited(copySelection());
        case TableKeyCommand.copyWithHeaders:
          unawaited(copySelection(headers: true));
        case TableKeyCommand.selectAll:
          if (!_cards) _update(() => _range.all(rows.length));
      }
      return KeyEventResult.handled;
    }
    if (TableKeys.isExtend(event) && !_cards && rows.isNotEmpty) {
      final at = _range.value?.extent ?? _cursor;
      final last = rows.length - 1;
      final page = _vScroll.hasClients
          ? math.max(
              1,
              (_vScroll.position.viewportDimension / DsGrid.rowHeight).floor() -
                  1,
            )
          : 10;
      final to = switch (event.logicalKey) {
        LogicalKeyboardKey.arrowDown => (row: at.row + 1, col: at.col),
        LogicalKeyboardKey.arrowUp => (row: at.row - 1, col: at.col),
        LogicalKeyboardKey.arrowLeft => (row: at.row, col: at.col - 1),
        LogicalKeyboardKey.arrowRight => (row: at.row, col: at.col + 1),
        LogicalKeyboardKey.home => (row: at.row, col: 0),
        LogicalKeyboardKey.end => (row: at.row, col: fields.length - 1),
        LogicalKeyboardKey.pageDown => (row: at.row + page, col: at.col),
        _ => (row: at.row - page, col: at.col),
      };
      final cell = (
        row: to.row.clamp(0, last),
        col: to.col.clamp(0, math.max<int>(0, fields.length - 1)),
      );
      _update(() => _range.extend(_cursor, cell));
      _ensureVisible(cell.row);
      _ensureColumnVisible(cell.col);
      return KeyEventResult.handled;
    }
    if (TableKeys.isMove(event) && _range.clear()) _update(() {});
    return null;
  }

  /// Handles a mouse press on the cell of row [r], column [c]. With Shift, it
  /// extends the range to the cell (the cursor stays) and returns `true`: the
  /// press is done. Without Shift, the old range is dropped, a drag may start
  /// here, and it returns `false`: the press goes on ([_pressCell]).
  bool _rangePress(PointerDownEvent event, int r, int c) {
    if (!TableKeys.isMousePress(event) || _cards) return false;
    if (TableKeys.shift && !_editing && rows.isNotEmpty) {
      _update(() => _range.extend(_cursor, (row: r, col: c)));
      _gridFocus.requestFocus();
      return true;
    }
    final had = _range.hasRange;
    _range.startDrag((row: r, col: c));
    if (had) _update(() {});
    return false;
  }

  /// The cell [child] of row [r], column [c] with the range fill, mouse drag
  /// over it and the copy menu on the right button and on a finger long press
  /// (the edited cell keeps its long press, by which the text field selects a
  /// word; a held mouse button is still a click, [FingerLongPress]).
  // The cell must have no «tap» in the semantics tree: any tap gesture gives
  // its node one, and with semantics on, the web turns a click on such a node
  // into that action and drops the press. A click on a cell would then select
  // nothing for the driver or a screen reader
  // (`test/architecture/semantics_tap_test.dart`). The menu opens on the right
  // button press; the edited cell leaves it to its text field (Вирізати /
  // Копіювати / Вставити).
  Widget _rangeCell(int r, int c, bool active, Widget child) => MenuClick(
    onMenu: _editing && _isCurrent(r) && c == _col
        ? null
        : (at) => _copyMenu(r, c, at),
    child: FingerLongPress(
      onLongPressStart: _editing && _isCurrent(r) && c == _col
          ? null
          : (d) => _copyMenu(r, c, d.globalPosition),
      child: TableRangeMark(
        selected: !_cards && _range.contains(r, c, fields.length),
        focused: active,
        onDragOver: () {
          if (_range.dragTo((row: r, col: c))) _update(() {});
        },
        child: child,
      ),
    ),
  );

  /// A mouse press on «№» of row [r] selects the whole row; with Shift, the
  /// rows from the anchor of the range to it. Without Shift the row becomes
  /// current, as a finger tap makes it ([_touchRowNumber]).
  Widget _rowNumberPress(int r, Widget child) => Listener(
    behavior: HitTestBehavior.translucent,
    onPointerDown: (event) {
      if (!TableKeys.isMousePress(event) || r >= rows.length) return;
      final shift = TableKeys.shift;
      if (_editing) _commitEdit(refocus: false);
      _update(() => _range.rows(r, extend: shift, cursorRow: _row));
      if (!shift) _select(r, _col);
      takeKeyboard(_gridFocus);
    },
    child: child,
  );

  /// Shows the copy menu on the cell of row [r], column [c] (right button or
  /// finger long press): «Копіювати в буфер», «Копіювати з заголовками»,
  /// «Копіювати рядок», «Копіювати таблицю». A cell outside the range becomes
  /// current first.
  void _copyMenu(int r, int c, Offset position) {
    if (r >= rows.length) return;
    if (!_range.contains(r, c, fields.length)) {
      if (_editing) _commitEdit(refocus: false);
      _range.clear();
      _select(r, c);
    }
    _gridFocus.requestFocus();
    _showCopyMenu(
      position,
      TableCopyActions(
        copy: () => unawaited(copySelection()),
        copyWithHeaders: () => unawaited(copySelection(headers: true)),
        copyRow: () => unawaited(copyRowCells(r)),
        copyTable: () => unawaited(copyTable()),
      ),
    );
  }

  /// Shows the same menu on the card of row [r] (a finger long press on a card
  /// or on the header of the expanded one). A card has no range and no cell
  /// under a cursor, so the first two entries copy the row too. The cards stay
  /// as they are: no card expands or folds under the finger.
  void _cardCopyMenu(int r, Offset position) {
    if (r >= rows.length) return;
    _showCopyMenu(
      position,
      TableCopyActions(
        copy: () => unawaited(copyRowCells(r)),
        copyWithHeaders: () => unawaited(copyRowCells(r, headers: true)),
        copyRow: () => unawaited(copyRowCells(r)),
        copyTable: () => unawaited(copyTable()),
      ),
    );
  }

  void _showCopyMenu(Offset position, TableCopyActions actions) => unawaited(
    showEntryMenu(
      context,
      position: position,
      entries: tableCopyEntries(context, actions),
    ),
  );
}
