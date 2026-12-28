import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/module_sdk.dart';

import '../fop_api.dart';
import '../fop_panel_title.dart';

/// The date the panel is built for: the end of the working period, but not
/// later than today (a status, a limit and «найближчі платежі» are about
/// what has happened).
String fopPanelDate(Period period, DateTime today) {
  final t = Fmt.iso(today);
  return period.toIso.compareTo(t) < 0 ? period.toIso : t;
}

/// The date of the status and the limit on the panel: as [fopPanelDate], but
/// 1 January of a working year that has not begun, whose limit is already
/// another one (п. 291.4 ПКУ: the minimum wage of 1 January).
String fopStatusDate(Period period, DateTime today) => period.year > today.year
    ? Period(period.year, 1).fromIso
    : fopPanelDate(period, today);

/// «Панель ФОП»: the tax status in force, how much of the income limit is used
/// (ПКУ п. 291.4) and the year's calendar of payments and returns (ПКУ
/// п. 295.1, 295.3, 296.2; Закон 2464-VI ст. 9 — ЄСВ за себе), with links to
/// the income book and the returns.
class FopPage extends ConsumerWidget {
  const FopPage({super.key});

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final org = ref.watch(activeOrganizationProvider);
    final period = ref.watch(workingPeriodProvider);
    return HelpTopicScope(
      topic: const PageHelpTopic('fop', anchor: 'звіти'),
      child: PageFrame(
        // The panel as the menu of the server names it for the organization.
        title: ref.watch(singleTaxPanelTitleProvider) ?? 'Податки й платежі',
        subtitle: '${org.value?.name ?? ''} • ${period.label}',
        actions: const [
          HelpTopicButton(
            topic: PageHelpTopic('fop', anchor: 'звіти'),
            section: 'main',
          ),
        ],
        child: AsyncView(
          value: org,
          onRetry: () => ref.invalidate(organizationsProvider),
          data: (o) => o?.id == null
              ? const EmptyState(
                  icon: Icons.domain_disabled_outlined,
                  message: 'Немає організацій. Створіть організацію.',
                )
              : _FopBody(org: o!.id!, period: period),
        ),
      ),
    );
  }
}

class _FopBody extends ConsumerWidget {
  const _FopBody({required this.org, required this.period});

  final String org;
  final Period period;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final now = WorkingPeriodNotifier.now();
    final date = fopPanelDate(period, now);
    final statusDate = fopStatusDate(period, now);
    final statusKey = (org: org, date: statusDate);
    final status = ref.watch(fopStatusProvider(statusKey));
    final calendarKey = (org: org, year: period.year);
    final calendar = ref.watch(fopCalendarProvider(calendarKey));
    return ListView(
      padding: DsPage.body,
      children: [
        AsyncView<FopStatus>(
          value: status,
          compact: true,
          onRetry: () => ref.invalidate(fopStatusProvider(statusKey)),
          data: (s) => LayoutBuilder(
            builder: (context, box) {
              final limit = s.limit?.limit != null ? s.limit : null;
              final count = limit == null ? 2 : 3;
              double width(int index) =>
                  panelCardWidth(box.maxWidth, count, index: index);
              return Wrap(
                spacing: DsPage.gap,
                runSpacing: DsPage.gap,
                children: [
                  _StatusCard(status: s, width: width(0)),
                  if (limit != null)
                    _LimitCard(
                      limit: limit,
                      date: statusDate,
                      year: period.year,
                      begun: period.year <= now.year,
                      width: width(1),
                    ),
                  _NextCard(
                    calendar: ref.watch(fopOpenCalendarProvider(calendarKey)),
                    today: date,
                    width: width(count - 1),
                    onRetry: () => ref.invalidate(fopCalendarProvider),
                  ),
                ],
              );
            },
          ),
        ),
        const SizedBox(height: DsPage.gap),
        _QuickLinks(
          singleTax: OrgProfile.of(ref.watch(activeOrganizationProvider).value)
              .paysSingleTax,
          entrepreneur:
              OrgProfile.of(ref.watch(activeOrganizationProvider).value).kind ==
              OrgKind.fop,
          // The tax holiday is for groups 1–2 without employees (п. 295.5
          // ПКУ).
          holiday:
              (status.value?.group == 1 || status.value?.group == 2) &&
              !OrgProfile.of(ref.watch(activeOrganizationProvider).value)
                  .flag('hasEmployees'),
        ),
        const SizedBox(height: DsPage.gap),
        SectionTitle('Податковий календар ${period.year} року'),
        Text(
          'Строки — за ПКУ (п. 295.3, 296.2, 49.18) і Законом № 2464-VI '
          '(ст. 9); стан сплати — на сьогодні за даними обліку. '
          '${AppCommands.byInput(context, keys: 'Enter у рядку', touch: 'Торкніться рядка')} — '
          'сплатити податок або відкрити декларації.',
          style: Theme.of(context).textTheme.bodySmall,
        ),
        const SizedBox(height: 8),
        AsyncView<List<FopObligation>>(
          value: calendar,
          compact: true,
          onRetry: () => ref.invalidate(fopCalendarProvider(calendarKey)),
          data: (list) => _CalendarTable(org: org, rows: list, today: date),
        ),
      ],
    );
  }
}

