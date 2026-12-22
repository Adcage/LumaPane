//! UIPI elevation detection, single-instance UAC relaunch handoff, and dual-strategy autostart.

use std::ffi::c_void;
use std::mem::size_of;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

use tracing::{debug, info, warn};
use windows::core::{w, BSTR, HRESULT, PCWSTR, VARIANT};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_CANCELLED, ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND,
    HANDLE, S_FALSE, S_OK, WAIT_OBJECT_0,
};
use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
    COINIT_APARTMENTTHREADED,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_EXPAND_SZ,
    REG_OPTION_NON_VOLATILE, REG_SZ, REG_VALUE_TYPE,
};
use windows::Win32::System::TaskScheduler::{
    ITaskFolder, ITaskService, TaskScheduler, TASK_CREATE_OR_UPDATE, TASK_LOGON_INTERACTIVE_TOKEN,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, WaitForSingleObject, PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::Shell::{ShellExecuteExW, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW};
use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

use crate::error::{Win32Error, Win32Result};

const MODULE_NAME: &str = "win32::privilege";

/// Production HKCU Run registry subkey for non-elevated user logon startup.
pub const RUN_REGISTRY_SUBKEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Production HKCU Run registry value name for LumaPane.
pub const RUN_REGISTRY_VALUE_NAME: &str = "LumaPane";

/// Production Windows Task Scheduler folder path for silent elevated logon startup.
pub const TASK_SCHEDULER_FOLDER: &str = r"\LumaPane";

/// Production Windows Task Scheduler task name for silent elevated logon startup.
pub const TASK_SCHEDULER_NAME: &str = "Autostart";

struct OwnedHandle(HANDLE);

impl OwnedHandle {
    fn raw(&self) -> HANDLE {
        self.0
    }
}

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0 .0.is_null() {
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

struct OwnedRegKey(HKEY);

impl OwnedRegKey {
    fn raw(&self) -> HKEY {
        self.0
    }
}

impl Drop for OwnedRegKey {
    fn drop(&mut self) {
        if !self.0.is_invalid() && !self.0 .0.is_null() {
            unsafe {
                let _ = RegCloseKey(self.0);
            }
        }
    }
}

struct ComApartmentGuard {
    should_uninit: bool,
}

impl ComApartmentGuard {
    fn acquire_sta() -> Self {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        Self {
            should_uninit: hr == S_OK || hr == S_FALSE,
        }
    }
}

impl Drop for ComApartmentGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

fn str_to_wide_null(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn path_to_wide_null(path: &Path) -> Vec<u16> {
    path.as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn is_not_found_hresult(code: HRESULT) -> bool {
    code == ERROR_FILE_NOT_FOUND.to_hresult() || code == ERROR_PATH_NOT_FOUND.to_hresult()
}

fn escape_xml_text(raw: &str) -> String {
    let mut escaped = String::with_capacity(raw.len() + 16);
    for ch in raw.chars() {
        match ch {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&apos;"),
            other => escaped.push(other),
        }
    }
    escaped
}

/// Startup command-line flags used for UAC relaunch single-instance handoff and settings wakeup.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct StartupCliFlags {
    /// Indicates this instance was spawned via UAC elevation handoff from a running instance.
    pub elevated_relaunch: bool,
    /// Optional PID of the retiring non-elevated instance to wait for before acquiring the mutex.
    pub wait_pid: Option<u32>,
    /// Requests opening the Settings UI immediately upon startup.
    pub open_settings: bool,
}

/// Parses LumaPane startup command-line flags (`--elevated-relaunch`, `--wait-pid`, `--open-settings`).
#[must_use]
pub fn parse_startup_cli_flags<I, S>(args: I) -> StartupCliFlags
where
    I: IntoIterator<Item = S>,
    S: AsRef<str>,
{
    let mut flags = StartupCliFlags::default();
    let mut iter = args.into_iter();

    while let Some(arg) = iter.next() {
        let token = arg.as_ref();
        if token == "--elevated-relaunch" {
            flags.elevated_relaunch = true;
        } else if token == "--open-settings" {
            flags.open_settings = true;
        } else if let Some(raw_pid) = token.strip_prefix("--wait-pid=") {
            if let Ok(pid) = raw_pid.trim().parse::<u32>() {
                flags.wait_pid = Some(pid);
            }
        } else if token == "--wait-pid" {
            if let Some(next_val) = iter.next() {
                if let Ok(pid) = next_val.as_ref().trim().parse::<u32>() {
                    flags.wait_pid = Some(pid);
                }
            }
        }
    }

    flags
}

/// Formats command-line parameters passed to `ShellExecuteExW("runas")` during UAC relaunch.
#[must_use]
pub fn build_elevated_relaunch_params(current_pid: u32, open_settings: bool) -> String {
    if open_settings {
        format!("--elevated-relaunch --wait-pid={current_pid} --open-settings")
    } else {
        format!("--elevated-relaunch --wait-pid={current_pid}")
    }
}

/// Checks whether the current process security token holds Administrator elevation.
#[must_use]
pub fn is_current_process_elevated() -> bool {
    let mut token = HANDLE::default();
    if unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) }.is_err() {
        return false;
    }
    let guard = OwnedHandle(token);

    let mut elevation = TOKEN_ELEVATION::default();
    let mut returned_len: u32 = 0;
    let query_res = unsafe {
        GetTokenInformation(
            guard.raw(),
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast::<c_void>()),
            size_of::<TOKEN_ELEVATION>() as u32,
            &mut returned_len,
        )
    };

    query_res.is_ok() && elevation.TokenIsElevated != 0
}

