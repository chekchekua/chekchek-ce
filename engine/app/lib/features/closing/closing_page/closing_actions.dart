part of 'closing_page.dart';

/// The actions of the page and what they run: the preview, the closing of a month
/// and of the year, the reopening.
extension _ClosingActions on _ClosingPageState {
  /// The year processors: those of the loaded [status], or, before it loads,
  /// those of `meta.closingSteps` (the same list).
  List<String> _yearProcessors(ClosingYearStatus? status) =>
      status?.processors ??
      yearProcessorsOf(ref.read(closingStepsMetaProvider).value ?? const []);

  /// Buttons for the processors [codes] of [org]: each opens its module's page
  /// (processorScreen) or, without one, the generic `ProcessorPage` for the
  /// processor in `meta.sections`; a processor the menu does not have either is
  /// left out. Both open over this page ([_openOver]).
  List<_Processor> _processors(String org, List<String> codes) {
    final modules = ref.read(activeModulesProvider);
    return [
      for (final code in codes)
        if (processorScreenOf(modules, code) case final screen?)
          _Processor(
            id: screen.button?.id ?? 'processor-$code',
            label: screen.button?.label ?? _processorLabel(code),
            icon: screen.button?.icon ?? Icons.play_circle_outline,
            // Opens the module's page for the month over this page, so «←»
            // returns to the same month and step.
            open: (period) => _openOver(org, screen.location(period: period)),
          )
        else if (_menuProcessor(code) case (final section, final item))
          _Processor(
            id: 'processor-$code',
            label: item.label,
            icon: Icons.play_circle_outline,
            open: (_) async {
              ref.read(lastSectionProvider.notifier).set(section);
              await _openOver(org, AppRoutes.processor(section, code));
            },
          ),
    ];
  }

  /// Opens a processor's page ([location]) over this one and, on return, reads
  /// the year again ([_refresh]): what was done there (an asset card changed
  /// from «Розрахунок за активами», the costing recalculated, a document
  /// reposted) may change the steps and the state of the months, and the page
  /// shows them without Ctrl+Shift+F5.
  Future<void> _openOver(String org, String location) async {
    await pushPage<void>(context, location);
    if (!mounted) return;
    await _refresh(org);
  }

  /// The processor [code] of `meta.sections` that the generic
  /// `ProcessorPage` runs (it has a method): its section and item.
  (String, SectionItem)? _menuProcessor(String code) {
    for (final s
        in ref.watch(sectionsProvider).value ?? const <SectionInfo>[]) {
      for (final i in s.items) {
        if (i.kind == MenuItemKind.processor &&
            i.code == code &&
            i.method != null) {
          return (s.code, i);
        }
      }
    }
    return null;
  }

  /// The name of the processor [code] in `meta.sections`, or the code.
  String _processorLabel(String code) {
    for (final s
        in ref.watch(sectionsProvider).value ?? const <SectionInfo>[]) {
      for (final i in s.items) {
        if (i.kind == MenuItemKind.processor && i.code == code) {
          return i.label;
        }
      }
    }
    return code;
  }

  // --- actions -------------------------------------------------------------

  Future<String?> _preview(String org, ClosingYearStatus status) async {
    final period = _selected;
    final result = await ref.read(closingApiProvider).preview(org, period);
    if (!mounted) return null;
    final held = status.month(period).held;
    // A second dry run of the server, only for a month an exported report
    // keeps on the former calculation.
    final difference = held == null
        ? null
        : await ref.read(closingApiProvider).newRulesDifference(org, period);
    if (!mounted) return null;
    // Uses the same rule as the page's «Закрити місяць», the server's reason,
    // so a month blocked there is not offered for closing from its preview
    // either.
    final blocked = closeBlockedReason(status, period);
    final canClose = blocked == null;
    final proceed = await showClosingResultDialog(
      context,
      title: 'Попередній перегляд закриття: ${period.label}',
      note: [
        'Розрахунок виконано без збереження: рухи не записано.',
        if (held != null) ...['${held.text}.', '$difference.'],
      ].join(' '),
      sections: [
        RunSection(title: period.label, result: result, period: period),
      ],
      meta: _meta,
      proceedLabel: canClose ? 'Закрити місяць' : null,
      proceedBlocked: blocked,
    );
    if (mounted) _update(() => _previewed[period] = result);
    if (proceed && mounted) await _close(org, status);
    return null;
  }

