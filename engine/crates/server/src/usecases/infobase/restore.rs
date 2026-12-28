//! `infobase.restore {id, backup, confirm}` → `{backup, restored}`: replaces a database with one of
//! its backups. The current state is backed up first (`…_before-restore.db`), so the restore itself
//! can be undone. The backup restored from stays, whether the restore succeeds or not
//! ([`InUse`]). A backup made by an older version is upgraded when the database is opened (with
//! its own `before-upgrade` copy). The restored file is made ready beside the database and takes its
//! place only then ([`Staged`]): until that moment the database is the previous one, whatever fails
//! or stops. The database is closed in the pool for the whole restore: its requests wait and then open
//! the restored file, so no connection ever sees the file replaced under it. All sessions in the
//! restored copy are ended except the restorer's. The database's users and external services keep the
//! rights they have today: a revoked token stays revoked, a disabled user or service stays disabled,
//! the roles are as they are now, and events go only where they go now
//! (`engine::users::keep_withdrawn`).

use std::path::{Path, PathBuf};

use engine::Error;
use engine::ext::standing;
use engine::usecase::{Consent, Irreversibility};
use serde::Serialize;
use serde_json::json;

use super::check_confirm;
use crate::backups::{self, InUse, Reason};
use crate::directory::{CatalogDirectory, io_error};
use crate::pool::close;
use crate::usecases::{Ctx, ServerUseCase};

engine::input! {
    pub struct RestoreInput {
        id: ["trim", "required", "string"],
        backup: ["trim", "required", "string"],
        confirm: ["required", "string"],
        force: "boolean",
    }
}

#[derive(Debug, Serialize, schemars::JsonSchema)]
pub struct RestoreOutput {
    /// The backup of the state before the restore.
    pub backup: String,
    /// The backup the database was restored from.
    pub restored: String,
}

#[derive(Default)]
pub struct Restore;

impl ServerUseCase for Restore {
    const NAME: &'static str = "infobase.restore";
    const ACCESS: crate::usecases::ServerAccess = crate::usecases::ServerAccess::InBase(
        &engine::access::ADMIN_BASES,
        crate::usecases::Origin::Any,
    );
    const ERRORS: &'static [engine::usecase::ErrorCode] = &[
        engine::usecase::ErrorCode::NotFound,
        engine::usecase::ErrorCode::Refused("OTHER_SESSIONS"),
    ];
    const CONSENT: Consent = Consent::Irreversible(
        "Відновити базу з резервної копії: поточні дані бази буде замінено",
        Irreversibility::ReplacesBase,
    );
    const DESCRIPTION: &'static str =
        "Відновлює базу з резервної копії після копії поточного стану";
    const TITLE: Option<&'static str> = Some("Відновлення бази з резервної копії");
    const WORKFLOW: engine::usecase::Workflow = engine::usecase::Workflow {
        requires: &["infobase.backup.list"],
        ..engine::usecase::Workflow::NONE
    };
    const LABELS: &'static [(&'static str, &'static str)] = super::LABELS;
    type Input = RestoreInput;
    const RECEIPT: Option<crate::usecases::ServerReceipt> =
        Some(crate::usecases::ServerReceipt::Record);
    type Output = RestoreOutput;

    fn result_schema() -> Option<serde_json::Value> {
        engine::usecase::result_schema_of::<Self::Output>()
    }

    fn execute(&self, input: RestoreInput, ctx: &mut Ctx<'_>) -> Result<RestoreOutput, Error> {
        let app = ctx.app();
        let services = ctx.services();
        ctx.require_session_in(&input.id)?;
        let dir = services.bases()?;
        check_confirm(&dir.entry(&input.id)?, &input.confirm)?;
        let force = input.force == Some(true);
        let layout = dir.layout().clone();
        // Held to the end of the restore: the copies it makes remove the expired ones of their kinds.
        let Some(source) = InUse::hold(&layout, &input.id, &input.backup) else {
            return Err(Error::field(
                "backup",
                format!("Резервну копію «{}» не знайдено", input.backup),
            ));
        };
        let failed = |e: Error| {
            Error::business(format!(
                "Базу не відновлено: копію «{}» не вдалося відкрити ({e}). База лишилася в попередньому стані",
                input.backup
            ))
        };
        let ctx_ref = &*ctx;
        let before = services.pool.with_closed(&input.id, || {
            let entry = dir.entry(&input.id)?;
            let target = layout.resolve(&entry.file);
            let State {
                backup: before,
                rights,
            } = state_before(ctx_ref, dir, &input.id, &target, force)?;
            // The file may have been changed or brought from elsewhere: its triggers and views go
            // before the first write. Opening the copy then sets the guards of the program and
            // checks its schema (and upgrades an older one).
            let staged = Staged::copy(source.path(), &target)?;
            let mut conn = staged
                .clean()
                .and_then(|()| dir.open_file(app, &entry, &staged.file))
                .map_err(failed)?;
            let event = json!({"backup": input.backup, "before": before});
            let done = carry_over(ctx_ref, &mut conn, &rights, event);
            close(conn);
            // Whatever the process remembers of the copy belongs to its temporary name.
            app.forget_base(&staged.file.to_string_lossy());
            // Without these writes the copy would serve its old sessions.
            let withdrawn = done.map_err(failed)?;
            staged.take_place(&target)?;
            app.forget_base(&target.to_string_lossy());
            // The catalog learns the version of the schema, as at any opening. The database is in
            // place already: if it does not open now, its next opening says why.
            match dir.open_base(app, &input.id) {
                Ok(conn) => close(conn),
                Err(e) => tracing::warn!(base = %input.id, "відновлену базу ще не відкрито: {e}"),
            }
            Ok::<_, Error>((before, withdrawn))
        })?;
        let (before, withdrawn) = before;
        tracing::info!(
            base = %input.id,
            from = %input.backup,
            tokens = withdrawn.tokens,
            people = withdrawn.people,
            roles = withdrawn.roles,
            services = withdrawn.services,
            webhooks = withdrawn.webhooks,
            "базу відновлено з резервної копії; ролі, вимкнені користувачі й сервіси, відкликані токени й адреси вебхуків лишилися сьогоднішні"
        );
        if let Ok(entry) = dir.entry(&input.id) {
            dir.record(&super::event(
                ctx,
                crate::catalog::journal::Action::BaseRestored,
                &input.id,
                &entry.name,
                serde_json::json!({"backup": input.backup, "before": before}),
            ));
        }
        Ok(RestoreOutput {
            backup: before,
            restored: input.backup,
        })
    }
}

