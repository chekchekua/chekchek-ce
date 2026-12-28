part of 'setup_wizard_page.dart';

/// The drafts whose «Капітал і інше» has already offered the row of 471: a row
/// the user deleted is not offered again while the wizard is open.
final _optionRowsOffered = Expando<Set<String>>('option rows offered');

/// Step «Залишки».
extension _BalancesStep on _SetupWizardPageState {
  /// The tabs of the draft: the core ones it asks and the ones of the module
  /// parts it asks ([SetupBalanceTab.shown]), in their order.
  List<BalanceTab> get _balanceTabs => byOrder([
    for (final t in [
      BalanceTab.cash,
      BalanceTab.customers,
      BalanceTab.suppliers,
      if (d.flag('profile.hasInventory')) BalanceTab.stock,
      BalanceTab.taxes,
      if (!d.isFop) BalanceTab.equity,
      if (asksPreStart(d)) BalanceTab.preStart,
      // Shown by the flag, for any kind of person (a ФОП keeps «ОЗ і НМА» too).
      if (d.flag('profile.hasFixedAssets')) BalanceTab.assets,
    ])
      (t.order, t),
    for (final t in d.parts.tabs)
      if (t.shown(d)) (t.tab.order, t.tab),
  ]);

  /// The check of the 00 balance is shown unless the server's preview for the
  /// kind of the draft says the rule of the profile closes the difference
  /// ([SetupResult.balanceClosedTo]: a ФОП keeps no balance sheet, so the
  /// difference goes to 401). Before the first response, and while the first
  /// one is a rejection, the check stays with its «рахується…» / «не
  /// пораховано».
  bool get _balanceControlShown => switch (_balanceRule) {
    (:final kind, :final closedTo) when kind == d.kind => closedTo == null,
    _ => true,
  };

  /// A row on «Капітал і інше» for each account of a switched-on policy option
  /// (471 of the vacation reserve), unless the tab has one: a switched-on
  /// option needs its opening balance.
  void _offerOptionRows(List<SetupOpeningAccount> offered) {
    const path = 'balances.equity';
    final rows = d.rows(path);
    var added = false;
    for (final a in offered) {
      if (a.policyOption == null) continue;
      final seen = _optionRowsOffered[d.data] ??= <String>{};
      if (!seen.add(a.account)) continue;
      if (rows.any((r) => r['account'] == a.account)) continue;
      rows.add({'uid': '${++_uid}', 'account': a.account, 'side': a.side.wire});
      added = true;
    }
    if (added) d.setRows(path, rows);
  }

  Widget _balanceTab(BalanceTab tab) {
    if (d.parts.tab(tab) case final part?) return part.build(_partContext);
    return switch (tab) {
      BalanceTab.cash => _moneyTab(),
      BalanceTab.customers => _customersTab(),
      BalanceTab.suppliers => _suppliersTab(),
      BalanceTab.stock => _stockTab(),
      BalanceTab.taxes => _taxesTab(),
      BalanceTab.equity => _equityTab(),
      BalanceTab.preStart => _preStartTab(),
      BalanceTab.assets => _assetsTab(),
      // A part tab that no part provides: nothing is shown.
      _ => const SizedBox.shrink(),
    };
  }

  /// «ПДВ» of a customer or supplier row: the VAT of its supplies. The server
  /// takes from it the VAT of the debt and of the advance that was not entered,
  /// and creates the contract by it: «З ПДВ» is 20/120, «Звільнено від ПДВ» and
  /// «Без ПДВ» are 0.
  Widget _vatRegimeChoice(JsonMap r) => _rowChoice(r, 'vatRegime', 'ПДВ', [
    for (final v in SetupVatRegime.values) (v.wire, v.label),
  ], 190);

