//! The rmcp [`ServerHandler`] implementation: dynamic `tools/list` /
//! `tools/call` and the single `app://windows` resource (§12).

use std::{cell::RefCell, sync::Arc};

use rmcp::{
    ErrorData, ServerHandler,
    model::{
        CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, ListResourcesResult,
        ListToolsResult, PaginatedRequestParams, ReadResourceRequestParams, ReadResourceResponse,
        ReadResourceResult, Resource, ResourceContents, ServerCapabilities, ServerInfo,
        SubscribeRequestParams, Tool, ToolAnnotations, UnsubscribeRequestParams,
    },
    service::{NotificationContext, RequestContext, RoleServer},
};
use serde_json::{Map, Value};

use crate::{
    action::{
        Annotations, HandlerFuture, HookFuture, build_output_schema, empty_object_schema,
        inject_expected_version,
    },
    error::ActionError,
    handle::{Inner, OPENED},
    model::Outcome,
    notify::WINDOWS_URI,
};

/// The rmcp server handler; wraps the shared core.
#[derive(Clone)]
pub(crate) struct GuiBridgeServer {
    pub inner: Arc<Inner>,
}

enum Callable {
    Handler(HandlerFuture),
    Close(HookFuture),
    Focus(HookFuture),
}

impl GuiBridgeServer {
    /// Resolve and invoke an action, returning the protocol-level outcome.
    async fn dispatch(
        &self,
        win_id: &str,
        action: &str,
        mut args: Map<String, Value>,
    ) -> Result<Outcome, ActionError> {
        let expected = args.remove("expectedVersion").and_then(|v| v.as_i64());
        let args = Value::Object(args);

        let callable = {
            let st = self.inner.state.lock().expect("state mutex poisoned");
            if !st.windows.contains_key(win_id) {
                return Err(ActionError::window_not_found());
            }
            if !st.operable().iter().any(|id| id == win_id) {
                return Err(ActionError::blocked_by_modal());
            }
            // Just checked containment above.
            let w = st.windows.get(win_id).expect("window present");
            if let Some(ev) = expected
                && ev != w.version
            {
                return Err(ActionError::stale_state(w.version));
            }
            match w.actions.get(action) {
                Some(a) if a.available => Callable::Handler((a.handler)(args)),
                Some(_) => return Err(ActionError::action_not_available()),
                None => match action {
                    "close" => match &w.on_close {
                        Some(hook) => Callable::Close(hook()),
                        None => return Err(ActionError::action_not_available()),
                    },
                    "focus" => match &w.on_focus {
                        Some(hook) => Callable::Focus(hook()),
                        None => return Err(ActionError::action_not_available()),
                    },
                    _ => return Err(ActionError::action_not_available()),
                },
            }
        };

        match callable {
            Callable::Handler(fut) => fut.await,
            Callable::Close(hook) => {
                hook.await;
                self.inner.mutate_close(win_id);
                Ok(Outcome::message("closed"))
            }
            Callable::Focus(hook) => {
                hook.await;
                self.inner.mutate_focus(win_id);
                Ok(Outcome::message("focused"))
            }
        }
    }

    fn tool_error(err: &ActionError) -> CallToolResult {
        let mut r = CallToolResult::error(vec![ContentBlock::text(err.message.clone())]);
        r.structured_content = Some(err.to_structured());
        r
    }

    fn tool_success(outcome: &Outcome) -> CallToolResult {
        let mut r = CallToolResult::success(vec![ContentBlock::text(outcome.text_mirror())]);
        r.structured_content = Some(outcome.to_structured());
        r
    }

    /// Run a tool by full name (`{winId}__{action}`) and return the wrapped
    /// result. Serializes operations, tracks `openedWindowIds`, and maps errors
    /// to `isError` (§10.1 / §5.4 / §7). No `RequestContext` required.
    pub(crate) async fn run_tool(&self, name: &str, args: Map<String, Value>) -> CallToolResult {
        let Some((win_id, action)) = name.split_once("__") else {
            return Self::tool_error(&ActionError::window_not_found());
        };
        let win_id = win_id.to_string();
        let action = action.to_string();

        // Serialize operations (§10.1); held for the whole tool call.
        let _op = self.inner.op_lock.lock().await;

        let (result, opened) = OPENED
            .scope(RefCell::new(Vec::new()), async {
                let r = self.dispatch(&win_id, &action, args).await;
                let opened = OPENED.with(|c| c.borrow().clone());
                (r, opened)
            })
            .await;

        match result {
            Ok(mut outcome) => {
                if outcome.opened_window_ids.is_empty() {
                    outcome.opened_window_ids = opened;
                }
                Self::tool_success(&outcome)
            }
            Err(err) => Self::tool_error(&err),
        }
    }

