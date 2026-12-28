part of 'table_section_grid.dart';

/// The rows as a table: the widths of the columns, the header, the cells.
extension _GridTable on TableSectionGridState {
  /// The width the layout gives the column of [f] ([roleOfField]). A value
  /// column (an amount, a quantity, a date, an account) fits its widest value
  /// in the rows (or [columnSampleOf] its kind) and its label in two lines, and
  /// is never cut off with «…». Text columns (an item, a counterparty, a
  /// comment) share the rest, with references getting the most.
  ({double? width, int flex, double minWidth}) _colSpec(int c) {
    final f = fields[c];
    // The label whole in two lines, however long.
    final label = _labelWidths[columnLabel(c)] ??= GridStyle.labelWidth(
      context,
      columnLabel(c),
    );
    final role = _roleOf(c);
    // Text that turns out short in every row (the code «14.1» of a line of a
    // return) gets exactly its own width, not a share of the rest; the same
    // goes for the first column, unless the user types there.
    if (!role.measured &&
        f.kind != FieldKind.ref &&
        rows.isNotEmpty &&
        (role != ColumnRole.name || widget.readOnly || f.readOnly)) {
      final short = GridStyle.cellWidth(context, _shownTexts(c));
      if (short > 0 && short <= DsGrid.textColumnMinWidth) {
        final w = math.max(math.max(short, label), _measured[c] ?? 0);
        _measured[c] = w;
        return _words
            ? (width: w, flex: 0, minWidth: w)
            : (width: null, flex: 1, minWidth: w);
      }
    }
    if (role == ColumnRole.name) {
      // The words a row is known by (the individual, the item) stay whole up to
      // the readable width of a name; the other text columns give way first.
      final values = GridStyle.cellWidth(context, _shownTexts(c));
      final readable = _labelWidths['\u0000${DsGrid.readableName}'] ??=
          GridStyle.cellWidth(context, [DsGrid.readableName]);
      final w = math.max(math.min(values, readable), _measured[c] ?? 0);
      _measured[c] = w;
      return (width: null, flex: 3, minWidth: math.max(w, label));
    }
    if (!role.measured) {
      return (
        width: null,
        flex: f.kind == FieldKind.ref
            ? 3
            : _isRepeated(c)
            ? 1
            : 2,
        // Empty in every row, it takes no more than its label.
        minWidth: _isEmptyColumn(c)
            ? label
            : math.max(DsGrid.textColumnMinWidth, label),
      );
    }
    var values = GridStyle.cellWidth(context, [
      ?columnSampleOf(f),
      ..._shownTexts(c),
    ], numeric: f.kind.isNumeric);
    // The editor of a date, a month or a code shares its cell with the picker
    // button ([_cellButton]), so the typed value stays whole beside it (in a
    // column only as wide as the date, «01.11.2026» would show as «1.11.2026»).
    if (!widget.readOnly && !f.readOnly && _cellButton(f) != null) {
      values += DsGridCellButton.width;
    }
    // A measured width only grows while the table lives, so typing a shorter
    // value does not move the columns ([DenseTable] does the same).
    final w = math.max(math.max(values, label), _measured[c] ?? 0);
    _measured[c] = w;
    // In a table with value columns only, they share the remaining space,
    // leaving no empty strip on the right (a waybill's routes at 1920×1080).
    return _words
        ? (width: w, flex: 0, minWidth: w)
        : (width: null, flex: 1, minWidth: w);
  }

  /// The table has a column of words to take the room left.
  bool get _words => fields.any((f) => !roleOfField(f).measured);

  /// The role of column [c] ([roleOfField]). The words that title the card of a
  /// row ([cardSpec]: the first required reference, such as the individual or
  /// the item) are the words the row is known by, [ColumnRole.name]. The
  /// property is shared with the card, so a table and its cards name a row
  /// alike. When these words only repeat a reference of the row
  /// ([_isRepeated]), the reference names the row instead.
  ColumnRole _roleOf(int c) {
    final role = roleOfField(fields[c]);
    if (!role.words) return role;
    final title = cardSpec.title.where((t) => t < fields.length);
    return title.contains(c)
        ? (_isRepeated(c) ? role : ColumnRole.name)
        : title.any((t) => _repeats(c, t))
        ? ColumnRole.name
        : role;
  }

