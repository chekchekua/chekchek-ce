part of 'report_viewer_page.dart';

/// The bar of the page: its actions, the buttons of the modules, the variants and
/// the way back.
extension _ReportBar on _ReportViewerState {
  /// The actions of the title bar: the exports of the formed report, the
  /// copying of the table («PDF ▾» of a desktop, «⋮» of a phone) and
  /// «Сформувати» (Ctrl+Enter).
  List<AppAction> _actions(ReportFrame frame) {
    const notFormed = 'Спершу сформуйте звіт';
    final formed = frame.result != null;
    return [
      AppAction(
        id: 'copyTable',
        label: TableCopyLabels.copyTable(context),
        icon: TableCopyLabels.tableIcon,
        enabled: formed,
        disabledReason: notFormed,
        run: _copyTable,
      ),
      AppAction(
        id: 'exportCsv',
        label: FileFormat.csv.label,
        icon: Icons.download,
        enabled: formed,
        disabledReason: notFormed,
        run: _exportCsv,
      ),
      AppAction(
        id: 'exportXlsx',
        label: 'XLSX',
        icon: Icons.grid_on_outlined,
        enabled: formed,
        disabledReason: notFormed,
        run: _exportXlsx,
      ),
      AppAction(
        id: 'run',
        label: 'Сформувати',
        icon: Icons.play_arrow,
        shortcut: AppCommands.submit,
        primary: true,
        enabled: !frame.loading,
        run: () async {
          await _run();
          return null;
        },
      ),
    ];
  }

  /// The modules' extensions for the report of the shown frame (a running
  /// client's modules do not change).
  ReportExtensions get _extensions =>
      reportExtensionsOf(ref.read(activeModulesProvider), _frame.code);

  /// The modules' buttons for the bar ([ReportExtension.buttons]).
  List<ReportViewerButton> _buttons() => _extensions.buttons(_viewContext);

  ReportViewContext get _viewContext => ReportViewContext(
    context: context,
    ref: ref,
    report: _frame.code,
    variant: widget.variant,
    atRoot: _stack.length == 1,
  );

  // --- favourites and variants -------------------------------------------

  void _toggleFavourite() {
    final code = _frame.code;
    final notifier = ref.read(reportPrefsProvider.notifier);
    final wasFavourite = ref.read(reportPrefsProvider).isFavourite(code);
    notifier.toggleFavourite(code);
    showInfoSnack(
      context,
      wasFavourite ? 'Звіт вилучено з обраного' : 'Звіт додано до обраного',
    );
  }

  Future<void> _saveVariant() async {
    final code = _frame.code;
    final current = await ref.read(paramVariantsProvider(code).future);
    if (!mounted) return;
    final existing = [for (final v in current.items) v.name];
    final answer = await showSaveVariantDialog(context, existing: existing);
    if (answer == null || !mounted) return;
    final (name, withInterval) = answer;
    try {
      await ParamVariantsActions(ref, code).save(
        current,
        ReportVariant(
          name: name,
          withInterval: withInterval,
          params: variantParams(_frame.params, withInterval: withInterval),
        ),
      );
      if (mounted) showInfoSnack(context, 'Варіант «$name» збережено');
    } on Object catch (e) {
      if (mounted) showErrorSnack(context, e);
    }
  }

  Future<void> _applyVariant(ParamVariant v) async {
    final ReportVariant variant;
    try {
      variant = await ParamVariantsActions(ref, _frame.code).load(v);
    } on Object catch (e) {
      if (mounted) showErrorSnack(context, e);
      return;
    }
    if (!mounted) return;
    _update(() {
      _frame.params = applyVariant(_frame.params, variant);
      _paramsGeneration++;
    });
    unawaited(_run());
  }

  /// A report opened without parameters takes the user's default variant
  /// (`report.variant.setDefault`).
  Future<void> _applyDefault() async {
    final code = _frame.code;
    try {
      final all = await ref.read(paramVariantsProvider(code).future);
      final v = all.defaultVariant;
      if (v == null || !mounted || _stack.length != 1) return;
      final variant = await ParamVariantsActions(ref, code).load(v);
      if (!mounted || _stack.length != 1) return;
      _update(() {
        _frame.params = applyVariant(_frame.params, variant);
        _paramsGeneration++;
      });
      showInfoSnack(context, 'Застосовано типовий варіант «${v.name}»');
    } on Object {
      return; // the defaults of the report stay
    }
  }