  Future<String?> _printClosing(String docId) async {
    await openPrintForm(
      context,
      ref.read(pdfOpenerProvider),
      DocumentPrint(docId),
    );
    return null;
  }

  /// «Закрити місяць»: the server's plan (`closing.plan.get`) is shown word for
  /// word and then run one month per call, with progress and «Зупинити»
  /// (`closing.plan.step`). The screen keeps no separate list of months.
  Future<String?> _close(String org, ClosingYearStatus status) async {
    final target = _selected;
    if (closeBlockedReason(status, target) != null) return null;
    final api = ref.read(closingApiProvider);
    final plan = await api.plan(org, target);
    if (!mounted) return null;
    final reclose =
        status.month(target).status == ClosingMonthStatus.needsReclose;
    // Before a re-closing is confirmed, it can show what it would change
    // (`closing.impact.start`, a dry run on the server): the tab's report, or
    // «Порахувати» in the dialog. The closing need not wait for it.
    final lock = await showCloseMonthDialog(
      context,
      target: target,
      plan: plan,
      reclose: reclose,
      notEnded: notEndedNotice(status, target),
      held: status.month(target).held?.text,
      org: reclose ? org : null,
    );
    if (lock == null || !mounted) return null;
    // For an opening in a year with filed statements, the reason is asked
    // first.
    String? reason;
    if (plan.reasonNeeded case final why?) {
      reason = await _askReason(why);
      if (reason == null || !mounted) return null;
    }
    final run = await _runPlanShown(
      org,
      target,
      plan,
      lock: lock,
      reason: reason,
    );
    if (!mounted) return null;
    await _showRun(plan, run, target);
    return null;
  }

  /// «Лишити як є»: the accountant accepts a month an update of the program
  /// left closed by the former calculation.
  Future<String?> _keep(String org, Period period) async {
    try {
      await ref.read(closingApiProvider).keepMonth(org, period);
      return '${period.label} лишено як є';
    } finally {
      await _refresh(org);
    }
  }

  /// «Нові правила…»: the exported report was made only to look at, so the
  /// month and the ones after it are counted by the new rules. The documents
  /// keep their entries until they are posted again, which is offered next.
  Future<String?> _newRules(String org, HeldMonth held) async {
    final from = await showNewRulesDialog(context, held: held);
    if (from == null || !mounted) return null;
    try {
      await ref.read(closingApiProvider).applyNewRules(org, from);
    } finally {
      await _refresh(org);
    }
    if (!mounted) return null;
    await showRepostDialog(
      context,
      org: org,
      from: from.fromIso,
      to: held.through.toIso,
    );
    return 'Нові правила діють з місяця: ${from.label}';
  }

  Future<PlanRun> _runPlanShown(
    String org,
    Period target,
    ClosingPlan plan, {
    required bool lock,
    required String? reason,
  }) async {
    final api = ref.read(closingApiProvider);
    // The page runs the plan, the dialog shows it: the status of the year is
    // read again when the run really ends, even if the page went meanwhile.
    final progress = PlanRunProgress(plan);
    final reports = <PlanStepReport>[];
    Object? error;
    final running = () async {
      try {
        await runPlan(
          plan,
          runStep: (code) =>
              api.planStep(org, target, code: code, lock: lock, reason: reason),
          stop: () => progress.stop,
          onStep: (r) {
            reports.add(r);
            progress.stepped(r);
          },
        );
      } on Object catch (e) {
        error = e;
      }
    }();
    final shown = showPlanRunDialog(
      context,
      progress: progress,
      until: running,
    );
    try {
      await running;
    } finally {
      await _refresh(org);
    }
    // The result after the dialog of the run is gone.
    await shown;
    final last = reports.lastOrNull;
    return PlanRun(
      closes: plan.closes,
      reports: reports,
      error: error,
      stopped:
          progress.stop &&
          error == null &&
          (last == null || (!last.failed && last.next != null)),
    );
  }

