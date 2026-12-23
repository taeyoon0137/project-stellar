//! DocumentThread event loop (XII.1.1).
//!
//! 아키텍처 §9.2: Document Thread는 **유일한 문서 작성자**이며 command를 순차 적용합니다. 문서
//! 모델에 대한 다중 thread 동시 쓰기는 금지합니다. 이 모듈은 그 규칙을 타입으로 강제합니다.
//!
//! - 열린 문서 집합([`OpenDocumentSet`])은 document thread 안에서 만들어지고 그 thread를
//!   벗어나지 않습니다. [`DocumentThread`]와 [`DocumentSender`]는 문서에 대한 어떤 참조도
//!   돌려주지 않습니다.
//! - 다른 thread는 job(`FnOnce(&mut DocumentContext) -> T`)을 보내기만 합니다. job은 document
//!   thread에서 하나씩 실행되고, 결과 `T`(소유 값)만 [`JobTicket`]으로 돌아옵니다.
//! - [`DocumentContext`]와 [`DocumentMut`]는 `!Send`·`!Sync`입니다. job 안에서 다른 thread
//!   (`std::thread::spawn`, `std::thread::scope` 포함)로 넘겨 변경할 수 없고, job closure의
//!   higher-ranked lifetime 때문에 job 밖으로 빼돌릴 수도 없습니다(compile_fail doctest로 고정).
//!   가변 [`Document`] 참조(`&mut Document`)는 공개 API로 내보내지 않습니다.
//! - document thread는 [`ThreadRole::Document`]로 bind되어 worker 전용 작업(XI.7.1)을 거부하고,
//!   document thread에서의 blocking 대기([`JobTicket::wait`])도 거부합니다(자기 대기 deadlock 방지).
//!
//! ## 강제 범위의 한계
//!
//! 타입으로 강제하는 범위는 **[`DocumentThread`]가 소유한 문서**뿐입니다. `stellar-document`의
//! [`Document`]·[`OpenDocumentSet`]은 공개 생성자(`Document::new`, `OpenDocumentSet::new`)와 가변
//! 접근(`OpenDocumentSet::document_mut`)을 가지므로, `stellar-document`에 직접 의존할 수 있는
//! crate는 다른 thread에서 별도 문서를 만들고 바꿀 수 있습니다. 그런 문서는 이 runtime의 열린
//! 문서가 아니며 셸에 보이지 않습니다. 셸 경로는 crate 의존 정책(`ffi → document` 금지,
//! ADR-0013)으로만 이 thread를 거치도록 보장합니다.
//!
//! # 수신함 (XII.1.2)
//!
//! 수신함은 우선순위별 bounded lane을 가진 [`CommandQueue`]입니다. 처리 순서와 overflow 정책은
//! [`crate::command_queue`] 문서에 있습니다. UI thread가 쓰는 접수 API
//! ([`DocumentSender::try_submit`], [`DocumentSender::submit`])는 용량·job 실행을 기다리지 않고
//! 바로 판정하며, [`ThreadRole::Ui`] thread에서의 blocking 대기([`JobTicket::wait`],
//! [`JobTicket::wait_timeout`])는 거부합니다. UI thread는 [`JobTicket::try_take`]로만 결과를
//! 확인합니다.
//!
//! # 종료
//!
//! [`DocumentThread::shutdown`]은 새 job 접수를 닫고, 이미 접수된 job을 모두 실행한 뒤 thread를
//! join합니다. thread별 전체 종료 순서는 XII.1.6 소관입니다.
//!
//! [`DocumentThread::shutdown_timeout`]은 같은 순서로 종료하되 thread가 시간 안에 끝나지 않으면
//! 기다리지 않습니다. 실행 중인 job(예: 응답 없는 파일 시스템 호출)은 끊을 수 없으므로, 아직 시작하지
//! 않은 job만 버리고 thread를 분리(detach)합니다. 분리된 thread는 실행 중인 job이 끝나면 스스로
//! 끝납니다.

use std::collections::HashMap;
use std::fmt;
use std::io;
use std::marker::PhantomData;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::thread::{self, JoinHandle, ThreadId};
use std::time::Duration;

use stellar_core_types::ids::{RuntimeEntityId, StableId};
use stellar_core_types::revision::DocumentRevision;
use stellar_document::node_columns::NodeFields;
use stellar_document::open_set::{OpenDocumentHandle, OpenDocumentSet, OpenOutcome};
use stellar_document::snapshot::{Document, DocumentSnapshotView};
use stellar_renderer_core::thread_role::{
    bind_thread_role, current_thread_role, ThreadRole, ThreadRoleError,
};

use crate::app::AppSessions;
use crate::command_queue::{
    CommandPriority, CommandQueue, Pushed, QueueCapacity, RejectReason, SubmitOptions,
};

/// document thread 이름(디버거·trace 표시용).
pub const DOCUMENT_THREAD_NAME: &str = "stellar-document";

