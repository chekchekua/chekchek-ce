import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:material_ui/material_ui.dart';

import '../../../format/formatters.dart';
import '../../../models/models.dart';
import '../../app_dialog/app_dialog.dart';
import '../../async_view/async_view.dart';
import '../../dense_table/dense_table.dart';
import '../../ds/ds.dart';
import '../../overflow_text/overflow_text.dart';
import '../../input_mode/finger_long_press/finger_long_press.dart';
import '../../input_mode/menu_click/menu_click.dart';
import '../../input_mode/input_mode.dart';
import '../../actions/action_menu/action_menu.dart';
import '../../actions/app_commands.dart';
import '../../table_selection/table_selection.dart';
import '../report_logic.dart';

part 'report_copying.dart';
part 'report_header.dart';
part 'report_keys.dart';
part 'report_layout.dart';
part 'report_rows.dart';

/// The look of a [ReportCellStyle] in the grid.
GridCellLook gridLookOf(ReportCellStyle style) => switch (style) {
  ReportCellStyle.negative => GridCellLook.negative,
  ReportCellStyle.bold => GridCellLook.bold,
  ReportCellStyle.highlight => GridCellLook.highlight,
  ReportCellStyle.muted => GridCellLook.muted,
  ReportCellStyle.good => GridCellLook.good,
  ReportCellStyle.warning => GridCellLook.warning,
};

/// Text style of a cell formatted with [style] in the current theme
/// (`ReportRow.format` / `cellFormats`); `null` if none.
TextStyle? cellStyleText(BuildContext context, ReportCellStyle? style) =>
    style == null ? null : GridStyle.of(context).lookText(gridLookOf(style));

/// The number of key amount columns at the right end of a report: the last
/// group of a two-tier header («Сальдо на кінець»: Дт, Кт), the last columns of
/// a one-tier header whose labels name one group («Сальдо на кінець, Дт»,
/// «Сальдо на кінець, Кт»; [labelGroupOf]), or the last column, provided they
/// are all numeric; 0 otherwise. They stay in view while a table wider than its
/// space scrolls, because the balance or total is what is read first
/// (live-probe вада 11). It is derived from the column types and labels, never
/// from a report's code.
///
/// A pair is never split: otherwise the trial balance on a tablet in portrait
/// would keep only «Сальдо на кінець, Кт» in view, lying over «Сальдо на
/// кінець, Дт» scrolled under it (вада 0.18.0, п. 1).
///
/// A share or a rate («Частка у виручці, %») is not what a report is read for,
/// so it is never kept in view: it would cover the amounts it was counted from.
/// Columns without a value in any row ([isEmpty]) bring along the one before
/// them: «Економія, л», empty in every row, does not stand alone in the place
/// of «Перевитрата, л».
int keyColumnsOf(
  List<ReportColumn> columns,
  List<ColumnSpan> spans, {
  bool Function(ReportColumn column)? isEmpty,
}) {
  if (columns.length < 2 || _isRate(columns.last)) return 0;
  var count = spans.isEmpty ? 1 : spans.last.count;
  if (spans.isEmpty) {
    final group = labelGroupOf(columns.last.label);
    if (group != null) {
      // A text column ends the run: only amounts are key columns.
      bool joins(ReportColumn c) =>
          c.type.isNumeric && labelGroupOf(c.label) == group;
      while (count < columns.length - 1 &&
          joins(columns[columns.length - 1 - count])) {
        count++;
      }
    }
  }
  bool blank(ReportColumn c) => isEmpty?.call(c) ?? false;
  while (count < columns.length - 1 &&
      columns.skip(columns.length - count).every(blank)) {
    count++;
  }
  final key = columns.skip(columns.length - count);
  return key.every((c) => c.type.isNumeric) ? count : 0;
}

/// Whether [c] shows a share or a rate, not a sum.
bool _isRate(ReportColumn c) =>
    c.type == FieldKind.rate || c.label.trimRight().endsWith('%');

/// The group a one-tier label names before its last comma: «Сальдо на
/// кінець» of «Сальдо на кінець, Кт»; `null` for a label without one.
String? labelGroupOf(String label) {
  final i = label.lastIndexOf(',');
  if (i <= 0) return null;
  final group = label.substring(0, i).trim();
  return group.isEmpty ? null : group;
}

