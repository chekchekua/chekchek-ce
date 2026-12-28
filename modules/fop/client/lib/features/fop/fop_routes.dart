import 'package:go_router/go_router.dart';
import 'package:oblik/module_sdk.dart';

import 'fop_page/fop_page.dart';

/// Locations of the «Панель ФОП» pages.
abstract final class FopRoutes {
  static const root = '/fop';
}

/// `/fop` — «Панель ФОП».
final fopRoutes = <RouteBase>[
  GoRoute(
    path: FopRoutes.root,
    pageBuilder: (context, state) =>
        MenuPage(key: state.pageKey, child: const FopPage()),
  ),
];