/// The least width of a card of the panel row.
const _panelMinWidth = 320.0;

/// The width of card [index] out of [count] cards in a panel row of width
/// [available]. A row holds as many cards as fit at [_panelMinWidth], and they
/// share its whole width, so a wide window has no empty band (as three fixed
/// 360 px cards would leave). The cards of an incomplete last row share its
/// whole width too: on a tablet held upright, two cards stand in a row and the
/// third takes the whole row under them, not half of it.
double panelCardWidth(double available, int count, {int index = 0}) {
  if (!available.isFinite || available <= 0) return _panelMinWidth;
  final fit = ((available + DsPage.gap) / (_panelMinWidth + DsPage.gap))
      .floor()
      .clamp(1, count);
  final full = count ~/ fit * fit;
  final inRow = index >= full ? count - full : fit;
  return (available - DsPage.gap * (inRow - 1)) / inRow - 0.5;
}

class _StatusCard extends ConsumerWidget {
  const _StatusCard({required this.status, required this.width});

  final FopStatus status;
  final double width;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final s = status;
    // «Ввести статус» is «Створення» of «Податковий статус».
    final create = createDocumentPermit(ref, FopCodes.taxStatus);
    final theme = Theme.of(context);
    return TitledCard(
      width: width,
      key: const Key('fop-status'),
      title: 'Податковий статус',
      icon: Icons.verified_user_outlined,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          if (!s.payer)
            NoticeBanner(
              key: const Key('fop-status-missing'),
              tone: StatusTone.error,
              text:
                  'На ${Fmt.date(s.date)} немає документа «Податковий статус». '
                  'Без нього програма не рахує податків підприємця і ліміту доходу.',
            )
          else ...[
            Text(_capitalize(s.label ?? ''), style: DsText.strong(context)),
            const SizedBox(height: 4),
            Text(
              [
                if (s.validFrom != null) 'з ${Fmt.date(s.validFrom)}',
                s.vatPayer ? 'платник ПДВ' : 'неплатник ПДВ',
                if (s.fixedRate != null)
                  'ставка ${Fmt.amount(s.fixedRate)} грн на місяць',
              ].join(' • '),
              style: theme.textTheme.bodySmall,
            ),
            if (s.fixedRateNote case final note?) ...[
              const SizedBox(height: 8),
              NoticeBanner(
                key: const Key('fop-rate-note'),
                tone: StatusTone.warning,
                text: note,
              ),
            ],
          ],
          const SizedBox(height: 12),
          Wrap(
            spacing: 8,
            runSpacing: 4,
            children: [
              if (s.document case final id?)
                keyedAction(
                  OutlinedButton(
                    key: const Key('fop-status-open'),
                    onPressed: () => context.push(AppRoutes.document(id)),
                    child: const Text('Відкрити документ'),
                  ),
                ),
              Tooltip(
                message: create.reason ?? '',
                child: keyedAction(
                  FilledButton.tonal(
                    key: const Key('fop-status-new'),
                    onPressed: create.isAllowed
                        ? () => context.push(
                            AppRoutes.newDocument(FopCodes.taxStatus),
                          )
                        : null,
                    child: Text(s.payer ? 'Змінити статус' : 'Ввести статус'),
                  ),
                ),
              ),
            ],
          ),
        ],
      ),
    );
  }

  static String _capitalize(String s) =>
      s.isEmpty ? s : '${s[0].toUpperCase()}${s.substring(1)}';
}

/// The tone of a ФОП obligation's state (`fop.obligations` `status`): success
/// if paid or filed, error if overdue, neutral if past, pending or without a
/// status to show, otherwise warning (due soon).
StatusTone fopObligationTone(FopObligationStatus? status) => switch (status) {
  FopObligationStatus.paid || FopObligationStatus.filed => StatusTone.success,
  FopObligationStatus.past ||
  FopObligationStatus.pending ||
  FopObligationStatus.none => StatusTone.neutral,
  FopObligationStatus.overdue => StatusTone.error,
  FopObligationStatus.due || null => StatusTone.warning,
};

