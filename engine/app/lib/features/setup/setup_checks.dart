part of 'setup_logic.dart';

/// Blocking problems and warnings of a step.
class StepCheck {
  const StepCheck({this.errors = const [], this.warnings = const []});

  final List<String> errors;
  final List<String> warnings;

  bool get ok => errors.isEmpty;
}

final _zip = RegExp(r'^\d{5}$');

final _katottg = RegExp(r'^UA\d{17}$');

final _koatuu = RegExp(r'^\d{10}$');

final _email = RegExp(r'^[^@\s]+@[^@\s]+\.[^@\s]+$');

/// Hint under the signatory fields: the name as in ЄДР or as in the signature,
/// since the forms build the signature themselves.
const signatoryNameHelper =
    'Як у ЄДР або у форматі підпису «Власне ім\'я ПРІЗВИЩЕ»: підпис у '
    'друкованих формах програма складе сама';

/// Whether a signatory name follows the «Власне ім'я ПРІЗВИЩЕ» format (ДСТУ
/// 4163:2020, п. 5.23; Закон № 996-XIV ст. 9 — підписи первинних документів):
/// at least two words, the last one in capitals. The server applies the same
/// rule (`accounting/catalogs/names.rs`, `official_name_ok`).
bool signatoryNameOk(String name) {
  final words = name.trim().split(RegExp(r'\s+'));
  if (words.length < 2) return false;
  final letters = words.last.split('').where(_isLetter).toList();
  return letters.isNotEmpty && letters.every((c) => c == c.toUpperCase());
}

bool _isLetter(String c) => c.toLowerCase() != c.toUpperCase();

/// «Ім'я ПРІЗВИЩЕ» suggested for a name typed «Прізвище Ім'я По батькові»;
/// `null` for a single word.
String? suggestSignatoryName(String full) {
  final words = full.trim().split(RegExp(r'\s+'));
  if (words.length < 2) return null;
  return '${words[1]} ${words[0].toUpperCase()}';
}

/// The warning for a signatory field [label] whose value is not written as a
/// signature (as in ЄДР, «Кейсенко Ірина Сергіївна»): it says what the
/// signature in the forms will be. Not an error (the full name may be entered
/// as in ЄДР, and the program builds the signature form of it); the server's
/// card says the same (`engine.org_signatory_name_as_edr`).
String? signatoryNameWarning(String label, String value) {
  final v = value.trim();
  if (v.isEmpty || signatoryNameOk(v)) return null;
  final signature = suggestSignatoryName(v);
  if (signature == null) return null;
  return '«$label» записано не у форматі підпису: у підписах друкованих '
      'форм буде «$signature»';
}

/// A line of a failed `org.create` or `setup.preview`: its text and the draft
/// path of the field it is about (`null` for the message of the whole draft).
typedef SetupErrorLine = ({String text, String? path});

/// The texts of [setupErrorEntries].
List<String> setupErrorLines(
  String message,
  List<({String? field, String message})> fields,
  SetupDraft draft,
) => [for (final line in setupErrorEntries(message, fields, draft)) line.text];

/// The row a server message starts with («Гроші, рядок 1: …»): the line names
/// the row itself, with the name of its party or item.
final _rowOfMessage = RegExp(r'^[^:]*, рядок \d+: ');

/// Lines shown after a failed `org.create`: the server message once, then
/// each field message with the step it belongs to. A field message the
/// header already repeats is not shown twice.
List<SetupErrorLine> setupErrorEntries(
  String message,
  List<({String? field, String message})> fields,
  SetupDraft draft,
) {
  final out = <SetupErrorLine>[];
  void add(String text, [String? path]) {
    if (text.trim().isEmpty || out.any((l) => l.text == text)) return;
    out.add((text: text, path: path));
  }

  final texts = {for (final f in fields) f.message.trim()};
  if (!texts.contains(message.trim())) add(message);
  for (final f in fields) {
    final row = setupBalanceRowLabel(f.field, draft);
    final text = row == null
        ? f.message
        : f.message.replaceFirst(_rowOfMessage, '');
    add(
      '${setupStepOfPath(f.field, draft)?.label ?? 'Підсумок'}'
      '${row == null ? '' : ', $row'}: $text',
      f.field,
    );
  }
  return out;
}

