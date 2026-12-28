//! The dispatcher's two checks. The **static** part of `ACCESS` uses only what the method name and
//! its params tell, before the transaction. The **object** part uses what only the stored objects
//! tell (a document's type by its `id`, whether it is posted, the owner of a dependent row, a
//! [`Access::Resolve`]), after `CallTx::begin` and before the handler.
//!
//! A param that the check needs but the call lacks is not a rejection: input validation returns
//! 1001 (D05 keeps the targets among the required params). One that is a number or a boolean is refused here
//! ([`text_param`]): the validation would turn it into one after the check. An `id` of no stored object is not a
//! rejection either: the handler returns 1004 (a `uuid` cannot be guessed, so the difference
//! reveals nothing). An `id` of a type the caller may not read gets 1007, without its number, date
//! or sum.

use serde_json::Value;

use crate::ctx::ReadCtx;
use crate::error::{Error, Result};
use crate::platform::access::{AccessView, CatAction, DocAction, PermCode};

use super::refusal::no_permission;
use super::spec::{Access, ObjectRef, OwnerAction, Rule, Subject, Target};

/// The value of param `path` (dot-separated) in `params`.
pub(crate) fn param<'v>(params: &'v Value, path: &str) -> Option<&'v Value> {
    let mut v = params;
    for key in path.split('.') {
        v = v.get(key)?;
    }
    (!v.is_null()).then_some(v)
}

/// A text of the params as an access check reads it, without the characters at its ends that the
/// input rules or the parser of an identifier drop: the rules trim as JavaScript does (U+FEFF, not
/// U+0085), Rust the other way round. The check drops both, so it never takes the name of an
/// object for that of another one, unknown to it.
pub(crate) fn trimmed(text: &str) -> &str {
    text.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

/// The string value of the param `path`, if it is one.
fn text<'v>(params: &'v Value, path: &str) -> Option<&'v str> {
    param(params, path)
        .and_then(Value::as_str)
        .map(trimmed)
        .filter(|s| !s.is_empty())
}

/// [`text`] of a param an access check reads, refused (1001) when it is a number or a boolean: the
/// input rules turn those into a text, so the handler would run on an object that the check took
/// for «not given». An array or an object is no text for the rules either, so it is left to them,
/// with every other error of the input.
pub(crate) fn text_param<'v>(params: &'v Value, path: &str) -> Result<Option<&'v str>> {
    match param(params, path) {
        Some(Value::Bool(_) | Value::Number(_)) => Err(not_a_text(path)),
        None | Some(Value::Null | Value::String(_) | Value::Array(_) | Value::Object(_)) => {
            Ok(text(params, path))
        }
    }
}

fn not_a_text(path: &str) -> Error {
    Error::field(path, format!("Параметр «{path}» має бути текстом"))
}

/// Refuses a call whose access target ([`Target`], [`Subject`]) is named by a number or a boolean
/// ([`text_param`]), for every caller, before any permission is looked at. A `switch` param of
/// another type needs the permissions of all its rows, so it needs no refusal.
fn refuse_untyped_target(access: &Access, params: &Value) -> Result<()> {
    match *access {
        Access::SelfOr(_, Subject::User(p) | Subject::Via(p, _) | Subject::Service(p)) => {
            text_param(params, p).map(drop)
        }
        Access::Document(_, t, _)
        | Access::Catalog(_, t, _)
        | Access::Owner(_, t)
        | Access::Report(t)
        | Access::Object(_, _, t) => match t {
            Target::Fixed(_) => Ok(()),
            Target::Param(p) | Target::Id(p) | Target::Via(p, _) => text_param(params, p).map(drop),
            Target::Codes(p) => match param(params, p) {
                Some(Value::Array(items)) => {
                    match items.iter().position(|i| i.is_number() || i.is_boolean()) {
                        Some(i) => Err(not_a_text(&format!("{p}[{i}]"))),
                        None => Ok(()),
                    }
                }
                _ => text_param(params, p).map(drop),
            },
            Target::Body(p) => {
                text_param(params, &format!("{p}.id"))?;
                text_param(params, &format!("{p}.type")).map(drop)
            }
        },
        Access::Anonymous
        | Access::Public
        | Access::Special(_)
        | Access::Processor(..)
        | Access::Switch(..)
        | Access::Resolve(_) => Ok(()),
    }
}

