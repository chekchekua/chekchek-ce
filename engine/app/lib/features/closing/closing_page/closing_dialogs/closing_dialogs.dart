import 'dart:async';
import 'dart:math' as math;

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../../../core/format/formatters.dart';
import '../../../../core/format/period.dart';
import '../../../../core/models/org_profile.dart';
import '../../../../core/ui/app_dialog/app_dialog.dart';
import '../../../../core/ui/ds/ds.dart';
import '../../../../core/ui/error_view/error_view.dart';
import '../../closing_api.dart';
import '../../closing_impact_panel/closing_impact_panel.dart';
import '../../closing_models.dart';
import '../../closing_plan.dart';
import '../../closing_steps_view.dart';
import '../../../../core/ui/diagnostic_view/diagnostic_view.dart';
import '../../../../core/format/plural.dart';

/// Highlighted note inside a confirmation dialog.
class _Notice extends StatelessWidget {
  const _Notice({super.key, required this.text});

  final String text;

  /// With a text key the note is `status:<key>` in the semantics tree.
  @override
  Widget build(BuildContext context) => Padding(
    padding: const EdgeInsets.only(top: DsSpace.lg),
    child: withSemanticsId(
      keyedId('status', key),
      NoticeBanner(tone: StatusTone.warning, text: text),
    ),
  );
}

/// Asks to close [target] following [plan], the server's plan
/// (`closing.plan.get`): shows its text and steps word for word, with the
/// button named by the plan («Відкрити лютий, перезакрити січень і закрити 11
/// місяців») or disabled with its reason. Returns the `lock` option, or `null`
/// if cancelled. A re-closing of [org] shows what it would change
/// ([ClosingImpactPanel]): the report already computed on the «Що зміниться
/// після перезакриття» tab, or «Порахувати». The dialog does not start the
/// trial re-closing by itself (up to a minute on a full database), and the
/// closing can be confirmed without it.
Future<bool?> showCloseMonthDialog(
  BuildContext context, {
  required Period target,
  required ClosingPlan plan,
  required bool reclose,
  String? notEnded,
  String? held,
  String? org,
}) {
  return showAppDialog<bool>(
    context,
    builder: (context) => _CloseMonthDialog(
      target: target,
      plan: plan,
      reclose: reclose,
      notEnded: notEnded,
      held: held,
      org: org,
    ),
  );
}

class _CloseMonthDialog extends ConsumerStatefulWidget {
  const _CloseMonthDialog({
    required this.target,
    required this.plan,
    required this.reclose,
    this.notEnded,
    this.held,
    this.org,
  });

  final Period target;
  final ClosingPlan plan;
  final bool reclose;

  /// The organization whose re-closing impact is shown.
  final String? org;

  /// The warning that the month has not ended yet ([notEndedNotice]).
  final String? notEnded;

  /// Why the month goes on by the former calculation ([HeldMonth.text]).
  final String? held;

  @override
  ConsumerState<_CloseMonthDialog> createState() => _CloseMonthDialogState();
}

class _CloseMonthDialogState extends ConsumerState<_CloseMonthDialog> {
  bool _lock = true;

