import 'dart:convert';

import '../../core/format/currency.dart';
import '../../core/format/decimal.dart';
import '../../core/format/formatters.dart';
import '../../core/format/period.dart';
import '../../core/format/requisites.dart';
import '../../core/json.dart';
import '../../core/models/meta.dart';
import '../../core/models/org_profile.dart';
import '../../core/models/server_enums.g.dart';
import '../../core/wire_enum.dart';
import '../../core/validation/iban.dart';
import '../../core/validation/livr_messages.dart';
import 'setup_slots.dart';
import 'setup_tax_options.dart';

part 'setup_balances.dart';
part 'setup_checks.dart';
part 'setup_draft.dart';
part 'setup_paths.dart';
part 'setup_request.dart';

/// A step of «Нове підприємство»: its name (the keys `setup-step-<name>`,
/// `tab:setup-step-<name>`), label and place among the steps. The core has the
/// steps below; a module adds its own step with its part (`SetupPart.body`, the
/// «ПДВ» step of `vat`). Steps are constants: one step is one object.
final class SetupStep {
  const SetupStep(this.name, this.label, {required this.order});

  final String name;
  final String label;

  /// Steps are ordered by this; core steps are ten apart, so a module step fits
  /// between two of them.
  final int order;

  static const kind = SetupStep('kind', 'Вид суб\'єкта', order: 10);
  static const requisites = SetupStep('requisites', 'Реквізити', order: 20);
  static const tax = SetupStep('tax', 'Система оподаткування', order: 30);
  static const policy = SetupStep('policy', 'Облікова політика', order: 50);
  static const chart = SetupStep('chart', 'План рахунків', order: 60);
  static const start = SetupStep('start', 'Дата початку обліку', order: 70);
  static const balances = SetupStep('balances', 'Залишки', order: 80);
  static const summary = SetupStep('summary', 'Підсумок', order: 90);

  /// The steps of the core, in their order.
  static const core = [
    kind,
    requisites,
    tax,
    policy,
    chart,
    start,
    balances,
    summary,
  ];

  @override
  String toString() => 'SetupStep($name)';
}

/// The steps of draft [d]: those of the core and of the module parts
/// ([SetupParts.steps]) that it asks. A ФОП has no accounting policy or chart
/// of accounts (Закон 996-XIV ст. 2: the law covers legal entities; a ФОП keeps
/// an income book under ПКУ ст. 296). A module step is shown when its part says
/// so (`SetupPart.shown`).
List<SetupStep> setupStepsOf(SetupDraft d) => [
  for (final s in d.parts.steps)
    if (_stepAsked(s, d)) s,
];

bool _stepAsked(SetupStep s, SetupDraft d) {
  if (d.parts.ownStep(s) case final part?) {
    return part.shown?.call(d) ?? true;
  }
  return !d.isFop || (s != SetupStep.policy && s != SetupStep.chart);
}

/// Legal forms of step 1 with their КОПФГ code (ДК 002:2004).
const legalForms = <(String, String, String?)>[
  ('llc', 'Товариство з обмеженою відповідальністю (ТОВ)', '240'),
  ('pe', 'Приватне підприємство (ПП)', '120'),
  ('jsc', 'Акціонерне товариство (АТ)', '230'),
  ('other_legal', 'Інша юридична особа', null),
  ('fop', 'Фізична особа — підприємець (ФОП)', null),
];

// --- bank accounts and kinds of activity ------------------------------------

/// The «Реквізити» table of bank accounts (`requisites.bankAccounts`): each
/// bank account of the organization (IBAN, bank, currency, kind) is entered
/// here once, and the money balances refer to its rows.
const bankAccountsTable = 'bankAccounts';

/// The table of kinds of activity (`requisites.activities`): classes of the
/// КВЕД classifier (ДК 009:2010), one of which is the main one.
const activitiesTable = 'activities';

List<JsonMap> bankRows(SetupDraft d) => d.rows('requisites.$bankAccountsTable');

List<JsonMap> activityRows(SetupDraft d) =>
    d.rows('requisites.$activitiesTable');

/// The IBAN of a bank row without spaces, in upper case.
String bankIban(JsonMap r) =>
    (r['iban']?.toString() ?? '').replaceAll(RegExp(r'\s'), '').toUpperCase();

