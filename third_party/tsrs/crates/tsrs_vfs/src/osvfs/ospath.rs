// The ospath_wasip1.go variant is not ported: tsrs's WebAssembly build reads files through host imports
// (crates/tsrs_wasm), so osvfs never resolves paths through a WASI runtime.

/// Go `fromOSPath`: converts a path the OS resolved from `original` back to a compiler path.
pub fn from_os_path(path: String, _original: &str) -> String {
    path
}