  /// What the run of the plan did: a section for each month it closed, and
  /// where and why it stopped.
  Future<void> _showRun(ClosingPlan plan, PlanRun run, Period target) async {
    final sections = [
      for (final r in run.reports)
        if (r.month case final month?)
          RunSection(
            title: r.step.period.label,
            result: month,
            period: r.step.period,
          ),
    ];
    final opened = [for (final r in run.reports) ...r.reopened];
    final failed = run.reports.lastOrNull?.failed ?? false;
    final failedAt = failed ? run.reports.last.step.period : null;
    final notes = <String>[
      if (opened.isNotEmpty) 'Відкрито: ${periodList(opened)}.',
      // The server's headline (the step, its first error and the advice) heads
      // the month's section, so the note adds only where a run of several
      // months stopped (otherwise the advice would appear twice).
      if (failedAt != null && failedAt != target)
        'Закриття зупинено на місяці «${failedAt.label}»: наступні місяці '
            'не закривались.',
      if (failedAt == target && (run.reports.last.month?.error ?? '').isEmpty)
        'Усуньте помилки і повторіть закриття.',
      if (run.stopped)
        'План зупинено: виконано ${run.reports.lastOrNull?.done ?? 0} з '
            '${plan.steps.length} кроків. Закриті місяці лишились закритими; '
            '«Закрити місяць» на ${target.label} продовжить план.',
      if (run.error == null && !run.stopped && !failed && !run.complete)
        'План виконано не до кінця. Не закрито: ${periodList(run.unclosed)}. '
            '${run.reason ?? 'Оновіть сторінку й закрийте решту місяців.'}',
    ];
    final title = !run.complete
        ? (run.stopped ? 'План зупинено' : 'Закриття не завершено')
        : sections.length > 1
        ? 'Закрито ${counted(sections.length, 'місяць', 'місяці', 'місяців')}'
        : 'Місяць закрито: ${target.label}';
    if (run.complete && sections.isNotEmpty) {
      showInfoSnack(context, title);
    }
    await showClosingResultDialog(
      context,
      title: title,
      sections: sections,
      meta: _meta,
      error: run.error,
      note: notes.isEmpty ? null : notes.join(' '),
    );
  }

  /// Asks for the reason of an opening in a year with filed statements; [why]
  /// is the server's explanation. Returns `null` if the accountant cancels.
  Future<String?> _askReason(String why) => showAppDialog<String>(
    context,
    builder: (_) => FormDialog<String>(
      id: 'reopen-reason',
      title: 'Відкрити місяць року з поданою звітністю',
      saveLabel: 'Відкрити',
      message: why,
      fields: const [
        FieldMeta(
          name: 'reason',
          label: 'Причина відкриття (запише журнал)',
          kind: FieldKind.string,
          required: true,
        ),
      ],
      save: (values) async => '${values['reason'] ?? ''}'.trim(),
    ),
  );

  /// «Відкрити місяць»: the server's reopening plan (the months it reopens) is
  /// confirmed and then run (`closing.plan.step`).
  Future<String?> _reopen(String org, ClosingYearStatus status) async {
    final target = _selected;
    if (reopenBlockedReason(status, target) != null) return null;
    final api = ref.read(closingApiProvider);
    final plan = await api.plan(org, target, goal: ClosingPlanGoal.reopen);
    if (!mounted || !plan.feasible) return null;
    final months = plan.opening?.reopens ?? [target];
    final filed = await _filedReports(org, months);
    if (!mounted) return null;
    // Gets the month's steps that wrote entries, as the server names them: the
    // next closing runs them again.
    final steps = await ref.read(
      closingMonthProvider((org: org, period: target)).future,
    );
    if (!mounted) return null;
    if (!await showReopenDialog(
      context,
      target: target,
      months: months,
      filed: filed,
      today: ref.read(businessTodayProvider),
      redone: [
        for (final s in steps.steps)
          if (s.status == ClosingStepStatus.done &&
              ((s.movements ?? 0) > 0 || s.entries.isNotEmpty))
            s.displayLabel(_meta),
      ],
    )) {
      return null;
    }
    if (!mounted) return null;
    try {
      String? reason;
      if (plan.reasonNeeded case final why?) {
        reason = await _askReason(why);
        if (reason == null || !mounted) return null;
      }
      final report = await api.planStep(
        org,
        target,
        code: plan.code,
        goal: ClosingPlanGoal.reopen,
        reason: reason,
      );
      final reopened = report.reopened;
      return reopened.isEmpty
          ? 'Місяць відкрито: ${target.label}'
          : 'Відкрито: ${periodList(reopened)}';
    } finally {
      await _refresh(org);
    }
  }

