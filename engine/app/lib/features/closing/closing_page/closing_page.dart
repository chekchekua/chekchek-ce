import 'dart:async';
import 'dart:math' as math;

import 'package:flutter/services.dart';
import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart' hide LoadingIndicator;

import '../../../core/menu.dart';
import '../../../core/format/formatters.dart';
import '../../../core/format/period.dart';
import '../../../core/json.dart';
import '../../../core/models/models.dart';
import '../../../core/models/org_profile.dart';
import '../../../core/models/sections.dart';
import '../../../core/modules/active_modules.dart';
import '../../../core/providers.dart';
import '../../../core/session.dart';
import '../../../core/ui/actions/action_buttons/action_buttons.dart';
import '../../../core/ui/actions/action_menu/action_menu.dart';
import '../../../core/ui/actions/action_target/action_target.dart';
import '../../../core/ui/actions/action_host/action_host.dart';
import '../../../core/ui/actions/app_action.dart';
import '../../../core/ui/actions/app_commands.dart';
import '../../../core/ui/actions/push_page.dart';
import '../../../core/ui/app_dialog/app_dialog.dart';
import '../../../core/ui/async_view/async_view.dart';
import '../../../core/ui/ds/ds.dart';
import '../../../core/ui/error_view/error_view.dart';
import '../../../core/ui/form_dialog/form_dialog.dart';
import '../../../core/ui/form_grid/form_grid.dart';
import '../../../core/ui/page_frame/page_frame.dart';
import '../../../core/ui/split_pane/split_pane.dart';
import '../../../core/routes.dart';
import '../../../core/print/print_actions.dart';
import '../../documents/document_journal_page/repost_dialog/repost_dialog.dart';
import '../../regforms/regforms_api.dart';
import '../../sections/section_slots.dart';
import '../../sections/sections_provider.dart';
import '../closing_api.dart';
import '../closing_plan.dart';
import '../closing_impact_panel/closing_impact_panel.dart';
import '../closing_impact_view/closing_impact_view.dart';
import 'closing_dialogs/closing_dialogs.dart';
import '../closing_models.dart';
import '../closing_month_grid.dart';
import '../closing_slots.dart';
import '../closing_steps_view.dart';
import '../integrity_check_dialog/integrity_check_dialog.dart';
import '../new_rules_dialog/new_rules_dialog.dart';
import '../../../core/ui/diagnostic_view/diagnostic_view.dart';
import '../../../core/format/plural.dart';

part 'closing_actions.dart';
part 'closing_month_panel.dart';

/// Report parameters for [period] according to the report's declared
/// parameters (`from`/`to`, `date`, `period`, `year`).
JsonMap periodReportParams(ReportMeta meta, Period period) => {
  for (final p in meta.params)
    if (switch (p.name) {
          'from' => period.fromIso,
          'to' || 'date' => period.toIso,
          'period' => period.toString(),
          'year' => period.year,
          _ => null,
        }
        case final Object value)
      p.name: value,
};

/// Steps a month would run when it has no recorded steps yet: registered
/// steps whose scope applies to the month, all pending.
List<ClosingStepState> plannedSteps(List<ClosingStepDef> meta, Period p) => [
  for (final s in meta)
    if (switch (s.scope) {
      ClosingStepScope.everyMonth => true,
      ClosingStepScope.quarterEnd => p.month % 3 == 0,
      ClosingStepScope.yearEnd => p.month == 12,
    })
      ClosingStepState(code: s.code, label: s.label, processors: s.processors),
];

/// A processor the page offers as a button (`processors` of the year and of
/// a step): the page its module draws ([processorScreen]) or the generic
/// `ProcessorPage` of `meta.sections`.
final class _Processor {
  const _Processor({
    required this.id,
    required this.label,
    required this.icon,
    required this.open,
  });

  final String id;
  final String label;
  final IconData icon;

