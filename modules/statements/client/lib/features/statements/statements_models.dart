import 'package:oblik/module_sdk.dart';

import 'statements_server.g.dart';

/// Reporting framework of the statements (НП(С)БО 25 додатки 1, 2; НП(С)БО 1).
String frameworkLabel(StatementsFramework framework) => switch (framework) {
  StatementsFramework.micro =>
    'мікропідприємство: ф. № 1-мс, 2-мс (НП(С)БО 25, додаток 2)',
  StatementsFramework.small =>
    'мале підприємство: ф. № 1-м, 2-м (НП(С)БО 25, додаток 1)',
  StatementsFramework.full => 'повний склад: ф. № 1–5 (НП(С)БО 1)',
};

/// Category of an enterprise (Закон № 996-XIV, ст. 2 ч. 2).
extension StatementsCategoryLabel on StatementsCategory {
  String get label => switch (this) {
    StatementsCategory.micro => 'Мікропідприємство',
    StatementsCategory.small => 'Мале підприємство',
    StatementsCategory.medium => 'Середнє підприємство',
    StatementsCategory.large => 'Велике підприємство',
  };
}

/// The reporting period ends of [year]: interim statements for the quarters are
/// cumulative from the beginning of the year, and the annual ones are made on
/// 31 December (Закон № 996-XIV, ст. 13).
List<({String to, String label})> statementPeriodEnds(int year) => [
  (to: '$year-03-31', label: 'I квартал $year'),
  (to: '$year-06-30', label: 'Півріччя $year'),
  (to: '$year-09-30', label: '9 місяців $year'),
  (to: '$year-12-31', label: '$year рік'),
];

/// The reporting period the screen opens on for the working month: the last
/// quarter end not later than the end of the month; in January and February,
/// the previous year (the annual statements are made then).
/// A micro-enterprise files no interim statements (п. 2 абз. 16 Порядку № 419):
/// with [yearly] it is the last full year.
String defaultStatementsEnd(Period working, {bool yearly = false}) {
  if (yearly && working.month < 12) return '${working.year - 1}-12-31';
  final q = working.month ~/ 3;
  if (q == 0) return '${working.year - 1}-12-31';
  return statementPeriodEnds(working.year)[q - 1].to;
}

/// Label of the period ending [to] (`2026-09-30` → «9 місяців 2026»).
String statementPeriodLabel(String to) {
  final year = int.tryParse(to.length >= 4 ? to.substring(0, 4) : '');
  if (year == null) return to;
  return statementPeriodEnds(year)
          .where((p) => p.to == to)
          .firstOrNull
          ?.label ??
      to;
}

/// The remark of a form or a package without the figures of the previous year
/// (`StatementsNotice::PreviousYearMissing` of the server).
const previousYearMissing = 'statements.previous_year_missing';

extension StatementsFormLineView on StatementsFormLine {
  /// Headings and lines without a value have none.
  bool get hasValue => exact != null && code.isNotEmpty;
}

extension StatementsFormViewX on StatementsFormView {
  bool get isBalance => kind == StatementsFormKind.balance;

  /// Comparatives are entered for the balance sheet, the income statement
  /// and the cash flow statement (lines by columns).
  bool get acceptsComparatives => switch (kind) {
    StatementsFormKind.balance ||
    StatementsFormKind.income ||
    StatementsFormKind.cashFlow ||
    StatementsFormKind.cashFlowIndirect => true,
    StatementsFormKind.equity || StatementsFormKind.notes => false,
  };

  /// The comparative column: «на початок звітного року» of the balance
  /// sheet, «за аналогічний період попереднього року» of the other forms
  /// (НП(С)БО 1 розд. II; Закон № 996-XIV ст. 13).
  String get comparativeColumn => isBalance ? 'begin' : 'previous';

  List<StatementsFormLine> get valueLines => [
    for (final l in lines)
      if (l.hasValue) l,
  ];

  String get display => 'Форма № $form «$title»';
}

extension StatementsPackageView on StatementsPackage {
  /// The end of the period, as the address and the providers write it.
  String get to => '${period.to}';

  StatementsFormView? form(String code) =>
      forms.where((f) => f.form == code).firstOrNull;

  /// Diagnostics of the rounding: residuals algorithm R could not apportion
  /// (`statements.rounding_residual`) and the manual corrections
  /// (`statements.rounding_adjusted`).
  List<Diagnostic> get roundingNotes => [
    for (final f in forms)
      for (final d in f.diagnostics)
        if (d.code == 'statements.rounding_residual' ||
            d.code == 'statements.rounding_adjusted')
          d,
  ];
}

extension StatementsRunView on StatementsRun {
  String get periodLabel {
    final to = statementPeriodEnds(periodYear)
        .where((p) => int.parse(p.to.substring(5, 7)) == periodMonth)
        .firstOrNull;
    return to?.label ?? '$periodMonth/$periodYear';
  }

  /// Whether it can be marked as filed: it is the latest approval and its data
  /// has not changed.
  bool get canFile => status == StatementsRunState.approved;

  bool get canUnfile => status == StatementsRunState.filed;
}

/// The comparatives of [form] for the period ending in [month], by line.
Map<String, StatementsComparative> comparativesOf(
  List<StatementsComparative> all,
  StatementsFormView form,
  int month,
) => {
  for (final c in all)
    if (c.form == form.form &&
        c.column == form.comparativeColumn &&
        (form.isBalance ? c.month == 0 : c.month == month))
      c.line: c,
};

/// Builds the `statements.comparatives.set` lines from the values typed per
/// line (грн with kopecks; spaces and a decimal comma are allowed). Empty
/// values are left out; a value that is not a number is reported by line.
({List<StatementsComparativesSetLines> lines, List<String> errors})
comparativeLines(StatementsFormView form, Map<String, String> typed) {
  final lines = <StatementsComparativesSetLines>[];
  final errors = <String>[];
  for (final l in form.valueLines) {
    final raw = (typed[l.code] ?? '').replaceAll(RegExp(r'[\s  ]'), '');
    if (raw.isEmpty) continue;
    final v = raw.replaceAll(',', '.');
    if (!RegExp(r'^-?\d+(\.\d{1,2})?$').hasMatch(v)) {
      errors.add('Рядок ${l.code}: введіть суму в гривнях, наприклад 1250,50');
      continue;
    }
    final parts = v.split('.');
    final kop = parts.length > 1 ? parts[1].padRight(2, '0') : '00';
    lines.add(
      StatementsComparativesSetLines(
        line: l.code,
        exact: Decimal.parse('${parts[0]}.$kop'),
      ),
    );
  }
  return (lines: lines, errors: errors);
}

/// Source of an indicator of the category (`statements.category.get`).
extension StatementsIndicatorSourceLabel on StatementsIndicatorSource {
  String get label => switch (this) {
    StatementsIndicatorSource.ledger => 'за даними обліку',
    StatementsIndicatorSource.comparatives => 'з порівняльних показників',
    StatementsIndicatorSource.payroll => 'з модуля «Зарплата»',
    StatementsIndicatorSource.organization => 'з картки організації',
    StatementsIndicatorSource.entered => 'введено',
    StatementsIndicatorSource.missing => 'немає даних',
  };
}
