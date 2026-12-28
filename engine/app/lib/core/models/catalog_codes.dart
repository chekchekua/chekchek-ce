/// The codes of the core's catalogs that the client itself names: a module adds
/// to the card of one of them (`catalogCard.on(fixedAssetCatalog, …)`) or opens
/// it. The catalog of organizations is `organizationCatalog`
/// (`core/session.dart`).
library;

/// The catalog of counterparties.
const counterpartyCatalog = 'counterparty';

/// The catalog of contracts, subordinate to a counterparty.
const contractCatalog = 'contract';

/// The catalog of currencies.
const currencyCatalog = 'currency';

/// The catalog of fixed assets (of the core; `assets` and `localtax` add
/// to its card).
const fixedAssetCatalog = 'fixed_asset';

/// The catalog of items (goods, materials, services).
const itemCatalog = 'item';

/// The catalog of the objects of the analytics types with an own list: the cost
/// objects are among them.
const analyticObjectCatalog = 'analytic_object';
