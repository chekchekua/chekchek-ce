part of 'setup_wizard_page.dart';

/// The tabs of «Залишки» of the core: the rows of each and what it says.
extension _BalancesTabs on _SetupWizardPageState {
  /// The money: the cash desk and the bank accounts.
  Widget _moneyTab() => _rowsEditor(
    BalanceTab.cash,
    (r) {
      final isBank = CashBalanceKind.parse(r['kind']) == CashBalanceKind.bank;
      final bank = isBank ? bankRowOf(d, r['account']) : null;
      return [
        _rowChoice(
          r,
          'kind',
          'Вид',
          [
            (CashBalanceKind.cash.wire, 'Каса (301)'),
            (CashBalanceKind.bank.wire, 'Банківський рахунок (311 / 312)'),
          ],
          260,
          after: (v) {
            // The only bank account is the one meant.
            final banks = bankRows(d);
            if (CashBalanceKind.parse(v) == CashBalanceKind.bank &&
                r['account'] == null &&
                banks.length == 1) {
              r['account'] = banks.first['uid'];
            }
          },
        ),
        if (isBank) _bankChoice(r),
        if (bank != null && bankForeign(bank))
          _rowText(
            'balances.cash',
            r,
            'amountCur',
            'Сума у валюті ${bankCurrencyCode(bank)}',
            170,
            amount: true,
          ),
        _rowText('balances.cash', r, 'amount', 'Сума, грн', 150, amount: true),
      ];
    },
    () => {'kind': CashBalanceKind.cash.wire},
    // Without a limit, every closing would warn «ліміт каси не
    // встановлено» for each day of the month.
    header: [
      if (!d.isFop) ...[
        _fields([
          _amountText(cashDeskLimitPath, 'Ліміт каси, грн', width: 220),
        ]),
        _note(
          'Ліміт залишку готівки в касі встановлює підприємство '
          'розпорядчим документом (п. 14–15 розд. II Положення НБУ '
          '№ 148). Він потрапить у картку «Основна каса»; змінити — '
          'Банк і каса → Каси.',
        ),
        const SizedBox(height: 8),
      ],
    ],
    note:
        'Залишок на банківському рахунку вибирається з таблиці «Банківські '
        'рахунки» кроку «Реквізити»: IBAN вводиться один раз. Валютний '
        'рахунок — 312, сума в гривні — за курсом НБУ на дату залишків, '
        'якщо її не вказано.',
    below: (r, i) => _rateNote('cash', 'amount', r, i, cashRowCurrency(d, r)),
  );

  /// Where the number and the date of a contract go: the rows of the debts have
  /// no field for them, the wizard creates the contract itself.
  static const _contractNote =
      'Договір з контрагентом програма створить сама: «Основний договір з '
      'покупцем» або «…з постачальником». Номер, дату і строк оплати впишіть '
      'в його картку після створення (довідник «Договори»).';

  Widget _customersTab() => _rowsEditor(
    BalanceTab.customers,
    (r) => [
      _rowText('balances.customers', r, 'counterparty', 'Покупець', 240),
      _rowText('balances.customers', r, 'edrpou', 'ЄДРПОУ / РНОКПП', 150),
      ..._partyKindCell('balances.customers', r),
      ..._partyVatCells('balances.customers', r),
      ..._currencyCells('balances.customers', r),
      _rowText(
        'balances.customers',
        r,
        'debt',
        d.vatPayer
            ? 'Заборгованість покупця (з ПДВ)'
            : 'Заборгованість покупця',
        d.vatPayer ? 250 : 190,
        amount: true,
      ),
      _rowText(
        'balances.customers',
        r,
        'advance',
        'Аванс отриманий',
        150,
        amount: true,
      ),
      if (d.vatPayer) ...[
        _vatRegimeChoice(r),
        // A typed amount, 0 too, is sent as typed; an empty one is the
        // server's (shown in the hint, `setup.preview`).
        _rowText(
          'balances.customers',
          r,
          'advanceVat',
          'ПДВ з авансу (643)',
          150,
          amount: true,
          hint: _derivedHint('customers', r, 'advanceVat'),
        ),
      ],
    ],
    () => {},
    note: _contractNote,
    below: (r, i) =>
        _rateNote('customers', 'debt', r, i, settlementCurrency(r)),
  );

