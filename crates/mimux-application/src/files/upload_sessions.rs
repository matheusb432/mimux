//! Resumable uploads this machine stages: what each will become, how much has arrived, and the
//! bounds and lifetimes that keep abandoned uploads from holding space.

use std::{
    collections::HashMap,
    mem::DropGuard,
    path::PathBuf,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};

use mimux_models::{
    Project, ProjectId, UploadDirectoryPath, UploadFileBytes, UploadFileName,
    connections::PairedDeviceId,
    files::upload_session::{UploadFileSize, UploadSessionId},
};

use super::upload_project_file::UploadProjectFileError;
use crate::{
    ports::{UploadStaging, app_db::AppDb},
    projects::get_project,
};

/// How long an upload nobody touches keeps its staged bytes, long enough for a phone to return
/// from the background.
pub const UPLOAD_SESSION_IDLE_LIFETIME: Duration = Duration::from_hours(6);
/// How long a committed upload remembers its path, so a commit retried after a lost response
/// learns where the file went.
pub const UPLOAD_SESSION_COMMITTED_RETENTION: Duration = Duration::from_mins(10);
/// One device's sessions; its least recently active one makes room for a new one.
pub const UPLOAD_SESSIONS_PER_OWNER_MAX: usize = 4;
pub const UPLOAD_SESSIONS_MAX: usize = 16;
/// The sum of the declared sizes of uncommitted sessions.
pub const UPLOAD_SESSIONS_RESERVED_BYTES_MAX: u64 = 4 * UploadFileBytes::SIZE_BYTES_MAX_U64;

/// Who started an upload, so one device's abandoned uploads cannot crowd out another's.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum UploadSessionOwner {
    Device(PairedDeviceId),
    /// A caller holding this machine's own credential.
    ThisMachine,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum UploadSessionDestination {
    Directory(UploadDirectoryPath),
    /// An active project's upload destination on this machine, checked again on commit.
    Project {
        project_id: ProjectId,
        /// The destination the caller showed for confirmation; absent accepts the current one.
        confirmed_directory: Option<UploadDirectoryPath>,
    },
}

/// What a session becomes once every byte has arrived.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct UploadSessionPlan {
    pub destination: UploadSessionDestination,
    pub file_name: UploadFileName,
    pub size: UploadFileSize,
}

/// How far a session has come, as a client resuming it needs to know.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UploadSessionProgress {
    pub staged_bytes: u64,
    pub size: UploadFileSize,
}

/// The uploads this server process stages, shared by every request.
#[derive(Clone, Default)]
pub struct UploadSessions {
    table: Arc<Mutex<UploadSessionTable>>,
}

impl UploadSessions {
    pub(super) fn lock(&self) -> MutexGuard<'_, UploadSessionTable> {
        self.table
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    /// Ends a write [`UploadSessionTable::begin_append`] allowed as failed when dropped
    /// undismissed, so a write that panics or is cancelled leaves its session to expire rather
    /// than busy for good.
    pub(super) fn abandon_append_on_drop<'sessions>(
        &'sessions self,
        id: &'sessions UploadSessionId,
        now: Instant,
    ) -> DropGuard<(), impl FnOnce(()) + 'sessions> {
        DropGuard::new((), move |()| {
            self.lock().finish_append(id, None, now);
        })
    }

    /// Ends a commit [`UploadSessionTable::begin_commit`] allowed as failed when dropped
    /// undismissed, so a commit that panics or is cancelled can be retried.
    pub(super) fn abandon_commit_on_drop<'sessions>(
        &'sessions self,
        id: &'sessions UploadSessionId,
        now: Instant,
    ) -> DropGuard<(), impl FnOnce(()) + 'sessions> {
        DropGuard::new((), move |()| self.lock().finish_commit(id, None, now))
    }

    /// Forgets sessions idle past their lifetime and deletes their staged files.
    pub(super) fn sweep(&self, staging: &impl UploadStaging, now: Instant) {
        let expired = self.lock().expire(now);
        remove_staged_uploads(staging, &expired);
    }
}

