part of 'setup_wizard_page.dart';

/// What the wizard asks the server while the draft is being filled.
extension _WizardServer on _SetupWizardPageState {
  /// Asks the server, once for the draft's current profile, for the typical
  /// values of a new organization ([SetupDraft.defaults],
  /// `setup.profileDefault.get`). The answers that the draft lacks take them:
  /// the profile flags after a new kind cleared them ([_profileOfNewKind]) and
  /// the period of the profit tax. The flags that switch nothing on for the
  /// profile are switched off. The policy options take theirs on the step
  /// «Облікова політика».
  void _askDefaults() {
    final params = setupDefaultsParams(d);
    final asked = '${identityHashCode(d)}:${jsonEncode(params)}';
    if (_defaultsAsked == asked) return;
    _defaultsAsked = asked;
    final draft = d;
    unawaited(() async {
      final SetupDefaults defaults;
      try {
        defaults = await _api.setupDefaults(params);
      } on RpcException {
        // If they are unknown, `org.create` takes the same typical values
        // itself.
        return;
      }
      if (!mounted || !identical(draft, _draft)) return;
      d.defaults = defaults;
      var changed = false;
      if (_profileOfNewKind && defaults.request.contains('"${d.kind.wire}"')) {
        _profileOfNewKind = false;
        for (final MapEntry(:key, :value) in defaults.profile.entries) {
          if (d.get('profile.$key') == null) {
            d.set('profile.$key', value);
            changed = true;
          }
        }
      }
      if (defaults.policyValue('closing.profitTaxPeriod') case final String v
          when d.str('tax.profitTaxPeriod').isEmpty) {
        d.set('tax.profitTaxPeriod', v);
        changed = true;
      }
      // A flag that switches nothing on for the profile is not asked and must
      // not stay «так» ([SetupDraft.fitProfileFlags]).
      if (d.fitProfileFlags()) changed = true;
      if (changed) {
        _changed(null, false);
      } else {
        _rebuild(() {});
      }
    }());
  }

  /// Asks the server once for the accounts of the «Капітал і інше» and
  /// «Податки» tables of «Залишки» (`setup.balanceTables.get`,
  /// [SetupDraft.balanceTables]): the client names no account.
  void _askBalanceTables() {
    d.balanceTables ??= _balanceTables;
    if (_balanceTablesAsked) return;
    _balanceTablesAsked = true;
    unawaited(() async {
      final SetupBalanceTables tables;
      try {
        tables = await _api.balanceTables();
      } on RpcException {
        // If they are unknown, the request asks for them again
        // ([SetupApi.create]).
        return;
      }
      if (!mounted) return;
      _balanceTables = tables;
      _rebuild(() => d.balanceTables = tables);
    }());
  }

  /// Asks the server, once per kind, accounting start and state registration
  /// date of the draft, for the tax systems and rates ([SetupDraft.taxOptions],
  /// `setup.taxOption.list`); the draft then keeps a system and a rate that the
  /// server offers ([SetupDraft.normalize]).
  void _askTaxOptions() {
    final kind = d.kind;
    final date = d.str('start.date');
    final registration = d.registrationDate;
    final asked = '${identityHashCode(d)}:$kind:$date:$registration';
    if (_taxOptionsAsked == asked) return;
    _taxOptionsAsked = asked;
    final draft = d;
    unawaited(() async {
      final SetupTaxOptions options;
      try {
        options = await _api.taxOptions(
          kind,
          date.isEmpty ? null : date,
          registrationDate: registration,
        );
      } on RpcException {
        // If they are unknown, `org.create` checks the profile by the same
        // rules.
        return;
      }
      if (!mounted ||
          !identical(draft, _draft) ||
          d.kind != kind ||
          d.registrationDate != registration) {
        return;
      }
      d.taxOptions = options;
      // Only the tax answers follow the options: the rest of the draft is the
      // accountant's ([SetupDraft.fitTaxOptions]).
      if (d.fitTaxOptions()) {
        // The VAT status follows the system and the rate (the parts).
        for (final p in d.parts.all) {
          p.normalize?.call(d);
        }
        _changed(null, false);
      } else {
        _rebuild(() {});
      }
    }());
  }

  /// The steps that show `setup.preview`: «Залишки» and «Підсумок».
  bool get _showsPreview =>
      _step == SetupStep.balances || _step == SetupStep.summary;

  /// Asks `setup.preview` for the current draft, [SetupWizardPage.previewDelay]
  /// after the last edit (at once with [now]); does nothing if the step shows
  /// no preview or the response is already for this draft.
  void _askPreview({bool now = false}) {
    if (_draft == null || !_showsPreview) return;
    if (_previewFresh) return;
    _previewTimer?.cancel();
    _previewTimer = Timer(
      now ? Duration.zero : SetupWizardPage.previewDelay,
      () => unawaited(_runPreview()),
    );
  }

  /// The draft as the preview sees it: what `org.create` would take (the step
  /// the wizard is on is not part of it).
  String _draftKey() => jsonEncode(d.toJson()..remove('step'));

  /// Whether the preview response is for the current draft, so its numbers may
  /// be shown. Otherwise the step says «рахується…» and never shows the numbers
  /// of an older draft as current.
  bool get _previewFresh => _previewOf != null && _previewOf == _draftKey();

