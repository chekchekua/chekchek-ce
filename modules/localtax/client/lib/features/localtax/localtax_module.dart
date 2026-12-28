import 'package:oblik/module_sdk.dart';

import 'localtax_contributions.dart';
import 'localtax_routes.dart';

/// The client part of the backend module `localtax` in `localtax/`; listed
/// only by `edition/client/lib/modules.dart`.
final localTaxModule = ClientModule(
  'localtax',
  label: 'Місцеві податки',
  routes: localTaxRoutes,
  contributes: localTaxContributions,
);
