//! The secrets of the webhooks in a database: encrypted (ChaCha20-Poly1305), with a key that is
//! never in the database. The key lies in its own private file, [`KEY_FILE`], next to
//! `secrets.json` (`crate::secrets`: `0600`, atomic writes), so a copy of the database, a backup or
//! an export does not give the secret away.
//!
//! The database and the service are part of what is authenticated: a sealed secret opens only in
//! the database and for the service it was sealed for. A copy of a database therefore has webhooks
//! without a secret, and sends nothing until an administrator sets them again: two databases never
//! speak to a service as one.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use engine::Error;
use ring::aead::{Aad, CHACHA20_POLY1305, LessSafeKey, NONCE_LEN, Nonce, UnboundKey};

/// The file of the key in the data directory: 32 bytes, base64url.
pub const KEY_FILE: &str = "webhook.key";
/// The format of a sealed text: `v1.<nonce>.<ciphertext and tag>`.
const FORMAT: &str = "v1";

/// Where the key is.
#[derive(Debug, Clone, Default)]
pub enum KeyPlace {
    /// Next to `secrets.json`.
    File(PathBuf),
    /// A database in memory: a key of this process alone.
    #[default]
    Process,
}

/// The key, read or made when first needed.
#[derive(Default)]
pub struct Sealer {
    place: KeyPlace,
    key: Mutex<Option<[u8; 32]>>,
}

impl std::fmt::Debug for Sealer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sealer")
            .field("place", &self.place)
            .finish_non_exhaustive()
    }
}

fn random<const N: usize>() -> Result<[u8; N], Error> {
    let mut out = [0u8; N];
    getrandom::fill(&mut out)
        .map_err(|e| Error::internal(format!("генератор випадкових чисел недоступний: {e}")))?;
    Ok(out)
}

/// A new secret of a webhook.
pub fn new_secret() -> Result<String, Error> {
    Ok(format!("whs_{}", B64.encode(random::<32>()?)))
}

fn aad(base: &str, service: &str) -> Aad<String> {
    // The identifier of a database has no «|», nor has the code of a service.
    Aad::from(format!("chekchek/webhook|{base}|{service}"))
}

impl Sealer {
    pub fn new(place: KeyPlace) -> Sealer {
        Sealer {
            place,
            key: Mutex::default(),
        }
    }

    /// The key; with `make`, a missing file is created.
    fn key(&self, make: bool) -> Result<Option<LessSafeKey>, Error> {
        let mut held = self.key.lock().unwrap_or_else(|p| p.into_inner());
        if held.is_none() {
            *held = match &self.place {
                KeyPlace::Process if make => Some(random()?),
                KeyPlace::Process => None,
                KeyPlace::File(path) => read_or_make(path, make)?,
            };
        }
        held.map(|bytes| {
            UnboundKey::new(&CHACHA20_POLY1305, &bytes)
                .map(LessSafeKey::new)
                .map_err(|_| Error::internal("ключ вебхуків: некоректна довжина"))
        })
        .transpose()
    }

    /// Seals `secret` for `service` of the database `base`.
    pub fn seal(&self, base: &str, service: &str, secret: &str) -> Result<String, Error> {
        let key = self
            .key(true)?
            .ok_or_else(|| Error::internal("ключ вебхуків не створено"))?;
        let nonce: [u8; NONCE_LEN] = random()?;
        let mut text = secret.as_bytes().to_vec();
        key.seal_in_place_append_tag(
            Nonce::assume_unique_for_key(nonce),
            aad(base, service),
            &mut text,
        )
        .map_err(|_| Error::internal("секрет вебхука не зашифровано"))?;
        Ok(format!(
            "{FORMAT}.{}.{}",
            B64.encode(nonce),
            B64.encode(text)
        ))
    }

    /// Opens a sealed secret; `None` when it was sealed for another database or service, or with
    /// another key.
    pub fn open(&self, base: &str, service: &str, sealed: &str) -> Result<Option<String>, Error> {
        let Some(key) = self.key(false)? else {
            return Ok(None);
        };
        open_with(&key, base, service, sealed)
            .map(|secret| String::from_utf8(secret).map_err(Error::internal))
            .transpose()
    }
}

