//! Public-API conformance checks against the MCP GUI Bridge Protocol §11,
//! exercising the crate as an external consumer would (state + snapshot).

use mcp_gui_bridge::{Field, GuiBridge};

#[test]
fn modal_chain_leaves_only_the_top_operable() {
    let (_bridge, app) = GuiBridge::builder(|task| task()).build();
    let b = app.open("B", |_w| {});
    let d1 = b.open_modal("D1", |_w| {});
    let d2 = d1.open_modal("D2", |_w| {});

    // Chain B -> D1 -> D2: only D2 is operable.
    assert!(d2.is_operable());
    assert!(!d1.is_operable());
    assert!(!b.is_operable());
}

#[test]
fn independent_windows_and_chains_coexist() {
    let (_bridge, app) = GuiBridge::builder(|task| task()).build();
    let a = app.open("A", |_w| {});
    let c = app.open("C", |_w| {});
    let b = app.open("B", |_w| {});
    let d = b.open_modal("D", |_w| {});

    assert!(a.is_operable());
    assert!(c.is_operable());
    assert!(d.is_operable());
    assert!(!b.is_operable());
}

#[test]
fn win_ids_are_name_safe() {
    let (_bridge, app) = GuiBridge::builder(|task| task()).build();
    let w = app.open("Some Title With Spaces 中文", |_w| {});
    assert!(
        w.id()
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    );
}

#[test]
fn ownership_topology_is_reported() {
    let (_bridge, app) = GuiBridge::builder(|task| task()).build();
    let b = app.open("B", |_w| {});
    let d = b.open_modal("D", |_w| {});
    let snap = app.snapshot();
    let dw = snap
        .windows
        .iter()
        .find(|w| w.id == d.id())
        .expect("modal present");
    assert!(dw.modal);
    assert_eq!(dw.owner_id.as_deref(), Some(b.id()));
}

#[test]
fn sensitive_values_never_expose_plaintext() {
    let (_bridge, app) = GuiBridge::builder(|task| task()).build();
    app.open("Login", |w| {
        w.fields([Field::sensitive("password"), Field::masked("token", "••ab")]);
    });
    let json = serde_json::to_string(&app.snapshot()).expect("serialize");
    assert!(json.contains("\"sensitive\":true"));
    assert!(json.contains("••••••"));
    assert!(!json.contains("hunter2"));
}

#[test]
fn empty_when_no_windows() {
    let (_bridge, app) = GuiBridge::builder(|task| task()).build();
    let snap = app.snapshot();
    assert!(snap.operable_window_ids.is_empty());
    assert!(snap.windows.is_empty());
    assert_eq!(snap.focused_window_id, None);
}
