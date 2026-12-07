use runtime::{config::Config, node, telemetry};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

fn main() {
    // Inside an app's sandbox (Linux): install its seccomp filter and run it.
    #[cfg(target_os = "linux")]
    if std::env::args_os().nth(1).is_some_and(|a| a == runtime::launcher::seccomp::CONFINE_ARG) {
        runtime::launcher::seccomp::confine_main(std::env::args_os().skip(2).collect());
    }
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build();
    match rt {
        Ok(rt) => rt.block_on(run()),
        Err(e) => fatal(format!("tokio: {e}")),
    }
}

async fn run() {
    // .env in this directory or a parent; variables already set win. Apps
    // never see these: their environment is cleared.
    let _ = dotenvy::dotenv();
    if let Some(arg) = std::env::args().nth(1) {
        match arg.as_str() {
            "-V" | "--version" => return println!("runtime {}", env!("CARGO_PKG_VERSION")),
            _ => fatal(format!(
                "unexpected argument {arg:?}: settings come from RUNTIME_* variables (see README); deploys use the `dod` CLI"
            )),
        }
    }
    let cfg = match Config::from_env() {
        Ok(c) => c,
        Err(e) => fatal(e),
    };
    if let Err(e) = node::run(cfg).await {
        fatal(e);
    }
}

fn fatal(msg: String) -> ! {
    telemetry::log::flush();
    eprintln!("runtime: {msg}");
    std::process::exit(1);
}