/// A copy of a backup beside the database it is to replace: `<file>.restore`. It becomes the
/// database by one rename, after everything it needs is written into it. Dropped before that, it is
/// removed; one left by a process that stopped is overwritten by the next restore.
struct Staged {
    file: PathBuf,
}

impl Staged {
    fn copy(source: &Path, target: &Path) -> Result<Staged, Error> {
        let staged = Staged {
            file: beside(target, ".restore"),
        };
        // The WAL of an interrupted restore must not be applied to this copy.
        remove_wal(&staged.file)?;
        std::fs::copy(source, &staged.file)
            .map_err(|e| io_error("копіювання резервної копії", &e))?;
        Ok(staged)
    }

    /// [`crate::catalog::drop_foreign_code`] on the copy.
    fn clean(&self) -> Result<(), Error> {
        let mut conn = store::open_with(&self.file, store::OpenOptions::durable())?;
        let dropped = crate::catalog::drop_foreign_code(&mut conn);
        close(conn);
        dropped
    }

    /// Puts the closed copy in the place of the closed database `target`.
    fn take_place(self, target: &Path) -> Result<(), Error> {
        // Closing the last connection moves the WAL into the file and removes it. What is left of
        // it is a part of the copy that the rename would lose.
        if std::fs::metadata(beside(&self.file, "-wal")).is_ok_and(|m| m.len() > 0) {
            return Err(Error::internal(
                "відновлену копію не дописано у файл: базу не замінено",
            ));
        }
        // Flush the copy to disk before it replaces the database: a crash after the rename must
        // not leave a database of unwritten pages. (Windows flushes only a file open for writing.)
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&self.file)
            .and_then(|f| f.sync_all())
            .map_err(|e| io_error("запис резервної копії на диск", &e))?;
        // Another database's WAL must never be applied to the copy.
        remove_wal(target)?;
        std::fs::rename(&self.file, target).map_err(|e| io_error("заміна файлу бази", &e))
    }
}

impl Drop for Staged {
    fn drop(&mut self) {
        // After `take_place` there is nothing under this name.
        crate::paths::discard_file(&self.file);
        for left in wal_of(&self.file) {
            crate::paths::discard_file(&left);
        }
    }
}

