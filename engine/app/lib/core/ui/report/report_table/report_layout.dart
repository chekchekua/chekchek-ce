part of 'report_table.dart';

/// The widths of the columns and the heights of the rows.
extension _ReportLayout on _ReportTableState {
  /// The height of the visible row [i].
  double _rowHeight(int i) {
    final heights = _heights;
    return heights == null || i >= heights.length
        ? DsGrid.rowHeight
        : heights[i];
  }

  /// On how many lines the text of column [c] is shown.
  int _linesOf(int c) => !_wrapped.contains(c)
      ? 1
      : c == 0 && _wrapFirst
      ? ReportTable.phoneFrozenLines
      : ReportTable.wrappedLines;

  /// The heights of [rows] whose cells wrap their text ([_wrapped]), [widths]
  /// wide; `null` if all of them fit in one line.
  List<double>? _rowHeights(
    BuildContext context,
    List<VisibleRow> rows,
    List<double> widths,
  ) {
    if (_wrapped.isEmpty) return null;
    if (_cellHeights.length > _ReportTableState._maxCellHeights) {
      _cellHeights.clear();
    }
    final heights = [
      for (final v in rows)
        _wrapped.fold<double>(
          DsGrid.rowHeight,
          (h, c) => math.max(
            h,
            _cellHeight(
              context,
              _text(columns[c], v.row.cells[columns[c].key]),
              bold: v.row.style != ReportRowStyle.normal,
              room: _textRoom(v, c, widths[c], _spill(v.row, c, widths)),
              lines: _linesOf(c),
            ),
          ),
        ),
    ];
    return heights.any((h) => h > DsGrid.rowHeight) ? heights : null;
  }

  /// The room for the text of a cell of column [c], [width] wide: the cell less
  /// its padding (and, in the first column of a tree, the indent and the toggle
  /// of row [v]), plus the empty cells it may [spill] into.
  double _textRoom(VisibleRow v, int c, double width, double spill) =>
      width -
      2 * DsGrid.cellPaddingX +
      spill -
      (c == 0 && _tree
          ? rowLevel(v) * DsGrid.treeIndent + DsGrid.treeToggleSize + DsSpace.xs
          : 0);

  /// The height of a row whose cell shows [text] in [room] on up to [lines]
  /// lines: [DsGrid.rowHeight] for one line; for more, the lines plus padding
  /// above and below them.
  double _cellHeight(
    BuildContext context,
    String text, {
    required bool bold,
    required double room,
    required int lines,
  }) {
    if (text.isEmpty || room <= 0) return DsGrid.rowHeight;
    return _cellHeights.putIfAbsent((text, bold, room, lines), () {
      final style = DefaultTextStyle.of(context).style
          .merge(GridStyle.of(context).cellText(emphasis: bold));
      final painter = TextPainter(
        text: TextSpan(text: text, style: style),
        textDirection: Directionality.of(context),
        textScaler: MediaQuery.textScalerOf(context),
        maxLines: lines,
        ellipsis: '…',
      )..layout(maxWidth: room);
      final shown = painter.computeLineMetrics().length;
      final height = painter.height;
      painter.dispose();
      if (shown <= 1) return DsGrid.rowHeight;
      return math.max(DsGrid.rowHeight, height + 2 * DsSpace.xs);
    });
  }