/// The codes of a [`Target::Codes`]: a string or a list of strings; if there are none, the method
/// filters.
fn codes(params: &Value, path: &str) -> Vec<String> {
    match param(params, path) {
        Some(Value::String(s)) if !trimmed(s).is_empty() => vec![trimmed(s).to_string()],
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(trimmed)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// Requires every code from the view; the call is rejected on the first missing one.
fn require_all(view: &AccessView, method: &str, perms: &[PermCode]) -> Result<()> {
    for p in perms {
        view.require_code(p, Some(method))?;
    }
    Ok(())
}

/// The catalog action that replaces `READ` in a choice (`Rule::Choice`).
fn chosen(a: CatAction, rule: Option<Rule>, params: &Value) -> CatAction {
    match rule {
        Some(Rule::Choice(p)) if a == CatAction::Read && param(params, p).is_some() => {
            CatAction::Choose
        }
        _ => a,
    }
}

/// The codes a target names without reading data: `Fixed`, `Param`, `Codes`. `None` if the object
/// stage resolves the target (`Id`, `Body`, `Via`).
fn static_codes(t: Target, params: &Value) -> Option<Vec<String>> {
    match t {
        Target::Fixed(o) => Some(vec![o.code().to_string()]),
        Target::Param(p) => Some(text(params, p).map(str::to_string).into_iter().collect()),
        Target::Codes(p) => Some(codes(params, p)),
        Target::Id(_) | Target::Body(_) | Target::Via(..) => None,
    }
}

/// Whether a rule needs the stored object: then the whole check is the object stage's.
fn needs_store(rule: Option<Rule>) -> bool {
    matches!(
        rule,
        Some(Rule::New(_) | Rule::Save { .. } | Rule::Repost | Rule::MarkPosted)
    )
}

/// The access a drill-down report declares instead of its own permission (`RepDecl::drill_access`).
fn drill(app: &crate::app::App, report: &str) -> Option<Access> {
    app.slot::<super::DrillAccess>()
        .and_then(|d| d.0.get(report))
        .map(|(_, a)| *a)
}

/// The code of a platform object as the catalog spells it. The handler of a reporting form accepts
/// its code in any case (`j0200126` is `J0200126`), so the permission check must name the same
/// object; otherwise a narrow role would get a false 1007 for a form it may open. A code that
/// matches no object of the kind stays as written (the handler responds).
fn object_spelling(
    view: &AccessView,
    k: &crate::platform::access::ObjectKind,
    code: &str,
) -> String {
    let catalog = view.catalog();
    let of_kind = |p: &&crate::platform::access::PermInfo| p.kind == k.code();
    if catalog.perms().filter(of_kind).any(|p| p.object == code) {
        return code.to_string();
    }
    match catalog
        .perms()
        .filter(of_kind)
        .find(|p| p.object.eq_ignore_ascii_case(code))
    {
        Some(p) => p.object.clone(),
        None => code.to_string(),
    }
}

/// The static part of `ACCESS`, run before the transaction and before any branching on the method
/// name. `me` is the calling user.
pub(crate) fn check_static(
    app: &crate::app::App,
    view: &AccessView,
    method: &str,
    access: &Access,
    params: &Value,
    me: &kernel::Id,
) -> Result<()> {
    refuse_untyped_target(access, params)?;
    if view.is_all() {
        return Ok(());
    }
    match *access {
        Access::Anonymous | Access::Public => Ok(()),
        Access::Special(s) => require_all(view, method, &[PermCode::special(s.code())]),
        Access::Processor(c, a) => require_all(view, method, &[PermCode::processor(c, a)]),
        Access::SelfOr(s, Subject::User(p)) => match text(params, p) {
            Some(id) if id != me.to_string() => {
                require_all(view, method, &[PermCode::special(s.code())])
            }
            _ => Ok(()),
        },
        Access::Switch(p, cases) => {
            let value = text(params, p);
            let row = cases.iter().find(|(v, _)| *v == value);
            let perms: Vec<PermCode> = match row {
                Some((_, perms)) => perms.iter().map(|p| p.code()).collect(),
                // An absent parameter and an unknown value match no row, so require every row.
                None => cases
                    .iter()
                    .flat_map(|(_, perms)| perms.iter().map(|p| p.code()))
                    .collect(),
            };
            require_all(view, method, &perms)
        }
        Access::Document(a, t, rule) if !needs_store(rule) => match static_codes(t, params) {
            Some(codes) => {
                let perms: Vec<PermCode> = codes.iter().map(|c| PermCode::document(c, a)).collect();
                require_all(view, method, &perms)
            }
            None => Ok(()),
        },
        Access::Catalog(a, t, rule) if !needs_store(rule) => match static_codes(t, params) {
            Some(codes) => {
                let a = chosen(a, rule, params);
                let perms: Vec<PermCode> = codes.iter().map(|c| PermCode::catalog(c, a)).collect();
                require_all(view, method, &perms)
            }
            None => Ok(()),
        },
        Access::Report(t) => match static_codes(t, params) {
            Some(codes) => {
                let mut perms: Vec<PermCode> = Vec::new();
                for c in &codes {
                    // A drill-down report: check the access it declares instead.
                    match drill(app, c) {
                        Some(a) => check_static(app, view, method, &a, params, me)?,
                        None => perms.push(PermCode::report(c)),
                    }
                }
                require_all(view, method, &perms)
            }
            None => Ok(()),
        },
        Access::Object(k, action, t) => match static_codes(t, params) {
            Some(codes) => {
                let perms: Vec<PermCode> = codes
                    .iter()
                    .map(|c| PermCode::object(k, &object_spelling(view, k, c), action))
                    .collect();
                require_all(view, method, &perms)
            }
            None => Ok(()),
        },
        // the object stage
        Access::Document(..)
        | Access::Catalog(..)
        | Access::Owner(..)
        | Access::SelfOr(_, Subject::Via(..) | Subject::Service(_))
        | Access::Resolve(_) => Ok(()),
    }
}

/// The type and the state of a stored document.
fn stored_document(ctx: &ReadCtx<'_>, id: &str) -> Result<Option<(String, bool)>> {
    let Ok(id) = kernel::Id::parse(id) else {
        return Ok(None);
    };
    Ok(rusqlite::OptionalExtension::optional(
        ctx.conn()
            .prepare_cached("SELECT type, status FROM pri_core_documents WHERE id = ?1")?
            .query_row([id], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)? == "POSTED"))
            }),
    )?)
}

