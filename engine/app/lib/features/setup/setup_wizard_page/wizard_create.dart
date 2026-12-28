part of 'setup_wizard_page.dart';

/// The creation of the organization: the question about the balance, the request,
/// its result and its refusal.
extension _WizardCreate on _SetupWizardPageState {
  /// The metadata label of the type of a created object: «Податковий статус»
  /// for a ФОП and a legal entity alike, as the server names it.
  String? _typeLabel(SetupCreated c) {
    if (c.kind == 'document') {
      return (ref.read(documentTypesProvider).value ?? const [])
          .where((t) => t.code == c.type)
          .firstOrNull
          ?.label;
    }
    return (ref.read(catalogTypesProvider).value ?? const [])
        .where((t) => t.code == c.type)
        .firstOrNull
        ?.label;
  }

  /// Whether to create the organization although 00 keeps a difference.
  Future<bool> _confirmUnbalanced(SetupResult preview) => showConfirmDialog(
    context,
    key: const Key('setup-unbalanced'),
    title: 'Залишки не збалансовані',
    message:
        '${_balanceWarnings(preview).join('. ')}.\n\nМожна повернутися й '
        'виправити залишки або створити підприємство як є: тоді Головна '
        'показуватиме попередження про сальдо рахунку 00, доки його не '
        'закриє виправлення залишків.',
    cancelLabel: 'Повернутися',
    confirmLabel: 'Створити все одно',
    confirmKey: const Key('setup-create-anyway'),
  );

  /// What was created, the entries the server posted (those «Підсумок» showed),
  /// its warnings and the [tips] of the parts; gives the screen the user chose
  /// to go to.
  Future<String?> _showResult(SetupResult result, Iterable<SetupTips> tips) {
    final posted = result.postings;
    return showAppDialog<String>(
      context,
      builder: (context) => AppDialog(
        key: const Key('setup-result'),
        title: result.warnings.isEmpty
            ? 'Підприємство створено'
            : 'Підприємство створено з попередженнями',
        dismiss: DialogDismiss.close,
        dismissKey: const Key('setup-result-close'),
        // What was created, the balance of the opening, the warnings:
        // `status:setup-result-created`, `status:setup-result-balance`,
        // `status:setup-result-warnings`, the entries
        // `grid:setup-posted`.
        child: Column(
          mainAxisSize: MainAxisSize.min,
          crossAxisAlignment: CrossAxisAlignment.start,
          children: [
            if (result.created.isNotEmpty)
              _messages('setup-result-created', [
                const Text('Створено:'),
                for (final c in result.created)
                  Text('• ${c.describe(_typeLabel(c), _createdLabels)}'),
              ]),
            if (result.balance case final b?)
              Padding(
                padding: const EdgeInsets.only(top: DsSpace.md),
                child: _messages('setup-result-balance', [
                  Text(
                    'Введення залишків: дебет ${Fmt.amount(b.dr)}, '
                    'кредит ${Fmt.amount(b.cr)}'
                    '${b.balanced ? ' — збалансовано' : ', різниця ${Fmt.amount(b.difference)}'}',
                  ),
                ]),
              ),
            if (posted.isNotEmpty) ...[
              const SizedBox(height: DsSpace.md),
              const Text('Проводки створених документів:'),
              const SizedBox(height: DsSpace.xs),
              _postingsTable(
                posted,
                key: const Key('setup-posted'),
                semanticsId: 'setup-posted',
              ),
            ],
            if (result.warnings.isNotEmpty) ...[
              const SizedBox(height: DsSpace.md),
              _messages('setup-result-warnings', [
                const Text('Попередження:'),
                const SizedBox(height: DsSpace.xs),
                ServerNotices(result.warnings, dense: true),
              ]),
            ],
            for (final t in tips) ...[
              const SizedBox(height: DsSpace.md),
              _nextSteps(context, t),
            ],
          ],
        ),
      ),
    );
  }

