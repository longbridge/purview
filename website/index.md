---
layout: home
hero:
  name: Purview
  text: Expose your GUI to AI agents
  tagline: A multi-window desktop app, readable and operable over MCP — while your users keep clicking buttons, in sync, on the same projection.
  actions:
    - theme: brand
      text: Get started
      link: /guide/
    - theme: alt
      text: Protocol spec
      link: /spec/
    - theme: alt
      text: GitHub
      link: https://github.com/longbridge/purview
features:
  - title: Semantic, not pixels
    details: Agents read labelled fields and typed rows — not screenshots they have to squint at. No vision model in the loop, no coordinate guessing.
  - title: The library owns the protocol
    details: Dynamic tools/list, modal chains collapsing the operable set, optimistic concurrency, redaction, coalesced notifications — all derived from the projection you maintain.
  - title: One projection, two drivers
    details: Human input and agent actions take the same path through your code, so they cannot drift apart.
  - title: No toolkit in the core
    details: Purview links no GUI library. It reaches your main thread through a single closure you register once — gpui, Slint, GTK, egui.
---
