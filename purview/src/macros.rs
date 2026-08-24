//! Internal macros for the boilerplate every `Cx`-generic handle needs.
//!
//! Each handle in this crate is generic over the host context `Cx` but never
//! stores one: `Cx` appears only inside an `Arc`/`Weak`, or in a `dyn Fn`'s
//! type. So every handle is cloneable for *any* `Cx`, and `#[derive(Clone)]`
//! cannot say that — it would emit `where Cx: Clone` and make `Cx = gpui::App`
//! uncloneable. Rather than hand-write that impl a dozen times, they are
//! generated here.

/// `Clone` for a `Cx`-generic handle, by cloning each named field (all of them
/// `Arc`/`Weak`, so this is refcount bumps and no allocation).
macro_rules! clone_by_field {
    ($name:ident { $($field:ident),+ $(,)? }) => {
        impl<Cx> Clone for $name<Cx> {
            fn clone(&self) -> Self {
                $name {
                    $($field: self.$field.clone(),)+
                }
            }
        }
    };
}

/// `Clone` + `Copy` for a transient borrowing view (it holds one shared
/// reference, so it is `Copy` whatever `Cx` is).
macro_rules! copy_view {
    ($name:ident) => {
        impl<Cx> Clone for $name<'_, Cx> {
            fn clone(&self) -> Self {
                *self
            }
        }
        impl<Cx> Copy for $name<'_, Cx> {}
    };
}

pub(crate) use clone_by_field;
pub(crate) use copy_view;