/// The «Залишки» row an `org.create` error path names, in words: «Покупці,
/// рядок 1 «Northwind Software Inc.»» for
/// `draft.balances.customers[0].counterparty.country` (otherwise «Залишки:
/// Вкажіть код країни…» would name neither the party nor the row); `null` if it
/// is not a balance row of [d].
String? setupBalanceRowLabel(String? path, SetupDraft d) {
  final m = RegExp(r'^draft\.balances\.(\w+)\[(\d+)\]').firstMatch(path ?? '');
  if (m == null) return null;
  var table = m[1]!;
  var i = int.parse(m[2]!);
  // A row of «Інші залишки» is a row of «Податки» or «Капітал і інше»
  // ([setupAccountRows]): «Капітал і інше, рядок 1 «471 Забезпечення…»».
  if (table == 'accounts') {
    final sources = setupAccountRows(d);
    if (i >= sources.length) return null;
    final source = sources[i];
    table = source.table;
    i = d
        .rows('balances.$table')
        .indexWhere((r) => r['uid'] == source.row['uid']);
    if (i < 0) return null;
  }
  final tab = allBalanceTabs(d).where((t) => t.name == table).firstOrNull;
  final rows = table == BalanceTab.preStart.name
      ? preStartRows(d)
      : d.rows('balances.$table');
  if (tab == null || i >= rows.length) return null;
  final row = rows[i];
  final name = switch (tab) {
    BalanceTab.customers || BalanceTab.suppliers => row['counterparty'],
    BalanceTab.stock => row['item'],
    BalanceTab.taxes => wizardTaxOf(d, row['tax']?.toString())?.name,
    BalanceTab.equity =>
      d.balanceTables?.equityAccount(row['account'])?.label ?? row['account'],
    _ => d.parts.tab(tab)?.rowName?.call(row),
  }?.toString().trim();
  return '${tab.label}, рядок ${i + 1}'
      '${name == null || name.isEmpty ? '' : ' «$name»'}';
}

/// The «Залишки» tab whose row holds the draft field [key]
/// (`balances.customers.<uid>.country`, [setupFieldOfPath]); `null` if it is
/// not a field of a balance row.
BalanceTab? balanceTabOfField(String key, SetupDraft d) {
  final parts = key.split('.');
  if (parts.length < 3 || parts.first != 'balances') return null;
  return allBalanceTabs(d).where((t) => t.name == parts[1]).firstOrNull;
}

/// The problems of the bank accounts table rows, keyed by cell
/// (`bankAccounts[1].iban`) for the grid and listed under the step. Each row
/// needs an IBAN, checked by the IBAN rules of the server's schema
/// ([ibanRules], the single IBAN policy). An account is the pair (IBAN,
/// currency), so the same pair twice is an error.
Map<String, String> bankAccountProblems(SetupDraft d, {Object? ibanRules}) {
  final out = <String, String>{};
  final seen = <String, int>{};
  final rows = bankRows(d);
  for (var i = 0; i < rows.length; i++) {
    final r = rows[i];
    final key = '$bankAccountsTable[$i].iban';
    String row(String m) => 'Банківські рахунки, рядок ${i + 1}: $m';
    final iban = r['iban']?.toString() ?? '';
    if (iban.trim().isEmpty) {
      out[key] = row('вкажіть IBAN або видаліть рядок');
      continue;
    }
    if (ibanError(iban, rules: ibanRules) case final e?) {
      out[key] = row(e);
      continue;
    }
    final pair = '${bankIban(r)}/${bankCurrencyCode(r)}';
    if (seen[pair] case final first?) {
      out[key] = row(
        'рахунок ${groupIban(bankIban(r))} у валюті ${bankCurrencyCode(r)} уже '
        'вказано в рядку ${first + 1}',
      );
    } else {
      seen[pair] = i;
    }
    if (BankAccountKind.parse(r['kind']) == BankAccountKind.vat &&
        bankForeign(r)) {
      out['$bankAccountsTable[$i].currency'] = row(
        'електронний рахунок у СЕА ПДВ ведеться лише в гривні',
      );
    }
  }
  return out;
}

