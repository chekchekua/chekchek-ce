import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart' show ProviderScope;
import 'package:material_ui/material_ui.dart';

import 'package:flutter/foundation.dart' show listEquals;
import 'package:flutter/gestures.dart' show kTouchSlop;
import 'package:flutter/rendering.dart' show RenderAbstractViewport;

import '../../../core/format/digit_code.dart';
import '../../../core/format/formatters.dart';
import '../../../core/format/period.dart';
import '../../../core/format/shared_start.dart';
import '../../../core/json.dart';
import '../../../core/models/models.dart';
import '../../../core/providers.dart';
import '../../../core/row_match.dart';
import '../../../core/storage/key_value_store.dart';
import '../../../core/ui/actions/app_commands.dart';
import '../../../core/ui/async_view/async_view.dart';
import '../../../core/ui/catalog_columns.dart' show columnSampleOf, roleOfField;
import '../../../core/ui/data_display.dart';
import '../../../core/ui/dense_table/dense_table.dart';
import '../../../core/ui/ds/ds.dart';
import '../../../core/ui/editor_pause.dart';
import '../../../core/ui/error_view/error_view.dart';
import '../../../core/ui/fields/field_editor/field_editor.dart';
import '../../../core/ui/input_mode/finger_long_press/finger_long_press.dart';
import '../../../core/ui/input_mode/menu_click/menu_click.dart';
import '../../../core/ui/input_mode/finger_tap/finger_tap.dart';
import '../../../core/ui/input_mode/input_mode.dart';
import '../../../core/ui/lazy_column/lazy_column.dart';
import '../../../core/ui/overflow_text/overflow_text.dart';
import '../../../core/ui/pickers/pickers.dart';
import '../../../core/ui/actions/action_menu/action_menu.dart';
import '../../../core/ui/table_selection/table_selection.dart';
import '../table_grid_source.dart';

part 'grid_cards.dart';
part 'grid_copying.dart';
part 'grid_editing.dart';
part 'grid_keys.dart';
part 'grid_pickers.dart';
part 'grid_references.dart';
part 'grid_rows.dart';
part 'grid_table.dart';
part 'grid_touch.dart';

/// [value] after [text] is typed into it the way a text field does: the text
/// replaces the selection (or is added at the end if there is no valid
/// selection), and the cursor ends up after it.
TextEditingValue typedInto(TextEditingValue value, String text) {
  final sel = value.selection.isValid
      ? value.selection
      : TextSelection.collapsed(offset: value.text.length);
  final next = value.text.replaceRange(sel.start, sel.end, text);
  return TextEditingValue(
    text: next,
    selection: TextSelection.collapsed(offset: sel.start + text.length),
  );
}

/// A dense editable grid for one tabular section of a document or one table
/// part of a catalog item ([TableGridSource]).
///
/// Navigation: arrows, Tab/Shift+Tab, Home/End. Editing: Enter/F2 or start
/// typing; Enter/Tab commit and move right, Esc cancels. A reference cell
/// behaves the same whether empty or filled, as a header field does: typing,
/// Enter, F2, Alt+↓, a double click or a tap opens the list under the cell
/// ([RefSuggestController]), with the value of a filled cell under the cursor.
/// «Відкрити список» there and F4 open the full picker, and Shift+F4 clears the
/// cell (as in any reference field in a grid). Catalog codes (`codeOf`) open a
/// picker (F4, Enter or typing); F4 in a date or month cell opens the calendar,
/// and `+` / `-` / `т` change a date as in a header field. Rows: Ins adds, F9
/// copies, Del removes, Ctrl+↑/↓ moves the row.
///
/// Touch mode (`InputModeScope`): tapping a cell starts its editor immediately
/// (the list under a reference cell with «…» beside it for the picker, the menu
/// of an enum, the calendar button of a date); tapping «№» only makes the row
/// current for the row buttons of the form. The «next» key of the screen
/// keyboard commits the cell and opens the next one. The behaviour of the mouse
/// and the keys is unchanged.
///
/// Explanations ([onExplain]): a cell whose value the server marks as explained
/// ([FieldStates.isCellExplained]: in the saved version, not changed since) has
/// a corner mark. The current cell shows «?» at its edge (a helper for the
/// mouse, `action:explain`), and Shift+F1 explains it.
///
/// Semantics: `table:<name>` on the grid, `table:<name>/<row>/field:<name>` on
/// every cell (rows from 0).
///
/// **Cards** ([layout]): a mode of the same grid; the rows, the cursor, the
/// editing, the keys, the editors and the semantics of the cells stay. Each row
/// is a collapsed [RowCard] ([cardSpecOf]: the title, the amount on the right,
/// «кількість × ціна», the number, an error mark). The current row expands into
/// a form: the same cells as in the table, each under its label, one below
/// another (two side by side on a wide card), with the row commands in the card
/// header. «Рядок» under the cards adds a row. [GridLayout.auto] shows cards in
/// a phone window; the user's choice is kept on the device ([layoutChoice]).
/// The grid owns the «Таблиця / Картки» switch ([GridLayoutToggle]) and keeps
/// it in one place on every screen: in the table, the right corner of the
/// column header, in its own space to the right of the last column
/// ([TableSectionGridState.layoutGutter]: the columns share the rest); with
/// cards, the end of the bar under the cards.
class TableSectionGrid extends StatefulWidget {
  const TableSectionGrid({
    super.key,
    required this.editor,
    required this.table,
    this.org,
    this.readOnly = false,
    this.accounts = const {},
    this.subcontoKinds = const {},
    this.onExplain,
    this.layout = GridLayout.auto,
    this.layoutChoice,
    this.marked = const {},
    this.onHeaderHeight,
  });