/// document thread stack 크기(ADR-0172 결정 4). 원본 열기·외부 변경 반영이 이 thread에서 식 문장을 읽고, 식 parser·
/// writer는 재귀라 두 상한을 함께 채운 최악 문장이 debug build에서 약 1,056 KiB를 씁니다(ADR-0161 Security). 기본값
/// (std 문서: 지금 Tier-1 플랫폼에서 2 MiB, 바뀔 수 있고 `RUST_MIN_STACK`이 바꿈)에 기대지 않고 같은 2 MiB를 명시해
/// 실행 환경이 줄이지 못하게 합니다. 시험 `the_worst_formula_token_source_reads_on_the_document_thread`가 이 thread에서
/// 그 문장이 든 token 원본을 읽습니다.
pub const DOCUMENT_THREAD_STACK_BYTES: usize = 2 * 1024 * 1024;

/// 현재 thread가 document thread인지 여부.
pub fn on_document_thread() -> bool {
    current_thread_role() == Some(ThreadRole::Document)
}

// ---------------------------------------------------------------------------
// DocumentContext / DocumentMut
// ---------------------------------------------------------------------------

/// document thread만 소유하는 문서 상태. job은 `&mut DocumentContext`로만 문서를 바꿉니다.
///
/// 외부에서 만들 수 없고(생성자 비공개), `!Send`·`!Sync`라 document thread 밖으로 나갈 수
/// 없습니다.
///
/// # 사용
///
/// ```
/// use stellar_core_types::ids::StableId;
/// use stellar_runtime::document_thread::DocumentThread;
///
/// let thread = DocumentThread::spawn().unwrap();
/// let ticket = thread
///     .sender()
///     .submit(|ctx| {
///         let handle = ctx.open_document(StableId::new_v7(1, 0, 1)).handle();
///         let doc = ctx.document_mut(handle).unwrap();
///         doc.revision()
///     })
///     .unwrap();
/// assert_eq!(ticket.wait().unwrap().0, 0);
/// thread.shutdown().unwrap();
/// ```
///
/// # 다른 thread에서의 직접 변경은 컴파일 실패
///
/// job 안에서 scoped thread로 context를 넘겨 변경할 수 없습니다(`DocumentContext: !Send`).
///
/// ```compile_fail
/// use stellar_core_types::ids::StableId;
/// use stellar_runtime::document_thread::DocumentThread;
///
/// let thread = DocumentThread::spawn().unwrap();
/// let _ = thread.sender().submit(|ctx| {
///     std::thread::scope(|s| {
///         s.spawn(|| {
///             ctx.open_document(StableId::new_v7(1, 0, 1));
///         });
///     });
/// });
/// ```
///
/// 문서 변경 view([`DocumentMut`])도 다른 thread로 옮길 수 없습니다.
///
/// ```compile_fail
/// use stellar_core_types::ids::StableId;
/// use stellar_runtime::document_thread::DocumentThread;
///
/// let thread = DocumentThread::spawn().unwrap();
/// let _ = thread.sender().submit(|ctx| {
///     let handle = ctx.open_document(StableId::new_v7(1, 0, 1)).handle();
///     let doc = ctx.document_mut(handle).unwrap();
///     std::thread::scope(|s| {
///         s.spawn(move || {
///             let _moved = doc;
///         });
///     });
/// });
/// ```
///
/// context를 job 밖(`'static`)으로 빼돌릴 수 없습니다.
///
/// ```compile_fail
/// use stellar_runtime::document_thread::{DocumentContext, DocumentThread};
///
/// fn keep(_: &'static mut DocumentContext) {}
/// let thread = DocumentThread::spawn().unwrap();
/// let _ = thread.sender().submit(|ctx| keep(ctx));
/// ```
///
/// `DocumentContext`와 `DocumentMut`는 `Send`가 아닙니다.
///
/// ```compile_fail
/// fn assert_send<T: Send>() {}
/// assert_send::<stellar_runtime::document_thread::DocumentContext>();
/// ```
///
/// ```compile_fail
/// fn assert_send<T: Send>() {}
/// assert_send::<stellar_runtime::document_thread::DocumentMut<'static>>();
/// ```
///
/// document thread 밖에서 문서 상태를 따로 만들 수 없습니다.
///
/// ```compile_fail
/// let _ctx = stellar_runtime::document_thread::DocumentContext::new();
/// ```
#[derive(Debug)]
pub struct DocumentContext {
    documents: OpenDocumentSet,
    revisions: HashMap<OpenDocumentHandle, DocumentRevision>,
    /// 셸 경계용 프로젝트·문서 session 표([`crate::app`]). crate 밖에는 노출하지 않습니다.
    app: AppSessions,
    _not_send: PhantomData<*const ()>,
}

impl DocumentContext {
    fn new() -> DocumentContext {
        DocumentContext {
            documents: OpenDocumentSet::new(),
            revisions: HashMap::new(),
            app: AppSessions::default(),
            _not_send: PhantomData,
        }
    }

    /// 프로젝트·문서 session 표(읽기).
    pub(crate) fn app_sessions(&self) -> &AppSessions {
        &self.app
    }