/// The problems of the kinds of activity, keyed by cell (`activities[0].kved`)
/// or by the table: every row names a class and one row is the main one; a
/// single tax payer names at least one (the income from an activity outside the
/// register is taxed at 15 %, п. 293.4 ПКУ).
Map<String, String> activityProblems(SetupDraft d) {
  final out = <String, String>{};
  final rows = activityRows(d);
  for (var i = 0; i < rows.length; i++) {
    if ((rows[i]['kved']?.toString().trim() ?? '').isEmpty) {
      out['$activitiesTable[$i].kved'] =
          'Види діяльності, рядок ${i + 1}: виберіть клас КВЕД';
    }
  }
  final mains = rows.where((r) => r['main'] == true).length;
  if (rows.length > 1 && mains != 1) {
    out[activitiesTable] = mains == 0
        ? 'Види діяльності: позначте основний вид діяльності'
        : 'Види діяльності: основний вид діяльності — лише один';
  }
  if (rows.isEmpty && d.isFop && paysSingleTax(d)) {
    out[activitiesTable] =
        'Вкажіть основний вид діяльності (КВЕД): дохід від діяльності, не '
        'зазначеної в реєстрі платників єдиного податку, оподатковується за '
        'ставкою 15 % (п. 293.4 ПКУ)';
  }
  return out;
}

StepCheck checkStep(SetupStep step, SetupDraft d) {
  final errors = <String>[];
  final warnings = <String>[];
  switch (step) {
    case SetupStep.kind:
      if (!legalForms.any((f) => f.$1 == d.legalForm)) {
        errors.add('Виберіть вид суб\'єкта');
      }
    case SetupStep.requisites:
      _checkRequisites(d, errors, warnings);
    case SetupStep.tax:
      _checkTax(d, errors);
    case SetupStep.policy:
      errors.addAll(setupVacationReserveProblems(d));
    case SetupStep.chart:
      _checkSubaccounts(d, errors);
    case SetupStep.start:
      if (d.startPeriod == null) errors.add('Вкажіть місяць початку обліку');
    case SetupStep.balances:
      // The balance of 00 and the checks of the core rows come from
      // `setup.preview`, which the step shows.
      final c = balanceRowChecks(d);
      warnings.addAll(c.warnings);
      errors.addAll(c.errors);
    case SetupStep.summary:
      for (final s in setupStepsOf(d)) {
        if (s == SetupStep.summary) continue;
        final r = checkStep(s, d);
        errors.addAll(r.errors.map((e) => _withStep(s, e)));
        warnings.addAll(r.warnings.map((e) => _withStep(s, e)));
      }
    case _:
      // A module step: its part checks it below.
      break;
  }
  // What the parts of the step check, after the core.
  for (final p in d.parts.at(step)) {
    if (p.check?.call(d) case final r?) {
      errors.addAll(r.errors);
      warnings.addAll(r.warnings);
    }
  }
  return StepCheck(errors: errors, warnings: warnings);
}

