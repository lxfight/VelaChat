//! Windows platform integration:
//! - DWM frameless border/caption theme sync
//! - `uxtheme.dll` native Win32 tray menu dark/light theme sync
//! - Zero-dependency single-instance mutex + wakeup event
//! - Current-user auto-launch registry sync (`HKCU\...\Run`)
//! - Portable AppUserModelID registration for clickable WinRT Toast notifications

#[derive(Clone, Copy)]
pub enum WinMenuThemeMode {
    AllowDark = 1,
    ForceDark = 2,
    ForceLight = 3,
}

#[cfg(target_os = "windows")]
pub const VELA_AUMID: &str = "io.velachat.desktop";

#[cfg(target_os = "windows")]
mod imp {
    use std::ffi::c_void;

    use super::{VELA_AUMID, WinMenuThemeMode};

    const ERROR_ALREADY_EXISTS: u32 = 183;
    const ERROR_FILE_NOT_FOUND: i32 = 2;
    const INFINITE: u32 = 0xFFFF_FFFF;
    const EVENT_MODIFY_STATE: u32 = 0x0002;
    const LOAD_LIBRARY_SEARCH_SYSTEM32: u32 = 0x0000_0800;

    const HKEY_CURRENT_USER: *mut c_void = 0x8000_0001usize as *mut c_void;
    const KEY_SET_VALUE: u32 = 0x0002;
    const REG_SZ: u32 = 1;

