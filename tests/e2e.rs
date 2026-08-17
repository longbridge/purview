//! In-process client<->server integration tests using only the public API: a
//! real rmcp client drives the server over an in-memory duplex transport,
//! exercising `initialize`, `resources/list`, `resources/read`, `tools/list`,
//! `tools/call`, and the `resources/updated` / `tools/list_changed`
//! notifications end to end.

use std::time::Duration;

use mcp_gui_bridge::{ActionError, AppHandle, GuiBridge, NoArgs, on_ui};
use rmcp::{
    ClientHandler, ServiceExt,
    model::{
        CallToolRequestParams, ReadResourceRequestParams, ReadResourceResult, ResourceContents,
        ResourceUpdatedNotificationParam,
    },
    service::{NotificationContext, RoleClient},
};
use tokio::{
    io::{DuplexStream, ReadHalf, WriteHalf},
    sync::mpsc::{UnboundedSender, unbounded_channel},
};

/// Serve `bridge` on one end of an in-memory duplex and return the other end as
/// a client transport tuple.
fn spawn_server(bridge: GuiBridge) -> (ReadHalf<DuplexStream>, WriteHalf<DuplexStream>) {
    let (server_end, client_end) = tokio::io::duplex(64 * 1024);
    let (sr, sw) = tokio::io::split(server_end);
    let (cr, cw) = tokio::io::split(client_end);
    tokio::spawn(async move {
        let _ = bridge.serve((sr, sw)).await;
    });
    (cr, cw)
}

fn read_snapshot(result: &ReadResourceResult) -> serde_json::Value {
    let text = match &result.contents[0] {
        ResourceContents::TextResourceContents {
            text, mime_type, ..
        } => {
            assert_eq!(mime_type.as_deref(), Some("application/json"));
            text.clone()
        }
        other => panic!("expected text contents, got {other:?}"),
    };
    serde_json::from_str(&text).expect("snapshot json")
}

fn operable_ids(snapshot: &serde_json::Value) -> Vec<String> {
    snapshot["operableWindowIds"]
        .as_array()
        .expect("operableWindowIds array")
        .iter()
        .map(|v| v.as_str().expect("string id").to_string())
        .collect()
}

#[tokio::test]
async fn end_to_end_round_trip() {
    let (bridge, app) = GuiBridge::builder(|task| task()).build();
    let order = app.open("Order", |w| {
        let win = w.window();
        w.action("submit", "Submit")
            .destructive()
            .on(on_ui(move |_p: NoArgs| {
                win.open_modal("Confirm", |_d| {});
                Ok::<_, ActionError>("submitted")
            }));
    });
    let _report = app.open("Report", |_w| {});
    let order_id = order.id().to_string();

    let (cr, cw) = spawn_server(bridge);
    let client = ().serve((cr, cw)).await.expect("client initialize");

    // resources/list: exactly one resource.
    let resources = client.list_resources(None).await.expect("list_resources");
    assert_eq!(resources.resources.len(), 1);
    assert_eq!(resources.resources[0].uri, "app://windows");

    // resources/read: parse the snapshot, order is operable.
    let read = client
        .read_resource(ReadResourceRequestParams::new("app://windows"))
        .await
        .expect("read_resource");
    assert!(operable_ids(&read_snapshot(&read)).contains(&order_id));

    // tools/list: the submit tool exists and every tool has an outputSchema.
    let tools = client.list_tools(None).await.expect("list_tools");
    assert!(
        tools
            .tools
            .iter()
            .any(|t| t.name == format!("{order_id}__submit"))
    );
    assert!(tools.tools.iter().all(|t| t.output_schema.is_some()));

    // tools/call: submit opens a modal; openedWindowIds is filled automatically.
    let call = client
        .call_tool(CallToolRequestParams::new(format!("{order_id}__submit")))
        .await
        .expect("call_tool");
    assert_ne!(call.is_error, Some(true));
    let structured = call.structured_content.expect("structured content");
    assert_eq!(
        structured["openedWindowIds"]
            .as_array()
            .expect("openedWindowIds")
            .len(),
        1
    );

    // Re-read: the order collapsed out of the operable set behind its modal.
    let read2 = client
        .read_resource(ReadResourceRequestParams::new("app://windows"))
        .await
        .expect("read_resource 2");
    assert!(!operable_ids(&read_snapshot(&read2)).contains(&order_id));

    let _ = client.cancel().await;
}

#[derive(Clone)]
enum Note {
    ResourceUpdated,
    ToolsChanged,
}

#[derive(Clone)]
struct Recorder {
    tx: UnboundedSender<Note>,
}

impl ClientHandler for Recorder {
    async fn on_resource_updated(
        &self,
        _params: ResourceUpdatedNotificationParam,
        _context: NotificationContext<RoleClient>,
    ) {
        let _ = self.tx.send(Note::ResourceUpdated);
    }

    async fn on_tool_list_changed(&self, _context: NotificationContext<RoleClient>) {
        let _ = self.tx.send(Note::ToolsChanged);
    }
}

#[tokio::test]
async fn end_to_end_notifications() {
    let (bridge, app) = GuiBridge::builder(|task| task()).build();
    let _first = app.open("First", |_w| {});

    let (cr, cw) = spawn_server(bridge);
    let (tx, mut rx) = unbounded_channel();
    let client = Recorder { tx }.serve((cr, cw)).await.expect("client init");

    // One round-trip guarantees the server has processed `initialized` and
    // registered this peer before we mutate (otherwise the broadcast races the
    // registration).
    let _ = client.list_resources(None).await.expect("warm-up");

    // A GUI-side change that alters the operable set (a new operable window with
    // an action) must broadcast both resources/updated and tools/list_changed.
    open_second(&app);

    let mut saw_resource = false;
    let mut saw_tools = false;
    while let Ok(Some(note)) = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await {
        match note {
            Note::ResourceUpdated => saw_resource = true,
            Note::ToolsChanged => saw_tools = true,
        }
        if saw_resource && saw_tools {
            break;
        }
    }
    assert!(saw_resource, "expected a resources/updated notification");
    assert!(saw_tools, "expected a tools/list_changed notification");

    let _ = client.cancel().await;
}

fn open_second(app: &AppHandle) {
    app.open("Second", |w| {
        w.action("go", "Go")
            .on(on_ui(|_p: NoArgs| Ok::<_, ActionError>("ok")));
    });
}
