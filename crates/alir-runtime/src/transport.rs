use crate::{
    chat::{Generate, GenerationStats},
    protocol::{self, Load, Loaded, Reply, Request, Response, VERSION},
};
#[cfg(feature = "worker")]
use crate::{
    engine::{Model, Progress},
    protocol::{GpuBudget, GpuStage, Placement},
};
use std::{
    ffi::c_void,
    fs::File,
    io,
    os::windows::{
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
        process::CommandExt,
    },
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};
#[cfg(feature = "worker")]
use std::{fs::OpenOptions, os::windows::fs::OpenOptionsExt};
use windows_sys::Win32::{
    Foundation::{
        CloseHandle, ERROR_NO_DATA, ERROR_PIPE_CONNECTED, ERROR_PIPE_LISTENING, HANDLE,
        INVALID_HANDLE_VALUE, LocalFree,
    },
    Security::{
        Authorization::{
            ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW,
        },
        GetTokenInformation, PSECURITY_DESCRIPTOR, SECURITY_ATTRIBUTES, TOKEN_ELEVATION,
        TOKEN_QUERY, TOKEN_USER, TokenElevation, TokenUser,
    },
    Storage::FileSystem::{FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX},
    System::{
        JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
            JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOB_OBJECT_LIMIT_PROCESS_MEMORY,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            QueryInformationJobObject, SetInformationJobObject,
        },
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId, PIPE_NOWAIT,
            PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE, PIPE_WAIT, PeekNamedPipe,
            SetNamedPipeHandleState,
        },
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
};
#[cfg(feature = "worker")]
use windows_sys::Win32::{
    Storage::FileSystem::{SECURITY_IDENTIFICATION, SECURITY_SQOS_PRESENT},
    System::Pipes::GetNamedPipeServerProcessId,
};

const TIMEOUT: Duration = Duration::from_secs(5);
const PIPE_PREFIX: &str = r"\\.\pipe\alir-";

fn denied(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::PermissionDenied, message)
}

fn expired() -> io::Error {
    io::Error::new(io::ErrorKind::TimedOut, "worker connection check timed out")
}

fn checked(result: i32) -> io::Result<()> {
    if result == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

struct Token(HANDLE);

impl Token {
    fn current() -> io::Result<Self> {
        let mut token = std::ptr::null_mut();
        // SAFETY: the current-process pseudo-handle is valid and token is an output pointer.
        checked(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) })?;
        Ok(Self(token))
    }

    fn sid(&self) -> io::Result<String> {
        let mut size = 0;
        // SAFETY: the first call requests the required length without an output buffer.
        unsafe { GetTokenInformation(self.0, TokenUser, std::ptr::null_mut(), 0, &mut size) };
        if size < std::mem::size_of::<TOKEN_USER>() as u32 {
            return Err(io::Error::last_os_error());
        }
        let mut words = vec![0usize; (size as usize).div_ceil(std::mem::size_of::<usize>())];
        let buffer = words.as_mut_ptr().cast();
        // SAFETY: the buffer is aligned for TOKEN_USER and has at least size bytes.
        checked(unsafe { GetTokenInformation(self.0, TokenUser, buffer, size, &mut size) })?;
        let mut sid_text = std::ptr::null_mut();
        // SAFETY: GetTokenInformation initialized TOKEN_USER and its SID lives in the buffer.
        checked(unsafe {
            ConvertSidToStringSidW((*buffer.cast::<TOKEN_USER>()).User.Sid, &mut sid_text)
        })?;
        let sid = LocalAllocation(sid_text.cast());
        // SAFETY: ConvertSidToStringSidW returned a null-terminated UTF-16 string.
        let len = (0..)
            .take_while(|&offset| unsafe { *sid.0.cast::<u16>().add(offset) != 0 })
            .count();
        let value = unsafe { std::slice::from_raw_parts(sid.0.cast::<u16>(), len) };
        String::from_utf16(value).map_err(io::Error::other)
    }

    fn require_unelevated(&self) -> io::Result<()> {
        let mut elevation = TOKEN_ELEVATION::default();
        let mut size = 0;
        // SAFETY: the destination is a writable TOKEN_ELEVATION of the given size.
        checked(unsafe {
            GetTokenInformation(
                self.0,
                TokenElevation,
                (&mut elevation as *mut TOKEN_ELEVATION).cast(),
                std::mem::size_of::<TOKEN_ELEVATION>() as u32,
                &mut size,
            )
        })?;
        if elevation.TokenIsElevated != 0 {
            return Err(denied(
                "The ALIR worker must run without administrator elevation",
            ));
        }
        Ok(())
    }
}

