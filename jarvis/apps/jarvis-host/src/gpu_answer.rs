//! "What's eating my GPU?" answered from the Monitor snapshot alone.

use jarvis_settings::storage::human_bytes;
use serde_json::Value;

use crate::quick_answers;

const NOT_REPORTED: &str = "not reported";

/// True only for the GPU questions Jarvis can answer from the Monitor.
pub fn is_question(text: &str) -> bool {
    let said = quick_answers::asked(text);
    matches!(
        said.as_str(),
        "what is eating my gpu"
            | "what is eating the gpu"
            | "what is eating my graphics card"
            | "what is eating the graphics card"
            | "what is eating my vram"
            | "what is eating my gpu memory"
            | "what is using my gpu"
            | "what is using the gpu"
            | "what is using my graphics card"
            | "what is using the graphics card"
            | "what is using my vram"
            | "what is using my gpu memory"
            | "how much vram is used"
            | "how much gpu memory is used"
    )
}

fn text_at(value: Option<&Value>, key: &str) -> Option<String> {
    value
        .and_then(|value| value.get(key))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(str::to_string)
}

fn bytes_at(value: Option<&Value>, key: &str) -> Option<u64> {
    value.and_then(|value| value.get(key)).and_then(Value::as_u64)
}

fn top_vram_process(vram: Option<&Value>) -> Option<String> {
    let vram = vram?;
    if let Some(top) = vram.get("top_process").filter(|top| !top.is_null()) {
        if let Some(bytes) = top.get("used_bytes").and_then(Value::as_u64).filter(|bytes| *bytes > 0) {
            let name = top
                .get("name")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|name| !name.is_empty());
            let pid = top.get("pid").and_then(Value::as_u64);
            let who = match (name, pid) {
                (Some(name), Some(pid)) => format!("{name} (PID {pid})"),
                (Some(name), None) => name.to_string(),
                (None, Some(pid)) => format!("process PID {pid}"),
                (None, None) => "an unnamed process".to_string(),
            };
            return Some(format!("{who}, {}", human_bytes(bytes)));
        }
    }
    // If the all-process reader is unavailable, the measured Jarvis engines
    // still say which one uses the most. Never estimate a number.
    let engines = vram.get("per_engine")?.as_array()?;
    engines
        .iter()
        .filter_map(|engine| {
            let bytes = engine
                .get("used_bytes")
                .and_then(Value::as_u64)
                .filter(|bytes| *bytes > 0)?;
            let name = engine.get("name").and_then(Value::as_str)?;
            let pid = engine.get("pid").and_then(Value::as_u64);
            Some((name, pid, bytes))
        })
        .max_by_key(|(_, _, bytes)| *bytes)
        .map(|(name, pid, bytes)| match pid {
            Some(pid) => format!("{name} (PID {pid}), {}", human_bytes(bytes)),
            None => format!("{name}, {}", human_bytes(bytes)),
        })
}

/// On Windows the Monitor sums only the running Jarvis engines into VRAM
/// used, and says so in its note. The spoken answer must keep that scope.
fn engine_only_vram(vram: Option<&Value>) -> bool {
    vram.and_then(|vram| vram.get("note"))
        .and_then(Value::as_str)
        .is_some_and(|note| note.contains("Jarvis engine"))
}