  /// Column widths. A value column (account codes, amounts and quantities,
  /// dates) is as wide as its widest value as shown (formatted, with the
  /// totals, in the bold of a totals row), measured with the actual text of a
  /// cell ([GridStyle.cellWidth]). There is no upper limit, so a sum is never
  /// cut: a character-count estimate of 84–140 px would cut a turnover of
  /// «12 345 678,90». The first column also holds the tree (indentation and the
  /// expand toggle), but only if the report has one. The first text column
  /// takes the largest share, but its least width is no more than its texts need
  /// («Рядок» of a return: «01»); the other text columns share the rest by the
  /// length of their texts (flex 1–4): short ones (`Дт`, codes) start from 64,
  /// longer ones from 100. No text column grows past its widest text while
  /// another one is cut ([_needs], [layoutColumns]). Measured once per result
  /// and text scale.
  List<ReportColumnSpec> columnSpecs(
    BuildContext context,
    ReportResult result,
  ) {
    final scope = (result, MediaQuery.textScalerOf(context));
    if (identical(_specsFor?.$1, result) && _specsFor?.$2 == scope.$2) {
      return _specs;
    }
    final cols = result.columns;
    final tree = _ReportTableState.hasTree(result.rows)
        ? _maxDepth(result.rows) * 16.0 + 20
        : 0;
    ReportColumnSpec fixed(int i, double w) =>
        (width: w + (i == 0 ? tree : 0), flex: 0, minWidth: w);
    double measuredText(ReportColumn c) =>
        GridStyle.cellWidth(context, _widestTexts(result, c), emphasis: true);
    double measured(ReportColumn c) => GridStyle.cellWidth(
      context,
      _longestTexts(result, c),
      numeric: c.type.isNumeric,
      emphasis: true,
    );
    bool words(int i) =>
        cols[i].type != FieldKind.account &&
        !_isCodeColumn(result.rows, cols[i].key) &&
        !cols[i].type.isNumeric &&
        cols[i].type != FieldKind.date;
    _specsFor = scope;
    _needs = [
      for (var i = 0; i < cols.length; i++)
        words(i)
            ? math.max(
                    measuredText(cols[i]),
                    _labelWidthOf(context, cols[i].label),
                  ) +
                  (i == 0 ? tree : 0)
            : null,
    ];
    _empty = {
      for (final c in cols)
        if (_textsOf(result, c).every((t) => t.isEmpty)) c,
    };
    return _specs = [
      for (var i = 0; i < cols.length; i++)
        if (!words(i))
          fixed(i, measured(cols[i]))
        else if (i == 0)
          (width: null, flex: 4, minWidth: math.min(240, _needs[i]!))
        else
          _textSpec(_textLength(result.rows, cols[i]), cols[i].label),
    ];
  }

  /// Widens [specs] so that every column label is shown whole in two lines,
  /// without «…» or a broken word («Таблиці»): a fixed column (amounts,
  /// quantities, dates, codes) grows to the width of its label in two lines,
  /// however long (shortening a label longer than [DsGrid.labelColumnMaxWidth]
  /// is still up to the model, with the full name in the column's hint). The
  /// widths from [columnSpecs] come from the values: a column of «0» under
  /// «Днів стажу для відпустки» would be 84 px and cut its label.
  List<ReportColumnSpec> _fitLabels(
    BuildContext context,
    List<ReportColumnSpec> specs,
  ) {
    return [
      for (var i = 0; i < specs.length; i++)
        if (i >= columns.length)
          specs[i]
        else
          _fitLabel(specs[i], _labelWidthOf(context, columns[i].label)),
    ];
  }

  /// [GridStyle.labelWidth] of a label, measured once per label and text
  /// style.
  double _labelWidthOf(BuildContext context, String label) =>
      _labelWidths[label] ??= GridStyle.labelWidth(context, label);

  String _text(ReportColumn c, Object? v) =>
      v == null ? '' : Fmt.byKind(c.type, v);

  /// Opaque background of the frozen first column (it covers the cells
  /// scrolled under it).
  Color _paper(BuildContext context) =>
      Theme.of(context).cardTheme.color ??
      Theme.of(context).colorScheme.surfaceContainerLow;