  @override
  Widget build(BuildContext context) {
    final plan = widget.plan;
    final verb = widget.reclose ? 'Перезакриття' : 'Закриття';
    final runs = plan.feasible && plan.steps.isNotEmpty;
    // The re-closing impact report needs room for its tables, but before
    // «Порахувати» the dialog has only the explanation and the button, so it
    // stays as tall as its content (a large dialog would be mostly empty).
    final org = widget.org;
    final report =
        widget.reclose &&
        org != null &&
        ref
                .watch(closingImpactProvider((org: org, from: widget.target)))
                .report !=
            null;
    return AppDialog(
      key: const Key('close-month-dialog'),
      title: '$verb місяця: ${widget.target.label}',
      size: report ? DialogSize.large : DialogSize.medium,
      primary: DialogPrimary.button(
        key: const Key('close-month-confirm'),
        autofocus: runs,
        onPressed: runs ? () => Navigator.of(context).pop(_lock) : null,
        label: Text(plan.label),
      ),
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            widget.reclose
                ? 'Перезакриття заново виконає кроки закриття й замінить '
                      'їхні рухи в документі «Закриття місяця».'
                : 'Буде виконано регламентні операції, які стосуються '
                      'організації, і визначено фінансовий результат. Рухи '
                      'записуються '
                      'документом «Закриття місяця»; повторне закриття '
                      'замінює їх.',
          ),
          if (widget.org case final org? when widget.reclose)
            Padding(
              key: const Key('close-month-impact'),
              padding: const EdgeInsets.only(top: DsSpace.lg),
              child: ConstrainedBox(
                constraints: const BoxConstraints(maxHeight: 460),
                child: Card(
                  margin: EdgeInsets.zero,
                  clipBehavior: Clip.antiAlias,
                  child: ClosingImpactPanel(
                    org: org,
                    period: widget.target,
                    inDialog: true,
                  ),
                ),
              ),
            ),
          if (widget.notEnded case final notice?)
            _Notice(key: const Key('close-month-not-ended'), text: notice),
          if (widget.held case final held?)
            _Notice(key: const Key('close-month-held'), text: held),
          if (plan.progress case final progress?)
            _Notice(
              key: const Key('close-month-resumed'),
              text:
                  'План «${progress.label}» уже виконувався: зроблено '
                  '${progress.done} з ${progress.total} кроків'
                  '${progress.stopped == null ? '' : ' (зупинено: ${progress.stopped})'}'
                  '. Нижче — що лишилось.',
            ),
          if (!runs)
            _Notice(
              key: const Key('close-month-blocked'),
              text: plan.blocked ?? 'Зараз недоступно',
            )
          else if (plan.steps.length > 1) ...[
            _Notice(key: const Key('close-month-plan'), text: plan.text),
            Padding(
              key: const Key('close-month-steps'),
              padding: const EdgeInsets.only(top: DsSpace.md),
              child: withSemanticsId(
                'status:close-month-steps',
                Text(
                  [
                    for (final (i, s) in plan.steps.indexed)
                      '${i + 1}. ${s.label}',
                  ].join('\n'),
                ),
              ),
            ),
          ],
          if (plan.reasonNeeded case final why?)
            _Notice(key: const Key('close-month-reason-needed'), text: why),
          const SizedBox(height: DsSpace.md),
          CheckboxListTile(
            key: const Key('close-lock'),
            contentPadding: EdgeInsets.zero,
            controlAffinity: ListTileControlAffinity.leading,
            value: _lock,
            onChanged: (v) => setState(() => _lock = v ?? true),
            // `field:lock`: the tile merges its semantics, so the node
            // with the identifier is the checkbox itself.
            title: Semantics(
              identifier: 'field:lock',
              child: Text(
                'Встановити дату заборони редагування '
                '${Fmt.date(widget.target.toIso)}',
              ),
            ),
            subtitle: const Text(
              'Документи закритого періоду не можна буде змінити '
              'без відкриття місяця',
            ),
          ),
        ],
      ),
    );
  }
}

/// What a run of a plan ended with.
class PlanRun {
  const PlanRun({
    this.closes = const [],
    this.reports = const [],
    this.error,
    this.stopped = false,
  });

  /// The months the confirmed plan closes, in order.
  final List<Period> closes;

  /// The steps done, in order; the last one may have failed.
  final List<PlanStepReport> reports;

  /// The run broke off with an error of the server.
  final Object? error;

  /// The accountant stopped it before its end.
  final bool stopped;

  /// Whether the plan ran to the end: every step done and none failed.
  bool get complete =>
      error == null &&
      !stopped &&
      reports.isNotEmpty &&
      !reports.last.failed &&
      reports.last.next == null &&
      unclosed.isEmpty;

  /// The months of the plan that the run has not closed.
  List<Period> get unclosed => [
    for (final period in closes)
      if (!reports.any(
        (r) => r.month != null && !r.failed && r.step.period == period,
      ))
        period,
  ];

  /// The reason the server gives for ending the plan before its last month.
  String? get reason => reports.lastOrNull?.stopped;
}

/// The progress of a plan run, for [showPlanRunDialog]: the step in progress
/// and whether the accountant asked to stop.
class PlanRunProgress extends ChangeNotifier {
  PlanRunProgress(this.plan) : current = plan.steps.firstOrNull;

