//! `SessionHistory`: undo/redo stacks of whole sessions.

use crate::error::CoreResult;
use crate::json::{utc_now, Timestamp};
use crate::models::ShotFairySession;

pub struct SessionHistory {
    undo: Vec<ShotFairySession>,
    redo: Vec<ShotFairySession>,
    clock: Box<dyn Fn() -> Timestamp + Send>,
    current: ShotFairySession,
}

impl SessionHistory {
    pub fn new(initial: ShotFairySession) -> Self {
        Self::with_clock(initial, Box::new(utc_now))
    }

    pub fn with_clock(initial: ShotFairySession, clock: Box<dyn Fn() -> Timestamp + Send>) -> Self {
        Self { undo: Vec::new(), redo: Vec::new(), clock, current: initial }
    }

    pub fn current(&self) -> &ShotFairySession {
        &self.current
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Applies an operation; an unchanged result is not recorded.
    pub fn apply(&mut self, operation: impl FnOnce(&ShotFairySession) -> CoreResult<ShotFairySession>) -> CoreResult<()> {
        let next = operation(&self.current)?;
        if next != self.current {
            let previous = std::mem::replace(&mut self.current, next);
            self.undo.push(previous);
            self.redo.clear();
        }
        Ok(())
    }

    pub fn undo(&mut self) -> bool {
        let Some(snapshot) = self.undo.pop() else { return false };
        let restored = self.restore_as_new_revision(snapshot);
        let current = std::mem::replace(&mut self.current, restored);
        self.redo.push(current);
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(snapshot) = self.redo.pop() else { return false };
        let restored = self.restore_as_new_revision(snapshot);
        let current = std::mem::replace(&mut self.current, restored);
        self.undo.push(current);
        true
    }

    fn restore_as_new_revision(&self, mut snapshot: ShotFairySession) -> ShotFairySession {
        snapshot.revision = self.current.revision + 1;
        snapshot.modified_at_utc = (self.clock)();
        snapshot
    }
}