/// A cell the context menu was opened on.
typedef ReportCellRef = ({
  ReportRow row,
  ReportColumn column,
  DrillTarget? drill,
  String text,
  // The entries «Копіювати в буфер», «Копіювати з заголовками», «Копіювати
  // рядок», «Копіювати таблицю» of the menu.
  TableCopyActions copy,
});

/// Copies the cells [rows] × [columns] of the [visible] rows of [result] (in
/// on-screen order) to the clipboard as TSV and shows the copy snack bar.
/// [headers] puts the «група / мітка» line first; [totals] puts the «Разом»
/// line last if the report has totals; [wholeRows] copies rows with every
/// column («Скопійовано N рядків»). This is the one copying rule for a report,
/// used by the table (Ctrl+C, its menu) and the page's «⋮».
Future<void> copyReportRows(
  BuildContext context,
  ReportResult result,
  List<VisibleRow> visible, {
  required List<int> rows,
  required List<int> columns,
  bool headers = false,
  bool totals = false,
  bool wholeRows = false,
}) {
  final cols = result.columns;
  String cell(int r, int c) {
    if (r < 0 || r >= visible.length || c < 0 || c >= cols.length) return '';
    final col = cols[c];
    return reportCellCopy(col, visible[r].row.cells[col.key]);
  }

  return copyTableText(
    context,
    tableTsv(
      rows: rows,
      columns: columns,
      cell: cell,
      header: headers ? (c) => flatColumnLabel(cols[c]) : null,
      footer: totals && result.hasColumnTotals
          ? [
              for (final c in columns)
                switch (result.totals[cols[c].key]) {
                  null => c == 0 ? 'Разом' : '',
                  final v => reportCellCopy(cols[c], v),
                },
            ]
          : null,
    ),
    rows: rows.length,
    columns: columns.length,
    wholeRows: wholeRows,
  );
}

/// A report's «Копіювати таблицю»: the [visible] rows (what the screen shows,
/// in its order; a folded group is not copied) with every column, the header
/// line and «Разом». This is what Ctrl+A and Ctrl+Shift+C give in the table.
Future<void> copyReportTable(
  BuildContext context,
  ReportResult result,
  List<VisibleRow> visible,
) async {
  if (visible.isEmpty || result.columns.isEmpty) return;
  await copyReportRows(
    context,
    result,
    visible,
    rows: [for (var r = 0; r < visible.length; r++) r],
    columns: [for (var c = 0; c < result.columns.length; c++) c],
    headers: true,
    totals: true,
    wholeRows: true,
  );
}

/// Hierarchical report table with expand/collapse, cell selection and
/// drill-down (click on a highlighted cell or Enter).
///
/// Keys: arrows move the cell cursor, Enter drills down, Space / + / − expand
/// or collapse the current row, `*` expands every group, Ctrl+F6 (Alt+F6) opens
/// «Сортувати за…».
///
/// Touch: a tap drills down like a click, and a long press of a finger opens
/// the cell menu like the right button ([onCellMenu]); the tooltips of cells
/// and headers are for the mouse and are off in touch mode.
///
/// Columns with a `group` get a two-tier header; the first column stays in
/// place while the table scrolls horizontally. In a phone window
/// (`DsBreakpoint.isPhone`) the first column is never wider than
/// [phoneFrozenShare] of the table, and its text wraps to [phoneFrozenLines]
/// lines: a row is as tall as its first cell needs («Наростаючим підсумком з
/// початку року» in the book of incomes), and the amounts beside it stay in
/// sight (rather than the book's «Дата» taking half of the phone). A click on a
/// column label sorts the rows within every level of the tree: ↑, ↓, then the
/// column is dropped; a click on another column sorts by it, and rows equal in
/// it keep their order; Shift+click adds the column as the next key
/// ([GridSort]). «Разом» and the balance rows ([ReportRowStyle.total]) keep
/// their places.
///
/// Semantics: the table is `grid:<semanticsId>` (`grid:report`), the row at
/// display position `p` is `grid:report/<p>`, and its cell in column `key` is
/// `grid:report/<p>/<key>` (the report's column keys: `account`, `closing_dr`),
/// so a number is read by the address of its row and column. The totals line is
/// `grid:report/totals`, its cells are `grid:report/totals/<key>`, and a column
/// label is `grid:report/header/<key>`.
class ReportTable extends StatefulWidget {
  const ReportTable({
    super.key,
    required this.result,
    required this.collapsed,
    required this.onToggle,
    required this.onDrill,
    this.autofocus = true,
    this.focusNode,
    this.sort,
    this.onSortChanged,
    this.sortable = true,
    this.onCellMenu,
    this.semanticsId = 'report',
  });

