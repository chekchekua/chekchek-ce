import 'package:go_router/go_router.dart';
import 'package:oblik/module_sdk.dart';

import 'bank_page/bank_page.dart';

/// Locations of the «Банк і каса» pages.
abstract final class BankRoutes {
  static const root = '/bank';
}

/// Routes of the bank feature (add sub-routes under this entry).
final bankRoutes = <RouteBase>[
  GoRoute(
    path: BankRoutes.root,
    pageBuilder: (context, state) => const MenuPage(child: BankPage()),
  ),
];
