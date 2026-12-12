//! The `rstex` binary entry point.
#![cfg_attr(not(test), no_main)]
#![deny(unsafe_code)]

#[cfg(not(test))]
use rstex_engine::platform;

#[cfg(all(target_os = "linux", target_env = "gnu"))]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
extern "C" fn __wrap__dl_get_origin() -> *const std::ffi::c_char {
    usize::MAX as *const std::ffi::c_char
}

#[cfg(not(test))]
#[allow(unsafe_code)]
#[unsafe(no_mangle)]
extern "C" fn main(_argc: i32, _argv: *const *const std::ffi::c_char) -> i32 {
    rstex_engine::prof_main_start!();
    std::panic::set_hook(Box::new(rstex_driver::panic_message));
    platform::process_init();
    let args = std::env::args_os().map(|a| platform::path_to_bytes(std::path::Path::new(&a))).collect();
    let code = platform::run_on_stack(rstex_driver::ENGINE_STACK, move || rstex_driver::run(args, None));
    rstex_kpse::keep_dirs();
    rstex_engine::prof_finish!();
    std::process::exit(code);
}