/// The active project whose current upload destination is still the one the caller confirmed.
pub(super) async fn current_project(
    project_id: ProjectId,
    confirmed_directory: Option<&UploadDirectoryPath>,
    database: &impl AppDb,
) -> Result<Project, UploadProjectFileError> {
    let project = get_project::execute(get_project::GetProject { project_id }, database).await?;
    if !project.is_active() {
        return Err(UploadProjectFileError::ProjectPaused);
    }
    if let Some(confirmed) = confirmed_directory
        && project.upload_directory().resolve(project.path()) != confirmed.as_path()
    {
        return Err(UploadProjectFileError::DestinationChanged);
    }
    Ok(project)
}

pub(super) fn remove_staged_uploads(staging: &impl UploadStaging, ids: &[UploadSessionId]) {
    for id in ids {
        // A file left behind is deleted with the staging directory on the next server start.
        let _ = staging.remove_staged_upload(id);
    }
}

#[derive(Default)]
pub(super) struct UploadSessionTable {
    sessions: HashMap<UploadSessionId, UploadSession>,
}

#[derive(Debug)]
struct UploadSession {
    owner: UploadSessionOwner,
    plan: UploadSessionPlan,
    staged_bytes: u64,
    active_at: Instant,
    stage: UploadSessionStage,
}

impl UploadSession {
    const fn is_busy(&self) -> bool {
        matches!(
            self.stage,
            UploadSessionStage::Writing | UploadSessionStage::Committing
        )
    }

    const fn reserved_bytes(&self) -> u64 {
        match self.stage {
            UploadSessionStage::Committed(_) => 0,
            UploadSessionStage::Receiving
            | UploadSessionStage::Writing
            | UploadSessionStage::Committing => self.plan.size.bytes(),
        }
    }

    fn is_expired(&self, now: Instant) -> bool {
        let lifetime = match self.stage {
            UploadSessionStage::Receiving => UPLOAD_SESSION_IDLE_LIFETIME,
            UploadSessionStage::Committed(_) => UPLOAD_SESSION_COMMITTED_RETENTION,
            UploadSessionStage::Writing | UploadSessionStage::Committing => return false,
        };
        now.saturating_duration_since(self.active_at) >= lifetime
    }
}

