part of 'setup_logic.dart';

/// The state of a row of «Податки» (`balances.taxes[].side` of the draft): a
/// debt to the budget (credit of 64x) or an overpayment (debit). These codes
/// are the client's own, unlike those of the server's [SetupBalanceSide].
enum DraftTaxSide {
  debt,
  overpaid;

  static DraftTaxSide? parse(Object? wire) => parseWire(values, wire);
}

/// A tab of the balances step: its name (`setup-balances-<name>`, the rows
/// `balances.<name>`), its label and its place among the tabs. The core has
/// the tabs below; a module adds its own with its part
/// ([SetupBalanceTab]). The tabs are constants: one tab is one object.
final class BalanceTab {
  const BalanceTab(
    this.name,
    this.label, {
    required this.order,
    this.notInAccounts = false,
  });

  final String name;
  final String label;

  /// The tabs go by it, and so do their entries, checks and rows of
  /// `org.create`; those of the core are ten apart.
  final int order;

  /// The tab holds what the account balances do not (the income of the year),
  /// so a transfer of balances from another program does not bring it.
  final bool notInAccounts;

  static const cash = BalanceTab('cash', 'Гроші', order: 10);
  static const customers = BalanceTab('customers', 'Покупці', order: 20);
  static const suppliers = BalanceTab('suppliers', 'Постачальники', order: 30);
  static const stock = BalanceTab('stock', 'Запаси', order: 40);
  static const taxes = BalanceTab('taxes', 'Податки', order: 60);
  static const equity = BalanceTab('equity', 'Капітал і інше', order: 70);

  /// «Обороти з 1 січня»: the turnovers of the income and expense accounts
  /// (classes 7–9) from 1 January to the day before the start, for an
  /// organization that starts after 1 January (the document «Обороти до початку
  /// обліку», [asksPreStart]). The account balances do not hold them.
  static const preStart = BalanceTab(
    'preStart',
    'Обороти з 1 січня',
    order: 76,
    notInAccounts: true,
  );
  static const assets = BalanceTab('assets', 'ОЗ і НМА', order: 80);

  /// The tabs of the core, in their order.
  static const core = [
    cash,
    customers,
    suppliers,
    stock,
    taxes,
    equity,
    preStart,
    assets,
  ];

  @override
  String toString() => 'BalanceTab($name)';
}

/// Every «Залишки» tab of draft [d], shown or not: those of the core and of the
/// parts, in order.
List<BalanceTab> allBalanceTabs(SetupDraft d) => byOrder([
  for (final t in BalanceTab.core) (t.order, t),
  for (final t in d.parts.tabs) (t.tab.order, t.tab),
]);

/// A tax of the seeded «Податки» catalog offered on the «Податки» tab. The
/// opening balance of a tax account (64, 65) is kept by tax (наказ Мінфіну
/// № 291: аналітичний облік рахунку 64 — за видами податків), so the row is
/// posted with the tax as the first subconto, on the account of the tax card
/// ([SetupBalanceTables.taxAccount]). The engine seeds [coreWizardTaxes]; a
/// module that seeds its own taxes offers them through its part
/// ([SetupPart.taxes]).
class WizardTax {
  const WizardTax(this.code, this.name, {this.kinds = _both, this.applies});

  final String code;
  final String name;

  /// Entity kinds the tax applies to.
  final Set<OrgKind> kinds;

  /// Whether the draft pays the tax beyond its [kinds] (the tax system, the VAT
  /// payer); `null` means every draft of those kinds.
  final bool Function(SetupDraft d)? applies;

  static const _both = {OrgKind.legal, OrgKind.fop};

  /// Offered to the entity of [d].
  bool offeredTo(SetupDraft d) =>
      kinds.contains(d.kind) && (applies?.call(d) ?? true);
}

/// Codes and accounts of the catalog `tax` seeded by the engine
/// (`Tax::PDFO`… in `accounting/catalogs/seed.rs`): the profit tax only on
/// the general system (ПКУ розд. III), ПДВ only for a VAT payer.
const coreWizardTaxes = <WizardTax>[
  WizardTax('pdfo', 'ПДФО'),
  // The full name of the catalog: the levy a payer of the single tax owes from
  // its own income is another tax, on the same account 642.
  WizardTax('military_levy', 'Військовий збір з доходів фізичних осіб'),
  WizardTax('esv', 'ЄСВ'),
  WizardTax('vat', 'ПДВ', applies: _vatPayer),
  WizardTax('profit_tax', 'Податок на прибуток', applies: paysProfitTax),
];

/// The catalog taxes the wizard knows: the engine's, then those of the module
/// parts, in order.
List<WizardTax> wizardTaxesOf(SetupDraft d) => [
  ...coreWizardTaxes,
  for (final p in d.parts.all) ...p.taxes,
];

WizardTax? wizardTaxOf(SetupDraft d, String? code) =>
    wizardTaxesOf(d).where((t) => t.code == code).firstOrNull;

