import 'package:go_router/go_router.dart';
import 'package:material_ui/material_ui.dart';
import 'package:oblik/module_sdk.dart';

import 'retail_page/retail_page.dart';

/// Locations of the pages of «Роздрібна торгівля».
abstract final class RetailRoutes {
  static const root = '/retail';
}

/// `/retail?tab=import|journal` (the processor `retail.import` of
/// mod-retail routes here).
final retailRoutes = <RouteBase>[
  GoRoute(
    path: RetailRoutes.root,
    pageBuilder: (context, state) {
      final tab = RetailTab.parse(state.uri.queryParameters['tab']);
      return MenuPage(
        key: state.pageKey,
        child: RetailPage(key: ValueKey(tab), initialTab: tab),
      );
    },
  ),
];