void _checkRequisites(
  SetupDraft d,
  List<String> errors,
  List<String> warnings,
) {
  final full = d.str('requisites.fullName').trim();
  if (full.length < 3 || full.length > 500) {
    errors.add('Повне найменування — від 3 до 500 символів');
  }
  final short = d.str('requisites.shortName').trim();
  if (short.isEmpty) errors.add('Вкажіть скорочене найменування');
  if (short.length > 150) {
    errors.add('Скорочене найменування — до 150 символів');
  }
  final code = d.str('requisites.code').trim();
  // The code of the kind: the РНОКПП of a ФОП (10 digits), the ЄДРПОУ of a
  // legal entity (8); its name is the label of the card.
  final codeLabel = d.orgLabel('edrpou', 'Код');
  final (digits, warning) = d.isFop
      ? (10, rnokppWarning(code))
      : (8, edrpouWarning(code));
  if (!RegExp('^\\d{$digits}\$').hasMatch(code)) {
    errors.add('$codeLabel має містити $digits цифр');
  } else if (warning case final w?) {
    warnings.add('$codeLabel: $w');
  }
  errors.addAll(activityProblems(d).values);
  if (d.str('requisites.address').trim().isEmpty) {
    errors.add('Не заповнено поле «${d.orgLabel('address', 'Адреса')}»');
  }
  if (!d.isFop) {
    // Signatures of primary documents: Закон 996-XIV ст. 9.
    if (d.str('requisites.directorName').trim().isEmpty) {
      errors.add('Вкажіть керівника (для підписів документів)');
    }
    if (d.str('requisites.accountantName').trim().isEmpty) {
      errors.add('Вкажіть головного бухгалтера (для підписів документів)');
    }
  }
  // A name as in ЄДР is accepted, since the forms build the signature
  // themselves; it is only a warning, as on the server's card.
  for (final (path, label) in [
    ('requisites.directorName', d.orgLabel('directorName', 'Підписант')),
    if (!d.isFop) ('requisites.accountantName', 'Головний бухгалтер'),
  ]) {
    if (signatoryNameWarning(label, d.str(path)) case final w?) {
      warnings.add(w);
    }
  }
  // A ФОП is not asked for these РНОКПП: their own РНОКПП is the code.
  for (final (path, label) in [
    if (!d.isFop) ...const [
      ('requisites.directorRnokpp', 'РНОКПП керівника'),
      ('requisites.accountantRnokpp', 'РНОКПП головного бухгалтера'),
    ],
  ]) {
    final v = d.str(path).trim();
    if (v.isEmpty) continue;
    if (!RegExp(r'^\d{10}$').hasMatch(v)) {
      errors.add('$label має містити 10 цифр');
    } else if (rnokppWarning(v) case final w?) {
      warnings.add('$label: $w');
    }
  }
  final zip = d.str('requisites.zip').trim();
  if (zip.isNotEmpty && !_zip.hasMatch(zip)) {
    errors.add('Поштовий індекс — 5 цифр');
  }
  // Кодифікатор адміністративно-територіальних одиниць (наказ Мінрегіону
  // від 26.11.2020 № 290): «UA» і 17 цифр.
  final katottg = d.str('requisites.katottg').trim().toUpperCase();
  if (katottg.isNotEmpty && !_katottg.hasMatch(katottg)) {
    errors.add('Код КАТОТТГ має формат UA і 17 цифр');
  }
  final koatuu = d.str('requisites.koatuu').trim();
  if (koatuu.isNotEmpty && !_koatuu.hasMatch(koatuu)) {
    errors.add('Код КОАТУУ — 10 цифр');
  }
  errors.addAll(bankAccountProblems(d).values);
  final email = d.str('requisites.email').trim();
  if (email.isNotEmpty && !_email.hasMatch(email)) {
    errors.add('Електронна пошта має вигляд name@example.com');
  }
}

