import 'package:oblik/module_sdk.dart';

import 'inventory_contributions.dart';
import 'inventory_routes.dart';

/// The client part of the backend module `inventory` in `inventory/`; listed
/// only by `edition/client/lib/modules.dart`.
final inventoryModule = ClientModule(
  'inventory',
  label: 'Склад і собівартість',
  routes: inventoryRoutes,
  contributes: inventoryContributions,
);