  /// «Вид» of a new item of a row of «Запаси»: the field `kind` of the
  /// catalog `item` as the server's model describes it.
  List<Widget> _itemKindCell(String path, JsonMap r) {
    final meta =
        (ref.watch(catalogTypesProvider).value ?? const <CatalogTypeMeta>[])
            .where((t) => t.code == 'item')
            .firstOrNull
            ?.fields
            .where((f) => f.name == 'kind')
            .firstOrNull;
    return [if (meta != null) _rowField(path, r, meta, 220)];
  }

  /// The value `setup.preview` computed for the blank [field] of row [r] in tab
  /// [table] (`derived`): the row's place in the request is its place in the
  /// table.
  SetupDerived? _derived(String table, JsonMap r, String field) {
    final i = d.rows('balances.$table').indexWhere((x) => x['uid'] == r['uid']);
    return i < 0
        ? null
        : _freshPreview?.derivedAt('draft.balances.$table[$i].$field');
  }

  /// The hint of a blank field: the value the server computed for it.
  String? _derivedHint(String table, JsonMap r, String field) =>
      switch (_derived(table, r, field)) {
        null => null,
        final v => '${Fmt.amount(v.value)} — ${v.note}',
      };

  /// Under a row with an amount in currency [currency] and no hryvnias: the
  /// hryvnias the server computed at the NBU rate of the balances date
  /// (`setup.preview` `derived`); without the rate, the server's rejection
  /// under the row and «Встановити курс НБУ…» right there.
  Widget? _rateNote(
    String table,
    String field,
    JsonMap r,
    int index,
    String? currency,
  ) {
    final date = d.balancesDate;
    if (currency == null || date == null) return null;
    final path = 'draft.balances.$table[$index].$field';
    if (_freshPreview?.derivedAt(path) case final v?) {
      return Text(
        key: Key('setup-$table-rate-$index'),
        'Сума в гривні ${v.note}: ${Fmt.amount(v.value)} грн',
        style: Theme.of(context).textTheme.bodySmall,
      );
    }
    final refusal = switch (_previewFresh ? _previewRefusal : null) {
      null => null,
      final e => ValidationErrors.of(
        e,
      ).all.where((m) => m.fieldPath == path).firstOrNull,
    };
    if (refusal == null) return null;
    // The amount comes first: without it there is nothing to convert, whatever
    // the rate is.
    if (draftEntered(r['amountCur']) == null) {
      return NoticeBanner(
        key: Key('setup-$table-no-amount-$index'),
        tone: StatusTone.warning,
        dense: true,
        text:
            '${refusal.message}. Вкажіть суму у валюті $currency: гривню '
            'програма порахує за курсом НБУ на ${Fmt.date(date)}.',
      );
    }
    return NoticeBanner(
      key: Key('setup-$table-no-rate-$index'),
      tone: StatusTone.warning,
      dense: true,
      text:
          '${refusal.message}: суму в гривні не пораховано. Вкажіть суму в '
          'гривні або встановіть курс НБУ $currency на ${Fmt.date(date)}.',
      actions: [
        TextButton(
          key: Key('setup-$table-set-rate-$index'),
          onPressed: () => unawaited(_setNbuRate(currency, date)),
          child: const Text('Встановити курс НБУ…'),
        ),
      ],
    );
  }

  /// «Встановити курс НБУ…»: saves the rate of [currency] on [date] to the
  /// register of rates (`rates.set`, the same as Налаштування → Курси валют),
  /// then the server computes the row at it (`setup.preview`).
  Future<void> _setNbuRate(String currency, String date) async {
    final api = _api;
    final saved = await showFormDialog<String>(
      context,
      id: 'setup-nbu-rate',
      title: 'Курс НБУ $currency на ${Fmt.date(date)}',
      fields: [
        FieldMeta(
          name: 'rate',
          label: 'Курс, грн за 1 $currency',
          kind: FieldKind.rate,
          required: true,
          hint:
              'Офіційний курс НБУ на дату залишків (НП(С)БО 21 п. 5); '
              'запишеться в «Курси валют»',
        ),
      ],
      save: (v) async {
        final rate = '${v['rate'] ?? ''}'.trim();
        await api.setNbuRate(currency, date, rate);
        return rate;
      },
    );
    if (saved == null || !mounted) return;
    _previewOf = null;
    _askPreview(now: true);
  }

