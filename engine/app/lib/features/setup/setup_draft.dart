part of 'setup_logic.dart';

/// The wire version of the wizard draft (`setup.draft.*`, `org.create`).
/// Version 2: one table of bank accounts and the kinds of activity on
/// «Реквізити», with money balances referring to the bank accounts. Version 3:
/// the VAT of an advance in a row is only what the accountant typed; the server
/// computes the rest and `setup.preview` shows it ([SetupDraft.migrate]).
const setupDraftVersion = 3;

/// The profile flags the wizard asks (`profile.<code>`): the large areas of the
/// card. «Є комісія або давальницька сировина» is asked only on the card, so a
/// new organization starts without it.
const setupProfileFlags = {
  'hasInventory',
  'hasProduction',
  'hasRetail',
  'hasEmployees',
  'hasForeignCurrency',
  'hasFixedAssets',
  'hasTransport',
};

/// The wizard draft: a JSON object kept on the server (`setup.draft.set`), so a
/// closed browser loses nothing. `org.create` gets the request built from it
/// ([setupRequest]). Values are addressed by dotted paths
/// (`requisites.fullName`). The draft goes with the [parts] of the modules in
/// the wizard: their fields are a part of it, and they answer what the core
/// asks of them ([vatPayer]).
class SetupDraft {
  SetupDraft(this.parts, [JsonMap? json])
    : data = deepCopyMap(json ?? _defaults(parts)) {
    migrate();
    _productionKved = mainActivityCode(this);
    _foreignSeen = usesForeignCurrency(this);
  }

  final JsonMap data;

  /// The parts of the modules in the wizard (`setupPart`).
  final SetupParts parts;

  /// The main activity code for which the «Виробництво» profile was last
  /// decided ([normalize]): a draft loaded with its КВЕД keeps the accountant's
  /// answer, and a new main manufacturing КВЕД proposes it again.
  String _productionKved = '';

  /// Whether the draft had a currency the last time [normalize] looked.
  bool _foreignSeen = false;

  /// The tax systems and rates the server offers to the draft's kind at its
  /// accounting start (`setup.taxOption.list`); `null` while unknown. Not part
  /// of the draft: the client keeps no list of systems, rates or profile rules.
  SetupTaxOptions? taxOptions;

  /// The typical values of a new organization with the draft's profile
  /// (`setup.profileDefault.get`); `null` while unknown. Not part of the draft.
  SetupDefaults? defaults;

  /// The accounts of «Капітал і інше» and «Податки» (`setup.balanceTables.
  /// get`); `null` while not known. Not a part of the draft.
  SetupBalanceTables? balanceTables;

  /// [defaults] when they are for the profile the draft has now.
  SetupDefaults? get defaultsNow =>
      defaults?.request == jsonEncode(setupDefaultsParams(this))
      ? defaults
      : null;

  /// Whether the wizard asks the profile flag [code] (`hasProduction`): it does
  /// if the flag switches something on for the draft's profile. This is the
  /// server's rule, the same one the organization card shows its flags by
  /// (`setup.profileDefault.get` `switchingFlags`; the client keeps no rule
  /// about which kind of person a flag is for). While the answer for the
  /// current profile is pending, the last one applies; while none is known,
  /// every flag is asked (`org.create` accepts any).
  bool asksFlag(String code) => defaults?.switchingFlags.contains(code) ?? true;

  /// Switches off the profile flags that switch nothing on for the draft's
  /// current profile ([defaultsNow], [asksFlag]): a flag the wizard does not
  /// ask must not stay «так» (a ФОП of group 1 has no «Є наймані працівники»,
  /// пп. 1 п. 291.4 ПКУ). Returns whether anything changed. Part of
  /// [normalize]; run on its own when the typical values arrive.
  bool fitProfileFlags() {
    final known = defaultsNow;
    if (known == null) return false;
    var changed = false;
    for (final f in OrgProfile.profileFlags) {
      if (!known.switchingFlags.contains(f) && flag('profile.$f')) {
        set('profile.$f', false);
        changed = true;
      }
    }
    return changed;
  }

  /// [taxOptions] when they are for the draft kind.
  SetupTaxOptions? get taxOptionsOfKind =>
      taxOptions?.kind == kind ? taxOptions : null;

  /// The chosen system as the server offers it, `null` while not known or
  /// not offered to the kind.
  SetupTaxSystem? get taxSystemOption => taxOptionsOfKind?.system(taxSystem);

