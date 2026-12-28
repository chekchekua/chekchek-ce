import 'package:oblik/module_sdk.dart';

import 'retail_contributions.dart';
import 'retail_routes.dart';

/// The client part of the backend module `retail` in `retail/`; listed
/// only by `edition/client/lib/modules.dart`.
final retailModule = ClientModule(
  'retail',
  label: 'Роздрібна торгівля',
  routes: retailRoutes,
  contributes: retailContributions,
);