/// The type of a stored catalog item.
fn stored_item(ctx: &ReadCtx<'_>, id: &str) -> Result<Option<String>> {
    let Ok(id) = kernel::Id::parse(id) else {
        return Ok(None);
    };
    Ok(rusqlite::OptionalExtension::optional(
        ctx.conn()
            .prepare_cached("SELECT type FROM pri_core_catalog_items WHERE id = ?1")?
            .query_row([id], |r| r.get::<_, String>(0)),
    )?)
}

/// [`stored_item`] for a card that a call saves: `None` means a new card, whose identifier no
/// document has.
fn new_or_stored_item(ctx: &ReadCtx<'_>, id: &str) -> Result<Option<String>> {
    let stored = stored_item(ctx, id)?;
    if stored.is_none() && stored_document(ctx, id)?.is_some() {
        return Err(id_taken());
    }
    Ok(stored)
}

/// The stored object of an identifier: a document, else a catalog item.
pub(crate) fn stored_object(
    ctx: &dyn crate::posting::BoundedReads,
    id: &str,
) -> Result<Option<ObjectRef>> {
    // Looking up a stored object's type by its id is a read by key.
    let ctx = crate::platform::document::posting::reads::reads_of(ctx);
    if let Some((t, _)) = stored_document(ctx, id)? {
        return Ok(Some(ObjectRef::Document(t)));
    }
    Ok(stored_item(ctx, id)?.map(ObjectRef::Catalog))
}

/// The error for a new document or card that uses the identifier of a stored object of the other
/// kind. An identifier names one object: the rights to a card are checked by the type stored under
/// its identifier ([`stored_object`]), so a second object under it would change them.
fn id_taken() -> Error {
    Error::field(
        "id",
        "Ідентифікатор уже належить іншому об'єкту: для нового об'єкта потрібен новий ідентифікатор",
    )
}

