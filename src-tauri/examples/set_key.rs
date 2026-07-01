//! Dev helper: store the LLM API key in the OS keychain using the SAME entry
//! the app reads (service `app.attest.desktop`, account `llm_api_key`).
//!
//! Reads the key from STDIN so it never appears in process args or logs:
//!   printf '%s' "$KEY" | cargo run --example set_key
//!
//! This is only for testing without clicking through Settings; it stores nothing
//! on disk in plaintext.

use keyring::Entry;
use std::io::Read;

fn main() {
    let mut key = String::new();
    std::io::stdin()
        .read_to_string(&mut key)
        .expect("failed to read key from stdin");
    let key = key.trim();
    assert!(!key.is_empty(), "no key provided on stdin");

    let entry = Entry::new("app.attest.desktop", "llm_api_key").expect("keyring entry");
    entry
        .set_password(key)
        .expect("failed to store key in keychain");

    // Never print the key itself.
    println!("Stored a {}-char API key in the OS keychain.", key.len());
}
