//! Capture ordering, upload retries and the final checkpoint during a room handoff.

use super::{Closing, Handoff, RoomRuntime};
use crate::gs::checkpoint::{Checkpoint, StoreError};
use space3d_tasks::TaskState;
use std::sync::atomic::Ordering;

impl RoomRuntime {
    pub(super) fn request_checkpoint(&mut self) {
        // A frozen room keeps exactly its freeze capture (later state was never observed, and
        // the game may already have removed the departed players' pawns); a superseded copy's
        // checkpoints are refused anyway.
        let frozen = matches!(self.handoff, Handoff::Frozen { .. });
        if self.env.checkpoints.enabled() && !frozen && !matches!(self.closing, Some(Closing::Superseded)) {
            self.want_checkpoint = true;
        }
    }

    /// Handing off and the freeze capture is not stored yet (not taken yet while the room waits
    /// for the player service to acknowledge the move).
    pub(super) fn handoff_pending(&self) -> bool {
        match self.handoff {
            Handoff::None => false,
            Handoff::Freeze => true,
            Handoff::Frozen { capture } => capture.is_none_or(|at| self.uploaded_ms.is_none_or(|saved| saved < at)),
        }
    }

    /// Whether the room's newest capture is confirmed stored (a room with no capture has
    /// nothing stored of its own).
    pub(super) fn final_capture_stored(&self) -> bool {
        self.last_checkpoint
            .as_ref()
            .is_some_and(|cp| self.uploaded_ms.is_some_and(|saved| saved >= cp.saved_ms))
    }

    /// The freeze capture of a room frozen for a handoff (once taken).
    pub(super) fn freeze_capture(&self) -> Option<Checkpoint> {
        let Handoff::Frozen { capture: Some(at) } = self.handoff else {
            return None;
        };
        self.last_checkpoint.clone().filter(|cp| cp.saved_ms == at)
    }

    /// Capture time for a new checkpoint: the wall clock, but strictly after the previous
    /// capture of this room. Catch-up ticks run back to back, so two captures can fall in the
    /// same unix millisecond; they must still differ (the handoff tells its freeze capture
    /// from an earlier one by capture time, and stores keep the greater key).
    pub(super) fn next_capture_ms(&self) -> i64 {
        let now = self.env.unix.now_ms();
        match &self.last_checkpoint {
            Some(cp) => now.max(cp.saved_ms.saturating_add(1)),
            None => now,
        }
    }

    pub(super) fn start_upload(&mut self, cp: Checkpoint) {
        if self.upload.is_some() {
            self.queued_upload = Some(cp);
            return;
        }
        let store = self.env.checkpoints.clone();
        let metrics = self.env.metrics.clone();
        let retired = self.retired.clone();
        let room = cp.room_id;
        self.uploading_ms = Some(cp.saved_ms);
        self.upload = Some(space3d_tasks::spawn(async move {
            let bytes = space3d_tasks::spawn_compute(move || cp.to_bytes())
                .wait()
                .await
                .ok_or_else(|| StoreError("serialization task lost".into()))?;
            metrics.checkpoint_bytes.observe(bytes.len() as f64);
            if retired.load(Ordering::Acquire) {
                return Err(StoreError("room retired before the upload".into()));
            }
            store
                .put(room, bytes)
                .wait()
                .await
                .unwrap_or_else(|| Err(StoreError("store task lost".into())))
        }));
    }

    pub(super) fn poll_upload(&mut self) {
        self.earlier_uploads.retain_mut(|t| t.state() == TaskState::Pending);
        let Some(task) = &mut self.upload else {
            return;
        };
        let ok = match task.state() {
            TaskState::Pending => return,
            TaskState::Ready => match task.poll() {
                Some(Err(e)) => {
                    tracing::warn!(room = %self.spec.room_id, error = %e, "checkpoint upload failed");
                    false
                }
                _ => true,
            },
            TaskState::Cancelled => {
                tracing::warn!(room = %self.spec.room_id, "checkpoint upload cancelled");
                false
            }
        };
        let saved = self.uploading_ms.take();
        if ok {
            self.uploaded_ms = self.uploaded_ms.max(saved);
        } else if (self.handoff_pending() || matches!(self.closing, Some(Closing::Shutdown { .. })))
            && self.queued_upload.is_none()
        {
            // The handoff needs its freeze capture stored, a restorable close its final
            // capture: upload it again in a second.
            self.upload_retry_in = self.ticks_per_second;
        }
        self.upload = None;
        if let Some(next) = self.queued_upload.take() {
            self.start_upload(next);
        }
    }
}