/// `READ` of the stored document or catalog item `id` (`None` if there is no such object). The
/// core's read filters require it for a row that names an object by its id (the history of an
/// object in the journal, the feed of changes, presence).
pub(crate) fn read_of(ctx: &ReadCtx<'_>, id: &str) -> Result<Option<PermCode>> {
    Ok(stored_object(ctx, id)?.and_then(|o| match o {
        ObjectRef::Document(t) => Some(PermCode::document(&t, DocAction::Read)),
        ObjectRef::Catalog(t) => Some(PermCode::catalog(&t, CatAction::Read)),
        ObjectRef::Report(c) => Some(PermCode::report(&c)),
        // `stored_object` never names an object of a kind: only the lookup of its crate does
        // (`Access::Object`), with the kind the permission needs
        ObjectRef::Object(_) => None,
    }))
}

/// The object of a target that the data name: `Id` and `Via` (the body is the caller's).
fn object_of(ctx: &ReadCtx<'_>, t: Target, params: &Value) -> Result<Option<ObjectRef>> {
    match t {
        Target::Id(p) => match text(params, p) {
            Some(id) => stored_object(ctx, id),
            None => Ok(None),
        },
        Target::Via(p, lookup) => match text(params, p) {
            Some(id) => lookup(ctx, id),
            None => Ok(None),
        },
        Target::Fixed(_) | Target::Param(_) | Target::Codes(_) | Target::Body(_) => Ok(None),
    }
}

/// Documents the body references anew or differently from the stored one: its `basedOn` and the
/// document reference fields of the type's assembled form (header and tables). An unchanged
/// reference set by another user does not block the write.
fn new_document_refs(
    ctx: &ReadCtx<'_>,
    doc_type: &str,
    body: &Value,
    stored: &Value,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |id: &Value, before: &[&Value]| {
        if let Some(id) = id.as_str().map(trimmed).filter(|s| !s.is_empty())
            && !before.iter().any(|b| b.as_str().map(trimmed) == Some(id))
            && !out.iter().any(|o| o == id)
        {
            out.push(id.to_string());
        }
    };
    push(&body["basedOn"], &[&stored["basedOn"]]);
    let Some(meta) = ctx.app().document_meta(doc_type) else {
        return out;
    };
    let is_doc_ref = |f: &crate::meta::FieldMeta| {
        f.kind == crate::meta::FieldKind::Ref && f.ref_kind == Some(crate::meta::RefKind::Document)
    };
    for f in meta.fields.iter().filter(|f| is_doc_ref(f)) {
        push(&body["header"][&f.name], &[&stored["header"][&f.name]]);
    }
    for t in &meta.tables {
        // A table the body or the stored document lacks has no rows.
        let rows = body["tables"][&t.name].as_array().into_iter().flatten();
        let before: Vec<&Value> = stored["tables"][&t.name]
            .as_array()
            .into_iter()
            .flatten()
            .collect();
        let rows: Vec<&Value> = rows.collect();
        for f in t.fields.iter().filter(|f| is_doc_ref(f)) {
            let old: Vec<&Value> = before.iter().map(|r| &r[&f.name]).collect();
            for r in &rows {
                push(&r[&f.name], &old);
            }
        }
    }
    out
}

/// `READ` on the type of each document in `ids` (the handler deals with an unknown id).
fn read_of_documents(ctx: &ReadCtx<'_>, ids: &[String]) -> Result<Vec<PermCode>> {
    let mut out = Vec::new();
    for id in ids {
        if let Some((t, _)) = stored_document(ctx, id)? {
            out.push(PermCode::document(&t, DocAction::Read));
        }
    }
    Ok(out)
}

/// A call's params that may name stored objects: every top-level param except the access target
/// (checked with the access action) and those the method filters itself (`Query::FILTERED_REFS`).
/// The value, not a declaration, tells whether a param names an object ([`param_refs`]), so no
/// input rule can skip the check.
fn ref_params<'p>(params: &'p Value, access: &Access, filtered: &[String]) -> Vec<&'p str> {
    let target = match access.target() {
        Some(
            Target::Param(p)
            | Target::Id(p)
            | Target::Body(p)
            | Target::Via(p, _)
            | Target::Codes(p),
        ) => Some(p),
        Some(Target::Fixed(_)) | None => None,
    };
    params
        .as_object()
        .into_iter()
        .flatten()
        .map(|(name, _)| name.as_str())
        .filter(|name| Some(*name) != target && !filtered.iter().any(|f| f == name))
        .collect()
}

