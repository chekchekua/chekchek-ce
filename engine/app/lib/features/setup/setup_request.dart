part of 'setup_logic.dart';

/// [policyOptions] is `meta.policyOptions`: the options of the «Облікова
/// політика» step go to `draft.policy` ([setupPolicy]).
JsonMap setupRequest(
  SetupDraft d, {
  SetupBalanceTables? tables,
  Map<String, String> taxIds = const {},
  List<PolicyOptionMeta> policyOptions = const [],
}) {
  tables ??= d.balanceTables;
  final fop = d.isFop;
  // Every row of the table, in order: a `draft.bankAccounts[i]` error is shown
  // in row i ([setupFieldOfPath]).
  final banks = bankRows(d);
  final bankAccounts = <JsonMap>[
    for (final r in banks)
      {
        'iban': bankIban(r),
        'kind': r['kind']?.toString() ?? BankAccountKind.current.wire,
        if ((r['bankName']?.toString().trim() ?? '').isNotEmpty)
          'bankName': r['bankName'].toString().trim(),
        if ((r['currency']?.toString().trim() ?? '').isNotEmpty)
          'currency': r['currency'].toString().trim(),
      },
  ];

  // The module parts (`vat`, `fop`), in module order.
  final modules = <String, Object?>{
    for (final p in d.parts.all) ...?p.modules?.call(d),
  };

  return {
    'kind': d.kind.wire,
    'organization': _organizationRequest(d),
    // The flags the draft has, the server's typical ones
    // (`setup.profileDefault.get`) or the accountant's. A flag the draft lacks
    // is the server's to decide (a card without the key keeps the profile of
    // the old cards).
    'profile': {
      if (d.get('profile') case final Map<String, Object?> p)
        for (final MapEntry(:key, :value) in p.entries)
          if (value is bool) key: value,
    },
    if (!fop) 'policy': setupPolicy(d, policyOptions),
    'accountingStartDate': ?_entered(d, 'start.date'),
    'bankAccounts': bankAccounts,
    // The limit of the cash desk set by the enterprise (п. 14–15 розд. II
    // Положення НБУ № 148); a ФОП sets none
    if (!fop && draftEntered(d.get(cashDeskLimitPath)) != null)
      'cashDesk': {'limit': draftEntered(d.get(cashDeskLimitPath))},
    'subaccounts': [
      for (final r in d.rows('subaccounts'))
        {
          'parent': r['parent']?.toString().trim(),
          'code': r['code']?.toString().trim(),
          'name': r['name']?.toString().trim(),
        },
    ],
    // The tables of the tabs in their order: those of the parts (the salary
    // debts of `payroll`) among those of the core.
    'balances': {
      for (final (key, value) in byOrder([
        (BalanceTab.cash.order, ('cash', _cashRequest(d))),
        (BalanceTab.customers.order, ('customers', _customersRequest(d))),
        (BalanceTab.suppliers.order, ('suppliers', _suppliersRequest(d))),
        (BalanceTab.stock.order, ('stock', _stockRequest(d))),
        for (final t in d.parts.tabs)
          if (t.request case final request?)
            (t.tab.order, (t.tab.name, request(d))),
        (
          BalanceTab.taxes.order,
          ('accounts', _accountsRequest(d, tables, taxIds)),
        ),
        if (asksPreStart(d) && preStartRequest(d).isNotEmpty)
          (BalanceTab.preStart.order, ('preStart', preStartRequest(d))),
      ]))
        key: value,
    },
    'lockOpening': setsLockDate(d),
    if (modules.isNotEmpty) 'modules': modules,
    // The status record starts on the date of the register entry (a resident's
    // ЄСВ payer status, J0500111 рядок 085, follows from it).
    if (diiaCityResident(d)) 'diiaCity': _diiaCityRequest(d),
  };
}

/// The text at [path] of the draft, `null` when blank.
String? _entered(SetupDraft d, String path) => _text(d.str(path));

String? _text(Object? v) {
  final t = v?.toString().trim() ?? '';
  return t.isEmpty ? null : t;
}

