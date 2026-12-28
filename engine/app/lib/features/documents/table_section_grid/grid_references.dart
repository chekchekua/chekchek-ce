part of 'table_section_grid.dart';

/// A reference cell: the search as the user types, the picker, the card of the
/// chosen item.
extension _GridReferences on TableSectionGridState {
  /// Edits the reference cell as a search: the editor shows [text] and the list
  /// under the cell opens for it. If nothing is typed and the value of the cell
  /// is among the rows, the cursor is on it.
  void _startRefEdit(FieldMeta f, String text) {
    final current = _row < rows.length ? rows[_row][f.name] : null;
    _releaseOpen();
    _editController.value = TextEditingValue(
      text: text,
      selection: TextSelection.collapsed(offset: text.length),
    );
    _update(() {
      _editing = true;
      _cardOpen = true;
      _editSession++;
      _editError = null;
      _refField = f;
    });
    _suggest.open(
      context,
      (
        meta: f,
        org: widget.org,
        // Uses the same conditions as the picker of the cell: the header and
        // the row as they are right now.
        choice: () => _choiceFor(_row, f.name),
        dataIn: null,
      ),
      text,
      current: current,
    );
    _focusEditorOnceShown();
  }

  /// The text typed after Esc closed the list: it opens again.
  void _onRefTextChanged(String text) {
    final f = _refField;
    if (f == null || _suggest.isOpen || !_editing) return;
    _startRefEdit(f, text);
  }

  /// The list closed without a choice (Esc): the cell stays in edit mode and
  /// shows its old value, fully selected, so the next letter starts a new
  /// search and a second Esc leaves the cell.
  void _onSuggestClosed() {
    final f = _refField;
    if (f == null || !_editing || rows.isEmpty) return;
    final shown = displayFieldValue(f, rows[_row]);
    _editController.value = TextEditingValue(
      text: shown,
      selection: TextSelection(baseOffset: 0, extentOffset: shown.length),
    );
  }

  /// Ends the editing of a reference cell; the value is not touched.
  void _endRefEdit() {
    _refField = null;
    if (_suggest.isOpen) _suggest.close();
    _update(() {
      _editing = false;
      _editError = null;
    });
  }

  /// Puts a chosen list row into the cell; Enter or a click ([advance]) moves
  /// on to the next cell, as after the picker.
  void _chooseSuggestion(RefSuggestion choice, {required bool advance}) {
    final f = _refField;
    if (f == null) return;
    if (!_editing) return; // its row is gone
    final row = _row;
    _endRefEdit();
    if (!isSameChoice(choice.id, rows[row][f.name])) {
      _put(row, f.name, choice.id, repr: choice.display);
    }
    if (advance) _advanceAfterCommit();
    _gridFocus.requestFocus();
  }

  /// «Створити „текст“» (Ins in the list) opens the quick card of a new item.
  /// What is saved there goes into the cell and the cursor moves on. Esc in the
  /// card returns to the cell.
  Future<void> _createFromCell(String name) async {
    final f = _refField;
    if (f == null || _picking || !_editing) return;
    final row = _currentId;
    _endRefEdit();
    _picking = true;
    try {
      final saved = await _suggest.createItem(context, name);
      if (saved != null &&
          mounted &&
          _putPicked(
            row,
            f.name,
            saved.id,
            repr: saved.display,
            same: (_) => false,
          )) {
        _advanceAfterCommit();
      }
    } finally {
      _picking = false;
      if (mounted) _refocusAfterPicker();
    }
  }

  /// F4 or «Відкрити список» of the list: the full picker with the typed
  /// text.
  void _pickFromList(String query, {bool showAll = false}) {
    final f = _refField;
    if (f == null || !_editing) return;
    _endRefEdit();
    unawaited(_pickReference(f, query, showAll: showAll));
  }

