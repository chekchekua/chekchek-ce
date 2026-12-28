import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:oblik/module_sdk.dart';

/// Codes of mod-fop used by the client.
abstract final class FopCodes {
  static const taxStatus = 'tax_status';
  static const incomeEntry = 'fop.income_entry';
  static const taxHoliday = 'fop.tax_holiday';
  static const esvBase = 'fop.esv_base';
  static const declaration = 'fop.declaration';
  static const incomeBook = 'fop.income_book';
  static const incomeExpenseBook = 'fop.income_expense_book';
  static const limitMonitor = 'fop.limit_monitor';
  static const budgetSettlements = 'fop.budget_settlements';
  static const bankPayment = 'cash.bank_payment';
}

/// Use of the income limit of the single tax (`fop.incomeLimit.get`; ПКУ п. 291.4).
class FopLimit {
  const FopLimit({
    this.group,
    this.limit,
    required this.income,
    this.remaining,
    this.share,
    this.exceededOn,
    this.transitionOn,
    this.platformIncome,
    this.taxedExcess,
    this.platformIncomeNote,
  });

  factory FopLimit.fromJson(JsonMap json) {
    final r = JsonReader(json);
    return FopLimit(
      group: r.optInt('group'),
      limit: r.optString('limit'),
      income: r.stringOr('income', '0'),
      remaining: r.optString('remaining'),
      share: r.optString('share'),
      exceededOn: r.optString('exceededOn'),
      transitionOn: r.optString('transitionOn'),
      platformIncome: r.optString('platformIncome'),
      taxedExcess: r.optString('taxedExcess'),
      platformIncomeNote: r.optString('platformIncomeNote'),
    );
  }

  final int? group;

  /// `null` if the group has no limit (the general system).
  final String? limit;

  /// Income since the start of the year, decimal string.
  final String income;
  final String? remaining;

  /// Share of the limit, % (2 decimals).
  final String? share;

  /// The day the income passed the limit.
  final String? exceededOn;

  /// First day of the quarter after the excess: the mandatory transition
  /// (ПКУ пп. 298.2.3).
  final String? transitionOn;

  /// The part of [income] received through digital platforms outside the
  /// business (ПКУ п. 292.17, from 01.01.2027); `null` without such records.
  final String? platformIncome;

  /// The part of the excess taxed at the higher rate: the excess of the income
  /// book; `null` when only the income through digital platforms exceeds.
  final String? taxedExcess;

  /// A reminder to enter the income through digital platforms that the person
  /// received outside the business; `null` when the year has such a record.
  final String? platformIncomeNote;
}

/// What a money document is for the income book (`fop.receiptClass.get`).
class ReceiptClass {
  const ReceiptClass({
    required this.applies,
    required this.kind,
    required this.isManual,
    required this.kinds,
    required this.label,
    required this.needsDecision,
  });

  factory ReceiptClass.fromJson(JsonMap json) {
    final r = JsonReader(json);
    return ReceiptClass(
      applies: json['applies'] == true,
      kind: r.requireString('kind'),
      isManual: json['manual'] == true,
      kinds: [for (final k in r.mapList('kinds')) EnumValue.fromJson(k)],
      label: r.stringOr('label', ''),
      needsDecision: json['needsDecision'] == true,
    );
  }

  /// Whether the income book of the single tax reads the document.
  final bool applies;

  /// The accountant's classification, or the one by the operation of the
  /// document.
  final String kind;

  /// The accountant set [kind].
  final bool isManual;

  /// The classifications to choose from.
  final List<EnumValue> kinds;

  /// What the document is for the book now.
  final String label;

  /// The program cannot tell whether the money is income.
  final bool needsDecision;
}

/// Tax status on a date (`fop.status.get`).
class FopStatus {
  const FopStatus({
    required this.date,
    required this.payer,
    this.system,
    this.group,
    this.rate,
    this.vatPayer = false,
    this.fixedRate,
    this.fixedRateNote,
    this.label,
    this.validFrom,
    this.document,
    this.limit,
  });

  factory FopStatus.fromJson(JsonMap json) {
    final r = JsonReader(json);
    final limit = r.mapOr('limit');
    return FopStatus(
      date: r.stringOr('date', ''),
      payer: r.boolOr('payer', false),
      system: TaxStatusSystem.parse(r.optString('system')),
      group: r.optInt('group'),
      rate: r.optString('rate'),
      vatPayer: r.boolOr('vatPayer', false),
      fixedRate: r.optString('fixedRate'),
      fixedRateNote: r.optString('fixedRateNote'),
      label: r.optString('label'),
      validFrom: r.optString('validFrom'),
      document: r.optString('document'),
      limit: limit.isEmpty ? null : FopLimit.fromJson(limit),
    );
  }