  final ClosingPlan plan;

  /// Steps done.
  int done = 0;

  /// The step in progress (`null` if none is left).
  ClosingPlanStep? current;

  /// «Зупинити» was pressed: the run stops after the month in progress.
  bool stop = false;

  /// A step was done ([runPlan]'s `onStep`).
  void stepped(PlanStepReport report) {
    done = report.done;
    current = report.next;
    notifyListeners();
  }

  void requestStop() {
    if (stop) return;
    stop = true;
    notifyListeners();
  }
}

/// Shows a plan run while [until] is pending: «Крок 3 з 13: Закрити березень
/// 2026», the progress and «Зупинити» (also Esc). The run stops after the month
/// in progress, and the closed months stay closed. The caller runs the plan
/// ([runPlan] with [PlanRunProgress.stop] and [PlanRunProgress.stepped]); the
/// dialog closes itself when [until] completes.
Future<void> showPlanRunDialog(
  BuildContext context, {
  required PlanRunProgress progress,
  required Future<void> until,
}) => showAppDialog<void>(
  context,
  barrierDismissible: false,
  builder: (_) => _PlanRunDialog(progress: progress, until: until),
);

class _PlanRunDialog extends StatefulWidget {
  const _PlanRunDialog({required this.progress, required this.until});

  final PlanRunProgress progress;
  final Future<void> until;

  @override
  State<_PlanRunDialog> createState() => _PlanRunDialogState();
}

class _PlanRunDialogState extends State<_PlanRunDialog> {
  @override
  void initState() {
    super.initState();
    unawaited(
      widget.until.whenComplete(() {
        if (!mounted) return;
        // This dialog alone, wherever it is: a dialog shown after the run may
        // be above it already.
        final route = ModalRoute.of(context);
        if (route != null && route.isActive) {
          Navigator.of(context).removeRoute(route);
        }
      }),
    );
  }

  @override
  Widget build(BuildContext context) {
    // Esc is «Зупинити»: the dialog closes itself when the run ends
    return PopScope(
      canPop: false,
      onPopInvokedWithResult: (didPop, _) {
        if (!didPop) widget.progress.requestStop();
      },
      child: ListenableBuilder(
        listenable: widget.progress,
        builder: (context, _) => _content(widget.progress),
      ),
    );
  }

  Widget _content(PlanRunProgress p) {
    final total = p.plan.steps.length;
    final current = p.current;
    return AppDialog(
      key: const Key('plan-run-dialog'),
      title: p.plan.label,
      // «Зупинити» is not a confirmation of the dialog (Ctrl+Enter must
      // not stop a closing that runs): a button of the row, not its main
      // action.
      actions: [
        OutlinedButton(
          key: const Key('plan-run-stop'),
          onPressed: p.stop ? null : p.requestStop,
          child: Text(p.stop ? 'Зупиняється…' : 'Зупинити'),
        ),
      ],
      child: Column(
        mainAxisSize: MainAxisSize.min,
        crossAxisAlignment: CrossAxisAlignment.stretch,
        children: [
          withSemanticsId(
            'status:plan-run-step',
            Text(
              key: const Key('plan-run-step'),
              current == null
                  ? 'Виконано ${p.done} з $total'
                  : 'Крок ${math.min(p.done + 1, total)} з $total: '
                        '${current.label}',
            ),
          ),
          const SizedBox(height: DsSpace.md),
          LinearProgressIndicator(value: total == 0 ? 1 : p.done / total),
          const SizedBox(height: DsSpace.md),
          Text(
            p.stop
                ? 'План зупиниться після місяця, що виконується: закриті '
                      'місяці лишаться закритими.'
                : 'Місяці закриваються по одному. Зупинити план можна після '
                      'будь-якого місяця: закриті місяці лишаться закритими.',
          ),
        ],
      ),
    );
  }
}

/// A report for the reopened months that was already exported to the tax
/// office.
class FiledReport {
  const FiledReport(
    this.line, {
    this.form = '',
    this.deadline,
    this.rejected = false,
  });