  /// Shift+F4 in the current reference cell clears it, as Shift+F4 clears a
  /// header field, even while it is being searched; the cursor stays on it.
  /// Returns `false` if it is not a reference cell that can be changed.
  bool _clearRefCell() {
    if (rows.isEmpty || !_editable(_col)) return false;
    final f = _fieldAt(_row, _col);
    // A list (enum) that may be empty is cleared too, as «—» does in a list
    // field of the header (keyboard.md §4): a derived rate typed by hand is
    // cleared this way, and the server fills it again («Змінено вручну.
    // Очистіть поле…»).
    final clearableEnum = f.kind == FieldKind.enum_ && !f.required;
    if (f.kind != FieldKind.ref &&
        f.kind != FieldKind.account &&
        !clearableEnum) {
      return false;
    }
    if (_editing) {
      if (_refField == null) return false; // a text being typed keeps it
      _endRefEdit();
    }
    final value = rows[_row][f.name];
    if (value != null && '$value'.isNotEmpty) {
      _put(_row, f.name, null);
    }
    _gridFocus.requestFocus();
    return true;
  }

  /// Opens the chosen value of the current reference cell ([openChosen]), also
  /// in a read-only cell, for viewing. What is saved in the card (a new name)
  /// goes into the cell, and the keyboard returns to the cell. Returns `false`
  /// if the cell holds nothing that can be opened.
  bool _openChosenCell() {
    if (_picking || rows.isEmpty) return false;
    final f = _fieldAt(_row, _col);
    final id = rows[_row][f.name];
    final opened = _currentId;
    if (!opensChosen(context, f, id)) return false;
    _picking = true;
    unawaited(() async {
      try {
        final saved = await openChosen(context, f, '$id', org: widget.org);
        final row = opened == null ? -1 : _ids.indexOf(opened);
        if (saved != null &&
            mounted &&
            !widget.readOnly &&
            !f.readOnly &&
            saved.id == '$id' &&
            row >= 0 &&
            rows[row][f.name] == id) {
          final shown = chosenPresentation(context, f.refType!, saved);
          if (shown != displayFieldValue(f, rows[row])) {
            _put(row, f.name, id, repr: shown);
          }
        }
      } finally {
        _picking = false;
        if (mounted) _refocusAfterPicker();
      }
    }());
    return true;
  }

  /// Handles keys in a reference cell being edited. An open list takes its own
  /// keys first ([RefSuggestController.handleKey]). With the list closed (after
  /// Esc), Enter, Tab and ↑ ↓ leave the cell unchanged, Esc leaves it, F4 opens
  /// the picker and Alt+↓ opens the list again. Shift+F4 clears the cell
  /// whether or not the list is open.
  KeyEventResult _onRefEditorKey(KeyEvent event) {
    final key = event.logicalKey;
    final hw = HardwareKeyboard.instance;
    final back = hw.isShiftPressed;
    if (event is KeyDownEvent && _isClearKey(event) && _clearRefCell()) {
      return KeyEventResult.handled;
    }
    if (_suggest.isOpen) {
      final result = _suggest.handleKey(event);
      if (key == LogicalKeyboardKey.tab && result != null) {
        if (_editing) {
          // No match taken: the list is closed, the cell is left as is.
          _commitEdit(move: (0, back ? -1 : 1));
        } else {
          final next = _nextEditable(_row, _col, backwards: back);
          if (next != null) _select(next.$1, next.$2);
          _gridFocus.requestFocus();
        }
        return KeyEventResult.handled;
      }
      if (result != null) return result;
      return KeyEventResult.ignored;
    }
    final modified = hw.isControlPressed || hw.isAltPressed || hw.isMetaPressed;
    if (key == LogicalKeyboardKey.arrowDown && hw.isAltPressed) {
      _startRefEdit(_refField!, '');
      return KeyEventResult.handled;
    }
    if (modified) return KeyEventResult.ignored;
    if (key == LogicalKeyboardKey.escape) {
      _cancelEdit();
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.f4 && !back) {
      final f = _refField!;
      final typed = _editController.text.trim();
      final shown = displayFieldValue(f, rows[_row]);
      _pickFromList(typed == shown ? '' : typed);
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.enter ||
        key == LogicalKeyboardKey.numpadEnter) {
      _commitByEnter();
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.tab) {
      _commitEdit(move: (0, back ? -1 : 1));
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.arrowDown) {
      _commitEdit(move: (1, 0));
      return KeyEventResult.handled;
    }
    if (key == LogicalKeyboardKey.arrowUp) {
      _commitEdit(move: (-1, 0));
      return KeyEventResult.handled;
    }
    // Ins belongs to the cell being edited: it adds no row.
    if (AppCommands.isCreate(event)) return KeyEventResult.handled;
    return KeyEventResult.ignored;
  }

