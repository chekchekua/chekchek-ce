part of 'table_section_grid.dart';

/// The typing of a cell value: the editor, its keys, the check and the commit.
extension _GridEditing on TableSectionGridState {
  /// [picker]: F4 opens the full reference picker instead of the list.
  Future<void> _startEdit({String? initialText, bool picker = false}) async {
    if (!_editable(_col) || rows.isEmpty) return;
    final f = _fieldAt(_row, _col);
    final row = rows[_row];
    switch (f.kind) {
      case FieldKind.ref:
      case FieldKind.account:
        // Typing, Enter, F2, a double click: the list under the cell, empty
        // or filled alike (a filled one on its value). F4: the picker.
        if (picker) {
          await _pickReference(f, initialText ?? '');
        } else {
          _startRefEdit(f, initialText ?? '');
        }
      case FieldKind.string when f.codeOf != null:
        await _pickCode(f, initialText ?? '');
      case FieldKind.enum_:
        await _pickEnum(f);
      case FieldKind.bool_:
        _setBool(f, _row, !(row[f.name] == true));
      // An analytics block is edited through the fields of its types, which the
      // form shows as columns (`AnalyticsBlocks.expandColumns`). A block left
      // whole only shows the names of its values; «Розподіл» is edited in the
      // row's dialog.
      case FieldKind.analytics ||
          FieldKind.costAddress ||
          FieldKind.analyticsSplit:
        return;
      case FieldKind.string ||
          FieldKind.text ||
          FieldKind.int_ ||
          FieldKind.decimal ||
          FieldKind.amount ||
          FieldKind.qty ||
          FieldKind.price ||
          FieldKind.rate ||
          FieldKind.date ||
          FieldKind.period ||
          FieldKind.composite:
        final current = row[f.name];
        // A letter that starts editing a code of digits is not typed.
        final code = DigitCode.of(f);
        if (initialText != null &&
            code != null &&
            !code.accepts('', initialText)) {
          return;
        }
        _editController.text =
            initialText ??
            (f.kind.isNumeric
                ? Fmt.numberForEditing(current)
                : switch (f.kind) {
                    FieldKind.date => Fmt.date(current?.toString()),
                    FieldKind.period => Fmt.period(current?.toString()),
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
                    FieldKind.analyticsSplit => current?.toString() ?? '',
                  });
        _editController.selection = initialText != null
            ? TextSelection.collapsed(offset: _editController.text.length)
            : TextSelection(
                baseOffset: 0,
                extentOffset: _editController.text.length,
              );
        _releaseOpen();
        _update(() {
          _editing = true;
          _cardOpen = true;
          _editSession++;
          _editError = null;
        });
        _focusEditorOnceShown();
    }
  }

