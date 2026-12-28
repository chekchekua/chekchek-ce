part of 'table_section_grid.dart';

/// The cells chosen rather than typed: a flag, a code, a date, a value of a list.
extension _GridPickers on TableSectionGridState {
  /// Sets a yes/no cell to [value]. An `exclusive` column is set in at most one
  /// row, like a radio button: setting it in [row] first clears it in the rows
  /// that have it («Основний» of the kinds of activity: one main КВЕД; the
  /// server would reject two).
  void _setBool(FieldMeta f, int row, bool value) {
    if (f.exclusive && value) {
      final all = rows;
      for (var i = 0; i < all.length; i++) {
        if (i != row && all[i][f.name] == true) {
          _put(i, f.name, false);
        }
      }
    }
    _put(row, f.name, value);
  }

  /// Picks the code of a catalog item (`codeOf`, such as the timesheet letter
  /// code): opens the catalog picker with the typed text as the search; Enter
  /// takes the item whose code is typed exactly («РН» ⏎).
  Future<void> _pickCode(FieldMeta f, String initialSearch) async {
    final type = f.codeOf;
    if (_picking || type == null) return;
    _picking = true;
    final value = rows[_row][f.name]?.toString() ?? '';
    final row = _currentId;
    try {
      final item = await pickCatalogItem(
        context,
        type: type,
        org: widget.org,
        initialSearch: initialSearch,
        currentCode: initialSearch.isEmpty && value.isNotEmpty ? value : null,
      );
      if (item != null &&
          mounted &&
          _putPicked(
            row,
            f.name,
            item.code,
            same: (current) => item.code == (current?.toString() ?? ''),
          )) {
        _advanceAfterCommit();
      }
    } finally {
      _picking = false;
      if (mounted) _refocusAfterPicker();
    }
  }

  /// F4 in a date or month cell (or the cell button): the calendar or the
  /// month picker, from the text being typed when the cell is edited.
  Future<void> _pickDateCell() async {
    if (_picking || !_editable(_col) || rows.isEmpty) return;
    final f = _fieldAt(_row, _col);
    if (f.kind != FieldKind.date && f.kind != FieldKind.period) return;
    Object? current = rows[_row][f.name];
    final row = _currentId;
    if (_editing) {
      final (ok, typed, _) = _parse(f, _editController.text);
      if (ok && typed != null) current = typed;
      _update(() {
        _editing = false;
        _editError = null;
      });
    }
    _picking = true;
    try {
      final String? picked;
      if (f.kind == FieldKind.date) {
        final day = await showAppDatePicker(
          context: context,
          initialDate:
              Fmt.parseIso(current?.toString()) ?? businessTodayOf(context),
          builder: (_, child) => ClosesWithPage(child: child!),
        );
        picked = day == null ? null : Fmt.iso(day);
      } else {
        final month = await showMonthPicker(
          context,
          Period.tryParse(current?.toString()) ??
              Period.ofDate(businessTodayOf(context)),
        );
        picked = month?.toString();
      }
      if (picked != null &&
          mounted &&
          _putPicked(
            row,
            f.name,
            picked,
            same: (current) => current?.toString() == picked,
          )) {
        _advanceAfterCommit();
      }
    } finally {
      _picking = false;
      if (mounted) _refocusAfterPicker();
    }
  }

  /// `+`, `-`, `т` on a date cell ([Fmt.dateKeyInput]): while editing they
  /// change the typed text, otherwise they change the value of the cell
  /// immediately.
  bool _dateKey(String? ch) {
    if (ch == null || !_editable(_col) || rows.isEmpty) return false;
    final f = _fieldAt(_row, _col);
    if (f.kind != FieldKind.date) return false;
    final today = businessTodayOf(context);
    if (_editing) {
      final next = Fmt.dateKeyInput(_editController.text, ch, today: today);
      if (next == null) return false;
      _editController.value = TextEditingValue(
        text: next,
        selection: TextSelection.collapsed(offset: next.length),
      );
      _update(() => _editError = null);
      return true;
    }
    final shown = Fmt.date(rows[_row][f.name]?.toString());
    final next = Fmt.dateKeyInput(shown, ch, today: today);
    if (next == null) return false;
    final iso = Fmt.parseDateInput(next, reference: today);
    if (iso != null && iso != rows[_row][f.name]?.toString()) {
      _put(_row, f.name, iso);
    }
    return true;
  }

