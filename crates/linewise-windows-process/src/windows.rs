use linewise_core::native_stage::{
    NativeExecutionProcesses, NativeProcessDeathProof, NativeProcessPlatform, NativeStageKey,
    ProcessIncarnation,
};
use std::{
    ffi::{OsStr, OsString},
    fs::{File, OpenOptions},
    io,
    mem::{size_of, transmute},
    os::windows::{
        ffi::OsStrExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::PathBuf,
    ptr::{null, null_mut},
    sync::Arc,
    time::Duration,
};
use windows_sys::{
    core::GUID,
    Win32::{
        Foundation::*,
        Security::SECURITY_ATTRIBUTES,
        System::{
            Diagnostics::ToolHelp::*,
            JobObjects::*,
            LibraryLoader::{GetModuleHandleW, GetProcAddress},
            Pipes::CreatePipe,
            Threading::*,
        },
    },
};

/// Arguments are never passed through a shell. Debug intentionally omits them.
pub struct SpawnSpec {
    executable: PathBuf,
    arguments: Vec<OsString>,
    directory: Option<PathBuf>,
    single_process: bool,
}
impl SpawnSpec {
    pub fn new(executable: PathBuf) -> Self {
        Self {
            executable,
            arguments: Vec::new(),
            directory: None,
            single_process: false,
        }
    }
    pub fn arg(&mut self, argument: impl Into<OsString>) -> &mut Self {
        self.arguments.push(argument.into());
        self
    }
    pub fn args<I, S>(&mut self, arguments: I) -> &mut Self
    where
        I: IntoIterator<Item = S>,
        S: Into<OsString>,
    {
        self.arguments.extend(arguments.into_iter().map(Into::into));
        self
    }
    pub fn current_dir(&mut self, directory: PathBuf) -> &mut Self {
        self.directory = Some(directory);
        self
    }
    /// For a model domain whose durable identity binds only its main process.
    /// The kernel refuses additional processes in this job (including children).
    pub fn single_process_job(&mut self) -> &mut Self {
        self.single_process = true;
        self
    }
}
impl std::fmt::Debug for SpawnSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpawnSpec")
            .field("argument_count", &self.arguments.len())
            .finish_non_exhaustive()
    }
}
fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message)
}
fn wide(value: &OsStr) -> io::Result<Vec<u16>> {
    let mut bytes: Vec<u16> = value.encode_wide().collect();
    if bytes.contains(&0) {
        return Err(invalid("NUL in process specification"));
    }
    bytes.push(0);
    Ok(bytes)
}
fn quote(argument: &OsStr) -> io::Result<Vec<u16>> {
    let argument: Vec<u16> = argument.encode_wide().collect();
    if argument.contains(&0) {
        return Err(invalid("NUL in process argument"));
    }
    let mut quoted = vec![b'"' as u16];
    let mut slashes = 0;
    for unit in argument {
        if unit == b'\\' as u16 {
            slashes += 1;
            continue;
        }
        if unit == b'"' as u16 {
            quoted.extend(std::iter::repeat_n(b'\\' as u16, slashes * 2 + 1));
        } else {
            quoted.extend(std::iter::repeat_n(b'\\' as u16, slashes));
        }
        slashes = 0;
        quoted.push(unit);
    }
    quoted.extend(std::iter::repeat_n(b'\\' as u16, slashes * 2));
    quoted.push(b'"' as u16);
    Ok(quoted)
}
fn owned(handle: HANDLE) -> io::Result<OwnedHandle> {
    if handle.is_null() || handle == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: this helper is called only for new, uniquely owned API handles.
    Ok(unsafe { OwnedHandle::from_raw_handle(handle) })
}
fn pipe() -> io::Result<(OwnedHandle, OwnedHandle)> {
    let security = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: null_mut(),
        bInheritHandle: 1,
    };
    let mut read = null_mut();
    let mut write = null_mut();
    // SAFETY: output handles and a fully initialized security structure are live.
    if unsafe { CreatePipe(&mut read, &mut write, &security, 0) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((owned(read)?, owned(write)?))
}
fn inheritance(handle: HANDLE, inherit: bool) -> io::Result<()> {
    // SAFETY: caller retains ownership of this valid kernel handle.
    if unsafe {
        SetHandleInformation(
            handle,
            HANDLE_FLAG_INHERIT,
            if inherit { HANDLE_FLAG_INHERIT } else { 0 },
        )
    } == 0
    {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}
struct Attributes {
    storage: Vec<u128>,
}
impl Attributes {
    fn pointer(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.storage.as_mut_ptr().cast()
    }
    fn new(jobs: &mut [HANDLE], handles: &mut [HANDLE]) -> io::Result<Self> {
        let mut bytes = 0;
        // SAFETY: documented sizing call uses a null buffer and valid size ptr.
        let result = unsafe { InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut bytes) };
        if result != 0
            || bytes == 0
            || io::Error::last_os_error().raw_os_error() != Some(ERROR_INSUFFICIENT_BUFFER as i32)
        {
            return Err(io::Error::last_os_error());
        }
        let mut storage = vec![0u128; bytes.div_ceil(size_of::<u128>())];
        // SAFETY: at least 16-byte aligned buffer has the API-requested length.
        if unsafe {
            InitializeProcThreadAttributeList(storage.as_mut_ptr().cast(), 2, 0, &mut bytes)
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        let mut value = Self { storage };
        // SAFETY: handle arrays and the initialized attribute buffer remain alive
        // until synchronous CreateProcessW returns; neither backing array moves.
        if unsafe {
            UpdateProcThreadAttribute(
                value.pointer(),
                0,
                PROC_THREAD_ATTRIBUTE_JOB_LIST as usize,
                jobs.as_ptr().cast(),
                std::mem::size_of_val(jobs),
                null_mut(),
                null(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: same lifetime rule; only these inheritable stdio handles pass.
        if unsafe {
            UpdateProcThreadAttribute(
                value.pointer(),
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                handles.as_ptr().cast(),
                std::mem::size_of_val(handles),
                null_mut(),
                null(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(value)
    }
}
impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: exactly one deletion of the initialized in-place attribute list.
        unsafe {
            DeleteProcThreadAttributeList(self.pointer());
        }
    }
}

/// Owns the only non-inherited job handle. Process creation is atomically in
/// that KILL_ON_JOB_CLOSE job and suspended; persist identity BEFORE resume.
pub struct OwnedJobChild {
    job: Option<OwnedHandle>,
    process: Arc<OwnedHandle>,
    primary_thread: Option<OwnedHandle>,
    identity: Option<ProcessIncarnation>,
    stdin: Option<File>,
    stdout: Option<File>,
}
impl std::fmt::Debug for OwnedJobChild {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OwnedJobChild")
            .field("pid", &self.identity.as_ref().map(|i| i.pid))
            .field("suspended", &self.primary_thread.is_some())
            .finish_non_exhaustive()
    }
}
impl OwnedJobChild {
    pub fn spawn_suspended(spec: &SpawnSpec) -> io::Result<Self> {
        Self::spawn_suspended_tracked(spec).map_err(|failure| failure.error)
    }
    /// Post-CreateProcess failure retains the exact suspended child. The caller
    /// must actually terminate/wait it; absence of a ready identity is NOT exit.
    pub fn spawn_suspended_tracked(spec: &SpawnSpec) -> Result<Self, SuspendedSpawnFailure> {
        Self::spawn_with_identity(spec, identity_from_handle)
    }
    fn spawn_with_identity(
        spec: &SpawnSpec,
        capture: fn(HANDLE, u32, String) -> io::Result<ProcessIncarnation>,
    ) -> Result<Self, SuspendedSpawnFailure> {
        if !spec.executable.is_absolute() {
            return Err(invalid("absolute executable required").into());
        }
        let boot = boot_identity()?;
        let application = wide(spec.executable.as_os_str())?;
        let mut command = quote(spec.executable.as_os_str())?;
        for argument in &spec.arguments {
            command.push(b' ' as u16);
            command.extend(quote(argument)?);
        }
        command.push(0);
        if command.len() > 32_767 {
            return Err(invalid("process command line too long").into());
        }
        let directory = spec
            .directory
            .as_ref()
            .map(|d| wide(d.as_os_str()))
            .transpose()?;
        // SAFETY: unnamed, non-inheritable job, no caller pointers are retained.
        let job = owned(unsafe { CreateJobObjectW(null(), null()) })?;
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if spec.single_process {
            limits.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
            limits.BasicLimitInformation.ActiveProcessLimit = 1;
        }
        // SAFETY: exact documented structure and size for this information class.
        if unsafe {
            SetInformationJobObject(
                job.as_raw_handle(),
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        } == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let (child_in, parent_in) = pipe()?;
        let (parent_out, child_out) = pipe()?;
        inheritance(parent_in.as_raw_handle(), false)?;
        inheritance(parent_out.as_raw_handle(), false)?;
        let stderr = OpenOptions::new().write(true).open("NUL")?;
        inheritance(stderr.as_raw_handle(), true)?;
        let mut jobs = [job.as_raw_handle()];
        let mut handles = [
            child_in.as_raw_handle(),
            child_out.as_raw_handle(),
            stderr.as_raw_handle(),
        ];
        let mut attributes = Attributes::new(&mut jobs, &mut handles)?;
        let mut startup = STARTUPINFOEXW::default();
        startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
        startup.StartupInfo.hStdInput = handles[0];
        startup.StartupInfo.hStdOutput = handles[1];
        startup.StartupInfo.hStdError = handles[2];
        startup.lpAttributeList = attributes.pointer();
        let mut information = PROCESS_INFORMATION::default();
        // SAFETY: all UTF16 buffers, handle lists and STARTUPINFOEX remain live
        // for this synchronous call. Explicit application avoids executable search.
        if unsafe {
            CreateProcessW(
                application.as_ptr(),
                command.as_mut_ptr(),
                null(),
                null(),
                1,
                CREATE_SUSPENDED | CREATE_NO_WINDOW | EXTENDED_STARTUPINFO_PRESENT,
                null(),
                directory.as_ref().map_or(null(), |d| d.as_ptr()),
                &startup.StartupInfo,
                &mut information,
            )
        } == 0
        {
            return Err(io::Error::last_os_error().into());
        }
        let mut child = Self {
            job: Some(job),
            // SAFETY: successful CreateProcessW guarantees these two newly
            // owned, valid handles. No fallible conversion can lose the child.
            process: Arc::new(unsafe { OwnedHandle::from_raw_handle(information.hProcess) }),
            // SAFETY: the successful call likewise transfers the primary thread.
            primary_thread: Some(unsafe { OwnedHandle::from_raw_handle(information.hThread) }),
            identity: None,
            stdin: Some(File::from(parent_in)),
            stdout: Some(File::from(parent_out)),
        };
        // All failure paths from this point own the job and wait in Drop. The
        // primary thread has never executed, including during identity capture.
        child.identity = match capture(child.process.as_raw_handle(), information.dwProcessId, boot)
        {
            Ok(identity) => Some(identity),
            Err(error) => {
                return Err(SuspendedSpawnFailure {
                    error,
                    child: Some(Box::new(child)),
                })
            }
        };
        Ok(child)
    }
    pub fn identity(&self) -> &ProcessIncarnation {
        self.identity
            .as_ref()
            .expect("successful spawn has a process identity")
    }
    pub fn cancellation_handle(&self) -> ProcessCancellation {
        ProcessCancellation(self.process.clone())
    }
    pub fn take_stdin(&mut self) -> Option<File> {
        self.stdin.take()
    }
    pub fn take_stdout(&mut self) -> Option<File> {
        self.stdout.take()
    }
    pub fn resume(&mut self) -> io::Result<()> {
        let thread = self
            .primary_thread
            .as_ref()
            .ok_or_else(|| invalid("process already resumed"))?;
        // SAFETY: uniquely owned primary thread created suspended by this object.
        let previous = unsafe { ResumeThread(thread.as_raw_handle()) };
        if previous == u32::MAX {
            return Err(io::Error::last_os_error());
        }
        if previous != 1 {
            return Err(io::Error::other("unexpected process suspension state"));
        }
        self.primary_thread.take();
        Ok(())
    }
    pub fn try_wait(&self) -> io::Result<Option<u32>> {
        wait_process(self.process.as_raw_handle(), 0)
    }
    /// Wait for the process AND job descendants; no timeout is stop evidence.
    /// The caller separately joins its stdout reader/cancellation watcher.
    pub fn wait(&mut self) -> io::Result<u32> {
        let code = wait_process(self.process.as_raw_handle(), INFINITE)?
            .ok_or_else(|| io::Error::other("unexpected process wait timeout"))?;
        if let Some(job) = &self.job {
            loop {
                let mut accounting = JOBOBJECT_BASIC_ACCOUNTING_INFORMATION::default();
                // SAFETY: exact output structure/size, handle owned until return.
                if unsafe {
                    QueryInformationJobObject(
                        job.as_raw_handle(),
                        JobObjectBasicAccountingInformation,
                        (&mut accounting as *mut JOBOBJECT_BASIC_ACCOUNTING_INFORMATION).cast(),
                        size_of::<JOBOBJECT_BASIC_ACCOUNTING_INFORMATION>() as u32,
                        null_mut(),
                    )
                } == 0
                {
                    return Err(io::Error::last_os_error());
                }
                if accounting.ActiveProcesses == 0 {
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        Ok(code)
    }
    pub fn terminate_and_wait(&mut self) -> io::Result<u32> {
        if let Some(job) = &self.job {
            // SAFETY: only this owned job, never a caller-selected unrelated PID.
            if unsafe { TerminateJobObject(job.as_raw_handle(), 1) } == 0 {
                return Err(io::Error::last_os_error());
            }
        }
        self.wait()
    }
}
#[derive(Debug)]
pub struct SuspendedSpawnFailure {
    error: io::Error,
    child: Option<Box<OwnedJobChild>>,
}
impl SuspendedSpawnFailure {
    pub fn into_parts(self) -> (io::Error, Option<Box<OwnedJobChild>>) {
        (self.error, self.child)
    }
}
impl From<io::Error> for SuspendedSpawnFailure {
    fn from(error: io::Error) -> Self {
        Self { error, child: None }
    }
}
/// An exact held process HANDLE, never a PID lookup and never a stop receipt.
/// It deliberately does not retain the job handle: dropping the owner must still
/// trigger KILL_ON_JOB_CLOSE even while a cancellation watcher holds this value.
#[derive(Clone, Debug)]
pub struct ProcessCancellation(Arc<OwnedHandle>);
impl ProcessCancellation {
    pub fn request_termination(&self) -> io::Result<()> {
        if wait_process(self.0.as_raw_handle(), 0)?.is_some() {
            return Ok(());
        }
        // SAFETY: held process handle refers only to this owner's original child.
        if unsafe { TerminateProcess(self.0.as_raw_handle(), 1) } == 0
            && wait_process(self.0.as_raw_handle(), 0)?.is_none()
        {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }
}
impl Drop for OwnedJobChild {
    fn drop(&mut self) {
        // Closing the unique handle triggers the kernel policy even if ordinary
        // cleanup cannot run (the abrupt parent-kill case). Drop issues no proof.
        self.job.take();
        // SAFETY: process handle remains owned throughout this final reap.
        unsafe {
            WaitForSingleObject(self.process.as_raw_handle(), INFINITE);
        }
    }
}
fn wait_process(handle: HANDLE, timeout: u32) -> io::Result<Option<u32>> {
    // SAFETY: caller retains a process handle with SYNCHRONIZE access.
    match unsafe { WaitForSingleObject(handle, timeout) } {
        WAIT_OBJECT_0 => {
            let mut code = 0;
            // SAFETY: valid process handle and initialized output word.
            if unsafe { GetExitCodeProcess(handle, &mut code) } == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(Some(code))
        }
        WAIT_TIMEOUT => Ok(None),
        _ => Err(io::Error::last_os_error()),
    }
}
fn creation_time(handle: HANDLE) -> io::Result<u64> {
    let (mut creation, mut exit, mut kernel, mut user) = (
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
        FILETIME::default(),
    );
    // SAFETY: valid process handle and four distinct live FILETIME outputs.
    if unsafe { GetProcessTimes(handle, &mut creation, &mut exit, &mut kernel, &mut user) } == 0 {
        return Err(io::Error::last_os_error());
    }
    let value = u64::from(creation.dwHighDateTime) << 32 | u64::from(creation.dwLowDateTime);
    if value == 0 {
        return Err(io::Error::other("invalid process creation time"));
    }
    Ok(value)
}
fn identity_from_handle(handle: HANDLE, pid: u32, boot: String) -> io::Result<ProcessIncarnation> {
    Ok(ProcessIncarnation {
        platform: NativeProcessPlatform::Windows,
        boot_identity: boot,
        pid,
        start_token: format!("filetime:{:016x}", creation_time(handle)?),
    })
}
/// Native API compatibility probe. Never approximate boot identity with wall
/// clock minus uptime: clock corrections could otherwise fabricate a new boot.
fn boot_identity() -> io::Result<String> {
    #[repr(C)]
    struct BootEnvironment {
        identifier: GUID,
        firmware_type: u32,
        flags: u64,
    }
    type Query = unsafe extern "system" fn(i32, *mut std::ffi::c_void, u32, *mut u32) -> i32;
    let name = wide(OsStr::new("ntdll.dll"))?;
    // SAFETY: borrow an already loaded system DLL; no ownership is transferred.
    let module = unsafe { GetModuleHandleW(name.as_ptr()) };
    if module.is_null() {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: static NUL-terminated export name, borrowed module remains loaded.
    let address = unsafe { GetProcAddress(module, c"NtQuerySystemInformation".as_ptr().cast()) }
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::Unsupported,
                "native boot identity unavailable",
            )
        })?;
    // SAFETY: documented NtQuerySystemInformation signature. Dynamic resolution
    // plus strict class/size/status validation fails closed on incompatible OS.
    let query: Query = unsafe { transmute(address) };
    let mut output = BootEnvironment {
        identifier: GUID::default(),
        firmware_type: 0,
        flags: 0,
    };
    let mut returned = 0;
    // SAFETY: exact 32-byte native class-90 layout, writable for call duration.
    let status = unsafe {
        query(
            90,
            (&mut output as *mut BootEnvironment).cast(),
            size_of::<BootEnvironment>() as u32,
            &mut returned,
        )
    };
    if status != 0
        || returned as usize != size_of::<BootEnvironment>()
        || size_of::<BootEnvironment>() != 32
    {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "native boot identity layout unavailable",
        ));
    }
    let id = output.identifier;
    if id.data1 == 0 && id.data2 == 0 && id.data3 == 0 && id.data4 == [0; 8] {
        return Err(io::Error::other("native boot identity is empty"));
    }
    Ok(format!(
        "nt-boot:{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        id.data1,
        id.data2,
        id.data3,
        id.data4[0],
        id.data4[1],
        id.data4[2],
        id.data4[3],
        id.data4[4],
        id.data4[5],
        id.data4[6],
        id.data4[7]
    ))
}
pub fn capture_current_identity() -> io::Result<ProcessIncarnation> {
    // SAFETY: borrowed pseudo-handle is used only during this thread's call.
    identity_from_handle(
        unsafe { GetCurrentProcess() },
        std::process::id(),
        boot_identity()?,
    )
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessDeathReason {
    BootChanged,
    NotPresent,
    IdentityReplaced,
    Exited,
    TerminatedAndWaited,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeIssue {
    InvalidIdentity,
    BootUnavailable,
    AccessDenied,
    CurrentProcessProtected,
    OsError {
        operation: &'static str,
        code: Option<i32>,
    },
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProcessObservation {
    Alive,
    Dead(ProcessDeathReason),
    Unknown(ProbeIssue),
}
fn unknown(operation: &'static str, error: io::Error) -> ProcessObservation {
    ProcessObservation::Unknown(
        if error.raw_os_error() == Some(ERROR_ACCESS_DENIED as i32) {
            ProbeIssue::AccessDenied
        } else {
            ProbeIssue::OsError {
                operation,
                code: error.raw_os_error(),
            }
        },
    )
}
fn valid_record(record: &ProcessIncarnation) -> bool {
    let Some(guid) = record.boot_identity.strip_prefix("nt-boot:") else {
        return false;
    };
    let Some(start) = record.start_token.strip_prefix("filetime:") else {
        return false;
    };
    record.validate()
        && record.platform == NativeProcessPlatform::Windows
        && guid.len() == 36
        && guid.bytes().enumerate().all(|(n, b)| {
            if [8, 13, 18, 23].contains(&n) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit() && !b.is_ascii_uppercase()
            }
        })
        && start.len() == 16
        && guid.bytes().any(|b| b.is_ascii_hexdigit() && b != b'0')
        && start
            .bytes()
            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
        && u64::from_str_radix(start, 16).is_ok_and(|v| v > 0)
}
fn pid_present(pid: u32) -> io::Result<bool> {
    // SAFETY: process-only snapshot requires no caller buffers or ownership.
    let snapshot = owned(unsafe { CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) })?;
    let mut entry = PROCESSENTRY32W {
        dwSize: size_of::<PROCESSENTRY32W>() as u32,
        ..Default::default()
    };
    // SAFETY: initialized structure size and live owned snapshot handle.
    if unsafe { Process32FirstW(snapshot.as_raw_handle(), &mut entry) } == 0 {
        return Err(io::Error::last_os_error());
    }
    loop {
        if entry.th32ProcessID == pid {
            return Ok(true);
        }
        // SAFETY: same live snapshot and output structure for enumeration.
        if unsafe { Process32NextW(snapshot.as_raw_handle(), &mut entry) } == 0 {
            let error = io::Error::last_os_error();
            return if error.raw_os_error() == Some(ERROR_NO_MORE_FILES as i32) {
                Ok(false)
            } else {
                Err(error)
            };
        }
    }
}
fn inspect(record: &ProcessIncarnation, terminate: bool) -> ProcessObservation {
    if !valid_record(record) {
        return ProcessObservation::Unknown(ProbeIssue::InvalidIdentity);
    }
    let boot = match boot_identity() {
        Ok(value) => value,
        Err(_) => return ProcessObservation::Unknown(ProbeIssue::BootUnavailable),
    };
    if boot != record.boot_identity {
        return ProcessObservation::Dead(ProcessDeathReason::BootChanged);
    }
    let access = PROCESS_QUERY_LIMITED_INFORMATION
        | PROCESS_SYNCHRONIZE
        | if terminate { PROCESS_TERMINATE } else { 0 };
    // SAFETY: no inherited handle; access is minimal and PID is validated nonzero.
    let raw = unsafe { OpenProcess(access, 0, record.pid) };
    if raw.is_null() {
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(ERROR_INVALID_PARAMETER as i32) {
            // INVALID_PARAMETER alone is not disappearance proof. Confirm a
            // complete OS process snapshot; any snapshot error remains unknown.
            return match pid_present(record.pid) {
                Ok(false) => ProcessObservation::Dead(ProcessDeathReason::NotPresent),
                Ok(true) => unknown("open_process", error),
                Err(error) => unknown("process_snapshot", error),
            };
        }
        return unknown("open_process", error);
    }
    let handle = match owned(raw) {
        Ok(handle) => handle,
        Err(error) => return unknown("own_process", error),
    };
    let observed = match identity_from_handle(handle.as_raw_handle(), record.pid, boot) {
        Ok(value) => value,
        Err(error) => return unknown("creation_time", error),
    };
    if observed.start_token != record.start_token {
        return ProcessObservation::Dead(ProcessDeathReason::IdentityReplaced);
    }
    match wait_process(handle.as_raw_handle(), 0) {
        Ok(Some(_)) => return ProcessObservation::Dead(ProcessDeathReason::Exited),
        Err(error) => return unknown("wait_process", error),
        Ok(None) => {}
    }
    if !terminate {
        return ProcessObservation::Alive;
    }
    if record.pid == std::process::id() {
        return ProcessObservation::Unknown(ProbeIssue::CurrentProcessProtected);
    }
    // SAFETY: the SAME open handle was checked against the old creation token;
    // PID reuse after this point cannot redirect termination to another process.
    if unsafe { TerminateProcess(handle.as_raw_handle(), 1) } == 0 {
        let error = io::Error::last_os_error();
        return match wait_process(handle.as_raw_handle(), 0) {
            Ok(Some(_)) => ProcessObservation::Dead(ProcessDeathReason::Exited),
            _ => unknown("terminate_process", error),
        };
    }
    match wait_process(handle.as_raw_handle(), INFINITE) {
        Ok(Some(_)) => ProcessObservation::Dead(ProcessDeathReason::TerminatedAndWaited),
        Ok(None) => unknown(
            "wait_terminated",
            io::Error::other("unexpected wait timeout"),
        ),
        Err(error) => unknown("wait_terminated", error),
    }
}
pub fn observe_incarnation(record: &ProcessIncarnation) -> ProcessObservation {
    inspect(record, false)
}

#[derive(Debug)]
pub enum DomainDeathCheck {
    Proven(Box<NativeProcessDeathProof>),
    NotProven {
        coordinator: ProcessObservation,
        runner: Option<ProcessObservation>,
    },
}
/// Trusted bootstrap caller holds the actual worker OS lock and supplies the
/// exact STORAGE binding. Never accept an arbitrary public JSON process record.
/// A live/unknown coordinator prevents all runner termination attempts.
pub fn verify_execution_domain_dead(
    key: &NativeStageKey,
    processes: &NativeExecutionProcesses,
    terminate_matching_runner: bool,
) -> DomainDeathCheck {
    if !key.validate() || processes.validate().is_err() {
        return DomainDeathCheck::NotProven {
            coordinator: ProcessObservation::Unknown(ProbeIssue::InvalidIdentity),
            runner: None,
        };
    }
    let coordinator = observe_incarnation(&processes.coordinator);
    if !matches!(coordinator, ProcessObservation::Dead(_)) {
        return DomainDeathCheck::NotProven {
            coordinator,
            runner: None,
        };
    }
    let runner = if processes.coordinator == processes.runner {
        coordinator.clone()
    } else {
        inspect(&processes.runner, terminate_matching_runner)
    };
    if matches!(runner, ProcessObservation::Dead(_)) {
        DomainDeathCheck::Proven(Box::new(
            NativeProcessDeathProof::after_verifying_entire_execution_domain_dead(
                key.clone(),
                processes.clone(),
            ),
        ))
    } else {
        DomainDeathCheck::NotProven {
            coordinator,
            runner: Some(runner),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn quoting_preserves_spaces_empty_unicode_quotes_and_trailing_slashes() {
        let text = |value: &str| String::from_utf16(&quote(OsStr::new(value)).unwrap()).unwrap();
        assert_eq!(text(""), "\"\"");
        assert_eq!(text("hello 世界"), "\"hello 世界\"");
        assert_eq!(text("a\"b"), "\"a\\\"b\"");
        assert_eq!(text("a\\"), "\"a\\\\\"");
        assert!(quote(OsStr::new("bad\0arg")).is_err());
    }
    #[test]
    fn current_identity_is_stable_alive_and_errors_never_become_death() {
        let first = capture_current_identity().unwrap();
        assert_eq!(first, capture_current_identity().unwrap());
        assert_eq!(observe_incarnation(&first), ProcessObservation::Alive);
        let mut invalid = first;
        invalid.pid = 0;
        assert_eq!(
            observe_incarnation(&invalid),
            ProcessObservation::Unknown(ProbeIssue::InvalidIdentity)
        );
        assert!(matches!(
            unknown(
                "controlled",
                io::Error::from_raw_os_error(ERROR_ACCESS_DENIED as i32)
            ),
            ProcessObservation::Unknown(ProbeIssue::AccessDenied)
        ));
        assert!(matches!(
            unknown(
                "controlled",
                io::Error::from_raw_os_error(ERROR_INVALID_PARAMETER as i32)
            ),
            ProcessObservation::Unknown(_)
        ));
    }
    #[test]
    fn post_create_identity_error_retains_real_suspended_child_until_verified_cleanup() {
        let failure = OwnedJobChild::spawn_with_identity(
            &SpawnSpec::new(std::env::current_exe().unwrap()),
            |_, _, _| Err(io::Error::from_raw_os_error(ERROR_ACCESS_DENIED as i32)),
        )
        .unwrap_err();
        let (_, child) = failure.into_parts();
        let mut child = child.expect("post-create owner retained");
        assert!(child.identity.is_none());
        assert!(child.try_wait().unwrap().is_none());
        child.terminate_and_wait().unwrap();
        assert!(child.try_wait().unwrap().is_some());
        let (_, child) =
            OwnedJobChild::spawn_suspended_tracked(&SpawnSpec::new(PathBuf::from("relative.exe")))
                .unwrap_err()
                .into_parts();
        assert!(child.is_none());
    }
}