    const SINGLE_INSTANCE_MUTEX: &str = "Local\\VelaChatSingleInstanceMutex";
    const SINGLE_INSTANCE_WAKEUP: &str = "Local\\VelaChatSingleInstanceWakeup";

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: *mut c_void,
            dw_attribute: u32,
            pv_attribute: *const c_void,
            cb_attribute: u32,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn LoadLibraryExW(
            lp_lib_file_name: *const u16,
            h_file: *mut c_void,
            dw_flags: u32,
        ) -> *mut c_void;
        fn GetProcAddress(h_module: *mut c_void, lp_proc_name: *const u8) -> *const c_void;
        fn FreeLibrary(h_lib_module: *mut c_void) -> i32;
        fn CreateMutexW(
            lp_mutex_attributes: *mut c_void,
            b_initial_owner: i32,
            lp_name: *const u16,
        ) -> *mut c_void;
        fn CreateEventW(
            lp_event_attributes: *mut c_void,
            b_manual_reset: i32,
            b_initial_state: i32,
            lp_name: *const u16,
        ) -> *mut c_void;
        fn OpenEventW(
            dw_desired_access: u32,
            b_inherit_handle: i32,
            lp_name: *const u16,
        ) -> *mut c_void;
        fn SetEvent(h_event: *mut c_void) -> i32;
        fn WaitForSingleObject(h_handle: *mut c_void, dw_milliseconds: u32) -> u32;
        fn GetLastError() -> u32;
        fn CloseHandle(h_object: *mut c_void) -> i32;
    }

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegCreateKeyExW(
            h_key: *mut c_void,
            lp_sub_key: *const u16,
            reserved: u32,
            lp_class: *const u16,
            dw_options: u32,
            sam_desired: u32,
            lp_security_attributes: *mut c_void,
            phk_result: *mut *mut c_void,
            lpdw_disposition: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            h_key: *mut c_void,
            lp_value_name: *const u16,
            reserved: u32,
            dw_type: u32,
            lp_data: *const u8,
            cb_data: u32,
        ) -> i32;
        fn RegDeleteValueW(h_key: *mut c_void, lp_value_name: *const u16) -> i32;
        fn RegCloseKey(h_key: *mut c_void) -> i32;
    }

    fn to_wide_null(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    pub struct SingleInstanceGuard {
        mutex_handle: usize,
        wakeup_handle: usize,
    }

    impl SingleInstanceGuard {
        /// Acquires the single-instance lock. If another instance is already running,
        /// signals its wakeup event so it restores & focuses its main window, then returns `None`.
        pub fn acquire_or_wakeup() -> Option<Self> {
            let mutex_name = to_wide_null(SINGLE_INSTANCE_MUTEX);
            let wakeup_name = to_wide_null(SINGLE_INSTANCE_WAKEUP);

            unsafe {
                let h_mutex = CreateMutexW(std::ptr::null_mut(), 0, mutex_name.as_ptr());
                if h_mutex.is_null() {
                    // Fail-open if OS refuses mutex creation
                    return Some(Self {
                        mutex_handle: 0,
                        wakeup_handle: 0,
                    });
                }

                if GetLastError() == ERROR_ALREADY_EXISTS {
                    let h_ev = OpenEventW(EVENT_MODIFY_STATE, 0, wakeup_name.as_ptr());
                    if !h_ev.is_null() {
                        let _ = SetEvent(h_ev);
                        let _ = CloseHandle(h_ev);
                    }
                    let _ = CloseHandle(h_mutex);
                    return None;
                }

                let h_wakeup = CreateEventW(std::ptr::null_mut(), 0, 0, wakeup_name.as_ptr());
                Some(Self {
                    mutex_handle: h_mutex as usize,
                    wakeup_handle: h_wakeup as usize,
                })
            }
        }

        pub fn spawn_wakeup_listener<F>(&self, on_wakeup: F)
        where
            F: Fn() + Send + 'static,
        {
            let h_wakeup = self.wakeup_handle;
            if h_wakeup == 0 {
                return;
            }
            let _ = std::thread::Builder::new()
                .name("vela-single-instance".into())
                .spawn(move || loop {
                    let res = unsafe { WaitForSingleObject(h_wakeup as *mut c_void, INFINITE) };
                    if res != 0 {
                        break;
                    }
                    on_wakeup();
                });
        }
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            unsafe {
                if self.wakeup_handle != 0 {
                    let _ = CloseHandle(self.wakeup_handle as *mut c_void);
                }
                if self.mutex_handle != 0 {
                    let _ = CloseHandle(self.mutex_handle as *mut c_void);
                }
            }
        }
    }

    pub fn apply_windows_chrome_colors(window: &tauri::WebviewWindow, dark: bool) {
        const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
        const DWMWA_BORDER_COLOR: u32 = 34;
        const DWMWA_CAPTION_COLOR: u32 = 35;
        const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;

        // Exact BGR COLORREF matching CSS `--v-titlebar`:
        // Light `#ebecef` -> 0x00efeceb, Dark `#17212b` -> 0x002b2117
        let caption_color: u32 = if dark { 0x002b_2117 } else { 0x00ef_eceb };
        let border_color: u32 = DWMWA_COLOR_NONE;
        let dark_flag: i32 = if dark { 1 } else { 0 };

        if let Ok(hwnd) = window.hwnd() {
            let raw_hwnd = hwnd.0;
            unsafe {
                let _ = DwmSetWindowAttribute(
                    raw_hwnd,
                    DWMWA_USE_IMMERSIVE_DARK_MODE,
                    &dark_flag as *const i32 as *const c_void,
                    std::mem::size_of::<i32>() as u32,
                );
                let _ = DwmSetWindowAttribute(
                    raw_hwnd,
                    DWMWA_BORDER_COLOR,
                    &border_color as *const u32 as *const c_void,
                    std::mem::size_of::<u32>() as u32,
                );
                let _ = DwmSetWindowAttribute(
                    raw_hwnd,
                    DWMWA_CAPTION_COLOR,
                    &caption_color as *const u32 as *const c_void,
                    std::mem::size_of::<u32>() as u32,
                );
            }
        }
    }

    pub fn apply_windows_menu_theme(mode: WinMenuThemeMode) {
        let dll_name = to_wide_null("uxtheme.dll");
        unsafe {
            let h_mod = LoadLibraryExW(
                dll_name.as_ptr(),
                std::ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            );
            if h_mod.is_null() {
                return;
            }

            // Undocumented uxtheme.dll ordinals used on Win10/11 for dark Win32 popup menus:
            // 135 = SetPreferredAppMode, 104 = RefreshImmersiveColorPolicyState, 136 = FlushMenuThemes
            let set_mode_ptr = GetProcAddress(h_mod, 135usize as *const u8);
            if !set_mode_ptr.is_null() {
                let set_preferred_app_mode: unsafe extern "system" fn(i32) -> i32 =
                    std::mem::transmute(set_mode_ptr);
                let _ = set_preferred_app_mode(mode as i32);
            }

            let refresh_ptr = GetProcAddress(h_mod, 104usize as *const u8);
            if !refresh_ptr.is_null() {
                let refresh_policy: unsafe extern "system" fn() = std::mem::transmute(refresh_ptr);
                refresh_policy();
            }

            let flush_ptr = GetProcAddress(h_mod, 136usize as *const u8);
            if !flush_ptr.is_null() {
                let flush_menus: unsafe extern "system" fn() = std::mem::transmute(flush_ptr);
                flush_menus();
            }

            let _ = FreeLibrary(h_mod);
        }
    }

    /// Synchronizes current-user Windows auto-launch entry (`HKCU\...\Run\VelaChat`).
    pub fn sync_auto_launch(enabled: bool, start_minimized: bool) -> Result<(), String> {
        let subkey = to_wide_null("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
        let val_name = to_wide_null("VelaChat");
        let mut h_key: *mut c_void = std::ptr::null_mut();

        unsafe {
            let status = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE,
                std::ptr::null_mut(),
                &mut h_key,
                std::ptr::null_mut(),
            );
            if status != 0 {
                return Err(format!("打开开机启动注册表失败 (code {status})"));
            }

            let result = if enabled {
                let exe = std::env::current_exe()
                    .map_err(|e| format!("无法获取当前程序路径: {e}"))?;
                let exe_str = exe.to_string_lossy();
                let cmd = if start_minimized {
                    format!("\"{exe_str}\" --minimized")
                } else {
                    format!("\"{exe_str}\"")
                };
                let wide_cmd = to_wide_null(&cmd);
                let byte_len = (wide_cmd.len() * std::mem::size_of::<u16>()) as u32;
                let rc = RegSetValueExW(
                    h_key,
                    val_name.as_ptr(),
                    0,
                    REG_SZ,
                    wide_cmd.as_ptr() as *const u8,
                    byte_len,
                );
                if rc == 0 {
                    Ok(())
                } else {
                    Err(format!("写入开机启动项失败 (code {rc})"))
                }
            } else {
                let rc = RegDeleteValueW(h_key, val_name.as_ptr());
                if rc == 0 || rc == ERROR_FILE_NOT_FOUND {
                    Ok(())
                } else {
                    Err(format!("移除开机启动项失败 (code {rc})"))
                }
            };

            let _ = RegCloseKey(h_key);
            result
        }
    }

    /// Registers `HKCU\Software\Classes\AppUserModelId\io.velachat.desktop` so portable builds
    /// display "VelaChat" on Windows 10/11 Toast notifications and reliably route click callbacks.
    pub fn ensure_aumid_registered() {
        let subkey = to_wide_null(&format!("Software\\Classes\\AppUserModelId\\{VELA_AUMID}"));
        let val_name = to_wide_null("DisplayName");
        let display = to_wide_null("VelaChat");
        let mut h_key: *mut c_void = std::ptr::null_mut();

        unsafe {
            let status = RegCreateKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                std::ptr::null(),
                0,
                KEY_SET_VALUE,
                std::ptr::null_mut(),
                &mut h_key,
                std::ptr::null_mut(),
            );
            if status == 0 && !h_key.is_null() {
                let byte_len = (display.len() * std::mem::size_of::<u16>()) as u32;
                let _ = RegSetValueExW(
                    h_key,
                    val_name.as_ptr(),
                    0,
                    REG_SZ,
                    display.as_ptr() as *const u8,
                    byte_len,
                );
                let _ = RegCloseKey(h_key);
            }
        }
    }
}