  Future<void> _create() async {
    final c = checkStep(SetupStep.summary, d);
    if (!c.ok) {
      _rebuild(() => _check = c);
      return;
    }
    // The balance of 00 that the creation would leave, from the server's
    // preview.
    final preview = await _runPreview();
    if (!mounted) return;
    // A profile whose rule closes the difference (a ФОП, to 401) is never
    // unbalanced; the question is about the difference left on 00.
    if (preview?.balance case final b?
        when preview?.balanceClosedTo == null && !b.balanced) {
      final go = await _confirmUnbalanced(preview!);
      if (!go || !mounted) return;
    }
    _rebuild(() {
      _serverErrors = const [];
      _fieldErrors = const {};
    });
    final api = ref.read(setupApiProvider);
    final policyOptions = ref.read(policyOptionsProvider.future);
    try {
      await _save();
      final result = await api.create(d, policyOptions: await policyOptions);
      await api.clearDraft();
      if (!mounted) return;
      reloadClientState(ref);
      await ref
          .read(selectedOrganizationIdProvider.notifier)
          .select(result.org);
      if (!mounted) return;
      final start = d.startPeriod;
      if (start != null) {
        await ref.read(workingPeriodProvider.notifier).set(start);
      }
      if (!mounted) return;
      // What the parts say to set up after the wizard.
      final tips = d.parts.all.map((p) => p.nextSteps?.call(d)).nonNulls;
      String? chosen;
      if (result.warnings.isNotEmpty ||
          result.created.isNotEmpty ||
          tips.isNotEmpty) {
        chosen = await _showResult(result, tips);
      }
      if (!mounted) return;
      // Where a part leads (the migration of the balances from BAS / 1С), else
      // the dashboard.
      final next =
          d.parts.all.map((p) => p.afterCreate?.call(d)).nonNulls.firstOrNull ??
          (
            message: 'Підприємство «${d.str('requisites.shortName')}» створено',
            location: AppRoutes.dashboard,
          );
      showInfoSnack(context, next.message);
      // «Відкрити» of a hint leads to its screen instead
      context.go(chosen ?? next.location);
    } on RpcException catch (e) {
      if (!mounted) return;
      _showRefusal(e);
    }
  }

  /// Shows a rejection of `org.create` or `setup.preview`: its lines on the
  /// step, a field error under its field, on the step of the first one, with
  /// focus on it. [preview] marks a rejection of `setup.preview` («Далі» of
  /// «Залишки»): if it leads to «Залишки» or «Підсумок», that step lists it
  /// itself (the band of 00, always for the current draft), so it is not also
  /// kept under the step. A line kept there would go stale once the field is
  /// changed («Вкажіть ЄСВ…» would stay under «ЄСВ 30 000,00 більший…»).
  ///
  /// [at] is the draft path of the error whose line the user opened
  /// ([_previewErrorTexts]): the wizard goes to its field, not to that of the
  /// first error.
  void _showRefusal(RpcException e, {bool preview = false, String? at}) {
    final errors = ValidationErrors.of(e).all;
    _rebuild(() {
      _serverErrors = e.code == RpcErrorCode.methodNotFound
          ? const [
              'Сервер ще не вміє створювати підприємство майстром '
                  '(потрібна новіша версія ledgerd). Чернетку збережено.',
            ]
          : setupErrorLines(e.message, [
              for (final m in errors) (field: m.fieldPath, message: m.message),
            ], d);
      // A field error leads to the step where the field is entered and
      // is shown under that field.
      final refs = [
        for (final m in errors) (setupFieldOfPath(m.fieldPath, d), m),
      ];
      _fieldErrors = {for (final (ref, m) in refs) ?ref?.field: m.message};
      final first = at == null
          ? refs.map((r) => r.$1?.step).whereType<SetupStep>().firstOrNull
          : setupStepOfPath(at, d);
      final step = first == null ? -1 : _steps.indexOf(first);
      if (e.isValidation && step >= 0) _index = step;
      if (preview &&
          (_step == SetupStep.balances || _step == SetupStep.summary)) {
        _serverErrors = const [];
      }
    });
    _focusErrors(only: setupFieldOfPath(at, d)?.field);
  }

