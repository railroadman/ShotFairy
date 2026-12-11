//! `SessionOperations`: every change bumps the revision, stamps the time and validates.

use uuid::Uuid;

use crate::error::{CoreError, CoreResult};
use crate::json::Timestamp;
use crate::models::{CaptureItem, ShotFairySession};
use crate::validation;

pub fn add_capture(session: &ShotFairySession, capture: CaptureItem, now_utc: Timestamp) -> CoreResult<ShotFairySession> {
    let mut next = session.clone();
    next.captures.push(capture);
    touch(next, now_utc)
}

pub fn remove_capture(session: &ShotFairySession, capture_id: Uuid, now_utc: Timestamp) -> CoreResult<ShotFairySession> {
    let index = index_of(&session.captures, capture_id)?;
    let mut next = session.clone();
    next.captures.remove(index);
    touch(next, now_utc)
}

pub fn move_capture(
    session: &ShotFairySession,
    capture_id: Uuid,
    destination_index: usize,
    now_utc: Timestamp,
) -> CoreResult<ShotFairySession> {
    if destination_index >= session.captures.len() {
        return Err(CoreError::out_of_range("destinationIndex"));
    }
    let index = index_of(&session.captures, capture_id)?;
    if index == destination_index {
        return Ok(session.clone());
    }
    let mut next = session.clone();
    let item = next.captures.remove(index);
    next.captures.insert(destination_index, item);
    touch(next, now_utc)
}

pub fn update_global_note(session: &ShotFairySession, note: &str, now_utc: Timestamp) -> CoreResult<ShotFairySession> {
    if session.global_note == note {
        return Ok(session.clone());
    }
    let mut next = session.clone();
    next.global_note = note.to_owned();
    touch(next, now_utc)
}

pub fn update_capture(session: &ShotFairySession, capture: CaptureItem, now_utc: Timestamp) -> CoreResult<ShotFairySession> {
    let index = index_of(&session.captures, capture.id)?;
    if session.captures[index] == capture {
        return Ok(session.clone());
    }
    let mut next = session.clone();
    next.captures[index] = capture;
    touch(next, now_utc)
}

fn touch(mut session: ShotFairySession, now_utc: Timestamp) -> CoreResult<ShotFairySession> {
    session.modified_at_utc = now_utc;
    session.revision = session
        .revision
        .checked_add(1)
        .ok_or_else(|| CoreError::InvalidOperation("Arithmetic operation resulted in an overflow.".into()))?;
    validation::validate(&session)?;
    Ok(session)
}

fn index_of(captures: &[CaptureItem], capture_id: Uuid) -> CoreResult<usize> {
    captures
        .iter()
        .position(|capture| capture.id == capture_id)
        .ok_or_else(|| CoreError::KeyNotFound(format!("Capture {capture_id} does not exist in this session.")))
}