  /// The reports exported for [months] (from the journal of submissions), one
  /// line per report, newest first. A failure of the journal does not stop the
  /// reopening; only the reminder is left out.
  Future<List<FiledReport>> _filedReports(
    String org,
    List<Period> months,
  ) async {
    final api = ref.read(regformsApiProvider);
    final lines = <String>[];
    final reports = <FiledReport>[];
    try {
      for (final year in {for (final m in months) m.year}) {
        for (final s in await api.submissions(
          org: org,
          year: year,
          mainOnly: true,
        )) {
          if (!months.any((m) => reportPeriodCovers(s.period, m))) continue;
          final line =
              '${s.title.isEmpty ? s.form : s.title} за ${s.periodLabel}'
              '${s.fileName.isEmpty ? '' : ' (${s.fileName})'}';
          if (!lines.contains(line)) {
            lines.add(line);
            reports.add(
              FiledReport(
                line,
                form: s.form,
                deadline: s.deadline,
                rejected: s.status == RegformStatus.rejected,
              ),
            );
          }
        }
      }
    } on Object {
      return const [];
    }
    return reports;
  }

  Future<String?> _closeYear(String org, ClosingYearStatus status) async {
    final year = status.year;
    // Closing the year first closes these months, taken from the server's plan
    // for December, not from a list the screen builds.
    final december = await ref
        .read(closingApiProvider)
        .plan(org, Period(year, 12));
    if (!mounted) return null;
    if (!await showCloseYearDialog(
      context,
      year: year,
      unclosed: december.feasible ? december.closes : const [],
      stale: [
        for (final m in status.months)
          if (m.needsReclose || m.checking) m.period,
      ],
      profile: _profile,
    )) {
      return null;
    }
    if (!mounted) return null;
    final ClosingRunResult result;
    final api = ref.read(closingApiProvider);
    // The closing of a year is a long operation of the server, a month a step:
    // its progress is read while the call waits for it.
    final poll = Timer.periodic(const Duration(seconds: 1), (_) async {
      try {
        final now = await api.yearProgress();
        if (mounted && now != null) _yearProgress.value = now;
      } on Object {
        // The progress is a hint: the call itself reports what failed.
      }
    });
    try {
      result = await api.closeYear(org, year);
    } finally {
      poll.cancel();
      _yearProgress.value = null;
      await _refresh(org);
    }
    if (!mounted) return null;
    await showClosingResultDialog(
      context,
      title: result.notClosed
          ? 'Рік не закрито: $year'
          : result.hasErrors
          ? 'Закриття $year року: є помилки'
          : 'Рік закрито: $year',
      sections: [
        RunSection(
          title: 'Закриття $year року',
          result: result,
          period: Period(year, 12),
        ),
      ],
      meta: _meta,
    );
    return null;
  }

  /// «Перевірити облік»: the full check of the books, with its progress and
  /// what it found.
  Future<String?> _checkIntegrity(String org) async {
    final api = ref.read(closingApiProvider);
    await showIntegrityCheckDialog(
      context,
      run: (control) => api.integrityCheck(org, control: control),
    );
    return null;
  }