  /// The lines of the refusal of `setup.preview`: a line about a field is a
  /// link to it (Tab and Enter, or a click), which opens its step, its tab of
  /// «Залишки» and the field itself. The lines stand under every tab, so
  /// otherwise the error of a row of «Гроші» would be read on «Дохід з початку
  /// року» with no way to it.
  List<Widget> _previewErrorTexts(List<SetupErrorLine> lines) {
    final color = Theme.of(context).colorScheme.error;
    return [
      for (final (i, l) in lines.indexed)
        if ((l.path, _previewRefusal) case (final path?, final refusal?)
            when setupStepOfPath(path, d) != SetupStep.summary)
          Align(
            alignment: Alignment.centerLeft,
            child: keyedAction(
              TextButton(
                key: Key('setup-open-error-$i'),
                onPressed: () => _showRefusal(refusal, preview: true, at: path),
                child: Text(
                  l.text,
                  style: TextStyle(
                    color: color,
                    decoration: TextDecoration.underline,
                    decorationColor: color,
                  ),
                ),
              ),
            ),
          )
        else
          Text(l.text, style: TextStyle(color: color)),
    ];
  }

  /// After `org.create` rejects the draft, focus is placed at once (otherwise
  /// it would be nowhere and Ctrl+Enter would do nothing). A table with an
  /// error is shown (bank accounts or activities) with the cursor on its first
  /// wrong cell; for a row of «Залишки» with an error, its tab, with the cursor
  /// in the wrong field of the row (otherwise a customer's country error would
  /// open «Гроші»). Otherwise the first field of the step with an error, in Tab
  /// order, gets focus; an error that names no field of the step leaves focus
  /// in its first field. With [only], the field of that key is the one.
  void _focusErrors({String? only}) {
    final step = _index;
    final wrong = only == null ? _fieldErrors.keys.toList() : [only];
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || _index != step) return;
      final tables = _tablesKey.currentState;
      tables?.revealErrors(_fieldErrors);
      // The tab of the first row of «Залишки» with an error.
      final tab = wrong
          .map((k) => balanceTabOfField(k, d))
          .nonNulls
          .firstOrNull;
      final at = tab == null ? -1 : _balanceTabs.indexOf(tab);
      final tabs = _balanceTabsController;
      if (_step == SetupStep.balances && tabs != null && at >= 0) {
        tabs.index = at;
      }
      // The tab just opened builds its rows while its page slides in: the field
      // is looked for a few frames.
      var frames = 0;
      void focusField(Duration _) {
        if (!mounted || _index != step) return;
        final node = _fieldNode(
          (name, path) => wrong.contains(name) || wrong.contains(path),
        );
        if (node != null) {
          node.requestFocus();
          return;
        }
        if (tab != null && ++frames < 30) {
          WidgetsBinding.instance
            ..addPostFrameCallback(focusField)
            ..scheduleFrame();
          return;
        }
        if (tables != null && tables.focusFirstError(_fieldErrors)) return;
        _focusStep();
      }

