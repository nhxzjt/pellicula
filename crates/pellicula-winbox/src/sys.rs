//! Every call into Windows. This is the only module that may use `unsafe`;
//! each block says why it is sound.
#![allow(unsafe_code)]

use std::ffi::c_void;
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::io::{AsRawHandle, RawHandle};
use std::path::Path;
use std::ptr::{null, null_mut};
use std::sync::OnceLock;

use windows_sys::Win32::Foundation::{
    CloseHandle, FALSE, HANDLE, HANDLE_FLAG_INHERIT, HLOCAL, LocalFree, SetHandleInformation, TRUE,
    WAIT_OBJECT_0,
};
use windows_sys::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSidToSidW};
use windows_sys::Win32::Security::Isolation::{
    CreateAppContainerProfile, DeleteAppContainerProfile, DeriveAppContainerSidFromAppContainerName,
};
use windows_sys::Win32::Security::{FreeSid, PSID, SECURITY_CAPABILITIES, SID_AND_ATTRIBUTES};
use windows_sys::Win32::System::Console::{CTRL_BREAK_EVENT, CTRL_C_EVENT, SetConsoleCtrlHandler};
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_ACTIVE_PROCESS,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JobObjectExtendedLimitInformation, SetInformationJobObject,
};
use windows_sys::Win32::System::Threading::{
    CREATE_SUSPENDED, CreateProcessW, DETACHED_PROCESS, DeleteProcThreadAttributeList,
    EXTENDED_STARTUPINFO_PRESENT, GetExitCodeProcess, INFINITE, InitializeProcThreadAttributeList,
    PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY, PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
    PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES, PROCESS_INFORMATION, ResumeThread,
    STARTF_USESTDHANDLES, STARTUPINFOEXW, TerminateProcess, UpdateProcThreadAttribute,
    WaitForSingleObject,
};
use windows_sys::core::BOOL;

/// `PROCESS_CREATION_CHILD_PROCESS_RESTRICTED`: the program may not start
/// another process.
const NO_CHILD_PROCESSES: u32 = 1;
/// `SE_GROUP_ENABLED`: the capability is switched on.
const SE_GROUP_ENABLED: u32 = 4;
/// The capability that lets a container use the network.
const INTERNET_CLIENT: &str = "S-1-15-3-1";
/// What a launch may do beyond reading and writing its files.
pub(crate) struct Limits {
    /// Give the container the `internetClient` capability.
    pub(crate) network: bool,
    /// Most processes alive at once, at least one.
    pub(crate) processes: u32,
}

/// `HRESULT_FROM_WIN32(ERROR_ALREADY_EXISTS)`.
const ALREADY_EXISTS: i32 = i32::from_ne_bytes(0x8007_00B7_u32.to_ne_bytes());

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// A handle that is closed on drop.
struct Owned(HANDLE);

impl Owned {
    fn new(handle: HANDLE) -> io::Result<Self> {
        if handle.is_null() { Err(io::Error::last_os_error()) } else { Ok(Self(handle)) }
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: the handle was returned by Windows, is owned by this value
        // alone and is closed only here.
        unsafe { CloseHandle(self.0) };
    }
}

/// An AppContainer profile and its identity.
pub(crate) struct Profile {
    name: Vec<u16>,
    sid: PSID,
    text: String,
    owned: bool,
}

// SAFETY: the identity is plain read-only memory owned by this value.
unsafe impl Send for Profile {}

impl Profile {
    pub(crate) fn create(name: &str) -> io::Result<Self> {
        let name = wide(name);
        let mut sid: PSID = null_mut();
        // SAFETY: `name` is a NUL-terminated UTF-16 string that outlives the
        // call; the capability list is empty (null, 0) so the container gets
        // no capability, hence no network; `sid` receives an identity that
        // `Drop` frees.
        let made = unsafe {
            CreateAppContainerProfile(
                name.as_ptr(),
                name.as_ptr(),
                name.as_ptr(),
                null(),
                0,
                &raw mut sid,
            )
        };
        if made == ALREADY_EXISTS {
            sid = derive(&name)?;
        } else if made < 0 {
            return Err(io::Error::from_raw_os_error(made));
        }
        Self::from_sid(name, sid, true)
    }

