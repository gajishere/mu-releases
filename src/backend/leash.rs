//! Agents end with mu, even when mu is killed. Only the agent itself is held: what it started for the
//! user (a dev server, an app) lives on.

#[cfg(windows)]
pub fn hold(pid: u32) {
    use std::sync::OnceLock;
    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::JobObjects::*;

    // A test's own child processes stay out of it, and so does this process.
    if pid == std::process::id() {
        return;
    }
    static JOB: OnceLock<Option<isize>> = OnceLock::new();
    // Never closed by mu: Windows does that when mu is gone, and then ends what is inside.
    let job = JOB.get_or_init(|| {
        let mut info = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK;
        // SAFETY: `info` is the struct this information class wants and outlives the call.
        unsafe {
            let job = CreateJobObjectW(None, None).ok()?;
            SetInformationJobObject(job, JobObjectExtendedLimitInformation, &info as *const _ as *const _, size_of_val(&info) as u32).ok()?;
            Some(job.0 as isize)
        }
    });
    let Some(job) = *job else { return };
    assign(HANDLE(job as *mut _), pid);
    // An npm command is a shell that starts node, which may start the agent: hold those as well.
    let _ = std::thread::Builder::new().name("mu-leash".into()).spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        for p in agent_children(pid) {
            assign(HANDLE(job as *mut _), p);
        }
    });
}

#[cfg(windows)]
fn assign(job: windows::Win32::Foundation::HANDLE, pid: u32) {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::JobObjects::AssignProcessToJobObject;
    use windows::Win32::System::Threading::{OpenProcess, PROCESS_SET_QUOTA, PROCESS_TERMINATE};
    // SAFETY: the handle is closed right after its use.
    unsafe {
        if let Ok(h) = OpenProcess(PROCESS_SET_QUOTA | PROCESS_TERMINATE, false, pid) {
            let _ = AssignProcessToJobObject(job, h);
            let _ = CloseHandle(h);
        }
    }
}

/// The chain of agent programs below `root`, read while the agent is only starting up.
#[cfg(windows)]
fn agent_children(root: u32) -> Vec<u32> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    const AGENTS: [&str; 6] = ["node.exe", "codex.exe", "claude.exe", "agy.exe", "grok.exe", "pi.exe"];
    let mut all: Vec<(u32, u32, String)> = vec![];
    // SAFETY: a snapshot handle that is closed below; `e` has its size set as required.
    unsafe {
        let Ok(snap) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else { return vec![] };
        let mut e = PROCESSENTRY32W { dwSize: size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snap, &mut e).is_ok();
        while more {
            let len = e.szExeFile.iter().position(|c| *c == 0).unwrap_or(e.szExeFile.len());
            all.push((e.th32ProcessID, e.th32ParentProcessID, String::from_utf16_lossy(&e.szExeFile[..len]).to_ascii_lowercase()));
            more = Process32NextW(snap, &mut e).is_ok();
        }
        let _ = CloseHandle(snap);
    }
    let mut found = vec![];
    let mut at = vec![root];
    while let Some(p) = at.pop() {
        for (id, parent, name) in &all {
            if *parent == p && AGENTS.contains(&name.as_str()) && !found.contains(id) {
                found.push(*id);
                at.push(*id);
            }
        }
    }
    found
}

#[cfg(not(windows))]
pub fn hold(_: u32) {}