  /// Opens the processor: a processor of a step on its month [period]
  /// (which becomes the working period, `shell/month_of_address.dart`), a
  /// processor of the year without one.
  final Future<void> Function(Period? period) open;
}

/// «Закриття періоду»: month grid of a year, steps and diagnostics of the
/// selected month, preview / close / reopen month and close year.
///
/// Keys: ←/→ month, PgUp/PgDn year (on the month grid), Ctrl+Enter close
/// month, F9 preview, Ctrl+Shift+F5 refresh.
class ClosingPage extends ConsumerStatefulWidget {
  const ClosingPage({
    super.key,
    this.initialPeriod,
    this.initialYear,
    this.initialTab,
  });

  /// Month to select (`?period=YYYY-MM`).
  final Period? initialPeriod;

  /// Year to show (`?year=YYYY`) when no period is given.
  final int? initialYear;

  /// `impact` (`?tab=impact`, the processor «Вплив виправлень минулих
  /// періодів»): the page opens on «Що зміниться після перезакриття» of
  /// [initialPeriod], or of the first closed month that needs a re-closing.
  final String? initialTab;

  /// The [initialTab] value that opens the re-closing impact.
  static const impactTab = 'impact';

  /// Key of the page's single scroll on a phone.
  static const phoneScrollKey = Key('closing-phone-scroll');

  @override
  ConsumerState<ClosingPage> createState() => _ClosingPageState();
}

/// What the page shows while an action of [id] does its work.
const _busyLabels = {
  'preview': 'Попередній розрахунок…',
  'closeMonth': 'Закриття місяця…',
  'keepMonth': 'Місяць лишається як є…',
  'newRules': 'Перерахунок за новими правилами…',
  'reopen': 'Відкриття місяця…',
  'closeYear': 'Закриття року…',
};

class _ClosingPageState extends ConsumerState<ClosingPage> {
  final _gridFocus = FocusNode(debugLabel: 'closing-months');

  /// Progress of the year closing on the server («6 з 13»), read while it runs
  /// (`job.list`); `null` if not known yet.
  final _yearProgress = ValueNotifier<(int, int?)?>(null);
  late Period _selected;
  int? _step;
  bool _showNotApplicable = false;

  /// «Що зміниться після перезакриття» is shown instead of the steps.
  late bool _impact = widget.initialTab == ClosingPage.impactTab;

  /// `?tab=impact` without a month: the page looks for the first closed
  /// month that needs a re-closing (`closing.impact.start` without `from`).
  late bool _seekImpact = _impact && widget.initialPeriod == null;

  /// The search found no closed month that needs a re-closing.
  bool _noneToReclose = false;

  /// The last preview of each month on this page: a step not run yet shows the
  /// diagnostics the preview found (instead of «Крок ще не виконувався» after
  /// the preview found four warnings). Dropped when the year is read again
  /// ([_refresh]: a closing, a reopening, Ctrl+Shift+F5).
  final _previewed = <Period, ClosingRunResult>{};

  int get _year => _selected.year;

  /// The session's providers, taken while the page exists: the status of a year
  /// is cached beyond the page (the dashboard shows it too), so what a closing
  /// changed is read again even if the page is gone while the server was
  /// closing.
  late final ProviderContainer _session;

  @override
  void initState() {
    super.initState();
    _session = ProviderScope.containerOf(context, listen: false);
    final working = ref.read(workingPeriodProvider);
    final year = widget.initialYear;
    _selected =
        widget.initialPeriod ??
        (year == null || year == working.year ? working : Period(year, 1));
  }

  @override
  void dispose() {
    _gridFocus.dispose();
    _yearProgress.dispose();
    super.dispose();
  }

  /// Rebuilds after [change]; the parts of the page call it ([setState] is for
  /// the class itself).
  void _update(VoidCallback change) => setState(change);

  void _select(Period p) {
    if (p == _selected) return;
    setState(() {
      _selected = p;
      _step = null;
    });
  }