/// `<path><suffix>`.
fn beside(path: &Path, suffix: &str) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(suffix);
    PathBuf::from(p)
}

/// The files SQLite keeps beside the database `file`.
fn wal_of(file: &Path) -> [PathBuf; 2] {
    [beside(file, "-wal"), beside(file, "-shm")]
}

/// Removes the `-wal` and `-shm` of the closed database `file`.
fn remove_wal(file: &Path) -> Result<(), Error> {
    for stale in wal_of(file) {
        match std::fs::remove_file(&stale) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
                return Err(io_error("видалення журналу WAL старої бази", &e));
            }
            // saturate: there is no such file, which is what is wanted
            Ok(()) | Err(_) => {}
        }
    }
    Ok(())
}

/// What the current state leaves to the restored copy.
struct State {
    /// The copy of the current state (`before-restore`).
    backup: String,
    rights: engine::users::Rights,
}

/// The state of database `id` before the restore, read from its closed (checkpointed) file `target`
/// without migrating it: checks that the restorer's session is still open, rejects or ends other
/// users' sessions (nobody can log in meanwhile), exports its users and services (the restorer stays
/// a user of the restored copy) and backs it up.
fn state_before(
    ctx: &Ctx<'_>,
    dir: &CatalogDirectory,
    id: &str,
    target: &Path,
    force: bool,
) -> Result<State, Error> {
    let (mut conn, current) = dir.open_closed(ctx.app(), id)?;
    let checked = (|| {
        if let Some(s) = ctx.who() {
            ctx.services()
                .auth
                .resolve_hash(&mut conn, id, &s.token_hash, false)?;
        }
        super::end_others_on(ctx, &mut conn, id, force, "BASE_RESTORE", current)
    })();
    if let Err(e) = checked {
        close(conn);
        return Err(e);
    }
    let people = engine::users::export_users(&conn).unwrap_or_else(|e| {
        tracing::warn!(base = %id, "користувачів бази не прочитано: {e}");
        Vec::new()
    });
    // Unread services have neither a token nor an address in the copy: an administrator gives both
    // again.
    let services = standing::export(&conn).unwrap_or_else(|e| {
        tracing::warn!(base = %id, "зовнішні сервіси бази не прочитано: {e}");
        Vec::new()
    });
    // Restore exists for damaged databases: if the roles cannot be read, those of the copy are used,
    // and the log says so.
    let access = match engine::platform::access::store::export(&conn) {
        Ok(access) => Some(access),
        Err(e) => {
            tracing::warn!(base = %id, "ролей бази не прочитано, лишаються ролі з копії: {e}");
            None
        }
    };

    let made = backups::create(target, dir.layout(), id, &Reason::BeforeRestore);
    close(conn);
    let backup = made.map_err(|e| {
        Error::business(format!(
            "Резервну копію поточного стану не створено ({e}); базу не відновлено"
        ))
    })?;
    Ok(State {
        backup,
        rights: engine::users::Rights {
            people,
            services,
            access,
        },
    })
}

/// Writes into the restored copy, in one transaction, the restorer, the sessions and their presence
/// marks, what was withdrawn since the copy was made, the journal row `event`, and the new
/// generation with «*» for the clients polling the database.
fn carry_over(
    ctx: &Ctx<'_>,
    conn: &mut rusqlite::Connection,
    rights: &engine::users::Rights,
    event: serde_json::Value,
) -> Result<engine::users::Withdrawn, Error> {
    let (app, actor, me) = (ctx.app(), ctx.actor(), ctx.who());
    ctx.services().auth.write(conn, |tx| {
        let mine: Vec<_> = rights
            .people
            .iter()
            .filter(|u| Some(u.id) == me.map(|s| s.user_id))
            .cloned()
            .collect();
        engine::users::import_users(tx.conn(), &mine)?;
        tx.end_all("BASE_RESTORE")?;
        if let Some(s) = me {
            tx.reinsert(s)?;
        }
        let conn = tx.conn();
        let withdrawn = engine::users::keep_withdrawn(app, conn, rights, &actor)?;
        engine::platform::presence::remove_ended(conn)?;
        app.write_base_event(conn, &actor, "infobase.restore", "RESTORE", event)?;
        app.record_base_replaced(conn, &actor, "RESTORED")?;
        Ok(withdrawn)
    })
}
