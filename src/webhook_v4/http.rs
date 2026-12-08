use super::{
    AuthMode, Failure, Principal, Reply, Request, Runtime,
    auth::{Auth, Verified, single},
    outbound::{self, OutboundJob, OutboundOutcome, OutboundSecret},
    wire::{Kind, Operation, Payload},
};
use crate::{
    config::AdmissionMode, enterprise_http::Clock, enterprise_store::v4::V4Store, intake::Secrets,
};
use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::State,
    http::{HeaderMap, Request as HttpRequest, StatusCode, header},
    response::{IntoResponse, Response},
    routing::any,
};
use sha2::{Digest, Sha256};
use std::{
    sync::{Arc, Mutex, mpsc},
    time::{Duration, Instant},
};
use tokio::{
    sync::{Notify, OwnedSemaphorePermit, Semaphore, oneshot},
    task::JoinHandle,
};
use tokio_util::sync::CancellationToken;

enum StoreCommand {
    Execute {
        request: Box<Request>,
        principal: Box<Principal>,
        reply: oneshot::Sender<Result<Reply, Failure>>,
        _permit: OwnedSemaphorePermit,
    },
    ClaimOutbound {
        reply: oneshot::Sender<anyhow::Result<Option<OutboundJob>>>,
    },
    FinishOutbound {
        delivery_id: String,
        outcome: OutboundOutcome,
        reply: oneshot::Sender<anyhow::Result<()>>,
    },
}

struct RateLimiter {
    rate_per_sec: f64,
    capacity: f64,
    state: Mutex<(f64, Instant)>,
}

impl RateLimiter {
    fn new(max_rps: u32) -> Self {
        let rate = f64::from(max_rps.max(1));
        let capacity = (rate * 2.0).max(2.0);
        Self {
            rate_per_sec: rate,
            capacity,
            state: Mutex::new((capacity, Instant::now())),
        }
    }

    fn allow(&self) -> bool {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let now = Instant::now();
        let elapsed = now.saturating_duration_since(guard.1).as_secs_f64();
        guard.0 = (guard.0 + elapsed * self.rate_per_sec).min(self.capacity);
        guard.1 = now;
        if guard.0 >= 1.0 {
            guard.0 -= 1.0;
            true
        } else {
            false
        }
    }
}

#[derive(Clone)]
struct App {
    runtime: Runtime,
    auth: Arc<Auth>,
    tx: mpsc::SyncSender<StoreCommand>,
    permits: Arc<Semaphore>,
    limiter: Arc<RateLimiter>,
    outbound_notify: Option<Arc<Notify>>,
    clock: Clock,
}
pub(crate) struct Background {
    cancel: CancellationToken,
    outbound_task: Option<JoinHandle<()>>,
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
    _tx: mpsc::SyncSender<StoreCommand>,
}
impl Background {
    pub(crate) async fn shutdown(mut self) -> anyhow::Result<()> {
        self.cancel.cancel();
        if let Some(outbound) = self.outbound_task.take() {
            let _ = outbound.await;
        }
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        self.task.await?;
        Ok(())
    }
}
pub(crate) fn start(
    mut store: V4Store,
    secrets: Option<Arc<Secrets>>,
    clock: Clock,
) -> anyhow::Result<(Router, Background)> {
    let runtime = store.runtime().cloned();
    let auth = runtime.clone().map(|r| Auth::new(r, secrets)).transpose()?;
    let outbound_cfg = runtime
        .as_ref()
        .filter(|r| r.settings().auth_mode == AuthMode::Operations)
        .and_then(|r| r.settings().outbound_webhook.as_ref())
        .filter(|hook| hook.enabled)
        .cloned();
    let outbound_secret = outbound_cfg
        .as_ref()
        .map(|hook| OutboundSecret::load(&hook.secret_env))
        .transpose()?
        .map(Arc::new);
    if outbound_cfg.is_some() {
        store.recover_inflight_outbound(clock.now())?;
    }
    let slots = runtime
        .as_ref()
        .map_or(1, |r| r.config.max_concurrent_requests);
    let max_rps = runtime
        .as_ref()
        .map_or(60, |r| r.config.max_requests_per_second);
    let (tx, rx) = mpsc::sync_channel::<StoreCommand>(slots.saturating_add(4));
    let (stop, mut stopping) = oneshot::channel();
    let store_clock = clock;
    let task = tokio::task::spawn_blocking(move || {
        let mut maintenance = Instant::now();
        let mut drain = false;
        loop {
            if stopping.try_recv().is_ok() {
                drain = true;
            }
            if Instant::now() >= maintenance {
                if store.expire(store_clock.now()).is_err() {
                    eprintln!("V4 retention cleanup unavailable");
                }
                maintenance = Instant::now() + Duration::from_secs(1);
            }
            let cmd = if drain {
                match rx.try_recv() {
                    Ok(cmd) => cmd,
                    Err(_) => break,
                }
            } else {
                match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(cmd) => cmd,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            };
            let at = store_clock.now();
            match cmd {
                StoreCommand::Execute {
                    request,
                    principal,
                    reply,
                    _permit,
                } => {
                    let result = if principal.exp <= at {
                        Err(Failure::Unauthorized)
                    } else {
                        store.execute(*request, *principal, at)
                    };
                    let _ = reply.send(result);
                }
                StoreCommand::ClaimOutbound { reply } => {
                    let _ = reply.send(store.claim_outbound(at));
                }
                StoreCommand::FinishOutbound {
                    delivery_id,
                    outcome,
                    reply,
                } => {
                    let _ = reply.send(store.finish_outbound(&delivery_id, outcome, at));
                }
            }
        }
    });
    let cancel = CancellationToken::new();
    let (outbound_notify, outbound_task) = match (outbound_cfg, outbound_secret) {
        (Some(hook), Some(secret)) => {
            let notify = Arc::new(Notify::new());
            let task = tokio::spawn(run_outbound_worker(
                tx.clone(),
                secret,
                hook.timeout_seconds,
                clock,
                notify.clone(),
                cancel.clone(),
            ));
            (Some(notify), Some(task))
        }
        _ => (None, None),
    };
    let router = match (runtime, auth) {
        (Some(runtime), Some(auth)) => Router::new()
            .route("/v4", any(handle))
            .route("/v4/", any(handle))
            .route("/v4/{*path}", any(handle))
            .with_state(App {
                runtime,
                auth: Arc::new(auth),
                tx: tx.clone(),
                permits: Arc::new(Semaphore::new(slots)),
                limiter: Arc::new(RateLimiter::new(max_rps)),
                outbound_notify,
                clock,
            }),
        _ => Router::new(),
    };
    Ok((
        router,
        Background {
            cancel,
            outbound_task,
            stop: Some(stop),
            task,
            _tx: tx,
        },
    ))
}