  /// Whether the wizard asks the state registration date: of a ФОП and of a
  /// legal entity on the single tax, whose «Податковий статус» the module of the
  /// single tax keeps.
  bool get asksRegistrationDate => isFop || paysSingleTax(this);

  /// The state registration date (`tax.registrationDate`, ISO): the first
  /// «Податковий статус» starts on it if it falls within the accounting (the
  /// server's `draft.modules.fop.registrationDate`). `null` if it is not given
  /// or not asked ([asksRegistrationDate]).
  String? get registrationDate {
    if (!asksRegistrationDate) return null;
    final v = str(registrationDatePath).trim();
    return v.isEmpty ? null : v;
  }

  /// The VAT status the chosen group 3 rate gives (п. 293.3 ПКУ; the server's
  /// rule, `SetupTaxRate.vatPayer`); while the options are unknown, taken from
  /// the rate code (`WITH_VAT`). `null` if there is no rate.
  bool? get rateVatPayer {
    final code = str('tax.singleTaxRate');
    final sys = taxSystemOption;
    if (sys != null) return sys.rates.isEmpty ? null : sys.rate(code)?.vatPayer;
    // Not known yet: the general system has no rate.
    if (code.isEmpty ||
        orgTaxSystem == OrgTaxSystem.general ||
        taxSystem.isEmpty) {
      return null;
    }
    return TaxStatusVatRate.parse(code) == TaxStatusVatRate.withVat;
  }

  /// Whether the chosen system offers the «Резидент Дія Сіті» flag, as the
  /// server says (`setup.taxOption.list` `systems[].diiaCity`; no client rule).
  /// Not offered while the options are unknown.
  bool get diiaCityAllowed => taxSystemOption?.diiaCity ?? false;

  /// A new draft: the initial values of the step fields, step by step, core
  /// first, then the module parts of the step (`SetupPart.defaults`).
  static JsonMap _defaults(SetupParts parts) {
    final out = <String, Object?>{'version': setupDraftVersion};
    for (final step in parts.steps) {
      _coreDefaults[step]?.forEach((k, v) => out[k] = deepCopyJson(v));
      for (final p in parts.at(step)) {
        if (p.defaults case final m?) _merge(out, m);
      }
    }
    return out;
  }

  static final _coreDefaults = <SetupStep, JsonMap>{
    SetupStep.kind: {'legalForm': 'llc'},
    SetupStep.requisites: {'requisites': <String, Object?>{}},
    SetupStep.tax: {
      'tax': {
        'taxSystem': OrgTaxSystem.general.wire,
        // The page fills in `profitTaxPeriod` from the server's typical value
        // of the option (`setup.profileDefault.get`; «рік» for now).
        'applyTaxDifferences': false,
        'singleTaxRate': TaxStatusVatRate.withoutVat.wire,
        'diiaCityResident': false,
        'diiaCityProfitRegime': ProfitRegime.general.wire,
      },
    },
    // The policy options come from the metadata (`meta.policyOptions`,
    // `setup: true`), and the step fills in their defaults. The profile flags
    // are the server's (`setup.profileDefault.get` `profile`): the page fills
    // them in for the draft's kind.
    SetupStep.policy: {'policy': <String, Object?>{}},
    SetupStep.chart: {'subaccounts': <Object?>[]},
    SetupStep.start: {
      'start': {'setLockDate': true},
    },
    SetupStep.balances: {'balances': <String, Object?>{}},
  };

  /// Puts [add] into [into]: a map into a map key by key, any other value
  /// in place.
  static void _merge(JsonMap into, JsonMap add) {
    for (final MapEntry(:key, :value) in add.entries) {
      if (into[key] case final Map<String, Object?> inner
          when value is Map<String, Object?>) {
        _merge(inner, value);
      } else {
        into[key] = deepCopyJson(value);
      }
    }
  }

  Object? get(String path) {
    Object? v = data;
    for (final p in path.split('.')) {
      if (v is! Map) return null;
      v = v[p];
    }
    return v;
  }

  String str(String path) => get(path)?.toString() ?? '';

  bool flag(String path) => get(path) == true;

