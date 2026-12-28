import 'package:oblik/module_sdk.dart';

import 'assets_contributions.dart';
import 'assets_routes.dart';

/// The client part of the backend module `assets` in `engine/app/assets/`; listed
/// only by `edition/client/lib/modules.dart`.
final assetsModule = ClientModule(
  'assets',
  label: 'Необоротні активи',
  routes: assetsRoutes,
  contributes: assetsContributions,
);
