import '../../core/format/plural.dart';
import '../../core/format/period.dart';
import '../../core/json.dart';
import '../../core/models/models.dart';
import '../../core/rpc/rpc_exception.dart';

// The closing state of a month (`ClosingMonthStatus`) is generated.
export '../../core/models/server_enums.g.dart' show ClosingMonthStatus;

/// [ClosingMonthStatus.parse] with the fallback of the client: an unknown
/// status is [ClosingMonthStatus.open].
ClosingMonthStatus closingMonthStatusOf(String? wire) =>
    ClosingMonthStatus.parse(wire) ?? ClosingMonthStatus.open;

/// What the client derives from the closing state of a month.
extension ClosingMonthStatusView on ClosingMonthStatus {
  String get label => switch (this) {
    ClosingMonthStatus.open => 'Відкритий',
    ClosingMonthStatus.closed => 'Закритий',
    ClosingMonthStatus.needsReclose => 'Потребує перезакриття',
    ClosingMonthStatus.beforeStart => 'До початку обліку',
  };

  /// Before the start of accounting: neither closed nor required.
  bool get isBeforeStart => this == ClosingMonthStatus.beforeStart;

  /// The month counts as closed for sequencing: its result is fixed and
  /// still valid.
  bool get isClosed => this == ClosingMonthStatus.closed;

  /// Closing movements exist (valid or stale) and can be reverted.
  bool get canReopen =>
      this == ClosingMonthStatus.closed ||
      this == ClosingMonthStatus.needsReclose;
}

/// The name of a closing step's status.
extension ClosingStepStatusLabel on ClosingStepStatus {
  String get label => switch (this) {
    ClosingStepStatus.done => 'Виконано',
    ClosingStepStatus.skipped => 'Без зауважень',
    ClosingStepStatus.error => 'Помилка',
    ClosingStepStatus.pending => 'Не виконано',
  };
}

/// The name of a step's scope from `meta.closingSteps`.
extension ClosingStepScopeLabel on ClosingStepScope {
  String get label => switch (this) {
    ClosingStepScope.everyMonth => 'Щомісяця',
    ClosingStepScope.quarterEnd => 'Кінець кварталу',
    ClosingStepScope.yearEnd => 'Кінець року',
  };
}

/// Registered closing step (`meta.closingSteps`).
class ClosingStepDef {
  const ClosingStepDef({
    required this.code,
    required this.label,
    this.order = 0,
    this.scope = ClosingStepScope.everyMonth,
    this.module,
    this.processors = const [],
    this.yearProcessors = const [],
  });

  factory ClosingStepDef.fromJson(JsonMap json) {
    final r = JsonReader(json);
    final code = r.requireString('code');
    return ClosingStepDef(
      code: code,
      label: r.stringOr('label', code),
      order: r.intOr('order', 0),
      scope:
          ClosingStepScope.parse(r.optString('scope')) ??
          ClosingStepScope.everyMonth,
      module: r.optString('module'),
      processors: r.stringList('processors'),
      yearProcessors: r.stringList('yearProcessors'),
    );
  }

  final String code;
  final String label;
  final int order;
  final ClosingStepScope scope;

  /// Module that registered the step (`fop`, `production`, `retail`, …).
  final String? module;

  /// Processors from `meta.sections` that the page offers next to the step's
  /// diagnostics (a month's depreciation of every asset).
  final List<String> processors;

  /// Processors the page offers for the year (the check of the costing).
  final List<String> yearProcessors;
}

/// The year processors of [steps] (`yearProcessors` of `meta.closingSteps`), in
/// step order and each once: what `closing.month.list` returns as `processors`.
List<String> yearProcessorsOf(List<ClosingStepDef> steps) => [
  ...{for (final s in steps) ...s.yearProcessors},
];

/// Codes of the [steps] that the server marks as not applicable to the
/// organization (`notApplicable`). The screen and «Довідка-розрахунок закриття
/// місяця» share the server's rule (`engine::closing::applicability`: the
/// step's module does not apply to the organization's profile), and the server
/// marks only a step that did nothing; a step of such a module that found
/// something to report or to post is not marked.
Set<String> notApplicableCodes(Iterable<ClosingStepState> steps) => {
  for (final s in steps)
    if (s.notApplicable != null) s.code,
};

