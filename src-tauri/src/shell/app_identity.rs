use std::path::Path;

pub const APP_USER_MODEL_ID: &str = "com.kray7erld.aria01";
pub const APP_DISPLAY_NAME: &str = "Aria01";

#[cfg(target_os = "windows")]
#[cfg_attr(debug_assertions, allow(dead_code))]
const APP_ICON_PNG: &[u8] = include_bytes!("../../icons/128x128.png");

#[cfg(target_os = "windows")]
#[cfg_attr(debug_assertions, allow(dead_code))]
fn ensure_icon_file(app_data_dir: &Path) -> Option<std::path::PathBuf> {
    if let Err(err) = std::fs::create_dir_all(app_data_dir) {
        tracing::warn!("Failed to create app data directory for AUMID icon: {err}");
        return None;
    }
    let icon_path = app_data_dir.join("app-icon.png");
    let up_to_date = std::fs::read(&icon_path)
        .map(|existing| existing == APP_ICON_PNG)
        .unwrap_or(false);
    if !up_to_date {
        if let Err(err) = std::fs::write(&icon_path, APP_ICON_PNG) {
            tracing::warn!("Failed to write AUMID icon file: {err}");
            return None;
        }
    }
    Some(icon_path)
}

#[cfg(target_os = "windows")]
#[cfg_attr(debug_assertions, allow(dead_code))]
mod imp {
    use std::ffi::{c_void, OsStr, OsString};
    use std::os::windows::ffi::{OsStrExt, OsStringExt};
    use std::path::{Path, PathBuf};
    use std::ptr;

    use super::{ensure_icon_file, APP_DISPLAY_NAME, APP_USER_MODEL_ID};

    type Hkey = isize;
    type Hresult = i32;

    const HKEY_CURRENT_USER: Hkey = 0x8000_0001u32 as i32 as isize;
    const KEY_SET_VALUE: u32 = 0x0002;
    const REG_OPTION_NON_VOLATILE: u32 = 0;
    const REG_SZ: u32 = 1;
    const ERROR_SUCCESS: i32 = 0;

    const COINIT_APARTMENTTHREADED: u32 = 0x2;
    const CLSCTX_INPROC_SERVER: u32 = 0x1;
    const S_OK: Hresult = 0;
    const S_FALSE: Hresult = 1;
    const RPC_E_CHANGED_MODE: Hresult = 0x8001_0106u32 as i32;
    const STGM_READ: u32 = 0x0000_0000;
    const VT_LPWSTR: u16 = 31;

    const SHCNE_CREATE: i32 = 0x0000_0002;
    const SHCNE_UPDATEITEM: i32 = 0x0000_2000;
    const SHCNF_PATHW: u32 = 0x0005;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PropertyKey {
        fmtid: Guid,
        pid: u32,
    }

    #[repr(C, align(8))]
    struct PropVariant {
        vt: u16,
        reserved1: u16,
        reserved2: u16,
        reserved3: u16,
        val1: usize,
        val2: usize,
    }

    const _: () = assert!(std::mem::align_of::<PropVariant>() >= 8);

    const CLSID_SHELL_LINK: Guid = Guid {
        data1: 0x0002_1401,
        data2: 0x0000,
        data3: 0x0000,
        data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };

    const IID_ISHELL_LINK_W: Guid = Guid {
        data1: 0x0002_14F9,
        data2: 0x0000,
        data3: 0x0000,
        data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };

    const IID_IPERSIST_FILE: Guid = Guid {
        data1: 0x0000_010B,
        data2: 0x0000,
        data3: 0x0000,
        data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };

    const IID_IPROPERTY_STORE: Guid = Guid {
        data1: 0x886D_8EEB,
        data2: 0x8CF2,
        data3: 0x4446,
        data4: [0x8D, 0x02, 0xCD, 0xBA, 0x1D, 0xBD, 0xCF, 0x99],
    };

    const FOLDERID_PROGRAMS: Guid = Guid {
        data1: 0xA77F_5D77,
        data2: 0x2E2B,
        data3: 0x44C3,
        data4: [0xA6, 0xA2, 0xAB, 0xA6, 0x01, 0x05, 0x4A, 0x51],
    };

