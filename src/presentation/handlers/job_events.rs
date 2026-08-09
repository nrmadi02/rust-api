use axum::Error as AxumError;
use axum::extract::{Path, State};
use axum::response::sse::{Event, KeepAlive, Sse};
use futures_util::StreamExt;
use futures_util::stream::Stream;
use tokio_stream::wrappers::BroadcastStream;
use tokio_stream::wrappers::errors::BroadcastStreamRecvError;
use uuid::Uuid;

use crate::application::job_events::JobStatusEvent;
use crate::presentation::middleware::auth::AuthUser;
use crate::presentation::response::error::AppError;
use crate::presentation::state::AppState;

/// GET /api/v1/convert/jobs/{id}/events — SSE stream status update.
///
/// Order is intentional to close the race between DB read and subscribe:
/// 1. Subscribe first so any terminal broadcast after this point is buffered.
/// 2. Ownership / existence check (HTTP 404 for not-found & not-owner).
/// 3. Replay current DB status as the first SSE event.
/// 4. Forward broadcast events until terminal (or re-query DB on lag).
#[utoipa::path(
    get,
    path = "/api/v1/convert/jobs/{id}/events",
    tag = "Conversion",
    security(
        ("bearerAuth" = []),
    ),
    params(
        ("id" = Uuid, Path, description = "Conversion job id"),
    ),
    responses(
        (status = 200, description = "SSE stream of job status updates (text/event-stream)"),
        (status = 401, description = "Unauthorized"),
        (status = 404, description = "Job not found"),
        (status = 500, description = "Internal server error"),
    )
)]
pub async fn stream_job_events(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(job_id): Path<Uuid>,
) -> Result<Sse<impl Stream<Item = Result<Event, AxumError>>>, AppError> {
    // 1. Subscribe FIRST — creates the channel so worker broadcasts after this
    //    point are never dropped as "no subscribers".
    let rx = state.job_event_broadcaster.subscribe(job_id).await;

    // 2. Ownership / existence check AFTER subscribe. Map not-found & not-owner
    //    to HTTP 404 (matches OpenAPI). Clean up the empty channel we just made
    //    so a 404 path does not leak HashMap entries.
    let job = match state
        .conversion_service
        .get_conversion_job_status(job_id, auth.user_id)
        .await
    {
        Ok(job) => job,
        Err(err) => {
            state.job_event_broadcaster.cleanup(job_id).await;
            return Err(AppError::from(err));
        }
    };

    let initial_event = JobStatusEvent::from_job(&job);
    let is_terminal = initial_event.is_terminal();
    let mut broadcast_stream = BroadcastStream::new(rx);
    let conversion_service = state.conversion_service.clone();
    let user_id = auth.user_id;

    let stream = async_stream::stream! {
        // 3. Replay current DB status as the first event.
        let event = Event::default()
            .event("status")
            .json_data(&initial_event)
            .unwrap_or_else(|_| Event::default().event("status").data("{}"));
        yield Ok::<Event, AxumError>(event);

        if is_terminal {
            yield Ok::<Event, AxumError>(
                Event::default().event("end").data("stream closed (terminal)"),
            );
            return;
        }

        // 4. Forward broadcast events. On lag, fall back to a fresh DB read so a
        //    dropped terminal event cannot hang the client forever.
        while let Some(item) = broadcast_stream.next().await {
            let event = match item {
                Ok(event) => event,
                Err(BroadcastStreamRecvError::Lagged(_)) => {
                    match conversion_service
                        .get_conversion_job_status(job_id, user_id)
                        .await
                    {
                        Ok(fresh) => {
                            let fresh_event = JobStatusEvent::from_job(&fresh);
                            let sse_event = Event::default()
                                .event("status")
                                .json_data(&fresh_event)
                                .unwrap_or_else(|_| {
                                    Event::default().event("status").data("{}")
                                });
                            yield Ok::<Event, AxumError>(sse_event);
                            if fresh_event.is_terminal() {
                                yield Ok::<Event, AxumError>(
                                    Event::default().event("end").data("stream closed"),
                                );
                                break;
                            }
                            continue;
                        }
                        Err(_) => continue,
                    }
                }
            };

            let sse_event = Event::default()
                .event("status")
                .json_data(&event)
                .unwrap_or_else(|_| Event::default().event("status").data("{}"));
            yield Ok::<Event, AxumError>(sse_event);

            if event.is_terminal() {
                yield Ok::<Event, AxumError>(
                    Event::default().event("end").data("stream closed"),
                );
                break;
            }
        }
    };

    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}