/// Permissions that the call params `names` need for the objects they name: `READ` on every stored
/// document and `CHOOSE` on every catalog item a param names by id (one or a list). This applies
/// the rule for references a body sets anew ([`new_document_refs`]) to every method: a param is a
/// route to an object just as a field is, so a form command
/// (`trade.customsDeclaration.fill {doc, receipt}`) cannot read a receipt the caller may not read.
/// A catalog item is picked in a command's dialog or in a filter, so it needs what choosing needs
/// (`READ` grants it). A value that is not the id of a stored object is not a rejection: validation
/// or the handler responds (1001, 1004).
fn param_refs(ctx: &ReadCtx<'_>, params: &Value, names: &[&str]) -> Result<Vec<PermCode>> {
    let mut out: Vec<PermCode> = Vec::new();
    for name in names {
        let ids: Vec<&str> = match params.get(name) {
            Some(Value::String(id)) => vec![id.as_str()],
            Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).collect(),
            _ => Vec::new(),
        };
        for id in ids {
            let perm = match stored_object(ctx, trimmed(id))? {
                Some(ObjectRef::Document(t)) => PermCode::document(&t, DocAction::Read),
                Some(ObjectRef::Catalog(t)) => PermCode::catalog(&t, CatAction::Choose),
                Some(ObjectRef::Report(_) | ObjectRef::Object(_)) | None => continue,
            };
            if !out.contains(&perm) {
                out.push(perm);
            }
        }
    }
    Ok(out)
}

/// The object part of `ACCESS`, run after `CallTx::begin`, before the handler and before the stored
/// `requestId` lookup. It checks the objects named by the call params first ([`param_refs`]), then
/// the stored target object and the access rule. `filtered` lists the params the method filters
/// itself (`Query::FILTERED_REFS`).
pub(crate) fn check_object(
    view: &AccessView,
    method: &str,
    access: &Access,
    filtered: &[String],
    params: &Value,
    ctx: &ReadCtx<'_>,
) -> Result<()> {
    if view.is_all() {
        return Ok(());
    }
    let names = ref_params(params, access, filtered);
    let mut perms = param_refs(ctx, params, &names)?;
    perms.extend(object_perms(view, method, access, params, ctx)?);
    require_all(view, method, &perms)
}