/// Whether [s] is hidden as not applicable: it is in [notApplicable]
/// ([notApplicableCodes]) and did nothing (skipped or not run, no movements, no
/// diagnostics).
bool isHiddenNotApplicable(ClosingStepState s, Set<String> notApplicable) =>
    notApplicable.contains(s.code) &&
    (s.status == ClosingStepStatus.skipped ||
        s.status == ClosingStepStatus.pending) &&
    s.diagnostics.isEmpty &&
    (s.movements ?? 0) == 0;

/// Splits [steps] into the shown ones and those hidden as not applicable;
/// [notApplicable] holds the codes of the steps the server marks
/// ([notApplicableCodes] of [steps] if not given).
({List<ClosingStepState> shown, List<ClosingStepState> hidden})
splitApplicableSteps(
  List<ClosingStepState> steps, [
  Set<String>? notApplicable,
]) {
  final codes = notApplicable ?? notApplicableCodes(steps);
  final shown = <ClosingStepState>[];
  final hidden = <ClosingStepState>[];
  for (final s in steps) {
    (isHiddenNotApplicable(s, codes) ? hidden : shown).add(s);
  }
  return (shown: shown, hidden: hidden);
}

/// «Не застосовуються до організації: 12 кроків (потрібно: ФОП і єдиний податок,
/// виробництво)»: the server's reasons, the same line as in the print form.
String notApplicableSummary(List<ClosingStepState> hidden) {
  final reasons = <String>[
    for (final s in hidden)
      if (s.notApplicable case final r? when r.isNotEmpty) r,
  ];
  final distinct = reasons.toSet().join(', ');
  final n = counted(hidden.length, 'крок', 'кроки', 'кроків');
  return 'Не застосовуються до організації: $n'
      '${distinct.isEmpty ? '' : ' (потрібно: $distinct)'}';
}

/// Counts of diagnostics by severity.
class DiagnosticCounts {
  const DiagnosticCounts({this.errors = 0, this.warnings = 0, this.infos = 0});

  factory DiagnosticCounts.of(Iterable<Diagnostic> diagnostics) {
    var e = 0, w = 0, i = 0;
    for (final d in diagnostics) {
      switch (d.severity) {
        case DiagnosticSeverity.error:
          e++;
        case DiagnosticSeverity.warning:
          w++;
        case DiagnosticSeverity.info:
          i++;
      }
    }
    return DiagnosticCounts(errors: e, warnings: w, infos: i);
  }

  final int errors;
  final int warnings;
  final int infos;

  int get total => errors + warnings + infos;
  bool get isEmpty => total == 0;

  DiagnosticCounts operator +(DiagnosticCounts o) => DiagnosticCounts(
    errors: errors + o.errors,
    warnings: warnings + o.warnings,
    infos: infos + o.infos,
  );

  /// `2 помилки, 1 попередження` (empty string when there is nothing).
  String get summary => [
    if (errors > 0) counted(errors, 'помилка', 'помилки', 'помилок'),
    if (warnings > 0)
      counted(warnings, 'попередження', 'попередження', 'попереджень'),
    if (infos > 0)
      counted(infos, 'повідомлення', 'повідомлення', 'повідомлень'),
  ].join(', ');
}

List<Diagnostic> _diagnostics(JsonReader r, String key) => [
  for (final d in r.mapList(key)) Diagnostic.fromJson(d),
];

/// Step of a month in `closing.month.list`, or of a run result
/// (`closing.month.preview` / `closing.month.close` / `closing.year.close`).
class ClosingStepState {
  const ClosingStepState({
    required this.code,
    this.label,
    this.status = ClosingStepStatus.pending,
    this.diagnostics = const [],
    this.ranAt,
    this.movements,
    this.entries = const [],
    this.skipReason,
    this.notApplicable,
    this.processors = const [],
  });