  /// Rereads the year, and with it the steps of the selected month
  /// ([closingMonthProvider] follows the year; on Ctrl+Shift+F5 and after every
  /// closing action). Completes once the year has arrived, so an action ends on
  /// the state it produced: after «Відкрити місяць» the button cannot be
  /// pressed again while the old «Закритий» is still shown. A failure stays on
  /// the page ([AsyncView] with «Повторити»).
  Future<void> _refresh(String org) async {
    final key = (org: org, year: _year);
    _previewed.clear();
    _session.invalidate(closingStatusProvider(key));
    // A page that is gone does not wait.
    if (!mounted) return;
    try {
      await ref.read(closingStatusProvider(key).future);
    } on Object {
      // shown by the page
    }
  }

  KeyEventResult _onGridKey(KeyEvent event) {
    if (event is! KeyDownEvent && event is! KeyRepeatEvent) {
      return KeyEventResult.ignored;
    }
    final key = event.logicalKey;
    if (HardwareKeyboard.instance.isControlPressed ||
        HardwareKeyboard.instance.isAltPressed) {
      return KeyEventResult.ignored;
    }
    if (key == LogicalKeyboardKey.arrowLeft) {
      _select(_selected.previous());
    } else if (key == LogicalKeyboardKey.arrowRight) {
      _select(_selected.next());
    } else if (key == LogicalKeyboardKey.pageUp) {
      _select(Period(_year - 1, _selected.month));
    } else if (key == LogicalKeyboardKey.pageDown) {
      _select(Period(_year + 1, _selected.month));
    } else if (key == LogicalKeyboardKey.home) {
      _select(Period(_year, 1));
    } else if (key == LogicalKeyboardKey.end) {
      _select(Period(_year, 12));
    } else {
      return KeyEventResult.ignored;
    }
    return KeyEventResult.handled;
  }

  Map<String, ClosingStepDef> get _meta => ref.read(closingStepsByCodeProvider);

  OrgProfile get _profile =>
      OrgProfile.of(ref.read(activeOrganizationProvider).value);

  /// What the modules add to the page (closingPage).
  ClosingExtensions get _extensions =>
      closingExtensionsOf(ref.read(activeModulesProvider));

  // --- build ---------------------------------------------------------------

  @override
  Widget build(BuildContext context) {
    ref.listen(workingPeriodProvider, (prev, next) {
      if (prev != next) _select(next);
    });
    final orgAsync = ref.watch(activeOrganizationProvider);
    if (orgAsync.isLoading && !orgAsync.hasValue) {
      return const LoadingIndicator();
    }
    if (orgAsync.hasError && !orgAsync.hasValue) {
      return PageFrame(
        title: 'Закриття періоду',
        child: ErrorPanel(
          error: orgAsync.error!,
          onRetry: () => ref.invalidate(organizationsProvider),
        ),
      );
    }
    final org = orgAsync.value;
    if (org == null || org.id == null) {
      return const PageFrame(
        title: 'Закриття періоду',
        child: EmptyState(
          icon: Icons.business_outlined,
          message: 'Немає організацій. Створіть організацію в довідниках.',
        ),
      );
    }
    final orgId = org.id!;
    if (_seekImpact) _seekReclose(orgId);
    final statusKey = (org: orgId, year: _year);
    // Drops the previews when the year is read again (a change to the books,
    // `closingFollows`, a page action, Ctrl+Shift+F5): a preview made earlier
    // may show figures the database no longer has.
    ref.listen(closingStatusProvider(statusKey), (prev, next) {
      if (next.hasValue && !identical(prev?.value, next.value)) {
        _previewed.clear();
      }
    });
    final status = ref.watch(closingStatusProvider(statusKey));
    final loaded = status.value?.year == _year ? status.value : null;
    return ActionHost(
      actions: _actions(orgId, loaded),
      child: FocusScope(
        child: PageFrame(
          title: 'Закриття періоду',
          subtitle: '${org.name} · $_year рік',
          actions: [
            _yearSwitcher(),
            // Puts the host's «Оновити» and «⋮» (the actions no button shows:
            // «Перевірити облік») in one child.
            Row(
              mainAxisSize: MainAxisSize.min,
              children: [
                ActionTarget(
                  ids: const {'refresh'},
                  child: ToolbarIconButton(
                    tooltip: AppCommands.withKey(
                      context,
                      'Оновити',
                      AppCommands.refresh,
                    ),
                    icon: Icons.refresh,
                    onPressed: () => unawaited(_refresh(orgId)),
                  ),
                ),
                const ActionMoreButton(),
              ],
            ),
            ActionButtons(
              only: [
                for (final p in _processors(orgId, _yearProcessors(loaded)))
                  p.id,
                'closeYear',
              ],
            ),
          ],
          child: AsyncView<ClosingYearStatus>(
            value: status,
            onRetry: () => unawaited(_refresh(orgId)),
            data: (s) => _body(orgId, s, reloading: status.isLoading),
          ),
        ),
      ),
    );
  }

