//! The kinds of product of наказ Мінфіну від 22.12.2025 № 641, розділ I of «Коди, одиниці виміру та
//! види продукції», from the data file `data/product_kinds.json`: those a wholesaler trades in. The
//! spirits measured in decalitres of pure alcohol (codes 01–15) and raw tobacco plants (91) are not
//! there. The first month of the form is February 2026.

use module_sdk_ledger::ModuleBuilder;
use module_sdk_ledger::app::Seed;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::seeding::ensure_catalog_item;
use module_sdk_ledger::typed::{Body, Kind, Ref};
use serde::Deserialize;

use crate::domain::volume::VolumeUnit;
use crate::model::catalogs::{ProductKind, ProductKindData};

/// A kind of the data file.
#[derive(Deserialize)]
struct Listed {
    code: String,
    name: String,
    /// The code of [`VolumeUnit`].
    unit: String,
    uktzed: String,
    general: Option<String>,
}

/// The data file: the list and the day it is in force from.
#[derive(Deserialize)]
struct List {
    #[serde(rename = "validFrom")]
    valid_from: Date,
    kinds: Vec<Listed>,
}

fn list() -> Result<List> {
    serde_json::from_str(include_str!("../../data/product_kinds.json"))
        .map_err(|e| Error::internal(format!("data/product_kinds.json: {e}")))
}

/// Registers the seed and its codes.
pub(crate) fn register(m: &mut ModuleBuilder<'_>) {
    // A file that cannot be read stops the seed below with its error.
    if let Ok(list) = list() {
        let codes = list.kinds.iter().map(|kind| kind.code.as_str());
        m.predefined(ProductKind::CODE, codes);
    }
    m.seed(Seed::run("excise.product_kinds", seed));
}

/// Creates the kinds that are not there yet, a general kind before the kinds it includes.
fn seed(ctx: &mut WriteCtx<'_>) -> Result<()> {
    let list = list()?;
    for kind in list.kinds {
        let unit = VolumeUnit::parse(&kind.unit).ok_or_else(|| {
            Error::internal(format!(
                "одиниці {} виду продукції {} немає",
                kind.unit, kind.code
            ))
        })?;
        let f = ProductKindData::F;
        let mut data = Body::new()
            .set(f.unit, unit)
            .set(f.uktzed_codes, kind.uktzed)
            .set(f.valid_from, list.valid_from);
        if let Some(code) = kind.general {
            let general = ctx.catalog_by_code(ProductKind::CODE, &code)?;
            let general = general.ok_or_else(|| {
                Error::internal(format!("загального виду продукції {code} немає в переліку"))
            })?;
            data = data.set(f.general_kind, Ref::new(general.id));
        }
        ensure_catalog_item(ctx, ProductKind::CODE, &kind.code, &kind.name, data.into())?;
    }
    Ok(())
}