      WidgetsBinding.instance.addPostFrameCallback(focusField);
    });
  }

  /// The focus node of the first field of the step, in Tab order, that
  /// [matches]: by the name of a form field (its path in the draft) or by the
  /// path of a field of a row (the key `setup-<path>` of its editor:
  /// `balances.customers.<uid>.country`).
  FocusNode? _fieldNode(bool Function(String name, String? path) matches) {
    for (final node in _stepFocus.traversalDescendants) {
      final editor = node.context?.findAncestorWidgetOfExactType<FieldEditor>();
      if (editor == null) continue;
      final key = editor.key;
      final path = key is ValueKey<String> && key.value.startsWith('setup-')
          ? key.value.substring('setup-'.length)
          : null;
      if (matches(editor.meta.name, path)) return node;
    }
    return null;
  }

  /// After the frame that builds it, focuses the row field at [path]
  /// (`balances.customers.<uid>.amountCur`): a cell that a choice in the row
  /// has just brought («Борг у валюті» after «Валюта»), which Enter goes to
  /// after the choice.
  void _focusRowFieldAfterBuild(String path) {
    var frames = 0;
    void focus(Duration _) {
      if (!mounted) return;
      final node = _fieldNode((_, p) => p == path);
      if (node != null) {
        node.requestFocus();
      } else if (++frames < 5) {
        WidgetsBinding.instance
          ..addPostFrameCallback(focus)
          ..scheduleFrame();
      }
    }

    WidgetsBinding.instance
      ..addPostFrameCallback(focus)
      ..scheduleFrame();
  }

  /// The warnings about the balance of 00 that the preview gave
  /// (`draft.balances`: «Активів уведено на … більше…», «Різниця лишиться на рахунку 00…»).
  List<String> _balanceWarnings(SetupResult preview) => [
    for (final w in preview.warnings)
      if (w.field == 'draft.balances') w.message,
  ];

  /// The table `grid:<semanticsId>/<r>/<doc|dr|cr|amount|content>` of the
  /// entries of the documents the wizard creates, as the server posts them
  /// (`postings` of `setup.preview` and `org.create`).
  Widget _postingsTable(
    List<SetupPosting> postings, {
    required Key key,
    required String semanticsId,
  }) {
    final rows = [
      for (final p in postings)
        for (final e in p.entries) (p, e),
    ];
    return SimpleTable(
      key: key,
      semanticsId: semanticsId,
      columns: [
        const SimpleColumn('№', width: FixedColumnWidth(40), numeric: true),
        if (postings.length > 1)
          const SimpleColumn(
            'Документ',
            width: FixedColumnWidth(230),
            id: 'doc',
          ),
        const SimpleColumn('Дт', width: FixedColumnWidth(70), id: 'dr'),
        const SimpleColumn('Кт', width: FixedColumnWidth(70), id: 'cr'),
        const SimpleColumn(
          'Сума',
          width: FixedColumnWidth(140),
          numeric: true,
          id: 'amount',
        ),
        const SimpleColumn('Зміст', id: 'content'),
      ],
      rows: [
        for (final (i, (p, e)) in rows.indexed)
          [
            SimpleCell('${i + 1}'),
            if (postings.length > 1) SimpleCell('${p.title} ${p.number}'),
            SimpleCell(e.dr),
            SimpleCell(e.cr),
            SimpleCell(Fmt.amount(e.amount)),
            SimpleCell(e.describe),
          ],
      ],
    );
  }

  /// The names for the objects of the module types that `org.create` reports as
  /// created ([SetupPart.created]).
  Map<String, String> get _createdLabels => {
    for (final p in d.parts.all) ...p.created,
  };

  /// A part's «Що налаштувати …» hint in the wizard result ([SetupTips]): its
  /// items, each with «Відкрити», which closes the dialog and takes the wizard
  /// to its screen.
  Widget _nextSteps(BuildContext context, SetupTips t) =>
      _messages('setup-result-next.${t.id}', [
        Text(t.title, style: const TextStyle(fontWeight: DsFontWeight.strong)),
        const SizedBox(height: DsSpace.xs),
        for (final tip in t.tips)
          Row(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              Expanded(child: Text('• ${tip.label}: ${tip.text}')),
              const SizedBox(width: DsSpace.sm),
              keyedAction(
                TextButton(
                  key: Key('setup-next-${tip.id}'),
                  onPressed: () => Navigator.of(context).pop(tip.location),
                  child: const Text('Відкрити'),
                ),
              ),
            ],
          ),
      ]);
}