    /// 프로젝트·문서 session 표(쓰기).
    pub(crate) fn app_sessions_mut(&mut self) -> &mut AppSessions {
        &mut self.app
    }

    /// 문서를 엽니다. 이미 열려 있으면 기존 handle을 반환합니다(VI.1.4). 새로 열린 문서의
    /// revision은 0입니다.
    pub fn open_document(&mut self, document_id: StableId) -> OpenOutcome {
        let outcome = self.documents.open(document_id);
        if let OpenOutcome::NewlyOpened(handle) = &outcome {
            self.revisions.insert(*handle, DocumentRevision(0));
        }
        outcome
    }

    /// 문서를 닫습니다. 이후 그 handle은 무효입니다. 성공 여부를 반환합니다.
    pub fn close_document(&mut self, handle: OpenDocumentHandle) -> bool {
        let closed = self.documents.close(handle);
        if closed {
            self.revisions.remove(&handle);
        }
        closed
    }

    /// 해당 문서가 열려 있는지.
    pub fn is_open(&self, document_id: StableId) -> bool {
        self.documents.is_open(document_id)
    }

    /// 열린 문서 수.
    pub fn open_count(&self) -> usize {
        self.documents.len()
    }

    /// handle의 문서 StableId. stale handle이면 `None`.
    pub fn document_id(&self, handle: OpenDocumentHandle) -> Option<StableId> {
        self.documents.document_id(handle)
    }

    /// handle의 읽기 전용 view. stale handle이면 `None`.
    pub fn snapshot(&self, handle: OpenDocumentHandle) -> Option<DocumentSnapshotView<'_>> {
        self.documents.document(handle).map(Document::snapshot)
    }

    /// handle의 현재 revision. stale handle이면 `None`.
    pub fn revision(&self, handle: OpenDocumentHandle) -> Option<DocumentRevision> {
        self.revisions.get(&handle).copied()
    }

    /// handle의 문서 변경 view. stale handle이면 `None`.
    pub fn document_mut(&mut self, handle: OpenDocumentHandle) -> Option<DocumentMut<'_>> {
        let document = self.documents.document_mut(handle)?;
        let revision = self.revisions.get_mut(&handle)?;
        Some(DocumentMut {
            document,
            revision,
            _not_send: PhantomData,
        })
    }
}

/// 열린 문서 하나의 변경 view. 성공한 변경마다 문서 revision을 1 올립니다.
///
/// `!Send`·`!Sync`라 document thread 밖으로 옮길 수 없습니다([`DocumentContext`] 문서 참조).
#[derive(Debug)]
pub struct DocumentMut<'a> {
    document: &'a mut Document,
    revision: &'a mut DocumentRevision,
    _not_send: PhantomData<*const ()>,
}

impl DocumentMut<'_> {
    /// 노드를 추가하고 핸들을 반환합니다.
    pub fn insert_node(&mut self, fields: NodeFields) -> RuntimeEntityId {
        let id = self.document.insert_node(fields);
        self.bump();
        id
    }

    /// 노드를 제거합니다. stale 핸들이면 `false`이고 revision은 그대로입니다.
    pub fn remove_node(&mut self, id: RuntimeEntityId) -> bool {
        let removed = self.document.remove_node(id);
        if removed {
            self.bump();
        }
        removed
    }

    /// 부모를 갱신합니다. stale 핸들이면 `false`이고 revision은 그대로입니다.
    pub fn set_parent(&mut self, id: RuntimeEntityId, parent: Option<RuntimeEntityId>) -> bool {
        let updated = self.document.set_parent(id, parent);
        if updated {
            self.bump();
        }
        updated
    }

    /// 읽기 전용 view.
    pub fn snapshot(&self) -> DocumentSnapshotView<'_> {
        self.document.snapshot()
    }

    /// 현재 revision.
    pub fn revision(&self) -> DocumentRevision {
        *self.revision
    }

    fn bump(&mut self) {
        self.revision.0 = self.revision.0.saturating_add(1);
    }
}

// ---------------------------------------------------------------------------
// job·ticket
// ---------------------------------------------------------------------------

/// job이 결과를 돌려주지 못한 이유.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JobError {
    /// document thread가 job을 끝내기 전에 사라졌습니다(실행 전 비정상 종료, job panic).
    Lost,
    /// 같은 병합 key의 더 새 job으로 대체됐습니다(XII.1.2).
    Superseded,
    /// background lane 용량 초과로 밀려났습니다(XII.1.2).
    Evicted,
}

impl fmt::Display for JobError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JobError::Lost => write!(f, "document thread가 job을 끝내기 전에 종료됐습니다"),
            JobError::Superseded => write!(f, "같은 병합 key의 더 새 job으로 대체됐습니다"),
            JobError::Evicted => write!(f, "background lane 용량 초과로 밀려났습니다"),
        }
    }
}

impl std::error::Error for JobError {}

/// ticket 조회 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TicketError {
    /// job이 결과를 돌려주지 못했습니다.
    Job(JobError),
    /// 결과를 이미 꺼냈습니다.
    AlreadyTaken,
    /// 현재 thread 역할에서는 blocking 대기가 금지됩니다.
    BlockingNotAllowed {
        /// 현재 thread 역할.
        role: ThreadRole,
    },
}

