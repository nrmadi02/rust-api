use std::collections::HashMap;
use std::sync::Arc;

use chrono::{DateTime, Utc};
use serde::Serialize;
use tokio::sync::{RwLock, broadcast};
use uuid::Uuid;

use crate::domain::conversion_job::{ConversionJob, JobStatus};

/// Kapasitas default channel broadcast per job. Cukup untuk beberapa event status
/// plus reconnect buffering.
pub const JOB_EVENT_CHANNEL_CAPACITY: usize = 16;

/// Event status konversi yang di-publish ke SSE. `status` menggunakan enum
/// `JobStatus` dan diserialisasi sebagai snake_case string.
#[derive(Debug, Clone, Serialize)]
pub struct JobStatusEvent {
    pub job_id: Uuid,
    pub status: JobStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output_file: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_message: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i32>,
    pub updated_at: DateTime<Utc>,
}

impl JobStatusEvent {
    pub fn from_job(job: &ConversionJob) -> Self {
        Self {
            job_id: job.id,
            status: job.status,
            output_file: job.output_file.clone(),
            error_message: job.error_message.clone(),
            duration_ms: job.duration_ms,
            updated_at: Utc::now(),
        }
    }

    pub fn is_terminal(&self) -> bool {
        self.status.is_terminal()
    }
}

/// Broadcaster event status per job, dibungkus `tokio::sync::broadcast`.
/// Channel dibuat on-demand per `job_id` saat ada subscriber, dan di-cleanup
/// setelah job terminal (setelah grace period oleh pemanggil).
#[derive(Debug)]
pub struct JobEventBroadcaster {
    channels: Arc<RwLock<HashMap<Uuid, broadcast::Sender<JobStatusEvent>>>>,
    capacity: usize,
}

impl Default for JobEventBroadcaster {
    fn default() -> Self {
        Self::new(JOB_EVENT_CHANNEL_CAPACITY)
    }
}

impl JobEventBroadcaster {
    pub fn new(capacity: usize) -> Self {
        Self {
            channels: Arc::new(RwLock::new(HashMap::new())),
            capacity,
        }
    }

    /// Subscribe ke channel job. Membuat channel baru kalau belum ada.
    pub async fn subscribe(&self, job_id: Uuid) -> broadcast::Receiver<JobStatusEvent> {
        let mut channels = self.channels.write().await;
        if let Some(sender) = channels.get(&job_id) {
            return sender.subscribe();
        }
        let (sender, receiver) = broadcast::channel(self.capacity);
        channels.insert(job_id, sender);
        receiver
    }

    /// Broadcast event ke semua subscriber channel job. No-op kalau tidak ada subscriber.
    pub async fn broadcast(&self, event: &JobStatusEvent) {
        let channels = self.channels.read().await;
        if let Some(sender) = channels.get(&event.job_id) {
            let _ = sender.send(event.clone());
        }
    }

    /// Hapus channel job (dipanggil setelah grace period terminal).
    pub async fn cleanup(&self, job_id: Uuid) {
        let mut channels = self.channels.write().await;
        channels.remove(&job_id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::conversion_job::{ConversionJob, JobType};

    #[tokio::test]
    async fn broadcast_reaches_subscriber() {
        let broadcaster = JobEventBroadcaster::new(16);
        let job = ConversionJob::new(Uuid::new_v4(), JobType::PdfToWord, "in.pdf".into());

        let mut rx = broadcaster.subscribe(job.id).await;
        let event = JobStatusEvent::from_job(&job);
        broadcaster.broadcast(&event).await;

        let received = rx.recv().await.expect("event received");
        assert_eq!(received.job_id, job.id);
        assert_eq!(received.status, JobStatus::Draft);
    }

    #[tokio::test]
    async fn broadcast_without_subscriber_is_noop() {
        let broadcaster = JobEventBroadcaster::new(16);
        let job = ConversionJob::new(Uuid::new_v4(), JobType::PdfToWord, "in.pdf".into());
        let event = JobStatusEvent::from_job(&job);
        // Harus tidak panic.
        broadcaster.broadcast(&event).await;
    }

    #[tokio::test]
    async fn multiple_subscribers_all_receive() {
        let broadcaster = JobEventBroadcaster::new(16);
        let job = ConversionJob::new(Uuid::new_v4(), JobType::PdfToWord, "in.pdf".into());
        let mut rx1 = broadcaster.subscribe(job.id).await;
        let mut rx2 = broadcaster.subscribe(job.id).await;

        let event = JobStatusEvent::from_job(&job);
        broadcaster.broadcast(&event).await;

        assert_eq!(rx1.recv().await.expect("rx1").job_id, job.id);
        assert_eq!(rx2.recv().await.expect("rx2").job_id, job.id);
    }

    #[tokio::test]
    async fn cleanup_removes_channel() {
        let broadcaster = JobEventBroadcaster::new(16);
        let job_id = Uuid::new_v4();
        broadcaster.subscribe(job_id).await;
        broadcaster.cleanup(job_id).await;

        let channels = broadcaster.channels.read().await;
        assert!(channels.get(&job_id).is_none());
    }

    #[tokio::test]
    async fn event_serializes_status_as_snake_case() {
        let job = ConversionJob::new(Uuid::new_v4(), JobType::PdfToWord, "in.pdf".into());
        let event = JobStatusEvent::from_job(&job);
        let json = serde_json::to_value(&event).expect("serialize");
        assert_eq!(json["status"], "draft");
        assert_eq!(json["job_id"], job.id.to_string());
    }

    /// Subscribe-first contract: a broadcast that happens after subscribe but
    /// before any "DB replay" must still be receivable. This is the race the SSE
    /// handler closes by calling subscribe before get_conversion_job_status.
    #[tokio::test]
    async fn subscribe_first_buffers_terminal_broadcast() {
        let broadcaster = JobEventBroadcaster::new(16);
        let mut job = ConversionJob::new(Uuid::new_v4(), JobType::PdfToWord, "in.pdf".into());
        job.status = JobStatus::Processing;

        // Handler would subscribe here first.
        let mut rx = broadcaster.subscribe(job.id).await;

        // Worker finishes between subscribe and DB read — event must not be lost.
        job.status = JobStatus::Done;
        job.output_file = Some("outputs/x/output.docx".into());
        job.duration_ms = Some(42);
        broadcaster.broadcast(&JobStatusEvent::from_job(&job)).await;

        let received = rx.recv().await.expect("terminal event buffered");
        assert_eq!(received.status, JobStatus::Done);
        assert_eq!(received.duration_ms, Some(42));
    }
}