  /// The name of the table in the semantics tree (see the class docs); a
  /// page that shows several reports gives each its own.
  final String semanticsId;

  /// How narrow the first text column gets before the table scrolls sideways
  /// (except on a phone). It has the largest share, so it shrinks first and the
  /// whole report stays visible. While the table fits, its minimum width is the
  /// one from `columnSpecs`.
  static const double squeezedFirstWidth = 160;

  /// The maximum share of the table width that the first (frozen) column takes
  /// in a phone window.
  static const double phoneFrozenShare = 1 / 3;

  /// The maximum number of text lines in the first column in a phone window;
  /// longer text is cut with «…» (the full text is in the cell's tooltip and
  /// semantics).
  static const int phoneFrozenLines = 3;

  /// The lines a text takes in a column narrower than it needs, when every
  /// other text is whole already.
  static const int wrappedLines = 2;

  final ReportResult result;

  /// The menu of a cell: right button, a long press of a finger, Shift+F10
  /// or the menu key.
  final ValueChanged<ReportCellRef>? onCellMenu;
  final Set<String> collapsed;
  final ValueChanged<String> onToggle;
  final ValueChanged<DrillTarget> onDrill;
  final bool autofocus;

  /// Current order; `null` keeps the rows as the server returned them.
  final GridSort? sort;

  /// Called with the new order on a header click or from the Ctrl+F6
  /// menu; `null` disables sorting.
  final ValueChanged<GridSort?>? onSortChanged;

  /// `ReportMeta.sortable`: chronological reports (account card, journal of
  /// entries) keep the server order and their headers are not clickable.
  final bool sortable;

  /// Focus node owned by the caller, so that it can move the keyboard focus
  /// to the table (e.g. after the report is formed with Ctrl+Enter). An
  /// internal node is used when `null`.
  final FocusNode? focusNode;

  @override
  State<ReportTable> createState() => _ReportTableState();
}

/// What a column asks of the layout: a fixed [width] or a share ([flex]) of the
/// rest, never less than [minWidth].
typedef ReportColumnSpec = ({double? width, int flex, double minWidth});

class _ReportTableState extends State<ReportTable> {
  FocusNode? _ownFocus;
  FocusNode get _focus =>
      widget.focusNode ?? (_ownFocus ??= FocusNode(debugLabel: 'report-table'));
  final _vScroll = ScrollController();
  final _hScroll = ScrollController();

  /// The width of the space for the table (its visible part).
  double _viewport = 0;

  /// The number of columns at the right end that stay in view while a table
  /// wider than its space scrolls (0 if none): the report's key amounts,
  /// [keyColumnsOf]. Live-probe вада 11: «Сальдо на кінець, Кт» of the trial
  /// balance was behind the right edge at 820 px.
  int _keyCount = 0;

  /// Their width.
  double _keyWidth = 0;

  /// Whether the first column wraps its text ([ReportTable.phoneFrozenLines]),
  /// which it does in a phone window (set on every layout).
  bool _wrapFirst = false;

  /// The columns whose text wraps ([ReportTable.wrappedLines]), because they are
  /// narrower than their widest text (set on every layout).
  List<int> _wrapped = const [];

  /// The width at which each column of words shows its widest text whole;
  /// `null` for the other columns (measured with [_specs]).
  List<double?> _needs = const [];

  /// The columns without a value in any row (measured with [_specs]).
  Set<ReportColumn> _empty = const {};

  /// The height of each visible row when a column wraps; `null` means every row
  /// is [DsGrid.rowHeight] (set on every layout).
  List<double>? _heights;

  /// The height of a row by the text of a cell, its weight, the room of the
  /// text and its lines ([_cellHeight]).
  final _cellHeights = <(String, bool, double, int), double>{};

  /// The measures kept before they are dropped (every width of a window being
  /// resized leaves its own).
  static const _maxCellHeights = 20000;
  int _row = 0;
  int _col = 0;

  /// Whether the result has a tree (set on every build); if so, the first
  /// column keeps room for the indentation and the expand toggle.
  bool _tree = true;

  List<VisibleRow> _rowsFor(ReportTable w) => visibleRows(
    w.result.rows,
    w.collapsed,
    sort: w.sortable && w.onSortChanged != null ? w.sort : null,
    columns: w.result.columns,
  );