impl fmt::Display for TicketError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TicketError::Job(error) => write!(f, "job 실패: {error}"),
            TicketError::AlreadyTaken => write!(f, "job 결과를 이미 꺼냈습니다"),
            TicketError::BlockingNotAllowed { role } => {
                write!(
                    f,
                    "{role:?} thread에서는 job 결과를 blocking으로 기다릴 수 없습니다"
                )
            }
        }
    }
}

impl std::error::Error for TicketError {}

type JobReply<T> = Result<T, JobError>;

/// 타입을 지운 job. document thread에서 한 번 실행되거나, 실행 없이 버려집니다.
trait ErasedJob: Send {
    fn run(self: Box<Self>, context: &mut DocumentContext);

    /// 실행하지 않고 버립니다. ticket에 이유를 알립니다.
    fn discard(self: Box<Self>, reason: JobError);
}

struct TypedJob<F, T> {
    job: F,
    reply: Sender<JobReply<T>>,
}

impl<F, T> ErasedJob for TypedJob<F, T>
where
    F: FnOnce(&mut DocumentContext) -> T + Send,
    T: Send,
{
    fn run(self: Box<Self>, context: &mut DocumentContext) {
        let TypedJob { job, reply } = *self;
        let value = job(context);
        // ticket을 버린 호출자에게는 결과를 전달하지 않습니다(정상 경로).
        let _ = reply.send(Ok(value));
    }

    fn discard(self: Box<Self>, reason: JobError) {
        let TypedJob { job, reply } = *self;
        // closure(캡처 값 포함)를 먼저 버린 뒤 ticket에 알립니다.
        drop(job);
        let _ = reply.send(Err(reason));
    }
}

/// blocking 대기가 허용되는 thread인지 확인합니다.
fn ensure_blocking_allowed() -> Result<(), TicketError> {
    match current_thread_role() {
        // document thread가 자기 queue의 job을 기다리면 deadlock입니다.
        // UI thread는 document thread를 기다리지 않습니다(XII.1.2, blocking UI call 금지).
        Some(role @ (ThreadRole::Document | ThreadRole::Ui)) => {
            Err(TicketError::BlockingNotAllowed { role })
        }
        _ => Ok(()),
    }
}

/// 접수된 job의 결과 handle. 결과는 한 번만 꺼낼 수 있습니다.
pub struct JobTicket<T> {
    reply: Receiver<JobReply<T>>,
    taken: bool,
}

impl<T> fmt::Debug for JobTicket<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JobTicket")
            .field("taken", &self.taken)
            .finish()
    }
}

impl<T> JobTicket<T> {
    fn new(reply: Receiver<JobReply<T>>) -> JobTicket<T> {
        JobTicket {
            reply,
            taken: false,
        }
    }

    /// 결과를 이미 꺼냈는지(또는 실패가 확정됐는지).
    pub fn is_taken(&self) -> bool {
        self.taken
    }

    /// 기다리지 않고 결과를 확인합니다. 아직 실행 전이면 `Ok(None)`입니다.
    pub fn try_take(&mut self) -> Result<Option<T>, TicketError> {
        if self.taken {
            return Err(TicketError::AlreadyTaken);
        }
        match self.reply.try_recv() {
            Ok(reply) => self.finish(reply).map(Some),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => self.finish(Err(JobError::Lost)).map(Some),
        }
    }

    /// 최대 `timeout`만큼 결과를 기다립니다. 시간이 지나면 `Ok(None)`입니다.
    ///
    /// document·UI thread에서는 거부합니다([`TicketError::BlockingNotAllowed`]).
    pub fn wait_timeout(&mut self, timeout: Duration) -> Result<Option<T>, TicketError> {
        if self.taken {
            return Err(TicketError::AlreadyTaken);
        }
        ensure_blocking_allowed()?;
        match self.reply.recv_timeout(timeout) {
            Ok(reply) => self.finish(reply).map(Some),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => self.finish(Err(JobError::Lost)).map(Some),
        }
    }

    /// 결과가 나올 때까지 기다립니다.
    ///
    /// document·UI thread에서는 거부합니다([`TicketError::BlockingNotAllowed`]).
    pub fn wait(mut self) -> Result<T, TicketError> {
        if self.taken {
            return Err(TicketError::AlreadyTaken);
        }
        ensure_blocking_allowed()?;
        match self.reply.recv() {
            Ok(reply) => self.finish(reply),
            Err(_) => self.finish(Err(JobError::Lost)),
        }
    }

    fn finish(&mut self, reply: JobReply<T>) -> Result<T, TicketError> {
        self.taken = true;
        reply.map_err(TicketError::Job)
    }
}

// ---------------------------------------------------------------------------
// inbox
// ---------------------------------------------------------------------------

