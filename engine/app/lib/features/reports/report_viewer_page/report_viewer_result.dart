part of 'report_viewer_page.dart';

/// The result: the table, the drill-down, the menu of a cell.
extension _ReportResultView on _ReportViewerState {
  void _drill(DrillTarget target) {
    switch (target) {
      case ReportDrill():
        final params = drillParams(_frame.params, target);
        // The editors show the defaults the server applies (`periodicity`
        // «Без періодів»), not an empty «—».
        for (final p in _meta(target.code)?.params ?? const <FieldMeta>[]) {
          if (p.defaultValue != null && !params.containsKey(p.name)) {
            params[p.name] = p.defaultValue;
          }
        }
        final frame = ReportFrame(code: target.code, params: params);
        _update(() => _stack.add(frame));
        unawaited(_run(frame));
      case DocumentDrill(:final id):
        unawaited(context.push(AppRoutes.document(id)));
      case CatalogDrill(:final type, :final id):
        unawaited(context.push(AppRoutes.catalogItem(type, id)));
      // A report row drops it (`ReportRow.fromJson`): a diagnostic link.
      case PolicyDrill(:final option):
        unawaited(context.push(AppRoutes.accountingPolicyOption(option)));
    }
  }

  void _popTo(int index) {
    if (index < 0 || index >= _stack.length - 1) return;
    _update(() => _stack.removeRange(index + 1, _stack.length));
    _keepVisit();
    // A level that came back with the visit has no rows yet.
    if (_frame.result == null && !_frame.loading) unawaited(_run());
    _focusTable();
  }

  void _toggle(String path) {
    _update(() {
      if (!_frame.collapsed.remove(path)) _frame.collapsed.add(path);
    });
  }

  void _expandAll() => _update(() => _frame.collapsed = {});

  void _collapseAll() {
    final r = _frame.result;
    if (r == null) return;
    _update(() => _frame.collapsed = expandablePaths(r.rows));
  }

  /// The menu of a cell (right button, Shift+F10): drill down, the entries
  /// of modules («Розшифрувати за…» of the builder), open the document,
  /// copy the value.
  Future<void> _cellMenu(ReportCellRef cell) async {
    final drill = cell.drill;
    final extra = _extensions.cellOptions(
      ReportCellContext(context: context, ref: ref, cell: cell),
    );
    final action = await showAppDialog<String>(
      context,
      builder: (_) => DrillMenuDialog<String>(
        key: const Key('report-cell-menu'),
        title: cell.column.label.isEmpty ? 'Клітинка' : cell.column.label,
        options: [
          if (drill != null)
            DrillMenuOption(
              key: const Key('cell-menu-drill'),
              value: 'drill',
              label: switch (drill) {
                DocumentDrill() => 'Відкрити документ',
                CatalogDrill() => 'Відкрити елемент довідника',
                ReportDrill() => 'Розшифрувати',
                PolicyDrill() => 'Відкрити облікову політику',
              },
              icon: Icons.manage_search,
            ),
          for (final (i, o) in extra.indexed)
            DrillMenuOption(
              key: Key('cell-menu-${o.id}'),
              value: 'option:$i',
              label: o.label,
              icon: o.icon,
            ),
          for (final id in _rowDocuments(cell))
            DrillMenuOption(
              key: Key('cell-menu-doc-$id'),
              value: 'doc:$id',
              label: 'Відкрити документ рядка',
              icon: Icons.description_outlined,
            ),
          // Copies from the table: the range or the cell.
          DrillMenuOption(
            key: const Key('cell-menu-copy'),
            value: 'copy',
            label: TableCopyLabels.copy(context),
            icon: Icons.copy,
          ),
          DrillMenuOption(
            key: const Key('cell-menu-copy-headers'),
            value: 'copyHeaders',
            label: TableCopyLabels.copyWithHeaders(context),
            icon: Icons.table_rows_outlined,
          ),
          const DrillMenuOption(
            key: Key('cell-menu-copy-row'),
            value: 'copyRow',
            label: TableCopyLabels.copyRow,
            icon: Icons.content_copy_outlined,
          ),
          DrillMenuOption(
            key: const Key('cell-menu-copy-table'),
            value: 'copyTable',
            label: TableCopyLabels.copyTable(context),
            icon: TableCopyLabels.tableIcon,
          ),
        ],
      ),
    );
    if (action == null || !mounted) return;
    switch (action) {
      case 'drill':
        _drill(drill!);
      case 'copy':
        cell.copy.copy();
      case 'copyHeaders':
        cell.copy.copyWithHeaders();
      case 'copyRow':
        cell.copy.copyRow();
      case 'copyTable':
        cell.copy.copyTable();
      default:
        if (action.startsWith('doc:')) {
          _drill(DocumentDrill(id: action.substring(4)));
        } else if (action.startsWith('option:')) {
          await _openOption(extra[int.parse(action.substring(7))]);
        }
    }
  }

  /// An entry of a module in the menu of a cell: the frame it names, with
  /// the parameters of the current one under it.
  Future<void> _openOption(ReportCellOption option) async {
    final target = await option.open();
    if (target == null || !mounted) return;
    final params = drillParams(_frame.params, target);
    final frame = ReportFrame(code: target.code, params: params);
    _update(() => _stack.add(frame));
    unawaited(_run(frame));
  }

