part of 'report_table.dart';

/// The cursor of the table, its keys and the menus they open.
extension _ReportKeys on _ReportTableState {
  bool get _canSort => widget.sortable && widget.onSortChanged != null;

  GridSort? get _sort => _canSort ? widget.sort : null;

  void _setSort(GridSort? sort) => widget.onSortChanged?.call(sort);

  /// «Сортувати за…» (Ctrl+F6): every column ↑ / ↓ and the server order. A
  /// choice sorts by the column, followed by the old keys, as a click on its
  /// header does; with Shift (Shift+Enter, Shift+click) the column becomes the
  /// next key ([GridSort.pick], [GridSort.picked]). The key entries are marked,
  /// with the key's number if there are several.
  Future<void> _sortMenu() async {
    if (!_canSort || columns.isEmpty) return;
    final current = widget.sort;
    final picked = await showAppDialog<((String, bool)?,)>(
      context,
      builder: (context) => Shortcuts(
        // Shift+Enter chooses as Enter does; the choice reads Shift
        shortcuts: const {
          SingleActivator(LogicalKeyboardKey.enter, shift: true):
              ActivateIntent(),
          SingleActivator(LogicalKeyboardKey.numpadEnter, shift: true):
              ActivateIntent(),
        },
        child: DrillMenuDialog<((String, bool)?,)>(
          key: const Key('report-sort-menu'),
          title: 'Сортувати за… (Shift — наступним ключем)',
          size: DialogSize.medium,
          options: [
            DrillMenuOption(
              key: const Key('report-sort-none'),
              value: (null,),
              label: 'Як сформовано (без сортування)',
              selected: current == null,
            ),
            for (final c in columns)
              for (final asc in [true, false])
                DrillMenuOption(
                  key: Key('report-sort-${c.key}-${asc ? 'asc' : 'desc'}'),
                  value: ((c.key, asc),),
                  label: flatColumnLabel(c),
                  subtitle: current?.keyOf(c.key)?.ascending == asc
                      ? switch (current!.rankOf(c.key)) {
                          final rank? => 'Ключ $rank',
                          null => null,
                        }
                      : null,
                  icon: asc ? Icons.arrow_upward : Icons.arrow_downward,
                  selected: current?.keyOf(c.key)?.ascending == asc,
                ),
          ],
        ),
      ),
    );
    if (picked == null || !mounted) return;
    final shift = HardwareKeyboard.instance.isShiftPressed;
    _setSort(switch (picked.$1) {
      null => null,
      (final key, final asc) when shift => GridSort.picked(current, key, asc),
      (final key, final asc) => GridSort.pick(current, key, asc),
    });
    _focus.requestFocus();
  }

  void _select(int row, int col, int rowCount) {
    _update(() {
      _row = rowCount == 0 ? 0 : row.clamp(0, rowCount - 1);
      _col = columns.isEmpty ? 0 : col.clamp(0, columns.length - 1);
    });
    _reveal(_row);
  }

  /// Keeps the visible row [row] in view.
  void _reveal(int row) {
    if (_vScroll.hasClients) {
      final top = _rowTop(row);
      final height = _rowHeight(row);
      final pos = _vScroll.position;
      double? to;
      if (top < pos.pixels) {
        to = top;
      } else if (top + height > pos.pixels + pos.viewportDimension) {
        to = top + height - pos.viewportDimension;
        // Rows of different heights: the list only estimates its end until it
        // has laid them out, the rows know it.
        if (_heights == null) to = math.min(pos.maxScrollExtent, to);
      }
      if (to != null) {
        _vScroll.jumpTo(to);
        if (_heights != null) {
          final target = to;
          WidgetsBinding.instance.addPostFrameCallback((_) {
            if (_vScroll.hasClients && _vScroll.offset != target) {
              _vScroll.jumpTo(
                math.min(target, _vScroll.position.maxScrollExtent),
              );
            }
          });
        }
      }
    }
  }

  /// Where the visible row [i] starts in the list.
  double _rowTop(int i) {
    final heights = _heights;
    if (heights == null) return i * DsGrid.rowHeight;
    var top = 0.0;
    for (var k = 0; k < i && k < heights.length; k++) {
      top += heights[k];
    }
    return top;
  }