  /// The default layout of the rows ([GridLayout.auto]: cards in a phone
  /// window); a choice the user made for the table overrides it.
  final GridLayout layout;

  /// Called with the laid-out height of the grid header when it changes (a
  /// label that takes two lines): the host uses it to keep the table rows in
  /// view (`DsForm.tableInSightFor`).
  final ValueChanged<double>? onHeaderHeight;

  /// The layout chosen for this grid, passed by a host whose own layout depends
  /// on it (a phone form puts the cards into its single scroll). If `null`, the
  /// grid keeps its own choice under the name of its table ([layoutPrefsIdOf]).
  /// Either way the «Таблиця / Картки» switch belongs to the grid.
  final GridLayoutChoice? layoutChoice;

  /// The id under which the device keeps the layout of the tabular section
  /// [table]: shared by the table of the same name in every document.
  static String layoutPrefsIdOf(String table) => 'table.$table';

  /// The rows being edited: a `DocumentEditor` or a `CatalogTableSource`.
  final TableGridSource editor;
  final TableMeta table;

  /// The cells marked «changed here, not saved yet» by their paths
  /// (`goods[1].qty`; [GridCellMarks.assisted]): the values a module put
  /// into an open form, until it is saved.
  final Set<String> marked;
  final String? org;
  final bool readOnly;

  /// Chart of accounts for subconto columns whose type follows an account.
  final Map<String, AccountMeta> accounts;

  /// Analytics kinds (`meta.subcontoKinds`) resolving subconto codes to
  /// catalog types.
  final Map<String, SubcontoKind> subcontoKinds;

  /// Opens «Пояснення розрахунку» for the value of [field] in row [row]
  /// (Shift+F1, «?»); offered only in the cells the server marks as explained.
  /// `null` if the grid explains nothing (a table part of a catalog item).
  final void Function(int row, String field)? onExplain;

  @override
  State<TableSectionGrid> createState() => TableSectionGridState();
}

class TableSectionGridState extends State<TableSectionGrid> {
  final _gridFocus = FocusNode(debugLabel: 'table-grid');
  final _editFocus = GridEditorFocus(debugLabel: 'table-cell-editor');
  final _editController = TextEditingController();
  final _vScroll = ScrollController();
  final _hScroll = ScrollController();

  /// The number of the current row. It follows the row ([_follow]).
  int get _row {
    _follow();
    return _place;
  }

  /// The number and the id of the current row as of [_idsOf]; the id is `null`
  /// without rows and while [_rowGone].
  int _place = 0;
  int? _currentId;

  /// The row under the cursor was removed by an answer of the server, and the
  /// user has not chosen another one yet: no row is current, so what is typed
  /// next does not go into the row that took its place.
  bool _rowGone = false;

  /// The number of the current column. It follows the column when others come or
  /// go ([fields]).
  int get _col {
    fields;
    return _colPlace;
  }

  set _col(int value) => _colPlace = value;
  int _colPlace = 0;

  /// Whether a cell is being edited; an edit ends with its row ([_loseRow]).
  bool get _editing {
    _follow();
    return _typing;
  }

  set _editing(bool value) => _typing = value;
  bool _typing = false;
  String? _editError;
  bool _picking = false;

  /// The sequence number of the current cell edit: an action of the screen
  /// keyboard applies only to the edit whose editor sent it
  /// ([_onScreenKeyboardNext]).
  int _editSession = 0;

  /// The edit whose editor is on screen. Before its first frame, the editor's
  /// focus node still belongs to the field of the cell just left.
  int _shownSession = 0;

  /// The reference field of the cell being edited: its editor holds the search
  /// text of the list under the cell, not a value.
  FieldMeta? _refField;

  /// The list under a reference cell.
  late final _suggest = RefSuggestController(
    text: _editController,
    onChoose: _chooseSuggestion,
    onCreate: (name) => unawaited(_createFromCell(name)),
    onOpenPicker: _pickFromList,
    onClosed: _onSuggestClosed,
    // Enter in a list opened without typing leaves the cell as it is and the
    // cursor moves on, as Enter does in a cell with the list closed.
    onPass: () {
      if (mounted && _editing) _commitEdit(move: (0, 1));
    },
  );