  /// Runs `setup.preview` on the current draft now. The response (the
  /// rejection, the failure) is kept if it is the last call made or it is for
  /// the current draft; `null` if rejected or failed.
  Future<SetupResult?> _runPreview() async {
    _previewTimer?.cancel();
    final of = _draftKey();
    final seq = ++_previewSeq;
    SetupResult? result;
    RpcException? refusal;
    String? failure;
    try {
      final policyOptions = await ref.read(policyOptionsProvider.future);
      result = await _api
          .preview(d, policyOptions: policyOptions)
          .timeout(SetupWizardPage.previewTimeout);
    } on RpcException catch (e) {
      if (e.isValidation) {
        refusal = e;
      } else {
        failure = 'Сервер не порахував перегляд: ${e.message}';
      }
    } on TimeoutException {
      failure =
          'Сервер не відповів за '
          '${SetupWizardPage.previewTimeout.inSeconds} с — перегляд не '
          'пораховано';
    }
    if (!mounted) return result;
    if (seq == _previewSeq || of == _draftKey()) {
      _rebuild(() {
        if (result != null) {
          _balanceRule = (kind: d.kind, closedTo: result.balanceClosedTo);
        }
        _preview = result;
        _previewRefusal = refusal;
        _previewFailure = failure;
        _previewOf = of;
      });
    }
    return result;
  }

  /// The server's rejection under the step, without the lines the step already
  /// shows: «Залишки» (the band of 00) and «Підсумок» list the rejection of
  /// `setup.preview` themselves, so «Далі» rejected by the same preview would
  /// show each line twice.
  List<String> get _serverErrorsToShow {
    final shown = switch (_step) {
      SetupStep.balances ||
      SetupStep.summary => {for (final l in _previewErrorLines) l.text},
      _ => const <String>{},
    };
    return [
      for (final e in _serverErrors)
        if (!shown.contains(e)) e,
    ];
  }

  /// The lines of the rejection or failure of the preview of the draft as it is
  /// now, with the step and the row each field error belongs to
  /// ([setupErrorEntries]).
  List<SetupErrorLine> get _previewErrorLines {
    if (!_previewFresh) return const [];
    return [
      if (_previewFailure case final failure?) (text: failure, path: null),
      if (_previewRefusal case final e?)
        ...setupErrorEntries(e.message, [
          for (final m in ValidationErrors.of(e).all)
            (field: m.fieldPath, message: m.message),
        ], d),
    ];
  }

  /// The preview response for the current draft; `null` while it is being
  /// computed, or if it was rejected or failed.
  SetupResult? get _freshPreview => _previewFresh ? _preview : null;

  /// Looks up the codes of the kinds of activity chosen in the table: a choice
  /// in a reference field gives the id and name («Виробництво інших меблів»),
  /// not the class code by which the «Є виробництво» profile is decided (a main
  /// КВЕД of section C, [SetupDraft.normalize]); without the code, 31.09 would
  /// not turn it on. The code is asked of the classifier, and the row shows
  /// «31.09 Виробництво інших меблів», as the server presents a `kved` item
  /// («{code} {name}»).
  Future<void> _resolveActivityCodes() async {
    final ids = <String>{
      for (final r in activityRows(d))
        if (!isKvedClassCode(activityCode(r)) &&
            (r['kved']?.toString().trim() ?? '').isNotEmpty)
          r['kved'].toString().trim(),
    };
    if (ids.isEmpty) return;
    final api = ref.read(apiProvider);
    final shown = <String, String>{};
    for (final id in ids) {
      try {
        final item = await api.catalogGet('kved', id);
        if (isKvedClassCode(item.code)) {
          shown[id] = '${item.code} ${item.name}'.trim();
        }
      } on Object {
        // The profile stays as the accountant sets it on the step «Облікова
        // політика».
      }
    }
    if (!mounted || shown.isEmpty) return;
    final rows = [
      for (final r in activityRows(d))
        {...r, 'kved\$': ?shown[r['kved']?.toString().trim()] ?? r['kved\$']},
    ];
    d.setRows('requisites.$activitiesTable', rows);
    _changed();
  }

  /// Fills in the bank of each «Банківські рахунки» row with an IBAN and no
  /// bank typed: the name that the bank account card takes on save, by the МФО
  /// of the IBAN, shown in the table at once.
  Future<void> _resolveBankNames() async {
    final ibans = <String>{
      for (final r in bankRows(d))
        if ((r['bankName']?.toString().trim() ?? '').isEmpty) ?_ibanOf(r),
    }.difference(_askedIbans);
    if (ibans.isEmpty) return;
    _askedIbans.addAll(ibans);
    final banks = <String, String>{};
    for (final iban in ibans) {
      if (await _api.bankOfIban(iban) case final bank?) banks[iban] = bank;
    }
    if (!mounted || banks.isEmpty) return;
    d.setRows('requisites.$bankAccountsTable', [
      for (final r in bankRows(d))
        if ((r['bankName']?.toString().trim() ?? '').isEmpty &&
            banks[_ibanOf(r)] != null)
          {...r, 'bankName': banks[_ibanOf(r)]}
        else
          r,
    ]);
    _changed();
  }
}

String? _ibanOf(JsonMap row) {
  final iban = row['iban']?.toString().replaceAll(RegExp(r'\s'), '') ?? '';
  return iban.length == 29 ? iban.toUpperCase() : null;
}
