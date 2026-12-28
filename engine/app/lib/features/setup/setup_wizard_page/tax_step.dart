part of 'setup_wizard_page.dart';

/// Step «Система оподаткування» with «Резидент Дія Сіті».
extension _TaxStep on _SetupWizardPageState {
  Widget _taxStep() {
    final profitTax = paysProfitTax(d);
    final capital = profitTax && _capitalTax;
    // The resident flag is shown where the server offers it (a legal entity on
    // the general system or on the single tax); the regime of the profit tax
    // only on the general system.
    final diia = d.diiaCityAllowed;
    if (!profitTax && d.diiaCityProfitRegime == ProfitRegime.special) {
      d.set('tax.diiaCityProfitRegime', ProfitRegime.general.wire);
    }
    // The systems, the rates and their labels are the server's
    // (`setup.taxOption.list`).
    final system = d.taxSystemOption;
    final rates = system?.rates ?? const <SetupTaxRate>[];
    final resident = diia && d.flag('tax.diiaCityResident');
    return Column(
      crossAxisAlignment: CrossAxisAlignment.start,
      children: [
        _form(
          live: {'tax.diiaCitySpecialFrom': diiaCitySpecialFromError(d)},
          [
            // The systems the server offers to the kind: groups 1 and 2 only to
            // a ФОП (пп. 1, 2 п. 291.4 ПКУ).
            setupListField('tax.taxSystem', 'Система оподаткування', [
              for (final s
                  in d.taxOptionsOfKind?.systems ?? const <SetupTaxSystem>[])
                (s.code, s.label),
            ]),
            if (profitTax) ...[
              setupListField(
                'tax.profitTaxPeriod',
                'Звітний період з податку на прибуток',
                [
                  if (!capital) (ProfitTaxPeriod.quarter.wire, 'Квартал'),
                  (ProfitTaxPeriod.year.wire, 'Рік'),
                ],
              ),
              setupFlagField(
                'tax.applyTaxDifferences',
                'Коригувати фінансовий результат на податкові різниці',
                hint:
                    'Платник з доходом до 40 млн грн за останній рік може не '
                    'коригувати, крім перенесення збитків (ПКУ пп. 134.1.1).',
              ),
            ],
            if (diia) ..._diiaCityFields(resident, regime: profitTax),
            // Registered within the accounting, the status begins at the
            // registration; the rates of the single tax that may be chosen from
            // it are the server's.
            if (d.asksRegistrationDate)
              FieldMeta(
                name: registrationDatePath,
                label: 'Дата державної реєстрації',
                kind: FieldKind.date,
                hint:
                    'За випискою з ЄДР; її покаже й картка організації. Якщо '
                    'реєстрація — з дати початку обліку чи пізніше, податковий '
                    'статус діятиме з неї.',
              ),
            if (rates.isNotEmpty)
              setupListField('tax.singleTaxRate', 'Ставка єдиного податку', [
                for (final r in rates) (r.code, r.label),
              ]),
            // Groups 1–2: the rate of the local council. Blank is the maximum,
            // which the server names on «Підсумок».
            if (asksCouncilRate(d)) ...[
              const FieldMeta(
                name: councilPercentPath,
                label: 'Ставка за рішенням ради, %',
                kind: FieldKind.decimal,
                hint:
                    'Програма порахує суму сама — щороку за мінімумом на '
                    '1 січня. Якщо знаєте лише суму, заповніть поле поруч.',
              ),
              FieldMeta(
                name: councilRatePath,
                label: 'Ставка ЄП на місяць, грн',
                kind: FieldKind.amount,
                hint:
                    'Ставку встановлює місцева рада (ПКУ п. 293.2). Порожньо — '
                    'гранична: ${d.orgTaxSystem == OrgTaxSystem.single1 ? '10 % прожиткового мінімуму' : '20 % мінімальної зарплати'} '
                    'на 1 січня. За цією ставкою програма порахує й місяці до '
                    'початку обліку.',
              ),
              setupTextField(
                councilDecisionPath,
                'Рішення місцевої ради (номер і дата)',
              ),
            ],
          ],
        ),
        // Why a rate is not offered: the server's rule (`ratesRefusal`).
        if (system?.ratesRefusal case final refusal?) _note(refusal),
        if (capital)
          _note(
            'Резидент Дія Сіті на особливих умовах не подає квартальних '
            'декларацій з податку на прибуток: лише річну з додатком ДІЯ '
            '(п. 141.10, ст. 137 ПКУ).',
          ),
        if (resident)
          _note(
            'Запис статусу діятиме з дати внесення до реєстру. Зміну режиму чи '
            'втрату статусу пізніше вносять у картці організації, розділ «Дія '
            'Сіті».',
          ),
        if (rates.isNotEmpty)
          _note(
            'Ставка й визначає, чи ви платник ПДВ (ПКУ п. 293.3), тож окремо '
            'майстер про це не питає: для ставки платника ПДВ на кроці «ПДВ» '
            'лишаються ІПН і дата реєстрації, для ставки неплатника кроку '
            '«ПДВ» немає.',
          ),
        if (d.isFop && onGeneralSystem(d))
          _note(
            'ФОП на загальній системі сплачує ПДФО і військовий збір з чистого '
            'доходу — різниці між доходом і документально підтвердженими '
            'витратами (ПКУ п. 177.2) — і ЄСВ за себе. Платником ПДВ '
            'реєструється окремо: крок «ПДВ».',
          ),
        if (system case final s? when s.rates.isEmpty && !s.vatChoice) ...[
          if (s.employeesRefusal case final refusal?) _note('$refusal.'),
          _note(
            'Платники цієї групи не є платниками ПДВ, тож кроку «ПДВ» немає.',
          ),
        ],
        // A ФОП has no accounting policy step, so the profile of activity
        // (which sections are shown) is asked here.
        if (d.isFop) ...[
          const SizedBox(height: 12),
          SectionTitle('Профіль діяльності'),
          _profileFlags(),
        ],
      ],
    );
  }