/// UI·다른 thread → document thread job 수신함: 우선순위별 bounded lane(XII.1.2).
///
/// 임계 구역은 접수·꺼내기 한 번(O(1))뿐이며 job 실행·폐기는 항상 lock 밖에서 합니다.
type Inbox = CommandQueue<Box<dyn ErasedJob>>;

/// document thread가 어떤 경로로 끝나든(panic 포함) 수신함을 닫고 남은 job을 버립니다.
struct CloseOnExit {
    inbox: Arc<Inbox>,
}

impl Drop for CloseOnExit {
    fn drop(&mut self) {
        // 남은 job은 lock 밖에서 버립니다. 각 ticket은 `JobError::Lost`가 됩니다.
        for job in self.inbox.close_and_drain() {
            job.discard(JobError::Lost);
        }
    }
}

// ---------------------------------------------------------------------------
// sender·thread
// ---------------------------------------------------------------------------

/// job 접수 오류.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmitError {
    /// document thread가 종료 중이거나 종료됐습니다.
    Stopped,
    /// 해당 우선순위 lane 용량이 찼습니다(XII.1.2). job은 접수되지 않았고 실행되지 않습니다.
    QueueFull {
        /// 해당 lane.
        priority: CommandPriority,
    },
}

impl fmt::Display for SubmitError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            SubmitError::Stopped => write!(f, "document thread가 job 접수를 닫았습니다"),
            SubmitError::QueueFull { priority } => {
                write!(
                    f,
                    "{} lane 용량이 차 job을 접수하지 못했습니다",
                    priority.name()
                )
            }
        }
    }
}

impl std::error::Error for SubmitError {}

/// 접수 판정(XII.1.2 overflow 정책).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SubmitOutcome {
    /// lane 끝에 접수했습니다.
    Enqueued,
    /// 같은 병합 key의 마지막 job을 대체했습니다(대체된 ticket은 [`JobError::Superseded`]).
    Coalesced,
    /// background lane의 가장 오래된 job을 밀어내고 접수했습니다(밀려난 ticket은
    /// [`JobError::Evicted`]).
    EnqueuedEvicting,
}

/// 접수된 job의 ticket과 판정.
#[derive(Debug)]
pub struct Submitted<T> {
    /// 결과 handle.
    pub ticket: JobTicket<T>,
    /// 접수 판정.
    pub outcome: SubmitOutcome,
}

/// 다른 thread가 document thread에 job을 보내는 handle. 복제해 여러 thread에서 쓸 수 있습니다.
///
/// 문서 참조를 돌려주는 API가 없습니다. 모든 변경은 접수한 job 안에서 document thread가
/// 수행합니다. 접수 API는 용량·job 실행을 기다리지 않습니다(UI thread에서 안전).
#[derive(Clone)]
pub struct DocumentSender {
    inbox: Arc<Inbox>,
}

impl fmt::Debug for DocumentSender {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DocumentSender")
            .field("stopped", &self.is_stopped())
            .finish()
    }
}

impl DocumentSender {
    /// [`CommandPriority::Command`] 우선순위로 job을 접수합니다. 기다리지 않고 바로 반환합니다.
    ///
    /// command lane이 차 있으면 [`SubmitError::QueueFull`]입니다.
    pub fn submit<F, T>(&self, job: F) -> Result<JobTicket<T>, SubmitError>
    where
        F: FnOnce(&mut DocumentContext) -> T + Send + 'static,
        T: Send + 'static,
    {
        self.try_submit(SubmitOptions::command(), job)
            .map(|submitted| submitted.ticket)
    }

    /// 우선순위·병합 key를 지정해 job을 접수합니다. 기다리지 않고 overflow 정책대로 바로
    /// 판정합니다([`crate::command_queue`]).
    ///
    /// 대체·밀려난 이전 job의 ticket에는 lock 밖에서 이유를 알립니다.
    pub fn try_submit<F, T>(
        &self,
        options: SubmitOptions,
        job: F,
    ) -> Result<Submitted<T>, SubmitError>
    where
        F: FnOnce(&mut DocumentContext) -> T + Send + 'static,
        T: Send + 'static,
    {
        let (reply, receiver) = mpsc::channel();
        let job: Box<dyn ErasedJob> = Box::new(TypedJob { job, reply });
        let outcome = match self.inbox.try_push(options, job) {
            Ok(Pushed::Enqueued) => SubmitOutcome::Enqueued,
            Ok(Pushed::Coalesced { superseded }) => {
                superseded.discard(JobError::Superseded);
                SubmitOutcome::Coalesced
            }
            Ok(Pushed::EnqueuedEvicting { evicted }) => {
                evicted.discard(JobError::Evicted);
                SubmitOutcome::EnqueuedEvicting
            }
            Err(rejected) => {
                drop(rejected.item);
                return Err(match rejected.reason {
                    RejectReason::Closed => SubmitError::Stopped,
                    RejectReason::QueueFull { priority } => SubmitError::QueueFull { priority },
                });
            }
        };
        Ok(Submitted {
            ticket: JobTicket::new(receiver),
            outcome,
        })
    }

    /// job 접수가 닫혔는지.
    pub fn is_stopped(&self) -> bool {
        self.inbox.is_closed()
    }
}

