part of 'table_section_grid.dart';

/// Which row is which. The cursor, the open edit and an open picker belong to a
/// row by its id ([TableSectionGridState._rowIds]), not to its number: the
/// answer to a recalculation may add or remove rows above it.
extension _GridRows on TableSectionGridState {
  /// Brings the ids and the cursor to the rows of now. Everything that reads
  /// the current row or the edit comes through here first ([_row], [_editing]),
  /// so a key pressed before the next frame finds them right.
  void _follow() {
    final now = rows;
    final before = _idsOf;
    if (_changingRows || identical(now, before)) return;
    _idsOf = now;
    if (before == null) {
      _rowIds = [for (final _ in now) ++_nextId];
      return _placeCursor(moved: false);
    }

    final ids = _rowIds;
    final current = _place < before.length ? before[_place] : null;
    _rowIds = [
      for (final place in matchRows(
        before,
        now,
        identity: widget.table.namingFields,
      ))
        place == null ? ++_nextId : ids[place],
    ];
    _placeCursor(moved: true, wasBlank: _isBlank(current));
  }

  /// Puts the cursor where its row is now. If the row is gone while the user
  /// was in it, no row is current until one is chosen ([_rowGone]).
  void _placeCursor({required bool moved, bool wasBlank = false}) {
    final at = _currentId == null ? -1 : _rowIds.indexOf(_currentId!);
    if (at >= 0) {
      if (at != _place && moved && _inUse) _showCurrentAfterFrame();
      _place = at;
      return;
    }

    _place = _rowIds.isEmpty ? 0 : _place.clamp(0, _rowIds.length - 1);
    if (_rowGone) return;
    if (_currentId != null && _inUse) return _loseRow(quietly: wasBlank);
    _currentId = _rowIds.isEmpty ? null : _rowIds[_place];
  }

  /// Whether the user is in the rows now: typing, choosing a value or with the
  /// keyboard on a cell.
  bool get _inUse =>
      _typing || _picking || _gridFocus.hasFocus || _editFocus.hasFocus;

  void _showCurrentAfterFrame() =>
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (mounted && _place < rows.length) _ensureVisible(_place);
      });

  /// Whether [row] has no value at all: the one Ins adds, which a save drops
  /// ([TableMeta.skipsBlankRows]).
  static bool _isBlank(DocRow? row) =>
      row == null || row.values.every((v) => v == null || v == '');

  /// The row under the cursor is gone. What was typed in it goes nowhere, and
  /// the user is told, unless nothing was in the row ([quietly]).
  void _loseRow({required bool quietly}) {
    final typed = _typing && _refField == null
        ? _editController.text.trim()
        : '';
    final keyboard = _editFocus.hasFocus;
    final picking = _picking;
    _rowGone = true;
    _currentId = null;
    _typing = false;
    _editError = null;
    // Not in the middle of a build or of a key.
    scheduleMicrotask(() {
      if (!mounted) return;
      if (_refField != null) _endRefEdit();
      if (keyboard) _gridFocus.requestFocus();
      if (!picking && !(quietly && typed.isEmpty)) _tellRowGone(typed: typed);
    });
  }

  void _tellRowGone({String typed = ''}) => showSnack(
    context,
    'Рядка, на якому стояв курсор, у таблиці вже немає'
    '${typed.isEmpty ? '' : ', введене «$typed» не записано'}. '
    'Виберіть рядок, щоб вводити далі.',
    tone: StatusTone.warning,
    replace: true,
  );

  /// Whether the row under the cursor is gone and no other one is chosen yet; a
  /// command of the row then only says so.
  bool _refusedWithoutRow() {
    _follow();
    if (!_rowGone || rows.isEmpty) return false;
    _tellRowGone();
    return true;
  }

  /// The keys while no row is current: a move takes the row that came to the
  /// place of the one gone; typing and the commands of a row wait for that.
  KeyEventResult _onKeyWithoutRow(KeyEvent event) {
    final hw = HardwareKeyboard.instance;
    if (AppCommands.isCreate(event)) {
      addRow();
      return KeyEventResult.handled;
    }
    if (TableKeys.isMove(event) ||
        event.logicalKey == LogicalKeyboardKey.tab ||
        event.logicalKey == LogicalKeyboardKey.enter ||
        event.logicalKey == LogicalKeyboardKey.numpadEnter) {
      if (AppCommands.primaryHeld || hw.isAltPressed) {
        return KeyEventResult.ignored;
      }
      _select(_place, _col);
      return KeyEventResult.handled;
    }
    final ofRow =
        event.logicalKey == AppCommands.markDeletion.trigger ||
        event.logicalKey == AppCommands.copy.trigger ||
        event.logicalKey == AppCommands.open.trigger ||
        event.logicalKey == LogicalKeyboardKey.f4 ||
        event.logicalKey == LogicalKeyboardKey.space ||
        _printable(event.character);
    if (!ofRow || AppCommands.primaryHeld || hw.isControlPressed) {
      return KeyEventResult.ignored;
    }
    _tellRowGone();
    return KeyEventResult.handled;
  }

  /// Runs [change] of the rows made by the grid itself, which knows the ids of
  /// the rows after it: [ids].
  T _changeRows<T>(T Function() change, List<int> Function(T result) ids) {
    _changingRows = true;
    final T result;
    try {
      result = change();
    } finally {
      _changingRows = false;
    }
    final after = ids(result);
    // A source that changed more than it was asked to: the rows are matched as
    // after an answer of the server.
    if (after.length != rows.length) {
      _follow();
      return result;
    }
    _rowIds = after;
    _idsOf = rows;
    if (_currentId case final id? when after.contains(id)) {
      _place = after.indexOf(id);
    }
    return result;
  }

  /// Writes a cell of the row [row]; the rows stay the same ones.
  void _put(int row, String field, Object? value, {String? repr}) {
    final ids = _ids;
    _changeRows(
      () => widget.editor.setCell(tableName, row, field, value, repr: repr),
      (_) => ids,
    );
  }

  /// Writes what a picker opened in the row [id] gave, wherever the row is now.
  /// Without the row nothing is written and the user is told. Returns whether
  /// the row is there.
  bool _putPicked(
    int? id,
    String field,
    Object? value, {
    String? repr,
    required bool Function(Object? current) same,
  }) {
    _follow();
    final row = id == null ? -1 : _rowIds.indexOf(id);
    if (row < 0) {
      _tellRowGone();
      return false;
    }
    if (!same(rows[row][field])) _put(row, field, value, repr: repr);
    return true;
  }
}