/// Waits up to `timeout_ms` for process `pid` to exit before taking over the single-instance lock.
///
/// Returns `true` immediately if `pid` has already exited (cannot be opened with `SYNCHRONIZE`),
/// or when `WaitForSingleObject` observes process termination within `timeout_ms`.
#[must_use]
pub fn wait_for_process_exit(pid: u32, timeout_ms: u32) -> bool {
    if pid == 0 {
        return true;
    }

    let Ok(handle) = (unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }) else {
        return true;
    };
    let guard = OwnedHandle(handle);
    let status = unsafe { WaitForSingleObject(guard.raw(), timeout_ms) };
    status == WAIT_OBJECT_0
}

/// Launches an elevated copy of `exe_path` via `ShellExecuteExW` (`"runas"`) with single-instance handoff flags.
///
/// Returns [`Win32Error::UacCancelled`] if the user declines the UAC prompt (`ERROR_CANCELLED`).
pub fn request_uac_elevation_relaunch(
    exe_path: &Path,
    current_pid: u32,
    open_settings: bool,
) -> Win32Result<()> {
    let file_wide = path_to_wide_null(exe_path);
    let params = build_elevated_relaunch_params(current_pid, open_settings);
    let params_wide = str_to_wide_null(&params);

    let mut sei = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file_wide.as_ptr()),
        lpParameters: PCWSTR(params_wide.as_ptr()),
        nShow: SW_SHOWNORMAL.0,
        ..Default::default()
    };

    let exec_res = unsafe { ShellExecuteExW(&mut sei) };
    let _proc_guard = OwnedHandle(sei.hProcess);

    if let Err(source) = exec_res {
        if source.code() == ERROR_CANCELLED.to_hresult() {
            info!(
                module = MODULE_NAME,
                action = "request_uac_elevation_relaunch",
                current_pid,
                "User cancelled UAC elevation dialog"
            );
            return Err(Win32Error::UacCancelled);
        }

        warn!(
            module = MODULE_NAME,
            action = "request_uac_elevation_relaunch",
            current_pid,
            error = %source,
            "ShellExecuteExW(runas) failed"
        );
        return Err(Win32Error::WinApi {
            context: "ShellExecuteExW(runas)",
            source,
        });
    }

    info!(
        module = MODULE_NAME,
        action = "request_uac_elevation_relaunch",
        current_pid,
        open_settings,
        "Spawned elevated LumaPane relaunch instance"
    );
    Ok(())
}

/// Formats a quoted executable command string suitable for `HKCU\...\Run` `REG_SZ` values.
#[must_use]
pub fn format_registry_autostart_command(exe_path: &Path) -> String {
    format!("\"{}\"", exe_path.to_string_lossy())
}

