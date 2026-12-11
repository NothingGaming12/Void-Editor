//! Whether whisper can use Vulkan on this computer, and (Windows) how the
//! editor starts without a Vulkan driver at all.
//!
//! **Windows.** A build with the `vulkan` feature links whisper.cpp's Vulkan
//! backend, which imports `vulkan-1.dll` (the loader every current AMD,
//! NVIDIA and Intel graphics driver installs). Imported normally, a PC
//! without it could not even start the editor. The executables therefore
//! delay-load it (`/DELAYLOAD:vulkan-1.dll` + `delayimp.lib`, set by the
//! `app` and `bench` build scripts): the DLL is loaded at the first call into
//! it. ggml makes that call whenever whisper starts, even on the CPU path
//! (its backend registry creates a Vulkan instance to count devices). When
//! loading fails, [`delay_load_failure`] (installed by
//! [`vulkan_delay_load_hook!`](crate::vulkan_delay_load_hook)) answers the
//! delay-load helper with stand-in functions that report
//! `VK_ERROR_INITIALIZATION_FAILED`; ggml catches the resulting error, skips
//! its Vulkan backend and whisper runs on the CPU. [`gpu_available`] probes
//! the loader up front so the interface can grey the GPU choice out.
//!
//! **Linux.** Nothing changes: the loader is linked normally and
//! [`gpu_available`] is simply whether the build has the feature.

/// Whether whisper may try the GPU here: a build with Vulkan and (Windows) a
/// Vulkan 1.2+ loader that loads. Checked once, then cached. Linux: the
/// build answers (`crate::GPU_BUILD`), as before.
pub fn gpu_available() -> bool {
    gpu_unavailable_reason().is_none()
}

/// Why the GPU choice is unavailable (`None` when it is available), in words
/// for the interface.
pub fn gpu_unavailable_reason() -> Option<&'static str> {
    if !crate::GPU_BUILD {
        return Some("This build has no GPU (Vulkan) support for captions");
    }
    #[cfg(windows)]
    {
        static REASON: std::sync::OnceLock<Option<&'static str>> = std::sync::OnceLock::new();
        *REASON.get_or_init(|| {
            let r = win::probe();
            match r {
                Some(why) => log::warn!("captions: {why}; whisper runs on the processor"),
                None => log::info!("captions: the Vulkan loader is available"),
            }
            r
        })
    }
    #[cfg(not(windows))]
    None
}

#[cfg(windows)]
mod win {
    use std::ffi::c_void;
    use windows_sys::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};

    type GetInstanceProcAddr = unsafe extern "system" fn(*mut c_void, *const u8) -> *const c_void;
    type EnumerateInstanceVersion = unsafe extern "system" fn(*mut u32) -> i32;

    /// Load the Vulkan loader the way the delay-load helper will (the same
    /// search order: the program's folder first) and ask its version. The
    /// library stays loaded, so whisper later finds the same one.
    pub(super) fn probe() -> Option<&'static str> {
        let name: Vec<u16> = "vulkan-1.dll".encode_utf16().chain(Some(0)).collect();
        // SAFETY: plain loader calls; the function pointers come from the
        // loader's own exports and are called with their documented types.
        unsafe {
            let lib = LoadLibraryW(name.as_ptr());
            if lib.is_null() {
                return Some(
                    "Vulkan isn't available: vulkan-1.dll (installed by the graphics driver) could not be loaded",
                );
            }
            let Some(gipa) = GetProcAddress(lib, c"vkGetInstanceProcAddr".as_ptr().cast()) else {
                return Some("Vulkan isn't available: vulkan-1.dll has no vkGetInstanceProcAddr");
            };
            let gipa: GetInstanceProcAddr = std::mem::transmute(gipa);
            let eiv = gipa(std::ptr::null_mut(), c"vkEnumerateInstanceVersion".as_ptr().cast());
            if eiv.is_null() {
                return Some("Vulkan isn't available: the Vulkan loader is older than 1.1");
            }
            let eiv: EnumerateInstanceVersion = std::mem::transmute(eiv);
            let mut version = 0u32;
            // VK_API_VERSION_1_2: variant 0, major 1, minor 2.
            if eiv(&mut version) != 0 || version < ((1 << 22) | (2 << 12)) {
                return Some("Vulkan isn't available: whisper needs Vulkan 1.2 or newer");
            }
        }
        None
    }
}

/// The delay-load helper's `DelayLoadProc` (`delayimp.h`).
#[cfg(windows)]
#[repr(C)]
pub struct DelayLoadProc {
    import_by_name: i32,
    /// `LPCSTR szProcName` or `DWORD dwOrdinal` (a union).
    name: *const u8,
}

/// The delay-load helper's `DelayLoadInfo` (`delayimp.h`).
#[cfg(windows)]
#[repr(C)]
pub struct DelayLoadInfo {
    cb: u32,
    pidd: *const std::ffi::c_void,
    ppfn: *mut *const std::ffi::c_void,
    dll: *const u8,
    proc_: DelayLoadProc,
    hmod_cur: *mut std::ffi::c_void,
    pfn_cur: *const std::ffi::c_void,
    last_error: u32,
}

/// Whether the delay-load helper failed to load `vulkan-1.dll` in this run.
#[cfg(windows)]
pub static DELAY_LOAD_FAILED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Every Vulkan function when the loader is missing: `VK_ERROR_INITIALIZATION_FAILED`.
/// (Under the x64 calling convention the caller owns the arguments, so one
/// stand-in serves functions of any signature.)
#[cfg(windows)]
unsafe extern "system" fn vk_unavailable() -> i32 {
    -3
}

