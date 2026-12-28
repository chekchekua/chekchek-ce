import 'package:oblik/module_sdk.dart';

import 'fuel_contributions.dart';

/// The client part of the backend module `fuel` in `fuel/`; listed
/// only by `edition/client/lib/modules.dart`.
final fuelModule = ClientModule(
  'fuel',
  label: 'Транспорт і ПММ',
  contributes: fuelContributions,
);