  /// The bar of a tablet or a desktop.
  List<Widget> _bar(
    ReportFrame frame,
    ReportMeta? meta,
    List<ReportViewerButton> buttons,
  ) {
    final result = frame.result;
    return [
      _favouriteButton(frame.code),
      _variantsMenu(frame.code),
      ToolbarIconButton(
        key: const Key('report-params-toggle'),
        tooltip: _showParams ? 'Сховати параметри' : 'Показати параметри',
        icon: _showParams ? Icons.tune : Icons.tune_outlined,
        onPressed: () => _update(() => _showParams = !_showParams),
      ),
      // Only for a hierarchy: a flat result has nothing to
      // collapse.
      if (_hierarchy(result)) ...[
        ToolbarIconButton(
          key: const Key('report-expand-all'),
          tooltip: 'Розгорнути все',
          icon: Icons.unfold_more,
          onPressed: _expandAll,
        ),
        ToolbarIconButton(
          key: const Key('report-collapse-all'),
          tooltip: 'Згорнути все',
          icon: Icons.unfold_less,
          onPressed: _collapseAll,
        ),
      ],
      for (final b in buttons)
        if (b.shown)
          ToolbarIconButton(
            key: Key('report-${b.id}'),
            // The button's key, as the host states it; a finger
            // has no keys (this applies to any module's button).
            tooltip: AppCommands.withKey(context, b.tooltip, b.shortcut),
            onPressed: b.run,
            icon: b.icon,
          ),
      const ActionButtons(only: ['exportCsv', 'exportXlsx']),
      // The host's «⋮» after «PDF» holds the actions that no
      // button shows (none at present); an empty one takes no
      // room.
      Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          // On a desktop «Копіювати таблицю» is an entry of «PDF
          // ▾», because a separate «⋮» in the bar would wrap a
          // report's title at 1280 px.
          _pdfButton(meta, result),
          const ActionMoreButton(),
        ],
      ),
      const ActionButtons(only: ['run']),
    ];
  }

  Widget _pdfButton(ReportMeta? meta, ReportResult? result) => ActionTarget(
    ids: const {'copyTable'},
    child: PrintButton(
      key: const Key('report-pdf'),
      idPrefix: 'report-pdf',
      label: 'PDF',
      icon: Icons.picture_as_pdf_outlined,
      forms: meta?.printForms ?? const [],
      enabled: result != null,
      busy: printing,
      onPrint: (f) => unawaited(_printPdf(f)),
      extraItems: [
        _copyTableItem(enabled: result != null),
        MenuItemButton(
          key: const Key('report-print'),
          leadingIcon: const Icon(Icons.print_outlined),
          onPressed: result == null ? null : () => unawaited(_print()),
          child: const Text('Друк таблиці з екрана…'),
        ),
      ],
    ),
  );

  /// The phone bar ([DsBreakpoint.isPhone]): the parameters, «Варіанти»,
  /// «Сформувати» and «⋮» with the rest (the favourite, group folding, the
  /// modules' buttons ([ReportExtension.buttons], whichever module adds them),
  /// the exports and the print), each with its button's key and identifier.
  List<Widget> _phoneBar(
    ReportFrame frame,
    ReportMeta? meta,
    List<ReportViewerButton> buttons,
  ) {
    Widget entry(
      String id,
      String label,
      IconData icon,
      VoidCallback? onPressed,
    ) => withSemanticsId(
      'action:report-$id',
      MenuItemButton(
        key: Key('report-more-$id'),
        leadingIcon: Icon(icon),
        onPressed: onPressed,
        child: Text(label),
      ),
    );
    final forms = PrintButton.entriesOf(meta?.printForms ?? const []);
    return [
      ToolbarIconButton(
        key: const Key('report-params-toggle'),
        tooltip: _showParams ? 'Сховати параметри' : 'Показати параметри',
        icon: _showParams ? Icons.tune : Icons.tune_outlined,
        onPressed: () => _update(() => _showParams = !_showParams),
      ),
      _variantsMenu(frame.code),
      const ActionButtons(only: ['run']),
      // Under the action host: the exports run through it and the menu is their
      // target; the host's «⋮» sits beside it in one child.
      Row(
        mainAxisSize: MainAxisSize.min,
        children: [
          const ActionMoreButton(),
          Builder(
            builder: (context) =>
                _phoneMore(context, entry, frame, forms, buttons),
          ),
        ],
      ),
    ];
  }

  Widget _phoneMore(
    BuildContext context,
    Widget Function(String, String, IconData, VoidCallback?) entry,
    ReportFrame frame,
    List<PrintFormMeta> forms,
    List<ReportViewerButton> buttons,
  ) {
    final result = frame.result;
    final favourite = ref.watch(
      reportPrefsProvider.select((p) => p.isFavourite(frame.code)),
    );
    final host = ActionHost.of(context);
    AppAction? action(String id) =>
        host.actions.where((a) => a.id == id).firstOrNull;
    return ActionTarget(
      ids: const {'copyTable', 'exportCsv', 'exportXlsx'},
      child: BackMenuAnchor(
        menuChildren: [
          entry(
            'favourite',
            favourite ? 'Вилучити з обраного' : 'Додати до обраного',
            favourite ? Icons.star : Icons.star_outline,
            _toggleFavourite,
          ),
          if (_hierarchy(result)) ...[
            entry(
              'expand-all',
              'Розгорнути все',
              Icons.unfold_more,
              _expandAll,
            ),
            entry(
              'collapse-all',
              'Згорнути все',
              Icons.unfold_less,
              _collapseAll,
            ),
          ],
          for (final b in buttons)
            if (b.shown)
              entry(
                b.id,
                AppCommands.withKey(context, b.tooltip, b.shortcut),
                b.icon,
                b.run,
              ),
          const Divider(),
          for (final id in ['copyTable', 'exportCsv', 'exportXlsx'])
            if (action(id) case final a?)
              withSemanticsId(
                'action:$id',
                MenuItemButton(
                  key: Key('report-more-$id'),
                  leadingIcon: Icon(a.icon),
                  onPressed: a.enabled && !host.busy
                      ? () => unawaited(host.run(id))
                      : null,
                  child: Text(AppCommands.labelOf(context, a)),
                ),
              ),
          // Lists the forms one by one, because a phone window has no room for
          // a submenu beside the menu.
          for (final f in forms)
            entry(
              'pdf-form-${f.code}-${f.language}',
              'PDF: ${PrintButton.entryLabel(f)}',
              Icons.picture_as_pdf_outlined,
              result == null || printing ? null : () => unawaited(_printPdf(f)),
            ),
          entry(
            'print',
            'Друк таблиці з екрана…',
            Icons.print_outlined,
            result == null ? null : () => unawaited(_print()),
          ),
        ],
        builder: (context, controller, _) => ToolbarIconButton(
          key: const Key('report-more'),
          tooltip: 'Інші дії',
          icon: Icons.more_vert,
          onPressed: () =>
              controller.isOpen ? controller.close() : controller.open(),
        ),
      ),
    );
  }

  Widget _favouriteButton(String code) {
    final favourite = ref.watch(
      reportPrefsProvider.select((p) => p.isFavourite(code)),
    );
    return ToolbarIconButton(
      key: const Key('report-favourite'),
      tooltip: favourite ? 'Вилучити з обраного' : 'Додати до обраного',
      onPressed: _toggleFavourite,
      icon: favourite ? Icons.star : Icons.star_outline,
      color: favourite ? Theme.of(context).colorScheme.favourite : null,
    );
  }

  Widget _variantsMenu(String code) {
    final variants =
        ref.watch(paramVariantsProvider(code)).value?.items ??
        const <ParamVariant>[];
    return withSemanticsId(
      'action:report-variants',
      _variantsButton(code, variants),
    );
  }

  List<PopupMenuEntry<VoidCallback>> _variantEntries(
    String code,
    List<ParamVariant> variants,
  ) => [
    for (final v in variants)
      PopupMenuItem(
        key: Key('variant-${v.name}'),
        value: () => unawaited(_applyVariant(v)),
        child: ListTile(
          contentPadding: EdgeInsets.zero,
          leading: Icon(
            v.isDefault ? Icons.push_pin : Icons.bookmark_outline,
            size: 18,
          ),
          title: Text(v.name),
          subtitle: v.isDefault
              ? const Text('типовий')
              : (v.withInterval ? const Text('з періодом') : null),
        ),
      ),
    if (variants.isNotEmpty) const PopupMenuDivider(),
    PopupMenuItem(
      key: const Key('variant-save'),
      value: () => unawaited(_saveVariant()),
      child: const ListTile(
        contentPadding: EdgeInsets.zero,
        leading: Icon(Icons.bookmark_add_outlined, size: 18),
        title: Text('Зберегти поточні параметри…'),
      ),
    ),
    PopupMenuItem(
      key: const Key('variant-manage'),
      enabled: variants.isNotEmpty,
      value: () => unawaited(showManageVariantsDialog(context, code: code)),
      child: const ListTile(
        contentPadding: EdgeInsets.zero,
        leading: Icon(Icons.bookmarks_outlined, size: 18),
        title: Text('Керувати варіантами…'),
      ),
    ),
  ];

  Widget _variantsButton(String code, List<ParamVariant> variants) {
    return PopupMenuButton<VoidCallback>(
      key: const Key('report-variants'),
      tooltip: 'Варіанти параметрів',
      onSelected: (action) => action(),
      // The keyboard walks the menu opened by a click too.
      itemBuilder: (context) => [
        ArrowMenu(entries: _variantEntries(code, variants)),
      ],
      child: Padding(
        padding: const EdgeInsets.symmetric(horizontal: 8, vertical: 6),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            const Icon(Icons.bookmarks_outlined, size: 18),
            const SizedBox(width: 4),
            Text(
              variants.isEmpty ? 'Варіанти' : 'Варіанти (${variants.length})',
            ),
            const Icon(Icons.arrow_drop_down, size: 18),
          ],
        ),
      ),
    );
  }
}