final _currencyCode = RegExp(r'^[A-Za-z]{3}$');

/// The currency code of a bank row (hryvnia if none is chosen): the value is a
/// reference to the «Валюти» catalog shown as «USD Долар США», or a code from a
/// previously saved draft.
String bankCurrencyCode(JsonMap r) {
  final v = r['currency']?.toString().trim() ?? '';
  if (v.isEmpty) return nationalCurrency;
  if (_currencyCode.hasMatch(v)) return v.toUpperCase();
  final shown = (r['currency\$']?.toString() ?? '').trim().split(' ').first;
  return _currencyCode.hasMatch(shown) ? shown.toUpperCase() : nationalCurrency;
}

bool bankForeign(JsonMap r) => !isNationalCurrency(bankCurrencyCode(r));

/// «UA21 3223 1300 … 6600 1, USD»: a bank row as a choice.
String bankRowLabel(JsonMap r) {
  final iban = bankIban(r);
  final shown = iban.isEmpty ? 'IBAN не вказано' : groupIban(iban);
  return '$shown, ${bankCurrencyCode(r)}';
}

/// The bank row a money balance refers to (`account` is its `uid`).
JsonMap? bankRowOf(SetupDraft d, Object? uid) {
  if (uid == null) return null;
  for (final r in bankRows(d)) {
    if ('${r['uid']}' == '$uid') return r;
  }
  return null;
}

final _kvedClassCode = RegExp(r'^\d{2}\.\d{2}$');

/// Whether [code] is the code of a class of КВЕД ДК 009:2010 (`31.09`).
bool isKvedClassCode(String code) => _kvedClassCode.hasMatch(code);

/// The code of a kind of activity (`62.01`): the value is a reference to the
/// classifier shown as «62.01 Комп'ютерне програмування», or a code. A row
/// chosen in the table holds only the id and name («Виробництво інших меблів»)
/// until the wizard asks the classifier for its code
/// (`_SetupWizardPageState._resolveActivityCodes`); until then, the id is
/// returned.
String activityCode(JsonMap r) {
  final v = r['kved']?.toString().trim() ?? '';
  if (isKvedClassCode(v)) return v;
  final shown = (r['kved\$']?.toString() ?? '').trim().split(' ').first;
  return isKvedClassCode(shown) ? shown : v;
}

/// The code of the main kind of activity of the draft (`31.09`), `''` when
/// none is chosen.
String mainActivityCode(SetupDraft d) {
  final main = activitiesMainFirst(d);
  return main.isEmpty ? '' : activityCode(main.first);
}

/// Whether a КВЕД belongs to section C «Переробна промисловість» — divisions
/// 10–33 of КВЕД ДК 009:2010.
bool isManufacturingKved(String code) {
  final division = int.tryParse(code.split('.').first);
  return division != null && division >= 10 && division <= 33;
}

/// The kinds of activity of the draft, the main one first: the only row is
/// the main one.
List<JsonMap> activitiesMainFirst(SetupDraft d) {
  final rows = activityRows(d);
  final main = rows.length == 1
      ? rows
      : [
          for (final r in rows)
            if (r['main'] == true) r,
        ];
  return [
    ...main,
    for (final r in rows)
      if (!main.contains(r)) r,
  ];
}

/// The columns of the «Реквізити» tables ([bankAccountsTable],
/// [activitiesTable]): the fields of the server's model, namely `iban`,
/// `bankName`, `currency`, `kind` of the catalog `bank_account` and the table
/// `activities` of `organization` (`meta.catalogTypes`), or the same fields
/// described here when an older server publishes none. The tables are held as
/// an `organization` form, so their cell pickers use the choice of the
/// organization card.
CatalogTypeMeta requisitesTablesMeta(List<CatalogTypeMeta> types) {
  CatalogTypeMeta? of(String code) =>
      types.where((t) => t.code == code).firstOrNull;
  final bank = of('bank_account');
  const names = ['iban', 'bankName', 'currency', 'kind'];
  final fields = [
    for (final n in names) ?bank?.fields.where((f) => f.name == n).firstOrNull,
  ];
  return CatalogTypeMeta(
    code: 'organization',
    label: 'Організація',
    labelPlural: 'Організації',
    tables: [
      TableMeta(
        name: bankAccountsTable,
        label: 'Банківські рахунки',
        fields: fields.length == names.length ? fields : _bankFields,
      ),
      of('organization')?.table(activitiesTable) ??
          const TableMeta(
            name: activitiesTable,
            label: 'Види діяльності (КВЕД)',
            fields: _activityFields,
          ),
    ],
  );
}