/// Permissions required by the stored target object of `access` and by its rule.
fn object_perms(
    view: &AccessView,
    method: &str,
    access: &Access,
    params: &Value,
    ctx: &ReadCtx<'_>,
) -> Result<Vec<PermCode>> {
    // An object of a kind where a document, a card or a report is expected, or the other way round:
    // the lookup is wrong, so the call is rejected.
    let wrong_lookup = || no_permission(view, Some(method), None);
    Ok(match *access {
        Access::Document(a, Target::Body(p), rule) => match param(params, p) {
            Some(body) => written_document_perms(ctx, a, rule, params, body)?,
            None => Vec::new(),
        },
        Access::Document(a, t @ (Target::Id(_) | Target::Via(..)), rule) => {
            match named_document(ctx, t, params)? {
                NamedDocument::Stored { doc_type, posted } => {
                    stored_document_perms(&doc_type, posted, a, rule)
                }
                NamedDocument::Unknown => Vec::new(),
                NamedDocument::WrongLookup => return Err(wrong_lookup()),
            }
        }
        Access::Document(a, t @ (Target::Fixed(_) | Target::Param(_) | Target::Codes(_)), rule) => {
            typed_document_perms(ctx, a, t, rule, params)?
        }
        Access::Catalog(a, t @ Target::Via(..), rule) => match object_of(ctx, t, params)? {
            Some(ObjectRef::Catalog(c)) => {
                vec![PermCode::catalog(&c, chosen(a, rule, params))]
            }
            Some(ObjectRef::Object(_)) => return Err(wrong_lookup()),
            Some(ObjectRef::Document(_) | ObjectRef::Report(_)) | None => Vec::new(),
        },
        Access::Catalog(a, t, rule) => {
            let perm = catalog_perm(ctx, chosen(a, rule, params), t, rule, params)?;
            Vec::from_iter(perm)
        }
        Access::Owner(a, t) => match object_of(ctx, t, params)? {
            Some(owner) => vec![owner_perm(owner, a).ok_or_else(wrong_lookup)?],
            None => Vec::new(),
        },
        Access::Report(t @ (Target::Id(_) | Target::Via(..) | Target::Body(_))) => {
            match object_of(ctx, t, params)? {
                Some(ObjectRef::Report(c) | ObjectRef::Catalog(c) | ObjectRef::Document(c)) => {
                    vec![PermCode::report(&c)]
                }
                Some(ObjectRef::Object(_)) => return Err(wrong_lookup()),
                None => Vec::new(),
            }
        }
        Access::Object(k, action, t @ (Target::Id(_) | Target::Via(..) | Target::Body(_))) => {
            match object_of(ctx, t, params)? {
                Some(ObjectRef::Object(c)) => vec![PermCode::object(k, &c, action)],
                Some(ObjectRef::Catalog(_) | ObjectRef::Document(_) | ObjectRef::Report(_)) => {
                    return Err(wrong_lookup());
                }
                None => Vec::new(),
            }
        }
        Access::SelfOr(s, Subject::Via(p, lookup)) => {
            // An object that the lookup does not find is not the caller's own, so it takes the
            // permission too: the check never passes what it could not judge.
            let foreign = match text(params, p) {
                Some(id) => lookup(ctx, id)? != Some(ctx.actor().user_id),
                None => false,
            };
            if foreign {
                vec![PermCode::special(s.code())]
            } else {
                Vec::new()
            }
        }
        Access::SelfOr(s, Subject::Service(p)) => {
            let own = ctx.actor().agent.as_ref().and_then(|a| a.service());
            let is_own = own.is_some_and(|own| text(params, p).is_none_or(|code| code == own));
            if is_own {
                Vec::new()
            } else {
                vec![PermCode::special(s.code())]
            }
        }
        Access::Resolve(f) => (f.0)(ctx, params)?.into_iter().collect(),
        Access::Report(t @ (Target::Fixed(_) | Target::Param(_) | Target::Codes(_))) => {
            let mut perms = Vec::new();
            for c in static_codes(t, params).into_iter().flatten() {
                if let Some(a) = drill(ctx.app(), &c) {
                    perms.extend(object_perms(view, method, &a, params, ctx)?);
                }
            }
            perms
        }
        // the static stage
        Access::Anonymous
        | Access::Public
        | Access::Special(_)
        | Access::Processor(..)
        | Access::Switch(..)
        | Access::SelfOr(_, Subject::User(_))
        | Access::Object(..) => Vec::new(),
    })
}

/// The permissions of a call that writes the document `body`: a new one or the stored one it names,
/// posting if it is asked for (or the document is posted already), and reading the documents that it
/// refers to anew.
fn written_document_perms(
    ctx: &ReadCtx<'_>,
    a: DocAction,
    rule: Option<Rule>,
    params: &Value,
    body: &Value,
) -> Result<Vec<PermCode>> {
    let stored = match text(body, "id") {
        Some(id) => stored_document(ctx, id)?,
        None => None,
    };
    if stored.is_none()
        && let Some(id) = text(body, "id")
        && stored_item(ctx, id)?.is_some()
    {
        return Err(id_taken());
    }

    // The identifier is stronger than the code the caller names.
    let doc_type = match (&stored, text(body, "type")) {
        (Some((t, _)), _) => t.clone(),
        (None, Some(t)) => t.to_string(),
        (None, None) => return Ok(Vec::new()),
    };
    let posted = stored.as_ref().is_some_and(|(_, posted)| *posted);
    let action = match rule {
        Some(Rule::New(_) | Rule::Save { .. }) if stored.is_none() => DocAction::Create,
        Some(Rule::New(_) | Rule::Save { .. }) => DocAction::Edit,
        _ => a,
    };
    let mut perms = vec![PermCode::document(&doc_type, action)];
    if let Some(Rule::Save { post, .. }) = rule
        && (asks_to_post(post, params)? || posted)
    {
        perms.push(PermCode::document(&doc_type, DocAction::Post));
    }

    // The stored body, to see which references the call sets anew.
    let stored_id = match text(body, "id").map(kernel::Id::parse) {
        Some(Ok(id)) if stored.is_some() => Some(id),
        Some(Ok(_) | Err(_)) | None => None,
    };
    let before = match stored_id {
        Some(id) => match ctx.document_opt(&id)? {
            Some(d) => serde_json::to_value(d)?,
            None => Value::Null,
        },
        None => Value::Null,
    };
    let refs = new_document_refs(ctx, &doc_type, body, &before);
    perms.extend(read_of_documents(ctx, &refs)?);
    Ok(perms)
}