  /// «Вид» of a customer or supplier: the field `kind` of the `counterparty`
  /// catalog as the server's model describes it, not required here. If left
  /// blank, the server picks the kind of the card it creates by the code and
  /// the side (a buyer with a РНОКПП is an individual, a supplier with one a
  /// ФОП, a party from another country a nonresident); if chosen, the card has
  /// that kind.
  List<Widget> _partyKindCell(String path, JsonMap r) {
    final meta =
        (ref.watch(catalogTypesProvider).value ?? const <CatalogTypeMeta>[])
            .where((t) => t.code == 'counterparty')
            .firstOrNull
            ?.fields
            .where((f) => f.name == 'kind')
            .firstOrNull;
    return [if (meta != null) _rowField(path, r, meta, 190)];
  }

  /// «ІПН платника ПДВ» and «Платник ПДВ» of a customer or supplier: the fields
  /// of the `counterparty` catalog as the server's model describes them (label,
  /// kind, checks); the card the server creates takes them. Asked of a VAT
  /// payer: the party's status decides the VAT in its debt and in the documents
  /// after the start.
  List<Widget> _partyVatCells(String path, JsonMap r) {
    if (!d.vatPayer) return const [];
    final fields =
        (ref.watch(catalogTypesProvider).value ?? const <CatalogTypeMeta>[])
            .where((t) => t.code == 'counterparty')
            .firstOrNull
            ?.fields ??
        const <FieldMeta>[];
    return [
      for (final (name, width) in const [('ipn', 150.0), ('vatPayer', 160.0)])
        if (fields.where((f) => f.name == name).firstOrNull case final meta?)
          _rowField(path, r, meta, width),
    ];
  }

  Widget _balancesStep() {
    final tabs = _balanceTabs;
    final theme = Theme.of(context);
    return AppTabController(
      length: tabs.length,
      child: Builder(
        builder: (context) {
          // Ins on the step adds a row to this tab (`_onPanelKey`).
          _balanceTabsController = AppTabController.of(context);
          // «Додати рядок» of each tab is the target of Ins (`addRow`)
          return ActionTarget(
            ids: const {'addRow'},
            child: LayoutBuilder(
              builder: (context, box) {
                // A phone, or a window too low for the tables (the tables at
                // their least height, the tabs, the date line and the balance
                // of 00 do not fit): the step scrolls as one, with the tables
                // at their least height and a strip of the step left in sight
                // to scroll it by.
                if (FormBody.flowsIn(context) ||
                    box.maxHeight <
                        _SetupWizardPageState._tablesMinHeight +
                            DsSize.tab +
                            2 * DsSize.control) {
                  return SingleChildScrollView(
                    key: const Key('setup-balances-scroll'),
                    child: _balancesColumn(
                      tabs,
                      theme,
                      tablesHeight: math.min(
                        _SetupWizardPageState._tablesMinHeight,
                        math.max(0.0, box.maxHeight - FormBody.flowGrip),
                      ),
                    ),
                  );
                }
                return _balancesColumn(tabs, theme);
              },
            ),
          );
        },
      ),
    );
  }