  factory ClosingStepState.fromJson(JsonMap json) {
    final r = JsonReader(json);
    return ClosingStepState(
      code: r.requireString('code'),
      label: r.optString('label'),
      status:
          ClosingStepStatus.parse(r.optString('status')) ??
          ClosingStepStatus.pending,
      diagnostics: _diagnostics(r, 'diagnostics'),
      ranAt: r.optString('ranAt'),
      movements: r.optInt('movements'),
      entries: [for (final e in r.mapList('entries')) ClosingEntry.fromJson(e)],
      skipReason: r.optString('skipReason'),
      notApplicable: r.optString('notApplicable'),
      processors: r.stringList('processors'),
    );
  }

  final String code;

  /// Server label; `null` in run results (resolved via [ClosingStepDef]).
  final String? label;
  final ClosingStepStatus status;
  final List<Diagnostic> diagnostics;

  /// ISO timestamp of the last run.
  final String? ranAt;

  /// Number of movements the run produced (run results only): its GL
  /// entries and its register movements.
  final int? movements;

  /// The GL entries the run wrote (run results only: a preview shows them
  /// before anything is saved).
  final List<ClosingEntry> entries;

  /// Why a skipped step did nothing (`skipReason` of the server): «у місяці
  /// немає залишків у валюті», «перевірено: зауважень немає».
  final String? skipReason;

  /// Why the step does not apply to the organization, if it does not apply and
  /// did nothing (the server's `notApplicable`: «ФОП і єдиний податок»,
  /// «виробництво»…); `null` if it applies or did something.
  final String? notApplicable;

  /// Processors of `meta.sections` the page offers next to the diagnostics
  /// of the step (`processors` of the server: «Розрахунок за активами» of
  /// the depreciation).
  final List<String> processors;

  /// The register movements of the run: [movements] without the entries.
  int? get registerMovements => movements == null
      ? null
      : (movements! - entries.length).clamp(0, movements!);

  DiagnosticCounts get counts => DiagnosticCounts.of(diagnostics);

  /// Display label: server label, then registered meta, then the code.
  String displayLabel(Map<String, ClosingStepDef> meta) {
    final own = label;
    if (own != null && own.isNotEmpty) return own;
    return meta[code]?.label ?? code;
  }
}

/// A GL entry a closing step wrote (`steps[].entries` of a run result).
class ClosingEntry {
  const ClosingEntry({
    required this.dr,
    required this.cr,
    required this.amount,
    this.drName = '',
    this.crName = '',
    this.drSubNames = const [],
    this.crSubNames = const [],
    this.content = '',
  });

  factory ClosingEntry.fromJson(JsonMap json) {
    final r = JsonReader(json);
    return ClosingEntry(
      dr: r.optString('dr') ?? '',
      drName: r.optString(r'dr$') ?? '',
      cr: r.optString('cr') ?? '',
      crName: r.optString(r'cr$') ?? '',
      drSubNames: r.stringList(r'drSub$'),
      crSubNames: r.stringList(r'crSub$'),
      amount: r.optDecimal('amount') ?? '0',
      content: r.optString('content') ?? '',
    );
  }

  final String dr;
  final String drName;
  final String cr;
  final String crName;

  /// The names of the subconto of each side, in the order of the account.
  final List<String> drSubNames;
  final List<String> crSubNames;

  /// Decimal string (`800.00`).
  final String amount;
  final String content;
}

/// The steps of a month by status and their diagnostics by severity
/// (`closing.month.list` → `months[].summary`).
class StepSummary {
  const StepSummary({
    this.steps = 0,
    this.failed = 0,
    this.counts = const DiagnosticCounts(),
  });

  factory StepSummary.fromJson(JsonMap json) {
    final r = JsonReader(json);
    return StepSummary(
      steps: r.intOr('steps', 0),
      failed: r.intOr('failed', 0),
      counts: DiagnosticCounts(
        errors: r.intOr('errors', 0),
        warnings: r.intOr('warnings', 0),
        infos: r.intOr('infos', 0),
      ),
    );
  }

  /// The summary of [steps] (a month read with its steps).
  factory StepSummary.of(List<ClosingStepState> steps) => StepSummary(
    steps: steps.length,
    failed: steps.where((s) => s.status == ClosingStepStatus.error).length,
    counts: steps.fold(const DiagnosticCounts(), (a, s) => a + s.counts),
  );

  /// Steps of the month (recorded, or applicable to a month not closed yet).
  final int steps;

