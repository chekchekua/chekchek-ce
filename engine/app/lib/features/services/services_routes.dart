import 'package:flutter/foundation.dart';
import 'package:go_router/go_router.dart';

import '../../core/routes.dart';
import '../../core/ui/page_transition/page_transition.dart';
import 'services_page/service_card_page/service_card_page.dart';
import 'services_page/services_page.dart';

/// `/admin/services`: the connected services; `/admin/services/<код>`: the card
/// of one, with «←» to the list.
final servicesRoutes = <RouteBase>[
  GoRoute(
    path: AppRoutes.connectedServices,
    pageBuilder: (context, state) =>
        MenuPage(key: state.pageKey, child: const ServicesPage()),
    routes: [
      GoRoute(
        path: ':code',
        builder: (context, state) {
          final code = state.pathParameters['code']!;
          return ServiceCardPage(key: ValueKey('service:$code'), code: code);
        },
      ),
    ],
  ),
];