  final String date;

  /// A status document is in force on [date].
  final bool payer;

  /// The system of the status document in force; `null` if there is no status.
  final TaxStatusSystem? system;
  final int? group;
  final String? rate;
  final bool vatPayer;
  final String? fixedRate;

  /// Why the monthly rate of groups 1–2 must be checked: it was entered in an
  /// earlier year, by another minimum.
  final String? fixedRateNote;
  final String? label;
  final String? validFrom;

  /// The «Податковий статус» document in force.
  final String? document;
  final FopLimit? limit;

  bool get single => system == TaxStatusSystem.single;
}

/// One line of the tax calendar (`fop.calendar.get`).
class FopObligation {
  const FopObligation({
    required this.due,
    required this.kind,
    required this.label,
    required this.period,
    required this.accrued,
    required this.paid,
    required this.balance,
    required this.status,
    this.estimated = false,
    this.taxItem,
  });

  factory FopObligation.fromJson(JsonMap json) {
    final r = JsonReader(json);
    return FopObligation(
      due: r.stringOr('due', ''),
      kind: r.stringOr('kind', ''),
      label: r.stringOr('label', ''),
      period: r.stringOr('period', ''),
      accrued: r.stringOr('accrued', '0'),
      paid: r.stringOr('paid', '0'),
      balance: r.stringOr('balance', '0'),
      estimated: r.boolOr('estimated', false),
      status: FopObligationStatus.parse(r.optString('status')),
      taxItem: r.optString('taxItem'),
    );
  }

  final String due;

  /// `single_tax`, `military_levy`, `esv`, `pdfo`, `declaration`.
  final String kind;
  final String label;
  final String period;
  final String accrued;
  final String paid;
  final String balance;

  /// The amount follows from the income of months not closed yet.
  final bool estimated;

  /// As of the server date; `null` for a state this client does not know.
  final FopObligationStatus? status;

  /// The item of the catalog of taxes for a new payment; `null` for a
  /// declaration.
  final String? taxItem;

  bool get isDeclaration => kind == 'declaration';

  /// «ЄСВ за себе за 1 квартал 2026»; a label that already names the period
  /// (declarations) is not repeated.
  String get title =>
      period.isEmpty || label.contains(period) ? label : '$label за $period';

  /// A line of «Найближчі платежі й звіти» (on the panel and the dashboard):
  /// what to do and by when. The amount is the balance to pay, not the tax of
  /// the cumulative period: «Єдиний податок 3 групи за ІІІ квартал 2026 року
  /// (декларація за три квартали) — сплатити 266 000,00 до 19.11.2026». A
  /// return reads «… — подати до 09.11.2026».
  String get upcomingLine => isDeclaration
      ? '$title — подати до ${Fmt.date(due)}'
      : '$title — сплатити ${estimated ? 'попередньо ' : ''}'
            '${Fmt.amount(balance)} до ${Fmt.date(due)}';

  /// A payment with an unpaid balance.
  bool get unpaid =>
      !isDeclaration &&
      (status == FopObligationStatus.due ||
          status == FopObligationStatus.overdue);

  /// The words of the server ([FopObligationStatus.label]); a line due is
  /// «подати» (a declaration) or «до сплати» (a payment) in the calendar. The
  /// amount of an unpaid tax that may still change is named preliminary.
  String get statusLabel {
    final label = switch (status) {
      FopObligationStatus.due => isDeclaration ? 'подати' : 'до сплати',
      final s? => s.label,
      null => '',
    };
    return unpaid && estimated ? '$label, попередньо' : label;
  }
}

/// Typed calls of the `fop.*` methods.
class FopApi {
  const FopApi(this.rpc);

  final Rpc rpc;

  Future<FopStatus> status(String org, String date) async => FopStatus.fromJson(
    asJsonMap(
      await rpc.call('fop.status.get', {'org': org, 'date': date}),
      'fop.status.get',
    ),
  );

  Future<ReceiptClass> receiptClass(String id) async => ReceiptClass.fromJson(
    asJsonMap(
      await rpc.call('fop.receiptClass.get', {'id': id}),
      'fop.receiptClass.get',
    ),
  );

  /// Sets what the document [id] is for the income book.
  Future<void> classifyReceipt(
    String id, {
    required String kind,
    String? comment,
  }) async {
    await rpc.call('fop.receipt.classify', {
      'id': id,
      'kind': kind,
      if (comment != null && comment.isNotEmpty) 'comment': comment,
    });
  }