/// The card of the organization.
JsonMap _organizationRequest(SetupDraft d) {
  final fop = d.isFop;
  return <String, Object?>{
    'name': _entered(d, 'requisites.shortName'),
    'fullName': _entered(d, 'requisites.fullName'),
    'edrpou': _entered(d, 'requisites.code'),
    'kopfg': _entered(d, 'requisites.kopfg'),
    // Classes of the classifier (an id, or a code in an older draft, which the
    // server resolves); a single row is the main one.
    if (activityRows(d).isNotEmpty)
      'activities': [
        for (final r in activityRows(d))
          {
            'kved': r['kved'],
            'main': activityRows(d).length == 1 || r['main'] == true,
          },
      ],
    'taxOffice': _entered(d, 'requisites.taxOffice'),
    'address': _entered(d, 'requisites.address'),
    'phone': _entered(d, 'requisites.phone'),
    'email': _entered(d, 'requisites.email'),
    'directorName': _entered(d, 'requisites.directorName'),
    // Fills the card's «Керівник (ПІБ)», «Головний бухгалтер (ПІБ)» and
    // «Середня кількість працівників» too, so they are not left empty although
    // the wizard asks for them: the wizard has one name field, the signature
    // one.
    'director': _entered(d, 'requisites.directorName'),
    if (!fop) 'accountant': _entered(d, 'requisites.accountantName'),
    if (!fop) 'employees': int.tryParse(d.str('policy.categoryEmployees')),
    // A ФОП signs reports with their own РНОКПП, the code above (the wizard
    // asks for it once).
    'directorRnokpp': fop
        ? _entered(d, 'requisites.code')
        : _entered(d, 'requisites.directorRnokpp'),
    if (!fop) 'accountantName': _entered(d, 'requisites.accountantName'),
    if (!fop) 'accountantRnokpp': _entered(d, 'requisites.accountantRnokpp'),
    'zip': _entered(d, 'requisites.zip'),
    'nameEn': _entered(d, 'requisites.nameEn'),
    'addressEn': _entered(d, 'requisites.addressEn'),
    'katottg': _entered(d, 'requisites.katottg')?.toUpperCase(),
    if (!fop) 'koatuu': _entered(d, 'requisites.koatuu'),
    // What the parts add: the VAT status of `vat`.
    for (final p in d.parts.all) ...?p.organization?.call(d),
    'taxSystem': d.taxSystem,
    if (!fop)
      'reportingFramework':
          _entered(d, 'policy.reportingFramework') ??
          ReportingFramework.small.wire,
    if (!fop) 'enterpriseCategory': _category(d)?.wire,
  }..removeWhere((_, v) => v == null);
}

/// The money of the enterprise. A row on a bank account names the row of
/// `bankAccounts` it refers to.
List<JsonMap> _cashRequest(SetupDraft d) {
  final banks = bankRows(d);
  final cash = <JsonMap>[];
  for (final r in d.rows('balances.cash')) {
    final kind = CashBalanceKind.parse(r['kind']) ?? CashBalanceKind.cash;
    if (kind == CashBalanceKind.cash) {
      cash.add({'kind': kind.wire, 'amount': ?draftEntered(r['amount'])});
      continue;
    }
    // The row of the table it refers to, by its number in `bankAccounts`.
    final bank = bankRowOf(d, r['account']);
    final index = bank == null ? -1 : banks.indexOf(bank);
    final foreign = bank != null && bankForeign(bank);
    cash.add({
      'kind': kind.wire,
      if (index >= 0) 'bankAccount': index,
      'amount': ?draftEntered(r['amount']),
      if (foreign) 'currency': bank['currency'].toString().trim(),
      if (foreign) 'curAmount': ?draftEntered(r['amountCur']),
    });
  }
  return cash;
}

