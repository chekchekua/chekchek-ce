//! The signal «Модуль не підключено»: the database has the data of a module that this build lacks
//! ([`super::absent`]). The «Потребує уваги» panel on «Головне» names every such module with the
//! version the database was last opened with, so the administrator knows which build to open the
//! database in.

use crate::error::{Error, Result};
use crate::platform::access::{Perm, ProcAction};
use crate::platform::api::target::{Settings, Target};
use crate::platform::closing::Severity;
use crate::platform::meta::sections::Section;
use crate::review::{ReviewCtx, SignalMeta, SignalScope, SignalSource, SignalValue};

/// The code of the signal.
pub const MODULES_ABSENT: &str = "engine.modules_absent";

/// Its position on «Головне»: just before the missing reference data.
const ORDER: u32 = 89;

/// Who sees it: the administrator of the database («Ця база»).
const SUBJECTS: &[Perm] = &[Perm::processor("admin.bases", ProcAction::View)];

/// The signal «Модуль не підключено».
pub struct ModulesAbsent;

impl SignalSource for ModulesAbsent {
    fn meta(&self) -> SignalMeta {
        SignalMeta::new(
            MODULES_ABSENT,
            "Модуль не підключено",
            "База містить дані модулів, яких немає в цій збірці програми. Документи й довідники \
             такого модуля лише для читання, проводки й рухи лишаються в обліку, а місяці з його \
             рухами не закрити й не відкрити. Відкрийте базу збіркою з цим модулем: усі дані \
             збережено",
            SUBJECTS,
        )
        .place(Section::Main, ORDER)
        .today()
    }

    fn count(&self, ctx: &ReviewCtx<'_>, _scope: &SignalScope) -> Result<SignalValue> {
        let read = ctx.read();
        let absent = super::absent(read.conn(), read.app())?;
        let names: Vec<String> = absent.iter().map(super::AbsentModule::named).collect();
        let text = if names.is_empty() {
            String::new()
        } else {
            format!("Не підключено: {}", names.join(", "))
        };
        Ok(SignalValue::new(
            u32::try_from(names.len()).map_err(Error::internal)?,
            text,
            Severity::Warning,
            Target::Settings(Settings::General),
        ))
    }
}
