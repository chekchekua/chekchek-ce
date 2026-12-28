//! `fuel.tank.create {org, id}` — the command «Створити бак» of the vehicle card (a command of a
//! catalog card: `{org, id}`, `id` is the vehicle): creates the place «Бак <держномер>» of kind
//! «Бак ТЗ» and links it to the vehicle card. A vehicle that already has a tank gets error 1006.

use module_sdk_ledger::access::CatAction;
use module_sdk_ledger::core_catalogs::Vehicle;
use module_sdk_ledger::prelude::*;
use module_sdk_ledger::typed::Ref;
use module_sdk_ledger::usecase::Access;
use module_sdk_ledger::usecase::{DryRun, ErrorCode};

use crate::model::tank::{self, CreatedTank};

module_sdk_ledger::input! {
    #[derive(Debug)]
    pub struct CreateTankInput {
        org: ["required", "uuid"],
        id: ["required", "uuid"],
    }
}

pub struct TankCreate;

impl Command for TankCreate {
    const NAME: &'static str = super::TANK_CREATE;
    /// Creates the place «Бак ТЗ» and links it to the card of the vehicle: needs `EDIT` on the
    /// vehicle cards (a catalog of the core).
    const ACCESS: Access = Access::cat::<Vehicle>(CatAction::Edit);
    const DESCRIPTION: &'static str =
        "Створити бак ТЗ — склад виду «Бак ТЗ» — і прив'язати його до картки ТЗ";
    const LABELS: &'static [(&'static str, &'static str)] = &[("id", "Транспортний засіб")];
    const AUDIT_KIND: Option<module_sdk_ledger::audit::AuditKind> =
        Some(module_sdk_ledger::audit::AuditKind::Catalog);
    /// No such organization or vehicle (1004); fuel is not kept for the vehicle or it already has
    /// a tank (1006).
    const ERRORS: &'static [ErrorCode] = &[ErrorCode::NotFound, ErrorCode::Business];
    /// It creates a place of the catalog «Склади» and changes the card of the vehicle.
    const EFFECT: WriteEffect = WriteEffect::Data;
    const DRY_RUN: DryRun = DryRun::Person;
    type Input = CreateTankInput;
    /// The receipt: the new place «Бак ТЗ».
    type Output = Id;

    fn result_schema() -> Option<Value> {
        module_sdk_ledger::usecase::result_schema_of::<CreatedTank>()
    }

    fn execute(&self, input: CreateTankInput, ctx: &mut WriteCtx<'_>) -> Result<Id> {
        tank::create_tank(ctx, &input.org, Ref::new(*input.id)).map(|t| t.id)
    }

    /// The tank and its name, read from the catalog after the commit.
    fn respond(&self, done: &Id, ctx: &dyn InteractiveReads) -> Result<Value> {
        let tank = ctx.catalog_item(done)?;
        Ok(serde_json::to_value(CreatedTank {
            id: tank.id,
            name: tank.name,
        })?)
    }

    fn audit_title(&self, _input: &CreateTankInput) -> Option<String> {
        Some("Створення бака транспортного засобу".into())
    }
}
