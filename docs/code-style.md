# Code Style Guide

This document describes the code style conventions for the Navi project.

## Rust

### Formatting

Use `cargo +nightly fmt` to format code. The project uses nightly rustfmt for advanced formatting options.

### Generic Bounds

Place generic bounds in `where` clauses rather than inline:

```rust
// Good
pub struct Backend<L>
where
    L: LibraryLoader + Send + Sync + 'static,
{
    // ...
}

impl<L> Backend<L>
where
    L: LibraryLoader + Send + Sync + 'static,
{
    // ...
}

pub fn process<T>(value: T) -> Result<T, Error>
where
    T: Clone + Debug,
{
    // ...
}

pub trait DataProvider
where
    Self: Send + Sync + 'static,
{
    // ...
}

// Avoid
pub struct Backend<L: LibraryLoader + Send + Sync + 'static> {
    // ...
}

pub trait DataProvider: Send + Sync + 'static {
    // ...
}

pub fn process<T: Clone + Debug>(value: T) -> Result<T, Error> {
    // ...
}

fn len<T: AsRef<str>>(s: T) -> usize {
    // ...
}
```

### Imports: use `crate::` instead of `super::`

In non-test code, always use `use crate::...` for imports within the same crate. Do **not** use `use super::...`.

```rust
// Good
use crate::server::convert::ToLsp;

// Bad
use super::convert::ToLsp;
```

In test modules (`#[cfg(test)]`), `use super::*` is acceptable for pulling in the parent module's items.

### Imports: prefer `use` at top, avoid long inline paths

Declare imports at the top of the file with `use` so that the body uses short names. Avoid long inline paths like `crate::renderer::color::color_to_css` in the middle of code.

```rust
// Good — use at top, short name in body
use crate::renderer::{
    color::{Theme, color_to_css},
    layout::{GridRect, Layout},
};

fn draw(ctx: &Context, theme: &Theme, grid: &GridRect) {
    let css = color_to_css(color);
}

// Avoid — long path inline
fn draw(ctx: &Context, theme: &crate::renderer::color::Theme, grid: &crate::renderer::layout::GridRect) {
    let css = crate::renderer::color::color_to_css(color);
}
```

### Lints

Add the following lints to `lib.rs` files, placed before the module documentation:

```rust
#![deny(private_interfaces, unreachable_pub)]
#![warn(missing_docs)]

//! Module documentation here.
```

### Clippy

Run `cargo clippy --all-features --all-targets` and fix all warnings before committing. Clippy warnings are treated as errors in CI.

### Documentation

- Public items should have doc comments
- Use `//!` for module-level documentation
- Use `///` for item documentation
- If a public function or method can panic, document it with a dedicated
  `# Panics` section in the Rustdoc comment.
- If code *looks* like it might panic but is actually safe due to a prior
  guard, add an inline comment on the relevant line explaining why it
  cannot panic (do **not** add a `# Panics` doc section in this case).

```rust
/// Does something that may panic in specific situations.
///
/// # Panics
///
/// This function panics if called with an invalid runtime state.
pub fn example() {
    // ...
}
```

### Panic messages

- `panic!()`, `unreachable!()`, `debug_assert!()`, and `assert!()` must
  always include a descriptive message string.  Bare calls like
  `unreachable!()` or `panic!()` are not allowed.

```rust
// Good
unreachable!("library scripts are not executable")
debug_assert!(self.last.is_some(), "push_punct requires a preceding push_value")

// Avoid
unreachable!()
panic!()
debug_assert!(cond)
```

### Comments

Do not use decorative divider comments (e.g. `// ── Section name ───────`). If a file needs clearer structure, split it into separate modules or files instead.

Do not reference TradingView in code comments — no phrases like "same as TradingView", "matches TradingView behavior", or "based on TradingView". Describe the semantics directly.

### Error Handling

- Prefer `Result` over panics
- Use `thiserror` for custom error types
- Provide meaningful error messages

### `#[non_exhaustive]`

Only use `#[non_exhaustive]` on **public error types** — `pub` enums and structs that derive `thiserror::Error`. This prevents adding a new error variant from being a breaking change for downstream crates.

Do **not** use `#[non_exhaustive]` on `pub(crate)` or private error types — there are no downstream crates to break, so the attribute adds friction with no benefit.

Do **not** use `#[non_exhaustive]` on regular public structs or enums. The added friction (forced wildcard match arms, inability to use struct literal syntax from other crates) outweighs the benefit for non-error types.

## Serde Conventions

All types that derive `Serialize`/`Deserialize` follow these three rules:

1. **`#[serde(rename_all = "camelCase")]`** — always, on every struct and enum.
2. **`#[serde(rename_all_fields = "camelCase")]`** — also required on enums that have
   struct variants. `rename_all` only renames the variant name itself; without
   `rename_all_fields` the fields inside struct variants remain snake_case.

   ```rust
   // Good
   #[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
   pub enum InputKind {
       Int { default_value: i64, min_value: Option<i64> },
   }
   // Serializes as: {"int": {"defaultValue": 0, "minValue": null}}

   // Avoid — fields inside variants stay snake_case
   #[serde(rename_all = "camelCase")]
   pub enum InputKind {
       Int { default_value: i64, min_value: Option<i64> },
   }
   // Serializes as: {"int": {"default_value": 0, "min_value": null}}
   ```

3. **Externally tagged enums (default)** — do **NOT** use `#[serde(tag = "type")]`.
   Data-carrying enums use serde's default external tagging:
   - Struct/newtype variant: `{"variantName": {...fields}}`
   - Unit variant: `"variantName"` (plain string)

   Internal tagging (`tag = "type"`) generates excessive `serde::private::de::content`
   boilerplate in the WASM binary and must be avoided.

**TypeScript/Vue side:** Discriminated unions match on the variant name as the key:
- Struct/newtype variant: `if ("trendLine" in x) { x.trendLine.field }`
- Unit variant: `if (x === "historyEnd") { ... }`

All field names use camelCase to match the Rust `rename_all`.

## Commit Messages

Follow the [Conventional Commits](https://www.conventionalcommits.org/) specification:

```
<type>(<scope>): <description>

[optional body]
```

Types:
- `feat`: New feature
- `fix`: Bug fix
- `docs`: Documentation changes
- `style`: Code style changes (formatting, no logic change)
- `refactor`: Code refactoring
- `test`: Adding or updating tests
- `chore`: Maintenance tasks

Examples:
```
feat(lsp): add syntax highlighting support
fix(parser): handle trailing comments correctly
docs(readme): update installation instructions
style(lsp): move generic bounds to where clauses
refactor(vm): simplify instruction dispatch
```