impl Drop for Token {
    fn drop(&mut self) {
        // SAFETY: OpenProcessToken returned an owned handle.
        unsafe { CloseHandle(self.0) };
    }
}

struct LocalAllocation(*mut c_void);

impl Drop for LocalAllocation {
    fn drop(&mut self) {
        // SAFETY: the Windows conversion APIs allocate this pointer with LocalAlloc.
        unsafe { LocalFree(self.0) };
    }
}

struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain([0]).collect()
}

fn create_pipe(name: &str) -> io::Result<File> {
    let token = Token::current()?;
    token.require_unelevated()?;
    let sddl = wide(&format!("D:P(A;;GA;;;{})", token.sid()?));
    let mut descriptor: PSECURITY_DESCRIPTOR = std::ptr::null_mut();
    // SAFETY: the descriptor is a writable output pointer and the SDDL string is terminated.
    checked(unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            1,
            &mut descriptor,
            std::ptr::null_mut(),
        )
    })?;
    let descriptor = LocalAllocation(descriptor);
    let security = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor.0,
        bInheritHandle: 0,
    };
    let name = wide(name);
    // SAFETY: name and security descriptor are valid for the duration of the call.
    let handle = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            PIPE_ACCESS_DUPLEX | FILE_FLAG_FIRST_PIPE_INSTANCE,
            PIPE_TYPE_BYTE | PIPE_NOWAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            (protocol::MAX_FRAME + 4) as u32,
            (protocol::MAX_FRAME + 4) as u32,
            0,
            &security,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: CreateNamedPipeW returned an owned handle.
    Ok(unsafe { File::from_raw_handle(handle) })
}

fn connect(pipe: &File, worker: &mut Child, deadline: Instant) -> io::Result<()> {
    let handle = pipe.as_raw_handle();
    loop {
        // SAFETY: this is a live synchronous pipe handle.
        if unsafe { ConnectNamedPipe(handle, std::ptr::null_mut()) } == 0 {
            let error = io::Error::last_os_error();
            match error.raw_os_error().map(|code| code as u32) {
                Some(ERROR_PIPE_CONNECTED) => break,
                Some(ERROR_PIPE_LISTENING) => {}
                Some(ERROR_NO_DATA) => {
                    return Err(io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "worker disconnected",
                    ));
                }
                _ => return Err(error),
            }
        }
        if let Some(status) = worker.try_wait()? {
            return Err(io::Error::other(format!(
                "worker exited before connecting ({status})"
            )));
        }
        if Instant::now() >= deadline {
            return Err(expired());
        }
        thread::sleep(Duration::from_millis(15));
    }

    let mut peer = 0;
    // SAFETY: handle is the connected server and peer is a writable process ID.
    checked(unsafe { GetNamedPipeClientProcessId(handle, &mut peer) })?;
    if peer != worker.id() {
        return Err(denied("unexpected named pipe client"));
    }
    // SAFETY: the live pipe handle is synchronous and mode is valid for the call.
    checked(unsafe {
        SetNamedPipeHandleState(handle, &PIPE_WAIT, std::ptr::null(), std::ptr::null())
    })
}

