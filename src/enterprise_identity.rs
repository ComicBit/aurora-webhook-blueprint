use crate::{config::Config, enterprise_auth::TrustProfile};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{Connection, OptionalExtension};
use serde::Serialize;
use std::path::Path;

const UNRECOVERABLE_LOCAL: &str = "unrecoverable legacy local identity";
const MIGRATION: &str = include_str!("../migrations/003-enterprise-identity.sql");

#[derive(Serialize)]
struct Identity<'a> {
    profile: TrustProfile,
    typ: &'static str,
    iss: &'static str,
    aud: &'static str,
    org_id: &'a str,
    receiver_id: &'a str,
}

impl<'a> Identity<'a> {
    fn new(profile: TrustProfile, org_id: &'a str, receiver_id: &'a str) -> Self {
        let (typ, iss, aud) = profile.tuple();
        Self {
            profile,
            typ,
            iss,
            aud,
            org_id,
            receiver_id,
        }
    }

    fn from_config(config: &'a Config) -> Option<Self> {
        let (profile, settings) = config.enterprise()?;
        Some(Self::new(profile, &settings.org_id, &settings.receiver_id))
    }
}

fn current(db: &Connection) -> Result<Option<String>> {
    db.query_row(
        "SELECT binding FROM enterprise_identity WHERE singleton=1",
        [],
        |row| row.get(0),
    )
    .context("inbox Enterprise identity record is missing or unreadable")
}

fn persist(db: &Connection, binding: &str) -> Result<()> {
    let changed = db.execute(
        "UPDATE enterprise_identity SET binding=?1 WHERE singleton=1 AND binding IS NULL",
        [binding],
    )?;
    ensure!(changed == 1, "Enterprise inbox identity is already bound");
    Ok(())
}

pub(crate) fn migrate(db: &Connection, from_v2: bool, data_dir: &Path) -> Result<()> {
    db.execute_batch(MIGRATION)?;
    if !from_v2 {
        return Ok(());
    }
    // v0.3.0 could only admit local proofs. Keep its approved local identity,
    // even if Enterprise is being disabled by this very apply.
    let (digest, snapshot): (String, String) = db.query_row(
        "SELECT c.digest,c.snapshot FROM configurations c JOIN metadata m ON c.digest=m.value WHERE m.key='active_config'",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let old: Config = serde_json::from_str(&snapshot)?;
    ensure!(
        old.digest()? == digest,
        "legacy approved configuration integrity failure"
    );
    ensure!(
        old.enterprise_operations_v1.is_none(),
        "unexpected Operations profile in legacy inbox"
    );
    if let Some(identity) = Identity::from_config(&old) {
        return persist(db, &serde_json::to_string(&identity)?);
    }
    // Disabled legacy inboxes have no active pins. A single retained tenant is
    // recoverable; replay state or a media directory only proves prior use.
    let mut statement =
        db.prepare("SELECT DISTINCT org_id,receiver_id FROM enterprise_sessions LIMIT 2")?;
    let mut tenants = statement.query([])?;
    let first = tenants
        .next()?
        .map(|r| Ok::<(String, String), rusqlite::Error>((r.get(0)?, r.get(1)?)))
        .transpose()?;
    if let Some((org, receiver)) = first {
        if tenants.next()?.is_none() {
            let identity = Identity::new(TrustProfile::Local, &org, &receiver);
            return persist(db, &serde_json::to_string(&identity)?);
        }
    } else if db
        .query_row("SELECT 1 FROM enterprise_replay LIMIT 1", [], |_| Ok(()))
        .optional()?
        .is_none()
        && !media_exists(data_dir)?
    {
        return Ok(());
    }
    persist(db, UNRECOVERABLE_LOCAL)
}

pub(crate) fn bind_for_apply(db: &Connection, config: &Config, fresh: bool) -> Result<()> {
    let binding = current(db)?;
    let Some(identity) = Identity::from_config(config) else {
        return Ok(());
    };
    let expected = serde_json::to_string(&identity)?;
    if let Some(binding) = binding {
        return matches_binding(&binding, &expected);
    }
    if identity.profile != TrustProfile::Local {
        ensure!(
            fresh,
            "Operations Enterprise requires a fresh separate inbox"
        );
        if media_exists(&config.data_dir)? {
            bail!("Operations Enterprise cannot adopt an existing media directory");
        }
    }
    persist(db, &expected)
}

fn media_exists(data_dir: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(data_dir.join(crate::enterprise_store::MEDIA_DIRECTORY)) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Ok(_) => Ok(true),
        Err(err) => Err(err).context("cannot inspect Enterprise media directory"),
    }
}

fn matches_binding(binding: &str, expected: &str) -> Result<()> {
    ensure!(
        binding != UNRECOVERABLE_LOCAL,
        "legacy Enterprise inbox identity cannot be determined; use a fresh inbox"
    );
    ensure!(
        binding == expected,
        "Enterprise inbox identity mismatch; use a separate inbox"
    );
    Ok(())
}

pub(crate) fn validate_bound(db: &Connection, config: &Config) -> Result<()> {
    let binding = current(db)?;
    if let Some(identity) = Identity::from_config(config) {
        let binding =
            binding.context("Enterprise inbox identity is unbound; review and apply offline")?;
        matches_binding(&binding, &serde_json::to_string(&identity)?)?;
    }
    Ok(())
}