  void set(String path, Object? value) {
    final parts = path.split('.');
    var m = data;
    for (final p in parts.take(parts.length - 1)) {
      final next = m[p];
      if (next is Map<String, Object?>) {
        m = next;
      } else {
        final created = <String, Object?>{};
        m[p] = created;
        m = created;
      }
    }
    if (value == null || (value is String && value.isEmpty)) {
      m.remove(parts.last);
    } else {
      m[parts.last] = value;
    }
  }

  List<JsonMap> rows(String path) => [
    for (final r in asJsonList(get(path)))
      if (r is Map<String, Object?>) r,
  ];

  /// Stores copies of [rows] (plain `Map<String, Object?>`, so any value
  /// can be written into them later).
  void setRows(String path, List<JsonMap> rows) =>
      set(path, [for (final r in rows) deepCopyMap(r)]);

  String get legalForm => str('legalForm');
  bool get isFop => legalForm == 'fop';

  OrgKind get kind => isFop ? OrgKind.fop : OrgKind.legal;

  /// Whether the organization is a VAT payer (the engine's
  /// `organization.vatPayer`), as the part that asks about it says
  /// ([SetupPart.vatPayer]); not a payer if there is no such part.
  bool get vatPayer => parts.vatPayer(this);

  /// The code of the chosen system as the draft keeps it: empty while none
  /// is chosen, a code of an older client until [migrate].
  String get taxSystem => str('tax.taxSystem');

  /// The chosen system; `null` if none, or a code the server does not offer.
  OrgTaxSystem? get orgTaxSystem => OrgTaxSystem.parse(taxSystem);

  /// The profile flags of the organization the draft will create, as the server
  /// reads them from its draft (`DraftProfile` of `setup.*`). While there is no
  /// organization yet, the metadata conditions over a profile
  /// (`FieldMeta.wordings`, `FieldMeta.applies`) are evaluated against these,
  /// so the wizard words its fields as the organization's card and documents
  /// will.
  Set<ProfileFlag> get profileFacts => {
    if (isFop) ProfileFlag.entrepreneur,
    ?switch (orgTaxSystem) {
      OrgTaxSystem.general => ProfileFlag.generalSystem,
      OrgTaxSystem.single1 => ProfileFlag.singleTax1,
      OrgTaxSystem.single2 => ProfileFlag.singleTax2,
      OrgTaxSystem.single3 => ProfileFlag.singleTax3,
      null => null,
    },
    if (vatPayer) ProfileFlag.vatPayer,
    if (diiaCityAllowed && flag('tax.diiaCityResident'))
      ProfileFlag.diiaCityResident,
    for (final f in OrgProfile.profileFlags)
      if (flag('profile.$f')) ?ProfileFlag.parse(f),
  };

  /// The `organization` catalog type from the metadata (`meta.catalogTypes`);
  /// `null` while unknown. Not part of the draft: its fields provide the labels
  /// and hints of the requisites, worded for the draft's kind ([orgField]).
  CatalogTypeMeta? organizationType;

  /// The `organization` card field [name], worded for the organization the
  /// draft will create (`FieldMeta.wordings` over [profileFacts]): «РНОКПП» for
  /// a ФОП, «Код ЄДРПОУ» for a legal entity. `null` while the metadata is
  /// unknown.
  FieldMeta? orgField(String name) => organizationType?.fields
      .where((f) => f.name == name)
      .firstOrNull
      ?.wordedFor(profileFacts);

  /// The label of the field [name] of the card `organization` for the
  /// draft ([orgField]); [unknown] while the metadata are not known.
  String orgLabel(String name, String unknown) =>
      orgField(name)?.label ?? unknown;

  /// The profit tax regime of a Дія Сіті resident (`tax.diiaCityProfitRegime`);
  /// `null` if not chosen.
  ProfitRegime? get diiaCityProfitRegime =>
      ProfitRegime.parse(str('tax.diiaCityProfitRegime'));

  /// The chosen statements (`policy.reportingFramework`); `null` if none.
  ReportingFramework? get reportingFramework =>
      ReportingFramework.parse(str('policy.reportingFramework'));

  /// First day of the month accounting starts in.
  Period? get startPeriod {
    final s = str('start.date');
    return s.length >= 7 ? Period.tryParse(s.substring(0, 7)) : null;
  }

  /// Balances are entered on the last day of the previous month.
  String? get balancesDate => startPeriod?.previous().toIso;