pub fn probe_worker(executable: &Path) -> io::Result<()> {
    let (mut pipe, worker) = open_worker(executable, None)?;
    let deadline = Instant::now() + TIMEOUT;

    let (result_tx, result_rx) = mpsc::sync_channel(1);
    let exchange = thread::spawn(move || {
        let _ = result_tx.send(protocol::probe(&mut pipe));
    });
    let result = result_rx
        .recv_timeout(deadline.saturating_duration_since(Instant::now()))
        .map_err(|error| match error {
            mpsc::RecvTimeoutError::Timeout => expired(),
            mpsc::RecvTimeoutError::Disconnected => {
                io::Error::other("worker exchange ended unexpectedly")
            }
        });
    drop(worker);
    exchange
        .join()
        .map_err(|_| io::Error::other("worker exchange panicked"))?;
    result?
}

fn open_worker(executable: &Path, threads: Option<u32>) -> io::Result<(File, Worker)> {
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|error| io::Error::other(error.to_string()))?;
    let suffix: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    let name = format!("{PIPE_PREFIX}{suffix}");
    let pipe = create_pipe(&name)?;
    let mut command = Command::new(executable);
    command
        .creation_flags(0x08000000)
        .args([&name, &std::process::id().to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(if std::env::var_os("ALIR_WORKER_DIAGNOSTICS").is_some() {
            Stdio::inherit()
        } else {
            Stdio::null()
        });
    if let Some(threads) = threads {
        command
            .env("RAYON_NUM_THREADS", threads.to_string())
            .env("TOKENIZERS_PARALLELISM", "false");
    }
    let mut worker = Worker(command.spawn()?);
    let deadline = Instant::now() + TIMEOUT;
    connect(&pipe, &mut worker.0, deadline)?;

    Ok((pipe, worker))
}

#[cfg(feature = "worker")]
pub fn run_worker(name: &str, parent_pid: u32) -> io::Result<()> {
    let valid = name.strip_prefix(PIPE_PREFIX).is_some_and(|suffix| {
        suffix.len() == 32 && suffix.bytes().all(|byte| byte.is_ascii_hexdigit())
    });
    if !valid || parent_pid == 0 {
        return Err(denied("invalid ALIR pipe endpoint"));
    }
    Token::current()?.require_unelevated()?;
    let mut pipe = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION)
        .open(name)?;
    let mut peer = 0;
    // SAFETY: pipe is a connected client and peer is a writable process ID.
    checked(unsafe { GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut peer) })?;
    if peer != parent_pid {
        return Err(denied("unexpected named pipe server"));
    }
    serve_session(&mut pipe)
}

fn attach_memory_job(worker: &Worker, memory_bytes: u64) -> io::Result<OwnedHandle> {
    let cap = usize::try_from(memory_bytes).map_err(io::Error::other)?;
    if cap == 0 {
        return Err(denied("Worker requires a positive RAM limit"));
    }
    // SAFETY: the job is unnamed and uses default non-inheritable security attributes.
    let handle = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
    if handle.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the newly created job handle is owned by the caller.
    let job = unsafe { OwnedHandle::from_raw_handle(handle) };
    let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
    limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
        | JOB_OBJECT_LIMIT_PROCESS_MEMORY
        | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    limits.BasicLimitInformation.ActiveProcessLimit = 1;
    limits.ProcessMemoryLimit = cap;
    // SAFETY: both handles are live and the structure matches the selected information class.
    checked(unsafe {
        SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            std::mem::size_of_val(&limits) as u32,
        )
    })?;
    checked(unsafe { AssignProcessToJobObject(job.as_raw_handle(), worker.0.as_raw_handle()) })
        .map_err(|error| {
            io::Error::other(format!(
                "Windows could not enforce the worker RAM budget: {error}"
            ))
        })?;
    Ok(job)
}

pub struct Session {
    pipe: File,
    _worker: Worker,
    job: OwnedHandle,
    next_id: u64,
}

#[derive(Debug)]
pub enum SessionError {
    Worker(io::Error),
    Request(String),
}

impl std::fmt::Display for SessionError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Worker(error) => write!(f, "Worker stopped: {error}"),
            Self::Request(message) => f.write_str(message),
        }
    }
}

impl std::error::Error for SessionError {}

impl From<io::Error> for SessionError {
    fn from(error: io::Error) -> Self {
        Self::Worker(error)
    }
}

