//! The fake sign-in window as a program, for the test that starts it the way the daemon
//! starts the real one (`asobia_signin::fake`). It has the Windows subsystem like the real
//! window, so that test also shows such a program's line reaches the daemon's pipe. Never
//! shipped.

#![windows_subsystem = "windows"]

fn main() {
    let args = std::env::args_os().skip(1).collect();
    let word = std::env::var(asobia_signin::fake::SCENARIO_VAR).ok();
    let sleep = |d: std::time::Duration| {
        std::thread::sleep(d);
        true
    };
    let mut out = std::io::stdout();
    let code = asobia_signin::fake::main_with(args, word.as_deref(), &mut out, &sleep);
    std::process::exit(code);
}