  /// Steps that ended with an error.
  final int failed;

  /// Diagnostics of the steps by severity.
  final DiagnosticCounts counts;
}

/// One month of `closing.month.list` (without its steps) or of
/// `closing.month.get` (with them).
/// Why an open month goes on by the calculation of the former version of the
/// program (`heldBack`): a report for its period is exported and not marked as
/// filed.
class HeldMonth {
  const HeldMonth({
    required this.text,
    required this.from,
    required this.through,
    this.reports = const [],
  });

  factory HeldMonth.fromJson(JsonMap json) {
    final r = JsonReader(json);
    return HeldMonth(
      text: r.stringOr('text', ''),
      from: Period.parse(r.requireString('from')),
      through: Period.parse(r.requireString('through')),
      reports: [
        for (final x in r.mapList('reports'))
          '«${JsonReader(x).stringOr('title', '')}» '
              '(${JsonReader(x).stringOr('period', '')})',
      ],
    );
  }

  /// The notice of the server: the reports, what does not act, what to do.
  final String text;

  /// The earliest open month the reports keep, and the last one.
  final Period from;
  final Period through;

  /// The exported reports, as they are named to the accountant.
  final List<String> reports;

  /// The months the new rules may start from.
  List<Period> get months => [
    for (var p = from; p.compareTo(through) <= 0; p = p.next()) p,
  ];
}

class ClosingMonth {
  const ClosingMonth({
    required this.period,
    this.status = ClosingMonthStatus.open,
    this.lockDate,
    this.steps = const [],
    this.reported,
    this.actions = AvailableActions.unknown,
    this.closeNotice,
    this.note,
    this.docId,
    this.failed = false,
    this.checking = false,
    this.left = false,
    this.kept = false,
    this.held,
  });

  factory ClosingMonth.fromJson(JsonMap json) {
    final r = JsonReader(json);
    final summary = r.optMap('summary');
    final note = r.optMap('note');
    final held = r.optMap('heldBack');
    return ClosingMonth(
      period: Period.parse(r.requireString('period')),
      status: closingMonthStatusOf(r.optString('status')),
      lockDate: r.optString('lockDate'),
      steps: [for (final s in r.mapList('steps')) ClosingStepState.fromJson(s)],
      reported: summary == null ? null : StepSummary.fromJson(summary),
      actions: AvailableActions.fromJson(json['availableActions']),
      closeNotice: r.optString('closeNotice'),
      note: note == null ? null : MonthNote.fromJson(note),
      docId: r.optString('docId'),
      failed: json['failed'] == true,
      checking: json['checking'] == true,
      left: json['left'] == true,
      kept: json['kept'] == true,
      held: held == null ? null : HeldMonth.fromJson(held),
    );
  }

  /// The «Закриття місяця» document of a closed month (`docId`); its print form
  /// is «Довідка-розрахунок закриття місяця» (ст. 9 Закону № 996-XIV: the
  /// primary document for the closing entries). `null` if the month has none
  /// (it is not closed yet).
  final String? docId;

  /// The last attempt to close the month failed and its steps are those of
  /// the attempt (`failed`; the month is open).
  final bool failed;

  /// Only an update of the program changed what closes the month, and the
  /// program is still checking whether the closing would differ (`checking`).
  /// The month asks nothing of the accountant until the check ends.
  final bool checking;

  /// An update of the program changed what closes the month, and the month
  /// stays as it was closed (`left`): [note] says what changed and by how much
  /// the entries would differ. Closing it again is the accountant's choice.
  final bool left;

  /// The accountant decided to leave such a month as it is (`kept`).
  final bool kept;

  /// Why the open month goes on by the former calculation, if it does
  /// (`heldBack`).
  final HeldMonth? held;

  /// The accountant has to close the month again.
  bool get needsReclose =>
      status == ClosingMonthStatus.needsReclose && !checking && !left;

  /// The state of the month for the screens.
  String get statusLabel => checking
      ? 'Перевіряється після оновлення'
      : left
      ? 'Закрито за попереднім розрахунком'
      : status.label;