final _bankFields = [
  FieldMeta(
    name: 'iban',
    label: 'IBAN',
    kind: FieldKind.string,
    required: true,
  ),
  FieldMeta(name: 'bankName', label: 'Банк', kind: FieldKind.string),
  FieldMeta(
    name: 'currency',
    label: 'Валюта',
    kind: FieldKind.ref,
    refType: 'currency',
  ),
  FieldMeta(
    name: 'kind',
    label: 'Вид рахунку',
    kind: FieldKind.enum_,
    required: true,
    defaultValue: BankAccountKind.current.wire,
    enumValues: [
      for (final k in BankAccountKind.values)
        EnumValue(value: k.wire, label: k.label),
    ],
  ),
];

const _activityFields = [
  FieldMeta(
    name: 'kved',
    label: 'Вид діяльності (КВЕД)',
    kind: FieldKind.ref,
    refType: 'kved',
    required: true,
  ),
  FieldMeta(
    name: 'main',
    label: 'Основний',
    kind: FieldKind.bool_,
    defaultValue: false,
    exclusive: true,
  ),
];

// --- error attribution --------------------------------------------------------

// --- validation -------------------------------------------------------------

// --- enterprise category ----------------------------------------------------

/// The enterprise category under Закон 996-XIV ч. 2 ст. 2: a category applies
/// when at least two of its three criteria are met (balance sheet assets and
/// net revenue in euros, average number of employees). Thresholds (unverified):
/// micro 350 000 / 700 000 / 10; small 4 000 000 / 8 000 000 / 50; medium
/// 20 000 000 / 40 000 000 / 250.
StatementsCategory? enterpriseCategory({
  required Decimal? assetsEur,
  required Decimal? revenueEur,
  required int? employees,
}) {
  if (assetsEur == null || revenueEur == null || employees == null) {
    return null;
  }
  bool fits(int assets, int revenue, int staff) {
    var n = 0;
    if (assetsEur <= Decimal.fromInt(assets)) n++;
    if (revenueEur <= Decimal.fromInt(revenue)) n++;
    if (employees <= staff) n++;
    return n >= 2;
  }

  if (fits(350000, 700000, 10)) return StatementsCategory.micro;
  if (fits(4000000, 8000000, 50)) return StatementsCategory.small;
  if (fits(20000000, 40000000, 250)) return StatementsCategory.medium;
  return StatementsCategory.large;
}

/// Statements set of a category (НП(С)БО 25 for micro and small, НП(С)БО 1
/// for the rest).
ReportingFramework frameworkForCategory(StatementsCategory? category) =>
    switch (category) {
      StatementsCategory.micro => ReportingFramework.micro,
      StatementsCategory.small || null => ReportingFramework.small,
      StatementsCategory.medium ||
      StatementsCategory.large => ReportingFramework.full,
    };

/// The category in the note of the step «Облікова політика» («Категорія:
/// мале підприємство.»).
extension StatementsCategorySetupLabel on StatementsCategory {
  String get setupLabel => switch (this) {
    StatementsCategory.micro => 'мікропідприємство',
    StatementsCategory.small => 'мале підприємство',
    StatementsCategory.medium => 'середнє підприємство',
    StatementsCategory.large => 'велике підприємство',
  };
}

/// The statements in the wizard: [setupLabel] is the choice on the «Облікова
/// політика» step with its norm, [forms] the forms shown in the note and the
/// summary.
extension ReportingFrameworkSetupLabel on ReportingFramework {
  String get setupLabel => switch (this) {
    ReportingFramework.micro => 'Мікро: ф. № 1-мс і № 2-мс (НП(С)БО 25)',
    ReportingFramework.small => 'Мале: ф. № 1-м і № 2-м (НП(С)БО 25)',
    ReportingFramework.full => 'Повна: ф. № 1–5 (НП(С)БО 1)',
  };