impl Session {
    pub fn load(
        executable: &Path,
        request: Load,
        memory_bytes: u64,
    ) -> Result<(Self, Loaded), SessionError> {
        let (pipe, worker) = open_worker(executable, Some(request.threads))?;
        let job = attach_memory_job(&worker, memory_bytes)?;
        let mut session = Self {
            pipe,
            _worker: worker,
            job,
            next_id: 1,
        };
        let hello = session.send(protocol::Command::Probe)?;
        if !matches!(
            session.wait_reply(hello, Duration::from_secs(10))?,
            Reply::Ready
        ) {
            return Err(io::Error::other("Expected a worker handshake").into());
        }
        let id = session.send(protocol::Command::Load(request))?;
        match session.wait_reply(id, Duration::from_secs(120))? {
            Reply::Loaded(info) => Ok((session, info)),
            Reply::Error(error) => Err(SessionError::Request(error)),
            _ => Err(io::Error::other("Expected a model load reply").into()),
        }
    }

    pub fn generate(
        &mut self,
        request: Generate,
        cancel: &AtomicBool,
        mut text: impl FnMut(String) -> bool,
    ) -> Result<GenerationStats, SessionError> {
        let id = self.send(protocol::Command::Generate(request))?;
        let deadline = Instant::now() + Duration::from_secs(600);
        let mut cancel_deadline = None;
        let mut sink_open = true;
        loop {
            if cancel_deadline.is_none() && (cancel.load(Ordering::Acquire) || !sink_open) {
                self.write(id, protocol::Command::Cancel)?;
                cancel_deadline = Some(Instant::now() + Duration::from_secs(15));
            }
            if let Some(response) = self.poll_reply()? {
                protocol::validate_identity(response.version, response.id, id)?;
                match response.result {
                    Reply::Text(chunk) => {
                        sink_open = sink_open && text(chunk);
                    }
                    Reply::Done(mut stats) => {
                        stats.peak_worker_commit_mib = self.peak_commit_mib();
                        return Ok(stats);
                    }
                    Reply::Error(error) => return Err(SessionError::Request(error)),
                    Reply::Stopped(error) => return Err(io::Error::other(error).into()),
                    _ => return Err(io::Error::other("Unexpected reply during generation").into()),
                }
            }
            let now = Instant::now();
            if now >= deadline || cancel_deadline.is_some_and(|limit| now >= limit) {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Inference did not respond before its deadline",
                )
                .into());
            }
            thread::sleep(Duration::from_millis(10));
        }
    }

    fn peak_commit_mib(&self) -> Option<u64> {
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        // SAFETY: info is writable and matches the job information class and size.
        let result = unsafe {
            QueryInformationJobObject(
                self.job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&mut info as *mut JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&info) as u32,
                std::ptr::null_mut(),
            )
        };
        (result != 0).then(|| (info.PeakProcessMemoryUsed as u64).div_ceil(1024 * 1024))
    }

    fn poll_reply(&mut self) -> io::Result<Option<Response>> {
        available::<Response>(&mut self.pipe).map_err(|error| {
            if error.kind() != io::ErrorKind::BrokenPipe {
                return error;
            }
            let exit = self
                ._worker
                .0
                .try_wait()
                .ok()
                .flatten()
                .map(|status| format!("; {status}"))
                .unwrap_or_default();
            let memory = self
                .peak_commit_mib()
                .map(|mib| format!("; peak worker commit {mib} MiB"))
                .unwrap_or_default();
            io::Error::new(error.kind(), format!("{error}{exit}{memory}"))
        })
    }

    fn send(&mut self, command: protocol::Command) -> io::Result<u64> {
        let id = self.next_id;
        self.next_id = id
            .checked_add(1)
            .ok_or_else(|| io::Error::other("IPC request IDs exhausted"))?;
        self.write(id, command)?;
        Ok(id)
    }

    fn write(&mut self, id: u64, command: protocol::Command) -> io::Result<()> {
        protocol::write_message(
            &mut self.pipe,
            &Request {
                version: VERSION,
                id,
                command,
            },
        )
    }

    fn wait_reply(&mut self, id: u64, timeout: Duration) -> io::Result<Reply> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(reply) = self.poll_reply()? {
                protocol::validate_identity(reply.version, reply.id, id)?;
                return Ok(reply.result);
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "Model worker did not respond",
                ));
            }
            thread::sleep(Duration::from_millis(15));
        }
    }
}