/// Writes or updates an `HKCU` `REG_SZ` autostart command value under `subkey`.
pub fn set_hkcu_run_entry(subkey: &str, value_name: &str, exe_path: &Path) -> Win32Result<()> {
    let subkey_wide = str_to_wide_null(subkey);
    let value_wide = str_to_wide_null(value_name);
    let command = format_registry_autostart_command(exe_path);
    let cmd_wide = str_to_wide_null(&command);

    let mut hkey = HKEY::default();
    unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_wide.as_ptr()),
            0,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE | KEY_QUERY_VALUE,
            None,
            &mut hkey,
            None,
        )
    }
    .ok()
    .map_err(|source| Win32Error::WinApi {
        context: "RegCreateKeyExW",
        source,
    })?;
    let guard = OwnedRegKey(hkey);

    let bytes = unsafe {
        std::slice::from_raw_parts(
            cmd_wide.as_ptr().cast::<u8>(),
            cmd_wide.len() * size_of::<u16>(),
        )
    };

    unsafe {
        RegSetValueExW(
            guard.raw(),
            PCWSTR(value_wide.as_ptr()),
            0,
            REG_SZ,
            Some(bytes),
        )
    }
    .ok()
    .map_err(|source| Win32Error::WinApi {
        context: "RegSetValueExW",
        source,
    })?;

    info!(
        module = MODULE_NAME,
        action = "set_hkcu_run_entry",
        value_name,
        "Registered HKCU Run autostart entry"
    );
    Ok(())
}

/// Reads an `HKCU` `REG_SZ` autostart command value under `subkey`, returning `Ok(None)` if absent.
pub fn get_hkcu_run_entry(subkey: &str, value_name: &str) -> Win32Result<Option<String>> {
    let subkey_wide = str_to_wide_null(subkey);
    let value_wide = str_to_wide_null(value_name);

    let mut hkey = HKEY::default();
    let open_status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_wide.as_ptr()),
            0,
            KEY_QUERY_VALUE,
            &mut hkey,
        )
    };
    if open_status == ERROR_FILE_NOT_FOUND || open_status == ERROR_PATH_NOT_FOUND {
        return Ok(None);
    }
    open_status.ok().map_err(|source| Win32Error::WinApi {
        context: "RegOpenKeyExW",
        source,
    })?;
    let guard = OwnedRegKey(hkey);

    let mut reg_type = REG_VALUE_TYPE::default();
    let mut byte_len: u32 = 0;
    let size_status = unsafe {
        RegQueryValueExW(
            guard.raw(),
            PCWSTR(value_wide.as_ptr()),
            None,
            Some(&mut reg_type),
            None,
            Some(&mut byte_len),
        )
    };
    if size_status == ERROR_FILE_NOT_FOUND || size_status == ERROR_PATH_NOT_FOUND {
        return Ok(None);
    }
    size_status.ok().map_err(|source| Win32Error::WinApi {
        context: "RegQueryValueExW(size)",
        source,
    })?;

    if reg_type != REG_SZ && reg_type != REG_EXPAND_SZ {
        return Ok(None);
    }
    if byte_len == 0 {
        return Ok(Some(String::new()));
    }

    let u16_capacity = (byte_len as usize).div_ceil(size_of::<u16>()) + 1;
    let mut wide_buf = vec![0_u16; u16_capacity];
    let mut actual_bytes = (u16_capacity * size_of::<u16>()) as u32;
    let read_status = unsafe {
        RegQueryValueExW(
            guard.raw(),
            PCWSTR(value_wide.as_ptr()),
            None,
            Some(&mut reg_type),
            Some(wide_buf.as_mut_ptr().cast::<u8>()),
            Some(&mut actual_bytes),
        )
    };
    if read_status == ERROR_FILE_NOT_FOUND || read_status == ERROR_PATH_NOT_FOUND {
        return Ok(None);
    }
    read_status.ok().map_err(|source| Win32Error::WinApi {
        context: "RegQueryValueExW(read)",
        source,
    })?;

    let u16_count = (actual_bytes as usize) / size_of::<u16>();
    let slice = &wide_buf[..u16_count.min(wide_buf.len())];
    let trimmed_end = slice
        .iter()
        .rposition(|&ch| ch != 0)
        .map_or(0, |idx| idx + 1);

    Ok(Some(String::from_utf16_lossy(&slice[..trimmed_end])))
}

