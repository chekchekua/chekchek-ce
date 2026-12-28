import 'package:oblik/module_sdk.dart';

import 'bank_contributions.dart';
import 'bank_routes.dart';

/// The client part of the backend module `cash` in `bank/`; listed
/// only by `edition/client/lib/modules.dart`.
final bankModule = ClientModule(
  'cash',
  label: 'Банк і каса',
  routes: bankRoutes,
  contributes: bankContributions,
);