  /// Whether the column [c] of typed words says in every row what a reference
  /// in the row says («Опис товару» of a tax invoice, filled from the item
  /// name). It adds nothing to read, so it takes the smallest share of the
  /// width and leaves the rest to the name.
  bool _isRepeated(int c) =>
      fields[c].kind != FieldKind.ref &&
      [for (var r = 0; r < fields.length; r++) r].any((r) => _repeats(r, c));

  /// Whether the reference [ref] shows in every row the same as the words of
  /// column [c].
  bool _repeats(int ref, int c) {
    if (ref == c ||
        fields[ref].kind != FieldKind.ref ||
        fields[c].kind == FieldKind.ref) {
      return false;
    }
    var repeats = false;
    for (final r in rows) {
      final text = displayFieldValue(fields[c], r);
      if (text.isEmpty) continue;
      if (text != displayFieldValue(fields[ref], r)) return false;
      repeats = true;
    }
    return repeats;
  }

  /// The smallest width that the measured column [c], empty in every row, may
  /// shrink to when giving up room: its label in two lines ([giveEmptyRoom]).
  /// `null` if a row has a value (a typed number keeps the column as wide as
  /// its sample again).
  double? _emptyFloor(int c) {
    final f = fields[c];
    if (!roleOfField(f).measured || !_isEmptyColumn(c)) return null;
    return _labelWidths[columnLabel(c)] ??= GridStyle.labelWidth(
      context,
      columnLabel(c),
    );
  }

  /// Whether column [c] is empty in every row. The column under an open editor
  /// is not: it keeps its width while a value is typed into it, not its label's.
  bool _isEmptyColumn(int c) =>
      !(_editing && c == _col) && _shownTexts(c).every((text) => text.isEmpty);

  /// The texts column [c] shows, by row. A value kept in a row that the field
  /// does not apply to is not drawn ([_cellValue]), so it takes no width from
  /// the texts beside it («Стаття витрат» of a debt written off against the
  /// reserve).
  List<String> _shownTexts(int c) {
    final f = fields[c]; // clears [_texts] when the rows or their states change
    return _texts[f.name] ??= [
      for (final (r, row) in rows.indexed)
        _visibleInRow(f, r, row) ? displayFieldValue(f, row) : '',
    ];
  }

  /// The width at which the column of words [c] shows its label in two lines and
  /// its widest value whole;
  /// `null` for a measured column. Grows only, as a measured width.
  double? _need(int c) {
    if (_roleOf(c).measured) return null;
    var w = GridStyle.cellWidth(context, _shownTexts(c));
    w = math.max(
      w,
      _labelWidths[columnLabel(c)] ??= GridStyle.labelWidth(
        context,
        columnLabel(c),
      ),
    );
    if (_editing && c == _col) w = math.max(w, DsGrid.textColumnMinWidth);
    return _needs[c] = math.max(w, _needs[c] ?? 0);
  }

  void _keepMeasures() {
    final scope = (
      Object.hashAll([for (final f in fields) f.name]),
      MediaQuery.textScalerOf(context),
    );
    if (_measuredFor == scope) return;
    _measuredFor = scope;
    _measured.clear();
    _needs.clear();
    _labelWidths.clear();
    _oneLineWidths.clear();
  }

  /// The widths of the columns in [maxWidth], beside «№» ([numWidth]) and the
  /// place of the layout switch ([gutter]).
  List<double> _columnWidths(double maxWidth, double numWidth, double gutter) {
    _keepMeasures();
    final place = math.max(0.0, maxWidth - numWidth);
    final needs = [for (var c = 0; c < fields.length; c++) _need(c)];
    return layoutColumnsWithGutter(
      widenToLabels(
        withinNeeds(
          giveEmptyRoom(
            [for (var c = 0; c < fields.length; c++) _colSpec(c)],
            [for (var c = 0; c < fields.length; c++) _emptyFloor(c)],
            math.max(0.0, place - gutter),
          ),
          needs,
        ),
        [
          for (var c = 0; c < fields.length; c++)
            _oneLineWidths[columnLabel(c)] ??= GridStyle.labelWidth(
              context,
              columnLabel(c),
              oneLine: true,
            ),
        ],
        math.max(0.0, place - gutter),
        needs: needs,
      ),
      place,
      gutter,
      needs: needs,
    );
  }