  /// Selects, once, the first closed month that needs re-closing (the server's
  /// `from` in `closing.impact.start` with `months: 0`, without the dry run);
  /// if there is none, says so.
  void _seekReclose(String org) {
    final report = ref.watch(closingRecloseSeekProvider(org));
    final value = report.value;
    if (value == null && !report.hasError) return;
    WidgetsBinding.instance.addPostFrameCallback((_) {
      if (!mounted || !_seekImpact) return;
      setState(() {
        _seekImpact = false;
        final from = value?.from;
        if (from != null) {
          _selected = from;
          _step = null;
        } else {
          _noneToReclose = value?.upToDate ?? false;
        }
      });
    });
  }

  Widget _yearSwitcher() => Row(
    mainAxisSize: MainAxisSize.min,
    children: [
      ToolbarIconButton(
        key: const Key('closing-year-prev'),
        tooltip: AppCommands.withKey(
          context,
          'Попередній рік',
          const SingleActivator(LogicalKeyboardKey.pageUp),
        ),
        icon: Icons.chevron_left,
        onPressed: () => _select(Period(_year - 1, _selected.month)),
      ),
      withSemanticsId(
        'status:closing-year',
        Text(
          '$_year',
          key: const Key('closing-year'),
          style: const TextStyle(fontWeight: DsFontWeight.strong),
        ),
      ),
      ToolbarIconButton(
        key: const Key('closing-year-next'),
        tooltip: AppCommands.withKey(
          context,
          'Наступний рік',
          const SingleActivator(LogicalKeyboardKey.pageDown),
        ),
        icon: Icons.chevron_right,
        onPressed: () => _select(Period(_year + 1, _selected.month)),
      ),
    ],
  );

  /// [reloading]: the year is being read again (the old state stays on screen until the new one arrives), so the progress line runs.
  Widget _body(
    String org,
    ClosingYearStatus status, {
    bool reloading = false,
  }) => Builder(
    builder: (context) => ValueListenableBuilder<int>(
      // The running action's progress is hidden while it has a dialog open.
      valueListenable: DialogHost.openCount,
      builder: (context, _, _) => ValueListenableBuilder<(int, int?)?>(
        valueListenable: _yearProgress,
        builder: (context, progress, _) {
          final host = ActionHost.of(context);
          var busy = host.busy && !host.waitsForDialog
              ? _busyLabels[host.busyId]
              : null;
          if (busy != null && host.busyId == 'closeYear') {
            if (progress case (final done, final total)) {
              busy = total == null
                  ? 'Закриття року… виконано кроків: $done'
                  : 'Закриття року… крок ${done + 1} з $total';
            }
          }
          return _yearBody(context, org, status, busy, reloading: reloading);
        },
      ),
    ),
  );

