//! LanguageTool-rule WASI grammar scanner for smtp4dev.
//!
//! Uses the nlprule engine (LanguageTool 5.2 rule/tokenizer binaries) compiled to
//! `wasm32-wasip1`. Reads the message text from stdin, loads `tokenizer.bin` and
//! `rules.bin` from the preopened `/data` directory, and writes JSON diagnostics to stdout.
use nlprule::{Rules, Tokenizer};
use serde_json::{json, Value};
use std::io::Read as _;

fn byte_to_char_index(text: &str, byte: usize) -> usize {
    let mut b = byte.min(text.len());
    while b > 0 && !text.is_char_boundary(b) { b -= 1; }
    text[..b].chars().count()
}

fn run(lang: &str, text: &str) -> Result<Value, String> {
    let tokenizer_bytes = std::fs::read("/data/tokenizer.bin")
        .map_err(|e| format!("reading tokenizer.bin for '{lang}': {e}"))?;
    let rules_bytes = std::fs::read("/data/rules.bin")
        .map_err(|e| format!("reading rules.bin for '{lang}': {e}"))?;
    let tokenizer = Tokenizer::from_reader(std::io::Cursor::new(tokenizer_bytes))
        .map_err(|e| format!("loading tokenizer for '{lang}': {e}"))?;
    let rules = Rules::from_reader(std::io::Cursor::new(rules_bytes))
        .map_err(|e| format!("loading rules for '{lang}': {e}"))?;

    let suggestions = rules.suggest(text, &tokenizer);
    let mut lints: Vec<Value> = Vec::new();
    for s in suggestions {
        let start_b = s.span().byte().start.min(text.len());
        let end_b = s.span().byte().end.min(text.len()).max(start_b);
        let problem = text.get(start_b..end_b).unwrap_or("");
        lints.push(json!({
            "message": s.message(),
            "kind": "Grammar",
            "problem_text": problem,
            "suggestions": s.replacements().iter().cloned().collect::<Vec<_>>(),
            "start": byte_to_char_index(text, start_b),
            "end": byte_to_char_index(text, end_b),
            "code": s.source(),
        }));
    }
    Ok(json!({
        "status": "complete",
        "error": Value::Null,
        "lints": lints,
        "count": lints.len(),
    }))
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut lang = "en".to_string();
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--lang" && i + 1 < args.len() {
            lang = args[i + 1].clone();
            i += 2;
        } else {
            i += 1;
        }
    }
    let mut text = String::new();
    if std::io::stdin().read_to_string(&mut text).is_err() {
        eprintln!("languagetool-wasi-scan: cannot read stdin");
        std::process::exit(1);
    }
    match run(&lang, &text) {
        Ok(value) => println!("{}", serde_json::to_string(&value).unwrap_or_else(|_| "{}".into())),
        Err(e) => {
            eprintln!("languagetool-wasi-scan: {e}");
            std::process::exit(1);
        }
    }
}
