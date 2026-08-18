# Serving

Two families, chosen by whether *you* own the runtime.

## You already run on tokio

```rust
bridge.serve_stdio().await?;                    // one client over stdio
bridge.serve_http("127.0.0.1:8931").await?;     // many clients, Streamable HTTP
```

Both consume the bridge and run until the connection closes. `serve` is also available for any rmcp transport (a bidirectional `AsyncRead`/`AsyncWrite` pair).

## You have a GUI event loop

Your app owns the main thread and has no runtime of its own, so the server goes to a background thread with its own:

```rust
let running = bridge.spawn_http("127.0.0.1:8931"); // or spawn_stdio()
// run your GUI event loop here…
// keep `running` alive: dropping it stops the server.
```

::: danger The one lifetime trap
`RunningBridge::drop` shuts the server down gracefully. If you let the handle fall out of scope at the end of setup, the server stops immediately — while your app keeps running, silently unreachable. `RunningBridge::stop()` does the same thing explicitly.

`purview-gpui` removes this trap entirely: it ties the handle to the gpui `App`'s lifetime. See [Setup & handlers](./gpui-setup).
:::

## Choosing a transport

| Transport | Clients | Use for |
| --- | --- | --- |
| stdio | One | An agent launching your app as a subprocess |
| Streamable HTTP | Many, sharing one projection | A long-running desktop app; several agents or a browser client |

By default the HTTP server only accepts loopback `Host` headers (DNS-rebinding protection). Expose it to a LAN through a reverse proxy rather than by loosening that.