async fn run_outbound_worker(
    tx: mpsc::SyncSender<StoreCommand>,
    secret: Arc<OutboundSecret>,
    timeout_seconds: u64,
    clock: Clock,
    notify: Arc<Notify>,
    cancel: CancellationToken,
) {
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tokio::select! {
            _ = cancel.cancelled() => break,
            _ = notify.notified() => {}
            _ = tick.tick() => {}
        }
        loop {
            if cancel.is_cancelled() {
                return;
            }
            let (reply_tx, reply_rx) = oneshot::channel();
            if tx
                .try_send(StoreCommand::ClaimOutbound { reply: reply_tx })
                .is_err()
            {
                break;
            }
            let job = match reply_rx.await {
                Ok(Ok(Some(job))) => job,
                Ok(Ok(None)) => break,
                Ok(Err(_)) | Err(_) => {
                    eprintln!("V4 outbound queue claim unavailable");
                    break;
                }
            };
            let outcome = tokio::select! {
                _ = cancel.cancelled() => return,
                result = outbound::deliver(&job, &secret, timeout_seconds, clock.now()) => result,
            };
            let (done_tx, done_rx) = oneshot::channel();
            if tx
                .send(StoreCommand::FinishOutbound {
                    delivery_id: job.delivery_id,
                    outcome,
                    reply: done_tx,
                })
                .is_err()
            {
                return;
            }
            let _ = done_rx.await;
        }
    }
}
fn protect(mut response: Response) -> Response {
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        header::HeaderValue::from_static("no-store"),
    );
    response.headers_mut().insert(
        header::X_CONTENT_TYPE_OPTIONS,
        header::HeaderValue::from_static("nosniff"),
    );
    response
}
fn error(status: StatusCode, code: &'static str) -> Response {
    let mut response = protect((status, Json(serde_json::json!({"error":code}))).into_response());
    if status == StatusCode::TOO_MANY_REQUESTS {
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, header::HeaderValue::from_static("1"));
    } else if status == StatusCode::SERVICE_UNAVAILABLE {
        response
            .headers_mut()
            .insert(header::RETRY_AFTER, header::HeaderValue::from_static("30"));
    }
    response
}