  /// The widths of the columns in [maxWidth], and what follows from them for the
  /// header, the rows and the columns that stay in place.
  ({List<double> widths, double total, bool scrolls}) _layoutColumns(
    BuildContext context,
    List<VisibleRow> rows,
    List<ColumnSpan> spans,
    List<ReportColumnSpec> specs,
    double maxWidth,
  ) {
    // The window of a phone: the first column at most a third of
    // the table, its text wrapped.
    _wrapFirst = DsBreakpoint.isPhone(MediaQuery.sizeOf(context).width);
    final frozenMax = maxWidth * ReportTable.phoneFrozenShare;
    var fitted = _fitFirst(context, specs, frozenMax);
    var widths = layoutReportColumns(fitted, maxWidth, needs: _needs);
    var total = widths.fold<double>(0, (a, b) => a + b);
    if (!_wrapFirst &&
        total > maxWidth &&
        fitted.isNotEmpty &&
        fitted.first.width == null) {
      // The first text column gives up some of its width before the
      // table scrolls, so a report a few dozen pixels wider than its
      // space still fits with nothing hidden.
      fitted = [
        (
          width: null,
          flex: fitted.first.flex,
          minWidth: math.min(
            fitted.first.minWidth,
            ReportTable.squeezedFirstWidth,
          ),
        ),
        ...fitted.skip(1),
      ];
      widths = layoutReportColumns(fitted, maxWidth, needs: _needs);
      total = widths.fold<double>(0, (a, b) => a + b);
    }
    if (_wrapFirst && total > maxWidth && widths.first > frozenMax) {
      // The first text column got its share before the others reached
      // their least widths.
      total -= widths.first - frozenMax;
      widths = [frozenMax, ...widths.skip(1)];
    }
    final scrolls = total > maxWidth;
    _keepKeyColumns(spans, widths, scrolls, maxWidth);
    if (_keyCount > 0) {
      // The key columns lie over no part of the column next to them.
      widths = snapToKeyColumns(
        fitted,
        widths,
        key: _keyCount,
        place: maxWidth,
        firstKeeps: _wrapFirst,
      );
      total = widths.fold<double>(0, (a, b) => a + b);
    }
    _labelLines = GridStyle.headerLines(context, [
      for (final c in columns) c.label,
    ], widths);
    _labelHeight = GridStyle.headerHeightOf(context, _labelLines);
    _viewport = maxWidth;
    _wrapped = [
      for (var c = 0; c < widths.length && c < columns.length; c++)
        if ((c == 0 && _wrapFirst) || (_needs[c] ?? 0) > widths[c]) c,
    ];
    _heights = _rowHeights(context, rows, widths);
    return (widths: widths, total: total, scrolls: scrolls);
  }

  /// The columns wide enough for their labels; on a phone the first one takes at
  /// most [frozenMax].
  List<ReportColumnSpec> _fitFirst(
    BuildContext context,
    List<ReportColumnSpec> specs,
    double frozenMax,
  ) {
    final fitted = _fitLabels(context, specs);
    if (!_wrapFirst || fitted.isEmpty) return fitted;
    var first = fitted.first;
    // A text column is as wide as its longest text, up to the third
    // (where it wraps), rather than taking the largest share of the
    // table: a return's «Рядок» («01», «14.1») leaves its room to
    // «Показник».
    if (first.width == null) {
      final least = _textSpec(
        _textLength(widget.result.rows, columns.first),
        columns.first.label,
      ).minWidth;
      final wants =
          _textLength(widget.result.rows, columns.first) * 7.5 +
          2 * DsGrid.cellPaddingX;
      final w = math.max(least, math.min(wants, frozenMax));
      first = (width: w, flex: 0, minWidth: w);
    }
    return [_capped(first, frozenMax), ...fitted.skip(1)];
  }

  /// How many key columns stay at the right while the rest [scrolls].
  void _keepKeyColumns(
    List<ColumnSpan> spans,
    List<double> widths,
    bool scrolls,
    double maxWidth,
  ) {
    final key = keyColumnsOf(columns, spans, isEmpty: _empty.contains);
    final keyWidth = widths
        .skip(widths.length - key)
        .fold<double>(0, (a, b) => a + b);
    // Only while there is room left for the rest to scroll. A header
    // whose first column is a group scrolls as a whole, so its key
    // columns cannot stay either.
    final fits =
        key > 0 &&
        (spans.isEmpty || spans.first.group == null) &&
        key < columns.length &&
        widths.first + keyWidth <= maxWidth * _ReportTableState._keyShareMax;
    _keyCount = scrolls && fits ? key : 0;
    _keyWidth = _keyCount > 0 ? keyWidth : 0;
  }
}

