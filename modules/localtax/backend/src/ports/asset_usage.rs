//! The consumer side of the port `module_sdk_ledger::ports::AssetUsage` (provider — `mod-assets`):
//! when the fixed asset an object of taxation is kept as left the books.

use module_sdk_ledger::assets::FixedAsset;
use module_sdk_ledger::ports::AssetUsage;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;

/// The disposal date of `org`'s `asset` as of `at`; `None` if it is in use, was never disposed of,
/// or the application has no provider of the port (no fixed assets).
pub fn disposed_on(
    ctx: &ReadCtx<'_>,
    org: &Id,
    asset: Ref<FixedAsset>,
    at: MomentBound,
) -> Result<Option<Date>> {
    match ctx.port::<dyn AssetUsage>() {
        Some(port) => Ok(port.state(ctx, org, asset, at)?.disposed_on),
        None => Ok(None),
    }
}
