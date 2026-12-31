use serde_json::{json, Value};

use crate::error::{CoreError, Result};

use super::{MAX_HEADER_BYTES, MAX_RESPONSE_BYTES};

pub(super) struct DeltaParser<'a> {
    callback: &'a mut dyn FnMut(&str),
    header: Vec<u8>,
    framing: Option<Framing>,
    chunk_state: ChunkState,
    chunk_size_line: Vec<u8>,
    chunk_remaining: usize,
    sse: SseDecoder,
    finished: bool,
}

#[derive(Clone, Copy)]
enum Framing {
    Identity,
    Chunked,
}

#[derive(Clone, Copy)]
enum ChunkState {
    Size,
    Data,
    TerminatorFirst,
    TerminatorSecond,
    Done,
}

impl<'a> DeltaParser<'a> {
    pub(super) fn new(callback: &'a mut dyn FnMut(&str)) -> Self {
        Self {
            callback,
            header: Vec::new(),
            framing: None,
            chunk_state: ChunkState::Size,
            chunk_size_line: Vec::new(),
            chunk_remaining: 0,
            sse: SseDecoder::default(),
            finished: false,
        }
    }

    pub(super) fn push(&mut self, bytes: &[u8]) -> Result<()> {
        for &byte in bytes {
            if self.finished {
                break;
            }
            let Some(framing) = self.framing else {
                self.header.push(byte);
                if self.header.len() > MAX_HEADER_BYTES {
                    return Err(CoreError::InvalidModelOutput(
                        "llama-server HTTP headers exceed 32 KiB".to_string(),
                    ));
                }
                if self.header.ends_with(b"\r\n\r\n") {
                    self.framing = Some(parse_framing(&self.header)?);
                    self.header.clear();
                }
                continue;
            };
            match framing {
                Framing::Identity => self.push_sse(byte)?,
                Framing::Chunked => self.push_chunk(byte)?,
            }
        }
        Ok(())
    }

    fn push_chunk(&mut self, byte: u8) -> Result<()> {
        match self.chunk_state {
            ChunkState::Size => {
                self.chunk_size_line.push(byte);
                if self.chunk_size_line.len() > 1024 {
                    return Err(CoreError::InvalidModelOutput(
                        "llama-server chunk size line is too long".to_string(),
                    ));
                }
                if self.chunk_size_line.ends_with(b"\r\n") {
                    let line = std::str::from_utf8(
                        &self.chunk_size_line[..self.chunk_size_line.len() - 2],
                    )
                    .map_err(|_| CoreError::InvalidModelOutput("Invalid chunk size".to_string()))?;
                    let size = usize::from_str_radix(
                        line.split(';').next().unwrap_or_default().trim(),
                        16,
                    )
                    .map_err(|_| CoreError::InvalidModelOutput("Invalid chunk size".to_string()))?;
                    self.chunk_size_line.clear();
                    self.chunk_remaining = size;
                    self.chunk_state = if size == 0 {
                        ChunkState::Done
                    } else {
                        ChunkState::Data
                    };
                }
            }
            ChunkState::Data => {
                self.push_sse(byte)?;
                self.chunk_remaining = self.chunk_remaining.saturating_sub(1);
                if self.chunk_remaining == 0 {
                    self.chunk_state = ChunkState::TerminatorFirst;
                }
            }
            ChunkState::TerminatorFirst => {
                if byte != b'\r' {
                    return Err(CoreError::InvalidModelOutput(
                        "Invalid chunk terminator".to_string(),
                    ));
                }
                self.chunk_state = ChunkState::TerminatorSecond;
            }
            ChunkState::TerminatorSecond => {
                if byte != b'\n' {
                    return Err(CoreError::InvalidModelOutput(
                        "Invalid chunk terminator".to_string(),
                    ));
                }
                self.chunk_state = ChunkState::Size;
            }
            ChunkState::Done => {}
        }
        Ok(())
    }

    fn push_sse(&mut self, byte: u8) -> Result<()> {
        let Some(event) = self.sse.push(byte)? else {
            return Ok(());
        };
        match event {
            SseEvent::Done => self.finished = true,
            SseEvent::Json(value) => {
                let content = value
                    .pointer("/choices/0/delta/content")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !content.is_empty() {
                    (self.callback)(content);
                }
            }
        }
        Ok(())
    }
}