  Widget _yearBody(
    BuildContext context,
    String org,
    ClosingYearStatus status,
    String? busy, {
    bool reloading = false,
  }) {
    final scheme = Theme.of(context).colorScheme;
    final month = status.month(_selected);
    // Alt+PgUp / Alt+PgDn switch «Кроки закриття» and «Що зміниться після
    // перезакриття» from anywhere on the page: the grid of the months too
    final tabbed =
        beforeStartReason(status, month.period) == null &&
        (month.status.canReopen || _impact);
    return TabKeys.controlled(
      count: tabbed ? 2 : 1,
      selected: tabbed && _impact ? 1 : 0,
      onSelected: (i) => setState(() => _impact = i == 1),
      child: _yearColumn(context, org, status, month, busy, scheme, reloading),
    );
  }

  /// A phone, in portrait or landscape (a phone-sized window, as for forms:
  /// `FormBody.flowsIn`): the page is a single scroll with the months, the
  /// month, its steps and the step's diagnostics stacked, each as tall as its
  /// content (at 390 px the steps must be visible, and in landscape they must
  /// not end up below the edge).
  bool get _phone => FormBody.flowsIn(context);

  Widget _yearColumn(
    BuildContext context,
    String org,
    ClosingYearStatus status,
    ClosingMonth month,
    String? busy,
    ColorScheme scheme,
    bool reloading,
  ) {
    if (_phone) {
      return LayoutBuilder(
        builder: (context, box) => SingleChildScrollView(
          key: ClosingPage.phoneScrollKey,
          child: _yearParts(
            context,
            org,
            status,
            month,
            busy,
            scheme,
            reloading,
            pane: box.maxHeight,
          ),
        ),
      );
    }
    return _yearParts(context, org, status, month, busy, scheme, reloading);
  }

  /// The months, the year summary and the month. [pane] is the height of the
  /// phone's scroll ([_phone]) and `null` elsewhere, where the month takes the
  /// rest of the page.
  Widget _yearParts(
    BuildContext context,
    String org,
    ClosingYearStatus status,
    ClosingMonth month,
    String? busy,
    ColorScheme scheme,
    bool reloading, {
    double? pane,
  }) {
    final panel = _monthPanel(context, org, status, month, busy, pane: pane);
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisSize: pane == null ? MainAxisSize.max : MainAxisSize.min,
      children: [
        Padding(
          padding: const EdgeInsets.fromLTRB(12, 10, 12, 4),
          child: Focus(
            focusNode: _gridFocus,
            autofocus: true,
            onKeyEvent: (_, e) => _onGridKey(e),
            child: ListenableBuilder(
              listenable: _gridFocus,
              builder: (context, _) => DecoratedBox(
                decoration: BoxDecoration(
                  borderRadius: BorderRadius.circular(
                    DsShape.of(context).radiusCard,
                  ),
                  border: Border.all(
                    color: _gridFocus.hasFocus
                        ? scheme.primary.withValues(alpha: 0.4)
                        : Colors.transparent,
                  ),
                ),
                child: ClosingMonthGrid(
                  status: status,
                  selected: _selected,
                  onSelect: (p) {
                    _gridFocus.requestFocus();
                    _select(p);
                  },
                ),
              ),
            ),
          ),
        ),
        Padding(
          padding: const EdgeInsets.symmetric(horizontal: 14),
          child: withSemanticsId(
            'status:closing-year-summary',
            Text(
              '${closedCountText(status)}'
              '${status.lastClosed == null ? '' : ' · останній закритий: ${status.lastClosed!.period.label}'}'
              '${accountingStartNote(status) == null ? '' : ' · ${accountingStartNote(status)}'}',
              style: TextStyle(
                color: scheme.onSurfaceVariant,
                fontSize: DsFontSize.caption,
              ),
            ),
          ),
        ),
        BusyBar(busy: busy != null || reloading),
        if (pane == null) Expanded(child: panel) else panel,
      ],
    );
  }
}