fn available<T: serde::de::DeserializeOwned>(pipe: &mut File) -> io::Result<Option<T>> {
    let mut header = [0u8; 4];
    let mut read = 0;
    let mut waiting = 0;
    // SAFETY: the pipe handle is live, header can hold four bytes, and counts are writable.
    checked(unsafe {
        PeekNamedPipe(
            pipe.as_raw_handle(),
            header.as_mut_ptr().cast(),
            4,
            &mut read,
            &mut waiting,
            std::ptr::null_mut(),
        )
    })?;
    if read < 4 {
        return Ok(None);
    }
    let size = u32::from_le_bytes(header) as usize;
    if size == 0 || size > protocol::MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "IPC frame size outside allowed range",
        ));
    }
    if (waiting as usize) < size + 4 {
        return Ok(None);
    }
    protocol::read_message(pipe).map(Some)
}

#[cfg(feature = "worker")]
fn reply(pipe: &mut File, id: u64, result: Reply) -> io::Result<()> {
    protocol::write_message(
        pipe,
        &Response {
            version: VERSION,
            id,
            result,
        },
    )
}

#[cfg(feature = "worker")]
fn serve_session(pipe: &mut File) -> io::Result<()> {
    protocol::serve(pipe)?;
    let mut next_id: u64 = 2;
    let mut model = None;
    let mut last_generation = None;
    loop {
        let request: Request = protocol::read_message(pipe)?;
        if matches!(request.command, protocol::Command::Cancel)
            && last_generation == Some(request.id)
        {
            protocol::validate_identity(request.version, request.id, request.id)?;
            continue;
        }
        protocol::validate_identity(request.version, request.id, next_id)?;
        next_id = next_id
            .checked_add(1)
            .ok_or_else(|| io::Error::other("IPC request IDs exhausted"))?;
        let id = request.id;
        match request.command {
            protocol::Command::Load(load) if id == 2 => {
                let start = Instant::now();
                match load_model(load) {
                    Ok((loaded, stages)) => {
                        model = Some(loaded);
                        reply(
                            pipe,
                            id,
                            Reply::Loaded(Loaded {
                                load_ms: start.elapsed().as_millis() as u64,
                                stages,
                            }),
                        )?;
                    }
                    Err(err) => reply(pipe, id, Reply::Error(format!("{err:#}")))?,
                }
            }
            protocol::Command::Generate(request) => {
                let Some((active, gpu_budget)) = &mut model else {
                    reply(
                        pipe,
                        id,
                        Reply::Error("Load the model before generating".into()),
                    )?;
                    continue;
                };
                last_generation = Some(id);
                let mut gpu_failure = false;
                let mut check_at = Instant::now();
                let stats = active.generate(request, |progress| {
                    if !gpu_budget.is_empty() && Instant::now() >= check_at {
                        check_at = Instant::now() + Duration::from_millis(250);
                        if let Err(error) = gpu_budget
                            .iter()
                            .try_for_each(crate::gpu::MemoryGuard::check)
                        {
                            gpu_failure = true;
                            return Err(error);
                        }
                    }
                    if let Some(cancel) = available::<Request>(pipe)? {
                        protocol::validate_identity(cancel.version, cancel.id, id)?;
                        anyhow::ensure!(
                            matches!(cancel.command, protocol::Command::Cancel),
                            "Unexpected command during generation"
                        );
                        return Ok(false);
                    }
                    if let Progress::Text(text) = progress {
                        reply(pipe, id, Reply::Text(text))?;
                    }
                    Ok(true)
                });
                match stats {
                    Ok(stats) => reply(pipe, id, Reply::Done(stats))?,
                    Err(error) if gpu_failure => {
                        model = None;
                        reply(pipe, id, Reply::Stopped(format!("{error:#}")))?;
                    }
                    Err(error) => reply(pipe, id, Reply::Error(format!("{error:#}")))?,
                }
            }
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "Unexpected inference command",
                ));
            }
        }
    }
}