  /// Migrates a draft saved by an older client (version 1). The IBAN fields of
  /// «Реквізити» and of the parts («ПДВ», [SetupPart.oldBankAccounts]) become
  /// rows of the bank accounts table; an IBAN typed in a money row of the
  /// balances becomes a reference to its row of that table (one value is
  /// entered once); the free-text КВЕД becomes the main row of the kinds of
  /// activity; and the fields the parts no longer have are removed
  /// ([SetupPart.retiredFields]).
  void migrate() {
    _migrateBankAccounts();
    final kved = str('requisites.kved').trim();
    if (kved.isNotEmpty && rows('requisites.activities').isEmpty) {
      setRows('requisites.activities', [
        {'kved': kved, 'kved\$': kved, 'main': true},
      ]);
    }
    set('requisites.kved', null);
    // The rate of the 3rd group by the code of the server
    // (`setup.taxOption.list`), not by its percent: the percent is a norm on a
    // date.
    final rate = str('tax.singleTaxRate');
    if (rate == '5') set('tax.singleTaxRate', TaxStatusVatRate.withoutVat.wire);
    if (rate == '3') set('tax.singleTaxRate', TaxStatusVatRate.withVat.wire);
    // «Загальна система ФОП» of an older client.
    if (taxSystem == 'FOP_GENERAL') {
      set('tax.taxSystem', OrgTaxSystem.general.wire);
    }
    // An older draft kept the fields of the step «Облікова політика» at other
    // paths: their values move to the paths of the policy options
    // (`policy.<key>` of `meta.policyOptions`, [setupPolicyPath]).
    for (final (old, path) in const [
      ('policy.assetThreshold', 'policy.assets.assetThreshold'),
      ('policy.mnmaMethod', 'policy.assets.mnmaMethod'),
      ('policy.costAccounts', 'policy.costs.scheme'),
    ]) {
      if (get(old) case final v?) {
        if (get(path) == null) set(path, v);
        set(old, null);
      }
    }
    if (get('policy.revenueAccountGoods') != null) {
      set('policy.revenueAccountGoods', null);
    }
    _migrateAdvanceVat();
  }

  /// The IBAN fields and the IBAN typed in the money rows become rows of the
  /// bank accounts table; the fields the parts no longer have are removed.
  void _migrateBankAccounts() {
    final banks = rows('requisites.bankAccounts');
    var next = 0;
    for (final r in banks) {
      final n = int.tryParse('${r['uid'] ?? ''}'.replaceAll('b', '')) ?? 0;
      if (n > next) next = n;
    }
    String uid() => 'b${++next}';
    String norm(Object? v) =>
        (v?.toString() ?? '').replaceAll(RegExp(r'\s'), '').toUpperCase();
    JsonMap bankRow(String iban, {String? kind, String? currency}) {
      for (final r in banks) {
        if (bankIban(r) == iban &&
            bankCurrencyCode(r) == (currency ?? nationalCurrency)) {
          return r;
        }
      }
      final r = <String, Object?>{
        'uid': uid(),
        'iban': iban,
        'kind': kind ?? BankAccountKind.current.wire,
        if (currency != null) ...{'currency': currency, 'currency\$': currency},
      };
      banks.add(r);
      return r;
    }

    final iban = norm(get('requisites.iban'));
    if (iban.isNotEmpty) {
      bankRow(iban)['bankName'] ??= get('requisites.bankName');
    }
    for (final p in parts.all) {
      for (final a
          in p.oldBankAccounts?.call(this) ?? const <SetupBankAccount>[]) {
        final iban = norm(a.iban);
        if (iban.isNotEmpty) bankRow(iban, kind: a.kind);
      }
    }
    final cash = rows('balances.cash');
    var cashChanged = false;
    for (final r in cash) {
      // In a version 1 draft, `BANK_FX` is a bank account in a foreign
      // currency.
      final fx = r['kind'] == 'BANK_FX';
      if (!fx && CashBalanceKind.parse(r['kind']) != CashBalanceKind.bank) {
        continue;
      }
      if (fx) {
        r['kind'] = CashBalanceKind.bank.wire;
        cashChanged = true;
      }
      final typed = norm(r.remove('name'));
      if (typed.isEmpty || r['account'] != null) continue;
      final code = fx
          ? (r['currency']?.toString().trim().toUpperCase() ?? '')
          : '';
      r['account'] = bankRow(
        typed,
        currency: code.isEmpty ? null : code,
      )['uid'];
      cashChanged = true;
    }
    for (final r in banks) {
      r['uid'] ??= uid();
    }
    if (banks.isNotEmpty) setRows('requisites.bankAccounts', banks);
    if (cashChanged) setRows('balances.cash', cash);
    set('requisites.iban', null);
    set('requisites.bankName', null);
    for (final p in parts.all) {
      for (final f in p.retiredFields) {
        set(f, null);
      }
    }
  }