  /// For a Дія Сіті resident on the special conditions (податок на виведений
  /// капітал) the period of the profit tax is the year: the quarter is not
  /// offered, and a previously chosen quarter becomes the year.
  bool get _capitalTax {
    final special =
        d.flag('tax.diiaCityResident') &&
        d.diiaCityProfitRegime == ProfitRegime.special;
    if (special &&
        ProfitTaxPeriod.parse(d.str('tax.profitTaxPeriod')) !=
            ProfitTaxPeriod.year) {
      d.set('tax.profitTaxPeriod', ProfitTaxPeriod.year.wire);
    }
    return special;
  }

  /// «Резидент Дія Сіті»: the status is not a tax system (a resident stays on
  /// the general system); the regime of the profit tax and its labels come from
  /// the model.
  List<FieldMeta> _diiaCityFields(bool resident, {required bool regime}) {
    final model = ref.watch(setupDiiaCityFieldsProvider).value ?? const [];
    // The label of a register flag.
    String mark(String name, String fallback) =>
        model.where((f) => f.name == name).firstOrNull?.label ?? fallback;
    String label(String v, String fallback) {
      final l = model
          .where((f) => f.name == 'profitRegime')
          .firstOrNull
          ?.enumValues
          .where((e) => e.value == v)
          .firstOrNull
          ?.label;
      return l == null || l == v ? fallback : l;
    }

    // A draft saved before the field existed: the general conditions.
    if (d.str('tax.diiaCityProfitRegime').isEmpty) {
      d.set('tax.diiaCityProfitRegime', ProfitRegime.general.wire);
    }

    return [
      setupFlagField(
        'tax.diiaCityResident',
        'Резидент Дія Сіті',
        hint:
            'Організацію внесено до реєстру резидентів Дія Сіті (Закон '
            '№ 1667-IX): ПДФО 5 % і мінімальний ЄСВ спеціалістів, '
            'гіг-контракти; режим податку на прибуток — загальний або '
            'податок на виведений капітал.',
      ),
      if (resident) ...[
        setupDateField(
          'tax.diiaCityStatusDate',
          'Дата внесення до реєстру Дія Сіті',
          required: true,
        ),
        setupFlagField(
          'tax.diiaCityStartup',
          mark('startup', 'Статус набуто за ч. 3 ст. 5'),
          hint:
              'Новостворена компанія: до 31 грудня року, наступного за роком '
              'набуття статусу, менша за 9 кількість спеціалістів не '
              'скасовує пільгових ставок (пп. 170.14¹.6 ПКУ).',
        ),
        setupFlagField(
          'tax.diiaCityDefenceCity',
          mark('defenceCity', 'Одночасно резидент Дефенс Сіті'),
          hint:
              'Пільгових ставок ПДФО і ЄСВ резидента Дія Сіті немає (Закон '
              '№ 4577-IX). Статус Дефенс Сіті набуто пізніше, ніж статус Дія '
              'Сіті, — не ставте позначки тут: додайте новий запис статусу з '
              'дати набуття в картці організації.',
        ),
        if (regime)
          setupListField(
            'tax.diiaCityProfitRegime',
            'Режим податку на прибуток',
            [
              (
                ProfitRegime.general.wire,
                label(
                  ProfitRegime.general.wire,
                  'Загальні умови (ст. 134 ПКУ)',
                ),
              ),
              (
                ProfitRegime.special.wire,
                label(
                  ProfitRegime.special.wire,
                  'Особливі умови: податок на виведений капітал (п. 141.10 ПКУ)',
                ),
              ),
            ],
          ),
        // The special conditions have their own start date: a resident on the
        // general conditions moves to them later, from the first day of a
        // quarter.
        if (d.diiaCityProfitRegime == ProfitRegime.special)
          FieldMeta(
            name: 'tax.diiaCitySpecialFrom',
            label: 'Особливі умови з',
            kind: FieldKind.date,
            hint:
                'Перше число кварталу, з якого діють особливі умови: не раніше '
                'кварталу після внесення до реєстру (пп. 141.10.2 ПКУ). '
                'Порожньо — ${switch (quarterAfter(d.str('tax.diiaCityStatusDate'))) {
                  final q? => Fmt.date(q),
                  null => 'з першого числа наступного кварталу',
                }}',
          ),
      ],
    ];
  }
}
