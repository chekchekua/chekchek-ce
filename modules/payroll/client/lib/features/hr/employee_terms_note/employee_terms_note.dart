import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/module_sdk.dart';

import '../hr_api.dart';
import '../personal_file_page/personal_file_page.dart';

/// The fields of an employee's card and, once a «Кадрове переведення» in force
/// has changed the division, the position or the salary, one line above them
/// with the terms in force and the order: the card keeps the terms from before
/// the first transfer. The fields keep their state when the line appears. A
/// user without the right to the personal file sees the fields alone.
class EmployeeTermsNote extends ConsumerStatefulWidget {
  const EmployeeTermsNote({super.key, required this.ctx, required this.fields});

  final CatalogFormContext ctx;
  final Widget fields;

  @override
  ConsumerState<EmployeeTermsNote> createState() => _EmployeeTermsNoteState();
}

class _EmployeeTermsNoteState extends ConsumerState<EmployeeTermsNote> {
  final _fields = GlobalKey(debugLabel: 'employee-fields');

  @override
  Widget build(BuildContext context) {
    final fields = KeyedSubtree(key: _fields, child: widget.fields);
    final (id, org) = (widget.ctx.item.id, widget.ctx.org);
    if (id == null || org == null) return fields;

    final today = ref.watch(businessTodayProvider);
    final card = ref
        .watch(personalCardProvider((org: org, employee: id, date: today)))
        .value;
    final text = card == null
        ? null
        : employeeTermsText(card, widget.ctx.item.data, today: today);
    if (text == null) return fields;

    return Column(
      crossAxisAlignment: CrossAxisAlignment.stretch,
      children: [
        NoticeBanner(tone: StatusTone.info, dense: true, text: text),
        Expanded(child: fields),
      ],
    );
  }
}

/// The line about the terms in force [today] that differ from [data], the
/// fields of the card; `null` if no transfer is in force or nothing differs.
String? employeeTermsText(
  PersonalCard card,
  JsonMap data, {
  required String today,
}) {
  final terms = card.terms;
  final transfer = _lastTransfer(card.history, today);
  if (terms == null || transfer == null) return null;

  final read = JsonReader(terms);
  final now = [
    if (terms['division'] != data['division'])
      'підрозділ «${read.stringOr(r'division$', '—')}»',
    if (terms['position'] != data['position'])
      'посада «${read.stringOr(r'position$', '—')}»',
    if (!_sameAmount(terms['salary'], data['salary']))
      'оклад ${Fmt.amount(terms['salary'])}',
  ];
  if (now.isEmpty) return null;

  return 'З ${Fmt.date(transfer.effectiveDate)} діють інші умови: '
      '${now.join(', ')} (кадрове переведення ${transfer.number}). '
      'У картці — умови до першого переведення.';
}

HrEvent? _lastTransfer(List<HrEvent> history, String today) {
  HrEvent? last;
  for (final e in history) {
    final from = e.effectiveDate;
    if (e.event != HrEventKind.transfer || from == null) continue;
    if (from.compareTo(today) > 0) continue;
    if (last == null || from.compareTo(last.effectiveDate!) >= 0) last = e;
  }
  return last;
}

bool _sameAmount(Object? a, Object? b) => Fmt.amount(a) == Fmt.amount(b);
