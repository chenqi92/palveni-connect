//! Generates Kotlin (and other language) bindings for the embedded node:
//! `uniffi-bindgen generate --library <lib> --language kotlin --out-dir <dir>`.

fn main() {
    uniffi::uniffi_bindgen_main();
}
