import 'package:material_ui/material_ui.dart';
import 'package:oblik/module_sdk.dart';

import 'inventory_routes.dart';

/// What the client module `inventory` of `inventory/` adds to the slots of the
/// generic screens (`inventory_module.dart`).
final inventoryContributions = <Contribution>[
  // «Склад набору» of an item card is filled for a goods set only: on the card
  // of any other item it is folded to its tab.
  catalogCard.on(
    itemCatalog,
    const CatalogExtension(foldedWhenEmpty: {'setParts'}),
  ),
  // «Перевірити собівартість», the costing check, is a page opened from the
  // «Склад» page and from «Закриття періоду» (the whole-year processor of the
  // step `inventory.costing_check`).
  processorScreen.on(
    'inventory.costing.check',
    const ProcessorScreen(
      route: InventoryRoutes.costingCheck,
      button: ProcessorButton(
        id: 'costingCheck',
        label: 'Перевірити собівартість',
        icon: Icons.fact_check_outlined,
      ),
    ),
  ),
  // The full recalculation is offered by the same page, after the check.
  processorScreen.on(
    'inventory.costing.recalculate',
    const ProcessorScreen(route: InventoryRoutes.costingCheck),
  ),
];
