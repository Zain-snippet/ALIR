use crate::protocol;
use std::{
    ffi::c_void,
    fs::{File, OpenOptions},
    io,
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle},
    },
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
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
    Storage::FileSystem::{
        FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX, SECURITY_IDENTIFICATION,
        SECURITY_SQOS_PRESENT,
    },
    System::{
        Pipes::{
            ConnectNamedPipe, CreateNamedPipeW, GetNamedPipeClientProcessId,
            GetNamedPipeServerProcessId, PIPE_NOWAIT, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
            PIPE_WAIT, SetNamedPipeHandleState,
        },
        Threading::{GetCurrentProcess, OpenProcessToken},
    },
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
            64 * 1024,
            64 * 1024,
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
    let mut random = [0; 16];
    getrandom::fill(&mut random).map_err(|error| io::Error::other(error.to_string()))?;
    let suffix: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
    let name = format!("{PIPE_PREFIX}{suffix}");
    let mut pipe = create_pipe(&name)?;
    let mut worker = Worker(
        Command::new(executable)
            .args([&name, &std::process::id().to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()?,
    );
    let deadline = Instant::now() + TIMEOUT;
    connect(&pipe, &mut worker.0, deadline)?;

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
    protocol::serve(&mut pipe)
}