  /// The grid columns: the fields of the table, except service fields
  /// (`hidden`) and those whose `visibleWhen` reads a header field and does not
  /// hold at the moment. A `visibleWhen` on a field of the same row is checked
  /// per row ([_fieldAt]). The parts of a split row are only shown here, not
  /// entered, so their column is there when a row has them. The column the user
  /// is in ([_heldField]) stays whatever the answer of the server says, so
  /// what she types goes nowhere else; it goes once she leaves it.
  List<FieldMeta> get fields {
    final header = widget.editor.formValues;
    final states = widget.editor.fieldStates;
    final now = rows;
    final cached = _fields;
    final held = _heldField;
    if (cached != null &&
        (_keptField == null || _keptField == held) &&
        identical(_fieldsHeader, header) &&
        identical(_fieldsRows, now) &&
        identical(_fieldsStates, states) &&
        identical(_fieldsTable, widget.table)) {
      return cached;
    }
    _fieldsHeader = header;
    _fieldsRows = now;
    _fieldsStates = states;
    _fieldsTable = widget.table;
    _keptField = null;
    _texts.clear();
    final shown = <FieldMeta>[];
    for (final f in widget.table.fields) {
      if (f.hidden) continue;
      if (!_hasPlace(f, header, now)) {
        if (f.name != held) continue;
        _keptField = held;
      }
      shown.add(f);
    }
    if (cached != null && _colPlace < cached.length) {
      // A column that comes or goes before the cursor does not move it to
      // another field.
      final at = shown.indexWhere((f) => f.name == cached[_colPlace].name);
      _colPlace = at >= 0
          ? at
          : _colPlace.clamp(0, math.max(0, shown.length - 1));
    }
    return _fields = shown;
  }

  /// The column under the cursor while the user types in it, chooses a value
  /// for it or has the keyboard on it.
  String? get _heldField {
    final columns = _fields;
    return columns != null && _colPlace < columns.length && _inUse
        ? columns[_colPlace].name
        : null;
  }

  /// Whether the column [f] has anything to show or to enter in [now].
  bool _hasPlace(FieldMeta f, JsonMap header, List<DocRow> now) =>
      switch (f.visibleWhen) {
        // The parts of a row are not entered in the table: the column shows the
        // ones a document came with.
        null when f.kind == FieldKind.analyticsSplit => now.any(
          (row) => row[f.name] != null,
        ),
        null => true,
        final c when _isRowCondition(c) => _appliesToSomeRow(f, c),
        final c => c.holdsIn(header),
      };

  /// Whether the column [f] with a condition [c] over the row has anything to
  /// show: a row that the condition holds in, or one that keeps a value. A
  /// column blank in every row only takes room («Роздрібна ціна» of a receipt
  /// into an ordinary warehouse). In a table without rows the column stays
  /// while the user decides the condition in the row, and is absent when only
  /// the program does.
  bool _appliesToSomeRow(FieldMeta f, Condition c) {
    if (rows.isEmpty) {
      return widget.table.fields.any(
        (d) => c.fields.contains(d.name) && !d.hidden && !d.readOnly,
      );
    }
    for (final (i, row) in rows.indexed) {
      if (_visibleInRow(f, i, row) || displayFieldValue(f, row).isNotEmpty) {
        return true;
      }
    }
    return false;
  }

  // Caches [fields] for the current header, rows, states and table; they are
  // immutable, so every edit yields a new object.
  List<FieldMeta>? _fields;

  /// The column of [_fields] that is there only because the user is in it.
  String? _keptField;
  Object? _fieldsHeader;
  Object? _fieldsRows;
  Object? _fieldsStates;
  TableMeta? _fieldsTable;

  // Caches [_shownTexts] by the name of the field, as long as [_fields].
  final Map<String, List<String>> _texts = {};

  // Caches [_sharedOf] by the name of the field for the current rows.
  final Map<String, Map<String, int>> _shared = {};
  Object? _sharedRows;

  bool _isRowCondition(Condition c) =>
      c.fields.any((name) => widget.table.fields.any((f) => f.name == name));

  /// What the form does with [f] in row [index]: the server's state of the
  /// cell (`fieldStates`: hidden, required, read-only) and the conditions of
  /// the field over [row] and the header.
  FieldView _viewAt(FieldMeta f, int index, DocRow row) => widget
      .editor
      .fieldStates
      .viewOfCell(widget.table, index, f, widget.editor.formValues, row);

  /// Whether [f] applies to [row]. A field hidden by a condition on the row or
  /// by the server is shown blank and cannot be edited.
  bool _visibleInRow(FieldMeta f, int index, DocRow row) =>
      _viewAt(f, index, row).visible;

  List<DocRow> get rows => widget.editor.rows(widget.table.name);
  String get tableName => widget.table.name;

  /// Whether the cell of row [r], column [c] has an explanation to open.
  bool isExplained(int r, int c) =>
      widget.onExplain != null &&
      c >= 0 &&
      c < fields.length &&
      r >= 0 &&
      r < rows.length &&
      widget.editor.fieldStates.isCellExplained(tableName, r, fields[c].name);

  /// Shift+F1 / «?» on the current cell: its explanation, when it has one.
  bool explainCurrent() {
    final explain = widget.onExplain;
    if (explain == null || !isExplained(_row, _col) || _rowGone) return false;
    explain(_row, fields[_col].name);
    return true;
  }

  /// The node of the cell in the semantics tree:
  /// `table:<name>/<row>/field:<name>`.
  String _cellId(int r, int c) =>
      'table:$tableName/$r/field:${c < fields.length ? fields[c].name : c}';

  /// Current cell (row, column) — exposed for tests and the form toolbar.
  (int, int) get selection => (_row, _col);
  bool get isEditing => _editing;

  /// The cell being typed (`goods[1].qty`), including one that stepped aside
  /// while the keyboard is in a panel, or `null` if none is. Its text belongs
  /// to the grid until committed, and a module's change does not overwrite it.
  String? get editingPath => _editing && _col < fields.length
      ? '$tableName[$_row].${fields[_col].name}'
      : null;