  Future<void> _pickReference(
    FieldMeta f,
    String initialSearch, {
    bool showAll = false,
  }) async {
    if (_picking) return;
    _picking = true;
    // Opened without typing: on the value of the cell; Enter on it keeps
    // the value and the row is not recalculated.
    final value = rows[_row][f.name];
    final row = _currentId;
    final current = initialSearch.isEmpty && value != null && '$value' != ''
        ? '$value'
        : null;
    try {
      if (f.kind == FieldKind.account) {
        final acc = await pickAccount(
          context,
          initialSearch: initialSearch,
          choice: _choiceFor(_row, f.name),
          current: current,
        );
        if (acc != null &&
            mounted &&
            _putPicked(
              row,
              f.name,
              acc.code,
              repr: acc.name,
              same: (current) => isSameChoice(acc.code, current),
            )) {
          _advanceAfterCommit();
        }
      } else if (f.refType != null) {
        final choice = await pickReference(
          context,
          refType: f.refType!,
          refKind: f.refKind,
          org: widget.org,
          initialSearch: initialSearch,
          choice: _choiceFor(_row, f.name),
          current: current,
          openRefused: RefAccessScope.peek(context).openRefusal(f.refType),
          withGroups: f.choosesGroups,
          createsGroup: f.choosesOnlyGroups,
          showAll: showAll,
        );
        if (choice != null &&
            mounted &&
            _putPicked(
              row,
              f.name,
              choice.id,
              repr: choice.display,
              same: (current) => isSameChoice(choice.id, current),
            )) {
          _advanceAfterCommit();
        }
      }
    } finally {
      _picking = false;
      if (mounted) _refocusAfterPicker();
    }
  }

  /// After a cell's picker (a reference, a code, a date, a month, an enum)
  /// closes, the keyboard returns to the grid: to the next cell after a choice
  /// (quick entry «Номенклатура → Кількість») or to the same cell after Esc, so
  /// Tab / Shift+Tab continue from cell to cell. Focus is requested again after
  /// the frame, because the closing route gives focus back to the page then,
  /// and it must land here, not on the table area around the grid.
  void _refocusAfterPicker() {
    _gridFocus.requestFocus();
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (mounted && !_editing && !_gridFocus.hasPrimaryFocus) {
        final route = ModalRoute.of(context);
        if (route == null || route.isCurrent) _gridFocus.requestFocus();
      }
    });
  }

  /// «…» of the current reference cell in the touch mode opens the picker
  /// ([_pickByTouch]); it is `action:cell-pick` in the semantics tree. It sits
  /// beside the node of the cell, as «?» does, so the cell still reports only
  /// its value. While the list under the cell is open, pressing it does not
  /// count as a tap outside the editor: the typed search goes to the picker.
  Widget _refPickButton() {
    final button = withSemanticsId(
      'action:cell-pick',
      DsGridCellButton(
        key: const Key('grid-cell-pick'),
        tooltip: 'Вибрати',
        icon: Icons.more_horiz,
        onPressed: _pickByTouch,
      ),
    );
    return _refField == null
        ? button
        : TapRegion(groupId: _suggest.tapGroup, child: button);
  }
}

bool _isOpenChosenKey(KeyEvent event) {
  final hw = HardwareKeyboard.instance;
  return event.logicalKey == LogicalKeyboardKey.f4 &&
      hw.isControlPressed &&
      hw.isShiftPressed &&
      !hw.isAltPressed &&
      !hw.isMetaPressed;
}

bool _isClearKey(KeyEvent event) {
  final hw = HardwareKeyboard.instance;
  return event.logicalKey == LogicalKeyboardKey.f4 &&
      hw.isShiftPressed &&
      !hw.isControlPressed &&
      !hw.isAltPressed &&
      !hw.isMetaPressed;
}