  /// [tablesHeight] is the height of the tables in the single scroll of a low
  /// window; `null` means they take the rest of the step.
  Widget _balancesColumn(
    List<BalanceTab> tabs,
    ThemeData theme, {
    double? tablesHeight,
  }) {
    final view = AppTabView(children: [for (final t in tabs) _balanceTab(t)]);
    // The check of 00 is the balance of the documents the server would post
    // (`setup.preview`): the debit and the credit balances of the accounts, the
    // same two figures the server compares in «Активів уведено на … більше…».
    final preview = _freshPreview;
    final b = preview?.balance;
    final rowChecks = balanceRowChecks(d);
    // The server's rejection; the errors of the client's checks are those of
    // the step («Далі»).
    final errors = _previewErrorLines;
    final balanceLines = preview == null
        ? const <String>[]
        : _balanceWarnings(preview);
    final balanced = b == null || b.balanced;
    final state = errors.isNotEmpty
        ? (_previewFailure != null
              ? 'не пораховано'
              : 'не пораховано: виправте рядки, названі нижче')
        : preview == null
        ? 'рахується…'
        : balanced
        ? 'збалансовано'
        : balanceLines.firstOrNull ?? 'не збалансовано';
    // The figures of the current draft only: «—» while the server is computing
    // it, or if it rejected it or failed.
    String figure(String? amount) =>
        preview == null ? '—' : Fmt.amount(amount ?? '0');
    final warnings = [
      if (preview != null)
        for (final w in preview.warnings)
          if (w.field.startsWith('draft.balances') &&
              w.message != balanceLines.firstOrNull)
            w.line,
      ...rowChecks.warnings,
    ];
    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      mainAxisSize: tablesHeight == null ? MainAxisSize.max : MainAxisSize.min,
      children: [
        Text(
          'Залишки на ${Fmt.date(d.balancesDate)} (документ «Введення '
          'залишків», допоміжний рахунок 00).',
        ),
        // The lines of the part tabs (where the balances from BAS / 1С go).
        for (final t in d.parts.tabs)
          if (t.header case final header? when tabs.contains(t.tab))
            header(_partContext),
        AppTabBar(
          tabs: [
            for (final t in tabs)
              AppTab(t.label, key: Key('setup-balances-${t.name}')),
          ],
        ),
        if (tablesHeight == null)
          Expanded(child: view)
        else
          SizedBox(height: tablesHeight, child: view),
        const Divider(),
        // The check of the opening balances: `status:setup-balance` with its
        // three figures, each read by its own address.
        if (_balanceControlShown)
          figureGroup(
            'setup-balance',
            DefaultTextStyle.merge(
              key: const Key('setup-balance-control'),
              style: TextStyle(
                color: preview == null && errors.isEmpty
                    ? theme.colorScheme.onSurfaceVariant
                    : balanced && errors.isEmpty
                    ? theme.colorScheme.primary
                    : theme.colorScheme.error,
                fontWeight: DsFontWeight.strong,
              ),
              child: Wrap(
                children: [
                  withSemanticsId(
                    'status:setup-balance.debit',
                    Text('Дебет: ${figure(b?.dr)}'),
                  ),
                  const Text(' · '),
                  withSemanticsId(
                    'status:setup-balance.credit',
                    Text('Кредит: ${figure(b?.cr)}'),
                  ),
                  const Text(' · '),
                  withSemanticsId('status:setup-balance.state', Text(state)),
                ],
              ),
            ),
          ),
        if (errors.isNotEmpty)
          withSemanticsId(
            'status:setup-balance-errors',
            Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                ..._previewErrorTexts(errors),
                if (_previewFailure != null)
                  Align(
                    alignment: Alignment.centerLeft,
                    child: TextButton(
                      key: const Key('setup-preview-retry'),
                      onPressed: () => unawaited(_runPreview()),
                      child: const Text('Перерахувати'),
                    ),
                  ),
              ],
            ),
          ),
        if (warnings.isNotEmpty)
          withSemanticsId(
            'status:setup-balance-warnings',
            Column(
              crossAxisAlignment: CrossAxisAlignment.stretch,
              children: [
                for (final w in warnings)
                  Text(
                    '⚠ $w',
                    style: TextStyle(color: theme.colorScheme.tertiary),
                  ),
              ],
            ),
          ),
      ],
    );
  }
}