  /// Gives the keyboard to the editor of the edit just started once its frame
  /// has built it; until then the grid has it and types into the editor
  /// ([_onKeyWhileEditing]).
  void _focusEditorOnceShown() {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      _shownSession = _editSession;
      // Not while the keyboard is in a panel ([_paused]).
      if (mounted && _editing && !_paused) _editFocus.requestFocus();
    });
  }

  /// Handles Enter on a cell that cannot be edited: moves to the next cell
  /// where Enter stops or, in a table where it stops nowhere (read-only), to
  /// the next cell in reading order. Returns `false` on the last cell, so the
  /// form moves on.
  bool _enterPast() {
    final next = _nextEditable(_row, _col);
    if (next != null) {
      _select(next.$1, next.$2);
      return true;
    }
    if (_col + 1 < fields.length) {
      _select(_row, _col + 1);
      return true;
    }
    if (_row + 1 < rows.length) {
      _select(_row + 1, 0);
      return true;
    }
    return false;
  }

  void _advanceAfterCommit() {
    final next = _nextEditable(_row, _col);
    if (next != null && next.$1 == _row) _select(next.$1, next.$2);
  }

  /// Parses the inline editor text; returns (ok, wireValue, errorMessage).
  (bool, Object?, String?) _parse(FieldMeta f, String text) {
    if (f.kind.isNumeric) {
      try {
        final n = Fmt.normalizeNumberInput(text, f.kind);
        if (n == null) return (true, null, null);
        return (true, f.kind == FieldKind.int_ ? int.parse(n) : n, null);
      } on FormatException catch (e) {
        return (false, null, e.message);
      }
    }
    if (f.kind == FieldKind.date) {
      if (text.trim().isEmpty) return (true, null, null);
      final reference = inputReferenceOf(context);
      final iso = Fmt.parseDateInput(text, reference: reference);
      return iso == null
          ? (
              false,
              null,
              Fmt.dateInputNoSuchDay(text, reference: reference) ??
                  'Формат дати: ДД.ММ.РРРР',
            )
          : (true, iso, null);
    }
    if (f.kind == FieldKind.period) {
      if (text.trim().isEmpty) return (true, null, null);
      final reference = inputReferenceOf(context);
      final wire = Fmt.parsePeriodInput(text, reference: reference);
      return wire == null
          ? (
              false,
              null,
              Fmt.periodInputIsDay(text, reference: reference) ??
                  'Формат місяця: ММ.РРРР',
            )
          : (true, wire, null);
    }
    return (true, text, null);
  }

  /// [move]: `null` means stay, otherwise it is a (dRow, dCol) direction; dCol = ±1 moves to the next/previous editable cell. Returns `false` when the text could not be parsed; the edit stays open when [move] is given or [keepInvalid] is set, otherwise (focus left) it is dropped.
  bool _commitEdit({
    (int, int)? move,
    bool refocus = true,
    bool keepInvalid = false,
  }) {
    if (!_editing) return true;
    if (_refField != null) {
      // The editor of a reference holds a search, not a value: leaving it
      // without a choice keeps the value.
      _endRefEdit();
      if (move != null) {
        final (dr, dc) = move;
        if (dc != 0) {
          final next = _nextEditable(_row, _col, backwards: dc < 0);
          if (next != null) _select(next.$1, next.$2);
        } else {
          _select(_row + dr, _col);
        }
      }
      if (refocus) _gridFocus.requestFocus();
      return true;
    }
    final f = _fieldAt(_row, _col);
    final (ok, value, error) = _parse(f, _editController.text);
    if (!ok) {
      _update(() => _editError = error);
      if (move != null) {
        // On Enter / Tab / ↑↓ with text that is not a value, the editor stays
        // open and says why.
        showErrorSnack(context, UserError(error ?? 'Некоректне значення'));
      }
      if (move == null && !keepInvalid) {
        // Focus left with invalid text: drop the edit, keep the old value.
        _update(() {
          _editing = false;
          _editError = null;
        });
        showErrorSnack(context, UserError(error ?? 'Некоректне значення'));
      }
      return false;
    }
    final old = rows[_row][f.name];
    _update(() {
      _editing = false;
      _editError = null;
    });
    if (old?.toString() != value?.toString()) {
      _put(_row, f.name, value);
    }
    if (move != null) {
      final (dr, dc) = move;
      if (dc != 0) {
        final next = _nextEditable(_row, _col, backwards: dc < 0);
        if (next != null) _select(next.$1, next.$2);
      } else {
        _select(_row + dr, _col);
      }
    }
    if (refocus) _gridFocus.requestFocus();
    return true;
  }

  void _cancelEdit() {
    if (_refField != null) {
      _endRefEdit();
    } else {
      _update(() {
        _editing = false;
        _editError = null;
      });
    }
    _gridFocus.requestFocus();
  }

  /// Enter in the cell editor: the cell is committed and the cursor moves on.
  /// With a finger (the screen keyboard's «next», which a browser sends as the
  /// key Enter), the editor of the new cell opens too, so the screen keyboard
  /// stays up from cell to cell («Номенклатура → Кількість → Ціна»). The
  /// keyboard focus stays in the editor meanwhile and never goes to the grid
  /// between the two edits.
  void _commitByEnter() {
    if (!_byTouch(context)) {
      _commitEdit(move: (0, 1));
      return;
    }
    final from = (_row, _col);
    if (!_commitEdit(move: (0, 1), refocus: false)) return;
    final f = (_row, _col) != from && _editable(_col)
        ? _fieldAt(_row, _col)
        : null;
    if (f != null && _typedByKeyboard(f)) {
      _openByTouch(f);
    } else {
      _gridFocus.requestFocus();
    }
  }

  /// Handles the screen keyboard's «next» sent as a text input action by the
  /// editor of the edit [session]. It does the same as Enter, a frame later,
  /// for a keyboard that sends no key (an app build). A browser also sends the
  /// key Enter in the same task: whichever of the two came first, that key has
  /// already moved on to the next cell (a new edit) by then, so the action does
  /// nothing.
  void _onScreenKeyboardNext(int session) {
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || !_editing || _editSession != session) return;
      if (_refField != null && _suggest.isOpen) return; // a finger chooses
      _commitByEnter();
    });
    WidgetsBinding.instance.ensureVisualUpdate();
  }

  // --- keyboard ------------------------------------------------------------------

  KeyEventResult _onEditorKey(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    // The edit has just ended with its row ([_loseRow]).
    if (!_editing && _rowGone) return KeyEventResult.handled;
    // On the web, a character typed while the browser moves its text input to
    // the editor arrives without its text, so it is typed here
    // (`keepTypedKey`). This does not apply to the grid's own node, where
    // [_onKeyWhileEditing] types it.
    if (node == _editFocus || _editFocus.hasFocus) {
      keepTypedKey(
        event,
        controller: _editController,
        typing: () => mounted && _editing && _editFocus.hasFocus,
        onText: _refField != null ? _onRefTextChanged : null,
        // Immediately types here the text of a key that the browser typed into
        // the input of the cell just left (Enter in a date cell).
        fieldId: _cellId(_row, _col),
      );
    }
    if (_refField != null) return _onRefEditorKey(event);
    final key = event.logicalKey;
    final shift = HardwareKeyboard.instance.isShiftPressed;
    if (key == LogicalKeyboardKey.escape) {
      _cancelEdit();
      return KeyEventResult.handled;
    }
    final keyboard = HardwareKeyboard.instance;
    final modified =
        keyboard.isControlPressed ||
        keyboard.isAltPressed ||
        keyboard.isMetaPressed;
    if (key == LogicalKeyboardKey.f4 && !modified && _isDateCell) {
      unawaited(_pickDateCell());
      return KeyEventResult.handled;
    }
    if (!modified && _dateKey(event.character)) return KeyEventResult.handled;
    if (AppCommands.primaryHeld &&
        (key == LogicalKeyboardKey.enter ||
            key == LogicalKeyboardKey.numpadEnter ||
            key == LogicalKeyboardKey.keyS)) {
      // Ctrl+Enter / Ctrl+S belong to the form: it commits the pending
      // edit (or stops on an invalid value) before saving or posting.
      return KeyEventResult.ignored;
    }
    if (_isAltEnter(key)) {
      // Alt+Enter (⌥↵ on a Mac) is the action beside «Провести»
      // (`PlaceSlotKeys.post`), not an Enter of the cell. The typed value is
      // committed (the action runs on a copy of the document) and the key
      // passes on; an invalid value stops it here.
      return commitPendingEdit()
          ? KeyEventResult.ignored
          : KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.enter ||
        key == LogicalKeyboardKey.numpadEnter) {
      _commitByEnter();
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.tab) {
      _commitEdit(move: (0, shift ? -1 : 1));
      return KeyEventResult.handled;
    }
    if ((key == LogicalKeyboardKey.arrowDown ||
            key == LogicalKeyboardKey.arrowUp) &&
        AppCommands.commandKey &&
        keyboard.isMetaPressed) {
      // ⌘↑ / ⌘↓ in the field of a Mac: the start / the end of its text.
      return KeyEventResult.ignored;
    }
    if (key == LogicalKeyboardKey.arrowDown) {
      _commitEdit(move: (1, 0));
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.arrowUp) {
      _commitEdit(move: (-1, 0));
      return KeyEventResult.handled;
    }
    return KeyEventResult.ignored;
  }

  /// While a cell is edited, the key events of its text field bubble up to the
  /// grid, but they belong to the text field: a typed character must not
  /// restart the edit (that would keep only the last digit of «125»), Delete
  /// deletes a character and not the row, and ←/→/Home/End move the text
  /// cursor. The editor's own keys (Enter, Tab, Esc, ↑/↓) are handled in
  /// [_onEditorKey] before the event gets here; Ctrl shortcuts go on to the
  /// form.
  KeyEventResult _onKeyWhileEditing(KeyEvent event) {
    if (!_gridFocus.hasPrimaryFocus) return KeyEventResult.ignored;
    // The editor may not have taken the focus yet (a fast second key right
    // after the one that opened it, «3⏎» within one frame). Its keys then act
    // as in the editor, and a character is kept instead of being lost.
    final editorKey = _onEditorKey(_gridFocus, event);
    if (editorKey == KeyEventResult.handled) return editorKey;
    final ch = event.character;
    final keyboard = HardwareKeyboard.instance;
    if (!_printable(ch) ||
        keyboard.isControlPressed ||
        keyboard.isAltPressed ||
        keyboard.isMetaPressed) {
      return KeyEventResult.ignored;
    }
    _editController.value = typedInto(_editController.value, ch!);
    // Not before the frame of the editor: on a slow computer «3721» typed after
    // Enter in a date can arrive within one frame, the second digit gives the
    // keyboard back to the date, and the browser types the rest there.
    if (_shownSession == _editSession) _editFocus.requestFocus();
    return KeyEventResult.handled;
  }
}