  Widget _suppliersTab() => _rowsEditor(
    BalanceTab.suppliers,
    (r) => [
      _rowText('balances.suppliers', r, 'counterparty', 'Постачальник', 240),
      _rowText('balances.suppliers', r, 'edrpou', 'ЄДРПОУ / РНОКПП', 150),
      ..._partyKindCell('balances.suppliers', r),
      ..._partyVatCells('balances.suppliers', r),
      ..._currencyCells('balances.suppliers', r),
      _rowText(
        'balances.suppliers',
        r,
        'debt',
        'Заборгованість постачальнику',
        230,
        amount: true,
      ),
      _rowText(
        'balances.suppliers',
        r,
        'advance',
        'Аванс виданий',
        150,
        amount: true,
      ),
      if (d.vatPayer) ...[
        _vatRegimeChoice(r),
        // The mark records that «the tax invoice of the advance is
        // registered» (ПКУ п. 198.6); the server computes the credit from
        // it and posts Дт 00 Кт 644, and the hint of the field below
        // shows that amount (`setup.preview`).
        _rowCheck(
          r,
          'vatRegistered',
          'Вхідну ПН зареєстровано',
          after: (on) {
            // No invoice, no credit: an amount left here would be a
            // contradiction that the server rejects.
            if (!on) r.remove('advanceVat');
          },
        ),
        if (r['vatRegistered'] == true)
          _rowText(
            'balances.suppliers',
            r,
            'advanceVat',
            'ПК з авансу (644)',
            150,
            amount: true,
            hint: _derivedHint('suppliers', r, 'advanceVat'),
          )
        else
          _gap('advanceVat', 150),
      ],
    ],
    () => {},
    note: _contractNote,
    below: (r, i) =>
        _rateNote('suppliers', 'debt', r, i, settlementCurrency(r)),
  );

  Widget _stockTab() => _rowsEditor(
    BalanceTab.stock,
    (r) => [
      _rowText('balances.stock', r, 'item', 'Номенклатура', 240),
      // The kind of the item as the server's card describes it: by the
      // server's rule the row's account is the account of that kind
      // (materials 201, products 26, goods 281…), not a choice in the
      // wizard.
      ..._itemKindCell('balances.stock', r),
      _rowText(
        'balances.stock',
        r,
        'warehouse',
        'Склад',
        200,
        hint: 'Порожньо — основний склад',
      ),
      // From the catalog, where a new unit is created too (metres, pairs).
      _rowCode('balances.stock', r, 'unit', 'Од.', 130, 'unit'),
      _rowText('balances.stock', r, 'qty', 'Кількість', 120, amount: true),
      _rowText('balances.stock', r, 'amount', 'Сума, грн', 150, amount: true),
    ],
    () => {'unit': defaultStockUnit},
    note:
        'Рахунок рядка — за видом номенклатури: сировина й матеріали — '
        '201, готова продукція — 26, МШП — 22, товари — 281. Склад, '
        'якого ще немає, буде створено за назвою.',
  );

  Widget _taxesTab() =>
      LayoutBuilder(builder: (_, box) => _taxRows(box.maxWidth));

