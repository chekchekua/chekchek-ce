import 'package:material_ui/material_ui.dart';
import 'package:oblik/module_sdk.dart';

import 'tax_object_from_asset.dart';

/// What the client module `localtax` of `localtax/` adds to the slots of the
/// generic screens (`localtax_module.dart`).
final localTaxContributions = <Contribution>[
  // «Об'єкт оподаткування…» of a saved fixed asset: a new object of the
  // property tax filled from the asset.
  catalogCard.on(
    fixedAssetCatalog,
    CatalogExtension(
      actions: (ctx) => [
        if (ctx.item.id case final String asset)
          AppAction(
            id: 'localtax.taxObjectFromAsset',
            label: 'Об\'єкт оподаткування…',
            icon: Icons.account_balance_wallet_outlined,
            run: () => createTaxObject(ctx.context, ctx.ref, asset),
          ),
      ],
    ),
  ),
];