#[cfg(unix)]
mod imp {
    use std::io::Write;
    use std::os::unix::net::{UnixListener, UnixStream};
    use std::path::PathBuf;
    use std::sync::Mutex;

    use super::WinMenuThemeMode;

    fn socket_path() -> PathBuf {
        if let Ok(runtime_dir) = std::env::var("XDG_RUNTIME_DIR")
            && !runtime_dir.trim().is_empty()
        {
            return PathBuf::from(runtime_dir).join("io.velachat.desktop.sock");
        }
        let user = std::env::var("USER")
            .unwrap_or_else(|_| "user".to_string())
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
            .collect::<String>();
        std::env::temp_dir().join(format!("io.velachat.desktop-{user}.sock"))
    }

    pub struct SingleInstanceGuard {
        listener: Mutex<Option<UnixListener>>,
        path: PathBuf,
    }

    impl SingleInstanceGuard {
        pub fn acquire_or_wakeup() -> Option<Self> {
            let path = socket_path();
            if let Ok(mut stream) = UnixStream::connect(&path) {
                let _ = stream.write_all(b"WAKE");
                return None;
            }
            let _ = std::fs::remove_file(&path);
            let listener = UnixListener::bind(&path).ok();
            Some(Self {
                listener: Mutex::new(listener),
                path,
            })
        }

        pub fn spawn_wakeup_listener<F>(&self, on_wakeup: F)
        where
            F: Fn() + Send + 'static,
        {
            let listener = self.listener.lock().ok().and_then(|mut slot| slot.take());
            if let Some(listener) = listener {
                std::thread::spawn(move || {
                    for stream in listener.incoming().flatten() {
                        drop(stream);
                        on_wakeup();
                    }
                });
            }
        }
    }