    fn from_sid(name: Vec<u16>, sid: PSID, owned: bool) -> io::Result<Self> {
        let text = match sid_text(sid) {
            Ok(text) => text,
            Err(error) => {
                // SAFETY: `sid` came from the calls above and is not used again.
                unsafe { FreeSid(sid) };
                return Err(error);
            }
        };
        Ok(Self { name, sid, text, owned })
    }

    pub(crate) fn existing(name: &str, owned: bool) -> io::Result<Self> {
        let name = wide(name);
        let sid = derive(&name)?;
        Self::from_sid(name, sid, owned)
    }

    pub(crate) fn sid_text(&self) -> &str {
        &self.text
    }
}

impl Drop for Profile {
    fn drop(&mut self) {
        // SAFETY: `name` is NUL-terminated; `sid` was returned by Windows and
        // is freed once, after the profile that names it is deleted.
        unsafe {
            if self.owned {
                DeleteAppContainerProfile(self.name.as_ptr());
            }
            FreeSid(self.sid);
        }
    }
}

fn derive(name: &[u16]) -> io::Result<PSID> {
    let mut sid: PSID = null_mut();
    // SAFETY: as above, for an existing profile.
    let derived = unsafe { DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &raw mut sid) };
    if derived < 0 { Err(io::Error::from_raw_os_error(derived)) } else { Ok(sid) }
}

#[allow(missing_docs, clippy::undocumented_unsafe_blocks)]
pub fn keep_streams_from_children() {
    let streams =
        [io::stdin().as_raw_handle(), io::stdout().as_raw_handle(), io::stderr().as_raw_handle()];
    for stream in streams {
        unsafe { SetHandleInformation(stream, HANDLE_FLAG_INHERIT, 0) };
    }
}

static ON_STOP: OnceLock<fn(bool)> = OnceLock::new();

#[allow(clippy::undocumented_unsafe_blocks)]
unsafe extern "system" fn console_event(event: u32) -> BOOL {
    if let Some(stop) = ON_STOP.get() {
        stop(!matches!(event, CTRL_C_EVENT | CTRL_BREAK_EVENT));
    }
    TRUE
}

#[allow(missing_docs, clippy::undocumented_unsafe_blocks)]
pub fn when_the_console_stops_us(stop: fn(bool)) {
    if ON_STOP.set(stop).is_ok() {
        unsafe { SetConsoleCtrlHandler(Some(console_event), TRUE) };
    }
}

fn sid_text(sid: PSID) -> io::Result<String> {
    let mut text: *mut u16 = null_mut();
    // SAFETY: `sid` is a valid identity; `text` receives a string that is
    // freed below with `LocalFree`, as the function requires.
    if unsafe { ConvertSidToStringSidW(sid, &raw mut text) } == FALSE {
        return Err(io::Error::last_os_error());
    }
    let mut len = 0usize;
    // SAFETY: Windows returned a NUL-terminated string, so reading up to
    // the terminator stays inside it.
    while unsafe { *text.add(len) } != 0 {
        len += 1;
    }
    // SAFETY: `len` characters were just seen to be readable.
    let slice = unsafe { std::slice::from_raw_parts(text, len) };
    let result = String::from_utf16(slice).map_err(io::Error::other);
    // SAFETY: `text` was allocated by `ConvertSidToStringSidW` and is not
    // used after this.
    unsafe { LocalFree(text.cast::<c_void>() as HLOCAL) };
    result
}

/// A capability identity from its text form, freed on drop.
struct CapabilitySid(PSID);

impl CapabilitySid {
    fn parse(text: &str) -> io::Result<Self> {
        let wide = wide(text);
        let mut sid: PSID = null_mut();
        // SAFETY: `wide` is NUL-terminated and outlives the call; on success
        // `sid` is memory that `Drop` releases with `LocalFree`.
        if unsafe { ConvertStringSidToSidW(wide.as_ptr(), &raw mut sid) } == FALSE {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(sid))
    }
}