  void _typeEnum(FieldMeta f, String ch) {
    final row = _row;
    final values = f.enumValues;
    final current = rows[row][f.name]?.toString();
    final i = _enumTyping.match(ch, [
      for (final v in values) v.label,
    ], current: values.indexWhere((v) => v.value == current));
    if (i == null) {
      final typed = _enumTyping.typed;
      showSnack(
        context,
        '«${f.label}»: немає значення на «${typed.isEmpty ? ch : typed}» — '
        '${AppCommands.hint(TableSectionGridState._pickerKey)} відкриває перелік',
        tone: StatusTone.warning,
        replace: true,
      );
      return;
    }
    final value = values[i].value;
    if (value != current) _put(row, f.name, value);
  }

  Future<void> _pickEnum(FieldMeta f) async {
    // A second Enter before the menu took the focus opens no second menu.
    if (_picking) return;
    _picking = true;
    final current = rows[_row][f.name]?.toString();
    final row = _currentId;
    final String? value;
    try {
      value = await showAppDialog<String>(
        context,
        builder: (context) => DrillMenuDialog<String>(
          key: const Key('enum-menu'),
          title: f.label,
          options: [
            // Offers «—» for a list that may be empty, as a list field of the
            // header does: choosing it removes the value, and a derived value
            // comes back.
            if (!f.required)
              DrillMenuOption(
                key: const Key('enum-option-'),
                value: TableSectionGridState._noEnumValue,
                label: '—',
                selected: current == null || current.isEmpty,
              ),
            for (final v in f.enumValues)
              DrillMenuOption(
                key: Key('enum-option-${v.value}'),
                value: v.value,
                label: v.label,
                selected: v.value == current,
              ),
          ],
        ),
      );
    } finally {
      _picking = false;
    }
    if (value != null && mounted) {
      final next = value == TableSectionGridState._noEnumValue ? null : value;
      if (_putPicked(
        row,
        f.name,
        next,
        same: (current) => (next ?? '') == (current?.toString() ?? ''),
      )) {
        _advanceAfterCommit();
      }
    }
    if (mounted) _refocusAfterPicker();
  }

  /// The picker button of the current cell, or `null` for kinds without
  /// one here (references open their picker on Enter or typing already).
  Widget? _cellButton(FieldMeta f) => switch (f.kind) {
    FieldKind.date => DsGridCellButton(
      key: const Key('grid-cell-calendar'),
      tooltip: AppCommands.withKey(
        context,
        'Календар',
        TableSectionGridState._pickerKey,
      ),
      icon: Icons.calendar_month_outlined,
      onPressed: () => unawaited(_pickDateCell()),
    ),
    FieldKind.period => DsGridCellButton(
      key: const Key('grid-cell-calendar'),
      tooltip: AppCommands.withKey(
        context,
        'Вибрати місяць',
        TableSectionGridState._pickerKey,
      ),
      icon: Icons.date_range_outlined,
      onPressed: () => unawaited(_pickDateCell()),
    ),
    FieldKind.string when f.codeOf != null => DsGridCellButton(
      key: const Key('grid-cell-pick'),
      tooltip: AppCommands.withKey(
        context,
        'Вибрати',
        TableSectionGridState._pickerKey,
      ),
      icon: Icons.more_horiz,
      onPressed: () => unawaited(_startEdit()),
    ),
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
  };

  /// The current cell is an editable date or month: F4 opens its picker.
  bool get _isDateCell {
    if (rows.isEmpty || !_editable(_col)) return false;
    final kind = _fieldAt(_row, _col).kind;
    return kind == FieldKind.date || kind == FieldKind.period;
  }
}