  /// Rebuilds after [change]; the parts of the grid call it ([setState] is for
  /// the class itself).
  void _update(VoidCallback change) => setState(change);

  @override
  void initState() {
    super.initState();
    _editFocus.addListener(() {
      if (!_editFocus.hasFocus && _editing && !_paused) {
        _commitEdit(refocus: false);
      }
    });
    EditorPause.register(_gridFocus, _stepAside);
    EditorPause.register(_editFocus, _stepAside);
  }

  /// The keyboard is temporarily in a module's panel
  /// (`core/ui/editor_pause.dart`). A cell being typed (a value, or a reference
  /// search with its list) stays in its edit, uncommitted, and comes back as it
  /// was («12», the panel, Esc, «3» gives «123»). An edit that the first digit
  /// has just started also stays, although its editor takes focus only after
  /// its frame and the panel's key arrived in between.
  bool _paused = false;

  PausedEditor _stepAside() {
    final editing = _editing;
    final kept = _editController.value;
    _paused = editing;
    return PausedEditor(
      comeBack: () {
        _paused = false;
        if (!mounted) return;
        if (!_editing) {
          _gridFocus.requestFocus();
          return;
        }
        _editFocus.requestFocus();
        // After the editor has taken the focus (and selected all of itself).
        scheduleMicrotask(() {
          if (!mounted || !_editFocus.hasFocus) return;
          if (_editController.text == kept.text && kept.selection.isValid) {
            _editController.selection = kept.selection;
          }
        });
      },
      giveUp: () {
        if (!_paused) return;
        _paused = false;
        if (mounted && _editing && !_editFocus.hasFocus) {
          _commitEdit(refocus: false);
        }
      },
    );
  }

  // --- layout ---------------------------------------------------------------

  GridLayoutChoice? _ownChoice;

  /// The layout chosen for the grid: the host's
  /// ([TableSectionGrid.layoutChoice]) or the grid's own, kept on the device.
  GridLayoutChoice get layoutChoice =>
      widget.layoutChoice ??
      (_ownChoice ??= GridLayoutChoice(
        prefsId: TableSectionGrid.layoutPrefsIdOf(widget.table.name),
        store: _store,
        initial: widget.layout,
      ));

  KeyValueStore? get _store {
    try {
      return ProviderScope.containerOf(
        context,
        listen: false,
      ).read(keyValueStoreProvider);
    } on Object {
      return null; // a bare widget test: the choice lives with the grid
    }
  }

  /// Whether the rows are drawn as cards now.
  bool get showsCards => _cards;
  bool _cards = false;
  bool _laidOut = false;
  bool _listening = false;

  /// Whether the cards have their own box to scroll in. `false` if they sit in
  /// the page scroll at full height (the single scroll of a phone form,
  /// `FormBody.restGrows`).
  bool _cardsBounded = true;

  /// Whether the card of the current row is expanded. It is not until the user
  /// goes to the rows (a tap on a card, a key, an edit, a new row, the first
  /// error), so on a phone a document opens as a short list of cards. Tapping
  /// the header of the expanded card collapses it.
  bool get cardOpen => _cardOpen;
  bool _cardOpen = false;

  /// Handles a tap on the header of the expanded card: the card collapses and
  /// an open edit is written.
  void _collapseCard() {
    if (_editing) _commitEdit(refocus: false);
    setState(() => _cardOpen = false);
    _gridFocus.requestFocus();
  }

  /// The user picked a layout: an open edit is written first, as before a row
  /// command, because the cell is redrawn in the other layout.
  void _onLayoutChosen() => _commitBeforeRowAction();

  /// Determines the current layout from the choice and the window width. A
  /// switch keeps the current cell in view.
  void _resolveLayout(BuildContext context) {
    if (!_listening) {
      _listening = true;
      layoutChoice.addListener(_onLayoutChosen);
    }
    final cards =
        layoutChoice.resolve(MediaQuery.sizeOf(context).width) ==
        GridLayout.cards;
    if (cards != _cards && _laidOut) {
      WidgetsBinding.instance.addPostFrameCallback((_) {
        if (!mounted) return;
        _ensureVisible(_row);
        _ensureColumnVisible(_col);
      });
    }
    _cards = cards;
    _laidOut = true;
  }

  @override
  void dispose() {
    _openTimer?.cancel();
    _settleTimer?.cancel();
    if (_listening) layoutChoice.removeListener(_onLayoutChosen);
    _ownChoice?.dispose();
    EditorPause.unregister(_gridFocus, _stepAside);
    EditorPause.unregister(_editFocus, _stepAside);
    _gridFocus.dispose();
    _editFocus.dispose();
    _suggest.dispose();
    _editController.dispose();
    _vScroll.dispose();
    _hScroll.dispose();
    super.dispose();
  }

  /// Field of [col] resolved for [row] (subconto types follow the account;
  /// a field the row's condition hides is read-only).
  FieldMeta _fieldAt(int row, int col) {
    final f = fields[col];
    if (row < 0 || row >= rows.length) return f;
    final r = rows[row];
    final view = _viewAt(f, row, r);
    if (!view.visible) return view.meta.copyWith(readOnly: true);
    if (f.subcontoOf == null) return view.meta;
    return view.meta.resolveFor(r, widget.accounts, widget.subcontoKinds);
  }

