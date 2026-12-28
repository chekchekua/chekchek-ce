import 'package:oblik/module_sdk.dart';

import 'trade_contributions.dart';

/// The client part of the backend module `trade` in `trade/`; listed
/// only by `edition/client/lib/modules.dart`.
final tradeModule = ClientModule(
  'trade',
  label: 'Продаж і закупівля',
  contributes: tradeContributions,
);
