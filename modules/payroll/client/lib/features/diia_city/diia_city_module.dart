import 'package:oblik/module_sdk.dart';

import 'diia_city_contributions.dart';
import 'diia_city_routes.dart';

/// The client part of the backend module `payroll` in `diia_city/`; listed
/// only by `edition/client/lib/modules.dart`.
final diiaCityModule = ClientModule(
  'payroll',
  label: 'Зарплата і кадри',
  routes: diiaCityRoutes,
  contributes: diiaCityContributions,
);