    const PKEY_APP_USER_MODEL_ID: PropertyKey = PropertyKey {
        fmtid: Guid {
            data1: 0x9F4C_2855,
            data2: 0x9F79,
            data3: 0x4B39,
            data4: [0xA8, 0xD0, 0xE1, 0xD4, 0x2D, 0xE1, 0xD5, 0xF3],
        },
        pid: 5,
    };

    #[link(name = "shell32")]
    extern "system" {
        fn SetCurrentProcessExplicitAppUserModelID(app_id: *const u16) -> Hresult;
        fn SHGetKnownFolderPath(
            rfid: *const Guid,
            dw_flags: u32,
            h_token: isize,
            ppsz_path: *mut *mut u16,
        ) -> Hresult;
        fn SHChangeNotify(
            w_event_id: i32,
            u_flags: u32,
            dw_item1: *const c_void,
            dw_item2: *const c_void,
        );
    }

    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(pv_reserved: *mut c_void, dw_coinit: u32) -> Hresult;
        fn CoUninitialize();
        fn CoCreateInstance(
            rclsid: *const Guid,
            p_unk_outer: *mut c_void,
            dw_cls_context: u32,
            riid: *const Guid,
            ppv: *mut *mut c_void,
        ) -> Hresult;
        fn CoTaskMemFree(pv: *mut c_void);
        fn PropVariantClear(pvar: *mut PropVariant) -> Hresult;
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn RegCreateKeyExW(
            hkey: Hkey,
            lp_sub_key: *const u16,
            reserved: u32,
            lp_class: *const u16,
            dw_options: u32,
            sam_desired: u32,
            lp_security_attributes: *const c_void,
            phk_result: *mut Hkey,
            lpdw_disposition: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            hkey: Hkey,
            lp_value_name: *const u16,
            reserved: u32,
            dw_type: u32,
            lp_data: *const u8,
            cb_data: u32,
        ) -> i32;
        fn RegCloseKey(hkey: Hkey) -> i32;
    }

    struct RegKeyGuard(Hkey);

    impl Drop for RegKeyGuard {
        fn drop(&mut self) {
            if self.0 != 0 {
                unsafe {
                    let _ = RegCloseKey(self.0);
                }
            }
        }
    }

    struct ComGuard(bool);

    impl ComGuard {
        fn enter() -> Option<Self> {
            let hr = unsafe { CoInitializeEx(ptr::null_mut(), COINIT_APARTMENTTHREADED) };
            match hr {
                S_OK | S_FALSE => Some(Self(true)),
                RPC_E_CHANGED_MODE => Some(Self(false)),
                _ => {
                    tracing::warn!(
                        hresult = format_args!("0x{:08X}", hr as u32),
                        "CoInitializeEx failed for Start Menu shortcut"
                    );
                    None
                }
            }
        }
    }

    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    struct ComPtr(*mut c_void);

    impl ComPtr {
        unsafe fn vtable_entry(&self, index: usize) -> *const c_void {
            let vtable = *(self.0 as *const *const *const c_void);
            *vtable.add(index)
        }

        fn query_interface(&self, iid: &Guid) -> Result<ComPtr, Hresult> {
            type QueryInterfaceFn =
                unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> Hresult;
            let mut out = ptr::null_mut();
            let hr = unsafe {
                let f: QueryInterfaceFn = std::mem::transmute(self.vtable_entry(0));
                f(self.0, iid, &mut out)
            };
            if hr >= 0 && !out.is_null() {
                Ok(ComPtr(out))
            } else {
                Err(hr)
            }
        }
    }

    impl Drop for ComPtr {
        fn drop(&mut self) {
            if !self.0.is_null() {
                type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
                unsafe {
                    let f: ReleaseFn = std::mem::transmute(self.vtable_entry(2));
                    let _ = f(self.0);
                }
                self.0 = ptr::null_mut();
            }
        }
    }

    pub(super) fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    pub(super) fn to_wide_os(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    unsafe fn from_wide_ptr(ptr: *const u16) -> String {
        if ptr.is_null() {
            return String::new();
        }
        let mut len = 0usize;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        OsString::from_wide(std::slice::from_raw_parts(ptr, len))
            .to_string_lossy()
            .into_owned()
    }

    /// Normalize Windows paths for case-insensitive equivalence across extended prefixes.
    pub(super) fn normalize_windows_path(raw: &str) -> String {
        let stripped = if let Some(unc) = raw.strip_prefix(r"\\?\UNC\") {
            format!(r"\\{unc}")
        } else if let Some(unc) = raw.strip_prefix(r"\\?\unc\") {
            format!(r"\\{unc}")
        } else if let Some(rest) = raw.strip_prefix(r"\\?\") {
            rest.to_string()
        } else {
            raw.to_string()
        };
        stripped.replace('/', r"\").to_lowercase()
    }

    pub(super) fn paths_equivalent(a: &str, b: &str) -> bool {
        normalize_windows_path(a) == normalize_windows_path(b)
    }

    fn set_reg_sz(hkey: Hkey, name: &str, value: &str) -> i32 {
        let wide_name = to_wide(name);
        let wide_val = to_wide(value);
        let byte_len = (wide_val.len() * std::mem::size_of::<u16>()) as u32;
        unsafe {
            RegSetValueExW(
                hkey,
                wide_name.as_ptr(),
                0,
                REG_SZ,
                wide_val.as_ptr() as *const u8,
                byte_len,
            )
        }
    }

    fn known_programs_dir() -> Option<PathBuf> {
        let mut raw_path: *mut u16 = ptr::null_mut();
        let hr = unsafe { SHGetKnownFolderPath(&FOLDERID_PROGRAMS, 0, 0, &mut raw_path) };
        if raw_path.is_null() {
            return None;
        }
        if hr < 0 {
            unsafe { CoTaskMemFree(raw_path.cast()) };
            return None;
        }
        let path_str = unsafe { from_wide_ptr(raw_path) };
        unsafe { CoTaskMemFree(raw_path.cast()) };
        if path_str.is_empty() {
            None
        } else {
            Some(PathBuf::from(path_str))
        }
    }

    fn create_shell_link() -> Result<ComPtr, Hresult> {
        let mut raw = ptr::null_mut();
        let hr = unsafe {
            CoCreateInstance(
                &CLSID_SHELL_LINK,
                ptr::null_mut(),
                CLSCTX_INPROC_SERVER,
                &IID_ISHELL_LINK_W,
                &mut raw,
            )
        };
        if hr >= 0 && !raw.is_null() {
            Ok(ComPtr(raw))
        } else {
            Err(hr)
        }
    }

    pub(super) fn read_shortcut_identity(lnk_path: &Path) -> Option<(String, String)> {
        let _com = ComGuard::enter()?;
        let link = create_shell_link().ok()?;
        let persist = link.query_interface(&IID_IPERSIST_FILE).ok()?;
        let wide_lnk = to_wide_os(lnk_path.as_os_str());

        type LoadFn = unsafe extern "system" fn(*mut c_void, *const u16, u32) -> Hresult;
        let hr = unsafe {
            let f: LoadFn = std::mem::transmute(persist.vtable_entry(5));
            f(persist.0, wide_lnk.as_ptr(), STGM_READ)
        };
        if hr < 0 {
            return None;
        }

        type GetPathFn =
            unsafe extern "system" fn(*mut c_void, *mut u16, i32, *mut c_void, u32) -> Hresult;
        let mut path_buf = vec![0u16; 1024];
        let hr = unsafe {
            let f: GetPathFn = std::mem::transmute(link.vtable_entry(3));
            f(
                link.0,
                path_buf.as_mut_ptr(),
                path_buf.len() as i32,
                ptr::null_mut(),
                0,
            )
        };
        if hr != S_OK {
            return None;
        }
        let end = path_buf.iter().position(|&c| c == 0)?;
        let target = String::from_utf16_lossy(&path_buf[..end]);

        let store = link.query_interface(&IID_IPROPERTY_STORE).ok()?;
        type GetValueFn =
            unsafe extern "system" fn(*mut c_void, *const PropertyKey, *mut PropVariant) -> Hresult;
        let mut pv = PropVariant {
            vt: 0,
            reserved1: 0,
            reserved2: 0,
            reserved3: 0,
            val1: 0,
            val2: 0,
        };
        let hr = unsafe {
            let f: GetValueFn = std::mem::transmute(store.vtable_entry(5));
            f(store.0, &PKEY_APP_USER_MODEL_ID, &mut pv)
        };
        let aumid = if hr >= 0 && pv.vt == VT_LPWSTR && pv.val1 != 0 {
            unsafe { from_wide_ptr(pv.val1 as *const u16) }
        } else {
            String::new()
        };
        unsafe {
            let _ = PropVariantClear(&mut pv);
        }
        Some((target, aumid))
    }

    pub(super) fn ensure_shortcut_at(lnk_path: &Path, exe_path: &Path) -> Result<(), String> {
        let exe_str = exe_path.to_string_lossy();
        let existed = lnk_path
            .try_exists()
            .map_err(|e| format!("failed to inspect shortcut path: {e}"))?;

        if existed {
            let (existing_target, existing_aumid) =
                read_shortcut_identity(lnk_path).ok_or_else(|| {
                    "existing shortcut could not be verified; refusing to overwrite".to_string()
                })?;
            if existing_aumid != APP_USER_MODEL_ID {
                return Err(format!(
                    "existing shortcut belongs to another identity ('{existing_aumid}'); refusing to overwrite"
                ));
            }
            if paths_equivalent(&existing_target, &exe_str) {
                return Ok(());
            }
        }

        if let Some(parent) = lnk_path.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|e| format!("create shortcut parent dir failed: {e}"))?;
        }

        let _com = ComGuard::enter().ok_or_else(|| "COM initialization failed".to_string())?;
        let link = create_shell_link()
            .map_err(|hr| format!("CoCreateInstance failed: 0x{:08X}", hr as u32))?;

        let wide_exe = to_wide_os(exe_path.as_os_str());
        let wide_desc = to_wide(APP_DISPLAY_NAME);

        type SetStrFn = unsafe extern "system" fn(*mut c_void, *const u16) -> Hresult;
        type SetIconFn = unsafe extern "system" fn(*mut c_void, *const u16, i32) -> Hresult;

        unsafe {
            let set_path: SetStrFn = std::mem::transmute(link.vtable_entry(20));
            let hr = set_path(link.0, wide_exe.as_ptr());
            if hr < 0 {
                return Err(format!("IShellLinkW::SetPath failed: 0x{:08X}", hr as u32));
            }

            if let Some(parent) = exe_path.parent() {
                let wide_dir = to_wide_os(parent.as_os_str());
                let set_dir: SetStrFn = std::mem::transmute(link.vtable_entry(9));
                let hr = set_dir(link.0, wide_dir.as_ptr());
                if hr < 0 {
                    tracing::warn!(
                        hresult = format_args!("0x{:08X}", hr as u32),
                        "IShellLinkW::SetWorkingDirectory failed"
                    );
                }
            }

            let set_desc: SetStrFn = std::mem::transmute(link.vtable_entry(7));
            let hr = set_desc(link.0, wide_desc.as_ptr());
            if hr < 0 {
                tracing::warn!(
                    hresult = format_args!("0x{:08X}", hr as u32),
                    "IShellLinkW::SetDescription failed"
                );
            }

            let set_icon: SetIconFn = std::mem::transmute(link.vtable_entry(17));
            let hr = set_icon(link.0, wide_exe.as_ptr(), 0);
            if hr < 0 {
                tracing::warn!(
                    hresult = format_args!("0x{:08X}", hr as u32),
                    "IShellLinkW::SetIconLocation failed"
                );
            }
        }

        let store = link
            .query_interface(&IID_IPROPERTY_STORE)
            .map_err(|hr| format!("QueryInterface(IPropertyStore) failed: 0x{:08X}", hr as u32))?;
        let wide_aumid = to_wide(APP_USER_MODEL_ID);
        let pv = PropVariant {
            vt: VT_LPWSTR,
            reserved1: 0,
            reserved2: 0,
            reserved3: 0,
            val1: wide_aumid.as_ptr() as usize,
            val2: 0,
        };

        type SetValueFn = unsafe extern "system" fn(
            *mut c_void,
            *const PropertyKey,
            *const PropVariant,
        ) -> Hresult;
        type CommitFn = unsafe extern "system" fn(*mut c_void) -> Hresult;
        unsafe {
            let set_val: SetValueFn = std::mem::transmute(store.vtable_entry(6));
            let hr = set_val(store.0, &PKEY_APP_USER_MODEL_ID, &pv);
            if hr < 0 {
                return Err(format!(
                    "IPropertyStore::SetValue failed: 0x{:08X}",
                    hr as u32
                ));
            }
            let commit: CommitFn = std::mem::transmute(store.vtable_entry(7));
            let hr = commit(store.0);
            if hr < 0 {
                return Err(format!(
                    "IPropertyStore::Commit failed: 0x{:08X}",
                    hr as u32
                ));
            }
        }

        let persist = link
            .query_interface(&IID_IPERSIST_FILE)
            .map_err(|hr| format!("QueryInterface(IPersistFile) failed: 0x{:08X}", hr as u32))?;
        let wide_lnk = to_wide_os(lnk_path.as_os_str());
        type SaveFn = unsafe extern "system" fn(*mut c_void, *const u16, i32) -> Hresult;
        unsafe {
            let save: SaveFn = std::mem::transmute(persist.vtable_entry(6));
            let hr = save(persist.0, wide_lnk.as_ptr(), 1);
            if hr < 0 {
                return Err(format!("IPersistFile::Save failed: 0x{:08X}", hr as u32));
            }

            let event = if existed {
                SHCNE_UPDATEITEM
            } else {
                SHCNE_CREATE
            };
            SHChangeNotify(event, SHCNF_PATHW, wide_lnk.as_ptr().cast(), ptr::null());
        }

        Ok(())
    }

    pub fn bind_process_aumid() {
        let wide_id = to_wide(APP_USER_MODEL_ID);
        let hr = unsafe { SetCurrentProcessExplicitAppUserModelID(wide_id.as_ptr()) };
        if hr < 0 {
            tracing::warn!(
                hresult = format_args!("0x{:08X}", hr as u32),
                "SetCurrentProcessExplicitAppUserModelID failed"
            );
        }
    }

    pub fn register_windows_identity(app_data_dir: &Path) {
        register_hkcu_aumid(app_data_dir);
        register_start_menu_shortcut();
    }

    fn register_hkcu_aumid(app_data_dir: &Path) {
        let subkey = format!(r"Software\Classes\AppUserModelId\{APP_USER_MODEL_ID}");
        let wide_subkey = to_wide(&subkey);
        let mut hkey: Hkey = 0;
        let status = unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                wide_subkey.as_ptr(),
                0,
                ptr::null(),
                REG_OPTION_NON_VOLATILE,
                KEY_SET_VALUE,
                ptr::null(),
                &mut hkey,
                ptr::null_mut(),
            )
        };
        if status != ERROR_SUCCESS || hkey == 0 {
            tracing::warn!(status, "Failed to open/create HKCU AppUserModelId key");
            return;
        }
        let _guard = RegKeyGuard(hkey);

        let name_status = set_reg_sz(hkey, "DisplayName", APP_DISPLAY_NAME);
        if name_status != ERROR_SUCCESS {
            tracing::warn!(status = name_status, "Failed to write AUMID DisplayName");
        }
        let bg_status = set_reg_sz(hkey, "IconBackgroundColor", "0");
        if bg_status != ERROR_SUCCESS {
            tracing::warn!(
                status = bg_status,
                "Failed to write AUMID IconBackgroundColor"
            );
        }
        if let Some(icon_path) = ensure_icon_file(app_data_dir) {
            let icon_uri = icon_path.to_string_lossy();
            let icon_status = set_reg_sz(hkey, "IconUri", &icon_uri);
            if icon_status != ERROR_SUCCESS {
                tracing::warn!(status = icon_status, "Failed to write AUMID IconUri");
            }
        }
    }

    fn register_start_menu_shortcut() {
        let exe_path = match std::env::current_exe() {
            Ok(path) => path,
            Err(err) => {
                tracing::warn!("Failed to resolve current_exe for Start Menu shortcut: {err}");
                return;
            }
        };
        let Some(programs_dir) = known_programs_dir() else {
            tracing::warn!("Failed to resolve Start Menu Programs directory");
            return;
        };
        let lnk_path = programs_dir.join(format!("{APP_DISPLAY_NAME}.lnk"));
        if let Err(err) = ensure_shortcut_at(&lnk_path, &exe_path) {
            tracing::warn!("Failed to register Start Menu shortcut: {err}");
        }
    }
}