  KeyEventResult _onKey(KeyEvent event, List<VisibleRow> rows) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    final key = event.logicalKey;
    // Ctrl+F6, or Alt+F6 when the browser takes Ctrl+F6.
    if (key == LogicalKeyboardKey.f6 &&
        (HardwareKeyboard.instance.isControlPressed ||
            HardwareKeyboard.instance.isAltPressed)) {
      if (!_canSort) return KeyEventResult.ignored;
      unawaited(_sortMenu());
      return KeyEventResult.handled;
    }
    if ((HardwareKeyboard.instance.isControlPressed ||
            HardwareKeyboard.instance.isAltPressed) &&
        (key == LogicalKeyboardKey.pageUp ||
            key == LogicalKeyboardKey.pageDown)) {
      // Ctrl+PgUp / Ctrl+PgDn and Alt+PgUp / Alt+PgDn switch the tabs
      // around the report (TabKeys).
      return KeyEventResult.ignored;
    }
    if (rows.isEmpty) return KeyEventResult.ignored;
    // The copying: Ctrl+C, Ctrl+Shift+C, Ctrl+A, Shift+arrows; a
    // move without Shift drops the range.
    if (_selectionKey(event, rows) case final result?) return result;
    final current = rows[_row.clamp(0, rows.length - 1)];
    if (widget.onCellMenu != null &&
        columns.isNotEmpty &&
        (key == LogicalKeyboardKey.contextMenu ||
            (key == LogicalKeyboardKey.f10 &&
                HardwareKeyboard.instance.isShiftPressed))) {
      _openMenu(current.row, _col.clamp(0, columns.length - 1));
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.arrowDown) {
      _select(_row + 1, _col, rows.length);
    } else if (key == LogicalKeyboardKey.arrowUp) {
      _select(_row - 1, _col, rows.length);
    } else if (key == LogicalKeyboardKey.arrowRight) {
      _select(_row, _col + 1, rows.length);
    } else if (key == LogicalKeyboardKey.arrowLeft) {
      _select(_row, _col - 1, rows.length);
    } else if (key == LogicalKeyboardKey.pageDown) {
      _select(_row + 20, _col, rows.length);
    } else if (key == LogicalKeyboardKey.pageUp) {
      _select(_row - 20, _col, rows.length);
    } else if (key == LogicalKeyboardKey.home) {
      _select(0, _col, rows.length);
    } else if (key == LogicalKeyboardKey.end) {
      _select(rows.length - 1, _col, rows.length);
    } else if (key == LogicalKeyboardKey.enter ||
        key == LogicalKeyboardKey.numpadEnter) {
      // Ctrl+Enter (⌘↵ on a Mac) forms the report.
      if (AppCommands.primaryHeld) return KeyEventResult.ignored;
      final target = columns.isEmpty
          ? null
          : current.row.drill[columns[_col].key];
      if (target == null) return KeyEventResult.ignored;
      widget.onDrill(target);
    } else if (key == LogicalKeyboardKey.asterisk ||
        key == LogicalKeyboardKey.numpadMultiply ||
        event.character == '*') {
      if (!hasExpandableRows(widget.result.rows)) {
        return KeyEventResult.ignored;
      }
      _expandAll(current.path);
    } else if (key == LogicalKeyboardKey.space ||
        key == LogicalKeyboardKey.add ||
        key == LogicalKeyboardKey.numpadAdd ||
        key == LogicalKeyboardKey.minus ||
        key == LogicalKeyboardKey.numpadSubtract) {
      if (!current.row.hasChildren) return KeyEventResult.ignored;
      final isCollapsed = widget.collapsed.contains(current.path);
      final wantCollapse =
          key == LogicalKeyboardKey.minus ||
          key == LogicalKeyboardKey.numpadSubtract;
      final wantExpand =
          key == LogicalKeyboardKey.add || key == LogicalKeyboardKey.numpadAdd;
      if ((wantCollapse && isCollapsed) || (wantExpand && !isCollapsed)) {
        return KeyEventResult.handled;
      }
      widget.onToggle(current.path);
    } else {
      return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  /// `*`: opens every group of the report, like «Розгорнути все» in the bar.
  /// The parent owns [ReportTable.collapsed], so each closed group goes through
  /// [ReportTable.onToggle]; the cursor stays on the row at [path] while the
  /// rows above it open.
  void _expandAll(String path) {
    final closed = widget.collapsed.intersection(
      expandablePaths(widget.result.rows),
    );
    if (closed.isEmpty) return;
    final after = visibleRows(
      widget.result.rows,
      widget.collapsed.difference(closed),
      sort: _sort,
      columns: widget.result.columns,
    );
    final at = after.indexWhere((v) => v.path == path);
    _update(() => _row = at < 0 ? 0 : at);
    for (final p in closed) {
      widget.onToggle(p);
    }
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted) _select(_row, _col, after.length);
    });
  }

  void _openMenu(ReportRow row, int c) {
    final col = columns[c];
    final r = _row;
    widget.onCellMenu?.call((
      row: row,
      column: col,
      drill: row.drill[col.key],
      text: _text(col, row.cells[col.key]),
      copy: _copyActions(r),
    ));
  }
}