  /// «Декларація з ПДВ за Січень 2026 (J0200126…xml)».
  final String line;

  /// The code of the form («J1201016»).
  final String form;

  /// The filing deadline (`YYYY-MM-DD`); `null` for a form made for a document
  /// (a tax invoice, a clarifying calculation, a notice of hiring) rather than
  /// a report for the period.
  final String? deadline;

  /// The tax office did not accept the file, so the report is not filed.
  final bool rejected;

  /// A tax invoice or its adjustment (J12010…, J12012…): corrected only by an
  /// adjustment (п. 192.1 ПКУ).
  bool get isTaxInvoice => _isForm('12010') || _isForm('12012');

  /// A clarifying calculation of VAT (J02170…): corrected by another one.
  bool get isClarifying => _isForm('02170');

  /// Whether the form is [code] without the letter of the payer (J or F).
  bool _isForm(String code) => form.startsWith(code, form.isEmpty ? 0 : 1);
}

/// The reminder of [filed] reports: «звітний новий» while the deadline of a
/// report runs, «уточнюючий» after it (п. 50.1 ПКУ). A report the tax office did
/// not accept is not filed, so it is filed again as «Звітний». The forms of
/// documents are neither: a tax invoice is corrected by an adjustment, a
/// clarifying calculation by another one, and the rest (a notice of hiring)
/// holds no figures of the closing, so it is not named. A form of a document
/// that was not accepted has nothing to correct.
String filedReportsText(List<FiledReport> filed, String today) {
  final before = <String>[];
  final after = <String>[];
  final taxInvoices = <String>[];
  final clarifying = <String>[];
  final rejected = <String>[];
  for (final f in filed) {
    final d = f.deadline;
    if (d == null || d.isEmpty) {
      if (f.rejected) continue;
      if (f.isTaxInvoice) taxInvoices.add(f.line);
      if (f.isClarifying) clarifying.add(f.line);
    } else if (f.rejected) {
      rejected.add(f.line);
    } else if (today.compareTo(d) > 0) {
      after.add(f.line);
    } else {
      before.add('${f.line} — до ${Fmt.date(d)}');
    }
  }
  return [
    if (after.isNotEmpty)
      'Граничний строк подання минув: ${after.join('; ')}. Якщо зміни '
          'торкнуться показників, подайте «Уточнюючий» (п. 50.1 ПКУ).',
    if (before.isNotEmpty)
      'Строк подання ще триває: ${before.join('; ')}. Якщо зміни торкнуться '
          'показників, до цієї дати сформуйте «Звітний новий» '
          '(п. 50.1 ПКУ).',
    if (rejected.isNotEmpty)
      'Не прийнято ДПС: ${rejected.join('; ')}. Такий звіт вважається '
          'неподаним: сформуйте його знову як «Звітний».',
    if (clarifying.isNotEmpty)
      'Вивантажено уточнення: ${clarifying.join('; ')}. Якщо зміни торкнуться '
          'показників, подайте новий уточнюючий розрахунок (п. 50.1 ПКУ).',
    if (taxInvoices.isNotEmpty)
      'Вивантажено документи: ${taxInvoices.join('; ')}. Це не звітність за '
          'період: якщо зміни торкнуться такого документа, складіть до нього '
          'розрахунок коригування.',
  ].join(' ');
}

