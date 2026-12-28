//! Extends the core card `position` (`module_sdk_ledger::people`) with the profession of classifier
//! ДК 003:2010 before «Код за Класифікатором професій» ([`PositionProfession`]: the code is derived
//! from the profession, `ModuleBuilder::derive_field`, and must match it, `GUARDS`), and with the
//! personnel data of the staffing table at the end of the card ([`PositionHr`]). The fields and the
//! rules are in `crate::hr::model::catalogs::position`.

use module_sdk_ledger::extension::{
    Anchor, Checks, Draft, ExtDecl, Extension, Of, Phase, Read, TargetField,
};
use module_sdk_ledger::people::position::{Position, PositionData};
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::NoTables;

use crate::hr::model::catalogs::position::{
    PositionHr, PositionProfession, position_errors, position_warnings,
};

/// The profession before the code of the core card: an error on a code that differs from it, a
/// warning without a profession (the code itself is derived from it, [`super::register_cards`]).
impl Extension for PositionProfession {
    type On = Of<Position>;
    type Fields = Self;
    type Tables = NoTables;
    const ANCHOR: Anchor = Anchor::Before(PositionData::F.classifier_code.name());
    /// The code must be the code of the profession.
    const GUARDS: &'static [TargetField<Of<Position>>] =
        &[TargetField::owner(PositionData::F.classifier_code)];

    /// The positions in «Кадри».
    fn declare(d: &mut ExtDecl<'_, Self>) {
        d.place(Placement::new("hr", "catalogs", 20));
    }

    fn check(
        r: &dyn module_sdk_ledger::BoundedReads,
        on: &Read<Self>,
        _ext: &Draft<Self>,
        phase: Phase,
        out: &mut Checks<Self>,
    ) -> Result<()> {
        match phase {
            Phase::Commit => position_errors(r, &on.item, out),
            Phase::Edit => position_warnings(&on.item, out),
            Phase::Withdraw => Ok(()),
        }
    }
}

/// The norms of the staffing table, at the end of the card.
impl Extension for PositionHr {
    type On = Of<Position>;
    type Fields = Self;
    type Tables = NoTables;
}