  String get forms => switch (this) {
    ReportingFramework.micro => 'ф. № 1-мс/2-мс',
    ReportingFramework.small => 'ф. № 1-м/2-м',
    ReportingFramework.full => 'ф. № 1–5',
  };
}

// --- opening balances -------------------------------------------------------

// The side of a row of «Капітал і інше» and of «Обороти до початку обліку»
// (`balances.equity[].side`, `balances.preStart[].side` of the draft) is the
// server's `SetupBalanceSide` (`setup.balanceTables.get`): `org.create` gets
// the amount as `dr` or `cr`.

/// The side of the usual turnover of [account] by its kind in the chart: a
/// debit of an active account (an expense, the deductions 704), a credit of a
/// passive one (an income); `null` for another kind or no account.
SetupBalanceSide? naturalSide(AccountMeta? account) =>
    switch (AccountKind.parse(account?.kind)) {
      AccountKind.a => SetupBalanceSide.debit,
      AccountKind.p => SetupBalanceSide.credit,
      AccountKind.ap || null => null,
    };

/// The limit of the cash desk on «Залишки → Гроші» (`cashDesk.limit` of
/// `org.create`).
const cashDeskLimitPath = 'cashDesk.limit';

/// Whether the wizard sets the period lock on the balances date: asked on
/// «Початок обліку», unless a part defers it ([SetupPart.lockDeferred]: the
/// balances come from BAS / 1С, and the lock would reject the migration on that
/// date).
bool setsLockDate(SetupDraft d) =>
    d.flag('start.setLockDate') && lockDeferredOf(d) == null;

/// Why the lock on the balances date waits, as the first part that defers it
/// says; `null` if it does not wait.
String? lockDeferredOf(SetupDraft d) {
  for (final p in d.parts.all) {
    if (p.lockDeferred?.call(d) case final why?) return why;
  }
  return null;
}

/// An amount of the draft (`"1500.00"`, typed `1 500`), zero when there is
/// none.
Decimal draftAmount(Object? v) =>
    Decimal.tryParse(v?.toString().replaceAll(' ', '') ?? '') ?? Decimal.zero;

/// The foreign currency of a customer or supplier row (`USD`); `null` for
/// hryvnias.
String? settlementCurrency(JsonMap r) {
  final code = r['currency']?.toString().trim().toUpperCase() ?? '';
  return foreignCurrency(code);
}

/// The upper-case country of registration of the party of a customer or
/// supplier row (`US`); `null` if not given.
String? settlementCountry(JsonMap r) {
  final code = r['country']?.toString().trim().toUpperCase() ?? '';
  return code.isEmpty ? null : code;
}

/// The currency of the money balance [r] on a bank account in a currency
/// (`USD`), `null` for the cash desk and an account in hryvnias.
String? cashRowCurrency(SetupDraft d, JsonMap r) {
  if (CashBalanceKind.parse(r['kind']) != CashBalanceKind.bank) return null;
  final bank = bankRowOf(d, r['account']);
  return bank != null && bankForeign(bank) ? bankCurrencyCode(bank) : null;
}

bool _vatPayer(SetupDraft d) => d.vatPayer;

/// The draft is on the general system of taxation.
bool onGeneralSystem(SetupDraft d) => d.orgTaxSystem == OrgTaxSystem.general;

/// The draft pays the profit tax: a legal entity on the general system (ПКУ
/// п. 133.1). An entrepreneur on it pays ПДФО (ПКУ ст. 177).
bool paysProfitTax(SetupDraft d) => onGeneralSystem(d) && !d.isFop;

/// The draft pays the single tax (any group; ПКУ гл. 1 розд. XIV).
bool paysSingleTax(SetupDraft d) => d.orgTaxSystem?.isSingleTax ?? false;

// --- org.setup request ------------------------------------------------------

/// Whether the wizard asks for the turnovers from 1 January
/// ([BalanceTab.preStart]): a legal entity whose accounting starts after 1
/// January (the income statement and the profit tax of the year are cumulative
/// from 1 January, ч. 1 ст. 13 Закону № 996-XIV). An entrepreneur enters the
/// year's income on the single tax tab.
bool asksPreStart(SetupDraft d) => !d.isFop && (d.startPeriod?.month ?? 1) != 1;

