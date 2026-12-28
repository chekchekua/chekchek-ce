part of 'report_viewer_page.dart';

/// What leaves the viewer: the files, the clipboard, the print.
extension _ReportOutput on _ReportViewerState {
  /// «CSV»: the table as it is sorted on the screen, saved as a file.
  Future<String?> _exportCsv() async {
    final r = _frame.result;
    if (r == null) return null;
    return saveTextFile(
      csvFileName(_frame.code, _frame.params),
      reportToCsv(r, sort: _sortOf(_frame.code)),
      mimeType: FileFormat.csv.mimeType,
    );
  }

  /// «XLSX» (every report): `print.reportXlsx` with the parameters the report
  /// was formed with, in on-screen order (like the CSV and the print), saved as
  /// a file.
  Future<String?> _exportXlsx() async {
    final frame = _frame;
    final result = frame.result;
    if (result == null) return null;
    final file = await reportXlsx(
      ref.read(rpcProvider),
      frame.code,
      frame.params,
      rowOrder: screenRowOrder(result, _sortOf(frame.code)),
    );
    // If the page has gone in the meantime, it reads none of its state.
    if (!mounted) return null;
    return ref.read(bytesSaverProvider)(
      file.fileName,
      file.bytes,
      mimeType: xlsxContentType,
    );
  }

  /// The page's «Копіювати таблицю» (under «PDF ▾» on a desktop, «⋮» on a
  /// phone): copies the table as the screen shows it (its order, groups folded
  /// or not) with the headers and «Разом». It is the same as the entry in a
  /// cell's menu, without having to find a row first.
  Future<String?> _copyTable() async {
    final frame = _frame;
    final result = frame.result;
    if (result == null) return null;
    final sortable = _meta(frame.code)?.sortable ?? true;
    await copyReportTable(
      context,
      result,
      visibleRows(
        result.rows,
        frame.collapsed,
        sort: sortable ? _sortOf(frame.code) : null,
        columns: result.columns,
      ),
    );
    return null;
  }

  /// «Копіювати таблицю» in the desktop's «PDF ▾», before «Друк таблиці з
  /// екрана…»: the same [_copyTable] as the phone's «⋮» entry. The table keys
  /// that do the same are shown after the label, in the colour of the «Зберегти
  /// PDF» key in that menu (a finger has none).
  Widget _copyTableItem({required bool enabled}) {
    final keys = TableCopyLabels.copyTableKeys(context);
    return withSemanticsId(
      'action:copyTable',
      MenuItemButton(
        key: const Key('report-copy-table'),
        leadingIcon: const Icon(TableCopyLabels.tableIcon),
        trailingIcon: keys == null
            ? null
            : Text(
                keys,
                key: const Key('report-copy-table-keys'),
                style: TextStyle(
                  color: Theme.of(context).colorScheme.onSurfaceVariant,
                ),
              ),
        onPressed: enabled ? () => unawaited(_copyTable()) : null,
        child: const Text(TableCopyLabels.copyTableLabel),
      ),
    );
  }

  /// Hidden parameters of the report [code] that are not filters to show as
  /// chips (the spec, the variant, the key of a cell:
  /// [ReportExtension.hiddenParams]).
  Set<String> _techParams(String code) =>
      reportExtensionsOf(ref.read(activeModulesProvider), code).hiddenParams;

  /// The current report's PDF, built by the server with the parameters it was
  /// formed with ([form] `null`: the report's default form). Without server
  /// print forms, Ctrl+P falls back to the on-screen layout.
  Future<void> _printPdf([PrintFormMeta? form]) async {
    final frame = _frame;
    if (frame.result == null) return;
    if (_meta(frame.code)?.printForms.isEmpty ?? true) {
      await _print();
      return;
    }
    await printTarget(
      ReportPrint(
        frame.code,
        frame.params,
        form: form?.code,
        language: form?.language,
      ),
    );
  }

  /// Ctrl+Alt+P (web): the default PDF form of the formed report saved as
  /// a file under its name; a report without server print forms has no
  /// PDF to save.
  void _savePdf() {
    final frame = _frame;
    if (frame.result == null) return;
    if (_meta(frame.code)?.printForms.isEmpty ?? true) return;
    unawaited(PrintIntent.saving(() => _printPdf()));
  }

  /// Paper-like preview of the table as it is on screen (collapsed groups
  /// stay collapsed), printed by the browser.
  Future<void> _print() async {
    final frame = _frame;
    final result = frame.result;
    if (result == null) return;
    final meta = _meta(frame.code);
    final orgName =
        frame.params[r'org$']?.toString() ??
        ref.read(activeOrganizationProvider).value?.name;
    await showPrintPreview(
      context,
      fileName: htmlFileName(frame.code, frame.params),
      doc: PrintDocument(
        result: result,
        title: frame.title(meta),
        orgName: orgName,
        params: printableParams(meta, frame.params),
        generatedAt: DateTime.now(),
        landscape: prefersLandscape(result),
        collapsed: {...frame.collapsed},
        sort: _sortOf(frame.code),
      ),
    );
  }
}