/// Confirms reopening; [months] are all the months whose closing is reverted.
/// [filed] lists the reports for those months already exported to the tax
/// office («Декларація з ПДВ (J0200126) за січень 2026 — J0200126…xml»): the
/// dialog reminds that a change may require a new or an amending report, by
/// each one's deadline; [today] is the business date. [redone] lists the
/// closing steps of [target] that wrote entries, as the server names them
/// (`closing.month.get`). The next closing runs them again: the taxes of a ФОП,
/// the financial result and profit tax of a legal entity, or whatever the
/// organization has (the client keeps no separate text per kind of taxpayer).
Future<bool> showReopenDialog(
  BuildContext context, {
  required Period target,
  required List<Period> months,
  List<FiledReport> filed = const [],
  String today = '',
  List<String> redone = const [],
}) {
  final later = months.where((p) => p != target).toList();
  final reminder = filedReportsText(filed, today);
  return showConfirmDialog(
    context,
    key: const Key('reopen-dialog'),
    title: 'Відкрити місяць: ${target.label}',
    content: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        Text(
          'Проведення регламентних операцій місяця буде скасовано, а '
          'документи періоду знову стануть доступні для змін.'
          '${redone.isEmpty ? '' : ' Під час наступного закриття буде виконано повторно: ${redone.join(', ')}.'}',
        ),
        if (later.isNotEmpty)
          _Notice(
            key: const Key('reopen-later'),
            text:
                'Разом з ним буде відкрито пізніші закриті місяці: '
                '${periodList(later)}.',
          ),
        if (reminder.isNotEmpty)
          Padding(
            key: const Key('reopen-filed'),
            padding: const EdgeInsets.only(top: DsSpace.lg),
            child: withSemanticsId(
              'status:reopen-filed',
              NoticeBanner(
                tone: StatusTone.info,
                text: 'Звітність за ці місяці вже вивантажено. $reminder',
              ),
            ),
          ),
      ],
    ),
    confirmLabel: months.length > 1
        ? 'Відкрити ${counted(months.length, 'місяць', 'місяці', 'місяців')}'
        : 'Відкрити місяць',
    confirmKey: const Key('reopen-confirm'),
    destructive: true,
  );
}

/// Confirms closing the year; [unclosed] are the year's months not closed yet,
/// in order. The dialog says what `closing.year.close` really does: the months
/// that are not closed are closed first, one after another, each with its date
/// of the prohibition of changes; the year steps follow; a month that fails
/// stops the run, and the year stays open. The button names the plan («Закрити
/// грудень і рік»). The year steps are those of [profile]: profit tax only for
/// its payer (a ФОП and a payer of the single tax have none).
///
/// [stale] lists the months whose closing went stale («Потребує перезакриття»):
/// the server counts them as closed and does not close them again, so the
/// dialog says so instead of promising it.
Future<bool> showCloseYearDialog(
  BuildContext context, {
  required int year,
  required List<Period> unclosed,
  List<Period> stale = const [],
  OrgProfile profile = const OrgProfile(),
}) {
  return showConfirmDialog(
    context,
    key: const Key('close-year-dialog'),
    title: 'Закриття $year року',
    content: Column(
      mainAxisSize: MainAxisSize.min,
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        const Text(key: Key('close-year-steps'), _yearSteps),
        // The books of an entrepreneur have no result of the year to close.
        if (!profile.isFop) Text(closeYearResultText(profile)),
        if (unclosed.isNotEmpty)
          _Notice(
            key: const Key('close-year-unclosed'),
            text: closeYearUnclosedText(year, unclosed),
          ),
        if (stale.isNotEmpty)
          _Notice(
            key: const Key('close-year-stale'),
            text:
                'Потребують перезакриття: ${periodList(stale)}. Закриття '
                'року їх не перезакриває: показники цих місяців лишаться '
                'такими, якими їх порахувало попереднє закриття. Щоб їх '
                'оновити, спершу закрийте ці місяці ще раз.',
          ),
      ],
    ),
    confirmLabel: closeYearLabel(unclosed),
    confirmKey: const Key('close-year-confirm'),
  );
}

/// What the closing of a year does besides the months.
const _yearSteps =
    'Буде виконано річні кроки закриття й контрольні перевірки обліку.';

/// The entries of the year of a legal entity with the tax of [profile]
/// (`ClosingStepScope::YearEnd` and the result on 31 December): the annual
/// profit tax for its payer, the year's result 79 → 441 / 442 and the checks.
String closeYearResultText(OrgProfile profile) =>
    '${profile.paysProfitTax ? 'Буде визначено річний податок на прибуток, рахунок 79 закрито' : 'Рахунок 79 буде закрито'}'
    ' на 441 (прибуток) або 442 (збиток); перевірки: актив дорівнює пасиву, '
    'класи 7 і 9 не мають залишків.';

