//! Step 6 of a call: what the server adds to the response of an engine method and takes out of it.

use engine::App;
use serde_json::{Map, Value, json};

use crate::auth::{SINGLE_BASE, SessionInfo};
use crate::services::Services;

use super::features::Completion;
use super::{Dispatch, features, hides_from};

/// Step 6: what the server adds to the response of an engine method (see the [`Completion`] table).
/// `rpc.discover` needs nothing here: the OpenRPC document already lists the server-level methods,
/// each with the modes it exists in (`x-serverModes`, `crate::api`).
pub(super) fn complete(
    d: &Dispatch<'_>,
    completion: Completion,
    who: Option<&SessionInfo>,
    response: &mut Option<Value>,
) {
    let (sv, app_mode) = (d.sv, d.sv.is_app_mode());
    match completion {
        Completion::SystemInfo => {
            let Some(Value::Object(resp)) = response.as_mut() else {
                return;
            };
            let Some(Value::Object(outer)) = resp.get_mut("result") else {
                return;
            };
            // The conditional form of the artifact (`{etag, value}`): the server's additions go
            // into the value; «not modified» is left as it is.
            let result = if outer.contains_key("etag") {
                match outer.get_mut("value") {
                    Some(Value::Object(value)) => value,
                    Some(
                        Value::Null
                        | Value::Bool(_)
                        | Value::Number(_)
                        | Value::String(_)
                        | Value::Array(_),
                    )
                    | None => return,
                }
            } else {
                outer
            };
            augment_program(result, sv.bug_reports().as_deref());
            // A single database (`serve --db`) is the profile `single` regardless of what the
            // process was told.
            let profile = if app_mode {
                sv.server().profile
            } else {
                crate::profile::ServerProfile::Single
            };
            result.insert("mode".into(), json!(profile.info_mode()));
            if app_mode {
                let here = d.caller.is_local() && sv.server().profile.loopback_is_privileged();
                augment_info(d.app, sv, who, here, result);
            }
            // An agent (stored or delegated) never learns about the operator's machine, because its
            // responses go to a model provider.
            if hides_from(sv, who) {
                for field in OF_THE_MACHINE {
                    result.remove(*field);
                }
            }
        }
        // Strips what an agent never gets; a person gets the response unchanged.
        Completion::HiddenFromAgents(fields) => {
            if hides_from(sv, who)
                && let Some(result) = response.as_mut().and_then(|r| r.get_mut("result"))
            {
                features::hide(result, fields);
            }
        }
        // An agent token is `<baseId>.agt_…`, and the engine does not know the database.
        Completion::AgentTokenBase => {
            let base = who
                .map(|s| s.base.clone())
                .or_else(|| (!app_mode).then(|| SINGLE_BASE.to_string()));
            if let Some(resp) = response.as_mut()
                && let Some(base) = &base
            {
                crate::auth_agents::with_base(resp, base);
            }
        }
    }
}

/// Adds the session's database to `system.info.get` in app mode (none without a login). Its file
/// location (relative to the data directory) goes only to this computer (`here`, the same rule by
/// which `infobase.list` reports files).
fn augment_info(
    app: &App,
    sv: &Services,
    who: Option<&SessionInfo>,
    here: bool,
    result: &mut Map<String, Value>,
) {
    // The modules that the session's database has seen and this build lacks: their data
    // is read-only (`engine::platform::modules_seen`); an empty list without a session
    // saturate: a database that cannot be read now names no absent module; opening it reports why.
    let absent = who
        .and_then(|s| {
            sv.with_base_read(app, &s.base, |conn| app.absent_modules(conn))
                // saturate: a database that cannot be read now names no absent module
                .ok()
        })
        // saturate: without a session there is no database and so no absent module
        .unwrap_or_default();
    result.insert("absentModules".into(), json!(absent));
    // The database of the session, one row of the catalog
    // saturate: without the catalog of databases (one database) or its row, no database is named.
    let entry = who.and_then(|s| sv.bases().ok().and_then(|f| f.entry(&s.base).ok()));
    let entry = entry.as_ref();
    let schema = entry.and_then(|e| e.schema_version.clone());
    result.insert("baseId".into(), json!(entry.map(|e| &e.id)));
    result.insert("baseName".into(), json!(entry.map(|e| &e.name)));
    let file = entry.filter(|_| here).map(|e| &e.file);
    result.insert("dataDirRelativePath".into(), json!(file));
    // The engine reports the path it was built with; in the app mode there is none to show.
    result.insert("dbPath".into(), json!(file));
    result.insert("schemaVersion".into(), json!(schema));
}

/// The `system.info.get` fields about the operator's machine: where the files are, which build
/// runs, where its releases are published. An agent token never gets them (an agent's responses go
/// to a model provider); a person gets them unchanged.
pub const OF_THE_MACHINE: &[&str] = &["build", "releasesUrl", "dbPath", "dataDirRelativePath"];

/// Adds to `system.info.get` in every mode: the program version and build, the format epoch of its
/// data, the build's page for new versions (shown in the client's «Про програму»; `null` in the
/// open build, which names none, `crate::releases_url`), whether this server takes problem reports
/// (`bugReports`: it has the outbox, `bug_report::github`) and the public issues page the client
/// opens instead when it does not (`issuesUrl`, `crate::issues_url`).
fn augment_program(
    result: &mut Map<String, Value>,
    bug_reports: Option<&crate::bug_report::Reporter>,
) {
    result.insert("appVersion".into(), json!(env!("CARGO_PKG_VERSION")));
    result.insert("build".into(), json!(crate::BUILD));
    result.insert("formatEpoch".into(), json!(store::FORMAT_EPOCH));
    result.insert("releasesUrl".into(), json!(crate::releases_url()));
    result.insert("bugReports".into(), json!(bug_reports.is_some()));
    // Where reports go: `RELAY` is the site's backend (the dialog asks before it sends database
    // data), `GITHUB` is a team server, `null` is nowhere.
    result.insert(
        "bugReportsVia".into(),
        json!(bug_reports.map(|r| r.delivery().code())),
    );
    result.insert("bugReportEmail".into(), json!(crate::bug_report_email()));
    result.insert("issuesUrl".into(), json!(crate::issues_url()));
}