  /// Context of the choice parameters of the cell (row [row], field
  /// [field]): the server filters the picker by the header and this row.
  ChoiceRequest _choiceFor(int row, String field) =>
      widget.editor.choiceFor(tableName, row, field);

  bool _editableAt(int row, int col) =>
      !widget.readOnly &&
      col >= 0 &&
      col < fields.length &&
      !_fieldAt(row, col).readOnly &&
      // A block left whole, such as «Розподіл» of a split row, is edited
      // through the fields of its types or the row's «Розподілити…» dialog, not
      // the cell, so Tab and Enter do not stop at it.
      !_fieldAt(row, col).kind.isShownOnly;

  bool _editable(int col) => _editableAt(_row, col);

  void focusGrid() => _gridFocus.requestFocus();

  /// The row and column of the cell under the cursor while the grid or a cell
  /// editor has the keyboard; `null` when the keyboard is elsewhere. When a
  /// document's first save opens it at its own address, the form returns the
  /// keyboard to that cell ([focusCell]).
  (int, String)? get focusedCell {
    final columns = fields;
    if (columns.isEmpty || !(_gridFocus.hasFocus || _editFocus.hasFocus)) {
      return null;
    }
    if (!_isCurrent(_row)) return null;
    return (_row, columns[_col.clamp(0, columns.length - 1)].name);
  }

  /// Focuses the cell of [row] in column [field] (the first column if the error
  /// is about the whole row), for the first error after a failed save. With
  /// [reveal], the rows scroll to it smoothly ([DsDuration.scroll]; immediately
  /// if system animations are off; request u6-cell-attention п. 1); a cursor
  /// moved by keys stays instant. The keyboard is in the grid immediately
  /// either way.
  void focusCell(int row, String? field, {bool reveal = false}) {
    final col = fields.indexWhere((f) => f.name == field);
    _select(row, col < 0 ? 0 : col, smooth: reveal);
    focusGrid();
  }

  /// With [smooth], the rows scroll to the cell smoothly (the way to an error).
  void _select(int row, int col, {bool smooth = false}) {
    final ids = _ids;
    final r = rows.isEmpty ? 0 : row.clamp(0, rows.length - 1);
    final c = fields.isEmpty ? 0 : col.clamp(0, fields.length - 1);
    setState(() {
      _place = r;
      _currentId = ids.isEmpty ? null : ids[r];
      _rowGone = false;
      _col = c;
      _cardOpen = true;
    });
    _ensureVisible(r, smooth: smooth);
    _ensureColumnVisible(c);
  }

  /// The width of each column, as the last layout placed them.
  List<double> _colWidths = const [];

  /// The cells that stay in view, «№» being the first ([GridSticky]).
  GridSticky _sticky = GridSticky.none;

  /// Scrolls the columns sideways so that column [c] is fully visible between
  /// the ones that stay in view: in a table part wider than the window the
  /// cursor can land on a partly shown column. The first column brings «№» into
  /// view with it.
  void _ensureColumnVisible(int c) {
    if (!_hScroll.hasClients || c < 0 || c >= _colWidths.length) return;
    final pos = _hScroll.position;
    final to = c == 0 ? 0.0 : _sticky.offsetShowing(c + 1, pos.pixels);
    if (to != pos.pixels) {
      _hScroll.jumpTo(to.clamp(0.0, pos.maxScrollExtent));
    }
  }

  void _ensureVisible(int r, {bool smooth = false}) {
    if (_cards) return _revealCard(r, smooth: smooth);
    if (!_vScroll.hasClients) return;
    final top = r * DsGrid.rowHeight;
    final pos = _vScroll.position;
    double? to;
    if (top < pos.pixels) {
      to = top;
    } else if (top + DsGrid.rowHeight > pos.pixels + pos.viewportDimension) {
      to = math.min(
        pos.maxScrollExtent,
        top + DsGrid.rowHeight - pos.viewportDimension,
      );
    }
    if (to == null) return;
    final duration = smooth ? RowCardMotion.scrollTime(context) : Duration.zero;
    if (duration == Duration.zero) {
      _vScroll.jumpTo(to);
    } else {
      unawaited(
        _vScroll.animateTo(
          to,
          duration: duration,
          curve: RowCardMotion.scrollCurve,
        ),
      );
    }
  }

  /// Whether Tab / Enter stop at the cell: it must be editable and not a
  /// calculated column that the metadata marks `skipOnTab` («Номенклатура →
  /// Кількість → Ціна → наступний рядок»).
  bool _stopAt(int row, int col) =>
      _editableAt(row, col) && !fields[col].skipOnTab;

  /// Next cell after (row, col) in reading order where Tab stops, or
  /// `null`.
  (int, int)? _nextEditable(int row, int col, {bool backwards = false}) {
    var r = row;
    var c = col;
    for (
      var guard = 0;
      guard < (rows.length + 1) * (fields.length + 1);
      guard++
    ) {
      c += backwards ? -1 : 1;
      if (c >= fields.length) {
        c = 0;
        r++;
      } else if (c < 0) {
        c = fields.length - 1;
        r--;
      }
      if (r < 0 || r >= rows.length) return null;
      if (_stopAt(r, c)) return (r, c);
    }
    return null;
  }

  // --- row operations ----------------------------------------------------------

