#[path = "../../replicant-client/src/engine/mod.rs"]
pub mod engine;
#[cfg(feature = "store")]
#[path = "../../replicant-client/src/store/mod.rs"]
pub mod store;

#[cfg(feature = "store")]
#[no_mangle]
pub extern "C" fn spike_roundtrip(path: *const std::ffi::c_char) -> i64 {
    let path = unsafe { std::ffi::CStr::from_ptr(path) }.to_string_lossy().into_owned();
    let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
    rt.block_on(async {
        let store = match store::Store::open(std::path::Path::new(&path)).await {
            Ok(s) => s,
            Err(e) => { eprintln!("open failed: {e}"); return -1; }
        };
        store.ensure_user_config("wss://example").await.unwrap();
        store.create_document(None, serde_json::json!({"name": "from c++"})).await.unwrap();
        let n = store.count_documents().await.unwrap() as i64;
        store.close().await;
        n
    })
}

#[no_mangle]
pub extern "C" fn spike_engine_hash() -> u32 {
    engine::hash::content_hash(&serde_json::json!({"a": 1})).len() as u32
}

// SQLite omits load_extension on WASI but sqlx-sqlite references it unconditionally.
#[cfg(all(feature = "store", target_os = "wasi"))]
#[no_mangle]
pub extern "C" fn sqlite3_load_extension(
    _db: *mut std::ffi::c_void, _file: *const std::ffi::c_char,
    _proc: *const std::ffi::c_char, _err: *mut *mut std::ffi::c_char,
) -> std::ffi::c_int { 1 }