/// Whether the call asks to post the document it saves (`post` is the parameter of the rule). A
/// non-boolean value is a parameter error, not «не проводити» (otherwise the right to post would not
/// be checked).
fn asks_to_post(post: Option<&str>, params: &Value) -> Result<bool> {
    let Some(p) = post else {
        return Ok(false);
    };
    let asked = crate::fields::value::boolean(p, "Провести", param(params, p))?;
    Ok(asked == Some(true))
}

/// The document that an access target names.
enum NamedDocument {
    Stored {
        doc_type: String,
        posted: bool,
    },
    /// The target names no document: the handler answers for it.
    Unknown,
    /// The lookup of the target names an object of a kind.
    WrongLookup,
}

/// The document named by its id or by the lookup of the target.
fn named_document(ctx: &ReadCtx<'_>, t: Target, params: &Value) -> Result<NamedDocument> {
    if let Target::Id(p) = t {
        let stored = match text(params, p) {
            Some(id) => stored_document(ctx, id)?,
            None => None,
        };
        return Ok(match stored {
            Some((doc_type, posted)) => NamedDocument::Stored { doc_type, posted },
            None => NamedDocument::Unknown,
        });
    }
    Ok(match object_of(ctx, t, params)? {
        // The rules of a posted document apply to an id only.
        Some(ObjectRef::Document(doc_type)) => NamedDocument::Stored {
            doc_type,
            posted: false,
        },
        Some(ObjectRef::Object(_)) => NamedDocument::WrongLookup,
        Some(ObjectRef::Catalog(_) | ObjectRef::Report(_)) | None => NamedDocument::Unknown,
    })
}

fn stored_document_perms(
    doc_type: &str,
    posted: bool,
    a: DocAction,
    rule: Option<Rule>,
) -> Vec<PermCode> {
    let also = match rule {
        Some(Rule::Repost) if posted => Some(DocAction::Post),
        Some(Rule::MarkPosted) if posted => Some(DocAction::Unpost),
        _ => None,
    };
    [Some(a), also]
        .into_iter()
        .flatten()
        .map(|a| PermCode::document(doc_type, a))
        .collect()
}

/// The permissions of a call that names the document type by its code: the static stage has checked
/// them, except a rule of the store (`Rule::New` on a code), which decides between a new document and
/// the stored one.
fn typed_document_perms(
    ctx: &ReadCtx<'_>,
    a: DocAction,
    t: Target,
    rule: Option<Rule>,
    params: &Value,
) -> Result<Vec<PermCode>> {
    if !needs_store(rule) {
        return Ok(Vec::new());
    }
    let action = match rule {
        Some(Rule::New(item) | Rule::Save { body: item, .. }) => {
            let stored = match param(params, item).and_then(|b| text(b, "id")) {
                Some(id) => stored_document(ctx, id)?,
                None => None,
            };
            if stored.is_some() {
                DocAction::Edit
            } else {
                DocAction::Create
            }
        }
        _ => a,
    };
    Ok(static_codes(t, params)
        .into_iter()
        .flatten()
        .map(|c| PermCode::document(&c, action))
        .collect())
}

/// The permission of a call that reads or writes a card (`None` if the call names none, or the
/// static stage has checked it).
fn catalog_perm(
    ctx: &ReadCtx<'_>,
    a: CatAction,
    t: Target,
    rule: Option<Rule>,
    params: &Value,
) -> Result<Option<PermCode>> {
    let stored_of = |body: Option<&Value>| match body.and_then(|b| text(b, "id")) {
        Some(id) => new_or_stored_item(ctx, id),
        None => Ok(None),
    };
    let written = |stored: &Option<String>| {
        if stored.is_some() {
            CatAction::Edit
        } else {
            CatAction::Create
        }
    };
    let (code, action) = match (t, rule) {
        // Takes the card with this identifier, whatever else uses it.
        (Target::Id(p), _) => {
            let stored = match text(params, p) {
                Some(id) => stored_item(ctx, id)?,
                None => None,
            };
            (stored, a)
        }
        (
            Target::Fixed(_) | Target::Param(_),
            Some(Rule::New(item) | Rule::Save { body: item, .. }),
        ) => {
            let stored = stored_of(param(params, item))?;
            let action = written(&stored);
            let named = || static_codes(t, params)?.into_iter().next();
            (stored.or_else(named), action)
        }
        (Target::Body(p), _) => {
            let Some(body) = param(params, p) else {
                return Ok(None);
            };
            let stored = stored_of(Some(body))?;
            let action = match rule {
                Some(Rule::New(_) | Rule::Save { .. }) => written(&stored),
                _ => a,
            };
            (
                stored.or_else(|| text(body, "type").map(str::to_string)),
                action,
            )
        }
        // The object of a lookup is resolved by `object_perms`, a code by the static stage.
        (Target::Via(..) | Target::Fixed(_) | Target::Param(_) | Target::Codes(_), _) => {
            return Ok(None);
        }
    };
    Ok(code.map(|c| PermCode::catalog(&c, action)))
}

