//! The tables of the external services, new after the release of the epoch (migration
//! `engine_e9_003`, [`crate::platform::schema::MIGRATIONS`]).

use store::table;
use store::table::Table;

use super::defs::TargetKind;

/// The registered external services ([`super::service`]). The name of a service and whether it is
/// on are those of its user (`pri_core_users`), so they are not repeated here. `webhook_secret` is
/// sealed by the server (the key is not in the database). The delivery of the events fails since
/// `webhook_failing_since` and stopped at `webhook_stopped_at`; the place of the service in the log
/// of events and its repeated attempts are those of its consumer of the log.
pub const SERVICES: Table = table! {
    tier: System, owner: core, entity: services,
    columns: {
        code: Text [pk],
        user_id: Text [references(pri_core_users(id))],
        contract: Text,
        webhook_url: Text [null],
        webhook_secret: Text [null],
        webhook_failing_since: Text [null],
        webhook_stopped_at: Text [null],
        created_at: Text,
        updated_at: Text,
    },
    indexes: [
        ix("user", &["user_id"]).unique(),
    ],
    writer: Service,
};

/// The fields and actions a service declared for one document type or catalog ([`super::defs`]):
/// `body` is the declaration as JSON in the format `format` ([`super::defs::FORMAT`]), `version`
/// grows with every change of it.
pub const EXT_DEFS: Table = table! {
    tier: System, owner: core, entity: ext_defs,
    columns: {
        service: Text [references(sys_core_services(code))],
        target_kind: Text [open_codes(TargetKind)],
        target: Text,
        version: Integer,
        format: Integer,
        body: Text,
        updated_at: Text,
    },
    primary_key: [service, target_kind, target],
    indexes: [
        ix("target", &["target_kind", "target"]),
    ],
    writer: Service,
};
