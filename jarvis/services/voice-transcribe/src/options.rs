use std::path::PathBuf;

pub const USAGE: &str = concat!(
    "transcribe-worker --model MODEL.gguf --vad SILERO.gguf [--threads N] [--backend cpu|vulkan] [--serve]\n",
    "Speaks the LyfeOS voice protocol on stdin/stdout, or with --serve reads one JSON request a line\n",
    "and answers each with one JSON line. Reads local files only."
);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backend {
    Cpu,
    Vulkan,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Options {
    pub model: PathBuf,
    pub vad: PathBuf,
    pub threads: i32,
    pub backend: Backend,
    /// Keeps the model loaded and reads one JSON request a line.
    pub serve: bool,
}

/// Returns `None` when help was asked for.
pub fn parse(mut args: impl Iterator<Item = String>) -> Result<Option<Options>, String> {
    let (mut model, mut vad) = (None, None);
    let mut threads = 4;
    let mut backend = Backend::Cpu;
    let mut serve = false;
    while let Some(argument) = args.next() {
        let mut value = || {
            args.next()
                .ok_or_else(|| format!("{argument} requires a value"))
        };
        match argument.as_str() {
            "--model" => model = Some(PathBuf::from(value()?)),
            "--vad" => vad = Some(PathBuf::from(value()?)),
            "--threads" => {
                threads = value()?
                    .parse()
                    .ok()
                    .filter(|count| (1..=64).contains(count))
                    .ok_or("--threads must be a number from 1 to 64")?
            }
            "--backend" => {
                backend = match value()?.as_str() {
                    "cpu" => Backend::Cpu,
                    "vulkan" => Backend::Vulkan,
                    other => {
                        return Err(format!("--backend must be cpu or vulkan, not {other:?}"));
                    }
                }
            }
            "--serve" => serve = true,
            "--help" | "-h" => return Ok(None),
            _ => return Err(format!("unknown argument {argument:?}\n{USAGE}")),
        }
    }
    Ok(Some(Options {
        model: model.ok_or("--model is required")?,
        vad: vad.ok_or("--vad is required")?,
        threads,
        backend,
        serve,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_line(line: &str) -> Result<Option<Options>, String> {
        parse(line.split_whitespace().map(String::from))
    }

    #[test]
    fn cpu_is_the_default_and_vulkan_is_explicit() {
        let options = parse_line("--model m.gguf --vad v.gguf").unwrap().unwrap();
        assert_eq!((options.backend, options.threads), (Backend::Cpu, 4));
        assert!(!options.serve);
        assert!(parse_line("--model m --vad v --serve").unwrap().unwrap().serve);
        let options = parse_line("--model m --vad v --threads 6 --backend vulkan")
            .unwrap()
            .unwrap();
        assert_eq!((options.backend, options.threads), (Backend::Vulkan, 6));
    }

    #[test]
    fn wrong_flags_say_what_is_wrong() {
        for (line, expected) in [
            ("", "--model is required"),
            ("--model m", "--vad is required"),
            ("--model", "--model requires a value"),
            ("--model m --vad v --threads 0", "--threads must be"),
            ("--model m --vad v --threads x", "--threads must be"),
            ("--model m --vad v --backend auto", "cpu or vulkan"),
            ("--model m --vad v --beam 4", "unknown argument"),
        ] {
            let error = parse_line(line).unwrap_err();
            assert!(error.contains(expected), "{line:?} gave {error:?}");
        }
    }
}