/// Share of the limit as a fraction 0…1 for the progress bar.
double limitFraction(FopLimit l) => Fmt.barOfPercent(l.share);

/// What is taxed at the higher rate over the limit: only the excess of the
/// income book (ПКУ п. 292.17, 293.4).
String _excessRate(FopLimit l) => switch ((l.taxedExcess, l.platformIncome)) {
  (null, _?) =>
    'ставка 15 % не застосовується, бо перевищення дає дохід через цифрові '
        'платформи, отриманий не як підприємець (п. 292.17 ПКУ)',
  (final taxed?, _?) =>
    '${Fmt.amount(taxed)} перевищення за книгою доходів оподатковується за '
        'ставкою 15 % (п. 293.4 ПКУ)',
  _ => 'сума перевищення оподатковується за ставкою 15 % (п. 293.4 ПКУ)',
};

class _LimitCard extends StatelessWidget {
  const _LimitCard({
    required this.limit,
    required this.date,
    required this.year,
    required this.begun,
    required this.width,
  });

  final double width;
  final FopLimit limit;
  final String date;
  final int year;

  /// Whether the year of the limit has begun.
  final bool begun;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    final l = limit;
    final f = limitFraction(l);
    final exceeded = l.exceededOn != null;
    final color = exceeded
        ? theme.colorScheme.error
        : (f >= 0.8 ? theme.colorScheme.warning : theme.colorScheme.primary);
    return TitledCard(
      width: width,
      key: const Key('fop-limit'),
      title: 'Ліміт доходу${l.group == null ? '' : ' групи ${l.group}'}',
      icon: Icons.speed_outlined,
      child: Column(
        crossAxisAlignment: CrossAxisAlignment.start,
        children: [
          Text(
            '${Fmt.amount(l.income)} з ${Fmt.amount(l.limit)} '
            '(${Fmt.decimal(l.share ?? '0')} %)',
            key: const Key('fop-limit-text'),
            style: DsText.strong(context),
          ),
          const SizedBox(height: 8),
          LinearProgressIndicator(
            value: f,
            minHeight: 8,
            color: color,
            backgroundColor: theme.colorScheme.surfaceContainerHigh,
          ),
          const SizedBox(height: 4),
          Text(
            '${begun ? 'Дохід з 01.01.$year по ${Fmt.date(date)}' : 'Ліміт $year року, рік ще не почався'}. '
            'Залишок: ${Fmt.amount(l.remaining ?? '0')}.',
            key: const Key('fop-limit-range'),
            style: theme.textTheme.bodySmall,
          ),
          if (l.platformIncome case final platform?)
            Text(
              'У т. ч. через цифрові платформи не як підприємець: '
              '${Fmt.amount(platform)}.',
              key: const Key('fop-limit-platform-income'),
              style: theme.textTheme.bodySmall,
            ),
          if (exceeded) ...[
            const SizedBox(height: 4),
            Text(
              'Ліміт перевищено ${Fmt.date(l.exceededOn)}: ${_excessRate(l)}'
              '${l.transitionOn == null ? '' : '; перехід на іншу групу або загальну систему — з ${Fmt.date(l.transitionOn)} (пп. 298.2.3 ПКУ)'}.',
              key: const Key('fop-limit-exceeded'),
              style: TextStyle(color: theme.colorScheme.error),
            ),
          ] else if (f >= 0.8) ...[
            const SizedBox(height: 4),
            Text(
              'Використано понад 80 % ліміту.',
              style: TextStyle(color: theme.colorScheme.warning),
            ),
          ],
          if (l.platformIncomeNote case final note?) ...[
            const SizedBox(height: 8),
            Text(
              note,
              key: const Key('fop-limit-platform-note'),
              style: theme.textTheme.bodySmall,
            ),
          ],
          const SizedBox(height: 8),
          TextButton(
            onPressed: () => context.push(
              AppRoutes.report(
                FopCodes.limitMonitor,
                params: {'year': year},
                run: true,
              ),
            ),
            child: const Text('Помісячно (звіт «Ліміт доходу»)'),
          ),
        ],
      ),
    );
  }
}

class _NextCard extends StatelessWidget {
  const _NextCard({
    required this.calendar,
    required this.today,
    required this.onRetry,
    required this.width,
  });

  final double width;
  final AsyncValue<List<FopObligation>> calendar;
  final String today;
  final VoidCallback onRetry;

