part of 'table_section_grid.dart';

/// The grid under a finger.
extension _GridTouch on TableSectionGridState {
  /// Whether the user is currently working with a finger. In a callback, this
  /// is the mode of the press that called it.
  bool _byTouch(BuildContext context) =>
      InputModeScope.of(context) == InputMode.touch;

  /// Handles a finger lifted from the cell of row [r], column [c]. The press
  /// made the cell current, and its editor opens immediately, as on a double
  /// click with the mouse or on Enter or F2 with the keys. A reference shows
  /// the list under the cell with an empty search, filled or not (its «…» opens
  /// the picker); an enum shows its menu and a code its picker; a check box
  /// flips; the rest open the text editor with the value selected. A cell that
  /// cannot be edited only becomes current.
  void _touchCell(int r, int c) {
    if (rows.isEmpty || r >= rows.length || c >= fields.length) return;
    if (_editing && _isCurrent(r) && c == _col) return; // its editor has it
    if (_picking) return;
    if (_editing) _commitEdit(refocus: false);
    if (!_isCurrent(r) || c != _col) _select(r, c);
    _gridFocus.requestFocus();
    if (_editableAt(r, c)) _openByTouch(_fieldAt(r, c));
  }

  /// The editor of the current cell of [f] for a finger: the list under a
  /// reference, what Enter opens for the rest.
  void _openByTouch(FieldMeta f) {
    if (f.kind == FieldKind.ref || f.kind == FieldKind.account) {
      _startRefEdit(f, '');
    } else {
      unawaited(_startEdit());
    }
  }

  /// Handles a finger lifted from «№» of row [r]: the row becomes current in
  /// the same column, without an editor (or screen keyboard), for the row
  /// buttons of the form (copy, remove, up, down).
  void _touchRowNumber(int r) {
    if (r >= rows.length) return;
    if (_editing) _commitEdit(refocus: false);
    _select(r, _col);
    _gridFocus.requestFocus();
  }

  /// «…» of a reference cell for a finger opens the picker: with the text typed
  /// in the cell if its list is open (as F4 does there), otherwise on the value
  /// of the cell.
  void _pickByTouch() {
    final f = _refField;
    if (f != null && _editing && rows.isNotEmpty) {
      final typed = _editController.text.trim();
      final shown = displayFieldValue(f, rows[_row]);
      _pickFromList(typed == shown ? '' : typed);
      return;
    }
    if (_editing) _commitEdit(refocus: false);
    unawaited(_startEdit(picker: true));
  }
}