  /// When a row button of the form is pressed while a cell is edited (a tap
  /// keeps the editor open, whereas a mouse click closes it), the typed value
  /// goes into its row first, so the row that is copied, removed or moved is
  /// the one the editor was in.
  void _commitBeforeRowAction() {
    if (_editing) _commitEdit(refocus: false);
  }

  // --- the motion of the cards ---------------------------------------------
  //
  // The card layout shows what happens to the rows: a removed card folds away,
  // a new one grows in its place, and only then does the newly current card
  // open, with a smooth scroll to it ([RowCardMotion]: its durations and
  // curves). The rows, the cursor and the keys change immediately: Ins, Del and
  // typing never wait for an animation, and a key that edits the current row
  // opens its card immediately.

  /// A stable id for every row of the table, so that a card keeps its element
  /// (and its animation) as the rows around it come and go, and the cursor and
  /// the edit stay on theirs. After a change made by other means (an answer of
  /// the server, a command, a reload) a row keeps its id if it is still there
  /// ([matchRows]).
  List<int> _rowIds = const [];
  int _nextId = 0;

  /// The rows [_rowIds] are of; `null` before the first look.
  List<DocRow>? _idsOf;

  /// The grid itself changes the rows now ([_changeRows]).
  bool _changingRows = false;

  /// [_rowIds] for the current rows, as a mutable list.
  List<int> get _ids {
    _follow();
    return List.of(_rowIds);
  }

  /// The card of a just-removed row, which folds away at its position [at].
  ({int at, DocRow row, int id})? _leaving;

  /// The id of the just-added row, whose card grows in at its position.
  int? _arrived;

  /// The current card stays folded while a card comes or goes.
  bool _openHeld = false;
  Timer? _openTimer;

  /// Adds a row with [add], which returns its number: its card grows in, then
  /// the current card opens. Returns the number, negative if none was added.
  int _arrive(int Function() add) {
    final ids = _ids;
    final id = ++_nextId;
    final index = _changeRows(
      add,
      (at) => at < 0 ? ids : (ids..insert(at.clamp(0, ids.length), id)),
    );
    if (_cards && index >= 0) {
      _arrived = id;
      _holdOpen(RowCardMotion.arriveTime(context));
    }
    return index;
  }

  /// Keeps the current card folded for [wait], then opens it and scrolls to it
  /// smoothly. A key that edits it opens it immediately ([_releaseOpen]).
  void _holdOpen(Duration wait) {
    _openTimer?.cancel();
    if (wait == Duration.zero) {
      _openHeld = false;
      return;
    }
    _openHeld = true;
    _openTimer = Timer(wait, () {
      if (!mounted || !_openHeld) return;
      setState(() => _openHeld = false);
      _revealCard(_row, smooth: true);
    });
  }

  /// Opens the current card immediately because an edit has started in it.
  void _releaseOpen() {
    _openTimer?.cancel();
    _openHeld = false;
  }

  /// Whether the card of row [r] is currently drawn expanded (for tests and
  /// harnesses: during an animation the cards are at other positions).
  bool cardExpandedNow(int r) => _expandedNow(r);

  /// Whether the card of row [r] is drawn expanded now.
  bool _expandedNow(int r) =>
      _isCurrent(r) && _cardOpen && (!_openHeld || _editing);

  /// Whether [r] is the current row; none is while [_rowGone].
  bool _isCurrent(int r) => r == _row && !_rowGone;

  void addRow() {
    if (widget.readOnly) return;
    _commitBeforeRowAction();
    // Without a current row, in the place of the one gone.
    final at = rows.isEmpty || _rowGone ? _row : _row + 1;
    final index = _arrive(() => widget.editor.addRow(tableName, at: at));
    final firstEditable = List.generate(
      fields.length,
      (i) => i,
    ).firstWhere((c) => _stopAt(index, c), orElse: () => 0);
    _select(index, firstEditable);
    _gridFocus.requestFocus();
  }

  /// F9: copies the current row right below it and puts the cursor on the copy
  /// in the same column (as in BAS).
  void copyRow() {
    if (widget.readOnly || rows.isEmpty || _refusedWithoutRow()) return;
    _commitBeforeRowAction();
    final from = _row;
    final index = _arrive(() => widget.editor.copyRow(tableName, from));
    if (index < 0) return;
    _select(index, _col);
    _gridFocus.requestFocus();
  }

  void removeRow() {
    if (widget.readOnly || rows.isEmpty || _refusedWithoutRow()) return;
    _commitBeforeRowAction();
    final ids = _ids;
    final at = _row;
    final gone = _cards ? Map<String, Object?>.of(rows[at]) : null;
    _changeRows(
      () => widget.editor.removeRow(tableName, at),
      (_) => ids..removeAt(at),
    );
    if (gone != null) {
      // The card of the removed row folds away at its place; the card that took
      // its place opens only then.
      _leaving = (at: at, row: gone, id: ++_nextId);
      _holdOpen(RowCardMotion.leaveTime(context));
    }
    _select(at, _col);
  }

  void moveRow(int delta) {
    if (widget.readOnly || _refusedWithoutRow()) return;
    _commitBeforeRowAction();
    final from = _row;
    final to = from + delta;
    if (to < 0 || to >= rows.length) return;
    final ids = _ids;
    _changeRows(
      () => widget.editor.moveRow(tableName, from, to),
      (_) => ids..insert(to, ids.removeAt(from)),
    );
    _select(to, _col);
  }