fn parse_framing(header: &[u8]) -> Result<Framing> {
    let header = std::str::from_utf8(header).map_err(|_| {
        CoreError::InvalidModelOutput("llama-server HTTP headers were not UTF-8".to_string())
    })?;
    for line in header.split("\r\n") {
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("transfer-encoding")
                && value.trim().eq_ignore_ascii_case("chunked")
            {
                return Ok(Framing::Chunked);
            }
        }
    }
    Ok(Framing::Identity)
}

#[derive(Default)]
struct SseDecoder {
    line: Vec<u8>,
    data: Vec<u8>,
}

enum SseEvent {
    Json(Value),
    Done,
}

impl SseDecoder {
    fn push(&mut self, byte: u8) -> Result<Option<SseEvent>> {
        if byte != b'\n' {
            self.line.push(byte);
            if self.line.len() > MAX_RESPONSE_BYTES {
                return Err(CoreError::InvalidModelOutput(
                    "llama-server SSE line exceeds the response limit".to_string(),
                ));
            }
            return Ok(None);
        }
        if self.line.last() == Some(&b'\r') {
            self.line.pop();
        }
        let line = std::mem::take(&mut self.line);
        if line.is_empty() {
            return self.dispatch();
        }
        if let Some(payload) = line.strip_prefix(b"data:") {
            let payload = payload.strip_prefix(b" ").unwrap_or(payload);
            if !self.data.is_empty() {
                self.data.push(b'\n');
            }
            self.data.extend_from_slice(payload);
            if self.data.len() > MAX_RESPONSE_BYTES {
                return Err(CoreError::InvalidModelOutput(
                    "llama-server SSE event exceeds the response limit".to_string(),
                ));
            }
        }
        Ok(None)
    }

    fn finish(mut self) -> Result<Option<SseEvent>> {
        if !self.line.is_empty() {
            self.push(b'\n')?;
        }
        self.dispatch()
    }

    fn dispatch(&mut self) -> Result<Option<SseEvent>> {
        let data = std::mem::take(&mut self.data);
        if data.is_empty() {
            return Ok(None);
        }
        if data == b"[DONE]" {
            return Ok(Some(SseEvent::Done));
        }
        let value = serde_json::from_slice(&data).map_err(|error| {
            CoreError::InvalidModelOutput(format!("Invalid llama-server SSE JSON: {error}"))
        })?;
        Ok(Some(SseEvent::Json(value)))
    }
}

/// Holds back a plain answer that starts like a JSON object. Plain answers
/// are raw text, but a model that still writes an intent wrapper must not
/// speak its braces or an action intent while streaming. The final guard
/// unwraps a response or rejects the action before anything is said.
#[derive(Default)]
pub(super) struct PlainStream {
    decided: bool,
    buffering: bool,
    held: String,
}

impl PlainStream {
    pub(super) fn push(&mut self, delta: &str) -> Option<String> {
        if self.decided {
            return if self.buffering {
                None
            } else {
                Some(delta.to_string())
            };
        }
        self.held.push_str(delta);
        let trimmed = self.held.trim_start();
        let first = trimmed.chars().next()?;
        self.decided = true;
        if first == '{' {
            self.buffering = true;
            self.held.clear();
            None
        } else {
            Some(std::mem::take(&mut self.held))
        }
    }
}

/// Reads the words of a reply out of the intent JSON while it is still being
/// written. Only `response` and `noop` have words to say; the grammar puts
/// `type` first, so nothing of a tool call ever comes out.
#[derive(Default)]
pub(super) struct ReplyText {
    raw: String,
    given: usize,
}

impl ReplyText {
    /// Adds what the model just wrote and returns the new words, if any.
    pub(super) fn push(&mut self, delta: &str) -> Option<String> {
        self.raw.push_str(delta);
        let body = ["{", "\"type\"", ":"]
            .iter()
            .try_fold(self.raw.as_str(), |rest, part| {
                rest.trim_start().strip_prefix(part)
            })?
            .trim_start();
        let body = ["\"response\"", "\"noop\""]
            .iter()
            .find_map(|kind| body.strip_prefix(kind))?;
        let body = [",", "\"text\"", ":", "\""]
            .iter()
            .try_fold(body, |rest, part| rest.trim_start().strip_prefix(part))?;
        let words = decoded_prefix(body);
        let new = words.get(self.given..).filter(|new| !new.is_empty())?;
        let new = new.to_string();
        self.given = words.len();
        Some(new)
    }
}