/// What a debt of a customer and one to a supplier have in common.
JsonMap _partyRequest(SetupDraft d, JsonMap r) => {
  'counterparty': {
    'name': r['counterparty']?.toString().trim(),
    if ((r['edrpou']?.toString().trim() ?? '').isNotEmpty)
      'edrpou': r['edrpou'].toString().trim(),
    // The card's «Вид»: if blank, the server sets it by the code and the
    // side.
    if ((r['kind']?.toString().trim() ?? '').isNotEmpty)
      'kind': r['kind'].toString().trim(),
    // The VAT status of the card goes in the `counterparty` catalog fields
    // (`ipn`, `vatPayer`), which the server keeps in the card it creates.
    // Without them every party would be a non-payer.
    if ((r['ipn']?.toString().trim() ?? '').isNotEmpty)
      'ipn': r['ipn'].toString().trim(),
    if (r['vatPayer'] == true) 'vatPayer': true,
    // The country of registration: the server makes a party from another
    // country, and a party with a currency but no Ukrainian code, a
    // nonresident, whose debt goes to 362 / 632 even in hryvnias; it keeps
    // the country only of a nonresident.
    'country': ?settlementCountry(r),
  },
  'debt': ?draftEntered(r['debt']),
  'advance': ?draftEntered(r['advance']),
  // The VAT treatment of the row's supplies (`WITH_VAT`, `EXEMPT`,
  // `WITHOUT_VAT`): the server takes the VAT that was not entered from it.
  // Asked only of a VAT payer.
  if (d.vatPayer) 'vatRegime': ?r['vatRegime'],
  if (settlementCurrency(r) case final currency?) ...{
    'currency': currency,
    'curAmount': ?draftEntered(r['amountCur']),
  },
};

List<JsonMap> _customersRequest(SetupDraft d) => [
  for (final r in d.rows('balances.customers'))
    {
      ..._partyRequest(d, r),
      if (d.vatPayer) 'advanceVat': ?draftEntered(r['advanceVat']),
    },
];

List<JsonMap> _suppliersRequest(SetupDraft d) => [
  for (final r in d.rows('balances.suppliers'))
    {
      ..._partyRequest(d, r),
      // «ПК з авансу» is allowed only with a registered input tax invoice
      // (ПКУ п. 198.6). The mark goes with every advance of a VAT payer: with
      // it the server computes the credit and posts Дт 00 Кт 644; an amount
      // is sent when typed (0 too), and the server warns if it differs.
      if (d.vatPayer && draftEntered(r['advance']) != null)
        'vatRegistered': r['vatRegistered'] == true,
      if (r['vatRegistered'] == true)
        'advanceVat': ?draftEntered(r['advanceVat']),
    },
];

/// A row with no account gets the item's account by the server's rule (its
/// kind: materials 201, products 26, goods 281…); the warehouse is the main
/// one if blank, or a new one by its name.
List<JsonMap> _stockRequest(SetupDraft d) => [
  for (final r in d.rows('balances.stock'))
    {
      'item': {
        'name': r['item']?.toString().trim(),
        'unit': _text(r['unit']) ?? defaultStockUnit,
        'kind': ?_text(r['kind']),
      },
      'qty': ?draftEntered(r['qty'], scale: 3),
      'amount': ?draftEntered(r['amount']),
      'account': ?_text(r['account']),
      'warehouse': ?_text(r['warehouse']),
    },
];

/// The balances entered by account: the taxes and the equity.
List<JsonMap> _accountsRequest(
  SetupDraft d,
  SetupBalanceTables? tables,
  Map<String, String> taxIds,
) => [
  for (final (:table, row: r) in setupAccountRows(d))
    if (table == 'taxes')
      {
        'account':
            tables?.taxAccount(r['tax']?.toString()) ??
            r['account']?.toString() ??
            tables?.newTaxRow.account,
        DraftTaxSide.parse(r['side']) == DraftTaxSide.overpaid ? 'dr' : 'cr':
            draftEntered(r['amount']),
        'sub1': ?taxIds[r['tax']?.toString()],
      }
    else
      {
        'account': r['account']?.toString() ?? tables?.newEquityRow.account,
        SetupBalanceSide.parse(r['side']) == SetupBalanceSide.debit
            ? 'dr'
            : 'cr': draftEntered(
          r['amount'],
        ),
        // The fields the account asks for (the part of the ESV of 471) are
        // sent as entered: blank is not 0, so the server asks for it (the
        // wizard does not guess for the accountant).
        for (final f
            in tables?.equityAccount(r['account'])?.fields ??
                const <({String key, String label})>[])
          f.key: ?draftEntered(r[f.key]),
      },
];

