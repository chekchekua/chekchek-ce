// A fake server of the terms of a cost object: the prices, the revenue
// recognition methods and the estimates with their dates, and the register of
// the methods with their labels. All data is made up.
import 'package:oblik/core/json.dart';

import '../../support/fake_rpc.dart';
import '../../support/fixtures.dart';

const termsOrg = orgId;
const termsObject = '0192f000-0000-7000-8000-0000000c0001';

final _methodsRegister = <JsonMap>[
  {
    'code': 'cost_object_revenue_methods',
    'label': 'Спосіб визнання доходу',
    'orgScoped': true,
    'dims': <Object?>[],
    'values': [
      {
        'name': 'revenueMethod',
        'label': 'Спосіб визнання доходу',
        'kind': 'ENUM',
        'enumValues': [
          {'value': 'BY_ACTS', 'label': 'За актами'},
          {'value': 'STAGE_OF_COMPLETION', 'label': 'За ступенем завершеності'},
          {'value': 'HOURLY', 'label': 'За відпрацьованими годинами'},
        ],
      },
      {'name': 'hourPrice', 'label': 'Ціна години без ПДВ', 'kind': 'AMOUNT'},
    ],
  },
];

/// The server with the given records; the methods `*.set` add to them.
FakeRpc costObjectTermsRpc({
  List<JsonMap> prices = const [],
  List<JsonMap> methods = const [],
  List<JsonMap> estimates = const [],
}) {
  final p = [...prices];
  final m = [...methods];
  final e = [...estimates];
  JsonMap record(JsonMap params) => {...params}
    ..remove('org')
    ..remove('costObject');
  final rpc = standardRpc()
    ..onValue('meta.infoRegisters', _methodsRegister)
    ..onValue('ui.prefs.get', const <String, Object?>{})
    ..on('ui.prefs.set', (_) => null)
    ..on('analytics.price.list', (_) => {'records': p})
    ..on('analytics.revenueMethod.list', (_) => {'methods': m, 'estimates': e});
  void onSet(String method, List<JsonMap> to) => rpc.on(method, (params) {
    final r = record(params);
    to
      ..removeWhere((x) => x['validFrom'] == r['validFrom'])
      ..add(r);
    return null;
  });
  onSet('analytics.price.set', p);
  onSet('analytics.revenueMethod.set', m);
  onSet('analytics.estimate.set', e);
  return rpc;
}