/// The months closed before the year itself (`closing.year.close` closes every
/// month after the last closed one, in order, prohibiting changes through each
/// month's last day).
String closeYearUnclosedText(int year, List<Period> unclosed) {
  final lock = Fmt.date(unclosed.last.toIso);
  return 'Не закрито: ${periodList(unclosed)}. Спершу '
      '${unclosed.length == 1 ? 'буде закрито цей місяць' : 'буде закрито ці місяці — по черзі'}'
      ', потім — рік; дата заборони змін стане $lock. Якщо закрити місяць '
      'не вдасться, рік не буде закрито: причину покаже результат.';
}

/// «Закрити рік», «Закрити грудень і рік», «Закрити 2 місяці і рік».
String closeYearLabel(List<Period> unclosed) => switch (unclosed.length) {
  0 => 'Закрити рік',
  1 =>
    'Закрити ${Period.monthNames[unclosed.single.month - 1].toLowerCase()} і рік',
  final n => 'Закрити ${counted(n, 'місяць', 'місяці', 'місяців')} і рік',
};

/// Part of a result dialog: one closed (or previewed) month or the year.
class RunSection {
  const RunSection({required this.title, required this.result, this.period});

  final String title;
  final ClosingRunResult result;
  final Period? period;
}

/// Shows run results. With [proceedLabel], an extra primary button is offered
/// (e.g. close the month after a preview); returns `true` if it was pressed.
/// [proceedBlocked] is why that action cannot run now (the server's reason, a
/// month that has not begun) and is shown instead of the button.
Future<bool> showClosingResultDialog(
  BuildContext context, {
  required String title,
  required List<RunSection> sections,
  required Map<String, ClosingStepDef> meta,
  Object? error,
  String? note,
  String? proceedLabel,
  String? proceedBlocked,
}) async {
  final ok = await showAppDialog<bool>(
    context,
    builder: (context) {
      void close() => Navigator.of(context).pop(false);
      return AppDialog(
        key: const Key('closing-result-dialog'),
        title: title,
        size: DialogSize.large,
        fitContent: true,
        closeButton: true,
        dismiss: DialogDismiss.close,
        dismissKey: const Key('result-close'),
        dismissResult: false,
        primary: proceedLabel == null
            ? null
            : DialogPrimary.button(
                key: const Key('result-proceed'),
                autofocus: true,
                onPressed: () => Navigator.of(context).pop(true),
                label: Text(proceedLabel),
              ),
        child: Column(
          crossAxisAlignment: CrossAxisAlignment.stretch,
          children: [
            if (error != null)
              Padding(
                padding: const EdgeInsets.only(bottom: DsSpace.lg),
                child: NoticeBanner(
                  key: const Key('closing-result-error'),
                  tone: StatusTone.error,
                  text: describeError(error),
                ),
              ),
            if (integrityViolations(error) case final violations
                when violations.isNotEmpty)
              Padding(
                key: const Key('closing-violations'),
                padding: const EdgeInsets.only(bottom: DsSpace.lg),
                child: DiagnosticList(
                  semanticsId: 'closing.violations',
                  diagnostics: violations,
                  onNavigate: close,
                  shrinkWrap: true,
                ),
              ),
            if (proceedBlocked != null)
              Padding(
                key: const Key('result-proceed-blocked'),
                padding: const EdgeInsets.only(bottom: DsSpace.lg),
                child: withSemanticsId(
                  'status:result-proceed-blocked',
                  NoticeBanner(tone: StatusTone.info, text: proceedBlocked),
                ),
              ),
            if (note != null)
              Padding(
                padding: const EdgeInsets.only(bottom: 12),
                child: withSemanticsId(
                  'status:closing-result-note',
                  Text(
                    note,
                    style: const TextStyle(fontWeight: DsFontWeight.strong),
                  ),
                ),
              ),
            for (final s in sections)
              Padding(
                padding: const EdgeInsets.only(bottom: 18),
                child: ClosingRunSection(
                  title: s.title,
                  result: s.result,
                  meta: meta,
                  period: s.period,
                  onNavigate: close,
                  // The steps the server marks as not applicable.
                  notApplicable: notApplicableCodes(s.result.steps),
                  notApplicableNote: notApplicableSummary(
                    splitApplicableSteps(s.result.steps).hidden,
                  ),
                ),
              ),
          ],
        ),
      );
    },
  );
  return ok ?? false;
}