/// The unit of a new «Запаси» row: the code of «шт» in the catalog `unit`.
const defaultStockUnit = 'pcs';

/// An amount of the draft as `org.create` takes it: `"1500.00"`.
String draftWire(Object? v) => draftAmount(v).toStringAsFixed(2);

/// Whether the draft amount is non-zero. For module parts that send a block
/// only when it holds an amount; core rows send what is entered
/// ([draftEntered]).
bool draftNonZero(Object? v) => draftAmount(v) != Decimal.zero;

/// A draft amount field as `org.create` takes it, **as entered**: a typed 0 is
/// `"0.00"` and an empty field is `null`, since «не введено» is not 0
/// (otherwise a typed 0 of «ПДВ з авансу (643)» would not be sent, and the
/// server would take the VAT of the advance itself). Text that is not a number
/// is sent as typed, so the server names the field.
String? draftEntered(Object? v, {int scale = 2}) {
  final text = v?.toString().replaceAll(RegExp(r'\s'), '') ?? '';
  if (text.isEmpty) return null;
  return Decimal.tryParse(text)?.toStringAsFixed(scale) ?? text;
}

/// The `draft` of `org.create` in the engine's format (`engine/src/setup.rs`):
/// the organization with its profile, policy, start date, bank accounts,
/// sub-accounts, balances and module parts. The wizard keeps its own, more
/// detailed draft ([SetupDraft]) in `setup.draft.*`, and this one is created
/// from it. The path of policy option [o] in the draft is `policy.<key>`, its
/// path in the policy record itself (`policy.inventoryMethod`,
/// `policy.assets.assetThreshold`, `policy.closing.doubtfulDebts.method`), so
/// the draft's `policy` holds the options as the record does, and an
/// `org.create` error `draft.policy.<key>` names the field.
String setupPolicyPath(PolicyOptionMeta o) => 'policy.${o.key}';

/// The policy section of the salary options, asked when the profile has
/// employees.
const _payrollSection = 'payroll';

/// The names of the vacation reserve options in the salary section
/// ([_payrollSection]). A micro-enterprise is allowed not to create the reserve
/// (НП(С)БО 25 розд. I п. 7), so the wizard does not ask them of one.
const setupVacationReserveOptions = {
  'vacationReserve',
  'vacationReservePercent',
};

/// Whether the draft is of a micro-enterprise or a non-entrepreneurial society:
/// by the category computed on the step or by micro-enterprise statements
/// (НП(С)БО 25 розд. I п. 7), as the server reads the draft
/// (`DraftProfile::micro`). An unknown category is not «мікро».
bool setupMicro(SetupDraft d) =>
    _category(d) == StatementsCategory.micro ||
    d.reportingFramework == ReportingFramework.micro;

/// Whether the vacation reserve is mandatory for the draft: a legal entity with
/// employees that is not a micro-enterprise (НП(С)БО 25 розд. I п. 7). The
/// wizard switches it on (the server's typical value,
/// `setup.profileDefault.get`) and does not finish without its percentage
/// ([checkStep]); a micro-enterprise is not asked about it.
bool setupVacationReserveRequired(SetupDraft d) =>
    !d.isFop && d.flag('profile.hasEmployees') && !setupMicro(d);

/// Whether the wizard asks option [o] (`setup: true`) for draft [d], and sends
/// it: never for an entrepreneur (no accounting policy); the salary options
/// only with employees in the profile, and not the vacation reserve for a
/// micro-enterprise ([setupMicro], НП(С)БО 25 розд. I п. 7); the «Необоротні
/// активи» options only with fixed assets in the profile.
bool setupAsksPolicyOption(PolicyOptionMeta o, SetupDraft d) {
  if (!o.setup || d.isFop) return false;
  return switch (o.module) {
    _payrollSection =>
      d.flag('profile.hasEmployees') &&
          !(o.group == null &&
              setupVacationReserveOptions.contains(o.field.name) &&
              setupMicro(d)),
    'assets' => d.flag('profile.hasFixedAssets'),
    _ => true,
  };
}