/// Removes an `HKCU` autostart value under `subkey`, succeeding idempotently if missing.
pub fn remove_hkcu_run_entry(subkey: &str, value_name: &str) -> Win32Result<()> {
    let subkey_wide = str_to_wide_null(subkey);
    let value_wide = str_to_wide_null(value_name);

    let mut hkey = HKEY::default();
    let open_status = unsafe {
        RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_wide.as_ptr()),
            0,
            KEY_SET_VALUE,
            &mut hkey,
        )
    };
    if open_status == ERROR_FILE_NOT_FOUND || open_status == ERROR_PATH_NOT_FOUND {
        return Ok(());
    }
    open_status.ok().map_err(|source| Win32Error::WinApi {
        context: "RegOpenKeyExW",
        source,
    })?;
    let guard = OwnedRegKey(hkey);

    let del_status = unsafe { RegDeleteValueW(guard.raw(), PCWSTR(value_wide.as_ptr())) };
    if del_status == ERROR_FILE_NOT_FOUND || del_status == ERROR_PATH_NOT_FOUND {
        return Ok(());
    }
    del_status.ok().map_err(|source| Win32Error::WinApi {
        context: "RegDeleteValueW",
        source,
    })?;

    info!(
        module = MODULE_NAME,
        action = "remove_hkcu_run_entry",
        value_name,
        "Removed HKCU Run autostart entry"
    );
    Ok(())
}

/// Builds a Windows Task Scheduler Schema v1.2 XML definition for silent `HighestAvailable` logon startup.
#[must_use]
pub fn build_admin_autostart_task_xml(exe_path: &Path) -> String {
    let escaped_cmd = escape_xml_text(&exe_path.to_string_lossy());
    format!(
        concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\n",
            "<Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\n",
            "  <Triggers>\n",
            "    <LogonTrigger>\n",
            "      <Enabled>true</Enabled>\n",
            "    </LogonTrigger>\n",
            "  </Triggers>\n",
            "  <Principals>\n",
            "    <Principal id=\"Author\">\n",
            "      <LogonType>InteractiveToken</LogonType>\n",
            "      <RunLevel>HighestAvailable</RunLevel>\n",
            "    </Principal>\n",
            "  </Principals>\n",
            "  <Settings>\n",
            "    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\n",
            "    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\n",
            "    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\n",
            "    <AllowHardTerminate>true</AllowHardTerminate>\n",
            "    <StartWhenAvailable>true</StartWhenAvailable>\n",
            "    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\n",
            "  </Settings>\n",
            "  <Actions Context=\"Author\">\n",
            "    <Exec>\n",
            "      <Command>{command}</Command>\n",
            "    </Exec>\n",
            "  </Actions>\n",
            "</Task>"
        ),
        command = escaped_cmd
    )
}

fn connect_task_service() -> Win32Result<ITaskService> {
    let service: ITaskService =
        unsafe { CoCreateInstance(&TaskScheduler, None, CLSCTX_INPROC_SERVER) }.map_err(
            |source| Win32Error::WinApi {
                context: "CoCreateInstance(TaskScheduler)",
                source,
            },
        )?;

    let empty = VARIANT::default();
    unsafe { service.Connect(&empty, &empty, &empty, &empty) }.map_err(|source| {
        Win32Error::WinApi {
            context: "ITaskService::Connect",
            source,
        }
    })?;

    Ok(service)
}

