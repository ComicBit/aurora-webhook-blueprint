//! Durable V4 recording state, authenticated ownership and receiver-local retention.
use super::*;
use crate::webhook_v4::Failure as V4Failure;
use crate::webhook_v4::outbound::{OutboundCounts, OutboundJob, OutboundOutcome, backoff_seconds};
use crate::webhook_v4::wire::{AudioDescriptor, Kind, Mutation, Payload, Snapshot};
use crate::webhook_v4::{self, AuthMode, Features, Principal, Reply, Runtime};
use serde_json::{Value, json};
use uuid::Uuid;

pub(crate) struct V4Store {
    inner: EnterpriseStore,
    runtime: Option<Runtime>,
    metadata_ttl: i64,
}

fn local_receiver(db: &Connection) -> Result<String> {
    Ok(db.query_row(
        "SELECT value FROM metadata WHERE key='receiver_id'",
        [],
        |r| r.get(0),
    )?)
}

fn identity(config: &Config, receiver: &str) -> Result<Option<Value>> {
    let Some(settings) = &config.webhook_v4 else {
        return Ok(None);
    };
    settings.validate(config)?;
    Ok(Some(match settings.auth_mode {
        AuthMode::Consumer => json!({"auth_mode":"consumer","receiver_id":receiver}),
        AuthMode::Operations => {
            let (profile, pins) = config
                .enterprise()
                .context("missing V4 Operations identity")?;
            let (typ, iss, aud) = profile.tuple();
            json!({"auth_mode":"operations","profile":profile,"typ":typ,"iss":iss,"aud":aud,
                "org_id":pins.org_id,"receiver_id":pins.receiver_id})
        }
    }))
}

fn check_company_identity(db: &Connection, expected: &Value) -> Result<()> {
    let old: Option<String> = db.query_row(
        "SELECT binding FROM enterprise_identity WHERE singleton=1",
        [],
        |r| r.get(0),
    )?;
    if let Some(old) = old {
        ensure!(
            expected["auth_mode"] == "operations",
            "Consumer V4 cannot adopt a bound Enterprise inbox"
        );
        let old: Value = serde_json::from_str(&old).context("invalid Enterprise identity")?;
        for key in ["profile", "typ", "iss", "aud", "org_id", "receiver_id"] {
            ensure!(
                old[key] == expected[key],
                "V4 and Enterprise inbox identities differ"
            );
        }
    }
    Ok(())
}

fn check_identity(db: &Connection, config: &Config, require_bound: bool) -> Result<Option<String>> {
    let current: Option<String> = db.query_row(
        "SELECT binding FROM webhook_v4_identity WHERE singleton=1",
        [],
        |r| r.get(0),
    )?;
    let expected = identity(config, &local_receiver(db)?)?;
    if let Some(expected) = &expected {
        check_company_identity(db, expected)?;
        if let Some(current) = &current {
            ensure!(
                serde_json::from_str::<Value>(current)? == *expected,
                "V4 inbox identity mismatch; use a separate inbox"
            );
        } else {
            ensure!(
                !require_bound,
                "V4 inbox is unbound; review and apply offline"
            );
            let occupied: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM webhook_v4_sessions) OR EXISTS(SELECT 1 FROM webhook_v4_replay)", [], |r| r.get(0))?;
            ensure!(!occupied, "unbound V4 inbox cannot adopt retained state");
        }
    }
    // Disabling V4 does not erase its pins or permit a different company profile.
    if let Some(current) = &current {
        let value: Value = serde_json::from_str(current)?;
        if config.enterprise().is_some() {
            ensure!(
                value["auth_mode"] == "operations",
                "Consumer V4 inbox cannot switch to Enterprise"
            );
            let mut active = config.clone();
            if active.webhook_v4.is_none() {
                active.webhook_v4 = Some(webhook_v4::Settings {
                    auth_mode: AuthMode::Operations,
                    features: Features::default(),
                    consumer_destinations: false,
                    retention_seconds: None,
                    upload_ttl_seconds: 86400,
                    max_artifact_bytes: 1,
                    outbound_webhook: None,
                });
            }
            ensure!(
                identity(&active, &local_receiver(db)?)?.as_ref() == Some(&value),
                "disabled V4 inbox identity mismatch"
            );
        }
        check_company_identity(db, &value)?;
    }
    Ok(expected.map(|v| v.to_string()))
}

pub(crate) fn bind_for_apply(db: &Connection, config: &Config) -> Result<()> {
    if let Some(expected) = check_identity(db, config, false)? {
        db.execute(
            "UPDATE webhook_v4_identity SET binding=?1 WHERE singleton=1 AND binding IS NULL",
            [expected],
        )?;
    }
    Ok(())
}

pub(crate) fn validate_bound(db: &Connection, config: &Config) -> Result<()> {
    check_identity(db, config, true).map(|_| ())
}

struct Session {
    owner: String,
    revision: u32,
    high_water: u32,
    snapshot: Option<Vec<u8>>,
    state: String,
    expires_at: Option<i64>,
}

fn session(db: &Connection, id: &str) -> rusqlite::Result<Option<Session>> {
    db.query_row("SELECT owner,latest_revision,action_high_water,snapshot,state,expires_at FROM webhook_v4_sessions WHERE session_id=?1", [id], |r| Ok(Session {
        owner:r.get(0)?, revision:r.get(1)?, high_water:r.get(2)?, snapshot:r.get(3)?, state:r.get(4)?, expires_at:r.get(5)?,
    })).optional()
}