  /// [statusLabel] for a month tile, whose icon already says «закрито».
  String get tileLabel =>
      left && !checking ? 'За попереднім розрахунком' : statusLabel;

  /// Why the month needs the accountant (`note`): what changed in a month
  /// «Потребує перезакриття», or why the program left an open month after
  /// an update.
  final MonthNote? note;

  /// The month's `availableActions`: `preview`, `close` and `reopen`, each with
  /// the server's reason why it cannot run now, the same text the method
  /// returns when called. [AvailableActions.unknown] with an older server.
  final AvailableActions actions;

  /// The server's warning that the month has begun but has not ended yet:
  /// closing it records its depreciation and exchange differences now.
  final String? closeNotice;

  final Period period;
  final ClosingMonthStatus status;

  /// Period lock date (`YYYY-MM-DD`) set when the month was closed.
  final String? lockDate;

  /// The steps: empty in `closing.month.list`, filled by `closing.month.get`.
  final List<ClosingStepState> steps;

  /// The step counts the server reported (`summary`).
  final StepSummary? reported;

  /// The step counts from the server, or else from [steps].
  StepSummary get summary => reported ?? StepSummary.of(steps);

  DiagnosticCounts get counts => summary.counts;

  bool get hasErrors => summary.failed > 0 || counts.errors > 0;
}

/// `months[].note` of `closing.month.list`: [short] for the month tile, [text]
/// with the reason and what to do.
class MonthNote {
  const MonthNote({required this.short, required this.text});

  factory MonthNote.fromJson(JsonMap json) {
    final r = JsonReader(json);
    return MonthNote(
      short: r.stringOr('short', ''),
      text: r.stringOr('text', ''),
    );
  }

  final String short;
  final String text;
}

/// A year's months by status (`counts` of `closing.month.list`): the single
/// count behind «Закрито 2 з 2 місяців» on every screen. Months before the
/// start of accounting are neither closed nor to be closed.
class YearCounts {
  const YearCounts({
    this.accounting = 0,
    this.closed = 0,
    this.needsReclose = 0,
    this.checking = 0,
    this.left = 0,
    this.open = 0,
    this.beforeStart = 0,
  });

  factory YearCounts.fromJson(Object? json) {
    if (json is! Map) return const YearCounts();
    final r = JsonReader(asJsonMap(json, 'counts'));
    return YearCounts(
      accounting: r.intOr('accounting', 0),
      closed: r.intOr('closed', 0),
      needsReclose: r.intOr('needsReclose', 0),
      checking: r.intOr('checking', 0),
      left: r.intOr('left', 0),
      open: r.intOr('open', 0),
      beforeStart: r.intOr('beforeStart', 0),
    );
  }

  /// From the start of accounting: the months to close.
  final int accounting;

  /// Closed and current.
  final int closed;
  final int needsReclose;

  /// Checked by the program after its update ([ClosingMonth.checking]).
  final int checking;

  /// Left as they were closed after an update ([ClosingMonth.left]).
  final int left;
  final int open;
  final int beforeStart;
}

/// `closing.month.list` for a year: always twelve months in calendar order
/// (months missing from the response are reported as open, without steps).
class ClosingYearStatus {
  ClosingYearStatus({
    required this.year,
    required List<ClosingMonth> months,
    this.accountingStart,
    this.actions = AvailableActions.unknown,
    this.processors = const [],
    this.counts = const YearCounts(),
  }) : months = _complete(year, months);

  factory ClosingYearStatus.fromJson(int year, JsonMap json) {
    final r = JsonReader(json);
    return ClosingYearStatus(
      year: year,
      months: [for (final m in r.mapList('months')) ClosingMonth.fromJson(m)],
      accountingStart: r.optString('accountingStart'),
      actions: AvailableActions.fromJson(json['availableActions']),
      processors: r.stringList('processors'),
      counts: YearCounts.fromJson(json['counts']),
    );
  }

  /// The months by status, as the server counts them.
  final YearCounts counts;

  /// The year's `availableActions`: `closeYear` with the reason why
  /// `closing.year.close` rejects it (December has not begun…).
  final AvailableActions actions;

  /// The processors the page offers for the year (`processors` of the
  /// server: «Перевірити собівартість»), in the order of the steps.
  final List<String> processors;

