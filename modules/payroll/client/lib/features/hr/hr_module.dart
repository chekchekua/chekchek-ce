import 'package:oblik/module_sdk.dart';

import 'hr_contributions.dart';
import 'hr_routes.dart';

/// The client part of the backend module `payroll` in `hr/`; listed
/// only by `edition/client/lib/modules.dart`.
final hrModule = ClientModule(
  'payroll',
  label: 'Зарплата і кадри',
  routes: hrRoutes,
  contributes: hrContributions,
);
