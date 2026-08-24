//! Public-API conformance checks against the MCP GUI Bridge Protocol §11,
//! exercising the crate as an external consumer would (state + snapshot).

use purview::{Block, Field, GuiBridge, Projection, Severity};

#[test]
fn modal_chain_leaves_only_the_top_operable() {
    let (_bridge, app) = GuiBridge::headless().build();
    let b = app.open("B");
    let d1 = b.open_modal("D1");
    let d2 = d1.open_modal("D2");

    // Chain B -> D1 -> D2: only D2 is operable.
    assert!(d2.is_operable());
    assert!(!d1.is_operable());
    assert!(!b.is_operable());
}

#[test]
fn independent_windows_and_chains_coexist() {
    let (_bridge, app) = GuiBridge::headless().build();
    let a = app.open("A");
    let c = app.open("C");
    let b = app.open("B");
    let d = b.open_modal("D");

    assert!(a.is_operable());
    assert!(c.is_operable());
    assert!(d.is_operable());
    assert!(!b.is_operable());
}

#[test]
fn win_ids_are_name_safe() {
    let (_bridge, app) = GuiBridge::headless().build();
    let w = app.open("Some Title With Spaces 中文");
    assert!(
        w.id()
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    );
}

#[test]
fn ownership_topology_is_reported() {
    let (_bridge, app) = GuiBridge::headless().build();
    let b = app.open("B");
    let d = b.open_modal("D");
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
    let (_bridge, app) = GuiBridge::headless().build();
    let win = app.open("Login");
    win.blocks()
        .fields([Field::sensitive("password"), Field::masked("token", "••ab")]);
    let json = serde_json::to_string(&app.snapshot()).expect("serialize");
    assert!(json.contains("\"sensitive\":true"));
    assert!(json.contains("••••••"));
    assert!(!json.contains("hunter2"));
}

#[test]
fn truncated_blocks_carry_offset_and_total() {
    let (_bridge, app) = GuiBridge::headless().build();
    let win = app.open("Big");
    win.blocks()
        .table_truncated(["Name"], [["Alice"], ["Bob"]], 0, 5000);
    win.blocks().list_truncated(["step one"], true, 10, 200);
    let json = serde_json::to_string(&app.snapshot()).expect("serialize");
    // §9 truncation metadata is present on both blocks.
    assert!(json.contains("\"total\":5000"));
    assert!(json.contains("\"total\":200"));
    assert!(json.contains("\"offset\":10"));
    // An ordered truncated list still reports `ordered: true`.
    assert!(json.contains("\"ordered\":true"));
}

#[test]
fn untruncated_list_omits_ordered_and_truncation_fields() {
    let (_bridge, app) = GuiBridge::headless().build();
    let win = app.open("Plain");
    win.blocks().list(["a", "b"]);
    let json = serde_json::to_string(&app.snapshot()).expect("serialize");
    assert!(!json.contains("\"ordered\""));
    assert!(!json.contains("\"offset\""));
    assert!(!json.contains("\"total\""));
}

#[test]
fn media_block_carries_source_and_alt() {
    let (_bridge, app) = GuiBridge::headless().build();
    let win = app.open("Chart");
    let m = win
        .blocks()
        .media("image/png", "https://example.com/q1.png");
    m.set_alt("Bar chart of Q1 revenue");
    let json = serde_json::to_string(&app.snapshot()).expect("serialize");
    assert!(json.contains("\"type\":\"media\""));
    assert!(json.contains("\"mimeType\":\"image/png\""));
    assert!(json.contains("https://example.com/q1.png"));
    assert!(json.contains("Bar chart of Q1 revenue"));
}

#[test]
fn table_and_list_support_incremental_edits() {
    let (_bridge, app) = GuiBridge::headless().build();
    let win = app.open("Data");
    let table = win
        .blocks()
        .table(["Item", "Qty"], [["A", "1"], ["B", "2"]]);
    table.set_cell(0, 1, "9");
    table.remove_row(1);
    table.set_truncation(0, 500);
    let list = win.blocks().list(["x", "y", "z"]);
    list.set_item(0, "X");
    list.remove_item(2);

    let json = serde_json::to_string(&app.snapshot()).unwrap();
    assert!(json.contains("\"9\"")); // cell edited
    assert!(!json.contains("\"B\"")); // row removed
    assert!(json.contains("\"total\":500")); // truncation set
    assert!(json.contains("\"X\"")); // item edited
    assert!(!json.contains("\"z\"")); // item removed

    table.clear_rows();
    list.clear_items();
    let json = serde_json::to_string(&app.snapshot()).unwrap();
    assert!(!json.contains("\"9\""));
    assert!(!json.contains("\"X\""));
}