  @override
  void didUpdateWidget(ReportTable old) {
    super.didUpdateWidget(old);
    // The cursor stays on the same row when the order changes.
    if (old.sort != widget.sort && identical(old.result, widget.result)) {
      final before = _rowsFor(old);
      if (_row < before.length) {
        final path = before[_row].path;
        final after = _rowsFor(widget);
        final i = after.indexWhere((v) => v.path == path);
        if (i >= 0) _row = i;
      }
    }
  }

  /// Rebuilds after [change]; the parts of the table call it ([setState] is for
  /// the class itself).
  void _update(VoidCallback change) => setState(change);

  @override
  void dispose() {
    _ownFocus?.dispose();
    _vScroll.dispose();
    _hScroll.dispose();
    super.dispose();
  }

  List<ReportColumn> get columns => widget.result.columns;

  // ---- copying -------------------------------------------------

  /// The range selected beyond the cursor (Shift+arrows, Shift+click, a
  /// drag of the mouse, Ctrl+A): what Ctrl+C copies. Rows are the visible
  /// rows in the order of the screen.
  final _range = TableSelectionModel();

  /// A Shift+click of the mouse: the tap that follows it neither drills
  /// nor moves the cursor.
  bool _shiftPress = false;

  /// The visible rows of the last build.
  List<VisibleRow> _visible = const [];

  (ReportResult, TextScaler)? _specsFor;
  List<ReportColumnSpec> _specs = const [];

  final _labelWidths = <String, double>{};

  @override
  void didChangeDependencies() {
    super.didChangeDependencies();
    // The theme or the text scale may have changed.
    _labelWidths.clear();
    _cellHeights.clear();
  }

  /// The report has a tree: some row has children or is indented.
  static bool hasTree(List<ReportRow> rows) =>
      rows.any((r) => r.hasChildren || r.level > 0);

  // A code or a number of digits (an account, a registry number of
  // «000000000001»): measured whole, never cut.
  static final _code = RegExp(r'^[\d\s\u00a0.,/-]{1,24}$');

  /// Height of the column-label tier: one line, or two if a label does not fit
  /// its column (set on every layout).
  double _labelHeight = DsGrid.headerHeight;

  /// Lines of a label in the label tier.
  int _labelLines = 1;

  static const _groupHeight = DsGrid.groupHeaderHeight;

  @override
  Widget build(BuildContext context) {
    final rows = _rowsFor(widget);
    // For copying: a range over different rows (a collapsed group, another
    // order, a regenerated report) is dropped, since a path identifies a row
    // only within one result.
    _range.draw(
      rowCount: rows.length,
      rowAt: (r) => rows[r].path,
      columns: [widget.result, ...columns],
    );
    final spans = columnSpans(columns);
    final specs = columnSpecs(context, widget.result);
    _tree = hasTree(widget.result.rows);
    return withSemanticsId(_gridId, _table(context, rows, spans, specs));
  }

  /// The table's `grid:<semanticsId>` in the semantics tree.
  String get _gridId => 'grid:${widget.semanticsId}';

  Widget _table(
    BuildContext context,
    List<VisibleRow> rows,
    List<ColumnSpan> spans,
    List<ReportColumnSpec> specs,
  ) {
    _visible = rows;
    return Focus(
      focusNode: _focus,
      autofocus: widget.autofocus,
      onKeyEvent: (_, e) => _onKey(e, rows),
      child: ListenableBuilder(
        listenable: _focus,
        builder: (context, _) => LayoutBuilder(
          builder: (context, constraints) {
            final (:widths, :total, :scrolls) = _layoutColumns(
              context,
              rows,
              spans,
              specs,
              constraints.maxWidth,
            );
            final width = math.max(total, constraints.maxWidth);
            Widget table = SizedBox(
              width: width,
              child: Column(
                crossAxisAlignment: CrossAxisAlignment.stretch,
                children: [
                  // A press on the header (a sort, a group) leaves the keyboard
                  // in the table, like a press on a cell: Ctrl+A, Ctrl+C and
                  // the arrows keep working right after sorting.
                  tableHeaderKeyboard(
                    focus: _focus,
                    child: _header(context, widths, spans, scrolls),
                  ),
                  Expanded(child: _rowsView(rows, widths, scrolls)),
                  if (widget.result.hasColumnTotals)
                    _totals(context, widths, scrolls),
                ],
              ),
            );
            // A long press of a finger is the menu of the cell, not a
            // tooltip. Always there: the switch of the mode
            // does not rebuild the rows under a gesture.
            table = TooltipVisibility(
              visible: InputModeScope.of(context) != InputMode.touch,
              child: table,
            );
            if (!scrolls) return table;
            // The thumb stays visible under «Разом» to show that a report wider
            // than the window has columns off screen.
            return Scrollbar(
              controller: _hScroll,
              thumbVisibility: true,
              child: SingleChildScrollView(
                controller: _hScroll,
                scrollDirection: Axis.horizontal,
                padding: const EdgeInsets.only(bottom: DsGrid.thumbPlace),
                child: table,
              ),
            );
          },
        ),
      ),
    );
  }