  /// The rows of the taxes in the width [room].
  Widget _taxRows(double room) {
    const side = 256.0;
    const amount = 130.0;
    final taxes = wizardTaxOptions(d);
    final tables = d.balanceTables;
    return _rowsEditor(
      BalanceTab.taxes,
      (r) => [
        _rowChoice(
          r,
          'tax',
          'Податок',
          [
            for (final t in taxes)
              (
                t.code,
                switch (tables?.taxAccount(t.code)) {
                  final account? => '${t.name} ($account)',
                  null => t.name,
                },
              ),
            // The longest name («Військовий збір юридичної особи — платника
            // єдиного податку групи 3») is seen whole: on one line or on two.
          ],
          _nameWidth(room, 542, const [side, amount]),
          lines: 2,
        ),
        _rowChoice(r, 'side', 'Стан', [
          (DraftTaxSide.debt.wire, 'Заборгованість перед бюджетом'),
          (DraftTaxSide.overpaid.wire, 'Переплата'),
        ], side),
        _rowText('balances.taxes', r, 'amount', 'Сума', amount, amount: true),
      ],
      () => {'tax': taxes.first.code, 'side': DraftTaxSide.debt.wire},
      note:
          'Сальдо 641, 642, 651 ведеться за видами податків (аналітика '
          '«Податок»): сплата податку після початку обліку закриє саме '
          'цей залишок.',
    );
  }

  /// The accounts of class 4.
  Widget _equityTab() {
    final tables = d.balanceTables;
    final offered = tables?.equityOffered(d) ?? const [];
    _offerOptionRows(offered);
    final reserve = offered.any((a) => a.fields.isNotEmpty);
    return LayoutBuilder(
      builder: (_, box) => _equityRows(box.maxWidth, offered, reserve: reserve),
    );
  }

