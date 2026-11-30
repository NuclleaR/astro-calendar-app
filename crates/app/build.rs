//! Rebuilds the app when a translation file changes; `rust_i18n::i18n!` reads them at compile
//! time but Cargo does not track them on its own.

fn main() {
    println!("cargo:rerun-if-changed=locales");
}
