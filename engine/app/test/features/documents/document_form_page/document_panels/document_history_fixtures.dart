// The versions of an invoice changed by several users.
import 'package:oblik/core/json.dart';

import '../../../../support/fake_rpc.dart';
import '../../../../support/fixtures.dart';
import '../../../../support/fixtures_auth.dart';
import '../../../../support/fixtures_history.dart';

/// The form holds version 5 (Анна saved after the re-posting).
final panelVersions = <JsonMap>[
  ...historyVersionsJson,
  {
    'version': 5,
    'action': 'SAVE',
    'actionLabel': 'Записано',
    'status': 'POSTED',
    'changedAt': '2026-04-01T10:00:00Z',
    'user': {'id': annaId, 'name': 'Анна Коваль'},
    'summary': {'fields': 1},
  },
];

FakeRpc versionedRpc({int version = 5}) => standardRpc()
  ..onValue('doc.get', {...invoiceJson(status: 'POSTED'), 'version': version})
  ..onValue('doc.movements.get', movementsJson)
  ..onValue('links.get', relatedJson)
  ..onValue('doc.version.list', panelVersions)
  ..onValue('doc.version.get', invoiceJson())
  ..onValue('doc.version.diff', docDiffJson())
  ..on('doc.save', (p) {
    final doc = recalcInvoice(asJsonMap(p['doc']));
    return {...doc, 'version': ((doc['version'] as int?) ?? 0) + 1};
  });
