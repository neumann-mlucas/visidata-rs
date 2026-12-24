//! Emscripten's options for the `vdrs` binary. They are here and not in
//! RUSTFLAGS because a dependency also links a library, which has none of
//! these exports.

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    for arg in [
        "-sEXPORTED_FUNCTIONS=_main,_demo_open,_demo_keys,_demo_type",
        "-sEXPORTED_RUNTIME_METHODS=FS,ccall",
        "-sFORCE_FILESYSTEM=1",
        "-sALLOW_MEMORY_GROWTH=1",
        "-sSTACK_SIZE=4MB",
        "-sENVIRONMENT=worker,node",
        "-sMODULARIZE=1",
        "-sEXPORT_NAME=createVdrs",
    ] {
        println!("cargo::rustc-link-arg-bins={arg}");
    }
}