/// The permission to read or edit the owner of a dependent row; `None` for an object of a kind,
/// which has no such rows.
fn owner_perm(owner: ObjectRef, a: OwnerAction) -> Option<PermCode> {
    let (doc, cat) = match a {
        OwnerAction::Read => (DocAction::Read, CatAction::Read),
        OwnerAction::Edit => (DocAction::Edit, CatAction::Edit),
    };
    Some(match owner {
        // A report owns no attachments: require its own permission.
        ObjectRef::Report(c) => PermCode::report(&c),
        ObjectRef::Document(d) => PermCode::document(&d, doc),
        ObjectRef::Catalog(c) => PermCode::catalog(&c, cat),
        ObjectRef::Object(_) => return None,
    })
}

/// The type of the document or catalog item that a call writes (`a` is not a read): the stored one
/// of the id it names, otherwise the code from its body or params.
fn written_type(
    ctx: &ReadCtx<'_>,
    t: Target,
    rule: Option<Rule>,
    params: &Value,
    stored: impl Fn(&ReadCtx<'_>, &str) -> Result<Option<String>>,
) -> Result<Option<String>> {
    Ok(match t {
        Target::Body(p) => {
            let Some(body) = param(params, p) else {
                return Ok(None);
            };
            match text(body, "id") {
                Some(id) => stored(ctx, id)?,
                None => None,
            }
            .or_else(|| text(body, "type").map(str::to_string))
        }
        Target::Id(p) => match text(params, p) {
            Some(id) => stored(ctx, id)?,
            None => None,
        },
        // A module's lookup names its own objects, not cards or documents.
        Target::Via(..) => None,
        Target::Fixed(_) | Target::Param(_) | Target::Codes(_) => {
            let item = match rule {
                Some(Rule::New(item) | Rule::Save { body: item, .. }) => {
                    param(params, item).and_then(|b| text(b, "id"))
                }
                _ => None,
            };
            match item {
                Some(id) => stored(ctx, id)?,
                None => None,
            }
            .or_else(|| static_codes(t, params).and_then(|c| c.into_iter().next()))
        }
    })
}

/// Rejects a write of a card or document whose type belongs to a module missing from the build, whoever calls ([`crate::platform::modules_seen`]): its data is read-only, «модуль …
/// не підключено». A type that is in the build costs no database read beyond the type of the stored
/// object.
pub(crate) fn refuse_absent(access: &Access, params: &Value, ctx: &ReadCtx<'_>) -> Result<()> {
    let code = match *access {
        Access::Document(a, t, rule) if !matches!(a, DocAction::Read | DocAction::Print) => {
            written_type(ctx, t, rule, params, |ctx, id| {
                Ok(stored_document(ctx, id)?.map(|(t, _)| t))
            })?
        }
        Access::Catalog(a, t, rule)
            if !matches!(a, CatAction::Read | CatAction::Choose | CatAction::Print) =>
        {
            written_type(ctx, t, rule, params, stored_item)?
        }
        // A read of a card or a document, and every access that names no type of either.
        Access::Document(..)
        | Access::Catalog(..)
        | Access::Anonymous
        | Access::Public
        | Access::SelfOr(..)
        | Access::Owner(..)
        | Access::Report(_)
        | Access::Object(..)
        | Access::Processor(..)
        | Access::Special(_)
        | Access::Switch(..)
        | Access::Resolve(_) => None,
    };
    match code {
        Some(code) => match crate::platform::modules_seen::refusal(ctx.conn(), ctx.app(), &code)? {
            Some(refused) => Err(refused),
            None => Ok(()),
        },
        None => Ok(()),
    }
}