  /// The most of the place the frozen first column and the key columns
  /// at the right may take together.
  static const _keyShareMax = 0.6;
}

/// The sorted column's label with its ↑ / ↓ on the same line, right after the
/// last word, so that a right-aligned two-line label («Сальдо на кінець, Дт»)
/// gets the arrow at the right end of its second line, not at the left edge
/// next to the neighbouring column. A label that does not fit even without the
/// arrow is cut with «…», and the arrow stays visible after it. With several
/// keys, the key's number is shown by the arrow ([GridSortArrow.rank]).
class _SortedLabel extends StatelessWidget {
  const _SortedLabel({
    required this.label,
    required this.ascending,
    required this.arrowKey,
    this.rank,
    required this.numeric,
    required this.maxLines,
    required this.style,
  });

  static const _arrowSize = DsGrid.sortArrowSize;

  final String label;
  final bool ascending;

  /// The sort key number shown by the arrow ([GridSortArrow.rank]).
  final int? rank;
  final Key arrowKey;
  final bool numeric;
  final int maxLines;
  final TextStyle style;

  @override
  Widget build(BuildContext context) {
    // The key number sits in the cell padding, right of the arrow, so the label
    // is laid out as it would be without it.
    final arrow = GridSortArrow(
      key: arrowKey,
      ascending: ascending,
      rank: rank,
    );
    final align = numeric ? TextAlign.right : TextAlign.left;
    return LayoutBuilder(
      builder: (context, box) {
        // The no-break space glues the arrow to the last word.
        final span = TextSpan(
          children: [
            TextSpan(text: '$label\u00A0'),
            WidgetSpan(alignment: PlaceholderAlignment.middle, child: arrow),
          ],
        );
        if (_fits(context, box.maxWidth)) {
          return Text.rich(
            span,
            maxLines: maxLines,
            textAlign: align,
            style: style,
            // The text fits ([_fits]), so there is nothing to cut, and the key
            // number beside the arrow sits in the cell padding; a clipping
            // paragraph would cut it at its right edge (seen live in a two-line
            // label).
            overflow: TextOverflow.visible,
          );
        }
        return Row(
          mainAxisAlignment: numeric
              ? MainAxisAlignment.end
              : MainAxisAlignment.start,
          children: [
            Flexible(
              child: Text(
                label,
                maxLines: maxLines,
                overflow: TextOverflow.ellipsis,
                textAlign: align,
                style: style,
              ),
            ),
            const SizedBox(width: DsGrid.sortArrowGap),
            arrow,
          ],
        );
      },
    );
  }

  /// Whether the label with the arrow after it fits [width] in [maxLines].
  bool _fits(BuildContext context, double width) {
    if (!width.isFinite) return true;
    final scaler = MediaQuery.textScalerOf(context);
    // RichText scales the arrow of a WidgetSpan together with the text.
    final arrow = scaler.scale(_arrowSize);
    final painter =
        TextPainter(
          text: TextSpan(
            style: DefaultTextStyle.of(context).style.merge(style),
            children: [
              TextSpan(text: '$label\u00A0'),
              const WidgetSpan(child: SizedBox.shrink()),
            ],
          ),
          textDirection: Directionality.of(context),
          textScaler: scaler,
          maxLines: maxLines,
        )..setPlaceholderDimensions([
          PlaceholderDimensions(
            size: Size(arrow, arrow),
            alignment: PlaceholderAlignment.middle,
          ),
        ]);
    painter.layout(maxWidth: width);
    final fits = !painter.didExceedMaxLines;
    painter.dispose();
    return fits;
  }
}