JsonMap _diiaCityRequest(SetupDraft d) => {
  'resident': true,
  'statusDate': _entered(d, 'tax.diiaCityStatusDate'),
  'profitRegime': (d.diiaCityProfitRegime ?? ProfitRegime.general).wire,
  // «Особливі умови з»: if blank, the quarter after the register entry
  // (the server's rule).
  if (d.diiaCityProfitRegime == ProfitRegime.special)
    'specialFrom': ?_entered(d, 'tax.diiaCitySpecialFrom'),
  'qualifiedIncomeOk': true,
  // The flags that determine the PDFO and ESV rates.
  'startup': d.flag('tax.diiaCityStartup'),
  'defenceCity': d.flag('tax.diiaCityDefenceCity'),
};

/// `draft.policy` of `org.create`, built from the metadata options
/// ([policyOptions]) that the wizard asks ([setupAsksPolicyOption]) and that
/// have a value in the draft: a flat option is a top-level key, an option of a
/// section `policy.<module>.<name>`, of a group
/// `policy.<module>.<group>.<name>`. Then come what the parts add
/// ([SetupPart.policy]) and the profit tax period with the tax differences from
/// «Система оподаткування».
JsonMap setupPolicy(SetupDraft d, List<PolicyOptionMeta> policyOptions) {
  var policy = <String, Object?>{};
  for (final o in policyOptions) {
    if (!setupAsksPolicyOption(o, d)) continue;
    final v = d.get(setupPolicyPath(o));
    if (v == null) continue;
    policy = o.withValue(policy, deepCopyJson(v));
  }
  // What the parts add: the VAT section of `vat`.
  for (final p in d.parts.all) {
    if (p.policy?.call(d) case final add?) SetupDraft._merge(policy, add);
  }
  // The tax step also asks options of the «Закриття періоду» section (the
  // server's `policy.closing.*`, `mod-closing`).
  if (paysProfitTax(d)) {
    SetupDraft._merge(policy, {
      'closing': {
        // If it is not chosen, the server takes the typical value of the
        // option.
        if (d.str('tax.profitTaxPeriod').isNotEmpty)
          'profitTaxPeriod': d.str('tax.profitTaxPeriod'),
        'applyTaxDifferences': d.flag('tax.applyTaxDifferences'),
      },
    });
  }
  return policy;
}

/// The `setup.profileDefault.get` params for draft [d]: the parts of its
/// profile that a typical value of a new organization depends on (the kind,
/// system, rate, VAT status, profile flags and start).
JsonMap setupDefaultsParams(SetupDraft d) => {
  'kind': d.kind.wire,
  if (d.taxSystem.isNotEmpty) 'taxSystem': d.taxSystem,
  if (d.str('tax.singleTaxRate').isNotEmpty)
    'singleTaxRate': d.str('tax.singleTaxRate'),
  'vatPayer': d.vatPayer,
  // The vacation reserve is typical of an employer that is not a
  // micro-enterprise (`DraftProfile::micro`). The statements are sent as
  // `org.create` gets them (the small ones if not chosen).
  if (!d.isFop)
    'reportingFramework': d.str('policy.reportingFramework').isEmpty
        ? ReportingFramework.small.wire
        : d.str('policy.reportingFramework'),
  if (_category(d) case final c? when !d.isFop) 'enterpriseCategory': c.wire,
  'profile': {
    for (final f in OrgProfile.profileFlags)
      if (d.get('profile.$f') case final bool v) f: v,
  },
  if (d.str('start.date').isNotEmpty) 'date': d.str('start.date'),
};

/// The rows of `balances.preStart` of `org.create`: the account, the
/// turnover Дт or Кт as entered (`draft.balances.preStart[i]`, the server
/// creates «Обороти до початку обліку» of them).
List<JsonMap> preStartRequest(SetupDraft d) => [
  for (final r in preStartRows(d))
    {
      'account': r['account']?.toString().trim(),
      SetupBalanceSide.parse(r['side']) == SetupBalanceSide.debit ? 'dr' : 'cr':
          draftEntered(r['amount']),
    },
];

/// The «Обороти з 1 січня» rows with an amount, in request order: the row of a
/// `draft.balances.preStart[i]` error is the i-th of them.
List<JsonMap> preStartRows(SetupDraft d) => [
  for (final r in d.rows('balances.${BalanceTab.preStart.name}'))
    if (draftEntered(r['amount']) != null) r,
];