/// event loop 종료 통계.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DocumentLoopStats {
    /// 실행한 job 수.
    pub jobs_run: u64,
}

/// document thread 생성·종료 오류.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentThreadError {
    /// 운영체제 thread를 만들지 못했습니다.
    Spawn {
        /// 원인 종류.
        kind: io::ErrorKind,
    },
    /// thread 역할을 bind하지 못했습니다.
    RoleBind(ThreadRoleError),
    /// document thread 자신은 자기를 종료·join할 수 없습니다(deadlock).
    ShutdownFromDocumentThread,
    /// document thread가 panic으로 끝났습니다.
    Panicked,
    /// document thread가 종료 시간 안에 끝나지 않아 기다리지 않고 분리했습니다
    /// ([`DocumentThread::shutdown_timeout`]). 아직 시작하지 않은 job은 버렸습니다.
    ShutdownTimedOut {
        /// 기다린 최대 시간.
        timeout: Duration,
    },
}

impl fmt::Display for DocumentThreadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DocumentThreadError::Spawn { kind } => {
                write!(f, "document thread를 만들지 못했습니다: {kind}")
            }
            DocumentThreadError::RoleBind(error) => {
                write!(f, "document thread 역할 bind 실패: {error}")
            }
            DocumentThreadError::ShutdownFromDocumentThread => {
                write!(f, "document thread에서 자기 자신을 종료할 수 없습니다")
            }
            DocumentThreadError::Panicked => write!(f, "document thread가 panic으로 끝났습니다"),
            DocumentThreadError::ShutdownTimedOut { timeout } => write!(
                f,
                "document thread가 {timeout:?} 안에 끝나지 않아 기다리지 않고 분리했습니다"
            ),
        }
    }
}

impl std::error::Error for DocumentThreadError {}

/// document thread가 끝났는지(정상 종료·panic 모두) 알리는 신호.
#[derive(Debug, Default)]
struct ExitSignal {
    exited: Mutex<bool>,
    changed: Condvar,
}

impl ExitSignal {
    fn mark(&self) {
        *self.exited.lock().unwrap_or_else(PoisonError::into_inner) = true;
        self.changed.notify_all();
    }

    /// 최대 `timeout` 동안 thread 종료를 기다립니다. 끝났으면 `true`입니다.
    fn wait(&self, timeout: Duration) -> bool {
        let exited = self.exited.lock().unwrap_or_else(PoisonError::into_inner);
        let (exited, _) = self
            .changed
            .wait_timeout_while(exited, timeout, |exited| !*exited)
            .unwrap_or_else(PoisonError::into_inner);
        *exited
    }
}

/// thread가 어떤 경로로 끝나든(panic 포함) drop에서 [`ExitSignal`]을 세웁니다.
struct MarkExitOnDrop(Arc<ExitSignal>);

impl Drop for MarkExitOnDrop {
    fn drop(&mut self) {
        self.0.mark();
    }
}

/// 유일한 문서 작성자 thread와 그 event loop.
///
/// drop하면 [`DocumentThread::shutdown`]과 같이 접수를 닫고 남은 job을 처리한 뒤 join합니다.
pub struct DocumentThread {
    inbox: Arc<Inbox>,
    thread_id: ThreadId,
    join: Option<JoinHandle<Result<DocumentLoopStats, DocumentThreadError>>>,
    exit: Arc<ExitSignal>,
}

impl fmt::Debug for DocumentThread {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DocumentThread")
            .field("thread_id", &self.thread_id)
            .field("running", &self.join.is_some())
            .finish()
    }
}

impl DocumentThread {
    /// 기본 lane 용량([`QueueCapacity::default`])으로 document thread를 시작합니다.
    pub fn spawn() -> Result<DocumentThread, DocumentThreadError> {
        DocumentThread::spawn_with(QueueCapacity::default())
    }

    /// lane 용량을 지정해 document thread를 시작합니다.
    pub fn spawn_with(capacity: QueueCapacity) -> Result<DocumentThread, DocumentThreadError> {
        let inbox = Arc::new(Inbox::new(capacity));
        let loop_inbox = Arc::clone(&inbox);
        let exit = Arc::new(ExitSignal::default());
        let loop_exit = MarkExitOnDrop(Arc::clone(&exit));
        let join = thread::Builder::new()
            .name(DOCUMENT_THREAD_NAME.to_string())
            .stack_size(DOCUMENT_THREAD_STACK_BYTES)
            .spawn(move || {
                let _exit = loop_exit;
                run_loop(loop_inbox)
            })
            .map_err(|error| DocumentThreadError::Spawn { kind: error.kind() })?;
        let thread_id = join.thread().id();
        Ok(DocumentThread {
            inbox,
            thread_id,
            join: Some(join),
            exit,
        })
    }

    /// job 접수 handle.
    pub fn sender(&self) -> DocumentSender {
        DocumentSender {
            inbox: Arc::clone(&self.inbox),
        }
    }