#[test]
fn bulk_replace_is_one_version_bump() {
    let (_bridge, app) = GuiBridge::headless().build();
    let win = app.open("Data");
    let table = win.blocks().table(["Item"], [["A"], ["B"]]);
    let list = win.blocks().list(["x", "y"]);

    let before = version_of(&app);
    table.set_rows([["C"], ["D"], ["E"]]);
    list.set_all(["p", "q"]);
    // Two writes, two bumps — a whole collection costs the same as a cell.
    assert_eq!(version_of(&app), before + 2);

    let json = serde_json::to_string(&app.snapshot()).unwrap();
    assert!(json.contains("\"C\"") && json.contains("\"E\""));
    assert!(!json.contains("\"A\"")); // old rows gone
    assert!(json.contains("\"q\"") && !json.contains("\"x\""));

    // An identical write changes nothing, so it bumps nothing.
    let steady = version_of(&app);
    table.set_rows([["C"], ["D"], ["E"]]);
    list.set_all(["p", "q"]);
    assert_eq!(version_of(&app), steady);

    // Emptying is the same operation, and columns survive it.
    table.set_rows(Vec::<Vec<String>>::new());
    let json = serde_json::to_string(&app.snapshot()).unwrap();
    assert!(!json.contains("\"C\""));
    assert!(json.contains("\"Item\""));
}

#[test]
fn replacing_a_block_with_an_equal_one_is_a_no_op() {
    let (_bridge, app) = GuiBridge::headless().build();
    let win = app.open("Doc");
    let body = win.blocks().text("hello");
    let badge = win.blocks().media("image/png", "https://example.com/a.png");

    // Replacing a whole block follows the same rule as writing one field: only
    // a real change bumps the version. Without it every repaint that rewrote
    // the same text would invalidate the agent's `expectedVersion`.
    let steady = version_of(&app);
    body.set("hello");
    badge.set("image/png", "https://example.com/a.png");
    assert_eq!(version_of(&app), steady);

    body.set("goodbye");
    assert_eq!(version_of(&app), steady + 1);
}

#[test]
fn a_whole_projection_is_one_write() {
    let (_bridge, app) = GuiBridge::headless().build();
    let win = app.open("Transfer");

    // Summary, three fields and a notice all change together. Patched one
    // handle at a time this cost five bumps and left four intermediate states
    // an agent could read; as a description it is one write.
    let before = version_of(&app);
    win.set_projection(
        Projection::new()
            .summary("Ready")
            .block(Block::fields([
                ("Recipient", "Alice"),
                ("Amount", "$100"),
                ("Account", "1234"),
            ]))
            .block(Block::notice(Severity::Success, "Ready to submit")),
    );
    assert_eq!(version_of(&app), before + 1);

    // Describing the same window again says nothing new, so it says nothing.
    let steady = version_of(&app);
    win.set_projection(
        Projection::new()
            .summary("Ready")
            .block(Block::fields([
                ("Recipient", "Alice"),
                ("Amount", "$100"),
                ("Account", "1234"),
            ]))
            .block(Block::notice(Severity::Success, "Ready to submit")),
    );
    assert_eq!(version_of(&app), steady);

    // A projection is the whole description: an unmentioned summary is gone.
    win.set_projection(Projection::new().block(Block::text("bare")));
    let snap = app.snapshot();
    assert!(snap.windows[0].summary.is_none());
}

#[test]
fn a_projection_and_a_block_handle_can_share_a_window() {
    let (_bridge, app) = GuiBridge::headless().build();
    let win = app.open("Mixed");

    // The imperative layer still owns whatever it created: a projection
    // replaces the blocks, and a handle to one of the replaced slots keeps
    // addressing that slot as long as its kind survived.
    let fields = win.blocks().fields([("Count", 0)]);
    win.set_projection(Projection::new().block(Block::fields([("Count", 1)])));
    fields.set("Count", 2);

    let json = serde_json::to_string(&app.snapshot()).unwrap();
    assert!(json.contains("\"Count\""));
    assert!(json.contains("2"));
}

/// The single window's current `version`.
fn version_of(app: &purview::AppHandle) -> i64 {
    app.snapshot().windows[0].version
}

#[test]
fn fields_remove_and_sensitive_toggle() {
    let (_bridge, app) = GuiBridge::headless().build();
    let win = app.open("Form");
    let form = win
        .blocks()
        .fields([("Name", "Alice"), ("Token", "secret123")]);
    form.set_sensitive("Token", true);
    form.remove_field("Name");
    let json = serde_json::to_string(&app.snapshot()).unwrap();
    assert!(!json.contains("Alice")); // field removed
    assert!(!json.contains("secret123")); // redacted, plaintext gone
    assert!(json.contains("••••••"));
    assert!(json.contains("\"sensitive\":true"));
}

#[test]
fn empty_when_no_windows() {
    let (_bridge, app) = GuiBridge::headless().build();
    let snap = app.snapshot();
    assert!(snap.operable_window_ids.is_empty());
    assert!(snap.windows.is_empty());
}