impl Drop for CapabilitySid {
    fn drop(&mut self) {
        // SAFETY: allocated by `ConvertStringSidToSidW`, freed once, here.
        unsafe { LocalFree(self.0 as HLOCAL) };
    }
}

/// Start `program` as the container in a job that allows `limits.processes`
/// processes and kills them when the job ends, wait for it and return its
/// exit code.
pub(crate) fn launch(
    profile: &Profile,
    program: &Path,
    command_line: &[u16],
    folder: &Path,
    std_handles: [RawHandle; 3],
    limits: &Limits,
) -> io::Result<u32> {
    let job = new_job(limits.processes)?;
    let inherit = inheritable(&std_handles)?;

    let mut bytes = 0usize;
    // SAFETY: asking for the needed size with a null list is the documented
    // first call; it is expected to fail with ERROR_INSUFFICIENT_BUFFER.
    unsafe { InitializeProcThreadAttributeList(null_mut(), 3, 0, &raw mut bytes) };
    if bytes == 0 {
        return Err(io::Error::last_os_error());
    }
    // Aligned for a pointer, as the list requires.
    let mut storage = vec![0u64; bytes.div_ceil(8)];
    let list = storage.as_mut_ptr().cast::<c_void>();
    // SAFETY: `list` points at `bytes` writable, pointer-aligned bytes.
    if unsafe { InitializeProcThreadAttributeList(list, 3, 0, &raw mut bytes) } == FALSE {
        return Err(io::Error::last_os_error());
    }
    let attributes = Attributes(list);

    let internet = if limits.network { Some(CapabilitySid::parse(INTERNET_CLIENT)?) } else { None };
    let mut granted = [SID_AND_ATTRIBUTES {
        Sid: internet.as_ref().map_or(null_mut(), |sid| sid.0),
        Attributes: SE_GROUP_ENABLED,
    }];
    let mut capabilities = SECURITY_CAPABILITIES {
        AppContainerSid: profile.sid,
        Capabilities: if internet.is_some() { granted.as_mut_ptr() } else { null_mut() },
        CapabilityCount: u32::from(internet.is_some()),
        Reserved: 0,
    };
    let mut policy = if limits.processes > 1 { 0 } else { NO_CHILD_PROCESSES };
    let attribute = |id: u32, value: *const c_void, len: usize| -> io::Result<()> {
        // SAFETY: `list` was initialised above for three attributes; `value`
        // points at `len` bytes that stay alive until the process is
        // created, because every value is a local of this function.
        let done = unsafe {
            UpdateProcThreadAttribute(list, 0, id as usize, value, len, null_mut(), null())
        };
        if done == FALSE { Err(io::Error::last_os_error()) } else { Ok(()) }
    };
    attribute(
        PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES,
        std::ptr::from_mut(&mut capabilities).cast::<c_void>(),
        std::mem::size_of::<SECURITY_CAPABILITIES>(),
    )?;
    attribute(
        PROC_THREAD_ATTRIBUTE_CHILD_PROCESS_POLICY,
        std::ptr::from_mut(&mut policy).cast::<c_void>(),
        std::mem::size_of::<u32>(),
    )?;
    attribute(
        PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
        inherit.as_ptr().cast::<c_void>(),
        std::mem::size_of_val(inherit.as_slice()),
    )?;

    // SAFETY: an all-zero start-up record is valid; the fields that matter
    // are set next.
    let mut startup: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
    startup.StartupInfo.cb =
        u32::try_from(std::mem::size_of::<STARTUPINFOEXW>()).map_err(io::Error::other)?;
    startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup.StartupInfo.hStdInput = std_handles[0];
    startup.StartupInfo.hStdOutput = std_handles[1];
    startup.StartupInfo.hStdError = std_handles[2];
    startup.lpAttributeList = list;

    let application: Vec<u16> =
        program.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    // Start in the program's own folder: one the container can open. In a
    // folder it cannot open, a program fails to start at all.
    let folder: Vec<u16> = folder.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut line = command_line.to_vec();
    // SAFETY: an all-zero record is valid and is filled in by the call.
    let mut created: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };
    // No console: a console program would need the console host as a second
    // process, which the job forbids, and a container cannot attach to a
    // console of the caller. Standard streams come through the handles.
    // SAFETY: both strings are NUL-terminated and `line` is writable, as
    // required; `startup` and its attribute list are live; the program starts
    // suspended, so it runs only once it is in the job and confined.
    let started = unsafe {
        CreateProcessW(
            application.as_ptr(),
            line.as_mut_ptr(),
            null(),
            null(),
            TRUE,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_SUSPENDED | DETACHED_PROCESS,
            null(),
            folder.as_ptr(),
            std::ptr::from_ref(&startup.StartupInfo),
            &raw mut created,
        )
    };
    drop(attributes);
    if started == FALSE {
        return Err(io::Error::last_os_error());
    }
    let process = Owned(created.hProcess);
    let thread = Owned(created.hThread);

    // SAFETY: both handles are live and owned here.
    if unsafe { AssignProcessToJobObject(job.0, process.0) } == FALSE {
        let error = io::Error::last_os_error();
        // SAFETY: the process handle is live; it never ran.
        unsafe { TerminateProcess(process.0, 1) };
        return Err(error);
    }
    // SAFETY: the thread handle is live and the thread is suspended.
    if unsafe { ResumeThread(thread.0) } == u32::MAX {
        let error = io::Error::last_os_error();
        // SAFETY: the process handle is live.
        unsafe { TerminateProcess(process.0, 1) };
        return Err(error);
    }
    drop(thread);
    // SAFETY: the process handle is live.
    if unsafe { WaitForSingleObject(process.0, INFINITE) } != WAIT_OBJECT_0 {
        return Err(io::Error::last_os_error());
    }
    let mut code = 0u32;
    // SAFETY: the process has ended; `code` is a live u32.
    if unsafe { GetExitCodeProcess(process.0, &raw mut code) } == FALSE {
        return Err(io::Error::last_os_error());
    }
    Ok(code)
}