  // --- editing -------------------------------------------------------------------

  // --- the list under a reference cell --------------------------------------

  /// The choice of an enum value; the current one is marked ✓ and focused, so
  /// Enter keeps it. Letters typed on an enum cell choose its value as in BAS,
  /// picking the variant whose label starts with them («7» — «7 %», «зим» —
  /// «Зимовий»), and the cursor stays. If no label starts so, the user is told
  /// rather than left guessing (no typed character is lost).
  final _enumTyping = TypeAhead();

  /// The «—» option of the menu of an enum cell ([_pickEnum]): no value.
  static const _noEnumValue = '';

  /// Writes an open cell edit into the document before a form action
  /// (save, post, close). Returns `false` when the typed text is invalid:
  /// the editor then stays open with the error, and the action must not
  /// proceed with the old value.
  bool commitPendingEdit() {
    if (!_editing) return true;
    final ok = _commitEdit(refocus: false, keepInvalid: true);
    if (!ok) {
      showErrorSnack(
        context,
        UserError(
          '${_editError ?? 'Некоректне значення'}. '
          'Виправте значення клітинки або '
          '${AppCommands.withKey(context, 'скасуйте редагування', AppCommands.back)}.',
        ),
      );
      _editFocus.requestFocus();
    }
    return ok;
  }

  /// Drops an open cell edit (the form re-reads the document).
  void cancelPendingEdit() {
    if (_editing) _cancelEdit();
  }

  // --- touch --------------------------------------------------------------
  //
  // What a finger does, independent of where the cells are: a row layout (the
  // table, a card of the row) calls these from its [FingerTap]s.

  /// F4 opens the picker of the cell.
  static const _pickerKey = SingleActivator(LogicalKeyboardKey.f4);

  // --- layout ----------------------------------------------------------------------

  /// The measured widths and the label widths of the columns, by index;
  /// cleared when the fields or the scale of the text change.
  final Map<int, double> _measured = {};
  final Map<int, double> _needs = {};
  final Map<String, double> _labelWidths = {};
  final Map<String, double> _oneLineWidths = {};
  Object? _measuredFor;

  /// Current height of the header: its labels on one line, or two when one does
  /// not fit its column ([GridStyle.headerHeightOf]).
  double _headerHeight = DsGrid.headerHeight;

  /// Current height of the header: one line or two.
  double get headerHeight => _headerHeight;

  @override
  Widget build(BuildContext context) {
    final gridStyle = GridStyle.of(context);
    final errors = widget.editor.fieldErrors;
    _drawRange();
    // One focus node and one state for both layouts: switching them keeps
    // the cursor, the edit and the keyboard.
    final grid = Focus(
      focusNode: _gridFocus,
      onKeyEvent: _onGridKey,
      child: ListenableBuilder(
        listenable: layoutChoice,
        builder: (context, _) => ListenableBuilder(
          listenable: _gridFocus,
          builder: (context, _) {
            _resolveLayout(context);
            if (_cards) return _cardsView(context, errors);
            return _tableView(gridStyle, errors);
          },
        ),
      ),
    );
    return Semantics(
      identifier: 'table:$tableName',
      container: true,
      explicitChildNodes: true,
      child: grid,
    );
  }

  /// The space for the «Таблиця / Картки» switch right of the last column of
  /// the table: a button-sized square, not taken from any column.
  static const layoutGutter = DsSize.control;

  /// The header of column [c] as shown, with « *» if the column is required by
  /// the metadata or by the server's state of the object
  /// (`fieldStates.<table>/<row>/<field>.required`).
  String columnLabel(int c) {
    final f = fields[c];
    final required = widget.editor.fieldStates.isColumnRequired(
      widget.table,
      f,
      widget.editor.formValues,
    );
    return required ? '${f.label} *' : f.label;
  }

  /// A finger down on a cell, not yet lifted: the cell is pressed at its
  /// lift, unless the finger moves further than a tap may first.
  ({int pointer, Offset where})? _finger;

  /// The marks of the cell of row [r], column [c] ([GridCellMarks]), one set
  /// for the table cell and the field of the expanded card; «заповніть» appears
  /// only on the current row. [active]: the grid has the keyboard (the cursor
  /// frame); [errors]: the errors of the last check (by default, `fieldErrors`
  /// of the source).
  GridCellMarks marksOf(
    int r,
    int c, {
    required bool active,
    Map<String, String>? errors,
  }) {
    if (r < 0 || r >= rows.length || c < 0 || c >= fields.length) {
      return GridCellMarks.none;
    }
    final row = rows[r];
    final f = _fieldAt(r, c);
    final isCurrent = _isCurrent(r) && c == _col;
    final editing = isCurrent && _editing;
    final editable = _editableAt(r, c);
    final value = row[f.name];
    return GridCellMarks(
      cursor: isCurrent && active,
      error: (errors ?? widget.editor.fieldErrors)['$tableName[$r].${f.name}'],
      // Says why the cell has its state, in the server's words (`fieldStates`:
      // «Змінено вручну…» of a derived value typed by hand).
      note: editing ? null : _viewAt(fields[c], r, row).hint,
      invalid: isCurrent && _editError != null,
      // Shows «заповніть» on the current row only: the row being filled says
      // what it still needs, and the other rows stay calm (framing every cell
      // of a few new rows would turn the table into a patchwork). The cards do
      // the same, as only the expanded card of the current row shows its
      // fields. A failed save frames every empty cell anyway.
      requiredEmpty:
          _isCurrent(r) &&
          editable &&
          !editing &&
          f.required &&
          f.kind != FieldKind.bool_ &&
          (value == null || '$value'.isEmpty),
      explained: !editing && isExplained(r, c),
      readOnly: f.readOnly,
      assisted: widget.marked.contains('$tableName[$r].${f.name}'),
    );
  }

