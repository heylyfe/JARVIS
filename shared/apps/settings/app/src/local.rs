//! Asks an engine on this PC which models it has. Only 127.0.0.1 is asked, and
//! nothing is started, loaded or downloaded.

use crate::menu::Answer;
use crate::models::{file_name, Source};
use ai_cli::Model;
use std::io::Read;
use std::time::Duration;

/// Where an engine listens unless it was told otherwise, and the variable with
/// its key. The same as in Echo's own `engine.rs`.
fn usual(engine: &str) -> (&'static str, &'static str) {
    match engine {
        "llama.cpp" => ("http://127.0.0.1:8080", "LLAMA_API_KEY"),
        "strata" => ("http://127.0.0.1:8080", "STRATA_API_KEY"),
        "unsloth" => ("http://127.0.0.1:8888", "UNSLOTH_STUDIO_AUTH_TOKEN"),
        "magnitude" => ("http://127.0.0.1:10100", "MAGNITUDE_API_KEY"),
        "radiance" => ("http://127.0.0.1:8000", "RADIANCE_API_KEY"),
        _ => ("", "ECHO_ENGINE_KEY"),
    }
}

/// `localhost:8000/v1` is `http://127.0.0.1:8000`, which is how Echo wants it.
pub fn address(typed: &str) -> Result<String, String> {
    let rest = typed.trim();
    let rest = rest.strip_prefix("http://").unwrap_or(rest);
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let port = ["127.0.0.1:", "localhost:"]
        .iter()
        .find_map(|name| host.strip_prefix(name))
        .ok_or("The address has to be on this PC, such as 127.0.0.1:8000.")?;
    let port: u16 = port
        .parse()
        .ok()
        .filter(|port| *port != 0)
        .ok_or("The number after the : has to be the engine's port.")?;
    match path.trim_end_matches('/') {
        "" | "v1" | "v1/models" | "v1/chat/completions" => Ok(format!("http://127.0.0.1:{port}")),
        _ => Err("Leave out what comes after the port.".into()),
    }
}

/// The models the engine has now.
pub fn models(source: &Source) -> Result<Vec<Model>, Answer> {
    let (usual, key) = usual(&source.engine);
    let base = match &*source.address {
        "" if usual.is_empty() => return Err(Answer::Failed("It has no address yet.".into())),
        "" => usual.to_owned(),
        typed => address(typed).map_err(Answer::Failed)?,
    };
    let path = match &*source.engine {
        "magnitude" => "/inference/v1/models",
        _ => "/v1/models",
    };
    let mut request = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout_connect(Duration::from_secs(1))
        .timeout(Duration::from_secs(5))
        .build()
        .get(&format!("{base}{path}"));
    if let Some(key) = std::env::var(key).ok().filter(|key| !key.is_empty()) {
        request = request.set("Authorization", &format!("Bearer {key}"));
    }
    let odd = || Answer::Failed(format!("What runs at {base} does not list its models."));
    let answer = match request.call() {
        Ok(answer) if answer.status() == 200 => answer,
        Err(ureq::Error::Status(401 | 403, _)) => {
            return Err(Answer::Failed(format!(
                "It wants a key. Put it in the Windows variable {key}, then open Settings again."
            )))
        }
        Ok(_) | Err(ureq::Error::Status(..)) => return Err(odd()),
        Err(ureq::Error::Transport(_)) => return Err(Answer::Off),
    };
    let mut text = String::new();
    let read = answer.into_reader().take(1 << 20).read_to_string(&mut text);
    let said: serde_json::Value = read
        .ok()
        .and_then(|_| serde_json::from_str(&text).ok())
        .ok_or_else(odd)?;
    let list = said["data"].as_array().ok_or_else(odd)?;
    // Strata and llama.cpp use the same port, and only llama.cpp signs its list.
    let llama = list.iter().any(|model| model["owned_by"] == "llamacpp");
    let other = match &*source.engine {
        "strata" => llama,
        "llama.cpp" => !llama && !list.is_empty(),
        _ => false,
    };
    if other && source.address.is_empty() {
        return Err(Answer::Off);
    }
    let models = list
        .iter()
        .filter_map(|model| Some((model["id"].as_str()?, model["name"].as_str())));
    Ok(models
        .map(|(id, name)| Model {
            id: id.into(),
            // Magnitude's ids end in letters and numbers that say nothing.
            name: name.map_or_else(|| file_name(id), Into::into),
            default: false,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::Kind;
    use std::io::Write;

    /// A server that gives one answer.
    fn serve(status: &'static str, body: &'static str) -> String {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0; 4096]);
            let length = body.len();
            let head = format!("HTTP/1.1 {status}\r\nContent-Length: {length}\r\n\r\n");
            stream.write_all((head + body).as_bytes()).unwrap();
        });
        format!("localhost:{port}/v1/")
    }

    fn ask(engine: &str, address: String) -> Result<Vec<Model>, Answer> {
        models(&Source {
            name: "Mine".into(),
            engine: engine.into(),
            address,
            kind: Kind::Own,
        })
    }

    #[test]
    fn an_engine_tells_its_models() {
        let list = r#"{"data":[{"id":"C:\\m\\lfm3.gguf"},{"id":"org/Big-FP8"}]}"#;
        let found = ask("other", serve("200 OK", list)).unwrap();
        let names: Vec<_> = found.iter().map(|model| &*model.name).collect();
        assert_eq!(names, ["lfm3", "Big-FP8"]);
        assert_eq!(found[1].id, "org/Big-FP8");
    }

    #[test]
    fn magnitude_answers_at_its_own_path_and_names_its_models() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let asked = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut head = [0; 4096];
            let size = stream.read(&mut head).unwrap();
            let body = r#"{"data":[{"id":"local:gemma-q4:ac05","name":"Gemma 4 12B"}]}"#;
            let length = body.len();
            let answer = format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n{body}");
            stream.write_all(answer.as_bytes()).unwrap();
            String::from_utf8_lossy(&head[..size]).into_owned()
        });
        let found = ask("magnitude", address).unwrap();
        assert!(asked
            .join()
            .unwrap()
            .starts_with("GET /inference/v1/models "));
        assert_eq!(found[0].id, "local:gemma-q4:ac05");
        assert_eq!(found[0].name, "Gemma 4 12B");
    }

    #[test]
    fn trouble_has_its_own_words() {
        let failed = |status, body| match ask("other", serve(status, body)) {
            Err(Answer::Failed(why)) => why,
            answer => panic!("{answer:?}"),
        };
        assert!(failed("401 Unauthorized", "").contains("ECHO_ENGINE_KEY"));
        assert!(failed("200 OK", "<html>").contains("does not list"));
        assert!(failed("302 Found", "").contains("does not list"));
        let gone = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = gone.local_addr().unwrap().port();
        drop(gone);
        let off = ask("other", format!("127.0.0.1:{port}"));
        assert_eq!(off, Err(Answer::Off));
    }

    #[test]
    fn only_this_pc_is_asked() {
        let here = Ok("http://127.0.0.1:8000".to_owned());
        assert_eq!(address(" localhost:8000/v1/ "), here);
        assert_eq!(address("http://127.0.0.1:8000/v1/chat/completions"), here);
        for bad in [
            "",
            "127.0.0.1",
            "192.168.1.5:8000",
            "https://127.0.0.1:8000",
            "127.0.0.1:80@example.com:80",
            "127.0.0.1:0",
            "127.0.0.1:8000/x?y",
        ] {
            assert!(address(bad).is_err(), "{bad}");
        }
    }
}
