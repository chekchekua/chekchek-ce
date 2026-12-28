import 'package:go_router/go_router.dart';

import 'package:material_ui/material_ui.dart';
import 'package:oblik/module_sdk.dart';

import 'production_page/production_page.dart';

/// Locations of the pages of «Виробництво».
abstract final class ProductionRoutes {
  static const root = '/production';
}

/// `/production?tab=inventory.costing|planned|articles|divisions` (the processors
/// `production.costArticle.list` and `production.divisionSettings.get` of
/// mod-production route here).
final productionRoutes = <RouteBase>[
  GoRoute(
    path: ProductionRoutes.root,
    // A part that writes typed data asks before the page is left
    // (`UnsavedGuard`), whether through the side menu, Ctrl+K, Alt+digit, «←»
    // or the browser.
    onExit: LeaveGuards.onExit,
    pageBuilder: (context, state) {
      final tab = ProductionTab.parse(state.uri.queryParameters['tab']);
      return MenuPage(
        key: state.pageKey,
        child: ProductionPage(key: ValueKey(tab), initialTab: tab),
      );
    },
  ),
];
