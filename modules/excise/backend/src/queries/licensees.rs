//! Whether some organization of the database trades in excisable goods wholesale: a database without
//! one sees none of the advice of the module.

use module_sdk_ledger::kinds::Organization;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::{DataTables, Kind};

use crate::extensions::organization::LicenceTables;

/// Whether any organization has a wholesale licence on its card.
pub fn any_wholesaler(ctx: &dyn PostingReads) -> Result<bool> {
    Ok(ctx
        .catalog_items(Organization::CODE, None)?
        .iter()
        .any(|org| !org.data.table_rows(LicenceTables::F.licences).is_empty()))
}