  @override
  Widget build(BuildContext context) {
    final theme = Theme.of(context);
    return TitledCard(
      width: width,
      key: const Key('fop-next'),
      title: 'Найближчі платежі й звіти',
      icon: Icons.event_outlined,
      child: AsyncView<List<FopObligation>>(
        value: calendar,
        compact: true,
        onRetry: onRetry,
        data: (all) {
          final next = upcomingObligations(all, today);
          if (next.isEmpty) {
            return const Text(
              'Несплачених зобов\'язань і неподаних звітів немає.',
            );
          }
          return Column(
            crossAxisAlignment: CrossAxisAlignment.start,
            children: [
              for (final o in next)
                Padding(
                  padding: const EdgeInsets.only(bottom: 6),
                  child: Text(
                    o.upcomingLine,
                    style: o.due.compareTo(today) < 0
                        ? TextStyle(color: theme.colorScheme.error)
                        : null,
                  ),
                ),
            ],
          );
        },
      ),
    );
  }
}

class _QuickLinks extends ConsumerWidget {
  const _QuickLinks({
    required this.singleTax,
    required this.holiday,
    required this.entrepreneur,
  });

  /// The payer is on the single tax: it has the book of income, the
  /// declarations and their XML; a ФОП on the general system has the book of
  /// income and expenses (ПКУ п. 177.10).
  final bool singleTax;

  /// «Податкова відпустка» is offered.
  final bool holiday;

  /// The payer is a ФОП: only he pays ЄСВ «за себе».
  final bool entrepreneur;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    // The page is of a year: its declarations, exemptions and ЄСВ bases of the
    // year, not only those dated in the working month.
    final year = ref.watch(workingPeriodProvider.select((p) => p.year));
    String journal(String type) => AppRoutes.documentJournal(
      type: type,
      from: '$year-01-01',
      to: '$year-12-31',
    );
    // A link that opens a new document is off without «Створення» of its
    // type, with the reason of the server.
    Widget link(
      String key,
      IconData icon,
      String label,
      String location, {
      Permit permit = Permit.allowed,
    }) => Tooltip(
      message: permit.reason ?? '',
      // `action:fop-link-<key>`: a finger (and a script) can reach the link.
      child: keyedAction(
        OutlinedButton.icon(
          key: Key('fop-link-$key'),
          onPressed: permit.isAllowed ? () => context.push(location) : null,
          icon: Icon(icon),
          label: Text(label),
        ),
      ),
    );
    return Wrap(
      spacing: 8,
      runSpacing: 8,
      children: [
        if (singleTax)
          link(
            'income-book',
            Icons.menu_book_outlined,
            'Книга обліку доходів',
            AppRoutes.report(FopCodes.incomeBook, run: true),
          )
        else
          link(
            'income-expense-book',
            Icons.menu_book_outlined,
            'Облік доходів і витрат',
            AppRoutes.report(FopCodes.incomeExpenseBook, run: true),
          ),
        link(
          'income-entry',
          Icons.edit_note,
          'Запис книги доходів вручну',
          AppRoutes.newDocument(FopCodes.incomeEntry),
          permit: createDocumentPermit(ref, FopCodes.incomeEntry),
        ),
        if (singleTax) ...[
          link(
            'declarations',
            Icons.description_outlined,
            'Декларації платника ЄП',
            AppRoutes.documentJournal(type: FopCodes.declaration),
          ),
          link(
            'regforms',
            Icons.code,
            'XML для ДПС',
            AppRoutes.regformsPage(module: 'fop'),
          ),
        ],
        // The deadlines of an employer and of a payer of VAT are only there.
        link(
          'reporting-calendar',
          Icons.event_note_outlined,
          'Усі строки: календар звітності',
          AppRoutes.regformsCalendar,
        ),
        link(
          'settlements',
          Icons.account_balance_outlined,
          'Розрахунки з бюджетом',
          AppRoutes.report(FopCodes.budgetSettlements, run: true),
        ),
        if (holiday)
          link(
            'holiday',
            Icons.beach_access_outlined,
            'Звільнення від сплати ЄП',
            journal(FopCodes.taxHoliday),
          ),
        if (entrepreneur)
          link(
            'esv-base',
            Icons.savings_outlined,
            'База ЄСВ за себе',
            journal(FopCodes.esvBase),
          ),
      ],
    );
  }
}

