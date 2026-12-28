part of 'table_section_grid.dart';

/// The keys of the grid when no cell is being edited.
extension _GridKeys on TableSectionGridState {
  KeyEventResult _onGridKey(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    final key = event.logicalKey;
    if (_editing) {
      // Ins belongs to the text being typed, not to the table area around the
      // grid ([TableAreaKeys]), so it adds no row in the middle of an edit. The
      // open list under a reference cell takes it for «Створити».
      if (AppCommands.isCreate(event) && _refField == null) {
        return KeyEventResult.handled;
      }
      return _onKeyWhileEditing(event);
    }
    if (_rowGone && rows.isNotEmpty) return _onKeyWithoutRow(event);
    // The copying: Ctrl+C, Ctrl+Shift+C, Ctrl+A, Shift+arrows; a
    // move without Shift drops the range. An edited cell keeps its keys.
    if (_selectionKey(node, event) case final result?) return result;
    if (_onRowKey(event) case final result?) return result;
    if (rows.isEmpty) return KeyEventResult.ignored;
    if (key == LogicalKeyboardKey.arrowDown &&
        HardwareKeyboard.instance.isAltPressed &&
        _editable(_col)) {
      // Alt+↓: the list under a reference cell.
      final f = _fieldAt(_row, _col);
      if (f.kind == FieldKind.ref || f.kind == FieldKind.account) {
        _startRefEdit(f, '');
        return KeyEventResult.handled;
      }
    }
    if (_onMoveKey(key) case final result?) return result;
    if (key == AppCommands.markDeletion.trigger) {
      removeRow();
      return KeyEventResult.handled;
    }
    if (key == AppCommands.copy.trigger &&
        !HardwareKeyboard.instance.isShiftPressed) {
      copyRow();
      return KeyEventResult.handled;
    }
    return _onEditKey(event);
  }

  /// The keys of the grid that work with no rows too: the explanation, the
  /// moves of the row, the chosen item, Ins. `null` for a key that belongs to
  /// the cells.
  KeyEventResult? _onRowKey(KeyEvent event) {
    final key = event.logicalKey;
    // Shift+F1: the explanation of the current cell; a cell without one
    // lets the key go on to the form.
    if (AppCommands.isExplain(event) && explainCurrent()) {
      return KeyEventResult.handled;
    }
    // Ctrl+↑ / Ctrl+↓, ⌘↑ / ⌘↓ on a Mac (AppCommands.moveRowUp).
    final primary = AppCommands.primaryHeld;
    if (primary && key == LogicalKeyboardKey.arrowUp) {
      moveRow(-1);
      return KeyEventResult.handled;
    }
    if (primary && key == LogicalKeyboardKey.arrowDown) {
      moveRow(1);
      return KeyEventResult.handled;
    }
    // Ctrl+Shift+F4: the chosen item of a reference cell in its card (a
    // document in its form), as in a field of the header.
    if (_isOpenChosenKey(event) && _openChosenCell()) {
      return KeyEventResult.handled;
    }
    if (HardwareKeyboard.instance.isControlPressed || primary) {
      // Ctrl+S / Ctrl+Enter (⌘S / ⌘↵ on a Mac) belong to the form
      return KeyEventResult.ignored;
    }
    // Alt+Enter is the action beside «Провести», not the edit of a cell.
    if (_isAltEnter(key)) return KeyEventResult.ignored;
    if (AppCommands.isCreate(event)) {
      addRow();
      return KeyEventResult.handled;
    }
    return null;
  }

  /// The arrows, Home, End and Tab; `null` for another key.
  KeyEventResult? _onMoveKey(LogicalKeyboardKey key) {
    if (key == LogicalKeyboardKey.arrowDown) {
      _select(_row + 1, _col);
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.arrowUp) {
      _select(_row - 1, _col);
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.arrowLeft) {
      _select(_row, _col - 1);
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.arrowRight) {
      _select(_row, _col + 1);
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.home) {
      _select(_row, 0);
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.end) {
      _select(_row, fields.length - 1);
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.tab) {
      final next = _nextEditable(
        _row,
        _col,
        backwards: HardwareKeyboard.instance.isShiftPressed,
      );
      if (next == null) return KeyEventResult.ignored; // leave the grid
      _select(next.$1, next.$2);
      return KeyEventResult.handled;
    }
    return null;
  }

  /// The keys that open, clear or fill the current cell.
  KeyEventResult _onEditKey(KeyEvent event) {
    final key = event.logicalKey;
    if (key == LogicalKeyboardKey.f4 && _isDateCell) {
      unawaited(_pickDateCell());
      return KeyEventResult.handled;
    }
    // Shift+F4 clears a reference cell and a list that may be empty
    // (keyboard.md §4, §5); F4 below opens its picker.
    if (_isClearKey(event) && _clearRefCell()) return KeyEventResult.handled;
    if ((key == LogicalKeyboardKey.enter ||
            key == LogicalKeyboardKey.numpadEnter) &&
        !_editable(_col)) {
      // On a cell without an editor (a calculated column, a read-only table),
      // Enter moves on, as it does through the read-only fields of a form; from
      // the last cell the form takes it.
      return _enterPast() ? KeyEventResult.handled : KeyEventResult.ignored;
    }
    if (key == LogicalKeyboardKey.enter ||
        key == LogicalKeyboardKey.numpadEnter ||
        key == AppCommands.open.trigger ||
        key == LogicalKeyboardKey.f4) {
      unawaited(_startEdit(picker: key == LogicalKeyboardKey.f4));
      return KeyEventResult.handled;
    }
    if (!HardwareKeyboard.instance.isAltPressed && _dateKey(event.character)) {
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.space &&
        _editable(_col) &&
        fields[_col].kind == FieldKind.bool_) {
      unawaited(_startEdit());
      return KeyEventResult.handled;
    }
    final ch = event.character;
    if (!HardwareKeyboard.instance.isAltPressed &&
        _printable(ch) &&
        _editable(_col) &&
        fields[_col].kind == FieldKind.enum_ &&
        rows.isNotEmpty) {
      _typeEnum(fields[_col], ch!);
      return KeyEventResult.handled;
    }
    if (!HardwareKeyboard.instance.isAltPressed &&
        _printable(ch) &&
        _editable(_col) &&
        fields[_col].kind != FieldKind.bool_ &&
        fields[_col].kind != FieldKind.enum_) {
      unawaited(_startEdit(initialText: ch));
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }
}

/// Alt+Enter (⌥↵ on a Mac) without Ctrl or ⌘: a module's action next to
/// «Провести» (`PlaceSlotKeys.post`), which the cell lets through.
bool _isAltEnter(LogicalKeyboardKey key) {
  final hw = HardwareKeyboard.instance;
  return (key == LogicalKeyboardKey.enter ||
          key == LogicalKeyboardKey.numpadEnter) &&
      hw.isAltPressed &&
      !hw.isControlPressed &&
      !hw.isMetaPressed;
}

/// A typed character that starts a cell edit. Esc, Backspace and the like
/// carry control characters on some platforms (GTK: Esc → «\x1b»). They must
/// not open an editor, and Esc goes on to the form and closes it.
bool _printable(String? ch) {
  if (ch == null || ch.runes.length != 1 || ch.trim().isEmpty) return false;
  final code = ch.runes.single;
  return code >= 0x20 && code != 0x7f && (code < 0x80 || code > 0x9f);
}