#[derive(Debug, Eq, PartialEq)]
enum UploadSessionStage {
    Receiving,
    /// A chunk is being written; no other chunk or commit may run.
    Writing,
    Committing,
    Committed(PathBuf),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) struct UploadSessionsExhausted;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum AppendStep {
    /// The chunk continues the staged bytes; write it, then finish the append.
    Write,
    /// The chunk does not start where the staged bytes end, as after a retried chunk whose
    /// response was lost; nothing is written and the client continues from `staged_bytes`.
    Acknowledge { staged_bytes: u64 },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum AppendRefusal {
    NotFound,
    Busy,
    BeyondSize { size_bytes: u64 },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) enum CommitStep {
    /// Every byte arrived; publish the staged file, then finish the commit.
    Publish(UploadSessionPlan),
    /// An earlier commit already stored the file at this path.
    Committed(PathBuf),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum CommitRefusal {
    NotFound,
    Busy,
    Incomplete { staged_bytes: u64, size_bytes: u64 },
}

impl UploadSessionTable {
    /// Removes sessions idle past their lifetime, returning their IDs.
    pub(super) fn expire(&mut self, now: Instant) -> Vec<UploadSessionId> {
        let expired = self
            .sessions
            .iter()
            .filter(|(_, session)| session.is_expired(now))
            .map(|(id, _)| id.clone())
            .collect::<Vec<_>>();
        for id in &expired {
            self.sessions.remove(id);
        }
        expired
    }

    /// Adds a session, first evicting the owner's least recently active idle sessions beyond its
    /// share. Returns the evicted IDs, or changes nothing when the server-wide bounds leave no
    /// room.
    pub(super) fn admit(
        &mut self,
        id: UploadSessionId,
        owner: UploadSessionOwner,
        plan: UploadSessionPlan,
        now: Instant,
    ) -> Result<Vec<UploadSessionId>, UploadSessionsExhausted> {
        let mut idle_owned = self
            .sessions
            .iter()
            .filter(|(_, session)| session.owner == owner && !session.is_busy())
            .map(|(id, session)| (session.active_at, id))
            .collect::<Vec<_>>();
        idle_owned.sort_by_key(|(active_at, _)| *active_at);
        let owned_count = self
            .sessions
            .values()
            .filter(|session| session.owner == owner)
            .count();
        let evicted = idle_owned
            .into_iter()
            .take((owned_count + 1).saturating_sub(UPLOAD_SESSIONS_PER_OWNER_MAX))
            .map(|(_, id)| id.clone())
            .collect::<Vec<_>>();
        let remaining = self
            .sessions
            .iter()
            .filter(|(id, _)| !evicted.contains(id))
            .map(|(_, session)| session);
        let (count, reserved_bytes) = remaining
            .fold((0_usize, 0_u64), |(count, bytes), session| {
                (count + 1, bytes.saturating_add(session.reserved_bytes()))
            });
        let owner_fits = owned_count + 1 - evicted.len() <= UPLOAD_SESSIONS_PER_OWNER_MAX;
        let server_fits = count < UPLOAD_SESSIONS_MAX
            && reserved_bytes.saturating_add(plan.size.bytes())
                <= UPLOAD_SESSIONS_RESERVED_BYTES_MAX;
        if !owner_fits || !server_fits {
            return Err(UploadSessionsExhausted);
        }
        for id in &evicted {
            self.sessions.remove(id);
        }
        self.sessions.insert(
            id,
            UploadSession {
                owner,
                plan,
                staged_bytes: 0,
                active_at: now,
                stage: UploadSessionStage::Receiving,
            },
        );
        Ok(evicted)
    }

    pub(super) fn begin_append(
        &mut self,
        id: &UploadSessionId,
        offset_bytes: u64,
        chunk_size_bytes: u64,
        now: Instant,
    ) -> Result<AppendStep, AppendRefusal> {
        let session = self.sessions.get_mut(id).ok_or(AppendRefusal::NotFound)?;
        if session.is_busy() {
            return Err(AppendRefusal::Busy);
        }
        session.active_at = now;
        let size_bytes = session.plan.size.bytes();
        if offset_bytes
            .checked_add(chunk_size_bytes)
            .is_none_or(|end| end > size_bytes)
        {
            return Err(AppendRefusal::BeyondSize { size_bytes });
        }
        if matches!(session.stage, UploadSessionStage::Committed(_)) {
            return Ok(AppendStep::Acknowledge {
                staged_bytes: size_bytes,
            });
        }
        if offset_bytes != session.staged_bytes {
            return Ok(AppendStep::Acknowledge {
                staged_bytes: session.staged_bytes,
            });
        }
        session.stage = UploadSessionStage::Writing;
        Ok(AppendStep::Write)
    }

    /// Records a write [`Self::begin_append`] allowed: `written_bytes` on success, or `None`
    /// after a failed write. Returns the staged length, or `None` if the session was deleted
    /// meanwhile.
    pub(super) fn finish_append(
        &mut self,
        id: &UploadSessionId,
        written_bytes: Option<u64>,
        now: Instant,
    ) -> Option<u64> {
        let session = self.sessions.get_mut(id)?;
        if session.stage != UploadSessionStage::Writing {
            return None;
        }
        session.stage = UploadSessionStage::Receiving;
        session.active_at = now;
        session.staged_bytes = session
            .staged_bytes
            .saturating_add(written_bytes.unwrap_or(0));
        Some(session.staged_bytes)
    }

    pub(super) fn progress(
        &mut self,
        id: &UploadSessionId,
        now: Instant,
    ) -> Option<UploadSessionProgress> {
        let session = self.sessions.get_mut(id)?;
        session.active_at = now;
        Some(UploadSessionProgress {
            staged_bytes: match session.stage {
                UploadSessionStage::Committed(_) => session.plan.size.bytes(),
                UploadSessionStage::Receiving
                | UploadSessionStage::Writing
                | UploadSessionStage::Committing => session.staged_bytes,
            },
            size: session.plan.size,
        })
    }

    pub(super) fn begin_commit(
        &mut self,
        id: &UploadSessionId,
        now: Instant,
    ) -> Result<CommitStep, CommitRefusal> {
        let session = self.sessions.get_mut(id).ok_or(CommitRefusal::NotFound)?;
        if session.is_busy() {
            return Err(CommitRefusal::Busy);
        }
        session.active_at = now;
        if let UploadSessionStage::Committed(path) = &session.stage {
            return Ok(CommitStep::Committed(path.clone()));
        }
        let size_bytes = session.plan.size.bytes();
        if session.staged_bytes != size_bytes {
            return Err(CommitRefusal::Incomplete {
                staged_bytes: session.staged_bytes,
                size_bytes,
            });
        }
        session.stage = UploadSessionStage::Committing;
        Ok(CommitStep::Publish(session.plan.clone()))
    }

    /// Records the outcome of a commit [`Self::begin_commit`] allowed: the stored path, or `None`
    /// when it failed and may be retried.
    pub(super) fn finish_commit(
        &mut self,
        id: &UploadSessionId,
        stored_path: Option<PathBuf>,
        now: Instant,
    ) {
        if let Some(session) = self.sessions.get_mut(id)
            && session.stage == UploadSessionStage::Committing
        {
            session.active_at = now;
            session.stage =
                stored_path.map_or(UploadSessionStage::Receiving, UploadSessionStage::Committed);
        }
    }

    pub(super) fn remove(&mut self, id: &UploadSessionId) -> bool {
        self.sessions.remove(id).is_some()
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, reason = "test setup and assertions")]
mod tests {
    use super::*;

    const MIB: u64 = 1024 * 1024;

    fn id(byte: u8) -> UploadSessionId {
        UploadSessionId::from_random_bytes([byte; 16])
    }

    fn device(number: u8) -> UploadSessionOwner {
        UploadSessionOwner::Device(PairedDeviceId::parse(format!("{number:032x}")).unwrap())
    }

    fn plan(size_bytes: u64) -> UploadSessionPlan {
        UploadSessionPlan {
            destination: UploadSessionDestination::Directory(
                UploadDirectoryPath::try_new("/srv/inbox".into()).unwrap(),
            ),
            file_name: UploadFileName::try_new("clip.mov".to_owned()).unwrap(),
            size: UploadFileSize::try_new(size_bytes).unwrap(),
        }
    }

    fn table_with(size_bytes: u64, now: Instant) -> UploadSessionTable {
        let mut table = UploadSessionTable::default();
        table
            .admit(id(1), device(1), plan(size_bytes), now)
            .unwrap();
        table
    }

    fn append(table: &mut UploadSessionTable, offset: u64, size: u64, now: Instant) -> u64 {
        match table.begin_append(&id(1), offset, size, now).unwrap() {
            AppendStep::Write => table.finish_append(&id(1), Some(size), now).unwrap(),
            AppendStep::Acknowledge { staged_bytes } => staged_bytes,
        }
    }

    #[test]
    fn chunks_write_only_where_the_staged_bytes_end() {
        let now = Instant::now();
        let mut table = table_with(3 * MIB, now);

        assert_eq!(append(&mut table, 0, MIB, now), MIB);
        assert_eq!(
            table.begin_append(&id(1), 0, MIB, now),
            Ok(AppendStep::Acknowledge { staged_bytes: MIB }),
            "a chunk retried after its response was lost is not written twice"
        );
        assert_eq!(
            table.begin_append(&id(1), 2 * MIB, MIB, now),
            Ok(AppendStep::Acknowledge { staged_bytes: MIB }),
            "a chunk past a gap is not written"
        );
        assert_eq!(append(&mut table, MIB, MIB, now), 2 * MIB);
        assert_eq!(
            table.begin_append(&id(1), 2 * MIB, MIB + 1, now),
            Err(AppendRefusal::BeyondSize {
                size_bytes: 3 * MIB
            })
        );
        assert_eq!(
            table.begin_append(&id(1), u64::MAX, 1, now),
            Err(AppendRefusal::BeyondSize {
                size_bytes: 3 * MIB
            })
        );
    }

    #[test]
    fn a_session_writes_one_chunk_at_a_time_and_keeps_its_length_after_a_failed_write() {
        let now = Instant::now();
        let mut table = table_with(2 * MIB, now);

        assert_eq!(
            table.begin_append(&id(1), 0, MIB, now),
            Ok(AppendStep::Write)
        );
        assert_eq!(
            table.begin_append(&id(1), 0, MIB, now),
            Err(AppendRefusal::Busy)
        );
        assert_eq!(table.begin_commit(&id(1), now), Err(CommitRefusal::Busy));
        assert_eq!(table.finish_append(&id(1), None, now), Some(0));
        assert_eq!(append(&mut table, 0, MIB, now), MIB);
        assert_eq!(
            table.begin_append(&id(9), 0, MIB, now),
            Err(AppendRefusal::NotFound)
        );
    }

    #[test]
    fn a_session_deleted_while_writing_reports_nothing_staged() {
        let now = Instant::now();
        let mut table = table_with(MIB, now);

        assert_eq!(
            table.begin_append(&id(1), 0, MIB, now),
            Ok(AppendStep::Write)
        );
        assert!(table.remove(&id(1)));

        assert_eq!(table.finish_append(&id(1), Some(MIB), now), None);
    }

    #[test]
    fn commits_require_every_byte_and_remember_where_the_file_went() {
        let now = Instant::now();
        let mut table = table_with(2 * MIB, now);
        append(&mut table, 0, MIB, now);

        assert_eq!(
            table.begin_commit(&id(1), now),
            Err(CommitRefusal::Incomplete {
                staged_bytes: MIB,
                size_bytes: 2 * MIB
            })
        );
        append(&mut table, MIB, MIB, now);
        assert_eq!(
            table.begin_commit(&id(1), now),
            Ok(CommitStep::Publish(plan(2 * MIB)))
        );
        table.finish_commit(&id(1), None, now);
        assert_eq!(
            table.begin_commit(&id(1), now),
            Ok(CommitStep::Publish(plan(2 * MIB))),
            "a failed commit can be retried"
        );
        let stored = PathBuf::from("/srv/inbox/clip.mov");
        table.finish_commit(&id(1), Some(stored.clone()), now);

        assert_eq!(
            table.begin_commit(&id(1), now),
            Ok(CommitStep::Committed(stored))
        );
        assert_eq!(
            table
                .progress(&id(1), now)
                .map(|progress| progress.staged_bytes),
            Some(2 * MIB)
        );
        assert_eq!(
            table.begin_append(&id(1), MIB, MIB, now),
            Ok(AppendStep::Acknowledge {
                staged_bytes: 2 * MIB
            })
        );
    }

    #[test]
    fn work_abandoned_before_it_finishes_frees_its_session() {
        let now = Instant::now();
        let sessions = UploadSessions::default();
        sessions
            .lock()
            .admit(id(1), device(1), plan(MIB), now)
            .unwrap();

        let step = sessions.lock().begin_append(&id(1), 0, MIB, now);
        assert_eq!(step, Ok(AppendStep::Write));
        drop(sessions.abandon_append_on_drop(&id(1), now));
        let step = sessions.lock().begin_append(&id(1), 0, MIB, now);
        assert_eq!(
            step,
            Ok(AppendStep::Write),
            "the abandoned write staged nothing"
        );

        sessions.lock().finish_append(&id(1), Some(MIB), now);
        let step = sessions.lock().begin_commit(&id(1), now);
        assert_eq!(step, Ok(CommitStep::Publish(plan(MIB))));
        drop(sessions.abandon_commit_on_drop(&id(1), now));
        let step = sessions.lock().begin_commit(&id(1), now);
        assert_eq!(
            step,
            Ok(CommitStep::Publish(plan(MIB))),
            "the abandoned commit can be retried"
        );
    }

    #[test]
    fn empty_files_commit_without_chunks() {
        let now = Instant::now();
        let mut table = table_with(0, now);

        assert_eq!(
            table.begin_commit(&id(1), now),
            Ok(CommitStep::Publish(plan(0)))
        );
    }

    #[test]
    fn idle_sessions_expire_but_busy_ones_wait_for_their_work() {
        let start = Instant::now();
        let mut table = table_with(MIB, start);
        table.admit(id(2), device(1), plan(MIB), start).unwrap();
        assert_eq!(
            table.begin_append(&id(2), 0, MIB, start),
            Ok(AppendStep::Write)
        );

        let before = start + UPLOAD_SESSION_IDLE_LIFETIME / 2;
        assert_eq!(table.expire(before), Vec::<UploadSessionId>::new());
        let after = start + UPLOAD_SESSION_IDLE_LIFETIME;
        assert_eq!(table.expire(after), [id(1)]);
        assert!(table.progress(&id(2), after).is_some());
    }

    #[test]
    fn committed_sessions_are_forgotten_sooner() {
        let start = Instant::now();
        let mut table = table_with(0, start);
        table.begin_commit(&id(1), start).unwrap();
        table.finish_commit(&id(1), Some(PathBuf::from("/srv/inbox/a")), start);

        assert_eq!(
            table.expire(start + UPLOAD_SESSION_COMMITTED_RETENTION),
            [id(1)]
        );
    }

    #[test]
    fn activity_keeps_a_session_alive() {
        let start = Instant::now();
        let mut table = table_with(MIB, start);
        let later = start + UPLOAD_SESSION_IDLE_LIFETIME / 2;
        assert!(table.progress(&id(1), later).is_some());

        assert_eq!(
            table.expire(start + UPLOAD_SESSION_IDLE_LIFETIME),
            Vec::<UploadSessionId>::new()
        );
    }

    #[test]
    fn a_device_at_its_share_gives_up_its_least_recently_active_idle_session() {
        let start = Instant::now();
        let mut table = UploadSessionTable::default();
        for (index, byte) in (1..=4).enumerate() {
            let at = start + Duration::from_secs(u64::try_from(index).unwrap());
            table.admit(id(byte), device(1), plan(MIB), at).unwrap();
        }
        assert_eq!(
            table.begin_append(&id(1), 0, MIB, start),
            Ok(AppendStep::Write)
        );
        table.admit(id(9), device(2), plan(MIB), start).unwrap();

        let evicted = table
            .admit(id(5), device(1), plan(MIB), start + Duration::from_mins(1))
            .unwrap();

        assert_eq!(evicted, [id(2)], "the busy session is kept");
        assert!(table.progress(&id(9), start).is_some());
    }

    #[test]
    fn server_wide_bounds_refuse_without_evicting() {
        let now = Instant::now();
        let mut table = UploadSessionTable::default();
        let max = UploadFileBytes::SIZE_BYTES_MAX_U64;
        for byte in 1..=4 {
            table
                .admit(id(byte), device(byte + 10), plan(max), now)
                .unwrap();
        }

        assert_eq!(
            table.admit(id(5), device(1), plan(1), now),
            Err(UploadSessionsExhausted)
        );
        assert_eq!(table.sessions.len(), 4);

        let mut table = UploadSessionTable::default();
        for byte in 0..u8::try_from(UPLOAD_SESSIONS_MAX).unwrap() {
            table
                .admit(id(byte), device(byte + 10), plan(0), now)
                .unwrap();
        }
        assert_eq!(
            table.admit(id(99), device(1), plan(0), now),
            Err(UploadSessionsExhausted)
        );
    }

    #[test]
    fn a_device_whose_sessions_are_all_busy_is_refused() {
        let now = Instant::now();
        let mut table = UploadSessionTable::default();
        for byte in 1..=4 {
            table.admit(id(byte), device(1), plan(MIB), now).unwrap();
            assert_eq!(
                table.begin_append(&id(byte), 0, MIB, now),
                Ok(AppendStep::Write)
            );
        }

        assert_eq!(
            table.admit(id(5), device(1), plan(MIB), now),
            Err(UploadSessionsExhausted)
        );
    }
}
