import 'package:oblik/module_sdk.dart';

import 'payroll_contributions.dart';
import 'payroll_routes.dart';

/// The client part of the backend module `payroll` in `payroll/`; listed
/// only by `edition/client/lib/modules.dart`.
final payrollModule = ClientModule(
  'payroll',
  label: 'Зарплата і кадри',
  routes: payrollRoutes,
  contributes: payrollContributions,
);