  /// Keeps what the last layout gave: the height of the header, the widths and
  /// the places of the columns.
  void _noteLayout(List<double> widths, double numWidth, double view) {
    final header = GridStyle.headerHeightOf(
      context,
      GridStyle.headerLines(context, [
        for (var c = 0; c < fields.length; c++) columnLabel(c),
      ], widths),
    );
    if (header != _headerHeight) {
      _headerHeight = header;
      if (widget.onHeaderHeight case final tell?) {
        WidgetsBinding.instance.addPostFrameCallback((_) => tell(header));
      }
    }
    // A value typed into a column that is empty in every row widens it
    // back from its label width ([giveEmptyRoom]), so the cell under the
    // cursor, shown whole before, is shown whole again after the new
    // layout.
    if ((_gridFocus.hasFocus || _editing) &&
        _colWidths.length == widths.length &&
        !listEquals(_colWidths, widths)) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted && !_cards) _ensureColumnVisible(_col);
      });
    }
    _colWidths = widths;
    final lefts = <double>[];
    var x = numWidth;
    for (final w in widths) {
      lefts.add(x);
      x += w;
    }
    _sticky = _stickyIn(view, [0, ...lefts], [numWidth, ...widths]);
  }

  /// The cells held in view while the columns scroll sideways ([GridSticky]):
  /// «№», the words the row is known by and its main amount, those of the card
  /// of the row ([cardSpec]). «Нарахування зарплати» shows «Сума» at 1280 px,
  /// and the columns at the far end of the opening settlements still say whose
  /// row it is. When the name leaves no room for the rest, it scrolls.
  Set<int> get _held => {
    0,
    for (final t in cardSpec.title)
      if (t < fields.length) t + 1,
    if (cardSpec.amount case final a? when a < fields.length) a + 1,
  };

  /// The place of the [_held] cells in a space [view] wide.
  GridSticky _stickyIn(double view, List<double> lefts, List<double> widths) {
    GridSticky of(Set<int> wanted) => GridSticky.within(
      lefts: lefts,
      widths: widths,
      wanted: wanted,
      view: view,
    );
    final all = of(_held);
    if (all.columns.isNotEmpty) return all;
    return of({0, if (cardSpec.amount case final a?) a + 1});
  }

  /// [color] of a row over the paper of the table: what covers the cells that
  /// pass under a held one.
  Color _opaque(Color? color) => Color.alphaBlend(
    color ?? Colors.transparent,
    Theme.of(context).cardTheme.color ??
        Theme.of(context).colorScheme.surfaceContainerLow,
  );

  Widget _tableView(GridStyle gridStyle, Map<String, String> errors) =>
      LayoutBuilder(
        builder: (context, constraints) {
          const numWidth = DsGrid.rowNumberWidth;
          // The «Таблиця / Картки» switch has its own space right of the last
          // column ([layoutGutter]): the columns share what is left, so a
          // narrow last column keeps its width and its header.
          const gutter = TableSectionGridState.layoutGutter;
          final widths = _columnWidths(constraints.maxWidth, numWidth, gutter);
          final total = numWidth + widths.fold<double>(0, (a, b) => a + b);
          // The grid scrolls sideways only if it is wider than the available
          // space by more than the rounding of the stretching columns' shares.
          final wider = total + gutter > constraints.maxWidth + 0.5;
          final width = wider ? total : constraints.maxWidth;
          final viewWidth = wider
              ? math.max(0.0, constraints.maxWidth - gutter)
              : constraints.maxWidth;
          _noteLayout(widths, numWidth, viewWidth);
          final active = _gridFocus.hasFocus || _editing;
          final grid = SizedBox(
            width: width,
            child: Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                _header(gridStyle, widths, numWidth),
                Expanded(
                  child: _rowsView(widths, numWidth, viewWidth, active, errors),
                ),
              ],
            ),
          );
          // Builds the same tree whether the grid fits or not (a grid that fits
          // is as wide as its space and has nothing to scroll). So a window
          // that narrows while a cell is edited (a panel opened beside the
          // page) keeps the editor and its list of matches. The columns are as
          // wide as their values, so a grid that fitted may not fit the
          // narrower space.
          final Widget table = Padding(
            padding: EdgeInsetsDirectional.only(end: wider ? gutter : 0),
            child: Scrollbar(
              controller: _hScroll,
              child: SingleChildScrollView(
                controller: _hScroll,
                scrollDirection: Axis.horizontal,
                child: grid,
              ),
            ),
          );
          // The «Таблиця / Картки» switch is in the right corner of the header,
          // in its own space to the right of the columns, both for a grid that
          // fits and for one that scrolls: it covers no header and stays in
          // view.
          return Stack(
            fit: StackFit.passthrough,
            children: [
              table,
              PositionedDirectional(
                top: 0,
                end: 0,
                width: gutter,
                height: _headerHeight,
                child: DecoratedBox(
                  decoration: gridStyle.headerDecoration,
                  child: Center(child: _layoutToggle(context)),
                ),
              ),
            ],
          );
        },
      );

  /// The rows under the header, or the hint of an empty table.
  Widget _rowsView(
    List<double> widths,
    double numWidth,
    double viewWidth,
    bool active,
    Map<String, String> errors,
  ) => rows.isEmpty
      ? GestureDetector(
          behavior: HitTestBehavior.opaque,
          onTap: _gridFocus.requestFocus,
          // Centred in the visible width, not in the width of
          // the columns: a table wider than the window
          // (Нарахування зарплати) cut the hint off at the
          // right edge.
          child: Align(
            alignment: Alignment.topLeft,
            child: SizedBox(
              key: const Key('table-empty-hint'),
              width: viewWidth,
              child: EmptyState(message: _emptyText(context), dense: true),
            ),
          ),
        )
      : ListView.builder(
          controller: _vScroll,
          itemExtent: DsGrid.rowHeight,
          itemCount: rows.length,
          itemBuilder: (context, r) =>
              _rowWidget(context, r, widths, numWidth, active, errors),
        );

  /// The layout switch of this grid ([GridLayoutToggle]).
  Widget _layoutToggle(BuildContext context) => GridLayoutToggle(
    choice: layoutChoice,
    width: MediaQuery.sizeOf(context).width,
  );

  /// Shows the hint of the column's field over its header: a short header names
  /// the column, and the hint spells it out («Дохід за 15 %» — «Дохід за ставкою
  /// 15 %…»), as report headers do.
  Widget _headerTip(FieldMeta f, Widget header) {
    final hint = f.hint?.trim() ?? '';
    return hint.isEmpty ? header : Tooltip(message: hint, child: header);
  }

  Widget _header(GridStyle grid, List<double> widths, double numWidth) {
    return Container(
      height: _headerHeight,
      decoration: grid.headerDecoration,
      foregroundDecoration: grid.headerForeground(
        columns: GridStyle.columnEdges([numWidth, ...widths]),
      ),
      child: GridStickyCells(
        sticky: _sticky,
        held: _held,
        scroll: _hScroll,
        height: _headerHeight,
        color: _opaque(grid.headerColor),
        cells: [
          SizedBox(
            width: numWidth,
            child: const GridHeaderLabel('№', centered: true),
          ),
          for (var c = 0; c < fields.length; c++)
            SizedBox(
              width: widths[c],
              child: _headerTip(
                fields[c],
                GridHeaderLabel(
                  columnLabel(c),
                  numeric: fields[c].kind.isNumeric,
                  maxLines: DsGrid.headerMaxLines,
                ),
              ),
            ),
        ],
      ),
    );
  }

  Widget _rowWidget(
    BuildContext context,
    int r,
    List<double> widths,
    double numWidth,
    bool active,
    Map<String, String> errors,
  ) {
    final grid = GridStyle.of(context);
    final row = rows[r];
    final fill = grid.rowColor(r, selected: _isCurrent(r), focused: active);
    return Container(
      decoration: grid.rowBackground(
        color: fill,
        columns: GridStyle.columnEdges([numWidth, ...widths]),
      ),
      foregroundDecoration: grid.rowForeground(
        selected: _isCurrent(r),
        focused: active,
      ),
      child: GridStickyCells(
        sticky: _sticky,
        held: _held,
        scroll: _hScroll,
        height: DsGrid.rowHeight,
        color: _opaque(fill),
        cells: [
          _rowNumberPress(
            r,
            FingerTap(
              onTap: () => _touchRowNumber(r),
              child: FingerLongPress(
                // A long press on «№» opens the copy menu of the row, as on its
                // cells.
                onLongPressStart: (d) => _copyMenu(r, _col, d.globalPosition),
                child: SizedBox(
                  width: numWidth,
                  child: Center(
                    child: Text('${r + 1}', style: grid.rowNumberText),
                  ),
                ),
              ),
            ),
          ),
          for (var c = 0; c < fields.length; c++)
            _cell(context, r, c, row, widths[c], active, errors),
        ],
      ),
    );
  }

  /// Handles a press on the cell of row [r], column [c] (a mouse press
  /// immediately, a finger when it lifts): an open edit elsewhere is written
  /// and the cell becomes current. A finger tap also edits it ([_touchCell],
  /// which runs first).
  void _pressCell(int r, int c) {
    if (_editing && (_isCurrent(r) && c == _col)) return;
    if (_editing) _commitEdit();
    _select(r, c);
    takeKeyboard(_gridFocus);
  }

  Widget _cell(
    BuildContext context,
    int r,
    int c,
    DocRow row,
    double width,
    bool active,
    Map<String, String> errors,
  ) {
    final grid = GridStyle.of(context);
    final f = _fieldAt(r, c);
    final isCurrent = _isCurrent(r) && c == _col;
    final numeric = f.kind.isNumeric;
    final touch = _byTouch(context);
    // The current editable cell of a date, month or code shows its picker
    // button for the mouse (F4 from the keyboard).
    final editableHere = isCurrent && !widget.readOnly && _editable(c);
    final button = editableHere ? _cellButton(f) : null;
    final marks = marksOf(r, c, active: active, errors: errors);
    final content = isCurrent && _editing
        ? _cellEditor(f, touch: touch)
        : _cellValue(f, r, row, color: marks.valueColor(grid));
    final side = _sideButtons(r, c, f, editable: editableHere, touch: touch);
    final cell = _cellPress(
      r,
      c,
      child: Container(
        width: width,
        height: DsGrid.rowHeight,
        decoration: BoxDecoration(
          color: marks.fill(grid),
          border: marks.border(grid),
        ),
        child: Row(
          children: [
            Expanded(
              // A finger: one tap edits ([_touchCell]); the mouse: a double
              // click.
              child: FingerTap(
                onTap: () => _touchCell(r, c),
                child: GestureDetector(
                  behavior: HitTestBehavior.opaque,
                  onDoubleTap: () {
                    _select(r, c);
                    unawaited(_startEdit());
                  },
                  child: Container(
                    padding: DsGrid.cellPadding,
                    alignment: numeric
                        ? Alignment.centerRight
                        : Alignment.centerLeft,
                    child: content,
                  ),
                ),
              ),
            ),
            // Outside the double tap: a click on the button is not held
            // back by the double-tap timeout.
            ?button,
            // Leaves room for «…» and «?», which sit over the cell (below).
            if (side.isNotEmpty)
              SizedBox(
                width: TableSectionGridState._sideButtonWidth * side.length,
              ),
          ],
        ),
      ),
    );
    // Applies the cell marks, the same as in a field of the expanded card. The
    // corner mark can appear and disappear (a save adds it, an edit removes it)
    // without changing the shape of the cell's tree, and the cell being edited
    // never gains or loses the tooltip of its error.
    final shown = GridCellMarked(
      marks: marks,
      explainable: widget.onExplain != null,
      editing: isCurrent && _editing,
      child: _rangeCell(r, c, active, cell),
    );
    // Creates a new semantics node when the cell starts or ends its edit.
    // Otherwise the web engine of Flutter 3.47.7 keeps the old node without its
    // label once the editor (a child node) goes away, so after a choice the
    // cell says nothing in the page although it shows the value. A new node
    // gets all its fields at once.
    final node = Semantics(
      identifier: _cellId(r, c),
      container: true,
      child: shown,
    );
    return KeyedSubtree(
      key: ValueKey(('cell', r, c, isCurrent && _editing)),
      // «…» and «?» are nodes beside the cell's node, not inside it, so the
      // cell still reports only its value. A node with a child takes the
      // child's text, so a script reading the current cell would get «Пояснення
      // розрахунку».
      child: side.isEmpty ? node : _besideCell(node, side),
    );
  }

  /// The buttons over the right edge of the cell of row [r], column [c]; only
  /// the current cell has any.
  List<Widget> _sideButtons(
    int r,
    int c,
    FieldMeta f, {
    required bool editable,
    required bool touch,
  }) {
    final isCurrent = _isCurrent(r) && c == _col;
    // A reference for a finger: «…», the picker (F4 of the keys).
    final pick =
        editable &&
            touch &&
            (f.kind == FieldKind.ref || f.kind == FieldKind.account)
        ? _refPickButton()
        : null;
    // A value with an explanation gets the corner mark; on the current cell it
    // also gets «?» for the mouse (Shift+F1 from the keyboard).
    final explained = !(isCurrent && _editing) && isExplained(r, c);
    final explain = explained && isCurrent
        ? ExplainButton.cell(
            key: const Key('grid-cell-explain'),
            onPressed: () {
              _select(r, c);
              _gridFocus.requestFocus();
              explainCurrent();
            },
          )
        : null;
    return [?pick, ?explain];
  }

  /// The editor of the current cell; for a reference, over the list of matches.
  Widget _cellEditor(FieldMeta f, {required bool touch}) {
    final searching = _refField != null;
    final session = _editSession;
    final editor = GridCellEditor(
      fieldKey: const Key('grid-cell-editor'),
      controller: _editController,
      focusNode: _editFocus,
      onKey: _onEditorKey,
      // A click on the list under a reference cell keeps the editor.
      groupId: searching ? _suggest.tapGroup : EditableText,
      onChanged: searching ? _onRefTextChanged : null,
      // A digits-only code does not accept letters (`DigitCode`).
      formatters: [?DigitCode.of(f)?.formatter],
      numeric: f.kind.isNumeric,
      // The screen keyboard of a finger: digits for a number or a date,
      // «next» from cell to cell (the keys of the desktop are as they
      // were: Enter is handled in [_onEditorKey]).
      keyboardType: touch ? _screenKeyboardOf(f) : null,
      textInputAction: touch ? TextInputAction.next : null,
      onSubmitted: touch ? (_) => _onScreenKeyboardNext(session) : null,
      // And «next» moves no focus by itself: the grid moves the cell.
      onEditingComplete: touch ? () {} : null,
      hint: switch (f.kind) {
        FieldKind.date => 'ДД.ММ.РРРР',
        FieldKind.period => 'ММ.РРРР',
        FieldKind.string ||
        FieldKind.text ||
        FieldKind.int_ ||
        FieldKind.decimal ||
        FieldKind.amount ||
        FieldKind.qty ||
        FieldKind.price ||
        FieldKind.rate ||
        FieldKind.bool_ ||
        FieldKind.enum_ ||
        FieldKind.ref ||
        FieldKind.account ||
        FieldKind.composite ||
        FieldKind.analytics ||
        FieldKind.costAddress ||
        FieldKind.analyticsSplit => null,
      },
    );
    return searching ? _suggest.anchor(child: editor) : editor;
  }

  /// The value of the cell of row [r] as shown when it is not being edited.
  Widget _cellValue(FieldMeta f, int r, DocRow row, {required Color? color}) {
    final grid = GridStyle.of(context);
    if (!_visibleInRow(f, r, row)) {
      return const SizedBox.shrink();
    }
    if (f.kind == FieldKind.bool_) {
      final on = row[f.name] == true;
      // An `exclusive` column is set in one row at most: a radio button.
      return Icon(
        f.exclusive
            ? (on ? Icons.radio_button_checked : Icons.radio_button_unchecked)
            : (on ? Icons.check_box : Icons.check_box_outline_blank),
        size: DsSize.iconSm,
        color: grid.scheme.onSurfaceVariant,
      );
    }
    final text = displayFieldValue(f, row);
    // Uses the same text style as the cell editor, so nothing jumps when
    // editing starts.
    final style = DsFieldStyle.textOf(context)
        .merge(grid.cellText(numeric: f.kind.isNumeric))
        .copyWith(color: color);
    // Words that do not fit read in full under the pointer, and lose first the
    // beginning the rows share ([OverflowText.sharedStart]).
    return f.kind.isNumeric
        ? Text(
            text,
            maxLines: 1,
            overflow: TextOverflow.ellipsis,
            textAlign: TextAlign.right,
            style: style,
          )
        : OverflowText(
            text,
            textAlign: TextAlign.left,
            style: style,
            sharedStart: _sharedOf(f)[text] ?? 0,
          );
  }

  /// The beginnings the values of the column [f] share ([sharedStarts]) in the
  /// rows on the screen now.
  Map<String, int> _sharedOf(FieldMeta f) {
    if (!identical(_sharedRows, rows)) {
      _sharedRows = rows;
      _shared.clear();
    }
    return _shared[f.name] ??= sharedStarts([
      for (final row in rows) displayFieldValue(f, row),
    ]);
  }

  /// The mouse selects on press (without waiting for the double-tap timeout),
  /// and a double click starts editing. A finger selects when it lifts; a
  /// finger that moves farther than a tap may (scrolling the rows or the form
  /// the cards are in) selects nothing (as `DenseTable`).
  Widget _cellPress(int r, int c, {required Widget child}) {
    return Listener(
      behavior: HitTestBehavior.opaque,
      onPointerDown: (event) {
        // The kind of the press, not the mode: the scope above learns of the
        // press after the cell does.
        if (InputMode.ofPointer(event.kind) == InputMode.touch) {
          _finger = (pointer: event.pointer, where: event.position);
          // Writes an edit of another cell immediately: its editor loses focus
          // to this press, and that focus loss must find the edit already
          // written, not the edit the lift opens here.
          if (_editing && !(_isCurrent(r) && c == _col)) _commitEdit();
          return;
        }
        _finger = null;
        if (_rangePress(event, r, c)) return;
        _pressCell(r, c);
      },
      onPointerMove: (event) {
        final f = _finger;
        if (f != null &&
            f.pointer == event.pointer &&
            (event.position - f.where).distance > kTouchSlop) {
          _finger = null; // a scroll, not a touch
        }
      },
      onPointerUp: (event) {
        _range.endDrag();
        final f = _finger;
        _finger = null;
        if (f != null && f.pointer == event.pointer) _pressCell(r, c);
      },
      onPointerCancel: (_) {
        _finger = null;
        _range.endDrag();
      },
      child: child,
    );
  }

  /// [cell] with the buttons [side] over its right edge.
  Widget _besideCell(Widget cell, List<Widget> side) => Stack(
    children: [
      cell,
      Positioned(
        top: 0,
        bottom: 0,
        right: 0,
        width: TableSectionGridState._sideButtonWidth * side.length,
        child: Row(
          children: [
            for (final b in side)
              SizedBox(
                width: TableSectionGridState._sideButtonWidth,
                child: Center(child: b),
              ),
          ],
        ),
      ),
    ],
  );

  /// The text of an empty table: how a row is added here (Ins for the keys, the
  /// «+» of the panel for a finger, «+ Рядок» under the cards).
  String _emptyText(BuildContext context) {
    if (widget.readOnly) return 'Рядків немає';
    if (_cards) return 'Рядків немає. Додайте рядок кнопкою «+ Рядок».';
    return AppCommands.byInput(
      context,
      keys:
          'Рядків немає. Натисніть ${AppCommands.createKey}, щоб додати рядок.',
      touch: 'Рядків немає. Додайте рядок кнопкою «+».',
    );
  }
}