  Future<FopLimit> limit(String org, String date) async => FopLimit.fromJson(
    asJsonMap(
      await rpc.call('fop.incomeLimit.get', {'org': org, 'date': date}),
      'fop.incomeLimit.get',
    ),
  );

  Future<List<FopObligation>> calendar(String org, int year) async => [
    for (final j in asJsonList(
      await rpc.call('fop.calendar.get', {'org': org, 'year': year}),
      'fop.calendar.get',
    ))
      FopObligation.fromJson(asJsonMap(j, 'fop.calendar.get')),
  ];
}

final fopApiProvider = Provider<FopApi>(
  (ref) => FopApi(ref.watch(rpcProvider)),
);

typedef FopDateKey = ({String org, String date});

/// Receipts, payments and documents of the tax status change the panel of a
/// ФОП, and so do a month closing and a period lock (what the dashboard
/// follows, `dashboardChanged`) and a change of everything (`*`: a restored
/// database).
bool _panelChanged(ChangeNotification c) =>
    c.isDocument ||
    c.kind == AuditEntity.closing ||
    c.kind == AuditEntity.period ||
    c.entity == '*';

/// The class of a money document for the income book; a change of any document
/// (the classification is one) reads it again.
final receiptClassProvider = FutureProvider.autoDispose
    .family<ReceiptClass, String>((ref, id) {
      reloadOnChanges(ref, (c) => c.isDocument || c.entity == '*');
      return ref.watch(fopApiProvider).receiptClass(id);
    });

final fopStatusProvider = FutureProvider.autoDispose
    .family<FopStatus, FopDateKey>((ref, key) {
      reloadOnChanges(ref, _panelChanged);
      return ref.watch(fopApiProvider).status(key.org, key.date);
    });

final fopCalendarProvider = FutureProvider.autoDispose
    .family<List<FopObligation>, ({String org, int year})>((ref, key) {
      reloadOnChanges(ref, _panelChanged);
      return ref.watch(fopApiProvider).calendar(key.org, key.year);
    });

/// The calendars «Найближчі платежі й звіти» is chosen from in a year: that
/// year's, which has everything due in it and the debts of the years before,
/// and what is still ahead in the year before it, when the accountant works in
/// January before the year is over.
final fopOpenCalendarProvider = Provider.autoDispose
    .family<AsyncValue<List<FopObligation>>, ({String org, int year})>((
      ref,
      key,
    ) {
      final before = ref.watch(
        fopCalendarProvider((org: key.org, year: key.year - 1)),
      );
      final own = ref.watch(fopCalendarProvider(key));
      if (!before.hasValue) return before;
      final newYear = '${key.year}-01-01';
      return own.whenData(
        (rows) => [
          for (final o in before.requireValue)
            if (o.due.compareTo(newYear) < 0 &&
                o.status != FopObligationStatus.overdue)
              o,
          ...rows,
        ],
      );
    });

/// What is still ahead on [date] (`YYYY-MM-DD`, the date the panel is built
/// for), at least [limit] items when there are that many: first the unpaid
/// payments whose deadline has already passed on that date, then the unpaid
/// payments and the returns not filed due from that date on, ordered by deadline and,
/// within a day, in the server's order (the tax first). The day of the last
/// item shown is never cut off: all of its obligations are shown (including the
/// military levy due on the same 19.11). «Головна» and the panel show this as
/// «Найближчі платежі й звіти».
List<FopObligation> upcomingObligations(
  List<FopObligation> all,
  String date, {
  int limit = 3,
}) {
  // By deadline, keeping the server's order within a day.
  List<FopObligation> byDue(Iterable<FopObligation> list) {
    final indexed = list.indexed.toList()
      ..sort((a, b) {
        final c = a.$2.due.compareTo(b.$2.due);
        return c != 0 ? c : a.$1.compareTo(b.$1);
      });
    return [for (final (_, o) in indexed) o];
  }

  final overdue = byDue(
    all.where((o) => o.unpaid && o.due.compareTo(date) < 0),
  );
  final next = byDue(
    all.where(
      (o) =>
          (o.unpaid ||
              o.isDeclaration && o.status != FopObligationStatus.filed) &&
          o.due.compareTo(date) >= 0,
    ),
  );
  final ordered = [...overdue, ...next];
  var n = limit.clamp(0, ordered.length);
  while (n > 0 && n < ordered.length && ordered[n].due == ordered[n - 1].due) {
    n++;
  }
  return ordered.take(n).toList();
}