fn session_owner_state(db: &Connection, id: &str) -> rusqlite::Result<Option<(String, String)>> {
    db.query_row(
        "SELECT owner,state FROM webhook_v4_sessions WHERE session_id=?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )
    .optional()
}

struct Audio {
    descriptor: AudioDescriptor,
    storage_id: String,
    received: u64,
    state: String,
    expires_at: Option<i64>,
}

impl Audio {
    fn receipt(&self, session_id: &str, created: bool) -> Reply {
        Reply {
            created,
            body: json!({"version":4,"session_id":session_id,
            "artifact_id":self.descriptor.artifact_id,"state":self.state,"received_bytes":self.received,
            "length":self.descriptor.length,"sha256":self.descriptor.sha256,"chunk_size":CHUNK_SIZE,
            "expires_at":self.expires_at}),
        }
    }
}

fn audio(db: &Connection, id: &str) -> rusqlite::Result<Option<Audio>> {
    db.query_row("SELECT artifact_id,length,sha256,media_type,storage_id,received_bytes,state,expires_at FROM webhook_v4_audio WHERE session_id=?1", [id], |r| Ok(Audio {
        descriptor:AudioDescriptor {artifact_id:r.get(0)?,length:nonnegative_int(r,1)?,sha256:r.get(2)?,media_type:r.get(3)?},
        storage_id:r.get(4)?,received:nonnegative_int(r,5)?,state:r.get(6)?,expires_at:r.get(7)?,
    })).optional()
}

struct TotalUsage {
    bytes: u64,
    records: u64,
    unwritten: u64,
    replay: u64,
}

fn total_usage(db: &Connection) -> rusqlite::Result<TotalUsage> {
    db.query_row("SELECT c.logical_bytes+e.payload_bytes+4096*e.records+1024*e.replay_records+v.logical_bytes,
        c.records+e.records+v.records,e.unwritten_bytes+v.unwritten_bytes,v.replay_records
        FROM usage_counters c,enterprise_usage e,webhook_v4_usage v WHERE c.singleton=1 AND e.singleton=1 AND v.singleton=1", [], |r| Ok(TotalUsage {
        bytes:nonnegative_int(r,0)?,records:nonnegative_int(r,1)?,unwritten:nonnegative_int(r,2)?,replay:nonnegative_int(r,3)?,
    }))
}

pub(crate) fn shared_usage(db: &Connection) -> Result<Option<(u64, u64, u64)>> {
    let available: bool = db.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='webhook_v4_identity' AND type='table')", [], |r| r.get(0))?;
    if !available {
        return Ok(None);
    }
    let bound: bool = db.query_row(
        "SELECT binding IS NOT NULL FROM webhook_v4_identity WHERE singleton=1",
        [],
        |r| r.get(0),
    )?;
    if !bound {
        return Ok(None);
    }
    let used = total_usage(db)?;
    Ok(Some((used.bytes, used.records, used.unwritten)))
}
fn capacity(
    db: &Connection,
    data: &OwnedFd,
    config: &Config,
    bytes: u64,
    released: u64,
    records: u64,
) -> Result<(), V4Failure> {
    let used = total_usage(db)?;
    if used.bytes.saturating_add(bytes).saturating_sub(released) > config.max_storage_bytes
        || used.records.saturating_add(records) > u64::from(config.max_records)
        || !has_headroom(
            data,
            config.min_free_bytes,
            used.unwritten
                .saturating_add(bytes)
                .saturating_add(RECORD_CHARGE),
        )?
    {
        return Err(V4Failure::Full);
    }
    Ok(())
}

fn prune_v4_replay(db: &Connection, at: i64) -> rusqlite::Result<()> {
    db.execute("DELETE FROM webhook_v4_replay WHERE jti IN (SELECT jti FROM webhook_v4_replay WHERE expires_at<=?1 ORDER BY expires_at LIMIT ?2)", params![at,CLEANUP_BATCH])?;
    Ok(())
}

fn bind_replay(
    db: &Connection,
    data: &OwnedFd,
    config: &Config,
    p: &Principal,
    at: i64,
) -> Result<(), V4Failure> {
    let Some(replay) = &p.replay else {
        return Ok(());
    };
    if replay.expires_at != p.exp || replay.expires_at <= at {
        return Err(V4Failure::Unauthorized);
    }
    let same: Option<bool> = db
        .query_row(
            "SELECT binding=?2 FROM webhook_v4_replay WHERE jti=?1",
            params![replay.jti, replay.binding.as_slice()],
            |r| r.get(0),
        )
        .optional()?;
    if let Some(same) = same {
        return if same {
            Ok(())
        } else {
            Err(V4Failure::Conflict)
        };
    }
    let used = total_usage(db)?;
    let cap = (u64::from(config.max_records) * 16)
        .clamp(64, 65536)
        .min((config.max_storage_bytes / (8 * REPLAY_CHARGE)).max(1));
    if used.replay >= cap {
        return Err(V4Failure::Full);
    }
    // A previous interrupted append may occupy reserved bytes. The append path
    // trims it before checking the outstanding reservation against free space.
    if used.bytes.saturating_add(REPLAY_CHARGE) > config.max_storage_bytes
        || !has_headroom(data, config.min_free_bytes, REPLAY_CHARGE)?
    {
        return Err(V4Failure::Full);
    }
    db.execute(
        "INSERT INTO webhook_v4_replay VALUES(?1,?2,?3)",
        params![replay.jti, replay.binding.as_slice(), replay.expires_at],
    )?;
    Ok(())
}

fn metadata_receipt(
    event: &str,
    session: &str,
    revision: u32,
    digest: &str,
    created: bool,
) -> Reply {
    Reply {
        created,
        body: json!({"version":4,"event_id":event,"session_id":session,"revision":revision,"body_sha256":digest,"state":"complete"}),
    }
}

fn erase_metadata(db: &Connection, id: &str, at: i64, ttl: i64, disposition: &str) -> Result<()> {
    let purge_at = deadline(at, ttl)?;
    db.execute("UPDATE deliveries SET state=?2,result=NULL,submission_state=CASE WHEN submission_state='in_flight' THEN 'unknown' ELSE submission_state END,code=?2 WHERE receipt_id IN (SELECT 'v4:'||event_id FROM webhook_v4_events WHERE session_id=?1)", params![id,disposition])?;
    db.execute("UPDATE events SET raw=NULL,disposition=?2 WHERE receipt_id IN (SELECT 'v4:'||event_id FROM webhook_v4_events WHERE session_id=?1)", params![id,disposition])?;
    db.execute("UPDATE webhook_v4_sessions SET state='erased',snapshot=NULL,purge_at=?2 WHERE session_id=?1 AND state!='erased'", params![id,purge_at])?;
    db.execute(
        "UPDATE webhook_v4_events SET raw=NULL,user_email=NULL WHERE session_id=?1 AND raw IS NOT NULL",
        [id],
    )?;
    db.execute(
        "UPDATE webhook_v4_outbound SET state='cancelled',updated_at=?2,last_error=?3 WHERE session_id=?1 AND state IN ('pending','in_flight')",
        params![id, at, disposition],
    )?;
    Ok(())
}