#[cfg(feature = "worker")]
fn load_model(
    load: Load,
) -> anyhow::Result<((Model, Vec<crate::gpu::MemoryGuard>), Vec<GpuStage>)> {
    use anyhow::Context;
    let entry = if let Some(local) = load.local_model.as_ref() {
        anyhow::ensure!(
            local.id == load.model_id
                && local.id == format!("local-{}", local.sha256)
                && local.local.is_some()
                && !local.split_supported,
            "Invalid imported model descriptor"
        );
        local
    } else {
        crate::catalog::model(&load.model_id)?
    };
    let available_threads = thread::available_parallelism()?.get();
    anyhow::ensure!(
        load.threads >= 1 && load.threads as usize <= available_threads,
        "Worker thread budget exceeds available logical processors"
    );
    rayon::ThreadPoolBuilder::new()
        .num_threads(load.threads as usize)
        .build_global()?;
    let (model, guards, stages) = match load.device {
        Placement::Cpu => (
            Model::load(&load.path, entry, candle_core::Device::Cpu, load.context)?,
            vec![],
            vec![],
        ),
        Placement::Cuda {
            adapter_id,
            memory_bytes,
        } => {
            anyhow::ensure!(
                crate::gpu::CUDA_BUILT,
                "CUDA inference is unavailable in this build"
            );
            let guard = crate::gpu::MemoryGuard::new(
                &adapter_id,
                memory_bytes,
                entry.estimated_gpu(load.context)?,
            )?;
            let device = crate::gpu::open_cuda(&adapter_id)?;
            (
                Model::load(&load.path, entry, device, load.context)?,
                vec![guard],
                vec![GpuStage {
                    adapter_id,
                    first_layer: 0,
                    layer_count: entry.layers,
                    estimated_mib: entry.estimated_gpu(load.context)?.div_ceil(1024 * 1024),
                }],
            )
        }
        Placement::CudaSplit { adapters } => {
            anyhow::ensure!(
                crate::gpu::CUDA_BUILT,
                "CUDA inference is unavailable in this build"
            );
            anyhow::ensure!(
                entry.split_supported,
                "Splitting is unavailable for this catalog model"
            );
            crate::gpu_plan::validate(&adapters)?;
            let guards = adapters
                .iter()
                .map(|adapter| {
                    crate::gpu::MemoryGuard::open(&adapter.adapter_id, adapter.memory_bytes)
                        .with_context(|| format!("GPU {}", adapter.adapter_id))
                })
                .collect::<anyhow::Result<Vec<_>>>()?;
            let available = adapters
                .iter()
                .zip(&guards)
                .map(|(adapter, guard)| {
                    Ok(GpuBudget {
                        adapter_id: adapter.adapter_id.clone(),
                        memory_bytes: guard.available()?,
                    })
                })
                .collect::<anyhow::Result<Vec<_>>>()?;
            let plan = crate::gpu_plan::plan(load.context, &available)?;
            let devices = plan
                .iter()
                .zip(&adapters)
                .map(|(stage, adapter)| {
                    Ok((
                        crate::gpu::open_cuda(&adapter.adapter_id)?,
                        stage.layers.len(),
                    ))
                })
                .collect::<anyhow::Result<Vec<_>>>()?;
            let model = Model::load_layered(&load.path, entry, &devices, load.context)?;
            let stages = plan
                .iter()
                .zip(adapters)
                .map(|(stage, adapter)| GpuStage {
                    adapter_id: adapter.adapter_id,
                    first_layer: stage.layers.start,
                    layer_count: stage.layers.len(),
                    estimated_mib: stage.bytes.div_ceil(1024 * 1024),
                })
                .collect();
            (model, guards, stages)
        }
    };
    for guard in &guards {
        guard.check()?;
    }
    Ok(((model, guards), stages))
}