fn has_expected_credential_headers(mode: AuthMode, headers: &HeaderMap) -> bool {
    match mode {
        AuthMode::Operations => single(headers, "authorization")
            .and_then(|v| v.strip_prefix("Bearer "))
            .is_some_and(|token| !token.is_empty()),
        AuthMode::Consumer => {
            single(headers, "webhook-id").is_some()
                && single(headers, "webhook-timestamp").is_some()
                && single(headers, "webhook-signature").is_some()
        }
    }
}
fn failure(f: Failure) -> Response {
    let (status, code) = match f {
        Failure::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
        Failure::Forbidden => (StatusCode::FORBIDDEN, "forbidden"),
        Failure::Invalid => (StatusCode::BAD_REQUEST, "invalid"),
        Failure::NotFound => (StatusCode::NOT_FOUND, "not_found"),
        Failure::Conflict => (StatusCode::CONFLICT, "conflict"),
        Failure::Gone => (StatusCode::GONE, "gone"),
        Failure::HashMismatch => (StatusCode::UNPROCESSABLE_ENTITY, "hash_mismatch"),
        Failure::TooLarge => (StatusCode::PAYLOAD_TOO_LARGE, "too_large"),
        Failure::Full => (StatusCode::INSUFFICIENT_STORAGE, "storage_full"),
        Failure::Unavailable(_) => (StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
    };
    error(status, code)
}
async fn handle(State(app): State<App>, request: HttpRequest<Body>) -> Response {
    if app.runtime.config.admission_mode == AdmissionMode::HealthOnly {
        return error(StatusCode::SERVICE_UNAVAILABLE, "maintenance");
    }
    if !app.limiter.allow() {
        return error(StatusCode::TOO_MANY_REQUESTS, "busy");
    }
    if request.uri().query().is_some() {
        return failure(Failure::Invalid);
    }
    let Some(operation) = Operation::parse(request.method().as_str(), request.uri().path()) else {
        return failure(Failure::Invalid);
    };
    if app.runtime.config.admission_mode == AdmissionMode::QualificationOnly
        && operation.kind != Kind::Check
    {
        return error(StatusCode::SERVICE_UNAVAILABLE, "maintenance");
    }
    let (parts, body) = request.into_parts();
    for name in parts.headers.keys() {
        if parts.headers.get_all(name).iter().count() != 1 {
            return failure(Failure::Invalid);
        }
    }
    if parts.headers.contains_key(header::CONTENT_ENCODING) {
        return error(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "unsupported_content_encoding",
        );
    }
    if !has_expected_credential_headers(app.runtime.settings().auth_mode, &parts.headers) {
        return failure(Failure::Unauthorized);
    }
    let empty = matches!(
        operation.kind,
        Kind::Check | Kind::AudioStatus | Kind::AudioComplete
    );
    let media = single(&parts.headers, "content-type");
    if empty {
        if media.is_some() {
            return failure(Failure::Invalid);
        }
    } else {
        let expected = if matches!(operation.kind, Kind::AudioChunk(_)) {
            "application/octet-stream"
        } else {
            "application/json"
        };
        if !media.is_some_and(|m| {
            m.split(';')
                .next()
                .is_some_and(|v| v.trim().eq_ignore_ascii_case(expected))
        }) {
            return error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "unsupported_media_type");
        }
    }
    let permit = match app.permits.clone().try_acquire_owned() {
        Ok(p) => p,
        Err(_) => return error(StatusCode::TOO_MANY_REQUESTS, "busy"),
    };
    let limit = 1 << 20;
    let raw = match tokio::time::timeout(Duration::from_secs(15), to_bytes(body, limit)).await {
        Ok(Ok(raw)) => raw,
        Ok(Err(_)) => return failure(Failure::TooLarge),
        Err(_) => return error(StatusCode::REQUEST_TIMEOUT, "timeout"),
    };
    let payload = match Payload::parse(&operation, &raw) {
        Ok(p) => p,
        Err(_) => return failure(Failure::Invalid),
    };
    let chunk = matches!(operation.kind, Kind::AudioChunk(_));
    let content_range = single(&parts.headers, "content-range").map(str::to_owned);
    if chunk {
        let digest = hex::encode(Sha256::digest(&raw));
        if single(&parts.headers, "x-aurora-chunk-sha256") != Some(digest.as_str()) {
            return failure(Failure::HashMismatch);
        }
        if content_range.is_none() {
            return failure(Failure::Invalid);
        }
    } else if content_range.is_some() || parts.headers.contains_key("x-aurora-chunk-sha256") {
        return failure(Failure::Invalid);
    }
    let request = Request {
        operation,
        payload,
        raw,
        content_range,
    };
    let verified = match app.auth.verify(&parts.headers, &request, app.clock.now()) {
        Ok(p) => p,
        Err(f) => return failure(f),
    };
    let principal = match verified {
        Verified::Check => {
            let mut ready = serde_json::json!({"version":4,"state":"ready","auth_mode":app.runtime.settings().auth_mode,"binding_sha256":app.runtime.binding_sha256,"chunk_size":1<<20});
            if app.runtime.settings().auth_mode == super::AuthMode::Operations {
                ready["attribution_version"] = serde_json::json!(super::ATTRIBUTION_VERSION);
            }
            return protect(Json(ready).into_response());
        }
        Verified::Data(principal) => principal,
    };
    let (reply, rx) = oneshot::channel();
    match app.tx.try_send(StoreCommand::Execute {
        request: Box::new(request),
        principal: Box::new(principal),
        reply,
        _permit: permit,
    }) {
        Ok(()) => {}
        Err(mpsc::TrySendError::Full(_)) => return error(StatusCode::TOO_MANY_REQUESTS, "busy"),
        Err(mpsc::TrySendError::Disconnected(_)) => {
            return error(StatusCode::SERVICE_UNAVAILABLE, "unavailable");
        }
    }
    match rx.await {
        Ok(Ok(reply)) => {
            if reply.created
                && let Some(notify) = &app.outbound_notify
            {
                notify.notify_one();
            }
            protect(
                (
                    if reply.created {
                        StatusCode::CREATED
                    } else {
                        StatusCode::OK
                    },
                    Json(reply.body),
                )
                    .into_response(),
            )
        }
        Ok(Err(f)) => failure(f),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
    }
}

#[cfg(test)]
mod tests;
