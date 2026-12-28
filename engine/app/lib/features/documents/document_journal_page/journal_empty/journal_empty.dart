import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:material_ui/material_ui.dart';

import '../../../../core/format/formatters.dart';
import '../../../../core/providers.dart';
import '../../../../core/reload_on_changes.dart';
import '../../../../core/session.dart';
import '../../../../core/ui/async_view/async_view.dart' show EmptyState;
import '../../../../core/ui/ds/ds.dart';
import '../journal_rows.dart';

/// The documents that the filter of an empty journal leaves out by its dates
/// alone: [before] of them earlier than the dates (from [earliest]) and [after]
/// later (up to [latest]).
class JournalOutside {
  const JournalOutside({
    this.before = 0,
    this.after = 0,
    this.earliest,
    this.latest,
  });

  final int before;
  final int after;
  final String? earliest;
  final String? latest;

  int get count => before + after;

  /// The parts of «Є в інші дати: …».
  String get text => [
    if (before > 0) 'раніше — $before (з ${Fmt.date(earliest)})',
    if (after > 0) 'пізніше — $after (до ${Fmt.date(latest)})',
  ].join(', ');
}

/// [JournalOutside] of a query whose journal is empty: two `doc.list` calls of
/// one row each, the earliest document before the dates and the latest after
/// them, with the other filters of the query as they are.
final journalOutsideProvider = FutureProvider.autoDispose
    .family<JournalOutside, JournalQuery>((ref, query) async {
      if (Fmt.parseIso(query.from) == null || Fmt.parseIso(query.to) == null) {
        return const JournalOutside();
      }
      reloadOnChanges(ref, (c) => c.isDocument);
      final org = await ref.watch(activeOrganizationFutureProvider);
      final api = ref.watch(apiProvider);
      Future<({int total, String? date})> edge({
        String? from,
        String? to,
      }) async {
        final page = await api.docList(
          org: org?.id,
          types: query.type != null ? [query.type!] : query.types?.split(','),
          from: from,
          to: to,
          status: query.status,
          includeDeleted: query.includeDeleted,
          search: query.search,
          limit: 1,
          ascending: from == null,
        );
        return (total: page.total, date: page.items.firstOrNull?.date);
      }

      final (before, after) = await (
        edge(to: Fmt.shiftIso(query.from, -1)),
        edge(from: Fmt.shiftIso(query.to, 1)),
      ).wait;
      return JournalOutside(
        before: before.total,
        after: after.total,
        earliest: before.date,
        latest: after.date,
      );
    });

/// The empty journal: what the filter was and, when the same filter has
/// documents on other dates, how many and since when, with «Показати їх»
/// ([onWiden]). A journal opened from the menu or a link stands on the working
/// period, and an empty month must not look like an empty base.
class JournalEmpty extends ConsumerWidget {
  const JournalEmpty({super.key, required this.query, required this.onWiden});

  final JournalQuery query;
  final void Function(String from, String to) onWiden;

  @override
  Widget build(BuildContext context, WidgetRef ref) {
    final outside = ref.watch(journalOutsideProvider(query)).value;
    final found = outside != null && outside.count > 0 ? outside : null;
    return EmptyState(
      dense: true,
      message: [
        'Документів за відбором '
            '${Fmt.date(query.from)}–${Fmt.date(query.to)} немає.',
        if (found != null) 'Є в інші дати: ${found.text}.',
      ].join('\n'),
      action: found == null
          ? null
          : keyedAction(
              OutlinedButton(
                key: const Key('journal-empty-show'),
                onPressed: () => onWiden(
                  found.before > 0 ? found.earliest! : query.from,
                  found.after > 0 ? found.latest! : query.to,
                ),
                child: const Text('Показати їх'),
              ),
            ),
    );
  }
}