    impl Drop for SingleInstanceGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    pub fn apply_windows_chrome_colors(_window: &tauri::WebviewWindow, _dark: bool) {}
    pub fn apply_windows_menu_theme(_mode: WinMenuThemeMode) {}
    pub fn ensure_aumid_registered() {}

    #[cfg(target_os = "macos")]
    pub fn sync_auto_launch(enabled: bool, start_minimized: bool) -> Result<(), String> {
        let home = std::env::var("HOME").map_err(|e| format!("无法获取用户主目录: {e}"))?;
        let agents_dir = PathBuf::from(home).join("Library/LaunchAgents");
        let plist_path = agents_dir.join("io.velachat.desktop.plist");

        if !enabled {
            let _ = std::fs::remove_file(&plist_path);
            return Ok(());
        }

        let exe = std::env::current_exe().map_err(|e| format!("无法定位当前程序路径: {e}"))?;
        let exe_escaped = xml_escape(&exe.to_string_lossy());
        let extra_arg = if start_minimized {
            "\n        <string>--minimized</string>"
        } else {
            ""
        };
        let plist = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>Label</key>
    <string>io.velachat.desktop</string>
    <key>ProgramArguments</key>
    <array>
        <string>{exe_escaped}</string>{extra_arg}
    </array>
    <key>RunAtLoad</key>
    <true/>
</dict>
</plist>
"#
        );

        std::fs::create_dir_all(&agents_dir).map_err(|e| format!("创建 LaunchAgents 目录失败: {e}"))?;
        std::fs::write(&plist_path, plist).map_err(|e| format!("写入 macOS 自启动项失败: {e}"))?;
        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn xml_escape(raw: &str) -> String {
        raw.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
            .replace('\'', "&apos;")
    }

    #[cfg(target_os = "linux")]
    pub fn sync_auto_launch(enabled: bool, start_minimized: bool) -> Result<(), String> {
        let config_dir = std::env::var("XDG_CONFIG_HOME")
            .ok()
            .filter(|s| !s.trim().is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var("HOME")
                    .ok()
                    .map(|h| PathBuf::from(h).join(".config"))
            })
            .ok_or_else(|| "无法定位 XDG 配置目录".to_string())?;
        let autostart_dir = config_dir.join("autostart");
        let desktop_path = autostart_dir.join("io.velachat.desktop.desktop");

        if !enabled {
            let _ = std::fs::remove_file(&desktop_path);
            return Ok(());
        }

        let exe = std::env::current_exe().map_err(|e| format!("无法定位当前程序路径: {e}"))?;
        let exe_str = exe.to_string_lossy().replace('"', "\\\"");
        let exec_line = if start_minimized {
            format!("\"{exe_str}\" --minimized")
        } else {
            format!("\"{exe_str}\"")
        };
        let entry = format!(
            "[Desktop Entry]\nType=Application\nName=VelaChat\nComment=Local-first P2P & OneBot v11 Instant Messenger\nExec={exec_line}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
        );

        std::fs::create_dir_all(&autostart_dir)
            .map_err(|e| format!("创建 autostart 目录失败: {e}"))?;
        std::fs::write(&desktop_path, entry).map_err(|e| format!("写入 Linux 自启动项失败: {e}"))?;
        Ok(())
    }

    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    pub fn sync_auto_launch(_enabled: bool, _start_minimized: bool) -> Result<(), String> {
        Ok(())
    }
}

#[cfg(not(any(target_os = "windows", unix)))]
mod imp {
    use super::WinMenuThemeMode;

    pub struct SingleInstanceGuard;

    impl SingleInstanceGuard {
        pub fn acquire_or_wakeup() -> Option<Self> {
            Some(Self)
        }

        pub fn spawn_wakeup_listener<F>(&self, _on_wakeup: F)
        where
            F: Fn() + Send + 'static,
        {
        }
    }

    pub fn apply_windows_chrome_colors(_window: &tauri::WebviewWindow, _dark: bool) {}
    pub fn apply_windows_menu_theme(_mode: WinMenuThemeMode) {}
    pub fn sync_auto_launch(_enabled: bool, _start_minimized: bool) -> Result<(), String> {
        Ok(())
    }
    pub fn ensure_aumid_registered() {}
}

pub use imp::{
    SingleInstanceGuard, apply_windows_chrome_colors, apply_windows_menu_theme,
    ensure_aumid_registered, sync_auto_launch,
};
