use std::path::Path;
use wasm_scratch::store::Store;

fn main() {
    let rt = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
    rt.block_on(async {
        let path = std::env::args().nth(1).unwrap_or_else(|| "spike.sqlite3".into());
        let store = Store::open(Path::new(&path)).await.expect("open");
        store.ensure_user_config("wss://example").await.expect("user config");
        let id = store.create_document(None, serde_json::json!({"name": "wasm doc"})).await.expect("create");
        let doc = store.get_document(id).await.expect("get").expect("doc exists");
        println!("roundtrip ok: {} {}", doc.id, doc.content);
        println!("count = {}", store.count_documents().await.unwrap());
        store.close().await;
    });
}
