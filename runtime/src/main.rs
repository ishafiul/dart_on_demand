use runtime::{config::Config, node, telemetry};

#[global_allocator]
static GLOBAL: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[tokio::main]
async fn main() {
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
