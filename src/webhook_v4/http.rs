use super::{
    Failure, Principal, Reply, Request, Runtime,
    auth::{Auth, Verified, single},
    wire::{Kind, Operation, Payload},
};
use crate::{enterprise_http::Clock, enterprise_store::v4::V4Store, intake::Secrets};
use axum::{
    Json, Router,
    body::{Body, to_bytes},
    extract::State,
    http::{Request as HttpRequest, StatusCode, header},
    response::{IntoResponse, Response},
    routing::any,
};
use sha2::{Digest, Sha256};
use std::{
    sync::{Arc, mpsc},
    time::{Duration, Instant},
};
use tokio::{
    sync::{OwnedSemaphorePermit, Semaphore, oneshot},
    task::JoinHandle,
};

struct Job {
    request: Request,
    principal: Principal,
    reply: oneshot::Sender<Result<Reply, Failure>>,
    _permit: OwnedSemaphorePermit,
}
#[derive(Clone)]
struct App {
    runtime: Runtime,
    auth: Arc<Auth>,
    tx: mpsc::SyncSender<Job>,
    permits: Arc<Semaphore>,
    clock: Clock,
}
pub(crate) struct Background {
    stop: Option<oneshot::Sender<()>>,
    task: JoinHandle<()>,
    _tx: mpsc::SyncSender<Job>,
}
impl Background {
    pub(crate) async fn shutdown(mut self) -> anyhow::Result<()> {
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
    let slots = runtime
        .as_ref()
        .map_or(1, |r| r.config.max_concurrent_requests);
    let (tx, rx) = mpsc::sync_channel::<Job>(slots);
    let (stop, mut stopping) = oneshot::channel();
    let task = tokio::task::spawn_blocking(move || {
        let mut maintenance = Instant::now();
        let mut drain = false;
        loop {
            if stopping.try_recv().is_ok() {
                drain = true;
            }
            if Instant::now() >= maintenance {
                if store.expire(clock.now()).is_err() {
                    eprintln!("V4 retention cleanup unavailable");
                }
                maintenance = Instant::now() + Duration::from_secs(1);
            }
            let job = if drain {
                match rx.try_recv() {
                    Ok(job) => job,
                    Err(_) => break,
                }
            } else {
                match rx.recv_timeout(Duration::from_millis(100)) {
                    Ok(job) => job,
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => break,
                }
            };
            let at = clock.now();
            let result = if job.principal.exp <= at {
                Err(Failure::Unauthorized)
            } else {
                store.execute(job.request, job.principal, at)
            };
            let _ = job.reply.send(result);
        }
    });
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
                clock,
            }),
        _ => Router::new(),
    };
    Ok((
        router,
        Background {
            stop: Some(stop),
            task,
            _tx: tx,
        },
    ))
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
    }
    response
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
    if request.uri().query().is_some() {
        return failure(Failure::Invalid);
    }
    let Some(operation) = Operation::parse(request.method().as_str(), request.uri().path()) else {
        return failure(Failure::Invalid);
    };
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
    match app.tx.try_send(Job {
        request,
        principal,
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
        Ok(Ok(reply)) => protect(
            (
                if reply.created {
                    StatusCode::CREATED
                } else {
                    StatusCode::OK
                },
                Json(reply.body),
            )
                .into_response(),
        ),
        Ok(Err(f)) => failure(f),
        Err(_) => error(StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
    }
}

#[cfg(test)]
mod tests;