/// The «Інші залишки» rows of `org.create` (`balances.accounts`) in request
/// order: the taxes and the «Капітал і інше» rows with an amount, each with its
/// draft table. This is the only place that defines the order, for both the
/// request ([setupRequest]) and the field of a `draft.balances.accounts[i]`
/// error ([setupFieldOfPath]).
List<({String table, JsonMap row})> setupAccountRows(SetupDraft d) => [
  for (final table in const ['taxes', 'equity'])
    for (final r in d.rows('balances.$table'))
      if (draftEntered(r['amount']) != null) (table: table, row: r),
];

/// Whether the vacation reserve is on in the «Облікова політика» step and the
/// wizard asks it of the draft ([setupAsksPolicyOption]): then «Залишки» offer
/// the balance of 471 «Забезпечення виплат відпусток».
bool setupVacationReserveOn(SetupDraft d) =>
    setupVacationReserveRequired(d) && d.flag('policy.payroll.vacationReserve');

/// Whether accounting policy option [option] (`payroll.vacationReserve`) is on
/// in the draft and asked of it: a vacation reserve option only where the
/// reserve is required ([setupVacationReserveOn]).
bool setupPolicyOptionOn(SetupDraft d, String option) =>
    d.flag('policy.$option') &&
    (!setupVacationReserveOptions.any((n) => option.endsWith('.$n')) ||
        setupVacationReserveRequired(d));

/// Whether the organization of the draft is a Дія Сіті resident: its system
/// offers the status (`setup.taxOption.list` `systems[].diiaCity`: a legal
/// entity, ст. 5 Закону № 1667-IX; on the single tax, the draft check warns of
/// the cancellation from the quarter after the status is acquired) and the flag
/// is set.
bool diiaCityResident(SetupDraft d) =>
    d.diiaCityAllowed && d.flag('tax.diiaCityResident');

/// The draft path of «Дата державної реєстрації» of the step «Система
/// оподаткування» (a payer of the single tax).
const registrationDatePath = 'tax.registrationDate';

/// The draft paths of the monthly rate of groups 1–2 (its amount or its percent)
/// and of the decision of the local council that sets it (п. 293.2 ПКУ).
const councilRatePath = 'tax.fixedRate';
const councilPercentPath = 'tax.councilRatePercent';
const councilDecisionPath = 'tax.localCouncilDecision';

/// Whether the wizard asks for the rate of the local council: groups 1–2.
bool asksCouncilRate(SetupDraft d) =>
    d.orgTaxSystem == OrgTaxSystem.single1 ||
    d.orgTaxSystem == OrgTaxSystem.single2;

/// Codes of the taxes with a non-zero balance on the «Податки» tab.
Set<String> taxCodesOf(SetupDraft d) => {
  for (final r in d.rows('balances.taxes'))
    if (draftEntered(r['amount']) != null && r['tax'] != null)
      r['tax'].toString(),
};

StatementsCategory? _category(SetupDraft d) => enterpriseCategory(
  assetsEur: Decimal.tryParse(d.str('policy.categoryAssetsEur')),
  revenueEur: Decimal.tryParse(d.str('policy.categoryRevenueEur')),
  employees: int.tryParse(d.str('policy.categoryEmployees')),
);

/// Whether the draft keeps money in a foreign currency: a bank account of
/// «Реквізити» or a debt of «Залишки» in a currency other than the hryvnia.
bool usesForeignCurrency(SetupDraft d) =>
    bankRows(d).any(bankForeign) ||
    [
      ...d.rows('balances.customers'),
      ...d.rows('balances.suppliers'),
    ].any((r) => settlementCurrency(r) != null);

/// The first day of the quarter after that of [isoDate] (`2025-03-14` →
/// `2025-04-01`): the special conditions of a Дія Сіті resident start no
/// earlier (пп. 141.10.2 ПКУ; the server's `diia_city::after_quarter_of`).
/// `null` for no date.
String? quarterAfter(String isoDate) {
  final d = Fmt.parseIso(isoDate);
  if (d == null) return null;
  final next = DateTime(d.year, (d.month - 1) ~/ 3 * 3 + 4);
  return Fmt.iso(next);
}