void _checkTax(SetupDraft d, List<String> errors) {
  // The rules of the profile are the server's (`setup.taxOption.list`): a
  // system it does not offer to the kind, or one that excludes employees.
  // `org.create` checks the rest by the same rule.
  final options = d.taxOptionsOfKind;
  final system = d.taxSystemOption;
  if (d.taxSystem.isEmpty || (options != null && system == null)) {
    errors.add('Виберіть систему оподаткування');
  }
  if (system?.employeesRefusal case final refusal?
      when d.flag('profile.hasEmployees')) {
    errors.add(
      '$refusal: зніміть «Є наймані працівники» або виберіть іншу систему',
    );
  }
  if (diiaCityResident(d)) {
    if (d.str('tax.diiaCityStatusDate').isEmpty) {
      errors.add('Вкажіть дату внесення до реєстру резидентів Дія Сіті');
    }
    if (diiaCitySpecialFromError(d) case final m?) {
      errors.add('Особливі умови з: $m');
    }
  }
}

void _checkSubaccounts(SetupDraft d, List<String> errors) {
  final seen = <String>{};
  for (final r in d.rows('subaccounts')) {
    final code = r['code']?.toString().trim() ?? '';
    final parent = r['parent']?.toString().trim() ?? '';
    if (code.isEmpty || (r['name']?.toString().trim() ?? '').isEmpty) {
      errors.add('Субрахунок: заповніть код і назву');
      continue;
    }
    if (parent.isEmpty || !code.startsWith(parent) || code == parent) {
      errors.add('Субрахунок $code має починатися з коду рахунку вищого рівня');
    }
    if (!seen.add(code)) errors.add('Субрахунок $code введено двічі');
    if (asJsonList(r['subconto']).length > 3) {
      errors.add('Субрахунок $code: не більше 3 видів аналітики');
    }
  }
}

/// A message of [step] on the summary step, prefixed with the step name unless
/// the message already begins with it («Залишки покупців…» stays as is rather
/// than «Залишки: Залишки покупців…»).
String _withStep(SetupStep step, String message) {
  final label = step.label;
  final named =
      message == label ||
      message.startsWith('$label ') ||
      message.startsWith('$label:');
  return named ? message : '$label: $message';
}

/// The row checks the server cannot make: a tax of «Податки» chosen from the
/// list (an older draft may have a free-text one), then those of the module
/// parts' tabs ([SetupBalanceTab.control]: the employee and the РНОКПП of a
/// salary debt), in tab order. The balance of 00, the VAT, the hryvnias and the
/// other row checks are the server's: `setup.preview`.
StepCheck balanceRowChecks(SetupDraft d) {
  final warnings = <String>[];
  final errors = <String>[];
  void add(StepCheck c) {
    warnings.addAll(c.warnings);
    errors.addAll(c.errors);
  }

  StepCheck taxes(SetupDraft d) {
    final options = {for (final t in wizardTaxOptions(d)) t.code};
    return StepCheck(
      errors: [
        if (d
            .rows('balances.taxes')
            .any(
              (r) =>
                  draftEntered(r['amount']) != null &&
                  !options.contains(r['tax']?.toString()),
            ))
          'Податки: виберіть податок зі списку в кожному рядку',
      ],
    );
  }

  for (final control in byOrder([
    (BalanceTab.taxes.order, taxes),
    for (final t in d.parts.tabs)
      if (t.control case final control?) (t.tab.order, control),
  ])) {
    add(control(d));
  }
  return StepCheck(errors: errors, warnings: warnings);
}