/// The secret in `sealed`; `None` when it is not base64 or does not open with `key`: the caller
/// reports that the secret must be set again.
fn open_with(key: &LessSafeKey, base: &str, service: &str, sealed: &str) -> Option<Vec<u8>> {
    let mut parts = sealed.split('.');
    let (format, nonce, text) = (parts.next()?, parts.next()?, parts.next()?);
    if format != FORMAT || parts.next().is_some() {
        return None;
    }

    let nonce: [u8; NONCE_LEN] = B64.decode(nonce).ok()?.try_into().ok()?;
    let mut text = B64.decode(text).ok()?;
    let nonce = Nonce::assume_unique_for_key(nonce);
    let plain = key
        .open_in_place(nonce, aad(base, service), &mut text)
        .ok()?;
    Some(plain.to_vec())
}

fn read_or_make(path: &Path, make: bool) -> Result<Option<[u8; 32]>, Error> {
    let unreadable = |what: String| {
        Error::business(format!(
            "Файл ключа, яким захищено секрети сервісів, «{}» не прочитано: {what}",
            path.display()
        ))
    };
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let no_key = || unreadable("у ньому немає ключа".into());
            let bytes = B64.decode(text.trim()).map_err(|_| no_key())?;
            let key = <[u8; 32]>::try_from(bytes).map_err(|_| no_key())?;
            Ok(Some(key))
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {
            if !make {
                return Ok(None);
            }
            let key = random::<32>()?;
            crate::secrets::write_private(path, B64.encode(key).as_bytes()).map_err(|e| {
                Error::business(format!(
                    "Ключ, яким захищено секрети сервісів, не збережено: {e}"
                ))
            })?;
            Ok(Some(key))
        }
        Err(e) => Err(unreadable(e.to_string())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_opens_only_in_its_database_for_its_service() {
        let sealer = Sealer::default();
        let secret = new_secret().unwrap();
        let sealed = sealer.seal("b1", "crm", &secret).unwrap();
        assert!(!sealed.contains(&secret));
        assert_eq!(
            sealer.open("b1", "crm", &sealed).unwrap(),
            Some(secret.clone())
        );
        assert_eq!(sealer.open("b2", "crm", &sealed).unwrap(), None);
        assert_eq!(sealer.open("b1", "bi", &sealed).unwrap(), None);
        for damaged in [
            "",
            "v1",
            "v1.a.b",
            "v2.a.b.c",
            &sealed.replace("v1.", "v2."),
        ] {
            assert_eq!(
                sealer.open("b1", "crm", damaged).unwrap(),
                None,
                "{damaged}"
            );
        }
        // Another key opens nothing, and the same secret is never sealed twice alike.
        let other = Sealer::default();
        other.seal("b1", "crm", "x").unwrap();
        assert_eq!(other.open("b1", "crm", &sealed).unwrap(), None);
        assert_ne!(sealer.seal("b1", "crm", &secret).unwrap(), sealed);
    }

    #[test]
    fn the_key_is_a_private_file_that_survives_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let place = || KeyPlace::File(dir.path().join(KEY_FILE));
        assert_eq!(
            Sealer::new(place()).open("b1", "crm", "v1.a.b").unwrap(),
            None
        );
        assert!(!dir.path().join(KEY_FILE).exists(), "reading makes no key");

        let sealed = Sealer::new(place()).seal("b1", "crm", "s").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            let mode = std::fs::metadata(dir.path().join(KEY_FILE))
                .unwrap()
                .permissions();
            assert_eq!(mode.mode() & 0o777, 0o600);
        }
        assert_eq!(
            Sealer::new(place())
                .open("b1", "crm", &sealed)
                .unwrap()
                .as_deref(),
            Some("s")
        );
        std::fs::write(dir.path().join(KEY_FILE), "не ключ").unwrap();
        assert!(Sealer::new(place()).open("b1", "crm", &sealed).is_err());
    }
}
