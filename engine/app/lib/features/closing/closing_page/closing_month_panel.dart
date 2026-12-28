part of 'closing_page.dart';

/// The month chosen: its state, its steps with their diagnostics, its reports.
extension _ClosingMonthPanel on _ClosingPageState {
  Widget _monthPanel(
    BuildContext context,
    String org,
    ClosingYearStatus status,
    ClosingMonth month,
    String? busy, {
    double? pane,
  }) {
    final meta = ref.watch(closingStepsByCodeProvider);
    final stepsMeta = ref.watch(closingStepsMetaProvider).value ?? const [];
    final beforeStart = beforeStartReason(status, month.period);
    // The steps of the month come with `closing.month.get` (the list of the
    // year has only their counts).
    final detail = beforeStart != null
        ? null
        : ref.watch(closingMonthProvider((org: org, period: month.period)));
    final loaded = detail?.value;
    final all = loaded != null && loaded.steps.isNotEmpty
        ? loaded.steps
        : beforeStart != null
        ? const <ClosingStepState>[]
        : plannedSteps(stepsMeta, month.period);
    // Steps of modules the organization does not use (ФОП steps of a
    // general-system ТОВ, production, retail) that did nothing are folded
    // into one line.
    final split = splitApplicableSteps(all);
    final hidden = split.hidden;
    final steps = _showNotApplicable ? all : split.shown;
    final firstError = steps.indexWhere(
      (s) => s.status == ClosingStepStatus.error || s.counts.errors > 0,
    );
    final stepIndex = steps.isEmpty
        ? -1
        : (_step ?? (firstError >= 0 ? firstError : 0)).clamp(
            0,
            steps.length - 1,
          );
    final step = stepIndex < 0 ? null : steps[stepIndex];
    // A step not run yet: what the last preview of the month found.
    final previewedStep =
        step == null || step.status != ClosingStepStatus.pending
        ? null
        : _previewed[month.period]?.steps
              .where((s) => s.code == step.code)
              .firstOrNull;
    // Shows next to the month's steps what re-closing a closed month would
    // change (`closing.impact.start`).
    final impactTab =
        beforeStart == null && (month.status.canReopen || _impact);
    final showImpact = impactTab && _impact;
    final content = AppTabSwitch(
      // «Кроки закриття» / what re-closing would change: the motion of a tab
      index: showImpact ? 1 : 0,
      child: showImpact
          ? _impactPanel(org, month)
          : _stepsPanel(
              context,
              org,
              month,
              detail,
              loaded,
              beforeStart,
              steps,
              hidden,
              stepIndex,
              step,
              previewedStep,
              meta,
              phone: pane != null,
            ),
    );
    return Padding(
      padding: const EdgeInsets.fromLTRB(12, 8, 12, 12),
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        mainAxisSize: pane == null ? MainAxisSize.max : MainAxisSize.min,
        children: [
          _monthHeader(context, org, month, busy),
          // Why the month needs the accountant: what changed after its closing,
          // or why the program left it after an update.
          if (month.note case final note? when note.text.isNotEmpty) ...[
            const SizedBox(height: 8),
            withSemanticsId(
              'status:month-note',
              NoticeBanner(
                key: const Key('month-note'),
                tone: month.checking || month.left
                    ? StatusTone.info
                    : StatusTone.warning,
                dense: true,
                text: note.text,
              ),
            ),
          ],
          const SizedBox(height: 8),
          if (impactTab) ...[
            _monthTabs(month, showImpact: showImpact),
            const SizedBox(height: 6),
          ],
          if (pane == null)
            Expanded(child: content)
          // On a phone, the steps and diagnostics take their natural height.
          // The impact report is a separate grid, as tall as the scroll leaves
          // room for (a strip of the page stays visible to scroll by).
          else if (showImpact)
            SizedBox(
              height: math.max(DsForm.tableMinHeight, pane - FormBody.flowGrip),
              child: content,
            )
          else
            content,
        ],
      ),
    );
  }

  /// The month shown, its state and its actions.
  Widget _monthHeader(
    BuildContext context,
    String org,
    ClosingMonth month,
    String? busy,
  ) {
    final scheme = Theme.of(context).colorScheme;
    final lock = month.lockDate;
    return Wrap(
      spacing: 8,
      runSpacing: 8,
      crossAxisAlignment: WrapCrossAlignment.center,
      children: [
        Icon(
          monthStatusIcon(month),
          color: scheme.toneColor(monthStatusTone(month)),
        ),
        // The month shown and its state: `status:month-title`,
        // `status:month-lock`, `status:closing-busy`.
        withSemanticsId(
          'status:month-title',
          SectionTitle(
            '${month.period.label} — ${month.statusLabel}',
            key: const Key('month-title'),
          ),
        ),
        if (lock != null && lock.isNotEmpty)
          withSemanticsId(
            'status:month-lock',
            Text(
              'Дата заборони редагування: ${Fmt.date(lock)}',
              style: TextStyle(color: scheme.onSurfaceVariant),
            ),
          ),
        if (busy != null)
          withSemanticsId(
            'status:closing-busy',
            Text(
              busy,
              key: const Key('closing-busy'),
              style: TextStyle(color: scheme.primary),
            ),
          ),
        const SizedBox(width: DsSpace.xl),
        const ActionButtons(
          only: ['preview', 'closeMonth', 'keepMonth', 'newRules', 'reopen'],
        ),
        _reportsMenu(month.period),
        // Adds the modules' buttons (the profit tax regime).
        ..._extensions.monthActions(
          ClosingMonthContext(
            context: context,
            ref: ref,
            org: org,
            profile: _profile,
            period: month.period,
          ),
        ),
      ],
    );
  }

  Widget _monthTabs(ClosingMonth month, {required bool showImpact}) =>
      AppTabBar(
        key: const Key('closing-tabs'),
        dense: true,
        tabs: [
          const AppTab('Кроки закриття', key: Key('closing-tab-steps')),
          AppTab(
            impactTitle,
            key: const Key('closing-tab-impact'),
            icon: month.needsReclose || month.left
                ? Icons.difference_outlined
                : null,
          ),
        ],
        selected: showImpact ? 1 : 0,
        onSelected: (i) => _update(() => _impact = i == 1),
      );

  /// «Що зміниться після перезакриття» of [month].
  Widget _impactPanel(String org, ClosingMonth month) {
    final scheme = Theme.of(context).colorScheme;
    if (!month.status.canReopen) {
      return Center(
        child: withSemanticsId(
          'status:closing-impact-none',
          Text(
            _noneToReclose
                ? 'Закриті місяці не потребують перезакриття: після закриття '
                      'документи не змінювались. Звіт впливу показує, що '
                      'зміниться, коли документ закритого місяця змінено '
                      'заднім числом.'
                : '${month.period.label} не закрито: звіт впливу '
                      'перезакриття будується для закритих місяців.',
            key: const Key('closing-impact-none'),
            textAlign: TextAlign.center,
            style: TextStyle(color: scheme.onSurfaceVariant),
          ),
        ),
      );
    }
    return Card(
      clipBehavior: Clip.antiAlias,
      child: ClosingImpactPanel(
        key: ValueKey('impact-panel-${month.period}'),
        org: org,
        period: month.period,
      ),
    );
  }

  Widget _stepsPanel(
    BuildContext context,
    String org,
    ClosingMonth month,
    AsyncValue<ClosingMonth>? detail,
    ClosingMonth? loaded,
    String? beforeStart,
    List<ClosingStepState> steps,
    List<ClosingStepState> hidden,
    int stepIndex,
    ClosingStepState? step,
    ClosingStepState? previewedStep,
    Map<String, ClosingStepDef> meta, {
    bool phone = false,
  }) {
    final scheme = Theme.of(context).colorScheme;
    return Builder(
      builder: (context) =>
          // Steps ↔ diagnostics with a draggable divider;
          // the share is kept as `split.closing.diag`.
          detail != null && loaded == null
          ? AsyncView<ClosingMonth>(
              value: detail,
              onRetry: () => ref.invalidate(
                closingMonthProvider((org: org, period: month.period)),
              ),
              data: (_) => const SizedBox.shrink(),
            )
          : beforeStart != null
          ? Center(
              child: withSemanticsId(
                'status:closing-before-start',
                Text(
                  '$beforeStart: залишки на початок обліку введено '
                  'документом «Введення залишків»',
                  key: const Key('closing-before-start'),
                  textAlign: TextAlign.center,
                  style: TextStyle(color: scheme.onSurfaceVariant),
                ),
              ),
            )
          : _stepsLayout(
              phone: phone,
              steps: _stepsCard(
                month,
                steps,
                hidden,
                stepIndex,
                meta,
                phone: phone,
              ),
              diagnostics: _diagnosticsCard(
                org,
                month,
                step,
                previewedStep,
                meta,
                phone: phone,
              ),
            ),
    );
  }

  Widget _stepsCard(
    ClosingMonth month,
    List<ClosingStepState> steps,
    List<ClosingStepState> hidden,
    int stepIndex,
    Map<String, ClosingStepDef> meta, {
    required bool phone,
  }) => Padding(
    padding: const EdgeInsets.only(right: 4),
    child: Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisSize: phone ? MainAxisSize.min : MainAxisSize.max,
      children: [
        _grow(
          phone,
          Card(
            clipBehavior: Clip.antiAlias,
            child: ClosingStepsTable(
              key: ValueKey('steps-${month.period}-${steps.length}'),
              steps: steps,
              meta: meta,
              showRanAt: true,
              // On a phone, every step is shown, within the page's
              // scroll.
              maxVisibleRows: phone ? steps.length : null,
              notApplicable: _showNotApplicable
                  ? {for (final s in hidden) s.code}
                  : const {},
              initialSelected: stepIndex < 0 ? 0 : stepIndex,
              onSelectionChanged: (i) => _update(() => _step = i),
              // The entries of a step are in the month's document.
              onActivate: switch (month.docId) {
                final doc? => (_) => unawaited(
                  context.push(AppRoutes.document(doc)),
                ),
                null => null,
              },
            ),
          ),
        ),
        if (hidden.isNotEmpty) _notApplicableLine(hidden),
      ],
    ),
  );

  /// How many steps of modules the organization does not use are folded.
  Widget _notApplicableLine(List<ClosingStepState> hidden) {
    final scheme = Theme.of(context).colorScheme;
    return Row(
      children: [
        Expanded(
          child: withSemanticsId(
            'status:closing-not-applicable',
            Text(
              notApplicableSummary(hidden),
              key: const Key('closing-not-applicable'),
              style: TextStyle(
                color: scheme.onSurfaceVariant,
                fontSize: DsFontSize.caption,
              ),
            ),
          ),
        ),
        keyedAction(
          TextButton(
            key: const Key('closing-not-applicable-toggle'),
            onPressed: () => _update(() {
              _showNotApplicable = !_showNotApplicable;
              _step = null;
            }),
            child: Text(_showNotApplicable ? 'Сховати' : 'Показати'),
          ),
        ),
      ],
    );
  }

  /// What the step chosen found; for a step not run yet, what the last preview
  /// of the month found.
  Widget _diagnosticsCard(
    String org,
    ClosingMonth month,
    ClosingStepState? step,
    ClosingStepState? previewedStep,
    Map<String, ClosingStepDef> meta, {
    required bool phone,
  }) {
    final scheme = Theme.of(context).colorScheme;
    final stepProcessors = [
      for (final p in _processors(org, step?.processors ?? const []))
        keyedAction(
          TextButton.icon(
            key: Key(p.id),
            onPressed: () => unawaited(p.open(month.period)),
            icon: Icon(p.icon),
            label: Text(p.label),
          ),
        ),
    ];
    return Padding(
      padding: const EdgeInsets.only(left: 4),
      child: Card(
        clipBehavior: Clip.antiAlias,
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          mainAxisSize: phone ? MainAxisSize.min : MainAxisSize.max,
          children: [
            Container(
              height: 30,
              padding: const EdgeInsets.symmetric(horizontal: 10),
              alignment: Alignment.centerLeft,
              color: scheme.surfaceContainerHigh,
              child: Row(
                children: [
                  Expanded(
                    child: withSemanticsId(
                      'status:diagnostics-title',
                      Text(
                        step == null
                            ? 'Діагностика'
                            : 'Діагностика: ${step.displayLabel(meta)}',
                        key: const Key('diagnostics-title'),
                        maxLines: 1,
                        overflow: TextOverflow.ellipsis,
                        style: const TextStyle(
                          fontWeight: DsFontWeight.strong,
                          fontSize: DsFontSize.caption,
                        ),
                      ),
                    ),
                  ),
                  // The processors of the step (`processors`):
                  // «Розрахунок за активами» of the depreciation; on
                  // a phone under the title.
                  if (!phone) ...stepProcessors,
                ],
              ),
            ),
            if (phone && stepProcessors.isNotEmpty)
              Padding(
                padding: const EdgeInsets.symmetric(horizontal: DsSpace.sm),
                child: Wrap(children: stepProcessors),
              ),
            if (previewedStep != null)
              Padding(
                key: const Key('diagnostics-previewed'),
                padding: const EdgeInsets.fromLTRB(10, 6, 10, 0),
                child: withSemanticsId(
                  'status:diagnostics-previewed',
                  Text(
                    'Крок ще не виконувався. За попереднім '
                    'переглядом: ${previewedStep.status.label.toLowerCase()}'
                    '${previewedStep.entries.isEmpty ? '' : ', проводок ${previewedStep.entries.length}'}',
                    style: TextStyle(
                      color: scheme.onSurfaceVariant,
                      fontSize: DsFontSize.caption,
                    ),
                  ),
                ),
              ),
            _grow(
              phone,
              step == null
                  ? const EmptyState(message: 'Кроки закриття не зареєстровано')
                  : DiagnosticList(
                      // `grid:closing.diagnostics/<p>`
                      semanticsId: 'closing.diagnostics',
                      shrinkWrap: phone,
                      diagnostics:
                          previewedStep?.diagnostics ?? step.diagnostics,
                      period: month.period,
                      emptyText: previewedStep != null
                          ? 'Зауважень немає'
                          : step.status == ClosingStepStatus.pending
                          ? 'Крок ще не виконувався'
                          : 'Зауважень немає',
                    ),
            ),
          ],
        ),
      ),
    );
  }

  /// The month's steps and the step's diagnostics: side by side with a divider;
  /// on a phone stacked, each as tall as its content, within the page's scroll.
  Widget _stepsLayout({
    required bool phone,
    required Widget steps,
    required Widget diagnostics,
  }) {
    if (phone) {
      return Column(
        crossAxisAlignment: CrossAxisAlignment.stretch,
        mainAxisSize: MainAxisSize.min,
        children: [
          steps,
          const SizedBox(height: DsSpace.md),
          diagnostics,
        ],
      );
    }
    // Steps ↔ diagnostics with a draggable divider;
    // the share is kept as `split.closing.diag`.
    return SplitPane(
      id: 'closing.diag',
      axis: Axis.horizontal,
      // Step names need the room; diagnostics are short.
      initialSecond: 0.4,
      minFirst: 420,
      minSecond: 280,
      collapsible: false,
      first: steps,
      second: diagnostics,
    );
  }

  Widget _reportsMenu(Period period) {
    final reports = ref.watch(reportsMetaProvider).value ?? const [];
    final byCode = {for (final r in reports) r.code: r};
    // Lists the reports of the page and of the modules (closingPage) in menu
    // order, leaving out any report the server does not have.
    final available = [
      for (final r in _extensions.reports)
        if (byCode[r.code] case final meta?) (meta, r.label),
    ];
    // `action:closing-reports`, its entries `action:closing-report-<code>`
    return withSemanticsId(
      'action:closing-reports',
      _reportsButton(period, available),
    );
  }

  Widget _reportsButton(Period period, List<(ReportMeta, String)> available) {
    // Puts «Довідка-розрахунок закриття місяця» first: the page's
    // `printClosing` action (Ctrl+P), offered here too because the closing
    // reports in BAS start with it.
    final host = ActionHost.maybeOf(context);
    final print = host?.actions
        .where((a) => a.id == 'printClosing' && a.enabled)
        .firstOrNull;
    return PopupMenuButton<Object>(
      key: const Key('closing-reports'),
      tooltip: 'Звіти за місяць',
      enabled: available.isNotEmpty || print != null,
      onSelected: (entry) {
        if (entry case final ReportMeta meta) {
          unawaited(
            context.push(
              AppRoutes.report(
                meta.code,
                params: periodReportParams(meta, period),
                run: true,
              ),
            ),
          );
        } else {
          unawaited(host?.run('printClosing'));
        }
      },
      // The keyboard walks the menu opened by a click too.
      itemBuilder: (context) => [
        ArrowMenu(
          entries: [
            if (print != null)
              PopupMenuItem<Object>(
                value: print.id,
                child: withSemanticsId(
                  'action:closing-report-print',
                  Text(
                    AppCommands.withKey(
                      context,
                      'Довідка-розрахунок закриття місяця',
                      AppCommands.print,
                    ),
                  ),
                ),
              ),
            for (final (meta, label) in available)
              PopupMenuItem<Object>(
                value: meta,
                child: withSemanticsId(
                  'action:closing-report-${meta.code}',
                  Text(label),
                ),
              ),
          ],
        ),
      ],
      child: const Padding(
        padding: EdgeInsets.symmetric(horizontal: 8, vertical: 6),
        child: Row(
          mainAxisSize: MainAxisSize.min,
          children: [
            Icon(Icons.table_chart_outlined, size: 18),
            SizedBox(width: 4),
            Text('Звіти'),
            Icon(Icons.arrow_drop_down, size: 18),
          ],
        ),
      ),
    );
  }
}

/// [child] fills the rest of its column; on a phone it is as tall as its
/// content.
Widget _grow(bool phone, Widget child) =>
    phone ? child : Expanded(child: child);
