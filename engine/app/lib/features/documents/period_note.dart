import 'dart:async';

import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';

import '../../core/format/formatters.dart';
import '../../core/format/period.dart';
import '../../core/period_lock.dart';
import '../../core/routes.dart';
import '../../core/session.dart';
import '../../core/ui/ds/ds.dart';

/// Month names in the genitive case: «Перейти до жовтня 2026».
const monthNamesGenitive = [
  'січня',
  'лютого',
  'березня',
  'квітня',
  'травня',
  'червня',
  'липня',
  'серпня',
  'вересня',
  'жовтня',
  'листопада',
  'грудня',
];

/// `жовтня 2026`.
String periodGenitive(Period p) =>
    '${monthNamesGenitive[p.month - 1]} ${p.year}';

/// Text of [PeriodNote] (without the buttons):
/// «Дата документа 30.10.2026 поза робочим періодом «Грудень 2025» (період
/// закрито до 31.12.2025).» The lock clause appears only when the lock covers
/// (part of) the working period.
String periodNoteText({
  required String date,
  required Period period,
  String? lockDate,
}) {
  final locked =
      lockDate != null &&
      lockDate.isNotEmpty &&
      lockDate.compareTo(period.fromIso) >= 0;
  final lock = locked ? ' (період закрито до ${Fmt.date(lockDate)})' : '';
  return 'Дата документа ${Fmt.date(date)} поза робочим періодом '
      '«${period.label}»$lock.';
}

/// Text of [ClosedDateNote] (without the button).
String closedDateNoteText({required String date, required String lockDate}) =>
    'Місяць закрито: дата заборони змін ${Fmt.date(lockDate)}, тому документ '
    'від ${Fmt.date(date)} не провести. Поставте пізнішу дату або відкрийте '
    'місяць.';

/// Strip above the header of a new document whose date is in a closed month:
/// why «Провести» is off and where the month is reopened. Renders nothing for
/// an open date.
class ClosedDateNote extends StatelessWidget {
  const ClosedDateNote({super.key, required this.date, this.lockDate});

  /// Date of the document, `YYYY-MM-DD`.
  final String date;

  /// Lock date of the organization (`period.lock.get`), if any.
  final String? lockDate;

  @override
  Widget build(BuildContext context) {
    final lock = lockDate;
    final closed = Fmt.parseIso(date) != null && isDateLocked(date, lock);
    return DsAppear(
      child: closed && lock != null
          ? NoticeBanner(
              key: const Key('closed-date-note'),
              tone: StatusTone.warning,
              icon: Icons.lock_clock_outlined,
              strip: true,
              text: closedDateNoteText(date: date, lockDate: lock),
              actions: [
                TextButton(
                  key: const Key('closed-date-note-open'),
                  onPressed: () => unawaited(context.push(AppRoutes.closing)),
                  child: const Text('Перейти до закриття'),
                ),
              ],
            )
          : null,
    );
  }
}

/// Information strip above the header of a document whose date lies outside the
/// working period. This is not an error: the accountant may keep the date, but
/// then the journals and reports of the working period will not show the
/// document.
///
/// «Перейти до …» switches the working period of the top bar to the month of
/// [date] itself (`workingPeriodProvider`) and then calls [onSwitch];
/// «Залишити» calls [onDismiss] (the form hides the strip). Renders nothing if
/// [date] is within [period] or is not a valid date; typing a date outside the
/// period brings the strip in smoothly, and typing it back takes the strip away
/// ([DsAppear]).
class PeriodNote extends ConsumerWidget {
  const PeriodNote({
    super.key,
    required this.date,
    required this.period,
    this.lockDate,
    required this.onSwitch,
    required this.onDismiss,
  });

  /// Date of the document, `YYYY-MM-DD`.
  final String date;

  /// Working period of the top bar.
  final Period period;

  /// Lock date of the organization (`period.lock.get`), if any.
  final String? lockDate;

  final VoidCallback onSwitch;
  final VoidCallback onDismiss;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final day = Fmt.parseIso(date);
    // A closed month is said by [ClosedDateNote].
    final outside =
        day != null &&
        !isDateInPeriod(date, period) &&
        !isDateLocked(date, lockDate);
    return DsAppear(child: outside ? _strip(ref, Period.ofDate(day)) : null);
  }

  Widget _strip(WidgetRef ref, Period target) {
    return NoticeBanner(
      key: const Key('period-note'),
      tone: StatusTone.info,
      icon: Icons.event_note_outlined,
      strip: true,
      text: periodNoteText(date: date, period: period, lockDate: lockDate),
      actions: [
        TextButton(
          key: const Key('period-note-switch'),
          onPressed: () {
            unawaited(ref.read(workingPeriodProvider.notifier).set(target));
            onSwitch();
          },
          child: Text('Перейти до ${periodGenitive(target)}'),
        ),
        TextButton(
          key: const Key('period-note-dismiss'),
          onPressed: onDismiss,
          child: const Text('Залишити'),
        ),
      ],
    );
  }
}