  Widget _breadcrumbs(BuildContext context) {
    return Container(
      key: const Key('report-breadcrumbs'),
      padding: const EdgeInsets.symmetric(horizontal: 12, vertical: 4),
      color: Theme.of(context).colorScheme.surfaceContainerLow,
      child: Wrap(
        crossAxisAlignment: WrapCrossAlignment.center,
        children: [
          for (var i = 0; i < _stack.length; i++) ...[
            if (i > 0) const Icon(Icons.chevron_right, size: 16),
            // `status:report-crumb`: the report shown; `action:crumb-<i>`:
            // back to the report it was opened from.
            if (i == _stack.length - 1)
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: 8),
                child: withSemanticsId(
                  'status:report-crumb',
                  Text(
                    _crumbLabel(_stack[i]),
                    style: const TextStyle(fontWeight: DsFontWeight.strong),
                  ),
                ),
              )
            else
              keyedAction(
                TextButton(
                  key: Key('crumb-$i'),
                  onPressed: () => _popTo(i),
                  child: Text(_crumbLabel(_stack[i])),
                ),
              ),
          ],
        ],
      ),
    );
  }

  /// A crumb names the report, its account and the values it is filtered
  /// by (a drill-down of «Регістри накопичення»: «… : Основний склад»), so
  /// that two levels of the same report are told apart.
  String _crumbLabel(ReportFrame f) {
    final meta = _meta(f.code);
    var label = f.title(meta);
    final account = f.params['account']?.toString();
    if (account != null && !label.contains(account)) label = '$label: $account';
    final techParams = _techParams(f.code);
    final filters = meta == null
        ? const <HiddenFilter>[]
        : [
            for (final x in hiddenFilters(meta.params, f.params))
              if (!techParams.contains(x.name)) x,
          ];
    if (filters.isNotEmpty) {
      label = '$label: ${filters.map((x) => x.value).join(', ')}';
    }
    return label;
  }

  Widget _resultView(BuildContext context, ReportFrame frame) {
    // The order follows the stored preference (also when the database
    // preferences arrive after the report was opened).
    ref.watch(
      layoutPrefsProvider.select(
        (m) => m[_ReportViewerState._sortPref(frame.code)],
      ),
    );
    // The first run leaves the table's space empty, showing a spinner only past
    // the loading threshold; the table then appears immediately. A run over a
    // formed report keeps that report on screen.
    final result = frame.result;
    final (Object state, Widget child) = switch (frame) {
      ReportFrame(:final error?) => (
        'error',
        ErrorPanel(error: error, onRetry: _run),
      ),
      ReportFrame(result: null, loading: true) => (
        'loading',
        const LoadingIndicator(label: 'Формування звіту…'),
      ),
      ReportFrame(result: null) => (
        'empty',
        EmptyState(
          icon: Icons.table_chart_outlined,
          message:
              'Задайте параметри і натисніть '
              '${AppCommands.withKey(context, '«Сформувати»', AppCommands.submit)}',
        ),
      ),
      _ => ('result', _resultTable(result!, frame)),
    };
    return DsDataSwitcher(state: state, child: child);
  }

  Widget _resultTable(ReportResult result, ReportFrame frame) {
    final view = _extensions.resultView(
      ReportResultContext(
        view: _viewContext,
        result: result,
        focusNode: _tableFocus,
        onDrill: _drill,
      ),
    );
    return Padding(
      padding: _ReportViewerState._tablePadding,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          if (result.notices.isNotEmpty) ...[
            FoldedNotices(
              noticesKey: 'report-notices',
              result.notices,
              dense: true,
            ),
            const SizedBox(height: DsSpace.xs),
          ],
          Expanded(
            child: Card(
              clipBehavior: Clip.antiAlias,
              child:
                  view ??
                  ReportTable(
                    key: ValueKey('report-table-${_stack.length}'),
                    result: result,
                    collapsed: frame.collapsed,
                    onToggle: _toggle,
                    onDrill: _drill,
                    onCellMenu: (c) => unawaited(_cellMenu(c)),
                    focusNode: _tableFocus,
                    sortable: _meta(frame.code)?.sortable ?? true,
                    sort: _sortOf(frame.code),
                    onSortChanged: (s) => _setSort(frame.code, s),
                  ),
            ),
          ),
        ],
      ),
    );
  }
}

/// The formed [result] has rows with nested ones: «Розгорнути все» and
/// «Згорнути все» are shown only then.
bool _hierarchy(ReportResult? result) =>
    result != null && hasExpandableRows(result.rows);

/// The documents opened by the other cells in [cell]'s row, each once and
/// excluding the one [cell] itself opens: a stock card row leads to its
/// document from five cells.
List<String> _rowDocuments(ReportCellRef cell) {
  final own = switch (cell.drill) {
    DocumentDrill(:final id) => id,
    _ => null,
  };
  return {
    for (final d in cell.row.drill.values)
      if (d is DocumentDrill && d.id != own) d.id,
  }.toList();
}