fn ensure_task_folder(service: &ITaskService, folder_path: &str) -> Win32Result<ITaskFolder> {
    let folder_bstr = BSTR::from(folder_path);
    if let Ok(existing) = unsafe { service.GetFolder(&folder_bstr) } {
        return Ok(existing);
    }

    let root =
        unsafe { service.GetFolder(&BSTR::from(r"\")) }.map_err(|source| Win32Error::WinApi {
            context: "ITaskService::GetFolder(\\\\)",
            source,
        })?;

    let empty = VARIANT::default();
    match unsafe { root.CreateFolder(&folder_bstr, &empty) } {
        Ok(created) => Ok(created),
        Err(err) if err.code() == ERROR_ALREADY_EXISTS.to_hresult() => {
            unsafe { service.GetFolder(&folder_bstr) }.map_err(|source| Win32Error::WinApi {
                context: "ITaskService::GetFolder",
                source,
            })
        }
        Err(source) => Err(Win32Error::WinApi {
            context: "ITaskFolder::CreateFolder",
            source,
        }),
    }
}

/// Registers or updates an elevated `HighestAvailable` logon scheduled task via COM (`ITaskService`).
pub fn register_admin_autostart_task(
    folder_path: &str,
    task_name: &str,
    exe_path: &Path,
) -> Win32Result<()> {
    let _com_guard = ComApartmentGuard::acquire_sta();
    let service = connect_task_service()?;
    let folder = ensure_task_folder(&service, folder_path)?;
    let xml = build_admin_autostart_task_xml(exe_path);
    let empty = VARIANT::default();

    unsafe {
        folder.RegisterTask(
            &BSTR::from(task_name),
            &BSTR::from(xml.as_str()),
            TASK_CREATE_OR_UPDATE.0,
            &empty,
            &empty,
            TASK_LOGON_INTERACTIVE_TOKEN,
            &empty,
        )
    }
    .map_err(|source| Win32Error::WinApi {
        context: "ITaskFolder::RegisterTask",
        source,
    })?;

    info!(
        module = MODULE_NAME,
        action = "register_admin_autostart_task",
        folder_path,
        task_name,
        "Registered silent administrator logon scheduled task"
    );
    Ok(())
}

/// Deletes an autostart scheduled task via COM (`ITaskService`), succeeding idempotently if missing.
pub fn unregister_admin_autostart_task(folder_path: &str, task_name: &str) -> Win32Result<()> {
    let _com_guard = ComApartmentGuard::acquire_sta();
    let service = connect_task_service()?;

    let folder = match unsafe { service.GetFolder(&BSTR::from(folder_path)) } {
        Ok(folder) => folder,
        Err(err) if is_not_found_hresult(err.code()) => return Ok(()),
        Err(source) => {
            return Err(Win32Error::WinApi {
                context: "ITaskService::GetFolder",
                source,
            });
        }
    };

    if let Err(err) = unsafe { folder.DeleteTask(&BSTR::from(task_name), 0) } {
        if !is_not_found_hresult(err.code()) {
            return Err(Win32Error::WinApi {
                context: "ITaskFolder::DeleteTask",
                source: err,
            });
        }
    }

    info!(
        module = MODULE_NAME,
        action = "unregister_admin_autostart_task",
        folder_path,
        task_name,
        "Removed administrator logon scheduled task"
    );
    Ok(())
}

/// Configurable registry and scheduled-task destinations for dual-strategy autostart synchronization.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutostartConfigTarget<'a> {
    pub registry_subkey: &'a str,
    pub registry_value_name: &'a str,
    pub task_folder: &'a str,
    pub task_name: &'a str,
}

impl Default for AutostartConfigTarget<'static> {
    fn default() -> Self {
        Self {
            registry_subkey: RUN_REGISTRY_SUBKEY,
            registry_value_name: RUN_REGISTRY_VALUE_NAME,
            task_folder: TASK_SCHEDULER_FOLDER,
            task_name: TASK_SCHEDULER_NAME,
        }
    }
}

/// Applies the dual-strategy autostart matrix against `target`.
pub fn apply_autostart_policy(
    target: AutostartConfigTarget<'_>,
    launch_at_startup: bool,
    run_as_admin: bool,
    is_elevated: bool,
    exe_path: &Path,
) -> Win32Result<()> {
    if !launch_at_startup {
        remove_hkcu_run_entry(target.registry_subkey, target.registry_value_name)?;
        if let Err(err) = unregister_admin_autostart_task(target.task_folder, target.task_name) {
            debug!(
                module = MODULE_NAME,
                action = "apply_autostart_policy_cleanup_task",
                error = %err,
                "Best-effort scheduled task cleanup skipped (likely unprivileged)"
            );
        }
        return Ok(());
    }

    if !run_as_admin {
        set_hkcu_run_entry(target.registry_subkey, target.registry_value_name, exe_path)?;
        if let Err(err) = unregister_admin_autostart_task(target.task_folder, target.task_name) {
            debug!(
                module = MODULE_NAME,
                action = "apply_autostart_policy_cleanup_task",
                error = %err,
                "Best-effort scheduled task cleanup skipped while switching to standard autostart"
            );
        }
        return Ok(());
    }

    if !is_elevated {
        return Err(Win32Error::AccessDenied {
            action: "配置管理员静默开机自启",
            detail: "请先开启管理员权限后再启用管理员开机自启".into(),
        });
    }

    remove_hkcu_run_entry(target.registry_subkey, target.registry_value_name)?;
    register_admin_autostart_task(target.task_folder, target.task_name, exe_path)
}

/// Synchronizes Windows autostart state using the dual-strategy Registry / Task Scheduler matrix.
pub fn sync_system_autostart(
    launch_at_startup: bool,
    run_as_admin: bool,
    is_elevated: bool,
    exe_path: &Path,
) -> Win32Result<()> {
    apply_autostart_policy(
        AutostartConfigTarget::default(),
        launch_at_startup,
        run_as_admin,
        is_elevated,
        exe_path,
    )
}
