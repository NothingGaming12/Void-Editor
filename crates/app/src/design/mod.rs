//! The design system's code (docs/design-system.md): size, radius, shadow
//! and motion tokens ([`tokens`]), the effects settings every surface reads
//! ([`Effects`]) and the animation engine ([`motion`]). Colours stay in
//! [`crate::theme`] (roles); this module never spells a colour. Icons are
//! [`crate::icons`].
//!
//! The effects in force are published once per frame into egui's temp memory
//! ([`set_effects`]) so widgets read them from the context instead of taking
//! the whole app.

pub mod motion;
pub mod tokens;

pub use tokens::{Effects, Quality};

fn effects_id() -> egui::Id {
    egui::Id::unique("design-effects")
}

/// Publish the effects in force for this frame (start of every frame).
pub fn set_effects(ctx: &egui::Context, effects: Effects) {
    ctx.data_mut(|d| d.insert_temp(effects_id(), effects));
}

/// The effects in force (the default until [`set_effects`] ran).
pub fn effects(ctx: &egui::Context) -> Effects {
    ctx.data(|d| d.get_temp(effects_id())).unwrap_or_default()
}