  // --- copying ------------------------------------------------------

  /// The range selected beyond the cursor (Shift+arrows, Shift+click, a
  /// drag of the mouse, «№», Ctrl+A): what Ctrl+C copies.
  final _range = TableSelectionModel();

  /// The selected range; `null` if only the cell under the cursor is selected.
  TableSelection? get range => _range.value;

  /// Ctrl+C (with [headers], Ctrl+Shift+C): copies the range or the current
  /// cell to the clipboard as TSV.
  Future<void> copySelection({bool headers = false}) async {
    final range = _range.rangeOr(_cursor, rows.length, fields.length);
    if (range == null) return;
    await _copy(
      range.rows,
      range.columns,
      headers: headers,
      wholeRows: _range.value?.wholeRows ?? false,
    );
  }

  /// «Копіювати рядок»: copies the row [r] with every column, and with
  /// [headers] the header line above it (the menu of a card, which has no
  /// range).
  Future<void> copyRowCells(int r, {bool headers = false}) =>
      _copy([r], _allColumns, headers: headers, wholeRows: true);

  /// «Копіювати таблицю»: copies every row with every column and the header
  /// line, the same as Ctrl+A and Ctrl+Shift+C give; the selection and the
  /// cursor stay.
  Future<void> copyTable() async {
    if (rows.isEmpty) return;
    await _copy(
      [for (var r = 0; r < rows.length; r++) r],
      _allColumns,
      headers: true,
      wholeRows: true,
    );
  }

  // --- cards ----------------------------------------------------------------

  /// What a card shows, for the current columns and header.
  RowCardSpec get cardSpec {
    final columns = fields;
    final header = widget.editor.formValues;
    if (_spec == null ||
        !identical(_specFields, columns) ||
        !identical(_specHeader, header)) {
      _specFields = columns;
      _specHeader = header;
      _spec = RowCardSpec.of([
        for (final f in columns) _cardColumnOf(f),
      ], rowNumber: true);
    }
    return _spec!;
  }

  RowCardSpec? _spec;
  List<FieldMeta>? _specFields;
  Object? _specHeader;

  /// Keys of the field blocks of the expanded card, one per column, never moved
  /// to another field (a key that followed the cursor would rebuild the field
  /// between the two clicks of a double click). The current block is kept in
  /// view as the cursor moves (Enter, Tab, ← →).
  final _fieldKeys = <int, GlobalKey>{};

  /// The second look of [_revealCard] once the card has unfolded.
  Timer? _settleTimer;

  /// The id of card command [what] for table [table] (`row-card-add`,
  /// `row-card-copy` …): the key of its button and `action:<id>` in the
  /// semantics tree. It includes the id of the grid, as
  /// `action:grid-layout.<id>` does, because a phone form with two table parts
  /// has two sets of these commands: `row-card-copy.table.goods`.
  static String cardActionId(String what, String table) =>
      '$what.${TableSectionGrid.layoutPrefsIdOf(table)}';

  /// Key of «+ Рядок» under the cards of the table [table].
  static Key cardsAddKeyOf(String table) =>
      Key(cardActionId('row-card-add', table));

  static const _moveUpKey = AppCommands.moveRowUp;
  static const _moveDownKey = AppCommands.moveRowDown;

  /// Key of the animation that folds away the card of a removed row.
  static const leavingKey = Key('row-card-leaving');

  /// The width of a button over the right edge of the current cell («…» of a
  /// reference for a finger, «?» of an explanation).
  static const _sideButtonWidth = DsSize.iconSm + DsSpace.xs;
}

/// The table area of a form: the tab strip of the tables, its row buttons and
/// the grid. Ins anywhere in it adds a row to the table shown, also when the
/// focus is on a tab or a row button, or the table has no rows yet; the grid
/// handles its own Ins first. If [onInsert] is `null` (a read-only table),
/// nothing is added.
class TableAreaKeys extends StatelessWidget {
  const TableAreaKeys({super.key, required this.onInsert, required this.child});

  /// Adds a row to the table part shown when the key arrives (not when the
  /// area was built: a tab may have been chosen in between); `false` when there
  /// is nothing to add to, and the key goes on.
  final bool Function() onInsert;
  final Widget child;

  KeyEventResult _onKey(FocusNode node, KeyEvent event) {
    if (event is! KeyDownEvent || !AppCommands.isCreate(event)) {
      return KeyEventResult.ignored;
    }
    return onInsert() ? KeyEventResult.handled : KeyEventResult.ignored;
  }

  @override
  Widget build(BuildContext context) => Focus(
    canRequestFocus: false,
    skipTraversal: true,
    onKeyEvent: _onKey,
    child: child,
  );
}