/// `vkGetInstanceProcAddr` when the loader is missing: every function is [`vk_unavailable`].
#[cfg(windows)]
unsafe extern "system" fn vk_get_instance_proc_addr(_instance: *mut std::ffi::c_void, _name: *const u8) -> *const () {
    vk_unavailable as *const ()
}

/// The delay-load failure hook (`__pfnDliFailureHook2`, see the module docs).
/// Only `vulkan-1.dll` is handled; anything else gets the default failure.
/// When the library can't load, the program's own module stands in for it, so
/// the helper then looks up each function, fails, and asks again: the answer
/// is [`vk_get_instance_proc_addr`] or [`vk_unavailable`].
///
/// # Safety
/// Called only by the MSVC delay-load helper, with its own `DelayLoadInfo`.
#[cfg(windows)]
pub unsafe extern "system" fn delay_load_failure(notify: u32, info: *const DelayLoadInfo) -> *const () {
    const FAIL_LOAD_LIB: u32 = 3;
    const FAIL_GET_PROC: u32 = 4;
    // SAFETY: the helper passes a valid DelayLoadInfo with a NUL-terminated DLL name.
    let Some(info) = (unsafe { info.as_ref() }) else { return std::ptr::null() };
    if info.dll.is_null() {
        return std::ptr::null();
    }
    let dll = unsafe { std::ffi::CStr::from_ptr(info.dll.cast()) };
    if !dll.to_bytes().eq_ignore_ascii_case(b"vulkan-1.dll") {
        return std::ptr::null();
    }
    match notify {
        FAIL_LOAD_LIB => {
            DELAY_LOAD_FAILED.store(true, std::sync::atomic::Ordering::Relaxed);
            // SAFETY: the program's own module handle; never freed.
            unsafe { windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null()) as *const () }
        }
        FAIL_GET_PROC => {
            let by_name = info.proc_.import_by_name != 0 && !info.proc_.name.is_null();
            // SAFETY: by-name imports carry a NUL-terminated name.
            if by_name && unsafe { std::ffi::CStr::from_ptr(info.proc_.name.cast()) } == c"vkGetInstanceProcAddr" {
                vk_get_instance_proc_addr as *const ()
            } else {
                vk_unavailable as *const ()
            }
        }
        _ => std::ptr::null(),
    }
}

/// Install [`delay_load_failure`] as the program's delay-load failure hook.
/// Use once, at the top level of a binary crate that links whisper with
/// Vulkan (the hook must be defined in the executable itself so the linker
/// takes it over `delayimp.lib`'s empty default). Expands to nothing off
/// Windows or without the `vulkan` feature.
#[macro_export]
macro_rules! vulkan_delay_load_hook {
    () => {
        #[cfg(windows)]
        #[allow(non_upper_case_globals)]
        #[unsafe(no_mangle)]
        #[used]
        pub static __pfnDliFailureHook2: unsafe extern "system" fn(
            u32,
            *const $crate::vulkan::DelayLoadInfo,
        ) -> *const () = $crate::vulkan::delay_load_failure;
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gpu_is_unavailable_without_a_vulkan_build() {
        if !crate::GPU_BUILD {
            assert!(!gpu_available());
            assert!(gpu_unavailable_reason().is_some());
        }
        #[cfg(not(windows))]
        assert_eq!(gpu_available(), crate::GPU_BUILD, "Linux: the build decides, as before");
    }

    /// The hook answers only for vulkan-1.dll, with stand-ins that fail the
    /// way ggml expects (an error result, never a crash).
    #[cfg(windows)]
    #[test]
    fn the_hook_stands_in_for_a_missing_vulkan_loader() {
        let info = |dll: &'static std::ffi::CStr, name: &'static std::ffi::CStr| DelayLoadInfo {
            cb: size_of::<DelayLoadInfo>() as u32,
            pidd: std::ptr::null(),
            ppfn: std::ptr::null_mut(),
            dll: dll.as_ptr().cast(),
            proc_: DelayLoadProc { import_by_name: 1, name: name.as_ptr().cast() },
            hmod_cur: std::ptr::null_mut(),
            pfn_cur: std::ptr::null(),
            last_error: 126,
        };
        let vk = info(c"VULKAN-1.dll", c"vkGetInstanceProcAddr");
        unsafe {
            assert!(!delay_load_failure(3, &vk).is_null(), "a module stands in for the library");
            let gipa = delay_load_failure(4, &vk);
            assert_eq!(gipa, vk_get_instance_proc_addr as *const ());
            let gipa: unsafe extern "system" fn(*mut std::ffi::c_void, *const u8) -> *const () =
                std::mem::transmute(gipa);
            let f = gipa(std::ptr::null_mut(), c"vkEnumerateInstanceVersion".as_ptr().cast());
            let f: unsafe extern "system" fn(*mut u32) -> i32 = std::mem::transmute(f);
            let mut v = 0;
            assert_eq!(f(&mut v), -3, "VK_ERROR_INITIALIZATION_FAILED");
            let other = info(c"vulkan-1.dll", c"vkCmdCopyBuffer");
            assert_eq!(delay_load_failure(4, &other), vk_unavailable as *const ());
            let not_ours = info(c"avcodec-63.dll", c"avcodec_open2");
            assert!(delay_load_failure(3, &not_ours).is_null(), "other DLLs fail as usual");
        }
    }
}