/// The spoken answer. Every unknown value says "not reported".
pub fn answer(monitor: Option<&Value>) -> String {
    let Some(monitor) = monitor else {
        return format!(
            "The monitor is not answering. GPU: {NOT_REPORTED}. VRAM used of total: {NOT_REPORTED}. Biggest process using VRAM: {NOT_REPORTED}. Loaded model: {NOT_REPORTED}. Engine: {NOT_REPORTED}."
        );
    };
    let vram = monitor.get("vram");
    let context = monitor.get("context");
    let gpu = text_at(vram, "gpu_name").unwrap_or_else(|| NOT_REPORTED.to_string());
    let vram_use = match (bytes_at(vram, "used_bytes"), bytes_at(vram, "total_bytes")) {
        (Some(used), Some(total)) if total > 0 => {
            if engine_only_vram(vram) {
                format!(
                    "Jarvis engines VRAM: {} of {} total",
                    human_bytes(used),
                    human_bytes(total)
                )
            } else {
                format!("VRAM used of total: {} of {} used", human_bytes(used), human_bytes(total))
            }
        }
        _ => format!("VRAM used of total: {NOT_REPORTED}"),
    };
    let top = top_vram_process(vram).unwrap_or_else(|| NOT_REPORTED.to_string());
    let model = text_at(Some(monitor), "loaded_model")
        .or_else(|| text_at(context, "model"))
        .unwrap_or_else(|| NOT_REPORTED.to_string());
    let engine = text_at(Some(monitor), "loaded_engine")
        .or_else(|| text_at(context, "engine_name"))
        .unwrap_or_else(|| NOT_REPORTED.to_string());
    format!(
        "GPU: {gpu}. {vram_use}. Biggest process using VRAM: {top}. Loaded model: {model}. Engine: {engine}."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn gpu_questions_are_told_apart_from_talk() {
        assert!(is_question("What's eating my GPU?"));
        assert!(is_question("Jarvis, what is using my VRAM please?"));
        assert!(is_question("what is eating the graphics card"));
        assert!(is_question("how much GPU memory is used"));
        assert!(!is_question("what is the weather"));
        assert!(!is_question("open task manager"));
        assert!(!is_question("set a timer for 20 minutes"));
    }

    #[test]
    fn answers_from_the_monitor_numbers_without_guessing() {
        let monitor = json!({
            "context": {"engine_name": "llama.cpp", "model": "qwen.gguf"},
            "loaded_model": "qwen.gguf",
            "loaded_engine": "llama.cpp",
            "vram": {
                "reported": true,
                "gpu_name": "NVIDIA GeForce RTX 4070",
                "used_bytes": 7_500_000_000u64,
                "total_bytes": 12_000_000_000u64,
                "top_process": {"name": "chrome.exe", "pid": 4242, "used_bytes": 2_500_000_000u64},
                "per_engine": []
            }
        });
        let said = answer(Some(&monitor));
        assert!(said.contains("GPU: NVIDIA GeForce RTX 4070"), "{said}");
        assert!(said.contains("7.50 GB of 12.00 GB used"), "{said}");
        assert!(said.contains("chrome.exe (PID 4242), 2.50 GB"), "{said}");
        assert!(said.contains("Loaded model: qwen.gguf"), "{said}");
        assert!(said.contains("Engine: llama.cpp"), "{said}");
    }

    #[test]
    fn engine_only_vram_is_named_as_jarvis_engine_memory() {
        let monitor = json!({
            "vram": {
                "gpu_name": "GPU",
                "used_bytes": 2_000_000_000u64,
                "total_bytes": 16_000_000_000u64,
                "note": "Used is the dedicated graphics memory of the running Jarvis engines (GPU Process Memory counters); total is the adapter's dedicated memory."
            }
        });
        let said = answer(Some(&monitor));
        assert!(
            said.contains("Jarvis engines VRAM: 2.00 GB of 16.00 GB total"),
            "{said}"
        );
        assert!(!said.contains("VRAM used of total"), "{said}");
    }

    #[test]
    fn unknown_numbers_say_not_reported() {
        let said = answer(Some(&json!({"vram": {"gpu_name": "Some GPU"}})));
        assert!(said.contains("GPU: Some GPU"), "{said}");
        assert!(said.contains("VRAM used of total: not reported"), "{said}");
        assert!(said.contains("Biggest process using VRAM: not reported"), "{said}");
        assert!(said.contains("Loaded model: not reported"), "{said}");
        assert!(said.contains("Engine: not reported"), "{said}");
        let offline = answer(None);
        assert_eq!(offline.matches("not reported").count(), 5, "{offline}");
    }

    #[test]
    fn falls_back_to_the_largest_measured_engine_and_keeps_unnamed_processes_honest() {
        let monitor = json!({
            "vram": {
                "gpu_name": "GPU",
                "used_bytes": 100,
                "total_bytes": 200,
                "top_process": null,
                "per_engine": [
                    {"id": "a", "name": "llama.cpp", "pid": 10, "used_bytes": 1_000_000_000u64},
                    {"id": "b", "name": "Strata", "pid": 20, "used_bytes": 3_000_000_000u64}
                ]
            }
        });
        let said = answer(Some(&monitor));
        assert!(said.contains("Strata (PID 20), 3.00 GB"), "{said}");
        let unnamed = json!({
            "vram": {
                "gpu_name": "GPU",
                "used_bytes": 100,
                "total_bytes": 200,
                "top_process": {"name": null, "pid": 77, "used_bytes": 500_000_000u64}
            }
        });
        let said = answer(Some(&unnamed));
        assert!(said.contains("process PID 77, 500 MB"), "{said}");
        assert!(!said.contains("chrome"), "{said}");
    }
}