/// Taxes offered to the entity of the draft, by its kind, tax system and
/// VAT status.
List<WizardTax> wizardTaxOptions(SetupDraft d) => [
  for (final t in wizardTaxesOf(d))
    if (t.offeredTo(d)) t,
];

/// Whether the draft has balance rows with an amount entered on any tab, of the
/// core or of a part (a transfer from BAS / 1С would double them).
bool hasBalanceRows(SetupDraft d) => allBalanceTabs(d).any(
  (t) =>
      !t.notInAccounts &&
      d
          .rows('balances.${t.name}')
          .any(
            (r) => const [
              'amount',
              'amountCur',
              'debt',
              'advance',
              'qty',
            ].any((k) => draftEntered(r[k]) != null),
          ),
);

/// An account offered on «Капітал і інше» (`setup.balanceTables.get`
/// `equity.accounts[]`): a leaf account of class 4 of the chart of наказ
/// Мінфіну № 291 (balances are posted only to leaf accounts), or the account a
/// module enters in parts (471 with «у т. ч. ЄСВ», when the vacation reserve is
/// on).
class SetupOpeningAccount {
  const SetupOpeningAccount({
    required this.account,
    required this.name,
    required this.side,
    this.fields = const [],
    this.policyOption,
  });

  factory SetupOpeningAccount.fromJson(JsonMap json) {
    final r = JsonReader(json);
    return SetupOpeningAccount(
      account: r.stringOr('account', ''),
      name: r.stringOr(r'account$', ''),
      side:
          SetupBalanceSide.parse(r.optString('side')) ??
          SetupBalanceSide.credit,
      fields: [
        for (final f in r.mapList('fields'))
          (
            key: JsonReader(f).stringOr('key', ''),
            label: JsonReader(f).stringOr('label', ''),
          ),
      ],
      policyOption: r.optString('policyOption'),
    );
  }

  final String account;
  final String name;

  /// The side of its usual balance, which is the side of a new row on it.
  final SetupBalanceSide side;

  /// The fields its row asks for besides the balance (`esv` «у т. ч. ЄСВ» of
  /// 471, НП(С)БО 11 п. 13), sent with the row as entered.
  final List<({String key, String label})> fields;

  /// The accounting policy option the account is offered with
  /// (`payroll.vacationReserve`); `null` means always.
  final String? policyOption;

  /// «401 Статутний капітал».
  String get label => '$account $name';
}

/// A tax of the catalog «Податки» with the account of its card
/// (`setup.balanceTables.get` `taxes.taxes[]`).
typedef SetupTaxAccount = ({String tax, String name, String account});

/// The accounts of the «Капітал і інше» and «Податки» tables of «Залишки», from
/// the server (`setup.balanceTables.get`; the client names no account): the
/// offered accounts, the account and side of a new row, and the tax accounts.
class SetupBalanceTables {
  const SetupBalanceTables({
    this.equity = const [],
    required this.newEquityRow,
    this.taxes = const [],
    required this.newTaxRow,
  });

  factory SetupBalanceTables.fromJson(JsonMap json) {
    final r = JsonReader(json);
    final equity = JsonReader(r.optMap('equity') ?? const {});
    final taxes = JsonReader(r.optMap('taxes') ?? const {});
    SetupOpeningAccount row(JsonReader of) =>
        SetupOpeningAccount.fromJson(of.optMap('newRow') ?? const {});
    return SetupBalanceTables(
      equity: [
        for (final a in equity.mapList('accounts'))
          SetupOpeningAccount.fromJson(a),
      ],
      newEquityRow: row(equity),
      taxes: [
        for (final t in taxes.mapList('taxes'))
          (
            tax: JsonReader(t).stringOr('tax', ''),
            name: JsonReader(t).stringOr('name', ''),
            account: JsonReader(t).stringOr('account', ''),
          ),
      ],
      newTaxRow: row(taxes),
    );
  }

  final List<SetupOpeningAccount> equity;
  final SetupOpeningAccount newEquityRow;
  final List<SetupTaxAccount> taxes;

  /// The account of a «Податки» row without a catalog tax.
  final SetupOpeningAccount newTaxRow;

  /// The accounts of «Капітал і інше» offered to [d]: those of a policy
  /// option only while it is on.
  List<SetupOpeningAccount> equityOffered(SetupDraft d) => [
    for (final a in equity)
      if (a.policyOption == null || setupPolicyOptionOn(d, a.policyOption!)) a,
  ];

  SetupOpeningAccount? equityAccount(Object? account) =>
      equity.where((a) => a.account == account).firstOrNull;

  /// The account of the card of the tax [code].
  String? taxAccount(String? code) =>
      taxes.where((t) => t.tax == code).firstOrNull?.account;
}

/// The document that the opening balances of fixed and intangible assets are
/// entered with after creation (the wizard has no table for them), as named in
/// the «ОЗ і НМА» menu.
const assetOpeningDocument = 'Введення залишків необоротних активів';