/// Whether after the «next» key of the screen keyboard a finger goes straight
/// into the editor of the cell of [f], the one moved to: the kinds the
/// keyboard types into (a text, a number, a date, the search of a reference).
/// An enum (its menu), a code (its picker) and a check box (a tap flips it)
/// wait for their own tap.
bool _typedByKeyboard(FieldMeta f) => switch (f.kind) {
  FieldKind.enum_ ||
  FieldKind.bool_ ||
  FieldKind.analytics ||
  FieldKind.costAddress ||
  FieldKind.analyticsSplit => false,
  FieldKind.string => f.codeOf == null,
  FieldKind.text ||
  FieldKind.int_ ||
  FieldKind.decimal ||
  FieldKind.amount ||
  FieldKind.qty ||
  FieldKind.price ||
  FieldKind.rate ||
  FieldKind.date ||
  FieldKind.ref ||
  FieldKind.account ||
  FieldKind.period ||
  FieldKind.composite => true,
};

/// The screen keyboard of the cell editor of [f] for a finger: digits (with
/// the separators a value of the kind needs) for a number, a date or a month,
/// and letters for the rest.
TextInputType _screenKeyboardOf(FieldMeta f) => switch (f.kind) {
  FieldKind.int_ => const TextInputType.numberWithOptions(signed: true),
  // Uses the digit keyboard: «25112026», «2511», «112026» are a date or a
  // month (`Fmt.parseDateInput`), and a browser gives `datetime` a keyboard
  // with all the letters.
  FieldKind.date || FieldKind.period => TextInputType.number,
  FieldKind.decimal ||
  FieldKind.amount ||
  FieldKind.qty ||
  FieldKind.price ||
  FieldKind.rate => const TextInputType.numberWithOptions(
    decimal: true,
    signed: true,
  ),
  FieldKind.string ||
  FieldKind.text ||
  FieldKind.bool_ ||
  FieldKind.enum_ ||
  FieldKind.ref ||
  FieldKind.account ||
  FieldKind.composite ||
  FieldKind.analytics ||
  FieldKind.costAddress ||
  FieldKind.analyticsSplit =>
    DigitCode.of(f) != null ? TextInputType.number : TextInputType.text,
};