  final int year;
  final List<ClosingMonth> months;

  /// First day of accounting (`YYYY-MM-DD`); earlier months are
  /// [ClosingMonthStatus.beforeStart].
  final String? accountingStart;

  static List<ClosingMonth> _complete(int year, List<ClosingMonth> given) {
    final byPeriod = {
      for (final m in given)
        if (m.period.year == year) m.period: m,
    };
    return [
      for (var month = 1; month <= 12; month++)
        byPeriod[Period(year, month)] ??
            ClosingMonth(period: Period(year, month)),
    ];
  }

  ClosingMonth month(Period p) => months[p.month - 1];

  /// Latest month whose closing is valid, or `null`.
  ClosingMonth? get lastClosed {
    for (final m in months.reversed) {
      if (m.status.isClosed) return m;
    }
    return null;
  }
}

/// Result of `closing.month.preview`, `closing.month.close` or
/// `closing.year.close`.
///
/// A preview returns its steps with their entries. A closing returns only the
/// month, so its steps come from `closing.month.get` read after it
/// ([withMonth]). The step errors of a failed closing come as `notices`: errors
/// in the `FieldError` schema, not warnings (the field is the step code); they
/// are read in the shape of a notice to get the message, why and what to do.
class ClosingRunResult {
  const ClosingRunResult({
    this.steps = const [],
    this.checks = const [],
    this.closed,
    this.error,
    this.isPreview = false,
    this.failedSteps = const [],
  });

  factory ClosingRunResult.fromJson(JsonMap json) {
    final r = JsonReader(json);
    final closed = json['closed'];
    return ClosingRunResult(
      steps: [for (final s in r.mapList('steps')) ClosingStepState.fromJson(s)],
      checks: _diagnostics(r, 'checks'),
      closed: (json['preview'] == true || closed is! bool) ? null : closed,
      error: r.optString('error'),
      isPreview: json['preview'] == true,
      failedSteps: _noticeSteps(r.notices('notices')),
    );
  }

  /// The steps of a failed closing, built from its `notices` (a notice's field
  /// is its step code), each with the step's full diagnostics: the message, why
  /// and what to do.
  static List<ClosingStepState> _noticeSteps(List<ServerNotice> notices) {
    final byStep = <String, List<Diagnostic>>{};
    for (final n in notices) {
      byStep
          .putIfAbsent(n.field, () => [])
          .add(
            Diagnostic(
              severity: DiagnosticSeverity.error,
              code: n.code ?? '',
              message: n.message,
              cause: n.cause,
              fix: n.how,
            ),
          );
    }
    return [
      for (final e in byStep.entries)
        ClosingStepState(
          code: e.key,
          status: ClosingStepStatus.error,
          diagnostics: e.value,
        ),
    ];
  }

  /// The result with the steps of [month] read after the closing
  /// (`closing.month.get`): those of the closed month or of the failed attempt.
  /// A failed re-closing of a closed month keeps its closing, so its errors are
  /// the ones the closing returned.
  ClosingRunResult withMonth(ClosingMonth month) => ClosingRunResult(
    steps: closed == false && !month.failed && failedSteps.isNotEmpty
        ? failedSteps
        : month.steps,
    checks: checks,
    closed: closed,
    error: error,
    isPreview: isPreview,
    failedSteps: failedSteps,
  );

  /// The step errors of a failed closing (`notices`).
  final List<ClosingStepState> failedSteps;

  final List<ClosingStepState> steps;

  /// Whether the month (or every month of the year) is closed after the
  /// call; `null` for a preview.
  final bool? closed;

  /// Why the closing did not complete (server text), if it did not.
  final String? error;

  /// Whether a closing call left the period open. Without the server's `closed`
  /// flag, a step error means the same.
  bool get notClosed =>
      closed == false ||
      (closed == null &&
          !isPreview &&
          steps.any((s) => s.status == ClosingStepStatus.error));

  /// Dry run result (`closing.month.preview`).
  final bool isPreview;

  /// Year-end control checks (`closing.year.close`).
  final List<Diagnostic> checks;

  int get movements => steps.fold(0, (a, s) => a + (s.movements ?? 0));