    /// document thread의 id.
    pub fn thread_id(&self) -> ThreadId {
        self.thread_id
    }

    /// 접수를 닫고, 이미 접수된 job을 모두 실행한 뒤 thread를 join합니다.
    ///
    /// document thread 자신(job 안)에서 호출하면 접수만 닫고
    /// [`DocumentThreadError::ShutdownFromDocumentThread`]를 반환합니다.
    pub fn shutdown(mut self) -> Result<DocumentLoopStats, DocumentThreadError> {
        self.stop_within(None)
    }

    /// [`DocumentThread::shutdown`]과 같이 종료하되 thread가 `timeout` 안에 끝나지 않으면 기다리지
    /// 않습니다.
    ///
    /// 시간을 넘기면 아직 시작하지 않은 job을 실행하지 않고 버리고(ticket은 [`JobError::Lost`]),
    /// thread를 분리한 뒤 [`DocumentThreadError::ShutdownTimedOut`]을 반환합니다. 실행 중인 job은
    /// 끊지 않으며, 그 job이 끝나면 thread가 스스로 끝납니다.
    pub fn shutdown_timeout(
        mut self,
        timeout: Duration,
    ) -> Result<DocumentLoopStats, DocumentThreadError> {
        self.stop_within(Some(timeout))
    }

    /// 접수를 닫고 thread를 join합니다. `timeout`이 있으면 그 시간까지만 기다립니다.
    pub(crate) fn stop_within(
        &mut self,
        timeout: Option<Duration>,
    ) -> Result<DocumentLoopStats, DocumentThreadError> {
        self.inbox.close();
        let Some(join) = self.join.take() else {
            return Ok(DocumentLoopStats::default());
        };
        if thread::current().id() == self.thread_id {
            // 자기 자신을 join하면 deadlock입니다. handle을 버려 thread를 detach하고, thread는
            // 남은 job을 처리한 뒤 스스로 끝납니다.
            drop(join);
            return Err(DocumentThreadError::ShutdownFromDocumentThread);
        }
        if let Some(timeout) = timeout {
            if !self.exit.wait(timeout) {
                // 시작하지 않은 job은 lock 밖에서 버립니다. 실행 중인 job이 끝나면 수신함이 닫혀
                // 비었으므로 loop가 끝납니다.
                for job in self.inbox.close_and_drain() {
                    job.discard(JobError::Lost);
                }
                drop(join);
                return Err(DocumentThreadError::ShutdownTimedOut { timeout });
            }
        }
        match join.join() {
            Ok(result) => result,
            Err(_) => Err(DocumentThreadError::Panicked),
        }
    }
}

impl Drop for DocumentThread {
    fn drop(&mut self) {
        if self.join.is_some() {
            let _ = self.stop_within(None);
        }
    }
}

/// document thread event loop: 가장 높은 우선순위 lane의 가장 오래된 job부터 하나씩 실행합니다.
fn run_loop(inbox: Arc<Inbox>) -> Result<DocumentLoopStats, DocumentThreadError> {
    let _close_on_exit = CloseOnExit {
        inbox: Arc::clone(&inbox),
    };
    let _role = bind_thread_role(ThreadRole::Document).map_err(DocumentThreadError::RoleBind)?;
    let mut context = DocumentContext::new();
    let mut stats = DocumentLoopStats::default();
    while let Some(job) = inbox.pop_blocking() {
        job.run(&mut context);
        stats.jobs_run = stats.jobs_run.saturating_add(1);
    }
    Ok(stats)
}

// ---------------------------------------------------------------------------
// thread별 종료 순서 (XII.1.6)
// ---------------------------------------------------------------------------

/// 앱 runtime thread 종료 단계(XII.1.6, ADR-0083 결정 6). [`ShutdownStage::ORDER`] 순서로만 실행합니다.
///
/// - UI stop: 셸이 새 입력·요청을 보내지 않게 합니다(호출자가 넘긴 정지 동작).
/// - command drain/cancel: document thread 접수를 닫고 남은 job을 실행합니다. 제한 시간을 넘기면 시작하지 않은
///   job을 버립니다([`JobError::Lost`]). render·worker가 아직 살아 있으므로 drain 중 job이 render publish나 worker
///   제출을 해도 막히지 않습니다.
/// - render stop: 더 이상 새 frame이 오지 않으므로 render thread를 멈춥니다.
/// - worker stop: document job이 더 제출하지 않으므로 worker pool을 닫고 join합니다.
/// - runtime destroy: 남은 공유 상태를 버립니다.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ShutdownStage {
    /// UI 입력·요청 정지.
    UiStop,
    /// command 수신 종료와 남은 job 실행(제한 시간을 넘기면 취소).
    CommandDrain,
    /// render thread 정지.
    RenderStop,
    /// worker pool 정지.
    WorkerStop,
    /// runtime 공유 상태 해제.
    RuntimeDestroy,
}

impl ShutdownStage {
    /// 고정 순서.
    pub const ORDER: [ShutdownStage; 5] = [
        ShutdownStage::UiStop,
        ShutdownStage::CommandDrain,
        ShutdownStage::RenderStop,
        ShutdownStage::WorkerStop,
        ShutdownStage::RuntimeDestroy,
    ];