  /// Page actions for the selected month and the year's loaded [status] (`null`
  /// while it loads).
  List<AppAction> _actions(String org, ClosingYearStatus? status) {
    final period = _selected;
    final previewBlocked = status == null
        ? 'Стан року ще завантажується'
        : previewBlockedReason(status, period);
    final reopenBlocked = status == null
        ? 'Стан року ще завантажується'
        : reopenBlockedReason(status, period);
    final beforeStart = status == null
        ? null
        : beforeStartReason(status, period);
    final reclose =
        status != null &&
        status.month(period).status == ClosingMonthStatus.needsReclose;
    // A month the program still checks after its update, or left as it was
    // closed, is not to be closed again: the command stays, but does not stand
    // out.
    final month = status?.month(period);
    final asked = !reclose || (month?.needsReclose ?? false);
    final closed = status != null && yearClosed(status);
    final yearBefore = status != null && yearBeforeStart(status);
    // The reasons come from the server (`availableActions`): the page offers
    // what the methods accept and explains it in their words.
    final closeBlocked = status == null
        ? 'Стан року ще завантажується'
        : closeBlockedReason(status, period);
    final yearNotEnded = status == null ? null : yearCloseBlockedReason(status);
    return [
      AppAction(
        id: 'refresh',
        label: 'Оновити',
        icon: Icons.refresh,
        shortcut: AppCommands.refresh,
        run: () async {
          await _refresh(org);
          return null;
        },
      ),
      // The processors of the year (`processors` of `closing.month.list`):
      // «Перевірити собівартість».
      for (final p in _processors(org, _yearProcessors(status)))
        AppAction(
          id: p.id,
          label: p.label,
          icon: p.icon,
          run: () async {
            // Opens a page for the whole organization, not for a month.
            await p.open(null);
            return null;
          },
        ),
      AppAction(
        id: 'integrityCheck',
        label: 'Перевірити облік',
        icon: Icons.fact_check_outlined,
        hint:
            'Повна перевірка обліку: проводки, регістри, звіти й сальдо '
            'за всі місяці',
        run: () => _checkIntegrity(org),
      ),
      AppAction(
        id: 'closeYear',
        label: closed ? '$_year рік закрито' : 'Закрити $_year рік',
        icon: Icons.event_available_outlined,
        primary: true,
        enabled:
            status != null && !closed && !yearBefore && yearNotEnded == null,
        disabledReason: yearBefore
            ? '$_year рік — до початку обліку: закривати його не потрібно'
            : closed
            ? 'Усі місяці $_year року закрито'
            : yearNotEnded,
        hint: 'Закрити всі незакриті місяці року і виконати річні перевірки',
        run: () => _closeYear(org, status!),
      ),
      AppAction(
        id: 'preview',
        label: 'Попередній перегляд',
        icon: Icons.visibility_outlined,
        // On a month that cannot be previewed, the key says why (ActionHost).
        shortcut: AppCommands.compute,
        enabled: previewBlocked == null,
        disabledReason: previewBlocked,
        hint: 'Розрахунок без збереження',
        run: () => _preview(org, status!),
      ),
      AppAction(
        id: 'closeMonth',
        label: reclose ? 'Перезакрити місяць' : 'Закрити місяць',
        icon: Icons.lock_outline,
        shortcut: AppCommands.submit,
        primary: asked,
        enabled: closeBlocked == null,
        disabledReason: closeBlocked ?? beforeStart,
        run: () => _close(org, status!),
      ),
      if (month != null && month.left && !month.kept)
        AppAction(
          id: 'keepMonth',
          label: 'Лишити як є',
          icon: Icons.check,
          hint: 'Проводки місяця не зміняться, а нагадування про нього зникне',
          run: () => _keep(org, period),
        ),
      if (month?.held case final held?)
        AppAction(
          id: 'newRules',
          label: 'Нові правила…',
          icon: Icons.update,
          hint:
              'Файл звіту вивантажено лише для перевірки: рахувати місяць за '
              'новими правилами програми',
          run: () => _newRules(org, held),
        ),
      // «Довідка-розрахунок закриття місяця» for the month on the page: the
      // print form of its «Закриття місяця» document. Ctrl+P prints it, as it
      // prints the current document on any page, so it is not available only
      // from the document journal.
      AppAction(
        id: 'printClosing',
        label: 'Довідка-розрахунок',
        icon: Icons.print_outlined,
        shortcut: AppCommands.print,
        enabled: _closingDocOf(status, period) != null,
        disabledReason: status == null
            ? 'Стан року ще завантажується'
            : 'Довідка-розрахунок — після закриття місяця',
        hint: 'Друк довідки-розрахунку закриття місяця',
        run: () => _printClosing(_closingDocOf(status, period)!),
      ),
      AppAction(
        id: 'reopen',
        label: 'Відкрити місяць',
        icon: Icons.lock_open_outlined,
        destructive: true,
        enabled: reopenBlocked == null,
        disabledReason: reopenBlocked,
        hint: 'Скасувати закриття місяця',
        run: () => _reopen(org, status!),
      ),
    ];
  }
}

/// The document «Закриття місяця» of [period], or `null` if there is none.
String? _closingDocOf(ClosingYearStatus? status, Period period) {
  if (status == null) return null;
  for (final m in status.months) {
    if (m.period == period) return m.docId;
  }
  return null;
}