    /// The full tool names currently exposed by `tools/list` (for tests).
    #[cfg(test)]
    pub(crate) fn tool_names(&self) -> Vec<String> {
        let st = self.inner.state.lock().expect("state mutex poisoned");
        let mut names = Vec::new();
        for win_id in st.operable() {
            let Some(w) = st.windows.get(&win_id) else {
                continue;
            };
            for a in w.actions.values() {
                if a.available {
                    names.push(format!("{win_id}__{}", a.name));
                }
            }
            if w.on_focus.is_some() && !w.actions.contains_key("focus") {
                names.push(format!("{win_id}__focus"));
            }
            if w.on_close.is_some() && !w.actions.contains_key("close") {
                names.push(format!("{win_id}__close"));
            }
        }
        names
    }
}

fn make_tool(
    win_id: &str,
    name: &str,
    title: &str,
    description: Option<&str>,
    mut input_schema: Map<String, Value>,
    output_schema: Map<String, Value>,
    ann: &Annotations,
) -> Tool {
    inject_expected_version(&mut input_schema);
    let full_name = format!("{win_id}__{name}");
    let mut tool = Tool::new(
        full_name,
        description.unwrap_or(title).to_string(),
        Arc::new(input_schema),
    );
    tool = tool.with_title(title.to_string());
    tool = tool.with_raw_output_schema(Arc::new(output_schema));
    if !ann.is_empty() {
        let mut a = ToolAnnotations::new();
        if let Some(b) = ann.read_only {
            a = a.read_only(b);
        }
        if let Some(b) = ann.destructive {
            a = a.destructive(b);
        }
        if let Some(b) = ann.idempotent {
            a = a.idempotent(b);
        }
        if let Some(b) = ann.open_world {
            a = a.open_world(b);
        }
        tool = tool.with_annotations(a);
    }
    tool
}

impl ServerHandler for GuiBridgeServer {
    fn get_info(&self) -> ServerInfo {
        let capabilities = ServerCapabilities::builder()
            .enable_tools()
            .enable_tool_list_changed()
            .enable_resources()
            .enable_resources_subscribe()
            .build();
        let mut info = ServerInfo::default();
        info.capabilities = capabilities;
        info.instructions = Some(self.inner.instructions.clone());
        info
    }