fn expire_audio(db: &Connection, id: &str, at: i64, ttl: i64) -> Result<()> {
    db.execute("UPDATE webhook_v4_audio SET state='expired',user_email=NULL,purge_at=?2 WHERE session_id=?1 AND state!='expired'", params![id,deadline(at,ttl)?])?;
    Ok(())
}

impl V4Store {
    pub(crate) fn open(config: &Config) -> Result<Self> {
        let inner = EnterpriseStore::open(config)?;
        validate_bound(&inner.db, config)?;
        let runtime = config
            .webhook_v4
            .as_ref()
            .map(|_| Runtime::new(config, local_receiver(&inner.db)?))
            .transpose()?;
        Ok(Self {
            inner,
            runtime,
            metadata_ttl: config.metadata_retention_seconds,
        })
    }

    pub(crate) fn runtime(&self) -> Option<&Runtime> {
        self.runtime.as_ref()
    }

    pub(crate) fn execute(
        &mut self,
        request: webhook_v4::Request,
        principal: Principal,
        at: i64,
    ) -> Result<Reply, V4Failure> {
        let result = self.execute_inner(request, principal, at);
        result.map_err(|failure| match failure {
            V4Failure::Unavailable(error) => {
                match with_sqlite_errno(&self.inner.db, Failure::Unavailable(error)) {
                    Failure::Full => V4Failure::Full,
                    Failure::Unavailable(error) => V4Failure::Unavailable(error),
                    _ => unreachable!(),
                }
            }
            other => other,
        })
    }

    fn execute_inner(
        &mut self,
        request: webhook_v4::Request,
        principal: Principal,
        at: i64,
    ) -> Result<Reply, V4Failure> {
        let runtime = self.runtime.as_ref().ok_or(V4Failure::NotFound)?;
        if request.operation.kind == Kind::Check {
            return Err(V4Failure::Invalid);
        }
        if principal.exp <= at
            || principal.owner.auth_mode != runtime.settings().auth_mode
            || principal.owner.receiver_id != runtime.receiver_id
            || match principal.owner.auth_mode {
                AuthMode::Consumer => {
                    principal.owner.org_id.is_some()
                        || principal.owner.user_id.is_some()
                        || principal.user_email.is_some()
                }
                AuthMode::Operations => {
                    principal.owner.org_id.as_deref()
                        != runtime.config.enterprise().map(|(_, s)| s.org_id.as_str())
                        || principal.owner.user_id.is_none()
                        || !principal
                            .user_email
                            .as_deref()
                            .is_some_and(webhook_v4::auth::valid_user_email)
                }
            }
        {
            return Err(V4Failure::Unauthorized);
        }
        if request
            .operation
            .session_id
            .as_deref()
            .is_some_and(|id| id != principal.session_id)
            || request
                .payload
                .identity(&request.operation)
                .is_some_and(|(s, e)| s != principal.session_id || e != principal.event_id)
        {
            return Err(V4Failure::Unauthorized);
        }
        if hex::encode(Sha256::digest(&request.raw)) != principal.body_sha256 {
            return Err(V4Failure::HashMismatch);
        }
        let required = match &request.payload {
            Payload::Metadata(m) => m.required_features(),
            _ if request.operation.audio() => Features {
                audio: true,
                ..Features::default()
            },
            _ => return Err(V4Failure::Invalid),
        };
        if !runtime.settings().features.permits(required) || !principal.features.permits(required) {
            return Err(V4Failure::Forbidden);
        }
        if matches!(request.payload, Payload::Metadata(_)) && request.raw.len() > MANIFEST_LIMIT {
            return Err(V4Failure::TooLarge);
        }
        if !self.inner.writable_wal()? {
            return Err(V4Failure::Full);
        }
        let tx = self
            .inner
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        prune_v4_replay(&tx, at)?;
        bind_replay(&tx, &self.inner.data, &runtime.config, &principal, at)?;
        let owner = serde_json::to_string(&principal.owner).map_err(anyhow::Error::from)?;
        let result = match request.payload {
            Payload::Metadata(mutation) => metadata(
                &tx,
                &self.inner.data,
                &runtime.config,
                &request.operation,
                &request.raw,
                mutation,
                &principal,
                &owner,
                at,
                self.metadata_ttl,
            ),
            payload => audio_request(
                &tx,
                &self.inner.data,
                self.inner.media.as_ref(),
                &runtime.config,
                &request.operation,
                &request.raw,
                request.content_range.as_deref(),
                payload,
                &principal,
                &owner,
                at,
                self.metadata_ttl,
            ),
        };
        // Semantic failures retain the verified jti binding; storage/auth failures
        // roll back so a failed admission cannot consume a replay reservation.
        if matches!(
            &result,
            Err(V4Failure::Full | V4Failure::Unavailable(_) | V4Failure::Unauthorized)
        ) {
            return result;
        }
        tx.commit()?;
        result
    }

