//! The fake legendary as a program, for the tests that run legendary as a process
//! (`asobia_legendary::fake`). Never shipped.

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let env = |key: &str| std::env::var(key).ok();
    let sleep = |d: std::time::Duration| {
        std::thread::sleep(d);
        true
    };
    let mut out = std::io::stdout();
    let mut err = std::io::stderr();
    let mut world = asobia_legendary::fake::World {
        env: &env,
        out: &mut out,
        err: &mut err,
        sleep: &sleep,
    };
    let code = asobia_legendary::fake::main_with(&args, &mut world);
    std::process::exit(code);
}