/// The longest texts of the column as shown (formatted, with the totals):
/// those within one character of the longest. With tabular figures a longer
/// text is never narrower.
List<String> _longestTexts(ReportResult result, ReportColumn c) {
  final texts = _textsOf(result, c);
  final longest = texts.fold<int>(0, (m, t) => t.length > m ? t.length : m);
  return [
    for (final t in texts)
      if (t.length >= longest - 1) t,
  ];
}

/// The texts of a column of words that may be the widest: the longest few. The
/// letters differ in width, so the longest by count is not always the widest.
List<String> _widestTexts(ReportResult result, ReportColumn c) {
  final texts = _textsOf(result, c).toSet().toList()
    ..sort((a, b) => b.length.compareTo(a.length));
  return texts.take(40).toList();
}

/// The texts of the column as shown (formatted, with the totals).
List<String> _textsOf(ReportResult result, ReportColumn c) {
  final texts = <String>[];
  void add(Object? v) {
    if (v != null) texts.add(Fmt.byKind(c.type, v));
  }

  void walk(List<ReportRow> list) {
    for (final r in list) {
      add(r.cells[c.key]);
      walk(r.children);
    }
  }

  walk(result.rows);
  add(result.totals[c.key]);
  return texts;
}

ReportColumnSpec _fitLabel(ReportColumnSpec spec, double label) {
  final width = spec.width;
  // A flexible (text) column shares the rest of the table and is wide;
  // its least width already keeps its longest word ([_textSpec]).
  if (width == null) return spec;
  // The label whole in two lines, however long.
  final need = label;
  return (
    width: math.max(width, need),
    flex: spec.flex,
    minWidth: math.max(spec.minWidth, need),
  );
}

ReportColumnSpec _textSpec(int length, String label) {
  final word = label
      .split(RegExp(r'\s+'))
      .fold<int>(0, (m, w) => w.length > m ? w.length : m);
  return (
    width: null,
    flex: (length / 12).ceil().clamp(1, 4),
    minWidth: math.max(length <= 8 ? 64.0 : 100.0, word * 7.5 + 20),
  );
}

/// Longest text of the column: its cells (the whole tree) or half of its
/// label (labels wrap to two lines).
int _textLength(List<ReportRow> rows, ReportColumn c) {
  var max = (c.label.length / 2).ceil();
  void walk(List<ReportRow> list) {
    for (final r in list) {
      final v = r.cells[c.key];
      if (v != null && v.toString().length > max) max = v.toString().length;
      walk(r.children);
    }
  }

  walk(rows);
  return max;
}

int _maxDepth(List<ReportRow> rows, [int depth = 0]) {
  var max = 0;
  for (final r in rows) {
    final d = r.level > depth ? r.level : depth;
    if (d > max) max = d;
    if (r.hasChildren) {
      final c = _maxDepth(r.children, depth + 1);
      if (c > max) max = c;
    }
  }
  return max;
}

/// Whether every non-empty value in the column is a digit code (`281`,
/// `3611`, a registry number).
bool _isCodeColumn(List<ReportRow> rows, String key) {
  var seen = false;
  bool walk(List<ReportRow> list) {
    for (final r in list) {
      final v = r.cells[key];
      if (v != null && v.toString().isNotEmpty) {
        if (!_ReportTableState._code.hasMatch(v.toString())) return false;
        seen = true;
      }
      if (!walk(r.children)) return false;
    }
    return true;
  }

  return walk(rows) && seen;
}

/// Limits [spec] of the first column to [max]: the minimum width and a fixed
/// width are cut to it; a share of the rest stays a share.
ReportColumnSpec _capped(ReportColumnSpec spec, double max) => (
  width: spec.width == null ? null : math.min(spec.width!, max),
  flex: spec.flex,
  minWidth: math.min(spec.minWidth, max),
);
