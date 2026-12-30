fn main() -> std::process::ExitCode {
    // Building the full clap command tree and parsing the serve config takes
    // close to 1 MiB of stack in debug builds, which is the whole default
    // main-thread stack on Windows. Run the CLI on a thread with its own,
    // larger stack. No other thread exists while `run_cli` migrates
    // environment variables, so its single-threaded `set_var` stays sound.
    const STACK_BYTES: usize = 16 * 1024 * 1024;
    match std::thread::Builder::new()
        .name("main".into())
        .stack_size(STACK_BYTES)
        .spawn(|| magpie_rust::run_cli("magpie-rust"))
    {
        Ok(handle) => handle.join().unwrap_or(std::process::ExitCode::FAILURE),
        Err(_) => magpie_rust::run_cli("magpie-rust"),
    }
}
