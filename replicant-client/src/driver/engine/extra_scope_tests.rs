use std::path::Path;
use std::time::Duration;

use serde_json::json;
use tokio::sync::mpsc;
use uuid::Uuid;

use super::{Command, Engine, EngineEvent};
use crate::driver::test_server::ScriptedServer;
use crate::driver::test_support::{config, credentials, eventually, jump, seeded_db, wait_for};
use crate::engine::machine::{ConnectionView, HaltReason, Lifecycle};
use crate::engine::types::{SCOPE_CURATED, SCOPE_OWN};
use crate::store::test_support::{count, snapshot, ME};

const TEMPLATE: &str = "collection:added:{user_id}";

fn added_scope() -> String {
    format!("collection:added:{ME}")
}

async fn start(
    server: &ScriptedServer,
    path: &Path,
) -> (Engine, mpsc::UnboundedReceiver<EngineEvent>) {
    let (events_tx, events) = mpsc::unbounded_channel();
    let mut config = config(&server.url, credentials("k1"));
    config.extra_scope_templates = vec![TEMPLATE.into()];
    let engine = Engine::start(path, config, events_tx).await.unwrap();
    (engine, events)
}

async fn sync_completed(events: &mut mpsc::UnboundedReceiver<EngineEvent>) {
    wait_for(events, "SyncCompleted", |event| {
        *event == EngineEvent::Lifecycle(Lifecycle::SyncCompleted)
    })
    .await;
}

/// The connection of every feed or snapshot request for `scope`, in order.
fn requests_for(server: &ScriptedServer, scope: &str) -> Vec<usize> {
    server
        .frames()
        .iter()
        .filter(|frame| {
            matches!(frame.event.as_str(), "get_changes_since" | "get_snapshot")
                && frame.payload["scope"] == scope
        })
        .map(|frame| frame.connection)
        .collect()
}

/// The connections that requested `scope`, each once.
fn connections_requesting(server: &ScriptedServer, scope: &str) -> Vec<usize> {
    let mut connections = requests_for(server, scope);
    connections.dedup();
    connections
}

async fn own_push_arrives(engine: &Engine, server: &ScriptedServer, doc_id: Uuid) {
    let store = engine.store();
    server.put_doc(doc_id, json!({"title": "Mine"}));
    eventually("the own push arrives", || async {
        snapshot(&store, doc_id).await.exists
    })
    .await;
}

#[tokio::test]
async fn a_templated_scope_is_fetched_for_the_joined_user() {
    let server = ScriptedServer::start(ME).await;
    let shared = Uuid::from_u128(0xA1);
    server.put_scoped_doc(&added_scope(), shared, json!({"title": "Shared"}));
    let (_dir, path) = seeded_db(ME, true).await;
    let (engine, mut events) = start(&server, &path).await;
    sync_completed(&mut events).await;

    let doc = engine
        .store()
        .get_document(shared)
        .await
        .unwrap()
        .expect("the added document arrived");
    assert_eq!(
        serde_json::to_value(&doc).unwrap()["scopes"],
        json!([added_scope()])
    );
    assert_eq!(connections_requesting(&server, &added_scope()), vec![0]);
    assert_eq!(connections_requesting(&server, SCOPE_CURATED), vec![0]);
    own_push_arrives(&engine, &server, Uuid::from_u128(0xA2)).await;
    engine.stop().await;
}

#[tokio::test]
async fn a_forbidden_templated_scope_is_dropped_until_the_next_join() {
    let server = ScriptedServer::start(ME).await;
    server.forbid_scope(&added_scope());
    let (_dir, path) = seeded_db(ME, true).await;
    let (engine, mut events) = start(&server, &path).await;
    let forbidden = EngineEvent::Lifecycle(Lifecycle::SyncError {
        code: "subscription_forbidden".into(),
        scope: Some(added_scope()),
        doc_id: None,
        fatal: false,
    });
    wait_for(&mut events, "the refusal", |event| *event == forbidden).await;
    sync_completed(&mut events).await;
    own_push_arrives(&engine, &server, Uuid::from_u128(0xB1)).await;
    assert_eq!(requests_for(&server, &added_scope()), vec![0]);
    assert_eq!(connections_requesting(&server, SCOPE_CURATED), vec![0]);
    let rows = format!(
        "SELECT COUNT(*) FROM subscriptions WHERE scope = '{}'",
        added_scope()
    );
    assert_eq!(count(&engine.store(), &rows).await, 0);

    server.drop_connections();
    wait_for(&mut events, "ConnectionLost", |event| {
        *event == EngineEvent::Lifecycle(Lifecycle::ConnectionLost)
    })
    .await;
    jump(Duration::from_millis(2100)).await;
    wait_for(&mut events, "the refusal after the next join", |event| {
        *event == forbidden
    })
    .await;
    sync_completed(&mut events).await;
    own_push_arrives(&engine, &server, Uuid::from_u128(0xB2)).await;
    assert_eq!(requests_for(&server, &added_scope()), vec![0, 1]);
    engine.stop().await;
}

#[tokio::test]
async fn nothing_is_subscribed_from_a_template_before_the_first_join() {
    let server = ScriptedServer::start(ME).await;
    server.reject_join("server_busy");
    let shared = Uuid::from_u128(0xC1);
    server.put_scoped_doc(&added_scope(), shared, json!({"title": "Shared"}));
    let (_dir, path) = seeded_db(Uuid::from_u128(0x1), false).await;
    let (engine, mut events) = start(&server, &path).await;
    eventually("the join is refused", || async {
        engine.state().connection == ConnectionView::Halted(HaltReason::Other("server_busy".into()))
    })
    .await;
    assert!(requests_for(&server, &added_scope()).is_empty());
    assert_eq!(
        count(
            &engine.store(),
            "SELECT COUNT(*) FROM subscriptions WHERE scope LIKE 'collection:added:%'"
        )
        .await,
        0
    );

    server.accept_joins();
    assert!(engine.command(Command::Reconnect));
    jump(Duration::from_millis(1100)).await;
    sync_completed(&mut events).await;
    assert!(engine.store().get_document(shared).await.unwrap().is_some());
    assert_eq!(connections_requesting(&server, &added_scope()), vec![1]);
    assert_eq!(connections_requesting(&server, SCOPE_OWN), vec![1]);
    assert_eq!(server.stats.upgrades(), 2);
    engine.stop().await;
}
