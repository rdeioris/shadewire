//! The front ends recurse along the graph and run on a thread with a large stack where they can make one; wasm has
//! no threads, so they run on the main stack: make it as large as theirs would be.
fn main() {
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32") {
        println!("cargo:rustc-link-arg-cdylib=-zstack-size={}", 16 * 1024 * 1024);
    }
}