    async fn list_resources(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListResourcesResult, ErrorData> {
        let resource = Resource::new(WINDOWS_URI, "windows")
            .with_description("All windows: topology, operability, and inlined content.");
        Ok(ListResourcesResult::with_all_items(vec![resource]))
    }

    async fn read_resource(
        &self,
        request: ReadResourceRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<ReadResourceResponse, ErrorData> {
        if request.uri != WINDOWS_URI {
            return Err(ErrorData::resource_not_found(
                format!("unknown resource: {}", request.uri),
                None,
            ));
        }
        let snapshot = self
            .inner
            .state
            .lock()
            .expect("state mutex poisoned")
            .snapshot();
        let text = serde_json::to_string(&snapshot)
            .map_err(|e| ErrorData::internal_error(e.to_string(), None))?;
        let contents = ResourceContents::TextResourceContents {
            uri: WINDOWS_URI.to_string(),
            mime_type: Some("application/json".to_string()),
            text,
            meta: None,
        };
        Ok(ReadResourceResult::new(vec![contents]).into())
    }

    #[allow(deprecated)]
    async fn subscribe(
        &self,
        _request: SubscribeRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        Ok(())
    }

    #[allow(deprecated)]
    async fn unsubscribe(
        &self,
        _request: UnsubscribeRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<(), ErrorData> {
        Ok(())
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, ErrorData> {
        let st = self.inner.state.lock().expect("state mutex poisoned");
        let operable = st.operable();
        let mut tools = Vec::new();
        for win_id in &operable {
            let Some(w) = st.windows.get(win_id) else {
                continue;
            };
            for action in w.actions.values() {
                if !action.available {
                    continue;
                }
                tools.push(make_tool(
                    win_id,
                    &action.name,
                    &action.title,
                    action.description.as_deref(),
                    action.input_schema.clone(),
                    action.output_schema.clone(),
                    &action.annotations,
                ));
            }
            if w.on_focus.is_some() && !w.actions.contains_key("focus") {
                tools.push(make_tool(
                    win_id,
                    "focus",
                    "Focus window",
                    Some("Bring this window to the foreground."),
                    empty_object_schema(),
                    build_output_schema(None),
                    &Annotations::default(),
                ));
            }
            if w.on_close.is_some() && !w.actions.contains_key("close") {
                tools.push(make_tool(
                    win_id,
                    "close",
                    "Close window",
                    Some("Close this window or modal."),
                    empty_object_schema(),
                    build_output_schema(None),
                    &Annotations::default(),
                ));
            }
        }
        Ok(ListToolsResult::with_all_items(tools))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        let args = request.arguments.unwrap_or_default();
        Ok(self.run_tool(&request.name, args).await.into())
    }

    async fn on_initialized(&self, context: NotificationContext<RoleServer>) {
        self.inner.broadcaster.register(context.peer.clone());
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    use rmcp::ServerHandler;
    use serde_json::{Map, json};

    use super::GuiBridgeServer;
    use crate::{
        GuiBridge, Outcome, Severity, action::NoArgs, error::ActionError, handle::AppHandle,
        ui::on_ui,
    };

    fn server_for(app: &AppHandle) -> GuiBridgeServer {
        GuiBridgeServer {
            inner: app.inner_arc().expect("inner alive"),
        }
    }

    fn ok_action(w: &mut crate::WindowBuilder, name: &str) {
        w.action(name, name)
            .on(on_ui(|_p: NoArgs| Ok::<_, ActionError>("ok")));
    }

    #[tokio::test]
    async fn capabilities_are_declared() {
        let (_bridge, app) = GuiBridge::builder().build();
        let caps = server_for(&app).get_info().capabilities;
        assert_eq!(caps.tools.and_then(|t| t.list_changed), Some(true));
        assert_eq!(caps.resources.and_then(|r| r.subscribe), Some(true));
    }

    #[tokio::test]
    async fn blocked_by_modal_is_reported() {
        let (_bridge, app) = GuiBridge::builder().build();
        let b = app.open("B", |w| ok_action(w, "edit"));
        let _d1 = b.open_modal("D1", |_w| {});
        // B is blocked; calling its tool must fail at runtime (§7.2).
        let r = server_for(&app)
            .run_tool(&format!("{}__edit", b.id()), Map::new())
            .await;
        assert_eq!(r.structured_content.unwrap()["code"], "blocked_by_modal");
    }

    #[tokio::test]
    async fn validation_failure_lists_fields() {
        let (_bridge, app) = GuiBridge::builder().build();
        let a = app.open("A", |w| {
            w.action("submit", "Submit").on(on_ui(|_p: NoArgs| {
                Err::<Outcome, _>(ActionError::validation([
                    ("recipient", "required"),
                    ("amount", "must be > 0"),
                ]))
            }));
        });
        let r = server_for(&app)
            .run_tool(&format!("{}__submit", a.id()), Map::new())
            .await;
        assert_eq!(r.is_error, Some(true));
        let sc = r.structured_content.unwrap();
        assert_eq!(sc["code"], "validation_failed");
        assert_eq!(sc["fields"].as_array().unwrap().len(), 2);
        assert_eq!(sc["fields"][0]["field"], "recipient");
    }

    #[tokio::test]
    async fn success_carries_structured_result() {
        let (_bridge, app) = GuiBridge::builder().build();
        let a = app.open("A", |w| {
            w.action("balance", "Balance").on(on_ui(|_p: NoArgs| {
                Ok::<_, ActionError>(
                    Outcome::message("ok").with(json!({ "balance": 100, "currency": "CNY" })),
                )
            }));
        });
        let r = server_for(&app)
            .run_tool(&format!("{}__balance", a.id()), Map::new())
            .await;
        assert_ne!(r.is_error, Some(true));
        let sc = r.structured_content.unwrap();
        assert_eq!(sc["message"], "ok");
        assert_eq!(sc["result"]["balance"], 100);
    }

    #[tokio::test]
    async fn close_focus_tools_are_opt_in() {
        let (_bridge, app) = GuiBridge::builder().build();
        // No hooks -> no close/focus tools.
        let plain = app.open("Plain", |_w| {});
        let s = server_for(&app);
        assert!(!s.tool_names().contains(&format!("{}__close", plain.id())));
        assert!(!s.tool_names().contains(&format!("{}__focus", plain.id())));

        // Hooks -> tools appear.
        let closed = Arc::new(AtomicBool::new(false));
        let flag = closed.clone();
        let w = app.open("Dialog", move |w| {
            w.on_focus(on_ui(|| {}));
            let flag = flag.clone();
            w.on_close(on_ui(move || flag.store(true, Ordering::SeqCst)));
        });
        assert!(
            server_for(&app)
                .tool_names()
                .contains(&format!("{}__close", w.id()))
        );
        assert!(
            server_for(&app)
                .tool_names()
                .contains(&format!("{}__focus", w.id()))
        );

        // Calling close runs the hook and removes the window.
        server_for(&app)
            .run_tool(&format!("{}__close", w.id()), Map::new())
            .await;
        assert!(closed.load(Ordering::SeqCst));
        assert!(!w.is_operable());
    }

    #[tokio::test]
    async fn focus_tool_updates_focused_window() {
        let (_bridge, app) = GuiBridge::builder().build();
        let w = app.open("A", |w| {
            w.on_focus(on_ui(|| {}));
        });
        assert!(!w.is_focused());
        server_for(&app)
            .run_tool(&format!("{}__focus", w.id()), Map::new())
            .await;
        assert!(w.is_focused());
        assert_eq!(app.snapshot().focused_window_id.as_deref(), Some(w.id()));
    }

    #[tokio::test]
    async fn table_and_list_handles_mutate_content() {
        let (_bridge, app) = GuiBridge::builder().build();
        let mut table = None;
        let mut list = None;
        let _w = app.open("Data", |w| {
            table = Some(w.table(["Item", "Qty"], [["A", "2"]]));
            list = Some(w.list(["first"]));
        });
        table.unwrap().push_row(["B", "3"]);
        list.unwrap().push("second");
        let json = serde_json::to_string(&app.snapshot()).unwrap();
        assert!(json.contains("\"B\""));
        assert!(json.contains("second"));
    }

    #[tokio::test]
    async fn app_modal_nesting_collapses_to_leaf() {
        let (_bridge, app) = GuiBridge::builder().build();
        let _a = app.open("A", |_w| {});
        let m = app.open_app_modal("App modal", |_w| {});
        let n = m.open_modal("Nested", |_w| {});
        // App modal present and nested: only the nested leaf is operable.
        let op = app.snapshot().operable_window_ids;
        assert_eq!(op, vec![n.id().to_string()]);
    }

    #[tokio::test]
    async fn tools_list_only_operable_and_named() {
        let (_bridge, app) = GuiBridge::builder().build();
        let a = app.open("A", |w| ok_action(w, "submit"));
        let b = app.open("B", |_w| {});
        let d1 = b.open_modal("D1", |w| ok_action(w, "confirm"));

        let names = server_for(&app).tool_names();
        assert!(names.contains(&format!("{}__submit", a.id())));
        assert!(names.contains(&format!("{}__confirm", d1.id())));
        // B is blocked by its modal child, so none of its tools appear.
        assert!(
            !names
                .iter()
                .any(|n| n.starts_with(&format!("{}__", b.id())))
        );
    }

    #[tokio::test]
    async fn stale_version_is_rejected() {
        let (_bridge, app) = GuiBridge::builder().build();
        let a = app.open("A", |w| ok_action(w, "edit"));
        let version = app.snapshot().windows[0].version;

        let mut args = Map::new();
        args.insert("expectedVersion".into(), json!(version + 999));
        let result = server_for(&app)
            .run_tool(&format!("{}__edit", a.id()), args)
            .await;

        assert_eq!(result.is_error, Some(true));
        let sc = result.structured_content.expect("structured");
        assert_eq!(sc["code"], "stale_state");
        assert_eq!(sc["currentVersion"], json!(version));
    }

    #[tokio::test]
    async fn unknown_window_and_action() {
        let (_bridge, app) = GuiBridge::builder().build();
        let a = app.open("A", |w| ok_action(w, "edit"));

        let r1 = server_for(&app)
            .run_tool("wDoesNotExist__edit", Map::new())
            .await;
        assert_eq!(r1.structured_content.unwrap()["code"], "window_not_found");

        let r2 = server_for(&app)
            .run_tool(&format!("{}__nope", a.id()), Map::new())
            .await;
        assert_eq!(
            r2.structured_content.unwrap()["code"],
            "action_not_available"
        );
    }

    #[tokio::test]
    async fn opened_window_ids_are_tracked() {
        let (_bridge, app) = GuiBridge::builder().build();
        let a = app.open("A", |w| {
            let win = w.window();
            w.action("submit", "Submit").on(on_ui(move |_p: NoArgs| {
                let _d1 = win.open_modal("Confirm", |_w| {});
                Ok::<_, ActionError>("opened")
            }));
        });

        let result = server_for(&app)
            .run_tool(&format!("{}__submit", a.id()), Map::new())
            .await;
        assert_ne!(result.is_error, Some(true));
        let opened = result.structured_content.unwrap()["openedWindowIds"]
            .as_array()
            .expect("array")
            .clone();
        assert_eq!(opened.len(), 1);
    }

    #[tokio::test]
    async fn appendix_a_modal_collapse_and_restore() {
        let (_bridge, app) = GuiBridge::builder().build();
        let a = app.open("Order edit", |w| {
            let win = w.window();
            w.action("submit", "Submit").on(on_ui(move |_p: NoArgs| {
                let d1 = win.open_modal("Confirm", |d| {
                    let dwin = d.window();
                    d.action("confirm", "Confirm").on(on_ui(move |_p: NoArgs| {
                        dwin.close();
                        Ok::<_, ActionError>("confirmed")
                    }));
                });
                Ok::<_, ActionError>(format!("submitted, opened {}", d1.id()))
            }));
        });
        let c = app.open("Report", |_w| {});

        // Initially A and C are operable.
        let op0 = app.snapshot().operable_window_ids;
        assert!(op0.contains(&a.id().to_string()));
        assert!(op0.contains(&c.id().to_string()));

        // Submitting opens the modal D1; operability collapses to {D1, C}.
        server_for(&app)
            .run_tool(&format!("{}__submit", a.id()), Map::new())
            .await;
        let op1 = app.snapshot().operable_window_ids;
        assert!(!op1.contains(&a.id().to_string()));
        assert!(op1.contains(&c.id().to_string()));
        let d1_id = op1
            .iter()
            .find(|id| *id != &c.id().to_string())
            .expect("modal present")
            .clone();

        // Confirming closes D1; operability restores to {A, C}.
        server_for(&app)
            .run_tool(&format!("{d1_id}__confirm"), Map::new())
            .await;
        let op2 = app.snapshot().operable_window_ids;
        assert!(op2.contains(&a.id().to_string()));
        assert!(op2.contains(&c.id().to_string()));
    }

    #[tokio::test]
    async fn app_modal_collapses_operability() {
        let (_bridge, app) = GuiBridge::builder().build();
        let _a = app.open("A", |_w| {});
        let m = app.open_app_modal("Upgrade required", |_w| {});
        let op = app.snapshot().operable_window_ids;
        assert_eq!(op, vec![m.id().to_string()]);
    }

    #[tokio::test]
    async fn sensitive_value_is_redacted_in_snapshot() {
        let (_bridge, app) = GuiBridge::builder().build();
        let _w = app.open("Login", |w| {
            w.fields([crate::Field::sensitive("password")]);
        });
        let json = serde_json::to_string(&app.snapshot()).unwrap();
        assert!(json.contains("••••••"));
        assert!(json.contains("\"sensitive\":true"));
        assert!(!json.to_lowercase().contains("hunter2"));
    }

    #[tokio::test]
    async fn field_update_bumps_version() {
        let (_bridge, app) = GuiBridge::builder().build();
        let mut form = None;
        let _w = app.open("A", |w| {
            form = Some(w.fields([("Recipient", "")]));
        });
        let v0 = app.snapshot().windows[0].version;
        form.unwrap().set("Recipient", "Alice");
        let v1 = app.snapshot().windows[0].version;
        assert!(v1 > v0);
        let json = serde_json::to_string(&app.snapshot()).unwrap();
        assert!(json.contains("Alice"));
    }

    #[tokio::test]
    async fn notice_helper_used() {
        // Exercise the Severity/notice path so it is covered.
        let (_bridge, app) = GuiBridge::builder().build();
        let _w = app.open("A", |w| {
            w.notice(Severity::Error, "recipient required");
        });
        let json = serde_json::to_string(&app.snapshot()).unwrap();
        assert!(json.contains("recipient required"));
        assert!(json.contains("\"type\":\"notice\""));
        assert!(json.contains("\"severity\":\"error\""));
    }
}