/// An initialised attribute list that is deleted on drop.
struct Attributes(*mut c_void);

impl Drop for Attributes {
    fn drop(&mut self) {
        // SAFETY: the list was initialised and is deleted once; the storage
        // behind it outlives this value because it is declared earlier.
        unsafe { DeleteProcThreadAttributeList(self.0) };
    }
}

/// A job that allows `processes` processes and kills what is in it when it ends.
fn new_job(processes: u32) -> io::Result<Owned> {
    // SAFETY: no security attributes or name: a private job object.
    let job = Owned::new(unsafe { CreateJobObjectW(null(), null()) })?;
    // SAFETY: an all-zero value is a valid, empty limit record.
    let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
    limits.BasicLimitInformation.LimitFlags =
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_ACTIVE_PROCESS;
    limits.BasicLimitInformation.ActiveProcessLimit = processes;
    let size = u32::try_from(std::mem::size_of_val(&limits)).map_err(io::Error::other)?;
    // SAFETY: `limits` is a live record of exactly the size given, of the
    // kind named by the information class.
    let set = unsafe {
        SetInformationJobObject(
            job.0,
            JobObjectExtendedLimitInformation,
            std::ptr::from_ref(&limits).cast::<c_void>(),
            size,
        )
    };
    if set == FALSE {
        return Err(io::Error::last_os_error());
    }
    Ok(job)
}

/// Mark the handles inheritable and list each once.
fn inheritable(std_handles: &[RawHandle; 3]) -> io::Result<Vec<HANDLE>> {
    let mut inherit: Vec<HANDLE> = Vec::new();
    for &raw in std_handles {
        let handle: HANDLE = raw;
        // SAFETY: the handle belongs to this process (standard streams or
        // files the caller borrowed); only its inheritable flag changes.
        if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) }
            == FALSE
        {
            return Err(io::Error::last_os_error());
        }
        if !inherit.contains(&handle) {
            inherit.push(handle);
        }
    }
    Ok(inherit)
}