    pub(crate) fn expire(&mut self, at: i64) -> Result<()> {
        ensure!(self.inner.writable_wal()?, "V4 WAL headroom unavailable");
        let tx = self
            .inner
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let sessions: Vec<(String,i64)> = tx.prepare("SELECT session_id,expires_at FROM webhook_v4_sessions WHERE state='live' AND expires_at<=?1 ORDER BY expires_at LIMIT ?2")?
            .query_map(params![at,EXPIRY_PAYLOAD_BATCH],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        for (id, expires_at) in sessions {
            erase_metadata(&tx, &id, expires_at, self.metadata_ttl, "expired")?;
        }
        let artifacts: Vec<(String,i64)> = tx.prepare("SELECT session_id,expires_at FROM webhook_v4_audio WHERE state!='expired' AND expires_at<=?1 ORDER BY expires_at LIMIT ?2")?
            .query_map(params![at,EXPIRY_PAYLOAD_BATCH],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        for (id, expires_at) in artifacts {
            expire_audio(&tx, &id, expires_at, self.metadata_ttl)?;
        }
        prune_v4_replay(&tx, at)?;
        tx.commit()?;
        self.cleanup(at)
    }

    fn cleanup(&mut self, at: i64) -> Result<()> {
        let mut batch: Vec<(String,String)> = self.inner.db.prepare("SELECT session_id,storage_id FROM webhook_v4_audio WHERE state='expired' AND reserved_bytes>0 AND session_id>?1 ORDER BY session_id LIMIT ?2")?
            .query_map(params![self.inner.cleanup_cursor,CLEANUP_BATCH],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        if batch.is_empty() && !self.inner.cleanup_cursor.is_empty() {
            self.inner.cleanup_cursor.clear();
            batch = self.inner.db.prepare("SELECT session_id,storage_id FROM webhook_v4_audio WHERE state='expired' AND reserved_bytes>0 ORDER BY session_id LIMIT ?1")?
                .query_map([CLEANUP_BATCH],|r|Ok((r.get(0)?,r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        }
        if let Some((last, _)) = batch.last() {
            self.inner.cleanup_cursor.clone_from(last);
        }
        let mut error = None;
        batch.retain(|(_, storage)| match self.inner.unlink_media(storage) {
            Ok(()) => true,
            Err(cause) => {
                error.get_or_insert(cause);
                false
            }
        });
        if !batch.is_empty() {
            fs::fsync(
                self.inner
                    .media
                    .as_ref()
                    .context("missing V4 media directory")?,
            )?;
        }
        ensure!(self.inner.writable_wal()?, "V4 WAL headroom unavailable");
        let tx = self
            .inner
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        for (id, _) in batch {
            tx.execute("UPDATE webhook_v4_audio SET reserved_bytes=0 WHERE session_id=?1 AND state='expired'",[id])?;
        }
        // Partial-upload expiry is not authority to recycle an artifact or its
        // authenticated revision-zero shell. Only explicit owner erasure or
        // configured completed-content retention can start the session horizon.
        tx.execute("DELETE FROM events WHERE receipt_id IN (SELECT 'v4:'||e.event_id FROM webhook_v4_events e WHERE e.session_id IN (SELECT session_id FROM webhook_v4_sessions WHERE state='erased' AND purge_at<=?1 ORDER BY purge_at LIMIT ?2))", params![at,CLEANUP_BATCH])?;
        tx.execute("DELETE FROM webhook_v4_sessions WHERE session_id IN (SELECT s.session_id FROM webhook_v4_sessions s LEFT JOIN webhook_v4_audio a USING(session_id) WHERE s.state='erased' AND s.purge_at<=?1 AND (a.session_id IS NULL OR (a.state='expired' AND a.reserved_bytes=0 AND a.purge_at<=?1)) ORDER BY s.purge_at LIMIT ?2)",params![at,CLEANUP_BATCH])?;
        tx.commit()?;
        error.map_or(Ok(()), Err)
    }

    pub(crate) fn delete(&mut self, session_id: &str, at: i64) -> Result<()> {
        ensure!(
            session_owner_state(&self.inner.db, session_id)?.is_some(),
            "V4 session not found"
        );
        ensure!(self.inner.writable_wal()?, "V4 WAL headroom unavailable");
        let tx = self
            .inner
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        erase_metadata(&tx, session_id, at, self.metadata_ttl, "deleted")?;
        expire_audio(&tx, session_id, at, self.metadata_ttl)?;
        tx.commit()?;
        self.cleanup(at)
    }

    pub(crate) fn export(&self, session_id: &str, output: &Path, at: i64) -> Result<()> {
        let session = session(&self.inner.db, session_id)?.context("V4 session not found")?;
        let audio = audio(&self.inner.db, session_id)?
            .filter(|a| a.state == "complete" && a.expires_at.is_none_or(|t| t > at));
        let metadata_live = session.state == "live" && session.expires_at.is_none_or(|t| t > at);
        ensure!(
            metadata_live || audio.is_some(),
            "V4 session has no retained complete content"
        );
        let output = absolute_clean(output)?;
        ensure!(
            !output.starts_with(&self.inner.data_dir),
            "V4 export must be outside the managed data directory"
        );
        let parent = open_trusted_root(output.parent().context("missing export parent")?)?;
        let leaf = output
            .file_name()
            .context("missing export directory name")?;
        fs::mkdirat(&parent, leaf, Mode::from_raw_mode(0o700))
            .context("V4 export requires a new directory")?;
        let dir = fs::openat(&parent, leaf, DIRECTORY_FLAGS, Mode::empty())?;
        let mut created = Vec::new();
        let result = (|| -> Result<()> {
            fs::fsync(&parent)?;
            let snapshot_digest = if metadata_live {
                let bytes = session.snapshot.as_ref().context("missing V4 snapshot")?;
                created.push("snapshot.json".to_owned());
                write_private(&dir, "snapshot.json", bytes)?;
                Some(hex::encode(Sha256::digest(bytes)))
            } else {
                None
            };
            created.push("events.jsonl".to_owned());
            let mut history = new_private_file(&dir, "events.jsonl")?;
            let mut statement=self.inner.db.prepare("SELECT event_id,revision,body_sha256,method,path,raw,received_at,owner,user_email FROM webhook_v4_events WHERE session_id=?1 ORDER BY revision")?;
            let mut rows = statement.query([session_id])?;
            while let Some(row) = rows.next()? {
                let revision: u32 = row.get(1)?;
                let digest: String = row.get(2)?;
                let raw: Option<Vec<u8>> = row.get(5)?;
                let raw_file = if metadata_live {
                    if let Some(raw) = raw {
                        ensure!(
                            matches_digest(Sha256::digest(&raw).into(), &digest)?,
                            "V4 event digest mismatch"
                        );
                        let name = format!("event-{revision}.json");
                        created.push(name.clone());
                        write_private(&dir, &name, &raw)?;
                        Some(name)
                    } else {
                        None
                    }
                } else {
                    None
                };
                let verified_owner: String = row.get(7)?;
                serde_json::to_writer(
                    &mut history,
                    &json!({"event_id":row.get::<_,String>(0)?,"session_id":session_id,
                    "revision":revision,"body_sha256":digest,"method":row.get::<_,String>(3)?,"canonical_path":row.get::<_,String>(4)?,
                    "received_at":row.get::<_,i64>(6)?,"verified_owner":serde_json::from_str::<Value>(&verified_owner)?,
                    "verified_user_email":row.get::<_,Option<String>>(8)?,"raw_file":raw_file}),
                )?;
                history.write_all(b"\n")?;
            }
            history.sync_all()?;
            if let Some(a) = &audio {
                let media = self
                    .inner
                    .media
                    .as_ref()
                    .context("missing V4 media directory")?;
                let names = MediaNames::new(&a.storage_id)?;
                let mut source = open_media(media, &names.published, OFlags::RDONLY)?
                    .context("missing V4 published audio")?;
                created.push("audio.bin".to_owned());
                let mut target = new_private_file(&dir, "audio.bin")?;
                ensure!(
                    matches_digest(
                        stream_digest(&mut source, &mut target, a.descriptor.length)?,
                        &a.descriptor.sha256
                    )?,
                    "V4 audio digest mismatch"
                );
                target.sync_all()?;
            }
            let audio_email: Option<String> = if audio.is_some() {
                self.inner.db.query_row(
                    "SELECT user_email FROM webhook_v4_audio WHERE session_id=?1",
                    [session_id],
                    |row| row.get(0),
                )?
            } else {
                None
            };
            let receipt = serde_json::to_vec_pretty(
                &json!({"format_version":1,"contract_version":4,"session_id":session_id,
                "verified_owner":serde_json::from_str::<Value>(&session.owner)?,"latest_revision":session.revision,
                "action_high_water":session.high_water,"snapshot_file":snapshot_digest.as_ref().map(|_|"snapshot.json"),
                "snapshot_sha256":snapshot_digest,"snapshot_is_original_event":false,"events_file":"events.jsonl",
                "metadata_expires_at":session.expires_at,"audio":audio.as_ref().map(|a|json!({"descriptor":a.descriptor,"file":"audio.bin","expires_at":a.expires_at,"verified_user_email":audio_email}))}),
            )?;
            fs::fsync(&dir)?;
            created.push(".receipt.tmp".to_owned());
            write_private(&dir, ".receipt.tmp", &receipt)?;
            fs::renameat_with(
                &dir,
                ".receipt.tmp",
                &dir,
                "receipt.json",
                fs::RenameFlags::NOREPLACE,
            )?;
            created.push("receipt.json".to_owned());
            fs::fsync(&dir)?;
            Ok(())
        })();
        if result.is_err() {
            for name in created {
                let _ = fs::unlinkat(&dir, name.as_str(), AtFlags::empty());
            }
            let _ = fs::fsync(&dir);
            let _ = fs::unlinkat(&parent, leaf, AtFlags::REMOVEDIR);
            let _ = fs::fsync(&parent);
        }
        result
    }

    pub(crate) fn recover_inflight_outbound(&mut self, at: i64) -> Result<()> {
        ensure!(self.inner.writable_wal()?, "V4 WAL headroom unavailable");
        let tx = self
            .inner
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE webhook_v4_outbound SET state=CASE WHEN attempts<max_attempts THEN 'pending' ELSE 'failed' END, due_at=?1, updated_at=?1, last_error=coalesce(last_error,'restarted_in_flight') WHERE state='in_flight'",
            [at],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub(crate) fn claim_outbound(&mut self, at: i64) -> Result<Option<OutboundJob>> {
        ensure!(self.inner.writable_wal()?, "V4 WAL headroom unavailable");
        let tx = self
            .inner
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        loop {
            let candidate: Option<(String, String, String, String, u32, u32)> = tx
                .query_row(
                    "SELECT delivery_id,event_id,session_id,target_url,attempts,max_attempts FROM webhook_v4_outbound WHERE state='pending' AND due_at<=?1 ORDER BY due_at ASC, created_at ASC, delivery_id ASC LIMIT 1",
                    [at],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
                )
                .optional()?;
            let Some((delivery_id, event_id, session_id, target_url, attempts, max_attempts)) =
                candidate
            else {
                tx.commit()?;
                return Ok(None);
            };
            let event_row: Option<(u32, String, Option<String>, String, String, String, Option<Vec<u8>>, i64, String, Option<i64>)> = tx
                .query_row(
                    "SELECT e.revision,e.owner,e.user_email,e.body_sha256,e.method,e.path,e.raw,e.received_at,s.state,s.expires_at FROM webhook_v4_events e JOIN webhook_v4_sessions s ON s.session_id=e.session_id WHERE e.event_id=?1",
                    [&event_id],
                    |r| {
                        Ok((
                            r.get(0)?,
                            r.get(1)?,
                            r.get(2)?,
                            r.get(3)?,
                            r.get(4)?,
                            r.get(5)?,
                            r.get(6)?,
                            r.get(7)?,
                            r.get(8)?,
                            r.get(9)?,
                        ))
                    },
                )
                .optional()?;
            let Some((
                revision,
                owner,
                user_email,
                body_sha256,
                method,
                path,
                Some(raw_payload),
                received_at,
                session_state,
                expires_at,
            )) = event_row
            else {
                tx.execute(
                    "UPDATE webhook_v4_outbound SET state='cancelled',updated_at=?2,last_error='payload_unavailable' WHERE delivery_id=?1 AND state='pending'",
                    params![delivery_id, at],
                )?;
                continue;
            };
            if session_state != "live" || expires_at.is_some_and(|t| t <= at) {
                tx.execute(
                    "UPDATE webhook_v4_outbound SET state='cancelled',updated_at=?2,last_error='expired' WHERE delivery_id=?1 AND state='pending'",
                    params![delivery_id, at],
                )?;
                continue;
            }
            if attempts >= max_attempts {
                tx.execute(
                    "UPDATE webhook_v4_outbound SET state='failed',updated_at=?2,last_error=coalesce(last_error,'max_attempts_reached') WHERE delivery_id=?1 AND state='pending'",
                    params![delivery_id, at],
                )?;
                continue;
            }
            let next_attempts = attempts + 1;
            let updated = tx.execute(
                "UPDATE webhook_v4_outbound SET state='in_flight',attempts=?2,updated_at=?3 WHERE delivery_id=?1 AND state='pending'",
                params![delivery_id, next_attempts, at],
            )?;
            if updated != 1 {
                continue;
            }
            let verified_owner: Value = serde_json::from_str(&owner)?;
            tx.commit()?;
            return Ok(Some(OutboundJob {
                delivery_id,
                event_id,
                session_id,
                revision,
                method,
                path,
                body_sha256,
                received_at,
                verified_owner,
                verified_user_email: user_email,
                raw_payload,
                target_url,
                attempts: next_attempts,
            }));
        }
    }

    pub(crate) fn finish_outbound(
        &mut self,
        delivery_id: &str,
        outcome: OutboundOutcome,
        at: i64,
    ) -> Result<()> {
        ensure!(self.inner.writable_wal()?, "V4 WAL headroom unavailable");
        let tx = self
            .inner
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let current: Option<(String, u32, u32)> = tx
            .query_row(
                "SELECT state,attempts,max_attempts FROM webhook_v4_outbound WHERE delivery_id=?1",
                [delivery_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        let Some((state, attempts, max_attempts)) = current else {
            tx.commit()?;
            return Ok(());
        };
        if state != "in_flight" {
            tx.commit()?;
            return Ok(());
        }
        match outcome {
            OutboundOutcome::Delivered { status } => {
                tx.execute(
                    "UPDATE webhook_v4_outbound SET state='delivered',last_status=?2,last_error=NULL,updated_at=?3,delivered_at=?3 WHERE delivery_id=?1 AND state='in_flight'",
                    params![delivery_id, i64::from(status), at],
                )?;
            }
            OutboundOutcome::Permanent { status, error } => {
                tx.execute(
                    "UPDATE webhook_v4_outbound SET state='failed',last_status=?2,last_error=?3,updated_at=?4 WHERE delivery_id=?1 AND state='in_flight'",
                    params![delivery_id, status.map(i64::from), error, at],
                )?;
            }
            OutboundOutcome::Retryable { status, error } => {
                if attempts >= max_attempts {
                    tx.execute(
                        "UPDATE webhook_v4_outbound SET state='failed',last_status=?2,last_error=?3,updated_at=?4 WHERE delivery_id=?1 AND state='in_flight'",
                        params![delivery_id, status.map(i64::from), error, at],
                    )?;
                } else {
                    let next_due = at.saturating_add(backoff_seconds(attempts));
                    tx.execute(
                        "UPDATE webhook_v4_outbound SET state='pending',due_at=?2,last_status=?3,last_error=?4,updated_at=?5 WHERE delivery_id=?1 AND state='in_flight'",
                        params![delivery_id, next_due, status.map(i64::from), error, at],
                    )?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }
}

pub(crate) fn outbound_counts_db(db: &Connection) -> Result<OutboundCounts> {
    let available: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='webhook_v4_outbound' AND type='table')",
        [],
        |r| r.get(0),
    )?;
    if !available {
        return Ok(OutboundCounts::default());
    }
    let mut counts = OutboundCounts::default();
    let mut stmt = db.prepare("SELECT state, count(*) FROM webhook_v4_outbound GROUP BY state")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let state: String = row.get(0)?;
        let count: i64 = row.get(1)?;
        match state.as_str() {
            "pending" => counts.pending = count,
            "in_flight" => counts.in_flight = count,
            "delivered" => counts.delivered = count,
            "failed" => counts.failed = count,
            "cancelled" => counts.cancelled = count,
            _ => {}
        }
    }
    Ok(counts)
}

/// Receiver-verified request identity, never a claim that the derived snapshot
/// was signed. No prior event content is copied into destination context.
pub(crate) fn delivery_context(db: &Connection, receipt: &str) -> Result<Option<Value>> {
    let Some(event) = receipt.strip_prefix("v4:") else {
        return Ok(None);
    };
    let (session, revision, digest, method, path, owner): (String,u32,String,String,String,String) =
        db.query_row("SELECT session_id,revision,body_sha256,method,path,owner FROM webhook_v4_events WHERE event_id=?1",
            [event], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?,row.get(3)?,row.get(4)?,row.get(5)?)))?;
    Ok(Some(
        json!({"version":4,"event_id":event,"session_id":session,"revision":revision,
        "body_sha256":digest,"method":method,"path":path,
        "verified_owner":serde_json::from_str::<Value>(&owner)?,
        "disclosure":"exact_event_only","materialized_snapshot":"not_included"}),
    ))
}

#[allow(clippy::too_many_arguments)]
fn metadata(
    db: &Connection,
    data: &OwnedFd,
    config: &Config,
    operation: &webhook_v4::wire::Operation,
    raw: &Bytes,
    mutation: Mutation,
    p: &Principal,
    owner: &str,
    at: i64,
    metadata_ttl: i64,
) -> Result<Reply, V4Failure> {
    let existing:Option<(String,u32,String,String,String,String,bool,bool)>=db.query_row(
        "SELECT session_id,revision,body_sha256,method,path,owner,raw=?2,raw IS NULL FROM webhook_v4_events WHERE event_id=?1",
        params![p.event_id,raw.as_ref()],|r|Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?,r.get(5)?,r.get::<_,Option<bool>>(6)?.unwrap_or(false),r.get(7)?))).optional()?;
    if let Some((session_id, revision, digest, method, path, verified, exact, erased)) = existing {
        if session_id != p.session_id
            || digest != p.body_sha256
            || method != operation.method
            || path != operation.path
            || verified != owner
            || (!erased && !exact)
        {
            return Err(V4Failure::Conflict);
        }
        let current: Option<(String, Option<i64>)> = db
            .query_row(
                "SELECT state,expires_at FROM webhook_v4_sessions WHERE session_id=?1",
                [&session_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let (state, expires_at) = current.ok_or(V4Failure::NotFound)?;
        if erased || state == "erased" {
            return Err(V4Failure::Gone);
        }
        if let Some(expires_at) = expires_at.filter(|t| *t <= at) {
            erase_metadata(db, &session_id, expires_at, metadata_ttl, "expired")?;
            return Err(V4Failure::Gone);
        }
        return Ok(metadata_receipt(
            &p.event_id,
            &session_id,
            revision,
            &digest,
            false,
        ));
    }
    let current = session(db, &p.session_id)?;
    if let Some(current) = &current {
        if current.owner != owner {
            return Err(V4Failure::Conflict);
        }
        if current.state == "erased" {
            return Err(V4Failure::Gone);
        }
        if let Some(expires_at) = current.expires_at.filter(|t| *t <= at) {
            erase_metadata(db, &p.session_id, expires_at, metadata_ttl, "expired")?;
            return Err(V4Failure::Gone);
        }
    }
    let latest = current.as_ref().map_or(0, |s| s.revision);
    if latest == 0 && !matches!(mutation, Mutation::Create(_)) {
        return Err(V4Failure::NotFound);
    }
    if mutation.revision() != latest.checked_add(1).ok_or(V4Failure::Conflict)? {
        return Err(V4Failure::Conflict);
    }
    if let Mutation::Create(body) = &mutation {
        if body.session_id != p.session_id {
            return Err(V4Failure::Unauthorized);
        }
    }
    let prior = current
        .as_ref()
        .and_then(|s| s.snapshot.as_deref())
        .map(serde_json::from_slice::<Snapshot>)
        .transpose()
        .map_err(anyhow::Error::from)?;
    let prior_len = current
        .as_ref()
        .and_then(|s| s.snapshot.as_ref())
        .map_or(0, |s| s.len() as u64);
    // Drain approved legacy bytes locally; never rewrite a signed event or forward it.
    let legacy = mutation.required_features().sales;
    let (next, high_water) = mutation.apply(prior, current.as_ref().map_or(0, |s| s.high_water))?;
    let snapshot = serde_json::to_vec(&next).map_err(anyhow::Error::from)?;
    // Only this event's verified bytes may leave the inbox. The accumulated
    // snapshot can contain fields omitted under this event's narrower grants.
    let destinations = config
        .destinations
        .iter()
        .filter(|destination| config.v4_destinations_enabled() && destination.enabled);
    let destination_count = destinations.clone().count() as u64;
    let routing_charge = if destination_count == 0 {
        0
    } else {
        // Legacy event IDs are arbitrary strings. Their receipts are UUIDs,
        // never this reserved receipt namespace; do not adopt an ID collision.
        let collision: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM events WHERE event_id=?1 OR receipt_id=?1)",
            [format!("v4:{}", p.event_id)],
            |row| row.get(0),
        )?;
        if collision {
            return Err(V4Failure::Conflict);
        }
        let pending: u64 = db.query_row(
            "SELECT pending FROM usage_counters WHERE singleton=1",
            [],
            |row| nonnegative_int(row, 0),
        )?;
        if pending.saturating_add(destination_count) > u64::from(config.max_pending) {
            return Err(V4Failure::Full);
        }
        destinations
            .clone()
            .try_fold(raw.len() as u64 + RECORD_CHARGE, |total, destination| {
                Ok::<_, anyhow::Error>(total + crate::store::Store::delivery_charge(destination)?)
            })?
    };
    let outbound_hook = config
        .webhook_v4
        .as_ref()
        .filter(|_| !legacy)
        .filter(|settings| settings.auth_mode == AuthMode::Operations)
        .and_then(|settings| settings.outbound_webhook.as_ref())
        .filter(|hook| hook.enabled);
    if outbound_hook.is_some() {
        let pending_outbound: u64 = db.query_row(
            "SELECT count(*) FROM webhook_v4_outbound WHERE state IN ('pending','in_flight')",
            [],
            |row| nonnegative_int(row, 0),
        )?;
        if pending_outbound >= u64::from(config.max_pending) {
            return Err(V4Failure::Full);
        }
    }
    let records = 1 + u64::from(current.is_none());
    let written = (raw.len() as u64)
        .saturating_add(snapshot.len() as u64)
        .saturating_add(RECORD_CHARGE * records);
    capacity(
        db,
        data,
        config,
        written.saturating_add(routing_charge),
        prior_len,
        records + u64::from(destination_count != 0),
    )?;
    let expires_at = if latest == 0 {
        config
            .webhook_v4
            .as_ref()
            .unwrap()
            .retention_seconds
            .map(|ttl| deadline(at, ttl))
            .transpose()?
    } else {
        current.as_ref().unwrap().expires_at
    };
    if current.is_none() {
        db.execute("INSERT INTO webhook_v4_sessions(session_id,owner,latest_revision,action_high_water,snapshot,state,admitted_at,completed_at,expires_at) VALUES(?1,?2,?3,?4,?5,'live',?6,?6,?7)",params![p.session_id,owner,next.revision,high_water,snapshot,at,expires_at])?;
    } else {
        db.execute("UPDATE webhook_v4_sessions SET latest_revision=?2,action_high_water=?3,snapshot=?4,state='live',completed_at=coalesce(completed_at,?5),expires_at=?6 WHERE session_id=?1",params![p.session_id,next.revision,high_water,snapshot,at,expires_at])?;
    }
    db.execute("INSERT INTO webhook_v4_events(event_id,session_id,revision,owner,user_email,body_sha256,method,path,raw,received_at) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)",params![p.event_id,p.session_id,next.revision,owner,p.user_email,p.body_sha256,operation.method,operation.path,raw.as_ref(),at])?;
    if let Some(hook) = outbound_hook {
        let delivery_id = Uuid::new_v4().to_string();
        db.execute(
            "INSERT INTO webhook_v4_outbound(delivery_id,event_id,session_id,target_url,state,attempts,max_attempts,due_at,created_at,updated_at) VALUES(?1,?2,?3,?4,'pending',0,?5,?6,?6,?6)",
            params![delivery_id, p.event_id, p.session_id, hook.url, hook.max_attempts, at],
        )?;
    }
    if destination_count != 0 {
        let receipt = format!("v4:{}", p.event_id);
        let expiry = expires_at.unwrap_or(i64::MAX);
        // The delivery receipt inherits V4 retention, including permanent
        // retention; the legacy Consumer seven-day default is not applicable.
        db.execute("INSERT INTO events(receipt_id,event_id,meeting_id,received_at,expires_at,metadata_expires_at,test,disposition,digest,raw) VALUES(?1,?2,?3,?4,?5,?6,0,'received',?7,?8)",
            params![receipt,format!("v4:{}",p.event_id),format!("v4:{}",p.session_id),at,expiry,
                expiry.saturating_add(metadata_ttl),p.body_sha256,raw.as_ref()])?;
        for destination in destinations {
            crate::store::Store::add_delivery(db, &receipt, destination, 0, at)?;
        }
    }
    Ok(metadata_receipt(
        &p.event_id,
        &p.session_id,
        next.revision,
        &p.body_sha256,
        true,
    ))
}

#[allow(clippy::too_many_arguments)]
fn audio_request(
    db: &Connection,
    data: &OwnedFd,
    media: Option<&OwnedFd>,
    config: &Config,
    operation: &webhook_v4::wire::Operation,
    raw: &Bytes,
    content_range: Option<&str>,
    payload: Payload,
    p: &Principal,
    owner: &str,
    at: i64,
    metadata_ttl: i64,
) -> Result<Reply, V4Failure> {
    let current = session_owner_state(db, &p.session_id)?;
    if current
        .as_ref()
        .is_some_and(|(verified, _)| verified != owner)
    {
        return Err(V4Failure::Conflict);
    }
    let existing = audio(db, &p.session_id)?;
    // Check artifact attribution before disclosing even an expired descriptor.
    if existing
        .as_ref()
        .is_some_and(|a| a.descriptor.artifact_id != p.event_id)
    {
        return Err(V4Failure::Conflict);
    }
    if let Payload::AudioInit(descriptor) = &payload {
        if descriptor.artifact_id != p.event_id {
            return Err(V4Failure::Unauthorized);
        }
    }
    if let Some(a) = &existing {
        if a.state == "expired" {
            return Err(V4Failure::Gone);
        }
        if let Some(expires_at) = a.expires_at.filter(|t| *t <= at) {
            expire_audio(db, &p.session_id, expires_at, metadata_ttl)?;
            return Err(V4Failure::Gone);
        }
    }
    if let Payload::AudioInit(descriptor) = payload {
        if let Some(existing) = existing {
            return if existing.descriptor == descriptor {
                Ok(existing.receipt(&p.session_id, false))
            } else {
                Err(V4Failure::Conflict)
            };
        }
        if current.as_ref().is_some_and(|(_, state)| state == "erased") {
            return Err(V4Failure::Gone);
        }
        if descriptor.length > config.webhook_v4.as_ref().unwrap().max_artifact_bytes {
            return Err(V4Failure::TooLarge);
        }
        let artifact_used: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM webhook_v4_audio WHERE artifact_id=?1)",
            [&descriptor.artifact_id],
            |r| r.get(0),
        )?;
        if artifact_used {
            return Err(V4Failure::Conflict);
        }
        let records = 1 + u64::from(current.is_none());
        capacity(
            db,
            data,
            config,
            descriptor.length.saturating_add(RECORD_CHARGE * records),
            0,
            records,
        )?;
        let expires_at = deadline(at, config.webhook_v4.as_ref().unwrap().upload_ttl_seconds)?;
        let storage_id = Uuid::new_v4().simple().to_string();
        if current.is_none() {
            db.execute("INSERT INTO webhook_v4_sessions(session_id,owner,state,admitted_at) VALUES(?1,?2,'shell',?3)",params![p.session_id,owner,at])?;
        }
        db.execute("INSERT INTO webhook_v4_audio(session_id,artifact_id,length,sha256,media_type,storage_id,reserved_bytes,state,admitted_at,expires_at,user_email) VALUES(?1,?2,?3,?4,?5,?6,?3,'uploading',?7,?8,?9)",params![p.session_id,descriptor.artifact_id,descriptor.length as i64,descriptor.sha256,descriptor.media_type,storage_id,at,expires_at,p.user_email])?;
        return Ok(Audio {
            descriptor,
            storage_id,
            received: 0,
            state: "uploading".into(),
            expires_at: Some(expires_at),
        }
        .receipt(&p.session_id, true));
    }
    let mut existing = existing.ok_or(V4Failure::NotFound)?;
    match operation.kind {
        Kind::AudioStatus => Ok(existing.receipt(&p.session_id, false)),
        Kind::AudioChunk(index) => {
            let offset = index
                .checked_mul(CHUNK_SIZE as u64)
                .ok_or(V4Failure::Conflict)?;
            if offset >= existing.descriptor.length || offset > existing.received {
                return Err(V4Failure::Conflict);
            }
            let length = (existing.descriptor.length - offset).min(CHUNK_SIZE as u64);
            if raw.len() as u64 != length
                || content_range
                    != Some(
                        format!(
                            "bytes {offset}-{}/{}",
                            offset + length - 1,
                            existing.descriptor.length
                        )
                        .as_str(),
                    )
            {
                return Err(V4Failure::Invalid);
            }
            let media = media.context("missing V4 media directory")?;
            let names = MediaNames::new(&existing.storage_id)?;
            if offset < existing.received {
                let mut file = if existing.received == existing.descriptor.length {
                    match open_media(media, &names.published, OFlags::RDONLY)? {
                        Some(file) => {
                            exact_length(&file, existing.received)?;
                            file
                        }
                        None if existing.state == "uploading" => {
                            recovery_part(media, &names.part, existing.received)?
                        }
                        None => return Err(anyhow::anyhow!("missing V4 published audio").into()),
                    }
                } else {
                    recovery_part(media, &names.part, existing.received)?
                };
                if !matches_bytes(&mut file, offset, raw)? {
                    return Err(V4Failure::Conflict);
                }
                return Ok(existing.receipt(&p.session_id, false));
            }
            let prior = open_part(media, &names.part, existing.received)?;
            let used = total_usage(db)?;
            if !has_headroom(
                data,
                config.min_free_bytes,
                used.unwritten.saturating_add(RECORD_CHARGE),
            )? {
                return Err(V4Failure::Full);
            }
            let mut file = match prior {
                Some(file) => file,
                None => new_private_file(media, &names.part)?,
            };
            append_chunk(media, &mut file, existing.received, raw)?;
            let next = existing.received + length;
            ensure_changed(db.execute("UPDATE webhook_v4_audio SET received_bytes=?2 WHERE session_id=?1 AND state='uploading' AND received_bytes=?3",params![p.session_id,next as i64,existing.received as i64])?)?;
            existing.received = next;
            Ok(existing.receipt(&p.session_id, false))
        }
        Kind::AudioComplete => {
            if existing.state == "complete" {
                return Ok(existing.receipt(&p.session_id, false));
            }
            if existing.received != existing.descriptor.length {
                return Err(V4Failure::Conflict);
            }
            let expires_at = config
                .webhook_v4
                .as_ref()
                .unwrap()
                .retention_seconds
                .map(|ttl| deadline(at, ttl))
                .transpose()?;
            let names = MediaNames::new(&existing.storage_id)?;
            if !verify_and_publish(
                media.context("missing V4 media directory")?,
                &names,
                existing.descriptor.length,
                &existing.descriptor.sha256,
            )? {
                return Err(V4Failure::HashMismatch);
            }
            ensure_changed(db.execute("UPDATE webhook_v4_audio SET state='complete',completed_at=?2,expires_at=?3 WHERE session_id=?1 AND state='uploading'",params![p.session_id,at,expires_at])?)?;
            existing.state = "complete".into();
            existing.expires_at = expires_at;
            Ok(existing.receipt(&p.session_id, false))
        }
        _ => Err(V4Failure::Invalid),
    }
}

#[cfg(test)]
mod tests;