/// The vacation reserve errors of the «Облікова політика» step for a draft that
/// must keep it ([setupVacationReserveRequired]): it is off, or on without its
/// percentage (НП(С)БО 11 п. 13: the planned vacation pay for the year over the
/// planned wage fund with the ЄСВ). Only once the step has asked it (its value
/// is in the draft: the server declares the option); `org.create` rejects the
/// same by the server's rule.
List<String> setupVacationReserveProblems(SetupDraft d) {
  if (!setupVacationReserveRequired(d) ||
      d.get('policy.payroll.vacationReserve') == null) {
    return const [];
  }
  if (!d.flag('policy.payroll.vacationReserve')) {
    return const [
      'Забезпечення виплат відпусток (471) обов\'язкове: не створювати його '
          'можуть лише мікропідприємства й непідприємницькі товариства '
          '(НП(С)БО 25 розд. I п. 7). Увімкніть його або вкажіть категорію '
          '«Мікропідприємство»',
    ];
  }
  final percent = Decimal.tryParse(
    d.str('policy.payroll.vacationReservePercent').trim().replaceAll(',', '.'),
  );
  if (percent == null || percent <= Decimal.zero) {
    return const [
      'Вкажіть відсоток забезпечення виплат відпусток від фонду оплати праці '
          'з ЄСВ: плановий річний фонд відпусток до планового фонду оплати '
          'праці за планом відпусток (НП(С)БО 11 п. 13)',
    ];
  }
  return const [];
}

/// The warning under the wizard's «Код КАТОТТГ» for the code of Київ or
/// Севастополь as a whole city, without its district, while Держстат and the
/// report on ЄСВ and ПДФО want the district. The same warning as on the
/// organization card (server `organization_warnings`, Кодифікатор, наказ
/// Мінрегіону від 26.11.2020 № 290, unverified).
String? katottgWarning(String code) {
  final m = RegExp(r'^UA(\d{17})$').firstMatch(code.trim());
  if (m == null) return null;
  final digits = m.group(1)!;
  final name = switch (digits.substring(0, 2)) {
    '80' => 'Києва',
    '85' => 'Севастополя',
    _ => null,
  };
  if (name == null || digits.substring(10, 12) != '00') return null;
  return 'Код за КАТОТТГ — це код міста $name в цілому: для звітності до '
      'Держстату (1-ПВ, 3-борг, 9-ЗЕЗ) і звіту з ЄСВ та ПДФО потрібен код '
      'району міста, у якому організація розташована, наприклад '
      'UA80000000000719633 — Подільський район м. Києва';
}

/// The warning under «Код КОАТУУ (для фінансової звітності)» of a legal entity
/// without it: HKOATUU is required in the XSD of the financial statements to
/// ДПС (J0900108, J0901107, J0901205, J0901301). The same warning as on the
/// organization card. What a company registered after КОАТУУ was cancelled puts
/// there is an open question, so the warning only names the field.
const koatuuMissingWarning =
    'Не заповнено код за КОАТУУ: без нього фінансова звітність до ДПС '
    '(форми № 1, 2, 1-м, 2-м, 1-мс, 2-мс) не пройде перевірку — поле '
    'HKOATUU у ній обов\'язкове. Його можна внести й пізніше в картці '
    'організації';

/// What is wrong with the draft's «Особливі умови з», or `null`. The same rule
/// as the server's (`diia_city::regime_dates`, пп. 141.10.2 ПКУ): the first day
/// of a quarter, not before the quarter after the register entry. Shown under
/// the field and checked by «Далі» on the step, not only when the enterprise is
/// created.
String? diiaCitySpecialFromError(SetupDraft d) {
  if (!diiaCityResident(d) || d.diiaCityProfitRegime != ProfitRegime.special) {
    return null;
  }
  final from = Fmt.parseIso(d.str('tax.diiaCitySpecialFrom'));
  if (from == null) return null;
  final earliest = Fmt.parseIso(
    quarterAfter(d.str('tax.diiaCityStatusDate')) ?? '',
  );
  if (earliest != null && from.isBefore(earliest)) {
    return 'Не раніше ${Fmt.date(Fmt.iso(earliest))}: першого числа '
        'кварталу після внесення до реєстру (пп. 141.10.2 ПКУ)';
  }
  if (from.day != 1 || (from.month - 1) % 3 != 0) {
    return 'Лише з 1 січня, 1 квітня, 1 липня або 1 жовтня '
        '(пп. 141.10.2 ПКУ)';
  }
  return null;
}
