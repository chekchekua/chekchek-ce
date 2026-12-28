import 'package:oblik/module_sdk.dart';

import 'fop_contributions.dart';
import 'fop_routes.dart';

/// The client part of the backend module `fop` in `fop/`; listed
/// only by `edition/client/lib/modules.dart`.
final fopModule = ClientModule(
  'fop',
  label: 'ФОП і єдиний податок',
  routes: fopRoutes,
  contributes: fopContributions,
);