/// The part of an unfinished JSON string that can already be read.
fn decoded_prefix(body: &str) -> String {
    let mut end = 0;
    let mut chars = body.char_indices();
    while let Some((at, ch)) = chars.next() {
        let length = match ch {
            '"' => break,
            '\\' => match body[at + 1..].chars().next() {
                Some('u') => 6,
                Some(_) => 2,
                None => break,
            },
            _ => ch.len_utf8(),
        };
        if at + length > body.len() {
            break;
        }
        end = at + length;
        while chars.clone().next().is_some_and(|(next, _)| next < end) {
            chars.next();
        }
    }
    // Half of an emoji written as two \u parts cannot be read yet.
    [end, end.saturating_sub(6)]
        .iter()
        .find_map(|&end| serde_json::from_str(&format!("\"{}\"", body.get(..end)?)).ok())
        .unwrap_or_default()
}

pub(super) fn parse_chat_stream(body: &[u8]) -> Result<Value> {
    if body.len() > MAX_RESPONSE_BYTES {
        return Err(CoreError::InvalidModelOutput(
            "llama-server streamed response exceeds 128 KiB".to_string(),
        ));
    }
    let mut decoder = SseDecoder::default();
    let mut content = String::new();
    let mut finish_reason = None;
    let mut timings = None;
    let mut done = false;
    let mut next_event = |event: SseEvent| -> Result<bool> {
        match event {
            SseEvent::Done => return Ok(true),
            SseEvent::Json(value) => {
                let choice = value
                    .get("choices")
                    .and_then(Value::as_array)
                    .and_then(|choices| choices.first())
                    .and_then(Value::as_object)
                    .ok_or_else(|| {
                        CoreError::InvalidModelOutput(
                            "Streamed chat completion omitted its first choice".to_string(),
                        )
                    })?;
                let delta = choice.get("delta").and_then(Value::as_object);
                if choice.contains_key("tool_calls")
                    || delta.is_some_and(|delta| delta.contains_key("tool_calls"))
                {
                    return Err(CoreError::InvalidModelOutput(
                        "Native model tool calls are forbidden; return the Core intent schema"
                            .to_string(),
                    ));
                }
                if let Some(piece) = delta
                    .and_then(|delta| delta.get("content"))
                    .and_then(Value::as_str)
                {
                    content.push_str(piece);
                    if content.len() > MAX_RESPONSE_BYTES {
                        return Err(CoreError::InvalidModelOutput(
                            "Streamed model content exceeds 128 KiB".to_string(),
                        ));
                    }
                }
                if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
                    finish_reason = Some(reason.to_string());
                }
                if let Some(value) = value.get("timings") {
                    timings = Some(value.clone());
                }
            }
        }
        Ok(false)
    };
    for &byte in body {
        if let Some(event) = decoder.push(byte)? {
            if next_event(event)? {
                done = true;
                break;
            }
        }
    }
    if !done {
        if let Some(event) = decoder.finish()? {
            if next_event(event)? {
                done = true;
            }
        }
    }
    if !done {
        return Err(CoreError::InvalidModelOutput(
            "Streamed chat completion omitted [DONE]".to_string(),
        ));
    }
    let finish_reason = finish_reason.ok_or_else(|| {
        CoreError::InvalidModelOutput("Streamed chat completion omitted finish_reason".to_string())
    })?;
    let timings = timings.ok_or_else(|| {
        CoreError::InvalidModelOutput(
            "Streamed chat completion omitted real inference timings".to_string(),
        )
    })?;
    Ok(json!({
        "choices": [{
            "message": {"role": "assistant", "content": content},
            "finish_reason": finish_reason
        }],
        "timings": timings
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn event(delta: Value, finish_reason: Value, timings: Option<Value>) -> String {
        let mut value = json!({"choices": [{"delta": delta, "finish_reason": finish_reason}]});
        if let Some(timings) = timings {
            value["timings"] = timings;
        }
        format!("data: {}\n\n", serde_json::to_string(&value).unwrap())
    }

    #[test]
    fn delta_parser_handles_fragmented_chunked_sse() {
        let body = format!(
            "{}{}{}data: [DONE]\n\n",
            event(
                json!({"role": "assistant", "content": null}),
                Value::Null,
                None
            ),
            event(json!({"content": "{\"type\":"}), Value::Null, None),
            event(
                json!({"content": "\"response\"}"}),
                json!("stop"),
                Some(
                    json!({"prompt_n": 2, "cache_n": 1, "predicted_n": 3, "predicted_per_second": 4.0})
                ),
            )
        );
        let mut raw = b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n".to_vec();
        for piece in body.as_bytes().chunks(3) {
            raw.extend_from_slice(format!("{:X}\r\n", piece.len()).as_bytes());
            raw.extend_from_slice(piece);
            raw.extend_from_slice(b"\r\n");
        }
        raw.extend_from_slice(b"0\r\n\r\n");
        let mut deltas = String::new();
        {
            let mut callback = |delta: &str| deltas.push_str(delta);
            let mut parser = DeltaParser::new(&mut callback);
            for byte in raw {
                parser.push(&[byte]).unwrap();
            }
        }
        assert_eq!(deltas, "{\"type\":\"response\"}");
    }

    #[test]
    fn plain_stream_holds_back_json_wrappers_until_the_answer_is_guarded() {
        let mut wrapped = PlainStream::default();
        assert_eq!(wrapped.push("{\"type\":\"response\",\"text\":\"One. "), None);
        assert_eq!(wrapped.push("Two.\"}"), None);
        let mut action = PlainStream::default();
        assert_eq!(action.push("{\"type\":\"screen_task\",\"task\":\"One. Two.\"}"), None);
        let mut plain = PlainStream::default();
        assert_eq!(plain.push("  "), None);
        assert_eq!(
            plain.push("The sky is blue. It is bright.").as_deref(),
            Some("  The sky is blue. It is bright.")
        );
        assert_eq!(plain.push(" More.").as_deref(), Some(" More."));
    }

    #[test]
    fn reply_words_come_out_while_they_are_written() {
        let reply = "{\"type\":\"response\", \"text\":\"C'est \\\"prêt\\\". \\u00c9t\\ud83d\\ude00!\"}";
        let mut words = ReplyText::default();
        let mut said = Vec::new();
        for ch in reply.chars() {
            said.extend(words.push(ch.encode_utf8(&mut [0; 4])));
        }
        assert!(said.len() > 10, "{said:?}");
        assert_eq!(said.concat(), "C'est \"prêt\". Ét😀!");
        for silent in [
            "{\"type\":\"tool_call\",\"tool\":\"search\",\"arguments\":{\"text\":\"x\"}}",
            "{\"type\":\"screen_task\",\"task\":\"x\"}",
        ] {
            assert_eq!(ReplyText::default().push(silent), None);
        }
    }

    #[test]
    fn streamed_chat_is_assembled_with_final_timings() {
        let body = format!(
            "{}{}{}data: [DONE]\n\n",
            event(
                json!({"role": "assistant", "content": null}),
                Value::Null,
                None
            ),
            event(
                json!({"content": "{\"type\":\"response\","}),
                Value::Null,
                None
            ),
            event(
                json!({"content": "\"text\":\"Bonjour\"}"}),
                json!("stop"),
                Some(
                    json!({"prompt_n": 2, "cache_n": 1, "predicted_n": 3, "predicted_per_second": 4.0})
                ),
            )
        );
        let value = parse_chat_stream(body.as_bytes()).unwrap();
        assert_eq!(
            value["choices"][0]["message"]["content"],
            "{\"type\":\"response\",\"text\":\"Bonjour\"}"
        );
        assert_eq!(value["choices"][0]["finish_reason"], "stop");
        assert_eq!(value["timings"]["cache_n"], 1);
    }

    #[test]
    fn streamed_native_tool_calls_and_incomplete_streams_are_rejected() {
        let native = event(
            json!({"tool_calls": [{"function": {"name": "shell"}}]}),
            Value::Null,
            None,
        );
        assert!(parse_chat_stream(native.as_bytes()).is_err());
        let incomplete = event(json!({"content": "{}"}), json!("stop"), None);
        assert!(parse_chat_stream(incomplete.as_bytes()).is_err());
    }
}