  void _migrateAdvanceVat() {
    // Version 3: the «ПДВ з авансу» / «ПК з авансу» field holds only what the
    // accountant typed; the server computes the rest and `setup.preview` shows
    // it. A version 2 draft kept in it the amount the client had computed,
    // marked `advanceVatManual` if typed over; earlier drafts had an amount in
    // «ПК з авансу (644)» typed by hand.
    final version = (data['version'] as num?)?.toInt() ?? 1;
    if (version < 3) {
      for (final table in ['balances.customers', 'balances.suppliers']) {
        final list = rows(table);
        for (final r in list) {
          final typed =
              r['advanceVatManual'] == true ||
              (table == 'balances.suppliers' &&
                  r['vatRegistered'] == true &&
                  !r.containsKey('advanceVatManual') &&
                  draftEntered(r['advanceVat']) != null);
          if (!typed) r.remove('advanceVat');
          r.remove('advanceVatManual');
        }
        if (list.isNotEmpty) setRows(table, list);
      }
      data['version'] = setupDraftVersion;
    }
  }

  /// Keeps the system and rate among those the server offers to the kind
  /// ([taxOptions]): a chosen system the kind may not have becomes the first
  /// one with rates (group 3) or else the first one; a system not chosen yet
  /// stays unchosen; a rate the system does not have becomes its first one.
  /// Returns whether anything changed. Part of [normalize]; run on its own when
  /// the options arrive, as nothing else in the draft changes then.
  bool fitTaxOptions() {
    final before = (taxSystem, str('tax.singleTaxRate'));
    final options = taxOptionsOfKind;
    if (options != null &&
        options.systems.isNotEmpty &&
        taxSystem.isNotEmpty &&
        options.system(taxSystem) == null) {
      final pick = options.systems
          .where((s) => s.rates.isNotEmpty)
          .followedBy(options.systems)
          .first;
      set('tax.taxSystem', pick.code);
    }
    final system = taxSystemOption;
    if (system != null &&
        system.rates.isNotEmpty &&
        system.rate(str('tax.singleTaxRate')) == null) {
      set('tax.singleTaxRate', system.rates.first.code);
    }
    return (taxSystem, str('tax.singleTaxRate')) != before;
  }

  /// Keeps dependent answers consistent after a change: first the system and
  /// rate the server offers ([fitTaxOptions]); then the parts keep theirs
  /// ([SetupPart.normalize]: the VAT status follows from the single tax group
  /// and rate); then the profile flags, keeping those the server says switch
  /// something on ([fitProfileFlags]).
  void normalize() {
    fitTaxOptions();
    for (final p in parts.all) {
      p.normalize?.call(this);
    }
    final kopfg = legalForms.where((f) => f.$1 == legalForm).firstOrNull?.$3;
    if (kopfg != null && str('requisites.kopfg').isEmpty) {
      set('requisites.kopfg', kopfg);
    }
    // A main КВЕД in section C «Переробна промисловість» (divisions 10–33, КВЕД
    // ДК 009:2010) turns «Є виробництво» on once, for any kind of person; the
    // accountant may switch it off (31.09 «Виробництво інших меблів»;
    // fop3_production: 10.71).
    final kved = mainActivityCode(this);
    if (kved != _productionKved) {
      _productionKved = kved;
      if (isManufacturingKved(kved) && asksFlag('hasProduction')) {
        set('profile.hasProduction', true);
      }
    }
    // A bank account or debt in a foreign currency turns «Є операції в
    // іноземній валюті» on once; the accountant may switch it off (a USD
    // account on «Реквізити» must not leave the profile off).
    final foreign = usesForeignCurrency(this);
    if (foreign != _foreignSeen) {
      _foreignSeen = foreign;
      if (foreign) set('profile.hasForeignCurrency', true);
    }
    if (isFop) set('requisites.kopfg', null);
    fitProfileFlags();
  }

  /// Wire form for `setup.draft.set` and `org.create`.
  JsonMap toJson() => {
    ...deepCopyMap(data),
    'version': setupDraftVersion,
    'kind': kind.wire,
  };
}
