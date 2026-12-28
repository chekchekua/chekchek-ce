import 'package:flutter_riverpod/flutter_riverpod.dart';
import 'package:oblik/module_sdk.dart';

import 'statements_server.g.dart';

export 'statements_server.g.dart';

final statementsServerProvider = Provider<StatementsServer>(
  (ref) => StatementsServer(ref.watch(rpcProvider)),
);

typedef StatementsKey = ({String org, String to});

final statementsPackageProvider = FutureProvider.autoDispose
    .family<StatementsPackage, StatementsKey>((ref, key) {
      keepForSession(ref);
      // Documents, closing and the statements' own changes refresh the set.
      reloadOnChanges(ref, (_) => true);
      return ref
          .watch(statementsServerProvider)
          .packageGet(org: key.org, to: CalendarDate.parse(key.to));
    });

typedef StatementsYearKey = ({String org, int year});

final statementRunsProvider = FutureProvider.autoDispose
    .family<List<StatementsRun>, StatementsYearKey>((ref, key) async {
      keepForSession(ref);
      final answer = await ref
          .watch(statementsServerProvider)
          .approvalList(org: key.org, year: key.year);
      return answer.runs;
    });

final comparativesProvider = FutureProvider.autoDispose
    .family<List<StatementsComparative>, StatementsYearKey>((ref, key) {
      keepForSession(ref);
      return ref
          .watch(statementsServerProvider)
          .comparativesGet(org: key.org, year: key.year);
    });