  /// The rows of the capital in the width [room]; [reserve]: the account 471 is
  /// among the [offered].
  Widget _equityRows(
    double room,
    List<SetupOpeningAccount> offered, {
    required bool reserve,
  }) {
    const side = 280.0;
    const amount = 125.0;
    final tables = d.balanceTables;
    // «у т. ч. ЄСВ» takes a place in the rows once one of them has it.
    final parts = d
        .rows('balances.equity')
        .any(
          (r) =>
              tables?.equityAccount(r['account'])?.fields.isNotEmpty ?? false,
        );
    return _rowsEditor(
      BalanceTab.equity,
      (r) => [
        _rowChoice(
          r,
          'account',
          'Рахунок',
          [for (final a in offered) (a.account, a.label)],
          _nameWidth(room, 392, [side, amount, if (parts) amount]),
          lines: 2,
        ),
        _rowChoice(r, 'side', 'Сальдо', [
          (SetupBalanceSide.credit.wire, 'Кредит (капітал, прибуток)'),
          (SetupBalanceSide.debit.wire, 'Дебет (збиток, неоплачений капітал)'),
        ], side),
        _rowText('balances.equity', r, 'amount', 'Сума', amount, amount: true),
        // 471: the part of the ESV from the inventory act of the previous
        // program; the server enters the two parts by it (НП(С)БО 11
        // п. 13). Blank is not 0.
        ...switch (tables?.equityAccount(r['account'])?.fields) {
          final fields? when fields.isNotEmpty => [
            for (final f in fields)
              _rowText(
                'balances.equity',
                r,
                f.key,
                f.label,
                amount,
                amount: true,
              ),
          ],
          _ => [if (parts) _gap('esv', amount)],
        },
      ],
      () => {
        'account': ?tables?.newEquityRow.account,
        'side': (tables?.newEquityRow.side ?? SetupBalanceSide.credit).wire,
      },
      // The tab takes only class 4 accounts, so the help says where the
      // rest goes (372 and 685 are looked for here) and, with 471, what «у
      // т. ч. ЄСВ» is (an empty field stays empty, with no sample in it).
      note:
          'Рахунки власного капіталу (клас 4). Залишки на інших рахунках '
          'без окремої вкладки (372, 377, 685, 644 тощо) введіть після '
          'створення в документі «Введення залишків», вкладка «Залишки на '
          'рахунках», — з тією самою датою залишків. Там само в рядку 401 '
          'можна вказати учасника (контрагента).'
          '${reserve ? ' Для 471 «у т. ч. ЄСВ» — ЄСВ, нарахований на '
                    'забезпечення, з акта інвентаризації попередньої '
                    'програми (немає — 0): оплату відпусток і ЄСВ буде '
                    'введено окремими рядками.' : ''}',
    );
  }

  /// The turnovers of the income and expense accounts before the start.
  Widget _preStartTab() {
    final chart = ref.watch(accountsProvider).value ?? const {};
    return _rowsEditor(
      BalanceTab.preStart,
      (r) => [
        // An account of the chart, as in the document: typing searches it,
        // F4 opens the chart; the row keeps the code.
        _rowField(
          'balances.preStart',
          r,
          const FieldMeta(
            name: 'account',
            label: 'Рахунок',
            kind: FieldKind.account,
            hint: 'Класи 7–9, крім 79',
          ),
          150,
          // The side follows the kind of the account chosen (an expense is a
          // debit); the accountant may change it after (a storno, the VAT of the
          // income).
          after: (v) {
            if (naturalSide(chart[v?.toString()]) case final side?) {
              r['side'] = side.wire;
            }
          },
        ),
        _rowChoice(r, 'side', 'Оборот', [
          (SetupBalanceSide.credit.wire, 'Кредит (доходи)'),
          (SetupBalanceSide.debit.wire, 'Дебет (витрати)'),
        ], 220),
        _rowText('balances.preStart', r, 'amount', 'Сума', 170, amount: true),
      ],
      () => {'side': SetupBalanceSide.credit.wire},
      note:
          'Обороти рахунків доходів і витрат з 1 січня до дати залишків '
          '${Fmt.date(d.balancesDate)} без закриття на 79: звіт про '
          'фінансові результати й декларація з податку на прибуток за рік '
          'беруть їх разом з місяцями в програмі. Результат цих місяців '
          '(доходи мінус витрати) уже є у вступному сальдо 79 на вкладці '
          '«Капітал і інше» — вони мають збігатися. Майстер створить '
          'документ «Обороти до початку обліку» (розділ «Головне»): '
          'проводок він не має, рух коштів і зміни капіталу з 1 січня '
          'для звітів про рух грошових коштів і про власний капітал '
          'вносять на його вкладках. Якщо підприємство зареєстроване '
          'цього року й до початку обліку не працювало, вкладку лишіть '
          'порожньою.',
    );
  }

  /// Where the fixed assets are entered.
  Widget _assetsTab() => ListView(
    padding: const EdgeInsets.only(top: 12),
    children: [
      Text(
        'Основні засоби й НМА вводяться документом «$assetOpeningDocument» '
        '(розділ «ОЗ і НМА») після створення організації: первісна '
        'вартість, накопичений знос, строк використання, метод '
        'амортизації, податкова група. Проводки: Дт 10x Кт 00 і Дт 00 '
        'Кт 131. Документ відкривається з датою залишків '
        '${Fmt.date(d.balancesDate)}.'
        '${_balanceControlShown ? ' Поки їх не введено, контроль сальдо рахунку 00 унизу показує різницю на їхню залишкову вартість (кредитові залишки більші): якщо капітал (40, 44) пораховано разом з ними, створіть підприємство «як є».' : ''}',
      ),
      if (d.flag('start.setLockDate'))
        _note(
          'Документ датується ${Fmt.date(d.balancesDate)}. Дату '
          'заборони змін майстер встановить на цю ж дату, тож перед '
          'введенням ОЗ її доведеться зняти. Щоб не знімати, '
          'поверніться до кроку «Початок обліку» і зніміть позначку '
          '«Встановити дату заборони змін», а після введення ОЗ '
          'встановіть її в меню ⋮ → «Налаштування» → «Період і '
          'облікова політика»'
          '${AppCommands.byInput(context, keys: ' (${AppCommands.hint(AppCommands.palette)} «Дата заборони змін»)', touch: '')}.',
        ),
    ],
  );
}