    /// 안정 문자열 code.
    pub fn code(self) -> &'static str {
        match self {
            ShutdownStage::UiStop => "ui-stop",
            ShutdownStage::CommandDrain => "command-drain",
            ShutdownStage::RenderStop => "render-stop",
            ShutdownStage::WorkerStop => "worker-stop",
            ShutdownStage::RuntimeDestroy => "runtime-destroy",
        }
    }
}

/// [`RuntimeThreads::shutdown`] 결과.
#[derive(Debug)]
pub struct ShutdownReport {
    /// 실행한 단계(항상 [`ShutdownStage::ORDER`]).
    pub stages: Vec<ShutdownStage>,
    /// document thread 종료 결과.
    pub document: Result<DocumentLoopStats, DocumentThreadError>,
    /// render thread 종료 결과(없었으면 `None`).
    pub render: Option<
        Result<crate::render_thread::RenderLoopStats, crate::render_thread::RenderThreadError>,
    >,
    /// worker pool 종료 결과(없었으면 `None`).
    pub workers: Option<crate::worker_pool::WorkerPoolShutdown>,
}

/// UI 정지 동작.
type UiStop = Box<dyn FnOnce() + Send>;

/// 앱 runtime thread 묶음. 종료는 [`RuntimeThreads::shutdown`] 하나로만 하며 순서는 [`ShutdownStage::ORDER`]입니다.
/// drop도 같은 순서로 종료합니다.
pub struct RuntimeThreads<S: Send + 'static> {
    ui_stop: Option<UiStop>,
    document: Option<DocumentThread>,
    render: Option<crate::render_thread::RenderThread<S>>,
    workers: Option<crate::worker_pool::WorkerPool>,
    /// runtime destroy 단계에서 버리는 공유 상태.
    shared: Option<Box<dyn Send>>,
}

impl<S: Send + 'static> fmt::Debug for RuntimeThreads<S> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RuntimeThreads")
            .field("document", &self.document)
            .field("render", &self.render)
            .field("workers", &self.workers.is_some())
            .finish()
    }
}

impl<S: Send + 'static> RuntimeThreads<S> {
    /// document thread와 선택적 render thread·worker pool을 묶습니다.
    pub fn new(
        document: DocumentThread,
        render: Option<crate::render_thread::RenderThread<S>>,
        workers: Option<crate::worker_pool::WorkerPool>,
    ) -> RuntimeThreads<S> {
        RuntimeThreads {
            ui_stop: None,
            document: Some(document),
            render,
            workers,
            shared: None,
        }
    }

    /// UI stop 단계에서 실행할 동작(셸 입력 정지)을 정합니다.
    pub fn with_ui_stop(mut self, stop: impl FnOnce() + Send + 'static) -> RuntimeThreads<S> {
        self.ui_stop = Some(Box::new(stop));
        self
    }

    /// runtime destroy 단계에서 버릴 공유 상태를 맡깁니다.
    pub fn with_shared(mut self, shared: impl Send + 'static) -> RuntimeThreads<S> {
        self.shared = Some(Box::new(shared));
        self
    }

    /// document thread 접수 handle.
    pub fn sender(&self) -> Option<DocumentSender> {
        self.document.as_ref().map(DocumentThread::sender)
    }

    /// worker pool.
    pub fn workers(&self) -> Option<&crate::worker_pool::WorkerPool> {
        self.workers.as_ref()
    }

    /// 고정 순서로 종료합니다. `drain_timeout`은 command drain 단계가 기다리는 상한입니다(`None`이면 끝까지).
    pub fn shutdown(mut self, drain_timeout: Option<Duration>) -> ShutdownReport {
        self.stop(drain_timeout)
    }

    fn stop(&mut self, drain_timeout: Option<Duration>) -> ShutdownReport {
        let mut stages = Vec::with_capacity(ShutdownStage::ORDER.len());
        stages.push(ShutdownStage::UiStop);
        if let Some(stop) = self.ui_stop.take() {
            stop();
        }
        stages.push(ShutdownStage::CommandDrain);
        let document = match self.document.take() {
            Some(mut document) => document.stop_within(drain_timeout),
            None => Ok(DocumentLoopStats::default()),
        };
        stages.push(ShutdownStage::RenderStop);
        let render = self
            .render
            .take()
            .map(crate::render_thread::RenderThread::shutdown);
        stages.push(ShutdownStage::WorkerStop);
        let workers = self
            .workers
            .take()
            .map(crate::worker_pool::WorkerPool::shutdown);
        stages.push(ShutdownStage::RuntimeDestroy);
        drop(self.shared.take());
        ShutdownReport {
            stages,
            document,
            render,
            workers,
        }
    }
}

impl<S: Send + 'static> Drop for RuntimeThreads<S> {
    fn drop(&mut self) {
        if self.document.is_some() || self.render.is_some() || self.workers.is_some() {
            let _ = self.stop(None);
        }
    }
}
