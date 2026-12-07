use crate::{config::Config, enterprise_auth::TrustProfile};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::Connection;
use serde::Serialize;
use std::path::Path;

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