  /// The GL entries of every step.
  int get entries => steps.fold(0, (a, s) => a + s.entries.length);

  /// The register movements of every step.
  int get registerMovements =>
      steps.fold(0, (a, s) => a + (s.registerMovements ?? 0));

  DiagnosticCounts get counts =>
      steps.fold(DiagnosticCounts.of(checks), (a, s) => a + s.counts);

  bool get hasErrors =>
      closed == false ||
      steps.any((s) => s.status == ClosingStepStatus.error) ||
      counts.errors > 0;

  int countOf(ClosingStepStatus status) =>
      steps.where((s) => s.status == status).length;
}

/// The violated rules of a 1008 error (`data.violations`) as diagnostics: what
/// the rule found (the account, counterparty and contract in its message), the
/// rule and its norm, and the document to open. Empty for any other error.
List<Diagnostic> integrityViolations(Object? error) {
  if (error is! RpcException || error.code != RpcErrorCode.integrity) {
    return const [];
  }
  final data = error.data;
  if (data is! Map) return const [];
  final r = JsonReader(asJsonMap(data));
  return [
    for (final v in r.mapList('violations'))
      _violation(
        v,
        fix:
            // The text names the button, not a key: a model has no input mode
            // and a phone has no Ctrl+Shift+B, while the top bar's button is
            // there on both.
            'Операцію скасовано, дані не змінено. Це помилка програми — '
            'повідомте про неї кнопкою «Повідомити про проблему» вгорі',
      ),
  ];
}

/// What the full check of the books found (`integrity.start`) as diagnostics:
/// the violated rules, then the findings that block nothing. Empty: the books
/// are in order.
List<Diagnostic> integrityCheckOf(JsonMap json) {
  final r = JsonReader(json);
  return [
    for (final v in r.mapList('violations')) _violation(v),
    for (final f in r.mapList('findings')) _finding(f),
  ];
}

/// A finding of the check: what the rule says about the data, with its own
/// advice and link, or else the document it is about.
Diagnostic _finding(JsonMap json) {
  final f = JsonReader(json);
  return Diagnostic(
    severity: switch (Outcome.parse(f.optString('outcome'))) {
      Outcome.bug || Outcome.business => DiagnosticSeverity.error,
      Outcome.info => DiagnosticSeverity.info,
      Outcome.warn || null => DiagnosticSeverity.warning,
    },
    code: f.stringOr('rule', ''),
    message: f.stringOr('message', ''),
    cause: f.optString('cause'),
    fix: f.optString('fix'),
    link: DrillTarget.fromJson(json['link']) ?? _documentOf(json),
  );
}

/// The document a rule names, to open it.
DrillTarget? _documentOf(JsonMap json) => switch (json['document']) {
  final String id when id.isNotEmpty => DocumentDrill(id: id),
  _ => null,
};

Diagnostic _violation(JsonMap json, {String? fix}) {
  final v = JsonReader(json);
  final label = v.optString('label') ?? '';
  final norm = v.optString('norm');
  return Diagnostic(
    severity: DiagnosticSeverity.error,
    code: v.stringOr('code', ''),
    message: v.optString('message') ?? label,
    cause: [
      if (label.isNotEmpty) 'Правило «$label»',
      if (norm != null && norm.isNotEmpty) norm,
    ].join(': '),
    fix: fix,
    link: _documentOf(json),
  );
}

/// Whether the reporting period [report] of a DPS form (`2026-03`,
/// `2026-Q1`, `2026-H1`, `2026-9M`, `2026-Y`; the cumulative ones from
/// January) includes the month [month].
bool reportPeriodCovers(String report, Period month) {
  final m = RegExp(r'^(\d{4})-(\d{2}|Q[1-4]|H1|9M|Y)$').firstMatch(report);
  if (m == null || int.parse(m.group(1)!) != month.year) return false;
  final tail = m.group(2)!;
  return switch (tail) {
    'Y' => true,
    'H1' => month.month <= 6,
    '9M' => month.month <= 9,
    _ when tail.startsWith('Q') =>
      (month.month - 1) ~/ 3 + 1 == int.parse(tail.substring(1)),
    _ => int.parse(tail) == month.month,
  };
}