/// Bind explicit AUMID to the current process before any window or SMTC is created.
pub fn bind_process_aumid() {
    #[cfg(target_os = "windows")]
    imp::bind_process_aumid();
}

/// Register per-user HKCU AppUserModelId metadata and Start Menu shortcut with AUMID (no UAC).
/// Only runs in release builds so `cargo run` / `tauri dev` never overwrites the portable shortcut.
pub fn register_windows_identity(app_data_dir: &Path) {
    #[cfg(all(target_os = "windows", not(debug_assertions)))]
    imp::register_windows_identity(app_data_dir);
    #[cfg(not(all(target_os = "windows", not(debug_assertions))))]
    let _ = app_data_dir;
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;

    #[test]
    fn wide_string_is_nul_terminated() {
        let wide = imp::to_wide("Aria01");
        assert_eq!(wide.last(), Some(&0));
        assert_eq!(wide.len(), "Aria01".len() + 1);
    }

    #[test]
    fn normalizes_extended_and_unc_windows_paths() {
        assert!(imp::paths_equivalent(
            r"\\?\D:\Apps\Aria01\Aria01.exe",
            r"d:\apps\aria01\aria01.exe"
        ));
        assert!(imp::paths_equivalent(
            r"\\?\UNC\Server\Share\Aria01\Aria01.exe",
            r"\\server\share\Aria01\Aria01.exe"
        ));
        assert!(imp::paths_equivalent(
            r"D:\音乐\Aria 01\Aria01.exe",
            r"d:\音乐\aria 01\aria01.exe"
        ));
    }

    #[test]
    fn ensure_icon_file_writes_and_is_idempotent() {
        let dir =
            std::env::temp_dir().join(format!("aria01-aumid-icon-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);

        let first = ensure_icon_file(&dir).expect("icon should be written");
        assert_eq!(std::fs::read(&first).unwrap(), APP_ICON_PNG);

        let second = ensure_icon_file(&dir).expect("idempotent check should succeed");
        assert_eq!(first, second);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn shortcut_roundtrips_target_and_aumid() {
        let dir = std::env::temp_dir().join(format!("aria01-lnk-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let lnk = dir.join("Aria01.lnk");
        let exe = std::env::current_exe().expect("current_exe should succeed");

        imp::ensure_shortcut_at(&lnk, &exe).expect("shortcut creation should succeed");
        assert!(lnk.is_file());

        let (target, aumid) =
            imp::read_shortcut_identity(&lnk).expect("shortcut identity should read back");
        assert!(
            imp::paths_equivalent(&target, &exe.to_string_lossy()),
            "unexpected target: {target}"
        );
        assert_eq!(aumid, APP_USER_MODEL_ID);

        // Idempotent second call must succeed without error
        imp::ensure_shortcut_at(&lnk, &exe).expect("idempotent shortcut check should succeed");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn refuses_to_overwrite_unverified_existing_shortcut() {
        let dir =
            std::env::temp_dir().join(format!("aria01-lnk-protect-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let lnk = dir.join("Aria01.lnk");
        std::fs::write(&lnk, b"not-a-valid-shortcut").unwrap();
        let exe = std::env::current_exe().expect("current_exe should succeed");

        let err = imp::ensure_shortcut_at(&lnk, &exe)
            .expect_err("must refuse overwriting unverified shortcut");
        assert!(err.contains("refusing to overwrite"));
        assert_eq!(std::fs::read(&lnk).unwrap(), b"not-a-valid-shortcut");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
