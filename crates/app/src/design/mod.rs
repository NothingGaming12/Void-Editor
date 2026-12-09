//! The design system's code (docs/design-system.md): size, radius, shadow
//! and motion tokens ([`tokens`]), the effects settings every surface reads
//! ([`Effects`]), the animation engine ([`motion`]) and the glass material
//! ([`glass`]). Colours stay in [`crate::theme`] (roles); this module never
//! spells a colour.
//!
//! The effects in force are published once per frame into egui's temp memory
//! ([`set_effects`]) so widgets read them from the context instead of taking
//! the whole app.

pub mod glass;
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

/// A dialog on glass (docs/design-system.md section 8): a title row with a
/// close button, the contents `width` wide inside the dialog padding, a
/// spring pop-in when it opens. Returns `add`'s result while shown; sets
/// `open` to false when the close button is pressed. Call [`dialog_closed`]
/// in frames where the dialog is not shown, so the next opening pops in.
pub fn dialog<R>(
    ctx: &egui::Context,
    theme: &crate::theme::Theme,
    title: &str,
    id: egui::Id,
    width: f32,
    open: &mut bool,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> Option<R> {
    use tokens::space::DIALOG_PAD;
    let shown = id.with("shown");
    if !ctx.data(|d| d.get_temp::<bool>(shown)).unwrap_or(false) {
        motion::start_pop(ctx, id);
        ctx.data_mut(|d| d.insert_temp(shown, true));
    }
    let (scale, opacity) = motion::pop_in(ctx, id);
    let layer = egui::LayerId::new(egui::Order::Middle, id);
    if let Some(rect) = ctx.memory(|m| m.area_rect(id)) {
        ctx.set_transform_layer(layer, motion::scale_about(rect.center(), scale));
    }
    let outer = width + 2.0 * DIALOG_PAD;
    let mut close = false;
    let shown_now = egui::Window::new(title)
        .id(id)
        .title_bar(false)
        .frame(egui::Frame::NONE)
        .collapsible(false)
        .resizable(false)
        .auto_sized()
        .min_width(outer)
        .max_width(outer)
        .default_pos(ctx.content_rect().center())
        .pivot(egui::Align2::CENTER_CENTER)
        .show(ctx, |ui| {
            ui.multiply_opacity(opacity);
            glass::frame(ui, theme, glass::Glass::DIALOG, egui::Margin::same(DIALOG_PAD as i8), |ui| {
                ui.set_width(width);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(title)
                            .font(crate::style::semibold(tokens::TYPE_HEADING))
                            .color(theme.roles.text),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if crate::widgets::close_button(ui, theme, &format!("Close {title}")).clicked() {
                            close = true;
                        }
                    });
                });
                ui.add_space(tokens::space::SP3);
                add(ui)
            })
            .inner
        });
    if close {
        *open = false;
    }
    shown_now.and_then(|r| r.inner)
}

/// The dialog `id` is not shown this frame: its next opening pops in again.
pub fn dialog_closed(ctx: &egui::Context, id: egui::Id) {
    let shown = id.with("shown");
    if ctx.data(|d| d.get_temp::<bool>(shown)).unwrap_or(false) {
        ctx.data_mut(|d| d.insert_temp(shown, false));
        ctx.set_transform_layer(egui::LayerId::new(egui::Order::Middle, id), egui::emath::TSTransform::IDENTITY);
    }
}
