mod engine;
mod options;
mod session;

use lyfe_voice::core_contract::run_asr_stdio_worker;

fn run() -> Result<(), String> {
    let Some(options) = options::parse(std::env::args().skip(1))? else {
        println!("{}", options::USAGE);
        return Ok(());
    };
    match engine::TranscribeCpp::load(&options) {
        Ok(engine) => run_asr_stdio_worker(&mut session::Worker::new(engine))
            .map_err(|error| error.to_string()),
        Err(error) => {
            // The app reads the protocol, not stderr, so it has to hear why here.
            run_asr_stdio_worker(&mut session::Unavailable(error.clone()))
                .map_err(|error| error.to_string())?;
            Err(error)
        }
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("transcribe-worker: {error}");
        std::process::exit(1);
    }
}