/// Opens what the line [o] of the calendar asks for: the declarations, or a new
/// payment «Сплата податків і зборів» with the tax and the amount left to pay
/// (the server fills in the rest).
Future<void> openFopObligation(
  BuildContext context,
  WidgetRef ref, {
  required String org,
  required FopObligation o,
}) async {
  if (o.isDeclaration) {
    unawaited(
      context.push(AppRoutes.documentJournal(type: FopCodes.declaration)),
    );
    return;
  }
  final api = ref.read(apiProvider);
  try {
    var doc = await api.docNew(FopCodes.bankPayment, org);
    doc = doc
        .withHeaderValue('operation', BankPaymentOperation.taxPayment.wire)
        .withHeaderValue('tax', o.taxItem);
    if (o.unpaid) doc = doc.withHeaderValue('amount', o.balance);
    doc = await api.docRecalc(doc, changed: const ['operation', 'tax']);
    if (!context.mounted) return;
    unawaited(
      context.push(AppRoutes.newDocument(FopCodes.bankPayment), extra: doc),
    );
  } on Object catch (e) {
    if (context.mounted) showErrorSnack(context, e);
  }
}

class _CalendarTable extends ConsumerWidget {
  const _CalendarTable({
    required this.org,
    required this.rows,
    required this.today,
  });

  final String org;
  final List<FopObligation> rows;
  final String today;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final theme = Theme.of(context);
    return Card(
      margin: EdgeInsets.zero,
      clipBehavior: Clip.antiAlias,
      child: DenseTable<FopObligation>(
        semanticsId: 'fop.calendar',
        key: const Key('fop-calendar'),
        rows: rows,
        maxVisibleRows: 16,
        onActivate: (_, o) =>
            unawaited(openFopObligation(context, ref, org: org, o: o)),
        // On a phone, each line is a card («15.01.2026 · ЄСВ за себе … 3 000,00
        // / IV квартал 2025 · сплачено») instead of a table whose amounts and
        // state would be past the right edge.
        layout: DsBreakpoint.isPhone(MediaQuery.sizeOf(context).width)
            ? GridLayout.cards
            : GridLayout.table,
        emptyText:
            'У цьому році немає періодів податкового статусу: строків '
            'немає.',
        rowTextStyle: (context, o) {
          final tone = obligationTone(o.status);
          return tone == null
              ? null
              : TextStyle(color: theme.colorScheme.toneColor(tone));
        },
        columns: [
          // The key columns are the due date, what, the balance and the state:
          // a phone's card shows them, and a table narrower than its columns
          // keeps them in view; the rest are reached by scrolling.
          GridColumn(
            id: 'due',
            role: ColumnRole.date,
            label: 'Строк',
            value: (o) => Fmt.date(o.due),
            card: RowCardPlace.title,
          ),
          // A tablet held upright keeps «Що» and «Період» readable; the amounts
          // follow by scrolling.
          GridColumn(
            id: 'label',
            label: 'Що',
            value: (o) => o.label,
            flex: 3,
            card: RowCardPlace.title,
          ),
          GridColumn(
            id: 'period',
            role: ColumnRole.date,
            label: 'Період',
            value: (o) => o.period,
            flex: 2,
            card: RowCardPlace.detail,
          ),
          GridColumn(
            id: 'accrued',
            role: ColumnRole.amount,
            label: 'Нараховано',
            value: (o) => o.isDeclaration ? '' : Fmt.amount(o.accrued),
            card: RowCardPlace.hidden,
          ),
          GridColumn(
            id: 'paid',
            role: ColumnRole.amount,
            label: 'Сплачено',
            value: (o) => o.isDeclaration ? '' : Fmt.amount(o.paid),
            card: RowCardPlace.hidden,
          ),
          GridColumn(
            id: 'balance',
            role: ColumnRole.amount,
            label: 'Залишок',
            value: (o) => o.isDeclaration ? '' : Fmt.amount(o.balance),
            card: RowCardPlace.amount,
          ),
          GridColumn(
            id: 'statusLabel',
            role: ColumnRole.code,
            label: 'Стан',
            value: (o) => o.statusLabel,
            card: RowCardPlace.detail,
            builder: (context, o) => Text(
              o.statusLabel,
              style: TextStyle(
                color: theme.colorScheme.toneColor(fopObligationTone(o.status)),
              ),
            ),
          ),
        ],
      ),
    );
  }
}

/// The tone of a row of the calendar: an overdue one in red, a settled or
/// past one muted, an open one plain (`null`).
StatusTone? obligationTone(FopObligationStatus? status) => switch (status) {
  FopObligationStatus.overdue => StatusTone.error,
  FopObligationStatus.paid ||
  FopObligationStatus.filed ||
  FopObligationStatus.past ||
  FopObligationStatus.none => StatusTone.neutral,
  FopObligationStatus.due || FopObligationStatus.pending || null => null,
};
